use crate::error::{SopMemoryError, SopMemoryErrorCode};
use chrono::{DateTime, Utc};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use sop_core::{SopSegment, SourceType, UnicodeScalarSpan};
use std::fmt;
use std::num::NonZeroU32;
use std::path::PathBuf;

pub const DEFAULT_BGE_M3_DIM: usize = 1024;
pub const MAX_MODEL_CONTEXT_LENGTH: usize = 8192;
pub const DEFAULT_MIN_DOMAIN_PACK_DENSE_COSINE: f32 = 0.68;
pub const DEFAULT_MIN_DOMAIN_PACK_LEXICAL_FLOOR_COSINE: f32 = 0.60;

fn default_min_domain_pack_dense_cosine() -> f32 {
    DEFAULT_MIN_DOMAIN_PACK_DENSE_COSINE
}

fn default_min_domain_pack_lexical_floor_cosine() -> f32 {
    DEFAULT_MIN_DOMAIN_PACK_LEXICAL_FLOOR_COSINE
}

#[derive(Clone, Serialize, Deserialize, JsonSchema)]
pub struct SopMemoryConfig {
    pub qdrant_url: String,
    pub api_key: Option<String>,
    pub collection: String,
    pub min_dense_cosine: f32,
    pub min_lexical_floor_cosine: f32,
    pub min_bm25_solo_score: f32,
    #[serde(default = "default_min_domain_pack_dense_cosine")]
    pub min_domain_pack_dense_cosine: f32,
    #[serde(default = "default_min_domain_pack_lexical_floor_cosine")]
    pub min_domain_pack_lexical_floor_cosine: f32,
    pub rrf_k: f32,
    pub min_rerank_score: Option<f32>,
    pub rerank_candidates: usize,
    pub query_timeout_ms: u64,
    pub ingest_batch_timeout_ms: u64,
}

impl Default for SopMemoryConfig {
    fn default() -> Self {
        Self {
            qdrant_url: "http://127.0.0.1:6334".to_string(),
            api_key: None,
            collection: "sop_chunks_v1".to_string(),
            min_dense_cosine: 0.55,
            min_lexical_floor_cosine: 0.45,
            min_bm25_solo_score: 3.0,
            min_domain_pack_dense_cosine: DEFAULT_MIN_DOMAIN_PACK_DENSE_COSINE,
            min_domain_pack_lexical_floor_cosine: DEFAULT_MIN_DOMAIN_PACK_LEXICAL_FLOOR_COSINE,
            rrf_k: 60.0,
            min_rerank_score: None,
            rerank_candidates: 20,
            query_timeout_ms: 5_000,
            ingest_batch_timeout_ms: 60_000,
        }
    }
}

impl fmt::Debug for SopMemoryConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let redacted_key = self.api_key.as_ref().map(|_| "<REDACTED>");
        f.debug_struct("SopMemoryConfig")
            .field("qdrant_url", &self.qdrant_url)
            .field("api_key", &redacted_key)
            .field("collection", &self.collection)
            .field("min_dense_cosine", &self.min_dense_cosine)
            .field("min_lexical_floor_cosine", &self.min_lexical_floor_cosine)
            .field("min_bm25_solo_score", &self.min_bm25_solo_score)
            .field(
                "min_domain_pack_dense_cosine",
                &self.min_domain_pack_dense_cosine,
            )
            .field(
                "min_domain_pack_lexical_floor_cosine",
                &self.min_domain_pack_lexical_floor_cosine,
            )
            .field("rrf_k", &self.rrf_k)
            .field("min_rerank_score", &self.min_rerank_score)
            .field("rerank_candidates", &self.rerank_candidates)
            .field("query_timeout_ms", &self.query_timeout_ms)
            .field("ingest_batch_timeout_ms", &self.ingest_batch_timeout_ms)
            .finish()
    }
}

