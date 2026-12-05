//! User feedback HTTP handlers (F10-u2-self-rag-feedback-memory, spec §4.2).

use axum::extract::{Path, Query, State};
use axum::http::HeaderMap;
use axum::Json;
use chrono::Utc;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sop_core::scrub_secrets;
use uuid::Uuid;

use crate::api::handlers::request_id_from;
use crate::api::state::ApiState;
use crate::audit::{AuditEvent, AuditEventKind};
use crate::auth::middleware::{AuthUser, RequireAdmin};
use crate::db::repositories::feedback::{
    FeedbackAdminFilter, FeedbackPage, FeedbackRating, FeedbackReasonCode, FeedbackRecord,
    UpsertFeedback, DEFAULT_FEEDBACK_PAGE_LIMIT, MAX_FEEDBACK_NOTE_CHARS,
};
use crate::db::{PageCursor, MAX_PAGE_LIMIT};
use crate::error::{TriageError, TriageErrorCode};

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SubmitFeedbackRequest {
    pub turn_index: i32,
    pub rating: String,
    #[serde(default)]
    pub reason_code: Option<String>,
    #[serde(default)]
    pub note: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct SessionFeedbackResponse {
    pub items: Vec<FeedbackRecord>,
}

#[derive(Debug, Deserialize)]
pub struct AdminFeedbackQuery {
    pub rating: Option<String>,
    pub limit: Option<String>,
    pub cursor: Option<String>,
}

fn sanitize_feedback_note(raw: Option<&str>) -> Result<Option<String>, TriageError> {
    let Some(raw_note) = raw else {
        return Ok(None);
    };
    let trimmed = raw_note.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    if trimmed.chars().count() > MAX_FEEDBACK_NOTE_CHARS {
        return Err(TriageError::new(
            TriageErrorCode::InvalidArgument,
            format!("note exceeds {MAX_FEEDBACK_NOTE_CHARS} characters"),
        ));
    }
    let scrubbed = scrub_secrets(trimmed);
    let final_trimmed = scrubbed.trim();
    if final_trimmed.is_empty() {
        return Ok(None);
    }
    let clamped: String = final_trimmed
        .chars()
        .take(MAX_FEEDBACK_NOTE_CHARS)
        .collect();
    Ok(Some(clamped))
}

async fn load_owned_session(
    state: &ApiState,
    session_id: Uuid,
    user_id: Uuid,
) -> Result<(), TriageError> {
    let Some(session) = state.sessions.load(session_id).await? else {
        return Err(TriageError::new(
            TriageErrorCode::SessionNotFound,
            "session does not exist",
        ));
    };
    if session.user_id != user_id {
        // Zero existence oracle: non-owner receives identical 404 SESSION_NOT_FOUND.
        return Err(TriageError::new(
            TriageErrorCode::SessionNotFound,
            "session does not exist",
        ));
    }
    Ok(())
}

pub async fn submit_session_feedback(
    State(state): State<ApiState>,
    AuthUser(principal): AuthUser,
    Path(session_id): Path<Uuid>,
    headers: HeaderMap,
    Json(body): Json<SubmitFeedbackRequest>,
) -> Result<Json<FeedbackRecord>, TriageError> {
    if body.turn_index < 0 {
        return Err(TriageError::new(
            TriageErrorCode::InvalidArgument,
            "turn_index must be >= 0",
        ));
    }
    let rating = FeedbackRating::parse_str(&body.rating)?;
    let reason_code = match body.reason_code.as_deref() {
        Some(raw) if !raw.trim().is_empty() => Some(FeedbackReasonCode::parse_str(raw)?),
        _ => None,
    };
    if rating == FeedbackRating::Helpful && reason_code.is_some() {
        return Err(TriageError::new(
            TriageErrorCode::InvalidArgument,
            "reason_code is only allowed when rating is 'unhelpful'",
        ));
    }
    let note = sanitize_feedback_note(body.note.as_deref())?;

    load_owned_session(&state, session_id, principal.user_id).await?;

    let messages = state.sessions.list_messages(session_id, None).await?;
    let has_assistant_turn = messages
        .iter()
        .any(|m| m.role == "assistant" && m.turn_index == body.turn_index);
    if !has_assistant_turn {
        return Err(TriageError::new(
            TriageErrorCode::InvalidArgument,
            "no assistant message exists for the requested turn_index",
        ));
    }

    let has_note = note.is_some();
    let record = state
        .feedback
        .upsert(UpsertFeedback {
            session_id,
            turn_index: body.turn_index,
            user_id: principal.user_id,
            rating,
            reason_code,
            note,
            now: Utc::now(),
        })
        .await?;

    let request_id = request_id_from(&headers);
    state
        .auth
        .audit
        .append(
            AuditEvent::new(
                AuditEventKind::FeedbackSubmitted,
                Some(principal.user_id),
                json!({
                    "session_id": session_id,
                    "turn_index": body.turn_index,
                    "rating": rating.as_str(),
                    "reason_code": reason_code.map(FeedbackReasonCode::as_str),
                    "has_note": has_note,
                }),
            )
            .with_request_id(request_id),
        )
        .await?;

    Ok(Json(record))
}

pub async fn list_session_feedback(
    State(state): State<ApiState>,
    AuthUser(principal): AuthUser,
    Path(session_id): Path<Uuid>,
) -> Result<Json<SessionFeedbackResponse>, TriageError> {
    load_owned_session(&state, session_id, principal.user_id).await?;
    let items = state
        .feedback
        .list_for_session(session_id, principal.user_id)
        .await?;
    Ok(Json(SessionFeedbackResponse { items }))
}

pub async fn list_admin_feedback(
    State(state): State<ApiState>,
    RequireAdmin(_principal): RequireAdmin,
    Query(query): Query<AdminFeedbackQuery>,
) -> Result<Json<FeedbackPage>, TriageError> {
    let rating = match query.rating.as_deref() {
        Some(raw) if !raw.trim().is_empty() => Some(FeedbackRating::parse_str(raw)?),
        _ => None,
    };
    let limit = match query.limit.as_deref() {
        Some(raw) if !raw.trim().is_empty() => {
            let parsed = raw.trim().parse::<i64>().map_err(|_| {
                TriageError::new(
                    TriageErrorCode::InvalidArgument,
                    "limit must be an integer between 1 and 100",
                )
            })?;
            if !(1..=MAX_PAGE_LIMIT).contains(&parsed) {
                return Err(TriageError::new(
                    TriageErrorCode::InvalidArgument,
                    format!("limit must be within 1..={MAX_PAGE_LIMIT}"),
                ));
            }
            parsed
        }
        _ => DEFAULT_FEEDBACK_PAGE_LIMIT,
    };
    let cursor = match query.cursor.as_deref() {
        Some(raw) if !raw.trim().is_empty() => Some(PageCursor::decode(raw.trim())?),
        _ => None,
    };

    let page = state
        .feedback
        .list_admin(FeedbackAdminFilter {
            rating,
            limit,
            cursor,
        })
        .await?;
    Ok(Json(page))
}
