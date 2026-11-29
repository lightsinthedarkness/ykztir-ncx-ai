use axum::response::IntoResponse;
use schemars::schema_for;
use triage_engine::{
    AgentLoopConfig, ErrorBody, ErrorEnvelope, HealthResponse, IngestRegisterRequest,
    LockoutConfig, OutboundClientConfig, RateLimitConfig, TriageError, TriageErrorCode,
};

const EXPECTED_STATUS: [(TriageErrorCode, u16); 33] = [
    (TriageErrorCode::InvalidArgument, 400),
    (TriageErrorCode::InvalidCredentials, 401),
    (TriageErrorCode::Unauthorized, 401),
    (TriageErrorCode::InvalidRefreshToken, 401),
    (TriageErrorCode::RefreshReuseDetected, 401),
    (TriageErrorCode::Forbidden, 403),
    (TriageErrorCode::SessionNotFound, 404),
    (TriageErrorCode::DocumentNotFound, 404),
    (TriageErrorCode::AssetNotFound, 404),
    (TriageErrorCode::GapNotFound, 404),
    (TriageErrorCode::AssetStorageUnsupported, 404),
    (TriageErrorCode::StageConflict, 409),
    (TriageErrorCode::StaleVersionRejected, 409),
    (TriageErrorCode::SchemaMismatch, 409),
    (TriageErrorCode::ReviewConflict, 409),
    (TriageErrorCode::PayloadTooLarge, 413),
    (TriageErrorCode::SlotIncomplete, 422),
    (TriageErrorCode::StageStalled, 422),
    (TriageErrorCode::LoopBudgetExhausted, 422),
    (TriageErrorCode::NoProgress, 422),
    (TriageErrorCode::SessionTokenBudgetExhausted, 422),
    (TriageErrorCode::AccountLocked, 423),
    (TriageErrorCode::SessionLimit, 429),
    (TriageErrorCode::RateLimited, 429),
    (TriageErrorCode::Internal, 500),
    (TriageErrorCode::AuditChainBroken, 500),
    (TriageErrorCode::ConfigInvalid, 500),
    (TriageErrorCode::ToolNotAllowed, 502),
    (TriageErrorCode::ToolValidationFailed, 502),
    (TriageErrorCode::DependencyUnavailable, 503),
    (TriageErrorCode::ModelUnavailable, 503),
    (TriageErrorCode::ProviderFallbackExhausted, 503),
    (TriageErrorCode::TurnTimeout, 504),
];

#[test]
fn every_code_has_exactly_one_http_status_from_spec_section_11() {
    assert_eq!(
        EXPECTED_STATUS.len(),
        TriageErrorCode::ALL.len(),
        "EXPECTED_STATUS must cover every TriageErrorCode"
    );
    for (code, status) in EXPECTED_STATUS {
        assert_eq!(
            code.http_status().as_u16(),
            status,
            "code {code} status mismatch"
        );
    }
}

#[test]
fn every_code_is_a_screaming_snake_case_wire_string() {
    for code in TriageErrorCode::ALL {
        let name = code.as_str();
        assert_eq!(
            format!("{code}"),
            name,
            "Display must match as_str for {name}"
        );
        assert!(
            name.chars()
                .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_'),
            "{name} must be SCREAMING_SNAKE_CASE"
        );
        let json = serde_json::to_string(&code).expect("code must serialize");
        assert_eq!(json, format!("\"{name}\""));
        let back: TriageErrorCode = serde_json::from_str(&json).expect("code must deserialize");
        assert_eq!(back, code);
    }
}

#[test]
fn error_codes_are_unique_in_the_all_table() {
    let mut seen = std::collections::BTreeSet::new();
    for code in TriageErrorCode::ALL {
        assert!(
            seen.insert(code.as_str()),
            "duplicate code {}",
            code.as_str()
        );
    }
}

#[test]
fn into_response_uses_the_single_status_mapping() {
    for (code, status) in EXPECTED_STATUS {
        let response = TriageError::new(code, "validation failed").into_response();
        assert_eq!(response.status().as_u16(), status, "code {code}");
    }
}

#[test]
fn error_envelope_omits_empty_optional_fields() {
    let plain = TriageError::new(TriageErrorCode::Forbidden, "not allowed");
    let envelope = ErrorEnvelope::from(&plain);
    assert_eq!(envelope.error.code, TriageErrorCode::Forbidden);
    assert_eq!(envelope.error.request_id, None);
    assert_eq!(envelope.error.details, None);
    let json = serde_json::to_value(&envelope).expect("envelope must serialize");
    assert!(json["error"].get("request_id").is_none());
    assert!(json["error"].get("details").is_none());

    let detailed = plain
        .with_request_id("req-1")
        .with_details(serde_json::json!({"reason": "TURN_IN_FLIGHT"}));
    let json = serde_json::to_value(ErrorEnvelope::from(&detailed)).expect("serialize");
    assert_eq!(json["error"]["request_id"], "req-1");
    assert_eq!(json["error"]["details"]["reason"], "TURN_IN_FLIGHT");
    let round: ErrorEnvelope = serde_json::from_value(json).expect("envelope must deserialize");
    assert_eq!(round.error.code, TriageErrorCode::Forbidden);
}

#[test]
fn triage_error_exposes_status_helper_and_composes() {
    let err = TriageError::new(TriageErrorCode::TurnTimeout, "turn exceeded 60s")
        .with_request_id("req-9");
    assert_eq!(err.status().as_u16(), 504);
    assert_eq!(err.code, TriageErrorCode::TurnTimeout);
    assert_eq!(err.request_id.as_deref(), Some("req-9"));
    assert!(format!("{err}").contains("TURN_TIMEOUT"));
}

#[test]
fn every_public_dto_generates_a_json_schema() {
    for schema in [
        serde_json::to_value(schema_for!(IngestRegisterRequest)).expect("schema"),
        serde_json::to_value(schema_for!(ErrorEnvelope)).expect("schema"),
        serde_json::to_value(schema_for!(ErrorBody)).expect("schema"),
        serde_json::to_value(schema_for!(HealthResponse)).expect("schema"),
        serde_json::to_value(schema_for!(AgentLoopConfig)).expect("schema"),
        serde_json::to_value(schema_for!(RateLimitConfig)).expect("schema"),
        serde_json::to_value(schema_for!(LockoutConfig)).expect("schema"),
        serde_json::to_value(schema_for!(OutboundClientConfig)).expect("schema"),
    ] {
        assert!(schema.is_object(), "schema must be a JSON object");
        assert!(
            schema.get("properties").is_some(),
            "schema must describe properties"
        );
    }
    let code_schema = serde_json::to_value(schema_for!(TriageErrorCode)).expect("schema");
    assert!(
        code_schema.get("enum").is_some(),
        "code enum schema must list variants"
    );
}
