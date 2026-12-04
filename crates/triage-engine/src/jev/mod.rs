//! Exception E1 boundary: optional Jev (`TypeSafe AI`) calls live only under this module
//! (CONSTRAINTS.md §4). `agent::provider::jev` is a thin re-export; no other module knows
//! the endpoint, the key or the request shape.

pub mod client;
pub mod payload;
pub mod score;

pub use client::{JevAnswer, JevClient, JevConfig, DEFAULT_JEV_MODEL, JEV_ENDPOINT_PATH};
pub use payload::{
    JevPayload, QuestionType, SlotPresenceFlags, JEV_PAYLOAD_SCHEMA_VERSION, JEV_REDACTED_FIELDS,
    MAX_SYNTHETIC_QUESTION_CHARS,
};
pub use score::{JevScoreVerdict, RedactedEvalSummary, MAX_JEV_SCORE_PAYLOAD_BYTES};
