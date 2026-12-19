//! Agent-loop hardening (spec §6): tolerant tool-call parsing, deterministic context
//! compaction, cryptographic tool receipts, the provider fallback chain and the bounded
//! tool loop.
//!
//! Everything here is offline-testable: the loop takes a model client and a tool executor
//! through traits, and nothing in this module opens a socket except the provider adapters,
//! which reuse [build_outbound_client](crate::http_client::build_outbound_client).

pub mod agent_loop;
mod claim_grounding;
pub mod compaction;
pub mod parser;
pub mod provider;
pub mod receipts;
pub mod skills;
pub mod stream_scrubber;
pub mod think_filter;
pub mod tokenizer;
pub mod verifier;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use sop_core::{scrub_secrets, sha256_bytes};

use crate::error::TriageErrorCode;

pub(crate) use agent_loop::escape_for_frame;
pub use agent_loop::{
    audit_prompt_included_chunks, frame_sop_chunk, frame_untrusted_log_paste, AgentLoop, LoopClock,
    LoopOutcome, LoopToolExecutor, LoopToolResult, MonotonicClock, PromptChunk, TokenSink,
    TurnInput, MAX_DIGEST_BULLETS,
};
pub use compaction::{
    estimate_tokens, CompactionInput, CompactionOutcome, ContextCompactor, ConversationTurn,
    SessionDigest, TurnRole,
};
pub use parser::{
    ParseOutcome, ParsedToolCall, ToolCall, ToolCallParser, ToolParseError, ToolSpec,
    MAX_ARGUMENTS_BYTES, MAX_JSON_DEPTH, MAX_JSON_KEYS,
};
pub use provider::{
    optional_jev_hop, ChatMessage, ChatRole, CompletionRequest, CompletionResponse,
    CompletionStream, JevProvider, LocalModelClient, OpenAiCompatConfig, OpenAiFunctionDef,
    OpenAiToolDef, ProviderChain, ProviderFallback, ProviderTimings, ResponseFormat, RigAdapter,
    StreamSideChannel, TokenUsage, TriageModelClient, DEFAULT_MAX_TOKENS, PROVIDER_CHAIN,
    PROVIDER_JEV, PROVIDER_LOCAL_OPENAI, PROVIDER_LOCAL_RIG, STREAM_CHANNEL_CAPACITY,
};
pub use receipts::{ReceiptChain, ToolReceipt};
pub use skills::{
    format_system_prompt_prefix, is_valid_sha256_hex, parse_skill_frontmatter,
    skill_filename_for_segment, skill_target_path_for_segment, validate_skill_target_path,
    LoadedPromptContext, SkillFrontmatter, SkillLoader, ALLOWED_SKILL_TARGETS, MAX_SKILL_BYTES,
    MAX_SOUL_BYTES,
};
pub use stream_scrubber::{SecretStreamScrubber, FLUSH_TAIL_GUARD_CHARS, MAX_PENDING_CHARS};
pub use think_filter::{strip_think_blocks, ThinkStripper, MAX_THINK_BYTES};
pub use tokenizer::{
    HeuristicTokenCounter, HfTokenizerCounter, TokenCounter, MAX_TOKENIZER_JSON_BYTES,
};
pub use verifier::{
    audit_verifier_evidence, audit_verifier_evidence_with_budget, claims_direct_execution,
    verify_claim_grounding, ClaimGroundingResult, ClaimViolationKind, GroundingVerifier,
    LlmGroundingVerifier, VerificationOutcome, VerificationRequest, VerifierJudgment,
    GROUNDING_UNVERIFIED_CODE,
};

/// A tool observation is always short, scrubbed and actionable (spec §6.4).
pub const MAX_OBSERVATION_MESSAGE_CHARS: usize = 500;

/// Outcome of one attempted tool call. Field names follow the task contract:
/// ok/error_code, with is_error()/code() accessors for the spec §6.4 spelling.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ToolObservation {
    pub tool_name: String,
    pub ok: bool,
    pub error_code: Option<TriageErrorCode>,
    pub message: String,
    pub retryable: bool,
    pub truncated: bool,
    pub full_result_sha256: String,
    /// 0 means the call never executed, so no receipt was written.
    pub receipt_seq: i64,
}

impl ToolObservation {
    pub fn is_error(&self) -> bool {
        !self.ok
    }

    pub fn code(&self) -> Option<TriageErrorCode> {
        self.error_code
    }

    /// Success observation over an already-truncated result.
    pub fn success(
        tool_name: impl Into<String>,
        message: impl AsRef<str>,
        full_result_sha256: impl Into<String>,
        receipt_seq: i64,
        truncated: bool,
    ) -> Self {
        Self {
            tool_name: tool_name.into(),
            ok: true,
            error_code: None,
            message: sanitized_message(message.as_ref()),
            retryable: false,
            truncated,
            full_result_sha256: full_result_sha256.into(),
            receipt_seq,
        }
    }

    /// Failure observation. Never panics and never carries the raw error payload.
    pub fn failure(
        tool_name: impl Into<String>,
        code: TriageErrorCode,
        message: impl AsRef<str>,
        retryable: bool,
    ) -> Self {
        let message = sanitized_message(message.as_ref());
        Self {
            tool_name: tool_name.into(),
            ok: false,
            error_code: Some(code),
            full_result_sha256: sha256_bytes(message.as_bytes()),
            message,
            retryable,
            truncated: false,
            receipt_seq: 0,
        }
    }
}

/// Scrubs secrets and caps a message at MAX_OBSERVATION_MESSAGE_CHARS on a char boundary.
pub fn sanitized_message(raw: &str) -> String {
    let scrubbed = scrub_secrets(raw);
    let mut capped = String::new();
    for ch in scrubbed.chars().take(MAX_OBSERVATION_MESSAGE_CHARS) {
        capped.push(ch);
    }
    capped
}

/// Truncates at a UTF-8 char boundary, reporting whether anything was dropped.
pub fn truncate_utf8(text: &str, max_bytes: usize) -> (String, bool) {
    if text.len() <= max_bytes {
        return (text.to_string(), false);
    }
    let mut end = max_bytes;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    (text[..end].to_string(), true)
}
