//! In-memory durable job repository matching PostgreSQL `SqlxDurableJobRepository` semantics.

use std::cmp::Ordering;
use std::sync::Mutex;

use chrono::{DateTime, Duration as ChronoDuration, Utc};
use uuid::Uuid;

use crate::db::PageCursor;
use crate::error::{TriageError, TriageErrorCode};
use crate::jobs::{
    retry_backoff_secs, sanitize_error_code, validate_claim_args, validate_enqueue_input,
    DurableJobFilter, DurableJobKind, DurableJobPage, DurableJobRecord, DurableJobRepository,
    DurableJobStatus, EnqueueJobInput, EnqueueJobOutcome,
};

#[derive(Debug, Default)]
pub struct InMemoryDurableJobRepository {
    jobs: Mutex<Vec<DurableJobRecord>>,
    escalated: Mutex<std::collections::HashSet<Uuid>>,
}

impl InMemoryDurableJobRepository {
    pub fn new() -> Self {
        Self::default()
    }
}

#[async_trait::async_trait]
impl DurableJobRepository for InMemoryDurableJobRepository {
    async fn enqueue(&self, input: EnqueueJobInput) -> Result<EnqueueJobOutcome, TriageError> {
        let (key, payload) = validate_enqueue_input(&input)?;
        let mut guard = self
            .jobs
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(existing) = guard.iter().find(|j| {
            j.job_kind == input.job_kind
                && j.idempotency_key == key
                && matches!(
                    j.status,
                    DurableJobStatus::Queued | DurableJobStatus::Running
                )
        }) {
            return Ok(EnqueueJobOutcome {
                inserted: false,
                job: existing.clone(),
            });
        }
        let record = DurableJobRecord {
            job_id: Uuid::new_v4(),
            job_kind: input.job_kind,
            idempotency_key: key,
            payload,
            status: DurableJobStatus::Queued,
            priority: input.priority,
            attempts: 0,
            max_attempts: input.max_attempts,
            run_after: input.run_after,
            leased_by: None,
            lease_expires_at: None,
            last_error_code: None,
            created_at: input.now,
            updated_at: input.now,
            finished_at: None,
        };
        guard.push(record.clone());
        Ok(EnqueueJobOutcome {
            inserted: true,
            job: record,
        })
    }

    async fn claim_next(
        &self,
        worker_id: &str,
        allowed_kinds: &[DurableJobKind],
        lease_secs: i64,
        now: DateTime<Utc>,
    ) -> Result<Option<DurableJobRecord>, TriageError> {
        let worker = validate_claim_args(worker_id, allowed_kinds, lease_secs)?;
        let mut guard = self
            .jobs
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());

        // Step 1: dead-letter expired running jobs that exhausted max_attempts
        for job in guard.iter_mut() {
            if allowed_kinds.contains(&job.job_kind)
                && job.status == DurableJobStatus::Running
                && job.lease_expires_at.is_some_and(|exp| exp <= now)
                && job.attempts >= job.max_attempts
            {
                job.status = DurableJobStatus::DeadLetter;
                job.last_error_code = Some("LEASE_EXPIRED".to_string());
                job.finished_at = Some(now);
                job.lease_expires_at = None;
                job.updated_at = now;
            }
        }

        // Step 2: pick highest priority, earliest run_after, earliest created_at eligible job
        let best_idx = guard
            .iter()
            .enumerate()
            .filter(|(_, j)| {
                allowed_kinds.contains(&j.job_kind)
                    && ((j.status == DurableJobStatus::Queued && j.run_after <= now)
                        || (j.status == DurableJobStatus::Running
                            && j.lease_expires_at.is_some_and(|exp| exp <= now)
                            && j.attempts < j.max_attempts))
            })
            .min_by(|(_, a), (_, b)| {
                b.priority
                    .cmp(&a.priority)
                    .then_with(|| a.run_after.cmp(&b.run_after))
                    .then_with(|| a.created_at.cmp(&b.created_at))
            })
            .map(|(idx, _)| idx);

