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
        source_filename: "SOP Workflow.docx".to_string(),
        segment: SopSegment::Ebis,
        doc_version: NonZeroU32::new(2).expect("version"),
        section_heading: "Troubleshooting".to_string(),
        content_sha256: sha256_bytes(b"chunk"),
        asset_ids: vec!["ebis-doc:v2:img0".to_string()],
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
