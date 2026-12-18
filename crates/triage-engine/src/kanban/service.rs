//! Business rules & audit logging for Unified Operations Kanban (`F15`).

use std::sync::{Arc, OnceLock, Weak};

use chrono::{DateTime, Utc};
use serde_json::json;
use uuid::Uuid;

use crate::audit::{AuditEvent, AuditEventKind, AuditSink};
use crate::error::{TriageError, TriageErrorCode};
use crate::kanban::{
    scrub_and_bound_text, scrub_and_validate_checklist_text, scrub_and_validate_comment_body,
    validate_labels, validate_position, AutoTriageClaim, AutoTriageFinish, KanbanCardExtendedPatch,
    KanbanCardFilter, KanbanCardKind, KanbanCardPage, KanbanCardRecord, KanbanChecklistItemPatch,
    KanbanChecklistItemRecord, KanbanColumn, KanbanCommentAuthorKind, KanbanCommentRecord,
    KanbanPriority, KanbanRepository, KanbanResumeRequest, NewKanbanCard, NewKanbanChecklistItem,
    NewKanbanComment, WorkflowResumeDecision, WorkflowResumer, MAX_KANBAN_COMMENT_CHARS,
    MAX_KANBAN_DESC_CHARS, MAX_KANBAN_NODE_ID_CHARS, MAX_KANBAN_REVIEW_NOTE_CHARS,
    MAX_KANBAN_TITLE_CHARS,
};

#[derive(Debug, Clone)]
pub struct CreateKanbanCardInput {
    pub title: String,
    pub description: String,
    pub column_status: KanbanColumn,
    pub position: i32,
    pub priority: KanbanPriority,
    pub card_kind: KanbanCardKind,
    pub workflow_id: Option<Uuid>,
    pub workflow_run_id: Option<Uuid>,
    pub workflow_node_id: Option<String>,
    pub linked_gap_id: Option<Uuid>,
    pub linked_job_id: Option<Uuid>,
    pub assignee_user_id: Option<Uuid>,
    pub actor_user_id: Option<Uuid>,
    pub request_id: Option<String>,
    pub now: DateTime<Utc>,
}

#[derive(Debug, Clone)]
pub struct UpdateCardInput {
    pub card_id: Uuid,
    pub title: Option<String>,
    pub description: Option<String>,
    pub priority: Option<KanbanPriority>,
    pub assignee_user_id: Option<Option<Uuid>>,
    pub labels: Option<Vec<String>>,
    pub due_at: Option<Option<DateTime<Utc>>>,
    pub chat_session_id: Option<Option<Uuid>>,
    pub actor_user_id: Option<Uuid>,
    pub request_id: Option<String>,
    pub now: DateTime<Utc>,
}

#[derive(Debug, Clone)]
pub struct MoveCardInput {
    pub card_id: Uuid,
    pub target_column: KanbanColumn,
    pub position: Option<i32>,
    pub review_note: Option<String>,
    pub actor_user_id: Option<Uuid>,
    pub request_id: Option<String>,
    pub now: DateTime<Utc>,
}

#[derive(Debug, Clone)]
pub struct AddCommentInput {
    pub card_id: Uuid,
    pub author_user_id: Option<Uuid>,
    pub author_kind: KanbanCommentAuthorKind,
    pub body: String,
    pub request_id: Option<String>,
    pub now: DateTime<Utc>,
}

#[derive(Debug, Clone)]
pub struct AddChecklistItemInput {
    pub card_id: Uuid,
    pub text: String,
    pub position: Option<i32>,
    pub actor_user_id: Uuid,
    pub request_id: Option<String>,
    pub now: DateTime<Utc>,
}

#[derive(Debug, Clone)]
pub struct UpdateChecklistItemInput {
    pub card_id: Uuid,
    pub item_id: Uuid,
    pub text: Option<String>,
    pub done: Option<bool>,
    pub position: Option<i32>,
    pub actor_user_id: Uuid,
    pub request_id: Option<String>,
    pub now: DateTime<Utc>,
}

pub struct KanbanService {
    repo: Arc<dyn KanbanRepository>,
    audit: Arc<dyn AuditSink>,
    resumer: OnceLock<Weak<dyn WorkflowResumer>>,
}

impl KanbanService {
    pub fn new(repo: Arc<dyn KanbanRepository>, audit: Arc<dyn AuditSink>) -> Self {
        Self {
            repo,
            audit,
            resumer: OnceLock::new(),
        }
    }

