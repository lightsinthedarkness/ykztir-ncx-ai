//! PostgreSQL (`sqlx 0.9.1`, `FOR UPDATE SKIP LOCKED`) durable job repository.

use chrono::{DateTime, Duration as ChronoDuration, Utc};
use sqlx::{PgPool, Row};
use uuid::Uuid;

use crate::db::{is_unique_violation, map_db_error, PageCursor};
use crate::error::{TriageError, TriageErrorCode};
use crate::jobs::{
    retry_backoff_secs, sanitize_error_code, validate_claim_args, validate_enqueue_input,
    DurableJobFilter, DurableJobKind, DurableJobPage, DurableJobRecord, DurableJobRepository,
    DurableJobStatus, EnqueueJobInput, EnqueueJobOutcome,
};

const ACTIVE_IDEMPOTENCY_INDEX: &str = "idx_durable_jobs_active_idempotency";
const MAX_ENQUEUE_CONFLICT_RETRIES: usize = 3;

#[derive(Debug, Clone)]
pub struct SqlxDurableJobRepository {
    pool: PgPool,
}

impl SqlxDurableJobRepository {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

fn db_err(err: sqlx::Error) -> TriageError {
    map_db_error("durable_jobs", err)
}

fn row_to_record(row: &sqlx::postgres::PgRow) -> Result<DurableJobRecord, TriageError> {
    let kind_str: String = row.try_get("job_kind").map_err(db_err)?;
    let status_str: String = row.try_get("status").map_err(db_err)?;
    Ok(DurableJobRecord {
        job_id: row.try_get("job_id").map_err(db_err)?,
        job_kind: DurableJobKind::parse_str(&kind_str)?,
        idempotency_key: row.try_get("idempotency_key").map_err(db_err)?,
        payload: row.try_get("payload").map_err(db_err)?,
        status: DurableJobStatus::parse_str(&status_str)?,
        priority: row.try_get("priority").map_err(db_err)?,
        attempts: row.try_get("attempts").map_err(db_err)?,
        max_attempts: row.try_get("max_attempts").map_err(db_err)?,
        run_after: row.try_get("run_after").map_err(db_err)?,
        leased_by: row.try_get("leased_by").map_err(db_err)?,
        lease_expires_at: row.try_get("lease_expires_at").map_err(db_err)?,
        last_error_code: row.try_get("last_error_code").map_err(db_err)?,
        created_at: row.try_get("created_at").map_err(db_err)?,
        updated_at: row.try_get("updated_at").map_err(db_err)?,
        finished_at: row.try_get("finished_at").map_err(db_err)?,
    })
}

#[async_trait::async_trait]
impl DurableJobRepository for SqlxDurableJobRepository {
    async fn enqueue(&self, input: EnqueueJobInput) -> Result<EnqueueJobOutcome, TriageError> {
        let (key, payload) = validate_enqueue_input(&input)?;
        let kind_str = input.job_kind.as_str();

        for _ in 0..MAX_ENQUEUE_CONFLICT_RETRIES {
            let job_id = Uuid::new_v4();
            let inserted_row = sqlx::query(
                "INSERT INTO durable_jobs \
                 (job_id, job_kind, idempotency_key, payload, status, priority, attempts, max_attempts, run_after, created_at, updated_at) \
                 VALUES ($1, $2, $3, $4, 'queued', $5, 0, $6, $7, $8, $8) \
                 ON CONFLICT (job_kind, idempotency_key) WHERE status IN ('queued', 'running') DO NOTHING \
                 RETURNING job_id, job_kind, idempotency_key, payload, status, priority, attempts, max_attempts, run_after, leased_by, lease_expires_at, last_error_code, created_at, updated_at, finished_at",
            )
            .bind(job_id)
            .bind(kind_str)
            .bind(&key)
            .bind(&payload)
            .bind(input.priority)
            .bind(input.max_attempts)
            .bind(input.run_after)
            .bind(input.now)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?;

            if let Some(row) = inserted_row {
                return Ok(EnqueueJobOutcome {
                    inserted: true,
                    job: row_to_record(&row)?,
                });
            }

            let existing_row = sqlx::query(
                "SELECT job_id, job_kind, idempotency_key, payload, status, priority, attempts, max_attempts, run_after, leased_by, lease_expires_at, last_error_code, created_at, updated_at, finished_at \
                 FROM durable_jobs \
                 WHERE job_kind = $1 AND idempotency_key = $2 AND status IN ('queued', 'running') \
                 LIMIT 1",
            )
            .bind(kind_str)
            .bind(&key)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?;
            if let Some(row) = existing_row {
                return Ok(EnqueueJobOutcome {
                    inserted: false,
                    job: row_to_record(&row)?,
                });
            }
        }

        Err(TriageError::new(
            TriageErrorCode::ReviewConflict,
            "concurrent job enqueue state changed repeatedly; retry enqueue",
        ))
    }

