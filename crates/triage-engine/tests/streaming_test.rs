//! Gate: true token streaming for the OpenAI-compatible local model client and the
//! cross-chunk secret scrubber used by the SSE token path (P0 AI Runtime Wiring).

use std::sync::Arc;

use serde_json::json;
use triage_engine::agent::provider::{
    CompletionRequest, LocalModelClient, OpenAiCompatConfig, OpenAiToolDef, ResponseFormat,
    TokenUsage, TriageModelClient,
};
use triage_engine::{
    strip_think_blocks, AgentLoop, AgentLoopConfig, InMemoryAuditSink, LoopClock, LoopToolExecutor,
    LoopToolResult, OutboundClientConfig, SecretStreamScrubber, ThinkStripper, TokenSink, ToolCall,
    ToolCallParser, ToolSpec, TriageError, TriageErrorCode, TriageStage, TurnInput,
};
use wiremock::matchers::method;
use wiremock::{Mock, MockServer, ResponseTemplate};

fn local_client(server: &MockServer) -> LocalModelClient {
    LocalModelClient::new(
        OpenAiCompatConfig::new(server.uri(), "local-model"),
        &OutboundClientConfig::default(),
    )
    .expect("local client")
}

async fn drain(mut stream: triage_engine::CompletionStream) -> Vec<Result<String, String>> {
    let mut chunks = Vec::new();
    while let Some(chunk) = stream.next_chunk().await {
        chunks.push(chunk.map_err(|error| error.code.as_str().to_string()));
    }
    chunks
}

const NORMAL_STREAM: &str = concat!(
    "data: {\"choices\":[{\"delta\":{\"content\":\"Halo \"}}]}\n\n",
    "data: {\"choices\":[{\"delta\":{\"content\":\"dunia\"}}]}\n\n",
    "data: [DONE]\n\n"
);

#[tokio::test]
async fn streamed_completion_yields_each_delta_and_ends_at_done() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("content-type", "text/event-stream")
                .set_body_string(NORMAL_STREAM),
        )
        .mount(&server)
        .await;

    let stream = local_client(&server)
        .complete_stream(CompletionRequest::new("system", "question"))
        .await
        .expect("stream");
    let chunks = drain(stream).await;
    assert_eq!(chunks.len(), 2);
    assert_eq!(chunks[0].as_ref().ok().map(String::as_str), Some("Halo "));
    assert_eq!(chunks[1].as_ref().ok().map(String::as_str), Some("dunia"));

    let requests = server.received_requests().await.expect("requests");
    assert_eq!(requests.len(), 1, "streaming must not repair-retry");
    let body = String::from_utf8(requests[0].body.clone()).expect("utf8");
    assert!(
        body.contains("\"stream\":true"),
        "the request must ask for SSE streaming: {body}"
    );
}

#[tokio::test]
async fn a_stream_truncated_before_done_is_a_typed_error() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_string("data: {\"choices\":[{\"delta\":{\"content\":\"partial\"}}]}\n\n"),
        )
        .mount(&server)
        .await;

    let stream = local_client(&server)
        .complete_stream(CompletionRequest::new("system", "question"))
        .await
        .expect("stream opens");
    let chunks = drain(stream).await;
    assert_eq!(chunks.len(), 2);
    assert!(chunks[0].is_ok());
    assert_eq!(
        chunks[1].as_ref().err().map(String::as_str),
        Some("MODEL_UNAVAILABLE")
    );
}

#[tokio::test]
async fn a_stream_that_never_sends_done_or_content_is_an_error() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_string("data: [DONE]\n\n"))
        .mount(&server)
        .await;
    let stream = local_client(&server)
        .complete_stream(CompletionRequest::new("system", "question"))
        .await
        .expect("stream opens");
    let chunks = drain(stream).await;
    assert_eq!(
        chunks
            .first()
            .and_then(|chunk| chunk.as_ref().err())
            .map(String::as_str),
        Some("MODEL_UNAVAILABLE")
    );
}

#[tokio::test]
async fn an_http_error_fails_the_stream_before_any_delta() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(503))
        .mount(&server)
        .await;
    let error = local_client(&server)
        .complete_stream(CompletionRequest::new("system", "question"))
        .await
        .expect_err("503");
    assert_eq!(error.code, TriageErrorCode::ModelUnavailable);
}

#[tokio::test]
async fn an_invalid_json_frame_is_a_typed_error() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_string("data: not-json\n\n"))
        .mount(&server)
        .await;
    let stream = local_client(&server)
        .complete_stream(CompletionRequest::new("system", "question"))
        .await
        .expect("stream opens");
    let chunks = drain(stream).await;
    assert_eq!(chunks.len(), 1);
    assert!(chunks[0].is_err());
}

#[tokio::test]
async fn a_stream_whose_content_exceeds_the_response_bound_is_rejected() {
    let server = MockServer::start().await;
    let chunk = "x".repeat(7 * 1024);
    let mut body = String::new();
    for _ in 0..40 {
        body.push_str(&format!(
            "data: {{\"choices\":[{{\"delta\":{{\"content\":\"{chunk}\"}}}}]}}\n\n"
        ));
    }
    body.push_str("data: [DONE]\n\n");
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_string(body))
        .mount(&server)
        .await;
    let stream = local_client(&server)
        .complete_stream(CompletionRequest::new("system", "question"))
        .await
        .expect("stream opens");
    let chunks = drain(stream).await;
    assert!(
        chunks.last().map(|chunk| chunk.is_err()).unwrap_or(false),
        "the content bound must end the stream with an error"
    );
    assert!(chunks.iter().filter(|chunk| chunk.is_ok()).count() >= 30);
}