        let Some(idx) = best_idx else {
            return Ok(None);
        };

        let job = &mut guard[idx];
        job.status = DurableJobStatus::Running;
        job.attempts += 1;
        job.leased_by = Some(worker);
        job.lease_expires_at = Some(now + ChronoDuration::seconds(lease_secs));
        job.updated_at = now;
        Ok(Some(job.clone()))
    }

    async fn renew_lease(
        &self,
        job_id: Uuid,
        worker_id: &str,
        expected_attempt: i32,
        extend_secs: i64,
        now: DateTime<Utc>,
    ) -> Result<bool, TriageError> {
        let worker = validate_claim_args(worker_id, &[DurableJobKind::WorkflowRun], extend_secs)?;
        let mut jobs = self.jobs.lock().unwrap_or_else(|e| e.into_inner());
        let Some(job) = jobs.iter_mut().find(|j| {
            j.job_id == job_id
                && j.status == DurableJobStatus::Running
                && j.leased_by.as_deref() == Some(&worker)
                && j.attempts == expected_attempt
                && j.lease_expires_at.is_some_and(|until| until > now)
        }) else {
            return Ok(false);
        };
        job.lease_expires_at = Some(now + ChronoDuration::seconds(extend_secs));
        job.updated_at = now;
        Ok(true)
    }
    async fn pending_escalations(&self) -> Result<Vec<DurableJobRecord>, TriageError> {
        let jobs = self.jobs.lock().unwrap_or_else(|e| e.into_inner());
        let done = self.escalated.lock().unwrap_or_else(|e| e.into_inner());
        Ok(jobs
            .iter()
            .filter(|j| j.status == DurableJobStatus::DeadLetter && !done.contains(&j.job_id))
            .take(super::MAX_JOBS_PER_CYCLE)
            .cloned()
            .collect())
    }
    async fn mark_escalated(&self, job_id: Uuid, _now: DateTime<Utc>) -> Result<(), TriageError> {
        self.escalated
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(job_id);
        Ok(())
    }

    async fn complete(
        &self,
        job_id: Uuid,
        worker_id: &str,
        expected_attempt: i32,
        now: DateTime<Utc>,
    ) -> Result<bool, TriageError> {
        let worker = worker_id.trim();
        let mut guard = self
            .jobs
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(job) = guard.iter_mut().find(|j| {
            j.job_id == job_id
                && j.status == DurableJobStatus::Running
                && j.leased_by.as_deref() == Some(worker)
                && j.attempts == expected_attempt
                && j.lease_expires_at.is_some_and(|until| until > now)
        }) else {
            return Ok(false);
        };
        job.status = DurableJobStatus::Completed;
        job.lease_expires_at = None;
        job.finished_at = Some(now);
        job.updated_at = now;
        Ok(true)
    }

    async fn fail(
        &self,
        job_id: Uuid,
        worker_id: &str,
        expected_attempt: i32,
        error_code: &str,
        retryable: bool,
        now: DateTime<Utc>,
    ) -> Result<Option<DurableJobRecord>, TriageError> {
        let worker = worker_id.trim();
        let clean_err = sanitize_error_code(error_code);
        let mut guard = self
            .jobs
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(job) = guard.iter_mut().find(|j| {
            j.job_id == job_id
                && j.status == DurableJobStatus::Running
                && j.leased_by.as_deref() == Some(worker)
                && j.attempts == expected_attempt
                && j.lease_expires_at.is_some_and(|until| until > now)
        }) else {
            return Ok(None);
        };
        job.last_error_code = Some(clean_err);
        job.lease_expires_at = None;
        job.updated_at = now;
        if retryable && job.attempts < job.max_attempts {
            job.status = DurableJobStatus::Queued;
            job.leased_by = None;
            job.run_after = now + ChronoDuration::seconds(retry_backoff_secs(job.attempts));
        } else {
            job.status = DurableJobStatus::DeadLetter;
            job.finished_at = Some(now);
        }
        Ok(Some(job.clone()))
    }

    async fn list_admin(&self, filter: DurableJobFilter) -> Result<DurableJobPage, TriageError> {
        let limit = usize::try_from(filter.limit.clamp(1, 100)).unwrap_or(20);
        let cursor_key = match &filter.cursor {
            Some(c) => {
                let ts = c.timestamp()?;
                let id = Uuid::parse_str(&c.id).map_err(|_| {
                    TriageError::new(
                        TriageErrorCode::InvalidArgument,
                        "cursor id must be a valid UUID",
                    )
                })?;
                Some((ts, id))
            }
            None => None,
        };
        let guard = self
            .jobs
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut filtered: Vec<DurableJobRecord> = guard
            .iter()
            .filter(|j| {
                filter.status.is_none_or(|s| j.status == s)
                    && filter.job_kind.is_none_or(|k| j.job_kind == k)
            })
            .cloned()
            .collect();
        filtered.sort_by(|a, b| {
            b.created_at
                .timestamp_micros()
                .cmp(&a.created_at.timestamp_micros())
                .then_with(|| b.job_id.cmp(&a.job_id))
        });
        if let Some((cts, cid)) = cursor_key {
            let cursor_micros = cts.timestamp_micros();
            filtered.retain(|j| {
                matches!(
                    j.created_at
                        .timestamp_micros()
                        .cmp(&cursor_micros)
                        .then_with(|| j.job_id.cmp(&cid)),
                    Ordering::Less
                )
            });
        }
        let has_more = filtered.len() > limit;
        filtered.truncate(limit);
        let next_cursor = if has_more {
            filtered
                .last()
                .map(|last| PageCursor::new(last.created_at, last.job_id.to_string()).encode())
        } else {
            None
        };
        Ok(DurableJobPage {
            items: filtered,
            next_cursor,
        })
    }

    async fn requeue_dead_letter(
        &self,
        job_id: Uuid,
        now: DateTime<Utc>,
    ) -> Result<DurableJobRecord, TriageError> {
        let mut guard = self
            .jobs
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(idx) = guard.iter().position(|j| j.job_id == job_id) else {
            return Err(TriageError::new(
                TriageErrorCode::JobNotFound,
                "durable job not found",
            ));
        };
        if guard[idx].status != DurableJobStatus::DeadLetter {
            return Err(TriageError::new(
                TriageErrorCode::ReviewConflict,
                "only dead_letter jobs can be requeued",
            ));
        }
        let target_kind = guard[idx].job_kind;
        let target_key = guard[idx].idempotency_key.clone();
        let active_collision = guard.iter().enumerate().any(|(i, j)| {
            i != idx
                && j.job_kind == target_kind
                && j.idempotency_key == target_key
                && matches!(
                    j.status,
                    DurableJobStatus::Queued | DurableJobStatus::Running
                )
        });
        if active_collision {
            return Err(TriageError::new(
                TriageErrorCode::ReviewConflict,
                "an active queued or running job already exists for this job_kind and idempotency_key",
            ));
        }
        self.escalated
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&job_id);
        let job = &mut guard[idx];
        job.status = DurableJobStatus::Queued;
        job.attempts = 0;
        job.run_after = now;
        job.leased_by = None;
        job.lease_expires_at = None;
        job.last_error_code = None;
        job.finished_at = None;
        job.updated_at = now;
        Ok(job.clone())
    }

    async fn has_terminal_key(
        &self,
        job_kind: DurableJobKind,
        idempotency_key: &str,
    ) -> Result<bool, TriageError> {
        let key = idempotency_key.trim();
        let guard = self
            .jobs
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        Ok(guard.iter().any(|j| {
            j.job_kind == job_kind
                && j.idempotency_key == key
                && matches!(
                    j.status,
                    DurableJobStatus::Completed | DurableJobStatus::DeadLetter
                )
        }))
    }
}
