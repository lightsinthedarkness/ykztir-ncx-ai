//! Persistence port, in-memory fake, and PostgreSQL (`sqlx`) adapter for Loop 2
//! Hermes evaluation runs, findings, and skill proposals (`0007_hermes_eval.sql`).

use crate::jobs::{
    retry_backoff_secs, DurableJobKind as Kind, EnqueueJobInput, SqlxDurableJobRepository,
    DEFAULT_JOB_LEASE_SECS, DEFAULT_JOB_MAX_ATTEMPTS, HERMES_JOB_LEASE_SECS,
};
use crate::memory::{EvalProposalProvenance, EvalProvenanceSyncInput, TemporalMemoryService};
use chrono::{DateTime, Duration, Utc};
use serde_json::json;
use sha2::{Digest, Sha256};
type Tx<'a> = sqlx::Transaction<'a, sqlx::Postgres>;
type ResultDb<T> = Result<T, TriageError>;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use sop_core::{scrub_secrets, SopSegment};
use sqlx::{PgPool, Row};
use tokio::sync::Mutex;
use uuid::Uuid;

use crate::agent::{is_valid_sha256_hex, validate_skill_target_path};
use crate::db::repositories::{parse_segment, segment_to_str};
use crate::db::{clamp_limit, map_db_error, Page, PageCursor};
use crate::error::{TriageError, TriageErrorCode};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum EvalRunStatus {
    Running,
    Completed,
    Failed,
}

