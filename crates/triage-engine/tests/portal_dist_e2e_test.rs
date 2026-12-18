//! End-to-end gate for the production portal bundle plus the same-origin API flow.
//!
//! Env-gated by `TRIAGE_PORTAL_DIST_DIR` (the real `web/dist`). Without it the test
//! returns immediately, so a plain `cargo test --workspace` stays hermetic while the
//! release gate exercises the actual bundle. No `#[ignore]`, no network, no database.

use std::path::PathBuf;
use std::sync::Arc;

use axum::body::Body;
use axum::http::{HeaderMap, Request, StatusCode};
use serde_json::{json, Value};
use tower::ServiceExt;
use uuid::Uuid;

use triage_engine::api::static_portal::PORTAL_CSP;
use triage_engine::api::ApiState;
use triage_engine::auth::jwt::{JwtConfig, JwtSigner};
use triage_engine::auth::middleware::AppState;
use triage_engine::auth::password::Argon2Config;
use triage_engine::auth::ratelimit::RateLimiter;
use triage_engine::auth::{AuthService, AuthServiceConfig};
use triage_engine::db::repositories::assets::InMemoryAssetRepository;
use triage_engine::db::repositories::documents::InMemoryDocumentRepository;
use triage_engine::db::repositories::gaps::InMemoryGapRepository;
use triage_engine::db::repositories::sessions::InMemorySessionRepository;
use triage_engine::db::{InMemoryRefreshTokenRepository, InMemoryUserRepository};
use triage_engine::{
    AuditAppend, AuditChain, InMemoryAuditSink, InMemoryAuditStore, LockoutConfig, RateLimitConfig,
    Role, UserRecord,
};

const SECRET: &str = "portal-e2e-jwt-secret-0123456789abcdef";
const PASSWORD: &str = "Sop-Tr1age-Password";
const ENGINEER: &str = "engineer.ebis";
const ADMIN: &str = "admin.sop";

struct Harness {
    app: axum::Router,
    dist: PathBuf,
}

fn portal_dist() -> Option<PathBuf> {
    let raw = std::env::var("TRIAGE_PORTAL_DIST_DIR").ok()?;
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let path = PathBuf::from(trimmed);
    assert!(
        path.join("index.html").is_file(),
        "TRIAGE_PORTAL_DIST_DIR={trimmed} does not contain index.html"
    );
    Some(path)
}

fn hash_password(password: &str) -> String {
    Argon2Config::fast()
        .hash_password(password)
        .expect("test password hash")
}

async fn harness(dist: PathBuf) -> Harness {
    let password = Argon2Config::fast();
    let admin = UserRecord::new(
        Uuid::new_v4(),
        ADMIN,
        hash_password(PASSWORD),
        Role::AdminSop,
    );
    let engineer = UserRecord::new(
        Uuid::new_v4(),
        ENGINEER,
        hash_password(PASSWORD),
        Role::UserKantor,
    );
    let users = Arc::new(InMemoryUserRepository::new(vec![admin, engineer]));
    let jwt = Arc::new(
        JwtSigner::new(JwtConfig {
            secret: SECRET.to_string(),
            issuer: "ykztir-ncx-ai".to_string(),
            audience: "triage-api".to_string(),
            access_token_ttl_secs: 900,
        })
        .expect("test JWT signer"),
    );
    let limiter = Arc::new(RateLimiter::new());
    let audit_sink = Arc::new(InMemoryAuditSink::new());
    let app_state = AppState::new(
        jwt.clone(),
        users.clone(),
        limiter.clone(),
        RateLimitConfig {
            requests_per_minute: 500,
            login_per_minute: 50,
            max_open_sessions: 3,
            ..RateLimitConfig::default()
        },
        audit_sink.clone(),
    );
    let auth_service = Arc::new(
        AuthService::new(
            users,
            Arc::new(InMemoryRefreshTokenRepository::new()),
            jwt,
            audit_sink,
            limiter,
            AuthServiceConfig {
                password,
                lockout: LockoutConfig::default(),
                login_per_minute: 50,
                refresh_token_ttl_secs: 3_600,
            },
        )
        .expect("test auth service"),
    );
    let audit_store = Arc::new(InMemoryAuditStore::new());
    let chain = AuditChain::new(audit_store.clone());
    chain
        .append(AuditAppend::new("LOGIN_SUCCESS", "e2e-seed-1"))
        .await
        .expect("seed audit record");
    chain
        .append(AuditAppend::new("SESSION_CREATED", "e2e-seed-2"))
        .await
        .expect("seed audit record");

    let documents = Arc::new(InMemoryDocumentRepository::new());
    let state = ApiState::new(app_state, std::env::temp_dir())
        .with_dependencies(
            documents.clone(),
            Arc::new(InMemoryAssetRepository::with_documents(documents)),
            Arc::new(InMemoryGapRepository::new()),
        )
        .with_sessions(Arc::new(InMemorySessionRepository::new()))
        .with_auth_service(auth_service)
        .with_audit_store(audit_store)
        .with_portal_static_dir(Some(dist.clone()));
    Harness {
        app: triage_engine::api::router(state),
        dist,
    }
}

