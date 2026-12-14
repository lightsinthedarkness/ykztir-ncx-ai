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
use triage_engine::api::RetrievalStack;
use triage_engine::automation::{
    AutomationService, AutomationWorkflowKind, SqlxAutomationRepository, TriggerSource,
    TriggerWorkflowInput, DEFAULT_STALE_DAYS, MAX_STALE_DAYS, MIN_STALE_DAYS,
};
use triage_engine::db::pool::{DEFAULT_ACQUIRE_TIMEOUT_MS, DEFAULT_MAX_CONNECTIONS};
use triage_engine::kanban::{run_auto_triage_tick, CardInvestigationDeps};
use triage_engine::memory::{
    GraphitiSidecarClient, SqlxTemporalMemoryRepository, TemporalMemoryService,
};
use triage_engine::{
    AuditSink, AutomationConfig, ChainedAuditSink, Database, DurableJobKind, DurableJobRepository,
    DurableJobStatus, EnqueueJobInput, KanbanService, OutboundClientConfig, PostgresAuditStore,
    SqlxDocumentRepository, SqlxDurableJobRepository, SqlxGapRepository, SqlxHermesRepository,
    SqlxKanbanRepository, SqlxWorkflowRepository, StaticRetriever, TriageError, TriageErrorCode,
    TriggerWorkflowRunInput, WorkflowRunStatus, WorkflowService, WorkflowTriggerSource,
    DEFAULT_JOB_LEASE_SECS, DEFAULT_JOB_MAX_ATTEMPTS, MAX_JOBS_PER_CYCLE,
};

