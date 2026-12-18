//! Admin REST handlers for Visual Workflow DAG definitions & runs (`F15`).

use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::Json;
use chrono::Utc;
use serde::Deserialize;
use uuid::Uuid;

use crate::api::handlers::request_id_from;
use crate::api::state::ApiState;
use crate::auth::middleware::RequireAdmin;
use crate::db::PageCursor;
use crate::error::{TriageError, TriageErrorCode};
use crate::kanban::WorkflowResumeDecision;
use crate::workflows::{
    CreateWorkflowInput, ResumeWorkflowRunInput, TriggerWorkflowRunInput, UpdateWorkflowInput,
    WorkflowFilter, WorkflowGraph, WorkflowPage, WorkflowRecord, WorkflowRunDetail,
    WorkflowRunFilter, WorkflowRunPage, WorkflowRunStatus, WorkflowTriggerSource,
    DEFAULT_WORKFLOW_LIMIT, MAX_WORKFLOW_LIMIT,
};

#[derive(Debug, Deserialize)]
pub struct ListWorkflowsQuery {
    pub include_archived: Option<bool>,
    pub limit: Option<String>,
    pub cursor: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct ListWorkflowRunsQuery {
    pub workflow_id: Option<String>,
    pub status: Option<String>,
    pub limit: Option<String>,
    pub cursor: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreateWorkflowRequest {
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub is_active: bool,
    pub graph: WorkflowGraph,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UpdateWorkflowRequest {
    pub expected_version: i32,
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub is_active: bool,
    pub graph: WorkflowGraph,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResumeWorkflowRunRequest {
    pub decision: WorkflowResumeDecision,
    pub expected_node_id: Option<String>,
    pub approval_idempotency_key: Option<String>,
    pub review_note: Option<String>,
}

fn parse_uuid(raw: &str, field: &str) -> Result<Uuid, TriageError> {
    Uuid::parse_str(raw.trim()).map_err(|_| {
        TriageError::new(
            TriageErrorCode::InvalidArgument,
            format!("{field} must be a valid UUID"),
        )
    })
}

fn parse_limit(raw_opt: Option<&str>) -> Result<u32, TriageError> {
    match raw_opt.map(str::trim).filter(|s| !s.is_empty()) {
        Some(raw) => {
            let parsed = raw.parse::<u32>().map_err(|_| {
                TriageError::new(
                    TriageErrorCode::InvalidArgument,
                    format!("limit must be an integer between 1 and {MAX_WORKFLOW_LIMIT}"),
                )
            })?;
            if !(1..=MAX_WORKFLOW_LIMIT).contains(&parsed) {
                return Err(TriageError::new(
                    TriageErrorCode::InvalidArgument,
                    format!("limit must be between 1 and {MAX_WORKFLOW_LIMIT}"),
                ));
            }
            Ok(parsed)
        }
        None => Ok(DEFAULT_WORKFLOW_LIMIT),
    }
}

pub async fn list_workflows(
    State(state): State<ApiState>,
    RequireAdmin(_admin): RequireAdmin,
    Query(query): Query<ListWorkflowsQuery>,
) -> Result<Json<WorkflowPage>, TriageError> {
    let limit = parse_limit(query.limit.as_deref())?;
    let cursor = match query
        .cursor
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(raw) => Some(PageCursor::decode(raw)?),
        None => None,
    };
    let (wf, _) = state.workflow_and_kanban_services();
    let page = wf
        .list_workflows(WorkflowFilter {
            include_archived: query.include_archived.unwrap_or(false),
            limit,
            cursor,
        })
        .await?;
    Ok(Json(page))
}

pub async fn create_workflow(
    State(state): State<ApiState>,
    RequireAdmin(admin): RequireAdmin,
    headers: HeaderMap,
    Json(body): Json<CreateWorkflowRequest>,
) -> Result<(StatusCode, Json<WorkflowRecord>), TriageError> {
    let (wf, _) = state.workflow_and_kanban_services();
    let record = wf
        .create_workflow(CreateWorkflowInput {
            name: body.name,
            description: body.description,
            is_active: body.is_active,
            graph: body.graph,
            actor_user_id: admin.user_id,
            request_id: Some(request_id_from(&headers)),
            now: Utc::now(),
        })
        .await?;
    Ok((StatusCode::CREATED, Json(record)))
}

pub async fn get_workflow(
    State(state): State<ApiState>,
    RequireAdmin(_admin): RequireAdmin,
    Path(raw_id): Path<String>,
) -> Result<Json<WorkflowRecord>, TriageError> {
    let workflow_id = parse_uuid(&raw_id, "workflow_id")?;
    let (wf, _) = state.workflow_and_kanban_services();
    Ok(Json(wf.get_workflow(workflow_id).await?))
}

pub async fn update_workflow(
    State(state): State<ApiState>,
    RequireAdmin(admin): RequireAdmin,
    headers: HeaderMap,
    Path(raw_id): Path<String>,
    Json(body): Json<UpdateWorkflowRequest>,
) -> Result<Json<WorkflowRecord>, TriageError> {
    let workflow_id = parse_uuid(&raw_id, "workflow_id")?;
    let (wf, _) = state.workflow_and_kanban_services();
    let updated = wf
        .update_workflow(UpdateWorkflowInput {
            workflow_id,
            expected_version: body.expected_version,
            name: body.name,
            description: body.description,
            is_active: body.is_active,
            graph: body.graph,
            actor_user_id: admin.user_id,
            request_id: Some(request_id_from(&headers)),
            now: Utc::now(),
        })
        .await?;
    Ok(Json(updated))
}

pub async fn archive_workflow(
    State(state): State<ApiState>,
    RequireAdmin(admin): RequireAdmin,
    headers: HeaderMap,
    Path(raw_id): Path<String>,
) -> Result<Json<WorkflowRecord>, TriageError> {
    let workflow_id = parse_uuid(&raw_id, "workflow_id")?;
    let (wf, _) = state.workflow_and_kanban_services();
    let archived = wf
        .archive_workflow(
            workflow_id,
            admin.user_id,
            Some(request_id_from(&headers)),
            Utc::now(),
        )
        .await?;
    Ok(Json(archived))
}

pub async fn trigger_workflow_run(
    State(state): State<ApiState>,
    RequireAdmin(admin): RequireAdmin,
    headers: HeaderMap,
    Path(raw_id): Path<String>,
) -> Result<(StatusCode, Json<WorkflowRunDetail>), TriageError> {
    let workflow_id = parse_uuid(&raw_id, "workflow_id")?;
    let (wf, _) = state.workflow_and_kanban_services();
    let detail = wf
        .trigger_run(TriggerWorkflowRunInput {
            workflow_id,
            trigger_source: WorkflowTriggerSource::ManualAdmin,
            triggered_by: Some(admin.user_id),
            durable_job_id: None,
            request_id: Some(request_id_from(&headers)),
            now: Utc::now(),
        })
        .await?;
    Ok((StatusCode::CREATED, Json(detail)))
}

pub async fn list_workflow_runs(
    State(state): State<ApiState>,
    RequireAdmin(_admin): RequireAdmin,
    Query(query): Query<ListWorkflowRunsQuery>,
) -> Result<Json<WorkflowRunPage>, TriageError> {
    let workflow_id = match query
        .workflow_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(raw) => Some(parse_uuid(raw, "workflow_id")?),
        None => None,
    };
    let status = match query
        .status
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(raw) => Some(WorkflowRunStatus::parse_str(raw)?),
        None => None,
    };
    let limit = parse_limit(query.limit.as_deref())?;
    let cursor = match query
        .cursor
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(raw) => Some(PageCursor::decode(raw)?),
        None => None,
    };
    let (wf, _) = state.workflow_and_kanban_services();
    let page = wf
        .list_runs(WorkflowRunFilter {
            workflow_id,
            status,
            limit,
            cursor,
        })
        .await?;
    Ok(Json(page))
}

