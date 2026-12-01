//! Provider fallback chain (spec §6.6).
//!
//! Order: local mistral.rs (rig adapter) -> optional OpenAI-compatible local server -> Jev
//! E1 only when explicitly enabled. Every failed hop produces a notice and an audit record;
//! when every hop fails the request ends with PROVIDER_FALLBACK_EXHAUSTED.

pub mod jev;
pub mod local;
pub mod rig_adapter;

use std::sync::Arc;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;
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
pub const DEFAULT_MAX_TOKENS: u32 = 1_024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ChatRole {
    User,
    Assistant,
}

impl ChatRole {
    pub fn as_str(self) -> &'static str {
        match self {
            ChatRole::User => "user",
            ChatRole::Assistant => "assistant",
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
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CompletionRequest {
    pub system: String,
    pub messages: Vec<ChatMessage>,
    pub max_tokens: u32,
    pub temperature: f32,
}

impl CompletionRequest {
    pub fn new(system: impl Into<String>, user: impl Into<String>) -> Self {
        Self {
            system: system.into(),
            messages: vec![ChatMessage::user(user)],
            max_tokens: DEFAULT_MAX_TOKENS,
            temperature: 0.0,
        }
    }

    pub fn with_message(mut self, role: ChatRole, content: impl Into<String>) -> Self {
        self.messages.push(ChatMessage {
            role,
            content: content.into(),
        });
        self
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CompletionResponse {
    pub provider_id: String,
    pub content: String,
    pub estimated_tokens: u32,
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

/// A completion that arrives as incremental deltas.
///
/// The channel is bounded, so a provider that produces faster than the caller consumes is
/// slowed down instead of growing memory without limit.
#[derive(Debug)]
pub struct CompletionStream {
    provider_id: String,
    receiver: mpsc::Receiver<Result<String, TriageError>>,
}

impl CompletionStream {
    pub fn new(
        provider_id: impl Into<String>,
        receiver: mpsc::Receiver<Result<String, TriageError>>,
    ) -> Self {
        Self {
            provider_id: provider_id.into(),
            receiver,
        }
    }

    /// Creates the bounded sender/receiver pair for one streamed completion.
    pub fn channel(
        provider_id: impl Into<String>,
    ) -> (mpsc::Sender<Result<String, TriageError>>, Self) {
        let (sender, receiver) = mpsc::channel(STREAM_CHANNEL_CAPACITY);
        (sender, Self::new(provider_id, receiver))
    }

    /// A single-chunk stream, used by the default `complete` fallback.
    pub fn completed(provider_id: impl Into<String>, content: impl Into<String>) -> Self {
        let (sender, stream) = Self::channel(provider_id);
        let _ = sender.try_send(Ok(content.into()));
        drop(sender);
        stream
    }

    pub fn provider_id(&self) -> &str {
        &self.provider_id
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
        Ok(CompletionStream::completed(
            response.provider_id,
            response.content,
        ))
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
}
