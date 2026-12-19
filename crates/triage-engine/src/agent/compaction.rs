//! Deterministic context compaction at 75% of the context window (spec §6.3).
//!
//! The compactor never calls a model: it keeps the last 6–8 turns verbatim, folds older
//! turns into a bullet digest, replaces older tool results with a one-line stub, and hands
//! back slots, stage and citations untouched. Every string is scrubbed before it reaches
//! the digest or the audit record.

use std::collections::HashSet;
use std::sync::Arc;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use sop_core::scrub_secrets;

use crate::agent::tokenizer::{HeuristicTokenCounter, TokenCounter};
use crate::audit::{AuditEvent, AuditEventKind, AuditSink};
use crate::config::AgentLoopConfig;
use crate::error::TriageError;
use crate::state::{Citation, TriageSlots, TriageStage};

/// Longest excerpt of one folded turn kept in the digest.
pub const DIGEST_EXCERPT_CHARS: usize = 160;
/// Hard cap for one digest excerpt, including the scrubbed ` [refs: ...]` suffix: technical
/// identifiers cut by the 160-char window must never grow the excerpt past this bound.
pub const DIGEST_EXCERPT_MAX_CHARS: usize = 220;
/// Per-turn prompt overhead, in estimated tokens.
pub const TURN_TOKEN_OVERHEAD: usize = 4;

/// Most technical references appended to a single digest excerpt.
const MAX_EXCERPT_REFS: usize = 4;
const REFS_PREFIX: &str = " [refs: ";
/// Character budget for the reference list itself (excerpt cap minus the excerpt, the
/// truncation ellipsis, the ` [refs: ` prefix and the closing bracket).
const REFS_SUFFIX_CHARS: usize =
    DIGEST_EXCERPT_MAX_CHARS - DIGEST_EXCERPT_CHARS - 1 - REFS_PREFIX.len() - 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TurnRole {
    User,
    Assistant,
    Tool,
}

impl TurnRole {
    pub fn as_str(self) -> &'static str {
        match self {
            TurnRole::User => "user",
            TurnRole::Assistant => "assistant",
            TurnRole::Tool => "tool",
        }
    }
}

/// One turn of the conversation the agent loop replays.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ConversationTurn {
    pub turn_index: u32,
    pub stage: TriageStage,
    pub role: TurnRole,
    pub content: String,
    pub tool_name: Option<String>,
    pub tool_result_sha256: Option<String>,
    /// Slot names this turn contributed (names only, never values).
    pub slot_delta: Vec<String>,
}

/// The only replacement for folded turns: bullets, no raw history.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SessionDigest {
    pub bullets: Vec<String>,
}

#[derive(Debug, Clone, Copy)]
pub struct CompactionInput<'a> {
    pub turns: &'a [ConversationTurn],
    pub slots: &'a TriageSlots,
    pub stage: TriageStage,
    pub citations: &'a [Citation],
}

#[derive(Debug, Clone)]
pub struct CompactionOutcome {
    pub compacted: bool,
    pub digest: Option<SessionDigest>,
    pub turns: Vec<ConversationTurn>,
    pub slots: TriageSlots,
    pub stage: TriageStage,
    pub citations: Vec<Citation>,
    pub estimated_tokens_before: usize,
    pub estimated_tokens_after: usize,
}

/// Rough, deterministic token estimate: four characters per token.
pub fn estimate_tokens(text: &str) -> usize {
    text.chars().count().div_ceil(4)
}

fn turn_tokens(turn: &ConversationTurn, counter: &dyn TokenCounter) -> usize {
    counter.count_tokens(&turn.content) + TURN_TOKEN_OVERHEAD
}

fn digest_tokens(digest: &SessionDigest, counter: &dyn TokenCounter) -> usize {
    digest
        .bullets
        .iter()
        .map(|bullet| counter.count_tokens(bullet) + TURN_TOKEN_OVERHEAD)
        .sum()
}

/// Returns the `<user_message>...</user_message>` body when `content` carries one, so the
/// 160-char digest budget is spent on the user's text instead of the XML wrapper (risk C1).
fn user_message_body(content: &str) -> &str {
    const OPEN: &str = "<user_message>";
    const CLOSE: &str = "</user_message>";
    if let Some(start) = content.find(OPEN) {
        let body_start = start + OPEN.len();
        if let Some(relative_end) = content[body_start..].find(CLOSE) {
            let body = content[body_start..body_start + relative_end].trim();
            if !body.is_empty() {
                return body;
            }
        }
    }
    content
}

