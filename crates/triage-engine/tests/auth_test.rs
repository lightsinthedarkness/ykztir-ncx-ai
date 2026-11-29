use std::sync::Arc;

use chrono::{DateTime, Duration, Utc};
use std::time::Duration as StdDuration;
use triage_engine::auth::jwt::{JwtConfig, JwtSigner};
use triage_engine::auth::password::{Argon2Config, MAX_PASSWORD_LEN};

use triage_engine::auth::ratelimit::{RateLimiter, MAX_TRACKED_BUCKETS};
use triage_engine::auth::refresh::{
    generate_refresh_token, hash_refresh_token, REFRESH_TOKEN_BYTES,
};
use triage_engine::auth::{AuthService, AuthServiceConfig};
use triage_engine::db::{
    InMemoryRefreshTokenRepository, InMemoryUserRepository, RefreshTokenRecord,
    RefreshTokenRepository, UserRecord,
};
use triage_engine::error::{TriageError, TriageErrorCode};
use triage_engine::{AuditEventKind, AuditSink, InMemoryAuditSink, LockoutConfig, Role};
use uuid::Uuid;

const SECRET: &str = "unit-test-jwt-secret-0123456789abcdef";
const PASSWORD: &str = "Sop-Tr1age-Password";
const ADMIN: &str = "admin.sop";
const ENGINEER: &str = "engineer.ebis";

struct Harness {
    service: AuthService,
    users: Arc<InMemoryUserRepository>,
    tokens: Arc<InMemoryRefreshTokenRepository>,
    audit: Arc<InMemoryAuditSink>,
    jwt: Arc<JwtSigner>,
    admin: UserRecord,
    engineer: UserRecord,
}

fn signer() -> Arc<JwtSigner> {
    let config = JwtConfig {
        secret: SECRET.to_string(),
        issuer: "ykztir-ncx-ai".to_string(),
        audience: "triage-api".to_string(),
        access_token_ttl_secs: 900,
    };
    Arc::new(JwtSigner::new(config).expect("test JWT signer must build"))
}

fn harness_with(lockout: LockoutConfig, login_per_minute: u32) -> Harness {
    let password = Argon2Config::fast();
    let admin = UserRecord::new(
        Uuid::new_v4(),
        ADMIN,
        password
            .hash_password(PASSWORD)
            .expect("hash admin password"),
        Role::AdminSop,
    );
    let engineer = UserRecord::new(
        Uuid::new_v4(),
        ENGINEER,
        password
            .hash_password(PASSWORD)
            .expect("hash engineer password"),
        Role::UserKantor,
    );
    let users = Arc::new(InMemoryUserRepository::new(vec![
        admin.clone(),
        engineer.clone(),
    ]));
    let tokens = Arc::new(InMemoryRefreshTokenRepository::new());
    let audit = Arc::new(InMemoryAuditSink::new());
    let jwt = signer();
    let service_config = AuthServiceConfig {
        password,
        lockout,
        login_per_minute,
        refresh_token_ttl_secs: 28_800,
    };
    let service = AuthService::new(
        users.clone(),
        tokens.clone(),
        jwt.clone(),
        audit.clone(),
        Arc::new(RateLimiter::new()),
        service_config,
    )
    .expect("auth service must build");
    Harness {
        service,
        users,
        tokens,
        audit,
        jwt,
        admin,
        engineer,
    }
}

fn harness() -> Harness {
    harness_with(
        LockoutConfig {
            max_failed_logins: 5,
            lockout_secs: 900,
        },
        10,
    )
}

fn now() -> DateTime<Utc> {
    Utc::now()
}

fn assert_code(result: Result<AuthOutcome, TriageError>, expected: TriageErrorCode) {
    match result {
        Ok(_) => panic!("expected {expected}, got success"),
        Err(err) => assert_eq!(err.code, expected, "{err}"),
    }
}

type AuthOutcome = triage_engine::auth::TokenPair;

