use crate::embedder::load_tokenizer_files;
use crate::error::{SopMemoryError, SopMemoryErrorCode};
use crate::models::LocalRerankerConfig;
use fastembed::{OnnxSource, RerankInitOptionsUserDefined, TextRerank, UserDefinedRerankingModel};
use std::sync::Arc;
use tokio::sync::Mutex;

/// Calibrates raw cross-encoder logits into `[0.0, 1.0]` probability space.
/// Non-finite inputs fail closed to `0.0`.
pub fn sigmoid_logit(logit: f32) -> f32 {
    if !logit.is_finite() {
        return 0.0;
    }
    1.0 / (1.0 + (-logit).exp())
}

#[async_trait::async_trait]
pub trait Reranker: Send + Sync {
    /// `false` for `NoopReranker`; `true` for active cross-encoder rerankers (`LocalOnnxReranker`).
    fn is_enabled(&self) -> bool;

    /// Returns scores aligned 1:1 with `documents` (higher = more relevant; all must be finite).
    /// For `LocalOnnxReranker` (`fastembed::TextRerank`), scores are raw cross-encoder logits.
    async fn score(&self, query: &str, documents: &[String]) -> Result<Vec<f32>, SopMemoryError>;
}

/// Default CPU/dev reranker that leaves hybrid RRF ordering untouched.
#[derive(Debug, Default, Clone, Copy)]
pub struct NoopReranker;

#[async_trait::async_trait]
impl Reranker for NoopReranker {
    fn is_enabled(&self) -> bool {
        false
    }

    async fn score(&self, _query: &str, documents: &[String]) -> Result<Vec<f32>, SopMemoryError> {
        Ok(vec![0.0; documents.len()])
    }
}

/// Scatter sorted `(index, score)` pairs returned by `fastembed::TextRerank` back into
/// original document order (`0..doc_count`).
pub(crate) fn align_rerank_scores(
    doc_count: usize,
    pairs: impl IntoIterator<Item = (usize, f32)>,
) -> Result<Vec<f32>, SopMemoryError> {
    let mut aligned: Vec<Option<f32>> = vec![None; doc_count];
    for (idx, score) in pairs {
        if idx >= doc_count || !score.is_finite() {
            return Err(SopMemoryError::new(
                SopMemoryErrorCode::RerankFailed,
                "reranker returned out-of-bounds index or non-finite score",
            ));
        }
        if aligned[idx].is_some() {
            return Err(SopMemoryError::new(
                SopMemoryErrorCode::RerankFailed,
                "reranker returned duplicate document index",
            ));
        }
        aligned[idx] = Some(score);
    }
    aligned
        .into_iter()
        .map(|slot| {
            slot.ok_or_else(|| {
                SopMemoryError::new(
                    SopMemoryErrorCode::RerankFailed,
                    "reranker omitted score for one or more documents",
                )
            })
        })
        .collect()
}

/// Optional offline local-disk cross-encoder reranker (`rozgo/bge-reranker-v2-m3`) for GPU / high-core servers.
pub struct LocalOnnxReranker {
    inner: Arc<Mutex<TextRerank>>,
}

impl LocalOnnxReranker {
    pub fn try_new(config: LocalRerankerConfig) -> Result<Self, SopMemoryError> {
        config.validate()?;
        if !config.model_path.is_file() {
            return Err(SopMemoryError::new(
                SopMemoryErrorCode::ModelLoadFailed,
                "reranker ONNX model_path does not exist or is not a file",
            ));
        }
        let tok = load_tokenizer_files(&config.tokenizer_dir)?;
        let model = UserDefinedRerankingModel::new(OnnxSource::File(config.model_path), tok);
        let opts = RerankInitOptionsUserDefined::new().with_max_length(config.max_length);
        let rr = TextRerank::try_new_from_user_defined(model, opts).map_err(|e| {
            SopMemoryError::new(
                SopMemoryErrorCode::ModelLoadFailed,
                format!("failed to initialize local ONNX reranker: {e}"),
            )
        })?;
        Ok(Self {
            inner: Arc::new(Mutex::new(rr)),
        })
    }
}

