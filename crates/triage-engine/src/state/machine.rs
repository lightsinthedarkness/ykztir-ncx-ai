//! The 4-stage triage state machine (spec §5.1–§5.3).
//!
//! Every `(TriageStage, StageSignal)` pair has an explicit arm: there is no wildcard that
//! could leak a transition, and `VERDICT` is only reachable from `CONFIRM` together with a
//! valid [`ConfirmedAnalysis`].

use std::num::NonZeroU32;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use sop_core::SopSegment;
use uuid::Uuid;

use crate::error::{TriageError, TriageErrorCode};
use crate::state::slots::{SlotName, TriageSlots};

pub const DEFAULT_MAX_INTERVIEW_TURNS: u8 = 4;
pub const DEFAULT_MAX_STAGE_HOPS: u8 = 3;
/// The third ambiguous confirmation is treated as "No" (deterministic tie-break).
pub const MAX_AMBIGUOUS_CONFIRMATIONS: u8 = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum TriageStage {
    Interview,
    Analyze,
    Confirm,
    Verdict,
}

impl TriageStage {
    pub fn as_str(self) -> &'static str {
        match self {
            TriageStage::Interview => "INTERVIEW",
            TriageStage::Analyze => "ANALYZE",
            TriageStage::Confirm => "CONFIRM",
            TriageStage::Verdict => "VERDICT",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "INTERVIEW" => Some(TriageStage::Interview),
            "ANALYZE" => Some(TriageStage::Analyze),
            "CONFIRM" => Some(TriageStage::Confirm),
            "VERDICT" => Some(TriageStage::Verdict),
            _ => None,
        }
    }
}

