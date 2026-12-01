//! Gate: cryptographic tool receipts (spec §6.5).

use std::sync::Arc;

use serde_json::json;
use sop_core::sha256_bytes;
use triage_engine::agent::receipts::{canonical_json, scrub_json, ReceiptChain, ReceiptInput};
use triage_engine::{AuditEventKind, InMemoryAuditSink};
use uuid::Uuid;

#[tokio::test]
async fn receipt_hashes_are_deterministic_and_chained() {
    let args = json!({ "query": "ORA-00942", "password": "hunter2" });
    let audit = Arc::new(InMemoryAuditSink::new());
    let mut chain = ReceiptChain::new(audit.clone());
    let first = chain
        .record(ReceiptInput {
            tool_name: "sop_search",
            step: 1,
            actor_user_id: None,
            arguments: &args,
            observed_result: "two chunks",
            full_result: "two chunks",
            full_result_sha256: None,
            duration_ms: 12,
            is_error: false,
            truncated: false,
        })
        .await
        .expect("first receipt");
    assert_eq!(first.receipt_seq, 1);
    assert_eq!(first.prev_hash, None);
    assert_eq!(
        first.args_sha256,
        sha256_bytes(canonical_json(&scrub_json(&args)).as_bytes())
    );
    assert_ne!(first.args_sha256, sha256_bytes(args.to_string().as_bytes()));

    let second = chain
        .record(ReceiptInput {
            tool_name: "sop_search",
            step: 2,
            actor_user_id: None,
            arguments: &json!({ "query": "next" }),
            observed_result: "one chunk",
            full_result: "one chunk",
            full_result_sha256: None,
            duration_ms: 3,
            is_error: false,
            truncated: false,
        })
        .await
        .expect("second receipt");
    assert_eq!(second.receipt_seq, 2);
    assert_eq!(
        second.prev_hash.as_deref(),
        Some(first.receipt_hash.as_str())
    );
    assert_ne!(second.receipt_hash, first.receipt_hash);
    assert_eq!(chain.next_seq(), 3);
    assert_eq!(chain.prev_hash(), Some(second.receipt_hash.as_str()));

    // The same first call on a fresh chain produces the same hash: no clock, no pointer.
    let second_audit = Arc::new(InMemoryAuditSink::new());
    let mut second_chain = ReceiptChain::new(second_audit);
    let replay = second_chain
        .record(ReceiptInput {
            tool_name: "sop_search",
            step: 1,
            actor_user_id: None,
            arguments: &args,
            observed_result: "two chunks",
            full_result: "two chunks",
            full_result_sha256: None,
            duration_ms: 12,
            is_error: false,
            truncated: false,
        })
        .await
        .expect("replay receipt");
    assert_eq!(replay.receipt_hash, first.receipt_hash);
}

#[tokio::test]
async fn receipts_audit_hashes_not_secrets() {
    let args = json!({ "query": "ORA-00942", "db_password": "s3cret-value" });
    let actor = Uuid::new_v4();
    let audit = Arc::new(InMemoryAuditSink::new());
    let mut chain = ReceiptChain::new(audit.clone());
    chain
        .record(ReceiptInput {
            tool_name: "sop_search",
            step: 1,
            actor_user_id: Some(actor),
            arguments: &args,
            observed_result: "result with token=abc123",
            full_result: "result with token=abc123 and more",
            full_result_sha256: None,
            duration_ms: 1,
            is_error: true,
            truncated: true,
        })
        .await
        .expect("receipt");

    let events = audit.events().await;
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].kind, AuditEventKind::ToolReceipt);
    assert_eq!(events[0].actor_user_id, Some(actor));
    let serialized = serde_json::to_string(&events[0].detail).expect("detail");
    assert!(!serialized.contains("s3cret-value"));
    assert!(!serialized.contains("abc123"));
    assert_eq!(events[0].detail["truncated"], true);
    assert_eq!(events[0].detail["is_error"], true);
    assert_eq!(events[0].detail["prev_hash"], json!(null));
}

#[tokio::test]
async fn truncated_and_full_results_hash_separately() {
    let audit = Arc::new(InMemoryAuditSink::new());
    let mut chain = ReceiptChain::new(audit);
    let receipt = chain
        .record(ReceiptInput {
            tool_name: "sop_search",
            step: 1,
            actor_user_id: None,
            arguments: &json!({ "query": "x" }),
            observed_result: "first 8 KiB",
            full_result: "first 8 KiB plus the truncated tail",
            full_result_sha256: None,
            duration_ms: 5,
            is_error: false,
            truncated: true,
        })
        .await
        .expect("receipt");
    assert_ne!(receipt.result_sha256, receipt.full_result_sha256);
    assert!(receipt.truncated);
    assert!(!receipt.is_error);
}

#[tokio::test]
async fn a_provided_full_result_hash_is_used_verbatim() {
    let full = "x".repeat(4_096);
    let full_hash = sha256_bytes(full.as_bytes());
    let audit = Arc::new(InMemoryAuditSink::new());
    let mut chain = ReceiptChain::new(audit);
    let receipt = chain
        .record(ReceiptInput {
            tool_name: "sop_search",
            step: 1,
            actor_user_id: None,
            arguments: &json!({ "query": "x" }),
            observed_result: "first 8 KiB",
            full_result: "first 8 KiB",
            full_result_sha256: Some(&full_hash),
            duration_ms: 5,
            is_error: false,
            truncated: true,
        })
        .await
        .expect("receipt");
    assert_eq!(receipt.full_result_sha256, full_hash);
    assert!(receipt.truncated);
}
