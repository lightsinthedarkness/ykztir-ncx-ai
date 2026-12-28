//! `SessionRepository`: triage session state, turns and handover notes (spec §4.2 / §4.4).

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use serde_json::Value;
use sqlx::types::Json;
use sqlx::{PgPool, Row};
use tokio::sync::Mutex;
use uuid::Uuid;

use crate::db::repositories::gaps::invalid_cursor;
use crate::db::repositories::{parse_segment, segment_to_str};
use crate::db::{clamp_limit, is_unique_violation, map_db_error, Page, PageCursor};
use crate::error::{TriageError, TriageErrorCode};
use sop_core::SopSegment;

/// Constraint that guards one user message per turn (binding note AGY).
pub const ONE_USER_TURN_CONSTRAINT: &str = "triage_messages_one_user_per_turn";
pub const STAGES: [&str; 4] = ["INTERVIEW", "ANALYZE", "CONFIRM", "VERDICT"];
pub const MESSAGE_ROLES: [&str; 4] = ["user", "assistant", "tool", "system"];
const MAX_MESSAGES_PER_TURN: usize = 8;

pub fn validate_stage(stage: &str) -> Result<(), TriageError> {
    if STAGES.contains(&stage) {
        Ok(())
    } else {
        Err(TriageError::new(
            TriageErrorCode::InvalidArgument,
            "stage must be one of INTERVIEW/ANALYZE/CONFIRM/VERDICT",
        ))
    }
}

