//! PostgreSQL (`sqlx 0.9.1`) repository for Unified Operations Kanban cards (`F15`).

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
        qb.push(" WHERE card_id = ")
            .push_bind(card_id)
            .push(concat!(" RETURNING ", kanban_cols!()));
        let row = qb
            .build()
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?;
        row.as_ref().map(row_to_card).transpose()
    }

    async fn move_column(
        &self,
        card_id: Uuid,
        target_column: KanbanColumn,
        position: Option<i32>,
        review_note: Option<String>,
        now: DateTime<Utc>,
    ) -> Result<Option<KanbanCardRecord>, TriageError> {
        let row = sqlx::query(concat!(
            "UPDATE kanban_cards \
             SET column_status = $2, \
                 position = COALESCE($3, position), \
                 review_note = COALESCE($4, review_note), \
                 updated_at = $5 \
             WHERE card_id = $1 \
             RETURNING ",
            kanban_cols!()
        ))
        .bind(card_id)
        .bind(target_column.as_str())
        .bind(position)
        .bind(review_note)
        .bind(now)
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
             VALUES ($1, $2, $3, $4, $5, $6) \
             RETURNING ",
            comment_cols!()
        ))
        .bind(comment.comment_id)
        .bind(comment.card_id)
        .bind(comment.author_user_id)
        .bind(comment.author_kind.as_str())
        .bind(&comment.body)
        .bind(comment.now)
        .fetch_one(&self.pool)
        .await
        .map_err(comment_db_err)?;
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

    async fn claim_backlog_card_by_label(
        &self,
        label: &str,
        review_note: &str,
        now: DateTime<Utc>,
    ) -> Result<Option<KanbanCardRecord>, TriageError> {
        let row = sqlx::query(concat!(
            "UPDATE kanban_cards \
             SET column_status = 'in_progress', \
                 review_note = $2, \
                 updated_at = $3 \
             WHERE card_id = ( \
                 SELECT card_id \
                 FROM kanban_cards \
                 WHERE archived_at IS NULL \
                   AND column_status = 'backlog' \
                   AND $1 = ANY(labels) \
                 ORDER BY \
                     CASE priority \
                         WHEN 'urgent' THEN 0 \
                         WHEN 'high' THEN 1 \
                         WHEN 'medium' THEN 2 \
                         ELSE 3 \
                     END ASC, \
                     created_at ASC, \
                     card_id ASC \
                 LIMIT 1 \
                 FOR UPDATE SKIP LOCKED \
             ) \
             RETURNING ",
            kanban_cols!()
        ))
        .bind(label)
        .bind(review_note)
        .bind(now)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;
        row.as_ref().map(row_to_card).transpose()
    }
}
