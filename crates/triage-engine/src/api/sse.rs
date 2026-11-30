//! Server-Sent Events encoder for one triage turn (spec §3.2).
//!
//! The encoder is pure: it takes the ordered events a turn produced and renders the wire
//! format. The handler guarantees that `done` is the last event exactly once, including
//! error and timeout paths.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use sop_core::SopSegment;

use crate::error::TriageErrorCode;
use crate::state::{Citation, TriageStage};

pub const SSE_CONTENT_TYPE: &str = "text/event-stream";
pub const SSE_KEEPALIVE_SECS: u64 = 15;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StageEvent {
    pub stage: TriageStage,
    pub previous_stage: TriageStage,
    pub fast_path: bool,
    pub turn_index: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TokenEvent {
    pub delta: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SlotsEvent {
    pub slots: Value,
    pub missing: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CitationHit {
    pub doc_id: String,
    pub source_filename: String,
    pub segment: String,
    pub doc_version: u32,
    pub section_heading: String,
    pub content_sha256: String,
    pub asset_ids: Vec<String>,
}

impl From<&Citation> for CitationHit {
    fn from(citation: &Citation) -> Self {
        Self {
            doc_id: citation.doc_id.clone(),
            source_filename: citation.source_filename.clone(),
            segment: segment_label(citation.segment).to_string(),
            doc_version: citation.doc_version.get(),
            section_heading: citation.section_heading.clone(),
            content_sha256: citation.content_sha256.clone(),
            asset_ids: citation.asset_ids.clone(),
        }
    }
}

fn segment_label(segment: SopSegment) -> &'static str {
    match segment {
        SopSegment::Ebis => "EBIS",
        SopSegment::Retail => "RETAIL",
        SopSegment::Wibs => "WIBS",
        SopSegment::General => "GENERAL",
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CitationsEvent {
    pub status: String,
    pub hits: Vec<CitationHit>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NoticeEvent {
    pub code: String,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ToolCallEvent {
    pub tool_name: String,
    pub step: u32,
    pub args_sha256: String,
    pub receipt_seq: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ToolResultEvent {
    pub tool_name: String,
    pub is_error: bool,
    pub duration_ms: u64,
    pub receipt_seq: i64,
    pub summary: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DoneEvent {
    pub request_id: String,
    pub trace_id: Option<String>,
    pub stage: TriageStage,
    pub verdict_kind: Option<String>,
    pub audit_seq: Option<i64>,
    pub partial: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ErrorEvent {
    pub code: TriageErrorCode,
    pub message: String,
    pub request_id: String,
}

#[derive(Debug, Clone, PartialEq)]
pub enum SseEvent {
    Stage(StageEvent),
    Token(TokenEvent),
    Slots(SlotsEvent),
    ToolCall(ToolCallEvent),
    ToolResult(ToolResultEvent),
    Citations(CitationsEvent),
    Notice(NoticeEvent),
    Done(DoneEvent),
    Error(ErrorEvent),
}

impl SseEvent {
    pub fn name(&self) -> &'static str {
        match self {
            SseEvent::Stage(_) => "stage",
            SseEvent::Token(_) => "token",
            SseEvent::Slots(_) => "slots",
            SseEvent::ToolCall(_) => "tool_call",
            SseEvent::ToolResult(_) => "tool_result",
            SseEvent::Citations(_) => "citations",
            SseEvent::Notice(_) => "notice",
            SseEvent::Done(_) => "done",
            SseEvent::Error(_) => "error",
        }
    }

    pub fn data(&self) -> Value {
        match self {
            SseEvent::Stage(data) => serde_json::to_value(data),
            SseEvent::Token(data) => serde_json::to_value(data),
            SseEvent::Slots(data) => serde_json::to_value(data),
            SseEvent::ToolCall(data) => serde_json::to_value(data),
            SseEvent::ToolResult(data) => serde_json::to_value(data),
            SseEvent::Citations(data) => serde_json::to_value(data),
            SseEvent::Notice(data) => serde_json::to_value(data),
            SseEvent::Done(data) => serde_json::to_value(data),
            SseEvent::Error(data) => serde_json::to_value(data),
        }
        .unwrap_or(Value::Null)
    }

    pub fn encode(&self) -> String {
        format!("event: {}\ndata: {}\n\n", self.name(), self.data())
    }
}

/// Renders a complete event list. The caller must already have placed done last.
pub fn encode_events(events: &[SseEvent]) -> String {
    let mut out = String::new();
    for event in events {
        out.push_str(&event.encode());
    }
    out
}

/// Every turn ends with exactly one done event, whatever happened.
pub fn terminal_events(events: &mut Vec<SseEvent>, request_id: &str, done: DoneEvent) {
    if !events
        .iter()
        .any(|event| matches!(event, SseEvent::Done(_)))
    {
        let mut done = done;
        done.request_id = request_id.to_string();
        done.partial = true;
        events.push(SseEvent::Done(done));
    }
}

pub fn error_and_done(
    request_id: &str,
    error: &crate::error::TriageError,
    done: DoneEvent,
) -> Vec<SseEvent> {
    vec![
        SseEvent::Error(ErrorEvent {
            code: error.code,
            message: sop_core::scrub_secrets(&error.message),
            request_id: request_id.to_string(),
        }),
        SseEvent::Done(DoneEvent {
            request_id: request_id.to_string(),
            partial: true,
            ..done
        }),
    ]
}
