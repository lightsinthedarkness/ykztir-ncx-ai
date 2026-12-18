//! Hermes durable state. Each scenario has a private migration ledger and queue.
use chrono::{DateTime, Duration, Utc};
use sop_core::SopSegment;
use sqlx::{
    postgres::{PgConnectOptions, PgPoolOptions},
    AssertSqlSafe, PgPool,
};
use triage_engine::{db::repositories::hermes::*, TriageErrorCode, MIGRATOR as CURRENT};
use uuid::Uuid;

async fn isolated(version: i64) -> Option<PgPool> {
    let url = std::env::var("TRIAGE_TEST_DATABASE_URL").ok()?;
    let schema = format!("f34_{}", Uuid::new_v4().simple());
    let options = url
        .parse::<PgConnectOptions>()
        .unwrap()
        .options([("search_path", schema.as_str())]);
    let pool = PgPoolOptions::new()
        .max_connections(6)
        .connect_with(options)
        .await
        .unwrap();
    sqlx::query(AssertSqlSafe(format!("CREATE SCHEMA {schema}")))
        .execute(&pool)
        .await
        .unwrap();
    CURRENT.run_to(version, &pool).await.unwrap();
    Some(pool)
}

async fn cleanup(pool: &PgPool) {
    let name: String = sqlx::query_scalar("SELECT current_schema()::text")
        .fetch_one(pool)
        .await
        .unwrap();
    assert!(name.starts_with("f34_") && Uuid::parse_str(&name[4..]).is_ok());
    sqlx::query(AssertSqlSafe(format!("DROP SCHEMA {name} CASCADE")))
        .execute(pool)
        .await
        .unwrap();
    pool.close().await;
}

async fn count(pool: &PgPool, sql: &'static str) -> i64 {
    sqlx::query_scalar(sql).fetch_one(pool).await.unwrap()
}

async fn assert_rejection_conflict(repo: &SqlxHermesRepository, id: Uuid) {
    let err = repo
        .review_proposal(
            id,
            ProposalDecision::Rejected,
            Uuid::new_v4(),
            None,
            Utc::now(),
        )
        .await
        .unwrap_err();
    assert_eq!(err.code, TriageErrorCode::ProposalReviewConflict);
}

async fn assert_rejected(pool: &PgPool, repo: &SqlxHermesRepository, id: Uuid) {
    let actor = Uuid::new_v4();
    sqlx::query("INSERT INTO users(user_id,username,password_hash,role) VALUES($1,'fixture','disabled','admin_sop')").bind(actor).execute(pool).await.unwrap();
    let reviewed = repo
        .review_proposal(id, ProposalDecision::Rejected, actor, None, Utc::now())
        .await
        .unwrap();
    assert_eq!(reviewed.status, SkillProposalStatus::Rejected);
    assert_eq!(reviewed.reviewed_by, Some(actor));
    assert_rejection_conflict(repo, id).await;
}

