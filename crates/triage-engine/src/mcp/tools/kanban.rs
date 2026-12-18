//! Read-only non-DB MCP tool #7: `kanban_card_lookup` (Wave 4 / ADR-002).
//!
//! Strictly `admin_sop` gated, advisory-only, read-only inspection of active Operations
//! Kanban cards (`InMemoryKanbanRepository` / `SqlxKanbanRepository`). Never mutates cards,
//! spawns processes, or connects to Oracle/Siebel.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sop_core::scrub_secrets;
use uuid::Uuid;

use crate::error::{TriageError, TriageErrorCode};
use crate::kanban::{
    KanbanCardFilter, KanbanCardKind, KanbanCardRecord, KanbanColumn, KanbanPriority,
    MAX_KANBAN_LIMIT,
};
use crate::mcp::registry::ToolContext;

pub const DEFAULT_KANBAN_LOOKUP_LIMIT: u32 = 20;
pub const MAX_KANBAN_LOOKUP_LIMIT: u32 = 50;
pub const MAX_KANBAN_LOOKUP_QUERY_CHARS: usize = 200;
pub const MAX_KANBAN_DESCRIPTION_PREVIEW_CHARS: usize = 400;

#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct KanbanCardLookupArgs {
    /// Optional specific Kanban card UUID to inspect.
    #[serde(default)]
    pub card_id: Option<String>,
    /// Optional column filter (`backlog`, `in_progress`, `awaiting_approval`, `blocked_failed`, `done`).
    #[serde(default)]
    pub column_status: Option<String>,
    /// Optional card kind filter (`workflow_task`, `sop_gap`, `approval`, `dead_letter`, `manual`).
    #[serde(default)]
    pub card_kind: Option<String>,
    /// Optional priority filter (`low`, `medium`, `high`, `urgent`).
    #[serde(default)]
    pub priority: Option<String>,
    /// Optional case-insensitive keyword filter matching title or description (<= 200 chars).
    #[serde(default)]
    pub q: Option<String>,
    /// Whether to include archived cards (default false: active cards only).
    #[serde(default)]
    pub include_archived: Option<bool>,
    /// Maximum results to return (1..=50, default 20).
    #[serde(default)]
    pub limit: Option<u32>,
}

fn serialize_card(card: &KanbanCardRecord) -> Value {
    let scrubbed_title = scrub_secrets(&card.title);
    let scrubbed_desc = scrub_secrets(&card.description);
    let desc_preview: String = scrubbed_desc
        .chars()
        .take(MAX_KANBAN_DESCRIPTION_PREVIEW_CHARS)
        .collect();
    let review_note = card.review_note.as_deref().map(scrub_secrets);

    json!({
        "card_id": card.card_id,
        "title": scrubbed_title,
        "description_preview": desc_preview,
        "column_status": card.column_status.as_str(),
        "position": card.position,
        "priority": card.priority.as_str(),
        "card_kind": card.card_kind.as_str(),
        "workflow_id": card.workflow_id,
        "workflow_run_id": card.workflow_run_id,
        "workflow_node_id": card.workflow_node_id,
        "linked_gap_id": card.linked_gap_id,
        "linked_job_id": card.linked_job_id,
        "assignee_user_id": card.assignee_user_id,
        "review_note": review_note,
        "archived_at": card.archived_at.map(|dt| dt.to_rfc3339()),
        "created_at": card.created_at.to_rfc3339(),
        "updated_at": card.updated_at.to_rfc3339(),
    })
}

