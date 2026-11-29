use crate::error::SopMemoryError;

#[async_trait::async_trait]
pub trait DenseEmbedder: Send + Sync {
    fn dimension(&self) -> usize;
    fn max_length(&self) -> usize;
    async fn embed(&self, texts: &[String]) -> Result<Vec<Vec<f32>>, SopMemoryError>;
}
