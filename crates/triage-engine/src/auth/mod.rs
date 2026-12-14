//! Authentication, refresh-token rotation, lockout and RBAC (spec §7).

pub mod jwt;
pub mod middleware;
pub mod password;
pub mod ratelimit;
pub mod rbac;
pub mod refresh;

use std::fmt;
use std::sync::Arc;

use chrono::{DateTime, Duration, Utc};
use uuid::Uuid;

use crate::audit::{AuditEvent, AuditEventKind, AuditSink};
use crate::auth::jwt::{AccessClaims, JwtSigner};
use crate::auth::password::Argon2Config;
use crate::auth::ratelimit::RateLimiter;
use crate::auth::rbac::{Principal, Role};
use crate::auth::refresh::{
    generate_refresh_token, hash_refresh_token, validate_refresh_token_shape,
};
use crate::config::{LockoutConfig, TriageConfig};
use crate::db::{RefreshTokenRecord, RefreshTokenRepository, UserRecord, UserRepository};
use crate::error::{TriageError, TriageErrorCode};

pub const MAX_USERNAME_LEN: usize = 64;
const MIN_REFRESH_TTL_SECS: u64 = 300;
/// Verified against on the unknown-username branch so login latency does not reveal
/// whether an account exists.
const DUMMY_PASSWORD: &str = "not-a-real-account-timing-equalizer";

#[derive(Debug, Clone)]
pub struct AuthServiceConfig {
    pub password: Argon2Config,
    pub lockout: LockoutConfig,
    pub login_per_minute: u32,
    pub refresh_token_ttl_secs: u64,
}

impl AuthServiceConfig {
    pub fn from_triage_config(config: &TriageConfig) -> Self {
        Self {
            password: Argon2Config::production(),
            lockout: config.lockout.clone(),
            login_per_minute: config.rate_limit.login_per_minute,
            refresh_token_ttl_secs: config.refresh_token_ttl_secs,
        }
    }

    pub fn validate(&self) -> Result<(), TriageError> {
        self.password.validate()?;
        self.lockout.validate()?;
        if self.login_per_minute == 0 {
            return Err(TriageError::new(
                TriageErrorCode::ConfigInvalid,
                "login_per_minute must be greater than zero",
            ));
        }
        if self.refresh_token_ttl_secs < MIN_REFRESH_TTL_SECS {
            return Err(TriageError::new(
                TriageErrorCode::ConfigInvalid,
                format!("refresh_token_ttl_secs must be at least {MIN_REFRESH_TTL_SECS}"),
            ));
        }
        Ok(())
    }
}

#[derive(Clone)]
pub struct TokenPair {
    pub access_token: String,
    pub claims: AccessClaims,
    pub refresh_token: String,
    pub refresh_expires_at: DateTime<Utc>,
}

/// Redacts both tokens so an accidental `{:?}` cannot leak a live credential.
impl fmt::Debug for TokenPair {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TokenPair")
            .field("access_token", &"<REDACTED>")
            .field("refresh_token", &"<REDACTED>")
            .field("claims", &self.claims)
            .field("refresh_expires_at", &self.refresh_expires_at)
            .finish()
    }
}

pub struct AuthService {
    users: Arc<dyn UserRepository>,
    refresh_tokens: Arc<dyn RefreshTokenRepository>,
    jwt: Arc<JwtSigner>,
    audit: Arc<dyn AuditSink>,
    limiter: Arc<RateLimiter>,
    argon2_permits: Arc<tokio::sync::Semaphore>,
    config: AuthServiceConfig,
    dummy_hash: String,
}

impl AuthService {
    pub fn new(
        users: Arc<dyn UserRepository>,
        refresh_tokens: Arc<dyn RefreshTokenRepository>,
        jwt: Arc<JwtSigner>,
        audit: Arc<dyn AuditSink>,
        limiter: Arc<RateLimiter>,
        config: AuthServiceConfig,
    ) -> Result<Self, TriageError> {
        config.validate()?;
        let dummy_hash = config.password.hash_password(DUMMY_PASSWORD)?;
        let permits = std::thread::available_parallelism()
            .map(usize::from)
            .unwrap_or(4)
            .max(4);
        Ok(Self {
            users,
            refresh_tokens,
            jwt,
            audit,
            limiter,
            argon2_permits: Arc::new(tokio::sync::Semaphore::new(permits)),
            config,
            dummy_hash,
        })
    }

