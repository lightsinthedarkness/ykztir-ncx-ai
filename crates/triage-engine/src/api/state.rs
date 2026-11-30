//! Shared Axum state for the Module #3 API.

use std::path::PathBuf;
use std::sync::Arc;

use sop_memory_rag::{SopRetriever, SopVectorStore};

use crate::audit::AuditSink;
use crate::auth::jwt::JwtSigner;
use crate::auth::middleware::{AppState, AuthContext};
use crate::auth::ratelimit::RateLimiter;
use crate::config::RateLimitConfig;
use crate::db::repositories::assets::AssetRepository;
use crate::db::repositories::documents::DocumentRepository;
use crate::db::repositories::gaps::GapRepository;
use crate::db::UserRepository;
use crate::retrieval::RetrievalService;

#[derive(Clone)]
pub struct ApiState {
    pub auth: AppState,
    pub documents: Arc<dyn DocumentRepository>,
    pub assets: Arc<dyn AssetRepository>,
    pub gaps: Arc<dyn GapRepository>,
    pub retriever: Arc<dyn SopRetriever>,
    pub vector_store: Arc<dyn SopVectorStore>,
    pub assets_root: PathBuf,
}

impl ApiState {
    pub fn new(auth: AppState, assets_root: PathBuf) -> Self {
        // Placeholder repositories/retriever are injected by `with_dependencies`.
        Self {
            auth,
            documents: Arc::new(
                crate::db::repositories::documents::InMemoryDocumentRepository::new(),
            ),
            assets: Arc::new(crate::db::repositories::assets::InMemoryAssetRepository::new()),
            gaps: Arc::new(crate::db::repositories::gaps::InMemoryGapRepository::new()),
            retriever: Arc::new(crate::retrieval::StaticRetriever::default()),
            vector_store: Arc::new(crate::api::state::NoopVectorStore),
            assets_root,
        }
    }

    pub fn with_dependencies(
        mut self,
        documents: Arc<dyn DocumentRepository>,
        assets: Arc<dyn AssetRepository>,
        gaps: Arc<dyn GapRepository>,
    ) -> Self {
        self.documents = documents;
        self.assets = assets;
        self.gaps = gaps;
        self
    }

    pub fn with_retrieval(
        mut self,
        retriever: Arc<dyn SopRetriever>,
        vector_store: Arc<dyn SopVectorStore>,
    ) -> Self {
        self.retriever = retriever;
        self.vector_store = vector_store;
        self
    }

    pub fn asset_gate(&self) -> crate::assets::LocalAssetGate {
        crate::assets::LocalAssetGate::new(
            self.assets.clone(),
            self.documents.clone(),
            self.assets_root.clone(),
        )
    }

    pub fn retrieval_service(&self) -> RetrievalService {
        RetrievalService::new(
            self.retriever.clone(),
            self.assets.clone(),
            self.gaps.clone(),
        )
    }
}

/// Vector store used when no Qdrant is wired (tests that never touch the vector layer).
#[derive(Debug, Default, Clone, Copy)]
pub struct NoopVectorStore;

#[async_trait::async_trait]
impl SopVectorStore for NoopVectorStore {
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
}

impl AuthContext for ApiState {
    fn jwt(&self) -> &Arc<JwtSigner> {
        self.auth.jwt()
    }

    fn users(&self) -> &Arc<dyn UserRepository> {
        self.auth.users()
    }

    fn limiter(&self) -> &Arc<RateLimiter> {
        self.auth.limiter()
    }

    fn rate_limit(&self) -> &RateLimitConfig {
        self.auth.rate_limit()
    }

    fn audit(&self) -> &Arc<dyn AuditSink> {
        self.auth.audit()
    }
}