#[tokio::test]
async fn an_overlong_sse_line_is_rejected() {
    let server = MockServer::start().await;
    let long_line = format!("data: {}\n\n", "x".repeat(9 * 1024));
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_string(long_line))
        .mount(&server)
        .await;
    let stream = local_client(&server)
        .complete_stream(CompletionRequest::new("system", "question"))
        .await
        .expect("stream opens");
    let chunks = drain(stream).await;
    assert_eq!(chunks.len(), 1);
    assert!(chunks[0].is_err());
}

#[test]
fn a_secret_split_across_deltas_is_scrubbed_before_it_is_emitted() {
    let mut scrubber = SecretStreamScrubber::new();
    assert_eq!(scrubber.push("password=hu"), "");
    let emitted = scrubber.push("nter2 is the value. ");
    assert!(!emitted.contains("hunter2"));
    assert!(emitted.contains("<REDACTED_SECRET>"));
    let tail = scrubber.finish();
    assert!(
        tail.trim().is_empty(),
        "no secret may survive the flush: {tail}"
    );

    let mut bearer = SecretStreamScrubber::new();
    assert_eq!(bearer.push("Authorization: Bearer abc"), "");
    let emitted = bearer.push("123.\n");
    assert!(!emitted.contains("abc123"));
    assert!(emitted.contains("<REDACTED_SECRET>"));
}

#[test]
fn the_scrubber_buffer_is_bounded_with_a_guarded_tail() {
    let mut scrubber = SecretStreamScrubber::new();
    let emitted = scrubber.push(&"a".repeat(600));
    assert_eq!(emitted.chars().count(), 472);
    let rest = scrubber.finish();
    assert_eq!(rest.chars().count(), 128);
}

#[test]
fn a_short_answer_is_flushed_by_finish() {
    let mut scrubber = SecretStreamScrubber::new();
    assert_eq!(scrubber.push("jawaban singkat"), "");
    assert_eq!(scrubber.finish(), "jawaban singkat");
}

async fn drain_full(
    mut stream: triage_engine::CompletionStream,
) -> Vec<Result<String, triage_engine::TriageError>> {
    let mut chunks = Vec::new();
    while let Some(chunk) = stream.next_chunk().await {
        chunks.push(chunk);
    }
    chunks
}

#[test]
fn a_multiline_pem_key_is_never_flushed_before_its_end_marker() {
    // Built at runtime so the fixture never looks like a real private key to secret scanners.
    let begin = ["-----BEGIN", "PRIVATE KEY-----"].join(" ");
    let end = ["-----END", "PRIVATE KEY-----"].join(" ");
    let lines = [
        format!("{begin}\n"),
        "MIIEowIBAAKCAQEAsecretbody\n".to_string(),
        "topsecretbody\n".to_string(),
        format!("{end}\n"),
    ];
    let mut scrubber = SecretStreamScrubber::new();
    let mut emitted = String::new();
    for line in &lines {
        emitted.push_str(&scrubber.push(line));
    }
    emitted.push_str(&scrubber.finish());
    assert!(
        !emitted.contains("MIIEowIBAAKCAQEAsecretbody"),
        "the PEM body leaked: {emitted}"
    );
    assert!(!emitted.contains("topsecretbody"));
    assert!(emitted.contains("<REDACTED_SECRET>"));
}

#[test]
fn a_multiline_password_element_is_never_flushed_before_its_close_tag() {
    let mut scrubber = SecretStreamScrubber::new();
    let mut emitted = String::new();
    for line in ["<Password>\n", "s3cr3t-value\n", "</Password>\n"] {
        emitted.push_str(&scrubber.push(line));
    }
    emitted.push_str(&scrubber.finish());
    assert!(
        !emitted.contains("s3cr3t-value"),
        "the XML password leaked: {emitted}"
    );
    assert!(emitted.contains("<REDACTED_SECRET>"));
}

#[test]
fn a_split_pem_closer_never_flushes_the_body_early() {
    let begin = ["-----BEGIN", "PRIVATE KEY-----"].join(" ");
    let mut scrubber = SecretStreamScrubber::new();
    let mut emitted = String::new();
    for delta in [
        format!("{begin}\n"),
        "MIIEowIBAAKCAQEA-split-body\n".to_string(),
        "-----END ".to_string(),
        "PRIVATE KEY-----".to_string(),
        "\n".to_string(),
    ] {
        emitted.push_str(&scrubber.push(&delta));
    }
    emitted.push_str(&scrubber.finish());
    assert!(
        !emitted.contains("MIIEowIBAAKCAQEA-split-body"),
        "split PEM closer leaked the body: {emitted}"
    );
    assert!(emitted.contains("<REDACTED_SECRET>"));
}

