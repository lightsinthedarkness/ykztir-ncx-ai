//! Gate: bounded agent loop stop conditions and tool error-as-observation (spec §6.2).

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;

use serde_json::json;
use sop_core::sha256_bytes;
use tokio::sync::Mutex;
use triage_engine::agent::agent_loop::{AgentLoop, LoopClock, LoopToolExecutor};
use triage_engine::agent::parser::{ToolCall, ToolCallParser, ToolSpec};
use triage_engine::agent::provider::{CompletionRequest, CompletionResponse, TriageModelClient};
use triage_engine::{
    AgentLoopConfig, AuditEventKind, InMemoryAuditSink, MonotonicClock, TriageError,
    TriageErrorCode, TriageStage, TurnInput,
};

struct ScriptedModel {
    replies: Mutex<VecDeque<String>>,
    seen: Mutex<Vec<CompletionRequest>>,
    default_reply: String,
    tokens: u32,
    calls: AtomicUsize,
}

impl ScriptedModel {
    fn new(replies: Vec<String>, default_reply: impl Into<String>, tokens: u32) -> Self {
        Self {
            replies: Mutex::new(replies.into()),
            seen: Mutex::new(Vec::new()),
            default_reply: default_reply.into(),
            tokens,
            calls: AtomicUsize::new(0),
        }
    }
}

#[async_trait::async_trait]
impl TriageModelClient for ScriptedModel {
    fn provider_id(&self) -> &'static str {
        "scripted-model"
    }

    async fn complete(
        &self,
        request: CompletionRequest,
    ) -> Result<CompletionResponse, TriageError> {
        self.seen.lock().await.push(request);
        self.calls.fetch_add(1, Ordering::SeqCst);
        let reply = self
            .replies
            .lock()
            .await
            .pop_front()
            .unwrap_or_else(|| self.default_reply.clone());
        Ok(CompletionResponse {
            provider_id: self.provider_id().to_string(),
            content: reply,
            estimated_tokens: self.tokens,
            fallbacks: Vec::new(),
        })
    }

    async fn health(&self) -> Result<(), TriageError> {
        Ok(())
    }
}

struct FixedTool {
    result: Result<String, TriageError>,
    calls: Arc<AtomicUsize>,
}

#[async_trait::async_trait]
impl LoopToolExecutor for FixedTool {
    async fn execute(&self, _call: &ToolCall) -> Result<String, TriageError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        self.result.clone()
    }
}

struct SteppingClock {
    next: AtomicU64,
    step: u64,
}

impl LoopClock for SteppingClock {
    fn now_ms(&self) -> u64 {
        self.next.fetch_add(self.step, Ordering::SeqCst)
    }
}

fn tool_spec() -> ToolSpec {
    ToolSpec::new("sop_search", json!({ "type": "object" }))
}

fn tool_reply(query: &str) -> String {
    format!("<tool name=\"sop_search\">{{\"query\":\"{query}\"}}</tool>")
}

fn build_loop(
    config: AgentLoopConfig,
    model: Arc<dyn TriageModelClient>,
    tool: Arc<dyn LoopToolExecutor>,
    clock: Arc<dyn LoopClock>,
) -> AgentLoop {
    AgentLoop::new(
        config,
        model,
        tool,
        ToolCallParser::new(vec![tool_spec()]),
        Arc::new(InMemoryAuditSink::new()),
        clock,
    )
    .expect("agent loop")
}

#[tokio::test]
async fn max_steps_stop_condition_fires() {
    let model = Arc::new(ScriptedModel::new(Vec::new(), tool_reply("same"), 1));
    let tool = Arc::new(FixedTool {
        result: Ok("tool output".to_string()),
        calls: Arc::new(AtomicUsize::new(0)),
    });
    let config = AgentLoopConfig {
        max_steps_per_turn: 3,
        ..AgentLoopConfig::default()
    };
    let mut loop_engine = build_loop(config, model, tool, Arc::new(MonotonicClock::new()));
    let error = loop_engine
        .run_turn(&TurnInput::new("please investigate", TriageStage::Analyze))
        .await
        .expect_err("max steps");
    assert_eq!(error.code, TriageErrorCode::LoopBudgetExhausted);
}

#[tokio::test]
async fn no_progress_stops_on_the_third_identical_call() {
    let model = Arc::new(ScriptedModel::new(
        Vec::new(),
        "<tool name=\"sop_search\">{\"query\":\"same\"}</tool>",
        1,
    ));
    let tool_calls = Arc::new(AtomicUsize::new(0));
    let tool = Arc::new(FixedTool {
        result: Ok("unchanged".to_string()),
        calls: tool_calls.clone(),
    });
    let config = AgentLoopConfig {
        no_progress_repeat: 3,
        ..AgentLoopConfig::default()
    };
    let mut loop_engine = build_loop(config, model, tool, Arc::new(MonotonicClock::new()));
    let error = loop_engine
        .run_turn(&TurnInput::new("please investigate", TriageStage::Analyze))
        .await
        .expect_err("no progress");
    assert_eq!(error.code, TriageErrorCode::NoProgress);
    assert_eq!(tool_calls.load(Ordering::SeqCst), 2);
    assert_eq!(
        error
            .details
            .as_ref()
            .and_then(|details| details["repeat_count"].as_u64()),
        Some(3)
    );
}

