//! Axum authentication extractors (spec §7).
//!
//! `AuthUser` resolves a bearer token to a [`Principal`] and consumes one general rate-limit
//! slot; `RequireAdmin` adds the `admin_sop` check. Tokens are never accepted from the query
//! string (including SSE and asset URLs).

use std::sync::Arc;

use axum::extract::FromRequestParts;
use axum::http::request::Parts;
use axum::http::Uri;
use chrono::Utc;
use uuid::Uuid;

use crate::audit::{AuditEvent, AuditEventKind, AuditSink};
use crate::auth::jwt::{unauthorized, JwtSigner};
use crate::auth::ratelimit::RateLimiter;
use crate::auth::rbac::{Principal, Role};
use crate::config::RateLimitConfig;
use crate::db::UserRepository;
use crate::error::{TriageError, TriageErrorCode};

pub const FORBIDDEN_QUERY_KEYS: [&str; 4] = ["token", "access_token", "accesstoken", "jwt"];
pub const TOKEN_IN_QUERY_REASON: &str = "TOKEN_IN_QUERY_FORBIDDEN";

/// Everything the auth extractors need. Implemented by [`AppState`] and by the wider API
/// state, so handlers with more dependencies can reuse the same extractors.
pub trait AuthContext: Clone + Send + Sync + 'static {
    fn jwt(&self) -> &Arc<JwtSigner>;
    fn users(&self) -> &Arc<dyn UserRepository>;
    fn limiter(&self) -> &Arc<RateLimiter>;
    fn rate_limit(&self) -> &RateLimitConfig;
    fn audit(&self) -> &Arc<dyn AuditSink>;
    fn refresh_tokens(&self) -> Option<&Arc<dyn crate::db::RefreshTokenRepository>> {
        None
    }
}

#[derive(Clone)]
pub struct AppState {
    pub jwt: Arc<JwtSigner>,
    pub users: Arc<dyn UserRepository>,
    pub limiter: Arc<RateLimiter>,
    pub rate_limit: RateLimitConfig,
    pub audit: Arc<dyn AuditSink>,
}

impl AuthContext for AppState {
    fn jwt(&self) -> &Arc<JwtSigner> {
        &self.jwt
    }

    fn users(&self) -> &Arc<dyn UserRepository> {
        &self.users
    }

    fn limiter(&self) -> &Arc<RateLimiter> {
        &self.limiter
    }

    fn rate_limit(&self) -> &RateLimitConfig {
        &self.rate_limit
    }

    fn audit(&self) -> &Arc<dyn AuditSink> {
        &self.audit
    }
}

impl AppState {
    pub fn new(
        jwt: Arc<JwtSigner>,
        users: Arc<dyn UserRepository>,
        limiter: Arc<RateLimiter>,
        rate_limit: RateLimitConfig,
        audit: Arc<dyn AuditSink>,
    ) -> Self {
        Self {
            jwt,
            users,
            limiter,
            rate_limit,
            audit,
        }
    }
}

/// Decodes `%XX` escapes and `+` so `?%74oken=` cannot smuggle a token past the filter.
pub fn percent_decode_key(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'%' if index + 2 < bytes.len() => {
                let high = (bytes[index + 1] as char).to_digit(16);
                let low = (bytes[index + 2] as char).to_digit(16);
                match (high, low) {
                    (Some(high), Some(low)) => {
                        out.push((high * 16 + low) as u8);
                        index += 3;
                    }
                    _ => {
                        out.push(bytes[index]);
                        index += 1;
                    }
                }
            }
            b'+' => {
                out.push(b' ');
                index += 1;
            }
            byte => {
                out.push(byte);
                index += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).to_ascii_lowercase()
}

pub fn reject_token_in_query(uri: &Uri) -> Result<(), TriageError> {
    let Some(query) = uri.query() else {
        return Ok(());
    };
    for pair in query.split('&') {
        let key = percent_decode_key(pair.split('=').next().unwrap_or_default());
        if FORBIDDEN_QUERY_KEYS.contains(&key.as_str()) {
            return Err(unauthorized(
                "bearer tokens must be sent in the Authorization header, never in the query string",
            )
            .with_details(serde_json::json!({ "reason": TOKEN_IN_QUERY_REASON })));
        }
    }
    Ok(())
}

