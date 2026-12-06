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
    AuditSink, AutomationConfig, ChainedAuditSink, Database, DurableJobKind, DurableJobRepository,
    EnqueueJobInput, PostgresAuditStore, SqlxDocumentRepository, SqlxDurableJobRepository,
    SqlxGapRepository, SqlxHermesRepository, TriageError, TriageErrorCode, DEFAULT_JOB_LEASE_SECS,
    DEFAULT_JOB_MAX_ATTEMPTS, MAX_JOBS_PER_CYCLE,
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
    /// Daemon schedule bucket interval in seconds (>= 300).
    #[arg(long, default_value_t = 3600)]
    interval_secs: u64,
    /// Queue poll interval in seconds (5..=300) for fast retry and manual requeue pickup.
    #[arg(long, default_value_t = 15)]
    poll_secs: u64,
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

fn workflow_to_job_kind(kind: AutomationWorkflowKind) -> DurableJobKind {
    match kind {
        AutomationWorkflowKind::SopFreshnessAudit => DurableJobKind::SopFreshnessAudit,
        AutomationWorkflowKind::KnowledgeConsistencySync => {
            DurableJobKind::KnowledgeConsistencySync
        }
        AutomationWorkflowKind::PeriodicTriageReportDraft => {
            DurableJobKind::PeriodicTriageReportDraft
        }
    }
}

fn job_kind_to_workflow(kind: DurableJobKind) -> Option<AutomationWorkflowKind> {
    match kind {
        DurableJobKind::SopFreshnessAudit => Some(AutomationWorkflowKind::SopFreshnessAudit),
        DurableJobKind::KnowledgeConsistencySync => {
            Some(AutomationWorkflowKind::KnowledgeConsistencySync)
        }
        DurableJobKind::PeriodicTriageReportDraft => {
            Some(AutomationWorkflowKind::PeriodicTriageReportDraft)
        }
        DurableJobKind::HermesEvalCycle => None,
    }
}

fn validated_stale_days_from_payload(payload: &serde_json::Value, fallback: u32) -> u32 {
    payload
        .get("stale_days")
        .and_then(|v| v.as_u64())
        .and_then(|v| u32::try_from(v).ok())
        .filter(|v| (MIN_STALE_DAYS..=MAX_STALE_DAYS).contains(v))
        .unwrap_or(fallback)
}

async fn run(cli: Cli) -> Result<(), TriageError> {
    if !cli.once && cli.interval_secs < 300 {
        return Err(TriageError::new(
            TriageErrorCode::ConfigInvalid,
            "--interval-secs must be >= 300",
        ));
    }
    if !(5..=300).contains(&cli.poll_secs) {
        return Err(TriageError::new(
            TriageErrorCode::ConfigInvalid,
            "--poll-secs must be within 5..=300",
        ));
    }
    if !(MIN_STALE_DAYS..=MAX_STALE_DAYS).contains(&cli.stale_days) {
        return Err(TriageError::new(
            TriageErrorCode::ConfigInvalid,
            format!("--stale-days must be within {MIN_STALE_DAYS}..={MAX_STALE_DAYS}"),
        ));
    }
    let workflows = resolve_workflows(&cli.workflow)?;
    let config = AutomationConfig::from_process_env()?;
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
    let job_repo = SqlxDurableJobRepository::new(pool.clone());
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
    let vector_store = triage_engine::api::build_qdrant_version_store()?;

    let service = AutomationService::new(
        automation_repo,
        documents,
        gaps,
        hermes,
        vector_store,
        temporal_memory,
        audit,
    );

    let worker_id = format!(
        "triage-automation:{}:{}",
        std::process::id(),
        &uuid::Uuid::new_v4().simple().to_string()[..8]
    );
    let allowed_kinds: Vec<DurableJobKind> = workflows
        .iter()
        .copied()
        .map(workflow_to_job_kind)
        .collect();
    let bucket_secs = i64::try_from(cli.interval_secs.max(1)).unwrap_or(3600);

    loop {
        let cycle_now = Utc::now();
        let bucket = cycle_now.timestamp() / bucket_secs;
        for &kind in &workflows {
            let job_kind = workflow_to_job_kind(kind);
            let idempotency_key = format!("{}:{bucket}", job_kind.as_str());
            if job_repo
                .has_completed_key(job_kind, &idempotency_key)
                .await?
            {
                continue;
            }
            let _ = job_repo
                .enqueue(EnqueueJobInput {
                    job_kind,
                    idempotency_key,
                    payload: serde_json::json!({ "stale_days": cli.stale_days }),
                    priority: 0,
                    max_attempts: DEFAULT_JOB_MAX_ATTEMPTS,
                    run_after: cycle_now,
                    now: cycle_now,
                })
                .await?;
        }

        for _ in 0..MAX_JOBS_PER_CYCLE {
            let Some(claimed) = job_repo
                .claim_next(
                    &worker_id,
                    &allowed_kinds,
                    DEFAULT_JOB_LEASE_SECS,
                    Utc::now(),
                )
                .await?
            else {
                break;
            };
            let Some(wf_kind) = job_kind_to_workflow(claimed.job_kind) else {
                let _ = job_repo
                    .fail(
                        claimed.job_id,
                        &worker_id,
                        claimed.attempts,
                        "INVALID_JOB_KIND",
                        Utc::now(),
                    )
                    .await;
                continue;
            };
            let stale_days = validated_stale_days_from_payload(&claimed.payload, cli.stale_days);
            match service
                .run_workflow(TriggerWorkflowInput {
                    workflow_kind: wf_kind,
                    trigger_source: TriggerSource::ScheduledDaemon,
                    triggered_by: None,
                    stale_days: Some(stale_days),
                    request_id: None,
                    now: Utc::now(),
                })
                .await
            {
                Ok(outcome) => {
                    let completed = job_repo
                        .complete(claimed.job_id, &worker_id, claimed.attempts, Utc::now())
                        .await?;
                    if completed {
                        tracing::info!(
                            job_id = %claimed.job_id,
                            run_id = %outcome.run.run_id,
                            workflow = wf_kind.as_str(),
                            scanned = outcome.run.items_scanned,
                            findings = outcome.run.findings_count,
                            queued_approval = outcome.approval.is_some(),
                            "triage-automation durable job completed"
                        );
                    } else {
                        tracing::warn!(
                            job_id = %claimed.job_id,
                            workflow = wf_kind.as_str(),
                            attempt = claimed.attempts,
                            "triage-automation lease lost before complete fence"
                        );
                    }
                }
                Err(err) => {
                    let _ = job_repo
                        .fail(
                            claimed.job_id,
                            &worker_id,
                            claimed.attempts,
                            err.code.as_str(),
                            Utc::now(),
                        )
                        .await;
                    if cli.once {
                        return Err(err);
                    }
                    tracing::warn!(
                        job_id = %claimed.job_id,
                        workflow = wf_kind.as_str(),
                        code = err.code.as_str(),
                        "triage-automation durable job failed; scheduled for retry or dead-letter"
                    );
                }
            }
        }
        if cli.once {
            return Ok(());
        }
        tokio::select! {
            _ = tokio::time::sleep(Duration::from_secs(cli.poll_secs)) => {}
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
    triage_engine::init_logging();
    let cli = Cli::parse();
    match run(cli).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("triage-automation error: {err}");
            ExitCode::FAILURE
        }
    }
}
