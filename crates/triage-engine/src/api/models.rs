//! Wire DTOs for the Module #3 admin endpoints. Every response type derives
//! `Serialize`/`JsonSchema`; request types additionally use `deny_unknown_fields`.

use chrono::{DateTime, Utc};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use sop_core::{SopSegment, SourceType};

use crate::db::repositories::assets::{AssetDocPriority, AssetSort, AssetSummary};
use crate::db::repositories::documents::{DocumentFilter, DocumentSummary};
use crate::db::PageCursor;

pub fn default_limit() -> i64 {
    25
}

#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DocumentListQuery {
    pub segment: Option<SopSegment>,
    pub source_type: Option<SourceType>,
    pub q: Option<String>,
    #[serde(default)]
    pub include_archived: bool,
    #[serde(default = "default_limit")]
    pub limit: i64,
    pub cursor: Option<String>,
}

impl DocumentListQuery {
    pub fn into_filter(&self) -> DocumentFilter {
        DocumentFilter {
            segment: self.segment,
            source_type: self.source_type,
            query: self
                .q
                .as_ref()
                .map(|value| value.trim().to_string())
                .filter(|value| !value.is_empty()),
            include_archived: self.include_archived,
        }
    }

    pub fn cursor(&self) -> Result<Option<PageCursor>, crate::error::TriageError> {
        match self.cursor.as_deref() {
            Some(raw) => PageCursor::decode(raw).map(Some),
            None => Ok(None),
        }
    }
}

#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SimilarDocumentQuery {
    pub title: String,
    pub segment: Option<SopSegment>,
    #[serde(default = "default_similar_limit")]
    pub limit: i64,
}

