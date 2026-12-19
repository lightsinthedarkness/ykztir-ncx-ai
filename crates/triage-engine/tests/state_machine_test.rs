use std::num::NonZeroU32;

use chrono::Utc;
use serde_json::json;
use sop_core::SopSegment;
use uuid::Uuid;

use triage_engine::error::TriageErrorCode;
use triage_engine::state::machine::{
    Citation, Confirmation, ConfirmedAnalysis, RecordedGap, StageNotice, StageSignal, StateMachine,
    StateMachineConfig, TriageStage, TriageState, VerdictKind,
};
use triage_engine::state::slots::{Environment, SlotPatch, TriageSlots};

fn citation(doc_id: &str) -> Citation {
    Citation {
        doc_id: doc_id.to_string(),
        chunk_id: None,
        source_filename: "SOP Config HTTPS Ebis.docx".to_string(),
        segment: SopSegment::Ebis,
        doc_version: NonZeroU32::new(2).expect("non-zero"),
        section_heading: "Konfigurasi HTTPS".to_string(),
        content_sha256: "a".repeat(64),
        asset_ids: vec!["ebis:v2:img0".to_string()],
        visible_evidence_sha256: None,
        truncated: None,
    }
}

fn gap() -> RecordedGap {
    RecordedGap {
        gap_id: Uuid::new_v4(),
        segment: SopSegment::Ebis,
        occurrence_count: 2,
    }
}

fn complete_slots() -> TriageSlots {
    let mut slots = TriageSlots::new();
    slots.apply(&SlotPatch {
        segment: Some(SopSegment::Ebis),
        environment: Some(Environment::Prod),
        symptom: Some("HTTPS Ebis error setelah update sertifikat".to_string()),
        component: Some("ohs".to_string()),
        has_log_paste: true,
    });
    slots
}

fn machine() -> StateMachine {
    StateMachine::new(StateMachineConfig::default()).expect("machine")
}

fn state_in(stage: TriageStage) -> TriageState {
    TriageState {
        stage,
        ..TriageState::default()
    }
}

fn assert_code(
    result: Result<triage_engine::state::machine::Transition, triage_engine::TriageError>,
    code: TriageErrorCode,
) {
    match result {
        Ok(transition) => panic!("expected {code}, got transition to {}", transition.to),
        Err(error) => assert_eq!(error.code, code, "{error}"),
    }
}

#[test]
fn stage_and_slot_names_round_trip() {
    for stage in [
        TriageStage::Interview,
        TriageStage::Analyze,
        TriageStage::Confirm,
        TriageStage::Verdict,
    ] {
        assert_eq!(TriageStage::parse(stage.as_str()), Some(stage));
        assert_eq!(format!("{stage}"), stage.as_str());
    }
    assert_eq!(TriageStage::parse("DONE"), None);
    assert_eq!(Environment::parse("production"), Some(Environment::Prod));
    assert_eq!(Environment::parse("conso"), Some(Environment::Cons));
    assert_eq!(Environment::parse("uat"), Some(Environment::Sit));
    assert_eq!(Environment::parse("unknown"), None);
    assert_eq!(VerdictKind::NoSopMatch.as_str(), "no_sop_match");
}

#[test]
fn state_machine_config_is_validated() {
    assert!(StateMachineConfig::default().validate().is_ok());
    let too_many_turns = StateMachineConfig {
        max_interview_turns: 0,
        ..StateMachineConfig::default()
    };
    assert_eq!(
        too_many_turns.validate().expect_err("zero turns").code,
        TriageErrorCode::ConfigInvalid
    );
    let too_many_hops = StateMachineConfig {
        max_stage_hops: 9,
        ..StateMachineConfig::default()
    };
    assert_eq!(
        too_many_hops.validate().expect_err("too many hops").code,
        TriageErrorCode::ConfigInvalid
    );
    assert!(StateMachine::new(too_many_hops).is_err());
}

#[test]
fn confirmed_analysis_requires_citations_or_a_recorded_gap() {
    assert_eq!(
        ConfirmedAnalysis::grounded(Vec::new(), 1)
            .expect_err("empty citations")
            .code,
        TriageErrorCode::SlotIncomplete
    );
    let grounded = ConfirmedAnalysis::grounded(vec![citation("ebis-doc")], 1).expect("grounded");
    assert_eq!(grounded.verdict_kind(), VerdictKind::Grounded);
    assert_eq!(grounded.citations().len(), 1);
    assert_eq!(grounded.gap_id(), None);
    assert_eq!(grounded.confirm_turn_index(), 1);

    let recorded = gap();
    let no_sop = ConfirmedAnalysis::no_sop_match(recorded.clone(), 4);
    assert_eq!(no_sop.verdict_kind(), VerdictKind::NoSopMatch);
    assert!(
        no_sop.citations().is_empty(),
        "no-SOP verdicts carry zero steps"
    );
    assert_eq!(no_sop.gap_id(), Some(recorded.gap_id));
    assert_eq!(no_sop.confirm_turn_index(), 4);
}

