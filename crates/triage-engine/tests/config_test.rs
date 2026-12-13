use std::collections::BTreeMap;

use triage_engine::error::TriageErrorCode;
use triage_engine::{
    AgentLoopConfig, LockoutConfig, OutboundClientConfig, RateLimitConfig, TriageConfig,
};

const DB_URL: &str = "postgres://triage@127.0.0.1:5432/triage_test";
const JWT_SECRET: &str = "unit-test-jwt-secret-0123456789abcdef";
const ASSETS_ROOT: &str = "/srv/ykztir/assets";

fn base_env() -> BTreeMap<String, String> {
    let mut env = BTreeMap::new();
    env.insert("TRIAGE_DATABASE_URL".to_string(), DB_URL.to_string());
    env.insert("TRIAGE_JWT_SECRET".to_string(), JWT_SECRET.to_string());
    env.insert("TRIAGE_ASSETS_ROOT".to_string(), ASSETS_ROOT.to_string());
    env
}

fn build(env: BTreeMap<String, String>) -> Result<TriageConfig, triage_engine::TriageError> {
    TriageConfig::from_env(move |key: &str| env.get(key).cloned())
}

fn build_with(overrides: &[(&str, &str)]) -> Result<TriageConfig, triage_engine::TriageError> {
    let mut env = base_env();
    for (key, value) in overrides {
        env.insert((*key).to_string(), (*value).to_string());
    }
    build(env)
}

fn build_without(key: &str) -> Result<TriageConfig, triage_engine::TriageError> {
    let mut env = base_env();
    env.remove(key);
    build(env)
}

fn expect_config_error(result: Result<TriageConfig, triage_engine::TriageError>) -> String {
    match result {
        Ok(_) => panic!("configuration unexpectedly accepted"),
        Err(err) => {
            assert_eq!(err.code, TriageErrorCode::ConfigInvalid, "{err}");
            err.message
        }
    }
}

#[test]
fn defaults_are_applied_when_only_required_vars_are_present() {
    let cfg = build_with(&[]).expect("base configuration must be valid");
    assert_eq!(cfg.bind_addr.to_string(), "127.0.0.1:8080");
    assert_eq!(cfg.jwt_issuer, "ykztir-ncx-ai");
    assert_eq!(cfg.jwt_audience, "triage-api");
    assert_eq!(cfg.access_token_ttl_secs, 900);
    assert_eq!(cfg.refresh_token_ttl_secs, 28_800);
    assert_eq!(cfg.sample_ratio, 1.0);
    assert!(cfg.redact_content);
    assert!(!cfg.e1_enabled);
    assert_eq!(cfg.portal_static_dir, None);
    assert_eq!(cfg.agent, AgentLoopConfig::default());
    assert_eq!(cfg.rate_limit, RateLimitConfig::default());
    assert_eq!(cfg.lockout, LockoutConfig::default());
    assert_eq!(cfg.http, OutboundClientConfig::default());
    assert!(cfg.assets_root.is_absolute());
    assert!(cfg.llm_router_enabled);
    assert_eq!(cfg.router_timeout_ms, 8_000);
    assert!(cfg.self_rag_verifier_enabled);
    assert_eq!(cfg.verifier_timeout_ms, 8_000);
    assert_eq!(cfg.tokenizer_path, None);
    let dbg = format!("{cfg:?}");
    assert!(dbg.contains("self_rag_verifier_enabled"));
    assert!(dbg.contains("verifier_timeout_ms"));
}

#[test]
fn database_url_falls_back_to_plain_database_url() {
    let mut env = base_env();
    env.remove("TRIAGE_DATABASE_URL");
    env.insert("DATABASE_URL".to_string(), DB_URL.to_string());
    let cfg = build(env).expect("DATABASE_URL fallback must be accepted");
    assert_eq!(cfg.database_url, DB_URL);
}

#[test]
fn missing_required_variables_are_reported_by_name_without_echoing_values() {
    for key in [
        "TRIAGE_DATABASE_URL",
        "TRIAGE_JWT_SECRET",
        "TRIAGE_ASSETS_ROOT",
    ] {
        let mut env = base_env();
        env.remove(key);
        if key == "TRIAGE_DATABASE_URL" {
            let message = expect_config_error(build(env));
            assert!(message.contains("TRIAGE_DATABASE_URL"), "{message}");
            assert!(message.contains("DATABASE_URL"), "{message}");
        } else {
            let message = build_without(key)
                .err()
                .map(|err| err.message)
                .expect("must fail");
            assert!(message.contains(key), "{message}");
        }
    }
}

