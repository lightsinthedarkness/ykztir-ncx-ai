//! Durable PostgreSQL (`FOR UPDATE SKIP LOCKED`) job queue for on-prem daemons (`F11` / SPEC-u3 §3).
//!
//! Zero external queue crates (no `apalis`/`sqlx 0.8` split, zero `openssl-sys`), strictly
//! advisory/non-DB automation and Hermes evaluation cycles only (ADR-002).

pub mod repo_memory;
pub mod repo_postgres;

use chrono::{DateTime, Utc};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use sop_core::scrub_secrets;
use uuid::Uuid;

use crate::db::PageCursor;
use crate::error::{TriageError, TriageErrorCode};

pub use repo_memory::InMemoryDurableJobRepository;
pub use repo_postgres::SqlxDurableJobRepository;

pub const MAX_JOBS_PER_CYCLE: usize = 32;
pub const DEFAULT_JOB_LEASE_SECS: i64 = 300;
/// Longer lease for Loop 2 Hermes evaluation cycles (up to 30 min within MAX_JOB_LEASE_SECS).
pub const HERMES_JOB_LEASE_SECS: i64 = 1_800;
pub const MIN_JOB_LEASE_SECS: i64 = 10;
pub const MAX_JOB_LEASE_SECS: i64 = 3_600;
pub const MAX_JOB_PAYLOAD_BYTES: usize = 16_384;
pub const MAX_IDEMPOTENCY_KEY_CHARS: usize = 128;
pub const MAX_WORKER_ID_CHARS: usize = 128;
pub const MAX_ERROR_CODE_CHARS: usize = 64;
pub const DEFAULT_JOB_MAX_ATTEMPTS: i32 = 3;
pub const MIN_JOB_MAX_ATTEMPTS: i32 = 1;
pub const MAX_JOB_MAX_ATTEMPTS: i32 = 10;
pub const MIN_JOB_PRIORITY: i32 = -100;
pub const MAX_JOB_PRIORITY: i32 = 100;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DurableJobKind {
    SopFreshnessAudit,
    KnowledgeConsistencySync,
    PeriodicTriageReportDraft,
    HermesEvalCycle,
    HermesProposalSubmit,
    OutboxHermesEvalProvenance,
    WorkflowRun,
    OutboxSopRevisionSync,
    OutboxSopArchiveSync,
    OutboxFeedbackInvalidate,
    OutboxFeedbackKanbanEscalate,
}

