//! sop_search: role-scoped retrieval with approved-asset citations (spec §9).

use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{json, Value};
use sop_core::{scrub_secrets, SopSegment, SourceType};
use sop_memory_rag::MatchStatus;

use crate::error::{TriageError, TriageErrorCode};
use crate::mcp::registry::ToolContext;
use crate::retrieval::TurnQuery;

pub const DEFAULT_TOP_K: usize = 5;
pub const MIN_TOP_K: usize = 1;
pub const MAX_TOP_K: usize = 10;
pub const MAX_TOOL_EXCERPT_CHARS: usize = 600;

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SopSearchArgs {
    pub query: String,
    #[serde(default)]
    pub segment: Option<SopSegment>,
    #[serde(default)]
    pub source_type: Option<SourceType>,
    #[serde(default)]
    pub top_k: Option<usize>,
}

pub async fn sop_search(
    context: &ToolContext<'_>,
    args: SopSearchArgs,
) -> Result<Value, TriageError> {
    let top_k = args.top_k.unwrap_or(DEFAULT_TOP_K);
    if !(MIN_TOP_K..=MAX_TOP_K).contains(&top_k) {
        return Err(TriageError::new(
            TriageErrorCode::InvalidArgument,
            "top_k must be within 1..=10",
        ));
    }
    let principal = context.principal.as_principal();
    let retrieval = context
        .retrieval
        .for_turn(TurnQuery {
            principal: &principal,
            query: &args.query,
            segment: args.segment,
            source_type: args.source_type,
            include_inactive: false,
            top_k,
            session_id: None,
            now: context.now,
        })
        .await?;

    let citations = retrieval
        .citations
        .iter()
        .enumerate()
        .map(|(idx, citation)| {
            let excerpt: String = retrieval
                .prompt_chunks
                .get(idx)
                .map(|chunk| {
                    scrub_secrets(&chunk.content)
                        .chars()
                        .take(MAX_TOOL_EXCERPT_CHARS)
                        .collect()
                })
                .unwrap_or_default();
            json!({
                "doc_id": citation.doc_id,
                "source_filename": scrub_secrets(&citation.source_filename),
                "segment": citation.segment,
                "doc_version": citation.doc_version.get(),
                "section_heading": scrub_secrets(&citation.section_heading),
                "content_sha256": citation.content_sha256,
                "asset_ids": citation.asset_ids,
                "excerpt": excerpt,
            })
        })
        .collect::<Vec<Value>>();
    let status = match retrieval.status {
        MatchStatus::Matched => "matched",
        MatchStatus::NoSopMatch => "no_sop_match",
    };
    let gap = retrieval.recorded_gap.as_ref().map(|gap| {
        json!({
            "gap_id": gap.gap_id,
            "segment": gap.segment,
            "occurrence_count": gap.occurrence_count,
        })
    });
    Ok(json!({
        "status": status,
        "citations": citations,
        "gap": gap,
    }))
}
