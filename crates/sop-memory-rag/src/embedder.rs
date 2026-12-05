use crate::error::{SopMemoryError, SopMemoryErrorCode};
use crate::models::{LocalBgem3Config, DEFAULT_BGE_M3_DIM};
use fastembed::{Bgem3Embedding, InitOptionsUserDefined, TokenizerFiles};
use moka::future::Cache;
use sop_core::sha256_text;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Mutex;

pub const DEFAULT_EMBEDDING_CACHE_CAPACITY: u64 = 1_024;
pub const MAX_EMBEDDING_CACHE_CAPACITY: u64 = 100_000;
pub const DEFAULT_EMBEDDING_CACHE_TTL_SECS: u64 = 900;
pub const MAX_EMBEDDING_CACHE_TTL_SECS: u64 = 86_400;

#[async_trait::async_trait]
pub trait DenseEmbedder: Send + Sync {
    fn dimension(&self) -> usize;
    fn max_length(&self) -> usize;
    async fn embed(&self, texts: &[String]) -> Result<Vec<Vec<f32>>, SopMemoryError>;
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

/// 100% offline local-disk `bge-m3` INT8 ONNX embedder (`gpahal/bge-m3-onnx-int8`, dim 1024).
/// Acquires `tokio::sync::Mutex::lock_owned()` BEFORE `spawn_blocking` so waiting callers never
/// block the Tokio blocking thread pool and never poison a `std::sync::Mutex`.
pub struct LocalBgem3Embedder {
    inner: Arc<Mutex<Bgem3Embedding>>,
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
        let tok = load_tokenizer_files(&config.tokenizer_dir)?;
        let opts = InitOptionsUserDefined::new().with_max_length(config.max_length);
        let model =
            Bgem3Embedding::try_new_from_path(&config.model_path, tok, opts).map_err(|e| {
                SopMemoryError::new(
                    SopMemoryErrorCode::ModelLoadFailed,
                    format!("failed to initialize local BGE-M3 ONNX model: {e}"),
                )
            })?;
        Ok(Self {
            inner: Arc::new(Mutex::new(model)),
            max_length: config.max_length,
        })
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
        let mut guard = Arc::clone(&self.inner).lock_owned().await;
        tokio::task::spawn_blocking(move || {
            let batch_size = owned_texts.len();
            let out = guard.embed(&owned_texts, Some(batch_size)).map_err(|e| {
                SopMemoryError::new(
                    SopMemoryErrorCode::EmbeddingFailed,
                    format!("local BGE-M3 embedding failed: {e}"),
                )
            })?;
            Ok(out.dense)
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
        if texts.len() != 1 {
            return self.inner.embed(texts).await;
        }
        let dim = self.inner.dimension();
        let max_len = self.inner.max_length();
        let key = sha256_text(&format!("{dim}|{max_len}|{}", texts[0]));
        if let Some(hit) = self.cache.get(&key).await {
            self.hits.fetch_add(1, Ordering::Relaxed);
            return Ok(vec![(*hit).clone()]);
        }
        self.misses.fetch_add(1, Ordering::Relaxed);
        let mut out = self.inner.embed(texts).await?;
        if out.len() != 1 || out[0].len() != dim || !out[0].iter().all(|v| v.is_finite()) {
            return Err(SopMemoryError::new(
                SopMemoryErrorCode::EmbeddingFailed,
                "inner embedder returned malformed vector for single query",
            ));
        }
        let vec = out.remove(0);
        self.cache.insert(key, Arc::new(vec.clone())).await;
        Ok(vec![vec])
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
}
