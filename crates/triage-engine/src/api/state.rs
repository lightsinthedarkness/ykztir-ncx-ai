//! Shared Axum state for the Module #3 API.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use sop_memory_rag::{SopRetriever, SopVectorStore};
use tokio::sync::Mutex;
use uuid::Uuid;

use crate::audit::AuditSink;
use crate::auth::jwt::JwtSigner;
use crate::auth::middleware::{AppState, AuthContext};
use crate::auth::ratelimit::RateLimiter;
use crate::auth::AuthService;
use crate::config::RateLimitConfig;
use crate::db::pool::Database;
use crate::db::repositories::assets::AssetRepository;
use crate::db::repositories::documents::DocumentRepository;
use crate::db::repositories::gaps::GapRepository;
use crate::db::repositories::sessions::SessionRepository;
use crate::db::UserRepository;
use crate::error::{TriageError, TriageErrorCode};
use crate::retrieval::RetrievalService;

/// Default per-turn wall clock; the agent loop has the same budget.
pub const DEFAULT_TURN_TIMEOUT: Duration = Duration::from_secs(60);
/// A guard entry older than this is considered abandoned and may be reclaimed.
pub const TURN_GUARD_TTL: Duration = Duration::from_secs(90);

#[derive(Clone)]
pub struct ApiState {
    pub auth: AppState,
    pub documents: Arc<dyn DocumentRepository>,
    pub assets: Arc<dyn AssetRepository>,
    pub gaps: Arc<dyn GapRepository>,
    pub sessions: Arc<dyn SessionRepository>,
    pub retriever: Arc<dyn SopRetriever>,
    pub vector_store: Arc<dyn SopVectorStore>,
    pub assets_root: PathBuf,
    /// Present when the process bootstrapped login/refresh; handlers fail closed otherwise.
    pub auth_service: Option<Arc<AuthService>>,
    pub database: Option<Arc<Database>>,
    in_flight: Arc<Mutex<HashMap<Uuid, Instant>>>,
    turn_timeout: Duration,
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
            sessions: Arc::new(crate::db::repositories::sessions::InMemorySessionRepository::new()),
            retriever: Arc::new(crate::retrieval::StaticRetriever::default()),
            vector_store: Arc::new(crate::api::state::NoopVectorStore),
            assets_root,
            auth_service: None,
            database: None,
            in_flight: Arc::new(Mutex::new(HashMap::new())),
            turn_timeout: DEFAULT_TURN_TIMEOUT,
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

    pub fn with_sessions(mut self, sessions: Arc<dyn SessionRepository>) -> Self {
        self.sessions = sessions;
        self
    }

    pub fn with_auth_service(mut self, auth_service: Arc<AuthService>) -> Self {
        self.auth_service = Some(auth_service);
        self
    }

    pub fn with_turn_timeout(mut self, turn_timeout: Duration) -> Self {
        self.turn_timeout = turn_timeout;
        self
    }

    pub fn with_database(mut self, database: Arc<Database>) -> Self {
        self.database = Some(database);
        self
    }

    pub fn turn_timeout(&self) -> Duration {
        self.turn_timeout
    }

    pub fn auth_service(&self) -> Result<&Arc<AuthService>, TriageError> {
        self.auth_service.as_ref().ok_or_else(|| {
            TriageError::new(
                TriageErrorCode::ConfigInvalid,
                "auth service is not configured on this instance",
            )
        })
    }

    /// Reserves the single in-flight turn slot for one session. The returned guard frees it
    /// on drop, including error and panic paths; stale entries expire after 90 s.
    pub async fn try_begin_turn(&self, session_id: Uuid) -> Result<InFlightTurnGuard, TriageError> {
        let mut in_flight = self.in_flight.lock().await;
        in_flight.retain(|_, started| started.elapsed() < TURN_GUARD_TTL);
        if in_flight.contains_key(&session_id) {
            return Err(TriageError::new(
                TriageErrorCode::StageConflict,
                "another turn for this session is already in flight",
            )
            .with_details(serde_json::json!({ "reason": "TURN_IN_FLIGHT" })));
        }
        in_flight.insert(session_id, Instant::now());
        drop(in_flight);
        Ok(InFlightTurnGuard {
            in_flight: self.in_flight.clone(),
            session_id,
        })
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

/// RAII guard for one in-flight turn.
pub struct InFlightTurnGuard {
    in_flight: Arc<Mutex<HashMap<Uuid, Instant>>>,
    session_id: Uuid,
}

impl Drop for InFlightTurnGuard {
    fn drop(&mut self) {
        if let Ok(mut in_flight) = self.in_flight.try_lock() {
            in_flight.remove(&self.session_id);
        }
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
