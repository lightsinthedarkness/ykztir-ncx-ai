//! Gate: User Feedback API & Repository (F10-u2-self-rag-feedback-memory, spec §4).

use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use chrono::Utc;
use serde_json::{json, Value};
use tower::ServiceExt;
use triage_engine::api::{router, ApiState};
use triage_engine::auth::jwt::{JwtConfig, JwtSigner};
use triage_engine::auth::middleware::AppState;
use triage_engine::auth::ratelimit::RateLimiter;
use triage_engine::auth::rbac::Role;
use triage_engine::db::repositories::assets::InMemoryAssetRepository;
use triage_engine::db::repositories::documents::InMemoryDocumentRepository;
use triage_engine::db::repositories::gaps::InMemoryGapRepository;
use triage_engine::db::repositories::sessions::InMemorySessionRepository;
use triage_engine::db::InMemoryUserRepository;
use triage_engine::{Argon2Config, AuditEventKind, InMemoryAuditSink, RateLimitConfig, UserRecord};
use uuid::Uuid;

struct FeedbackHarness {
    app: axum::Router,
    owner_token: String,
    other_token: String,
    admin_token: String,
    audit: Arc<InMemoryAuditSink>,
    _assets: tempfile::TempDir,
}

async fn setup() -> FeedbackHarness {
    let pw = Argon2Config::fast();
    let owner = UserRecord::new(
        Uuid::new_v4(),
        "owner.fb",
        pw.hash_password("Pass123456!").expect("hash"),
        Role::UserKantor,
    );
    let other = UserRecord::new(
        Uuid::new_v4(),
        "other.fb",
        pw.hash_password("Pass123456!").expect("hash"),
        Role::UserKantor,
    );
    let admin = UserRecord::new(
        Uuid::new_v4(),
        "admin.fb",
        pw.hash_password("Pass123456!").expect("hash"),
        Role::AdminSop,
    );
    let users = Arc::new(InMemoryUserRepository::new(vec![
        owner.clone(),
        other.clone(),
        admin.clone(),
    ]));
    let jwt = Arc::new(
        JwtSigner::new(JwtConfig {
            secret: "f".repeat(32),
            issuer: "ykztir-ncx-ai".to_string(),
            audience: "triage-api".to_string(),
            access_token_ttl_secs: 900,
        })
        .expect("jwt"),
    );
    let audit = Arc::new(InMemoryAuditSink::new());
    let limiter = Arc::new(RateLimiter::new());
    let app_state = AppState::new(
        jwt.clone(),
        users,
        limiter,
        RateLimitConfig::default(),
        audit.clone(),
    );
    let assets_dir = tempfile::tempdir().expect("tempdir");
    let documents = Arc::new(InMemoryDocumentRepository::new());
    let state = ApiState::new(app_state, assets_dir.path().to_path_buf())
        .with_dependencies(
            documents.clone(),
            Arc::new(InMemoryAssetRepository::with_documents(documents)),
            Arc::new(InMemoryGapRepository::new()),
        )
        .with_sessions(Arc::new(InMemorySessionRepository::new()));
    let (owner_token, _) = jwt
        .issue_access_token(&owner, Uuid::new_v4(), Utc::now())
        .expect("owner");
    let (other_token, _) = jwt
        .issue_access_token(&other, Uuid::new_v4(), Utc::now())
        .expect("other");
    let (admin_token, _) = jwt
        .issue_access_token(&admin, Uuid::new_v4(), Utc::now())
        .expect("admin");
    FeedbackHarness {
        app: router(state),
        owner_token,
        other_token,
        admin_token,
        audit,
        _assets: assets_dir,
    }
}

async fn req_json(
    app: &axum::Router,
    method: &str,
    uri: &str,
    token: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let builder = Request::builder()
        .method(method)
        .uri(uri)
        .header("authorization", format!("Bearer {token}"));
    let req = match body {
        Some(val) => builder
            .header("content-type", "application/json")
            .body(Body::from(val.to_string()))
            .expect("req"),
        None => builder.body(Body::empty()).expect("req"),
    };
    let resp = app.clone().oneshot(req).await.expect("resp");
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), 1024 * 1024)
        .await
        .expect("bytes");
    let val = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (status, val)
}

