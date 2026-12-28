//! handover_note_generate: owner-scoped, VERDICT-only deterministic handover note (spec §9).

use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

use crate::api::handlers::sessions_analysis::build_verified_handover;
use crate::db::repositories::sessions::NewHandover;
use crate::error::{TriageError, TriageErrorCode};
use crate::mcp::registry::ToolContext;
use crate::mcp::tools::require_session_owner;

pub const HANDOVER_STAGE: &str = "VERDICT";

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HandoverArgs {
    pub session_id: Uuid,
}

pub async fn handover_note_generate(
    context: &ToolContext<'_>,
    args: HandoverArgs,
) -> Result<Value, TriageError> {
    let session = context
        .sessions
        .load(args.session_id)
        .await?
        .ok_or_else(|| TriageError::new(TriageErrorCode::SessionNotFound, "session not found"))?;
    require_session_owner(&session, context.principal)?;
    if session.stage != HANDOVER_STAGE {
        return Err(TriageError::new(
            TriageErrorCode::StageConflict,
            "a handover note is only available at VERDICT",
        ));
    }
    let built = build_verified_handover(
        &session,
        context.sessions.as_ref(),
        context.documents.as_ref(),
    )
    .await?;
    let markdown = built.markdown;
    let handover = NewHandover {
        handover_id: Uuid::new_v4(),
        session_id: session.session_id,
        created_by: context.principal.user_id,
        markdown: markdown.clone(),
        citations: built.citations_json,
        created_at: context.now,
    };
    context.sessions.insert_handover(&handover).await?;
    Ok(json!({
        "handover_id": handover.handover_id,
        "session_id": handover.session_id,
        "markdown": markdown,
    }))
}