#[test]
fn jwt_secret_must_be_long_enough_and_never_echoed() {
    let short = "too-short-secret";
    let err = build_with(&[("TRIAGE_JWT_SECRET", short)]).expect_err("short secret must fail");
    assert_eq!(err.code, TriageErrorCode::ConfigInvalid);
    assert!(err.message.contains("TRIAGE_JWT_SECRET"));
    assert!(
        !err.message.contains(short),
        "error must not echo the secret"
    );

    let padded = "   unit-test-jwt-secret-0123456789abcdef   ";
    let cfg = build_with(&[("TRIAGE_JWT_SECRET", padded)]).expect("padded secret is trimmed");
    assert_eq!(cfg.jwt_secret, "unit-test-jwt-secret-0123456789abcdef");
    assert_eq!(cfg.jwt_secret.trim(), cfg.jwt_secret);
}

#[test]
fn debug_output_redacts_every_secret_bearing_field() {
    let cfg = build_with(&[
        (
            "TRIAGE_DATABASE_URL",
            "postgres://triage:sup3rsecret@127.0.0.1:5432/triage_test",
        ),
        (
            "TRIAGE_OTLP_ENDPOINT",
            "http://langfuse.local:3000/api/public/otel?token=abc123",
        ),
        ("TRIAGE_LANGFUSE_HOST", "http://langfuse.local:3000"),
    ])
    .expect("configuration must be valid");
    let rendered = format!("{cfg:?}");
    assert!(!rendered.contains("sup3rsecret"), "{rendered}");
    assert!(!rendered.contains(JWT_SECRET), "{rendered}");
    assert!(!rendered.contains("abc123"), "{rendered}");
    assert!(!rendered.contains("langfuse.local"), "{rendered}");
    assert!(rendered.contains("<REDACTED>"), "{rendered}");
    assert!(rendered.contains("127.0.0.1:8080"), "{rendered}");
}

#[test]
fn invalid_individual_values_are_rejected() {
    let cases: [(&str, &str); 16] = [
        ("TRIAGE_BIND_ADDR", "not-an-address"),
        ("TRIAGE_DATABASE_URL", "mysql://127.0.0.1/db"),
        ("TRIAGE_ASSETS_ROOT", "relative/assets"),
        ("TRIAGE_PORTAL_STATIC_DIR", "relative/web"),
        ("TRIAGE_SAMPLE_RATIO", "2.0"),
        ("TRIAGE_SAMPLE_RATIO", "NaN"),
        ("TRIAGE_ACCESS_TTL_SECS", "30"),
        ("TRIAGE_ACCESS_TTL_SECS", "3600"),
        ("TRIAGE_REFRESH_TTL_SECS", "60"),
        ("TRIAGE_REFRESH_TTL_SECS", "100000"),
        ("TRIAGE_MAX_STEPS_PER_TURN", "9"),
        ("TRIAGE_WALL_CLOCK_MS", "500"),
        ("TRIAGE_NO_PROGRESS_REPEAT", "1"),
        ("TRIAGE_COMPACTION_RATIO", "0.95"),
        ("TRIAGE_KEEP_RECENT_TURNS", "5"),
        ("TRIAGE_RATE_LIMIT_PER_MINUTE", "0"),
    ];
    for (key, value) in cases {
        let err = build_with(&[(key, value)])
            .err()
            .unwrap_or_else(|| panic!("{key}={value} must be rejected"));
        assert_eq!(
            err.code,
            TriageErrorCode::ConfigInvalid,
            "{key}={value}: {err}"
        );
    }
}

#[test]
fn remaining_agent_and_rate_limit_ranges_are_enforced() {
    for (key, value) in [
        ("TRIAGE_MAX_SESSION_TOKENS", "1000"),
        ("TRIAGE_TOOL_RESULT_STUB_BYTES", "32"),
        ("TRIAGE_MAX_TOOL_RESULT_BYTES", "70000"),
        ("TRIAGE_CONTEXT_WINDOW_TOKENS", "1024"),
        ("TRIAGE_LOGIN_PER_MINUTE", "61"),
        ("TRIAGE_MAX_OPEN_SESSIONS", "1001"),
        ("TRIAGE_MAX_FAILED_LOGINS", "0"),
        ("TRIAGE_LOCKOUT_SECS", "30"),
        ("TRIAGE_OUTBOUND_TIMEOUT_MS", "500"),
        ("TRIAGE_MAX_STEPS_PER_TURN", "abc"),
        ("TRIAGE_SAMPLE_RATIO", "not-a-number"),
        ("TRIAGE_REDACT_CONTENT", "maybe"),
        ("TRIAGE_E1_ENABLED", "perhaps"),
        ("TRIAGE_LLM_ROUTER_ENABLED", "invalid-bool"),
        ("TRIAGE_ROUTER_TIMEOUT_MS", "500"),
        ("TRIAGE_ROUTER_TIMEOUT_MS", "45000"),
        ("TRIAGE_TOKENIZER_PATH", "relative/tokenizer.json"),
    ] {
        let err = build_with(&[(key, value)])
            .err()
            .unwrap_or_else(|| panic!("{key}={value} must be rejected"));
        assert_eq!(
            err.code,
            TriageErrorCode::ConfigInvalid,
            "{key}={value}: {err}"
        );
    }
}

