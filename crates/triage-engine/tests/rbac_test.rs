use std::sync::Arc;

use axum::body::{to_bytes, Body};
use axum::http::{Request, StatusCode};
use axum::routing::get;
use axum::Router;
use chrono::Utc;
use tower::ServiceExt;
use uuid::Uuid;

use triage_engine::auth::jwt::{JwtConfig, JwtSigner};
use triage_engine::auth::middleware::{AppState, AuthUser, RequireAdmin, TOKEN_IN_QUERY_REASON};
use triage_engine::auth::password::Argon2Config;
use triage_engine::auth::ratelimit::RateLimiter;
use triage_engine::db::{InMemoryUserRepository, UserRecord};
use triage_engine::error::TriageErrorCode;
use triage_engine::{
    AuditEventKind, ErrorEnvelope, InMemoryAuditSink, Principal, RateLimitConfig, Role,
};

const SECRET: &str = "unit-test-jwt-secret-0123456789abcdef";
const PASSWORD: &str = "Sop-Tr1age-Password";

async fn whoami(AuthUser(principal): AuthUser) -> String {
    format!("{}:{}", principal.user_id, principal.role)
}

async fn admin_zone(RequireAdmin(principal): RequireAdmin) -> String {
    principal.username
}

struct Ctx {
    app: Router,
    engineer: UserRecord,
    engineer_token: String,
    admin_token: String,
    audit: Arc<InMemoryAuditSink>,
}

fn ctx(requests_per_minute: u32) -> Ctx {
    let password = Argon2Config::fast();
    let engineer = UserRecord::new(
        Uuid::new_v4(),
        "engineer.ebis",
        password.hash_password(PASSWORD).expect("hash"),
        Role::UserKantor,
    );
    let admin = UserRecord::new(
        Uuid::new_v4(),
        "admin.sop",
        password.hash_password(PASSWORD).expect("hash"),
        Role::AdminSop,
    );
    let users = Arc::new(InMemoryUserRepository::new(vec![
        engineer.clone(),
        admin.clone(),
    ]));
    let jwt = Arc::new(
        JwtSigner::new(JwtConfig {
            secret: SECRET.to_string(),
            issuer: "ykztir-ncx-ai".to_string(),
            audience: "triage-api".to_string(),
            access_token_ttl_secs: 900,
        })
        .expect("signer"),
    );
    let audit = Arc::new(InMemoryAuditSink::new());
    let state = AppState::new(
        jwt.clone(),
        users,
        Arc::new(RateLimiter::new()),
        RateLimitConfig {
            requests_per_minute,
            login_per_minute: 10,
            max_open_sessions: 3,
            ..RateLimitConfig::default()
        },
        audit.clone(),
    );
    let app = Router::new()
        .route("/whoami", get(whoami))
        .route("/admin", get(admin_zone))
        .with_state(state);
    let (engineer_token, _) = jwt
        .issue_access_token(&engineer, Uuid::new_v4(), Utc::now())
        .expect("engineer token");
    let (admin_token, _) = jwt
        .issue_access_token(&admin, Uuid::new_v4(), Utc::now())
        .expect("admin token");
    Ctx {
        app,
        engineer,
        engineer_token,
        admin_token,
        audit,
    }
}

async fn send(app: &Router, uri: &str, bearer: Option<&str>) -> (StatusCode, String) {
    let mut builder = Request::builder().uri(uri);
    if let Some(token) = bearer {
        builder = builder.header("authorization", format!("Bearer {token}"));
    }
    let request = builder.body(Body::empty()).expect("request must build");
    let response = app
        .clone()
        .oneshot(request)
        .await
        .expect("router must answer");
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 64 * 1024)
        .await
        .expect("body");
    (status, String::from_utf8(bytes.to_vec()).expect("utf8"))
}

fn error_code(body: &str) -> TriageErrorCode {
    serde_json::from_str::<ErrorEnvelope>(body)
        .expect("error envelope must parse")
        .error
        .code
}

#[test]
fn role_parse_display_and_admin_flag() {
    for role in [Role::UserKantor, Role::AdminSop] {
        assert_eq!(Role::parse(role.as_str()), Some(role));
        assert_eq!(format!("{role}"), role.as_str());
    }
    assert_eq!(Role::parse("admin"), None);
    assert!(!Role::UserKantor.is_admin());
    assert!(Role::AdminSop.is_admin());
    assert_eq!(Role::UserKantor.as_str(), "user_kantor");
    assert_eq!(Role::AdminSop.as_str(), "admin_sop");
}

#[test]
fn principal_require_admin_is_fail_closed() {
    let user = Principal::new(Uuid::new_v4(), "engineer", Role::UserKantor, Uuid::new_v4());
    assert_eq!(
        user.require_admin().expect_err("user is not admin").code,
        TriageErrorCode::Forbidden
    );
    let admin = Principal::new(Uuid::new_v4(), "admin", Role::AdminSop, Uuid::new_v4());
    assert!(admin.require_admin().is_ok());
}

