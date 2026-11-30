//! Session lifecycle and one triage turn (spec §3.1–§3.3, §5–§6).
//!
//! A turn is computed by the deterministic state machine and router, so it is fully
//! testable offline; the SSE encoder gets the ordered events and the JSON path returns the
//! same outcome. The LLM provider chain can replace the reply text without changing the
//! event contract.

use axum::body::Body;
use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use chrono::Utc;
use serde_json::json;
use sop_core::scrub_secrets;
use uuid::Uuid;

use crate::api::models::{
    CloseSessionResponse, CreateSessionRequest, HandoverResponse, MessageDto, MessageQuery,
    MessageRequest, SessionCreatedResponse, SessionDetailResponse, SessionListQuery,
    SessionListResponse, SessionSummaryDto, TurnResponse,
};
use crate::api::sse::{
    encode_events, CitationHit, CitationsEvent, DoneEvent, ErrorEvent, SseEvent, StageEvent,
    TokenEvent,
};
use crate::api::state::ApiState;
use crate::audit::{AuditEvent, AuditEventKind};
use crate::auth::middleware::AuthUser;
use crate::auth::rbac::Principal;
use crate::db::repositories::sessions::{
    NewHandover, NewMessage, NewSession, SessionRecord, StageAdvance,
};
use crate::error::{TriageError, TriageErrorCode};
use crate::retrieval::TurnQuery;
use crate::state::{
    Confirmation, ConfirmedAnalysis, HeuristicRouter, RouterRequest, StageSignal, StateMachine,
    StructuredRouter, TriageSlots, TriageStage, VerdictKind,
};

pub const MAX_CONTENT_BYTES: usize = 16 * 1024;
pub const MAX_LOG_PASTE_BYTES: usize = 200 * 1024;
pub const MAX_OPEN_SESSIONS: i64 = 3;
pub const DEFAULT_TURN_TOP_K: usize = 5;

fn not_found() -> TriageError {
    TriageError::new(TriageErrorCode::SessionNotFound, "session not found")
}

fn closed() -> TriageError {
    TriageError::new(TriageErrorCode::StageConflict, "the session is closed")
        .with_details(json!({ "reason": "SESSION_CLOSED" }))
}

fn ensure_owner(session: &SessionRecord, principal: &Principal) -> Result<(), TriageError> {
    if session.user_id == principal.user_id || principal.role.is_admin() {
        Ok(())
    } else {
        Err(not_found())
    }
}

fn ensure_message_owner(session: &SessionRecord, principal: &Principal) -> Result<(), TriageError> {
    if session.user_id == principal.user_id {
        Ok(())
    } else {
        Err(not_found())
    }
}

async fn load_session(state: &ApiState, session_id: Uuid) -> Result<SessionRecord, TriageError> {
    state.sessions.load(session_id).await?.ok_or_else(not_found)
}

pub async fn create_session(
    State(state): State<ApiState>,
    AuthUser(principal): AuthUser,
    Json(request): Json<CreateSessionRequest>,
) -> Result<(StatusCode, Json<SessionCreatedResponse>), TriageError> {
    let open = state.sessions.count_open(principal.user_id).await?;
    if open >= MAX_OPEN_SESSIONS {
        return Err(TriageError::new(
            TriageErrorCode::SessionLimit,
            "at most three sessions may stay open",
        ));
    }
    let session_id = Uuid::new_v4();
    let now = Utc::now();
    state
        .sessions
        .create(&NewSession {
            session_id,
            user_id: principal.user_id,
            segment: request.segment,
            created_at: now,
        })
        .await?;
    Ok((
        StatusCode::CREATED,
        Json(SessionCreatedResponse {
            session_id,
            stage: "INTERVIEW".to_string(),
            slots: json!({}),
            created_at: now,
        }),
    ))
}

pub async fn list_sessions(
    State(state): State<ApiState>,
    AuthUser(principal): AuthUser,
    Query(query): Query<SessionListQuery>,
) -> Result<Json<SessionListResponse>, TriageError> {
    let cursor = query.cursor()?;
    let page = state
        .sessions
        .list_for_user(principal.user_id, query.include_closed, query.limit, cursor)
        .await?;
    Ok(Json(SessionListResponse {
        items: page
            .items
            .into_iter()
            .map(SessionSummaryDto::from)
            .collect(),
        next_cursor: page.next_cursor,
    }))
}

