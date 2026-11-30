//! Append-only, hash-chained audit log (spec §4.3).
//!
//! `recorded_at` is generated in Rust, truncated to milliseconds, hashed as that exact value
//! and bound to the INSERT, so a verifier can recompute every hash from the stored row.
//! `record_hash = sha256(prev_hash || LF || event_type || LF || recorded_at_millis || LF ||
//! actor || LF || session || LF || request_id || LF || canonical_json(payload))`.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::sync::Arc;

use async_trait::async_trait;
use chrono::{DateTime, SecondsFormat, Timelike, Utc};
use serde_json::Value;
use sha2::{Digest, Sha256};
use tokio::sync::Mutex;
use uuid::Uuid;

use crate::error::{TriageError, TriageErrorCode};

pub const REQUEST_ID_MAX_LEN: usize = 128;
/// Advisory-lock namespace for the audit chain (2-arg `pg_advisory_xact_lock`).
pub const AUDIT_LOCK_NS: i32 = 1;
/// Logical lock key; the store binds it as `hashtext($2)`.
pub const CHAIN_LOCK_NAME: &str = "ykztir.audit_log.chain";

fn internal(message: impl Into<String>) -> TriageError {
    TriageError::new(TriageErrorCode::Internal, message)
}

pub fn genesis_hash() -> String {
    "0".repeat(64)
}

/// Truncates to millisecond precision (`trunc_subsecs(3)` equivalent).
pub fn truncate_to_millis(timestamp: DateTime<Utc>) -> Result<DateTime<Utc>, TriageError> {
    let millis = (timestamp.timestamp_subsec_nanos() / 1_000_000) * 1_000_000;
    timestamp
        .with_nanosecond(millis)
        .ok_or_else(|| internal("audit timestamp is out of range"))
}

fn format_timestamp(timestamp: DateTime<Utc>) -> String {
    timestamp.to_rfc3339_opts(SecondsFormat::Millis, true)
}

/// Recursively scrubs every string leaf with the shared `sop_core` scrubber so a pasted
/// credential can never enter the audit table or its hash (CONSTRAINTS.md Floor #4 / Gate #7).
pub fn scrub_value(value: &Value) -> Value {
    match value {
        Value::String(text) => Value::String(sop_core::scrub_secrets(text)),
        Value::Array(items) => Value::Array(items.iter().map(scrub_value).collect()),
        Value::Object(map) => Value::Object(
            map.iter()
                .map(|(key, item)| (key.clone(), scrub_value(item)))
                .collect(),
        ),
        other => other.clone(),
    }
}

/// Deterministic serializer written explicitly over `BTreeMap` so the bytes stay stable even
/// if another crate enables `serde_json/preserve_order` later.
fn canonical_json(value: &Value) -> Result<String, TriageError> {
    let mut out = String::new();
    write_canonical(value, &mut out)?;
    Ok(out)
}

fn write_canonical(value: &Value, out: &mut String) -> Result<(), TriageError> {
    match value {
        Value::Null => out.push_str("null"),
        Value::Bool(flag) => out.push_str(if *flag { "true" } else { "false" }),
        Value::Number(number) => out.push_str(&number.to_string()),
        Value::String(text) => {
            let encoded = serde_json::to_string(text).map_err(|err| {
                internal(format!("audit payload string is not serialisable: {err}"))
            })?;
            out.push_str(&encoded);
        }
        Value::Array(items) => {
            out.push('[');
            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                write_canonical(item, out)?;
            }
            out.push(']');
        }
        Value::Object(map) => {
            let sorted: BTreeMap<&str, &Value> =
                map.iter().map(|(key, item)| (key.as_str(), item)).collect();
            out.push('{');
            for (index, (key, item)) in sorted.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                let encoded_key = serde_json::to_string(key).map_err(|err| {
                    internal(format!("audit payload key is not serialisable: {err}"))
                })?;
                out.push_str(&encoded_key);
                out.push(':');
                write_canonical(item, out)?;
            }
            out.push('}');
        }
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq)]
pub struct AuditAppend {
    pub event_type: String,
    pub actor_user_id: Option<Uuid>,
    pub session_id: Option<Uuid>,
    pub request_id: String,
    pub payload: Value,
}

impl AuditAppend {
    pub fn new(event_type: impl Into<String>, request_id: impl Into<String>) -> Self {
        Self {
            event_type: event_type.into(),
            actor_user_id: None,
            session_id: None,
            request_id: request_id.into(),
            payload: Value::Object(serde_json::Map::new()),
        }
    }

    pub fn with_actor(mut self, actor_user_id: Option<Uuid>) -> Self {
        self.actor_user_id = actor_user_id;
        self
    }

    pub fn with_session(mut self, session_id: Option<Uuid>) -> Self {
        self.session_id = session_id;
        self
    }

    pub fn with_payload(mut self, payload: Value) -> Self {
        self.payload = payload;
        self
    }

