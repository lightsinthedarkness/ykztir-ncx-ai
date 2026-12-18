//! PostgreSQL (`sqlx 0.9.1`) repository for Unified Operations Kanban cards (`F15`).

use super::{
    lease_conflict, AutoTriageClaim, AutoTriageFinish, AUTO_TRIAGE_LABEL, AUTO_TRIAGE_LEASE_SECS,
    CLAIM_NOTE, EXHAUSTED, MAX_AUTO_TRIAGE_ATTEMPTS,
};
use crate::audit::AuditEvent;
use crate::audit::AuditSink;
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use sqlx::{PgPool, Postgres, QueryBuilder, Row};
use uuid::Uuid;

use crate::db::{map_db_error, PageCursor};
use crate::error::{TriageError, TriageErrorCode};
use crate::kanban::{
    clamp_limit, KanbanCardExtendedPatch, KanbanCardFilter, KanbanCardKind, KanbanCardPage,
    KanbanCardPatch, KanbanCardRecord, KanbanChecklistItemPatch, KanbanChecklistItemRecord,
    KanbanColumn, KanbanCommentAuthorKind, KanbanCommentRecord, KanbanPriority, KanbanRepository,
    NewKanbanCard, NewKanbanChecklistItem, NewKanbanComment, MAX_KANBAN_CHECKLIST_ITEMS,
    MAX_KANBAN_POSITION,
};

macro_rules! kanban_cols {
    () => {
        "card_id, title, description, column_status, position, priority, \
         card_kind, workflow_id, workflow_run_id, workflow_node_id, linked_gap_id, linked_job_id, \
         assignee_user_id, created_by, review_note, labels, due_at, chat_session_id, \
         archived_at, created_at, updated_at"
    };
}

macro_rules! comment_cols {
    () => {
        "comment_id, card_id, author_user_id, author_kind, body, created_at"
    };
}

macro_rules! checklist_cols {
    () => {
        "item_id, card_id, text, done, position, created_at, updated_at"
    };
}

#[derive(Debug, Clone)]
pub struct SqlxKanbanRepository {
    pool: PgPool,
}