    /// Attaches a weak reference to the workflow resumer once during application wiring so
    /// approval-gated Kanban moves delegate cleanly in strict global lock order
    /// (`workflow_runs` -> `kanban_cards`) without creating an `Arc` reference cycle.
    pub fn set_workflow_resumer(&self, resumer: Weak<dyn WorkflowResumer>) {
        let _ = self.resumer.set(resumer);
    }

    pub fn repository(&self) -> &Arc<dyn KanbanRepository> {
        &self.repo
    }

    pub async fn create_card(
        &self,
        input: CreateKanbanCardInput,
    ) -> Result<KanbanCardRecord, TriageError> {
        let title = scrub_and_bound_text(&input.title, MAX_KANBAN_TITLE_CHARS);
        if title.is_empty() {
            return Err(TriageError::new(
                TriageErrorCode::InvalidArgument,
                "title must not be empty",
            ));
        }
        let description = scrub_and_bound_text(&input.description, MAX_KANBAN_DESC_CHARS);
        let position = validate_position(input.position)?;
        let node_id = match input.workflow_node_id {
            Some(raw) => {
                let trimmed = raw.trim();
                if trimmed.is_empty() || trimmed.len() > MAX_KANBAN_NODE_ID_CHARS {
                    return Err(TriageError::new(
                        TriageErrorCode::InvalidArgument,
                        "workflow_node_id must be 1..=64 chars",
                    ));
                }
                Some(trimmed.to_string())
            }
            None => None,
        };

        let (card, created) = self
            .repo
            .create_or_get_idempotent(NewKanbanCard {
                card_id: Uuid::new_v4(),
                title,
                description,
                column_status: input.column_status,
                position,
                priority: input.priority,
                card_kind: input.card_kind,
                workflow_id: input.workflow_id,
                workflow_run_id: input.workflow_run_id,
                workflow_node_id: node_id,
                linked_gap_id: input.linked_gap_id,
                linked_job_id: input.linked_job_id,
                assignee_user_id: input.assignee_user_id,
                created_by: input.actor_user_id,
                now: input.now,
            })
            .await?;

        if created {
            let mut ev = AuditEvent::new(
                AuditEventKind::KanbanCardCreated,
                input.actor_user_id,
                json!({
                    "card_id": card.card_id,
                    "column_status": card.column_status.as_str(),
                    "card_kind": card.card_kind.as_str(),
                    "priority": card.priority.as_str(),
                    "workflow_run_id": card.workflow_run_id,
                }),
            );
            if let Some(req_id) = input.request_id {
                ev = ev.with_request_id(req_id);
            }
            self.audit.append(ev).await?;
        }

        Ok(card)
    }

    pub async fn get_card(&self, card_id: Uuid) -> Result<KanbanCardRecord, TriageError> {
        self.repo.find_by_id(card_id).await?.ok_or_else(|| {
            TriageError::new(TriageErrorCode::KanbanCardNotFound, "kanban card not found")
        })
    }

    pub async fn list_cards(
        &self,
        filter: KanbanCardFilter,
    ) -> Result<KanbanCardPage, TriageError> {
        self.repo.list(filter).await
    }

    pub async fn update_card(
        &self,
        input: UpdateCardInput,
    ) -> Result<KanbanCardRecord, TriageError> {
        let existing = self.get_card(input.card_id).await?;
        if existing.archived_at.is_some() {
            return Err(TriageError::new(
                TriageErrorCode::ReviewConflict,
                "cannot update an archived kanban card",
            ));
        }

        let title = match input.title {
            Some(raw) => {
                let cleaned = scrub_and_bound_text(&raw, MAX_KANBAN_TITLE_CHARS);
                if cleaned.is_empty() {
                    return Err(TriageError::new(
                        TriageErrorCode::InvalidArgument,
                        "title must not be empty",
                    ));
                }
                Some(cleaned)
            }
            None => None,
        };
        let description = input
            .description
            .map(|raw| scrub_and_bound_text(&raw, MAX_KANBAN_DESC_CHARS));
        let labels = match input.labels {
            Some(raw_labels) => Some(validate_labels(&raw_labels)?),
            None => None,
        };
        let labels_updated = labels.is_some();
        let due_at_updated = input.due_at.is_some();
        let chat_session_updated = input.chat_session_id.is_some();

        let updated = self
            .repo
            .update_fields_extended(
                input.card_id,
                KanbanCardExtendedPatch {
                    actor_user_id: input.actor_user_id,
                    title,
                    description,
                    priority: input.priority,
                    assignee_user_id: input.assignee_user_id,
                    labels,
                    due_at: input.due_at,
                    chat_session_id: input.chat_session_id,
                    now: input.now,
                },
            )
            .await?
            .ok_or_else(super::lease_conflict)?;

        let mut ev = AuditEvent::new(
            AuditEventKind::KanbanCardMoved,
            input.actor_user_id,
            json!({
                "card_id": updated.card_id,
                "action": "fields_updated",
                "column_status": updated.column_status.as_str(),
                "priority": updated.priority.as_str(),
                "labels_updated": labels_updated,
                "due_at_updated": due_at_updated,
                "chat_session_updated": chat_session_updated,
            }),
        );
        if let Some(req_id) = input.request_id {
            ev = ev.with_request_id(req_id);
        }
        self.audit.append(ev).await?;
        Ok(updated)
    }

