//! Axum wiring and the production bootstrap for the Module #3 HTTP API.

pub mod handlers;
pub mod models;
pub mod router;
pub mod sse;
pub mod state;
pub mod static_portal;

use std::sync::Arc;

use axum::Router;
use sop_memory_rag::{
    CachedDenseEmbedder, DenseEmbedder, EmbeddingCacheConfig, HybridRetriever, LocalBgem3Config,
    LocalBgem3Embedder, LocalOnnxReranker, LocalRerankerConfig, NoopReranker, QdrantGrpcTransport,
    QdrantSopStore, Reranker, SopMemoryConfig, SopRetriever, SopVectorStore,
};
use tokio::net::TcpListener;

use crate::agent::provider::{
    LocalModelClient, OpenAiCompatConfig, ProviderChain, RigAdapter, TriageModelClient,
};
use crate::agent::skills::SkillLoader;
use crate::agent::tokenizer::HfTokenizerCounter;
use crate::audit::chain::AuditStore;
use crate::audit::events::ChainedAuditSink;
use crate::audit::store_postgres::PostgresAuditStore;
use crate::audit::AuditSink;
use crate::auth::jwt::{JwtConfig, JwtSigner};
use crate::auth::middleware::AppState;
use crate::auth::ratelimit::RateLimiter;
use crate::auth::{AuthService, AuthServiceConfig};
use crate::config::TriageConfig;
use crate::db::pool::{Database, DEFAULT_ACQUIRE_TIMEOUT_MS, DEFAULT_MAX_CONNECTIONS};
use crate::db::repositories::assets::SqlxAssetRepository;
use crate::db::repositories::documents::SqlxDocumentRepository;
use crate::db::repositories::feedback::SqlxFeedbackRepository;
use crate::db::repositories::gaps::SqlxGapRepository;
use crate::db::repositories::hermes::SqlxHermesRepository;
use crate::db::repositories::refresh_tokens::SqlxRefreshTokenRepository;
use crate::db::repositories::sessions::SqlxSessionRepository;
use crate::db::repositories::users::SqlxUserRepository;
use crate::error::{TriageError, TriageErrorCode};
use crate::retrieval::StaticRetriever;
use crate::telemetry::{init_telemetry, TelemetryConfig};

pub use router::router;
pub use state::ApiState;

pub const QDRANT_URL_ENV: &str = "TRIAGE_QDRANT_URL";
pub const QDRANT_API_KEY_ENV: &str = "TRIAGE_QDRANT_API_KEY";
pub const BGE_MODEL_PATH_ENV: &str = "TRIAGE_BGE_MODEL_PATH";
pub const BGE_TOKENIZER_DIR_ENV: &str = "TRIAGE_BGE_TOKENIZER_DIR";
pub const RERANKER_MODEL_PATH_ENV: &str = "TRIAGE_RERANKER_MODEL_PATH";
pub const RERANKER_TOKENIZER_DIR_ENV: &str = "TRIAGE_RERANKER_TOKENIZER_DIR";
pub const MIN_RERANK_SCORE_ENV: &str = "TRIAGE_MIN_RERANK_SCORE";
pub const MIN_DENSE_COSINE_ENV: &str = "TRIAGE_MIN_DENSE_COSINE";
pub const MIN_LEXICAL_FLOOR_COSINE_ENV: &str = "TRIAGE_MIN_LEXICAL_FLOOR_COSINE";
pub const MODEL_BASE_URL_ENV: &str = "TRIAGE_MODEL_BASE_URL";
pub const MODEL_NAME_ENV: &str = "TRIAGE_MODEL_NAME";
pub const MODEL_API_KEY_ENV: &str = "TRIAGE_MODEL_API_KEY";
pub const FALLBACK_MODEL_BASE_URL_ENV: &str = "TRIAGE_FALLBACK_MODEL_BASE_URL";
pub const FALLBACK_MODEL_NAME_ENV: &str = "TRIAGE_FALLBACK_MODEL_NAME";
pub const FALLBACK_MODEL_API_KEY_ENV: &str = "TRIAGE_FALLBACK_MODEL_API_KEY";
pub const DEFAULT_MODEL_NAME: &str = "local-model";

