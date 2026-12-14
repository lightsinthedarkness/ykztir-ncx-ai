//! In-memory Kanban repository for offline unit & API tests (`F15`).

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use tokio::sync::Mutex;
use uuid::Uuid;

use crate::db::PageCursor;
use crate::error::{TriageError, TriageErrorCode};
use crate::kanban::{
    clamp_limit, KanbanCardExtendedPatch, KanbanCardFilter, KanbanCardKind, KanbanCardPage,
    KanbanCardPatch, KanbanCardRecord, KanbanChecklistItemPatch, KanbanChecklistItemRecord,
    KanbanColumn, KanbanCommentRecord, KanbanPriority, KanbanRepository, NewKanbanCard,
    NewKanbanChecklistItem, NewKanbanComment, MAX_KANBAN_CHECKLIST_ITEMS, MAX_KANBAN_POSITION,
};

#[derive(Debug, Default)]
pub struct InMemoryKanbanRepository {
    cards: Mutex<Vec<KanbanCardRecord>>,
    comments: Mutex<Vec<KanbanCommentRecord>>,
    checklist_items: Mutex<Vec<KanbanChecklistItemRecord>>,
}

impl InMemoryKanbanRepository {
    pub fn new() -> Self {
        Self::default()
    }
}

fn priority_rank(priority: KanbanPriority) -> u8 {
    match priority {
        KanbanPriority::Urgent => 0,
        KanbanPriority::High => 1,
        KanbanPriority::Medium => 2,
        KanbanPriority::Low => 3,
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
            labels: Vec::new(),
            due_at: None,
            chat_session_id: None,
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
        self.update_fields_extended(card_id, patch.into()).await
    }

    async fn update_fields_extended(
        &self,
        card_id: Uuid,
        patch: KanbanCardExtendedPatch,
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
        if let Some(labels) = patch.labels {
            card.labels = labels;
        }
        if let Some(due_at) = patch.due_at {
            card.due_at = due_at;
        }
        if let Some(chat_session_id) = patch.chat_session_id {
            card.chat_session_id = chat_session_id;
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

    async fn list_comments(&self, card_id: Uuid) -> Result<Vec<KanbanCommentRecord>, TriageError> {
        let guard = self.comments.lock().await;
        let mut items: Vec<KanbanCommentRecord> = guard
            .iter()
            .filter(|c| c.card_id == card_id)
            .cloned()
            .collect();
        items.sort_by(|a, b| {
            a.created_at
                .cmp(&b.created_at)
                .then_with(|| a.comment_id.cmp(&b.comment_id))
        });
        Ok(items)
    }

    async fn add_comment(
        &self,
        comment: NewKanbanComment,
    ) -> Result<KanbanCommentRecord, TriageError> {
        {
            let cards = self.cards.lock().await;
            if !cards.iter().any(|c| c.card_id == comment.card_id) {
                return Err(TriageError::new(
                    TriageErrorCode::KanbanCardNotFound,
                    "kanban card not found",
                ));
            }
        }
        let record = KanbanCommentRecord {
            comment_id: comment.comment_id,
            card_id: comment.card_id,
            author_user_id: comment.author_user_id,
            author_kind: comment.author_kind,
            body: comment.body,
            created_at: comment.now,
        };
        let mut guard = self.comments.lock().await;
        guard.push(record.clone());
        Ok(record)
    }

    async fn list_checklist_items(
        &self,
        card_id: Uuid,
    ) -> Result<Vec<KanbanChecklistItemRecord>, TriageError> {
        let guard = self.checklist_items.lock().await;
        let mut items: Vec<KanbanChecklistItemRecord> = guard
            .iter()
            .filter(|i| i.card_id == card_id)
            .cloned()
            .collect();
        items.sort_by(|a, b| {
            a.position
                .cmp(&b.position)
                .then_with(|| a.created_at.cmp(&b.created_at))
                .then_with(|| a.item_id.cmp(&b.item_id))
        });
        Ok(items)
    }

    async fn add_checklist_item(
        &self,
        item: NewKanbanChecklistItem,
    ) -> Result<KanbanChecklistItemRecord, TriageError> {
        {
            let cards = self.cards.lock().await;
            let Some(card) = cards.iter().find(|c| c.card_id == item.card_id) else {
                return Err(TriageError::new(
                    TriageErrorCode::KanbanCardNotFound,
                    "kanban card not found",
                ));
            };
            if card.archived_at.is_some() {
                return Err(TriageError::new(
                    TriageErrorCode::ReviewConflict,
                    "cannot modify checklist of an archived kanban card",
                ));
            }
        }
        let mut guard = self.checklist_items.lock().await;
        let mut count = 0usize;
        let mut max_pos: Option<i32> = None;
        for existing in guard.iter().filter(|i| i.card_id == item.card_id) {
            count += 1;
            max_pos = Some(match max_pos {
                Some(prev) => prev.max(existing.position),
                None => existing.position,
            });
        }
        if count >= MAX_KANBAN_CHECKLIST_ITEMS {
            return Err(TriageError::new(
                TriageErrorCode::InvalidArgument,
                format!("checklist cannot exceed {MAX_KANBAN_CHECKLIST_ITEMS} items per card"),
            ));
        }
        let position = item
            .position
            .unwrap_or_else(|| max_pos.map_or(0, |m| m.saturating_add(1).min(MAX_KANBAN_POSITION)));
        let record = KanbanChecklistItemRecord {
            item_id: item.item_id,
            card_id: item.card_id,
            text: item.text,
            done: false,
            position,
            created_at: item.now,
            updated_at: item.now,
        };
        guard.push(record.clone());
        Ok(record)
    }

    async fn update_checklist_item(
        &self,
        card_id: Uuid,
        item_id: Uuid,
        patch: KanbanChecklistItemPatch,
    ) -> Result<Option<KanbanChecklistItemRecord>, TriageError> {
        let mut guard = self.checklist_items.lock().await;
        let Some(existing) = guard
            .iter_mut()
            .find(|i| i.card_id == card_id && i.item_id == item_id)
        else {
            return Ok(None);
        };
        if let Some(text) = patch.text {
            existing.text = text;
        }
        if let Some(done) = patch.done {
            existing.done = done;
        }
        if let Some(position) = patch.position {
            existing.position = position;
        }
        existing.updated_at = patch.now;
        Ok(Some(existing.clone()))
    }

    async fn delete_checklist_item(
        &self,
        card_id: Uuid,
        item_id: Uuid,
    ) -> Result<bool, TriageError> {
        let mut guard = self.checklist_items.lock().await;
        let before = guard.len();
        guard.retain(|i| !(i.card_id == card_id && i.item_id == item_id));
        Ok(guard.len() < before)
    }

    async fn claim_backlog_card_by_label(
        &self,
        label: &str,
        review_note: &str,
        now: DateTime<Utc>,
    ) -> Result<Option<KanbanCardRecord>, TriageError> {
        let mut guard = self.cards.lock().await;
        let target_idx = guard
            .iter()
            .enumerate()
            .filter(|(_, c)| {
                c.archived_at.is_none()
                    && c.column_status == KanbanColumn::Backlog
                    && c.labels.iter().any(|l| l == label)
            })
            .min_by(|(_, a), (_, b)| {
                priority_rank(a.priority)
                    .cmp(&priority_rank(b.priority))
                    .then_with(|| a.created_at.cmp(&b.created_at))
                    .then_with(|| a.card_id.cmp(&b.card_id))
            })
            .map(|(idx, _)| idx);

        let Some(idx) = target_idx else {
            return Ok(None);
        };
        let card = &mut guard[idx];
        card.column_status = KanbanColumn::InProgress;
        card.review_note = Some(review_note.to_string());
        card.updated_at = now;
        Ok(Some(card.clone()))
    }
}
