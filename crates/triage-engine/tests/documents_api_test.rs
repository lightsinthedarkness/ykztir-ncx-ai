use std::num::NonZeroU32;
use std::sync::{Arc, Mutex};

use axum::body::Body;
use axum::http::{Request, StatusCode};
use chrono::{TimeZone, Utc};
use serde_json::{json, Value};
use tower::ServiceExt;
use uuid::Uuid;

use sop_core::{
    AssetReviewStatus, CaptionStatus, ExtractedAsset, IngestResult, SopChunk, SopMetadata,
    SopSegment, SourceType,
};
use sop_memory_rag::{
    PartialUpsertReport, SopMemoryError, SopMemoryErrorCode, SopVectorStore, UpsertOptions,
    UpsertReport,
};

use triage_engine::api::ApiState;
use triage_engine::auth::jwt::{JwtConfig, JwtSigner};
use triage_engine::auth::middleware::AppState;
use triage_engine::auth::password::Argon2Config;
use triage_engine::auth::ratelimit::RateLimiter;
use triage_engine::db::repositories::assets::InMemoryAssetRepository;
use triage_engine::db::repositories::documents::{
    DocumentFilter, DocumentPromotion, InMemoryDocumentRepository,
};
use triage_engine::db::repositories::gaps::InMemoryGapRepository;
use triage_engine::db::InMemoryUserRepository;
use triage_engine::error::TriageErrorCode;
use triage_engine::retrieval::StaticRetriever;
use triage_engine::{
    AuditEventKind, DocumentRepository, InMemoryAuditSink, RateLimitConfig, Role, UserRecord,
};

const SECRET: &str = "unit-test-jwt-secret-0123456789abcdef";
const PASSWORD: &str = "Sop-Tr1age-Password";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum VectorBehaviour {
    Ok,
    AlwaysPartial,
}

#[derive(Debug)]
struct RecordingVectorStore {
    behaviour: VectorBehaviour,
    upserts: Mutex<usize>,
    archives: Mutex<usize>,
    active: Mutex<Option<u32>>,
}

impl RecordingVectorStore {
    fn new(behaviour: VectorBehaviour) -> Arc<Self> {
        Arc::new(Self {
            behaviour,
            upserts: Mutex::new(0),
            archives: Mutex::new(0),
            active: Mutex::new(None),
        })
    }

    fn upserts(&self) -> usize {
        *self.upserts.lock().expect("upsert counter")
    }

    fn archives(&self) -> usize {
        *self.archives.lock().expect("archive counter")
    }

    fn set_active(&self, version: u32) {
        *self.active.lock().expect("active version") = Some(version);
    }

    fn partial() -> SopMemoryError {
        let mut error = SopMemoryError::new(SopMemoryErrorCode::PartialUpsert, "partial upsert");
        error.partial_report = Some(PartialUpsertReport {
            failed_step: "deactivate".to_string(),
            points_upserted: 1,
            points_deactivated: 0,
            points_pruned: 0,
        });
        error
    }
}

#[async_trait::async_trait]
impl SopVectorStore for RecordingVectorStore {
    async fn ensure_collection(&self) -> Result<(), SopMemoryError> {
        Ok(())
    }

    async fn health_check(&self) -> Result<(), SopMemoryError> {
        Ok(())
    }

    async fn upsert_ingest_result(
        &self,
        _result: &IngestResult,
        _opts: UpsertOptions,
    ) -> Result<UpsertReport, SopMemoryError> {
        *self.upserts.lock().expect("upsert counter") += 1;
        match self.behaviour {
            VectorBehaviour::Ok => Ok(UpsertReport {
                points_upserted: 3,
                points_deactivated: 2,
                points_pruned: 1,
            }),
            VectorBehaviour::AlwaysPartial => Err(Self::partial()),
        }
    }

    async fn archive_document(
        &self,
        _doc_id: &str,
        _archived_at: chrono::DateTime<Utc>,
    ) -> Result<u64, SopMemoryError> {
        *self.archives.lock().expect("archive counter") += 1;
        Ok(4)
    }

    async fn active_version(&self, _doc_id: &str) -> Result<Option<NonZeroU32>, SopMemoryError> {
        Ok(self
            .active
            .lock()
            .expect("active version")
            .and_then(NonZeroU32::new))
    }
}

