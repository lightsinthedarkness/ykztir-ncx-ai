//! Cryptographic tool receipts (spec §6.5).
//!
//! Every executed tool call appends one receipt to the audit sink with deterministic
//! argument/result hashes and a prev_hash chain. Only hashes and metadata are written:
//! the arguments and the result are scrubbed first, and their text never reaches the audit
//! record.

use std::sync::Arc;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sop_core::{scrub_secrets, sha256_bytes, REDACTED_SECRET};
use uuid::Uuid;

use crate::audit::{AuditEvent, AuditEventKind, AuditSink};
use crate::error::TriageError;

/// Domain separator so a receipt hash cannot be confused with any other sha256 use.
pub const RECEIPT_HASH_DOMAIN: &str = "ykztir-tool-receipt-v1";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ToolReceipt {
    pub receipt_seq: i64,
    pub tool_name: String,
    pub step: u32,
    pub args_sha256: String,
    pub result_sha256: String,
    pub full_result_sha256: String,
    pub duration_ms: u64,
    pub is_error: bool,
    pub truncated: bool,
    pub prev_hash: Option<String>,
    pub receipt_hash: String,
}

/// One tool call to record. A struct keeps the public API free of long argument lists.
#[derive(Debug, Clone, Copy)]
pub struct ReceiptInput<'a> {
    pub tool_name: &'a str,
    pub step: u32,
    /// Caller attribution for the audit record; the account that triggered the tool call.
    pub actor_user_id: Option<Uuid>,
    pub arguments: &'a Value,
    /// The possibly-truncated result handed back to the model.
    pub observed_result: &'a str,
    /// The untouched result, before the 8 KB truncation.
    pub full_result: &'a str,
    /// Hash of a full result the caller still holds separately (the executor already
    /// truncated the text handed to the loop). When absent the hash is derived from
    /// `full_result`.
    pub full_result_sha256: Option<&'a str>,
    pub duration_ms: u64,
    pub is_error: bool,
    pub truncated: bool,
}

struct ReceiptMaterial<'a> {
    receipt_seq: i64,
    tool_name: &'a str,
    step: u32,
    args_sha256: &'a str,
    result_sha256: &'a str,
    full_result_sha256: &'a str,
    duration_ms: u64,
    is_error: bool,
    truncated: bool,
    prev_hash: Option<&'a str>,
}

/// Appends receipts to one audit sink and keeps the chain head.
pub struct ReceiptChain {
    sink: Arc<dyn AuditSink>,
    next_seq: i64,
    prev_hash: Option<String>,
}

impl ReceiptChain {
    pub fn new(sink: Arc<dyn AuditSink>) -> Self {
        Self {
            sink,
            next_seq: 1,
            prev_hash: None,
        }
    }

    pub fn next_seq(&self) -> i64 {
        self.next_seq
    }

    pub fn prev_hash(&self) -> Option<&str> {
        self.prev_hash.as_deref()
    }

