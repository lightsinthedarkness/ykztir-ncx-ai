//! Session lifecycle and one triage turn (spec §3.1–§3.3, §5–§6).
//!
//! A turn is computed by the deterministic state machine and router, so it is fully
//! testable offline; the SSE encoder gets the ordered events and the JSON path returns the
//! same outcome. The LLM provider chain can replace the reply text without changing the
//! event contract.

use std::convert::Infallible;
use std::num::NonZeroU32;
use std::sync::Arc;

use axum::body::Body;
use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use chrono::Utc;
use opentelemetry::trace::{Span, Status, TraceContextExt, Tracer};
use opentelemetry::KeyValue;
use serde_json::json;
use sop_core::{scrub_secrets, SopSegment};
use tokio::sync::mpsc;
use tokio_stream::wrappers::ReceiverStream;
use tokio_stream::StreamExt;
use uuid::Uuid;

use crate::agent::agent_loop::{
    bound_log_paste_for_prompt, AgentLoop, LoopOutcome, PromptChunk, TokenSink, TurnInput,
};
use crate::agent::compaction::{ConversationTurn, SessionDigest, TurnRole};
use crate::agent::parser::ToolCallParser;
use crate::api::handlers::request_id_from;
use crate::api::models::{
    CloseSessionResponse, CreateSessionRequest, HandoverResponse, MessageDto, MessageQuery,
    MessageRequest, SessionCreatedResponse, SessionDetailQuery, SessionDetailResponse,
    SessionListQuery, SessionListResponse, SessionSummaryDto, TurnResponse,
};
use crate::api::sse::{
    CitationHit, CitationsEvent, DoneEvent, ErrorEvent, NoticeEvent, SlotsEvent, SseEvent,
    StageEvent, SuggestionsEvent, TokenEvent, SSE_KEEPALIVE_SECS,
};
use crate::api::state::{ApiState, InFlightTurnGuard};
use crate::audit::{AuditEvent, AuditEventKind};
use crate::auth::middleware::AuthUser;
use crate::auth::rbac::Principal;
use crate::config::AgentLoopConfig;
use crate::db::repositories::sessions::{
    NewHandover, NewMessage, NewSession, SessionBudgetState, SessionRecord, StageAdvance,
    StoredMessage,
};
use crate::error::{TriageError, TriageErrorCode};
use crate::mcp::{tool_specs, McpPrincipal, RegistryToolExecutor, ToolRegistry};
use crate::retrieval::TurnQuery;
use crate::state::{
    Citation, Confirmation, ConfirmedAnalysis, RecordedGap, RouterRequest, StageSignal,
    StateMachine, TriageSlots, TriageStage, VerdictKind,
};