/// Builds the production stdio-independent API process: DB, auth, telemetry and the router.
pub async fn run_api() -> Result<(), TriageError> {
    let config = TriageConfig::from_process_env()?;
    let telemetry = init_telemetry(&TelemetryConfig {
        otlp_endpoint: config.otlp_endpoint.clone(),
        service_name: crate::APP_NAME.to_string(),
        sample_ratio: config.sample_ratio,
        langfuse_host: config.langfuse_host.clone(),
        redact_content: config.redact_content,
    })?;

    let database = Arc::new(
        Database::connect(
            &config.database_url,
            DEFAULT_MAX_CONNECTIONS,
            DEFAULT_ACQUIRE_TIMEOUT_MS,
        )
        .await?,
    );
    database.migrate().await?;
    let pool = database.pool().clone();

    let users = Arc::new(SqlxUserRepository::new(pool.clone()));
    let refresh_tokens = Arc::new(SqlxRefreshTokenRepository::new(pool.clone()));
    let sessions = Arc::new(SqlxSessionRepository::new(pool.clone()));
    let documents = Arc::new(SqlxDocumentRepository::new(pool.clone()));
    let assets = Arc::new(SqlxAssetRepository::new(pool.clone()));
    let gaps = Arc::new(SqlxGapRepository::new(pool.clone()));
    let hermes = Arc::new(SqlxHermesRepository::new(pool.clone()));
    let automation = Arc::new(crate::automation::SqlxAutomationRepository::new(
        pool.clone(),
    ));
    let temporal_repo = Arc::new(crate::memory::SqlxTemporalMemoryRepository::new(
        pool.clone(),
    ));
    let feedback = Arc::new(SqlxFeedbackRepository::new(pool.clone()));
    let jobs = Arc::new(crate::jobs::SqlxDurableJobRepository::new(pool.clone()));
    let kanban = Arc::new(crate::kanban::SqlxKanbanRepository::new(pool.clone()));
    let workflows = Arc::new(crate::workflows::SqlxWorkflowRepository::new(pool.clone()));
    let webhook_allowlist = crate::workflows::WorkflowService::webhook_allowlist_from_env()?;
    let audit_store = Arc::new(PostgresAuditStore::new(pool));
    let audit: Arc<dyn AuditSink> = Arc::new(ChainedAuditSink::new(audit_store.clone()));
    let sidecar = match config.graphiti.to_sidecar_config() {
        Some(sc) => Some(Arc::new(crate::memory::GraphitiSidecarClient::new(sc)?)),
        None => None,
    };
    let temporal_memory = Arc::new(crate::memory::TemporalMemoryService::new(
        temporal_repo,
        audit.clone(),
        sidecar,
    ));
    let audit_reader: Arc<dyn AuditStore> = audit_store;
    let jwt = Arc::new(JwtSigner::new(JwtConfig::from_triage_config(&config))?);
    // Split unauthenticated login/refresh buckets from authenticated user API buckets so
    // unauthenticated username spraying can never evict active authenticated rate-limit state.
    let public_limiter = Arc::new(RateLimiter::new());
    let auth_limiter = Arc::new(RateLimiter::new());
    let auth_service = Arc::new(AuthService::new(
        users.clone(),
        refresh_tokens,
        jwt.clone(),
        audit.clone(),
        public_limiter,
        AuthServiceConfig::from_triage_config(&config),
    )?);
    let app_state = AppState::new(
        jwt,
        users,
        auth_limiter,
        config.rate_limit.clone(),
        audit.clone(),
    );
    let (retriever, vector_store) = build_retrieval_stack_for_config(&config)?;
    // P0-1: Bootstrap Qdrant collection idempotently on startup so fresh UAT volumes
    // pass `/readyz` and first ingest immediately.
    vector_store.ensure_collection().await.map_err(|err| {
        TriageError::new(
            TriageErrorCode::DependencyUnavailable,
            format!("failed to ensure Qdrant collection at startup: {err}"),
        )
    })?;
    let mut state = ApiState::new(app_state, config.assets_root.clone())
        .with_dependencies(documents, assets, gaps)
        .with_hermes(hermes)
        .with_automation(automation)
        .with_temporal_memory(temporal_memory)
        .with_feedback(feedback)
        .with_jobs(jobs)
        .with_kanban(kanban)
        .with_workflows(workflows)
        .with_workflow_webhook_allowlist(webhook_allowlist)
        .with_sessions(sessions)
        .with_retrieval(retriever, vector_store)
        .with_auth_service(auth_service)
        .with_audit_store(audit_reader)
        .with_database(database)
        .with_portal_static_dir(config.portal_static_dir.clone())
        .with_telemetry_active(telemetry.is_active())
        .with_agent_config(config.agent.clone())
        .with_max_completion_tokens(config.max_completion_tokens)
        .with_model_enable_thinking(config.model_enable_thinking)
        .with_turn_timeout(std::time::Duration::from_millis(config.agent.wall_clock_ms))
        .with_max_concurrent_turns_global(config.rate_limit.max_concurrent_llm_turns as usize);
    if let Some(tokenizer_path) = &config.tokenizer_path {
        let counter = HfTokenizerCounter::from_file(tokenizer_path)?;
        state = state.with_token_counter(Arc::new(counter));
    }
    if let Some(model) = build_model_from(&ModelEnv::from_process_env(), &config, audit)? {
        if config.llm_router_enabled {
            let hybrid = crate::state::HybridStructuredRouter::new(
                Arc::clone(&model),
                std::time::Duration::from_millis(config.router_timeout_ms),
            );
            state = state.with_router(Arc::new(hybrid));
        }
        if config.self_rag_verifier_enabled {
            let verifier = crate::agent::verifier::LlmGroundingVerifier::new(
                Arc::clone(&model),
                std::time::Duration::from_millis(config.verifier_timeout_ms),
            )
            .with_evidence_budget(
                config.agent.max_sop_chunk_prompt_chars,
                config.agent.max_sop_total_prompt_chars,
                crate::agent::verifier::MAX_VERIFIER_CHUNKS,
            );
            state = state.with_grounding_verifier(Arc::new(verifier));
        }
        state = state.with_model(model);
    }
    if let Some(soul_path) = config.soul_path.clone() {
        let loader = Arc::new(SkillLoader::new(
            soul_path,
            config.skills_dir.clone(),
            config.soul_sha256.clone(),
        )?);
        // Eagerly verify soul.md SHA-256 lock on startup (fail-closed per spec §3.2).
        let _ = loader.load_for_segment(sop_core::SopSegment::General)?;
        state = state.with_skill_loader(loader);
    }

    let app = router(state);
    let listener = TcpListener::bind(config.bind_addr).await.map_err(|_| {
        TriageError::new(
            TriageErrorCode::ConfigInvalid,
            "failed to bind the configured address",
        )
    })?;
    let _telemetry = telemetry;
    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown_signal())
        .await
        .map_err(|_| TriageError::new(TriageErrorCode::Internal, "HTTP server failed"))
}

async fn shutdown_signal() {
    #[cfg(unix)]
    {
        let mut terminate =
            match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
                Ok(signal) => signal,
                Err(_) => {
                    let _ = tokio::signal::ctrl_c().await;
                    return;
                }
            };
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {}
            _ = terminate.recv() => {}
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }
}

/// Model settings read from process environment as pure data so tests never mutate globals.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct ModelEnv {
    pub primary_base_url: Option<String>,
    pub primary_model: Option<String>,
    pub primary_api_key: Option<String>,
    pub fallback_base_url: Option<String>,
    pub fallback_model: Option<String>,
    pub fallback_api_key: Option<String>,
}

