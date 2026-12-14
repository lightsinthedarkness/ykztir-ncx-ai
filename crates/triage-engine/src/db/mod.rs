//! Repository ports for identity and refresh tokens (spec §7).
//!
//! Task 2 ships the traits plus in-memory fakes so auth logic is fully testable offline;
//! Task 3 adds the thin sqlx adapters and the remaining repositories.

use std::fmt;

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine as _;
use chrono::{DateTime, TimeZone, Utc};
use tokio::sync::Mutex;
use uuid::Uuid;

use crate::auth::rbac::Role;
use crate::error::{TriageError, TriageErrorCode};

pub mod pool;
pub mod repositories;

/// Maximum page size accepted by any keyset-paginated listing.
pub const MAX_PAGE_LIMIT: i64 = 100;

pub fn clamp_limit(limit: i64) -> i64 {
    limit.clamp(1, MAX_PAGE_LIMIT)
}

/// Opaque keyset cursor: `base64url(micros|id)`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PageCursor {
    /// Microseconds since the Unix epoch: PostgreSQL `TIMESTAMPTZ` is microsecond precise,
    /// so millisecond truncation would skip rows inside the same millisecond.
    pub timestamp_micros: i64,
    pub id: String,
}

impl PageCursor {
    pub fn new(timestamp: DateTime<Utc>, id: impl Into<String>) -> Self {
        Self {
            timestamp_micros: timestamp.timestamp_micros(),
            id: id.into(),
        }
    }

    pub fn encode(&self) -> String {
        URL_SAFE_NO_PAD.encode(format!("{}|{}", self.timestamp_micros, self.id))
    }

    pub fn decode(raw: &str) -> Result<Self, TriageError> {
        let bytes = URL_SAFE_NO_PAD.decode(raw.trim()).map_err(|_| {
            TriageError::new(
                TriageErrorCode::InvalidArgument,
                "cursor is not valid base64url",
            )
        })?;
        let text = String::from_utf8(bytes).map_err(|_| {
            TriageError::new(
                TriageErrorCode::InvalidArgument,
                "cursor is not valid UTF-8",
            )
        })?;
        let (micros, id) = text.split_once('|').ok_or_else(|| {
            TriageError::new(TriageErrorCode::InvalidArgument, "cursor is malformed")
        })?;
        let timestamp_micros = micros.parse::<i64>().map_err(|_| {
            TriageError::new(
                TriageErrorCode::InvalidArgument,
                "cursor timestamp is malformed",
            )
        })?;
        if id.is_empty() {
            return Err(TriageError::new(
                TriageErrorCode::InvalidArgument,
                "cursor id is empty",
            ));
        }
        Ok(Self {
            timestamp_micros,
            id: id.to_string(),
        })
    }

