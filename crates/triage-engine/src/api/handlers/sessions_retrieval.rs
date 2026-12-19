//! Unified turn retrieval execution helper and query normalization extracted from
//! `handlers::sessions` (`P2-15` / SPEC-F5 `D4`).
//!
//! All four retrieval paths in `sessions::run_turn` (`INTERVIEW`/`ANALYZE`, `CONFIRM`
//! follow-up, `CONFIRM` `Confirmation::No` inline correction, and `VERDICT` follow-up)
//! route through [`execute_turn_retrieval`], guaranteeing uniform `TurnPhase::RetrievingSop`
//! emission, uniform `retrieval.hybrid` OTel child spans with `RetrievalTimings`, and a
//! single fail-closed error boundary.

use chrono::{DateTime, Utc};
use opentelemetry::trace::{Span, Tracer};
use sop_core::SopSegment;
use uuid::Uuid;

use crate::api::handlers::sessions::{
    attach_span_attributes, emit_turn_phase, finish_child_span_error, TurnEmitter,
    TurnPhaseTimings, DEFAULT_TURN_TOP_K,
};
use crate::api::sse::TurnPhase;
use crate::auth::rbac::Principal;
use crate::retrieval::{RetrievalService, TurnQuery, TurnRetrieval};
use crate::state::TriageSlots;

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

pub(crate) fn build_retrieval_query(slots: &TriageSlots, turn_content: &str) -> String {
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
pub(crate) fn build_followup_retrieval_query(turn_content: &str) -> String {
    const MAX_QUERY_CHARS: usize = 4_000;
    let cleaned = normalize_ncx_typos(&strip_slot_boilerplate(turn_content));
    sop_core::scrub_secrets(&cleaned)
        .chars()
        .take(MAX_QUERY_CHARS)
        .collect()
}

/// Identifies which of the four retrieval branches in `sessions::run_turn` invoked
/// [`execute_turn_retrieval`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RetrievalBranch {
    Analyze,
    ConfirmFollowUp,
    ConfirmCorrection,
    VerdictFollowUp,
}

impl RetrievalBranch {
    fn failure_log_message(self) -> &'static str {
        match self {
            Self::Analyze => "ANALYZE retrieval failed; persisted error retry boundary",
            Self::ConfirmFollowUp => "CONFIRM follow-up retrieval failed; cleared stale citations",
            Self::ConfirmCorrection => {
                "negative correction retrieval failed; persisted error retry boundary"
            }
            Self::VerdictFollowUp => "VERDICT follow-up retrieval failed; cleared stale citations",
        }
    }
}

/// Inputs for the single shared turn retrieval helper [`execute_turn_retrieval`].
pub(crate) struct TurnRetrievalRequest<'a> {
    pub(crate) retrieval: &'a RetrievalService,
    pub(crate) principal: &'a Principal,
    pub(crate) query: &'a str,
    pub(crate) segment: Option<SopSegment>,
    pub(crate) session_id: Uuid,
    pub(crate) turn_index: u32,
    pub(crate) now: DateTime<Utc>,
    pub(crate) parent_cx: Option<&'a opentelemetry::Context>,
    pub(crate) branch: RetrievalBranch,
}

/// Unified outcome returned by [`execute_turn_retrieval`].
pub(crate) enum TurnRetrievalOutcome {
    Completed(Box<TurnRetrieval>),
    Failed,
}

/// Single shared retrieval execution helper used by all four retrieval branches in
/// `sessions::run_turn`.
///
/// Emits `TurnPhase::RetrievingSop`, records a `retrieval.hybrid` OTel child span with
/// `RetrievalTimings` (or `span_error_attributes` on failure), populates `timed.retrieval`
/// and `timed.retrieval_ms`, and logs a structured warning on failure.
pub(crate) async fn execute_turn_retrieval(
    req: TurnRetrievalRequest<'_>,
    sink: Option<&mut TurnEmitter>,
    timed: &mut TurnPhaseTimings,
) -> TurnRetrievalOutcome {
    emit_turn_phase(sink, TurnPhase::RetrievingSop, req.turn_index).await;
    let started = std::time::Instant::now();
    let mut span = req.parent_cx.map(|cx| {
        opentelemetry::global::tracer("triage-engine").start_with_context("retrieval.hybrid", cx)
    });
    match req
        .retrieval
        .for_turn(TurnQuery {
            principal: req.principal,
            query: req.query,
            segment: req.segment,
            source_type: None,
            include_inactive: false,
            top_k: DEFAULT_TURN_TOP_K,
            session_id: Some(req.session_id),
            now: req.now,
        })
        .await
    {
        Ok(outcome) => {
            let elapsed_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
            timed.retrieval = outcome.timings;
            timed.retrieval_ms = elapsed_ms;
            if let Some(mut child) = span.take() {
                let status = if outcome.is_match() {
                    "matched"
                } else {
                    "no_sop_match"
                };
                attach_span_attributes(
                    &mut child,
                    crate::telemetry::retrieval_span_attributes_with_timings(
                        status,
                        outcome.citations.len(),
                        elapsed_ms,
                        &outcome.timings,
                    ),
                );
                child.end();
            }
            TurnRetrievalOutcome::Completed(Box::new(outcome))
        }
        Err(err) => {
            let elapsed_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
            timed.retrieval_ms = elapsed_ms;
            finish_child_span_error(&mut span, &err, elapsed_ms);
            tracing::warn!(
                session_id = %req.session_id,
                error_code = err.code.as_str(),
                "{}",
                req.branch.failure_log_message()
            );
            TurnRetrievalOutcome::Failed
        }
    }
}