impl std::fmt::Debug for ModelEnv {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ModelEnv")
            .field(
                "primary_base_url",
                &self.primary_base_url.as_ref().map(|_| "<REDACTED>"),
            )
            .field("primary_model", &self.primary_model)
            .field(
                "primary_api_key",
                &self.primary_api_key.as_ref().map(|_| "<REDACTED>"),
            )
            .field(
                "fallback_base_url",
                &self.fallback_base_url.as_ref().map(|_| "<REDACTED>"),
            )
            .field("fallback_model", &self.fallback_model)
            .field(
                "fallback_api_key",
                &self.fallback_api_key.as_ref().map(|_| "<REDACTED>"),
            )
            .finish()
    }
}

impl ModelEnv {
    pub fn from_process_env() -> Self {
        Self {
            primary_base_url: env_nonempty(MODEL_BASE_URL_ENV),
            primary_model: env_nonempty(MODEL_NAME_ENV),
            primary_api_key: env_nonempty(MODEL_API_KEY_ENV),
            fallback_base_url: env_nonempty(FALLBACK_MODEL_BASE_URL_ENV),
            fallback_model: env_nonempty(FALLBACK_MODEL_NAME_ENV),
            fallback_api_key: env_nonempty(FALLBACK_MODEL_API_KEY_ENV),
        }
    }
}

/// Builds the local-only prose model or [ProviderChain] from [ModelEnv].
///
/// Fails closed with `ConfigInvalid` on orphan fallback/API-key settings. Never places
/// `JevProvider` (E1 Choice/Score) into the prose generation chain.
pub fn build_model_from(
    env: &ModelEnv,
    config: &TriageConfig,
    audit: Arc<dyn AuditSink>,
) -> Result<Option<Arc<dyn TriageModelClient>>, TriageError> {
    build_model_with_http(env, &config.http, audit)
}

/// Builds the local-only prose model or [ProviderChain] from [ModelEnv] using only an
/// [crate::http_client::OutboundClientConfig] (usable by daemons without `TRIAGE_JWT_SECRET`).
pub fn build_model_with_http(
    env: &ModelEnv,
    http: &crate::http_client::OutboundClientConfig,
    audit: Arc<dyn AuditSink>,
) -> Result<Option<Arc<dyn TriageModelClient>>, TriageError> {
    let Some(primary_url) = env.primary_base_url.as_deref() else {
        if env.primary_model.is_some()
            || env.primary_api_key.is_some()
            || env.fallback_base_url.is_some()
            || env.fallback_model.is_some()
            || env.fallback_api_key.is_some()
        {
            return Err(config_invalid(
                "TRIAGE_MODEL_BASE_URL is required when model name, API key, or fallback model settings are provided",
            ));
        }
        return Ok(None);
    };
    let primary_model = env
        .primary_model
        .clone()
        .unwrap_or_else(|| DEFAULT_MODEL_NAME.to_string());
    let mut primary_cfg = OpenAiCompatConfig::new(primary_url, primary_model.clone());
    if let Some(key) = &env.primary_api_key {
        primary_cfg = primary_cfg.with_api_key(key.clone());
    }
    let primary: Arc<dyn TriageModelClient> =
        Arc::new(RigAdapter::new(LocalModelClient::new(primary_cfg, http)?));

    if let Some(fallback_url) = env.fallback_base_url.as_deref() {
        let fallback_model = env.fallback_model.clone().unwrap_or(primary_model);
        let mut fallback_cfg = OpenAiCompatConfig::new(fallback_url, fallback_model);
        if let Some(key) = &env.fallback_api_key {
            fallback_cfg = fallback_cfg.with_api_key(key.clone());
        }
        let secondary: Arc<dyn TriageModelClient> =
            Arc::new(LocalModelClient::new(fallback_cfg, http)?);
        let chain = ProviderChain::new(vec![primary, secondary]).with_audit(audit);
        Ok(Some(Arc::new(chain)))
    } else {
        if env.fallback_model.is_some() || env.fallback_api_key.is_some() {
            return Err(config_invalid(
                "TRIAGE_FALLBACK_MODEL_BASE_URL is required when fallback model name or API key is set",
            ));
        }
        Ok(Some(primary))
    }
}

fn env_nonempty(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

/// Qdrant + local BGE-M3 when all three env vars are present. A partial set is a hard
/// CONFIG_INVALID: silently serving a fake empty index would make /readyz lie and turn
/// ingest/archive/consistency into no-ops.
pub type RetrievalStack = (Arc<dyn SopRetriever>, Arc<dyn SopVectorStore>);

/// Retrieval settings read from the process environment, kept as data so the resolver can
/// be tested without mutating process globals (the workspace forbids env mutation).
#[derive(Clone, Default, PartialEq, Eq)]
pub(crate) struct RetrievalEnv {
    pub qdrant_url: Option<String>,
    pub qdrant_api_key: Option<String>,
    pub bge_model_path: Option<String>,
    pub bge_tokenizer_dir: Option<String>,
    pub reranker_model_path: Option<String>,
    pub reranker_tokenizer_dir: Option<String>,
    pub min_rerank_score: Option<String>,
    pub min_dense_cosine: Option<String>,
    pub min_lexical_floor_cosine: Option<String>,
}

impl std::fmt::Debug for RetrievalEnv {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RetrievalEnv")
            .field("qdrant_url", &self.qdrant_url)
            .field(
                "qdrant_api_key",
                &self.qdrant_api_key.as_ref().map(|_| "<REDACTED>"),
            )
            .field("bge_model_path", &self.bge_model_path)
            .field("bge_tokenizer_dir", &self.bge_tokenizer_dir)
            .field("reranker_model_path", &self.reranker_model_path)
            .field("reranker_tokenizer_dir", &self.reranker_tokenizer_dir)
            .field("min_rerank_score", &self.min_rerank_score)
            .field("min_dense_cosine", &self.min_dense_cosine)
            .field("min_lexical_floor_cosine", &self.min_lexical_floor_cosine)
            .finish()
    }
}

