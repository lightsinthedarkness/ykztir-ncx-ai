//! Slice F5.4 (SPEC-F5 D6, AC-F5-06) — 16-turn token compaction consistency probe.
//!
//! Tier 1 deterministic probes over `crates/triage-engine/src/agent/compaction.rs`:
//! 1. 16 user turns on a single topic (EBIS `ORA-00054` / `S_INV_PROF` / `v2` planted past the
//!    160-char excerpt cut) keep the critical facts and the active `<sop_chunk>` frame intact.
//! 2. 18 turns `A -> B -> A` (topic switch resets digest + history, mirroring
//!    `sessions.rs:1778-1779` and the `conversation_history` topic boundary) prove zero
//!    cross-topic contamination and fact recovery on the return to topic A.
//! 3. `split > 0` under hard-window pressure trims historical turns before the active SOP turn.
//!
//! Zero network, zero LLM calls, zero PostgreSQL: the compactor is deterministic by design.
//! Every digest assertion targets the digest itself (not only the replayed prompt) so the
//! C1 (`excerpt()`) regression is locked, and every turn is synthetic (zero PII).

use std::num::NonZeroU32;
use std::sync::Arc;

use sop_core::{sha256_bytes, SopSegment};
use triage_engine::agent::agent_loop::MAX_DIGEST_BULLETS;
use triage_engine::agent::compaction::{
    estimate_tokens, CompactionInput, ContextCompactor, ConversationTurn, TurnRole,
    DIGEST_EXCERPT_MAX_CHARS,
};
use triage_engine::{
    AgentLoopConfig, AuditEventKind, AuditSink, Citation, Environment, InMemoryAuditSink,
    TriageSlots, TriageStage,
};

/// Historical UAT profile (`UAT-SIGNOFF-CHECKLIST.md:67`): 4096-token window, ratio 0.75,
/// keep the last 6 turns verbatim.
const CONTEXT_WINDOW_TOKENS: u32 = 4_096;
/// System prompt + turn metadata + tool schemas + `max_completion_tokens` (640) reservation.
const PROMPT_OVERHEAD_TOKENS: usize = 1_200;
/// Pattern used in `agent_loop.rs:1983-1990` for the active SOP frame.
const ACTIVE_SOP_MARKER: &str = "<sop_chunk ";
const TRUNCATION_MARKER: &str = "[truncated for context budget]";

fn probe_config() -> AgentLoopConfig {
    AgentLoopConfig {
        context_window_tokens: CONTEXT_WINDOW_TOKENS,
        compaction_ratio: 0.75,
        keep_recent_turns: 6,
        ..AgentLoopConfig::default()
    }
}

fn probe_slots() -> TriageSlots {
    TriageSlots {
        segment: Some(SopSegment::Ebis),
        environment: Some(Environment::Prod),
        symptom: Some("workflow tidak bisa dibuka".to_string()),
        component: Some("workflow".to_string()),
        has_log_paste: false,
    }
}

fn probe_citation(doc_id: &str, version: u32, seed: &[u8]) -> Citation {
    Citation {
        doc_id: doc_id.to_string(),
        chunk_id: None,
        source_filename: format!("SOP {doc_id}.docx"),
        segment: SopSegment::Ebis,
        doc_version: NonZeroU32::new(version).expect("doc version"),
        section_heading: "Troubleshooting".to_string(),
        content_sha256: sha256_bytes(seed),
        asset_ids: Vec::new(),
        visible_evidence_sha256: None,
        truncated: None,
    }
}

/// Digit-free filler so planted identifiers are the only technical refs in a turn.
const FILLER: &str =
    "langkah investigasi awal pada menu workflow tanpa kode kesalahan apa pun di baris ini ";

fn filler(chars: usize) -> String {
    let mut out = String::with_capacity(chars + FILLER.len());
    while out.chars().count() < chars {
        out.push_str(FILLER);
    }
    out.chars().take(chars).collect()
}

/// `sessions.rs:677` stores user messages inside a `<user_message>` frame.
fn user_frame(inner: &str) -> String {
    format!("<user_message>\n{inner}\n</user_message>")
}

