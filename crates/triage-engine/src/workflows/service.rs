//! Workflow management, trigger, atomic approval resume & dead-letter Kanban escalation (`F15`).

use std::sync::Arc;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use serde_json::json;
use sop_core::scrub_secrets;
use uuid::Uuid;

use crate::agent::TriageModelClient;
use crate::audit::{AuditEvent, AuditEventKind, AuditSink};
use crate::automation::AutomationService;
use crate::error::{TriageError, TriageErrorCode};
use crate::kanban::{
    scrub_and_bound_text, CreateKanbanCardInput, KanbanCardKind, KanbanColumn, KanbanPriority,
    KanbanResumeRequest, KanbanService, WorkflowResumeDecision, WorkflowResumer,
    MAX_KANBAN_REVIEW_NOTE_CHARS,
};
use crate::workflows::executor::{execute_run, DagExecutorDeps, RunExecutionContext};
use crate::workflows::graph::{
    parse_webhook_allowlist, validate_and_scrub_graph, AllowedOrigin, WorkflowGraph,
    MAX_WORKFLOW_DESC_CHARS, MAX_WORKFLOW_NAME_CHARS,
};
use crate::workflows::{
    UpdateRunState, UpdateWorkflowRow, WorkflowFilter, WorkflowNodeKind, WorkflowNodeRunRecord,
    WorkflowNodeStatus, WorkflowPage, WorkflowRecord, WorkflowRepository, WorkflowRunDetail,
    WorkflowRunFilter, WorkflowRunPage, WorkflowRunRecord, WorkflowRunStatus,
    WorkflowTriggerSource,
};

#[derive(Debug, Clone)]
pub struct CreateWorkflowInput {
    pub name: String,
    pub description: String,
    pub is_active: bool,
    pub graph: WorkflowGraph,
    pub actor_user_id: Uuid,
    pub request_id: Option<String>,
    pub now: DateTime<Utc>,
}

#[derive(Debug, Clone)]
pub struct UpdateWorkflowInput {
    pub workflow_id: Uuid,
    pub expected_version: i32,
    pub name: String,
    pub description: String,
    pub is_active: bool,
    pub graph: WorkflowGraph,
    pub actor_user_id: Uuid,
    pub request_id: Option<String>,
    pub now: DateTime<Utc>,
}

#[derive(Debug, Clone)]
pub struct TriggerWorkflowRunInput {
    pub workflow_id: Uuid,
    pub trigger_source: WorkflowTriggerSource,
    pub triggered_by: Option<Uuid>,
    pub durable_job_id: Option<Uuid>,
    pub request_id: Option<String>,
    pub now: DateTime<Utc>,
}

#[derive(Debug, Clone)]
pub struct ResumeWorkflowRunInput {
    pub run_id: Uuid,
    pub expected_node_id: Option<String>,
    pub decision: WorkflowResumeDecision,
    pub review_note: Option<String>,
    pub actor_user_id: Uuid,
    pub request_id: Option<String>,
    pub now: DateTime<Utc>,
}

pub struct WorkflowService {
    deps: DagExecutorDeps,
    audit: Arc<dyn AuditSink>,
}

impl WorkflowService {
    pub fn new(
        workflows: Arc<dyn WorkflowRepository>,
        automation: Arc<AutomationService>,
        kanban: Arc<KanbanService>,
        model: Option<Arc<dyn TriageModelClient>>,
        webhook_allowlist: Vec<AllowedOrigin>,
        audit: Arc<dyn AuditSink>,
    ) -> Self {
        Self {
            deps: DagExecutorDeps {
                workflows,
                automation,
                kanban,
                model,
                retriever: None,
                webhook_allowlist,
            },
            audit,
        }
    }

    pub fn with_retriever(mut self, retriever: Arc<dyn sop_memory_rag::SopRetriever>) -> Self {
        self.deps.retriever = Some(retriever);
        self
    }

    /// Reads optional `TRIAGE_WORKFLOW_WEBHOOK_ALLOWLIST` from process env (fail-closed empty default).
    pub fn webhook_allowlist_from_env() -> Result<Vec<AllowedOrigin>, TriageError> {
        match std::env::var("TRIAGE_WORKFLOW_WEBHOOK_ALLOWLIST") {
            Ok(raw) if !raw.trim().is_empty() => parse_webhook_allowlist(&raw),
            _ => Ok(Vec::new()),
        }
    }