fn is_short_digit_run(text: &str, max_digits: usize) -> bool {
    !text.is_empty() && text.len() <= max_digits && text.chars().all(|c| c.is_ascii_digit())
}

/// Deterministic technical identifiers that must outlive compaction: Oracle `ORA-00054`
/// codes, Siebel `SBL-EAI-04115` codes, `S_*` table names and `vN` document versions.
fn is_technical_ref(token: &str) -> bool {
    if let Some(code) = token.strip_prefix("ORA-") {
        return is_short_digit_run(code, 6);
    }
    if let Some(rest) = token.strip_prefix("SBL-") {
        return match rest.split_once('-') {
            Some((kind, code)) => {
                !kind.is_empty()
                    && kind.chars().all(|c| c.is_ascii_uppercase())
                    && is_short_digit_run(code, 6)
            }
            None => false,
        };
    }
    if token.starts_with("S_") {
        return (4..=40).contains(&token.len())
            && token
                .chars()
                .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_');
    }
    if let Some(version) = token.strip_prefix('v') {
        return is_short_digit_run(version, 3);
    }
    false
}

/// Collects technical identifiers that are present in the scrubbed content but absent from
/// the 160-char head, joined into a deterministic, strictly bounded `[refs: ...]` payload.
fn technical_refs(scrubbed: &str, head: &str) -> String {
    // Token-boundary match: the same delimiter split as the tokenizer below, so a head that
    // happens to contain `v20` or `S_INV_PROFILE` never masks a cut-off `v2` / `S_INV_PROF`.
    let head_tokens: HashSet<&str> = head
        .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '-'))
        .map(|token| token.trim_matches('-'))
        .filter(|token| !token.is_empty())
        .collect();
    let mut refs: Vec<&str> = Vec::new();
    let mut used = 0usize;
    for token in scrubbed.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '-')) {
        let token = token.trim_matches('-');
        if token.is_empty()
            || head_tokens.contains(token)
            || !is_technical_ref(token)
            || refs.contains(&token)
        {
            continue;
        }
        let extra = token.len() + if refs.is_empty() { 0 } else { 2 };
        if refs.len() >= MAX_EXCERPT_REFS || used + extra > REFS_SUFFIX_CHARS {
            break;
        }
        used += extra;
        refs.push(token);
    }
    refs.join(", ")
}

fn excerpt(content: &str) -> String {
    let scrubbed = scrub_secrets(content);
    let display = user_message_body(&scrubbed);
    let mut out: String = display.chars().take(DIGEST_EXCERPT_CHARS).collect();
    if display.chars().count() > DIGEST_EXCERPT_CHARS {
        out.push('…');
    }
    // Risk C1: identifiers cut by the 160-char window (including `<sop_chunk>` bodies hidden
    // behind a `<user_message>` frame) survive as one scrubbed, strictly bounded suffix.
    let refs = scrub_secrets(&technical_refs(&scrubbed, &out));
    if !refs.is_empty() {
        out.push_str(REFS_PREFIX);
        out.push_str(&refs);
        out.push(']');
    }
    out
}

/// A turn is the active SOP frame when it is the newest turn and carries a `<sop_chunk `
/// payload: trimming it mid-frame would unbalance the XML the model is reading.
fn is_active_sop_turn(idx: usize, total: usize, turn: &ConversationTurn) -> bool {
    idx + 1 == total && turn.content.contains("<sop_chunk ")
}

/// Middle-truncates `content` to `limit` chars (head + marker + tail) so the head and tail
/// XML frames stay balanced; content already within budget is returned unchanged.
fn truncate_for_budget(content: &str, limit: usize) -> String {
    let char_len = content.chars().count();
    if char_len <= limit {
        return content.to_string();
    }
    let head_len = limit / 2;
    let tail_len = limit.saturating_sub(head_len).saturating_sub(32);
    let head: String = content.chars().take(head_len).collect();
    let tail: String = content
        .chars()
        .skip(char_len.saturating_sub(tail_len))
        .collect();
    format!("{head}\n... [truncated for context budget] ...\n{tail}")
}

fn stub_for(turn: &ConversationTurn) -> String {
    let name = turn.tool_name.clone().unwrap_or_else(|| "tool".to_string());
    let hash = turn
        .tool_result_sha256
        .clone()
        .unwrap_or_else(|| "unknown".to_string());
    format!("<tool_result name={name} sha256={hash} cleared/>")
}

pub struct ContextCompactor {
    config: AgentLoopConfig,
    audit: Arc<dyn AuditSink>,
    token_counter: Arc<dyn TokenCounter>,
}

