//! PostgreSQL (`sqlx 0.9.1`) repository for Visual Workflows & Runs (`F15`).
//!
//! Enforces atomic `SELECT ... FOR UPDATE` on `workflow_runs` during approval resume so
//! concurrent calls cannot double-resume or AB-BA deadlock against `kanban_cards`.

use super::{conflict, Approval, WorkflowWriteFence};
use crate::audit::chain::{
    build_record, genesis_hash, AuditAppend, AUDIT_LOCK_NS, CHAIN_LOCK_NAME,
};
use crate::jobs::SqlxDurableJobRepository;
use async_trait::async_trait;
type Tx<'a> = sqlx::Transaction<'a, Postgres>;
use chrono::{DateTime, Utc};
use sqlx::{PgPool, Postgres, QueryBuilder, Row};
use uuid::Uuid;

use crate::db::{map_db_error, PageCursor};
use crate::error::{TriageError, TriageErrorCode};
use crate::kanban::WorkflowResumeDecision;
use crate::workflows::{
    clamp_workflow_limit, UpdateRunState, UpdateWorkflowRow, WorkflowFilter, WorkflowGraph,
    WorkflowNodeKind, WorkflowNodeRunRecord, WorkflowNodeStatus, WorkflowPage, WorkflowRecord,
    WorkflowRepository, WorkflowRunFilter, WorkflowRunPage, WorkflowRunRecord, WorkflowRunStatus,
    WorkflowTriggerSource,
};

macro_rules! wf_cols {
    () => {
        "workflow_id, name, description, is_active, trigger_kind, \
         schedule_interval_secs, graph_json, version, created_by, updated_by, \
         created_at, updated_at, archived_at"
    };
}

macro_rules! run_cols {
    () => {
        "run_id, workflow_id, workflow_version, graph_snapshot, trigger_source, \
         status, triggered_by, durable_job_id, paused_node_id, summary, error_code, \
         started_at, finished_at, created_at, updated_at"
    };
}

macro_rules! node_run_cols {
    () => {
        "node_run_id, run_id, node_id, node_kind, status, output_json, \
         error_code, started_at, finished_at"
    };
}

#[derive(Debug, Clone)]
pub struct SqlxWorkflowRepository {
    pool: PgPool,
}

