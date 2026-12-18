//! Pure Rust Visual Workflow DAG Engine domain, repository port, executor & service (`F15`).

pub mod executor;
pub mod graph;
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
use crate::kanban::WorkflowResumeDecision;

pub use executor::MAX_WAVE_CONCURRENCY;
pub use graph::{
    evaluate_condition, is_url_origin_allowed, parse_webhook_allowlist, validate_and_scrub_graph,
    AllowedOrigin, ConditionOperator, EdgeBranch, ValidatedGraph, WorkflowEdge, WorkflowGraph,
    WorkflowNode, WorkflowNodeKind, WorkflowNodePosition, MAX_APPROVAL_GATES_PER_WORKFLOW,
    MAX_NODE_OUTPUT_BYTES, MAX_WORKFLOW_DESC_CHARS, MAX_WORKFLOW_EDGES, MAX_WORKFLOW_GRAPH_BYTES,
    MAX_WORKFLOW_NAME_CHARS, MAX_WORKFLOW_NODES,
};
pub use repo_memory::InMemoryWorkflowRepository;
pub use repo_postgres::SqlxWorkflowRepository;
pub use service::{
    CreateWorkflowInput, ResumeWorkflowRunInput, TriggerWorkflowRunInput, UpdateWorkflowInput,
    WorkflowService,
};

pub const DEFAULT_WORKFLOW_LIMIT: u32 = 50;
pub const MAX_WORKFLOW_LIMIT: u32 = 100;
pub const MAX_RUN_SUMMARY_CHARS: usize = 2_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum WorkflowTriggerSource {
    ManualAdmin,
    ScheduledDaemon,
    KanbanResume,
}