impl SopMemoryConfig {
    pub fn validate(&self) -> Result<(), SopMemoryError> {
        let url = self.qdrant_url.trim();
        if url.is_empty()
            || url != self.qdrant_url
            || !(url.starts_with("http://") || url.starts_with("https://"))
        {
            return Err(SopMemoryError::new(
                SopMemoryErrorCode::InvalidArgument,
                "qdrant_url must be a trimmed http:// or https:// URL",
            ));
        }
        if self.collection.is_empty() || self.collection != self.collection.trim() {
            return Err(SopMemoryError::new(
                SopMemoryErrorCode::InvalidArgument,
                "collection must be non-empty and trimmed",
            ));
        }
        if !self.min_dense_cosine.is_finite() || !(-1.0..=1.0).contains(&self.min_dense_cosine) {
            return Err(SopMemoryError::new(
                SopMemoryErrorCode::InvalidArgument,
                "min_dense_cosine must be finite and within [-1.0, 1.0]",
            ));
        }
        if !self.min_lexical_floor_cosine.is_finite()
            || !(-1.0..=1.0).contains(&self.min_lexical_floor_cosine)
        {
            return Err(SopMemoryError::new(
                SopMemoryErrorCode::InvalidArgument,
                "min_lexical_floor_cosine must be finite and within [-1.0, 1.0]",
            ));
        }
        if !self.min_bm25_solo_score.is_finite() || self.min_bm25_solo_score < 0.0 {
            return Err(SopMemoryError::new(
                SopMemoryErrorCode::InvalidArgument,
                "min_bm25_solo_score must be finite and >= 0.0",
            ));
        }
        if !self.min_domain_pack_dense_cosine.is_finite()
            || !(-1.0..=1.0).contains(&self.min_domain_pack_dense_cosine)
        {
            return Err(SopMemoryError::new(
                SopMemoryErrorCode::InvalidArgument,
                "min_domain_pack_dense_cosine must be finite and within [-1.0, 1.0]",
            ));
        }
        if self.min_domain_pack_dense_cosine < self.min_dense_cosine {
            return Err(SopMemoryError::new(
                SopMemoryErrorCode::InvalidArgument,
                "min_domain_pack_dense_cosine must be >= min_dense_cosine",
            ));
        }
        if !self.min_domain_pack_lexical_floor_cosine.is_finite()
            || !(-1.0..=1.0).contains(&self.min_domain_pack_lexical_floor_cosine)
        {
            return Err(SopMemoryError::new(
                SopMemoryErrorCode::InvalidArgument,
                "min_domain_pack_lexical_floor_cosine must be finite and within [-1.0, 1.0]",
            ));
        }
        if self.min_domain_pack_lexical_floor_cosine < self.min_lexical_floor_cosine {
            return Err(SopMemoryError::new(
                SopMemoryErrorCode::InvalidArgument,
                "min_domain_pack_lexical_floor_cosine must be >= min_lexical_floor_cosine",
            ));
        }
        if !self.rrf_k.is_finite() || self.rrf_k <= 0.0 {
            return Err(SopMemoryError::new(
                SopMemoryErrorCode::InvalidArgument,
                "rrf_k must be finite and > 0.0",
            ));
        }
        if let Some(th) = self.min_rerank_score {
            if !th.is_finite() {
                return Err(SopMemoryError::new(
                    SopMemoryErrorCode::InvalidArgument,
                    "min_rerank_score must be finite when specified",
                ));
            }
        }
        if self.query_timeout_ms == 0 {
            return Err(SopMemoryError::new(
                SopMemoryErrorCode::InvalidArgument,
                "query_timeout_ms must be > 0",
            ));
        }
        if self.ingest_batch_timeout_ms == 0 {
            return Err(SopMemoryError::new(
                SopMemoryErrorCode::InvalidArgument,
                "ingest_batch_timeout_ms must be > 0",
            ));
        }
        Ok(())
    }

