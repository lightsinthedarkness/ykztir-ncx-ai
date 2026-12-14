//! Contract tests for the hardened `/app` static portal (spec §2.3 S1–S5, §6.4).

use std::path::{Path, PathBuf};
use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use axum::response::Response;
use tower::ServiceExt;

use triage_engine::api::static_portal::{MAX_STATIC_BYTES, PORTAL_CSP};
use triage_engine::api::ApiState;
use triage_engine::auth::jwt::{JwtConfig, JwtSigner};
use triage_engine::auth::middleware::AppState;
use triage_engine::auth::ratelimit::RateLimiter;
use triage_engine::db::InMemoryUserRepository;
use triage_engine::{InMemoryAuditSink, RateLimitConfig, UserRecord};

const SECRET: &str = "unit-test-jwt-secret-0123456789abcdef";

/// Locked wire value: the test must not simply echo the production constant.
const EXPECTED_CSP: &str = "default-src 'self'; img-src 'self' blob:; style-src 'self'; script-src 'self'; connect-src 'self'; font-src 'self'; object-src 'none'; base-uri 'none'; form-action 'self'; frame-ancestors 'none'";

const SHELL: &[u8] = b"<!doctype html><html lang=\"id\"><title>portal</title></html>";

fn app(portal: Option<PathBuf>) -> axum::Router {
    let auth = AppState::new(
        Arc::new(
            JwtSigner::new(JwtConfig {
                secret: SECRET.to_string(),
                issuer: "ykztir-ncx-ai".to_string(),
                audience: "triage-api".to_string(),
                access_token_ttl_secs: 900,
            })
            .expect("signer"),
        ),
        Arc::new(InMemoryUserRepository::new(Vec::<UserRecord>::new())),
        Arc::new(RateLimiter::new()),
        RateLimitConfig {
            requests_per_minute: 30,
            login_per_minute: 10,
            max_open_sessions: 3,
            ..RateLimitConfig::default()
        },
        Arc::new(InMemoryAuditSink::new()),
    );
    let state = ApiState::new(auth, std::env::temp_dir()).with_portal_static_dir(portal);
    triage_engine::api::router(state)
}

fn write(path: &Path, bytes: &[u8]) {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).expect("create parent");
    }
    std::fs::write(path, bytes).expect("write file");
}

fn dist_with_shell() -> tempfile::TempDir {
    let dist = tempfile::tempdir().expect("dist dir");
    write(&dist.path().join("index.html"), SHELL);
    dist
}

async fn get(app: &axum::Router, uri: &str) -> Response {
    app.clone()
        .oneshot(
            Request::builder()
                .uri(uri)
                .body(Body::empty())
                .expect("request"),
        )
        .await
        .expect("response")
}

fn header<'a>(response: &'a Response, name: &str) -> &'a str {
    response
        .headers()
        .get(name)
        .and_then(|value| value.to_str().ok())
        .unwrap_or("")
}

async fn body_text(response: Response) -> String {
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("body");
    String::from_utf8_lossy(&bytes).into_owned()
}

#[tokio::test]
async fn portal_is_not_mounted_without_a_static_dir() {
    let app = app(None);
    let shell = get(&app, "/app").await;
    assert_eq!(shell.status(), StatusCode::NOT_FOUND);
    assert_eq!(header(&shell, "content-security-policy"), "");
    let nested = get(&app, "/app/triage/abc").await;
    assert_eq!(nested.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn serves_the_shell_with_csp_and_no_store() {
    let dist = dist_with_shell();
    let app = app(Some(dist.path().to_path_buf()));
    let response = get(&app, "/app").await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        header(&response, "content-type"),
        "text/html; charset=utf-8"
    );
    assert_eq!(header(&response, "cache-control"), "no-store");
    assert_eq!(header(&response, "content-security-policy"), EXPECTED_CSP);
    assert_eq!(body_text(response).await, String::from_utf8_lossy(SHELL));
}

#[tokio::test]
async fn navigation_paths_fall_back_to_the_shell() {
    let dist = dist_with_shell();
    let app = app(Some(dist.path().to_path_buf()));
    for uri in [
        "/app/",
        "/app/login",
        "/app/triage/123",
        "/app/admin/documents",
    ] {
        let response = get(&app, uri).await;
        assert_eq!(response.status(), StatusCode::OK, "uri {uri}");
        assert_eq!(
            header(&response, "content-type"),
            "text/html; charset=utf-8",
            "uri {uri}"
        );
        assert_eq!(header(&response, "cache-control"), "no-store", "uri {uri}");
        assert!(body_text(response).await.contains("<title>portal</title>"));
    }
}

#[tokio::test]
async fn hashed_assets_are_served_immutable() {
    let dist = dist_with_shell();
    write(
        &dist.path().join("assets/index-abc123.js"),
        b"console.log(1);",
    );
    let app = app(Some(dist.path().to_path_buf()));
    let response = get(&app, "/app/assets/index-abc123.js").await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        header(&response, "content-type"),
        "text/javascript; charset=utf-8"
    );
    assert_eq!(
        header(&response, "cache-control"),
        "public, max-age=31536000, immutable"
    );
    assert_eq!(body_text(response).await, "console.log(1);");
}

#[tokio::test]
async fn missing_assets_are_404_and_never_the_shell() {
    let dist = dist_with_shell();
    let app = app(Some(dist.path().to_path_buf()));
    for uri in [
        "/app/assets/stale-chunk.js",
        "/app/assets/missing.css",
        "/app/assets",
        "/app/assets/",
        "/app/manifest.json",
    ] {
        let response = get(&app, uri).await;
        assert_eq!(response.status(), StatusCode::NOT_FOUND, "uri {uri}");
        assert_eq!(header(&response, "cache-control"), "no-store", "uri {uri}");
        assert_ne!(
            header(&response, "content-type"),
            "text/html; charset=utf-8",
            "uri {uri}"
        );
    }
}

