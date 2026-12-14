//! Minimal rig-core adapter (Spike S5).
//!
//! rig-core 0.47.1 is compiled here for its provider-agnostic request contract only: the
//! prompt is built as a rig CompletionRequest, validated with rig's own message rules, then
//! normalised back and sent through the hardened OpenAI-compatible transport. rig's own
//! HTTP transport is deliberately not used: it wraps reqwest 0.13 with a process-wide
//! shared client, which would bypass build_outbound_client (no_proxy + redirect none).
//! Spike evidence is recorded in tasks/plan-triage-engine-api.md.

use rig_core::completion::{CompletionRequest as RigRequest, Message as RigMessage};

use crate::error::{TriageError, TriageErrorCode};

use super::local::LocalModelClient;
use super::{
    ChatMessage, ChatRole, CompletionRequest, CompletionResponse, CompletionStream,
    TriageModelClient, PROVIDER_LOCAL_RIG,
};

pub struct RigAdapter {
    inner: LocalModelClient,
}

impl RigAdapter {
    pub fn new(inner: LocalModelClient) -> Self {
        Self { inner }
    }

    pub fn inner(&self) -> &LocalModelClient {
        &self.inner
    }

    /// Canonical rig request for the engine prompt (system preamble + history + prompt).
    pub fn build_rig_request(request: &CompletionRequest) -> RigRequest {
        let mut messages = request.messages.iter();
        let Some(first) = messages.next() else {
            return RigRequest::new(RigMessage::user(""));
        };
        let mut rig = if matches!(first.role, ChatRole::User | ChatRole::Tool) {
            RigRequest::new(RigMessage::user(first.content.clone()))
        } else {
            RigRequest::new(RigMessage::assistant(first.content.clone()))
        };
        for message in messages {
            rig = match message.role {
                ChatRole::User | ChatRole::Tool => {
                    rig.message(RigMessage::user(message.content.clone()))
                }
                ChatRole::Assistant => rig.message(RigMessage::assistant(message.content.clone())),
            };
        }
        if !request.system.trim().is_empty() {
            rig = rig.preamble(request.system.clone());
        }
        rig.temperature(f64::from(request.temperature))
            .max_tokens(u64::from(request.max_tokens))
    }

    /// Reads the validated rig request back into the engine request type.
    pub fn from_rig_request(
        rig: &RigRequest,
        max_tokens: u32,
        temperature: f32,
    ) -> Result<CompletionRequest, TriageError> {
        let mut system = String::new();
        let mut messages: Vec<ChatMessage> = Vec::new();
        for message in &rig.chat_history {
            match message.as_ref() {
                RigMessage::System { content } => {
                    if system.is_empty() {
                        system.push_str(content);
                    } else {
                        messages.push(ChatMessage::user(content.clone()));
                    }
                }
                RigMessage::User { content } => {
                    let text = content
                        .iter()
                        .filter_map(|part| part.as_text())
                        .collect::<Vec<_>>()
                        .join("\n");
                    if !text.is_empty() {
                        messages.push(ChatMessage::user(text));
                    }
                }
                RigMessage::Assistant(assistant) => {
                    let text = assistant
                        .content
                        .iter()
                        .filter_map(|part| part.as_text())
                        .collect::<Vec<_>>()
                        .join("\n");
                    if !text.is_empty() {
                        messages.push(ChatMessage::assistant(text));
                    }
                }
            }
        }
        if messages.is_empty() {
            return Err(TriageError::new(
                TriageErrorCode::InvalidArgument,
                "rig request carries no user or assistant message",
            ));
        }
        Ok(CompletionRequest {
            system,
            messages,
            max_tokens,
            temperature,
            tools: Vec::new(),
            response_format: None,
            enable_thinking: None,
        })
    }

    fn normalize(&self, request: CompletionRequest) -> Result<CompletionRequest, TriageError> {
        let rig = Self::build_rig_request(&request);
        rig.validate_message_content().map_err(|_| {
            TriageError::new(
                TriageErrorCode::InvalidArgument,
                "rig request failed its message-content validation",
            )
        })?;
        let mut normalized = Self::from_rig_request(&rig, request.max_tokens, request.temperature)?;
        normalized.tools = request.tools;
        normalized.response_format = request.response_format;
        normalized.enable_thinking = request.enable_thinking;
        Ok(normalized)
    }
}

#[async_trait::async_trait]
impl TriageModelClient for RigAdapter {
    fn provider_id(&self) -> &'static str {
        PROVIDER_LOCAL_RIG
    }

    async fn complete(
        &self,
        request: CompletionRequest,
    ) -> Result<CompletionResponse, TriageError> {
        let normalized = self.normalize(request)?;
        let mut response = self.inner.complete(normalized).await?;
        response.provider_id = PROVIDER_LOCAL_RIG.to_string();
        Ok(response)
    }

    async fn complete_stream(
        &self,
        request: CompletionRequest,
    ) -> Result<CompletionStream, TriageError> {
        let normalized = self.normalize(request)?;
        let stream = self.inner.complete_stream(normalized).await?;
        Ok(stream.with_provider_id(PROVIDER_LOCAL_RIG))
    }

    async fn health(&self) -> Result<(), TriageError> {
        self.inner.health().await
    }
}
