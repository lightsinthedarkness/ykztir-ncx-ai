//! Static MCP tool whitelist, argument validation, receipts and truncation (spec §9).
//!
//! The same registry is used by the stdio server and, later, by the in-process agent loop.
//! Every invocation writes a TOOL_RECEIPT; unknown names and invalid arguments are returned
//! as tool observations, never as a protocol panic.

use std::sync::Arc;
use std::time::Instant;

use chrono::{DateTime, Utc};
use rmcp::model::{JsonObject, Tool};
use serde::de::DeserializeOwned;
use serde_json::Value;
use tokio::sync::Mutex;

use crate::agent::receipts::{ReceiptChain, ReceiptInput};
use crate::agent::ToolObservation;
use crate::audit::AuditSink;
use crate::db::repositories::assets::AssetRepository;
use crate::db::repositories::documents::DocumentRepository;
use crate::db::repositories::gaps::GapRepository;
use crate::db::repositories::sessions::SessionRepository;
use crate::error::{TriageError, TriageErrorCode};
use crate::kanban::{InMemoryKanbanRepository, KanbanRepository};
use crate::mcp::tools::{
    asset_metadata, document_list, handover_note_generate, kanban_card_lookup, sop_gap_record,
    sop_search, temporal_provenance_query, AssetMetadataArgs, DocumentListArgs, HandoverArgs,
    KanbanCardLookupArgs, SopGapArgs, SopSearchArgs, TemporalProvenanceArgs,
};
use crate::mcp::McpPrincipal;
use crate::memory::{InMemoryTemporalMemoryRepository, TemporalMemoryService};
use crate::retrieval::RetrievalService;

pub const TOOL_SOP_SEARCH: &str = "sop_search";
pub const TOOL_SOP_GAP_RECORD: &str = "sop_gap_record";
pub const TOOL_HANDOVER_NOTE_GENERATE: &str = "handover_note_generate";
pub const TOOL_DOCUMENT_LIST: &str = "document_list";
pub const TOOL_ASSET_METADATA: &str = "asset_metadata";
pub const TOOL_TEMPORAL_PROVENANCE: &str = "temporal_provenance_query";
pub const TOOL_KANBAN_CARD_LOOKUP: &str = "kanban_card_lookup";

/// Exactly seven non-DB tools; there is no shell, Oracle or SSH tool (ADR-002).
pub const TOOL_WHITELIST: [&str; 7] = [
    TOOL_SOP_SEARCH,
    TOOL_SOP_GAP_RECORD,
    TOOL_HANDOVER_NOTE_GENERATE,
    TOOL_DOCUMENT_LIST,
    TOOL_ASSET_METADATA,
    TOOL_TEMPORAL_PROVENANCE,
    TOOL_KANBAN_CARD_LOOKUP,
];

pub const MIN_RESULT_BYTES: usize = 1_024;
pub const MAX_RESULT_BYTES: usize = 65_536;

pub fn is_allowed_tool(name: &str) -> bool {
    TOOL_WHITELIST.contains(&name)
}

/// Dependencies one tool call may use. Free functions keep each tool file small and testable.
pub struct ToolContext<'a> {
    pub principal: &'a McpPrincipal,
    pub retrieval: &'a RetrievalService,
    pub gaps: &'a Arc<dyn GapRepository>,
    pub sessions: &'a Arc<dyn SessionRepository>,
    pub documents: &'a Arc<dyn DocumentRepository>,
    pub assets: &'a Arc<dyn AssetRepository>,
    pub temporal_memory: &'a Arc<TemporalMemoryService>,
    pub kanban: &'a Arc<dyn KanbanRepository>,
    pub now: DateTime<Utc>,
}

/// What the MCP layer receives for one invocation.
#[derive(Debug, Clone)]
pub struct ToolCallResult {
    pub observation: ToolObservation,
    pub text: String,
    pub structured: Option<Value>,
}

pub struct ToolRegistry {
    retrieval: RetrievalService,
    gaps: Arc<dyn GapRepository>,
    sessions: Arc<dyn SessionRepository>,
    documents: Arc<dyn DocumentRepository>,
    assets: Arc<dyn AssetRepository>,
    temporal_memory: Arc<TemporalMemoryService>,
    kanban: Arc<dyn KanbanRepository>,
    receipts: Mutex<ReceiptChain>,
    max_result_bytes: usize,
}

impl ToolRegistry {
    pub fn new(
        retrieval: RetrievalService,
        gaps: Arc<dyn GapRepository>,
        sessions: Arc<dyn SessionRepository>,
        documents: Arc<dyn DocumentRepository>,
        assets: Arc<dyn AssetRepository>,
        audit: Arc<dyn AuditSink>,
        max_result_bytes: usize,
    ) -> Result<Self, TriageError> {
        if !(MIN_RESULT_BYTES..=MAX_RESULT_BYTES).contains(&max_result_bytes) {
            return Err(TriageError::new(
                TriageErrorCode::ConfigInvalid,
                "max_tool_result_bytes is outside the supported range",
            ));
        }
        let temporal_memory = Arc::new(TemporalMemoryService::new(
            Arc::new(InMemoryTemporalMemoryRepository::new()),
            audit.clone(),
            None,
        ));
        let kanban: Arc<dyn KanbanRepository> = Arc::new(InMemoryKanbanRepository::new());
        Ok(Self {
            retrieval,
            gaps,
            sessions,
            documents,
            assets,
            temporal_memory,
            kanban,
            receipts: Mutex::new(ReceiptChain::new(audit)),
            max_result_bytes,
        })
    }

