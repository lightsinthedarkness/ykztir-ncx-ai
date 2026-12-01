//! Live end-to-end gate for Module #3 (Task 8).
//!
//! Every step below runs against the real stack on `lightvela-vm`: PostgreSQL with the
//! embedded migrations and SQLx repositories, Qdrant with the local BGE-M3 embedder, and the
//! OpenAI-compatible mistral.rs service. The test is env-gated rather than skipped by an
//! ignore attribute: when any of the four live variables is missing it prints a skip line and
//! returns, so
//! `cargo test --workspace` stays offline and reproducible on a workstation.

use std::num::NonZeroU32;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use base64::Engine as _;
use chrono::Utc;
use qdrant_client::Qdrant;
use serde_json::{json, Value};
use tower::ServiceExt;
use uuid::Uuid;

use sop_core::{
    sha256_bytes, sha256_text, AssetReviewStatus, CaptionStatus, ExtractedAsset, IngestResult,
    SopChunk, SopMetadata, SopSegment, SourceType,
};
use sop_memory_rag::{
    HybridRetriever, LocalBgem3Config, LocalBgem3Embedder, NoopReranker, QdrantGrpcTransport,
    QdrantSopStore, SopMemoryConfig, SopVectorStore,
};
use triage_engine::api::build_router;
use triage_engine::auth::AuthServiceConfig;
use triage_engine::{
    build_outbound_client, ApiState, AppState, Argon2Config, AuditSink, AuditStore, AuthService,
    ChainedAuditSink, Database, IngestRegisterRequest, JwtConfig, JwtSigner, LocalModelClient,
    LockoutConfig, OutboundClientConfig, PostgresAuditStore, RateLimitConfig, RateLimiter,
    SqlxAssetRepository, SqlxDocumentRepository, SqlxGapRepository, SqlxRefreshTokenRepository,
    SqlxSessionRepository, SqlxUserRepository, TriageModelClient,
};

const SKIP: &str = "skipping live triage E2E: TRIAGE_TEST_DATABASE_URL, QDRANT_TEST_URL, \
SOP_BGE_M3_DIR and TRIAGE_MODEL_BASE_URL must all be set";

const LIVE_PASSWORD: &str = "Sop-Tr1age-Live-Password";
const JWT_SECRET: &str = "live-e2e-jwt-secret-0123456789abcdef";
const TURN_TIMEOUT_SECS: u64 = 120;
const MODEL_TIMEOUT_MS: u64 = 120_000;

/// 1x1 transparent PNG: real image bytes, so the asset gate serves a decodable file.
const PNG_1X1_BASE64: &str =
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==";

struct LiveEnv {
    database_url: String,
    qdrant_url: String,
    bge_dir: PathBuf,
    model_base_url: String,
}

fn live_env() -> Option<LiveEnv> {
    let database_url = std::env::var("TRIAGE_TEST_DATABASE_URL").ok()?;
    let qdrant_url = std::env::var("QDRANT_TEST_URL").ok()?;
    let bge_dir = std::env::var("SOP_BGE_M3_DIR").ok()?;
    let model_base_url = std::env::var("TRIAGE_MODEL_BASE_URL").ok()?;
    if [&database_url, &qdrant_url, &bge_dir, &model_base_url]
        .iter()
        .any(|value| value.trim().is_empty())
    {
        return None;
    }
    Some(LiveEnv {
        database_url,
        qdrant_url,
        bge_dir: PathBuf::from(bge_dir),
        model_base_url,
    })
}

