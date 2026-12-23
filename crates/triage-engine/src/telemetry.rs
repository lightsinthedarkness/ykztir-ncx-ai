//! OpenTelemetry wiring and attribute redaction (spec §10).
//!
//! The exporter uses OTLP/HTTP with the reqwest-rustls client (zero OpenSSL). When no
//! endpoint is configured the initializer is a no-op, so offline tests and local runs never
//! touch the network. Attributes are scrubbed, capped at 2 KiB, and forbidden keys are
//! dropped before they can reach a span, a log or a trace payload.

use std::time::Duration;

use opentelemetry_http::{Bytes, HttpClient, Request, Response};
use opentelemetry_otlp::{WithExportConfig, WithHttpConfig};
use opentelemetry_sdk::runtime::TokioCurrentThread;
use opentelemetry_sdk::trace::span_processor_with_async_runtime::BatchSpanProcessor;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use sop_core::scrub_secrets;

use crate::agent::provider::{ProviderTimings, TokenUsage};
use crate::error::{TriageError, TriageErrorCode};
use crate::http_client::{read_bounded_body, OutboundClientConfig};
use sop_memory_rag::RetrievalTimings;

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
    // The default SDK processor polls the async HTTP client without a Tokio reactor.
    // A dedicated runtime also keeps the exporter alive during synchronous shutdown.
    let processor = BatchSpanProcessor::builder(exporter, TokioCurrentThread).build();
    let provider = opentelemetry_sdk::trace::SdkTracerProvider::builder()
        .with_sampler(opentelemetry_sdk::trace::Sampler::TraceIdRatioBased(
            f64::from(config.sample_ratio),
        ))
        .with_span_processor(processor)
        .with_resource(resource)
        .build();
    opentelemetry::global::set_tracer_provider(provider.clone());
    Ok(TelemetryGuard {
        provider: Some(provider),
    })
}

/// Exact GenAI usage semantic convention keys (kept for backward compatibility).
pub const ALLOWED_GENAI_USAGE_KEYS: [&str; 3] = [
    "gen_ai.usage.prompt_tokens",
    "gen_ai.usage.completion_tokens",
    "gen_ai.usage.total_tokens",
];

/// Exact numeric profiling keys whose values are strictly validated as finite non-negative
/// decimals (`P2-13`, Audit A5 & C6).
///
/// Covers both keys containing `"prompt"` / `"token"` and all numeric profiling keys emitted by
/// `turn_perf_span_attributes`, `llm_completion_attributes`, and `verifier_span_attributes`, so
/// free-form text, SQL, `NaN`, negative numbers, or unit-suffixed strings injected under any
/// profiling key are dropped by [`sanitized_attributes`].
pub const ALLOWED_TELEMETRY_NUMERIC_KEYS: [&str; 24] = [
    "gen_ai.usage.prompt_tokens",
    "gen_ai.usage.completion_tokens",
    "gen_ai.usage.total_tokens",
    "llm.prompt_eval_ms",
    "llm.ttft_ms",
    "llm.tokens_per_sec",
    "llm.prompt_cache_hit_ratio",
    "llm.generation_ms",
    "turn.first_visible_text_ms",
    "turn.queue_wait_ms",
    "turn.router_ms",
    "turn.retrieval_ms",
    "turn.e2e_ms",
    "retrieval.embed_ms",
    "retrieval.qdrant_batch_ms",
    "retrieval.qdrant_legs_count",
    "retrieval.dense_hits",
    "retrieval.bm25_hits",
    "retrieval.strict_hits",
    "retrieval.rrf_admission_ms",
    "retrieval.rerank_ms",
    "retrieval.adjacent_expand_ms",
    "retrieval.total_ms",
    "verifier.duration_ms",
];

/// Exact boolean profiling keys whose values must be `"true"` or `"false"` (Audit A5 & C6).
pub const ALLOWED_TELEMETRY_BOOLEAN_KEYS: [&str; 2] =
    ["retrieval.embed_cache_hit", "turn.should_verify"];

/// Returns true when the key must never be recorded.
pub fn is_forbidden_attribute(key: &str) -> bool {
    let lower = key.to_ascii_lowercase();
    if lower == "db.query"
        || ALLOWED_TELEMETRY_NUMERIC_KEYS.contains(&lower.as_str())
        || ALLOWED_TELEMETRY_BOOLEAN_KEYS.contains(&lower.as_str())
    {
        return false;
    }
    FORBIDDEN_ATTRIBUTE_MARKERS
        .iter()
        .any(|marker| lower.contains(marker))
        || lower.contains("url")
}

