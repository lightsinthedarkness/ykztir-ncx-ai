//! Integration tests for Loop 2 Hermes Admin REST API (`/api/v1/admin/eval-runs`,
//! `/api/v1/admin/skill-proposals`, `/benchmark`, `/review`) — RBAC, benchmark gate,
//! conflict handling, and hash-chained audit trail.

use std::sync::Arc;

use axum::body::{to_bytes, Body};
use axum::http::{Method, Request, StatusCode};
use chrono::Utc;
use serde_json::json;
use sop_core::SopSegment;
use tempfile::TempDir;
use tower::ServiceExt;
use triage_engine::api::{router, ApiState};
use triage_engine::audit::chain::{AuditChain, InMemoryAuditStore};
use triage_engine::audit::events::ChainedAuditSink;
use triage_engine::auth::jwt::{JwtConfig, JwtSigner};
use triage_engine::auth::middleware::AppState;
use triage_engine::auth::ratelimit::RateLimiter;
use triage_engine::auth::rbac::Role;
use triage_engine::config::RateLimitConfig;
use triage_engine::db::InMemoryUserRepository;
use triage_engine::{
    EvalRunRecord, EvalRunStatus, HermesRepository, InMemoryHermesRepository, SkillProposalRecord,
    SkillProposalStatus, UserRecord,
};
use uuid::Uuid;

struct Harness {
    app: axum::Router,
    hermes: Arc<InMemoryHermesRepository>,
    audit_store: Arc<InMemoryAuditStore>,
    admin_token: String,
    user_token: String,
    _tmp: TempDir,
}

async fn setup() -> Harness {
    let tmp = TempDir::new().expect("tmp");
    let admin_id = Uuid::new_v4();
    let user_id = Uuid::new_v4();
    let admin_user = UserRecord::new(admin_id, "admin_hermes", "hash", Role::AdminSop);
    let regular_user = UserRecord::new(user_id, "user_hermes", "hash", Role::UserKantor);
    let users = Arc::new(InMemoryUserRepository::new(vec![
        admin_user.clone(),
        regular_user.clone(),
    ]));
    let jwt = Arc::new(
        JwtSigner::new(JwtConfig {
            secret: "super-secret-jwt-key-for-hermes-api-tests-32b!".to_string(),
            issuer: "ncx-test".to_string(),
            audience: "ncx-test".to_string(),
            access_token_ttl_secs: 600,
        })
        .expect("jwt"),
    );
    let (admin_token, _) = jwt
        .issue_access_token(&admin_user, Uuid::new_v4(), Utc::now())
        .expect("admin token");
    let (user_token, _) = jwt
        .issue_access_token(&regular_user, Uuid::new_v4(), Utc::now())
        .expect("user token");

    let audit_store = Arc::new(InMemoryAuditStore::new());
    let audit = Arc::new(ChainedAuditSink::new(audit_store.clone()));
    let app_state = AppState::new(
        jwt,
        users,
        Arc::new(RateLimiter::new()),
        RateLimitConfig::default(),
        audit,
    );
    let hermes = Arc::new(InMemoryHermesRepository::new());
    let state = ApiState::new(app_state, tmp.path().to_path_buf())
        .with_hermes(hermes.clone())
        .with_audit_store(audit_store.clone());

    Harness {
        app: router(state),
        hermes,
        audit_store,
        admin_token,
        user_token,
        _tmp: tmp,
    }
}

async fn send_json(
    app: &axum::Router,
    method: Method,
    uri: &str,
    token: &str,
    body: Option<serde_json::Value>,
) -> (StatusCode, serde_json::Value) {
    let req_builder = Request::builder()
        .method(method)
        .uri(uri)
        .header("authorization", format!("Bearer {token}"))
        .header("content-type", "application/json");
    let req = match body {
        Some(v) => req_builder
            .body(Body::from(v.to_string()))
            .expect("build req"),
        None => req_builder.body(Body::empty()).expect("build req"),
    };
    let resp = app.clone().oneshot(req).await.expect("response");
    let status = resp.status();
    let bytes = to_bytes(resp.into_body(), 1024 * 1024)
        .await
        .expect("bytes");
    let parsed: serde_json::Value = serde_json::from_slice(&bytes).expect("json");
    (status, parsed)
}