    pub fn validate_for_reranker(&self, reranker_enabled: bool) -> Result<(), SopMemoryError> {
        self.validate()?;
        if reranker_enabled && self.min_rerank_score.is_none() {
            return Err(SopMemoryError::new(
                SopMemoryErrorCode::InvalidArgument,
                "min_rerank_score must be Some(finite) when reranker is enabled",
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct LocalBgem3Config {
    pub model_path: PathBuf,
    pub tokenizer_dir: PathBuf,
    pub max_length: usize,
}

impl LocalBgem3Config {
    pub fn new(model_path: PathBuf, tokenizer_dir: PathBuf) -> Self {
        Self {
            model_path,
            tokenizer_dir,
            max_length: 1024,
        }
    }

    pub fn validate(&self) -> Result<(), SopMemoryError> {
        if self.max_length == 0 || self.max_length > MAX_MODEL_CONTEXT_LENGTH {
            return Err(SopMemoryError::new(
                SopMemoryErrorCode::InvalidArgument,
                "LocalBgem3Config.max_length must be within 1..=8192",
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct LocalRerankerConfig {
    pub model_path: PathBuf,
    pub tokenizer_dir: PathBuf,
    pub max_length: usize,
}

impl LocalRerankerConfig {
    pub fn new(model_path: PathBuf, tokenizer_dir: PathBuf) -> Self {
        Self {
            model_path,
            tokenizer_dir,
            max_length: 1024,
        }
    }

    pub fn validate(&self) -> Result<(), SopMemoryError> {
        if self.max_length == 0 || self.max_length > MAX_MODEL_CONTEXT_LENGTH {
            return Err(SopMemoryError::new(
                SopMemoryErrorCode::InvalidArgument,
                "LocalRerankerConfig.max_length must be within 1..=8192",
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, JsonSchema)]
pub struct UpsertOptions {
    pub batch_size: usize,
    pub allow_version_rollback: bool,
}

impl Default for UpsertOptions {
    fn default() -> Self {
        Self {
            batch_size: 8,
            allow_version_rollback: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct UpsertReport {
    pub points_upserted: usize,
    pub points_deactivated: u64,
    pub points_pruned: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct SearchRequest {
    pub query: String,
    pub caller_role: String,
    pub segment: Option<SopSegment>,
    pub include_general: bool,
    pub source_type: Option<SourceType>,
    pub top_k: usize,
    pub include_inactive: bool,
}

impl SearchRequest {
    pub fn new(query: impl Into<String>, caller_role: impl Into<String>) -> Self {
        Self {
            query: query.into(),
            caller_role: caller_role.into(),
            segment: None,
            include_general: true,
            source_type: None,
            top_k: 5,
            include_inactive: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MatchStatus {
    Matched,
    NoSopMatch,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ScoreKind {
    Rrf,
    Reranker,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct RetrievedChunk {
    pub chunk_id: String,
    pub chunk_index: usize,
    pub doc_id: String,
    pub source_filename: String,
    pub segment: SopSegment,
    pub source_type: SourceType,
    pub doc_version: NonZeroU32,
    pub is_active: bool,
    pub valid_from: DateTime<Utc>,
    pub valid_until: Option<DateTime<Utc>>,
    pub section_path: Vec<String>,
    pub section_heading: String,
    pub content: String,
    pub content_sha256: String,
    pub has_code_or_cli: bool,
    pub asset_ids: Vec<String>,
    pub asset_captions: Vec<String>,
    pub score: f32,
    pub score_kind: ScoreKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_span: Option<UnicodeScalarSpan>,
}

/// Pure-numeric per-phase timings for one hybrid retrieval call (`P2-13` / SPEC-F5 `D1`).
///
/// Every field is a latency in milliseconds or a count: zero query text, zero chunk text,
/// zero identifiers. `#[serde(default)]` + `Default` keep every existing mock/test response
/// shape backward compatible.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RetrievalTimings {
    /// Duration of `embed_query_checked()` (dense query embedding, cache included).
    pub embed_ms: u64,
    /// `Some(true)` on an embedder cache hit, `Some(false)` on a miss, `None` when unknown.
    pub embed_cache_hit: Option<bool>,
    /// Duration of the single batched `transport.query_batch()` RPC (dense + BM25 + strict).
    pub qdrant_batch_ms: u64,
    /// Number of query legs sent in that one RPC (2 or 3).
    pub qdrant_legs_count: u8,
    /// Raw hit counts returned per leg.
    pub dense_hits: u16,
    pub bm25_hits: u16,
    pub strict_hits: u16,
    /// RRF fusion + admission gate + diversity cap.
    pub rrf_admission_ms: u64,
    /// `reranker.score()` duration (`0` when the reranker is disabled).
    pub rerank_ms: u64,
    /// Bounded adjacent-chunk expansion (`0` when disabled or unused).
    pub adjacent_expand_ms: u64,
    /// Total wall time for the whole `search()` call.
    pub total_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct SearchResponse {
    pub status: MatchStatus,
    pub hits: Vec<RetrievedChunk>,
    #[serde(default)]
    pub timings: RetrievalTimings,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct SimilarDocCandidate {
    pub doc_id: String,
    pub source_filename: String,
    pub segment: SopSegment,
    pub doc_version: NonZeroU32,
    pub valid_from: DateTime<Utc>,
    pub score: f32,
}