pub async fn kanban_card_lookup(
    ctx: &ToolContext<'_>,
    args: KanbanCardLookupArgs,
) -> Result<Value, TriageError> {
    if !ctx.principal.role.is_admin() {
        return Err(TriageError::new(
            TriageErrorCode::Forbidden,
            "kanban_card_lookup is reserved for admin_sop",
        ));
    }

    let limit = args.limit.unwrap_or(DEFAULT_KANBAN_LOOKUP_LIMIT);
    if !(1..=MAX_KANBAN_LOOKUP_LIMIT).contains(&limit) {
        return Err(TriageError::new(
            TriageErrorCode::InvalidArgument,
            format!("limit must be within 1..={MAX_KANBAN_LOOKUP_LIMIT}"),
        ));
    }

    let include_archived = args.include_archived.unwrap_or(false);

    let query = match args.q.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(raw) => {
            if raw.chars().count() > MAX_KANBAN_LOOKUP_QUERY_CHARS {
                return Err(TriageError::new(
                    TriageErrorCode::InvalidArgument,
                    format!("q must be at most {MAX_KANBAN_LOOKUP_QUERY_CHARS} characters"),
                ));
            }
            Some(raw.to_lowercase())
        }
        None => None,
    };

    if let Some(raw_id) = args
        .card_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let card_id = Uuid::parse_str(raw_id).map_err(|_| {
            TriageError::new(
                TriageErrorCode::InvalidArgument,
                "card_id must be a valid UUID",
            )
        })?;
        let Some(card) = ctx.kanban.find_by_id(card_id).await? else {
            return Err(TriageError::new(
                TriageErrorCode::KanbanCardNotFound,
                "kanban card not found",
            ));
        };
        if card.archived_at.is_some() && !include_archived {
            return Err(TriageError::new(
                TriageErrorCode::KanbanCardNotFound,
                "kanban card not found",
            ));
        }
        return Ok(json!({
            "advisory_only": true,
            "items": [serialize_card(&card)],
            "next_cursor": Value::Null,
        }));
    }

    let column_status = match args
        .column_status
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(raw) => Some(KanbanColumn::parse_str(raw)?),
        None => None,
    };
    let card_kind = match args
        .card_kind
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(raw) => Some(KanbanCardKind::parse_str(raw)?),
        None => None,
    };
    let priority = match args
        .priority
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(raw) => Some(KanbanPriority::parse_str(raw)?),
        None => None,
    };

    let fetch_limit = if query.is_some() {
        MAX_KANBAN_LIMIT
    } else {
        limit
    };
    let page = ctx
        .kanban
        .list(KanbanCardFilter {
            column_status,
            card_kind,
            priority,
            include_archived,
            limit: fetch_limit,
            cursor: None,
        })
        .await?;

    let (items, next_cursor) = if let Some(ref needle) = query {
        let filtered: Vec<Value> = page
            .items
            .iter()
            .filter(|card| {
                let title = scrub_secrets(&card.title).to_lowercase();
                let desc = scrub_secrets(&card.description).to_lowercase();
                title.contains(needle) || desc.contains(needle)
            })
            .take(limit as usize)
            .map(serialize_card)
            .collect();
        (filtered, None)
    } else {
        let mapped: Vec<Value> = page.items.iter().map(serialize_card).collect();
        (mapped, page.next_cursor)
    };

    Ok(json!({
        "advisory_only": true,
        "items": items,
        "next_cursor": next_cursor,
    }))
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use chrono::Utc;
    use serde_json::json;
    use uuid::Uuid;

    use crate::audit::InMemoryAuditSink;
    use crate::auth::rbac::Role;
    use crate::db::repositories::assets::InMemoryAssetRepository;
    use crate::db::repositories::documents::InMemoryDocumentRepository;
    use crate::db::repositories::gaps::InMemoryGapRepository;
    use crate::db::repositories::sessions::InMemorySessionRepository;
    use crate::error::TriageErrorCode;
    use crate::kanban::{
        InMemoryKanbanRepository, KanbanCardKind, KanbanColumn, KanbanPriority, KanbanRepository,
        NewKanbanCard,
    };
    use crate::mcp::registry::{ToolRegistry, TOOL_KANBAN_CARD_LOOKUP};
    use crate::mcp::McpPrincipal;
    use crate::retrieval::{RetrievalService, StaticRetriever};

    async fn seed_registry() -> (ToolRegistry, Uuid, Uuid) {
        let gaps = Arc::new(InMemoryGapRepository::new());
        let sessions = Arc::new(InMemorySessionRepository::new());
        let documents = Arc::new(InMemoryDocumentRepository::new());
        let assets = Arc::new(InMemoryAssetRepository::with_documents(documents.clone()));
        let audit = Arc::new(InMemoryAuditSink::new());
        let kanban = Arc::new(InMemoryKanbanRepository::new());
        let now = Utc::now();

        let active_id = Uuid::new_v4();
        let archived_id = Uuid::new_v4();
        let _ = kanban
            .create_or_get_idempotent(NewKanbanCard {
                card_id: active_id,
                title: "Investigasi SBL-EXL-00151 EBIS".to_string(),
                description: "Cek keystore -storepass VerySecret123 di SOP aktif".to_string(),
                column_status: KanbanColumn::InProgress,
                position: 0,
                priority: KanbanPriority::High,
                card_kind: KanbanCardKind::WorkflowTask,
                workflow_id: None,
                workflow_run_id: None,
                workflow_node_id: None,
                linked_gap_id: None,
                linked_job_id: None,
                assignee_user_id: None,
                created_by: None,
                now,
            })
            .await
            .expect("seed active");

        let _ = kanban
            .create_or_get_idempotent(NewKanbanCard {
                card_id: archived_id,
                title: "Kartu Lama Arsip".to_string(),
                description: "Sudah selesai dan diarsipkan".to_string(),
                column_status: KanbanColumn::Done,
                position: 1,
                priority: KanbanPriority::Low,
                card_kind: KanbanCardKind::Manual,
                workflow_id: None,
                workflow_run_id: None,
                workflow_node_id: None,
                linked_gap_id: None,
                linked_job_id: None,
                assignee_user_id: None,
                created_by: None,
                now,
            })
            .await
            .expect("seed archived");
        let _ = kanban.archive(archived_id, now).await.expect("archive");

        let retrieval = RetrievalService::new(
            Arc::new(StaticRetriever::default()),
            assets.clone(),
            gaps.clone(),
        );
        let registry =
            ToolRegistry::new(retrieval, gaps, sessions, documents, assets, audit, 8_192)
                .expect("registry")
                .with_kanban(kanban);
        (registry, active_id, archived_id)
    }

    #[tokio::test]
    async fn kanban_card_lookup_enforces_admin_rbac_filters_and_scrubs_secrets() {
        let (registry, active_id, archived_id) = seed_registry().await;
        let operator = McpPrincipal::new(Uuid::new_v4(), "op", Role::UserKantor);
        let admin = McpPrincipal::new(Uuid::new_v4(), "adm", Role::AdminSop);

        // 1. Non-admin is strictly rejected with Forbidden
        let denied = registry
            .call_now(TOOL_KANBAN_CARD_LOOKUP, &json!({}), &operator)
            .await;
        assert!(denied.observation.is_error());
        assert_eq!(
            denied.observation.error_code,
            Some(TriageErrorCode::Forbidden)
        );

        // 2. Admin lists active cards (archived excluded by default) and secrets are scrubbed
        let listed = registry
            .call_now(
                TOOL_KANBAN_CARD_LOOKUP,
                &json!({ "column_status": "in_progress", "priority": "high", "q": "SBL-EXL" }),
                &admin,
            )
            .await;
        assert!(!listed.observation.is_error());
        assert!(listed.text.contains("\"advisory_only\":true"));
        assert!(listed.text.contains(&active_id.to_string()));
        assert!(!listed.text.contains(&archived_id.to_string()));
        assert!(!listed.text.contains("VerySecret123"));

        // 3. Single card lookup respects include_archived flag
        let hidden_archived = registry
            .call_now(
                TOOL_KANBAN_CARD_LOOKUP,
                &json!({ "card_id": archived_id.to_string() }),
                &admin,
            )
            .await;
        assert!(hidden_archived.observation.is_error());
        assert_eq!(
            hidden_archived.observation.error_code,
            Some(TriageErrorCode::KanbanCardNotFound)
        );

        let shown_archived = registry
            .call_now(
                TOOL_KANBAN_CARD_LOOKUP,
                &json!({ "card_id": archived_id.to_string(), "include_archived": true }),
                &admin,
            )
            .await;
        assert!(!shown_archived.observation.is_error());
        assert!(shown_archived.text.contains("Kartu Lama Arsip"));

        // 4. Invalid arguments fail cleanly
        for bad_args in [
            json!({ "limit": 0 }),
            json!({ "limit": 51 }),
            json!({ "card_id": "not-a-uuid" }),
            json!({ "column_status": "invalid_col" }),
            json!({ "q": "x".repeat(201) }),
        ] {
            let res = registry
                .call_now(TOOL_KANBAN_CARD_LOOKUP, &bad_args, &admin)
                .await;
            assert!(res.observation.is_error());
            assert_eq!(
                res.observation.error_code,
                Some(TriageErrorCode::InvalidArgument)
            );
        }
    }
}
