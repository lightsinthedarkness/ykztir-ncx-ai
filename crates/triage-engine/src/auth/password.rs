//! argon2id password hashing with injectable cost parameters (spec §7).
//!
//! Production parameters are the ones recorded in the spec; tests inject a cheaper set so
//! the offline suite stays fast without weakening production.

use argon2::password_hash::phc::PasswordHash;
use argon2::password_hash::{PasswordHasher, PasswordVerifier};
use argon2::{Algorithm, Argon2, Params, Version};

use crate::error::{TriageError, TriageErrorCode};

pub const M_COST_KIB: u32 = 19_456;
pub const T_COST: u32 = 2;
pub const P_COST: u32 = 1;
pub const MIN_PASSWORD_LEN: usize = 8;
pub const MAX_PASSWORD_LEN: usize = 1_024;
const MIN_M_COST_KIB: u32 = 4_096;
/// PHC algorithm identifier that must appear in every stored hash.
pub const ARGON2ID_IDENT: &str = "argon2id";
const MAX_M_COST_KIB: u32 = 262_144;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Argon2Config {
    pub m_cost_kib: u32,
    pub t_cost: u32,
    pub p_cost: u32,
}

impl Default for Argon2Config {
    fn default() -> Self {
        Self::production()
    }
}

impl Argon2Config {
    pub fn production() -> Self {
        Self {
            m_cost_kib: M_COST_KIB,
            t_cost: T_COST,
            p_cost: P_COST,
        }
    }

    /// Cheap-but-valid parameters for offline tests (never used outside tests).
    pub fn fast() -> Self {
        Self {
            m_cost_kib: MIN_M_COST_KIB,
            t_cost: 1,
            p_cost: 1,
        }
    }

    pub fn validate(&self) -> Result<(), TriageError> {
        if !(MIN_M_COST_KIB..=MAX_M_COST_KIB).contains(&self.m_cost_kib) {
            return Err(TriageError::new(
                TriageErrorCode::ConfigInvalid,
                format!("argon2 m_cost must be within {MIN_M_COST_KIB}..={MAX_M_COST_KIB} KiB"),
            ));
        }
        if self.t_cost == 0 || self.t_cost > 16 {
            return Err(TriageError::new(
                TriageErrorCode::ConfigInvalid,
                "argon2 t_cost must be within 1..=16",
            ));
        }
        if self.p_cost == 0 || self.p_cost > 16 {
            return Err(TriageError::new(
                TriageErrorCode::ConfigInvalid,
                "argon2 p_cost must be within 1..=16",
            ));
        }
        Ok(())
    }

    fn hasher(&self) -> Result<Argon2<'static>, TriageError> {
        self.validate()?;
        let params =
            Params::new(self.m_cost_kib, self.t_cost, self.p_cost, None).map_err(|err| {
                TriageError::new(
                    TriageErrorCode::ConfigInvalid,
                    format!("invalid argon2 parameters: {err}"),
                )
            })?;
        Ok(Argon2::new(Algorithm::Argon2id, Version::V0x13, params))
    }

    /// Returns a PHC string. The password itself is never stored or logged.
    ///
    /// The salt is 16 random bytes drawn from the OS CSPRNG by `password-hash`'s own
    /// `getrandom` backend (the same OS entropy source that `rand_core::OsRng` wraps).
    pub fn hash_password(&self, password: &str) -> Result<String, TriageError> {
        validate_password(password)?;
        let hasher = self.hasher()?;
        hasher
            .hash_password(password.as_bytes())
            .map(|hash| hash.to_string())
            .map_err(|err| {
                TriageError::new(
                    TriageErrorCode::Internal,
                    format!("password hashing failed: {err}"),
                )
            })
    }

    /// Constant-time verification. A malformed stored hash is an internal error, not a
    /// credential mismatch.
    pub fn verify_password(&self, password: &str, phc_hash: &str) -> Result<bool, TriageError> {
        if password.len() > MAX_PASSWORD_LEN {
            return Ok(false);
        }
        let parsed = PasswordHash::new(phc_hash).map_err(|err| {
            TriageError::new(
                TriageErrorCode::Internal,
                format!("stored password hash is unreadable: {err}"),
            )
        })?;
        if parsed.algorithm.as_str() != ARGON2ID_IDENT {
            return Err(TriageError::new(
                TriageErrorCode::Internal,
                "stored password hash does not use argon2id",
            ));
        }
        match Argon2::default().verify_password(password.as_bytes(), &parsed) {
            Ok(()) => Ok(true),
            Err(argon2::password_hash::Error::PasswordInvalid) => Ok(false),
            Err(err) => Err(TriageError::new(
                TriageErrorCode::Internal,
                format!("password verification failed: {err}"),
            )),
        }
    }
}

pub fn validate_password(password: &str) -> Result<(), TriageError> {
    if password.len() < MIN_PASSWORD_LEN {
        return Err(TriageError::new(
            TriageErrorCode::InvalidArgument,
            format!("password must be at least {MIN_PASSWORD_LEN} characters"),
        ));
    }
    if password.len() > MAX_PASSWORD_LEN {
        return Err(TriageError::new(
            TriageErrorCode::InvalidArgument,
            format!("password must be at most {MAX_PASSWORD_LEN} bytes"),
        ));
    }
    Ok(())
}
