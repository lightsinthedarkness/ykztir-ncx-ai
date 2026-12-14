//! Visual Workflow DAG schema, closed 10-node non-DB whitelist, Kahn topological
//! validation, safe condition evaluator, and exact-origin webhook allowlist (`F15`).
//!
//! Strictly zero dynamic code evaluation and zero direct DB / SSH node kinds (ADR-002).

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use reqwest::Url;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use sop_core::scrub_secrets;

use crate::automation::{DEFAULT_STALE_DAYS, MAX_STALE_DAYS, MIN_STALE_DAYS};
use crate::error::{TriageError, TriageErrorCode};
use crate::jobs::scrub_json_value;
use crate::kanban::{KanbanCardKind, KanbanColumn, KanbanPriority};

pub const MAX_WORKFLOW_NODES: usize = 50;
pub const MAX_WORKFLOW_EDGES: usize = 100;
pub const MAX_WORKFLOW_GRAPH_BYTES: usize = 131_072;
pub const MAX_NODE_OUTPUT_BYTES: usize = 32_768;
pub const MAX_APPROVAL_GATES_PER_WORKFLOW: usize = 5;
pub const MAX_WORKFLOW_NAME_CHARS: usize = 128;
pub const MAX_WORKFLOW_DESC_CHARS: usize = 1_000;
pub const MAX_NODE_ID_CHARS: usize = 64;
pub const MAX_NODE_LABEL_CHARS: usize = 128;
pub const MIN_SCHEDULE_INTERVAL_SECS: i32 = 300;
pub const MAX_SCHEDULE_INTERVAL_SECS: i32 = 604_800;
pub const DEFAULT_SCHEDULE_INTERVAL_SECS: i32 = 3_600;
pub const MIN_AI_MAX_TOKENS: u32 = 64;
pub const MAX_AI_MAX_TOKENS: u32 = 1_024;
pub const DEFAULT_AI_MAX_TOKENS: u32 = 512;
pub const MAX_FIELD_PATH_SEGMENTS: usize = 4;

/// Static closed whitelist of non-DB workflow node kinds (ADR-002).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum WorkflowNodeKind {
    ManualTrigger,
    ScheduleTrigger,
    SopFreshnessAudit,
    KnowledgeConsistencySync,
    PeriodicTriageReportDraft,
    ConditionBranch,
    LocalAiSummarize,
    RagSopInvestigate,
    HumanApprovalGate,
    CreateKanbanCard,
    InternalWebhook,
}

impl WorkflowNodeKind {
    pub fn as_str(self) -> &'static str {
        match self {
            WorkflowNodeKind::ManualTrigger => "manual_trigger",
            WorkflowNodeKind::ScheduleTrigger => "schedule_trigger",
            WorkflowNodeKind::SopFreshnessAudit => "sop_freshness_audit",
            WorkflowNodeKind::KnowledgeConsistencySync => "knowledge_consistency_sync",
            WorkflowNodeKind::PeriodicTriageReportDraft => "periodic_triage_report_draft",
            WorkflowNodeKind::ConditionBranch => "condition_branch",
            WorkflowNodeKind::LocalAiSummarize => "local_ai_summarize",
            WorkflowNodeKind::RagSopInvestigate => "rag_sop_investigate",
            WorkflowNodeKind::HumanApprovalGate => "human_approval_gate",
            WorkflowNodeKind::CreateKanbanCard => "create_kanban_card",
            WorkflowNodeKind::InternalWebhook => "internal_webhook",
        }
    }

    pub fn is_trigger(self) -> bool {
        matches!(
            self,
            WorkflowNodeKind::ManualTrigger | WorkflowNodeKind::ScheduleTrigger
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema, Default)]
#[serde(rename_all = "snake_case")]
pub enum EdgeBranch {
    #[default]
    Always,
    True,
    False,
    OnError,
}