#[test]
fn xml_password_without_trailing_newline_and_namespaced_tags_are_redacted() {
    // 1. Closing tag arrives without trailing newline in the same delta.
    let mut plain = SecretStreamScrubber::new();
    let mut emitted = String::new();
    for delta in ["<Password>\n", "no-nl-secret\n", "</Password", ">"] {
        emitted.push_str(&plain.push(delta));
    }
    emitted.push_str(&plain.finish());
    assert!(!emitted.contains("no-nl-secret"), "leaked: {emitted}");
    assert!(emitted.contains("<REDACTED_SECRET>"));

    // 2. Namespace-prefixed `<ns:Password>` streamed line-by-line.
    let mut ns = SecretStreamScrubber::new();
    let mut ns_emitted = String::new();
    for delta in ["<ns:Password>\n", "ns-secret-val\n", "</ns:Password>\n"] {
        ns_emitted.push_str(&ns.push(delta));
    }
    ns_emitted.push_str(&ns.finish());
    assert!(
        !ns_emitted.contains("ns-secret-val"),
        "leaked: {ns_emitted}"
    );
    assert!(ns_emitted.contains("<REDACTED_SECRET>"));

    // 3. Self-closing `<Password/>` does not wedge subsequent streaming flushes.
    let mut self_close = SecretStreamScrubber::new();
    let first = self_close.push("<Password/>\n");
    assert_eq!(first, "<Password/>\n");
}

#[test]
fn a_bearer_token_split_at_a_period_is_redacted() {
    let mut scrubber = SecretStreamScrubber::new();
    let mut emitted = String::new();
    emitted.push_str(&scrubber.push("Authorization: Bearer eyJabc."));
    emitted.push_str(&scrubber.push("def.ghi"));
    emitted.push_str(&scrubber.finish());
    assert!(!emitted.contains("eyJabc"), "the token leaked: {emitted}");
    assert!(
        !emitted.contains("def.ghi"),
        "the token suffix leaked: {emitted}"
    );
    assert!(emitted.contains("<REDACTED_SECRET>"));
}

#[test]
fn a_password_split_at_an_exclamation_mark_is_redacted() {
    let mut scrubber = SecretStreamScrubber::new();
    let mut emitted = String::new();
    emitted.push_str(&scrubber.push("password=foo!"));
    emitted.push_str(&scrubber.push("xyz tail"));
    emitted.push_str(&scrubber.finish());
    assert!(
        !emitted.contains("xyz"),
        "the password suffix leaked: {emitted}"
    );
    assert!(emitted.contains("<REDACTED_SECRET>"));
}

#[test]
fn multibyte_whitespace_does_not_panic_the_size_boundary() {
    let mut scrubber = SecretStreamScrubber::new();
    let text = format!("{}{}{}", "a".repeat(300), "\u{3000}", "b".repeat(400));
    let emitted = scrubber.push(&text);
    let rest = scrubber.finish();
    let combined = format!("{emitted}{rest}");
    assert_eq!(combined.chars().count(), 701);
    assert!(combined.is_char_boundary(combined.len()));

    let mut nbsp = SecretStreamScrubber::new();
    let text = format!("{}{}{}", "c".repeat(300), "\u{00A0}", "d".repeat(400));
    let emitted = nbsp.push(&text);
    let rest = nbsp.finish();
    assert_eq!(format!("{emitted}{rest}").chars().count(), 701);
}

#[tokio::test]
async fn an_oversized_line_without_newline_fails_fast() {
    let server = MockServer::start().await;
    let body = format!("data: {}", "x".repeat(9 * 1024));
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_string(body))
        .mount(&server)
        .await;
    let stream = local_client(&server)
        .complete_stream(CompletionRequest::new("system", "question"))
        .await
        .expect("stream opens");
    let chunks = drain_full(stream).await;
    let message = chunks
        .last()
        .and_then(|chunk| chunk.as_ref().err())
        .map(|error| error.message.clone())
        .unwrap_or_default();
    assert!(
        message.contains("line exceeded"),
        "an oversized line must fail fast: {message}"
    );
}

#[tokio::test]
async fn whitespace_only_content_is_not_an_answer() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_string(
            "data: {\"choices\":[{\"delta\":{\"content\":\"   \"}}]}\n\ndata: [DONE]\n\n",
        ))
        .mount(&server)
        .await;
    let stream = local_client(&server)
        .complete_stream(CompletionRequest::new("system", "question"))
        .await
        .expect("stream opens");
    let chunks = drain_full(stream).await;
    let message = chunks
        .last()
        .and_then(|chunk| chunk.as_ref().err())
        .map(|error| error.message.clone())
        .unwrap_or_default();
    assert!(
        message.contains("no assistant content"),
        "whitespace-only content must not count: {message}"
    );
}

#[test]
fn think_stripper_handles_split_deltas_utf8_placeholders_and_overflow() {
    let mut stripper = ThinkStripper::new();
    let mut visible = String::new();
    for delta in [
        "<th",
        "ink>Analisa internal 思考 <ALIAS_IGNORED>",
        "</thi",
        "nk>Langkah 1: cek <ALIAS_NAME> & <tool_call>{\"name\":\"x\"}</tool_call>",
    ] {
        visible.push_str(&stripper.push(delta).expect("valid think delta"));
    }
    visible.push_str(&stripper.finish().expect("finish"));
    assert_eq!(
        visible,
        "Langkah 1: cek <ALIAS_NAME> & <tool_call>{\"name\":\"x\"}</tool_call>"
    );

    // Uppercase <THINK> and unclosed <think> tail are suppressed without leaking.
    let mut unclosed = ThinkStripper::new();
    let mut out = unclosed.push("Halo ").expect("before");
    out.push_str(
        &unclosed
            .push("<THINK>secret internal reasoning")
            .expect("inside"),
    );
    out.push_str(&unclosed.finish().expect("finish"));
    assert_eq!(out, "Halo ");

    // Exceeding max_think_bytes returns ModelUnavailable without leaking thoughts.
    let mut bounded = ThinkStripper::with_max_think_bytes(16);
    assert_eq!(bounded.push("<think>12345678").expect("under"), "");
    let err = bounded
        .push("901234567890</think>answer")
        .expect_err("must fail on think overflow");
    assert_eq!(err.code, TriageErrorCode::ModelUnavailable);

    // Non-streaming helper enforces identical stripping.
    let stripped = strip_think_blocks("<think>plan</think>Jawaban resmi.").expect("strip");
    assert_eq!(stripped, "Jawaban resmi.");
}

