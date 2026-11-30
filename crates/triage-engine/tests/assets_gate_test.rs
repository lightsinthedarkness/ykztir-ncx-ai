use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use chrono::{TimeZone, Utc};
use serde_json::Value;
use tower::ServiceExt;
use uuid::Uuid;

use sop_core::{sha256_bytes, AssetReviewStatus, SopSegment, SourceType};

use triage_engine::api::ApiState;
use triage_engine::auth::jwt::{JwtConfig, JwtSigner};
use triage_engine::auth::middleware::AppState;
use triage_engine::auth::password::Argon2Config;
use triage_engine::auth::ratelimit::RateLimiter;
use triage_engine::db::repositories::assets::{AssetRecord, InMemoryAssetRepository};
use triage_engine::db::repositories::documents::{
    DocumentPromotion, DocumentRepository, InMemoryDocumentRepository,
};
use triage_engine::db::repositories::gaps::InMemoryGapRepository;
use triage_engine::db::InMemoryUserRepository;
use triage_engine::retrieval::StaticRetriever;
use triage_engine::{AuditEventKind, InMemoryAuditSink, RateLimitConfig, Role, UserRecord};

const SECRET: &str = "unit-test-jwt-secret-0123456789abcdef";
const PASSWORD: &str = "Sop-Tr1age-Password";
const DOC_ID: &str = "ebis-doc-assets";

struct Harness {
    app: axum::Router,
    audit: Arc<InMemoryAuditSink>,
    documents: Arc<InMemoryDocumentRepository>,
    assets: Arc<InMemoryAssetRepository>,
    admin_token: String,
    engineer_token: String,
    assets_root: tempfile::TempDir,
    approved_id: String,
    pending_id: String,
    rejected_id: String,
}

fn jwt_signer() -> Arc<JwtSigner> {
    Arc::new(
        JwtSigner::new(JwtConfig {
            secret: SECRET.to_string(),
            issuer: "ykztir-ncx-ai".to_string(),
            audience: "triage-api".to_string(),
            access_token_ttl_secs: 900,
        })
        .expect("signer"),
    )
}

fn promotion(role_acl: Vec<String>) -> DocumentPromotion {
    DocumentPromotion {
        doc_id: DOC_ID.to_string(),
        source_filename: "SOP HTTPS.docx".to_string(),
        segment: SopSegment::Ebis,
        source_type: SourceType::Sop,
        role_acl,
        new_version: 2,
        allow_rollback: false,
        valid_from: Utc
            .with_ymd_and_hms(2026, 11, 30, 1, 0, 0)
            .single()
            .expect("timestamp"),
        chunk_count: 1,
        updated_at: Utc::now(),
    }
}

fn write_file(root: &std::path::Path, relative: &str, bytes: &[u8]) {
    let path = root.join(relative);
    std::fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
    std::fs::write(path, bytes).expect("write");
}

async fn seed_asset_for(
    assets: &InMemoryAssetRepository,
    doc_id: &str,
    asset_id: &str,
    review_status: AssetReviewStatus,
    mime_type: &str,
    storage_uri: String,
    content_sha256: String,
) {
    assets
        .seed(AssetRecord {
            asset_id: asset_id.to_string(),
            doc_id: doc_id.to_string(),
            doc_version: 2,
            storage_uri,
            mime_type: mime_type.to_string(),
            content_sha256,
            caption: "konfigurasi".to_string(),
            section_heading: "Konfigurasi".to_string(),
            review_status,
            reviewed_by: Some(Uuid::new_v4()),
            reviewed_at: Some(Utc::now()),
        })
        .await;
}

async fn seed_asset(
    assets: &InMemoryAssetRepository,
    asset_id: &str,
    review_status: AssetReviewStatus,
    mime_type: &str,
    storage_uri: String,
    content_sha256: String,
) {
    seed_asset_for(
        assets,
        DOC_ID,
        asset_id,
        review_status,
        mime_type,
        storage_uri,
        content_sha256,
    )
    .await;
}

