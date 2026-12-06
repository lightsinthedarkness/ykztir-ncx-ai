//! OpenTelemetry wiring and attribute redaction (spec §10).
//!
//! The exporter uses OTLP/HTTP with the reqwest-rustls client (zero OpenSSL). When no
//! endpoint is configured the initializer is a no-op, so offline tests and local runs never
//! touch the network. Attributes are scrubbed, capped at 2 KiB, and forbidden keys are
//! dropped before they can reach a span, a log or a trace payload.

use std::time::Duration;

use opentelemetry_http::{Bytes, HttpClient, Request, Response};
use opentelemetry_otlp::{WithExportConfig, WithHttpConfig};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use sop_core::scrub_secrets;

use crate::agent::provider::TokenUsage;
use crate::error::{TriageError, TriageErrorCode};
use crate::http_client::{read_bounded_body, OutboundClientConfig};

pub const MAX_OTLP_RESPONSE_BYTES: usize = 64 * 1024;

/// OTLP 0.33 uses reqwest 0.13 while the engine's shared client is 0.12, so the hardened
/// client is adapted to the `HttpClient` port instead of opening a second, unhardened one.
#[derive(Debug, Clone)]
struct HardenedOtlpClient {
    client: reqwest::Client,
}

impl HardenedOtlpClient {
    fn new(client: reqwest::Client) -> Self {
        Self { client }
    }
}

#[async_trait::async_trait]
impl HttpClient for HardenedOtlpClient {
    async fn send_bytes(
        &self,
        request: Request<Bytes>,
    ) -> Result<Response<Bytes>, opentelemetry_http::HttpError> {
        let (parts, body) = request.into_parts();
        let url = reqwest::Url::parse(&parts.uri.to_string())?;
        let method = reqwest::Method::from_bytes(parts.method.as_str().as_bytes())?;
        let mut builder = self.client.request(method, url);
        for (name, value) in parts.headers.iter() {
            builder = builder.header(name, value);
        }
        let mut response = builder.body(body.to_vec()).send().await?;
        let status = response.status();
        let headers = response.headers().clone();
        let bytes = read_bounded_body(&mut response, MAX_OTLP_RESPONSE_BYTES)
            .await
            .map_err(|err| std::io::Error::other(err.message))?;
        let mut out = Response::builder().status(status);
        for (name, value) in headers.iter() {
            out = out.header(name, value);
        }
        Ok(out.body(Bytes::from(bytes))?)
    }
}

pub const MAX_ATTRIBUTE_BYTES: usize = 2 * 1024;
pub const DEFAULT_SERVICE_NAME: &str = "triage-engine";
pub const OTLP_TIMEOUT_SECS: u64 = 5;

/// Keys whose values must never leave the process.
pub const FORBIDDEN_ATTRIBUTE_MARKERS: [&str; 13] = [
    "authorization",
    "cookie",
    "password",
    "passwd",
    "secret",
    "token",
    "api_key",
    "apikey",
    "private_key",
    "credential",
    "log_paste",
    "prompt",
    "chat",
];

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TelemetryConfig {
    pub otlp_endpoint: Option<String>,
    pub service_name: String,
    pub sample_ratio: f32,
    pub langfuse_host: Option<String>,
    pub redact_content: bool,
}

impl Default for TelemetryConfig {
    fn default() -> Self {
        Self {
            otlp_endpoint: None,
            service_name: DEFAULT_SERVICE_NAME.to_string(),
            sample_ratio: 1.0,
            langfuse_host: None,
            redact_content: true,
        }
    }
}