impl RetrievalEnv {
    pub(crate) fn from_process_env() -> Self {
        Self {
            qdrant_url: env_nonempty(QDRANT_URL_ENV),
            qdrant_api_key: env_nonempty(QDRANT_API_KEY_ENV),
            bge_model_path: env_nonempty(BGE_MODEL_PATH_ENV),
            bge_tokenizer_dir: env_nonempty(BGE_TOKENIZER_DIR_ENV),
            reranker_model_path: env_nonempty(RERANKER_MODEL_PATH_ENV),
            reranker_tokenizer_dir: env_nonempty(RERANKER_TOKENIZER_DIR_ENV),
            min_rerank_score: env_nonempty(MIN_RERANK_SCORE_ENV),
            min_dense_cosine: env_nonempty(MIN_DENSE_COSINE_ENV),
            min_lexical_floor_cosine: env_nonempty(MIN_LEXICAL_FLOOR_COSINE_ENV),
        }
    }
}

fn config_invalid(message: impl Into<String>) -> TriageError {
    TriageError::new(TriageErrorCode::ConfigInvalid, message)
}

fn parse_unit_interval_f32(raw: Option<&str>, env_name: &str) -> Result<Option<f32>, TriageError> {
    match raw {
        Some(raw) => {
            let value = raw.trim().parse::<f32>().map_err(|_| {
                config_invalid(format!("{env_name} must be finite and within 0.0..=1.0"))
            })?;
            if !value.is_finite() || !(0.0..=1.0).contains(&value) {
                return Err(config_invalid(format!(
                    "{env_name} must be finite and within 0.0..=1.0"
                )));
            }
            Ok(Some(value))
        }
        None => Ok(None),
    }
}

/// Loads the optional local cross-encoder. The default stack keeps NoopReranker; a
/// half-configured pair is a hard CONFIG_INVALID instead of a silent downgrade, and a
/// model that fails to load fails closed.
pub(crate) fn configure_reranker(
    model_path: Option<&str>,
    tokenizer_dir: Option<&str>,
) -> Result<Option<LocalOnnxReranker>, TriageError> {
    match (model_path, tokenizer_dir) {
        (None, None) => Ok(None),
        (Some(_), None) | (None, Some(_)) => Err(config_invalid(
            "TRIAGE_RERANKER_MODEL_PATH and TRIAGE_RERANKER_TOKENIZER_DIR must be set together",
        )),
        (Some(model), Some(tokenizer)) => {
            let reranker = LocalOnnxReranker::try_new(LocalRerankerConfig::new(
                std::path::PathBuf::from(model),
                std::path::PathBuf::from(tokenizer),
            ))
            .map_err(|_| config_invalid("failed to load the local ONNX reranker"))?;
            Ok(Some(reranker))
        }
    }
}

fn hybrid_retriever<E: DenseEmbedder + 'static, R: Reranker + 'static>(
    memory_config: SopMemoryConfig,
    transport: Arc<QdrantGrpcTransport>,
    embedder: Arc<E>,
    reranker: Arc<R>,
) -> Result<HybridRetriever<QdrantGrpcTransport, E, R>, TriageError> {
    HybridRetriever::new(memory_config, transport, embedder, reranker)
        .map_err(|_| config_invalid("failed to build the hybrid retriever"))
}

/// Resolves `SopMemoryConfig` cosine thresholds from optional operator overrides.
///
/// Validates `min_lexical_floor_cosine <= min_dense_cosine`, and when `min_dense_cosine` is
/// explicitly lowered below the default (`0.55`), shifts `min_domain_pack_dense_cosine` and
/// `min_domain_pack_lexical_floor_cosine` down by the same delta (clamped `>= base`) so
/// `DomainPack` is not starved at `0.68`/`0.60`.
pub(crate) fn resolve_memory_thresholds(
    override_dense: Option<f32>,
    override_lexical_floor: Option<f32>,
) -> Result<(f32, f32, f32, f32), TriageError> {
    let defaults = SopMemoryConfig::default();
    let min_dense_cosine = override_dense.unwrap_or(defaults.min_dense_cosine);
    let min_lexical_floor_cosine =
        override_lexical_floor.unwrap_or(defaults.min_lexical_floor_cosine);
    if min_lexical_floor_cosine > min_dense_cosine {
        return Err(config_invalid(
            "TRIAGE_MIN_LEXICAL_FLOOR_COSINE must be <= TRIAGE_MIN_DENSE_COSINE",
        ));
    }
    let lower_delta = (defaults.min_dense_cosine - min_dense_cosine).max(0.0);
    let min_domain_pack_dense_cosine =
        (defaults.min_domain_pack_dense_cosine - lower_delta).max(min_dense_cosine);
    let min_domain_pack_lexical_floor_cosine =
        (defaults.min_domain_pack_lexical_floor_cosine - lower_delta).max(min_lexical_floor_cosine);
    Ok((
        min_dense_cosine,
        min_lexical_floor_cosine,
        min_domain_pack_dense_cosine,
        min_domain_pack_lexical_floor_cosine,
    ))
}

/// Builds the production retrieval stack from the process environment.
///
/// Public so the configuration gate can exercise the env-reading path in an integration
/// test; a partial setting is a hard `CONFIG_INVALID`.
pub fn build_retrieval_stack() -> Result<RetrievalStack, TriageError> {
    build_retrieval_stack_from(&RetrievalEnv::from_process_env())
}

/// Builds the production retrieval stack using validated cosine thresholds from [`TriageConfig`].
pub fn build_retrieval_stack_for_config(
    config: &TriageConfig,
) -> Result<RetrievalStack, TriageError> {
    let mut env = RetrievalEnv::from_process_env();
    env.min_dense_cosine = config.min_dense_cosine.map(|v| v.to_string());
    env.min_lexical_floor_cosine = config.min_lexical_floor_cosine.map(|v| v.to_string());
    build_retrieval_stack_from(&env)
}

