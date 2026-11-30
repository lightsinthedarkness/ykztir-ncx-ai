//! document_list: admin-only registry inventory; never a raw storage path (spec §9).

use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{json, Value};
use sop_core::{scrub_secrets, SopSegment};

use crate::db::repositories::documents::DocumentFilter;
use crate::error::{TriageError, TriageErrorCode};
use crate::mcp::registry::ToolContext;

pub const DEFAULT_LIMIT: i64 = 25;
pub const MAX_LIMIT: i64 = 50;

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DocumentListArgs {
    #[serde(default)]
    pub segment: Option<SopSegment>,
    #[serde(default)]
    pub include_archived: Option<bool>,
    #[serde(default)]
    pub limit: Option<i64>,
}

pub async fn document_list(
    context: &ToolContext<'_>,
    args: DocumentListArgs,
) -> Result<Value, TriageError> {
    if !context.principal.role.is_admin() {
        return Err(TriageError::new(
            TriageErrorCode::Forbidden,
            "document_list is reserved for admin_sop",
        ));
    }
    let limit = args.limit.unwrap_or(DEFAULT_LIMIT);
    if !(1..=MAX_LIMIT).contains(&limit) {
        return Err(TriageError::new(
            TriageErrorCode::InvalidArgument,
            "limit must be within 1..=50",
        ));
    }
    let filter = DocumentFilter {
        segment: args.segment,
        source_type: None,
        query: None,
        include_archived: args.include_archived.unwrap_or(false),
    };
    let page = context.documents.list(&filter, limit, None).await?;
    let items = page
        .items
        .into_iter()
        .map(|document| {
            json!({
                "doc_id": document.doc_id,
                "source_filename": scrub_secrets(&document.source_filename),
                "segment": document.segment,
                "source_type": document.source_type,
                "active_version": document.active_version,
                "latest_ingested_version": document.latest_ingested_version,
                "valid_from": document.valid_from.to_rfc3339(),
                "is_archived": document.is_archived,
                "chunk_count": document.chunk_count,
                "updated_at": document.updated_at.to_rfc3339(),
            })
        })
        .collect::<Vec<Value>>();
    Ok(json!({
        "items": items,
        "next_cursor": page.next_cursor,
    }))
}
