//! Deterministic context compaction at 75% of the context window (spec §6.3).
//!
//! The compactor never calls a model: it keeps the last 6–8 turns verbatim, folds older
//! turns into a bullet digest, replaces older tool results with a one-line stub, and hands
//! back slots, stage and citations untouched. Every string is scrubbed before it reaches
//! the digest or the audit record.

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
/// Per-turn prompt overhead, in estimated tokens.
pub const TURN_TOKEN_OVERHEAD: usize = 4;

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

fn excerpt(content: &str) -> String {
    let scrubbed = scrub_secrets(content);
    let mut out = String::new();
    for ch in scrubbed.chars().take(DIGEST_EXCERPT_CHARS) {
        out.push(ch);
    }
    if scrubbed.chars().count() > DIGEST_EXCERPT_CHARS {
        out.push('…');
    }
    out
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
        let keep = self.config.keep_recent_turns as usize;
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
                let is_active_sop_turn =
                    idx + 1 == input.turns.len() && turn.content.contains("<sop_chunk ");
                let char_len = turn.content.chars().count();
                // Avoid bisecting the active turn's `<sop_chunk>` XML frames unless it is
                // dramatically over budget (>2x per-turn char budget); trim prior turns first.
                let effective_limit = if is_active_sop_turn {
                    max_chars.saturating_mul(2)
                } else {
                    max_chars
                };
                if char_len > effective_limit && max_chars > 64 {
                    trimmed_any = true;
                    let head_len = effective_limit / 2;
                    let tail_len = effective_limit.saturating_sub(head_len).saturating_sub(32);
                    let head: String = turn.content.chars().take(head_len).collect();
                    let tail: String = turn
                        .content
                        .chars()
                        .skip(char_len.saturating_sub(tail_len))
                        .collect();
                    turns.push(ConversationTurn {
                        content: format!("{head}\n... [truncated for context budget] ...\n{tail}"),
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
        let hard_window = usize::try_from(self.config.context_window_tokens).unwrap_or(usize::MAX);
        if overhead_tokens > 0 && after >= hard_window && !turns.is_empty() {
            let budget_for_turns = hard_window
                .saturating_sub(overhead_tokens.saturating_add(digest_cost))
                .max(64);
            let per_turn_tokens = (budget_for_turns / turns.len()).max(32);
            let max_chars = per_turn_tokens.saturating_mul(3).max(160);
            for turn in &mut turns {
                let char_len = turn.content.chars().count();
                if char_len > max_chars {
                    let head_len = max_chars / 2;
                    let tail_len = max_chars.saturating_sub(head_len).saturating_sub(32);
                    let head: String = turn.content.chars().take(head_len).collect();
                    let tail: String = turn
                        .content
                        .chars()
                        .skip(char_len.saturating_sub(tail_len))
                        .collect();
                    turn.content =
                        format!("{head}\n... [truncated for context budget] ...\n{tail}");
                }
            }
            after = turns.iter().map(|t| turn_tokens(t, counter)).sum::<usize>()
                + digest_cost
                + overhead_tokens;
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
