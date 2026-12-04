//! Gate: Jev E1 privacy redaction and offline fallback (CONSTRAINTS.md §2).

use std::sync::Arc;

use serde_json::json;
use sop_core::SopSegment;
use triage_engine::agent::provider::{
    optional_jev_hop, CompletionRequest, CompletionResponse, JevProvider, ProviderChain,
    TriageModelClient,
};
use triage_engine::jev::JEV_REDACTED_FIELDS;
use triage_engine::{
    JevClient, JevConfig, JevPayload, OutboundClientConfig, QuestionType, SlotPresenceFlags,
    TriageError, TriageErrorCode, TriageSlots, TriageStage,
};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

struct FailingClient;

#[async_trait::async_trait]
impl TriageModelClient for FailingClient {
    fn provider_id(&self) -> &'static str {
        "mistral-rs-local"
    }

    async fn complete(
        &self,
        _request: CompletionRequest,
    ) -> Result<CompletionResponse, TriageError> {
        Err(TriageError::new(
            TriageErrorCode::ModelUnavailable,
            "local model is down",
        ))
    }

    async fn health(&self) -> Result<(), TriageError> {
        Err(TriageError::new(
            TriageErrorCode::ModelUnavailable,
            "local model is down",
        ))
    }
}

fn secret_slots() -> TriageSlots {
    TriageSlots {
        segment: Some(SopSegment::Ebis),
        environment: None,
        symptom: Some(
            "ORA-00942 while querying 10.1.2.3 with password=hunter2 at C:\\sop\\secret.docx"
                .to_string(),
        ),
        component: Some("gateway".to_string()),
        has_log_paste: true,
    }
}

#[test]
fn jev_redaction_payload_carries_only_presence_flags() {
    let payload = JevPayload::from_slots(TriageStage::Analyze, &secret_slots());
    payload.validate().expect("payload is valid");
    assert_eq!(payload.question_type, QuestionType::Diagnose);
    assert_eq!(payload.segment, Some(SopSegment::Ebis));
    assert!(payload.slot_presence_flags.symptom);

    let value = serde_json::to_value(&payload).expect("payload json");
    let object = value.as_object().expect("object");
    let mut keys: Vec<&String> = object.keys().collect();
    keys.sort();
    let mut expected: Vec<&str> = JEV_REDACTED_FIELDS.to_vec();
    expected.sort_unstable();
    let actual: Vec<&str> = keys.into_iter().map(String::as_str).collect();
    assert_eq!(actual, expected);

    let serialized = value.to_string();
    for forbidden in ["hunter2", "10.1.2.3", "C:\\sop", "ORA-00942", "secret.docx"] {
        assert!(
            !serialized.contains(forbidden),
            "{forbidden} must never be serializable into a Jev payload"
        );
    }
}

#[test]
fn jev_redaction_rejects_tampered_payloads() {
    let mut payload = JevPayload::from_slots(TriageStage::Interview, &secret_slots());
    payload.question = "Terjemahkan SOP mentah: password=hunter2".to_string();
    assert!(payload.validate().is_err());

    let extra_field = json!({
        "stage": "ANALYZE",
        "slot_presence_flags": {
            "segment": true,
            "environment": false,
            "symptom": true,
            "component": true,
            "has_log_paste": true
        },
        "question_type": "diagnose",
        "segment": "EBIS",
        "schema_version": "jev-slot-state-v1",
        "question": QuestionType::Diagnose.synthetic_question(),
        "raw_sop": "password=hunter2"
    });
    assert!(serde_json::from_value::<JevPayload>(extra_field).is_err());

    let flags = SlotPresenceFlags::from_slots(&secret_slots());
    assert!(flags.segment);
    assert!(flags.symptom);

    // Non-loopback plaintext HTTP must be refused so TYPESAFE_API_KEY cannot travel unencrypted.
    assert!(JevConfig::new("http://api.example.com", "secret", true)
        .validate()
        .is_err());
    assert!(JevConfig::new("https://api.example.com", "secret", true)
        .validate()
        .is_ok());
    assert!(JevConfig::new("http://127.0.0.1:8080", "secret", true)
        .validate()
        .is_ok());
}

#[tokio::test]
async fn jev_redaction_disabled_client_never_calls_out() {
    let server = MockServer::start().await;
    let client = JevClient::new(
        JevConfig::new(server.uri(), "", false),
        &OutboundClientConfig::default(),
    )
    .expect("client");
    let payload = JevPayload::from_slots(TriageStage::Analyze, &secret_slots());
    let error = client.complete(&payload).await.expect_err("disabled");
    assert_eq!(error.code, TriageErrorCode::ModelUnavailable);
    assert_eq!(server.received_requests().await.expect("requests").len(), 0);
}

