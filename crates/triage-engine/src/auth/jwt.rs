//! HS256 access tokens with strict claim validation (spec §7).
//!
//! `fid` (refresh-token family id) travels in the token so logout can revoke the whole
//! family without a request body.

use std::fmt;

use chrono::{DateTime, Utc};
use jsonwebtoken::{Algorithm, DecodingKey, EncodingKey, Header, Validation};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::auth::rbac::Role;
use crate::config::{TriageConfig, MAX_ACCESS_TOKEN_TTL_SECS, MIN_JWT_SECRET_BYTES};
use crate::db::UserRecord;
use crate::error::{TriageError, TriageErrorCode};

/// Allowed clock skew for `iat` in the future (expiry itself has zero leeway).
pub const MAX_CLOCK_SKEW_SECS: i64 = 60;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AccessClaims {
    pub sub: Uuid,
    pub role: String,
    pub fid: Uuid,
    pub jti: Uuid,
    pub iat: i64,
    pub exp: i64,
    pub iss: String,
    pub aud: String,
}

impl AccessClaims {
    pub fn role(&self) -> Result<Role, TriageError> {
        Role::parse(&self.role).ok_or_else(|| {
            TriageError::new(
                TriageErrorCode::Unauthorized,
                "token carries an unknown role",
            )
        })
    }
}

#[derive(Clone)]
pub struct JwtConfig {
    pub secret: String,
    pub issuer: String,
    pub audience: String,
    pub access_token_ttl_secs: u64,
}

/// Redacts the signing secret so `{:?}` on a config cannot leak it.
impl fmt::Debug for JwtConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("JwtConfig")
            .field("secret", &"<REDACTED>")
            .field("issuer", &self.issuer)
            .field("audience", &self.audience)
            .field("access_token_ttl_secs", &self.access_token_ttl_secs)
            .finish()
    }
}

impl JwtConfig {
    pub fn from_triage_config(config: &TriageConfig) -> Self {
        Self {
            secret: config.jwt_secret.clone(),
            issuer: config.jwt_issuer.clone(),
            audience: config.jwt_audience.clone(),
            access_token_ttl_secs: config.access_token_ttl_secs,
        }
    }

    pub fn validate(&self) -> Result<(), TriageError> {
        if self.secret.len() < MIN_JWT_SECRET_BYTES {
            return Err(TriageError::new(
                TriageErrorCode::ConfigInvalid,
                format!("JWT secret must be at least {MIN_JWT_SECRET_BYTES} bytes"),
            ));
        }
        if self.secret != self.secret.trim() {
            return Err(TriageError::new(
                TriageErrorCode::ConfigInvalid,
                "JWT secret must not have surrounding whitespace",
            ));
        }
        if self.issuer.trim().is_empty() || self.issuer != self.issuer.trim() {
            return Err(TriageError::new(
                TriageErrorCode::ConfigInvalid,
                "JWT issuer must be non-empty and trimmed",
            ));
        }
        if self.audience.trim().is_empty() || self.audience != self.audience.trim() {
            return Err(TriageError::new(
                TriageErrorCode::ConfigInvalid,
                "JWT audience must be non-empty and trimmed",
            ));
        }
        if self.access_token_ttl_secs == 0 || self.access_token_ttl_secs > MAX_ACCESS_TOKEN_TTL_SECS
        {
            return Err(TriageError::new(
                TriageErrorCode::ConfigInvalid,
                format!("access_token_ttl_secs must be within 1..={MAX_ACCESS_TOKEN_TTL_SECS}"),
            ));
        }
        Ok(())
    }
}

pub struct JwtSigner {
    config: JwtConfig,
    encoding: EncodingKey,
    decoding: DecodingKey,
}

impl JwtSigner {
    pub fn new(config: JwtConfig) -> Result<Self, TriageError> {
        config.validate()?;
        let key = config.secret.as_bytes();
        let encoding = EncodingKey::from_secret(key).map_err(|err| {
            TriageError::new(
                TriageErrorCode::ConfigInvalid,
                format!("invalid JWT signing secret: {err}"),
            )
        })?;
        let decoding = DecodingKey::from_secret(key).map_err(|err| {
            TriageError::new(
                TriageErrorCode::ConfigInvalid,
                format!("invalid JWT verification secret: {err}"),
            )
        })?;
        Ok(Self {
            config,
            encoding,
            decoding,
        })
    }

    pub fn config(&self) -> &JwtConfig {
        &self.config
    }

    pub fn issue_access_token(
        &self,
        user: &UserRecord,
        family_id: Uuid,
        now: DateTime<Utc>,
    ) -> Result<(String, AccessClaims), TriageError> {
        let iat = now.timestamp();
        let claims = AccessClaims {
            sub: user.user_id,
            role: user.role.as_str().to_string(),
            fid: family_id,
            jti: Uuid::new_v4(),
            iat,
            exp: iat + self.config.access_token_ttl_secs as i64,
            iss: self.config.issuer.clone(),
            aud: self.config.audience.clone(),
        };
        let token = jsonwebtoken::encode(&Header::new(Algorithm::HS256), &claims, &self.encoding)
            .map_err(|err| {
            TriageError::new(
                TriageErrorCode::Internal,
                format!("access token encoding failed: {err}"),
            )
        })?;
        Ok((token, claims))
    }

    pub fn verify_access_token(
        &self,
        token: &str,
        now: DateTime<Utc>,
    ) -> Result<AccessClaims, TriageError> {
        if token.trim().is_empty() {
            return Err(unauthorized("empty bearer token"));
        }
        let mut validation = Validation::new(Algorithm::HS256);
        validation.leeway = 0;
        validation.set_issuer(&[self.config.issuer.as_str()]);
        validation.set_audience(&[self.config.audience.as_str()]);

        let data = jsonwebtoken::decode::<AccessClaims>(token, &self.decoding, &validation)
            .map_err(|err| match err.kind() {
                jsonwebtoken::errors::ErrorKind::ExpiredSignature => unauthorized("token expired"),
                _ => unauthorized("token signature or claims are invalid"),
            })?;
        let claims = data.claims;
        let now_ts = now.timestamp();
        if claims.exp <= now_ts {
            return Err(unauthorized("token expired"));
        }
        if claims.iat > now_ts + MAX_CLOCK_SKEW_SECS {
            return Err(unauthorized("token issued in the future"));
        }
        claims.role()?;
        Ok(claims)
    }
}

pub fn unauthorized(message: impl Into<String>) -> TriageError {
    TriageError::new(TriageErrorCode::Unauthorized, message)
}
