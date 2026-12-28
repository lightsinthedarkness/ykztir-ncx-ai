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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chunk_id: Option<String>,
    pub source_filename: String,
    pub segment: String,
    pub doc_version: u32,
    pub section_heading: String,
    pub content_sha256: String,
    pub asset_ids: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub visible_evidence_sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub truncated: Option<bool>,
}

/// Rollback projection matching the strict 7-field `e92a307` `CitationHit` schema (M2).
/// Used when rolling back to an `e92a307` binary or projecting v2 JSONB/SSE rows for legacy readers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LegacyCitationHit {
    pub doc_id: String,
    pub source_filename: String,
    pub segment: String,
    pub doc_version: u32,
    pub section_heading: String,
    pub content_sha256: String,
    pub asset_ids: Vec<String>,
}

impl CitationHit {
    /// Projects a Phase 2 `CitationHit` down to the strict 7-field `e92a307` schema
    /// (stripping `chunk_id`, `visible_evidence_sha256`, and `truncated`) for rollback safety.
    pub fn to_legacy_v1(&self) -> LegacyCitationHit {
        LegacyCitationHit {
            doc_id: self.doc_id.clone(),
            source_filename: sop_core::scrub_secrets(&self.source_filename),
            segment: self.segment.clone(),
            doc_version: self.doc_version,
            section_heading: sop_core::scrub_secrets(&self.section_heading),
            content_sha256: self.content_sha256.clone(),
            asset_ids: self.asset_ids.clone(),
        }
    }
}

/// Projects a slice of Phase 2 `CitationHit`s into the strict 7-field `e92a307` schema.
pub fn legacy_citations_projection(hits: &[CitationHit]) -> Vec<LegacyCitationHit> {
    hits.iter().map(CitationHit::to_legacy_v1).collect()
}

impl From<&Citation> for CitationHit {
    fn from(citation: &Citation) -> Self {
        Self {
            doc_id: citation.doc_id.clone(),
            chunk_id: citation.chunk_id.clone(),
            source_filename: sop_core::scrub_secrets(&citation.source_filename),
            segment: segment_label(citation.segment).to_string(),
            doc_version: citation.doc_version.get(),
            section_heading: sop_core::scrub_secrets(&citation.section_heading),
            content_sha256: citation.content_sha256.clone(),
            asset_ids: citation.asset_ids.clone(),
            visible_evidence_sha256: citation.visible_evidence_sha256.clone(),
            truncated: citation.truncated,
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
pub struct SuggestionsEvent {
    pub items: Vec<String>,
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

/// Server-owned final grounding status emitted in SSE `done` and persisted in
/// `triage_messages.citations.grounding_status` (SPEC-F7 D6 / C04).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum GroundingStatus {
    Verified,
    Unverified,
    NotEvaluated,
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grounding_status: Option<GroundingStatus>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ErrorEvent {
    pub code: TriageErrorCode,
    pub message: String,
    pub request_id: String,
}

/// Fixed progress phase of one grounded turn (`P2-13` / SPEC-F5 `D2`).
///
/// The variant set is closed: the SSE `status` event can only ever carry one of these
/// enum names plus its fixed label, never user, draft, or SOP text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TurnPhase {
    RetrievingSop,
    DraftingAnswer,
    VerifyingGrounding,
}

impl TurnPhase {
    /// Fixed portal label for the phase.
    pub fn label(self) -> &'static str {
        match self {
            TurnPhase::RetrievingSop => "Mencari SOP",
            TurnPhase::DraftingAnswer => "Menyusun jawaban",
            TurnPhase::VerifyingGrounding => "Memverifikasi terhadap SOP",
        }
    }

    /// Wire name of the phase (`retrieving_sop`, `drafting_answer`, `verifying_grounding`).
    pub fn as_str(self) -> &'static str {
        match self {
            TurnPhase::RetrievingSop => "retrieving_sop",
            TurnPhase::DraftingAnswer => "drafting_answer",
            TurnPhase::VerifyingGrounding => "verifying_grounding",
        }
    }
}

/// Ephemeral progress event (`event: status`) shown by the portal while a turn runs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StatusEvent {
    pub phase: TurnPhase,
    pub label: String,
    pub turn_index: u32,
}

