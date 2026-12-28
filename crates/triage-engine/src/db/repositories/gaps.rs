//! `GapRepository`: SOP-Gap backlog with idempotent upsert (spec §8.3).

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use sqlx::{PgPool, Row};
use tokio::sync::Mutex;
use uuid::Uuid;

use crate::db::repositories::{parse_segment, segment_to_str};
use crate::db::{clamp_limit, map_db_error, Page, PageCursor};
use crate::error::{TriageError, TriageErrorCode};
use sop_core::SopSegment;

pub const QUERY_HASH_HEX_LEN: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GapStatus {
    Open,
    Triaged,
    Resolved,
    Dismissed,
}

impl GapStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            GapStatus::Open => "open",
            GapStatus::Triaged => "triaged",
            GapStatus::Resolved => "resolved",
            GapStatus::Dismissed => "dismissed",
        }
    }

    pub fn parse(raw: &str) -> Result<Self, TriageError> {
        match raw {
            "open" => Ok(GapStatus::Open),
            "triaged" => Ok(GapStatus::Triaged),
            "resolved" => Ok(GapStatus::Resolved),
            "dismissed" => Ok(GapStatus::Dismissed),
            _ => Err(TriageError::new(
                TriageErrorCode::Internal,
                "database returned an unknown GapStatus",
            )),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GapRecord {
    pub gap_id: Uuid,
    pub session_id: Option<Uuid>,
    pub segment: SopSegment,
    pub query_hash: String,
    pub query_text: String,
    pub status: GapStatus,
    pub occurrence_count: i32,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GapFilter {
    pub status: Option<GapStatus>,
    pub segment: Option<SopSegment>,
}

pub fn invalid_cursor() -> TriageError {
    TriageError::new(TriageErrorCode::InvalidArgument, "cursor id is not a UUID")
}

fn validate_query_hash(query_hash: &str) -> Result<(), TriageError> {
    if query_hash.len() != QUERY_HASH_HEX_LEN
        || !query_hash
            .chars()
            .all(|ch| ch.is_ascii_hexdigit() && !ch.is_ascii_uppercase())
    {
        return Err(TriageError::new(
            TriageErrorCode::InvalidArgument,
            "query_hash must be 64 lowercase hex characters",
        ));
    }
    Ok(())
}

fn validate_query_text(query_text: &str) -> Result<(), TriageError> {
    if query_text.trim().is_empty() || query_text != query_text.trim() {
        return Err(TriageError::new(
            TriageErrorCode::InvalidArgument,
            "query_text must be non-empty and trimmed",
        ));
    }
    Ok(())
}

#[async_trait]
pub trait GapRepository: Send + Sync {
    /// Idempotent on `(query_hash, segment)`: a repeat raises `occurrence_count`.
    async fn upsert_gap(
        &self,
        segment: SopSegment,
        query_hash: &str,
        query_text: &str,
        session_id: Option<Uuid>,
        now: DateTime<Utc>,
    ) -> Result<GapRecord, TriageError>;
    async fn list(
        &self,
        filter: &GapFilter,
        limit: i64,
        cursor: Option<PageCursor>,
    ) -> Result<Page<GapRecord>, TriageError>;
    async fn set_status(
        &self,
        gap_id: Uuid,
        status: GapStatus,
        now: DateTime<Utc>,
    ) -> Result<bool, TriageError>;
    async fn count_open(&self) -> Result<i64, TriageError>;
}

// ---------------------------------------------------------------- PostgreSQL

#[derive(Clone)]
pub struct SqlxGapRepository {
    pool: PgPool,
}

impl SqlxGapRepository {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    fn row_to_gap(row: &sqlx::postgres::PgRow) -> Result<GapRecord, TriageError> {
        Ok(GapRecord {
            gap_id: row.get("gap_id"),
            session_id: row.get("session_id"),
            segment: parse_segment(&row.get::<String, _>("segment"))?,
            query_hash: row.get("query_hash"),
            query_text: row.get("query_text"),
            status: GapStatus::parse(&row.get::<String, _>("status"))?,
            occurrence_count: row.get("occurrence_count"),
            created_at: row.get("created_at"),
            updated_at: row.get("updated_at"),
        })
    }
}

#[async_trait]
impl GapRepository for SqlxGapRepository {
    async fn upsert_gap(
        &self,
        segment: SopSegment,
        query_hash: &str,
        query_text: &str,
        session_id: Option<Uuid>,
        now: DateTime<Utc>,
    ) -> Result<GapRecord, TriageError> {
        validate_query_hash(query_hash)?;
        validate_query_text(query_text)?;
        let row = sqlx::query("INSERT INTO sop_gaps (gap_id, session_id, segment, query_hash, query_text, created_at, updated_at) \
             VALUES ($1, $2, $3, $4, $5, $6, $6) \
             ON CONFLICT (query_hash, segment) DO UPDATE SET \
               occurrence_count = sop_gaps.occurrence_count + 1, \
               query_text = EXCLUDED.query_text, \
               session_id = COALESCE(EXCLUDED.session_id, sop_gaps.session_id), \
               updated_at = EXCLUDED.updated_at \
             RETURNING gap_id, session_id, segment, query_hash, query_text, status, occurrence_count, created_at, updated_at")
        .bind(Uuid::new_v4())
        .bind(session_id)
        .bind(segment_to_str(segment))
        .bind(query_hash)
        .bind(query_text)
        .bind(now)
        .fetch_one(&self.pool)
        .await
        .map_err(|err| map_db_error("upsert sop gap", err))?;
        Self::row_to_gap(&row)
    }

    async fn list(
        &self,
        filter: &GapFilter,
        limit: i64,
        cursor: Option<PageCursor>,
    ) -> Result<Page<GapRecord>, TriageError> {
        let limit = clamp_limit(limit);
        let (cursor_ts, cursor_id) = match &cursor {
            Some(cursor) => (
                Some(cursor.timestamp()?),
                Some(Uuid::parse_str(&cursor.id).map_err(|_| invalid_cursor())?),
            ),
            None => (None, None),
        };
        let rows = sqlx::query("SELECT gap_id, session_id, segment, query_hash, query_text, status, occurrence_count, created_at, updated_at FROM sop_gaps \
             WHERE ($1::text IS NULL OR status = $1) \
               AND ($2::text IS NULL OR segment = $2) \
               AND ($3::timestamptz IS NULL OR (updated_at, gap_id) < ($3::timestamptz, $4::uuid)) \
             ORDER BY updated_at DESC, gap_id DESC LIMIT $5")
        .bind(filter.status.map(GapStatus::as_str))
        .bind(filter.segment.map(segment_to_str))
        .bind(cursor_ts)
        .bind(cursor_id)
        .bind(limit + 1)
        .fetch_all(&self.pool)
        .await
        .map_err(|err| map_db_error("list sop gaps", err))?;
        let mut items = Vec::new();
        for row in &rows {
            items.push(Self::row_to_gap(row)?);
        }
        let next_cursor = if rows.len() as i64 > limit {
            items.pop();
            items
                .last()
                .map(|last| PageCursor::new(last.updated_at, last.gap_id.to_string()).encode())
        } else {
            None
        };
        Ok(Page::new(items, next_cursor))
    }

    async fn set_status(
        &self,
        gap_id: Uuid,
        status: GapStatus,
        now: DateTime<Utc>,
    ) -> Result<bool, TriageError> {
        let affected =
            sqlx::query("UPDATE sop_gaps SET status = $2, updated_at = $3 WHERE gap_id = $1")
                .bind(gap_id)
                .bind(status.as_str())
                .bind(now)
                .execute(&self.pool)
                .await
                .map_err(|err| map_db_error("update sop gap status", err))?
                .rows_affected();
        Ok(affected > 0)
    }

    async fn count_open(&self) -> Result<i64, TriageError> {
        sqlx::query_scalar("SELECT COUNT(*) FROM sop_gaps WHERE status = 'open'")
            .fetch_one(&self.pool)
            .await
            .map_err(|err| map_db_error("count open sop gaps", err))
    }
}

// ---------------------------------------------------------------- in-memory fake

#[derive(Debug, Default)]
pub struct InMemoryGapRepository {
    gaps: Mutex<Vec<GapRecord>>,
}

impl InMemoryGapRepository {
    pub fn new() -> Self {
        Self::default()
    }

    pub async fn all(&self) -> Vec<GapRecord> {
        self.gaps.lock().await.clone()
    }
}

#[async_trait]
impl GapRepository for InMemoryGapRepository {
    async fn upsert_gap(
        &self,
        segment: SopSegment,
        query_hash: &str,
        query_text: &str,
        session_id: Option<Uuid>,
        now: DateTime<Utc>,
    ) -> Result<GapRecord, TriageError> {
        validate_query_hash(query_hash)?;
        validate_query_text(query_text)?;
        let mut gaps = self.gaps.lock().await;
        if let Some(existing) = gaps
            .iter_mut()
            .find(|gap| gap.query_hash == query_hash && gap.segment == segment)
        {
            existing.occurrence_count += 1;
            existing.query_text = query_text.to_string();
            existing.updated_at = now;
            if session_id.is_some() {
                existing.session_id = session_id;
            }
            return Ok(existing.clone());
        }
        let record = GapRecord {
            gap_id: Uuid::new_v4(),
            session_id,
            segment,
            query_hash: query_hash.to_string(),
            query_text: query_text.to_string(),
            status: GapStatus::Open,
            occurrence_count: 1,
            created_at: now,
            updated_at: now,
        };
        gaps.push(record.clone());
        Ok(record)
    }

    async fn list(
        &self,
        filter: &GapFilter,
        limit: i64,
        cursor: Option<PageCursor>,
    ) -> Result<Page<GapRecord>, TriageError> {
        let limit = clamp_limit(limit);
        let cursor_key = match &cursor {
            Some(cursor) => Some((
                cursor.timestamp()?,
                Uuid::parse_str(&cursor.id).map_err(|_| invalid_cursor())?,
            )),
            None => None,
        };
        let mut items: Vec<GapRecord> = self
            .gaps
            .lock()
            .await
            .iter()
            .filter(|gap| {
                filter
                    .status
                    .map(|status| status == gap.status)
                    .unwrap_or(true)
            })
            .filter(|gap| {
                filter
                    .segment
                    .map(|segment| segment == gap.segment)
                    .unwrap_or(true)
            })
            .filter(|gap| match &cursor_key {
                Some((timestamp, id)) => {
                    gap.updated_at < *timestamp
                        || (gap.updated_at == *timestamp && gap.gap_id < *id)
                }
                None => true,
            })
            .cloned()
            .collect();
        items.sort_by(|left, right| {
            right
                .updated_at
                .cmp(&left.updated_at)
                .then_with(|| right.gap_id.to_string().cmp(&left.gap_id.to_string()))
        });
        let next_cursor = if items.len() as i64 > limit {
            items.truncate(limit as usize);
            items
                .last()
                .map(|last| PageCursor::new(last.updated_at, last.gap_id.to_string()).encode())
        } else {
            None
        };
        Ok(Page::new(items, next_cursor))
    }

    async fn set_status(
        &self,
        gap_id: Uuid,
        status: GapStatus,
        now: DateTime<Utc>,
    ) -> Result<bool, TriageError> {
        let mut gaps = self.gaps.lock().await;
        match gaps.iter_mut().find(|gap| gap.gap_id == gap_id) {
            Some(gap) => {
                gap.status = status;
                gap.updated_at = now;
                Ok(true)
            }
            None => Ok(false),
        }
    }

    async fn count_open(&self) -> Result<i64, TriageError> {
        let count = self
            .gaps
            .lock()
            .await
            .iter()
            .filter(|gap| gap.status == GapStatus::Open)
            .count();
        Ok(count as i64)
    }
}
