//! Runtime configuration (spec §2, §6.1, §7, §14).
//!
//! `TriageConfig::from_env` accepts an injected lookup function, so tests never mutate the
//! process environment while other tests run in parallel (CONSTRAINTS.md floor).
//! `Debug` redacts every secret-bearing field.

use std::fmt;
use std::net::SocketAddr;
use std::path::PathBuf;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::error::{TriageError, TriageErrorCode};
use crate::http_client::{OutboundClientConfig, DEFAULT_OUTBOUND_TIMEOUT_MS, DEFAULT_USER_AGENT};

pub const MIN_JWT_SECRET_BYTES: usize = 32;
pub const MIN_ACCESS_TOKEN_TTL_SECS: u64 = 60;
pub const MAX_ACCESS_TOKEN_TTL_SECS: u64 = 900;
pub const MIN_REFRESH_TOKEN_TTL_SECS: u64 = 300;
pub const MAX_REFRESH_TOKEN_TTL_SECS: u64 = 28_800;

pub const DEFAULT_BIND_ADDR: &str = "127.0.0.1:8080";
pub const DEFAULT_JWT_ISSUER: &str = "ykztir-ncx-ai";
pub const DEFAULT_JWT_AUDIENCE: &str = "triage-api";
pub const DEFAULT_ACCESS_TOKEN_TTL_SECS: u64 = 900;
pub const DEFAULT_REFRESH_TOKEN_TTL_SECS: u64 = 28_800;
pub const DEFAULT_SAMPLE_RATIO: f32 = 1.0;
pub const DEFAULT_ROUTER_TIMEOUT_MS: u64 = 8_000;
pub const MIN_ROUTER_TIMEOUT_MS: u64 = 1_000;
pub const MAX_ROUTER_TIMEOUT_MS: u64 = 30_000;
pub const DEFAULT_VERIFIER_TIMEOUT_MS: u64 = 8_000;
pub const MIN_VERIFIER_TIMEOUT_MS: u64 = 1_000;
pub const MAX_VERIFIER_TIMEOUT_MS: u64 = 30_000;
pub const DEFAULT_MAX_COMPLETION_TOKENS: u32 = 2_048;
pub const MIN_MAX_COMPLETION_TOKENS: u32 = 256;
pub const MAX_MAX_COMPLETION_TOKENS: u32 = 8_192;

fn invalid_config(message: impl Into<String>) -> TriageError {
    TriageError::new(TriageErrorCode::ConfigInvalid, message)
}

fn has_whitespace(value: &str) -> bool {
    value.chars().any(char::is_whitespace)
}

/// Rejects bare schemes (`"postgres://"`), whitespace and missing hosts.
fn validate_url(name: &str, value: &str, schemes: &[&str]) -> Result<(), TriageError> {
    if value != value.trim() || has_whitespace(value) {
        return Err(invalid_config(format!(
            "{name} must not contain whitespace or newlines"
        )));
    }
    let scheme = schemes
        .iter()
        .find(|scheme| value.starts_with(**scheme))
        .ok_or_else(|| {
            invalid_config(format!(
                "{name} must start with one of {}",
                schemes.join(" or ")
            ))
        })?;
    let remainder = value[scheme.len()..].trim_start_matches('/');
    if remainder.is_empty() {
        return Err(invalid_config(format!(
            "{name} must name a host (bare scheme {scheme} is not allowed)"
        )));
    }
    Ok(())
}

pub const DEFAULT_MAX_SOP_CHUNK_PROMPT_CHARS: usize = 1_800;
pub const DEFAULT_MAX_SOP_TOTAL_PROMPT_CHARS: usize = 4_500;

fn default_max_sop_chunk_prompt_chars() -> usize {
    DEFAULT_MAX_SOP_CHUNK_PROMPT_CHARS
}

fn default_max_sop_total_prompt_chars() -> usize {
    DEFAULT_MAX_SOP_TOTAL_PROMPT_CHARS
}

/// Agent-loop caps (spec §6.1). Every field has a validated range.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AgentLoopConfig {
    pub max_steps_per_turn: u8,
    pub wall_clock_ms: u64,
    pub max_session_tokens: u32,
    pub no_progress_repeat: u8,
    pub compaction_ratio: f32,
    pub keep_recent_turns: u8,
    pub tool_result_stub_bytes: usize,
    pub max_tool_result_bytes: usize,
    pub context_window_tokens: u32,
    #[serde(default = "default_max_sop_chunk_prompt_chars")]
    pub max_sop_chunk_prompt_chars: usize,
    #[serde(default = "default_max_sop_total_prompt_chars")]
    pub max_sop_total_prompt_chars: usize,
    #[serde(default)]
    pub short_circuit_no_sop_match: bool,
}

