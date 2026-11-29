use async_trait::async_trait;
use base64::Engine;
use reqwest::redirect::Policy;
use reqwest::Url;
use serde_json::json;
use sop_core::{scrub_secrets, CaptionStatus, SopIngestionError, SopIngestionErrorCode};
use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VisionMode {
    Noop,
    OpenAiCompatible,
}

#[derive(Debug, Clone)]
pub struct VisionConfig {
    pub endpoint_url: String,
    pub model: String,
    pub allowed_hosts: Vec<String>,
    pub timeout: Duration,
    pub max_tokens: u32,
    pub max_caption_chars: usize,
    pub circuit_breaker_threshold: usize,
}

impl VisionConfig {
    pub fn local_default(endpoint_url: impl Into<String>, model: impl Into<String>) -> Self {
        Self {
            endpoint_url: endpoint_url.into(),
            model: model.into(),
            allowed_hosts: Vec::new(),
            timeout: Duration::from_secs(30),
            max_tokens: 300,
            max_caption_chars: 2000,
            circuit_breaker_threshold: 3,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CaptionResult {
    pub caption: String,
    pub status: CaptionStatus,
}

#[async_trait]
pub trait VisionCaptioner: Send + Sync {
    async fn caption_image(
        &self,
        image_bytes: &[u8],
        mime_type: &str,
        context_hint: &str,
    ) -> CaptionResult;

    fn reset_circuit_breaker(&self) {}
}

#[derive(Debug, Default, Clone)]
pub struct NoopVisionCaptioner;

#[async_trait]
impl VisionCaptioner for NoopVisionCaptioner {
    async fn caption_image(
        &self,
        _image_bytes: &[u8],
        _mime_type: &str,
        context_hint: &str,
    ) -> CaptionResult {
        let hint = scrub_secrets(context_hint.trim());
        let caption = if hint.is_empty() {
            "[NOOP_VISION] Screenshot captured (caption skipped in noop mode)".to_string()
        } else {
            format!(
                "[NOOP_VISION] Screenshot under section '{hint}' (caption skipped in noop mode)"
            )
        };
        CaptionResult {
            caption,
            status: CaptionStatus::Noop,
        }
    }
}

fn is_allowed_private_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => v4.is_loopback() || v4.is_private(),
        IpAddr::V6(v6) => {
            if v6.to_ipv4_mapped().is_some() {
                return false;
            }
            let is_ula = (v6.segments()[0] & 0xfe00) == 0xfc00;
            v6.is_loopback() || is_ula
        }
    }
}

fn normalize_host(host: &str) -> String {
    host.trim()
        .trim_start_matches('[')
        .trim_end_matches(']')
        .to_ascii_lowercase()
}

fn validate_allowed_hosts(
    allowed_hosts: &[String],
    target_host: &str,
) -> Result<(), SopIngestionError> {
    if allowed_hosts.is_empty() {
        return Ok(());
    }
    let mut normalized_allowed = Vec::with_capacity(allowed_hosts.len());
    for entry in allowed_hosts {
        let trimmed = entry.trim();
        if trimmed.is_empty() || trimmed.contains('*') {
            return Err(SopIngestionError::new(
                SopIngestionErrorCode::VisionHostBlocked,
                "allowed_hosts must contain exact non-empty hosts without wildcards",
            ));
        }
        normalized_allowed.push(normalize_host(trimmed));
    }

    let target_norm = normalize_host(target_host);
    if !normalized_allowed.iter().any(|h| h == &target_norm) {
        return Err(SopIngestionError::new(
            SopIngestionErrorCode::VisionHostBlocked,
            "vision endpoint host is not in allowed_hosts",
        ));
    }
    Ok(())
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    text.chars().take(max_chars).collect()
}

pub struct OpenAiCompatibleVisionCaptioner {
    cfg: VisionConfig,
    client: reqwest::Client,
    consecutive_failures: AtomicUsize,
}

impl OpenAiCompatibleVisionCaptioner {
    pub async fn try_new(cfg: VisionConfig) -> Result<Self, SopIngestionError> {
        let parsed = Url::parse(&cfg.endpoint_url).map_err(|_| {
            SopIngestionError::new(
                SopIngestionErrorCode::VisionHostBlocked,
                "invalid vision endpoint URL",
            )
        })?;

        if !matches!(parsed.scheme(), "http" | "https") {
            return Err(SopIngestionError::new(
                SopIngestionErrorCode::VisionHostBlocked,
                "vision endpoint scheme must be http or https",
            ));
        }

        let host_raw = parsed.host_str().ok_or_else(|| {
            SopIngestionError::new(
                SopIngestionErrorCode::VisionHostBlocked,
                "vision endpoint missing host",
            )
        })?;
        let host_clean = host_raw.trim_start_matches('[').trim_end_matches(']');
        let port = parsed.port_or_known_default().ok_or_else(|| {
            SopIngestionError::new(
                SopIngestionErrorCode::VisionHostBlocked,
                "vision endpoint missing port",
            )
        })?;

        // Resolve IP(s) first and enforce loopback / RFC1918 unconditionally
        // (public, IPv4-mapped IPv6, IMDS 169.254.0.0/16, fe80::/10, 0.0.0.0/:: cannot be overridden).
        let resolved: Vec<SocketAddr> = if let Ok(ip) = host_clean.parse::<IpAddr>() {
            vec![SocketAddr::new(ip, port)]
        } else {
            tokio::net::lookup_host((host_clean, port))
                .await
                .map_err(|_| {
                    SopIngestionError::new(
                        SopIngestionErrorCode::VisionHostBlocked,
                        "failed to resolve vision endpoint host",
                    )
                })?
                .collect()
        };

        if resolved.is_empty() || !resolved.iter().all(|a| is_allowed_private_ip(a.ip())) {
            return Err(SopIngestionError::new(
                SopIngestionErrorCode::VisionHostBlocked,
                "vision endpoint resolved to non-private, IMDS, or disallowed IP address",
            ));
        }

        validate_allowed_hosts(&cfg.allowed_hosts, host_clean)?;

        let mut builder = reqwest::Client::builder()
            .no_proxy()
            .redirect(Policy::none())
            .timeout(cfg.timeout);

        if host_clean.parse::<IpAddr>().is_err() {
            builder = builder.resolve_to_addrs(host_clean, &resolved);
        }

        let client = builder.build().map_err(|e| {
            SopIngestionError::new(
                SopIngestionErrorCode::VisionFailed,
                format!("failed to construct vision HTTP client: {e}"),
            )
        })?;

        Ok(Self {
            cfg,
            client,
            consecutive_failures: AtomicUsize::new(0),
        })
    }

