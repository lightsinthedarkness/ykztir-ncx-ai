//! OpenAI-compatible local model client (mistral.rs, vLLM or Ollama).
//!
//! Every request goes through the hardened outbound client, one invalid-JSON reply is
//! repaired by retrying once (spec §6.6), and transport/5xx failures go straight to the
//! provider chain so the next hop can answer.

use std::fmt;

use serde::Deserialize;
use tokio::sync::mpsc;

use crate::error::{TriageError, TriageErrorCode};
use crate::http_client::{build_outbound_client, read_bounded_body, OutboundClientConfig};

use super::{
    CompletionRequest, CompletionResponse, CompletionStream, TriageModelClient,
    PROVIDER_LOCAL_OPENAI,
};

pub const DEFAULT_COMPLETION_PATH: &str = "/v1/chat/completions";
pub const DEFAULT_HEALTH_PATH: &str = "/health";
pub const MAX_MODEL_REPLY_BYTES: usize = 256 * 1024;
/// Hard bound on the raw SSE bytes (JSON framing and keepalives included). The assistant
/// content has its own, tighter bound equal to `MAX_MODEL_REPLY_BYTES`: bounding the wire
/// at the content size would reject a perfectly valid answer because every token also
/// carries a JSON envelope.
pub const MAX_STREAM_WIRE_BYTES: usize = 2 * 1024 * 1024;
/// One SSE line longer than this is a malformed stream, not a token delta.
pub const MAX_STREAM_LINE_BYTES: usize = 8 * 1024;
/// One repair attempt means at most two sends for a malformed reply.
pub const JSON_REPAIR_ATTEMPTS: u8 = 1;

#[derive(Clone)]
pub struct OpenAiCompatConfig {
    pub base_url: String,
    pub model: String,
    pub api_key: Option<String>,
}

impl fmt::Debug for OpenAiCompatConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OpenAiCompatConfig")
            .field("base_url", &self.base_url)
            .field("model", &self.model)
            .field("api_key", &self.api_key.as_ref().map(|_| "<REDACTED>"))
            .finish()
    }
}

impl OpenAiCompatConfig {
    pub fn new(base_url: impl Into<String>, model: impl Into<String>) -> Self {
        Self {
            base_url: base_url.into(),
            model: model.into(),
            api_key: None,
        }
    }

    pub fn with_api_key(mut self, api_key: impl Into<String>) -> Self {
        self.api_key = Some(api_key.into());
        self
    }

    pub fn validate(&self) -> Result<(), TriageError> {
        if self.base_url != self.base_url.trim()
            || self.base_url.chars().any(char::is_whitespace)
            || !(self.base_url.starts_with("https://") || self.base_url.starts_with("http://"))
        {
            return Err(TriageError::new(
                TriageErrorCode::ConfigInvalid,
                "local model base_url must be an http(s) URL without whitespace",
            ));
        }
        let host = self
            .base_url
            .trim_start_matches("https://")
            .trim_start_matches("http://")
            .trim_start_matches('/');
        if host.is_empty() {
            return Err(TriageError::new(
                TriageErrorCode::ConfigInvalid,
                "local model base_url must name a host",
            ));
        }
        if self.model.trim().is_empty() || self.model != self.model.trim() {
            return Err(TriageError::new(
                TriageErrorCode::ConfigInvalid,
                "local model id must be non-empty and trimmed",
            ));
        }
        if let Some(api_key) = &self.api_key {
            if api_key.trim().is_empty() || api_key != api_key.trim() {
                return Err(TriageError::new(
                    TriageErrorCode::ConfigInvalid,
                    "local model api_key must be non-empty and trimmed when set",
                ));
            }
        }
        Ok(())
    }
}

#[derive(Debug, Deserialize)]
struct ChatResponse {
    #[serde(default)]
    choices: Vec<ChatChoice>,
    #[serde(default)]
    usage: Option<ChatUsage>,
}

#[derive(Debug, Deserialize)]
struct ChatChoice {
    message: ChatReplyMessage,
}

#[derive(Debug, Deserialize)]
struct ChatReplyMessage {
    #[serde(default)]
    content: Option<String>,
}

#[derive(Debug, Deserialize)]
struct ChatUsage {
    #[serde(default)]
    total_tokens: Option<u32>,
}

#[derive(Debug, Deserialize)]
struct StreamResponse {
    #[serde(default)]
    choices: Vec<StreamChoice>,
}

#[derive(Debug, Deserialize)]
struct StreamChoice {
    #[serde(default)]
    delta: StreamDelta,
}

#[derive(Debug, Deserialize, Default)]
struct StreamDelta {
    #[serde(default)]
    content: Option<String>,
}

enum AttemptError {
    /// A 2xx reply whose shape was unusable: worth exactly one repair attempt.
    Retryable(TriageError),
    /// Nothing to repair: transport, status or bounds failure.
    Fatal(TriageError),
}

impl AttemptError {
    fn retryable(message: impl Into<String>) -> Self {
        AttemptError::Retryable(TriageError::new(TriageErrorCode::ModelUnavailable, message))
    }

