//! Scheduled self-hosted non-DB knowledge automation daemon (`F8-self-hosted-automation`).
//!
//! Runs `sop_freshness_audit`, `knowledge_consistency_sync`, and `periodic_triage_report_draft`
//! on a schedule or `--once`, queuing drafts in PostgreSQL `automation_approvals` for human
//! Admin review. Strictly Zero Direct DB / Zero Prod Execution (ADR-002).

use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use chrono::Utc;
use clap::Parser;
use triage_engine::automation::{
    AutomationService, AutomationWorkflowKind, SqlxAutomationRepository, TriggerSource,
    TriggerWorkflowInput, DEFAULT_STALE_DAYS, MAX_STALE_DAYS, MIN_STALE_DAYS,
};
use triage_engine::db::pool::{DEFAULT_ACQUIRE_TIMEOUT_MS, DEFAULT_MAX_CONNECTIONS};
use triage_engine::memory::{
    GraphitiSidecarClient, SqlxTemporalMemoryRepository, TemporalMemoryService,
};
use triage_engine::{
    AuditSink, ChainedAuditSink, Database, PostgresAuditStore, SqlxDocumentRepository,
    SqlxGapRepository, SqlxHermesRepository, TriageConfig, TriageError, TriageErrorCode,
};

#[derive(Debug, Parser)]
#[command(
    name = "triage-automation",
    about = "Self-hosted on-prem non-DB knowledge automation daemon (Phase 3 / ADR-002)"
)]
struct Cli {
    /// Workflow to run: sop_freshness_audit | knowledge_consistency_sync | periodic_triage_report_draft | all
    #[arg(long, default_value = "all")]
    workflow: String,
    /// Run a single cycle and exit (0 on success, 1 on failure).
    #[arg(long, default_value_t = false)]
    once: bool,
    /// Daemon sleep interval in seconds (>= 300).
    #[arg(long, default_value_t = 3600)]
    interval_secs: u64,
    /// Stale threshold in days for sop_freshness_audit (1..=3650).
    #[arg(long, default_value_t = DEFAULT_STALE_DAYS)]
    stale_days: u32,
}

fn resolve_workflows(raw: &str) -> Result<Vec<AutomationWorkflowKind>, TriageError> {
    if raw.trim() == "all" {
        Ok(vec![
            AutomationWorkflowKind::SopFreshnessAudit,
            AutomationWorkflowKind::KnowledgeConsistencySync,
            AutomationWorkflowKind::PeriodicTriageReportDraft,
        ])
    } else {
        Ok(vec![AutomationWorkflowKind::parse_str(raw.trim())?])
    }
}

async fn run(cli: Cli) -> Result<(), TriageError> {
    if !cli.once && cli.interval_secs < 300 {
        return Err(TriageError::new(
            TriageErrorCode::ConfigInvalid,
            "--interval-secs must be >= 300",
        ));
    }
    if !(MIN_STALE_DAYS..=MAX_STALE_DAYS).contains(&cli.stale_days) {
        return Err(TriageError::new(
            TriageErrorCode::ConfigInvalid,
            format!("--stale-days must be within {MIN_STALE_DAYS}..={MAX_STALE_DAYS}"),
        ));
    }
    let workflows = resolve_workflows(&cli.workflow)?;
    let config = TriageConfig::from_process_env()?;
    let database = Database::connect(
        &config.database_url,
        DEFAULT_MAX_CONNECTIONS,
        DEFAULT_ACQUIRE_TIMEOUT_MS,
    )
    .await?;
    database.migrate().await?;
    let pool = database.pool().clone();

    let documents = Arc::new(SqlxDocumentRepository::new(pool.clone()));
    let gaps = Arc::new(SqlxGapRepository::new(pool.clone()));
    let hermes = Arc::new(SqlxHermesRepository::new(pool.clone()));
    let automation_repo = Arc::new(SqlxAutomationRepository::new(pool.clone()));
    let temporal_repo = Arc::new(SqlxTemporalMemoryRepository::new(pool.clone()));
    let audit: Arc<dyn AuditSink> = Arc::new(ChainedAuditSink::new(Arc::new(
        PostgresAuditStore::new(pool),
    )));
    let sidecar = match config.graphiti.to_sidecar_config() {
        Some(sc) => Some(Arc::new(GraphitiSidecarClient::new(sc)?)),
        None => None,
    };
    let temporal_memory = Arc::new(TemporalMemoryService::new(
        temporal_repo,
        audit.clone(),
        sidecar,
    ));
    let (_retriever, vector_store) = triage_engine::api::build_retrieval_stack()?;

    let service = AutomationService::new(
        automation_repo,
        documents,
        gaps,
        hermes,
        vector_store,
        temporal_memory,
        audit,
    );

    loop {
        for &kind in &workflows {
            let outcome = service
                .run_workflow(TriggerWorkflowInput {
                    workflow_kind: kind,
                    trigger_source: TriggerSource::ScheduledDaemon,
                    triggered_by: None,
                    stale_days: Some(cli.stale_days),
                    request_id: None,
                    now: Utc::now(),
                })
                .await?;
            tracing::info!(
                run_id = %outcome.run.run_id,
                workflow = kind.as_str(),
                scanned = outcome.run.items_scanned,
                findings = outcome.run.findings_count,
                queued_approval = outcome.approval.is_some(),
                "triage-automation workflow completed"
            );
        }
        if cli.once {
            return Ok(());
        }
        tokio::select! {
            _ = tokio::time::sleep(Duration::from_secs(cli.interval_secs)) => {}
            _ = shutdown_signal() => {
                tracing::info!("received shutdown signal, exiting triage-automation");
                return Ok(());
            }
        }
    }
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

#[tokio::main]
async fn main() -> ExitCode {
    let cli = Cli::parse();
    match run(cli).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("triage-automation error: {err}");
            ExitCode::FAILURE
        }
    }
}
