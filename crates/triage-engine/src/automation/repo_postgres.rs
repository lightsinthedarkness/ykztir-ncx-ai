//! PostgreSQL `sqlx` adapter for [`AutomationRepository`] with `SELECT ... FOR UPDATE`
//! locking on human approval decisions.

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use sqlx::{PgPool, Postgres, QueryBuilder, Row};
use uuid::Uuid;

use crate::automation::{
    ApprovalDecision, ApprovalStatus, AutomationApprovalFilter, AutomationApprovalPage,
    AutomationApprovalRecord, AutomationRepository, AutomationRunFilter, AutomationRunPage,
    AutomationRunRecord, AutomationRunStatus, AutomationWorkflowKind, TriggerSource,
};
use crate::db::{clamp_limit, map_db_error, PageCursor};
use crate::error::{TriageError, TriageErrorCode};

#[derive(Debug, Clone)]
pub struct SqlxAutomationRepository {
    pool: PgPool,
}

impl SqlxAutomationRepository {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    fn decode_run(row: &sqlx::postgres::PgRow) -> Result<AutomationRunRecord, TriageError> {
        let kind_raw: String = row
            .try_get("workflow_kind")
            .map_err(|e| map_db_error("decode workflow_kind", e))?;
        let src_raw: String = row
            .try_get("trigger_source")
            .map_err(|e| map_db_error("decode trigger_source", e))?;
        let status_raw: String = row
            .try_get("status")
            .map_err(|e| map_db_error("decode status", e))?;
        Ok(AutomationRunRecord {
            run_id: row
                .try_get("run_id")
                .map_err(|e| map_db_error("decode run_id", e))?,
            workflow_kind: AutomationWorkflowKind::parse_str(&kind_raw)?,
            trigger_source: TriggerSource::parse_str(&src_raw)?,
            triggered_by: row
                .try_get("triggered_by")
                .map_err(|e| map_db_error("decode triggered_by", e))?,
            status: AutomationRunStatus::parse_str(&status_raw)?,
            items_scanned: row
                .try_get("items_scanned")
                .map_err(|e| map_db_error("decode items_scanned", e))?,
            findings_count: row
                .try_get("findings_count")
                .map_err(|e| map_db_error("decode findings_count", e))?,
            summary: row
                .try_get("summary")
                .map_err(|e| map_db_error("decode summary", e))?,
            started_at: row
                .try_get("started_at")
                .map_err(|e| map_db_error("decode started_at", e))?,
            finished_at: row
                .try_get("finished_at")
                .map_err(|e| map_db_error("decode finished_at", e))?,
        })
    }

    fn decode_approval(
        row: &sqlx::postgres::PgRow,
    ) -> Result<AutomationApprovalRecord, TriageError> {
        let kind_raw: String = row
            .try_get("workflow_kind")
            .map_err(|e| map_db_error("decode workflow_kind", e))?;
        let status_raw: String = row
            .try_get("status")
            .map_err(|e| map_db_error("decode status", e))?;
        Ok(AutomationApprovalRecord {
            approval_id: row
                .try_get("approval_id")
                .map_err(|e| map_db_error("decode approval_id", e))?,
            run_id: row
                .try_get("run_id")
                .map_err(|e| map_db_error("decode run_id", e))?,
            workflow_kind: AutomationWorkflowKind::parse_str(&kind_raw)?,
            title: row
                .try_get("title")
                .map_err(|e| map_db_error("decode title", e))?,
            draft_markdown: row
                .try_get("draft_markdown")
                .map_err(|e| map_db_error("decode draft_markdown", e))?,
            draft_sha256: row
                .try_get("draft_sha256")
                .map_err(|e| map_db_error("decode draft_sha256", e))?,
            status: ApprovalStatus::parse_str(&status_raw)?,
            reviewed_by: row
                .try_get("reviewed_by")
                .map_err(|e| map_db_error("decode reviewed_by", e))?,
            review_note: row
                .try_get("review_note")
                .map_err(|e| map_db_error("decode review_note", e))?,
            reviewed_at: row
                .try_get("reviewed_at")
                .map_err(|e| map_db_error("decode reviewed_at", e))?,
            created_at: row
                .try_get("created_at")
                .map_err(|e| map_db_error("decode created_at", e))?,
        })
    }
}