struct Harness {
    app: axum::Router,
    audit: Arc<InMemoryAuditSink>,
    documents: Arc<InMemoryDocumentRepository>,
    assets: Arc<InMemoryAssetRepository>,
    vectors: Arc<RecordingVectorStore>,
    admin_token: String,
    engineer_token: String,
    assets_root: tempfile::TempDir,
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

fn harness(behaviour: VectorBehaviour, retriever: Arc<StaticRetriever>) -> Harness {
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
            requests_per_minute: 100,
            login_per_minute: 20,
            max_open_sessions: 3,
            ..RateLimitConfig::default()
        },
        audit.clone(),
    );
    let documents = Arc::new(InMemoryDocumentRepository::new());
    let assets = Arc::new(InMemoryAssetRepository::with_documents(documents.clone()));
    let gaps = Arc::new(InMemoryGapRepository::new());
    let vectors = RecordingVectorStore::new(behaviour);
    let assets_root = tempfile::tempdir().expect("temp dir");
    let state = ApiState::new(auth, assets_root.path().to_path_buf())
        .with_dependencies(documents.clone(), assets.clone(), gaps)
        .with_retrieval(retriever, vectors.clone());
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
        vectors,
        admin_token,
        engineer_token,
        assets_root,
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

fn write_asset_file(harness: &Harness, doc_id: &str, version: u32, bytes: &[u8]) -> String {
    let relative = format!("{doc_id}/v{version}/step1.png");
    let path = harness.assets_root.path().join(&relative);
    std::fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
    std::fs::write(&path, bytes).expect("write asset");
    format!("local://{relative}")
}

async fn send(
    app: &axum::Router,
    method: &str,
    uri: &str,
    token: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let mut builder = Request::builder()
        .method(method)
        .uri(uri)
        .header("authorization", format!("Bearer {token}"));
    let request = match body {
        Some(value) => {
            builder = builder.header("content-type", "application/json");
            builder
                .body(Body::from(serde_json::to_vec(&value).expect("body json")))
                .expect("request")
        }
        None => builder.body(Body::empty()).expect("request"),
    };
    let response = app.clone().oneshot(request).await.expect("router answers");
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 256 * 1024)
        .await
        .expect("body");
    let text = String::from_utf8(bytes.to_vec()).expect("utf8");
    let value = if text.trim().is_empty() {
        Value::Null
    } else {
        serde_json::from_str(&text).unwrap_or(Value::String(text))
    };
    (status, value)
}

fn ingest_body(
    doc_id: &str,
    version: u32,
    storage_uri: Option<String>,
    allow_rollback: bool,
) -> Value {
    let mut assets = Vec::new();
    if let Some(uri) = storage_uri {
        assets.push(serde_json::to_value(asset(doc_id, version, uri)).expect("asset json"));
    }
    let ingest = IngestResult {
        metadata: metadata(doc_id, version),
        chunks: vec![chunk(doc_id, version)],
        assets: serde_json::from_value(Value::Array(assets)).expect("assets"),
    };
    json!({ "ingest": ingest, "allow_version_rollback": allow_rollback })
}

fn promotion(doc_id: &str, version: i32) -> DocumentPromotion {
    DocumentPromotion {
        doc_id: doc_id.to_string(),
        source_filename: "SOP Config HTTPS Ebis.docx".to_string(),
        segment: SopSegment::Ebis,
        source_type: SourceType::Sop,
        role_acl: vec!["user_kantor".to_string()],
        new_version: version,
        allow_rollback: false,
        valid_from: Utc::now(),
        chunk_count: 1,
        updated_at: Utc::now(),
    }
}

