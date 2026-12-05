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
use triage_engine::{JevClient, SqlxHermesRepository, TriageError, TriageErrorCode};

#[derive(Debug, Parser)]
#[command(name = "hermes-eval-daemon", version)]
struct Cli {
    /// Run exactly one Loop 2 evaluation cycle and exit.
    #[arg(long, default_value_t = false)]
    once: bool,

    /// Periodic interval in seconds (minimum 60) when not using --once.
    #[arg(long, default_value_t = 300)]
    interval_secs: u64,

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
        pool,
    ));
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
        repo,
        temporal_memory,
        repo_root: cfg.repo_root,
        evaluator_version: cfg.evaluator_version,
        batch_limit: cfg.batch_limit,
    };

    let lookback = ChronoDuration::hours(cli.lookback_hours.clamp(1, 720));
    loop {
        let until = Utc::now();
        let since = until - lookback;
        let run = pipeline.run_once(since, until).await?;
        tracing::info!(
            run_id = %run.run_id,
            evaluated = run.evaluated_count,
            unmeasured = run.unmeasured_count,
            proposals = run.proposals_created,
            "hermes-eval cycle completed"
        );
        if cli.once {
            return Ok(());
        }
        tokio::select! {
            _ = tokio::time::sleep(Duration::from_secs(cli.interval_secs)) => {}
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
    let cli = Cli::parse();
    match run(cli).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("hermes-eval-daemon error: {err}");
            ExitCode::FAILURE
        }
    }
}
