//! `AssetRepository`: asset metadata, review gate state and the approved-id lookup
//! (spec §8.2 / §8.4; `content_sha256` binding note AGY).

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use sqlx::types::Json;
use sqlx::{PgPool, Row};
use tokio::sync::Mutex;
use uuid::Uuid;

use crate::db::repositories::{parse_review_status, review_status_to_str};
use crate::db::{clamp_limit, map_db_error, Page, PageCursor};
use crate::error::{TriageError, TriageErrorCode};
use sop_core::AssetReviewStatus;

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
    pub asset_id: String,
    pub doc_id: String,
    pub doc_version: i32,
    pub mime_type: String,
    pub content_sha256: String,
    pub caption: String,
    pub section_heading: String,
    pub review_status: AssetReviewStatus,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AssetFilter {
    pub review_status: Option<AssetReviewStatus>,
    pub doc_id: Option<String>,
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReviewOutcome {
    /// The decision was stored.
    Applied,
    /// The asset already carried exactly this decision (idempotent replay).
    Unchanged,
    /// The asset carried a different, already reviewed decision.
    Conflict,
}

#[async_trait]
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
    ) -> Result<Page<AssetSummary>, TriageError>;
    async fn decide_review(
        &self,
        asset_id: &str,
        decision: ReviewDecision,
        reviewed_by: Uuid,
        reviewed_at: DateTime<Utc>,
    ) -> Result<ReviewOutcome, TriageError>;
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
        _content_sha256: &str,
        _doc_id: Option<&str>,
        _limit: usize,
    ) -> Result<Vec<String>, TriageError> {
        Ok(Vec::new())
    }
}

// ---------------------------------------------------------------- PostgreSQL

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
}

#[async_trait]
impl AssetRepository for SqlxAssetRepository {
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

    async fn list(
        &self,
        filter: &AssetFilter,
        limit: i64,
        cursor: Option<PageCursor>,
    ) -> Result<Page<AssetSummary>, TriageError> {
        let limit = clamp_limit(limit);
        // Paginate on `asset_id` (NOT NULL for every row): `reviewed_at` is NULL for
        // pending assets and would silently drop them from page 2 onwards.
        let after_id = cursor.as_ref().map(|cursor| cursor.id.clone());
        let rows = sqlx::query("SELECT asset_id, doc_id, doc_version, storage_uri, mime_type, content_sha256, caption, section_heading, review_status, reviewed_by, reviewed_at FROM sop_assets \
             WHERE ($1::text IS NULL OR review_status = $1) \
               AND ($2::text IS NULL OR doc_id = $2) \
               AND ($3::text IS NULL OR asset_id < $3::text) \
             ORDER BY asset_id DESC LIMIT $4")
        .bind(filter.review_status.map(review_status_to_str))
        .bind(filter.doc_id.as_deref())
        .bind(after_id)
        .bind(limit + 1)
        .fetch_all(&self.pool)
        .await
        .map_err(|err| map_db_error("list assets", err))?;
        let mut items = Vec::new();
        for row in &rows {
            items.push(AssetSummary {
                asset_id: row.get("asset_id"),
                doc_id: row.get("doc_id"),
                doc_version: row.get("doc_version"),
                mime_type: row.get("mime_type"),
                content_sha256: row.get("content_sha256"),
                caption: row.get("caption"),
                section_heading: row.get("section_heading"),
                review_status: parse_review_status(&row.get::<String, _>("review_status"))?,
            });
        }
        let has_more = rows.len() as i64 > limit;
        if has_more {
            items.truncate(limit as usize);
        }
        // The cursor always comes from the last row actually returned, never the lookahead row.
        let next_cursor = if has_more {
            items.last().map(|last| {
                PageCursor {
                    timestamp_micros: 0,
                    id: last.asset_id.clone(),
                }
                .encode()
            })
        } else {
            None
        };
        Ok(Page::new(items, next_cursor))
    }

    async fn decide_review(
        &self,
        asset_id: &str,
        decision: ReviewDecision,
        reviewed_by: Uuid,
        reviewed_at: DateTime<Utc>,
    ) -> Result<ReviewOutcome, TriageError> {
        let target = review_status_to_str(decision.status());
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|err| map_db_error("begin asset review", err))?;
        let row =
            sqlx::query("SELECT review_status FROM sop_assets WHERE asset_id = $1 FOR UPDATE")
                .bind(asset_id)
                .fetch_optional(&mut *tx)
                .await
                .map_err(|err| map_db_error("read asset review status", err))?;
        let Some(row) = row else {
            return Err(TriageError::new(
                TriageErrorCode::AssetNotFound,
                "asset does not exist",
            ));
        };
        let current: String = row.get("review_status");
        let outcome = if current == target {
            ReviewOutcome::Unchanged
        } else if current != "pending_review" {
            ReviewOutcome::Conflict
        } else {
            sqlx::query(
                "UPDATE sop_assets SET review_status = $2, reviewed_by = $3, reviewed_at = $4 \
                 WHERE asset_id = $1",
            )
            .bind(asset_id)
            .bind(target)
            .bind(reviewed_by)
            .bind(reviewed_at)
            .execute(&mut *tx)
            .await
            .map_err(|err| map_db_error("store asset review", err))?;
            ReviewOutcome::Applied
        };
        tx.commit()
            .await
            .map_err(|err| map_db_error("commit asset review", err))?;
        Ok(outcome)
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
    ) -> Result<Vec<String>, TriageError> {
        let capped = i64::try_from(limit.clamp(1, 500)).unwrap_or(500);
        let rows = sqlx::query(
            "SELECT asset_id FROM sop_assets \
             WHERE content_sha256 = $1 \
               AND review_status = 'pending_review' \
               AND ($2::text IS NULL OR doc_id = $2) \
             ORDER BY asset_id ASC \
             LIMIT $3",
        )
        .bind(content_sha256)
        .bind(doc_id)
        .bind(capped)
        .fetch_all(&self.pool)
        .await
        .map_err(|err| map_db_error("list assets by sha256", err))?;
        Ok(rows
            .iter()
            .map(|row| row.get::<String, _>("asset_id"))
            .collect())
    }
}