impl SqlxKanbanRepository {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

fn db_err(err: sqlx::Error) -> TriageError {
    map_db_error("kanban_cards", err)
}

fn comment_db_err(err: sqlx::Error) -> TriageError {
    map_db_error("kanban_card_comments", err)
}

fn checklist_db_err(err: sqlx::Error) -> TriageError {
    map_db_error("kanban_card_checklist_items", err)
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

fn row_to_card(row: &sqlx::postgres::PgRow) -> Result<KanbanCardRecord, TriageError> {
    let col_raw: String = row.try_get("column_status").map_err(db_err)?;
    let prio_raw: String = row.try_get("priority").map_err(db_err)?;
    let kind_raw: String = row.try_get("card_kind").map_err(db_err)?;
    Ok(KanbanCardRecord {
        card_id: row.try_get("card_id").map_err(db_err)?,
        title: row.try_get("title").map_err(db_err)?,
        description: row.try_get("description").map_err(db_err)?,
        column_status: KanbanColumn::parse_str(&col_raw)?,
        position: row.try_get("position").map_err(db_err)?,
        priority: KanbanPriority::parse_str(&prio_raw)?,
        card_kind: KanbanCardKind::parse_str(&kind_raw)?,
        workflow_id: row.try_get("workflow_id").map_err(db_err)?,
        workflow_run_id: row.try_get("workflow_run_id").map_err(db_err)?,
        workflow_node_id: row.try_get("workflow_node_id").map_err(db_err)?,
        linked_gap_id: row.try_get("linked_gap_id").map_err(db_err)?,
        linked_job_id: row.try_get("linked_job_id").map_err(db_err)?,
        assignee_user_id: row.try_get("assignee_user_id").map_err(db_err)?,
        created_by: row.try_get("created_by").map_err(db_err)?,
        review_note: row.try_get("review_note").map_err(db_err)?,
        labels: row.try_get("labels").map_err(db_err)?,
        due_at: row.try_get("due_at").map_err(db_err)?,
        chat_session_id: row.try_get("chat_session_id").map_err(db_err)?,
        archived_at: row.try_get("archived_at").map_err(db_err)?,
        created_at: row.try_get("created_at").map_err(db_err)?,
        updated_at: row.try_get("updated_at").map_err(db_err)?,
    })
}

fn row_to_comment(row: &sqlx::postgres::PgRow) -> Result<KanbanCommentRecord, TriageError> {
    let kind_raw: String = row.try_get("author_kind").map_err(comment_db_err)?;
    Ok(KanbanCommentRecord {
        comment_id: row.try_get("comment_id").map_err(comment_db_err)?,
        card_id: row.try_get("card_id").map_err(comment_db_err)?,
        author_user_id: row.try_get("author_user_id").map_err(comment_db_err)?,
        author_kind: KanbanCommentAuthorKind::parse_str(&kind_raw)?,
        body: row.try_get("body").map_err(comment_db_err)?,
        created_at: row.try_get("created_at").map_err(comment_db_err)?,
    })
}

fn row_to_checklist_item(
    row: &sqlx::postgres::PgRow,
) -> Result<KanbanChecklistItemRecord, TriageError> {
    Ok(KanbanChecklistItemRecord {
        item_id: row.try_get("item_id").map_err(checklist_db_err)?,
        card_id: row.try_get("card_id").map_err(checklist_db_err)?,
        text: row.try_get("text").map_err(checklist_db_err)?,
        done: row.try_get("done").map_err(checklist_db_err)?,
        position: row.try_get("position").map_err(checklist_db_err)?,
        created_at: row.try_get("created_at").map_err(checklist_db_err)?,
        updated_at: row.try_get("updated_at").map_err(checklist_db_err)?,
    })
}

const SQL_INSERT_WF_IDEMPOTENT: &str = concat!(
    "INSERT INTO kanban_cards \
     (card_id, title, description, column_status, position, priority, card_kind, \
      workflow_id, workflow_run_id, workflow_node_id, linked_gap_id, linked_job_id, \
      assignee_user_id, created_by, created_at, updated_at) \
     VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15,$15) \
     ON CONFLICT (workflow_run_id, workflow_node_id) \
       WHERE workflow_run_id IS NOT NULL AND workflow_node_id IS NOT NULL DO NOTHING \
     RETURNING ",
    kanban_cols!()
);

const SQL_INSERT_DL_IDEMPOTENT: &str = concat!(
    "INSERT INTO kanban_cards \
     (card_id, title, description, column_status, position, priority, card_kind, \
      workflow_id, workflow_run_id, workflow_node_id, linked_gap_id, linked_job_id, \
      assignee_user_id, created_by, created_at, updated_at) \
     VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15,$15) \
     ON CONFLICT (linked_job_id) \
       WHERE linked_job_id IS NOT NULL AND card_kind = 'dead_letter' DO NOTHING \
     RETURNING ",
    kanban_cols!()
);

const SQL_INSERT_PLAIN: &str = concat!(
    "INSERT INTO kanban_cards \
     (card_id, title, description, column_status, position, priority, card_kind, \
      workflow_id, workflow_run_id, workflow_node_id, linked_gap_id, linked_job_id, \
      assignee_user_id, created_by, created_at, updated_at) \
     VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15,$15) \
     RETURNING ",
    kanban_cols!()
);

type Tx<'a> = sqlx::Transaction<'a, Postgres>;

// Always acquire the card lock first. PostgreSQL time, not the caller's
// bookkeeping timestamp, decides eligibility even after a lock wait.
macro_rules! identity {
    () => {
        "card_id=$1 AND archived_at IS NULL AND column_status='in_progress'
         AND assignee_user_id IS NULL AND auto_triage_lease_owner=$2
         AND auto_triage_attempt_id=$3 AND auto_triage_cycle_id=$4"
    };
}
macro_rules! active {
    () => {
        concat!(
            identity!(),
            " AND auto_triage_lease_until > clock_timestamp()"
        )
    };
}
macro_rules! expired {
    () => {
        concat!(
            identity!(),
            " AND auto_triage_lease_until <= clock_timestamp()"
        )
    };
}

fn claimed(row: &sqlx::postgres::PgRow) -> Result<AutoTriageClaim, TriageError> {
    Ok(AutoTriageClaim {
        card: row_to_card(row)?,
        owner: row.try_get("auto_triage_lease_owner").map_err(db_err)?,
        attempt_id: row.try_get("auto_triage_attempt_id").map_err(db_err)?,
        cycle_id: row.try_get("auto_triage_cycle_id").map_err(db_err)?,
        attempts: row.try_get("auto_triage_attempts").map_err(db_err)?,
    })
}

async fn lock_active(
    tx: &mut Tx<'_>,
    claim: &AutoTriageClaim,
) -> Result<AutoTriageClaim, TriageError> {
    let row = sqlx::query(concat!(
        "SELECT * FROM kanban_cards WHERE ",
        active!(),
        " FOR UPDATE"
    ))
    .bind(claim.card.card_id)
    .bind(&claim.owner)
    .bind(claim.attempt_id)
    .bind(claim.cycle_id)
    .fetch_optional(&mut **tx)
    .await
    .map_err(db_err)?
    .ok_or_else(lease_conflict)?;
    claimed(&row)
}

// Same chain head, lock namespace and hash construction as PostgresAuditStore.
// A standalone AuditSink::append would commit separately from the card.
async fn lock_chain(tx: &mut Tx<'_>) -> Result<(), TriageError> {
    use crate::audit::chain::{AUDIT_LOCK_NS, CHAIN_LOCK_NAME};
    sqlx::query("SELECT pg_advisory_xact_lock($1::int4,hashtext($2))")
        .bind(AUDIT_LOCK_NS)
        .bind(CHAIN_LOCK_NAME)
        .execute(&mut **tx)
        .await
        .map_err(db_err)?;
    Ok(())
}

// Caller holds the audit lock. Insert last so a failed lease fence does not
// allocate a sequence number in the append-only log.
async fn append_in_tx(
    tx: &mut Tx<'_>,
    event: AuditEvent,
    now: DateTime<Utc>,
) -> Result<(), TriageError> {
    use crate::audit::chain::{build_record, genesis_hash, AuditAppend};
    let append = AuditAppend::new(event.kind.as_str(), "engine").with_payload(event.detail);
    let prev = sqlx::query_scalar("SELECT record_hash FROM audit_log ORDER BY seq DESC LIMIT 1")
        .fetch_optional(&mut **tx)
        .await
        .map_err(db_err)?
        .unwrap_or_else(genesis_hash);
    let record = build_record(&prev, &append, now)?;
    sqlx::query(
        "INSERT INTO audit_log(recorded_at,event_type,request_id,payload,prev_hash,record_hash)
        VALUES($1,$2,$3,$4,$5,$6)",
    )
    .bind(record.recorded_at)
    .bind(record.event_type)
    .bind(record.request_id)
    .bind(record.payload)
    .bind(record.prev_hash)
    .bind(record.record_hash)
    .execute(&mut **tx)
    .await
    .map_err(|err| map_db_error("auto-triage audit", err))?;
    Ok(())
}

// Only the sweeper can construct Expired, from the locked candidate, never
// from an active worker whose lease just ran out.
enum Fence {
    Active,
    Expired,
}

async fn finish_locked(
    tx: &mut Tx<'_>,
    claim: &AutoTriageClaim,
    finish: AutoTriageFinish<'_>,
    fence: Fence,
    now: DateTime<Utc>,
) -> Result<(KanbanCardRecord, KanbanCommentRecord), TriageError> {
    let plan = finish.prepare(claim, &claim.card.description);
    lock_chain(tx).await?;
    macro_rules! insert {
        ($predicate:expr) => {
            concat!("INSERT INTO kanban_card_comments(card_id,comment_id,author_kind,body,created_at,dedupe_key)
                SELECT card_id,$5,$6,$7,$8,$9 FROM kanban_cards WHERE ",$predicate,
                " ON CONFLICT (card_id, dedupe_key) WHERE dedupe_key IS NOT NULL DO NOTHING RETURNING ",comment_cols!())
        };
    }
    let insert_sql = match fence {
        Fence::Active => insert!(active!()),
        Fence::Expired => insert!(expired!()),
    };
    let inserted = sqlx::query(insert_sql)
        .bind(claim.card.card_id)
        .bind(&claim.owner)
        .bind(claim.attempt_id)
        .bind(claim.cycle_id)
        .bind(Uuid::new_v4())
        .bind(plan.author.as_str())
        .bind(plan.body)
        .bind(now)
        .bind(&plan.key)
        .fetch_optional(&mut **tx)
        .await
        .map_err(comment_db_err)?;
    let comment = match inserted {
        Some(row) => row,
        None => sqlx::query(concat!(
            "SELECT ",
            comment_cols!(),
            " FROM kanban_card_comments WHERE card_id=$1 AND dedupe_key=$2 AND author_kind=$3"
        ))
        .bind(claim.card.card_id)
        .bind(&plan.key)
        .bind(plan.author.as_str())
        .fetch_optional(&mut **tx)
        .await
        .map_err(comment_db_err)?
        .ok_or_else(lease_conflict)?,
    };
    // Recheck after both the chain lock and any unique-index wait. A zero-row
    // update rolls back the comment and never reaches the audit insert.
    macro_rules! transition {
        ($predicate:expr) => {
            concat!(
                "UPDATE kanban_cards SET column_status=$5, description=$6, review_note=$7,
                auto_triage_last_error=$8, updated_at=$9, auto_triage_lease_owner=NULL,
                auto_triage_attempt_id=NULL, auto_triage_lease_until=NULL WHERE ",
                $predicate,
                " RETURNING ",
                kanban_cols!()
            )
        };
    }
    let update_sql = match fence {
        Fence::Active => transition!(active!()),
        Fence::Expired => transition!(expired!()),
    };
    let row = sqlx::query(update_sql)
        .bind(claim.card.card_id)
        .bind(&claim.owner)
        .bind(claim.attempt_id)
        .bind(claim.cycle_id)
        .bind(plan.column.as_str())
        .bind(plan.description)
        .bind(plan.note)
        .bind(plan.error)
        .bind(now)
        .fetch_optional(&mut **tx)
        .await
        .map_err(db_err)?
        .ok_or_else(lease_conflict)?;
    let result = (row_to_card(&row)?, row_to_comment(&comment)?);
    append_in_tx(tx, plan.event, now).await?;
    Ok(result)
}

#[async_trait]
impl KanbanRepository for SqlxKanbanRepository {
    async fn create_or_get_idempotent(
        &self,
        input: NewKanbanCard,
    ) -> Result<(KanbanCardRecord, bool), TriageError> {
        let sql: &'static str = if input.workflow_run_id.is_some()
            && input.workflow_node_id.is_some()
        {
            SQL_INSERT_WF_IDEMPOTENT
        } else if input.card_kind == KanbanCardKind::DeadLetter && input.linked_job_id.is_some() {
            SQL_INSERT_DL_IDEMPOTENT
        } else {
            SQL_INSERT_PLAIN
        };

        let inserted = sqlx::query(sql)
            .bind(input.card_id)
            .bind(&input.title)
            .bind(&input.description)
            .bind(input.column_status.as_str())
            .bind(input.position)
            .bind(input.priority.as_str())
            .bind(input.card_kind.as_str())
            .bind(input.workflow_id)
            .bind(input.workflow_run_id)
            .bind(&input.workflow_node_id)
            .bind(input.linked_gap_id)
            .bind(input.linked_job_id)
            .bind(input.assignee_user_id)
            .bind(input.created_by)
            .bind(input.now)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?;

        if let Some(row) = inserted {
            return Ok((row_to_card(&row)?, true));
        }

        if let (Some(run_id), Some(node_id)) =
            (input.workflow_run_id, input.workflow_node_id.as_deref())
        {
            if let Some(existing) = self.find_by_workflow_node(run_id, node_id).await? {
                return Ok((existing, false));
            }
        }
        if input.card_kind == KanbanCardKind::DeadLetter {
            if let Some(job_id) = input.linked_job_id {
                let row = sqlx::query(concat!(
                    "SELECT ",
                    kanban_cols!(),
                    " FROM kanban_cards WHERE linked_job_id = $1 AND card_kind = 'dead_letter' LIMIT 1"
                ))
                .bind(job_id)
                .fetch_optional(&self.pool)
                .await
                .map_err(db_err)?;
                if let Some(existing) = row {
                    return Ok((row_to_card(&existing)?, false));
                }
            }
        }
        Err(TriageError::new(
            TriageErrorCode::Internal,
            "idempotent kanban insert conflicted without matching row",
        ))
    }

    async fn find_by_id(&self, card_id: Uuid) -> Result<Option<KanbanCardRecord>, TriageError> {
        let row = sqlx::query(concat!(
            "SELECT ",
            kanban_cols!(),
            " FROM kanban_cards WHERE card_id = $1"
        ))
        .bind(card_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;
        row.as_ref().map(row_to_card).transpose()
    }

    async fn find_by_workflow_node(
        &self,
        workflow_run_id: Uuid,
        workflow_node_id: &str,
    ) -> Result<Option<KanbanCardRecord>, TriageError> {
        let row = sqlx::query(concat!(
            "SELECT ",
            kanban_cols!(),
            " FROM kanban_cards WHERE workflow_run_id = $1 AND workflow_node_id = $2 LIMIT 1"
        ))
        .bind(workflow_run_id)
        .bind(workflow_node_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;
        row.as_ref().map(row_to_card).transpose()
    }

    async fn list(&self, filter: KanbanCardFilter) -> Result<KanbanCardPage, TriageError> {
        let limit = clamp_limit(filter.limit);
        let mut qb: QueryBuilder<Postgres> = QueryBuilder::new(concat!(
            "SELECT ",
            kanban_cols!(),
            " FROM kanban_cards WHERE 1=1"
        ));
        if !filter.include_archived {
            qb.push(" AND archived_at IS NULL");
        }
        if let Some(col) = filter.column_status {
            qb.push(" AND column_status = ").push_bind(col.as_str());
        }
        if let Some(kind) = filter.card_kind {
            qb.push(" AND card_kind = ").push_bind(kind.as_str());
        }
        if let Some(prio) = filter.priority {
            qb.push(" AND priority = ").push_bind(prio.as_str());
        }
        if let Some(cur) = filter.cursor.as_ref() {
            let (ts, id) = parse_cursor_uuid(cur)?;
            qb.push(" AND (updated_at, card_id) < (")
                .push_bind(ts)
                .push(", ")
                .push_bind(id)
                .push(")");
        }
        qb.push(" ORDER BY updated_at DESC, card_id DESC LIMIT ")
            .push_bind(i64::from(limit) + 1);

        let rows = qb.build().fetch_all(&self.pool).await.map_err(db_err)?;
        let has_more = rows.len() > limit as usize;
        let mut items = Vec::with_capacity(rows.len().min(limit as usize));
        for row in rows.iter().take(limit as usize) {
            items.push(row_to_card(row)?);
        }
        let next_cursor = if has_more {
            items
                .last()
                .map(|c| PageCursor::new(c.updated_at, c.card_id.to_string()).encode())
        } else {
            None
        };
        Ok(KanbanCardPage { items, next_cursor })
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
        let mut qb: QueryBuilder<Postgres> =
            QueryBuilder::new("UPDATE kanban_cards SET updated_at = ");
        qb.push_bind(patch.now);
        if let Some(title) = patch.title {
            qb.push(", title = ").push_bind(title);
        }
        if let Some(description) = patch.description {
            qb.push(", description = ").push_bind(description);
        }
        if let Some(priority) = patch.priority {
            qb.push(", priority = ").push_bind(priority.as_str());
        }
        if let Some(assignee) = patch.assignee_user_id {
            qb.push(", assignee_user_id = ").push_bind(assignee);
        }
        if let Some(labels) = patch.labels {
            qb.push(", labels = ").push_bind(labels);
        }
        if let Some(due_at) = patch.due_at {
            qb.push(", due_at = ").push_bind(due_at);
        }
        if let Some(chat_session_id) = patch.chat_session_id {
            qb.push(", chat_session_id = ").push_bind(chat_session_id);
        }
        if patch.actor_user_id.is_some() {
            qb.push(", auto_triage_lease_owner=NULL, auto_triage_lease_until=NULL, auto_triage_attempt_id=NULL");
        }
        qb.push(" WHERE card_id = ").push_bind(card_id);
        if patch.actor_user_id.is_none() {
            qb.push(" AND auto_triage_lease_owner IS NULL");
        }
        qb.push(concat!(" RETURNING ", kanban_cols!()));
        let row = qb
            .build()
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?;
        row.as_ref().map(row_to_card).transpose()
    }

    async fn move_column_as(
        &self,
        card_id: Uuid,
        target_column: KanbanColumn,
        position: Option<i32>,
        review_note: Option<String>,
        now: DateTime<Utc>,
        actor_user_id: Option<Uuid>,
    ) -> Result<Option<KanbanCardRecord>, TriageError> {
        let row = sqlx::query(concat!(
            "UPDATE kanban_cards \
             SET column_status = $2, \
                 position = COALESCE($3, position), \
                 review_note = COALESCE($4, review_note), \
                 updated_at = $5,
                 auto_triage_lease_owner=NULL,auto_triage_lease_until=NULL,auto_triage_attempt_id=NULL,
                 auto_triage_cycle_id=CASE WHEN $6 AND $2='backlog' THEN NULL ELSE auto_triage_cycle_id END,
                 auto_triage_attempts=CASE WHEN $6 AND $2='backlog' THEN 0 ELSE auto_triage_attempts END,
                 auto_triage_last_error=CASE WHEN $6 AND $2='backlog' THEN NULL ELSE auto_triage_last_error END
             WHERE card_id = $1 AND ($6 OR auto_triage_lease_owner IS NULL) \
             RETURNING ",
            kanban_cols!()
        ))
        .bind(card_id)
        .bind(target_column.as_str())
        .bind(position)
        .bind(review_note)
        .bind(now)
        .bind(actor_user_id.is_some())
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;
        row.as_ref().map(row_to_card).transpose()
    }

    async fn archive(
        &self,
        card_id: Uuid,
        now: DateTime<Utc>,
    ) -> Result<Option<KanbanCardRecord>, TriageError> {
        let row = sqlx::query(concat!(
            "UPDATE kanban_cards SET archived_at = $2, updated_at = $2 WHERE card_id = $1 RETURNING ",
            kanban_cols!()
        ))
        .bind(card_id)
        .bind(now)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;
        row.as_ref().map(row_to_card).transpose()
    }

    async fn list_comments(&self, card_id: Uuid) -> Result<Vec<KanbanCommentRecord>, TriageError> {
        let rows = sqlx::query(concat!(
            "SELECT ",
            comment_cols!(),
            " FROM kanban_card_comments \
              WHERE card_id = $1 \
              ORDER BY created_at ASC, comment_id ASC"
        ))
        .bind(card_id)
        .fetch_all(&self.pool)
        .await
        .map_err(comment_db_err)?;
        let mut items = Vec::with_capacity(rows.len());
        for row in &rows {
            items.push(row_to_comment(row)?);
        }
        Ok(items)
    }

    async fn add_comment(
        &self,
        comment: NewKanbanComment,
    ) -> Result<KanbanCommentRecord, TriageError> {
        let row = sqlx::query(concat!(
            "INSERT INTO kanban_card_comments \
             (comment_id, card_id, author_user_id, author_kind, body, created_at) \
             SELECT $1, $2, $3, $4, $5, $6 FROM kanban_cards
             WHERE card_id=$2 AND archived_at IS NULL AND ($4 <> 'ai' OR auto_triage_lease_owner IS NULL)
             FOR UPDATE \
             RETURNING ",
            comment_cols!()
        ))
        .bind(comment.comment_id)
        .bind(comment.card_id)
        .bind(comment.author_user_id)
        .bind(comment.author_kind.as_str())
        .bind(&comment.body)
        .bind(comment.now)
        .fetch_optional(&self.pool)
        .await
        .map_err(comment_db_err)?
        .ok_or_else(lease_conflict)?;
        row_to_comment(&row)
    }

    async fn list_checklist_items(
        &self,
        card_id: Uuid,
    ) -> Result<Vec<KanbanChecklistItemRecord>, TriageError> {
        let rows = sqlx::query(concat!(
            "SELECT ",
            checklist_cols!(),
            " FROM kanban_card_checklist_items \
              WHERE card_id = $1 \
              ORDER BY position ASC, created_at ASC, item_id ASC"
        ))
        .bind(card_id)
        .fetch_all(&self.pool)
        .await
        .map_err(checklist_db_err)?;
        let mut items = Vec::with_capacity(rows.len());
        for row in &rows {
            items.push(row_to_checklist_item(row)?);
        }
        Ok(items)
    }

    async fn add_checklist_item(
        &self,
        item: NewKanbanChecklistItem,
    ) -> Result<KanbanChecklistItemRecord, TriageError> {
        let mut tx = self.pool.begin().await.map_err(checklist_db_err)?;
        let parent =
            sqlx::query("SELECT archived_at FROM kanban_cards WHERE card_id = $1 FOR UPDATE")
                .bind(item.card_id)
                .fetch_optional(&mut *tx)
                .await
                .map_err(checklist_db_err)?;
        let Some(parent_row) = parent else {
            return Err(TriageError::new(
                TriageErrorCode::KanbanCardNotFound,
                "kanban card not found",
            ));
        };
        let archived_at: Option<DateTime<Utc>> = parent_row
            .try_get("archived_at")
            .map_err(checklist_db_err)?;
        if archived_at.is_some() {
            return Err(TriageError::new(
                TriageErrorCode::ReviewConflict,
                "cannot modify checklist of an archived kanban card",
            ));
        }

        let stats = sqlx::query(
            "SELECT COUNT(*)::BIGINT AS cnt, COALESCE(MAX(position) + 1, 0)::INT AS next_pos \
             FROM kanban_card_checklist_items \
             WHERE card_id = $1",
        )
        .bind(item.card_id)
        .fetch_one(&mut *tx)
        .await
        .map_err(checklist_db_err)?;
        let count: i64 = stats.try_get("cnt").map_err(checklist_db_err)?;
        if count >= MAX_KANBAN_CHECKLIST_ITEMS as i64 {
            return Err(TriageError::new(
                TriageErrorCode::InvalidArgument,
                format!("checklist cannot exceed {MAX_KANBAN_CHECKLIST_ITEMS} items per card"),
            ));
        }
        let next_pos: i32 = stats.try_get("next_pos").map_err(checklist_db_err)?;
        let position = item
            .position
            .unwrap_or_else(|| next_pos.clamp(0, MAX_KANBAN_POSITION));

        let row = sqlx::query(concat!(
            "INSERT INTO kanban_card_checklist_items \
             (item_id, card_id, text, done, position, created_at, updated_at) \
             VALUES ($1, $2, $3, FALSE, $4, $5, $5) \
             RETURNING ",
            checklist_cols!()
        ))
        .bind(item.item_id)
        .bind(item.card_id)
        .bind(&item.text)
        .bind(position)
        .bind(item.now)
        .fetch_one(&mut *tx)
        .await
        .map_err(checklist_db_err)?;

        tx.commit().await.map_err(checklist_db_err)?;
        row_to_checklist_item(&row)
    }

    async fn update_checklist_item(
        &self,
        card_id: Uuid,
        item_id: Uuid,
        patch: KanbanChecklistItemPatch,
    ) -> Result<Option<KanbanChecklistItemRecord>, TriageError> {
        let mut qb: QueryBuilder<Postgres> =
            QueryBuilder::new("UPDATE kanban_card_checklist_items SET updated_at = ");
        qb.push_bind(patch.now);
        if let Some(text) = patch.text {
            qb.push(", text = ").push_bind(text);
        }
        if let Some(done) = patch.done {
            qb.push(", done = ").push_bind(done);
        }
        if let Some(position) = patch.position {
            qb.push(", position = ").push_bind(position);
        }
        qb.push(" WHERE card_id = ")
            .push_bind(card_id)
            .push(" AND item_id = ")
            .push_bind(item_id)
            .push(concat!(" RETURNING ", checklist_cols!()));

        let row = qb
            .build()
            .fetch_optional(&self.pool)
            .await
            .map_err(checklist_db_err)?;
        row.as_ref().map(row_to_checklist_item).transpose()
    }

    async fn delete_checklist_item(
        &self,
        card_id: Uuid,
        item_id: Uuid,
    ) -> Result<bool, TriageError> {
        let res = sqlx::query(
            "DELETE FROM kanban_card_checklist_items WHERE card_id = $1 AND item_id = $2",
        )
        .bind(card_id)
        .bind(item_id)
        .execute(&self.pool)
        .await
        .map_err(checklist_db_err)?;
        Ok(res.rows_affected() > 0)
    }

    async fn claim_auto_triage_card(
        &self,
        worker: &str,
        now: DateTime<Utc>,
        _audit: &dyn AuditSink,
    ) -> Result<Option<AutoTriageClaim>, TriageError> {
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        let row = sqlx::query(
            "UPDATE kanban_cards SET column_status='in_progress',
             auto_triage_lease_owner=$2, auto_triage_lease_until=clock_timestamp()+make_interval(secs => $3::int),
             auto_triage_attempt_id=$4,auto_triage_cycle_id=COALESCE(auto_triage_cycle_id,$5),
             auto_triage_attempts=auto_triage_attempts+1,auto_triage_last_error=NULL,review_note=$6,updated_at=$7
             WHERE card_id=(SELECT card_id FROM kanban_cards
                WHERE archived_at IS NULL AND column_status='backlog' AND assignee_user_id IS NULL
                  AND auto_triage_lease_owner IS NULL AND $1=ANY(labels)
                ORDER BY CASE priority WHEN 'urgent' THEN 0 WHEN 'high' THEN 1 WHEN 'medium' THEN 2 ELSE 3 END,
                    created_at,card_id LIMIT 1 FOR UPDATE SKIP LOCKED)
             RETURNING *",
        )
        .bind(AUTO_TRIAGE_LABEL)
        .bind(worker)
        .bind(AUTO_TRIAGE_LEASE_SECS)
        .bind(Uuid::new_v4())
        .bind(Uuid::new_v4())
        .bind(CLAIM_NOTE)
        .bind(now)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db_err)?;
        let claim = row.as_ref().map(claimed).transpose()?;
        if let Some(ref claim) = claim {
            lock_chain(&mut tx).await?;
            append_in_tx(&mut tx, claim.event("auto_triage_claimed"), now).await?;
        }
        tx.commit().await.map_err(db_err)?;
        Ok(claim)
    }

    async fn sweep_expired_auto_triage(
        &self,
        worker: &str,
        now: DateTime<Utc>,
        _audit: &dyn AuditSink,
    ) -> Result<Option<AutoTriageClaim>, TriageError> {
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        let Some(row) = sqlx::query(
            "SELECT * FROM kanban_cards
            WHERE archived_at IS NULL AND column_status='in_progress' AND assignee_user_id IS NULL
                AND auto_triage_lease_owner IS NOT NULL AND auto_triage_lease_until <= clock_timestamp()
            ORDER BY auto_triage_lease_until ASC,card_id LIMIT 1 FOR UPDATE SKIP LOCKED",
        )
        .fetch_optional(&mut *tx)
        .await
        .map_err(db_err)?
        else {
            tx.commit().await.map_err(db_err)?;
            return Ok(None);
        };
        let prior = claimed(&row)?;
        let next = if prior.attempts >= MAX_AUTO_TRIAGE_ATTEMPTS {
            finish_locked(
                &mut tx,
                &prior,
                AutoTriageFinish::Escalate(EXHAUSTED),
                Fence::Expired,
                now,
            )
            .await?;
            None
        } else {
            let row = sqlx::query(concat!(
                "UPDATE kanban_cards SET auto_triage_lease_owner=$5,
                auto_triage_attempt_id=$6,auto_triage_lease_until=clock_timestamp()+make_interval(secs => $7::int),
                auto_triage_attempts=auto_triage_attempts+1,updated_at=$8 WHERE ",
                expired!(), " RETURNING *"
            ))
            .bind(prior.card.card_id)
            .bind(&prior.owner)
            .bind(prior.attempt_id)
            .bind(prior.cycle_id)
            .bind(worker)
            .bind(Uuid::new_v4())
            .bind(AUTO_TRIAGE_LEASE_SECS)
            .bind(now)
            .fetch_optional(&mut *tx)
            .await
            .map_err(db_err)?
            .ok_or_else(lease_conflict)?;
            let next = claimed(&row)?;
            lock_chain(&mut tx).await?;
            append_in_tx(&mut tx, next.event("auto_triage_recovered"), now).await?;
            Some(next)
        };
        tx.commit().await.map_err(db_err)?;
        Ok(next)
    }

    async fn finish_auto_triage(
        &self,
        claim: &AutoTriageClaim,
        finish: AutoTriageFinish<'_>,
        now: DateTime<Utc>,
        _audit: &dyn AuditSink,
    ) -> Result<(KanbanCardRecord, KanbanCommentRecord), TriageError> {
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        let current = lock_active(&mut tx, claim).await?;
        let result = finish_locked(&mut tx, &current, finish, Fence::Active, now).await?;
        tx.commit().await.map_err(db_err)?;
        Ok(result)
    }

    async fn release_lease(
        &self,
        claim: &AutoTriageClaim,
        now: DateTime<Utc>,
        _audit: &dyn AuditSink,
    ) -> Result<(), TriageError> {
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        let current = lock_active(&mut tx, claim).await?;
        lock_chain(&mut tx).await?;
        let changed = sqlx::query(concat!(
            "UPDATE kanban_cards SET auto_triage_lease_until=clock_timestamp(),updated_at=$5 WHERE ",
            active!()
        ))
        .bind(current.card.card_id)
        .bind(&current.owner)
        .bind(current.attempt_id)
        .bind(current.cycle_id)
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(db_err)?;
        if changed.rows_affected() == 0 {
            return Err(lease_conflict());
        }
        append_in_tx(&mut tx, current.event("auto_triage_released"), now).await?;
        tx.commit().await.map_err(db_err)
    }

    async fn oldest_unfinished_auto_triage_card_age_secs(
        &self,
        now: DateTime<Utc>,
    ) -> Result<Option<i64>, TriageError> {
        sqlx::query_scalar(
            "SELECT CASE WHEN MIN(created_at) IS NOT NULL THEN
            GREATEST(0,FLOOR(EXTRACT(EPOCH FROM ($1::timestamptz - MIN(created_at)))))::bigint END
            FROM kanban_cards WHERE archived_at IS NULL AND 'auto-triage'=ANY(labels)
              AND assignee_user_id IS NULL AND (column_status='backlog' OR
              (column_status='in_progress' AND auto_triage_lease_owner IS NOT NULL))",
        )
        .bind(now)
        .fetch_one(&self.pool)
        .await
        .map_err(db_err)
    }
}
