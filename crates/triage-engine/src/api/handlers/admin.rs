//! Admin SOP endpoints: document registry, ingest-results pipeline, similar search and
//! consistency reporting (spec §3.1, §8.4).
//!
//! PostgreSQL owns revisions. Only the durable worker writes production mirrors.

use crate::db::repositories::documents::{append_in_tx, enqueue_document, sync_db};
use crate::{AuditAppend, SqlxAssetRepository, SqlxDocumentRepository};
use axum::extract::{Path as UrlPath, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::Json;
use chrono::Utc;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sop_core::{AssetReviewStatus, ExtractedAsset};
use sop_memory_rag::{
    store::{canonical_chunks_sha256, validate_ingest_input},
    SopMemoryErrorCode, UpsertOptions, UpsertReport,
};

use crate::api::handlers::request_id_from;

use crate::api::models::{
    review_status_label, AdminPendingCountsResponse, ArchiveDocumentResponse, AssetDocPriorityDto,
    AssetListQuery, AssetListResponse, AssetSummaryDto, ConsistencyResponse, DocumentListQuery,
    DocumentListResponse, DocumentSummaryDto, RegisterIngestResponse, ReviewAssetRequest,
    ReviewAssetResponse, SimilarDocumentDto, SimilarDocumentQuery, SimilarDocumentResponse,
};
use crate::api::state::ApiState;
use crate::assets::{read_local_asset, validate_mime_type};
use crate::audit::{AuditEvent, AuditEventKind};
use crate::auth::middleware::RequireAdmin;
use crate::db::repositories::assets::{
    AssetCursor, AssetPriorityCursor, AssetScope, AssetSort, AssetUpsert, CaptionPublication,
    CaptionPublicationOutcome, ReviewDecision, ReviewOutcome,
};
use crate::db::repositories::documents::DocumentPromotion;
use crate::error::{TriageError, TriageErrorCode};
use crate::models::IngestRegisterRequest;

/// Retry budget for the synchronous offline adapter.
pub const VECTOR_UPSERT_RETRIES: u8 = 2;
pub const DEFAULT_UPSERT_BATCH: usize = 8;

fn invalid(message: impl Into<String>) -> TriageError {
    TriageError::new(TriageErrorCode::InvalidArgument, message)
}

fn version_as_i32(version: u32) -> Result<i32, TriageError> {
    i32::try_from(version).map_err(|_| invalid("doc_version is out of range"))
}

async fn local_asset_upsert(
    assets_root: &std::path::Path,
    asset: &ExtractedAsset,
) -> Result<AssetUpsert, TriageError> {
    validate_mime_type(&asset.mime_type)?;
    let local = read_local_asset(assets_root, &asset.storage_uri).await?;
    let upsert = AssetUpsert {
        asset_id: asset.asset_id.clone(),
        doc_id: asset.doc_id.clone(),
        doc_version: version_as_i32(asset.doc_version.get())?,
        storage_uri: asset.storage_uri.clone(),
        mime_type: asset.mime_type.clone(),
        content_sha256: local.content_sha256,
        caption: asset.caption.clone(),
        section_heading: asset.section_heading.clone(),
        section_path: asset.section_path.clone(),
    };
    upsert.validate()?;
    Ok(upsert)
}

fn validate_ingest(request: &IngestRegisterRequest) -> Result<(), TriageError> {
    let metadata = &request.ingest.metadata;
    if metadata.doc_id.trim().is_empty() || metadata.doc_id != metadata.doc_id.trim() {
        return Err(invalid("metadata.doc_id must be non-empty and trimmed"));
    }
    if metadata.role_acl.is_empty() {
        return Err(invalid("metadata.role_acl must not be empty"));
    }
    if request.ingest.chunks.is_empty() {
        return Err(invalid("ingest.chunks must not be empty"));
    }
    for chunk in &request.ingest.chunks {
        if chunk.doc_id != metadata.doc_id
            || chunk.doc_version != metadata.doc_version
            || chunk.segment != metadata.segment
        {
            return Err(invalid(
                "every chunk must match the document metadata (doc_id/version/segment)",
            ));
        }
    }
    for asset in &request.ingest.assets {
        if asset.doc_id != metadata.doc_id || asset.doc_version != metadata.doc_version {
            return Err(invalid(
                "every asset must match the document metadata (doc_id/version)",
            ));
        }
    }
    Ok(())
}

fn stale_version_error(registry_version: Option<i32>, incoming: i32) -> TriageError {
    TriageError::new(
        TriageErrorCode::StaleVersionRejected,
        "incoming doc_version is older than the active version",
    )
    .with_details(json!({
        "registry_version": registry_version,
        "incoming_version": incoming,
    }))
}

pub async fn register_ingest(
    State(state): State<ApiState>,
    RequireAdmin(principal): RequireAdmin,
    headers: HeaderMap,
    Json(request): Json<IngestRegisterRequest>,
) -> Result<(StatusCode, Json<SyncResponse<RegisterIngestResponse>>), TriageError> {
    validate_ingest(&request)?;
    let raw = serde_json::to_value(&request.ingest).map_err(|_| invalid("invalid ingest"))?;
    let mut ingest: sop_core::IngestResult = serde_json::from_value(crate::scrub_json_value(&raw))
        .map_err(|_| invalid("invalid scrubbed ingest"))?;
    if ingest.metadata.doc_id != request.ingest.metadata.doc_id
        || ingest.metadata.doc_id.chars().count() > crate::memory::MAX_DOC_ID_CHARS
    {
        return Err(invalid("invalid document identifier"));
    }
    for chunk in &mut ingest.chunks {
        chunk.content_sha256 = sop_core::sha256_text(&chunk.content);
    }
    validate_ingest_input(
        &ingest,
        UpsertOptions {
            batch_size: DEFAULT_UPSERT_BATCH,
            allow_version_rollback: request.allow_version_rollback,
        },
    )
    .map_err(|_| invalid("invalid ingest chunks"))?;
    let metadata = &ingest.metadata;
    let version = version_as_i32(metadata.doc_version.get())?;
    let now = Utc::now();

    // TX A: version guard before any external side effect.
    let decision = state
        .documents
        .verify_version_locked(&metadata.doc_id, version, request.allow_version_rollback)
        .await?;
    if !decision.allowed {
        return Err(stale_version_error(decision.registry_version, version));
    }

    // Validate and hash each local asset before opening the mutation transaction.
    let mut upserts = Vec::with_capacity(ingest.assets.len());
    for asset in &ingest.assets {
        upserts.push(local_asset_upsert(&state.assets_root, asset).await?);
    }

    let promotion = DocumentPromotion {
        doc_id: metadata.doc_id.clone(),
        source_filename: metadata.source_filename.clone(),
        segment: metadata.segment,
        source_type: metadata.source_type,
        role_acl: metadata.role_acl.clone(),
        new_version: version,
        allow_rollback: request.allow_version_rollback,
        valid_from: metadata.valid_from,
        chunk_count: i32::try_from(ingest.chunks.len()).map_err(|_| invalid("too many chunks"))?,
        updated_at: now,
    };

    let request_id = request_id_from(&headers);
    let id = &metadata.doc_id;
    let (report, assets_registered, queued) = if let Some(pool) = state.documents.postgres_pool() {
        let digest = canonical_chunks_sha256(
            ingest
                .chunks
                .iter()
                .map(|c| (c.chunk_id.as_str(), c.content.as_str())),
        )
        .map_err(|_| invalid("invalid chunk ids"))?;
        let mut tx = pool.begin().await.map_err(sync_db)?;
        let seq = SqlxDocumentRepository::promote_in_tx(&mut tx, &promotion, Some(&digest)).await?;
        crate::memory::SqlxTemporalMemoryRepository::invalidate_obsolete_in_tx(
            &mut tx,
            id,
            now,
            Some(version),
        )
        .await?;
        let count = SqlxAssetRepository::upsert_many_in_tx(&mut tx, &upserts).await?;
        sqlx::query("INSERT INTO sop_revision_outbox_payloads(doc_id,revision_seq,doc_version,content_sha256,chunk_count,allow_rollback,scrubbed_chunks_json) VALUES($1,$2,$3,$4,$5,$6,$7)")
            .bind(id).bind(seq).bind(version).bind(&digest).bind(promotion.chunk_count).bind(promotion.allow_rollback).bind(sqlx::types::Json(&ingest))
            .execute(&mut *tx).await.map_err(sync_db)?;
        let job_id = enqueue_document(&mut tx, id, seq, Some(version))
            .await?
            .job
            .job_id;
        let event = AuditAppend::new(AuditEventKind::DocumentRegistered.as_str(), request_id)
            .with_actor(Some(principal.user_id))
            .with_payload(json!({
                "doc_id": id, "doc_version": version, "chunks": promotion.chunk_count,
                "assets": count, "points_upserted": 0, "revision_seq": seq, "outbox_job_id": job_id
            }));
        append_in_tx(&mut tx, event).await?;
        tx.commit().await.map_err(sync_db)?;
        (
            UpsertReport {
                points_upserted: 0,
                points_deactivated: 0,
                points_pruned: 0,
            },
            count,
            Some(QueuedSync::new(seq, job_id)),
        )
    } else {
        // Only the explicit in-memory adapter has no durable queue. Promote
        // first and restore the offline snapshot if the simulated write fails.
        let offline = state
            .documents
            .offline_registry()
            .ok_or_else(missing_registry)?;
        let prior = state.documents.get(id).await?;
        state.documents.promote_version(&promotion).await?;
        let report = match sync_offline(&state, &ingest, promotion.allow_rollback).await {
            Ok(r) => r,
            Err(e) => {
                offline.restore(id, prior).await;
                return Err(e);
            }
        };
        let count = state.assets.upsert_many(&upserts).await?;
        let event = AuditEvent::new(
            AuditEventKind::DocumentRegistered,
            Some(principal.user_id),
            json!({
                "doc_id": id, "doc_version": version, "chunks": promotion.chunk_count,
                "assets": count, "points_upserted": report.points_upserted
            }),
        );
        state
            .auth
            .audit
            .append(event.with_request_id(request_id.clone()))
            .await?;
        state
            .temporal_memory
            .record_sop_revision(crate::memory::SopRevisionSyncInput {
                doc_id: id.clone(),
                doc_version: version,
                source_filename: metadata.source_filename.clone(),
                segment: metadata.segment,
                valid_from: metadata.valid_from,
                allow_rollback: promotion.allow_rollback,
                chunk_texts: ingest.chunks.iter().map(|c| c.content.clone()).collect(),
                actor_user_id: Some(principal.user_id),
                request_id: Some(request_id),
            })
            .await?;
        (report, count, None)
    };
    Ok((
        StatusCode::CREATED,
        Json(SyncResponse {
            response: RegisterIngestResponse {
                doc_id: id.clone(),
                doc_version: metadata.doc_version.get(),
                active_version: version,
                points_upserted: report.points_upserted,
                points_deactivated: report.points_deactivated,
                points_pruned: report.points_pruned,
                assets_registered,
            },
            queued,
        }),
    ))
}

#[derive(Debug, Serialize)]
pub struct SyncResponse<T> {
    #[serde(flatten)]
    pub response: T,
    #[serde(flatten)]
    pub queued: Option<QueuedSync>,
}
#[derive(Debug, Serialize)]
pub struct QueuedSync {
    pub sync_status: &'static str,
    pub revision_seq: i64,
    pub outbox_job_id: uuid::Uuid,
}
impl QueuedSync {
    fn new(revision_seq: i64, outbox_job_id: uuid::Uuid) -> Self {
        Self {
            sync_status: "queued",
            revision_seq,
            outbox_job_id,
        }
    }
}

fn missing_registry() -> TriageError {
    TriageError::new(
        TriageErrorCode::ConfigInvalid,
        "transactional SOP registry unavailable",
    )
}

async fn sync_offline(
    state: &ApiState,
    ingest: &sop_core::IngestResult,
    allow_version_rollback: bool,
) -> Result<UpsertReport, TriageError> {
    // Ensure the Qdrant collection exists before upserting so recovery after a storage
    // wipe/restore never fails with 503 on the first ingest.
    state
        .vector_store
        .ensure_collection()
        .await
        .map_err(|err| crate::retrieval::map_memory_error(&err))?;

    // Vector upsert with a bounded retry on PartialUpsert.
    let options = UpsertOptions {
        batch_size: DEFAULT_UPSERT_BATCH,
        allow_version_rollback,
    };
    let mut attempts = 0u8;
    loop {
        match state
            .vector_store
            .upsert_ingest_result(ingest, options)
            .await
        {
            Ok(report) => return Ok(report),
            Err(error) if error.code == SopMemoryErrorCode::PartialUpsert => {
                if attempts >= VECTOR_UPSERT_RETRIES {
                    return Err(TriageError::new(
                        TriageErrorCode::DependencyUnavailable,
                        "the vector index could not be updated; the registry was left unchanged",
                    ));
                }
                attempts += 1;
            }
            Err(error) if error.code == SopMemoryErrorCode::StaleVersionRejected => {
                return Err(stale_version_error(
                    None,
                    version_as_i32(ingest.metadata.doc_version.get())?,
                ));
            }
            Err(_) => {
                return Err(TriageError::new(
                    TriageErrorCode::DependencyUnavailable,
                    "the vector index is unavailable; the registry was left unchanged",
                ));
            }
        }
    }
}

pub async fn list_documents(
    State(state): State<ApiState>,
    RequireAdmin(_principal): RequireAdmin,
    Query(query): Query<DocumentListQuery>,
) -> Result<Json<DocumentListResponse>, TriageError> {
    let filter = query.into_filter();
    let cursor = query.cursor()?;
    let page = state.documents.list(&filter, query.limit, cursor).await?;
    Ok(Json(DocumentListResponse {
        items: page
            .items
            .into_iter()
            .map(DocumentSummaryDto::from)
            .collect(),
        next_cursor: page.next_cursor,
    }))
}

pub async fn similar_documents(
    State(state): State<ApiState>,
    RequireAdmin(principal): RequireAdmin,
    Query(query): Query<SimilarDocumentQuery>,
) -> Result<Json<SimilarDocumentResponse>, TriageError> {
    let candidates = state
        .retrieval_service()
        .similar_documents(&principal, &query.title, query.segment, query.limit)
        .await?;
    Ok(Json(SimilarDocumentResponse {
        items: candidates
            .into_iter()
            .map(|candidate| SimilarDocumentDto {
                doc_id: candidate.doc_id,
                source_filename: candidate.source_filename,
                segment: candidate.segment,
                doc_version: candidate.doc_version.get(),
                valid_from: candidate.valid_from,
                score: candidate.score,
            })
            .collect(),
    }))
}

pub async fn document_consistency(
    State(state): State<ApiState>,
    RequireAdmin(_principal): RequireAdmin,
    UrlPath(doc_id): UrlPath<String>,
) -> Result<Json<ConsistencyResponse>, TriageError> {
    let document = state.documents.get(&doc_id).await?.ok_or_else(|| {
        TriageError::new(TriageErrorCode::DocumentNotFound, "document does not exist")
    })?;
    let vector_version = state
        .vector_store
        .active_version(&doc_id)
        .await
        .map_err(|_| {
            TriageError::new(
                TriageErrorCode::DependencyUnavailable,
                "the vector index is unavailable",
            )
        })?
        .map(|version| version.get());
    // An archived document must have no active version in the vector index; an active one
    // must match the registry version.
    let consistent = if document.is_archived {
        vector_version.is_none()
    } else {
        // A negative registry version can never match the unsigned vector payload, and a
        // cast would silently wrap it into a plausible value.
        u32::try_from(document.active_version).ok() == vector_version
    };
    Ok(Json(ConsistencyResponse {
        doc_id,
        consistent,
        registry_version: document.active_version,
        vector_version,
    }))
}

pub async fn archive_document(
    State(state): State<ApiState>,
    RequireAdmin(principal): RequireAdmin,
    headers: HeaderMap,
    UrlPath(doc_id): UrlPath<String>,
) -> Result<Json<SyncResponse<ArchiveDocumentResponse>>, TriageError> {
    let now = Utc::now();
    let req = request_id_from(&headers);
    let (points_deactivated, queued) = if let Some(pool) = state.documents.postgres_pool() {
        let mut tx = pool.begin().await.map_err(sync_db)?;
        let seq = SqlxDocumentRepository::archive_in_tx(&mut tx, &doc_id, now).await?;
        crate::memory::SqlxTemporalMemoryRepository::invalidate_obsolete_in_tx(
            &mut tx, &doc_id, now, None,
        )
        .await?;
        let job = enqueue_document(&mut tx, &doc_id, seq, None)
            .await?
            .job
            .job_id;
        let event = AuditAppend::new(AuditEventKind::DocumentArchived.as_str(), req)
            .with_actor(Some(principal.user_id))
            .with_payload(json!({
                "doc_id": doc_id, "points_deactivated": 0, "revision_seq": seq, "outbox_job_id": job
            }));
        append_in_tx(&mut tx, event).await?;
        tx.commit().await.map_err(sync_db)?;
        (0, Some(QueuedSync::new(seq, job)))
    } else {
        let offline = state
            .documents
            .offline_registry()
            .ok_or_else(missing_registry)?;
        let doc = state.documents.get(&doc_id).await?.ok_or_else(|| {
            TriageError::new(TriageErrorCode::DocumentNotFound, "document missing")
        })?;
        if !state.documents.archive(&doc_id, now).await? {
            return Err(TriageError::new(
                TriageErrorCode::DocumentNotFound,
                "already archived",
            ));
        }
        let count = match state.vector_store.archive_document(&doc_id, now).await {
            Ok(n) => n,
            Err(e) => {
                offline.restore(&doc_id, Some(doc)).await;
                return Err(crate::retrieval::map_memory_error(&e));
            }
        };
        state
            .auth
            .audit
            .append(
                AuditEvent::new(
                    AuditEventKind::DocumentArchived,
                    Some(principal.user_id),
                    json!({"doc_id":doc_id,"points_deactivated":count}),
                )
                .with_request_id(req.clone()),
            )
            .await?;
        state
            .temporal_memory
            .record_sop_archive(crate::memory::SopArchiveSyncInput {
                doc_id: doc_id.clone(),
                doc_version: Some(doc.active_version),
                segment: doc.segment,
                archived_at: now,
                actor_user_id: Some(principal.user_id),
                request_id: Some(req),
            })
            .await?;
        (count, None)
    };
    Ok(Json(SyncResponse {
        response: ArchiveDocumentResponse {
            doc_id,
            archived: true,
            points_deactivated,
        },
        queued,
    }))
}

fn parse_review_decision(raw: &str) -> Result<ReviewDecision, TriageError> {
    match raw {
        "approved" => Ok(ReviewDecision::Approve),
        "rejected" => Ok(ReviewDecision::Reject),
        _ => Err(invalid("decision must be 'approved' or 'rejected'")),
    }
}

pub async fn pending_counts(
    State(state): State<ApiState>,
    RequireAdmin(_principal): RequireAdmin,
) -> Result<Json<AdminPendingCountsResponse>, TriageError> {
    let pending_assets_count = state.assets.count_active_pending_sops().await?;
    let open_gaps_count = state.gaps.count_open().await?;
    Ok(Json(AdminPendingCountsResponse {
        pending_assets_count,
        open_gaps_count,
    }))
}

pub async fn list_assets(
    State(state): State<ApiState>,
    RequireAdmin(_principal): RequireAdmin,
    Query(query): Query<AssetListQuery>,
) -> Result<Json<AssetListResponse>, TriageError> {
    let filter = query.filter()?;
    let sort = query.sort()?;
    let cursor = match (sort, query.cursor.as_deref()) {
        (_, None) => None,
        (AssetSort::Default, Some(raw)) => {
            Some(AssetCursor::Default(crate::db::PageCursor::decode(raw)?))
        }
        (AssetSort::Priority, Some(raw)) => {
            Some(AssetCursor::Priority(AssetPriorityCursor::decode(raw)?))
        }
    };
    let page = state
        .assets
        .list_with_options(
            &filter,
            sort,
            query.include_doc_summary,
            query.limit,
            cursor,
        )
        .await?;
    Ok(Json(AssetListResponse {
        total_matching: page.total_matching,
        items: page.items.into_iter().map(AssetSummaryDto::from).collect(),
        next_cursor: page.next_cursor,
        doc_priority_summary: page
            .doc_priority_summary
            .map(|rows| rows.into_iter().map(AssetDocPriorityDto::from).collect()),
    }))
}

pub async fn review_asset(
    State(state): State<ApiState>,
    RequireAdmin(principal): RequireAdmin,
    headers: HeaderMap,
    UrlPath(asset_id): UrlPath<String>,
    Json(request): Json<ReviewAssetRequest>,
) -> Result<Json<ReviewAssetResponse>, TriageError> {
    let decision = parse_review_decision(&request.decision)?;
    let outcome = match decision {
        ReviewDecision::Approve => {
            state
                .assets
                .decide_review_recovering(&asset_id, decision, principal.user_id, Utc::now())
                .await?
        }
        ReviewDecision::Reject => {
            state
                .assets
                .decide_review(&asset_id, decision, principal.user_id, Utc::now())
                .await?
        }
    };
    if matches!(
        outcome,
        ReviewOutcome::Applied(_) | ReviewOutcome::AppliedRejected { .. }
    ) {
        let kind = match decision {
            ReviewDecision::Approve => AuditEventKind::AssetApproved,
            ReviewDecision::Reject => AuditEventKind::AssetRejected,
        };
        state
            .auth
            .audit
            .append(
                AuditEvent::new(
                    kind,
                    Some(principal.user_id),
                    json!({
                        "asset_id": asset_id,
                        "note_present": request.note.is_some(),
                    }),
                )
                .with_request_id(request_id_from(&headers)),
            )
            .await?;
    }
    let (reviewed_at, caption_indexed) = match outcome {
        ReviewOutcome::OutOfScope => {
            return Err(TriageError::new(
                TriageErrorCode::AssetNotFound,
                "asset is no longer available",
            ))
        }
        ReviewOutcome::Conflict => {
            return Err(TriageError::new(
                TriageErrorCode::ReviewConflict,
                "this asset was already reviewed with a different decision",
            ));
        }
        ReviewOutcome::Applied(receipt) => {
            let publication = state
                .assets
                .reindex_if_current(&receipt, state.vector_store.as_ref())
                .await?;
            let indexed = publication == CaptionPublication::Published;
            (Some(receipt.reviewed_at), indexed)
        }
        ReviewOutcome::AppliedRejected { reviewed_at } => (Some(reviewed_at), false),
        ReviewOutcome::UnchangedApproved(receipt) => {
            let publication = state
                .assets
                .reindex_if_current_detailed(&receipt, state.vector_store.as_ref())
                .await?;
            (
                Some(receipt.reviewed_at),
                publication == CaptionPublicationOutcome::Repaired,
            )
        }
        ReviewOutcome::Unchanged => {
            let asset = state.assets.get(&asset_id).await?.ok_or_else(|| {
                TriageError::new(TriageErrorCode::AssetNotFound, "asset does not exist")
            })?;
            (asset.reviewed_at, false)
        }
    };
    Ok(Json(ReviewAssetResponse {
        asset_id,
        review_status: review_status_label(decision.status()).to_string(),
        reviewed_at,
        caption_indexed,
    }))
}

const MAX_BULK_REVIEW_ASSETS: usize = 500;
const MAX_AUDIT_BULK_ASSET_IDS: usize = 20;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BulkReviewAssetsRequest {
    #[serde(default)]
    pub include_archived: bool,
    #[serde(default)]
    pub include_inactive_versions: bool,
    pub decision: String,
    #[serde(default)]
    pub asset_ids: Option<Vec<String>>,
    #[serde(default)]
    pub content_sha256: Option<String>,
    #[serde(default)]
    pub doc_id: Option<String>,
    #[serde(default)]
    pub note: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct BulkReviewAssetsResponse {
    pub decision: String,
    pub total: usize,
    pub applied: usize,
    #[serde(default)]
    pub caption_indexed: usize,
    #[serde(default)]
    pub caption_suppressed: usize,
    #[serde(default)]
    pub caption_already_complete: usize,
    #[serde(default)]
    pub caption_receipt_mismatch: usize,
    pub unchanged: usize,
    pub conflicts: usize,
    pub missing: usize,
    #[serde(default)]
    pub skipped_out_of_scope: usize,
}

const BULK_SHA_CANDIDATE_PAGE_SIZE: usize = 500;

/// A01/H10c: read-only paginated inspection that prioritises approved candidates whose
/// caption publication is incomplete (failed/partial) BEFORE pending review candidates, then
/// already-published or ineligible approvals, truncated to `MAX_BULK_REVIEW_ASSETS`.
async fn select_sha_approval_targets(
    state: &ApiState,
    sha: &str,
    doc_filter: Option<&str>,
    scope: AssetScope,
) -> Result<Vec<String>, TriageError> {
    let mut recovery = Vec::new();
    let mut pending = Vec::new();
    let mut complete = Vec::new();
    let mut after: Option<String> = None;
    loop {
        let page = state
            .assets
            .list_bulk_sha_candidates_page(
                sha,
                doc_filter,
                scope,
                after.as_deref(),
                BULK_SHA_CANDIDATE_PAGE_SIZE,
            )
            .await?;
        let fetched = page.len();
        if fetched == 0 {
            break;
        }
        let last_id = page.last().map(|candidate| candidate.asset_id.clone());
        for candidate in page {
            match candidate.review_status {
                AssetReviewStatus::PendingReview => {
                    if pending.len() < MAX_BULK_REVIEW_ASSETS {
                        pending.push(candidate.asset_id);
                    }
                }
                AssetReviewStatus::Approved => {
                    // Scope opt-ins allow review, but cannot make these captions publishable.
                    let publish_eligible = !candidate.doc_is_archived
                        && candidate.is_active_version
                        && candidate.has_stored_receipt
                        && !sop_core::scrub_secrets(&candidate.caption)
                            .trim()
                            .is_empty();
                    if publish_eligible {
                        let version = u32::try_from(candidate.doc_version)
                            .ok()
                            .and_then(std::num::NonZeroU32::new)
                            .ok_or_else(|| {
                                TriageError::new(
                                    TriageErrorCode::Internal,
                                    "invalid approved asset version",
                                )
                            })?;
                        let published = state
                            .vector_store
                            .is_asset_caption_published(
                                &candidate.doc_id,
                                version,
                                &candidate.asset_id,
                                &candidate.caption,
                            )
                            .await
                            .map_err(|err| {
                                TriageError::new(
                                    TriageErrorCode::Internal,
                                    format!("failed to inspect asset caption publication: {err}"),
                                )
                            })?;
                        if !published {
                            recovery.push(candidate.asset_id);
                            if recovery.len() == MAX_BULK_REVIEW_ASSETS {
                                return Ok(recovery);
                            }
                            continue;
                        }
                    }
                    if complete.len() < MAX_BULK_REVIEW_ASSETS {
                        complete.push(candidate.asset_id);
                    }
                }
                AssetReviewStatus::Rejected => {}
            }
        }
        if fetched < BULK_SHA_CANDIDATE_PAGE_SIZE {
            break;
        }
        match last_id {
            Some(id) if after.as_deref() != Some(id.as_str()) => after = Some(id),
            _ => break,
        }
    }
    let mut targets = Vec::with_capacity(MAX_BULK_REVIEW_ASSETS);
    for asset_id in recovery.into_iter().chain(pending).chain(complete) {
        if targets.len() >= MAX_BULK_REVIEW_ASSETS {
            break;
        }
        targets.push(asset_id);
    }
    Ok(targets)
}

/// Audited bulk asset review endpoint (`POST /api/v1/admin/assets/bulk-review`) accepting
/// either up to 500 explicit `asset_ids` or a 64-char hex `content_sha256` (optionally scoped
/// by `doc_id`) to approve/reject duplicate or batched screenshots cleanly.
/// Explicit IDs bypass scope. Only SHA selection accepts a document filter or scope opt-ins.
pub async fn bulk_review_assets(
    State(state): State<ApiState>,
    RequireAdmin(principal): RequireAdmin,
    headers: HeaderMap,
    Json(request): Json<BulkReviewAssetsRequest>,
) -> Result<Json<BulkReviewAssetsResponse>, TriageError> {
    let decision = parse_review_decision(&request.decision)?;
    let scope = AssetScope {
        exclude_archived: !request.include_archived,
        active_version_only: !request.include_inactive_versions,
    };
    let doc_filter = request
        .doc_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let normalized_sha: Option<String>;
    let target_ids: Vec<String> = match (request.asset_ids, request.content_sha256.as_deref()) {
        (Some(ids), None) => {
            if request.doc_id.is_some()
                || request.include_archived
                || request.include_inactive_versions
            {
                return Err(invalid(
                    "doc_id, include_archived and include_inactive_versions require content_sha256",
                ));
            }
            normalized_sha = None;
            if ids.is_empty() || ids.len() > MAX_BULK_REVIEW_ASSETS {
                return Err(TriageError::new(
                    TriageErrorCode::InvalidArgument,
                    format!("asset_ids must contain between 1 and {MAX_BULK_REVIEW_ASSETS} items"),
                ));
            }
            let mut deduped = Vec::with_capacity(ids.len());
            let mut seen = std::collections::HashSet::with_capacity(ids.len());
            for id in ids {
                let trimmed = id.trim();
                if trimmed.is_empty() {
                    return Err(TriageError::new(
                        TriageErrorCode::InvalidArgument,
                        "asset_ids must not contain blank entries",
                    ));
                }
                if seen.insert(trimmed.to_string()) {
                    deduped.push(trimmed.to_string());
                }
            }
            deduped
        }
        (None, Some(sha_raw)) => {
            let sha = sha_raw.trim().to_ascii_lowercase();
            if sha.len() != 64 || !sha.chars().all(|c| c.is_ascii_hexdigit()) {
                return Err(TriageError::new(
                    TriageErrorCode::InvalidArgument,
                    "content_sha256 must be a 64-character lowercase hex digest",
                ));
            }

            normalized_sha = Some(sha.clone());
            match decision {
                ReviewDecision::Approve => {
                    select_sha_approval_targets(&state, &sha, doc_filter, scope).await?
                }
                ReviewDecision::Reject => {
                    state
                        .assets
                        .list_ids_by_sha256(&sha, doc_filter, MAX_BULK_REVIEW_ASSETS, scope)
                        .await?
                }
            }
        }
        _ => {
            return Err(TriageError::new(
                TriageErrorCode::InvalidArgument,
                "provide exactly one of asset_ids or content_sha256",
            ));
        }
    };

    let reviewed_at = Utc::now();
    let mut applied = 0usize;
    let mut caption_indexed = 0usize;
    let mut caption_suppressed = 0usize;
    let mut caption_already_complete = 0usize;
    let mut caption_receipt_mismatch = 0usize;
    let mut unchanged = 0usize;
    let mut conflicts = 0usize;
    let mut missing = 0usize;
    let mut applied_sample: Vec<String> = Vec::new();
    let mut loop_error: Option<TriageError> = None;

    let mut skipped_out_of_scope = 0;
    for asset_id in &target_ids {
        let outcome = match (normalized_sha.as_deref(), decision) {
            (Some(sha), ReviewDecision::Approve) => {
                state
                    .assets
                    .decide_review_scoped_recovering(
                        asset_id,
                        sha,
                        doc_filter,
                        scope,
                        decision,
                        principal.user_id,
                        reviewed_at,
                    )
                    .await
            }
            (Some(sha), ReviewDecision::Reject) => {
                state
                    .assets
                    .decide_review_scoped(
                        asset_id,
                        sha,
                        doc_filter,
                        scope,
                        decision,
                        principal.user_id,
                        reviewed_at,
                    )
                    .await
            }
            (None, ReviewDecision::Approve) => {
                state
                    .assets
                    .decide_review_recovering(asset_id, decision, principal.user_id, reviewed_at)
                    .await
            }
            (None, ReviewDecision::Reject) => {
                state
                    .assets
                    .decide_review(asset_id, decision, principal.user_id, reviewed_at)
                    .await
            }
        };
        let mut publication_receipt = None;
        match outcome {
            Ok(ReviewOutcome::Applied(receipt)) => {
                applied += 1;
                if applied_sample.len() < MAX_AUDIT_BULK_ASSET_IDS {
                    applied_sample.push(asset_id.clone());
                }
                publication_receipt = Some(receipt);
            }
            Ok(ReviewOutcome::AppliedRejected { .. }) => {
                applied += 1;
                if applied_sample.len() < MAX_AUDIT_BULK_ASSET_IDS {
                    applied_sample.push(asset_id.clone());
                }
            }
            Ok(ReviewOutcome::UnchangedApproved(receipt)) => {
                unchanged += 1;
                publication_receipt = Some(receipt);
            }
            Ok(ReviewOutcome::OutOfScope) => skipped_out_of_scope += 1,
            Ok(ReviewOutcome::Unchanged) => unchanged += 1,
            Ok(ReviewOutcome::Conflict) => conflicts += 1,
            Err(err) if err.code == TriageErrorCode::AssetNotFound => missing += 1,
            Err(err) => {
                loop_error = Some(err);
                break;
            }
        }
        if let Some(receipt) = publication_receipt {
            match state
                .assets
                .reindex_if_current_detailed(&receipt, state.vector_store.as_ref())
                .await
            {
                Ok(CaptionPublicationOutcome::Repaired) => caption_indexed += 1,
                Ok(CaptionPublicationOutcome::AlreadyComplete) => caption_already_complete += 1,
                Ok(CaptionPublicationOutcome::ReceiptMismatch) => {
                    caption_suppressed += 1;
                    caption_receipt_mismatch += 1;
                }
                Ok(CaptionPublicationOutcome::Suppressed) => caption_suppressed += 1,
                Err(err) => {
                    loop_error = Some(err);
                    break;
                }
            }
        }
    }

    if applied > 0 {
        let kind = match decision {
            ReviewDecision::Approve => AuditEventKind::AssetApproved,
            ReviewDecision::Reject => AuditEventKind::AssetRejected,
        };
        state
            .auth
            .audit
            .append(
                AuditEvent::new(
                    kind,
                    Some(principal.user_id),
                    json!({
                        "bulk": true,
                        "scope_mode": if normalized_sha.is_some() {"sha256"} else {"explicit_ids"},
                        "include_archived": normalized_sha.is_some() && request.include_archived,
                        "include_inactive_versions": normalized_sha.is_some() && request.include_inactive_versions,
                        "caption_indexed_count": caption_indexed,
                        "caption_suppressed_count": caption_suppressed,
                        "caption_already_complete_count": caption_already_complete,
                        "caption_receipt_mismatch_count": caption_receipt_mismatch,
                        "skipped_out_of_scope_count":skipped_out_of_scope,
                        "applied_count": applied,
                        "unchanged_count": unchanged,
                        "conflict_count": conflicts,
                        "missing_count": missing,
                        "partial_error": loop_error.is_some(),
                        "content_sha256": normalized_sha,
                        "sample_asset_ids": applied_sample,
                        "note_present": request.note.is_some(),
                    }),
                )
                .with_request_id(request_id_from(&headers)),
            )
            .await?;
    }

    if let Some(err) = loop_error {
        return Err(err);
    }

    Ok(Json(BulkReviewAssetsResponse {
        decision: review_status_label(decision.status()).to_string(),
        total: target_ids.len(),
        applied,
        caption_indexed,
        caption_suppressed,
        caption_already_complete,
        caption_receipt_mismatch,
        unchanged,
        conflicts,
        missing,
        skipped_out_of_scope,
    }))
}