    pub async fn move_card(&self, input: MoveCardInput) -> Result<KanbanCardRecord, TriageError> {
        let existing = self.get_card(input.card_id).await?;
        if existing.archived_at.is_some() {
            return Err(TriageError::new(
                TriageErrorCode::ReviewConflict,
                "cannot move an archived kanban card",
            ));
        }
        let pos = input.position.map(validate_position).transpose()?;
        let scrubbed_note = input.review_note.and_then(|raw| {
            let cleaned = scrub_and_bound_text(&raw, MAX_KANBAN_REVIEW_NOTE_CHARS);
            if cleaned.is_empty() {
                None
            } else {
                Some(cleaned)
            }
        });

        // Strict approval-gate coupling & deadlock-free lock order (SPEC §3.2 / §4):
        // Workflow approval cards in `awaiting_approval` delegate straight to
        // `WorkflowService::resume_run` (which locks `workflow_runs` FIRST).
        if let (KanbanCardKind::Approval, Some(run_id)) =
            (existing.card_kind, existing.workflow_run_id)
        {
            if existing
                .workflow_node_id
                .as_deref()
                .is_none_or(|n| n.trim().is_empty())
                || (existing.column_status != KanbanColumn::AwaitingApproval
                    && input.target_column != existing.column_status)
            {
                return Err(TriageError::new(
                    TriageErrorCode::ReviewConflict,
                    "stale approval card",
                ));
            }
            let actor_user_id = input.actor_user_id.ok_or_else(|| {
                TriageError::new(
                    TriageErrorCode::Forbidden,
                    "approval-gated card requires an authenticated admin actor",
                )
            })?;
            let decision = match input.target_column {
                KanbanColumn::Done => WorkflowResumeDecision::Approve,
                KanbanColumn::BlockedFailed => WorkflowResumeDecision::Reject,
                KanbanColumn::AwaitingApproval
                | KanbanColumn::Backlog
                | KanbanColumn::InProgress => {
                    return Err(TriageError::new(
                        TriageErrorCode::ReviewConflict,
                        "approval-gated card must be approved (done) or rejected (blocked_failed)",
                    ));
                }
            };
            let resumer = self.resumer.get().and_then(Weak::upgrade).ok_or_else(|| {
                TriageError::new(
                    TriageErrorCode::DependencyUnavailable,
                    "workflow resumer is not configured",
                )
            })?;
            resumer
                .resume_from_kanban(KanbanResumeRequest {
                    run_id,
                    expected_node_id: existing.workflow_node_id.clone(),
                    decision,
                    actor_user_id,
                    review_note: scrubbed_note.clone(),
                    request_id: input.request_id.clone(),
                    now: input.now,
                })
                .await?;
            return self.get_card(input.card_id).await;
        }

        let moved = self
            .repo
            .move_column_as(
                input.card_id,
                input.target_column,
                pos,
                scrubbed_note,
                input.now,
                input.actor_user_id,
            )
            .await?
            .ok_or_else(super::lease_conflict)?;

        let mut ev = AuditEvent::new(
            AuditEventKind::KanbanCardMoved,
            input.actor_user_id,
            json!({
                "card_id": moved.card_id,
                "from_column": existing.column_status.as_str(),
                "to_column": moved.column_status.as_str(),
                "position": moved.position,
            }),
        );
        if let Some(req_id) = input.request_id {
            ev = ev.with_request_id(req_id);
        }
        self.audit.append(ev).await?;
        Ok(moved)
    }

