//! Static non-DB MCP tools (spec §9). No tool spawns a process or reaches a database
//! other than the engine's own repositories.

pub mod assets;
pub mod documents;
pub mod gap;
pub mod handover;
pub mod kanban;
pub mod provenance;
pub mod search;

pub use assets::{asset_metadata, AssetMetadataArgs};
pub use documents::{document_list, DocumentListArgs};
pub use gap::{sop_gap_record, SopGapArgs};
pub use handover::{handover_note_generate, HandoverArgs};
pub use kanban::{kanban_card_lookup, KanbanCardLookupArgs};
pub use provenance::{temporal_provenance_query, TemporalProvenanceArgs};
pub use search::{sop_search, SopSearchArgs};

use crate::db::repositories::sessions::SessionRecord;
use crate::error::{TriageError, TriageErrorCode};
use crate::mcp::McpPrincipal;

/// Handover and gap mutations are owner-scoped; admin_sop is the only override.
///
/// A non-owner must not be able to tell an existing session from a missing one, so the
/// denial is the same 404-shaped SessionNotFound as an unknown id (spec §7/§11).
pub(crate) fn require_session_owner(
    session: &SessionRecord,
    principal: &McpPrincipal,
) -> Result<(), TriageError> {
    if session.user_id == principal.user_id || principal.role.is_admin() {
        Ok(())
    } else {
        Err(TriageError::new(
            TriageErrorCode::SessionNotFound,
            "session not found",
        ))
    }
}