#[tokio::test]
async fn stream_captures_usage_ignores_reasoning_and_assembles_oob_tool_calls() {
    let server = MockServer::start().await;
    let body = concat!(
        "data: {\"choices\":[{\"delta\":{\"reasoning_content\":\"internal chain of thought\"}}]}\n\n",
        "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"call_1\",\"function\":{\"name\":\"sop_search\",\"arguments\":\"{\\\"query\\\":\\\"\"}}]}}]}\n\n",
        "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"function\":{\"arguments\":\"ORA-01017\\\"}\"}}]}}]}\n\n",
        "data: {\"choices\":[],\"usage\":{\"prompt_tokens\":120,\"completion_tokens\":25,\"total_tokens\":145}}\n\n",
        "data: [DONE]\n\n"
    );
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_string(body))
        .mount(&server)
        .await;

    let req = CompletionRequest::new("system", "question")
        .with_tools(vec![OpenAiToolDef::function(
            "sop_search",
            "Search SOP chunks",
            json!({"type":"object","properties":{"query":{"type":"string"}},"required":["query"]}),
        )])
        .with_response_format(ResponseFormat::JsonSchema {
            name: "test_schema".to_string(),
            schema: json!({"type":"object"}),
            strict: false,
        });
    let mut stream = local_client(&server)
        .complete_stream(req)
        .await
        .expect("stream opens");

    // No text deltas emitted for tool-call-only + reasoning_content stream.
    let mut deltas = Vec::new();
    while let Some(item) = stream.next_chunk().await {
        deltas.push(item.expect("no stream error"));
    }
    assert!(
        deltas.is_empty(),
        "reasoning_content must never leak as prose"
    );
    assert_eq!(
        stream.reported_usage(),
        Some(TokenUsage {
            prompt_tokens: 120,
            completion_tokens: 25,
            total_tokens: 145,
        })
    );
    let tc_json = stream.take_tool_calls().expect("oob tool_calls captured");
    assert!(tc_json.contains("sop_search"));
    assert!(tc_json.contains("ORA-01017"));

    // Verify wire request serialized tools, tool_choice, response_format, stream_options.
    let sent = server.received_requests().await.expect("requests");
    let sent_body: serde_json::Value = serde_json::from_slice(&sent[0].body).expect("request json");
    assert_eq!(sent_body["tool_choice"], "auto");
    assert_eq!(sent_body["tools"][0]["function"]["name"], "sop_search");
    assert_eq!(sent_body["response_format"]["type"], "json_schema");
    assert_eq!(sent_body["stream_options"]["include_usage"], true);
}

#[tokio::test]
async fn stream_rejects_excessive_tool_call_indices_dos() {
    let server = MockServer::start().await;
    let mut sse = String::new();
    for idx in 0..9 {
        sse.push_str(&format!(
            "data: {{\"choices\":[{{\"delta\":{{\"tool_calls\":[{{\"index\":{idx},\"function\":{{\"name\":\"t\",\"arguments\":\"{{}}\"}}}}]}}}}]}}\n\n"
        ));
    }
    sse.push_str("data: [DONE]\n\n");
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_string(sse))
        .mount(&server)
        .await;

    let mut stream = local_client(&server)
        .complete_stream(CompletionRequest::new("system", "question"))
        .await
        .expect("stream opens");
    let mut saw_err = false;
    while let Some(item) = stream.next_chunk().await {
        if item.is_err() {
            saw_err = true;
        }
    }
    assert!(saw_err, "9th tool_call index must fail with error");
    assert!(
        stream.take_tool_calls().is_none(),
        "failed stream must not store partial tool_calls"
    );
}

struct RecordingSink {
    deltas: Vec<String>,
}

#[async_trait::async_trait]
impl TokenSink for RecordingSink {
    async fn emit(&mut self, delta: &str) {
        self.deltas.push(delta.to_string());
    }
}

struct DummyClock;
impl LoopClock for DummyClock {
    fn now_ms(&self) -> u64 {
        42
    }
}

struct EchoTool;
#[async_trait::async_trait]
impl LoopToolExecutor for EchoTool {
    async fn execute(&self, call: &ToolCall) -> Result<LoopToolResult, TriageError> {
        let text = format!("tool ok: {}", call.name);
        Ok(LoopToolResult {
            full_result_sha256: sop_core::sha256_bytes(text.as_bytes()),
            text,
            truncated: false,
        })
    }
}