pub(crate) fn build_retrieval_stack_from(
    env: &RetrievalEnv,
) -> Result<RetrievalStack, TriageError> {
    let reranker_model = env.reranker_model_path.as_deref();
    let reranker_tokenizer = env.reranker_tokenizer_dir.as_deref();
    // Validate the cheap, pure settings before touching the filesystem: a misconfigured
    // Qdrant stack must be reported as such, not as a failed ONNX model load.
    match (reranker_model, reranker_tokenizer) {
        (Some(_), None) | (None, Some(_)) => {
            return Err(config_invalid(
                "TRIAGE_RERANKER_MODEL_PATH and TRIAGE_RERANKER_TOKENIZER_DIR must be set together",
            ));
        }
        _ => {}
    }
    let configured = [&env.qdrant_url, &env.bge_model_path, &env.bge_tokenizer_dir]
        .iter()
        .filter(|value| value.is_some())
        .count();
    if configured == 0 {
        if reranker_model.is_some()
            || env.qdrant_api_key.is_some()
            || env.min_rerank_score.is_some()
            || env.min_dense_cosine.is_some()
            || env.min_lexical_floor_cosine.is_some()
        {
            return Err(config_invalid(
                "TRIAGE_QDRANT_API_KEY, TRIAGE_MIN_RERANK_SCORE, TRIAGE_MIN_DENSE_COSINE, TRIAGE_MIN_LEXICAL_FLOOR_COSINE and reranker vars require TRIAGE_QDRANT_URL, TRIAGE_BGE_MODEL_PATH and TRIAGE_BGE_TOKENIZER_DIR",
            ));
        }
        return Ok((
            Arc::new(StaticRetriever::default()),
            Arc::new(state::NoopVectorStore),
        ));
    }
    let (Some(url), Some(model), Some(tokenizer)) = (
        env.qdrant_url.clone(),
        env.bge_model_path.clone(),
        env.bge_tokenizer_dir.clone(),
    ) else {
        return Err(config_invalid(
            "TRIAGE_QDRANT_URL, TRIAGE_BGE_MODEL_PATH and TRIAGE_BGE_TOKENIZER_DIR must be set together",
        ));
    };
    crate::http_client::validate_local_service_url(&url)?;
    let parsed_min_rerank_score = match env.min_rerank_score.as_deref() {
        Some(raw) => {
            let value = raw.trim().parse::<f32>().map_err(|_| {
                config_invalid("TRIAGE_MIN_RERANK_SCORE must be a finite floating-point number")
            })?;
            if !value.is_finite() {
                return Err(config_invalid(
                    "TRIAGE_MIN_RERANK_SCORE must be a finite floating-point number",
                ));
            }
            Some(value)
        }
        None => None,
    };
    let parsed_min_dense_cosine =
        parse_unit_interval_f32(env.min_dense_cosine.as_deref(), MIN_DENSE_COSINE_ENV)?;
    let parsed_min_lexical_floor_cosine = parse_unit_interval_f32(
        env.min_lexical_floor_cosine.as_deref(),
        MIN_LEXICAL_FLOOR_COSINE_ENV,
    )?;
    let reranker = configure_reranker(reranker_model, reranker_tokenizer)?;
    let min_rerank_score = if reranker.is_some() {
        Some(parsed_min_rerank_score.unwrap_or(0.0))
    } else {
        None
    };
    let defaults = SopMemoryConfig::default();
    let (
        min_dense_cosine,
        min_lexical_floor_cosine,
        min_domain_pack_dense_cosine,
        min_domain_pack_lexical_floor_cosine,
    ) = resolve_memory_thresholds(parsed_min_dense_cosine, parsed_min_lexical_floor_cosine)?;
    let memory_config = SopMemoryConfig {
        qdrant_url: url,
        api_key: env.qdrant_api_key.clone(),
        min_dense_cosine,
        min_lexical_floor_cosine,
        min_domain_pack_dense_cosine,
        min_domain_pack_lexical_floor_cosine,
        min_rerank_score,
        ..defaults
    };
    tracing::info!(
        min_dense_cosine = memory_config.min_dense_cosine,
        min_lexical_floor_cosine = memory_config.min_lexical_floor_cosine,
        min_domain_pack_dense_cosine = memory_config.min_domain_pack_dense_cosine,
        min_domain_pack_lexical_floor_cosine = memory_config.min_domain_pack_lexical_floor_cosine,
        "configured Qdrant retrieval thresholds"
    );
    let transport = Arc::new(QdrantGrpcTransport::connect(&memory_config).map_err(|_| {
        TriageError::new(
            TriageErrorCode::ConfigInvalid,
            "failed to configure the Qdrant gRPC transport",
        )
    })?);
    let raw_embedder = Arc::new(
        LocalBgem3Embedder::try_new(LocalBgem3Config::new(
            std::path::PathBuf::from(model),
            std::path::PathBuf::from(tokenizer),
        ))
        .map_err(|_| {
            TriageError::new(
                TriageErrorCode::ConfigInvalid,
                "failed to load the local BGE-M3 model",
            )
        })?,
    );
    // Keep the query embedding cache strictly for live retrieval so bulk admin ingestion
    // (including batch=1 long chunks) cannot evict hot user queries.
    let cached_embedder = Arc::new(
        CachedDenseEmbedder::new(raw_embedder.clone(), EmbeddingCacheConfig::default()).map_err(
            |_| {
                TriageError::new(
                    TriageErrorCode::ConfigInvalid,
                    "failed to initialize embedding query cache",
                )
            },
        )?,
    );
    let retriever: Arc<dyn SopRetriever> = match reranker {
        Some(reranker) => Arc::new(hybrid_retriever(
            memory_config.clone(),
            transport.clone(),
            cached_embedder,
            Arc::new(reranker),
        )?),
        None => Arc::new(hybrid_retriever(
            memory_config.clone(),
            transport.clone(),
            cached_embedder,
            Arc::new(NoopReranker),
        )?),
    };
    let store = QdrantSopStore::new(memory_config, transport, raw_embedder)
        .map_err(|_| config_invalid("failed to build the Qdrant vector store"))?;
    Ok((retriever, Arc::new(store)))
}