fn validate_message(message: &NewMessage) -> Result<(), TriageError> {
    if message.turn_index < 0 {
        return Err(TriageError::new(
            TriageErrorCode::InvalidArgument,
            "turn_index must be >= 0",
        ));
    }
    if !MESSAGE_ROLES.contains(&message.role.as_str()) {
        return Err(TriageError::new(
            TriageErrorCode::InvalidArgument,
            "message role must be user/assistant/tool/system",
        ));
    }
    if message.content.trim().is_empty() {
        return Err(TriageError::new(
            TriageErrorCode::InvalidArgument,
            "message content must not be blank",
        ));
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq)]
pub struct NewSession {
    pub session_id: Uuid,
    pub user_id: Uuid,
    pub segment: Option<SopSegment>,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SessionRecord {
    pub session_id: Uuid,
    pub user_id: Uuid,
    pub segment: Option<SopSegment>,
    pub stage: String,
    pub fast_path: bool,
    pub verdict_kind: Option<String>,
    pub slots: Value,
    pub turn_count: i32,
    pub hops: i32,
    pub ambiguous_confirmations: i32,
    pub session_tokens: i64,
    pub session_digest: Option<Value>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub closed_at: Option<DateTime<Utc>>,
}

impl SessionRecord {
    pub fn is_closed(&self) -> bool {
        self.closed_at.is_some()
    }
}

/// Maximum Unicode characters returned in session sidebar `title` / `symptom_preview`.
pub const MAX_SESSION_TITLE_CHARS: usize = 80;

/// Scrubs secrets, normalizes whitespace to a single line, and bounds to
/// `MAX_SESSION_TITLE_CHARS` Unicode characters (with trailing `…` if truncated).
pub fn build_session_preview(raw: &str) -> Option<String> {
    let scrubbed = sop_core::scrub_secrets(raw);
    let normalized = scrubbed.split_whitespace().collect::<Vec<_>>().join(" ");
    if normalized.is_empty() {
        return None;
    }
    let char_count = normalized.chars().count();
    if char_count <= MAX_SESSION_TITLE_CHARS {
        return Some(normalized);
    }
    let mut out: String = normalized
        .chars()
        .take(MAX_SESSION_TITLE_CHARS - 1)
        .collect();
    out.push('…');
    Some(out)
}

#[derive(Debug, Clone, PartialEq)]
pub struct SessionSummary {
    pub session_id: Uuid,
    pub stage: String,
    pub segment: Option<SopSegment>,
    pub turn_count: i32,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub closed_at: Option<DateTime<Utc>>,
    pub title: Option<String>,
    pub symptom_preview: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct NewMessage {
    pub message_id: Uuid,
    pub session_id: Uuid,
    pub turn_index: i32,
    pub role: String,
    pub content: String,
    pub tool_name: Option<String>,
    pub is_error: Option<bool>,
    pub citations: Option<Value>,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct StageAdvance {
    pub stage: String,
    pub fast_path: bool,
    pub verdict_kind: Option<String>,
    pub slots: Value,
    pub turn_count: i32,
    pub hops: i32,
    pub ambiguous_confirmations: i32,
    pub updated_at: DateTime<Utc>,
}

/// Persisted cumulative token count and compacted `SessionDigest` JSONB for one session.
#[derive(Debug, Clone, PartialEq)]
pub struct SessionBudgetState {
    pub session_tokens: i64,
    pub session_digest: Option<Value>,
}

fn validate_budget(budget: &SessionBudgetState) -> Result<(), TriageError> {
    if budget.session_tokens < 0 {
        return Err(TriageError::new(
            TriageErrorCode::InvalidArgument,
            "session_tokens must be >= 0",
        ));
    }
    if let Some(digest) = &budget.session_digest {
        if !digest.is_object() {
            return Err(TriageError::new(
                TriageErrorCode::InvalidArgument,
                "session_digest must be a JSON object when present",
            ));
        }
    }
    Ok(())
}

/// One persisted message returned by `list_messages`.
#[derive(Debug, Clone, PartialEq)]
pub struct StoredMessage {
    pub message_id: Uuid,
    pub session_id: Uuid,
    pub turn_index: i32,
    pub role: String,
    pub content: String,
    pub citations: Option<Value>,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct NewHandover {
    pub handover_id: Uuid,
    pub session_id: Uuid,
    pub created_by: Uuid,
    pub markdown: String,
    pub citations: Value,
    pub created_at: DateTime<Utc>,
}

#[async_trait]
pub trait SessionRepository: Send + Sync {
    async fn create(&self, session: &NewSession) -> Result<(), TriageError>;
    async fn load(&self, session_id: Uuid) -> Result<Option<SessionRecord>, TriageError>;
    async fn count_open(&self, user_id: Uuid) -> Result<i64, TriageError>;
    /// Applies the stage transition and appends the turn's messages in one unit of work.
    /// A duplicate user message for the same turn surfaces as `409 STAGE_CONFLICT`
    /// (`reason = TURN_IN_FLIGHT`). Preserves existing `session_tokens` and `session_digest`.
    async fn apply_turn(
        &self,
        session_id: Uuid,
        advance: &StageAdvance,
        messages: &[NewMessage],
    ) -> Result<(), TriageError> {
        self.apply_turn_with_budget(session_id, advance, None, messages)
            .await
    }
    /// Atomically applies the stage transition, optional cumulative session token/digest state,
    /// and turn messages in one unit of work.
    async fn apply_turn_with_budget(
        &self,
        session_id: Uuid,
        advance: &StageAdvance,
        budget: Option<&SessionBudgetState>,
        messages: &[NewMessage],
    ) -> Result<(), TriageError>;
    /// Sets `closed_at` once; returns `false` when the session was already closed.
    async fn close(&self, session_id: Uuid, closed_at: DateTime<Utc>) -> Result<bool, TriageError>;
    async fn insert_handover(&self, handover: &NewHandover) -> Result<(), TriageError>;
    /// Messages in `(turn_index ASC, created_at ASC)` order, optionally after one turn.
    async fn list_messages(
        &self,
        session_id: Uuid,
        after_turn: Option<i32>,
    ) -> Result<Vec<StoredMessage>, TriageError>;
    /// Most recent `limit` messages in chronological `(turn_index ASC, created_at ASC)` order.
    async fn list_recent_messages(
        &self,
        session_id: Uuid,
        limit: usize,
    ) -> Result<Vec<StoredMessage>, TriageError> {
        let mut all = self.list_messages(session_id, None).await?;
        let drop_count = all.len().saturating_sub(limit);
        if drop_count > 0 {
            all.drain(..drop_count);
        }
        Ok(all)
    }
    /// Returns the most recent assistant message carrying a valid stored analysis
    /// (`status` in `error`/`stale_version`, non-empty `hits`, or valid `gap`) via a
    /// bounded per-session scan on the existing `(session_id, turn_index)` index
    /// (`ORDER BY turn_index DESC, created_at DESC, message_id DESC LIMIT 1`).
    ///
    /// The `message_id DESC` tie-break is a deliberate determinism gain over the legacy
    /// `list_messages` reverse scan, whose `(turn_index, created_at)` ties had no defined
    /// order (`SPEC-F5 D4` / `F52-C-04`).
    async fn latest_analysis_message(
        &self,
        session_id: Uuid,
    ) -> Result<Option<StoredMessage>, TriageError>;
    /// Returns the verdict-issuing assistant message for handover generation.
    ///
    /// Skips `verdict_followup: true` rows (follow-up turns and refusals after `VERDICT`) so
    /// post-verdict retrieval hits, misses, or errors never overwrite the issued verdict state,
    /// and prefers rows carrying an explicit `analysis_verified` key over legacy pre-F7.7-R3 rows.
    async fn latest_verdict_message(
        &self,
        session_id: Uuid,
    ) -> Result<Option<StoredMessage>, TriageError>;
    async fn list_for_user(
        &self,
        user_id: Uuid,
        include_closed: bool,
        limit: i64,
        cursor: Option<PageCursor>,
    ) -> Result<Page<SessionSummary>, TriageError>;
}

/// Deterministic role order for messages that share a turn and timestamp.
fn role_rank(role: &str) -> u8 {
    match role {
        "user" => 0,
        "tool" => 1,
        "assistant" => 2,
        _ => 3,
    }
}

fn turn_in_flight() -> TriageError {
    TriageError::new(
        TriageErrorCode::StageConflict,
        "another turn for this session is already in flight",
    )
    .with_details(serde_json::json!({ "reason": "TURN_IN_FLIGHT" }))
}

fn is_canonical_hyphenated_uuid(raw: &str) -> bool {
    let bytes = raw.as_bytes();
    if bytes.len() != 36 {
        return false;
    }
    bytes.iter().enumerate().all(|(idx, byte)| {
        if matches!(idx, 8 | 13 | 18 | 23) {
            *byte == b'-'
        } else {
            byte.is_ascii_hexdigit()
        }
    })
}

/// Returns `true` when a persisted assistant `citations` JSONB payload represents a valid
/// analysis boundary (`status` in `error`/`stale_version`, non-empty `hits`, or a valid
/// `gap` record). Kept in 1:1 parity with `SqlxSessionRepository::latest_analysis_message`.
///
/// The gap predicate intentionally tightens the legacy `stored_analysis` parser
/// (`SPEC-F5 D4`, `F52-C-03`): `gap_id` must be a canonical hyphenated UUID (36 chars, no
/// simple/braced/`urn:uuid:` forms) and `occurrence_count` must be a JSON integer inside the
/// `i32` range. Every server-written row serialises `Uuid` (canonical) and `i32`, so
/// reachable rows are unaffected; the documented divergences are exercised explicitly in
/// `crates/triage-engine/tests/support/latest_analysis_parity.rs`.
fn is_valid_analysis_citations(value: &Value) -> bool {
    let Some(obj) = value.as_object() else {
        return false;
    };
    if obj
        .get("status")
        .and_then(Value::as_str)
        .is_some_and(|status| status == "error" || status == "stale_version")
    {
        return true;
    }
    if obj.get("inherited_analysis").and_then(Value::as_bool) == Some(true) {
        return false;
    }
    if obj
        .get("hits")
        .and_then(Value::as_array)
        .is_some_and(|hits| !hits.is_empty())
    {
        return true;
    }
    if let Some(gap) = obj.get("gap").and_then(Value::as_object) {
        let gap_id_ok = gap
            .get("gap_id")
            .and_then(Value::as_str)
            .is_some_and(is_canonical_hyphenated_uuid);
        let segment_ok = gap
            .get("segment")
            .and_then(Value::as_str)
            .is_some_and(|seg| matches!(seg, "EBIS" | "RETAIL" | "WIBS" | "GENERAL"));
        let count_ok = gap
            .get("occurrence_count")
            .and_then(Value::as_i64)
            .and_then(|count| i32::try_from(count).ok())
            .is_some();
        if gap_id_ok && segment_ok && count_ok {
            return true;
        }
    }
    false
}

fn is_valid_verdict_citations(value: &Value) -> bool {
    let Some(obj) = value.as_object() else {
        return false;
    };
    if obj.get("verdict_followup").and_then(Value::as_bool) == Some(true) {
        return false;
    }
    is_valid_analysis_citations(value)
}

fn has_analysis_verified_key(value: &Value) -> bool {
    value
        .as_object()
        .is_some_and(|obj| obj.contains_key("analysis_verified"))
}

// ---------------------------------------------------------------- PostgreSQL

#[derive(Clone)]
pub struct SqlxSessionRepository {
    pool: PgPool,
}

impl SqlxSessionRepository {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    fn row_to_session(row: &sqlx::postgres::PgRow) -> Result<SessionRecord, TriageError> {
        let segment_raw: Option<String> = row.get("segment");
        let segment = match segment_raw {
            Some(raw) => Some(parse_segment(&raw)?),
            None => None,
        };
        let slots: Json<Value> = row.get("slots");
        let session_digest: Option<Json<Value>> = row.get("session_digest");
        Ok(SessionRecord {
            session_id: row.get("session_id"),
            user_id: row.get("user_id"),
            segment,
            stage: row.get("stage"),
            fast_path: row.get("fast_path"),
            verdict_kind: row.get("verdict_kind"),
            slots: slots.0,
            turn_count: row.get("turn_count"),
            hops: row.get("hops"),
            ambiguous_confirmations: row.get("ambiguous_confirmations"),
            session_tokens: row.get("session_tokens"),
            session_digest: session_digest.map(|value| value.0),
            created_at: row.get("created_at"),
            updated_at: row.get("updated_at"),
            closed_at: row.get("closed_at"),
        })
    }

    fn summary_to_page(
        rows: Vec<sqlx::postgres::PgRow>,
        limit: i64,
    ) -> Result<Page<SessionSummary>, TriageError> {
        let mut items = Vec::new();
        for row in &rows {
            let segment_raw: Option<String> = row.get("segment");
            let segment = match segment_raw {
                Some(raw) => Some(parse_segment(&raw)?),
                None => None,
            };
            let slot_symptom: Option<String> = row.get("slot_symptom");
            let first_user_message: Option<String> = row.get("first_user_message");
            let preview = slot_symptom
                .as_deref()
                .and_then(build_session_preview)
                .or_else(|| {
                    first_user_message
                        .as_deref()
                        .and_then(build_session_preview)
                });
            items.push(SessionSummary {
                session_id: row.get("session_id"),
                stage: row.get("stage"),
                segment,
                turn_count: row.get("turn_count"),
                created_at: row.get("created_at"),
                updated_at: row.get("updated_at"),
                closed_at: row.get("closed_at"),
                title: preview.clone(),
                symptom_preview: preview,
            });
        }
        let next_cursor = if rows.len() as i64 > limit {
            items.pop();
            items
                .last()
                .map(|last| PageCursor::new(last.created_at, last.session_id.to_string()).encode())
        } else {
            None
        };
        Ok(Page::new(items, next_cursor))
    }
}

#[async_trait]
impl SessionRepository for SqlxSessionRepository {
    async fn create(&self, session: &NewSession) -> Result<(), TriageError> {
        let initial_slots = match session.segment {
            Some(segment) => serde_json::json!({ "segment": segment }),
            None => Value::Object(serde_json::Map::new()),
        };
        sqlx::query(
            "INSERT INTO triage_sessions (session_id, user_id, segment, stage, slots, created_at, updated_at) \
             VALUES ($1, $2, $3, 'INTERVIEW', $4, $5, $5)",
        )
        .bind(session.session_id)
        .bind(session.user_id)
        .bind(session.segment.map(segment_to_str))
        .bind(Json(&initial_slots))
        .bind(session.created_at)
        .execute(&self.pool)
        .await
        .map_err(|err| map_db_error("create session", err))?;
        Ok(())
    }

    async fn load(&self, session_id: Uuid) -> Result<Option<SessionRecord>, TriageError> {
        let row = sqlx::query("SELECT session_id, user_id, segment, stage, fast_path, verdict_kind, slots, turn_count, hops, ambiguous_confirmations, session_tokens, session_digest, created_at, updated_at, closed_at FROM triage_sessions WHERE session_id = $1")
        .bind(session_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(|err| map_db_error("load session", err))?;
        match row {
            Some(row) => Self::row_to_session(&row).map(Some),
            None => Ok(None),
        }
    }

    async fn count_open(&self, user_id: Uuid) -> Result<i64, TriageError> {
        let row = sqlx::query(
            "SELECT count(*) AS open_sessions FROM triage_sessions \
             WHERE user_id = $1 AND closed_at IS NULL",
        )
        .bind(user_id)
        .fetch_one(&self.pool)
        .await
        .map_err(|err| map_db_error("count open sessions", err))?;
        Ok(row.get::<i64, _>("open_sessions"))
    }

    async fn apply_turn_with_budget(
        &self,
        session_id: Uuid,
        advance: &StageAdvance,
        budget: Option<&SessionBudgetState>,
        messages: &[NewMessage],
    ) -> Result<(), TriageError> {
        validate_stage(&advance.stage)?;
        if let Some(budget) = budget {
            validate_budget(budget)?;
        }
        if messages.len() > MAX_MESSAGES_PER_TURN {
            return Err(TriageError::new(
                TriageErrorCode::InvalidArgument,
                format!("at most {MAX_MESSAGES_PER_TURN} messages per turn"),
            ));
        }
        for message in messages {
            validate_message(message)?;
            if message.session_id != session_id {
                return Err(TriageError::new(
                    TriageErrorCode::InvalidArgument,
                    "message belongs to a different session",
                ));
            }
        }

        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|err| map_db_error("begin turn transaction", err))?;

        for message in messages {
            sqlx::query(
                "INSERT INTO triage_messages \
                 (message_id, session_id, turn_index, role, content, tool_name, is_error, citations, created_at) \
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)",
            )
            .bind(message.message_id)
            .bind(message.session_id)
            .bind(message.turn_index)
            .bind(&message.role)
            .bind(&message.content)
            .bind(message.tool_name.as_deref())
            .bind(message.is_error)
            .bind(message.citations.as_ref().map(Json))
            .bind(message.created_at)
            .execute(&mut *tx)
            .await
            .map_err(|err| {
                if is_unique_violation(&err, ONE_USER_TURN_CONSTRAINT) {
                    turn_in_flight()
                } else {
                    map_db_error("append turn message", err)
                }
            })?;
        }

        let updated = if let Some(budget) = budget {
            sqlx::query(
                "UPDATE triage_sessions \
                 SET stage = $2, fast_path = $3, verdict_kind = $4, slots = $5, turn_count = $6, hops = $7, ambiguous_confirmations = $8, updated_at = $9, session_tokens = $10, session_digest = $11 \
                 WHERE session_id = $1",
            )
            .bind(session_id)
            .bind(&advance.stage)
            .bind(advance.fast_path)
            .bind(advance.verdict_kind.as_deref())
            .bind(Json(&advance.slots))
            .bind(advance.turn_count)
            .bind(advance.hops)
            .bind(advance.ambiguous_confirmations)
            .bind(advance.updated_at)
            .bind(budget.session_tokens)
            .bind(budget.session_digest.as_ref().map(Json))
            .execute(&mut *tx)
            .await
            .map_err(|err| map_db_error("advance session", err))?
            .rows_affected()
        } else {
            sqlx::query(
                "UPDATE triage_sessions \
                 SET stage = $2, fast_path = $3, verdict_kind = $4, slots = $5, turn_count = $6, hops = $7, ambiguous_confirmations = $8, updated_at = $9 \
                 WHERE session_id = $1",
            )
            .bind(session_id)
            .bind(&advance.stage)
            .bind(advance.fast_path)
            .bind(advance.verdict_kind.as_deref())
            .bind(Json(&advance.slots))
            .bind(advance.turn_count)
            .bind(advance.hops)
            .bind(advance.ambiguous_confirmations)
            .bind(advance.updated_at)
            .execute(&mut *tx)
            .await
            .map_err(|err| map_db_error("advance session", err))?
            .rows_affected()
        };
        if updated == 0 {
            return Err(TriageError::new(
                TriageErrorCode::SessionNotFound,
                "session does not exist",
            ));
        }

        tx.commit()
            .await
            .map_err(|err| map_db_error("commit turn transaction", err))?;
        Ok(())
    }

    async fn close(&self, session_id: Uuid, closed_at: DateTime<Utc>) -> Result<bool, TriageError> {
        let affected = sqlx::query(
            "UPDATE triage_sessions SET closed_at = $2, updated_at = now() \
             WHERE session_id = $1 AND closed_at IS NULL",
        )
        .bind(session_id)
        .bind(closed_at)
        .execute(&self.pool)
        .await
        .map_err(|err| map_db_error("close session", err))?
        .rows_affected();
        Ok(affected > 0)
    }

    async fn insert_handover(&self, handover: &NewHandover) -> Result<(), TriageError> {
        if handover.markdown.trim().is_empty() {
            return Err(TriageError::new(
                TriageErrorCode::InvalidArgument,
                "handover markdown must not be blank",
            ));
        }
        sqlx::query(
            "INSERT INTO handover_notes (handover_id, session_id, created_by, markdown, citations, created_at) \
             VALUES ($1, $2, $3, $4, $5, $6)",
        )
        .bind(handover.handover_id)
        .bind(handover.session_id)
        .bind(handover.created_by)
        .bind(&handover.markdown)
        .bind(Json(&handover.citations))
        .bind(handover.created_at)
        .execute(&self.pool)
        .await
        .map_err(|err| map_db_error("insert handover", err))?;
        Ok(())
    }

    async fn list_recent_messages(
        &self,
        session_id: Uuid,
        limit: usize,
    ) -> Result<Vec<StoredMessage>, TriageError> {
        if limit == 0 {
            return Ok(Vec::new());
        }
        let capped = i64::try_from(limit.clamp(1, 200)).unwrap_or(200);
        let rows = sqlx::query(
            "SELECT message_id, session_id, turn_index, role, content, citations, created_at \
             FROM triage_messages \
             WHERE session_id = $1 \
             ORDER BY turn_index DESC, CASE role WHEN 'user' THEN 0 WHEN 'tool' THEN 1 WHEN 'assistant' THEN 2 ELSE 3 END DESC, created_at DESC, message_id DESC \
             LIMIT $2",
        )
        .bind(session_id)
        .bind(capped)
        .fetch_all(&self.pool)
        .await
        .map_err(|err| map_db_error("list recent messages", err))?;
        let mut out: Vec<StoredMessage> = rows
            .into_iter()
            .map(|row| {
                let citations: Option<Json<Value>> = row.get("citations");
                StoredMessage {
                    message_id: row.get("message_id"),
                    session_id: row.get("session_id"),
                    turn_index: row.get("turn_index"),
                    role: row.get("role"),
                    content: row.get("content"),
                    citations: citations.map(|c| c.0),
                    created_at: row.get("created_at"),
                }
            })
            .collect();
        out.reverse();
        Ok(out)
    }

    async fn list_messages(
        &self,
        session_id: Uuid,
        after_turn: Option<i32>,
    ) -> Result<Vec<StoredMessage>, TriageError> {
        let rows = sqlx::query(
            "SELECT message_id, session_id, turn_index, role, content, citations, created_at              FROM triage_messages              WHERE session_id = $1 AND ($2::int IS NULL OR turn_index > $2)              ORDER BY turn_index ASC, CASE role WHEN 'user' THEN 0 WHEN 'tool' THEN 1 WHEN 'assistant' THEN 2 ELSE 3 END ASC, created_at ASC",
        )
        .bind(session_id)
        .bind(after_turn)
        .fetch_all(&self.pool)
        .await
        .map_err(|err| map_db_error("list messages", err))?;
        Ok(rows
            .into_iter()
            .map(|row| {
                let citations: Option<Json<Value>> = row.get("citations");
                StoredMessage {
                    message_id: row.get("message_id"),
                    session_id: row.get("session_id"),
                    turn_index: row.get("turn_index"),
                    role: row.get("role"),
                    content: row.get("content"),
                    citations: citations.map(|value| value.0),
                    created_at: row.get("created_at"),
                }
            })
            .collect())
    }

    async fn latest_analysis_message(
        &self,
        session_id: Uuid,
    ) -> Result<Option<StoredMessage>, TriageError> {
        let row = sqlx::query(
            "SELECT message_id, session_id, turn_index, role, content, citations, created_at \
             FROM triage_messages \
             WHERE session_id = $1 \
               AND role = 'assistant' \
               AND citations IS NOT NULL \
               AND jsonb_typeof(citations) = 'object' \
               AND ( \
                   (jsonb_typeof(citations->'status') = 'string' \
                    AND citations->>'status' IN ('error', 'stale_version')) \
                   OR ( \
                       citations->'inherited_analysis' IS DISTINCT FROM 'true'::jsonb \
                       AND ( \
                           CASE \
                               WHEN jsonb_typeof(citations->'hits') = 'array' \
                               THEN jsonb_array_length(citations->'hits') > 0 \
                               ELSE FALSE \
                           END \
                           OR (jsonb_typeof(citations->'gap') = 'object' \
                               AND jsonb_typeof(citations->'gap'->'gap_id') = 'string' \
                               AND citations->'gap'->>'gap_id' ~* '^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$' \
                               AND jsonb_typeof(citations->'gap'->'segment') = 'string' \
                               AND citations->'gap'->>'segment' IN ('EBIS', 'RETAIL', 'WIBS', 'GENERAL') \
                               AND CASE \
                                   WHEN jsonb_typeof(citations->'gap'->'occurrence_count') = 'number' \
                                    AND citations->'gap'->>'occurrence_count' ~ '^-?[0-9]+$' \
                                   THEN (citations->'gap'->>'occurrence_count')::numeric BETWEEN -2147483648 AND 2147483647 \
                                   ELSE FALSE \
                               END) \
                       ) \
                   ) \
               ) \
             ORDER BY turn_index DESC, created_at DESC, message_id DESC \
             LIMIT 1",
        )
        .bind(session_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(|err| map_db_error("latest analysis message", err))?;
        Ok(row.map(|row| {
            let citations: Option<Json<Value>> = row.get("citations");
            StoredMessage {
                message_id: row.get("message_id"),
                session_id: row.get("session_id"),
                turn_index: row.get("turn_index"),
                role: row.get("role"),
                content: row.get("content"),
                citations: citations.map(|value| value.0),
                created_at: row.get("created_at"),
            }
        }))
    }

    async fn latest_verdict_message(
        &self,
        session_id: Uuid,
    ) -> Result<Option<StoredMessage>, TriageError> {
        let row = sqlx::query(
            "SELECT message_id, session_id, turn_index, role, content, citations, created_at \
             FROM triage_messages \
             WHERE session_id = $1 \
               AND role = 'assistant' \
               AND citations IS NOT NULL \
               AND jsonb_typeof(citations) = 'object' \
               AND citations->'verdict_followup' IS DISTINCT FROM 'true'::jsonb \
               AND ( \
                   (jsonb_typeof(citations->'status') = 'string' \
                    AND citations->>'status' IN ('error', 'stale_version')) \
                   OR ( \
                       citations->'inherited_analysis' IS DISTINCT FROM 'true'::jsonb \
                       AND ( \
                           CASE \
                               WHEN jsonb_typeof(citations->'hits') = 'array' \
                               THEN jsonb_array_length(citations->'hits') > 0 \
                               ELSE FALSE \
                           END \
                           OR (jsonb_typeof(citations->'gap') = 'object' \
                               AND jsonb_typeof(citations->'gap'->'gap_id') = 'string' \
                               AND citations->'gap'->>'gap_id' ~* '^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$' \
                               AND jsonb_typeof(citations->'gap'->'segment') = 'string' \
                               AND citations->'gap'->>'segment' IN ('EBIS', 'RETAIL', 'WIBS', 'GENERAL') \
                               AND CASE \
                                   WHEN jsonb_typeof(citations->'gap'->'occurrence_count') = 'number' \
                                    AND citations->'gap'->>'occurrence_count' ~ '^-?[0-9]+$' \
                                   THEN (citations->'gap'->>'occurrence_count')::numeric BETWEEN -2147483648 AND 2147483647 \
                                   ELSE FALSE \
                               END) \
                       ) \
                   ) \
               ) \
             ORDER BY jsonb_exists(citations, 'analysis_verified') DESC, turn_index DESC, created_at DESC, message_id DESC \
             LIMIT 1",
        )
        .bind(session_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(|err| map_db_error("latest verdict message", err))?;
        Ok(row.map(|row| {
            let citations: Option<Json<Value>> = row.get("citations");
            StoredMessage {
                message_id: row.get("message_id"),
                session_id: row.get("session_id"),
                turn_index: row.get("turn_index"),
                role: row.get("role"),
                content: row.get("content"),
                citations: citations.map(|value| value.0),
                created_at: row.get("created_at"),
            }
        }))
    }

    async fn list_for_user(
        &self,
        user_id: Uuid,
        include_closed: bool,
        limit: i64,
        cursor: Option<PageCursor>,
    ) -> Result<Page<SessionSummary>, TriageError> {
        let limit = clamp_limit(limit);
        let (cursor_ts, cursor_id) = match &cursor {
            Some(cursor) => (
                Some(cursor.timestamp()?),
                Some(Uuid::parse_str(&cursor.id).map_err(|_| invalid_cursor())?),
            ),
            None => (None, None),
        };
        let rows = sqlx::query(
            "SELECT s.session_id, s.user_id, s.segment, s.stage, s.fast_path, s.verdict_kind, \
                    s.slots, s.turn_count, s.hops, s.created_at, s.updated_at, s.closed_at, \
                    NULLIF(btrim(s.slots->>'symptom'), '') AS slot_symptom, \
                    (SELECT m.content FROM triage_messages m \
                     WHERE m.session_id = s.session_id AND m.role = 'user' \
                     ORDER BY m.turn_index ASC, m.created_at ASC, m.message_id ASC \
                     LIMIT 1) AS first_user_message \
             FROM triage_sessions s \
             WHERE s.user_id = $1 \
               AND ($2::bool OR s.closed_at IS NULL) \
               AND ($3::timestamptz IS NULL OR (s.created_at, s.session_id) < ($3::timestamptz, $4::uuid)) \
             ORDER BY s.created_at DESC, s.session_id DESC LIMIT $5",
        )
        .bind(user_id)
        .bind(include_closed)
        .bind(cursor_ts)
        .bind(cursor_id)
        .bind(limit + 1)
        .fetch_all(&self.pool)
        .await
        .map_err(|err| map_db_error("list sessions", err))?;
        Self::summary_to_page(rows, limit)
    }
}

// ---------------------------------------------------------------- in-memory fake

#[derive(Debug, Default)]
pub struct InMemorySessionRepository {
    sessions: Mutex<Vec<SessionRecord>>,
    messages: Mutex<Vec<NewMessage>>,
    handovers: Mutex<Vec<NewHandover>>,
}

impl InMemorySessionRepository {
    pub fn new() -> Self {
        Self::default()
    }

    pub async fn handovers(&self) -> Vec<NewHandover> {
        self.handovers.lock().await.clone()
    }

    pub async fn messages_for(&self, session_id: Uuid) -> Vec<NewMessage> {
        self.messages
            .lock()
            .await
            .iter()
            .filter(|message| message.session_id == session_id)
            .cloned()
            .collect()
    }
}

#[async_trait]
impl SessionRepository for InMemorySessionRepository {
    async fn create(&self, session: &NewSession) -> Result<(), TriageError> {
        let mut sessions = self.sessions.lock().await;
        if sessions
            .iter()
            .any(|existing| existing.session_id == session.session_id)
        {
            return Err(TriageError::new(
                TriageErrorCode::StageConflict,
                "session already exists",
            ));
        }
        let initial_slots = match session.segment {
            Some(segment) => serde_json::json!({ "segment": segment }),
            None => Value::Object(serde_json::Map::new()),
        };
        sessions.push(SessionRecord {
            session_id: session.session_id,
            user_id: session.user_id,
            segment: session.segment,
            stage: "INTERVIEW".to_string(),
            fast_path: false,
            verdict_kind: None,
            slots: initial_slots,
            turn_count: 0,
            hops: 0,
            ambiguous_confirmations: 0,
            session_tokens: 0,
            session_digest: None,
            created_at: session.created_at,
            updated_at: session.created_at,
            closed_at: None,
        });
        Ok(())
    }

    async fn load(&self, session_id: Uuid) -> Result<Option<SessionRecord>, TriageError> {
        Ok(self
            .sessions
            .lock()
            .await
            .iter()
            .find(|session| session.session_id == session_id)
            .cloned())
    }

    async fn count_open(&self, user_id: Uuid) -> Result<i64, TriageError> {
        Ok(self
            .sessions
            .lock()
            .await
            .iter()
            .filter(|session| session.user_id == user_id && session.closed_at.is_none())
            .count() as i64)
    }

    async fn apply_turn_with_budget(
        &self,
        session_id: Uuid,
        advance: &StageAdvance,
        budget: Option<&SessionBudgetState>,
        messages: &[NewMessage],
    ) -> Result<(), TriageError> {
        validate_stage(&advance.stage)?;
        if let Some(budget) = budget {
            validate_budget(budget)?;
        }
        if messages.len() > MAX_MESSAGES_PER_TURN {
            return Err(TriageError::new(
                TriageErrorCode::InvalidArgument,
                format!("at most {MAX_MESSAGES_PER_TURN} messages per turn"),
            ));
        }
        let mut stored = self.messages.lock().await;
        let mut user_turns: Vec<i32> = Vec::new();
        for message in messages {
            if message.role == "user" {
                if user_turns.contains(&message.turn_index) {
                    return Err(turn_in_flight());
                }
                user_turns.push(message.turn_index);
            }
        }
        for message in messages {
            validate_message(message)?;
            if message.session_id != session_id {
                return Err(TriageError::new(
                    TriageErrorCode::InvalidArgument,
                    "message belongs to a different session",
                ));
            }
            if message.role == "user"
                && stored.iter().any(|existing| {
                    existing.session_id == session_id
                        && existing.turn_index == message.turn_index
                        && existing.role == "user"
                })
            {
                return Err(turn_in_flight());
            }
        }
        let mut sessions = self.sessions.lock().await;
        let session = sessions
            .iter_mut()
            .find(|session| session.session_id == session_id)
            .ok_or_else(|| {
                TriageError::new(TriageErrorCode::SessionNotFound, "session does not exist")
            })?;
        session.stage = advance.stage.clone();
        session.fast_path = advance.fast_path;
        session.verdict_kind = advance.verdict_kind.clone();
        session.slots = advance.slots.clone();
        session.turn_count = advance.turn_count;
        session.hops = advance.hops;
        session.ambiguous_confirmations = advance.ambiguous_confirmations;
        if let Some(budget) = budget {
            session.session_tokens = budget.session_tokens;
            session.session_digest = budget.session_digest.clone();
        }
        session.updated_at = advance.updated_at;
        stored.extend(messages.iter().cloned());
        Ok(())
    }

    async fn close(&self, session_id: Uuid, closed_at: DateTime<Utc>) -> Result<bool, TriageError> {
        let mut sessions = self.sessions.lock().await;
        // Parity with SqlxSessionRepository: an unknown id is a no-op, not an error.
        let Some(session) = sessions
            .iter_mut()
            .find(|session| session.session_id == session_id)
        else {
            return Ok(false);
        };
        if session.closed_at.is_some() {
            return Ok(false);
        }
        session.closed_at = Some(closed_at);
        session.updated_at = closed_at;
        Ok(true)
    }

    async fn insert_handover(&self, handover: &NewHandover) -> Result<(), TriageError> {
        if handover.markdown.trim().is_empty() {
            return Err(TriageError::new(
                TriageErrorCode::InvalidArgument,
                "handover markdown must not be blank",
            ));
        }
        self.handovers.lock().await.push(handover.clone());
        Ok(())
    }

    async fn list_messages(
        &self,
        session_id: Uuid,
        after_turn: Option<i32>,
    ) -> Result<Vec<StoredMessage>, TriageError> {
        let mut messages: Vec<StoredMessage> = self
            .messages
            .lock()
            .await
            .iter()
            .filter(|message| message.session_id == session_id)
            .filter(|message| {
                after_turn
                    .map(|turn| message.turn_index > turn)
                    .unwrap_or(true)
            })
            .map(|message| StoredMessage {
                message_id: message.message_id,
                session_id: message.session_id,
                turn_index: message.turn_index,
                role: message.role.clone(),
                content: message.content.clone(),
                citations: message.citations.clone(),
                created_at: message.created_at,
            })
            .collect();
        messages.sort_by_key(|message| {
            (
                message.turn_index,
                role_rank(&message.role),
                message.created_at,
            )
        });
        Ok(messages)
    }

    async fn latest_analysis_message(
        &self,
        session_id: Uuid,
    ) -> Result<Option<StoredMessage>, TriageError> {
        let best = self
            .messages
            .lock()
            .await
            .iter()
            .filter(|message| {
                message.session_id == session_id
                    && message.role == "assistant"
                    && message
                        .citations
                        .as_ref()
                        .is_some_and(is_valid_analysis_citations)
            })
            .max_by(|left, right| {
                left.turn_index
                    .cmp(&right.turn_index)
                    .then_with(|| left.created_at.cmp(&right.created_at))
                    .then_with(|| left.message_id.cmp(&right.message_id))
            })
            .map(|message| StoredMessage {
                message_id: message.message_id,
                session_id: message.session_id,
                turn_index: message.turn_index,
                role: message.role.clone(),
                content: message.content.clone(),
                citations: message.citations.clone(),
                created_at: message.created_at,
            });
        Ok(best)
    }

    async fn latest_verdict_message(
        &self,
        session_id: Uuid,
    ) -> Result<Option<StoredMessage>, TriageError> {
        let best = self
            .messages
            .lock()
            .await
            .iter()
            .filter(|message| {
                message.session_id == session_id
                    && message.role == "assistant"
                    && message
                        .citations
                        .as_ref()
                        .is_some_and(is_valid_verdict_citations)
            })
            .max_by(|left, right| {
                let left_issued = left
                    .citations
                    .as_ref()
                    .is_some_and(has_analysis_verified_key);
                let right_issued = right
                    .citations
                    .as_ref()
                    .is_some_and(has_analysis_verified_key);
                left_issued
                    .cmp(&right_issued)
                    .then_with(|| left.turn_index.cmp(&right.turn_index))
                    .then_with(|| left.created_at.cmp(&right.created_at))
                    .then_with(|| left.message_id.cmp(&right.message_id))
            })
            .map(|message| StoredMessage {
                message_id: message.message_id,
                session_id: message.session_id,
                turn_index: message.turn_index,
                role: message.role.clone(),
                content: message.content.clone(),
                citations: message.citations.clone(),
                created_at: message.created_at,
            });
        Ok(best)
    }

    async fn list_for_user(
        &self,
        user_id: Uuid,
        include_closed: bool,
        limit: i64,
        cursor: Option<PageCursor>,
    ) -> Result<Page<SessionSummary>, TriageError> {
        let limit = clamp_limit(limit);
        let cursor_key = match &cursor {
            Some(cursor) => Some((
                cursor.timestamp()?,
                Uuid::parse_str(&cursor.id).map_err(|_| invalid_cursor())?,
            )),
            None => None,
        };
        let sessions = self.sessions.lock().await;
        let messages = self.messages.lock().await;
        let mut items: Vec<SessionSummary> = sessions
            .iter()
            .filter(|session| session.user_id == user_id)
            .filter(|session| include_closed || session.closed_at.is_none())
            .map(|session| {
                let slot_symptom = session.slots.get("symptom").and_then(|v| v.as_str());
                let preview = slot_symptom.and_then(build_session_preview).or_else(|| {
                    messages
                        .iter()
                        .filter(|m| m.session_id == session.session_id && m.role == "user")
                        .min_by(|a, b| {
                            a.turn_index
                                .cmp(&b.turn_index)
                                .then_with(|| a.created_at.cmp(&b.created_at))
                                .then_with(|| a.message_id.cmp(&b.message_id))
                        })
                        .and_then(|m| build_session_preview(&m.content))
                });
                SessionSummary {
                    session_id: session.session_id,
                    stage: session.stage.clone(),
                    segment: session.segment,
                    turn_count: session.turn_count,
                    created_at: session.created_at,
                    updated_at: session.updated_at,
                    closed_at: session.closed_at,
                    title: preview.clone(),
                    symptom_preview: preview,
                }
            })
            .filter(|summary| match &cursor_key {
                Some((timestamp, id)) => {
                    summary.created_at < *timestamp
                        || (summary.created_at == *timestamp && summary.session_id < *id)
                }
                None => true,
            })
            .collect();
        drop(messages);
        drop(sessions);
        items.sort_by(|left, right| {
            right.created_at.cmp(&left.created_at).then_with(|| {
                right
                    .session_id
                    .to_string()
                    .cmp(&left.session_id.to_string())
            })
        });
        let next_cursor = if items.len() as i64 > limit {
            items.truncate(limit as usize);
            items
                .last()
                .map(|last| PageCursor::new(last.created_at, last.session_id.to_string()).encode())
        } else {
            None
        };
        Ok(Page::new(items, next_cursor))
    }
}

#[cfg(test)]
mod budget_persistence_tests {
    use super::*;
    use serde_json::json;

    #[tokio::test]
    async fn in_memory_session_repository_persists_and_validates_budget_and_digest() {
        let repo = InMemorySessionRepository::new();
        let session_id = Uuid::new_v4();
        let user_id = Uuid::new_v4();
        let now = Utc::now();
        repo.create(&NewSession {
            session_id,
            user_id,
            segment: Some(SopSegment::Ebis),
            created_at: now,
        })
        .await
        .expect("create");

        let created = repo.load(session_id).await.expect("load").expect("row");
        assert_eq!(created.session_tokens, 0);
        assert_eq!(created.session_digest, None);

        let advance = StageAdvance {
            stage: "CONFIRM".to_string(),
            fast_path: false,
            verdict_kind: None,
            slots: json!({ "segment": "EBIS" }),
            turn_count: 1,
            hops: 0,
            ambiguous_confirmations: 0,
            updated_at: now,
        };
        let digest = json!({ "bullets": ["turn 1 (INTERVIEW): user - error ORA-00942"] });
        repo.apply_turn_with_budget(
            session_id,
            &advance,
            Some(&SessionBudgetState {
                session_tokens: 1_234,
                session_digest: Some(digest.clone()),
            }),
            &[],
        )
        .await
        .expect("apply_turn_with_budget");

        let loaded = repo.load(session_id).await.expect("load").expect("row");
        assert_eq!(loaded.session_tokens, 1_234);
        assert_eq!(loaded.session_digest, Some(digest.clone()));

        // Calling apply_turn (budget = None) preserves existing session_tokens & session_digest.
        repo.apply_turn(session_id, &advance, &[])
            .await
            .expect("apply_turn");
        let preserved = repo.load(session_id).await.expect("load").expect("row");
        assert_eq!(preserved.session_tokens, 1_234);
        assert_eq!(preserved.session_digest, Some(digest));

        // Negative session_tokens or non-object session_digest fail validation.
        let neg_err = repo
            .apply_turn_with_budget(
                session_id,
                &advance,
                Some(&SessionBudgetState {
                    session_tokens: -1,
                    session_digest: None,
                }),
                &[],
            )
            .await
            .expect_err("negative tokens");
        assert_eq!(neg_err.code, TriageErrorCode::InvalidArgument);

        let bad_digest = repo
            .apply_turn_with_budget(
                session_id,
                &advance,
                Some(&SessionBudgetState {
                    session_tokens: 10,
                    session_digest: Some(json!(["not-an-object"])),
                }),
                &[],
            )
            .await
            .expect_err("non-object digest");
        assert_eq!(bad_digest.code, TriageErrorCode::InvalidArgument);
    }
}