    pub fn with_temporal_memory(mut self, temporal_memory: Arc<TemporalMemoryService>) -> Self {
        self.temporal_memory = temporal_memory;
        self
    }

    pub fn with_kanban(mut self, kanban: Arc<dyn KanbanRepository>) -> Self {
        self.kanban = kanban;
        self
    }

    pub fn max_result_bytes(&self) -> usize {
        self.max_result_bytes
    }

    /// MCP-facing definitions, one per whitelisted tool.
    pub fn tool_definitions(&self) -> Vec<Tool> {
        vec![
            tool_definition(
                TOOL_SOP_SEARCH,
                "Search approved SOP chunks for the caller role; returns citations and records a gap on a miss.",
                schema_object(serde_json::to_value(schemars::schema_for!(SopSearchArgs)).unwrap_or(Value::Null)),
            ),
            tool_definition(
                TOOL_SOP_GAP_RECORD,
                "Record a scrubbed SOP gap for a segment, optionally linked to a session the caller owns.",
                schema_object(serde_json::to_value(schemars::schema_for!(SopGapArgs)).unwrap_or(Value::Null)),
            ),
            tool_definition(
                TOOL_HANDOVER_NOTE_GENERATE,
                "Generate and store the deterministic handover note for an owned VERDICT session.",
                schema_object(serde_json::to_value(schemars::schema_for!(HandoverArgs)).unwrap_or(Value::Null)),
            ),
            tool_definition(
                TOOL_DOCUMENT_LIST,
                "List the internal SOP document registry (admin_sop only).",
                schema_object(serde_json::to_value(schemars::schema_for!(DocumentListArgs)).unwrap_or(Value::Null)),
            ),
            tool_definition(
                TOOL_ASSET_METADATA,
                "Return caption, review status and content hash for one asset (never bytes or a storage URI).",
                schema_object(serde_json::to_value(schemars::schema_for!(AssetMetadataArgs)).unwrap_or(Value::Null)),
            ),
            tool_definition(
                TOOL_TEMPORAL_PROVENANCE,
                "Query bi-temporal SOP version history and provenance facts (RBAC-filtered, read-only, non-DB).",
                schema_object(serde_json::to_value(schemars::schema_for!(TemporalProvenanceArgs)).unwrap_or(Value::Null)),
            ),
            tool_definition(
                TOOL_KANBAN_CARD_LOOKUP,
                "Read-only lookup of active Operations Kanban cards (admin_sop only, advisory-only, non-DB).",
                schema_object(serde_json::to_value(schemars::schema_for!(KanbanCardLookupArgs)).unwrap_or(Value::Null)),
            ),
        ]
    }

    pub async fn call_now(
        &self,
        name: &str,
        arguments: &Value,
        principal: &McpPrincipal,
    ) -> ToolCallResult {
        self.call(name, arguments, principal, Utc::now()).await
    }

    /// One invocation: validate, dispatch, scrub, truncate, receipt. Always returns a result.
    pub async fn call(
        &self,
        name: &str,
        arguments: &Value,
        principal: &McpPrincipal,
        now: DateTime<Utc>,
    ) -> ToolCallResult {
        self.run(name, arguments, principal, now, true).await
    }

    /// One in-process invocation for the agent loop.
    ///
    /// The loop owns its own receipt chain and records the TOOL_RECEIPT itself (with the
    /// step number and the actor), so this path must not write a second receipt.
    pub async fn invoke(
        &self,
        name: &str,
        arguments: &Value,
        principal: &McpPrincipal,
        now: DateTime<Utc>,
    ) -> ToolCallResult {
        self.run(name, arguments, principal, now, false).await
    }