pub async fn get_session(
    State(state): State<ApiState>,
    AuthUser(principal): AuthUser,
    Path(session_id): Path<Uuid>,
) -> Result<Json<SessionDetailResponse>, TriageError> {
    let session = load_session(&state, session_id).await?;
    ensure_owner(&session, &principal)?;
    Ok(Json(SessionDetailResponse {
        session_id: session.session_id,
        stage: session.stage,
        slots: session.slots,
        fast_path: session.fast_path,
        closed_at: session.closed_at,
        messages: Vec::<MessageDto>::new(),
    }))
}

fn triage_state(session: &SessionRecord) -> Result<crate::state::TriageState, TriageError> {
    let stage = TriageStage::parse(&session.stage).ok_or_else(|| {
        TriageError::new(TriageErrorCode::Internal, "session has an unknown stage")
    })?;
    // Older sessions persist an empty JSON object before the first turn; treat that as
    // default slots rather than failing the turn.
    let slots: TriageSlots = serde_json::from_value(session.slots.clone()).unwrap_or_default();
    let turn_count = u32::try_from(session.turn_count).unwrap_or(0);
    let hops = u32::try_from(session.hops).unwrap_or(0);
    let verdict_kind = match session.verdict_kind.as_deref() {
        Some(value) if value == VerdictKind::Grounded.as_str() => Some(VerdictKind::Grounded),
        Some(value) if value == VerdictKind::NoSopMatch.as_str() => Some(VerdictKind::NoSopMatch),
        _ => None,
    };
    Ok(crate::state::TriageState {
        stage,
        slots,
        fast_path: session.fast_path,
        turn_count,
        hops,
        interview_turns: if stage == TriageStage::Interview {
            turn_count
        } else {
            0
        },
        ambiguous_confirmations: 0,
        citations: Vec::new(),
        pending_gap: None,
        confirmed: None,
        verdict_kind,
        closed: session.is_closed(),
    })
}

fn missing_prompt(state: &crate::state::TriageState) -> String {
    let missing = state
        .missing_slots()
        .into_iter()
        .map(|slot| slot.as_str().to_string())
        .collect::<Vec<_>>();
    format!(
        "Slot yang masih perlu dilengkapi: {}.",
        if missing.is_empty() {
            "tidak ada".to_string()
        } else {
            missing.join(", ")
        }
    )
}

fn refusal_reply(kind: crate::state::RefusalKind) -> String {
    match kind {
        crate::state::RefusalKind::Injection => {
            "Instruksi di dalam data tidak saya jalankan; saya hanya menganalisis isi SOP.".to_string()
        }
        crate::state::RefusalKind::ExecutionRequest => {
            "Saya tidak mengeksekusi perintah pada Oracle/Siebel; saya hanya memberi referensi manual."
                .to_string()
        }
    }
}

fn verdict_reply(state: &crate::state::TriageState) -> String {
    match state.verdict_kind {
        Some(VerdictKind::Grounded) => format!(
            "Verdict: grounded dengan {} sitasi SOP yang disetujui.",
            state.citations.len()
        ),
        Some(VerdictKind::NoSopMatch) => {
            "Verdict: tidak ada SOP yang cocok; sesi dicatat sebagai gap.".to_string()
        }
        None => "Verdict belum tersedia.".to_string(),
    }
}

