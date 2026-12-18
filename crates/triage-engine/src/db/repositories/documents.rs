//! `DocumentRepository`: canonical SOP registry with advisory-locked version promotion
//! (binding note AGY: no `&mut PgConnection` leaks through the trait).

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use serde_json::Value;
use sqlx::types::Json;
use sqlx::{PgPool, Row};
use tokio::sync::Mutex;

use crate::db::repositories::{
    parse_segment, parse_source_type, segment_to_str, source_type_to_str,
};
use crate::db::{clamp_limit, map_db_error, Page, PageCursor};
use crate::error::{TriageError, TriageErrorCode};
use sop_core::{SopSegment, SourceType};

/// Advisory-lock namespace for document version promotion (2-arg `pg_advisory_xact_lock`).
pub const DOC_LOCK_NS: i32 = 2;

#[derive(Debug, Clone, PartialEq)]
pub struct DocumentRecord {
    pub doc_id: String,
    pub source_filename: String,
    pub segment: SopSegment,
    pub source_type: SourceType,
    pub role_acl: Vec<String>,
    pub active_version: i32,
    pub latest_ingested_version: i32,
    pub valid_from: DateTime<Utc>,
    pub is_archived: bool,
    pub chunk_count: i32,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct DocumentSummary {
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

#[derive(Debug, Clone, PartialEq)]
pub struct DocumentPromotion {
    pub doc_id: String,
    pub source_filename: String,
    pub segment: SopSegment,
    pub source_type: SourceType,
    pub role_acl: Vec<String>,
    pub new_version: i32,
    pub allow_rollback: bool,
    pub valid_from: DateTime<Utc>,
    pub chunk_count: i32,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DocumentFilter {
    pub segment: Option<SopSegment>,
    pub source_type: Option<SourceType>,
    pub query: Option<String>,
    pub include_archived: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VersionDecision {
    pub allowed: bool,
    pub registry_version: Option<i32>,
}

fn validate_doc_id(doc_id: &str) -> Result<(), TriageError> {
    if doc_id.trim().is_empty() || doc_id != doc_id.trim() {
        return Err(TriageError::new(
            TriageErrorCode::InvalidArgument,
            "doc_id must be non-empty and trimmed",
        ));
    }
    Ok(())
}

fn validate_acl(role_acl: &[String]) -> Result<(), TriageError> {
    if role_acl.is_empty() {
        return Err(TriageError::new(
            TriageErrorCode::InvalidArgument,
            "role_acl must not be empty",
        ));
    }
    Ok(())
}

#[async_trait]
pub trait DocumentRepository: Send + Sync {
    fn postgres_pool(&self) -> Option<&PgPool> {
        None
    }
    fn offline_registry(&self) -> Option<&InMemoryDocumentRepository> {
        None
    }
    async fn get(&self, doc_id: &str) -> Result<Option<DocumentRecord>, TriageError>;
    async fn list(
        &self,
        filter: &DocumentFilter,
        limit: i64,
        cursor: Option<PageCursor>,
    ) -> Result<Page<DocumentSummary>, TriageError>;
    /// Serialises on `hashtext(doc_id)` and reports whether `incoming_version` may become
    /// the active version (never older than the registry unless `allow_rollback`).
    async fn verify_version_locked(
        &self,
        doc_id: &str,
        incoming_version: i32,
        allow_rollback: bool,
    ) -> Result<VersionDecision, TriageError>;
    async fn promote_version(&self, promotion: &DocumentPromotion) -> Result<(), TriageError>;
    async fn archive(&self, doc_id: &str, archived_at: DateTime<Utc>) -> Result<bool, TriageError>;
}

// ---------------------------------------------------------------- PostgreSQL

#[derive(Clone)]
pub struct SqlxDocumentRepository {
    pool: PgPool,
}

impl SqlxDocumentRepository {
    pub(crate) async fn promote_in_tx(
        tx: &mut Tx<'_>,
        promotion: &DocumentPromotion,
        digest: Option<&str>,
    ) -> Result<i64, TriageError> {
        validate_doc_id(&promotion.doc_id)?;
        validate_acl(&promotion.role_acl)?;
        if promotion.new_version <= 0 {
            return Err(TriageError::new(
                TriageErrorCode::InvalidArgument,
                "new_version must be > 0",
            ));
        }
        sqlx::query("SELECT pg_advisory_xact_lock($1::int4, hashtext($2))")
            .bind(DOC_LOCK_NS)
            .bind(&promotion.doc_id)
            .execute(&mut **tx)
            .await
            .map_err(|err| map_db_error("lock document for promotion", err))?;

        // Re-check inside the lock: verify_version_locked may have run in an earlier transaction.
        let current = sqlx::query("SELECT active_version FROM sop_documents WHERE doc_id = $1")
            .bind(&promotion.doc_id)
            .fetch_optional(&mut **tx)
            .await
            .map_err(|err| map_db_error("read active version for promotion", err))?;
        if let Some(row) = current {
            let active: i32 = row.get("active_version");
            if !promotion.allow_rollback && promotion.new_version < active {
                return Err(TriageError::new(
                    TriageErrorCode::StaleVersionRejected,
                    "incoming doc_version is older than the active version",
                )
                .with_details(serde_json::json!({
                    "registry_version": active,
                    "incoming_version": promotion.new_version,
                })));
            }
        }
        sqlx::query_scalar(
            "INSERT INTO sop_documents \
             (doc_id, source_filename, segment, source_type, role_acl, active_version, \
              latest_ingested_version, valid_from, chunk_count, updated_at,content_sha256) \
             VALUES ($1, $2, $3, $4, $5, $6, $6, $7, $8, $9, $10) \
             ON CONFLICT (doc_id) DO UPDATE SET \
               source_filename = EXCLUDED.source_filename, \
               segment = EXCLUDED.segment, \
               source_type = EXCLUDED.source_type, \
               role_acl = EXCLUDED.role_acl, \
               active_version = EXCLUDED.active_version, \
               latest_ingested_version = GREATEST(sop_documents.latest_ingested_version, EXCLUDED.latest_ingested_version), \
               valid_from = EXCLUDED.valid_from, \
               chunk_count = EXCLUDED.chunk_count, \
               is_archived = FALSE, \
               revision_seq=sop_documents.revision_seq+1, content_sha256=EXCLUDED.content_sha256, \
               updated_at = EXCLUDED.updated_at RETURNING revision_seq",
        )
        .bind(&promotion.doc_id)
        .bind(&promotion.source_filename)
        .bind(segment_to_str(promotion.segment))
        .bind(source_type_to_str(promotion.source_type))
        .bind(Json(&promotion.role_acl))
        .bind(promotion.new_version)
        .bind(promotion.valid_from)
        .bind(promotion.chunk_count)
        .bind(promotion.updated_at)
        .bind(digest)
        .fetch_one(&mut **tx)
        .await
        .map_err(|err| map_db_error("promote document version", err))
    }

    pub(crate) async fn archive_in_tx(
        tx: &mut Tx<'_>,
        id: &str,
        now: DateTime<Utc>,
    ) -> Result<i64, TriageError> {
        validate_doc_id(id)?;
        sqlx::query_scalar("UPDATE sop_documents SET revision_seq=revision_seq+1,is_archived=true,updated_at=$2 WHERE doc_id=$1 AND NOT is_archived RETURNING revision_seq")
            .bind(id).bind(now).fetch_optional(&mut **tx).await.map_err(sync_db)?
            .ok_or_else(||TriageError::new(TriageErrorCode::DocumentNotFound,"document missing or already archived"))
    }

    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    fn row_to_record(row: &sqlx::postgres::PgRow) -> Result<DocumentRecord, TriageError> {
        let role_acl: Json<Vec<String>> = row.get("role_acl");
        Ok(DocumentRecord {
            doc_id: row.get("doc_id"),
            source_filename: row.get("source_filename"),
            segment: parse_segment(&row.get::<String, _>("segment"))?,
            source_type: parse_source_type(&row.get::<String, _>("source_type"))?,
            role_acl: role_acl.0,
            active_version: row.get("active_version"),
            latest_ingested_version: row.get("latest_ingested_version"),
            valid_from: row.get("valid_from"),
            is_archived: row.get("is_archived"),
            chunk_count: row.get("chunk_count"),
            updated_at: row.get("updated_at"),
        })
    }

    fn summary_to_page(
        rows: Vec<sqlx::postgres::PgRow>,
        limit: i64,
    ) -> Result<Page<DocumentSummary>, TriageError> {
        let mut items = Vec::new();
        for row in &rows {
            items.push(DocumentSummary {
                doc_id: row.get("doc_id"),
                source_filename: row.get("source_filename"),
                segment: parse_segment(&row.get::<String, _>("segment"))?,
                source_type: parse_source_type(&row.get::<String, _>("source_type"))?,
                active_version: row.get("active_version"),
                latest_ingested_version: row.get("latest_ingested_version"),
                valid_from: row.get("valid_from"),
                is_archived: row.get("is_archived"),
                chunk_count: row.get("chunk_count"),
                updated_at: row.get("updated_at"),
            });
        }
        let next_cursor = if rows.len() as i64 > limit {
            items.pop();
            items
                .last()
                .map(|last| PageCursor::new(last.updated_at, last.doc_id.clone()).encode())
        } else {
            None
        };
        Ok(Page::new(items, next_cursor))
    }
}

#[async_trait]
impl DocumentRepository for SqlxDocumentRepository {
    fn postgres_pool(&self) -> Option<&PgPool> {
        Some(&self.pool)
    }
    async fn get(&self, doc_id: &str) -> Result<Option<DocumentRecord>, TriageError> {
        validate_doc_id(doc_id)?;
        let row = sqlx::query("SELECT doc_id, source_filename, segment, source_type, role_acl, active_version, latest_ingested_version, valid_from, is_archived, chunk_count, updated_at FROM sop_documents WHERE doc_id = $1")
        .bind(doc_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(|err| map_db_error("get document", err))?;
        match row {
            Some(row) => Self::row_to_record(&row).map(Some),
            None => Ok(None),
        }
    }

    async fn list(
        &self,
        filter: &DocumentFilter,
        limit: i64,
        cursor: Option<PageCursor>,
    ) -> Result<Page<DocumentSummary>, TriageError> {
        let limit = clamp_limit(limit);
        let (cursor_ts, cursor_id) = match &cursor {
            Some(cursor) => (Some(cursor.timestamp()?), Some(cursor.id.clone())),
            None => (None, None),
        };
        let rows = sqlx::query("SELECT doc_id, source_filename, segment, source_type, role_acl, active_version, latest_ingested_version, valid_from, is_archived, chunk_count, updated_at FROM sop_documents \
             WHERE ($1::text IS NULL OR segment = $1) \
               AND ($2::text IS NULL OR source_type = $2) \
               AND ($3::bool OR is_archived = FALSE) \
               AND ($4::text IS NULL OR strpos(lower(source_filename), lower($4)) > 0) \
               AND ($5::timestamptz IS NULL OR (updated_at, doc_id) < ($5::timestamptz, $6::text)) \
             ORDER BY updated_at DESC, doc_id DESC LIMIT $7")
        .bind(filter.segment.map(segment_to_str))
        .bind(filter.source_type.map(source_type_to_str))
        .bind(filter.include_archived)
        .bind(filter.query.as_deref())
        .bind(cursor_ts)
        .bind(cursor_id)
        .bind(limit + 1)
        .fetch_all(&self.pool)
        .await
        .map_err(|err| map_db_error("list documents", err))?;
        Self::summary_to_page(rows, limit)
    }

    async fn verify_version_locked(
        &self,
        doc_id: &str,
        incoming_version: i32,
        allow_rollback: bool,
    ) -> Result<VersionDecision, TriageError> {
        validate_doc_id(doc_id)?;
        if incoming_version <= 0 {
            return Err(TriageError::new(
                TriageErrorCode::InvalidArgument,
                "incoming_version must be > 0",
            ));
        }
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|err| map_db_error("begin version guard", err))?;
        sqlx::query("SELECT pg_advisory_xact_lock($1::int4, hashtext($2))")
            .bind(DOC_LOCK_NS)
            .bind(doc_id)
            .execute(&mut *tx)
            .await
            .map_err(|err| map_db_error("lock document", err))?;
        let row = sqlx::query("SELECT active_version FROM sop_documents WHERE doc_id = $1")
            .bind(doc_id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(|err| map_db_error("read active version", err))?;
        tx.commit()
            .await
            .map_err(|err| map_db_error("commit version guard", err))?;
        match row {
            None => Ok(VersionDecision {
                allowed: true,
                registry_version: None,
            }),
            Some(row) => {
                let active: i32 = row.get("active_version");
                Ok(VersionDecision {
                    allowed: allow_rollback || incoming_version >= active,
                    registry_version: Some(active),
                })
            }
        }
    }

    async fn promote_version(&self, promotion: &DocumentPromotion) -> Result<(), TriageError> {
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|err| map_db_error("begin promotion", err))?;
        Self::promote_in_tx(&mut tx, promotion, None).await?;
        tx.commit()
            .await
            .map_err(|err| map_db_error("commit promotion", err))?;
        Ok(())
    }

    async fn archive(&self, doc_id: &str, archived_at: DateTime<Utc>) -> Result<bool, TriageError> {
        validate_doc_id(doc_id)?;
        let affected = sqlx::query(
            "UPDATE sop_documents SET revision_seq=revision_seq+1, is_archived = TRUE, updated_at = $2 \
             WHERE doc_id = $1 AND is_archived = FALSE",
        )
        .bind(doc_id)
        .bind(archived_at)
        .execute(&self.pool)
        .await
        .map_err(|err| map_db_error("archive document", err))?
        .rows_affected();
        Ok(affected > 0)
    }
}

// ---------------------------------------------------------------- in-memory fake

#[derive(Debug, Default)]
pub struct InMemoryDocumentRepository {
    documents: Mutex<Vec<DocumentRecord>>,
    lock: Mutex<()>,
}

impl InMemoryDocumentRepository {
    pub(crate) async fn restore(&self, id: &str, prior: Option<DocumentRecord>) {
        let mut docs = self.documents.lock().await;
        docs.retain(|r| r.doc_id != id);
        if let Some(doc) = prior {
            docs.push(doc);
        }
    }
    pub fn new() -> Self {
        Self::default()
    }

    pub async fn seed(&self, document: DocumentRecord) {
        self.documents.lock().await.push(document);
    }
}

#[async_trait]
impl DocumentRepository for InMemoryDocumentRepository {
    fn offline_registry(&self) -> Option<&InMemoryDocumentRepository> {
        Some(self)
    }
    async fn get(&self, doc_id: &str) -> Result<Option<DocumentRecord>, TriageError> {
        validate_doc_id(doc_id)?;
        Ok(self
            .documents
            .lock()
            .await
            .iter()
            .find(|document| document.doc_id == doc_id)
            .cloned())
    }

    async fn list(
        &self,
        filter: &DocumentFilter,
        limit: i64,
        cursor: Option<PageCursor>,
    ) -> Result<Page<DocumentSummary>, TriageError> {
        let limit = clamp_limit(limit);
        let cursor_key = match &cursor {
            Some(cursor) => Some((cursor.timestamp()?, cursor.id.clone())),
            None => None,
        };
        let query = filter
            .query
            .as_ref()
            .map(|value| value.to_ascii_lowercase());
        let mut items: Vec<DocumentSummary> = self
            .documents
            .lock()
            .await
            .iter()
            .filter(|document| filter.include_archived || !document.is_archived)
            .filter(|document| {
                filter
                    .segment
                    .map(|segment| segment == document.segment)
                    .unwrap_or(true)
            })
            .filter(|document| {
                filter
                    .source_type
                    .map(|source_type| source_type == document.source_type)
                    .unwrap_or(true)
            })
            .filter(|document| match &query {
                Some(needle) => document
                    .source_filename
                    .to_ascii_lowercase()
                    .contains(needle),
                None => true,
            })
            .filter(|document| match &cursor_key {
                Some((timestamp, id)) => {
                    document.updated_at < *timestamp
                        || (document.updated_at == *timestamp && document.doc_id < *id)
                }
                None => true,
            })
            .map(|document| DocumentSummary {
                doc_id: document.doc_id.clone(),
                source_filename: document.source_filename.clone(),
                segment: document.segment,
                source_type: document.source_type,
                active_version: document.active_version,
                latest_ingested_version: document.latest_ingested_version,
                valid_from: document.valid_from,
                is_archived: document.is_archived,
                chunk_count: document.chunk_count,
                updated_at: document.updated_at,
            })
            .collect();
        items.sort_by(|left, right| {
            right
                .updated_at
                .cmp(&left.updated_at)
                .then_with(|| right.doc_id.cmp(&left.doc_id))
        });
        let next_cursor = if items.len() as i64 > limit {
            items.truncate(limit as usize);
            items
                .last()
                .map(|last| PageCursor::new(last.updated_at, last.doc_id.clone()).encode())
        } else {
            None
        };
        Ok(Page::new(items, next_cursor))
    }

    async fn verify_version_locked(
        &self,
        doc_id: &str,
        incoming_version: i32,
        allow_rollback: bool,
    ) -> Result<VersionDecision, TriageError> {
        validate_doc_id(doc_id)?;
        if incoming_version <= 0 {
            return Err(TriageError::new(
                TriageErrorCode::InvalidArgument,
                "incoming_version must be > 0",
            ));
        }
        let _guard = self.lock.lock().await;
        let active = self
            .documents
            .lock()
            .await
            .iter()
            .find(|document| document.doc_id == doc_id)
            .map(|document| document.active_version);
        match active {
            None => Ok(VersionDecision {
                allowed: true,
                registry_version: None,
            }),
            Some(active) => Ok(VersionDecision {
                allowed: allow_rollback || incoming_version >= active,
                registry_version: Some(active),
            }),
        }
    }

    async fn promote_version(&self, promotion: &DocumentPromotion) -> Result<(), TriageError> {
        validate_doc_id(&promotion.doc_id)?;
        validate_acl(&promotion.role_acl)?;
        if promotion.new_version <= 0 {
            return Err(TriageError::new(
                TriageErrorCode::InvalidArgument,
                "new_version must be > 0",
            ));
        }
        let _guard = self.lock.lock().await;
        let mut documents = self.documents.lock().await;
        if let Some(existing) = documents
            .iter()
            .find(|document| document.doc_id == promotion.doc_id)
        {
            if !promotion.allow_rollback && promotion.new_version < existing.active_version {
                return Err(TriageError::new(
                    TriageErrorCode::StaleVersionRejected,
                    "incoming doc_version is older than the active version",
                )
                .with_details(serde_json::json!({
                    "registry_version": existing.active_version,
                    "incoming_version": promotion.new_version,
                })));
            }
        }
        match documents
            .iter_mut()
            .find(|document| document.doc_id == promotion.doc_id)
        {
            Some(existing) => {
                existing.source_filename = promotion.source_filename.clone();
                existing.segment = promotion.segment;
                existing.source_type = promotion.source_type;
                existing.role_acl = promotion.role_acl.clone();
                existing.active_version = promotion.new_version;
                existing.latest_ingested_version =
                    existing.latest_ingested_version.max(promotion.new_version);
                existing.valid_from = promotion.valid_from;
                existing.chunk_count = promotion.chunk_count;
                existing.is_archived = false;
                existing.updated_at = promotion.updated_at;
            }
            None => documents.push(DocumentRecord {
                doc_id: promotion.doc_id.clone(),
                source_filename: promotion.source_filename.clone(),
                segment: promotion.segment,
                source_type: promotion.source_type,
                role_acl: promotion.role_acl.clone(),
                active_version: promotion.new_version,
                latest_ingested_version: promotion.new_version,
                valid_from: promotion.valid_from,
                is_archived: false,
                chunk_count: promotion.chunk_count,
                updated_at: promotion.updated_at,
            }),
        }
        Ok(())
    }

    async fn archive(&self, doc_id: &str, archived_at: DateTime<Utc>) -> Result<bool, TriageError> {
        validate_doc_id(doc_id)?;
        let mut documents = self.documents.lock().await;
        // Parity with SqlxDocumentRepository: an unknown id is a no-op, not an error.
        let Some(document) = documents
            .iter_mut()
            .find(|document| document.doc_id == doc_id)
        else {
            return Ok(false);
        };
        if document.is_archived {
            return Ok(false);
        }
        document.is_archived = true;
        document.updated_at = archived_at;
        Ok(true)
    }
}

/// Role list used by the asset gate; kept here so both adapters share one parser.
pub fn parse_role_acl(value: &Value) -> Result<Vec<String>, TriageError> {
    serde_json::from_value(value.clone()).map_err(|_| {
        TriageError::new(
            TriageErrorCode::InvalidArgument,
            "role_acl must be a JSON array of strings",
        )
    })
}

pub(crate) type Tx<'a> = sqlx::Transaction<'a, sqlx::Postgres>;

pub(crate) fn sync_db(err: sqlx::Error) -> TriageError {
    map_db_error("knowledge outbox", err)
}

/// Use the same chain lock, scrubber and hash format as PostgresAuditStore.
/// Append last in a mutation so failed enqueues never allocate a log sequence.
pub(crate) async fn append_in_tx(
    tx: &mut Tx<'_>,
    append: crate::audit::chain::AuditAppend,
) -> Result<(), TriageError> {
    use crate::audit::chain::{build_record, genesis_hash, AUDIT_LOCK_NS, CHAIN_LOCK_NAME};
    sqlx::query("SELECT pg_advisory_xact_lock($1::int4,hashtext($2))")
        .bind(AUDIT_LOCK_NS)
        .bind(CHAIN_LOCK_NAME)
        .execute(&mut **tx)
        .await
        .map_err(sync_db)?;
    let prev = sqlx::query_scalar("SELECT record_hash FROM audit_log ORDER BY seq DESC LIMIT 1")
        .fetch_optional(&mut **tx)
        .await
        .map_err(sync_db)?
        .unwrap_or_else(genesis_hash);
    let r = build_record(&prev, &append, Utc::now())?;
    sqlx::query("INSERT INTO audit_log(recorded_at,event_type,actor_user_id,session_id,request_id,payload,prev_hash,record_hash) VALUES($1,$2,$3,$4,$5,$6,$7,$8)")
        .bind(r.recorded_at).bind(r.event_type).bind(r.actor_user_id).bind(r.session_id).bind(r.request_id).bind(r.payload).bind(r.prev_hash).bind(r.record_hash)
        .execute(&mut **tx).await.map_err(sync_db)?;
    Ok(())
}

pub(crate) async fn enqueue_sync(
    tx: &mut Tx<'_>,
    job_kind: crate::DurableJobKind,
    idempotency_key: String,
    payload: Value,
) -> Result<crate::EnqueueJobOutcome, TriageError> {
    let now = Utc::now();
    crate::SqlxDurableJobRepository::enqueue_in_tx(
        tx,
        crate::EnqueueJobInput {
            job_kind,
            idempotency_key,
            payload,
            priority: 10,
            max_attempts: crate::DEFAULT_JOB_MAX_ATTEMPTS,
            run_after: now,
            now,
        },
    )
    .await
}

pub(crate) async fn enqueue_document(
    tx: &mut Tx<'_>,
    doc_id: &str,
    seq: i64,
    version: Option<i32>,
) -> Result<crate::EnqueueJobOutcome, TriageError> {
    use crate::DurableJobKind::*;
    let mut payload = serde_json::json!({"doc_id":doc_id,"expected_revision_seq":seq});
    let kind = if let Some(v) = version {
        payload["doc_version"] = v.into();
        OutboxSopRevisionSync
    } else {
        OutboxSopArchiveSync
    };
    enqueue_sync(
        tx,
        kind,
        format!("sop:{}:{seq}", sop_core::sha256_text(doc_id)),
        payload,
    )
    .await
}
