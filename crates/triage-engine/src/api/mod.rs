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
    HybridRetriever, LocalBgem3Config, LocalBgem3Embedder, NoopReranker, QdrantGrpcTransport,
    QdrantSopStore, SopMemoryConfig, SopRetriever, SopVectorStore,
};
use tokio::net::TcpListener;

use crate::agent::provider::{LocalModelClient, OpenAiCompatConfig, TriageModelClient};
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
use crate::db::repositories::gaps::SqlxGapRepository;
use crate::db::repositories::refresh_tokens::SqlxRefreshTokenRepository;
use crate::db::repositories::sessions::SqlxSessionRepository;
use crate::db::repositories::users::SqlxUserRepository;
use crate::error::{TriageError, TriageErrorCode};
use crate::retrieval::StaticRetriever;
use crate::telemetry::{init_telemetry, TelemetryConfig};

pub use router::router;
pub use state::ApiState;

pub const QDRANT_URL_ENV: &str = "TRIAGE_QDRANT_URL";
pub const BGE_MODEL_PATH_ENV: &str = "TRIAGE_BGE_MODEL_PATH";
pub const BGE_TOKENIZER_DIR_ENV: &str = "TRIAGE_BGE_TOKENIZER_DIR";
pub const MODEL_BASE_URL_ENV: &str = "TRIAGE_MODEL_BASE_URL";
pub const MODEL_NAME_ENV: &str = "TRIAGE_MODEL_NAME";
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
    let audit_store = Arc::new(PostgresAuditStore::new(pool));
    let audit: Arc<dyn AuditSink> = Arc::new(ChainedAuditSink::new(audit_store.clone()));
    let audit_reader: Arc<dyn AuditStore> = audit_store;
    let jwt = Arc::new(JwtSigner::new(JwtConfig::from_triage_config(&config))?);
    let limiter = Arc::new(RateLimiter::new());
    let auth_service = Arc::new(AuthService::new(
        users.clone(),
        refresh_tokens,
        jwt.clone(),
        audit.clone(),
        limiter.clone(),
        AuthServiceConfig::from_triage_config(&config),
    )?);
    let app_state = AppState::new(jwt, users, limiter, config.rate_limit.clone(), audit);
    let (retriever, vector_store) = build_retrieval_stack()?;
    let mut state = ApiState::new(app_state, config.assets_root.clone())
        .with_dependencies(documents, assets, gaps)
        .with_sessions(sessions)
        .with_retrieval(retriever, vector_store)
        .with_auth_service(auth_service)
        .with_audit_store(audit_reader)
        .with_database(database)
        .with_portal_static_dir(config.portal_static_dir.clone())
        .with_telemetry_active(telemetry.is_active());
    if let Some(model) = build_model(&config)? {
        state = state.with_model(model);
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

/// Builds the optional triage model. Offline tests leave the env unset and keep the
/// deterministic state-machine reply.
fn build_model(config: &TriageConfig) -> Result<Option<Arc<dyn TriageModelClient>>, TriageError> {
    let Some(base_url) = std::env::var(MODEL_BASE_URL_ENV)
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
    else {
        return Ok(None);
    };
    let model_name = std::env::var(MODEL_NAME_ENV)
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| DEFAULT_MODEL_NAME.to_string());
    let client =
        LocalModelClient::new(OpenAiCompatConfig::new(base_url, model_name), &config.http)?;
    Ok(Some(Arc::new(client)))
}

fn env_nonempty(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

/// Qdrant + local BGE-M3 when all three env vars are present. A partial set is a hard
/// `CONFIG_INVALID`: silently serving a fake empty index would make `/readyz` lie and turn
/// ingest/archive/consistency into no-ops.
pub(crate) type RetrievalStack = (Arc<dyn SopRetriever>, Arc<dyn SopVectorStore>);

pub(crate) fn build_retrieval_stack() -> Result<RetrievalStack, TriageError> {
    let qdrant_url = env_nonempty(QDRANT_URL_ENV);
    let model_path = env_nonempty(BGE_MODEL_PATH_ENV);
    let tokenizer_dir = env_nonempty(BGE_TOKENIZER_DIR_ENV);
    let configured = [&qdrant_url, &model_path, &tokenizer_dir]
        .iter()
        .filter(|value| value.is_some())
        .count();
    if configured == 0 {
        return Ok((
            Arc::new(StaticRetriever::default()),
            Arc::new(state::NoopVectorStore),
        ));
    }
    let (Some(url), Some(model), Some(tokenizer)) = (qdrant_url, model_path, tokenizer_dir) else {
        return Err(TriageError::new(
            TriageErrorCode::ConfigInvalid,
            "TRIAGE_QDRANT_URL, TRIAGE_BGE_MODEL_PATH and TRIAGE_BGE_TOKENIZER_DIR must be set together",
        ));
    };
    let memory_config = SopMemoryConfig {
        qdrant_url: url,
        ..SopMemoryConfig::default()
    };
    let transport = Arc::new(QdrantGrpcTransport::connect(&memory_config).map_err(|_| {
        TriageError::new(
            TriageErrorCode::ConfigInvalid,
            "failed to configure the Qdrant gRPC transport",
        )
    })?);
    let embedder = Arc::new(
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
    let retriever = HybridRetriever::new(
        memory_config.clone(),
        transport.clone(),
        embedder.clone(),
        Arc::new(NoopReranker),
    )
    .map_err(|_| {
        TriageError::new(
            TriageErrorCode::ConfigInvalid,
            "failed to build the hybrid retriever",
        )
    })?;
    let store = QdrantSopStore::new(memory_config, transport, embedder).map_err(|_| {
        TriageError::new(
            TriageErrorCode::ConfigInvalid,
            "failed to build the Qdrant vector store",
        )
    })?;
    Ok((Arc::new(retriever), Arc::new(store)))
}

/// The router is exposed for tests and for embedding the API in another process.
pub fn build_router(state: ApiState) -> Router {
    router(state)
}
