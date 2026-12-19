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
            usage: None,
            fallbacks: Vec::new(),
            timings: None,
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
        tools: Vec::new(),
        response_format: None,
        enable_thinking: None,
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

#[tokio::test]
async fn provider_chain_streams_with_pre_first_chunk_failover_and_rig_preserves_provider_id() {
    let failing = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(ResponseTemplate::new(503))
        .mount(&failing)
        .await;

    let backup = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(ResponseTemplate::new(200).set_body_string(
            "data: {\"choices\":[{\"delta\":{\"content\":\"Fallback stream ok\"}}]}\n\ndata: [DONE]\n\n",
        ))
        .mount(&backup)
        .await;

    let audit = Arc::new(InMemoryAuditSink::new());
    let primary_rig = Arc::new(RigAdapter::new(local_client(&failing)));
    let secondary = Arc::new(local_client(&backup));
    let chain = ProviderChain::new(vec![primary_rig, secondary]).with_audit(audit.clone());

    let mut stream =
        TriageModelClient::complete_stream(&chain, CompletionRequest::new("system", "question"))
            .await
            .expect("fallback stream opens");
    assert_eq!(stream.provider_id(), "openai-compat-local");
    let mut collected = String::new();
    while let Some(item) = stream.next_chunk().await {
        collected.push_str(&item.expect("delta"));
    }
    assert_eq!(collected, "Fallback stream ok");

    let events = audit.events().await;
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].kind, AuditEventKind::ProviderFallback);
    assert_eq!(events[0].detail["from"], "mistral-rs-local");
    assert_eq!(events[0].detail["to"], "openai-compat-local");

    // RigAdapter::complete_stream preserves PROVIDER_LOCAL_RIG and forwards tools & response_format.
    let rig_srv = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(ResponseTemplate::new(200).set_body_string(
            "data: {\"choices\":[{\"delta\":{\"content\":\"Rig stream ok\"}}]}\n\ndata: [DONE]\n\n",
        ))
        .mount(&rig_srv)
        .await;
    let rig_ok = RigAdapter::new(local_client(&rig_srv));
    let rig_req = CompletionRequest::new("system", "question")
        .with_tools(vec![
            triage_engine::agent::provider::OpenAiToolDef::function(
                "sop_search",
                "Search SOP chunks",
                json!({"type":"object","properties":{"query":{"type":"string"}},"required":["query"]}),
            ),
        ])
        .with_response_format(triage_engine::agent::provider::ResponseFormat::JsonSchema {
            name: "rig_schema".to_string(),
            schema: json!({"type":"object"}),
            strict: false,
        })
        .with_enable_thinking(false);
    let rig_stream = rig_ok.complete_stream(rig_req).await.expect("rig stream");
    assert_eq!(rig_stream.provider_id(), "mistral-rs-local");
    let sent = rig_srv.received_requests().await.expect("rig requests");
    let sent_body: serde_json::Value = serde_json::from_slice(&sent[0].body).expect("rig json");
    assert_eq!(sent_body["tool_choice"], "auto");
    assert_eq!(sent_body["tools"][0]["function"]["name"], "sop_search");
    assert_eq!(sent_body["response_format"]["type"], "json_schema");
    assert_eq!(
        sent_body["chat_template_kwargs"]["enable_thinking"],
        json!(false)
    );
}

#[tokio::test]
async fn local_client_complete_parses_native_tool_calls_and_rejects_think_only_reply() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "choices": [{
                "message": {
                    "content": null,
                    "reasoning_content": "checking tool",
                    "tool_calls": [{
                        "id": "call_1",
                        "type": "function",
                        "function": { "name": "sop_search", "arguments": "{\"query\":\"ORA-01017\"}" }
                    }]
                }
            }],
            "usage": { "prompt_tokens": 10, "completion_tokens": 5, "total_tokens": 15 }
        })))
        .up_to_n_times(1)
        .mount(&server)
        .await;

    let resp = local_client(&server)
        .complete(CompletionRequest::new("system", "question"))
        .await
        .expect("tool call reply");
    assert!(resp.content.contains("sop_search"));
    assert_eq!(resp.estimated_tokens, 15);
    assert_eq!(resp.usage.map(|u| u.prompt_tokens), Some(10));

    // Think-only reply with no visible text is rejected after retry.
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "choices": [{
                "message": { "content": "<think>only internal reasoning</think>" }
            }]
        })))
        .mount(&server)
        .await;

    let err = local_client(&server)
        .complete(CompletionRequest::new("system", "question"))
        .await
        .expect_err("think-only reply must fail");
    assert_eq!(err.code, TriageErrorCode::ModelUnavailable);
}