#[test]
fn argon2_round_trip_and_rejections() {
    let config = Argon2Config::fast();
    let phc = config.hash_password(PASSWORD).expect("hash must succeed");
    assert!(phc.starts_with("$argon2id$"), "{phc}");
    assert!(config.verify_password(PASSWORD, &phc).expect("verify"));
    assert!(!config
        .verify_password("wrong-password", &phc)
        .expect("verify"));
    assert!(!config
        .verify_password(&"x".repeat(MAX_PASSWORD_LEN + 1), &phc)
        .expect("oversized password is a mismatch"));
    assert_eq!(
        config
            .verify_password(PASSWORD, "not-a-phc-string")
            .expect_err("corrupt hash must be an internal error")
            .code,
        TriageErrorCode::Internal
    );
    assert_eq!(
        config
            .hash_password("short")
            .expect_err("short password")
            .code,
        TriageErrorCode::InvalidArgument
    );
}

#[test]
fn argon2_production_parameters_match_the_spec() {
    let config = Argon2Config::production();
    assert_eq!(config.m_cost_kib, 19_456);
    assert_eq!(config.t_cost, 2);
    assert_eq!(config.p_cost, 1);
    assert!(config.validate().is_ok());
    let too_small = Argon2Config {
        m_cost_kib: 8,
        ..config
    };
    assert_eq!(
        too_small.validate().expect_err("small m_cost").code,
        TriageErrorCode::ConfigInvalid
    );
    let no_parallel = Argon2Config {
        p_cost: 0,
        ..config
    };
    assert_eq!(
        no_parallel.validate().expect_err("zero p_cost").code,
        TriageErrorCode::ConfigInvalid
    );
}

#[test]
fn jwt_issue_and_verify_round_trip() {
    let harness = harness();
    let family = Uuid::new_v4();
    let at = now();
    let (token, claims) = harness
        .jwt
        .issue_access_token(&harness.engineer, family, at)
        .expect("issue");
    assert_eq!(claims.sub, harness.engineer.user_id);
    assert_eq!(claims.fid, family);
    assert_eq!(claims.role.as_str(), "user_kantor");
    assert_eq!(claims.exp - claims.iat, 900);
    let verified = harness
        .jwt
        .verify_access_token(&token, at + Duration::seconds(10))
        .expect("verify");
    assert_eq!(verified, claims);
    assert_eq!(verified.role().expect("role"), Role::UserKantor);
}

#[test]
fn jwt_rejects_expired_tampered_and_mismatched_tokens() {
    let harness = harness();
    let at = now();
    let (token, _) = harness
        .jwt
        .issue_access_token(&harness.engineer, Uuid::new_v4(), at)
        .expect("issue");
    assert_code(
        harness
            .jwt
            .verify_access_token(&token, at + Duration::seconds(901))
            .map(|_| unreachable_outcome()),
        TriageErrorCode::Unauthorized,
    );
    assert_code(
        harness
            .jwt
            .verify_access_token("not.a.token", at)
            .map(|_| unreachable_outcome()),
        TriageErrorCode::Unauthorized,
    );
    let mut tampered = token.clone();
    tampered.push('x');
    assert_code(
        harness
            .jwt
            .verify_access_token(&tampered, at)
            .map(|_| unreachable_outcome()),
        TriageErrorCode::Unauthorized,
    );

    let other = JwtSigner::new(JwtConfig {
        secret: "another-secret-value-0123456789abcdef".to_string(),
        issuer: "ykztir-ncx-ai".to_string(),
        audience: "triage-api".to_string(),
        access_token_ttl_secs: 900,
    })
    .expect("signer");
    assert_code(
        other
            .verify_access_token(&token, at)
            .map(|_| unreachable_outcome()),
        TriageErrorCode::Unauthorized,
    );

    let wrong_audience = JwtSigner::new(JwtConfig {
        secret: SECRET.to_string(),
        issuer: "ykztir-ncx-ai".to_string(),
        audience: "someone-else".to_string(),
        access_token_ttl_secs: 900,
    })
    .expect("signer");
    assert_code(
        wrong_audience
            .verify_access_token(&token, at)
            .map(|_| unreachable_outcome()),
        TriageErrorCode::Unauthorized,
    );
}

fn unreachable_outcome() -> AuthOutcome {
    panic!("verification unexpectedly succeeded")
}