#[derive(Debug, Parser)]
#[command(
    name = "triage-automation",
    about = "Self-hosted on-prem non-DB knowledge automation daemon (Phase 3 / ADR-002)"
)]
struct Cli {
    /// Workflow to run: sop_freshness_audit | knowledge_consistency_sync | periodic_triage_report_draft | workflow_run | all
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

fn resolve_workflows(raw: &str) -> Result<(Vec<AutomationWorkflowKind>, bool), TriageError> {
    match raw.trim() {
        "all" => Ok((
            vec![
                AutomationWorkflowKind::SopFreshnessAudit,
                AutomationWorkflowKind::KnowledgeConsistencySync,
                AutomationWorkflowKind::PeriodicTriageReportDraft,
            ],
            true,
        )),
        "workflow_run" => Ok((Vec::new(), true)),
        other => Ok((vec![AutomationWorkflowKind::parse_str(other)?], false)),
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
        DurableJobKind::HermesEvalCycle | DurableJobKind::WorkflowRun => None,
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

fn has_full_retrieval_env(
    qdrant_url: Option<&str>,
    bge_model_path: Option<&str>,
    bge_tokenizer_dir: Option<&str>,
) -> bool {
    [qdrant_url, bge_model_path, bge_tokenizer_dir]
        .into_iter()
        .all(|v| v.is_some_and(|s| !s.trim().is_empty()))
}

fn build_daemon_retrieval_and_store() -> Result<RetrievalStack, TriageError> {
    let qdrant = std::env::var(triage_engine::api::QDRANT_URL_ENV).ok();
    let bge_model = std::env::var(triage_engine::api::BGE_MODEL_PATH_ENV).ok();
    let bge_tok = std::env::var(triage_engine::api::BGE_TOKENIZER_DIR_ENV).ok();
    if has_full_retrieval_env(qdrant.as_deref(), bge_model.as_deref(), bge_tok.as_deref()) {
        triage_engine::api::build_retrieval_stack()
    } else {
        let store = triage_engine::api::build_qdrant_version_store()?;
        Ok((Arc::new(StaticRetriever::default()), store))
    }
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
    let (workflows, include_visual_workflows) = resolve_workflows(&cli.workflow)?;
    let webhook_allowlist = WorkflowService::webhook_allowlist_from_env()?;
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
    let kanban_repo = Arc::new(SqlxKanbanRepository::new(pool.clone()));
    let workflow_repo = Arc::new(SqlxWorkflowRepository::new(pool.clone()));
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
    let (retriever, vector_store) = build_daemon_retrieval_and_store()?;

    let service = Arc::new(AutomationService::new(
        automation_repo,
        documents,
        gaps,
        hermes,
        vector_store,
        temporal_memory.clone(),
        audit.clone(),
    ));
    let mut outbound_cfg = OutboundClientConfig::default();
    if let Ok(raw_ms) = std::env::var("TRIAGE_OUTBOUND_TIMEOUT_MS") {
        let trimmed = raw_ms.trim();
        if !trimmed.is_empty() {
            let parsed = trimmed.parse::<u64>().map_err(|_| {
                TriageError::new(
                    TriageErrorCode::ConfigInvalid,
                    "TRIAGE_OUTBOUND_TIMEOUT_MS must be an integer in 1000..=180000",
                )
            })?;
            outbound_cfg.timeout_ms = parsed;
            outbound_cfg.validate()?;
        }
    }
    let optional_model = triage_engine::api::build_model_with_http(
        &triage_engine::api::ModelEnv::from_process_env(),
        &outbound_cfg,
        audit.clone(),
    )?;
    let kanban_service = Arc::new(KanbanService::new(kanban_repo, audit.clone()));
    let workflow_service = Arc::new(
        WorkflowService::new(
            workflow_repo,
            service.clone(),
            kanban_service.clone(),
            optional_model.clone(),
            webhook_allowlist,
            audit,
        )
        .with_retriever(retriever.clone()),
    );
    let auto_triage_deps = CardInvestigationDeps {
        kanban: kanban_service.clone(),
        retriever,
        temporal_memory,
        model: optional_model,
        turn_timeout: Duration::from_millis(outbound_cfg.timeout_ms),
    };
    let resumer: Arc<dyn triage_engine::WorkflowResumer> = workflow_service.clone();
    kanban_service.set_workflow_resumer(Arc::downgrade(&resumer));

    let worker_id = format!(
        "triage-automation:{}:{}",
        std::process::id(),
        &uuid::Uuid::new_v4().simple().to_string()[..8]
    );
    let mut allowed_kinds: Vec<DurableJobKind> = workflows
        .iter()
        .copied()
        .map(workflow_to_job_kind)
        .collect();
    if include_visual_workflows {
        allowed_kinds.push(DurableJobKind::WorkflowRun);
    }
    let bucket_secs = i64::try_from(cli.interval_secs.max(1)).unwrap_or(3600);

    loop {
        let cycle_now = Utc::now();
        let bucket = cycle_now.timestamp() / bucket_secs;
        for &kind in &workflows {
            let job_kind = workflow_to_job_kind(kind);
            let idempotency_key = format!("{}:{bucket}", job_kind.as_str());
            if job_repo
                .has_terminal_key(job_kind, &idempotency_key)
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
        if include_visual_workflows {
            for wf in workflow_service.list_active_scheduled_workflows().await? {
                let wf_interval = i64::from(wf.schedule_interval_secs.unwrap_or(3600).max(300));
                let wf_bucket = cycle_now.timestamp() / wf_interval;
                let idempotency_key = format!("wf:{}:{wf_bucket}", wf.workflow_id);
                if job_repo
                    .has_terminal_key(DurableJobKind::WorkflowRun, &idempotency_key)
                    .await?
                {
                    continue;
                }
                let _ = job_repo
                    .enqueue(EnqueueJobInput {
                        job_kind: DurableJobKind::WorkflowRun,
                        idempotency_key,
                        payload: serde_json::json!({ "workflow_id": wf.workflow_id }),
                        priority: 0,
                        max_attempts: DEFAULT_JOB_MAX_ATTEMPTS,
                        run_after: cycle_now,
                        now: cycle_now,
                    })
                    .await?;
            }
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
            if claimed.job_kind == DurableJobKind::WorkflowRun {
                let wf_id_res = claimed
                    .payload
                    .get("workflow_id")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| {
                        TriageError::new(
                            TriageErrorCode::InvalidArgument,
                            "missing workflow_id in workflow_run payload",
                        )
                    })
                    .and_then(|raw| {
                        uuid::Uuid::parse_str(raw).map_err(|_| {
                            TriageError::new(
                                TriageErrorCode::InvalidArgument,
                                "invalid workflow_id UUID in workflow_run payload",
                            )
                        })
                    });
                let run_res = match wf_id_res {
                    Ok(workflow_id) => {
                        workflow_service
                            .trigger_run(TriggerWorkflowRunInput {
                                workflow_id,
                                trigger_source: WorkflowTriggerSource::ScheduledDaemon,
                                triggered_by: None,
                                durable_job_id: Some(claimed.job_id),
                                request_id: None,
                                now: Utc::now(),
                            })
                            .await
                    }
                    Err(err) => Err(err),
                };
                match run_res {
                    Ok(detail) if detail.run.status == WorkflowRunStatus::Failed => {
                        let code = detail
                            .run
                            .error_code
                            .as_deref()
                            .unwrap_or("WORKFLOW_FAILED");
                        let failed_row = job_repo
                            .fail(
                                claimed.job_id,
                                &worker_id,
                                claimed.attempts,
                                code,
                                Utc::now(),
                            )
                            .await;
                        if matches!(failed_row, Ok(Some(ref r)) if r.status == DurableJobStatus::DeadLetter)
                        {
                            let _ = workflow_service
                                .escalate_dead_letter_job(
                                    claimed.job_id,
                                    claimed.job_kind.as_str(),
                                    code,
                                    Utc::now(),
                                )
                                .await;
                        }
                        if cli.once {
                            return Err(TriageError::new(
                                TriageErrorCode::DependencyUnavailable,
                                format!("visual workflow run failed ({code})"),
                            ));
                        }
                    }
                    Ok(detail) => {
                        let _ = job_repo
                            .complete(claimed.job_id, &worker_id, claimed.attempts, Utc::now())
                            .await?;
                        tracing::info!(
                            job_id = %claimed.job_id,
                            run_id = %detail.run.run_id,
                            status = detail.run.status.as_str(),
                            "triage-automation visual workflow job completed"
                        );
                    }
                    Err(err) => {
                        let failed_row = job_repo
                            .fail(
                                claimed.job_id,
                                &worker_id,
                                claimed.attempts,
                                err.code.as_str(),
                                Utc::now(),
                            )
                            .await;
                        if matches!(failed_row, Ok(Some(ref r)) if r.status == DurableJobStatus::DeadLetter)
                        {
                            let _ = workflow_service
                                .escalate_dead_letter_job(
                                    claimed.job_id,
                                    claimed.job_kind.as_str(),
                                    err.code.as_str(),
                                    Utc::now(),
                                )
                                .await;
                        }
                        if cli.once {
                            return Err(err);
                        }
                    }
                }
                continue;
            }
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
                    let failed_row = job_repo
                        .fail(
                            claimed.job_id,
                            &worker_id,
                            claimed.attempts,
                            err.code.as_str(),
                            Utc::now(),
                        )
                        .await;
                    if matches!(failed_row, Ok(Some(ref r)) if r.status == DurableJobStatus::DeadLetter)
                    {
                        let _ = workflow_service
                            .escalate_dead_letter_job(
                                claimed.job_id,
                                claimed.job_kind.as_str(),
                                err.code.as_str(),
                                Utc::now(),
                            )
                            .await;
                    }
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
        if include_visual_workflows {
            match run_auto_triage_tick(&auto_triage_deps, Utc::now()).await {
                Ok(Some(outcome)) => {
                    tracing::info!(
                        card_id = %outcome.card.card_id,
                        citation_count = outcome.citation_count,
                        used_llm = outcome.used_llm,
                        retrieval_unavailable = outcome.retrieval_unavailable,
                        "triage-automation auto-triage investigated kanban card"
                    );
                }
                Ok(None) => {}
                Err(err) => {
                    if cli.once {
                        return Err(err);
                    }
                    tracing::warn!(
                        code = err.code.as_str(),
                        "triage-automation auto-triage pass failed"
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_workflows_and_job_kind_mappings_cover_all_variants() {
        let (all_wfs, include_visual) = resolve_workflows("all").expect("all");
        assert_eq!(all_wfs.len(), 3);
        assert!(include_visual);

        let (wf_only, include_visual) = resolve_workflows("workflow_run").expect("workflow_run");
        assert!(wf_only.is_empty());
        assert!(include_visual);

        let (single, include_visual) =
            resolve_workflows("sop_freshness_audit").expect("sop_freshness_audit");
        assert_eq!(single, vec![AutomationWorkflowKind::SopFreshnessAudit]);
        assert!(!include_visual);

        assert!(resolve_workflows("unknown_workflow").is_err());

        for kind in [
            AutomationWorkflowKind::SopFreshnessAudit,
            AutomationWorkflowKind::KnowledgeConsistencySync,
            AutomationWorkflowKind::PeriodicTriageReportDraft,
        ] {
            let jk = workflow_to_job_kind(kind);
            assert_eq!(job_kind_to_workflow(jk), Some(kind));
        }
        assert_eq!(job_kind_to_workflow(DurableJobKind::HermesEvalCycle), None);
        assert_eq!(job_kind_to_workflow(DurableJobKind::WorkflowRun), None);

        assert_eq!(
            validated_stale_days_from_payload(&serde_json::json!({"stale_days": 45}), 90),
            45
        );
        assert_eq!(
            validated_stale_days_from_payload(&serde_json::json!({"stale_days": 0}), 90),
            90
        );
        assert_eq!(
            validated_stale_days_from_payload(&serde_json::json!({"stale_days": 99999}), 90),
            90
        );
        assert_eq!(
            validated_stale_days_from_payload(&serde_json::json!({}), 90),
            90
        );

        assert!(has_full_retrieval_env(
            Some("http://127.0.0.1:6334"),
            Some("/models/bge.onnx"),
            Some("/models/tok"),
        ));
        assert!(!has_full_retrieval_env(
            Some("http://127.0.0.1:6334"),
            None,
            None,
        ));
        assert!(!has_full_retrieval_env(
            Some("http://127.0.0.1:6334"),
            Some("  "),
            Some("/models/tok"),
        ));
    }

    #[tokio::test]
    async fn run_rejects_invalid_cli_flags_before_db_connect() {
        let bad_interval = Cli {
            workflow: "all".to_string(),
            once: false,
            interval_secs: 60,
            poll_secs: 15,
            stale_days: DEFAULT_STALE_DAYS,
        };
        assert_eq!(
            run(bad_interval).await.unwrap_err().code,
            TriageErrorCode::ConfigInvalid
        );

        let bad_poll = Cli {
            workflow: "all".to_string(),
            once: true,
            interval_secs: 3600,
            poll_secs: 1,
            stale_days: DEFAULT_STALE_DAYS,
        };
        assert_eq!(
            run(bad_poll).await.unwrap_err().code,
            TriageErrorCode::ConfigInvalid
        );

        let bad_stale = Cli {
            workflow: "all".to_string(),
            once: true,
            interval_secs: 3600,
            poll_secs: 15,
            stale_days: 0,
        };
        assert_eq!(
            run(bad_stale).await.unwrap_err().code,
            TriageErrorCode::ConfigInvalid
        );

        let bad_workflow = Cli {
            workflow: "not_a_workflow".to_string(),
            once: true,
            interval_secs: 3600,
            poll_secs: 15,
            stale_days: DEFAULT_STALE_DAYS,
        };
        assert!(run(bad_workflow).await.is_err());
    }
}
