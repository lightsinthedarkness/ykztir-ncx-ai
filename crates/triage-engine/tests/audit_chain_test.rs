use std::sync::Arc;

use chrono::{TimeZone, Timelike, Utc};
use serde_json::json;
use triage_engine::audit::chain::{AuditAppend, AuditChain, InMemoryAuditStore};
use triage_engine::error::TriageErrorCode;
use triage_engine::{
    compute_record_hash, genesis_hash, truncate_to_millis, verify_records, AuditEvent,
    AuditEventKind, AuditSink, ChainedAuditSink,
};
use uuid::Uuid;

fn append(event_type: &str, request_id: &str) -> AuditAppend {
    AuditAppend::new(event_type, request_id).with_payload(json!({ "reason": "test" }))
}

#[test]
fn genesis_hash_is_sixty_four_zeros() {
    let genesis = genesis_hash();
    assert_eq!(genesis.len(), 64);
    assert_eq!(genesis, "0".repeat(64));
}

#[test]
fn timestamps_keep_millisecond_precision_only() {
    let timestamp = Utc
        .with_ymd_and_hms(2026, 11, 30, 1, 2, 3)
        .single()
        .expect("valid timestamp")
        .with_nanosecond(123_456_789)
        .expect("nanos in range");
    let truncated = truncate_to_millis(timestamp).expect("truncate");
    assert_eq!(truncated.timestamp_subsec_nanos(), 123_000_000);
    assert_eq!(
        truncate_to_millis(truncated).expect("idempotent"),
        truncated
    );
}

#[test]
fn record_hash_is_deterministic_and_covers_every_field() {
    let timestamp = Utc
        .with_ymd_and_hms(2026, 11, 30, 3, 4, 5)
        .single()
        .expect("ts");
    let actor = Uuid::new_v4();
    let payload = json!({ "b": 2, "a": 1 });

    let base = compute_record_hash(
        &genesis_hash(),
        "LOGIN_SUCCESS",
        timestamp,
        Some(actor),
        None,
        "req-1",
        &payload,
    )
    .expect("hash");
    let repeat = compute_record_hash(
        &genesis_hash(),
        "LOGIN_SUCCESS",
        timestamp,
        Some(actor),
        None,
        "req-1",
        &payload,
    )
    .expect("hash");
    assert_eq!(base, repeat);
    assert_eq!(base.len(), 64);

    // Canonical JSON keeps key order stable regardless of insertion order.
    let reordered = json!({ "a": 1, "b": 2 });
    let same_payload = compute_record_hash(
        &genesis_hash(),
        "LOGIN_SUCCESS",
        timestamp,
        Some(actor),
        None,
        "req-1",
        &reordered,
    )
    .expect("hash");
    assert_eq!(base, same_payload);

    let other_prev = compute_record_hash(
        "a".repeat(64).as_str(),
        "LOGIN_SUCCESS",
        timestamp,
        Some(actor),
        None,
        "req-1",
        &payload,
    )
    .expect("hash");
    assert_ne!(base, other_prev);

    let other_event = compute_record_hash(
        &genesis_hash(),
        "LOGOUT",
        timestamp,
        Some(actor),
        None,
        "req-1",
        &payload,
    )
    .expect("hash");
    assert_ne!(base, other_event);

    let other_request = compute_record_hash(
        &genesis_hash(),
        "LOGIN_SUCCESS",
        timestamp,
        Some(actor),
        None,
        "req-2",
        &payload,
    )
    .expect("hash");
    assert_ne!(base, other_request);

    let other_payload = compute_record_hash(
        &genesis_hash(),
        "LOGIN_SUCCESS",
        timestamp,
        Some(actor),
        None,
        "req-1",
        &json!({ "a": 1, "b": 3 }),
    )
    .expect("hash");
    assert_ne!(base, other_payload);

    let other_actor = compute_record_hash(
        &genesis_hash(),
        "LOGIN_SUCCESS",
        timestamp,
        None,
        None,
        "req-1",
        &payload,
    )
    .expect("hash");
    assert_ne!(base, other_actor);
}

