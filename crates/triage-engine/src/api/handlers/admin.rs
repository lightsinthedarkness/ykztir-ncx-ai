//! Admin SOP endpoints: document registry, ingest-results pipeline, similar search and
//! consistency reporting (spec §3.1, §8.4).
//!
//! The ingest pipeline is ordered exactly as agreed with AGY:
//! TX A version guard -> local asset validation + content_sha256 -> vector upsert (retry 2x on
//! PartialUpsert) -> TX B registry promotion + asset rows + DOCUMENT_REGISTERED audit.

use axum::extract::{Path as UrlPath, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::Json;
use chrono::Utc;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sop_core::ExtractedAsset;
use sop_memory_rag::{SopMemoryErrorCode, UpsertOptions};

use crate::api::handlers::request_id_from;

use crate::api::models::{
    review_status_label, ArchiveDocumentResponse, AssetListQuery, AssetListResponse,
    AssetSummaryDto, ConsistencyResponse, DocumentListQuery, DocumentListResponse,
    DocumentSummaryDto, RegisterIngestResponse, ReviewAssetRequest, ReviewAssetResponse,
    SimilarDocumentDto, SimilarDocumentQuery, SimilarDocumentResponse,
};
use crate::api::state::ApiState;
use crate::assets::{read_local_asset, validate_mime_type};
use crate::audit::{AuditEvent, AuditEventKind};
use crate::auth::middleware::RequireAdmin;
use crate::db::repositories::assets::{AssetUpsert, ReviewDecision, ReviewOutcome};
use crate::db::repositories::documents::DocumentPromotion;
use crate::error::{TriageError, TriageErrorCode};
use crate::models::IngestRegisterRequest;

/// Retries after `PartialUpsert` before the request fails without touching the registry.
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
) -> Result<(StatusCode, Json<RegisterIngestResponse>), TriageError> {
    validate_ingest(&request)?;
    let ingest = request.ingest;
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

    // Local asset validation + content_sha256 BEFORE the vector upsert.
    let mut upserts = Vec::with_capacity(ingest.assets.len());
    for asset in &ingest.assets {
        upserts.push(local_asset_upsert(&state.assets_root, asset).await?);
    }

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
        allow_version_rollback: request.allow_version_rollback,
    };
    let mut attempts = 0u8;
    let report = loop {
        match state
            .vector_store
            .upsert_ingest_result(&ingest, options)
            .await
        {
            Ok(report) => break report,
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
                return Err(stale_version_error(None, version));
            }
            Err(_) => {
                return Err(TriageError::new(
                    TriageErrorCode::DependencyUnavailable,
                    "the vector index is unavailable; the registry was left unchanged",
                ));
            }
        }
    };

    // TX B: registry promotion, asset rows and the audit record.
    let promotion = DocumentPromotion {
        doc_id: metadata.doc_id.clone(),
        source_filename: metadata.source_filename.clone(),
        segment: metadata.segment,
        source_type: metadata.source_type,
        role_acl: metadata.role_acl.clone(),
        new_version: version,
        allow_rollback: request.allow_version_rollback,
        valid_from: metadata.valid_from,
        chunk_count: i32::try_from(ingest.chunks.len()).unwrap_or(i32::MAX),
        updated_at: now,
    };
    state.documents.promote_version(&promotion).await?;
    let assets_registered = state.assets.upsert_many(&upserts).await?;
    state
        .auth
        .audit
        .append(
            AuditEvent::new(
                AuditEventKind::DocumentRegistered,
                Some(principal.user_id),
                json!({
                    "doc_id": metadata.doc_id,
                    "doc_version": version,
                    "chunks": ingest.chunks.len(),
                    "assets": assets_registered,
                    "points_upserted": report.points_upserted,
                }),
            )
            .with_request_id(request_id_from(&headers)),
        )
        .await?;

    // Post-commit bi-temporal memory sync (non-fatal: TX B already committed).
    let chunk_texts: Vec<String> = ingest.chunks.iter().map(|c| c.content.clone()).collect();
    if let Err(err) = state
        .temporal_memory
        .record_sop_revision(crate::memory::SopRevisionSyncInput {
            doc_id: metadata.doc_id.clone(),
            doc_version: version,
            source_filename: metadata.source_filename.clone(),
            segment: metadata.segment,
            valid_from: metadata.valid_from,
            allow_rollback: request.allow_version_rollback,
            chunk_texts,
            actor_user_id: Some(principal.user_id),
            request_id: Some(request_id_from(&headers)),
        })
        .await
    {
        tracing::warn!(
            doc_id = %metadata.doc_id,
            code = ?err.code,
            "post-commit temporal memory revision sync failed"
        );
    }

    Ok((
        StatusCode::CREATED,
        Json(RegisterIngestResponse {
            doc_id: metadata.doc_id.clone(),
            doc_version: metadata.doc_version.get(),
            active_version: version,
            points_upserted: report.points_upserted,
            points_deactivated: report.points_deactivated,
            points_pruned: report.points_pruned,
            assets_registered,
        }),
    ))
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
) -> Result<Json<ArchiveDocumentResponse>, TriageError> {
    // Registry first: an unknown or already archived document never reaches Qdrant.
    let document = state.documents.get(&doc_id).await?.ok_or_else(|| {
        TriageError::new(TriageErrorCode::DocumentNotFound, "document does not exist")
    })?;
    if document.is_archived {
        return Err(TriageError::new(
            TriageErrorCode::DocumentNotFound,
            "document is already archived",
        ));
    }
    let now = Utc::now();
    let points_deactivated = state
        .vector_store
        .archive_document(&doc_id, now)
        .await
        .map_err(|_| {
            TriageError::new(
                TriageErrorCode::DependencyUnavailable,
                "the vector index is unavailable",
            )
        })?;
    let archived = state.documents.archive(&doc_id, now).await?;
    if !archived {
        return Err(TriageError::new(
            TriageErrorCode::DocumentNotFound,
            "document does not exist or was already archived",
        ));
    }
    state
        .auth
        .audit
        .append(
            AuditEvent::new(
                AuditEventKind::DocumentArchived,
                Some(principal.user_id),
                json!({ "doc_id": doc_id, "points_deactivated": points_deactivated }),
            )
            .with_request_id(request_id_from(&headers)),
        )
        .await?;
    if let Err(err) = state
        .temporal_memory
        .record_sop_archive(crate::memory::SopArchiveSyncInput {
            doc_id: doc_id.clone(),
            doc_version: Some(document.active_version),
            segment: document.segment,
            archived_at: now,
            actor_user_id: Some(principal.user_id),
            request_id: Some(request_id_from(&headers)),
        })
        .await
    {
        tracing::warn!(
            doc_id = %doc_id,
            code = ?err.code,
            "post-commit temporal memory archive sync failed"
        );
    }
    Ok(Json(ArchiveDocumentResponse {
        doc_id,
        archived,
        points_deactivated,
    }))
}

