//! Error taxonomy and HTTP mapping for the triage engine (spec §11).
//!
//! Every variant maps to exactly one HTTP status through [`TriageErrorCode::http_status`];
//! `error_mapping_test` walks the whole list so a new code cannot be added without a mapping.

use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::fmt;
use thiserror::Error;

use crate::models::ErrorEnvelope;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum TriageErrorCode {
    InvalidArgument,
    InvalidCredentials,
    Unauthorized,
    InvalidRefreshToken,
    RefreshReuseDetected,
    Forbidden,
    SessionNotFound,
    DocumentNotFound,
    AssetNotFound,
    GapNotFound,
    StageConflict,
    StaleVersionRejected,
    SchemaMismatch,
    ReviewConflict,
    SlotIncomplete,
    StageStalled,
    LoopBudgetExhausted,
    NoProgress,
    SessionTokenBudgetExhausted,
    AccountLocked,
    SessionLimit,
    RateLimited,
    PayloadTooLarge,
    AssetStorageUnsupported,
    DependencyUnavailable,
    ModelUnavailable,
    ProviderFallbackExhausted,
    TurnTimeout,
    AuditChainBroken,
    ToolNotAllowed,
    ToolValidationFailed,
    ConfigInvalid,
    SoulIntegrityMismatch,
    ProposalNotFound,
    ProposalReviewConflict,
    ProposalBenchmarkRequired,
    ProposalTargetForbidden,
    ApprovalNotFound,
    JobNotFound,
    WorkflowNotFound,
    WorkflowRunNotFound,
    KanbanCardNotFound,
    Internal,
}