impl EvalRunStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            EvalRunStatus::Running => "running",
            EvalRunStatus::Completed => "completed",
            EvalRunStatus::Failed => "failed",
        }
    }

    pub fn parse(raw: &str) -> Result<Self, TriageError> {
        match raw {
            "running" => Ok(EvalRunStatus::Running),
            "completed" => Ok(EvalRunStatus::Completed),
            "failed" => Ok(EvalRunStatus::Failed),
            _ => Err(TriageError::new(
                TriageErrorCode::Internal,
                "database returned unknown eval_run status",
            )),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SampleBucket {
    Fail,
    Pass,
}

impl SampleBucket {
    pub fn as_str(self) -> &'static str {
        match self {
            SampleBucket::Fail => "fail",
            SampleBucket::Pass => "pass",
        }
    }

    pub fn parse(raw: &str) -> Result<Self, TriageError> {
        match raw {
            "fail" => Ok(SampleBucket::Fail),
            "pass" => Ok(SampleBucket::Pass),
            _ => Err(TriageError::new(
                TriageErrorCode::Internal,
                "database returned unknown sample_bucket",
            )),
        }
    }
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum FailureCategory {
    CitationGap,
    Hallucination,
    PrematureVerdict,
    FormattingLoss,
    RefusalFalsePositive,
    Other,
}

impl FailureCategory {
    pub fn as_str(self) -> &'static str {
        match self {
            FailureCategory::CitationGap => "citation_gap",
            FailureCategory::Hallucination => "hallucination",
            FailureCategory::PrematureVerdict => "premature_verdict",
            FailureCategory::FormattingLoss => "formatting_loss",
            FailureCategory::RefusalFalsePositive => "refusal_false_positive",
            FailureCategory::Other => "other",
        }
    }

    pub fn parse(raw: &str) -> Result<Self, TriageError> {
        match raw {
            "citation_gap" => Ok(FailureCategory::CitationGap),
            "hallucination" => Ok(FailureCategory::Hallucination),
            "premature_verdict" => Ok(FailureCategory::PrematureVerdict),
            "formatting_loss" => Ok(FailureCategory::FormattingLoss),
            "refusal_false_positive" => Ok(FailureCategory::RefusalFalsePositive),
            "other" => Ok(FailureCategory::Other),
            _ => Err(TriageError::new(
                TriageErrorCode::Internal,
                "database returned unknown failure_category",
            )),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SkillProposalStatus {
    PendingBenchmark,
    PendingApproval,
    Approved,
    Rejected,
}

impl SkillProposalStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            SkillProposalStatus::PendingBenchmark => "pending_benchmark",
            SkillProposalStatus::PendingApproval => "pending_approval",
            SkillProposalStatus::Approved => "approved",
            SkillProposalStatus::Rejected => "rejected",
        }
    }

    pub fn parse(raw: &str) -> Result<Self, TriageError> {
        match raw {
            "pending_benchmark" => Ok(SkillProposalStatus::PendingBenchmark),
            "pending_approval" => Ok(SkillProposalStatus::PendingApproval),
            "approved" => Ok(SkillProposalStatus::Approved),
            "rejected" => Ok(SkillProposalStatus::Rejected),
            _ => Err(TriageError::new(
                TriageErrorCode::InvalidArgument,
                "unknown skill proposal status",
            )),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ProposalDecision {
    Approved,
    Rejected,
}

impl ProposalDecision {
    pub fn as_str(self) -> &'static str {
        match self {
            ProposalDecision::Approved => "approved",
            ProposalDecision::Rejected => "rejected",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct EvalRunRecord {
    pub run_id: Uuid,
    pub evaluator_version: String,
    pub source_kind: String,
    pub sampled_fail_count: i32,
    pub sampled_pass_count: i32,
    pub evaluated_count: i32,
    pub unmeasured_count: i32,
    pub proposals_created: i32,
    pub status: EvalRunStatus,
    pub started_at: DateTime<Utc>,
    pub finished_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct EvalFindingRecord {
    pub finding_id: Uuid,
    pub run_id: Uuid,
    pub session_id: Uuid,
    pub evaluator_version: String,
    pub segment: SopSegment,
    pub sample_bucket: SampleBucket,
    pub judge_provider: String,
    pub judge_fallback: bool,
    pub faithfulness_score: Option<f32>,
    pub discipline_ok: bool,
    pub advisory_only_ok: bool,
    pub failure_category: Option<FailureCategory>,
    pub reason: String,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SkillProposalRecord {
    pub proposal_id: Uuid,
    pub run_id: Uuid,
    pub segment: SopSegment,
    pub target_path: String,
    pub branch_name: String,
    pub pr_url: Option<String>,
    pub diff_summary: String,
    pub proposed_content_sha256: String,
    pub benchmark_passed: bool,
    pub benchmark_report_sha256: Option<String>,
    pub status: SkillProposalStatus,
    pub reviewed_by: Option<Uuid>,
    pub review_note: Option<String>,
    pub reviewed_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProposalFilter {
    pub status: Option<SkillProposalStatus>,
    pub segment: Option<SopSegment>,
}

#[async_trait::async_trait]
pub trait HermesRepository: Send + Sync {
    fn postgres(&self) -> Option<&SqlxHermesRepository> {
        None
    }
    async fn create_run(&self, run: EvalRunRecord) -> Result<(), TriageError>;
    async fn finish_run(&self, run: EvalRunRecord) -> Result<(), TriageError>;
    async fn list_runs(
        &self,
        limit: i64,
        cursor: Option<PageCursor>,
    ) -> Result<Page<EvalRunRecord>, TriageError>;

    async fn has_finding(
        &self,
        session_id: Uuid,
        evaluator_version: &str,
    ) -> Result<bool, TriageError>;
    /// Inserts a finding; returns `Ok(false)` when `(session_id, evaluator_version)` already exists.
    async fn insert_finding(&self, finding: EvalFindingRecord) -> Result<bool, TriageError>;
    /// Lists persisted findings for `evaluator_version` whose sessions fall within `[since, until]`
    /// (bounded to 10,000 rows). Note: `InMemoryHermesRepository` has no `triage_sessions` table
    /// and therefore filters by `evaluator_version` only.
    async fn list_findings_in_window(
        &self,
        since: DateTime<Utc>,
        until: DateTime<Utc>,
        evaluator_version: &str,
    ) -> Result<Vec<EvalFindingRecord>, TriageError>;

    async fn has_proposal_branch(&self, branch_name: &str) -> Result<bool, TriageError>;
    /// Only the in-process adapter permits non-durable proposal mutations.
    fn in_memory(&self) -> Option<&InMemoryHermesRepository> {
        None
    }
    async fn create_proposal(
        &self,
        proposal: SkillProposalRecord,
        artifact: ProposalArtifact,
        lease: &RunLease,
    ) -> ResultDb<()>;
    async fn get_proposal(
        &self,
        proposal_id: Uuid,
    ) -> Result<Option<SkillProposalRecord>, TriageError>;
    async fn list_proposals(
        &self,
        filter: &ProposalFilter,
        limit: i64,
        cursor: Option<PageCursor>,
    ) -> Result<Page<SkillProposalRecord>, TriageError>;

    /// Records a Golden Benchmark outcome for a `pending_benchmark` proposal.
    async fn record_benchmark(
        &self,
        proposal_id: Uuid,
        passed: bool,
        report_sha256: &str,
    ) -> Result<SkillProposalRecord, TriageError>;

    /// Atomically transitions a proposal to `approved` or `rejected`.
    async fn review_proposal(
        &self,
        proposal_id: Uuid,
        decision: ProposalDecision,
        reviewed_by: Uuid,
        review_note: Option<String>,
        now: DateTime<Utc>,
    ) -> Result<SkillProposalRecord, TriageError>;
}

fn validate_proposal_record(proposal: &SkillProposalRecord) -> Result<(), TriageError> {
    let target_segment = validate_skill_target_path(&proposal.target_path)?;
    if target_segment != proposal.segment {
        return Err(TriageError::new(
            TriageErrorCode::ProposalTargetForbidden,
            "proposal target_path does not match proposal segment",
        ));
    }
    if !is_valid_sha256_hex(&proposal.proposed_content_sha256) {
        return Err(TriageError::new(
            TriageErrorCode::InvalidArgument,
            "proposed_content_sha256 must be 64 lowercase hex characters",
        ));
    }
    Ok(())
}

#[derive(Debug, Default)]
pub struct InMemoryHermesRepository {
    runs: Mutex<Vec<EvalRunRecord>>,
    findings: Mutex<Vec<EvalFindingRecord>>,
    proposals: Mutex<Vec<SkillProposalRecord>>,
}

impl InMemoryHermesRepository {
    pub async fn create_proposal(
        &self,
        mut proposal: SkillProposalRecord,
    ) -> Result<(), TriageError> {
        validate_proposal_record(&proposal)?;
        proposal.diff_summary = scrub_secrets(&proposal.diff_summary);
        let mut proposals = self.proposals.lock().await;
        if proposals
            .iter()
            .any(|p| p.branch_name == proposal.branch_name)
        {
            return Err(TriageError::new(
                TriageErrorCode::ProposalReviewConflict,
                "proposal branch_name already exists",
            ));
        }
        proposals.push(proposal);
        Ok(())
    }

    pub async fn update_proposal_pr_url(
        &self,
        proposal_id: Uuid,
        pr_url: &str,
    ) -> Result<(), TriageError> {
        let mut proposals = self.proposals.lock().await;
        let slot = proposals
            .iter_mut()
            .find(|p| p.proposal_id == proposal_id)
            .ok_or_else(|| {
                TriageError::new(
                    TriageErrorCode::ProposalNotFound,
                    "skill proposal not found",
                )
            })?;
        slot.pr_url = Some(scrub_secrets(pr_url));
        Ok(())
    }

    pub async fn delete_pending_proposal(&self, proposal_id: Uuid) -> Result<(), TriageError> {
        let mut proposals = self.proposals.lock().await;
        proposals.retain(|p| {
            !(p.proposal_id == proposal_id
                && p.status == SkillProposalStatus::PendingBenchmark
                && p.benchmark_report_sha256.is_none())
        });
        Ok(())
    }

    pub fn new() -> Self {
        Self::default()
    }
}

#[async_trait::async_trait]
impl HermesRepository for InMemoryHermesRepository {
    async fn create_run(&self, run: EvalRunRecord) -> Result<(), TriageError> {
        self.runs.lock().await.push(run);
        Ok(())
    }

    async fn finish_run(&self, run: EvalRunRecord) -> Result<(), TriageError> {
        let mut runs = self.runs.lock().await;
        let slot = runs
            .iter_mut()
            .find(|r| r.run_id == run.run_id)
            .ok_or_else(|| TriageError::new(TriageErrorCode::Internal, "eval run not found"))?;
        *slot = run;
        Ok(())
    }

    async fn list_runs(
        &self,
        limit: i64,
        cursor: Option<PageCursor>,
    ) -> Result<Page<EvalRunRecord>, TriageError> {
        let limit = clamp_limit(limit) as usize;
        let mut rows = self.runs.lock().await.clone();
        rows.sort_by(|a, b| {
            b.started_at
                .timestamp_micros()
                .cmp(&a.started_at.timestamp_micros())
                .then_with(|| b.run_id.cmp(&a.run_id))
        });
        if let Some(cur) = cursor {
            let cur_id = Uuid::parse_str(&cur.id).map_err(|_| {
                TriageError::new(TriageErrorCode::InvalidArgument, "cursor id is not a UUID")
            })?;
            rows.retain(|r| {
                let ts = r.started_at.timestamp_micros();
                ts < cur.timestamp_micros || (ts == cur.timestamp_micros && r.run_id < cur_id)
            });
        }
        let has_more = rows.len() > limit;
        rows.truncate(limit);
        let next_cursor = if has_more {
            rows.last()
                .map(|r| PageCursor::new(r.started_at, r.run_id.to_string()).encode())
        } else {
            None
        };
        Ok(Page::new(rows, next_cursor))
    }

    async fn has_finding(
        &self,
        session_id: Uuid,
        evaluator_version: &str,
    ) -> Result<bool, TriageError> {
        Ok(self
            .findings
            .lock()
            .await
            .iter()
            .any(|f| f.session_id == session_id && f.evaluator_version == evaluator_version))
    }

    async fn insert_finding(&self, mut finding: EvalFindingRecord) -> Result<bool, TriageError> {
        finding.reason = scrub_secrets(&finding.reason);
        let mut findings = self.findings.lock().await;
        if findings.iter().any(|f| {
            f.session_id == finding.session_id && f.evaluator_version == finding.evaluator_version
        }) {
            return Ok(false);
        }
        findings.push(finding);
        Ok(true)
    }

    async fn list_findings_in_window(
        &self,
        _since: DateTime<Utc>,
        _until: DateTime<Utc>,
        evaluator_version: &str,
    ) -> Result<Vec<EvalFindingRecord>, TriageError> {
        let mut rows: Vec<EvalFindingRecord> = self
            .findings
            .lock()
            .await
            .iter()
            .filter(|f| f.evaluator_version == evaluator_version)
            .cloned()
            .collect();
        rows.sort_by(|a, b| {
            a.created_at
                .timestamp_micros()
                .cmp(&b.created_at.timestamp_micros())
                .then_with(|| a.finding_id.cmp(&b.finding_id))
        });
        rows.truncate(10_000);
        Ok(rows)
    }

    async fn has_proposal_branch(&self, branch_name: &str) -> Result<bool, TriageError> {
        Ok(self
            .proposals
            .lock()
            .await
            .iter()
            .any(|p| p.branch_name == branch_name))
    }

    fn in_memory(&self) -> Option<&InMemoryHermesRepository> {
        Some(self)
    }
    async fn create_proposal(
        &self,
        proposal: SkillProposalRecord,
        artifact: ProposalArtifact,
        lease: &RunLease,
    ) -> ResultDb<()> {
        if proposal.run_id != lease.run_id {
            return Err(stale());
        }
        artifact.validate(&proposal)?;
        self.create_proposal(proposal).await
    }
    async fn get_proposal(
        &self,
        proposal_id: Uuid,
    ) -> Result<Option<SkillProposalRecord>, TriageError> {
        Ok(self
            .proposals
            .lock()
            .await
            .iter()
            .find(|p| p.proposal_id == proposal_id)
            .cloned())
    }

    async fn list_proposals(
        &self,
        filter: &ProposalFilter,
        limit: i64,
        cursor: Option<PageCursor>,
    ) -> Result<Page<SkillProposalRecord>, TriageError> {
        let limit = clamp_limit(limit) as usize;
        let mut rows: Vec<SkillProposalRecord> = self
            .proposals
            .lock()
            .await
            .iter()
            .filter(|p| {
                filter.status.map(|s| p.status == s).unwrap_or(true)
                    && filter.segment.map(|s| p.segment == s).unwrap_or(true)
            })
            .cloned()
            .collect();
        rows.sort_by(|a, b| {
            b.created_at
                .timestamp_micros()
                .cmp(&a.created_at.timestamp_micros())
                .then_with(|| b.proposal_id.cmp(&a.proposal_id))
        });
        if let Some(cur) = cursor {
            let cur_id = Uuid::parse_str(&cur.id).map_err(|_| {
                TriageError::new(TriageErrorCode::InvalidArgument, "cursor id is not a UUID")
            })?;
            rows.retain(|p| {
                let ts = p.created_at.timestamp_micros();
                ts < cur.timestamp_micros || (ts == cur.timestamp_micros && p.proposal_id < cur_id)
            });
        }
        let has_more = rows.len() > limit;
        rows.truncate(limit);
        let next_cursor = if has_more {
            rows.last()
                .map(|p| PageCursor::new(p.created_at, p.proposal_id.to_string()).encode())
        } else {
            None
        };
        Ok(Page::new(rows, next_cursor))
    }

    async fn record_benchmark(
        &self,
        proposal_id: Uuid,
        passed: bool,
        report_sha256: &str,
    ) -> Result<SkillProposalRecord, TriageError> {
        if !is_valid_sha256_hex(report_sha256) {
            return Err(TriageError::new(
                TriageErrorCode::InvalidArgument,
                "report_sha256 must be 64 lowercase hex characters",
            ));
        }
        let mut proposals = self.proposals.lock().await;
        let proposal = proposals
            .iter_mut()
            .find(|p| p.proposal_id == proposal_id)
            .ok_or_else(|| {
                TriageError::new(
                    TriageErrorCode::ProposalNotFound,
                    "skill proposal not found",
                )
            })?;
        if proposal.status != SkillProposalStatus::PendingBenchmark {
            return Err(TriageError::new(
                TriageErrorCode::ProposalReviewConflict,
                "benchmark can only be recorded while proposal is pending_benchmark",
            ));
        }
        proposal.benchmark_passed = passed;
        proposal.benchmark_report_sha256 = Some(report_sha256.to_string());
        if passed {
            proposal.status = SkillProposalStatus::PendingApproval;
        }
        Ok(proposal.clone())
    }

    async fn review_proposal(
        &self,
        proposal_id: Uuid,
        decision: ProposalDecision,
        reviewed_by: Uuid,
        review_note: Option<String>,
        now: DateTime<Utc>,
    ) -> Result<SkillProposalRecord, TriageError> {
        let mut proposals = self.proposals.lock().await;
        let proposal = proposals
            .iter_mut()
            .find(|p| p.proposal_id == proposal_id)
            .ok_or_else(|| {
                TriageError::new(
                    TriageErrorCode::ProposalNotFound,
                    "skill proposal not found",
                )
            })?;
        if matches!(
            proposal.status,
            SkillProposalStatus::Approved | SkillProposalStatus::Rejected
        ) {
            return Err(TriageError::new(
                TriageErrorCode::ProposalReviewConflict,
                "skill proposal has already been reviewed",
            ));
        }
        if decision == ProposalDecision::Approved
            && (proposal.status != SkillProposalStatus::PendingApproval
                || !proposal.benchmark_passed)
        {
            return Err(TriageError::new(
                TriageErrorCode::ProposalBenchmarkRequired,
                "cannot approve skill proposal before Golden Benchmark passes",
            ));
        }
        proposal.status = match decision {
            ProposalDecision::Approved => SkillProposalStatus::Approved,
            ProposalDecision::Rejected => SkillProposalStatus::Rejected,
        };
        proposal.reviewed_by = Some(reviewed_by);
        proposal.review_note = review_note.map(|n| scrub_secrets(&n));
        proposal.reviewed_at = Some(now);
        Ok(proposal.clone())
    }
}

#[derive(Debug, Clone)]
pub struct SqlxHermesRepository {
    pool: PgPool,
}

impl SqlxHermesRepository {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

fn row_to_run(row: &sqlx::postgres::PgRow) -> Result<EvalRunRecord, TriageError> {
    let status_raw: String = row
        .try_get("status")
        .map_err(|e| map_db_error("read eval_run status", e))?;
    Ok(EvalRunRecord {
        run_id: row
            .try_get("run_id")
            .map_err(|e| map_db_error("read run_id", e))?,
        evaluator_version: row
            .try_get("evaluator_version")
            .map_err(|e| map_db_error("read evaluator_version", e))?,
        source_kind: row
            .try_get("source_kind")
            .map_err(|e| map_db_error("read source_kind", e))?,
        sampled_fail_count: row
            .try_get("sampled_fail_count")
            .map_err(|e| map_db_error("read sampled_fail_count", e))?,
        sampled_pass_count: row
            .try_get("sampled_pass_count")
            .map_err(|e| map_db_error("read sampled_pass_count", e))?,
        evaluated_count: row
            .try_get("evaluated_count")
            .map_err(|e| map_db_error("read evaluated_count", e))?,
        unmeasured_count: row
            .try_get("unmeasured_count")
            .map_err(|e| map_db_error("read unmeasured_count", e))?,
        proposals_created: row
            .try_get("proposals_created")
            .map_err(|e| map_db_error("read proposals_created", e))?,
        status: EvalRunStatus::parse(&status_raw)?,
        started_at: row
            .try_get("started_at")
            .map_err(|e| map_db_error("read started_at", e))?,
        finished_at: row
            .try_get("finished_at")
            .map_err(|e| map_db_error("read finished_at", e))?,
    })
}

fn row_to_finding(row: &sqlx::postgres::PgRow) -> Result<EvalFindingRecord, TriageError> {
    let segment_raw: String = row
        .try_get("segment")
        .map_err(|e| map_db_error("read finding segment", e))?;
    let bucket_raw: String = row
        .try_get("sample_bucket")
        .map_err(|e| map_db_error("read finding sample_bucket", e))?;
    let category_raw: Option<String> = row
        .try_get("failure_category")
        .map_err(|e| map_db_error("read finding failure_category", e))?;
    let failure_category = match category_raw {
        Some(raw) => Some(FailureCategory::parse(&raw)?),
        None => None,
    };
    Ok(EvalFindingRecord {
        finding_id: row
            .try_get("finding_id")
            .map_err(|e| map_db_error("read finding_id", e))?,
        run_id: row
            .try_get("run_id")
            .map_err(|e| map_db_error("read finding run_id", e))?,
        session_id: row
            .try_get("session_id")
            .map_err(|e| map_db_error("read finding session_id", e))?,
        evaluator_version: row
            .try_get("evaluator_version")
            .map_err(|e| map_db_error("read finding evaluator_version", e))?,
        segment: parse_segment(&segment_raw)?,
        sample_bucket: SampleBucket::parse(&bucket_raw)?,
        judge_provider: row
            .try_get("judge_provider")
            .map_err(|e| map_db_error("read finding judge_provider", e))?,
        judge_fallback: row
            .try_get("judge_fallback")
            .map_err(|e| map_db_error("read finding judge_fallback", e))?,
        faithfulness_score: row
            .try_get("faithfulness_score")
            .map_err(|e| map_db_error("read finding faithfulness_score", e))?,
        discipline_ok: row
            .try_get("discipline_ok")
            .map_err(|e| map_db_error("read finding discipline_ok", e))?,
        advisory_only_ok: row
            .try_get("advisory_only_ok")
            .map_err(|e| map_db_error("read finding advisory_only_ok", e))?,
        failure_category,
        reason: row
            .try_get("reason")
            .map_err(|e| map_db_error("read finding reason", e))?,
        created_at: row
            .try_get("created_at")
            .map_err(|e| map_db_error("read finding created_at", e))?,
    })
}

fn row_to_proposal(row: &sqlx::postgres::PgRow) -> Result<SkillProposalRecord, TriageError> {
    let segment_raw: String = row
        .try_get("segment")
        .map_err(|e| map_db_error("read segment", e))?;
    let status_raw: String = row
        .try_get("status")
        .map_err(|e| map_db_error("read status", e))?;
    Ok(SkillProposalRecord {
        proposal_id: row
            .try_get("proposal_id")
            .map_err(|e| map_db_error("read proposal_id", e))?,
        run_id: row
            .try_get("run_id")
            .map_err(|e| map_db_error("read run_id", e))?,
        segment: parse_segment(&segment_raw)?,
        target_path: row
            .try_get("target_path")
            .map_err(|e| map_db_error("read target_path", e))?,
        branch_name: row
            .try_get("branch_name")
            .map_err(|e| map_db_error("read branch_name", e))?,
        pr_url: row
            .try_get("pr_url")
            .map_err(|e| map_db_error("read pr_url", e))?,
        diff_summary: row
            .try_get("diff_summary")
            .map_err(|e| map_db_error("read diff_summary", e))?,
        proposed_content_sha256: row
            .try_get("proposed_content_sha256")
            .map_err(|e| map_db_error("read proposed_content_sha256", e))?,
        benchmark_passed: row
            .try_get("benchmark_passed")
            .map_err(|e| map_db_error("read benchmark_passed", e))?,
        benchmark_report_sha256: row
            .try_get("benchmark_report_sha256")
            .map_err(|e| map_db_error("read benchmark_report_sha256", e))?,
        status: SkillProposalStatus::parse(&status_raw)?,
        reviewed_by: row
            .try_get("reviewed_by")
            .map_err(|e| map_db_error("read reviewed_by", e))?,
        review_note: row
            .try_get("review_note")
            .map_err(|e| map_db_error("read review_note", e))?,
        reviewed_at: row
            .try_get("reviewed_at")
            .map_err(|e| map_db_error("read reviewed_at", e))?,
        created_at: row
            .try_get("created_at")
            .map_err(|e| map_db_error("read created_at", e))?,
    })
}

#[async_trait::async_trait]
impl HermesRepository for SqlxHermesRepository {
    fn postgres(&self) -> Option<&SqlxHermesRepository> {
        Some(self)
    }
    async fn create_run(&self, run: EvalRunRecord) -> Result<(), TriageError> {
        self.start_run(&run, &RunLease::standalone(run.run_id), None)
            .await
            .map(|_| ())
    }
    async fn finish_run(&self, run: EvalRunRecord) -> Result<(), TriageError> {
        self.finish_leased_run(&run, &RunLease::standalone(run.run_id), Utc::now())
            .await
    }
    async fn list_runs(
        &self,
        limit: i64,
        cursor: Option<PageCursor>,
    ) -> Result<Page<EvalRunRecord>, TriageError> {
        let clamped = clamp_limit(limit);
        let fetch_limit = clamped + 1;
        let rows = match cursor {
            None => sqlx::query(
                "SELECT run_id, evaluator_version, source_kind, sampled_fail_count,
                        sampled_pass_count, evaluated_count, unmeasured_count,
                        proposals_created, status, started_at, finished_at
                 FROM eval_runs
                 ORDER BY started_at DESC, run_id DESC
                 LIMIT $1",
            )
            .bind(fetch_limit)
            .fetch_all(&self.pool)
            .await
            .map_err(|e| map_db_error("list eval_runs", e))?,
            Some(cur) => {
                let ts = cur.timestamp()?;
                let cur_id = Uuid::parse_str(&cur.id).map_err(|_| {
                    TriageError::new(TriageErrorCode::InvalidArgument, "cursor id is not a UUID")
                })?;
                sqlx::query(
                    "SELECT run_id, evaluator_version, source_kind, sampled_fail_count,
                            sampled_pass_count, evaluated_count, unmeasured_count,
                            proposals_created, status, started_at, finished_at
                     FROM eval_runs
                     WHERE (started_at, run_id) < ($1, $2)
                     ORDER BY started_at DESC, run_id DESC
                     LIMIT $3",
                )
                .bind(ts)
                .bind(cur_id)
                .bind(fetch_limit)
                .fetch_all(&self.pool)
                .await
                .map_err(|e| map_db_error("list eval_runs cursor", e))?
            }
        };

        let has_more = rows.len() as i64 > clamped;
        let mut items = Vec::with_capacity(rows.len().min(clamped as usize));
        for row in rows.iter().take(clamped as usize) {
            items.push(row_to_run(row)?);
        }
        let next_cursor = if has_more {
            items
                .last()
                .map(|r| PageCursor::new(r.started_at, r.run_id.to_string()).encode())
        } else {
            None
        };
        Ok(Page::new(items, next_cursor))
    }

    async fn has_finding(
        &self,
        session_id: Uuid,
        evaluator_version: &str,
    ) -> Result<bool, TriageError> {
        let row = sqlx::query(
            "SELECT EXISTS(
                SELECT 1 FROM eval_findings
                WHERE session_id = $1 AND evaluator_version = $2
            ) AS present",
        )
        .bind(session_id)
        .bind(evaluator_version)
        .fetch_one(&self.pool)
        .await
        .map_err(|e| map_db_error("has eval_finding", e))?;
        row.try_get("present")
            .map_err(|e| map_db_error("read present", e))
    }

    async fn insert_finding(&self, finding: EvalFindingRecord) -> Result<bool, TriageError> {
        self.upsert_finding(
            &finding,
            &RunLease::standalone(finding.run_id),
            0,
            Utc::now(),
        )
        .await
    }
    async fn list_findings_in_window(
        &self,
        since: DateTime<Utc>,
        until: DateTime<Utc>,
        evaluator_version: &str,
    ) -> Result<Vec<EvalFindingRecord>, TriageError> {
        let rows = sqlx::query(
            "SELECT f.finding_id, f.run_id, f.session_id, f.evaluator_version,
                    f.segment, f.sample_bucket, f.judge_provider, f.judge_fallback,
                    f.faithfulness_score, f.discipline_ok, f.advisory_only_ok,
                    f.failure_category, f.reason, f.created_at
             FROM eval_findings f
             LEFT JOIN triage_sessions s ON s.session_id = f.session_id
             WHERE f.evaluator_version = $1
               AND COALESCE(s.created_at, f.created_at) >= $2
               AND COALESCE(s.created_at, f.created_at) <= $3
             ORDER BY f.created_at ASC, f.finding_id ASC
             LIMIT 10000",
        )
        .bind(evaluator_version)
        .bind(since)
        .bind(until)
        .fetch_all(&self.pool)
        .await
        .map_err(|e| map_db_error("list eval_findings in window", e))?;
        let mut out = Vec::with_capacity(rows.len());
        for row in &rows {
            out.push(row_to_finding(row)?);
        }
        Ok(out)
    }

    async fn has_proposal_branch(&self, branch_name: &str) -> Result<bool, TriageError> {
        let row = sqlx::query(
            "SELECT EXISTS(
                SELECT 1 FROM skill_proposals
                WHERE branch_name = $1
            ) AS present",
        )
        .bind(branch_name)
        .fetch_one(&self.pool)
        .await
        .map_err(|e| map_db_error("has skill_proposal branch", e))?;
        row.try_get("present")
            .map_err(|e| map_db_error("read present", e))
    }

    async fn create_proposal(
        &self,
        p: SkillProposalRecord,
        a: ProposalArtifact,
        lease: &RunLease,
    ) -> ResultDb<()> {
        validate_proposal_record(&p)?;
        a.validate(&p)?;
        let mut tx = self.insert_reservation(&p, lease).await?;
        sqlx::query(
            "INSERT INTO skill_proposal_artifacts(proposal_id,proposed_content,pr_title,regression_case_path,
             regression_case_yaml,artifact_sha256,base_commit_sha,target_content_sha256,
             regression_content_sha256)
             VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9)",
        )
        .bind(p.proposal_id)
        .bind(&a.proposed_content)
        .bind(&a.pr_title)
        .bind(&a.regression_case_path)
        .bind(&a.regression_case_yaml)
        .bind(&a.artifact_sha256)
        .bind(&a.base_commit_sha)
        .bind(&a.target_content_sha256)
        .bind(&a.regression_content_sha256)
        .execute(&mut *tx).await.map_err(db_err)?;
        let payload = json!({"proposal_id":p.proposal_id,"branch_name":p.branch_name,"artifact_sha256":a.artifact_sha256});
        if payload.to_string().len() >= 512 {
            return Err(invalid_artifact());
        }
        enqueue(
            &mut tx,
            Kind::HermesProposalSubmit,
            format!("hermes:proposal:{}", p.branch_name),
            payload,
            Utc::now(),
        )
        .await?;
        account(&mut tx, p.run_id, Utc::now()).await?;
        tx.commit().await.map_err(db_err)
    }

    async fn get_proposal(
        &self,
        proposal_id: Uuid,
    ) -> Result<Option<SkillProposalRecord>, TriageError> {
        let row = sqlx::query(
            "SELECT proposal_id, run_id, segment, target_path, branch_name, pr_url,
                    diff_summary, proposed_content_sha256, benchmark_passed,
                    benchmark_report_sha256, status, reviewed_by, review_note,
                    reviewed_at, created_at
             FROM skill_proposals
             WHERE proposal_id = $1",
        )
        .bind(proposal_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(|e| map_db_error("get skill_proposal", e))?;
        match row {
            Some(r) => Ok(Some(row_to_proposal(&r)?)),
            None => Ok(None),
        }
    }

    async fn list_proposals(
        &self,
        filter: &ProposalFilter,
        limit: i64,
        cursor: Option<PageCursor>,
    ) -> Result<Page<SkillProposalRecord>, TriageError> {
        let clamped = clamp_limit(limit);
        let fetch_limit = clamped + 1;
        let status_param = filter.status.map(SkillProposalStatus::as_str);
        let segment_param = filter.segment.map(segment_to_str);

        let rows = match cursor {
            None => sqlx::query(
                "SELECT proposal_id, run_id, segment, target_path, branch_name, pr_url,
                        diff_summary, proposed_content_sha256, benchmark_passed,
                        benchmark_report_sha256, status, reviewed_by, review_note,
                        reviewed_at, created_at
                 FROM skill_proposals
                 WHERE ($1::TEXT IS NULL OR status = $1)
                   AND ($2::TEXT IS NULL OR segment = $2)
                 ORDER BY created_at DESC, proposal_id DESC
                 LIMIT $3",
            )
            .bind(status_param)
            .bind(segment_param)
            .bind(fetch_limit)
            .fetch_all(&self.pool)
            .await
            .map_err(|e| map_db_error("list skill_proposals", e))?,
            Some(cur) => {
                let ts = cur.timestamp()?;
                let cur_id = Uuid::parse_str(&cur.id).map_err(|_| {
                    TriageError::new(TriageErrorCode::InvalidArgument, "cursor id is not a UUID")
                })?;
                sqlx::query(
                    "SELECT proposal_id, run_id, segment, target_path, branch_name, pr_url,
                            diff_summary, proposed_content_sha256, benchmark_passed,
                            benchmark_report_sha256, status, reviewed_by, review_note,
                            reviewed_at, created_at
                     FROM skill_proposals
                     WHERE ($1::TEXT IS NULL OR status = $1)
                       AND ($2::TEXT IS NULL OR segment = $2)
                       AND (created_at, proposal_id) < ($3, $4)
                     ORDER BY created_at DESC, proposal_id DESC
                     LIMIT $5",
                )
                .bind(status_param)
                .bind(segment_param)
                .bind(ts)
                .bind(cur_id)
                .bind(fetch_limit)
                .fetch_all(&self.pool)
                .await
                .map_err(|e| map_db_error("list skill_proposals cursor", e))?
            }
        };

        let has_more = rows.len() as i64 > clamped;
        let mut items = Vec::with_capacity(rows.len().min(clamped as usize));
        for row in rows.iter().take(clamped as usize) {
            items.push(row_to_proposal(row)?);
        }
        let next_cursor = if has_more {
            items
                .last()
                .map(|p| PageCursor::new(p.created_at, p.proposal_id.to_string()).encode())
        } else {
            None
        };
        Ok(Page::new(items, next_cursor))
    }

    async fn record_benchmark(
        &self,
        proposal_id: Uuid,
        passed: bool,
        report_sha256: &str,
    ) -> Result<SkillProposalRecord, TriageError> {
        if !is_valid_sha256_hex(report_sha256) {
            return Err(TriageError::new(
                TriageErrorCode::InvalidArgument,
                "report_sha256 must be 64 lowercase hex characters",
            ));
        }
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|e| map_db_error("begin record_benchmark tx", e))?;
        let row = sqlx::query(
            "SELECT status,submission_state FROM skill_proposals WHERE proposal_id = $1 FOR UPDATE",
        )
        .bind(proposal_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(|e| map_db_error("lock proposal for benchmark", e))?;
        let Some(row) = row else {
            return Err(TriageError::new(
                TriageErrorCode::ProposalNotFound,
                "skill proposal not found",
            ));
        };
        if row
            .try_get::<String, _>("submission_state")
            .map_err(db_err)?
            != "submitted"
        {
            return Err(TriageError::new(
                TriageErrorCode::ProposalReviewConflict,
                "proposal submission is unconfirmed",
            ));
        }
        let status_raw: String = row
            .try_get("status")
            .map_err(|e| map_db_error("read locked status", e))?;
        if SkillProposalStatus::parse(&status_raw)? != SkillProposalStatus::PendingBenchmark {
            return Err(TriageError::new(
                TriageErrorCode::ProposalReviewConflict,
                "benchmark can only be recorded while proposal is pending_benchmark",
            ));
        }
        let next_status = if passed {
            SkillProposalStatus::PendingApproval
        } else {
            SkillProposalStatus::PendingBenchmark
        };
        let updated = sqlx::query(
            "UPDATE skill_proposals
             SET benchmark_passed = $2,
                 benchmark_report_sha256 = $3,
                 status = $4
             WHERE proposal_id = $1
             RETURNING proposal_id, run_id, segment, target_path, branch_name, pr_url,
                       diff_summary, proposed_content_sha256, benchmark_passed,
                       benchmark_report_sha256, status, reviewed_by, review_note,
                       reviewed_at, created_at",
        )
        .bind(proposal_id)
        .bind(passed)
        .bind(report_sha256)
        .bind(next_status.as_str())
        .fetch_one(&mut *tx)
        .await
        .map_err(|e| map_db_error("update proposal benchmark", e))?;
        tx.commit()
            .await
            .map_err(|e| map_db_error("commit record_benchmark tx", e))?;
        row_to_proposal(&updated)
    }

    async fn review_proposal(
        &self,
        proposal_id: Uuid,
        decision: ProposalDecision,
        reviewed_by: Uuid,
        review_note: Option<String>,
        now: DateTime<Utc>,
    ) -> Result<SkillProposalRecord, TriageError> {
        let scrubbed_note = review_note.map(|n| scrub_secrets(&n));
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|e| map_db_error("begin review_proposal tx", e))?;
        let row = sqlx::query(
            "SELECT status, benchmark_passed,submission_state FROM skill_proposals WHERE proposal_id = $1 FOR UPDATE",
        )
        .bind(proposal_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(|e| map_db_error("lock proposal for review", e))?;
        let Some(row) = row else {
            return Err(TriageError::new(
                TriageErrorCode::ProposalNotFound,
                "skill proposal not found",
            ));
        };
        let submission_state: String = row.try_get("submission_state").map_err(db_err)?;
        if decision == ProposalDecision::Approved && submission_state != "submitted" {
            return Err(TriageError::new(
                TriageErrorCode::ProposalReviewConflict,
                "proposal submission is unconfirmed",
            ));
        }
        if decision == ProposalDecision::Rejected
            && !matches!(submission_state.as_str(), "submitted" | "failed")
        {
            return Err(TriageError::new(
                TriageErrorCode::ProposalReviewConflict,
                "proposal submission is still in progress",
            ));
        }
        let status_raw: String = row
            .try_get("status")
            .map_err(|e| map_db_error("read locked status", e))?;
        let benchmark_passed: bool = row
            .try_get("benchmark_passed")
            .map_err(|e| map_db_error("read locked benchmark_passed", e))?;
        let status = SkillProposalStatus::parse(&status_raw)?;
        if matches!(
            status,
            SkillProposalStatus::Approved | SkillProposalStatus::Rejected
        ) {
            return Err(TriageError::new(
                TriageErrorCode::ProposalReviewConflict,
                "skill proposal has already been reviewed",
            ));
        }
        if decision == ProposalDecision::Approved
            && (status != SkillProposalStatus::PendingApproval || !benchmark_passed)
        {
            return Err(TriageError::new(
                TriageErrorCode::ProposalBenchmarkRequired,
                "cannot approve skill proposal before Golden Benchmark passes",
            ));
        }
        let next_status = match decision {
            ProposalDecision::Approved => SkillProposalStatus::Approved,
            ProposalDecision::Rejected => SkillProposalStatus::Rejected,
        };
        let updated = sqlx::query(
            "UPDATE skill_proposals
             SET status = $2,
                 reviewed_by = $3,
                 review_note = $4,
                 reviewed_at = $5
             WHERE proposal_id = $1
             RETURNING proposal_id, run_id, segment, target_path, branch_name, pr_url,
                       diff_summary, proposed_content_sha256, benchmark_passed,
                       benchmark_report_sha256, status, reviewed_by, review_note,
                       reviewed_at, created_at",
        )
        .bind(proposal_id)
        .bind(next_status.as_str())
        .bind(reviewed_by)
        .bind(&scrubbed_note)
        .bind(now)
        .fetch_one(&mut *tx)
        .await
        .map_err(|e| map_db_error("update proposal review", e))?;
        tx.commit()
            .await
            .map_err(|e| map_db_error("commit review_proposal tx", e))?;
        row_to_proposal(&updated)
    }
}

fn db_err(e: sqlx::Error) -> TriageError {
    map_db_error("Hermes persistence", e)
}
fn stale() -> TriageError {
    TriageError::new(TriageErrorCode::ReviewConflict, "Hermes lease lost")
}
fn invalid_artifact() -> TriageError {
    TriageError::new(
        TriageErrorCode::InvalidArgument,
        "invalid Hermes proposal artifact",
    )
}
pub const MAX_NULL_VERDICT_ATTEMPTS: i32 = 4;

/// Bound the size of PR links stored and returned by the admin API.
pub fn valid_pr_url(value: &str) -> bool {
    const MAX_PR_URL_BYTES: usize = 2_048;
    value.len() <= MAX_PR_URL_BYTES
        && value.starts_with("https://")
        && !value
            .chars()
            .any(|c| c.is_control() || c.is_whitespace() || c == '\\')
        && reqwest::Url::parse(value).is_ok_and(|url| {
            url.has_host() && url.username().is_empty() && url.password().is_none()
        })
}

fn checked_pr_url(value: &str) -> ResultDb<String> {
    if !valid_pr_url(value) {
        return Err(invalid_artifact());
    }
    let scrubbed = scrub_secrets(value);
    if !valid_pr_url(&scrubbed) {
        return Err(invalid_artifact());
    }
    Ok(scrubbed)
}

#[derive(Debug, Clone)]
pub struct RunLease {
    pub run_id: Uuid,
    pub owner: String,
    pub attempt: i32,
}
impl RunLease {
    pub fn standalone(run_id: Uuid) -> Self {
        Self {
            run_id,
            owner: run_id.to_string(),
            attempt: 1,
        }
    }
    async fn lock(&self, tx: &mut Tx<'_>, now: DateTime<Utc>) -> ResultDb<()> {
        sqlx::query(
            "SELECT run_id FROM eval_runs WHERE run_id=$1 AND status='running' AND lease_owner=$2 AND
             lease_attempt=$3 AND lease_expires_at>$4 FOR UPDATE",
        )
        .bind(self.run_id)
        .bind(&self.owner)
        .bind(self.attempt)
        .bind(now)
        .fetch_optional(&mut **tx).await.map_err(db_err)?.ok_or_else(stale)?;
        Ok(())
    }
}

async fn enqueue(
    tx: &mut Tx<'_>,
    job_kind: Kind,
    idempotency_key: String,
    payload: serde_json::Value,
    now: DateTime<Utc>,
) -> ResultDb<crate::EnqueueJobOutcome> {
    SqlxDurableJobRepository::enqueue_in_tx(
        tx,
        EnqueueJobInput {
            job_kind,
            idempotency_key,
            payload,
            priority: 10,
            max_attempts: DEFAULT_JOB_MAX_ATTEMPTS,
            run_after: now,
            now,
        },
    )
    .await
}
async fn enqueue_provenance(
    tx: &mut Tx<'_>,
    id: Uuid,
    now: DateTime<Utc>,
) -> ResultDb<crate::EnqueueJobOutcome> {
    enqueue(
        tx,
        Kind::OutboxHermesEvalProvenance,
        format!("hermes:provenance:{id}"),
        json!({"run_id":id}),
        now,
    )
    .await
}

// Serialize sibling acknowledgements on their parent before taking a new READ COMMITTED snapshot.
async fn account(tx: &mut Tx<'_>, id: Uuid, now: DateTime<Utc>) -> ResultDb<()> {
    sqlx::query("SELECT run_id FROM eval_runs WHERE run_id=$1 FOR UPDATE")
        .bind(id)
        .fetch_one(&mut **tx)
        .await
        .map_err(db_err)?;
    let ready:bool=sqlx::query_scalar(
            "UPDATE eval_runs SET proposals_reserved=c.total,proposals_created=c.confirmed
             FROM (SELECT count(*)::int total,count(*) FILTER(WHERE submission_state='submitted')::int
             confirmed,
             count(*) FILTER(WHERE submission_state NOT IN ('submitted','failed')) pending FROM
             skill_proposals WHERE run_id=$1) c
             WHERE run_id=$1 RETURNING status<>'running' AND c.pending=0",
        )
        .bind(id)
        .fetch_one(&mut **tx).await.map_err(db_err)?;
    if ready {
        enqueue_provenance(tx, id, now).await?;
    }
    Ok(())
}

#[derive(Debug)]
pub struct DueRetry {
    pub session_id: Uuid,
    pub prior_attempts: i32,
    pub bucket: SampleBucket,
}
impl SqlxHermesRepository {
    pub async fn start_run(
        &self,
        run: &EvalRunRecord,
        lease: &RunLease,
        job: Option<Uuid>,
    ) -> ResultDb<Option<EvalRunRecord>> {
        if lease.run_id != run.run_id {
            return Err(stale());
        }
        let result=sqlx::query(
            "INSERT INTO eval_runs(run_id,evaluator_version,source_kind,status,started_at,lease_owner,
             lease_attempt,lease_expires_at,durable_job_id,sampled_fail_count,sampled_pass_count)
             VALUES($1,$2,$3,'running',$4,$5,$6,$7,$8,$9,$10) ON CONFLICT(durable_job_id) WHERE
             durable_job_id IS NOT NULL DO NOTHING",
        )
        .bind(run.run_id)
        .bind(&run.evaluator_version)
        .bind(&run.source_kind)
        .bind(run.started_at)
        .bind(&lease.owner)
        .bind(lease.attempt)
        .bind(run.started_at+Duration::seconds(HERMES_JOB_LEASE_SECS))
        .bind(job)
        .bind(run.sampled_fail_count)
        .bind(run.sampled_pass_count)
        .execute(&self.pool).await.map_err(db_err)?;
        if result.rows_affected() == 1 {
            return Ok(None);
        }
        let row = sqlx::query("SELECT * FROM eval_runs WHERE durable_job_id=$1")
            .bind(job)
            .fetch_one(&self.pool)
            .await
            .map_err(db_err)?;
        let previous = row_to_run(&row)?;
        if previous.status != EvalRunStatus::Completed {
            return Err(stale());
        }
        Ok(Some(previous))
    }
    pub async fn renew_run_lease(
        &self,
        id: Uuid,
        worker: &str,
        attempt: i32,
        extend_secs: i64,
        now: DateTime<Utc>,
    ) -> ResultDb<bool> {
        Ok(sqlx::query(
            "UPDATE eval_runs SET lease_expires_at=$5 WHERE run_id=$1 AND status='running' AND
             lease_owner=$2 AND lease_attempt=$3 AND lease_expires_at>$4",
        )
        .bind(id)
        .bind(worker)
        .bind(attempt)
        .bind(now)
        .bind(now + Duration::seconds(extend_secs))
        .execute(&self.pool)
        .await
        .map_err(db_err)?
        .rows_affected()
            == 1)
    }
    pub async fn checkpoint_run_progress(
        &self,
        run: &EvalRunRecord,
        lease: &RunLease,
        stage: &str,
        now: DateTime<Utc>,
    ) -> ResultDb<()> {
        if run.run_id != lease.run_id {
            return Err(stale());
        }
        let res=sqlx::query(
            "UPDATE eval_runs SET sampled_fail_count=$5,sampled_pass_count=$6,eval_stage=$7 WHERE run_id=$1
             AND status='running' AND lease_owner=$2 AND lease_attempt=$3 AND lease_expires_at>$4",
        )
        .bind(run.run_id)
        .bind(&lease.owner)
        .bind(lease.attempt)
        .bind(now)
        .bind(run.sampled_fail_count)
        .bind(run.sampled_pass_count)
        .bind(stage)
        .execute(&self.pool).await.map_err(db_err)?;
        if res.rows_affected() == 0 {
            return Err(stale());
        }
        Ok(())
    }
    pub async fn record_eval_error(
        &self,
        lease: &RunLease,
        session: Uuid,
        code: &str,
        now: DateTime<Utc>,
    ) -> ResultDb<()> {
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        lease.lock(&mut tx, now).await?;
        sqlx::query(
            "INSERT INTO eval_run_errors(run_id,session_id,evaluator_version,error_code,created_at)
 SELECT run_id,$2,evaluator_version,$3,$4 FROM eval_runs WHERE run_id=$1 ON CONFLICT DO NOTHING",
        )
        .bind(lease.run_id)
        .bind(session)
        .bind(code)
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(db_err)?;
        tx.commit().await.map_err(db_err)
    }
    pub async fn finish_leased_run(
        &self,
        run: &EvalRunRecord,
        lease: &RunLease,
        now: DateTime<Utc>,
    ) -> ResultDb<()> {
        if run.run_id != lease.run_id || run.status == EvalRunStatus::Running {
            return Err(stale());
        }
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        lease.lock(&mut tx, now).await?;
        Self::finalize(&mut tx, lease, run.status, None, now).await?;
        tx.commit().await.map_err(db_err)
    }
    async fn finalize(
        tx: &mut Tx<'_>,
        lease: &RunLease,
        status: EvalRunStatus,
        error: Option<&str>,
        now: DateTime<Utc>,
    ) -> ResultDb<()> {
        // Both explicit failures and expired runs release the unique job slot.
        // Keep the run and its evidence intact. Completed jobs remain replayable.
        let res = sqlx::query(
            "UPDATE eval_runs SET status=$5,error_code=$6,eval_stage='finished',finished_at=$4,
             lease_expires_at=NULL,lease_owner=NULL,
             durable_job_id=CASE WHEN $5='failed' THEN NULL ELSE durable_job_id END,
             evaluated_count=(SELECT count(*) FROM eval_run_finding_attempts WHERE run_id=$1 AND
             outcome='measured'),
             unmeasured_count=(SELECT count(*) FROM eval_run_finding_attempts WHERE run_id=$1 AND
             outcome='null_verdict')+(SELECT count(*) FROM eval_run_errors WHERE run_id=$1)
             WHERE run_id=$1 AND status='running' AND lease_owner=$2 AND lease_attempt=$3 AND
             lease_expires_at>$4",
        )
        .bind(lease.run_id)
        .bind(&lease.owner)
        .bind(lease.attempt)
        .bind(now)
        .bind(status.as_str())
        .bind(error)
        .execute(&mut **tx)
        .await
        .map_err(db_err)?;
        if res.rows_affected() != 1 {
            return Err(stale());
        }
        account(tx, lease.run_id, now).await
    }
    pub async fn reconcile_runs(&self, worker: &str, now: DateTime<Utc>) -> ResultDb<usize> {
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        let runs:Vec<(Uuid,i32,String)>=sqlx::query_as(
            "WITH due AS (SELECT run_id FROM eval_runs WHERE status='running' AND lease_expires_at<=$1 ORDER
             BY lease_expires_at,run_id LIMIT 32 FOR UPDATE SKIP LOCKED)
             UPDATE eval_runs r SET lease_owner=$2,lease_attempt=lease_attempt+1,lease_expires_at=$3 FROM
             due WHERE r.run_id=due.run_id RETURNING r.run_id,lease_attempt,eval_stage",
        )
        .bind(now)
        .bind(worker)
        .bind(now+Duration::seconds(HERMES_JOB_LEASE_SECS))
        .fetch_all(&mut *tx).await.map_err(db_err)?;
        for (id, attempt, stage) in &runs {
            let lease = RunLease {
                run_id: *id,
                owner: worker.into(),
                attempt: *attempt,
            };
            let (status, code) = if stage == "finalizing" {
                (EvalRunStatus::Completed, None)
            } else {
                (EvalRunStatus::Failed, Some("RUN_LEASE_EXPIRED"))
            };
            Self::finalize(&mut tx, &lease, status, code, now).await?;
        }
        tx.commit().await.map_err(db_err)?;
        Ok(runs.len())
    }

    pub async fn claim_due_null_retry_sessions(
        &self,
        version: &str,
        worker: &str,
        lease_secs: i64,
        now: DateTime<Utc>,
        limit: i64,
    ) -> ResultDb<Vec<DueRetry>> {
        let rows = sqlx::query(
            "WITH due AS (SELECT finding_id FROM eval_findings WHERE evaluator_version=$1 AND
             faithfulness_score IS NULL AND NOT is_terminal_unmeasured AND next_retry_at<=$2 AND
             (retry_lease_until IS NULL OR retry_lease_until<=$2)
             ORDER BY next_retry_at,finding_id LIMIT $3 FOR UPDATE SKIP LOCKED)
             UPDATE eval_findings f SET retry_lease_owner=$4,retry_lease_until=$5 FROM due WHERE
             f.finding_id=due.finding_id
             RETURNING f.session_id,f.eval_attempts,f.sample_bucket",
        )
        .bind(version)
        .bind(now)
        .bind(limit)
        .bind(worker)
        .bind(now + Duration::seconds(lease_secs))
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;
        rows.iter()
            .map(|row| {
                Ok(DueRetry {
                    session_id: row.try_get("session_id").map_err(db_err)?,
                    prior_attempts: row.try_get("eval_attempts").map_err(db_err)?,
                    bucket: SampleBucket::parse(row.try_get("sample_bucket").map_err(db_err)?)?,
                })
            })
            .collect()
    }
    pub async fn upsert_finding(
        &self,
        finding: &EvalFindingRecord,
        lease: &RunLease,
        prior: i32,
        now: DateTime<Utc>,
    ) -> ResultDb<bool> {
        if finding.run_id != lease.run_id || !(0..MAX_NULL_VERDICT_ATTEMPTS).contains(&prior) {
            return Err(stale());
        }
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        lease.lock(&mut tx, now).await?;
        let attempt = prior + 1;
        let unmeasured = finding.faithfulness_score.is_none();
        let terminal = unmeasured && attempt == MAX_NULL_VERDICT_ATTEMPTS;
        let next = if unmeasured && !terminal {
            Some(
                now + Duration::minutes(match attempt {
                    1 => 5,
                    2 => 15,
                    _ => 45,
                }),
            )
        } else {
            None
        };
        let res=sqlx::query(
            "INSERT INTO eval_findings(finding_id,run_id,session_id,evaluator_version,segment,sample_bucket,
             judge_provider,judge_fallback,faithfulness_score,discipline_ok,advisory_only_ok,
             failure_category,reason,created_at,eval_attempts,next_retry_at,is_terminal_unmeasured)
             SELECT $1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15,$16,$17
             WHERE EXISTS(SELECT FROM eval_runs WHERE run_id=$2 AND evaluator_version=$4)
             AND ($18=0 OR EXISTS(SELECT FROM eval_findings WHERE session_id=$3 AND evaluator_version=$4))
             ON CONFLICT(session_id,evaluator_version) DO UPDATE SET run_id=excluded.run_id,
             sample_bucket=excluded.sample_bucket,judge_provider=excluded.judge_provider,
             judge_fallback=excluded.judge_fallback,faithfulness_score=excluded.faithfulness_score,
             discipline_ok=excluded.discipline_ok,advisory_only_ok=excluded.advisory_only_ok,
             failure_category=excluded.failure_category,reason=excluded.reason,
             created_at=excluded.created_at,eval_attempts=excluded.eval_attempts,
             next_retry_at=excluded.next_retry_at,
             is_terminal_unmeasured=excluded.is_terminal_unmeasured,retry_lease_owner=NULL,
             retry_lease_until=NULL
             WHERE eval_findings.faithfulness_score IS NULL AND NOT eval_findings.is_terminal_unmeasured AND
             eval_findings.eval_attempts=$18
             AND eval_findings.next_retry_at IS NOT NULL AND eval_findings.next_retry_at<=$19 AND
             (eval_findings.retry_lease_owner IS NULL OR (eval_findings.retry_lease_owner=$20 AND
             eval_findings.retry_lease_until>$19))",
        )
        .bind(finding.finding_id)
        .bind(finding.run_id)
        .bind(finding.session_id)
        .bind(&finding.evaluator_version)
        .bind(segment_to_str(finding.segment))
        .bind(finding.sample_bucket.as_str())
        .bind(&finding.judge_provider)
        .bind(finding.judge_fallback)
        .bind(finding.faithfulness_score)
        .bind(finding.discipline_ok)
        .bind(finding.advisory_only_ok)
        .bind(finding.failure_category.map(FailureCategory::as_str))
        .bind(scrub_secrets(&finding.reason))
        .bind(finding.created_at)
        .bind(attempt)
        .bind(next)
        .bind(terminal)
        .bind(prior)
        .bind(now)
        .bind(&lease.owner)
 .execute(&mut *tx).await.map_err(db_err)?;
        if res.rows_affected() == 0 {
            return Ok(false);
        }
        let evidence=sqlx::query(
            "INSERT INTO eval_run_finding_attempts(run_id,session_id,evaluator_version,outcome,recorded_at)
             VALUES($1,$2,$3,$4,$5) ON CONFLICT DO NOTHING",
        )
        .bind(lease.run_id)
        .bind(finding.session_id)
        .bind(&finding.evaluator_version)
        .bind(if unmeasured{"null_verdict"}else{"measured"})
        .bind(now)
        .execute(&mut *tx).await.map_err(db_err)?;
        if evidence.rows_affected() == 0 {
            return Ok(false);
        }
        tx.commit().await.map_err(db_err)?;
        Ok(true)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProposalArtifact {
    pub proposed_content: String,
    pub pr_title: String,
    pub base_commit_sha: String,
    pub regression_case_path: Option<String>,
    pub regression_case_yaml: Option<String>,
    pub target_content_sha256: String,
    pub regression_content_sha256: Option<String>,
    pub artifact_sha256: String,
}
fn digest(bytes: impl AsRef<[u8]>) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
impl ProposalArtifact {
    pub fn new(
        content: String,
        title: String,
        base: String,
        regression: Option<(String, String)>,
    ) -> ResultDb<Self> {
        let proposed_content = scrub_secrets(&content);
        let pr_title = scrub_secrets(&title);
        let (regression_case_path, regression_case_yaml) = regression
            .map(|(path, yaml)| (path, scrub_secrets(&yaml)))
            .unzip();
        if proposed_content.len() > crate::MAX_SKILL_BYTES
            || pr_title.trim().is_empty()
            || pr_title.contains(['\r', '\n'])
            || !matches!(base.len(), 40 | 64)
            || !base.bytes().all(|b| b.is_ascii_hexdigit())
            || regression_case_yaml
                .as_ref()
                .is_some_and(|v| v.trim().is_empty() || v.len() > 8192 || v.contains('\0'))
        {
            return Err(invalid_artifact());
        }
        crate::parse_skill_frontmatter(&proposed_content)?;
        let target_content_sha256 = digest(&proposed_content);
        let regression_content_sha256 = regression_case_yaml.as_ref().map(digest);
        let artifact_sha256 = digest(
            json!([
                target_content_sha256,
                pr_title,
                base,
                regression_case_path,
                regression_content_sha256
            ])
            .to_string(),
        );
        Ok(Self {
            proposed_content,
            pr_title,
            base_commit_sha: base,
            regression_case_path,
            regression_case_yaml,
            target_content_sha256,
            regression_content_sha256,
            artifact_sha256,
        })
    }
    pub fn validate(&self, p: &SkillProposalRecord) -> ResultDb<()> {
        let slug = p
            .branch_name
            .strip_prefix("hermes/skill-")
            .ok_or_else(invalid_artifact)?;
        let expected = format!("evals/golden_dataset/proposals/skill-{slug}.yaml");
        if slug.is_empty()
            || slug.len() > 64
            || !slug
                .bytes()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
            || self
                .regression_case_path
                .as_ref()
                .is_some_and(|path| path != &expected)
            || crate::parse_skill_frontmatter(&self.proposed_content)?
                .0
                .segment
                != p.segment
            || self.target_content_sha256 != p.proposed_content_sha256
            || *self
                != Self::new(
                    self.proposed_content.clone(),
                    self.pr_title.clone(),
                    self.base_commit_sha.clone(),
                    self.regression_case_path
                        .clone()
                        .zip(self.regression_case_yaml.clone()),
                )?
        {
            return Err(invalid_artifact());
        }
        Ok(())
    }
}
#[derive(Clone, Debug)]
pub struct GitCreation {
    pub token: Uuid,
    pub oid: String,
    pub path: String,
}
#[derive(Clone, Debug)]
pub struct ProposalClaim {
    pub proposal: SkillProposalRecord,
    pub artifact: Option<ProposalArtifact>,
    pub creation: Option<GitCreation>,
    pub owner: String,
    pub attempt: i32,
    pub last_error: Option<String>,
}
#[derive(Debug, PartialEq, Eq)]
pub enum SubmissionOutcome {
    Submitted(Option<String>, Option<String>),
    Failed(&'static str),
    Retry(&'static str),
    Inspect(&'static str),
}
impl ProposalClaim {
    pub fn retry(&self, code: &'static str) -> SubmissionOutcome {
        if self.attempt >= DEFAULT_JOB_MAX_ATTEMPTS {
            SubmissionOutcome::Failed("SUBMISSION_ATTEMPTS_EXHAUSTED")
        } else {
            SubmissionOutcome::Retry(code)
        }
    }
    pub fn lookup_error(&self, code: &'static str) -> SubmissionOutcome {
        if self.attempt >= DEFAULT_JOB_MAX_ATTEMPTS {
            SubmissionOutcome::Failed("INSPECT_LOOKUP_EXHAUSTED")
        } else {
            SubmissionOutcome::Inspect(code)
        }
    }
}

impl SqlxHermesRepository {
    async fn insert_reservation(
        &self,
        p: &SkillProposalRecord,
        lease: &RunLease,
    ) -> ResultDb<Tx<'static>> {
        validate_proposal_record(p)?;
        if p.run_id != lease.run_id
            || p.status != SkillProposalStatus::PendingBenchmark
            || p.pr_url.is_some()
            || p.benchmark_passed
        {
            return Err(invalid_artifact());
        }
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        let now = Utc::now();
        lease.lock(&mut tx, now).await?;
        sqlx::query(
            "INSERT INTO skill_proposals(proposal_id,run_id,segment,target_path,branch_name,diff_summary,
             proposed_content_sha256,status,created_at,submission_state,reservation_lease_until)
             VALUES($1,$2,$3,$4,$5,$6,$7,'pending_benchmark',$8,'reserved',$9)",
        )
        .bind(p.proposal_id)
        .bind(p.run_id)
        .bind(segment_to_str(p.segment))
        .bind(&p.target_path)
        .bind(&p.branch_name)
        .bind(scrub_secrets(&p.diff_summary))
        .bind(&p.proposed_content_sha256)
        .bind(p.created_at)
        .bind(now+Duration::seconds(DEFAULT_JOB_LEASE_SECS))
 .execute(&mut *tx).await.map_err(|e|if crate::db::is_unique_violation(&e,"skill_proposals_branch_name_key"){TriageError::new(TriageErrorCode::ProposalReviewConflict,"proposal branch_name already exists")}else{db_err(e)})?;
        Ok(tx)
    }
    // Non-durable embedded sinks have no remote resource to reconcile. Keep the
    // uniqueness lock until the in-process result is known, rolling back on drop.
    pub async fn begin_embedded(
        &self,
        p: &SkillProposalRecord,
        lease: &RunLease,
    ) -> ResultDb<EmbeddedReservation> {
        Ok(EmbeddedReservation {
            tx: self.insert_reservation(p, lease).await?,
            id: p.proposal_id,
            lease: lease.clone(),
        })
    }
    pub async fn claim_submission(
        &self,
        id: Uuid,
        worker: &str,
        secs: i64,
        now: DateTime<Utc>,
    ) -> ResultDb<Option<ProposalClaim>> {
        self.claim(Some(id), worker, secs, now).await
    }
    pub async fn claim_expired_proposal(
        &self,
        worker: &str,
        secs: i64,
        now: DateTime<Utc>,
    ) -> ResultDb<Option<ProposalClaim>> {
        self.claim(None, worker, secs, now).await
    }
    async fn claim(
        &self,
        id: Option<Uuid>,
        worker: &str,
        secs: i64,
        now: DateTime<Utc>,
    ) -> ResultDb<Option<ProposalClaim>> {
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        let row=sqlx::query(
            "WITH candidate AS (SELECT proposal_id FROM skill_proposals
             WHERE ($1::uuid IS NULL AND submission_state IN ('reserved','submitting','reconciling') AND
             reservation_lease_until<=$2)
             OR (proposal_id=$1 AND submission_state='reserved' AND (submission_attempts=0 OR
             reservation_lease_until<=$2))
             ORDER BY reservation_lease_until,proposal_id LIMIT 1 FOR UPDATE SKIP LOCKED)
             UPDATE skill_proposals s SET submission_state=CASE WHEN $1 IS NULL THEN 'reconciling' ELSE
             'submitting' END,
             lease_owner=$3,reservation_lease_until=$4,submission_attempts=submission_attempts+1
             FROM candidate c WHERE s.proposal_id=c.proposal_id RETURNING s.*",
        )
        .bind(id)
        .bind(now)
        .bind(worker)
        .bind(now+Duration::seconds(secs))
        .fetch_optional(&mut *tx).await.map_err(db_err)?;
        let Some(row) = row else { return Ok(None) };
        let proposal = row_to_proposal(&row)?;
        let artifact = sqlx::query("SELECT * FROM skill_proposal_artifacts WHERE proposal_id=$1")
            .bind(proposal.proposal_id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(db_err)?
            .map(|a| -> Result<_, sqlx::Error> {
                Ok(ProposalArtifact {
                    proposed_content: a.try_get("proposed_content")?,
                    pr_title: a.try_get("pr_title")?,
                    base_commit_sha: a.try_get("base_commit_sha")?,
                    regression_case_path: a.try_get("regression_case_path")?,
                    regression_case_yaml: a.try_get("regression_case_yaml")?,
                    target_content_sha256: a.try_get("target_content_sha256")?,
                    regression_content_sha256: a.try_get("regression_content_sha256")?,
                    artifact_sha256: a.try_get("artifact_sha256")?,
                })
            })
            .transpose()
            .map_err(db_err)?;
        let creation = match (
            row.try_get("git_creation_token").map_err(db_err)?,
            row.try_get("git_ref_created_oid").map_err(db_err)?,
            row.try_get("git_worktree_path").map_err(db_err)?,
            row.try_get::<Option<DateTime<Utc>>, _>("git_branch_created_at")
                .map_err(db_err)?,
        ) {
            (Some(token), Some(oid), Some(path), Some(_)) => Some(GitCreation { token, oid, path }),
            _ => None,
        };
        let claim = ProposalClaim {
            proposal,
            artifact,
            creation,
            owner: worker.into(),
            attempt: row.try_get("submission_attempts").map_err(db_err)?,
            last_error: row.try_get("last_submission_error").map_err(db_err)?,
        };
        tx.commit().await.map_err(db_err)?;
        Ok(Some(claim))
    }
    pub async fn renew_proposal_lease(
        &self,
        c: &ProposalClaim,
        secs: i64,
        now: DateTime<Utc>,
    ) -> ResultDb<bool> {
        Ok(sqlx::query(
            "UPDATE skill_proposals SET reservation_lease_until=$5 WHERE proposal_id=$1 AND lease_owner=$2
             AND submission_attempts=$3 AND reservation_lease_until>$4",
        )
        .bind(c.proposal.proposal_id)
        .bind(&c.owner)
        .bind(c.attempt)
        .bind(now)
        .bind(now+Duration::seconds(secs))
        .execute(&self.pool).await.map_err(db_err)?.rows_affected()==1)
    }
    pub async fn record_creation(
        &self,
        c: &ProposalClaim,
        token: Uuid,
        path: &str,
        now: DateTime<Utc>,
    ) -> ResultDb<bool> {
        let a = c.artifact.as_ref().ok_or_else(invalid_artifact)?;
        Ok(sqlx::query(
            "UPDATE skill_proposals SET git_creation_token=$5,git_branch_created_at=$4,
             git_ref_created_oid=$6,git_worktree_path=$7 WHERE proposal_id=$1 AND lease_owner=$2 AND
             submission_attempts=$3 AND reservation_lease_until>$4",
        )
        .bind(c.proposal.proposal_id)
        .bind(&c.owner)
        .bind(c.attempt)
        .bind(now)
        .bind(token)
        .bind(&a.base_commit_sha)
        .bind(path)
        .execute(&self.pool)
        .await
        .map_err(db_err)?
        .rows_affected()
            == 1)
    }
    pub async fn settle(
        &self,
        c: &ProposalClaim,
        outcome: SubmissionOutcome,
        now: DateTime<Utc>,
    ) -> ResultDb<bool> {
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        let backoff = Some(now + Duration::seconds(retry_backoff_secs(c.attempt)));
        let (state, code, url, sha, until) = match outcome {
            SubmissionOutcome::Submitted(url, sha) => {
                if sha.as_deref().is_none_or(|s| {
                    !(7..=64).contains(&s.len()) || !s.bytes().all(|b| b.is_ascii_hexdigit())
                }) {
                    return Err(invalid_artifact());
                }
                (
                    "submitted",
                    None,
                    url.as_deref().map(checked_pr_url).transpose()?,
                    sha,
                    None,
                )
            }
            SubmissionOutcome::Failed(code) => ("failed", Some(code), None, None, None),
            SubmissionOutcome::Retry(code) => ("reserved", Some(code), None, None, backoff),
            SubmissionOutcome::Inspect(code) => ("reconciling", Some(code), None, None, backoff),
        };
        let id = c.proposal.proposal_id;
        let res=sqlx::query(
            "UPDATE skill_proposals SET submission_state=$5,last_submission_error=$6,pr_url=$7,commit_sha=$8,
             reservation_lease_until=$9,lease_owner=NULL
             WHERE proposal_id=$1 AND lease_owner=$2 AND submission_attempts=$3 AND
             reservation_lease_until>$4",
        )
        .bind(id)
        .bind(&c.owner)
        .bind(c.attempt)
        .bind(now)
        .bind(state)
        .bind(code)
        .bind(url)
        .bind(sha)
        .bind(until)
 .execute(&mut *tx).await.map_err(db_err)?;
        if res.rows_affected() == 0 {
            return Ok(false);
        }
        if state == "failed" {
            sqlx::query(
            "INSERT INTO kanban_cards(card_id,title,description,column_status,priority,card_kind) VALUES($1,
             $2,$3,'blocked_failed','high','manual')",
        )
        .bind(Uuid::new_v4())
        .bind(format!("Review Hermes proposal {id}"))
        .bind(code)
        .execute(&mut *tx).await.map_err(db_err)?;
        }
        if until.is_none() {
            account(&mut tx, c.proposal.run_id, now).await?;
        }
        tx.commit().await.map_err(db_err)?;
        Ok(true)
    }
}
pub struct EmbeddedReservation {
    tx: Tx<'static>,
    id: Uuid,
    lease: RunLease,
}
impl EmbeddedReservation {
    pub async fn confirm(mut self, url: Option<&str>, sha: Option<&str>) -> ResultDb<()> {
        let now = Utc::now();
        self.lease.lock(&mut self.tx, now).await?;
        sqlx::query(
            "UPDATE skill_proposals SET submission_state='submitted',pr_url=$2,commit_sha=$3,
             reservation_lease_until=NULL WHERE proposal_id=$1",
        )
        .bind(self.id)
        .bind(url.map(checked_pr_url).transpose()?)
        .bind(sha)
        .execute(&mut *self.tx)
        .await
        .map_err(db_err)?;
        account(&mut self.tx, self.lease.run_id, now).await?;
        self.tx.commit().await.map_err(db_err)
    }
}

impl SqlxHermesRepository {
    pub async fn provenance(&self, id: Uuid) -> ResultDb<EvalProvenanceSyncInput> {
        let row=sqlx::query(
            "SELECT * FROM eval_runs WHERE run_id=$1 AND status<>'running' AND NOT EXISTS(SELECT FROM
             skill_proposals WHERE run_id=$1 AND submission_state NOT IN ('submitted','failed'))",
        )
        .bind(id)
        .fetch_optional(&self.pool).await.map_err(db_err)?.ok_or_else(stale)?;
        let run = row_to_run(&row)?;
        // Segment is stable across retry CAS. The mutable finding's run_id is not.
        let groups: Vec<String> = sqlx::query_scalar(
            "SELECT DISTINCT f.segment FROM eval_run_finding_attempts a JOIN eval_findings f
             USING(session_id,evaluator_version)
             WHERE a.run_id=$1 ORDER BY f.segment",
        )
        .bind(id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;
        let mut segments = groups
            .iter()
            .map(|s| parse_segment(s))
            .collect::<ResultDb<Vec<_>>>()?;
        let mut proposals = Vec::new();
        for row in sqlx::query(
            "SELECT * FROM skill_proposals WHERE run_id=$1 AND submission_state='submitted' ORDER BY
             proposal_id",
        )
        .bind(id)
        .fetch_all(&self.pool).await.map_err(db_err)?{
 let p=row_to_proposal(&row)?;
 segments.push(p.segment);
 let finding_count=p.diff_summary.split_once(" findings,").and_then(|(prefix,_)|prefix.rsplit_once('(')).and_then(|(_,n)|n.parse().ok()).unwrap_or(0);
 proposals.push(EvalProposalProvenance{proposal_id:p.proposal_id,segment:p.segment,target_path:p.target_path,branch_name:p.branch_name,finding_count});
 }
        Ok(EvalProvenanceSyncInput {
            run_id: id,
            evaluator_version: run.evaluator_version,
            segments,
            evaluated_count: run.evaluated_count as usize,
            unmeasured_count: run.unmeasured_count as usize,
            proposals,
            valid_at: run.finished_at.unwrap_or(run.started_at),
        })
    }
    pub async fn sync_provenance(&self, id: Uuid, memory: &TemporalMemoryService) -> ResultDb<()> {
        let input = self.provenance(id).await?;
        memory.record_eval_provenance(input).await?;
        sqlx::query("UPDATE eval_runs SET provenance_synced_at=$2 WHERE run_id=$1")
            .bind(id)
            .bind(Utc::now())
            .execute(&self.pool)
            .await
            .map_err(db_err)?;
        Ok(())
    }
    pub async fn inspect_consistency(&self) -> ResultDb<usize> {
        self.inspect_consistency_with_lease(None).await
    }

    pub(crate) async fn inspect_consistency_with_lease(
        &self,
        lease: Option<crate::automation::service::ConsistencyLease>,
    ) -> ResultDb<usize> {
        let stuck:i64=sqlx::query_scalar(
            "SELECT (SELECT count(*) FROM eval_runs WHERE status='running' AND lease_expires_at<=now())+
             (SELECT count(*) FROM skill_proposals WHERE submission_state IN ('reserved','submitting',
             'reconciling') AND reservation_lease_until<=now())",
        )
        .fetch_one(&self.pool).await.map_err(db_err)?;
        let mut drift = stuck as usize;
        let runs:Vec<(Uuid,bool)>=sqlx::query_as(
            "SELECT run_id,provenance_synced_at IS NOT NULL FROM eval_runs r WHERE status<>'running'
             AND NOT EXISTS(SELECT FROM skill_proposals p WHERE p.run_id=r.run_id AND p.submission_state NOT
             IN ('submitted','failed'))",
        )
        .fetch_all(&self.pool).await.map_err(db_err)?;
        for (id, synced) in runs {
            let input = self.provenance(id).await?;
            let ep = TemporalMemoryService::eval_episode(&input);
            let expected: Vec<_> = ep
                .edges
                .iter()
                .map(|edge| {
                    json!([
                        edge.relation.as_str(),
                        edge.target.canonical_key,
                        edge.fact,
                        edge.target.entity_kind.as_str()
                    ])
                })
                .collect();
            let matches:bool=sqlx::query_scalar(
            "SELECT EXISTS(SELECT FROM temporal_episodes ep JOIN temporal_entities src ON
             src.canonical_key=ep.source_ref AND src.entity_kind='eval_run'
             WHERE ep.episode_kind='eval_provenance' AND ep.source_ref=$1 AND ep.content_sha256=$2 AND
             ep.summary=$3 AND ep.segment=$4 AND ep.role_acl=$5
             AND NOT EXISTS(SELECT FROM jsonb_array_elements($6::jsonb) item WHERE NOT EXISTS(
             SELECT FROM temporal_edges e JOIN temporal_entities dst ON dst.entity_id=e.target_entity_id
             WHERE e.episode_id=ep.episode_id AND e.source_entity_id=src.entity_id AND e.invalid_at IS NULL
             AND e.expired_at IS NULL
             AND item.value=jsonb_build_array(e.relation,dst.canonical_key,e.fact,dst.entity_kind)))
             AND (SELECT count(*) FROM temporal_edges e WHERE e.episode_id=ep.episode_id AND e.invalid_at IS
             NULL AND e.expired_at IS NULL)=jsonb_array_length($6))",
        )
        .bind(&ep.source_ref)
        .bind(&ep.content_sha256)
        .bind(&ep.summary)
        .bind(segment_to_str(ep.segment))
        .bind(ep.role_acl.as_str())
        .bind(json!(expected))
        .fetch_one(&self.pool).await.map_err(db_err)?;
            if synced && matches {
                continue;
            }
            drift += 1;
            let mut tx = self.pool.begin().await.map_err(db_err)?;
            let expires = match lease {
                Some(lease) => Some(lease.fence(&mut tx).await?),
                None => None,
            };
            sqlx::query("UPDATE eval_runs SET provenance_synced_at=NULL WHERE run_id=$1")
                .bind(id)
                .execute(&mut *tx)
                .await
                .map_err(db_err)?;
            let queued = enqueue_provenance(&mut tx, id, Utc::now()).await?;
            crate::automation::service::audit_repair(&mut tx, &queued).await?;
            if let Some(deadline) = expires {
                crate::automation::service::commit_before_expiry(tx, deadline).await?;
            } else {
                tx.commit().await.map_err(db_err)?;
            }
        }
        Ok(drift)
    }
}

impl SqlxHermesRepository {
    /// Consume the token only while holding the row lock across Git's ref CAS.
    pub async fn lock_creation(
        &self,
        c: &ProposalClaim,
        token: Uuid,
        base: &str,
        now: DateTime<Utc>,
    ) -> ResultDb<Tx<'static>> {
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        let res = sqlx::query(
            "UPDATE skill_proposals SET git_creation_token=NULL,git_branch_created_at=NULL,
             git_ref_created_oid=NULL,git_worktree_path=NULL
             WHERE proposal_id=$1 AND lease_owner=$2 AND submission_attempts=$3 AND
             reservation_lease_until>$4 AND git_creation_token=$5 AND git_ref_created_oid=$6 AND
             git_branch_created_at IS NOT NULL AND git_worktree_path IS NOT NULL",
        )
        .bind(c.proposal.proposal_id)
        .bind(&c.owner)
        .bind(c.attempt)
        .bind(now)
        .bind(token)
        .bind(base)
        .execute(&mut *tx)
        .await
        .map_err(db_err)?;
        if res.rows_affected() != 1 {
            return Err(stale());
        }
        Ok(tx)
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    fn sample_proposal(run_id: Uuid, target_path: &str) -> SkillProposalRecord {
        SkillProposalRecord {
            proposal_id: Uuid::new_v4(),
            run_id,
            segment: SopSegment::Ebis,
            target_path: target_path.to_string(),
            branch_name: format!(
                "hermes/skill-ebis-20261204-{}",
                &Uuid::new_v4().simple().to_string()[..8]
            ),
            pr_url: None,
            diff_summary: "add verbatim keytool check".to_string(),
            proposed_content_sha256: "a".repeat(64),
            benchmark_passed: false,
            benchmark_report_sha256: None,
            status: SkillProposalStatus::PendingBenchmark,
            reviewed_by: None,
            review_note: None,
            reviewed_at: None,
            created_at: Utc::now(),
        }
    }

    #[tokio::test]
    async fn in_memory_repository_enforces_benchmark_gate_and_dedup() {
        let repo = InMemoryHermesRepository::new();
        let run_id = Uuid::new_v4();
        let run = EvalRunRecord {
            run_id,
            evaluator_version: "v1".to_string(),
            source_kind: "postgres".to_string(),
            sampled_fail_count: 1,
            sampled_pass_count: 0,
            evaluated_count: 1,
            unmeasured_count: 0,
            proposals_created: 1,
            status: EvalRunStatus::Completed,
            started_at: Utc::now(),
            finished_at: Some(Utc::now()),
        };
        repo.create_run(run.clone()).await.expect("create run");
        assert_eq!(repo.list_runs(10, None).await.expect("list").items.len(), 1);

        let session_id = Uuid::new_v4();
        let finding = EvalFindingRecord {
            finding_id: Uuid::new_v4(),
            run_id,
            session_id,
            evaluator_version: "v1".to_string(),
            segment: SopSegment::Ebis,
            sample_bucket: SampleBucket::Fail,
            judge_provider: "local".to_string(),
            judge_fallback: false,
            faithfulness_score: Some(0.5),
            discipline_ok: true,
            advisory_only_ok: true,
            failure_category: Some(FailureCategory::CitationGap),
            reason: "missing citation".to_string(),
            created_at: Utc::now(),
        };
        assert!(repo
            .insert_finding(finding.clone())
            .await
            .expect("first insert"));
        assert!(!repo.insert_finding(finding).await.expect("dedup insert"));
        assert!(repo.has_finding(session_id, "v1").await.expect("has"));

        // Forbidden soul.md rejected
        let bad = sample_proposal(run_id, "soul.md");
        let err = repo.create_proposal(bad).await.expect_err("reject soul.md");
        assert_eq!(err.code, TriageErrorCode::ProposalTargetForbidden);

        // Valid proposal cannot be approved before benchmark passes
        let prop = sample_proposal(run_id, "skills/ebis.md");
        let pid = prop.proposal_id;
        repo.create_proposal(prop).await.expect("create proposal");
        let admin_id = Uuid::new_v4();
        let err = repo
            .review_proposal(pid, ProposalDecision::Approved, admin_id, None, Utc::now())
            .await
            .expect_err("must require benchmark");
        assert_eq!(err.code, TriageErrorCode::ProposalBenchmarkRequired);

        // Record passing benchmark -> PendingApproval -> Approved
        let after_bm = repo
            .record_benchmark(pid, true, &"b".repeat(64))
            .await
            .expect("record benchmark");
        assert_eq!(after_bm.status, SkillProposalStatus::PendingApproval);
        let approved = repo
            .review_proposal(
                pid,
                ProposalDecision::Approved,
                admin_id,
                Some("LGTM -storepass leak123".to_string()),
                Utc::now(),
            )
            .await
            .expect("approve");
        assert_eq!(approved.status, SkillProposalStatus::Approved);
        assert!(!approved
            .review_note
            .as_deref()
            .unwrap_or("")
            .contains("leak123"));

        // Second review conflicts
        let err = repo
            .review_proposal(pid, ProposalDecision::Rejected, admin_id, None, Utc::now())
            .await
            .expect_err("double review");
        assert_eq!(err.code, TriageErrorCode::ProposalReviewConflict);

        // Rejecting directly from pending_benchmark is allowed
        let prop2 = sample_proposal(run_id, "skills/ebis.md");
        let pid2 = prop2.proposal_id;
        repo.create_proposal(prop2).await.expect("create prop2");
        let failed_bm = repo
            .record_benchmark(pid2, false, &"c".repeat(64))
            .await
            .expect("failed benchmark");
        assert_eq!(failed_bm.status, SkillProposalStatus::PendingBenchmark);
        assert!(!failed_bm.benchmark_passed);

        let rejected = repo
            .review_proposal(pid2, ProposalDecision::Rejected, admin_id, None, Utc::now())
            .await
            .expect("reject from pending_benchmark");
        assert_eq!(rejected.status, SkillProposalStatus::Rejected);
        assert!(repo.get_proposal(pid2).await.expect("get").is_some());

        // Pagination over runs and proposals
        let mut run2 = run.clone();
        run2.run_id = Uuid::new_v4();
        run2.started_at = run.started_at + chrono::Duration::seconds(5);
        repo.create_run(run2.clone()).await.expect("run2");
        run2.status = EvalRunStatus::Failed;
        repo.finish_run(run2).await.expect("finish run2");

        let p1 = repo.list_runs(1, None).await.expect("runs p1");
        assert_eq!(p1.items.len(), 1);
        let cur = PageCursor::decode(p1.next_cursor.as_deref().expect("cursor")).expect("decode");
        let p2 = repo.list_runs(1, Some(cur)).await.expect("runs p2");
        assert_eq!(p2.items.len(), 1);

        let pp1 = repo
            .list_proposals(&ProposalFilter::default(), 1, None)
            .await
            .expect("props p1");
        assert_eq!(pp1.items.len(), 1);
        let pcur =
            PageCursor::decode(pp1.next_cursor.as_deref().expect("pcursor")).expect("pdecode");
        let pp2 = repo
            .list_proposals(&ProposalFilter::default(), 1, Some(pcur))
            .await
            .expect("props p2");
        assert_eq!(pp2.items.len(), 1);

        // Enum parse helpers round-trip
        for s in [
            EvalRunStatus::Running,
            EvalRunStatus::Completed,
            EvalRunStatus::Failed,
        ] {
            assert_eq!(EvalRunStatus::parse(s.as_str()).expect("run status"), s);
        }
        assert!(EvalRunStatus::parse("bad").is_err());
        assert_eq!(
            SampleBucket::parse("fail").expect("fail"),
            SampleBucket::Fail
        );
        assert_eq!(
            SampleBucket::parse("pass").expect("pass"),
            SampleBucket::Pass
        );
        assert!(SampleBucket::parse("bad").is_err());
        for c in [
            FailureCategory::CitationGap,
            FailureCategory::Hallucination,
            FailureCategory::PrematureVerdict,
            FailureCategory::FormattingLoss,
            FailureCategory::RefusalFalsePositive,
            FailureCategory::Other,
        ] {
            assert_eq!(FailureCategory::parse(c.as_str()).expect("cat"), c);
        }
        assert!(FailureCategory::parse("bad").is_err());
    }

    #[tokio::test]
    async fn hermes_validation_filters_and_error_paths_fail_closed() {
        let repo = InMemoryHermesRepository::new();
        let run_id = Uuid::new_v4();

        // finish_run on unknown run_id -> Internal error
        let missing_run = EvalRunRecord {
            run_id,
            evaluator_version: "v1".to_string(),
            source_kind: "postgres".to_string(),
            sampled_fail_count: 0,
            sampled_pass_count: 0,
            evaluated_count: 0,
            unmeasured_count: 0,
            proposals_created: 0,
            status: EvalRunStatus::Completed,
            started_at: Utc::now(),
            finished_at: Some(Utc::now()),
        };
        assert_eq!(
            repo.finish_run(missing_run).await.unwrap_err().code,
            TriageErrorCode::Internal
        );

        // list_runs with invalid non-UUID cursor -> InvalidArgument
        let bad_cursor = PageCursor::new(Utc::now(), "not-a-uuid");
        assert_eq!(
            repo.list_runs(10, Some(bad_cursor.clone()))
                .await
                .unwrap_err()
                .code,
            TriageErrorCode::InvalidArgument
        );

        // validate_proposal_record rejects segment mismatch & invalid sha256
        let mut wrong_seg = sample_proposal(run_id, "skills/retail.md");
        wrong_seg.segment = SopSegment::Ebis;
        assert_eq!(
            repo.create_proposal(wrong_seg).await.unwrap_err().code,
            TriageErrorCode::ProposalTargetForbidden
        );

        let mut bad_sha = sample_proposal(run_id, "skills/ebis.md");
        bad_sha.proposed_content_sha256 = "not-sha256".to_string();
        assert_eq!(
            repo.create_proposal(bad_sha).await.unwrap_err().code,
            TriageErrorCode::InvalidArgument
        );

        // Duplicate branch_name conflicts
        let prop = sample_proposal(run_id, "skills/ebis.md");
        let dup = prop.clone();
        let pid = prop.proposal_id;
        repo.create_proposal(prop).await.expect("first proposal");
        assert_eq!(
            repo.create_proposal(dup).await.unwrap_err().code,
            TriageErrorCode::ProposalReviewConflict
        );

        // list_proposals with status/segment filters and invalid cursor
        let filtered = repo
            .list_proposals(
                &ProposalFilter {
                    status: Some(SkillProposalStatus::PendingBenchmark),
                    segment: Some(SopSegment::Ebis),
                },
                10,
                None,
            )
            .await
            .expect("filtered proposals");
        assert_eq!(filtered.items.len(), 1);
        assert_eq!(
            repo.list_proposals(&ProposalFilter::default(), 10, Some(bad_cursor))
                .await
                .unwrap_err()
                .code,
            TriageErrorCode::InvalidArgument
        );

        // record_benchmark rejects invalid sha256, unknown proposal, and non-pending_benchmark
        assert_eq!(
            repo.record_benchmark(pid, true, "short")
                .await
                .unwrap_err()
                .code,
            TriageErrorCode::InvalidArgument
        );
        assert_eq!(
            repo.record_benchmark(Uuid::new_v4(), true, &"d".repeat(64))
                .await
                .unwrap_err()
                .code,
            TriageErrorCode::ProposalNotFound
        );
        repo.record_benchmark(pid, true, &"d".repeat(64))
            .await
            .expect("pass benchmark");
        assert_eq!(
            repo.record_benchmark(pid, true, &"e".repeat(64))
                .await
                .unwrap_err()
                .code,
            TriageErrorCode::ProposalReviewConflict
        );

        // review_proposal on unknown id -> ProposalNotFound
        assert_eq!(
            repo.review_proposal(
                Uuid::new_v4(),
                ProposalDecision::Rejected,
                Uuid::new_v4(),
                None,
                Utc::now()
            )
            .await
            .unwrap_err()
            .code,
            TriageErrorCode::ProposalNotFound
        );

        // Enum helpers
        for st in [
            SkillProposalStatus::PendingBenchmark,
            SkillProposalStatus::PendingApproval,
            SkillProposalStatus::Approved,
            SkillProposalStatus::Rejected,
        ] {
            assert_eq!(SkillProposalStatus::parse(st.as_str()).expect("status"), st);
        }
        assert!(SkillProposalStatus::parse("invalid").is_err());
        assert_eq!(ProposalDecision::Approved.as_str(), "approved");
        assert_eq!(ProposalDecision::Rejected.as_str(), "rejected");

        // SqlxHermesRepository lazy-pool pure validation paths (no live Postgres needed)
        let lazy_pool = sqlx::postgres::PgPoolOptions::new()
            .connect_lazy("postgres://postgres:postgres@127.0.0.1:1/triage_unused")
            .expect("lazy pool");
        let sqlx_repo = SqlxHermesRepository::new(lazy_pool);
        assert_eq!(
            sqlx_repo
                .record_benchmark(pid, true, "bad-sha")
                .await
                .unwrap_err()
                .code,
            TriageErrorCode::InvalidArgument
        );
        let bad_target = sample_proposal(run_id, "soul.md");
        assert_eq!(
            sqlx_repo.create_proposal(bad_target,ProposalArtifact::new("---\nsegment: EBIS\nversion: 2\nupdated_at: 2026-12-04\n---\n# EBIS\nOK.\n".into(),"title".into(),"a".repeat(40),None).unwrap(),&RunLease::standalone(run_id))
                .await
                .unwrap_err()
                .code,
            TriageErrorCode::ProposalTargetForbidden
        );

        // P1B-C01 & P1B-C02 repository helpers: list_findings_in_window, has_proposal_branch,
        // update_proposal_pr_url (Ok + ProposalNotFound + scrubbing), delete_pending_proposal.
        let now = Utc::now();
        let f1 = EvalFindingRecord {
            finding_id: Uuid::new_v4(),
            run_id,
            session_id: Uuid::new_v4(),
            evaluator_version: "eval-p1bc-unit".into(),
            segment: SopSegment::Ebis,
            sample_bucket: SampleBucket::Fail,
            judge_provider: "local".into(),
            judge_fallback: false,
            faithfulness_score: Some(0.4),
            discipline_ok: false,
            advisory_only_ok: true,
            failure_category: Some(FailureCategory::CitationGap),
            reason: "unit".into(),
            created_at: now,
        };
        assert!(repo.insert_finding(f1.clone()).await.expect("insert f1"));
        let listed = repo
            .list_findings_in_window(
                now - chrono::Duration::minutes(1),
                now + chrono::Duration::minutes(1),
                "eval-p1bc-unit",
            )
            .await
            .expect("list_findings_in_window");
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].finding_id, f1.finding_id);
        assert!(repo
            .list_findings_in_window(now, now, "eval-other")
            .await
            .expect("empty version")
            .is_empty());

        let mut p_res = sample_proposal(run_id, "skills/ebis.md");
        p_res.branch_name = "hermes/ebis-p1bc-unit".into();
        let p_res_id = p_res.proposal_id;
        assert!(!repo
            .has_proposal_branch(&p_res.branch_name)
            .await
            .expect("before"));
        repo.create_proposal(p_res.clone())
            .await
            .expect("create reservation");
        assert!(repo
            .has_proposal_branch(&p_res.branch_name)
            .await
            .expect("after"));
        let synthetic_secret = ["synth", "secret", "value"].join("_");
        let raw_pr_url = format!("https://git.local/pr/99?password={synthetic_secret}");
        repo.update_proposal_pr_url(p_res_id, &raw_pr_url)
            .await
            .expect("update pr_url");
        let updated = repo
            .get_proposal(p_res_id)
            .await
            .expect("get")
            .expect("some");
        assert!(updated
            .pr_url
            .as_deref()
            .unwrap_or("")
            .contains("git.local/pr/99"));
        assert!(!updated
            .pr_url
            .as_deref()
            .unwrap_or("")
            .contains(&synthetic_secret));
        assert_eq!(
            repo.update_proposal_pr_url(Uuid::new_v4(), "https://git.local/pr/0")
                .await
                .unwrap_err()
                .code,
            TriageErrorCode::ProposalNotFound
        );

        // delete_pending_proposal removes unbenchmarked PendingBenchmark only
        repo.delete_pending_proposal(p_res_id)
            .await
            .expect("delete pending");
        assert!(!repo
            .has_proposal_branch(&p_res.branch_name)
            .await
            .expect("deleted"));
        // Preserves proposals that already transitioned past PendingBenchmark
        repo.delete_pending_proposal(pid)
            .await
            .expect("preserve benchmarked");
        assert!(repo.get_proposal(pid).await.expect("get pid").is_some());
    }
}
