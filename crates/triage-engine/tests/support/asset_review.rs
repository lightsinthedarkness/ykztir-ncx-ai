use std::sync::Arc;
use tokio::sync::{Barrier, Mutex};

#[derive(Default)]
pub struct Captions {
    pub writes: Mutex<Vec<String>>,
    pub before_write: Option<Arc<Barrier>>,
}

#[async_trait::async_trait]
impl sop_memory_rag::SopVectorStore for Captions {
    async fn ensure_collection(&self) -> Result<(), sop_memory_rag::SopMemoryError> {
        Ok(())
    }

    async fn health_check(&self) -> Result<(), sop_memory_rag::SopMemoryError> {
        Ok(())
    }

    async fn upsert_ingest_result(
        &self,
        _result: &sop_core::IngestResult,
        _opts: sop_memory_rag::UpsertOptions,
    ) -> Result<sop_memory_rag::UpsertReport, sop_memory_rag::SopMemoryError> {
        Ok(sop_memory_rag::UpsertReport {
            points_upserted: 0,
            points_deactivated: 0,
            points_pruned: 0,
        })
    }

    async fn archive_document(
        &self,
        _doc_id: &str,
        _archived_at: chrono::DateTime<chrono::Utc>,
    ) -> Result<u64, sop_memory_rag::SopMemoryError> {
        Ok(0)
    }

    async fn active_version(
        &self,
        _doc_id: &str,
    ) -> Result<Option<std::num::NonZeroU32>, sop_memory_rag::SopMemoryError> {
        Ok(None)
    }
    async fn reindex_approved_asset_caption(
        &self,
        _: &str,
        _: std::num::NonZeroU32,
        _: &str,
        caption: &str,
    ) -> Result<u64, sop_memory_rag::SopMemoryError> {
        if let Some(gate) = &self.before_write {
            gate.wait().await;
            gate.wait().await;
        }
        self.writes.lock().await.push(caption.to_string());
        Ok(1)
    }
}