fn run(now: DateTime<Utc>) -> EvalRunRecord {
    EvalRunRecord {
        run_id: Uuid::new_v4(),
        evaluator_version: "v1".into(),
        source_kind: "postgres".into(),
        sampled_fail_count: 0,
        sampled_pass_count: 0,
        evaluated_count: 0,
        unmeasured_count: 0,
        proposals_created: 0,
        status: EvalRunStatus::Running,
        started_at: now,
        finished_at: None,
    }
}
async fn reserve(repo: &SqlxHermesRepository, run: &EvalRunRecord) -> Uuid {
    let id = Uuid::new_v4();
    let content = format!(
        "---\nsegment: EBIS\nversion: 2\nupdated_at: 2026-12-04\n---\n# EBIS\n{}",
        "check evidence.\n".repeat(1200)
    );
    let artifact =
        ProposalArtifact::new(content, "chore(skills): test".into(), "a".repeat(40), None).unwrap();
    let proposal = SkillProposalRecord {
        proposal_id: id,
        run_id: run.run_id,
        segment: SopSegment::Ebis,
        target_path: "skills/ebis.md".into(),
        branch_name: format!(
            "hermes/skill-ebis-20261204-{}",
            &id.simple().to_string()[..8]
        ),
        pr_url: None,
        diff_summary: "fixture".into(),
        proposed_content_sha256: artifact.target_content_sha256.clone(),
        benchmark_passed: false,
        benchmark_report_sha256: None,
        status: SkillProposalStatus::PendingBenchmark,
        reviewed_by: None,
        review_note: None,
        reviewed_at: None,
        created_at: run.started_at,
    };
    repo.create_proposal(proposal, artifact, &RunLease::standalone(run.run_id))
        .await
        .unwrap();
    id
}
async fn fixture() -> Option<(PgPool, SqlxHermesRepository, EvalRunRecord, Uuid)> {
    let p = isolated(17).await?;
    let repo = SqlxHermesRepository::new(p.clone());
    let row = run(Utc::now());
    repo.create_run(row.clone()).await.unwrap();
    let id = reserve(&repo, &row).await;
    Some((p, repo, row, id))
}
async fn claim(repo: &SqlxHermesRepository, id: Uuid) -> ProposalClaim {
    repo.claim_submission(id, "first", 60, Utc::now())
        .await
        .unwrap()
        .unwrap()
}
async fn expire(p: &PgPool) {
    sqlx::query("UPDATE skill_proposals SET reservation_lease_until=now()-interval '1 second'")
        .execute(p)
        .await
        .unwrap();
}
#[tokio::test]
async fn pg_hermes_c04_1_crash_after_reservation_before_git() {
    let Some((p, repo, row, id)) = fixture().await else {
        return;
    };
    assert_eq!(count(&p,"SELECT count(*) FROM skill_proposals s JOIN skill_proposal_artifacts a USING(proposal_id) JOIN durable_jobs j ON j.idempotency_key='hermes:proposal:'||s.branch_name WHERE submission_state='reserved' AND octet_length(a.proposed_content)>16384 AND octet_length(j.payload::text)<512 AND j.payload->>'artifact_sha256'=a.artifact_sha256").await,1);
    assert_eq!(
        repo.record_benchmark(id, true, &"b".repeat(64))
            .await
            .unwrap_err()
            .code,
        TriageErrorCode::ProposalReviewConflict
    );
    assert_eq!(
        repo.review_proposal(
            id,
            ProposalDecision::Approved,
            Uuid::new_v4(),
            None,
            Utc::now()
        )
        .await
        .unwrap_err()
        .code,
        TriageErrorCode::ProposalReviewConflict
    );
    assert_eq!(
        count(
            &p,
            "SELECT count(*) FROM eval_runs WHERE proposals_reserved=1 AND proposals_created=0"
        )
        .await,
        1
    );
    assert_rejection_conflict(&repo, id).await;
    assert_eq!(claim(&repo, id).await.proposal.run_id, row.run_id);
    assert_rejection_conflict(&repo, id).await;
    assert_eq!(count(&p,"SELECT count(*) FROM durable_jobs WHERE job_kind='hermes_proposal_submit' AND priority=10").await,1);
    use axum::{
        extract::{Path, State},
        Json,
    };
    use std::sync::Arc;
    use triage_engine::{
        api::{
            handlers::hermes::{
                record_proposal_benchmark, review_skill_proposal, RecordBenchmarkRequest,
                ReviewProposalRequest,
            },
            ApiState,
        },
        audit::InMemoryAuditSink,
        db::InMemoryUserRepository,
        AppState, JwtConfig, JwtSigner, Principal, RateLimitConfig, RateLimiter, RequireAdmin,
        Role,
    };
    let admin = Principal::new(Uuid::new_v4(), "fixture", Role::AdminSop, Uuid::new_v4());
    let audit = Arc::new(InMemoryAuditSink::new());
    let auth = AppState::new(
        Arc::new(
            JwtSigner::new(JwtConfig {
                secret: Uuid::new_v4().to_string().repeat(2),
                issuer: "fixture".into(),
                audience: "fixture".into(),
                access_token_ttl_secs: 900,
            })
            .unwrap(),
        ),
        Arc::new(InMemoryUserRepository::new(vec![])),
        Arc::new(RateLimiter::new()),
        RateLimitConfig::default(),
        audit.clone(),
    );
    let root = tempfile::tempdir().unwrap();
    let state = ApiState::new(auth, root.path().to_owned()).with_hermes(Arc::new(repo.clone()));
    let benchmark = RecordBenchmarkRequest {
        passed: true,
        report_sha256: "c".repeat(64),
        recall_at_5: 1.0,
        faithfulness: 1.0,
    };
    assert_eq!(
        record_proposal_benchmark(
            RequireAdmin(admin.clone()),
            State(state.clone()),
            Default::default(),
            Path(id),
            Json(benchmark)
        )
        .await
        .unwrap_err()
        .code,
        TriageErrorCode::ProposalReviewConflict
    );
    let approval = ReviewProposalRequest {
        decision: ProposalDecision::Approved,
        note: None,
    };
    assert_eq!(
        review_skill_proposal(
            RequireAdmin(admin),
            State(state),
            Default::default(),
            Path(id),
            Json(approval)
        )
        .await
        .unwrap_err()
        .code,
        TriageErrorCode::ProposalReviewConflict
    );
    assert!(audit.events().await.is_empty());
    cleanup(&p).await;
}
#[tokio::test]
async fn pg_hermes_c04_2_crash_after_git_before_ack() {
    let Some((p, repo, mut row, id)) = fixture().await else {
        return;
    };
    let old = claim(&repo, id).await;
    row.status = EvalRunStatus::Completed;
    row.finished_at = Some(Utc::now());
    repo.finish_run(row.clone()).await.unwrap();
    assert_eq!(
        count(
            &p,
            "SELECT count(*) FROM durable_jobs WHERE job_kind='outbox_hermes_eval_provenance'"
        )
        .await,
        0
    );
    expire(&p).await;
    let new = repo
        .claim_expired_proposal("next", 60, Utc::now())
        .await
        .unwrap()
        .unwrap();
    assert_rejection_conflict(&repo, id).await;
    assert!(!repo
        .settle(&old, SubmissionOutcome::Failed("STALE"), Utc::now())
        .await
        .unwrap());
    assert!(repo
        .settle(
            &new,
            SubmissionOutcome::Submitted(None, Some("b".repeat(40))),
            Utc::now()
        )
        .await
        .unwrap());
    assert_eq!(count(&p,"SELECT count(*) FROM skill_proposals WHERE submission_state='submitted' AND commit_sha=repeat('b',40) AND pr_url IS NULL").await,1);
    assert_eq!(
        count(
            &p,
            "SELECT count(*) FROM eval_runs WHERE proposals_reserved=1 AND proposals_created=1"
        )
        .await,
        1
    );
    assert_eq!(
        repo.provenance(row.run_id).await.unwrap().proposals.len(),
        1
    );
    repo.record_benchmark(id, true, &"c".repeat(64))
        .await
        .unwrap();
    assert_rejected(&p, &repo, id).await;
    cleanup(&p).await;
}
#[tokio::test]
async fn pg_hermes_c04_3_local_branch_commit_failure_cleanup() {
    let Some((p, repo, _, id)) = fixture().await else {
        return;
    };
    let current = claim(&repo, id).await;
    assert!(current.creation.is_none());
    let token = Uuid::new_v4();
    assert!(repo
        .record_creation(&current, token, "/tmp/fixture/wt", Utc::now())
        .await
        .unwrap());
    expire(&p).await;
    let next = repo
        .claim_expired_proposal("next", 60, Utc::now())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(next.creation.as_ref().unwrap().token, token);
    assert!(!repo
        .record_creation(&current, Uuid::new_v4(), "other", Utc::now())
        .await
        .unwrap());
    assert!(repo
        .settle(
            &next,
            SubmissionOutcome::Failed("GIT_REF_MOVED_DURING_CLEANUP"),
            Utc::now()
        )
        .await
        .unwrap());
    assert_eq!(count(&p,"SELECT count(*) FROM skill_proposals WHERE submission_state='failed' AND last_submission_error='GIT_REF_MOVED_DURING_CLEANUP' AND git_ref_created_oid=repeat('a',40)").await,1);
    assert_eq!(count(&p, "SELECT count(*) FROM kanban_cards").await, 1);
    assert_rejected(&p, &repo, id).await;
    cleanup(&p).await;
}
#[tokio::test]
async fn pg_hermes_c04_4_rollback_failure_db_down_reconciles() {
    let Some((p, repo, _, id)) = fixture().await else {
        return;
    };
    let old = claim(&repo, id).await;
    sqlx::query(
        "ALTER TABLE skill_proposals ADD CONSTRAINT outage CHECK(submission_state='submitting')",
    )
    .execute(&p)
    .await
    .unwrap();
    assert!(repo
        .settle(&old, SubmissionOutcome::Retry("TRANSPORT"), Utc::now())
        .await
        .is_err());
    sqlx::query("ALTER TABLE skill_proposals DROP CONSTRAINT outage")
        .execute(&p)
        .await
        .unwrap();
    expire(&p).await;
    let next = repo
        .claim_expired_proposal("next", 60, Utc::now())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(next.artifact, old.artifact);
    assert!(repo
        .settle(&next, SubmissionOutcome::Retry("TRANSPORT"), Utc::now())
        .await
        .unwrap());
    assert_eq!(count(&p,"SELECT count(*) FROM skill_proposals WHERE submission_state='reserved' AND submission_attempts=2").await,1);
    cleanup(&p).await;
}
#[tokio::test]
async fn pg_hermes_c04_5_ambiguous_http_timeout_adopts_pr() {
    let Some((p, repo, _, id)) = fixture().await else {
        return;
    };
    let first = claim(&repo, id).await;
    assert!(repo
        .settle(
            &first,
            SubmissionOutcome::Inspect("HTTP_TIMEOUT"),
            Utc::now()
        )
        .await
        .unwrap());
    assert!(repo
        .claim_submission(id, "again", 60, Utc::now())
        .await
        .unwrap()
        .is_none());
    expire(&p).await;
    let next = repo
        .claim_expired_proposal("lookup", 60, Utc::now())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(next.last_error.as_deref(), Some("HTTP_TIMEOUT"));
    assert!(repo
        .settle(
            &next,
            SubmissionOutcome::Submitted(Some("javascript:invalid".into()), Some("c".repeat(40))),
            Utc::now()
        )
        .await
        .is_err());
    assert!(repo
        .settle(
            &next,
            SubmissionOutcome::Submitted(
                Some("https://git.invalid/pulls/42".into()),
                Some("c".repeat(40))
            ),
            Utc::now()
        )
        .await
        .unwrap());
    assert_eq!(count(&p,"SELECT count(*) FROM skill_proposals WHERE submission_state='submitted' AND pr_url='https://git.invalid/pulls/42' AND commit_sha=repeat('c',40)").await,1);
    cleanup(&p).await;
}
#[tokio::test]
async fn pg_hermes_c04_6_stale_reservation_ttl_reconciliation() {
    let Some((p, repo, row, id)) = fixture().await else {
        return;
    };
    let old = claim(&repo, id).await;
    expire(&p).await;
    let now = Utc::now();
    assert_eq!(repo.inspect_consistency().await.unwrap(), 1);
    let (a, b) = tokio::join!(
        repo.claim_expired_proposal("a", 60, now),
        repo.claim_expired_proposal("b", 60, now)
    );
    assert_ne!(a.unwrap().is_some(), b.unwrap().is_some());
    assert_eq!(repo.inspect_consistency().await.unwrap(), 0);
    assert!(!repo.renew_proposal_lease(&old, 60, now).await.unwrap());
    let lease = RunLease::standalone(row.run_id);
    repo.checkpoint_run_progress(&row, &lease, "finalizing", now)
        .await
        .unwrap();
    assert!(repo
        .renew_run_lease(row.run_id, &lease.owner, 1, 60, now)
        .await
        .unwrap());
    sqlx::query("UPDATE eval_runs SET lease_expires_at=now()-interval '1 second'")
        .execute(&p)
        .await
        .unwrap();
    assert_eq!(repo.inspect_consistency().await.unwrap(), 1);
    assert_eq!(repo.reconcile_runs("new", Utc::now()).await.unwrap(), 1);
    assert_eq!(
        count(
            &p,
            "SELECT count(*) FROM eval_runs WHERE status='completed' AND lease_attempt=2"
        )
        .await,
        1
    );
    assert!(!repo
        .renew_run_lease(row.run_id, &lease.owner, 1, 60, Utc::now())
        .await
        .unwrap());
    assert_eq!(
        repo.checkpoint_run_progress(&row, &lease, "sampling", Utc::now())
            .await
            .unwrap_err()
            .code,
        TriageErrorCode::ReviewConflict
    );
    assert_eq!(
        repo.record_eval_error(&lease, Uuid::new_v4(), "STALE", Utc::now())
            .await
            .unwrap_err()
            .code,
        TriageErrorCode::ReviewConflict
    );
    assert_eq!(
        repo.finish_run(row).await.unwrap_err().code,
        TriageErrorCode::ReviewConflict
    );
    cleanup(&p).await;
}
#[tokio::test]
async fn pg_hermes_c04_7_durable_outbox_retry_and_provenance() {
    use std::sync::Arc;
    use triage_engine::{
        audit::InMemoryAuditSink,
        memory::{SqlxTemporalMemoryRepository, TemporalMemoryService},
    };
    let Some((p, repo, mut row, id)) = fixture().await else {
        return;
    };
    let memory = TemporalMemoryService::new(
        Arc::new(SqlxTemporalMemoryRepository::new(p.clone())),
        Arc::new(InMemoryAuditSink::default()),
        None,
    );
    let other = reserve(&repo, &row).await;
    let ok = claim(&repo, id).await;
    let bad = claim(&repo, other).await;
    repo.settle(
        &ok,
        SubmissionOutcome::Submitted(None, Some("a".repeat(40))),
        Utc::now(),
    )
    .await
    .unwrap();
    repo.settle(
        &bad,
        SubmissionOutcome::Failed("FOREIGN_OR_AMBIGUOUS_GIT_REF"),
        Utc::now(),
    )
    .await
    .unwrap();
    row.status = EvalRunStatus::Completed;
    row.finished_at = Some(Utc::now());
    repo.finish_run(row.clone()).await.unwrap();
    assert_eq!(
        count(
            &p,
            "SELECT count(*) FROM durable_jobs WHERE job_kind='outbox_hermes_eval_provenance'"
        )
        .await,
        1
    );
    assert_eq!(
        count(
            &p,
            "SELECT count(*) FROM eval_runs WHERE proposals_reserved=2 AND proposals_created=1"
        )
        .await,
        1
    );
    let snapshot = repo.provenance(row.run_id).await.unwrap();
    assert_eq!(snapshot.proposals.len(), 1);
    assert_eq!(snapshot.proposals[0].proposal_id, id);
    use triage_engine::{
        api::state::NoopVectorStore,
        automation::{
            service::{outbox_kinds, ConsistencySyncConfig},
            AutomationService, InMemoryAutomationRepository,
        },
        DurableJobKind, DurableJobRepository, SqlxDocumentRepository, SqlxDurableJobRepository,
        SqlxGapRepository,
    };
    let memory = Arc::new(memory);
    let service = AutomationService::new(
        Arc::new(InMemoryAutomationRepository::new()),
        Arc::new(SqlxDocumentRepository::new(p.clone())),
        Arc::new(SqlxGapRepository::new(p.clone())),
        Arc::new(repo.clone()),
        Arc::new(NoopVectorStore),
        memory.clone(),
        Arc::new(InMemoryAuditSink::new()),
    );
    let queue = SqlxDurableJobRepository::new(p.clone());
    let kinds = outbox_kinds(false, false);
    assert!(kinds.contains(&DurableJobKind::OutboxHermesEvalProvenance));
    assert!(!kinds.contains(&DurableJobKind::HermesProposalSubmit));
    let first = queue
        .claim_next("sync", &kinds, 60, Utc::now())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        first.idempotency_key,
        format!("hermes:provenance:{}", row.run_id)
    );
    sqlx::query("ALTER TABLE temporal_episodes ADD CONSTRAINT unavailable CHECK(false)")
        .execute(&p)
        .await
        .unwrap();
    assert!(service.execute_outbox(&first, "sync").await.is_err());
    assert_eq!(
        count(
            &p,
            "SELECT count(*) FROM eval_runs WHERE provenance_synced_at IS NOT NULL"
        )
        .await,
        0
    );
    queue
        .fail(
            first.job_id,
            "sync",
            first.attempts,
            "DEPENDENCY_UNAVAILABLE",
            true,
            Utc::now(),
        )
        .await
        .unwrap();
    sqlx::query("ALTER TABLE temporal_episodes DROP CONSTRAINT unavailable")
        .execute(&p)
        .await
        .unwrap();
    let retry = queue
        .claim_next("sync", &kinds, 60, Utc::now() + Duration::minutes(2))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(first.job_id, retry.job_id);
    assert!(service.execute_outbox(&retry, "sync").await.unwrap());
    assert!(queue
        .complete(retry.job_id, "sync", retry.attempts, Utc::now())
        .await
        .unwrap());
    assert_eq!(
        count(
            &p,
            "SELECT count(*) FROM eval_runs WHERE provenance_synced_at IS NOT NULL"
        )
        .await,
        1
    );
    sqlx::query("DELETE FROM temporal_edges")
        .execute(&p)
        .await
        .unwrap();
    let drift = service
        .consistency_tick(ConsistencySyncConfig::default())
        .await
        .unwrap();
    assert_eq!(drift.drift_count, 1);
    assert_eq!(drift.pending_repairs, 1);
    assert_eq!(
        count(
            &p,
            "SELECT count(*) FROM eval_runs WHERE provenance_synced_at IS NULL"
        )
        .await,
        1
    );
    let repair = queue
        .claim_next("sync", &kinds, 60, Utc::now())
        .await
        .unwrap()
        .unwrap();
    assert_ne!(repair.job_id, retry.job_id);
    assert_eq!(repair.priority, 10);
    assert_eq!(repo.inspect_consistency().await.unwrap(), 1);
    let audited: Vec<String> = sqlx::query_scalar(
        "SELECT payload->>'job_id' FROM audit_log WHERE event_type='CONSISTENCY_REPAIR_ENQUEUED'
         AND payload->>'job_kind'='outbox_hermes_eval_provenance'",
    )
    .fetch_all(&p)
    .await
    .unwrap();
    assert_eq!(audited, vec![repair.job_id.to_string()]);
    assert!(service.execute_outbox(&repair, "sync").await.unwrap());
    assert!(queue
        .complete(repair.job_id, "sync", repair.attempts, Utc::now())
        .await
        .unwrap());
    assert_eq!(count(&p, "SELECT count(*) FROM temporal_edges").await, 2);
    assert_eq!(count(&p, "SELECT count(*) FROM temporal_episodes").await, 1);
    let mut errors = run(Utc::now());
    repo.create_run(errors.clone()).await.unwrap();
    repo.record_eval_error(
        &RunLease::standalone(errors.run_id),
        Uuid::new_v4(),
        "EVALUATOR",
        Utc::now(),
    )
    .await
    .unwrap();
    errors.status = EvalRunStatus::Completed;
    errors.finished_at = Some(Utc::now());
    repo.finish_run(errors.clone()).await.unwrap();
    repo.sync_provenance(errors.run_id, &memory).await.unwrap();
    assert_eq!(
        count(
            &p,
            "SELECT count(*) FROM temporal_entities WHERE entity_kind='eval_run'"
        )
        .await,
        2
    );
    sqlx::query("DELETE FROM temporal_entities WHERE canonical_key=$1")
        .bind(format!("eval_run:{}", errors.run_id))
        .execute(&p)
        .await
        .unwrap();
    assert_eq!(repo.inspect_consistency().await.unwrap(), 1);
    repo.sync_provenance(errors.run_id, &memory).await.unwrap();
    assert_eq!(
        count(
            &p,
            "SELECT count(*) FROM temporal_entities WHERE entity_kind='eval_run'"
        )
        .await,
        2
    );
    assert_eq!(repo.inspect_consistency().await.unwrap(), 0);
    cleanup(&p).await;
}
#[tokio::test]
async fn pg_hermes_c04_8_measured_null_verdict_selective_retry() {
    let Some(p) = isolated(17).await else { return };
    let repo = SqlxHermesRepository::new(p.clone());
    let mut now = DateTime::from_timestamp(Utc::now().timestamp(), 0).unwrap();
    let a = run(now);
    let job = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO durable_jobs(job_id,job_kind,idempotency_key,status)
        VALUES($1,'hermes_eval_cycle','hermes_eval_cycle:expired','running')",
    )
    .bind(job)
    .execute(&p)
    .await
    .unwrap();
    assert!(repo
        .start_run(&a, &RunLease::standalone(a.run_id), Some(job))
        .await
        .unwrap()
        .is_none());
    let mut finding = EvalFindingRecord {
        finding_id: Uuid::new_v4(),
        run_id: a.run_id,
        session_id: Uuid::new_v4(),
        evaluator_version: "v1".into(),
        segment: SopSegment::Ebis,
        sample_bucket: SampleBucket::Fail,
        judge_provider: "offline".into(),
        judge_fallback: false,
        faithfulness_score: None,
        discipline_ok: true,
        advisory_only_ok: true,
        failure_category: None,
        reason: "null".into(),
        created_at: now,
    };
    assert!(repo
        .upsert_finding(&finding, &RunLease::standalone(a.run_id), 0, now)
        .await
        .unwrap());
    let mut measured = finding.clone();
    measured.finding_id = Uuid::new_v4();
    measured.session_id = Uuid::new_v4();
    assert!(repo
        .upsert_finding(&measured, &RunLease::standalone(a.run_id), 0, now)
        .await
        .unwrap());
    for (prior, delay) in [(1, 5), (2, 15), (3, 45)] {
        now += Duration::minutes(delay);
        let b = run(now);
        repo.create_run(b.clone()).await.unwrap();
        let lease = RunLease::standalone(b.run_id);
        assert!(repo
            .claim_due_null_retry_sessions("v2", "unused", 60, now, 10)
            .await
            .unwrap()
            .is_empty());
        assert!(repo
            .claim_due_null_retry_sessions("v1", "unused", 60, now - Duration::microseconds(1), 10)
            .await
            .unwrap()
            .is_empty());
        let (x, y) = tokio::join!(
            repo.claim_due_null_retry_sessions("v1", &lease.owner, 60, now, 10),
            repo.claim_due_null_retry_sessions("v1", &lease.owner, 60, now, 10)
        );
        let claims = x.unwrap().into_iter().chain(y.unwrap()).collect::<Vec<_>>();
        assert_eq!(claims.len(), if prior == 1 { 2 } else { 1 });
        if prior == 1 {
            measured.run_id = b.run_id;
            measured.faithfulness_score = Some(0.9);
            measured.created_at = now;
            assert!(repo
                .upsert_finding(&measured, &lease, prior, now)
                .await
                .unwrap());
            measured.faithfulness_score = None;
            assert!(!repo
                .upsert_finding(&measured, &lease, prior, now)
                .await
                .unwrap());
            sqlx::query("UPDATE eval_runs SET lease_expires_at=$2 WHERE run_id=$1")
                .bind(a.run_id)
                .bind(now)
                .execute(&p)
                .await
                .unwrap();
            repo.reconcile_runs("sweep", now).await.unwrap();
            assert_eq!(count(&p,"SELECT count(*) FROM eval_runs WHERE status='failed' AND error_code='RUN_LEASE_EXPIRED' AND unmeasured_count=2 AND evaluated_count=0").await,1);
            let mut retry = run(now);
            let retry_lease = RunLease::standalone(retry.run_id);
            assert!(repo
                .start_run(&retry, &retry_lease, Some(job))
                .await
                .unwrap()
                .is_none());
            retry.status = EvalRunStatus::Completed;
            repo.finish_leased_run(&retry, &retry_lease, now)
                .await
                .unwrap();
            assert_eq!(count(&p,"SELECT count(*) FROM eval_runs WHERE durable_job_id IS NOT NULL AND status='completed'").await,1);
        }
        finding.run_id = b.run_id;
        finding.created_at = now;
        let (x, y) = tokio::join!(
            repo.upsert_finding(&finding, &lease, prior, now),
            repo.upsert_finding(&finding, &lease, prior, now)
        );
        assert_ne!(x.unwrap(), y.unwrap());
    }
    assert_eq!(count(&p,"SELECT count(*) FROM eval_findings WHERE eval_attempts=4 AND is_terminal_unmeasured AND next_retry_at IS NULL").await,1);
    assert_eq!(count(&p,"SELECT count(*) FROM eval_findings WHERE eval_attempts=2 AND faithfulness_score IS NOT NULL AND next_retry_at IS NULL").await,1);
    cleanup(&p).await;
}
