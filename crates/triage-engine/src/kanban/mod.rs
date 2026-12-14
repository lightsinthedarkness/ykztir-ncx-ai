//! Unified Operations Kanban Board domain, repository port, and service (`F15`).
//!
//! Keeps human-actionable work items (workflow tasks, approval gates, SOP gaps,
//! dead-letter escalations, manual admin cards) separate from high-volume machine
//! execution logs in `durable_jobs` / `workflow_runs`. Strictly non-DB (ADR-002).

pub mod investigate;
pub mod repo_memory;
pub mod repo_postgres;
pub mod service;

use std::collections::HashSet;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use sop_core::scrub_secrets;
use uuid::Uuid;

use crate::db::PageCursor;
use crate::error::{TriageError, TriageErrorCode};

pub use investigate::{
    investigate_card_with_deps, run_auto_triage_tick, CardInvestigationDeps,
    CardInvestigationOutcome, CardInvestigationRequest,
};
pub use repo_memory::InMemoryKanbanRepository;
pub use repo_postgres::SqlxKanbanRepository;
pub use service::{
    AddChecklistItemInput, AddCommentInput, CreateKanbanCardInput, KanbanService, MoveCardInput,
    UpdateCardInput, UpdateChecklistItemInput,
};

pub const MAX_KANBAN_TITLE_CHARS: usize = 200;
pub const MAX_KANBAN_DESC_CHARS: usize = 4_000;
pub const MAX_KANBAN_REVIEW_NOTE_CHARS: usize = 1_000;
pub const MAX_KANBAN_NODE_ID_CHARS: usize = 64;
pub const MAX_KANBAN_POSITION: i32 = 10_000;
pub const DEFAULT_KANBAN_LIMIT: u32 = 100;
pub const MAX_KANBAN_LIMIT: u32 = 200;
pub const MAX_KANBAN_LABELS: usize = 8;
pub const MAX_KANBAN_LABEL_CHARS: usize = 32;
pub const MAX_KANBAN_COMMENT_CHARS: usize = 2_000;
pub const MAX_KANBAN_CHECKLIST_TEXT_CHARS: usize = 300;
pub const MAX_KANBAN_CHECKLIST_ITEMS: usize = 50;
pub const AUTO_TRIAGE_LABEL: &str = "auto-triage";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum KanbanColumn {
    Backlog,
    InProgress,
    AwaitingApproval,
    BlockedFailed,
    Done,
}

