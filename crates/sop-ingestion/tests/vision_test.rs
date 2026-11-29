use sop_core::{CaptionStatus, SopIngestionErrorCode, REDACTED_SECRET};
use sop_ingestion::vision::{
    NoopVisionCaptioner, OpenAiCompatibleVisionCaptioner, VisionCaptioner, VisionConfig,
};
use sop_test_support::make_valid_png_bytes;
use wiremock::matchers::{body_partial_json, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

#[tokio::test]
async fn noop_captioner_returns_noop_status() {
    let cap = NoopVisionCaptioner;
    let png = make_valid_png_bytes(1, 2, 3);
    let res = cap.caption_image(&png, "image/png", "Step 1").await;
    assert_eq!(res.status, CaptionStatus::Noop);
    assert!(!res.caption.is_empty());
}

#[tokio::test]
async fn blocks_disallowed_schemes_public_ips_ipv4_mapped_imds_and_unspecified() {
    let blocked_urls = [
        "file:///etc/passwd",
        "ftp://127.0.0.1:8000/v1/chat/completions",
        "http://8.8.8.8:8000/v1/chat/completions",
        "http://1.1.1.1:8000/v1/chat/completions",
        "http://[::ffff:8.8.8.8]:8000/v1/chat/completions",
        "http://169.254.169.254/latest/meta-data/",
        "http://[::ffff:169.254.169.254]/latest/meta-data/",
        "http://[fe80::1]:8000/v1/chat/completions",
        "http://0.0.0.0:8000/v1/chat/completions",
        "http://[::]:8000/v1/chat/completions",
    ];

    for url in blocked_urls {
        let mut cfg = VisionConfig::local_default(url, "qwen2.5-vl");
        // Even if someone tries to put IMDS or public IP into allowed_hosts, it MUST remain blocked.
        cfg.allowed_hosts = vec!["169.254.169.254".to_string(), "8.8.8.8".to_string()];
        let err = OpenAiCompatibleVisionCaptioner::try_new(cfg)
            .await
            .err()
            .unwrap_or_else(|| panic!("must block URL: {url}"));
        assert_eq!(
            err.code,
            SopIngestionErrorCode::VisionHostBlocked,
            "expected VisionHostBlocked for {url}, got {}",
            err
        );
    }
}

#[tokio::test]
async fn allowed_hosts_enforces_exact_match_and_rejects_wildcards() {
    let mut bad_wildcard =
        VisionConfig::local_default("http://127.0.0.1:8000/v1/chat/completions", "qwen2.5-vl");
    bad_wildcard.allowed_hosts = vec!["*.internal".to_string()];
    let err = OpenAiCompatibleVisionCaptioner::try_new(bad_wildcard)
        .await
        .err()
        .expect("wildcard in allowed_hosts must be rejected");
    assert_eq!(err.code, SopIngestionErrorCode::VisionHostBlocked);

    let mut unlisted =
        VisionConfig::local_default("http://127.0.0.1:8000/v1/chat/completions", "qwen2.5-vl");
    unlisted.allowed_hosts = vec!["10.0.0.5".to_string()];
    let err2 = OpenAiCompatibleVisionCaptioner::try_new(unlisted)
        .await
        .err()
        .expect("host not in non-empty allowed_hosts must be blocked");
    assert_eq!(err2.code, SopIngestionErrorCode::VisionHostBlocked);
}

#[tokio::test]
async fn sends_max_tokens_300_scrubs_secrets_and_caps_output_length() {
    let server = MockServer::start().await;
    let long_tail = "x".repeat(2500);
    let body = serde_json::json!({
        "choices": [{
            "message": {
                "content": format!("Terminal shows keytool -storepass TopSecret99 {long_tail}")
            }
        }]
    });

    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .and(body_partial_json(serde_json::json!({ "max_tokens": 300 })))
        .respond_with(ResponseTemplate::new(200).set_body_json(body))
        .expect(1)
        .mount(&server)
        .await;

    let url = format!("{}/v1/chat/completions", server.uri());
    let cfg = VisionConfig::local_default(url, "qwen2.5-vl");
    let cap = OpenAiCompatibleVisionCaptioner::try_new(cfg)
        .await
        .expect("valid loopback endpoint");
    let png = make_valid_png_bytes(5, 6, 7);

    let res = cap.caption_image(&png, "image/png", "Before changes").await;
    assert_eq!(res.status, CaptionStatus::Ok);
    assert!(!res.caption.contains("TopSecret99"));
    assert!(res.caption.contains(REDACTED_SECRET));
    assert!(
        res.caption.chars().count() <= 2000,
        "caption must be capped at <= 2000 chars"
    );
}

#[tokio::test]
async fn does_not_follow_http_redirects() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(
            ResponseTemplate::new(302).insert_header("location", "http://169.254.169.254/"),
        )
        .expect(1)
        .mount(&server)
        .await;

    let cfg = VisionConfig::local_default(
        format!("{}/v1/chat/completions", server.uri()),
        "qwen2.5-vl",
    );
    let cap = OpenAiCompatibleVisionCaptioner::try_new(cfg)
        .await
        .expect("init");
    let res = cap
        .caption_image(&make_valid_png_bytes(1, 1, 1), "image/png", "")
        .await;
    assert_eq!(res.status, CaptionStatus::Failed);
}