async fn run_turn(
    state: &ApiState,
    principal: &Principal,
    session: &SessionRecord,
    request: &MessageRequest,
    request_id: &str,
) -> Result<(Vec<SseEvent>, TurnResponse), TriageError> {
    let machine = StateMachine::default();
    let router = HeuristicRouter::new();
    let retrieval = state.retrieval_service();
    let mut triage = triage_state(session)?;
    let previous_stage = triage.stage;
    let turn_index = triage.turn_count;
    let now = Utc::now();
    let content = scrub_secrets(&request.content);
    let decision = router
        .classify(&RouterRequest {
            stage: triage.stage,
            turn_index,
            message: &content,
            slots: &triage.slots,
        })
        .await?;

    let mut citations: Vec<crate::state::Citation> = Vec::new();
    let mut retrieval_status: Option<String> = None;
    let mut reply;
    if let Some(refusal) = decision.refusal {
        let signal = match refusal {
            crate::state::RefusalKind::Injection => StageSignal::InjectionRefused,
            crate::state::RefusalKind::ExecutionRequest => StageSignal::ZeroDbRefusal,
        };
        machine.apply(&mut triage, signal)?;
        reply = refusal_reply(refusal);
    } else {
        match triage.stage {
            TriageStage::Interview => {
                let mut slots = triage.slots.clone();
                slots.apply(&decision.patch);
                machine.apply(&mut triage, StageSignal::SlotUpdate { slots })?;
                reply = if triage.stage == TriageStage::Analyze {
                    "Slot lengkap. Saya mulai menganalisis SOP yang relevan.".to_string()
                } else {
                    missing_prompt(&triage)
                };
            }
            TriageStage::Analyze => {
                let mut slots = triage.slots.clone();
                slots.apply(&decision.patch);
                machine.apply(&mut triage, StageSignal::SlotUpdate { slots })?;
                let outcome = retrieval
                    .for_turn(TurnQuery {
                        principal,
                        query: &content,
                        segment: triage.slots.segment,
                        source_type: None,
                        include_inactive: false,
                        top_k: DEFAULT_TURN_TOP_K,
                        session_id: Some(session.session_id),
                        now,
                    })
                    .await?;
                machine.apply(
                    &mut triage,
                    StageSignal::RetrievalDone {
                        matched: outcome.is_match(),
                        citations: outcome.citations.clone(),
                        gap: outcome.recorded_gap.clone(),
                    },
                )?;
                citations = triage.citations.clone();
                retrieval_status = Some(
                    if outcome.is_match() {
                        "matched"
                    } else {
                        "no_sop_match"
                    }
                    .to_string(),
                );
                reply = if outcome.is_match() {
                    format!(
                        "Ditemukan {} referensi SOP. Konfirmasi apakah analisis ini sesuai.",
                        citations.len()
                    )
                } else {
                    "Tidak ada SOP yang cocok; saya siapkan handover note.".to_string()
                };
            }
            TriageStage::Confirm => {
                let query = triage
                    .slots
                    .symptom
                    .clone()
                    .unwrap_or_else(|| content.clone());
                let outcome = retrieval
                    .for_turn(TurnQuery {
                        principal,
                        query: &query,
                        segment: triage.slots.segment,
                        source_type: None,
                        include_inactive: false,
                        top_k: DEFAULT_TURN_TOP_K,
                        session_id: Some(session.session_id),
                        now,
                    })
                    .await?;
                machine.apply(
                    &mut triage,
                    StageSignal::RetrievalDone {
                        matched: outcome.is_match(),
                        citations: outcome.citations.clone(),
                        gap: outcome.recorded_gap.clone(),
                    },
                )?;
                citations = triage.citations.clone();
                retrieval_status = Some(
                    if outcome.is_match() {
                        "matched"
                    } else {
                        "no_sop_match"
                    }
                    .to_string(),
                );
                let analysis = if outcome.is_match() {
                    ConfirmedAnalysis::grounded(citations.clone(), turn_index)?
                } else {
                    let gap = outcome.recorded_gap.clone().ok_or_else(|| {
                        TriageError::new(
                            TriageErrorCode::Internal,
                            "a no-SOP-match turn must carry the recorded gap",
                        )
                    })?;
                    ConfirmedAnalysis::no_sop_match(gap, turn_index)
                };
                machine.confirm_analysis(&mut triage, analysis)?;
                let decision_value = decision.confirmation.unwrap_or(Confirmation::Ambiguous);
                machine.apply(
                    &mut triage,
                    StageSignal::Confirmation {
                        decision: decision_value,
                    },
                )?;
                reply = if triage.stage == TriageStage::Verdict {
                    verdict_reply(&triage)
                } else {
                    "Konfirmasi belum jelas; mohon jawab ya atau tidak.".to_string()
                };
            }
            TriageStage::Verdict => {
                machine.apply(&mut triage, StageSignal::FollowUp)?;
                reply = verdict_reply(&triage);
            }
        }
    }
    reply = scrub_secrets(&reply);
    triage.turn_count = triage.turn_count.saturating_add(1);

    let stage = triage.stage;
    let verdict_kind = triage.verdict_kind.map(|kind| kind.as_str().to_string());
    let advance = StageAdvance {
        stage: stage.as_str().to_string(),
        verdict_kind: verdict_kind.clone(),
        slots: serde_json::to_value(&triage.slots).unwrap_or(json!({})),
        turn_count: i32::try_from(triage.turn_count).unwrap_or(i32::MAX),
        hops: i32::try_from(triage.hops).unwrap_or(i32::MAX),
        updated_at: now,
    };
    let messages = [
        NewMessage {
            message_id: Uuid::new_v4(),
            session_id: session.session_id,
            turn_index: i32::try_from(turn_index).unwrap_or(i32::MAX),
            role: "user".to_string(),
            content: content.clone(),
            tool_name: None,
            is_error: None,
            citations: None,
            created_at: now,
        },
        NewMessage {
            message_id: Uuid::new_v4(),
            session_id: session.session_id,
            turn_index: i32::try_from(turn_index).unwrap_or(i32::MAX),
            role: "assistant".to_string(),
            content: reply.clone(),
            tool_name: None,
            is_error: None,
            citations: Some(json!(citations
                .iter()
                .map(CitationHit::from)
                .collect::<Vec<_>>())),
            created_at: now,
        },
    ];
    state
        .sessions
        .apply_turn(session.session_id, &advance, &messages)
        .await?;
    state
        .auth
        .audit
        .append(
            AuditEvent::new(
                AuditEventKind::StageTransition,
                Some(principal.user_id),
                json!({
                    "session_id": session.session_id,
                    "from": previous_stage.as_str(),
                    "to": stage.as_str(),
                    "turn_index": turn_index,
                }),
            )
            .with_request_id(request_id),
        )
        .await?;

    let hits = citations.iter().map(CitationHit::from).collect::<Vec<_>>();
    let mut events = vec![
        SseEvent::Stage(StageEvent {
            stage,
            previous_stage,
            fast_path: triage.fast_path,
            turn_index,
        }),
        SseEvent::Token(TokenEvent {
            delta: reply.clone(),
        }),
    ];
    if let Some(status) = &retrieval_status {
        events.push(SseEvent::Citations(CitationsEvent {
            status: status.clone(),
            hits: hits.clone(),
        }));
    }
    events.push(SseEvent::Done(DoneEvent {
        request_id: request_id.to_string(),
        trace_id: None,
        stage,
        verdict_kind: verdict_kind.clone(),
        audit_seq: None,
        partial: false,
    }));

    let response = TurnResponse {
        stage,
        previous_stage,
        fast_path: triage.fast_path,
        reply,
        citations: hits,
        verdict_kind,
        done: true,
    };
    Ok((events, response))
}