impl KanbanColumn {
    pub fn as_str(self) -> &'static str {
        match self {
            KanbanColumn::Backlog => "backlog",
            KanbanColumn::InProgress => "in_progress",
            KanbanColumn::AwaitingApproval => "awaiting_approval",
            KanbanColumn::BlockedFailed => "blocked_failed",
            KanbanColumn::Done => "done",
        }
    }

    pub fn parse_str(raw: &str) -> Result<Self, TriageError> {
        match raw.trim() {
            "backlog" => Ok(KanbanColumn::Backlog),
            "in_progress" => Ok(KanbanColumn::InProgress),
            "awaiting_approval" => Ok(KanbanColumn::AwaitingApproval),
            "blocked_failed" => Ok(KanbanColumn::BlockedFailed),
            "done" => Ok(KanbanColumn::Done),
            _ => Err(TriageError::new(
                TriageErrorCode::InvalidArgument,
                "column_status must be backlog, in_progress, awaiting_approval, blocked_failed, or done",
            )),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum KanbanPriority {
    Low,
    Medium,
    High,
    Urgent,
}

impl KanbanPriority {
    pub fn as_str(self) -> &'static str {
        match self {
            KanbanPriority::Low => "low",
            KanbanPriority::Medium => "medium",
            KanbanPriority::High => "high",
            KanbanPriority::Urgent => "urgent",
        }
    }

    pub fn parse_str(raw: &str) -> Result<Self, TriageError> {
        match raw.trim() {
            "low" => Ok(KanbanPriority::Low),
            "medium" => Ok(KanbanPriority::Medium),
            "high" => Ok(KanbanPriority::High),
            "urgent" => Ok(KanbanPriority::Urgent),
            _ => Err(TriageError::new(
                TriageErrorCode::InvalidArgument,
                "priority must be low, medium, high, or urgent",
            )),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum KanbanCardKind {
    WorkflowTask,
    SopGap,
    Approval,
    DeadLetter,
    Manual,
}

impl KanbanCardKind {
    pub fn as_str(self) -> &'static str {
        match self {
            KanbanCardKind::WorkflowTask => "workflow_task",
            KanbanCardKind::SopGap => "sop_gap",
            KanbanCardKind::Approval => "approval",
            KanbanCardKind::DeadLetter => "dead_letter",
            KanbanCardKind::Manual => "manual",
        }
    }

    pub fn parse_str(raw: &str) -> Result<Self, TriageError> {
        match raw.trim() {
            "workflow_task" => Ok(KanbanCardKind::WorkflowTask),
            "sop_gap" => Ok(KanbanCardKind::SopGap),
            "approval" => Ok(KanbanCardKind::Approval),
            "dead_letter" => Ok(KanbanCardKind::DeadLetter),
            "manual" => Ok(KanbanCardKind::Manual),
            _ => Err(TriageError::new(
                TriageErrorCode::InvalidArgument,
                "card_kind must be workflow_task, sop_gap, approval, dead_letter, or manual",
            )),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum KanbanCommentAuthorKind {
    Human,
    Ai,
    System,
}

impl KanbanCommentAuthorKind {
    pub fn as_str(self) -> &'static str {
        match self {
            KanbanCommentAuthorKind::Human => "human",
            KanbanCommentAuthorKind::Ai => "ai",
            KanbanCommentAuthorKind::System => "system",
        }
    }

    pub fn parse_str(raw: &str) -> Result<Self, TriageError> {
        match raw.trim() {
            "human" => Ok(KanbanCommentAuthorKind::Human),
            "ai" => Ok(KanbanCommentAuthorKind::Ai),
            "system" => Ok(KanbanCommentAuthorKind::System),
            _ => Err(TriageError::new(
                TriageErrorCode::InvalidArgument,
                "author_kind must be human, ai, or system",
            )),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum WorkflowResumeDecision {
    Approve,
    Reject,
}

impl WorkflowResumeDecision {
    pub fn as_str(self) -> &'static str {
        match self {
            WorkflowResumeDecision::Approve => "approve",
            WorkflowResumeDecision::Reject => "reject",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct KanbanCardRecord {
    pub card_id: Uuid,
    pub title: String,
    pub description: String,
    pub column_status: KanbanColumn,
    pub position: i32,
    pub priority: KanbanPriority,
    pub card_kind: KanbanCardKind,
    pub workflow_id: Option<Uuid>,
    pub workflow_run_id: Option<Uuid>,
    pub workflow_node_id: Option<String>,
    pub linked_gap_id: Option<Uuid>,
    pub linked_job_id: Option<Uuid>,
    pub assignee_user_id: Option<Uuid>,
    pub created_by: Option<Uuid>,
    pub review_note: Option<String>,
    #[serde(default)]
    pub labels: Vec<String>,
    #[serde(default)]
    pub due_at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub chat_session_id: Option<Uuid>,
    pub archived_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone)]
pub struct NewKanbanCard {
    pub card_id: Uuid,
    pub title: String,
    pub description: String,
    pub column_status: KanbanColumn,
    pub position: i32,
    pub priority: KanbanPriority,
    pub card_kind: KanbanCardKind,
    pub workflow_id: Option<Uuid>,
    pub workflow_run_id: Option<Uuid>,
    pub workflow_node_id: Option<String>,
    pub linked_gap_id: Option<Uuid>,
    pub linked_job_id: Option<Uuid>,
    pub assignee_user_id: Option<Uuid>,
    pub created_by: Option<Uuid>,
    pub now: DateTime<Utc>,
}

#[derive(Debug, Clone, Default)]
pub struct KanbanCardFilter {
    pub column_status: Option<KanbanColumn>,
    pub card_kind: Option<KanbanCardKind>,
    pub priority: Option<KanbanPriority>,
    pub include_archived: bool,
    pub limit: u32,
    pub cursor: Option<PageCursor>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct KanbanCardPage {
    pub items: Vec<KanbanCardRecord>,
    pub next_cursor: Option<String>,
}

#[derive(Debug, Clone)]
pub struct KanbanCardPatch {
    pub title: Option<String>,
    pub description: Option<String>,
    pub priority: Option<KanbanPriority>,
    pub assignee_user_id: Option<Option<Uuid>>,
    pub now: DateTime<Utc>,
}

#[derive(Debug, Clone)]
pub struct KanbanCardExtendedPatch {
    pub title: Option<String>,
    pub description: Option<String>,
    pub priority: Option<KanbanPriority>,
    pub assignee_user_id: Option<Option<Uuid>>,
    pub labels: Option<Vec<String>>,
    pub due_at: Option<Option<DateTime<Utc>>>,
    pub chat_session_id: Option<Option<Uuid>>,
    pub now: DateTime<Utc>,
}

impl From<KanbanCardPatch> for KanbanCardExtendedPatch {
    fn from(patch: KanbanCardPatch) -> Self {
        Self {
            title: patch.title,
            description: patch.description,
            priority: patch.priority,
            assignee_user_id: patch.assignee_user_id,
            labels: None,
            due_at: None,
            chat_session_id: None,
            now: patch.now,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct KanbanCommentRecord {
    pub comment_id: Uuid,
    pub card_id: Uuid,
    pub author_user_id: Option<Uuid>,
    pub author_kind: KanbanCommentAuthorKind,
    pub body: String,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone)]
pub struct NewKanbanComment {
    pub comment_id: Uuid,
    pub card_id: Uuid,
    pub author_user_id: Option<Uuid>,
    pub author_kind: KanbanCommentAuthorKind,
    pub body: String,
    pub now: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct KanbanCommentListResponse {
    pub items: Vec<KanbanCommentRecord>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct KanbanChecklistItemRecord {
    pub item_id: Uuid,
    pub card_id: Uuid,
    pub text: String,
    pub done: bool,
    pub position: i32,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone)]
pub struct NewKanbanChecklistItem {
    pub item_id: Uuid,
    pub card_id: Uuid,
    pub text: String,
    pub position: Option<i32>,
    pub now: DateTime<Utc>,
}

#[derive(Debug, Clone)]
pub struct KanbanChecklistItemPatch {
    pub text: Option<String>,
    pub done: Option<bool>,
    pub position: Option<i32>,
    pub now: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct KanbanChecklistListResponse {
    pub items: Vec<KanbanChecklistItemRecord>,
}

pub fn scrub_and_bound_text(raw: &str, max_chars: usize) -> String {
    let scrubbed = scrub_secrets(raw);
    scrubbed.trim().chars().take(max_chars).collect()
}

pub fn is_valid_kanban_label(label: &str) -> bool {
    let bytes = label.as_bytes();
    if bytes.is_empty() || bytes.len() > MAX_KANBAN_LABEL_CHARS {
        return false;
    }
    let first = bytes[0];
    if !(first.is_ascii_lowercase() || first.is_ascii_digit()) {
        return false;
    }
    bytes[1..]
        .iter()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'-')
}

pub fn validate_labels(labels: &[String]) -> Result<Vec<String>, TriageError> {
    if labels.len() > MAX_KANBAN_LABELS {
        return Err(TriageError::new(
            TriageErrorCode::InvalidArgument,
            format!("labels must contain at most {MAX_KANBAN_LABELS} entries"),
        ));
    }
    let mut seen = HashSet::with_capacity(labels.len());
    let mut out = Vec::with_capacity(labels.len());
    for raw in labels {
        if !is_valid_kanban_label(raw) {
            return Err(TriageError::new(
                TriageErrorCode::InvalidArgument,
                "each label must match ^[a-z0-9][a-z0-9-]{0,31}$",
            ));
        }
        if seen.insert(raw.as_str()) {
            out.push(raw.clone());
        }
    }
    Ok(out)
}

pub fn scrub_and_validate_comment_body(raw: &str) -> Result<String, TriageError> {
    let scrubbed = scrub_secrets(raw);
    let trimmed = scrubbed.trim();
    if trimmed.is_empty() {
        return Err(TriageError::new(
            TriageErrorCode::InvalidArgument,
            "comment body must not be empty",
        ));
    }
    if trimmed.chars().count() > MAX_KANBAN_COMMENT_CHARS {
        return Err(TriageError::new(
            TriageErrorCode::InvalidArgument,
            format!("comment body must be at most {MAX_KANBAN_COMMENT_CHARS} characters"),
        ));
    }
    Ok(trimmed.to_string())
}

pub fn scrub_and_validate_checklist_text(raw: &str) -> Result<String, TriageError> {
    let scrubbed = scrub_secrets(raw);
    let trimmed = scrubbed.trim();
    if trimmed.is_empty() {
        return Err(TriageError::new(
            TriageErrorCode::InvalidArgument,
            "checklist item text must not be empty",
        ));
    }
    if trimmed.chars().count() > MAX_KANBAN_CHECKLIST_TEXT_CHARS {
        return Err(TriageError::new(
            TriageErrorCode::InvalidArgument,
            format!(
                "checklist item text must be at most {MAX_KANBAN_CHECKLIST_TEXT_CHARS} characters"
            ),
        ));
    }
    Ok(trimmed.to_string())
}

pub fn validate_position(pos: i32) -> Result<i32, TriageError> {
    if !(0..=MAX_KANBAN_POSITION).contains(&pos) {
        return Err(TriageError::new(
            TriageErrorCode::InvalidArgument,
            format!("position must be within 0..={MAX_KANBAN_POSITION}"),
        ));
    }
    Ok(pos)
}

pub fn clamp_limit(limit: u32) -> u32 {
    if limit == 0 {
        DEFAULT_KANBAN_LIMIT
    } else {
        limit.min(MAX_KANBAN_LIMIT)
    }
}

#[async_trait]
pub trait KanbanRepository: Send + Sync {
    async fn create_or_get_idempotent(
        &self,
        card: NewKanbanCard,
    ) -> Result<(KanbanCardRecord, bool), TriageError>;

    async fn find_by_id(&self, card_id: Uuid) -> Result<Option<KanbanCardRecord>, TriageError>;

    async fn find_by_workflow_node(
        &self,
        workflow_run_id: Uuid,
        workflow_node_id: &str,
    ) -> Result<Option<KanbanCardRecord>, TriageError>;

    async fn list(&self, filter: KanbanCardFilter) -> Result<KanbanCardPage, TriageError>;

    async fn update_fields(
        &self,
        card_id: Uuid,
        patch: KanbanCardPatch,
    ) -> Result<Option<KanbanCardRecord>, TriageError>;

    async fn update_fields_extended(
        &self,
        card_id: Uuid,
        patch: KanbanCardExtendedPatch,
    ) -> Result<Option<KanbanCardRecord>, TriageError>;

    async fn move_column(
        &self,
        card_id: Uuid,
        target_column: KanbanColumn,
        position: Option<i32>,
        review_note: Option<String>,
        now: DateTime<Utc>,
    ) -> Result<Option<KanbanCardRecord>, TriageError>;

    async fn archive(
        &self,
        card_id: Uuid,
        now: DateTime<Utc>,
    ) -> Result<Option<KanbanCardRecord>, TriageError>;

    async fn list_comments(&self, card_id: Uuid) -> Result<Vec<KanbanCommentRecord>, TriageError>;

    async fn add_comment(
        &self,
        comment: NewKanbanComment,
    ) -> Result<KanbanCommentRecord, TriageError>;

    async fn list_checklist_items(
        &self,
        card_id: Uuid,
    ) -> Result<Vec<KanbanChecklistItemRecord>, TriageError>;

    async fn add_checklist_item(
        &self,
        item: NewKanbanChecklistItem,
    ) -> Result<KanbanChecklistItemRecord, TriageError>;

    async fn update_checklist_item(
        &self,
        card_id: Uuid,
        item_id: Uuid,
        patch: KanbanChecklistItemPatch,
    ) -> Result<Option<KanbanChecklistItemRecord>, TriageError>;

    async fn delete_checklist_item(
        &self,
        card_id: Uuid,
        item_id: Uuid,
    ) -> Result<bool, TriageError>;

    async fn claim_backlog_card_by_label(
        &self,
        label: &str,
        review_note: &str,
        now: DateTime<Utc>,
    ) -> Result<Option<KanbanCardRecord>, TriageError>;
}

/// Request payload passed from `KanbanService` to `WorkflowResumer`.
#[derive(Debug, Clone)]
pub struct KanbanResumeRequest {
    pub run_id: Uuid,
    pub expected_node_id: Option<String>,
    pub decision: WorkflowResumeDecision,
    pub actor_user_id: Uuid,
    pub review_note: Option<String>,
    pub request_id: Option<String>,
    pub now: DateTime<Utc>,
}

/// Breaks circular dependency between `KanbanService` and `WorkflowService` while enforcing
/// strict global lock order (`workflow_runs` FIRST, `kanban_cards` SECOND).
#[async_trait]
pub trait WorkflowResumer: Send + Sync {
    async fn resume_from_kanban(&self, req: KanbanResumeRequest) -> Result<(), TriageError>;
}