    pub async fn archive_card(
        &self,
        card_id: Uuid,
        actor_user_id: Uuid,
        request_id: Option<String>,
        now: DateTime<Utc>,
    ) -> Result<KanbanCardRecord, TriageError> {
        let archived = self.repo.archive(card_id, now).await?.ok_or_else(|| {
            TriageError::new(TriageErrorCode::KanbanCardNotFound, "kanban card not found")
        })?;

        let mut ev = AuditEvent::new(
            AuditEventKind::KanbanCardArchived,
            Some(actor_user_id),
            json!({
                "card_id": archived.card_id,
                "column_status": archived.column_status.as_str(),
            }),
        );
        if let Some(req_id) = request_id {
            ev = ev.with_request_id(req_id);
        }
        self.audit.append(ev).await?;
        Ok(archived)
    }

    pub async fn list_comments(
        &self,
        card_id: Uuid,
    ) -> Result<Vec<KanbanCommentRecord>, TriageError> {
        let _ = self.get_card(card_id).await?;
        self.repo.list_comments(card_id).await
    }

    pub async fn add_comment(
        &self,
        input: AddCommentInput,
    ) -> Result<(KanbanCardRecord, KanbanCommentRecord), TriageError> {
        let card = self.get_card(input.card_id).await?;
        if card.archived_at.is_some() {
            return Err(TriageError::new(
                TriageErrorCode::ReviewConflict,
                "cannot comment on an archived kanban card",
            ));
        }
        let body = match input.author_kind {
            KanbanCommentAuthorKind::Human => scrub_and_validate_comment_body(&input.body)?,
            KanbanCommentAuthorKind::Ai | KanbanCommentAuthorKind::System => {
                let bounded = scrub_and_bound_text(&input.body, MAX_KANBAN_COMMENT_CHARS);
                if bounded.is_empty() {
                    return Err(TriageError::new(
                        TriageErrorCode::InvalidArgument,
                        "comment body must not be empty",
                    ));
                }
                bounded
            }
        };

        let comment = self
            .repo
            .add_comment(NewKanbanComment {
                comment_id: Uuid::new_v4(),
                card_id: input.card_id,
                author_user_id: input.author_user_id,
                author_kind: input.author_kind,
                body,
                now: input.now,
            })
            .await?;

        let mut ev = AuditEvent::new(
            AuditEventKind::KanbanCardMoved,
            input.author_user_id,
            json!({
                "card_id": card.card_id,
                "action": "comment_added",
                "comment_id": comment.comment_id,
                "author_kind": comment.author_kind.as_str(),
            }),
        );
        if let Some(req_id) = input.request_id {
            ev = ev.with_request_id(req_id);
        }
        self.audit.append(ev).await?;
        Ok((card, comment))
    }

    pub async fn list_checklist_items(
        &self,
        card_id: Uuid,
    ) -> Result<Vec<KanbanChecklistItemRecord>, TriageError> {
        let _ = self.get_card(card_id).await?;
        self.repo.list_checklist_items(card_id).await
    }

    pub async fn add_checklist_item(
        &self,
        input: AddChecklistItemInput,
    ) -> Result<(KanbanCardRecord, KanbanChecklistItemRecord), TriageError> {
        let card = self.get_card(input.card_id).await?;
        if card.archived_at.is_some() {
            return Err(TriageError::new(
                TriageErrorCode::ReviewConflict,
                "cannot modify checklist of an archived kanban card",
            ));
        }
        let text = scrub_and_validate_checklist_text(&input.text)?;
        let position = input.position.map(validate_position).transpose()?;

        let item = self
            .repo
            .add_checklist_item(NewKanbanChecklistItem {
                item_id: Uuid::new_v4(),
                card_id: input.card_id,
                text,
                position,
                now: input.now,
            })
            .await?;

        let mut ev = AuditEvent::new(
            AuditEventKind::KanbanCardMoved,
            Some(input.actor_user_id),
            json!({
                "card_id": card.card_id,
                "action": "checklist_item_added",
                "item_id": item.item_id,
            }),
        );
        if let Some(req_id) = input.request_id {
            ev = ev.with_request_id(req_id);
        }
        self.audit.append(ev).await?;
        Ok((card, item))
    }

