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
    automation::service::outbox_kinds,
    db::InMemoryUserRepository,
    memory::{IncidentSummarySyncInput, SqlxTemporalMemoryRepository, TemporalMemoryService},
    state::VerdictKind,
    AppState, AuthUser, ChainedAuditSink, DurableJobRecord, IngestRegisterRequest, JwtConfig,
    JwtSigner, PostgresAuditStore, Principal, RateLimitConfig, RateLimiter, RequireAdmin, Role,
    SqlxAssetRepository, SqlxDocumentRepository, SqlxDurableJobRepository, SqlxFeedbackRepository,
    SqlxGapRepository, SqlxSessionRepository, StaticRetriever, TriageError, MIGRATOR,
};
use uuid::Uuid;

#[derive(Default)]
pub struct Destination {
    pub points: Mutex<HashMap<String, Vec<ChunkPayload>>>,
    pub visited: Mutex<Vec<String>>,
    pub fail: AtomicBool,
    pub pause: AtomicBool,
    pub pause_scan: AtomicBool,
    pub fail_scan: AtomicBool,
    pub started: Notify,
    pub resume: Notify,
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
        if self.pause_scan.swap(false, Ordering::SeqCst) {
            self.started.notify_one();
            self.resume.notified().await;
        }
        if self.fail_scan.swap(false, Ordering::SeqCst) {
            return Err(SopMemoryError::new(
                SopMemoryErrorCode::QdrantUnavailable,
                "injected scan failure",
            ));
        }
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

pub struct Fixture {
    pub pool: PgPool,
    pub schema: String,
    pub state: ApiState,
    pub actor: Principal,
    pub session: Uuid,
    pub v: Arc<Destination>,
    _root: tempfile::TempDir,
}
impl Fixture {
    pub async fn new() -> Option<Self> {
        Self::with_pool_size(8).await
    }
    pub async fn with_pool_size(size: u32) -> Option<Self> {
        let url = std::env::var("TRIAGE_TEST_DATABASE_URL").ok()?;
        let schema = format!("f33_{}", Uuid::new_v4().simple());
        let pool = PgPoolOptions::new()
            .max_connections(size)
            .connect_with(
                url.parse::<PgConnectOptions>()
                    .unwrap()
                    .application_name(&schema)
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
    // A database barrier, specific to this test schema even under parallel runs.
    pub async fn blocked_on(&self, blocker: i32) -> i32 {
        tokio::time::timeout(std::time::Duration::from_secs(10), async {
            loop {
                if let Some(pid) = sqlx::query_scalar(
                    "SELECT pid FROM pg_stat_activity
                    WHERE application_name=$1 AND $2=ANY(pg_blocking_pids(pid))",
                )
                .bind(&self.schema)
                .bind(blocker)
                .fetch_optional(&self.pool)
                .await
                .unwrap()
                {
                    return pid;
                }
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("worker never reached PostgreSQL barrier")
    }
    pub async fn audit_barrier(&self) -> (sqlx::Transaction<'static, sqlx::Postgres>, i32) {
        use triage_engine::audit::chain::{AUDIT_LOCK_NS, CHAIN_LOCK_NAME};
        let mut tx = self.pool.begin().await.unwrap();
        let pid = sqlx::query_scalar(
            "SELECT pg_backend_pid() FROM pg_advisory_xact_lock($1::int4,hashtext($2))",
        )
        .bind(AUDIT_LOCK_NS)
        .bind(CHAIN_LOCK_NAME)
        .fetch_one(&mut *tx)
        .await
        .unwrap();
        (tx, pid)
    }
    pub async fn close(self) {
        sqlx::query(AssertSqlSafe(format!(
            "DROP SCHEMA {} CASCADE",
            self.schema
        )))
        .execute(&self.pool)
        .await
        .unwrap();
        self.pool.close().await;
    }
    pub async fn sql(&self, query: &'static str) {
        sqlx::query(query).execute(&self.pool).await.unwrap();
    }
    pub async fn count(&self, query: &'static str) -> i64 {
        sqlx::query_scalar(query)
            .fetch_one(&self.pool)
            .await
            .unwrap()
    }
    pub async fn register(&self, id: &str, version: u32) -> Result<Value, TriageError> {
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
    pub async fn archive(&self, id: &str) -> Result<Value, TriageError> {
        let Json(body) = archive_document(
            State(self.state.clone()),
            RequireAdmin(self.actor.clone()),
            Default::default(),
            Path(id.to_owned()),
        )
        .await?;
        Ok(serde_json::to_value(body).unwrap())
    }
    pub async fn feedback(&self) -> Result<Uuid, TriageError> {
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
    pub async fn claim(&self) -> DurableJobRecord {
        self.state
            .jobs
            .claim_next("worker", &outbox_kinds(true, true), 60, Utc::now())
            .await
            .unwrap()
            .unwrap()
    }
    pub async fn apply(&self, j: &DurableJobRecord) -> Result<bool, TriageError> {
        self.state
            .automation_service()
            .execute_outbox(j, "worker")
            .await
    }
    pub async fn complete(&self, j: &DurableJobRecord) {
        assert!(self
            .state
            .jobs
            .complete(j.job_id, "worker", j.attempts, Utc::now())
            .await
            .unwrap());
    }
    pub async fn drain(&self) {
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
    pub async fn incident(&self) {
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