#[tokio::test]
async fn jev_redaction_wire_body_has_no_raw_state() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/systemone"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "choice": "ANALYZE" })))
        .mount(&server)
        .await;
    let client = JevClient::new(
        JevConfig::new(server.uri(), "test-key", true),
        &OutboundClientConfig::default(),
    )
    .expect("client");
    let payload = JevPayload::from_slots(TriageStage::Analyze, &secret_slots());
    let answer = client.complete(&payload).await.expect("jev answer");
    assert_eq!(answer.content, "ANALYZE");

    let requests = server.received_requests().await.expect("requests");
    assert_eq!(requests.len(), 1);
    assert_eq!(
        requests[0]
            .headers
            .get("authorization")
            .and_then(|value| value.to_str().ok()),
        Some("Bearer test-key")
    );
    let body = String::from_utf8(requests[0].body.clone()).expect("utf8 body");
    for forbidden in ["hunter2", "10.1.2.3", "C:\\sop", "ORA-00942"] {
        assert!(!body.contains(forbidden), "{forbidden} leaked to Jev");
    }
    let parsed: serde_json::Value = serde_json::from_str(&body).expect("body json");
    let input = parsed["input"].as_object().expect("input object");
    let mut keys: Vec<&str> = input.keys().map(String::as_str).collect();
    keys.sort_unstable();
    let mut expected: Vec<&str> = JEV_REDACTED_FIELDS.to_vec();
    expected.sort_unstable();
    assert_eq!(keys, expected);
    assert_eq!(input["slot_presence_flags"]["symptom"], true);
    assert_eq!(input["stage"], "ANALYZE");
    assert_eq!(input["segment"], "EBIS");
}

#[tokio::test]
async fn jev_redaction_e1_flag_controls_the_chain() {
    let server = MockServer::start().await;
    let client = Arc::new(
        JevClient::new(
            JevConfig::new(server.uri(), "test-key", true),
            &OutboundClientConfig::default(),
        )
        .expect("client"),
    );
    let disabled =
        ProviderChain::new(vec![Arc::new(FailingClient)]).with_optional_jev(false, client.clone());
    assert_eq!(disabled.provider_ids(), vec!["mistral-rs-local"]);
    let enabled =
        ProviderChain::new(vec![Arc::new(FailingClient)]).with_optional_jev(true, client.clone());
    assert_eq!(enabled.provider_ids(), vec!["mistral-rs-local", "jev-e1"]);
    assert!(optional_jev_hop(false, client.clone()).is_none());
    let hop = optional_jev_hop(true, client).expect("jev hop");
    assert_eq!(hop.provider_id(), "jev-e1");
}

#[tokio::test]
async fn jev_redaction_chain_exhausts_when_jev_is_down() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/systemone"))
        .respond_with(ResponseTemplate::new(500))
        .mount(&server)
        .await;
    let jev = Arc::new(
        JevClient::new(
            JevConfig::new(server.uri(), "test-key", true),
            &OutboundClientConfig::default(),
        )
        .expect("client"),
    );
    // Local provider answered first: Jev is never needed and the turn still succeeds.
    let chain = ProviderChain::new(vec![
        Arc::new(FailingClient),
        Arc::new(JevProvider::new(jev)),
    ]);
    let error = chain
        .complete(CompletionRequest::new("system", "question"))
        .await
        .expect_err("both hops fail");
    assert_eq!(error.code, TriageErrorCode::ProviderFallbackExhausted);
    let attempts = error
        .details
        .as_ref()
        .and_then(|details| details["attempts"].as_u64())
        .unwrap_or(0);
    assert_eq!(attempts, 2);
}

#[tokio::test]
async fn jev_redaction_score_sends_only_structural_fields_and_respects_disabled() {
    use sop_core::SopSegment;
    use triage_engine::RedactedEvalSummary;

    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/systemone"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "faithfulness_score": 0.97,
            "discipline_ok": true,
            "advisory_only_ok": true,
            "reason": "consistent"
        })))
        .mount(&server)
        .await;

    let summary = RedactedEvalSummary {
        schema_version: 1,
        segment: SopSegment::Ebis,
        message_count: 4,
        had_error: false,
        had_gap: false,
        had_refusal: false,
        had_post_confirm_correction: false,
        citation_count: 2,
        has_advisory_disclaimer: true,
    };

    // Disabled client refuses to call network.
    let disabled = JevClient::new(
        JevConfig::new(server.uri(), "key", false),
        &OutboundClientConfig::default(),
    )
    .expect("disabled");
    assert_eq!(
        disabled.score(&summary).await.expect_err("disabled").code,
        TriageErrorCode::ModelUnavailable
    );

    // Enabled client sends only structural fields (no raw SOP, IP, or secrets).
    let enabled = JevClient::new(
        JevConfig::new(server.uri(), "key", true),
        &OutboundClientConfig::default(),
    )
    .expect("enabled");
    let verdict = enabled.score(&summary).await.expect("score");
    assert_eq!(verdict.faithfulness_score, 0.97);
    let reqs = server.received_requests().await.expect("reqs");
    assert_eq!(reqs.len(), 1);
    let body = String::from_utf8_lossy(&reqs[0].body);
    assert!(body.contains("\"mode\":\"score\""));
    assert!(!body.contains("transcript"));
}
