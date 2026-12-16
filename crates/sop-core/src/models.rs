use crate::evidence::UnicodeScalarSpan;
use chrono::{DateTime, Utc};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::num::NonZeroU32;

fn default_true() -> bool {
    true
}

fn default_role_acl() -> Vec<String> {
    vec!["user_kantor".to_string(), "admin_sop".to_string()]
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "UPPERCASE")]
pub enum SopSegment {
    Ebis,
    Retail,
    Wibs,
    General,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SourceType {
    #[default]
    Sop,
    DomainPack,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum BlockType {
    Heading,
    Paragraph,
    CodeCli,
    Table,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CaptionStatus {
    Ok,
    Noop,
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AssetReviewStatus {
    #[default]
    PendingReview,
    Approved,
    Rejected,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct SopMetadata {
    pub doc_id: String,
    pub source_filename: String,
    pub source_file_sha256: String,
    pub segment: SopSegment,
    #[serde(default)]
    pub source_type: SourceType,
    pub doc_version: NonZeroU32,
    #[serde(default = "default_true")]
    pub is_active: bool,
    pub valid_from: DateTime<Utc>,
    pub valid_until: Option<DateTime<Utc>>,
    #[serde(default = "default_role_acl")]
    pub role_acl: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ParsedBlock {
    pub block_index: usize,
    pub block_type: BlockType,
    pub section_path: Vec<String>,
    pub section_heading: String,
    pub text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ParsedImage {
    pub order_index: usize,
    pub block_index: usize,
    pub section_path: Vec<String>,
    pub section_heading: String,
    pub filename: String,
    pub mime_type: String,
    #[serde(skip)]
    pub data: Vec<u8>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ParsedDocument {
    pub source_filename: String,
    pub source_file_sha256: String,
    pub blocks: Vec<ParsedBlock>,
    pub images: Vec<ParsedImage>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ExtractedAsset {
    pub asset_id: String,
    pub doc_id: String,
    pub doc_version: NonZeroU32,
    pub filename: String,
    pub mime_type: String,
    pub storage_uri: String,
    pub caption: String,
    pub caption_status: CaptionStatus,
    #[serde(default)]
    pub review_status: AssetReviewStatus,
    pub section_path: Vec<String>,
    pub section_heading: String,
    pub block_index: usize,
    pub order_index: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct SopChunk {
    pub chunk_id: String,
    pub chunk_index: usize,
    pub doc_id: String,
    pub source_filename: String,
    pub source_file_sha256: String,
    pub segment: SopSegment,
    #[serde(default)]
    pub source_type: SourceType,
    pub doc_version: NonZeroU32,
    #[serde(default = "default_true")]
    pub is_active: bool,
    pub valid_from: DateTime<Utc>,
    pub valid_until: Option<DateTime<Utc>>,
    #[serde(default = "default_role_acl")]
    pub role_acl: Vec<String>,
    pub section_path: Vec<String>,
    pub section_heading: String,
    pub content: String,
    pub has_code_or_cli: bool,
    pub oversized_atomic_split: bool,
    pub asset_ids: Vec<String>,
    pub asset_captions: Vec<String>,
    pub content_sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_span: Option<UnicodeScalarSpan>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct IngestResult {
    pub metadata: SopMetadata,
    pub chunks: Vec<SopChunk>,
    pub assets: Vec<ExtractedAsset>,
}