pub const MAX_CONTENT_BYTES: usize = 16 * 1024;
pub const MAX_LOG_PASTE_BYTES: usize = 200 * 1024;
pub const MAX_OPEN_SESSIONS: i64 = 3;
pub const DEFAULT_TURN_TOP_K: usize = 5;
pub const MAX_SUGGESTION_ITEMS: usize = 3;
pub const MAX_SUGGESTION_CHARS: usize = 120;
const MAX_SUGGESTION_HEADING_CHARS: usize = 56;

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
    headers: HeaderMap,
    Json(request): Json<CreateSessionRequest>,
) -> Result<(StatusCode, Json<SessionCreatedResponse>), TriageError> {
    let max_open = i64::from(state.auth.rate_limit.max_open_sessions);
    if max_open > 0 {
        let open = state.sessions.count_open(principal.user_id).await?;
        if open >= max_open {
            return Err(TriageError::new(
                TriageErrorCode::SessionLimit,
                format!("at most {max_open} sessions may stay open"),
            ));
        }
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
    let initial_slots = TriageSlots {
        segment: request.segment,
        ..TriageSlots::default()
    };
    let request_id = request_id_from(&headers);
    state
        .auth
        .audit
        .append(
            AuditEvent::new(
                AuditEventKind::SessionCreated,
                Some(principal.user_id),
                json!({ "session_id": session_id, "segment": request.segment }),
            )
            .with_request_id(&request_id),
        )
        .await?;
    Ok((
        StatusCode::CREATED,
        Json(SessionCreatedResponse {
            session_id,
            stage: "INTERVIEW".to_string(),
            slots: serde_json::to_value(initial_slots).unwrap_or(json!({})),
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
    Query(query): Query<SessionDetailQuery>,
) -> Result<Json<SessionDetailResponse>, TriageError> {
    let session = load_session(&state, session_id).await?;
    ensure_owner(&session, &principal)?;
    let messages = state
        .sessions
        .list_messages(session_id, query.after_turn)
        .await?;
    Ok(Json(SessionDetailResponse {
        session_id: session.session_id,
        segment: session.segment,
        stage: session.stage,
        verdict_kind: session.verdict_kind,
        slots: session.slots,
        fast_path: session.fast_path,
        closed_at: session.closed_at,
        messages: messages.into_iter().map(message_dto).collect(),
    }))
}

fn message_dto(message: StoredMessage) -> MessageDto {
    MessageDto {
        turn_index: message.turn_index,
        role: message.role,
        content: message.content,
        citations: message.citations,
        created_at: message.created_at,
    }
}

fn triage_state(session: &SessionRecord) -> Result<crate::state::TriageState, TriageError> {
    let stage = TriageStage::parse(&session.stage).ok_or_else(|| {
        TriageError::new(TriageErrorCode::Internal, "session has an unknown stage")
    })?;
    // Older sessions persist an empty JSON object before the first turn; treat that as
    // default slots rather than failing the turn, and always preserve the session segment.
    let mut slots: TriageSlots = serde_json::from_value(session.slots.clone()).unwrap_or_default();
    if slots.segment.is_none() {
        slots.segment = session.segment;
    }
    let turn_count = u32::try_from(session.turn_count).unwrap_or(0);
    let hops = u32::try_from(session.hops).unwrap_or(0);
    let ambiguous_confirmations = u8::try_from(session.ambiguous_confirmations).unwrap_or(0);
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
        interview_turns: if stage == TriageStage::Interview && hops == 0 {
            turn_count
        } else {
            0
        },
        ambiguous_confirmations,
        citations: Vec::new(),
        pending_gap: None,
        confirmed: None,
        verdict_kind,
        closed: session.is_closed(),
    })
}

/// Query retrieval ANALYZE: slot yang terkumpul pada turn sebelumnya
/// (`component` lalu `symptom`) digabung dengan teks turn berjalan.
///
/// Tanpa ini, sesi 2-turn kehilangan gejala Turn 1: Turn 2 yang singkat
/// ("lanjutkan analisis") menjadi query tunggal sehingga retrieval tidak lagi
/// menemukan SOP yang relevan dan Recall@5 jatuh.
fn strip_slot_boilerplate(raw: &str) -> String {
    // Remove conversational slot-routing boilerplate (e.g. "di production general,",
    // "di environment prod segment ebis") so generic slot words do not dilute in-domain
    // retrieval or inflate BM25/dense scores on out-of-scope queries.
    let mut out = raw.to_string();
    for phrase in [
        "di environment production",
        "di environment prod",
        "di environment prd",
        "di environment consolidation",
        "di environment conso",
        "di environment cons",
        "di environment sit/uat",
        "di environment sit",
        "di environment uat",
        "di production general",
        "di production ebis",
        "di production retail",
        "di production wibs",
        "di prod general",
        "di prod ebis",
        "di prod retail",
        "di prod wibs",
        "di production",
        "di prod",
        "segment general",
        "segmen general",
        "segment ebis",
        "segmen ebis",
        "segment retail",
        "segmen retail",
        "segment wibs",
        "segmen wibs",
    ] {
        let lower = out.to_ascii_lowercase();
        if let Some(pos) = lower.find(phrase) {
            let end = pos + phrase.len();
            if out.is_char_boundary(pos) && out.is_char_boundary(end) {
                let before_ok = pos == 0
                    || !out[..pos]
                        .chars()
                        .next_back()
                        .is_some_and(|c| c.is_ascii_alphanumeric());
                let after_ok = end == out.len()
                    || !out[end..]
                        .chars()
                        .next()
                        .is_some_and(|c| c.is_ascii_alphanumeric());
                if before_ok && after_ok {
                    let mut next = String::with_capacity(out.len());
                    next.push_str(&out[..pos]);
                    next.push(' ');
                    next.push_str(&out[end..]);
                    out = next;
                }
            }
        }
    }
    let cleaned = out
        .trim_matches(|c: char| c.is_whitespace() || matches!(c, ',' | ';' | ':' | '-'))
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if cleaned.chars().count() >= 6 {
        cleaned
    } else {
        raw.trim().to_string()
    }
}

/// Normalizes common Indonesian/NCX typing typos on token boundaries so BM25 & dense
/// retrieval still match the intended SOP (e.g. `qoute` -> `quote`, `agrement` -> `agreement`).
fn normalize_ncx_typos(raw: &str) -> String {
    raw.split_whitespace()
        .map(|token| {
            let trimmed = token.trim_matches(|c: char| !c.is_ascii_alphanumeric());
            let lower = trimmed.to_ascii_lowercase();
            let replacement = match lower.as_str() {
                "qoute" | "quoute" => Some("quote"),
                "qoutes" => Some("quotes"),
                "agrement" | "aggrement" => Some("agreement"),
                "modif" => Some("modify"),
                "instal" => Some("install"),
                "changge" => Some("change"),
                _ => None,
            };
            if let Some(fixed) = replacement {
                token.replacen(trimmed, fixed, 1)
            } else {
                token.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn build_retrieval_query(slots: &TriageSlots, turn_content: &str) -> String {
    const MAX_QUERY_CHARS: usize = 4_000;
    let content = normalize_ncx_typos(&strip_slot_boilerplate(turn_content));
    let mut parts: Vec<String> = Vec::new();
    for value in [slots.component.as_deref(), slots.symptom.as_deref()]
        .into_iter()
        .flatten()
    {
        let value = normalize_ncx_typos(&strip_slot_boilerplate(value));
        if !value.is_empty() && !content.contains(&value) && !parts.contains(&value) {
            parts.push(value);
        }
    }
    if !content.is_empty() {
        parts.push(content);
    }
    let joined = parts.join("\n");
    sop_core::scrub_secrets(&joined)
        .chars()
        .take(MAX_QUERY_CHARS)
        .collect()
}

/// Builds a retrieval query for a substantive follow-up or topic switch inside an already
/// active session (CONFIRM / VERDICT). Uses ONLY the latest user question (with typo
/// normalization) so asking a new SOP topic in the same chat session is never drowned out
/// by Turn 1's `slots.symptom`.
fn build_followup_retrieval_query(turn_content: &str) -> String {
    const MAX_QUERY_CHARS: usize = 4_000;
    let cleaned = normalize_ncx_typos(&strip_slot_boilerplate(turn_content));
    sop_core::scrub_secrets(&cleaned)
        .chars()
        .take(MAX_QUERY_CHARS)
        .collect()
}

fn missing_prompt(state: &crate::state::TriageState) -> String {
    let mut recorded = Vec::new();
    if let Some(seg) = state.slots.segment {
        let seg_label = match seg {
            sop_core::SopSegment::Ebis => "EBIS",
            sop_core::SopSegment::Retail => "RETAIL",
            sop_core::SopSegment::Wibs => "WIBS",
            sop_core::SopSegment::General => "GENERAL",
        };
        recorded.push(format!("segmen **{seg_label}**"));
    }
    if let Some(env) = state.slots.environment {
        recorded.push(format!("environment **{}**", env.as_str().to_uppercase()));
    }
    if state.slots.symptom.is_some() {
        recorded.push("gejala kendala".to_string());
    }

    let missing_slots = state.missing_slots();
    if missing_slots.is_empty() {
        return "Konteks sudah lengkap. Saya lanjutkan ke tahap analisa SOP.".to_string();
    }

    let ack = if recorded.is_empty() {
        String::new()
    } else {
        format!("Baik, {} sudah tercatat. ", recorded.join(" dan "))
    };

    if missing_slots == [crate::state::SlotName::Segment] {
        return format!(
            "{ack}Mohon konfirmasi segmennya terlebih dahulu — apakah **EBIS**, **WIBS**, **RETAIL**, atau **GENERAL**? Setelah itu saya langsung lanjutkan analisa SOP."
        );
    }

    let missing_labels = missing_slots
        .into_iter()
        .map(|slot| match slot {
            crate::state::SlotName::Segment => "**Segmen** (EBIS, WIBS, RETAIL, atau GENERAL)",
            crate::state::SlotName::Environment => "**Environment** (Prod, Cons, atau SIT/UAT)",
            crate::state::SlotName::Symptom => "**Gejala / topik SOP** yang ingin ditanyakan",
        })
        .collect::<Vec<_>>();

    if missing_labels.len() == 1 {
        format!(
            "{ack}Mohon infokan {} agar saya bisa langsung mencarikan SOP yang tepat.",
            missing_labels[0]
        )
    } else {
        format!(
            "{ack}Agar saya bisa langsung mencarikan SOP yang tepat, mohon infokan {}.",
            missing_labels.join(" dan ")
        )
    }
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

struct StoredAnalysis {
    citations: Vec<Citation>,
    gap: Option<RecordedGap>,
    status: String,
    content: String,
}

fn segment_from_label(raw: &str) -> Option<SopSegment> {
    match raw {
        "EBIS" => Some(SopSegment::Ebis),
        "RETAIL" => Some(SopSegment::Retail),
        "WIBS" => Some(SopSegment::Wibs),
        "GENERAL" => Some(SopSegment::General),
        _ => None,
    }
}

/// Rebuilds the analysis persisted on the last ANALYZE turn. Confirm and handover must not
/// call retrieval again: that would upsert the same SOP gap a second time.
async fn stored_analysis(
    state: &ApiState,
    session_id: Uuid,
) -> Result<Option<StoredAnalysis>, TriageError> {
    let messages = state.sessions.list_messages(session_id, None).await?;
    for message in messages.iter().rev() {
        if message.role != "assistant" {
            continue;
        }
        let Some(value) = message.citations.as_ref() else {
            continue;
        };
        let status = value
            .get("status")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("matched")
            .to_string();
        let mut citations = Vec::new();
        if let Some(hits) = value.get("hits").and_then(serde_json::Value::as_array) {
            for hit in hits {
                let parsed: CitationHit = serde_json::from_value(hit.clone()).map_err(|_| {
                    TriageError::new(
                        TriageErrorCode::Internal,
                        "stored citation payload is malformed",
                    )
                })?;
                let segment = segment_from_label(&parsed.segment).ok_or_else(|| {
                    TriageError::new(
                        TriageErrorCode::Internal,
                        "stored citation segment is unknown",
                    )
                })?;
                let doc_version = NonZeroU32::new(parsed.doc_version).ok_or_else(|| {
                    TriageError::new(
                        TriageErrorCode::Internal,
                        "stored citation version is invalid",
                    )
                })?;
                citations.push(Citation {
                    doc_id: parsed.doc_id,
                    chunk_id: parsed.chunk_id,
                    source_filename: parsed.source_filename,
                    segment,
                    doc_version,
                    section_heading: parsed.section_heading,
                    content_sha256: parsed.content_sha256,
                    asset_ids: parsed.asset_ids,
                });
            }
        }
        let gap = value
            .get("gap")
            .and_then(serde_json::Value::as_object)
            .and_then(|gap| {
                let gap_id = gap
                    .get("gap_id")
                    .and_then(serde_json::Value::as_str)
                    .and_then(|raw| Uuid::parse_str(raw).ok())?;
                let segment = gap
                    .get("segment")
                    .and_then(serde_json::Value::as_str)
                    .and_then(segment_from_label)?;
                let occurrence_count = gap
                    .get("occurrence_count")
                    .and_then(serde_json::Value::as_i64)
                    .and_then(|value| i32::try_from(value).ok())?;
                Some(RecordedGap {
                    gap_id,
                    segment,
                    occurrence_count,
                })
            });
        if status == "error" || status == "stale_version" {
            return Ok(Some(StoredAnalysis {
                citations: Vec::new(),
                gap: None,
                status,
                content: message.content.clone(),
            }));
        }
        if citations.is_empty() && gap.is_none() {
            // A VERDICT follow-up stores no new analysis; keep looking for the ANALYZE one.
            continue;
        }
        return Ok(Some(StoredAnalysis {
            citations,
            gap,
            status,
            content: message.content.clone(),
        }));
    }
    Ok(None)
}

/// Longest persisted history replayed to the model; the compactor folds it further.
pub const MAX_HISTORY_TURNS: usize = 40;
/// Bounded SSE event channel: a slow client slows the producer instead of growing memory.
pub const SSE_EVENT_BUFFER: usize = 64;

/// Writes events to one streaming response; a `None` sender drops them (JSON path).
struct TurnEmitter {
    sender: Option<mpsc::Sender<SseEvent>>,
}

impl TurnEmitter {
    fn streaming(sender: mpsc::Sender<SseEvent>) -> Self {
        Self {
            sender: Some(sender),
        }
    }

    async fn emit(&mut self, event: SseEvent) {
        if let Some(sender) = &self.sender {
            let _ = sender.send(event).await;
        }
    }
}

const STREAM_LOOKBACK_CHARS: usize = 256;

/// Bridges the agent loop's token sink to SSE `token` events with sentence-buffered
/// pre-stream Zero-DB claim gating (H1): direct-execution claims never stream to SSE
/// even when Self-RAG verification is disabled.
struct EmitterTokenSink<'a> {
    emitter: &'a mut TurnEmitter,
    emitted: &'a mut bool,
    pending: String,
    recent_window: String,
    blocked: bool,
}

impl<'a> EmitterTokenSink<'a> {
    fn new(emitter: &'a mut TurnEmitter, emitted: &'a mut bool) -> Self {
        Self {
            emitter,
            emitted,
            pending: String::new(),
            recent_window: String::new(),
            blocked: false,
        }
    }

    fn with_lookback(&self, segment: &str) -> String {
        if self.recent_window.is_empty() {
            segment.to_string()
        } else {
            format!("{}{}", self.recent_window, segment)
        }
    }

    fn record_lookback(&mut self, segment: &str) {
        self.recent_window.push_str(segment);
        let char_count = self.recent_window.chars().count();
        if char_count > STREAM_LOOKBACK_CHARS {
            let skip = char_count - STREAM_LOOKBACK_CHARS;
            if let Some((byte_idx, _)) = self.recent_window.char_indices().nth(skip) {
                self.recent_window.drain(..byte_idx);
            }
        }
    }

    fn flushable_prefix_end(&self) -> Option<usize> {
        // Flush up to the last safe sentence boundary outside open parentheses.
        // For `.`, require a terminating dot (not a version/decimal/file-ext/list marker)
        // followed by whitespace so a split delta like `"v2."` + `"1)"` never flushes early.
        // For `\n`, inspect the entire uncommitted clause since the previous flushable boundary
        // (including across blank lines) so multi-line unfinished first-person leads are held.
        let mut last_end = None;
        let mut clause_start = 0usize;
        let mut paren_depth = 0usize;
        let bytes = self.pending.as_bytes();
        for (idx, ch) in self.pending.char_indices() {
            match ch {
                '(' => paren_depth += 1,
                ')' => paren_depth = paren_depth.saturating_sub(1),
                '\n' if paren_depth == 0 => {
                    let clause = &self.pending[clause_start..idx];
                    if !crate::agent::verifier::has_incomplete_first_person_lead(clause) {
                        let end = idx + 1;
                        last_end = Some(end);
                        clause_start = end;
                    }
                }
                '!' | '?' if paren_depth == 0 => {
                    let mut end = idx + ch.len_utf8();
                    while end < bytes.len() && bytes[end] == b' ' {
                        end += 1;
                    }
                    last_end = Some(end);
                    clause_start = end;
                }
                '.' if paren_depth == 0 => {
                    if crate::agent::verifier::is_non_terminating_dot(&self.pending, idx) {
                        continue;
                    }
                    let next_idx = idx + 1;
                    if next_idx < bytes.len() && bytes[next_idx].is_ascii_whitespace() {
                        let mut end = next_idx;
                        while end < bytes.len() && bytes[end] == b' ' {
                            end += 1;
                        }
                        last_end = Some(end);
                        clause_start = end;
                    }
                }
                _ => {}
            }
        }
        last_end
    }
}

#[async_trait::async_trait]
impl TokenSink for EmitterTokenSink<'_> {
    async fn emit(&mut self, delta: &str) {
        if delta.is_empty() || self.blocked {
            return;
        }
        self.pending.push_str(delta);
        if let Some(end) = self.flushable_prefix_end() {
            let segment = self.pending[..end].to_string();
            let combined = self.with_lookback(&segment);
            if crate::agent::verifier::claims_direct_execution(&segment)
                || crate::agent::verifier::claims_direct_execution(&combined)
            {
                self.blocked = true;
                self.pending.clear();
                self.recent_window.clear();
                return;
            }
            self.pending.drain(..end);
            self.record_lookback(&segment);
            *self.emitted = true;
            self.emitter
                .emit(SseEvent::Token(TokenEvent { delta: segment }))
                .await;
        }
    }
}

fn is_deterministic_status_message(role: &str, content: &str) -> bool {
    if role != "assistant" {
        return false;
    }
    let trimmed = content.trim_start();
    trimmed.starts_with("Konteks lengkap (")
        || trimmed.starts_with("Konteks sudah lengkap.")
        || trimmed.starts_with("Slot lengkap.")
        || trimmed.starts_with("Slot yang masih perlu dilengkapi:")
        || (trimmed.starts_with("Baik, ") && trimmed.contains("sudah tercatat."))
        || trimmed.starts_with("Verdict: ")
        || trimmed.starts_with("Verdict belum tersedia.")
        || trimmed.starts_with("Konfirmasi belum jelas;")
}

/// Detects a substantive follow-up question asked while the session is in `CONFIRM`
/// (e.g. `"bukannya buat quote dulu?"`), distinguishing it from short/pure ambiguity
/// hedges (`"mungkin"`, `"hmm"`, `"entah"`, `"hmm mungkin saja attempt 1"`) that should
/// keep incrementing `ambiguous_confirmations` toward the 3-attempt loopback.
fn is_substantive_confirm_followup(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return false;
    }
    let lower = trimmed.to_ascii_lowercase();
    let words: Vec<&str> = lower
        .split(|c: char| !c.is_alphanumeric() && c != '-' && c != '_')
        .filter(|w| !w.is_empty())
        .collect();
    const PURE_HEDGE_WORDS: [&str; 21] = [
        "hmm", "hm", "mungkin", "saja", "aja", "entah", "ragu", "kurang", "yakin", "tahu", "tau",
        "attempt", "tidak", "nggak", "enggak", "gak", "belum", "not", "sure", "saya", "aku",
    ];
    let has_non_hedge_word = words.iter().any(|w| {
        w.len() >= 2 && !PURE_HEDGE_WORDS.contains(w) && !w.chars().all(|c| c.is_ascii_digit())
    });
    if !has_non_hedge_word {
        return false;
    }
    if trimmed.contains('?') && words.len() >= 2 {
        return true;
    }
    if words.len() >= 3 {
        const FOLLOWUP_INTENT_MARKERS: [&str; 42] = [
            "apa",
            "apakah",
            "bagaimana",
            "gimana",
            "kenapa",
            "mengapa",
            "kapan",
            "dimana",
            "bukannya",
            "bukankah",
            "kalau",
            "kalo",
            "jelaskan",
            "bedanya",
            "beda",
            "langkah",
            "tahap",
            "cara",
            "prosedur",
            "syarat",
            "aturan",
            "order",
            "quote",
            "agreement",
            "account",
            "modify",
            "disconnect",
            "suspend",
            "resume",
            "aktivasi",
            "activation",
            "siebel",
            "oracle",
            "ncx",
            "workflow",
            "error",
            "tabel",
            "menu",
            "status",
            "submit",
            "approval",
            "asset",
        ];
        if words.iter().any(|w| {
            FOLLOWUP_INTENT_MARKERS.contains(w) || w.starts_with("ora-") || w.starts_with("sbl-")
        }) {
            return true;
        }
    }
    false
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct TopicIdentity {
    doc_id: String,
    doc_version: u32,
    chunk_id: Option<String>,
    section_heading: String,
}

impl TopicIdentity {
    fn from_citation(c: &Citation) -> Self {
        Self {
            doc_id: c.doc_id.clone(),
            doc_version: c.doc_version.get(),
            chunk_id: c.chunk_id.clone(),
            section_heading: c.section_heading.clone(),
        }
    }

    fn from_message_citations(raw: &serde_json::Value) -> Option<Self> {
        let first = raw
            .get("hits")
            .and_then(serde_json::Value::as_array)?
            .first()?;
        let doc_id = first.get("doc_id")?.as_str()?.to_string();
        let doc_version = first
            .get("doc_version")
            .and_then(serde_json::Value::as_u64)
            .and_then(|v| u32::try_from(v).ok())
            .unwrap_or(1);
        let chunk_id = first
            .get("chunk_id")
            .and_then(serde_json::Value::as_str)
            .map(str::to_string);
        let section_heading = first
            .get("section_heading")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default()
            .to_string();
        Some(Self {
            doc_id,
            doc_version,
            chunk_id,
            section_heading,
        })
    }
}

async fn conversation_history(
    state: &ApiState,
    session_id: Uuid,
    stage: TriageStage,
    current_topic: Option<&TopicIdentity>,
) -> Result<Vec<ConversationTurn>, TriageError> {
    let messages = state
        .sessions
        .list_recent_messages(session_id, MAX_HISTORY_TURNS)
        .await?;
    let mut start = messages.len().saturating_sub(MAX_HISTORY_TURNS);
    // Scope history strictly to the current topic boundary (H5): walk backward from the latest
    // message and cut off any earlier turns belonging to a different doc/version/chunk/section.
    if let Some(target_topic) = current_topic {
        let mut topic_boundary = start;
        for idx in (start..messages.len()).rev() {
            if messages[idx].role == "assistant" {
                if let Some(raw_cits) = messages[idx].citations.as_ref() {
                    if let Some(msg_topic) = TopicIdentity::from_message_citations(raw_cits) {
                        if &msg_topic != target_topic {
                            topic_boundary = idx + 1;
                            break;
                        }
                    }
                }
            }
        }
        start = topic_boundary;
    }
    Ok(messages[start..]
        .iter()
        .enumerate()
        .filter(|(_, message)| !is_deterministic_status_message(&message.role, &message.content))
        .map(|(offset, message)| ConversationTurn {
            turn_index: u32::try_from(start + offset + 1).unwrap_or(u32::MAX),
            stage,
            role: match message.role.as_str() {
                "assistant" => TurnRole::Assistant,
                "tool" => TurnRole::Tool,
                _ => TurnRole::User,
            },
            // A prior user turn may contain a large pasted log, so bound it to a 1,000-char
            // excerpt inside a `<user_message>` frame (preserving KV-cache framing parity with
            // active user turns and avoiding `<untrusted_log_paste>` overhead in compaction).
            content: match message.role.as_str() {
                "user" => {
                    let bounded = bound_log_paste_for_prompt(&message.content, 1_000);
                    let safe = crate::agent::escape_for_frame(&bounded);
                    format!("<user_message>\n{safe}\n</user_message>")
                }
                _ => scrub_secrets(&message.content),
            },
            tool_name: None,
            tool_result_sha256: None,
            slot_delta: Vec::new(),
        })
        .collect())
}

/// Runs one model turn through the bounded agent loop and returns its final reply.
///
/// The boolean reports whether at least one SSE token delta was already emitted, so the
/// caller never repeats the answer as a second token.
/// The API turn deadline is the outer bound; the loop must never time out earlier than the
/// deadline the operator configured (60 s by default, at most 180 s per the config range).
fn agent_loop_config(state: &ApiState, elapsed: std::time::Duration) -> AgentLoopConfig {
    let mut config = state.agent_config().clone();
    let deadline_ms =
        u64::try_from(state.turn_timeout().as_millis()).unwrap_or(config.wall_clock_ms);
    let elapsed_ms = u64::try_from(elapsed.as_millis()).unwrap_or(0);
    // Reserve 2s for DB commit + audit persistence so the inner loop finishes cleanly before
    // the outer turn_timeout fires.
    let remaining_ms = config
        .wall_clock_ms
        .max(deadline_ms)
        .saturating_sub(elapsed_ms)
        .saturating_sub(2_000);
    config.wall_clock_ms = remaining_ms.clamp(1_000, 180_000);
    config
}

struct AgentTurnContext<'a> {
    session_id: Uuid,
    triage: &'a crate::state::TriageState,
    tools_disabled: bool,
    fresh_topic_retrieval: bool,
    current_topic: Option<TopicIdentity>,
    elapsed: std::time::Duration,
    initial_session_tokens: u32,
    initial_session_digest: Option<SessionDigest>,
}

async fn run_agent_turn(
    state: &ApiState,
    principal: &Principal,
    ctx: AgentTurnContext<'_>,
    input: TurnInput,
    sink: Option<&mut TurnEmitter>,
) -> Result<(LoopOutcome, bool), TriageError> {
    let model = state.model().ok_or_else(|| {
        TriageError::new(TriageErrorCode::Internal, "the turn has no model to call")
    })?;
    let config = agent_loop_config(state, ctx.elapsed);
    let registry = Arc::new(
        ToolRegistry::new(
            state.retrieval_service(),
            state.gaps.clone(),
            state.sessions.clone(),
            state.documents.clone(),
            state.assets.clone(),
            state.auth.audit.clone(),
            config.max_tool_result_bytes,
        )?
        .with_temporal_memory(state.temporal_memory.clone())
        .with_kanban(state.kanban.clone()),
    );
    let executor = Arc::new(RegistryToolExecutor::new(
        registry.clone(),
        McpPrincipal::new(
            principal.user_id,
            principal.username.clone(),
            principal.role,
        ),
    ));
    let parser = ToolCallParser::new(tool_specs(&registry));
    let mut agent = AgentLoop::new(
        config,
        Arc::clone(model),
        executor,
        parser,
        state.auth.audit.clone(),
        Arc::new(crate::agent::MonotonicClock::new()),
    )?
    .with_actor(principal.user_id)
    .with_role(principal.role)
    .with_tools_disabled(ctx.tools_disabled)
    .with_max_completion_tokens(state.max_completion_tokens())
    .with_enable_thinking(state.model_enable_thinking())
    .with_token_counter(state.token_counter())
    .with_initial_session_state(ctx.initial_session_tokens, ctx.initial_session_digest);
    if let Some(loader) = &state.skill_loader {
        let seg = ctx
            .triage
            .slots
            .segment
            .unwrap_or(sop_core::SopSegment::General);
        let prompt_ctx = loader.load_for_segment(seg)?;
        agent = agent.with_system_prefix(crate::agent::format_system_prompt_prefix(&prompt_ctx));
    }
    // When a CONFIRM/VERDICT follow-up retrieved fresh SOP chunks for a new question inside
    // the same session, skip seeding stale prior-topic assistant prose so small local models
    // answer strictly from the newly retrieved SOP chunks instead of repeating Turn 1's steps.
    if !ctx.fresh_topic_retrieval {
        agent.seed_history(
            conversation_history(
                state,
                ctx.session_id,
                ctx.triage.stage,
                ctx.current_topic.as_ref(),
            )
            .await?,
        );
    }

    let mut streamed = false;
    let outcome = match sink {
        Some(emitter) => {
            let mut emitted = false;
            let mut token_sink = EmitterTokenSink::new(emitter, &mut emitted);
            let outcome = agent.run_turn_streaming(&input, &mut token_sink).await?;
            // Flush any safe trailing fragment that had no sentence terminator.
            if !token_sink.blocked && !token_sink.pending.is_empty() {
                let combined = token_sink.with_lookback(&token_sink.pending);
                if crate::agent::verifier::claims_direct_execution(&token_sink.pending)
                    || crate::agent::verifier::claims_direct_execution(&combined)
                {
                    token_sink.blocked = true;
                    token_sink.pending.clear();
                    token_sink.recent_window.clear();
                } else {
                    let tail = std::mem::take(&mut token_sink.pending);
                    *token_sink.emitted = true;
                    token_sink
                        .emitter
                        .emit(SseEvent::Token(TokenEvent { delta: tail }))
                        .await;
                }
            }
            streamed = emitted;
            outcome
        }
        None => agent.run_turn(&input).await?,
    };
    Ok((outcome, streamed))
}

fn attach_span_attributes(span: &mut impl Span, attrs: Vec<(String, String)>) {
    for (k, v) in attrs {
        span.set_attribute(KeyValue::new(k, v));
    }
}

fn finish_child_span_error(span: &mut Option<impl Span>, err: &TriageError, duration_ms: u64) {
    if let Some(mut child) = span.take() {
        let code = err.code.as_str();
        attach_span_attributes(
            &mut child,
            crate::telemetry::span_error_attributes(code, duration_ms),
        );
        child.set_status(Status::error(code.to_string()));
        child.end();
    }
}

async fn emit_terminal(
    emitter: &mut TurnEmitter,
    request_id: &str,
    stage: TriageStage,
    error: &TriageError,
) {
    emitter
        .emit(SseEvent::Error(ErrorEvent {
            code: error.code,
            message: scrub_secrets(&error.message),
            request_id: request_id.to_string(),
        }))
        .await;
    emitter
        .emit(SseEvent::Done(DoneEvent {
            request_id: request_id.to_string(),
            trace_id: None,
            stage,
            verdict_kind: None,
            audit_seq: None,
            partial: true,
        }))
        .await;
}

/// Everything one streamed turn needs after the handler has validated the request.
struct StreamingTurn {
    state: ApiState,
    principal: Principal,
    session: SessionRecord,
    request: MessageRequest,
    log_paste: Option<String>,
    request_id: String,
    guard: InFlightTurnGuard,
    timeout: std::time::Duration,
}

fn sse_stream_response(turn: StreamingTurn) -> Response {
    let StreamingTurn {
        state,
        principal,
        session,
        request,
        log_paste,
        request_id,
        guard,
        timeout,
    } = turn;
    let (sender, mut event_rx) = mpsc::channel::<SseEvent>(SSE_EVENT_BUFFER);
    let (wire_tx, wire_rx) = mpsc::channel::<String>(SSE_EVENT_BUFFER);
    tokio::spawn(async move {
        let mut keepalive =
            tokio::time::interval(std::time::Duration::from_secs(SSE_KEEPALIVE_SECS));
        // Consume the immediate 0ms tick so fast turns do not emit spurious keepalives.
        keepalive.tick().await;
        loop {
            tokio::select! {
                biased;
                _ = wire_tx.closed() => break,
                maybe = event_rx.recv() => match maybe {
                    Some(event) => {
                        if wire_tx.send(event.encode()).await.is_err() {
                            break;
                        }
                    }
                    None => break,
                },
                _ = keepalive.tick() => {
                    if wire_tx.send(": keepalive\n\n".to_string()).await.is_err() {
                        break;
                    }
                }
            }
        }
    });
    let stream = ReceiverStream::new(wire_rx).map(Ok::<String, Infallible>);
    let body = Body::from_stream(stream);
    tokio::spawn(async move {
        // Declare emitter before _guard so Rust drops _guard (releasing the in-flight lock)
        // before dropping emitter (closing the SSE EOF), preventing a fast client from racing
        // into 409 TURN_IN_FLIGHT immediately after receiving `event: done`.
        let cancel_tx = sender.clone();
        let mut emitter = TurnEmitter::streaming(sender);
        let _guard = guard;
        let outcome = tokio::select! {
            biased;
            _ = cancel_tx.closed() => {
                tracing::debug!(
                    session_id = %session.session_id,
                    "SSE client disconnected; cancelling in-flight turn"
                );
                None
            }
            res = tokio::time::timeout(
                timeout,
                run_turn(
                    &state,
                    &principal,
                    &session,
                    &request,
                    log_paste.as_deref(),
                    &request_id,
                    Some(&mut emitter),
                ),
            ) => Some(res),
        };
        if let Some(started) = outcome {
            match started {
                Ok(Ok(_)) => {}
                Ok(Err(error)) => {
                    let stage =
                        TriageStage::parse(&session.stage).unwrap_or(TriageStage::Interview);
                    emit_terminal(&mut emitter, &request_id, stage, &error).await;
                }
                Err(_) => {
                    let stage =
                        TriageStage::parse(&session.stage).unwrap_or(TriageStage::Interview);
                    let error = TriageError::new(
                        TriageErrorCode::TurnTimeout,
                        "the turn exceeded the wall clock",
                    );
                    emit_terminal(&mut emitter, &request_id, stage, &error).await;
                }
            }
        }
    });
    let mut response = Response::new(body);
    let headers = response.headers_mut();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/event-stream"),
    );
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.insert("x-accel-buffering", HeaderValue::from_static("no"));
    response
}

async fn run_turn(
    state: &ApiState,
    principal: &Principal,
    session: &SessionRecord,
    request: &MessageRequest,
    log_paste: Option<&str>,
    request_id: &str,
    mut sink: Option<&mut TurnEmitter>,
) -> Result<TurnResponse, TriageError> {
    let turn_started = std::time::Instant::now();
    // Hold the span open for the whole turn. Ending it early would report a near-zero
    // duration and hide router/retrieval/model latency from the trace.
    let mut turn_span = if state.telemetry_active {
        let tracer = opentelemetry::global::tracer("triage-engine");
        Some(tracer.start("triage.turn"))
    } else {
        None
    };
    // Build parent Context from a fresh Context::new() so pooled Tokio workers never inherit
    // unrelated ambient thread-local trace contexts.
    let parent_cx = turn_span.as_ref().map(|span| {
        opentelemetry::Context::new().with_remote_span_context(span.span_context().clone())
    });
    let trace_id = turn_span.as_ref().and_then(|span| {
        let context = span.span_context();
        if context.is_valid() {
            Some(context.trace_id().to_string())
        } else {
            None
        }
    });

    let result: Result<TurnResponse, TriageError> = async {
        let turn_started = std::time::Instant::now();
        let machine = StateMachine::default();
        let router = state.router();
        let retrieval = state.retrieval_service();
        let mut triage = triage_state(session)?;
        let previous_stage = triage.stage;
        let turn_index = triage.turn_count;
        let now = Utc::now();
        let scrubbed_request = scrub_secrets(&request.content);
        let mut content = scrubbed_request.clone();
        let paste_error_codes = if let Some(paste) = log_paste {
            content.push('\n');
            content.push_str(paste);
            triage.slots.has_log_paste = true;
            crate::state::router::extract_error_codes(&scrub_secrets(paste))
        } else {
            Vec::new()
        };
        let router_started = std::time::Instant::now();
        let mut router_span = parent_cx.as_ref().map(|cx| {
            opentelemetry::global::tracer("triage-engine").start_with_context("triage.router", cx)
        });
        // P0-7: Classify only the user's message text (never raw `log_paste` which routinely
        // contains `UPDATE S_ORDER`, `commit`, or `ssh` trace lines) so benign logs do not
        // trigger false-positive `ZERO_DB_REFUSAL`.
        let mut decision = match router
            .classify(&RouterRequest {
                stage: triage.stage,
                turn_index,
                message: &scrubbed_request,
                slots: &triage.slots,
            })
            .await
        {
            Ok(decision) => decision,
            Err(err) => {
                let elapsed =
                    u64::try_from(router_started.elapsed().as_millis()).unwrap_or(u64::MAX);
                finish_child_span_error(&mut router_span, &err, elapsed);
                return Err(err);
            }
        };
        // OWASP LLM01: Keep `ExecutionRequest` (`ZERO_DB_REFUSAL`) skipped on `log_paste` so
        // benign SQL/SSH traces do not false-positive, but deterministically refuse prompt
        // injection markers embedded in `log_paste` before retrieval or LLM invocation.
        if decision.refusal.is_none()
            && log_paste.is_some_and(crate::state::router::contains_injection_marker)
        {
            decision.refusal = Some(crate::state::RefusalKind::Injection);
        }
        for code in paste_error_codes {
            if decision.error_codes.len() < crate::state::router::MAX_ERROR_CODES
                && !decision.error_codes.contains(&code)
            {
                decision.error_codes.push(code);
            }
        }
        if log_paste.is_some() {
            decision.patch.has_log_paste = true;
        }
        let is_kanban_context = principal.role.is_admin()
            && log_paste.is_some_and(crate::state::router::is_kanban_card_context);
        if decision.refusal.is_none()
            && triage.stage == TriageStage::Interview
            && is_kanban_context
            && decision.patch.environment.is_none()
            && triage.slots.environment.is_none()
        {
            decision.patch.environment = Some(crate::state::Environment::Prod);
        }
        if let Some(mut span) = router_span.take() {
            let refusal_label = decision.refusal.map(|r| match r {
                crate::state::RefusalKind::Injection => "injection",
                crate::state::RefusalKind::ExecutionRequest => "execution_request",
            });
            attach_span_attributes(
                &mut span,
                crate::telemetry::router_span_attributes(
                    triage.stage.as_str(),
                    refusal_label,
                    u64::try_from(router_started.elapsed().as_millis()).unwrap_or(u64::MAX),
                ),
            );
            span.end();
        }

        let mut citations: Vec<crate::state::Citation> = Vec::new();
        let mut prompt_chunks: Vec<PromptChunk> = Vec::new();
        let mut evidence_trail = sop_core::TurnEvidenceTrail::default();
        let mut confirmed_analysis_excerpt: Option<String> = None;
        let mut retrieval_status: Option<String> = None;
        let mut prior_topic: Option<TopicIdentity> = None;
        let mut prior_was_error_boundary = false;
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
                TriageStage::Interview | TriageStage::Analyze => {
                    let mut next_slots = triage.slots.clone();
                    next_slots.apply(&decision.patch);
                    if triage.stage == TriageStage::Interview
                        && crate::state::router::is_obvious_non_ncx_oos(&scrubbed_request)
                    {
                        // Refuse obvious non-NCX HR/GA/office-IT questions immediately without
                        // mutating `triage.slots` so Turn 1 OOS never pollutes Turn 2 retrieval.
                        retrieval_status = Some("no_sop_match".to_string());
                        reply = "Tidak ada SOP aktif MO NCX yang cocok untuk topik di luar operasional Siebel/NCX (seperti HR, cuti, reimburse, atau fasilitas kantor). Jika Anda memiliki kendala operasional Siebel/NCX, silakan sampaikan segmen (EBIS/WIBS/RETAIL/GENERAL) dan gejalanya.".to_string();
                    } else {
                        machine.apply(&mut triage, StageSignal::SlotUpdate { slots: next_slots })?;
                        if triage.stage == TriageStage::Interview {
                            reply = missing_prompt(&triage);
                        } else {
                            // Slots are complete (either already in ANALYZE or just transitioned
                            // from INTERVIEW -> ANALYZE): immediately run SOP retrieval on this
                            // exact turn without forcing an extra "ketik lanjut" turn.
                            let retrieval_query = build_retrieval_query(&triage.slots, &content);
                            let retrieval_started = std::time::Instant::now();
                            let mut retrieval_span = parent_cx.as_ref().map(|cx| {
                                opentelemetry::global::tracer("triage-engine")
                                    .start_with_context("retrieval.hybrid", cx)
                            });
                            match retrieval
                                .for_turn(TurnQuery {
                                    principal,
                                    query: &retrieval_query,
                                    segment: triage.slots.segment,
                                    source_type: None,
                                    include_inactive: false,
                                    top_k: DEFAULT_TURN_TOP_K,
                                    session_id: Some(session.session_id),
                                    now,
                                })
                                .await
                            {
                                Ok(outcome) => {
                                    if let Some(mut span) = retrieval_span.take() {
                                        let status = if outcome.is_match() {
                                            "matched"
                                        } else {
                                            "no_sop_match"
                                        };
                                        attach_span_attributes(
                                            &mut span,
                                            crate::telemetry::retrieval_span_attributes(
                                                status,
                                                outcome.citations.len(),
                                                u64::try_from(
                                                    retrieval_started.elapsed().as_millis(),
                                                )
                                                .unwrap_or(u64::MAX),
                                            ),
                                        );
                                        span.end();
                                    }
                                    machine.apply(
                                        &mut triage,
                                        StageSignal::RetrievalDone {
                                            matched: outcome.is_match(),
                                            citations: outcome.citations.clone(),
                                            gap: outcome.recorded_gap.clone(),
                                        },
                                    )?;
                                    citations = triage.citations.clone();
                                    prompt_chunks = outcome.prompt_chunks.clone();
                                    evidence_trail = outcome.evidence_trail.clone();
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
                                        "Tidak ada SOP yang cocok; saya siapkan handover note."
                                            .to_string()
                                    };
                                }
                                Err(err) => {
                                    // H4: Persist a hard retrieval-error retry boundary with HTTP 200
                                    // and non-VERDICT stage (blocking generation and stale confirm).
                                    let elapsed =
                                        u64::try_from(retrieval_started.elapsed().as_millis())
                                            .unwrap_or(u64::MAX);
                                    finish_child_span_error(&mut retrieval_span, &err, elapsed);
                                    citations = Vec::new();
                                    prompt_chunks = Vec::new();
                                    confirmed_analysis_excerpt = None;
                                    triage.citations = Vec::new();
                                    triage.pending_gap = None;
                                    retrieval_status = Some("error".to_string());
                                    tracing::warn!(
                                        session_id = %session.session_id,
                                        error_code = err.code.as_str(),
                                        "ANALYZE retrieval failed; persisted error retry boundary"
                                    );
                                    reply = "Pencarian SOP sementara gagal. Mohon ulangi pertanyaan Anda setelah layanan pencarian pulih; analisis lama tidak digunakan.".to_string();
                                }
                            }
                        }
                    }
                }
                TriageStage::Confirm => {
                    // Read the analysis stored on the last ANALYZE turn instead of querying
                    // again: a second for_turn() would upsert sop_gaps and double-count.
                    let analysis_snapshot = stored_analysis(state, session.session_id)
                        .await?
                        .ok_or_else(|| {
                            TriageError::new(
                                TriageErrorCode::StageConflict,
                                "there is no stored analysis to confirm",
                            )
                            .with_details(json!({ "reason": "NO_PENDING_ANALYSIS" }))
                        })?;
                    let decision_value = decision.confirmation.unwrap_or(Confirmation::Ambiguous);
                    prior_topic = analysis_snapshot
                        .citations
                        .first()
                        .map(TopicIdentity::from_citation);
                    let prior_failed =
                        matches!(analysis_snapshot.status.as_str(), "error" | "stale_version");
                    prior_was_error_boundary |= prior_failed;
                    if prior_failed
                        && !(decision_value == Confirmation::Ambiguous
                            && is_substantive_confirm_followup(&scrubbed_request))
                    {
                        // H4/H6: Hard retrieval-error / stale-version boundary — never confirm
                        // stale prior analysis; require a fresh search first.
                        citations = Vec::new();
                        prompt_chunks = Vec::new();
                        confirmed_analysis_excerpt = None;
                        retrieval_status = Some(analysis_snapshot.status.clone());
                        reply = if analysis_snapshot.status == "stale_version" {
                            "Versi dokumen SOP yang dirujuk sebelumnya sudah berubah atau diarsipkan. Mohon kirim ulang pertanyaan Anda agar analisis diperbarui memakai versi SOP aktif terbaru sebelum konfirmasi.".to_string()
                        } else {
                            "Pencarian SOP sebelumnya gagal sehingga belum ada analisis valid untuk dikonfirmasi. Mohon kirim ulang pertanyaan atau detail insiden Anda setelah layanan pencarian pulih.".to_string()
                        };
                    } else if decision_value == Confirmation::Ambiguous
                        && is_substantive_confirm_followup(&scrubbed_request)
                    {
                        if !prior_failed {
                            let matched = analysis_snapshot.gap.is_none();
                            machine.apply(
                                &mut triage,
                                StageSignal::RetrievalDone {
                                    matched,
                                    citations: analysis_snapshot.citations.clone(),
                                    gap: analysis_snapshot.gap.clone(),
                                },
                            )?;
                            confirmed_analysis_excerpt = Some(analysis_snapshot.content.clone());
                        }
                        // Substantive follow-up question while in CONFIRM (e.g. "bukannya buat
                        // quote dulu?"): stay in CONFIRM without incrementing
                        // `ambiguous_confirmations`, retrieve fresh SOP chunks for the question,
                        // and let the LLM answer naturally from grounded SOP context.
                        let followup_query = build_followup_retrieval_query(&content);
                        match retrieval
                            .for_turn(TurnQuery {
                                principal,
                                query: &followup_query,
                                segment: triage.slots.segment,
                                source_type: None,
                                include_inactive: false,
                                top_k: DEFAULT_TURN_TOP_K,
                                session_id: Some(session.session_id),
                                now,
                            })
                            .await
                        {
                            Ok(outcome) => {
                                if outcome.is_match() {
                                    citations = outcome.citations.clone();
                                    prompt_chunks = outcome.prompt_chunks.clone();
                                    evidence_trail = outcome.evidence_trail.clone();
                                    triage.pending_gap = None;
                                    retrieval_status = Some("matched".to_string());
                                } else {
                                    citations = Vec::new();
                                    prompt_chunks = Vec::new();
                                    confirmed_analysis_excerpt = None;
                                    triage.pending_gap = outcome.recorded_gap.clone();
                                    retrieval_status = Some("no_sop_match".to_string());
                                }
                            }
                            Err(err) => {
                                citations = Vec::new();
                                prompt_chunks = Vec::new();
                                confirmed_analysis_excerpt = None;
                                retrieval_status = Some("error".to_string());
                                tracing::warn!(
                                    session_id = %session.session_id,
                                    error_code = err.code.as_str(),
                                    "CONFIRM follow-up retrieval failed; cleared stale citations"
                                );
                            }
                        }
                        reply = if !prompt_chunks.is_empty() {
                            format!(
                                "Ditemukan {} referensi SOP terkait pertanyaan lanjutan Anda. Konfirmasi apakah analisis ini sesuai.",
                                citations.len()
                            )
                        } else if retrieval_status.as_deref() == Some("no_sop_match") {
                            "Tidak ada SOP yang cocok untuk pertanyaan lanjutan tersebut; saya siapkan handover note.".to_string()
                        } else if retrieval_status.as_deref() == Some("error") {
                            "Pencarian SOP sementara gagal. Mohon ulangi pertanyaan Anda setelah layanan pencarian pulih; analisis lama tidak digunakan.".to_string()
                        } else {
                            "Silakan tinjau kembali referensi SOP di atas dan konfirmasi apakah analisis sudah sesuai.".to_string()
                        };
                    } else {
                        // H6: Before confirming a grounded snapshot into VERDICT/handover, re-validate
                        // that every cited SOP version is still active and not archived (fail-closed
                        // if the authoritative document record is missing/unavailable).
                        let mut stale_version_detected = false;
                        if decision_value == Confirmation::Yes
                            && !analysis_snapshot.citations.is_empty()
                        {
                            for cit in &analysis_snapshot.citations {
                                let cited_ver =
                                    i32::try_from(cit.doc_version.get()).unwrap_or(0);
                                match state.documents.get(&cit.doc_id).await? {
                                    Some(doc)
                                        if !doc.is_archived && doc.active_version == cited_ver => {}
                                    other => {
                                        stale_version_detected = true;
                                        tracing::warn!(
                                            session_id = %session.session_id,
                                            doc_id = %cit.doc_id,
                                            cited_version = cited_ver,
                                            active_version = other.as_ref().map(|d| d.active_version),
                                            archived = other.as_ref().map(|d| d.is_archived),
                                            "blocking CONFIRM->VERDICT because cited SOP version changed or is unavailable"
                                        );
                                        break;
                                    }
                                }
                            }
                        }
                        if stale_version_detected {
                            citations = Vec::new();
                            prompt_chunks = Vec::new();
                            confirmed_analysis_excerpt = None;
                            triage.pending_gap = None;
                            retrieval_status = Some("stale_version".to_string());
                            reply = "Versi dokumen SOP yang dirujuk sebelumnya sudah berubah atau diarsipkan. Mohon kirim ulang pertanyaan Anda agar analisis diperbarui memakai versi SOP aktif terbaru sebelum konfirmasi.".to_string();
                        } else {
                            let matched = analysis_snapshot.gap.is_none();
                            machine.apply(
                                &mut triage,
                                StageSignal::RetrievalDone {
                                    matched,
                                    citations: analysis_snapshot.citations.clone(),
                                    gap: analysis_snapshot.gap.clone(),
                                },
                            )?;
                            citations = triage.citations.clone();
                            confirmed_analysis_excerpt = Some(analysis_snapshot.content.clone());
                            retrieval_status = Some(analysis_snapshot.status.clone());
                            let analysis = if matched {
                                ConfirmedAnalysis::grounded(citations.clone(), turn_index)?
                            } else {
                                let gap = analysis_snapshot.gap.clone().ok_or_else(|| {
                                    TriageError::new(
                                        TriageErrorCode::Internal,
                                        "a no-SOP-match turn must carry the recorded gap",
                                    )
                                })?;
                                ConfirmedAnalysis::no_sop_match(gap, turn_index)
                            };
                            machine.confirm_analysis(&mut triage, analysis)?;
                            machine.apply(
                                &mut triage,
                                StageSignal::Confirmation {
                                    decision: decision_value,
                                },
                            )?;
                            reply = if triage.stage == TriageStage::Verdict {
                                verdict_reply(&triage)
                            } else if triage.stage == TriageStage::Interview
                                && decision_value == Confirmation::No
                            {
                                // P0-6: Preserve any inline correction clause sent with `Confirmation::No`
                                // (e.g. "Belum sesuai, errornya SBL-EAI-04117 di EAIObjMgr_enu").
                                let remainder = strip_refusal_prefix(&scrubbed_request);
                                if !remainder.is_empty() {
                                    let correction = crate::state::StructuredRouter::classify(
                                        &crate::state::HeuristicRouter,
                                        &RouterRequest {
                                            stage: TriageStage::Interview,
                                            turn_index,
                                            message: &remainder,
                                        slots: &triage.slots,
                                    },
                                )
                                .await?;
                                if correction.refusal.is_none() {
                                    let mut updated_slots = triage.slots.clone();
                                    updated_slots.apply(&correction.patch);
                                    if updated_slots != triage.slots {
                                        machine.apply(
                                            &mut triage,
                                            StageSignal::SlotUpdate {
                                                slots: updated_slots,
                                            },
                                        )?;
                                    }
                                }
                            }
                            if triage.stage == TriageStage::Analyze {
                                // Immediately run fresh retrieval for the corrected topic instead
                                // of returning an empty ANALYZE prompt that forces an extra turn.
                                let mut correction_text = remainder.clone();
                                if let Some(paste) = log_paste {
                                    if !correction_text.is_empty() {
                                        correction_text.push('\n');
                                    }
                                    correction_text.push_str(paste);
                                }
                                let correction_query =
                                    build_followup_retrieval_query(&correction_text);
                                let retrieval_started = std::time::Instant::now();
                                let mut retrieval_span = parent_cx.as_ref().map(|cx| {
                                    opentelemetry::global::tracer("triage-engine")
                                        .start_with_context("retrieval.hybrid", cx)
                                });
                                match retrieval
                                    .for_turn(TurnQuery {
                                        principal,
                                        query: &correction_query,
                                        segment: triage.slots.segment,
                                        source_type: None,
                                        include_inactive: false,
                                        top_k: DEFAULT_TURN_TOP_K,
                                        session_id: Some(session.session_id),
                                        now,
                                    })
                                    .await
                                {
                                    Ok(outcome) => {
                                        if let Some(mut span) = retrieval_span.take() {
                                            let status = if outcome.is_match() {
                                                "matched"
                                            } else {
                                                "no_sop_match"
                                            };
                                            attach_span_attributes(
                                                &mut span,
                                                crate::telemetry::retrieval_span_attributes(
                                                    status,
                                                    outcome.citations.len(),
                                                    u64::try_from(
                                                        retrieval_started.elapsed().as_millis(),
                                                    )
                                                    .unwrap_or(u64::MAX),
                                                ),
                                            );
                                            span.end();
                                        }
                                        machine.apply(
                                            &mut triage,
                                            StageSignal::RetrievalDone {
                                                matched: outcome.is_match(),
                                                citations: outcome.citations.clone(),
                                                gap: outcome.recorded_gap.clone(),
                                            },
                                        )?;
                                        citations = triage.citations.clone();
                                        prompt_chunks = outcome.prompt_chunks.clone();
                                        evidence_trail = outcome.evidence_trail.clone();
                                        retrieval_status = Some(
                                            if outcome.is_match() {
                                                "matched"
                                            } else {
                                                "no_sop_match"
                                            }
                                            .to_string(),
                                        );
                                        if outcome.is_match() {
                                            format!(
                                                "Ditemukan {} referensi SOP untuk topik koreksi Anda. Konfirmasi apakah analisis ini sesuai.",
                                                citations.len()
                                            )
                                        } else {
                                            "Tidak ada SOP yang cocok untuk topik koreksi tersebut; saya siapkan handover note.".to_string()
                                        }
                                    }
                                    Err(err) => {
                                        // H4: Persist a hard retrieval-error retry boundary instead
                                        // of returning Err before persisting, so stale topic A can
                                        // never be silently confirmed on the next "yes".
                                        let elapsed = u64::try_from(
                                            retrieval_started.elapsed().as_millis(),
                                        )
                                        .unwrap_or(u64::MAX);
                                        finish_child_span_error(
                                            &mut retrieval_span,
                                            &err,
                                            elapsed,
                                        );
                                        citations = Vec::new();
                                        prompt_chunks = Vec::new();
                                        confirmed_analysis_excerpt = None;
                                        triage.citations = Vec::new();
                                        triage.pending_gap = None;
                                        retrieval_status = Some("error".to_string());
                                        tracing::warn!(
                                            session_id = %session.session_id,
                                            error_code = err.code.as_str(),
                                            "negative correction retrieval failed; persisted error retry boundary"
                                        );
                                        "Pencarian SOP sementara gagal. Mohon ulangi pertanyaan Anda setelah layanan pencarian pulih; analisis lama tidak digunakan.".to_string()
                                    }
                                }
                            } else {
                                "Baik, analisa sebelumnya dibatalkan. Mohon jelaskan kembali gejala atau kode error spesifik yang dialami.".to_string()
                            }
                        } else {
                            "Konfirmasi belum jelas; mohon jawab ya atau tidak.".to_string()
                        };
                        }
                    }
                }
                TriageStage::Verdict => {
                    machine.apply(&mut triage, StageSignal::FollowUp)?;
                    // Retrieve fresh SOP chunks for follow-up questions (e.g. "bukannya buat
                    // quote dulu?") so small local models answer from grounded SOP context
                    // instead of receiving an empty chunk list and echoing system prompt tags.
                    let followup_query = build_followup_retrieval_query(&content);
                    match retrieval
                        .for_turn(TurnQuery {
                            principal,
                            query: &followup_query,
                            segment: triage.slots.segment,
                            source_type: None,
                            include_inactive: false,
                            top_k: DEFAULT_TURN_TOP_K,
                            session_id: Some(session.session_id),
                            now,
                        })
                        .await
                    {
                        Ok(outcome) => {
                            if outcome.is_match() {
                                citations = outcome.citations.clone();
                                prompt_chunks = outcome.prompt_chunks.clone();
                                evidence_trail = outcome.evidence_trail.clone();
                                triage.pending_gap = None;
                                retrieval_status = Some("matched".to_string());
                            } else {
                                citations = Vec::new();
                                prompt_chunks = Vec::new();
                                confirmed_analysis_excerpt = None;
                                triage.pending_gap = outcome.recorded_gap.clone();
                                retrieval_status = Some("no_sop_match".to_string());
                            }
                        }
                        Err(err) => {
                            citations = Vec::new();
                            prompt_chunks = Vec::new();
                            confirmed_analysis_excerpt = None;
                            retrieval_status = Some("error".to_string());
                            tracing::warn!(
                                session_id = %session.session_id,
                                error_code = err.code.as_str(),
                                "VERDICT follow-up retrieval failed; cleared stale citations"
                            );
                        }
                    }
                    reply = if retrieval_status.as_deref() == Some("no_sop_match") {
                        "Tidak ada SOP yang cocok untuk pertanyaan lanjutan tersebut; saya siapkan handover note.".to_string()
                    } else if retrieval_status.as_deref() == Some("error") {
                        "Pencarian SOP sementara gagal. Mohon coba lagi setelah layanan pencarian pulih.".to_string()
                    } else {
                        verdict_reply(&triage)
                    };
                }
            }
        }
        // H2: Select evidence ONCE under the configured prompt budget BEFORE emitting SSE
        // citations, running the generator, running the verifier, or persisting JSONB so all
        // layers agree on the exact included chunks, hashes, and truncation flags.
        let mut hits: Vec<CitationHit> = Vec::new();
        if !prompt_chunks.is_empty() {
            let cfg = state.agent_config();
            let (included_slices, excluded_indices) =
                crate::agent::agent_loop::select_shared_evidence_slices(
                    &prompt_chunks,
                    cfg.max_sop_chunk_prompt_chars,
                    cfg.max_sop_total_prompt_chars,
                    crate::agent::verifier::MAX_VERIFIER_CHUNKS,
                    sop_core::EvidenceTruncationReason::GeneratorChunkCap,
                    sop_core::EvidenceTruncationReason::GeneratorTotalBudget,
                );
            let mut selected_prompt_chunks = Vec::with_capacity(included_slices.len());
            let mut selected_citations = Vec::with_capacity(included_slices.len());
            let mut prompt_records = Vec::with_capacity(prompt_chunks.len());
            let mut final_citation_records = Vec::with_capacity(included_slices.len());

            for slice in &included_slices {
                let chunk = &prompt_chunks[slice.chunk_index];
                selected_prompt_chunks.push(chunk.clone());
                let (doc_version, source_filename, section_heading) =
                    crate::agent::agent_loop::resolve_citation_metadata(chunk, &citations);
                let scrubbed_full = scrub_secrets(&chunk.content);
                let (visible_span, _core_sha, span_truncated) =
                    sop_core::visible_slice_audit_for_existing(&scrubbed_full, &slice.visible_core);
                let truncated = slice.truncated || span_truncated;
                prompt_records.push(sop_core::EvidenceRecord {
                    stage: sop_core::EvidenceStage::PromptIncludedChunks,
                    doc_id: chunk.doc_id.clone(),
                    doc_version,
                    chunk_id: chunk.chunk_id.clone(),
                    content_sha256: chunk.content_sha256.clone(),
                    source_filename: source_filename.clone(),
                    section_heading: section_heading.clone(),
                    source_span: None,
                    visible_span: Some(visible_span),
                    visible_evidence_sha256: Some(slice.visible_evidence_sha256.clone()),
                    truncated,
                    truncation_reason: slice.truncation_reason,
                    exclusion_reason: None,
                });
                final_citation_records.push(sop_core::EvidenceRecord {
                    stage: sop_core::EvidenceStage::FinalCitations,
                    doc_id: chunk.doc_id.clone(),
                    doc_version,
                    chunk_id: chunk.chunk_id.clone(),
                    content_sha256: chunk.content_sha256.clone(),
                    source_filename,
                    section_heading,
                    source_span: None,
                    visible_span: Some(visible_span),
                    visible_evidence_sha256: Some(slice.visible_evidence_sha256.clone()),
                    truncated,
                    truncation_reason: slice.truncation_reason,
                    exclusion_reason: None,
                });
                if let Some(cit) = citations
                    .iter()
                    .find(|c| c.chunk_id.as_deref() == Some(chunk.chunk_id.as_str()))
                    .or_else(|| {
                        let mut legacy = citations.iter().filter(|c| {
                            c.chunk_id.is_none()
                                && c.doc_id == chunk.doc_id
                                && c.doc_version.get() == chunk.doc_version
                        });
                        let first = legacy.next();
                        if legacy.next().is_none() {
                            first
                        } else {
                            None
                        }
                    })
                {
                    selected_citations.push(cit.clone());
                    let mut hit = CitationHit::from(cit);
                    hit.visible_evidence_sha256 = Some(slice.visible_evidence_sha256.clone());
                    hit.truncated = Some(truncated);
                    hits.push(hit);
                }
            }
            for (idx, reason) in excluded_indices {
                let chunk = &prompt_chunks[idx];
                let (doc_version, source_filename, section_heading) =
                    crate::agent::agent_loop::resolve_citation_metadata(chunk, &citations);
                prompt_records.push(sop_core::EvidenceRecord {
                    stage: sop_core::EvidenceStage::PromptIncludedChunks,
                    doc_id: chunk.doc_id.clone(),
                    doc_version,
                    chunk_id: chunk.chunk_id.clone(),
                    content_sha256: chunk.content_sha256.clone(),
                    source_filename,
                    section_heading,
                    source_span: None,
                    visible_span: None,
                    visible_evidence_sha256: None,
                    truncated: false,
                    truncation_reason: None,
                    exclusion_reason: Some(reason),
                });
            }
            prompt_chunks = selected_prompt_chunks;
            citations = selected_citations;
            triage.citations = citations.clone();
            evidence_trail.prompt_included_chunks = prompt_records;
            evidence_trail.final_citations = final_citation_records;
        } else {
            hits = citations.iter().map(CitationHit::from).collect::<Vec<_>>();
            evidence_trail.final_citations = citations
                .iter()
                .map(|c| sop_core::EvidenceRecord {
                    stage: sop_core::EvidenceStage::FinalCitations,
                    doc_id: c.doc_id.clone(),
                    doc_version: c.doc_version,
                    chunk_id: c.chunk_id.clone().unwrap_or_default(),
                    content_sha256: c.content_sha256.clone(),
                    source_filename: scrub_secrets(&c.source_filename),
                    section_heading: scrub_secrets(&c.section_heading),
                    source_span: None,
                    visible_span: None,
                    visible_evidence_sha256: None,
                    truncated: false,
                    truncation_reason: None,
                    exclusion_reason: None,
                })
                .collect();
        }
        // H5: Detect topic shift (doc_id, version, chunk_id, or section_heading) and reset
        // persistent digest, excerpts, and stale slots.component BEFORE emitting SSE Slots,
        // querying temporal provenance, or checking skip_llm — even when no model is attached.
        let mut persisted_session_tokens: i64 = session.session_tokens.max(0);
        let mut persisted_session_digest: Option<serde_json::Value> =
            session.session_digest.clone();
        if session.turn_count > 0 && !prompt_chunks.is_empty() && prior_topic.is_none() {
            if let Some(prev) = stored_analysis(state, session.session_id).await? {
                if matches!(prev.status.as_str(), "error" | "stale_version") {
                    prior_was_error_boundary = true;
                } else {
                    prior_topic = prev.citations.first().map(TopicIdentity::from_citation);
                }
            }
        }
        let current_topic = citations.first().map(TopicIdentity::from_citation);
        let topic_doc_shifted =
            prior_topic.is_some() && current_topic.is_some() && prior_topic != current_topic;
        let fresh_topic_retrieval = topic_doc_shifted && !prompt_chunks.is_empty();
        // H5 (D6): Clear persisted digest & stale slots at error/stale_version boundaries (and
        // on the first recovery turn after an error boundary when `prior_topic` was lost) so
        // Topic A's digest can never survive an error on Topic B.
        let boundary_topic_reset = matches!(
            retrieval_status.as_deref(),
            Some("error") | Some("stale_version")
        ) || prior_was_error_boundary
            || (prior_topic.is_some() && retrieval_status.as_deref() == Some("no_sop_match"));
        if fresh_topic_retrieval || boundary_topic_reset {
            persisted_session_digest = None;
            confirmed_analysis_excerpt = None;
            triage.slots.component = decision.patch.component.clone();
            if fresh_topic_retrieval {
                triage.slots.symptom = decision
                    .patch
                    .symptom
                    .clone()
                    .or_else(|| Some(scrubbed_request.clone()));
            }
        }
        // Stage, slots, and retrieval citations are known before the model runs, so a streaming
        // client receives them immediately (showing cited SOP cards while CPU/GPU LLM decodes);
        // the refusal path below still never calls the model or the loop.
        let mut citations_emitted = false;
        if let Some(emitter) = sink.as_deref_mut() {
            let missing = triage
                .missing_slots()
                .into_iter()
                .map(|slot| slot.as_str().to_string())
                .collect::<Vec<_>>();
            emitter
                .emit(SseEvent::Stage(StageEvent {
                    stage: triage.stage,
                    previous_stage,
                    fast_path: triage.fast_path,
                    turn_index,
                }))
                .await;
            emitter
                .emit(SseEvent::Slots(SlotsEvent {
                    slots: serde_json::to_value(&triage.slots).unwrap_or(json!({})),
                    missing,
                }))
                .await;
            if let Some(status) = &retrieval_status {
                emitter
                    .emit(SseEvent::Citations(CitationsEvent {
                        status: status.clone(),
                        hits: hits.clone(),
                    }))
                    .await;
                citations_emitted = true;
            }
        }
        // A refusal, an incomplete INTERVIEW slot check, the INTERVIEW->ANALYZE handoff, an
        // ambiguous CONFIRM reply with no fresh retrieval, or a deterministic NO_SOP_MATCH
        // abstention is answered without invoking the LLM so replies are instant (<50ms),
        // never hallucinate procedures, and never echo internal prompt tags.
        let mut tokens_streamed = false;
        let mut verification_outcome: Option<crate::agent::VerificationOutcome> = None;
        let initial_session_tokens = u32::try_from(persisted_session_tokens).unwrap_or(u32::MAX);
        let initial_session_digest: Option<SessionDigest> =
            persisted_session_digest.as_ref().and_then(|raw| {
                match serde_json::from_value(raw.clone()) {
                    Ok(digest) => Some(digest),
                    Err(err) => {
                        tracing::warn!(
                            session_id = %session.session_id,
                            error = %err,
                            "ignoring malformed persisted session_digest"
                        );
                        None
                    }
                }
            });
        let skip_llm = triage.stage == TriageStage::Interview
            || matches!(
                retrieval_status.as_deref(),
                Some("error") | Some("stale_version")
            )
            || (triage.stage == TriageStage::Analyze && prompt_chunks.is_empty())
            || (previous_stage == TriageStage::Confirm
                && triage.stage == TriageStage::Confirm
                && prompt_chunks.is_empty()
                && !is_kanban_context)
            || (state.agent_config().short_circuit_no_sop_match
                && !is_kanban_context
                && ((matches!(triage.stage, TriageStage::Confirm | TriageStage::Verdict)
                    && retrieval_status.as_deref() == Some("no_sop_match"))
                    || (previous_stage == TriageStage::Confirm
                        && triage.stage == TriageStage::Verdict)));
        if decision.refusal.is_none() && !skip_llm && state.model().is_some() {
            let verifier = state.grounding_verifier();
            let should_verify = verifier.is_some()
                && ((matches!(triage.stage, TriageStage::Confirm | TriageStage::Verdict)
                    && !prompt_chunks.is_empty())
                    || (previous_stage == TriageStage::Confirm
                        && triage.stage == TriageStage::Verdict
                        && triage.verdict_kind == Some(VerdictKind::Grounded)
                        && !citations.is_empty()));
            let verifier_chunks = if should_verify {
                prompt_chunks.clone()
            } else {
                Vec::new()
            };
            let temporal_provenance = if matches!(
                previous_stage,
                TriageStage::Interview | TriageStage::Analyze | TriageStage::Verdict
            ) || triage.stage == TriageStage::Verdict
            {
                    let seg = triage
                        .slots
                        .segment
                        .unwrap_or(sop_core::SopSegment::General);
                    let error_code_hint =
                        sop_memory_rag::tokens::extract_strict_tokens(&scrubbed_request)
                            .domain_ids
                            .into_iter()
                            .next();
                    let provenance_hint = triage
                        .slots
                        .component
                        .as_deref()
                        .or(error_code_hint.as_deref())
                        .or_else(|| citations.first().map(|c| c.doc_id.as_str()));
                    state
                        .temporal_memory
                        .prompt_provenance_lines(seg, provenance_hint, now)
                        .await
                } else {
                    Vec::new()
                };
            let input = TurnInput {
                // The paste is framed separately by the loop; repeating it inside the free-text
                // message would send the same untrusted data twice.
                user_message: scrubbed_request.clone(),
                log_paste: log_paste.map(|paste| paste.to_string()),
                chunks: prompt_chunks.clone(),
                temporal_provenance,
                slots: triage.slots.clone(),
                stage: triage.stage,
                citations: citations.clone(),
                is_kanban_context,
            };
            let llm_started = std::time::Instant::now();
            let mut llm_span = parent_cx.as_ref().map(|cx| {
                opentelemetry::global::tracer("triage-engine")
                    .start_with_context("llm.completion", cx)
            });
            // H1/C1: When Self-RAG verification applies, buffer the entire reply (sink = None)
            // before SSE emission; otherwise stream incrementally through `EmitterTokenSink`,
            // which buffers sentence-by-sentence and runs `claims_direct_execution` before
            // emitting each approved segment.
            let stream_sink: Option<&mut TurnEmitter> = if should_verify {
                None
            } else {
                sink.as_deref_mut()
            };
            // Disable MCP tool schemas on Kanban turns (unless admin tools are later explicitly
            // enabled), on any untrusted `log_paste` turn (preventing indirect injection from
            // invoking tools), and on INTERVIEW/VERDICT or strongly-grounded CONFIRM turns.
            // Allow selective read-only dynamic tools when CONFIRM has weak retrieval (<= 1 hit)
            // and no untrusted log_paste so the agent can refine SOP/memory lookup.
            let tools_disabled = is_kanban_context
                || input.log_paste.is_some()
                || triage.stage == TriageStage::Interview
                || triage.stage == TriageStage::Verdict
                || (triage.stage == TriageStage::Analyze && input.chunks.is_empty())
                || (triage.stage == TriageStage::Confirm && input.chunks.len() > 1);
            let scoped_session_digest = if fresh_topic_retrieval || boundary_topic_reset {
                None
            } else {
                initial_session_digest
            };
            let (outcome, streamed) = match run_agent_turn(
                state,
                principal,
                AgentTurnContext {
                    session_id: session.session_id,
                    triage: &triage,
                    tools_disabled,
                    fresh_topic_retrieval,
                    current_topic,
                    elapsed: turn_started.elapsed(),
                    initial_session_tokens,
                    initial_session_digest: scoped_session_digest,
                },
                input,
                stream_sink,
            )
            .await
            {
                Ok(result) => result,
                Err(err) => {
                    let elapsed =
                        u64::try_from(llm_started.elapsed().as_millis()).unwrap_or(u64::MAX);
                    finish_child_span_error(&mut llm_span, &err, elapsed);
                    return Err(err);
                }
            };
            if let Some(mut span) = llm_span.take() {
                attach_span_attributes(
                    &mut span,
                    crate::telemetry::llm_completion_attributes(
                        &outcome.provider_id,
                        outcome.usage,
                        outcome.ttft_ms,
                        u64::try_from(llm_started.elapsed().as_millis()).unwrap_or(u64::MAX),
                        outcome.steps,
                    ),
                );
                span.end();
            }
            tokens_streamed = streamed;
            persisted_session_tokens =
                persisted_session_tokens.max(i64::from(outcome.session_tokens));
            if let Some(digest) = &outcome.session_digest {
                if let Ok(serialized) = serde_json::to_value(digest) {
                    persisted_session_digest = Some(serialized);
                }
            }
            reply = outcome.reply;

            if should_verify {
                if let Some(verifier) = verifier {
                    let mut verifier_span = parent_cx.as_ref().map(|cx| {
                        opentelemetry::global::tracer("triage-engine")
                            .start_with_context("triage.verifier", cx)
                    });
                    let remaining_budget =
                        state.turn_timeout().saturating_sub(turn_started.elapsed());
                    let v_req = crate::agent::VerificationRequest {
                        draft_reply: scrub_secrets(&reply),
                        chunks: verifier_chunks,
                        confirmed_analysis_excerpt: confirmed_analysis_excerpt.clone(),
                        citations: citations.clone(),
                        stage: triage.stage,
                    };
                    let v_out = verifier.verify(&v_req, remaining_budget).await;
                    if let Some(mut span) = verifier_span.take() {
                        attach_span_attributes(
                            &mut span,
                            crate::telemetry::verifier_span_attributes(
                                v_out.grounded,
                                v_out.repaired,
                                v_out.zero_db_blocked,
                                v_out.unverified_fallback,
                                v_out.unsupported_count,
                                v_out.duration_ms,
                            ),
                        );
                        span.end();
                    }
                    reply = scrub_secrets(&v_out.final_reply);
                    verification_outcome = Some(v_out);
                }
            }
            // ADR-002 / P1-1: Enforce deterministic Zero-DB direct-execution claim guard
            // unconditionally on every LLM reply, even when Self-RAG verification was skipped.
            if crate::agent::verifier::claims_direct_execution(&reply) {
                let fallback = crate::agent::verifier::deterministic_advisory_fallback(&citations);
                reply = scrub_secrets(&fallback);
                if let Some(v_out) = verification_outcome.as_mut() {
                    v_out.final_reply = reply.clone();
                    v_out.grounded = false;
                    v_out.zero_db_blocked = true;
                } else {
                    verification_outcome = Some(crate::agent::VerificationOutcome {
                        final_reply: reply.clone(),
                        grounded: false,
                        repaired: false,
                        zero_db_blocked: true,
                        unverified_fallback: true,
                        unsupported_count: 1,
                        duration_ms: 0,
                        verifier_evidence: Vec::new(),
                    });
                }
            }
        }
        let pre_sanitize_reply = reply.clone();
        reply = sanitize_prompt_leak(scrub_secrets(&reply), &triage);
        let post_stream_replaced = tokens_streamed
            && (reply != pre_sanitize_reply.trim()
                || verification_outcome
                    .as_ref()
                    .is_some_and(|v| v.zero_db_blocked));
        triage.turn_count = triage.turn_count.saturating_add(1);

        let stage = triage.stage;
        let verdict_kind = triage.verdict_kind.map(|kind| kind.as_str().to_string());
        let gap_payload = triage.pending_gap.as_ref().map(|gap| {
            json!({
                "gap_id": gap.gap_id,
                "segment": gap.segment,
                "occurrence_count": gap.occurrence_count,
            })
        });
        // H7: Populate verifier_evidence strictly from what the verifier actually rendered
        // (empty when the verifier was not called or exited before rendering evidence).
        if let Some(v_out) = &verification_outcome {
            evidence_trail.verifier_evidence = v_out.verifier_evidence.clone();
        }
        if !evidence_trail.is_empty() {
            let summary = evidence_trail.redacted_summary();
            tracing::info!(
                session_id = %session.session_id,
                turn_index,
                retrieved = summary.retrieved_count,
                selected = summary.selected_count,
                prompt_included = summary.prompt_included_count,
                prompt_excluded = summary.prompt_excluded_count,
                verifier = summary.verifier_count,
                final_citations = summary.final_citations_count,
                gen_ver_parity = summary.generator_verifier_parity,
                prompt_cit_discrepancies = summary.prompt_citation_discrepancy_count,
                "turn evidence trail summary"
            );
        }
        let mut analysis_payload = json!({
            "status": retrieval_status.clone().unwrap_or_else(|| "none".to_string()),
            "hits": hits.clone(),
            "gap": gap_payload,
        });
        if !evidence_trail.is_empty() {
            if let Some(obj) = analysis_payload.as_object_mut() {
                if let Ok(trail_val) = serde_json::to_value(&evidence_trail) {
                    obj.insert("evidence_trail".to_string(), trail_val);
                }
            }
        }
        let advance = StageAdvance {
            stage: stage.as_str().to_string(),
            fast_path: triage.fast_path,
            verdict_kind: verdict_kind.clone(),
            slots: serde_json::to_value(&triage.slots).unwrap_or(json!({})),
            turn_count: i32::try_from(triage.turn_count).unwrap_or(i32::MAX),
            hops: i32::try_from(triage.hops).unwrap_or(i32::MAX),
            ambiguous_confirmations: i32::from(triage.ambiguous_confirmations),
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
                citations: Some(analysis_payload.clone()),
                created_at: now,
            },
        ];
        let budget = SessionBudgetState {
            session_tokens: persisted_session_tokens,
            session_digest: persisted_session_digest,
        };
        state
            .sessions
            .apply_turn_with_budget(session.session_id, &advance, Some(&budget), &messages)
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
                        "trace_id": trace_id.clone(),
                    }),
                )
                .with_request_id(request_id),
            )
            .await?;
        if stage == TriageStage::Verdict {
            state
                .auth
                .audit
                .append(
                    AuditEvent::new(
                        AuditEventKind::VerdictIssued,
                        Some(principal.user_id),
                        json!({
                            "session_id": session.session_id,
                            "verdict_kind": verdict_kind.clone(),
                            "citations": hits.len(),
                            "trace_id": trace_id.clone(),
                        }),
                    )
                    .with_request_id(request_id),
                )
                .await?;
            // Distill confirmed CONFIRM -> VERDICT outcome into F7 bi-temporal memory once,
            // non-fatally (skipping VERDICT follow-ups and refusal turns per spec §5.2).
            if previous_stage == TriageStage::Confirm && decision.refusal.is_none() {
                if let Some(vk) = triage.verdict_kind {
                    let mut cited_docs: Vec<(String, i32)> = Vec::new();
                    for c in &citations {
                        let cited_ver = i32::try_from(c.doc_version.get()).unwrap_or(1);
                        // H6: Fail closed if authoritative document is missing, archived, or
                        // has moved to a different active version.
                        match state.documents.get(&c.doc_id).await? {
                            Some(doc) if !doc.is_archived && doc.active_version == cited_ver => {
                                cited_docs.push((c.doc_id.clone(), cited_ver));
                            }
                            _ => continue,
                        }
                    }
                    let mut session_error_codes = decision.error_codes.clone();
                    if let Some(sym) = triage.slots.symptom.as_deref() {
                        for code in crate::state::router::extract_error_codes(sym) {
                            if !session_error_codes.contains(&code) {
                                session_error_codes.push(code);
                            }
                        }
                    }
                    let reply_is_unverified = verification_outcome
                        .as_ref()
                        .is_some_and(|v| v.unverified_fallback || v.zero_db_blocked);
                    let incident_excerpt = if reply_is_unverified {
                        String::new()
                    } else if is_deterministic_status_message("assistant", &reply) {
                        confirmed_analysis_excerpt.clone().unwrap_or_default()
                    } else {
                        reply.clone()
                    };
                    let sync_input = crate::memory::IncidentSummarySyncInput {
                        session_id: session.session_id,
                        segment: triage.slots.segment.unwrap_or(SopSegment::General),
                        verdict_kind: vk,
                        symptom: triage.slots.symptom.clone(),
                        component: triage.slots.component.clone(),
                        error_codes: session_error_codes,
                        cited_docs,
                        reply_excerpt: incident_excerpt,
                        valid_at: now,
                        actor_user_id: Some(principal.user_id),
                        request_id: Some(request_id.to_string()),
                    };
                    if let Err(err) = state
                        .temporal_memory
                        .sync_incident_summary(sync_input)
                        .await
                    {
                        tracing::warn!(
                            error_code = err.code.as_str(),
                            "incident summary episodic distillation skipped"
                        );
                    }
                }
            }
        }
        if let Some(v_out) = &verification_outcome {
            state
                .auth
                .audit
                .append(
                    AuditEvent::new(
                        AuditEventKind::GroundingVerified,
                        Some(principal.user_id),
                        json!({
                            "session_id": session.session_id,
                            "stage": stage.as_str(),
                            "grounded": v_out.grounded,
                            "repaired": v_out.repaired,
                            "zero_db_blocked": v_out.zero_db_blocked,
                            "unverified_fallback": v_out.unverified_fallback,
                            "unsupported_count": v_out.unsupported_count,
                            "duration_ms": v_out.duration_ms,
                            "trace_id": trace_id.clone(),
                        }),
                    )
                    .with_request_id(request_id),
                )
                .await?;
        }
        if let Some(refusal) = decision.refusal {
            state
                .auth
                .audit
                .append(
                    AuditEvent::new(
                        AuditEventKind::AuthzDenied,
                        Some(principal.user_id),
                        json!({
                            "session_id": session.session_id,
                            "reason": match refusal {
                                crate::state::RefusalKind::Injection => "INJECTION_REFUSED",
                                crate::state::RefusalKind::ExecutionRequest => "ZERO_DB_REFUSAL",
                            },
                        }),
                    )
                    .with_request_id(request_id),
                )
                .await?;
        }
        if let Some(emitter) = sink {
            // A deterministic reply (no model, or an empty stream) still needs one token event,
            // but a streamed answer must never be repeated here.
            if !tokens_streamed && !reply.is_empty() {
                emitter
                    .emit(SseEvent::Token(TokenEvent {
                        delta: reply.clone(),
                    }))
                    .await;
            } else if post_stream_replaced && !reply.is_empty() {
                // Close SSE-vs-DB divergence when post-stream Zero-DB or prompt-leak guards
                // replaced a live-streamed reply.
                emitter
                    .emit(SseEvent::Notice(NoticeEvent {
                        code: "REPLY_SANITIZED".to_string(),
                        message: reply.clone(),
                    }))
                    .await;
            }
            if !citations_emitted {
                if let Some(status) = &retrieval_status {
                    emitter
                        .emit(SseEvent::Citations(CitationsEvent {
                            status: status.clone(),
                            hits: hits.clone(),
                        }))
                        .await;
                }
            }
            if retrieval_status.as_deref() == Some("error") {
                emitter
                    .emit(SseEvent::Notice(NoticeEvent {
                        code: "RETRIEVAL_ERROR".to_string(),
                        message: "Pencarian SOP sementara gagal; silakan ulangi pertanyaan setelah layanan pencarian pulih.".to_string(),
                    }))
                    .await;
            } else if retrieval_status.as_deref() == Some("stale_version") {
                emitter
                    .emit(SseEvent::Notice(NoticeEvent {
                        code: "SOP_VERSION_CHANGED".to_string(),
                        message: "Versi dokumen SOP berubah atau diarsipkan; mohon jalankan ulang analisis dengan versi aktif.".to_string(),
                    }))
                    .await;
            }
            if let Some(v_out) = &verification_outcome {
                if v_out.unverified_fallback || v_out.zero_db_blocked {
                    let notice_msg = if v_out.zero_db_blocked {
                        "Draft melanggar kebijakan Zero Direct DB dan diganti panduan advisory-only."
                    } else {
                        "Verifikasi grounding otomatis tidak selesai; mohon tinjau sitasi SOP secara manual."
                    };
                    emitter
                        .emit(SseEvent::Notice(NoticeEvent {
                            code: crate::agent::GROUNDING_UNVERIFIED_CODE.to_string(),
                            message: notice_msg.to_string(),
                        }))
                        .await;
                }
            }
            if let Some(refusal) = decision.refusal {
                let code = match refusal {
                    crate::state::RefusalKind::Injection => "INJECTION_REFUSED",
                    crate::state::RefusalKind::ExecutionRequest => "ZERO_DB_REFUSAL",
                };
                emitter
                    .emit(SseEvent::Notice(NoticeEvent {
                        code: code.to_string(),
                        message: reply.clone(),
                    }))
                    .await;
            }
            let suggestions = build_follow_up_suggestions(
                &triage,
                &citations,
                retrieval_status.as_deref(),
                decision.refusal.is_some(),
            );
            if !suggestions.is_empty() {
                emitter
                    .emit(SseEvent::Suggestions(SuggestionsEvent { items: suggestions }))
                    .await;
            }
            emitter
                .emit(SseEvent::Done(DoneEvent {
                    request_id: request_id.to_string(),
                    trace_id: trace_id.clone(),
                    stage,
                    verdict_kind: verdict_kind.clone(),
                    audit_seq: None,
                    partial: false,
                }))
                .await;
        }

        let response = TurnResponse {
            stage,
            previous_stage,
            fast_path: triage.fast_path,
            reply,
            citations: hits,
            verdict_kind,
            done: true,
        };
        Ok(response)
    }
    .await;

    if let Some(mut span) = turn_span.take() {
        if let Err(err) = &result {
            let elapsed = u64::try_from(turn_started.elapsed().as_millis()).unwrap_or(u64::MAX);
            let code = err.code.as_str();
            attach_span_attributes(
                &mut span,
                crate::telemetry::span_error_attributes(code, elapsed),
            );
            span.set_status(Status::error(code.to_string()));
        }
        span.end();
    }
    result
}