async fn harness() -> Harness {
    let password = Argon2Config::fast();
    let admin = UserRecord::new(
        Uuid::new_v4(),
        "admin.sop",
        password.hash_password(PASSWORD).expect("hash"),
        Role::AdminSop,
    );
    let engineer = UserRecord::new(
        Uuid::new_v4(),
        "engineer.ebis",
        password.hash_password(PASSWORD).expect("hash"),
        Role::UserKantor,
    );
    let users = Arc::new(InMemoryUserRepository::new(vec![
        admin.clone(),
        engineer.clone(),
    ]));
    let jwt = jwt_signer();
    let audit = Arc::new(InMemoryAuditSink::new());
    let auth = AppState::new(
        jwt.clone(),
        users,
        Arc::new(RateLimiter::new()),
        RateLimitConfig {
            requests_per_minute: 200,
            login_per_minute: 20,
            max_open_sessions: 3,
        },
        audit.clone(),
    );
    let documents = Arc::new(InMemoryDocumentRepository::new());
    documents
        .promote_version(&promotion(vec![
            "user_kantor".to_string(),
            "admin_sop".to_string(),
        ]))
        .await
        .expect("seed document");

    let assets_root = tempfile::tempdir().expect("temp dir");
    write_file(
        assets_root.path(),
        "ebis-doc-assets/v2/approved.png",
        b"approved-png",
    );
    write_file(
        assets_root.path(),
        "ebis-doc-assets/v2/pending.png",
        b"pending-png",
    );
    write_file(
        assets_root.path(),
        "ebis-doc-assets/v2/reviewed.png",
        b"rejected-png",
    );
    write_file(
        assets_root.path(),
        "ebis-doc-assets/v2/traversal.png",
        b"traversal",
    );
    write_file(
        assets_root.path(),
        "ebis-doc-assets/v2/CON.png",
        b"reserved",
    );

    let assets = Arc::new(InMemoryAssetRepository::new());
    let approved_id = format!("{DOC_ID}:v2:img0");
    let pending_id = format!("{DOC_ID}:v2:img1");
    let rejected_id = format!("{DOC_ID}:v2:img2");
    seed_asset(
        &assets,
        &approved_id,
        AssetReviewStatus::Approved,
        "image/png",
        format!("local://{DOC_ID}/v2/approved.png"),
        sha256_bytes(b"approved-png"),
    )
    .await;
    seed_asset(
        &assets,
        &pending_id,
        AssetReviewStatus::PendingReview,
        "image/png",
        format!("local://{DOC_ID}/v2/pending.png"),
        sha256_bytes(b"pending-png"),
    )
    .await;
    seed_asset(
        &assets,
        &rejected_id,
        AssetReviewStatus::Rejected,
        "image/png",
        format!("local://{DOC_ID}/v2/reviewed.png"),
        sha256_bytes(b"rejected-png"),
    )
    .await;

    let state = ApiState::new(auth, assets_root.path().to_path_buf())
        .with_dependencies(
            documents.clone(),
            assets.clone(),
            Arc::new(InMemoryGapRepository::new()),
        )
        .with_retrieval(
            Arc::new(StaticRetriever::default()),
            Arc::new(triage_engine::api::state::NoopVectorStore),
        );
    let (admin_token, _) = jwt
        .issue_access_token(&admin, Uuid::new_v4(), Utc::now())
        .expect("admin token");
    let (engineer_token, _) = jwt
        .issue_access_token(&engineer, Uuid::new_v4(), Utc::now())
        .expect("engineer token");
    Harness {
        app: triage_engine::api::router(state),
        audit,
        documents,
        assets,
        admin_token,
        engineer_token,
        assets_root,
        approved_id,
        pending_id,
        rejected_id,
    }
}

async fn send(
    app: &axum::Router,
    method: &str,
    uri: &str,
    token: &str,
    body: Option<Value>,
) -> (StatusCode, axum::http::HeaderMap, Vec<u8>) {
    let mut builder = Request::builder()
        .method(method)
        .uri(uri)
        .header("authorization", format!("Bearer {token}"));
    let request = match body {
        Some(value) => {
            builder = builder.header("content-type", "application/json");
            builder
                .body(Body::from(serde_json::to_vec(&value).expect("json")))
                .expect("request")
        }
        None => builder.body(Body::empty()).expect("request"),
    };
    let response = app.clone().oneshot(request).await.expect("response");
    let status = response.status();
    let headers = response.headers().clone();
    let bytes = axum::body::to_bytes(response.into_body(), 256 * 1024)
        .await
        .expect("body")
        .to_vec();
    (status, headers, bytes)
}

fn json_body(bytes: &[u8]) -> Value {
    serde_json::from_slice(bytes).unwrap_or(Value::Null)
}