/// Resolves the served model id from `TRIAGE_MODEL_NAME` or `GET /v1/models`, falling back to
/// the mistral.rs default alias.
async fn resolve_model_name(env: &LiveEnv) -> String {
    if let Ok(raw) = std::env::var("TRIAGE_MODEL_NAME") {
        let trimmed = raw.trim();
        if !trimmed.is_empty() {
            return trimmed.to_string();
        }
    }
    let config = OutboundClientConfig {
        timeout_ms: 10_000,
        ..OutboundClientConfig::default()
    };
    if let Ok(client) = build_outbound_client(&config) {
        let url = format!("{}/v1/models", env.model_base_url.trim_end_matches('/'));
        if let Ok(response) = client.get(url).send().await {
            if let Ok(value) = response.json::<Value>().await {
                if let Some(id) = value["data"][0]["id"].as_str() {
                    if !id.trim().is_empty() {
                        return id.trim().to_string();
                    }
                }
            }
        }
    }
    "default".to_string()
}

/// First inference on CPU builds far more state than its prompt suggests (the cold request on
/// this VM measured about 60 s). Warm the engine before the first scored turn; failures are
/// ignored because the turns themselves still fail loudly if the service is unusable.
async fn warm_up_model(base_url: &str, model: &str) {
    let config = OutboundClientConfig {
        timeout_ms: MODEL_TIMEOUT_MS,
        ..OutboundClientConfig::default()
    };
    let Ok(client) = build_outbound_client(&config) else {
        return;
    };
    let body = json!({
        "model": model,
        "messages": [{ "role": "user", "content": "ping" }],
        "max_tokens": 8,
        "temperature": 0.0,
        "enable_thinking": false,
    });
    let url = format!("{}/v1/chat/completions", base_url.trim_end_matches('/'));
    let _ = client.post(url).json(&body).send().await;
}

/// Panic-safe Qdrant collection cleanup: the drop path spawns its own runtime because the test
/// future cannot await inside `Drop`.
struct CollectionCleanup {
    url: String,
    collection: String,
    cleaned: bool,
}

impl CollectionCleanup {
    async fn delete_now(&mut self) {
        if self.cleaned {
            return;
        }
        self.cleaned = true;
        if let Ok(client) = Qdrant::from_url(&self.url)
            .timeout(Duration::from_secs(5))
            .build()
        {
            let _ = client.delete_collection(&self.collection).await;
        }
    }
}

impl Drop for CollectionCleanup {
    fn drop(&mut self) {
        if self.cleaned {
            return;
        }
        let url = self.url.clone();
        let collection = self.collection.clone();
        let _ = std::thread::spawn(move || {
            if let Ok(runtime) = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            {
                runtime.block_on(async {
                    if let Ok(client) = Qdrant::from_url(&url)
                        .timeout(Duration::from_secs(5))
                        .build()
                    {
                        let _ = client.delete_collection(&collection).await;
                    }
                });
            }
        })
        .join();
    }
}

fn tiny_png() -> Vec<u8> {
    base64::engine::general_purpose::STANDARD
        .decode(PNG_1X1_BASE64)
        .expect("the PNG fixture is valid base64")
}

async fn write_asset(root: &Path, doc_id: &str, version: &str, filename: &str, bytes: &[u8]) {
    let dir = root.join(doc_id).join(version);
    tokio::fs::create_dir_all(&dir)
        .await
        .expect("create asset directory");
    tokio::fs::write(dir.join(filename), bytes)
        .await
        .expect("write asset file");
}

async fn insert_user(database: &Database, username: &str, role: &str) -> Uuid {
    let user_id = Uuid::new_v4();
    let password_hash = Argon2Config::fast()
        .hash_password(LIVE_PASSWORD)
        .expect("hash the live password");
    sqlx::query(
        "INSERT INTO users (user_id, username, password_hash, role) VALUES ($1, $2, $3, $4)",
    )
    .bind(user_id)
    .bind(username)
    .bind(password_hash)
    .bind(role)
    .execute(database.pool())
    .await
    .expect("insert the live user");
    user_id
}