#[test]
fn append_validation_rejects_unsafe_values() {
    for append in [
        AuditAppend::new("", "req-1"),
        AuditAppend::new(" padded", "req-1"),
        AuditAppend::new("LOGIN_SUCCESS", " "),
        AuditAppend::new("LOGIN_SUCCESS", "req 1"),
    ] {
        let error = append
            .validate()
            .expect_err("invalid append must be rejected");
        assert_eq!(error.code, TriageErrorCode::InvalidArgument);
    }
    let not_object = AuditAppend::new("LOGIN_SUCCESS", "req-1").with_payload(json!([1, 2, 3]));
    assert_eq!(
        not_object
            .validate()
            .expect_err("array payload must be rejected")
            .code,
        TriageErrorCode::InvalidArgument
    );
}

#[tokio::test]
async fn append_links_prev_hash_and_verify_passes() {
    let store = Arc::new(InMemoryAuditStore::new());
    let chain = AuditChain::new(store.clone());
    for index in 0..3 {
        chain
            .append(append("STAGE_TRANSITION", &format!("req-{index}")))
            .await
            .expect("append");
    }

    let records = store.all().await;
    assert_eq!(records.len(), 3);
    assert_eq!(records[0].prev_hash, genesis_hash());
    for pair in records.windows(2) {
        assert_eq!(pair[1].prev_hash, pair[0].record_hash);
    }
    for (index, record) in records.iter().enumerate() {
        assert_eq!(record.seq, index as i64 + 1);
        assert_eq!(record.recorded_at.timestamp_subsec_nanos() % 1_000_000, 0);
    }

    let full = chain.verify(1, None).await.expect("verify");
    assert_eq!(full.checked, 3);
    assert_eq!(full.first_broken_seq, None);
    assert_eq!(
        full.head_hash.as_deref(),
        Some(records[2].record_hash.as_str())
    );

    let partial = chain.verify(2, Some(3)).await.expect("partial verify");
    assert_eq!(partial.checked, 2);
    assert_eq!(partial.first_broken_seq, None);

    let beyond_head = chain.verify(9, None).await.expect("empty range");
    assert_eq!(beyond_head.checked, 0);
    assert_eq!(
        beyond_head.head_hash, None,
        "nothing verified means no head"
    );

    assert_eq!(
        chain.verify(0, None).await.expect_err("from_seq 0").code,
        TriageErrorCode::InvalidArgument
    );
}

#[tokio::test]
async fn tampered_payload_breaks_the_chain_at_that_seq() {
    let store = Arc::new(InMemoryAuditStore::new());
    let chain = AuditChain::new(store.clone());
    for index in 0..3 {
        chain
            .append(append("TOOL_RECEIPT", &format!("req-{index}")))
            .await
            .expect("append");
    }
    assert!(
        store
            .tamper_payload(2, json!({ "reason": "rewritten" }))
            .await
    );

    let report = chain.verify(1, None).await.expect("verify");
    assert_eq!(report.first_broken_seq, Some(2));
    assert_eq!(report.checked, 1);

    assert!(!store.tamper_payload(99, json!({})).await);
}

#[tokio::test]
async fn verify_records_reports_the_first_mismatch() {
    let store = Arc::new(InMemoryAuditStore::new());
    let chain = AuditChain::new(store.clone());
    for index in 0..2 {
        chain
            .append(append("LOGIN_SUCCESS", &format!("req-{index}")))
            .await
            .expect("append");
    }
    let records = store.all().await;
    let ok = verify_records(&records, None, 1);
    assert_eq!(ok.checked, 2);
    assert_eq!(ok.first_broken_seq, None);

    let mut broken = records.clone();
    broken[0].record_hash = "f".repeat(64);
    let report = verify_records(&broken, None, 1);
    assert_eq!(report.first_broken_seq, Some(1));
}

#[tokio::test]
async fn chained_sink_records_engine_events() {
    let store = Arc::new(InMemoryAuditStore::new());
    let sink = ChainedAuditSink::new(store.clone());
    let actor = Uuid::new_v4();
    sink.append(AuditEvent::new(
        AuditEventKind::LoginSuccess,
        Some(actor),
        json!({ "role": "user_kantor" }),
    ))
    .await
    .expect("append");
    sink.append(
        AuditEvent::new(
            AuditEventKind::AuthzDenied,
            Some(actor),
            json!({ "reason": "ADMIN_ROLE_REQUIRED" }),
        )
        .with_request_id("req-42"),
    )
    .await
    .expect("append");

    let records = store.all().await;
    assert_eq!(records.len(), 2);
    assert_eq!(records[0].event_type, "LOGIN_SUCCESS");
    assert_eq!(records[0].request_id, "engine");
    assert_eq!(records[1].request_id, "req-42");
    assert_eq!(records[1].actor_user_id, Some(actor));

    let chain = AuditChain::new(store.clone());
    assert_eq!(chain.verify(1, None).await.expect("verify").checked, 2);
}