#[test]
fn boolean_flags_accept_common_spellings() {
    for (raw, expected) in [
        ("1", true),
        ("true", true),
        ("YES", true),
        ("on", true),
        ("0", false),
        ("false", false),
        ("No", false),
        ("off", false),
    ] {
        let cfg = build_with(&[("TRIAGE_E1_ENABLED", raw)]).expect("boolean flag must parse");
        assert_eq!(cfg.e1_enabled, expected, "raw={raw}");
    }
    let cfg = build_with(&[("TRIAGE_REDACT_CONTENT", "0")]).expect("flag must parse");
    assert!(!cfg.redact_content);
}

#[test]
fn values_are_trimmed_and_blank_optionals_are_ignored() {
    let cfg = build_with(&[
        ("TRIAGE_BIND_ADDR", "  127.0.0.1:9090  "),
        ("TRIAGE_OTLP_ENDPOINT", "   "),
        ("TRIAGE_PORTAL_STATIC_DIR", ""),
        ("UNRELATED_KEY", "ignored"),
    ])
    .expect("configuration must be valid");
    assert_eq!(cfg.bind_addr.to_string(), "127.0.0.1:9090");
    assert_eq!(cfg.otlp_endpoint, None);
    assert_eq!(cfg.portal_static_dir, None);
}

#[test]
fn otlp_and_langfuse_endpoints_must_be_http_urls() {
    for (key, value) in [
        ("TRIAGE_OTLP_ENDPOINT", "grpc://collector:4317"),
        ("TRIAGE_LANGFUSE_HOST", "langfuse.local:3000"),
    ] {
        let err = build_with(&[(key, value)])
            .err()
            .unwrap_or_else(|| panic!("{key}={value} must be rejected"));
        assert_eq!(err.code, TriageErrorCode::ConfigInvalid, "{key}");
    }
}

#[test]
fn process_env_loader_never_panics() {
    match TriageConfig::from_process_env() {
        Ok(cfg) => cfg
            .validate()
            .expect("reported configuration must validate"),
        Err(err) => assert_eq!(err.code, TriageErrorCode::ConfigInvalid),
    }
}

#[test]
fn nested_sections_reject_out_of_range_values_directly() {
    let agent = AgentLoopConfig {
        max_steps_per_turn: 0,
        ..AgentLoopConfig::default()
    };
    assert_eq!(
        agent.validate().expect_err("steps must be >= 1").code,
        TriageErrorCode::ConfigInvalid
    );

    let rate_unlimited = RateLimitConfig {
        max_open_sessions: 0,
        ..RateLimitConfig::default()
    };
    assert!(rate_unlimited.validate().is_ok());

    let rate = RateLimitConfig {
        max_open_sessions: 1001,
        ..RateLimitConfig::default()
    };
    assert_eq!(
        rate.validate().expect_err("sessions must be <= 1000").code,
        TriageErrorCode::ConfigInvalid
    );

    let lockout = LockoutConfig {
        max_failed_logins: 100,
        ..LockoutConfig::default()
    };
    assert_eq!(
        lockout.validate().expect_err("logins must be <= 20").code,
        TriageErrorCode::ConfigInvalid
    );
}

#[test]
fn e1_flag_accepts_legacy_env_name_and_triage_prefix_wins() {
    let legacy = build_with(&[("E1_ENABLED", "true")]).expect("legacy E1 flag must be honoured");
    assert!(legacy.e1_enabled);

    let both = build_with(&[("E1_ENABLED", "true"), ("TRIAGE_E1_ENABLED", "false")])
        .expect("both keys must parse");
    assert!(!both.e1_enabled, "TRIAGE_E1_ENABLED must take precedence");

    let default_off = build_with(&[]).expect("default must parse");
    assert!(!default_off.e1_enabled);
}

#[test]
fn refresh_ttl_must_exceed_access_ttl() {
    let err = build_with(&[
        ("TRIAGE_ACCESS_TTL_SECS", "900"),
        ("TRIAGE_REFRESH_TTL_SECS", "900"),
    ])
    .expect_err("equal TTLs must be rejected");
    assert_eq!(err.code, TriageErrorCode::ConfigInvalid);
    assert!(
        err.message.contains("refresh_token_ttl_secs"),
        "{}",
        err.message
    );
}