impl Default for AgentLoopConfig {
    fn default() -> Self {
        Self {
            max_steps_per_turn: 6,
            wall_clock_ms: 60_000,
            max_session_tokens: 32_768,
            no_progress_repeat: 3,
            compaction_ratio: 0.75,
            keep_recent_turns: 6,
            tool_result_stub_bytes: 240,
            max_tool_result_bytes: 8_192,
            context_window_tokens: 8_192,
            max_sop_chunk_prompt_chars: DEFAULT_MAX_SOP_CHUNK_PROMPT_CHARS,
            max_sop_total_prompt_chars: DEFAULT_MAX_SOP_TOTAL_PROMPT_CHARS,
            short_circuit_no_sop_match: false,
        }
    }
}

impl AgentLoopConfig {
    pub fn validate(&self) -> Result<(), TriageError> {
        if !(1..=8).contains(&self.max_steps_per_turn) {
            return Err(invalid_config("max_steps_per_turn must be within 1..=8"));
        }
        if !(1_000..=300_000).contains(&self.wall_clock_ms) {
            return Err(invalid_config(
                "wall_clock_ms must be within 1_000..=300_000",
            ));
        }
        if !(1_024..=262_144).contains(&self.max_session_tokens) {
            return Err(invalid_config(
                "max_session_tokens must be within 1_024..=262_144",
            ));
        }
        if !(2..=5).contains(&self.no_progress_repeat) {
            return Err(invalid_config("no_progress_repeat must be within 2..=5"));
        }
        if !self.compaction_ratio.is_finite() || !(0.5..=0.9).contains(&self.compaction_ratio) {
            return Err(invalid_config(
                "compaction_ratio must be finite and within 0.5..=0.9",
            ));
        }
        if !(6..=8).contains(&self.keep_recent_turns) {
            return Err(invalid_config("keep_recent_turns must be within 6..=8"));
        }
        if !(64..=1_024).contains(&self.tool_result_stub_bytes) {
            return Err(invalid_config(
                "tool_result_stub_bytes must be within 64..=1_024",
            ));
        }
        if !(1_024..=65_536).contains(&self.max_tool_result_bytes) {
            return Err(invalid_config(
                "max_tool_result_bytes must be within 1_024..=65_536",
            ));
        }
        if !(2_048..=131_072).contains(&self.context_window_tokens) {
            return Err(invalid_config(
                "context_window_tokens must be within 2_048..=131_072",
            ));
        }
        if !(256..=16_384).contains(&self.max_sop_chunk_prompt_chars) {
            return Err(invalid_config(
                "max_sop_chunk_prompt_chars must be within 256..=16_384",
            ));
        }
        if !(512..=65_536).contains(&self.max_sop_total_prompt_chars)
            || self.max_sop_total_prompt_chars < self.max_sop_chunk_prompt_chars
        {
            return Err(invalid_config(
                "max_sop_total_prompt_chars must be within 512..=65_536 and >= max_sop_chunk_prompt_chars",
            ));
        }
        Ok(())
    }
}

pub const DEFAULT_MAX_CONCURRENT_LLM_TURNS: u32 = 4;

fn default_max_concurrent_llm_turns() -> u32 {
    DEFAULT_MAX_CONCURRENT_LLM_TURNS
}

/// In-memory rate limits (spec §3.3, infra §2b).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RateLimitConfig {
    pub requests_per_minute: u32,
    pub login_per_minute: u32,
    pub max_open_sessions: u32,
    #[serde(default = "default_max_concurrent_llm_turns")]
    pub max_concurrent_llm_turns: u32,
}

impl Default for RateLimitConfig {
    fn default() -> Self {
        Self {
            requests_per_minute: 30,
            login_per_minute: 10,
            // 0 = unlimited open sessions (no hard cap blocking multi-user teams).
            max_open_sessions: 0,
            max_concurrent_llm_turns: DEFAULT_MAX_CONCURRENT_LLM_TURNS,
        }
    }
}

impl RateLimitConfig {
    pub fn validate(&self) -> Result<(), TriageError> {
        if !(1..=600).contains(&self.requests_per_minute) {
            return Err(invalid_config("requests_per_minute must be within 1..=600"));
        }
        if !(1..=60).contains(&self.login_per_minute) {
            return Err(invalid_config("login_per_minute must be within 1..=60"));
        }
        if self.max_open_sessions > 1000 {
            return Err(invalid_config(
                "max_open_sessions must be 0 (unlimited) or within 1..=1000",
            ));
        }
        if !(1..=64).contains(&self.max_concurrent_llm_turns) {
            return Err(invalid_config(
                "max_concurrent_llm_turns must be within 1..=64",
            ));
        }
        Ok(())
    }
}

/// Login lockout policy (spec §7).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct LockoutConfig {
    pub max_failed_logins: u32,
    pub lockout_secs: u64,
}

