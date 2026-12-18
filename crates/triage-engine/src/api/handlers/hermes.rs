//! Admin REST API handlers for Loop 2 Hermes evaluation runs and skill proposals
//! (`F6-hermes-eval-loop`, spec §6, Gate G1 v2 minor note #4).

use axum::extract::{Path, Query, State};
use axum::http::HeaderMap;
use axum::Json;
use chrono::Utc;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sop_core::SopSegment;
use uuid::Uuid;

use crate::agent::is_valid_sha256_hex;
use crate::api::handlers::request_id_from;
use crate::api::state::ApiState;
use crate::audit::{AuditEvent, AuditEventKind};
use crate::auth::middleware::RequireAdmin;
use crate::db::repositories::hermes::{
    EvalRunRecord, ProposalDecision, ProposalFilter, SkillProposalRecord, SkillProposalStatus,
};
use crate::db::PageCursor;
use crate::error::{TriageError, TriageErrorCode};

pub const DEFAULT_HERMES_PAGE_LIMIT: i64 = 25;
pub const MAX_REVIEW_NOTE_CHARS: usize = 1_000;

#[derive(Debug, Deserialize)]
pub struct ListRunsQuery {
    pub limit: Option<i64>,
    pub cursor: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct EvalRunListResponse {
    pub items: Vec<EvalRunRecord>,
    pub next_cursor: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct ListProposalsQuery {
    pub status: Option<String>,
    pub segment: Option<String>,
    pub limit: Option<i64>,
    pub cursor: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct SkillProposalListResponse {
    pub items: Vec<SkillProposalRecord>,
    pub next_cursor: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RecordBenchmarkRequest {
    pub passed: bool,
    pub report_sha256: String,
    pub recall_at_5: f32,
    pub faithfulness: f32,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReviewProposalRequest {
    pub decision: ProposalDecision,
    #[serde(default)]
    pub note: Option<String>,
}

fn parse_segment_filter(raw: &str) -> Result<SopSegment, TriageError> {
    match raw.trim().to_ascii_uppercase().as_str() {
        "EBIS" => Ok(SopSegment::Ebis),
        "RETAIL" => Ok(SopSegment::Retail),
        "WIBS" => Ok(SopSegment::Wibs),
        "GENERAL" => Ok(SopSegment::General),
        _ => Err(TriageError::new(
            TriageErrorCode::InvalidArgument,
            "segment filter must be one of EBIS, RETAIL, WIBS, GENERAL",
        )),
    }
}

/// `GET /api/v1/admin/eval-runs`
pub async fn list_eval_runs(
    RequireAdmin(_principal): RequireAdmin,
    State(state): State<ApiState>,
    headers: HeaderMap,
    Query(query): Query<ListRunsQuery>,
) -> Result<Json<EvalRunListResponse>, TriageError> {
    let request_id = request_id_from(&headers);
    let cursor = query
        .cursor
        .as_deref()
        .map(PageCursor::decode)
        .transpose()
        .map_err(|e| e.with_request_id(request_id.clone()))?;
    let limit = query.limit.unwrap_or(DEFAULT_HERMES_PAGE_LIMIT);
    let page = state
        .hermes
        .list_runs(limit, cursor)
        .await
        .map_err(|e| e.with_request_id(request_id))?;
    Ok(Json(EvalRunListResponse {
        items: page.items,
        next_cursor: page.next_cursor,
    }))
}

/// `GET /api/v1/admin/skill-proposals`
pub async fn list_skill_proposals(
    RequireAdmin(_principal): RequireAdmin,
    State(state): State<ApiState>,
    headers: HeaderMap,
    Query(query): Query<ListProposalsQuery>,
) -> Result<Json<SkillProposalListResponse>, TriageError> {
    let request_id = request_id_from(&headers);
    let status = query
        .status
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .map(SkillProposalStatus::parse)
        .transpose()
        .map_err(|e| e.with_request_id(request_id.clone()))?;
    let segment = query
        .segment
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .map(parse_segment_filter)
        .transpose()
        .map_err(|e| e.with_request_id(request_id.clone()))?;
    let cursor = query
        .cursor
        .as_deref()
        .map(PageCursor::decode)
        .transpose()
        .map_err(|e| e.with_request_id(request_id.clone()))?;
    let limit = query.limit.unwrap_or(DEFAULT_HERMES_PAGE_LIMIT);
    let page = state
        .hermes
        .list_proposals(&ProposalFilter { status, segment }, limit, cursor)
        .await
        .map_err(|e| e.with_request_id(request_id))?;
    Ok(Json(SkillProposalListResponse {
        items: page.items,
        next_cursor: page.next_cursor,
    }))
}

/// `POST /api/v1/admin/skill-proposals/{proposal_id}/benchmark`
pub async fn record_proposal_benchmark(
    RequireAdmin(principal): RequireAdmin,
    State(state): State<ApiState>,
    headers: HeaderMap,
    Path(proposal_id): Path<Uuid>,
    Json(body): Json<RecordBenchmarkRequest>,
) -> Result<Json<SkillProposalRecord>, TriageError> {
    let request_id = request_id_from(&headers);
    if !is_valid_sha256_hex(&body.report_sha256) {
        return Err(TriageError::new(
            TriageErrorCode::InvalidArgument,
            "report_sha256 must be 64 lowercase hex characters",
        )
        .with_request_id(request_id));
    }
    if !body.recall_at_5.is_finite()
        || !(0.0..=1.0).contains(&body.recall_at_5)
        || !body.faithfulness.is_finite()
        || !(0.0..=1.0).contains(&body.faithfulness)
    {
        return Err(TriageError::new(
            TriageErrorCode::InvalidArgument,
            "recall_at_5 and faithfulness must be finite floats in 0.0..=1.0",
        )
        .with_request_id(request_id));
    }
    // Fail-closed quality floor (CONSTRAINTS.md / SPEC-F13 P1-11): `passed: true` is forbidden
    // unless both recall_at_5 >= 0.90 and faithfulness >= 0.95 are met.
    if body.passed && (body.recall_at_5 < 0.90 || body.faithfulness < 0.95) {
        return Err(TriageError::new(
            TriageErrorCode::InvalidArgument,
            "benchmark cannot be marked passed when recall_at_5 < 0.90 or faithfulness < 0.95",
        )
        .with_request_id(request_id));
    }

    // The repository checks submission under the same row lock as the write.
    // Propagate ProposalReviewConflict before emitting a success audit event.
    let updated = state
        .hermes
        .record_benchmark(proposal_id, body.passed, &body.report_sha256)
        .await
        .map_err(|e| e.with_request_id(request_id.clone()))?;

    state
        .auth
        .audit
        .append(
            AuditEvent::new(
                AuditEventKind::SkillProposalBenchmarked,
                Some(principal.user_id),
                json!({
                    "proposal_id": proposal_id,
                    "passed": body.passed,
                    "report_sha256": body.report_sha256,
                    "recall_at_5": body.recall_at_5,
                    "faithfulness": body.faithfulness,
                }),
            )
            .with_request_id(request_id.clone()),
        )
        .await
        .map_err(|e| e.with_request_id(request_id))?;

    Ok(Json(updated))
}

/// `POST /api/v1/admin/skill-proposals/{proposal_id}/review`
pub async fn review_skill_proposal(
    RequireAdmin(principal): RequireAdmin,
    State(state): State<ApiState>,
    headers: HeaderMap,
    Path(proposal_id): Path<Uuid>,
    Json(body): Json<ReviewProposalRequest>,
) -> Result<Json<SkillProposalRecord>, TriageError> {
    let request_id = request_id_from(&headers);
    if let Some(note) = &body.note {
        if note.chars().count() > MAX_REVIEW_NOTE_CHARS {
            return Err(TriageError::new(
                TriageErrorCode::InvalidArgument,
                format!("review note must be <= {MAX_REVIEW_NOTE_CHARS} characters"),
            )
            .with_request_id(request_id));
        }
    }
    let note_present = body.note.as_deref().is_some_and(|n| !n.trim().is_empty());
    // Keep rejection available for unverified legacy submissions. Approval
    // requires both confirmation and a passing benchmark under the row lock.
    let updated = state
        .hermes
        .review_proposal(
            proposal_id,
            body.decision,
            principal.user_id,
            body.note,
            Utc::now(),
        )
        .await
        .map_err(|e| e.with_request_id(request_id.clone()))?;

    state
        .auth
        .audit
        .append(
            AuditEvent::new(
                AuditEventKind::SkillProposalReviewed,
                Some(principal.user_id),
                json!({
                    "proposal_id": proposal_id,
                    "decision": body.decision.as_str(),
                    "note_present": note_present,
                }),
            )
            .with_request_id(request_id.clone()),
        )
        .await
        .map_err(|e| e.with_request_id(request_id))?;

    Ok(Json(updated))
}
