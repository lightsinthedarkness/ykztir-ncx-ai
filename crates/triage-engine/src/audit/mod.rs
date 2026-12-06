//! Audit sink boundary (spec §4.3).
//!
//! Task 2 only needs the append-only port plus an in-memory fake for offline tests; the
//! PostgreSQL hash-chained implementation lands in Task 3 behind the same trait.
//! Events never carry passwords, raw tokens or unscrubbed payloads.

pub mod chain;
pub mod events;
pub mod store_postgres;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use tokio::sync::Mutex;
use uuid::Uuid;

use crate::error::TriageError;

pub const AUDIT_ACTOR_NONE: &str = "anonymous";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum AuditEventKind {
    LoginSuccess,
    LoginFailed,
    LoginLocked,
    Logout,
    RefreshRotated,
    RefreshReuseDetected,
    AuthzDenied,
    DocumentRegistered,
    DocumentArchived,
    AssetServed,
    AdminAssetPreviewed,
    AssetApproved,
    AssetRejected,
    ToolReceipt,
    ContextCompacted,
    ProviderFallback,
    StageTransition,
    SessionClosed,
    SessionCreated,
    HandoverGenerated,
    VerdictIssued,
    InputScrubbed,
    GapStatusUpdated,
    SkillProposalBenchmarked,
    SkillProposalReviewed,
    TemporalEpisodeRecorded,
    AutomationRunTriggered,
    AutomationApprovalReviewed,
    GroundingVerified,
    FeedbackSubmitted,
    DurableJobRequeued,
    WorkflowSaved,
    WorkflowArchived,
    WorkflowRunTriggered,
    WorkflowRunResumed,
    KanbanCardCreated,
    KanbanCardMoved,
    KanbanCardArchived,
}

impl AuditEventKind {
    pub fn as_str(self) -> &'static str {
        match self {
            AuditEventKind::LoginSuccess => "LOGIN_SUCCESS",
            AuditEventKind::LoginFailed => "LOGIN_FAILED",
            AuditEventKind::LoginLocked => "LOGIN_LOCKED",
            AuditEventKind::Logout => "LOGOUT",
            AuditEventKind::RefreshRotated => "REFRESH_ROTATED",
            AuditEventKind::RefreshReuseDetected => "REFRESH_REUSE_DETECTED",
            AuditEventKind::AuthzDenied => "AUTHZ_DENIED",
            AuditEventKind::DocumentRegistered => "DOCUMENT_REGISTERED",
            AuditEventKind::DocumentArchived => "DOCUMENT_ARCHIVED",
            AuditEventKind::AssetServed => "ASSET_SERVED",
            AuditEventKind::AdminAssetPreviewed => "ADMIN_ASSET_PREVIEWED",
            AuditEventKind::AssetApproved => "ASSET_APPROVED",
            AuditEventKind::AssetRejected => "ASSET_REJECTED",
            AuditEventKind::ToolReceipt => "TOOL_RECEIPT",
            AuditEventKind::ContextCompacted => "CONTEXT_COMPACTED",
            AuditEventKind::ProviderFallback => "PROVIDER_FALLBACK",
            AuditEventKind::StageTransition => "STAGE_TRANSITION",
            AuditEventKind::SessionClosed => "SESSION_CLOSED",
            AuditEventKind::SessionCreated => "SESSION_CREATED",
            AuditEventKind::HandoverGenerated => "HANDOVER_GENERATED",
            AuditEventKind::VerdictIssued => "VERDICT_ISSUED",
            AuditEventKind::InputScrubbed => "INPUT_SCRUBBED",
            AuditEventKind::GapStatusUpdated => "GAP_STATUS_UPDATED",
            AuditEventKind::SkillProposalBenchmarked => "SKILL_PROPOSAL_BENCHMARKED",
            AuditEventKind::SkillProposalReviewed => "SKILL_PROPOSAL_REVIEWED",
            AuditEventKind::TemporalEpisodeRecorded => "TEMPORAL_EPISODE_RECORDED",
            AuditEventKind::AutomationRunTriggered => "AUTOMATION_RUN_TRIGGERED",
            AuditEventKind::AutomationApprovalReviewed => "AUTOMATION_APPROVAL_REVIEWED",
            AuditEventKind::GroundingVerified => "GROUNDING_VERIFIED",
            AuditEventKind::FeedbackSubmitted => "FEEDBACK_SUBMITTED",
            AuditEventKind::DurableJobRequeued => "DURABLE_JOB_REQUEUED",
            AuditEventKind::WorkflowSaved => "WORKFLOW_SAVED",
            AuditEventKind::WorkflowArchived => "WORKFLOW_ARCHIVED",
            AuditEventKind::WorkflowRunTriggered => "WORKFLOW_RUN_TRIGGERED",
            AuditEventKind::WorkflowRunResumed => "WORKFLOW_RUN_RESUMED",
            AuditEventKind::KanbanCardCreated => "KANBAN_CARD_CREATED",
            AuditEventKind::KanbanCardMoved => "KANBAN_CARD_MOVED",
            AuditEventKind::KanbanCardArchived => "KANBAN_CARD_ARCHIVED",
        }
    }
}

/// One audit record. `detail` is always built by the engine and must stay credential-free.
#[derive(Debug, Clone, PartialEq)]
pub struct AuditEvent {
    pub kind: AuditEventKind,
    pub actor_user_id: Option<Uuid>,
    pub request_id: Option<String>,
    pub detail: serde_json::Value,
}

impl AuditEvent {
    pub fn new(
        kind: AuditEventKind,
        actor_user_id: Option<Uuid>,
        detail: serde_json::Value,
    ) -> Self {
        Self {
            kind,
            actor_user_id,
            request_id: None,
            detail,
        }
    }

    pub fn with_request_id(mut self, request_id: impl Into<String>) -> Self {
        self.request_id = Some(request_id.into());
        self
    }

    /// Kernel-facing summary that never includes free text from the client.
    pub fn actor_label(&self) -> String {
        match self.actor_user_id {
            Some(id) => id.to_string(),
            None => AUDIT_ACTOR_NONE.to_string(),
        }
    }
}

#[async_trait::async_trait]
pub trait AuditSink: Send + Sync {
    async fn append(&self, event: AuditEvent) -> Result<(), TriageError>;
}

/// Offline fake used by auth/rbac tests and by later higher-level tests.
#[derive(Debug, Default)]
pub struct InMemoryAuditSink {
    events: Mutex<Vec<AuditEvent>>,
}

impl InMemoryAuditSink {
    pub fn new() -> Self {
        Self::default()
    }

    pub async fn events(&self) -> Vec<AuditEvent> {
        self.events.lock().await.clone()
    }

    pub async fn kinds(&self) -> Vec<AuditEventKind> {
        self.events.lock().await.iter().map(|e| e.kind).collect()
    }

    pub async fn count(&self) -> usize {
        self.events.lock().await.len()
    }

    pub async fn contains_kind(&self, kind: AuditEventKind) -> bool {
        self.events.lock().await.iter().any(|e| e.kind == kind)
    }
}

#[async_trait::async_trait]
impl AuditSink for InMemoryAuditSink {
    async fn append(&self, event: AuditEvent) -> Result<(), TriageError> {
        self.events.lock().await.push(event);
        Ok(())
    }
}
