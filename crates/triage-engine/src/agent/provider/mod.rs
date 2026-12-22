//! Provider fallback chain (spec §6.6).
//!
//! Order: local mistral.rs (rig adapter) -> optional OpenAI-compatible local server -> Jev
//! E1 only when explicitly enabled. Every failed hop produces a notice and an audit record;
//! when every hop fails the request ends with PROVIDER_FALLBACK_EXHAUSTED.

pub mod jev;
pub mod local;
pub mod rig_adapter;

use std::sync::{Arc, Mutex};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::sync::mpsc;

use crate::audit::{AuditEvent, AuditEventKind, AuditSink};
use crate::error::{TriageError, TriageErrorCode};

pub use jev::JevProvider;
pub use local::{LocalModelClient, OpenAiCompatConfig};
pub use rig_adapter::RigAdapter;

use crate::jev::JevClient;

/// Builds the optional E1 hop. When `e1_enabled` is false the chain literally has no Jev
/// entry, so a disabled account cannot be called even by mistake.
pub fn optional_jev_hop(
    e1_enabled: bool,
    client: Arc<JevClient>,
) -> Option<Arc<dyn TriageModelClient>> {
    if e1_enabled {
        Some(Arc::new(JevProvider::new(client)))
    } else {
        None
    }
}

pub const PROVIDER_LOCAL_RIG: &str = "mistral-rs-local";
pub const PROVIDER_LOCAL_OPENAI: &str = "openai-compat-local";
pub const PROVIDER_JEV: &str = "jev-e1";
pub const PROVIDER_CHAIN: &str = "provider-chain";
pub const DEFAULT_MAX_TOKENS: u32 = 2_048;

/// OpenAI-compatible function definition sent in `tools`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct OpenAiFunctionDef {
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    pub parameters: Value,
}

/// OpenAI-compatible tool declaration sent in `CompletionRequest.tools`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct OpenAiToolDef {
    #[serde(rename = "type")]
    pub kind: String,
    pub function: OpenAiFunctionDef,
}

impl OpenAiToolDef {
    pub fn function(
        name: impl Into<String>,
        description: impl Into<String>,
        parameters: Value,
    ) -> Self {
        Self {
            kind: "function".to_string(),
            function: OpenAiFunctionDef {
                name: name.into(),
                description: description.into(),
                parameters,
            },
        }
    }
}

/// OpenAI-compatible `response_format` structured output constraint.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ResponseFormat {
    JsonSchema {
        name: String,
        schema: Value,
        #[serde(default)]
        strict: bool,
    },
}

/// Reported provider token usage when the backend supports `usage` / `stream_options.include_usage`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TokenUsage {
    pub prompt_tokens: u32,
    pub completion_tokens: u32,
    pub total_tokens: u32,
}

/// Optional llama-server `timings` block (`P2-13` / SPEC-F5 `D1`).
///
/// Every field is `Option` because OpenAI-compatible backends that never report timings
/// simply omit the block; parsing is tolerant and never fails a completion.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ProviderTimings {
    /// Prompt-evaluation time in milliseconds (`timings.prompt_ms`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt_ms: Option<f64>,
    /// Generation time in milliseconds (`timings.predicted_ms`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub predicted_ms: Option<f64>,
    /// Generation throughput in tokens/second (`timings.predicted_per_second`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub predicted_per_second: Option<f64>,
    /// Prompt tokens served from the KV/prefix cache (`timings.cache_n`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_n: Option<u32>,
    /// Prompt tokens actually evaluated (`timings.prompt_n`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt_n: Option<u32>,
    /// Tokens generated (`timings.predicted_n`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub predicted_n: Option<u32>,
}