    fn fatal(message: impl Into<String>) -> Self {
        AttemptError::Fatal(TriageError::new(TriageErrorCode::ModelUnavailable, message))
    }
}

pub struct LocalModelClient {
    http: reqwest::Client,
    config: OpenAiCompatConfig,
}

impl fmt::Debug for LocalModelClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LocalModelClient")
            .field("config", &self.config)
            .finish_non_exhaustive()
    }
}

impl LocalModelClient {
    pub fn new(
        config: OpenAiCompatConfig,
        outbound: &OutboundClientConfig,
    ) -> Result<Self, TriageError> {
        config.validate()?;
        let http = build_outbound_client(outbound)?;
        Ok(Self { http, config })
    }

    pub fn config(&self) -> &OpenAiCompatConfig {
        &self.config
    }

    fn request_body(&self, request: &CompletionRequest, stream: bool) -> serde_json::Value {
        let mut messages: Vec<serde_json::Value> = Vec::with_capacity(request.messages.len() + 1);
        if !request.system.trim().is_empty() {
            messages.push(serde_json::json!({ "role": "system", "content": request.system }));
        }
        for message in &request.messages {
            messages.push(serde_json::json!({
                "role": message.role.as_str(),
                "content": message.content,
            }));
        }
        let mut body = serde_json::json!({
            "model": self.config.model,
            "messages": messages,
            "max_tokens": request.max_tokens,
            "temperature": request.temperature,
        });
        if stream {
            body["stream"] = serde_json::json!(true);
        }
        body
    }

    /// Sends the streaming request and returns the open SSE response.
    ///
    /// Status and transport failures are synchronous, so the caller can still fall back to
    /// the next provider before any delta was handed to the caller.
    async fn open_stream(
        &self,
        request: &CompletionRequest,
    ) -> Result<reqwest::Response, TriageError> {
        let url = format!(
            "{}{DEFAULT_COMPLETION_PATH}",
            self.config.base_url.trim_end_matches('/')
        );
        let mut builder = self.http.post(&url).json(&self.request_body(request, true));
        if let Some(api_key) = &self.config.api_key {
            builder = builder.header(reqwest::header::AUTHORIZATION, format!("Bearer {api_key}"));
        }
        let response = builder.send().await.map_err(|_| {
            TriageError::new(
                TriageErrorCode::ModelUnavailable,
                "local model stream request failed",
            )
        })?;
        let status = response.status();
        if !status.is_success() {
            return Err(TriageError::new(
                TriageErrorCode::ModelUnavailable,
                format!("local model returned HTTP {}", status.as_u16()),
            ));
        }
        Ok(response)
    }

    async fn post_once(&self, request: &CompletionRequest) -> Result<(String, u32), AttemptError> {
        let url = format!(
            "{}{DEFAULT_COMPLETION_PATH}",
            self.config.base_url.trim_end_matches('/')
        );
        let mut builder = self
            .http
            .post(&url)
            .json(&self.request_body(request, false));
        if let Some(api_key) = &self.config.api_key {
            builder = builder.header(reqwest::header::AUTHORIZATION, format!("Bearer {api_key}"));
        }
        let mut response = builder
            .send()
            .await
            .map_err(|_| AttemptError::fatal("local model request failed"))?;
        let status = response.status();
        if !status.is_success() {
            return Err(AttemptError::fatal(format!(
                "local model returned HTTP {}",
                status.as_u16()
            )));
        }
        let bytes = read_bounded_body(&mut response, MAX_MODEL_REPLY_BYTES)
            .await
            .map_err(|error| match error.code {
                TriageErrorCode::PayloadTooLarge => {
                    AttemptError::fatal("local model reply exceeded the response bound")
                }
                _ => AttemptError::fatal("local model reply was unreadable"),
            })?;
        let parsed: ChatResponse = serde_json::from_slice(&bytes)
            .map_err(|_| AttemptError::retryable("local model reply was not valid JSON"))?;
        let content = parsed
            .choices
            .first()
            .and_then(|choice| choice.message.content.as_deref())
            .unwrap_or("")
            .trim()
            .to_string();
        if content.is_empty() {
            return Err(AttemptError::retryable(
                "local model reply carried no assistant content",
            ));
        }
        let tokens = parsed
            .usage
            .and_then(|usage| usage.total_tokens)
            .unwrap_or_else(|| estimate_tokens(&content));
        Ok((content, tokens))
    }
}