#[test]
fn jwt_config_rejects_short_secrets_and_blank_issuers() {
    let short = JwtConfig {
        secret: "too-short".to_string(),
        issuer: "iss".to_string(),
        audience: "aud".to_string(),
        access_token_ttl_secs: 900,
    };
    assert_eq!(
        short.validate().expect_err("short secret").code,
        TriageErrorCode::ConfigInvalid
    );
    let blank = JwtConfig {
        secret: SECRET.to_string(),
        issuer: "  ".to_string(),
        audience: "aud".to_string(),
        access_token_ttl_secs: 900,
    };
    assert_eq!(
        blank.validate().expect_err("blank issuer").code,
        TriageErrorCode::ConfigInvalid
    );
}

#[test]
fn refresh_tokens_are_opaque_and_shape_checked() {
    let raw = generate_refresh_token();
    assert_eq!(hash_refresh_token(&raw).len(), 32);
    assert_ne!(raw, generate_refresh_token());
    assert!(triage_engine::auth::refresh::validate_refresh_token_shape(&raw).is_ok());
    assert_eq!(
        triage_engine::auth::refresh::validate_refresh_token_shape("short")
            .expect_err("short token")
            .code,
        TriageErrorCode::InvalidRefreshToken
    );
    let decoded = base64_decode_len(&raw);
    assert_eq!(decoded, REFRESH_TOKEN_BYTES);
}

fn base64_decode_len(raw: &str) -> usize {
    use base64::engine::general_purpose::URL_SAFE_NO_PAD;
    use base64::Engine as _;
    URL_SAFE_NO_PAD
        .decode(raw)
        .expect("token must be base64url")
        .len()
}

#[tokio::test]
async fn login_success_issues_a_pair_and_audits() {
    let harness = harness();
    let pair = harness
        .service
        .login(ENGINEER, PASSWORD, now())
        .await
        .expect("login must succeed");
    assert_eq!(pair.claims.sub, harness.engineer.user_id);
    assert_eq!(pair.claims.role.as_str(), "user_kantor");
    assert!(pair.refresh_token.len() > REFRESH_TOKEN_BYTES);
    assert!(
        harness
            .audit
            .contains_kind(AuditEventKind::LoginSuccess)
            .await
    );
    let stored = harness.tokens.all().await;
    assert_eq!(stored.len(), 1);
    assert_eq!(stored[0].family_id, pair.claims.fid);
    let user = harness
        .users
        .get(harness.engineer.user_id)
        .await
        .expect("user");
    assert_eq!(user.failed_login_count, 0);
}

#[tokio::test]
async fn login_rejects_unknown_user_and_bad_password() {
    let harness = harness();
    assert_code(
        harness.service.login("ghost", PASSWORD, now()).await,
        TriageErrorCode::InvalidCredentials,
    );
    assert_code(
        harness
            .service
            .login(ENGINEER, "wrong-password", now())
            .await,
        TriageErrorCode::InvalidCredentials,
    );
    let failed = harness
        .audit
        .contains_kind(AuditEventKind::LoginFailed)
        .await;
    assert!(failed);
    let user = harness
        .users
        .get(harness.engineer.user_id)
        .await
        .expect("user");
    assert_eq!(user.failed_login_count, 1);
}

#[tokio::test]
async fn login_locks_after_five_failures_and_blocks_correct_password() {
    let harness = harness();
    let at = now();
    for attempt in 1..=4 {
        assert_code(
            harness.service.login(ENGINEER, "wrong-password", at).await,
            TriageErrorCode::InvalidCredentials,
        );
        let user = harness
            .users
            .get(harness.engineer.user_id)
            .await
            .expect("user");
        assert_eq!(user.failed_login_count, attempt);
    }
    assert_code(
        harness.service.login(ENGINEER, "wrong-password", at).await,
        TriageErrorCode::AccountLocked,
    );
    assert_code(
        harness.service.login(ENGINEER, PASSWORD, at).await,
        TriageErrorCode::AccountLocked,
    );
    assert!(
        harness
            .audit
            .contains_kind(AuditEventKind::LoginLocked)
            .await
    );

    let later = at + Duration::seconds(901);
    let pair = harness
        .service
        .login(ENGINEER, PASSWORD, later)
        .await
        .expect("login after lockout expiry");
    assert_eq!(pair.claims.sub, harness.engineer.user_id);
    let user = harness
        .users
        .get(harness.engineer.user_id)
        .await
        .expect("user");
    assert_eq!(user.failed_login_count, 0);
    assert_eq!(user.locked_until, None);
}

