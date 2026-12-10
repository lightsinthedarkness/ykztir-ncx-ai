//! Minimal outbound Jev (`TypeSafe AI` `/v1/systemone`) client (Exception E1).
//!
//! The client only ever serializes a [`JevPayload`](super::payload::JevPayload): enums,
//! presence flags and a fixed synthetic question. It reuses the hardened
//! [`build_outbound_client`](crate::http_client::build_outbound_client), so `.no_proxy()`
//! and `redirect::Policy::none()` still hold. Nothing here is reachable unless
//! `E1_ENABLED=true`.

use std::fmt;

use serde::Deserialize;
use serde_json::json;

use crate::error::{TriageError, TriageErrorCode};
use crate::http_client::{read_bounded_body, OutboundClientConfig};

use super::payload::JevPayload;

pub const JEV_ENDPOINT_PATH: &str = "/v1/systemone";
pub const DEFAULT_JEV_MODEL: &str = "systemone";
/// Upstream replies larger than this are treated as a provider failure, not buffered.
pub const MAX_JEV_RESPONSE_BYTES: usize = 64 * 1024;

/// E1 configuration. `Debug` never prints the API key.
#[derive(Clone)]
pub struct JevConfig {
    pub base_url: String,
    pub api_key: String,
    pub model: String,
    pub enabled: bool,
}

impl fmt::Debug for JevConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("JevConfig")
            .field("base_url", &self.base_url)
            .field("api_key", &"<REDACTED>")
            .field("model", &self.model)
            .field("enabled", &self.enabled)
            .finish()
    }
}

impl JevConfig {
    pub fn new(base_url: impl Into<String>, api_key: impl Into<String>, enabled: bool) -> Self {
        Self {
            base_url: base_url.into(),
            api_key: api_key.into(),
            model: DEFAULT_JEV_MODEL.to_string(),
            enabled,
        }
    }

    pub fn validate(&self) -> Result<(), TriageError> {
        if self.base_url != self.base_url.trim()
            || self.base_url.chars().any(char::is_whitespace)
            || !(self.base_url.starts_with("https://") || self.base_url.starts_with("http://"))
        {
            return Err(TriageError::new(
                TriageErrorCode::ConfigInvalid,
                "Jev base_url must be an http(s) URL without whitespace",
            ));
        }
        let remainder = self
            .base_url
            .trim_start_matches("https://")
            .trim_start_matches("http://")
            .trim_start_matches('/');
        if remainder.is_empty() {
            return Err(TriageError::new(
                TriageErrorCode::ConfigInvalid,
                "Jev base_url must name a host",
            ));
        }
        if self.base_url.starts_with("http://") {
            let authority = remainder.split('/').next().unwrap_or("");
            let host = if authority.starts_with('[') {
                authority
                    .split(']')
                    .next()
                    .unwrap_or("")
                    .trim_start_matches('[')
            } else {
                authority.split(':').next().unwrap_or("")
            };
            let is_loopback =
                host.eq_ignore_ascii_case("localhost") || host == "127.0.0.1" || host == "::1";
            if !is_loopback {
                return Err(TriageError::new(
                    TriageErrorCode::ConfigInvalid,
                    "Jev base_url must use https:// for non-loopback hosts",
                ));
            }
        }
        if self.model.trim().is_empty() || self.model != self.model.trim() {
            return Err(TriageError::new(
                TriageErrorCode::ConfigInvalid,
                "Jev model must be non-empty and trimmed",
            ));
        }
        if self.enabled && self.api_key.trim().is_empty() {
            return Err(TriageError::new(
                TriageErrorCode::ConfigInvalid,
                "Jev api_key is required while E1 is enabled",
            ));
        }
        Ok(())
    }
}

/// One Jev answer, already reduced to text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JevAnswer {
    pub content: String,
    pub request_id: Option<String>,
}

#[derive(Clone)]
pub struct JevClient {
    http: reqwest::Client,
    config: JevConfig,
}

impl fmt::Debug for JevClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("JevClient")
            .field("config", &self.config)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Deserialize)]
struct JevResponse {
    #[serde(default)]
    answer: Option<String>,
    #[serde(default)]
    choice: Option<String>,
    #[serde(default)]
    output: Option<String>,
    #[serde(default)]
    request_id: Option<String>,
}