impl ContextCompactor {
    pub fn new(config: AgentLoopConfig, audit: Arc<dyn AuditSink>) -> Self {
        Self {
            config,
            audit,
            token_counter: Arc::new(HeuristicTokenCounter),
        }
    }

    pub fn with_token_counter(mut self, token_counter: Arc<dyn TokenCounter>) -> Self {
        self.token_counter = token_counter;
        self
    }

    /// Compacts only when the estimated prompt reaches the configured ratio.
    pub async fn compact(
        &self,
        input: CompactionInput<'_>,
    ) -> Result<CompactionOutcome, TriageError> {
        self.compact_with_overhead(input, 0).await
    }

    /// Compacts when `turns_tokens + overhead_tokens` reaches the configured context ratio.
    /// When `turns.len() <= keep_recent_turns`, still trims oversized turn content so a single
    /// large paste cannot overflow the model context window.
    pub async fn compact_with_overhead(
        &self,
        input: CompactionInput<'_>,
        overhead_tokens: usize,
    ) -> Result<CompactionOutcome, TriageError> {
        let counter = self.token_counter.as_ref();
        let turns_before: usize = input.turns.iter().map(|t| turn_tokens(t, counter)).sum();
        let before = turns_before.saturating_add(overhead_tokens);
        let threshold = (self.config.compaction_ratio * self.config.context_window_tokens as f32)
            .ceil() as usize;
        if before < threshold {
            return Ok(CompactionOutcome {
                compacted: false,
                digest: None,
                turns: input.turns.to_vec(),
                slots: input.slots.clone(),
                stage: input.stage,
                citations: input.citations.to_vec(),
                estimated_tokens_before: before,
                estimated_tokens_after: before,
            });
        }
        // Active-SOP protection below requires at least one kept recent turn (the newest turn
        // carries the live `<sop_chunk>` frame); clamp a misconfigured `0` to `1`.
        let keep = (self.config.keep_recent_turns as usize).max(1);
        let split = input.turns.len().saturating_sub(keep);
        if split == 0 {
            // Even with <= keep_recent_turns, trim oversized turn bodies if the prompt would
            // exceed the compaction budget (e.g. large log paste on Turn 1 or Turn 2).
            let target_turns_budget = threshold.saturating_sub(overhead_tokens).max(256);
            let turn_count = input.turns.len().max(1);
            let per_turn_tokens = (target_turns_budget / turn_count).max(64);
            let max_chars = per_turn_tokens.saturating_mul(3);
            let mut trimmed_any = false;
            let mut turns: Vec<ConversationTurn> = Vec::with_capacity(input.turns.len());
            for (idx, turn) in input.turns.iter().enumerate() {
                let active_sop = is_active_sop_turn(idx, input.turns.len(), turn);
                let char_len = turn.content.chars().count();
                // Avoid bisecting the active turn's `<sop_chunk>` XML frames unless it is
                // dramatically over budget (>2x per-turn char budget); trim prior turns first.
                let effective_limit = if active_sop {
                    max_chars.saturating_mul(2)
                } else {
                    max_chars
                };
                if char_len > effective_limit && max_chars > 64 {
                    trimmed_any = true;
                    turns.push(ConversationTurn {
                        content: truncate_for_budget(&turn.content, effective_limit),
                        ..turn.clone()
                    });
                } else {
                    turns.push(turn.clone());
                }
            }
            if !trimmed_any {
                return Ok(CompactionOutcome {
                    compacted: false,
                    digest: None,
                    turns: input.turns.to_vec(),
                    slots: input.slots.clone(),
                    stage: input.stage,
                    citations: input.citations.to_vec(),
                    estimated_tokens_before: before,
                    estimated_tokens_after: before,
                });
            }
            let after = turns
                .iter()
                .map(|t| turn_tokens(t, counter))
                .sum::<usize>()
                .saturating_add(overhead_tokens);
            let digest = SessionDigest {
                bullets: vec![format!(
                    "oversized turn content trimmed to fit context window ({before} -> {after} est. tokens)"
                )],
            };
            self.audit
                .append(
                    AuditEvent::new(
                        AuditEventKind::ContextCompacted,
                        None,
                        serde_json::json!({
                            "turns_before": input.turns.len(),
                            "turns_after": turns.len(),
                            "kept_turns": turns.len(),
                            "digest_bullets": digest.bullets.len(),
                            "estimated_tokens_before": before,
                            "estimated_tokens_after": after,
                        }),
                    )
                    .with_request_id("context-compacted"),
                )
                .await?;
            return Ok(CompactionOutcome {
                compacted: true,
                digest: Some(digest),
                turns,
                slots: input.slots.clone(),
                stage: input.stage,
                citations: input.citations.to_vec(),
                estimated_tokens_before: before,
                estimated_tokens_after: after,
            });
        }
        let (older, recent) = input.turns.split_at(split);
        let mut bullets: Vec<String> = Vec::new();
        let mut turns: Vec<ConversationTurn> = Vec::new();
        for turn in older {
            match turn.role {
                TurnRole::Tool => {
                    let already_stub = turn.content.starts_with("<tool_result")
                        && turn.content.ends_with("cleared/>");
                    if !already_stub {
                        bullets.push(format!(
                            "turn {} ({}): old tool result cleared",
                            turn.turn_index, turn.stage
                        ));
                    }
                    let stub = stub_for(turn);
                    turns.push(ConversationTurn {
                        content: stub,
                        ..turn.clone()
                    });
                }
                TurnRole::User | TurnRole::Assistant => {
                    let mut bullet = format!(
                        "turn {} ({}): {} - {}",
                        turn.turn_index,
                        turn.stage,
                        turn.role.as_str(),
                        excerpt(&turn.content)
                    );
                    if !turn.slot_delta.is_empty() {
                        bullet.push_str(&format!("; slots: {}", turn.slot_delta.join(", ")));
                    }
                    bullets.push(bullet);
                }
            }
        }
        for citation in input.citations {
            bullets.push(format!(
                "citation: {} v{} sha256={}",
                citation.doc_id,
                citation.doc_version,
                citation.content_sha256.chars().take(12).collect::<String>()
            ));
        }
        let digest = SessionDigest { bullets };
        turns.extend_from_slice(recent);
        let digest_cost = digest_tokens(&digest, counter);
        let mut after = turns.iter().map(|t| turn_tokens(t, counter)).sum::<usize>()
            + digest_cost
            + overhead_tokens;
        // P0-5: When called with real prompt/completion overhead (`compact_with_overhead`),
        // trim oversized recent turn bodies if they would still overflow `context_window_tokens`.
        // Risk C2: the active `<sop_chunk>` frame is protected exactly like the `split == 0`
        // branch — historical turns are trimmed first, and the active SOP turn is only touched
        // (at twice the per-turn budget) when trimming history alone cannot fit the hard window.
        let hard_window = usize::try_from(self.config.context_window_tokens).unwrap_or(usize::MAX);
        if overhead_tokens > 0 && after >= hard_window && !turns.is_empty() {
            let total_turns = turns.len();
            let active_sop_idx = turns
                .iter()
                .enumerate()
                .find(|&(idx, turn)| is_active_sop_turn(idx, total_turns, turn))
                .map(|(idx, _)| idx);
            let budget_for_turns = hard_window
                .saturating_sub(overhead_tokens.saturating_add(digest_cost))
                .max(64);
            let per_turn_tokens = (budget_for_turns / turns.len()).max(32);
            let max_chars = per_turn_tokens.saturating_mul(3).max(160);
            for (idx, turn) in turns.iter_mut().enumerate() {
                if Some(idx) == active_sop_idx || max_chars <= 64 {
                    continue;
                }
                if turn.content.chars().count() > max_chars {
                    let trimmed = truncate_for_budget(&turn.content, max_chars);
                    turn.content = trimmed;
                }
            }
            after = turns.iter().map(|t| turn_tokens(t, counter)).sum::<usize>()
                + digest_cost
                + overhead_tokens;
            if let Some(idx) = active_sop_idx {
                let active_limit = max_chars.saturating_mul(2);
                if after >= hard_window
                    && max_chars > 64
                    && turns[idx].content.chars().count() > active_limit
                {
                    let trimmed = truncate_for_budget(&turns[idx].content, active_limit);
                    turns[idx].content = trimmed;
                    after = turns.iter().map(|t| turn_tokens(t, counter)).sum::<usize>()
                        + digest_cost
                        + overhead_tokens;
                }
            }
        }

        self.audit
            .append(
                AuditEvent::new(
                    AuditEventKind::ContextCompacted,
                    None,
                    serde_json::json!({
                        "turns_before": input.turns.len(),
                        "turns_after": turns.len(),
                        "kept_turns": recent.len(),
                        "digest_bullets": digest.bullets.len(),
                        "estimated_tokens_before": before,
                        "estimated_tokens_after": after,
                    }),
                )
                .with_request_id("context-compacted"),
            )
            .await?;

        Ok(CompactionOutcome {
            compacted: true,
            digest: Some(digest),
            turns,
            slots: input.slots.clone(),
            stage: input.stage,
            citations: input.citations.to_vec(),
            estimated_tokens_before: before,
            estimated_tokens_after: after,
        })
    }
}
