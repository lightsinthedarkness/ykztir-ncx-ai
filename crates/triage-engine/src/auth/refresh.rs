//! Opaque refresh-token helpers (spec §7).
//!
//! Tokens are 32 random bytes from the OS CSPRNG (two UUIDv4 draws, 244 bits) encoded as
//! base64url. Only the SHA-256 digest is ever stored; the raw value never reaches a log,
//! an audit row or the database.

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine as _;
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::error::{TriageError, TriageErrorCode};

pub const REFRESH_TOKEN_BYTES: usize = 32;
const UUID_BYTES: usize = 16;

/// Returns a fresh opaque refresh token. Infallible: `uuid` v4 draws come from the OS RNG.
pub fn generate_refresh_token() -> String {
    let mut bytes = [0u8; REFRESH_TOKEN_BYTES];
    bytes[..UUID_BYTES].copy_from_slice(Uuid::new_v4().as_bytes());
    bytes[UUID_BYTES..].copy_from_slice(Uuid::new_v4().as_bytes());
    URL_SAFE_NO_PAD.encode(bytes)
}

pub fn hash_refresh_token(raw: &str) -> [u8; 32] {
    let digest = Sha256::digest(raw.as_bytes());
    let mut out = [0u8; 32];
    out.copy_from_slice(&digest);
    out
}

/// Structural check before hashing, so malformed input never becomes a lookup key.
pub fn validate_refresh_token_shape(raw: &str) -> Result<(), TriageError> {
    let decoded = URL_SAFE_NO_PAD.decode(raw.trim().as_bytes()).map_err(|_| {
        TriageError::new(
            TriageErrorCode::InvalidRefreshToken,
            "refresh token is malformed",
        )
    })?;
    if decoded.len() != REFRESH_TOKEN_BYTES {
        return Err(TriageError::new(
            TriageErrorCode::InvalidRefreshToken,
            "refresh token is malformed",
        ));
    }
    Ok(())
}