fn parse_review_decision(raw: &str) -> Result<ReviewDecision, TriageError> {
    match raw {
        "approved" => Ok(ReviewDecision::Approve),
        "rejected" => Ok(ReviewDecision::Reject),
        _ => Err(invalid("decision must be 'approved' or 'rejected'")),
    }
}

pub async fn list_assets(
    State(state): State<ApiState>,
    RequireAdmin(_principal): RequireAdmin,
    Query(query): Query<AssetListQuery>,
) -> Result<Json<AssetListResponse>, TriageError> {
    let filter = query.filter()?;
    let cursor = query.cursor()?;
    let page = state.assets.list(&filter, query.limit, cursor).await?;
    Ok(Json(AssetListResponse {
        items: page.items.into_iter().map(AssetSummaryDto::from).collect(),
        next_cursor: page.next_cursor,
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
    let reviewed_at = Utc::now();
    let outcome = state
        .assets
        .decide_review(&asset_id, decision, principal.user_id, reviewed_at)
        .await?;
    match outcome {
        ReviewOutcome::Conflict => {
            return Err(TriageError::new(
                TriageErrorCode::ReviewConflict,
                "this asset was already reviewed with a different decision",
            ));
        }
        ReviewOutcome::Applied => {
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
        ReviewOutcome::Unchanged => {}
    }
    let stored =
        state.assets.get(&asset_id).await?.ok_or_else(|| {
            TriageError::new(TriageErrorCode::AssetNotFound, "asset does not exist")
        })?;
    if outcome == ReviewOutcome::Applied
        && decision == ReviewDecision::Approve
        && !stored.caption.trim().is_empty()
    {
        if let Ok(ver_u32) = u32::try_from(stored.doc_version) {
            if let Some(doc_ver) = std::num::NonZeroU32::new(ver_u32) {
                state
                    .vector_store
                    .reindex_approved_asset_caption(
                        &stored.doc_id,
                        doc_ver,
                        &stored.asset_id,
                        &stored.caption,
                    )
                    .await
                    .map_err(|err| {
                        TriageError::new(
                            TriageErrorCode::Internal,
                            format!("failed to reindex approved asset caption: {}", err.message),
                        )
                    })?;
            }
        }
    }
    Ok(Json(ReviewAssetResponse {
        asset_id,
        review_status: review_status_label(stored.review_status).to_string(),
        reviewed_at: stored.reviewed_at,
    }))
}

const MAX_BULK_REVIEW_ASSETS: usize = 500;
const MAX_AUDIT_BULK_ASSET_IDS: usize = 20;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BulkReviewAssetsRequest {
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
    pub unchanged: usize,
    pub conflicts: usize,
    pub missing: usize,
}

/// Audited bulk asset review endpoint (`POST /api/v1/admin/assets/bulk-review`) accepting
/// either up to 500 explicit `asset_ids` or a 64-char hex `content_sha256` (optionally scoped
/// by `doc_id`) to approve/reject duplicate or batched screenshots cleanly.
pub async fn bulk_review_assets(
    State(state): State<ApiState>,
    RequireAdmin(principal): RequireAdmin,
    headers: HeaderMap,
    Json(request): Json<BulkReviewAssetsRequest>,
) -> Result<Json<BulkReviewAssetsResponse>, TriageError> {
    let decision = parse_review_decision(&request.decision)?;
    let normalized_sha: Option<String>;
    let target_ids: Vec<String> = match (request.asset_ids, request.content_sha256.as_deref()) {
        (Some(ids), None) => {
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
            let doc_filter = request
                .doc_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty());
            normalized_sha = Some(sha.clone());
            state
                .assets
                .list_ids_by_sha256(&sha, doc_filter, MAX_BULK_REVIEW_ASSETS)
                .await?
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
    let mut unchanged = 0usize;
    let mut conflicts = 0usize;
    let mut missing = 0usize;
    let mut applied_sample: Vec<String> = Vec::new();
    let mut loop_error: Option<TriageError> = None;

    for asset_id in &target_ids {
        match state
            .assets
            .decide_review(asset_id, decision, principal.user_id, reviewed_at)
            .await
        {
            Ok(ReviewOutcome::Applied) => {
                applied += 1;
                if applied_sample.len() < MAX_AUDIT_BULK_ASSET_IDS {
                    applied_sample.push(asset_id.clone());
                }
                if decision == ReviewDecision::Approve {
                    if let Ok(Some(stored)) = state.assets.get(asset_id).await {
                        if !stored.caption.trim().is_empty() {
                            if let Ok(ver_u32) = u32::try_from(stored.doc_version) {
                                if let Some(doc_ver) = std::num::NonZeroU32::new(ver_u32) {
                                    if let Err(err) = state
                                        .vector_store
                                        .reindex_approved_asset_caption(
                                            &stored.doc_id,
                                            doc_ver,
                                            &stored.asset_id,
                                            &stored.caption,
                                        )
                                        .await
                                    {
                                        loop_error = Some(TriageError::new(
                                            TriageErrorCode::Internal,
                                            format!(
                                                "failed to reindex approved asset caption: {}",
                                                err.message
                                            ),
                                        ));
                                        break;
                                    }
                                }
                            }
                        }
                    }
                }
            }
            Ok(ReviewOutcome::Unchanged) => unchanged += 1,
            Ok(ReviewOutcome::Conflict) => conflicts += 1,
            Err(err) if err.code == TriageErrorCode::AssetNotFound => missing += 1,
            Err(err) => {
                loop_error = Some(err);
                break;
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
        unchanged,
        conflicts,
        missing,
    }))
}