impl StatusEvent {
    pub fn new(phase: TurnPhase, turn_index: u32) -> Self {
        Self {
            phase,
            label: phase.label().to_string(),
            turn_index,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum SseEvent {
    Stage(StageEvent),
    Status(StatusEvent),
    Token(TokenEvent),
    Slots(SlotsEvent),
    ToolCall(ToolCallEvent),
    ToolResult(ToolResultEvent),
    Citations(CitationsEvent),
    Suggestions(SuggestionsEvent),
    Notice(NoticeEvent),
    Done(DoneEvent),
    Error(ErrorEvent),
}

impl SseEvent {
    pub fn name(&self) -> &'static str {
        match self {
            SseEvent::Stage(_) => "stage",
            SseEvent::Status(_) => "status",
            SseEvent::Token(_) => "token",
            SseEvent::Slots(_) => "slots",
            SseEvent::ToolCall(_) => "tool_call",
            SseEvent::ToolResult(_) => "tool_result",
            SseEvent::Citations(_) => "citations",
            SseEvent::Suggestions(_) => "suggestions",
            SseEvent::Notice(_) => "notice",
            SseEvent::Done(_) => "done",
            SseEvent::Error(_) => "error",
        }
    }

    pub fn data(&self) -> Value {
        match self {
            SseEvent::Stage(data) => serde_json::to_value(data),
            SseEvent::Status(data) => serde_json::to_value(data),
            SseEvent::Token(data) => serde_json::to_value(data),
            SseEvent::Slots(data) => serde_json::to_value(data),
            SseEvent::ToolCall(data) => serde_json::to_value(data),
            SseEvent::ToolResult(data) => serde_json::to_value(data),
            SseEvent::Citations(data) => serde_json::to_value(data),
            SseEvent::Suggestions(data) => serde_json::to_value(data),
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
        done.grounding_status = None;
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
            grounding_status: None,
            ..done
        }),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::num::NonZeroU32;

    #[test]
    fn sse_event_variants_encode_names_data_and_terminal_helpers() {
        let citation = Citation {
            doc_id: "doc-1".to_string(),
            chunk_id: Some("doc-1:v2:0".to_string()),
            source_filename: "sop.docx".to_string(),
            segment: SopSegment::Wibs,
            doc_version: NonZeroU32::new(2).expect("nz"),
            section_heading: "BAB 2 password=SecretInHeading".to_string(),
            content_sha256: "a".repeat(64),
            asset_ids: vec!["asset-1".to_string()],
            visible_evidence_sha256: None,
            truncated: None,
        };
        let hit = CitationHit::from(&citation);
        assert_eq!(hit.chunk_id.as_deref(), Some("doc-1:v2:0"));
        assert_eq!(hit.segment, "WIBS");
        assert!(!hit.section_heading.contains("SecretInHeading"));
        assert_eq!(segment_label(SopSegment::Ebis), "EBIS");
        assert_eq!(segment_label(SopSegment::Retail), "RETAIL");
        assert_eq!(segment_label(SopSegment::General), "GENERAL");

        // Backward-compatibility: legacy 7-field JSON without chunk_id/visible_evidence_sha256/truncated.
        let legacy_json = serde_json::json!({
            "doc_id": "doc-legacy",
            "source_filename": "legacy.md",
            "segment": "EBIS",
            "doc_version": 1,
            "section_heading": "Sec 1",
            "content_sha256": "b".repeat(64),
            "asset_ids": []
        });
        let decoded: CitationHit =
            serde_json::from_value(legacy_json).expect("legacy 7-field CitationHit must decode");
        assert_eq!(decoded.chunk_id, None);
        assert_eq!(decoded.visible_evidence_sha256, None);
        assert_eq!(decoded.truncated, None);

        let done = DoneEvent {
            request_id: "req-1".to_string(),
            trace_id: Some("trace-1".to_string()),
            stage: TriageStage::Verdict,
            verdict_kind: Some("VERDICT".to_string()),
            audit_seq: Some(42),
            partial: false,
            grounding_status: Some(GroundingStatus::Verified),
        };
        let events = vec![
            SseEvent::Stage(StageEvent {
                stage: TriageStage::Analyze,
                previous_stage: TriageStage::Interview,
                fast_path: false,
                turn_index: 1,
            }),
            SseEvent::Token(TokenEvent {
                delta: "hello".to_string(),
            }),
            SseEvent::Slots(SlotsEvent {
                slots: serde_json::json!({"segment": "EBIS"}),
                missing: vec!["error_code".to_string()],
            }),
            SseEvent::ToolCall(ToolCallEvent {
                tool_name: "sop_search".to_string(),
                step: 1,
                args_sha256: "b".repeat(64),
                receipt_seq: 1,
            }),
            SseEvent::ToolResult(ToolResultEvent {
                tool_name: "sop_search".to_string(),
                is_error: false,
                duration_ms: 12,
                receipt_seq: 1,
                summary: "found 2 hits".to_string(),
            }),
            SseEvent::Citations(CitationsEvent {
                status: "grounded".to_string(),
                hits: vec![hit],
            }),
            SseEvent::Suggestions(SuggestionsEvent {
                items: vec!["Ya, analisis SOP ini sudah sesuai".to_string()],
            }),
            SseEvent::Notice(NoticeEvent {
                code: "ZERO_DB_REFUSAL".to_string(),
                message: "advisory only".to_string(),
            }),
            SseEvent::Error(ErrorEvent {
                code: TriageErrorCode::ModelUnavailable,
                message: "timeout".to_string(),
                request_id: "req-1".to_string(),
            }),
            SseEvent::Done(done.clone()),
        ];

        let encoded = encode_events(&events);
        for name in [
            "stage",
            "token",
            "slots",
            "tool_call",
            "tool_result",
            "citations",
            "suggestions",
            "notice",
            "error",
            "done",
        ] {
            assert!(encoded.contains(&format!("event: {name}\n")));
        }

        // terminal_events appends Done(partial=true) when missing, no-ops when already present
        let mut partial_list = vec![SseEvent::Token(TokenEvent {
            delta: "hi".to_string(),
        })];
        terminal_events(&mut partial_list, "req-2", done.clone());
        assert_eq!(partial_list.len(), 2);
        terminal_events(&mut partial_list, "req-2", done.clone());
        assert_eq!(partial_list.len(), 2);

        // error_and_done scrubs secrets and marks partial=true
        let err =
            crate::error::TriageError::new(TriageErrorCode::Internal, "failed password=topsecret");
        let pair = error_and_done("req-3", &err, done);
        assert_eq!(pair.len(), 2);
        assert!(!pair[0].encode().contains("topsecret"));
    }
}