#[tokio::test]
async fn missing_and_malformed_authorization_headers_are_rejected() {
    let ctx = ctx(30);
    let (status, body) = send(&ctx.app, "/whoami", None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(error_code(&body), TriageErrorCode::Unauthorized);

    let (status, body) = send(&ctx.app, "/whoami", Some("")).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(error_code(&body), TriageErrorCode::Unauthorized);

    let request = Request::builder()
        .uri("/whoami")
        .header("authorization", "Basic dXNlcjpwYXNz")
        .body(Body::empty())
        .expect("request");
    let response = ctx.app.clone().oneshot(request).await.expect("answer");
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn valid_token_resolves_a_principal() {
    let ctx = ctx(30);
    let (status, body) = send(&ctx.app, "/whoami", Some(&ctx.engineer_token)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, format!("{}:user_kantor", ctx.engineer.user_id));
}

#[tokio::test]
async fn token_in_query_is_rejected_for_every_route() {
    let ctx = ctx(30);
    for uri in [
        "/whoami?token=abc",
        "/whoami?access_token=abc",
        "/whoami?ACCESS_TOKEN=abc",
        "/whoami?jwt=abc",
    ] {
        let (status, body) = send(&ctx.app, uri, Some(&ctx.engineer_token)).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{uri}");
        assert_eq!(error_code(&body), TriageErrorCode::Unauthorized, "{uri}");
        assert!(body.contains(TOKEN_IN_QUERY_REASON), "{uri}: {body}");
    }
}

#[tokio::test]
async fn require_admin_blocks_user_role_and_allows_admin() {
    let ctx = ctx(30);
    let (status, body) = send(&ctx.app, "/admin", Some(&ctx.engineer_token)).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(error_code(&body), TriageErrorCode::Forbidden);

    let (status, body) = send(&ctx.app, "/admin", Some(&ctx.admin_token)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, "admin.sop");
}

#[tokio::test]
async fn general_rate_limit_returns_429_after_the_window_budget() {
    let ctx = ctx(2);
    for _ in 0..2 {
        let (status, _) = send(&ctx.app, "/whoami", Some(&ctx.engineer_token)).await;
        assert_eq!(status, StatusCode::OK);
    }
    let (status, body) = send(&ctx.app, "/whoami", Some(&ctx.engineer_token)).await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(error_code(&body), TriageErrorCode::RateLimited);
}

#[tokio::test]
async fn inactive_accounts_and_role_mismatches_are_rejected() {
    let password = Argon2Config::fast();
    let disabled = UserRecord {
        is_active: false,
        ..UserRecord::new(
            Uuid::new_v4(),
            "disabled.engineer",
            password.hash_password(PASSWORD).expect("hash"),
            Role::UserKantor,
        )
    };
    let users = Arc::new(InMemoryUserRepository::new(vec![disabled.clone()]));
    let jwt = Arc::new(
        JwtSigner::new(JwtConfig {
            secret: SECRET.to_string(),
            issuer: "ykztir-ncx-ai".to_string(),
            audience: "triage-api".to_string(),
            access_token_ttl_secs: 900,
        })
        .expect("signer"),
    );
    let state = AppState::new(
        jwt.clone(),
        users,
        Arc::new(RateLimiter::new()),
        RateLimitConfig {
            requests_per_minute: 30,
            login_per_minute: 10,
            max_open_sessions: 3,
            ..RateLimitConfig::default()
        },
        Arc::new(InMemoryAuditSink::new()),
    );
    let app = Router::new()
        .route("/whoami", get(whoami))
        .with_state(state);
    let (token, _) = jwt
        .issue_access_token(&disabled, Uuid::new_v4(), Utc::now())
        .expect("token");
    let (status, body) = send(&app, "/whoami", Some(&token)).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(error_code(&body), TriageErrorCode::Unauthorized);

    let ctx = ctx(30);
    let password = Argon2Config::fast();
    let forged = UserRecord {
        role: Role::AdminSop,
        ..UserRecord::new(
            ctx.engineer.user_id,
            "engineer.ebis",
            password.hash_password(PASSWORD).expect("hash"),
            Role::AdminSop,
        )
    };
    let signer = JwtSigner::new(JwtConfig {
        secret: SECRET.to_string(),
        issuer: "ykztir-ncx-ai".to_string(),
        audience: "triage-api".to_string(),
        access_token_ttl_secs: 900,
    })
    .expect("signer");
    let (tampered_token, _) = signer
        .issue_access_token(&forged, Uuid::new_v4(), Utc::now())
        .expect("token");
    let (status, body) = send(&ctx.app, "/whoami", Some(&tampered_token)).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(error_code(&body), TriageErrorCode::Unauthorized);
}

#[tokio::test]
async fn require_admin_denial_is_audited() {
    let ctx = ctx(30);
    let (status, _) = send(&ctx.app, "/admin", Some(&ctx.engineer_token)).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let events = ctx.audit.events().await;
    assert!(events
        .iter()
        .any(|event| event.kind == AuditEventKind::AuthzDenied));
    let denial = events
        .iter()
        .find(|event| event.kind == AuditEventKind::AuthzDenied)
        .expect("denial must be audited");
    assert_eq!(denial.actor_user_id, Some(ctx.engineer.user_id));
    assert_eq!(denial.detail["reason"], "ADMIN_ROLE_REQUIRED");
}

#[tokio::test]
async fn percent_encoded_and_plus_escaped_token_keys_are_rejected() {
    let ctx = ctx(30);
    for uri in [
        "/whoami?%74oken=abc",
        "/whoami?access%5Ftoken=abc",
        "/whoami?%6AWT=abc",
        "/whoami?a=1&%61ccess_token=abc",
    ] {
        let (status, body) = send(&ctx.app, uri, Some(&ctx.engineer_token)).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{uri}");
        assert!(body.contains(TOKEN_IN_QUERY_REASON), "{uri}: {body}");
    }
    // A harmless parameter must still pass.
    let (status, _) = send(&ctx.app, "/whoami?limit=10", Some(&ctx.engineer_token)).await;
    assert_eq!(status, StatusCode::OK);
}
