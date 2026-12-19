use crate::embedder::DenseEmbedder;
use crate::error::{PartialUpsertReport, SopMemoryError, SopMemoryErrorCode};
use crate::models::{SopMemoryConfig, UpsertOptions, UpsertReport};
use crate::tokens::{chunk_point_id, extract_strict_tokens, join_lexical_text};
use crate::transport::{
    ChunkPayload, PayloadIndexKind, PayloadIndexSpec, PayloadUpdate, PointFilter, QdrantTransport,
    ScrollCursor, ScrollPage, StoredPoint,
};
use chrono::{DateTime, Utc};
use sop_core::{scrub_secrets, sha256_text, IngestResult};
use std::collections::{HashMap, HashSet};
use std::num::NonZeroU32;
use std::sync::{Arc, Mutex as StdMutex, Weak};
use std::time::Duration;
use tokio::sync::Mutex as AsyncMutex;
use uuid::Uuid;

const LONG_CHUNK_CHAR_THRESHOLD: usize = 1500;
const UPSERT_POINTS_BATCH_SIZE: usize = 64;
const REINDEX_SCROLL_PAGE_SIZE: u32 = 128;

pub const REQUIRED_PAYLOAD_INDEXES: &[PayloadIndexSpec] = &[
    PayloadIndexSpec {
        field_name: "doc_id",
        kind: PayloadIndexKind::Keyword,
    },
    PayloadIndexSpec {
        field_name: "segment",
        kind: PayloadIndexKind::Keyword,
    },
    PayloadIndexSpec {
        field_name: "source_type",
        kind: PayloadIndexKind::Keyword,
    },
    PayloadIndexSpec {
        field_name: "doc_version",
        kind: PayloadIndexKind::Integer,
    },
    PayloadIndexSpec {
        field_name: "chunk_index",
        kind: PayloadIndexKind::Integer,
    },
    PayloadIndexSpec {
        field_name: "is_active",
        kind: PayloadIndexKind::Bool,
    },
    PayloadIndexSpec {
        field_name: "valid_from",
        kind: PayloadIndexKind::Datetime,
    },
    PayloadIndexSpec {
        field_name: "role_acl",
        kind: PayloadIndexKind::Keyword,
    },
    PayloadIndexSpec {
        field_name: "ingest_run_id",
        kind: PayloadIndexKind::Keyword,
    },
    PayloadIndexSpec {
        field_name: "strict_tokens",
        kind: PayloadIndexKind::Keyword,
    },
    PayloadIndexSpec {
        field_name: "lexical_text",
        kind: PayloadIndexKind::TextBm25,
    },
];

