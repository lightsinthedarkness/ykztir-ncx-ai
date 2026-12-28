#[path = "support/asset_review.rs"]
mod asset_review;
use asset_review::Captions;
use serde_json::json;
use std::sync::Arc;
use triage_engine::AssetRepository;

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
    captions: Arc<Captions>,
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
            ..RateLimitConfig::default()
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

    let assets = Arc::new(InMemoryAssetRepository::with_documents(documents.clone()));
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

    let captions = Arc::new(Captions::default());
    let state = ApiState::new(auth, assets_root.path().to_path_buf())
        .with_dependencies(
            documents.clone(),
            assets.clone(),
            Arc::new(InMemoryGapRepository::new()),
        )
        .with_retrieval(Arc::new(StaticRetriever::default()), captions.clone());
    let (admin_token, _) = jwt
        .issue_access_token(&admin, Uuid::new_v4(), Utc::now())
        .expect("admin token");
    let (engineer_token, _) = jwt
        .issue_access_token(&engineer, Uuid::new_v4(), Utc::now())
        .expect("engineer token");
    Harness {
        app: triage_engine::api::router(state),
        captions,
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
    assert_eq!(
        headers.get("content-disposition").expect("cd"),
        "inline; filename=\"approved.png\""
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
    // Every object-level denial is audited (spec §7), including unknown ids below.
    let denied = harness
        .audit
        .events()
        .await
        .into_iter()
        .filter(|event| event.kind == AuditEventKind::AuthzDenied)
        .count();
    assert_eq!(denied, 4, "two assets x two callers");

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

    // Path hardening that must stay indistinguishable from a missing asset.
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
        assert_eq!(
            json_body(&bytes)["error"]["code"],
            "ASSET_NOT_FOUND",
            "{asset_id} must not hint at the failed precondition"
        );
    }

    // s3:// on an approved + active + ACL-matching asset is the documented exception:
    // ASSET_STORAGE_UNSUPPORTED (still HTTP 404) survives the gate's hide().
    seed_asset(
        &harness.assets,
        "bad-s3",
        AssetReviewStatus::Approved,
        "image/png",
        "s3://bucket/step1.png".to_string(),
        sha256_bytes(b"x"),
    )
    .await;
    let (status, _, bytes) = send(
        &harness.app,
        "GET",
        "/api/v1/assets/bad-s3",
        &harness.engineer_token,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(
        json_body(&bytes)["error"]["code"],
        "ASSET_STORAGE_UNSUPPORTED"
    );

    // The same scheme before approval, or for a caller outside the ACL, leaks nothing.
    seed_asset(
        &harness.assets,
        "s3-pending",
        AssetReviewStatus::PendingReview,
        "image/png",
        "s3://bucket/pending.png".to_string(),
        sha256_bytes(b"x"),
    )
    .await;
    let (status, _, bytes) = send(
        &harness.app,
        "GET",
        "/api/v1/assets/s3-pending",
        &harness.engineer_token,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(json_body(&bytes)["error"]["code"], "ASSET_NOT_FOUND");

    seed_asset_for(
        &harness.assets,
        acl_doc,
        "s3-acl-denied",
        AssetReviewStatus::Approved,
        "image/png",
        "s3://bucket/acl.png".to_string(),
        sha256_bytes(b"x"),
    )
    .await;
    let (status, _, bytes) = send(
        &harness.app,
        "GET",
        "/api/v1/assets/s3-acl-denied",
        &harness.engineer_token,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(json_body(&bytes)["error"]["code"], "ASSET_NOT_FOUND");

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
async fn tampered_asset_bytes_are_hidden_from_users_and_reported_to_admins() {
    let harness = harness().await;
    let path = harness
        .assets_root
        .path()
        .join(format!("{DOC_ID}/v2/approved.png"));
    std::fs::write(&path, b"tampered-after-approval").expect("tamper");

    // The user path collapses an integrity mismatch into the same 404 as a missing asset
    // and audits the denial.
    let uri = format!("/api/v1/assets/{}", harness.approved_id);
    let (status, _, bytes) = send(&harness.app, "GET", &uri, &harness.engineer_token, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(json_body(&bytes)["error"]["code"], "ASSET_NOT_FOUND");
    assert!(
        harness
            .audit
            .contains_kind(AuditEventKind::AuthzDenied)
            .await
    );

    // The admin preview is transparent: a broken row is a server-side integrity failure.
    let preview = format!("/api/v1/admin/assets/{}/preview", harness.approved_id);
    let (status, _, bytes) = send(&harness.app, "GET", &preview, &harness.admin_token, None).await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(json_body(&bytes)["error"]["code"], "INTERNAL");
    assert!(
        !harness
            .audit
            .contains_kind(AuditEventKind::AdminAssetPreviewed)
            .await,
        "no preview audit for bytes that were never served"
    );
}

#[tokio::test]
async fn reject_decision_is_audited_once_and_unknown_fields_are_rejected() {
    let harness = harness().await;
    let uri = format!("/api/v1/admin/assets/{}/review", harness.pending_id);

    let (status, _, bytes) = send(
        &harness.app,
        "POST",
        &uri,
        &harness.admin_token,
        Some(serde_json::json!({ "decision": "rejected", "note": "not a SOP screenshot" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(json_body(&bytes)["review_status"], "rejected");
    assert_eq!(json_body(&bytes)["caption_indexed"], false);
    let rejected = |kinds: Vec<AuditEventKind>| {
        kinds
            .into_iter()
            .filter(|kind| *kind == AuditEventKind::AssetRejected)
            .count()
    };
    assert_eq!(rejected(harness.audit.kinds().await), 1);
    assert_eq!(
        harness.audit.count().await,
        1,
        "one audit record per decision"
    );

    // Repeating the same decision is idempotent and silent.
    let (status, _, _) = send(
        &harness.app,
        "POST",
        &uri,
        &harness.admin_token,
        Some(serde_json::json!({ "decision": "rejected" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(rejected(harness.audit.kinds().await), 1);

    // A conflicting decision is a 409 and writes nothing.
    let (status, _, bytes) = send(
        &harness.app,
        "POST",
        &uri,
        &harness.admin_token,
        Some(serde_json::json!({ "decision": "approved" })),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(json_body(&bytes)["error"]["code"], "REVIEW_CONFLICT");
    assert_eq!(rejected(harness.audit.kinds().await), 1);
    assert_eq!(harness.audit.count().await, 1, "exactly one review audit");

    // deny_unknown_fields: a stray key is refused by extraction, before any audit write.
    let (status, _, _) = send(
        &harness.app,
        "POST",
        &uri,
        &harness.admin_token,
        Some(serde_json::json!({ "decision": "approved", "reviewer": "someone" })),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(harness.audit.count().await, 1);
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
    assert_eq!(json_body(&bytes)["caption_indexed"], true);
    assert_eq!(*harness.captions.writes.lock().await, ["konfigurasi"]);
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
    assert_eq!(json_body(&bytes)["caption_indexed"], false);
    assert_eq!(harness.captions.writes.lock().await.len(), 1);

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
    let first_page = json_body(&bytes);
    let first_items = first_page["items"].as_array().expect("items");
    assert_eq!(first_items.len(), 2);
    let cursor = first_page["next_cursor"].as_str().expect("next_cursor");

    // Follow the cursor: page 2 holds the remaining asset and ends the listing.
    let (status, _, bytes) = send(
        &harness.app,
        "GET",
        &format!("/api/v1/admin/assets?doc_id={DOC_ID}&limit=2&cursor={cursor}"),
        &harness.admin_token,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let second_page = json_body(&bytes);
    let second_items = second_page["items"].as_array().expect("items");
    assert_eq!(second_items.len(), 1);
    assert!(second_page["next_cursor"].is_null());
    for item in second_items {
        assert!(
            !first_items
                .iter()
                .any(|first| first["asset_id"] == item["asset_id"]),
            "page 2 must not repeat page 1"
        );
    }
}

/// Regression (Whole-Branch Review): probing an oversized or space-containing asset_id must
/// still record `AuthzDenied` using the validated request_id header rather than failing audit
/// validation on untrusted path bytes.
#[tokio::test]
async fn asset_denial_audit_uses_validated_request_id_for_oversized_or_spaced_asset_id() {
    let harness = harness().await;
    let long_id = "a".repeat(140);
    let spaced_id = "bad%20asset%20id";

    for path in [
        format!("/api/v1/assets/{long_id}"),
        format!("/api/v1/assets/{spaced_id}"),
    ] {
        let (status, _, _) = send(&harness.app, "GET", &path, &harness.engineer_token, None).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
    }

    let events = harness.audit.events().await;
    let denied = events
        .iter()
        .filter(|event| {
            event.kind == AuditEventKind::AuthzDenied
                && event.detail["reason"] == "ASSET_ACCESS_DENIED"
        })
        .count();
    assert_eq!(
        denied, 2,
        "both oversized and spaced asset_id probes must be audited as AuthzDenied"
    );
    for event in events
        .iter()
        .filter(|event| event.kind == AuditEventKind::AuthzDenied)
    {
        let req_id = event.request_id.as_deref().unwrap_or("");
        assert!(!req_id.is_empty() && req_id.len() <= 128);
        assert!(!req_id.chars().any(char::is_whitespace));
    }
}

async fn queue() -> Harness {
    let h = harness().await;
    let mut archived = promotion(vec!["user_kantor".into()]);
    archived.doc_id = "archived".into();
    h.documents
        .promote_version(&archived)
        .await
        .expect("promote");
    h.documents
        .archive("archived", Utc::now())
        .await
        .expect("archive");
    let pending = h.assets.get(&h.pending_id).await.unwrap().unwrap();
    for (id, doc, version) in [
        ("old", DOC_ID, 1),
        ("archive", "archived", 2),
        ("both", "archived", 1),
        ("orphan", "missing", 2),
    ] {
        h.assets
            .seed(AssetRecord {
                asset_id: id.into(),
                doc_id: doc.into(),
                doc_version: version,
                reviewed_at: None,
                reviewed_by: None,
                ..pending.clone()
            })
            .await;
    }
    h
}

async fn admin_assets(h: &Harness, query: &str) -> Value {
    let (status, _, bytes) = send(
        &h.app,
        "GET",
        &format!("/api/v1/admin/assets?{query}"),
        &h.admin_token,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    json_body(&bytes)
}

const BULK: &str = "/api/v1/admin/assets/bulk-review";
async fn bulk(h: &Harness, body: Value) -> Value {
    let (status, _, bytes) = send(&h.app, "POST", BULK, &h.admin_token, Some(body)).await;
    assert_eq!(status, StatusCode::OK, "{:?}", json_body(&bytes));
    json_body(&bytes)
}

#[tokio::test]
async fn admin_asset_list_four_flag_combinations_and_hidden_version_not_marked_archived() {
    let h = queue().await;
    for archived in [false, true] {
        for inactive in [false, true] {
            let page = admin_assets(&h,&format!("review_status=pending_review&include_archived={archived}&include_inactive_versions={inactive}")).await;
            let rows = page["items"].as_array().unwrap();
            let count = (1 + usize::from(archived)) * (1 + usize::from(inactive));
            assert_eq!(rows.len(), count);
            assert_eq!(page["total_matching"], count);
            for (id, is_archive, active) in [
                (h.pending_id.as_str(), false, true),
                ("old", false, false),
                ("archive", true, true),
                ("both", true, false),
            ] {
                let found = rows.iter().find(|row| row["asset_id"] == id);
                assert_eq!(
                    found.is_some(),
                    (archived || !is_archive) && (inactive || active)
                );
                if let Some(row) = found {
                    assert_eq!(row["doc_is_archived"], is_archive);
                    assert_eq!(row["is_active_version"], active);
                }
            }
        }
    }
}

#[tokio::test]
async fn admin_asset_list_rejects_unknown_fields_enforces_admin_role_and_preserves_user_gate() {
    let h = queue().await;
    for (method, path, body, token, expected) in [
        (
            "GET",
            "/api/v1/admin/assets?unknown=true",
            None,
            &h.admin_token,
            StatusCode::BAD_REQUEST,
        ),
        (
            "GET",
            "/api/v1/admin/assets?include_archived=true",
            None,
            &h.engineer_token,
            StatusCode::FORBIDDEN,
        ),
        (
            "POST",
            BULK,
            Some(json!({"decision":"approved","asset_ids":["old"]})),
            &h.engineer_token,
            StatusCode::FORBIDDEN,
        ),
        (
            "POST",
            BULK,
            Some(json!({"decision":"approved","asset_ids":["old"],"typo":true})),
            &h.admin_token,
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
    ] {
        assert_eq!(send(&h.app, method, path, token, body).await.0, expected);
    }
    let result = bulk(
        &h,
        json!({"decision":"approved","asset_ids":["old","archive"]}),
    )
    .await;
    assert_eq!(result["applied"], 2);
    for id in ["old", "archive", h.pending_id.as_str()] {
        assert_eq!(
            send(
                &h.app,
                "GET",
                &format!("/api/v1/assets/{id}"),
                &h.engineer_token,
                None
            )
            .await
            .0,
            StatusCode::NOT_FOUND
        );
    }
    assert!(h
        .assets
        .approved_ids(DOC_ID, 1, &["user_kantor".into()])
        .await
        .unwrap()
        .is_empty());
    assert!(h
        .assets
        .approved_ids("archived", 2, &["user_kantor".into()])
        .await
        .unwrap()
        .is_empty());
    assert!(h
        .assets
        .approved_ids(DOC_ID, 2, &["other".into()])
        .await
        .unwrap()
        .is_empty());
}

#[tokio::test]
async fn bulk_review_preserves_repository_error_before_first_mutation() {
    let h = harness().await;
    // A malformed document key causes a real registry error, not a missing asset.
    let pending = h.assets.get(&h.pending_id).await.unwrap().unwrap();
    h.assets
        .seed(AssetRecord {
            asset_id: "invalid-doc".into(),
            doc_id: " ".into(),
            ..pending.clone()
        })
        .await;
    let body = json!({"decision":"approved","asset_ids":["invalid-doc",h.pending_id]});
    let (status, _, bytes) = send(&h.app, "POST", BULK, &h.admin_token, Some(body)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(json_body(&bytes)["error"]["code"], "INVALID_ARGUMENT");
    assert_eq!(h.assets.get(&h.pending_id).await.unwrap(), Some(pending));
    assert_eq!(h.audit.count().await, 0);
    assert!(h.captions.writes.lock().await.is_empty());
}

#[tokio::test]
async fn archived_asset_approval_reports_no_caption_publication() {
    let h = queue().await;
    let page = admin_assets(&h, "review_status=pending_review&include_archived=true").await;
    assert!(page["items"]
        .as_array()
        .unwrap()
        .iter()
        .any(|row| row["asset_id"] == "archive" && row["doc_is_archived"] == true));
    let (status, _, bytes) = send(
        &h.app,
        "POST",
        "/api/v1/admin/assets/archive/review",
        &h.admin_token,
        Some(json!({"decision":"approved"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(json_body(&bytes)["review_status"], "approved");
    assert_eq!(json_body(&bytes)["caption_indexed"], false);
    assert!(h.captions.writes.lock().await.is_empty());
    assert!(h.audit.contains_kind(AuditEventKind::AssetApproved).await);
}

#[tokio::test]
async fn approval_publication_requires_the_same_review_and_document_revision() {
    use triage_engine::api::state::NoopVectorStore;
    use triage_engine::db::repositories::assets::CaptionPublication;
    use triage_engine::{ReviewDecision, ReviewOutcome};

    let h = harness().await;
    let approved_at = Utc::now();
    let outcome = h
        .assets
        .decide_review(
            &h.pending_id,
            ReviewDecision::Approve,
            Uuid::new_v4(),
            approved_at,
        )
        .await
        .unwrap();
    let ReviewOutcome::Applied(receipt) = outcome else {
        panic!("expected approval receipt");
    };
    assert_eq!(receipt.reviewed_at, approved_at);
    assert_eq!(receipt.doc_id, DOC_ID);
    assert_eq!(receipt.doc_version, 2);
    assert_eq!(receipt.content_sha256, sha256_bytes(b"pending-png"));
    assert_eq!(receipt.approved_caption, "konfigurasi");
    let empty = h
        .assets
        .reindex_if_current(&receipt, &NoopVectorStore)
        .await
        .unwrap();
    assert_eq!(empty, CaptionPublication::NotPublished);
    let mut wrong_time = receipt.clone();
    wrong_time.reviewed_at += chrono::Duration::seconds(1);
    let mut wrong_reviewer = receipt.clone();
    wrong_reviewer.reviewed_by = Uuid::new_v4();
    let mut wrong_doc = receipt.clone();
    wrong_doc.doc_id = "different".into();
    for stale in [wrong_time, wrong_reviewer, wrong_doc] {
        let publication = h
            .assets
            .reindex_if_current(&stale, h.captions.as_ref())
            .await
            .unwrap();
        assert_eq!(publication, CaptionPublication::NotPublished);
    }
    let mut next = promotion(vec!["user_kantor".into()]);
    next.updated_at = approved_at + chrono::Duration::seconds(1);
    h.documents.promote_version(&next).await.unwrap();
    h.assets
        .reindex_if_current(&receipt, h.captions.as_ref())
        .await
        .unwrap();
    assert!(h.captions.writes.lock().await.is_empty());
}

#[tokio::test]
async fn admin_asset_list_pagination_and_exact_total_matching() {
    let h = queue().await;
    let filter = "review_status=pending_review&include_inactive_versions=true&limit=1";
    let first = admin_assets(&h, filter).await;
    let second = admin_assets(
        &h,
        &format!("{filter}&cursor={}", first["next_cursor"].as_str().unwrap()),
    )
    .await;
    assert_ne!(
        first["items"][0]["asset_id"],
        second["items"][0]["asset_id"]
    );
    assert!(second["next_cursor"].is_null());
    let end = triage_engine::PageCursor::new(
        Utc::now(),
        second["items"][0]["asset_id"].as_str().unwrap(),
    )
    .encode();
    let empty = admin_assets(&h, &format!("{filter}&cursor={end}")).await;
    assert_eq!(empty["items"], json!([]));
    for page in [first, second, empty] {
        assert_eq!(page["total_matching"], 2);
    }
    assert_eq!(h.assets.count(&Default::default()).await.unwrap(), 3);
}

#[tokio::test]
async fn bulk_review_by_sha256_excludes_archived_and_inactive_and_audits_opt_in_and_noop() {
    let h = queue().await;
    let mut body = json!({"decision":"approved","content_sha256":sha256_bytes(b"pending-png")});
    let default = bulk(&h, body.clone()).await;
    assert_eq!(default["total"], 1);
    assert_eq!(default["applied"], 1);
    assert_eq!(default["caption_indexed"], 1);
    assert_eq!(default["caption_suppressed"], 0);
    assert_eq!(default["skipped_out_of_scope"], 0);
    let replay = bulk(&h, body.clone()).await;
    assert_eq!(replay["applied"], 0);
    assert_eq!(replay["caption_indexed"], 0);
    assert_eq!(replay["caption_suppressed"], 0);
    assert_eq!(h.audit.count().await, 1);
    body["include_archived"] = json!(true);
    body["include_inactive_versions"] = json!(true);
    let opted_in = bulk(&h, body).await;
    assert_eq!(opted_in["applied"], 3);
    assert_eq!(opted_in["caption_indexed"], 0);
    assert_eq!(opted_in["caption_suppressed"], 3);
    let events = h.audit.events().await;
    assert_eq!(events.len(), 2);
    assert_eq!(events[0].detail["caption_indexed_count"], 1);
    assert_eq!(events[1].detail["caption_suppressed_count"], 3);
    for (event, opt_in) in events.iter().zip([false, true]) {
        assert_eq!(event.kind, AuditEventKind::AssetApproved);
        assert_eq!(event.detail["bulk"], true);
        assert_eq!(event.detail["scope_mode"], "sha256");
        assert_eq!(event.detail["include_archived"], opt_in);
        assert_eq!(event.detail["include_inactive_versions"], opt_in);
        assert_eq!(event.detail["skipped_out_of_scope_count"], 0);
    }
    assert_eq!(*h.captions.writes.lock().await, ["konfigurasi"]);
}

#[tokio::test]
async fn bulk_review_explicit_ids_bypasses_scope_by_design_and_skips_reindex_on_reject() {
    let h = queue().await;
    for mut body in [
        json!({"doc_id":"another-document"}),
        json!({"doc_id":" "}),
        json!({"include_archived":true}),
        json!({"include_inactive_versions":true}),
    ] {
        body["asset_ids"] = json!([h.pending_id]);
        body["decision"] = json!("approved");
        let (status, _, bytes) = send(&h.app, "POST", BULK, &h.admin_token, Some(body)).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(json_body(&bytes)["error"]["code"], "INVALID_ARGUMENT");
    }
    assert_eq!(h.audit.count().await, 0);
    let body =
        json!({"asset_ids":["old","archive","both",h.pending_id,"missing"],"decision":"rejected"});
    let result = bulk(&h, body.clone()).await;
    assert_eq!(result["applied"], 4);
    assert_eq!(result["caption_indexed"], 0);
    assert_eq!(result["caption_suppressed"], 0);
    assert_eq!(result["missing"], 1);
    assert_eq!(result["skipped_out_of_scope"], 0);
    assert_eq!(bulk(&h, body).await["unchanged"], 4);
    let approval = json!({"asset_ids":[h.pending_id],"decision":"approved"});
    assert_eq!(bulk(&h, approval).await["conflicts"], 1);
    let events = h.audit.events().await;
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].kind, AuditEventKind::AssetRejected);
    assert_eq!(events[0].detail["scope_mode"], "explicit_ids");
    assert_eq!(events[0].detail["include_archived"], false);
    assert_eq!(events[0].detail["include_inactive_versions"], false);
    assert!(h.captions.writes.lock().await.is_empty());
}

// ---------------------------------------------------------------------------
// Phase 6 F6.3 / H10c + A01 / A02 / A13
// ---------------------------------------------------------------------------

#[tokio::test]
async fn f6_h10_unchanged_approval_retry_reindexes_after_transient_store_failure_and_reject_never_reindexes(
) {
    let h = harness().await;
    *h.captions.fail_next_writes.lock().await = 1;
    let uri = format!("/api/v1/admin/assets/{}/review", h.pending_id);

    // First approval commits in storage, then publication fails transiently.
    let (status, _, bytes) = send(
        &h.app,
        "POST",
        &uri,
        &h.admin_token,
        Some(json!({ "decision": "approved" })),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::INTERNAL_SERVER_ERROR,
        "{:?}",
        json_body(&bytes)
    );
    assert_eq!(
        h.assets
            .get(&h.pending_id)
            .await
            .expect("get")
            .expect("asset")
            .review_status,
        AssetReviewStatus::Approved
    );
    assert!(h.captions.writes.lock().await.is_empty());

    // Identical retry (UnchangedApproved receipt from stored reviewed_by/reviewed_at) repairs it.
    let (status, _, bytes) = send(
        &h.app,
        "POST",
        &uri,
        &h.admin_token,
        Some(json!({ "decision": "approved" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{:?}", json_body(&bytes));
    assert_eq!(json_body(&bytes)["review_status"], "approved");
    assert_eq!(json_body(&bytes)["caption_indexed"], true);
    assert_eq!(*h.captions.writes.lock().await, ["konfigurasi"]);

    // A third replay is fully published: 0 extra writes and caption_indexed=false.
    let (status, _, bytes) = send(
        &h.app,
        "POST",
        &uri,
        &h.admin_token,
        Some(json!({ "decision": "approved" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{:?}", json_body(&bytes));
    assert_eq!(json_body(&bytes)["caption_indexed"], false);
    assert_eq!(h.captions.writes.lock().await.len(), 1);
    let approved_audits = h
        .audit
        .kinds()
        .await
        .into_iter()
        .filter(|kind| *kind == AuditEventKind::AssetApproved)
        .count();
    assert_eq!(
        approved_audits, 1,
        "replay must not duplicate AssetApproved audit"
    );

    // Reject never reindexes (first decision and replay).
    seed_asset(
        &h.assets,
        "reject-target",
        AssetReviewStatus::PendingReview,
        "image/png",
        format!("local://{DOC_ID}/v2/reject.png"),
        sha256_bytes(b"reject-png"),
    )
    .await;
    for _ in 0..2 {
        let (status, _, bytes) = send(
            &h.app,
            "POST",
            "/api/v1/admin/assets/reject-target/review",
            &h.admin_token,
            Some(json!({ "decision": "rejected" })),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{:?}", json_body(&bytes));
        assert_eq!(json_body(&bytes)["caption_indexed"], false);
        assert_eq!(h.captions.writes.lock().await.len(), 1);
    }
}

#[tokio::test]
async fn f6_r6_h10c_bulk_sha_recovery_prioritizes_incomplete_publication_at_501_boundary() {
    let h = harness().await;
    let sha = sha256_bytes(b"bulk-501-caption");
    for idx in 0..501usize {
        seed_asset(
            &h.assets,
            &format!("bulk501-{idx:04}"),
            AssetReviewStatus::PendingReview,
            "image/png",
            format!("local://{DOC_ID}/v2/bulk-{idx:04}.png"),
            sha.clone(),
        )
        .await;
    }
    *h.captions.fail_next_writes.lock().await = 1;
    let body = json!({ "decision": "approved", "content_sha256": sha });

    // First request: first asset approval commits, publication fails transiently.
    let (status, _, bytes) = send(&h.app, "POST", BULK, &h.admin_token, Some(body.clone())).await;
    assert_eq!(
        status,
        StatusCode::INTERNAL_SERVER_ERROR,
        "{:?}",
        json_body(&bytes)
    );
    assert_eq!(
        h.assets
            .get("bulk501-0000")
            .await
            .expect("get")
            .expect("asset")
            .review_status,
        AssetReviewStatus::Approved
    );
    assert_eq!(
        h.assets
            .get("bulk501-0500")
            .await
            .expect("get")
            .expect("asset")
            .review_status,
        AssetReviewStatus::PendingReview
    );
    assert!(h.captions.writes.lock().await.is_empty());

    // Retry: the incomplete-publication approved asset is prioritised over the 500 pending.
    let result = bulk(&h, body.clone()).await;
    assert_eq!(result["total"], 500);
    assert_eq!(result["applied"], 499);
    assert_eq!(result["unchanged"], 1);
    assert_eq!(result["caption_indexed"], 500);
    assert_eq!(result["caption_suppressed"], 0);
    assert_eq!(result["caption_already_complete"], 0);
    assert_eq!(result["caption_receipt_mismatch"], 0);
    assert_eq!(
        h.assets
            .get("bulk501-0000")
            .await
            .expect("get")
            .expect("asset")
            .review_status,
        AssetReviewStatus::Approved
    );
    assert_eq!(
        h.assets
            .get("bulk501-0500")
            .await
            .expect("get")
            .expect("asset")
            .review_status,
        AssetReviewStatus::PendingReview,
        "hard cap 500 must keep the 501st pending asset untouched"
    );
    assert_eq!(h.captions.writes.lock().await.len(), 500);
    let events = h.audit.events().await;
    assert_eq!(events.len(), 2, "failed request + retry audit records");
    let retry_audit = events.last().expect("retry audit");
    assert_eq!(retry_audit.kind, AuditEventKind::AssetApproved);
    assert_eq!(retry_audit.detail["applied_count"], 499);
    assert_eq!(retry_audit.detail["unchanged_count"], 1);
    assert_eq!(retry_audit.detail["caption_indexed_count"], 500);
    assert_eq!(retry_audit.detail["caption_suppressed_count"], 0);
}

#[tokio::test]
async fn f6_bulk_sha_skips_500_ineligible_approvals_for_pending_501() {
    let h = harness().await;
    let mut archived = promotion(vec!["user_kantor".into()]);
    archived.doc_id = "archived".into();
    h.documents.promote_version(&archived).await.unwrap();
    h.documents.archive("archived", Utc::now()).await.unwrap();
    let pending = h.assets.get(&h.pending_id).await.unwrap().unwrap();
    for idx in 0..500 {
        let mut row = AssetRecord {
            asset_id: format!("boundary-{idx:04}"),
            review_status: AssetReviewStatus::Approved,
            ..pending.clone()
        };
        match idx % 3 {
            0 => row.caption = "  ".into(),
            1 => row.doc_id = "archived".into(),
            _ => row.doc_version = 1,
        }
        h.assets.seed(row).await;
    }
    let body = json!({"decision":"approved", "content_sha256":pending.content_sha256,
        "include_archived":true, "include_inactive_versions":true});
    let response = bulk(&h, body).await;
    asset_review::assert_boundary_counts(&response, 1, 499);
    assert_eq!(
        h.assets
            .get(&h.pending_id)
            .await
            .unwrap()
            .unwrap()
            .review_status,
        AssetReviewStatus::Approved
    );
    assert_eq!(
        h.captions.inspections.lock().await.as_slice(),
        [h.pending_id.as_str()]
    );
    assert_eq!(h.captions.published.lock().await[0].2, h.pending_id);
    let events = h.audit.events().await;
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].kind, AuditEventKind::AssetApproved);
    assert_eq!(events[0].detail["sample_asset_ids"], json!([h.pending_id]));
    assert_eq!(events[0].detail["applied_count"], 1);
    assert_eq!(events[0].detail["unchanged_count"], 499);
    assert_eq!(events[0].detail["caption_indexed_count"], 1);
    assert_eq!(events[0].detail["caption_suppressed_count"], 499);
}

#[tokio::test]
async fn f6_bulk_sha_repairs_approved_501_after_500_published() {
    let h = harness().await;
    let tail = h.assets.get(&h.approved_id).await.unwrap().unwrap();
    for idx in 0..500 {
        let asset_id = format!("boundary-{idx:04}");
        h.captions.published.lock().await.push((
            DOC_ID.into(),
            2,
            asset_id.clone(),
            tail.caption.clone(),
        ));
        h.assets
            .seed(AssetRecord {
                asset_id,
                ..tail.clone()
            })
            .await;
    }
    let response = bulk(
        &h,
        json!({"decision":"approved", "content_sha256":tail.content_sha256}),
    )
    .await;
    asset_review::assert_boundary_counts(&response, 0, 0);
    assert_eq!(h.captions.writes.lock().await.len(), 1);
    assert_eq!(h.captions.published.lock().await[500].2, h.approved_id);
    assert_eq!(h.audit.count().await, 0);
}

#[tokio::test]
async fn f6_bulk_sha_inspection_failure_stops_before_review() {
    let h = harness().await;
    let pending = h.assets.get(&h.pending_id).await.unwrap().unwrap();
    h.assets
        .seed(AssetRecord {
            asset_id: "absent-receipt".into(),
            review_status: AssetReviewStatus::Approved,
            reviewed_at: None,
            ..pending.clone()
        })
        .await;
    for id in ["first", "second"] {
        h.assets
            .seed(AssetRecord {
                asset_id: id.into(),
                review_status: AssetReviewStatus::Approved,
                ..pending.clone()
            })
            .await;
    }
    *h.captions.fail_next_inspection.lock().await = true;
    let body = json!({"decision":"approved","content_sha256":pending.content_sha256});
    let (status, _, bytes) = send(&h.app, "POST", BULK, &h.admin_token, Some(body)).await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(json_body(&bytes)["error"]["code"], "INTERNAL");
    assert_eq!(*h.captions.inspections.lock().await, ["first"]);
    assert_eq!(h.assets.get(&h.pending_id).await.unwrap(), Some(pending));
    assert!(h.captions.writes.lock().await.is_empty());
    assert_eq!(h.audit.count().await, 0);
}

#[tokio::test]
async fn f6_bulk_explicit_ids_repairs_failed_write_once_without_reapproval() {
    let h = harness().await;
    *h.captions.fail_next_writes.lock().await = 1;
    let body = json!({"decision":"approved","asset_ids":[h.pending_id]});
    let (status, _, bytes) = send(&h.app, "POST", BULK, &h.admin_token, Some(body.clone())).await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(json_body(&bytes)["error"]["code"], "INTERNAL");
    let approved = h.assets.get(&h.pending_id).await.unwrap().unwrap();
    assert_eq!(approved.review_status, AssetReviewStatus::Approved);
    assert!(h.captions.writes.lock().await.is_empty());
    let events = h.audit.events().await;
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].kind, AuditEventKind::AssetApproved);
    assert_eq!(events[0].detail["scope_mode"], "explicit_ids");
    assert_eq!(events[0].detail["partial_error"], true);
    for (indexed, complete) in [(1, 0), (0, 1)] {
        let result = bulk(&h, body.clone()).await;
        assert_eq!(result["applied"], 0);
        assert_eq!(result["unchanged"], 1);
        assert_eq!(result["caption_indexed"], indexed);
        assert_eq!(result["caption_already_complete"], complete);
        assert_eq!(result["caption_suppressed"], 0);
        assert_eq!(result["caption_receipt_mismatch"], 0);
        assert_eq!(
            h.assets.get(&h.pending_id).await.unwrap().as_ref(),
            Some(&approved)
        );
        assert_eq!(*h.captions.writes.lock().await, ["konfigurasi"]);
        assert_eq!(h.audit.count().await, 1);
    }
}

#[tokio::test]
async fn f6_r6_a02_bulk_review_distinguishes_complete_mismatch_suppressed_repaired() {
    use triage_engine::api::state::NoopVectorStore;
    use triage_engine::db::repositories::assets::CaptionPublicationOutcome;
    use triage_engine::{ReviewDecision, ReviewOutcome};

    // Repaired then AlreadyComplete via bulk SHA replay.
    let h = harness().await;
    let sha = sha256_bytes(b"pending-png");
    let body = json!({ "decision": "approved", "content_sha256": sha });
    let repaired = bulk(&h, body.clone()).await;
    assert_eq!(repaired["applied"], 1);
    assert_eq!(repaired["caption_indexed"], 1);
    assert_eq!(repaired["caption_suppressed"], 0);
    assert_eq!(repaired["caption_already_complete"], 0);
    assert_eq!(repaired["caption_receipt_mismatch"], 0);
    let complete = bulk(&h, body).await;
    assert_eq!(complete["applied"], 0);
    assert_eq!(complete["unchanged"], 1);
    assert_eq!(complete["caption_indexed"], 0);
    assert_eq!(complete["caption_suppressed"], 0);
    assert_eq!(complete["caption_already_complete"], 1);
    assert_eq!(*h.captions.writes.lock().await, ["konfigurasi"]);

    // Suppressed: approving an archived-document asset leaves caption publication ineligible.
    // Explicit `asset_ids` bypass selection scope, so the scope flags are not part of the request;
    // publication checks admission against the default scope (archived documents excluded).
    let h2 = queue().await;
    let suppressed = bulk(
        &h2,
        json!({
            "decision": "approved",
            "asset_ids": ["archive"]
        }),
    )
    .await;
    assert_eq!(suppressed["applied"], 1);
    assert_eq!(suppressed["caption_indexed"], 0);
    assert_eq!(suppressed["caption_suppressed"], 1);
    assert_eq!(suppressed["caption_already_complete"], 0);
    assert_eq!(suppressed["caption_receipt_mismatch"], 0);
    assert!(h2.captions.writes.lock().await.is_empty());

    // ReceiptMismatch: a stale receipt (different reviewed_at) is explicitly distinguished.
    let h3 = harness().await;
    let actor = Uuid::new_v4();
    let reviewed_at = Utc::now();
    let outcome = h3
        .assets
        .decide_review(&h3.pending_id, ReviewDecision::Approve, actor, reviewed_at)
        .await
        .expect("approve");
    let ReviewOutcome::Applied(receipt) = outcome else {
        panic!("expected Applied receipt");
    };
    let mut wrong_time = receipt.clone();
    wrong_time.reviewed_at += chrono::Duration::seconds(1);
    assert_eq!(
        h3.assets
            .reindex_if_current_detailed(&wrong_time, h3.captions.as_ref())
            .await
            .expect("detailed mismatch"),
        CaptionPublicationOutcome::ReceiptMismatch
    );
    assert!(h3.captions.writes.lock().await.is_empty());

    // Repaired via detailed path, then AlreadyComplete on replay (0 extra writes).
    assert_eq!(
        h3.assets
            .reindex_if_current_detailed(&receipt, h3.captions.as_ref())
            .await
            .expect("detailed repair"),
        CaptionPublicationOutcome::Repaired
    );
    assert_eq!(h3.captions.writes.lock().await.len(), 1);
    assert_eq!(
        h3.assets
            .reindex_if_current_detailed(&receipt, h3.captions.as_ref())
            .await
            .expect("detailed complete"),
        CaptionPublicationOutcome::AlreadyComplete
    );
    assert_eq!(h3.captions.writes.lock().await.len(), 1);

    // Suppressed internal outcome: valid receipt but store has no chunk to repair.
    let h4 = harness().await;
    let outcome = h4
        .assets
        .decide_review(
            &h4.pending_id,
            ReviewDecision::Approve,
            Uuid::new_v4(),
            Utc::now(),
        )
        .await
        .expect("approve");
    let ReviewOutcome::Applied(receipt) = outcome else {
        panic!("expected Applied receipt");
    };
    assert_eq!(
        h4.assets
            .reindex_if_current_detailed(&receipt, &NoopVectorStore)
            .await
            .expect("detailed suppressed"),
        CaptionPublicationOutcome::Suppressed
    );
}

#[tokio::test]
async fn f6_r6_a13_decide_review_replay_keeps_unchanged_contract_while_recovering_path_returns_receipt(
) {
    use triage_engine::db::repositories::assets::AssetScope;
    use triage_engine::{ReviewDecision, ReviewOutcome};

    let h = harness().await;
    let original_actor = Uuid::new_v4();
    let original_at = Utc::now();
    let applied = h
        .assets
        .decide_review(
            &h.pending_id,
            ReviewDecision::Approve,
            original_actor,
            original_at,
        )
        .await
        .expect("approve");
    assert!(matches!(applied, ReviewOutcome::Applied(_)));

    // A13: the legacy `decide_review` replay contract stays exactly `ReviewOutcome::Unchanged`.
    assert_eq!(
        h.assets
            .decide_review(
                &h.pending_id,
                ReviewDecision::Approve,
                Uuid::new_v4(),
                Utc::now(),
            )
            .await
            .expect("replay"),
        ReviewOutcome::Unchanged
    );

    // Dedicated recovery path returns a receipt rebuilt from stored reviewed_by/reviewed_at.
    let recovered = h
        .assets
        .decide_review_recovering(
            &h.pending_id,
            ReviewDecision::Approve,
            Uuid::new_v4(),
            Utc::now(),
        )
        .await
        .expect("recovering replay");
    let ReviewOutcome::UnchangedApproved(stored_receipt) = recovered else {
        panic!("expected UnchangedApproved receipt");
    };
    assert_eq!(stored_receipt.reviewed_by, original_actor);
    assert_eq!(stored_receipt.reviewed_at, original_at);
    assert_eq!(stored_receipt.asset_id, h.pending_id);
    assert_eq!(stored_receipt.approved_caption, "konfigurasi");

    // Scoped recovery path keeps all scope/sha guards intact.
    let sha = sha256_bytes(b"pending-png");
    let scoped = h
        .assets
        .decide_review_scoped_recovering(
            &h.pending_id,
            &sha,
            Some(DOC_ID),
            AssetScope::default(),
            ReviewDecision::Approve,
            Uuid::new_v4(),
            Utc::now(),
        )
        .await
        .expect("scoped recovering replay");
    assert!(matches!(scoped, ReviewOutcome::UnchangedApproved(_)));
    assert_eq!(
        h.assets
            .decide_review_scoped_recovering(
                &h.pending_id,
                &"0".repeat(64),
                Some(DOC_ID),
                AssetScope::default(),
                ReviewDecision::Approve,
                Uuid::new_v4(),
                Utc::now(),
            )
            .await
            .expect("wrong sha"),
        ReviewOutcome::OutOfScope
    );
    assert_eq!(
        h.assets
            .decide_review_scoped_recovering(
                &h.pending_id,
                &sha,
                Some("another-doc"),
                AssetScope::default(),
                ReviewDecision::Approve,
                Uuid::new_v4(),
                Utc::now(),
            )
            .await
            .expect("wrong doc"),
        ReviewOutcome::OutOfScope
    );

    // Reject replay never produces an approval receipt.
    assert_eq!(
        h.assets
            .decide_review_recovering(
                &h.rejected_id,
                ReviewDecision::Reject,
                Uuid::new_v4(),
                Utc::now(),
            )
            .await
            .expect("reject replay"),
        ReviewOutcome::Unchanged
    );

    // Approved asset without stored reviewed_by/reviewed_at degrades to plain Unchanged.
    let template = h
        .assets
        .get(&h.pending_id)
        .await
        .expect("get")
        .expect("asset");
    h.assets
        .seed(AssetRecord {
            asset_id: "approved-no-audit".to_string(),
            review_status: AssetReviewStatus::Approved,
            reviewed_by: None,
            reviewed_at: None,
            ..template
        })
        .await;
    assert_eq!(
        h.assets
            .decide_review_recovering(
                "approved-no-audit",
                ReviewDecision::Approve,
                Uuid::new_v4(),
                Utc::now(),
            )
            .await
            .expect("no stored receipt"),
        ReviewOutcome::Unchanged
    );
}

#[tokio::test]
async fn f7_admin_pending_counts_and_asset_priority_filter_enforce_rbac_and_accuracy() {
    use triage_engine::db::repositories::gaps::{GapRepository, GapStatus};

    let password = Argon2Config::fast();
    let admin = UserRecord::new(
        Uuid::new_v4(),
        "f7.admin.priority",
        password.hash_password(PASSWORD).unwrap(),
        Role::AdminSop,
    );
    let engineer = UserRecord::new(
        Uuid::new_v4(),
        "f7.user.priority",
        password.hash_password(PASSWORD).unwrap(),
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
        RateLimitConfig::default(),
        audit,
    );
    let documents = Arc::new(InMemoryDocumentRepository::new());
    let assets = Arc::new(InMemoryAssetRepository::with_documents(documents.clone()));
    let gaps = Arc::new(InMemoryGapRepository::new());
    let root = tempfile::tempdir().unwrap();

    let promote =
        |doc_id: &str, filename: &str, seg: SopSegment, source_type: SourceType, ver: i32| {
            DocumentPromotion {
                doc_id: doc_id.to_string(),
                source_filename: filename.to_string(),
                segment: seg,
                source_type,
                role_acl: vec!["user_kantor".into(), "admin_sop".into()],
                new_version: ver,
                allow_rollback: false,
                valid_from: Utc::now(),
                chunk_count: 1,
                updated_at: Utc::now(),
            }
        };

    // Active SOPs: doc-high (3 pending), doc-tie-a (2 pending), doc-tie-b (2 pending), doc-zero (0 pending, 1 approved).
    for (id, file, seg, st, ver) in [
        (
            "doc-high",
            "high.docx",
            SopSegment::Ebis,
            SourceType::Sop,
            2,
        ),
        (
            "doc-tie-a",
            "tie-a.docx",
            SopSegment::Retail,
            SourceType::Sop,
            2,
        ),
        (
            "doc-tie-b",
            "tie-b.docx",
            SopSegment::Wibs,
            SourceType::Sop,
            2,
        ),
        (
            "doc-zero",
            "zero.docx",
            SopSegment::General,
            SourceType::Sop,
            2,
        ),
        (
            "doc-pack",
            "pack.md",
            SopSegment::General,
            SourceType::DomainPack,
            2,
        ),
        (
            "doc-arch",
            "arch.docx",
            SopSegment::Ebis,
            SourceType::Sop,
            2,
        ),
    ] {
        documents
            .promote_version(&promote(id, file, seg, st, ver))
            .await
            .unwrap();
    }
    documents.archive("doc-arch", Utc::now()).await.unwrap();

    let seed = |asset_id: &str, doc_id: &str, ver: i32, status: AssetReviewStatus| AssetRecord {
        asset_id: asset_id.to_string(),
        doc_id: doc_id.to_string(),
        doc_version: ver,
        storage_uri: format!("local://{doc_id}/v{ver}/{asset_id}.png"),
        mime_type: "image/png".to_string(),
        content_sha256: sha256_bytes(asset_id.as_bytes()),
        caption: "cap".to_string(),
        section_heading: "Sec".to_string(),
        review_status: status,
        reviewed_by: None,
        reviewed_at: None,
    };

    // Active pending SOP assets: 3 + 2 + 2 = 7.
    for id in ["doc-high:a3", "doc-high:a2", "doc-high:a1"] {
        assets
            .seed(seed(id, "doc-high", 2, AssetReviewStatus::PendingReview))
            .await;
    }
    for id in ["doc-tie-a:a2", "doc-tie-a:a1"] {
        assets
            .seed(seed(id, "doc-tie-a", 2, AssetReviewStatus::PendingReview))
            .await;
    }
    for id in ["doc-tie-b:a2", "doc-tie-b:a1"] {
        assets
            .seed(seed(id, "doc-tie-b", 2, AssetReviewStatus::PendingReview))
            .await;
    }
    // Non-counting assets: approved, rejected, inactive version, domain_pack, archived.
    assets
        .seed(seed(
            "doc-zero:app",
            "doc-zero",
            2,
            AssetReviewStatus::Approved,
        ))
        .await;
    assets
        .seed(seed(
            "doc-high:rej",
            "doc-high",
            2,
            AssetReviewStatus::Rejected,
        ))
        .await;
    assets
        .seed(seed(
            "doc-high:old",
            "doc-high",
            1,
            AssetReviewStatus::PendingReview,
        ))
        .await;
    for i in 1..=5 {
        assets
            .seed(seed(
                &format!("doc-pack:p{i}"),
                "doc-pack",
                2,
                AssetReviewStatus::PendingReview,
            ))
            .await;
    }
    assets
        .seed(seed(
            "doc-arch:p1",
            "doc-arch",
            2,
            AssetReviewStatus::PendingReview,
        ))
        .await;

    // Gaps: 2 open, 1 resolved, 1 dismissed.
    let now = Utc::now();
    gaps.upsert_gap(SopSegment::Ebis, &"1".repeat(64), "gap 1", None, now)
        .await
        .unwrap();
    gaps.upsert_gap(SopSegment::Retail, &"2".repeat(64), "gap 2", None, now)
        .await
        .unwrap();
    let resolved = gaps
        .upsert_gap(SopSegment::Wibs, &"3".repeat(64), "gap 3", None, now)
        .await
        .unwrap();
    gaps.set_status(resolved.gap_id, GapStatus::Resolved, now)
        .await
        .unwrap();
    let dismissed = gaps
        .upsert_gap(SopSegment::General, &"4".repeat(64), "gap 4", None, now)
        .await
        .unwrap();
    gaps.set_status(dismissed.gap_id, GapStatus::Dismissed, now)
        .await
        .unwrap();

    let state = ApiState::new(auth, root.path().to_path_buf())
        .with_dependencies(documents, assets, gaps)
        .with_retrieval(
            Arc::new(StaticRetriever::default()),
            Arc::new(Captions::default()),
        );
    let app = triage_engine::api::router(state);
    let (admin_token, _) = jwt
        .issue_access_token(&admin, Uuid::new_v4(), Utc::now())
        .unwrap();
    let (user_token, _) = jwt
        .issue_access_token(&engineer, Uuid::new_v4(), Utc::now())
        .unwrap();

    // 1. RBAC: user_kantor forbidden on pending-counts and assets priority.
    let (st, _, _) = send(
        &app,
        "GET",
        "/api/v1/admin/pending-counts",
        &user_token,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    let (st, _, _) = send(
        &app,
        "GET",
        "/api/v1/admin/assets?sort=priority",
        &user_token,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);

    // 2. Pending counts accuracy (domain_pack, archived, inactive, approved, rejected excluded).
    let (st, _, bytes) = send(
        &app,
        "GET",
        "/api/v1/admin/pending-counts",
        &admin_token,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{:?}", json_body(&bytes));
    let counts = json_body(&bytes);
    assert_eq!(counts["pending_assets_count"], 7);
    assert_eq!(counts["open_gaps_count"], 2);

    // 3. Invalid sort value rejected.
    let (st, _, _) = send(
        &app,
        "GET",
        "/api/v1/admin/assets?sort=bogus",
        &admin_token,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);

    // 4. Default ordering remains asset_id DESC (includes domain_pack when active/non-archived).
    let (st, _, bytes) = send(
        &app,
        "GET",
        "/api/v1/admin/assets?review_status=pending_review&limit=20",
        &admin_token,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let default_ids: Vec<String> = json_body(&bytes)["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["asset_id"].as_str().unwrap().to_string())
        .collect();
    let mut sorted_desc = default_ids.clone();
    sorted_desc.sort_by(|a, b| b.cmp(a));
    assert_eq!(default_ids, sorted_desc);
    assert!(default_ids.iter().any(|id| id.starts_with("doc-pack:")));

    // 5. Priority multi-page pagination (limit=2): excludes domain_pack, ties broken by doc_id ASC, asset_id DESC.
    let expected_order = vec![
        "doc-high:a3",
        "doc-high:a2",
        "doc-high:a1",
        "doc-tie-a:a2",
        "doc-tie-a:a1",
        "doc-tie-b:a2",
        "doc-tie-b:a1",
    ];
    let mut collected = Vec::new();
    let mut cursor: Option<String> = None;
    let mut first_summary: Option<Value> = None;
    let mut first_cursor: Option<String> = None;
    loop {
        let mut uri =
            "/api/v1/admin/assets?review_status=pending_review&sort=priority&include_doc_summary=true&limit=2"
                .to_string();
        if let Some(c) = &cursor {
            uri.push_str(&format!("&cursor={c}"));
        }
        let (st, _, bytes) = send(&app, "GET", &uri, &admin_token, None).await;
        assert_eq!(st, StatusCode::OK, "{:?}", json_body(&bytes));
        let page = json_body(&bytes);
        assert_eq!(page["total_matching"], 7);
        if first_summary.is_none() {
            first_summary = page.get("doc_priority_summary").cloned();
        }
        for row in page["items"].as_array().unwrap() {
            collected.push(row["asset_id"].as_str().unwrap().to_string());
        }
        cursor = page["next_cursor"].as_str().map(str::to_string);
        if first_cursor.is_none() {
            first_cursor = cursor.clone();
        }
        if cursor.is_none() {
            break;
        }
    }
    assert_eq!(collected, expected_order);

    let summary = first_summary
        .expect("doc_priority_summary present")
        .as_array()
        .unwrap()
        .clone();
    assert_eq!(summary.len(), 3);
    assert_eq!(summary[0]["doc_id"], "doc-high");
    assert_eq!(summary[0]["pending_count"], 3);
    assert_eq!(summary[1]["doc_id"], "doc-tie-a");
    assert_eq!(summary[1]["pending_count"], 2);
    assert_eq!(summary[2]["doc_id"], "doc-tie-b");
    assert_eq!(summary[2]["pending_count"], 2);

    // 6. Mismatched cursor mode is rejected with 400.
    let priority_cursor = first_cursor.expect("priority cursor");
    let (st, _, _) = send(
        &app,
        "GET",
        &format!("/api/v1/admin/assets?sort=default&cursor={priority_cursor}"),
        &admin_token,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);

    let (st, _, bytes) = send(
        &app,
        "GET",
        "/api/v1/admin/assets?review_status=pending_review&limit=2",
        &admin_token,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let default_cursor = json_body(&bytes)["next_cursor"]
        .as_str()
        .unwrap()
        .to_string();
    let (st, _, _) = send(
        &app,
        "GET",
        &format!("/api/v1/admin/assets?review_status=pending_review&sort=priority&cursor={default_cursor}"),
        &admin_token,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);

    // 7. Optional segment filter applies consistently to items, total_matching, and doc_priority_summary.
    let (st, _, _) = send(
        &app,
        "GET",
        "/api/v1/admin/assets?segment=BOGUS",
        &admin_token,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);

    // EBIS priority + doc summary: only doc-high (3 pending); excludes Retail/Wibs/General/archived/rejected/inactive.
    let mut ebis_ids = Vec::new();
    let mut ebis_cursor: Option<String> = None;
    let mut ebis_summary: Option<Vec<Value>> = None;
    loop {
        let mut uri = "/api/v1/admin/assets?segment=EBIS&review_status=pending_review&sort=priority&include_doc_summary=true&limit=2".to_string();
        if let Some(c) = &ebis_cursor {
            uri.push_str(&format!("&cursor={c}"));
        }
        let (st, _, bytes) = send(&app, "GET", &uri, &admin_token, None).await;
        assert_eq!(st, StatusCode::OK, "{:?}", json_body(&bytes));
        let page = json_body(&bytes);
        assert_eq!(page["total_matching"], 3);
        if ebis_summary.is_none() {
            ebis_summary = Some(page["doc_priority_summary"].as_array().unwrap().clone());
        }
        for row in page["items"].as_array().unwrap() {
            ebis_ids.push(row["asset_id"].as_str().unwrap().to_string());
        }
        ebis_cursor = page["next_cursor"].as_str().map(str::to_string);
        if ebis_cursor.is_none() {
            break;
        }
    }
    assert_eq!(ebis_ids, vec!["doc-high:a3", "doc-high:a2", "doc-high:a1"]);
    let ebis_summary = ebis_summary.unwrap();
    assert_eq!(ebis_summary.len(), 1);
    assert_eq!(ebis_summary[0]["doc_id"], "doc-high");
    assert_eq!(ebis_summary[0]["segment"], "EBIS");
    assert_eq!(ebis_summary[0]["pending_count"], 3);

    // Mixed review statuses under segment=EBIS (default sort): 3 pending + 1 rejected = 4 active non-archived.
    let (st, _, bytes) = send(
        &app,
        "GET",
        "/api/v1/admin/assets?segment=EBIS&include_doc_summary=true&limit=2",
        &admin_token,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let page = json_body(&bytes);
    assert_eq!(page["total_matching"], 4);
    assert_eq!(page["doc_priority_summary"].as_array().unwrap().len(), 1);
    assert_eq!(page["doc_priority_summary"][0]["pending_count"], 3);

    // GENERAL default includes domain_pack (5), while priority excludes domain_pack (0).
    let mut gen_default_ids = Vec::new();
    let mut gen_cursor: Option<String> = None;
    loop {
        let mut uri = "/api/v1/admin/assets?segment=GENERAL&review_status=pending_review&sort=default&limit=2".to_string();
        if let Some(c) = &gen_cursor {
            uri.push_str(&format!("&cursor={c}"));
        }
        let (st, _, bytes) = send(&app, "GET", &uri, &admin_token, None).await;
        assert_eq!(st, StatusCode::OK, "{:?}", json_body(&bytes));
        let page = json_body(&bytes);
        assert_eq!(page["total_matching"], 5);
        for row in page["items"].as_array().unwrap() {
            gen_default_ids.push(row["asset_id"].as_str().unwrap().to_string());
        }
        gen_cursor = page["next_cursor"].as_str().map(str::to_string);
        if gen_cursor.is_none() {
            break;
        }
    }
    assert_eq!(gen_default_ids.len(), 5);
    assert!(gen_default_ids.iter().all(|id| id.starts_with("doc-pack:")));
    let mut gen_sorted = gen_default_ids.clone();
    gen_sorted.sort_by(|a, b| b.cmp(a));
    assert_eq!(gen_default_ids, gen_sorted);

    let (st, _, bytes) = send(
        &app,
        "GET",
        "/api/v1/admin/assets?segment=GENERAL&review_status=pending_review&sort=priority&include_doc_summary=true&limit=2",
        &admin_token,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let page = json_body(&bytes);
    assert_eq!(page["total_matching"], 0);
    assert_eq!(page["items"].as_array().unwrap().len(), 0);
    assert_eq!(page["doc_priority_summary"].as_array().unwrap().len(), 0);

    // Combined segment + doc_id filter (match vs mismatch).
    let (st, _, bytes) = send(
        &app,
        "GET",
        "/api/v1/admin/assets?segment=RETAIL&doc_id=doc-tie-a&review_status=pending_review&sort=priority&include_doc_summary=true",
        &admin_token,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let page = json_body(&bytes);
    assert_eq!(page["total_matching"], 2);
    assert_eq!(page["doc_priority_summary"].as_array().unwrap().len(), 1);
    assert_eq!(page["doc_priority_summary"][0]["doc_id"], "doc-tie-a");

    let (st, _, bytes) = send(
        &app,
        "GET",
        "/api/v1/admin/assets?segment=RETAIL&doc_id=doc-high&review_status=pending_review&sort=priority&include_doc_summary=true",
        &admin_token,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let page = json_body(&bytes);
    assert_eq!(page["total_matching"], 0);
    assert_eq!(page["items"].as_array().unwrap().len(), 0);
    assert_eq!(page["doc_priority_summary"].as_array().unwrap().len(), 0);
}
