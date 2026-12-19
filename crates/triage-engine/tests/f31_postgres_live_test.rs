//! F3.1. Each case owns a separate schema, including the queue and migration ledger.
use chrono::Utc;
use serde_json::json;
use sqlx::{
    postgres::{PgConnectOptions, PgPoolOptions},
    AssertSqlSafe, PgPool,
};
use std::sync::Arc;
use triage_engine::{
    api::state::NoopVectorStore,
    audit::InMemoryAuditSink,
    automation::{AutomationService, InMemoryAutomationRepository},
    db,
    db::repositories::{
        documents::InMemoryDocumentRepository, gaps::InMemoryGapRepository,
        hermes::InMemoryHermesRepository,
    },
    error,
    error::TriageErrorCode,
    jobs::*,
    kanban::{
        KanbanColumn, KanbanService, MoveCardInput, SqlxKanbanRepository, WorkflowResumeDecision,
        WorkflowResumer,
    },
    memory::{InMemoryTemporalMemoryRepository, TemporalMemoryService},
    workflows::*,
    MIGRATOR as CURRENT,
};
use uuid::Uuid;

// Compile the unchanged 5030023 runtime startup path against the old migration set.
// A child test process owns its environment, with no process-global test mutation.
#[path = "../src/db/pool.rs"]
mod old_runtime;
static MIGRATOR: std::sync::LazyLock<sqlx::migrate::Migrator> = std::sync::LazyLock::new(|| {
    sqlx::migrate::Migrator::with_migrations(
        CURRENT
            .iter()
            .filter(|m| m.version <= 16)
            .cloned()
            .collect(),
    )
});

const INCOMPATIBLE:&str="SELECT count(*) FROM durable_jobs WHERE job_kind NOT IN ('sop_freshness_audit','knowledge_consistency_sync','periodic_triage_report_draft','hermes_eval_cycle','workflow_run') OR (job_kind='workflow_run' AND payload->>'mode'='resume')";

async fn isolated(version: i64) -> Option<PgPool> {
    let url = std::env::var("TRIAGE_TEST_DATABASE_URL").ok()?;
    let schema = format!("f31_{}", Uuid::new_v4().simple());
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
    assert!(name.starts_with("f31_") && Uuid::parse_str(&name[4..]).is_ok());
    sqlx::query(AssertSqlSafe(format!("DROP SCHEMA {name} CASCADE")))
        .execute(pool)
        .await
        .unwrap();
    pool.close().await;
}

async fn count(pool: &PgPool, sql: &'static str) -> i64 {
    sqlx::query_scalar(sql).fetch_one(pool).await.unwrap()
}

async fn upgrade_and_check_grants(pool: &PgPool) {
    let mut tx = pool.begin().await.unwrap();
    let exists: bool =
        sqlx::query_scalar("SELECT EXISTS (SELECT FROM pg_roles WHERE rolname='triage_app')")
            .fetch_one(&mut *tx)
            .await
            .unwrap();
    if !exists {
        // Roles are cluster-wide. Never commit a fixture role, even on assertion failure.
        if let Err(err) = sqlx::query("CREATE ROLE triage_app NOLOGIN")
            .execute(&mut *tx)
            .await
        {
            tx.rollback().await.unwrap();
            assert_eq!(
                err.as_database_error().and_then(|e| e.code()).as_deref(),
                Some("42501"),
                "{err}"
            );
            eprintln!("Cannot check grants: triage_app absent and CREATE ROLE denied");
            CURRENT.run(pool).await.unwrap();
            return;
        }
    }
    CURRENT.run(&mut *tx).await.unwrap();
    for table in [
        "workflow_approval_decisions",
        "sop_revision_outbox_payloads",
        "eval_run_errors",
        "eval_run_finding_attempts",
        "skill_proposal_artifacts",
    ] {
        let privileges: (bool, bool, bool, bool, bool) = sqlx::query_as(
            "SELECT has_table_privilege('triage_app',$1::text,'SELECT'),
                    has_table_privilege('triage_app',$1::text,'INSERT'),
                    has_table_privilege('triage_app',$1::text,'UPDATE'),
                    has_table_privilege('triage_app',$1::text,'DELETE'),
                    has_table_privilege('triage_app',$1::text,'TRUNCATE')",
        )
        .bind(table)
        .fetch_one(&mut *tx)
        .await
        .unwrap();
        assert_eq!(privileges, (true, true, false, false, false), "{table}");
    }
    if exists {
        tx.commit().await.unwrap();
    } else {
        tx.rollback().await.unwrap();
        CURRENT.run(pool).await.unwrap();
    }
}

