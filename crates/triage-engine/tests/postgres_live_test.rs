//! Live PostgreSQL tests (Task 3).
//!
//! Gated by `TRIAGE_TEST_DATABASE_URL` (Module #2 pattern): without the variable every test
//! returns early with a skip message, so `cargo test --workspace` stays offline.

use std::sync::Arc;

use chrono::{Duration, Utc};
use serde_json::json;
use sqlx::Row;
use uuid::Uuid;

use sop_core::{AssetReviewStatus, SopSegment, SourceType};
use triage_engine::audit::chain::{AuditAppend, AuditChain, AuditStore};
use triage_engine::error::TriageErrorCode;
use triage_engine::{
    AssetRepository, AssetUpsert, Database, DocumentFilter, DocumentPromotion, DocumentRepository,
    GapRepository, NewMessage, NewSession, PostgresAuditStore, ReviewDecision, ReviewOutcome,
    SessionRepository, SqlxAssetRepository, SqlxDocumentRepository, SqlxGapRepository,
    SqlxSessionRepository, StageAdvance,
};

const SKIP: &str = "skipping live PostgreSQL test: TRIAGE_TEST_DATABASE_URL is not set";

async fn database() -> Option<Database> {
    let url = std::env::var("TRIAGE_TEST_DATABASE_URL").ok()?;
    let database = Database::connect(&url, 2, 5_000)
        .await
        .expect("connect to TRIAGE_TEST_DATABASE_URL");
    database.migrate().await.expect("run migrations");
    Some(database)
}

async fn seeded_user(database: &Database) -> Uuid {
    let user_id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO users (user_id, username, password_hash, role) \
         VALUES ($1, $2, '$argon2id$v=19$m=4096,t=1,p=1$c2FsdA$aGFzaA', 'user_kantor')",
    )
    .bind(user_id)
    .bind(format!("live-{user_id}"))
    .execute(database.pool())
    .await
    .expect("insert live user");
    user_id
}

fn sha(seed: u8) -> String {
    format!("{:02x}", seed).repeat(32)
}

#[tokio::test]
async fn migrations_create_schema_and_health_check_works() {
    let Some(database) = database().await else {
        eprintln!("{SKIP}");
        return;
    };
    database.health_check().await.expect("health check");

    let tables = sqlx::query(
        "SELECT table_name FROM information_schema.tables WHERE table_schema = 'public'",
    )
    .fetch_all(database.pool())
    .await
    .expect("list tables");
    let names: Vec<String> = tables
        .iter()
        .map(|row| row.get::<String, _>("table_name"))
        .collect();
    for expected in [
        "users",
        "refresh_tokens",
        "triage_sessions",
        "triage_messages",
        "handover_notes",
        "sop_documents",
        "sop_assets",
        "sop_gaps",
        "audit_log",
    ] {
        assert!(
            names.iter().any(|name| name == expected),
            "missing table {expected}"
        );
    }

    let index = sqlx::query(
        "SELECT indexname FROM pg_indexes WHERE indexname = 'triage_messages_one_user_per_turn'",
    )
    .fetch_optional(database.pool())
    .await
    .expect("check partial unique index");
    assert!(index.is_some(), "partial unique index must exist");

    let column = sqlx::query(
        "SELECT column_name FROM information_schema.columns \
         WHERE table_name = 'sop_assets' AND column_name = 'content_sha256'",
    )
    .fetch_optional(database.pool())
    .await
    .expect("check content_sha256 column");
    assert!(column.is_some(), "sop_assets.content_sha256 must exist");
}

#[tokio::test]
async fn audit_log_rejects_update_and_delete() {
    let Some(database) = database().await else {
        eprintln!("{SKIP}");
        return;
    };
    let store = Arc::new(PostgresAuditStore::new(database.pool().clone()));
    let chain = AuditChain::new(store.clone());
    let seq = chain
        .append(
            AuditAppend::new("LOGIN_SUCCESS", format!("live-{}", Uuid::new_v4()))
                .with_payload(json!({ "role": "user_kantor" })),
        )
        .await
        .expect("append audit row");
    assert!(seq >= 1);

    let update = sqlx::query("UPDATE audit_log SET payload = '{}'::jsonb WHERE seq = $1")
        .bind(seq)
        .execute(database.pool())
        .await;
    assert!(
        update.is_err(),
        "UPDATE on audit_log must be rejected by the trigger"
    );

    let delete = sqlx::query("DELETE FROM audit_log WHERE seq = $1")
        .bind(seq)
        .execute(database.pool())
        .await;
    assert!(
        delete.is_err(),
        "DELETE on audit_log must be rejected by the trigger"
    );

    let report = chain.verify(1, None).await.expect("verify chain");
    assert_eq!(report.first_broken_seq, None);
}