/// Zero-ONNX embedder stub for metadata-only daemons (`triage-automation`) that only read
/// Qdrant document versions (`active_version`) and never compute dense embeddings (F13 P1-14).
struct NoopDenseEmbedder;

#[async_trait::async_trait]
impl DenseEmbedder for NoopDenseEmbedder {
    fn dimension(&self) -> usize {
        sop_memory_rag::DEFAULT_BGE_M3_DIM
    }

    fn max_length(&self) -> usize {
        sop_memory_rag::MAX_MODEL_CONTEXT_LENGTH
    }

    async fn embed(
        &self,
        _texts: &[String],
    ) -> Result<Vec<Vec<f32>>, sop_memory_rag::SopMemoryError> {
        Err(sop_memory_rag::SopMemoryError::new(
            sop_memory_rag::SopMemoryErrorCode::ModelLoadFailed,
            "NoopDenseEmbedder does not support embedding; use triage-api for ingest/search",
        ))
    }
}

/// Builds a lightweight Qdrant version-reader store without loading BGE-M3 ONNX weights.
/// Falls back to `NoopVectorStore` when `TRIAGE_QDRANT_URL` is unset.
pub fn build_qdrant_version_store() -> Result<Arc<dyn SopVectorStore>, TriageError> {
    build_qdrant_version_store_from(
        env_nonempty(QDRANT_URL_ENV).as_deref(),
        env_nonempty(QDRANT_API_KEY_ENV),
    )
}

pub(crate) fn build_qdrant_version_store_from(
    qdrant_url: Option<&str>,
    qdrant_api_key: Option<String>,
) -> Result<Arc<dyn SopVectorStore>, TriageError> {
    let Some(url) = qdrant_url else {
        return Ok(Arc::new(state::NoopVectorStore));
    };
    crate::http_client::validate_local_service_url(url)?;
    let memory_config = SopMemoryConfig {
        qdrant_url: url.to_string(),
        api_key: qdrant_api_key,
        ..SopMemoryConfig::default()
    };
    let transport = Arc::new(QdrantGrpcTransport::connect(&memory_config).map_err(|_| {
        config_invalid("failed to configure the Qdrant gRPC transport for automation")
    })?);
    let store = QdrantSopStore::new(memory_config, transport, Arc::new(NoopDenseEmbedder))
        .map_err(|_| config_invalid("failed to build the Qdrant version store"))?;
    Ok(Arc::new(store))
}

/// The router is exposed for tests and for embedding the API in another process.
pub fn build_router(state: ApiState) -> Router {
    router(state)
}

#[cfg(test)]
mod tests {
    use super::{build_retrieval_stack_from, configure_reranker, RetrievalEnv};
    use crate::error::TriageErrorCode;

    fn env(
        reranker_model_path: Option<&str>,
        reranker_tokenizer_dir: Option<&str>,
    ) -> RetrievalEnv {
        RetrievalEnv {
            reranker_model_path: reranker_model_path.map(str::to_string),
            reranker_tokenizer_dir: reranker_tokenizer_dir.map(str::to_string),
            ..RetrievalEnv::default()
        }
    }

    #[test]
    fn no_reranker_env_keeps_the_offline_default_stack() {
        assert!(build_retrieval_stack_from(&RetrievalEnv::default()).is_ok());
    }

    #[test]
    fn a_partial_reranker_pair_is_config_invalid() {
        let model_only = build_retrieval_stack_from(&env(Some("models/reranker.onnx"), None)).err();
        assert!(
            model_only.is_some(),
            "a partial reranker pair must not boot"
        );
        if let Some(error) = model_only {
            assert_eq!(error.code, TriageErrorCode::ConfigInvalid);
            assert!(
                error.message.contains("TRIAGE_RERANKER_MODEL_PATH"),
                "the missing pair must be named: {}",
                error.message
            );
        }

        let tokenizer_only = build_retrieval_stack_from(&env(None, Some("models/tokenizer"))).err();
        assert!(tokenizer_only.is_some());
        if let Some(error) = tokenizer_only {
            assert_eq!(error.code, TriageErrorCode::ConfigInvalid);
            assert!(
                error.message.contains("TRIAGE_RERANKER_TOKENIZER_DIR"),
                "the missing pair must be named: {}",
                error.message
            );
        }

        assert!(matches!(
            configure_reranker(None, Some("models/tokenizer")),
            Err(error) if error.code == TriageErrorCode::ConfigInvalid
        ));
    }

    #[test]
    fn a_complete_reranker_pair_without_qdrant_is_config_invalid() {
        let error = build_retrieval_stack_from(&env(
            Some("models/reranker.onnx"),
            Some("models/tokenizer"),
        ))
        .err();
        assert!(error.is_some(), "the reranker requires the Qdrant stack");
        if let Some(error) = error {
            assert_eq!(error.code, TriageErrorCode::ConfigInvalid);
            assert!(
                error.message.contains("TRIAGE_QDRANT_URL"),
                "the Qdrant requirement must be reported before any model load: {}",
                error.message
            );
        }
    }

    #[test]
    fn a_reranker_model_that_cannot_load_fails_closed() {
        assert!(matches!(
            configure_reranker(Some("/nonexistent/reranker.onnx"), Some("/nonexistent")),
            Err(error) if error.code == TriageErrorCode::ConfigInvalid
        ));
    }

    #[test]
    fn f13_qdrant_version_store_and_min_rerank_score_validation() {
        // Zero-ONNX version store works without BGE-M3 and blocks public/IMDS URLs.
        assert!(super::build_qdrant_version_store_from(None, None).is_ok());
        assert!(
            super::build_qdrant_version_store_from(Some("http://127.0.0.1:6334"), None).is_ok()
        );
        assert!(super::build_qdrant_version_store_from(Some("http://8.8.8.8:6334"), None).is_err());

        let bad_rerank_env = RetrievalEnv {
            qdrant_url: Some("http://127.0.0.1:6334".to_string()),
            bge_model_path: Some("/nonexistent/model.onnx".to_string()),
            bge_tokenizer_dir: Some("/nonexistent".to_string()),
            min_rerank_score: Some("NaN".to_string()),
            ..RetrievalEnv::default()
        };
        assert!(matches!(
            build_retrieval_stack_from(&bad_rerank_env),
            Err(error) if error.code == TriageErrorCode::ConfigInvalid
        ));
    }

