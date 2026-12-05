//! Admin REST handlers for the durable PostgreSQL job queue (`F11` / SPEC-u3 §3.3).

use axum::extract::{Path, Query, State};
use axum::http::HeaderMap;
use axum::Json;
use chrono::Utc;
use serde::Deserialize;
use uuid::Uuid;

use crate::api::handlers::request_id_from;
use crate::api::state::ApiState;
use crate::audit::{AuditEvent, AuditEventKind};
use crate::auth::middleware::RequireAdmin;
use crate::db::PageCursor;
use crate::error::{TriageError, TriageErrorCode};
use crate::jobs::{
    DurableJobFilter, DurableJobKind, DurableJobPage, DurableJobRecord, DurableJobStatus,
};

#[derive(Debug, Deserialize)]
pub struct AdminJobsQuery {
    pub status: Option<String>,
    pub job_kind: Option<String>,
    pub limit: Option<String>,
    pub cursor: Option<String>,
}

/// `GET /api/v1/admin/jobs` — paginated admin list of durable background jobs.
pub async fn list_admin_jobs(
    State(state): State<ApiState>,
    RequireAdmin(_admin): RequireAdmin,
    Query(query): Query<AdminJobsQuery>,
) -> Result<Json<DurableJobPage>, TriageError> {
    let status = match query
        .status
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(raw) => Some(DurableJobStatus::parse_str(raw)?),
        None => None,
    };
    let job_kind = match query
        .job_kind
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(raw) => Some(DurableJobKind::parse_str(raw)?),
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
                    "limit must be an integer between 1 and 100",
                )
            })?;
            if !(1..=100).contains(&parsed) {
                return Err(TriageError::new(
                    TriageErrorCode::InvalidArgument,
                    "limit must be between 1 and 100",
                ));
            }
            parsed
        }
        None => 20,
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

    let page = state
        .jobs
        .list_admin(DurableJobFilter {
            status,
            job_kind,
            limit,
            cursor,
        })
        .await?;
    Ok(Json(page))
}

/// `POST /api/v1/admin/jobs/{job_id}/requeue` — atomically reset a dead-lettered job back to `queued`.
pub async fn requeue_dead_letter_job(
    State(state): State<ApiState>,
    RequireAdmin(admin): RequireAdmin,
    headers: HeaderMap,
    Path(raw_job_id): Path<String>,
) -> Result<Json<DurableJobRecord>, TriageError> {
    let job_id = Uuid::parse_str(raw_job_id.trim()).map_err(|_| {
        TriageError::new(
            TriageErrorCode::InvalidArgument,
            "job_id must be a valid UUID",
        )
    })?;
    let requeued = state.jobs.requeue_dead_letter(job_id, Utc::now()).await?;
    let request_id = request_id_from(&headers);
    state
        .auth
        .audit
        .append(
            AuditEvent::new(
                AuditEventKind::DurableJobRequeued,
                Some(admin.user_id),
                serde_json::json!({
                    "job_id": requeued.job_id.to_string(),
                    "job_kind": requeued.job_kind.as_str(),
                    "previous_status": "dead_letter",
                }),
            )
            .with_request_id(request_id),
        )
        .await?;
    Ok(Json(requeued))
}