#[tokio::test]
async fn concurrent_audit_appends_keep_the_chain_valid() {
    let Some(database) = database().await else {
        eprintln!("{SKIP}");
        return;
    };
    let store = Arc::new(PostgresAuditStore::new(database.pool().clone()));
    let chain = AuditChain::new(store.clone());
    let head_before = chain
        .store()
        .head()
        .await
        .expect("read chain head")
        .map(|(seq, _)| seq)
        .unwrap_or(0);
    let request_id = format!("live-{}", Uuid::new_v4());
    let (first, second) = tokio::join!(
        chain.append(AuditAppend::new("TOOL_RECEIPT", &request_id)),
        chain.append(AuditAppend::new("TOOL_RECEIPT", &request_id))
    );
    first.expect("first append");
    second.expect("second append");

    // Verify only the two rows from this run, anchored on the previous head.
    let report = chain
        .verify(head_before + 1, None)
        .await
        .expect("verify chain");
    assert_eq!(
        report.first_broken_seq, None,
        "advisory lock must serialise appends"
    );
    assert_eq!(
        report.checked, 2,
        "exactly the two concurrent rows are verified"
    );
}

#[tokio::test]
async fn gap_upsert_increments_occurrence_count() {
    let Some(database) = database().await else {
        eprintln!("{SKIP}");
        return;
    };
    let repo = SqlxGapRepository::new(database.pool().clone());
    let query_hash = format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple());
    let now = Utc::now();
    let first = repo
        .upsert_gap(SopSegment::General, &query_hash, "live gap", None, now)
        .await
        .expect("first upsert");
    let second = repo
        .upsert_gap(
            SopSegment::General,
            &query_hash,
            "live gap",
            None,
            now + Duration::seconds(1),
        )
        .await
        .expect("second upsert");
    assert_eq!(first.gap_id, second.gap_id);
    assert_eq!(second.occurrence_count, 2);
}

#[tokio::test]
async fn session_turn_guard_maps_duplicate_user_turn_to_conflict() {
    let Some(database) = database().await else {
        eprintln!("{SKIP}");
        return;
    };
    let user_id = seeded_user(&database).await;
    let repo = SqlxSessionRepository::new(database.pool().clone());
    let session_id = Uuid::new_v4();
    repo.create(&NewSession {
        session_id,
        user_id,
        segment: Some(SopSegment::Ebis),
        created_at: Utc::now(),
    })
    .await
    .expect("create session");

    let message = NewMessage {
        message_id: Uuid::new_v4(),
        session_id,
        turn_index: 0,
        role: "user".to_string(),
        content: "HTTPS Ebis error".to_string(),
        tool_name: None,
        is_error: None,
        citations: None,
        created_at: Utc::now(),
    };
    let advance = StageAdvance {
        stage: "ANALYZE".to_string(),
        verdict_kind: None,
        slots: json!({ "segment": "EBIS" }),
        turn_count: 1,
        hops: 0,
        updated_at: Utc::now(),
    };
    repo.apply_turn(session_id, &advance, std::slice::from_ref(&message))
        .await
        .expect("first turn");

    let duplicate = NewMessage {
        message_id: Uuid::new_v4(),
        ..message
    };
    let error = repo
        .apply_turn(session_id, &advance, &[duplicate])
        .await
        .expect_err("duplicate user turn must conflict");
    assert_eq!(error.code, TriageErrorCode::StageConflict);
    assert_eq!(
        error.details.as_ref().map(|value| value["reason"].clone()),
        Some(json!("TURN_IN_FLIGHT"))
    );

    assert!(repo.close(session_id, Utc::now()).await.expect("close"));
    assert!(!repo
        .close(session_id, Utc::now())
        .await
        .expect("close twice"));
}

