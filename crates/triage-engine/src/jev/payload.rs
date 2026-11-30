//! Redacted slot-state payload for Jev (CONSTRAINTS.md Exception E1).
//!
//! The type is deliberately narrow: enums, booleans and one synthetic question string.
//! There is no free-text field, so raw SOP text, server paths, credentials or production
//! addresses cannot be represented, let alone serialized. `validate` re-checks the
//! invariant before every outbound call.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use sop_core::SopSegment;

use crate::error::{TriageError, TriageErrorCode};
use crate::state::{TriageSlots, TriageStage};

pub const JEV_PAYLOAD_SCHEMA_VERSION: &str = "jev-slot-state-v1";
pub const MAX_SYNTHETIC_QUESTION_CHARS: usize = 280;
/// Every key the serialized payload is allowed to carry.
pub const JEV_REDACTED_FIELDS: [&str; 6] = [
    "stage",
    "slot_presence_flags",
    "question_type",
    "segment",
    "schema_version",
    "question",
];

/// Which slots are filled, never what they contain.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SlotPresenceFlags {
    pub segment: bool,
    pub environment: bool,
    pub symptom: bool,
    pub component: bool,
    pub has_log_paste: bool,
}

impl SlotPresenceFlags {
    pub fn from_slots(slots: &TriageSlots) -> Self {
        Self {
            segment: slots.segment.is_some(),
            environment: slots.environment.is_some(),
            symptom: slots.symptom.is_some(),
            component: slots.component.is_some(),
            has_log_paste: slots.has_log_paste,
        }
    }
}

/// The synthetic question family. Each variant maps to one fixed template, so the
/// payload cannot smuggle user text through the question either.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum QuestionType {
    SlotChecklist,
    Diagnose,
    Confirm,
    Summarize,
}

impl QuestionType {
    pub fn for_stage(stage: TriageStage) -> Self {
        match stage {
            TriageStage::Interview => QuestionType::SlotChecklist,
            TriageStage::Analyze => QuestionType::Diagnose,
            TriageStage::Confirm => QuestionType::Confirm,
            TriageStage::Verdict => QuestionType::Summarize,
        }
    }

    pub fn synthetic_question(self) -> &'static str {
        match self {
            QuestionType::SlotChecklist => {
                "Which required triage slots are still missing for this SOP segment?"
            }
            QuestionType::Diagnose => {
                "Which SOP section should be consulted for this symptom profile?"
            }
            QuestionType::Confirm => "Does the retrieved SOP match the described symptoms?",
            QuestionType::Summarize => {
                "Is the confirmed analysis grounded in at least one approved SOP citation?"
            }
        }
    }
}

/// The only body that may ever be sent to Jev.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct JevPayload {
    pub stage: TriageStage,
    pub slot_presence_flags: SlotPresenceFlags,
    pub question_type: QuestionType,
    pub segment: Option<SopSegment>,
    pub schema_version: String,
    pub question: String,
}

impl JevPayload {
    pub fn from_slots(stage: TriageStage, slots: &TriageSlots) -> Self {
        let question_type = QuestionType::for_stage(stage);
        Self {
            stage,
            slot_presence_flags: SlotPresenceFlags::from_slots(slots),
            question_type,
            segment: slots.segment,
            schema_version: JEV_PAYLOAD_SCHEMA_VERSION.to_string(),
            question: question_type.synthetic_question().to_string(),
        }
    }

    /// A payload that carries no session state at all; used as the provider-chain probe.
    pub fn probe(stage: TriageStage) -> Self {
        Self::from_slots(stage, &TriageSlots::default())
    }

    /// Rejects any payload that drifted from the whitelist (defence in depth before a call).
    pub fn validate(&self) -> Result<(), TriageError> {
        if self.schema_version != JEV_PAYLOAD_SCHEMA_VERSION {
            return Err(TriageError::new(
                TriageErrorCode::ConfigInvalid,
                "unsupported Jev payload schema_version",
            ));
        }
        if self.question != self.question_type.synthetic_question() {
            return Err(TriageError::new(
                TriageErrorCode::ConfigInvalid,
                "Jev payload question must be the fixed synthetic template",
            ));
        }
        if self.question.chars().count() > MAX_SYNTHETIC_QUESTION_CHARS {
            return Err(TriageError::new(
                TriageErrorCode::ConfigInvalid,
                "Jev payload question exceeds the synthetic length limit",
            ));
        }
        Ok(())
    }
}