impl Default for LockoutConfig {
    fn default() -> Self {
        Self {
            max_failed_logins: 5,
            lockout_secs: 900,
        }
    }
}

impl LockoutConfig {
    pub fn validate(&self) -> Result<(), TriageError> {
        if !(1..=20).contains(&self.max_failed_logins) {
            return Err(invalid_config("max_failed_logins must be within 1..=20"));
        }
        if !(60..=86_400).contains(&self.lockout_secs) {
            return Err(invalid_config("lockout_secs must be within 60..=86_400"));
        }
        Ok(())
    }
}

/// Optional Graphiti bi-temporal sidecar configuration (spec F7 §4).
///
/// Unset `base_url` selects pure PostgreSQL bi-temporal mode (100% offline default).
#[derive(Clone, PartialEq, Eq)]
pub struct GraphitiConfig {
    pub base_url: Option<String>,
    pub api_key: Option<String>,
    pub timeout_ms: u64,
    pub group_id: String,
}

impl Default for GraphitiConfig {
    fn default() -> Self {
        Self {
            base_url: None,
            api_key: None,
            timeout_ms: crate::memory::DEFAULT_GRAPHITI_TIMEOUT_MS,
            group_id: crate::memory::DEFAULT_GRAPHITI_GROUP_ID.to_string(),
        }
    }
}

impl fmt::Debug for GraphitiConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GraphitiConfig")
            .field("base_url", &self.base_url.as_ref().map(|_| "<REDACTED>"))
            .field("api_key", &self.api_key.as_ref().map(|_| "<REDACTED>"))
            .field("timeout_ms", &self.timeout_ms)
            .field("group_id", &self.group_id)
            .finish()
    }
}

impl GraphitiConfig {
    pub fn validate(&self) -> Result<(), TriageError> {
        if let Some(ref url) = self.base_url {
            validate_url("TRIAGE_GRAPHITI_BASE_URL", url, &["http://", "https://"])?;
        }
        if !(crate::memory::MIN_GRAPHITI_TIMEOUT_MS..=crate::memory::MAX_GRAPHITI_TIMEOUT_MS)
            .contains(&self.timeout_ms)
        {
            return Err(invalid_config(
                "TRIAGE_GRAPHITI_TIMEOUT_MS must be within 1000..=30000",
            ));
        }
        if !crate::memory::graphiti_http::is_valid_group_id(&self.group_id) {
            return Err(invalid_config(
                "TRIAGE_GRAPHITI_GROUP_ID must be 1..=64 ASCII alphanumeric, '-' or '_' characters",
            ));
        }
        Ok(())
    }

    pub fn to_sidecar_config(&self) -> Option<crate::memory::GraphitiSidecarConfig> {
        self.base_url
            .as_ref()
            .map(|base_url| crate::memory::GraphitiSidecarConfig {
                base_url: base_url.clone(),
                api_key: self.api_key.clone(),
                timeout_ms: self.timeout_ms,
                group_id: self.group_id.clone(),
            })
    }
}

/// Validated runtime configuration.
pub struct TriageConfig {
    pub bind_addr: SocketAddr,
    pub database_url: String,
    pub jwt_secret: String,
    pub jwt_issuer: String,
    pub jwt_audience: String,
    pub access_token_ttl_secs: u64,
    pub refresh_token_ttl_secs: u64,
    pub assets_root: PathBuf,
    pub portal_static_dir: Option<PathBuf>,
    pub soul_path: Option<PathBuf>,
    pub skills_dir: Option<PathBuf>,
    pub soul_sha256: Option<String>,
    pub tokenizer_path: Option<PathBuf>,
    pub llm_router_enabled: bool,
    pub router_timeout_ms: u64,
    pub self_rag_verifier_enabled: bool,
    pub verifier_timeout_ms: u64,
    pub max_completion_tokens: u32,
    pub model_enable_thinking: Option<bool>,
    pub min_dense_cosine: Option<f32>,
    pub min_lexical_floor_cosine: Option<f32>,
    pub sample_ratio: f32,
    pub otlp_endpoint: Option<String>,
    pub langfuse_host: Option<String>,
    pub redact_content: bool,
    pub e1_enabled: bool,
    pub agent: AgentLoopConfig,
    pub rate_limit: RateLimitConfig,
    pub lockout: LockoutConfig,
    pub http: OutboundClientConfig,
    pub graphiti: GraphitiConfig,
}