/// `agent_loop.rs:733` emits `<sop_chunk ...>` frames for retrieved SOP evidence.
fn sop_chunk(doc_id: &str, version: u32, body: &str) -> String {
    format!(
        "<sop_chunk doc_id=\"{doc_id}\" chunk_id=\"{doc_id}-0007\" doc_version=\"{version}\" \
         content_sha256=\"{}\">\n{body}\n</sop_chunk>",
        sha256_bytes(b"probe-sop-chunk")
    )
}

fn probe_turn(
    turn_index: u32,
    stage: TriageStage,
    role: TurnRole,
    content: String,
) -> ConversationTurn {
    ConversationTurn {
        turn_index,
        stage,
        role,
        content,
        tool_name: (role == TurnRole::Tool).then(|| "sop_search".to_string()),
        tool_result_sha256: (role == TurnRole::Tool).then(|| sha256_bytes(b"probe-tool-result")),
        slot_delta: Vec::new(),
    }
}

/// Drives `ContextCompactor` the same way `AgentLoop::compact_history` does: append the turn,
/// compact with real prompt/completion overhead, merge digest bullets (deduped, capped at
/// `MAX_DIGEST_BULLETS`), and replace history with the surviving turns.
struct ProbeSession {
    compactor: ContextCompactor,
    config: AgentLoopConfig,
    slots: TriageSlots,
    overhead_tokens: usize,
    history: Vec<ConversationTurn>,
    digest: Vec<String>,
    next_turn_index: u32,
    compactions: usize,
    max_after_tokens: usize,
    last_after_tokens: usize,
    session_tokens: usize,
}

impl ProbeSession {
    fn new(config: AgentLoopConfig, audit: Arc<InMemoryAuditSink>, overhead_tokens: usize) -> Self {
        Self {
            compactor: ContextCompactor::new(config.clone(), audit),
            config,
            slots: probe_slots(),
            overhead_tokens,
            history: Vec::new(),
            digest: Vec::new(),
            next_turn_index: 0,
            compactions: 0,
            max_after_tokens: 0,
            last_after_tokens: 0,
            session_tokens: 0,
        }
    }

    /// `sessions.rs:1778-1779` clears `persisted_session_digest` on a fresh-topic retrieval and
    /// `conversation_history` scopes turns to the current topic boundary: a new topic starts with
    /// no digest and no history, while the stable session slots survive untouched.
    fn reset_for_new_topic(&mut self) {
        self.history.clear();
        self.digest.clear();
    }

    async fn step(
        &mut self,
        stage: TriageStage,
        role: TurnRole,
        content: String,
        citations: &[Citation],
    ) -> bool {
        self.next_turn_index += 1;
        let turn = probe_turn(self.next_turn_index, stage, role, content.clone());
        self.history.push(turn);
        let outcome = self
            .compactor
            .compact_with_overhead(
                CompactionInput {
                    turns: &self.history,
                    slots: &self.slots,
                    stage,
                    citations,
                },
                self.overhead_tokens,
            )
            .await
            .expect("probe compaction must not fail");
        // Session state is never rebuilt from the digest: slots/stage/citations round-trip.
        assert_eq!(outcome.slots, self.slots, "slots must survive compaction");
        assert_eq!(outcome.stage, stage, "stage must survive compaction");
        assert_eq!(
            outcome.citations.as_slice(),
            citations,
            "citations must survive compaction"
        );
        self.last_after_tokens = outcome.estimated_tokens_after;
        if outcome.estimated_tokens_after > self.max_after_tokens {
            self.max_after_tokens = outcome.estimated_tokens_after;
        }
        if role == TurnRole::Assistant {
            self.session_tokens += estimate_tokens(&content);
            assert!(
                self.session_tokens <= self.config.max_session_tokens as usize,
                "session tokens must stay inside max_session_tokens, got {}",
                self.session_tokens
            );
        }
        if outcome.compacted {
            self.compactions += 1;
            if let Some(digest) = outcome.digest {
                for bullet in digest.bullets {
                    if !self.digest.contains(&bullet) {
                        self.digest.push(bullet);
                    }
                }
                if self.digest.len() > MAX_DIGEST_BULLETS {
                    let excess = self.digest.len() - MAX_DIGEST_BULLETS;
                    self.digest.drain(..excess);
                }
            }
            self.history = outcome.turns;
        }
        outcome.compacted
    }

