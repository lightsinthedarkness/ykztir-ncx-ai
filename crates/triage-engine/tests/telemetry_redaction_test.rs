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