#[tokio::test]
async fn agent_loop_streaming_strips_qwen3_think_and_executes_oob_tool_call_without_leaking_json() {
    let server = MockServer::start().await;
    // Turn 1: Qwen3 <think> + brief prose + out-of-band native tool_calls.
    let step1 = concat!(
        "data: {\"choices\":[{\"delta\":{\"content\":\"<think>cek sop dulu</think>\"}}]}\n\n",
        "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"c1\",\"function\":{\"name\":\"sop_search\",\"arguments\":\"{\\\"query\\\":\\\"ORA-01017\\\"}\"}}]}}]}\n\n",
        "data: {\"choices\":[],\"usage\":{\"prompt_tokens\":50,\"completion_tokens\":10,\"total_tokens\":60}}\n\n",
        "data: [DONE]\n\n"
    );
    // Turn 2: Qwen3 <think> followed by visible Bahasa Indonesia advisory answer.
    let step2 = concat!(
        "data: {\"choices\":[{\"delta\":{\"content\":\"<think>ringkas hasil</think>\"}}]}\n\n",
        "data: {\"choices\":[{\"delta\":{\"content\":\"Langkah verifikasi manual OHS. \"}}]}\n\n",
        "data: {\"choices\":[{\"delta\":{\"content\":\"Selesai.\"}}]}\n\n",
        "data: {\"choices\":[],\"usage\":{\"prompt_tokens\":80,\"completion_tokens\":15,\"total_tokens\":95}}\n\n",
        "data: [DONE]\n\n"
    );
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_string(step1))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_string(step2))
        .mount(&server)
        .await;

    let parser = ToolCallParser::new(vec![ToolSpec::new(
        "sop_search",
        json!({"type":"object","properties":{"query":{"type":"string"}},"required":["query"]}),
    )]);
    let mut agent = AgentLoop::new(
        AgentLoopConfig::default(),
        Arc::new(local_client(&server)),
        Arc::new(EchoTool),
        parser,
        Arc::new(InMemoryAuditSink::new()),
        Arc::new(DummyClock),
    )
    .expect("agent");

    let mut sink = RecordingSink { deltas: Vec::new() };
    let outcome = agent
        .run_turn_streaming(
            &TurnInput::new("Tolong cek ORA-01017", TriageStage::Analyze),
            &mut sink,
        )
        .await
        .expect("turn succeeds");

    let emitted = sink.deltas.concat();
    assert!(!emitted.contains("<think>"), "think leaked: {emitted}");
    assert!(
        !emitted.contains("tool_calls"),
        "raw tool json leaked: {emitted}"
    );
    assert!(emitted.contains("Langkah verifikasi manual OHS."));
    assert_eq!(outcome.observations.len(), 1);
    assert!(outcome.observations[0].ok);
    assert_eq!(outcome.usage.map(|u| u.total_tokens), Some(95));
    assert!(outcome.ttft_ms.is_some());
}

#[tokio::test]
async fn agent_loop_streaming_accounts_tokens_for_tool_call_only_stream_without_usage_and_handles_preamble_and_delta_null(
) {
    let server = MockServer::start().await;
    // Step 1: prose preamble + out-of-band native tool_calls + terminal `"delta": null` frame,
    // with NO `usage` object returned by the server.
    let step1 = concat!(
        "data: {\"choices\":[{\"delta\":{\"content\":\"Memeriksa SOP terkait. \"}}]}\n\n",
        "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"c1\",\"function\":{\"name\":\"sop_search\",\"arguments\":\"{\\\"query\\\":\\\"ORA-01017-invalid-credentials\\\"}\"}}]}}]}\n\n",
        "data: {\"choices\":[{\"delta\":null,\"finish_reason\":\"tool_calls\"}]}\n\n",
        "data: [DONE]\n\n"
    );
    // Step 2: final answer without `usage` object and with `"delta": null` terminal frame.
    let step2 = concat!(
        "data: {\"choices\":[{\"delta\":{\"content\":\"Silakan cek akun DB.\"}}]}\n\n",
        "data: {\"choices\":[{\"delta\":null,\"finish_reason\":\"stop\"}]}\n\n",
        "data: [DONE]\n\n"
    );
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_string(step1))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_string(step2))
        .mount(&server)
        .await;

    let parser = ToolCallParser::new(vec![ToolSpec::new(
        "sop_search",
        json!({"type":"object","properties":{"query":{"type":"string"}},"required":["query"]}),
    )]);
    let mut agent = AgentLoop::new(
        AgentLoopConfig::default(),
        Arc::new(local_client(&server)),
        Arc::new(EchoTool),
        parser,
        Arc::new(InMemoryAuditSink::new()),
        Arc::new(DummyClock),
    )
    .expect("agent");

    let mut sink = RecordingSink { deltas: Vec::new() };
    let outcome = agent
        .run_turn_streaming(
            &TurnInput::new("Tolong cek ORA-01017", TriageStage::Analyze),
            &mut sink,
        )
        .await
        .expect("turn succeeds");

    let emitted = sink.deltas.concat();
    assert!(
        !emitted.contains("tool_calls") && !emitted.contains("\"arguments\""),
        "raw tool JSON must never leak to SSE sink: {emitted}"
    );
    assert!(
        !emitted.contains("Memeriksa SOP terkait."),
        "pre-tool step preamble must never leak into final SSE bubble: {emitted}"
    );
    assert!(emitted.contains("Silakan cek akun DB."));
    assert_eq!(outcome.observations.len(), 1);
    assert!(outcome.observations[0].ok);
    assert!(
        outcome.session_tokens > 0,
        "session_tokens must account for tool-call-only and prose streams even without server usage"
    );
}