// ---------------------------------------------------------------- in-memory fake

#[derive(Debug, Default)]
pub struct InMemoryAssetRepository {
    assets: Mutex<Vec<AssetRecord>>,
}

impl InMemoryAssetRepository {
    pub fn new() -> Self {
        Self::default()
    }

    pub async fn all(&self) -> Vec<AssetRecord> {
        self.assets.lock().await.clone()
    }

    /// Test-only seeding of a raw row (lets the gate be exercised with payloads the
    /// validating upsert would refuse, e.g. a non-whitelisted mime type).
    pub async fn seed(&self, record: AssetRecord) {
        self.assets.lock().await.push(record);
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

    async fn list(
        &self,
        filter: &AssetFilter,
        limit: i64,
        cursor: Option<PageCursor>,
    ) -> Result<Page<AssetSummary>, TriageError> {
        let limit = clamp_limit(limit);
        let after_id = cursor.as_ref().map(|cursor| cursor.id.clone());
        let mut items: Vec<AssetSummary> = self
            .assets
            .lock()
            .await
            .iter()
            .filter(|asset| {
                filter
                    .review_status
                    .map(|status| status == asset.review_status)
                    .unwrap_or(true)
            })
            .filter(|asset| {
                filter
                    .doc_id
                    .as_ref()
                    .map(|doc_id| *doc_id == asset.doc_id)
                    .unwrap_or(true)
            })
            .filter(|asset| match &after_id {
                Some(id) => asset.asset_id.as_str() < id.as_str(),
                None => true,
            })
            .map(|asset| AssetSummary {
                asset_id: asset.asset_id.clone(),
                doc_id: asset.doc_id.clone(),
                doc_version: asset.doc_version,
                mime_type: asset.mime_type.clone(),
                content_sha256: asset.content_sha256.clone(),
                caption: asset.caption.clone(),
                section_heading: asset.section_heading.clone(),
                review_status: asset.review_status,
            })
            .collect();
        items.sort_by(|left, right| right.asset_id.cmp(&left.asset_id));
        let next_cursor = if items.len() as i64 > limit {
            items
                .get(limit as usize - 1)
                .map(|last| PageCursor::new(Utc::now(), last.asset_id.clone()).encode())
        } else {
            None
        };
        items.truncate(limit as usize);
        Ok(Page::new(items, next_cursor))
    }

    async fn decide_review(
        &self,
        asset_id: &str,
        decision: ReviewDecision,
        reviewed_by: Uuid,
        reviewed_at: DateTime<Utc>,
    ) -> Result<ReviewOutcome, TriageError> {
        let mut assets = self.assets.lock().await;
        let asset = assets
            .iter_mut()
            .find(|asset| asset.asset_id == asset_id)
            .ok_or_else(|| {
                TriageError::new(TriageErrorCode::AssetNotFound, "asset does not exist")
            })?;
        if asset.review_status == decision.status() {
            return Ok(ReviewOutcome::Unchanged);
        }
        if asset.review_status != AssetReviewStatus::PendingReview {
            return Ok(ReviewOutcome::Conflict);
        }
        asset.review_status = decision.status();
        asset.reviewed_by = Some(reviewed_by);
        asset.reviewed_at = Some(reviewed_at);
        Ok(ReviewOutcome::Applied)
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
        Ok(self
            .assets
            .lock()
            .await
            .iter()
            .filter(|asset| {
                asset.doc_id == doc_id
                    && asset.doc_version == doc_version
                    && asset.review_status == AssetReviewStatus::Approved
            })
            .map(|asset| asset.asset_id.clone())
            .collect())
    }

    async fn list_ids_by_sha256(
        &self,
        content_sha256: &str,
        doc_id: Option<&str>,
        limit: usize,
    ) -> Result<Vec<String>, TriageError> {
        let capped = limit.clamp(1, 500);
        let mut ids: Vec<String> = self
            .assets
            .lock()
            .await
            .iter()
            .filter(|asset| {
                asset.content_sha256 == content_sha256
                    && asset.review_status == AssetReviewStatus::PendingReview
                    && doc_id.is_none_or(|d| asset.doc_id == d)
            })
            .map(|asset| asset.asset_id.clone())
            .collect();
        ids.sort();
        ids.truncate(capped);
        Ok(ids)
    }
}
