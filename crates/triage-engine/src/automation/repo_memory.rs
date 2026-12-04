//! In-memory fake for [`AutomationRepository`].

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use tokio::sync::Mutex;
use uuid::Uuid;

use crate::automation::{
    ApprovalDecision, ApprovalStatus, AutomationApprovalFilter, AutomationApprovalPage,
    AutomationApprovalRecord, AutomationRepository, AutomationRunFilter, AutomationRunPage,
    AutomationRunRecord,
};
use crate::db::{clamp_limit, PageCursor};
use crate::error::{TriageError, TriageErrorCode};

#[derive(Default)]
struct State {
    runs: Vec<AutomationRunRecord>,
    approvals: Vec<AutomationApprovalRecord>,
}

#[derive(Default)]
pub struct InMemoryAutomationRepository {
    state: Mutex<State>,
}

impl InMemoryAutomationRepository {
    pub fn new() -> Self {
        Self::default()
    }
}

#[async_trait]
impl AutomationRepository for InMemoryAutomationRepository {
    async fn create_run(&self, run: AutomationRunRecord) -> Result<(), TriageError> {
        self.state.lock().await.runs.push(run);
        Ok(())
    }

    async fn finish_run(&self, run: AutomationRunRecord) -> Result<(), TriageError> {
        let mut state = self.state.lock().await;
        if let Some(existing) = state.runs.iter_mut().find(|r| r.run_id == run.run_id) {
            *existing = run;
        } else {
            state.runs.push(run);
        }
        Ok(())
    }

    async fn list_runs(
        &self,
        filter: AutomationRunFilter,
    ) -> Result<AutomationRunPage, TriageError> {
        let limit = usize::try_from(clamp_limit(filter.limit)).unwrap_or(20);
        let cursor_tuple = match &filter.cursor {
            Some(c) => Some((
                c.timestamp()?,
                Uuid::parse_str(&c.id).map_err(|_| {
                    TriageError::new(
                        TriageErrorCode::InvalidArgument,
                        "cursor run_id is not a valid UUID",
                    )
                })?,
            )),
            None => None,
        };
        let state = self.state.lock().await;
        let mut rows: Vec<AutomationRunRecord> = state
            .runs
            .iter()
            .filter(|r| filter.workflow_kind.is_none_or(|k| r.workflow_kind == k))
            .cloned()
            .collect();
        rows.sort_by(|a, b| {
            b.started_at
                .cmp(&a.started_at)
                .then_with(|| b.run_id.cmp(&a.run_id))
        });
        if let Some((ts, id)) = cursor_tuple {
            rows.retain(|r| r.started_at < ts || (r.started_at == ts && r.run_id < id));
        }
        let has_more = rows.len() > limit;
        rows.truncate(limit);
        let next_cursor = if has_more {
            rows.last()
                .map(|last| PageCursor::new(last.started_at, last.run_id.to_string()).encode())
        } else {
            None
        };
        Ok(AutomationRunPage {
            items: rows,
            next_cursor,
        })
    }

    async fn create_approval(&self, approval: AutomationApprovalRecord) -> Result<(), TriageError> {
        self.state.lock().await.approvals.push(approval);
        Ok(())
    }

    async fn get_approval(
        &self,
        approval_id: Uuid,
    ) -> Result<Option<AutomationApprovalRecord>, TriageError> {
        let state = self.state.lock().await;
        Ok(state
            .approvals
            .iter()
            .find(|a| a.approval_id == approval_id)
            .cloned())
    }

    async fn list_approvals(
        &self,
        filter: AutomationApprovalFilter,
    ) -> Result<AutomationApprovalPage, TriageError> {
        let limit = usize::try_from(clamp_limit(filter.limit)).unwrap_or(20);
        let cursor_tuple = match &filter.cursor {
            Some(c) => Some((
                c.timestamp()?,
                Uuid::parse_str(&c.id).map_err(|_| {
                    TriageError::new(
                        TriageErrorCode::InvalidArgument,
                        "cursor approval_id is not a valid UUID",
                    )
                })?,
            )),
            None => None,
        };
        let state = self.state.lock().await;
        let mut rows: Vec<AutomationApprovalRecord> = state
            .approvals
            .iter()
            .filter(|a| filter.status.is_none_or(|s| a.status == s))
            .filter(|a| filter.workflow_kind.is_none_or(|k| a.workflow_kind == k))
            .cloned()
            .collect();
        rows.sort_by(|a, b| {
            b.created_at
                .cmp(&a.created_at)
                .then_with(|| b.approval_id.cmp(&a.approval_id))
        });
        if let Some((ts, id)) = cursor_tuple {
            rows.retain(|r| r.created_at < ts || (r.created_at == ts && r.approval_id < id));
        }
        let has_more = rows.len() > limit;
        rows.truncate(limit);
        let next_cursor = if has_more {
            rows.last()
                .map(|last| PageCursor::new(last.created_at, last.approval_id.to_string()).encode())
        } else {
            None
        };
        Ok(AutomationApprovalPage {
            items: rows,
            next_cursor,
        })
    }

    async fn decide_approval(
        &self,
        approval_id: Uuid,
        decision: ApprovalDecision,
        reviewer_id: Uuid,
        review_note: Option<String>,
        reviewed_at: DateTime<Utc>,
    ) -> Result<AutomationApprovalRecord, TriageError> {
        let mut state = self.state.lock().await;
        let Some(item) = state
            .approvals
            .iter_mut()
            .find(|a| a.approval_id == approval_id)
        else {
            return Err(TriageError::new(
                TriageErrorCode::ApprovalNotFound,
                "automation approval item not found",
            ));
        };
        if item.status != ApprovalStatus::Pending {
            return Err(TriageError::new(
                TriageErrorCode::ReviewConflict,
                "automation approval item has already been reviewed",
            ));
        }
        item.status = decision.as_status();
        item.reviewed_by = Some(reviewer_id);
        item.review_note = review_note;
        item.reviewed_at = Some(reviewed_at);
        Ok(item.clone())
    }
}