    pub fn timestamp(&self) -> Result<DateTime<Utc>, TriageError> {
        Utc.timestamp_micros(self.timestamp_micros)
            .single()
            .ok_or_else(|| {
                TriageError::new(
                    TriageErrorCode::InvalidArgument,
                    "cursor timestamp is out of range",
                )
            })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Page<T> {
    pub items: Vec<T>,
    pub next_cursor: Option<String>,
}

impl<T> Page<T> {
    pub fn new(items: Vec<T>, next_cursor: Option<String>) -> Self {
        Self { items, next_cursor }
    }

    pub fn empty() -> Self {
        Self {
            items: Vec::new(),
            next_cursor: None,
        }
    }
}

/// Maps a `sqlx` failure onto the engine taxonomy.
///
/// The raw driver error (which can contain SQL text, column names or constraint details) is
/// logged server-side only; the client-visible message is always generic.
pub fn map_db_error(context: &str, err: sqlx::Error) -> TriageError {
    tracing::error!(context = context, error = %err, "database operation failed");
    match &err {
        sqlx::Error::RowNotFound => TriageError::new(
            TriageErrorCode::Internal,
            format!("{context}: record not found"),
        ),
        sqlx::Error::PoolTimedOut => TriageError::new(
            TriageErrorCode::DependencyUnavailable,
            format!("{context}: database connection pool timed out"),
        ),
        sqlx::Error::Io(_) | sqlx::Error::PoolClosed => TriageError::new(
            TriageErrorCode::DependencyUnavailable,
            format!("{context}: database unavailable"),
        ),
        sqlx::Error::Database(db_err) => match db_err.code().as_deref() {
            Some("23514") => TriageError::new(
                TriageErrorCode::InvalidArgument,
                format!("{context}: constraint violation"),
            ),
            Some("23503") => TriageError::new(
                TriageErrorCode::Internal,
                format!("{context}: referential integrity violation"),
            ),
            _ => TriageError::new(
                TriageErrorCode::Internal,
                format!("{context}: database error"),
            ),
        },
        _ => TriageError::new(
            TriageErrorCode::Internal,
            format!("{context}: database error"),
        ),
    }
}

/// True when `err` is a unique violation raised by the named constraint.
pub fn is_unique_violation(err: &sqlx::Error, constraint: &str) -> bool {
    match err {
        sqlx::Error::Database(db_err) => {
            db_err.code().as_deref() == Some("23505")
                && db_err
                    .constraint()
                    .map(|name| name == constraint)
                    .unwrap_or(false)
        }
        _ => false,
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct UserRecord {
    pub user_id: Uuid,
    pub username: String,
    /// argon2id PHC string; never logged, never serialized to clients.
    pub password_hash: String,
    pub role: Role,
    pub is_active: bool,
    pub failed_login_count: u32,
    pub locked_until: Option<DateTime<Utc>>,
}

/// Redacts the stored password hash so `{:?}` on a user cannot leak it.
impl fmt::Debug for UserRecord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("UserRecord")
            .field("user_id", &self.user_id)
            .field("username", &self.username)
            .field("password_hash", &"<REDACTED>")
            .field("role", &self.role)
            .field("is_active", &self.is_active)
            .field("failed_login_count", &self.failed_login_count)
            .field("locked_until", &self.locked_until)
            .finish()
    }
}

impl UserRecord {
    pub fn new(
        user_id: Uuid,
        username: impl Into<String>,
        password_hash: impl Into<String>,
        role: Role,
    ) -> Self {
        Self {
            user_id,
            username: username.into(),
            password_hash: password_hash.into(),
            role,
            is_active: true,
            failed_login_count: 0,
            locked_until: None,
        }
    }

    pub fn is_locked(&self, now: DateTime<Utc>) -> bool {
        matches!(self.locked_until, Some(until) if until > now)
    }
}

#[async_trait::async_trait]
pub trait UserRepository: Send + Sync {
    async fn find_by_username(&self, username: &str) -> Result<Option<UserRecord>, TriageError>;
    async fn find_by_id(&self, user_id: Uuid) -> Result<Option<UserRecord>, TriageError>;
    async fn record_failed_login(
        &self,
        user_id: Uuid,
        failed_login_count: u32,
        locked_until: Option<DateTime<Utc>>,
    ) -> Result<(), TriageError>;
    /// Atomically increments `failed_login_count` and sets `locked_until` once
    /// `max_failed_logins` is reached, returning the updated `(attempts, locked_until)`.
    async fn increment_failed_login(
        &self,
        user_id: Uuid,
        max_failed_logins: u32,
        now: DateTime<Utc>,
        lockout_until: DateTime<Utc>,
    ) -> Result<(u32, Option<DateTime<Utc>>), TriageError>;
    async fn reset_failures(&self, user_id: Uuid) -> Result<(), TriageError>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RefreshTokenRecord {
    pub token_id: Uuid,
    pub family_id: Uuid,
    pub user_id: Uuid,
    pub token_sha256: [u8; 32],
    pub issued_at: DateTime<Utc>,
    pub expires_at: DateTime<Utc>,
    pub revoked_at: Option<DateTime<Utc>>,
    pub replaced_by: Option<Uuid>,
}

#[async_trait::async_trait]
pub trait RefreshTokenRepository: Send + Sync {
    async fn insert(&self, record: RefreshTokenRecord) -> Result<(), TriageError>;
    async fn find_by_hash(
        &self,
        token_sha256: &[u8; 32],
    ) -> Result<Option<RefreshTokenRecord>, TriageError>;
    async fn revoke(
        &self,
        token_id: Uuid,
        revoked_at: DateTime<Utc>,
        replaced_by: Option<Uuid>,
    ) -> Result<(), TriageError>;

    /// Atomically inserts `new_record` and revokes `old_token_id` in the same critical
    /// section, returning `false` when the old token was already revoked.
    ///
    /// The insert happens first so the `replaced_by` foreign key is always satisfiable, and
    /// the revocation is a compare-and-set (`revoked_at IS NULL`), which closes the
    /// concurrent-refresh TOCTOU window.
    async fn rotate(
        &self,
        old_token_id: Uuid,
        new_record: RefreshTokenRecord,
        now: DateTime<Utc>,
    ) -> Result<bool, TriageError>;
    async fn revoke_family(
        &self,
        family_id: Uuid,
        revoked_at: DateTime<Utc>,
    ) -> Result<u64, TriageError>;

    /// Returns `true` when `family_id` exists in the store and every token in that family
    /// has been revoked (logout or replay revocation). Returns `false` for unknown families
    /// so stateless test tokens remain valid.
    async fn is_family_revoked(
        &self,
        _user_id: Uuid,
        _family_id: Uuid,
    ) -> Result<bool, TriageError> {
        Ok(false)
    }

    /// Earliest `issued_at` for `family_id`, used to cap sliding refresh lifetimes.
    async fn family_origin_issued_at(
        &self,
        _family_id: Uuid,
    ) -> Result<Option<DateTime<Utc>>, TriageError> {
        Ok(None)
    }
}

fn not_found(message: &str) -> TriageError {
    TriageError::new(TriageErrorCode::Internal, message)
}

#[derive(Debug, Default)]
pub struct InMemoryUserRepository {
    users: Mutex<Vec<UserRecord>>,
}

impl InMemoryUserRepository {
    pub fn new(users: Vec<UserRecord>) -> Self {
        Self {
            users: Mutex::new(users),
        }
    }

    pub async fn get(&self, user_id: Uuid) -> Option<UserRecord> {
        self.users
            .lock()
            .await
            .iter()
            .find(|u| u.user_id == user_id)
            .cloned()
    }

    pub async fn insert(&self, user: UserRecord) {
        self.users.lock().await.push(user);
    }
}

#[async_trait::async_trait]
impl UserRepository for InMemoryUserRepository {
    async fn find_by_username(&self, username: &str) -> Result<Option<UserRecord>, TriageError> {
        // Mirrors `lower(username)` semantics of 0001_auth.sql so case variations cannot
        // create shadow accounts or bypass per-username rate limiting.
        Ok(self
            .users
            .lock()
            .await
            .iter()
            .find(|user| user.username.eq_ignore_ascii_case(username))
            .cloned())
    }

    async fn find_by_id(&self, user_id: Uuid) -> Result<Option<UserRecord>, TriageError> {
        Ok(self.get(user_id).await)
    }

    async fn record_failed_login(
        &self,
        user_id: Uuid,
        failed_login_count: u32,
        locked_until: Option<DateTime<Utc>>,
    ) -> Result<(), TriageError> {
        let mut users = self.users.lock().await;
        let user = users
            .iter_mut()
            .find(|user| user.user_id == user_id)
            .ok_or_else(|| not_found("user disappeared during failed-login update"))?;
        user.failed_login_count = failed_login_count;
        user.locked_until = locked_until;
        Ok(())
    }

    async fn increment_failed_login(
        &self,
        user_id: Uuid,
        max_failed_logins: u32,
        now: DateTime<Utc>,
        lockout_until: DateTime<Utc>,
    ) -> Result<(u32, Option<DateTime<Utc>>), TriageError> {
        let mut users = self.users.lock().await;
        let user = users
            .iter_mut()
            .find(|user| user.user_id == user_id)
            .ok_or_else(|| not_found("user disappeared during failed-login update"))?;
        let lockout_expired = user.locked_until.is_some_and(|until| until <= now);
        if lockout_expired {
            user.failed_login_count = 1;
            user.locked_until = None;
        } else {
            user.failed_login_count = user.failed_login_count.saturating_add(1);
        }
        if user.failed_login_count >= max_failed_logins {
            user.locked_until = Some(lockout_until);
        }
        Ok((user.failed_login_count, user.locked_until))
    }

    async fn reset_failures(&self, user_id: Uuid) -> Result<(), TriageError> {
        let mut users = self.users.lock().await;
        let user = users
            .iter_mut()
            .find(|user| user.user_id == user_id)
            .ok_or_else(|| not_found("user disappeared during failure reset"))?;
        user.failed_login_count = 0;
        user.locked_until = None;
        Ok(())
    }
}

#[derive(Debug, Default)]
pub struct InMemoryRefreshTokenRepository {
    tokens: Mutex<Vec<RefreshTokenRecord>>,
}

impl InMemoryRefreshTokenRepository {
    pub fn new() -> Self {
        Self::default()
    }

    pub async fn all(&self) -> Vec<RefreshTokenRecord> {
        self.tokens.lock().await.clone()
    }

    pub async fn by_id(&self, token_id: Uuid) -> Option<RefreshTokenRecord> {
        self.tokens
            .lock()
            .await
            .iter()
            .find(|token| token.token_id == token_id)
            .cloned()
    }
}

#[async_trait::async_trait]
impl RefreshTokenRepository for InMemoryRefreshTokenRepository {
    async fn insert(&self, record: RefreshTokenRecord) -> Result<(), TriageError> {
        let mut tokens = self.tokens.lock().await;
        if tokens
            .iter()
            .any(|token| token.token_sha256 == record.token_sha256)
        {
            return Err(TriageError::new(
                TriageErrorCode::Internal,
                "refresh token hash collision detected",
            ));
        }
        tokens.push(record);
        Ok(())
    }

    async fn find_by_hash(
        &self,
        token_sha256: &[u8; 32],
    ) -> Result<Option<RefreshTokenRecord>, TriageError> {
        Ok(self
            .tokens
            .lock()
            .await
            .iter()
            .find(|token| &token.token_sha256 == token_sha256)
            .cloned())
    }

    async fn revoke(
        &self,
        token_id: Uuid,
        revoked_at: DateTime<Utc>,
        replaced_by: Option<Uuid>,
    ) -> Result<(), TriageError> {
        let mut tokens = self.tokens.lock().await;
        let token = tokens
            .iter_mut()
            .find(|token| token.token_id == token_id)
            .ok_or_else(|| not_found("refresh token disappeared during revoke"))?;
        if token.revoked_at.is_none() {
            token.revoked_at = Some(revoked_at);
        }
        token.replaced_by = replaced_by;
        Ok(())
    }

    async fn rotate(
        &self,
        old_token_id: Uuid,
        new_record: RefreshTokenRecord,
        now: DateTime<Utc>,
    ) -> Result<bool, TriageError> {
        let mut tokens = self.tokens.lock().await;
        if tokens
            .iter()
            .any(|token| token.token_sha256 == new_record.token_sha256)
        {
            return Err(TriageError::new(
                TriageErrorCode::Internal,
                "refresh token hash collision detected",
            ));
        }
        let index = tokens
            .iter()
            .position(|token| token.token_id == old_token_id)
            .ok_or_else(|| not_found("refresh token disappeared during rotate"))?;
        if tokens[index].revoked_at.is_some() {
            return Ok(false);
        }
        let new_token_id = new_record.token_id;
        tokens.push(new_record);
        let old = &mut tokens[index];
        old.revoked_at = Some(now);
        old.replaced_by = Some(new_token_id);
        Ok(true)
    }

    async fn revoke_family(
        &self,
        family_id: Uuid,
        revoked_at: DateTime<Utc>,
    ) -> Result<u64, TriageError> {
        let mut revoked = 0;
        for token in self.tokens.lock().await.iter_mut() {
            if token.family_id == family_id && token.revoked_at.is_none() {
                token.revoked_at = Some(revoked_at);
                revoked += 1;
            }
        }
        Ok(revoked)
    }

    async fn is_family_revoked(&self, user_id: Uuid, family_id: Uuid) -> Result<bool, TriageError> {
        let tokens = self.tokens.lock().await;
        let mut saw_family = false;
        for token in tokens.iter() {
            if token.user_id == user_id && token.family_id == family_id {
                saw_family = true;
                if token.revoked_at.is_none() {
                    return Ok(false);
                }
            }
        }
        Ok(saw_family)
    }

    async fn family_origin_issued_at(
        &self,
        family_id: Uuid,
    ) -> Result<Option<DateTime<Utc>>, TriageError> {
        let tokens = self.tokens.lock().await;
        Ok(tokens
            .iter()
            .filter(|t| t.family_id == family_id)
            .map(|t| t.issued_at)
            .min())
    }
}