    /// Records one tool call. Both result strings are scrubbed before hashing.
    pub async fn record(&mut self, input: ReceiptInput<'_>) -> Result<ToolReceipt, TriageError> {
        let scrubbed_arguments = scrub_json(input.arguments);
        let args_sha256 = sha256_bytes(canonical_json(&scrubbed_arguments).as_bytes());
        let observed = scrub_secrets(input.observed_result);
        let full = scrub_secrets(input.full_result);
        let result_sha256 = sha256_bytes(observed.as_bytes());
        let full_result_sha256 = match input.full_result_sha256 {
            Some(hash) => hash.to_string(),
            None => sha256_bytes(full.as_bytes()),
        };
        let receipt_seq = self.next_seq;
        let prev_hash = self.prev_hash.clone();
        let material = ReceiptMaterial {
            receipt_seq,
            tool_name: input.tool_name,
            step: input.step,
            args_sha256: &args_sha256,
            result_sha256: &result_sha256,
            full_result_sha256: &full_result_sha256,
            duration_ms: input.duration_ms,
            is_error: input.is_error,
            truncated: input.truncated,
            prev_hash: prev_hash.as_deref(),
        };
        let receipt_hash = compute_receipt_hash(&material);
        self.sink
            .append(
                AuditEvent::new(
                    AuditEventKind::ToolReceipt,
                    input.actor_user_id,
                    serde_json::json!({
                        "tool_name": input.tool_name,
                        "step": input.step,
                        "receipt_seq": receipt_seq,
                        "args_sha256": args_sha256,
                        "result_sha256": result_sha256,
                        "full_result_sha256": full_result_sha256,
                        "duration_ms": input.duration_ms,
                        "is_error": input.is_error,
                        "truncated": input.truncated,
                        "prev_hash": prev_hash,
                        "receipt_hash": receipt_hash,
                    }),
                )
                .with_request_id(format!("tool-receipt-{receipt_seq}")),
            )
            .await?;
        let receipt = ToolReceipt {
            receipt_seq,
            tool_name: input.tool_name.to_string(),
            step: input.step,
            args_sha256,
            result_sha256,
            full_result_sha256,
            duration_ms: input.duration_ms,
            is_error: input.is_error,
            truncated: input.truncated,
            prev_hash,
            receipt_hash,
        };
        self.next_seq += 1;
        self.prev_hash = Some(receipt.receipt_hash.clone());
        Ok(receipt)
    }
}

/// Hashes are computed over scrubbed text, so a secret never changes a receipt.
///
/// The text scrubber needs the `key=` shape, so a JSON object is redacted by key as well:
/// a password/token field never reaches a hash or the audit record.
pub fn scrub_json(value: &Value) -> Value {
    match value {
        Value::String(text) => Value::String(scrub_secrets(text)),
        Value::Array(items) => Value::Array(items.iter().map(scrub_json).collect()),
        Value::Object(map) => Value::Object(
            map.iter()
                .map(|(key, item)| {
                    let scrubbed = if is_secret_key(key) {
                        Value::String(REDACTED_SECRET.to_string())
                    } else {
                        scrub_json(item)
                    };
                    (key.clone(), scrubbed)
                })
                .collect(),
        ),
        other => other.clone(),
    }
}

fn is_secret_key(key: &str) -> bool {
    let lower = key.to_ascii_lowercase();
    const MARKERS: [&str; 9] = [
        "password",
        "passwd",
        "pwd",
        "secret",
        "token",
        "api_key",
        "apikey",
        "private_key",
        "access_key",
    ];
    lower == "key" || MARKERS.iter().any(|marker| lower.contains(marker))
}

/// Deterministic JSON: object keys sorted at every level, no whitespace.
pub fn canonical_json(value: &Value) -> String {
    let mut out = String::new();
    write_canonical(value, &mut out);
    out
}

fn write_canonical(value: &Value, out: &mut String) {
    match value {
        Value::Object(map) => {
            out.push('{');
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            for (index, key) in keys.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                if let Ok(encoded) = serde_json::to_string(key) {
                    out.push_str(&encoded);
                }
                out.push(':');
                if let Some(item) = map.get(*key) {
                    write_canonical(item, out);
                }
            }
            out.push('}');
        }
        Value::Array(items) => {
            out.push('[');
            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                write_canonical(item, out);
            }
            out.push(']');
        }
        other => {
            if let Ok(encoded) = serde_json::to_string(other) {
                out.push_str(&encoded);
            }
        }
    }
}

fn compute_receipt_hash(material: &ReceiptMaterial<'_>) -> String {
    let body = serde_json::json!({
        "domain": RECEIPT_HASH_DOMAIN,
        "receipt_seq": material.receipt_seq,
        "tool_name": material.tool_name,
        "step": material.step,
        "args_sha256": material.args_sha256,
        "result_sha256": material.result_sha256,
        "full_result_sha256": material.full_result_sha256,
        "duration_ms": material.duration_ms,
        "is_error": material.is_error,
        "truncated": material.truncated,
        "prev_hash": material.prev_hash,
    });
    sha256_bytes(canonical_json(&body).as_bytes())
}
