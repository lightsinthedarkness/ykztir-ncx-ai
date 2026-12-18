//! F3.3. Schema-per-test PostgreSQL with a controllable vector destination.
use axum::{
    extract::{Path, State},
    Json,
};
use chrono::{DateTime, TimeZone, Utc};
use serde_json::Value;
use sop_core::{
    AssetReviewStatus, CaptionStatus, ExtractedAsset, IngestResult, SopChunk, SopMetadata,
    SopSegment, SourceType,
};
use sop_memory_rag::{
    store::{inspect_payloads, DocumentVersionInspection},
    ChunkPayload, SopMemoryError, SopMemoryErrorCode, SopVectorStore, UpsertOptions, UpsertReport,
};
use sqlx::{
    postgres::{PgConnectOptions, PgPoolOptions},
    AssertSqlSafe, PgPool,
};
use std::{
    collections::HashMap,
    num::NonZeroU32,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
};
use tokio::sync::Notify;
use triage_engine::{
    api::{
        handlers::{
            admin::{archive_document, register_ingest},
            feedback::{submit_session_feedback, SubmitFeedbackRequest},
        },
        ApiState,
    },
    automation::service::{outbox_kinds, ConsistencySyncConfig},
    db::InMemoryUserRepository,
    memory::{IncidentSummarySyncInput, SqlxTemporalMemoryRepository, TemporalMemoryService},
    state::VerdictKind,
    AppState, AuthUser, ChainedAuditSink, DurableJobKind as Kind, DurableJobRecord,
    IngestRegisterRequest, JwtConfig, JwtSigner, PostgresAuditStore, Principal, RateLimitConfig,
    RateLimiter, RequireAdmin, Role, SqlxAssetRepository, SqlxDocumentRepository,
    SqlxDurableJobRepository, SqlxFeedbackRepository, SqlxGapRepository, SqlxSessionRepository,
    StaticRetriever, TriageError, TriageErrorCode, MIGRATOR,
};
use uuid::Uuid;

#[derive(Default)]
struct Destination {
    points: Mutex<HashMap<String, Vec<ChunkPayload>>>,
    visited: Mutex<Vec<String>>,
    fail: AtomicBool,
    pause: AtomicBool,
    started: Notify,
    resume: Notify,
}

#[async_trait::async_trait]
impl SopVectorStore for Destination {
    async fn ensure_collection(&self) -> Result<(), SopMemoryError> {
        Ok(())
    }
    async fn health_check(&self) -> Result<(), SopMemoryError> {
        Ok(())
    }
    async fn upsert_ingest_result(
        &self,
        _: &IngestResult,
        _: UpsertOptions,
    ) -> Result<UpsertReport, SopMemoryError> {
        panic!("unexpected unversioned mutation")
    }
    async fn upsert_revision(
        &self,
        result: &IngestResult,
        _: UpsertOptions,
        seq: i64,
    ) -> Result<UpsertReport, SopMemoryError> {
        if self.fail.swap(false, Ordering::SeqCst) {
            return Err(SopMemoryError::new(
                SopMemoryErrorCode::QdrantUnavailable,
                "injected",
            ));
        }
        if self.pause.swap(false, Ordering::SeqCst) {
            self.started.notify_one();
            self.resume.notified().await;
        }
        let points = result
            .chunks
            .iter()
            .map(|c| {
                let mut v = serde_json::to_value(c).unwrap();
                v["lexical_text"] = "".into();
                v["ingest_run_id"] = "fixture".into();
                v["strict_tokens"] = Value::Array(vec![]);
                let mut p: ChunkPayload = serde_json::from_value(v).unwrap();
                assert_eq!(p.revision_seq, 0);
                p.revision_seq = seq;
                p.content_sha256 = sop_core::sha256_text(&p.content);
                p
            })
            .collect();
        let old = self
            .points
            .lock()
            .unwrap()
            .insert(result.metadata.doc_id.clone(), points);
        Ok(UpsertReport {
            points_upserted: result.chunks.len(),
            points_deactivated: old.map_or(0, |v| v.len() as u64),
            points_pruned: 0,
        })
    }
    async fn archive_document(&self, id: &str, _: DateTime<Utc>) -> Result<u64, SopMemoryError> {
        Ok(self
            .points
            .lock()
            .unwrap()
            .remove(id)
            .map_or(0, |v| v.len() as u64))
    }
    async fn active_version(&self, id: &str) -> Result<Option<NonZeroU32>, SopMemoryError> {
        Ok(self
            .points
            .lock()
            .unwrap()
            .get(id)
            .and_then(|v| v.iter().map(|p| p.doc_version).max()))
    }
    async fn inspect_document_versions(
        &self,
        id: &str,
    ) -> Result<Vec<DocumentVersionInspection>, SopMemoryError> {
        self.visited.lock().unwrap().push(id.into());
        inspect_payloads(
            self.points
                .lock()
                .unwrap()
                .get(id)
                .cloned()
                .unwrap_or_default(),
        )
    }
}