impl TelemetryConfig {
    pub fn validate(&self) -> Result<(), TriageError> {
        if self.service_name.trim().is_empty() || self.service_name != self.service_name.trim() {
            return Err(TriageError::new(
                TriageErrorCode::ConfigInvalid,
                "telemetry service_name must be non-empty and trimmed",
            ));
        }
        if !self.sample_ratio.is_finite() || !(0.0..=1.0).contains(&self.sample_ratio) {
            return Err(TriageError::new(
                TriageErrorCode::ConfigInvalid,
                "telemetry sample_ratio must be finite and within 0.0..=1.0",
            ));
        }
        for (name, endpoint) in [
            ("OTLP endpoint", self.otlp_endpoint.as_deref()),
            ("Langfuse host", self.langfuse_host.as_deref()),
        ] {
            if let Some(value) = endpoint {
                if value != value.trim()
                    || value.chars().any(char::is_whitespace)
                    || !(value.starts_with("https://") || value.starts_with("http://"))
                {
                    return Err(TriageError::new(
                        TriageErrorCode::ConfigInvalid,
                        format!("{name} must be a trimmed http(s) URL"),
                    ));
                }
            }
        }
        Ok(())
    }
}

/// Keeps the tracer provider alive for the process lifetime and flushes on drop.
pub struct TelemetryGuard {
    provider: Option<opentelemetry_sdk::trace::SdkTracerProvider>,
}

impl TelemetryGuard {
    pub fn is_active(&self) -> bool {
        self.provider.is_some()
    }
}

impl Drop for TelemetryGuard {
    fn drop(&mut self) {
        if let Some(provider) = self.provider.take() {
            let _ = provider.shutdown();
        }
    }
}

/// Initializes OTLP tracing when configured; a no-op otherwise.
pub fn init_telemetry(config: &TelemetryConfig) -> Result<TelemetryGuard, TriageError> {
    config.validate()?;
    let Some(endpoint) = config.otlp_endpoint.clone() else {
        return Ok(TelemetryGuard { provider: None });
    };
    let otlp_http =
        crate::http_client::build_pinned_local_client(&endpoint, &OutboundClientConfig::default())?;
    let exporter = opentelemetry_otlp::SpanExporter::builder()
        .with_http()
        .with_http_client(HardenedOtlpClient::new(otlp_http))
        .with_endpoint(endpoint)
        .with_protocol(opentelemetry_otlp::Protocol::HttpBinary)
        .with_timeout(Duration::from_secs(OTLP_TIMEOUT_SECS))
        .build()
        .map_err(|_| {
            TriageError::new(
                TriageErrorCode::ConfigInvalid,
                "failed to build the OTLP span exporter",
            )
        })?;
    let resource = opentelemetry_sdk::Resource::builder()
        .with_service_name(config.service_name.clone())
        .build();
    let provider = opentelemetry_sdk::trace::SdkTracerProvider::builder()
        .with_sampler(opentelemetry_sdk::trace::Sampler::TraceIdRatioBased(
            f64::from(config.sample_ratio),
        ))
        .with_batch_exporter(exporter)
        .with_resource(resource)
        .build();
    opentelemetry::global::set_tracer_provider(provider.clone());
    Ok(TelemetryGuard {
        provider: Some(provider),
    })
}

/// Exact numeric GenAI semantic convention keys allowed despite containing `"prompt"` / `"token"`.
pub const ALLOWED_GENAI_USAGE_KEYS: [&str; 3] = [
    "gen_ai.usage.prompt_tokens",
    "gen_ai.usage.completion_tokens",
    "gen_ai.usage.total_tokens",
];

/// Returns true when the key must never be recorded.
pub fn is_forbidden_attribute(key: &str) -> bool {
    let lower = key.to_ascii_lowercase();
    if lower == "db.query" || ALLOWED_GENAI_USAGE_KEYS.contains(&lower.as_str()) {
        return false;
    }
    FORBIDDEN_ATTRIBUTE_MARKERS
        .iter()
        .any(|marker| lower.contains(marker))
        || lower.contains("url")
}

/// Scrubs values and drops forbidden keys; every surviving value is capped at 2 KiB.
pub fn sanitized_attributes<I>(attributes: I) -> Vec<(String, String)>
where
    I: IntoIterator<Item = (String, String)>,
{
    attributes
        .into_iter()
        .filter(|(key, _)| !is_forbidden_attribute(key))
        .map(|(key, value)| {
            let scrubbed = scrub_secrets(&value);
            let mut capped = String::new();
            for ch in scrubbed.chars() {
                if capped.len() + ch.len_utf8() > MAX_ATTRIBUTE_BYTES {
                    break;
                }
                capped.push(ch);
            }
            (key, capped)
        })
        .collect()
}

