use crate::error::{SopMemoryError, SopMemoryErrorCode};
use crate::models::{LocalBgem3Config, DEFAULT_BGE_M3_DIM};
use fastembed::{Bgem3Embedding, InitOptionsUserDefined, TokenizerFiles};
use std::path::Path;
use std::sync::Arc;
use tokio::sync::Mutex;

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

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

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
