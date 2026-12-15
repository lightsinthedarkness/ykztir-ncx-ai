//! Persistence port, in-memory fake, and PostgreSQL (`sqlx`) adapter for Loop 2
//! Hermes evaluation runs, findings, and skill proposals (`0007_hermes_eval.sql`).

use chrono::{DateTime, Utc};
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
    async fn create_proposal(&self, proposal: SkillProposalRecord) -> Result<(), TriageError>;
    async fn update_proposal_pr_url(
        &self,
        proposal_id: Uuid,
        pr_url: &str,
    ) -> Result<(), TriageError>;
    /// Rolls back an unreviewed `pending_benchmark` reservation when external sink submission fails.
    async fn delete_pending_proposal(&self, proposal_id: Uuid) -> Result<(), TriageError>;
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

    async fn create_proposal(&self, mut proposal: SkillProposalRecord) -> Result<(), TriageError> {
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

    async fn update_proposal_pr_url(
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

    async fn delete_pending_proposal(&self, proposal_id: Uuid) -> Result<(), TriageError> {
        let mut proposals = self.proposals.lock().await;
        proposals.retain(|p| {
            !(p.proposal_id == proposal_id
                && p.status == SkillProposalStatus::PendingBenchmark
                && p.benchmark_report_sha256.is_none())
        });
        Ok(())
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
    async fn create_run(&self, run: EvalRunRecord) -> Result<(), TriageError> {
        sqlx::query(
            "INSERT INTO eval_runs (
                run_id, evaluator_version, source_kind, sampled_fail_count, sampled_pass_count,
                evaluated_count, unmeasured_count, proposals_created, status, started_at, finished_at
            ) VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11)",
        )
        .bind(run.run_id)
        .bind(&run.evaluator_version)
        .bind(&run.source_kind)
        .bind(run.sampled_fail_count)
        .bind(run.sampled_pass_count)
        .bind(run.evaluated_count)
        .bind(run.unmeasured_count)
        .bind(run.proposals_created)
        .bind(run.status.as_str())
        .bind(run.started_at)
        .bind(run.finished_at)
        .execute(&self.pool)
        .await
        .map_err(|e| map_db_error("create eval_run", e))?;
        Ok(())
    }

    async fn finish_run(&self, run: EvalRunRecord) -> Result<(), TriageError> {
        let res = sqlx::query(
            "UPDATE eval_runs
             SET sampled_fail_count = $2,
                 sampled_pass_count = $3,
                 evaluated_count = $4,
                 unmeasured_count = $5,
                 proposals_created = $6,
                 status = $7,
                 finished_at = $8
             WHERE run_id = $1",
        )
        .bind(run.run_id)
        .bind(run.sampled_fail_count)
        .bind(run.sampled_pass_count)
        .bind(run.evaluated_count)
        .bind(run.unmeasured_count)
        .bind(run.proposals_created)
        .bind(run.status.as_str())
        .bind(run.finished_at)
        .execute(&self.pool)
        .await
        .map_err(|e| map_db_error("finish eval_run", e))?;
        if res.rows_affected() == 0 {
            return Err(TriageError::new(
                TriageErrorCode::Internal,
                "eval_run disappeared during finish",
            ));
        }
        Ok(())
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

    async fn insert_finding(&self, mut finding: EvalFindingRecord) -> Result<bool, TriageError> {
        finding.reason = scrub_secrets(&finding.reason);
        let res = sqlx::query(
            "INSERT INTO eval_findings (
                finding_id, run_id, session_id, evaluator_version, segment, sample_bucket,
                judge_provider, judge_fallback, faithfulness_score, discipline_ok,
                advisory_only_ok, failure_category, reason, created_at
            ) VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14)
            ON CONFLICT (session_id, evaluator_version) DO NOTHING",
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
        .bind(&finding.reason)
        .bind(finding.created_at)
        .execute(&self.pool)
        .await
        .map_err(|e| map_db_error("insert eval_finding", e))?;
        Ok(res.rows_affected() > 0)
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

    async fn create_proposal(&self, mut proposal: SkillProposalRecord) -> Result<(), TriageError> {
        validate_proposal_record(&proposal)?;
        proposal.diff_summary = scrub_secrets(&proposal.diff_summary);
        sqlx::query(
            "INSERT INTO skill_proposals (
                proposal_id, run_id, segment, target_path, branch_name, pr_url,
                diff_summary, proposed_content_sha256, benchmark_passed,
                benchmark_report_sha256, status, reviewed_by, review_note, reviewed_at, created_at
            ) VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15)",
        )
        .bind(proposal.proposal_id)
        .bind(proposal.run_id)
        .bind(segment_to_str(proposal.segment))
        .bind(&proposal.target_path)
        .bind(&proposal.branch_name)
        .bind(&proposal.pr_url)
        .bind(&proposal.diff_summary)
        .bind(&proposal.proposed_content_sha256)
        .bind(proposal.benchmark_passed)
        .bind(&proposal.benchmark_report_sha256)
        .bind(proposal.status.as_str())
        .bind(proposal.reviewed_by)
        .bind(&proposal.review_note)
        .bind(proposal.reviewed_at)
        .bind(proposal.created_at)
        .execute(&self.pool)
        .await
        .map_err(|e| {
            if crate::db::is_unique_violation(&e, "skill_proposals_branch_name_key") {
                TriageError::new(
                    TriageErrorCode::ProposalReviewConflict,
                    "proposal branch_name already exists",
                )
            } else {
                map_db_error("create skill_proposal", e)
            }
        })?;
        Ok(())
    }

    async fn update_proposal_pr_url(
        &self,
        proposal_id: Uuid,
        pr_url: &str,
    ) -> Result<(), TriageError> {
        let scrubbed = scrub_secrets(pr_url);
        let res = sqlx::query(
            "UPDATE skill_proposals
             SET pr_url = $2
             WHERE proposal_id = $1",
        )
        .bind(proposal_id)
        .bind(&scrubbed)
        .execute(&self.pool)
        .await
        .map_err(|e| map_db_error("update skill_proposal pr_url", e))?;
        if res.rows_affected() == 0 {
            return Err(TriageError::new(
                TriageErrorCode::ProposalNotFound,
                "skill proposal not found",
            ));
        }
        Ok(())
    }

    async fn delete_pending_proposal(&self, proposal_id: Uuid) -> Result<(), TriageError> {
        sqlx::query(
            "DELETE FROM skill_proposals
             WHERE proposal_id = $1
               AND status = 'pending_benchmark'
               AND benchmark_report_sha256 IS NULL",
        )
        .bind(proposal_id)
        .execute(&self.pool)
        .await
        .map_err(|e| map_db_error("delete pending skill_proposal", e))?;
        Ok(())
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
        let row =
            sqlx::query("SELECT status FROM skill_proposals WHERE proposal_id = $1 FOR UPDATE")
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
            "SELECT status, benchmark_passed FROM skill_proposals WHERE proposal_id = $1 FOR UPDATE",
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
            sqlx_repo
                .create_proposal(bad_target)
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
