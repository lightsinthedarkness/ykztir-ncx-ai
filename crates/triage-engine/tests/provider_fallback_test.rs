//! Gate: provider fallback chain (spec §6.6).

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use serde_json::json;
use triage_engine::agent::provider::{
    CompletionRequest, CompletionResponse, JevProvider, LocalModelClient, OpenAiCompatConfig,
    ProviderChain, RigAdapter, TriageModelClient,
};
use triage_engine::{
    AuditEventKind, InMemoryAuditSink, JevClient, JevConfig, OutboundClientConfig, TriageError,
    TriageErrorCode,
};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

struct FailingClient {
    id: &'static str,
    calls: Arc<AtomicUsize>,
}

#[async_trait::async_trait]
impl TriageModelClient for FailingClient {
    fn provider_id(&self) -> &'static str {
        self.id
    }

    async fn complete(
        &self,
        _request: CompletionRequest,
    ) -> Result<CompletionResponse, TriageError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        Err(TriageError::new(
            TriageErrorCode::ModelUnavailable,
            "provider is down",
        ))
    }

    async fn health(&self) -> Result<(), TriageError> {
        Err(TriageError::new(
            TriageErrorCode::ModelUnavailable,
            "provider is down",
        ))
    }
}

struct OkClient {
    id: &'static str,
    content: String,
}

#[async_trait::async_trait]
impl TriageModelClient for OkClient {
    fn provider_id(&self) -> &'static str {
        self.id
    }

    async fn complete(
        &self,
        _request: CompletionRequest,
    ) -> Result<CompletionResponse, TriageError> {
        Ok(CompletionResponse {
            provider_id: self.id.to_string(),
            content: self.content.clone(),
            estimated_tokens: 7,
            fallbacks: Vec::new(),
        })
    }

    async fn health(&self) -> Result<(), TriageError> {
        Ok(())
    }
}

fn local_client(server: &MockServer) -> LocalModelClient {
    LocalModelClient::new(
        OpenAiCompatConfig::new(server.uri(), "local-model"),
        &OutboundClientConfig::default(),
    )
    .expect("local client")
}

#[tokio::test]
async fn provider_chain_reports_fallback_notice_and_audit() {
    let audit = Arc::new(InMemoryAuditSink::new());
    let calls = Arc::new(AtomicUsize::new(0));
    let chain = ProviderChain::new(vec![
        Arc::new(FailingClient {
            id: "mistral-rs-local",
            calls: calls.clone(),
        }),
        Arc::new(OkClient {
            id: "openai-compat-local",
            content: "answered locally".to_string(),
        }),
    ])
    .with_audit(audit.clone());

    let response = chain
        .complete(CompletionRequest::new("system", "question"))
        .await
        .expect("fallback answers");
    assert_eq!(response.provider_id, "openai-compat-local");
    assert_eq!(response.fallbacks.len(), 1);
    assert_eq!(response.fallbacks[0].from, "mistral-rs-local");
    assert_eq!(response.fallbacks[0].to, "openai-compat-local");
    assert_eq!(response.fallbacks[0].reason, "MODEL_UNAVAILABLE");
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert!(audit.contains_kind(AuditEventKind::ProviderFallback).await);
}

#[tokio::test]
async fn provider_chain_exhaustion_is_typed() {
    let chain = ProviderChain::new(vec![
        Arc::new(FailingClient {
            id: "mistral-rs-local",
            calls: Arc::new(AtomicUsize::new(0)),
        }),
        Arc::new(FailingClient {
            id: "openai-compat-local",
            calls: Arc::new(AtomicUsize::new(0)),
        }),
    ]);
    let error = chain
        .complete(CompletionRequest::new("system", "question"))
        .await
        .expect_err("exhausted");
    assert_eq!(error.code, TriageErrorCode::ProviderFallbackExhausted);
    assert_eq!(
        error
            .details
            .as_ref()
            .and_then(|details| details["attempts"].as_u64()),
        Some(2)
    );

    let empty = ProviderChain::new(Vec::new());
    let error = empty
        .complete(CompletionRequest::new("system", "question"))
        .await
        .expect_err("no provider");
    assert_eq!(error.code, TriageErrorCode::ProviderFallbackExhausted);
}

