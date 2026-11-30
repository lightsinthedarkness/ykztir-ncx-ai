//! Gate: SSE event contract, auth/session handlers, timeout, handover and health (spec §3).

use std::num::NonZeroU32;
use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use chrono::{TimeZone, Utc};
use serde_json::{json, Value};
use sop_core::{sha256_bytes, AssetReviewStatus, SopSegment, SourceType};
use sop_memory_rag::{
    MatchStatus, RetrievedChunk, ScoreKind, SearchRequest, SearchResponse, SimilarDocCandidate,
    SopMemoryError, SopRetriever,
};
use tower::ServiceExt;
use uuid::Uuid;

use triage_engine::api::state::NoopVectorStore;
use triage_engine::api::{router, ApiState};
use triage_engine::auth::jwt::{JwtConfig, JwtSigner};
use triage_engine::auth::middleware::AppState;
use triage_engine::auth::password::Argon2Config;
use triage_engine::auth::ratelimit::RateLimiter;
use triage_engine::auth::{AuthService, AuthServiceConfig};
use triage_engine::db::repositories::assets::AssetRecord;
use triage_engine::db::repositories::documents::DocumentPromotion;
use triage_engine::db::repositories::sessions::{NewSession, StageAdvance};
use triage_engine::db::InMemoryUserRepository;
use triage_engine::retrieval::StaticRetriever;
use triage_engine::{
    AuditEventKind, DocumentRepository, InMemoryAssetRepository, InMemoryAuditSink,
    InMemoryDocumentRepository, InMemoryGapRepository, InMemoryRefreshTokenRepository,
    InMemorySessionRepository, LockoutConfig, RateLimitConfig, Role, SessionRepository, UserRecord,
};

const SECRET: &str = "unit-test-jwt-secret-0123456789abcdef";
const PASSWORD: &str = "Sop-Tr1age-Password";
const DOC_ID: &str = "ebis-doc-sse";
const ASSET_ID: &str = "ebis-doc-sse:v2:img0";

struct Harness {
    app: axum::Router,
    state: ApiState,
    engineer_token: String,
    engineer_id: Uuid,
    session_repo: Arc<InMemorySessionRepository>,
    audit: Arc<InMemoryAuditSink>,
    _assets_root: tempfile::TempDir,
}

fn chunk(asset_ids: Vec<String>) -> RetrievedChunk {
    RetrievedChunk {
        chunk_id: "chunk-1".to_string(),
        chunk_index: 0,
        doc_id: DOC_ID.to_string(),
        source_filename: "SOP Workflow.docx".to_string(),
        segment: SopSegment::Ebis,
        source_type: SourceType::Sop,
        doc_version: NonZeroU32::new(2).expect("version"),
        is_active: true,
        valid_from: Utc
            .with_ymd_and_hms(2026, 11, 30, 1, 0, 0)
            .single()
            .expect("timestamp"),
        valid_until: None,
        section_path: vec!["Troubleshooting".to_string()],
        section_heading: "Troubleshooting".to_string(),
        content: "restart the gateway".to_string(),
        content_sha256: sha256_bytes(b"chunk"),
        has_code_or_cli: false,
        asset_ids,
        asset_captions: Vec::new(),
        score: 0.91,
        score_kind: ScoreKind::Rrf,
    }
}

async fn seed_document(documents: &InMemoryDocumentRepository) {
    documents
        .promote_version(&DocumentPromotion {
            doc_id: DOC_ID.to_string(),
            source_filename: "SOP Workflow.docx".to_string(),
            segment: SopSegment::Ebis,
            source_type: SourceType::Sop,
            role_acl: vec!["user_kantor".to_string(), "admin_sop".to_string()],
            new_version: 2,
            allow_rollback: false,
            valid_from: Utc
                .with_ymd_and_hms(2026, 11, 30, 1, 0, 0)
                .single()
                .expect("timestamp"),
            chunk_count: 1,
            updated_at: Utc::now(),
        })
        .await
        .expect("document");
}

