//! sop_gap_record: idempotent SOP-gap upsert with the scrubbed query hash (spec §8.3).

use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{json, Value};
use sop_core::{scrub_secrets, SopSegment};
use uuid::Uuid;

use crate::error::{TriageError, TriageErrorCode};
use crate::mcp::registry::ToolContext;
use crate::mcp::tools::require_session_owner;
use crate::retrieval::gap_query_hash;

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SopGapArgs {
    pub segment: SopSegment,
    pub query_text: String,
    #[serde(default)]
    pub session_id: Option<Uuid>,
}

pub async fn sop_gap_record(
    context: &ToolContext<'_>,
    args: SopGapArgs,
) -> Result<Value, TriageError> {
    let scrubbed = scrub_secrets(&args.query_text).trim().to_string();
    if scrubbed.is_empty() {
        return Err(TriageError::new(
            TriageErrorCode::InvalidArgument,
            "query_text must not be empty",
        ));
    }
    if let Some(session_id) = args.session_id {
        let session = context.sessions.load(session_id).await?.ok_or_else(|| {
            TriageError::new(TriageErrorCode::SessionNotFound, "session not found")
        })?;
        require_session_owner(&session, context.principal)?;
    }
    let query_hash = gap_query_hash(Some(args.segment), &scrubbed);
    let gap = context
        .gaps
        .upsert_gap(
            args.segment,
            &query_hash,
            &scrubbed,
            args.session_id,
            context.now,
        )
        .await?;
    Ok(json!({
        "gap_id": gap.gap_id,
        "segment": gap.segment,
        "occurrence_count": gap.occurrence_count,
    }))
}