#[tokio::test]
async fn local_client_turns_5xx_into_model_unavailable() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(503))
        .mount(&server)
        .await;
    let error = local_client(&server)
        .complete(CompletionRequest::new("system", "question"))
        .await
        .expect_err("503");
    assert_eq!(error.code, TriageErrorCode::ModelUnavailable);
}

#[tokio::test]
async fn local_client_repairs_invalid_json_exactly_once() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_string("not-json"))
        .mount(&server)
        .await;
    let error = local_client(&server)
        .complete(CompletionRequest::new("system", "question"))
        .await
        .expect_err("invalid json");
    assert_eq!(error.code, TriageErrorCode::ModelUnavailable);
    let requests = server.received_requests().await.expect("requests");
    assert_eq!(requests.len(), 2, "one repair attempt, never a third try");
}

#[tokio::test]
async fn local_client_reads_content_and_usage() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "choices": [{ "message": { "content": "  jawaban lokal  " } }],
            "usage": { "total_tokens": 9 }
        })))
        .mount(&server)
        .await;
    let response = local_client(&server)
        .complete(CompletionRequest::new("system", "question"))
        .await
        .expect("answer");
    assert_eq!(response.content, "jawaban lokal");
    assert_eq!(response.estimated_tokens, 9);
    assert_eq!(response.provider_id, "openai-compat-local");
}

#[tokio::test]
async fn rig_adapter_normalises_the_prompt_and_delegates() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "choices": [{ "message": { "content": "jawaban rig" } }]
        })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/health"))
        .respond_with(ResponseTemplate::new(200))
        .mount(&server)
        .await;

    let adapter = RigAdapter::new(local_client(&server));
    adapter.health().await.expect("healthy");
    let response = adapter
        .complete(CompletionRequest::new("system prompt", "question"))
        .await
        .expect("answer");
    assert_eq!(response.provider_id, "mistral-rs-local");
    assert_eq!(response.content, "jawaban rig");

    let rig = RigAdapter::build_rig_request(&CompletionRequest::new("system prompt", "question"));
    assert_eq!(rig.chat_history.len(), 2, "preamble plus prompt");
    let normalized = RigAdapter::from_rig_request(&rig, 64, 0.0).expect("normalized");
    assert_eq!(normalized.system, "system prompt");
    assert_eq!(normalized.messages.len(), 1);
    assert_eq!(normalized.messages[0].content, "question");
    assert_eq!(normalized.max_tokens, 64);

    let empty = CompletionRequest {
        system: "system".to_string(),
        messages: Vec::new(),
        max_tokens: 8,
        temperature: 0.0,
    };
    let rig = RigAdapter::build_rig_request(&empty);
    assert!(RigAdapter::from_rig_request(&rig, 8, 0.0).is_err());
}

#[tokio::test]
async fn disabled_jev_is_never_called() {
    let jev_server = MockServer::start().await;
    let jev = Arc::new(
        JevClient::new(
            JevConfig::new(jev_server.uri(), "", false),
            &OutboundClientConfig::default(),
        )
        .expect("jev client"),
    );
    let chain = ProviderChain::new(vec![
        Arc::new(OkClient {
            id: "mistral-rs-local",
            content: "primary answers".to_string(),
        }),
        Arc::new(JevProvider::new(jev)),
    ]);
    let response = chain
        .complete(CompletionRequest::new("system", "question"))
        .await
        .expect("answer");
    assert_eq!(response.provider_id, "mistral-rs-local");
    assert_eq!(
        jev_server
            .received_requests()
            .await
            .expect("requests")
            .len(),
        0
    );
}
