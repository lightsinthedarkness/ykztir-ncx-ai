//! Gate: deterministic context compaction (spec §6.3).

use std::num::NonZeroU32;
use std::sync::Arc;

use sop_core::{sha256_bytes, SopSegment};
use triage_engine::agent::compaction::{
    CompactionInput, ContextCompactor, ConversationTurn, TurnRole,
};
use triage_engine::{
    AgentLoopConfig, AuditEventKind, Citation, Environment, InMemoryAuditSink, TriageSlots,
    TriageStage,
};

fn config() -> AgentLoopConfig {
    AgentLoopConfig {
        context_window_tokens: 2_048,
        ..AgentLoopConfig::default()
    }
}

fn slots() -> TriageSlots {
    TriageSlots {
        segment: Some(SopSegment::Ebis),
        environment: Some(Environment::Prod),
        symptom: Some("workflow tidak bisa dibuka".to_string()),
        component: Some("workflow".to_string()),
        has_log_paste: true,
    }
}

fn citation() -> Citation {
    Citation {
        doc_id: "ebis-doc".to_string(),
        chunk_id: None,
        source_filename: "SOP Workflow.docx".to_string(),
        segment: SopSegment::Ebis,
        doc_version: NonZeroU32::new(2).expect("version"),
        section_heading: "Troubleshooting".to_string(),
        content_sha256: sha256_bytes(b"chunk"),
        asset_ids: vec!["ebis-doc:v2:img0".to_string()],
        visible_evidence_sha256: None,
        truncated: None,
    }
}

fn turn(index: u32, role: TurnRole, content: String) -> ConversationTurn {
    ConversationTurn {
        turn_index: index,
        stage: TriageStage::Analyze,
        role,
        content,
        tool_name: (role == TurnRole::Tool).then(|| "sop_search".to_string()),
        tool_result_sha256: (role == TurnRole::Tool).then(|| sha256_bytes(b"tool")),
        slot_delta: vec!["symptom".to_string()],
    }
}

fn long_turn(index: u32, role: TurnRole) -> ConversationTurn {
    let tail = if index == 2 {
        " password=hunter2".to_string()
    } else {
        String::new()
    };
    turn(
        index,
        role,
        format!("log line {index} {} {}", "x".repeat(1_200), tail),
    )
}

#[tokio::test]
async fn active_frame_survives_beyond_recent_tail_or_fails_explicitly() {
    let compactor = ContextCompactor::new(config(), Arc::new(InMemoryAuditSink::new()));
    let mut turns = vec![
        long_turn(1, TurnRole::Assistant),
        turn(
            2,
            TurnRole::User,
            format!("<sop_chunk id='B'>{}</sop_chunk>", "b".repeat(1800)),
        ),
    ];
    for index in 3..=10 {
        turns.push(long_turn(
            index,
            if index % 2 == 0 {
                TurnRole::Tool
            } else {
                TurnRole::Assistant
            },
        ));
    }
    let slots = slots();
    let input = CompactionInput {
        turns: &turns,
        slots: &slots,
        stage: TriageStage::Analyze,
        citations: &[],
    };
    let outcome = compactor
        .compact_with_overhead(input, 600)
        .await
        .expect("fits after trimming");
    assert!(outcome.turns.contains(&turns[1]));
    assert!(outcome.estimated_tokens_after < 2048);
    let error = compactor
        .compact_with_overhead(input, 1700)
        .await
        .expect_err("frame cannot fit");
    assert_eq!(
        error.code,
        triage_engine::TriageErrorCode::LoopBudgetExhausted
    );
}