impl SqlxWorkflowRepository {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

fn db_err(table: &'static str, err: sqlx::Error) -> TriageError {
    map_db_error(table, err)
}

fn parse_cursor_uuid(cur: &PageCursor) -> Result<(DateTime<Utc>, Uuid), TriageError> {
    let ts = cur.timestamp()?;
    let id = Uuid::parse_str(&cur.id).map_err(|_| {
        TriageError::new(
            TriageErrorCode::InvalidArgument,
            "cursor id must be a valid UUID",
        )
    })?;
    Ok((ts, id))
}

fn parse_node_kind(raw: &str) -> Result<WorkflowNodeKind, TriageError> {
    serde_json::from_value(serde_json::Value::String(raw.to_string())).map_err(|_| {
        TriageError::new(
            TriageErrorCode::Internal,
            format!("unrecognized workflow node kind '{raw}'"),
        )
    })
}

fn row_to_workflow(row: &sqlx::postgres::PgRow) -> Result<WorkflowRecord, TriageError> {
    let trigger_raw: String = row
        .try_get("trigger_kind")
        .map_err(|e| db_err("workflows", e))?;
    let graph_val: serde_json::Value = row
        .try_get("graph_json")
        .map_err(|e| db_err("workflows", e))?;
    let graph: WorkflowGraph = serde_json::from_value(graph_val).map_err(|_| {
        TriageError::new(TriageErrorCode::Internal, "corrupted workflow graph_json")
    })?;
    Ok(WorkflowRecord {
        workflow_id: row
            .try_get("workflow_id")
            .map_err(|e| db_err("workflows", e))?,
        name: row.try_get("name").map_err(|e| db_err("workflows", e))?,
        description: row
            .try_get("description")
            .map_err(|e| db_err("workflows", e))?,
        is_active: row
            .try_get("is_active")
            .map_err(|e| db_err("workflows", e))?,
        trigger_kind: parse_node_kind(&trigger_raw)?,
        schedule_interval_secs: row
            .try_get("schedule_interval_secs")
            .map_err(|e| db_err("workflows", e))?,
        graph,
        version: row.try_get("version").map_err(|e| db_err("workflows", e))?,
        created_by: row
            .try_get("created_by")
            .map_err(|e| db_err("workflows", e))?,
        updated_by: row
            .try_get("updated_by")
            .map_err(|e| db_err("workflows", e))?,
        created_at: row
            .try_get("created_at")
            .map_err(|e| db_err("workflows", e))?,
        updated_at: row
            .try_get("updated_at")
            .map_err(|e| db_err("workflows", e))?,
        archived_at: row
            .try_get("archived_at")
            .map_err(|e| db_err("workflows", e))?,
    })
}

fn row_to_run(row: &sqlx::postgres::PgRow) -> Result<WorkflowRunRecord, TriageError> {
    let trig_raw: String = row
        .try_get("trigger_source")
        .map_err(|e| db_err("workflow_runs", e))?;
    let st_raw: String = row
        .try_get("status")
        .map_err(|e| db_err("workflow_runs", e))?;
    let snap_val: serde_json::Value = row
        .try_get("graph_snapshot")
        .map_err(|e| db_err("workflow_runs", e))?;
    let graph_snapshot: WorkflowGraph = serde_json::from_value(snap_val).map_err(|_| {
        TriageError::new(
            TriageErrorCode::Internal,
            "corrupted workflow graph_snapshot",
        )
    })?;
    Ok(WorkflowRunRecord {
        run_id: row
            .try_get("run_id")
            .map_err(|e| db_err("workflow_runs", e))?,
        workflow_id: row
            .try_get("workflow_id")
            .map_err(|e| db_err("workflow_runs", e))?,
        workflow_version: row
            .try_get("workflow_version")
            .map_err(|e| db_err("workflow_runs", e))?,
        graph_snapshot,
        trigger_source: WorkflowTriggerSource::parse_str(&trig_raw)?,
        status: WorkflowRunStatus::parse_str(&st_raw)?,
        triggered_by: row
            .try_get("triggered_by")
            .map_err(|e| db_err("workflow_runs", e))?,
        durable_job_id: row
            .try_get("durable_job_id")
            .map_err(|e| db_err("workflow_runs", e))?,
        paused_node_id: row
            .try_get("paused_node_id")
            .map_err(|e| db_err("workflow_runs", e))?,
        summary: row
            .try_get("summary")
            .map_err(|e| db_err("workflow_runs", e))?,
        error_code: row
            .try_get("error_code")
            .map_err(|e| db_err("workflow_runs", e))?,
        started_at: row
            .try_get("started_at")
            .map_err(|e| db_err("workflow_runs", e))?,
        finished_at: row
            .try_get("finished_at")
            .map_err(|e| db_err("workflow_runs", e))?,
        created_at: row
            .try_get("created_at")
            .map_err(|e| db_err("workflow_runs", e))?,
        updated_at: row
            .try_get("updated_at")
            .map_err(|e| db_err("workflow_runs", e))?,
    })
}

fn row_to_node_run(row: &sqlx::postgres::PgRow) -> Result<WorkflowNodeRunRecord, TriageError> {
    let kind_raw: String = row
        .try_get("node_kind")
        .map_err(|e| db_err("workflow_node_runs", e))?;
    let st_raw: String = row
        .try_get("status")
        .map_err(|e| db_err("workflow_node_runs", e))?;
    Ok(WorkflowNodeRunRecord {
        node_run_id: row
            .try_get("node_run_id")
            .map_err(|e| db_err("workflow_node_runs", e))?,
        run_id: row
            .try_get("run_id")
            .map_err(|e| db_err("workflow_node_runs", e))?,
        node_id: row
            .try_get("node_id")
            .map_err(|e| db_err("workflow_node_runs", e))?,
        node_kind: parse_node_kind(&kind_raw)?,
        status: WorkflowNodeStatus::parse_str(&st_raw)?,
        output_json: row
            .try_get("output_json")
            .map_err(|e| db_err("workflow_node_runs", e))?,
        error_code: row
            .try_get("error_code")
            .map_err(|e| db_err("workflow_node_runs", e))?,
        started_at: row
            .try_get("started_at")
            .map_err(|e| db_err("workflow_node_runs", e))?,
        finished_at: row
            .try_get("finished_at")
            .map_err(|e| db_err("workflow_node_runs", e))?,
    })
}

#[async_trait]
impl WorkflowRepository for SqlxWorkflowRepository {
    fn jobs(&self) -> std::sync::Arc<dyn crate::jobs::DurableJobRepository> {
        std::sync::Arc::new(SqlxDurableJobRepository::new(self.pool.clone()))
    }
    async fn find_trigger_run(
        &self,
        job_id: Uuid,
    ) -> Result<Option<WorkflowRunRecord>, TriageError> {
        let row = sqlx::query(concat!(
            "SELECT ",
            run_cols!(),
            " FROM workflow_runs WHERE durable_job_id=$1"
        ))
        .bind(job_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(write_err)?;
        row.as_ref().map(row_to_run).transpose()
    }
    async fn owns_run(
        &self,
        run_id: Uuid,
        fence: &WorkflowWriteFence,
    ) -> Result<bool, TriageError> {
        let mut conn = self.pool.acquire().await.map_err(write_err)?;
        owns(&mut conn, run_id, fence).await
    }
    async fn commit_approval(
        &self,
        a: Approval,
        _board: &crate::kanban::KanbanService,
        _audit: &dyn crate::audit::AuditSink,
    ) -> Result<(), TriageError> {
        let mut tx = self.pool.begin().await.map_err(write_err)?;
        let input = &a.input;
        let id = input.run_id;
        let run = sqlx::query(
            "SELECT status,paused_node_id FROM workflow_runs WHERE run_id=$1 FOR UPDATE",
        )
        .bind(id)
        .fetch_one(&mut *tx)
        .await
        .map_err(write_err)?;
        // Read after acquiring the run lock so concurrent approvers see the winning decision.
        let recorded = sqlx::query("SELECT approval_idempotency_key,decision FROM workflow_approval_decisions WHERE run_id=$1 AND node_id=$2")
            .bind(id)
        .bind(&a.node)
        .fetch_optional(&mut *tx)
        .await
        .map_err(write_err)?;
        if let Some(row) = recorded {
            return if row.get::<String, _>("approval_idempotency_key") == a.key
                && row.get::<String, _>("decision") == input.decision.as_str()
            {
                tx.commit().await.map_err(write_err)
            } else {
                Err(conflict())
            };
        }
        if a.replay_only
            || run.get::<String, _>("status") != "waiting_approval"
            || run.get::<Option<String>, _>("paused_node_id").as_ref() != Some(&a.node)
        {
            return Err(conflict());
        }
        // The run lock serializes decisions. Preserve that order for dead-letter
        // requeue even when request clocks tie or arrive out of order.
        sqlx::query("INSERT INTO workflow_approval_decisions(run_id,node_id,approval_idempotency_key,decision,actor_user_id,review_note,decided_at)
            SELECT $1,$2,$3,$4,$5,$6,GREATEST($7, MAX(decided_at) + interval '1 microsecond')
            FROM workflow_approval_decisions WHERE run_id=$1")
        .bind(id)
        .bind(&a.node)
        .bind(&a.key)
        .bind(input.decision.as_str())
            .bind(input.actor_user_id)
        .bind(&input.review_note)
        .bind(input.now)
        .execute(&mut *tx)
        .await
        .map_err(write_err)?;
        sqlx::query("UPDATE workflow_runs SET paused_node_id=NULL,active_continuation_id=$2,
            active_continuation_gate_id=CASE WHEN $2 IS NOT NULL THEN $3 END,
            status=CASE WHEN $2 IS NULL THEN 'rejected' ELSE 'running' END,
            error_code=CASE WHEN $2 IS NULL THEN 'REJECTED_BY_ADMIN' END,
            finished_at=CASE WHEN $2 IS NULL THEN $4 END,updated_at=$4,
            summary=CASE WHEN $2 IS NULL THEN 'Ditolak pada node ' || $3 ELSE summary END WHERE run_id=$1")
            .bind(id)
        .bind(a.continuation)
        .bind(&a.node)
        .bind(input.now)
        .execute(&mut *tx)
        .await
        .map_err(write_err)?;
        for node in a.checkpoints {
            let pending_only = node.status == WorkflowNodeStatus::Skipped;
            write_node(&mut tx, node, pending_only).await?;
        }
        sqlx::query(
            "UPDATE kanban_cards SET column_status=$3,review_note=COALESCE($4, review_note),updated_at=$5
            WHERE workflow_run_id=$1 AND workflow_node_id=$2 AND card_kind='approval'",
        )
        .bind(id)
        .bind(&a.node)
        .bind(a.target.as_str())
        .bind(&input.review_note)
        .bind(input.now)
        .execute(&mut *tx)
        .await
        .map_err(write_err)?;
        append_in_tx(&mut tx, a.event, input.now).await?;
        if let Some(job) = a.job {
            let enqueued = SqlxDurableJobRepository::enqueue_in_tx(&mut tx, job).await?;
            if !enqueued.inserted {
                return Err(conflict());
            }
        }
        tx.commit().await.map_err(write_err)
    }

    async fn create_workflow(&self, record: WorkflowRecord) -> Result<WorkflowRecord, TriageError> {
        let graph_val = serde_json::to_value(&record.graph)
            .map_err(|_| TriageError::new(TriageErrorCode::Internal, "failed to encode graph"))?;
        let row = sqlx::query(concat!(
            "INSERT INTO workflows \
             (workflow_id, name, description, is_active, trigger_kind, schedule_interval_secs, \
              graph_json, version, created_by, updated_by, created_at, updated_at, archived_at) \
             VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13) \
             RETURNING ",
            wf_cols!()
        ))
        .bind(record.workflow_id)
        .bind(&record.name)
        .bind(&record.description)
        .bind(record.is_active)
        .bind(record.trigger_kind.as_str())
        .bind(record.schedule_interval_secs)
        .bind(graph_val)
        .bind(record.version)
        .bind(record.created_by)
        .bind(record.updated_by)
        .bind(record.created_at)
        .bind(record.updated_at)
        .bind(record.archived_at)
        .fetch_one(&self.pool)
        .await
        .map_err(|e| db_err("workflows", e))?;
        row_to_workflow(&row)
    }

    async fn find_workflow(
        &self,
        workflow_id: Uuid,
    ) -> Result<Option<WorkflowRecord>, TriageError> {
        let row = sqlx::query(concat!(
            "SELECT ",
            wf_cols!(),
            " FROM workflows WHERE workflow_id = $1"
        ))
        .bind(workflow_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(|e| db_err("workflows", e))?;
        row.as_ref().map(row_to_workflow).transpose()
    }

    async fn list_workflows(&self, filter: WorkflowFilter) -> Result<WorkflowPage, TriageError> {
        let limit = clamp_workflow_limit(filter.limit);
        let mut qb: QueryBuilder<Postgres> =
            QueryBuilder::new(concat!("SELECT ", wf_cols!(), " FROM workflows WHERE 1=1"));
        if !filter.include_archived {
            qb.push(" AND archived_at IS NULL");
        }
        if let Some(cur) = filter.cursor.as_ref() {
            let (ts, id) = parse_cursor_uuid(cur)?;
            qb.push(" AND (updated_at, workflow_id) < (")
                .push_bind(ts)
                .push(", ")
                .push_bind(id)
                .push(")");
        }
        qb.push(" ORDER BY updated_at DESC, workflow_id DESC LIMIT ")
            .push_bind(i64::from(limit) + 1);
        let rows = qb
            .build()
            .fetch_all(&self.pool)
            .await
            .map_err(|e| db_err("workflows", e))?;
        let has_more = rows.len() > limit as usize;
        let mut items = Vec::with_capacity(rows.len().min(limit as usize));
        for row in rows.iter().take(limit as usize) {
            items.push(row_to_workflow(row)?);
        }
        let next_cursor = if has_more {
            items
                .last()
                .map(|w| PageCursor::new(w.updated_at, w.workflow_id.to_string()).encode())
        } else {
            None
        };
        Ok(WorkflowPage { items, next_cursor })
    }

    async fn list_active_scheduled_workflows(&self) -> Result<Vec<WorkflowRecord>, TriageError> {
        let rows = sqlx::query(concat!(
            "SELECT ",
            wf_cols!(),
            " FROM workflows \
             WHERE archived_at IS NULL AND is_active = TRUE AND trigger_kind = 'schedule_trigger' \
             ORDER BY created_at ASC"
        ))
        .fetch_all(&self.pool)
        .await
        .map_err(|e| db_err("workflows", e))?;
        rows.iter().map(row_to_workflow).collect()
    }

    async fn update_workflow(
        &self,
        patch: UpdateWorkflowRow,
    ) -> Result<WorkflowRecord, TriageError> {
        let graph_val = serde_json::to_value(&patch.graph)
            .map_err(|_| TriageError::new(TriageErrorCode::Internal, "failed to encode graph"))?;
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|e| db_err("workflows", e))?;
        let locked = sqlx::query(
            "SELECT version, archived_at FROM workflows WHERE workflow_id = $1 FOR UPDATE",
        )
        .bind(patch.workflow_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(|e| db_err("workflows", e))?;
        let Some(existing) = locked else {
            return Err(TriageError::new(
                TriageErrorCode::WorkflowNotFound,
                "workflow not found",
            ));
        };
        let archived_at: Option<DateTime<Utc>> = existing
            .try_get("archived_at")
            .map_err(|e| db_err("workflows", e))?;
        if archived_at.is_some() {
            return Err(TriageError::new(
                TriageErrorCode::ReviewConflict,
                "cannot update an archived workflow",
            ));
        }
        let current_ver: i32 = existing
            .try_get("version")
            .map_err(|e| db_err("workflows", e))?;
        if current_ver != patch.expected_version {
            return Err(TriageError::new(
                TriageErrorCode::ReviewConflict,
                format!(
                    "workflow version conflict: expected {}, current {}",
                    patch.expected_version, current_ver
                ),
            ));
        }

        let row = sqlx::query(concat!(
            "UPDATE workflows \
             SET name = $2, description = $3, is_active = $4, trigger_kind = $5, \
                 schedule_interval_secs = $6, graph_json = $7, version = version + 1, \
                 updated_by = $8, updated_at = $9 \
             WHERE workflow_id = $1 \
             RETURNING ",
            wf_cols!()
        ))
        .bind(patch.workflow_id)
        .bind(&patch.name)
        .bind(&patch.description)
        .bind(patch.is_active)
        .bind(patch.trigger_kind.as_str())
        .bind(patch.schedule_interval_secs)
        .bind(graph_val)
        .bind(patch.updated_by)
        .bind(patch.now)
        .fetch_one(&mut *tx)
        .await
        .map_err(|e| db_err("workflows", e))?;
        tx.commit().await.map_err(|e| db_err("workflows", e))?;
        row_to_workflow(&row)
    }

    async fn archive_workflow(
        &self,
        workflow_id: Uuid,
        actor_user_id: Uuid,
        now: DateTime<Utc>,
    ) -> Result<Option<WorkflowRecord>, TriageError> {
        let row = sqlx::query(concat!(
            "UPDATE workflows \
             SET is_active = FALSE, archived_at = $2, updated_by = $3, updated_at = $2 \
             WHERE workflow_id = $1 \
             RETURNING ",
            wf_cols!()
        ))
        .bind(workflow_id)
        .bind(now)
        .bind(actor_user_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(|e| db_err("workflows", e))?;
        row.as_ref().map(row_to_workflow).transpose()
    }

    async fn create_run_fenced(
        &self,
        record: WorkflowRunRecord,
        fence: Option<&WorkflowWriteFence>,
    ) -> Result<WorkflowRunRecord, TriageError> {
        let mut tx = self.pool.begin().await.map_err(write_err)?;
        if let Some(f) = fence {
            if f.expected_continuation_id.is_some() || record.durable_job_id != Some(f.job_id) {
                return Err(conflict());
            }
            lock_lease(&mut tx, f).await?;
        }
        let snap_val = serde_json::to_value(&record.graph_snapshot).map_err(|_| {
            TriageError::new(TriageErrorCode::Internal, "failed to encode snapshot")
        })?;
        let row = sqlx::query(concat!(
            "INSERT INTO workflow_runs \
             (run_id, workflow_id, workflow_version, graph_snapshot, trigger_source, status, \
              triggered_by, durable_job_id, paused_node_id, summary, error_code, \
              started_at, finished_at, created_at, updated_at) \
             VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15) \
             ON CONFLICT (durable_job_id) WHERE durable_job_id IS NOT NULL DO NOTHING \
             RETURNING ",
            run_cols!()
        ))
        .bind(record.run_id)
        .bind(record.workflow_id)
        .bind(record.workflow_version)
        .bind(snap_val)
        .bind(record.trigger_source.as_str())
        .bind(record.status.as_str())
        .bind(record.triggered_by)
        .bind(record.durable_job_id)
        .bind(&record.paused_node_id)
        .bind(&record.summary)
        .bind(&record.error_code)
        .bind(record.started_at)
        .bind(record.finished_at)
        .bind(record.created_at)
        .bind(record.updated_at)
        .fetch_optional(&mut *tx)
        .await
        .map_err(write_err)?;
        finish_write(tx, fence).await?;
        if let Some(row) = row {
            return row_to_run(&row);
        }
        self.find_trigger_run(record.durable_job_id.ok_or_else(conflict)?)
            .await?
            .ok_or_else(conflict)
    }

    async fn find_run(&self, run_id: Uuid) -> Result<Option<WorkflowRunRecord>, TriageError> {
        let row = sqlx::query(concat!(
            "SELECT ",
            run_cols!(),
            " FROM workflow_runs WHERE run_id = $1"
        ))
        .bind(run_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(|e| db_err("workflow_runs", e))?;
        row.as_ref().map(row_to_run).transpose()
    }

    async fn list_runs(&self, filter: WorkflowRunFilter) -> Result<WorkflowRunPage, TriageError> {
        let limit = clamp_workflow_limit(filter.limit);
        let mut qb: QueryBuilder<Postgres> = QueryBuilder::new(concat!(
            "SELECT ",
            run_cols!(),
            " FROM workflow_runs WHERE 1=1"
        ));
        if let Some(wid) = filter.workflow_id {
            qb.push(" AND workflow_id = ").push_bind(wid);
        }
        if let Some(st) = filter.status {
            qb.push(" AND status = ").push_bind(st.as_str());
        }
        if let Some(cur) = filter.cursor.as_ref() {
            let (ts, id) = parse_cursor_uuid(cur)?;
            qb.push(" AND (created_at, run_id) < (")
                .push_bind(ts)
                .push(", ")
                .push_bind(id)
                .push(")");
        }
        qb.push(" ORDER BY created_at DESC, run_id DESC LIMIT ")
            .push_bind(i64::from(limit) + 1);
        let rows = qb
            .build()
            .fetch_all(&self.pool)
            .await
            .map_err(|e| db_err("workflow_runs", e))?;
        let has_more = rows.len() > limit as usize;
        let mut items = Vec::with_capacity(rows.len().min(limit as usize));
        for row in rows.iter().take(limit as usize) {
            items.push(row_to_run(row)?);
        }
        let next_cursor = if has_more {
            items
                .last()
                .map(|r| PageCursor::new(r.created_at, r.run_id.to_string()).encode())
        } else {
            None
        };
        Ok(WorkflowRunPage { items, next_cursor })
    }

    async fn update_run(
        &self,
        patch: UpdateRunState,
        fence: Option<&WorkflowWriteFence>,
    ) -> Result<WorkflowRunRecord, TriageError> {
        let mut tx = self.begin_write(patch.run_id, fence).await?;
        let row = sqlx::query(concat!(
            "UPDATE workflow_runs \
             SET status = $2, paused_node_id = $3, summary = $4, error_code = $5, \
                 finished_at = $6, updated_at = $7,
                 active_continuation_id=CASE WHEN $2='running' THEN active_continuation_id END,
                 active_continuation_gate_id=CASE WHEN $2='running' THEN active_continuation_gate_id END \
             WHERE run_id = $1 \
             RETURNING ",
            run_cols!()
        ))
        .bind(patch.run_id)
        .bind(patch.status.as_str())
        .bind(&patch.paused_node_id)
        .bind(&patch.summary)
        .bind(&patch.error_code)
        .bind(patch.finished_at)
        .bind(patch.now)
        .fetch_optional(&mut *tx)
        .await
        .map_err(|e| db_err("workflow_runs", e))?;
        let Some(r) = row else {
            return Err(TriageError::new(
                TriageErrorCode::WorkflowRunNotFound,
                "workflow run not found",
            ));
        };
        finish_write(tx, fence).await?;
        row_to_run(&r)
    }

    async fn claim_waiting_run_for_resume(
        &self,
        run_id: Uuid,
        expected_node_id: Option<&str>,
        decision: WorkflowResumeDecision,
        now: DateTime<Utc>,
    ) -> Result<(WorkflowRunRecord, String), TriageError> {
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|e| db_err("workflow_runs", e))?;
        let locked = sqlx::query(
            "SELECT status, paused_node_id FROM workflow_runs WHERE run_id = $1 FOR UPDATE",
        )
        .bind(run_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(|e| db_err("workflow_runs", e))?;
        let Some(existing) = locked else {
            return Err(TriageError::new(
                TriageErrorCode::WorkflowRunNotFound,
                "workflow run not found",
            ));
        };
        let status_raw: String = existing
            .try_get("status")
            .map_err(|e| db_err("workflow_runs", e))?;
        if status_raw != WorkflowRunStatus::WaitingApproval.as_str() {
            return Err(TriageError::new(
                TriageErrorCode::ReviewConflict,
                format!("workflow run is in status '{status_raw}', expected 'waiting_approval'"),
            ));
        }
        let paused_node: Option<String> = existing
            .try_get("paused_node_id")
            .map_err(|e| db_err("workflow_runs", e))?;
        let Some(paused_node_id) = paused_node else {
            return Err(TriageError::new(
                TriageErrorCode::ReviewConflict,
                "workflow run has no paused_node_id",
            ));
        };
        if let Some(expected) = expected_node_id {
            if paused_node_id != expected {
                return Err(TriageError::new(
                    TriageErrorCode::ReviewConflict,
                    format!(
                        "approval card node '{expected}' does not match paused node '{paused_node_id}'"
                    ),
                ));
            }
        }

        let (next_status, err_code, finished_at) = match decision {
            WorkflowResumeDecision::Approve => (WorkflowRunStatus::Running, None, None),
            WorkflowResumeDecision::Reject => (
                WorkflowRunStatus::Rejected,
                Some("REJECTED_BY_ADMIN".to_string()),
                Some(now),
            ),
        };
        let updated_row = sqlx::query(concat!(
            "UPDATE workflow_runs \
             SET status = $2, paused_node_id = NULL, error_code = $3, finished_at = $4, updated_at = $5 \
             WHERE run_id = $1 \
             RETURNING ",
            run_cols!()
        ))
        .bind(run_id)
        .bind(next_status.as_str())
        .bind(err_code)
        .bind(finished_at)
        .bind(now)
        .fetch_one(&mut *tx)
        .await
        .map_err(|e| db_err("workflow_runs", e))?;
        tx.commit().await.map_err(|e| db_err("workflow_runs", e))?;
        Ok((row_to_run(&updated_row)?, paused_node_id))
    }

    async fn upsert_node_run(
        &self,
        record: WorkflowNodeRunRecord,
        fence: Option<&WorkflowWriteFence>,
    ) -> Result<WorkflowNodeRunRecord, TriageError> {
        let mut tx = self.begin_write(record.run_id, fence).await?;
        let result = write_node(&mut tx, record, false)
            .await?
            .ok_or_else(conflict)?;
        finish_write(tx, fence).await?;
        Ok(result)
    }
    async fn list_node_runs(
        &self,
        run_id: Uuid,
    ) -> Result<Vec<WorkflowNodeRunRecord>, TriageError> {
        let rows = sqlx::query(concat!(
            "SELECT ",
            node_run_cols!(),
            " FROM workflow_node_runs WHERE run_id = $1 ORDER BY node_id ASC"
        ))
        .bind(run_id)
        .fetch_all(&self.pool)
        .await
        .map_err(|e| db_err("workflow_node_runs", e))?;
        rows.iter().map(row_to_node_run).collect()
    }
}

fn write_err(e: sqlx::Error) -> TriageError {
    db_err("workflow transaction", e)
}

async fn owns(
    conn: &mut sqlx::PgConnection,
    id: Uuid,
    f: &WorkflowWriteFence,
) -> Result<bool, TriageError> {
    // A decision is a permanent handoff even after a later gate clears the binding.
    sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM workflow_runs w WHERE run_id=$1 AND status='running'
        AND (($2::uuid IS NULL AND durable_job_id=$3 AND active_continuation_id IS NULL
          AND NOT EXISTS(SELECT 1 FROM workflow_approval_decisions d WHERE d.run_id=w.run_id))
        OR (active_continuation_id=$2 AND active_continuation_gate_id=$4)))",
    )
    .bind(id)
    .bind(f.expected_continuation_id)
    .bind(f.job_id)
    .bind(&f.gate_node_id)
    .fetch_one(conn)
    .await
    .map_err(write_err)
}

async fn lock_lease(tx: &mut Tx<'_>, f: &WorkflowWriteFence) -> Result<(), TriageError> {
    sqlx::query("SELECT job_id FROM durable_jobs WHERE job_id=$1 FOR NO KEY UPDATE")
        .bind(f.job_id)
        .execute(&mut **tx)
        .await
        .map_err(write_err)?;
    check_lease(tx, f).await
}

async fn check_lease(tx: &mut Tx<'_>, f: &WorkflowWriteFence) -> Result<(), TriageError> {
    let valid : bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM durable_jobs WHERE job_id=$1
        AND status='running' AND leased_by=$2 AND attempts=$3 AND lease_expires_at>clock_timestamp())")
        .bind(f.job_id)
        .bind(&f.worker_id)
        .bind(f.expected_attempt)
        .fetch_one(&mut **tx)
        .await
        .map_err(write_err)?;
    if !valid {
        return Err(conflict());
    }
    Ok(())
}

impl SqlxWorkflowRepository {
    async fn begin_write(
        &self,
        id: Uuid,
        fence: Option<&WorkflowWriteFence>,
    ) -> Result<Tx<'_>, TriageError> {
        let mut tx = self.pool.begin().await.map_err(write_err)?;
        if let Some(f) = fence {
            lock_lease(&mut tx, f).await?;
            sqlx::query("SELECT run_id FROM workflow_runs WHERE run_id=$1 FOR NO KEY UPDATE")
                .bind(id)
                .execute(&mut *tx)
                .await
                .map_err(write_err)?;
            check_lease(&mut tx, f).await?;
            if !owns(&mut tx, id, f).await? {
                return Err(conflict().with_details(serde_json::json!({"superseded":true})));
            }
        }
        Ok(tx)
    }
}

async fn finish_write(
    mut tx: Tx<'_>,
    fence: Option<&WorkflowWriteFence>,
) -> Result<(), TriageError> {
    // Include time spent waiting in a checkpoint write (e.g. an upsert conflict).
    if let Some(f) = fence {
        check_lease(&mut tx, f).await?;
    }
    tx.commit().await.map_err(write_err)
}

async fn write_node(
    tx: &mut Tx<'_>,
    record: WorkflowNodeRunRecord,
    pending_only: bool,
) -> Result<Option<WorkflowNodeRunRecord>, TriageError> {
    let row = sqlx::query(concat!(
            "INSERT INTO workflow_node_runs \
             (node_run_id, run_id, node_id, node_kind, status, output_json, error_code, started_at, finished_at) \
             VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9) \
             ON CONFLICT (run_id, node_id) DO UPDATE SET \
               status = EXCLUDED.status, \
               output_json = EXCLUDED.output_json, \
               error_code = EXCLUDED.error_code, \
               started_at = COALESCE(workflow_node_runs.started_at, EXCLUDED.started_at), \
               finished_at = EXCLUDED.finished_at \
             WHERE NOT $10 OR workflow_node_runs.status = 'pending' \
             RETURNING ",
            node_run_cols!()
        ))
        .bind(record.node_run_id)
        .bind(record.run_id)
        .bind(&record.node_id)
        .bind(record.node_kind.as_str())
        .bind(record.status.as_str())
        .bind(&record.output_json)
        .bind(&record.error_code)
        .bind(record.started_at)
        .bind(record.finished_at)
        .bind(pending_only)
        .fetch_optional(&mut **tx)
        .await
        .map_err(|e| db_err("workflow_node_runs", e))?;
    row.as_ref().map(row_to_node_run).transpose()
}

// Use the same chain namespace, hash builder and head order as PostgresAuditStore.
async fn append_in_tx(
    tx: &mut Tx<'_>,
    ev: crate::audit::AuditEvent,
    now: DateTime<Utc>,
) -> Result<(), TriageError> {
    let append = AuditAppend::new(
        ev.kind.as_str(),
        ev.request_id.unwrap_or_else(|| "engine".into()),
    )
    .with_actor(ev.actor_user_id)
    .with_payload(crate::jobs::scrub_json_value(&ev.detail));
    append.validate()?;
    sqlx::query("SELECT pg_advisory_xact_lock($1::int4,hashtext($2))")
        .bind(AUDIT_LOCK_NS)
        .bind(CHAIN_LOCK_NAME)
        .execute(&mut **tx)
        .await
        .map_err(write_err)?;
    let prev = sqlx::query_scalar("SELECT record_hash FROM audit_log ORDER BY seq DESC LIMIT 1")
        .fetch_optional(&mut **tx)
        .await
        .map_err(write_err)?
        .unwrap_or_else(genesis_hash);
    let r = build_record(&prev, &append, now)?;
    sqlx::query("INSERT INTO audit_log(recorded_at,event_type,actor_user_id,session_id,request_id,payload,prev_hash,record_hash)
        VALUES($1,$2,$3,$4,$5,$6,$7,$8)")
        .bind(r.recorded_at)
        .bind(r.event_type)
        .bind(r.actor_user_id)
        .bind(r.session_id)
        .bind(r.request_id)
        .bind(r.payload)
        .bind(r.prev_hash)
        .bind(r.record_hash)
        .execute(&mut **tx)
        .await
        .map_err(write_err)?;
    Ok(())
}