impl fmt::Debug for TriageConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TriageConfig")
            .field("bind_addr", &self.bind_addr)
            .field("database_url", &"<REDACTED>")
            .field("jwt_secret", &"<REDACTED>")
            .field("jwt_issuer", &self.jwt_issuer)
            .field("jwt_audience", &self.jwt_audience)
            .field("access_token_ttl_secs", &self.access_token_ttl_secs)
            .field("refresh_token_ttl_secs", &self.refresh_token_ttl_secs)
            .field("assets_root", &self.assets_root)
            .field("portal_static_dir", &self.portal_static_dir)
            .field("soul_path", &self.soul_path)
            .field("skills_dir", &self.skills_dir)
            .field("soul_sha256", &self.soul_sha256)
            .field("tokenizer_path", &self.tokenizer_path)
            .field("llm_router_enabled", &self.llm_router_enabled)
            .field("router_timeout_ms", &self.router_timeout_ms)
            .field("self_rag_verifier_enabled", &self.self_rag_verifier_enabled)
            .field("verifier_timeout_ms", &self.verifier_timeout_ms)
            .field("max_completion_tokens", &self.max_completion_tokens)
            .field("model_enable_thinking", &self.model_enable_thinking)
            .field("min_dense_cosine", &self.min_dense_cosine)
            .field("min_lexical_floor_cosine", &self.min_lexical_floor_cosine)
            .field("sample_ratio", &self.sample_ratio)
            .field(
                "otlp_endpoint",
                &self.otlp_endpoint.as_ref().map(|_| "<REDACTED>"),
            )
            .field(
                "langfuse_host",
                &self.langfuse_host.as_ref().map(|_| "<REDACTED>"),
            )
            .field("redact_content", &self.redact_content)
            .field("e1_enabled", &self.e1_enabled)
            .field("agent", &self.agent)
            .field("rate_limit", &self.rate_limit)
            .field("lockout", &self.lockout)
            .field("http", &self.http)
            .field("graphiti", &self.graphiti)
            .finish()
    }
}

type Lookup<'a> = &'a dyn Fn(&str) -> Option<String>;