    async fn send_once(&self, payload: &serde_json::Value) -> Result<Option<String>, bool> {
        // Returns Ok(Some(caption)) on valid non-empty 200,
        // Ok(None) on non-retryable failure (3xx, 4xx, empty/malformed 200),
        // Err(true) on retryable failure (network error or 5xx).
        let resp = match self
            .client
            .post(&self.cfg.endpoint_url)
            .json(payload)
            .send()
            .await
        {
            Ok(r) => r,
            Err(_) => return Err(true),
        };

        let status = resp.status();
        if status.is_server_error() {
            return Err(true);
        }
        if !status.is_success() {
            return Ok(None);
        }

        const MAX_VISION_RESPONSE_BYTES: usize = 1024 * 1024;
        let mut raw_body = Vec::new();
        let mut resp = resp;
        while let Ok(Some(chunk)) = resp.chunk().await {
            if raw_body.len().saturating_add(chunk.len()) > MAX_VISION_RESPONSE_BYTES {
                return Ok(None);
            }
            raw_body.extend_from_slice(&chunk);
        }

        let body: serde_json::Value = match serde_json::from_slice(&raw_body) {
            Ok(v) => v,
            Err(_) => return Ok(None),
        };

        let content = body
            .get("choices")
            .and_then(|c| c.as_array())
            .and_then(|arr| arr.first())
            .and_then(|first| first.get("message"))
            .and_then(|msg| msg.get("content"))
            .and_then(|s| s.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty());

        Ok(content.map(str::to_string))
    }
}

#[async_trait]
impl VisionCaptioner for OpenAiCompatibleVisionCaptioner {
    async fn caption_image(
        &self,
        image_bytes: &[u8],
        mime_type: &str,
        context_hint: &str,
    ) -> CaptionResult {
        if self.consecutive_failures.load(Ordering::SeqCst) >= self.cfg.circuit_breaker_threshold {
            return CaptionResult {
                caption: String::new(),
                status: CaptionStatus::Failed,
            };
        }

        let encoded = base64::engine::general_purpose::STANDARD.encode(image_bytes);
        let data_url = format!("data:{mime_type};base64,{encoded}");
        let hint = scrub_secrets(context_hint.trim());
        let prompt = if hint.is_empty() {
            "Describe this technical SOP screenshot concisely (UI fields, terminal commands, or status shown). Do not repeat any passwords.".to_string()
        } else {
            format!("Describe this technical SOP screenshot under section '{hint}' concisely (UI fields, terminal commands, or status shown). Do not repeat any passwords.")
        };

        let payload = json!({
            "model": self.cfg.model,
            "max_tokens": self.cfg.max_tokens,
            "temperature": 0.0,
            "messages": [{
                "role": "user",
                "content": [
                    { "type": "text", "text": prompt },
                    { "type": "image_url", "image_url": { "url": data_url } }
                ]
            }]
        });

        let outcome = match self.send_once(&payload).await {
            Ok(opt) => opt,
            Err(true) => self.send_once(&payload).await.ok().flatten(),
            Err(false) => None,
        };

        match outcome {
            Some(raw_caption) => {
                self.consecutive_failures.store(0, Ordering::SeqCst);
                let scrubbed = scrub_secrets(&raw_caption);
                let capped = truncate_chars(&scrubbed, self.cfg.max_caption_chars);
                CaptionResult {
                    caption: capped,
                    status: CaptionStatus::Ok,
                }
            }
            None => {
                self.consecutive_failures.fetch_add(1, Ordering::SeqCst);
                CaptionResult {
                    caption: String::new(),
                    status: CaptionStatus::Failed,
                }
            }
        }
    }

    fn reset_circuit_breaker(&self) {
        self.consecutive_failures.store(0, Ordering::SeqCst);
    }
}