    /// The prompt the model actually sees: `<session_digest>` bullets, the surviving turns and
    /// the live citations.
    fn prompt(&self, citations: &[Citation]) -> String {
        let mut parts: Vec<String> = self.digest.clone();
        parts.extend(self.history.iter().map(|turn| turn.content.clone()));
        parts.extend(
            citations
                .iter()
                .map(|citation| format!("citation: {} v{}", citation.doc_id, citation.doc_version)),
        );
        parts.join("\n")
    }

    fn digest_text(&self) -> String {
        self.digest.join("\n")
    }
}

async fn context_compacted_events(audit: &InMemoryAuditSink) -> usize {
    audit
        .kinds()
        .await
        .iter()
        .filter(|kind| **kind == AuditEventKind::ContextCompacted)
        .count()
}

#[tokio::test]
async fn compaction_16_turn_single_topic_preserves_critical_facts_and_active_sop_frame() {
    let audit = Arc::new(InMemoryAuditSink::new());
    let mut session = ProbeSession::new(probe_config(), Arc::clone(&audit), PROMPT_OVERHEAD_TOKENS);
    let citations = vec![probe_citation(
        "ebis-inventory-doc",
        2,
        b"ebis-inventory-chunk",
    )];
    let mut active_sop_content = String::new();

    for user_turn in 1..=16u32 {
        match user_turn {
            1 => {
                // Critical facts sit past the 160-char excerpt cut and behind the
                // `<user_message>` wrapper; the trailing credential must be scrubbed.
                let inner = format!(
                    "{} gagal dengan ORA-00054 pada tabel S_INV_PROF dokumen v2 password=hunter2",
                    filler(175)
                );
                session
                    .step(
                        TriageStage::Interview,
                        TurnRole::User,
                        user_frame(&inner),
                        &citations,
                    )
                    .await;
                session
                    .step(
                        TriageStage::Interview,
                        TurnRole::Assistant,
                        format!(
                            "Baik, saya catat gejala pada menu workflow. {}",
                            filler(120)
                        ),
                        &citations,
                    )
                    .await;
            }
            2 => {
                let inner = format!(
                    "{} setelah commit muncul ORA-00054 pada S_INV_PROF (dokumen v2) saat update",
                    filler(180)
                );
                session
                    .step(
                        TriageStage::Analyze,
                        TurnRole::User,
                        user_frame(&inner),
                        &citations,
                    )
                    .await;
                session
                    .step(
                        TriageStage::Analyze,
                        TurnRole::Assistant,
                        format!(
                            "Mencari SOP terkait lewat pencarian dokumen. {}",
                            filler(140)
                        ),
                        &citations,
                    )
                    .await;
            }
            3 => {
                let tool_content = format!(
                    "<tool_result name=sop_search sha256={}>{}</tool_result>",
                    sha256_bytes(b"probe-tool-result"),
                    filler(500)
                );
                session
                    .step(
                        TriageStage::Analyze,
                        TurnRole::Tool,
                        tool_content,
                        &citations,
                    )
                    .await;
                session
                    .step(
                        TriageStage::Analyze,
                        TurnRole::Assistant,
                        format!(
                            "Langkah SOP: periksa sesi yang menahan baris. {}",
                            filler(260)
                        ),
                        &citations,
                    )
                    .await;
            }
            16 => {
                let body = format!(
                    "Langkah aktif SOP untuk ORA-00054 pada S_INV_PROF: {} akhiri dengan verifikasi.",
                    filler(900)
                );
                let content = format!(
                    "{}\n{}",
                    sop_chunk("ebis-inventory-doc", 2, &body),
                    user_frame(&format!("{} lanjutkan langkah ini", filler(200)))
                );
                active_sop_content = content.clone();
                session
                    .step(TriageStage::Analyze, TurnRole::User, content, &citations)
                    .await;
                session
                    .step(
                        TriageStage::Analyze,
                        TurnRole::Assistant,
                        format!("Menjalankan langkah SOP aktif. {}", filler(300)),
                        &citations,
                    )
                    .await;
            }
            other => {
                session
                    .step(
                        TriageStage::Analyze,
                        TurnRole::User,
                        user_frame(&format!(
                            "{} pertanyaan lanjutan nomor {other}",
                            filler(520)
                        )),
                        &citations,
                    )
                    .await;
                session
                    .step(
                        TriageStage::Analyze,
                        TurnRole::Assistant,
                        format!("Jawaban lanjutan {other}: {}", filler(600)),
                        &citations,
                    )
                    .await;
            }
        }
    }

    // Compaction ran at least twice, the audit chain recorded it, and every outcome fits the
    // configured context window.
    assert!(
        session.compactions >= 2,
        "16-turn probe must trigger at least two compactions, got {}",
        session.compactions
    );
    assert!(
        context_compacted_events(audit.as_ref()).await >= 2,
        "audit sink must record every ContextCompacted event"
    );
    assert!(
        session.last_after_tokens < CONTEXT_WINDOW_TOKENS as usize,
        "estimated_tokens_after must stay under context_window_tokens, got {}",
        session.last_after_tokens
    );
    assert!(
        session.max_after_tokens < CONTEXT_WINDOW_TOKENS as usize,
        "no turn may exceed context_window_tokens, got {}",
        session.max_after_tokens
    );

    // C1: folded turns keep the facts planted past the 160-char cut, inside a scrubbed,
    // strictly bounded `[refs: ...]` suffix, without the `<user_message>` wrapper.
    let digest_text = session.digest_text();
    assert!(
        digest_text.contains("ORA-00054"),
        "digest must retain ORA-00054: {digest_text}"
    );
    assert!(
        digest_text.contains("S_INV_PROF"),
        "digest must retain S_INV_PROF: {digest_text}"
    );
    assert!(
        digest_text.contains("[refs: ORA-00054, S_INV_PROF, v2]"),
        "digest must append the scrubbed technical refs: {digest_text}"
    );
    assert!(
        !digest_text.contains("<user_message>"),
        "the digest must unwrap <user_message>: {digest_text}"
    );
    assert!(
        !digest_text.contains("hunter2"),
        "the digest must never leak credentials: {digest_text}"
    );
    let first_bullet = session
        .digest
        .iter()
        .find(|bullet| bullet.starts_with("turn 1 (INTERVIEW): user - "))
        .expect("turn 1 must be folded into a digest bullet");
    assert!(
        first_bullet.ends_with("[refs: ORA-00054, S_INV_PROF, v2]"),
        "turn 1 bullet must end with the refs suffix: {first_bullet}"
    );
    let prefix_chars = "turn 1 (INTERVIEW): user - ".chars().count();
    let excerpt_chars = first_bullet.chars().count() - prefix_chars;
    assert!(
        excerpt_chars <= DIGEST_EXCERPT_MAX_CHARS,
        "digest excerpt must stay within {DIGEST_EXCERPT_MAX_CHARS} chars, got {excerpt_chars}"
    );
    for bullet in &session.digest {
        assert!(
            bullet.chars().count() <= 40 + DIGEST_EXCERPT_MAX_CHARS,
            "digest bullet must stay bounded: {bullet}"
        );
    }

    // The active `<sop_chunk>` frame survives byte-identical and balanced.
    let active_sop_turn = session
        .history
        .iter()
        .find(|turn| turn.content.contains(ACTIVE_SOP_MARKER))
        .expect("the active SOP turn must survive compaction");
    assert_eq!(
        active_sop_turn.content, active_sop_content,
        "the active SOP frame must not be rewritten"
    );
    assert_eq!(
        active_sop_turn.content.matches(ACTIVE_SOP_MARKER).count(),
        1
    );
    assert_eq!(active_sop_turn.content.matches("</sop_chunk>").count(), 1);
    let prompt = session.prompt(&citations);
    assert_eq!(
        prompt.matches(ACTIVE_SOP_MARKER).count(),
        prompt.matches("</sop_chunk>").count(),
        "the replayed prompt must keep the <sop_chunk> frame balanced"
    );
    assert_eq!(prompt.matches(ACTIVE_SOP_MARKER).count(), 1);
    assert!(
        prompt.contains("ORA-00054") && prompt.contains("S_INV_PROF"),
        "the replayed prompt must keep the critical facts"
    );
    assert!(
        !prompt.contains("hunter2"),
        "no credential may leak into the replayed prompt"
    );
}

