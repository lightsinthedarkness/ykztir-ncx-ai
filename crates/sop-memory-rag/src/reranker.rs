use crate::error::SopMemoryError;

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

#[cfg(test)]
mod tests {
    use super::*;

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
}
