use triage_engine::error::TriageErrorCode;
use triage_engine::http_client::{
    build_outbound_client, read_bounded_body, OutboundClientConfig, DEFAULT_OUTBOUND_TIMEOUT_MS,
    MAX_OUTBOUND_TIMEOUT_MS, MIN_OUTBOUND_TIMEOUT_MS,
};
use triage_engine::OutboundClientConfig as ReExportedConfig;
use wiremock::matchers::method;
use wiremock::{Mock, MockServer, ResponseTemplate};

#[test]
fn defaults_are_within_the_documented_range() {
    let cfg = OutboundClientConfig::default();
    assert_eq!(cfg.timeout_ms, DEFAULT_OUTBOUND_TIMEOUT_MS);
    assert_eq!(cfg, ReExportedConfig::default());
    assert!(cfg.validate().is_ok());
    assert!(MIN_OUTBOUND_TIMEOUT_MS <= cfg.timeout_ms);
    assert!(cfg.timeout_ms <= MAX_OUTBOUND_TIMEOUT_MS);
}

#[test]
fn invalid_timeouts_and_user_agents_are_rejected() {
    for timeout_ms in [MIN_OUTBOUND_TIMEOUT_MS - 1, MAX_OUTBOUND_TIMEOUT_MS + 1] {
        let cfg = OutboundClientConfig {
            timeout_ms,
            ..OutboundClientConfig::default()
        };
        let err = cfg.validate().expect_err("timeout must be rejected");
        assert_eq!(err.code, TriageErrorCode::ConfigInvalid);
    }

    for user_agent in [
        String::new(),
        "   ".to_string(),
        " padded-agent".to_string(),
        "a".repeat(201),
        "bad\nagent".to_string(),
        "über-agent".to_string(),
    ] {
        let cfg = OutboundClientConfig {
            user_agent,
            ..OutboundClientConfig::default()
        };
        let err = cfg.validate().expect_err("user agent must be rejected");
        assert_eq!(err.code, TriageErrorCode::ConfigInvalid);
    }
}

#[tokio::test]
async fn client_builds_for_valid_config_and_fails_for_invalid_config() {
    let client = build_outbound_client(&OutboundClientConfig::default())
        .expect("valid config must build a client");
    drop(client);

    let invalid = OutboundClientConfig {
        timeout_ms: 1,
        ..OutboundClientConfig::default()
    };
    let err = build_outbound_client(&invalid).expect_err("invalid config must not build");
    assert_eq!(err.code, TriageErrorCode::ConfigInvalid);
}

#[test]
fn outbound_client_source_keeps_proxy_and_redirect_hardening() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("src")
        .join("http_client.rs");
    let source = std::fs::read_to_string(&path).expect("http_client.rs must exist");
    let compact: String = source.chars().filter(|c| !c.is_whitespace()).collect();
    assert!(
        compact.contains(".no_proxy()"),
        "outbound client must disable proxy detection"
    );
    assert!(
        compact.contains("redirect(reqwest::redirect::Policy::none())"),
        "outbound client must refuse redirects"
    );
    assert!(
        !compact.contains("danger_accept_invalid_certs(true)"),
        "outbound client must never accept invalid certificates"
    );
    assert!(
        !compact.contains("cookie_store(true)"),
        "outbound client must never persist cookies"
    );
}

#[tokio::test]
async fn bounded_body_read_rejects_an_oversized_reply() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200).set_body_string("x".repeat(1_024)))
        .mount(&server)
        .await;
    let client = build_outbound_client(&OutboundClientConfig::default()).expect("client");
    let mut response = client.get(server.uri()).send().await.expect("response");
    let error = read_bounded_body(&mut response, 128)
        .await
        .expect_err("body must be rejected");
    assert_eq!(error.code, TriageErrorCode::PayloadTooLarge);
}

#[tokio::test]
async fn bounded_body_read_returns_a_small_reply_intact() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200).set_body_string("small body"))
        .mount(&server)
        .await;
    let client = build_outbound_client(&OutboundClientConfig::default()).expect("client");
    let mut response = client.get(server.uri()).send().await.expect("response");
    let body = read_bounded_body(&mut response, 128).await.expect("body");
    assert_eq!(body, b"small body");
}