fn raw_value(lookup: Lookup<'_>, key: &str) -> Option<String> {
    lookup(key)
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

fn required(lookup: Lookup<'_>, key: &str) -> Result<String, TriageError> {
    raw_value(lookup, key)
        .ok_or_else(|| invalid_config(format!("missing required environment variable {key}")))
}

fn required_any(lookup: Lookup<'_>, keys: &[&str]) -> Result<String, TriageError> {
    keys.iter()
        .find_map(|key| raw_value(lookup, key))
        .ok_or_else(|| {
            invalid_config(format!(
                "missing required environment variable {}",
                keys.join(" or ")
            ))
        })
}

fn u64_value(lookup: Lookup<'_>, key: &str, default: u64) -> Result<u64, TriageError> {
    match raw_value(lookup, key) {
        None => Ok(default),
        Some(value) => value
            .parse::<u64>()
            .map_err(|_| invalid_config(format!("{key} must be a non-negative integer"))),
    }
}

fn u32_value(lookup: Lookup<'_>, key: &str, default: u32) -> Result<u32, TriageError> {
    match raw_value(lookup, key) {
        None => Ok(default),
        Some(value) => value
            .parse::<u32>()
            .map_err(|_| invalid_config(format!("{key} must be a non-negative integer"))),
    }
}

fn u8_value(lookup: Lookup<'_>, key: &str, default: u8) -> Result<u8, TriageError> {
    match raw_value(lookup, key) {
        None => Ok(default),
        Some(value) => value
            .parse::<u8>()
            .map_err(|_| invalid_config(format!("{key} must be within 0..=255"))),
    }
}

fn usize_value(lookup: Lookup<'_>, key: &str, default: usize) -> Result<usize, TriageError> {
    match raw_value(lookup, key) {
        None => Ok(default),
        Some(value) => value
            .parse::<usize>()
            .map_err(|_| invalid_config(format!("{key} must be a non-negative integer"))),
    }
}

fn f32_value(lookup: Lookup<'_>, key: &str, default: f32) -> Result<f32, TriageError> {
    match raw_value(lookup, key) {
        None => Ok(default),
        Some(value) => {
            let parsed = value
                .parse::<f32>()
                .map_err(|_| invalid_config(format!("{key} must be a decimal number")))?;
            if parsed.is_finite() {
                Ok(parsed)
            } else {
                Err(invalid_config(format!("{key} must be finite")))
            }
        }
    }
}

fn opt_f32_value(lookup: Lookup<'_>, key: &str) -> Result<Option<f32>, TriageError> {
    match raw_value(lookup, key) {
        None => Ok(None),
        Some(value) => {
            let parsed = value
                .parse::<f32>()
                .map_err(|_| invalid_config(format!("{key} must be a decimal number")))?;
            if parsed.is_finite() {
                Ok(Some(parsed))
            } else {
                Err(invalid_config(format!("{key} must be finite")))
            }
        }
    }
}

fn bool_value_any(lookup: Lookup<'_>, keys: &[&str], default: bool) -> Result<bool, TriageError> {
    for key in keys {
        if raw_value(lookup, key).is_some() {
            return bool_value(lookup, key, default);
        }
    }
    Ok(default)
}

fn bool_value(lookup: Lookup<'_>, key: &str, default: bool) -> Result<bool, TriageError> {
    match raw_value(lookup, key) {
        None => Ok(default),
        Some(value) => match value.to_ascii_lowercase().as_str() {
            "1" | "true" | "yes" | "on" => Ok(true),
            "0" | "false" | "no" | "off" => Ok(false),
            _ => Err(invalid_config(format!(
                "{key} must be one of 1/0/true/false/yes/no/on/off"
            ))),
        },
    }
}

impl TriageConfig {
    /// Builds the configuration from an injected environment lookup.
    pub fn from_env<F>(lookup: F) -> Result<Self, TriageError>
    where
        F: Fn(&str) -> Option<String>,
    {
        let lk: Lookup<'_> = &lookup;

        let bind_raw =
            raw_value(lk, "TRIAGE_BIND_ADDR").unwrap_or_else(|| DEFAULT_BIND_ADDR.to_string());
        let bind_addr = bind_raw.parse::<SocketAddr>().map_err(|_| {
            invalid_config("TRIAGE_BIND_ADDR must be a valid socket address such as 127.0.0.1:8080")
        })?;

        let default_agent = AgentLoopConfig::default();
        let agent = AgentLoopConfig {
            max_steps_per_turn: u8_value(
                lk,
                "TRIAGE_MAX_STEPS_PER_TURN",
                default_agent.max_steps_per_turn,
            )?,
            wall_clock_ms: u64_value(lk, "TRIAGE_WALL_CLOCK_MS", default_agent.wall_clock_ms)?,
            max_session_tokens: u32_value(
                lk,
                "TRIAGE_MAX_SESSION_TOKENS",
                default_agent.max_session_tokens,
            )?,
            no_progress_repeat: u8_value(
                lk,
                "TRIAGE_NO_PROGRESS_REPEAT",
                default_agent.no_progress_repeat,
            )?,
            compaction_ratio: f32_value(
                lk,
                "TRIAGE_COMPACTION_RATIO",
                default_agent.compaction_ratio,
            )?,
            keep_recent_turns: u8_value(
                lk,
                "TRIAGE_KEEP_RECENT_TURNS",
                default_agent.keep_recent_turns,
            )?,
            tool_result_stub_bytes: usize_value(
                lk,
                "TRIAGE_TOOL_RESULT_STUB_BYTES",
                default_agent.tool_result_stub_bytes,
            )?,
            max_tool_result_bytes: usize_value(
                lk,
                "TRIAGE_MAX_TOOL_RESULT_BYTES",
                default_agent.max_tool_result_bytes,
            )?,
            context_window_tokens: u32_value(
                lk,
                "TRIAGE_CONTEXT_WINDOW_TOKENS",
                default_agent.context_window_tokens,
            )?,
            max_sop_chunk_prompt_chars: usize_value(
                lk,
                "TRIAGE_MAX_SOP_CHUNK_PROMPT_CHARS",
                default_agent.max_sop_chunk_prompt_chars,
            )?,
            max_sop_total_prompt_chars: usize_value(
                lk,
                "TRIAGE_MAX_SOP_TOTAL_PROMPT_CHARS",
                default_agent.max_sop_total_prompt_chars,
            )?,
            short_circuit_no_sop_match: bool_value(
                lk,
                "TRIAGE_SHORT_CIRCUIT_NO_SOP_MATCH",
                default_agent.short_circuit_no_sop_match,
            )?,
        };

        let default_rate = RateLimitConfig::default();
        let rate_limit = RateLimitConfig {
            requests_per_minute: u32_value(
                lk,
                "TRIAGE_RATE_LIMIT_PER_MINUTE",
                default_rate.requests_per_minute,
            )?,
            login_per_minute: u32_value(
                lk,
                "TRIAGE_LOGIN_PER_MINUTE",
                default_rate.login_per_minute,
            )?,
            max_open_sessions: u32_value(
                lk,
                "TRIAGE_MAX_OPEN_SESSIONS",
                default_rate.max_open_sessions,
            )?,
            max_concurrent_llm_turns: u32_value(
                lk,
                "TRIAGE_MAX_CONCURRENT_LLM_TURNS",
                default_rate.max_concurrent_llm_turns,
            )?,
        };

        let default_lockout = LockoutConfig::default();
        let lockout = LockoutConfig {
            max_failed_logins: u32_value(
                lk,
                "TRIAGE_MAX_FAILED_LOGINS",
                default_lockout.max_failed_logins,
            )?,
            lockout_secs: u64_value(lk, "TRIAGE_LOCKOUT_SECS", default_lockout.lockout_secs)?,
        };

        let http = OutboundClientConfig {
            timeout_ms: u64_value(
                lk,
                "TRIAGE_OUTBOUND_TIMEOUT_MS",
                DEFAULT_OUTBOUND_TIMEOUT_MS,
            )?,
            user_agent: raw_value(lk, "TRIAGE_HTTP_USER_AGENT")
                .unwrap_or_else(|| DEFAULT_USER_AGENT.to_string()),
        };

        let config = Self {
            bind_addr,
            database_url: required_any(lk, &["TRIAGE_DATABASE_URL", "DATABASE_URL"])?,
            jwt_secret: required(lk, "TRIAGE_JWT_SECRET")?,
            jwt_issuer: raw_value(lk, "TRIAGE_JWT_ISSUER")
                .unwrap_or_else(|| DEFAULT_JWT_ISSUER.to_string()),
            jwt_audience: raw_value(lk, "TRIAGE_JWT_AUDIENCE")
                .unwrap_or_else(|| DEFAULT_JWT_AUDIENCE.to_string()),
            access_token_ttl_secs: u64_value(
                lk,
                "TRIAGE_ACCESS_TTL_SECS",
                DEFAULT_ACCESS_TOKEN_TTL_SECS,
            )?,
            refresh_token_ttl_secs: u64_value(
                lk,
                "TRIAGE_REFRESH_TTL_SECS",
                DEFAULT_REFRESH_TOKEN_TTL_SECS,
            )?,
            assets_root: PathBuf::from(required(lk, "TRIAGE_ASSETS_ROOT")?),
            portal_static_dir: raw_value(lk, "TRIAGE_PORTAL_STATIC_DIR").map(PathBuf::from),
            soul_path: raw_value(lk, "TRIAGE_SOUL_PATH").map(PathBuf::from),
            skills_dir: raw_value(lk, "TRIAGE_SKILLS_DIR").map(PathBuf::from),
            soul_sha256: raw_value(lk, "TRIAGE_SOUL_SHA256"),
            tokenizer_path: raw_value(lk, "TRIAGE_TOKENIZER_PATH").map(PathBuf::from),
            llm_router_enabled: bool_value(lk, "TRIAGE_LLM_ROUTER_ENABLED", true)?,
            router_timeout_ms: u64_value(
                lk,
                "TRIAGE_ROUTER_TIMEOUT_MS",
                DEFAULT_ROUTER_TIMEOUT_MS,
            )?,
            self_rag_verifier_enabled: bool_value(lk, "TRIAGE_SELF_RAG_VERIFIER_ENABLED", true)?,
            verifier_timeout_ms: u64_value(
                lk,
                "TRIAGE_VERIFIER_TIMEOUT_MS",
                DEFAULT_VERIFIER_TIMEOUT_MS,
            )?,
            max_completion_tokens: u32_value(
                lk,
                "TRIAGE_MAX_COMPLETION_TOKENS",
                DEFAULT_MAX_COMPLETION_TOKENS,
            )?,
            model_enable_thinking: match raw_value(lk, "TRIAGE_MODEL_ENABLE_THINKING") {
                Some(_) => Some(bool_value(lk, "TRIAGE_MODEL_ENABLE_THINKING", true)?),
                None => None,
            },
            min_dense_cosine: opt_f32_value(lk, "TRIAGE_MIN_DENSE_COSINE")?,
            min_lexical_floor_cosine: opt_f32_value(lk, "TRIAGE_MIN_LEXICAL_FLOOR_COSINE")?,
            sample_ratio: f32_value(lk, "TRIAGE_SAMPLE_RATIO", DEFAULT_SAMPLE_RATIO)?,
            otlp_endpoint: raw_value(lk, "TRIAGE_OTLP_ENDPOINT"),
            langfuse_host: raw_value(lk, "TRIAGE_LANGFUSE_HOST"),
            redact_content: bool_value(lk, "TRIAGE_REDACT_CONTENT", true)?,
            e1_enabled: bool_value_any(lk, &["TRIAGE_E1_ENABLED", "E1_ENABLED"], false)?,
            agent,
            rate_limit,
            lockout,
            http,
            graphiti: GraphitiConfig {
                base_url: raw_value(lk, "TRIAGE_GRAPHITI_BASE_URL"),
                api_key: raw_value(lk, "TRIAGE_GRAPHITI_API_KEY"),
                timeout_ms: u64_value(
                    lk,
                    "TRIAGE_GRAPHITI_TIMEOUT_MS",
                    crate::memory::DEFAULT_GRAPHITI_TIMEOUT_MS,
                )?,
                group_id: raw_value(lk, "TRIAGE_GRAPHITI_GROUP_ID")
                    .unwrap_or_else(|| crate::memory::DEFAULT_GRAPHITI_GROUP_ID.to_string()),
            },
        };
        config.validate()?;
        Ok(config)
    }

    /// Convenience wrapper over the real process environment (read-only).
    pub fn from_process_env() -> Result<Self, TriageError> {
        Self::from_env(|key| std::env::var(key).ok())
    }

    pub fn validate(&self) -> Result<(), TriageError> {
        validate_url(
            "TRIAGE_DATABASE_URL",
            &self.database_url,
            &["postgres://", "postgresql://"],
        )?;
        if self.jwt_secret.len() < MIN_JWT_SECRET_BYTES || self.jwt_secret.trim() != self.jwt_secret
        {
            return Err(invalid_config(format!(
                "TRIAGE_JWT_SECRET must be at least {MIN_JWT_SECRET_BYTES} bytes and have no surrounding whitespace"
            )));
        }
        if self.jwt_issuer.is_empty() || self.jwt_issuer != self.jwt_issuer.trim() {
            return Err(invalid_config("jwt_issuer must be non-empty and trimmed"));
        }
        if self.jwt_audience.is_empty() || self.jwt_audience != self.jwt_audience.trim() {
            return Err(invalid_config("jwt_audience must be non-empty and trimmed"));
        }
        if !(MIN_ACCESS_TOKEN_TTL_SECS..=MAX_ACCESS_TOKEN_TTL_SECS)
            .contains(&self.access_token_ttl_secs)
        {
            return Err(invalid_config(
                "access_token_ttl_secs must be within 60..=900",
            ));
        }
        if !(MIN_REFRESH_TOKEN_TTL_SECS..=MAX_REFRESH_TOKEN_TTL_SECS)
            .contains(&self.refresh_token_ttl_secs)
        {
            return Err(invalid_config(
                "refresh_token_ttl_secs must be within 300..=28_800",
            ));
        }
        if self.refresh_token_ttl_secs <= self.access_token_ttl_secs {
            return Err(invalid_config(
                "refresh_token_ttl_secs must be greater than access_token_ttl_secs",
            ));
        }
        if self.assets_root.as_os_str().is_empty() || !self.assets_root.is_absolute() {
            return Err(invalid_config("assets_root must be an absolute path"));
        }
        if let Some(portal) = &self.portal_static_dir {
            if !portal.is_absolute() {
                return Err(invalid_config("portal_static_dir must be an absolute path"));
            }
        }
        if self.soul_path.is_none() && (self.soul_sha256.is_some() || self.skills_dir.is_some()) {
            return Err(invalid_config(
                "TRIAGE_SOUL_PATH is required when TRIAGE_SOUL_SHA256 or TRIAGE_SKILLS_DIR is set",
            ));
        }
        if let Some(soul) = &self.soul_path {
            if !soul.is_absolute() {
                return Err(invalid_config("soul_path must be an absolute path"));
            }
            if self.soul_sha256.is_none() {
                tracing::warn!("TRIAGE_SOUL_PATH set without TRIAGE_SOUL_SHA256 checksum lock");
            }
        }
        if let Some(skills) = &self.skills_dir {
            if !skills.is_absolute() {
                return Err(invalid_config("skills_dir must be an absolute path"));
            }
        }
        if let Some(hash) = &self.soul_sha256 {
            if !crate::agent::is_valid_sha256_hex(hash) {
                return Err(invalid_config(
                    "TRIAGE_SOUL_SHA256 must be 64 lowercase hex characters",
                ));
            }
        }
        if let Some(tokenizer) = &self.tokenizer_path {
            if !tokenizer.is_absolute() {
                return Err(invalid_config("tokenizer_path must be an absolute path"));
            }
        }
        if !(MIN_ROUTER_TIMEOUT_MS..=MAX_ROUTER_TIMEOUT_MS).contains(&self.router_timeout_ms) {
            return Err(invalid_config(
                "TRIAGE_ROUTER_TIMEOUT_MS must be within 1000..=30000",
            ));
        }
        if !(MIN_VERIFIER_TIMEOUT_MS..=MAX_VERIFIER_TIMEOUT_MS).contains(&self.verifier_timeout_ms)
        {
            return Err(invalid_config(
                "TRIAGE_VERIFIER_TIMEOUT_MS must be within 1000..=30000",
            ));
        }
        if !(MIN_MAX_COMPLETION_TOKENS..=MAX_MAX_COMPLETION_TOKENS)
            .contains(&self.max_completion_tokens)
        {
            return Err(invalid_config(
                "TRIAGE_MAX_COMPLETION_TOKENS must be within 256..=8192",
            ));
        }
        if !self.sample_ratio.is_finite() || !(0.0..=1.0).contains(&self.sample_ratio) {
            return Err(invalid_config(
                "sample_ratio must be finite and within 0.0..=1.0",
            ));
        }
        if let Some(value) = self.min_dense_cosine {
            if !value.is_finite() || !(0.0..=1.0).contains(&value) {
                return Err(invalid_config(
                    "TRIAGE_MIN_DENSE_COSINE must be finite and within 0.0..=1.0",
                ));
            }
        }
        if let Some(value) = self.min_lexical_floor_cosine {
            if !value.is_finite() || !(0.0..=1.0).contains(&value) {
                return Err(invalid_config(
                    "TRIAGE_MIN_LEXICAL_FLOOR_COSINE must be finite and within 0.0..=1.0",
                ));
            }
        }
        let defaults = sop_memory_rag::SopMemoryConfig::default();
        let effective_dense = self.min_dense_cosine.unwrap_or(defaults.min_dense_cosine);
        let effective_lexical = self
            .min_lexical_floor_cosine
            .unwrap_or(defaults.min_lexical_floor_cosine);
        if effective_lexical > effective_dense {
            return Err(invalid_config(
                "TRIAGE_MIN_LEXICAL_FLOOR_COSINE must be <= TRIAGE_MIN_DENSE_COSINE",
            ));
        }
        for (name, endpoint) in [
            ("TRIAGE_OTLP_ENDPOINT", self.otlp_endpoint.as_deref()),
            ("TRIAGE_LANGFUSE_HOST", self.langfuse_host.as_deref()),
        ] {
            if let Some(value) = endpoint {
                validate_url(name, value, &["http://", "https://"])?;
            }
        }
        self.agent.validate()?;
        self.rate_limit.validate()?;
        self.lockout.validate()?;
        self.http.validate()?;
        self.graphiti.validate()?;
        Ok(())
    }
}

/// Least-privilege configuration for `triage-automation` (`F13` P1-14): requires only
/// PostgreSQL and optional Graphiti sidecar settings — never requires `TRIAGE_JWT_SECRET`.
pub struct AutomationConfig {
    pub database_url: String,
    pub graphiti: GraphitiConfig,
}

impl fmt::Debug for AutomationConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AutomationConfig")
            .field("database_url", &"<REDACTED>")
            .field("graphiti", &self.graphiti)
            .finish()
    }
}

