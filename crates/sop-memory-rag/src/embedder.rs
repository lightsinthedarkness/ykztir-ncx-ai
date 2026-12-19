use crate::error::{SopMemoryError, SopMemoryErrorCode};
use crate::models::{LocalBgem3Config, DEFAULT_BGE_M3_DIM};
use fastembed::{
    Bgem3Embedding, InitOptionsUserDefined, Pooling, TextEmbedding, TokenizerFiles,
    UserDefinedEmbeddingModel,
};
use moka::future::Cache;
use sop_core::sha256_text;
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Mutex;

pub const DEFAULT_EMBEDDING_CACHE_CAPACITY: u64 = 1_024;
pub const MAX_EMBEDDING_CACHE_CAPACITY: u64 = 100_000;
pub const DEFAULT_EMBEDDING_CACHE_TTL_SECS: u64 = 900;
pub const MAX_EMBEDDING_CACHE_TTL_SECS: u64 = 86_400;

const MAX_ONNX_OUTPUTS: usize = 64;
const MAX_ONNX_OUTPUT_NAME_BYTES: usize = 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Bgem3OnnxSchema {
    /// Legacy 3-output `gpahal/bge-m3-onnx-int8` (`dense_vecs`, `sparse_vecs`, `colbert_vecs`).
    Joint3Output,
    /// Standard 1-output HuggingFace/PyTorch ONNX (`last_hidden_state`, CLS pooled + L2-normalized).
    DenseCls1Output,
}

enum Bgem3Backend {
    Joint3Output(Bgem3Embedding),
    DenseCls1Output(TextEmbedding),
}

fn read_varint<R: Read>(reader: &mut R, limit: u64, pos: &mut u64) -> Result<u64, SopMemoryError> {
    let mut result = 0u64;
    let mut shift = 0u32;
    let mut buf = [0u8; 1];
    loop {
        if *pos >= limit {
            return Err(SopMemoryError::new(
                SopMemoryErrorCode::ModelLoadFailed,
                "truncated varint in ONNX protobuf",
            ));
        }
        reader.read_exact(&mut buf).map_err(|e| {
            SopMemoryError::new(
                SopMemoryErrorCode::ModelLoadFailed,
                format!("failed to read ONNX protobuf varint: {e}"),
            )
        })?;
        *pos += 1;
        let byte = buf[0];
        if shift >= 64 || (shift == 63 && byte > 1) {
            return Err(SopMemoryError::new(
                SopMemoryErrorCode::ModelLoadFailed,
                "overflowing varint in ONNX protobuf",
            ));
        }
        result |= u64::from(byte & 0x7f) << shift;
        if (byte & 0x80) == 0 {
            return Ok(result);
        }
        shift += 7;
    }
}

fn skip_bytes<R: Read + Seek>(
    reader: &mut R,
    count: u64,
    limit: u64,
    pos: &mut u64,
) -> Result<(), SopMemoryError> {
    let next = pos.checked_add(count).ok_or_else(|| {
        SopMemoryError::new(
            SopMemoryErrorCode::ModelLoadFailed,
            "offset overflow in ONNX protobuf",
        )
    })?;
    if next > limit {
        return Err(SopMemoryError::new(
            SopMemoryErrorCode::ModelLoadFailed,
            "length-delimited field exceeds ONNX protobuf bounds",
        ));
    }
    let delta = i64::try_from(count).map_err(|_| {
        SopMemoryError::new(
            SopMemoryErrorCode::ModelLoadFailed,
            "field length exceeds seek range in ONNX protobuf",
        )
    })?;
    reader.seek(SeekFrom::Current(delta)).map_err(|e| {
        SopMemoryError::new(
            SopMemoryErrorCode::ModelLoadFailed,
            format!("failed to seek past ONNX protobuf field: {e}"),
        )
    })?;
    *pos = next;
    Ok(())
}

fn skip_field<R: Read + Seek>(
    reader: &mut R,
    wire_type: u64,
    limit: u64,
    pos: &mut u64,
) -> Result<(), SopMemoryError> {
    match wire_type {
        0 => {
            let _ = read_varint(reader, limit, pos)?;
            Ok(())
        }
        1 => skip_bytes(reader, 8, limit, pos),
        2 => {
            let len = read_varint(reader, limit, pos)?;
            skip_bytes(reader, len, limit, pos)
        }
        5 => skip_bytes(reader, 4, limit, pos),
        _ => Err(SopMemoryError::new(
            SopMemoryErrorCode::ModelLoadFailed,
            format!("unsupported protobuf wire type {wire_type} in ONNX file"),
        )),
    }
}