pub fn validate_ingest_input(
    result: &IngestResult,
    opts: UpsertOptions,
) -> Result<(), SopMemoryError> {
    if opts.batch_size == 0 {
        return Err(SopMemoryError::new(
            SopMemoryErrorCode::InvalidArgument,
            "UpsertOptions.batch_size must be > 0",
        ));
    }
    let meta = &result.metadata;
    if meta.doc_id.is_empty() || meta.doc_id != meta.doc_id.trim() {
        return Err(SopMemoryError::new(
            SopMemoryErrorCode::InvalidChunk,
            "metadata.doc_id must be non-empty and trimmed",
        ));
    }
    if !meta.is_active || meta.valid_until.is_some() {
        return Err(SopMemoryError::new(
            SopMemoryErrorCode::InvalidChunk,
            "active ingest requires metadata.is_active == true and metadata.valid_until == None",
        ));
    }
    if result.chunks.is_empty() {
        return Err(SopMemoryError::new(
            SopMemoryErrorCode::InvalidChunk,
            "IngestResult.chunks must not be empty",
        ));
    }

    let mut seen_ids = HashSet::with_capacity(result.chunks.len());
    for chunk in &result.chunks {
        if chunk.chunk_id.is_empty() || chunk.chunk_id != chunk.chunk_id.trim() {
            return Err(SopMemoryError::new(
                SopMemoryErrorCode::InvalidChunk,
                "chunk.chunk_id must be non-empty and trimmed",
            ));
        }
        if !seen_ids.insert(chunk.chunk_id.as_str()) {
            return Err(SopMemoryError::new(
                SopMemoryErrorCode::InvalidChunk,
                "duplicate chunk_id within IngestResult",
            ));
        }
        if chunk.content.trim().is_empty() {
            return Err(SopMemoryError::new(
                SopMemoryErrorCode::InvalidChunk,
                "chunk.content must not be empty",
            ));
        }
        if !chunk.is_active || chunk.valid_until.is_some() {
            return Err(SopMemoryError::new(
                SopMemoryErrorCode::InvalidChunk,
                "active ingest requires chunk.is_active == true and chunk.valid_until == None",
            ));
        }
        if chunk.doc_id != meta.doc_id
            || chunk.doc_version != meta.doc_version
            || chunk.segment != meta.segment
            || chunk.source_type != meta.source_type
        {
            return Err(SopMemoryError::new(
                SopMemoryErrorCode::InvalidChunk,
                "chunk metadata does not match IngestResult.metadata",
            ));
        }
        if chunk.asset_ids.len() != chunk.asset_captions.len() {
            return Err(SopMemoryError::new(
                SopMemoryErrorCode::InvalidChunk,
                "chunk asset_ids and asset_captions length mismatch",
            ));
        }
        if chunk.role_acl.is_empty() || chunk.role_acl.iter().any(|r| r.is_empty() || r != r.trim())
        {
            return Err(SopMemoryError::new(
                SopMemoryErrorCode::InvalidRoleAcl,
                "chunk.role_acl must be non-empty and contain only trimmed non-empty roles",
            ));
        }
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocumentVersionInspection {
    pub version: u32,
    pub active_chunk_count: usize,
    pub canonical_chunks_sha256: String,
    pub stored_vs_recomputed_mismatch_count: usize,
    pub max_revision_seq: i64,
    pub min_revision_seq: i64,
}

/// JSON tuples give the sorted pairs an unambiguous encoding even for IDs
/// containing punctuation or newlines. Never trust a caller-provided digest.
pub fn canonical_chunks_sha256<'a>(
    chunks: impl IntoIterator<Item = (&'a str, &'a str)>,
) -> Result<String, SopMemoryError> {
    let pairs = chunks
        .into_iter()
        .map(|(id, text)| (id, sha256_text(&scrub_secrets(text))))
        .collect();
    hash_pairs(pairs)
}

fn hash_pairs(mut pairs: Vec<(&str, String)>) -> Result<String, SopMemoryError> {
    pairs.sort_unstable_by_key(|pair| pair.0);
    if pairs.windows(2).any(|p| p[0].0 == p[1].0) {
        return Err(SopMemoryError::new(
            SopMemoryErrorCode::InvalidChunk,
            "duplicate chunk_id",
        ));
    }
    let bytes = serde_json::to_vec(&pairs).map_err(|_| {
        SopMemoryError::new(
            SopMemoryErrorCode::InvalidChunk,
            "cannot encode canonical pairs",
        )
    })?;
    Ok(sop_core::sha256_bytes(&bytes))
}

pub fn inspect_payloads(
    points: Vec<ChunkPayload>,
) -> Result<Vec<DocumentVersionInspection>, SopMemoryError> {
    let mut groups = std::collections::BTreeMap::new();
    for point in points.into_iter().filter(|p| p.is_active) {
        groups
            .entry(point.doc_version.get())
            .or_insert_with(Vec::new)
            .push(point);
    }
    groups
        .into_iter()
        .map(|(version, points)| {
            let mut mismatches = 0;
            let pairs = points
                .iter()
                .map(|p| {
                    let digest = sha256_text(&scrub_secrets(&p.content));
                    mismatches += usize::from(p.content_sha256 != digest);
                    (p.chunk_id.as_str(), digest)
                })
                .collect();
            Ok(DocumentVersionInspection {
                version,
                active_chunk_count: points.len(),
                canonical_chunks_sha256: hash_pairs(pairs)?,
                stored_vs_recomputed_mismatch_count: mismatches,
                max_revision_seq: points
                    .iter()
                    .map(|p| p.revision_seq)
                    .max()
                    .unwrap_or_default(),
                min_revision_seq: points
                    .iter()
                    .map(|p| p.revision_seq)
                    .min()
                    .unwrap_or_default(),
            })
        })
        .collect()
}

#[async_trait::async_trait]
pub trait SopVectorStore: Send + Sync {
    async fn ensure_collection(&self) -> Result<(), SopMemoryError>;
    async fn health_check(&self) -> Result<(), SopMemoryError>;
    async fn upsert_ingest_result(
        &self,
        result: &IngestResult,
        opts: UpsertOptions,
    ) -> Result<UpsertReport, SopMemoryError>;
    async fn upsert_revision(
        &self,
        _result: &IngestResult,
        _opts: UpsertOptions,
        _revision_seq: i64,
    ) -> Result<UpsertReport, SopMemoryError> {
        Err(SopMemoryError::new(
            SopMemoryErrorCode::QdrantUnavailable,
            "revision writes unavailable",
        ))
    }
    async fn inspect_document_versions(
        &self,
        _doc_id: &str,
    ) -> Result<Vec<DocumentVersionInspection>, SopMemoryError> {
        Err(SopMemoryError::new(
            SopMemoryErrorCode::QdrantUnavailable,
            "version inspection unavailable",
        ))
    }
    async fn archive_document(
        &self,
        doc_id: &str,
        archived_at: DateTime<Utc>,
    ) -> Result<u64, SopMemoryError>;
    async fn active_version(&self, doc_id: &str) -> Result<Option<NonZeroU32>, SopMemoryError>;

    /// Reindexes an approved asset's scrubbed caption into `asset_captions`, `lexical_text`,
    /// `strict_tokens`, and dense vectors for matching chunks (H10). Returns the number of
    /// chunks actually repaired (0 when every matching chunk already matches the target).
    /// The sweep is a single paged traversal (`scroll_chunks_page`, 128 points per page, until
    /// `next_offset` is `None`); the read-only publication inspection is the separate
    /// `is_asset_caption_published` pass.
    async fn reindex_approved_asset_caption(
        &self,
        _doc_id: &str,
        _doc_version: NonZeroU32,
        _asset_id: &str,
        _approved_caption: &str,
    ) -> Result<u64, SopMemoryError> {
        Ok(0)
    }

    /// H10c read-only inspection: returns `true` only when at least one chunk of
    /// `(doc_id, doc_version)` references `asset_id` AND every referencing chunk already carries
    /// the scrubbed caption plus matching derived `lexical_text`/`strict_tokens`.
    async fn is_asset_caption_published(
        &self,
        _doc_id: &str,
        _doc_version: NonZeroU32,
        _asset_id: &str,
        _approved_caption: &str,
    ) -> Result<bool, SopMemoryError> {
        Ok(false)
    }
}

pub struct QdrantSopStore<T: QdrantTransport, E: DenseEmbedder> {
    config: SopMemoryConfig,
    transport: Arc<T>,
    embedder: Arc<E>,
    doc_locks: StdMutex<HashMap<String, Weak<AsyncMutex<()>>>>,
}

impl<T: QdrantTransport, E: DenseEmbedder> QdrantSopStore<T, E> {
    pub fn new(
        config: SopMemoryConfig,
        transport: Arc<T>,
        embedder: Arc<E>,
    ) -> Result<Self, SopMemoryError> {
        config.validate()?;
        if embedder.dimension() == 0 || embedder.max_length() == 0 {
            return Err(SopMemoryError::new(
                SopMemoryErrorCode::InvalidArgument,
                "embedder dimension and max_length must be > 0",
            ));
        }
        Ok(Self {
            config,
            transport,
            embedder,
            doc_locks: StdMutex::new(HashMap::new()),
        })
    }

    fn doc_lock(&self, doc_id: &str) -> Arc<AsyncMutex<()>> {
        let mut map = self
            .doc_locks
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        map.retain(|_, w| w.strong_count() > 0);
        if let Some(existing) = map.get(doc_id).and_then(Weak::upgrade) {
            return existing;
        }
        let fresh = Arc::new(AsyncMutex::new(()));
        map.insert(doc_id.to_string(), Arc::downgrade(&fresh));
        fresh
    }

    fn validate_doc_id(doc_id: &str) -> Result<(), SopMemoryError> {
        if doc_id.is_empty() || doc_id != doc_id.trim() {
            return Err(SopMemoryError::new(
                SopMemoryErrorCode::InvalidArgument,
                "doc_id must be non-empty and trimmed",
            ));
        }
        Ok(())
    }

    async fn embed_batch_checked(&self, texts: &[String]) -> Result<Vec<Vec<f32>>, SopMemoryError> {
        let timeout = Duration::from_millis(self.config.ingest_batch_timeout_ms);
        let vectors = tokio::time::timeout(timeout, self.embedder.embed(texts))
            .await
            .map_err(|_| {
                SopMemoryError::new(
                    SopMemoryErrorCode::EmbeddingFailed,
                    "ingestion embedding batch timed out",
                )
            })??;
        let expected_dim = self.embedder.dimension();
        if vectors.len() != texts.len() {
            return Err(SopMemoryError::new(
                SopMemoryErrorCode::EmbeddingFailed,
                "embedder returned mismatched vector count",
            ));
        }
        for vec in &vectors {
            if vec.len() != expected_dim || vec.iter().any(|x| !x.is_finite()) {
                return Err(SopMemoryError::new(
                    SopMemoryErrorCode::EmbeddingFailed,
                    "embedder returned wrong vector dimension or non-finite values",
                ));
            }
        }
        Ok(vectors)
    }

    fn normalized_asset_caption(approved_caption: &str) -> String {
        scrub_secrets(approved_caption).trim().to_string()
    }

    /// H10c: rebuilds caption-derived payload fields for one chunk referencing `asset_id`.
    /// Returns `None` when the chunk does not reference the asset; otherwise `(payload, changed)`
    /// where `changed == false` means the stored payload already matches the exact target.
    fn rebuilt_payload_with_caption(
        payload: &ChunkPayload,
        asset_id: &str,
        scrubbed_caption: &str,
    ) -> Option<(ChunkPayload, bool)> {
        let pos = payload.asset_ids.iter().position(|id| id == asset_id)?;
        let mut candidate = payload.clone();
        let mut changed = false;
        if candidate.asset_captions.len() < candidate.asset_ids.len() {
            candidate
                .asset_captions
                .resize(candidate.asset_ids.len(), String::new());
            changed = true;
        }
        if candidate.asset_captions.get(pos).map(String::as_str) != Some(scrubbed_caption) {
            if candidate.asset_captions.len() <= pos {
                candidate.asset_captions.resize(pos + 1, String::new());
            }
            candidate.asset_captions[pos] = scrubbed_caption.to_string();
            changed = true;
        }
        let filename_stem = std::path::Path::new(&candidate.source_filename)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .trim();
        let mut lexical_path = Vec::with_capacity(candidate.section_path.len() + 1);
        if !filename_stem.is_empty()
            && !candidate
                .section_path
                .iter()
                .any(|p| p.eq_ignore_ascii_case(filename_stem))
        {
            lexical_path.push(filename_stem.to_string());
        }
        lexical_path.extend(candidate.section_path.iter().cloned());
        let lexical_text =
            join_lexical_text(&lexical_path, &candidate.content, &candidate.asset_captions);
        let strict_tokens = extract_strict_tokens(&lexical_text).all_tokens();
        if candidate.lexical_text != lexical_text || candidate.strict_tokens != strict_tokens {
            changed = true;
        }
        candidate.lexical_text = lexical_text;
        candidate.strict_tokens = strict_tokens;
        Some((candidate, changed))
    }

    /// H10b: embeds one page's repaired payloads using the bounded default ingest batching
    /// (`UpsertOptions::default().batch_size`, long chunks forced to batch size 1).
    async fn embed_updated_payloads(
        &self,
        payloads: &[ChunkPayload],
    ) -> Result<Vec<Vec<f32>>, SopMemoryError> {
        if payloads.is_empty() {
            return Ok(Vec::new());
        }
        let batch_size = UpsertOptions::default().batch_size.max(1);
        let char_lens: Vec<usize> = payloads
            .iter()
            .map(|payload| payload.lexical_text.chars().count())
            .collect();
        let mut order: Vec<usize> = (0..payloads.len()).collect();
        order.sort_by_key(|&idx| char_lens[idx]);
        let mut embeddings: Vec<Option<Vec<f32>>> = vec![None; payloads.len()];
        let mut cursor = 0usize;
        while cursor < order.len() {
            let first_len = char_lens[order[cursor]];
            let batch_indices: Vec<usize> = if first_len > LONG_CHUNK_CHAR_THRESHOLD {
                let single = vec![order[cursor]];
                cursor += 1;
                single
            } else {
                let mut batch = Vec::with_capacity(batch_size);
                while cursor < order.len() && batch.len() < batch_size {
                    if char_lens[order[cursor]] > LONG_CHUNK_CHAR_THRESHOLD {
                        break;
                    }
                    batch.push(order[cursor]);
                    cursor += 1;
                }
                batch
            };
            let texts: Vec<String> = batch_indices
                .iter()
                .map(|&idx| payloads[idx].lexical_text.clone())
                .collect();
            let vectors = self.embed_batch_checked(&texts).await?;
            for (idx, vector) in batch_indices.into_iter().zip(vectors) {
                embeddings[idx] = Some(vector);
            }
        }
        embeddings
            .into_iter()
            .map(|maybe| {
                maybe.ok_or_else(|| {
                    SopMemoryError::new(
                        SopMemoryErrorCode::EmbeddingFailed,
                        "missing embedding vector after batching",
                    )
                })
            })
            .collect()
    }

    /// H10b: writes one page's repaired payloads in bounded gRPC upsert batches (`64`).
    async fn write_repaired_payloads(
        &self,
        payloads: Vec<ChunkPayload>,
    ) -> Result<u64, SopMemoryError> {
        if payloads.is_empty() {
            return Ok(0);
        }
        let vectors = self.embed_updated_payloads(&payloads).await?;
        let mut points: Vec<StoredPoint> = payloads
            .into_iter()
            .zip(vectors)
            .map(|(payload, dense_vector)| StoredPoint {
                point_id: chunk_point_id(&payload.doc_id, payload.doc_version, &payload.chunk_id),
                dense_vector,
                payload,
            })
            .collect();
        let mut written = 0u64;
        while !points.is_empty() {
            let split_at = points.len().min(UPSERT_POINTS_BATCH_SIZE);
            let rest = points.split_off(split_at);
            let batch_len = points.len() as u64;
            self.transport
                .upsert_points(&self.config.collection, points)
                .await?;
            written += batch_len;
            points = rest;
        }
        Ok(written)
    }
}

#[async_trait::async_trait]
impl<T: QdrantTransport, E: DenseEmbedder> SopVectorStore for QdrantSopStore<T, E> {
    async fn ensure_collection(&self) -> Result<(), SopMemoryError> {
        let expected_dim = self.embedder.dimension() as u64;
        let existing = self
            .transport
            .collection_schema(&self.config.collection)
            .await?;

        let existing_indexes = match existing {
            None => {
                self.transport
                    .create_collection(&self.config.collection, expected_dim)
                    .await?;
                HashMap::new()
            }
            Some(schema) => {
                if schema.dense_dim != expected_dim || !schema.is_cosine {
                    return Err(SopMemoryError::new(
                        SopMemoryErrorCode::SchemaMismatch,
                        "existing Qdrant collection has incompatible dense vector dimension or distance",
                    ));
                }
                schema.payload_indexes
            }
        };

        for spec in REQUIRED_PAYLOAD_INDEXES {
            match existing_indexes.get(spec.field_name) {
                None => {
                    self.transport
                        .create_payload_index(&self.config.collection, *spec)
                        .await?;
                }
                Some(kind) if *kind == spec.kind => {}
                Some(_) => {
                    return Err(SopMemoryError::new(
                        SopMemoryErrorCode::SchemaMismatch,
                        format!(
                            "existing payload index '{}' has incompatible type",
                            spec.field_name
                        ),
                    ));
                }
            }
        }
        Ok(())
    }

    async fn health_check(&self) -> Result<(), SopMemoryError> {
        self.transport.health_check(&self.config.collection).await
    }

    async fn upsert_ingest_result(
        &self,
        result: &IngestResult,
        opts: UpsertOptions,
    ) -> Result<UpsertReport, SopMemoryError> {
        self.upsert_revision(result, opts, 0).await
    }

    async fn inspect_document_versions(
        &self,
        doc_id: &str,
    ) -> Result<Vec<DocumentVersionInspection>, SopMemoryError> {
        Self::validate_doc_id(doc_id)?;
        let filter = PointFilter {
            doc_id: Some(doc_id.to_owned()),
            is_active: Some(true),
            ..Default::default()
        };
        // scroll_chunks follows Qdrant's opaque offsets in bounded pages.
        let points = self
            .transport
            .scroll_chunks(&self.config.collection, &filter, u32::MAX)
            .await?;
        inspect_payloads(points)
    }

    async fn upsert_revision(
        &self,
        result: &IngestResult,
        opts: UpsertOptions,
        revision_seq: i64,
    ) -> Result<UpsertReport, SopMemoryError> {
        // Step 1: fail-closed validation before lock / Qdrant
        validate_ingest_input(result, opts)?;

        let meta = &result.metadata;
        let doc_id = meta.doc_id.as_str();

        // Step 2: acquire per-doc_id async lock
        let lock = self.doc_lock(doc_id);
        let _guard = lock.lock().await;

        // Step 3: rollback guard against max known version (active + archived)
        if let Some(max_v) = self
            .transport
            .max_doc_version(&self.config.collection, doc_id, false)
            .await?
        {
            if meta.doc_version < max_v && !opts.allow_version_rollback {
                return Err(SopMemoryError::new(
                    SopMemoryErrorCode::StaleVersionRejected,
                    format!(
                        "doc_version {} is older than known version {} for doc_id '{}'",
                        meta.doc_version, max_v, doc_id
                    ),
                ));
            }
        }

        // Step 4: scrub, extract strict_tokens, warn on long heuristic, & length-sorted batch embed
        let run_id = Uuid::new_v4().to_string();
        let warn_char_limit = self.embedder.max_length().saturating_mul(3);
        let mut prepared_payloads = Vec::with_capacity(result.chunks.len());
        let mut char_lens = Vec::with_capacity(result.chunks.len());
        let scrubbed_filename = scrub_secrets(&result.metadata.source_filename);
        let filename_stem = scrubbed_filename
            .rsplit_once('.')
            .map(|(stem, _)| stem)
            .unwrap_or(&scrubbed_filename)
            .trim();
        let approved_asset_ids: std::collections::HashSet<&str> = result
            .assets
            .iter()
            .filter(|a| a.review_status == sop_core::AssetReviewStatus::Approved)
            .map(|a| a.asset_id.as_str())
            .collect();
        // H10a: fail-closed asset review gate — every caption is filtered against
        // `approved_asset_ids`, even when `result.assets` is empty.
        for chunk in &result.chunks {
            let scrubbed_path: Vec<String> = chunk
                .section_path
                .iter()
                .map(|s| scrub_secrets(s))
                .collect();
            let scrubbed_heading = scrub_secrets(&chunk.section_heading);
            let scrubbed_content = scrub_secrets(&chunk.content);
            let scrubbed_captions: Vec<String> = chunk
                .asset_captions
                .iter()
                .enumerate()
                .map(|(idx, s)| {
                    let is_approved = chunk
                        .asset_ids
                        .get(idx)
                        .is_some_and(|id| approved_asset_ids.contains(id.as_str()));
                    if !is_approved {
                        return String::new();
                    }
                    scrub_secrets(s)
                })
                .collect();
            let content_sha256 = sha256_text(&scrubbed_content);
            // Prepend the cleaned document title stem to lexical_text so BGE-M3 dense vectors,
            // Qdrant BM25, and optional rerankers can match SOP titles on terse PPTX/PDF slides.
            let mut lexical_path = Vec::with_capacity(scrubbed_path.len() + 1);
            if !filename_stem.is_empty()
                && !scrubbed_path
                    .iter()
                    .any(|p| p.eq_ignore_ascii_case(filename_stem))
            {
                lexical_path.push(filename_stem.to_string());
            }
            lexical_path.extend(scrubbed_path.iter().cloned());
            let lexical_text =
                join_lexical_text(&lexical_path, &scrubbed_content, &scrubbed_captions);
            let char_len = lexical_text.chars().count();
            if char_len > warn_char_limit {
                tracing::warn!(
                    chunk_id = %chunk.chunk_id,
                    char_len,
                    max_length = self.embedder.max_length(),
                    "chunk lexical_text exceeds conservative 3x max_length heuristic and may be truncated"
                );
            }
            let strict_tokens = extract_strict_tokens(&lexical_text).all_tokens();
            char_lens.push(char_len);
            prepared_payloads.push(ChunkPayload {
                revision_seq,
                chunk_id: chunk.chunk_id.clone(),
                chunk_index: chunk.chunk_index,
                doc_id: chunk.doc_id.clone(),
                source_filename: chunk.source_filename.clone(),
                source_file_sha256: chunk.source_file_sha256.clone(),
                segment: chunk.segment,
                source_type: chunk.source_type,
                doc_version: chunk.doc_version,
                is_active: true,
                valid_from: meta.valid_from,
                valid_until: None,
                role_acl: chunk.role_acl.clone(),
                section_path: scrubbed_path,
                section_heading: scrubbed_heading,
                content: scrubbed_content,
                has_code_or_cli: chunk.has_code_or_cli,
                oversized_atomic_split: chunk.oversized_atomic_split,
                asset_ids: chunk.asset_ids.clone(),
                asset_captions: scrubbed_captions,
                content_sha256,
                lexical_text,
                strict_tokens,
                ingest_run_id: run_id.clone(),
                source_span: chunk.source_span,
            });
        }

        // Sort indices by precomputed char length; short chunks batched up to opts.batch_size, >1500 chars forced batch=1
        let mut order: Vec<usize> = (0..prepared_payloads.len()).collect();
        order.sort_by_key(|&i| char_lens[i]);

        let mut embeddings: Vec<Option<Vec<f32>>> = vec![None; prepared_payloads.len()];
        let mut cursor = 0usize;
        while cursor < order.len() {
            let first_len = char_lens[order[cursor]];
            let batch_indices: Vec<usize> = if first_len > LONG_CHUNK_CHAR_THRESHOLD {
                let slice = vec![order[cursor]];
                cursor += 1;
                slice
            } else {
                let mut batch = Vec::with_capacity(opts.batch_size);
                while cursor < order.len() && batch.len() < opts.batch_size {
                    if char_lens[order[cursor]] > LONG_CHUNK_CHAR_THRESHOLD {
                        break;
                    }
                    batch.push(order[cursor]);
                    cursor += 1;
                }
                batch
            };

            let batch_texts: Vec<String> = batch_indices
                .iter()
                .map(|&idx| prepared_payloads[idx].lexical_text.clone())
                .collect();
            let vecs = self.embed_batch_checked(&batch_texts).await?;
            for (idx, vec) in batch_indices.into_iter().zip(vecs) {
                embeddings[idx] = Some(vec);
            }
        }

        // Step 5: upsert new version points in bounded gRPC batches (wait = true)
        let mut points = Vec::with_capacity(prepared_payloads.len());
        for (payload, maybe_vec) in prepared_payloads.into_iter().zip(embeddings) {
            let dense_vector = maybe_vec.ok_or_else(|| {
                SopMemoryError::new(
                    SopMemoryErrorCode::EmbeddingFailed,
                    "missing embedding vector after batching",
                )
            })?;
            let point_id = chunk_point_id(&payload.doc_id, payload.doc_version, &payload.chunk_id);
            points.push(StoredPoint {
                point_id,
                dense_vector,
                payload,
            });
        }
        let mut points_upserted = 0usize;
        let mut pending = points;
        while !pending.is_empty() {
            let split_at = pending.len().min(UPSERT_POINTS_BATCH_SIZE);
            let rest = pending.split_off(split_at);
            let batch_len = pending.len();
            if let Err(e) = self
                .transport
                .upsert_points(&self.config.collection, pending)
                .await
            {
                if points_upserted == 0 {
                    return Err(e);
                }
                return Err(SopMemoryError::partial_upsert(
                    format!("step 5 upsert batch failed mid-document: {}", e.message),
                    PartialUpsertReport {
                        failed_step: "upsert_points".to_string(),
                        points_upserted,
                        points_deactivated: 0,
                        points_pruned: 0,
                    },
                ));
            }
            points_upserted += batch_len;
            pending = rest;
        }

        // Step 6: count & deactivate older/other active versions (wait = true)
        let deactivate_filter = if opts.allow_version_rollback {
            PointFilter {
                doc_id: Some(doc_id.to_string()),
                is_active: Some(true),
                doc_version_ne: Some(meta.doc_version.get()),
                ..Default::default()
            }
        } else {
            PointFilter {
                doc_id: Some(doc_id.to_string()),
                is_active: Some(true),
                doc_version_lt: Some(meta.doc_version.get()),
                ..Default::default()
            }
        };
        let to_deactivate = match self
            .transport
            .count_points(&self.config.collection, &deactivate_filter)
            .await
        {
            Ok(n) => n,
            Err(e) => {
                return Err(SopMemoryError::partial_upsert(
                    format!("step 6 count failed after upsert: {}", e.message),
                    PartialUpsertReport {
                        failed_step: "deactivate_old_versions".to_string(),
                        points_upserted,
                        points_deactivated: 0,
                        points_pruned: 0,
                    },
                ));
            }
        };
        let points_deactivated = if to_deactivate > 0 {
            let update = PayloadUpdate {
                is_active: false,
                valid_until: Utc::now().max(meta.valid_from),
            };
            if let Err(e) = self
                .transport
                .set_payload(&self.config.collection, &deactivate_filter, &update)
                .await
            {
                return Err(SopMemoryError::partial_upsert(
                    format!("step 6 deactivate failed after upsert: {}", e.message),
                    PartialUpsertReport {
                        failed_step: "deactivate_old_versions".to_string(),
                        points_upserted,
                        points_deactivated: 0,
                        points_pruned: 0,
                    },
                ));
            }
            to_deactivate
        } else {
            0
        };

        // Step 7: O(1) count & prune stale chunks from previous uploads of the same (doc_id, doc_version)
        let prune_filter = PointFilter {
            doc_id: Some(doc_id.to_string()),
            doc_version_eq: Some(meta.doc_version.get()),
            ingest_run_id_ne: Some(run_id),
            ..Default::default()
        };
        let to_prune = match self
            .transport
            .count_points(&self.config.collection, &prune_filter)
            .await
        {
            Ok(n) => n,
            Err(e) => {
                return Err(SopMemoryError::partial_upsert(
                    format!("step 7 prune count failed: {}", e.message),
                    PartialUpsertReport {
                        failed_step: "prune_stale_chunks".to_string(),
                        points_upserted,
                        points_deactivated,
                        points_pruned: 0,
                    },
                ));
            }
        };
        let points_pruned = if to_prune > 0 {
            if let Err(e) = self
                .transport
                .delete_points(&self.config.collection, &prune_filter)
                .await
            {
                return Err(SopMemoryError::partial_upsert(
                    format!("step 7 prune delete failed: {}", e.message),
                    PartialUpsertReport {
                        failed_step: "prune_stale_chunks".to_string(),
                        points_upserted,
                        points_deactivated,
                        points_pruned: 0,
                    },
                ));
            }
            to_prune
        } else {
            0
        };

        Ok(UpsertReport {
            points_upserted,
            points_deactivated,
            points_pruned,
        })
    }

    async fn archive_document(
        &self,
        doc_id: &str,
        archived_at: DateTime<Utc>,
    ) -> Result<u64, SopMemoryError> {
        Self::validate_doc_id(doc_id)?;
        let lock = self.doc_lock(doc_id);
        let _guard = lock.lock().await;

        let filter = PointFilter {
            doc_id: Some(doc_id.to_string()),
            is_active: Some(true),
            ..Default::default()
        };
        let count = self
            .transport
            .count_points(&self.config.collection, &filter)
            .await?;
        if count > 0 {
            self.transport
                .set_payload(
                    &self.config.collection,
                    &filter,
                    &PayloadUpdate {
                        is_active: false,
                        valid_until: archived_at,
                    },
                )
                .await?;
        }
        Ok(count)
    }

    async fn active_version(&self, doc_id: &str) -> Result<Option<NonZeroU32>, SopMemoryError> {
        Self::validate_doc_id(doc_id)?;
        self.transport
            .max_doc_version(&self.config.collection, doc_id, true)
            .await
    }

    async fn reindex_approved_asset_caption(
        &self,
        doc_id: &str,
        doc_version: NonZeroU32,
        asset_id: &str,
        approved_caption: &str,
    ) -> Result<u64, SopMemoryError> {
        Self::validate_doc_id(doc_id)?;
        let scrubbed_caption = Self::normalized_asset_caption(approved_caption);
        if scrubbed_caption.is_empty() {
            return Ok(0);
        }
        let doc_lock = self.doc_lock(doc_id);
        let _guard = doc_lock.lock().await;
        let filter = PointFilter {
            doc_id: Some(doc_id.to_string()),
            doc_version_eq: Some(doc_version.get()),
            ..Default::default()
        };
        let mut cursor: Option<ScrollCursor> = None;
        let mut repaired_total = 0u64;
        loop {
            let page = self
                .transport
                .scroll_chunks_page(
                    &self.config.collection,
                    &filter,
                    REINDEX_SCROLL_PAGE_SIZE,
                    cursor,
                )
                .await?;
            let ScrollPage {
                points,
                next_offset,
            } = page;
            if points.is_empty() {
                break;
            }
            let mut to_write = Vec::new();
            for payload in points {
                if let Some((rebuilt, changed)) =
                    Self::rebuilt_payload_with_caption(&payload, asset_id, &scrubbed_caption)
                {
                    if changed {
                        to_write.push(rebuilt);
                    }
                }
            }
            if !to_write.is_empty() {
                repaired_total += self.write_repaired_payloads(to_write).await?;
            }
            match next_offset {
                Some(next) => cursor = Some(next),
                None => break,
            }
        }
        Ok(repaired_total)
    }

    async fn is_asset_caption_published(
        &self,
        doc_id: &str,
        doc_version: NonZeroU32,
        asset_id: &str,
        approved_caption: &str,
    ) -> Result<bool, SopMemoryError> {
        Self::validate_doc_id(doc_id)?;
        let scrubbed_caption = Self::normalized_asset_caption(approved_caption);
        if scrubbed_caption.is_empty() {
            return Ok(false);
        }
        let filter = PointFilter {
            doc_id: Some(doc_id.to_string()),
            doc_version_eq: Some(doc_version.get()),
            ..Default::default()
        };
        let mut cursor: Option<ScrollCursor> = None;
        let mut found = false;
        loop {
            let page = self
                .transport
                .scroll_chunks_page(
                    &self.config.collection,
                    &filter,
                    REINDEX_SCROLL_PAGE_SIZE,
                    cursor,
                )
                .await?;
            let ScrollPage {
                points,
                next_offset,
            } = page;
            if points.is_empty() {
                break;
            }
            for payload in &points {
                if let Some((_, changed)) =
                    Self::rebuilt_payload_with_caption(payload, asset_id, &scrubbed_caption)
                {
                    found = true;
                    if changed {
                        return Ok(false);
                    }
                }
            }
            match next_offset {
                Some(next) => cursor = Some(next),
                None => break,
            }
        }
        Ok(found)
    }
}