impl AutomationConfig {
    pub fn from_process_env() -> Result<Self, TriageError> {
        Self::from_env(|key| std::env::var(key).ok())
    }

    pub fn from_env<F>(get: F) -> Result<Self, TriageError>
    where
        F: Fn(&str) -> Option<String>,
    {
        let database_url = match get("TRIAGE_DATABASE_URL")
            .filter(|v| !v.trim().is_empty())
            .or_else(|| get("DATABASE_URL").filter(|v| !v.trim().is_empty()))
        {
            Some(v) => v.trim().to_string(),
            None => {
                return Err(invalid_config(
                    "TRIAGE_DATABASE_URL or DATABASE_URL is required",
                ));
            }
        };
        let graphiti_timeout_ms = match get("TRIAGE_GRAPHITI_TIMEOUT_MS") {
            Some(raw) if !raw.trim().is_empty() => raw.trim().parse::<u64>().map_err(|_| {
                invalid_config("TRIAGE_GRAPHITI_TIMEOUT_MS must be an unsigned integer")
            })?,
            _ => crate::memory::DEFAULT_GRAPHITI_TIMEOUT_MS,
        };
        let graphiti = GraphitiConfig {
            base_url: get("TRIAGE_GRAPHITI_BASE_URL")
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty()),
            api_key: get("TRIAGE_GRAPHITI_API_KEY")
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty()),
            timeout_ms: graphiti_timeout_ms,
            group_id: get("TRIAGE_GRAPHITI_GROUP_ID")
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty())
                .unwrap_or_else(|| crate::memory::DEFAULT_GRAPHITI_GROUP_ID.to_string()),
        };
        let cfg = Self {
            database_url,
            graphiti,
        };
        cfg.validate()?;
        Ok(cfg)
    }

    pub fn validate(&self) -> Result<(), TriageError> {
        validate_url(
            "TRIAGE_DATABASE_URL",
            &self.database_url,
            &["postgres://", "postgresql://"],
        )?;
        self.graphiti.validate()?;
        Ok(())
    }
}

#[cfg(test)]
mod agent_timeout_tests {
    use super::AgentLoopConfig;

    #[test]
    fn wall_clock_bounds_and_default() {
        assert_eq!(AgentLoopConfig::default().wall_clock_ms, 60_000);
        for (wall_clock_ms, valid) in [
            (999, false),
            (1_000, true),
            (300_000, true),
            (300_001, false),
        ] {
            let cfg = AgentLoopConfig {
                wall_clock_ms,
                ..Default::default()
            };
            assert_eq!(cfg.validate().is_ok(), valid, "{wall_clock_ms}");
        }
    }
}
