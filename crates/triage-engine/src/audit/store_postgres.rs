//! PostgreSQL adapter for the hash-chained audit log (spec §4.3).
//!
//! Appends run inside one transaction that first takes
//! `pg_advisory_xact_lock(hashtext('ykztir.audit_log.chain'))`, then reads the chain head,
//! computes the hash in Rust and inserts the exact `recorded_at` that was hashed.

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use serde_json::Value;
use sqlx::types::Json;
use sqlx::{PgPool, Row};
use uuid::Uuid;

use crate::audit::chain::{
    build_record, genesis_hash, AuditAppend, AuditRecord, AuditStore, AUDIT_LOCK_NS,
    CHAIN_LOCK_NAME,
};
use crate::db::map_db_error;
use crate::error::{TriageError, TriageErrorCode};

#[derive(Clone)]
pub struct PostgresAuditStore {
    pool: PgPool,
}

impl PostgresAuditStore {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    pub fn pool(&self) -> &PgPool {
        &self.pool
    }

    fn row_to_record(row: &sqlx::postgres::PgRow) -> AuditRecord {
        let payload: Json<Value> = row.get("payload");
        AuditRecord {
            seq: row.get("seq"),
            recorded_at: row.get("recorded_at"),
            event_type: row.get("event_type"),
            actor_user_id: row.get::<Option<Uuid>, _>("actor_user_id"),
            session_id: row.get::<Option<Uuid>, _>("session_id"),
            request_id: row.get("request_id"),
            payload: payload.0,
            prev_hash: row.get("prev_hash"),
            record_hash: row.get("record_hash"),
        }
    }
}

#[async_trait]
impl AuditStore for PostgresAuditStore {
    async fn append_chained(
        &self,
        append: AuditAppend,
        recorded_at: DateTime<Utc>,
    ) -> Result<i64, TriageError> {
        append.validate()?;
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|err| map_db_error("begin audit transaction", err))?;

        sqlx::query("SELECT pg_advisory_xact_lock($1::int4, hashtext($2))")
            .bind(AUDIT_LOCK_NS)
            .bind(CHAIN_LOCK_NAME)
            .execute(&mut *tx)
            .await
            .map_err(|err| map_db_error("lock audit chain", err))?;

        let head = sqlx::query("SELECT record_hash FROM audit_log ORDER BY seq DESC LIMIT 1")
            .fetch_optional(&mut *tx)
            .await
            .map_err(|err| map_db_error("read audit head", err))?;
        let prev_hash = head
            .map(|row| row.get::<String, _>("record_hash"))
            .unwrap_or_else(genesis_hash);

        let record = build_record(&prev_hash, &append, recorded_at)?;
        let seq: i64 = sqlx::query(
            "INSERT INTO audit_log \
             (recorded_at, event_type, actor_user_id, session_id, request_id, payload, prev_hash, record_hash) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8) RETURNING seq",
        )
        .bind(record.recorded_at)
        .bind(&record.event_type)
        .bind(record.actor_user_id)
        .bind(record.session_id)
        .bind(&record.request_id)
        .bind(Json(&record.payload))
        .bind(&record.prev_hash)
        .bind(&record.record_hash)
        .fetch_one(&mut *tx)
        .await
        .map_err(|err| map_db_error("append audit row", err))?
        .get("seq");

        tx.commit()
            .await
            .map_err(|err| map_db_error("commit audit transaction", err))?;
        Ok(seq)
    }

    async fn fetch_range(
        &self,
        from_seq: i64,
        to_seq: i64,
    ) -> Result<Vec<AuditRecord>, TriageError> {
        let rows = sqlx::query("SELECT seq, recorded_at, event_type, actor_user_id, session_id, request_id, payload, prev_hash, record_hash FROM audit_log WHERE seq BETWEEN $1 AND $2 ORDER BY seq ASC")
        .bind(from_seq)
        .bind(to_seq)
        .fetch_all(&self.pool)
        .await
        .map_err(|err| map_db_error("fetch audit range", err))?;
        Ok(rows.iter().map(Self::row_to_record).collect())
    }

    async fn record_hash_at(&self, seq: i64) -> Result<Option<String>, TriageError> {
        let row = sqlx::query("SELECT record_hash FROM audit_log WHERE seq = $1")
            .bind(seq)
            .fetch_optional(&self.pool)
            .await
            .map_err(|err| map_db_error("read audit anchor", err))?;
        Ok(row.map(|row| row.get::<String, _>("record_hash")))
    }

    async fn head(&self) -> Result<Option<(i64, String)>, TriageError> {
        let row = sqlx::query("SELECT seq, record_hash FROM audit_log ORDER BY seq DESC LIMIT 1")
            .fetch_optional(&self.pool)
            .await
            .map_err(|err| map_db_error("read audit head", err))?;
        Ok(row.map(|row| {
            (
                row.get::<i64, _>("seq"),
                row.get::<String, _>("record_hash"),
            )
        }))
    }
}

/// Verifies the whole chain (or part of it) straight from the database.
pub async fn verify_chain(
    store: &PostgresAuditStore,
    from_seq: i64,
    to_seq: Option<i64>,
) -> Result<crate::audit::chain::AuditVerifyReport, TriageError> {
    let chain = crate::audit::chain::AuditChain::new(std::sync::Arc::new(store.clone()));
    let report = chain.verify(from_seq, to_seq).await?;
    if report.first_broken_seq.is_some() {
        return Err(TriageError::new(
            TriageErrorCode::AuditChainBroken,
            "audit chain verification failed",
        ));
    }
    Ok(report)
}
