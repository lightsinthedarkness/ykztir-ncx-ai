//! User feedback repository (F10-u2-self-rag-feedback-memory, spec §4).
//!
//! Stores per-turn `helpful` / `unhelpful` ratings + optional scrubbed notes for assistant
//! messages, with idempotent upsert preserving `feedback_id` and `created_at` so admin
//! `(created_at DESC, feedback_id DESC)` cursor pagination stays stable across updates.

use std::collections::HashMap;
use std::sync::Arc;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use sqlx::{PgPool, Row};
use tokio::sync::Mutex;
use uuid::Uuid;

use crate::db::{PageCursor, MAX_PAGE_LIMIT};
use crate::error::{TriageError, TriageErrorCode};

pub const MAX_FEEDBACK_NOTE_CHARS: usize = 500;
pub const DEFAULT_FEEDBACK_PAGE_LIMIT: i64 = 50;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum FeedbackRating {
    Helpful,
    Unhelpful,
}

impl FeedbackRating {
    pub fn as_str(self) -> &'static str {
        match self {
            FeedbackRating::Helpful => "helpful",
            FeedbackRating::Unhelpful => "unhelpful",
        }
    }

    pub fn parse_str(raw: &str) -> Result<Self, TriageError> {
        match raw.trim() {
            "helpful" => Ok(FeedbackRating::Helpful),
            "unhelpful" => Ok(FeedbackRating::Unhelpful),
            _ => Err(TriageError::new(
                TriageErrorCode::InvalidArgument,
                "rating must be 'helpful' or 'unhelpful'",
            )),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum FeedbackReasonCode {
    Inaccurate,
    Incomplete,
    WrongSop,
    UnsafeOrOffTopic,
    Other,
}

impl FeedbackReasonCode {
    pub fn as_str(self) -> &'static str {
        match self {
            FeedbackReasonCode::Inaccurate => "inaccurate",
            FeedbackReasonCode::Incomplete => "incomplete",
            FeedbackReasonCode::WrongSop => "wrong_sop",
            FeedbackReasonCode::UnsafeOrOffTopic => "unsafe_or_off_topic",
            FeedbackReasonCode::Other => "other",
        }
    }

    pub fn parse_str(raw: &str) -> Result<Self, TriageError> {
        match raw.trim() {
            "inaccurate" => Ok(FeedbackReasonCode::Inaccurate),
            "incomplete" => Ok(FeedbackReasonCode::Incomplete),
            "wrong_sop" => Ok(FeedbackReasonCode::WrongSop),
            "unsafe_or_off_topic" => Ok(FeedbackReasonCode::UnsafeOrOffTopic),
            "other" => Ok(FeedbackReasonCode::Other),
            _ => Err(TriageError::new(
                TriageErrorCode::InvalidArgument,
                "unsupported feedback reason_code",
            )),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct FeedbackRecord {
    pub feedback_id: Uuid,
    pub session_id: Uuid,
    pub turn_index: i32,
    pub user_id: Uuid,
    pub rating: FeedbackRating,
    pub reason_code: Option<FeedbackReasonCode>,
    pub note: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone)]
pub struct UpsertFeedback {
    pub session_id: Uuid,
    pub turn_index: i32,
    pub user_id: Uuid,
    pub rating: FeedbackRating,
    pub reason_code: Option<FeedbackReasonCode>,
    pub note: Option<String>,
    pub now: DateTime<Utc>,
}

#[derive(Debug, Clone)]
pub struct FeedbackAdminFilter {
    pub rating: Option<FeedbackRating>,
    pub limit: i64,
    pub cursor: Option<PageCursor>,
}

impl Default for FeedbackAdminFilter {
    fn default() -> Self {
        Self {
            rating: None,
            limit: DEFAULT_FEEDBACK_PAGE_LIMIT,
            cursor: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct FeedbackPage {
    pub items: Vec<FeedbackRecord>,
    pub next_cursor: Option<String>,
}

pub(crate) async fn enqueue_feedback(
    tx: &mut super::documents::Tx<'_>,
    kind: crate::DurableJobKind,
    feedback_id: Uuid,
    session_id: Uuid,
) -> Result<crate::EnqueueJobOutcome, TriageError> {
    super::documents::enqueue_sync(
        tx,
        kind,
        format!("feedback:{feedback_id}"),
        serde_json::json!({"feedback_id":feedback_id,"session_id":session_id}),
    )
    .await
}

fn validate_upsert(input: &UpsertFeedback) -> Result<(), TriageError> {
    if input.turn_index < 0 {
        return Err(TriageError::new(
            TriageErrorCode::InvalidArgument,
            "turn_index must be >= 0",
        ));
    }
    if input.rating == FeedbackRating::Helpful && input.reason_code.is_some() {
        return Err(TriageError::new(
            TriageErrorCode::InvalidArgument,
            "reason_code is only allowed when rating is 'unhelpful'",
        ));
    }
    if let Some(note) = &input.note {
        if note.chars().count() > MAX_FEEDBACK_NOTE_CHARS {
            return Err(TriageError::new(
                TriageErrorCode::InvalidArgument,
                "note must be at most 500 characters",
            ));
        }
    }
    Ok(())
}

fn validate_limit(limit: i64) -> Result<i64, TriageError> {
    if !(1..=MAX_PAGE_LIMIT).contains(&limit) {
        return Err(TriageError::new(
            TriageErrorCode::InvalidArgument,
            format!("limit must be within 1..={MAX_PAGE_LIMIT}"),
        ));
    }
    Ok(limit)
}

#[async_trait]
pub trait FeedbackRepository: Send + Sync {
    fn postgres_pool(&self) -> Option<&PgPool> {
        None
    }
    async fn upsert(&self, input: UpsertFeedback) -> Result<FeedbackRecord, TriageError>;
    async fn list_for_session(
        &self,
        session_id: Uuid,
        user_id: Uuid,
    ) -> Result<Vec<FeedbackRecord>, TriageError>;
    async fn list_admin(&self, filter: FeedbackAdminFilter) -> Result<FeedbackPage, TriageError>;
}

type FeedbackKey = (Uuid, i32, Uuid);

#[derive(Default, Clone)]
pub struct InMemoryFeedbackRepository {
    rows: Arc<Mutex<HashMap<FeedbackKey, FeedbackRecord>>>,
}

impl InMemoryFeedbackRepository {
    pub fn new() -> Self {
        Self::default()
    }
}

#[async_trait]
impl FeedbackRepository for InMemoryFeedbackRepository {
    async fn upsert(&self, input: UpsertFeedback) -> Result<FeedbackRecord, TriageError> {
        validate_upsert(&input)?;
        let mut guard = self.rows.lock().await;
        let key = (input.session_id, input.turn_index, input.user_id);
        let record = match guard.get_mut(&key) {
            Some(existing) => {
                // Preserve feedback_id and created_at so admin cursor pagination stays stable.
                existing.rating = input.rating;
                existing.reason_code = input.reason_code;
                existing.note = input.note;
                existing.updated_at = input.now;
                existing.clone()
            }
            None => {
                let created = FeedbackRecord {
                    feedback_id: Uuid::new_v4(),
                    session_id: input.session_id,
                    turn_index: input.turn_index,
                    user_id: input.user_id,
                    rating: input.rating,
                    reason_code: input.reason_code,
                    note: input.note,
                    created_at: input.now,
                    updated_at: input.now,
                };
                guard.insert(key, created.clone());
                created
            }
        };
        Ok(record)
    }

    async fn list_for_session(
        &self,
        session_id: Uuid,
        user_id: Uuid,
    ) -> Result<Vec<FeedbackRecord>, TriageError> {
        let guard = self.rows.lock().await;
        let mut items: Vec<FeedbackRecord> = guard
            .values()
            .filter(|r| r.session_id == session_id && r.user_id == user_id)
            .cloned()
            .collect();
        items.sort_by_key(|r| r.turn_index);
        Ok(items)
    }

    async fn list_admin(&self, filter: FeedbackAdminFilter) -> Result<FeedbackPage, TriageError> {
        let limit = validate_limit(filter.limit)? as usize;
        let decoded_cursor = match &filter.cursor {
            None => None,
            Some(c) => {
                let ts = c.timestamp()?;
                let id = Uuid::parse_str(&c.id).map_err(|_| {
                    TriageError::new(
                        TriageErrorCode::InvalidArgument,
                        "cursor feedback id is not a valid UUID",
                    )
                })?;
                Some((ts, id))
            }
        };
        let guard = self.rows.lock().await;
        let mut items: Vec<FeedbackRecord> = guard
            .values()
            .filter(|r| filter.rating.is_none_or(|wanted| r.rating == wanted))
            .filter(|r| match decoded_cursor {
                None => true,
                Some((ts, id)) => (r.created_at, r.feedback_id) < (ts, id),
            })
            .cloned()
            .collect();
        items.sort_by(|a, b| {
            b.created_at
                .cmp(&a.created_at)
                .then_with(|| b.feedback_id.cmp(&a.feedback_id))
        });
        let has_more = items.len() > limit;
        items.truncate(limit);
        let next_cursor = if has_more {
            items
                .last()
                .map(|last| PageCursor::new(last.created_at, last.feedback_id.to_string()).encode())
        } else {
            None
        };
        Ok(FeedbackPage { items, next_cursor })
    }
}

pub struct SqlxFeedbackRepository {
    pool: PgPool,
}

impl SqlxFeedbackRepository {
    pub(crate) async fn upsert_on<'a>(
        executor: impl sqlx::Executor<'a, Database = sqlx::Postgres>,
        input: UpsertFeedback,
    ) -> Result<FeedbackRecord, TriageError> {
        validate_upsert(&input)?;
        let new_id = Uuid::new_v4();
        let row = sqlx::query(
            "INSERT INTO triage_feedback \
             (feedback_id, session_id, turn_index, user_id, rating, reason_code, note, created_at, updated_at) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $8) \
             ON CONFLICT (session_id, turn_index, user_id) DO UPDATE SET \
               rating = EXCLUDED.rating, \
               reason_code = EXCLUDED.reason_code, \
               note = EXCLUDED.note, \
               updated_at = EXCLUDED.updated_at \
             RETURNING feedback_id, session_id, turn_index, user_id, rating, reason_code, note, created_at, updated_at",
        )
        .bind(new_id)
        .bind(input.session_id)
        .bind(input.turn_index)
        .bind(input.user_id)
        .bind(input.rating.as_str())
        .bind(input.reason_code.map(FeedbackReasonCode::as_str))
        .bind(input.note)
        .bind(input.now)
        .fetch_one(executor)
        .await
        .map_err(map_sqlx_error)?;
        map_feedback_row(&row)
    }

    pub(crate) async fn lock_unhelpful(
        tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
        id: Uuid,
    ) -> Result<Option<FeedbackRecord>, TriageError> {
        let row=sqlx::query("SELECT feedback_id,session_id,turn_index,user_id,rating,reason_code,note,created_at,updated_at FROM triage_feedback WHERE feedback_id=$1 AND rating='unhelpful' FOR UPDATE")
            .bind(id).fetch_optional(&mut **tx).await.map_err(map_sqlx_error)?;
        row.as_ref().map(map_feedback_row).transpose()
    }

    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

fn map_feedback_row(row: &sqlx::postgres::PgRow) -> Result<FeedbackRecord, TriageError> {
    let rating_raw: String = row.try_get("rating").map_err(map_sqlx_error)?;
    let reason_raw: Option<String> = row.try_get("reason_code").map_err(map_sqlx_error)?;
    let rating = FeedbackRating::parse_str(&rating_raw).map_err(|_| {
        TriageError::new(
            TriageErrorCode::Internal,
            "database returned unknown feedback rating",
        )
    })?;
    let reason_code = match reason_raw {
        Some(raw) => Some(FeedbackReasonCode::parse_str(&raw).map_err(|_| {
            TriageError::new(
                TriageErrorCode::Internal,
                "database returned unknown feedback reason_code",
            )
        })?),
        None => None,
    };
    Ok(FeedbackRecord {
        feedback_id: row.try_get("feedback_id").map_err(map_sqlx_error)?,
        session_id: row.try_get("session_id").map_err(map_sqlx_error)?,
        turn_index: row.try_get("turn_index").map_err(map_sqlx_error)?,
        user_id: row.try_get("user_id").map_err(map_sqlx_error)?,
        rating,
        reason_code,
        note: row.try_get("note").map_err(map_sqlx_error)?,
        created_at: row.try_get("created_at").map_err(map_sqlx_error)?,
        updated_at: row.try_get("updated_at").map_err(map_sqlx_error)?,
    })
}

fn map_sqlx_error(err: sqlx::Error) -> TriageError {
    if let sqlx::Error::Database(db_err) = &err {
        if let Some(code) = db_err.code() {
            if code == "23503" {
                return TriageError::new(
                    TriageErrorCode::SessionNotFound,
                    "session or user does not exist",
                );
            }
            if code == "23514" {
                return TriageError::new(
                    TriageErrorCode::InvalidArgument,
                    "feedback violated database check constraint",
                );
            }
        }
    }
    crate::db::map_db_error("feedback query", err)
}

#[async_trait]
impl FeedbackRepository for SqlxFeedbackRepository {
    fn postgres_pool(&self) -> Option<&PgPool> {
        Some(&self.pool)
    }
    async fn upsert(&self, input: UpsertFeedback) -> Result<FeedbackRecord, TriageError> {
        Self::upsert_on(&self.pool, input).await
    }

    async fn list_for_session(
        &self,
        session_id: Uuid,
        user_id: Uuid,
    ) -> Result<Vec<FeedbackRecord>, TriageError> {
        let rows = sqlx::query(
            "SELECT feedback_id, session_id, turn_index, user_id, rating, reason_code, note, created_at, updated_at \
             FROM triage_feedback \
             WHERE session_id = $1 AND user_id = $2 \
             ORDER BY turn_index ASC",
        )
        .bind(session_id)
        .bind(user_id)
        .fetch_all(&self.pool)
        .await
        .map_err(map_sqlx_error)?;
        rows.iter().map(map_feedback_row).collect()
    }

    async fn list_admin(&self, filter: FeedbackAdminFilter) -> Result<FeedbackPage, TriageError> {
        let limit = validate_limit(filter.limit)?;
        let fetch_limit = limit + 1;
        let rating_str = filter.rating.map(FeedbackRating::as_str);
        let (cursor_ts, cursor_id) = match &filter.cursor {
            None => (None, None),
            Some(c) => {
                let ts = c.timestamp()?;
                let id = Uuid::parse_str(&c.id).map_err(|_| {
                    TriageError::new(
                        TriageErrorCode::InvalidArgument,
                        "cursor feedback id is not a valid UUID",
                    )
                })?;
                (Some(ts), Some(id))
            }
        };
        let rows = sqlx::query(
            "SELECT feedback_id, session_id, turn_index, user_id, rating, reason_code, note, created_at, updated_at \
             FROM triage_feedback \
             WHERE ($1::text IS NULL OR rating = $1) \
               AND ($2::timestamptz IS NULL OR (created_at, feedback_id) < ($2, $3)) \
             ORDER BY created_at DESC, feedback_id DESC \
             LIMIT $4",
        )
        .bind(rating_str)
        .bind(cursor_ts)
        .bind(cursor_id)
        .bind(fetch_limit)
        .fetch_all(&self.pool)
        .await
        .map_err(map_sqlx_error)?;

        let mut items: Vec<FeedbackRecord> = rows
            .iter()
            .map(map_feedback_row)
            .collect::<Result<Vec<_>, _>>()?;
        let has_more = items.len() > limit as usize;
        items.truncate(limit as usize);
        let next_cursor = if has_more {
            items
                .last()
                .map(|last| PageCursor::new(last.created_at, last.feedback_id.to_string()).encode())
        } else {
            None
        };
        Ok(FeedbackPage { items, next_cursor })
    }
}
