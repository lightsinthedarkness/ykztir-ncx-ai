//! In-process adapter from the bounded agent loop to the five-tool MCP registry.
//!
//! The registry owns argument validation, output scrubbing and the 8 KiB truncation; the
//! agent loop owns the TOOL_RECEIPT chain (step number, actor and arguments hash), so a tool
//! call is recorded exactly once.

use std::sync::Arc;

use serde_json::Value;

use crate::agent::agent_loop::{LoopToolExecutor, LoopToolResult};
use crate::agent::parser::{ToolCall, ToolSpec};
use crate::error::{TriageError, TriageErrorCode};
use crate::mcp::registry::{is_allowed_tool, ToolRegistry};
use crate::mcp::McpPrincipal;

/// Executes one model tool call against the static five-tool whitelist.
pub struct RegistryToolExecutor {
    registry: Arc<ToolRegistry>,
    principal: McpPrincipal,
}

impl RegistryToolExecutor {
    pub fn new(registry: Arc<ToolRegistry>, principal: McpPrincipal) -> Self {
        Self {
            registry,
            principal,
        }
    }

    pub fn principal(&self) -> &McpPrincipal {
        &self.principal
    }
}

#[async_trait::async_trait]
impl LoopToolExecutor for RegistryToolExecutor {
    async fn execute(&self, call: &ToolCall) -> Result<LoopToolResult, TriageError> {
        // Defense in depth: the parser already rejects anything outside the allow-list.
        if !is_allowed_tool(&call.name) {
            return Err(TriageError::new(
                TriageErrorCode::ToolNotAllowed,
                format!("tool {} is not in the allow-list", call.name),
            ));
        }
        let result = self
            .registry
            .invoke(
                &call.name,
                &call.arguments,
                &self.principal,
                chrono::Utc::now(),
            )
            .await;
        match result.observation.error_code {
            Some(code) => Err(TriageError::new(code, result.observation.message)),
            None => Ok(LoopToolResult {
                text: result.text,
                full_result_sha256: result.observation.full_result_sha256,
                truncated: result.observation.truncated,
            }),
        }
    }
}

/// Parser specs derived from the registry's whitelisted tool definitions.
pub fn tool_specs(registry: &ToolRegistry) -> Vec<ToolSpec> {
    registry
        .tool_definitions()
        .into_iter()
        .map(|tool| {
            ToolSpec::new(
                tool.name.to_string(),
                Value::Object((*tool.input_schema).clone()),
            )
            .with_description(tool.description.as_deref().unwrap_or(""))
        })
        .collect()
}
