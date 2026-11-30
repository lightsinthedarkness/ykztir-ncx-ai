//! PostgreSQL pool and migration runner (spec §4.1).

use sqlx::postgres::PgPoolOptions;
use sqlx::PgPool;

use crate::db::map_db_error;
use crate::error::{TriageError, TriageErrorCode};
use crate::MIGRATOR;

pub const DEFAULT_MAX_CONNECTIONS: u32 = 8;
pub const MAX_MAX_CONNECTIONS: u32 = 64;
pub const DEFAULT_ACQUIRE_TIMEOUT_MS: u64 = 5_000;

#[derive(Clone)]
pub struct Database {
    pool: PgPool,
}

/// Never prints the connection string.
impl std::fmt::Debug for Database {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Database")
            .field("pool", &"<redacted>")
            .finish()
    }
}

impl Database {
    pub async fn connect(
        database_url: &str,
        max_connections: u32,
        acquire_timeout_ms: u64,
    ) -> Result<Self, TriageError> {
        if database_url.trim().is_empty() || !database_url.starts_with("postgres") {
            return Err(TriageError::new(
                TriageErrorCode::ConfigInvalid,
                "database_url must be a postgres:// URL",
            ));
        }
        if max_connections == 0 || max_connections > MAX_MAX_CONNECTIONS {
            return Err(TriageError::new(
                TriageErrorCode::ConfigInvalid,
                format!("max_connections must be within 1..={MAX_MAX_CONNECTIONS}"),
            ));
        }
        let pool = PgPoolOptions::new()
            .max_connections(max_connections)
            .acquire_timeout(std::time::Duration::from_millis(acquire_timeout_ms))
            .connect(database_url)
            .await
            .map_err(|err| map_db_error("connect database", err))?;
        Ok(Self { pool })
    }

    /// Runs the embedded migrations (idempotent; `sqlx` records applied versions).
    pub async fn migrate(&self) -> Result<(), TriageError> {
        MIGRATOR.run(&self.pool).await.map_err(|err| {
            TriageError::new(
                TriageErrorCode::Internal,
                format!("run migrations failed: {err}"),
            )
        })
    }

    pub fn pool(&self) -> &PgPool {
        &self.pool
    }

    pub async fn health_check(&self) -> Result<(), TriageError> {
        sqlx::query("SELECT 1")
            .execute(&self.pool)
            .await
            .map(|_| ())
            .map_err(|err| map_db_error("database health check", err))
    }
}