fn read_value_info_name<R: Read + Seek>(
    reader: &mut R,
    end: u64,
    pos: &mut u64,
) -> Result<String, SopMemoryError> {
    let mut name = String::new();
    while *pos < end {
        let tag = read_varint(reader, end, pos)?;
        let field = tag >> 3;
        let wire_type = tag & 0x7;
        if field == 0 {
            return Err(SopMemoryError::new(
                SopMemoryErrorCode::ModelLoadFailed,
                "invalid protobuf field number 0 in ONNX ValueInfoProto",
            ));
        }
        if field == 1 && wire_type == 2 {
            let len = read_varint(reader, end, pos)?;
            if len > MAX_ONNX_OUTPUT_NAME_BYTES as u64 {
                return Err(SopMemoryError::new(
                    SopMemoryErrorCode::ModelLoadFailed,
                    format!("ONNX output name exceeds {MAX_ONNX_OUTPUT_NAME_BYTES} bytes"),
                ));
            }
            let next = pos.checked_add(len).ok_or_else(|| {
                SopMemoryError::new(
                    SopMemoryErrorCode::ModelLoadFailed,
                    "offset overflow reading ONNX output name",
                )
            })?;
            if next > end {
                return Err(SopMemoryError::new(
                    SopMemoryErrorCode::ModelLoadFailed,
                    "ONNX output name exceeds ValueInfoProto bounds",
                ));
            }
            let mut bytes = vec![0u8; len as usize];
            reader.read_exact(&mut bytes).map_err(|e| {
                SopMemoryError::new(
                    SopMemoryErrorCode::ModelLoadFailed,
                    format!("failed to read ONNX output name: {e}"),
                )
            })?;
            *pos = next;
            name = String::from_utf8(bytes).map_err(|e| {
                SopMemoryError::new(
                    SopMemoryErrorCode::ModelLoadFailed,
                    format!("invalid UTF-8 in ONNX output name: {e}"),
                )
            })?;
        } else {
            skip_field(reader, wire_type, end, pos)?;
        }
    }
    Ok(name)
}

fn read_graph_outputs<R: Read + Seek>(
    reader: &mut R,
    end: u64,
    pos: &mut u64,
) -> Result<Vec<String>, SopMemoryError> {
    let mut outputs = Vec::new();
    while *pos < end {
        let tag = read_varint(reader, end, pos)?;
        let field = tag >> 3;
        let wire_type = tag & 0x7;
        if field == 0 {
            return Err(SopMemoryError::new(
                SopMemoryErrorCode::ModelLoadFailed,
                "invalid protobuf field number 0 in ONNX GraphProto",
            ));
        }
        if field == 12 && wire_type == 2 {
            if outputs.len() >= MAX_ONNX_OUTPUTS {
                return Err(SopMemoryError::new(
                    SopMemoryErrorCode::ModelLoadFailed,
                    format!("ONNX graph declares more than {MAX_ONNX_OUTPUTS} outputs"),
                ));
            }
            let len = read_varint(reader, end, pos)?;
            let sub_end = pos.checked_add(len).ok_or_else(|| {
                SopMemoryError::new(
                    SopMemoryErrorCode::ModelLoadFailed,
                    "offset overflow reading ONNX output ValueInfoProto",
                )
            })?;
            if sub_end > end {
                return Err(SopMemoryError::new(
                    SopMemoryErrorCode::ModelLoadFailed,
                    "ONNX output ValueInfoProto exceeds GraphProto bounds",
                ));
            }
            outputs.push(read_value_info_name(reader, sub_end, pos)?);
        } else {
            skip_field(reader, wire_type, end, pos)?;
        }
    }
    Ok(outputs)
}

/// Reads `ModelProto.graph.output[*].name` in O(1) memory by seeking past weight initializers.
pub(crate) fn inspect_onnx_output_names<R: Read + Seek>(
    reader: &mut R,
    total_len: u64,
) -> Result<Vec<String>, SopMemoryError> {
    let mut pos = 0u64;
    while pos < total_len {
        let tag = read_varint(reader, total_len, &mut pos)?;
        let field = tag >> 3;
        let wire_type = tag & 0x7;
        if field == 0 {
            return Err(SopMemoryError::new(
                SopMemoryErrorCode::ModelLoadFailed,
                "invalid protobuf field number 0 in ONNX ModelProto",
            ));
        }
        if field == 7 && wire_type == 2 {
            let len = read_varint(reader, total_len, &mut pos)?;
            let sub_end = pos.checked_add(len).ok_or_else(|| {
                SopMemoryError::new(
                    SopMemoryErrorCode::ModelLoadFailed,
                    "offset overflow reading ONNX GraphProto",
                )
            })?;
            if sub_end > total_len {
                return Err(SopMemoryError::new(
                    SopMemoryErrorCode::ModelLoadFailed,
                    "ONNX GraphProto exceeds file length",
                ));
            }
            return read_graph_outputs(reader, sub_end, &mut pos);
        } else {
            skip_field(reader, wire_type, total_len, &mut pos)?;
        }
    }
    Err(SopMemoryError::new(
        SopMemoryErrorCode::ModelLoadFailed,
        "ONNX file missing ModelProto.graph",
    ))
}

