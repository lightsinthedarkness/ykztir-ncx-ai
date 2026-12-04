//! End-to-end HTTP tests for Phase 3 (`F8-self-hosted-automation`) Admin REST APIs:
//! `/api/v1/admin/automation/runs`, `/api/v1/admin/automation/approvals`, and review locking.

use std::sync::Arc;

use axum::body::{to_bytes, Body};
use axum::http::{header, Method, Request, StatusCode};
use chrono::{Duration, Utc};
use serde_json::{json, Value};
use sop_core::{SopSegment, SourceType};
use tempfile::TempDir;
use tower::ServiceExt;
use triage_engine::api::{router, ApiState};
use triage_engine::auth::jwt::{JwtConfig, JwtSigner};
use triage_engine::auth::middleware::AppState;
use triage_engine::auth::ratelimit::RateLimiter;
use triage_engine::auth::rbac::Role;
use triage_engine::config::RateLimitConfig;
use triage_engine::db::repositories::documents::DocumentPromotion;
use triage_engine::db::{InMemoryUserRepository, UserRecord};
use triage_engine::{AuditEventKind, InMemoryAuditSink};
use uuid::Uuid;

fn build_app() -> (
    axum::Router,
    ApiState,
    String,
    String,
    Arc<InMemoryAuditSink>,
    TempDir,
) {
    let tmp = TempDir::new().expect("tmp");
    let jwt = Arc::new(
        JwtSigner::new(JwtConfig {
            secret: "z".repeat(32),
            issuer: "ykztir-test".to_string(),
            audience: "ykztir-office".to_string(),
            access_token_ttl_secs: 900,
        })
        .expect("jwt"),
    );
    let admin = UserRecord::new(Uuid::new_v4(), "admin", "hash".to_string(), Role::AdminSop);
    let office = UserRecord::new(
        Uuid::new_v4(),
        "office",
        "hash".to_string(),
        Role::UserKantor,
    );
    let (admin_token, _) = jwt
        .issue_access_token(&admin, Uuid::new_v4(), Utc::now())
        .expect("admin token");
    let (office_token, _) = jwt
        .issue_access_token(&office, Uuid::new_v4(), Utc::now())
        .expect("office token");
    let users = Arc::new(InMemoryUserRepository::new(vec![admin, office]));

    let audit = Arc::new(InMemoryAuditSink::new());
    let app_state = AppState::new(
        jwt,
        users,
        Arc::new(RateLimiter::new()),
        RateLimitConfig::default(),
        audit.clone(),
    );
    let state = ApiState::new(app_state, tmp.path().to_path_buf());
    let app = router(state.clone());
    (app, state, admin_token, office_token, audit, tmp)
}

async fn send_json(
    app: &axum::Router,
    method: Method,
    uri: &str,
    token: &str,
    payload: Option<Value>,
) -> (StatusCode, Value) {
    let mut builder = Request::builder()
        .method(method)
        .uri(uri)
        .header(header::AUTHORIZATION, format!("Bearer {token}"));
    let body = match payload {
        Some(v) => {
            builder = builder.header(header::CONTENT_TYPE, "application/json");
            Body::from(v.to_string())
        }
        None => Body::empty(),
    };
    let req = builder.body(body).expect("req");
    let resp = app.clone().oneshot(req).await.expect("resp");
    let status = resp.status();
    let bytes = to_bytes(resp.into_body(), 1024 * 1024)
        .await
        .expect("bytes");
    let json: Value = serde_json::from_slice(&bytes).expect("json");
    (status, json)
}