#[test]
fn bare_scheme_and_whitespace_urls_are_rejected() {
    for (key, value) in [
        ("TRIAGE_DATABASE_URL", "postgres://"),
        ("TRIAGE_DATABASE_URL", "postgresql://"),
        ("TRIAGE_DATABASE_URL", "postgres://user name@127.0.0.1/db"),
        ("TRIAGE_OTLP_ENDPOINT", "http://"),
        ("TRIAGE_LANGFUSE_HOST", "https://"),
        ("TRIAGE_LANGFUSE_HOST", "http://lang fuse.local:3000"),
    ] {
        let err = build_with(&[(key, value)])
            .err()
            .unwrap_or_else(|| panic!("{key}={value} must be rejected"));
        assert_eq!(
            err.code,
            TriageErrorCode::ConfigInvalid,
            "{key}={value}: {err}"
        );
    }
}

#[test]
fn graphiti_config_validates_parses_and_redacts_debug() {
    let cfg = build_with(&[
        ("TRIAGE_GRAPHITI_BASE_URL", "http://127.0.0.1:8085"),
        ("TRIAGE_GRAPHITI_API_KEY", "secret-graphiti-bearer-42"),
        ("TRIAGE_GRAPHITI_TIMEOUT_MS", "4500"),
        ("TRIAGE_GRAPHITI_GROUP_ID", "ncx_team-1"),
    ])
    .expect("valid graphiti config");
    assert_eq!(cfg.graphiti.timeout_ms, 4_500);
    assert_eq!(cfg.graphiti.group_id, "ncx_team-1");
    assert!(cfg.graphiti.to_sidecar_config().is_some());

    let dbg = format!("{cfg:?}");
    assert!(!dbg.contains("secret-graphiti-bearer-42"));
    assert!(!dbg.contains("127.0.0.1:8085"));

    for (key, value) in [
        ("TRIAGE_GRAPHITI_BASE_URL", "ftp://127.0.0.1:8085"),
        ("TRIAGE_GRAPHITI_TIMEOUT_MS", "500"),
        ("TRIAGE_GRAPHITI_TIMEOUT_MS", "99999"),
        ("TRIAGE_GRAPHITI_GROUP_ID", "bad group!"),
    ] {
        let err = build_with(&[(key, value)]).expect_err("invalid graphiti setting");
        assert_eq!(err.code, TriageErrorCode::ConfigInvalid);
    }
}

#[test]
fn retrieval_cosine_thresholds_default_none_parse_and_validate_range() {
    let default_cfg = build_with(&[]).expect("default config");
    assert_eq!(default_cfg.min_dense_cosine, None);
    assert_eq!(default_cfg.min_lexical_floor_cosine, None);

    let custom = build_with(&[
        ("TRIAGE_MIN_DENSE_COSINE", "0.38"),
        ("TRIAGE_MIN_LEXICAL_FLOOR_COSINE", "0.30"),
    ])
    .expect("valid cosine overrides");
    assert_eq!(custom.min_dense_cosine, Some(0.38));
    assert_eq!(custom.min_lexical_floor_cosine, Some(0.30));

    let bounds = build_with(&[
        ("TRIAGE_MIN_DENSE_COSINE", "1.0"),
        ("TRIAGE_MIN_LEXICAL_FLOOR_COSINE", "0.0"),
    ])
    .expect("inclusive bounds 0.0..=1.0 with lexical <= dense");
    assert_eq!(bounds.min_dense_cosine, Some(1.0));
    assert_eq!(bounds.min_lexical_floor_cosine, Some(0.0));

    let inverted = build_with(&[
        ("TRIAGE_MIN_DENSE_COSINE", "0.35"),
        ("TRIAGE_MIN_LEXICAL_FLOOR_COSINE", "0.45"),
    ])
    .expect_err("lexical floor > dense must be rejected");
    assert_eq!(inverted.code, TriageErrorCode::ConfigInvalid);

    for (key, value) in [
        ("TRIAGE_MIN_DENSE_COSINE", "-0.01"),
        ("TRIAGE_MIN_DENSE_COSINE", "1.01"),
        ("TRIAGE_MIN_DENSE_COSINE", "NaN"),
        ("TRIAGE_MIN_DENSE_COSINE", "inf"),
        ("TRIAGE_MIN_DENSE_COSINE", "abc"),
        ("TRIAGE_MIN_LEXICAL_FLOOR_COSINE", "-0.5"),
        ("TRIAGE_MIN_LEXICAL_FLOOR_COSINE", "1.5"),
        ("TRIAGE_MIN_LEXICAL_FLOOR_COSINE", "NaN"),
        ("TRIAGE_MIN_LEXICAL_FLOOR_COSINE", "not-a-float"),
    ] {
        let err = build_with(&[(key, value)])
            .err()
            .unwrap_or_else(|| panic!("{key}={value} must be rejected"));
        assert_eq!(
            err.code,
            TriageErrorCode::ConfigInvalid,
            "{key}={value}: {err}"
        );
    }
}