pub(crate) fn inspect_onnx_file_outputs(path: &Path) -> Result<Vec<String>, SopMemoryError> {
    let file = std::fs::File::open(path).map_err(|e| {
        SopMemoryError::new(
            SopMemoryErrorCode::ModelLoadFailed,
            format!("failed to open BGE-M3 ONNX file for inspection: {e}"),
        )
    })?;
    let total_len = file
        .metadata()
        .map_err(|e| {
            SopMemoryError::new(
                SopMemoryErrorCode::ModelLoadFailed,
                format!("failed to stat BGE-M3 ONNX file: {e}"),
            )
        })?
        .len();
    let mut reader = BufReader::new(file);
    inspect_onnx_output_names(&mut reader, total_len)
}

pub(crate) fn classify_onnx_outputs(outputs: &[String]) -> Result<Bgem3OnnxSchema, SopMemoryError> {
    if outputs.is_empty() {
        return Err(SopMemoryError::new(
            SopMemoryErrorCode::ModelLoadFailed,
            "BGE-M3 ONNX graph declares 0 outputs",
        ));
    }
    if outputs.iter().any(|name| name.trim().is_empty()) {
        return Err(SopMemoryError::new(
            SopMemoryErrorCode::ModelLoadFailed,
            "BGE-M3 ONNX graph declares an empty output name",
        ));
    }
    let has_standard_dense_output = outputs.iter().any(|name| {
        matches!(
            name.as_str(),
            "last_hidden_state" | "sentence_embedding" | "text_embeds"
        )
    });
    if outputs.len() >= 3 && !has_standard_dense_output {
        return Ok(Bgem3OnnxSchema::Joint3Output);
    }
    if outputs.len() == 1 || has_standard_dense_output {
        return Ok(Bgem3OnnxSchema::DenseCls1Output);
    }
    Err(SopMemoryError::new(
        SopMemoryErrorCode::ModelLoadFailed,
        format!(
            "unsupported BGE-M3 ONNX outputs {:?}: expected 1 output, a named dense output (last_hidden_state/sentence_embedding/text_embeds), or >=3 joint outputs (dense, sparse, colbert)",
            outputs
        ),
    ))
}

pub(crate) fn validate_embeddings(
    vectors: Vec<Vec<f32>>,
    expected_count: usize,
) -> Result<Vec<Vec<f32>>, SopMemoryError> {
    if vectors.len() != expected_count {
        return Err(SopMemoryError::new(
            SopMemoryErrorCode::EmbeddingFailed,
            format!(
                "local BGE-M3 returned {} vectors for {} input texts",
                vectors.len(),
                expected_count
            ),
        ));
    }
    for (idx, vec) in vectors.iter().enumerate() {
        if vec.len() != DEFAULT_BGE_M3_DIM {
            return Err(SopMemoryError::new(
                SopMemoryErrorCode::EmbeddingFailed,
                format!(
                    "local BGE-M3 vector[{idx}] has dimension {}, expected {DEFAULT_BGE_M3_DIM}",
                    vec.len()
                ),
            ));
        }
        if !vec.iter().all(|v| v.is_finite()) {
            return Err(SopMemoryError::new(
                SopMemoryErrorCode::EmbeddingFailed,
                format!("local BGE-M3 vector[{idx}] contains non-finite values"),
            ));
        }
    }
    Ok(vectors)
}

#[async_trait::async_trait]
pub trait DenseEmbedder: Send + Sync {
    fn dimension(&self) -> usize;
    fn max_length(&self) -> usize;
    async fn embed(&self, texts: &[String]) -> Result<Vec<Vec<f32>>, SopMemoryError>;

    /// Thread-safe per-call cache status (`P2-13` / SPEC-F5 `D1`): `Some(true)` on an embedder
    /// cache hit, `Some(false)` on a miss, `None` when this embedder has no cache.
    ///
    /// The default delegates to [embed](Self::embed) and reports `None`, so every existing
    /// embedder and test double keeps working unchanged.
    async fn embed_with_cache_info(
        &self,
        texts: &[String],
    ) -> Result<(Vec<Vec<f32>>, Option<bool>), SopMemoryError> {
        Ok((self.embed(texts).await?, None))
    }
}