impl ProviderTimings {
    /// `cache_n / (cache_n + prompt_n)` when the backend reports both counts.
    pub fn prompt_cache_hit_ratio(&self) -> Option<f64> {
        let cache = self.cache_n?;
        let prompt = self.prompt_n?;
        let total = cache.saturating_add(prompt);
        if total == 0 {
            return None;
        }
        Some(f64::from(cache) / f64::from(total))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ChatRole {
    User,
    Assistant,
    Tool,
}

impl ChatRole {
    pub fn as_str(self) -> &'static str {
        match self {
            ChatRole::User => "user",
            ChatRole::Assistant => "assistant",
            ChatRole::Tool => "tool",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ChatMessage {
    pub role: ChatRole,
    pub content: String,
}

impl ChatMessage {
    pub fn user(content: impl Into<String>) -> Self {
        Self {
            role: ChatRole::User,
            content: content.into(),
        }
    }

    pub fn assistant(content: impl Into<String>) -> Self {
        Self {
            role: ChatRole::Assistant,
            content: content.into(),
        }
    }

    pub fn tool(content: impl Into<String>) -> Self {
        Self {
            role: ChatRole::Tool,
            content: content.into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CompletionRequest {
    pub system: String,
    pub messages: Vec<ChatMessage>,
    pub max_tokens: u32,
    pub temperature: f32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tools: Vec<OpenAiToolDef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub response_format: Option<ResponseFormat>,
    /// Optional thinking-mode toggle for Qwen3/vLLM (`chat_template_kwargs.enable_thinking`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enable_thinking: Option<bool>,
}

impl CompletionRequest {
    pub fn new(system: impl Into<String>, user: impl Into<String>) -> Self {
        Self {
            system: system.into(),
            messages: vec![ChatMessage::user(user)],
            max_tokens: DEFAULT_MAX_TOKENS,
            temperature: 0.0,
            tools: Vec::new(),
            response_format: None,
            enable_thinking: None,
        }
    }

    pub fn with_message(mut self, role: ChatRole, content: impl Into<String>) -> Self {
        self.messages.push(ChatMessage {
            role,
            content: content.into(),
        });
        self
    }

    pub fn with_tools(mut self, tools: Vec<OpenAiToolDef>) -> Self {
        self.tools = tools;
        self
    }

    pub fn with_response_format(mut self, response_format: ResponseFormat) -> Self {
        self.response_format = Some(response_format);
        self
    }

    pub fn with_enable_thinking(mut self, enabled: bool) -> Self {
        self.enable_thinking = Some(enabled);
        self
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CompletionResponse {
    pub provider_id: String,
    pub content: String,
    pub estimated_tokens: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usage: Option<TokenUsage>,
    /// Optional llama-server `timings` block (`None` when the provider omits it).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timings: Option<ProviderTimings>,
    /// Hops that failed before this provider answered.
    pub fallbacks: Vec<ProviderFallback>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProviderFallback {
    pub from: String,
    pub to: String,
    pub reason: String,
}

/// Bounded channel capacity for one streaming completion.
pub const STREAM_CHANNEL_CAPACITY: usize = 32;

#[derive(Debug, Default)]
struct StreamSideState {
    usage: Option<TokenUsage>,
    tool_calls_json: Option<String>,
    timings: Option<ProviderTimings>,
}

/// Out-of-band metadata populated by a streaming provider before closing its delta sender.
#[derive(Debug, Default)]
pub struct StreamSideChannel {
    state: Mutex<StreamSideState>,
}

impl StreamSideChannel {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set_usage(&self, usage: TokenUsage) {
        if let Ok(mut guard) = self.state.lock() {
            guard.usage = Some(usage);
        }
    }

    pub fn set_tool_calls(&self, canonical_json: String) {
        if let Ok(mut guard) = self.state.lock() {
            guard.tool_calls_json = Some(canonical_json);
        }
    }

    pub fn set_timings(&self, timings: ProviderTimings) {
        if let Ok(mut guard) = self.state.lock() {
            guard.timings = Some(timings);
        }
    }

    pub fn reported_usage(&self) -> Option<TokenUsage> {
        self.state.lock().ok().and_then(|guard| guard.usage)
    }

    pub fn reported_timings(&self) -> Option<ProviderTimings> {
        self.state.lock().ok().and_then(|guard| guard.timings)
    }

    pub fn take_tool_calls(&self) -> Option<String> {
        self.state
            .lock()
            .ok()
            .and_then(|mut guard| guard.tool_calls_json.take())
    }
}

/// A completion that arrives as incremental deltas.
///
/// The channel is bounded, so a provider that produces faster than the caller consumes is
/// slowed down instead of growing memory without limit. Native `tool_calls` and `usage`
/// travel out-of-band via [StreamSideChannel] so text deltas never leak raw tool JSON.
#[derive(Debug)]
pub struct CompletionStream {
    provider_id: String,
    receiver: mpsc::Receiver<Result<String, TriageError>>,
    side: Arc<StreamSideChannel>,
    /// True when the stream was synthesized from a non-streaming `complete()` fallback
    /// (`SPEC-F5` `D1`: non-streaming fallbacks report `llm_ttft_ms = None` honestly).
    synthetic_non_streaming: bool,
}

impl CompletionStream {
    pub fn new(
        provider_id: impl Into<String>,
        receiver: mpsc::Receiver<Result<String, TriageError>>,
    ) -> Self {
        Self {
            provider_id: provider_id.into(),
            receiver,
            side: Arc::new(StreamSideChannel::new()),
            synthetic_non_streaming: false,
        }
    }

    /// Creates the bounded sender/receiver pair for one streamed completion.
    pub fn channel(
        provider_id: impl Into<String>,
    ) -> (mpsc::Sender<Result<String, TriageError>>, Self) {
        let (sender, _side, stream) = Self::channel_with_side(provider_id);
        (sender, stream)
    }

    /// Creates the bounded delta channel along with an out-of-band [StreamSideChannel].
    pub fn channel_with_side(
        provider_id: impl Into<String>,
    ) -> (
        mpsc::Sender<Result<String, TriageError>>,
        Arc<StreamSideChannel>,
        Self,
    ) {
        let (sender, receiver) = mpsc::channel(STREAM_CHANNEL_CAPACITY);
        let side = Arc::new(StreamSideChannel::new());
        let stream = Self {
            provider_id: provider_id.into(),
            receiver,
            side: Arc::clone(&side),
            synthetic_non_streaming: false,
        };
        (sender, side, stream)
    }

    /// A single-chunk stream, used by the default `complete` fallback.
    pub fn completed(provider_id: impl Into<String>, content: impl Into<String>) -> Self {
        let (sender, stream) = Self::channel(provider_id);
        let _ = sender.try_send(Ok(content.into()));
        drop(sender);
        stream.with_synthetic_non_streaming(true)
    }

    pub fn with_provider_id(mut self, provider_id: impl Into<String>) -> Self {
        self.provider_id = provider_id.into();
        self
    }

    /// Flags a stream synthesized from a single non-streaming `complete()` response so callers
    /// do not report full generation latency as `llm_ttft_ms`.
    pub fn with_synthetic_non_streaming(mut self, synthetic: bool) -> Self {
        self.synthetic_non_streaming = synthetic;
        self
    }

    /// Returns true when the stream came from the non-streaming fallback rather than incremental
    /// provider chunks.
    pub fn is_synthetic_non_streaming(&self) -> bool {
        self.synthetic_non_streaming
    }

    pub fn provider_id(&self) -> &str {
        &self.provider_id
    }

    pub fn reported_usage(&self) -> Option<TokenUsage> {
        self.side.reported_usage()
    }

    pub fn take_tool_calls(&self) -> Option<String> {
        self.side.take_tool_calls()
    }

    /// Optional llama-server `timings` reported out-of-band before the stream closed.
    pub fn reported_timings(&self) -> Option<ProviderTimings> {
        self.side.reported_timings()
    }

    /// The next delta, or `None` once the provider closed the stream.
    pub async fn next_chunk(&mut self) -> Option<Result<String, TriageError>> {
        self.receiver.recv().await
    }
}

/// The provider seam the agent loop talks to.
#[async_trait::async_trait]
pub trait TriageModelClient: Send + Sync {
    fn provider_id(&self) -> &'static str;
    async fn complete(&self, request: CompletionRequest)
        -> Result<CompletionResponse, TriageError>;
    /// A read-only preview must never start a fallback or write a fallback audit event.
    async fn complete_primary(
        &self,
        request: CompletionRequest,
    ) -> Result<CompletionResponse, TriageError> {
        self.complete(request).await
    }
    /// Streams the reply as incremental deltas.
    ///
    /// The default implementation falls back to [complete](Self::complete) and yields the
    /// whole content as one chunk, so every existing provider and test double keeps working
    /// without implementing streaming.
    async fn complete_stream(
        &self,
        request: CompletionRequest,
    ) -> Result<CompletionStream, TriageError> {
        let response = self.complete(request).await?;
        let (sender, side, stream) = CompletionStream::channel_with_side(response.provider_id);
        if let Some(usage) = response.usage {
            side.set_usage(usage);
        }
        if let Some(timings) = response.timings {
            side.set_timings(timings);
        }
        let _ = sender.try_send(Ok(response.content));
        drop(sender);
        Ok(stream.with_synthetic_non_streaming(true))
    }
    async fn health(&self) -> Result<(), TriageError>;
}

/// Ordered fallback chain with optional audit of every hop.
pub struct ProviderChain {
    clients: Vec<Arc<dyn TriageModelClient>>,
    audit: Option<Arc<dyn AuditSink>>,
}

impl ProviderChain {
    pub fn new(clients: Vec<Arc<dyn TriageModelClient>>) -> Self {
        Self {
            clients,
            audit: None,
        }
    }

    pub fn with_audit(mut self, audit: Arc<dyn AuditSink>) -> Self {
        self.audit = Some(audit);
        self
    }

    /// Appends the optional Jev hop only when E1 is enabled.
    pub fn with_optional_jev(mut self, e1_enabled: bool, client: Arc<JevClient>) -> Self {
        if let Some(hop) = optional_jev_hop(e1_enabled, client) {
            self.clients.push(hop);
        }
        self
    }

    pub fn provider_ids(&self) -> Vec<&'static str> {
        self.clients
            .iter()
            .map(|client| client.provider_id())
            .collect()
    }

    pub async fn complete(
        &self,
        request: CompletionRequest,
    ) -> Result<CompletionResponse, TriageError> {
        if self.clients.is_empty() {
            return Err(TriageError::new(
                TriageErrorCode::ProviderFallbackExhausted,
                "no model provider is configured",
            )
            .with_details(json!({ "attempts": 0, "fallbacks": [] })));
        }
        let mut fallbacks: Vec<ProviderFallback> = Vec::new();
        for (index, client) in self.clients.iter().enumerate() {
            match client.complete(request.clone()).await {
                Ok(mut response) => {
                    response.fallbacks = fallbacks;
                    return Ok(response);
                }
                Err(error) => {
                    let from = client.provider_id().to_string();
                    let to = self
                        .clients
                        .get(index + 1)
                        .map(|next| next.provider_id().to_string())
                        .unwrap_or_else(|| "none".to_string());
                    if let Some(audit) = &self.audit {
                        audit
                            .append(
                                AuditEvent::new(
                                    AuditEventKind::ProviderFallback,
                                    None,
                                    json!({
                                        "from": from,
                                        "to": to,
                                        "reason": error.code.as_str(),
                                    }),
                                )
                                .with_request_id(format!("provider-fallback-{}", index + 1)),
                            )
                            .await?;
                    }
                    fallbacks.push(ProviderFallback {
                        from,
                        to,
                        reason: error.code.as_str().to_string(),
                    });
                }
            }
        }
        Err(TriageError::new(
            TriageErrorCode::ProviderFallbackExhausted,
            "every model provider failed",
        )
        .with_details(json!({
            "attempts": self.clients.len(),
            "fallbacks": fallbacks,
        })))
    }

    /// Pre-first-chunk streaming failover: if hop `i` fails to open its stream (transport,
    /// timeout, or non-2xx status), audits `ProviderFallback` and tries hop `i + 1`.
    pub async fn complete_stream_chain(
        &self,
        request: CompletionRequest,
    ) -> Result<CompletionStream, TriageError> {
        if self.clients.is_empty() {
            return Err(TriageError::new(
                TriageErrorCode::ProviderFallbackExhausted,
                "no model provider is configured",
            )
            .with_details(json!({ "attempts": 0, "fallbacks": [] })));
        }
        let mut fallbacks: Vec<ProviderFallback> = Vec::new();
        for (index, client) in self.clients.iter().enumerate() {
            match client.complete_stream(request.clone()).await {
                Ok(stream) => return Ok(stream),
                Err(error) => {
                    let from = client.provider_id().to_string();
                    let to = self
                        .clients
                        .get(index + 1)
                        .map(|next| next.provider_id().to_string())
                        .unwrap_or_else(|| "none".to_string());
                    if let Some(audit) = &self.audit {
                        audit
                            .append(
                                AuditEvent::new(
                                    AuditEventKind::ProviderFallback,
                                    None,
                                    json!({
                                        "from": from,
                                        "to": to,
                                        "reason": error.code.as_str(),
                                    }),
                                )
                                .with_request_id(format!("provider-stream-fallback-{}", index + 1)),
                            )
                            .await?;
                    }
                    fallbacks.push(ProviderFallback {
                        from,
                        to,
                        reason: error.code.as_str().to_string(),
                    });
                }
            }
        }
        Err(TriageError::new(
            TriageErrorCode::ProviderFallbackExhausted,
            "every model provider failed",
        )
        .with_details(json!({
            "attempts": self.clients.len(),
            "fallbacks": fallbacks,
        })))
    }
}

#[async_trait::async_trait]
impl TriageModelClient for ProviderChain {
    fn provider_id(&self) -> &'static str {
        PROVIDER_CHAIN
    }

    async fn complete(
        &self,
        request: CompletionRequest,
    ) -> Result<CompletionResponse, TriageError> {
        ProviderChain::complete(self, request).await
    }

    async fn complete_primary(
        &self,
        request: CompletionRequest,
    ) -> Result<CompletionResponse, TriageError> {
        self.clients
            .first()
            .ok_or_else(|| TriageError::new(TriageErrorCode::ModelUnavailable, "no primary model"))?
            .complete_primary(request)
            .await
    }

    async fn complete_stream(
        &self,
        request: CompletionRequest,
    ) -> Result<CompletionStream, TriageError> {
        self.complete_stream_chain(request).await
    }

    async fn health(&self) -> Result<(), TriageError> {
        for client in &self.clients {
            if client.health().await.is_ok() {
                return Ok(());
            }
        }
        Err(TriageError::new(
            TriageErrorCode::ProviderFallbackExhausted,
            "no healthy model provider in chain",
        ))
    }
}