/// Audit A5: accepts only a plain ASCII decimal number that parses to a finite, non-negative
/// `f64` (e.g. `"0"`, `"12"`, `"215.4"`, `"0.6667"`, `"1e3"`).
fn is_valid_numeric_value(value: &str) -> bool {
    if value.is_empty() {
        return false;
    }
    let bytes_ok = value
        .bytes()
        .all(|b| b.is_ascii_digit() || matches!(b, b'.' | b'e' | b'E' | b'+' | b'-'));
    if !bytes_ok {
        return false;
    }
    value
        .parse::<f64>()
        .map(|v| v.is_finite() && v >= 0.0)
        .unwrap_or(false)
}

/// Audit A5: allows only the exact boolean literals `"true"` / `"false"`.
fn is_valid_boolean_value(value: &str) -> bool {
    value == "true" || value == "false"
}

/// Scrubs values and drops forbidden keys; every surviving value is capped at 2 KiB.
///
/// Allowlisted numeric/boolean profiling keys additionally require a well-formed value of
/// their declared type, so free-form text smuggled under an allowlisted key is dropped too.
pub fn sanitized_attributes<I>(attributes: I) -> Vec<(String, String)>
where
    I: IntoIterator<Item = (String, String)>,
{
    attributes
        .into_iter()
        .filter(|(key, value)| {
            let lower = key.to_ascii_lowercase();
            if is_forbidden_attribute(&lower) {
                return false;
            }
            if ALLOWED_TELEMETRY_NUMERIC_KEYS.contains(&lower.as_str()) {
                return is_valid_numeric_value(value);
            }
            if ALLOWED_TELEMETRY_BOOLEAN_KEYS.contains(&lower.as_str()) {
                return is_valid_boolean_value(value);
            }
            true
        })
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

/// Typed attributes for one `retrieval.hybrid` child span, extended with pure-numeric
/// per-phase timings (`P2-13` / SPEC-F5 `D1`). Never accepts query or chunk text.
pub fn retrieval_span_attributes_with_timings(
    status: &str,
    hits: usize,
    duration_ms: u64,
    timings: &RetrievalTimings,
) -> Vec<(String, String)> {
    let mut raw = retrieval_span_attributes(status, hits, duration_ms);
    raw.extend([
        (
            "retrieval.embed_ms".to_string(),
            timings.embed_ms.to_string(),
        ),
        (
            "retrieval.qdrant_batch_ms".to_string(),
            timings.qdrant_batch_ms.to_string(),
        ),
        (
            "retrieval.qdrant_legs_count".to_string(),
            timings.qdrant_legs_count.to_string(),
        ),
        (
            "retrieval.dense_hits".to_string(),
            timings.dense_hits.to_string(),
        ),
        (
            "retrieval.bm25_hits".to_string(),
            timings.bm25_hits.to_string(),
        ),
        (
            "retrieval.strict_hits".to_string(),
            timings.strict_hits.to_string(),
        ),
        (
            "retrieval.rrf_admission_ms".to_string(),
            timings.rrf_admission_ms.to_string(),
        ),
        (
            "retrieval.rerank_ms".to_string(),
            timings.rerank_ms.to_string(),
        ),
        (
            "retrieval.adjacent_expand_ms".to_string(),
            timings.adjacent_expand_ms.to_string(),
        ),
        (
            "retrieval.total_ms".to_string(),
            timings.total_ms.to_string(),
        ),
    ]);
    if let Some(hit) = timings.embed_cache_hit {
        raw.push(("retrieval.embed_cache_hit".to_string(), hit.to_string()));
    }
    sanitized_attributes(raw)
}

/// Typed GenAI attributes for one `llm.completion` child span, extended with optional
/// llama-server timings (`P2-13` / SPEC-F5 `D1`). Never accepts raw prompt/chat text.
pub fn llm_completion_attributes_with_timings(
    provider_id: &str,
    usage: Option<TokenUsage>,
    ttft_ms: Option<u64>,
    duration_ms: u64,
    steps: u8,
    timings: Option<&ProviderTimings>,
) -> Vec<(String, String)> {
    let mut raw = llm_completion_attributes(provider_id, usage, ttft_ms, duration_ms, steps);
    if let Some(t) = timings {
        if let Some(prompt_ms) = t.prompt_ms.filter(|v| v.is_finite() && *v >= 0.0) {
            raw.push(("llm.prompt_eval_ms".to_string(), prompt_ms.to_string()));
        }
        if let Some(predicted_ms) = t.predicted_ms.filter(|v| v.is_finite() && *v >= 0.0) {
            raw.push(("llm.generation_ms".to_string(), predicted_ms.to_string()));
        }
        if let Some(tps) = t
            .predicted_per_second
            .filter(|v| v.is_finite() && *v >= 0.0)
        {
            raw.push(("llm.tokens_per_sec".to_string(), tps.to_string()));
        }
        if let Some(ratio) = t
            .prompt_cache_hit_ratio()
            .filter(|v| v.is_finite() && *v >= 0.0)
        {
            raw.push(("llm.prompt_cache_hit_ratio".to_string(), ratio.to_string()));
        }
    }
    sanitized_attributes(raw)
}

/// Scrubs the numeric/enum-only `triage_perf` attribute list (zero PII, zero free text).
pub fn turn_perf_attributes<I>(attributes: I) -> Vec<(String, String)>
where
    I: IntoIterator<Item = (String, String)>,
{
    sanitized_attributes(attributes)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn telemetry_allowlist_permits_numeric_perf_keys_and_blocks_raw_prompt_or_secret_keys() {
        // 1. All numeric profiling keys in the explicit allowlist pass when values are finite non-negative numbers.
        let allowed_numeric = [
            ("gen_ai.usage.prompt_tokens", "128"),
            ("gen_ai.usage.completion_tokens", "64"),
            ("gen_ai.usage.total_tokens", "192"),
            ("llm.prompt_eval_ms", "215.4"),
            ("llm.ttft_ms", "240"),
            ("llm.tokens_per_sec", "42.75"),
            ("llm.prompt_cache_hit_ratio", "0.6667"),
            ("llm.generation_ms", "1498"),
            ("turn.first_visible_text_ms", "1820"),
            ("turn.queue_wait_ms", "3"),
            ("turn.router_ms", "5"),
            ("turn.retrieval_ms", "45"),
            ("turn.e2e_ms", "2105"),
            ("turn.should_verify", "true"),
            ("retrieval.embed_ms", "12"),
            ("retrieval.qdrant_batch_ms", "28"),
            ("retrieval.qdrant_legs_count", "3"),
            ("retrieval.dense_hits", "5"),
            ("retrieval.bm25_hits", "4"),
            ("retrieval.strict_hits", "2"),
            ("retrieval.rrf_admission_ms", "4"),
            ("retrieval.rerank_ms", "0"),
            ("retrieval.adjacent_expand_ms", "1"),
            ("retrieval.total_ms", "45"),
            ("retrieval.embed_cache_hit", "true"),
            ("verifier.duration_ms", "110"),
        ];
        for (key, _) in allowed_numeric {
            assert!(
                !is_forbidden_attribute(key),
                "allowlisted perf key {key} must not be marked forbidden"
            );
        }
        let cleaned = sanitized_attributes(
            allowed_numeric
                .iter()
                .map(|(k, v)| ((*k).to_string(), (*v).to_string())),
        );
        assert_eq!(cleaned.len(), allowed_numeric.len());

        // 2. Audit A5: raw prompt text or malformed non-numeric values injected under allowlisted
        // numeric/boolean keys MUST be dropped!
        let poisoned = sanitized_attributes(vec![
            (
                "llm.prompt_eval_ms".to_string(),
                "raw user prompt: ORA-00942 password=hunter2".to_string(),
            ),
            (
                "gen_ai.usage.prompt_tokens".to_string(),
                "SELECT * FROM s_order".to_string(),
            ),
            ("llm.tokens_per_sec".to_string(), "NaN".to_string()),
            ("llm.prompt_cache_hit_ratio".to_string(), "-0.5".to_string()),
            (
                "retrieval.embed_cache_hit".to_string(),
                "true; raw prompt leak".to_string(),
            ),
            ("turn.e2e_ms".to_string(), "123ms injected text".to_string()),
            ("llm.ttft_ms".to_string(), "leaked draft text".to_string()),
            ("retrieval.total_ms".to_string(), "ORA-00942".to_string()),
            ("verifier.duration_ms".to_string(), "-1".to_string()),
            (
                "turn.should_verify".to_string(),
                "true; injected".to_string(),
            ),
            // Raw prompt / secret / token keys outside exact allowlist remain 100% blocked.
            ("gen_ai.prompt".to_string(), "123".to_string()),
            ("prompt".to_string(), "456".to_string()),
            ("chat.input".to_string(), "789".to_string()),
            ("api_secret".to_string(), "999".to_string()),
            ("access_token".to_string(), "000".to_string()),
            ("log_paste".to_string(), "111".to_string()),
        ]);
        assert!(
            poisoned.is_empty(),
            "poisoned allowlisted values and forbidden keys must all be dropped, got: {poisoned:?}"
        );
    }
}