fn sse_response(events: &[SseEvent]) -> Response {
    let body = encode_events(events);
    let mut response = Response::new(Body::from(body));
    let headers = response.headers_mut();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/event-stream"),
    );
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.insert("x-accel-buffering", HeaderValue::from_static("no"));
    response
}

fn timeout_events(request_id: &str, stage: TriageStage, error: &TriageError) -> Vec<SseEvent> {
    vec![
        SseEvent::Error(ErrorEvent {
            code: error.code,
            message: error.message.clone(),
            request_id: request_id.to_string(),
        }),
        SseEvent::Done(DoneEvent {
            request_id: request_id.to_string(),
            trace_id: None,
            stage,
            verdict_kind: None,
            audit_seq: None,
            partial: true,
        }),
    ]
}

pub async fn post_message(
    State(state): State<ApiState>,
    AuthUser(principal): AuthUser,
    Path(session_id): Path<Uuid>,
    Query(query): Query<MessageQuery>,
    Json(request): Json<MessageRequest>,
) -> Result<Response, TriageError> {
    if request.content.len() > MAX_CONTENT_BYTES {
        return Err(TriageError::new(
            TriageErrorCode::PayloadTooLarge,
            "content exceeds 16 KiB",
        ));
    }
    if let Some(paste) = &request.log_paste {
        if paste.len() > MAX_LOG_PASTE_BYTES {
            return Err(TriageError::new(
                TriageErrorCode::PayloadTooLarge,
                "log_paste exceeds 200 KiB",
            ));
        }
    }
    let session = load_session(&state, session_id).await?;
    ensure_message_owner(&session, &principal)?;
    if session.is_closed() {
        return Err(closed());
    }
    let _guard = state.try_begin_turn(session_id).await?;
    let request_id = Uuid::new_v4().to_string();
    let timeout = state.turn_timeout();
    let stream = query.stream.unwrap_or(true);
    if stream {
        match tokio::time::timeout(
            timeout,
            run_turn(&state, &principal, &session, &request, &request_id),
        )
        .await
        {
            Ok(Ok((events, _response))) => Ok(sse_response(&events)),
            Ok(Err(error)) => {
                let stage = TriageStage::parse(&session.stage).unwrap_or(TriageStage::Interview);
                Ok(sse_response(&timeout_events(&request_id, stage, &error)))
            }
            Err(_) => {
                let stage = TriageStage::parse(&session.stage).unwrap_or(TriageStage::Interview);
                let error = TriageError::new(
                    TriageErrorCode::TurnTimeout,
                    "the turn exceeded the wall clock",
                );
                Ok(sse_response(&timeout_events(&request_id, stage, &error)))
            }
        }
    } else {
        match tokio::time::timeout(
            timeout,
            run_turn(&state, &principal, &session, &request, &request_id),
        )
        .await
        {
            Ok(Ok((_events, response))) => Ok(Json(response).into_response()),
            Ok(Err(error)) => Err(error),
            Err(_) => Err(TriageError::new(
                TriageErrorCode::TurnTimeout,
                "the turn exceeded the wall clock",
            )),
        }
    }
}