impl std::fmt::Display for TriageStage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Confirmation {
    Yes,
    No,
    Ambiguous,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum VerdictKind {
    Grounded,
    NoSopMatch,
}

impl VerdictKind {
    pub fn as_str(self) -> &'static str {
        match self {
            VerdictKind::Grounded => "grounded",
            VerdictKind::NoSopMatch => "no_sop_match",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StageNotice {
    FastPath,
    SlotChecklist,
    InterviewSlotLimit,
    AmbiguousConfirmation,
    LoopBack,
    InjectionRefused,
    ZeroDbRefusal,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Citation {
    pub doc_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chunk_id: Option<String>,
    pub source_filename: String,
    pub segment: SopSegment,
    pub doc_version: NonZeroU32,
    pub section_heading: String,
    pub content_sha256: String,
    pub asset_ids: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub visible_evidence_sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub truncated: Option<bool>,
}

/// Proof that a SOP gap row already exists; the only way to build
/// [`ConfirmedAnalysis::NoSopMatch`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RecordedGap {
    pub gap_id: Uuid,
    pub segment: SopSegment,
    pub occurrence_count: i32,
}

/// The single proof accepted for entering `VERDICT`.
///
/// The inner enum is private: constructing one is only possible through the validating
/// constructors, so a caller cannot fabricate a grounded verdict without citations.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfirmedAnalysis(ConfirmedAnalysisInner);

#[derive(Debug, Clone, PartialEq, Eq)]
enum ConfirmedAnalysisInner {
    Grounded {
        citations: Vec<Citation>,
        confirm_turn_index: u32,
    },
    NoSopMatch {
        gap_id: Uuid,
        confirm_turn_index: u32,
    },
}

impl Citation {
    /// Rejects citations that could not have come from a real retrieval hit.
    pub fn validate(&self) -> Result<(), TriageError> {
        if self.doc_id.trim().is_empty() || self.doc_id != self.doc_id.trim() {
            return Err(TriageError::new(
                TriageErrorCode::InvalidArgument,
                "citation doc_id must be non-empty and trimmed",
            ));
        }
        if self.source_filename.trim().is_empty()
            || self.source_filename != self.source_filename.trim()
        {
            return Err(TriageError::new(
                TriageErrorCode::InvalidArgument,
                "citation source_filename must be non-empty and trimmed",
            ));
        }
        if self.content_sha256.len() != 64
            || !self
                .content_sha256
                .chars()
                .all(|ch| ch.is_ascii_hexdigit() && !ch.is_ascii_uppercase())
        {
            return Err(TriageError::new(
                TriageErrorCode::InvalidArgument,
                "citation content_sha256 must be 64 lowercase hex characters",
            ));
        }
        Ok(())
    }
}

impl ConfirmedAnalysis {
    pub fn grounded(
        citations: Vec<Citation>,
        confirm_turn_index: u32,
    ) -> Result<Self, TriageError> {
        if citations.is_empty() {
            return Err(TriageError::new(
                TriageErrorCode::SlotIncomplete,
                "a grounded verdict requires at least one SOP citation",
            ));
        }
        for citation in &citations {
            citation.validate()?;
        }
        Ok(ConfirmedAnalysis(ConfirmedAnalysisInner::Grounded {
            citations,
            confirm_turn_index,
        }))
    }

    /// Only constructible from an already-persisted gap, so `gap_id` is always real.
    pub fn no_sop_match(gap: RecordedGap, confirm_turn_index: u32) -> Self {
        ConfirmedAnalysis(ConfirmedAnalysisInner::NoSopMatch {
            gap_id: gap.gap_id,
            confirm_turn_index,
        })
    }

    pub fn verdict_kind(&self) -> VerdictKind {
        match &self.0 {
            ConfirmedAnalysisInner::Grounded { .. } => VerdictKind::Grounded,
            ConfirmedAnalysisInner::NoSopMatch { .. } => VerdictKind::NoSopMatch,
        }
    }

    pub fn citations(&self) -> &[Citation] {
        match &self.0 {
            ConfirmedAnalysisInner::Grounded { citations, .. } => citations,
            ConfirmedAnalysisInner::NoSopMatch { .. } => &[],
        }
    }

    pub fn confirm_turn_index(&self) -> u32 {
        match &self.0 {
            ConfirmedAnalysisInner::Grounded {
                confirm_turn_index, ..
            }
            | ConfirmedAnalysisInner::NoSopMatch {
                confirm_turn_index, ..
            } => *confirm_turn_index,
        }
    }

    pub fn gap_id(&self) -> Option<Uuid> {
        match &self.0 {
            ConfirmedAnalysisInner::Grounded { .. } => None,
            ConfirmedAnalysisInner::NoSopMatch { gap_id, .. } => Some(*gap_id),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StageSignal {
    SlotUpdate {
        slots: TriageSlots,
    },
    RetrievalDone {
        matched: bool,
        citations: Vec<Citation>,
        gap: Option<RecordedGap>,
    },
    Confirmation {
        decision: Confirmation,
    },
    FollowUp,
    InjectionRefused,
    ZeroDbRefusal,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Transition {
    pub from: TriageStage,
    pub to: TriageStage,
    pub notice: Option<StageNotice>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StateMachineConfig {
    pub max_interview_turns: u8,
    pub max_stage_hops: u8,
}

impl Default for StateMachineConfig {
    fn default() -> Self {
        Self {
            max_interview_turns: DEFAULT_MAX_INTERVIEW_TURNS,
            max_stage_hops: DEFAULT_MAX_STAGE_HOPS,
        }
    }
}

impl StateMachineConfig {
    pub fn validate(&self) -> Result<(), TriageError> {
        if !(1..=8).contains(&self.max_interview_turns) {
            return Err(TriageError::new(
                TriageErrorCode::ConfigInvalid,
                "max_interview_turns must be within 1..=8",
            ));
        }
        if !(1..=6).contains(&self.max_stage_hops) {
            return Err(TriageError::new(
                TriageErrorCode::ConfigInvalid,
                "max_stage_hops must be within 1..=6",
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TriageState {
    pub stage: TriageStage,
    pub slots: TriageSlots,
    pub fast_path: bool,
    pub turn_count: u32,
    pub hops: u32,
    pub interview_turns: u32,
    pub ambiguous_confirmations: u8,
    pub citations: Vec<Citation>,
    pub pending_gap: Option<RecordedGap>,
    pub confirmed: Option<ConfirmedAnalysis>,
    pub verdict_kind: Option<VerdictKind>,
    pub closed: bool,
}

impl Default for TriageState {
    fn default() -> Self {
        Self {
            stage: TriageStage::Interview,
            slots: TriageSlots::new(),
            fast_path: false,
            turn_count: 0,
            hops: 0,
            interview_turns: 0,
            ambiguous_confirmations: 0,
            citations: Vec::new(),
            pending_gap: None,
            confirmed: None,
            verdict_kind: None,
            closed: false,
        }
    }
}

impl TriageState {
    pub fn new(slots: TriageSlots) -> Self {
        Self {
            slots,
            ..Self::default()
        }
    }

    pub fn is_closed(&self) -> bool {
        self.closed
    }

    pub fn missing_slots(&self) -> Vec<SlotName> {
        self.slots.missing()
    }
}

fn conflict(reason: &str, message: &str) -> TriageError {
    TriageError::new(TriageErrorCode::StageConflict, message)
        .with_details(serde_json::json!({ "reason": reason }))
}

fn internal(message: &str) -> TriageError {
    TriageError::new(TriageErrorCode::Internal, message)
}

fn stalled(hops: u32, max_hops: u8) -> TriageError {
    TriageError::new(
        TriageErrorCode::StageStalled,
        "the confirmation loop exceeded its hop budget",
    )
    .with_details(serde_json::json!({ "hops": hops, "max_stage_hops": max_hops }))
}

/// Single place that applies a retrieval outcome: a match must cite at least one valid chunk,
/// a miss must carry the recorded gap, and the two are mutually exclusive.
fn apply_retrieval(
    state: &mut TriageState,
    matched: bool,
    citations: Vec<Citation>,
    gap: Option<RecordedGap>,
) -> Result<(), TriageError> {
    if matched {
        if citations.is_empty() {
            return Err(TriageError::new(
                TriageErrorCode::SlotIncomplete,
                "a matched retrieval must cite at least one SOP chunk",
            ));
        }
        for citation in &citations {
            citation.validate()?;
        }
        state.citations = citations;
        state.pending_gap = None;
    } else {
        let Some(gap) = gap else {
            return Err(internal(
                "a no-SOP-match retrieval must carry the recorded gap",
            ));
        };
        state.citations.clear();
        state.pending_gap = Some(gap);
    }
    Ok(())
}

pub struct StateMachine {
    config: StateMachineConfig,
}

impl Default for StateMachine {
    fn default() -> Self {
        Self::new(StateMachineConfig::default()).unwrap_or_else(|_| Self {
            config: StateMachineConfig::default(),
        })
    }
}

impl StateMachine {
    pub fn new(config: StateMachineConfig) -> Result<Self, TriageError> {
        config.validate()?;
        Ok(Self { config })
    }

    pub fn config(&self) -> &StateMachineConfig {
        &self.config
    }

    /// Records the confirmed analysis while the session sits in `CONFIRM`.
    pub fn confirm_analysis(
        &self,
        state: &mut TriageState,
        analysis: ConfirmedAnalysis,
    ) -> Result<(), TriageError> {
        if state.is_closed() {
            return Err(conflict("SESSION_CLOSED", "the session is closed"));
        }
        if state.stage != TriageStage::Confirm {
            return Err(conflict(
                "CONFIRMATION_NOT_ALLOWED",
                "analysis can only be confirmed during the CONFIRM stage",
            ));
        }
        state.confirmed = Some(analysis);
        Ok(())
    }

    pub fn apply(
        &self,
        state: &mut TriageState,
        signal: StageSignal,
    ) -> Result<Transition, TriageError> {
        if state.is_closed() {
            return Err(conflict("SESSION_CLOSED", "the session is closed"));
        }
        let from = state.stage;
        let (to, notice) = match (state.stage, signal) {
            // ---------------------------------------------------------- INTERVIEW
            (TriageStage::Interview, StageSignal::SlotUpdate { slots }) => {
                state.slots = slots;
                if state.slots.is_complete() {
                    state.fast_path =
                        state.turn_count == 0 && state.interview_turns == 0 && state.hops == 0;
                    let notice = if state.fast_path {
                        Some(StageNotice::FastPath)
                    } else {
                        None
                    };
                    (TriageStage::Analyze, notice)
                } else {
                    state.interview_turns = state.interview_turns.saturating_add(1);
                    let notice =
                        if state.interview_turns >= u32::from(self.config.max_interview_turns) {
                            StageNotice::InterviewSlotLimit
                        } else {
                            StageNotice::SlotChecklist
                        };
                    (TriageStage::Interview, Some(notice))
                }
            }
            (TriageStage::Interview, StageSignal::RetrievalDone { .. }) => {
                return Err(conflict(
                    "RETRIEVAL_BEFORE_INTERVIEW_COMPLETE",
                    "retrieval runs only after the interview is complete",
                ));
            }
            (TriageStage::Interview, StageSignal::Confirmation { .. }) => {
                return Err(conflict(
                    "NO_PENDING_ANALYSIS",
                    "there is no analysis to confirm during the interview",
                ));
            }
            (TriageStage::Interview, StageSignal::FollowUp) => (TriageStage::Interview, None),
            (TriageStage::Interview, StageSignal::InjectionRefused) => {
                (TriageStage::Interview, Some(StageNotice::InjectionRefused))
            }
            (TriageStage::Interview, StageSignal::ZeroDbRefusal) => {
                (TriageStage::Interview, Some(StageNotice::ZeroDbRefusal))
            }
            // ---------------------------------------------------------- ANALYZE
            (
                TriageStage::Analyze,
                StageSignal::RetrievalDone {
                    matched,
                    citations,
                    gap,
                },
            ) => {
                apply_retrieval(state, matched, citations, gap)?;
                state.confirmed = None;
                (TriageStage::Confirm, None)
            }
            (TriageStage::Analyze, StageSignal::Confirmation { .. }) => {
                // ANALYZE must never jump to VERDICT, not even for a "yes".
                return Err(conflict(
                    "PREMATURE_VERDICT",
                    "confirmation is not possible before the CONFIRM stage",
                ));
            }
            (TriageStage::Analyze, StageSignal::SlotUpdate { slots }) => {
                state.slots = slots;
                (TriageStage::Analyze, None)
            }
            (TriageStage::Analyze, StageSignal::FollowUp) => (TriageStage::Analyze, None),
            (TriageStage::Analyze, StageSignal::InjectionRefused) => {
                (TriageStage::Analyze, Some(StageNotice::InjectionRefused))
            }
            (TriageStage::Analyze, StageSignal::ZeroDbRefusal) => {
                (TriageStage::Analyze, Some(StageNotice::ZeroDbRefusal))
            }
            // ---------------------------------------------------------- CONFIRM
            (TriageStage::Confirm, StageSignal::Confirmation { decision }) => match decision {
                Confirmation::Yes => match state.confirmed.take() {
                    Some(analysis) => {
                        state.verdict_kind = Some(analysis.verdict_kind());
                        state.citations = analysis.citations().to_vec();
                        (TriageStage::Verdict, None)
                    }
                    None => {
                        return Err(TriageError::new(
                            TriageErrorCode::SlotIncomplete,
                            "a confirmed verdict requires a ConfirmedAnalysis",
                        ));
                    }
                },
                Confirmation::No => {
                    state.confirmed = None;
                    state.ambiguous_confirmations = 0;
                    state.interview_turns = 0;
                    state.slots.symptom = None;
                    state.slots.component = None;
                    state.hops = state.hops.saturating_add(1);
                    if state.hops > u32::from(self.config.max_stage_hops) {
                        return Err(stalled(state.hops, self.config.max_stage_hops));
                    }
                    (TriageStage::Interview, Some(StageNotice::LoopBack))
                }
                Confirmation::Ambiguous => {
                    state.ambiguous_confirmations = state.ambiguous_confirmations.saturating_add(1);
                    if state.ambiguous_confirmations > MAX_AMBIGUOUS_CONFIRMATIONS {
                        state.confirmed = None;
                        state.ambiguous_confirmations = 0;
                        state.interview_turns = 0;
                        state.slots.symptom = None;
                        state.slots.component = None;
                        state.hops = state.hops.saturating_add(1);
                        if state.hops > u32::from(self.config.max_stage_hops) {
                            return Err(stalled(state.hops, self.config.max_stage_hops));
                        }
                        (TriageStage::Interview, Some(StageNotice::LoopBack))
                    } else {
                        (
                            TriageStage::Confirm,
                            Some(StageNotice::AmbiguousConfirmation),
                        )
                    }
                }
            },
            (
                TriageStage::Confirm,
                StageSignal::RetrievalDone {
                    matched,
                    citations,
                    gap,
                },
            ) => {
                apply_retrieval(state, matched, citations, gap)?;
                state.confirmed = None;
                (TriageStage::Confirm, None)
            }
            (TriageStage::Confirm, StageSignal::SlotUpdate { slots }) => {
                state.slots = slots;
                (TriageStage::Confirm, None)
            }
            (TriageStage::Confirm, StageSignal::FollowUp) => (TriageStage::Confirm, None),
            (TriageStage::Confirm, StageSignal::InjectionRefused) => {
                (TriageStage::Confirm, Some(StageNotice::InjectionRefused))
            }
            (TriageStage::Confirm, StageSignal::ZeroDbRefusal) => {
                (TriageStage::Confirm, Some(StageNotice::ZeroDbRefusal))
            }
            // ---------------------------------------------------------- VERDICT
            (TriageStage::Verdict, StageSignal::FollowUp) => (TriageStage::Verdict, None),
            (TriageStage::Verdict, StageSignal::SlotUpdate { slots }) => {
                state.slots = slots;
                (TriageStage::Verdict, None)
            }
            (
                TriageStage::Verdict,
                StageSignal::RetrievalDone {
                    matched,
                    citations,
                    gap,
                },
            ) => {
                apply_retrieval(state, matched, citations, gap)?;
                state.confirmed = None;
                (TriageStage::Verdict, None)
            }
            (TriageStage::Verdict, StageSignal::Confirmation { .. }) => {
                (TriageStage::Verdict, None)
            }
            (TriageStage::Verdict, StageSignal::InjectionRefused) => {
                (TriageStage::Verdict, Some(StageNotice::InjectionRefused))
            }
            (TriageStage::Verdict, StageSignal::ZeroDbRefusal) => {
                (TriageStage::Verdict, Some(StageNotice::ZeroDbRefusal))
            }
        };
        state.stage = to;
        Ok(Transition { from, to, notice })
    }

    /// Closes the session; any later turn is refused with `SESSION_CLOSED`.
    pub fn close(&self, state: &mut TriageState) {
        state.closed = true;
    }
}