    async fn run(
        &self,
        name: &str,
        arguments: &Value,
        principal: &McpPrincipal,
        now: DateTime<Utc>,
        with_receipt: bool,
    ) -> ToolCallResult {
        let started = Instant::now();
        let outcome = self.dispatch(name, arguments, principal, now).await;
        let duration_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
        let (payload, failure) = match outcome {
            Ok(value) => (value, None),
            Err(error) => (
                serde_json::json!({
                    "error": {
                        "code": error.code.as_str(),
                        "message": crate::agent::sanitized_message(&error.message),
                    }
                }),
                Some(error),
            ),
        };
        // Scrub once, at the boundary: text, structured_content and the receipt hashes must
        // all describe the same redacted value.
        let payload = crate::agent::receipts::scrub_json(&payload);
        let full_text = sop_core::scrub_secrets(&payload.to_string());
        let (text, truncated) = crate::agent::truncate_utf8(&full_text, self.max_result_bytes);
        if !with_receipt {
            let full_result_sha256 = sop_core::sha256_bytes(full_text.as_bytes());
            let observation = match failure {
                Some(error) => ToolObservation::failure(
                    name,
                    error.code,
                    &error.message,
                    retryable(error.code),
                ),
                None => ToolObservation::success(name, &text, full_result_sha256, 0, truncated),
            };
            let structured = if truncated || observation.is_error() {
                None
            } else {
                Some(payload)
            };
            return ToolCallResult {
                observation,
                text,
                structured,
            };
        }
        let receipt = {
            let mut chain = self.receipts.lock().await;
            chain
                .record(ReceiptInput {
                    tool_name: name,
                    step: 1,
                    actor_user_id: (!principal.user_id.is_nil()).then_some(principal.user_id),
                    arguments,
                    observed_result: &text,
                    full_result: &full_text,
                    full_result_sha256: None,
                    duration_ms,
                    is_error: failure.is_some(),
                    truncated,
                })
                .await
        };
        match receipt {
            Ok(receipt) => {
                let observation = match failure {
                    Some(error) => {
                        let mut observation = ToolObservation::failure(
                            name,
                            error.code,
                            &error.message,
                            retryable(error.code),
                        );
                        observation.receipt_seq = receipt.receipt_seq;
                        observation.full_result_sha256 = receipt.full_result_sha256;
                        observation
                    }
                    None => ToolObservation::success(
                        name,
                        &text,
                        receipt.full_result_sha256,
                        receipt.receipt_seq,
                        truncated,
                    ),
                };
                let structured = if truncated || observation.is_error() {
                    None
                } else {
                    Some(payload)
                };
                ToolCallResult {
                    observation,
                    text,
                    structured,
                }
            }
            Err(error) => {
                let message = format!(
                    "tool receipt could not be written: {}",
                    crate::agent::sanitized_message(&error.message)
                );
                let text = serde_json::json!({
                    "error": { "code": "INTERNAL", "message": message }
                })
                .to_string();
                ToolCallResult {
                    observation: ToolObservation::failure(
                        name,
                        TriageErrorCode::Internal,
                        &message,
                        false,
                    ),
                    text,
                    structured: None,
                }
            }
        }
    }

    async fn dispatch(
        &self,
        name: &str,
        arguments: &Value,
        principal: &McpPrincipal,
        now: DateTime<Utc>,
    ) -> Result<Value, TriageError> {
        let context = ToolContext {
            principal,
            retrieval: &self.retrieval,
            gaps: &self.gaps,
            sessions: &self.sessions,
            documents: &self.documents,
            assets: &self.assets,
            temporal_memory: &self.temporal_memory,
            kanban: &self.kanban,
            now,
        };
        match name {
            TOOL_SOP_SEARCH => sop_search(&context, parse_arguments(arguments)?).await,
            TOOL_SOP_GAP_RECORD => sop_gap_record(&context, parse_arguments(arguments)?).await,
            TOOL_HANDOVER_NOTE_GENERATE => {
                handover_note_generate(&context, parse_arguments(arguments)?).await
            }
            TOOL_DOCUMENT_LIST => document_list(&context, parse_arguments(arguments)?).await,
            TOOL_ASSET_METADATA => asset_metadata(&context, parse_arguments(arguments)?).await,
            TOOL_TEMPORAL_PROVENANCE => {
                temporal_provenance_query(&context, parse_arguments(arguments)?).await
            }
            TOOL_KANBAN_CARD_LOOKUP => {
                kanban_card_lookup(&context, parse_arguments(arguments)?).await
            }
            _ => Err(TriageError::new(
                TriageErrorCode::ToolNotAllowed,
                format!("tool {name} is not in the allow-list"),
            )),
        }
    }
}

fn parse_arguments<T: DeserializeOwned>(arguments: &Value) -> Result<T, TriageError> {
    crate::agent::parser::validate_argument_limits(arguments)
        .map_err(|error| TriageError::new(TriageErrorCode::ToolValidationFailed, error.message))?;
    serde_json::from_value(arguments.clone()).map_err(|_| {
        TriageError::new(
            TriageErrorCode::ToolValidationFailed,
            "tool arguments do not match the declared schema",
        )
    })
}

fn tool_definition(name: &'static str, description: &'static str, schema: Arc<JsonObject>) -> Tool {
    let mut tool = Tool::default();
    tool.name = std::borrow::Cow::Borrowed(name);
    tool.description = Some(std::borrow::Cow::Borrowed(description));
    tool.input_schema = schema;
    tool
}

fn schema_object(value: Value) -> Arc<JsonObject> {
    match value {
        Value::Object(map) => Arc::new(map),
        _ => Arc::new(JsonObject::new()),
    }
}

fn retryable(code: TriageErrorCode) -> bool {
    matches!(
        code,
        TriageErrorCode::DependencyUnavailable
            | TriageErrorCode::ModelUnavailable
            | TriageErrorCode::TurnTimeout
    )
}