#[tokio::test]
async fn document_version_guard_and_archive_round_trip() {
    let Some(database) = database().await else {
        eprintln!("{SKIP}");
        return;
    };
    let repo = SqlxDocumentRepository::new(database.pool().clone());
    let doc_id = format!("live-{}-docx-live001", Uuid::new_v4().simple());
    let promotion = DocumentPromotion {
        doc_id: doc_id.clone(),
        source_filename: "SOP live.docx".to_string(),
        segment: SopSegment::Ebis,
        source_type: SourceType::Sop,
        role_acl: vec!["user_kantor".to_string(), "admin_sop".to_string()],
        new_version: 1,
        valid_from: Utc::now(),
        chunk_count: 4,
        updated_at: Utc::now(),
    };
    repo.promote_version(&promotion).await.expect("promote v1");

    let forward = repo
        .verify_version_locked(&doc_id, 2, false)
        .await
        .expect("guard");
    assert!(forward.allowed);
    assert_eq!(forward.registry_version, Some(1));

    let stale = repo
        .verify_version_locked(&doc_id, 1, false)
        .await
        .expect("guard");
    assert!(stale.allowed, "equal version is accepted");

    let doc = repo.get(&doc_id).await.expect("get").expect("present");
    assert_eq!(doc.active_version, 1);

    let listed = repo
        .list(&DocumentFilter::default(), 10, None)
        .await
        .expect("list");
    assert!(listed.items.iter().any(|item| item.doc_id == doc_id));

    assert!(repo.archive(&doc_id, Utc::now()).await.expect("archive"));
    assert!(!repo
        .archive(&doc_id, Utc::now())
        .await
        .expect("archive twice"));

    let hidden = repo
        .list(&DocumentFilter::default(), 10, None)
        .await
        .expect("list");
    assert!(!hidden.items.iter().any(|item| item.doc_id == doc_id));
}

#[tokio::test]
async fn asset_review_state_survives_only_identical_reingest() {
    let Some(database) = database().await else {
        eprintln!("{SKIP}");
        return;
    };
    let repo = SqlxDocumentRepository::new(database.pool().clone());
    let assets = SqlxAssetRepository::new(database.pool().clone());
    let doc_id = format!("live-{}-docx-live002", Uuid::new_v4().simple());
    repo.promote_version(&DocumentPromotion {
        doc_id: doc_id.clone(),
        source_filename: "SOP live assets.docx".to_string(),
        segment: SopSegment::Ebis,
        source_type: SourceType::Sop,
        role_acl: vec!["user_kantor".to_string(), "admin_sop".to_string()],
        new_version: 1,
        valid_from: Utc::now(),
        chunk_count: 2,
        updated_at: Utc::now(),
    })
    .await
    .expect("promote");

    let asset_id = format!("{doc_id}:v1:img0");
    let upsert = AssetUpsert {
        asset_id: asset_id.clone(),
        doc_id: doc_id.clone(),
        doc_version: 1,
        storage_uri: format!("local://{doc_id}/v1/step1.png"),
        mime_type: "image/png".to_string(),
        content_sha256: sha(0x44),
        caption: "konfigurasi HTTPS".to_string(),
        section_heading: "Konfigurasi".to_string(),
        section_path: vec!["Konfigurasi".to_string()],
    };
    assets
        .upsert_many(std::slice::from_ref(&upsert))
        .await
        .expect("upsert asset");

    let reviewer = seeded_user(&database).await;
    assert_eq!(
        assets
            .decide_review(&asset_id, ReviewDecision::Approve, reviewer, Utc::now())
            .await
            .expect("approve"),
        ReviewOutcome::Applied
    );
    assert_eq!(
        assets
            .approved_ids(&doc_id, 1, &["user_kantor".to_string()])
            .await
            .expect("approved ids")
            .len(),
        1
    );

    assets
        .upsert_many(std::slice::from_ref(&upsert))
        .await
        .expect("identical re-upsert");
    let preserved = assets.get(&asset_id).await.expect("get").expect("present");
    assert_eq!(preserved.review_status, AssetReviewStatus::Approved);

    let mut changed = upsert.clone();
    changed.content_sha256 = sha(0x45);
    assets
        .upsert_many(&[changed])
        .await
        .expect("changed upsert");
    let reset = assets.get(&asset_id).await.expect("get").expect("present");
    assert_eq!(reset.review_status, AssetReviewStatus::PendingReview);
    assert_eq!(reset.reviewed_by, None);
}