    #[test]
    fn model_env_and_retrieval_env_debug_redact_secrets() {
        let model_env = super::ModelEnv {
            primary_base_url: Some("http://127.0.0.1:8001/v1".to_string()),
            primary_model: Some("qwen3-4b".to_string()),
            primary_api_key: Some("super-secret-primary-key".to_string()),
            fallback_base_url: Some("http://127.0.0.1:8002/v1".to_string()),
            fallback_model: Some("qwen3-1.7b".to_string()),
            fallback_api_key: Some("super-secret-fallback-key".to_string()),
        };
        let rendered = format!("{model_env:?}");
        assert!(!rendered.contains("super-secret-primary-key"));
        assert!(!rendered.contains("super-secret-fallback-key"));
        assert!(!rendered.contains("8001"));
        assert!(!rendered.contains("8002"));
        assert!(rendered.contains("qwen3-4b"));
        assert!(rendered.contains("<REDACTED>"));

        let ret_env = RetrievalEnv {
            qdrant_url: Some("http://127.0.0.1:6334".to_string()),
            qdrant_api_key: Some("qdrant-secret-token".to_string()),
            ..RetrievalEnv::default()
        };
        let ret_rendered = format!("{ret_env:?}");
        assert!(!ret_rendered.contains("qdrant-secret-token"));
        assert!(ret_rendered.contains("<REDACTED>"));
    }

    #[test]
    fn build_model_with_http_handles_empty_primary_fallback_and_orphan_errors() {
        use std::sync::Arc;
        let http = crate::http_client::OutboundClientConfig::default();
        let audit: Arc<dyn crate::audit::AuditSink> =
            Arc::new(crate::audit::InMemoryAuditSink::new());

        // Empty env -> Ok(None)
        let none = super::build_model_with_http(&super::ModelEnv::default(), &http, audit.clone())
            .expect("empty model env");
        assert!(none.is_none());

        // Orphan primary_model without primary_base_url -> ConfigInvalid
        let orphan_primary = super::ModelEnv {
            primary_model: Some("qwen3".to_string()),
            ..super::ModelEnv::default()
        };
        assert!(matches!(
            super::build_model_with_http(&orphan_primary, &http, audit.clone()),
            Err(err) if err.code == TriageErrorCode::ConfigInvalid
        ));

        // Orphan fallback_base_url without primary_base_url -> ConfigInvalid
        let orphan_fallback = super::ModelEnv {
            fallback_base_url: Some("http://127.0.0.1:8002/v1".to_string()),
            ..super::ModelEnv::default()
        };
        assert!(matches!(
            super::build_model_with_http(&orphan_fallback, &http, audit.clone()),
            Err(err) if err.code == TriageErrorCode::ConfigInvalid
        ));

        // Valid primary only (default model name + api key)
        let primary_only = super::ModelEnv {
            primary_base_url: Some("http://127.0.0.1:8001/v1".to_string()),
            primary_api_key: Some("local-key".to_string()),
            ..super::ModelEnv::default()
        };
        assert!(
            super::build_model_with_http(&primary_only, &http, audit.clone())
                .expect("primary only")
                .is_some()
        );

        // Primary + orphan fallback_api_key without fallback_base_url -> ConfigInvalid
        let orphan_fb_key = super::ModelEnv {
            primary_base_url: Some("http://127.0.0.1:8001/v1".to_string()),
            fallback_api_key: Some("fb-key".to_string()),
            ..super::ModelEnv::default()
        };
        assert!(matches!(
            super::build_model_with_http(&orphan_fb_key, &http, audit.clone()),
            Err(err) if err.code == TriageErrorCode::ConfigInvalid
        ));

        // Primary + valid fallback -> ProviderChain
        let with_fallback = super::ModelEnv {
            primary_base_url: Some("http://127.0.0.1:8001/v1".to_string()),
            primary_model: Some("qwen3-4b".to_string()),
            primary_api_key: Some("pk".to_string()),
            fallback_base_url: Some("http://127.0.0.1:8002/v1".to_string()),
            fallback_model: Some("qwen3-1.7b".to_string()),
            fallback_api_key: Some("fk".to_string()),
        };
        assert!(super::build_model_with_http(&with_fallback, &http, audit)
            .expect("primary + fallback chain")
            .is_some());
    }

