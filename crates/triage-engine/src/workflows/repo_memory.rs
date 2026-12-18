//! In-memory Workflow repository for offline unit & API tests (`F15`).

use super::{conflict, Approval, WorkflowWriteFence};
use crate::jobs::{DurableJobRepository, InMemoryDurableJobRepository};
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use std::sync::Arc;
use tokio::sync::Mutex;
use uuid::Uuid;

use crate::db::PageCursor;
use crate::error::{TriageError, TriageErrorCode};
use crate::kanban::WorkflowResumeDecision;
use crate::workflows::{
    clamp_workflow_limit, UpdateRunState, UpdateWorkflowRow, WorkflowFilter, WorkflowNodeKind,
    WorkflowNodeRunRecord, WorkflowNodeStatus, WorkflowPage, WorkflowRecord, WorkflowRepository,
    WorkflowRunFilter, WorkflowRunPage, WorkflowRunRecord, WorkflowRunStatus,
};

#[derive(Debug, Default)]
struct Store {
    decisions: std::collections::HashMap<(Uuid, String), (String, WorkflowResumeDecision)>,
    bindings: std::collections::HashMap<Uuid, (Uuid, String)>,
    workflows: Vec<WorkflowRecord>,
    runs: Vec<WorkflowRunRecord>,
    node_runs: Vec<WorkflowNodeRunRecord>,
}

#[derive(Debug, Default)]
pub struct InMemoryWorkflowRepository {
    store: Mutex<Store>,
    jobs: Arc<InMemoryDurableJobRepository>,
}

impl InMemoryWorkflowRepository {
    pub fn new() -> Self {
        Self::default()
    }
}

impl Store {
    fn owns(&self, id: Uuid, f: &WorkflowWriteFence) -> bool {
        self.runs.iter().any(|r| {
            r.run_id == id
                && r.status == WorkflowRunStatus::Running
                && match f.expected_continuation_id {
                    None => {
                        r.durable_job_id == Some(f.job_id)
                            && !self.decisions.keys().any(|(rid, _)| *rid == id)
                    }
                    Some(c) => self.bindings.get(&id).is_some_and(|(active, node)| {
                        *active == c && Some(node) == f.gate_node_id.as_ref()
                    }),
                }
        })
    }
}
#[async_trait]
impl WorkflowRepository for InMemoryWorkflowRepository {
    fn jobs(&self) -> Arc<dyn DurableJobRepository> {
        self.jobs.clone()
    }
    async fn find_trigger_run(&self, id: Uuid) -> Result<Option<WorkflowRunRecord>, TriageError> {
        Ok(self
            .store
            .lock()
            .await
            .runs
            .iter()
            .find(|r| r.durable_job_id == Some(id))
            .cloned())
    }
    async fn owns_run(&self, id: Uuid, f: &WorkflowWriteFence) -> Result<bool, TriageError> {
        Ok(self.store.lock().await.owns(id, f))
    }
    async fn commit_approval(
        &self,
        a: Approval,
        board: &crate::kanban::KanbanService,
        audit: &dyn crate::audit::AuditSink,
    ) -> Result<(), TriageError> {
        let mut store = self.store.lock().await;
        let id = a.input.run_id;
        let key = (id, a.node.clone());
        if let Some((k, d)) = store.decisions.get(&key) {
            return if k == &a.key && *d == a.input.decision {
                Ok(())
            } else {
                Err(conflict())
            };
        }
        let run = store
            .runs
            .iter_mut()
            .find(|r| r.run_id == id)
            .ok_or_else(conflict)?;
        if a.replay_only
            || run.status != WorkflowRunStatus::WaitingApproval
            || run.paused_node_id.as_ref() != Some(&a.node)
        {
            return Err(conflict());
        }
        if let Some(card) = board
            .repository()
            .find_by_workflow_node(id, &a.node)
            .await?
        {
            board
                .repository()
                .move_column(
                    card.card_id,
                    a.target,
                    None,
                    a.input.review_note,
                    a.input.now,
                )
                .await?;
        }
        audit.append(a.event).await?;
        if let Some(job) = a.job {
            self.jobs.enqueue(job).await?;
        }
        run.paused_node_id = None;
        run.updated_at = a.input.now;
        if let Some(c) = a.continuation {
            run.status = WorkflowRunStatus::Running;
            store.bindings.insert(id, (c, a.node));
        } else {
            run.status = WorkflowRunStatus::Rejected;
            run.error_code = Some("REJECTED_BY_ADMIN".into());
            run.finished_at = Some(a.input.now);
            run.summary = format!("Ditolak pada node '{}'", a.node);
        }
        store.decisions.insert(key, (a.key, a.input.decision));
        for n in a.checkpoints {
            if n.status == WorkflowNodeStatus::Skipped
                && store.node_runs.iter().any(|old| {
                    old.run_id == id
                        && old.node_id == n.node_id
                        && old.status != WorkflowNodeStatus::Pending
                })
            {
                continue;
            }
            store
                .node_runs
                .retain(|old| old.run_id != id || old.node_id != n.node_id);
            store.node_runs.push(n);
        }
        Ok(())
    }
    async fn create_workflow(&self, record: WorkflowRecord) -> Result<WorkflowRecord, TriageError> {
        let mut guard = self.store.lock().await;
        guard.workflows.push(record.clone());
        Ok(record)
    }