#[async_trait]
impl AutomationRepository for SqlxAutomationRepository {
    async fn create_run(&self, run: AutomationRunRecord) -> Result<(), TriageError> {
        sqlx::query(
            "INSERT INTO automation_runs (
                 run_id, workflow_kind, trigger_source, triggered_by, status,
                 items_scanned, findings_count, summary, started_at, finished_at
             ) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)",
        )
        .bind(run.run_id)
        .bind(run.workflow_kind.as_str())
        .bind(run.trigger_source.as_str())
        .bind(run.triggered_by)
        .bind(run.status.as_str())
        .bind(run.items_scanned)
        .bind(run.findings_count)
        .bind(&run.summary)
        .bind(run.started_at)
        .bind(run.finished_at)
        .execute(&self.pool)
        .await
        .map_err(|e| map_db_error("insert automation_run", e))?;
        Ok(())
    }

    async fn finish_run(&self, run: AutomationRunRecord) -> Result<(), TriageError> {
        sqlx::query(
            "UPDATE automation_runs
             SET status = $2,
                 items_scanned = $3,
                 findings_count = $4,
                 summary = $5,
                 finished_at = $6
             WHERE run_id = $1",
        )
        .bind(run.run_id)
        .bind(run.status.as_str())
        .bind(run.items_scanned)
        .bind(run.findings_count)
        .bind(&run.summary)
        .bind(run.finished_at)
        .execute(&self.pool)
        .await
        .map_err(|e| map_db_error("finish automation_run", e))?;
        Ok(())
    }

    async fn list_runs(
        &self,
        filter: AutomationRunFilter,
    ) -> Result<AutomationRunPage, TriageError> {
        let limit = clamp_limit(filter.limit);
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

        let mut qb: QueryBuilder<Postgres> = QueryBuilder::new(
            "SELECT run_id, workflow_kind, trigger_source, triggered_by, status,
                    items_scanned, findings_count, summary, started_at, finished_at
             FROM automation_runs
             WHERE TRUE",
        );
        if let Some(kind) = filter.workflow_kind {
            qb.push(" AND workflow_kind = ");
            qb.push_bind(kind.as_str());
        }
        if let Some((ts, id)) = cursor_tuple {
            qb.push(" AND (started_at, run_id) < (");
            qb.push_bind(ts);
            qb.push(", ");
            qb.push_bind(id);
            qb.push(")");
        }
        qb.push(" ORDER BY started_at DESC, run_id DESC LIMIT ");
        qb.push_bind(limit.saturating_add(1));

        let rows = qb
            .build()
            .fetch_all(&self.pool)
            .await
            .map_err(|e| map_db_error("list automation_runs", e))?;
        let limit_usize = usize::try_from(limit).unwrap_or(20);
        let has_more = rows.len() > limit_usize;
        let mut items = Vec::with_capacity(rows.len().min(limit_usize));
        for row in rows.iter().take(limit_usize) {
            items.push(Self::decode_run(row)?);
        }
        let next_cursor = if has_more {
            items
                .last()
                .map(|last| PageCursor::new(last.started_at, last.run_id.to_string()).encode())
        } else {
            None
        };
        Ok(AutomationRunPage { items, next_cursor })
    }

    async fn create_approval(&self, approval: AutomationApprovalRecord) -> Result<(), TriageError> {
        sqlx::query(
            "INSERT INTO automation_approvals (
                 approval_id, run_id, workflow_kind, title, draft_markdown, draft_sha256,
                 status, reviewed_by, review_note, reviewed_at, created_at
             ) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11)",
        )
        .bind(approval.approval_id)
        .bind(approval.run_id)
        .bind(approval.workflow_kind.as_str())
        .bind(&approval.title)
        .bind(&approval.draft_markdown)
        .bind(&approval.draft_sha256)
        .bind(approval.status.as_str())
        .bind(approval.reviewed_by)
        .bind(&approval.review_note)
        .bind(approval.reviewed_at)
        .bind(approval.created_at)
        .execute(&self.pool)
        .await
        .map_err(|e| map_db_error("insert automation_approval", e))?;
        Ok(())
    }

    async fn get_approval(
        &self,
        approval_id: Uuid,
    ) -> Result<Option<AutomationApprovalRecord>, TriageError> {
        let row = sqlx::query(
            "SELECT approval_id, run_id, workflow_kind, title, draft_markdown, draft_sha256,
                    status, reviewed_by, review_note, reviewed_at, created_at
             FROM automation_approvals
             WHERE approval_id = $1",
        )
        .bind(approval_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(|e| map_db_error("get automation_approval", e))?;
        row.as_ref().map(Self::decode_approval).transpose()
    }

    async fn list_approvals(
        &self,
        filter: AutomationApprovalFilter,
    ) -> Result<AutomationApprovalPage, TriageError> {
        let limit = clamp_limit(filter.limit);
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

        let mut qb: QueryBuilder<Postgres> = QueryBuilder::new(
            "SELECT approval_id, run_id, workflow_kind, title, draft_markdown, draft_sha256,
                    status, reviewed_by, review_note, reviewed_at, created_at
             FROM automation_approvals
             WHERE TRUE",
        );
        if let Some(status) = filter.status {
            qb.push(" AND status = ");
            qb.push_bind(status.as_str());
        }
        if let Some(kind) = filter.workflow_kind {
            qb.push(" AND workflow_kind = ");
            qb.push_bind(kind.as_str());
        }
        if let Some((ts, id)) = cursor_tuple {
            qb.push(" AND (created_at, approval_id) < (");
            qb.push_bind(ts);
            qb.push(", ");
            qb.push_bind(id);
            qb.push(")");
        }
        qb.push(" ORDER BY created_at DESC, approval_id DESC LIMIT ");
        qb.push_bind(limit.saturating_add(1));

        let rows = qb
            .build()
            .fetch_all(&self.pool)
            .await
            .map_err(|e| map_db_error("list automation_approvals", e))?;
        let limit_usize = usize::try_from(limit).unwrap_or(20);
        let has_more = rows.len() > limit_usize;
        let mut items = Vec::with_capacity(rows.len().min(limit_usize));
        for row in rows.iter().take(limit_usize) {
            items.push(Self::decode_approval(row)?);
        }
        let next_cursor = if has_more {
            items
                .last()
                .map(|last| PageCursor::new(last.created_at, last.approval_id.to_string()).encode())
        } else {
            None
        };
        Ok(AutomationApprovalPage { items, next_cursor })
    }

    async fn decide_approval(
        &self,
        approval_id: Uuid,
        decision: ApprovalDecision,
        reviewer_id: Uuid,
        review_note: Option<String>,
        reviewed_at: DateTime<Utc>,
    ) -> Result<AutomationApprovalRecord, TriageError> {
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|e| map_db_error("begin automation approval review tx", e))?;

        let existing = sqlx::query(
            "SELECT status FROM automation_approvals WHERE approval_id = $1 FOR UPDATE",
        )
        .bind(approval_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(|e| map_db_error("lock automation_approval", e))?;

        let Some(row) = existing else {
            return Err(TriageError::new(
                TriageErrorCode::ApprovalNotFound,
                "automation approval item not found",
            ));
        };
        let status_raw: String = row
            .try_get("status")
            .map_err(|e| map_db_error("decode locked approval status", e))?;
        if ApprovalStatus::parse_str(&status_raw)? != ApprovalStatus::Pending {
            return Err(TriageError::new(
                TriageErrorCode::ReviewConflict,
                "automation approval item has already been reviewed",
            ));
        }

        let updated = sqlx::query(
            "UPDATE automation_approvals
             SET status = $2,
                 reviewed_by = $3,
                 review_note = $4,
                 reviewed_at = $5
             WHERE approval_id = $1
             RETURNING approval_id, run_id, workflow_kind, title, draft_markdown, draft_sha256,
                       status, reviewed_by, review_note, reviewed_at, created_at",
        )
        .bind(approval_id)
        .bind(decision.as_status().as_str())
        .bind(reviewer_id)
        .bind(&review_note)
        .bind(reviewed_at)
        .fetch_one(&mut *tx)
        .await
        .map_err(|e| map_db_error("update automation_approval", e))?;

        tx.commit()
            .await
            .map_err(|e| map_db_error("commit automation approval review tx", e))?;
        Self::decode_approval(&updated)
    }
}
