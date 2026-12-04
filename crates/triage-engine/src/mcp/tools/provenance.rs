//! Read-only non-DB MCP tool #6: `temporal_provenance_query` (F7 spec §5.2).
//!
//! Enforces RBAC centrally through [`crate::memory::TemporalMemoryService::query_provenance`]:
//! `user_kantor` can never read `admin_only` evaluation provenance.

use chrono::{DateTime, Utc};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::error::{TriageError, TriageErrorCode};
use crate::mcp::registry::ToolContext;
use crate::memory::{parse_segment_str, ProvenanceQueryInput};

pub const MAX_MCP_PROVENANCE_LIMIT: i64 = 20;

#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TemporalProvenanceArgs {
    /// Optional keyword / error code (e.g. `SBL-EXL-00151`, `S_ORDER`).
    #[serde(default)]
    pub q: Option<String>,
    /// Optional NCX segment (`EBIS`, `RETAIL`, `WIBS`, `GENERAL`).
    #[serde(default)]
    pub segment: Option<String>,
    /// Optional SOP document ID filter.
    #[serde(default)]
    pub doc_id: Option<String>,
    /// Optional RFC 3339 point-in-time timestamp (defaults to now).
    #[serde(default)]
    pub as_of: Option<String>,
    /// Whether to include invalidated historical edges (default false).
    #[serde(default)]
    pub include_invalid: bool,
    /// Maximum results (1..=20, default 5).
    #[serde(default)]
    pub limit: Option<i64>,
}

pub async fn temporal_provenance_query(
    ctx: &ToolContext<'_>,
    args: TemporalProvenanceArgs,
) -> Result<Value, TriageError> {
    let segment = match args
        .segment
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(raw) => Some(parse_segment_str(&raw.to_ascii_uppercase())?),
        None => None,
    };
    let as_of = match args
        .as_of
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(raw) => DateTime::parse_from_rfc3339(raw)
            .map(|dt| dt.with_timezone(&Utc))
            .map_err(|_| {
                TriageError::new(
                    TriageErrorCode::InvalidArgument,
                    "as_of must be a valid RFC 3339 timestamp",
                )
            })?,
        None => ctx.now,
    };
    let limit = match args.limit {
        Some(n) if (1..=MAX_MCP_PROVENANCE_LIMIT).contains(&n) => n,
        Some(_) => {
            return Err(TriageError::new(
                TriageErrorCode::InvalidArgument,
                format!("limit must be within 1..={MAX_MCP_PROVENANCE_LIMIT}"),
            ));
        }
        None => 5,
    };

    let page = ctx
        .temporal_memory
        .query_provenance(
            ctx.principal.role,
            ProvenanceQueryInput {
                q: args.q,
                segment,
                doc_id: args.doc_id,
                as_of,
                include_invalid: args.include_invalid,
                limit,
                cursor: None,
            },
        )
        .await?;

    Ok(json!({
        "as_of": as_of.to_rfc3339(),
        "backend": ctx.temporal_memory.backend_label(),
        "items": page.items,
        "next_cursor": page.next_cursor,
    }))
}
