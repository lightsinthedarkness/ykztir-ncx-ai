//! `hermes-eval-daemon` — Loop 2 Continuous Auto-Evaluation & Skill Evolution CLI/Daemon
//! (100% Pure Rust, `--once` or `--interval-secs >= 60`, spec §7).

use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use chrono::{Duration as ChronoDuration, Utc};
use clap::Parser;
use hermes_eval::{
    HermesConfig, HermesPipeline, JevScoreEvaluator, LangfuseSourceConfig, LangfuseTraceSource,
    LlmSkillSynthesizer, LocalBranchPrSink, LocalJudgeConfig, LocalJudgeEvaluator,
    LocalSynthesizerConfig, PostgresTraceSource, SkillProposalEngine, SkillProposalSynthesizer,
    TraceSampler, TraceSource, MIN_INTERVAL_SECS,
};
use triage_engine::db::pool::{Database, DEFAULT_ACQUIRE_TIMEOUT_MS, DEFAULT_MAX_CONNECTIONS};
use triage_engine::{
    DurableJobKind, DurableJobRepository, EnqueueJobInput, JevClient, SqlxDurableJobRepository,
    SqlxHermesRepository, TriageError, TriageErrorCode, DEFAULT_JOB_MAX_ATTEMPTS,
    HERMES_JOB_LEASE_SECS, MAX_JOBS_PER_CYCLE,
};

#[derive(Debug, Parser)]
#[command(name = "hermes-eval-daemon", version)]
struct Cli {
    /// Run exactly one Loop 2 evaluation cycle and exit.
    #[arg(long, default_value_t = false)]
    once: bool,

    /// Periodic schedule bucket interval in seconds (minimum 60) when not using --once.
    #[arg(long, default_value_t = 300)]
    interval_secs: u64,

    /// Queue poll interval in seconds (5..=300) for fast retry and manual requeue pickup.
    #[arg(long, default_value_t = 15)]
    poll_secs: u64,

    /// Lookback window in hours for fetching completed sessions.
    #[arg(long, default_value_t = 24)]
    lookback_hours: i64,
}

