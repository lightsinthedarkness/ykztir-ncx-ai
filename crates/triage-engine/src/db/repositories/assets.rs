//! `AssetRepository`: asset metadata, review gate state and the approved-id lookup
//! (spec §8.2 / §8.4; `content_sha256` binding note AGY).

use super::documents::{DocumentRepository, InMemoryDocumentRepository};
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use sop_memory_rag::SopVectorStore;
use sqlx::types::Json;
use sqlx::{PgPool, Row};
use std::sync::Arc;
use tokio::sync::Mutex;
use uuid::Uuid;

use crate::db::repositories::{
    parse_review_status, parse_segment, review_status_to_str, segment_to_str,
};
use crate::db::{clamp_limit, map_db_error, Page, PageCursor};
use crate::error::{TriageError, TriageErrorCode};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine as _;
use serde::{Deserialize, Serialize};
use sop_core::{AssetReviewStatus, SopSegment, SourceType};

pub const TOP_DOC_PRIORITY_LIMIT: i64 = 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AssetSort {
    #[default]
    Default,
    Priority,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AssetPriorityCursor {
    pub v: u8,
    pub pending_count: i64,
    pub doc_id: String,
    pub asset_id: String,
}

impl AssetPriorityCursor {
    pub fn new(pending_count: i64, doc_id: String, asset_id: String) -> Self {
        Self {
            v: 1,
            pending_count,
            doc_id,
            asset_id,
        }
    }

    pub fn encode(&self) -> String {
        let raw = serde_json::to_vec(self).unwrap_or_default();
        URL_SAFE_NO_PAD.encode(raw)
    }

    pub fn decode(raw: &str) -> Result<Self, TriageError> {
        let bytes = URL_SAFE_NO_PAD.decode(raw.trim()).map_err(|_| {
            TriageError::new(
                TriageErrorCode::InvalidArgument,
                "priority cursor is not valid base64url",
            )
        })?;
        let cursor: Self = serde_json::from_slice(&bytes).map_err(|_| {
            TriageError::new(
                TriageErrorCode::InvalidArgument,
                "priority cursor is malformed",
            )
        })?;
        if cursor.v != 1
            || cursor.pending_count < 0
            || cursor.doc_id.is_empty()
            || cursor.asset_id.is_empty()
        {
            return Err(TriageError::new(
                TriageErrorCode::InvalidArgument,
                "priority cursor is invalid",
            ));
        }
        Ok(cursor)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AssetCursor {
    Default(PageCursor),
    Priority(AssetPriorityCursor),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssetDocPriority {
    pub doc_id: String,
    pub source_filename: String,
    pub segment: SopSegment,
    pub doc_version: i32,
    pub pending_count: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssetListPage {
    pub items: Vec<AssetSummary>,
    pub next_cursor: Option<String>,
    pub total_matching: i64,
    pub doc_priority_summary: Option<Vec<AssetDocPriority>>,
}

pub const SHA256_HEX_LEN: usize = 64;
pub const SUPPORTED_MIME_TYPES: [&str; 3] = ["image/png", "image/jpeg", "image/webp"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssetUpsert {
    pub asset_id: String,
    pub doc_id: String,
    pub doc_version: i32,
    pub storage_uri: String,
    pub mime_type: String,
    pub content_sha256: String,
    pub caption: String,
    pub section_heading: String,
    pub section_path: Vec<String>,
}

impl AssetUpsert {
    pub fn validate(&self) -> Result<(), TriageError> {
        if self.asset_id.is_empty() || self.asset_id != self.asset_id.trim() {
            return Err(TriageError::new(
                TriageErrorCode::InvalidArgument,
                "asset_id must be trimmed",
            ));
        }
        if self.doc_version <= 0 {
            return Err(TriageError::new(
                TriageErrorCode::InvalidArgument,
                "asset doc_version must be > 0",
            ));
        }
        if self.storage_uri.trim().is_empty() {
            return Err(TriageError::new(
                TriageErrorCode::InvalidArgument,
                "asset storage_uri must not be empty",
            ));
        }
        if !SUPPORTED_MIME_TYPES.contains(&self.mime_type.as_str()) {
            return Err(TriageError::new(
                TriageErrorCode::InvalidArgument,
                "asset mime type is not in the serving whitelist",
            ));
        }
        if self.content_sha256.len() != SHA256_HEX_LEN
            || !self
                .content_sha256
                .chars()
                .all(|ch| ch.is_ascii_hexdigit() && !ch.is_ascii_uppercase())
        {
            return Err(TriageError::new(
                TriageErrorCode::InvalidArgument,
                "asset content_sha256 must be 64 lowercase hex characters",
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssetRecord {
    pub asset_id: String,
    pub doc_id: String,
    pub doc_version: i32,
    pub storage_uri: String,
    pub mime_type: String,
    pub content_sha256: String,
    pub caption: String,
    pub section_heading: String,
    pub review_status: AssetReviewStatus,
    pub reviewed_by: Option<Uuid>,
    pub reviewed_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssetSummary {
    pub doc_is_archived: bool,
    pub is_active_version: bool,
    pub asset_id: String,
    pub doc_id: String,
    pub doc_version: i32,
    pub mime_type: String,
    pub content_sha256: String,
    pub caption: String,
    pub section_heading: String,
    pub review_status: AssetReviewStatus,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssetFilter {
    pub review_status: Option<AssetReviewStatus>,
    pub doc_id: Option<String>,
    pub segment: Option<SopSegment>,
    pub exclude_archived: bool,
    pub active_version_only: bool,
}

impl Default for AssetFilter {
    fn default() -> Self {
        Self {
            review_status: None,
            doc_id: None,
            segment: None,
            exclude_archived: true,
            active_version_only: true,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AssetScope {
    pub exclude_archived: bool,
    pub active_version_only: bool,
}
impl Default for AssetScope {
    fn default() -> Self {
        Self {
            exclude_archived: true,
            active_version_only: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssetPageWithCount {
    pub items: Vec<AssetSummary>,
    pub next_cursor: Option<String>,
    pub total_matching: i64,
}

fn finish_page(
    mut items: Vec<AssetSummary>,
    limit: i64,
    total_matching: i64,
) -> AssetPageWithCount {
    let more = items.len() > limit as usize;
    items.truncate(limit as usize);
    let next_cursor = items.last().filter(|_| more).map(|a| {
        PageCursor {
            timestamp_micros: 0,
            id: a.asset_id.clone(),
        }
        .encode()
    });
    AssetPageWithCount {
        items,
        next_cursor,
        total_matching,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReviewDecision {
    Approve,
    Reject,
}

impl ReviewDecision {
    pub fn status(self) -> AssetReviewStatus {
        match self {
            ReviewDecision::Approve => AssetReviewStatus::Approved,
            ReviewDecision::Reject => AssetReviewStatus::Rejected,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApprovalReceipt {
    pub asset_id: String,
    pub doc_id: String,
    pub doc_version: i32,
    pub doc_revision_seq: i64,
    pub content_sha256: String,
    pub approved_caption: String,
    pub reviewed_at: DateTime<Utc>,
    pub reviewed_by: Uuid,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReviewOutcome {
    /// Only an approval authorizes publication.
    Applied(ApprovalReceipt),
    AppliedRejected {
        reviewed_at: DateTime<Utc>,
    },
    OutOfScope,
    /// The asset already carried exactly this decision (idempotent replay).
    Unchanged,
    /// A13/H10c: replay of an `Approve` on an already-approved asset via the dedicated
    /// recovery path; carries the receipt rebuilt atomically from stored
    /// `reviewed_by`/`reviewed_at` (never a fresh actor/timestamp).
    UnchangedApproved(ApprovalReceipt),
    /// The asset carried a different, already reviewed decision.
    Conflict,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaptionPublication {
    Published,
    /// The receipt was ineligible or the store updated no matching points.
    NotPublished,
}

/// A02/H10c: internal four-way outcome of a caption publication attempt so bulk review can
/// distinguish already-complete, receipt-mismatch, suppressed, and repaired publications.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaptionPublicationOutcome {
    /// Receipt valid and every matching chunk already carries the exact target caption (0 writes).
    AlreadyComplete,
    /// Guard failed: stored reviewed_at/by, receipt fields, or document revision no longer match.
    ReceiptMismatch,
    /// Receipt valid but publication is ineligible (archived/inactive scope, non-approved state,
    /// empty caption) or the store had no chunk referencing the asset to repair.
    Suppressed,
    /// At least one chunk was actually updated and written.
    Repaired,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BulkShaCandidate {
    pub asset_id: String,
    pub doc_id: String,
    pub doc_version: i32,
    pub doc_is_archived: bool,
    pub is_active_version: bool,
    pub has_stored_receipt: bool,
    pub caption: String,
    pub review_status: AssetReviewStatus,
}

struct DocumentState {
    id: String,
    archived: bool,
    version: i32,
    revision: i64,
}

impl DocumentState {
    fn admits(&self, a: &AssetRecord, scope: AssetScope) -> bool {
        a.doc_id == self.id
            && (!scope.exclude_archived || !self.archived)
            && (!scope.active_version_only || a.doc_version == self.version)
    }
}

fn missing_asset() -> TriageError {
    TriageError::new(TriageErrorCode::AssetNotFound, "asset does not exist")
}

fn receipt(
    a: &AssetRecord,
    doc: &DocumentState,
    reviewed_by: Uuid,
    reviewed_at: DateTime<Utc>,
) -> ApprovalReceipt {
    ApprovalReceipt {
        asset_id: a.asset_id.clone(),
        doc_id: a.doc_id.clone(),
        doc_version: a.doc_version,
        doc_revision_seq: doc.revision,
        content_sha256: a.content_sha256.clone(),
        approved_caption: a.caption.clone(),
        reviewed_at,
        reviewed_by,
    }
}

fn check_review(
    a: &AssetRecord,
    doc: Option<&DocumentState>,
    expected: Option<(&str, Option<&str>, AssetScope)>,
    decision: ReviewDecision,
    by: Uuid,
    at: DateTime<Utc>,
    recover_replay: bool,
) -> ReviewOutcome {
    let Some(doc) = doc.filter(|d| d.id == a.doc_id) else {
        return ReviewOutcome::OutOfScope;
    };
    if let Some((sha, id, scope)) = expected {
        if a.content_sha256 != sha || id.is_some_and(|id| id != a.doc_id) || !doc.admits(a, scope) {
            return ReviewOutcome::OutOfScope;
        }
    }
    if a.review_status == decision.status() {
        if recover_replay
            && decision == ReviewDecision::Approve
            && a.review_status == AssetReviewStatus::Approved
        {
            if let (Some(reviewed_by), Some(reviewed_at)) = (a.reviewed_by, a.reviewed_at) {
                return ReviewOutcome::UnchangedApproved(receipt(a, doc, reviewed_by, reviewed_at));
            }
        }
        return ReviewOutcome::Unchanged;
    }
    if a.review_status != AssetReviewStatus::PendingReview {
        ReviewOutcome::Conflict
    } else if decision == ReviewDecision::Reject {
        ReviewOutcome::AppliedRejected { reviewed_at: at }
    } else {
        ReviewOutcome::Applied(receipt(a, doc, by, at))
    }
}

impl ApprovalReceipt {
    async fn publish_if_current(
        &self,
        a: &AssetRecord,
        doc: &DocumentState,
        store: &dyn SopVectorStore,
    ) -> Result<CaptionPublicationOutcome, TriageError> {
        if a.reviewed_at != Some(self.reviewed_at)
            || a.reviewed_by != Some(self.reviewed_by)
            || receipt(a, doc, self.reviewed_by, self.reviewed_at) != *self
        {
            return Ok(CaptionPublicationOutcome::ReceiptMismatch);
        }
        if !doc.admits(a, AssetScope::default())
            || a.review_status != AssetReviewStatus::Approved
            || sop_core::scrub_secrets(&self.approved_caption)
                .trim()
                .is_empty()
        {
            return Ok(CaptionPublicationOutcome::Suppressed);
        }
        let version = u32::try_from(self.doc_version)
            .ok()
            .and_then(std::num::NonZeroU32::new)
            .ok_or_else(|| {
                TriageError::new(TriageErrorCode::Internal, "invalid approved asset version")
            })?;
        // H10c check-before-write: a fully published replay must not invoke the store write
        // path at all (keeps the legacy replay contract: 0 extra writes, caption_indexed=false).
        let already_published = store
            .is_asset_caption_published(
                &self.doc_id,
                version,
                &self.asset_id,
                &self.approved_caption,
            )
            .await
            .map_err(|err| {
                TriageError::new(
                    TriageErrorCode::Internal,
                    format!("failed to inspect approved asset caption: {}", err.message),
                )
            })?;
        if already_published {
            return Ok(CaptionPublicationOutcome::AlreadyComplete);
        }
        let updated = store
            .reindex_approved_asset_caption(
                &self.doc_id,
                version,
                &self.asset_id,
                &self.approved_caption,
            )
            .await
            .map_err(|err| {
                TriageError::new(
                    TriageErrorCode::Internal,
                    format!("failed to reindex approved asset caption: {}", err.message),
                )
            })?;
        Ok(if updated > 0 {
            CaptionPublicationOutcome::Repaired
        } else {
            CaptionPublicationOutcome::Suppressed
        })
    }
}

#[async_trait]
// SPEC-F4 §D5/A7 fixes `decide_review_scoped` at seven arguments plus `self`; the pinned
// trait/async_trait expansion triggers the default clippy threshold of seven.
#[allow(clippy::too_many_arguments)]
pub trait AssetRepository: Send + Sync {
    /// Inserts or updates assets. `approved`/`rejected` survives a re-ingest only when
    /// `(storage_uri, mime_type, content_sha256)` are all identical; otherwise the asset
    /// returns to `pending_review`.
    async fn upsert_many(&self, assets: &[AssetUpsert]) -> Result<usize, TriageError>;
    async fn get(&self, asset_id: &str) -> Result<Option<AssetRecord>, TriageError>;
    async fn list(
        &self,
        filter: &AssetFilter,
        limit: i64,
        cursor: Option<PageCursor>,
    ) -> Result<Page<AssetSummary>, TriageError> {
        let page = self.list_with_count(filter, limit, cursor).await?;
        Ok(Page::new(page.items, page.next_cursor))
    }
    async fn list_with_count(
        &self,
        filter: &AssetFilter,
        limit: i64,
        cursor: Option<PageCursor>,
    ) -> Result<AssetPageWithCount, TriageError>;
    async fn list_with_options(
        &self,
        filter: &AssetFilter,
        sort: AssetSort,
        include_doc_summary: bool,
        limit: i64,
        cursor: Option<AssetCursor>,
    ) -> Result<AssetListPage, TriageError>;
    async fn count_active_pending_sops(&self) -> Result<i64, TriageError>;
    async fn count(&self, filter: &AssetFilter) -> Result<i64, TriageError>;
    async fn decide_review(
        &self,
        asset_id: &str,
        decision: ReviewDecision,
        reviewed_by: Uuid,
        reviewed_at: DateTime<Utc>,
    ) -> Result<ReviewOutcome, TriageError> {
        self.apply_review(asset_id, None, decision, reviewed_by, reviewed_at)
            .await
    }
    #[allow(clippy::too_many_arguments)]
    async fn decide_review_scoped(
        &self,
        asset_id: &str,
        expected_sha256: &str,
        expected_doc_id: Option<&str>,
        scope: AssetScope,
        decision: ReviewDecision,
        reviewed_by: Uuid,
        reviewed_at: DateTime<Utc>,
    ) -> Result<ReviewOutcome, TriageError> {
        self.apply_review(
            asset_id,
            Some((expected_sha256, expected_doc_id, scope)),
            decision,
            reviewed_by,
            reviewed_at,
        )
        .await
    }
    async fn apply_review(
        &self,
        asset_id: &str,
        expected: Option<(&str, Option<&str>, AssetScope)>,
        decision: ReviewDecision,
        reviewed_by: Uuid,
        reviewed_at: DateTime<Utc>,
    ) -> Result<ReviewOutcome, TriageError>;

    /// H10c recovery replay path: identical atomic locking/guards as `decide_review`, but an
    /// `Approve` replay on an already-approved asset returns `UnchangedApproved(receipt)`
    /// rebuilt from the stored `reviewed_by`/`reviewed_at` (or `Unchanged` when absent).
    async fn decide_review_recovering(
        &self,
        asset_id: &str,
        decision: ReviewDecision,
        reviewed_by: Uuid,
        reviewed_at: DateTime<Utc>,
    ) -> Result<ReviewOutcome, TriageError> {
        self.apply_review_recovering(asset_id, None, decision, reviewed_by, reviewed_at)
            .await
    }

    #[allow(clippy::too_many_arguments)]
    async fn decide_review_scoped_recovering(
        &self,
        asset_id: &str,
        expected_sha256: &str,
        expected_doc_id: Option<&str>,
        scope: AssetScope,
        decision: ReviewDecision,
        reviewed_by: Uuid,
        reviewed_at: DateTime<Utc>,
    ) -> Result<ReviewOutcome, TriageError> {
        self.apply_review_recovering(
            asset_id,
            Some((expected_sha256, expected_doc_id, scope)),
            decision,
            reviewed_by,
            reviewed_at,
        )
        .await
    }

    async fn apply_review_recovering(
        &self,
        asset_id: &str,
        expected: Option<(&str, Option<&str>, AssetScope)>,
        decision: ReviewDecision,
        reviewed_by: Uuid,
        reviewed_at: DateTime<Utc>,
    ) -> Result<ReviewOutcome, TriageError>;

    /// Revalidate the committed receipt and exclude replacements until publication finishes.
    /// Keeps the legacy Published/NotPublished contract by collapsing the detailed outcome.
    async fn reindex_if_current(
        &self,
        receipt: &ApprovalReceipt,
        store: &dyn SopVectorStore,
    ) -> Result<CaptionPublication, TriageError> {
        Ok(
            match self.reindex_if_current_detailed(receipt, store).await? {
                CaptionPublicationOutcome::Repaired => CaptionPublication::Published,
                CaptionPublicationOutcome::AlreadyComplete
                | CaptionPublicationOutcome::ReceiptMismatch
                | CaptionPublicationOutcome::Suppressed => CaptionPublication::NotPublished,
            },
        )
    }

    /// A02/H10c: four-way classification of the publication attempt.
    async fn reindex_if_current_detailed(
        &self,
        receipt: &ApprovalReceipt,
        store: &dyn SopVectorStore,
    ) -> Result<CaptionPublicationOutcome, TriageError>;

    /// Approved asset ids for one document version filtered by the caller's roles.
    async fn approved_ids(
        &self,
        doc_id: &str,
        doc_version: i32,
        allowed_roles: &[String],
    ) -> Result<Vec<String>, TriageError>;

    /// Lists up to `limit` asset IDs matching `content_sha256` (optionally scoped to `doc_id`)
    /// so admins can bulk-review exact binary duplicates (e.g. repeated PPTX slide-master logos).
    async fn list_ids_by_sha256(
        &self,
        content_sha256: &str,
        doc_id: Option<&str>,
        limit: usize,
        scope: AssetScope,
    ) -> Result<Vec<String>, TriageError>;

    /// A01/H10c: deterministic read-only page of in-scope `pending_review` and `approved`
    /// candidates matching `content_sha256`, ordered by `asset_id ASC` after the cursor.
    async fn list_bulk_sha_candidates_page(
        &self,
        content_sha256: &str,
        doc_id: Option<&str>,
        scope: AssetScope,
        after_asset_id: Option<&str>,
        limit: usize,
    ) -> Result<Vec<BulkShaCandidate>, TriageError>;
}

// ---------------------------------------------------------------- PostgreSQL

// Keep pagination outside the shared pre-cursor predicate.
macro_rules! asset_query {
    ($select:literal,$tail:literal) => {
        concat!(
            $select,
            " FROM sop_assets a INNER JOIN sop_documents d ON d.doc_id = a.doc_id
            WHERE ($1::text IS NULL OR a.review_status=$1)
              AND ($2::text IS NULL OR a.doc_id=$2)
              AND (NOT $3 OR NOT d.is_archived)
              AND (NOT $4 OR a.doc_version=d.active_version)
              AND ($5::text IS NULL OR d.segment=$5) ",
            $tail
        )
    };
}

#[derive(Clone)]
pub struct SqlxAssetRepository {
    pool: PgPool,
}

impl SqlxAssetRepository {
    pub(crate) async fn upsert_many_in_tx(
        tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
        assets: &[AssetUpsert],
    ) -> Result<usize, TriageError> {
        for asset in assets {
            asset.validate()?;
        }
        for asset in assets {
            sqlx::query(
                "INSERT INTO sop_assets \
                 (asset_id, doc_id, doc_version, storage_uri, mime_type, content_sha256, caption, \
                  section_heading, section_path) \
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9) \
                 ON CONFLICT (asset_id) DO UPDATE SET \
                   doc_version = EXCLUDED.doc_version, \
                   storage_uri = EXCLUDED.storage_uri, \
                   mime_type = EXCLUDED.mime_type, \
                   content_sha256 = EXCLUDED.content_sha256, \
                   caption = EXCLUDED.caption, \
                   section_heading = EXCLUDED.section_heading, \
                   section_path = EXCLUDED.section_path, \
                   review_status = CASE \
                     WHEN (sop_assets.storage_uri, sop_assets.mime_type, sop_assets.content_sha256) = \
                          (EXCLUDED.storage_uri, EXCLUDED.mime_type, EXCLUDED.content_sha256) \
                     THEN sop_assets.review_status ELSE 'pending_review' END, \
                   reviewed_by = CASE \
                     WHEN (sop_assets.storage_uri, sop_assets.mime_type, sop_assets.content_sha256) = \
                          (EXCLUDED.storage_uri, EXCLUDED.mime_type, EXCLUDED.content_sha256) \
                     THEN sop_assets.reviewed_by ELSE NULL END, \
                   reviewed_at = CASE \
                     WHEN (sop_assets.storage_uri, sop_assets.mime_type, sop_assets.content_sha256) = \
                          (EXCLUDED.storage_uri, EXCLUDED.mime_type, EXCLUDED.content_sha256) \
                     THEN sop_assets.reviewed_at ELSE NULL END",
            )
            .bind(&asset.asset_id)
            .bind(&asset.doc_id)
            .bind(asset.doc_version)
            .bind(&asset.storage_uri)
            .bind(&asset.mime_type)
            .bind(&asset.content_sha256)
            .bind(&asset.caption)
            .bind(&asset.section_heading)
            .bind(Json(&asset.section_path))
            .execute(&mut **tx)
            .await
            .map_err(|err| map_db_error("upsert asset", err))?;
        }

        Ok(assets.len())
    }

    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    async fn count_on(
        conn: &mut sqlx::PgConnection,
        filter: &AssetFilter,
    ) -> Result<i64, TriageError> {
        sqlx::query_scalar(asset_query!("SELECT COUNT(*)", ""))
            .bind(filter.review_status.map(review_status_to_str))
            .bind(filter.doc_id.as_deref())
            .bind(filter.exclude_archived)
            .bind(filter.active_version_only)
            .bind(filter.segment.map(segment_to_str))
            .fetch_one(conn)
            .await
            .map_err(|err| map_db_error("count assets", err))
    }

    // Match ingest's document -> asset lock order. Discovery alone cannot establish the join.
    async fn lock_pair(
        tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
        asset_id: &str,
        expected_doc_id: Option<&str>,
    ) -> Result<(Option<DocumentState>, Option<AssetRecord>), TriageError> {
        let id = match expected_doc_id {
            Some(id) => id.to_string(),
            None => sqlx::query_scalar("SELECT doc_id FROM sop_assets WHERE asset_id=$1")
                .bind(asset_id)
                .fetch_optional(&mut **tx)
                .await
                .map_err(|e| map_db_error("discover asset document", e))?
                .ok_or_else(missing_asset)?,
        };
        let doc=sqlx::query("SELECT doc_id,is_archived,active_version,revision_seq FROM sop_documents WHERE doc_id=$1 FOR UPDATE")
            .bind(&id).fetch_optional(&mut **tx).await.map_err(|e|map_db_error("lock asset document",e))?
            .map(|r| DocumentState{id:r.get("doc_id"),archived:r.get("is_archived"),version:r.get("active_version"),revision:r.get("revision_seq")});
        let row=sqlx::query("SELECT asset_id,doc_id,doc_version,storage_uri,mime_type,content_sha256,caption,section_heading,review_status,reviewed_by,reviewed_at
            FROM sop_assets WHERE asset_id=$1 FOR UPDATE")
            .bind(asset_id).fetch_optional(&mut **tx).await.map_err(|e|map_db_error("lock asset",e))?;
        Ok((doc, row.as_ref().map(Self::row_to_record).transpose()?))
    }

    fn row_to_record(row: &sqlx::postgres::PgRow) -> Result<AssetRecord, TriageError> {
        Ok(AssetRecord {
            asset_id: row.get("asset_id"),
            doc_id: row.get("doc_id"),
            doc_version: row.get("doc_version"),
            storage_uri: row.get("storage_uri"),
            mime_type: row.get("mime_type"),
            content_sha256: row.get("content_sha256"),
            caption: row.get("caption"),
            section_heading: row.get("section_heading"),
            review_status: parse_review_status(&row.get::<String, _>("review_status"))?,
            reviewed_by: row.get("reviewed_by"),
            reviewed_at: row.get("reviewed_at"),
        })
    }

    async fn apply_review_with_replay(
        &self,
        asset_id: &str,
        expected: Option<(&str, Option<&str>, AssetScope)>,
        decision: ReviewDecision,
        reviewed_by: Uuid,
        reviewed_at: DateTime<Utc>,
        recover_replay: bool,
    ) -> Result<ReviewOutcome, TriageError> {
        let mut tx = self
            .pool
            .begin_with("BEGIN ISOLATION LEVEL READ COMMITTED")
            .await
            .map_err(|e| map_db_error("begin asset review", e))?;
        let (doc, row) =
            Self::lock_pair(&mut tx, asset_id, expected.and_then(|(_, id, _)| id)).await?;
        let a = row.ok_or_else(missing_asset)?;
        let mut outcome = check_review(
            &a,
            doc.as_ref(),
            expected,
            decision,
            reviewed_by,
            reviewed_at,
            recover_replay,
        );
        let timestamp = match &mut outcome {
            ReviewOutcome::Applied(r) => Some(&mut r.reviewed_at),
            ReviewOutcome::AppliedRejected { reviewed_at } => Some(reviewed_at),
            _ => None,
        };
        if let Some(timestamp) = timestamp {
            // Both decision types must reflect PostgreSQL's actual precision.
            *timestamp = sqlx::query_scalar(
                "UPDATE sop_assets SET review_status=$2,reviewed_by=$3,reviewed_at=$4
                 WHERE asset_id=$1 RETURNING reviewed_at",
            )
            .bind(asset_id)
            .bind(review_status_to_str(decision.status()))
            .bind(reviewed_by)
            .bind(reviewed_at)
            .fetch_one(&mut *tx)
            .await
            .map_err(|e| map_db_error("store asset review", e))?;
        }
        tx.commit()
            .await
            .map_err(|e| map_db_error("commit asset review", e))?;
        Ok(outcome)
    }
}

#[async_trait]
impl AssetRepository for SqlxAssetRepository {
    /// Invariant (F4-FINAL-L5): production ingest always promotes through
    /// `promote_in_tx`, which calls `upsert_many_in_tx` inside the transaction that
    /// already locked the document row; this standalone entry point intentionally
    /// does not pre-lock `sop_documents` and keeps the pool default isolation.
    async fn upsert_many(&self, assets: &[AssetUpsert]) -> Result<usize, TriageError> {
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|err| map_db_error("begin asset upsert", err))?;
        let count = Self::upsert_many_in_tx(&mut tx, assets).await?;
        tx.commit()
            .await
            .map_err(|err| map_db_error("commit asset upsert", err))?;
        Ok(count)
    }

    async fn get(&self, asset_id: &str) -> Result<Option<AssetRecord>, TriageError> {
        let row = sqlx::query("SELECT asset_id, doc_id, doc_version, storage_uri, mime_type, content_sha256, caption, section_heading, review_status, reviewed_by, reviewed_at FROM sop_assets WHERE asset_id = $1")
        .bind(asset_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(|err| map_db_error("get asset", err))?;
        match row {
            Some(row) => Self::row_to_record(&row).map(Some),
            None => Ok(None),
        }
    }

    async fn count(&self, filter: &AssetFilter) -> Result<i64, TriageError> {
        let mut conn = self
            .pool
            .acquire()
            .await
            .map_err(|e| map_db_error("acquire asset count", e))?;
        Self::count_on(&mut conn, filter).await
    }
    async fn list_with_count(
        &self,
        filter: &AssetFilter,
        limit: i64,
        cursor: Option<PageCursor>,
    ) -> Result<AssetPageWithCount, TriageError> {
        let page = self
            .list_with_options(
                filter,
                AssetSort::Default,
                false,
                limit,
                cursor.map(AssetCursor::Default),
            )
            .await?;
        Ok(AssetPageWithCount {
            items: page.items,
            next_cursor: page.next_cursor,
            total_matching: page.total_matching,
        })
    }

    async fn count_active_pending_sops(&self) -> Result<i64, TriageError> {
        sqlx::query_scalar(
            "SELECT COUNT(*) \
             FROM sop_assets a \
             INNER JOIN sop_documents d ON d.doc_id = a.doc_id \
             WHERE d.source_type = 'sop' \
               AND NOT d.is_archived \
               AND a.doc_version = d.active_version \
               AND a.review_status = 'pending_review'",
        )
        .fetch_one(&self.pool)
        .await
        .map_err(|e| map_db_error("count active pending sop assets", e))
    }

    async fn list_with_options(
        &self,
        filter: &AssetFilter,
        sort: AssetSort,
        include_doc_summary: bool,
        limit: i64,
        cursor: Option<AssetCursor>,
    ) -> Result<AssetListPage, TriageError> {
        let limit = clamp_limit(limit);
        let mut tx = self
            .pool
            .begin_with("BEGIN TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY")
            .await
            .map_err(|e| map_db_error("begin asset snapshot", e))?;
        let (items, next_cursor, total) = match sort {
            AssetSort::Default => {
                let cursor_id = match cursor {
                    Some(AssetCursor::Default(c)) => Some(c.id),
                    Some(AssetCursor::Priority(_)) => {
                        return Err(TriageError::new(
                            TriageErrorCode::InvalidArgument,
                            "cursor mode does not match sort=default",
                        ))
                    }
                    None => None,
                };
                let rows = sqlx::query(asset_query!(
                    "SELECT a.asset_id,a.doc_id,a.doc_version,a.mime_type,a.content_sha256,a.caption,
                      a.section_heading,a.review_status,d.is_archived,a.doc_version=d.active_version AS is_active_version",
                    "AND ($6::text IS NULL OR a.asset_id < $6) ORDER BY a.asset_id DESC LIMIT $7"
                ))
                .bind(filter.review_status.map(review_status_to_str))
                .bind(filter.doc_id.as_deref())
                .bind(filter.exclude_archived)
                .bind(filter.active_version_only)
                .bind(filter.segment.map(segment_to_str))
                .bind(cursor_id)
                .bind(limit + 1)
                .fetch_all(&mut *tx)
                .await
                .map_err(|e| map_db_error("list assets", e))?;
                let total = Self::count_on(&mut tx, filter).await?;
                let mut items = Vec::with_capacity(rows.len());
                for row in rows {
                    items.push(AssetSummary {
                        asset_id: row.get("asset_id"),
                        doc_id: row.get("doc_id"),
                        doc_version: row.get("doc_version"),
                        mime_type: row.get("mime_type"),
                        content_sha256: row.get("content_sha256"),
                        caption: row.get("caption"),
                        section_heading: row.get("section_heading"),
                        review_status: parse_review_status(&row.get::<String, _>("review_status"))?,
                        doc_is_archived: row.get("is_archived"),
                        is_active_version: row.get("is_active_version"),
                    });
                }
                let page = finish_page(items, limit, total);
                (page.items, page.next_cursor, page.total_matching)
            }
            AssetSort::Priority => {
                let p_cursor = match cursor {
                    Some(AssetCursor::Priority(c)) => Some(c),
                    Some(AssetCursor::Default(_)) => {
                        return Err(TriageError::new(
                            TriageErrorCode::InvalidArgument,
                            "cursor mode does not match sort=priority",
                        ))
                    }
                    None => None,
                };
                let c_cnt = p_cursor.as_ref().map(|c| c.pending_count);
                let c_doc = p_cursor.as_ref().map(|c| c.doc_id.as_str());
                let c_asset = p_cursor.as_ref().map(|c| c.asset_id.as_str());
                let rows = sqlx::query(
                    "WITH pending_counts AS ( \
                       SELECT a2.doc_id, COUNT(*)::bigint AS pending_count \
                       FROM sop_assets a2 \
                       INNER JOIN sop_documents d2 ON d2.doc_id = a2.doc_id \
                       WHERE d2.source_type = 'sop' \
                         AND NOT d2.is_archived \
                         AND a2.doc_version = d2.active_version \
                         AND a2.review_status = 'pending_review' \
                       GROUP BY a2.doc_id \
                     ) \
                     SELECT a.asset_id, a.doc_id, a.doc_version, a.mime_type, a.content_sha256, \
                            a.caption, a.section_heading, a.review_status, d.is_archived, \
                            (a.doc_version = d.active_version) AS is_active_version, \
                            COALESCE(pc.pending_count, 0)::bigint AS doc_pending_count \
                     FROM sop_assets a \
                     INNER JOIN sop_documents d ON d.doc_id = a.doc_id \
                     LEFT JOIN pending_counts pc ON pc.doc_id = a.doc_id \
                     WHERE d.source_type = 'sop' \
                       AND NOT d.is_archived \
                       AND a.doc_version = d.active_version \
                       AND ($1::text IS NULL OR a.review_status = $1) \
                       AND ($2::text IS NULL OR a.doc_id = $2) \
                       AND ($3::text IS NULL OR d.segment = $3) \
                       AND ($4::bigint IS NULL OR \
                            COALESCE(pc.pending_count, 0) < $4 OR \
                            (COALESCE(pc.pending_count, 0) = $4 AND a.doc_id > $5) OR \
                            (COALESCE(pc.pending_count, 0) = $4 AND a.doc_id = $5 AND a.asset_id < $6)) \
                     ORDER BY doc_pending_count DESC, a.doc_id ASC, a.asset_id DESC \
                     LIMIT $7",
                )
                .bind(filter.review_status.map(review_status_to_str))
                .bind(filter.doc_id.as_deref())
                .bind(filter.segment.map(segment_to_str))
                .bind(c_cnt)
                .bind(c_doc)
                .bind(c_asset)
                .bind(limit + 1)
                .fetch_all(&mut *tx)
                .await
                .map_err(|e| map_db_error("list prioritized assets", e))?;
                let total: i64 = sqlx::query_scalar(
                    "SELECT COUNT(*) \
                     FROM sop_assets a \
                     INNER JOIN sop_documents d ON d.doc_id = a.doc_id \
                     WHERE d.source_type = 'sop' \
                       AND NOT d.is_archived \
                       AND a.doc_version = d.active_version \
                       AND ($1::text IS NULL OR a.review_status = $1) \
                       AND ($2::text IS NULL OR a.doc_id = $2) \
                       AND ($3::text IS NULL OR d.segment = $3)",
                )
                .bind(filter.review_status.map(review_status_to_str))
                .bind(filter.doc_id.as_deref())
                .bind(filter.segment.map(segment_to_str))
                .fetch_one(&mut *tx)
                .await
                .map_err(|e| map_db_error("count prioritized assets", e))?;
                let more = rows.len() > limit as usize;
                let mut pairs = Vec::with_capacity(rows.len());
                for row in rows {
                    pairs.push((
                        row.get::<i64, _>("doc_pending_count"),
                        AssetSummary {
                            asset_id: row.get("asset_id"),
                            doc_id: row.get("doc_id"),
                            doc_version: row.get("doc_version"),
                            mime_type: row.get("mime_type"),
                            content_sha256: row.get("content_sha256"),
                            caption: row.get("caption"),
                            section_heading: row.get("section_heading"),
                            review_status: parse_review_status(
                                &row.get::<String, _>("review_status"),
                            )?,
                            doc_is_archived: row.get("is_archived"),
                            is_active_version: row.get("is_active_version"),
                        },
                    ));
                }
                pairs.truncate(limit as usize);
                let next_cursor = pairs.last().filter(|_| more).map(|(cnt, last)| {
                    AssetPriorityCursor::new(*cnt, last.doc_id.clone(), last.asset_id.clone())
                        .encode()
                });
                let items = pairs.into_iter().map(|(_, s)| s).collect();
                (items, next_cursor, total)
            }
        };
        let doc_priority_summary = if include_doc_summary {
            let summary_rows = sqlx::query(
                "SELECT d.doc_id, d.source_filename, d.segment, d.active_version, \
                        COUNT(*)::bigint AS pending_count \
                 FROM sop_assets a \
                 INNER JOIN sop_documents d ON d.doc_id = a.doc_id \
                 WHERE d.source_type = 'sop' \
                   AND NOT d.is_archived \
                   AND a.doc_version = d.active_version \
                   AND a.review_status = 'pending_review' \
                   AND ($1::text IS NULL OR d.doc_id = $1) \
                   AND ($2::text IS NULL OR d.segment = $2) \
                 GROUP BY d.doc_id, d.source_filename, d.segment, d.active_version \
                 ORDER BY pending_count DESC, d.doc_id ASC \
                 LIMIT $3",
            )
            .bind(filter.doc_id.as_deref())
            .bind(filter.segment.map(segment_to_str))
            .bind(TOP_DOC_PRIORITY_LIMIT)
            .fetch_all(&mut *tx)
            .await
            .map_err(|e| map_db_error("doc priority summary", e))?;
            let mut summary = Vec::with_capacity(summary_rows.len());
            for row in summary_rows {
                summary.push(AssetDocPriority {
                    doc_id: row.get("doc_id"),
                    source_filename: row.get("source_filename"),
                    segment: parse_segment(&row.get::<String, _>("segment"))?,
                    doc_version: row.get("active_version"),
                    pending_count: row.get("pending_count"),
                });
            }
            Some(summary)
        } else {
            None
        };
        tx.commit()
            .await
            .map_err(|e| map_db_error("commit asset snapshot", e))?;
        Ok(AssetListPage {
            items,
            next_cursor,
            total_matching: total,
            doc_priority_summary,
        })
    }

    async fn apply_review(
        &self,
        asset_id: &str,
        expected: Option<(&str, Option<&str>, AssetScope)>,
        decision: ReviewDecision,
        reviewed_by: Uuid,
        reviewed_at: DateTime<Utc>,
    ) -> Result<ReviewOutcome, TriageError> {
        self.apply_review_with_replay(
            asset_id,
            expected,
            decision,
            reviewed_by,
            reviewed_at,
            false,
        )
        .await
    }

    async fn apply_review_recovering(
        &self,
        asset_id: &str,
        expected: Option<(&str, Option<&str>, AssetScope)>,
        decision: ReviewDecision,
        reviewed_by: Uuid,
        reviewed_at: DateTime<Utc>,
    ) -> Result<ReviewOutcome, TriageError> {
        self.apply_review_with_replay(asset_id, expected, decision, reviewed_by, reviewed_at, true)
            .await
    }

    /// Invariant (F4-FINAL-L5): runs at the pool default READ COMMITTED isolation,
    /// consistent with `apply_review`, and holds the `FOR UPDATE` row locks across
    /// the vector write so concurrent document writers wait for publication to
    /// finish; accepted N5 trade-off for low-volume internal admin traffic.
    async fn reindex_if_current_detailed(
        &self,
        receipt: &ApprovalReceipt,
        store: &dyn SopVectorStore,
    ) -> Result<CaptionPublicationOutcome, TriageError> {
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|e| map_db_error("begin caption publication", e))?;
        let (doc, row) = Self::lock_pair(&mut tx, &receipt.asset_id, Some(&receipt.doc_id)).await?;
        // ON CONFLICT DO UPDATE and document writers must wait until the vector write completes.
        let publication = if let (Some(doc), Some(row)) = (doc, row) {
            receipt.publish_if_current(&row, &doc, store).await?
        } else {
            CaptionPublicationOutcome::ReceiptMismatch
        };
        tx.commit()
            .await
            .map_err(|e| map_db_error("finish caption publication", e))?;
        Ok(publication)
    }

    async fn approved_ids(
        &self,
        doc_id: &str,
        doc_version: i32,
        allowed_roles: &[String],
    ) -> Result<Vec<String>, TriageError> {
        let rows = sqlx::query(
            "SELECT a.asset_id FROM sop_assets a \
             JOIN sop_documents d ON d.doc_id = a.doc_id \
             WHERE a.doc_id = $1 AND a.doc_version = $2 AND a.review_status = 'approved' \
               AND d.is_archived = FALSE AND d.active_version = a.doc_version \
               AND d.role_acl ?| $3 \
             ORDER BY a.asset_id",
        )
        .bind(doc_id)
        .bind(doc_version)
        .bind(allowed_roles)
        .fetch_all(&self.pool)
        .await
        .map_err(|err| map_db_error("list approved assets", err))?;
        Ok(rows
            .iter()
            .map(|row| row.get::<String, _>("asset_id"))
            .collect())
    }

    async fn list_ids_by_sha256(
        &self,
        content_sha256: &str,
        doc_id: Option<&str>,
        limit: usize,
        scope: AssetScope,
    ) -> Result<Vec<String>, TriageError> {
        let capped = limit.clamp(1, 500) as i64;
        let rows = sqlx::query(asset_query!(
            "SELECT a.asset_id",
            "AND a.content_sha256=$6 ORDER BY a.asset_id ASC LIMIT $7"
        ))
        .bind("pending_review")
        .bind(doc_id)
        .bind(scope.exclude_archived)
        .bind(scope.active_version_only)
        .bind(None::<&str>)
        .bind(content_sha256)
        .bind(capped)
        .fetch_all(&self.pool)
        .await
        .map_err(|err| map_db_error("list assets by sha256", err))?;
        Ok(rows
            .iter()
            .map(|row| row.get::<String, _>("asset_id"))
            .collect())
    }

    async fn list_bulk_sha_candidates_page(
        &self,
        content_sha256: &str,
        doc_id: Option<&str>,
        scope: AssetScope,
        after_asset_id: Option<&str>,
        limit: usize,
    ) -> Result<Vec<BulkShaCandidate>, TriageError> {
        let capped = limit.clamp(1, 500) as i64;
        let rows = sqlx::query(
            "SELECT a.asset_id, a.doc_id, a.doc_version, a.caption, a.review_status, \
                    d.is_archived AS doc_is_archived, \
                    (d.active_version = a.doc_version) AS is_active_version, \
                    (a.reviewed_by IS NOT NULL AND a.reviewed_at IS NOT NULL) AS has_stored_receipt \
             FROM sop_assets a INNER JOIN sop_documents d ON d.doc_id = a.doc_id \
             WHERE a.content_sha256 = $1 \
               AND ($2::text IS NULL OR a.doc_id = $2) \
               AND (NOT $3 OR NOT d.is_archived) \
               AND (NOT $4 OR a.doc_version = d.active_version) \
               AND a.review_status IN ('pending_review', 'approved') \
               AND ($5::text IS NULL OR a.asset_id > $5) \
             ORDER BY a.asset_id ASC \
             LIMIT $6",
        )
        .bind(content_sha256)
        .bind(doc_id)
        .bind(scope.exclude_archived)
        .bind(scope.active_version_only)
        .bind(after_asset_id)
        .bind(capped)
        .fetch_all(&self.pool)
        .await
        .map_err(|err| map_db_error("list bulk sha candidates", err))?;
        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            out.push(BulkShaCandidate {
                asset_id: row.get("asset_id"),
                doc_id: row.get("doc_id"),
                doc_version: row.get("doc_version"),
                doc_is_archived: row.get("doc_is_archived"),
                is_active_version: row.get("is_active_version"),
                has_stored_receipt: row.get("has_stored_receipt"),
                caption: row.get("caption"),
                review_status: parse_review_status(&row.get::<String, _>("review_status"))?,
            });
        }
        Ok(out)
    }
}

// ---------------------------------------------------------------- in-memory fake

#[derive(Debug, Default)]
pub struct InMemoryAssetRepository {
    documents: Option<Arc<InMemoryDocumentRepository>>,
    assets: Mutex<Vec<AssetRecord>>,
}

impl InMemoryAssetRepository {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_documents(documents: Arc<InMemoryDocumentRepository>) -> Self {
        Self {
            documents: Some(documents),
            ..Self::default()
        }
    }

    async fn document(&self, asset: &AssetRecord) -> Result<Option<DocumentState>, TriageError> {
        let Some(repo) = &self.documents else {
            // Unlinked fixtures are confined to isolated repository tests.
            return Ok(Some(DocumentState {
                id: asset.doc_id.clone(),
                archived: false,
                version: asset.doc_version,
                revision: 0,
            }));
        };
        Ok(repo.get(&asset.doc_id).await?.map(|doc| DocumentState {
            id: doc.doc_id,
            archived: doc.is_archived,
            version: doc.active_version,
            // Offline document records have an update timestamp instead of a SQL sequence.
            revision: doc.updated_at.timestamp_micros(),
        }))
    }
    pub async fn all(&self) -> Vec<AssetRecord> {
        self.assets.lock().await.clone()
    }

    /// Test-only seeding of a raw row (lets the gate be exercised with payloads the
    /// validating upsert would refuse, e.g. a non-whitelisted mime type).
    pub async fn seed(&self, record: AssetRecord) {
        self.assets.lock().await.push(record);
    }

    async fn apply_review_with_replay(
        &self,
        asset_id: &str,
        expected: Option<(&str, Option<&str>, AssetScope)>,
        decision: ReviewDecision,
        reviewed_by: Uuid,
        reviewed_at: DateTime<Utc>,
        recover_replay: bool,
    ) -> Result<ReviewOutcome, TriageError> {
        let mut assets = self.assets.lock().await;
        let a = assets
            .iter_mut()
            .find(|a| a.asset_id == asset_id)
            .ok_or_else(missing_asset)?;
        let doc = self.document(a).await?;
        let outcome = check_review(
            a,
            doc.as_ref(),
            expected,
            decision,
            reviewed_by,
            reviewed_at,
            recover_replay,
        );
        if matches!(
            outcome,
            ReviewOutcome::Applied(_) | ReviewOutcome::AppliedRejected { .. }
        ) {
            a.review_status = decision.status();
            a.reviewed_at = Some(reviewed_at);
            a.reviewed_by = Some(reviewed_by);
        }
        Ok(outcome)
    }
}

#[async_trait]
impl AssetRepository for InMemoryAssetRepository {
    async fn upsert_many(&self, assets: &[AssetUpsert]) -> Result<usize, TriageError> {
        for asset in assets {
            asset.validate()?;
        }
        let mut stored = self.assets.lock().await;
        for asset in assets {
            match stored
                .iter_mut()
                .find(|existing| existing.asset_id == asset.asset_id)
            {
                Some(existing) => {
                    let unchanged = existing.storage_uri == asset.storage_uri
                        && existing.mime_type == asset.mime_type
                        && existing.content_sha256 == asset.content_sha256;
                    existing.doc_version = asset.doc_version;
                    existing.storage_uri = asset.storage_uri.clone();
                    existing.mime_type = asset.mime_type.clone();
                    existing.content_sha256 = asset.content_sha256.clone();
                    existing.caption = asset.caption.clone();
                    existing.section_heading = asset.section_heading.clone();
                    if !unchanged {
                        existing.review_status = AssetReviewStatus::PendingReview;
                        existing.reviewed_by = None;
                        existing.reviewed_at = None;
                    }
                }
                None => stored.push(AssetRecord {
                    asset_id: asset.asset_id.clone(),
                    doc_id: asset.doc_id.clone(),
                    doc_version: asset.doc_version,
                    storage_uri: asset.storage_uri.clone(),
                    mime_type: asset.mime_type.clone(),
                    content_sha256: asset.content_sha256.clone(),
                    caption: asset.caption.clone(),
                    section_heading: asset.section_heading.clone(),
                    review_status: AssetReviewStatus::PendingReview,
                    reviewed_by: None,
                    reviewed_at: None,
                }),
            }
        }
        Ok(assets.len())
    }

    async fn get(&self, asset_id: &str) -> Result<Option<AssetRecord>, TriageError> {
        Ok(self
            .assets
            .lock()
            .await
            .iter()
            .find(|asset| asset.asset_id == asset_id)
            .cloned())
    }

    async fn list_with_count(
        &self,
        filter: &AssetFilter,
        limit: i64,
        cursor: Option<PageCursor>,
    ) -> Result<AssetPageWithCount, TriageError> {
        let page = self
            .list_with_options(
                filter,
                AssetSort::Default,
                false,
                limit,
                cursor.map(AssetCursor::Default),
            )
            .await?;
        Ok(AssetPageWithCount {
            items: page.items,
            next_cursor: page.next_cursor,
            total_matching: page.total_matching,
        })
    }

    async fn count_active_pending_sops(&self) -> Result<i64, TriageError> {
        let assets = self.assets.lock().await;
        let mut count = 0i64;
        for a in assets.iter() {
            if a.review_status != AssetReviewStatus::PendingReview {
                continue;
            }
            let Some(repo) = &self.documents else {
                count += 1;
                continue;
            };
            if let Some(doc) = repo.get(&a.doc_id).await? {
                if doc.source_type == SourceType::Sop
                    && !doc.is_archived
                    && a.doc_version == doc.active_version
                {
                    count += 1;
                }
            }
        }
        Ok(count)
    }

    async fn list_with_options(
        &self,
        filter: &AssetFilter,
        sort: AssetSort,
        include_doc_summary: bool,
        limit: i64,
        cursor: Option<AssetCursor>,
    ) -> Result<AssetListPage, TriageError> {
        use std::collections::HashMap;
        let limit = clamp_limit(limit);
        let assets = self.assets.lock().await;

        let mut doc_cache: HashMap<String, Option<(SourceType, String, SopSegment, i32, bool)>> =
            HashMap::new();
        for a in assets.iter() {
            if doc_cache.contains_key(&a.doc_id) {
                continue;
            }
            let entry = if let Some(repo) = &self.documents {
                repo.get(&a.doc_id).await?.map(|d| {
                    (
                        d.source_type,
                        d.source_filename,
                        d.segment,
                        d.active_version,
                        d.is_archived,
                    )
                })
            } else {
                Some((
                    SourceType::Sop,
                    format!("{}.docx", a.doc_id),
                    SopSegment::General,
                    a.doc_version,
                    false,
                ))
            };
            doc_cache.insert(a.doc_id.clone(), entry);
        }

        // Compute active pending counts per active non-archived `source_type = 'sop'` document.
        let mut pending_counts: HashMap<String, i64> = HashMap::new();
        for a in assets.iter() {
            if a.review_status != AssetReviewStatus::PendingReview {
                continue;
            }
            if let Some(Some((source_type, _, _, active_ver, archived))) = doc_cache.get(&a.doc_id)
            {
                if *source_type == SourceType::Sop && !*archived && a.doc_version == *active_ver {
                    *pending_counts.entry(a.doc_id.clone()).or_insert(0) += 1;
                }
            }
        }

        let (items, next_cursor, total) = match sort {
            AssetSort::Default => {
                let page_cursor = match cursor {
                    Some(AssetCursor::Default(c)) => Some(c),
                    Some(AssetCursor::Priority(_)) => {
                        return Err(TriageError::new(
                            TriageErrorCode::InvalidArgument,
                            "cursor mode does not match sort=default",
                        ))
                    }
                    None => None,
                };
                let scope = AssetScope {
                    exclude_archived: filter.exclude_archived,
                    active_version_only: filter.active_version_only,
                };
                let mut total = 0;
                let mut items = Vec::new();
                for a in assets.iter() {
                    if filter.review_status.is_some_and(|s| a.review_status != s)
                        || filter.doc_id.as_ref().is_some_and(|id| a.doc_id != *id)
                    {
                        continue;
                    }
                    let Some(Some((_, _, segment, active_ver, archived))) =
                        doc_cache.get(&a.doc_id)
                    else {
                        continue;
                    };
                    if filter.segment.is_some_and(|seg| *segment != seg)
                        || (scope.exclude_archived && *archived)
                        || (scope.active_version_only && a.doc_version != *active_ver)
                    {
                        continue;
                    }
                    total += 1;
                    if page_cursor.as_ref().is_some_and(|c| a.asset_id >= c.id) {
                        continue;
                    }
                    items.push(AssetSummary {
                        asset_id: a.asset_id.clone(),
                        doc_id: a.doc_id.clone(),
                        doc_version: a.doc_version,
                        mime_type: a.mime_type.clone(),
                        content_sha256: a.content_sha256.clone(),
                        caption: a.caption.clone(),
                        section_heading: a.section_heading.clone(),
                        review_status: a.review_status,
                        doc_is_archived: *archived,
                        is_active_version: a.doc_version == *active_ver,
                    });
                }
                items.sort_by(|a, b| b.asset_id.cmp(&a.asset_id));
                let page = finish_page(items, limit, total);
                (page.items, page.next_cursor, page.total_matching)
            }
            AssetSort::Priority => {
                let p_cursor = match cursor {
                    Some(AssetCursor::Priority(c)) => Some(c),
                    Some(AssetCursor::Default(_)) => {
                        return Err(TriageError::new(
                            TriageErrorCode::InvalidArgument,
                            "cursor mode does not match sort=priority",
                        ))
                    }
                    None => None,
                };
                let mut total = 0;
                let mut pairs: Vec<(i64, AssetSummary)> = Vec::new();
                for a in assets.iter() {
                    if filter.review_status.is_some_and(|s| a.review_status != s)
                        || filter.doc_id.as_ref().is_some_and(|id| a.doc_id != *id)
                    {
                        continue;
                    }
                    let Some(Some((source_type, _, segment, active_ver, archived))) =
                        doc_cache.get(&a.doc_id)
                    else {
                        continue;
                    };
                    if filter.segment.is_some_and(|seg| *segment != seg)
                        || *source_type != SourceType::Sop
                        || *archived
                        || a.doc_version != *active_ver
                    {
                        continue;
                    }
                    total += 1;
                    let cnt = pending_counts.get(&a.doc_id).copied().unwrap_or(0);
                    if let Some(c) = &p_cursor {
                        let after = cnt < c.pending_count
                            || (cnt == c.pending_count && a.doc_id > c.doc_id)
                            || (cnt == c.pending_count
                                && a.doc_id == c.doc_id
                                && a.asset_id < c.asset_id);
                        if !after {
                            continue;
                        }
                    }
                    pairs.push((
                        cnt,
                        AssetSummary {
                            asset_id: a.asset_id.clone(),
                            doc_id: a.doc_id.clone(),
                            doc_version: a.doc_version,
                            mime_type: a.mime_type.clone(),
                            content_sha256: a.content_sha256.clone(),
                            caption: a.caption.clone(),
                            section_heading: a.section_heading.clone(),
                            review_status: a.review_status,
                            doc_is_archived: *archived,
                            is_active_version: true,
                        },
                    ));
                }
                pairs.sort_by(|(ca, a), (cb, b)| {
                    cb.cmp(ca)
                        .then_with(|| a.doc_id.cmp(&b.doc_id))
                        .then_with(|| b.asset_id.cmp(&a.asset_id))
                });
                let more = pairs.len() > limit as usize;
                pairs.truncate(limit as usize);
                let next_cursor = pairs.last().filter(|_| more).map(|(cnt, last)| {
                    AssetPriorityCursor::new(*cnt, last.doc_id.clone(), last.asset_id.clone())
                        .encode()
                });
                let items = pairs.into_iter().map(|(_, s)| s).collect();
                (items, next_cursor, total)
            }
        };

        let doc_priority_summary = if include_doc_summary {
            let mut summary: Vec<AssetDocPriority> = pending_counts
                .into_iter()
                .filter(|(doc_id, _)| filter.doc_id.as_ref().is_none_or(|f| f == doc_id))
                .filter_map(|(doc_id, pending_count)| {
                    let Some(Some((_, source_filename, segment, active_ver, _))) =
                        doc_cache.get(&doc_id)
                    else {
                        return None;
                    };
                    if filter.segment.is_some_and(|seg| *segment != seg) {
                        return None;
                    }
                    Some(AssetDocPriority {
                        doc_id,
                        source_filename: source_filename.clone(),
                        segment: *segment,
                        doc_version: *active_ver,
                        pending_count,
                    })
                })
                .collect();
            summary.sort_by(|a, b| {
                b.pending_count
                    .cmp(&a.pending_count)
                    .then_with(|| a.doc_id.cmp(&b.doc_id))
            });
            summary.truncate(TOP_DOC_PRIORITY_LIMIT as usize);
            Some(summary)
        } else {
            None
        };

        Ok(AssetListPage {
            items,
            next_cursor,
            total_matching: total,
            doc_priority_summary,
        })
    }

    async fn count(&self, filter: &AssetFilter) -> Result<i64, TriageError> {
        Ok(self.list_with_count(filter, 1, None).await?.total_matching)
    }

    async fn apply_review(
        &self,
        asset_id: &str,
        expected: Option<(&str, Option<&str>, AssetScope)>,
        decision: ReviewDecision,
        reviewed_by: Uuid,
        reviewed_at: DateTime<Utc>,
    ) -> Result<ReviewOutcome, TriageError> {
        self.apply_review_with_replay(
            asset_id,
            expected,
            decision,
            reviewed_by,
            reviewed_at,
            false,
        )
        .await
    }

    async fn apply_review_recovering(
        &self,
        asset_id: &str,
        expected: Option<(&str, Option<&str>, AssetScope)>,
        decision: ReviewDecision,
        reviewed_by: Uuid,
        reviewed_at: DateTime<Utc>,
    ) -> Result<ReviewOutcome, TriageError> {
        self.apply_review_with_replay(asset_id, expected, decision, reviewed_by, reviewed_at, true)
            .await
    }

    async fn reindex_if_current_detailed(
        &self,
        receipt: &ApprovalReceipt,
        store: &dyn SopVectorStore,
    ) -> Result<CaptionPublicationOutcome, TriageError> {
        let assets = self.assets.lock().await;
        if let Some(a) = assets.iter().find(|a| a.asset_id == receipt.asset_id) {
            if let Some(doc) = self.document(a).await? {
                return receipt.publish_if_current(a, &doc, store).await;
            }
        }
        Ok(CaptionPublicationOutcome::ReceiptMismatch)
    }

    async fn approved_ids(
        &self,
        doc_id: &str,
        doc_version: i32,
        allowed_roles: &[String],
    ) -> Result<Vec<String>, TriageError> {
        if allowed_roles.is_empty() {
            return Ok(Vec::new());
        }
        let assets = self.assets.lock().await;
        if let Some(repo) = &self.documents {
            let Some(doc) = repo.get(doc_id).await? else {
                return Ok(Vec::new());
            };
            if doc.is_archived
                || doc.active_version != doc_version
                || !doc.role_acl.iter().any(|r| allowed_roles.contains(r))
            {
                return Ok(Vec::new());
            }
        }
        let mut ids: Vec<_> = assets
            .iter()
            .filter(|a| {
                a.doc_id == doc_id
                    && a.doc_version == doc_version
                    && a.review_status == AssetReviewStatus::Approved
            })
            .map(|a| a.asset_id.clone())
            .collect();
        ids.sort();
        Ok(ids)
    }

    async fn list_ids_by_sha256(
        &self,
        content_sha256: &str,
        doc_id: Option<&str>,
        limit: usize,
        scope: AssetScope,
    ) -> Result<Vec<String>, TriageError> {
        let assets = self.assets.lock().await;
        let mut ids = Vec::new();
        for a in assets.iter() {
            if a.content_sha256 == content_sha256
                && a.review_status == AssetReviewStatus::PendingReview
                && doc_id.is_none_or(|id| id == a.doc_id)
                && self.document(a).await?.is_some_and(|d| d.admits(a, scope))
            {
                ids.push(a.asset_id.clone());
            }
        }
        ids.sort();
        ids.truncate(limit.clamp(1, 500));
        Ok(ids)
    }

    async fn list_bulk_sha_candidates_page(
        &self,
        content_sha256: &str,
        doc_id: Option<&str>,
        scope: AssetScope,
        after_asset_id: Option<&str>,
        limit: usize,
    ) -> Result<Vec<BulkShaCandidate>, TriageError> {
        let assets = self.assets.lock().await;
        let mut out = Vec::new();
        for a in assets.iter() {
            if a.content_sha256 != content_sha256
                || matches!(a.review_status, AssetReviewStatus::Rejected)
                || doc_id.is_some_and(|id| id != a.doc_id)
                || after_asset_id.is_some_and(|after| a.asset_id.as_str() <= after)
            {
                continue;
            }
            let Some(doc) = self.document(a).await?.filter(|d| d.admits(a, scope)) else {
                continue;
            };
            out.push(BulkShaCandidate {
                asset_id: a.asset_id.clone(),
                doc_id: a.doc_id.clone(),
                doc_version: a.doc_version,
                doc_is_archived: doc.archived,
                is_active_version: doc.version == a.doc_version,
                has_stored_receipt: a.reviewed_by.is_some() && a.reviewed_at.is_some(),
                caption: a.caption.clone(),
                review_status: a.review_status,
            });
        }
        out.sort_by(|a, b| a.asset_id.cmp(&b.asset_id));
        out.truncate(limit.clamp(1, 500));
        Ok(out)
    }
}