pub async fn post_message(
    State(state): State<ApiState>,
    AuthUser(principal): AuthUser,
    Path(session_id): Path<Uuid>,
    Query(query): Query<MessageQuery>,
    headers: HeaderMap,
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
    let has_content = !request.content.trim().is_empty();
    let has_log_paste = request
        .log_paste
        .as_deref()
        .is_some_and(|paste| !paste.trim().is_empty());
    if !has_content && !has_log_paste {
        return Err(TriageError::new(
            TriageErrorCode::InvalidArgument,
            "message content must not be empty",
        ));
    }
    let log_paste = request.log_paste.as_deref().map(scrub_secrets);
    let request_id = request_id_from(&headers);
    let session = load_session(&state, session_id).await?;
    ensure_message_owner(&session, &principal)?;
    if session.is_closed() {
        return Err(closed());
    }
    let guard = state.try_begin_turn(session_id, principal.user_id).await?;
    if let (Some(original), Some(scrubbed)) = (request.log_paste.as_deref(), log_paste.as_deref()) {
        if original != scrubbed {
            state
                .auth
                .audit
                .append(
                    AuditEvent::new(
                        AuditEventKind::InputScrubbed,
                        Some(principal.user_id),
                        json!({ "session_id": session_id, "field": "log_paste" }),
                    )
                    .with_request_id(&request_id),
                )
                .await?;
        }
    }
    // The primary content is scrubbed on the way in too, not only the log paste: the audit
    // trail must explain a redacted message exactly as it explains a redacted paste.
    if scrub_secrets(&request.content) != request.content {
        state
            .auth
            .audit
            .append(
                AuditEvent::new(
                    AuditEventKind::InputScrubbed,
                    Some(principal.user_id),
                    json!({ "session_id": session_id, "field": "content" }),
                )
                .with_request_id(&request_id),
            )
            .await?;
    }
    let timeout = state.turn_timeout();
    if query.stream.unwrap_or(true) {
        return Ok(sse_stream_response(StreamingTurn {
            state,
            principal,
            session,
            request,
            log_paste,
            request_id,
            guard,
            timeout,
        }));
    }
    // The JSON path keeps the in-flight guard for the whole await below; only the streaming
    // path above moves it into the spawned task.
    match tokio::time::timeout(
        timeout,
        run_turn(
            &state,
            &principal,
            &session,
            &request,
            log_paste.as_deref(),
            &request_id,
            None,
        ),
    )
    .await
    {
        Ok(Ok(response)) => Ok(Json(response).into_response()),
        Ok(Err(error)) => Err(error),
        Err(_) => Err(TriageError::new(
            TriageErrorCode::TurnTimeout,
            "the turn exceeded the wall clock",
        )),
    }
}