#[tokio::test]
async fn retries_once_on_5xx_but_never_retries_on_4xx() {
    // 1. 500 -> 200 succeeds on retry (2 requests total)
    let srv_5xx = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(ResponseTemplate::new(503))
        .up_to_n_times(1)
        .expect(1)
        .mount(&srv_5xx)
        .await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "choices": [{ "message": { "content": "Recovered after 503" } }]
        })))
        .expect(1)
        .mount(&srv_5xx)
        .await;

    let cap5 = OpenAiCompatibleVisionCaptioner::try_new(VisionConfig::local_default(
        format!("{}/v1/chat/completions", srv_5xx.uri()),
        "qwen2.5-vl",
    ))
    .await
    .expect("init 5xx");
    let r5 = cap5
        .caption_image(&make_valid_png_bytes(2, 2, 2), "image/png", "")
        .await;
    assert_eq!(r5.status, CaptionStatus::Ok);
    assert_eq!(r5.caption, "Recovered after 503");

    // 2. 401 -> no retry (exactly 1 request)
    let srv_4xx = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(ResponseTemplate::new(401))
        .expect(1)
        .mount(&srv_4xx)
        .await;

    let cap4 = OpenAiCompatibleVisionCaptioner::try_new(VisionConfig::local_default(
        format!("{}/v1/chat/completions", srv_4xx.uri()),
        "qwen2.5-vl",
    ))
    .await
    .expect("init 4xx");
    let r4 = cap4
        .caption_image(&make_valid_png_bytes(3, 3, 3), "image/png", "")
        .await;
    assert_eq!(r4.status, CaptionStatus::Failed);
}

#[tokio::test]
async fn treats_empty_200_as_failed_and_trips_circuit_breaker_after_3_failures() {
    let server = MockServer::start().await;
    // Empty 200 response should count as failure and NOT be retried (3 calls for 3 images; 4th short-circuits!)
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "choices": [{ "message": { "content": "   " } }]
        })))
        .expect(3)
        .mount(&server)
        .await;

    let cfg = VisionConfig::local_default(
        format!("{}/v1/chat/completions", server.uri()),
        "qwen2.5-vl",
    );
    let cap = OpenAiCompatibleVisionCaptioner::try_new(cfg)
        .await
        .expect("init cb");
    let png = make_valid_png_bytes(4, 4, 4);

    for _ in 0..4 {
        let r = cap.caption_image(&png, "image/png", "").await;
        assert_eq!(r.status, CaptionStatus::Failed);
    }
    // wiremock verifies exact count == 3 on drop, proving 4th call was short-circuited!
}

#[tokio::test]
async fn pins_dns_for_localhost_honors_allowed_hosts_allow_and_resets_circuit_breaker() {
    let server = MockServer::start().await;
    let port = server.address().port();
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "choices": [{ "message": { "content": "Localhost pinned caption" } }]
        })))
        .expect(1)
        .mount(&server)
        .await;

    let mut cfg = VisionConfig::local_default(
        format!("http://localhost:{port}/v1/chat/completions"),
        "qwen2.5-vl",
    );
    cfg.allowed_hosts = vec!["localhost".to_string()];
    let cap = OpenAiCompatibleVisionCaptioner::try_new(cfg)
        .await
        .expect("localhost hostname DNS resolution + allowed_hosts allow must succeed");
    let res = cap
        .caption_image(&make_valid_png_bytes(8, 8, 8), "image/png", "DNS test")
        .await;
    assert_eq!(res.status, CaptionStatus::Ok);
    assert_eq!(res.caption, "Localhost pinned caption");
    cap.reset_circuit_breaker();
}