    pub async fn create_workflow(
        &self,
        input: CreateWorkflowInput,
    ) -> Result<WorkflowRecord, TriageError> {
        let name = scrub_and_bound_text(&input.name, MAX_WORKFLOW_NAME_CHARS);
        if name.is_empty() {
            return Err(TriageError::new(
                TriageErrorCode::InvalidArgument,
                "workflow name must not be empty",
            ));
        }
        let description = scrub_and_bound_text(&input.description, MAX_WORKFLOW_DESC_CHARS);
        let validated = validate_and_scrub_graph(input.graph)?;

        let record = self
            .deps
            .workflows
            .create_workflow(WorkflowRecord {
                workflow_id: Uuid::new_v4(),
                name,
                description,
                is_active: input.is_active,
                trigger_kind: validated.trigger_kind,
                schedule_interval_secs: validated.schedule_interval_secs,
                graph: validated.graph,
                version: 1,
                created_by: Some(input.actor_user_id),
                updated_by: Some(input.actor_user_id),
                created_at: input.now,
                updated_at: input.now,
                archived_at: None,
            })
            .await?;

        let mut ev = AuditEvent::new(
            AuditEventKind::WorkflowSaved,
            Some(input.actor_user_id),
            json!({
                "workflow_id": record.workflow_id,
                "action": "created",
                "version": record.version,
                "is_active": record.is_active,
                "node_count": record.graph.nodes.len(),
            }),
        );
        if let Some(req_id) = input.request_id {
            ev = ev.with_request_id(req_id);
        }
        self.audit.append(ev).await?;
        Ok(record)
    }

    pub async fn get_workflow(&self, workflow_id: Uuid) -> Result<WorkflowRecord, TriageError> {
        self.deps
            .workflows
            .find_workflow(workflow_id)
            .await?
            .ok_or_else(|| {
                TriageError::new(TriageErrorCode::WorkflowNotFound, "workflow not found")
            })
    }

    pub async fn list_workflows(
        &self,
        filter: WorkflowFilter,
    ) -> Result<WorkflowPage, TriageError> {
        self.deps.workflows.list_workflows(filter).await
    }

    pub async fn list_active_scheduled_workflows(
        &self,
    ) -> Result<Vec<WorkflowRecord>, TriageError> {
        self.deps.workflows.list_active_scheduled_workflows().await
    }

    pub async fn update_workflow(
        &self,
        input: UpdateWorkflowInput,
    ) -> Result<WorkflowRecord, TriageError> {
        let name = scrub_and_bound_text(&input.name, MAX_WORKFLOW_NAME_CHARS);
        if name.is_empty() {
            return Err(TriageError::new(
                TriageErrorCode::InvalidArgument,
                "workflow name must not be empty",
            ));
        }
        let description = scrub_and_bound_text(&input.description, MAX_WORKFLOW_DESC_CHARS);
        let validated = validate_and_scrub_graph(input.graph)?;

        let updated = self
            .deps
            .workflows
            .update_workflow(UpdateWorkflowRow {
                workflow_id: input.workflow_id,
                expected_version: input.expected_version,
                name,
                description,
                is_active: input.is_active,
                trigger_kind: validated.trigger_kind,
                schedule_interval_secs: validated.schedule_interval_secs,
                graph: validated.graph,
                updated_by: input.actor_user_id,
                now: input.now,
            })
            .await?;

        let mut ev = AuditEvent::new(
            AuditEventKind::WorkflowSaved,
            Some(input.actor_user_id),
            json!({
                "workflow_id": updated.workflow_id,
                "action": "updated",
                "version": updated.version,
                "is_active": updated.is_active,
                "node_count": updated.graph.nodes.len(),
            }),
        );
        if let Some(req_id) = input.request_id {
            ev = ev.with_request_id(req_id);
        }
        self.audit.append(ev).await?;
        Ok(updated)
    }

    pub async fn archive_workflow(
        &self,
        workflow_id: Uuid,
        actor_user_id: Uuid,
        request_id: Option<String>,
        now: DateTime<Utc>,
    ) -> Result<WorkflowRecord, TriageError> {
        let archived = self
            .deps
            .workflows
            .archive_workflow(workflow_id, actor_user_id, now)
            .await?
            .ok_or_else(|| {
                TriageError::new(TriageErrorCode::WorkflowNotFound, "workflow not found")
            })?;

        let mut ev = AuditEvent::new(
            AuditEventKind::WorkflowArchived,
            Some(actor_user_id),
            json!({
                "workflow_id": archived.workflow_id,
                "version": archived.version,
            }),
        );
        if let Some(req_id) = request_id {
            ev = ev.with_request_id(req_id);
        }
        self.audit.append(ev).await?;
        Ok(archived)
    }