#[tokio::test]
async fn session_token_budget_stop_condition_fires() {
    let model = Arc::new(ScriptedModel::new(
        vec!["final answer".to_string()],
        "final answer",
        2_048,
    ));
    let tool = Arc::new(FixedTool {
        result: Ok("unused".to_string()),
        calls: Arc::new(AtomicUsize::new(0)),
    });
    let config = AgentLoopConfig {
        max_session_tokens: 1_024,
        ..AgentLoopConfig::default()
    };
    let mut loop_engine = build_loop(config, model, tool, Arc::new(MonotonicClock::new()));
    let error = loop_engine
        .run_turn(&TurnInput::new("question", TriageStage::Interview))
        .await
        .expect_err("token budget");
    assert_eq!(error.code, TriageErrorCode::SessionTokenBudgetExhausted);
}

#[tokio::test]
async fn wall_clock_stop_condition_fires() {
    let model = Arc::new(ScriptedModel::new(
        vec!["final answer".to_string()],
        "final answer",
        1,
    ));
    let tool = Arc::new(FixedTool {
        result: Ok("unused".to_string()),
        calls: Arc::new(AtomicUsize::new(0)),
    });
    let config = AgentLoopConfig {
        wall_clock_ms: 60_000,
        ..AgentLoopConfig::default()
    };
    let clock = Arc::new(SteppingClock {
        next: AtomicU64::new(0),
        step: 40_000,
    });
    let mut loop_engine = build_loop(config, model, tool, clock);
    let error = loop_engine
        .run_turn(&TurnInput::new("question", TriageStage::Interview))
        .await
        .expect_err("wall clock");
    assert_eq!(error.code, TriageErrorCode::TurnTimeout);
}

#[tokio::test]
async fn tool_error_becomes_an_observation_and_the_turn_completes() {
    let model = Arc::new(ScriptedModel::new(
        vec![
            "<tool name=\"sop_search\">{\"query\":\"ORA-00942\"}</tool>".to_string(),
            "draft answer".to_string(),
        ],
        "done",
        1,
    ));
    let tool = Arc::new(FixedTool {
        result: Err(TriageError::new(
            TriageErrorCode::DependencyUnavailable,
            "search backend is down",
        )),
        calls: Arc::new(AtomicUsize::new(0)),
    });
    let mut loop_engine = build_loop(
        AgentLoopConfig::default(),
        model,
        tool,
        Arc::new(MonotonicClock::new()),
    );
    let outcome = loop_engine
        .run_turn(&TurnInput::new("please investigate", TriageStage::Analyze))
        .await
        .expect("turn completes");
    assert_eq!(outcome.reply, "draft answer");
    assert_eq!(outcome.observations.len(), 1);
    assert!(!outcome.observations[0].ok);
    assert_eq!(
        outcome.observations[0].error_code,
        Some(TriageErrorCode::DependencyUnavailable)
    );
    assert!(outcome.observations[0].retryable);
    assert!(outcome.observations[0].receipt_seq > 0);
}

#[tokio::test]
async fn full_tool_result_reaches_the_prompt_and_matches_the_receipt_hash() {
    let full_result = "x".repeat(4_096);
    let model = Arc::new(ScriptedModel::new(
        vec![
            "<tool name=\"sop_search\">{\"query\":\"ORA-00942\"}</tool>".to_string(),
            "done".to_string(),
        ],
        "done",
        1,
    ));
    let tool_calls = Arc::new(AtomicUsize::new(0));
    let tool = Arc::new(FixedTool {
        result: Ok(full_result.clone()),
        calls: tool_calls.clone(),
    });
    let audit = Arc::new(InMemoryAuditSink::new());
    let mut loop_engine = AgentLoop::new(
        AgentLoopConfig::default(),
        model.clone(),
        tool,
        ToolCallParser::new(vec![tool_spec()]),
        audit.clone(),
        Arc::new(MonotonicClock::new()),
    )
    .expect("agent loop");
    loop_engine
        .run_turn(&TurnInput::new("investigate", TriageStage::Analyze))
        .await
        .expect("turn");
    assert_eq!(tool_calls.load(Ordering::SeqCst), 1);

    let seen = model.seen.lock().await;
    assert_eq!(seen.len(), 2);
    let prompt = &seen[1]
        .messages
        .last()
        .expect("tool result message")
        .content;
    assert!(
        prompt.contains(&full_result),
        "the full 4 KiB tool result must reach the prompt, not a 500-char stub"
    );

    let events = audit.events().await;
    let receipt = events
        .iter()
        .find(|event| event.kind == AuditEventKind::ToolReceipt)
        .expect("receipt");
    assert_eq!(
        receipt.detail["result_sha256"],
        sha256_bytes(full_result.as_bytes()),
        "the prompt result and the receipt hash must describe the same bytes"
    );
    assert_eq!(receipt.detail["truncated"], false);
}