#[tokio::test]
async fn login_rejects_inactive_accounts_and_bad_arguments() {
    let harness = harness();
    let mut inactive = harness.engineer.clone();
    inactive.user_id = Uuid::new_v4();
    inactive.username = "inactive.engineer".to_string();
    inactive.is_active = false;
    harness.users.insert(inactive).await;
    assert_code(
        harness
            .service
            .login("inactive.engineer", PASSWORD, now())
            .await,
        TriageErrorCode::InvalidCredentials,
    );
    assert_code(
        harness.service.login("   ", PASSWORD, now()).await,
        TriageErrorCode::InvalidArgument,
    );
    assert_code(
        harness
            .service
            .login(&"u".repeat(65), PASSWORD, now())
            .await,
        TriageErrorCode::InvalidArgument,
    );
}

#[tokio::test]
async fn login_rate_limit_blocks_after_configured_attempts() {
    let harness = harness_with(
        LockoutConfig {
            max_failed_logins: 20,
            lockout_secs: 900,
        },
        3,
    );
    for _ in 0..3 {
        assert_code(
            harness
                .service
                .login(ENGINEER, "wrong-password", now())
                .await,
            TriageErrorCode::InvalidCredentials,
        );
    }
    assert_code(
        harness.service.login(ENGINEER, PASSWORD, now()).await,
        TriageErrorCode::RateLimited,
    );
}

#[tokio::test]
async fn refresh_rotates_the_token_and_detects_reuse() {
    let harness = harness();
    let at = now();
    let first = harness
        .service
        .login(ENGINEER, PASSWORD, at)
        .await
        .expect("login");
    let second = harness
        .service
        .refresh(&first.refresh_token, at + Duration::seconds(5))
        .await
        .expect("refresh must rotate");
    assert_eq!(second.claims.fid, first.claims.fid);
    assert_ne!(second.refresh_token, first.refresh_token);
    assert!(
        harness
            .audit
            .contains_kind(AuditEventKind::RefreshRotated)
            .await
    );

    assert_code(
        harness
            .service
            .refresh(&first.refresh_token, at + Duration::seconds(6))
            .await,
        TriageErrorCode::RefreshReuseDetected,
    );
    assert!(
        harness
            .audit
            .contains_kind(AuditEventKind::RefreshReuseDetected)
            .await
    );
    let tokens = harness.tokens.all().await;
    assert!(tokens.iter().all(|token| token.revoked_at.is_some()));
    assert_code(
        harness
            .service
            .refresh(&second.refresh_token, at + Duration::seconds(7))
            .await,
        TriageErrorCode::RefreshReuseDetected,
    );
}

#[tokio::test]
async fn refresh_rejects_unknown_malformed_expired_and_inactive() {
    let harness = harness();
    let at = now();
    assert_code(
        harness.service.refresh("not-a-token", at).await,
        TriageErrorCode::InvalidRefreshToken,
    );
    assert_code(
        harness.service.refresh(&generate_refresh_token(), at).await,
        TriageErrorCode::InvalidRefreshToken,
    );

    let raw = generate_refresh_token();
    harness
        .tokens
        .insert(RefreshTokenRecord {
            token_id: Uuid::new_v4(),
            family_id: Uuid::new_v4(),
            user_id: harness.engineer.user_id,
            token_sha256: hash_refresh_token(&raw),
            issued_at: at - Duration::seconds(100),
            expires_at: at - Duration::seconds(1),
            revoked_at: None,
            replaced_by: None,
        })
        .await
        .expect("insert expired token");
    assert_code(
        harness.service.refresh(&raw, at).await,
        TriageErrorCode::InvalidRefreshToken,
    );

    let mut inactive = harness.engineer.clone();
    inactive.user_id = Uuid::new_v4();
    inactive.username = "disabled.engineer".to_string();
    inactive.is_active = false;
    harness.users.insert(inactive.clone()).await;
    let raw_inactive = generate_refresh_token();
    harness
        .tokens
        .insert(RefreshTokenRecord {
            token_id: Uuid::new_v4(),
            family_id: Uuid::new_v4(),
            user_id: inactive.user_id,
            token_sha256: hash_refresh_token(&raw_inactive),
            issued_at: at,
            expires_at: at + Duration::seconds(600),
            revoked_at: None,
            replaced_by: None,
        })
        .await
        .expect("insert inactive token");
    assert_code(
        harness.service.refresh(&raw_inactive, at).await,
        TriageErrorCode::InvalidRefreshToken,
    );
}