    pub async fn trigger_run(
        &self,
        input: TriggerWorkflowRunInput,
    ) -> Result<WorkflowRunDetail, TriageError> {
        let workflow = self.get_workflow(input.workflow_id).await?;
        if workflow.archived_at.is_some() {
            return Err(TriageError::new(
                TriageErrorCode::ReviewConflict,
                "cannot run an archived workflow",
            ));
        }
        let run = self
            .deps
            .workflows
            .create_run(WorkflowRunRecord {
                run_id: Uuid::new_v4(),
                workflow_id: workflow.workflow_id,
                workflow_version: workflow.version,
                graph_snapshot: workflow.graph.clone(),
                trigger_source: input.trigger_source,
                status: WorkflowRunStatus::Running,
                triggered_by: input.triggered_by,
                durable_job_id: input.durable_job_id,
                paused_node_id: None,
                summary: String::new(),
                error_code: None,
                started_at: Some(input.now),
                finished_at: None,
                created_at: input.now,
                updated_at: input.now,
            })
            .await?;

        let mut ev = AuditEvent::new(
            AuditEventKind::WorkflowRunTriggered,
            input.triggered_by,
            json!({
                "workflow_id": workflow.workflow_id,
                "run_id": run.run_id,
                "workflow_version": workflow.version,
                "trigger_source": input.trigger_source.as_str(),
            }),
        );
        if let Some(req_id) = input.request_id.clone() {
            ev = ev.with_request_id(req_id);
        }
        self.audit.append(ev).await?;

        execute_run(
            &self.deps,
            run,
            RunExecutionContext {
                actor_user_id: input.triggered_by,
                request_id: input.request_id,
                now: input.now,
            },
        )
        .await
    }

    pub async fn list_runs(
        &self,
        filter: WorkflowRunFilter,
    ) -> Result<WorkflowRunPage, TriageError> {
        self.deps.workflows.list_runs(filter).await
    }

    pub async fn get_run_detail(&self, run_id: Uuid) -> Result<WorkflowRunDetail, TriageError> {
        let run = self.deps.workflows.find_run(run_id).await?.ok_or_else(|| {
            TriageError::new(
                TriageErrorCode::WorkflowRunNotFound,
                "workflow run not found",
            )
        })?;
        let node_runs = self.deps.workflows.list_node_runs(run_id).await?;
        Ok(WorkflowRunDetail { run, node_runs })
    }