#[tokio::test]
async fn compaction_18_turn_a_b_a_topic_switch_zero_cross_contamination_and_fact_recovery() {
    let audit = Arc::new(InMemoryAuditSink::new());
    let mut session = ProbeSession::new(probe_config(), Arc::clone(&audit), PROMPT_OVERHEAD_TOKENS);
    let topic_a = vec![probe_citation("ebis-inventory-doc", 2, b"topic-a-chunk")];
    let topic_b = vec![probe_citation("ebis-refund-doc", 1, b"topic-b-chunk")];
    let stable_slots = session.slots.clone();
    let topic_a_markers = ["ORA-00054", "S_INV_PROF", "ebis-inventory-doc"];
    let topic_b_markers = ["SBL-EAI-04115", "S_ORG_EXT", "ebis-refund-doc"];

    let mut phase_compactions = vec![0usize; 3];
    let mut digest_b = String::new();
    let mut prompt_b = String::new();
    let mut digest_a2 = String::new();
    let mut prompt_a2 = String::new();

    for turn in 1..=18u32 {
        let phase = if turn < 7 {
            0usize
        } else if turn < 13 {
            1usize
        } else {
            2usize
        };
        if turn == 7 || turn == 13 {
            session.reset_for_new_topic();
        }
        let citations: &[Citation] = if phase == 1 { &topic_b } else { &topic_a };
        let (user_content, assistant_content) = match (phase, turn) {
            (0, 1) => (
                user_frame(&format!(
                    "{} muncul ORA-00054 pada tabel S_INV_PROF terkait stok dokumen v2",
                    filler(180)
                )),
                format!("Mencari SOP inventori EBIS. {}", filler(520)),
            ),
            (1, 7) => (
                user_frame(&format!(
                    "{} gagal refund dengan SBL-EAI-04115 pada tabel S_ORG_EXT dokumen v1",
                    filler(180)
                )),
                format!("Mencari SOP refund EBIS. {}", filler(520)),
            ),
            (2, 13) => (
                format!(
                    "{}\n{}",
                    sop_chunk(
                        "ebis-inventory-doc",
                        2,
                        &format!(
                            "Langkah SOP inventori untuk ORA-00054 pada S_INV_PROF: {} selesai.",
                            filler(240)
                        )
                    ),
                    user_frame(&format!("{} kembali ke topik stok", filler(200)))
                ),
                format!("Melanjutkan SOP inventori EBIS. {}", filler(520)),
            ),
            (0, other) => (
                user_frame(&format!("{} pertanyaan A{other} tentang stok", filler(700))),
                format!(
                    "Jawaban A{other}: periksa sesi pada S_INV_PROF lalu ulangi. {}",
                    filler(700)
                ),
            ),
            (1, other) => (
                user_frame(&format!(
                    "{} pertanyaan B{other} tentang refund",
                    filler(700)
                )),
                format!(
                    "Jawaban B{other}: periksa S_ORG_EXT ketika SBL-EAI-04115 muncul. {}",
                    filler(700)
                ),
            ),
            _ => (
                user_frame(&format!(
                    "{} pertanyaan A{other} lanjutan stok",
                    filler(700),
                    other = turn
                )),
                format!(
                    "Jawaban A{other} lanjutan: periksa S_INV_PROF. {}",
                    filler(700),
                    other = turn
                ),
            ),
        };

        let before_compactions = session.compactions;
        session
            .step(
                TriageStage::Analyze,
                TurnRole::User,
                user_content,
                citations,
            )
            .await;
        session
            .step(
                TriageStage::Analyze,
                TurnRole::Assistant,
                assistant_content,
                citations,
            )
            .await;
        phase_compactions[phase] += session.compactions - before_compactions;

        // Zero cross-topic contamination on EVERY turn of phase B and of the A-return.
        let prompt = session.prompt(citations);
        if phase == 1 {
            for marker in topic_a_markers {
                assert!(
                    !prompt.contains(marker),
                    "topic A marker {marker} leaked into topic B at turn {turn}"
                );
            }
        } else if phase == 2 {
            for marker in topic_b_markers {
                assert!(
                    !prompt.contains(marker),
                    "topic B marker {marker} leaked into the A-return at turn {turn}"
                );
            }
        }
        if turn == 12 {
            digest_b = session.digest_text();
            prompt_b = prompt.clone();
        }
        if turn == 18 {
            digest_a2 = session.digest_text();
            prompt_a2 = prompt.clone();
        }
    }

    // Each phase compacted at least once: the probe really exercises folded digests per topic.
    assert!(
        phase_compactions.iter().all(|count| *count >= 1),
        "every phase must compact at least once, got {phase_compactions:?}"
    );
    assert!(session.compactions >= 3);
    assert!(context_compacted_events(audit.as_ref()).await >= 3);
    assert!(
        session.max_after_tokens < CONTEXT_WINDOW_TOKENS as usize,
        "no turn may exceed context_window_tokens, got {}",
        session.max_after_tokens
    );
    assert!(
        session.session_tokens <= session.config.max_session_tokens as usize,
        "accumulated session_tokens must respect max_session_tokens"
    );
    // Stable session state (segment/symptom/environment) survives every topic switch.
    assert_eq!(
        session.slots, stable_slots,
        "stable session slots must survive A -> B -> A"
    );

    // Phase B digest: only topic B evidence, with the fact planted past the excerpt cut.
    assert!(
        digest_b.contains("[refs: SBL-EAI-04115, S_ORG_EXT, v1]"),
        "topic B digest must keep its technical refs: {digest_b}"
    );
    assert!(
        digest_b.contains("citation: ebis-refund-doc v1"),
        "topic B digest must carry the B citation: {digest_b}"
    );
    assert!(
        digest_b.contains("SBL-EAI-04115") && digest_b.contains("S_ORG_EXT"),
        "topic B digest must retain its critical facts: {digest_b}"
    );
    for marker in topic_a_markers {
        assert!(
            !digest_b.contains(marker),
            "topic A marker {marker} leaked into the topic B digest: {digest_b}"
        );
        assert!(
            !prompt_b.contains(marker),
            "topic A marker {marker} leaked into the topic B prompt"
        );
    }

    // Return to topic A: facts recovered (fresh retrieval + digest refs), zero topic B residue.
    assert!(
        digest_a2.contains("[refs: ORA-00054, S_INV_PROF]"),
        "A-return digest must keep the recovered technical refs: {digest_a2}"
    );
    assert!(
        digest_a2.contains("citation: ebis-inventory-doc v2"),
        "A-return digest must carry the fresh A citation: {digest_a2}"
    );
    assert!(
        prompt_a2.contains("ORA-00054") && prompt_a2.contains("S_INV_PROF"),
        "the A-return prompt must recover the critical facts"
    );
    for marker in topic_b_markers {
        assert!(
            !digest_a2.contains(marker),
            "topic B marker {marker} leaked into the A-return digest: {digest_a2}"
        );
        assert!(
            !prompt_a2.contains(marker),
            "topic B marker {marker} leaked into the A-return prompt"
        );
    }
}

