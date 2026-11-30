//! Admin SOP endpoints: document registry, ingest-results pipeline, similar search and
//! consistency reporting (spec §3.1, §8.4).
//!
//! The ingest pipeline is ordered exactly as agreed with AGY:
//! TX A version guard -> local asset validation + content_sha256 -> vector upsert (retry 2x on
//! PartialUpsert) -> TX B registry promotion + asset rows + DOCUMENT_REGISTERED audit.

use std::path::{Component, Path, PathBuf};

use axum::extract::{Path as UrlPath, Query, State};
use axum::http::StatusCode;
use axum::Json;
use chrono::Utc;
use serde_json::json;
use sop_core::{sha256_bytes, ExtractedAsset, SopSegment};
use sop_memory_rag::{SopMemoryErrorCode, UpsertOptions};

use crate::api::models::{
    ArchiveDocumentResponse, ConsistencyResponse, DocumentListQuery, DocumentListResponse,
    DocumentSummaryDto, RegisterIngestResponse, SimilarDocumentDto, SimilarDocumentQuery,
    SimilarDocumentResponse,
};
use crate::api::state::ApiState;
use crate::audit::{AuditEvent, AuditEventKind};
use crate::auth::middleware::RequireAdmin;
use crate::db::repositories::assets::AssetUpsert;
use crate::db::repositories::documents::DocumentPromotion;
use crate::error::{TriageError, TriageErrorCode};
use crate::models::IngestRegisterRequest;

/// Hard cap for one local asset file (screenshots are far smaller).
pub const MAX_ASSET_BYTES: u64 = 8 * 1024 * 1024;
/// Retries after `PartialUpsert` before the request fails without touching the registry.
pub const VECTOR_UPSERT_RETRIES: u8 = 2;
pub const DEFAULT_UPSERT_BATCH: usize = 8;

fn invalid(message: impl Into<String>) -> TriageError {
    TriageError::new(TriageErrorCode::InvalidArgument, message)
}

/// Resolves a `local://` storage URI inside `assets_root`, rejecting traversal, absolute
/// paths, Windows drive prefixes and any symlink escape.
pub fn resolve_local_asset_path(
    assets_root: &Path,
    storage_uri: &str,
) -> Result<PathBuf, TriageError> {
    let Some(relative) = storage_uri.strip_prefix("local://") else {
        return Err(TriageError::new(
            TriageErrorCode::AssetStorageUnsupported,
            "only local:// asset storage is supported",
        ));
    };
    if relative.trim().is_empty() {
        return Err(invalid("asset storage_uri has no path"));
    }
    let candidate = Path::new(relative);
    if candidate.is_absolute() {
        return Err(invalid("asset storage_uri must be relative"));
    }
    for component in candidate.components() {
        match component {
            Component::Normal(_) => {}
            _ => return Err(invalid("asset storage_uri must not contain '.' or '..'")),
        }
    }
    if relative.contains(':') {
        return Err(invalid("asset storage_uri must not contain a drive prefix"));
    }
    Ok(assets_root.join(candidate))
}

async fn local_asset_upsert(
    assets_root: &Path,
    asset: &ExtractedAsset,
) -> Result<AssetUpsert, TriageError> {
    let path = resolve_local_asset_path(assets_root, &asset.storage_uri)?;
    let metadata = tokio::fs::metadata(&path).await.map_err(|_| {
        TriageError::new(
            TriageErrorCode::AssetNotFound,
            "asset file referenced by storage_uri does not exist",
        )
    })?;
    if metadata.len() > MAX_ASSET_BYTES {
        return Err(TriageError::new(
            TriageErrorCode::PayloadTooLarge,
            "asset file exceeds the 8 MiB limit",
        ));
    }
    let root = tokio::fs::canonicalize(assets_root).await.map_err(|_| {
        TriageError::new(
            TriageErrorCode::ConfigInvalid,
            "assets_root is not readable",
        )
    })?;
    let canonical = tokio::fs::canonicalize(&path).await.map_err(|_| {
        TriageError::new(TriageErrorCode::AssetNotFound, "asset file is not readable")
    })?;
    if !canonical.starts_with(&root) {
        return Err(invalid("asset storage_uri escapes assets_root"));
    }
    let bytes = tokio::fs::read(&canonical).await.map_err(|_| {
        TriageError::new(TriageErrorCode::AssetNotFound, "asset file is not readable")
    })?;
    let upsert = AssetUpsert {
        asset_id: asset.asset_id.clone(),
        doc_id: asset.doc_id.clone(),
        doc_version: asset.doc_version.get() as i32,
        storage_uri: asset.storage_uri.clone(),
        mime_type: asset.mime_type.clone(),
        content_sha256: sha256_bytes(&bytes),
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
    Json(request): Json<IngestRegisterRequest>,
) -> Result<(StatusCode, Json<RegisterIngestResponse>), TriageError> {
    validate_ingest(&request)?;
    let ingest = request.ingest;
    let metadata = &ingest.metadata;
    let version = metadata.doc_version.get() as i32;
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
        chunk_count: ingest.chunks.len() as i32,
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
            .with_request_id(format!("ingest-{}", metadata.doc_id)),
        )
        .await?;

    Ok((
        StatusCode::CREATED,
        Json(RegisterIngestResponse {
            doc_id: metadata.doc_id.clone(),
            doc_version: version as u32,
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
        })?;
    let vector_version = vector_version.map(|version| version.get());
    Ok(Json(ConsistencyResponse {
        doc_id,
        consistent: vector_version == Some(document.active_version as u32),
        registry_version: document.active_version,
        vector_version,
    }))
}

pub async fn archive_document(
    State(state): State<ApiState>,
    RequireAdmin(principal): RequireAdmin,
    UrlPath(doc_id): UrlPath<String>,
) -> Result<Json<ArchiveDocumentResponse>, TriageError> {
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
            .with_request_id(format!("archive-{doc_id}")),
        )
        .await?;
    Ok(Json(ArchiveDocumentResponse {
        doc_id,
        archived,
        points_deactivated,
    }))
}

/// Keeps `SopSegment` in the public surface used by the handler tests.
pub fn segment_of(segment: SopSegment) -> SopSegment {
    segment
}
