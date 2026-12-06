//! In-memory Workflow repository for offline unit & API tests (`F15`).

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use tokio::sync::Mutex;
use uuid::Uuid;

use crate::db::PageCursor;
use crate::error::{TriageError, TriageErrorCode};
use crate::kanban::WorkflowResumeDecision;
use crate::workflows::{
    clamp_workflow_limit, UpdateRunState, UpdateWorkflowRow, WorkflowFilter, WorkflowNodeKind,
    WorkflowNodeRunRecord, WorkflowPage, WorkflowRecord, WorkflowRepository, WorkflowRunFilter,
    WorkflowRunPage, WorkflowRunRecord, WorkflowRunStatus,
};

#[derive(Debug, Default)]
struct Store {
    workflows: Vec<WorkflowRecord>,
    runs: Vec<WorkflowRunRecord>,
    node_runs: Vec<WorkflowNodeRunRecord>,
}

#[derive(Debug, Default)]
pub struct InMemoryWorkflowRepository {
    store: Mutex<Store>,
}

impl InMemoryWorkflowRepository {
    pub fn new() -> Self {
        Self::default()
    }
}

#[async_trait]
impl WorkflowRepository for InMemoryWorkflowRepository {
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

    async fn create_run(
        &self,
        record: WorkflowRunRecord,
    ) -> Result<WorkflowRunRecord, TriageError> {
        let mut guard = self.store.lock().await;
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

    async fn update_run(&self, patch: UpdateRunState) -> Result<WorkflowRunRecord, TriageError> {
        let mut guard = self.store.lock().await;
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
    ) -> Result<WorkflowNodeRunRecord, TriageError> {
        let mut guard = self.store.lock().await;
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
