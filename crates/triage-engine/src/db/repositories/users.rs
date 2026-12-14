//! `UserRepository` over PostgreSQL (the trait and the fake live in `crate::db`).

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use sqlx::{PgPool, Row};
use uuid::Uuid;

use crate::auth::rbac::Role;
use crate::db::{map_db_error, UserRecord, UserRepository};
use crate::error::{TriageError, TriageErrorCode};

#[derive(Clone)]
pub struct SqlxUserRepository {
    pool: PgPool,
}

impl SqlxUserRepository {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    fn row_to_user(row: &sqlx::postgres::PgRow) -> Result<UserRecord, TriageError> {
        let role_raw: String = row.get("role");
        let role = Role::parse(&role_raw).ok_or_else(|| {
            TriageError::new(
                TriageErrorCode::Internal,
                "database returned an unknown Role",
            )
        })?;
        Ok(UserRecord {
            user_id: row.get("user_id"),
            username: row.get("username"),
            password_hash: row.get("password_hash"),
            role,
            is_active: row.get("is_active"),
            failed_login_count: u32::try_from(row.get::<i32, _>("failed_login_count")).unwrap_or(0),
            locked_until: row.get::<Option<DateTime<Utc>>, _>("locked_until"),
        })
    }
}

#[async_trait]
impl UserRepository for SqlxUserRepository {
    async fn find_by_username(&self, username: &str) -> Result<Option<UserRecord>, TriageError> {
        let row = sqlx::query("SELECT user_id, username, password_hash, role, is_active, failed_login_count, locked_until FROM users WHERE lower(username) = lower($1)")
        .bind(username)
        .fetch_optional(&self.pool)
        .await
        .map_err(|err| map_db_error("find user by username", err))?;
        match row {
            Some(row) => Self::row_to_user(&row).map(Some),
            None => Ok(None),
        }
    }

    async fn find_by_id(&self, user_id: Uuid) -> Result<Option<UserRecord>, TriageError> {
        let row = sqlx::query("SELECT user_id, username, password_hash, role, is_active, failed_login_count, locked_until FROM users WHERE user_id = $1")
        .bind(user_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(|err| map_db_error("find user by id", err))?;
        match row {
            Some(row) => Self::row_to_user(&row).map(Some),
            None => Ok(None),
        }
    }

    async fn record_failed_login(
        &self,
        user_id: Uuid,
        failed_login_count: u32,
        locked_until: Option<DateTime<Utc>>,
    ) -> Result<(), TriageError> {
        sqlx::query(
            "UPDATE users SET failed_login_count = $2, locked_until = $3, updated_at = now() \
             WHERE user_id = $1",
        )
        .bind(user_id)
        .bind(i32::try_from(failed_login_count).unwrap_or(i32::MAX))
        .bind(locked_until)
        .execute(&self.pool)
        .await
        .map_err(|err| map_db_error("record failed login", err))?;
        Ok(())
    }

    async fn increment_failed_login(
        &self,
        user_id: Uuid,
        max_failed_logins: u32,
        now: DateTime<Utc>,
        lockout_until: DateTime<Utc>,
    ) -> Result<(u32, Option<DateTime<Utc>>), TriageError> {
        let row = sqlx::query(
            "UPDATE users \
             SET failed_login_count = CASE \
                     WHEN locked_until IS NOT NULL AND locked_until <= $4 THEN 1 \
                     ELSE failed_login_count + 1 \
                 END, \
                 locked_until = CASE \
                     WHEN (CASE WHEN locked_until IS NOT NULL AND locked_until <= $4 THEN 1 ELSE failed_login_count + 1 END) >= $2 THEN $3 \
                     WHEN locked_until IS NOT NULL AND locked_until <= $4 THEN NULL \
                     ELSE locked_until \
                 END, \
                 updated_at = $4 \
             WHERE user_id = $1 \
             RETURNING failed_login_count, locked_until",
        )
        .bind(user_id)
        .bind(i32::try_from(max_failed_logins).unwrap_or(i32::MAX))
        .bind(lockout_until)
        .bind(now)
        .fetch_one(&self.pool)
        .await
        .map_err(|err| map_db_error("increment failed login", err))?;
        let attempts = u32::try_from(row.get::<i32, _>("failed_login_count")).unwrap_or(0);
        let locked_until = row.get::<Option<DateTime<Utc>>, _>("locked_until");
        Ok((attempts, locked_until))
    }

    async fn reset_failures(&self, user_id: Uuid) -> Result<(), TriageError> {
        sqlx::query(
            "UPDATE users SET failed_login_count = 0, locked_until = NULL, updated_at = now() \
             WHERE user_id = $1",
        )
        .bind(user_id)
        .execute(&self.pool)
        .await
        .map_err(|err| map_db_error("reset login failures", err))?;
        Ok(())
    }
}
