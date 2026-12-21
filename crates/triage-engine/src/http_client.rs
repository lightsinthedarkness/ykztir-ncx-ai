//! Hardened outbound HTTP client used for LLM, OTLP and Jev (`E1`) calls (spec §2.2).
//!
//! The invariants are structural: [`build_outbound_client`] always calls `.no_proxy()`
//! and `redirect::Policy::none()`, so a hijacked `HTTP_PROXY` or a redirect to an
//! intranet address cannot reroute a prompt or a trace.
//! `http_client_test` asserts both the configuration ranges and the source invariants.

use std::net::{IpAddr, SocketAddr, ToSocketAddrs};
use std::time::Duration;

use reqwest::Url;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::error::{TriageError, TriageErrorCode};

pub const MIN_OUTBOUND_TIMEOUT_MS: u64 = 1_000;
pub const MAX_OUTBOUND_TIMEOUT_MS: u64 = 300_000;
pub const DEFAULT_OUTBOUND_TIMEOUT_MS: u64 = 30_000;
pub const DEFAULT_USER_AGENT: &str = "ykztir-triage-engine/0.1";
pub const MAX_USER_AGENT_LEN: usize = 200;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct OutboundClientConfig {
    pub timeout_ms: u64,
    pub user_agent: String,
}

impl Default for OutboundClientConfig {
    fn default() -> Self {
        Self {
            timeout_ms: DEFAULT_OUTBOUND_TIMEOUT_MS,
            user_agent: DEFAULT_USER_AGENT.to_string(),
        }
    }
}

impl OutboundClientConfig {
    pub fn validate(&self) -> Result<(), TriageError> {
        if !(MIN_OUTBOUND_TIMEOUT_MS..=MAX_OUTBOUND_TIMEOUT_MS).contains(&self.timeout_ms) {
            return Err(TriageError::new(
                TriageErrorCode::ConfigInvalid,
                format!(
                    "outbound timeout_ms must be within {MIN_OUTBOUND_TIMEOUT_MS}..={MAX_OUTBOUND_TIMEOUT_MS}"
                ),
            ));
        }
        if self.user_agent.trim().is_empty()
            || self.user_agent != self.user_agent.trim()
            || self.user_agent.len() > MAX_USER_AGENT_LEN
        {
            return Err(TriageError::new(
                TriageErrorCode::ConfigInvalid,
                "outbound user_agent must be non-empty, trimmed and <= 200 bytes",
            ));
        }
        if !self
            .user_agent
            .chars()
            .all(|c| c.is_ascii_graphic() || c == ' ')
        {
            return Err(TriageError::new(
                TriageErrorCode::ConfigInvalid,
                "outbound user_agent must be printable ASCII",
            ));
        }
        Ok(())
    }
}

/// Reads an outbound response body without ever buffering more than `max_bytes`.
///
/// `content_length` is checked first as a cheap rejection, but it is only a hint: a
/// chunked or lying reply is cut off as soon as the accumulated length would cross the
/// bound, so a hostile upstream cannot exhaust memory before the caller checks the size.
pub async fn read_bounded_body(
    response: &mut reqwest::Response,
    max_bytes: usize,
) -> Result<Vec<u8>, TriageError> {
    let bound = u64::try_from(max_bytes).unwrap_or(u64::MAX);
    if let Some(length) = response.content_length() {
        if length > bound {
            return Err(TriageError::new(
                TriageErrorCode::PayloadTooLarge,
                format!("response body exceeds the {max_bytes} byte bound"),
            ));
        }
    }
    let mut body: Vec<u8> = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| {
        TriageError::new(
            TriageErrorCode::DependencyUnavailable,
            "response body read failed",
        )
    })? {
        if body.len().saturating_add(chunk.len()) > max_bytes {
            return Err(TriageError::new(
                TriageErrorCode::PayloadTooLarge,
                format!("response body exceeds the {max_bytes} byte bound"),
            ));
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

/// Builds the only HTTP client allowed to leave the process.
pub fn build_outbound_client(cfg: &OutboundClientConfig) -> Result<reqwest::Client, TriageError> {
    cfg.validate()?;
    reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_millis(cfg.timeout_ms))
        .user_agent(cfg.user_agent.clone())
        .build()
        .map_err(|err| {
            TriageError::new(
                TriageErrorCode::ConfigInvalid,
                format!("failed to build outbound HTTP client: {err}"),
            )
        })
}

fn is_imds_or_link_local_or_unspecified(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            v4.is_unspecified()
                || v4.is_link_local()
                || v4.is_broadcast()
                || v4.is_multicast()
                || v4.octets()[0] == 169 && v4.octets()[1] == 254
        }
        IpAddr::V6(v6) => {
            if let Some(mapped) = v6.to_ipv4_mapped() {
                return is_imds_or_link_local_or_unspecified(IpAddr::V4(mapped));
            }
            v6.is_unspecified() || v6.is_multicast() || (v6.segments()[0] & 0xffc0) == 0xfe80
        }
    }
}

