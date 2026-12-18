//! Shared Axum state for the Module #3 API.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use sop_memory_rag::{SopRetriever, SopVectorStore};
use uuid::Uuid;

use crate::agent::provider::TriageModelClient;
use crate::agent::skills::SkillLoader;
use crate::agent::tokenizer::{HeuristicTokenCounter, TokenCounter};
use crate::agent::verifier::GroundingVerifier;
use crate::audit::chain::AuditStore;
use crate::audit::AuditSink;
use crate::auth::jwt::JwtSigner;
use crate::auth::middleware::{AppState, AuthContext};
use crate::auth::ratelimit::RateLimiter;
use crate::auth::AuthService;
use crate::automation::{AutomationRepository, AutomationService, InMemoryAutomationRepository};
use crate::config::{AgentLoopConfig, RateLimitConfig};
use crate::db::pool::Database;
use crate::db::repositories::assets::AssetRepository;
use crate::db::repositories::documents::DocumentRepository;
use crate::db::repositories::feedback::{FeedbackRepository, InMemoryFeedbackRepository};
use crate::db::repositories::gaps::GapRepository;
use crate::db::repositories::hermes::HermesRepository;
use crate::db::repositories::sessions::SessionRepository;
use crate::db::UserRepository;
use crate::error::{TriageError, TriageErrorCode};
use crate::jobs::{DurableJobRepository, InMemoryDurableJobRepository};
use crate::kanban::{InMemoryKanbanRepository, KanbanRepository, KanbanService};
use crate::memory::{InMemoryTemporalMemoryRepository, TemporalMemoryService};
use crate::retrieval::RetrievalService;
use crate::state::{HeuristicRouter, StructuredRouter};
use crate::workflows::{
    AllowedOrigin, InMemoryWorkflowRepository, WorkflowRepository, WorkflowService,
};

/// Default per-turn wall clock; the agent loop has the same budget.
pub const DEFAULT_TURN_TIMEOUT: Duration = Duration::from_secs(60);
/// A guard entry older than this is considered abandoned and may be reclaimed.
pub const TURN_GUARD_TTL: Duration = Duration::from_secs(90);
/// Maximum simultaneous in-flight LLM turns per authenticated user (OWASP LLM10 guard
/// when `TRIAGE_MAX_OPEN_SESSIONS=0` allows unlimited idle sessions).
pub const MAX_CONCURRENT_TURNS_PER_USER: usize = 3;
/// Default global simultaneous in-flight LLM turns across all users (prevents cascading
/// 504 timeouts on single/low-slot CPU or GPU inference servers).
pub const DEFAULT_MAX_CONCURRENT_TURNS_GLOBAL: usize = 4;

#[derive(Clone, Copy)]
struct InFlightEntry {
    guard_id: Uuid,
    user_id: Uuid,
    started: Instant,
}

type InFlightMap = Arc<Mutex<HashMap<Uuid, InFlightEntry>>>;

/// Real-time Kanban board change event broadcast to connected admin SSE streams.
#[derive(Debug, Clone, serde::Serialize)]
pub struct KanbanBoardEvent {
    pub event_kind: String,
    pub card_id: Uuid,
    pub column_status: String,
    pub at: chrono::DateTime<chrono::Utc>,
}