impl JevClient {
    pub fn new(config: JevConfig, outbound: &OutboundClientConfig) -> Result<Self, TriageError> {
        config.validate()?;
        let http = crate::http_client::build_pinned_https_client(&config.base_url, outbound)?;
        Ok(Self { http, config })
    }

    /// Builds an optional Exception E1 client from process environment when `e1_enabled` is true.
    /// Encapsulates `TYPESAFE_API_*` env names strictly inside `crates/triage-engine/src/jev/`.
    pub fn from_env_if_enabled<F>(
        e1_enabled: bool,
        outbound: &OutboundClientConfig,
        lookup: F,
    ) -> Result<Option<Self>, TriageError>
    where
        F: Fn(&str) -> Option<String>,
    {
        if !e1_enabled {
            return Ok(None);
        }
        let base = lookup("TYPESAFE_API_BASE_URL").filter(|v| !v.trim().is_empty());
        let key = lookup("TYPESAFE_API_KEY").filter(|v| !v.trim().is_empty());
        match (base, key) {
            (Some(b), Some(k)) => Ok(Some(Self::new(JevConfig::new(b, k, true), outbound)?)),
            _ => Ok(None),
        }
    }

    pub fn enabled(&self) -> bool {
        self.config.enabled
    }

    pub fn config(&self) -> &JevConfig {
        &self.config
    }

    pub(super) fn http_client(&self) -> &reqwest::Client {
        &self.http
    }

