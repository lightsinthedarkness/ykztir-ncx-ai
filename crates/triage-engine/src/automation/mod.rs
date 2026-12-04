//! Phase 3 Self-Hosted Non-DB Knowledge Automation & Human Approvals Queue
//! (`F8-self-hosted-automation`).

pub mod repo_memory;
pub mod repo_postgres;
pub mod service;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::db::PageCursor;
use crate::error::{TriageError, TriageErrorCode};

pub const MAX_AUTOMATION_SUMMARY_CHARS: usize = 2_000;
pub const MAX_APPROVAL_TITLE_CHARS: usize = 256;
pub const MAX_APPROVAL_DRAFT_CHARS: usize = 16_000;
pub const MAX_REVIEW_NOTE_CHARS: usize = 1_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AutomationWorkflowKind {
    SopFreshnessAudit,
    KnowledgeConsistencySync,
    PeriodicTriageReportDraft,
}

impl AutomationWorkflowKind {
    pub fn as_str(self) -> &'static str {
        match self {
            AutomationWorkflowKind::SopFreshnessAudit => "sop_freshness_audit",
            AutomationWorkflowKind::KnowledgeConsistencySync => "knowledge_consistency_sync",
            AutomationWorkflowKind::PeriodicTriageReportDraft => "periodic_triage_report_draft",
        }
    }

    pub fn parse_str(raw: &str) -> Result<Self, TriageError> {
        match raw {
            "sop_freshness_audit" => Ok(AutomationWorkflowKind::SopFreshnessAudit),
            "knowledge_consistency_sync" => Ok(AutomationWorkflowKind::KnowledgeConsistencySync),
            "periodic_triage_report_draft" => Ok(AutomationWorkflowKind::PeriodicTriageReportDraft),
            _ => Err(TriageError::new(
                TriageErrorCode::InvalidArgument,
                format!("unsupported workflow_kind: {raw}"),
            )),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TriggerSource {
    ManualAdmin,
    ScheduledDaemon,
}

impl TriggerSource {
    pub fn as_str(self) -> &'static str {
        match self {
            TriggerSource::ManualAdmin => "manual_admin",
            TriggerSource::ScheduledDaemon => "scheduled_daemon",
        }
    }

    pub fn parse_str(raw: &str) -> Result<Self, TriageError> {
        match raw {
            "manual_admin" => Ok(TriggerSource::ManualAdmin),
            "scheduled_daemon" => Ok(TriggerSource::ScheduledDaemon),
            _ => Err(TriageError::new(
                TriageErrorCode::InvalidArgument,
                format!("unsupported trigger_source: {raw}"),
            )),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AutomationRunStatus {
    Running,
    Completed,
    Failed,
}

impl AutomationRunStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            AutomationRunStatus::Running => "running",
            AutomationRunStatus::Completed => "completed",
            AutomationRunStatus::Failed => "failed",
        }
    }

    pub fn parse_str(raw: &str) -> Result<Self, TriageError> {
        match raw {
            "running" => Ok(AutomationRunStatus::Running),
            "completed" => Ok(AutomationRunStatus::Completed),
            "failed" => Ok(AutomationRunStatus::Failed),
            _ => Err(TriageError::new(
                TriageErrorCode::InvalidArgument,
                format!("unsupported automation run status: {raw}"),
            )),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalStatus {
    Pending,
    Approved,
    Rejected,
}

impl ApprovalStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            ApprovalStatus::Pending => "pending",
            ApprovalStatus::Approved => "approved",
            ApprovalStatus::Rejected => "rejected",
        }
    }

    pub fn parse_str(raw: &str) -> Result<Self, TriageError> {
        match raw {
            "pending" => Ok(ApprovalStatus::Pending),
            "approved" => Ok(ApprovalStatus::Approved),
            "rejected" => Ok(ApprovalStatus::Rejected),
            _ => Err(TriageError::new(
                TriageErrorCode::InvalidArgument,
                format!("unsupported approval status: {raw}"),
            )),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalDecision {
    Approved,
    Rejected,
}

impl ApprovalDecision {
    pub fn as_status(self) -> ApprovalStatus {
        match self {
            ApprovalDecision::Approved => ApprovalStatus::Approved,
            ApprovalDecision::Rejected => ApprovalStatus::Rejected,
        }
    }

    pub fn parse_str(raw: &str) -> Result<Self, TriageError> {
        match raw {
            "approved" => Ok(ApprovalDecision::Approved),
            "rejected" => Ok(ApprovalDecision::Rejected),
            _ => Err(TriageError::new(
                TriageErrorCode::InvalidArgument,
                "decision must be 'approved' or 'rejected'",
            )),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AutomationRunRecord {
    pub run_id: Uuid,
    pub workflow_kind: AutomationWorkflowKind,
    pub trigger_source: TriggerSource,
    pub triggered_by: Option<Uuid>,
    pub status: AutomationRunStatus,
    pub items_scanned: i32,
    pub findings_count: i32,
    pub summary: String,
    pub started_at: DateTime<Utc>,
    pub finished_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AutomationApprovalRecord {
    pub approval_id: Uuid,
    pub run_id: Uuid,
    pub workflow_kind: AutomationWorkflowKind,
    pub title: String,
    pub draft_markdown: String,
    pub draft_sha256: String,
    pub status: ApprovalStatus,
    pub reviewed_by: Option<Uuid>,
    pub review_note: Option<String>,
    pub reviewed_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AutomationRunFilter {
    pub workflow_kind: Option<AutomationWorkflowKind>,
    pub limit: i64,
    pub cursor: Option<PageCursor>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AutomationApprovalFilter {
    pub status: Option<ApprovalStatus>,
    pub workflow_kind: Option<AutomationWorkflowKind>,
    pub limit: i64,
    pub cursor: Option<PageCursor>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AutomationRunPage {
    pub items: Vec<AutomationRunRecord>,
    pub next_cursor: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AutomationApprovalPage {
    pub items: Vec<AutomationApprovalRecord>,
    pub next_cursor: Option<String>,
}

#[async_trait]
pub trait AutomationRepository: Send + Sync {
    async fn create_run(&self, run: AutomationRunRecord) -> Result<(), TriageError>;

    async fn finish_run(&self, run: AutomationRunRecord) -> Result<(), TriageError>;

    async fn list_runs(
        &self,
        filter: AutomationRunFilter,
    ) -> Result<AutomationRunPage, TriageError>;

    async fn create_approval(&self, approval: AutomationApprovalRecord) -> Result<(), TriageError>;

    async fn get_approval(
        &self,
        approval_id: Uuid,
    ) -> Result<Option<AutomationApprovalRecord>, TriageError>;

    async fn list_approvals(
        &self,
        filter: AutomationApprovalFilter,
    ) -> Result<AutomationApprovalPage, TriageError>;

    async fn decide_approval(
        &self,
        approval_id: Uuid,
        decision: ApprovalDecision,
        reviewer_id: Uuid,
        review_note: Option<String>,
        reviewed_at: DateTime<Utc>,
    ) -> Result<AutomationApprovalRecord, TriageError>;
}

pub use repo_memory::InMemoryAutomationRepository;
pub use repo_postgres::SqlxAutomationRepository;
pub use service::{
    AutomationService, TriggerWorkflowInput, TriggerWorkflowOutcome, DEFAULT_STALE_DAYS,
    MAX_AUTOMATION_SCAN_ITEMS, MAX_STALE_DAYS, MIN_STALE_DAYS,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn automation_enums_roundtrip_and_reject_invalid() {
        for kind in [
            AutomationWorkflowKind::SopFreshnessAudit,
            AutomationWorkflowKind::KnowledgeConsistencySync,
            AutomationWorkflowKind::PeriodicTriageReportDraft,
        ] {
            assert_eq!(
                AutomationWorkflowKind::parse_str(kind.as_str()).expect("kind"),
                kind
            );
        }
        assert!(AutomationWorkflowKind::parse_str("bad").is_err());

        for src in [TriggerSource::ManualAdmin, TriggerSource::ScheduledDaemon] {
            assert_eq!(TriggerSource::parse_str(src.as_str()).expect("src"), src);
        }
        assert!(TriggerSource::parse_str("cron").is_err());

        for st in [
            AutomationRunStatus::Running,
            AutomationRunStatus::Completed,
            AutomationRunStatus::Failed,
        ] {
            assert_eq!(AutomationRunStatus::parse_str(st.as_str()).expect("st"), st);
        }
        assert!(AutomationRunStatus::parse_str("bad").is_err());

        for st in [
            ApprovalStatus::Pending,
            ApprovalStatus::Approved,
            ApprovalStatus::Rejected,
        ] {
            assert_eq!(ApprovalStatus::parse_str(st.as_str()).expect("st"), st);
        }
        assert!(ApprovalStatus::parse_str("bad").is_err());

        assert_eq!(
            ApprovalDecision::parse_str("approved").expect("ok"),
            ApprovalDecision::Approved
        );
        assert_eq!(
            ApprovalDecision::parse_str("rejected").expect("ok"),
            ApprovalDecision::Rejected
        );
        assert!(ApprovalDecision::parse_str("maybe").is_err());
    }

    #[tokio::test]
    async fn in_memory_automation_repo_enforces_review_lock_and_pagination() {
        let repo = InMemoryAutomationRepository::new();
        let now = Utc::now();
        let run_id = Uuid::new_v4();
        let admin_id = Uuid::new_v4();
        repo.create_run(AutomationRunRecord {
            run_id,
            workflow_kind: AutomationWorkflowKind::SopFreshnessAudit,
            trigger_source: TriggerSource::ManualAdmin,
            triggered_by: Some(admin_id),
            status: AutomationRunStatus::Running,
            items_scanned: 0,
            findings_count: 0,
            summary: "starting".to_string(),
            started_at: now,
            finished_at: None,
        })
        .await
        .expect("create run");

        repo.finish_run(AutomationRunRecord {
            run_id,
            workflow_kind: AutomationWorkflowKind::SopFreshnessAudit,
            trigger_source: TriggerSource::ManualAdmin,
            triggered_by: Some(admin_id),
            status: AutomationRunStatus::Completed,
            items_scanned: 4,
            findings_count: 1,
            summary: "1 stale SOP".to_string(),
            started_at: now,
            finished_at: Some(now),
        })
        .await
        .expect("finish run");

        let approval_id = Uuid::new_v4();
        repo.create_approval(AutomationApprovalRecord {
            approval_id,
            run_id,
            workflow_kind: AutomationWorkflowKind::SopFreshnessAudit,
            title: "Stale SOP Audit".to_string(),
            draft_markdown: "# Audit".to_string(),
            draft_sha256: "a".repeat(64),
            status: ApprovalStatus::Pending,
            reviewed_by: None,
            review_note: None,
            reviewed_at: None,
            created_at: now,
        })
        .await
        .expect("create approval");

        let approved = repo
            .decide_approval(
                approval_id,
                ApprovalDecision::Approved,
                admin_id,
                Some("ok".to_string()),
                now,
            )
            .await
            .expect("approve");
        assert_eq!(approved.status, ApprovalStatus::Approved);

        let conflict = repo
            .decide_approval(approval_id, ApprovalDecision::Rejected, admin_id, None, now)
            .await
            .expect_err("double review");
        assert_eq!(conflict.code, TriageErrorCode::ReviewConflict);

        let missing = repo
            .decide_approval(
                Uuid::new_v4(),
                ApprovalDecision::Approved,
                admin_id,
                None,
                now,
            )
            .await
            .expect_err("missing");
        assert_eq!(missing.code, TriageErrorCode::ApprovalNotFound);

        let runs = repo
            .list_runs(AutomationRunFilter {
                workflow_kind: Some(AutomationWorkflowKind::SopFreshnessAudit),
                limit: 10,
                cursor: None,
            })
            .await
            .expect("list runs");
        assert_eq!(runs.items.len(), 1);
        assert_eq!(runs.items[0].status, AutomationRunStatus::Completed);

        let apps = repo
            .list_approvals(AutomationApprovalFilter {
                status: Some(ApprovalStatus::Approved),
                workflow_kind: None,
                limit: 10,
                cursor: None,
            })
            .await
            .expect("list approvals");
        assert_eq!(apps.items.len(), 1);
    }
}
