//! F3.2. Each test owns its schema. The live gate supplies TRIAGE_TEST_DATABASE_URL.
use chrono::{DateTime, Duration, Utc};
use sqlx::{
    postgres::{PgConnectOptions, PgPoolOptions},
    AssertSqlSafe, PgPool,
};
use std::sync::Arc;
use triage_engine::{
    audit::{events::ChainedAuditSink, store_postgres::PostgresAuditStore},
    error::TriageErrorCode,
    kanban::{
        run_auto_triage_tick, AutoTriageClaim, CardInvestigationDeps, KanbanColumn, KanbanService,
        MoveCardInput, SqlxKanbanRepository, UpdateCardInput,
    },
    memory::{InMemoryTemporalMemoryRepository, TemporalMemoryService},
    StaticRetriever, MIGRATOR,
};
use uuid::Uuid;

struct Fixture {
    pool: PgPool,
    schema: String,
    svc: Arc<KanbanService>,
    now: DateTime<Utc>,
}

impl Fixture {
    async fn new() -> Option<Self> {
        let url = std::env::var("TRIAGE_TEST_DATABASE_URL").ok()?;
        let schema = format!("f32_{}", Uuid::new_v4().simple());
        let options = url
            .parse::<PgConnectOptions>()
            .unwrap()
            .options([("search_path", schema.as_str())]);
        let pool = PgPoolOptions::new()
            .max_connections(5)
            .connect_with(options)
            .await
            .unwrap();
        sqlx::query(AssertSqlSafe(format!("CREATE SCHEMA {schema}")))
            .execute(&pool)
            .await
            .unwrap();
        MIGRATOR.run(&pool).await.unwrap();
        let svc = Arc::new(KanbanService::new(
            Arc::new(SqlxKanbanRepository::new(pool.clone())),
            Arc::new(ChainedAuditSink::new(Arc::new(PostgresAuditStore::new(
                pool.clone(),
            )))),
        ));
        Some(Self {
            pool,
            schema,
            svc,
            now: "2025-01-01T00:00:00Z".parse().unwrap(),
        })
    }

    async fn close(self) {
        sqlx::query(AssertSqlSafe(format!(
            "DROP SCHEMA {} CASCADE",
            self.schema
        )))
        .execute(&self.pool)
        .await
        .unwrap();
        self.pool.close().await;
    }

    async fn seed(&self, age_ms: i64) -> Uuid {
        let id = Uuid::new_v4();
        sqlx::query("INSERT INTO kanban_cards(card_id,title,description,column_status,labels,created_at) VALUES ($1,'Example','original','backlog',ARRAY['auto-triage'],$2)")
            .bind(id).bind(self.now-Duration::milliseconds(age_ms)).execute(&self.pool).await.unwrap();
        id
    }

    async fn claim(&self) -> AutoTriageClaim {
        self.svc
            .claim_auto_triage_card("first", self.now)
            .await
            .unwrap()
            .unwrap()
    }

    async fn expire(&self, id: Uuid) {
        let rows = sqlx::query("UPDATE kanban_cards SET auto_triage_lease_until=clock_timestamp() WHERE card_id=$1 AND auto_triage_lease_owner IS NOT NULL")
            .bind(id).execute(&self.pool).await.unwrap();
        assert_eq!(rows.rows_affected(), 1);
    }

    async fn sweep(&self) -> Option<AutoTriageClaim> {
        self.svc
            .sweep_expired_auto_triage("second", self.now)
            .await
            .unwrap()
    }

    async fn counts(&self) -> (i64, i64) {
        sqlx::query_as(
            "SELECT (SELECT count(*) FROM audit_log),(SELECT count(*) FROM kanban_card_comments)",
        )
        .fetch_one(&self.pool)
        .await
        .unwrap()
    }