#[tokio::test]
async fn interview_asks_for_missing_slots_and_flags_the_limit() {
    let machine = machine();
    let mut state = TriageState::default();

    let transition = machine
        .apply(
            &mut state,
            StageSignal::SlotUpdate {
                slots: TriageSlots::new(),
            },
        )
        .expect("stay in interview");
    assert_eq!(transition.from, TriageStage::Interview);
    assert_eq!(transition.to, TriageStage::Interview);
    assert_eq!(transition.notice, Some(StageNotice::SlotChecklist));

    for _ in 0..3 {
        machine
            .apply(
                &mut state,
                StageSignal::SlotUpdate {
                    slots: TriageSlots::new(),
                },
            )
            .expect("stay");
    }
    let transition = machine
        .apply(
            &mut state,
            StageSignal::SlotUpdate {
                slots: TriageSlots::new(),
            },
        )
        .expect("limit reached");
    assert_eq!(transition.notice, Some(StageNotice::InterviewSlotLimit));
    assert_eq!(state.stage, TriageStage::Interview);
}

#[tokio::test]
async fn complete_slots_advance_to_analyze_and_mark_fast_path_on_first_turn() {
    let machine = machine();
    let mut state = TriageState::default();
    let transition = machine
        .apply(
            &mut state,
            StageSignal::SlotUpdate {
                slots: complete_slots(),
            },
        )
        .expect("advance");
    assert_eq!(transition.to, TriageStage::Analyze);
    assert_eq!(transition.notice, Some(StageNotice::FastPath));
    assert!(state.fast_path);

    let mut later = TriageState {
        turn_count: 2,
        ..TriageState::default()
    };
    let transition = machine
        .apply(
            &mut later,
            StageSignal::SlotUpdate {
                slots: complete_slots(),
            },
        )
        .expect("advance");
    assert_eq!(transition.to, TriageStage::Analyze);
    assert_eq!(transition.notice, None);
    assert!(!later.fast_path, "fast path only applies to the first turn");
}

#[tokio::test]
async fn retrieval_rules_and_retrieval_in_interview_is_rejected() {
    let machine = machine();
    let mut state = TriageState::default();
    assert_code(
        machine.apply(
            &mut state,
            StageSignal::RetrievalDone {
                matched: true,
                citations: vec![citation("ebis-doc")],
                gap: None,
            },
        ),
        TriageErrorCode::StageConflict,
    );

    let mut analyze = state_in(TriageStage::Analyze);
    assert_code(
        machine.apply(
            &mut analyze,
            StageSignal::RetrievalDone {
                matched: true,
                citations: Vec::new(),
                gap: None,
            },
        ),
        TriageErrorCode::SlotIncomplete,
    );

    let transition = machine
        .apply(
            &mut analyze,
            StageSignal::RetrievalDone {
                matched: true,
                citations: vec![citation("ebis-doc")],
                gap: None,
            },
        )
        .expect("matched retrieval");
    assert_eq!(transition.to, TriageStage::Confirm);
    assert_eq!(analyze.citations.len(), 1);

    let mut no_gap = state_in(TriageStage::Analyze);
    assert_code(
        machine.apply(
            &mut no_gap,
            StageSignal::RetrievalDone {
                matched: false,
                citations: Vec::new(),
                gap: None,
            },
        ),
        TriageErrorCode::Internal,
    );
}

#[tokio::test]
async fn analyze_confirmation_never_reaches_verdict() {
    let machine = machine();
    let mut state = state_in(TriageStage::Analyze);
    for decision in [Confirmation::Yes, Confirmation::No, Confirmation::Ambiguous] {
        let error = machine
            .apply(&mut state, StageSignal::Confirmation { decision })
            .expect_err("premature confirmation must be refused");
        assert_eq!(error.code, TriageErrorCode::StageConflict);
        assert_eq!(
            error.details.as_ref().map(|d| d["reason"].clone()),
            Some(json!("PREMATURE_VERDICT"))
        );
        assert_eq!(state.stage, TriageStage::Analyze, "stage must not move");
    }
}

