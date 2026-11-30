//! handover_note_generate: owner-scoped, VERDICT-only deterministic handover note (spec §9).

use chrono::Utc;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{json, Value};
use sop_core::scrub_secrets;
use uuid::Uuid;

use crate::db::repositories::sessions::{NewHandover, SessionRecord};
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
    let markdown = build_markdown(&session);
    let handover = NewHandover {
        handover_id: Uuid::new_v4(),
        session_id: session.session_id,
        created_by: context.principal.user_id,
        markdown: markdown.clone(),
        citations: json!([]),
        created_at: Utc::now(),
    };
    context.sessions.insert_handover(&handover).await?;
    Ok(json!({
        "handover_id": handover.handover_id,
        "session_id": handover.session_id,
        "markdown": markdown,
    }))
}

/// Deterministic markdown: same session snapshot in, same note out (before scrubbing).
fn build_markdown(session: &SessionRecord) -> String {
    let slots = serde_json::to_string_pretty(&session.slots).unwrap_or_else(|_| "{}".to_string());
    let verdict = session
        .verdict_kind
        .clone()
        .unwrap_or_else(|| "unknown".to_string());
    let segment = session
        .segment
        .map(|segment| format!("{segment:?}"))
        .unwrap_or_else(|| "GENERAL".to_string());
    let markdown = format!(
        "# Handover Note - MO NCX Triage\n\n\
- Session: {session_id}\n\
- Stage: {stage}\n\
- Verdict: {verdict}\n\
- Segment: {segment}\n\
- Turns: {turns}\n\
- Created: {created}\n\
- Updated: {updated}\n\n\
## Slot State\n\n\
\u{60}\u{60}\u{60}json\n{slots}\n\u{60}\u{60}\u{60}\n\n\
## Citations\n\n\
- none recorded in the session snapshot\n\n\
## Handover Checklist\n\n\
- [ ] Verify the verdict against the latest approved SOP version.\n\
- [ ] Attach the approved screenshot/caption when one was cited.\n\
- [ ] Record the operational owner and the next review date.\n",
        session_id = session.session_id,
        stage = session.stage,
        verdict = verdict,
        segment = segment,
        turns = session.turn_count,
        created = session.created_at.to_rfc3339(),
        updated = session.updated_at.to_rfc3339(),
        slots = slots,
    );
    scrub_secrets(&markdown)
}