#[tokio::test]
async fn agent_loop_streaming_accounts_tokens_for_pure_tool_call_only_stream_without_usage() {
    let server = MockServer::start().await;
    // Step 1: pure out-of-band tool call (>4.5 KiB JSON arguments), zero prose, and no `usage`
    // object -> must exceed the 1_024 token cap via the fallback tool_call_tokens counter.
    let big_query = "ORA-00942 ".repeat(500);
    let step1 = format!(
        "data: {{\"choices\":[{{\"delta\":{{\"tool_calls\":[{{\"index\":0,\"id\":\"c1\",\"function\":{{\"name\":\"sop_search\",\"arguments\":\"{{\\\"query\\\":\\\"{big_query}\\\"}}\"}}}}]}}}}]}}\n\ndata: [DONE]\n\n"
    );
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_string(step1))
        .mount(&server)
        .await;

    let parser = ToolCallParser::new(vec![ToolSpec::new(
        "sop_search",
        json!({"type":"object","properties":{"query":{"type":"string"}},"required":["query"]}),
    )]);
    let mut agent = AgentLoop::new(
        AgentLoopConfig {
            max_session_tokens: 1_024,
            ..AgentLoopConfig::default()
        },
        Arc::new(local_client(&server)),
        Arc::new(EchoTool),
        parser,
        Arc::new(InMemoryAuditSink::new()),
        Arc::new(DummyClock),
    )
    .expect("agent");

    let mut sink = RecordingSink { deltas: Vec::new() };
    let err = agent
        .run_turn_streaming(
            &TurnInput::new("Cek ORA-00942", TriageStage::Analyze),
            &mut sink,
        )
        .await
        .expect_err("tight token budget must trip on tool-call-only step");
    assert_eq!(err.code, TriageErrorCode::SessionTokenBudgetExhausted);
}

#[tokio::test]
async fn agent_loop_streaming_rejects_think_only_reply_with_model_unavailable() {
    let server = MockServer::start().await;
    let body = concat!(
        "data: {\"choices\":[{\"delta\":{\"content\":\"<think>hanya pikiran internal\"}}]}\n\n",
        "data: {\"choices\":[{\"delta\":{\"content\":\" tanpa jawaban</think>\"}}]}\n\n",
        "data: [DONE]\n\n"
    );
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_string(body))
        .mount(&server)
        .await;

    let mut agent = AgentLoop::new(
        AgentLoopConfig::default(),
        Arc::new(local_client(&server)),
        Arc::new(EchoTool),
        ToolCallParser::new(Vec::new()),
        Arc::new(InMemoryAuditSink::new()),
        Arc::new(DummyClock),
    )
    .expect("agent");

    let mut sink = RecordingSink { deltas: Vec::new() };
    let err = agent
        .run_turn_streaming(&TurnInput::new("Halo", TriageStage::Interview), &mut sink)
        .await
        .expect_err("think-only streamed reply must fail");
    assert_eq!(err.code, TriageErrorCode::ModelUnavailable);
    assert!(
        sink.deltas.concat().is_empty(),
        "no think content may reach the sink"
    );
}

#[tokio::test]
async fn local_client_parses_optional_llama_timings_and_tolerates_absent_timings() {
    let server = MockServer::start().await;

    // 1. Streaming response with llama-server `timings` (including extra unknown fields).
    let stream_with_timings = concat!(
        "data: {\"choices\":[{\"delta\":{\"content\":\"Langkah \"}}]}\n\n",
        "data: {\"choices\":[{\"delta\":{\"content\":\"pertama.\"}}],\"usage\":{\"prompt_tokens\":120,\"completion_tokens\":24,\"total_tokens\":144},\"timings\":{\"prompt_ms\":312.5,\"predicted_ms\":480.2,\"predicted_per_second\":49.98,\"cache_n\":80,\"prompt_n\":40,\"predicted_n\":24,\"prompt_per_token_ms\":7.81}}\n\n",
        "data: [DONE]\n\n"
    );
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_string(stream_with_timings))
        .up_to_n_times(1)
        .mount(&server)
        .await;

    let mut stream = local_client(&server)
        .complete_stream(CompletionRequest::new("system", "question"))
        .await
        .expect("stream with timings");
    let mut text = String::new();
    while let Some(chunk) = stream.next_chunk().await {
        text.push_str(&chunk.expect("delta"));
    }
    assert_eq!(text, "Langkah pertama.");
    let timings = stream
        .reported_timings()
        .expect("llama timings must be parsed from stream");
    assert_eq!(timings.prompt_ms, Some(312.5));
    assert_eq!(timings.predicted_ms, Some(480.2));
    assert_eq!(timings.predicted_per_second, Some(49.98));
    assert_eq!(timings.cache_n, Some(80));
    assert_eq!(timings.prompt_n, Some(40));
    assert_eq!(timings.predicted_n, Some(24));
    let ratio = timings.prompt_cache_hit_ratio().expect("cache hit ratio");
    assert!((ratio - (80.0 / 120.0)).abs() < 1e-6);

    // 2. Non-streaming JSON response WITH llama-server `timings`.
    let json_with_timings = json!({
        "choices": [{
            "message": { "content": "Jawaban non-streaming." },
            "finish_reason": "stop"
        }],
        "usage": { "prompt_tokens": 50, "completion_tokens": 10, "total_tokens": 60 },
        "timings": {
            "prompt_ms": 140.0,
            "predicted_ms": 200.0,
            "predicted_per_second": 50.0,
            "cache_n": 25,
            "prompt_n": 25,
            "predicted_n": 10
        }
    });
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json_with_timings))
        .up_to_n_times(1)
        .mount(&server)
        .await;

    let resp = local_client(&server)
        .complete(CompletionRequest::new("system", "question"))
        .await
        .expect("complete with timings");
    let json_timings = resp
        .timings
        .expect("llama timings must be parsed from JSON response");
    assert_eq!(json_timings.prompt_ms, Some(140.0));
    assert_eq!(json_timings.predicted_per_second, Some(50.0));
    assert_eq!(json_timings.prompt_cache_hit_ratio(), Some(0.5));

    // 3. OpenAI-compatible responses WITHOUT `timings` (both streaming and non-streaming) succeed with None.
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_string(NORMAL_STREAM))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    let mut plain_stream = local_client(&server)
        .complete_stream(CompletionRequest::new("system", "question"))
        .await
        .expect("stream without timings");
    while let Some(chunk) = plain_stream.next_chunk().await {
        let _ = chunk.expect("delta");
    }
    assert!(plain_stream.reported_timings().is_none());

    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "choices": [{
                "message": { "content": "Tanpa timings." },
                "finish_reason": "stop"
            }]
        })))
        .mount(&server)
        .await;
    let plain_resp = local_client(&server)
        .complete(CompletionRequest::new("system", "question"))
        .await
        .expect("complete without timings");
    assert!(plain_resp.timings.is_none());
}

