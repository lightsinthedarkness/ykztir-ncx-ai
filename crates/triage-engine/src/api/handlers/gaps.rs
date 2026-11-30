//! Admin SOP-gap backlog endpoints (spec §3.1, §8.3).

use axum::extract::{Path, Query, State};
use axum::http::HeaderMap;
use axum::Json;
use chrono::Utc;
use serde_json::json;
use uuid::Uuid;

use crate::api::handlers::request_id_from;
use crate::api::models::{
    GapListQuery, GapListResponse, GapPatchRequest, GapPatchResponse, GapSummaryDto,
};
use crate::api::state::ApiState;
use crate::audit::{AuditEvent, AuditEventKind};
use crate::auth::middleware::RequireAdmin;
use crate::db::repositories::gaps::{GapFilter, GapStatus};
use crate::error::{TriageError, TriageErrorCode};

fn parse_status(raw: &str) -> Result<GapStatus, TriageError> {
    match raw {
        "open" => Ok(GapStatus::Open),
        "triaged" => Ok(GapStatus::Triaged),
        "resolved" => Ok(GapStatus::Resolved),
        "dismissed" => Ok(GapStatus::Dismissed),
        _ => Err(TriageError::new(
            TriageErrorCode::InvalidArgument,
            "gap status must be open, triaged, resolved or dismissed",
        )),
    }
}

pub async fn list_gaps(
    State(state): State<ApiState>,
    RequireAdmin(_principal): RequireAdmin,
    Query(query): Query<GapListQuery>,
) -> Result<Json<GapListResponse>, TriageError> {
    let status = match query.status.as_deref() {
        Some(raw) => Some(parse_status(raw)?),
        None => None,
    };
    let cursor = query.cursor()?;
    let filter = GapFilter {
        status,
        segment: query.segment,
    };
    let page = state.gaps.list(&filter, query.limit, cursor).await?;
    Ok(Json(GapListResponse {
        items: page
            .items
            .into_iter()
            .map(|gap| GapSummaryDto {
                gap_id: gap.gap_id,
                session_id: gap.session_id,
                segment: gap.segment,
                query_text: sop_core::scrub_secrets(&gap.query_text),
                status: gap.status.as_str().to_string(),
                occurrence_count: gap.occurrence_count,
                created_at: gap.created_at,
                updated_at: gap.updated_at,
            })
            .collect(),
        next_cursor: page.next_cursor,
    }))
}

pub async fn update_gap(
    State(state): State<ApiState>,
    RequireAdmin(principal): RequireAdmin,
    Path(gap_id): Path<Uuid>,
    headers: HeaderMap,
    Json(request): Json<GapPatchRequest>,
) -> Result<Json<GapPatchResponse>, TriageError> {
    let status = parse_status(&request.status)?;
    let now = Utc::now();
    let updated = state.gaps.set_status(gap_id, status, now).await?;
    if !updated {
        return Err(TriageError::new(
            TriageErrorCode::GapNotFound,
            "gap does not exist",
        ));
    }
    let request_id = request_id_from(&headers);
    state
        .auth
        .audit
        .append(
            AuditEvent::new(
                AuditEventKind::GapStatusUpdated,
                Some(principal.user_id),
                json!({ "gap_id": gap_id, "status": status.as_str() }),
            )
            .with_request_id(&request_id),
        )
        .await?;
    Ok(Json(GapPatchResponse {
        gap_id,
        status: status.as_str().to_string(),
        updated_at: now,
    }))
}