#[tokio::test]
async fn asset_review_gate_hides_everything_but_approved_active_assets() {
    let harness = harness().await;
    let approved_uri = format!("/api/v1/assets/{}", harness.approved_id);
    let (status, headers, _) = send(
        &harness.app,
        "GET",
        &approved_uri,
        &harness.engineer_token,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(headers.get("content-type").expect("ct"), "image/png");
    assert_eq!(
        headers.get("etag").expect("etag"),
        &format!("\"{}\"", sha256_bytes(b"approved-png"))
    );
    assert_eq!(
        headers.get("cache-control").expect("cc"),
        "private, no-store"
    );
    assert_eq!(
        headers.get("x-content-type-options").expect("nosniff"),
        "nosniff"
    );
    assert!(
        harness
            .audit
            .contains_kind(AuditEventKind::AssetServed)
            .await
    );

    // pending and rejected are indistinguishable from missing, even for an admin.
    for asset_id in [&harness.pending_id, &harness.rejected_id] {
        for token in [&harness.engineer_token, &harness.admin_token] {
            let (status, _, _) = send(
                &harness.app,
                "GET",
                &format!("/api/v1/assets/{asset_id}"),
                token,
                None,
            )
            .await;
            assert_eq!(status, StatusCode::NOT_FOUND, "{asset_id}");
        }
    }

    let (status, _, _) = send(
        &harness.app,
        "GET",
        "/api/v1/assets/does-not-exist",
        &harness.engineer_token,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // Archived document hides its approved asset.
    harness
        .documents
        .archive(DOC_ID, Utc::now())
        .await
        .expect("archive");
    let (status, _, _) = send(
        &harness.app,
        "GET",
        &approved_uri,
        &harness.engineer_token,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn asset_review_gate_enforces_version_acl_and_path_hardening() {
    let harness = harness().await;
    let root = harness.assets_root.path();

    // A newer active version hides assets pinned to the old version.
    harness
        .documents
        .promote_version(&DocumentPromotion {
            new_version: 3,
            ..promotion(vec!["user_kantor".to_string(), "admin_sop".to_string()])
        })
        .await
        .expect("promote v3");
    let (status, _, _) = send(
        &harness.app,
        "GET",
        &format!("/api/v1/assets/{}", harness.approved_id),
        &harness.engineer_token,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "asset doc_version is stale");

    // Restore v2 (an explicit rollback) and re-check the remaining hardening cases.
    harness
        .documents
        .promote_version(&DocumentPromotion {
            allow_rollback: true,
            ..promotion(vec!["user_kantor".to_string(), "admin_sop".to_string()])
        })
        .await
        .expect("restore v2");

    // ACL: a document restricted to admin_sop hides the asset from user_kantor.
    let acl_doc = "ebis-doc-acl";
    harness
        .documents
        .promote_version(&DocumentPromotion {
            doc_id: acl_doc.to_string(),
            ..promotion(vec!["admin_sop".to_string()])
        })
        .await
        .expect("acl doc");
    let acl_asset = format!("{acl_doc}:v2:img0");
    write_file(root, &format!("{acl_doc}/v2/approved.png"), b"acl-png");
    seed_asset_for(
        &harness.assets,
        acl_doc,
        &acl_asset,
        AssetReviewStatus::Approved,
        "image/png",
        format!("local://{acl_doc}/v2/approved.png"),
        sha256_bytes(b"acl-png"),
    )
    .await;
    let (status, _, _) = send(
        &harness.app,
        "GET",
        &format!("/api/v1/assets/{acl_asset}"),
        &harness.engineer_token,
        None,
    )
    .await;
    assert_eq!(
        status,
        StatusCode::NOT_FOUND,
        "role_acl excludes user_kantor"
    );
    let (status, _, _) = send(
        &harness.app,
        "GET",
        &format!("/api/v1/assets/{acl_asset}"),
        &harness.admin_token,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "admin_sop is in the ACL");

    // Path hardening: traversal, reserved device name, s3 storage and non-whitelisted mime.
    for (asset_id, storage_uri, mime_type) in [
        (
            "bad-traversal",
            "local://../escape.png".to_string(),
            "image/png",
        ),
        (
            "bad-reserved",
            format!("local://{DOC_ID}/v2/CON.png"),
            "image/png",
        ),
        ("bad-s3", "s3://bucket/step1.png".to_string(), "image/png"),
        (
            "bad-mime",
            format!("local://{DOC_ID}/v2/approved.png"),
            "image/svg+xml",
        ),
    ] {
        seed_asset(
            &harness.assets,
            asset_id,
            AssetReviewStatus::Approved,
            mime_type,
            storage_uri,
            sha256_bytes(b"x"),
        )
        .await;
        let (status, _, bytes) = send(
            &harness.app,
            "GET",
            &format!("/api/v1/assets/{asset_id}"),
            &harness.engineer_token,
            None,
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{asset_id}");
        let body = json_body(&bytes);
        let code = body["error"]["code"].as_str().unwrap_or("");
        assert!(
            code == "ASSET_NOT_FOUND" || code == "ASSET_STORAGE_UNSUPPORTED",
            "{asset_id}: {code}"
        );
    }

    // Symlink escape: a link inside the root that resolves outside must be hidden.
    #[cfg(unix)]
    {
        let outside = harness
            .assets_root
            .path()
            .parent()
            .expect("parent")
            .join("outside-asset.png");
        std::fs::write(&outside, b"outside").expect("write outside");
        let link_relative = format!("{DOC_ID}/v2/link.png");
        let link_path = harness.assets_root.path().join(&link_relative);
        std::fs::create_dir_all(link_path.parent().expect("parent")).expect("mkdir");
        std::os::unix::fs::symlink(&outside, &link_path).expect("symlink");
        seed_asset(
            &harness.assets,
            "bad-symlink",
            AssetReviewStatus::Approved,
            "image/png",
            format!("local://{link_relative}"),
            sha256_bytes(b"outside"),
        )
        .await;
        let (status, _, _) = send(
            &harness.app,
            "GET",
            "/api/v1/assets/bad-symlink",
            &harness.engineer_token,
            None,
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND);
    }
}

#[tokio::test]
async fn admin_preview_shows_every_status_and_is_audited() {
    let harness = harness().await;
    let uri = format!("/api/v1/admin/assets/{}/preview", harness.pending_id);

    let (status, _, _) = send(&harness.app, "GET", &uri, &harness.engineer_token, None).await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    let (status, headers, bytes) =
        send(&harness.app, "GET", &uri, &harness.admin_token, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        headers.get("x-review-status").expect("status"),
        "pending_review"
    );
    assert_eq!(
        headers.get("cache-control").expect("cc"),
        "private, no-store"
    );
    assert_eq!(
        headers.get("x-content-type-options").expect("nosniff"),
        "nosniff"
    );
    assert_eq!(bytes, b"pending-png");
    assert!(
        harness
            .audit
            .contains_kind(AuditEventKind::AdminAssetPreviewed)
            .await
    );

    for asset_id in [&harness.approved_id, &harness.rejected_id] {
        let (status, headers, _) = send(
            &harness.app,
            "GET",
            &format!("/api/v1/admin/assets/{asset_id}/preview"),
            &harness.admin_token,
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{asset_id}");
        assert!(headers.get("x-review-status").is_some());
    }
}

#[tokio::test]
async fn review_endpoint_is_idempotent_and_reports_conflicts() {
    let harness = harness().await;
    let uri = format!("/api/v1/admin/assets/{}/review", harness.pending_id);

    let (status, _, _) = send(
        &harness.app,
        "POST",
        &uri,
        &harness.engineer_token,
        Some(serde_json::json!({ "decision": "approved" })),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    let (status, _, bytes) = send(
        &harness.app,
        "POST",
        &uri,
        &harness.admin_token,
        Some(serde_json::json!({ "decision": "approved", "note": "ok" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(json_body(&bytes)["review_status"], "approved");
    assert!(
        harness
            .audit
            .contains_kind(AuditEventKind::AssetApproved)
            .await
    );

    // Repeating the same decision is idempotent.
    let (status, _, bytes) = send(
        &harness.app,
        "POST",
        &uri,
        &harness.admin_token,
        Some(serde_json::json!({ "decision": "approved" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(json_body(&bytes)["review_status"], "approved");

    // A conflicting decision is refused.
    let (status, _, bytes) = send(
        &harness.app,
        "POST",
        &uri,
        &harness.admin_token,
        Some(serde_json::json!({ "decision": "rejected" })),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{:?}", json_body(&bytes));
    assert_eq!(json_body(&bytes)["error"]["code"], "REVIEW_CONFLICT");

    // Unknown decision value and unknown asset are rejected.
    let (status, _, _) = send(
        &harness.app,
        "POST",
        &uri,
        &harness.admin_token,
        Some(serde_json::json!({ "decision": "maybe" })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, _, _) = send(
        &harness.app,
        "POST",
        "/api/v1/admin/assets/missing/review",
        &harness.admin_token,
        Some(serde_json::json!({ "decision": "approved" })),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn asset_list_supports_status_filter_and_is_admin_only() {
    let harness = harness().await;

    let (status, _, _) = send(
        &harness.app,
        "GET",
        "/api/v1/admin/assets?review_status=pending_review",
        &harness.engineer_token,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    let (status, _, bytes) = send(
        &harness.app,
        "GET",
        "/api/v1/admin/assets?review_status=pending_review",
        &harness.admin_token,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{:?}", json_body(&bytes));
    let items = json_body(&bytes)["items"].as_array().expect("items").len();
    assert_eq!(items, 1, "only the pending asset matches the filter");

    let (status, _, _) = send(
        &harness.app,
        "GET",
        "/api/v1/admin/assets?review_status=weird",
        &harness.admin_token,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let (status, _, bytes) = send(
        &harness.app,
        "GET",
        &format!("/api/v1/admin/assets?doc_id={DOC_ID}&limit=2"),
        &harness.admin_token,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        json_body(&bytes)["items"].as_array().expect("items").len(),
        2
    );
    assert!(json_body(&bytes)["next_cursor"].as_str().is_some());
}