    pub fn validate(&self) -> Result<(), TriageError> {
        if self.event_type.trim().is_empty()
            || self.event_type != self.event_type.trim()
            || self
                .event_type
                .chars()
                .any(|ch| ch.is_whitespace() || ch.is_control())
        {
            return Err(TriageError::new(
                TriageErrorCode::InvalidArgument,
                "audit event_type must be a trimmed token without whitespace or control characters",
            ));
        }
        if self.request_id.trim().is_empty()
            || self.request_id != self.request_id.trim()
            || self.request_id.len() > REQUEST_ID_MAX_LEN
            || self.request_id.chars().any(char::is_whitespace)
        {
            return Err(TriageError::new(
                TriageErrorCode::InvalidArgument,
                format!("audit request_id must be trimmed and 1..={REQUEST_ID_MAX_LEN} bytes"),
            ));
        }
        if !self.payload.is_object() {
            return Err(TriageError::new(
                TriageErrorCode::InvalidArgument,
                "audit payload must be a JSON object",
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct AuditRecord {
    pub seq: i64,
    pub recorded_at: DateTime<Utc>,
    pub event_type: String,
    pub actor_user_id: Option<Uuid>,
    pub session_id: Option<Uuid>,
    pub request_id: String,
    pub payload: Value,
    pub prev_hash: String,
    pub record_hash: String,
}

/// Builds a record (without `seq`, which the store assigns) from the chain head.
pub fn build_record(
    prev_hash: &str,
    append: &AuditAppend,
    recorded_at: DateTime<Utc>,
) -> Result<AuditRecord, TriageError> {
    append.validate()?;
    let recorded_at = truncate_to_millis(recorded_at)?;
    // Defence in depth: the payload is scrubbed here, before it is hashed or stored.
    let payload = scrub_value(&append.payload);
    let record_hash = compute_record_hash(
        prev_hash,
        &append.event_type,
        recorded_at,
        append.actor_user_id,
        append.session_id,
        &append.request_id,
        &payload,
    )?;
    Ok(AuditRecord {
        seq: 0,
        recorded_at,
        event_type: append.event_type.clone(),
        actor_user_id: append.actor_user_id,
        session_id: append.session_id,
        request_id: append.request_id.clone(),
        payload,
        prev_hash: prev_hash.to_string(),
        record_hash,
    })
}

pub fn compute_record_hash(
    prev_hash: &str,
    event_type: &str,
    recorded_at: DateTime<Utc>,
    actor_user_id: Option<Uuid>,
    session_id: Option<Uuid>,
    request_id: &str,
    payload: &Value,
) -> Result<String, TriageError> {
    let mut material = String::new();
    let _ = writeln!(material, "{prev_hash}");
    let _ = writeln!(material, "{event_type}");
    let _ = writeln!(material, "{}", format_timestamp(recorded_at));
    let _ = writeln!(
        material,
        "{}",
        actor_user_id.map(|id| id.to_string()).unwrap_or_default()
    );
    let _ = writeln!(
        material,
        "{}",
        session_id.map(|id| id.to_string()).unwrap_or_default()
    );
    let _ = writeln!(material, "{request_id}");
    let _ = write!(material, "{}", canonical_json(payload)?);
    Ok(hex_sha256(material.as_bytes()))
}

pub fn hex_sha256(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for byte in digest {
        let _ = write!(&mut out, "{byte:02x}");
    }
    out
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuditVerifyReport {
    pub checked: u64,
    pub first_broken_seq: Option<i64>,
    pub head_hash: Option<String>,
}

/// Recomputes the chain over `records` (already ordered by seq) starting from `anchor`
/// (the `record_hash` of the row immediately before the first record, or genesis).
/// Recomputes the chain over `records` starting at `from_seq`, using `anchor` (the
/// `record_hash` of the row immediately before `from_seq`, or genesis when `from_seq == 1`).
///
/// Detects: a hash mismatch, a `prev_hash` mismatch, and a missing row anywhere in
/// `[from_seq, ...]` (seq continuity). An empty input reports `checked: 0` and
/// `head_hash: None` so callers cannot mistake "nothing verified" for a valid head.
pub fn verify_records(
    records: &[AuditRecord],
    anchor: Option<&str>,
    from_seq: i64,
) -> AuditVerifyReport {
    if records.is_empty() {
        return AuditVerifyReport {
            checked: 0,
            first_broken_seq: None,
            head_hash: None,
        };
    }
    let mut previous = anchor.map(str::to_string).unwrap_or_else(genesis_hash);
    let mut checked = 0;
    let mut first_broken_seq = None;
    for (index, record) in records.iter().enumerate() {
        let expected_seq = from_seq + index as i64;
        if record.seq != expected_seq {
            first_broken_seq = Some(expected_seq);
            break;
        }
        let expected = compute_record_hash(
            &previous,
            &record.event_type,
            record.recorded_at,
            record.actor_user_id,
            record.session_id,
            &record.request_id,
            &record.payload,
        );
        let matches = match expected {
            Ok(expected) => expected == record.record_hash,
            Err(_) => false,
        };
        if !matches || record.prev_hash != previous {
            first_broken_seq = Some(record.seq);
            break;
        }
        previous = record.record_hash.clone();
        checked += 1;
    }
    AuditVerifyReport {
        checked,
        first_broken_seq,
        head_hash: if checked == 0 { None } else { Some(previous) },
    }
}

/// Storage port. Both the PostgreSQL adapter and the in-memory fake keep the chain rule.
#[async_trait]
pub trait AuditStore: Send + Sync {
    /// Appends one record, serialised against concurrent appends, and returns its seq.
    async fn append_chained(
        &self,
        append: AuditAppend,
        recorded_at: DateTime<Utc>,
    ) -> Result<i64, TriageError>;
    async fn fetch_range(
        &self,
        from_seq: i64,
        to_seq: i64,
    ) -> Result<Vec<AuditRecord>, TriageError>;
    async fn record_hash_at(&self, seq: i64) -> Result<Option<String>, TriageError>;
    async fn head(&self) -> Result<Option<(i64, String)>, TriageError>;
}

pub struct AuditChain<S: AuditStore> {
    store: Arc<S>,
}

impl<S: AuditStore> AuditChain<S> {
    pub fn new(store: Arc<S>) -> Self {
        Self { store }
    }

    pub fn store(&self) -> &Arc<S> {
        &self.store
    }

    /// Appends one event with a millisecond timestamp generated here.
    pub async fn append(&self, append: AuditAppend) -> Result<i64, TriageError> {
        let recorded_at = truncate_to_millis(Utc::now())?;
        self.store.append_chained(append, recorded_at).await
    }

    /// Verifies `[from_seq, to_seq]` (or to the head when `to_seq` is None). When
    /// `from_seq > 1` the anchor is the `record_hash` of `from_seq - 1`.
    pub async fn verify(
        &self,
        from_seq: i64,
        to_seq: Option<i64>,
    ) -> Result<AuditVerifyReport, TriageError> {
        if from_seq < 1 {
            return Err(TriageError::new(
                TriageErrorCode::InvalidArgument,
                "from_seq must be >= 1",
            ));
        }
        let upper = match to_seq {
            Some(value) => value,
            None => self
                .store
                .head()
                .await?
                .map(|(seq, _)| seq)
                .unwrap_or(from_seq),
        };
        if upper < from_seq {
            return Ok(AuditVerifyReport {
                checked: 0,
                first_broken_seq: None,
                head_hash: None,
            });
        }
        let records = self.store.fetch_range(from_seq, upper).await?;
        let anchor = if from_seq <= 1 {
            None
        } else {
            match self.store.record_hash_at(from_seq - 1).await? {
                Some(hash) => Some(hash),
                None if records.is_empty() => None,
                // A later row exists but the anchor does not: rows were deleted.
                None => {
                    return Ok(AuditVerifyReport {
                        checked: 0,
                        first_broken_seq: Some(from_seq - 1),
                        head_hash: None,
                    });
                }
            }
        };
        Ok(verify_records(&records, anchor.as_deref(), from_seq))
    }
}

/// Offline store used by tests; enforces append-only by refusing to rewrite rows.
#[derive(Debug, Default)]
pub struct InMemoryAuditStore {
    records: Mutex<Vec<AuditRecord>>,
}

impl InMemoryAuditStore {
    pub fn new() -> Self {
        Self::default()
    }

    pub async fn all(&self) -> Vec<AuditRecord> {
        self.records.lock().await.clone()
    }

    /// Test-only tamper helper: rewrites the payload of an existing row without touching its
    /// hash, which `verify` must detect.
    pub async fn tamper_payload(&self, seq: i64, payload: Value) -> bool {
        let mut records = self.records.lock().await;
        match records.iter_mut().find(|record| record.seq == seq) {
            Some(record) => {
                record.payload = payload;
                true
            }
            None => false,
        }
    }
}

#[async_trait]
impl AuditStore for InMemoryAuditStore {
    async fn append_chained(
        &self,
        append: AuditAppend,
        recorded_at: DateTime<Utc>,
    ) -> Result<i64, TriageError> {
        let mut records = self.records.lock().await;
        let prev_hash = records
            .last()
            .map(|record| record.record_hash.clone())
            .unwrap_or_else(genesis_hash);
        let mut record = build_record(&prev_hash, &append, recorded_at)?;
        record.seq = records.len() as i64 + 1;
        let seq = record.seq;
        records.push(record);
        Ok(seq)
    }

    async fn fetch_range(
        &self,
        from_seq: i64,
        to_seq: i64,
    ) -> Result<Vec<AuditRecord>, TriageError> {
        Ok(self
            .records
            .lock()
            .await
            .iter()
            .filter(|record| record.seq >= from_seq && record.seq <= to_seq)
            .cloned()
            .collect())
    }

    async fn record_hash_at(&self, seq: i64) -> Result<Option<String>, TriageError> {
        Ok(self
            .records
            .lock()
            .await
            .iter()
            .find(|record| record.seq == seq)
            .map(|record| record.record_hash.clone()))
    }

    async fn head(&self) -> Result<Option<(i64, String)>, TriageError> {
        Ok(self
            .records
            .lock()
            .await
            .last()
            .map(|record| (record.seq, record.record_hash.clone())))
    }
}