#[tokio::test]
async fn buffered_verified_turn_measures_real_llm_ttft_without_streaming_unverified_tokens() {
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::Duration;
    use tokio::sync::Notify;
    use triage_engine::agent::provider::{CompletionResponse, CompletionStream, ProviderTimings};

    struct SteppingClock {
        now: AtomicU64,
        release_after_ms: u64,
        first_visible_observed: Notify,
    }
    impl SteppingClock {
        fn new(release_after_ms: u64) -> Self {
            Self {
                now: AtomicU64::new(0),
                release_after_ms,
                first_visible_observed: Notify::new(),
            }
        }
        fn advance(&self, ms: u64) {
            self.now.fetch_add(ms, Ordering::SeqCst);
        }
    }
    impl LoopClock for SteppingClock {
        fn now_ms(&self) -> u64 {
            let now = self.now.load(Ordering::SeqCst);
            if now >= self.release_after_ms {
                self.first_visible_observed.notify_one();
            }
            now
        }
    }

    struct TimedStreamingModel {
        clock: Arc<SteppingClock>,
        deltas: Vec<(u64, &'static str)>,
    }

    #[async_trait::async_trait]
    impl TriageModelClient for TimedStreamingModel {
        fn provider_id(&self) -> &'static str {
            "timed-streaming-test"
        }

        async fn complete(
            &self,
            _request: CompletionRequest,
        ) -> Result<CompletionResponse, TriageError> {
            Ok(CompletionResponse {
                provider_id: "timed-streaming-test".to_string(),
                content: self.deltas.iter().map(|(_, s)| *s).collect(),
                estimated_tokens: 12,
                usage: None,
                timings: None,
                fallbacks: Vec::new(),
            })
        }

        async fn complete_stream(
            &self,
            _request: CompletionRequest,
        ) -> Result<CompletionStream, TriageError> {
            let (tx, side, stream) = CompletionStream::channel_with_side("timed-streaming-test");
            let clock = Arc::clone(&self.clock);
            let deltas = self.deltas.clone();
            tokio::spawn(async move {
                for (index, (delay_ms, text)) in deltas.into_iter().enumerate() {
                    clock.advance(delay_ms);
                    if tx.send(Ok(text.to_string())).await.is_err() {
                        return;
                    }
                    // Synchronize deterministically on the consumer reading the first visible
                    // delta's timestamp before advancing the clock for subsequent chunks.
                    if index == 1 {
                        let _ = tokio::time::timeout(
                            Duration::from_millis(500),
                            clock.first_visible_observed.notified(),
                        )
                        .await;
                    }
                }
                side.set_timings(ProviderTimings {
                    prompt_ms: Some(18.0),
                    predicted_ms: Some(120.0),
                    predicted_per_second: Some(40.0),
                    cache_n: Some(60),
                    prompt_n: Some(40),
                    predicted_n: Some(12),
                });
            });
            Ok(stream)
        }

        async fn health(&self) -> Result<(), TriageError> {
            Ok(())
        }
    }

    /// Buffered sink mimicking `BufferingTimingSink`: counts every emitted byte and checks
    /// whether any byte arrived before stream completion, while keeping the external SSE wire
    /// channel completely empty of unverified draft tokens.
    struct NoWireBufferingSink {
        clock: Arc<SteppingClock>,
        stream_end_ms: u64,
        buffered_bytes: usize,
        pre_completion_emitted_bytes: usize,
        wire_tx: tokio::sync::mpsc::Sender<String>,
    }
    #[async_trait::async_trait]
    impl TokenSink for NoWireBufferingSink {
        async fn emit(&mut self, delta: &str) {
            self.buffered_bytes += delta.len();
            if self.clock.now_ms() < self.stream_end_ms {
                self.pre_completion_emitted_bytes += delta.len();
            }
            // Deliberately keep `wire_tx` idle so unverified draft bytes never reach SSE.
            let _ = &self.wire_tx;
        }
    }

    // Audit A1: With tools enabled (`has_tools == true`, Analyze stage with registered tool),
    // AgentLoop holds prose from the downstream sink until stream end, yet `llm_ttft_ms`
    // MUST still be measured at the first visible delta from the provider/ThinkStripper boundary
    // so `ttft_ms < generation_ms`!
    let clock = Arc::new(SteppingClock::new(35));
    let model = Arc::new(TimedStreamingModel {
        clock: Arc::clone(&clock),
        deltas: vec![
            (15, "<think>analisa dulu</think>"),
            (20, "Langkah 1: periksa SOP aktif. "),
            (45, "Langkah 2: verifikasi manual parameter. "),
            (55, "Langkah 3: laporkan hasil."),
        ],
    });
    let parser = ToolCallParser::new(vec![ToolSpec::new(
        "sop_search",
        json!({"type":"object","properties":{"query":{"type":"string"}},"required":["query"]}),
    )]);
    let mut agent = AgentLoop::new(
        AgentLoopConfig::default(),
        model,
        Arc::new(EchoTool),
        parser,
        Arc::new(InMemoryAuditSink::new()),
        Arc::clone(&clock) as Arc<dyn LoopClock>,
    )
    .expect("agent");

    let (wire_tx, mut wire_rx) = tokio::sync::mpsc::channel::<String>(8);
    let mut buffering_sink = NoWireBufferingSink {
        clock: Arc::clone(&clock),
        stream_end_ms: 135,
        buffered_bytes: 0,
        pre_completion_emitted_bytes: 0,
        wire_tx,
    };
    let start_ms = clock.now_ms();
    let outcome = agent
        .run_turn_streaming(
            &TurnInput::new("Periksa SOP error ORA-00942", TriageStage::Analyze),
            &mut buffering_sink,
        )
        .await
        .expect("buffered streaming turn succeeds");
    let generation_ms = clock.now_ms().saturating_sub(start_ms);

    assert_eq!(
        buffering_sink.buffered_bytes,
        outcome.reply.len(),
        "buffered sink must observe all finalized reply bytes"
    );
    assert_eq!(
        buffering_sink.pre_completion_emitted_bytes, 0,
        "0 unverified bytes may be emitted before stream completion"
    );
    assert!(
        matches!(
            wire_rx.try_recv(),
            Err(tokio::sync::mpsc::error::TryRecvError::Empty)
        ),
        "0 unverified bytes may be written to SSE wire"
    );
    let ttft_ms = outcome
        .ttft_ms
        .expect("buffered streaming turn MUST measure real llm_ttft_ms");
    assert!(
        ttft_ms < generation_ms,
        "A1: TTFT with tools enabled ({ttft_ms}ms) MUST be strictly less than total generation duration ({generation_ms}ms)"
    );
    assert_eq!(
        ttft_ms, 35,
        "TTFT must deterministically reflect first visible delta (35ms), got {ttft_ms}ms"
    );
    assert_eq!(
        generation_ms, 135,
        "total generation duration must reflect all streamed chunks (135ms), got {generation_ms}ms"
    );
    assert!(
        outcome.provider_timings.is_some(),
        "ProviderTimings must be forwarded on LoopOutcome"
    );
    assert!(outcome.reply.contains("Langkah 1: periksa SOP aktif."));
}