    pub async fn update_checklist_item(
        &self,
        input: UpdateChecklistItemInput,
    ) -> Result<(KanbanCardRecord, KanbanChecklistItemRecord), TriageError> {
        let card = self.get_card(input.card_id).await?;
        if card.archived_at.is_some() {
            return Err(TriageError::new(
                TriageErrorCode::ReviewConflict,
                "cannot modify checklist of an archived kanban card",
            ));
        }
        let text = match input.text {
            Some(raw) => Some(scrub_and_validate_checklist_text(&raw)?),
            None => None,
        };
        let position = input.position.map(validate_position).transpose()?;

        let updated = self
            .repo
            .update_checklist_item(
                input.card_id,
                input.item_id,
                KanbanChecklistItemPatch {
                    text,
                    done: input.done,
                    position,
                    now: input.now,
                },
            )
            .await?
            .ok_or_else(|| {
                TriageError::new(
                    TriageErrorCode::KanbanCardNotFound,
                    "kanban checklist item not found",
                )
            })?;

        let mut ev = AuditEvent::new(
            AuditEventKind::KanbanCardMoved,
            Some(input.actor_user_id),
            json!({
                "card_id": card.card_id,
                "action": "checklist_item_updated",
                "item_id": updated.item_id,
                "done": updated.done,
            }),
        );
        if let Some(req_id) = input.request_id {
            ev = ev.with_request_id(req_id);
        }
        self.audit.append(ev).await?;
        Ok((card, updated))
    }

    pub async fn delete_checklist_item(
        &self,
        card_id: Uuid,
        item_id: Uuid,
        actor_user_id: Uuid,
        request_id: Option<String>,
    ) -> Result<KanbanCardRecord, TriageError> {
        let card = self.get_card(card_id).await?;
        if card.archived_at.is_some() {
            return Err(TriageError::new(
                TriageErrorCode::ReviewConflict,
                "cannot modify checklist of an archived kanban card",
            ));
        }
        let deleted = self.repo.delete_checklist_item(card_id, item_id).await?;
        if !deleted {
            return Err(TriageError::new(
                TriageErrorCode::KanbanCardNotFound,
                "kanban checklist item not found",
            ));
        }
        let mut ev = AuditEvent::new(
            AuditEventKind::KanbanCardMoved,
            Some(actor_user_id),
            json!({
                "card_id": card.card_id,
                "action": "checklist_item_deleted",
                "item_id": item_id,
            }),
        );
        if let Some(req_id) = request_id {
            ev = ev.with_request_id(req_id);
        }
        self.audit.append(ev).await?;
        Ok(card)
    }

    pub async fn claim_auto_triage_card(
        &self,
        worker: &str,
        now: DateTime<Utc>,
    ) -> Result<Option<AutoTriageClaim>, TriageError> {
        validate_worker(worker)?;
        self.repo
            .claim_auto_triage_card(worker, now, self.audit.as_ref())
            .await
    }

    /// Sweep one card per tick so a recovered lease is never queued behind another investigation.
    pub async fn sweep_expired_auto_triage(
        &self,
        worker: &str,
        now: DateTime<Utc>,
    ) -> Result<Option<AutoTriageClaim>, TriageError> {
        validate_worker(worker)?;
        self.repo
            .sweep_expired_auto_triage(worker, now, self.audit.as_ref())
            .await
    }

    pub async fn complete_auto_triage(
        &self,
        claim: &AutoTriageClaim,
        block: &str,
        now: DateTime<Utc>,
    ) -> Result<(KanbanCardRecord, KanbanCommentRecord), TriageError> {
        self.repo
            .finish_auto_triage(
                claim,
                AutoTriageFinish::Complete(block),
                now,
                self.audit.as_ref(),
            )
            .await
    }

    pub async fn escalate_auto_triage(
        &self,
        claim: &AutoTriageClaim,
        reason: &str,
        now: DateTime<Utc>,
    ) -> Result<(), TriageError> {
        self.repo
            .finish_auto_triage(
                claim,
                AutoTriageFinish::Escalate(reason),
                now,
                self.audit.as_ref(),
            )
            .await?;
        Ok(())
    }

    /// Yield to the sweeper immediately. Retain the expired identity so recovery
    /// can compare it, count the attempt and distinguish the card from human work.
    pub async fn release_lease(
        &self,
        claim: &AutoTriageClaim,
        now: DateTime<Utc>,
    ) -> Result<(), TriageError> {
        self.repo
            .release_lease(claim, now, self.audit.as_ref())
            .await
    }

    pub async fn oldest_unfinished_auto_triage_card_age_secs(
        &self,
        now: DateTime<Utc>,
    ) -> Result<Option<i64>, TriageError> {
        self.repo
            .oldest_unfinished_auto_triage_card_age_secs(now)
            .await
    }
}

fn validate_worker(worker: &str) -> Result<(), TriageError> {
    if worker.trim().is_empty() || worker.chars().count() > 128 {
        return Err(TriageError::new(
            TriageErrorCode::InvalidArgument,
            "invalid auto-triage worker",
        ));
    }
    Ok(())
}