async fn seed_asset(assets: &InMemoryAssetRepository) {
    assets
        .seed(AssetRecord {
            asset_id: ASSET_ID.to_string(),
            doc_id: DOC_ID.to_string(),
            doc_version: 2,
            storage_uri: format!("local://{DOC_ID}/v2/img0.png"),
            mime_type: "image/png".to_string(),
            content_sha256: sha256_bytes(b"asset"),
            caption: "konfigurasi".to_string(),
            section_heading: "Konfigurasi".to_string(),
            review_status: AssetReviewStatus::Approved,
            reviewed_by: Some(Uuid::new_v4()),
            reviewed_at: Some(Utc::now()),
        })
        .await;
}

async fn harness_with(retriever: Arc<dyn SopRetriever>, turn_timeout_ms: u64) -> Harness {
    let password = Argon2Config::fast();
    let engineer = UserRecord::new(
        Uuid::new_v4(),
        "engineer.sse",
        password.hash_password(PASSWORD).expect("hash"),
        Role::UserKantor,
    );
    let users = Arc::new(InMemoryUserRepository::new(vec![engineer.clone()]));
    let jwt = Arc::new(
        JwtSigner::new(JwtConfig {
            secret: SECRET.to_string(),
            issuer: "ykztir-ncx-ai".to_string(),
            audience: "triage-api".to_string(),
            access_token_ttl_secs: 900,
        })
        .expect("signer"),
    );
    let limiter = Arc::new(RateLimiter::new());
    let rate_limit = RateLimitConfig {
        requests_per_minute: 500,
        login_per_minute: 50,
        max_open_sessions: 3,
    };
    let audit = Arc::new(InMemoryAuditSink::new());
    let app_state = AppState::new(
        jwt.clone(),
        users.clone(),
        limiter.clone(),
        rate_limit,
        audit.clone(),
    );
    let refresh_tokens = Arc::new(InMemoryRefreshTokenRepository::new());
    let auth_service = Arc::new(
        AuthService::new(
            users,
            refresh_tokens,
            jwt.clone(),
            audit.clone(),
            limiter,
            AuthServiceConfig {
                password: Argon2Config::fast(),
                lockout: LockoutConfig::default(),
                login_per_minute: 50,
                refresh_token_ttl_secs: 3_600,
            },
        )
        .expect("auth service"),
    );
    let documents = Arc::new(InMemoryDocumentRepository::new());
    seed_document(&documents).await;
    let assets = Arc::new(InMemoryAssetRepository::new());
    seed_asset(&assets).await;
    let gaps = Arc::new(InMemoryGapRepository::new());
    let sessions = Arc::new(InMemorySessionRepository::new());
    let assets_root = tempfile::tempdir().expect("temp dir");
    let state = ApiState::new(app_state, assets_root.path().to_path_buf())
        .with_dependencies(documents, assets, gaps.clone())
        .with_sessions(sessions.clone())
        .with_retrieval(retriever, Arc::new(NoopVectorStore))
        .with_auth_service(auth_service)
        .with_turn_timeout(std::time::Duration::from_millis(turn_timeout_ms));
    let (engineer_token, _) = jwt
        .issue_access_token(&engineer, Uuid::new_v4(), Utc::now())
        .expect("token");
    Harness {
        app: router(state.clone()),
        state,
        engineer_token,
        engineer_id: engineer.user_id,
        session_repo: sessions,
        audit,
        _assets_root: assets_root,
    }
}

async fn harness() -> Harness {
    harness_with(
        Arc::new(StaticRetriever::with_hits(vec![chunk(vec![
            ASSET_ID.to_string()
        ])])),
        60_000,
    )
    .await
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
    let bytes = axum::body::to_bytes(response.into_body(), 1024 * 1024)
        .await
        .expect("body")
        .to_vec();
    (status, headers, bytes)
}

fn body_json(bytes: &[u8]) -> Value {
    serde_json::from_slice(bytes).unwrap_or(Value::Null)
}

fn event_names(body: &str) -> Vec<&str> {
    body.lines()
        .filter_map(|line| line.strip_prefix("event: "))
        .collect()
}