    pub fn refresh_tokens(&self) -> &Arc<dyn RefreshTokenRepository> {
        &self.refresh_tokens
    }

    async fn verify_password_offloaded(
        &self,
        password: &str,
        hash: &str,
    ) -> Result<bool, TriageError> {
        let _permit = tokio::time::timeout(
            std::time::Duration::from_secs(2),
            self.argon2_permits.acquire(),
        )
        .await
        .map_err(|_| {
            TriageError::new(
                TriageErrorCode::RateLimited,
                "authentication service is temporarily saturated; retry shortly",
            )
        })?
        .map_err(|_| {
            TriageError::new(
                TriageErrorCode::Internal,
                "password verification semaphore closed",
            )
        })?;
        let cfg = self.config.password;
        let password_owned = password.to_string();
        let hash_owned = hash.to_string();
        tokio::task::spawn_blocking(move || cfg.verify_password(&password_owned, &hash_owned))
            .await
            .map_err(|_| {
                TriageError::new(
                    TriageErrorCode::Internal,
                    "password verification worker failed",
                )
            })?
    }

    pub fn config(&self) -> &AuthServiceConfig {
        &self.config
    }

    /// Timing-equalizer hash used when the username is unknown (test hook).
    pub fn dummy_hash(&self) -> &str {
        &self.dummy_hash
    }

    pub async fn login(
        &self,
        username: &str,
        password: &str,
        now: DateTime<Utc>,
    ) -> Result<TokenPair, TriageError> {
        let username = username.trim();
        if username.is_empty() || username.len() > MAX_USERNAME_LEN {
            return Err(TriageError::new(
                TriageErrorCode::InvalidArgument,
                "username must be 1..=64 characters",
            ));
        }
        // Case-normalised bucket: "Admin.SOP" and "admin.sop" share one budget.
        self.limiter
            .check(
                &format!("login:{}", username.to_ascii_lowercase()),
                self.config.login_per_minute,
                tokio::time::Instant::now(),
            )
            .await?;

        let found = self.users.find_by_username(username).await?;
        let Some(user) = found else {
            // Burn the same argon2 work off the Tokio runtime so latency cannot enumerate users
            // and concurrent unknown-user probes cannot stall async workers.
            let _ = self
                .verify_password_offloaded(password, &self.dummy_hash)
                .await?;
            // Cap serialized audit_log writes on unknown-username floods while auditing normal probes.
            if self
                .limiter
                .check("audit:unknown_user", 20, tokio::time::Instant::now())
                .await
                .is_ok()
            {
                self.audit
                    .append(AuditEvent::new(
                        AuditEventKind::LoginFailed,
                        None,
                        serde_json::json!({ "reason": "unknown_user" }),
                    ))
                    .await?;
            } else {
                tracing::warn!("throttled unknown_user login_failed audit write under flood");
            }
            return Err(invalid_credentials());
        };

        if user.is_locked(now) {
            self.audit
                .append(AuditEvent::new(
                    AuditEventKind::LoginLocked,
                    Some(user.user_id),
                    serde_json::json!({ "reason": "lockout_active" }),
                ))
                .await?;
            return Err(account_locked(user.locked_until, now));
        }

        // Verify before the is_active check so a disabled account costs the same time.
        let verified = self
            .verify_password_offloaded(password, &user.password_hash)
            .await?;
        if !verified || !user.is_active {
            let candidate_lockout_until =
                now + Duration::seconds(self.config.lockout.lockout_secs as i64);
            let (attempts, locked_until) = self
                .users
                .increment_failed_login(
                    user.user_id,
                    self.config.lockout.max_failed_logins,
                    now,
                    candidate_lockout_until,
                )
                .await?;
            self.audit
                .append(AuditEvent::new(
                    AuditEventKind::LoginFailed,
                    Some(user.user_id),
                    serde_json::json!({
                        "reason": if verified { "inactive_account" } else { "bad_password" },
                        "attempts": attempts,
                    }),
                ))
                .await?;
            if let Some(until) = locked_until {
                self.audit
                    .append(AuditEvent::new(
                        AuditEventKind::LoginLocked,
                        Some(user.user_id),
                        serde_json::json!({ "locked_until": until.to_rfc3339() }),
                    ))
                    .await?;
                return Err(account_locked(locked_until, now));
            }
            return Err(invalid_credentials());
        }

        self.users.reset_failures(user.user_id).await?;
        self.audit
            .append(AuditEvent::new(
                AuditEventKind::LoginSuccess,
                Some(user.user_id),
                serde_json::json!({ "role": user.role.as_str() }),
            ))
            .await?;
        self.issue_pair(&user, Uuid::new_v4(), now).await
    }