#[tokio::test]
async fn automation_api_enforces_rbac_workflows_review_lock_and_validation() {
    let (app, state, admin_token, office_token, audit, _tmp) = build_app();

    // Seed one stale SOP (> 200 days old) so freshness_audit & consistency_sync both find it.
    let stale_ts = Utc::now() - Duration::days(240);
    state
        .documents
        .promote_version(&DocumentPromotion {
            doc_id: "sop-stale-1".to_string(),
            source_filename: "SOP-Old -storepass Secret99.docx".to_string(),
            segment: SopSegment::Ebis,
            source_type: SourceType::Sop,
            role_acl: vec!["user_kantor".to_string()],
            new_version: 1,
            allow_rollback: false,
            valid_from: stale_ts,
            chunk_count: 2,
            updated_at: stale_ts,
        })
        .await
        .expect("seed stale doc");

    // 1. user_kantor is blocked on all /api/v1/admin/automation/* endpoints -> 403 + AUTHZ_DENIED.
    let (st, body) = send_json(
        &app,
        Method::GET,
        "/api/v1/admin/automation/runs",
        &office_token,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    assert_eq!(body["error"]["code"], "FORBIDDEN");
    assert!(audit.contains_kind(AuditEventKind::AuthzDenied).await);

    // 2. Trigger all 3 non-DB workflows as admin_sop.
    let (st, fresh) = send_json(
        &app,
        Method::POST,
        "/api/v1/admin/automation/runs",
        &admin_token,
        Some(json!({ "workflow_kind": "sop_freshness_audit", "stale_days": 180 })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    assert_eq!(fresh["run"]["findings_count"], 1);
    let approval_id = fresh["approval"]["approval_id"]
        .as_str()
        .expect("approval_id")
        .to_string();
    let draft = fresh["approval"]["draft_markdown"].as_str().expect("draft");
    assert!(!draft.contains("Secret99"), "draft must scrub secrets");

    let (st, cons) = send_json(
        &app,
        Method::POST,
        "/api/v1/admin/automation/runs",
        &admin_token,
        Some(json!({ "workflow_kind": "knowledge_consistency_sync" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    assert_eq!(cons["run"]["findings_count"], 1);

    let (st, report) = send_json(
        &app,
        Method::POST,
        "/api/v1/admin/automation/runs",
        &admin_token,
        Some(json!({ "workflow_kind": "periodic_triage_report_draft" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    assert!(report["approval"]["draft_markdown"]
        .as_str()
        .expect("report draft")
        .contains("Draft Laporan Periodik"));

    // 3. Approve once -> 200 OK; second review -> 409 REVIEW_CONFLICT; missing -> 404 APPROVAL_NOT_FOUND.
    let (st, reviewed) = send_json(
        &app,
        Method::POST,
        &format!("/api/v1/admin/automation/approvals/{approval_id}/review"),
        &admin_token,
        Some(json!({ "decision": "approved", "review_note": "Checked -storepass HideMe99" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(reviewed["status"], "approved");
    assert!(!reviewed["review_note"]
        .as_str()
        .expect("note")
        .contains("HideMe99"));

    let (st, conflict) = send_json(
        &app,
        Method::POST,
        &format!("/api/v1/admin/automation/approvals/{approval_id}/review"),
        &admin_token,
        Some(json!({ "decision": "rejected" })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(conflict["error"]["code"], "REVIEW_CONFLICT");

    let (st, missing) = send_json(
        &app,
        Method::POST,
        &format!(
            "/api/v1/admin/automation/approvals/{}/review",
            Uuid::new_v4()
        ),
        &admin_token,
        Some(json!({ "decision": "approved" })),
    )
    .await;
    assert_eq!(st, StatusCode::NOT_FOUND);
    assert_eq!(missing["error"]["code"], "APPROVAL_NOT_FOUND");

    // 4. List runs & approvals + malformed query validation -> JSON 400 INVALID_ARGUMENT.
    let (st, runs) = send_json(
        &app,
        Method::GET,
        "/api/v1/admin/automation/runs?limit=2",
        &admin_token,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(runs["items"].as_array().expect("runs").len(), 2);
    assert!(runs["next_cursor"].as_str().is_some());

    let (st, apps) = send_json(
        &app,
        Method::GET,
        "/api/v1/admin/automation/approvals?status=pending&limit=10",
        &admin_token,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(apps["items"].as_array().expect("apps").len(), 2);

    for bad_uri in [
        "/api/v1/admin/automation/runs?workflow_kind=bogus",
        "/api/v1/admin/automation/runs?limit=0",
        "/api/v1/admin/automation/approvals?status=bogus",
        "/api/v1/admin/automation/approvals?cursor=!!!",
    ] {
        let (st, err) = send_json(&app, Method::GET, bad_uri, &admin_token, None).await;
        assert_eq!(st, StatusCode::BAD_REQUEST, "uri={bad_uri}");
        assert_eq!(err["error"]["code"], "INVALID_ARGUMENT");
    }

    assert!(
        audit
            .contains_kind(AuditEventKind::AutomationRunTriggered)
            .await
    );
    assert!(
        audit
            .contains_kind(AuditEventKind::AutomationApprovalReviewed)
            .await
    );
}