#[tokio::test]
async fn confirm_requires_analysis_then_reaches_verdict() {
    let machine = machine();
    let mut state = state_in(TriageStage::Confirm);
    assert_code(
        machine.apply(
            &mut state,
            StageSignal::Confirmation {
                decision: Confirmation::Yes,
            },
        ),
        TriageErrorCode::SlotIncomplete,
    );

    machine
        .confirm_analysis(
            &mut state,
            ConfirmedAnalysis::grounded(vec![citation("ebis-doc")], 2).expect("analysis"),
        )
        .expect("confirm_analysis");
    let transition = machine
        .apply(
            &mut state,
            StageSignal::Confirmation {
                decision: Confirmation::Yes,
            },
        )
        .expect("verdict");
    assert_eq!(transition.to, TriageStage::Verdict);
    assert_eq!(state.verdict_kind, Some(VerdictKind::Grounded));
    assert_eq!(state.citations.len(), 1);
    assert_eq!(state.confirmed, None, "the proof is consumed exactly once");
}

#[tokio::test]
async fn confirm_analysis_outside_confirm_is_rejected() {
    let machine = machine();
    let mut analyze = state_in(TriageStage::Analyze);
    let analysis = ConfirmedAnalysis::grounded(vec![citation("ebis-doc")], 1).expect("analysis");
    let error = machine
        .confirm_analysis(&mut analyze, analysis)
        .expect_err("confirmation outside CONFIRM must be rejected");
    assert_eq!(error.code, TriageErrorCode::StageConflict);
}

#[tokio::test]
async fn no_sop_match_path_reaches_a_zero_step_verdict() {
    let machine = machine();
    let mut state = state_in(TriageStage::Analyze);
    machine
        .apply(
            &mut state,
            StageSignal::RetrievalDone {
                matched: false,
                citations: Vec::new(),
                gap: Some(gap()),
            },
        )
        .expect("no match");
    assert_eq!(state.stage, TriageStage::Confirm);
    assert!(state.pending_gap.is_some());

    let recorded = state.pending_gap.clone().expect("gap");
    machine
        .confirm_analysis(
            &mut state,
            ConfirmedAnalysis::no_sop_match(recorded.clone(), 3),
        )
        .expect("confirm");
    machine
        .apply(
            &mut state,
            StageSignal::Confirmation {
                decision: Confirmation::Yes,
            },
        )
        .expect("verdict");
    assert_eq!(state.stage, TriageStage::Verdict);
    assert_eq!(state.verdict_kind, Some(VerdictKind::NoSopMatch));
    assert!(
        state.citations.is_empty(),
        "no-SOP verdicts carry zero citations/steps"
    );
    assert_eq!(
        state.pending_gap.map(|gap| gap.gap_id),
        Some(recorded.gap_id)
    );
}

#[tokio::test]
async fn rejection_loops_back_until_the_hop_budget_is_exhausted() {
    let machine = StateMachine::new(StateMachineConfig {
        max_interview_turns: 4,
        max_stage_hops: 2,
    })
    .expect("machine");
    let mut state = state_in(TriageStage::Confirm);
    for hop in 1..=2 {
        let transition = machine
            .apply(
                &mut state,
                StageSignal::Confirmation {
                    decision: Confirmation::No,
                },
            )
            .expect("loop back");
        assert_eq!(transition.to, TriageStage::Interview);
        assert_eq!(transition.notice, Some(StageNotice::LoopBack));
        assert_eq!(state.hops, hop);
        state.stage = TriageStage::Confirm;
    }
    assert_code(
        machine.apply(
            &mut state,
            StageSignal::Confirmation {
                decision: Confirmation::No,
            },
        ),
        TriageErrorCode::StageStalled,
    );
}

#[tokio::test]
async fn ambiguous_confirmation_asks_twice_then_treats_it_as_no() {
    let machine = machine();
    let mut state = state_in(TriageStage::Confirm);
    for _ in 0..2 {
        let transition = machine
            .apply(
                &mut state,
                StageSignal::Confirmation {
                    decision: Confirmation::Ambiguous,
                },
            )
            .expect("ask again");
        assert_eq!(transition.to, TriageStage::Confirm);
        assert_eq!(transition.notice, Some(StageNotice::AmbiguousConfirmation));
    }
    let transition = machine
        .apply(
            &mut state,
            StageSignal::Confirmation {
                decision: Confirmation::Ambiguous,
            },
        )
        .expect("third ambiguity loops back");
    assert_eq!(transition.to, TriageStage::Interview);
    assert_eq!(state.hops, 1);
    assert_eq!(state.ambiguous_confirmations, 0);
}