    /// Atomically resumes or rejects a `waiting_approval` run (`SELECT ... FOR UPDATE` on
    /// `workflow_runs` FIRST, then updates linked `kanban_cards` SECOND).
    pub async fn resume_run(
        &self,
        input: ResumeWorkflowRunInput,
    ) -> Result<WorkflowRunDetail, TriageError> {
        let clean_note = input.review_note.and_then(|raw| {
            let cleaned = scrub_and_bound_text(&raw, MAX_KANBAN_REVIEW_NOTE_CHARS);
            if cleaned.is_empty() {
                None
            } else {
                Some(cleaned)
            }
        });

        let (claimed_run, paused_node_id) = self
            .deps
            .workflows
            .claim_waiting_run_for_resume(
                input.run_id,
                input.expected_node_id.as_deref(),
                input.decision,
                input.now,
            )
            .await?;

        // Update linked Kanban card second (strict lock order: workflow_runs -> kanban_cards).
        let target_col = match input.decision {
            WorkflowResumeDecision::Approve => KanbanColumn::Done,
            WorkflowResumeDecision::Reject => KanbanColumn::BlockedFailed,
        };
        if let Some(card) = self
            .deps
            .kanban
            .repository()
            .find_by_workflow_node(claimed_run.run_id, &paused_node_id)
            .await?
        {
            let _ = self
                .deps
                .kanban
                .repository()
                .move_column(
                    card.card_id,
                    target_col,
                    None,
                    clean_note.clone(),
                    input.now,
                )
                .await?;
        }

        let mut ev = AuditEvent::new(
            AuditEventKind::WorkflowRunResumed,
            Some(input.actor_user_id),
            json!({
                "workflow_id": claimed_run.workflow_id,
                "run_id": claimed_run.run_id,
                "paused_node_id": paused_node_id,
                "decision": input.decision.as_str(),
            }),
        );
        if let Some(req_id) = input.request_id.clone() {
            ev = ev.with_request_id(req_id);
        }
        self.audit.append(ev).await?;

        match input.decision {
            WorkflowResumeDecision::Approve => {
                self.deps
                    .workflows
                    .upsert_node_run(WorkflowNodeRunRecord {
                        node_run_id: Uuid::new_v4(),
                        run_id: claimed_run.run_id,
                        node_id: paused_node_id.clone(),
                        node_kind: WorkflowNodeKind::HumanApprovalGate,
                        status: WorkflowNodeStatus::Completed,
                        output_json: json!({
                            "decision": "approved",
                            "approved_by": input.actor_user_id,
                            "review_note": clean_note,
                            "summary": "Disetujui oleh admin SOP",
                        }),
                        error_code: None,
                        started_at: Some(input.now),
                        finished_at: Some(input.now),
                    })
                    .await?;
                execute_run(
                    &self.deps,
                    claimed_run,
                    RunExecutionContext {
                        actor_user_id: Some(input.actor_user_id),
                        request_id: input.request_id,
                        now: input.now,
                    },
                )
                .await
            }
            WorkflowResumeDecision::Reject => {
                self.deps
                    .workflows
                    .upsert_node_run(WorkflowNodeRunRecord {
                        node_run_id: Uuid::new_v4(),
                        run_id: claimed_run.run_id,
                        node_id: paused_node_id.clone(),
                        node_kind: WorkflowNodeKind::HumanApprovalGate,
                        status: WorkflowNodeStatus::Failed,
                        output_json: json!({
                            "decision": "rejected",
                            "rejected_by": input.actor_user_id,
                            "review_note": clean_note,
                            "summary": "Ditolak oleh admin SOP",
                        }),
                        error_code: Some("REJECTED_BY_ADMIN".to_string()),
                        started_at: Some(input.now),
                        finished_at: Some(input.now),
                    })
                    .await?;

                // Mark all unexecuted nodes as Skipped so execution history is complete.
                let existing = self
                    .deps
                    .workflows
                    .list_node_runs(claimed_run.run_id)
                    .await?;
                let existing_ids: std::collections::HashSet<String> =
                    existing.iter().map(|n| n.node_id.clone()).collect();
                for node in &claimed_run.graph_snapshot.nodes {
                    if !existing_ids.contains(&node.id) {
                        self.deps
                            .workflows
                            .upsert_node_run(WorkflowNodeRunRecord {
                                node_run_id: Uuid::new_v4(),
                                run_id: claimed_run.run_id,
                                node_id: node.id.clone(),
                                node_kind: node.kind,
                                status: WorkflowNodeStatus::Skipped,
                                output_json: json!({ "skipped": true, "reason": "upstream_rejected" }),
                                error_code: None,
                                started_at: Some(input.now),
                                finished_at: Some(input.now),
                            })
                            .await?;
                    }
                }
                let updated = self
                    .deps
                    .workflows
                    .update_run(UpdateRunState {
                        run_id: claimed_run.run_id,
                        status: WorkflowRunStatus::Rejected,
                        paused_node_id: None,
                        summary: scrub_secrets(&format!(
                            "Ditolak pada node '{paused_node_id}'{}",
                            clean_note
                                .as_deref()
                                .map(|n| format!(": {n}"))
                                .unwrap_or_default()
                        )),
                        error_code: Some("REJECTED_BY_ADMIN".to_string()),
                        finished_at: Some(input.now),
                        now: input.now,
                    })
                    .await?;
                let node_runs = self
                    .deps
                    .workflows
                    .list_node_runs(claimed_run.run_id)
                    .await?;
                Ok(WorkflowRunDetail {
                    run: updated,
                    node_runs,
                })
            }
        }
    }

    /// Idempotently creates a `blocked_failed` (`dead_letter`) Kanban card when a durable job
    /// exhausts retries in `triage-automation`.
    pub async fn escalate_dead_letter_job(
        &self,
        job_id: Uuid,
        job_kind_label: &str,
        error_code: &str,
        now: DateTime<Utc>,
    ) -> Result<(), TriageError> {
        let _ = self
            .deps
            .kanban
            .create_card(CreateKanbanCardInput {
                title: format!("Dead-Letter Job: {job_kind_label}"),
                description: format!(
                    "Durable job {job_id} ({job_kind_label}) gagal permanen dengan kode error {error_code}. Periksa /admin/jobs dan lakukan Requeue setelah akar masalah diperbaiki."
                ),
                column_status: KanbanColumn::BlockedFailed,
                position: 0,
                priority: KanbanPriority::Urgent,
                card_kind: KanbanCardKind::DeadLetter,
                workflow_id: None,
                workflow_run_id: None,
                workflow_node_id: None,
                linked_gap_id: None,
                linked_job_id: Some(job_id),
                assignee_user_id: None,
                actor_user_id: None,
                request_id: None,
                now,
            })
            .await?;
        Ok(())
    }
}

#[async_trait]
impl WorkflowResumer for WorkflowService {
    async fn resume_from_kanban(&self, req: KanbanResumeRequest) -> Result<(), TriageError> {
        let _ = self
            .resume_run(ResumeWorkflowRunInput {
                run_id: req.run_id,
                expected_node_id: req.expected_node_id,
                decision: req.decision,
                review_note: req.review_note,
                actor_user_id: req.actor_user_id,
                request_id: req.request_id,
                now: req.now,
            })
            .await?;
        Ok(())
    }
}