#[tokio::test]
async fn feedback_upsert_scrub_ownership_validation_and_admin_pagination_work() {
    let h = setup().await;

    // 1. Create a session and run 2 non-streaming turns (turn_index 0 and 1).
    let (st, created) = req_json(
        &h.app,
        "POST",
        "/api/v1/sessions",
        &h.owner_token,
        Some(json!({"segment": "EBIS"})),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let sid = created["session_id"].as_str().expect("sid");

    for msg in ["halo", "prod gagal login OHS"] {
        let (st, _) = req_json(
            &h.app,
            "POST",
            &format!("/api/v1/sessions/{sid}/messages?stream=false"),
            &h.owner_token,
            Some(json!({"content": msg})),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
    }

    // 2. Non-owner gets 404 SESSION_NOT_FOUND on both POST and GET (zero existence oracle).
    let (st_non_owner_post, body_non_owner) = req_json(
        &h.app,
        "POST",
        &format!("/api/v1/sessions/{sid}/feedback"),
        &h.other_token,
        Some(json!({"turn_index": 0, "rating": "helpful"})),
    )
    .await;
    assert_eq!(st_non_owner_post, StatusCode::NOT_FOUND);
    assert_eq!(body_non_owner["error"]["code"], "SESSION_NOT_FOUND");

    let (st_non_owner_get, body_non_owner_get) = req_json(
        &h.app,
        "GET",
        &format!("/api/v1/sessions/{sid}/feedback"),
        &h.other_token,
        None,
    )
    .await;
    assert_eq!(st_non_owner_get, StatusCode::NOT_FOUND);
    assert_eq!(body_non_owner_get["error"]["code"], "SESSION_NOT_FOUND");

    // 3. Invalid inputs return structured JSON 400 INVALID_ARGUMENT.
    for invalid_payload in [
        json!({"turn_index": -1, "rating": "helpful"}),
        json!({"turn_index": 99, "rating": "helpful"}),
        json!({"turn_index": 0, "rating": "bogus"}),
        json!({"turn_index": 0, "rating": "helpful", "reason_code": "inaccurate"}),
        json!({"turn_index": 0, "rating": "unhelpful", "reason_code": "unknown_reason"}),
        json!({"turn_index": 0, "rating": "unhelpful", "note": "x".repeat(501)}),
    ] {
        let (st, body) = req_json(
            &h.app,
            "POST",
            &format!("/api/v1/sessions/{sid}/feedback"),
            &h.owner_token,
            Some(invalid_payload.clone()),
        )
        .await;
        assert_eq!(
            st,
            StatusCode::BAD_REQUEST,
            "expected 400 for {invalid_payload}: {body}"
        );
        assert_eq!(body["error"]["code"], "INVALID_ARGUMENT");
    }

    // 4. Submit unhelpful feedback on turn 0 with a secret in note -> scrubbed, persisted, audited without note text.
    let (st, first) = req_json(
        &h.app,
        "POST",
        &format!("/api/v1/sessions/{sid}/feedback"),
        &h.owner_token,
        Some(json!({
            "turn_index": 0,
            "rating": "unhelpful",
            "reason_code": "incomplete",
            "note": "Kurang detail password=TopSecretFb99 pada langkah 2"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{first}");
    let first_id = first["feedback_id"]
        .as_str()
        .expect("feedback_id")
        .to_string();
    let first_created = first["created_at"]
        .as_str()
        .expect("created_at")
        .to_string();
    let stored_note = first["note"].as_str().expect("note");
    assert!(
        !stored_note.contains("TopSecretFb99"),
        "secret leaked: {stored_note}"
    );
    assert!(stored_note.contains("<REDACTED_SECRET>"));

    // 5. Idempotent upsert on same (session_id, turn_index) updates rating while preserving feedback_id & created_at.
    let (st, updated) = req_json(
        &h.app,
        "POST",
        &format!("/api/v1/sessions/{sid}/feedback"),
        &h.owner_token,
        Some(json!({
            "turn_index": 0,
            "rating": "helpful",
            "note": "   "
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{updated}");
    assert_eq!(updated["feedback_id"].as_str(), Some(first_id.as_str()));
    assert_eq!(updated["created_at"].as_str(), Some(first_created.as_str()));
    assert_eq!(updated["rating"], "helpful");
    assert!(updated["reason_code"].is_null());
    assert!(updated["note"].is_null());

    // Submit a second feedback on turn 1 for cursor pagination test.
    let (st, _) = req_json(
        &h.app,
        "POST",
        &format!("/api/v1/sessions/{sid}/feedback"),
        &h.owner_token,
        Some(json!({
            "turn_index": 1,
            "rating": "unhelpful",
            "reason_code": "wrong_sop",
            "note": "SOP versi lama"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    // Owner GET /sessions/{id}/feedback returns 2 sorted items.
    let (st, list_body) = req_json(
        &h.app,
        "GET",
        &format!("/api/v1/sessions/{sid}/feedback"),
        &h.owner_token,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let items = list_body["items"].as_array().expect("items");
    assert_eq!(items.len(), 2);
    assert_eq!(items[0]["turn_index"], 0);
    assert_eq!(items[1]["turn_index"], 1);

    // 6. RBAC: user_kantor calling GET /admin/feedback gets 403 + AUTHZ_DENIED.
    let (st, _) = req_json(
        &h.app,
        "GET",
        "/api/v1/admin/feedback",
        &h.owner_token,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);

    // Invalid query params on admin endpoint return structured JSON 400 INVALID_ARGUMENT.
    for bad_q in [
        "/api/v1/admin/feedback?limit=abc",
        "/api/v1/admin/feedback?limit=0",
        "/api/v1/admin/feedback?rating=invalid",
        "/api/v1/admin/feedback?cursor=not-a-cursor",
    ] {
        let (st, body) = req_json(&h.app, "GET", bad_q, &h.admin_token, None).await;
        assert_eq!(st, StatusCode::BAD_REQUEST, "{bad_q}: {body}");
        assert_eq!(body["error"]["code"], "INVALID_ARGUMENT");
    }

    // Admin pagination (limit=1 + cursor) + rating filter.
    let (st, page1) = req_json(
        &h.app,
        "GET",
        "/api/v1/admin/feedback?limit=1",
        &h.admin_token,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(page1["items"].as_array().expect("p1").len(), 1);
    let cursor = page1["next_cursor"].as_str().expect("next_cursor");

    let (st, page2) = req_json(
        &h.app,
        "GET",
        &format!("/api/v1/admin/feedback?limit=1&cursor={cursor}"),
        &h.admin_token,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(page2["items"].as_array().expect("p2").len(), 1);
    assert!(page2["next_cursor"].is_null());

    let (st, filtered) = req_json(
        &h.app,
        "GET",
        "/api/v1/admin/feedback?rating=unhelpful",
        &h.admin_token,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let f_items = filtered["items"].as_array().expect("filtered");
    assert_eq!(f_items.len(), 1);
    assert_eq!(f_items[0]["rating"], "unhelpful");

    // Audit chain recorded FeedbackSubmitted with zero raw note text + AuthzDenied for user_kantor.
    let events = h.audit.events().await;
    let fb_events: Vec<_> = events
        .iter()
        .filter(|e| e.kind == AuditEventKind::FeedbackSubmitted)
        .collect();
    assert_eq!(fb_events.len(), 3);
    for ev in fb_events {
        let rendered = ev.detail.to_string();
        assert!(!rendered.contains("TopSecretFb99"));
        assert!(!rendered.contains("SOP versi lama"));
        assert!(ev.detail.get("has_note").is_some());
    }
    assert!(events.iter().any(|e| e.kind == AuditEventKind::AuthzDenied));

    // Unhelpful feedback automatically escalated to Kanban (Awaiting Approval) with Hermes draft & scrubbed secrets.
    let (st, board) = req_json(
        &h.app,
        "GET",
        "/api/v1/admin/kanban/cards?column_status=awaiting_approval",
        &h.admin_token,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{board}");
    let kb_items = board["items"].as_array().expect("kanban items");
    assert_eq!(
        kb_items.len(),
        2,
        "two distinct unhelpful feedback records (turn 0 & turn 1) should escalate to Kanban: {board}"
    );
    let rendered_cards = board.to_string();
    assert!(
        !rendered_cards.contains("TopSecretFb99"),
        "kanban card must never leak scrubbed feedback secret"
    );
    assert!(rendered_cards.contains("Draft Tindak Lanjut (Hermes):"));
}