async fn send(
    app: &axum::Router,
    method: &str,
    uri: &str,
    token: Option<&str>,
    body: Option<Value>,
) -> (StatusCode, HeaderMap, String) {
    let mut builder = Request::builder().method(method).uri(uri);
    if let Some(value) = token {
        builder = builder.header("authorization", format!("Bearer {value}"));
    }
    let request = match body {
        Some(value) => builder
            .header("content-type", "application/json")
            .body(Body::from(serde_json::to_vec(&value).expect("json body")))
            .expect("request"),
        None => builder.body(Body::empty()).expect("request"),
    };
    let response = app.clone().oneshot(request).await.expect("router answers");
    let status = response.status();
    let headers = response.headers().clone();
    let bytes = axum::body::to_bytes(response.into_body(), 4 * 1024 * 1024)
        .await
        .expect("body bytes");
    (
        status,
        headers,
        String::from_utf8_lossy(&bytes).into_owned(),
    )
}

fn header_value<'a>(headers: &'a HeaderMap, name: &str) -> &'a str {
    headers
        .get(name)
        .and_then(|value| value.to_str().ok())
        .unwrap_or("")
}

fn asset_paths(html: &str) -> Vec<String> {
    let mut paths = Vec::new();
    for (index, _) in html.match_indices("/app/assets/") {
        let rest = &html[index..];
        let end = rest
            .find(|character: char| {
                character == '"' || character == '\'' || character == '>' || character == ' '
            })
            .unwrap_or(rest.len());
        let candidate = &rest[..end];
        if candidate.ends_with(".js") || candidate.ends_with(".css") {
            paths.push(candidate.to_string());
        }
    }
    paths
}

