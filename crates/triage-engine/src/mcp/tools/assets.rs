//! asset_metadata: metadata only, never bytes or a storage URI (spec §9).

use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{json, Value};
use sop_core::{scrub_secrets, AssetReviewStatus};

use crate::error::{TriageError, TriageErrorCode};
use crate::mcp::registry::ToolContext;

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AssetMetadataArgs {
    pub asset_id: String,
}

pub async fn asset_metadata(
    context: &ToolContext<'_>,
    args: AssetMetadataArgs,
) -> Result<Value, TriageError> {
    let asset = context
        .assets
        .get(&args.asset_id)
        .await?
        .ok_or_else(|| TriageError::new(TriageErrorCode::AssetNotFound, "asset not found"))?;
    let document = context
        .documents
        .get(&asset.doc_id)
        .await?
        .ok_or_else(|| TriageError::new(TriageErrorCode::AssetNotFound, "asset not found"))?;
    if !context.principal.role.is_admin() {
        let visible = asset.review_status == AssetReviewStatus::Approved
            && !document.is_archived
            && asset.doc_version == document.active_version
            && document
                .role_acl
                .iter()
                .any(|role| role == context.principal.role.as_str());
        if !visible {
            return Err(TriageError::new(
                TriageErrorCode::AssetNotFound,
                "asset not found",
            ));
        }
    }
    Ok(json!({
        "asset_id": asset.asset_id,
        "doc_id": asset.doc_id,
        "doc_version": asset.doc_version,
        "mime_type": asset.mime_type,
        "review_status": review_label(asset.review_status),
        "content_sha256": asset.content_sha256,
        "caption": scrub_secrets(&asset.caption),
        "section_heading": scrub_secrets(&asset.section_heading),
    }))
}

fn review_label(status: AssetReviewStatus) -> &'static str {
    match status {
        AssetReviewStatus::PendingReview => "pending_review",
        AssetReviewStatus::Approved => "approved",
        AssetReviewStatus::Rejected => "rejected",
    }
}
