//! Phase 3 Admin REST endpoints for Self-Hosted Non-DB Automation & Human Approvals Queue.
//!
//! All routes require `RequireAdmin` (`user_kantor` -> `403 FORBIDDEN` + `AUTHZ_DENIED`),
//! and all query DTO fields are `Option<String>` validated manually to return structured
//! JSON `400 INVALID_ARGUMENT`.

use axum::extract::{Path as UrlPath, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::Json;
use chrono::Utc;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::api::handlers::request_id_from;
use crate::api::state::ApiState;
use crate::auth::middleware::RequireAdmin;
use crate::automation::{
    ApprovalDecision, ApprovalStatus, AutomationApprovalFilter, AutomationApprovalRecord,
    AutomationRunFilter, AutomationRunRecord, AutomationWorkflowKind, TriggerSource,
    TriggerWorkflowInput,
};
use crate::db::PageCursor;
use crate::error::{TriageError, TriageErrorCode};

fn bad_arg(message: impl Into<String>) -> TriageError {
    TriageError::new(TriageErrorCode::InvalidArgument, message)
}

fn parse_limit(raw: Option<&str>, default: i64) -> Result<i64, TriageError> {
    match raw.map(str::trim).filter(|s| !s.is_empty()) {
        None => Ok(default),
        Some(s) => {
            let n = s
                .parse::<i64>()
                .map_err(|_| bad_arg("limit must be an integer within 1..=100"))?;
            if !(1..=100).contains(&n) {
                return Err(bad_arg("limit must be within 1..=100"));
            }
            Ok(n)
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TriggerRunRequest {
    pub workflow_kind: String,
    #[serde(default)]
    pub stale_days: Option<u32>,
}

#[derive(Debug, Serialize)]
pub struct TriggerRunResponse {
    pub run: AutomationRunRecord,
    pub approval: Option<AutomationApprovalRecord>,
}

pub async fn trigger_run(
    State(state): State<ApiState>,
    RequireAdmin(principal): RequireAdmin,
    headers: HeaderMap,
    Json(body): Json<TriggerRunRequest>,
) -> Result<(StatusCode, Json<TriggerRunResponse>), TriageError> {
    let workflow_kind = AutomationWorkflowKind::parse_str(body.workflow_kind.trim())?;
    let outcome = state
        .automation_service()
        .run_workflow(TriggerWorkflowInput {
            workflow_kind,
            trigger_source: TriggerSource::ManualAdmin,
            triggered_by: Some(principal.user_id),
            stale_days: body.stale_days,
            request_id: Some(request_id_from(&headers)),
            now: Utc::now(),
        })
        .await?;
    Ok((
        StatusCode::CREATED,
        Json(TriggerRunResponse {
            run: outcome.run,
            approval: outcome.approval,
        }),
    ))
}

#[derive(Debug, Deserialize, Default)]
pub struct ListRunsParams {
    pub workflow_kind: Option<String>,
    pub limit: Option<String>,
    pub cursor: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct AutomationRunListResponse {
    pub items: Vec<AutomationRunRecord>,
    pub next_cursor: Option<String>,
}

pub async fn list_runs(
    State(state): State<ApiState>,
    RequireAdmin(_principal): RequireAdmin,
    Query(params): Query<ListRunsParams>,
) -> Result<Json<AutomationRunListResponse>, TriageError> {
    let workflow_kind = match params
        .workflow_kind
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(raw) => Some(AutomationWorkflowKind::parse_str(raw)?),
        None => None,
    };
    let limit = parse_limit(params.limit.as_deref(), 20)?;
    let cursor = match params
        .cursor
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(raw) => Some(PageCursor::decode(raw)?),
        None => None,
    };
    let page = state
        .automation_service()
        .list_runs(AutomationRunFilter {
            workflow_kind,
            limit,
            cursor,
        })
        .await?;
    Ok(Json(AutomationRunListResponse {
        items: page.items,
        next_cursor: page.next_cursor,
    }))
}

#[derive(Debug, Deserialize, Default)]
pub struct ListApprovalsParams {
    pub status: Option<String>,
    pub workflow_kind: Option<String>,
    pub limit: Option<String>,
    pub cursor: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct AutomationApprovalListResponse {
    pub items: Vec<AutomationApprovalRecord>,
    pub next_cursor: Option<String>,
}

pub async fn list_approvals(
    State(state): State<ApiState>,
    RequireAdmin(_principal): RequireAdmin,
    Query(params): Query<ListApprovalsParams>,
) -> Result<Json<AutomationApprovalListResponse>, TriageError> {
    let status = match params
        .status
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(raw) => Some(ApprovalStatus::parse_str(raw)?),
        None => None,
    };
    let workflow_kind = match params
        .workflow_kind
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(raw) => Some(AutomationWorkflowKind::parse_str(raw)?),
        None => None,
    };
    let limit = parse_limit(params.limit.as_deref(), 20)?;
    let cursor = match params
        .cursor
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(raw) => Some(PageCursor::decode(raw)?),
        None => None,
    };
    let page = state
        .automation_service()
        .list_approvals(AutomationApprovalFilter {
            status,
            workflow_kind,
            limit,
            cursor,
        })
        .await?;
    Ok(Json(AutomationApprovalListResponse {
        items: page.items,
        next_cursor: page.next_cursor,
    }))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReviewApprovalRequest {
    pub decision: String,
    #[serde(default)]
    pub review_note: Option<String>,
}

pub async fn review_approval(
    State(state): State<ApiState>,
    RequireAdmin(principal): RequireAdmin,
    headers: HeaderMap,
    UrlPath(approval_id_raw): UrlPath<String>,
    Json(body): Json<ReviewApprovalRequest>,
) -> Result<Json<AutomationApprovalRecord>, TriageError> {
    let approval_id = Uuid::parse_str(approval_id_raw.trim())
        .map_err(|_| bad_arg("approval_id must be a valid UUID"))?;
    let decision = ApprovalDecision::parse_str(body.decision.trim())?;
    let updated = state
        .automation_service()
        .review_approval(
            approval_id,
            decision,
            principal.user_id,
            body.review_note,
            Some(request_id_from(&headers)),
            Utc::now(),
        )
        .await?;
    Ok(Json(updated))
}