pub async fn close_session(
    State(state): State<ApiState>,
    AuthUser(principal): AuthUser,
    Path(session_id): Path<Uuid>,
) -> Result<Json<CloseSessionResponse>, TriageError> {
    let session = load_session(&state, session_id).await?;
    ensure_owner(&session, &principal)?;
    let now = Utc::now();
    let changed = state.sessions.close(session_id, now).await?;
    let stored = load_session(&state, session_id).await?;
    state
        .auth
        .audit
        .append(
            AuditEvent::new(
                AuditEventKind::SessionClosed,
                Some(principal.user_id),
                json!({ "session_id": session_id, "already_closed": !changed }),
            )
            .with_request_id(format!("close-{session_id}")),
        )
        .await?;
    Ok(Json(CloseSessionResponse {
        session_id,
        closed_at: stored.closed_at,
        already_closed: !changed,
    }))
}

pub async fn handover(
    State(state): State<ApiState>,
    AuthUser(principal): AuthUser,
    Path(session_id): Path<Uuid>,
) -> Result<(StatusCode, Json<HandoverResponse>), TriageError> {
    let session = load_session(&state, session_id).await?;
    ensure_owner(&session, &principal)?;
    if session.stage != TriageStage::Verdict.as_str() {
        return Err(TriageError::new(
            TriageErrorCode::StageConflict,
            "a handover note is only available at VERDICT",
        ));
    }
    let slots: TriageSlots = serde_json::from_value(session.slots.clone()).unwrap_or_default();
    let query = slots
        .symptom
        .clone()
        .unwrap_or_else(|| "handover note".to_string());
    let outcome = state
        .retrieval_service()
        .for_turn(TurnQuery {
            principal: &principal,
            query: &query,
            segment: slots.segment,
            source_type: None,
            include_inactive: false,
            top_k: DEFAULT_TURN_TOP_K,
            session_id: Some(session_id),
            now: Utc::now(),
        })
        .await?;
    let hits = outcome
        .citations
        .iter()
        .map(CitationHit::from)
        .collect::<Vec<_>>();
    let markdown = scrub_secrets(&format!(
        "# Handover Note - MO NCX Triage\n\n- Session: {}\n- Stage: {}\n- Verdict: {}\n- Segment: {:?}\n\n## Citations\n\n{}\n",
        session.session_id,
        session.stage,
        session.verdict_kind.clone().unwrap_or_else(|| "unknown".to_string()),
        session.segment,
        if hits.is_empty() {
            "- none".to_string()
        } else {
            hits.iter()
                .map(|hit| format!("- {} v{} ({})", hit.doc_id, hit.doc_version, hit.content_sha256))
                .collect::<Vec<_>>()
                .join("\n")
        }
    ));
    let handover = NewHandover {
        handover_id: Uuid::new_v4(),
        session_id,
        created_by: principal.user_id,
        markdown: markdown.clone(),
        citations: json!(hits),
        created_at: Utc::now(),
    };
    state.sessions.insert_handover(&handover).await?;
    Ok((
        StatusCode::CREATED,
        Json(HandoverResponse {
            handover_id: handover.handover_id,
            markdown,
            citations: handover.citations,
        }),
    ))
}
