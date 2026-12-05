//! Gate: telemetry redaction and offline-safe initialization (spec §10).

use triage_engine::telemetry::{
    db_query_attributes, init_telemetry, is_forbidden_attribute, sanitized_attributes,
    TelemetryConfig, MAX_ATTRIBUTE_BYTES,
};

#[test]
fn telemetry_config_rejects_invalid_values() {
    let mut config = TelemetryConfig::default();
    assert!(config.validate().is_ok());

    config.sample_ratio = 1.5;
    assert!(config.validate().is_err());
    config.sample_ratio = f32::NAN;
    assert!(config.validate().is_err());
    config.sample_ratio = 0.25;
    config.service_name = " spaced ".to_string();
    assert!(config.validate().is_err());
    config.service_name = "triage-engine".to_string();
    config.otlp_endpoint = Some("ftp://collector".to_string());
    assert!(config.validate().is_err());
    config.otlp_endpoint = Some("https://collector.example".to_string());
    assert!(config.validate().is_ok());
}

#[test]
fn telemetry_redaction_no_endpoint_is_a_noop() {
    let guard = init_telemetry(&TelemetryConfig::default()).expect("offline init");
    assert!(!guard.is_active());
}

#[test]
fn telemetry_redaction_endpoint_builds_the_offline_exporter() {
    let config = TelemetryConfig {
        otlp_endpoint: Some("http://127.0.0.1:4318".to_string()),
        ..TelemetryConfig::default()
    };
    let guard = init_telemetry(&config).expect("exporter builds without sending");
    assert!(guard.is_active());
}

#[test]
fn telemetry_redaction_drops_forbidden_keys_and_scrubs_values() {
    for key in [
        "authorization",
        "Cookie",
        "db_password",
        "refresh_token",
        "api_key",
        "private_key",
        "endpoint_url",
        "log_paste",
        "prompt",
        "chat",
    ] {
        assert!(is_forbidden_attribute(key), "{key} must be forbidden");
    }
    assert!(!is_forbidden_attribute("session_id"));
    assert!(!is_forbidden_attribute("db.query"));

    let attributes = sanitized_attributes(vec![
        ("session_id".to_string(), "abc".to_string()),
        (
            "authorization".to_string(),
            "Bearer SUPERSECRET".to_string(),
        ),
        ("password".to_string(), "hunter2".to_string()),
        ("note".to_string(), "password=hunter2".to_string()),
        ("long".to_string(), "x".repeat(MAX_ATTRIBUTE_BYTES + 100)),
    ]);
    let keys: Vec<&str> = attributes.iter().map(|(key, _)| key.as_str()).collect();
    assert!(!keys.contains(&"authorization"));
    assert!(!keys.contains(&"password"));
    for (_, value) in &attributes {
        assert!(!value.contains("SUPERSECRET"));
        assert!(!value.contains("hunter2"));
        assert!(value.len() <= MAX_ATTRIBUTE_BYTES);
    }
}

#[test]
fn telemetry_redaction_db_query_keeps_only_the_statement_name() {
    let attributes = db_query_attributes("select_sop_documents");
    assert_eq!(attributes.len(), 1);
    assert_eq!(attributes[0].0, "statement_name");
    assert_eq!(attributes[0].1, "select_sop_documents");
}

#[test]
fn telemetry_redaction_allows_numeric_genai_usage_while_dropping_secret_prompt_and_token_keys() {
    use opentelemetry::trace::{Span, TraceContextExt, Tracer, TracerProvider};
    use triage_engine::telemetry::{
        llm_completion_attributes, retrieval_span_attributes, router_span_attributes,
    };
    use triage_engine::TokenUsage;

    // Exact numeric GenAI usage keys are allowed, while raw prompt/token keys remain forbidden.
    for allowed in [
        "gen_ai.usage.prompt_tokens",
        "gen_ai.usage.completion_tokens",
        "gen_ai.usage.total_tokens",
    ] {
        assert!(
            !is_forbidden_attribute(allowed),
            "{allowed} must be allowed"
        );
    }
    for blocked in [
        "gen_ai.prompt",
        "prompt",
        "token",
        "access_token",
        "refresh_token",
        "gen_ai.usage.prompt_tokens_raw",
    ] {
        assert!(
            is_forbidden_attribute(blocked),
            "{blocked} must stay forbidden"
        );
    }

    let llm_attrs = llm_completion_attributes(
        "mistral-rs-local",
        Some(TokenUsage {
            prompt_tokens: 120,
            completion_tokens: 45,
            total_tokens: 165,
        }),
        Some(320),
        980,
        2,
    );
    assert!(llm_attrs
        .iter()
        .any(|(k, v)| k == "gen_ai.usage.prompt_tokens" && v == "120"));
    assert!(llm_attrs
        .iter()
        .any(|(k, v)| k == "gen_ai.usage.completion_tokens" && v == "45"));
    assert!(llm_attrs
        .iter()
        .any(|(k, v)| k == "gen_ai.usage.total_tokens" && v == "165"));
    assert!(llm_attrs
        .iter()
        .any(|(k, v)| k == "llm.ttft_ms" && v == "320"));

    let router_attrs = router_span_attributes("INTERVIEW", None, 12);
    assert!(router_attrs
        .iter()
        .any(|(k, v)| k == "router.stage" && v == "INTERVIEW"));
    let ret_attrs = retrieval_span_attributes("matched", 3, 28);
    assert!(ret_attrs
        .iter()
        .any(|(k, v)| k == "retrieval.hits" && v == "3"));

    let err_attrs =
        triage_engine::telemetry::span_error_attributes("MODEL_UNAVAILABLE password=hunter2", 77);
    assert!(err_attrs
        .iter()
        .any(|(k, v)| k == "error.duration_ms" && v == "77"));
    assert!(err_attrs.iter().all(|(_, v)| !v.contains("hunter2")));

    let ver_attrs =
        triage_engine::telemetry::verifier_span_attributes(true, false, false, false, 0, 140);
    assert!(ver_attrs
        .iter()
        .any(|(k, v)| k == "verifier.grounded" && v == "true"));
    assert!(ver_attrs
        .iter()
        .any(|(k, v)| k == "verifier.duration_ms" && v == "140"));

    // Parent-child trace context propagation from clean Context::new() produces matching trace_id.
    let provider = opentelemetry_sdk::trace::SdkTracerProvider::builder().build();
    let tracer = provider.tracer("triage-engine-test");
    let parent = tracer.start("triage.turn");
    let parent_trace_id = parent.span_context().trace_id();
    let parent_cx =
        opentelemetry::Context::new().with_remote_span_context(parent.span_context().clone());
    let child = tracer.start_with_context("llm.completion", &parent_cx);
    assert_eq!(child.span_context().trace_id(), parent_trace_id);
    assert_ne!(
        child.span_context().span_id(),
        parent.span_context().span_id()
    );
}