async fn create_session(harness: &Harness) -> Uuid {
    let (status, _, bytes) = send(
        &harness.app,
        "POST",
        "/api/v1/sessions",
        Some(&harness.engineer_token),
        Some(json!({ "segment": "EBIS" })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{:?}", body_json(&bytes));
    body_json(&bytes)["session_id"]
        .as_str()
        .expect("session id")
        .parse()
        .expect("uuid")
}

#[tokio::test]
async fn session_list_detail_and_request_id_middleware() {
    let harness = harness().await;
    let session_id = create_session(&harness).await;

    let (status, headers, bytes) = send(
        &harness.app,
        "GET",
        "/api/v1/sessions?limit=10",
        Some(&harness.engineer_token),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{:?}", body_json(&bytes));
    assert_eq!(body_json(&bytes)["items"].as_array().map(Vec::len), Some(1));
    assert!(headers.get("x-request-id").is_some());

    let (status, _, bytes) = send(
        &harness.app,
        "GET",
        &format!("/api/v1/sessions/{session_id}"),
        Some(&harness.engineer_token),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{:?}", body_json(&bytes));
    assert_eq!(body_json(&bytes)["stage"], "INTERVIEW");
    assert_eq!(
        body_json(&bytes)["messages"].as_array().map(Vec::len),
        Some(0)
    );
}

#[tokio::test]
async fn login_refresh_and_logout_are_wired() {
    let harness = harness().await;
    let (status, _, bytes) = send(
        &harness.app,
        "POST",
        "/api/v1/auth/login",
        None,
        Some(json!({ "username": "engineer.sse", "password": PASSWORD })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{:?}", body_json(&bytes));
    let login = body_json(&bytes);
    let access = login["access_token"].as_str().expect("access").to_string();
    let refresh = login["refresh_token"]
        .as_str()
        .expect("refresh")
        .to_string();
    assert_eq!(login["user"]["role"], "user_kantor");
    assert!(login["expires_in"].as_i64().unwrap_or(0) > 0);

    let (status, _, bytes) = send(
        &harness.app,
        "POST",
        "/api/v1/auth/refresh",
        None,
        Some(json!({ "refresh_token": refresh })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{:?}", body_json(&bytes));

    // The rotated token is revoked: replay must be refused.
    let (status, _, bytes) = send(
        &harness.app,
        "POST",
        "/api/v1/auth/refresh",
        None,
        Some(json!({ "refresh_token": refresh })),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "{:?}", body_json(&bytes));

    let (status, _, _) = send(
        &harness.app,
        "POST",
        "/api/v1/auth/logout",
        Some(&access),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
}

#[tokio::test]
async fn session_turn_streams_stage_token_citations_done() {
    let harness = harness().await;
    let session_id = create_session(&harness).await;

    let (status, _, bytes) = send(
        &harness.app,
        "POST",
        &format!("/api/v1/sessions/{session_id}/messages"),
        Some(&harness.engineer_token),
        Some(json!({
            "content": "workflow tidak bisa dibuka di production EBIS, ORA-00942"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let body = String::from_utf8(bytes).expect("sse");
    let names = event_names(&body);
    assert_eq!(names.first().copied(), Some("stage"));
    assert_eq!(names.last().copied(), Some("done"));
    assert!(!body.contains("event: error"));

    // ANALYZE turn: retrieval produces citations before done.
    let (status, _, bytes) = send(
        &harness.app,
        "POST",
        &format!("/api/v1/sessions/{session_id}/messages"),
        Some(&harness.engineer_token),
        Some(json!({ "content": "lanjut analisis" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let body = String::from_utf8(bytes).expect("sse");
    assert_eq!(
        event_names(&body),
        vec!["stage", "token", "citations", "done"]
    );
    assert!(body.contains("matched"));
    assert!(body.contains(r#""partial":false"#));

    // CONFIRM turn: a yes reaches VERDICT.
    let (status, _, bytes) = send(
        &harness.app,
        "POST",
        &format!("/api/v1/sessions/{session_id}/messages"),
        Some(&harness.engineer_token),
        Some(json!({ "content": "ya" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let body = String::from_utf8(bytes).expect("sse");
    assert_eq!(
        event_names(&body),
        vec!["stage", "token", "citations", "done"]
    );
    assert!(body.contains("grounded"));

    let (status, _, bytes) = send(
        &harness.app,
        "POST",
        &format!("/api/v1/sessions/{session_id}/handover"),
        Some(&harness.engineer_token),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{:?}", body_json(&bytes));
    let handover = body_json(&bytes);
    assert!(handover["markdown"]
        .as_str()
        .unwrap_or("")
        .contains("Handover Note"));
    assert_eq!(handover["citations"].as_array().map(Vec::len), Some(1));
}

#[tokio::test]
async fn non_stream_turn_returns_json() {
    let harness = harness().await;
    let session_id = create_session(&harness).await;
    let (status, _, bytes) = send(
        &harness.app,
        "POST",
        &format!("/api/v1/sessions/{session_id}/messages?stream=false"),
        Some(&harness.engineer_token),
        Some(json!({ "content": "workflow error di production EBIS" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{:?}", body_json(&bytes));
    assert_eq!(body_json(&bytes)["done"], true);
}

struct SlowRetriever;

#[async_trait::async_trait]
impl SopRetriever for SlowRetriever {
    async fn search(&self, _req: SearchRequest) -> Result<SearchResponse, SopMemoryError> {
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        Ok(SearchResponse {
            status: MatchStatus::NoSopMatch,
            hits: Vec::new(),
        })
    }

    async fn find_similar_active_documents(
        &self,
        _caller_role: &str,
        _title_text: &str,
        _segment: Option<SopSegment>,
        _limit: usize,
    ) -> Result<Vec<SimilarDocCandidate>, SopMemoryError> {
        Ok(Vec::new())
    }
}

async fn seed_analyze_session(harness: &Harness) -> Uuid {
    let session_id = Uuid::new_v4();
    harness
        .session_repo
        .create(&NewSession {
            session_id,
            user_id: harness.engineer_id,
            segment: Some(SopSegment::Ebis),
            created_at: Utc::now(),
        })
        .await
        .expect("create");
    harness
        .session_repo
        .apply_turn(
            session_id,
            &StageAdvance {
                stage: "ANALYZE".to_string(),
                verdict_kind: None,
                slots: json!({
                    "segment": "EBIS",
                    "environment": "prod",
                    "symptom": "workflow tidak bisa dibuka",
                    "component": "workflow",
                    "has_log_paste": false
                }),
                turn_count: 1,
                hops: 0,
                updated_at: Utc::now(),
            },
            &[],
        )
        .await
        .expect("analyze");
    session_id
}

#[tokio::test]
async fn timeout_is_504_for_json_and_error_done_for_sse() {
    let harness = harness_with(Arc::new(SlowRetriever), 5).await;
    let session_id = seed_analyze_session(&harness).await;

    let (status, _, bytes) = send(
        &harness.app,
        "POST",
        &format!("/api/v1/sessions/{session_id}/messages?stream=false"),
        Some(&harness.engineer_token),
        Some(json!({ "content": "analisis sekarang" })),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::GATEWAY_TIMEOUT,
        "{:?}",
        body_json(&bytes)
    );
    assert_eq!(body_json(&bytes)["error"]["code"], "TURN_TIMEOUT");

    let (status, _, bytes) = send(
        &harness.app,
        "POST",
        &format!("/api/v1/sessions/{session_id}/messages"),
        Some(&harness.engineer_token),
        Some(json!({ "content": "analisis sekarang" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let body = String::from_utf8(bytes).expect("sse");
    let names = event_names(&body);
    assert_eq!(names, vec!["error", "done"]);
    assert!(body.contains("TURN_TIMEOUT"));
    assert!(body.contains(r#""partial":true"#));
}

#[tokio::test]
async fn handover_requires_verdict() {
    let harness = harness().await;
    let session_id = create_session(&harness).await;
    let (status, _, bytes) = send(
        &harness.app,
        "POST",
        &format!("/api/v1/sessions/{session_id}/handover"),
        Some(&harness.engineer_token),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{:?}", body_json(&bytes));
    assert_eq!(body_json(&bytes)["error"]["code"], "STAGE_CONFLICT");
}

#[tokio::test]
async fn close_is_idempotent_and_closed_sessions_refuse_turns() {
    let harness = harness().await;
    let session_id = create_session(&harness).await;
    let (status, _, bytes) = send(
        &harness.app,
        "POST",
        &format!("/api/v1/sessions/{session_id}/close"),
        Some(&harness.engineer_token),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{:?}", body_json(&bytes));
    assert_eq!(body_json(&bytes)["already_closed"], false);

    let (status, _, bytes) = send(
        &harness.app,
        "POST",
        &format!("/api/v1/sessions/{session_id}/close"),
        Some(&harness.engineer_token),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body_json(&bytes)["already_closed"], true);

    let (status, _, bytes) = send(
        &harness.app,
        "POST",
        &format!("/api/v1/sessions/{session_id}/messages"),
        Some(&harness.engineer_token),
        Some(json!({ "content": "masih di sana?" })),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(
        body_json(&bytes)["error"]["details"]["reason"],
        "SESSION_CLOSED"
    );
    assert!(
        harness
            .audit
            .contains_kind(AuditEventKind::SessionClosed)
            .await
    );
}

#[tokio::test]
async fn session_limit_and_payload_limits_are_enforced() {
    let harness = harness().await;
    for _ in 0..3 {
        let _ = create_session(&harness).await;
    }
    let (status, _, bytes) = send(
        &harness.app,
        "POST",
        "/api/v1/sessions",
        Some(&harness.engineer_token),
        Some(json!({})),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::TOO_MANY_REQUESTS,
        "{:?}",
        body_json(&bytes)
    );
    assert_eq!(body_json(&bytes)["error"]["code"], "SESSION_LIMIT");

    let (status, _, _) = send(
        &harness.app,
        "POST",
        &format!("/api/v1/sessions/{}/messages", Uuid::new_v4()),
        Some(&harness.engineer_token),
        Some(json!({ "content": "x".repeat(17 * 1024) })),
    )
    .await;
    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);

    let (status, _, _) = send(
        &harness.app,
        "POST",
        &format!("/api/v1/sessions/{}/messages", Uuid::new_v4()),
        Some(&harness.engineer_token),
        Some(json!({ "content": "ok", "log_paste": "x".repeat(201 * 1024) })),
    )
    .await;
    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);
}

#[tokio::test]
async fn in_flight_guard_rejects_a_second_turn() {
    let harness = harness().await;
    let session_id = create_session(&harness).await;
    let first = harness
        .state
        .try_begin_turn(session_id)
        .await
        .expect("first turn");
    let second = harness.state.try_begin_turn(session_id).await;
    let error = second.err().expect("second turn");
    assert_eq!(error.code, triage_engine::TriageErrorCode::StageConflict);
    assert_eq!(
        error.details.as_ref().unwrap_or(&Value::Null)["reason"],
        "TURN_IN_FLIGHT"
    );
    drop(first);
    assert!(harness.state.try_begin_turn(session_id).await.is_ok());
}

#[tokio::test]
async fn health_and_readiness_are_public() {
    let harness = harness().await;
    let (status, _, bytes) = send(&harness.app, "GET", "/healthz", None, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body_json(&bytes)["status"], "ok");

    let (status, _, _) = send(&harness.app, "GET", "/readyz", None, None).await;
    assert_eq!(status, StatusCode::OK);
}

#[test]
fn sse_encoder_orders_and_terminates() {
    use triage_engine::api::sse::{
        encode_events, CitationsEvent, DoneEvent, SseEvent, StageEvent, TokenEvent,
    };
    let events = vec![
        SseEvent::Stage(StageEvent {
            stage: triage_engine::TriageStage::Analyze,
            previous_stage: triage_engine::TriageStage::Interview,
            fast_path: false,
            turn_index: 1,
        }),
        SseEvent::Token(TokenEvent {
            delta: "answer".to_string(),
        }),
        SseEvent::Citations(CitationsEvent {
            status: "matched".to_string(),
            hits: Vec::new(),
        }),
        SseEvent::Done(DoneEvent {
            request_id: "req".to_string(),
            trace_id: None,
            stage: triage_engine::TriageStage::Analyze,
            verdict_kind: None,
            audit_seq: None,
            partial: false,
        }),
    ];
    let body = encode_events(&events);
    assert!(body.starts_with("event: stage\ndata: "));
    assert_eq!(
        event_names(&body),
        vec!["stage", "token", "citations", "done"]
    );
    assert!(body.contains("\"request_id\":\"req\""));
}