    async fn state(&self, id: Uuid) -> (String, i32, Option<Uuid>, bool) {
        sqlx::query_as("SELECT column_status,auto_triage_attempts,auto_triage_cycle_id,
             auto_triage_lease_owner IS NULL AND auto_triage_lease_until IS NULL AND auto_triage_attempt_id IS NULL
             FROM kanban_cards WHERE card_id=$1").bind(id).fetch_one(&self.pool).await.unwrap()
    }

    async fn reject_audit(&self, reject: bool) {
        let sql = if reject {
            "ALTER TABLE audit_log ADD CONSTRAINT fail_append CHECK (false) NOT VALID"
        } else {
            "ALTER TABLE audit_log DROP CONSTRAINT fail_append"
        };
        sqlx::query(sql).execute(&self.pool).await.unwrap();
    }

    async fn stale(&self, claim: &AutoTriageClaim) {
        let before = self.counts().await;
        let id = claim.card.card_id;
        let card = self.svc.get_card(id).await.unwrap();
        let state = self.state(id).await;
        assert_eq!(
            self.svc
                .complete_auto_triage(claim, "late", self.now)
                .await
                .unwrap_err()
                .code,
            TriageErrorCode::ReviewConflict
        );
        assert_eq!(
            self.svc
                .release_lease(claim, self.now)
                .await
                .unwrap_err()
                .code,
            TriageErrorCode::ReviewConflict
        );
        assert_eq!(
            self.svc
                .escalate_auto_triage(claim, "late", self.now)
                .await
                .unwrap_err()
                .code,
            TriageErrorCode::ReviewConflict
        );
        assert_eq!(self.svc.get_card(id).await.unwrap(), card);
        assert_eq!(self.state(id).await, state);
        assert_eq!(self.counts().await, before);
    }
}

#[tokio::test]
async fn pg_kanban_auto_triage_crash_recovery_after_claim_desc_comment() {
    let Some(f) = Fixture::new().await else {
        return;
    };
    let deps = CardInvestigationDeps {
        kanban: f.svc.clone(),
        retriever: Arc::new(StaticRetriever::default()),
        temporal_memory: Arc::new(TemporalMemoryService::new(
            Arc::new(InMemoryTemporalMemoryRepository::new()),
            Arc::new(triage_engine::audit::InMemoryAuditSink::new()),
            None,
        )),
        model: None,
        turn_timeout: std::time::Duration::from_secs(1),
    };
    for stage in 0..=2 {
        let id = f.seed(0).await;
        let old = f.claim().await;
        assert_eq!(old.card.card_id, id);
        let cycle = old.cycle_id;
        let marker = format!("<!-- auto_triage_cycle:{cycle} -->");
        let key = format!("auto_triage:{id}:{cycle}");
        // Simulate already committed partial work from a crashed attempt.
        if stage >= 1 {
            sqlx::query("UPDATE kanban_cards SET description=$2 WHERE card_id=$1")
                .bind(id)
                .bind(format!("original\n{marker}\n[AI Investigation · saved]"))
                .execute(&f.pool)
                .await
                .unwrap();
        }
        if stage == 2 {
            let inserted = sqlx::query(
                "INSERT INTO kanban_card_comments(comment_id,card_id,author_kind,body,dedupe_key)
                 VALUES ($1,$2,'ai','saved',$3)
                 ON CONFLICT (card_id, dedupe_key) WHERE dedupe_key IS NOT NULL DO NOTHING",
            )
            .bind(Uuid::new_v4())
            .bind(id)
            .bind(&key)
            .execute(&f.pool)
            .await
            .unwrap();
            assert_eq!(inserted.rows_affected(), 1);
        }
        let mut wrong = old.clone();
        wrong.owner = "other".into();
        f.stale(&wrong).await;
        wrong = old.clone();
        wrong.attempt_id = Uuid::new_v4();
        f.stale(&wrong).await;
        if stage == 0 {
            // Force expiry between the comment and transition without timing sleeps.
            // Even the trigger's change must roll back with the rejected completion.
            sqlx::query(
                "CREATE FUNCTION expire_on_comment() RETURNS trigger LANGUAGE plpgsql AS $$
                 BEGIN
                    UPDATE kanban_cards SET auto_triage_lease_until=clock_timestamp()
                    WHERE card_id=NEW.card_id;
                    RETURN NEW;
                 END; $$",
            )
            .execute(&f.pool)
            .await
            .unwrap();
            sqlx::query(
                "CREATE TRIGGER expire_mid_write AFTER INSERT ON kanban_card_comments
                 FOR EACH ROW EXECUTE FUNCTION expire_on_comment()",
            )
            .execute(&f.pool)
            .await
            .unwrap();
            assert_eq!(
                f.svc
                    .complete_auto_triage(&old, "racing", f.now)
                    .await
                    .unwrap_err()
                    .code,
                TriageErrorCode::ReviewConflict
            );
            assert_eq!(f.counts().await, (1, 0));
            assert_eq!(f.svc.get_card(id).await.unwrap(), old.card);
            sqlx::query("DROP TRIGGER expire_mid_write ON kanban_card_comments")
                .execute(&f.pool)
                .await
                .unwrap();
            assert!(f.sweep().await.is_none());
        }
        f.expire(id).await;
        f.stale(&old).await;
        let result = run_auto_triage_tick(&deps, f.now).await.unwrap().unwrap();
        assert_eq!(result.card.card_id, id);
        assert_eq!(result.card.description.matches(&marker).count(), 1);
        assert_eq!(
            result.card.description.matches("[AI Investigation").count(),
            1
        );
        if stage >= 1 {
            assert!(result.card.description.contains("saved"));
        }
        if stage == 2 {
            assert_eq!(result.ai_comment.body, "saved");
        }
        assert_eq!(
            f.state(id).await,
            ("awaiting_approval".into(), 2, Some(cycle), true)
        );
        let rows: Vec<(String, String, Uuid)> = sqlx::query_as(
            "SELECT author_kind,dedupe_key,comment_id FROM kanban_card_comments WHERE card_id=$1",
        )
        .bind(id)
        .fetch_all(&f.pool)
        .await
        .unwrap();
        assert_eq!(rows, vec![("ai".into(), key, result.ai_comment.comment_id)]);
        f.stale(&old).await;
    }
    assert_eq!(f.counts().await, (9, 3));
    let chain = ChainedAuditSink::new(Arc::new(PostgresAuditStore::new(f.pool.clone())));
    let report = chain.chain().verify(1, None).await.unwrap();
    assert_eq!(report.first_broken_seq, None);
    assert_eq!(report.checked, 9);
    f.close().await;
}

#[tokio::test]
async fn pg_kanban_auto_triage_audit_failure_recovers_after_lease_expiry() {
    let Some(f) = Fixture::new().await else {
        return;
    };
    let id = f.seed(0).await;
    let mut locked = f.pool.begin().await.unwrap();
    sqlx::query("SELECT card_id FROM kanban_cards WHERE card_id=$1 FOR UPDATE")
        .bind(id)
        .execute(&mut *locked)
        .await
        .unwrap();
    assert!(tokio::time::timeout(
        std::time::Duration::from_secs(5),
        f.svc.claim_auto_triage_card("concurrent", f.now)
    )
    .await
    .unwrap()
    .unwrap()
    .is_none());
    locked.rollback().await.unwrap();
    f.reject_audit(true).await;
    assert!(f.svc.claim_auto_triage_card("first", f.now).await.is_err());
    assert_eq!(f.state(id).await, ("backlog".into(), 0, None, true));
    assert_eq!(f.counts().await, (0, 0));
    f.reject_audit(false).await;
    let old = f.claim().await;
    let active:bool=sqlx::query_scalar("SELECT auto_triage_lease_until > clock_timestamp() AND auto_triage_lease_until <= clock_timestamp()+interval '300 seconds' FROM kanban_cards")
        .fetch_one(&f.pool).await.unwrap();
    assert!(active);
    f.reject_audit(true).await;
    assert!(f
        .svc
        .complete_auto_triage(&old, "should roll back", f.now)
        .await
        .is_err());
    assert_eq!(f.svc.get_card(id).await.unwrap(), old.card);
    assert_eq!(
        f.state(id).await,
        ("in_progress".into(), 1, Some(old.cycle_id), false)
    );
    assert_eq!(f.counts().await, (1, 0));
    assert!(f.sweep().await.is_none());
    f.expire(id).await;
    let mut locked = f.pool.begin().await.unwrap();
    sqlx::query("SELECT card_id FROM kanban_cards WHERE card_id=$1 FOR UPDATE")
        .bind(id)
        .execute(&mut *locked)
        .await
        .unwrap();
    assert!(
        tokio::time::timeout(std::time::Duration::from_secs(5), f.sweep())
            .await
            .unwrap()
            .is_none()
    );
    locked.rollback().await.unwrap();
    assert!(f
        .svc
        .sweep_expired_auto_triage("second", f.now)
        .await
        .is_err());
    assert_eq!(f.counts().await, (1, 0));
    f.reject_audit(false).await;
    let next = f.sweep().await.unwrap();
    assert_eq!(next.owner, "second");
    assert_ne!(next.attempt_id, old.attempt_id);
    assert_eq!(next.cycle_id, old.cycle_id);
    assert_eq!(next.attempts, 2);
    f.stale(&old).await;
    let (card, comment) = f
        .svc
        .complete_auto_triage(&next, "done password=synthetic_canary", f.now)
        .await
        .unwrap();
    assert!(!comment.body.contains("synthetic_canary"));
    assert!(!card.description.contains("synthetic_canary"));
    assert_eq!(f.counts().await, (3, 1));
    assert_eq!(
        f.state(id).await,
        ("awaiting_approval".into(), 2, Some(old.cycle_id), true)
    );
    f.close().await;
}

#[tokio::test]
async fn pg_kanban_auto_triage_escalates_blocked_failed_after_max_attempts() {
    let Some(f) = Fixture::new().await else {
        return;
    };
    let id = f.seed(0).await;
    let first = f.claim().await;
    f.svc.release_lease(&first, f.now).await.unwrap();
    f.stale(&first).await;
    let second = f.sweep().await.unwrap();
    f.expire(id).await;
    let third = f.sweep().await.unwrap();
    assert_eq!(third.attempts, 3);
    assert_ne!(second.attempt_id, third.attempt_id);
    assert_eq!(third.cycle_id, first.cycle_id);
    f.stale(&second).await;
    f.expire(id).await;
    f.stale(&third).await;
    f.reject_audit(true).await;
    assert!(f
        .svc
        .sweep_expired_auto_triage("last", f.now)
        .await
        .is_err());
    // Claim, release and two recoveries survive the failed escalation.
    assert_eq!(f.counts().await, (4, 0));
    assert_eq!(
        f.state(id).await,
        ("in_progress".into(), 3, Some(first.cycle_id), false)
    );
    f.reject_audit(false).await;
    let (a, b) = tokio::join!(f.sweep(), f.sweep());
    assert!(a.is_none() && b.is_none() && f.sweep().await.is_none());
    assert_eq!(
        f.state(id).await,
        ("blocked_failed".into(), 3, Some(first.cycle_id), true)
    );
    assert_eq!(f.counts().await, (5, 1));
    let (key,author,body,note,err):(String,String,String,String,String)=sqlx::query_as(
        "SELECT dedupe_key,author_kind,body,review_note,auto_triage_last_error FROM kanban_card_comments JOIN kanban_cards USING(card_id)")
        .fetch_one(&f.pool).await.unwrap();
    assert_eq!(
        key,
        format!("auto_triage_escalated:{id}:{}", first.cycle_id)
    );
    assert_eq!(author, "system");
    assert!(!note.is_empty() && !err.is_empty() && !body.is_empty());
    let other = f.seed(0).await;
    let active = f.claim().await;
    f.svc
        .escalate_auto_triage(&active, "invalid password=synthetic_canary", f.now)
        .await
        .unwrap();
    f.stale(&active).await;
    assert_eq!(
        f.state(other).await,
        ("blocked_failed".into(), 1, Some(active.cycle_id), true)
    );
    let text:String=sqlx::query_scalar("SELECT body || review_note || auto_triage_last_error FROM kanban_card_comments JOIN kanban_cards USING(card_id) WHERE card_id=$1").bind(other).fetch_one(&f.pool).await.unwrap();
    assert!(!text.contains("synthetic_canary"));
    assert_eq!(f.counts().await, (7, 2));
    let actions: Vec<String> =
        sqlx::query_scalar("SELECT payload->>'action' FROM audit_log ORDER BY seq")
            .fetch_all(&f.pool)
            .await
            .unwrap();
    assert_eq!(
        actions,
        [
            "auto_triage_claimed",
            "auto_triage_released",
            "auto_triage_recovered",
            "auto_triage_recovered",
            "auto_triage_escalated",
            "auto_triage_claimed",
            "auto_triage_escalated",
        ]
    );
    f.close().await;
}

#[tokio::test]
async fn pg_kanban_sweeper_never_touches_human_in_progress_card() {
    let Some(f) = Fixture::new().await else {
        return;
    };
    let actor = Uuid::new_v4();
    sqlx::query("INSERT INTO users(user_id,username,password_hash,role) VALUES($1,'f32','$argon2id$v=19$m=4096,t=1,p=1$c2FsdA$aGFzaA','user_kantor')").bind(actor).execute(&f.pool).await.unwrap();
    let assigned = f.seed(20000).await;
    let manual = f.seed(20000).await;
    let archived = f.seed(20000).await;
    sqlx::query("UPDATE kanban_cards SET assignee_user_id=$2 WHERE card_id=$1")
        .bind(assigned)
        .bind(actor)
        .execute(&f.pool)
        .await
        .unwrap();
    sqlx::query("UPDATE kanban_cards SET column_status='in_progress' WHERE card_id=$1")
        .bind(manual)
        .execute(&f.pool)
        .await
        .unwrap();
    sqlx::query("UPDATE kanban_cards SET archived_at=now() WHERE card_id=$1")
        .bind(archived)
        .execute(&f.pool)
        .await
        .unwrap();
    assert!(f
        .svc
        .claim_auto_triage_card("worker", f.now)
        .await
        .unwrap()
        .is_none());
    assert!(f.sweep().await.is_none());
    assert_eq!(f.counts().await, (0, 0));
    assert_eq!(
        f.svc
            .oldest_unfinished_auto_triage_card_age_secs(f.now)
            .await
            .unwrap(),
        None
    );
    let id = f.seed(0).await;
    let first = f.claim().await;
    f.svc
        .update_card(UpdateCardInput {
            card_id: id,
            title: Some("Human".into()),
            description: None,
            priority: None,
            assignee_user_id: Some(Some(actor)),
            labels: None,
            due_at: None,
            chat_session_id: None,
            actor_user_id: Some(actor),
            request_id: None,
            now: f.now,
        })
        .await
        .unwrap();
    assert_eq!(
        f.state(id).await,
        ("in_progress".into(), 1, Some(first.cycle_id), true)
    );
    f.stale(&first).await;
    let id = f.seed(0).await;
    let second = f.claim().await;
    let movement = |target_column| MoveCardInput {
        card_id: id,
        target_column,
        position: None,
        review_note: None,
        actor_user_id: Some(actor),
        request_id: None,
        now: f.now,
    };
    f.svc
        .move_card(movement(KanbanColumn::InProgress))
        .await
        .unwrap();
    assert_eq!(
        f.state(id).await,
        ("in_progress".into(), 1, Some(second.cycle_id), true)
    );
    f.stale(&second).await;
    assert!(f.sweep().await.is_none());
    f.svc
        .move_card(movement(KanbanColumn::Backlog))
        .await
        .unwrap();
    assert_eq!(f.state(id).await, ("backlog".into(), 0, None, true));
    let third = f.claim().await;
    assert_ne!(third.cycle_id, second.cycle_id);
    f.expire(id).await;
    sqlx::query("UPDATE kanban_cards SET assignee_user_id=$2 WHERE card_id=$1")
        .bind(id)
        .bind(actor)
        .execute(&f.pool)
        .await
        .unwrap();
    assert!(f.sweep().await.is_none());
    assert_eq!(
        f.state(id).await,
        ("in_progress".into(), 1, Some(third.cycle_id), false)
    );
    assert_eq!(f.state(manual).await, ("in_progress".into(), 0, None, true));
    assert_eq!(f.state(assigned).await, ("backlog".into(), 0, None, true));
    assert_eq!(f.state(archived).await, ("backlog".into(), 0, None, true));
    f.close().await;
}

#[tokio::test]
async fn pg_kanban_oldest_auto_card_age_metric() {
    let Some(f) = Fixture::new().await else {
        return;
    };
    let age = || f.svc.oldest_unfinished_auto_triage_card_age_secs(f.now);
    assert_eq!(age().await.unwrap(), None);
    let ignored = f.seed(60000).await;
    sqlx::query("UPDATE kanban_cards SET labels='{}' WHERE card_id=$1")
        .bind(ignored)
        .execute(&f.pool)
        .await
        .unwrap();
    f.seed(-5000).await;
    assert_eq!(age().await.unwrap(), Some(0));
    let id = f.seed(42999).await;
    assert_eq!(age().await.unwrap(), Some(42));
    let first = f.claim().await;
    assert_eq!(first.card.card_id, id);
    assert_eq!(age().await.unwrap(), Some(42));
    f.expire(id).await;
    assert_eq!(age().await.unwrap(), Some(42));
    let next = f.sweep().await.unwrap();
    f.svc
        .complete_auto_triage(&next, "done", f.now)
        .await
        .unwrap();
    assert_eq!(age().await.unwrap(), Some(0));
    let last = f.claim().await;
    f.svc
        .complete_auto_triage(&last, "done", f.now)
        .await
        .unwrap();
    assert_eq!(age().await.unwrap(), None);
    f.close().await;
}