async fn run(cli: Cli) -> Result<(), TriageError> {
    if !cli.once && cli.interval_secs < MIN_INTERVAL_SECS {
        return Err(TriageError::new(
            TriageErrorCode::ConfigInvalid,
            format!("--interval-secs must be >= {MIN_INTERVAL_SECS}"),
        ));
    }
    if !(5..=300).contains(&cli.poll_secs) {
        return Err(TriageError::new(
            TriageErrorCode::ConfigInvalid,
            "--poll-secs must be within 5..=300",
        ));
    }
    let cfg = HermesConfig::from_env(|k| std::env::var(k).ok())?;
    let db_url = std::env::var("TRIAGE_DATABASE_URL")
        .or_else(|_| std::env::var("DATABASE_URL"))
        .map_err(|_| {
            TriageError::new(
                TriageErrorCode::ConfigInvalid,
                "TRIAGE_DATABASE_URL or DATABASE_URL is required",
            )
        })?;
    let database =
        Database::connect(&db_url, DEFAULT_MAX_CONNECTIONS, DEFAULT_ACQUIRE_TIMEOUT_MS).await?;
    database.migrate().await?;
    let pool = database.pool().clone();

    let source: Arc<dyn TraceSource> = match (
        &cfg.langfuse_base_url,
        &cfg.langfuse_public_key,
        &cfg.langfuse_secret_key,
    ) {
        (Some(base), Some(pk), Some(sk)) => {
            Arc::new(LangfuseTraceSource::new(LangfuseSourceConfig {
                base_url: base.clone(),
                public_key: pk.clone(),
                secret_key: sk.clone(),
                http: cfg.http.clone(),
            })?)
        }
        _ => Arc::new(PostgresTraceSource::new(pool.clone())),
    };

    let local_judge = LocalJudgeEvaluator::new(LocalJudgeConfig {
        base_url: cfg.judge_base_url.clone(),
        model: cfg.judge_model.clone(),
        api_key: cfg.judge_api_key.clone(),
        http: cfg.http.clone(),
    })?;
    let jev_client =
        JevClient::from_env_if_enabled(cfg.e1_enabled, &cfg.http, |k| std::env::var(k).ok())?;
    let evaluator = Arc::new(JevScoreEvaluator::new(jev_client, local_judge));
    let sampler = TraceSampler::new(
        cfg.evaluator_version.clone(),
        cfg.sample_salt.clone(),
        cfg.pass_sample_rate_bps,
    )?;
    let proposal_engine = SkillProposalEngine::new(cfg.min_cluster_size)?;
    let synthesizer: Option<Arc<dyn SkillProposalSynthesizer>> = Some(Arc::new(
        LlmSkillSynthesizer::new(LocalSynthesizerConfig {
            base_url: cfg.judge_base_url.clone(),
            model: cfg.judge_model.clone(),
            api_key: cfg.judge_api_key.clone(),
            http: cfg.http.clone(),
        })?,
    ));
    let pr_sink = Arc::new(LocalBranchPrSink::new(
        cfg.repo_root.clone(),
        cfg.base_ref.clone(),
    )?);
    let repo = Arc::new(SqlxHermesRepository::new(pool.clone()));
    let audit_store = Arc::new(triage_engine::PostgresAuditStore::new(pool.clone()));
    let audit: Arc<dyn triage_engine::AuditSink> =
        Arc::new(triage_engine::ChainedAuditSink::new(audit_store));
    let temporal_repo = Arc::new(triage_engine::memory::SqlxTemporalMemoryRepository::new(
        pool.clone(),
    ));
    let job_repo = SqlxDurableJobRepository::new(pool);
    let temporal_memory = Some(Arc::new(triage_engine::memory::TemporalMemoryService::new(
        temporal_repo,
        audit,
        None,
    )));

    let pipeline = HermesPipeline {
        source,
        sampler,
        evaluator,
        proposal_engine,
        synthesizer,
        pr_sink,
        repo: repo.clone(),
        temporal_memory,
        repo_root: cfg.repo_root,
        evaluator_version: cfg.evaluator_version,
        batch_limit: cfg.batch_limit,
    };

    let default_lookback_hours = cli.lookback_hours.clamp(1, 720);
    let worker_id = format!(
        "hermes-eval-daemon:{}:{}",
        std::process::id(),
        &uuid::Uuid::new_v4().simple().to_string()[..8]
    );
    let allowed_kinds = [
        DurableJobKind::HermesEvalCycle,
        DurableJobKind::HermesProposalSubmit,
    ];
    let bucket_secs = i64::try_from(cli.interval_secs.max(1)).unwrap_or(300);

    loop {
        pipeline.reconcile(&repo, &worker_id).await?;
        let cycle_now = Utc::now();
        let bucket = cycle_now.timestamp() / bucket_secs;
        let idempotency_key = format!("hermes_eval_cycle:{bucket}");
        if !job_repo
            .has_terminal_key(DurableJobKind::HermesEvalCycle, &idempotency_key)
            .await?
        {
            let _ = job_repo
                .enqueue(EnqueueJobInput {
                    job_kind: DurableJobKind::HermesEvalCycle,
                    idempotency_key,
                    payload: serde_json::json!({ "lookback_hours": default_lookback_hours }),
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
                    HERMES_JOB_LEASE_SECS,
                    Utc::now(),
                )
                .await?
            else {
                break;
            };
            let lookback_hours = claimed
                .payload
                .get("lookback_hours")
                .and_then(|v| v.as_i64())
                .filter(|v| (1..=720).contains(v))
                .unwrap_or(default_lookback_hours);
            let until = Utc::now();
            let since = until - ChronoDuration::hours(lookback_hours);
            let work = async {
                if claimed.job_kind == DurableJobKind::HermesProposalSubmit {
                    return pipeline.submit_job(&repo, &claimed, &worker_id).await;
                }
                let run = pipeline
                    .run_job(since, until, Some((claimed.job_id, &worker_id)))
                    .await?;
                tracing::info!(job_id=%claimed.job_id,run_id=%run.run_id,evaluated=run.evaluated_count,unmeasured=run.unmeasured_count,proposals=run.proposals_created,"hermes run finalized");
                Ok(())
            };
            tokio::pin!(work);
            let result = loop {
                tokio::select! {
                    result=&mut work=>break result,
                    _=tokio::time::sleep(Duration::from_secs((HERMES_JOB_LEASE_SECS/3) as u64))=>{
                        if !job_repo.renew_lease(claimed.job_id,&worker_id,claimed.attempts,HERMES_JOB_LEASE_SECS,Utc::now()).await?{
                            break Err(TriageError::new(TriageErrorCode::ReviewConflict,"Hermes job lease lost"))
                        }
                    }
                }
            };
            match result {
                Ok(()) => {
                    if !job_repo
                        .complete(claimed.job_id, &worker_id, claimed.attempts, Utc::now())
                        .await?
                    {
                        tracing::warn!(job_id=%claimed.job_id,"lease lost before completion");
                    }
                }
                Err(err) => {
                    job_repo
                        .fail(
                            claimed.job_id,
                            &worker_id,
                            claimed.attempts,
                            err.code.as_str(),
                            triage_engine::jobs::is_retryable_error_code(err.code),
                            Utc::now(),
                        )
                        .await?;
                    // triage-automation redrives all unacknowledged dead letters.
                    if cli.once {
                        return Err(err);
                    }
                    tracing::warn!(
                        job_id = %claimed.job_id,
                        code = err.code.as_str(),
                        "hermes-eval durable job failed; scheduled for retry or dead-letter"
                    );
                }
            }
        }
        if cli.once {
            return Ok(());
        }
        tokio::select! {
            _ = tokio::time::sleep(Duration::from_secs(cli.poll_secs)) => {}
            _ = daemon_shutdown_signal() => {
                tracing::info!("received shutdown signal, exiting hermes-eval-daemon");
                return Ok(());
            }
        }
    }
}

async fn daemon_shutdown_signal() {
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
            eprintln!("hermes-eval-daemon error: {err}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn run_rejects_invalid_cli_flags_before_db_connect() {
        let bad_interval = Cli {
            once: false,
            interval_secs: 10,
            poll_secs: 15,
            lookback_hours: 24,
        };
        assert_eq!(
            run(bad_interval).await.unwrap_err().code,
            TriageErrorCode::ConfigInvalid
        );

        let bad_poll = Cli {
            once: true,
            interval_secs: 300,
            poll_secs: 2,
            lookback_hours: 24,
        };
        assert_eq!(
            run(bad_poll).await.unwrap_err().code,
            TriageErrorCode::ConfigInvalid
        );
    }
}