#[tokio::test]
async fn non_streaming_fallback_provider_reports_none_ttft_honestly() {
    use triage_engine::agent::provider::CompletionResponse;

    /// Mirrors `JevProvider`: implements only `complete()` and relies on the default
    /// `TriageModelClient::complete_stream()` single-chunk fallback.
    struct NonStreamingFallbackModel;

    #[async_trait::async_trait]
    impl TriageModelClient for NonStreamingFallbackModel {
        fn provider_id(&self) -> &'static str {
            "jev-fallback-test"
        }

        async fn complete(
            &self,
            _request: CompletionRequest,
        ) -> Result<CompletionResponse, TriageError> {
            Ok(CompletionResponse {
                provider_id: "jev-fallback-test".to_string(),
                content: "Langkah fallback advisory-only terverifikasi.".to_string(),
                estimated_tokens: 8,
                usage: None,
                timings: None,
                fallbacks: Vec::new(),
            })
        }

        async fn health(&self) -> Result<(), TriageError> {
            Ok(())
        }
    }

    let mut agent = AgentLoop::new(
        AgentLoopConfig::default(),
        Arc::new(NonStreamingFallbackModel),
        Arc::new(EchoTool),
        ToolCallParser::new(Vec::new()),
        Arc::new(InMemoryAuditSink::new()),
        Arc::new(DummyClock),
    )
    .expect("agent");

    let mut sink = RecordingSink { deltas: Vec::new() };
    let outcome = agent
        .run_turn_streaming(
            &TurnInput::new("Periksa SOP error ORA-00942", TriageStage::Analyze),
            &mut sink,
        )
        .await
        .expect("fallback turn succeeds");

    assert_eq!(
        outcome.ttft_ms, None,
        "SPEC-F5 D1: non-streaming fallback providers must report llm_ttft_ms = None honestly"
    );
    assert_eq!(
        outcome.reply,
        "Langkah fallback advisory-only terverifikasi."
    );
    assert_eq!(
        sink.deltas.concat(),
        "Langkah fallback advisory-only terverifikasi."
    );
}
