//! PostgreSQL pool and migration runner (spec §4.1).

use sqlx::postgres::PgPoolOptions;
use sqlx::{Executor, PgPool, Row};

use crate::db::map_db_error;
use crate::error::{TriageError, TriageErrorCode};
use crate::MIGRATOR;

pub const DEFAULT_MAX_CONNECTIONS: u32 = 8;
pub const MAX_MAX_CONNECTIONS: u32 = 64;
pub const DEFAULT_ACQUIRE_TIMEOUT_MS: u64 = 5_000;
pub const DEFAULT_STATEMENT_TIMEOUT_SQL: &str = "SET statement_timeout = '30s'";

fn env_skip_migrations() -> bool {
    std::env::var("TRIAGE_SKIP_MIGRATIONS")
        .ok()
        .is_some_and(|v| {
            matches!(
                v.trim().to_ascii_lowercase().as_str(),
                "1" | "true" | "yes" | "on"
            )
        })
}

fn env_max_connections(default_max: u32) -> Result<u32, TriageError> {
    match std::env::var("TRIAGE_DB_MAX_CONNECTIONS") {
        Ok(raw) if !raw.trim().is_empty() => {
            let parsed = raw.trim().parse::<u32>().map_err(|_| {
                TriageError::new(
                    TriageErrorCode::ConfigInvalid,
                    "TRIAGE_DB_MAX_CONNECTIONS must be an integer within 1..=64",
                )
            })?;
            if parsed == 0 || parsed > MAX_MAX_CONNECTIONS {
                return Err(TriageError::new(
                    TriageErrorCode::ConfigInvalid,
                    format!("TRIAGE_DB_MAX_CONNECTIONS must be within 1..={MAX_MAX_CONNECTIONS}"),
                ));
            }
            Ok(parsed)
        }
        _ => Ok(default_max),
    }
}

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
        let effective_max = env_max_connections(max_connections)?;
        let pool = PgPoolOptions::new()
            .max_connections(effective_max)
            .acquire_timeout(std::time::Duration::from_millis(acquire_timeout_ms))
            .after_connect(|conn, _meta| {
                Box::pin(async move {
                    conn.execute(DEFAULT_STATEMENT_TIMEOUT_SQL).await?;
                    Ok(())
                })
            })
            .connect(database_url)
            .await
            .map_err(|err| map_db_error("connect database", err))?;
        Ok(Self { pool })
    }

    /// Runs the embedded migrations unconditionally (used by `--migrate-only` and tests).
    pub async fn run_migrations(&self) -> Result<(), TriageError> {
        MIGRATOR.run(&self.pool).await.map_err(|err| {
            TriageError::new(
                TriageErrorCode::Internal,
                format!("run migrations failed: {err}"),
            )
        })
    }

    /// Runs the embedded migrations unless `TRIAGE_SKIP_MIGRATIONS=true` is set for a
    /// least-privilege runtime DB role (`triage_app`), in which case it fails closed unless
    /// every embedded migration version is already recorded in `_sqlx_migrations`.
    pub async fn migrate(&self) -> Result<(), TriageError> {
        if env_skip_migrations() {
            let expected_max = MIGRATOR.iter().map(|m| m.version).max().unwrap_or(0);
            let row = sqlx::query(
                "SELECT COALESCE(MAX(version), 0) AS max_ver FROM _sqlx_migrations WHERE success = TRUE",
            )
            .fetch_one(&self.pool)
            .await
            .map_err(|err| {
                TriageError::new(
                    TriageErrorCode::Internal,
                    format!("verify applied migrations failed (run `triage-api --migrate-only` first): {err}"),
                )
            })?;
            let applied_max: i64 = row.get("max_ver");
            if applied_max < expected_max {
                return Err(TriageError::new(
                    TriageErrorCode::ConfigInvalid,
                    format!(
                        "database schema version {applied_max} is behind required {expected_max}; run `triage-api --migrate-only` as owner role first"
                    ),
                ));
            }
            return Ok(());
        }
        self.run_migrations().await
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