#[derive(Clone)]
pub struct ApiState {
    pub auth: AppState,
    pub documents: Arc<dyn DocumentRepository>,
    pub assets: Arc<dyn AssetRepository>,
    pub gaps: Arc<dyn GapRepository>,
    pub hermes: Arc<dyn HermesRepository>,
    pub automation: Arc<dyn AutomationRepository>,
    pub temporal_memory: Arc<TemporalMemoryService>,
    pub feedback: Arc<dyn FeedbackRepository>,
    pub jobs: Arc<dyn DurableJobRepository>,
    pub kanban: Arc<dyn KanbanRepository>,
    pub workflows: Arc<dyn WorkflowRepository>,
    pub workflow_webhook_allowlist: Vec<AllowedOrigin>,
    pub sessions: Arc<dyn SessionRepository>,
    pub retriever: Arc<dyn SopRetriever>,
    pub vector_store: Arc<dyn SopVectorStore>,
    pub assets_root: PathBuf,
    /// Absolute `web/dist` root for the Module #4 portal; `None` keeps `/app` unmounted.
    pub portal_static_dir: Option<PathBuf>,
    /// Present when the process bootstrapped login/refresh; handlers fail closed otherwise.
    pub auth_service: Option<Arc<AuthService>>,
    pub database: Option<Arc<Database>>,
    /// Read/verify side of the hash-chained audit log for the admin endpoints.
    pub audit_store: Option<Arc<dyn AuditStore>>,
    /// Optional triage model; tests may leave it unset for deterministic replies.
    pub model: Option<Arc<dyn TriageModelClient>>,
    /// Structured slot/confirmation router (defaults to deterministic HeuristicRouter).
    pub router: Arc<dyn StructuredRouter>,
    /// Optional immutable soul.md + skills/*.md loader (F6-hermes-eval-loop).
    pub skill_loader: Option<Arc<SkillLoader>>,
    /// Local token counter for compaction & session accounting (defaults to heuristic).
    pub token_counter: Arc<dyn TokenCounter>,
    /// Optional Self-RAG grounding verifier critic (F10-u2-self-rag-feedback-memory).
    pub grounding_verifier: Option<Arc<dyn GroundingVerifier>>,
    /// True when an OTLP provider is installed, so turns can emit a real trace id.
    pub telemetry_active: bool,
    /// Agent-loop caps from `TriageConfig.agent`; the HTTP turn must honour them.
    pub agent: AgentLoopConfig,
    /// Per-completion output token budget (`TRIAGE_MAX_COMPLETION_TOKENS`, default 2048).
    pub max_completion_tokens: u32,
    /// Optional thinking-mode toggle (`TRIAGE_MODEL_ENABLE_THINKING`).
    pub model_enable_thinking: Option<bool>,
    in_flight: InFlightMap,
    max_concurrent_turns_global: usize,
    turn_timeout: Duration,
    pub kanban_events: tokio::sync::broadcast::Sender<KanbanBoardEvent>,
}

impl ApiState {
    pub fn new(auth: AppState, assets_root: PathBuf) -> Self {
        let temporal_memory = Arc::new(TemporalMemoryService::new(
            Arc::new(InMemoryTemporalMemoryRepository::new()),
            auth.audit.clone(),
            None,
        ));
        let (kanban_events, _) = tokio::sync::broadcast::channel(64);
        // Placeholder repositories/retriever are injected by `with_dependencies`.
        let documents =
            Arc::new(crate::db::repositories::documents::InMemoryDocumentRepository::new());
        Self {
            auth,
            assets: Arc::new(
                crate::db::repositories::assets::InMemoryAssetRepository::with_documents(
                    documents.clone(),
                ),
            ),
            documents,
            gaps: Arc::new(crate::db::repositories::gaps::InMemoryGapRepository::new()),
            hermes: Arc::new(crate::db::repositories::hermes::InMemoryHermesRepository::new()),
            automation: Arc::new(InMemoryAutomationRepository::new()),
            temporal_memory,
            feedback: Arc::new(InMemoryFeedbackRepository::new()),
            jobs: Arc::new(InMemoryDurableJobRepository::new()),
            kanban: Arc::new(InMemoryKanbanRepository::new()),
            workflows: Arc::new(InMemoryWorkflowRepository::new()),
            workflow_webhook_allowlist: Vec::new(),
            sessions: Arc::new(crate::db::repositories::sessions::InMemorySessionRepository::new()),
            retriever: Arc::new(crate::retrieval::StaticRetriever::default()),
            vector_store: Arc::new(crate::api::state::NoopVectorStore),
            assets_root,
            portal_static_dir: None,
            auth_service: None,
            database: None,
            audit_store: None,
            model: None,
            router: Arc::new(HeuristicRouter::new()),
            skill_loader: None,
            token_counter: Arc::new(HeuristicTokenCounter),
            grounding_verifier: None,
            telemetry_active: false,
            agent: AgentLoopConfig::default(),
            max_completion_tokens: crate::config::DEFAULT_MAX_COMPLETION_TOKENS,
            model_enable_thinking: None,
            in_flight: Arc::new(Mutex::new(HashMap::new())),
            max_concurrent_turns_global: DEFAULT_MAX_CONCURRENT_TURNS_GLOBAL,
            turn_timeout: DEFAULT_TURN_TIMEOUT,
            kanban_events,
        }
    }

