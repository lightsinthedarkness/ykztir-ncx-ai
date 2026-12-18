//! Workflow management, trigger, atomic approval resume & dead-letter Kanban escalation (`F15`).

use std::sync::Arc;

use super::{conflict, Approval, WorkflowWriteFence};
use crate::jobs::{
    DurableJobKind, DurableJobRecord, DurableJobRepository, EnqueueJobInput,
    DEFAULT_JOB_LEASE_SECS, DEFAULT_JOB_MAX_ATTEMPTS,
};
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
    UpdateWorkflowRow, WorkflowFilter, WorkflowNodeKind, WorkflowNodeRunRecord, WorkflowNodeStatus,
    WorkflowPage, WorkflowRecord, WorkflowRepository, WorkflowRunDetail, WorkflowRunFilter,
    WorkflowRunPage, WorkflowRunRecord, WorkflowRunStatus, WorkflowTriggerSource,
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
    pub approval_idempotency_key: Option<String>,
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
                jobs: workflows.jobs(),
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

    pub fn jobs(&self) -> Arc<dyn DurableJobRepository> {
        self.deps.jobs.clone()
    }

    pub async fn execute_job(
        &self,
        job: &DurableJobRecord,
        worker: &str,
    ) -> Result<WorkflowRunDetail, TriageError> {
        let fence = WorkflowWriteFence::from_job(job, worker)?;
        let parse = |key: &str| {
            job.payload[key]
                .as_str()
                .and_then(|s| Uuid::parse_str(s).ok())
                .ok_or_else(|| {
                    TriageError::new(
                        TriageErrorCode::InvalidArgument,
                        "missing or invalid workflow job UUID",
                    )
                })
        };
        let workflow_id = parse("workflow_id")?;
        let renew = || async {
            if self
                .deps
                .jobs
                .renew_lease(
                    job.job_id,
                    worker,
                    job.attempts,
                    DEFAULT_JOB_LEASE_SECS,
                    Utc::now(),
                )
                .await?
            {
                Ok(())
            } else {
                Err(conflict())
            }
        };
        renew().await?;
        let heartbeat = async {
            loop {
                tokio::time::sleep(std::time::Duration::from_secs(
                    DEFAULT_JOB_LEASE_SECS as u64 / 3,
                ))
                .await;
                renew().await?;
            }
        };
        let dispatch = async {
            if fence.expected_continuation_id.is_some() {
                self.continue_resumed_run(parse("run_id")?, workflow_id, fence)
                    .await
            } else {
                self.trigger_or_resume_for_job(
                    TriggerWorkflowRunInput {
                        workflow_id,
                        trigger_source: WorkflowTriggerSource::ScheduledDaemon,
                        triggered_by: None,
                        durable_job_id: Some(job.job_id),
                        request_id: None,
                        now: Utc::now(),
                    },
                    fence,
                )
                .await
            }
        };
        tokio::select! {
            biased;
            result = heartbeat => result,
            result = dispatch => result,
        }
    }

    async fn trigger_or_resume_for_job(
        &self,
        input: TriggerWorkflowRunInput,
        fence: WorkflowWriteFence,
    ) -> Result<WorkflowRunDetail, TriageError> {
        if let Some(run) = self.deps.workflows.find_trigger_run(fence.job_id).await? {
            return self.drive(run, Some(fence), None).await;
        }
        self.start_run(input, Some(fence)).await
    }

    async fn continue_resumed_run(
        &self,
        id: Uuid,
        workflow_id: Uuid,
        fence: WorkflowWriteFence,
    ) -> Result<WorkflowRunDetail, TriageError> {
        let run = self
            .deps
            .workflows
            .find_run(id)
            .await?
            .ok_or_else(conflict)?;
        if run.workflow_id != workflow_id {
            return Err(conflict());
        }
        self.drive(run, Some(fence), None).await
    }

    async fn drive(
        &self,
        run: WorkflowRunRecord,
        fence: Option<WorkflowWriteFence>,
        request_id: Option<String>,
    ) -> Result<WorkflowRunDetail, TriageError> {
        let id = run.run_id;
        if let Some(f) = &fence {
            if !self.deps.workflows.owns_run(id, f).await? {
                return self.get_run_detail(id).await;
            }
        }
        let ctx = RunExecutionContext {
            actor_user_id: run.triggered_by,
            request_id,
            now: Utc::now(),
            fence: fence.clone(),
        };
        let result = execute_run(&self.deps, run, ctx).await;
        if let (Some(f), Err(e)) = (&fence, &result) {
            if e.details.as_ref().is_some_and(|d| d["superseded"] == true)
                && !self.deps.workflows.owns_run(id, f).await?
            {
                return self.get_run_detail(id).await;
            }
        }
        result
    }

    pub async fn trigger_run(
        &self,
        input: TriggerWorkflowRunInput,
    ) -> Result<WorkflowRunDetail, TriageError> {
        if input.durable_job_id.is_some() {
            return Err(conflict());
        }
        self.start_run(input, None).await
    }
    async fn start_run(
        &self,
        input: TriggerWorkflowRunInput,
        fence: Option<WorkflowWriteFence>,
    ) -> Result<WorkflowRunDetail, TriageError> {
        let workflow = self.get_workflow(input.workflow_id).await?;
        if workflow.archived_at.is_some() {
            return Err(TriageError::new(
                TriageErrorCode::ReviewConflict,
                "cannot run an archived workflow",
            ));
        }
        let run_id = Uuid::new_v4();
        let run = self
            .deps
            .workflows
            .create_run_fenced(
                WorkflowRunRecord {
                    run_id,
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
                },
                fence.as_ref(),
            )
            .await?;
        if run.run_id != run_id {
            return self.drive(run, fence, input.request_id).await;
        }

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

        self.drive(run, fence, input.request_id).await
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
        self.decide(input, false).await
    }

    async fn decide(
        &self,
        mut input: ResumeWorkflowRunInput,
        replay_only: bool,
    ) -> Result<WorkflowRunDetail, TriageError> {
        let id = input.run_id;
        let node = input
            .expected_node_id
            .as_deref()
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .ok_or_else(|| {
                TriageError::new(
                    TriageErrorCode::InvalidArgument,
                    "expected_node_id required",
                )
            })?
            .to_owned();
        let key = match input.approval_idempotency_key.as_deref().map(str::trim) {
            Some(k) if k.is_empty() || k.chars().count() > 128 || scrub_secrets(k) != k => {
                return Err(TriageError::new(
                    TriageErrorCode::InvalidArgument,
                    "invalid approval idempotency key",
                ))
            }
            Some(k) => k.to_owned(),
            None => format!("api-auto:{}", Uuid::new_v4()),
        };
        input.review_note = input
            .review_note
            .map(|s| scrub_and_bound_text(&s, MAX_KANBAN_REVIEW_NOTE_CHARS))
            .filter(|s| !s.is_empty());
        let run = self.deps.workflows.find_run(id).await?.ok_or_else(|| {
            TriageError::new(
                TriageErrorCode::WorkflowRunNotFound,
                "workflow run not found",
            )
        })?;
        let wf = run.workflow_id;
        let approve = input.decision == WorkflowResumeDecision::Approve;
        let continuation = approve.then(Uuid::new_v4);
        let job = continuation.map(|continuation_id| EnqueueJobInput {
            job_kind: DurableJobKind::WorkflowRun,
            idempotency_key: format!("wf-resume:{id}:{node}"),
            payload: json!({
                "mode": "resume",
                "run_id": id,
                "workflow_id": wf,
                "gate_node_id": node,
                "continuation_id": continuation_id,
                "approval_idempotency_key": key,
            }),
            priority: 0,
            max_attempts: DEFAULT_JOB_MAX_ATTEMPTS,
            run_after: input.now,
            now: input.now,
        });
        let target = if approve {
            KanbanColumn::Done
        } else {
            KanbanColumn::BlockedFailed
        };
        let mut event = AuditEvent::new(
            AuditEventKind::WorkflowRunResumed,
            Some(input.actor_user_id),
            json!({"workflow_id":wf,"run_id":id,"paused_node_id":node,"decision":input.decision.as_str()}),
        );
        if let Some(req) = &input.request_id {
            event = event.with_request_id(scrub_secrets(req));
        }
        let mut checkpoints = vec![WorkflowNodeRunRecord {
            node_run_id: Uuid::new_v4(),
            run_id: id,
            node_id: node.clone(),
            node_kind: WorkflowNodeKind::HumanApprovalGate,
            status: if approve {
                WorkflowNodeStatus::Completed
            } else {
                WorkflowNodeStatus::Failed
            },
            output_json: if approve {
                json!({"decision":"approved","approved_by":input.actor_user_id,"review_note":input.review_note,"summary":"Disetujui oleh admin SOP"})
            } else {
                json!({"decision":"rejected","rejected_by":input.actor_user_id,"review_note":input.review_note,"summary":"Ditolak oleh admin SOP"})
            },
            error_code: (!approve).then(|| "REJECTED_BY_ADMIN".into()),
            started_at: Some(input.now),
            finished_at: Some(input.now),
        }];
        if !approve {
            // The snapshot is immutable. Only the repository can decide which
            // skip candidates are still missing or pending under the run lock.
            for n in &run.graph_snapshot.nodes {
                if n.id != node {
                    checkpoints.push(WorkflowNodeRunRecord {
                        node_run_id: Uuid::new_v4(),
                        run_id: id,
                        node_id: n.id.clone(),
                        node_kind: n.kind,
                        status: WorkflowNodeStatus::Skipped,
                        output_json: json!({"skipped":true,"reason":"upstream_rejected"}),
                        error_code: None,
                        started_at: Some(input.now),
                        finished_at: Some(input.now),
                    });
                }
            }
        }
        self.deps
            .workflows
            .commit_approval(
                Approval {
                    input,
                    node,
                    key,
                    continuation,
                    job,
                    event,
                    checkpoints,
                    target,
                    replay_only,
                },
                &self.deps.kanban,
                self.audit.as_ref(),
            )
            .await?;
        self.get_run_detail(id).await
    }

    pub async fn redrive_dead_letters(&self) -> Result<(), TriageError> {
        for job in self.deps.jobs.pending_escalations().await? {
            let now = Utc::now();
            match self
                .escalate_dead_letter_job(
                    job.job_id,
                    job.job_kind.as_str(),
                    job.last_error_code.as_deref().unwrap_or("UNKNOWN_ERROR"),
                    now,
                )
                .await
            {
                Ok(()) => self.deps.jobs.mark_escalated(job.job_id, now).await?,
                Err(err) => {
                    tracing::warn!(job_id=%job.job_id,code=err.code.as_str(),"dead_letter_escalation_pending")
                }
            }
        }
        Ok(())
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
        let node = req.expected_node_id.as_deref().ok_or_else(conflict)?;
        let card = self
            .deps
            .kanban
            .repository()
            .find_by_workflow_node(req.run_id, node)
            .await?
            .ok_or_else(conflict)?;
        let replay_only = card.column_status != KanbanColumn::AwaitingApproval;
        let key = format!(
            "kanban-approval:{}:{}:{}",
            card.card_id,
            node,
            req.decision.as_str()
        );
        self.decide(
            ResumeWorkflowRunInput {
                approval_idempotency_key: Some(key),
                run_id: req.run_id,
                expected_node_id: req.expected_node_id,
                decision: req.decision,
                review_note: req.review_note,
                actor_user_id: req.actor_user_id,
                request_id: req.request_id,
                now: req.now,
            },
            replay_only,
        )
        .await?;
        Ok(())
    }
}