#[tokio::test]
async fn logout_revokes_the_family_and_is_idempotent() {
    let harness = harness();
    let at = now();
    let pair = harness
        .service
        .login(ADMIN, PASSWORD, at)
        .await
        .expect("login");
    let principal = triage_engine::Principal::new(
        harness.admin.user_id,
        ADMIN,
        Role::AdminSop,
        pair.claims.fid,
    );
    let revoked = harness
        .service
        .logout(&principal, Some(&pair.refresh_token), at)
        .await
        .expect("logout");
    assert_eq!(revoked, 1);
    let again = harness
        .service
        .logout(&principal, None, at)
        .await
        .expect("logout without body");
    assert_eq!(again, 0);
    assert!(harness.audit.contains_kind(AuditEventKind::Logout).await);
    assert_code(
        harness.service.refresh(&pair.refresh_token, at).await,
        TriageErrorCode::RefreshReuseDetected,
    );
}

#[tokio::test]
async fn audit_rows_never_carry_passwords_or_raw_tokens() {
    let harness = harness();
    let pair = harness
        .service
        .login(ENGINEER, PASSWORD, now())
        .await
        .expect("login");
    let _ = harness
        .service
        .refresh(&pair.refresh_token, now())
        .await
        .expect("refresh");
    let events = harness.audit.events().await;
    assert!(!events.is_empty());
    for event in events {
        let rendered = format!("{} {}", event.kind.as_str(), event.detail);
        assert!(
            !rendered.contains(PASSWORD),
            "audit leaked a password: {rendered}"
        );
        assert!(
            !rendered.contains(&pair.refresh_token),
            "audit leaked a refresh token: {rendered}"
        );
        assert!(
            !rendered.contains(&pair.access_token),
            "audit leaked an access token: {rendered}"
        );
    }
}

#[test]
fn auth_service_config_validation_rejects_unsafe_values() {
    let config = AuthServiceConfig {
        password: Argon2Config::fast(),
        lockout: LockoutConfig {
            max_failed_logins: 5,
            lockout_secs: 900,
        },
        login_per_minute: 0,
        refresh_token_ttl_secs: 28_800,
    };
    assert_eq!(
        config.validate().expect_err("zero login rate limit").code,
        TriageErrorCode::ConfigInvalid
    );
    let short_ttl = AuthServiceConfig {
        login_per_minute: 10,
        refresh_token_ttl_secs: 10,
        ..config
    };
    assert_eq!(
        short_ttl.validate().expect_err("short refresh ttl").code,
        TriageErrorCode::ConfigInvalid
    );
}

#[tokio::test]
async fn service_constructor_rejects_invalid_config() {
    let users = Arc::new(InMemoryUserRepository::new(Vec::new()));
    let tokens = Arc::new(InMemoryRefreshTokenRepository::new());
    let audit: Arc<dyn AuditSink> = Arc::new(InMemoryAuditSink::new());
    let bad = AuthServiceConfig {
        password: Argon2Config::fast(),
        lockout: LockoutConfig {
            max_failed_logins: 5,
            lockout_secs: 900,
        },
        login_per_minute: 10,
        refresh_token_ttl_secs: 60,
    };
    let err = AuthService::new(
        users,
        tokens,
        signer(),
        audit,
        Arc::new(RateLimiter::new()),
        bad,
    )
    .err()
    .expect("invalid config must be rejected");
    assert_eq!(err.code, TriageErrorCode::ConfigInvalid);
}

#[tokio::test]
async fn concurrent_refresh_rotates_exactly_once() {
    let harness = harness();
    let at = now();
    let pair = harness
        .service
        .login(ENGINEER, PASSWORD, at)
        .await
        .expect("login");
    let (first, second) = tokio::join!(
        harness.service.refresh(&pair.refresh_token, at),
        harness.service.refresh(&pair.refresh_token, at)
    );
    let successes = usize::from(first.is_ok()) + usize::from(second.is_ok());
    assert_eq!(successes, 1, "exactly one concurrent refresh may win");
    let loser = if first.is_err() { first } else { second };
    let loser = loser.expect_err("the losing refresh must fail");
    assert_eq!(loser.code, TriageErrorCode::RefreshReuseDetected);
    assert!(
        harness
            .audit
            .contains_kind(AuditEventKind::RefreshReuseDetected)
            .await
    );
    let tokens = harness.tokens.all().await;
    assert!(tokens.iter().all(|token| token.revoked_at.is_some()));
}