    pub fn emit_kanban_event(&self, event_kind: &str, card_id: Uuid, column_status: &str) {
        let _ = self.kanban_events.send(KanbanBoardEvent {
            event_kind: event_kind.to_string(),
            card_id,
            column_status: column_status.to_string(),
            at: chrono::Utc::now(),
        });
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

    pub fn with_hermes(mut self, hermes: Arc<dyn HermesRepository>) -> Self {
        self.hermes = hermes;
        self
    }

    pub fn with_max_concurrent_turns_global(mut self, cap: usize) -> Self {
        self.max_concurrent_turns_global = cap.max(1);
        self
    }

    pub fn with_automation(mut self, automation: Arc<dyn AutomationRepository>) -> Self {
        self.automation = automation;
        self
    }

    pub fn automation_service(&self) -> AutomationService {
        AutomationService::new(
            self.automation.clone(),
            self.documents.clone(),
            self.gaps.clone(),
            self.hermes.clone(),
            self.vector_store.clone(),
            self.temporal_memory.clone(),
            self.auth.audit.clone(),
        )
    }

    pub fn with_kanban(mut self, kanban: Arc<dyn KanbanRepository>) -> Self {
        self.kanban = kanban;
        self
    }

    pub fn with_workflows(mut self, workflows: Arc<dyn WorkflowRepository>) -> Self {
        self.workflows = workflows;
        self
    }

    pub fn with_workflow_webhook_allowlist(mut self, allowlist: Vec<AllowedOrigin>) -> Self {
        self.workflow_webhook_allowlist = allowlist;
        self
    }

    pub fn workflow_and_kanban_services(&self) -> (Arc<WorkflowService>, Arc<KanbanService>) {
        let kanban = Arc::new(KanbanService::new(
            self.kanban.clone(),
            self.auth.audit.clone(),
        ));
        let workflow = Arc::new(
            WorkflowService::new(
                self.workflows.clone(),
                Arc::new(self.automation_service()),
                kanban.clone(),
                self.model.clone(),
                self.workflow_webhook_allowlist.clone(),
                self.auth.audit.clone(),
            )
            .with_retriever(self.retriever.clone()),
        );
        let resumer: Arc<dyn crate::kanban::WorkflowResumer> = workflow.clone();
        kanban.set_workflow_resumer(Arc::downgrade(&resumer));
        (workflow, kanban)
    }

    pub fn with_temporal_memory(mut self, temporal_memory: Arc<TemporalMemoryService>) -> Self {
        self.temporal_memory = temporal_memory;
        self
    }

    pub fn with_feedback(mut self, feedback: Arc<dyn FeedbackRepository>) -> Self {
        self.feedback = feedback;
        self
    }

    pub fn with_jobs(mut self, jobs: Arc<dyn DurableJobRepository>) -> Self {
        self.jobs = jobs;
        self
    }

    pub fn with_skill_loader(mut self, loader: Arc<SkillLoader>) -> Self {
        self.skill_loader = Some(loader);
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

    /// Installs the agent-loop caps from `TriageConfig.agent`.
    pub fn with_agent_config(mut self, agent: AgentLoopConfig) -> Self {
        self.agent = agent;
        self
    }

    pub fn agent_config(&self) -> &AgentLoopConfig {
        &self.agent
    }

    pub fn with_max_completion_tokens(mut self, max_completion_tokens: u32) -> Self {
        self.max_completion_tokens = max_completion_tokens;
        self
    }

    pub fn max_completion_tokens(&self) -> u32 {
        self.max_completion_tokens
    }

    pub fn with_model_enable_thinking(mut self, enabled: Option<bool>) -> Self {
        self.model_enable_thinking = enabled;
        self
    }

    pub fn model_enable_thinking(&self) -> Option<bool> {
        self.model_enable_thinking
    }

    /// Enables the same-origin portal mount; `None` (the default) leaves `/app` absent.
    pub fn with_portal_static_dir(mut self, portal_static_dir: Option<PathBuf>) -> Self {
        self.portal_static_dir = portal_static_dir;
        self
    }

    pub fn with_database(mut self, database: Arc<Database>) -> Self {
        self.database = Some(database);
        self
    }

    pub fn with_audit_store(mut self, audit_store: Arc<dyn AuditStore>) -> Self {
        self.audit_store = Some(audit_store);
        self
    }

    pub fn with_model(mut self, model: Arc<dyn TriageModelClient>) -> Self {
        self.model = Some(model);
        self
    }

    pub fn with_router(mut self, router: Arc<dyn StructuredRouter>) -> Self {
        self.router = router;
        self
    }

    pub fn router(&self) -> Arc<dyn StructuredRouter> {
        Arc::clone(&self.router)
    }

    pub fn with_token_counter(mut self, token_counter: Arc<dyn TokenCounter>) -> Self {
        self.token_counter = token_counter;
        self
    }

    pub fn token_counter(&self) -> Arc<dyn TokenCounter> {
        Arc::clone(&self.token_counter)
    }

    pub fn with_grounding_verifier(mut self, verifier: Arc<dyn GroundingVerifier>) -> Self {
        self.grounding_verifier = Some(verifier);
        self
    }

    pub fn grounding_verifier(&self) -> Option<Arc<dyn GroundingVerifier>> {
        self.grounding_verifier.clone()
    }

    pub fn with_telemetry_active(mut self, active: bool) -> Self {
        self.telemetry_active = active;
        self
    }

    pub fn model(&self) -> Option<&Arc<dyn TriageModelClient>> {
        self.model.as_ref()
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

    /// Reserves one in-flight turn slot for a session and enforces the per-user concurrent
    /// turn cap (`MAX_CONCURRENT_TURNS_PER_USER`). The returned guard frees only its own
    /// reservation on drop, including error and panic paths; stale entries expire after
    /// `turn_timeout + 30s` (at least `TURN_GUARD_TTL`).
    pub async fn try_begin_turn(
        &self,
        session_id: Uuid,
        user_id: Uuid,
    ) -> Result<InFlightTurnGuard, TriageError> {
        let ttl = self
            .turn_timeout
            .saturating_add(Duration::from_secs(30))
            .max(TURN_GUARD_TTL);
        let guard_id = Uuid::new_v4();
        // Never held across an await: the guard is bookkeeping only.
        let mut in_flight = self
            .in_flight
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        in_flight.retain(|_, entry| entry.started.elapsed() < ttl);
        if in_flight.contains_key(&session_id) {
            return Err(TriageError::new(
                TriageErrorCode::StageConflict,
                "another turn for this session is already in flight",
            )
            .with_details(serde_json::json!({ "reason": "TURN_IN_FLIGHT" })));
        }
        let user_in_flight = in_flight
            .values()
            .filter(|entry| entry.user_id == user_id)
            .count();
        if user_in_flight >= MAX_CONCURRENT_TURNS_PER_USER {
            return Err(TriageError::new(
                TriageErrorCode::RateLimited,
                format!(
                    "at most {MAX_CONCURRENT_TURNS_PER_USER} concurrent turns may run per user"
                ),
            )
            .with_details(serde_json::json!({ "reason": "USER_TURNS_IN_FLIGHT" })));
        }
        if in_flight.len() >= self.max_concurrent_turns_global {
            return Err(TriageError::new(
                TriageErrorCode::RateLimited,
                format!(
                    "server is busy (at most {} concurrent turns globally); please retry shortly",
                    self.max_concurrent_turns_global
                ),
            )
            .with_details(serde_json::json!({ "reason": "GLOBAL_TURNS_IN_FLIGHT" })));
        }
        in_flight.insert(
            session_id,
            InFlightEntry {
                guard_id,
                user_id,
                started: Instant::now(),
            },
        );
        drop(in_flight);
        Ok(InFlightTurnGuard {
            in_flight: self.in_flight.clone(),
            session_id,
            guard_id,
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
    in_flight: InFlightMap,
    session_id: Uuid,
    guard_id: Uuid,
}

impl Drop for InFlightTurnGuard {
    fn drop(&mut self) {
        let mut in_flight = self
            .in_flight
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if in_flight
            .get(&self.session_id)
            .is_some_and(|entry| entry.guard_id == self.guard_id)
        {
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

    fn refresh_tokens(&self) -> Option<&Arc<dyn crate::db::RefreshTokenRepository>> {
        self.auth_service.as_ref().map(|svc| svc.refresh_tokens())
    }
}