    async fn claim_next(
        &self,
        worker_id: &str,
        allowed_kinds: &[DurableJobKind],
        lease_secs: i64,
        now: DateTime<Utc>,
    ) -> Result<Option<DurableJobRecord>, TriageError> {
        let worker = validate_claim_args(worker_id, allowed_kinds, lease_secs)?;
        let kinds: Vec<String> = allowed_kinds
            .iter()
            .map(|k| k.as_str().to_string())
            .collect();
        let lease_expires_at = now + ChronoDuration::seconds(lease_secs);

        let mut tx = self.pool.begin().await.map_err(db_err)?;

        // Step 1: dead-letter expired running leases that reached max_attempts without blocking peers.
        sqlx::query(
            "WITH expired AS ( \
                 SELECT job_id FROM durable_jobs \
                 WHERE status = 'running' \
                   AND lease_expires_at <= $1 \
                   AND attempts >= max_attempts \
                   AND job_kind = ANY($2) \
                 FOR UPDATE SKIP LOCKED \
                 LIMIT 100 \
             ) \
             UPDATE durable_jobs \
             SET status = 'dead_letter', \
                 last_error_code = 'LEASE_EXPIRED', \
                 finished_at = $1, \
                 lease_expires_at = NULL, \
                 updated_at = $1 \
             FROM expired \
             WHERE durable_jobs.job_id = expired.job_id",
        )
        .bind(now)
        .bind(&kinds)
        .execute(&mut *tx)
        .await
        .map_err(db_err)?;

        // Step 2: select 1 claimable row via FOR UPDATE SKIP LOCKED.
        let picked = sqlx::query(
            "SELECT job_id FROM durable_jobs \
             WHERE job_kind = ANY($2) \
               AND ( \
                   (status = 'queued' AND run_after <= $1) \
                   OR (status = 'running' AND lease_expires_at <= $1 AND attempts < max_attempts) \
               ) \
             ORDER BY priority DESC, run_after ASC, created_at ASC \
             FOR UPDATE SKIP LOCKED \
             LIMIT 1",
        )
        .bind(now)
        .bind(&kinds)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db_err)?;

        let Some(picked_row) = picked else {
            tx.commit().await.map_err(db_err)?;
            return Ok(None);
        };
        let job_id: Uuid = picked_row.try_get("job_id").map_err(db_err)?;

        // Step 3: lease row and increment attempts.
        let claimed = sqlx::query(
            "UPDATE durable_jobs \
             SET status = 'running', \
                 attempts = attempts + 1, \
                 leased_by = $2, \
                 lease_expires_at = $3, \
                 updated_at = $1 \
             WHERE job_id = $4 \
             RETURNING job_id, job_kind, idempotency_key, payload, status, priority, attempts, max_attempts, run_after, leased_by, lease_expires_at, last_error_code, created_at, updated_at, finished_at",
        )
        .bind(now)
        .bind(&worker)
        .bind(lease_expires_at)
        .bind(job_id)
        .fetch_one(&mut *tx)
        .await
        .map_err(db_err)?;

        tx.commit().await.map_err(db_err)?;
        Ok(Some(row_to_record(&claimed)?))
    }

    async fn complete(
        &self,
        job_id: Uuid,
        worker_id: &str,
        expected_attempt: i32,
        now: DateTime<Utc>,
    ) -> Result<bool, TriageError> {
        let worker = worker_id.trim();
        let res = sqlx::query(
            "UPDATE durable_jobs \
             SET status = 'completed', \
                 lease_expires_at = NULL, \
                 finished_at = $4, \
                 updated_at = $4 \
             WHERE job_id = $1 \
               AND status = 'running' \
               AND leased_by = $2 \
               AND attempts = $3",
        )
        .bind(job_id)
        .bind(worker)
        .bind(expected_attempt)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(res.rows_affected() == 1)
    }

    async fn fail(
        &self,
        job_id: Uuid,
        worker_id: &str,
        expected_attempt: i32,
        error_code: &str,
        now: DateTime<Utc>,
    ) -> Result<Option<DurableJobRecord>, TriageError> {
        let worker = worker_id.trim();
        let clean_err = sanitize_error_code(error_code);
        let backoff_secs = retry_backoff_secs(expected_attempt);
        let next_run_after = now + ChronoDuration::seconds(backoff_secs);

        let row = sqlx::query(
            "UPDATE durable_jobs \
             SET status = CASE WHEN attempts < max_attempts THEN 'queued' ELSE 'dead_letter' END, \
                 run_after = CASE WHEN attempts < max_attempts THEN $5 ELSE run_after END, \
                 leased_by = CASE WHEN attempts < max_attempts THEN NULL ELSE leased_by END, \
                 lease_expires_at = NULL, \
                 finished_at = CASE WHEN attempts < max_attempts THEN NULL ELSE $4 END, \
                 last_error_code = $6, \
                 updated_at = $4 \
             WHERE job_id = $1 \
               AND status = 'running' \
               AND leased_by = $2 \
               AND attempts = $3 \
             RETURNING job_id, job_kind, idempotency_key, payload, status, priority, attempts, max_attempts, run_after, leased_by, lease_expires_at, last_error_code, created_at, updated_at, finished_at",
        )
        .bind(job_id)
        .bind(worker)
        .bind(expected_attempt)
        .bind(now)
        .bind(next_run_after)
        .bind(&clean_err)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;
        row.as_ref().map(row_to_record).transpose()
    }