    async fn find_workflow(
        &self,
        workflow_id: Uuid,
    ) -> Result<Option<WorkflowRecord>, TriageError> {
        let guard = self.store.lock().await;
        Ok(guard
            .workflows
            .iter()
            .find(|w| w.workflow_id == workflow_id)
            .cloned())
    }

    async fn list_workflows(&self, filter: WorkflowFilter) -> Result<WorkflowPage, TriageError> {
        let limit = clamp_workflow_limit(filter.limit) as usize;
        let guard = self.store.lock().await;
        let mut rows: Vec<WorkflowRecord> = guard
            .workflows
            .iter()
            .filter(|w| filter.include_archived || w.archived_at.is_none())
            .filter(|w| {
                filter.cursor.as_ref().is_none_or(|cur| {
                    (w.updated_at.timestamp_micros(), w.workflow_id.to_string())
                        < (cur.timestamp_micros, cur.id.clone())
                })
            })
            .cloned()
            .collect();
        rows.sort_by(|a, b| {
            b.updated_at
                .cmp(&a.updated_at)
                .then_with(|| b.workflow_id.cmp(&a.workflow_id))
        });
        let has_more = rows.len() > limit;
        rows.truncate(limit);
        let next_cursor = if has_more {
            rows.last()
                .map(|w| PageCursor::new(w.updated_at, w.workflow_id.to_string()).encode())
        } else {
            None
        };
        Ok(WorkflowPage {
            items: rows,
            next_cursor,
        })
    }

    async fn list_active_scheduled_workflows(&self) -> Result<Vec<WorkflowRecord>, TriageError> {
        let guard = self.store.lock().await;
        Ok(guard
            .workflows
            .iter()
            .filter(|w| {
                w.archived_at.is_none()
                    && w.is_active
                    && w.trigger_kind == WorkflowNodeKind::ScheduleTrigger
            })
            .cloned()
            .collect())
    }

    async fn update_workflow(
        &self,
        patch: UpdateWorkflowRow,
    ) -> Result<WorkflowRecord, TriageError> {
        let mut guard = self.store.lock().await;
        let Some(wf) = guard
            .workflows
            .iter_mut()
            .find(|w| w.workflow_id == patch.workflow_id)
        else {
            return Err(TriageError::new(
                TriageErrorCode::WorkflowNotFound,
                "workflow not found",
            ));
        };
        if wf.archived_at.is_some() {
            return Err(TriageError::new(
                TriageErrorCode::ReviewConflict,
                "cannot update an archived workflow",
            ));
        }
        if wf.version != patch.expected_version {
            return Err(TriageError::new(
                TriageErrorCode::ReviewConflict,
                format!(
                    "workflow version conflict: expected {}, current {}",
                    patch.expected_version, wf.version
                ),
            ));
        }
        wf.name = patch.name;
        wf.description = patch.description;
        wf.is_active = patch.is_active;
        wf.trigger_kind = patch.trigger_kind;
        wf.schedule_interval_secs = patch.schedule_interval_secs;
        wf.graph = patch.graph;
        wf.version += 1;
        wf.updated_by = Some(patch.updated_by);
        wf.updated_at = patch.now;
        Ok(wf.clone())
    }

    async fn archive_workflow(
        &self,
        workflow_id: Uuid,
        actor_user_id: Uuid,
        now: DateTime<Utc>,
    ) -> Result<Option<WorkflowRecord>, TriageError> {
        let mut guard = self.store.lock().await;
        let Some(wf) = guard
            .workflows
            .iter_mut()
            .find(|w| w.workflow_id == workflow_id)
        else {
            return Ok(None);
        };
        wf.is_active = false;
        wf.archived_at = Some(now);
        wf.updated_by = Some(actor_user_id);
        wf.updated_at = now;
        Ok(Some(wf.clone()))
    }

    async fn create_run_fenced(
        &self,
        record: WorkflowRunRecord,
        _fence: Option<&WorkflowWriteFence>,
    ) -> Result<WorkflowRunRecord, TriageError> {
        let mut guard = self.store.lock().await;
        if let Some(id) = record.durable_job_id {
            if let Some(run) = guard.runs.iter().find(|r| r.durable_job_id == Some(id)) {
                return Ok(run.clone());
            }
        }
        guard.runs.push(record.clone());
        Ok(record)
    }

    async fn find_run(&self, run_id: Uuid) -> Result<Option<WorkflowRunRecord>, TriageError> {
        let guard = self.store.lock().await;
        Ok(guard.runs.iter().find(|r| r.run_id == run_id).cloned())
    }