#[tokio::test]
async fn traversal_probes_are_rejected_before_disk_access() {
    let dist = dist_with_shell();
    // A canary outside the portal root: no probe may ever return it.
    write(
        &dist.path().parent().expect("parent").join("canary.js"),
        b"secret",
    );
    let app = app(Some(dist.path().to_path_buf()));
    for uri in [
        "/app/%2e%2e/%2e%2e/etc/passwd",
        "/app/../Cargo.toml",
        "/app/..%2f..%2fetc%2fpasswd",
        "/app/%2E%2E/Windows/win.ini",
        "/app/C:%2fWindows/win.ini",
        "/app/foo%00.js",
        "/app/..%5cwin.ini",
        "/app/%252e%252e/etc/passwd",
        "/app/%255cwin.ini",
        "/app/.env",
        "/app/CON",
        "/app/NUL.js",
    ] {
        let response = get(&app, uri).await;
        assert_eq!(response.status(), StatusCode::NOT_FOUND, "uri {uri}");
        assert_eq!(header(&response, "cache-control"), "no-store", "uri {uri}");
        assert_ne!(
            header(&response, "content-type"),
            "text/html; charset=utf-8",
            "uri {uri}"
        );
    }
}

#[cfg(unix)]
#[tokio::test]
async fn symlink_escape_is_rejected() {
    use std::os::unix::fs::symlink;

    let outside = tempfile::tempdir().expect("outside dir");
    let secret = outside.path().join("secret.js");
    write(&secret, b"outside-secret");
    let dist = dist_with_shell();
    symlink(&secret, dist.path().join("escape.js")).expect("symlink");

    let app = app(Some(dist.path().to_path_buf()));
    let response = get(&app, "/app/escape.js").await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    assert_eq!(header(&response, "cache-control"), "no-store");
    assert!(!body_text(response).await.contains("outside-secret"));
}

#[tokio::test]
async fn missing_index_html_is_a_clean_404() {
    let dist = tempfile::tempdir().expect("empty dist");
    let app = app(Some(dist.path().to_path_buf()));
    for uri in ["/app", "/app/login"] {
        let response = get(&app, uri).await;
        assert_eq!(response.status(), StatusCode::NOT_FOUND, "uri {uri}");
        assert_eq!(header(&response, "content-security-policy"), EXPECTED_CSP);
    }
}

#[tokio::test]
async fn missing_static_tree_is_a_clean_404() {
    let missing = tempfile::tempdir().expect("parent").path().join("gone");
    let app = app(Some(missing));
    let response = get(&app, "/app").await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    assert_eq!(header(&response, "cache-control"), "no-store");
}

#[tokio::test]
async fn api_and_health_responses_are_untouched() {
    let dist = dist_with_shell();
    let app = app(Some(dist.path().to_path_buf()));
    let unauthorized = get(&app, "/api/v1/auth/me").await;
    assert_eq!(unauthorized.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(header(&unauthorized, "content-security-policy"), "");
    let health = get(&app, "/healthz").await;
    assert_eq!(health.status(), StatusCode::OK);
    assert_eq!(header(&health, "content-security-policy"), "");
}

#[tokio::test]
async fn oversized_files_are_not_served() {
    let dist = dist_with_shell();
    let big = dist.path().join("assets/huge.js");
    write(&big, b"");
    let file = std::fs::OpenOptions::new()
        .write(true)
        .open(&big)
        .expect("open big");
    file.set_len(MAX_STATIC_BYTES + 1).expect("set length");
    drop(file);

    let app = app(Some(dist.path().to_path_buf()));
    let response = get(&app, "/app/assets/huge.js").await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn portal_responses_carry_baseline_security_headers() {
    let dist = dist_with_shell();
    let app = app(Some(dist.path().to_path_buf()));
    let response = get(&app, "/app").await;
    assert_eq!(header(&response, "x-content-type-options"), "nosniff");
    assert_eq!(header(&response, "x-frame-options"), "DENY");
    assert_eq!(header(&response, "referrer-policy"), "no-referrer");
}

#[tokio::test]
async fn html_is_never_cached_anywhere_in_the_portal() {
    let dist = dist_with_shell();
    write(
        &dist.path().join("assets/sneaky.html"),
        b"<!doctype html><p>nested</p>",
    );
    let app = app(Some(dist.path().to_path_buf()));
    for uri in [
        "/app",
        "/app/",
        "/app/login",
        "/app/index.html",
        "/app/assets/sneaky.html",
    ] {
        let response = get(&app, uri).await;
        assert_eq!(response.status(), StatusCode::OK, "uri {uri}");
        assert_eq!(header(&response, "cache-control"), "no-store", "uri {uri}");
    }
}

#[cfg(unix)]
#[tokio::test]
async fn symlinked_index_html_cannot_escape_the_root() {
    use std::os::unix::fs::symlink;

    let outside = tempfile::tempdir().expect("outside dir");
    let secret = outside.path().join("secret.html");
    write(&secret, b"outside-secret");
    let dist = tempfile::tempdir().expect("dist dir");
    symlink(&secret, dist.path().join("index.html")).expect("symlink index");

    let app = app(Some(dist.path().to_path_buf()));
    let response = get(&app, "/app").await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    assert!(!body_text(response).await.contains("outside-secret"));
}

#[test]
fn csp_constant_matches_the_locked_value() {
    assert_eq!(PORTAL_CSP, EXPECTED_CSP);
}
