use std::sync::Arc;
use tokio::sync::{Barrier, Mutex};

#[derive(Default)]
pub struct Captions {
    pub writes: Mutex<Vec<String>>,
    pub published: Mutex<Vec<(String, u32, String, String)>>,
    pub fail_next_writes: Mutex<usize>,
    pub inspections: Mutex<Vec<String>>,
    pub fail_next_inspection: Mutex<bool>,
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
        doc_id: &str,
        doc_version: std::num::NonZeroU32,
        asset_id: &str,
        caption: &str,
    ) -> Result<u64, sop_memory_rag::SopMemoryError> {
        {
            let mut fail = self.fail_next_writes.lock().await;
            if *fail > 0 {
                *fail -= 1;
                return Err(sop_memory_rag::SopMemoryError::new(
                    sop_memory_rag::SopMemoryErrorCode::QdrantUnavailable,
                    "injected transient caption store failure",
                ));
            }
        }
        if let Some(gate) = &self.before_write {
            gate.wait().await;
            gate.wait().await;
        }
        self.writes.lock().await.push(caption.to_string());
        self.published.lock().await.push((
            doc_id.to_string(),
            doc_version.get(),
            asset_id.to_string(),
            caption.to_string(),
        ));
        Ok(1)
    }

    async fn is_asset_caption_published(
        &self,
        doc_id: &str,
        doc_version: std::num::NonZeroU32,
        asset_id: &str,
        approved_caption: &str,
    ) -> Result<bool, sop_memory_rag::SopMemoryError> {
        self.inspections.lock().await.push(asset_id.to_string());
        if std::mem::take(&mut *self.fail_next_inspection.lock().await) {
            return Err(sop_memory_rag::SopMemoryError::new(
                sop_memory_rag::SopMemoryErrorCode::QdrantUnavailable,
                "injected caption inspection failure",
            ));
        }
        Ok(self.published.lock().await.iter().any(|(d, v, a, c)| {
            d == doc_id && *v == doc_version.get() && a == asset_id && c == approved_caption
        }))
    }
}

pub fn assert_boundary_counts(response: &serde_json::Value, applied: usize, suppressed: usize) {
    assert_eq!(response["total"], 500);
    assert_eq!(response["applied"], applied);
    assert_eq!(response["unchanged"], 500 - applied);
    assert_eq!(response["caption_indexed"], 1);
    assert_eq!(response["caption_already_complete"], 499 - suppressed);
    assert_eq!(response["caption_suppressed"], suppressed);
    assert_eq!(response["caption_receipt_mismatch"], 0);
    assert_eq!(response["conflicts"], 0);
    assert_eq!(response["missing"], 0);
    assert_eq!(response["skipped_out_of_scope"], 0);
}