    async fn list_admin(&self, filter: DurableJobFilter) -> Result<DurableJobPage, TriageError> {
        let limit_i64 = i64::from(filter.limit.clamp(1, 100));
        let limit_usize = usize::try_from(limit_i64).unwrap_or(20);
        let status_param = filter.status.map(|s| s.as_str().to_string());
        let kind_param = filter.job_kind.map(|k| k.as_str().to_string());
        let (cursor_ts, cursor_id) = match &filter.cursor {
            Some(c) => {
                let ts = c.timestamp()?;
                let id = Uuid::parse_str(&c.id).map_err(|_| {
                    TriageError::new(
                        TriageErrorCode::InvalidArgument,
                        "cursor id must be a valid UUID",
                    )
                })?;
                (Some(ts), Some(id))
            }
            None => (None, None),
        };

        let rows = sqlx::query(
            "SELECT job_id, job_kind, idempotency_key, payload, status, priority, attempts, max_attempts, run_after, leased_by, lease_expires_at, last_error_code, created_at, updated_at, finished_at \
             FROM durable_jobs \
             WHERE ($1::text IS NULL OR status = $1) \
               AND ($2::text IS NULL OR job_kind = $2) \
               AND ( \
                   $3::timestamptz IS NULL \
                   OR (created_at, job_id) < ($3, $4) \
               ) \
             ORDER BY created_at DESC, job_id DESC \
             LIMIT $5",
        )
        .bind(status_param)
        .bind(kind_param)
        .bind(cursor_ts)
        .bind(cursor_id)
        .bind(limit_i64 + 1)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;

        let mut items = Vec::with_capacity(rows.len().min(limit_usize + 1));
        for row in &rows {
            items.push(row_to_record(row)?);
        }
        let has_more = items.len() > limit_usize;
        items.truncate(limit_usize);
        let next_cursor = if has_more {
            items
                .last()
                .map(|last| PageCursor::new(last.created_at, last.job_id.to_string()).encode())
        } else {
            None
        };
        Ok(DurableJobPage { items, next_cursor })
    }

    async fn requeue_dead_letter(
        &self,
        job_id: Uuid,
        now: DateTime<Utc>,
    ) -> Result<DurableJobRecord, TriageError> {
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        let existing = sqlx::query("SELECT status FROM durable_jobs WHERE job_id = $1 FOR UPDATE")
            .bind(job_id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(db_err)?;

        let Some(row) = existing else {
            return Err(TriageError::new(
                TriageErrorCode::JobNotFound,
                "durable job not found",
            ));
        };
        let status_str: String = row.try_get("status").map_err(db_err)?;
        if status_str != DurableJobStatus::DeadLetter.as_str() {
            return Err(TriageError::new(
                TriageErrorCode::ReviewConflict,
                "only dead_letter jobs can be requeued",
            ));
        }

        let updated = match sqlx::query(
            "UPDATE durable_jobs \
             SET status = 'queued', \
                 attempts = 0, \
                 run_after = $2, \
                 leased_by = NULL, \
                 lease_expires_at = NULL, \
                 last_error_code = NULL, \
                 finished_at = NULL, \
                 updated_at = $2 \
             WHERE job_id = $1 \
             RETURNING job_id, job_kind, idempotency_key, payload, status, priority, attempts, max_attempts, run_after, leased_by, lease_expires_at, last_error_code, created_at, updated_at, finished_at",
        )
        .bind(job_id)
        .bind(now)
        .fetch_one(&mut *tx)
        .await
        {
            Ok(row) => row,
            Err(err) if is_unique_violation(&err, ACTIVE_IDEMPOTENCY_INDEX) => {
                return Err(TriageError::new(
                    TriageErrorCode::ReviewConflict,
                    "an active queued or running job already exists for this job_kind and idempotency_key",
                ));
            }
            Err(err) => return Err(db_err(err)),
        };

        tx.commit().await.map_err(db_err)?;
        row_to_record(&updated)
    }

    async fn has_terminal_key(
        &self,
        job_kind: DurableJobKind,
        idempotency_key: &str,
    ) -> Result<bool, TriageError> {
        let key = idempotency_key.trim();
        let found: Option<i32> = sqlx::query_scalar(
            "SELECT 1 FROM durable_jobs \
             WHERE job_kind = $1 AND idempotency_key = $2 AND status IN ('completed', 'dead_letter') \
             LIMIT 1",
        )
        .bind(job_kind.as_str())
        .bind(key)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(found.is_some())
    }
}