#[tokio::test]
async fn pg_migration_0016_to_0017_populated_upgrade_and_rollback_compat() {
    if let Ok(schema) = std::env::var("F31_RESTART_SCHEMA") {
        assert!(schema.starts_with("f31_") && Uuid::parse_str(&schema[4..]).is_ok());
        let mut url =
            reqwest::Url::parse(&std::env::var("TRIAGE_TEST_DATABASE_URL").unwrap()).unwrap();
        url.query_pairs_mut()
            .append_pair("options[search_path]", &schema);
        let old = old_runtime::Database::connect(
            url.as_str(),
            old_runtime::DEFAULT_MAX_CONNECTIONS,
            old_runtime::DEFAULT_ACQUIRE_TIMEOUT_MS,
        )
        .await
        .unwrap();
        if std::env::var_os("TRIAGE_SKIP_MIGRATIONS").is_none() {
            let error = old.migrate().await.unwrap_err();
            assert_eq!(error.code, TriageErrorCode::Internal);
            assert!(error
                .message
                .contains(&sqlx::migrate::MigrateError::VersionMissing(17).to_string()));
            return;
        }
        old.migrate().await.unwrap();
        old.health_check().await.unwrap();
        let p = old.pool();
        assert_eq!(
            sqlx::query_scalar::<_, String>("SELECT current_schema()::text")
                .fetch_one(p)
                .await
                .unwrap(),
            schema
        );
        assert_eq!(
            count(
                p,
                "SELECT MAX(version) FROM _sqlx_migrations WHERE success=TRUE"
            )
            .await,
            17
        );
        assert_eq!(count(p, INCOMPATIBLE).await, 0);
        let resume: Uuid = sqlx::query_scalar(
            "SELECT job_id FROM quarantine WHERE job_kind='workflow_run' AND status='dead_letter'",
        )
        .fetch_one(p)
        .await
        .unwrap();
        let restarted = SqlxDurableJobRepository::new(p.clone());
        let compatible = restarted
            .list_admin(DurableJobFilter {
                limit: 1,
                ..Default::default()
            })
            .await
            .unwrap();
        assert!(compatible.next_cursor.is_some());
        assert!(restarted
            .requeue_dead_letter(resume, Utc::now())
            .await
            .is_err());
        restarted
            .requeue_dead_letter(compatible.items[0].job_id, Utc::now())
            .await
            .unwrap();
        assert!(claim(&restarted, "old").await.is_none());
        return;
    }
    let Some(p) = isolated(16).await else { return };
    sqlx::raw_sql("
    INSERT INTO durable_jobs(job_id,job_kind,idempotency_key,status) VALUES(gen_random_uuid(),'workflow_run','old','completed');
    INSERT INTO workflows(workflow_id,name,trigger_kind,graph_json) VALUES(gen_random_uuid(),'old','manual_trigger','{}');
    INSERT INTO workflow_runs(run_id,workflow_id,workflow_version,graph_snapshot,trigger_source,status,durable_job_id,created_at)
      SELECT gen_random_uuid(),workflow_id,1,'{}','manual_admin','completed',job_id,now()-n*interval '1 minute'
      FROM workflows,durable_jobs,generate_series(1,2) n;
    INSERT INTO kanban_cards(card_id,title,description,column_status,card_kind,archived_at)
      SELECT gen_random_uuid(),'gap','[feedback:12345678-1234-1234-1234-123456789012]','backlog','sop_gap',a
      FROM (VALUES(now()),(NULL::timestamptz),(NULL::timestamptz)) x(a);
    INSERT INTO eval_runs(run_id,evaluator_version,source_kind,status) VALUES(gen_random_uuid(),'v','postgres','running');
    INSERT INTO eval_findings(finding_id,run_id,session_id,evaluator_version,segment,sample_bucket,judge_provider,discipline_ok,advisory_only_ok,reason)
      SELECT gen_random_uuid(),run_id,gen_random_uuid(),'v','GENERAL','fail','fixture',true,true,'legacy' FROM eval_runs;
    INSERT INTO skill_proposals(proposal_id,run_id,segment,target_path,branch_name,pr_url,diff_summary,proposed_content_sha256,status)
      SELECT gen_random_uuid(),run_id,'GENERAL','skills/general.md',b,url,'fixture',repeat('a',64),'pending_benchmark'
      FROM eval_runs,(VALUES ('legacy',NULL::text),('submitted','https://example.invalid/review')) x(b,url);
    ").execute(&p).await.unwrap();
    upgrade_and_check_grants(&p).await;
    assert_eq!(count(&p, "SELECT count(*) FROM workflow_runs").await, 2);
    assert_eq!(count(&p,"SELECT count(*) FROM workflow_runs WHERE superseded_durable_job_id IS NOT NULL AND durable_job_id IS NULL AND created_at=(SELECT min(created_at) FROM workflow_runs)").await,1);
    assert_eq!(count(&p,"SELECT count(*) FROM kanban_cards WHERE linked_feedback_id IS NOT NULL AND archived_at IS NULL").await,1);
    assert_eq!(
        count(
            &p,
            "SELECT count(*) FROM kanban_cards WHERE linked_feedback_id IS NULL"
        )
        .await,
        2
    );
    assert_eq!(count(&p,"SELECT count(*) FROM eval_runs WHERE lease_expires_at=started_at+interval '30 minutes'").await,1);
    assert_eq!(count(&p,"SELECT count(*) FROM eval_findings WHERE eval_attempts=1 AND next_retry_at IS NOT NULL AND NOT is_terminal_unmeasured").await,1);
    assert_eq!(
        count(&p, "SELECT count(*) FROM eval_run_finding_attempts").await,
        1
    );
    assert_eq!(count(&p,"SELECT count(*) FROM skill_proposals WHERE submission_state='reconciling' AND reservation_lease_until IS NOT NULL").await,1);
    assert_eq!(count(&p,"SELECT count(*) FROM skill_proposals WHERE submission_state='submitted' AND pr_url IS NOT NULL").await,1);
    assert_eq!(count(&p,"SELECT count(*) FROM information_schema.columns WHERE table_schema=current_schema() AND table_name='skill_proposals' AND column_name='submission_state' AND is_nullable='NO' AND column_default LIKE '%reserved%'").await,1);
    sqlx::raw_sql("
      INSERT INTO durable_jobs(job_id,job_kind,idempotency_key,status,payload)
      SELECT gen_random_uuid(),k,gen_random_uuid()::text,s,jsonb_build_object('mode','resume','workflow_id',gen_random_uuid())
      FROM unnest(ARRAY['queued','running','completed','dead_letter']) s,
           unnest(ARRAY['workflow_run','outbox_hermes_eval_provenance']) k;
      UPDATE durable_jobs SET created_at=now()+interval '1 hour' WHERE job_kind='outbox_hermes_eval_provenance';
      INSERT INTO durable_jobs(job_id,job_kind,idempotency_key,status,created_at)
      VALUES(gen_random_uuid(),'sop_freshness_audit','compatible','dead_letter',now()+interval '2 hours');
    ").execute(&p).await.unwrap();
    let jobs = SqlxDurableJobRepository::new(p.clone());
    let page = DurableJobFilter {
        limit: 1,
        ..Default::default()
    };
    // Simulate the next binary introducing a kind unknown to this reader.
    let definition:String=sqlx::query_scalar("SELECT pg_get_constraintdef(oid) FROM pg_constraint WHERE conrelid='durable_jobs'::regclass AND conname='durable_jobs_job_kind_check'").fetch_one(&p).await.unwrap();
    sqlx::raw_sql("ALTER TABLE durable_jobs DROP CONSTRAINT durable_jobs_job_kind_check;
        UPDATE durable_jobs SET job_kind='future_unknown_kind' WHERE job_kind='outbox_hermes_eval_provenance'").execute(&p).await.unwrap();
    // The new kind occurs only in the second (lookahead) row.
    assert!(jobs.list_admin(page).await.is_err());
    sqlx::query("UPDATE durable_jobs SET job_kind='outbox_hermes_eval_provenance' WHERE job_kind='future_unknown_kind'").execute(&p).await.unwrap();
    sqlx::query(AssertSqlSafe(format!(
        "ALTER TABLE durable_jobs ADD CONSTRAINT durable_jobs_job_kind_check {definition}"
    )))
    .execute(&p)
    .await
    .unwrap();
    // Producers stopped and drained. Keep an exclusive lock through quarantine and the zero check.
    let mut tx = p.begin().await.unwrap();
    sqlx::raw_sql("LOCK TABLE durable_jobs IN ACCESS EXCLUSIVE MODE;
        CREATE TABLE quarantine AS SELECT * FROM durable_jobs WHERE job_kind='outbox_hermes_eval_provenance' OR payload->>'mode'='resume';
        DELETE FROM durable_jobs WHERE job_id IN (SELECT job_id FROM quarantine);").execute(&mut *tx).await.unwrap();
    assert_eq!(
        sqlx::query_scalar::<_, i64>(INCOMPATIBLE)
            .fetch_one(&mut *tx)
            .await
            .unwrap(),
        0
    );
    tx.commit().await.unwrap();
    assert_eq!(count(&p, "SELECT count(*) FROM quarantine").await, 8);
    let schema: String = sqlx::query_scalar("SELECT current_schema()::text")
        .fetch_one(&p)
        .await
        .unwrap();
    let mut restart = std::process::Command::new(std::env::current_exe().unwrap());
    restart
        .args([
            "--exact",
            "pg_migration_0016_to_0017_populated_upgrade_and_rollback_compat",
        ])
        .env("F31_RESTART_SCHEMA", schema);
    assert!(restart
        .env_remove("TRIAGE_SKIP_MIGRATIONS")
        .status()
        .unwrap()
        .success());
    let status = restart
        .env("TRIAGE_SKIP_MIGRATIONS", "true")
        .status()
        .unwrap();
    assert!(status.success());
    assert_eq!(count(&p,"SELECT count(*) FROM durable_jobs WHERE status='queued' AND idempotency_key='compatible'").await,1);
    cleanup(&p).await;
}

async fn claim(j: &SqlxDurableJobRepository, worker: &str) -> Option<DurableJobRecord> {
    j.claim_next(worker, &[DurableJobKind::WorkflowRun], 60, Utc::now())
        .await
        .unwrap()
}

#[derive(Default)]
struct RecoveringModel(std::sync::atomic::AtomicBool);
#[async_trait::async_trait]
impl triage_engine::agent::TriageModelClient for RecoveringModel {
    fn provider_id(&self) -> &'static str {
        "fixture"
    }
    async fn health(&self) -> Result<(), error::TriageError> {
        Ok(())
    }
    async fn complete(
        &self,
        _: triage_engine::agent::CompletionRequest,
    ) -> Result<triage_engine::agent::CompletionResponse, error::TriageError> {
        if !self.0.swap(true, std::sync::atomic::Ordering::SeqCst) {
            return Err(error::TriageError::new(
                TriageErrorCode::ModelUnavailable,
                "transient model outage",
            ));
        }
        Ok(triage_engine::agent::CompletionResponse {
            provider_id: "fixture".into(),
            content: "Ringkasan".into(),
            estimated_tokens: 1,
            usage: None,
            fallbacks: vec![],
            timings: None,
        })
    }
}

struct Fixture {
    pool: PgPool,
    jobs: Arc<SqlxDurableJobRepository>,
    svc: Arc<WorkflowService>,
    board: Arc<KanbanService>,
    actor: Uuid,
}
impl Fixture {
    async fn new(url: &str) -> Option<Self> {
        let pool = isolated(17).await?;
        let actor = Uuid::new_v4();
        sqlx::query("INSERT INTO users(user_id,username,password_hash,role) VALUES($1,'f31','$argon2id$v=19$m=4096,t=1,p=1$c2FsdA$aGFzaA','user_kantor')").bind(actor).execute(&pool).await.unwrap();
        let audit = Arc::new(InMemoryAuditSink::new());
        let jobs = Arc::new(SqlxDurableJobRepository::new(pool.clone()));
        let board = Arc::new(KanbanService::new(
            Arc::new(SqlxKanbanRepository::new(pool.clone())),
            audit.clone(),
        ));
        let temporal = Arc::new(TemporalMemoryService::new(
            Arc::new(InMemoryTemporalMemoryRepository::new()),
            audit.clone(),
            None,
        ));
        let automation = Arc::new(AutomationService::new(
            Arc::new(InMemoryAutomationRepository::new()),
            Arc::new(InMemoryDocumentRepository::new()),
            Arc::new(InMemoryGapRepository::new()),
            Arc::new(InMemoryHermesRepository::new()),
            Arc::new(NoopVectorStore),
            temporal,
            audit.clone(),
        ));
        let svc = Arc::new(WorkflowService::new(
            Arc::new(SqlxWorkflowRepository::new(pool.clone())),
            automation,
            board.clone(),
            Some(Arc::new(RecoveringModel::default())),
            parse_webhook_allowlist(url).unwrap(),
            audit,
        ));
        board.set_workflow_resumer(Arc::downgrade(&(svc.clone() as Arc<dyn WorkflowResumer>)));
        Some(Self {
            pool,
            jobs,
            svc,
            board,
            actor,
        })
    }
    async fn enqueue(&self, steps: &[&str], url: &str) {
        let mut nodes = vec![];
        let mut edges = vec![];
        let mut prev = "start";
        for &id in std::iter::once(&"start").chain(steps) {
            let (kind, config) = match id {
                "start" => (WorkflowNodeKind::ManualTrigger, json!({})),
                "g1" | "g2" => (WorkflowNodeKind::HumanApprovalGate, json!({"title":id})),
                "model" => (
                    WorkflowNodeKind::LocalAiSummarize,
                    json!({"source_node_id":prev,"instruction":"Summarize"}),
                ),
                "hook" => (WorkflowNodeKind::InternalWebhook, json!({"url":url})),
                _ => (WorkflowNodeKind::CreateKanbanCard, json!({"title":id})),
            };
            nodes.push(WorkflowNode {
                id: id.into(),
                label: id.into(),
                kind,
                position: WorkflowNodePosition { x: 0., y: 0. },
                config,
            });
            if id != "start" {
                edges.push(WorkflowEdge {
                    id: format!("e{id}"),
                    source: prev.into(),
                    target: id.into(),
                    condition_branch: EdgeBranch::Always,
                });
            }
            prev = id;
        }
        let now = Utc::now();
        let wf = self
            .svc
            .create_workflow(CreateWorkflowInput {
                name: "durable".into(),
                description: String::new(),
                is_active: true,
                graph: WorkflowGraph { nodes, edges },
                actor_user_id: self.actor,
                request_id: None,
                now,
            })
            .await
            .unwrap();
        self.jobs
            .enqueue(EnqueueJobInput {
                job_kind: DurableJobKind::WorkflowRun,
                idempotency_key: wf.workflow_id.to_string(),
                payload: json!({"workflow_id":wf.workflow_id}),
                priority: 5,
                max_attempts: 4,
                run_after: now,
                now,
            })
            .await
            .unwrap();
    }
    async fn next(&self) -> DurableJobRecord {
        claim(&self.jobs, "worker").await.unwrap()
    }
    async fn expire(&self, j: &DurableJobRecord) {
        sqlx::query("UPDATE durable_jobs SET lease_expires_at=clock_timestamp()-interval '1 second',run_after=clock_timestamp()-interval '1 second' WHERE job_id=$1").bind(j.job_id).execute(&self.pool).await.unwrap();
    }
    async fn retry(&self, j: &DurableJobRecord) -> DurableJobRecord {
        let row = self
            .jobs
            .fail(
                j.job_id,
                "worker",
                j.attempts,
                "DEPENDENCY_UNAVAILABLE",
                true,
                Utc::now(),
            )
            .await
            .unwrap()
            .unwrap();
        assert_eq!(row.status, DurableJobStatus::Queued);
        assert_eq!(
            (row.run_after - row.updated_at).num_seconds(),
            30 << (j.attempts - 1)
        );
        self.expire(j).await;
        self.next().await
    }
    async fn execute(
        &self,
        j: &DurableJobRecord,
    ) -> Result<WorkflowRunDetail, triage_engine::error::TriageError> {
        self.svc
            .execute_job(j, j.leased_by.as_deref().unwrap())
            .await
    }
}

#[tokio::test]
async fn pg_workflow_retry_reuses_run_and_snapshot_no_drift() {
    let Some(f) = Fixture::new("").await else {
        return;
    };
    f.enqueue(&["card"], "").await;
    let j = f.next().await;
    let first = f.execute(&j).await.unwrap();
    sqlx::query("UPDATE workflow_runs SET status='running',finished_at=NULL")
        .execute(&f.pool)
        .await
        .unwrap();
    sqlx::query("UPDATE workflows SET graph_json='{}',version=version+1,archived_at=now()")
        .execute(&f.pool)
        .await
        .unwrap();
    f.expire(&j).await;
    let replay = f.execute(&f.next().await).await.unwrap();
    assert_eq!(replay.run.run_id, first.run.run_id);
    assert_eq!(replay.run.status, WorkflowRunStatus::Completed);
    assert_eq!(replay.run.graph_snapshot, first.run.graph_snapshot);
    assert_eq!(
        count(&f.pool, "SELECT count(*) FROM workflow_runs").await,
        1
    );
    cleanup(&f.pool).await;
}

#[tokio::test]
async fn pg_workflow_crash_after_card_node_no_duplicate_card() {
    let Some(f) = Fixture::new("").await else {
        return;
    };
    f.enqueue(&["card", "tail"], "").await;
    let j = f.next().await;
    let first = f.execute(&j).await.unwrap();
    sqlx::raw_sql(
        "UPDATE workflow_runs SET status='running',finished_at=NULL;
        UPDATE workflow_node_runs SET status='running' WHERE node_id='tail';",
    )
    .execute(&f.pool)
    .await
    .unwrap();
    f.expire(&j).await;
    let replay = f.execute(&f.next().await).await.unwrap();
    assert_eq!(replay.run.status, WorkflowRunStatus::Completed);
    assert_eq!(count(&f.pool, "SELECT count(*) FROM kanban_cards").await, 2);
    assert_eq!(
        replay.node_runs.iter().find(|n| n.node_id == "card"),
        first.node_runs.iter().find(|n| n.node_id == "card")
    );
    cleanup(&f.pool).await;
}

// A receiver records a key before losing the first response. Zero means close without a response.
async fn receiver(codes: Vec<u16>) -> (String, tokio::task::JoinHandle<Vec<String>>) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let server = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", server.local_addr().unwrap());
    (
        url,
        tokio::spawn(async move {
            let mut seen = vec![];
            for code in codes {
                let (mut conn, _) = server.accept().await.unwrap();
                let mut data = Vec::new();
                while !data.ends_with(b"\r\n\r\n") {
                    data.push(conn.read_u8().await.unwrap());
                    assert!(data.len() < 8192);
                }
                let headers = String::from_utf8(data).unwrap();
                let header = |key: &str| {
                    headers
                        .lines()
                        .filter_map(|line| line.split_once(':'))
                        .find(|(k, _)| k.eq_ignore_ascii_case(key))
                        .unwrap()
                        .1
                        .trim()
                        .to_string()
                };
                let mut body = vec![0; header("content-length").parse().unwrap()];
                conn.read_exact(&mut body).await.unwrap();
                seen.push(header("idempotency-key"));
                if code != 0 {
                    conn.write_all(format!("HTTP/1.1 {code} Result\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").as_bytes()).await.unwrap();
                }
            }
            seen
        }),
    )
}

#[tokio::test]
async fn pg_workflow_transient_dependency_and_failed_node_retry() {
    let (url, server) = receiver(vec![503, 200]).await;
    let Some(f) = Fixture::new(&url).await else {
        return;
    };
    f.enqueue(&["hook", "model", "card"], &url).await;
    let j = f.next().await;
    assert_eq!(
        f.execute(&j).await.unwrap_err().code,
        TriageErrorCode::DependencyUnavailable
    );
    assert_eq!(
        count(
            &f.pool,
            "SELECT count(*) FROM workflow_node_runs WHERE status='failed'"
        )
        .await,
        1
    );
    let second = f.retry(&j).await;
    assert_eq!(
        f.execute(&second).await.unwrap_err().code,
        TriageErrorCode::ModelUnavailable
    );
    let result = f.execute(&f.retry(&second).await).await.unwrap();
    assert_eq!(result.run.status, WorkflowRunStatus::Completed);
    assert_eq!(count(&f.pool, "SELECT count(*) FROM kanban_cards").await, 1);
    assert_eq!(server.await.unwrap().len(), 2);
    cleanup(&f.pool).await;
}

#[tokio::test]
async fn pg_workflow_worker_restart_and_lease_fence_single_effect() {
    let Some(f) = Fixture::new("").await else {
        return;
    };
    f.enqueue(&["card"], "").await;
    let j = f.next().await;
    assert!(f
        .jobs
        .renew_lease(j.job_id, "worker", 1, 120, Utc::now())
        .await
        .unwrap());
    let run = f.execute(&j).await.unwrap();
    let repo = SqlxWorkflowRepository::new(f.pool.clone());
    let fence = WorkflowWriteFence::from_job(&j, "worker").unwrap();
    let patch = UpdateRunState {
        run_id: run.run.run_id,
        status: WorkflowRunStatus::Completed,
        paused_node_id: None,
        summary: "stale".into(),
        error_code: None,
        finished_at: None,
        now: Utc::now(),
    };
    let mut node = run.node_runs[0].clone();
    node.output_json = json!({"stale":true});
    sqlx::raw_sql("UPDATE workflow_runs SET status='running';
        CREATE FUNCTION pause_write() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN PERFORM pg_sleep(0.5); RETURN NEW; END $$;
        CREATE TRIGGER pause_run BEFORE UPDATE ON workflow_runs FOR EACH ROW EXECUTE FUNCTION pause_write();
        CREATE TRIGGER pause_node BEFORE UPDATE ON workflow_node_runs FOR EACH ROW EXECUTE FUNCTION pause_write();").execute(&f.pool).await.unwrap();
    for i in 0..2 {
        sqlx::query("UPDATE durable_jobs SET lease_expires_at=clock_timestamp()+interval '300 milliseconds'").execute(&f.pool).await.unwrap();
        let code = if i == 0 {
            repo.update_run(patch.clone(), Some(&fence))
                .await
                .unwrap_err()
                .code
        } else {
            repo.upsert_node_run(node.clone(), Some(&fence))
                .await
                .unwrap_err()
                .code
        };
        assert_eq!(code, TriageErrorCode::ReviewConflict);
    }
    assert_eq!(
        count(
            &f.pool,
            "SELECT count(*) FROM workflow_runs WHERE summary='stale'"
        )
        .await,
        0
    );
    assert_eq!(
        count(
            &f.pool,
            "SELECT count(*) FROM workflow_node_runs WHERE output_json ? 'stale'"
        )
        .await,
        0
    );
    sqlx::raw_sql(
        "DROP TRIGGER pause_run ON workflow_runs; DROP TRIGGER pause_node ON workflow_node_runs;
        UPDATE durable_jobs SET lease_expires_at=clock_timestamp()+interval '500 milliseconds';",
    )
    .execute(&f.pool)
    .await
    .unwrap();
    let mut tx = f.pool.begin().await.unwrap();
    sqlx::query("SELECT job_id FROM durable_jobs FOR NO KEY UPDATE")
        .execute(&mut *tx)
        .await
        .unwrap();
    let before = Utc::now();
    let (complete, fail, renew, ()) = tokio::join!(
        f.jobs.complete(j.job_id, "worker", 1, before),
        f.jobs.fail(j.job_id, "worker", 1, "ERR", true, before),
        f.jobs.renew_lease(j.job_id, "worker", 1, 60, before),
        async {
            tokio::time::sleep(std::time::Duration::from_millis(750)).await;
            tx.commit().await.unwrap();
        }
    );
    assert!(!complete.unwrap() && fail.unwrap().is_none() && !renew.unwrap());
    assert_eq!(count(&f.pool,"SELECT count(*) FROM durable_jobs WHERE status='running' AND attempts=1 AND lease_expires_at<clock_timestamp()").await,1);
    let new = claim(&f.jobs, "restarted").await.unwrap();
    assert!(repo.update_run(patch, Some(&fence)).await.is_err());
    assert!(repo.upsert_node_run(node, Some(&fence)).await.is_err());
    assert_eq!(
        f.execute(&new).await.unwrap().run.status,
        WorkflowRunStatus::Completed
    );
    assert_eq!(count(&f.pool, "SELECT count(*) FROM kanban_cards").await, 1);
    cleanup(&f.pool).await;
}

#[tokio::test]
async fn pg_workflow_webhook_lost_response_and_4xx_no_retry() {
    let (url, server) = receiver(vec![0, 408, 429, 200, 400, 401, 403, 404, 409, 422]).await;
    let Some(f) = Fixture::new(&url).await else {
        return;
    };
    f.enqueue(&["hook"], &url).await;
    let mut j = f.next().await;
    for _ in 0..3 {
        assert_eq!(
            f.execute(&j).await.unwrap_err().code,
            TriageErrorCode::DependencyUnavailable
        );
        j = f.retry(&j).await;
    }
    let run = f.execute(&j).await.unwrap();
    assert_eq!(run.run.status, WorkflowRunStatus::Completed);
    for code in [400, 401, 403, 404, 409, 422] {
        f.enqueue(&["hook"], &url).await;
        let j = f.next().await;
        let err = f.execute(&j).await.unwrap_err();
        assert_eq!(err.code, TriageErrorCode::InvalidArgument);
        assert!(err.message.contains(&code.to_string()));
        assert_eq!(
            f.jobs
                .fail(
                    j.job_id,
                    "worker",
                    1,
                    "INVALID_ARGUMENT",
                    is_retryable_error_code(err.code),
                    Utc::now()
                )
                .await
                .unwrap()
                .unwrap()
                .status,
            DurableJobStatus::DeadLetter
        );
    }
    let keys = server.await.unwrap();
    assert_eq!(
        &keys[..4],
        &vec![format!("ncx-wf:{}:hook", run.run.run_id); 4]
    );
    assert_eq!(
        keys.iter().collect::<std::collections::HashSet<_>>().len(),
        7
    );
    cleanup(&f.pool).await;
}

#[tokio::test]
async fn pg_durable_job_permanent_error_immediate_dead_letter() {
    let (url, server) = receiver(vec![400, 200, 400, 200]).await;
    let Some(f) = Fixture::new(&url).await else {
        return;
    };
    for code in [
        TriageErrorCode::ToolNotAllowed,
        TriageErrorCode::InvalidArgument,
    ] {
        f.enqueue(&["card"], "").await;
        let j = f.next().await;
        let row = f
            .jobs
            .fail(
                j.job_id,
                "worker",
                1,
                "POLICY",
                is_retryable_error_code(code),
                Utc::now(),
            )
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            (row.status, row.attempts),
            (DurableJobStatus::DeadLetter, 1)
        );
    }
    assert!(claim(&f.jobs, "other").await.is_none());
    f.svc.redrive_dead_letters().await.unwrap();
    assert_eq!(
        count(
            &f.pool,
            "SELECT count(*) FROM kanban_cards WHERE card_kind='dead_letter'"
        )
        .await,
        2
    );
    let mut keys = Vec::new();
    for gates in [false, true] {
        let steps: &[&str] = if gates {
            &["g1", "g2", "hook"]
        } else {
            &["hook"]
        };
        f.enqueue(steps, &url).await;
        let mut job = f.next().await;
        let trigger_id = job.job_id;
        let mut superseded = Vec::new();
        // Even identical request timestamps must not let g1 reclaim g2's failure.
        let now = Utc::now();
        if gates {
            for gate in ["g1", "g2"] {
                let paused = f.execute(&job).await.unwrap().run;
                assert_eq!(paused.paused_node_id.as_deref(), Some(gate));
                f.svc
                    .resume_run(ResumeWorkflowRunInput {
                        expected_node_id: Some(gate.into()),
                        now,
                        ..approval(&f, paused.run_id)
                    })
                    .await
                    .unwrap();
                superseded.push(job);
                job = f.next().await;
            }
        }
        let err = f.execute(&job).await.unwrap_err();
        assert_eq!(err.code, TriageErrorCode::InvalidArgument);
        let dead = f
            .jobs
            .fail(
                job.job_id,
                "worker",
                job.attempts,
                err.code.as_str(),
                is_retryable_error_code(err.code),
                Utc::now(),
            )
            .await
            .unwrap()
            .unwrap();
        assert_eq!(dead.status, DurableJobStatus::DeadLetter);
        let failed = SqlxWorkflowRepository::new(f.pool.clone())
            .find_trigger_run(trigger_id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(failed.status, WorkflowRunStatus::Failed);
        let id = failed.run_id;
        assert!(f
            .svc
            .get_run_detail(id)
            .await
            .unwrap()
            .node_runs
            .iter()
            .any(|n| n.node_id == "hook" && n.status == WorkflowNodeStatus::Failed));
        for old in superseded {
            f.jobs
                .fail(
                    old.job_id,
                    "worker",
                    old.attempts,
                    "POLICY",
                    false,
                    Utc::now(),
                )
                .await
                .unwrap()
                .unwrap();
            f.jobs
                .requeue_dead_letter(old.job_id, Utc::now())
                .await
                .unwrap();
            let stale = f.next().await;
            assert_eq!(stale.job_id, old.job_id);
            assert_eq!(f.execute(&stale).await.unwrap().run, failed);
            assert!(f
                .jobs
                .complete(stale.job_id, "worker", stale.attempts, Utc::now())
                .await
                .unwrap());
        }
        let queued = f
            .jobs
            .requeue_dead_letter(job.job_id, Utc::now())
            .await
            .unwrap();
        assert_eq!(
            (queued.status, queued.attempts),
            (DurableJobStatus::Queued, 0)
        );
        assert_eq!(
            f.jobs
                .requeue_dead_letter(job.job_id, Utc::now())
                .await
                .unwrap_err()
                .code,
            TriageErrorCode::ReviewConflict
        );
        let reopened = f.svc.get_run_detail(id).await.unwrap().run;
        assert_eq!(reopened.status, WorkflowRunStatus::Running);
        assert!(reopened.finished_at.is_none() && reopened.error_code.is_none());
        let retry = f.next().await;
        assert_eq!((retry.job_id, retry.attempts), (job.job_id, 1));
        let done = f.execute(&retry).await.unwrap();
        assert_eq!(
            (done.run.run_id, done.run.status),
            (id, WorkflowRunStatus::Completed)
        );
        assert!(done
            .node_runs
            .iter()
            .any(|n| n.node_id == "hook" && n.status == WorkflowNodeStatus::Completed));
        assert!(f
            .jobs
            .complete(retry.job_id, "worker", retry.attempts, Utc::now())
            .await
            .unwrap());
        assert_eq!(
            sqlx::query_scalar::<_, String>("SELECT status FROM durable_jobs WHERE job_id=$1")
                .bind(job.job_id)
                .fetch_one(&f.pool)
                .await
                .unwrap(),
            "completed"
        );
        keys.extend(vec![format!("ncx-wf:{id}:hook"); 2]);
    }
    assert_eq!(server.await.unwrap(), keys);
    cleanup(&f.pool).await;
}

#[tokio::test]
async fn pg_durable_job_lease_expired_escalates_dead_letter() {
    let Some(f) = Fixture::new("").await else {
        return;
    };
    f.enqueue(&["card"], "").await;
    let past = Utc::now() - chrono::Duration::hours(1);
    let future = Utc::now() + chrono::Duration::hours(1);
    sqlx::query("UPDATE durable_jobs SET run_after=$1")
        .bind(past)
        .execute(&f.pool)
        .await
        .unwrap();
    let j = f
        .jobs
        .claim_next("worker", &[DurableJobKind::WorkflowRun], 60, past)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        count(
            &f.pool,
            "SELECT count(*) FROM durable_jobs WHERE lease_expires_at>clock_timestamp()"
        )
        .await,
        1
    );
    assert!(f
        .jobs
        .claim_next("other", &[DurableJobKind::WorkflowRun], 60, future)
        .await
        .unwrap()
        .is_none());
    sqlx::query("UPDATE durable_jobs SET max_attempts=1")
        .execute(&f.pool)
        .await
        .unwrap();
    assert!(f
        .jobs
        .claim_next("other", &[DurableJobKind::WorkflowRun], 60, future)
        .await
        .unwrap()
        .is_none());
    assert_eq!(
        count(
            &f.pool,
            "SELECT count(*) FROM durable_jobs WHERE status='running' AND attempts=1"
        )
        .await,
        1
    );
    f.expire(&j).await;
    assert!(claim(&f.jobs, "other").await.is_none());
    assert_eq!(count(&f.pool,"SELECT count(*) FROM durable_jobs WHERE last_error_code='LEASE_EXPIRED' AND dead_letter_escalated_at IS NULL").await,1);
    f.svc.redrive_dead_letters().await.unwrap();
    sqlx::query("UPDATE durable_jobs SET dead_letter_escalated_at=NULL")
        .execute(&f.pool)
        .await
        .unwrap();
    f.svc.redrive_dead_letters().await.unwrap();
    assert_eq!(
        count(
            &f.pool,
            "SELECT count(*) FROM kanban_cards WHERE card_kind='dead_letter'"
        )
        .await,
        1
    );
    assert_eq!(
        count(
            &f.pool,
            "SELECT count(*) FROM durable_jobs WHERE dead_letter_escalated_at IS NOT NULL"
        )
        .await,
        1
    );
    cleanup(&f.pool).await;
}

#[tokio::test]
async fn pg_workflow_two_parallel_workers_single_execution() {
    let Some(f) = Fixture::new("").await else {
        return;
    };
    f.enqueue(&["g1", "card"], "").await;
    let (a, b) = tokio::join!(claim(&f.jobs, "a"), claim(&f.jobs, "b"));
    assert_ne!(a.is_some(), b.is_some());
    let j = a.or(b).unwrap();
    let paused = f.execute(&j).await.unwrap();
    let mut req = approval(&f, paused.run.run_id);
    let card = gate_move(&f, "g1").await;
    let (direct, kanban) = tokio::join!(f.svc.resume_run(req.clone()), f.board.move_card(card));
    assert_ne!(direct.is_ok(), kanban.is_ok());
    assert_eq!(
        count(&f.pool, "SELECT count(*) FROM workflow_approval_decisions").await,
        1
    );
    assert_eq!(count(&f.pool, "SELECT count(*) FROM audit_log").await, 1);
    let resume = f.next().await;
    f.expire(&j).await;
    let reclaimed = claim(&f.jobs, "other").await.unwrap();
    assert_eq!(reclaimed.job_id, j.job_id);
    let (old, new) = tokio::join!(f.execute(&reclaimed), f.execute(&resume));
    old.unwrap();
    assert_eq!(new.unwrap().run.status, WorkflowRunStatus::Completed);
    assert_eq!(
        count(
            &f.pool,
            "SELECT count(*) FROM kanban_cards WHERE card_kind='workflow_task'"
        )
        .await,
        1
    );
    req.approval_idempotency_key = None;
    assert_eq!(
        f.svc.resume_run(req).await.unwrap_err().code,
        TriageErrorCode::ReviewConflict
    );
    cleanup(&f.pool).await;
}
fn approval(f: &Fixture, run_id: Uuid) -> ResumeWorkflowRunInput {
    ResumeWorkflowRunInput {
        run_id,
        expected_node_id: Some("g1".into()),
        approval_idempotency_key: Some("key".into()),
        decision: WorkflowResumeDecision::Approve,
        review_note: Some("approved".into()),
        actor_user_id: f.actor,
        request_id: None,
        now: Utc::now(),
    }
}
async fn gate_move(f: &Fixture, id: &str) -> MoveCardInput {
    let card_id = sqlx::query_scalar("SELECT card_id FROM kanban_cards WHERE workflow_node_id=$1")
        .bind(id)
        .fetch_one(&f.pool)
        .await
        .unwrap();
    MoveCardInput {
        card_id,
        target_column: KanbanColumn::Done,
        position: None,
        review_note: None,
        actor_user_id: Some(f.actor),
        request_id: None,
        now: Utc::now(),
    }
}

#[tokio::test]
async fn pg_workflow_approval_replay_idempotent_and_crash_resumable() {
    let (url, server) = receiver(vec![503, 200]).await;
    let Some(f) = Fixture::new(&url).await else {
        return;
    };
    f.enqueue(&["g1", "hook", "g2", "card"], &url).await;
    let trigger = f.next().await;
    let first = f.execute(&trigger).await.unwrap();
    let id = first.run.run_id;
    let req = approval(&f, id);
    sqlx::query("ALTER TABLE durable_jobs ADD CONSTRAINT reject_resume CHECK (payload->>'mode' IS DISTINCT FROM 'resume')").execute(&f.pool).await.unwrap();
    assert!(f.svc.resume_run(req.clone()).await.is_err());
    assert_eq!(
        count(&f.pool, "SELECT count(*) FROM workflow_approval_decisions").await,
        0
    );
    assert_eq!(count(&f.pool, "SELECT count(*) FROM audit_log").await, 0);
    assert_eq!(
        count(
            &f.pool,
            "SELECT count(*) FROM kanban_cards WHERE column_status='awaiting_approval'"
        )
        .await,
        1
    );
    sqlx::query("ALTER TABLE durable_jobs DROP CONSTRAINT reject_resume")
        .execute(&f.pool)
        .await
        .unwrap();
    assert_eq!(
        f.svc.resume_run(req.clone()).await.unwrap().run.status,
        WorkflowRunStatus::Running
    );
    let resume = f.next().await;
    assert_eq!(resume.payload["mode"], "resume");
    f.expire(&trigger).await;
    let old = f.next().await;
    let state = f.svc.get_run_detail(id).await.unwrap();
    assert_eq!(f.execute(&old).await.unwrap(), state);
    let repo = SqlxWorkflowRepository::new(f.pool.clone());
    let stale = WorkflowWriteFence::from_job(&old, "worker").unwrap();
    let mut forbidden = state.node_runs[0].clone();
    forbidden.output_json = json!({"should_not_persist":true});
    let memory = InMemoryWorkflowRepository::new();
    memory
        .create_run_fenced(first.run.clone(), None)
        .await
        .unwrap();
    assert_eq!(
        memory
            .upsert_node_run(forbidden.clone(), Some(&stale))
            .await
            .unwrap_err()
            .details,
        Some(json!({"superseded":true}))
    );
    assert!(repo.upsert_node_run(forbidden, Some(&stale)).await.is_err());
    let patch = UpdateRunState {
        run_id: id,
        status: WorkflowRunStatus::Completed,
        paused_node_id: None,
        summary: "stale trigger".into(),
        error_code: None,
        finished_at: None,
        now: Utc::now(),
    };
    assert_eq!(
        memory
            .update_run(patch.clone(), Some(&stale))
            .await
            .unwrap_err()
            .details,
        Some(json!({"superseded":true}))
    );
    assert!(repo.update_run(patch, Some(&stale)).await.is_err());
    assert_eq!(f.svc.get_run_detail(id).await.unwrap(), state);
    assert!(f
        .jobs
        .complete(old.job_id, "worker", old.attempts, Utc::now())
        .await
        .unwrap());
    assert_eq!(
        f.execute(&resume).await.unwrap_err().code,
        TriageErrorCode::DependencyUnavailable
    );
    assert_eq!(count(&f.pool,"SELECT count(*) FROM workflow_runs WHERE status='running' AND active_continuation_id IS NOT NULL AND active_continuation_gate_id='g1'").await,1);
    let retry = f.retry(&resume).await;
    let second = f.execute(&retry).await.unwrap();
    assert_eq!(second.run.paused_node_id.as_deref(), Some("g2"));
    assert_eq!(second.run.durable_job_id, Some(trigger.job_id));
    assert_eq!(f.execute(&retry).await.unwrap(), second);
    assert_eq!(f.svc.resume_run(req.clone()).await.unwrap(), second);
    for key in [None, Some("different".into())] {
        assert_eq!(
            f.svc
                .resume_run(ResumeWorkflowRunInput {
                    approval_idempotency_key: key,
                    ..req.clone()
                })
                .await
                .unwrap_err()
                .code,
            TriageErrorCode::ReviewConflict
        );
    }
    assert_eq!(
        f.svc
            .resume_run(ResumeWorkflowRunInput {
                decision: WorkflowResumeDecision::Reject,
                ..req.clone()
            })
            .await
            .unwrap_err()
            .code,
        TriageErrorCode::ReviewConflict
    );
    assert_eq!(count(&f.pool, "SELECT count(*) FROM audit_log").await, 1);
    assert_eq!(
        count(
            &f.pool,
            "SELECT count(*) FROM durable_jobs WHERE payload->>'mode'='resume'"
        )
        .await,
        1
    );
    let mut movement = gate_move(&f, "g2").await;
    movement.target_column = KanbanColumn::BlockedFailed;
    // Deterministically interleave a completed write after the service read,
    // before rejection writes its skip candidates. Keep the actual hook output.
    let hook = second
        .node_runs
        .iter()
        .find(|n| n.node_id == "hook")
        .unwrap();
    assert_eq!(hook.status, WorkflowNodeStatus::Completed);
    sqlx::raw_sql(
        "
        UPDATE kanban_cards SET review_note='existing note' WHERE workflow_node_id='g2';
        UPDATE workflow_node_runs SET status='pending' WHERE node_id='hook';
        CREATE FUNCTION finish_hook() RETURNS trigger LANGUAGE plpgsql AS $$
        BEGIN
            UPDATE workflow_node_runs SET status='completed'
                WHERE run_id=NEW.run_id AND node_id='hook';
            RETURN NEW;
        END $$;
        CREATE TRIGGER complete_before_reject BEFORE INSERT ON workflow_approval_decisions
            FOR EACH ROW EXECUTE FUNCTION finish_hook();
    ",
    )
    .execute(&f.pool)
    .await
    .unwrap();
    let rejected = f.board.move_card(movement.clone()).await.unwrap();
    assert_eq!(rejected.review_note.as_deref(), Some("existing note"));
    assert_eq!(f.board.move_card(movement.clone()).await.unwrap(), rejected);
    movement.target_column = KanbanColumn::Done;
    assert_eq!(
        f.board.move_card(movement).await.unwrap_err().code,
        TriageErrorCode::ReviewConflict
    );
    let terminal = f.svc.get_run_detail(id).await.unwrap();
    assert_eq!(terminal.run.status, WorkflowRunStatus::Rejected);
    assert_eq!(
        terminal.node_runs.iter().find(|n| n.node_id == "hook"),
        Some(hook)
    );
    assert!(terminal.node_runs.iter().any(|n| n.node_id == "g2"
        && n.status == WorkflowNodeStatus::Failed
        && n.output_json["decision"] == "rejected"));
    assert!(terminal
        .node_runs
        .iter()
        .any(|n| n.node_id == "card" && n.status == WorkflowNodeStatus::Skipped));
    assert_eq!(f.execute(&retry).await.unwrap(), terminal);
    assert_eq!(count(&f.pool, "SELECT count(*) FROM audit_log").await, 2);
    assert_eq!(
        count(
            &f.pool,
            "SELECT count(*) FROM durable_jobs WHERE payload->>'mode'='resume'"
        )
        .await,
        1
    );
    assert_eq!(server.await.unwrap(), vec![format!("ncx-wf:{id}:hook"); 2]);
    cleanup(&f.pool).await;

    // Kanban g1 replay at a later gate, then superseded g1 after g2 approval.
    let f = Fixture::new("").await.unwrap();
    f.enqueue(&["g1", "g2", "card"], "").await;
    let trigger = f.next().await;
    let id = f.execute(&trigger).await.unwrap().run.run_id;
    let movement = gate_move(&f, "g1").await;
    let done = f.board.move_card(movement.clone()).await.unwrap();
    let g1 = f.next().await;
    let paused = f.execute(&g1).await.unwrap();
    assert_eq!(paused.run.paused_node_id.as_deref(), Some("g2"));
    assert_eq!(f.board.move_card(movement.clone()).await.unwrap(), done);
    for target_column in [KanbanColumn::BlockedFailed, KanbanColumn::Backlog] {
        assert_eq!(
            f.board
                .move_card(MoveCardInput {
                    target_column,
                    ..movement.clone()
                })
                .await
                .unwrap_err()
                .code,
            TriageErrorCode::ReviewConflict
        );
    }
    assert_eq!(count(&f.pool, "SELECT count(*) FROM audit_log").await, 1);
    assert_eq!(
        count(
            &f.pool,
            "SELECT count(*) FROM durable_jobs WHERE payload->>'mode'='resume'"
        )
        .await,
        1
    );
    let approved = f
        .svc
        .resume_run(ResumeWorkflowRunInput {
            expected_node_id: Some("g2".into()),
            approval_idempotency_key: None,
            ..approval(&f, id)
        })
        .await
        .unwrap();
    assert_eq!(count(&f.pool,"SELECT count(*) FROM workflow_approval_decisions WHERE approval_idempotency_key LIKE 'api-auto:%'").await,1);
    assert_eq!(f.execute(&g1).await.unwrap(), approved);
    assert_eq!(f.execute(&trigger).await.unwrap(), approved);
    let g2 = f.next().await;
    let completed = f.execute(&g2).await.unwrap();
    assert_eq!(completed.run.status, WorkflowRunStatus::Completed);
    assert_eq!(f.execute(&g1).await.unwrap(), completed);
    assert_eq!(f.execute(&trigger).await.unwrap(), completed);
    cleanup(&f.pool).await;
}