#[async_trait::async_trait]
impl<E: DenseEmbedder + ?Sized> DenseEmbedder for Arc<E> {
    fn dimension(&self) -> usize {
        (**self).dimension()
    }

    fn max_length(&self) -> usize {
        (**self).max_length()
    }

    async fn embed(&self, texts: &[String]) -> Result<Vec<Vec<f32>>, SopMemoryError> {
        (**self).embed(texts).await
    }

    async fn embed_with_cache_info(
        &self,
        texts: &[String],
    ) -> Result<(Vec<Vec<f32>>, Option<bool>), SopMemoryError> {
        (**self).embed_with_cache_info(texts).await
    }
}

pub(crate) fn load_tokenizer_files(dir: &Path) -> Result<TokenizerFiles, SopMemoryError> {
    let read_file = |name: &str| -> Result<Vec<u8>, SopMemoryError> {
        let p = dir.join(name);
        std::fs::read(&p).map_err(|e| {
            SopMemoryError::new(
                SopMemoryErrorCode::ModelLoadFailed,
                format!("failed to read tokenizer file '{name}': {e}"),
            )
        })
    };
    Ok(TokenizerFiles {
        tokenizer_file: read_file("tokenizer.json")?,
        config_file: read_file("config.json")?,
        special_tokens_map_file: read_file("special_tokens_map.json")?,
        tokenizer_config_file: read_file("tokenizer_config.json")?,
    })
}

/// 100% offline local-disk `bge-m3` INT8 ONNX embedder (dim 1024).
/// Auto-detects the ONNX graph output schema in O(1) memory before initializing ORT:
/// - Standard 1-output HuggingFace/PyTorch ONNX (`last_hidden_state [B, L, 1024]`) via
///   `fastembed::TextEmbedding` (`Pooling::Cls` + L2 normalization), OR
/// - Legacy 3-output `gpahal/bge-m3-onnx-int8` (`dense_vecs`, `sparse_vecs`, `colbert_vecs`) via
///   `fastembed::Bgem3Embedding`.
///
/// Acquires `tokio::sync::Mutex::lock_owned()` BEFORE `spawn_blocking` so waiting callers never
/// block the Tokio blocking thread pool and never poison a `std::sync::Mutex`.
pub struct LocalBgem3Embedder {
    inner: Arc<Mutex<Bgem3Backend>>,
    schema: Bgem3OnnxSchema,
    max_length: usize,
}

impl LocalBgem3Embedder {
    pub fn try_new(config: LocalBgem3Config) -> Result<Self, SopMemoryError> {
        config.validate()?;
        if !config.model_path.is_file() {
            return Err(SopMemoryError::new(
                SopMemoryErrorCode::ModelLoadFailed,
                "BGE-M3 ONNX model_path does not exist or is not a file",
            ));
        }
        let output_names = inspect_onnx_file_outputs(&config.model_path)?;
        let schema = classify_onnx_outputs(&output_names)?;
        let tok = load_tokenizer_files(&config.tokenizer_dir)?;
        let opts = InitOptionsUserDefined::new().with_max_length(config.max_length);

        let backend = match schema {
            Bgem3OnnxSchema::Joint3Output => {
                let model = Bgem3Embedding::try_new_from_path(&config.model_path, tok, opts)
                    .map_err(|e| {
                        SopMemoryError::new(
                            SopMemoryErrorCode::ModelLoadFailed,
                            format!("failed to initialize 3-output local BGE-M3 ONNX model: {e}"),
                        )
                    })?;
                Bgem3Backend::Joint3Output(model)
            }
            Bgem3OnnxSchema::DenseCls1Output => {
                let onnx_bytes = std::fs::read(&config.model_path).map_err(|e| {
                    SopMemoryError::new(
                        SopMemoryErrorCode::ModelLoadFailed,
                        format!("failed to read 1-output BGE-M3 ONNX model bytes: {e}"),
                    )
                })?;
                let user_model =
                    UserDefinedEmbeddingModel::new(onnx_bytes, tok).with_pooling(Pooling::Cls);
                let model =
                    TextEmbedding::try_new_from_user_defined(user_model, opts).map_err(|e| {
                        SopMemoryError::new(
                            SopMemoryErrorCode::ModelLoadFailed,
                            format!("failed to initialize 1-output local BGE-M3 ONNX model: {e}"),
                        )
                    })?;
                Bgem3Backend::DenseCls1Output(model)
            }
        };

        tracing::info!(
            schema = ?schema,
            outputs = ?output_names,
            max_length = config.max_length,
            "initialized local BGE-M3 ONNX embedder"
        );

        Ok(Self {
            inner: Arc::new(Mutex::new(backend)),
            schema,
            max_length: config.max_length,
        })
    }