    async fn list_runs(&self, filter: WorkflowRunFilter) -> Result<WorkflowRunPage, TriageError> {
        let limit = clamp_workflow_limit(filter.limit) as usize;
        let guard = self.store.lock().await;
        let mut rows: Vec<WorkflowRunRecord> = guard
            .runs
            .iter()
            .filter(|r| filter.workflow_id.is_none_or(|wid| r.workflow_id == wid))
            .filter(|r| filter.status.is_none_or(|st| r.status == st))
            .filter(|r| {
                filter.cursor.as_ref().is_none_or(|cur| {
                    (r.created_at.timestamp_micros(), r.run_id.to_string())
                        < (cur.timestamp_micros, cur.id.clone())
                })
            })
            .cloned()
            .collect();
        rows.sort_by(|a, b| {
            b.created_at
                .cmp(&a.created_at)
                .then_with(|| b.run_id.cmp(&a.run_id))
        });
        let has_more = rows.len() > limit;
        rows.truncate(limit);
        let next_cursor = if has_more {
            rows.last()
                .map(|r| PageCursor::new(r.created_at, r.run_id.to_string()).encode())
        } else {
            None
        };
        Ok(WorkflowRunPage {
            items: rows,
            next_cursor,
        })
    }

    async fn update_run(
        &self,
        patch: UpdateRunState,
        fence: Option<&WorkflowWriteFence>,
    ) -> Result<WorkflowRunRecord, TriageError> {
        let mut guard = self.store.lock().await;
        if fence.is_some_and(|f| !guard.owns(patch.run_id, f)) {
            return Err(conflict().with_details(serde_json::json!({"superseded":true})));
        }
        if patch.status != WorkflowRunStatus::Running {
            guard.bindings.remove(&patch.run_id);
        }
        let Some(run) = guard.runs.iter_mut().find(|r| r.run_id == patch.run_id) else {
            return Err(TriageError::new(
                TriageErrorCode::WorkflowRunNotFound,
                "workflow run not found",
            ));
        };
        run.status = patch.status;
        run.paused_node_id = patch.paused_node_id;
        run.summary = patch.summary;
        run.error_code = patch.error_code;
        run.finished_at = patch.finished_at;
        run.updated_at = patch.now;
        Ok(run.clone())
    }

    async fn claim_waiting_run_for_resume(
        &self,
        run_id: Uuid,
        expected_node_id: Option<&str>,
        decision: WorkflowResumeDecision,
        now: DateTime<Utc>,
    ) -> Result<(WorkflowRunRecord, String), TriageError> {
        let mut guard = self.store.lock().await;
        let Some(run) = guard.runs.iter_mut().find(|r| r.run_id == run_id) else {
            return Err(TriageError::new(
                TriageErrorCode::WorkflowRunNotFound,
                "workflow run not found",
            ));
        };
        if run.status != WorkflowRunStatus::WaitingApproval {
            return Err(TriageError::new(
                TriageErrorCode::ReviewConflict,
                format!(
                    "workflow run is in status '{}', expected 'waiting_approval'",
                    run.status.as_str()
                ),
            ));
        }
        let Some(paused_node) = run.paused_node_id.clone() else {
            return Err(TriageError::new(
                TriageErrorCode::ReviewConflict,
                "workflow run has no paused_node_id",
            ));
        };
        if let Some(expected) = expected_node_id {
            if paused_node != expected {
                return Err(TriageError::new(
                    TriageErrorCode::ReviewConflict,
                    format!(
                        "approval card node '{expected}' does not match paused node '{paused_node}'"
                    ),
                ));
            }
        }
        match decision {
            WorkflowResumeDecision::Approve => {
                run.status = WorkflowRunStatus::Running;
                run.paused_node_id = None;
                run.updated_at = now;
            }
            WorkflowResumeDecision::Reject => {
                run.status = WorkflowRunStatus::Rejected;
                run.paused_node_id = None;
                run.error_code = Some("REJECTED_BY_ADMIN".to_string());
                run.finished_at = Some(now);
                run.updated_at = now;
            }
        }
        Ok((run.clone(), paused_node))
    }

    async fn upsert_node_run(
        &self,
        record: WorkflowNodeRunRecord,
        fence: Option<&WorkflowWriteFence>,
    ) -> Result<WorkflowNodeRunRecord, TriageError> {
        let mut guard = self.store.lock().await;
        if fence.is_some_and(|f| !guard.owns(record.run_id, f)) {
            return Err(conflict().with_details(serde_json::json!({"superseded":true})));
        }
        if let Some(existing) = guard
            .node_runs
            .iter_mut()
            .find(|n| n.run_id == record.run_id && n.node_id == record.node_id)
        {
            existing.status = record.status;
            existing.output_json = record.output_json;
            existing.error_code = record.error_code;
            existing.started_at = record.started_at.or(existing.started_at);
            existing.finished_at = record.finished_at;
            return Ok(existing.clone());
        }
        guard.node_runs.push(record.clone());
        Ok(record)
    }

    async fn list_node_runs(
        &self,
        run_id: Uuid,
    ) -> Result<Vec<WorkflowNodeRunRecord>, TriageError> {
        let guard = self.store.lock().await;
        let mut rows: Vec<WorkflowNodeRunRecord> = guard
            .node_runs
            .iter()
            .filter(|n| n.run_id == run_id)
            .cloned()
            .collect();
        rows.sort_by(|a, b| a.node_id.cmp(&b.node_id));
        Ok(rows)
    }
}
