//! Admin REST handlers for Unified Operations Kanban Board (`F15`).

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
use crate::kanban::{
    CreateKanbanCardInput, KanbanCardFilter, KanbanCardKind, KanbanCardPage, KanbanCardRecord,
    KanbanColumn, KanbanPriority, MoveCardInput, UpdateCardInput, DEFAULT_KANBAN_LIMIT,
    MAX_KANBAN_LIMIT,
};

#[derive(Debug, Deserialize)]
pub struct ListKanbanQuery {
    pub column_status: Option<String>,
    pub card_kind: Option<String>,
    pub priority: Option<String>,
    pub include_archived: Option<bool>,
    pub limit: Option<String>,
    pub cursor: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreateKanbanCardRequest {
    pub title: String,
    #[serde(default)]
    pub description: String,
    pub column_status: Option<KanbanColumn>,
    #[serde(default)]
    pub position: i32,
    pub priority: Option<KanbanPriority>,
    pub card_kind: Option<KanbanCardKind>,
    pub linked_gap_id: Option<Uuid>,
    pub assignee_user_id: Option<Uuid>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UpdateKanbanCardRequest {
    pub title: Option<String>,
    pub description: Option<String>,
    pub priority: Option<KanbanPriority>,
    pub assignee_user_id: Option<Option<Uuid>>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MoveKanbanCardRequest {
    pub target_column: KanbanColumn,
    pub position: Option<i32>,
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

pub async fn list_cards(
    State(state): State<ApiState>,
    RequireAdmin(_admin): RequireAdmin,
    Query(query): Query<ListKanbanQuery>,
) -> Result<Json<KanbanCardPage>, TriageError> {
    let column_status = match query
        .column_status
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(raw) => Some(KanbanColumn::parse_str(raw)?),
        None => None,
    };
    let card_kind = match query
        .card_kind
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(raw) => Some(KanbanCardKind::parse_str(raw)?),
        None => None,
    };
    let priority = match query
        .priority
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(raw) => Some(KanbanPriority::parse_str(raw)?),
        None => None,
    };
    let limit = match query
        .limit
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(raw) => {
            let parsed = raw.parse::<u32>().map_err(|_| {
                TriageError::new(
                    TriageErrorCode::InvalidArgument,
                    format!("limit must be an integer between 1 and {MAX_KANBAN_LIMIT}"),
                )
            })?;
            if !(1..=MAX_KANBAN_LIMIT).contains(&parsed) {
                return Err(TriageError::new(
                    TriageErrorCode::InvalidArgument,
                    format!("limit must be between 1 and {MAX_KANBAN_LIMIT}"),
                ));
            }
            parsed
        }
        None => DEFAULT_KANBAN_LIMIT,
    };
    let cursor = match query
        .cursor
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(raw) => Some(PageCursor::decode(raw)?),
        None => None,
    };

    let (_wf, kanban) = state.workflow_and_kanban_services();
    let page = kanban
        .list_cards(KanbanCardFilter {
            column_status,
            card_kind,
            priority,
            include_archived: query.include_archived.unwrap_or(false),
            limit,
            cursor,
        })
        .await?;
    Ok(Json(page))
}

pub async fn create_card(
    State(state): State<ApiState>,
    RequireAdmin(admin): RequireAdmin,
    headers: HeaderMap,
    Json(body): Json<CreateKanbanCardRequest>,
) -> Result<(StatusCode, Json<KanbanCardRecord>), TriageError> {
    let card_kind = body.card_kind.unwrap_or(KanbanCardKind::Manual);
    if matches!(
        card_kind,
        KanbanCardKind::Approval | KanbanCardKind::DeadLetter
    ) {
        return Err(TriageError::new(
            TriageErrorCode::InvalidArgument,
            format!(
                "card_kind '{}' is system-reserved and cannot be created manually",
                card_kind.as_str()
            ),
        ));
    }
    let (_wf, kanban) = state.workflow_and_kanban_services();
    let card = kanban
        .create_card(CreateKanbanCardInput {
            title: body.title,
            description: body.description,
            column_status: body.column_status.unwrap_or(KanbanColumn::Backlog),
            position: body.position,
            priority: body.priority.unwrap_or(KanbanPriority::Medium),
            card_kind,
            workflow_id: None,
            workflow_run_id: None,
            workflow_node_id: None,
            linked_gap_id: body.linked_gap_id,
            linked_job_id: None,
            assignee_user_id: body.assignee_user_id,
            actor_user_id: Some(admin.user_id),
            request_id: Some(request_id_from(&headers)),
            now: Utc::now(),
        })
        .await?;
    Ok((StatusCode::CREATED, Json(card)))
}

pub async fn update_card(
    State(state): State<ApiState>,
    RequireAdmin(admin): RequireAdmin,
    headers: HeaderMap,
    Path(raw_id): Path<String>,
    Json(body): Json<UpdateKanbanCardRequest>,
) -> Result<Json<KanbanCardRecord>, TriageError> {
    let card_id = parse_uuid(&raw_id, "card_id")?;
    let (_wf, kanban) = state.workflow_and_kanban_services();
    let card = kanban
        .update_card(UpdateCardInput {
            card_id,
            title: body.title,
            description: body.description,
            priority: body.priority,
            assignee_user_id: body.assignee_user_id,
            actor_user_id: admin.user_id,
            request_id: Some(request_id_from(&headers)),
            now: Utc::now(),
        })
        .await?;
    Ok(Json(card))
}

pub async fn move_card(
    State(state): State<ApiState>,
    RequireAdmin(admin): RequireAdmin,
    headers: HeaderMap,
    Path(raw_id): Path<String>,
    Json(body): Json<MoveKanbanCardRequest>,
) -> Result<Json<KanbanCardRecord>, TriageError> {
    let card_id = parse_uuid(&raw_id, "card_id")?;
    let (_wf, kanban) = state.workflow_and_kanban_services();
    let card = kanban
        .move_card(MoveCardInput {
            card_id,
            target_column: body.target_column,
            position: body.position,
            review_note: body.review_note,
            actor_user_id: admin.user_id,
            request_id: Some(request_id_from(&headers)),
            now: Utc::now(),
        })
        .await?;
    Ok(Json(card))
}

pub async fn archive_card(
    State(state): State<ApiState>,
    RequireAdmin(admin): RequireAdmin,
    headers: HeaderMap,
    Path(raw_id): Path<String>,
) -> Result<Json<KanbanCardRecord>, TriageError> {
    let card_id = parse_uuid(&raw_id, "card_id")?;
    let (_wf, kanban) = state.workflow_and_kanban_services();
    let card = kanban
        .archive_card(
            card_id,
            admin.user_id,
            Some(request_id_from(&headers)),
            Utc::now(),
        )
        .await?;
    Ok(Json(card))
}