/// Calibrates raw cross-encoder reranker logits into `[0.0, 1.0]` via logistic sigmoid (M3).
pub fn calibrate_rerank_score(raw_logit: f32) -> f32 {
    if !raw_logit.is_finite() {
        return 0.0;
    }
    (1.0 / (1.0 + (-raw_logit).exp())).clamp(0.0, 1.0)
}

#[async_trait::async_trait]
impl Reranker for LocalOnnxReranker {
    fn is_enabled(&self) -> bool {
        true
    }

    async fn score(&self, query: &str, documents: &[String]) -> Result<Vec<f32>, SopMemoryError> {
        if documents.is_empty() {
            return Ok(vec![]);
        }
        let q = query.to_string();
        let docs = documents.to_vec();
        let doc_count = docs.len();
        let mut guard = Arc::clone(&self.inner).lock_owned().await;
        tokio::task::spawn_blocking(move || {
            let results = guard
                .rerank(q, &docs, false, Some(doc_count.min(8)))
                .map_err(|e| {
                    SopMemoryError::new(
                        SopMemoryErrorCode::RerankFailed,
                        format!("local ONNX rerank failed: {e}"),
                    )
                })?;
            align_rerank_scores(
                doc_count,
                results
                    .into_iter()
                    .map(|r| (r.index, calibrate_rerank_score(r.score))),
            )
        })
        .await
        .map_err(|e| {
            SopMemoryError::new(
                SopMemoryErrorCode::RerankFailed,
                format!("reranker blocking task failed: {e}"),
            )
        })?
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[tokio::test]
    async fn noop_reranker_is_disabled_and_returns_aligned_zeros() {
        let rr = NoopReranker;
        assert!(!rr.is_enabled());
        let scores = rr
            .score("ora-01017", &["a".to_string(), "b".to_string()])
            .await
            .expect("noop score");
        assert_eq!(scores, vec![0.0, 0.0]);
    }

    #[test]
    fn align_rerank_scores_restores_original_order_and_rejects_bad_outputs() {
        let aligned = align_rerank_scores(3, [(2, 1.5), (0, -0.4), (1, 0.8)]).expect("aligned");
        assert_eq!(aligned, vec![-0.4, 0.8, 1.5]);

        assert_eq!(
            align_rerank_scores(2, [(0, f32::NAN), (1, 0.5)])
                .expect_err("nan")
                .code,
            SopMemoryErrorCode::RerankFailed
        );
        assert_eq!(
            align_rerank_scores(2, [(0, 0.1), (5, 0.2)])
                .expect_err("oob")
                .code,
            SopMemoryErrorCode::RerankFailed
        );
        assert_eq!(
            align_rerank_scores(2, [(0, 0.1)])
                .expect_err("missing")
                .code,
            SopMemoryErrorCode::RerankFailed
        );
        assert_eq!(
            align_rerank_scores(2, [(0, 0.1), (0, 0.9), (1, 0.5)])
                .expect_err("duplicate index")
                .code,
            SopMemoryErrorCode::RerankFailed
        );
    }

    #[test]
    fn local_reranker_rejects_invalid_config_and_missing_model() {
        let mut bad = LocalRerankerConfig::new(PathBuf::from("m.onnx"), PathBuf::from("tok"));
        bad.max_length = 0;
        assert_eq!(
            LocalOnnxReranker::try_new(bad).err().expect("bad len").code,
            SopMemoryErrorCode::InvalidArgument
        );

        let missing = LocalRerankerConfig::new(
            PathBuf::from("/nonexistent/model.onnx"),
            PathBuf::from("/nonexistent"),
        );
        assert_eq!(
            LocalOnnxReranker::try_new(missing)
                .err()
                .expect("missing")
                .code,
            SopMemoryErrorCode::ModelLoadFailed
        );
    }

    #[test]
    fn sigmoid_logit_calibrates_finite_and_rejects_non_finite() {
        assert!((sigmoid_logit(0.0) - 0.5).abs() < 1e-6);
        assert!(sigmoid_logit(5.0) > 0.99);
        assert!(sigmoid_logit(-5.0) < 0.01);
        assert_eq!(sigmoid_logit(f32::NAN), 0.0);
        assert_eq!(sigmoid_logit(f32::INFINITY), 0.0);
    }
}