#[async_trait::async_trait]
impl TriageModelClient for LocalModelClient {
    fn provider_id(&self) -> &'static str {
        PROVIDER_LOCAL_OPENAI
    }

    async fn complete(
        &self,
        request: CompletionRequest,
    ) -> Result<CompletionResponse, TriageError> {
        let mut attempts = 0u8;
        loop {
            match self.post_once(&request).await {
                Ok((content, tokens)) => {
                    return Ok(CompletionResponse {
                        provider_id: PROVIDER_LOCAL_OPENAI.to_string(),
                        content,
                        estimated_tokens: tokens,
                        fallbacks: Vec::new(),
                    })
                }
                Err(AttemptError::Fatal(error)) => return Err(error),
                Err(AttemptError::Retryable(error)) => {
                    if attempts >= JSON_REPAIR_ATTEMPTS {
                        return Err(error);
                    }
                    attempts += 1;
                }
            }
        }
    }

    async fn complete_stream(
        &self,
        request: CompletionRequest,
    ) -> Result<CompletionStream, TriageError> {
        let response = self.open_stream(&request).await?;
        let (sender, stream) = CompletionStream::channel(PROVIDER_LOCAL_OPENAI);
        tokio::spawn(async move {
            pump_sse(response, sender).await;
        });
        Ok(stream)
    }

    async fn health(&self) -> Result<(), TriageError> {
        let url = format!(
            "{}{DEFAULT_HEALTH_PATH}",
            self.config.base_url.trim_end_matches('/')
        );
        let response = self.http.get(&url).send().await.map_err(|_| {
            TriageError::new(
                TriageErrorCode::ModelUnavailable,
                "local model is unreachable",
            )
        })?;
        if response.status().is_success() {
            Ok(())
        } else {
            Err(TriageError::new(
                TriageErrorCode::ModelUnavailable,
                "local model health check failed",
            ))
        }
    }
}

/// Reads one OpenAI-compatible SSE stream into the bounded delta channel.
///
/// The assistant content stays inside the same `MAX_MODEL_REPLY_BYTES` bound as the JSON
/// path, the raw wire stays inside `MAX_STREAM_WIRE_BYTES`, a line that exceeds
/// `MAX_STREAM_LINE_BYTES` is rejected, and a stream that closes before `[DONE]` is a
/// truncated reply rather than a short answer.
async fn pump_sse(
    mut response: reqwest::Response,
    sender: mpsc::Sender<Result<String, TriageError>>,
) {
    let mut raw_bytes: usize = 0;
    let mut content_bytes: usize = 0;
    let mut buffer: Vec<u8> = Vec::new();
    let mut saw_content = false;
    let mut finished = false;

    'outer: loop {
        let chunk = match response.chunk().await {
            Ok(Some(chunk)) => chunk,
            Ok(None) => break,
            Err(_) => {
                stream_failure(&sender, "local model stream failed").await;
                return;
            }
        };
        raw_bytes = raw_bytes.saturating_add(chunk.len());
        if raw_bytes > MAX_STREAM_WIRE_BYTES {
            stream_failure(&sender, "local model stream exceeded the wire bound").await;
            return;
        }
        buffer.extend_from_slice(&chunk);
        while let Some(position) = buffer.iter().position(|byte| *byte == b'\n') {
            let mut line: Vec<u8> = buffer.drain(..=position).collect();
            line.pop();
            if line.last() == Some(&b'\r') {
                line.pop();
            }
            if line.len() > MAX_STREAM_LINE_BYTES {
                stream_failure(&sender, "local model stream line exceeded the bound").await;
                return;
            }
            let Ok(text) = std::str::from_utf8(&line) else {
                stream_failure(&sender, "local model stream was not valid UTF-8").await;
                return;
            };
            let Some(payload) = text.strip_prefix("data:") else {
                continue;
            };
            let payload = payload.trim();
            if payload.is_empty() {
                continue;
            }
            if payload == "[DONE]" {
                finished = true;
                break 'outer;
            }
            let Ok(parsed) = serde_json::from_str::<StreamResponse>(payload) else {
                stream_failure(&sender, "local model stream carried invalid JSON").await;
                return;
            };
            if let Some(content) = parsed
                .choices
                .first()
                .and_then(|choice| choice.delta.content.as_deref())
            {
                if !content.trim().is_empty() {
                    saw_content = true;
                }
                if !content.is_empty() {
                    content_bytes = content_bytes.saturating_add(content.len());
                    if content_bytes > MAX_MODEL_REPLY_BYTES {
                        stream_failure(&sender, "local model stream exceeded the response bound")
                            .await;
                        return;
                    }
                    if sender.send(Ok(content.to_string())).await.is_err() {
                        return;
                    }
                }
            }
        }
        // Fail fast on a line that never terminates instead of buffering up to the wire
        // bound before noticing it is not a valid SSE line.
        if buffer.len() > MAX_STREAM_LINE_BYTES {
            stream_failure(&sender, "local model stream line exceeded the bound").await;
            return;
        }
    }

    if !finished {
        stream_failure(&sender, "local model stream ended before [DONE]").await;
        return;
    }
    if !saw_content {
        stream_failure(&sender, "local model stream carried no assistant content").await;
    }
}

async fn stream_failure(sender: &mpsc::Sender<Result<String, TriageError>>, message: &str) {
    let _ = sender
        .send(Err(TriageError::new(
            TriageErrorCode::ModelUnavailable,
            message,
        )))
        .await;
}

fn estimate_tokens(text: &str) -> u32 {
    u32::try_from(text.chars().count().div_ceil(4)).unwrap_or(u32::MAX)
}
