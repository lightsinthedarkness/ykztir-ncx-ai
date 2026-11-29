//! Repository ports for identity and refresh tokens (spec §7).
//!
//! Task 2 ships the traits plus in-memory fakes so auth logic is fully testable offline;
//! Task 3 adds the thin sqlx adapters and the remaining repositories.

use chrono::{DateTime, Utc};
use tokio::sync::Mutex;
use uuid::Uuid;

use crate::auth::rbac::Role;
use crate::error::{TriageError, TriageErrorCode};

#[derive(Debug, Clone, PartialEq, Eq)]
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
    async fn revoke_family(
        &self,
        family_id: Uuid,
        revoked_at: DateTime<Utc>,
    ) -> Result<u64, TriageError>;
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
        Ok(self
            .users
            .lock()
            .await
            .iter()
            .find(|user| user.username == username)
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
}