    pub async fn refresh(
        &self,
        raw_refresh_token: &str,
        now: DateTime<Utc>,
    ) -> Result<TokenPair, TriageError> {
        validate_refresh_token_shape(raw_refresh_token)?;
        let digest = hash_refresh_token(raw_refresh_token.trim());
        // Throttle repeated probes against the same token digest without a global shared bucket
        // (which would allow an unauthenticated intranet client to DoS all valid sessions).
        let now_instant = tokio::time::Instant::now();
        let mut bucket = String::from("refresh:");
        for byte in digest.iter().take(8) {
            use std::fmt::Write;
            let _ = write!(&mut bucket, "{byte:02x}");
        }
        self.limiter
            .check(&bucket, self.config.login_per_minute, now_instant)
            .await?;
        let Some(stored) = self.refresh_tokens.find_by_hash(&digest).await? else {
            return Err(invalid_refresh_token());
        };

        if stored.revoked_at.is_some() {
            let revoked = self
                .refresh_tokens
                .revoke_family(stored.family_id, now)
                .await?;
            self.audit
                .append(AuditEvent::new(
                    AuditEventKind::RefreshReuseDetected,
                    Some(stored.user_id),
                    serde_json::json!({
                        "family_id": stored.family_id.to_string(),
                        "revoked_tokens": revoked,
                    }),
                ))
                .await?;
            return Err(TriageError::new(
                TriageErrorCode::RefreshReuseDetected,
                "refresh token reuse detected; the token family has been revoked",
            ));
        }

        if stored.expires_at <= now {
            return Err(invalid_refresh_token());
        }

        let Some(user) = self.users.find_by_id(stored.user_id).await? else {
            return Err(invalid_refresh_token());
        };
        if !user.is_active {
            return Err(invalid_refresh_token());
        }

        let new_raw = generate_refresh_token();
        let new_digest = hash_refresh_token(&new_raw);
        let new_token_id = Uuid::new_v4();
        let sliding_expires_at = now + Duration::seconds(self.config.refresh_token_ttl_secs as i64);
        // Cap sliding refresh families at 3x refresh_token_ttl_secs (e.g. 24h for an 8h TTL)
        // so a stolen refresh token cannot extend a session indefinitely.
        let absolute_cap_secs = self
            .config
            .refresh_token_ttl_secs
            .saturating_mul(3)
            .min(i64::MAX as u64) as i64;
        let expires_at = match self
            .refresh_tokens
            .family_origin_issued_at(stored.family_id)
            .await?
        {
            Some(origin) => {
                let hard_cap = origin + Duration::seconds(absolute_cap_secs);
                if hard_cap <= now {
                    return Err(invalid_refresh_token());
                }
                sliding_expires_at.min(hard_cap)
            }
            None => sliding_expires_at,
        };

        // Single atomic compare-and-set: the insert and the revocation of the presented
        // token happen in one critical section, so two concurrent refreshes cannot both win.
        let rotated = self
            .refresh_tokens
            .rotate(
                stored.token_id,
                RefreshTokenRecord {
                    token_id: new_token_id,
                    family_id: stored.family_id,
                    user_id: stored.user_id,
                    token_sha256: new_digest,
                    issued_at: now,
                    expires_at,
                    revoked_at: None,
                    replaced_by: None,
                },
                now,
            )
            .await?;
        if !rotated {
            let revoked = self
                .refresh_tokens
                .revoke_family(stored.family_id, now)
                .await?;
            self.audit
                .append(AuditEvent::new(
                    AuditEventKind::RefreshReuseDetected,
                    Some(stored.user_id),
                    serde_json::json!({
                        "family_id": stored.family_id.to_string(),
                        "revoked_tokens": revoked,
                        "reason": "concurrent_or_replayed_refresh",
                    }),
                ))
                .await?;
            return Err(TriageError::new(
                TriageErrorCode::RefreshReuseDetected,
                "refresh token reuse detected; the token family has been revoked",
            ));
        }

        let (access_token, claims) = self.jwt.issue_access_token(&user, stored.family_id, now)?;
        self.audit
            .append(AuditEvent::new(
                AuditEventKind::RefreshRotated,
                Some(stored.user_id),
                serde_json::json!({
                    "family_id": stored.family_id.to_string(),
                    "replaced_token_id": stored.token_id.to_string(),
                }),
            ))
            .await?;

        Ok(TokenPair {
            access_token,
            claims,
            refresh_token: new_raw,
            refresh_expires_at: expires_at,
        })
    }