struct Fixture {
    pool: PgPool,
    schema: String,
    state: ApiState,
    actor: Principal,
    session: Uuid,
    v: Arc<Destination>,
    _root: tempfile::TempDir,
}
impl Fixture {
    async fn new() -> Option<Self> {
        let url = std::env::var("TRIAGE_TEST_DATABASE_URL").ok()?;
        let schema = format!("f33_{}", Uuid::new_v4().simple());
        let pool = PgPoolOptions::new()
            .max_connections(8)
            .connect_with(
                url.parse::<PgConnectOptions>()
                    .unwrap()
                    .options([("search_path", schema.as_str())]),
            )
            .await
            .unwrap();
        sqlx::query(AssertSqlSafe(format!("CREATE SCHEMA {schema}")))
            .execute(&pool)
            .await
            .unwrap();
        MIGRATOR.run(&pool).await.unwrap();
        let actor = Principal::new(Uuid::new_v4(), "fixture", Role::AdminSop, Uuid::new_v4());
        let session = Uuid::new_v4();
        sqlx::query("INSERT INTO users(user_id,username,password_hash,role) VALUES($1,'fixture','disabled','admin_sop')").bind(actor.user_id).execute(&pool).await.unwrap();
        sqlx::query(
            "INSERT INTO triage_sessions(session_id,user_id,stage) VALUES($1,$2,'INTERVIEW')",
        )
        .bind(session)
        .bind(actor.user_id)
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query("INSERT INTO triage_messages(message_id,session_id,turn_index,role,content) VALUES($1,$2,0,'assistant','fixture')").bind(Uuid::new_v4()).bind(session).execute(&pool).await.unwrap();
        let audit = Arc::new(ChainedAuditSink::new(Arc::new(PostgresAuditStore::new(
            pool.clone(),
        ))));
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
        let v = Arc::new(Destination::default());
        let state = ApiState::new(auth, root.path().to_owned())
            .with_dependencies(
                Arc::new(SqlxDocumentRepository::new(pool.clone())),
                Arc::new(SqlxAssetRepository::new(pool.clone())),
                Arc::new(SqlxGapRepository::new(pool.clone())),
            )
            .with_sessions(Arc::new(SqlxSessionRepository::new(pool.clone())))
            .with_feedback(Arc::new(SqlxFeedbackRepository::new(pool.clone())))
            .with_jobs(Arc::new(SqlxDurableJobRepository::new(pool.clone())))
            .with_temporal_memory(Arc::new(TemporalMemoryService::new(
                Arc::new(SqlxTemporalMemoryRepository::new(pool.clone())),
                audit,
                None,
            )))
            .with_retrieval(Arc::new(StaticRetriever::default()), v.clone());
        Some(Self {
            pool,
            schema,
            state,
            actor,
            session,
            v,
            _root: root,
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
    async fn sql(&self, query: &'static str) {
        sqlx::query(query).execute(&self.pool).await.unwrap();
    }
    async fn count(&self, query: &'static str) -> i64 {
        sqlx::query_scalar(query)
            .fetch_one(&self.pool)
            .await
            .unwrap()
    }
    async fn register(&self, id: &str, version: u32) -> Result<Value, TriageError> {
        let mut c = chunk(id, version);
        c.content = "step one".into();
        let mut other = c.clone();
        other.chunk_id.push('b');
        other.chunk_index = 1;
        other.content = "step two".into();
        let mut assets = vec![];
        if id == "atomic" {
            let file = self.state.assets_root.join("step1.png");
            std::fs::write(file, b"fixture").unwrap();
            assets.push(asset(id, version, "local://step1.png".into()));
            c.content = ["step -storepass", "fixtureSensitive"].join(" ");
        }
        let ingest = IngestResult {
            metadata: metadata(id, version),
            chunks: vec![c, other],
            assets,
        };
        let (status, Json(body)) = register_ingest(
            State(self.state.clone()),
            RequireAdmin(self.actor.clone()),
            Default::default(),
            Json(IngestRegisterRequest {
                ingest,
                allow_version_rollback: true,
            }),
        )
        .await?;
        assert_eq!(status, 201);
        Ok(serde_json::to_value(body).unwrap())
    }
    async fn archive(&self, id: &str) -> Result<Value, TriageError> {
        let Json(body) = archive_document(
            State(self.state.clone()),
            RequireAdmin(self.actor.clone()),
            Default::default(),
            Path(id.to_owned()),
        )
        .await?;
        Ok(serde_json::to_value(body).unwrap())
    }
    async fn feedback(&self) -> Result<Uuid, TriageError> {
        let body = SubmitFeedbackRequest {
            turn_index: 0,
            rating: "unhelpful".into(),
            reason_code: None,
            note: None,
        };
        Ok(submit_session_feedback(
            State(self.state.clone()),
            AuthUser(self.actor.clone()),
            Path(self.session),
            Default::default(),
            Json(body),
        )
        .await?
        .0
        .feedback_id)
    }
    async fn claim(&self) -> DurableJobRecord {
        self.state
            .jobs
            .claim_next("worker", &outbox_kinds(true, true), 60, Utc::now())
            .await
            .unwrap()
            .unwrap()
    }
    async fn apply(&self, j: &DurableJobRecord) -> Result<bool, TriageError> {
        self.state
            .automation_service()
            .execute_outbox(j, "worker")
            .await
    }
    async fn complete(&self, j: &DurableJobRecord) {
        assert!(self
            .state
            .jobs
            .complete(j.job_id, "worker", j.attempts, Utc::now())
            .await
            .unwrap());
    }
    async fn drain(&self) {
        self.sql(
            "UPDATE durable_jobs SET run_after=now()-interval '1 minute' WHERE status='queued'",
        )
        .await;
        while let Some(j) = self
            .state
            .jobs
            .claim_next("worker", &outbox_kinds(true, true), 60, Utc::now())
            .await
            .unwrap()
        {
            assert!(self.apply(&j).await.unwrap());
            self.complete(&j).await;
        }
    }
    async fn incident(&self) {
        let result = self
            .state
            .temporal_memory
            .sync_incident_summary(IncidentSummarySyncInput {
                session_id: self.session,
                segment: SopSegment::Ebis,
                verdict_kind: VerdictKind::NoSopMatch,
                symptom: None,
                component: Some("gateway".into()),
                error_codes: vec!["ORA-00942".into()],
                cited_docs: vec![],
                reply_excerpt: "fixture".into(),
                valid_at: Utc::now(),
                actor_user_id: None,
                request_id: None,
            })
            .await
            .unwrap();
        assert!(result.created_edges > 0);
    }
}
fn metadata(doc_id: &str, version: u32) -> SopMetadata {
    SopMetadata {
        doc_id: doc_id.to_string(),
        source_filename: "SOP Config HTTPS Ebis.docx".to_string(),
        source_file_sha256: "0".repeat(64),
        segment: SopSegment::Ebis,
        source_type: SourceType::Sop,
        doc_version: NonZeroU32::new(version).expect("non-zero"),
        is_active: true,
        valid_from: Utc
            .with_ymd_and_hms(2026, 11, 30, 1, 0, 0)
            .single()
            .expect("timestamp"),
        valid_until: None,
        role_acl: vec!["user_kantor".to_string(), "admin_sop".to_string()],
    }
}

fn chunk(doc_id: &str, version: u32) -> SopChunk {
    SopChunk {
        chunk_id: format!("{doc_id}-c0"),
        chunk_index: 0,
        doc_id: doc_id.to_string(),
        source_filename: "SOP Config HTTPS Ebis.docx".to_string(),
        source_file_sha256: "0".repeat(64),
        segment: SopSegment::Ebis,
        source_type: SourceType::Sop,
        doc_version: NonZeroU32::new(version).expect("non-zero"),
        is_active: true,
        valid_from: Utc::now(),
        valid_until: None,
        role_acl: vec!["user_kantor".to_string()],
        section_path: vec!["Konfigurasi".to_string()],
        section_heading: "Konfigurasi HTTPS".to_string(),
        content: "Langkah konfigurasi HTTPS Ebis.".to_string(),
        has_code_or_cli: false,
        oversized_atomic_split: false,
        asset_ids: Vec::new(),
        asset_captions: Vec::new(),
        content_sha256: "a".repeat(64),
        source_span: None,
    }
}

fn asset(doc_id: &str, version: u32, storage_uri: String) -> ExtractedAsset {
    ExtractedAsset {
        asset_id: format!("{doc_id}:v{version}:img0"),
        doc_id: doc_id.to_string(),
        doc_version: NonZeroU32::new(version).expect("non-zero"),
        filename: "step1.png".to_string(),
        mime_type: "image/png".to_string(),
        storage_uri,
        caption: "halaman konfigurasi".to_string(),
        caption_status: CaptionStatus::Ok,
        review_status: AssetReviewStatus::PendingReview,
        section_path: vec!["Konfigurasi".to_string()],
        section_heading: "Konfigurasi".to_string(),
        block_index: 0,
        order_index: 0,
    }
}

#[tokio::test]
async fn pg_outbox_atomic_with_sop_and_feedback_mutations() {
    let Some(f) = Fixture::new().await else {
        return;
    };
    f.sql("ALTER TABLE durable_jobs ADD CONSTRAINT injected CHECK(job_kind='outbox_feedback_invalidate')").await;
    assert!(f.register("atomic", 1).await.is_err());
    assert!(f.feedback().await.is_err());
    assert_eq!(f.count("SELECT (SELECT count(*) FROM sop_documents)+(SELECT count(*) FROM sop_assets)+(SELECT count(*) FROM sop_revision_outbox_payloads)+(SELECT count(*) FROM triage_feedback)+(SELECT count(*) FROM audit_log)+(SELECT count(*) FROM durable_jobs)+(SELECT count(*) FROM temporal_episodes)").await,0);
    f.sql("ALTER TABLE durable_jobs DROP CONSTRAINT injected")
        .await;
    // Fail at the very last write, with the payload, assets and both
    // feedback jobs already staged. The transaction must remove them all.
    f.sql("ALTER TABLE audit_log ADD CONSTRAINT injected CHECK(false)")
        .await;
    assert!(f.register("atomic", 1).await.is_err());
    assert!(f.feedback().await.is_err());
    assert_eq!(f.count("SELECT (SELECT count(*) FROM sop_documents)+(SELECT count(*) FROM sop_assets)+(SELECT count(*) FROM sop_revision_outbox_payloads)+(SELECT count(*) FROM triage_feedback)+(SELECT count(*) FROM durable_jobs)").await,0);
    f.sql("ALTER TABLE audit_log DROP CONSTRAINT injected")
        .await;
    let body = f.register("atomic", 1).await.unwrap();
    assert_eq!(body["assets_registered"], 1);
    assert_eq!(f.count("SELECT count(*) FROM sop_assets").await, 1);
    assert_eq!(f.count("SELECT count(*) FROM sop_documents d JOIN sop_revision_outbox_payloads p USING(doc_id,revision_seq) WHERE p.content_sha256=d.content_sha256 AND d.chunk_count=2").await,1);
    for key in ["points_upserted", "points_deactivated", "points_pruned"] {
        assert_eq!(body[key], 0);
    }
    assert_eq!(body["sync_status"], "queued");
    assert_eq!(body["revision_seq"], 1);
    let job = Uuid::parse_str(body["outbox_job_id"].as_str().unwrap()).unwrap();
    assert_eq!(
        sqlx::query_scalar::<_, Uuid>(
            "SELECT job_id FROM durable_jobs WHERE job_kind='outbox_sop_revision_sync'"
        )
        .fetch_one(&f.pool)
        .await
        .unwrap(),
        job
    );
    assert_eq!(f.count("SELECT count(*) FROM sop_revision_outbox_payloads WHERE scrubbed_chunks_json::text LIKE '%fixtureSensitive%'").await,0);
    assert_eq!(
        f.archive(" atomic").await.unwrap_err().code,
        TriageErrorCode::InvalidArgument
    );
    f.sql("ALTER TABLE durable_jobs ADD CONSTRAINT injected CHECK(job_kind<>'outbox_sop_archive_sync')").await;
    assert!(f.archive("atomic").await.is_err());
    assert_eq!(
        f.count("SELECT count(*) FROM sop_documents WHERE NOT is_archived AND revision_seq=1")
            .await,
        1
    );
    assert_eq!(f.count("SELECT count(*) FROM audit_log").await, 1);
    f.sql("ALTER TABLE durable_jobs DROP CONSTRAINT injected")
        .await;
    let a = f.archive("atomic").await.unwrap();
    assert_eq!(a["archived"], true);
    assert_eq!(a["points_deactivated"], 0);
    assert_eq!(a["sync_status"], "queued");
    assert_eq!(a["revision_seq"], 2);
    assert_ne!(a["outbox_job_id"], body["outbox_job_id"]);
    f.feedback().await.unwrap();
    assert_eq!(
        f.count("SELECT count(DISTINCT job_kind) FROM durable_jobs")
            .await,
        4
    );
    assert_eq!(f.count("SELECT count(*) FROM audit_log").await, 3);
    assert_eq!(
        f.count("SELECT count(*) FROM durable_jobs WHERE priority <> 10")
            .await,
        0
    );
    assert!(f.v.points.lock().unwrap().is_empty());
    assert_eq!(f.count("SELECT count(*) FROM temporal_episodes").await, 0);
    f.close().await;
}

#[tokio::test]
async fn pg_feedback_kanban_dedupe_beyond_100_cards() {
    let Some(f) = Fixture::new().await else {
        return;
    };
    f.incident().await;
    let id = f.feedback().await.unwrap();
    f.drain().await;
    assert_eq!(
        f.count("SELECT count(*) FROM temporal_edges WHERE invalid_at IS NULL")
            .await,
        0
    );
    f.sql("INSERT INTO kanban_cards(card_id,title,column_status,card_kind) SELECT gen_random_uuid(),'other','backlog','sop_gap' FROM generate_series(1,111)").await;
    f.sql("INSERT INTO kanban_cards(card_id,title,description,column_status,card_kind) SELECT gen_random_uuid(),'legacy',description,'backlog','sop_gap' FROM kanban_cards WHERE linked_feedback_id IS NOT NULL").await;
    assert_eq!(f.feedback().await.unwrap(), id);
    f.drain().await;
    assert_eq!(
        sqlx::query_scalar::<_, Uuid>(
            "SELECT linked_feedback_id FROM kanban_cards WHERE linked_feedback_id IS NOT NULL"
        )
        .fetch_one(&f.pool)
        .await
        .unwrap(),
        id
    );
    assert_eq!(
        f.count("SELECT count(*) FROM kanban_cards WHERE card_kind='sop_gap'")
            .await,
        113
    );
    f.close().await;
}

#[tokio::test]
async fn pg_sop_lifecycle_v1_v2_archive_transient_failure_recovery() {
    let Some(f) = Fixture::new().await else {
        return;
    };
    f.register("life", 1).await.unwrap();
    assert!(!outbox_kinds(false, false).contains(&Kind::OutboxSopArchiveSync));
    assert!(!outbox_kinds(false, false).contains(&Kind::OutboxSopRevisionSync));
    assert!(outbox_kinds(false, true).contains(&Kind::OutboxSopArchiveSync));
    assert!(f
        .state
        .jobs
        .claim_next("version-only", &outbox_kinds(false, true), 60, Utc::now())
        .await
        .unwrap()
        .is_none());
    let j = f.claim().await;
    let mut malformed = j.clone();
    malformed
        .payload
        .as_object_mut()
        .unwrap()
        .remove("doc_version");
    assert_eq!(
        f.apply(&malformed).await.unwrap_err().code,
        TriageErrorCode::InvalidArgument
    );
    f.v.fail.store(true, Ordering::SeqCst);
    assert!(f.apply(&j).await.is_err());
    f.sql("ALTER TABLE temporal_episodes ADD CONSTRAINT injected CHECK(false)")
        .await;
    assert!(f.apply(&j).await.is_err());
    f.sql("ALTER TABLE temporal_episodes DROP CONSTRAINT injected")
        .await;
    assert!(f.apply(&j).await.unwrap());
    f.sql("UPDATE durable_jobs SET lease_expires_at=clock_timestamp() WHERE status='running'")
        .await;
    f.drain().await;
    assert_eq!(
        f.count("SELECT count(*) FROM temporal_edges WHERE invalid_at IS NULL")
            .await,
        1
    );
    assert_eq!(
        f.count("SELECT count(*) FROM automation_sync_cursors")
            .await,
        0
    );
    let clean = f
        .state
        .automation_service()
        .consistency_tick(ConsistencySyncConfig::default())
        .await
        .unwrap();
    assert!(clean.converged && !clean.truncated);
    assert_eq!(
        (
            clean.scanned_count,
            clean.drift_count,
            clean.pending_repairs
        ),
        (1, 0, 0)
    );
    for (seq, version) in [(2, 2), (3, 1), (4, 1)] {
        assert_eq!(
            f.register("life", version).await.unwrap()["revision_seq"],
            seq
        );
        f.drain().await;
        let versions = f.v.inspect_document_versions("life").await.unwrap();
        assert_eq!(versions.len(), 1);
        assert_eq!(versions[0].version, version);
        assert_eq!(versions[0].max_revision_seq, seq);
        assert_eq!(
            f.count("SELECT count(*) FROM temporal_edges WHERE invalid_at IS NULL")
                .await,
            1
        );
    }
    assert_eq!(f.archive("life").await.unwrap()["revision_seq"], 5);
    f.drain().await;
    assert_eq!(
        f.count("SELECT count(*) FROM temporal_edges WHERE invalid_at IS NULL")
            .await,
        0
    );
    assert!(f.v.points.lock().unwrap().is_empty());
    assert!(f.count("SELECT count(*) FROM audit_log WHERE event_type='DOCUMENT_VECTOR_SYNCED' AND payload->>'points_upserted'='2'").await>0);
    assert_eq!(f.count("SELECT count(*) FROM audit_log WHERE event_type='DOCUMENT_VECTOR_SYNCED' AND payload->>'points_deactivated'='2' AND payload->>'revision_seq'='5'").await,1);
    f.sql("UPDATE temporal_edges SET invalid_at=NULL WHERE doc_id='life' AND doc_version=2")
        .await;
    assert!(!f
        .state
        .temporal_memory
        .sop_edges_match("life", None)
        .await
        .unwrap());
    f.close().await;
}

#[tokio::test]
async fn pg_outbox_ignores_stale_v1_event_after_v2_or_archive() {
    let Some(f) = Fixture::new().await else {
        return;
    };
    for (id, archive) in [("first", false), ("second", true)] {
        f.register(id, 1).await.unwrap();
        let first = f.claim().await;
        f.v.pause.store(true, Ordering::SeqCst);
        let concurrent = async {
            f.v.started.notified().await;
            if archive {
                f.archive(id).await.unwrap();
            } else {
                f.register(id, 2).await.unwrap();
            }
            let newer = f.claim().await;
            assert!(!f.apply(&newer).await.unwrap());
            assert_eq!(f.count("SELECT count(*) FROM durable_jobs WHERE status='queued' AND attempts=0 AND last_error_code IS NULL").await,1);
            // Model a newer acknowledgement before the delayed write returns.
            // No queued job remains to mask a missing post-write repair.
            f.sql("UPDATE durable_jobs SET status='completed',finished_at=now() WHERE status='queued'").await;
            f.v.resume.notify_one();
        };
        let (done, ()) = tokio::time::timeout(std::time::Duration::from_secs(20), async {
            tokio::join!(f.apply(&first), concurrent)
        })
        .await
        .unwrap();
        assert!(done.unwrap());
        assert_eq!(
            f.count("SELECT count(*) FROM durable_jobs WHERE status='queued'")
                .await,
            1
        );
        f.drain().await;
        assert!(f.apply(&first).await.unwrap());
        f.complete(&first).await;
        assert_eq!(
            f.v.active_version(id).await.unwrap(),
            if archive { None } else { NonZeroU32::new(2) }
        );
        assert_eq!(
            f.count(
                "SELECT count(*) FROM temporal_edges WHERE doc_version=1 AND invalid_at IS NULL"
            )
            .await,
            0
        );
    }
    f.archive("first").await.unwrap();
    let stale_archive = f.claim().await;
    assert_eq!(stale_archive.job_kind, Kind::OutboxSopArchiveSync);
    f.register("first", 3).await.unwrap();
    f.drain().await;
    assert!(f.apply(&stale_archive).await.unwrap());
    f.complete(&stale_archive).await;
    assert_eq!(
        f.v.active_version("first").await.unwrap(),
        NonZeroU32::new(3)
    );
    let memory = &f.state.temporal_memory;
    assert!(memory.sop_edges_match("first", Some(3)).await.unwrap());
    // Keep the valid v3 edge alongside a corrupt edge for the same source.
    f.sql("INSERT INTO temporal_edges(edge_id,episode_id,source_entity_id,target_entity_id,relation,fact,doc_id,doc_version,segment,role_acl,valid_at)
           SELECT gen_random_uuid(),episode_id,source_entity_id,target_entity_id,relation,fact,doc_id,NULL,segment,role_acl,valid_at
           FROM temporal_edges WHERE doc_id='first' AND invalid_at IS NULL").await;
    assert!(!memory.sop_edges_match("first", Some(3)).await.unwrap());
    f.sql("UPDATE temporal_edges SET doc_version=2 WHERE doc_id='first' AND doc_version IS NULL")
        .await;
    assert!(!memory.sop_edges_match("first", Some(3)).await.unwrap());
    f.close().await;
}

#[tokio::test]
async fn pg_consistency_sync_scans_over_200_with_dual_active_and_hash_parity() {
    let Some(f) = Fixture::new().await else {
        return;
    };
    let cfg = ConsistencySyncConfig {
        page_size: 50,
        max_pages_per_tick: 2,
    };
    assert_eq!(cfg.tick_budget(250), 10);
    assert_eq!(cfg.tick_budget(100_000), 200);
    for id in ["dual", "swap", "missing", "legacy"] {
        f.register(id, 2).await.unwrap();
    }
    f.drain().await;
    f.sql("INSERT INTO sop_documents(doc_id,source_filename,segment,source_type,role_acl,active_version,latest_ingested_version,valid_from,is_archived) SELECT 'arch-'||lpad(i::text,3,'0'),'a','EBIS','sop','[]',1,1,now(),true FROM generate_series(1,246) i").await;
    f.sql("DELETE FROM temporal_edges WHERE doc_id='missing'")
        .await;
    f.sql("DELETE FROM temporal_entities WHERE canonical_key='sop:missing:v2'")
        .await;
    f.sql("DELETE FROM sop_revision_outbox_payloads WHERE doc_id='legacy'")
        .await;
    f.sql("UPDATE sop_documents SET content_sha256=NULL WHERE doc_id='legacy'")
        .await;
    {
        let mut points = f.v.points.lock().unwrap();
        let mut old = points["dual"][0].clone();
        old.doc_version = NonZeroU32::new(1).unwrap();
        points.get_mut("dual").unwrap().push(old.clone());
        old.doc_id = "arch-001".into();
        points.insert(old.doc_id.clone(), vec![old]);
        let swapped = points.get_mut("swap").unwrap();
        let (a, b) = swapped.split_at_mut(1);
        std::mem::swap(&mut a[0].content, &mut b[0].content);
        std::mem::swap(&mut a[0].content_sha256, &mut b[0].content_sha256);
        assert!(inspect_payloads(vec![a[0].clone(), a[0].clone()]).is_err());
    }
    f.incident().await;
    f.feedback().await.unwrap();
    f.sql("UPDATE durable_jobs SET status='completed' WHERE job_kind LIKE 'outbox_feedback_%'")
        .await;
    let tick = || async {
        f.state
            .automation_service()
            .consistency_tick(cfg)
            .await
            .unwrap()
    };
    for n in [100, 200, 250] {
        let r = tick().await;
        if n < 250 {
            assert_eq!(
                f.count("SELECT scanned_count FROM automation_sync_cursors")
                    .await,
                n as i64
            );
        }
        assert_eq!(r.scanned_count, n);
        assert!(!r.converged);
        if n == 250 {
            assert_eq!(r.drift_count, 5);
            assert_eq!(r.pending_repairs, 6);
        }
    }
    assert_eq!(
        f.count("SELECT count(*) FROM audit_log WHERE event_type='CONSISTENCY_REPAIR_ENQUEUED'")
            .await,
        6
    );
    let visits = f.v.visited.lock().unwrap().clone();
    assert_eq!(visits.len(), 250);
    assert_eq!(
        visits
            .iter()
            .collect::<std::collections::HashSet<_>>()
            .len(),
        250
    );
    assert_eq!(
        f.count("SELECT count(*) FROM audit_log WHERE event_type='LEGACY_HASH_BACKFILLED'")
            .await,
        1
    );
    f.drain().await;
    assert_eq!(
        f.count("SELECT count(*) FROM temporal_episodes WHERE source_ref='doc:missing:v2'")
            .await,
        1
    );
    assert_eq!(
        f.count(
            "SELECT count(*) FROM temporal_edges WHERE doc_id='missing' AND invalid_at IS NULL"
        )
        .await,
        1
    );
    assert_eq!(
        f.count("SELECT count(*) FROM kanban_cards WHERE linked_feedback_id IS NOT NULL")
            .await,
        1
    );
    assert_eq!(f.count("SELECT count(*) FROM temporal_edges e JOIN temporal_episodes ep USING(episode_id) WHERE episode_kind='incident_summary' AND e.invalid_at IS NULL").await,0);
    for n in [100, 200, 250] {
        let r = tick().await;
        assert_eq!(r.scanned_count, n);
        assert_eq!(r.converged, n == 250);
        assert_eq!(r.truncated, n != 250);
        assert_eq!(
            (r.drift_count, r.pending_repairs, r.unrepairable_drift_count),
            (0, 0, 0)
        );
    }
    f.v.points.lock().unwrap().get_mut("legacy").unwrap()[0]
        .content
        .push('!');
    let mut last = tick().await;
    for _ in 1..10 {
        if last.cap_exceeded {
            break;
        }
        last = tick().await;
    }
    assert!(last.cap_exceeded && last.truncated && !last.converged);
    assert!(last.unrepairable_drift_count > 0);
    assert_eq!(f.count("SELECT count(*) FROM automation_sync_cursors WHERE cursor_value::jsonb->>'after'='arch-100'").await,1);
    let resumed = tick().await;
    assert_eq!(resumed.scanned_count, 200);
    assert!(!resumed.converged);
    assert_eq!(f.count("SELECT count(*) FROM kanban_cards WHERE description LIKE '%LEGACY_PAYLOAD_MISSING_MANUAL_REINGEST%'").await,1);
    assert_eq!(
        f.count("SELECT count(*) FROM audit_log WHERE event_type='CONSISTENCY_SYNC_CAP_EXCEEDED'")
            .await,
        1
    );
    // The resumed suffix still contains the tampered legacy document.
    f.sql("UPDATE sop_documents SET content_sha256=NULL WHERE doc_id='legacy'")
        .await;
    let suffix = tick().await;
    assert_eq!(suffix.scanned_count, 250);
    assert_eq!(suffix.unrepairable_drift_count, 1);
    assert_eq!(
        f.count(
            "SELECT count(*) FROM sop_documents WHERE doc_id='legacy' AND content_sha256 IS NULL"
        )
        .await,
        1
    );
    f.close().await;
}