async fn send(
    app: &axum::Router,
    method: &str,
    uri: &str,
    token: Option<&str>,
    body: Option<Value>,
) -> (StatusCode, axum::http::HeaderMap, Vec<u8>) {
    let mut builder = Request::builder().method(method).uri(uri);
    if let Some(token) = token {
        builder = builder.header("authorization", format!("Bearer {token}"));
    }
    let request = match body {
        Some(value) => builder
            .header("content-type", "application/json")
            .body(Body::from(serde_json::to_vec(&value).expect("json")))
            .expect("request"),
        None => builder.body(Body::empty()).expect("request"),
    };
    let response = app.clone().oneshot(request).await.expect("response");
    let status = response.status();
    let headers = response.headers().clone();
    let bytes = axum::body::to_bytes(response.into_body(), 16 * 1024 * 1024)
        .await
        .expect("body")
        .to_vec();
    (status, headers, bytes)
}

fn body_json(bytes: &[u8]) -> Value {
    serde_json::from_slice(bytes).unwrap_or(Value::Null)
}

/// Parses the SSE wire format into (event name, data) pairs.
fn sse_events(body: &str) -> Vec<(String, Value)> {
    let mut events = Vec::new();
    let mut pending: Option<String> = None;
    for line in body.lines() {
        if let Some(name) = line.strip_prefix("event: ") {
            pending = Some(name.trim().to_string());
        } else if let Some(data) = line.strip_prefix("data: ") {
            if let Some(name) = pending.take() {
                events.push((name, serde_json::from_str(data).unwrap_or(Value::Null)));
            }
        }
    }
    events
}

fn event_names(events: &[(String, Value)]) -> Vec<&str> {
    events.iter().map(|(name, _)| name.as_str()).collect()
}

/// Collapses consecutive token events: true token streaming may emit any number of deltas,
/// while the wire contract only fixes their position between slots and citations.
fn event_shape(events: &[(String, Value)]) -> Vec<&str> {
    let mut shape: Vec<&str> = Vec::new();
    for name in event_names(events) {
        if name == "token" && shape.last().copied() == Some("token") {
            continue;
        }
        shape.push(name);
    }
    shape
}

fn event_data<'a>(events: &'a [(String, Value)], name: &str) -> &'a Value {
    events
        .iter()
        .find(|(event, _)| event == name)
        .map(|(_, data)| data)
        .unwrap_or(&Value::Null)
}

