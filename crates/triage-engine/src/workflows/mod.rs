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

#[async_trait]
pub trait WorkflowRepository: Send + Sync {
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

    async fn create_run(&self, record: WorkflowRunRecord)
        -> Result<WorkflowRunRecord, TriageError>;

    async fn find_run(&self, run_id: Uuid) -> Result<Option<WorkflowRunRecord>, TriageError>;

    async fn list_runs(&self, filter: WorkflowRunFilter) -> Result<WorkflowRunPage, TriageError>;

    async fn update_run(&self, patch: UpdateRunState) -> Result<WorkflowRunRecord, TriageError>;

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
    ) -> Result<WorkflowNodeRunRecord, TriageError>;

    async fn list_node_runs(&self, run_id: Uuid)
        -> Result<Vec<WorkflowNodeRunRecord>, TriageError>;
}
