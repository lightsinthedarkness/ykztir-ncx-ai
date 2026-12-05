//! 4-stage triage state machine, slots and deterministic routers (spec §5).

pub mod llm_router;
pub mod machine;
pub mod router;
pub mod slots;

pub use llm_router::{HybridStructuredRouter, MAX_ROUTER_INPUT_CHARS, ROUTER_MAX_TOKENS};
pub use machine::{
    Citation, Confirmation, ConfirmedAnalysis, RecordedGap, StageNotice, StageSignal, StateMachine,
    StateMachineConfig, Transition, TriageStage, TriageState, VerdictKind,
    DEFAULT_MAX_INTERVIEW_TURNS, DEFAULT_MAX_STAGE_HOPS, MAX_AMBIGUOUS_CONFIRMATIONS,
};
pub use router::{HeuristicRouter, RefusalKind, RouterDecision, RouterRequest, StructuredRouter};
pub use slots::{
    Environment, SlotName, SlotPatch, TriageSlots, MAX_COMPONENT_CHARS, MAX_SYMPTOM_CHARS,
    MIN_SYMPTOM_CHARS,
};