    pub fn schema(&self) -> Bgem3OnnxSchema {
        self.schema
    }
}

#[async_trait::async_trait]
impl DenseEmbedder for LocalBgem3Embedder {
    fn dimension(&self) -> usize {
        DEFAULT_BGE_M3_DIM
    }

    fn max_length(&self) -> usize {
        self.max_length
    }

    async fn embed(&self, texts: &[String]) -> Result<Vec<Vec<f32>>, SopMemoryError> {
        if texts.is_empty() {
            return Ok(vec![]);
        }
        let owned_texts = texts.to_vec();
        let expected_count = owned_texts.len();
        let mut guard = Arc::clone(&self.inner).lock_owned().await;
        tokio::task::spawn_blocking(move || {
            let batch_size = owned_texts.len();
            let dense = match &mut *guard {
                Bgem3Backend::Joint3Output(model) => {
                    let out = model.embed(&owned_texts, Some(batch_size)).map_err(|e| {
                        SopMemoryError::new(
                            SopMemoryErrorCode::EmbeddingFailed,
                            format!("local BGE-M3 (3-output) embedding failed: {e}"),
                        )
                    })?;
                    out.dense
                }
                Bgem3Backend::DenseCls1Output(model) => {
                    model.embed(&owned_texts, Some(batch_size)).map_err(|e| {
                        SopMemoryError::new(
                            SopMemoryErrorCode::EmbeddingFailed,
                            format!("local BGE-M3 (1-output CLS) embedding failed: {e}"),
                        )
                    })?
                }
            };
            validate_embeddings(dense, expected_count)
        })
        .await
        .map_err(|e| {
            SopMemoryError::new(
                SopMemoryErrorCode::EmbeddingFailed,
                format!("embedding blocking task failed: {e}"),
            )
        })?
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EmbeddingCacheConfig {
    pub max_capacity: u64,
    pub ttl_secs: u64,
}

impl Default for EmbeddingCacheConfig {
    fn default() -> Self {
        Self {
            max_capacity: DEFAULT_EMBEDDING_CACHE_CAPACITY,
            ttl_secs: DEFAULT_EMBEDDING_CACHE_TTL_SECS,
        }
    }
}

impl EmbeddingCacheConfig {
    pub fn validate(&self) -> Result<(), SopMemoryError> {
        if !(1..=MAX_EMBEDDING_CACHE_CAPACITY).contains(&self.max_capacity) {
            return Err(SopMemoryError::new(
                SopMemoryErrorCode::InvalidArgument,
                format!("embedding cache max_capacity must be 1..={MAX_EMBEDDING_CACHE_CAPACITY}"),
            ));
        }
        if !(1..=MAX_EMBEDDING_CACHE_TTL_SECS).contains(&self.ttl_secs) {
            return Err(SopMemoryError::new(
                SopMemoryErrorCode::InvalidArgument,
                format!("embedding cache ttl_secs must be 1..={MAX_EMBEDDING_CACHE_TTL_SECS}"),
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EmbeddingCacheStats {
    pub hits: u64,
    pub misses: u64,
    pub entry_count: u64,
}

/// Bounded async `moka` cache for hot single-query embeddings (`F11` / SPEC-u3 §4.2).
/// Keys are `sop_core::sha256_text` digests (zero raw query text retained in keys);
/// multi-text ingestion batches (`texts.len() != 1`) bypass the cache directly.
pub struct CachedDenseEmbedder<E: DenseEmbedder> {
    inner: E,
    cache: Cache<String, Arc<Vec<f32>>>,
    hits: AtomicU64,
    misses: AtomicU64,
}

impl<E: DenseEmbedder> CachedDenseEmbedder<E> {
    pub fn new(inner: E, config: EmbeddingCacheConfig) -> Result<Self, SopMemoryError> {
        config.validate()?;
        if inner.dimension() == 0 || inner.max_length() == 0 {
            return Err(SopMemoryError::new(
                SopMemoryErrorCode::InvalidArgument,
                "inner embedder dimension and max_length must be > 0",
            ));
        }
        let cache = Cache::builder()
            .max_capacity(config.max_capacity)
            .time_to_live(Duration::from_secs(config.ttl_secs))
            .build();
        Ok(Self {
            inner,
            cache,
            hits: AtomicU64::new(0),
            misses: AtomicU64::new(0),
        })
    }

    pub fn stats(&self) -> EmbeddingCacheStats {
        EmbeddingCacheStats {
            hits: self.hits.load(Ordering::Relaxed),
            misses: self.misses.load(Ordering::Relaxed),
            entry_count: self.cache.entry_count(),
        }
    }

    /// Flushes pending `moka` maintenance tasks before reading `entry_count` for deterministic stats.
    pub async fn sync_stats(&self) -> EmbeddingCacheStats {
        self.cache.run_pending_tasks().await;
        self.stats()
    }
}

#[async_trait::async_trait]
impl<E: DenseEmbedder> DenseEmbedder for CachedDenseEmbedder<E> {
    fn dimension(&self) -> usize {
        self.inner.dimension()
    }

    fn max_length(&self) -> usize {
        self.inner.max_length()
    }

    async fn embed(&self, texts: &[String]) -> Result<Vec<Vec<f32>>, SopMemoryError> {
        Ok(self.embed_with_cache_info(texts).await?.0)
    }

    /// Single-query calls report the exact per-call cache status; multi-text ingestion
    /// batches bypass the cache and report `None`.
    async fn embed_with_cache_info(
        &self,
        texts: &[String],
    ) -> Result<(Vec<Vec<f32>>, Option<bool>), SopMemoryError> {
        if texts.len() != 1 {
            return Ok((self.inner.embed(texts).await?, None));
        }
        let dim = self.inner.dimension();
        let max_len = self.inner.max_length();
        let normalized_query = texts[0].split_whitespace().collect::<Vec<_>>().join(" ");
        let key = sha256_text(&format!("{dim}|{max_len}|{normalized_query}"));
        let mut computed = false;
        let normalized_batch = vec![normalized_query];
        let vec = self
            .cache
            .try_get_with(key, async {
                computed = true;
                self.misses.fetch_add(1, Ordering::Relaxed);
                let mut out = self.inner.embed(&normalized_batch).await?;
                if out.len() != 1 || out[0].len() != dim || !out[0].iter().all(|v| v.is_finite()) {
                    return Err(SopMemoryError::new(
                        SopMemoryErrorCode::EmbeddingFailed,
                        "inner embedder returned malformed vector for single query",
                    ));
                }
                Ok(Arc::new(out.remove(0)))
            })
            .await
            .map_err(|arc_err| SopMemoryError::new(arc_err.code, arc_err.message.clone()))?;
        if !computed {
            self.hits.fetch_add(1, Ordering::Relaxed);
        }
        Ok((vec![(*vec).clone()], Some(!computed)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::sync::atomic::AtomicUsize;

    struct CountingEmbedder {
        dim: usize,
        max_len: usize,
        calls: AtomicUsize,
        fail_next: std::sync::atomic::AtomicBool,
    }

    #[async_trait::async_trait]
    impl DenseEmbedder for CountingEmbedder {
        fn dimension(&self) -> usize {
            self.dim
        }
        fn max_length(&self) -> usize {
            self.max_len
        }
        async fn embed(&self, texts: &[String]) -> Result<Vec<Vec<f32>>, SopMemoryError> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            if self.fail_next.swap(false, Ordering::SeqCst) {
                return Err(SopMemoryError::new(
                    SopMemoryErrorCode::EmbeddingFailed,
                    "transient error",
                ));
            }
            Ok(texts.iter().map(|_| vec![0.25; self.dim]).collect())
        }
    }

    #[tokio::test]
    async fn cached_dense_embedder_caches_single_queries_bypasses_batches_and_skips_errors() {
        assert!(CachedDenseEmbedder::new(
            CountingEmbedder {
                dim: 4,
                max_len: 128,
                calls: AtomicUsize::new(0),
                fail_next: std::sync::atomic::AtomicBool::new(false),
            },
            EmbeddingCacheConfig {
                max_capacity: 0,
                ttl_secs: 60,
            }
        )
        .is_err());

        let cached = CachedDenseEmbedder::new(
            CountingEmbedder {
                dim: 4,
                max_len: 128,
                calls: AtomicUsize::new(0),
                fail_next: std::sync::atomic::AtomicBool::new(true),
            },
            EmbeddingCacheConfig::default(),
        )
        .expect("cached");

        // Error is never cached
        let q = vec!["error https keystore".to_string()];
        assert!(cached.embed(&q).await.is_err());
        assert_eq!(cached.sync_stats().await.entry_count, 0);

        // Miss then hit for identical single query
        let v1 = cached.embed(&q).await.expect("first ok");
        let v2 = cached.embed(&q).await.expect("cached hit");
        assert_eq!(v1, v2);
        let st = cached.sync_stats().await;
        assert_eq!(st.hits, 1);
        assert_eq!(st.misses, 2); // 1 failed miss + 1 successful miss
        assert_eq!(st.entry_count, 1);

        // Multi-text batch bypasses query cache
        let batch = vec!["chunk a".to_string(), "chunk b".to_string()];
        let bv = cached.embed(&batch).await.expect("batch");
        assert_eq!(bv.len(), 2);
        assert_eq!(cached.sync_stats().await.entry_count, 1);
    }

    #[test]
    fn local_bgem3_rejects_invalid_max_length_and_missing_files() {
        let mut bad_len =
            LocalBgem3Config::new(PathBuf::from("missing.onnx"), PathBuf::from("tok"));
        bad_len.max_length = 0;
        assert_eq!(
            LocalBgem3Embedder::try_new(bad_len)
                .err()
                .expect("bad len")
                .code,
            SopMemoryErrorCode::InvalidArgument
        );

        let missing = LocalBgem3Config::new(
            PathBuf::from("/nonexistent/model_quantized.onnx"),
            PathBuf::from("/nonexistent"),
        );
        assert_eq!(
            LocalBgem3Embedder::try_new(missing)
                .err()
                .expect("missing file")
                .code,
            SopMemoryErrorCode::ModelLoadFailed
        );

        assert_eq!(
            load_tokenizer_files(Path::new("/nonexistent_tok_dir"))
                .expect_err("missing tok")
                .code,
            SopMemoryErrorCode::ModelLoadFailed
        );
    }

    fn encode_varint(mut v: u64, out: &mut Vec<u8>) {
        loop {
            let mut b = (v & 0x7f) as u8;
            v >>= 7;
            if v != 0 {
                b |= 0x80;
            }
            out.push(b);
            if v == 0 {
                break;
            }
        }
    }

    fn encode_len_delimited(field_num: u64, payload: &[u8], out: &mut Vec<u8>) {
        encode_varint((field_num << 3) | 2, out);
        encode_varint(payload.len() as u64, out);
        out.extend_from_slice(payload);
    }

    fn synthetic_onnx_model(output_names: &[&str], dummy_weight_bytes: usize) -> Vec<u8> {
        let mut graph = Vec::new();
        // Field 2: graph.name = "main"
        encode_len_delimited(2, b"main", &mut graph);
        // Field 5: graph.initializer (large dummy weight tensor to exercise seek-skip)
        if dummy_weight_bytes > 0 {
            let weights = vec![0xABu8; dummy_weight_bytes];
            encode_len_delimited(5, &weights, &mut graph);
        }
        // Field 12: graph.output[*] (ValueInfoProto with field 1 = name)
        for name in output_names {
            let mut value_info = Vec::new();
            encode_len_delimited(1, name.as_bytes(), &mut value_info);
            // Include a dummy field 2 (type) to verify trailing fields inside ValueInfoProto are skipped
            encode_len_delimited(2, &[0x08, 0x01], &mut value_info);
            encode_len_delimited(12, &value_info, &mut graph);
        }

        let mut model = Vec::new();
        // Field 1: ir_version = 9 (varint, wire_type = 0)
        encode_varint(1 << 3, &mut model);
        encode_varint(9, &mut model);
        // Field 7: graph
        encode_len_delimited(7, &graph, &mut model);
        model
    }

    #[test]
    fn onnx_output_inspector_detects_1_output_and_3_output_schemas() {
        let model_1 = synthetic_onnx_model(&["last_hidden_state"], 4096);
        let mut cur_1 = std::io::Cursor::new(&model_1);
        let outs_1 = inspect_onnx_output_names(&mut cur_1, model_1.len() as u64).expect("1-out");
        assert_eq!(outs_1, vec!["last_hidden_state"]);
        assert_eq!(
            classify_onnx_outputs(&outs_1).expect("classify 1-out"),
            Bgem3OnnxSchema::DenseCls1Output
        );

        let model_2_hf = synthetic_onnx_model(&["last_hidden_state", "2762"], 4096);
        let mut cur_2_hf = std::io::Cursor::new(&model_2_hf);
        let outs_2_hf =
            inspect_onnx_output_names(&mut cur_2_hf, model_2_hf.len() as u64).expect("2-out hf");
        assert_eq!(outs_2_hf, vec!["last_hidden_state", "2762"]);
        assert_eq!(
            classify_onnx_outputs(&outs_2_hf).expect("classify 2-out hf"),
            Bgem3OnnxSchema::DenseCls1Output
        );

        let model_3 = synthetic_onnx_model(&["dense_vecs", "sparse_vecs", "colbert_vecs"], 8192);
        let mut cur_3 = std::io::Cursor::new(&model_3);
        let outs_3 = inspect_onnx_output_names(&mut cur_3, model_3.len() as u64).expect("3-out");
        assert_eq!(outs_3, vec!["dense_vecs", "sparse_vecs", "colbert_vecs"]);
        assert_eq!(
            classify_onnx_outputs(&outs_3).expect("classify 3-out"),
            Bgem3OnnxSchema::Joint3Output
        );
    }

    #[test]
    fn onnx_output_inspector_rejects_unsupported_counts_and_corrupt_protobuf() {
        let model_0 = synthetic_onnx_model(&[], 0);
        let mut cur_0 = std::io::Cursor::new(&model_0);
        let outs_0 = inspect_onnx_output_names(&mut cur_0, model_0.len() as u64).expect("0-out");
        assert_eq!(
            classify_onnx_outputs(&outs_0).expect_err("0-out err").code,
            SopMemoryErrorCode::ModelLoadFailed
        );

        let model_2 = synthetic_onnx_model(&["dense_vecs", "sparse_vecs"], 0);
        let mut cur_2 = std::io::Cursor::new(&model_2);
        let outs_2 = inspect_onnx_output_names(&mut cur_2, model_2.len() as u64).expect("2-out");
        assert_eq!(
            classify_onnx_outputs(&outs_2).expect_err("2-out err").code,
            SopMemoryErrorCode::ModelLoadFailed
        );

        // Missing ModelProto.graph
        let mut no_graph = Vec::new();
        encode_varint(1 << 3, &mut no_graph);
        encode_varint(9, &mut no_graph);
        let mut cur_ng = std::io::Cursor::new(&no_graph);
        assert_eq!(
            inspect_onnx_output_names(&mut cur_ng, no_graph.len() as u64)
                .expect_err("no graph")
                .code,
            SopMemoryErrorCode::ModelLoadFailed
        );

        // Truncated length-delimited field
        let truncated = vec![(7 << 3) | 2, 0x50, 0x01, 0x02];
        let mut cur_tr = std::io::Cursor::new(&truncated);
        assert_eq!(
            inspect_onnx_output_names(&mut cur_tr, truncated.len() as u64)
                .expect_err("truncated")
                .code,
            SopMemoryErrorCode::ModelLoadFailed
        );

        // Invalid protobuf field number 0 (tag = 0x00)
        let field_zero = vec![0x00, 0x01];
        let mut cur_zero = std::io::Cursor::new(&field_zero);
        assert_eq!(
            inspect_onnx_output_names(&mut cur_zero, field_zero.len() as u64)
                .expect_err("field 0 rejected")
                .code,
            SopMemoryErrorCode::ModelLoadFailed
        );

        // Empty output name rejected by classify_onnx_outputs
        assert_eq!(
            classify_onnx_outputs(&["".to_string()])
                .expect_err("empty output name")
                .code,
            SopMemoryErrorCode::ModelLoadFailed
        );
        assert_eq!(
            classify_onnx_outputs(&[
                "dense_vecs".to_string(),
                "   ".to_string(),
                "colbert_vecs".to_string()
            ])
            .expect_err("blank output name")
            .code,
            SopMemoryErrorCode::ModelLoadFailed
        );
    }

    #[test]
    fn validate_embeddings_enforces_count_1024_dim_and_finiteness() {
        let valid = vec![vec![0.1f32; DEFAULT_BGE_M3_DIM]; 2];
        let out = validate_embeddings(valid, 2).expect("valid 2x1024");
        assert_eq!(out.len(), 2);
        assert_eq!(out[0].len(), DEFAULT_BGE_M3_DIM);

        // Count mismatch
        assert_eq!(
            validate_embeddings(vec![vec![0.1f32; DEFAULT_BGE_M3_DIM]], 2)
                .expect_err("count mismatch")
                .code,
            SopMemoryErrorCode::EmbeddingFailed
        );

        // Dimension mismatch (e.g. 768 instead of 1024)
        assert_eq!(
            validate_embeddings(vec![vec![0.1f32; 768]], 1)
                .expect_err("dim mismatch")
                .code,
            SopMemoryErrorCode::EmbeddingFailed
        );

        // Non-finite value (NaN / Inf)
        let mut with_nan = vec![0.1f32; DEFAULT_BGE_M3_DIM];
        with_nan[42] = f32::NAN;
        assert_eq!(
            validate_embeddings(vec![with_nan], 1)
                .expect_err("nan rejected")
                .code,
            SopMemoryErrorCode::EmbeddingFailed
        );
    }
}