fn bearer_token(parts: &Parts) -> Result<String, TriageError> {
    let header = parts
        .headers
        .get(axum::http::header::AUTHORIZATION)
        .ok_or_else(|| unauthorized("missing Authorization header"))?;
    let value = header
        .to_str()
        .map_err(|_| unauthorized("Authorization header is not valid ASCII"))?;
    let (scheme, token) = value
        .split_once(' ')
        .ok_or_else(|| unauthorized("Authorization header must be 'Bearer <token>'"))?;
    if !scheme.eq_ignore_ascii_case("bearer") || token.trim().is_empty() {
        return Err(unauthorized(
            "Authorization header must be 'Bearer <token>'",
        ));
    }
    Ok(token.trim().to_string())
}

async fn authenticate<S: AuthContext>(
    parts: &mut Parts,
    state: &S,
) -> Result<Principal, TriageError> {
    Ok(authenticate_session(parts, state).await?.0)
}

async fn authenticate_session<S: AuthContext>(
    parts: &mut Parts,
    state: &S,
) -> Result<(Principal, crate::auth::jwt::AccessClaims), TriageError> {
    reject_token_in_query(&parts.uri)?;
    let token = bearer_token(parts)?;
    let claims = state.jwt().verify_access_token(&token, Utc::now())?;
    let user = match state.users().find_by_id(claims.sub).await? {
        Some(user) if user.is_active => user,
        _ => return Err(unauthorized("account is not active")),
    };
    let role = claims.role()?;
    if role != user.role {
        return Err(unauthorized("role claim does not match the account"));
    }
    if let Some(refresh_tokens) = state.refresh_tokens() {
        if refresh_tokens
            .is_family_revoked(claims.sub, claims.fid)
            .await?
        {
            return Err(unauthorized("session has been revoked"));
        }
    }
    let bucket = format!("user:{}", user.user_id);
    state
        .limiter()
        .check(
            &bucket,
            state.rate_limit().requests_per_minute,
            tokio::time::Instant::now(),
        )
        .await?;
    Ok((
        Principal::new(user.user_id, user.username, role, claims.fid),
        claims,
    ))
}

pub struct AuthUser(pub Principal);

impl<S: AuthContext> FromRequestParts<S> for AuthUser {
    type Rejection = TriageError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        Ok(AuthUser(authenticate(parts, state).await?))
    }
}

/// Bearer extractor that also exposes the verified access claims (used by `/auth/me`).
pub struct AuthSession {
    pub principal: Principal,
    pub claims: crate::auth::jwt::AccessClaims,
}

impl<S: AuthContext> FromRequestParts<S> for AuthSession {
    type Rejection = TriageError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        let (principal, claims) = authenticate_session(parts, state).await?;
        Ok(AuthSession { principal, claims })
    }
}

pub struct RequireAdmin(pub Principal);

impl<S: AuthContext> FromRequestParts<S> for RequireAdmin {
    type Rejection = TriageError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        let principal = authenticate(parts, state).await?;
        if let Err(err) = principal.require_admin() {
            state
                .audit()
                .append(AuditEvent::new(
                    AuditEventKind::AuthzDenied,
                    Some(principal.user_id),
                    serde_json::json!({
                        "reason": "ADMIN_ROLE_REQUIRED",
                        "path": parts.uri.path(),
                    }),
                ))
                .await?;
            return Err(err);
        }
        Ok(RequireAdmin(principal))
    }
}

/// Resolves a role from a bearer token without a database round-trip (used by diagnostics).
pub fn role_from_token(jwt: &JwtSigner, token: &str) -> Result<Role, TriageError> {
    jwt.verify_access_token(token, Utc::now())?.role()
}

/// Convenience wrapper so tests and handlers can reuse the audit sink without importing
/// the trait everywhere.
pub async fn record_authz_denied(
    audit: &Arc<dyn AuditSink>,
    user_id: Option<Uuid>,
    reason: &str,
) -> Result<(), TriageError> {
    audit
        .append(crate::audit::AuditEvent::new(
            crate::audit::AuditEventKind::AuthzDenied,
            user_id,
            serde_json::json!({ "reason": reason }),
        ))
        .await
}

pub fn forbidden(message: impl Into<String>) -> TriageError {
    TriageError::new(TriageErrorCode::Forbidden, message)
}