pub async fn close_session(
    State(state): State<ApiState>,
    AuthUser(principal): AuthUser,
    Path(session_id): Path<Uuid>,
    headers: HeaderMap,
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
            .with_request_id(request_id_from(&headers)),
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
    headers: HeaderMap,
) -> Result<(StatusCode, Json<HandoverResponse>), TriageError> {
    let session = load_session(&state, session_id).await?;
    ensure_owner(&session, &principal)?;
    if session.stage != TriageStage::Verdict.as_str() {
        return Err(TriageError::new(
            TriageErrorCode::StageConflict,
            "a handover note is only available at VERDICT",
        ));
    }
    // Read the stored analysis; re-running retrieval here would upsert the same gap.
    // H6: Re-validate every cited SOP document against the authoritative registry before issuing
    // a handover note so a post-verdict promotion or archival fails closed.
    let stored_citations = stored_analysis(&state, session_id)
        .await?
        .map(|analysis| analysis.citations)
        .unwrap_or_default();
    for cit in &stored_citations {
        let cited_ver = i32::try_from(cit.doc_version.get()).unwrap_or(0);
        match state.documents.get(&cit.doc_id).await? {
            Some(doc) if !doc.is_archived && doc.active_version == cited_ver => {}
            _ => {
                return Err(TriageError::new(
                    TriageErrorCode::StageConflict,
                    "cited SOP version changed or is unavailable; re-verify session before generating handover",
                ));
            }
        }
    }
    let hits: Vec<CitationHit> = stored_citations.iter().map(CitationHit::from).collect();
    let markdown = scrub_secrets(&format!(
        "# Handover Note - MO NCX Triage\n\n- Session: {}\n- Stage: {}\n- Verdict: {}\n- Segment: {}\n\n## Citations\n\n{}\n",
        session.session_id,
        session.stage,
        session.verdict_kind.clone().unwrap_or_else(|| "unknown".to_string()),
        format_segment_label(session.segment),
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
    state
        .auth
        .audit
        .append(
            AuditEvent::new(
                AuditEventKind::HandoverGenerated,
                Some(principal.user_id),
                json!({
                    "session_id": session_id,
                    "handover_id": handover.handover_id,
                    "citations": hits.len(),
                }),
            )
            .with_request_id(request_id_from(&headers)),
        )
        .await?;
    Ok((
        StatusCode::CREATED,
        Json(HandoverResponse {
            handover_id: handover.handover_id,
            markdown,
            citations: handover.citations,
        }),
    ))
}

fn format_segment_label(segment: Option<SopSegment>) -> &'static str {
    match segment {
        Some(SopSegment::Ebis) => "EBIS",
        Some(SopSegment::Retail) => "RETAIL",
        Some(SopSegment::Wibs) => "WIBS",
        Some(SopSegment::General) => "GENERAL",
        None => "-",
    }
}

fn sanitize_suggestion_item(raw: &str) -> Option<String> {
    let scrubbed = scrub_secrets(raw);
    let collapsed = scrubbed
        .chars()
        .map(|c| {
            if c.is_control() || matches!(c, '<' | '>') {
                ' '
            } else {
                c
            }
        })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let trimmed = collapsed.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.chars().count() <= MAX_SUGGESTION_CHARS {
        return Some(trimmed.to_string());
    }
    let preserve_question_mark = trimmed.ends_with('?');
    let limit = if preserve_question_mark {
        MAX_SUGGESTION_CHARS.saturating_sub(1)
    } else {
        MAX_SUGGESTION_CHARS
    };
    let sliced: String = trimmed.chars().take(limit).collect();
    let snapped = match sliced.rfind(' ') {
        Some(pos) if pos >= sliced.len() / 2 => sliced[..pos].trim_end(),
        _ => sliced.trim_end(),
    };
    let mut bounded = snapped.to_string();
    if preserve_question_mark && !bounded.ends_with('?') {
        bounded.push('?');
    }
    if bounded.trim().is_empty() {
        None
    } else {
        Some(bounded)
    }
}

fn clean_suggestion_snippet(raw: &str, max_chars: usize) -> Option<String> {
    let scrubbed = scrub_secrets(raw);
    let collapsed = scrubbed
        .chars()
        .map(|c| {
            if c.is_control() || matches!(c, '<' | '>' | '"' | '\'') {
                ' '
            } else {
                c
            }
        })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let trimmed = collapsed.trim_matches(|c: char| {
        c.is_whitespace() || matches!(c, ':' | '-' | '/' | '.' | ',' | ';')
    });
    if trimmed.chars().count() < 2 || trimmed.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    if trimmed.chars().count() <= max_chars {
        return Some(trimmed.to_string());
    }
    let sliced: String = trimmed.chars().take(max_chars).collect();
    let snapped = match sliced.rfind(' ') {
        Some(pos) if pos >= sliced.len() / 2 => sliced[..pos].trim_end(),
        _ => sliced.trim_end(),
    };
    if snapped.chars().count() < 2 {
        None
    } else {
        Some(snapped.to_string())
    }
}

fn push_unique_suggestion(out: &mut Vec<String>, candidate: &str) {
    if out.len() >= MAX_SUGGESTION_ITEMS {
        return;
    }
    if let Some(clean) = sanitize_suggestion_item(candidate) {
        if !out
            .iter()
            .any(|existing| existing.eq_ignore_ascii_case(&clean))
        {
            out.push(clean);
        }
    }
}

fn extract_cited_headings(citations: &[Citation]) -> Vec<String> {
    let mut headings = Vec::new();
    for citation in citations {
        let candidate =
            clean_suggestion_snippet(&citation.section_heading, MAX_SUGGESTION_HEADING_CHARS)
                .or_else(|| {
                    let stem = citation
                        .source_filename
                        .rsplit_once('.')
                        .map(|(s, _)| s)
                        .unwrap_or(&citation.source_filename);
                    clean_suggestion_snippet(stem, MAX_SUGGESTION_HEADING_CHARS)
                });
        if let Some(h) = candidate {
            if !headings.iter().any(|e: &String| e.eq_ignore_ascii_case(&h)) {
                headings.push(h);
                if headings.len() >= 2 {
                    break;
                }
            }
        }
    }
    headings
}

/// Deterministically derives 0..=3 concise Bahasa Indonesia follow-up suggestions
/// (each <= 120 chars, secret-scrubbed) from triage stage, missing slots, segment,
/// and cited SOP headings — zero extra LLM calls.
fn build_follow_up_suggestions(
    triage: &crate::state::TriageState,
    citations: &[Citation],
    retrieval_status: Option<&str>,
    has_refusal: bool,
) -> Vec<String> {
    if has_refusal {
        return Vec::new();
    }
    let mut out = Vec::with_capacity(MAX_SUGGESTION_ITEMS);
    let headings = extract_cited_headings(citations);
    let seg_label = format_segment_label(triage.slots.segment);

    match triage.stage {
        TriageStage::Interview => {
            if retrieval_status == Some("no_sop_match") {
                push_unique_suggestion(
                    &mut out,
                    "Kendala order gagal submit di Production segmen EBIS",
                );
                push_unique_suggestion(
                    &mut out,
                    "Error ORA- atau SBL- pada workflow Siebel di Production",
                );
            } else {
                let missing = triage.missing_slots();
                if missing.contains(&crate::state::SlotName::Segment) {
                    push_unique_suggestion(&mut out, "Segmen EBIS di environment Production");
                    push_unique_suggestion(&mut out, "Segmen RETAIL di environment Production");
                    push_unique_suggestion(&mut out, "Segmen WIBS di environment Production");
                } else if missing.contains(&crate::state::SlotName::Environment) {
                    push_unique_suggestion(&mut out, "Di environment Production (Prod)");
                    push_unique_suggestion(&mut out, "Di environment Consolidation (Cons)");
                    push_unique_suggestion(&mut out, "Di environment SIT/UAT");
                } else if missing.contains(&crate::state::SlotName::Symptom) {
                    push_unique_suggestion(
                        &mut out,
                        "Order gagal submit dengan error Siebel di NCX",
                    );
                    push_unique_suggestion(&mut out, "Workflow tidak bisa dibuka di Production");
                    push_unique_suggestion(
                        &mut out,
                        "Muncul error ORA- atau SBL- saat proses order",
                    );
                }
            }
        }
        TriageStage::Analyze => {
            push_unique_suggestion(&mut out, "Lanjutkan analisa referensi SOP terkait");
        }
        TriageStage::Confirm => {
            let is_miss = retrieval_status == Some("no_sop_match")
                || (citations.is_empty() && triage.pending_gap.is_some());
            if is_miss {
                push_unique_suggestion(&mut out, "Ya, catat sebagai SOP gap dan siapkan handover");
                push_unique_suggestion(
                    &mut out,
                    "Belum sesuai, saya lengkapi detail error atau komponen lain",
                );
            } else {
                push_unique_suggestion(&mut out, "Ya, analisis SOP ini sudah sesuai");
                if let Some(h1) = headings.first() {
                    push_unique_suggestion(
                        &mut out,
                        &format!("Jelaskan detail langkah pada bagian {h1}"),
                    );
                }
                if let Some(h2) = headings.get(1) {
                    push_unique_suggestion(
                        &mut out,
                        &format!("Bagaimana kaitan dengan bagian {h2}?"),
                    );
                } else if let Some(comp) = triage
                    .slots
                    .component
                    .as_deref()
                    .and_then(|c| clean_suggestion_snippet(c, 48))
                {
                    push_unique_suggestion(
                        &mut out,
                        &format!("Apa prasyarat verifikasi manual untuk {comp}?"),
                    );
                } else {
                    push_unique_suggestion(
                        &mut out,
                        "Belum sesuai, saya ingin perbaiki gejala atau kode error",
                    );
                }
            }
        }
        TriageStage::Verdict => {
            let is_miss = triage.verdict_kind == Some(VerdictKind::NoSopMatch)
                || retrieval_status == Some("no_sop_match");
            if is_miss {
                push_unique_suggestion(
                    &mut out,
                    "Data apa yang perlu disertakan di handover note ke L2/DBA?",
                );
                push_unique_suggestion(
                    &mut out,
                    "Coba cari dengan kode error atau komponen Siebel lain",
                );
            } else {
                if let Some(h1) = headings.first() {
                    push_unique_suggestion(
                        &mut out,
                        &format!("Ringkas checklist verifikasi manual untuk {h1}"),
                    );
                }
                if let Some(h2) = headings.get(1) {
                    push_unique_suggestion(
                        &mut out,
                        &format!("Jelaskan langkah lanjutan pada bagian {h2}"),
                    );
                }
                if seg_label != "-" {
                    push_unique_suggestion(
                        &mut out,
                        &format!("Apakah ada prasyarat khusus SOP di segmen {seg_label}?"),
                    );
                }
                push_unique_suggestion(
                    &mut out,
                    "Apa indikator pemulihan setelah langkah manual dijalankan?",
                );
            }
        }
    }
    out.truncate(MAX_SUGGESTION_ITEMS);
    out
}

fn strip_refusal_prefix(raw: &str) -> String {
    let trimmed = raw.trim();
    let lower = trimmed.to_ascii_lowercase();
    for prefix in [
        "belum sesuai",
        "tidak sesuai",
        "tidak cocok",
        "belum cocok",
        "kurang tepat",
        "bukan itu",
        "bukan",
        "salah",
        "tidak",
        "belum",
        "no",
    ] {
        let boundary_ok = lower
            .as_bytes()
            .get(prefix.len())
            .is_none_or(|b| !b.is_ascii_alphanumeric());
        if lower.starts_with(prefix) && boundary_ok {
            return trimmed[prefix.len()..]
                .trim_start_matches(|c: char| {
                    c.is_whitespace() || matches!(c, ',' | '.' | ':' | ';' | '-' | '!')
                })
                .to_string();
        }
    }
    trimmed.to_string()
}

/// Strips benign `<turn_guidance ...>` / `</turn_guidance>` wrapper tags and full
/// `<think>...</think>` reasoning spans that small local models occasionally echo around a valid
/// answer, while blocking full system-prompt leaks (`<immutable_soul>`, `IMMUTABLE POLICY:`,
/// `precedence rule:`, `<segment_skill>`). Preserves Markdown code fences (e.g. ```` ```sql ````).
fn sanitize_prompt_leak(reply: String, triage: &crate::state::TriageState) -> String {
    const HARD_LEAK_MARKERS: [&str; 6] = [
        "<immutable_soul",
        "</immutable_soul>",
        "immutable policy:",
        "precedence rule:",
        "<segment_skill",
        "</segment_skill>",
    ];
    let lower = reply.to_ascii_lowercase();
    if HARD_LEAK_MARKERS
        .iter()
        .any(|marker| lower.contains(marker))
    {
        if triage.stage == TriageStage::Verdict {
            return verdict_reply(triage);
        }
        return "Maaf, terjadi kendala pemrosesan jawaban. Silakan ulangi pertanyaan Anda dengan menyertakan konteks SOP terkait.".to_string();
    }
    let mut cleaned = reply;
    // Strip full `<think ...>...</think>` reasoning spans (including inner thoughts), enforcing
    // tag-name boundary checks so unrelated tags like `<thinking>` are untouched.
    {
        let mut cursor = 0;
        loop {
            let lower_now = cleaned.to_ascii_lowercase();
            let Some(rel_start) = lower_now[cursor..].find("<think") else {
                break;
            };
            let start = cursor + rel_start;
            let after = start + "<think".len();
            let boundary_ok = matches!(
                cleaned.as_bytes().get(after).copied(),
                Some(b'>' | b'/' | b' ' | b'\t' | b'\n' | b'\r')
            );
            if !boundary_ok {
                cursor = after;
                continue;
            }
            if let Some(rel_close) = lower_now[after..].find("</think>") {
                let end = after + rel_close + "</think>".len();
                cleaned.replace_range(start..end, "");
            } else {
                cleaned.truncate(start);
                break;
            }
        }
        loop {
            let lower_now = cleaned.to_ascii_lowercase();
            let Some(start) = lower_now.find("</think>") else {
                break;
            };
            cleaned.replace_range(start..(start + "</think>".len()), "");
        }
    }
    // Strip internal prompt wrapper tags that small local models occasionally echo around or
    // inside a valid Indonesian SOP answer, enforcing tag-name boundary checks.
    for tag in [
        "turn_guidance",
        "sop_chunk",
        "untrusted_log_paste",
        "temporal_provenance",
        "user_message",
        "session_digest",
        "tool_result",
    ] {
        let open_prefix = format!("<{tag}");
        let mut cursor = 0;
        loop {
            let lower_now = cleaned.to_ascii_lowercase();
            let Some(rel_start) = lower_now[cursor..].find(&open_prefix) else {
                break;
            };
            let start = cursor + rel_start;
            let after = start + open_prefix.len();
            let boundary_ok = matches!(
                cleaned.as_bytes().get(after).copied(),
                Some(b'>' | b'/' | b' ' | b'\t' | b'\n' | b'\r')
            );
            if !boundary_ok {
                cursor = after;
                continue;
            }
            if let Some(rel_end) = cleaned[start..].find('>') {
                cleaned.replace_range(start..=(start + rel_end), "");
            } else {
                cleaned.truncate(start);
                break;
            }
        }
        let close_tag = format!("</{tag}>");
        loop {
            let lower_now = cleaned.to_ascii_lowercase();
            let Some(start) = lower_now.find(&close_tag) else {
                break;
            };
            cleaned.replace_range(start..(start + close_tag.len()), "");
        }
    }
    let cleaned = cleaned.replace("-&gt;", "->");
    let trimmed = cleaned.trim().to_string();
    if trimmed.is_empty() {
        if triage.stage == TriageStage::Verdict {
            return verdict_reply(triage);
        }
        return "Maaf, terjadi kendala pemrosesan jawaban. Silakan ulangi pertanyaan Anda dengan menyertakan konteks SOP terkait.".to_string();
    }
    trimmed
}

#[cfg(test)]
mod refusal_prefix_tests {
    use super::{sanitize_prompt_leak, strip_refusal_prefix};
    use crate::state::TriageState;

    #[test]
    fn sanitize_prompt_leak_replaces_immutable_soul_and_strips_turn_guidance_tags() {
        let state = TriageState::default();
        for leaked in [
            "<immutable_soul>\n# MO NCX Triage AI\n> **IMMUTABLE POLICY:** read-only",
            "Precedence Rule: immutable_soul always wins",
            "<segment_skill segment=\"EBIS\">internal</segment_skill>",
        ] {
            let cleaned = sanitize_prompt_leak(leaked.to_string(), &state);
            assert!(!cleaned.contains("<immutable_soul>"));
            assert!(!cleaned.to_ascii_lowercase().contains("immutable policy:"));
            assert!(!cleaned.to_ascii_lowercase().contains("precedence rule:"));
            assert!(!cleaned.to_ascii_lowercase().contains("<segment_skill"));
        }

        let wrapped = "<turn_guidance stage=\"CONFIRM\">Langkah buat Quote New Install adalah buka menu Quote.</turn_guidance>";
        assert_eq!(
            sanitize_prompt_leak(wrapped.to_string(), &state),
            "Langkah buat Quote New Install adalah buka menu Quote."
        );

        let sop_tag = "Didukung SOP <sop_chunk>menu Asset -&gt; Suspend</sop_chunk> <think>rahasia internal</think> <session_digest>ringkas</session_digest><tool_result name=\"x\">hasil</tool_result>.";
        assert_eq!(
            sanitize_prompt_leak(sop_tag.to_string(), &state),
            "Didukung SOP menu Asset -> Suspend  ringkashasil."
        );

        // Tag-name boundary guard: `<thinking>` must NOT be treated as `<think>`.
        let boundary = "Label <thinking>tetap</thinking> aman.";
        assert_eq!(sanitize_prompt_leak(boundary.to_string(), &state), boundary);

        let clean = "Langkah membuat Order AO adalah buka menu Sales Order.";
        assert_eq!(sanitize_prompt_leak(clean.to_string(), &state), clean);
    }

    #[test]
    fn sanitize_prompt_leak_preserves_markdown_triple_backtick_fences() {
        let state = TriageState::default();
        let sql_reply =
            "Berikut query advisory:\n```sql\nSELECT 1;\n```\nJalankan manual di SQL Developer.";
        assert_eq!(
            sanitize_prompt_leak(sql_reply.to_string(), &state),
            sql_reply
        );
    }

    #[test]
    fn strip_refusal_prefix_preserves_word_boundaries_and_extracts_correction() {
        assert_eq!(
            strip_refusal_prefix("Belum sesuai, errornya SBL-EAI-04117 di EAIObjMgr_enu"),
            "errornya SBL-EAI-04117 di EAIObjMgr_enu"
        );
        assert_eq!(strip_refusal_prefix("belum sesuai"), "");
        assert_eq!(
            strip_refusal_prefix("No, errornya ORA-01017"),
            "errornya ORA-01017"
        );
        // Word boundary guard: Indonesian words starting with "no" must NOT be corrupted.
        assert_eq!(
            strip_refusal_prefix("Nomor order 12345 salah, bukan itu"),
            "Nomor order 12345 salah, bukan itu"
        );
        assert_eq!(
            strip_refusal_prefix("Normal tapi belum sesuai"),
            "Normal tapi belum sesuai"
        );
    }

    #[test]
    fn missing_prompt_acknowledges_filled_slots_and_never_reasks_segment() {
        let mut state = crate::state::TriageState::new(crate::state::TriageSlots::new());
        state.slots.symptom = Some("kenapa bisa gagal change data".to_string());
        let p1 = super::missing_prompt(&state);
        assert!(p1.contains("EBIS") && p1.contains("WIBS") && p1.contains("RETAIL"));
        assert!(!p1.contains("Prod, Cons, atau SIT/UAT"));

        state.slots.segment = Some(sop_core::SopSegment::Ebis);
        assert!(state.missing_slots().is_empty());
        let p2 = super::missing_prompt(&state);
        assert!(p2.contains("Konteks sudah lengkap"));
        assert!(!p2.contains("Prod, Cons, atau SIT/UAT"));
        assert_ne!(p1, p2);
    }

    #[test]
    fn substantive_confirm_followup_distinguishes_questions_from_short_hedges() {
        for question in [
            "bukannya buat quote dulu?",
            "bukannya buat quote dulu",
            "bagaimana cara buat quote di siebel",
            "apakah harus approve dulu?",
            "beda order ao sama mo apa",
            "error ORA-01017 ini kenapa ya",
        ] {
            assert!(
                super::is_substantive_confirm_followup(question),
                "expected substantive follow-up: {question}"
            );
        }
        for hedge in [
            "",
            "mungkin",
            "hmm",
            "entah",
            "tidak tahu",
            "kurang yakin",
            "saya tidak yakin?",
            "hmm mungkin saja attempt 1",
            "hmm mungkin saja attempt 3",
        ] {
            assert!(
                !super::is_substantive_confirm_followup(hedge),
                "expected ambiguous hedge (not follow-up): {hedge}"
            );
        }
    }

    #[test]
    fn deterministic_status_messages_are_filtered_from_llm_history() {
        for status_msg in [
            "Verdict: grounded dengan 3 sitasi SOP yang disetujui.",
            "Verdict: tidak ada SOP yang cocok; sesi dicatat sebagai gap.",
            "Verdict belum tersedia.",
            "Konfirmasi belum jelas; mohon jawab ya atau tidak.",
            "Konteks lengkap (EBIS, prod).",
        ] {
            assert!(super::is_deterministic_status_message(
                "assistant",
                status_msg
            ));
            assert!(!super::is_deterministic_status_message("user", status_msg));
        }
        assert!(!super::is_deterministic_status_message(
            "assistant",
            "Langkah membuat Order AO adalah buka menu Quote lalu Sales Order."
        ));
    }

    #[test]
    fn build_follow_up_suggestions_covers_stages_scrubs_secrets_and_caps_length() {
        use crate::state::{Citation, Environment, TriageStage, VerdictKind};
        use sop_core::SopSegment;
        use std::num::NonZeroU32;

        // 1. Missing segment in INTERVIEW
        let mut s = TriageState::default();
        let seg_items = super::build_follow_up_suggestions(&s, &[], None, false);
        assert_eq!(seg_items.len(), 3);
        assert!(seg_items
            .iter()
            .all(|item| item.chars().count() <= super::MAX_SUGGESTION_CHARS));

        // 2. Missing environment only
        s.slots.segment = Some(SopSegment::Ebis);
        let env_items = super::build_follow_up_suggestions(&s, &[], None, false);
        assert_eq!(env_items.len(), 3);
        assert!(env_items.iter().any(|item| item.contains("Production")));

        // 3. Missing symptom only
        s.slots.environment = Some(Environment::Prod);
        let sym_items = super::build_follow_up_suggestions(&s, &[], None, false);
        assert_eq!(sym_items.len(), 3);

        // 4. Refusal always yields empty suggestions
        assert!(super::build_follow_up_suggestions(&s, &[], None, true).is_empty());

        // 5. CONFIRM matched with 2 cited headings (one containing secret + XML tags + long title)
        s.stage = TriageStage::Confirm;
        let c1 = Citation {
            doc_id: "doc-1".to_string(),
            chunk_id: None,
            source_filename: "sop.docx".to_string(),
            segment: SopSegment::Ebis,
            doc_version: NonZeroU32::new(1).expect("nz"),
            section_heading: "<script>Reset</script> password=SecretVal123 Langkah Konfigurasi Gateway Siebel Sangat Panjang"
                .to_string(),
            content_sha256: "a".repeat(64),
            asset_ids: Vec::new(),
        };
        let c2 = Citation {
            doc_id: "doc-2".to_string(),
            chunk_id: None,
            source_filename: "sop2.docx".to_string(),
            segment: SopSegment::Ebis,
            doc_version: NonZeroU32::new(1).expect("nz"),
            section_heading: "Verifikasi Rollback".to_string(),
            content_sha256: "b".repeat(64),
            asset_ids: Vec::new(),
        };
        let confirm_items = super::build_follow_up_suggestions(
            &s,
            &[c1.clone(), c2.clone()],
            Some("matched"),
            false,
        );
        assert_eq!(confirm_items.len(), 3);
        for item in &confirm_items {
            assert!(
                item.chars().count() <= super::MAX_SUGGESTION_CHARS,
                "{item}"
            );
            assert!(!item.contains("SecretVal123"), "{item}");
            assert!(!item.contains('<') && !item.contains('>'), "{item}");
        }

        // 6. VERDICT grounded & no_sop_match
        s.stage = TriageStage::Verdict;
        s.verdict_kind = Some(VerdictKind::Grounded);
        let verdict_items =
            super::build_follow_up_suggestions(&s, &[c1, c2], Some("matched"), false);
        assert_eq!(verdict_items.len(), 3);
        assert!(verdict_items
            .iter()
            .all(|item| item.chars().count() <= super::MAX_SUGGESTION_CHARS));

        s.verdict_kind = Some(VerdictKind::NoSopMatch);
        let miss_items = super::build_follow_up_suggestions(&s, &[], Some("no_sop_match"), false);
        assert_eq!(miss_items.len(), 2);
    }
}