#[tokio::test]
async fn refusals_never_change_the_stage() {
    let machine = machine();
    for stage in [
        TriageStage::Interview,
        TriageStage::Analyze,
        TriageStage::Confirm,
        TriageStage::Verdict,
    ] {
        for signal in [StageSignal::InjectionRefused, StageSignal::ZeroDbRefusal] {
            let mut state = state_in(stage);
            let transition = machine.apply(&mut state, signal).expect("refusal");
            assert_eq!(transition.from, stage);
            assert_eq!(transition.to, stage);
            assert!(matches!(
                transition.notice,
                Some(StageNotice::InjectionRefused) | Some(StageNotice::ZeroDbRefusal)
            ));
        }
    }
}

#[tokio::test]
async fn verdict_never_regresses_on_follow_ups() {
    let machine = machine();
    let mut state = state_in(TriageStage::Verdict);
    for signal in [
        StageSignal::FollowUp,
        StageSignal::SlotUpdate {
            slots: complete_slots(),
        },
        StageSignal::RetrievalDone {
            matched: true,
            citations: vec![citation("ebis-doc")],
            gap: None,
        },
        StageSignal::Confirmation {
            decision: Confirmation::Yes,
        },
    ] {
        let transition = machine
            .apply(&mut state, signal)
            .expect("verdict follow-up");
        assert_eq!(transition.to, TriageStage::Verdict);
    }
}

#[tokio::test]
async fn closed_sessions_refuse_every_turn() {
    let machine = machine();
    let mut state = TriageState::default();
    machine.close(&mut state);
    assert!(state.is_closed());
    let error = machine
        .apply(&mut state, StageSignal::FollowUp)
        .expect_err("closed session");
    assert_eq!(error.code, TriageErrorCode::StageConflict);
    assert_eq!(
        error.details.as_ref().map(|d| d["reason"].clone()),
        Some(json!("SESSION_CLOSED"))
    );
}

#[test]
fn state_helpers_expose_missing_slots() {
    let state = TriageState::default();
    assert_eq!(state.missing_slots().len(), 2);
    let ready = TriageState::new(complete_slots());
    assert!(ready.missing_slots().is_empty());
    assert!(!ready.is_closed());
    let _ = Utc::now();
}

#[test]
fn grounded_rejects_invalid_citations() {
    let mut bad_hash = citation("ebis-doc");
    bad_hash.content_sha256 = "not-hex".to_string();
    assert_eq!(
        ConfirmedAnalysis::grounded(vec![bad_hash], 1)
            .expect_err("bad hash")
            .code,
        TriageErrorCode::InvalidArgument
    );

    let mut empty_doc = citation("ebis-doc");
    empty_doc.doc_id = "  ".to_string();
    assert_eq!(
        ConfirmedAnalysis::grounded(vec![empty_doc], 1)
            .expect_err("empty doc id")
            .code,
        TriageErrorCode::InvalidArgument
    );
}

#[tokio::test]
async fn fast_path_requires_a_fresh_session() {
    let machine = machine();
    let mut used = TriageState {
        turn_count: 0,
        interview_turns: 2,
        ..TriageState::default()
    };
    let transition = machine
        .apply(
            &mut used,
            StageSignal::SlotUpdate {
                slots: complete_slots(),
            },
        )
        .expect("advance");
    assert_eq!(transition.to, TriageStage::Analyze);
    assert!(
        !used.fast_path,
        "a session that already interviewed is not a fast path"
    );
    assert_eq!(transition.notice, None);
}

#[tokio::test]
async fn retrieval_outcomes_are_centralised() {
    let machine = machine();
    let mut confirm = state_in(TriageStage::Confirm);
    confirm.citations = vec![citation("ebis-doc")];
    machine
        .apply(
            &mut confirm,
            StageSignal::RetrievalDone {
                matched: false,
                citations: vec![citation("stale-doc")],
                gap: Some(gap()),
            },
        )
        .expect("no match overwrites pending citations");
    assert!(
        confirm.citations.is_empty(),
        "a no-match must clear citations"
    );
    assert!(confirm.pending_gap.is_some());
    assert_eq!(confirm.confirmed, None);

    let mut verdict = state_in(TriageStage::Verdict);
    assert_code(
        machine.apply(
            &mut verdict,
            StageSignal::RetrievalDone {
                matched: true,
                citations: Vec::new(),
                gap: None,
            },
        ),
        TriageErrorCode::SlotIncomplete,
    );
}