#[tokio::test]
async fn build_model_from_validates_partial_env_and_wires_two_hop_local_provider_chain() {
    use triage_engine::api::{build_model_from, ModelEnv};
    use triage_engine::TriageConfig;

    let config = TriageConfig::from_env(|key| match key {
        "TRIAGE_DATABASE_URL" => Some("postgres://u:p@127.0.0.1:5432/db".to_string()),
        "TRIAGE_JWT_SECRET" => Some("0123456789abcdef0123456789abcdef".to_string()),
        "TRIAGE_ASSETS_ROOT" => Some("/tmp/assets".to_string()),
        _ => None,
    })
    .expect("base config");
    let audit = Arc::new(InMemoryAuditSink::new());

    // Empty env -> None.
    assert!(
        build_model_from(&ModelEnv::default(), &config, audit.clone())
            .expect("empty ok")
            .is_none()
    );

    // Partial/orphan env -> fail-closed ConfigInvalid.
    for bad in [
        ModelEnv {
            primary_api_key: Some("secret".to_string()),
            ..ModelEnv::default()
        },
        ModelEnv {
            fallback_base_url: Some("http://127.0.0.1:8001".to_string()),
            ..ModelEnv::default()
        },
        ModelEnv {
            primary_base_url: Some("http://127.0.0.1:8000".to_string()),
            fallback_api_key: Some("secret".to_string()),
            ..ModelEnv::default()
        },
    ] {
        let err = build_model_from(&bad, &config, audit.clone())
            .err()
            .expect("partial env must fail");
        assert_eq!(err.code, TriageErrorCode::ConfigInvalid);
    }

    // Two-hop local chain: primary fails 503 -> fallback answers 200 & logs ProviderFallback.
    let primary_srv = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(ResponseTemplate::new(503))
        .mount(&primary_srv)
        .await;
    let fallback_srv = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "choices": [{ "message": { "content": "Fallback answered" } }]
        })))
        .mount(&fallback_srv)
        .await;

    let env = ModelEnv {
        primary_base_url: Some(primary_srv.uri()),
        primary_model: Some("qwen3-14b".to_string()),
        primary_api_key: Some("secret-primary-key".to_string()),
        fallback_base_url: Some(fallback_srv.uri()),
        fallback_model: Some("qwen3-fallback".to_string()),
        fallback_api_key: Some("secret-fallback-key".to_string()),
    };
    let debug = format!("{env:?}");
    assert!(
        !debug.contains(&primary_srv.uri())
            && !debug.contains(&fallback_srv.uri())
            && !debug.contains("secret-primary-key")
            && !debug.contains("secret-fallback-key"),
        "ModelEnv Debug must redact base URLs and API keys: {debug}"
    );
    let model = build_model_from(&env, &config, audit.clone())
        .expect("build chain")
        .expect("some model");
    assert_eq!(model.provider_id(), "provider-chain");

    let reply = model
        .complete(CompletionRequest::new("system", "question"))
        .await
        .expect("fallback succeeds");
    assert_eq!(reply.content, "Fallback answered");
    let events = audit.events().await;
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].kind, AuditEventKind::ProviderFallback);
}

#[tokio::test]
async fn f13_wave1_local_client_emits_enable_thinking_false_and_avoids_length_retry() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "choices": [{
                "finish_reason": "length",
                "message": { "content": "<think>cut off before closing" }
            }]
        })))
        .expect(1)
        .mount(&server)
        .await;

    let client = LocalModelClient::new(
        OpenAiCompatConfig::new(server.uri(), "Qwen3-14B"),
        &OutboundClientConfig::default(),
    )
    .expect("client");

    let err = client
        .complete(CompletionRequest::new("sys", "usr").with_enable_thinking(false))
        .await
        .expect_err("length-truncated empty content must fail without retry");
    assert_eq!(err.code, TriageErrorCode::ModelUnavailable);

    let reqs = server.received_requests().await.expect("reqs");
    assert_eq!(reqs.len(), 1, "must not retry when finish_reason == length");
    let body: serde_json::Value = serde_json::from_slice(&reqs[0].body).expect("json body");
    assert_eq!(
        body["chat_template_kwargs"]["enable_thinking"],
        json!(false)
    );
}
