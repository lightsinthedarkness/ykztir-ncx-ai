use std::num::NonZeroU32;

use chrono::{TimeZone, Utc};
use triage_engine::{ErrorEnvelope, HealthResponse, IngestRegisterRequest};

fn doc_version() -> NonZeroU32 {
    NonZeroU32::new(2).expect("doc_version must be non-zero")
}

fn sample_ingest() -> sop_core::IngestResult {
    sop_core::IngestResult {
        metadata: sop_core::SopMetadata {
            doc_id: "ebis-sop-https-docx-abc123".to_string(),
            source_filename: "SOP Config HTTPS Ebis.docx".to_string(),
            source_file_sha256: "0".repeat(64),
            segment: sop_core::SopSegment::Ebis,
            source_type: sop_core::SourceType::Sop,
            doc_version: doc_version(),
            is_active: true,
            valid_from: Utc
                .with_ymd_and_hms(2026, 11, 30, 1, 2, 3)
                .single()
                .expect("valid timestamp"),
            valid_until: None,
            role_acl: vec!["user_kantor".to_string(), "admin_sop".to_string()],
        },
        chunks: Vec::new(),
        assets: Vec::new(),
    }
}

#[test]
fn health_response_reports_ok_and_crate_version() {
    let health = HealthResponse::ok();
    assert_eq!(health.status, "ok");
    assert_eq!(health.version, env!("CARGO_PKG_VERSION"));
    let json = serde_json::to_value(&health).expect("health must serialize");
    assert_eq!(json["status"], "ok");
}

#[test]
fn ingest_register_request_round_trips_and_defaults_rollback_to_false() {
    let request = IngestRegisterRequest {
        ingest: sample_ingest(),
        allow_version_rollback: false,
    };
    let json = serde_json::to_value(&request).expect("request must serialize");
    assert_eq!(
        json["ingest"]["metadata"]["doc_id"],
        "ebis-sop-https-docx-abc123"
    );
    assert_eq!(json["allow_version_rollback"], false);

    let round: IngestRegisterRequest = serde_json::from_value(json).expect("must deserialize");
    assert_eq!(round.ingest.metadata.doc_id, request.ingest.metadata.doc_id);
    assert_eq!(
        round.ingest.metadata.doc_version,
        request.ingest.metadata.doc_version
    );
    assert_eq!(round.allow_version_rollback, request.allow_version_rollback);

    let minimal: IngestRegisterRequest =
        serde_json::from_value(serde_json::json!({"ingest": sample_ingest()}))
            .expect("allow_version_rollback must default");
    assert!(!minimal.allow_version_rollback);
}

#[test]
fn ingest_register_request_rejects_unknown_and_missing_fields() {
    let with_unknown = serde_json::json!({
        "ingest": sample_ingest(),
        "allow_version_rollback": true,
        "stage": "VERDICT"
    });
    let err = serde_json::from_value::<IngestRegisterRequest>(with_unknown)
        .expect_err("unknown fields must be rejected so a client cannot inject stage");
    assert!(err.to_string().contains("unknown field"), "{err}");

    let missing = serde_json::json!({"allow_version_rollback": false});
    assert!(serde_json::from_value::<IngestRegisterRequest>(missing).is_err());
}

#[test]
fn error_envelope_round_trips() {
    let json = serde_json::json!({
        "error": {
            "code": "STAGE_CONFLICT",
            "message": "turn already in flight",
            "request_id": "req-42",
            "details": {"reason": "TURN_IN_FLIGHT"}
        }
    });
    let envelope: ErrorEnvelope = serde_json::from_value(json.clone()).expect("must deserialize");
    assert_eq!(envelope.error.message, "turn already in flight");
    assert_eq!(serde_json::to_value(&envelope).expect("serialize"), json);
}

#[test]
fn auth_migration_ships_users_and_refresh_tokens() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("migrations")
        .join("0001_auth.sql");
    let sql = std::fs::read_to_string(&path).expect("0001_auth.sql must exist");
    for needle in [
        "CREATE TABLE users",
        "CREATE TABLE refresh_tokens",
        "users_username_lower_idx",
        "refresh_tokens_user_idx",
        "CHECK (role IN ('user_kantor','admin_sop'))",
    ] {
        assert!(sql.contains(needle), "migration must contain {needle}");
    }
    let lowered = sql.to_lowercase();
    for forbidden in ["oracle", "sqlplus", "sibyl"] {
        assert!(
            !lowered.contains(forbidden),
            "migration must not reference {forbidden}"
        );
    }
}