#[tokio::test]
async fn logout_cannot_revoke_another_accounts_family() {
    let harness = harness();
    let at = now();
    let engineer_pair = harness
        .service
        .login(ENGINEER, PASSWORD, at)
        .await
        .expect("login");
    let outsider =
        triage_engine::Principal::new(harness.admin.user_id, ADMIN, Role::AdminSop, Uuid::new_v4());
    let err = harness
        .service
        .logout(&outsider, Some(&engineer_pair.refresh_token), at)
        .await
        .expect_err("a foreign refresh token must be refused");
    assert_eq!(err.code, TriageErrorCode::Forbidden);
    assert!(
        harness
            .audit
            .contains_kind(AuditEventKind::AuthzDenied)
            .await
    );
    let refreshed = harness
        .service
        .refresh(&engineer_pair.refresh_token, at)
        .await
        .expect("the victim family must still work");
    assert_eq!(refreshed.claims.sub, harness.engineer.user_id);
}

#[tokio::test]
async fn login_rate_limit_bucket_is_case_insensitive() {
    let harness = harness_with(
        LockoutConfig {
            max_failed_logins: 20,
            lockout_secs: 900,
        },
        2,
    );
    assert_code(
        harness
            .service
            .login("ENGINEER.EBIS", "wrong-password", now())
            .await,
        TriageErrorCode::InvalidCredentials,
    );
    assert_code(
        harness
            .service
            .login("engineer.ebis", "wrong-password", now())
            .await,
        TriageErrorCode::InvalidCredentials,
    );
    assert_code(
        harness
            .service
            .login("Engineer.Ebis", PASSWORD, now())
            .await,
        TriageErrorCode::RateLimited,
    );
}

#[tokio::test]
async fn unknown_username_runs_the_dummy_hash_path() {
    let harness = harness();
    assert!(harness.service.dummy_hash().starts_with("$argon2id$"));
    assert_code(
        harness
            .service
            .login("ghost.account", PASSWORD, now())
            .await,
        TriageErrorCode::InvalidCredentials,
    );
}

#[tokio::test]
async fn debug_output_redacts_secrets_hashes_and_tokens() {
    let harness = harness();
    let config_debug = format!(
        "{:?}",
        JwtConfig {
            secret: SECRET.to_string(),
            issuer: "ykztir-ncx-ai".to_string(),
            audience: "triage-api".to_string(),
            access_token_ttl_secs: 900,
        }
    );
    assert!(!config_debug.contains(SECRET), "{config_debug}");
    assert!(config_debug.contains("<REDACTED>"), "{config_debug}");

    let user_debug = format!("{:?}", harness.engineer);
    assert!(!user_debug.contains("$argon2id$"), "{user_debug}");
    assert!(user_debug.contains("<REDACTED>"), "{user_debug}");

    let pair = harness
        .service
        .login(ENGINEER, PASSWORD, now())
        .await
        .expect("login");
    let pair_debug = format!("{pair:?}");
    assert!(!pair_debug.contains(&pair.access_token), "{pair_debug}");
    assert!(!pair_debug.contains(&pair.refresh_token), "{pair_debug}");
    assert!(pair_debug.contains("<REDACTED>"), "{pair_debug}");
}

#[tokio::test]
async fn rate_limiter_prunes_and_bounds_tracked_buckets() {
    let limiter = RateLimiter::new();
    let start = tokio::time::Instant::now();
    for index in 0..(MAX_TRACKED_BUCKETS + 500) {
        limiter
            .check(&format!("spray:{index}"), 10, start)
            .await
            .expect("sprayed bucket must be tracked");
    }
    assert!(
        limiter.tracked_buckets().await <= MAX_TRACKED_BUCKETS,
        "rate limiter must stay bounded"
    );

    let later = start + StdDuration::from_secs(61);
    limiter
        .check("after-window", 10, later)
        .await
        .expect("check");
    assert!(
        limiter.tracked_buckets().await <= 2,
        "expired buckets must be pruned"
    );
}
