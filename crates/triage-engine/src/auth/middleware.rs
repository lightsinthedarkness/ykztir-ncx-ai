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

use crate::audit::AuditSink;
use crate::auth::jwt::{unauthorized, JwtSigner};
use crate::auth::ratelimit::RateLimiter;
use crate::auth::rbac::{Principal, Role};
use crate::config::RateLimitConfig;
use crate::db::UserRepository;
use crate::error::{TriageError, TriageErrorCode};

pub const FORBIDDEN_QUERY_KEYS: [&str; 4] = ["token", "access_token", "accesstoken", "jwt"];
pub const TOKEN_IN_QUERY_REASON: &str = "TOKEN_IN_QUERY_FORBIDDEN";

#[derive(Clone)]
pub struct AppState {
    pub jwt: Arc<JwtSigner>,
    pub users: Arc<dyn UserRepository>,
    pub limiter: Arc<RateLimiter>,
    pub rate_limit: RateLimitConfig,
}

impl AppState {
    pub fn new(
        jwt: Arc<JwtSigner>,
        users: Arc<dyn UserRepository>,
        limiter: Arc<RateLimiter>,
        rate_limit: RateLimitConfig,
    ) -> Self {
        Self {
            jwt,
            users,
            limiter,
            rate_limit,
        }
    }
}

pub fn reject_token_in_query(uri: &Uri) -> Result<(), TriageError> {
    let Some(query) = uri.query() else {
        return Ok(());
    };
    for pair in query.split('&') {
        let key = pair
            .split('=')
            .next()
            .unwrap_or_default()
            .to_ascii_lowercase();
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

async fn authenticate(parts: &mut Parts, state: &AppState) -> Result<Principal, TriageError> {
    reject_token_in_query(&parts.uri)?;
    let token = bearer_token(parts)?;
    let claims = state.jwt.verify_access_token(&token, Utc::now())?;
    let user = match state.users.find_by_id(claims.sub).await? {
        Some(user) if user.is_active => user,
        _ => return Err(unauthorized("account is not active")),
    };
    let role = claims.role()?;
    if role != user.role {
        return Err(unauthorized("role claim does not match the account"));
    }
    let bucket = format!("user:{}", user.user_id);
    state
        .limiter
        .check(
            &bucket,
            state.rate_limit.requests_per_minute,
            tokio::time::Instant::now(),
        )
        .await?;
    Ok(Principal::new(
        user.user_id,
        user.username,
        role,
        claims.fid,
    ))
}

pub struct AuthUser(pub Principal);

impl FromRequestParts<AppState> for AuthUser {
    type Rejection = TriageError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        Ok(AuthUser(authenticate(parts, state).await?))
    }
}

pub struct RequireAdmin(pub Principal);

impl FromRequestParts<AppState> for RequireAdmin {
    type Rejection = TriageError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        let principal = authenticate(parts, state).await?;
        principal.require_admin()?;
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