impl WorkflowTriggerSource {
    pub fn as_str(self) -> &'static str {
        match self {
            WorkflowTriggerSource::ManualAdmin => "manual_admin",
            WorkflowTriggerSource::ScheduledDaemon => "scheduled_daemon",
            WorkflowTriggerSource::KanbanResume => "kanban_resume",
        }
    }

    pub fn parse_str(raw: &str) -> Result<Self, TriageError> {
        match raw.trim() {
            "manual_admin" => Ok(WorkflowTriggerSource::ManualAdmin),
            "scheduled_daemon" => Ok(WorkflowTriggerSource::ScheduledDaemon),
            "kanban_resume" => Ok(WorkflowTriggerSource::KanbanResume),
            _ => Err(TriageError::new(
                TriageErrorCode::InvalidArgument,
                "trigger_source must be manual_admin, scheduled_daemon, or kanban_resume",
            )),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum WorkflowRunStatus {
    Queued,
    Running,
    WaitingApproval,
    Completed,
    Failed,
    Rejected,
}

impl WorkflowRunStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            WorkflowRunStatus::Queued => "queued",
            WorkflowRunStatus::Running => "running",
            WorkflowRunStatus::WaitingApproval => "waiting_approval",
            WorkflowRunStatus::Completed => "completed",
            WorkflowRunStatus::Failed => "failed",
            WorkflowRunStatus::Rejected => "rejected",
        }
    }

    pub fn parse_str(raw: &str) -> Result<Self, TriageError> {
        match raw.trim() {
            "queued" => Ok(WorkflowRunStatus::Queued),
            "running" => Ok(WorkflowRunStatus::Running),
            "waiting_approval" => Ok(WorkflowRunStatus::WaitingApproval),
            "completed" => Ok(WorkflowRunStatus::Completed),
            "failed" => Ok(WorkflowRunStatus::Failed),
            "rejected" => Ok(WorkflowRunStatus::Rejected),
            _ => Err(TriageError::new(
                TriageErrorCode::InvalidArgument,
                "status must be queued, running, waiting_approval, completed, failed, or rejected",
            )),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum WorkflowNodeStatus {
    Pending,
    Running,
    WaitingApproval,
    Completed,
    Skipped,
    Failed,
}

impl WorkflowNodeStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            WorkflowNodeStatus::Pending => "pending",
            WorkflowNodeStatus::Running => "running",
            WorkflowNodeStatus::WaitingApproval => "waiting_approval",
            WorkflowNodeStatus::Completed => "completed",
            WorkflowNodeStatus::Skipped => "skipped",
            WorkflowNodeStatus::Failed => "failed",
        }
    }

    pub fn parse_str(raw: &str) -> Result<Self, TriageError> {
        match raw.trim() {
            "pending" => Ok(WorkflowNodeStatus::Pending),
            "running" => Ok(WorkflowNodeStatus::Running),
            "waiting_approval" => Ok(WorkflowNodeStatus::WaitingApproval),
            "completed" => Ok(WorkflowNodeStatus::Completed),
            "skipped" => Ok(WorkflowNodeStatus::Skipped),
            "failed" => Ok(WorkflowNodeStatus::Failed),
            _ => Err(TriageError::new(
                TriageErrorCode::InvalidArgument,
                "node status must be pending, running, waiting_approval, completed, skipped, or failed",
            )),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct WorkflowRecord {
    pub workflow_id: Uuid,
    pub name: String,
    pub description: String,
    pub is_active: bool,
    pub trigger_kind: WorkflowNodeKind,
    pub schedule_interval_secs: Option<i32>,
    pub graph: WorkflowGraph,
    pub version: i32,
    pub created_by: Option<Uuid>,
    pub updated_by: Option<Uuid>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub archived_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct WorkflowRunRecord {
    pub run_id: Uuid,
    pub workflow_id: Uuid,
    pub workflow_version: i32,
    pub graph_snapshot: WorkflowGraph,
    pub trigger_source: WorkflowTriggerSource,
    pub status: WorkflowRunStatus,
    pub triggered_by: Option<Uuid>,
    pub durable_job_id: Option<Uuid>,
    pub paused_node_id: Option<String>,
    pub summary: String,
    pub error_code: Option<String>,
    pub started_at: Option<DateTime<Utc>>,
    pub finished_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct WorkflowNodeRunRecord {
    pub node_run_id: Uuid,
    pub run_id: Uuid,
    pub node_id: String,
    pub node_kind: WorkflowNodeKind,
    pub status: WorkflowNodeStatus,
    pub output_json: serde_json::Value,
    pub error_code: Option<String>,
    pub started_at: Option<DateTime<Utc>>,
    pub finished_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct WorkflowRunDetail {
    pub run: WorkflowRunRecord,
    pub node_runs: Vec<WorkflowNodeRunRecord>,
}

#[derive(Debug, Clone, Default)]
pub struct WorkflowFilter {
    pub include_archived: bool,
    pub limit: u32,
    pub cursor: Option<PageCursor>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct WorkflowPage {
    pub items: Vec<WorkflowRecord>,
    pub next_cursor: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct WorkflowRunFilter {
    pub workflow_id: Option<Uuid>,
    pub status: Option<WorkflowRunStatus>,
    pub limit: u32,
    pub cursor: Option<PageCursor>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct WorkflowRunPage {
    pub items: Vec<WorkflowRunRecord>,
    pub next_cursor: Option<String>,
}

#[derive(Debug, Clone)]
pub struct UpdateWorkflowRow {
    pub workflow_id: Uuid,
    pub expected_version: i32,
    pub name: String,
    pub description: String,
    pub is_active: bool,
    pub trigger_kind: WorkflowNodeKind,
    pub schedule_interval_secs: Option<i32>,
    pub graph: WorkflowGraph,
    pub updated_by: Uuid,
    pub now: DateTime<Utc>,
}

#[derive(Debug, Clone)]
pub struct UpdateRunState {
    pub run_id: Uuid,
    pub status: WorkflowRunStatus,
    pub paused_node_id: Option<String>,
    pub summary: String,
    pub error_code: Option<String>,
    pub finished_at: Option<DateTime<Utc>>,
    pub now: DateTime<Utc>,
}

pub fn clamp_workflow_limit(limit: u32) -> u32 {
    if limit == 0 {
        DEFAULT_WORKFLOW_LIMIT
    } else {
        limit.min(MAX_WORKFLOW_LIMIT)
    }
}

#[derive(Debug, Clone)]
pub struct WorkflowWriteFence {
    pub job_id: Uuid,
    pub worker_id: String,
    pub expected_attempt: i32,
    pub max_attempts: i32,
    pub expected_continuation_id: Option<Uuid>,
    pub gate_node_id: Option<String>,
}
impl WorkflowWriteFence {
    pub fn from_job(
        job: &crate::jobs::DurableJobRecord,
        worker: &str,
    ) -> Result<Self, TriageError> {
        let invalid = || {
            TriageError::new(
                TriageErrorCode::InvalidArgument,
                "invalid workflow job binding",
            )
        };
        let (expected_continuation_id, gate_node_id) = match job.payload.get("mode") {
            None => (None, None),
            Some(v) if v == "trigger" => (None, None),
            Some(v) if v == "resume" => (
                Some(
                    job.payload["continuation_id"]
                        .as_str()
                        .and_then(|v| Uuid::parse_str(v).ok())
                        .ok_or_else(invalid)?,
                ),
                Some(
                    job.payload["gate_node_id"]
                        .as_str()
                        .filter(|s| !s.is_empty())
                        .ok_or_else(invalid)?
                        .to_owned(),
                ),
            ),
            _ => return Err(invalid()),
        };
        Ok(Self {
            job_id: job.job_id,
            worker_id: worker.into(),
            expected_attempt: job.attempts,
            max_attempts: job.max_attempts,
            expected_continuation_id,
            gate_node_id,
        })
    }
}

pub(super) fn conflict() -> TriageError {
    TriageError::new(
        TriageErrorCode::ReviewConflict,
        "workflow lease, gate or ownership changed",
    )
}

pub struct Approval {
    pub(super) input: ResumeWorkflowRunInput,
    pub(super) node: String,
    pub(super) key: String,
    pub(super) continuation: Option<Uuid>,
    pub(super) job: Option<crate::jobs::EnqueueJobInput>,
    pub(super) event: crate::audit::AuditEvent,
    pub(super) checkpoints: Vec<WorkflowNodeRunRecord>,
    pub(super) target: crate::kanban::KanbanColumn,
    pub(super) replay_only: bool,
}

#[async_trait]
pub trait WorkflowRepository: Send + Sync {
    fn jobs(&self) -> std::sync::Arc<dyn crate::jobs::DurableJobRepository>;
    async fn find_trigger_run(
        &self,
        job_id: Uuid,
    ) -> Result<Option<WorkflowRunRecord>, TriageError>;
    async fn owns_run(&self, run_id: Uuid, fence: &WorkflowWriteFence)
        -> Result<bool, TriageError>;
    async fn commit_approval(
        &self,
        approval: Approval,
        board: &crate::kanban::KanbanService,
        audit: &dyn crate::audit::AuditSink,
    ) -> Result<(), TriageError>;

    async fn create_workflow(&self, record: WorkflowRecord) -> Result<WorkflowRecord, TriageError>;

    async fn find_workflow(&self, workflow_id: Uuid)
        -> Result<Option<WorkflowRecord>, TriageError>;

    async fn list_workflows(&self, filter: WorkflowFilter) -> Result<WorkflowPage, TriageError>;

    async fn list_active_scheduled_workflows(&self) -> Result<Vec<WorkflowRecord>, TriageError>;

    async fn update_workflow(
        &self,
        patch: UpdateWorkflowRow,
    ) -> Result<WorkflowRecord, TriageError>;

    async fn archive_workflow(
        &self,
        workflow_id: Uuid,
        actor_user_id: Uuid,
        now: DateTime<Utc>,
    ) -> Result<Option<WorkflowRecord>, TriageError>;

    async fn create_run(
        &self,
        record: WorkflowRunRecord,
    ) -> Result<WorkflowRunRecord, TriageError> {
        self.create_run_fenced(record, None).await
    }
    async fn create_run_fenced(
        &self,
        record: WorkflowRunRecord,
        fence: Option<&WorkflowWriteFence>,
    ) -> Result<WorkflowRunRecord, TriageError>;

    async fn find_run(&self, run_id: Uuid) -> Result<Option<WorkflowRunRecord>, TriageError>;

    async fn list_runs(&self, filter: WorkflowRunFilter) -> Result<WorkflowRunPage, TriageError>;

    async fn update_run(
        &self,
        patch: UpdateRunState,
        fence: Option<&WorkflowWriteFence>,
    ) -> Result<WorkflowRunRecord, TriageError>;

    /// Atomically locks a `waiting_approval` run (`SELECT ... FOR UPDATE`) and transitions it
    /// to `running` (on Approve) or `rejected` (on Reject), returning `409 REVIEW_CONFLICT`
    /// if already claimed, not waiting for approval, or if `expected_node_id` mismatches.
    async fn claim_waiting_run_for_resume(
        &self,
        run_id: Uuid,
        expected_node_id: Option<&str>,
        decision: WorkflowResumeDecision,
        now: DateTime<Utc>,
    ) -> Result<(WorkflowRunRecord, String), TriageError>;

    async fn upsert_node_run(
        &self,
        record: WorkflowNodeRunRecord,
        fence: Option<&WorkflowWriteFence>,
    ) -> Result<WorkflowNodeRunRecord, TriageError>;

    async fn list_node_runs(&self, run_id: Uuid)
        -> Result<Vec<WorkflowNodeRunRecord>, TriageError>;
}
