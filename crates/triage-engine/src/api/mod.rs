//! Axum wiring and the production bootstrap for the Module #3 HTTP API.

pub mod handlers;
pub mod models;
pub mod router;
pub mod sse;
pub mod state;

use std::sync::Arc;

use axum::Router;
use sop_memory_rag::{
    HybridRetriever, LocalBgem3Config, LocalBgem3Embedder, NoopReranker, QdrantGrpcTransport,
    SopMemoryConfig, SopRetriever,
};
use tokio::net::TcpListener;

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
    let audit: Arc<dyn AuditSink> = Arc::new(ChainedAuditSink::new(Arc::new(
        PostgresAuditStore::new(pool),
    )));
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
    let retriever = build_retriever()?;
    let state = ApiState::new(app_state, config.assets_root.clone())
        .with_dependencies(documents, assets, gaps)
        .with_sessions(sessions)
        .with_retrieval(retriever, Arc::new(state::NoopVectorStore))
        .with_auth_service(auth_service)
        .with_database(database);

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
    let _ = tokio::signal::ctrl_c().await;
}

/// Qdrant + local BGE-M3 when the three env vars are present; the offline static retriever
/// otherwise, so tests and laptops never need model files.
fn build_retriever() -> Result<Arc<dyn SopRetriever>, TriageError> {
    let qdrant_url = std::env::var(QDRANT_URL_ENV).ok();
    let model_path = std::env::var(BGE_MODEL_PATH_ENV).ok();
    let tokenizer_dir = std::env::var(BGE_TOKENIZER_DIR_ENV).ok();
    match (qdrant_url, model_path, tokenizer_dir) {
        (Some(url), Some(model), Some(tokenizer)) => {
            let memory_config = SopMemoryConfig {
                qdrant_url: url,
                ..SopMemoryConfig::default()
            };
            let transport = QdrantGrpcTransport::connect(&memory_config).map_err(|_| {
                TriageError::new(
                    TriageErrorCode::ConfigInvalid,
                    "failed to configure the Qdrant gRPC transport",
                )
            })?;
            let embedder = LocalBgem3Embedder::try_new(LocalBgem3Config::new(
                std::path::PathBuf::from(model),
                std::path::PathBuf::from(tokenizer),
            ))
            .map_err(|_| {
                TriageError::new(
                    TriageErrorCode::ConfigInvalid,
                    "failed to load the local BGE-M3 model",
                )
            })?;
            let retriever = HybridRetriever::new(
                memory_config,
                Arc::new(transport),
                Arc::new(embedder),
                Arc::new(NoopReranker),
            )
            .map_err(|_| {
                TriageError::new(
                    TriageErrorCode::ConfigInvalid,
                    "failed to build the hybrid retriever",
                )
            })?;
            Ok(Arc::new(retriever))
        }
        _ => Ok(Arc::new(StaticRetriever::default())),
    }
}

/// The router is exposed for tests and for embedding the API in another process.
pub fn build_router(state: ApiState) -> Router {
    router(state)
}