/// Returns true only for loopback, RFC1918, Tailscale CGNAT (`100.64.0.0/10`), or IPv6 ULA (`fc00::/7`).
/// Explicitly rejects public IPs, IMDS (`169.254.0.0/16`), link-local (`fe80::/10`), IPv4-mapped IPv6
/// pointing to public/IMDS, and unspecified addresses (`0.0.0.0`/`::`).
pub fn is_allowed_private_ip(ip: IpAddr) -> bool {
    if is_imds_or_link_local_or_unspecified(ip) {
        return false;
    }
    match ip {
        IpAddr::V4(v4) => {
            let [a, b, ..] = v4.octets();
            let is_cgnat = a == 100 && (64..=127).contains(&b);
            v4.is_loopback() || v4.is_private() || is_cgnat
        }
        IpAddr::V6(v6) => {
            if let Some(mapped) = v6.to_ipv4_mapped() {
                return is_allowed_private_ip(IpAddr::V4(mapped));
            }
            v6.is_loopback() || (v6.segments()[0] & 0xfe00) == 0xfc00
        }
    }
}

fn resolve_url_addrs(url: &Url) -> Result<(String, Vec<SocketAddr>), TriageError> {
    let raw_host = url.host_str().ok_or_else(|| {
        TriageError::new(TriageErrorCode::ConfigInvalid, "URL must include a host")
    })?;
    let host = raw_host
        .strip_prefix('[')
        .and_then(|h| h.strip_suffix(']'))
        .unwrap_or(raw_host);
    let port = url.port_or_known_default().ok_or_else(|| {
        TriageError::new(
            TriageErrorCode::ConfigInvalid,
            "URL must include a known port",
        )
    })?;
    let addrs: Vec<SocketAddr> = (host, port)
        .to_socket_addrs()
        .map_err(|err| {
            TriageError::new(
                TriageErrorCode::DependencyUnavailable,
                format!("DNS resolution failed for {host}: {err}"),
            )
        })?
        .collect();
    if addrs.is_empty() {
        return Err(TriageError::new(
            TriageErrorCode::DependencyUnavailable,
            format!("DNS resolution returned no addresses for {host}"),
        ));
    }
    Ok((host.to_string(), addrs))
}

/// Validates that a local service URL (e.g., Qdrant gRPC, local LLM, OTLP) uses http(s) and
/// resolves exclusively to private/loopback/Tailscale addresses (blocking public IPs and IMDS).
pub fn validate_local_service_url(raw_url: &str) -> Result<(), TriageError> {
    let url = Url::parse(raw_url).map_err(|_| {
        TriageError::new(
            TriageErrorCode::ConfigInvalid,
            "local service URL must be a valid http/https URL",
        )
    })?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err(TriageError::new(
            TriageErrorCode::ConfigInvalid,
            "local service URL scheme must be http or https",
        ));
    }
    let (host, addrs) = resolve_url_addrs(&url)?;
    for addr in &addrs {
        if !is_allowed_private_ip(addr.ip()) {
            return Err(TriageError::new(
                TriageErrorCode::ConfigInvalid,
                format!(
                    "refusing non-private or IMDS address {} for {host}",
                    addr.ip()
                ),
            ));
        }
    }
    Ok(())
}

/// Builds an SSRF-hardened client pinned to verified private/loopback/Tailscale IPs via
/// `.resolve_to_addrs(...)` (spec F6 §2 H5, mirroring `sop-ingestion/src/vision.rs`).
pub fn build_pinned_local_client(
    raw_url: &str,
    cfg: &OutboundClientConfig,
) -> Result<reqwest::Client, TriageError> {
    cfg.validate()?;
    let url = Url::parse(raw_url).map_err(|_| {
        TriageError::new(
            TriageErrorCode::ConfigInvalid,
            "local service URL must be a valid http/https URL",
        )
    })?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err(TriageError::new(
            TriageErrorCode::ConfigInvalid,
            "local service URL scheme must be http or https",
        ));
    }
    let (host, addrs) = resolve_url_addrs(&url)?;
    for addr in &addrs {
        if !is_allowed_private_ip(addr.ip()) {
            return Err(TriageError::new(
                TriageErrorCode::ConfigInvalid,
                format!(
                    "refusing non-private or IMDS address {} for {host}",
                    addr.ip()
                ),
            ));
        }
    }
    reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_millis(cfg.timeout_ms))
        .user_agent(cfg.user_agent.clone())
        .resolve_to_addrs(&host, &addrs)
        .build()
        .map_err(|err| {
            TriageError::new(
                TriageErrorCode::ConfigInvalid,
                format!("failed to build pinned local HTTP client: {err}"),
            )
        })
}