impl EdgeBranch {
    pub fn as_str(self) -> &'static str {
        match self {
            EdgeBranch::Always => "always",
            EdgeBranch::True => "true",
            EdgeBranch::False => "false",
            EdgeBranch::OnError => "on_error",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ConditionOperator {
    Eq,
    Neq,
    Gt,
    Gte,
    Lt,
    Lte,
    Contains,
    NonEmpty,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct WorkflowNodePosition {
    pub x: f64,
    pub y: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct WorkflowNode {
    pub id: String,
    pub kind: WorkflowNodeKind,
    pub label: String,
    pub position: WorkflowNodePosition,
    #[serde(default = "default_empty_object")]
    pub config: serde_json::Value,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct WorkflowEdge {
    pub id: String,
    pub source: String,
    pub target: String,
    #[serde(default)]
    pub condition_branch: EdgeBranch,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct WorkflowGraph {
    pub nodes: Vec<WorkflowNode>,
    #[serde(default)]
    pub edges: Vec<WorkflowEdge>,
}

#[derive(Debug, Clone)]
pub struct ValidatedGraph {
    pub graph: WorkflowGraph,
    pub topo_order: Vec<String>,
    /// Level-by-level topological waves: nodes within the same wave share no direct or
    /// transitive edge and may be executed concurrently in a bounded wave.
    pub topo_waves: Vec<Vec<String>>,
    pub trigger_kind: WorkflowNodeKind,
    pub schedule_interval_secs: Option<i32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AllowedOrigin {
    pub scheme: String,
    pub host: String,
    pub port: u16,
}

fn default_empty_object() -> serde_json::Value {
    serde_json::json!({})
}

fn is_valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= MAX_NODE_ID_CHARS
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn is_valid_field_path(path: &str) -> bool {
    let parts: Vec<&str> = path.split('.').collect();
    !parts.is_empty()
        && parts.len() <= MAX_FIELD_PATH_SEGMENTS
        && parts.iter().all(|seg| {
            !seg.is_empty()
                && seg.len() <= 64
                && seg.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        })
}

fn invalid(msg: impl Into<String>) -> TriageError {
    TriageError::new(TriageErrorCode::InvalidArgument, msg)
}

/// Validates and scrubs a visual workflow graph, computing deterministic Kahn topological order.
pub fn validate_and_scrub_graph(raw: WorkflowGraph) -> Result<ValidatedGraph, TriageError> {
    let serialized =
        serde_json::to_vec(&raw).map_err(|_| invalid("invalid workflow graph JSON"))?;
    if serialized.len() > MAX_WORKFLOW_GRAPH_BYTES {
        return Err(TriageError::new(
            TriageErrorCode::PayloadTooLarge,
            format!("workflow graph exceeds {MAX_WORKFLOW_GRAPH_BYTES} bytes"),
        ));
    }
    if raw.nodes.is_empty() || raw.nodes.len() > MAX_WORKFLOW_NODES {
        return Err(invalid(format!(
            "workflow must contain between 1 and {MAX_WORKFLOW_NODES} nodes"
        )));
    }
    if raw.edges.len() > MAX_WORKFLOW_EDGES {
        return Err(invalid(format!(
            "workflow may contain at most {MAX_WORKFLOW_EDGES} edges"
        )));
    }

    let mut nodes: Vec<WorkflowNode> = Vec::with_capacity(raw.nodes.len());
    let mut node_index: HashMap<String, usize> = HashMap::with_capacity(raw.nodes.len());
    let mut approval_gates = 0usize;

    for mut node in raw.nodes {
        if !is_valid_id(&node.id) {
            return Err(invalid(format!(
                "invalid node id '{}': must be 1..=64 ASCII [a-zA-Z0-9_-]",
                node.id
            )));
        }
        if !node.position.x.is_finite() || !node.position.y.is_finite() {
            return Err(invalid(format!(
                "node '{}' position x/y must be finite numbers",
                node.id
            )));
        }
        if !node.config.is_object() {
            return Err(invalid(format!(
                "node '{}' config must be a JSON object",
                node.id
            )));
        }
        let cleaned_label: String = scrub_secrets(&node.label)
            .trim()
            .chars()
            .take(MAX_NODE_LABEL_CHARS)
            .collect();
        node.label = if cleaned_label.is_empty() {
            node.kind.as_str().to_string()
        } else {
            cleaned_label
        };
        node.config = scrub_json_value(&node.config);
        if node.kind == WorkflowNodeKind::HumanApprovalGate {
            approval_gates += 1;
        }
        if node_index.insert(node.id.clone(), nodes.len()).is_some() {
            return Err(invalid(format!("duplicate node id '{}'", node.id)));
        }
        nodes.push(node);
    }

    if approval_gates > MAX_APPROVAL_GATES_PER_WORKFLOW {
        return Err(invalid(format!(
            "workflow may contain at most {MAX_APPROVAL_GATES_PER_WORKFLOW} human_approval_gate nodes"
        )));
    }

    let mut edge_ids: HashSet<String> = HashSet::with_capacity(raw.edges.len());
    let mut edge_tuples: HashSet<(String, String, EdgeBranch)> =
        HashSet::with_capacity(raw.edges.len());
    let mut in_degree: HashMap<String, usize> = nodes.iter().map(|n| (n.id.clone(), 0)).collect();
    let mut outgoing: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut incoming: HashMap<String, Vec<String>> = HashMap::new();
    let mut edges: Vec<WorkflowEdge> = Vec::with_capacity(raw.edges.len());

    for edge in raw.edges {
        if !is_valid_id(&edge.id) {
            return Err(invalid(format!("invalid edge id '{}'", edge.id)));
        }
        if !edge_ids.insert(edge.id.clone()) {
            return Err(invalid(format!("duplicate edge id '{}'", edge.id)));
        }
        if edge.source == edge.target {
            return Err(invalid(format!("self-loop edge on node '{}'", edge.source)));
        }
        let Some(&src_idx) = node_index.get(&edge.source) else {
            return Err(invalid(format!(
                "edge source '{}' does not exist",
                edge.source
            )));
        };
        if !node_index.contains_key(&edge.target) {
            return Err(invalid(format!(
                "edge target '{}' does not exist",
                edge.target
            )));
        }
        match edge.condition_branch {
            EdgeBranch::Always => {}
            EdgeBranch::True | EdgeBranch::False => {
                if nodes[src_idx].kind != WorkflowNodeKind::ConditionBranch {
                    return Err(invalid(format!(
                        "edge '{}' uses conditional branch '{}' from non-condition node '{}'",
                        edge.id,
                        edge.condition_branch.as_str(),
                        edge.source
                    )));
                }
            }
            EdgeBranch::OnError => {
                if nodes[src_idx].kind.is_trigger() {
                    return Err(invalid(format!(
                        "edge '{}' uses 'on_error' branch from trigger node '{}'",
                        edge.id, edge.source
                    )));
                }
            }
        }
        if !edge_tuples.insert((
            edge.source.clone(),
            edge.target.clone(),
            edge.condition_branch,
        )) {
            return Err(invalid(format!(
                "duplicate edge between '{}' and '{}' for branch '{}'",
                edge.source,
                edge.target,
                edge.condition_branch.as_str()
            )));
        }
        if let Some(deg) = in_degree.get_mut(&edge.target) {
            *deg += 1;
        }
        outgoing
            .entry(edge.source.clone())
            .or_default()
            .push(edge.target.clone());
        incoming
            .entry(edge.target.clone())
            .or_default()
            .push(edge.source.clone());
        edges.push(edge);
    }

    // Enforce single trigger root with in-degree 0 and zero orphan non-trigger roots.
    let mut trigger_node: Option<&WorkflowNode> = None;
    for node in &nodes {
        let deg = in_degree.get(&node.id).copied().unwrap_or(0);
        if node.kind.is_trigger() {
            if deg != 0 {
                return Err(invalid(format!(
                    "trigger node '{}' must have no incoming edges",
                    node.id
                )));
            }
            if trigger_node.is_some() {
                return Err(invalid("workflow must contain exactly one trigger node"));
            }
            trigger_node = Some(node);
        } else if deg == 0 {
            return Err(invalid(format!(
                "non-trigger node '{}' must have at least one incoming edge",
                node.id
            )));
        }
    }
    let Some(root) = trigger_node else {
        return Err(invalid(
            "workflow must contain exactly one manual_trigger or schedule_trigger root node",
        ));
    };
    let trigger_kind = root.kind;

    // Deterministic level-by-level Kahn topological sort (BTreeSet breaks ties lexicographically
    // within each wave so parallel execution order & summaries remain deterministic).
    let mut ready: BTreeSet<String> = BTreeSet::new();
    ready.insert(root.id.clone());
    let mut remaining_in = in_degree;
    let mut topo_order: Vec<String> = Vec::with_capacity(nodes.len());
    let mut topo_waves: Vec<Vec<String>> = Vec::new();

    while !ready.is_empty() {
        let wave: Vec<String> = ready.into_iter().collect();
        let mut next_ready: BTreeSet<String> = BTreeSet::new();
        for curr in &wave {
            topo_order.push(curr.clone());
            if let Some(neighbors) = outgoing.get(curr) {
                for next in neighbors {
                    if let Some(deg) = remaining_in.get_mut(next) {
                        *deg = deg.saturating_sub(1);
                        if *deg == 0 {
                            next_ready.insert(next.clone());
                        }
                    }
                }
            }
        }
        topo_waves.push(wave);
        ready = next_ready;
    }

    if topo_order.len() != nodes.len() {
        return Err(invalid(
            "workflow graph contains a cycle or unreachable nodes",
        ));
    }

    // Compute exact strict upstream ancestor set for every node in topological order.
    let mut ancestors: HashMap<String, HashSet<String>> = HashMap::with_capacity(nodes.len());
    for id in &topo_order {
        let mut set: HashSet<String> = HashSet::new();
        if let Some(parents) = incoming.get(id) {
            for p in parents {
                set.insert(p.clone());
                if let Some(p_anc) = ancestors.get(p) {
                    set.extend(p_anc.iter().cloned());
                }
            }
        }
        ancestors.insert(id.clone(), set);
    }

    // Per-node config & strict upstream ancestor validation.
    let mut schedule_interval_secs: Option<i32> = None;
    for node in &nodes {
        let node_ancestors = ancestors.get(&node.id);
        validate_node_config(node, node_ancestors, &mut schedule_interval_secs)?;
    }

    Ok(ValidatedGraph {
        graph: WorkflowGraph { nodes, edges },
        topo_order,
        topo_waves,
        trigger_kind,
        schedule_interval_secs,
    })
}

fn require_ancestor(
    node: &WorkflowNode,
    ancestors: Option<&HashSet<String>>,
    required: bool,
) -> Result<(), TriageError> {
    let raw = node.config.get("source_node_id").and_then(|v| v.as_str());
    match raw.map(str::trim).filter(|s| !s.is_empty()) {
        Some(src_id) => {
            let is_anc = ancestors.is_some_and(|set| set.contains(src_id));
            if !is_anc {
                return Err(invalid(format!(
                    "node '{}' references source_node_id '{}' which is not a strict upstream ancestor",
                    node.id, src_id
                )));
            }
            Ok(())
        }
        None if required => Err(invalid(format!(
            "node '{}' requires a valid upstream source_node_id",
            node.id
        ))),
        None => Ok(()),
    }
}

fn validate_optional_description(node: &WorkflowNode) -> Result<(), TriageError> {
    if let Some(raw) = node.config.get("description") {
        let Some(desc) = raw.as_str() else {
            return Err(invalid(format!(
                "node '{}' description must be a string",
                node.id
            )));
        };
        if desc.chars().count() > 2_000 {
            return Err(invalid(format!(
                "node '{}' description must be at most 2000 chars",
                node.id
            )));
        }
    }
    Ok(())
}

fn validate_node_config(
    node: &WorkflowNode,
    ancestors: Option<&HashSet<String>>,
    schedule_interval_out: &mut Option<i32>,
) -> Result<(), TriageError> {
    match node.kind {
        WorkflowNodeKind::ManualTrigger
        | WorkflowNodeKind::KnowledgeConsistencySync
        | WorkflowNodeKind::PeriodicTriageReportDraft => Ok(()),
        WorkflowNodeKind::ScheduleTrigger => {
            let interval = match node.config.get("interval_secs") {
                None => DEFAULT_SCHEDULE_INTERVAL_SECS,
                Some(v) => v
                    .as_i64()
                    .and_then(|n| i32::try_from(n).ok())
                    .ok_or_else(|| invalid("schedule_trigger interval_secs must be an integer"))?,
            };
            if !(MIN_SCHEDULE_INTERVAL_SECS..=MAX_SCHEDULE_INTERVAL_SECS).contains(&interval) {
                return Err(invalid(format!(
                    "schedule_trigger interval_secs must be within {MIN_SCHEDULE_INTERVAL_SECS}..={MAX_SCHEDULE_INTERVAL_SECS}"
                )));
            }
            *schedule_interval_out = Some(interval);
            Ok(())
        }
        WorkflowNodeKind::SopFreshnessAudit => {
            let stale_days = match node.config.get("stale_days") {
                None => DEFAULT_STALE_DAYS,
                Some(v) => v
                    .as_u64()
                    .and_then(|n| u32::try_from(n).ok())
                    .ok_or_else(|| {
                        invalid("sop_freshness_audit stale_days must be a positive integer")
                    })?,
            };
            if !(MIN_STALE_DAYS..=MAX_STALE_DAYS).contains(&stale_days) {
                return Err(invalid(format!(
                    "sop_freshness_audit stale_days must be within {MIN_STALE_DAYS}..={MAX_STALE_DAYS}"
                )));
            }
            Ok(())
        }
        WorkflowNodeKind::ConditionBranch => {
            require_ancestor(node, ancestors, true)?;
            let field_path = node
                .config
                .get("field_path")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .unwrap_or("");
            if !is_valid_field_path(field_path) {
                return Err(invalid(format!(
                    "condition_branch '{}' field_path must be 1..={MAX_FIELD_PATH_SEGMENTS} dot-separated [a-zA-Z0-9_] segments",
                    node.id
                )));
            }
            let op_val = node.config.get("operator").cloned().ok_or_else(|| {
                invalid(format!("condition_branch '{}' requires operator", node.id))
            })?;
            let _: ConditionOperator = serde_json::from_value(op_val).map_err(|_| {
                invalid(format!(
                    "condition_branch '{}' has unsupported operator",
                    node.id
                ))
            })?;
            Ok(())
        }
        WorkflowNodeKind::LocalAiSummarize => {
            require_ancestor(node, ancestors, true)?;
            let instruction = node
                .config
                .get("instruction")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .unwrap_or("");
            if instruction.is_empty() || instruction.chars().count() > 1_000 {
                return Err(invalid(format!(
                    "local_ai_summarize '{}' instruction must be 1..=1000 chars",
                    node.id
                )));
            }
            let max_tokens = match node.config.get("max_tokens") {
                None => DEFAULT_AI_MAX_TOKENS,
                Some(v) => v
                    .as_u64()
                    .and_then(|n| u32::try_from(n).ok())
                    .ok_or_else(|| {
                        invalid(format!(
                            "local_ai_summarize '{}' max_tokens must be a positive integer",
                            node.id
                        ))
                    })?,
            };
            if !(MIN_AI_MAX_TOKENS..=MAX_AI_MAX_TOKENS).contains(&max_tokens) {
                return Err(invalid(format!(
                    "local_ai_summarize '{}' max_tokens must be within {MIN_AI_MAX_TOKENS}..={MAX_AI_MAX_TOKENS}",
                    node.id
                )));
            }
            Ok(())
        }
        WorkflowNodeKind::RagSopInvestigate => {
            require_ancestor(node, ancestors, false)?;
            let query = node
                .config
                .get("query")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .unwrap_or("");
            if query.is_empty() || query.chars().count() > 500 {
                return Err(invalid(format!(
                    "rag_sop_investigate '{}' query must be 1..=500 chars",
                    node.id
                )));
            }
            if let Some(top_k) = node.config.get("top_k") {
                let k = top_k.as_u64().ok_or_else(|| {
                    invalid(format!(
                        "rag_sop_investigate '{}' top_k must be an integer 1..=10",
                        node.id
                    ))
                })?;
                if !(1..=10).contains(&k) {
                    return Err(invalid(format!(
                        "rag_sop_investigate '{}' top_k must be within 1..=10",
                        node.id
                    )));
                }
            }
            Ok(())
        }
        WorkflowNodeKind::HumanApprovalGate => {
            require_ancestor(node, ancestors, false)?;
            let title = node
                .config
                .get("title")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .unwrap_or("");
            if title.is_empty() || title.chars().count() > 200 {
                return Err(invalid(format!(
                    "human_approval_gate '{}' title must be 1..=200 chars",
                    node.id
                )));
            }
            validate_optional_description(node)?;
            if let Some(p_val) = node.config.get("priority") {
                let p = p_val
                    .as_str()
                    .ok_or_else(|| invalid("human_approval_gate priority must be a string"))?;
                let _ = KanbanPriority::parse_str(p)?;
            }
            Ok(())
        }
        WorkflowNodeKind::CreateKanbanCard => {
            require_ancestor(node, ancestors, false)?;
            let title = node
                .config
                .get("title")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .unwrap_or("");
            if title.is_empty() || title.chars().count() > 200 {
                return Err(invalid(format!(
                    "create_kanban_card '{}' title must be 1..=200 chars",
                    node.id
                )));
            }
            validate_optional_description(node)?;
            if let Some(col_val) = node.config.get("column_status") {
                let col_raw = col_val
                    .as_str()
                    .ok_or_else(|| invalid("create_kanban_card column_status must be a string"))?;
                let col = KanbanColumn::parse_str(col_raw)?;
                if col == KanbanColumn::Done {
                    return Err(invalid(
                        "create_kanban_card initial column_status cannot be done",
                    ));
                }
            }
            if let Some(p_val) = node.config.get("priority") {
                let p = p_val
                    .as_str()
                    .ok_or_else(|| invalid("create_kanban_card priority must be a string"))?;
                let _ = KanbanPriority::parse_str(p)?;
            }
            if let Some(k_val) = node.config.get("card_kind") {
                let k = k_val
                    .as_str()
                    .ok_or_else(|| invalid("create_kanban_card card_kind must be a string"))?;
                let parsed = KanbanCardKind::parse_str(k)?;
                if matches!(
                    parsed,
                    KanbanCardKind::Approval | KanbanCardKind::DeadLetter
                ) {
                    return Err(invalid(
                        "create_kanban_card cannot create reserved approval or dead_letter cards",
                    ));
                }
            }
            Ok(())
        }
        WorkflowNodeKind::InternalWebhook => {
            require_ancestor(node, ancestors, false)?;
            let raw_url = node
                .config
                .get("url")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .unwrap_or("");
            let parsed = Url::parse(raw_url).map_err(|_| {
                invalid(format!(
                    "internal_webhook '{}' url must be a valid http/https URL",
                    node.id
                ))
            })?;
            if !matches!(parsed.scheme(), "http" | "https") {
                return Err(invalid(format!(
                    "internal_webhook '{}' url must use http or https",
                    node.id
                )));
            }
            if !parsed.username().is_empty() || parsed.password().is_some() {
                return Err(invalid(format!(
                    "internal_webhook '{}' url must not contain embedded credentials",
                    node.id
                )));
            }
            if parsed.host_str().is_none() || parsed.port_or_known_default().is_none() {
                return Err(invalid(format!(
                    "internal_webhook '{}' url must include a valid host and port",
                    node.id
                )));
            }
            Ok(())
        }
    }
}

/// Evaluates a declarative, zero-eval condition on an upstream node output JSON value.
pub fn evaluate_condition(
    source_output: &serde_json::Value,
    field_path: &str,
    operator: ConditionOperator,
    compare_value: Option<&serde_json::Value>,
) -> bool {
    let mut current = source_output;
    for seg in field_path.split('.') {
        match current.get(seg) {
            Some(next) => current = next,
            None => {
                return matches!(operator, ConditionOperator::Neq)
                    && compare_value.is_some_and(|v| !v.is_null());
            }
        }
    }

    match operator {
        ConditionOperator::NonEmpty => match current {
            serde_json::Value::Null => false,
            serde_json::Value::Bool(b) => *b,
            serde_json::Value::Number(n) => n.as_f64().is_some_and(|f| f != 0.0),
            serde_json::Value::String(s) => !s.trim().is_empty(),
            serde_json::Value::Array(a) => !a.is_empty(),
            serde_json::Value::Object(m) => !m.is_empty(),
        },
        ConditionOperator::Eq => compare_value.is_some_and(|target| values_equal(current, target)),
        ConditionOperator::Neq => {
            compare_value.is_some_and(|target| !values_equal(current, target))
        }
        ConditionOperator::Gt => compare_numbers(current, compare_value, |a, b| a > b),
        ConditionOperator::Gte => compare_numbers(current, compare_value, |a, b| a >= b),
        ConditionOperator::Lt => compare_numbers(current, compare_value, |a, b| a < b),
        ConditionOperator::Lte => compare_numbers(current, compare_value, |a, b| a <= b),
        ConditionOperator::Contains => {
            let Some(needle) = compare_value.and_then(|v| v.as_str()) else {
                return false;
            };
            match current {
                serde_json::Value::String(haystack) => {
                    haystack.to_lowercase().contains(&needle.to_lowercase())
                }
                serde_json::Value::Array(items) => items.iter().any(|item| {
                    item.as_str()
                        .is_some_and(|s| s.eq_ignore_ascii_case(needle))
                }),
                _ => false,
            }
        }
    }
}

fn values_equal(a: &serde_json::Value, b: &serde_json::Value) -> bool {
    if a == b {
        return true;
    }
    match (a.as_f64(), b.as_f64()) {
        (Some(x), Some(y)) => (x - y).abs() <= f64::EPSILON,
        _ => false,
    }
}

fn compare_numbers(
    actual: &serde_json::Value,
    target: Option<&serde_json::Value>,
    cmp: fn(f64, f64) -> bool,
) -> bool {
    let Some(lhs) = actual.as_f64() else {
        return false;
    };
    let Some(rhs) = target.and_then(|v| v.as_f64()) else {
        return false;
    };
    cmp(lhs, rhs)
}

/// Parses comma-separated `http(s)://host[:port]` entries into exact `(scheme, host, port)` origins.
pub fn parse_webhook_allowlist(raw: &str) -> Result<Vec<AllowedOrigin>, TriageError> {
    let mut origins = Vec::new();
    for entry in raw.split(',').map(str::trim).filter(|s| !s.is_empty()) {
        let url = Url::parse(entry).map_err(|_| {
            TriageError::new(
                TriageErrorCode::ConfigInvalid,
                format!("invalid TRIAGE_WORKFLOW_WEBHOOK_ALLOWLIST entry '{entry}'"),
            )
        })?;
        if !matches!(url.scheme(), "http" | "https") {
            return Err(TriageError::new(
                TriageErrorCode::ConfigInvalid,
                "webhook allowlist entry must use http or https",
            ));
        }
        if !url.username().is_empty() || url.password().is_some() {
            return Err(TriageError::new(
                TriageErrorCode::ConfigInvalid,
                "webhook allowlist entry must not contain credentials",
            ));
        }
        let host = url
            .host_str()
            .ok_or_else(|| {
                TriageError::new(
                    TriageErrorCode::ConfigInvalid,
                    "webhook allowlist entry must include a host",
                )
            })?
            .to_ascii_lowercase();
        let port = url.port_or_known_default().ok_or_else(|| {
            TriageError::new(
                TriageErrorCode::ConfigInvalid,
                "webhook allowlist entry must include a known port",
            )
        })?;
        origins.push(AllowedOrigin {
            scheme: url.scheme().to_string(),
            host,
            port,
        });
    }
    Ok(origins)
}

/// Exact-origin check (scheme + lowercased host + resolved port, zero userinfo).
pub fn is_url_origin_allowed(url: &Url, allowlist: &[AllowedOrigin]) -> bool {
    if !url.username().is_empty() || url.password().is_some() {
        return false;
    }
    let Some(host) = url.host_str().map(str::to_ascii_lowercase) else {
        return false;
    };
    let Some(port) = url.port_or_known_default() else {
        return false;
    };
    allowlist
        .iter()
        .any(|o| o.scheme == url.scheme() && o.host == host && o.port == port)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn node(id: &str, kind: WorkflowNodeKind, config: serde_json::Value) -> WorkflowNode {
        WorkflowNode {
            id: id.to_string(),
            kind,
            label: id.to_string(),
            position: WorkflowNodePosition { x: 0.0, y: 0.0 },
            config,
        }
    }

    fn edge(id: &str, source: &str, target: &str, branch: EdgeBranch) -> WorkflowEdge {
        WorkflowEdge {
            id: id.to_string(),
            source: source.to_string(),
            target: target.to_string(),
            condition_branch: branch,
        }
    }

    #[test]
    fn on_error_branch_serializes_validates_non_triggers_and_rejects_triggers() {
        assert_eq!(EdgeBranch::OnError.as_str(), "on_error");
        let parsed: EdgeBranch = serde_json::from_str("\"on_error\"").expect("parse on_error");
        assert_eq!(parsed, EdgeBranch::OnError);

        // Allowed from any non-trigger node (e.g. internal_webhook -> create_kanban_card)
        let ok_graph = WorkflowGraph {
            nodes: vec![
                node("t1", WorkflowNodeKind::ManualTrigger, json!({})),
                node(
                    "w1",
                    WorkflowNodeKind::InternalWebhook,
                    json!({ "url": "http://127.0.0.1:9000/hook" }),
                ),
                node(
                    "k1",
                    WorkflowNodeKind::CreateKanbanCard,
                    json!({ "title": "Webhook gagal", "description": "{{summary}}" }),
                ),
            ],
            edges: vec![
                edge("e1", "t1", "w1", EdgeBranch::Always),
                edge("e2", "w1", "k1", EdgeBranch::OnError),
            ],
        };
        let validated = validate_and_scrub_graph(ok_graph).expect("on_error valid");
        assert_eq!(
            validated.topo_waves,
            vec![vec!["t1"], vec!["w1"], vec!["k1"]]
        );

        // Disallowed from trigger node
        let bad_graph = WorkflowGraph {
            nodes: vec![
                node("t1", WorkflowNodeKind::ManualTrigger, json!({})),
                node("a1", WorkflowNodeKind::KnowledgeConsistencySync, json!({})),
            ],
            edges: vec![edge("e1", "t1", "a1", EdgeBranch::OnError)],
        };
        assert_eq!(
            validate_and_scrub_graph(bad_graph)
                .expect_err("trigger on_error rejected")
                .code,
            TriageErrorCode::InvalidArgument
        );
    }

    #[test]
    fn topo_waves_groups_independent_fanout_nodes_deterministically() {
        let graph = WorkflowGraph {
            nodes: vec![
                node("t1", WorkflowNodeKind::ManualTrigger, json!({})),
                node("b_node", WorkflowNodeKind::SopFreshnessAudit, json!({})),
                node(
                    "a_node",
                    WorkflowNodeKind::KnowledgeConsistencySync,
                    json!({}),
                ),
                node(
                    "c_node",
                    WorkflowNodeKind::PeriodicTriageReportDraft,
                    json!({}),
                ),
                node(
                    "join",
                    WorkflowNodeKind::CreateKanbanCard,
                    json!({ "title": "Gabungan", "source_node_id": "a_node" }),
                ),
            ],
            edges: vec![
                edge("e1", "t1", "b_node", EdgeBranch::Always),
                edge("e2", "t1", "a_node", EdgeBranch::Always),
                edge("e3", "t1", "c_node", EdgeBranch::Always),
                edge("e4", "a_node", "join", EdgeBranch::Always),
                edge("e5", "b_node", "join", EdgeBranch::Always),
                edge("e6", "c_node", "join", EdgeBranch::Always),
            ],
        };
        let validated = validate_and_scrub_graph(graph).expect("valid fanout");
        assert_eq!(
            validated.topo_waves,
            vec![vec!["t1"], vec!["a_node", "b_node", "c_node"], vec!["join"],]
        );
    }
}
