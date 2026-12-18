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
use crate::db::repositories::sessions::StoredMessage;
use crate::db::repositories::{
    documents::{append_in_tx, sync_db},
    feedback::enqueue_feedback,
};
use crate::db::{PageCursor, MAX_PAGE_LIMIT};
use crate::error::{TriageError, TriageErrorCode};
use crate::kanban::{
    scrub_and_bound_text, KanbanCardKind, KanbanColumn, KanbanPriority, NewKanbanCard,
    MAX_KANBAN_DESC_CHARS, MAX_KANBAN_TITLE_CHARS,
};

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

    let input = UpsertFeedback {
        session_id,
        turn_index: body.turn_index,
        user_id: principal.user_id,
        rating,
        reason_code,
        note,
        now: Utc::now(),
    };
    let request_id = request_id_from(&headers);
    let detail = json!({"session_id":session_id,"turn_index":body.turn_index,"rating":rating.as_str(),"reason_code":reason_code.map(FeedbackReasonCode::as_str),"has_note":has_note});
    if let Some(pool) = state.feedback.postgres_pool() {
        let mut tx = pool.begin().await.map_err(sync_db)?;
        let record = crate::SqlxFeedbackRepository::upsert_on(&mut *tx, input).await?;
        if rating == FeedbackRating::Unhelpful {
            for kind in [
                crate::DurableJobKind::OutboxFeedbackInvalidate,
                crate::DurableJobKind::OutboxFeedbackKanbanEscalate,
            ] {
                enqueue_feedback(&mut tx, kind, record.feedback_id, session_id).await?;
            }
        }
        append_in_tx(
            &mut tx,
            crate::AuditAppend::new(AuditEventKind::FeedbackSubmitted.as_str(), request_id)
                .with_actor(Some(principal.user_id))
                .with_session(Some(session_id))
                .with_payload(detail),
        )
        .await?;
        tx.commit().await.map_err(sync_db)?;
        return Ok(Json(record));
    }

    let record = state.feedback.upsert(input).await?;
    state
        .auth
        .audit
        .append(
            AuditEvent::new(
                AuditEventKind::FeedbackSubmitted,
                Some(principal.user_id),
                detail,
            )
            .with_request_id(request_id.clone()),
        )
        .await?;
    if rating == FeedbackRating::Unhelpful {
        if let Err(err) = state
            .temporal_memory
            .invalidate_incident_for_session(
                session_id,
                reason_code.map(FeedbackReasonCode::as_str),
                record.updated_at,
                Some(principal.user_id),
                Some(request_id.clone()),
            )
            .await
        {
            tracing::warn!(
                session_id = %session_id,
                feedback_id = %record.feedback_id,
                code = ?err.code,
                "best-effort temporal memory invalidation on unhelpful feedback failed"
            );
        }
        escalate_unhelpful_feedback_to_kanban(
            &state,
            principal.user_id,
            &record,
            &messages,
            request_id,
        )
        .await;
    }

    Ok(Json(record))
}

fn hermes_draft_recommendation(reason: Option<FeedbackReasonCode>) -> &'static str {
    match reason {
        Some(FeedbackReasonCode::Inaccurate) => {
            "Evaluasi ketepatan jawaban & perbaiki instruksi skill/prompt segmen terkait (Automation -> Otomasi & Memori)."
        }
        Some(FeedbackReasonCode::Incomplete) => {
            "Lengkapi langkah SOP atau ingest dokumen SOP tambahan yang lebih rinci (Basis SOP -> Dokumen SOP)."
        }
        Some(FeedbackReasonCode::WrongSop) => {
            "Periksa kualitas retrieval/sitasi SOP dan arsipkan dokumen SOP yang usang (Basis SOP -> Dokumen SOP)."
        }
        Some(FeedbackReasonCode::UnsafeOrOffTopic) => {
            "Audit kepatuhan Zero-DB / guardrail router & tambahkan kasus regresi golden eval."
        }
        Some(FeedbackReasonCode::Other) | None => {
            "Review percakapan & catatan user lalu tentukan apakah perlu update SOP atau skill prompt."
        }
    }
}

async fn escalate_unhelpful_feedback_to_kanban(
    state: &ApiState,
    actor_user_id: Uuid,
    record: &FeedbackRecord,
    messages: &[StoredMessage],
    request_id: String,
) {
    // The in-memory board has UUID lookup but no linked_feedback_id index.
    if matches!(
        state.kanban.find_by_id(record.feedback_id).await,
        Ok(Some(_))
    ) {
        return;
    }
    let mut new_card = feedback_card(record, messages);
    new_card.card_id = record.feedback_id;
    match state.kanban.create_or_get_idempotent(new_card).await {
        Ok((card, true)) => {
            let _ = state
                .auth
                .audit
                .append(
                    AuditEvent::new(
                        AuditEventKind::KanbanCardCreated,
                        Some(actor_user_id),
                        json!({
                            "card_id": card.card_id,
                            "card_kind": card.card_kind.as_str(),
                            "column_status": card.column_status.as_str(),
                            "source": "user_feedback_unhelpful",
                            "feedback_id": record.feedback_id,
                        }),
                    )
                    .with_request_id(request_id),
                )
                .await;
            state.emit_kanban_event("card_created", card.card_id, card.column_status.as_str());
        }
        Ok((_, false)) => {}
        Err(err) => {
            tracing::warn!(
                feedback_id = %record.feedback_id,
                code = ?err.code,
                "failed to escalate unhelpful feedback to kanban"
            );
        }
    }
}

pub(crate) fn feedback_card(record: &FeedbackRecord, messages: &[StoredMessage]) -> NewKanbanCard {
    let marker = format!("[feedback:{}]", record.feedback_id);
    let user_msg = messages
        .iter()
        .find(|m| m.role == "user" && m.turn_index == record.turn_index)
        .map(|m| scrub_and_bound_text(&m.content, 240))
        .unwrap_or_else(|| "(tidak tersedia)".to_string());
    let assistant_msg = messages
        .iter()
        .find(|m| m.role == "assistant" && m.turn_index == record.turn_index)
        .map(|m| scrub_and_bound_text(&m.content, 300))
        .unwrap_or_else(|| "(tidak tersedia)".to_string());
    let reason_label = record
        .reason_code
        .map(FeedbackReasonCode::as_str)
        .unwrap_or("unspecified");
    let note_label = record.note.as_deref().unwrap_or("(tanpa catatan)");
    let recommendation = hermes_draft_recommendation(record.reason_code);

    let title = scrub_and_bound_text(
        &format!("Feedback Perlu Perbaikan ({reason_label}): {user_msg}"),
        MAX_KANBAN_TITLE_CHARS,
    );
    let description = scrub_and_bound_text(
        &format!(
            "{marker}\nAlasan: {reason_label}\nSaran User: {note_label}\nPertanyaan User: {user_msg}\nJawaban Asisten: {assistant_msg}\nDraft Tindak Lanjut (Hermes): {recommendation}"
        ),
        MAX_KANBAN_DESC_CHARS,
    );

    NewKanbanCard {
        card_id: Uuid::new_v4(),
        title,
        description,
        column_status: KanbanColumn::AwaitingApproval,
        position: 0,
        priority: KanbanPriority::High,
        card_kind: KanbanCardKind::SopGap,
        workflow_id: None,
        workflow_run_id: None,
        workflow_node_id: None,
        linked_gap_id: None,
        linked_job_id: None,
        assignee_user_id: None,
        created_by: Some(record.user_id),
        now: Utc::now(),
    }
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