    /// Idempotent logout: revokes the refresh-token family derived from the body token when
    /// it is well formed, otherwise from the access-token claim `fid`.
    pub async fn logout(
        &self,
        principal: &Principal,
        raw_refresh_token: Option<&str>,
        now: DateTime<Utc>,
    ) -> Result<u64, TriageError> {
        let mut family_id = principal.family_id;
        if let Some(raw) = raw_refresh_token {
            if validate_refresh_token_shape(raw).is_ok() {
                let digest = hash_refresh_token(raw.trim());
                if let Some(stored) = self.refresh_tokens.find_by_hash(&digest).await? {
                    // Ownership check: a caller must never be able to revoke another
                    // account's session family by presenting its refresh token.
                    if stored.user_id != principal.user_id {
                        self.audit
                            .append(AuditEvent::new(
                                AuditEventKind::AuthzDenied,
                                Some(principal.user_id),
                                serde_json::json!({ "reason": "LOGOUT_FOREIGN_REFRESH_TOKEN" }),
                            ))
                            .await?;
                        return Err(TriageError::new(
                            TriageErrorCode::Forbidden,
                            "refresh token does not belong to the authenticated account",
                        ));
                    }
                    family_id = stored.family_id;
                }
            }
        }
        let revoked = self.refresh_tokens.revoke_family(family_id, now).await?;
        self.audit
            .append(AuditEvent::new(
                AuditEventKind::Logout,
                Some(principal.user_id),
                serde_json::json!({
                    "family_id": family_id.to_string(),
                    "revoked_tokens": revoked,
                }),
            ))
            .await?;
        Ok(revoked)
    }

    async fn issue_pair(
        &self,
        user: &UserRecord,
        family_id: Uuid,
        now: DateTime<Utc>,
    ) -> Result<TokenPair, TriageError> {
        let raw = generate_refresh_token();
        let digest = hash_refresh_token(&raw);
        let token_id = Uuid::new_v4();
        let expires_at = now + Duration::seconds(self.config.refresh_token_ttl_secs as i64);
        self.refresh_tokens
            .insert(RefreshTokenRecord {
                token_id,
                family_id,
                user_id: user.user_id,
                token_sha256: digest,
                issued_at: now,
                expires_at,
                revoked_at: None,
                replaced_by: None,
            })
            .await?;
        let (access_token, claims) = self.jwt.issue_access_token(user, family_id, now)?;
        Ok(TokenPair {
            access_token,
            claims,
            refresh_token: raw,
            refresh_expires_at: expires_at,
        })
    }
}

pub fn invalid_credentials() -> TriageError {
    TriageError::new(
        TriageErrorCode::InvalidCredentials,
        "invalid username or password",
    )
}

pub fn invalid_refresh_token() -> TriageError {
    TriageError::new(
        TriageErrorCode::InvalidRefreshToken,
        "refresh token is invalid or expired",
    )
}

fn account_locked(locked_until: Option<DateTime<Utc>>, now: DateTime<Utc>) -> TriageError {
    let until = locked_until.unwrap_or(now);
    TriageError::new(
        TriageErrorCode::AccountLocked,
        "account is temporarily locked after repeated failed logins",
    )
    .with_details(serde_json::json!({ "locked_until": until.to_rfc3339() }))
}

/// Role of an already-verified principal (helper for handlers and tests).
pub fn principal_role(principal: &Principal) -> Role {
    principal.role
}
