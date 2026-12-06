//! Business rules & audit logging for Unified Operations Kanban (`F15`).

use std::sync::{Arc, OnceLock, Weak};

use chrono::{DateTime, Utc};
use serde_json::json;
use uuid::Uuid;

use crate::audit::{AuditEvent, AuditEventKind, AuditSink};
use crate::error::{TriageError, TriageErrorCode};
use crate::kanban::{
    scrub_and_bound_text, validate_position, KanbanCardFilter, KanbanCardKind, KanbanCardPage,
    KanbanCardPatch, KanbanCardRecord, KanbanColumn, KanbanPriority, KanbanRepository,
    KanbanResumeRequest, NewKanbanCard, WorkflowResumeDecision, WorkflowResumer,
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
    pub actor_user_id: Uuid,
    pub request_id: Option<String>,
    pub now: DateTime<Utc>,
}

#[derive(Debug, Clone)]
pub struct MoveCardInput {
    pub card_id: Uuid,
    pub target_column: KanbanColumn,
    pub position: Option<i32>,
    pub review_note: Option<String>,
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

        let updated = self
            .repo
            .update_fields(
                input.card_id,
                KanbanCardPatch {
                    title,
                    description,
                    priority: input.priority,
                    assignee_user_id: input.assignee_user_id,
                    now: input.now,
                },
            )
            .await?
            .ok_or_else(|| {
                TriageError::new(TriageErrorCode::KanbanCardNotFound, "kanban card not found")
            })?;

        let mut ev = AuditEvent::new(
            AuditEventKind::KanbanCardMoved,
            Some(input.actor_user_id),
            json!({
                "card_id": updated.card_id,
                "action": "fields_updated",
                "column_status": updated.column_status.as_str(),
                "priority": updated.priority.as_str(),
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
        if existing.card_kind == KanbanCardKind::Approval
            && existing.column_status == KanbanColumn::AwaitingApproval
        {
            if let Some(run_id) = existing.workflow_run_id {
                let decision = match input.target_column {
                    KanbanColumn::Done => WorkflowResumeDecision::Approve,
                    KanbanColumn::BlockedFailed => WorkflowResumeDecision::Reject,
                    KanbanColumn::AwaitingApproval => {
                        return Ok(existing);
                    }
                    KanbanColumn::Backlog | KanbanColumn::InProgress => {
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
                        actor_user_id: input.actor_user_id,
                        review_note: scrubbed_note.clone(),
                        request_id: input.request_id.clone(),
                        now: input.now,
                    })
                    .await?;
                let mut refreshed = self.get_card(input.card_id).await?;
                if let Some(pos_val) = pos {
                    if refreshed.position != pos_val {
                        if let Some(repositioned) = self
                            .repo
                            .move_column(
                                input.card_id,
                                refreshed.column_status,
                                Some(pos_val),
                                None,
                                input.now,
                            )
                            .await?
                        {
                            refreshed = repositioned;
                        }
                    }
                }
                let mut ev = AuditEvent::new(
                    AuditEventKind::KanbanCardMoved,
                    Some(input.actor_user_id),
                    json!({
                        "card_id": refreshed.card_id,
                        "from_column": existing.column_status.as_str(),
                        "to_column": refreshed.column_status.as_str(),
                        "position": refreshed.position,
                        "workflow_run_id": run_id,
                        "decision": decision.as_str(),
                    }),
                );
                if let Some(req_id) = input.request_id {
                    ev = ev.with_request_id(req_id);
                }
                self.audit.append(ev).await?;
                return Ok(refreshed);
            }
        }

        let moved = self
            .repo
            .move_column(
                input.card_id,
                input.target_column,
                pos,
                scrubbed_note,
                input.now,
            )
            .await?
            .ok_or_else(|| {
                TriageError::new(TriageErrorCode::KanbanCardNotFound, "kanban card not found")
            })?;

        let mut ev = AuditEvent::new(
            AuditEventKind::KanbanCardMoved,
            Some(input.actor_user_id),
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
}