/// Builds an SSRF-hardened client for HTTPS-only remote APIs (e.g. Git PR API):
/// enforces `https://` for non-loopback hosts, rejects IMDS/link-local/unspecified IPs,
/// and pins resolved addresses via `.resolve_to_addrs(...)` against DNS rebinding.
pub fn build_pinned_https_client(
    raw_url: &str,
    cfg: &OutboundClientConfig,
) -> Result<reqwest::Client, TriageError> {
    cfg.validate()?;
    let url = Url::parse(raw_url).map_err(|_| {
        TriageError::new(
            TriageErrorCode::ConfigInvalid,
            "remote API URL must be a valid URL",
        )
    })?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err(TriageError::new(
            TriageErrorCode::ConfigInvalid,
            "remote API URL scheme must be https (or http for loopback tests)",
        ));
    }
    let (host, addrs) = resolve_url_addrs(&url)?;
    let all_loopback = addrs.iter().all(|a| match a.ip() {
        IpAddr::V4(v4) => v4.is_loopback(),
        IpAddr::V6(v6) => {
            v6.is_loopback() || v6.to_ipv4_mapped().is_some_and(|v4| v4.is_loopback())
        }
    });
    if url.scheme() != "https" && !all_loopback {
        return Err(TriageError::new(
            TriageErrorCode::ConfigInvalid,
            "non-loopback remote API URL must use https://",
        ));
    }
    for addr in &addrs {
        if is_imds_or_link_local_or_unspecified(addr.ip()) {
            return Err(TriageError::new(
                TriageErrorCode::ConfigInvalid,
                format!("refusing IMDS/link-local/unspecified address {}", addr.ip()),
            ));
        }
    }
    reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_millis(cfg.timeout_ms))
        .user_agent(cfg.user_agent.clone())
        .resolve_to_addrs(&host, &addrs)
        .build()
        .map_err(|err| {
            TriageError::new(
                TriageErrorCode::ConfigInvalid,
                format!("failed to build pinned HTTPS client: {err}"),
            )
        })
}

#[cfg(test)]
mod pinned_tests {
    use super::*;
    use std::net::{Ipv4Addr, Ipv6Addr};

    #[test]
    fn outbound_timeout_bounds_and_default() {
        assert_eq!(DEFAULT_OUTBOUND_TIMEOUT_MS, 30_000);
        assert_eq!(OutboundClientConfig::default().timeout_ms, 30_000);
        for (timeout_ms, valid) in [
            (999, false),
            (1_000, true),
            (300_000, true),
            (300_001, false),
        ] {
            let cfg = OutboundClientConfig {
                timeout_ms,
                ..Default::default()
            };
            assert_eq!(cfg.validate().is_ok(), valid, "{timeout_ms}");
        }
    }

    #[test]
    fn allowed_private_ip_blocks_public_imds_and_unspecified() {
        assert!(is_allowed_private_ip(IpAddr::V4(Ipv4Addr::LOCALHOST)));
        assert!(is_allowed_private_ip(IpAddr::V4(Ipv4Addr::new(
            10, 0, 0, 5
        ))));
        assert!(is_allowed_private_ip(IpAddr::V4(Ipv4Addr::new(
            100, 76, 73, 71
        ))));
        assert!(is_allowed_private_ip(IpAddr::V4(Ipv4Addr::new(
            192, 168, 1, 10
        ))));
        assert!(is_allowed_private_ip(IpAddr::V6(Ipv6Addr::LOCALHOST)));

        assert!(!is_allowed_private_ip(IpAddr::V4(Ipv4Addr::new(
            8, 8, 8, 8
        ))));
        assert!(!is_allowed_private_ip(IpAddr::V4(Ipv4Addr::new(
            169, 254, 169, 254
        ))));
        assert!(!is_allowed_private_ip(IpAddr::V4(Ipv4Addr::UNSPECIFIED)));
        assert!(!is_allowed_private_ip(IpAddr::V6(Ipv6Addr::UNSPECIFIED)));
        assert!(!is_allowed_private_ip(IpAddr::V6(
            Ipv4Addr::new(169, 254, 169, 254).to_ipv6_mapped()
        )));
    }

    #[test]
    fn pinned_clients_enforce_scheme_and_ip_policy() {
        let cfg = OutboundClientConfig::default();
        assert!(build_pinned_local_client("http://127.0.0.1:8080", &cfg).is_ok());
        assert!(build_pinned_local_client("http://8.8.8.8:80", &cfg).is_err());
        assert!(build_pinned_local_client("http://169.254.169.254/latest", &cfg).is_err());
        assert!(build_pinned_https_client("http://127.0.0.1:8080", &cfg).is_ok());
        assert!(build_pinned_https_client("http://10.0.0.5:8080", &cfg).is_err());
        assert!(build_pinned_https_client("https://169.254.169.254/latest", &cfg).is_err());
        assert!(validate_local_service_url("http://127.0.0.1:6334").is_ok());
        assert!(validate_local_service_url("http://100.76.73.71:6334").is_ok());
        assert!(validate_local_service_url("http://8.8.8.8:6334").is_err());
        assert!(validate_local_service_url("http://169.254.169.254/latest").is_err());
    }
}