#[tokio::test]
async fn compaction_keeps_recent_turns_and_guards_session_state() {
    let audit = Arc::new(InMemoryAuditSink::new());
    let compactor = ContextCompactor::new(config(), audit.clone());
    let turns: Vec<ConversationTurn> = (1..=12)
        .map(|index| match index % 3 {
            0 => long_turn(index, TurnRole::Tool),
            1 => long_turn(index, TurnRole::Assistant),
            _ => long_turn(index, TurnRole::User),
        })
        .collect();
    let slots = slots();
    let stage = TriageStage::Analyze;
    let citations = vec![citation()];
    let outcome = compactor
        .compact(CompactionInput {
            turns: &turns,
            slots: &slots,
            stage,
            citations: &citations,
        })
        .await
        .expect("compact");

    assert!(outcome.compacted);
    // 12 turns, keep the last 6 verbatim; older user/assistant turns fold into the
    // digest while older tool results survive as one-line stubs.
    let recent = &turns[6..];
    assert_eq!(&outcome.turns[outcome.turns.len() - 6..], recent);
    let stubs = outcome.turns.len() - 6;
    assert!(stubs > 0, "old tool results must remain as stubs");
    for stub in &outcome.turns[..stubs] {
        assert!(stub.content.starts_with("<tool_result"));
        assert!(stub.content.ends_with("cleared/>"));
    }
    let digest = outcome.digest.expect("digest");
    assert!(!digest.bullets.is_empty());
    assert!(digest
        .bullets
        .iter()
        .any(|bullet| bullet.contains("citation")));
    assert!(
        !digest.bullets.join("\n").contains("hunter2"),
        "the digest must be scrubbed"
    );

    // Session state is preserved exactly, never rebuilt from the digest.
    assert_eq!(outcome.slots, slots);
    assert_eq!(outcome.stage, stage);
    assert_eq!(outcome.citations, citations);
    assert!(outcome.estimated_tokens_after < outcome.estimated_tokens_before);
    assert!(audit.contains_kind(AuditEventKind::ContextCompacted).await);
}

#[tokio::test]
async fn compaction_is_a_noop_below_the_threshold() {
    let audit = Arc::new(InMemoryAuditSink::new());
    let compactor = ContextCompactor::new(config(), audit.clone());
    let turns = vec![
        turn(1, TurnRole::User, "short question".to_string()),
        turn(2, TurnRole::Assistant, "short answer".to_string()),
    ];
    let slots = slots();
    let citations = vec![citation()];
    let outcome = compactor
        .compact(CompactionInput {
            turns: &turns,
            slots: &slots,
            stage: TriageStage::Interview,
            citations: &citations,
        })
        .await
        .expect("compact");
    assert!(!outcome.compacted);
    assert!(outcome.digest.is_none());
    assert_eq!(outcome.turns, turns);
    assert_eq!(
        outcome.estimated_tokens_before,
        outcome.estimated_tokens_after
    );
    assert_eq!(audit.count().await, 0);
}

#[tokio::test]
async fn recompaction_does_not_duplicate_cleared_stub_bullets() {
    let audit = Arc::new(InMemoryAuditSink::new());
    let compactor = ContextCompactor::new(config(), audit);
    let stub = format!(
        "<tool_result name=sop_search sha256={} cleared/>",
        sha256_bytes(b"tool")
    );
    let mut turns = vec![ConversationTurn {
        turn_index: 1,
        stage: TriageStage::Analyze,
        role: TurnRole::Tool,
        content: stub,
        tool_name: Some("sop_search".to_string()),
        tool_result_sha256: Some(sha256_bytes(b"tool")),
        slot_delta: Vec::new(),
    }];
    for index in 2..=10 {
        turns.push(long_turn(index, TurnRole::User));
    }
    let slots = slots();
    let citations = vec![citation()];
    let outcome = compactor
        .compact(CompactionInput {
            turns: &turns,
            slots: &slots,
            stage: TriageStage::Analyze,
            citations: &citations,
        })
        .await
        .expect("compact");
    assert!(outcome.compacted);
    let digest = outcome.digest.expect("digest");
    assert!(
        !digest
            .bullets
            .iter()
            .any(|bullet| bullet.contains("old tool result cleared")),
        "an existing cleared stub must not add another bullet"
    );
    assert!(outcome
        .turns
        .iter()
        .any(|turn| turn.content.contains("cleared/>")));
}