impl TriageErrorCode {
    /// Every code, in declaration order, for exhaustive mapping tests.
    pub const ALL: [TriageErrorCode; 43] = [
        TriageErrorCode::InvalidArgument,
        TriageErrorCode::InvalidCredentials,
        TriageErrorCode::Unauthorized,
        TriageErrorCode::InvalidRefreshToken,
        TriageErrorCode::RefreshReuseDetected,
        TriageErrorCode::Forbidden,
        TriageErrorCode::SessionNotFound,
        TriageErrorCode::DocumentNotFound,
        TriageErrorCode::AssetNotFound,
        TriageErrorCode::GapNotFound,
        TriageErrorCode::StageConflict,
        TriageErrorCode::StaleVersionRejected,
        TriageErrorCode::SchemaMismatch,
        TriageErrorCode::ReviewConflict,
        TriageErrorCode::SlotIncomplete,
        TriageErrorCode::StageStalled,
        TriageErrorCode::LoopBudgetExhausted,
        TriageErrorCode::NoProgress,
        TriageErrorCode::SessionTokenBudgetExhausted,
        TriageErrorCode::AccountLocked,
        TriageErrorCode::SessionLimit,
        TriageErrorCode::RateLimited,
        TriageErrorCode::PayloadTooLarge,
        TriageErrorCode::AssetStorageUnsupported,
        TriageErrorCode::DependencyUnavailable,
        TriageErrorCode::ModelUnavailable,
        TriageErrorCode::ProviderFallbackExhausted,
        TriageErrorCode::TurnTimeout,
        TriageErrorCode::AuditChainBroken,
        TriageErrorCode::ToolNotAllowed,
        TriageErrorCode::ToolValidationFailed,
        TriageErrorCode::ConfigInvalid,
        TriageErrorCode::SoulIntegrityMismatch,
        TriageErrorCode::ProposalNotFound,
        TriageErrorCode::ProposalReviewConflict,
        TriageErrorCode::ProposalBenchmarkRequired,
        TriageErrorCode::ProposalTargetForbidden,
        TriageErrorCode::ApprovalNotFound,
        TriageErrorCode::JobNotFound,
        TriageErrorCode::WorkflowNotFound,
        TriageErrorCode::WorkflowRunNotFound,
        TriageErrorCode::KanbanCardNotFound,
        TriageErrorCode::Internal,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            TriageErrorCode::InvalidArgument => "INVALID_ARGUMENT",
            TriageErrorCode::InvalidCredentials => "INVALID_CREDENTIALS",
            TriageErrorCode::Unauthorized => "UNAUTHORIZED",
            TriageErrorCode::InvalidRefreshToken => "INVALID_REFRESH_TOKEN",
            TriageErrorCode::RefreshReuseDetected => "REFRESH_REUSE_DETECTED",
            TriageErrorCode::Forbidden => "FORBIDDEN",
            TriageErrorCode::SessionNotFound => "SESSION_NOT_FOUND",
            TriageErrorCode::DocumentNotFound => "DOCUMENT_NOT_FOUND",
            TriageErrorCode::AssetNotFound => "ASSET_NOT_FOUND",
            TriageErrorCode::GapNotFound => "GAP_NOT_FOUND",
            TriageErrorCode::StageConflict => "STAGE_CONFLICT",
            TriageErrorCode::StaleVersionRejected => "STALE_VERSION_REJECTED",
            TriageErrorCode::SchemaMismatch => "SCHEMA_MISMATCH",
            TriageErrorCode::ReviewConflict => "REVIEW_CONFLICT",
            TriageErrorCode::SlotIncomplete => "SLOT_INCOMPLETE",
            TriageErrorCode::StageStalled => "STAGE_STALLED",
            TriageErrorCode::LoopBudgetExhausted => "LOOP_BUDGET_EXHAUSTED",
            TriageErrorCode::NoProgress => "NO_PROGRESS",
            TriageErrorCode::SessionTokenBudgetExhausted => "SESSION_TOKEN_BUDGET_EXHAUSTED",
            TriageErrorCode::AccountLocked => "ACCOUNT_LOCKED",
            TriageErrorCode::SessionLimit => "SESSION_LIMIT",
            TriageErrorCode::RateLimited => "RATE_LIMITED",
            TriageErrorCode::PayloadTooLarge => "PAYLOAD_TOO_LARGE",
            TriageErrorCode::AssetStorageUnsupported => "ASSET_STORAGE_UNSUPPORTED",
            TriageErrorCode::DependencyUnavailable => "DEPENDENCY_UNAVAILABLE",
            TriageErrorCode::ModelUnavailable => "MODEL_UNAVAILABLE",
            TriageErrorCode::ProviderFallbackExhausted => "PROVIDER_FALLBACK_EXHAUSTED",
            TriageErrorCode::TurnTimeout => "TURN_TIMEOUT",
            TriageErrorCode::AuditChainBroken => "AUDIT_CHAIN_BROKEN",
            TriageErrorCode::ToolNotAllowed => "TOOL_NOT_ALLOWED",
            TriageErrorCode::ToolValidationFailed => "TOOL_VALIDATION_FAILED",
            TriageErrorCode::ConfigInvalid => "CONFIG_INVALID",
            TriageErrorCode::SoulIntegrityMismatch => "SOUL_INTEGRITY_MISMATCH",
            TriageErrorCode::ProposalNotFound => "PROPOSAL_NOT_FOUND",
            TriageErrorCode::ProposalReviewConflict => "PROPOSAL_REVIEW_CONFLICT",
            TriageErrorCode::ProposalBenchmarkRequired => "PROPOSAL_BENCHMARK_REQUIRED",
            TriageErrorCode::ProposalTargetForbidden => "PROPOSAL_TARGET_FORBIDDEN",
            TriageErrorCode::ApprovalNotFound => "APPROVAL_NOT_FOUND",
            TriageErrorCode::JobNotFound => "JOB_NOT_FOUND",
            TriageErrorCode::WorkflowNotFound => "WORKFLOW_NOT_FOUND",
            TriageErrorCode::WorkflowRunNotFound => "WORKFLOW_RUN_NOT_FOUND",
            TriageErrorCode::KanbanCardNotFound => "KANBAN_CARD_NOT_FOUND",
            TriageErrorCode::Internal => "INTERNAL",
        }
    }

    /// HTTP status per spec §11 (single source of truth).
    pub fn http_status(self) -> StatusCode {
        match self {
            TriageErrorCode::InvalidArgument | TriageErrorCode::ProposalTargetForbidden => {
                StatusCode::BAD_REQUEST
            }
            TriageErrorCode::InvalidCredentials
            | TriageErrorCode::Unauthorized
            | TriageErrorCode::InvalidRefreshToken
            | TriageErrorCode::RefreshReuseDetected => StatusCode::UNAUTHORIZED,
            TriageErrorCode::Forbidden => StatusCode::FORBIDDEN,
            TriageErrorCode::SessionNotFound
            | TriageErrorCode::DocumentNotFound
            | TriageErrorCode::AssetNotFound
            | TriageErrorCode::GapNotFound
            | TriageErrorCode::ProposalNotFound
            | TriageErrorCode::ApprovalNotFound
            | TriageErrorCode::JobNotFound
            | TriageErrorCode::WorkflowNotFound
            | TriageErrorCode::WorkflowRunNotFound
            | TriageErrorCode::KanbanCardNotFound
            | TriageErrorCode::AssetStorageUnsupported => StatusCode::NOT_FOUND,
            TriageErrorCode::StageConflict
            | TriageErrorCode::StaleVersionRejected
            | TriageErrorCode::SchemaMismatch
            | TriageErrorCode::ReviewConflict
            | TriageErrorCode::ProposalReviewConflict
            | TriageErrorCode::ProposalBenchmarkRequired => StatusCode::CONFLICT,
            TriageErrorCode::PayloadTooLarge => StatusCode::PAYLOAD_TOO_LARGE,
            TriageErrorCode::SlotIncomplete
            | TriageErrorCode::StageStalled
            | TriageErrorCode::LoopBudgetExhausted
            | TriageErrorCode::NoProgress
            | TriageErrorCode::SessionTokenBudgetExhausted => StatusCode::UNPROCESSABLE_ENTITY,
            TriageErrorCode::AccountLocked => StatusCode::LOCKED,
            TriageErrorCode::SessionLimit | TriageErrorCode::RateLimited => {
                StatusCode::TOO_MANY_REQUESTS
            }
            TriageErrorCode::ToolNotAllowed | TriageErrorCode::ToolValidationFailed => {
                StatusCode::BAD_GATEWAY
            }
            TriageErrorCode::DependencyUnavailable
            | TriageErrorCode::ModelUnavailable
            | TriageErrorCode::ProviderFallbackExhausted => StatusCode::SERVICE_UNAVAILABLE,
            TriageErrorCode::TurnTimeout => StatusCode::GATEWAY_TIMEOUT,
            TriageErrorCode::AuditChainBroken
            | TriageErrorCode::ConfigInvalid
            | TriageErrorCode::SoulIntegrityMismatch
            | TriageErrorCode::Internal => StatusCode::INTERNAL_SERVER_ERROR,
        }
    }
}

impl fmt::Display for TriageErrorCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Transport-agnostic engine error. `message` and `details` are always already scrubbed.
#[derive(Debug, Clone, Error)]
#[error("{code}: {message}")]
pub struct TriageError {
    pub code: TriageErrorCode,
    pub message: String,
    pub details: Option<serde_json::Value>,
    pub request_id: Option<String>,
}

impl TriageError {
    pub fn new(code: TriageErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            details: None,
            request_id: None,
        }
    }

    pub fn with_details(mut self, details: serde_json::Value) -> Self {
        self.details = Some(details);
        self
    }

    pub fn with_request_id(mut self, request_id: impl Into<String>) -> Self {
        self.request_id = Some(request_id.into());
        self
    }

    pub fn status(&self) -> StatusCode {
        self.code.http_status()
    }
}

impl IntoResponse for TriageError {
    fn into_response(self) -> Response {
        let status = self.code.http_status();
        (status, Json(ErrorEnvelope::from(&self))).into_response()
    }
}