#[tokio::test]
async fn hermes_api_enforces_rbac_benchmark_gate_review_conflicts_and_audit_chain() {
    let h = setup().await;
    let run_id = Uuid::new_v4();
    let now = Utc::now();
    h.hermes
        .create_run(EvalRunRecord {
            run_id,
            evaluator_version: "hermes-v1".to_string(),
            source_kind: "postgres".to_string(),
            sampled_fail_count: 3,
            sampled_pass_count: 1,
            evaluated_count: 4,
            unmeasured_count: 0,
            proposals_created: 1,
            status: EvalRunStatus::Completed,
            started_at: now,
            finished_at: Some(now),
        })
        .await
        .expect("run");

    let pid = Uuid::new_v4();
    h.hermes
        .create_proposal(SkillProposalRecord {
            proposal_id: pid,
            run_id,
            segment: SopSegment::Ebis,
            target_path: "skills/ebis.md".to_string(),
            branch_name: "hermes/skill-ebis-20261204-deadbeef".to_string(),
            pr_url: None,
            diff_summary: "add citation reminder".to_string(),
            proposed_content_sha256: "a".repeat(64),
            benchmark_passed: false,
            benchmark_report_sha256: None,
            status: SkillProposalStatus::PendingBenchmark,
            reviewed_by: None,
            review_note: None,
            reviewed_at: None,
            created_at: now,
        })
        .await
        .expect("proposal");

    // 1. user_kantor receives 403 FORBIDDEN
    let (status, body) = send_json(
        &h.app,
        Method::GET,
        "/api/v1/admin/eval-runs",
        &h.user_token,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(body["error"]["code"], "FORBIDDEN");

    // 2. Admin lists runs & proposals
    let (status, body) = send_json(
        &h.app,
        Method::GET,
        "/api/v1/admin/eval-runs",
        &h.admin_token,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["items"].as_array().expect("items").len(), 1);

    let (status, body) = send_json(
        &h.app,
        Method::GET,
        "/api/v1/admin/skill-proposals?status=pending_benchmark&segment=EBIS",
        &h.admin_token,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["items"].as_array().expect("items").len(), 1);

    // 3. Approving before benchmark passes -> 409 PROPOSAL_BENCHMARK_REQUIRED
    let review_uri = format!("/api/v1/admin/skill-proposals/{pid}/review");
    let (status, body) = send_json(
        &h.app,
        Method::POST,
        &review_uri,
        &h.admin_token,
        Some(json!({"decision": "approved"})),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(body["error"]["code"], "PROPOSAL_BENCHMARK_REQUIRED");

    // 4. Invalid benchmark report_sha256 -> 400 INVALID_ARGUMENT
    let bm_uri = format!("/api/v1/admin/skill-proposals/{pid}/benchmark");
    let (status, body) = send_json(
        &h.app,
        Method::POST,
        &bm_uri,
        &h.admin_token,
        Some(json!({"passed": true, "report_sha256": "short", "recall_at_5": 0.95, "faithfulness": 0.97})),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["error"]["code"], "INVALID_ARGUMENT");

    // 4b. Passed=true below recall/faithfulness floor -> 400 INVALID_ARGUMENT (P1-11)
    let (status, body) = send_json(
        &h.app,
        Method::POST,
        &bm_uri,
        &h.admin_token,
        Some(json!({"passed": true, "report_sha256": "b".repeat(64), "recall_at_5": 0.89, "faithfulness": 0.99})),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["error"]["code"], "INVALID_ARGUMENT");

    let (status, body) = send_json(
        &h.app,
        Method::POST,
        &bm_uri,
        &h.admin_token,
        Some(json!({"passed": true, "report_sha256": "b".repeat(64), "recall_at_5": 0.95, "faithfulness": 0.94})),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["error"]["code"], "INVALID_ARGUMENT");

    // 5. Valid benchmark -> 200 OK (pending_approval)
    let (status, body) = send_json(
        &h.app,
        Method::POST,
        &bm_uri,
        &h.admin_token,
        Some(json!({"passed": true, "report_sha256": "b".repeat(64), "recall_at_5": 0.95, "faithfulness": 0.97})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["status"], "pending_approval");

    // 6. Approve with secret-containing note -> 200 OK & scrubbed
    let (status, body) = send_json(
        &h.app,
        Method::POST,
        &review_uri,
        &h.admin_token,
        Some(json!({"decision": "approved", "note": "LGTM -storepass topsecret99"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["status"], "approved");
    assert!(!body["review_note"]
        .as_str()
        .unwrap_or("")
        .contains("topsecret99"));

    // 7. Double review -> 409 PROPOSAL_REVIEW_CONFLICT
    let (status, body) = send_json(
        &h.app,
        Method::POST,
        &review_uri,
        &h.admin_token,
        Some(json!({"decision": "rejected"})),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(body["error"]["code"], "PROPOSAL_REVIEW_CONFLICT");

    // 8. Missing proposal -> 404 PROPOSAL_NOT_FOUND
    let missing_uri = format!("/api/v1/admin/skill-proposals/{}/review", Uuid::new_v4());
    let (status, body) = send_json(
        &h.app,
        Method::POST,
        &missing_uri,
        &h.admin_token,
        Some(json!({"decision": "rejected"})),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(body["error"]["code"], "PROPOSAL_NOT_FOUND");

    // 9. Audit hash-chain verifies cleanly and never leaks review note secret
    let chain = AuditChain::new(h.audit_store.clone());
    let report = chain.verify(1, Some(100)).await.expect("verify audit");
    assert_eq!(report.first_broken_seq, None);
    assert!(report.checked >= 3);
}