/// A database span carries the statement name only, never SQL or parameters.
pub fn db_query_attributes(statement_name: &str) -> Vec<(String, String)> {
    sanitized_attributes(vec![(
        "statement_name".to_string(),
        statement_name.to_string(),
    )])
}

/// Typed GenAI attributes for one `llm.completion` child span (never accepts raw prompt/chat text).
pub fn llm_completion_attributes(
    provider_id: &str,
    usage: Option<TokenUsage>,
    ttft_ms: Option<u64>,
    duration_ms: u64,
    steps: u8,
) -> Vec<(String, String)> {
    let mut raw = vec![
        ("gen_ai.provider".to_string(), provider_id.to_string()),
        ("llm.duration_ms".to_string(), duration_ms.to_string()),
        ("llm.steps".to_string(), steps.to_string()),
    ];
    if let Some(ttft) = ttft_ms {
        raw.push(("llm.ttft_ms".to_string(), ttft.to_string()));
    }
    if let Some(u) = usage {
        raw.push((
            "gen_ai.usage.prompt_tokens".to_string(),
            u.prompt_tokens.to_string(),
        ));
        raw.push((
            "gen_ai.usage.completion_tokens".to_string(),
            u.completion_tokens.to_string(),
        ));
        raw.push((
            "gen_ai.usage.total_tokens".to_string(),
            u.total_tokens.to_string(),
        ));
    }
    sanitized_attributes(raw)
}

/// Typed attributes for one `triage.router` child span.
pub fn router_span_attributes(
    stage: &str,
    refusal: Option<&str>,
    duration_ms: u64,
) -> Vec<(String, String)> {
    sanitized_attributes(vec![
        ("router.stage".to_string(), stage.to_string()),
        (
            "router.refusal".to_string(),
            refusal.unwrap_or("none").to_string(),
        ),
        ("router.duration_ms".to_string(), duration_ms.to_string()),
    ])
}

/// Typed attributes for one `retrieval.hybrid` child span.
pub fn retrieval_span_attributes(
    status: &str,
    hits: usize,
    duration_ms: u64,
) -> Vec<(String, String)> {
    sanitized_attributes(vec![
        ("retrieval.status".to_string(), status.to_string()),
        ("retrieval.hits".to_string(), hits.to_string()),
        ("retrieval.duration_ms".to_string(), duration_ms.to_string()),
    ])
}

/// Typed error attributes attached to child/parent spans before closing on an error path.
pub fn span_error_attributes(error_code: &str, duration_ms: u64) -> Vec<(String, String)> {
    sanitized_attributes(vec![
        ("error.code".to_string(), error_code.to_string()),
        ("error.duration_ms".to_string(), duration_ms.to_string()),
    ])
}

/// Typed attributes for one `triage.verifier` child span (never accepts raw prompt/draft text).
pub fn verifier_span_attributes(
    grounded: bool,
    repaired: bool,
    zero_db_blocked: bool,
    unverified_fallback: bool,
    unsupported_count: usize,
    duration_ms: u64,
) -> Vec<(String, String)> {
    sanitized_attributes(vec![
        ("verifier.grounded".to_string(), grounded.to_string()),
        ("verifier.repaired".to_string(), repaired.to_string()),
        (
            "verifier.zero_db_blocked".to_string(),
            zero_db_blocked.to_string(),
        ),
        (
            "verifier.unverified_fallback".to_string(),
            unverified_fallback.to_string(),
        ),
        (
            "verifier.unsupported_count".to_string(),
            unsupported_count.to_string(),
        ),
        ("verifier.duration_ms".to_string(), duration_ms.to_string()),
    ])
}

/// Initializes a structured stderr `tracing_subscriber` honoring `RUST_LOG` (default `info`).
/// Idempotent: safe to call multiple times in tests or binaries.
pub fn init_logging() {
    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info"));
    let _ = tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_env_filter(filter)
        .with_target(true)
        .try_init();
}