async fn login(app: &axum::Router, username: &str) -> String {
    let (status, _headers, body) = send(
        app,
        "POST",
        "/api/v1/auth/login",
        None,
        Some(json!({ "username": username, "password": PASSWORD })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "login for {username}: {body}");
    let value: Value = serde_json::from_str(&body).expect("login json");
    value["access_token"]
        .as_str()
        .expect("access_token")
        .to_string()
}

#[tokio::test]
async fn portal_dist_serves_real_bundle_and_same_origin_api() {
    let Some(dist) = portal_dist() else {
        return;
    };
    let Harness { app, dist } = harness(dist).await;

    // 1. HTML entry points: hardened headers plus the real asset references.
    for uri in ["/app", "/app/", "/app/login", "/app/triage/demo-123"] {
        let (status, headers, body) = send(&app, "GET", uri, None, None).await;
        assert_eq!(status, StatusCode::OK, "portal route {uri}");
        assert_eq!(
            header_value(&headers, "content-type"),
            "text/html; charset=utf-8",
            "content type for {uri}"
        );
        assert_eq!(
            header_value(&headers, "cache-control"),
            "no-store",
            "cache for {uri}"
        );
        assert_eq!(
            header_value(&headers, "content-security-policy"),
            PORTAL_CSP
        );
        assert!(PORTAL_CSP.contains("base-uri 'none'"));
        assert!(PORTAL_CSP.contains("frame-ancestors 'none'"));
        assert_eq!(header_value(&headers, "x-content-type-options"), "nosniff");
        assert_eq!(header_value(&headers, "x-frame-options"), "DENY");
        assert_eq!(header_value(&headers, "referrer-policy"), "no-referrer");
        assert!(
            body.contains("/app/assets/"),
            "shell for {uri} must reference the built assets"
        );
    }

    // 2. The real bundle files are served immutable with the right MIME type.
    let index_html = std::fs::read_to_string(dist.join("index.html")).expect("read index.html");
    let assets = asset_paths(&index_html);
    assert!(
        assets.iter().any(|path| path.ends_with(".js")),
        "index.html must reference a JS asset: {assets:?}"
    );
    assert!(
        assets.iter().any(|path| path.ends_with(".css")),
        "index.html must reference a CSS asset: {assets:?}"
    );
    for asset in &assets {
        let (status, headers, _body) = send(&app, "GET", asset, None, None).await;
        assert_eq!(status, StatusCode::OK, "asset {asset}");
        assert_eq!(
            header_value(&headers, "cache-control"),
            "public, max-age=31536000, immutable",
            "cache for {asset}"
        );
        let content_type = header_value(&headers, "content-type");
        if asset.ends_with(".js") {
            assert!(
                content_type.starts_with("text/javascript"),
                "JS MIME for {asset}: {content_type}"
            );
        } else {
            assert!(
                content_type.starts_with("text/css"),
                "CSS MIME for {asset}: {content_type}"
            );
        }
    }

    // 3. A missing chunk is a real 404, never an HTML fallback.
    let (status, headers, _body) =
        send(&app, "GET", "/app/assets/missing-chunk.js", None, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(header_value(&headers, "cache-control"), "no-store");
    assert!(!header_value(&headers, "content-type").starts_with("text/html"));

    // 4. Same-origin API flow on the very same router.
    let engineer_token = login(&app, ENGINEER).await;
    let admin_token = login(&app, ADMIN).await;

    let (status, _headers, body) =
        send(&app, "GET", "/api/v1/auth/me", Some(&engineer_token), None).await;
    assert_eq!(status, StatusCode::OK, "me: {body}");
    assert!(body.contains(ENGINEER));

    let (status, _headers, body) = send(
        &app,
        "POST",
        "/api/v1/sessions",
        Some(&engineer_token),
        Some(json!({ "segment": "EBIS" })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "create session: {body}");
    let created: Value = serde_json::from_str(&body).expect("session json");
    let session_id = created["session_id"].as_str().expect("session_id");

    let (status, headers, stream) = send(
        &app,
        "POST",
        &format!("/api/v1/sessions/{session_id}/messages"),
        Some(&engineer_token),
        Some(json!({ "content": "Aplikasi EBIS error ORA-00942 di production" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "sse turn: {stream}");
    assert!(
        header_value(&headers, "content-type").starts_with("text/event-stream"),
        "SSE content type"
    );
    for event in [
        "event: stage",
        "event: slots",
        "event: token",
        "event: done",
    ] {
        assert!(stream.contains(event), "missing {event} in: {stream}");
    }

    // 5. RBAC: admin surfaces are closed for user_kantor and open for admin_sop.
    let (status, _headers, _body) = send(
        &app,
        "GET",
        "/api/v1/admin/documents",
        Some(&engineer_token),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    for uri in [
        "/api/v1/admin/documents",
        "/api/v1/admin/assets",
        "/api/v1/admin/gaps",
        "/api/v1/admin/audit",
        "/api/v1/admin/audit/verify",
    ] {
        let (status, _headers, body) = send(&app, "GET", uri, Some(&admin_token), None).await;
        assert_eq!(status, StatusCode::OK, "admin {uri}: {body}");
    }
}