#[test]
fn hf_tokenizer_counter_loads_local_file_counts_tokens_and_rejects_invalid_paths() {
    use std::io::Write;
    use triage_engine::{HfTokenizerCounter, TokenCounter, TriageErrorCode};

    // Minimal valid Hugging Face WordLevel tokenizer JSON (zero network).
    let tokenizer_json = r#"{
        "version": "1.0",
        "truncation": null,
        "padding": null,
        "added_tokens": [],
        "normalizer": null,
        "pre_tokenizer": { "type": "Whitespace" },
        "post_processor": null,
        "decoder": null,
        "model": {
            "type": "WordLevel",
            "vocab": { "[UNK]": 0, "ORA": 1, "01017": 2, "gagal": 3, "login": 4, "OHS": 5 },
            "unk_token": "[UNK]"
        }
    }"#;
    let dir = tempfile::tempdir().expect("tempdir");
    let tok_path = dir.path().join("tokenizer.json");
    let mut f = std::fs::File::create(&tok_path).expect("create");
    f.write_all(tokenizer_json.as_bytes()).expect("write");

    let counter = HfTokenizerCounter::from_file(&tok_path).expect("load local tokenizer");
    assert_eq!(counter.count_tokens(""), 0);
    assert_eq!(counter.count_tokens("ORA 01017 gagal login OHS"), 5);

    // Relative path, directory path, and corrupt JSON all fail closed with ConfigInvalid.
    assert_eq!(
        HfTokenizerCounter::from_file(std::path::Path::new("relative/tokenizer.json"))
            .expect_err("relative path must fail")
            .code,
        TriageErrorCode::ConfigInvalid
    );
    assert_eq!(
        HfTokenizerCounter::from_file(dir.path())
            .expect_err("dir path must fail")
            .code,
        TriageErrorCode::ConfigInvalid
    );
    let bad_path = dir.path().join("bad.json");
    std::fs::write(&bad_path, b"not-json").expect("write bad");
    assert_eq!(
        HfTokenizerCounter::from_file(&bad_path)
            .expect_err("corrupt json must fail")
            .code,
        TriageErrorCode::ConfigInvalid
    );
}

#[tokio::test]
async fn f13_wave1_compactor_accounts_for_overhead_and_trims_oversized_single_turn() {
    use triage_engine::agent::agent_loop::{
        bound_log_paste_for_prompt, MAX_PROMPT_LOG_PASTE_CHARS,
    };

    let mut big_log = "INFO normal startup line\n".repeat(4_000);
    big_log.push_str("2026-12-06 ERROR ORA-01017 invalid username/password\n");
    big_log.push_str(&"INFO trailing status line\n".repeat(1_000));
    let bounded = bound_log_paste_for_prompt(&big_log, MAX_PROMPT_LOG_PASTE_CHARS);
    assert!(bounded.chars().count() <= MAX_PROMPT_LOG_PASTE_CHARS);
    assert!(bounded.contains("ORA-01017"));

    let audit = Arc::new(InMemoryAuditSink::default());
    let compactor = ContextCompactor::new(config(), audit.clone());
    let oversized = vec![ConversationTurn {
        turn_index: 1,
        stage: TriageStage::Interview,
        role: TurnRole::User,
        content: "A".repeat(12_000),
        tool_name: None,
        tool_result_sha256: None,
        slot_delta: Vec::new(),
    }];
    let slots = slots();
    let citations = vec![citation()];
    let outcome = compactor
        .compact_with_overhead(
            CompactionInput {
                turns: &oversized,
                slots: &slots,
                stage: TriageStage::Interview,
                citations: &citations,
            },
            1_000,
        )
        .await
        .expect("compact with overhead");
    assert!(
        outcome.compacted,
        "oversized turn under keep_recent_turns must still trim to fit context budget"
    );
    assert!(outcome.estimated_tokens_after < outcome.estimated_tokens_before);

    // P0-5: When `split > 0` and real overhead pushes recent turns over context_window_tokens,
    // oversized recent turns are trimmed proportionally so prompt + completion fits inside window.
    let many_huge: Vec<ConversationTurn> = (1..=8)
        .map(|i| turn(i, TurnRole::User, "y".repeat(2_000)))
        .collect();
    let multi_out = compactor
        .compact_with_overhead(
            CompactionInput {
                turns: &many_huge,
                slots: &slots,
                stage: TriageStage::Analyze,
                citations: &citations,
            },
            1_024,
        )
        .await
        .expect("compact multi huge with overhead");
    assert!(multi_out.compacted);
    assert!(
        multi_out.estimated_tokens_after < 2_048,
        "recent turns + overhead must fit inside context window, got {}",
        multi_out.estimated_tokens_after
    );
}
