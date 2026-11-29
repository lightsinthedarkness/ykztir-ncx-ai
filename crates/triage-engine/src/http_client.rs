//! Hardened outbound HTTP client used for LLM, OTLP and Jev (`E1`) calls (spec §2.2).
//!
//! The invariants are structural: [`build_outbound_client`] always calls `.no_proxy()`
//! and `redirect::Policy::none()`, so a hijacked `HTTP_PROXY` or a redirect to an
//! intranet address cannot reroute a prompt or a trace.
//! `http_client_test` asserts both the configuration ranges and the source invariants.

use std::time::Duration;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::error::{TriageError, TriageErrorCode};

pub const MIN_OUTBOUND_TIMEOUT_MS: u64 = 1_000;
pub const MAX_OUTBOUND_TIMEOUT_MS: u64 = 120_000;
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
