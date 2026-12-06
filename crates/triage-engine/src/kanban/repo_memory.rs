//! In-memory Kanban repository for offline unit & API tests (`F15`).

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use tokio::sync::Mutex;
use uuid::Uuid;

use crate::db::PageCursor;
use crate::error::TriageError;
use crate::kanban::{
    clamp_limit, KanbanCardFilter, KanbanCardKind, KanbanCardPage, KanbanCardPatch,
    KanbanCardRecord, KanbanColumn, KanbanRepository, NewKanbanCard,
};

#[derive(Debug, Default)]
pub struct InMemoryKanbanRepository {
    cards: Mutex<Vec<KanbanCardRecord>>,
}

impl InMemoryKanbanRepository {
    pub fn new() -> Self {
        Self::default()
    }
}

#[async_trait]
impl KanbanRepository for InMemoryKanbanRepository {
    async fn create_or_get_idempotent(
        &self,
        input: NewKanbanCard,
    ) -> Result<(KanbanCardRecord, bool), TriageError> {
        let mut guard = self.cards.lock().await;
        if let (Some(run_id), Some(node_id)) =
            (input.workflow_run_id, input.workflow_node_id.as_deref())
        {
            if let Some(existing) = guard.iter().find(|c| {
                c.workflow_run_id == Some(run_id) && c.workflow_node_id.as_deref() == Some(node_id)
            }) {
                return Ok((existing.clone(), false));
            }
        }
        if input.card_kind == KanbanCardKind::DeadLetter {
            if let Some(job_id) = input.linked_job_id {
                if let Some(existing) = guard.iter().find(|c| {
                    c.card_kind == KanbanCardKind::DeadLetter && c.linked_job_id == Some(job_id)
                }) {
                    return Ok((existing.clone(), false));
                }
            }
        }

        let record = KanbanCardRecord {
            card_id: input.card_id,
            title: input.title,
            description: input.description,
            column_status: input.column_status,
            position: input.position,
            priority: input.priority,
            card_kind: input.card_kind,
            workflow_id: input.workflow_id,
            workflow_run_id: input.workflow_run_id,
            workflow_node_id: input.workflow_node_id,
            linked_gap_id: input.linked_gap_id,
            linked_job_id: input.linked_job_id,
            assignee_user_id: input.assignee_user_id,
            created_by: input.created_by,
            review_note: None,
            archived_at: None,
            created_at: input.now,
            updated_at: input.now,
        };
        guard.push(record.clone());
        Ok((record, true))
    }

    async fn find_by_id(&self, card_id: Uuid) -> Result<Option<KanbanCardRecord>, TriageError> {
        let guard = self.cards.lock().await;
        Ok(guard.iter().find(|c| c.card_id == card_id).cloned())
    }

    async fn find_by_workflow_node(
        &self,
        workflow_run_id: Uuid,
        workflow_node_id: &str,
    ) -> Result<Option<KanbanCardRecord>, TriageError> {
        let guard = self.cards.lock().await;
        Ok(guard
            .iter()
            .find(|c| {
                c.workflow_run_id == Some(workflow_run_id)
                    && c.workflow_node_id.as_deref() == Some(workflow_node_id)
            })
            .cloned())
    }

    async fn list(&self, filter: KanbanCardFilter) -> Result<KanbanCardPage, TriageError> {
        let limit = clamp_limit(filter.limit) as usize;
        let guard = self.cards.lock().await;
        let mut rows: Vec<KanbanCardRecord> = guard
            .iter()
            .filter(|c| filter.include_archived || c.archived_at.is_none())
            .filter(|c| {
                filter
                    .column_status
                    .is_none_or(|col| c.column_status == col)
            })
            .filter(|c| filter.card_kind.is_none_or(|kind| c.card_kind == kind))
            .filter(|c| filter.priority.is_none_or(|prio| c.priority == prio))
            .filter(|c| {
                filter.cursor.as_ref().is_none_or(|cur| {
                    (c.updated_at.timestamp_micros(), c.card_id.to_string())
                        < (cur.timestamp_micros, cur.id.clone())
                })
            })
            .cloned()
            .collect();
        rows.sort_by(|a, b| {
            b.updated_at
                .cmp(&a.updated_at)
                .then_with(|| b.card_id.cmp(&a.card_id))
        });

        let has_more = rows.len() > limit;
        rows.truncate(limit);
        let next_cursor = if has_more {
            rows.last()
                .map(|c| PageCursor::new(c.updated_at, c.card_id.to_string()).encode())
        } else {
            None
        };
        Ok(KanbanCardPage {
            items: rows,
            next_cursor,
        })
    }

    async fn update_fields(
        &self,
        card_id: Uuid,
        patch: KanbanCardPatch,
    ) -> Result<Option<KanbanCardRecord>, TriageError> {
        let mut guard = self.cards.lock().await;
        let Some(card) = guard.iter_mut().find(|c| c.card_id == card_id) else {
            return Ok(None);
        };
        if let Some(title) = patch.title {
            card.title = title;
        }
        if let Some(description) = patch.description {
            card.description = description;
        }
        if let Some(priority) = patch.priority {
            card.priority = priority;
        }
        if let Some(assignee) = patch.assignee_user_id {
            card.assignee_user_id = assignee;
        }
        card.updated_at = patch.now;
        Ok(Some(card.clone()))
    }

    async fn move_column(
        &self,
        card_id: Uuid,
        target_column: KanbanColumn,
        position: Option<i32>,
        review_note: Option<String>,
        now: DateTime<Utc>,
    ) -> Result<Option<KanbanCardRecord>, TriageError> {
        let mut guard = self.cards.lock().await;
        let Some(card) = guard.iter_mut().find(|c| c.card_id == card_id) else {
            return Ok(None);
        };
        card.column_status = target_column;
        if let Some(pos) = position {
            card.position = pos;
        }
        if let Some(note) = review_note {
            card.review_note = Some(note);
        }
        card.updated_at = now;
        Ok(Some(card.clone()))
    }

    async fn archive(
        &self,
        card_id: Uuid,
        now: DateTime<Utc>,
    ) -> Result<Option<KanbanCardRecord>, TriageError> {
        let mut guard = self.cards.lock().await;
        let Some(card) = guard.iter_mut().find(|c| c.card_id == card_id) else {
            return Ok(None);
        };
        card.archived_at = Some(now);
        card.updated_at = now;
        Ok(Some(card.clone()))
    }
}