impl DurableJobKind {
    pub fn as_str(self) -> &'static str {
        match self {
            DurableJobKind::SopFreshnessAudit => "sop_freshness_audit",
            DurableJobKind::KnowledgeConsistencySync => "knowledge_consistency_sync",
            DurableJobKind::PeriodicTriageReportDraft => "periodic_triage_report_draft",
            DurableJobKind::HermesProposalSubmit => "hermes_proposal_submit",
            DurableJobKind::OutboxHermesEvalProvenance => "outbox_hermes_eval_provenance",
            DurableJobKind::HermesEvalCycle => "hermes_eval_cycle",
            DurableJobKind::WorkflowRun => "workflow_run",
            DurableJobKind::OutboxSopRevisionSync => "outbox_sop_revision_sync",
            DurableJobKind::OutboxSopArchiveSync => "outbox_sop_archive_sync",
            DurableJobKind::OutboxFeedbackInvalidate => "outbox_feedback_invalidate",
            DurableJobKind::OutboxFeedbackKanbanEscalate => "outbox_feedback_kanban_escalate",
        }
    }

    pub fn parse_str(raw: &str) -> Result<Self, TriageError> {
        match raw.trim() {
            "sop_freshness_audit" => Ok(DurableJobKind::SopFreshnessAudit),
            "knowledge_consistency_sync" => Ok(DurableJobKind::KnowledgeConsistencySync),
            "periodic_triage_report_draft" => Ok(DurableJobKind::PeriodicTriageReportDraft),
            "hermes_proposal_submit" => Ok(Self::HermesProposalSubmit),
            "outbox_hermes_eval_provenance" => Ok(Self::OutboxHermesEvalProvenance),
            "hermes_eval_cycle" => Ok(DurableJobKind::HermesEvalCycle),
            "workflow_run" => Ok(DurableJobKind::WorkflowRun),
            "outbox_sop_revision_sync" => Ok(DurableJobKind::OutboxSopRevisionSync),
            "outbox_sop_archive_sync" => Ok(DurableJobKind::OutboxSopArchiveSync),
            "outbox_feedback_invalidate" => Ok(DurableJobKind::OutboxFeedbackInvalidate),
            "outbox_feedback_kanban_escalate" => Ok(DurableJobKind::OutboxFeedbackKanbanEscalate),
            _ => Err(TriageError::new(
                TriageErrorCode::InvalidArgument,
                "job_kind must be sop_freshness_audit, knowledge_consistency_sync, \
                 periodic_triage_report_draft, hermes_proposal_submit, \
                 outbox_hermes_eval_provenance, hermes_eval_cycle, workflow_run, \
                 outbox_sop_revision_sync, outbox_sop_archive_sync, outbox_feedback_invalidate, \
                 or outbox_feedback_kanban_escalate",
            )),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DurableJobStatus {
    Queued,
    Running,
    Completed,
    DeadLetter,
}

impl DurableJobStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            DurableJobStatus::Queued => "queued",
            DurableJobStatus::Running => "running",
            DurableJobStatus::Completed => "completed",
            DurableJobStatus::DeadLetter => "dead_letter",
        }
    }

    pub fn parse_str(raw: &str) -> Result<Self, TriageError> {
        match raw.trim() {
            "queued" => Ok(DurableJobStatus::Queued),
            "running" => Ok(DurableJobStatus::Running),
            "completed" => Ok(DurableJobStatus::Completed),
            "dead_letter" => Ok(DurableJobStatus::DeadLetter),
            _ => Err(TriageError::new(
                TriageErrorCode::InvalidArgument,
                "status must be queued, running, completed, or dead_letter",
            )),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DurableJobRecord {
    pub job_id: Uuid,
    pub job_kind: DurableJobKind,
    pub idempotency_key: String,
    pub payload: serde_json::Value,
    pub status: DurableJobStatus,
    pub priority: i32,
    pub attempts: i32,
    pub max_attempts: i32,
    pub run_after: DateTime<Utc>,
    pub leased_by: Option<String>,
    pub lease_expires_at: Option<DateTime<Utc>>,
    pub last_error_code: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub finished_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone)]
pub struct EnqueueJobInput {
    pub job_kind: DurableJobKind,
    pub idempotency_key: String,
    pub payload: serde_json::Value,
    pub priority: i32,
    pub max_attempts: i32,
    pub run_after: DateTime<Utc>,
    pub now: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnqueueJobOutcome {
    pub inserted: bool,
    pub job: DurableJobRecord,
}

#[derive(Debug, Clone, Default)]
pub struct DurableJobFilter {
    pub status: Option<DurableJobStatus>,
    pub job_kind: Option<DurableJobKind>,
    pub limit: u32,
    pub cursor: Option<PageCursor>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DurableJobPage {
    pub items: Vec<DurableJobRecord>,
    pub next_cursor: Option<String>,
}

/// Exponential retry backoff: `30 * 2^(attempts - 1)` clamped to `3_600` seconds (30s, 60s, 120s...).
pub fn retry_backoff_secs(attempts: i32) -> i64 {
    let shift = u32::try_from(attempts.saturating_sub(1).max(0))
        .unwrap_or(0)
        .min(10);
    let secs = 30_i64.saturating_mul(1_i64 << shift);
    secs.min(3_600)
}

fn is_secret_json_key(key: &str) -> bool {
    let lower = key.to_ascii_lowercase();
    [
        "password",
        "passwd",
        "secret",
        "token",
        "api_key",
        "apikey",
        "passphrase",
        "private_key",
        "authorization",
        "cookie",
        "credential",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
}

/// Recursively scrubs string values (and values under secret-like key names) inside a JSON payload before persistence.
pub fn scrub_json_value(value: &serde_json::Value) -> serde_json::Value {
    match value {
        serde_json::Value::String(s) => serde_json::Value::String(scrub_secrets(s)),
        serde_json::Value::Array(items) => {
            serde_json::Value::Array(items.iter().map(scrub_json_value).collect())
        }
        serde_json::Value::Object(map) => {
            let mut out = serde_json::Map::with_capacity(map.len());
            for (k, v) in map {
                let cleaned = if is_secret_json_key(k) {
                    match v {
                        serde_json::Value::String(s) if !s.trim().is_empty() => {
                            serde_json::Value::String("[REDACTED]".to_string())
                        }
                        _ => scrub_json_value(v),
                    }
                } else {
                    scrub_json_value(v)
                };
                out.insert(k.clone(), cleaned);
            }
            serde_json::Value::Object(out)
        }
        other => other.clone(),
    }
}

pub(crate) fn sanitize_error_code(raw: &str) -> String {
    let scrubbed = scrub_secrets(raw);
    let cleaned: String = scrubbed
        .trim()
        .chars()
        .filter(|c| !c.is_control())
        .take(MAX_ERROR_CODE_CHARS)
        .collect();
    if cleaned.is_empty() {
        "UNKNOWN_ERROR".to_string()
    } else {
        cleaned
    }
}

pub(crate) fn validate_enqueue_input(
    input: &EnqueueJobInput,
) -> Result<(String, serde_json::Value), TriageError> {
    let key = input.idempotency_key.trim().to_string();
    if key.is_empty()
        || key.chars().count() > MAX_IDEMPOTENCY_KEY_CHARS
        || key.chars().any(char::is_control)
    {
        return Err(TriageError::new(
            TriageErrorCode::InvalidArgument,
            format!("idempotency_key must be 1..={MAX_IDEMPOTENCY_KEY_CHARS} non-control chars"),
        ));
    }
    if !(MIN_JOB_PRIORITY..=MAX_JOB_PRIORITY).contains(&input.priority) {
        return Err(TriageError::new(
            TriageErrorCode::InvalidArgument,
            format!("priority must be within {MIN_JOB_PRIORITY}..={MAX_JOB_PRIORITY}"),
        ));
    }
    if !(MIN_JOB_MAX_ATTEMPTS..=MAX_JOB_MAX_ATTEMPTS).contains(&input.max_attempts) {
        return Err(TriageError::new(
            TriageErrorCode::InvalidArgument,
            format!("max_attempts must be within {MIN_JOB_MAX_ATTEMPTS}..={MAX_JOB_MAX_ATTEMPTS}"),
        ));
    }
    let scrubbed_payload = scrub_json_value(&input.payload);
    let serialized_len = serde_json::to_vec(&scrubbed_payload)
        .map_err(|_| {
            TriageError::new(
                TriageErrorCode::InvalidArgument,
                "job payload could not be serialized",
            )
        })?
        .len();
    if serialized_len > MAX_JOB_PAYLOAD_BYTES {
        return Err(TriageError::new(
            TriageErrorCode::PayloadTooLarge,
            format!("job payload exceeds {MAX_JOB_PAYLOAD_BYTES} bytes"),
        ));
    }
    Ok((key, scrubbed_payload))
}

pub(crate) fn validate_claim_args(
    worker_id: &str,
    allowed_kinds: &[DurableJobKind],
    lease_secs: i64,
) -> Result<String, TriageError> {
    let worker = worker_id.trim().to_string();
    if worker.is_empty()
        || worker.chars().count() > MAX_WORKER_ID_CHARS
        || worker.chars().any(char::is_control)
    {
        return Err(TriageError::new(
            TriageErrorCode::InvalidArgument,
            format!("worker_id must be 1..={MAX_WORKER_ID_CHARS} non-control chars"),
        ));
    }
    if allowed_kinds.is_empty() {
        return Err(TriageError::new(
            TriageErrorCode::InvalidArgument,
            "allowed_kinds must not be empty",
        ));
    }
    if !(MIN_JOB_LEASE_SECS..=MAX_JOB_LEASE_SECS).contains(&lease_secs) {
        return Err(TriageError::new(
            TriageErrorCode::InvalidArgument,
            format!("lease_secs must be within {MIN_JOB_LEASE_SECS}..={MAX_JOB_LEASE_SECS}"),
        ));
    }
    Ok(worker)
}

pub fn is_retryable_error_code(code: TriageErrorCode) -> bool {
    matches!(
        code,
        TriageErrorCode::DependencyUnavailable
            | TriageErrorCode::TurnTimeout
            | TriageErrorCode::ModelUnavailable
    )
}

#[async_trait::async_trait]
pub trait DurableJobRepository: Send + Sync {
    async fn enqueue(&self, input: EnqueueJobInput) -> Result<EnqueueJobOutcome, TriageError>;

    async fn claim_next(
        &self,
        worker_id: &str,
        allowed_kinds: &[DurableJobKind],
        lease_secs: i64,
        now: DateTime<Utc>,
    ) -> Result<Option<DurableJobRecord>, TriageError>;

    async fn renew_lease(
        &self,
        job_id: Uuid,
        worker_id: &str,
        expected_attempt: i32,
        extend_secs: i64,
        now: DateTime<Utc>,
    ) -> Result<bool, TriageError>;

    async fn pending_escalations(&self) -> Result<Vec<DurableJobRecord>, TriageError>;
    async fn mark_escalated(&self, job_id: Uuid, now: DateTime<Utc>) -> Result<(), TriageError>;

    async fn complete(
        &self,
        job_id: Uuid,
        worker_id: &str,
        expected_attempt: i32,
        now: DateTime<Utc>,
    ) -> Result<bool, TriageError>;

    async fn fail(
        &self,
        job_id: Uuid,
        worker_id: &str,
        expected_attempt: i32,
        error_code: &str,
        retryable: bool,
        now: DateTime<Utc>,
    ) -> Result<Option<DurableJobRecord>, TriageError>;

    async fn list_admin(&self, filter: DurableJobFilter) -> Result<DurableJobPage, TriageError>;

    async fn requeue_dead_letter(
        &self,
        job_id: Uuid,
        now: DateTime<Utc>,
    ) -> Result<DurableJobRecord, TriageError>;

    /// Returns `true` if a terminal (`completed` or `dead_letter`) job already exists for
    /// `(job_kind, idempotency_key)`, preventing daemon restarts or poll ticks within the same
    /// schedule bucket from re-running finished work or causing an infinite dead-letter storm.
    async fn has_terminal_key(
        &self,
        job_kind: DurableJobKind,
        idempotency_key: &str,
    ) -> Result<bool, TriageError>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retry_backoff_scales_exponentially_and_clamps_to_one_hour() {
        assert_eq!(retry_backoff_secs(1), 30);
        assert_eq!(retry_backoff_secs(2), 60);
        assert_eq!(retry_backoff_secs(3), 120);
        assert_eq!(retry_backoff_secs(4), 240);
        assert_eq!(retry_backoff_secs(8), 3_600);
        assert_eq!(retry_backoff_secs(100), 3_600);
    }

    #[test]
    fn scrub_json_value_redacts_nested_secrets() {
        let val = serde_json::json!({
            "note": "password=mysecret",
            "nested": [{"cmd": "keytool -storepass secret123"}]
        });
        let scrubbed = scrub_json_value(&val);
        let text = scrubbed.to_string();
        assert!(!text.contains("mysecret"));
        assert!(!text.contains("secret123"));
    }

    #[test]
    fn durable_job_enums_sanitization_and_input_validation_cover_all_bounds() {
        let invalid = DurableJobKind::parse_str("invalid").unwrap_err();
        for kind in [
            DurableJobKind::SopFreshnessAudit,
            DurableJobKind::KnowledgeConsistencySync,
            DurableJobKind::PeriodicTriageReportDraft,
            DurableJobKind::HermesEvalCycle,
            DurableJobKind::HermesProposalSubmit,
            DurableJobKind::OutboxHermesEvalProvenance,
            DurableJobKind::WorkflowRun,
            DurableJobKind::OutboxSopRevisionSync,
            DurableJobKind::OutboxSopArchiveSync,
            DurableJobKind::OutboxFeedbackInvalidate,
            DurableJobKind::OutboxFeedbackKanbanEscalate,
        ] {
            assert!(invalid.message.contains(kind.as_str()));
            assert_eq!(
                DurableJobKind::parse_str(kind.as_str()).expect("kind"),
                kind
            );
        }
        assert_eq!(invalid.code, TriageErrorCode::InvalidArgument);

        for status in [
            DurableJobStatus::Queued,
            DurableJobStatus::Running,
            DurableJobStatus::Completed,
            DurableJobStatus::DeadLetter,
        ] {
            assert_eq!(
                DurableJobStatus::parse_str(status.as_str()).expect("status"),
                status
            );
        }
        assert_eq!(
            DurableJobStatus::parse_str("unknown").unwrap_err().code,
            TriageErrorCode::InvalidArgument
        );

        // Secret JSON keys redacted
        let scrubbed = scrub_json_value(&serde_json::json!({
            "api_key": "raw-token-123",
            "password": "",
            "count": 42
        }));
        assert_eq!(scrubbed["api_key"], "[REDACTED]");
        assert_eq!(scrubbed["password"], "");
        assert_eq!(scrubbed["count"], 42);

        // sanitize_error_code handles empty/control/overlong strings
        assert_eq!(sanitize_error_code("  \n\t "), "UNKNOWN_ERROR");
        assert_eq!(sanitize_error_code("ERR_TIMEOUT\x00"), "ERR_TIMEOUT");

        // validate_enqueue_input rejects empty key, control char, bad priority, bad max_attempts, oversized payload
        let now = Utc::now();
        let base = EnqueueJobInput {
            job_kind: DurableJobKind::SopFreshnessAudit,
            idempotency_key: "key-1".to_string(),
            payload: serde_json::json!({"stale_days": 30}),
            priority: 0,
            max_attempts: 3,
            run_after: now,
            now,
        };
        assert!(validate_enqueue_input(&base).is_ok());

        for mut bad in [
            EnqueueJobInput {
                idempotency_key: "  ".to_string(),
                ..base.clone()
            },
            EnqueueJobInput {
                idempotency_key: "bad\nkey".to_string(),
                ..base.clone()
            },
            EnqueueJobInput {
                priority: MAX_JOB_PRIORITY + 1,
                ..base.clone()
            },
            EnqueueJobInput {
                max_attempts: 0,
                ..base.clone()
            },
        ] {
            bad.now = now;
            assert_eq!(
                validate_enqueue_input(&bad).unwrap_err().code,
                TriageErrorCode::InvalidArgument
            );
        }

        let huge = EnqueueJobInput {
            payload: serde_json::json!({"blob": "x".repeat(MAX_JOB_PAYLOAD_BYTES + 100)}),
            ..base
        };
        assert_eq!(
            validate_enqueue_input(&huge).unwrap_err().code,
            TriageErrorCode::PayloadTooLarge
        );

        // validate_claim_args rejects bad worker_id, empty kinds, out-of-range lease_secs
        assert!(validate_claim_args("worker-1", &[DurableJobKind::WorkflowRun], 60).is_ok());
        assert_eq!(
            validate_claim_args(" ", &[DurableJobKind::WorkflowRun], 60)
                .unwrap_err()
                .code,
            TriageErrorCode::InvalidArgument
        );
        assert_eq!(
            validate_claim_args("worker-1", &[], 60).unwrap_err().code,
            TriageErrorCode::InvalidArgument
        );
        assert_eq!(
            validate_claim_args("worker-1", &[DurableJobKind::WorkflowRun], 1)
                .unwrap_err()
                .code,
            TriageErrorCode::InvalidArgument
        );
    }
}