fn default_similar_limit() -> i64 {
    5
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct DocumentSummaryDto {
    pub doc_id: String,
    pub source_filename: String,
    pub segment: SopSegment,
    pub source_type: SourceType,
    pub active_version: i32,
    pub latest_ingested_version: i32,
    pub valid_from: DateTime<Utc>,
    pub is_archived: bool,
    pub chunk_count: i32,
    pub updated_at: DateTime<Utc>,
}

impl From<DocumentSummary> for DocumentSummaryDto {
    fn from(summary: DocumentSummary) -> Self {
        Self {
            doc_id: summary.doc_id,
            source_filename: summary.source_filename,
            segment: summary.segment,
            source_type: summary.source_type,
            active_version: summary.active_version,
            latest_ingested_version: summary.latest_ingested_version,
            valid_from: summary.valid_from,
            is_archived: summary.is_archived,
            chunk_count: summary.chunk_count,
            updated_at: summary.updated_at,
        }
    }
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct DocumentListResponse {
    pub items: Vec<DocumentSummaryDto>,
    pub next_cursor: Option<String>,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct SimilarDocumentDto {
    pub doc_id: String,
    pub source_filename: String,
    pub segment: SopSegment,
    pub doc_version: u32,
    pub valid_from: DateTime<Utc>,
    pub score: f32,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct SimilarDocumentResponse {
    pub items: Vec<SimilarDocumentDto>,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct ConsistencyResponse {
    pub doc_id: String,
    pub consistent: bool,
    pub registry_version: i32,
    pub vector_version: Option<u32>,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct RegisterIngestResponse {
    pub doc_id: String,
    pub doc_version: u32,
    pub active_version: i32,
    pub points_upserted: usize,
    pub points_deactivated: u64,
    pub points_pruned: u64,
    pub assets_registered: usize,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct ArchiveDocumentResponse {
    pub doc_id: String,
    pub archived: bool,
    pub points_deactivated: u64,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct AssetSummaryDto {
    pub doc_is_archived: bool,
    pub is_active_version: bool,
    pub asset_id: String,
    pub doc_id: String,
    pub doc_version: i32,
    pub mime_type: String,
    pub content_sha256: String,
    pub caption: String,
    pub section_heading: String,
    pub review_status: String,
}

pub fn review_status_label(status: sop_core::AssetReviewStatus) -> &'static str {
    match status {
        sop_core::AssetReviewStatus::PendingReview => "pending_review",
        sop_core::AssetReviewStatus::Approved => "approved",
        sop_core::AssetReviewStatus::Rejected => "rejected",
    }
}

impl From<AssetSummary> for AssetSummaryDto {
    fn from(summary: AssetSummary) -> Self {
        Self {
            asset_id: summary.asset_id,
            doc_is_archived: summary.doc_is_archived,
            is_active_version: summary.is_active_version,
            doc_id: summary.doc_id,
            doc_version: summary.doc_version,
            mime_type: summary.mime_type,
            content_sha256: summary.content_sha256,
            caption: summary.caption,
            section_heading: summary.section_heading,
            review_status: review_status_label(summary.review_status).to_string(),
        }
    }
}

#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AssetListQuery {
    #[serde(default)]
    pub include_archived: bool,
    #[serde(default)]
    pub include_inactive_versions: bool,
    pub review_status: Option<String>,
    pub doc_id: Option<String>,
    pub segment: Option<SopSegment>,
    #[serde(default = "default_limit")]
    pub limit: i64,
    pub cursor: Option<String>,
    #[serde(default)]
    pub sort: Option<String>,
    #[serde(default)]
    pub include_doc_summary: bool,
}

impl AssetListQuery {
    pub fn sort(&self) -> Result<AssetSort, crate::error::TriageError> {
        match self.sort.as_deref() {
            None | Some("default") => Ok(AssetSort::Default),
            Some("priority") => Ok(AssetSort::Priority),
            Some(_) => Err(crate::error::TriageError::new(
                crate::error::TriageErrorCode::InvalidArgument,
                "sort must be default or priority",
            )),
        }
    }

    pub fn filter(
        &self,
    ) -> Result<crate::db::repositories::assets::AssetFilter, crate::error::TriageError> {
        let review_status = match self.review_status.as_deref() {
            Some(raw) => Some(parse_review_status_query(raw)?),
            None => None,
        };
        Ok(crate::db::repositories::assets::AssetFilter {
            exclude_archived: !self.include_archived,
            active_version_only: !self.include_inactive_versions,
            review_status,
            doc_id: self.doc_id.clone(),
            segment: self.segment,
        })
    }

    pub fn cursor(&self) -> Result<Option<PageCursor>, crate::error::TriageError> {
        match self.cursor.as_deref() {
            Some(raw) => PageCursor::decode(raw).map(Some),
            None => Ok(None),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct AdminPendingCountsResponse {
    pub pending_assets_count: i64,
    pub open_gaps_count: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct AssetDocPriorityDto {
    pub doc_id: String,
    pub source_filename: String,
    pub segment: SopSegment,
    pub doc_version: i32,
    pub pending_count: i64,
}

impl From<AssetDocPriority> for AssetDocPriorityDto {
    fn from(item: AssetDocPriority) -> Self {
        Self {
            doc_id: item.doc_id,
            source_filename: item.source_filename,
            segment: item.segment,
            doc_version: item.doc_version,
            pending_count: item.pending_count,
        }
    }
}

pub fn parse_review_status_query(
    raw: &str,
) -> Result<sop_core::AssetReviewStatus, crate::error::TriageError> {
    match raw {
        "pending_review" => Ok(sop_core::AssetReviewStatus::PendingReview),
        "approved" => Ok(sop_core::AssetReviewStatus::Approved),
        "rejected" => Ok(sop_core::AssetReviewStatus::Rejected),
        _ => Err(crate::error::TriageError::new(
            crate::error::TriageErrorCode::InvalidArgument,
            "review_status must be pending_review, approved or rejected",
        )),
    }
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReviewAssetRequest {
    pub decision: String,
    pub note: Option<String>,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct AssetListResponse {
    pub total_matching: i64,
    pub items: Vec<AssetSummaryDto>,
    pub next_cursor: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub doc_priority_summary: Option<Vec<AssetDocPriorityDto>>,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct ReviewAssetResponse {
    pub asset_id: String,
    pub review_status: String,
    pub reviewed_at: Option<DateTime<Utc>>,
    /// True only if this request published the caption to at least one index point.
    pub caption_indexed: bool,
}

// ---------------------------------------------------------------- Task 7c: auth & sessions

use uuid::Uuid;

use crate::api::sse::CitationHit;
use crate::state::TriageStage;

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LoginRequest {
    pub username: String,
    pub password: String,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct UserDto {
    pub user_id: Uuid,
    pub username: String,
    pub role: String,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct TokenResponse {
    pub access_token: String,
    pub expires_in: i64,
    pub refresh_token: String,
    pub user: UserDto,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RefreshRequest {
    pub refresh_token: String,
}

#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LogoutRequest {
    #[serde(default)]
    pub refresh_token: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CreateSessionRequest {
    #[serde(default)]
    pub segment: Option<sop_core::SopSegment>,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct SessionCreatedResponse {
    pub session_id: Uuid,
    pub stage: String,
    pub slots: serde_json::Value,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SessionListQuery {
    #[serde(default = "default_limit")]
    pub limit: i64,
    pub cursor: Option<String>,
    #[serde(default)]
    pub include_closed: bool,
}

impl SessionListQuery {
    pub fn cursor(&self) -> Result<Option<crate::db::PageCursor>, crate::error::TriageError> {
        match self.cursor.as_deref() {
            Some(raw) => crate::db::PageCursor::decode(raw).map(Some),
            None => Ok(None),
        }
    }
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct SessionSummaryDto {
    pub session_id: Uuid,
    pub stage: String,
    pub segment: Option<sop_core::SopSegment>,
    pub turn_count: i32,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub closed_at: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub symptom_preview: Option<String>,
}

impl From<crate::db::repositories::sessions::SessionSummary> for SessionSummaryDto {
    fn from(summary: crate::db::repositories::sessions::SessionSummary) -> Self {
        Self {
            session_id: summary.session_id,
            stage: summary.stage,
            segment: summary.segment,
            turn_count: summary.turn_count,
            created_at: summary.created_at,
            updated_at: summary.updated_at,
            closed_at: summary.closed_at,
            title: summary.title,
            symptom_preview: summary.symptom_preview,
        }
    }
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct SessionListResponse {
    pub items: Vec<SessionSummaryDto>,
    pub next_cursor: Option<String>,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct MessageDto {
    pub turn_index: i32,
    pub role: String,
    pub content: String,
    pub citations: Option<serde_json::Value>,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct SessionDetailResponse {
    pub session_id: Uuid,
    pub segment: Option<sop_core::SopSegment>,
    pub stage: String,
    pub verdict_kind: Option<String>,
    pub slots: serde_json::Value,
    pub fast_path: bool,
    pub closed_at: Option<DateTime<Utc>>,
    pub messages: Vec<MessageDto>,
}

#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SessionDetailQuery {
    #[serde(default)]
    pub after_turn: Option<i32>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MessageRequest {
    pub content: String,
    #[serde(default)]
    pub log_paste: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MessageQuery {
    #[serde(default)]
    pub stream: Option<bool>,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct TurnResponse {
    pub stage: TriageStage,
    pub previous_stage: TriageStage,
    pub fast_path: bool,
    pub reply: String,
    pub citations: Vec<CitationHit>,
    pub verdict_kind: Option<String>,
    pub done: bool,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct CloseSessionResponse {
    pub session_id: Uuid,
    pub closed_at: Option<DateTime<Utc>>,
    pub already_closed: bool,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct HandoverResponse {
    pub handover_id: Uuid,
    pub markdown: String,
    pub citations: serde_json::Value,
}

// ---------------------------------------------------------------- Task 7c fix round

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct MeResponse {
    pub user_id: Uuid,
    pub username: String,
    pub role: String,
    pub expires_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GapListQuery {
    pub status: Option<String>,
    pub segment: Option<sop_core::SopSegment>,
    #[serde(default = "default_limit")]
    pub limit: i64,
    pub cursor: Option<String>,
}

impl GapListQuery {
    pub fn cursor(&self) -> Result<Option<crate::db::PageCursor>, crate::error::TriageError> {
        match self.cursor.as_deref() {
            Some(raw) => crate::db::PageCursor::decode(raw).map(Some),
            None => Ok(None),
        }
    }
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct GapSummaryDto {
    pub gap_id: Uuid,
    pub session_id: Option<Uuid>,
    pub segment: sop_core::SopSegment,
    pub query_text: String,
    pub status: String,
    pub occurrence_count: i32,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct GapListResponse {
    pub items: Vec<GapSummaryDto>,
    pub next_cursor: Option<String>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GapPatchRequest {
    pub status: String,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct GapPatchResponse {
    pub gap_id: Uuid,
    pub status: String,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AuditQuery {
    pub from_seq: Option<i64>,
    pub to_seq: Option<i64>,
    pub cursor: Option<String>,
    #[serde(default = "default_limit")]
    pub limit: i64,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct AuditRecordDto {
    pub seq: i64,
    pub event_type: String,
    pub actor_user_id: Option<Uuid>,
    pub session_id: Option<Uuid>,
    pub request_id: String,
    pub payload: serde_json::Value,
    pub recorded_at: DateTime<Utc>,
    pub prev_hash: String,
    pub record_hash: String,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct AuditListResponse {
    pub items: Vec<AuditRecordDto>,
    pub next_cursor: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AuditVerifyQuery {
    pub from_seq: Option<i64>,
    pub to_seq: Option<i64>,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct AuditVerifyResponse {
    pub checked: u64,
    pub first_broken_seq: Option<i64>,
    pub head_hash: Option<String>,
}
