//! Bi-temporal memory & provenance REST endpoints (F7 spec §5.1).
//!
//! All query DTO fields are typed as `Option<String>` and validated manually so malformed inputs
//! always return structured JSON `400 INVALID_ARGUMENT` (`ErrorEnvelope`), never plain-text 400.

use axum::extract::{Query, State};
use axum::Json;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::api::state::ApiState;
use crate::auth::middleware::{AuthUser, RequireAdmin};
use crate::db::PageCursor;
use crate::error::{TriageError, TriageErrorCode};
use crate::memory::{
    parse_segment_str, EpisodeKind, EpisodeListFilter, MemoryHealthReport, ProvenanceQueryInput,
    TemporalEdgeView, TemporalEpisode,
};

fn bad_arg(message: impl Into<String>) -> TriageError {
    TriageError::new(TriageErrorCode::InvalidArgument, message)
}

fn parse_limit(raw: Option<&str>, default: i64) -> Result<i64, TriageError> {
    match raw.map(str::trim).filter(|s| !s.is_empty()) {
        None => Ok(default),
        Some(s) => {
            let n = s
                .parse::<i64>()
                .map_err(|_| bad_arg("limit must be an integer within 1..=100"))?;
            if !(1..=100).contains(&n) {
                return Err(bad_arg("limit must be within 1..=100"));
            }
            Ok(n)
        }
    }
}

fn parse_bool(raw: Option<&str>, default: bool, field: &str) -> Result<bool, TriageError> {
    match raw.map(str::trim).filter(|s| !s.is_empty()) {
        None => Ok(default),
        Some("true") | Some("1") => Ok(true),
        Some("false") | Some("0") => Ok(false),
        Some(_) => Err(bad_arg(format!("{field} must be 'true' or 'false'"))),
    }
}

#[derive(Debug, Deserialize, Default)]
pub struct ProvenanceQueryParams {
    pub q: Option<String>,
    pub segment: Option<String>,
    pub doc_id: Option<String>,
    pub as_of: Option<String>,
    pub include_invalid: Option<String>,
    pub limit: Option<String>,
    pub cursor: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct ProvenanceListResponse {
    pub items: Vec<TemporalEdgeView>,
    pub next_cursor: Option<String>,
    pub as_of: DateTime<Utc>,
    pub backend: String,
}

pub async fn query_provenance(
    State(state): State<ApiState>,
    AuthUser(principal): AuthUser,
    Query(params): Query<ProvenanceQueryParams>,
) -> Result<Json<ProvenanceListResponse>, TriageError> {
    let segment = match params
        .segment
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(raw) => Some(parse_segment_str(&raw.to_ascii_uppercase())?),
        None => None,
    };
    let as_of = match params
        .as_of
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(raw) => DateTime::parse_from_rfc3339(raw)
            .map(|dt| dt.with_timezone(&Utc))
            .map_err(|_| bad_arg("as_of must be a valid RFC 3339 timestamp"))?,
        None => Utc::now(),
    };
    let include_invalid = parse_bool(params.include_invalid.as_deref(), false, "include_invalid")?;
    let limit = parse_limit(params.limit.as_deref(), 20)?;
    let cursor = match params
        .cursor
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(raw) => Some(PageCursor::decode(raw)?),
        None => None,
    };

    let page = state
        .temporal_memory
        .query_provenance(
            principal.role,
            ProvenanceQueryInput {
                q: params.q,
                segment,
                doc_id: params.doc_id,
                as_of,
                include_invalid,
                limit,
                cursor,
            },
        )
        .await?;

    Ok(Json(ProvenanceListResponse {
        items: page.items,
        next_cursor: page.next_cursor,
        as_of,
        backend: state.temporal_memory.backend_label().to_string(),
    }))
}

#[derive(Debug, Deserialize, Default)]
pub struct EpisodeListParams {
    pub episode_kind: Option<String>,
    pub segment: Option<String>,
    pub limit: Option<String>,
    pub cursor: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct EpisodeListResponse {
    pub items: Vec<TemporalEpisode>,
    pub next_cursor: Option<String>,
}

pub async fn list_episodes(
    State(state): State<ApiState>,
    RequireAdmin(_principal): RequireAdmin,
    Query(params): Query<EpisodeListParams>,
) -> Result<Json<EpisodeListResponse>, TriageError> {
    let episode_kind = match params
        .episode_kind
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(raw) => Some(EpisodeKind::parse_str(raw)?),
        None => None,
    };
    let segment = match params
        .segment
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(raw) => Some(parse_segment_str(&raw.to_ascii_uppercase())?),
        None => None,
    };
    let limit = parse_limit(params.limit.as_deref(), 20)?;
    let cursor = match params
        .cursor
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(raw) => Some(PageCursor::decode(raw)?),
        None => None,
    };

    let page = state
        .temporal_memory
        .list_episodes(EpisodeListFilter {
            episode_kind,
            segment,
            limit,
            cursor,
        })
        .await?;

    Ok(Json(EpisodeListResponse {
        items: page.items,
        next_cursor: page.next_cursor,
    }))
}

pub async fn memory_health(
    State(state): State<ApiState>,
    RequireAdmin(_principal): RequireAdmin,
) -> Result<Json<MemoryHealthReport>, TriageError> {
    let report = state.temporal_memory.health().await?;
    Ok(Json(report))
}