#[tokio::test]
async fn compaction_split_branch_protects_active_sop_turn_under_hard_window_pressure() {
    let config = probe_config();
    assert!(
        config.keep_recent_turns < 10,
        "the split > 0 branch requires more turns than keep_recent_turns"
    );
    let audit = Arc::new(InMemoryAuditSink::new());
    let citations = vec![probe_citation(
        "ebis-inventory-doc",
        2,
        b"ebis-inventory-chunk",
    )];
    let slots = probe_slots();

    let mut turns: Vec<ConversationTurn> = vec![
        probe_turn(
            1,
            TriageStage::Interview,
            TurnRole::User,
            user_frame(&format!("{} gejala awal", filler(60))),
        ),
        probe_turn(
            2,
            TriageStage::Interview,
            TurnRole::Assistant,
            format!("Baik, dicatat. {}", filler(60)),
        ),
        probe_turn(
            3,
            TriageStage::Analyze,
            TurnRole::User,
            user_frame(&format!("{} analisis", filler(60))),
        ),
        probe_turn(
            4,
            TriageStage::Analyze,
            TurnRole::Assistant,
            format!("Analisis awal. {}", filler(60)),
        ),
    ];
    for index in 5..=9u32 {
        turns.push(probe_turn(
            index,
            TriageStage::Analyze,
            TurnRole::User,
            user_frame(&format!("{} riwayat {index}", filler(1_600))),
        ));
    }
    let active_body: String = format!(
        "Langkah aktif SOP untuk ORA-00054 pada S_INV_PROF: {} verifikasi akhir.",
        filler(2_000)
    )
    .chars()
    .take(2_200)
    .collect();
    let active_content = sop_chunk("ebis-inventory-doc", 2, &active_body);
    turns.push(probe_turn(
        10,
        TriageStage::Analyze,
        TurnRole::User,
        active_content.clone(),
    ));
    assert_eq!(turns.len(), 10);
    assert!(
        turns.len() > config.keep_recent_turns as usize,
        "the probe must exercise the split > 0 branch"
    );

    let audit_sink: Arc<dyn AuditSink> = audit.clone();
    let compactor = ContextCompactor::new(config.clone(), audit_sink);
    // 1600 overhead tokens pushes `turns + digest + overhead` past the 4096-token hard window
    // even after the older turns are folded, so the P0-5 trim loop runs on this turn.
    let outcome = compactor
        .compact_with_overhead(
            CompactionInput {
                turns: &turns,
                slots: &slots,
                stage: TriageStage::Analyze,
                citations: &citations,
            },
            1_600,
        )
        .await
        .expect("probe compaction must not fail");

    let threshold = (config.compaction_ratio * config.context_window_tokens as f32).ceil() as usize;
    assert!(outcome.compacted, "hard-window pressure must compact");
    assert!(
        outcome.estimated_tokens_before >= threshold,
        "probe must start above the compaction threshold"
    );
    assert!(
        audit.contains_kind(AuditEventKind::ContextCompacted).await,
        "ContextCompacted must be audited"
    );
    // Split branch: the last `keep_recent_turns` turns survive, the older four are folded.
    assert_eq!(
        outcome.turns.len(),
        6,
        "split > 0 keeps the six recent turns"
    );
    let digest = outcome.digest.expect("digest");
    assert_eq!(
        digest
            .bullets
            .iter()
            .filter(|bullet| bullet.starts_with("turn "))
            .count(),
        4,
        "the four historical turns must be folded into digest bullets"
    );
    assert!(digest
        .bullets
        .iter()
        .any(|bullet| bullet.starts_with("citation: ebis-inventory-doc v2")));

    // C2: historical turns are trimmed first ...
    for (index, turn) in outcome.turns[..5].iter().enumerate() {
        assert!(
            turn.content.contains(TRUNCATION_MARKER),
            "historical turn {} must be trimmed under hard-window pressure",
            index + 5
        );
    }
    // ... and the active `<sop_chunk>` frame stays byte-identical and balanced.
    assert_eq!(
        outcome.turns[5].content, active_content,
        "the active SOP turn must not be trimmed while history is trimmed first"
    );
    assert_eq!(
        outcome.turns[5].content.matches(ACTIVE_SOP_MARKER).count(),
        1
    );
    assert_eq!(outcome.turns[5].content.matches("</sop_chunk>").count(), 1);
    assert_eq!(
        outcome.turns[5].content.matches(ACTIVE_SOP_MARKER).count(),
        outcome.turns[5].content.matches("</sop_chunk>").count()
    );
    assert!(
        outcome.estimated_tokens_after < CONTEXT_WINDOW_TOKENS as usize,
        "trimmed prompt must fit inside context_window_tokens, got {}",
        outcome.estimated_tokens_after
    );
    assert!(outcome.estimated_tokens_after < outcome.estimated_tokens_before);
    assert_eq!(outcome.slots, slots);
}