#[tokio::test]
async fn ingest_registers_registry_assets_and_audit() {
    let harness = harness(VectorBehaviour::Ok, Arc::new(StaticRetriever::default()));
    let doc_id = "ebis-live-doc-1";
    let uri = write_asset_file(&harness, doc_id, 2, b"png-bytes");
    let (status, body) = send(
        &harness.app,
        "POST",
        "/api/v1/admin/ingest-results",
        &harness.admin_token,
        Some(ingest_body(doc_id, 2, Some(uri), false)),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert_eq!(body["doc_id"], doc_id);
    assert_eq!(body["active_version"], 2);
    assert_eq!(body["points_upserted"], 3);
    assert_eq!(body["assets_registered"], 1);
    assert_eq!(harness.vectors.upserts(), 1, "no retry on success");

    let stored = harness
        .documents
        .get(doc_id)
        .await
        .expect("get")
        .expect("registered");
    assert_eq!(stored.active_version, 2);
    assert_eq!(stored.chunk_count, 1);

    let assets = harness.assets.all().await;
    assert_eq!(assets.len(), 1);
    assert_eq!(assets[0].review_status, AssetReviewStatus::PendingReview);
    assert_eq!(
        assets[0].content_sha256,
        sop_core::sha256_bytes(b"png-bytes"),
        "content hash comes from the local file bytes"
    );
    assert!(
        harness
            .audit
            .contains_kind(AuditEventKind::DocumentRegistered)
            .await
    );
}

#[tokio::test]
async fn stale_version_is_rejected_before_the_vector_upsert() {
    let harness = harness(VectorBehaviour::Ok, Arc::new(StaticRetriever::default()));
    let doc_id = "ebis-doc-stale";
    harness
        .documents
        .promote_version(&promotion(doc_id, 3))
        .await
        .expect("seed v3");
    let (status, body) = send(
        &harness.app,
        "POST",
        "/api/v1/admin/ingest-results",
        &harness.admin_token,
        Some(ingest_body(doc_id, 2, None, false)),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["error"]["code"], "STALE_VERSION_REJECTED");
    assert_eq!(harness.vectors.upserts(), 0, "registry guard runs first");
    assert_eq!(
        harness
            .documents
            .get(doc_id)
            .await
            .expect("get")
            .expect("present")
            .active_version,
        3
    );
}

#[tokio::test]
async fn missing_or_traversing_asset_paths_fail_before_the_vector_upsert() {
    let harness = harness(VectorBehaviour::Ok, Arc::new(StaticRetriever::default()));
    let doc_id = "ebis-doc-missing";
    let (status, body) = send(
        &harness.app,
        "POST",
        "/api/v1/admin/ingest-results",
        &harness.admin_token,
        Some(ingest_body(
            doc_id,
            2,
            Some(format!("local://{doc_id}/v2/step1.png")),
            false,
        )),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    assert_eq!(body["error"]["code"], "ASSET_NOT_FOUND");

    let (status, body) = send(
        &harness.app,
        "POST",
        "/api/v1/admin/ingest-results",
        &harness.admin_token,
        Some(ingest_body(
            doc_id,
            2,
            Some("local://../escape/step1.png".to_string()),
            false,
        )),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(body["error"]["code"], "INVALID_ARGUMENT");
    assert_eq!(
        harness.vectors.upserts(),
        0,
        "no vector mutation on bad assets"
    );
}

#[tokio::test]
async fn partial_upsert_is_retried_twice_then_reports_dependency_unavailable() {
    let harness = harness(
        VectorBehaviour::AlwaysPartial,
        Arc::new(StaticRetriever::default()),
    );
    let doc_id = "ebis-doc-partial";
    let (status, body) = send(
        &harness.app,
        "POST",
        "/api/v1/admin/ingest-results",
        &harness.admin_token,
        Some(ingest_body(doc_id, 2, None, false)),
    )
    .await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{body}");
    assert_eq!(body["error"]["code"], "DEPENDENCY_UNAVAILABLE");
    assert_eq!(harness.vectors.upserts(), 3, "one attempt plus two retries");
    assert!(
        harness.documents.get(doc_id).await.expect("get").is_none(),
        "the registry must not be promoted when the vectors fail"
    );
}

#[tokio::test]
async fn documents_listing_filters_and_paginates() {
    let harness = harness(VectorBehaviour::Ok, Arc::new(StaticRetriever::default()));
    for index in 0..3 {
        harness
            .documents
            .promote_version(&promotion(&format!("doc-{index}"), 1))
            .await
            .expect("seed");
    }

    let (status, body) = send(
        &harness.app,
        "GET",
        "/api/v1/admin/documents?limit=2",
        &harness.admin_token,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["items"].as_array().expect("items").len(), 2);
    let cursor = body["next_cursor"].as_str().expect("cursor").to_string();

    let (status, second) = send(
        &harness.app,
        "GET",
        &format!("/api/v1/admin/documents?limit=2&cursor={cursor}"),
        &harness.admin_token,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{second}");
    assert_eq!(second["items"].as_array().expect("items").len(), 1);

    let (status, filtered) = send(
        &harness.app,
        "GET",
        "/api/v1/admin/documents?segment=RETAIL",
        &harness.admin_token,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(filtered["items"].as_array().expect("items").len(), 0);
}

#[tokio::test]
async fn similar_documents_is_admin_only_and_delegates() {
    let similar = vec![sop_memory_rag::SimilarDocCandidate {
        doc_id: "ebis-doc-similar".to_string(),
        source_filename: "SOP lama.docx".to_string(),
        segment: SopSegment::Ebis,
        doc_version: NonZeroU32::new(1).expect("non-zero"),
        valid_from: Utc::now(),
        score: 0.91,
    }];
    let harness = harness(
        VectorBehaviour::Ok,
        Arc::new(StaticRetriever::with_similar(similar)),
    );

    let (status, body) = send(
        &harness.app,
        "GET",
        "/api/v1/admin/documents/similar?title=HTTPS%20Ebis",
        &harness.engineer_token,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");

    let (status, body) = send(
        &harness.app,
        "GET",
        "/api/v1/admin/documents/similar?title=HTTPS%20Ebis&limit=3",
        &harness.admin_token,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let items = body["items"].as_array().expect("items");
    assert_eq!(items.len(), 1);
    assert_eq!(items[0]["doc_id"], "ebis-doc-similar");
    assert_eq!(items[0]["doc_version"], 1);
}

#[tokio::test]
async fn consistency_reports_registry_vector_drift() {
    let harness = harness(VectorBehaviour::Ok, Arc::new(StaticRetriever::default()));
    harness
        .documents
        .promote_version(&promotion("doc-drift", 2))
        .await
        .expect("seed");
    harness.vectors.set_active(1);

    let (status, body) = send(
        &harness.app,
        "GET",
        "/api/v1/admin/documents/doc-drift/consistency",
        &harness.admin_token,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["consistent"], false);
    assert_eq!(body["registry_version"], 2);
    assert_eq!(body["vector_version"], 1);

    let (status, body) = send(
        &harness.app,
        "GET",
        "/api/v1/admin/documents/missing-doc/consistency",
        &harness.admin_token,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
}

#[tokio::test]
async fn archive_marks_the_registry_archives_vectors_and_audits() {
    let harness = harness(VectorBehaviour::Ok, Arc::new(StaticRetriever::default()));
    harness
        .documents
        .promote_version(&promotion("doc-archive", 1))
        .await
        .expect("seed");

    let (status, body) = send(
        &harness.app,
        "POST",
        "/api/v1/admin/documents/doc-archive/archive",
        &harness.admin_token,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["archived"], true);
    assert_eq!(body["points_deactivated"], 4);
    assert_eq!(harness.vectors.archives(), 1);
    assert!(
        harness
            .audit
            .contains_kind(AuditEventKind::DocumentArchived)
            .await
    );
    let stored = harness
        .documents
        .get("doc-archive")
        .await
        .expect("get")
        .expect("present");
    assert!(stored.is_archived);

    let hidden = harness
        .documents
        .list(&DocumentFilter::default(), 10, None)
        .await
        .expect("list");
    assert!(hidden.items.is_empty());

    let (status, body) = send(
        &harness.app,
        "POST",
        "/api/v1/admin/documents/doc-archive/archive",
        &harness.admin_token,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
}

#[tokio::test]
async fn ingest_requires_admin_role() {
    let harness = harness(VectorBehaviour::Ok, Arc::new(StaticRetriever::default()));
    let (status, body) = send(
        &harness.app,
        "POST",
        "/api/v1/admin/ingest-results",
        &harness.engineer_token,
        Some(ingest_body("doc-engineer", 1, None, false)),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert_eq!(harness.vectors.upserts(), 0);
}

#[test]
fn stale_error_code_is_mapped() {
    assert_eq!(
        TriageErrorCode::StaleVersionRejected.http_status().as_u16(),
        409
    );
}

#[tokio::test]
async fn local_asset_reader_rejects_symlink_escape_and_oversized_files() {
    let harness = harness(VectorBehaviour::Ok, Arc::new(StaticRetriever::default()));
    let doc_id = "ebis-doc-symlink";
    let outside = harness
        .assets_root
        .path()
        .parent()
        .expect("parent")
        .join(format!("outside-{doc_id}.png"));
    std::fs::write(&outside, b"outside-bytes").expect("write outside");
    let link_parent = harness.assets_root.path().join(doc_id).join("v2");
    std::fs::create_dir_all(&link_parent).expect("mkdir");
    let link = link_parent.join("step1.png");
    #[cfg(unix)]
    std::os::unix::fs::symlink(&outside, &link).expect("symlink");

    // A symlink that resolves outside assets_root must never be served or hashed.
    #[cfg(unix)]
    {
        let (status, body) = send(
            &harness.app,
            "POST",
            "/api/v1/admin/ingest-results",
            &harness.admin_token,
            Some(ingest_body(
                doc_id,
                2,
                Some(format!("local://{doc_id}/v2/step1.png")),
                false,
            )),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
        assert_eq!(body["error"]["code"], "INVALID_ARGUMENT");
        assert_eq!(harness.vectors.upserts(), 0);
    }

    // An oversized regular file is rejected with 413 before hashing.
    let big_doc = "ebis-doc-big";
    let big_relative = format!("{big_doc}/v2/step1.png");
    let big_path = harness.assets_root.path().join(&big_relative);
    std::fs::create_dir_all(big_path.parent().expect("parent")).expect("mkdir");
    std::fs::write(
        &big_path,
        vec![0u8; (triage_engine::MAX_ASSET_BYTES + 1) as usize],
    )
    .expect("write big");
    let (status, body) = send(
        &harness.app,
        "POST",
        "/api/v1/admin/ingest-results",
        &harness.admin_token,
        Some(ingest_body(
            big_doc,
            2,
            Some(format!("local://{big_relative}")),
            false,
        )),
    )
    .await;
    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE, "{body}");
    assert_eq!(harness.vectors.upserts(), 0);
}

#[tokio::test]
async fn local_asset_reader_rejects_unsupported_storage_and_mime() {
    let harness = harness(VectorBehaviour::Ok, Arc::new(StaticRetriever::default()));
    let (status, body) = send(
        &harness.app,
        "POST",
        "/api/v1/admin/ingest-results",
        &harness.admin_token,
        Some(ingest_body(
            "doc-s3",
            2,
            Some("s3://bucket/step1.png".to_string()),
            false,
        )),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    assert_eq!(body["error"]["code"], "ASSET_STORAGE_UNSUPPORTED");

    // image/svg+xml is outside the serving whitelist.
    let doc_id = "doc-svg";
    let uri = write_asset_file(&harness, doc_id, 2, b"<svg/>");
    let mut body_value = ingest_body(doc_id, 2, None, false);
    let mut svg_asset = serde_json::to_value(asset(doc_id, 2, uri)).expect("asset");
    svg_asset["mime_type"] = Value::String("image/svg+xml".to_string());
    body_value["ingest"]["assets"] = Value::Array(vec![svg_asset]);
    let (status, body) = send(
        &harness.app,
        "POST",
        "/api/v1/admin/ingest-results",
        &harness.admin_token,
        Some(body_value),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(body["error"]["code"], "INVALID_ARGUMENT");

    // A Windows device name is refused lexically.
    let (status, body) = send(
        &harness.app,
        "POST",
        "/api/v1/admin/ingest-results",
        &harness.admin_token,
        Some(ingest_body(
            "doc-reserved",
            2,
            Some("local://doc-reserved/v2/CON.png".to_string()),
            false,
        )),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(harness.vectors.upserts(), 0);
}

#[tokio::test]
async fn allow_version_rollback_permits_a_lower_version() {
    let harness = harness(VectorBehaviour::Ok, Arc::new(StaticRetriever::default()));
    let doc_id = "ebis-doc-rollback";
    harness
        .documents
        .promote_version(&promotion(doc_id, 3))
        .await
        .expect("seed v3");

    let (status, body) = send(
        &harness.app,
        "POST",
        "/api/v1/admin/ingest-results",
        &harness.admin_token,
        Some(ingest_body(doc_id, 2, None, true)),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert_eq!(body["active_version"], 2);
}

#[tokio::test]
async fn user_kantor_cannot_reach_admin_document_routes() {
    let harness = harness(VectorBehaviour::Ok, Arc::new(StaticRetriever::default()));
    for (method, uri) in [
        ("GET", "/api/v1/admin/documents"),
        ("GET", "/api/v1/admin/documents/any-doc/consistency"),
        ("POST", "/api/v1/admin/documents/any-doc/archive"),
    ] {
        let (status, body) = send(&harness.app, method, uri, &harness.engineer_token, None).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{method} {uri}: {body}");
    }
}

#[tokio::test]
async fn consistency_requires_vectors_to_be_gone_for_archived_documents() {
    let harness = harness(VectorBehaviour::Ok, Arc::new(StaticRetriever::default()));
    harness
        .documents
        .promote_version(&promotion("doc-archived-consistency", 2))
        .await
        .expect("seed");
    harness
        .documents
        .archive("doc-archived-consistency", Utc::now())
        .await
        .expect("archive");

    // Vectors still report an active version: that is drift for an archived document.
    harness.vectors.set_active(2);
    let (status, body) = send(
        &harness.app,
        "GET",
        "/api/v1/admin/documents/doc-archived-consistency/consistency",
        &harness.admin_token,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["consistent"], false);
    assert_eq!(body["vector_version"], 2);
}