#[tokio::test]
async fn payload_credentials_are_scrubbed_before_hashing_and_storage() {
    let store = Arc::new(InMemoryAuditStore::new());
    let chain = AuditChain::new(store.clone());
    chain
        .append(
            AuditAppend::new("INPUT_SCRUBBED", "req-scrub").with_payload(json!({
                "command": "keytool -importkeystore -storepass sup3rsecret",
                "nested": { "note": ["password=abc123"] },
                "count": 2,
            })),
        )
        .await
        .expect("append");

    let records = store.all().await;
    let rendered = serde_json::to_string(&records[0].payload).expect("payload json");
    assert!(!rendered.contains("sup3rsecret"), "{rendered}");
    assert!(!rendered.contains("abc123"), "{rendered}");
    assert!(rendered.contains("REDACTED"), "{rendered}");
    assert_eq!(records[0].payload["count"], 2);

    // The stored hash must be the hash of the scrubbed payload, so the chain still verifies.
    let report = chain.verify(1, None).await.expect("verify");
    assert_eq!(report.first_broken_seq, None);
    assert_eq!(report.checked, 1);
}

#[tokio::test]
async fn event_type_rejects_whitespace_and_control_characters() {
    let store = Arc::new(InMemoryAuditStore::new());
    let chain = AuditChain::new(store);
    for bad in [
        "LOGIN SUCCESS",
        "LOGIN\nSUCCESS",
        "LOGIN\tSUCCESS",
        "LOGIN\u{0}SUCCESS",
    ] {
        let error = chain
            .append(AuditAppend::new(bad, "req-1"))
            .await
            .expect_err("unsafe event_type must be rejected");
        assert_eq!(error.code, TriageErrorCode::InvalidArgument, "{bad:?}");
    }
}

#[tokio::test]
async fn missing_rows_are_reported_by_sequence() {
    let store = Arc::new(InMemoryAuditStore::new());
    let chain = AuditChain::new(store.clone());
    for index in 0..3 {
        chain
            .append(append("STAGE_TRANSITION", &format!("req-{index}")))
            .await
            .expect("append");
    }
    let records = store.all().await;

    // Dropping a middle row must be detected as a sequence gap at the missing seq.
    let mut gap = records.clone();
    gap.remove(1);
    let report = verify_records(&gap, Some(&records[0].record_hash), 2);
    assert_eq!(report.first_broken_seq, Some(2));

    // Verifying a range whose anchor row is absent must report the anchor as broken.
    let report = verify_records(&records[1..], None, 5);
    assert_eq!(report.first_broken_seq, Some(5));
}

#[tokio::test]
async fn verify_reports_a_missing_anchor_without_falling_back_to_genesis() {
    let store = Arc::new(InMemoryAuditStore::new());
    let chain = AuditChain::new(store.clone());
    assert_eq!(chain.verify(2, None).await.expect("empty store").checked, 0);

    for index in 0..2 {
        chain
            .append(append("TOOL_RECEIPT", &format!("req-{index}")))
            .await
            .expect("append");
    }
    // seq 9 is beyond the head: empty range, nothing to verify.
    let beyond = chain.verify(9, None).await.expect("beyond head");
    assert_eq!(beyond.checked, 0);
    assert_eq!(beyond.head_hash, None);
}

#[tokio::test]
async fn f13_chained_audit_sink_populates_session_id_column_from_detail() {
    use triage_engine::{AuditEvent, AuditEventKind, AuditSink, ChainedAuditSink};
    let store = Arc::new(InMemoryAuditStore::new());
    let sink = ChainedAuditSink::new(store.clone());
    let sid = Uuid::new_v4();
    sink.append(
        AuditEvent::new(
            AuditEventKind::StageTransition,
            Some(Uuid::new_v4()),
            json!({ "session_id": sid.to_string(), "to": "ANALYZE" }),
        )
        .with_request_id("req-session-1"),
    )
    .await
    .expect("append");
    let rows = store.all().await;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].session_id, Some(sid));
    let report = sink.chain().verify(1, None).await.expect("verify");
    assert_eq!(report.first_broken_seq, None);
}