    /// Sends one redacted payload. Any transport/protocol problem becomes
    /// `MODEL_UNAVAILABLE` so the provider chain falls back to the local model.
    pub async fn complete(&self, payload: &JevPayload) -> Result<JevAnswer, TriageError> {
        self.config.validate()?;
        payload.validate()?;
        if !self.config.enabled {
            return Err(TriageError::new(
                TriageErrorCode::ModelUnavailable,
                "Jev E1 is disabled (E1_ENABLED=false)",
            ));
        }
        let url = format!(
            "{}{JEV_ENDPOINT_PATH}",
            self.config.base_url.trim_end_matches('/')
        );
        let body = json!({
            "model": self.config.model,
            // ADR-001: /v1/systemone expects questions as a map and Choice criteria as a dict.
            "questions": { "route": payload.question },
            "criteria": { "choice": { "options": ["INTERVIEW", "ANALYZE", "CONFIRM", "VERDICT"] } },
            "input": payload,
        });
        let mut response = self
            .http
            .post(&url)
            .header(
                reqwest::header::AUTHORIZATION,
                format!("Bearer {}", self.config.api_key),
            )
            .header("x-api-key", &self.config.api_key)
            .json(&body)
            .send()
            .await
            .map_err(|_| {
                TriageError::new(TriageErrorCode::ModelUnavailable, "Jev request failed")
            })?;
        let status = response.status();
        if !status.is_success() {
            return Err(TriageError::new(
                TriageErrorCode::ModelUnavailable,
                format!("Jev returned HTTP {}", status.as_u16()),
            ));
        }
        let bytes = read_bounded_body(&mut response, MAX_JEV_RESPONSE_BYTES)
            .await
            .map_err(|error| TriageError::new(TriageErrorCode::ModelUnavailable, error.message))?;
        let parsed: JevResponse = serde_json::from_slice(&bytes).map_err(|_| {
            TriageError::new(
                TriageErrorCode::ModelUnavailable,
                "Jev reply was not valid JSON",
            )
        })?;
        let content = parsed
            .answer
            .or(parsed.choice)
            .or(parsed.output)
            .ok_or_else(|| {
                TriageError::new(
                    TriageErrorCode::ModelUnavailable,
                    "Jev reply carried no answer, choice or output",
                )
            })?;
        Ok(JevAnswer {
            content,
            request_id: parsed.request_id,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::TriageStage;
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    fn sample_payload() -> JevPayload {
        JevPayload::probe(TriageStage::Analyze)
    }

    #[test]
    fn jev_config_validate_and_debug_enforce_https_and_redact_key() {
        let valid = JevConfig::new("https://api.example.com", "super-secret-jev-key", true);
        assert!(valid.validate().is_ok());
        let dbg = format!("{valid:?}");
        assert!(!dbg.contains("super-secret-jev-key"));
        assert!(dbg.contains("<REDACTED>"));

        // Loopback HTTP allowed
        let local = JevConfig::new("http://127.0.0.1:8080", "k", true);
        assert!(local.validate().is_ok());
        let local_v6 = JevConfig::new("http://[::1]:8080", "k", true);
        assert!(local_v6.validate().is_ok());

        // Non-loopback HTTP rejected
        let plain_remote = JevConfig::new("http://api.example.com", "k", true);
        assert_eq!(
            plain_remote.validate().unwrap_err().code,
            TriageErrorCode::ConfigInvalid
        );

        // Missing host / bad scheme / whitespace / empty model / missing key when enabled
        for bad in [
            JevConfig::new("ftp://example.com", "k", true),
            JevConfig::new("https://", "k", true),
            JevConfig::new(" https://example.com", "k", true),
            JevConfig {
                model: " ".to_string(),
                ..valid.clone()
            },
            JevConfig::new("https://api.example.com", "", true),
        ] {
            assert_eq!(
                bad.validate().unwrap_err().code,
                TriageErrorCode::ConfigInvalid
            );
        }

        // from_env_if_enabled returns None when disabled or missing env
        let outbound = OutboundClientConfig::default();
        assert!(JevClient::from_env_if_enabled(false, &outbound, |_| None)
            .expect("disabled")
            .is_none());
        assert!(JevClient::from_env_if_enabled(true, &outbound, |_| None)
            .expect("missing env")
            .is_none());
        let built = JevClient::from_env_if_enabled(true, &outbound, |k| match k {
            "TYPESAFE_API_BASE_URL" => Some("http://127.0.0.1:9999".to_string()),
            "TYPESAFE_API_KEY" => Some("secret-key".to_string()),
            _ => None,
        })
        .expect("from env")
        .expect("some client");
        assert!(built.enabled());
        assert!(!format!("{built:?}").contains("secret-key"));
    }

    #[tokio::test]
    async fn jev_client_complete_handles_disabled_http_errors_malformed_and_success() {
        let server = MockServer::start().await;
        let outbound = OutboundClientConfig::default();
        let payload = sample_payload();

        // Disabled client fails closed
        let disabled =
            JevClient::new(JevConfig::new(server.uri(), "", false), &outbound).expect("disabled");
        assert_eq!(
            disabled.complete(&payload).await.unwrap_err().code,
            TriageErrorCode::ModelUnavailable
        );

        let client =
            JevClient::new(JevConfig::new(server.uri(), "k", true), &outbound).expect("enabled");

        // HTTP 500 -> ModelUnavailable
        Mock::given(method("POST"))
            .and(path(JEV_ENDPOINT_PATH))
            .respond_with(ResponseTemplate::new(500))
            .expect(1)
            .mount(&server)
            .await;
        assert_eq!(
            client.complete(&payload).await.unwrap_err().code,
            TriageErrorCode::ModelUnavailable
        );
        server.reset().await;

        // Invalid JSON -> ModelUnavailable
        Mock::given(method("POST"))
            .and(path(JEV_ENDPOINT_PATH))
            .respond_with(ResponseTemplate::new(200).set_body_string("not-json"))
            .expect(1)
            .mount(&server)
            .await;
        assert_eq!(
            client.complete(&payload).await.unwrap_err().code,
            TriageErrorCode::ModelUnavailable
        );
        server.reset().await;

        // Empty JSON (no answer/choice/output) -> ModelUnavailable
        Mock::given(method("POST"))
            .and(path(JEV_ENDPOINT_PATH))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({})))
            .expect(1)
            .mount(&server)
            .await;
        assert_eq!(
            client.complete(&payload).await.unwrap_err().code,
            TriageErrorCode::ModelUnavailable
        );
        server.reset().await;

        // Success with choice + request_id
        Mock::given(method("POST"))
            .and(path(JEV_ENDPOINT_PATH))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(json!({"choice": "ANALYZE", "request_id": "req-1"})),
            )
            .expect(1)
            .mount(&server)
            .await;
        let answer = client.complete(&payload).await.expect("complete ok");
        assert_eq!(answer.content, "ANALYZE");
        assert_eq!(answer.request_id.as_deref(), Some("req-1"));
    }
}