    #[test]
    fn build_retrieval_stack_validates_partial_qdrant_and_rerank_score_errors() {
        // Orphan qdrant_api_key without Qdrant trio
        let orphan_key = RetrievalEnv {
            qdrant_api_key: Some("secret".to_string()),
            ..RetrievalEnv::default()
        };
        assert!(matches!(
            build_retrieval_stack_from(&orphan_key),
            Err(err) if err.code == TriageErrorCode::ConfigInvalid
        ));

        // Partial Qdrant trio (missing tokenizer dir)
        let partial_qdrant = RetrievalEnv {
            qdrant_url: Some("http://127.0.0.1:6334".to_string()),
            bge_model_path: Some("/nonexistent/model.onnx".to_string()),
            ..RetrievalEnv::default()
        };
        assert!(matches!(
            build_retrieval_stack_from(&partial_qdrant),
            Err(err) if err.code == TriageErrorCode::ConfigInvalid
        ));

        // Non-numeric min_rerank_score
        let non_numeric_score = RetrievalEnv {
            qdrant_url: Some("http://127.0.0.1:6334".to_string()),
            bge_model_path: Some("/nonexistent/model.onnx".to_string()),
            bge_tokenizer_dir: Some("/nonexistent".to_string()),
            min_rerank_score: Some("not-a-float".to_string()),
            ..RetrievalEnv::default()
        };
        assert!(matches!(
            build_retrieval_stack_from(&non_numeric_score),
            Err(err) if err.code == TriageErrorCode::ConfigInvalid
        ));

        // Orphan cosine threshold without Qdrant trio
        let orphan_cosine = RetrievalEnv {
            min_dense_cosine: Some("0.38".to_string()),
            ..RetrievalEnv::default()
        };
        assert!(matches!(
            build_retrieval_stack_from(&orphan_cosine),
            Err(err) if err.code == TriageErrorCode::ConfigInvalid
        ));

        // Out-of-range cosine threshold
        let bad_cosine = RetrievalEnv {
            qdrant_url: Some("http://127.0.0.1:6334".to_string()),
            bge_model_path: Some("/nonexistent/model.onnx".to_string()),
            bge_tokenizer_dir: Some("/nonexistent".to_string()),
            min_dense_cosine: Some("1.5".to_string()),
            ..RetrievalEnv::default()
        };
        assert!(matches!(
            build_retrieval_stack_from(&bad_cosine),
            Err(err) if err.code == TriageErrorCode::ConfigInvalid
        ));

        let bad_lexical_floor = RetrievalEnv {
            qdrant_url: Some("http://127.0.0.1:6334".to_string()),
            bge_model_path: Some("/nonexistent/model.onnx".to_string()),
            bge_tokenizer_dir: Some("/nonexistent".to_string()),
            min_lexical_floor_cosine: Some("-0.1".to_string()),
            ..RetrievalEnv::default()
        };
        assert!(matches!(
            build_retrieval_stack_from(&bad_lexical_floor),
            Err(err) if err.code == TriageErrorCode::ConfigInvalid
        ));

        // Valid min_rerank_score + cosine overrides pass validation and fail closed on missing BGE model
        let missing_bge = RetrievalEnv {
            qdrant_url: Some("http://127.0.0.1:6334".to_string()),
            qdrant_api_key: Some("local-key".to_string()),
            bge_model_path: Some("/nonexistent/model.onnx".to_string()),
            bge_tokenizer_dir: Some("/nonexistent".to_string()),
            min_rerank_score: Some("0.35".to_string()),
            min_dense_cosine: Some("0.38".to_string()),
            min_lexical_floor_cosine: Some("0.30".to_string()),
            ..RetrievalEnv::default()
        };
        let err = build_retrieval_stack_from(&missing_bge)
            .err()
            .expect("missing bge model");
        assert_eq!(err.code, TriageErrorCode::ConfigInvalid);
        assert!(err.message.contains("BGE-M3"));

        // Inverted cosine thresholds (lexical floor > dense) must be rejected
        let inverted_cosine = RetrievalEnv {
            qdrant_url: Some("http://127.0.0.1:6334".to_string()),
            bge_model_path: Some("/nonexistent/model.onnx".to_string()),
            bge_tokenizer_dir: Some("/nonexistent".to_string()),
            min_dense_cosine: Some("0.35".to_string()),
            min_lexical_floor_cosine: Some("0.45".to_string()),
            ..RetrievalEnv::default()
        };
        let inv_err = build_retrieval_stack_from(&inverted_cosine)
            .err()
            .expect("inverted cosine must fail");
        assert_eq!(inv_err.code, TriageErrorCode::ConfigInvalid);
        assert!(inv_err.message.contains("TRIAGE_MIN_LEXICAL_FLOOR_COSINE"));

        // Process env helpers & version store with api key
        let _ = super::ModelEnv::from_process_env();
        let _ = RetrievalEnv::from_process_env();
        assert!(super::build_qdrant_version_store_from(
            Some("http://127.0.0.1:6334"),
            Some("local-key".to_string())
        )
        .is_ok());
    }

    #[tokio::test]
    async fn noop_dense_embedder_reports_dimensions_and_rejects_embed() {
        use sop_memory_rag::{DenseEmbedder, SopMemoryErrorCode};
        let embedder = super::NoopDenseEmbedder;
        assert_eq!(embedder.dimension(), sop_memory_rag::DEFAULT_BGE_M3_DIM);
        assert_eq!(
            embedder.max_length(),
            sop_memory_rag::MAX_MODEL_CONTEXT_LENGTH
        );
        let err = embedder
            .embed(&["hello".to_string()])
            .await
            .expect_err("noop embedder must fail");
        assert_eq!(err.code, SopMemoryErrorCode::ModelLoadFailed);
    }

    #[test]
    fn resolve_memory_thresholds_scales_domain_pack_and_rejects_inverted_floors() {
        let (d, l, dp_d, dp_l) = super::resolve_memory_thresholds(None, None).expect("defaults");
        assert!((d - 0.55).abs() < 1e-6);
        assert!((l - 0.45).abs() < 1e-6);
        assert!((dp_d - 0.68).abs() < 1e-6);
        assert!((dp_l - 0.60).abs() < 1e-6);

        // Lowering min_dense_cosine by 0.17 (0.55 -> 0.38) shifts DomainPack down by 0.17
        let (d, l, dp_d, dp_l) =
            super::resolve_memory_thresholds(Some(0.38), Some(0.30)).expect("lowered");
        assert!((d - 0.38).abs() < 1e-6);
        assert!((l - 0.30).abs() < 1e-6);
        assert!((dp_d - 0.51).abs() < 1e-6);
        assert!((dp_l - 0.43).abs() < 1e-6);

        // Raising min_dense_cosine above 0.68 clamps DomainPack >= base
        let (d, l, dp_d, dp_l) =
            super::resolve_memory_thresholds(Some(0.75), Some(0.65)).expect("raised");
        assert!((d - 0.75).abs() < 1e-6);
        assert!((l - 0.65).abs() < 1e-6);
        assert!((dp_d - 0.75).abs() < 1e-6);
        assert!((dp_l - 0.65).abs() < 1e-6);

        // Lexical floor > dense must fail
        let err = super::resolve_memory_thresholds(Some(0.40), Some(0.45))
            .expect_err("inverted thresholds");
        assert_eq!(err.code, TriageErrorCode::ConfigInvalid);
    }
}