async fn login(app: &axum::Router, username: &str, password: &str) -> String {
    let (status, _, bytes) = send(
        app,
        "POST",
        "/api/v1/auth/login",
        None,
        Some(json!({ "username": username, "password": password })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{:?}", body_json(&bytes));
    body_json(&bytes)["access_token"]
        .as_str()
        .expect("access token")
        .to_string()
}

async fn create_session(app: &axum::Router, token: &str, segment: &str) -> Uuid {
    let (status, _, bytes) = send(
        app,
        "POST",
        "/api/v1/sessions",
        Some(token),
        Some(json!({ "segment": segment })),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::CREATED,
        "session create failed: {:?}",
        body_json(&bytes)
    );
    body_json(&bytes)["session_id"]
        .as_str()
        .expect("session id")
        .parse()
        .expect("uuid")
}

async fn post_turn(app: &axum::Router, token: &str, session_id: Uuid, content: &str) -> Vec<u8> {
    let (status, _, bytes) = send(
        app,
        "POST",
        &format!("/api/v1/sessions/{session_id}/messages"),
        Some(token),
        Some(json!({ "content": content })),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::OK,
        "turn failed for {content:?}: {}",
        String::from_utf8_lossy(&bytes)
    );
    bytes
}

fn assert_turn_events(events: &[(String, Value)], expected_stage: &str) {
    let names = event_names(events);
    assert_eq!(names.first().copied(), Some("stage"));
    assert_eq!(names.last().copied(), Some("done"));
    assert!(
        !names.contains(&"error"),
        "the turn must not emit an error event: {events:?}"
    );
    assert_eq!(event_data(events, "stage")["stage"], expected_stage);
    assert_eq!(event_data(events, "done")["stage"], expected_stage);
    assert_eq!(event_data(events, "done")["partial"], false);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn live_triage_end_to_end_over_postgres_qdrant_and_mistralrs() {
    let Some(env) = live_env() else {
        eprintln!("{SKIP}");
        return;
    };
    let tag = Uuid::new_v4().simple().to_string();
    let model_name = resolve_model_name(&env).await;
    warm_up_model(&env.model_base_url, &model_name).await;

    // ---------------------------------------------------------------- real PostgreSQL stack
    let database = Arc::new(
        Database::connect(&env.database_url, 4, 5_000)
            .await
            .expect("connect to TRIAGE_TEST_DATABASE_URL"),
    );
    database.migrate().await.expect("run live migrations");
    let pool = database.pool().clone();

    let users = Arc::new(SqlxUserRepository::new(pool.clone()));
    let refresh_tokens = Arc::new(SqlxRefreshTokenRepository::new(pool.clone()));
    let sessions = Arc::new(SqlxSessionRepository::new(pool.clone()));
    let documents = Arc::new(SqlxDocumentRepository::new(pool.clone()));
    let assets = Arc::new(SqlxAssetRepository::new(pool.clone()));
    let gaps = Arc::new(SqlxGapRepository::new(pool.clone()));
    let audit_store = Arc::new(PostgresAuditStore::new(pool.clone()));
    let audit: Arc<dyn AuditSink> = Arc::new(ChainedAuditSink::new(audit_store.clone()));
    let audit_reader: Arc<dyn AuditStore> = audit_store;

    let admin_username = format!("{tag}-admin");
    let engineer_username = format!("{tag}-engineer");
    let _admin_id = insert_user(&database, &admin_username, "admin_sop").await;
    let _engineer_id = insert_user(&database, &engineer_username, "user_kantor").await;

    let jwt = Arc::new(
        JwtSigner::new(JwtConfig {
            secret: JWT_SECRET.to_string(),
            issuer: "ykztir-ncx-ai".to_string(),
            audience: "triage-api".to_string(),
            access_token_ttl_secs: 900,
        })
        .expect("build the JWT signer"),
    );
    let limiter = Arc::new(RateLimiter::new());
    let rate_limit = RateLimitConfig {
        requests_per_minute: 240,
        login_per_minute: 30,
        max_open_sessions: 3,
    };
    let auth_service = Arc::new(
        AuthService::new(
            users.clone(),
            refresh_tokens.clone(),
            jwt.clone(),
            audit.clone(),
            limiter.clone(),
            AuthServiceConfig {
                password: Argon2Config::fast(),
                lockout: LockoutConfig::default(),
                login_per_minute: 30,
                refresh_token_ttl_secs: 3_600,
            },
        )
        .expect("build the auth service"),
    );
    let app_state = AppState::new(jwt, users, limiter, rate_limit, audit);

    // ---------------------------------------------------------------- real Qdrant + BGE-M3
    let collection = format!("test_triage_{}", Uuid::new_v4().simple());
    let mut cleanup = CollectionCleanup {
        url: env.qdrant_url.clone(),
        collection: collection.clone(),
        cleaned: false,
    };
    let memory_config = SopMemoryConfig {
        qdrant_url: env.qdrant_url.clone(),
        collection: collection.clone(),
        ..SopMemoryConfig::default()
    };
    let transport = Arc::new(
        QdrantGrpcTransport::connect(&memory_config).expect("configure the Qdrant gRPC transport"),
    );
    let embedder: Arc<LocalBgem3Embedder> = Arc::new(
        LocalBgem3Embedder::try_new(LocalBgem3Config::new(
            env.bge_dir.join("model_quantized.onnx"),
            env.bge_dir.clone(),
        ))
        .expect("load the local BGE-M3 ONNX model"),
    );
    let store = Arc::new(
        QdrantSopStore::new(memory_config.clone(), transport.clone(), embedder.clone())
            .expect("build the Qdrant vector store"),
    );
    store
        .ensure_collection()
        .await
        .expect("create the live Qdrant collection");
    let retriever = Arc::new(
        HybridRetriever::new(memory_config, transport, embedder, Arc::new(NoopReranker))
            .expect("build the hybrid retriever"),
    );

    // ---------------------------------------------------------------- local assets + model
    let assets_root = tempfile::tempdir().expect("create the live assets root");
    let png = tiny_png();
    let doc_id = format!("live-doc-{tag}");
    let approved_id = format!("{doc_id}:v1:img0");
    let pending_id = format!("{doc_id}:v1:img1");
    write_asset(assets_root.path(), &doc_id, "v1", "img0.png", &png).await;
    write_asset(assets_root.path(), &doc_id, "v1", "img1.png", &png).await;

    let model: Arc<dyn TriageModelClient> = Arc::new(
        LocalModelClient::new(
            triage_engine::OpenAiCompatConfig::new(env.model_base_url.clone(), model_name.clone()),
            &OutboundClientConfig {
                timeout_ms: MODEL_TIMEOUT_MS,
                ..OutboundClientConfig::default()
            },
        )
        .expect("build the local model client"),
    );

    let state = ApiState::new(app_state, assets_root.path().to_path_buf())
        .with_dependencies(documents, assets, gaps)
        .with_sessions(sessions)
        .with_retrieval(retriever, store)
        .with_auth_service(auth_service)
        .with_audit_store(audit_reader)
        .with_database(database.clone())
        .with_turn_timeout(Duration::from_secs(TURN_TIMEOUT_SECS))
        .with_model(model);
    let app = build_router(state);

    let admin_token = login(&app, &admin_username, LIVE_PASSWORD).await;
    let engineer_token = login(&app, &engineer_username, LIVE_PASSWORD).await;

    // ---------------------------------------------------------------- ingest SOP + 2 assets
    let now = Utc::now();
    let version = NonZeroU32::new(1).expect("version");
    let heading = "Troubleshooting ORA-00942".to_string();
    let section_path = vec!["Troubleshooting".to_string()];
    let sop_text = "Error ORA-00942: table or view does not exist saat membuka workflow EBIS \
                    di production. Periksa grant SELECT pada tabel S_ORDER_X untuk user aplikasi \
                    EBIS, lalu minta DBA menjalankan grant dan ulangi workflow."
        .to_string();
    let role_acl = vec!["user_kantor".to_string(), "admin_sop".to_string()];
    let chunk = SopChunk {
        chunk_id: format!("{doc_id}:v1:0"),
        chunk_index: 0,
        doc_id: doc_id.clone(),
        source_filename: format!("{doc_id}.docx"),
        source_file_sha256: sha256_text(&sop_text),
        segment: SopSegment::Ebis,
        source_type: SourceType::Sop,
        doc_version: version,
        is_active: true,
        valid_from: now,
        valid_until: None,
        role_acl: role_acl.clone(),
        section_path: section_path.clone(),
        section_heading: heading.clone(),
        content: sop_text.clone(),
        has_code_or_cli: false,
        oversized_atomic_split: false,
        asset_ids: vec![approved_id.clone(), pending_id.clone()],
        asset_captions: vec![
            "tangkapan layar error ORA-00942".to_string(),
            "detail konfigurasi grant".to_string(),
        ],
        content_sha256: sha256_text(&sop_text),
    };
    let metadata = SopMetadata {
        doc_id: doc_id.clone(),
        source_filename: format!("{doc_id}.docx"),
        source_file_sha256: sha256_text(&sop_text),
        segment: SopSegment::Ebis,
        source_type: SourceType::Sop,
        doc_version: version,
        is_active: true,
        valid_from: now,
        valid_until: None,
        role_acl,
    };
    let asset = |asset_id: String, file: &str, caption: &str, order: usize| ExtractedAsset {
        asset_id,
        doc_id: doc_id.clone(),
        doc_version: version,
        filename: file.to_string(),
        mime_type: "image/png".to_string(),
        storage_uri: format!("local://{doc_id}/v1/{file}"),
        caption: caption.to_string(),
        caption_status: CaptionStatus::Ok,
        review_status: AssetReviewStatus::PendingReview,
        section_path: section_path.clone(),
        section_heading: heading.clone(),
        block_index: order,
        order_index: order,
    };
    let ingest = IngestResult {
        metadata,
        chunks: vec![chunk],
        assets: vec![
            asset(
                approved_id.clone(),
                "img0.png",
                "tangkapan layar error ORA-00942",
                0,
            ),
            asset(
                pending_id.clone(),
                "img1.png",
                "detail konfigurasi grant",
                1,
            ),
        ],
    };
    let (status, _, bytes) = send(
        &app,
        "POST",
        "/api/v1/admin/ingest-results",
        Some(&admin_token),
        Some(
            serde_json::to_value(IngestRegisterRequest {
                ingest,
                allow_version_rollback: false,
            })
            .expect("serialize the ingest request"),
        ),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::CREATED,
        "ingest failed: {:?}",
        body_json(&bytes)
    );
    assert_eq!(body_json(&bytes)["assets_registered"], 2);
    assert!(body_json(&bytes)["points_upserted"].as_u64().unwrap_or(0) >= 1);

    // One asset is approved, the other stays pending for the gate assertions.
    let (status, _, bytes) = send(
        &app,
        "POST",
        &format!("/api/v1/admin/assets/{approved_id}/review"),
        Some(&admin_token),
        Some(json!({ "decision": "approved", "note": "live e2e" })),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::OK,
        "asset review failed: {:?}",
        body_json(&bytes)
    );
    assert_eq!(body_json(&bytes)["review_status"], "approved");

    // ---------------------------------------------------------------- grounded triage session
    let grounded_session = create_session(&app, &engineer_token, "EBIS").await;

    let bytes = post_turn(
        &app,
        &engineer_token,
        grounded_session,
        "error ORA-00942 saat membuka workflow EBIS di production",
    )
    .await;
    let events = sse_events(&String::from_utf8(bytes).expect("sse"));
    assert_eq!(
        event_shape(&events),
        vec!["stage", "slots", "token", "done"]
    );
    assert_turn_events(&events, "ANALYZE");
    assert_eq!(event_data(&events, "stage")["previous_stage"], "INTERVIEW");

    let bytes = post_turn(
        &app,
        &engineer_token,
        grounded_session,
        "error ORA-00942 masih muncul saat membuka workflow EBIS di production",
    )
    .await;
    let events = sse_events(&String::from_utf8(bytes).expect("sse"));
    assert_eq!(
        event_shape(&events),
        vec!["stage", "slots", "token", "citations", "done"],
        "the grounded turn must not fail: {events:?}"
    );
    assert_turn_events(&events, "CONFIRM");
    let citations = event_data(&events, "citations");
    assert_eq!(citations["status"], "matched");
    let hits = citations["hits"].as_array().expect("citation hits");
    assert_eq!(hits.len(), 1, "the single live SOP chunk must be cited");
    assert_eq!(hits[0]["doc_id"], doc_id);
    assert_eq!(hits[0]["doc_version"], 1);
    assert_eq!(hits[0]["segment"], "EBIS");
    assert_eq!(hits[0]["asset_ids"], json!([approved_id.clone()]));

    let bytes = post_turn(&app, &engineer_token, grounded_session, "ya").await;
    let events = sse_events(&String::from_utf8(bytes).expect("sse"));
    assert_turn_events(&events, "VERDICT");
    assert_eq!(event_data(&events, "done")["verdict_kind"], "grounded");

    let (status, _, bytes) = send(
        &app,
        "POST",
        &format!("/api/v1/sessions/{grounded_session}/handover"),
        Some(&engineer_token),
        None,
    )
    .await;
    assert_eq!(
        status,
        StatusCode::CREATED,
        "handover failed: {:?}",
        body_json(&bytes)
    );
    let handover = body_json(&bytes);
    assert_eq!(handover["citations"].as_array().map(Vec::len), Some(1));
    assert!(handover["markdown"]
        .as_str()
        .unwrap_or("")
        .contains("Handover Note"));

    // ---------------------------------------------------------------- NoSopMatch -> SOP gap
    let gap_session = create_session(&app, &engineer_token, "RETAIL").await;
    let bytes = post_turn(
        &app,
        &engineer_token,
        gap_session,
        "di production retail, jadwal cuti tahunan karyawan dan pengajuan izin sakit",
    )
    .await;
    assert_turn_events(
        &sse_events(&String::from_utf8(bytes).expect("sse")),
        "ANALYZE",
    );

    let gap_query = format!("lanjut analisis jadwal cuti tahunan karyawan ref {tag}");
    let bytes = post_turn(&app, &engineer_token, gap_session, &gap_query).await;
    let events = sse_events(&String::from_utf8(bytes).expect("sse"));
    assert_turn_events(&events, "CONFIRM");
    assert_eq!(event_data(&events, "citations")["status"], "no_sop_match");

    let bytes = post_turn(&app, &engineer_token, gap_session, "ya").await;
    let events = sse_events(&String::from_utf8(bytes).expect("sse"));
    assert_turn_events(&events, "VERDICT");
    assert_eq!(event_data(&events, "done")["verdict_kind"], "no_sop_match");

    let (status, _, bytes) = send(
        &app,
        "GET",
        "/api/v1/admin/gaps?limit=100",
        Some(&admin_token),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{:?}", body_json(&bytes));
    let gaps_body = body_json(&bytes);
    let gap_items = gaps_body["items"].as_array().expect("gap items");
    let recorded = gap_items
        .iter()
        .find(|item| item["query_text"].as_str().unwrap_or("").contains(&tag))
        .expect("the no-SOP-match turn must be recorded in the gap backlog");
    assert_eq!(recorded["segment"], "RETAIL");
    assert_eq!(
        recorded["session_id"].as_str(),
        Some(gap_session.to_string().as_str())
    );

    // ---------------------------------------------------------------- asset gate + preview
    let (status, headers, bytes) = send(
        &app,
        "GET",
        &format!("/api/v1/assets/{approved_id}"),
        Some(&engineer_token),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{:?}", body_json(&bytes));
    assert_eq!(
        headers
            .get("content-type")
            .and_then(|value| value.to_str().ok()),
        Some("image/png")
    );
    assert_eq!(bytes, png, "the approved asset must serve the real bytes");
    let expected_etag = format!("\"{}\"", sha256_bytes(&png));
    assert_eq!(
        headers.get("etag").and_then(|value| value.to_str().ok()),
        Some(expected_etag.as_str())
    );

    let (status, _, bytes) = send(
        &app,
        "GET",
        &format!("/api/v1/assets/{pending_id}"),
        Some(&engineer_token),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(body_json(&bytes)["error"]["code"], "ASSET_NOT_FOUND");

    let (status, headers, bytes) = send(
        &app,
        "GET",
        &format!("/api/v1/admin/assets/{pending_id}/preview"),
        Some(&admin_token),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{:?}", body_json(&bytes));
    assert_eq!(
        headers
            .get("x-review-status")
            .and_then(|value| value.to_str().ok()),
        Some("pending_review")
    );
    assert_eq!(bytes, png);

    // ---------------------------------------------------------------- audit chain integrity
    let (status, _, bytes) = send(
        &app,
        "GET",
        "/api/v1/admin/audit/verify",
        Some(&admin_token),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{:?}", body_json(&bytes));
    let verify = body_json(&bytes);
    assert!(verify["first_broken_seq"].is_null());
    assert!(verify["checked"].as_u64().unwrap_or(0) >= 1);

    cleanup.delete_now().await;
}
