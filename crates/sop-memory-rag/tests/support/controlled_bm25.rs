//! Fixed BM25 candidates for offline tests of the real hybrid admission gate.
use chrono::Utc;
use sop_core::{SopSegment, SourceType};
use sop_memory_rag::{
    ChunkPayload, CollectionSchemaInfo, PayloadIndexSpec, PayloadUpdate, PointFilter,
    QdrantTransport, QueryLeg, ScoredChunkHit, SopMemoryError, StoredPoint,
};
use std::num::NonZeroU32;

pub struct ControlledBm25Transport {
    pub hits: Vec<ScoredChunkHit>,
}

#[async_trait::async_trait]
impl QdrantTransport for ControlledBm25Transport {
    async fn health_check(&self, _collection: &str) -> Result<(), SopMemoryError> {
        Ok(())
    }
    async fn collection_schema(
        &self,
        _collection: &str,
    ) -> Result<Option<CollectionSchemaInfo>, SopMemoryError> {
        Ok(None)
    }
    async fn create_collection(&self, _: &str, _: u64) -> Result<(), SopMemoryError> {
        Ok(())
    }
    async fn create_payload_index(
        &self,
        _: &str,
        _: PayloadIndexSpec,
    ) -> Result<(), SopMemoryError> {
        Ok(())
    }
    async fn max_doc_version(
        &self,
        _: &str,
        _: &str,
        _: bool,
    ) -> Result<Option<NonZeroU32>, SopMemoryError> {
        Ok(None)
    }
    async fn upsert_points(&self, _: &str, _: Vec<StoredPoint>) -> Result<(), SopMemoryError> {
        Ok(())
    }
    async fn count_points(&self, _: &str, _: &PointFilter) -> Result<u64, SopMemoryError> {
        Ok(0)
    }
    async fn set_payload(
        &self,
        _: &str,
        _: &PointFilter,
        _: &PayloadUpdate,
    ) -> Result<(), SopMemoryError> {
        Ok(())
    }
    async fn delete_points(&self, _: &str, _: &PointFilter) -> Result<(), SopMemoryError> {
        Ok(())
    }
    async fn query_batch(
        &self,
        _collection: &str,
        legs: Vec<QueryLeg>,
    ) -> Result<Vec<Vec<ScoredChunkHit>>, SopMemoryError> {
        Ok(legs
            .into_iter()
            .map(|leg| match leg {
                QueryLeg::Dense { .. } | QueryLeg::StrictVector { .. } => vec![],
                QueryLeg::Bm25 { .. } => self.hits.clone(),
            })
            .collect())
    }
}

pub fn controlled_point(
    doc_id: &str,
    ver: u32,
    chunk_id: &str,
    bm25: f32,
    target_cosine: f32,
) -> ScoredChunkHit {
    let sin = (1.0 - target_cosine * target_cosine).max(0.0).sqrt();
    ScoredChunkHit {
        payload: ChunkPayload {
            revision_seq: 0,
            chunk_id: chunk_id.to_string(),
            chunk_index: 0,
            doc_id: doc_id.to_string(),
            source_filename: format!("{doc_id}.docx"),
            source_file_sha256: "h".to_string(),
            segment: SopSegment::General,
            source_type: SourceType::Sop,
            doc_version: NonZeroU32::new(ver).expect("nz"),
            is_active: true,
            valid_from: Utc::now(),
            valid_until: None,
            role_acl: vec!["user_kantor".to_string()],
            section_path: vec!["BAB".to_string()],
            section_heading: "BAB".to_string(),
            content: "prosedur restart komponen".to_string(),
            has_code_or_cli: false,
            oversized_atomic_split: false,
            asset_ids: vec![],
            asset_captions: vec![],
            content_sha256: "c".to_string(),
            lexical_text: "prosedur restart komponen".to_string(),
            strict_tokens: vec![],
            ingest_run_id: "r".to_string(),
            source_span: None,
        },
        score: bm25,
        dense_vector: Some(vec![target_cosine, sin]),
    }
}