pub async fn get_workflow_run(
    State(state): State<ApiState>,
    RequireAdmin(_admin): RequireAdmin,
    Path(raw_id): Path<String>,
) -> Result<Json<WorkflowRunDetail>, TriageError> {
    let run_id = parse_uuid(&raw_id, "run_id")?;
    let (wf, _) = state.workflow_and_kanban_services();
    Ok(Json(wf.get_run_detail(run_id).await?))
}

pub async fn resume_workflow_run(
    State(state): State<ApiState>,
    RequireAdmin(admin): RequireAdmin,
    headers: HeaderMap,
    Path(raw_id): Path<String>,
    Json(body): Json<ResumeWorkflowRunRequest>,
) -> Result<Json<WorkflowRunDetail>, TriageError> {
    let run_id = parse_uuid(&raw_id, "run_id")?;
    let (wf, _) = state.workflow_and_kanban_services();
    let detail = wf
        .resume_run(ResumeWorkflowRunInput {
            run_id,
            expected_node_id: body.expected_node_id,
            approval_idempotency_key: body.approval_idempotency_key,
            decision: body.decision,
            review_note: body.review_note,
            actor_user_id: admin.user_id,
            request_id: Some(request_id_from(&headers)),
            now: Utc::now(),
        })
        .await?;
    Ok(Json(detail))
}
