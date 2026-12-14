//! `RefreshTokenRepository` over PostgreSQL (spec §7; critical finding A1).

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use sqlx::{PgPool, Row};
use uuid::Uuid;

use crate::db::{map_db_error, RefreshTokenRecord, RefreshTokenRepository};
use crate::error::{TriageError, TriageErrorCode};

pub const TOKEN_HASH_LEN: usize = 32;

#[derive(Clone)]
pub struct SqlxRefreshTokenRepository {
    pool: PgPool,
}

impl SqlxRefreshTokenRepository {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    fn row_to_record(row: &sqlx::postgres::PgRow) -> Result<RefreshTokenRecord, TriageError> {
        let digest: Vec<u8> = row.get("token_sha256");
        if digest.len() != TOKEN_HASH_LEN {
            return Err(TriageError::new(
                TriageErrorCode::Internal,
                "stored refresh token digest has an unexpected length",
            ));
        }
        let mut token_sha256 = [0u8; TOKEN_HASH_LEN];
        token_sha256.copy_from_slice(&digest);
        Ok(RefreshTokenRecord {
            token_id: row.get("token_id"),
            family_id: row.get("family_id"),
            user_id: row.get("user_id"),
            token_sha256,
            issued_at: row.get::<DateTime<Utc>, _>("issued_at"),
            expires_at: row.get::<DateTime<Utc>, _>("expires_at"),
            revoked_at: row.get::<Option<DateTime<Utc>>, _>("revoked_at"),
            replaced_by: row.get::<Option<Uuid>, _>("replaced_by"),
        })
    }
}

#[async_trait]
impl RefreshTokenRepository for SqlxRefreshTokenRepository {
    async fn insert(&self, record: RefreshTokenRecord) -> Result<(), TriageError> {
        sqlx::query(
            "INSERT INTO refresh_tokens \
             (token_id, family_id, user_id, token_sha256, issued_at, expires_at) \
             VALUES ($1, $2, $3, $4, $5, $6)",
        )
        .bind(record.token_id)
        .bind(record.family_id)
        .bind(record.user_id)
        .bind(record.token_sha256.as_slice())
        .bind(record.issued_at)
        .bind(record.expires_at)
        .execute(&self.pool)
        .await
        .map_err(|err| map_db_error("insert refresh token", err))?;
        Ok(())
    }

    async fn find_by_hash(
        &self,
        token_sha256: &[u8; TOKEN_HASH_LEN],
    ) -> Result<Option<RefreshTokenRecord>, TriageError> {
        let row = sqlx::query(
            "SELECT token_id, family_id, user_id, token_sha256, issued_at, expires_at, revoked_at, replaced_by \
             FROM refresh_tokens WHERE token_sha256 = $1",
        )
        .bind(token_sha256.as_slice())
        .fetch_optional(&self.pool)
        .await
        .map_err(|err| map_db_error("find refresh token", err))?;
        match row {
            Some(row) => Self::row_to_record(&row).map(Some),
            None => Ok(None),
        }
    }

    async fn revoke(
        &self,
        token_id: Uuid,
        revoked_at: DateTime<Utc>,
        replaced_by: Option<Uuid>,
    ) -> Result<(), TriageError> {
        sqlx::query(
            "UPDATE refresh_tokens SET revoked_at = COALESCE(revoked_at, $2), replaced_by = $3 \
             WHERE token_id = $1",
        )
        .bind(token_id)
        .bind(revoked_at)
        .bind(replaced_by)
        .execute(&self.pool)
        .await
        .map_err(|err| map_db_error("revoke refresh token", err))?;
        Ok(())
    }

    async fn revoke_family(
        &self,
        family_id: Uuid,
        revoked_at: DateTime<Utc>,
    ) -> Result<u64, TriageError> {
        let affected = sqlx::query(
            "UPDATE refresh_tokens SET revoked_at = $2 \
             WHERE family_id = $1 AND revoked_at IS NULL",
        )
        .bind(family_id)
        .bind(revoked_at)
        .execute(&self.pool)
        .await
        .map_err(|err| map_db_error("revoke refresh token family", err))?
        .rows_affected();
        Ok(affected)
    }

    async fn rotate(
        &self,
        old_token_id: Uuid,
        new_record: RefreshTokenRecord,
        now: DateTime<Utc>,
    ) -> Result<bool, TriageError> {
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|err| map_db_error("begin refresh rotation", err))?;

        // Lock the presented row so two concurrent refreshes serialise here.
        let locked =
            sqlx::query("SELECT token_id FROM refresh_tokens WHERE token_id = $1 FOR UPDATE")
                .bind(old_token_id)
                .fetch_optional(&mut *tx)
                .await
                .map_err(|err| map_db_error("lock refresh token for rotation", err))?;
        if locked.is_none() {
            tx.rollback()
                .await
                .map_err(|err| map_db_error("rollback unknown refresh rotation", err))?;
            return Ok(false);
        }

        // Insert first: the old row's `replaced_by` foreign key must already be satisfiable.
        sqlx::query(
            "INSERT INTO refresh_tokens \
             (token_id, family_id, user_id, token_sha256, issued_at, expires_at) \
             VALUES ($1, $2, $3, $4, $5, $6)",
        )
        .bind(new_record.token_id)
        .bind(new_record.family_id)
        .bind(new_record.user_id)
        .bind(new_record.token_sha256.as_slice())
        .bind(new_record.issued_at)
        .bind(new_record.expires_at)
        .execute(&mut *tx)
        .await
        .map_err(|err| map_db_error("insert rotated refresh token", err))?;

        let updated = sqlx::query(
            "UPDATE refresh_tokens SET revoked_at = $2, replaced_by = $3 \
             WHERE token_id = $1 AND revoked_at IS NULL",
        )
        .bind(old_token_id)
        .bind(now)
        .bind(new_record.token_id)
        .execute(&mut *tx)
        .await
        .map_err(|err| map_db_error("revoke rotated refresh token", err))?
        .rows_affected();

        if updated != 1 {
            // Lost the race (or the token was already revoked): discard the inserted row.
            tx.rollback()
                .await
                .map_err(|err| map_db_error("rollback lost refresh rotation", err))?;
            return Ok(false);
        }

        tx.commit()
            .await
            .map_err(|err| map_db_error("commit refresh rotation", err))?;
        Ok(true)
    }

    async fn is_family_revoked(&self, user_id: Uuid, family_id: Uuid) -> Result<bool, TriageError> {
        // Filtering on (user_id, family_id) uses the composite refresh_tokens_user_idx index.
        let row = sqlx::query(
            "SELECT EXISTS(SELECT 1 FROM refresh_tokens WHERE user_id = $1 AND family_id = $2) \
                AND NOT EXISTS(SELECT 1 FROM refresh_tokens WHERE user_id = $1 AND family_id = $2 AND revoked_at IS NULL) \
             AS revoked",
        )
        .bind(user_id)
        .bind(family_id)
        .fetch_one(&self.pool)
        .await
        .map_err(|err| map_db_error("check refresh family revoked", err))?;
        Ok(row.get::<bool, _>("revoked"))
    }

    async fn family_origin_issued_at(
        &self,
        family_id: Uuid,
    ) -> Result<Option<DateTime<Utc>>, TriageError> {
        let row = sqlx::query(
            "SELECT MIN(issued_at) AS origin_issued_at FROM refresh_tokens WHERE family_id = $1",
        )
        .bind(family_id)
        .fetch_one(&self.pool)
        .await
        .map_err(|err| map_db_error("query refresh family origin", err))?;
        Ok(row.get::<Option<DateTime<Utc>>, _>("origin_issued_at"))
    }
}
