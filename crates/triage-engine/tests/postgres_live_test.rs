//! Live PostgreSQL tests (Task 3).
//!
//! Developers may omit `TRIAGE_TEST_DATABASE_URL` for offline runs.
//! Mandatory gates set `TRIAGE_REQUIRE_LIVE_PG=1` to forbid skipping live tests.

#[path = "support/latest_analysis_parity.rs"]
mod latest_analysis_parity;

use std::sync::Arc;

use chrono::{Duration, Utc};
use serde_json::json;
use sqlx::Row;
use uuid::Uuid;

use sop_core::{AssetReviewStatus, SopSegment, SourceType};
use triage_engine::audit::chain::{AuditAppend, AuditChain};
use triage_engine::error::TriageErrorCode;
use triage_engine::{
    AssetRepository, AssetUpsert, Database, DocumentFilter, DocumentPromotion, DocumentRepository,
    GapRepository, NewMessage, NewSession, PostgresAuditStore, RefreshTokenRecord,
    RefreshTokenRepository, ReviewDecision, ReviewOutcome, SessionRepository, SqlxAssetRepository,
    SqlxDocumentRepository, SqlxGapRepository, SqlxRefreshTokenRepository, SqlxSessionRepository,
    StageAdvance,
};

const SKIP: &str = "skipping live PostgreSQL test: TRIAGE_TEST_DATABASE_URL is not set";

#[test]
fn required_live_pg_rejects_missing_url_instead_of_skipping_t10() {
    // Isolate the environment from other tests even in a parallel developer run.
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "t10_reconcile::f7_pg_t10_reconcile_reports_top20_active_pending_sops_readonly",
            "--nocapture",
        ])
        .env("TRIAGE_REQUIRE_LIVE_PG", "1")
        .env_remove("TRIAGE_TEST_DATABASE_URL")
        .output()
        .unwrap();
    assert!(!output.status.success(), "mandatory T10 gate skipped");
    assert!(String::from_utf8_lossy(&output.stderr)
        .contains("TRIAGE_REQUIRE_LIVE_PG=1 requires TRIAGE_TEST_DATABASE_URL"));
}

async fn database() -> Option<Database> {
    let url = std::env::var("TRIAGE_TEST_DATABASE_URL").ok();
    if std::env::var("TRIAGE_REQUIRE_LIVE_PG").as_deref() == Ok("1") {
        assert!(
            url.as_ref().is_some_and(|s| !s.trim().is_empty()),
            "TRIAGE_REQUIRE_LIVE_PG=1 requires TRIAGE_TEST_DATABASE_URL for isolated PostgreSQL"
        );
    }
    let url = url?;
    let database = Database::connect(&url, 2, 5_000)
        .await
        .unwrap_or_else(|_| panic!("cannot connect to PostgreSQL using TRIAGE_TEST_DATABASE_URL"));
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

    // TRUNCATE must be rejected too; run it in a transaction so a missing trigger cannot wipe
    // the shared test database.
    let mut tx = database.pool().begin().await.expect("begin truncate probe");
    let truncate = sqlx::query("TRUNCATE audit_log").execute(&mut *tx).await;
    assert!(
        truncate.is_err(),
        "TRUNCATE on audit_log must be rejected by the trigger"
    );
    tx.rollback().await.expect("rollback truncate probe");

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
    let request_id = format!("live-{}", Uuid::new_v4());
    let (first, second) = tokio::join!(
        chain.append(AuditAppend::new("TOOL_RECEIPT", &request_id)),
        chain.append(AuditAppend::new("TOOL_RECEIPT", &request_id))
    );
    let seq1 = first.expect("first append");
    let seq2 = second.expect("second append");
    assert_ne!(seq1, seq2, "each append must get its own seq");

    // Verify exactly the two rows produced above (other tests may append concurrently).
    let (from_seq, to_seq) = (seq1.min(seq2), seq1.max(seq2));
    let report = chain
        .verify(from_seq, Some(to_seq))
        .await
        .expect("verify chain");
    assert_eq!(
        report.first_broken_seq, None,
        "advisory lock must serialise appends"
    );
    assert!(
        report.checked >= 2,
        "both concurrent rows must verify, got {}",
        report.checked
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
        fast_path: false,
        verdict_kind: None,
        slots: json!({ "segment": "EBIS" }),
        turn_count: 1,
        hops: 0,
        ambiguous_confirmations: 0,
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
        allow_rollback: false,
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
        allow_rollback: false,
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
    assert!(matches!(
        assets
            .decide_review(&asset_id, ReviewDecision::Approve, reviewer, Utc::now())
            .await
            .expect("approve"),
        ReviewOutcome::Applied(_)
    ));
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

#[tokio::test]
async fn refresh_token_rotation_is_atomic_and_fk_safe() {
    let Some(database) = database().await else {
        eprintln!("{SKIP}");
        return;
    };
    let user_id = seeded_user(&database).await;
    let repo = SqlxRefreshTokenRepository::new(database.pool().clone());
    let now = Utc::now();
    // Unique digests per run: refresh token hashes are globally UNIQUE.
    let run = Uuid::new_v4();
    let family_id = Uuid::new_v4();
    let old_token_id = Uuid::new_v4();
    repo.insert(RefreshTokenRecord {
        token_id: old_token_id,
        family_id,
        user_id,
        token_sha256: token_digest(&run, 7),
        issued_at: now,
        expires_at: now + Duration::hours(1),
        revoked_at: None,
        replaced_by: None,
    })
    .await
    .expect("insert refresh token");

    let new_token_id = Uuid::new_v4();
    let rotated = repo
        .rotate(
            old_token_id,
            RefreshTokenRecord {
                token_id: new_token_id,
                family_id,
                user_id,
                token_sha256: token_digest(&run, 8),
                issued_at: now,
                expires_at: now + Duration::hours(2),
                revoked_at: None,
                replaced_by: None,
            },
            now,
        )
        .await
        .expect("rotate");
    assert!(rotated, "the first rotation must win");

    let old = repo
        .find_by_hash(&token_digest(&run, 7))
        .await
        .expect("find old")
        .expect("old row present");
    assert!(old.revoked_at.is_some());
    assert_eq!(
        old.replaced_by,
        Some(new_token_id),
        "FK replaced_by must be valid"
    );
    assert!(repo
        .find_by_hash(&token_digest(&run, 8))
        .await
        .expect("find new")
        .is_some());

    // Replaying the same old token must lose.
    let replay = repo
        .rotate(
            old_token_id,
            RefreshTokenRecord {
                token_id: Uuid::new_v4(),
                family_id,
                user_id,
                token_sha256: token_digest(&run, 9),
                issued_at: now,
                expires_at: now + Duration::hours(2),
                revoked_at: None,
                replaced_by: None,
            },
            now,
        )
        .await
        .expect("replay rotate");
    assert!(!replay, "a replayed rotation must not win");
    assert!(repo
        .find_by_hash(&token_digest(&run, 9))
        .await
        .expect("find")
        .is_none());

    // Two concurrent rotations of the same token: exactly one winner.
    let concurrent_id = Uuid::new_v4();
    repo.insert(RefreshTokenRecord {
        token_id: concurrent_id,
        family_id,
        user_id,
        token_sha256: token_digest(&run, 10),
        issued_at: now,
        expires_at: now + Duration::hours(1),
        revoked_at: None,
        replaced_by: None,
    })
    .await
    .expect("insert concurrent token");

    let left = repo.rotate(
        concurrent_id,
        RefreshTokenRecord {
            token_id: Uuid::new_v4(),
            family_id,
            user_id,
            token_sha256: token_digest(&run, 11),
            issued_at: now,
            expires_at: now + Duration::hours(2),
            revoked_at: None,
            replaced_by: None,
        },
        now,
    );
    let right = repo.rotate(
        concurrent_id,
        RefreshTokenRecord {
            token_id: Uuid::new_v4(),
            family_id,
            user_id,
            token_sha256: token_digest(&run, 12),
            issued_at: now,
            expires_at: now + Duration::hours(2),
            revoked_at: None,
            replaced_by: None,
        },
        now,
    );
    let (left, right) = tokio::join!(left, right);
    let winners =
        usize::from(left.expect("left rotate")) + usize::from(right.expect("right rotate"));
    assert_eq!(winners, 1, "exactly one concurrent rotation may win");

    let revoked = repo
        .revoke_family(family_id, Utc::now())
        .await
        .expect("revoke family");
    assert!(revoked >= 1);
}

#[tokio::test]
async fn asset_and_document_pagination_walk_every_row_once() {
    let Some(database) = database().await else {
        eprintln!("{SKIP}");
        return;
    };
    let documents = SqlxDocumentRepository::new(database.pool().clone());
    let assets = SqlxAssetRepository::new(database.pool().clone());
    let tag = Uuid::new_v4().simple().to_string();
    let mut doc_ids = Vec::new();
    for index in 0..3 {
        let doc_id = format!("live-{tag}-doc{index}");
        documents
            .promote_version(&DocumentPromotion {
                doc_id: doc_id.clone(),
                source_filename: format!("SOP pagination {tag}-{index}.docx"),
                segment: SopSegment::Ebis,
                source_type: SourceType::Sop,
                role_acl: vec!["user_kantor".to_string()],
                new_version: 1,
                allow_rollback: false,
                valid_from: Utc::now(),
                chunk_count: 1,
                updated_at: Utc::now(),
            })
            .await
            .expect("promote");
        doc_ids.push(doc_id);
    }

    // Two pages of size 2 must cover all three documents exactly once.
    let mut seen: Vec<String> = Vec::new();
    let mut cursor = None;
    loop {
        let page = documents
            .list(
                &DocumentFilter {
                    query: Some(tag.clone()),
                    ..DocumentFilter::default()
                },
                2,
                cursor.clone(),
            )
            .await
            .expect("document page");
        seen.extend(page.items.iter().map(|item| item.doc_id.clone()));
        match page.next_cursor {
            Some(raw) => cursor = Some(triage_engine::PageCursor::decode(&raw).expect("cursor")),
            None => break,
        }
        assert!(seen.len() <= doc_ids.len(), "pagination must terminate");
    }
    assert_eq!(seen.len(), 3);
    let unique: std::collections::BTreeSet<_> = seen.iter().collect();
    assert_eq!(unique.len(), 3);

    // Pending assets all have reviewed_at = NULL; page 2 must still return them.
    for index in 0..3u8 {
        assets
            .upsert_many(&[AssetUpsert {
                asset_id: format!("live-{tag}-asset{index}"),
                doc_id: doc_ids[0].clone(),
                doc_version: 1,
                storage_uri: format!("local://{}/v1/step{index}.png", doc_ids[0]),
                mime_type: "image/png".to_string(),
                content_sha256: sha(0x50 + index),
                caption: "capture".to_string(),
                section_heading: "Konfigurasi".to_string(),
                section_path: vec!["Konfigurasi".to_string()],
            }])
            .await
            .expect("upsert asset");
    }

    let mut asset_ids: Vec<String> = Vec::new();
    let mut asset_cursor = None;
    loop {
        let page = assets
            .list(
                &triage_engine::AssetFilter {
                    review_status: Some(AssetReviewStatus::PendingReview),
                    doc_id: Some(doc_ids[0].clone()),
                    ..Default::default()
                },
                2,
                asset_cursor.clone(),
            )
            .await
            .expect("asset page");
        asset_ids.extend(page.items.iter().map(|item| item.asset_id.clone()));
        match page.next_cursor {
            Some(raw) => {
                asset_cursor = Some(triage_engine::PageCursor::decode(&raw).expect("cursor"))
            }
            None => break,
        }
        assert!(asset_ids.len() <= 3, "asset pagination must terminate");
    }
    assert_eq!(
        asset_ids.len(),
        3,
        "pending assets must survive page 2 onwards"
    );
}

/// Builds a per-run digest: the refresh-token hash column is globally unique.
fn token_digest(run: &Uuid, salt: u8) -> [u8; 32] {
    let mut digest = [salt; 32];
    digest[..16].copy_from_slice(run.as_bytes());
    digest
}

#[tokio::test]
async fn hermes_repository_enforces_db_constraints_and_review_locks() {
    use triage_engine::{
        EvalFindingRecord, EvalRunRecord, EvalRunStatus, FailureCategory, HermesRepository,
        ProposalDecision, ProposalFilter, SampleBucket, SkillProposalRecord, SkillProposalStatus,
        SqlxHermesRepository, TriageErrorCode,
    };

    let Some(database) = database().await else {
        eprintln!("{SKIP}");
        return;
    };
    let admin_id = seeded_user(&database).await;
    let repo = SqlxHermesRepository::new(database.pool().clone());
    let run_id = Uuid::new_v4();
    let now = Utc::now();

    repo.create_run(EvalRunRecord {
        run_id,
        evaluator_version: "f6-live-v1".to_string(),
        source_kind: "postgres".to_string(),
        sampled_fail_count: 1,
        sampled_pass_count: 0,
        evaluated_count: 0,
        unmeasured_count: 0,
        proposals_created: 0,
        status: EvalRunStatus::Running,
        started_at: now,
        finished_at: None,
    })
    .await
    .expect("create eval run");

    let session_id = Uuid::new_v4();
    let finding = EvalFindingRecord {
        finding_id: Uuid::new_v4(),
        run_id,
        session_id,
        evaluator_version: "f6-live-v1".to_string(),
        segment: SopSegment::Ebis,
        sample_bucket: SampleBucket::Fail,
        judge_provider: "local".to_string(),
        judge_fallback: false,
        faithfulness_score: Some(0.6),
        discipline_ok: true,
        advisory_only_ok: true,
        failure_category: Some(FailureCategory::CitationGap),
        reason: "missing verbatim command".to_string(),
        created_at: now,
    };
    assert!(repo.insert_finding(finding.clone()).await.expect("insert"));
    assert!(!repo.insert_finding(finding).await.expect("dedup"));
    assert!(repo
        .has_finding(session_id, "f6-live-v1")
        .await
        .expect("has_finding"));

    // Raw SQL attempt to violate DB CHECK constraint for soul.md must fail.
    let raw_soul = sqlx::query(
        "INSERT INTO skill_proposals (
            proposal_id, run_id, segment, target_path, branch_name, diff_summary,
            proposed_content_sha256, status
        ) VALUES ($1,$2,'EBIS','soul.md',$3,'bad',$4,'pending_benchmark')",
    )
    .bind(Uuid::new_v4())
    .bind(run_id)
    .bind(format!("hermes/bad-{}", Uuid::new_v4().simple()))
    .bind("a".repeat(64))
    .execute(database.pool())
    .await;
    assert!(
        raw_soul.is_err(),
        "DB CHECK must reject soul.md target_path"
    );

    // Valid proposal -> benchmark required before approval -> benchmark -> approve -> conflict
    let proposal_id = Uuid::new_v4();
    use triage_engine::db::repositories::hermes::{ProposalArtifact, RunLease, SubmissionOutcome};
    let artifact = ProposalArtifact::new(
        "---\nsegment: EBIS\nversion: 2\nupdated_at: 2026-12-04\n---\n# EBIS\nReview.\n".into(),
        "chore(skills): update".into(),
        "a".repeat(40),
        None,
    )
    .unwrap();
    repo.create_proposal(
        SkillProposalRecord {
            proposal_id,
            run_id,
            segment: SopSegment::Ebis,
            target_path: "skills/ebis.md".to_string(),
            branch_name: format!(
                "hermes/skill-ebis-20261204-{}",
                &proposal_id.simple().to_string()[..8]
            ),
            pr_url: None,
            diff_summary: "tighten EBIS checklist".to_string(),
            proposed_content_sha256: artifact.target_content_sha256.clone(),
            benchmark_passed: false,
            benchmark_report_sha256: None,
            status: SkillProposalStatus::PendingBenchmark,
            reviewed_by: None,
            review_note: None,
            reviewed_at: None,
            created_at: now,
        },
        artifact,
        &RunLease::standalone(run_id),
    )
    .await
    .expect("create proposal");
    let claim = repo
        .claim_submission(proposal_id, "fixture", 60, Utc::now())
        .await
        .unwrap()
        .unwrap();
    assert!(repo
        .settle(
            &claim,
            SubmissionOutcome::Submitted(None, Some("c".repeat(40))),
            Utc::now()
        )
        .await
        .unwrap());

    let err = repo
        .review_proposal(proposal_id, ProposalDecision::Approved, admin_id, None, now)
        .await
        .expect_err("must require benchmark");
    assert_eq!(err.code, TriageErrorCode::ProposalBenchmarkRequired);

    let after_bm = repo
        .record_benchmark(proposal_id, true, &"d".repeat(64))
        .await
        .expect("record benchmark");
    assert_eq!(after_bm.status, SkillProposalStatus::PendingApproval);

    let approved = repo
        .review_proposal(
            proposal_id,
            ProposalDecision::Approved,
            admin_id,
            Some("approved in live test".to_string()),
            Utc::now(),
        )
        .await
        .expect("approve");
    assert_eq!(approved.status, SkillProposalStatus::Approved);

    let conflict = repo
        .review_proposal(
            proposal_id,
            ProposalDecision::Rejected,
            admin_id,
            None,
            Utc::now(),
        )
        .await
        .expect_err("double review conflict");
    assert_eq!(conflict.code, TriageErrorCode::ProposalReviewConflict);

    let listed = repo
        .list_proposals(
            &ProposalFilter {
                status: Some(SkillProposalStatus::Approved),
                segment: Some(SopSegment::Ebis),
            },
            10,
            None,
        )
        .await
        .expect("list proposals");
    assert!(listed.items.iter().any(|p| p.proposal_id == proposal_id));

    repo.finish_run(EvalRunRecord {
        run_id,
        evaluator_version: "f6-live-v1".to_string(),
        source_kind: "postgres".to_string(),
        sampled_fail_count: 1,
        sampled_pass_count: 0,
        evaluated_count: 1,
        unmeasured_count: 0,
        proposals_created: 1,
        status: EvalRunStatus::Completed,
        started_at: now,
        finished_at: Some(Utc::now()),
    })
    .await
    .expect("finish run");
    let runs = repo.list_runs(10, None).await.expect("list runs");
    assert!(runs.items.iter().any(|r| r.run_id == run_id));
}

#[tokio::test]
async fn temporal_memory_bitemporal_invalidation_rollback_and_rbac() {
    use triage_engine::memory::{
        EntityKind, EpisodeKind, EpisodeListFilter, MemoryRoleAcl, NewTemporalEdge,
        NewTemporalEntity, ProvenanceFilter, RecordEpisodeInput, SqlxTemporalMemoryRepository,
        TemporalMemoryRepository, TemporalRelation,
    };

    let Some(database) = database().await else {
        eprintln!("{SKIP}");
        return;
    };
    let repo = SqlxTemporalMemoryRepository::new(database.pool().clone());
    let docs = SqlxDocumentRepository::new(database.pool().clone());
    let tag = Uuid::new_v4().simple().to_string();
    let doc_id = format!("tm-{tag}");
    let t1 = Utc::now() - chrono::Duration::minutes(30);
    let t2 = Utc::now() - chrono::Duration::minutes(20);
    let t3 = Utc::now() - chrono::Duration::minutes(10);
    let sha1 = format!("{:0<64}", format!("a{tag}"));
    let sha2 = format!("{:0<64}", format!("b{tag}"));

    // Authoritative registry (`sop_documents`) is the source of truth for `active_doc_version` (H6).
    let promote = |new_version: i32, allow_rollback: bool, ts| DocumentPromotion {
        doc_id: doc_id.clone(),
        source_filename: format!("SOP {doc_id}.docx"),
        segment: SopSegment::Ebis,
        source_type: SourceType::Sop,
        role_acl: vec!["user_kantor".to_string(), "admin_sop".to_string()],
        new_version,
        allow_rollback,
        valid_from: ts,
        chunk_count: 1,
        updated_at: ts,
    };
    docs.promote_version(&promote(1, false, t1))
        .await
        .expect("seed sop_documents v1");

    let v1_input = RecordEpisodeInput {
        episode_id: Uuid::new_v4(),
        episode_kind: EpisodeKind::SopRevision,
        segment: SopSegment::Ebis,
        role_acl: MemoryRoleAcl::AllOffice,
        source_ref: format!("doc:{doc_id}:v1"),
        summary: format!("SOP {doc_id} v1"),
        valid_at: t1,
        content_sha256: sha1.clone(),
        invalidate_active_doc_id: Some(doc_id.clone()),
        edges: vec![NewTemporalEdge {
            source: NewTemporalEntity {
                entity_kind: EntityKind::SopDocument,
                canonical_key: format!("sop:{doc_id}:v1"),
                display_name: format!("{doc_id} v1"),
                segment: SopSegment::Ebis,
            },
            target: NewTemporalEntity {
                entity_kind: EntityKind::ErrorCode,
                canonical_key: format!("err:S_ORDER_{tag}"),
                display_name: format!("S_ORDER_{tag}"),
                segment: SopSegment::Ebis,
            },
            relation: TemporalRelation::ReferencesErrorCode,
            fact: format!("v1 handles S_ORDER_{tag} on Siebel"),
            doc_id: Some(doc_id.clone()),
            doc_version: Some(1),
            segment: SopSegment::Ebis,
            role_acl: MemoryRoleAcl::AllOffice,
            valid_at: t1,
        }],
    };
    let r1 = repo.record_episode(v1_input.clone()).await.expect("v1");
    assert!(r1.inserted);
    assert_eq!(r1.created_edges, 1);

    // Gate G1 C1: identical replay must NOT wipe active v1 edges.
    let replay = repo.record_episode(v1_input).await.expect("replay");
    assert!(!replay.inserted);
    assert_eq!(replay.invalidated_edges, 0);
    assert_eq!(
        repo.active_doc_version(&doc_id).await.expect("ver1"),
        Some(1)
    );

    // v2 invalidates v1 and links sop:doc:v2 -> sop:doc:v1.
    docs.promote_version(&promote(2, false, t2))
        .await
        .expect("promote sop_documents v2");
    let r2 = repo
        .record_episode(RecordEpisodeInput {
            episode_id: Uuid::new_v4(),
            episode_kind: EpisodeKind::SopRevision,
            segment: SopSegment::Ebis,
            role_acl: MemoryRoleAcl::AllOffice,
            source_ref: format!("doc:{doc_id}:v2"),
            summary: format!("SOP {doc_id} v2"),
            valid_at: t2,
            content_sha256: sha2,
            invalidate_active_doc_id: Some(doc_id.clone()),
            edges: vec![NewTemporalEdge {
                source: NewTemporalEntity {
                    entity_kind: EntityKind::SopDocument,
                    canonical_key: format!("sop:{doc_id}:v2"),
                    display_name: format!("{doc_id} v2"),
                    segment: SopSegment::Ebis,
                },
                target: NewTemporalEntity {
                    entity_kind: EntityKind::SopDocument,
                    canonical_key: format!("sop:{doc_id}:v1"),
                    display_name: format!("{doc_id} v1"),
                    segment: SopSegment::Ebis,
                },
                relation: TemporalRelation::Supersedes,
                fact: format!("v2 supersedes v1 for {doc_id}"),
                doc_id: Some(doc_id.clone()),
                doc_version: Some(2),
                segment: SopSegment::Ebis,
                role_acl: MemoryRoleAcl::AllOffice,
                valid_at: t2,
            }],
        })
        .await
        .expect("v2");
    assert!(r2.inserted);
    assert_eq!(r2.invalidated_edges, 1);
    assert_eq!(
        repo.active_doc_version(&doc_id).await.expect("ver2"),
        Some(2)
    );

    // Gate G1 v2 minor #1: identical-bytes rollback v2 -> v1 with disambiguated source_ref.
    docs.promote_version(&promote(1, true, t3))
        .await
        .expect("rollback sop_documents v1");
    let r3 = repo
        .record_episode(RecordEpisodeInput {
            episode_id: Uuid::new_v4(),
            episode_kind: EpisodeKind::SopRevision,
            segment: SopSegment::Ebis,
            role_acl: MemoryRoleAcl::AllOffice,
            source_ref: format!("doc:{doc_id}:v1:rollback_from_v2"),
            summary: format!("SOP {doc_id} rollback to v1"),
            valid_at: t3,
            content_sha256: sha1,
            invalidate_active_doc_id: Some(doc_id.clone()),
            edges: vec![NewTemporalEdge {
                source: NewTemporalEntity {
                    entity_kind: EntityKind::SopDocument,
                    canonical_key: format!("sop:{doc_id}:v1"),
                    display_name: format!("{doc_id} v1"),
                    segment: SopSegment::Ebis,
                },
                target: NewTemporalEntity {
                    entity_kind: EntityKind::SopDocument,
                    canonical_key: format!("sop:{doc_id}:v2"),
                    display_name: format!("{doc_id} v2"),
                    segment: SopSegment::Ebis,
                },
                relation: TemporalRelation::Supersedes,
                fact: format!("rollback v1 supersedes v2 for {doc_id}"),
                doc_id: Some(doc_id.clone()),
                doc_version: Some(1),
                segment: SopSegment::Ebis,
                role_acl: MemoryRoleAcl::AllOffice,
                valid_at: t3,
            }],
        })
        .await
        .expect("rollback v1");
    assert!(r3.inserted);
    assert_eq!(r3.invalidated_edges, 1);
    assert_eq!(
        repo.active_doc_version(&doc_id).await.expect("ver3"),
        Some(1)
    );

    // Point-in-time at t1 (with include_invalid=true) must NOT leak future t2/t3 facts.
    let at_t1 = repo
        .query_provenance(ProvenanceFilter {
            q: Some(format!("S_ORDER_{tag}")),
            segment: Some(SopSegment::Ebis),
            doc_id: Some(doc_id.clone()),
            as_of: t1,
            include_invalid: true,
            allow_admin_only: false,
            limit: 10,
            cursor: None,
        })
        .await
        .expect("at t1");
    assert_eq!(at_t1.items.len(), 1);
    assert_eq!(at_t1.items[0].doc_version, Some(1));

    // Gate R1: ILIKE underscore & percent escaping — insert decoy `SXORDERX{tag}` and prove
    // `S_ORDER_{tag}` does NOT match `SXORDERX{tag}` and literal `%` is NOT a wildcard.
    repo.record_episode(RecordEpisodeInput {
        episode_id: Uuid::new_v4(),
        episode_kind: EpisodeKind::IncidentSummary,
        segment: SopSegment::Ebis,
        role_acl: MemoryRoleAcl::AllOffice,
        source_ref: format!("decoy:{tag}"),
        summary: format!("decoy {tag}"),
        valid_at: t3,
        content_sha256: format!("{:0<64}", format!("d{tag}")),
        invalidate_active_doc_id: None,
        edges: vec![NewTemporalEdge {
            source: NewTemporalEntity {
                entity_kind: EntityKind::Component,
                canonical_key: format!("comp:SXORDERX{tag}"),
                display_name: format!("SXORDERX{tag}"),
                segment: SopSegment::Ebis,
            },
            target: NewTemporalEntity {
                entity_kind: EntityKind::Segment,
                canonical_key: "seg:EBIS".to_string(),
                display_name: "EBIS".to_string(),
                segment: SopSegment::Ebis,
            },
            relation: TemporalRelation::TargetsComponent,
            fact: format!("decoy SXORDERX{tag} row"),
            doc_id: Some(doc_id.clone()),
            doc_version: Some(1),
            segment: SopSegment::Ebis,
            role_acl: MemoryRoleAcl::AllOffice,
            valid_at: t3,
        }],
    })
    .await
    .expect("decoy");

    let literal_hit = repo
        .query_provenance(ProvenanceFilter {
            q: Some(format!("S_ORDER_{tag}")),
            segment: Some(SopSegment::Ebis),
            doc_id: Some(doc_id.clone()),
            as_of: Utc::now(),
            include_invalid: true,
            allow_admin_only: false,
            limit: 10,
            cursor: None,
        })
        .await
        .expect("literal hit");
    assert_eq!(literal_hit.items.len(), 1);
    assert!(literal_hit.items[0]
        .fact
        .contains(&format!("S_ORDER_{tag}")));

    let percent_miss = repo
        .query_provenance(ProvenanceFilter {
            q: Some(format!("S%ORDER%{tag}")),
            segment: Some(SopSegment::Ebis),
            doc_id: Some(doc_id.clone()),
            as_of: Utc::now(),
            include_invalid: true,
            allow_admin_only: false,
            limit: 10,
            cursor: None,
        })
        .await
        .expect("percent miss");
    assert!(percent_miss.items.is_empty());

    // Live Postgres 2-tuple PageCursor pagination across doc_id edges.
    let page1 = repo
        .query_provenance(ProvenanceFilter {
            q: None,
            segment: Some(SopSegment::Ebis),
            doc_id: Some(doc_id.clone()),
            as_of: Utc::now(),
            include_invalid: true,
            allow_admin_only: false,
            limit: 2,
            cursor: None,
        })
        .await
        .expect("page1");
    assert_eq!(page1.items.len(), 2);
    let next = page1.next_cursor.expect("next cursor");
    let page2 = repo
        .query_provenance(ProvenanceFilter {
            q: None,
            segment: Some(SopSegment::Ebis),
            doc_id: Some(doc_id.clone()),
            as_of: Utc::now(),
            include_invalid: true,
            allow_admin_only: false,
            limit: 2,
            cursor: Some(triage_engine::PageCursor::decode(&next).expect("decode")),
        })
        .await
        .expect("page2");
    assert!(!page2.items.is_empty());
    assert_ne!(page1.items[0].edge_id, page2.items[0].edge_id);

    let counts = repo.health_counts().await.expect("health counts");
    assert!(counts.total_episodes >= 4);

    // Admin-only episode is hidden from office queries.
    let eval_ep = Uuid::new_v4();
    repo.record_episode(RecordEpisodeInput {
        episode_id: eval_ep,
        episode_kind: EpisodeKind::EvalProvenance,
        segment: SopSegment::Ebis,
        role_acl: MemoryRoleAcl::AdminOnly,
        source_ref: format!("eval_run:{eval_ep}"),
        summary: format!("eval {tag}"),
        valid_at: t3,
        content_sha256: format!("{:0<64}", format!("c{tag}")),
        invalidate_active_doc_id: None,
        edges: vec![NewTemporalEdge {
            source: NewTemporalEntity {
                entity_kind: EntityKind::EvalRun,
                canonical_key: format!("eval_run:{eval_ep}"),
                display_name: "eval".to_string(),
                segment: SopSegment::Ebis,
            },
            target: NewTemporalEntity {
                entity_kind: EntityKind::Segment,
                canonical_key: "seg:EBIS".to_string(),
                display_name: "EBIS".to_string(),
                segment: SopSegment::Ebis,
            },
            relation: TemporalRelation::EvaluatedSegment,
            fact: format!("secret eval {tag}"),
            doc_id: None,
            doc_version: None,
            segment: SopSegment::Ebis,
            role_acl: MemoryRoleAcl::AdminOnly,
            valid_at: t3,
        }],
    })
    .await
    .expect("eval ep");

    let office_search = repo
        .query_provenance(ProvenanceFilter {
            q: Some(format!("secret eval {tag}")),
            segment: Some(SopSegment::Ebis),
            doc_id: None,
            as_of: Utc::now(),
            include_invalid: true,
            allow_admin_only: false,
            limit: 10,
            cursor: None,
        })
        .await
        .expect("office search");
    assert!(office_search.items.is_empty());

    let admin_search = repo
        .query_provenance(ProvenanceFilter {
            q: Some(format!("secret eval {tag}")),
            segment: Some(SopSegment::Ebis),
            doc_id: None,
            as_of: Utc::now(),
            include_invalid: true,
            allow_admin_only: true,
            limit: 10,
            cursor: None,
        })
        .await
        .expect("admin search");
    assert_eq!(admin_search.items.len(), 1);

    // DB CHECK rejects non-64-hex content_sha256.
    let bad_sha = sqlx::query(
        "INSERT INTO temporal_episodes (
             episode_id, episode_kind, segment, role_acl, source_ref, summary, valid_at, content_sha256
         ) VALUES ($1, 'sop_revision', 'EBIS', 'all_office', $2, 'bad', NOW(), 'NOT_HEX')",
    )
    .bind(Uuid::new_v4())
    .bind(format!("bad:{tag}"))
    .execute(database.pool())
    .await;
    assert!(
        bad_sha.is_err(),
        "DB CHECK must reject invalid content_sha256"
    );

    let eps = repo
        .list_episodes(EpisodeListFilter {
            episode_kind: Some(EpisodeKind::EvalProvenance),
            segment: Some(SopSegment::Ebis),
            limit: 50,
            cursor: None,
        })
        .await
        .expect("list eps");
    assert!(eps.items.iter().any(|e| e.episode_id == eval_ep));
}

#[tokio::test]
async fn incident_summary_soft_expires_duplicate_active_edges_on_postgres() {
    use triage_engine::memory::{
        EntityKind, EpisodeKind, MemoryRoleAcl, NewTemporalEdge, NewTemporalEntity,
        RecordEpisodeInput, SqlxTemporalMemoryRepository, TemporalMemoryRepository,
        TemporalRelation,
    };

    let Some(database) = database().await else {
        eprintln!("{SKIP}");
        return;
    };
    let repo = SqlxTemporalMemoryRepository::new(database.pool().clone());
    let docs = SqlxDocumentRepository::new(database.pool().clone());
    let tag = Uuid::new_v4().simple().to_string();
    let doc_id = format!("dedup-{tag}");
    let now = Utc::now();
    docs.promote_version(&DocumentPromotion {
        doc_id: doc_id.clone(),
        source_filename: format!("SOP {doc_id}.docx"),
        segment: SopSegment::Ebis,
        source_type: SourceType::Sop,
        role_acl: vec!["user_kantor".to_string(), "admin_sop".to_string()],
        new_version: 1,
        allow_rollback: false,
        valid_from: now - chrono::Duration::minutes(5),
        chunk_count: 1,
        updated_at: now - chrono::Duration::minutes(5),
    })
    .await
    .expect("seed sop_documents v1");

    let doc_entity = NewTemporalEntity {
        entity_kind: EntityKind::SopDocument,
        canonical_key: format!("sop:{doc_id}:v1"),
        display_name: format!("{doc_id} v1"),
        segment: SopSegment::Ebis,
    };
    let seg_entity = NewTemporalEntity {
        entity_kind: EntityKind::Segment,
        canonical_key: "seg:EBIS".to_string(),
        display_name: "EBIS".to_string(),
        segment: SopSegment::Ebis,
    };
    let base_fact = format!("Incident verdict (grounded) in segment EBIS cited SOP {doc_id} v1");
    let make_edge = |fact: String| NewTemporalEdge {
        source: doc_entity.clone(),
        target: seg_entity.clone(),
        relation: TemporalRelation::AppliesToSegment,
        fact,
        doc_id: Some(doc_id.clone()),
        doc_version: Some(1),
        segment: SopSegment::Ebis,
        role_acl: MemoryRoleAcl::AllOffice,
        valid_at: now,
    };

    // Seed matching sop_revision edge that must never be soft-expired by incident summaries.
    repo.record_episode(RecordEpisodeInput {
        episode_id: Uuid::new_v4(),
        episode_kind: EpisodeKind::SopRevision,
        segment: SopSegment::Ebis,
        role_acl: MemoryRoleAcl::AllOffice,
        source_ref: format!("doc:{doc_id}:v1"),
        summary: format!("sop baseline {tag}"),
        valid_at: now,
        content_sha256: format!("{:0<64}", format!("0{tag}")),
        invalidate_active_doc_id: Some(doc_id.clone()),
        edges: vec![make_edge(base_fact.clone())],
    })
    .await
    .expect("seed sop_revision");

    let s1_ref = format!("session:dedup-1-{tag}");
    let s2_ref = format!("session:dedup-2-{tag}");
    let s3_ref = format!("session:dedup-3-{tag}");
    let ep1 = Uuid::new_v4();
    let ep2 = Uuid::new_v4();
    let ep3 = Uuid::new_v4();

    let r1 = repo
        .record_episode(RecordEpisodeInput {
            episode_id: ep1,
            episode_kind: EpisodeKind::IncidentSummary,
            segment: SopSegment::Ebis,
            role_acl: MemoryRoleAcl::AllOffice,
            source_ref: s1_ref.clone(),
            summary: format!("inc1 {tag}"),
            valid_at: now,
            content_sha256: format!("{:0<64}", format!("1{tag}")),
            invalidate_active_doc_id: None,
            edges: vec![make_edge(format!("  {base_fact}  "))],
        })
        .await
        .expect("incident 1");
    assert_eq!(r1.created_edges, 1);

    // Intra-call normalized duplicate must collapse to 1 inserted row.
    let r2 = repo
        .record_episode(RecordEpisodeInput {
            episode_id: ep2,
            episode_kind: EpisodeKind::IncidentSummary,
            segment: SopSegment::Ebis,
            role_acl: MemoryRoleAcl::AllOffice,
            source_ref: s2_ref.clone(),
            summary: format!("inc2 {tag}"),
            valid_at: now,
            content_sha256: format!("{:0<64}", format!("2{tag}")),
            invalidate_active_doc_id: None,
            edges: vec![
                make_edge(format!(
                    "\t{}\n",
                    base_fact.replace(' ', "   ").to_ascii_uppercase()
                )),
                make_edge(base_fact.clone()),
            ],
        })
        .await
        .expect("incident 2");
    assert_eq!(r2.created_edges, 1);

    let r3 = repo
        .record_episode(RecordEpisodeInput {
            episode_id: ep3,
            episode_kind: EpisodeKind::IncidentSummary,
            segment: SopSegment::Ebis,
            role_acl: MemoryRoleAcl::AllOffice,
            source_ref: s3_ref.clone(),
            summary: format!("inc3 {tag}"),
            valid_at: now,
            content_sha256: format!("{:0<64}", format!("3{tag}")),
            invalidate_active_doc_id: None,
            edges: vec![make_edge(base_fact.clone())],
        })
        .await
        .expect("incident 3");
    assert_eq!(r3.created_edges, 1);

    let total_inc: i64 = sqlx::query_scalar(
        "SELECT COUNT(*)::BIGINT
         FROM temporal_edges e
         JOIN temporal_episodes ep ON ep.episode_id = e.episode_id
         WHERE e.doc_id = $1 AND ep.episode_kind = 'incident_summary'",
    )
    .bind(&doc_id)
    .fetch_one(database.pool())
    .await
    .expect("count total incident edges");
    assert_eq!(total_inc, 3, "older rows must remain append-only");

    let active_inc: i64 = sqlx::query_scalar(
        "SELECT COUNT(*)::BIGINT
         FROM temporal_edges e
         JOIN temporal_episodes ep ON ep.episode_id = e.episode_id
         WHERE e.doc_id = $1 AND ep.episode_kind = 'incident_summary'
           AND e.invalid_at IS NULL AND e.expired_at IS NULL",
    )
    .bind(&doc_id)
    .fetch_one(database.pool())
    .await
    .expect("count active incident edges");
    assert_eq!(active_inc, 1);

    let expired_inc: i64 = sqlx::query_scalar(
        "SELECT COUNT(*)::BIGINT
         FROM temporal_edges e
         JOIN temporal_episodes ep ON ep.episode_id = e.episode_id
         WHERE e.doc_id = $1 AND ep.episode_kind = 'incident_summary'
           AND e.invalid_at IS NULL AND e.expired_at IS NOT NULL
           AND e.expired_at >= e.created_at",
    )
    .bind(&doc_id)
    .fetch_one(database.pool())
    .await
    .expect("count expired incident edges");
    assert_eq!(expired_inc, 2);

    assert!(!repo.active_incident_exists(&s1_ref).await.expect("s1"));
    assert!(!repo.active_incident_exists(&s2_ref).await.expect("s2"));
    assert!(repo.active_incident_exists(&s3_ref).await.expect("s3"));

    let sop_active: i64 = sqlx::query_scalar(
        "SELECT COUNT(*)::BIGINT
         FROM temporal_edges e
         JOIN temporal_episodes ep ON ep.episode_id = e.episode_id
         WHERE e.doc_id = $1 AND ep.episode_kind = 'sop_revision'
           AND e.invalid_at IS NULL AND e.expired_at IS NULL",
    )
    .bind(&doc_id)
    .fetch_one(database.pool())
    .await
    .expect("count active sop_revision edges");
    assert_eq!(sop_active, 1);

    // Concurrent identical IncidentSummary inserts serialize on entity locks -> 1 active row.
    let c1_ref = format!("session:dedup-c1-{tag}");
    let c2_ref = format!("session:dedup-c2-{tag}");
    let mk_conc = |sref: String, seed: &str| RecordEpisodeInput {
        episode_id: Uuid::new_v4(),
        episode_kind: EpisodeKind::IncidentSummary,
        segment: SopSegment::Ebis,
        role_acl: MemoryRoleAcl::AllOffice,
        source_ref: sref,
        summary: format!("conc {seed} {tag}"),
        valid_at: now,
        content_sha256: format!("{:0<64}", format!("{seed}{tag}")),
        invalidate_active_doc_id: None,
        edges: vec![make_edge(base_fact.clone())],
    };
    let (cr1, cr2) = tokio::join!(
        repo.record_episode(mk_conc(c1_ref.clone(), "4")),
        repo.record_episode(mk_conc(c2_ref.clone(), "5"))
    );
    cr1.expect("conc 1");
    cr2.expect("conc 2");
    let active_after_conc: i64 = sqlx::query_scalar(
        "SELECT COUNT(*)::BIGINT
         FROM temporal_edges e
         JOIN temporal_episodes ep ON ep.episode_id = e.episode_id
         WHERE e.doc_id = $1 AND ep.episode_kind = 'incident_summary'
           AND e.invalid_at IS NULL AND e.expired_at IS NULL",
    )
    .bind(&doc_id)
    .fetch_one(database.pool())
    .await
    .expect("count active after concurrent");
    assert_eq!(active_after_conc, 1);

    // Invalidating whichever concurrent winner stayed active leaves 0 active incident edges.
    let winner_ref = if repo
        .active_incident_exists(&c1_ref)
        .await
        .expect("check c1")
    {
        c1_ref
    } else {
        c2_ref
    };
    let inv = repo
        .invalidate_incident_edges_by_source_ref(&winner_ref, Utc::now())
        .await
        .expect("invalidate winner");
    assert_eq!(inv, 1);
    assert!(!repo
        .active_incident_exists(&winner_ref)
        .await
        .expect("after inv"));

    let active_final: i64 = sqlx::query_scalar(
        "SELECT COUNT(*)::BIGINT
         FROM temporal_edges e
         JOIN temporal_episodes ep ON ep.episode_id = e.episode_id
         WHERE e.doc_id = $1 AND ep.episode_kind = 'incident_summary'
           AND e.invalid_at IS NULL AND e.expired_at IS NULL",
    )
    .bind(&doc_id)
    .fetch_one(database.pool())
    .await
    .expect("count final active incident edges");
    assert_eq!(active_final, 0);

    let sop_active_after: i64 = sqlx::query_scalar(
        "SELECT COUNT(*)::BIGINT
         FROM temporal_edges e
         JOIN temporal_episodes ep ON ep.episode_id = e.episode_id
         WHERE e.doc_id = $1 AND ep.episode_kind = 'sop_revision'
           AND e.invalid_at IS NULL AND e.expired_at IS NULL",
    )
    .bind(&doc_id)
    .fetch_one(database.pool())
    .await
    .expect("count final active sop_revision edges");
    assert_eq!(sop_active_after, 1);
}

#[tokio::test]
async fn incident_summary_normalizes_unicode_and_unnormalized_rows_on_postgres() {
    use triage_engine::memory::{
        EntityKind, EpisodeKind, MemoryRoleAcl, NewTemporalEdge, NewTemporalEntity,
        RecordEpisodeInput, SqlxTemporalMemoryRepository, TemporalMemoryRepository,
        TemporalRelation,
    };

    let Some(database) = database().await else {
        eprintln!("{SKIP}");
        return;
    };
    let repo = SqlxTemporalMemoryRepository::new(database.pool().clone());
    let tag = Uuid::new_v4().simple().to_string();
    let now = Utc::now();
    let src_key = format!("seg:UNI-{tag}");
    let dst_key = format!("err:UNI-{tag}");
    let src = NewTemporalEntity {
        entity_kind: EntityKind::Segment,
        canonical_key: src_key.clone(),
        display_name: "EBIS".to_string(),
        segment: SopSegment::Ebis,
    };
    let dst = NewTemporalEntity {
        entity_kind: EntityKind::ErrorCode,
        canonical_key: dst_key.clone(),
        display_name: dst_key.clone(),
        segment: SopSegment::Ebis,
    };
    let make_edge = |fact: &str| NewTemporalEdge {
        source: src.clone(),
        target: dst.clone(),
        relation: TemporalRelation::ReferencesErrorCode,
        fact: fact.to_string(),
        doc_id: None,
        doc_version: None,
        segment: SopSegment::Ebis,
        role_acl: MemoryRoleAcl::AllOffice,
        valid_at: now,
    };
    let record_fact = |seed: &str, fact: &str| RecordEpisodeInput {
        episode_id: Uuid::new_v4(),
        episode_kind: EpisodeKind::IncidentSummary,
        segment: SopSegment::Ebis,
        role_acl: MemoryRoleAcl::AllOffice,
        source_ref: format!("session:uni-{seed}-{tag}"),
        summary: format!("unicode norm {seed} {tag}"),
        valid_at: now,
        content_sha256: format!("{:0<64}", format!("{seed}{tag}")),
        invalidate_active_doc_id: None,
        edges: vec![make_edge(fact)],
    };

    // First write creates the entities; then insert a raw unnormalized row directly in SQL.
    repo.record_episode(record_fact("1", "A\u{00A0}B"))
        .await
        .expect("seed nbsp incident");
    let src_id: Uuid = sqlx::query_scalar(
        "SELECT entity_id FROM temporal_entities WHERE entity_kind = 'segment' AND canonical_key = $1",
    )
    .bind(&src_key)
    .fetch_one(database.pool())
    .await
    .expect("fetch src entity");
    let dst_id: Uuid = sqlx::query_scalar(
        "SELECT entity_id FROM temporal_entities WHERE entity_kind = 'error_code' AND canonical_key = $1",
    )
    .bind(&dst_key)
    .fetch_one(database.pool())
    .await
    .expect("fetch dst entity");
    let raw_ep_id = Uuid::new_v4();
    let raw_edge_id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO temporal_episodes (
             episode_id, episode_kind, segment, role_acl, source_ref, summary, valid_at, content_sha256
         ) VALUES ($1, 'incident_summary', 'EBIS', 'all_office', $2, 'raw unnormalized', $3, $4)",
    )
    .bind(raw_ep_id)
    .bind(format!("session:uni-raw-{tag}"))
    .bind(now)
    .bind(format!("{:0<64}", format!("a{tag}")))
    .execute(database.pool())
    .await
    .expect("insert raw unnormalized episode");
    sqlx::query(
        "INSERT INTO temporal_edges (
             edge_id, episode_id, source_entity_id, target_entity_id,
             relation, fact, doc_id, doc_version, segment, role_acl, valid_at
         ) VALUES ($1, $2, $3, $4, 'references_error_code', $5, NULL, NULL, 'EBIS', 'all_office', $6)",
    )
    .bind(raw_edge_id)
    .bind(raw_ep_id)
    .bind(src_id)
    .bind(dst_id)
    .bind("  A\u{00A0}\u{00A0}B  ")
    .bind(now)
    .execute(database.pool())
    .await
    .expect("insert raw unnormalized edge");

    // ASCII control/tab/newline whitespace and plain lowercase both match via Rust canonicalizer.
    repo.record_episode(record_fact("2", "\tA  \n B\t"))
        .await
        .expect("tab/newline whitespace");
    repo.record_episode(record_fact("3", "a b"))
        .await
        .expect("lowercase plain");

    // Non-ASCII uppercase ("CAFÉ" / "ÜBER") must match lowercase ("café" / "über").
    repo.record_episode(record_fact("4", "CAFÉ"))
        .await
        .expect("CAFÉ");
    repo.record_episode(record_fact("5", "café"))
        .await
        .expect("café");
    repo.record_episode(record_fact("6", "ÜBER"))
        .await
        .expect("ÜBER");
    repo.record_episode(record_fact("7", "über"))
        .await
        .expect("über");

    let raw_expired: bool = sqlx::query_scalar(
        "SELECT expired_at IS NOT NULL AND invalid_at IS NULL AND expired_at >= created_at
         FROM temporal_edges WHERE edge_id = $1",
    )
    .bind(raw_edge_id)
    .fetch_one(database.pool())
    .await
    .expect("check raw edge expired");
    assert!(
        raw_expired,
        "pre-existing unnormalized SQL row must be soft-expired"
    );

    let total: i64 = sqlx::query_scalar(
        "SELECT COUNT(*)::BIGINT FROM temporal_edges
         WHERE source_entity_id = $1 AND target_entity_id = $2",
    )
    .bind(src_id)
    .bind(dst_id)
    .fetch_one(database.pool())
    .await
    .expect("count total edges");
    assert_eq!(total, 8, "all 8 incident edges must remain append-only");

    let mut active_facts: Vec<String> = sqlx::query_scalar(
        "SELECT fact FROM temporal_edges
         WHERE source_entity_id = $1 AND target_entity_id = $2
           AND invalid_at IS NULL AND expired_at IS NULL
         ORDER BY fact",
    )
    .bind(src_id)
    .bind(dst_id)
    .fetch_all(database.pool())
    .await
    .expect("fetch active facts");
    active_facts.sort();
    assert_eq!(active_facts, vec!["a b", "café", "über"]);
}

#[tokio::test]
async fn incident_feedback_invalidation_and_replacement_share_edge_lock_order() {
    use tokio::sync::Barrier;
    use triage_engine::memory::{
        EntityKind, EpisodeKind, MemoryRoleAcl, NewTemporalEdge, NewTemporalEntity,
        RecordEpisodeInput, SqlxTemporalMemoryRepository, TemporalMemoryRepository,
        TemporalRelation,
    };

    let Some(database) = database().await else {
        eprintln!("{SKIP}");
        return;
    };
    let db_url = std::env::var("TRIAGE_TEST_DATABASE_URL").expect("live PG URL");
    let pool_a = Database::connect(&db_url, 2, 5_000)
        .await
        .expect("pool_a")
        .pool()
        .clone();
    let pool_b = Database::connect(&db_url, 2, 5_000)
        .await
        .expect("pool_b")
        .pool()
        .clone();
    let pool_ctl = Database::connect(&db_url, 2, 5_000)
        .await
        .expect("pool_ctl")
        .pool()
        .clone();
    let repo_a = SqlxTemporalMemoryRepository::new(pool_a.clone());
    let repo_b = SqlxTemporalMemoryRepository::new(pool_b.clone());
    let docs = SqlxDocumentRepository::new(database.pool().clone());
    let tag = Uuid::new_v4().simple().to_string();
    let now = Utc::now();

    for round in 0..8usize {
        let doc_id = format!("lockord-{round}-{tag}");
        docs.promote_version(&DocumentPromotion {
            doc_id: doc_id.clone(),
            source_filename: format!("SOP {doc_id}.docx"),
            segment: SopSegment::Ebis,
            source_type: SourceType::Sop,
            role_acl: vec!["user_kantor".to_string(), "admin_sop".to_string()],
            new_version: 1,
            allow_rollback: false,
            valid_from: now - Duration::minutes(5),
            chunk_count: 1,
            updated_at: now - Duration::minutes(5),
        })
        .await
        .expect("seed doc");

        let doc_entity = NewTemporalEntity {
            entity_kind: EntityKind::SopDocument,
            canonical_key: format!("sop:{doc_id}:v1"),
            display_name: format!("{doc_id} v1"),
            segment: SopSegment::Ebis,
        };
        let seg_entity = NewTemporalEntity {
            entity_kind: EntityKind::Segment,
            canonical_key: format!("seg:LOCK-{round}-{tag}"),
            display_name: "EBIS".to_string(),
            segment: SopSegment::Ebis,
        };
        let err_entity = NewTemporalEntity {
            entity_kind: EntityKind::ErrorCode,
            canonical_key: format!("err:LOCK-{round}-{tag}"),
            display_name: "ERR-LOCK".to_string(),
            segment: SopSegment::Ebis,
        };
        let edges = vec![
            NewTemporalEdge {
                source: doc_entity.clone(),
                target: seg_entity,
                relation: TemporalRelation::AppliesToSegment,
                fact: format!("Incident verdict in segment EBIS cited {doc_id} v1"),
                doc_id: Some(doc_id.clone()),
                doc_version: Some(1),
                segment: SopSegment::Ebis,
                role_acl: MemoryRoleAcl::AllOffice,
                valid_at: now,
            },
            NewTemporalEdge {
                source: doc_entity,
                target: err_entity,
                relation: TemporalRelation::ReferencesErrorCode,
                fact: format!("Incident verdict error code cited {doc_id} v1"),
                doc_id: Some(doc_id.clone()),
                doc_version: Some(1),
                segment: SopSegment::Ebis,
                role_acl: MemoryRoleAcl::AllOffice,
                valid_at: now,
            },
        ];

        let orig_ref = format!("session:lock-orig-{round}-{tag}");
        let orig_ep = Uuid::new_v4();
        let repl_ref = format!("session:lock-repl-{round}-{tag}");
        let repl_ep = Uuid::new_v4();

        let seeded = repo_a
            .record_episode(RecordEpisodeInput {
                episode_id: orig_ep,
                episode_kind: EpisodeKind::IncidentSummary,
                segment: SopSegment::Ebis,
                role_acl: MemoryRoleAcl::AllOffice,
                source_ref: orig_ref.clone(),
                summary: format!("lock orig {round} {tag}"),
                valid_at: now,
                content_sha256: format!("{:0<64}", format!("a{round}{tag}")),
                invalidate_active_doc_id: None,
                edges: edges.clone(),
            })
            .await
            .expect("seed original 2-edge episode");
        assert_eq!(seeded.created_edges, 2);

        let edge_ids: Vec<Uuid> = sqlx::query_scalar(
            "SELECT edge_id FROM temporal_edges WHERE episode_id = $1 ORDER BY edge_id",
        )
        .bind(orig_ep)
        .fetch_all(&pool_ctl)
        .await
        .expect("fetch sorted edge_ids");
        assert_eq!(edge_ids.len(), 2);
        let low_id = edge_ids[0];

        // On round 0, hold the lowest edge_id in a separate transaction until both racing
        // queries block on row locks so lock acquisition order is actively contended.
        let mut holder = if round == 0 {
            let mut tx = pool_ctl.begin().await.expect("begin holder tx");
            let holder_pid: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
                .fetch_one(&mut *tx)
                .await
                .expect("holder pid");
            let locked_id: Uuid = sqlx::query_scalar(
                "SELECT edge_id FROM temporal_edges WHERE edge_id = $1 FOR UPDATE",
            )
            .bind(low_id)
            .fetch_one(&mut *tx)
            .await
            .expect("hold low edge_id");
            assert_eq!(locked_id, low_id);
            Some((tx, holder_pid))
        } else {
            None
        };

        let barrier = Arc::new(Barrier::new(2));
        let b1 = Arc::clone(&barrier);
        let b2 = Arc::clone(&barrier);
        let r_a = repo_a.clone();
        let r_b = repo_b.clone();
        let orig_ref_task = orig_ref.clone();
        let repl_input = RecordEpisodeInput {
            episode_id: repl_ep,
            episode_kind: EpisodeKind::IncidentSummary,
            segment: SopSegment::Ebis,
            role_acl: MemoryRoleAcl::AllOffice,
            source_ref: repl_ref.clone(),
            summary: format!("lock repl {round} {tag}"),
            valid_at: now,
            content_sha256: format!("{:0<64}", format!("b{round}{tag}")),
            invalidate_active_doc_id: None,
            edges,
        };

        let inv_task = tokio::spawn(async move {
            b1.wait().await;
            r_a.invalidate_incident_edges_by_source_ref(&orig_ref_task, Utc::now())
                .await
        });
        let repl_task = tokio::spawn(async move {
            b2.wait().await;
            r_b.record_episode(repl_input).await
        });

        if let Some((tx, holder_pid)) = holder.take() {
            let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(2);
            while tokio::time::Instant::now() < deadline {
                let waiting: i64 = sqlx::query_scalar(
                    "SELECT COUNT(*)::BIGINT FROM pg_stat_activity
                     WHERE datname = current_database()
                       AND wait_event_type = 'Lock'
                       AND pid <> $1",
                )
                .bind(holder_pid)
                .fetch_one(&pool_ctl)
                .await
                .unwrap_or(0);
                if waiting >= 2 {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(15)).await;
            }
            tx.rollback().await.expect("release holder lock");
        }

        let inv_res = inv_task.await.expect("inv join");
        let repl_res = repl_task.await.expect("repl join");
        let inv_count = inv_res.expect("invalidate must succeed without deadlock");
        let repl_out = repl_res.expect("replacement must succeed without deadlock");
        assert_eq!(repl_out.created_edges, 2);
        assert!(
            inv_count == 0 || inv_count == 2,
            "atomic lock ordering must invalidate either 0 or both edges, got {inv_count}"
        );

        let total_rows: i64 =
            sqlx::query_scalar("SELECT COUNT(*)::BIGINT FROM temporal_edges WHERE doc_id = $1")
                .bind(&doc_id)
                .fetch_one(&pool_ctl)
                .await
                .expect("count total rows");
        assert_eq!(total_rows, 4);

        let orig_invalidated: i64 = sqlx::query_scalar(
            "SELECT COUNT(*)::BIGINT FROM temporal_edges
             WHERE episode_id = $1 AND invalid_at IS NOT NULL AND expired_at IS NULL",
        )
        .bind(orig_ep)
        .fetch_one(&pool_ctl)
        .await
        .expect("count orig invalidated");
        let orig_expired: i64 = sqlx::query_scalar(
            "SELECT COUNT(*)::BIGINT FROM temporal_edges
             WHERE episode_id = $1 AND invalid_at IS NULL AND expired_at IS NOT NULL
               AND expired_at >= created_at",
        )
        .bind(orig_ep)
        .fetch_one(&pool_ctl)
        .await
        .expect("count orig expired");
        let repl_active: i64 = sqlx::query_scalar(
            "SELECT COUNT(*)::BIGINT FROM temporal_edges
             WHERE episode_id = $1 AND invalid_at IS NULL AND expired_at IS NULL",
        )
        .bind(repl_ep)
        .fetch_one(&pool_ctl)
        .await
        .expect("count repl active");

        assert_eq!(repl_active, 2, "replacement episode edges must stay active");
        if inv_count == 2 {
            assert_eq!((orig_invalidated, orig_expired), (2, 0));
        } else {
            assert_eq!((orig_invalidated, orig_expired), (0, 2));
        }
    }
}

#[tokio::test]
async fn automation_repository_enforces_db_checks_and_review_locks() {
    use triage_engine::automation::{
        ApprovalDecision, ApprovalStatus, AutomationApprovalFilter, AutomationApprovalRecord,
        AutomationRepository, AutomationRunFilter, AutomationRunRecord, AutomationRunStatus,
        AutomationWorkflowKind, SqlxAutomationRepository, TriggerSource,
    };

    let Some(database) = database().await else {
        eprintln!("{SKIP}");
        return;
    };
    let admin_id = Uuid::new_v4();
    let tag = Uuid::new_v4().simple().to_string();
    sqlx::query(
        "INSERT INTO users (user_id, username, password_hash, role) VALUES ($1, $2, 'hash', 'admin_sop')",
    )
    .bind(admin_id)
    .bind(format!("auto-admin-{tag}"))
    .execute(database.pool())
    .await
    .expect("insert admin");

    let repo = SqlxAutomationRepository::new(database.pool().clone());
    let started = Utc::now();
    let run_id = Uuid::new_v4();
    repo.create_run(AutomationRunRecord {
        run_id,
        workflow_kind: AutomationWorkflowKind::SopFreshnessAudit,
        trigger_source: TriggerSource::ManualAdmin,
        triggered_by: Some(admin_id),
        status: AutomationRunStatus::Running,
        items_scanned: 0,
        findings_count: 0,
        summary: format!("run {tag}"),
        started_at: started,
        finished_at: None,
    })
    .await
    .expect("create run");

    repo.finish_run(AutomationRunRecord {
        run_id,
        workflow_kind: AutomationWorkflowKind::SopFreshnessAudit,
        trigger_source: TriggerSource::ManualAdmin,
        triggered_by: Some(admin_id),
        status: AutomationRunStatus::Completed,
        items_scanned: 5,
        findings_count: 2,
        summary: format!("completed {tag}"),
        started_at: started,
        finished_at: Some(Utc::now()),
    })
    .await
    .expect("finish run");

    let approval_id = Uuid::new_v4();
    repo.create_approval(AutomationApprovalRecord {
        approval_id,
        run_id,
        workflow_kind: AutomationWorkflowKind::SopFreshnessAudit,
        title: format!("Freshness Audit {tag}"),
        draft_markdown: format!("# Draft {tag}"),
        draft_sha256: format!("{:0<64}", format!("f{tag}")),
        status: ApprovalStatus::Pending,
        reviewed_by: None,
        review_note: None,
        reviewed_at: None,
        created_at: Utc::now(),
    })
    .await
    .expect("create approval");

    // DB CHECK rejects approved without reviewer/reviewed_at.
    let bad = sqlx::query(
        "INSERT INTO automation_approvals (
             approval_id, run_id, workflow_kind, title, draft_markdown, draft_sha256, status
         ) VALUES ($1, $2, 'sop_freshness_audit', 'bad', '# bad', $3, 'approved')",
    )
    .bind(Uuid::new_v4())
    .bind(run_id)
    .bind("a".repeat(64))
    .execute(database.pool())
    .await;
    assert!(
        bad.is_err(),
        "DB CHECK must reject approved without reviewer"
    );

    let decided = repo
        .decide_approval(
            approval_id,
            ApprovalDecision::Approved,
            admin_id,
            Some("verified".to_string()),
            Utc::now(),
        )
        .await
        .expect("approve");
    assert_eq!(decided.status, ApprovalStatus::Approved);

    let conflict = repo
        .decide_approval(
            approval_id,
            ApprovalDecision::Rejected,
            admin_id,
            None,
            Utc::now(),
        )
        .await
        .expect_err("double review conflict");
    assert_eq!(conflict.code, TriageErrorCode::ReviewConflict);

    assert!(repo.get_approval(approval_id).await.expect("get").is_some());
    let runs = repo
        .list_runs(AutomationRunFilter {
            workflow_kind: Some(AutomationWorkflowKind::SopFreshnessAudit),
            limit: 50,
            cursor: None,
        })
        .await
        .expect("list runs");
    assert!(runs.items.iter().any(|r| r.run_id == run_id));
    let apps = repo
        .list_approvals(AutomationApprovalFilter {
            status: Some(ApprovalStatus::Approved),
            workflow_kind: Some(AutomationWorkflowKind::SopFreshnessAudit),
            limit: 50,
            cursor: None,
        })
        .await
        .expect("list apps");
    assert!(apps.items.iter().any(|a| a.approval_id == approval_id));
}

#[tokio::test]
async fn live_feedback_repository_upsert_check_constraint_and_admin_cursor() {
    use triage_engine::{
        FeedbackAdminFilter, FeedbackRating, FeedbackReasonCode, FeedbackRepository,
        SqlxFeedbackRepository, UpsertFeedback,
    };

    let Some(db) = database().await else {
        eprintln!("{SKIP}");
        return;
    };
    let user_id = seeded_user(&db).await;
    let sessions = SqlxSessionRepository::new(db.pool().clone());
    let session_id = Uuid::new_v4();
    sessions
        .create(&NewSession {
            session_id,
            user_id,
            segment: Some(SopSegment::Ebis),
            created_at: Utc::now(),
        })
        .await
        .expect("create session");
    let repo = SqlxFeedbackRepository::new(db.pool().clone());

    let t0 = Utc::now();
    let first = repo
        .upsert(UpsertFeedback {
            session_id,
            turn_index: 0,
            user_id,
            rating: FeedbackRating::Unhelpful,
            reason_code: Some(FeedbackReasonCode::Inaccurate),
            note: Some("kurang lengkap".to_string()),
            now: t0,
        })
        .await
        .expect("first upsert");

    // Second upsert on same (session_id, turn_index, user_id) preserves feedback_id & created_at.
    let t1 = t0 + Duration::seconds(2);
    let updated = repo
        .upsert(UpsertFeedback {
            session_id,
            turn_index: 0,
            user_id,
            rating: FeedbackRating::Helpful,
            reason_code: None,
            note: None,
            now: t1,
        })
        .await
        .expect("second upsert");
    assert_eq!(updated.feedback_id, first.feedback_id);
    assert_eq!(updated.created_at, first.created_at);
    assert_eq!(updated.rating, FeedbackRating::Helpful);

    // Direct SQL CHECK enforcement: rating='helpful' with non-null reason_code must fail at DB layer!
    let check_err = sqlx::query(
        "INSERT INTO triage_feedback \
         (feedback_id, session_id, turn_index, user_id, rating, reason_code) \
         VALUES ($1, $2, 5, $3, 'helpful', 'inaccurate')",
    )
    .bind(Uuid::new_v4())
    .bind(session_id)
    .bind(user_id)
    .execute(db.pool())
    .await
    .expect_err("DB CHECK must reject helpful + reason_code");
    assert!(check_err
        .to_string()
        .contains("triage_feedback_reason_requires_unhelpful"));

    // Insert a second turn feedback for cursor pagination.
    let second = repo
        .upsert(UpsertFeedback {
            session_id,
            turn_index: 1,
            user_id,
            rating: FeedbackRating::Unhelpful,
            reason_code: Some(FeedbackReasonCode::WrongSop),
            note: Some("salah dokumen".to_string()),
            now: t0 + Duration::seconds(4),
        })
        .await
        .expect("turn 1 upsert");

    let per_session = repo
        .list_for_session(session_id, user_id)
        .await
        .expect("list_for_session");
    assert_eq!(per_session.len(), 2);
    assert_eq!(per_session[0].turn_index, 0);
    assert_eq!(per_session[1].turn_index, 1);

    let page = repo
        .list_admin(FeedbackAdminFilter {
            rating: Some(FeedbackRating::Unhelpful),
            limit: 50,
            cursor: None,
        })
        .await
        .expect("list_admin");
    assert!(page
        .items
        .iter()
        .any(|r| r.feedback_id == second.feedback_id));

    // Exercise live SQL keyset cursor pagination (limit=1 -> cursor -> page 2) with Option<Uuid>.
    let page1 = repo
        .list_admin(FeedbackAdminFilter {
            rating: None,
            limit: 1,
            cursor: None,
        })
        .await
        .expect("list_admin page 1");
    assert_eq!(page1.items.len(), 1);
    let raw_cursor = page1
        .next_cursor
        .as_deref()
        .expect("at least 2 rows -> page 1 must emit next_cursor");
    let decoded = triage_engine::PageCursor::decode(raw_cursor).expect("decode cursor");
    let page2 = repo
        .list_admin(FeedbackAdminFilter {
            rating: None,
            limit: 1,
            cursor: Some(decoded),
        })
        .await
        .expect("list_admin page 2");
    assert_eq!(page2.items.len(), 1);
    assert_ne!(page1.items[0].feedback_id, page2.items[0].feedback_id);
}

#[tokio::test]
async fn durable_jobs_skip_locked_fencing_backoff_requeue_conflict_and_cursor_work() {
    use triage_engine::{
        DurableJobFilter, DurableJobKind, DurableJobRepository, DurableJobStatus, EnqueueJobInput,
        SqlxDurableJobRepository,
    };

    let Some(database) = database().await else {
        eprintln!("{SKIP}");
        return;
    };
    let repo = SqlxDurableJobRepository::new(database.pool().clone());
    let run_tag = Uuid::new_v4().simple().to_string();
    let t0 = Utc::now();

    // 1. Idempotent enqueue
    let key1 = format!("live-job-{run_tag}-1");
    let key2 = format!("live-job-{run_tag}-2");
    let e1 = repo
        .enqueue(EnqueueJobInput {
            job_kind: DurableJobKind::HermesEvalCycle,
            idempotency_key: key1.clone(),
            payload: serde_json::json!({ "lookback_hours": 12 }),
            priority: 50,
            max_attempts: 2,
            run_after: t0,
            now: t0,
        })
        .await
        .expect("enqueue 1");
    assert!(e1.inserted);

    let e1_dup = repo
        .enqueue(EnqueueJobInput {
            job_kind: DurableJobKind::HermesEvalCycle,
            idempotency_key: key1.clone(),
            payload: serde_json::json!({ "lookback_hours": 24 }),
            priority: 50,
            max_attempts: 2,
            run_after: t0,
            now: t0,
        })
        .await
        .expect("enqueue 1 dup");
    assert!(!e1_dup.inserted);
    assert_eq!(e1_dup.job.job_id, e1.job.job_id);

    let e2 = repo
        .enqueue(EnqueueJobInput {
            job_kind: DurableJobKind::HermesEvalCycle,
            idempotency_key: key2.clone(),
            payload: serde_json::json!({ "lookback_hours": 6 }),
            priority: 40,
            max_attempts: 2,
            run_after: t0,
            now: t0 + chrono::Duration::milliseconds(5),
        })
        .await
        .expect("enqueue 2");
    assert!(e2.inserted);

    // 2. Claim both jobs cleanly (higher priority first)
    let c1 = repo
        .claim_next("pg-worker-a", &[DurableJobKind::HermesEvalCycle], 30, t0)
        .await
        .expect("claim 1")
        .expect("job 1");
    assert_eq!(c1.attempts, 1);

    let c2 = repo
        .claim_next("pg-worker-b", &[DurableJobKind::HermesEvalCycle], 30, t0)
        .await
        .expect("claim 2")
        .expect("job 2");
    assert_ne!(c1.job_id, c2.job_id);

    // 3. Lease expiry reclaim by same worker -> attempt 2; stale attempt 1 fenced!
    let t1 = t0 + chrono::Duration::seconds(35);
    // The synthetic scheduler clock only controls run_after. Expire the two
    // leases in database time, just as advancing by 35s used to do.
    assert_eq!(
        sqlx::query(
            "UPDATE durable_jobs SET lease_expires_at=clock_timestamp()-interval '1 second'
        WHERE job_id IN ($1,$2) AND status='running'"
        )
        .bind(c1.job_id)
        .bind(c2.job_id)
        .execute(database.pool())
        .await
        .unwrap()
        .rows_affected(),
        2
    );
    let reclaimed = repo
        .claim_next("pg-worker-a", &[DurableJobKind::HermesEvalCycle], 30, t1)
        .await
        .expect("reclaim")
        .expect("reclaimed job");
    assert_eq!(reclaimed.job_id, c1.job_id);
    assert_eq!(reclaimed.attempts, 2);

    assert!(!repo
        .complete(c1.job_id, "pg-worker-a", c1.attempts, t1)
        .await
        .expect("stale complete fenced"));

    // 4. Failing attempt 2/2 transitions to dead_letter
    let dl = repo
        .fail(
            reclaimed.job_id,
            "pg-worker-a",
            reclaimed.attempts,
            "MODEL_UNAVAILABLE",
            true,
            t1,
        )
        .await
        .expect("fail to dead_letter")
        .expect("dl row");
    assert_eq!(dl.status, DurableJobStatus::DeadLetter);
    assert!(dl.finished_at.is_some());

    // 5. Active-key collision on requeue returns 409 REVIEW_CONFLICT (never 500)
    let active_collision = repo
        .enqueue(EnqueueJobInput {
            job_kind: DurableJobKind::HermesEvalCycle,
            idempotency_key: dl.idempotency_key.clone(),
            payload: serde_json::json!({}),
            priority: 10,
            max_attempts: 1,
            run_after: t1 + chrono::Duration::hours(1),
            now: t1,
        })
        .await
        .expect("active collision seed");
    assert!(active_collision.inserted);

    let conflict = repo
        .requeue_dead_letter(dl.job_id, t1)
        .await
        .expect_err("must conflict on active key");
    assert_eq!(conflict.code, TriageErrorCode::ReviewConflict);

    // Complete c2 and remove active collision by completing it via claim at t1+2h
    let c2_re = repo
        .claim_next(
            "pg-worker-b",
            &[DurableJobKind::HermesEvalCycle],
            30,
            t1 + chrono::Duration::hours(2),
        )
        .await
        .expect("reclaim c2")
        .expect("c2");
    assert!(repo
        .complete(
            c2_re.job_id,
            "pg-worker-b",
            c2_re.attempts,
            t1 + chrono::Duration::hours(2)
        )
        .await
        .expect("complete c2"));
    let c_col = repo
        .claim_next(
            "pg-worker-b",
            &[DurableJobKind::HermesEvalCycle],
            30,
            t1 + chrono::Duration::hours(2),
        )
        .await
        .expect("claim collision")
        .expect("col");
    assert!(repo
        .complete(
            c_col.job_id,
            "pg-worker-b",
            c_col.attempts,
            t1 + chrono::Duration::hours(2)
        )
        .await
        .expect("complete col"));

    // 6. Clean requeue resets attempts=0, finished_at=None, last_error_code=None
    let t2 = t1 + chrono::Duration::hours(3);
    let requeued = repo
        .requeue_dead_letter(dl.job_id, t2)
        .await
        .expect("requeue");
    assert_eq!(requeued.status, DurableJobStatus::Queued);
    assert_eq!(requeued.attempts, 0);
    assert_eq!(requeued.finished_at, None);
    assert_eq!(requeued.last_error_code, None);

    // Requeued job is genuinely claimable again with attempts=1 and leaves DB clean for future runs
    let re_claimed = repo
        .claim_next("pg-worker-a", &[DurableJobKind::HermesEvalCycle], 30, t2)
        .await
        .expect("re-claim requeued")
        .expect("requeued job");
    assert_eq!(re_claimed.job_id, dl.job_id);
    assert_eq!(re_claimed.attempts, 1);
    assert!(repo
        .complete(re_claimed.job_id, "pg-worker-a", re_claimed.attempts, t2)
        .await
        .expect("complete requeued"));

    // 7. 2-tuple cursor pagination
    let p1 = repo
        .list_admin(DurableJobFilter {
            status: None,
            job_kind: Some(DurableJobKind::HermesEvalCycle),
            limit: 1,
            cursor: None,
        })
        .await
        .expect("list page 1");
    assert_eq!(p1.items.len(), 1);
    let next = p1.next_cursor.as_deref().expect("next_cursor");
    let decoded = triage_engine::PageCursor::decode(next).expect("decode");
    let p2 = repo
        .list_admin(DurableJobFilter {
            status: None,
            job_kind: Some(DurableJobKind::HermesEvalCycle),
            limit: 1,
            cursor: Some(decoded),
        })
        .await
        .expect("list page 2");
    assert_eq!(p2.items.len(), 1);
    assert_ne!(p1.items[0].job_id, p2.items[0].job_id);

    // 8. Live PostgreSQL retry-backoff (attempts < max_attempts) + LEASE_EXPIRED CTE dead-lettering
    let t3 = t2 + chrono::Duration::hours(1);
    let backoff_key = format!("live-job-{run_tag}-backoff");
    let bj = repo
        .enqueue(EnqueueJobInput {
            job_kind: DurableJobKind::KnowledgeConsistencySync,
            idempotency_key: backoff_key,
            payload: serde_json::json!({}),
            priority: 100,
            max_attempts: 2,
            run_after: t3,
            now: t3,
        })
        .await
        .expect("enqueue backoff pg")
        .job;
    let b1 = repo
        .claim_next(
            "pg-worker-backoff",
            &[DurableJobKind::KnowledgeConsistencySync],
            30,
            t3,
        )
        .await
        .expect("claim b1 pg")
        .expect("b1 pg");
    assert_eq!(b1.job_id, bj.job_id);
    assert_eq!(b1.attempts, 1);

    let retry_row = repo
        .fail(
            b1.job_id,
            "pg-worker-backoff",
            b1.attempts,
            "TURN_TIMEOUT",
            true,
            t3,
        )
        .await
        .expect("fail retry pg")
        .expect("retry row");
    assert_eq!(retry_row.status, DurableJobStatus::Queued);
    assert_eq!(retry_row.leased_by, None);
    assert_eq!(retry_row.finished_at, None);
    assert_eq!(retry_row.last_error_code.as_deref(), Some("TURN_TIMEOUT"));
    assert_eq!(
        retry_row.run_after.timestamp_micros(),
        (t3 + chrono::Duration::seconds(30)).timestamp_micros()
    );

    // Not claimable at t3 + 29s; claimable at t3 + 30s (attempt 2/2)
    assert!(repo
        .claim_next(
            "pg-worker-backoff",
            &[DurableJobKind::KnowledgeConsistencySync],
            30,
            t3 + chrono::Duration::seconds(29)
        )
        .await
        .expect("before backoff pg")
        .is_none());
    let b2 = repo
        .claim_next(
            "pg-worker-backoff",
            &[DurableJobKind::KnowledgeConsistencySync],
            30,
            t3 + chrono::Duration::seconds(30),
        )
        .await
        .expect("at backoff pg")
        .expect("b2 pg");
    assert_eq!(b2.job_id, bj.job_id);
    assert_eq!(b2.attempts, 2);

    // Let attempt 2/2 lease expire -> claim_next Step 1 CTE transitions to dead_letter (LEASE_EXPIRED)
    assert_eq!(
        sqlx::query(
            "UPDATE durable_jobs SET lease_expires_at=clock_timestamp()-interval '1 second'
        WHERE job_id=$1 AND status='running'"
        )
        .bind(b2.job_id)
        .execute(database.pool())
        .await
        .unwrap()
        .rows_affected(),
        1
    );
    assert!(repo
        .claim_next(
            "pg-worker-backoff",
            &[DurableJobKind::KnowledgeConsistencySync],
            30,
            t3 + chrono::Duration::seconds(61),
        )
        .await
        .expect("expire cte pg")
        .is_none());
    let dead_pg = repo
        .list_admin(DurableJobFilter {
            status: Some(DurableJobStatus::DeadLetter),
            job_kind: Some(DurableJobKind::KnowledgeConsistencySync),
            limit: 20,
            cursor: None,
        })
        .await
        .expect("list dead pg");
    let expired_pg = dead_pg
        .items
        .iter()
        .find(|r| r.job_id == bj.job_id)
        .expect("expired pg dead_letter");
    assert_eq!(expired_pg.last_error_code.as_deref(), Some("LEASE_EXPIRED"));
    assert!(expired_pg.finished_at.is_some());
}

#[tokio::test]
async fn f15_workflows_and_kanban_postgres_migration_locks_and_idempotency() {
    use triage_engine::kanban::{
        KanbanCardFilter, KanbanCardKind, KanbanColumn, KanbanPriority, KanbanRepository,
        NewKanbanCard, SqlxKanbanRepository, WorkflowResumeDecision,
    };
    use triage_engine::workflows::{
        EdgeBranch, SqlxWorkflowRepository, UpdateWorkflowRow, WorkflowEdge, WorkflowFilter,
        WorkflowGraph, WorkflowNode, WorkflowNodeKind, WorkflowNodePosition, WorkflowNodeRunRecord,
        WorkflowNodeStatus, WorkflowRecord, WorkflowRepository, WorkflowRunRecord,
        WorkflowRunStatus, WorkflowTriggerSource,
    };
    use triage_engine::DurableJobRepository;

    let Some(database) = database().await else {
        eprintln!("{SKIP}");
        return;
    };
    let pool = database.pool().clone();
    let actor_id = seeded_user(&database).await;
    let wf_repo = SqlxWorkflowRepository::new(pool.clone());
    let kb_repo = SqlxKanbanRepository::new(pool.clone());
    let job_repo = triage_engine::SqlxDurableJobRepository::new(pool);

    let now = Utc::now();
    // 1. durable_jobs accepts 'workflow_run' after migration 0014
    let wf_id = Uuid::new_v4();
    let enq = job_repo
        .enqueue(triage_engine::EnqueueJobInput {
            job_kind: triage_engine::DurableJobKind::WorkflowRun,
            idempotency_key: format!("wf-pg-{}", Uuid::new_v4().simple()),
            payload: serde_json::json!({ "workflow_id": wf_id }),
            priority: 0,
            max_attempts: 2,
            run_after: now,
            now,
        })
        .await
        .expect("workflow_run durable job enqueue");
    assert!(enq.inserted);

    // 2. Workflow CRUD + optimistic version conflict + archive
    let graph = WorkflowGraph {
        nodes: vec![
            WorkflowNode {
                id: "t1".into(),
                kind: WorkflowNodeKind::ScheduleTrigger,
                label: "Hourly".into(),
                position: WorkflowNodePosition { x: 0.0, y: 0.0 },
                config: serde_json::json!({ "interval_secs": 3600 }),
            },
            WorkflowNode {
                id: "g1".into(),
                kind: WorkflowNodeKind::HumanApprovalGate,
                label: "Approve".into(),
                position: WorkflowNodePosition { x: 200.0, y: 0.0 },
                config: serde_json::json!({ "title": "Review" }),
            },
        ],
        edges: vec![WorkflowEdge {
            id: "e1".into(),
            source: "t1".into(),
            target: "g1".into(),
            condition_branch: EdgeBranch::Always,
        }],
    };
    let created_wf = wf_repo
        .create_workflow(WorkflowRecord {
            workflow_id: wf_id,
            name: format!("PG WF {}", &wf_id.simple().to_string()[..6]),
            description: "live pg test".into(),
            is_active: true,
            trigger_kind: WorkflowNodeKind::ScheduleTrigger,
            schedule_interval_secs: Some(3600),
            graph: graph.clone(),
            version: 1,
            created_by: None,
            updated_by: None,
            created_at: now,
            updated_at: now,
            archived_at: None,
        })
        .await
        .expect("create workflow");
    assert_eq!(created_wf.version, 1);

    let active_sched = wf_repo
        .list_active_scheduled_workflows()
        .await
        .expect("list active scheduled");
    assert!(active_sched.iter().any(|w| w.workflow_id == wf_id));

    let stale = wf_repo
        .update_workflow(UpdateWorkflowRow {
            workflow_id: wf_id,
            expected_version: 9,
            name: "stale".into(),
            description: "".into(),
            is_active: true,
            trigger_kind: WorkflowNodeKind::ScheduleTrigger,
            schedule_interval_secs: Some(3600),
            graph: graph.clone(),
            updated_by: actor_id,
            now,
        })
        .await
        .expect_err("stale version must conflict");
    assert_eq!(stale.code, TriageErrorCode::ReviewConflict);

    // 3. Workflow run + node_run upsert + atomic SELECT FOR UPDATE claim-resume
    let run_id = Uuid::new_v4();
    let _run = wf_repo
        .create_run(WorkflowRunRecord {
            run_id,
            workflow_id: wf_id,
            workflow_version: 1,
            graph_snapshot: graph,
            trigger_source: WorkflowTriggerSource::ManualAdmin,
            status: WorkflowRunStatus::WaitingApproval,
            triggered_by: None,
            durable_job_id: Some(enq.job.job_id),
            paused_node_id: Some("g1".into()),
            summary: "waiting".into(),
            error_code: None,
            started_at: Some(now),
            finished_at: None,
            created_at: now,
            updated_at: now,
        })
        .await
        .expect("create run");
    let _nr = wf_repo
        .upsert_node_run(
            WorkflowNodeRunRecord {
                node_run_id: Uuid::new_v4(),
                run_id,
                node_id: "g1".into(),
                node_kind: WorkflowNodeKind::HumanApprovalGate,
                status: WorkflowNodeStatus::WaitingApproval,
                output_json: serde_json::json!({ "waiting": true }),
                error_code: None,
                started_at: Some(now),
                finished_at: None,
            },
            None,
        )
        .await
        .expect("upsert node run");

    // Mismatched expected_node_id must conflict without mutating status (R3)
    let wrong_node = wf_repo
        .claim_waiting_run_for_resume(
            run_id,
            Some("wrong_gate"),
            WorkflowResumeDecision::Approve,
            Utc::now(),
        )
        .await
        .expect_err("wrong node must conflict");
    assert_eq!(wrong_node.code, TriageErrorCode::ReviewConflict);

    let (claimed, paused_node) = wf_repo
        .claim_waiting_run_for_resume(
            run_id,
            Some("g1"),
            WorkflowResumeDecision::Approve,
            Utc::now(),
        )
        .await
        .expect("claim waiting run");
    assert_eq!(claimed.status, WorkflowRunStatus::Running);
    assert_eq!(paused_node, "g1");
    let second_claim = wf_repo
        .claim_waiting_run_for_resume(
            run_id,
            Some("g1"),
            WorkflowResumeDecision::Approve,
            Utc::now(),
        )
        .await
        .expect_err("second claim must conflict");
    assert_eq!(second_claim.code, TriageErrorCode::ReviewConflict);

    // Update run state & list_node_runs + list_runs with status filter & cursor
    let updated_run = wf_repo
        .update_run(
            triage_engine::workflows::UpdateRunState {
                run_id,
                status: WorkflowRunStatus::Completed,
                paused_node_id: None,
                summary: "selesai pg".into(),
                error_code: None,
                finished_at: Some(Utc::now()),
                now: Utc::now(),
            },
            None,
        )
        .await
        .expect("update run");
    assert_eq!(updated_run.status, WorkflowRunStatus::Completed);
    let node_runs = wf_repo
        .list_node_runs(run_id)
        .await
        .expect("list node runs");
    assert_eq!(node_runs.len(), 1);
    let found_run = wf_repo
        .find_run(run_id)
        .await
        .expect("find run")
        .expect("some");
    assert_eq!(found_run.run_id, run_id);

    // Create a second run and exercise Reject path + cursor pagination on list_runs
    let run2_id = Uuid::new_v4();
    let _run2 = wf_repo
        .create_run(WorkflowRunRecord {
            run_id: run2_id,
            workflow_id: wf_id,
            workflow_version: 1,
            graph_snapshot: created_wf.graph.clone(),
            trigger_source: WorkflowTriggerSource::ScheduledDaemon,
            status: WorkflowRunStatus::WaitingApproval,
            triggered_by: None,
            durable_job_id: None,
            paused_node_id: Some("g1".into()),
            summary: "waiting 2".into(),
            error_code: None,
            started_at: Some(now),
            finished_at: None,
            created_at: now + chrono::Duration::seconds(1),
            updated_at: now + chrono::Duration::seconds(1),
        })
        .await
        .expect("create run 2");
    let (rejected_run, _) = wf_repo
        .claim_waiting_run_for_resume(run2_id, None, WorkflowResumeDecision::Reject, Utc::now())
        .await
        .expect("reject claim");
    assert_eq!(rejected_run.status, WorkflowRunStatus::Rejected);

    let runs_page1 = wf_repo
        .list_runs(triage_engine::WorkflowRunFilter {
            workflow_id: Some(wf_id),
            status: None,
            limit: 1,
            cursor: None,
        })
        .await
        .expect("runs page 1");
    assert_eq!(runs_page1.items.len(), 1);
    let cur = triage_engine::db::PageCursor::decode(
        runs_page1.next_cursor.as_deref().expect("next cursor"),
    )
    .expect("decode cursor");
    let runs_page2 = wf_repo
        .list_runs(triage_engine::WorkflowRunFilter {
            workflow_id: Some(wf_id),
            status: Some(WorkflowRunStatus::Completed),
            limit: 5,
            cursor: Some(cur),
        })
        .await
        .expect("runs page 2");
    assert!(runs_page2.items.iter().any(|r| r.run_id == run_id));

    // Update workflow (version 1 -> 2), archive it, and verify cursor listing
    let updated_wf = wf_repo
        .update_workflow(UpdateWorkflowRow {
            workflow_id: wf_id,
            expected_version: 1,
            name: "PG WF Updated".into(),
            description: "updated desc".into(),
            is_active: false,
            trigger_kind: WorkflowNodeKind::ScheduleTrigger,
            schedule_interval_secs: Some(3600),
            graph: created_wf.graph.clone(),
            updated_by: actor_id,
            now: Utc::now(),
        })
        .await
        .expect("update workflow");
    assert_eq!(updated_wf.version, 2);
    let found_wf = wf_repo
        .find_workflow(wf_id)
        .await
        .expect("find wf")
        .expect("some");
    assert_eq!(found_wf.name, "PG WF Updated");

    // 4. Kanban idempotent partial unique index on (workflow_run_id, workflow_node_id)
    let (card1, inserted1) = kb_repo
        .create_or_get_idempotent(NewKanbanCard {
            card_id: Uuid::new_v4(),
            title: "Approval Card".into(),
            description: "desc".into(),
            column_status: KanbanColumn::AwaitingApproval,
            position: 0,
            priority: KanbanPriority::High,
            card_kind: KanbanCardKind::Approval,
            workflow_id: Some(wf_id),
            workflow_run_id: Some(run_id),
            workflow_node_id: Some("g1".into()),
            linked_gap_id: None,
            linked_job_id: Some(enq.job.job_id),
            assignee_user_id: None,
            created_by: None,
            now,
        })
        .await
        .expect("create card 1");
    assert!(inserted1);
    let (card2, inserted2) = kb_repo
        .create_or_get_idempotent(NewKanbanCard {
            card_id: Uuid::new_v4(),
            title: "Duplicate Approval Card".into(),
            description: "desc".into(),
            column_status: KanbanColumn::AwaitingApproval,
            position: 0,
            priority: KanbanPriority::High,
            card_kind: KanbanCardKind::Approval,
            workflow_id: Some(wf_id),
            workflow_run_id: Some(run_id),
            workflow_node_id: Some("g1".into()),
            linked_gap_id: None,
            linked_job_id: Some(enq.job.job_id),
            assignee_user_id: None,
            created_by: None,
            now,
        })
        .await
        .expect("idempotent dup");
    assert!(!inserted2);
    assert_eq!(card1.card_id, card2.card_id);

    // Dead-letter idempotency index on linked_job_id
    let (dl1, dl_ins1) = kb_repo
        .create_or_get_idempotent(NewKanbanCard {
            card_id: Uuid::new_v4(),
            title: "Dead Letter 1".into(),
            description: "err".into(),
            column_status: KanbanColumn::BlockedFailed,
            position: 0,
            priority: KanbanPriority::Urgent,
            card_kind: KanbanCardKind::DeadLetter,
            workflow_id: None,
            workflow_run_id: None,
            workflow_node_id: None,
            linked_gap_id: None,
            linked_job_id: Some(enq.job.job_id),
            assignee_user_id: None,
            created_by: None,
            now: now + chrono::Duration::seconds(2),
        })
        .await
        .expect("dl1");
    assert!(dl_ins1);
    let (dl2, dl_ins2) = kb_repo
        .create_or_get_idempotent(NewKanbanCard {
            card_id: Uuid::new_v4(),
            title: "Dead Letter Dup".into(),
            description: "err".into(),
            column_status: KanbanColumn::BlockedFailed,
            position: 0,
            priority: KanbanPriority::Urgent,
            card_kind: KanbanCardKind::DeadLetter,
            workflow_id: None,
            workflow_run_id: None,
            workflow_node_id: None,
            linked_gap_id: None,
            linked_job_id: Some(enq.job.job_id),
            assignee_user_id: None,
            created_by: None,
            now: now + chrono::Duration::seconds(3),
        })
        .await
        .expect("dl2");
    assert!(!dl_ins2);
    assert_eq!(dl1.card_id, dl2.card_id);

    // find_by_workflow_node + update_fields + move_column + archive
    let found_card = kb_repo
        .find_by_workflow_node(run_id, "g1")
        .await
        .expect("find by wf node")
        .expect("card");
    assert_eq!(found_card.card_id, card1.card_id);
    let patched = kb_repo
        .update_fields(
            card1.card_id,
            triage_engine::kanban::KanbanCardPatch {
                title: Some("Approval Card Edited".into()),
                description: Some("new desc".into()),
                priority: Some(KanbanPriority::Urgent),
                assignee_user_id: Some(None),
                now: Utc::now(),
            },
        )
        .await
        .expect("patch card")
        .expect("some");
    assert_eq!(patched.title, "Approval Card Edited");
    assert_eq!(patched.priority, KanbanPriority::Urgent);

    let moved = kb_repo
        .move_column(
            card1.card_id,
            KanbanColumn::Done,
            Some(2),
            Some("ok".into()),
            Utc::now(),
        )
        .await
        .expect("move")
        .expect("card");
    assert_eq!(moved.column_status, KanbanColumn::Done);
    assert_eq!(moved.position, 2);

    let list_p1 = kb_repo
        .list(KanbanCardFilter {
            column_status: None,
            card_kind: None,
            priority: Some(KanbanPriority::Urgent),
            include_archived: false,
            limit: 1,
            cursor: None,
        })
        .await
        .expect("list page 1");
    assert_eq!(list_p1.items.len(), 1);
    if let Some(kb_cur_raw) = list_p1.next_cursor.as_deref() {
        let kb_cur = triage_engine::db::PageCursor::decode(kb_cur_raw).expect("decode kb cursor");
        let list_p2 = kb_repo
            .list(KanbanCardFilter {
                column_status: None,
                card_kind: None,
                priority: Some(KanbanPriority::Urgent),
                include_archived: false,
                limit: 10,
                cursor: Some(kb_cur),
            })
            .await
            .expect("list page 2");
        assert!(!list_p2.items.is_empty());
    }

    let archived_card = kb_repo
        .archive(card1.card_id, Utc::now())
        .await
        .expect("archive card")
        .expect("some");
    assert!(archived_card.archived_at.is_some());

    let archived_wf = wf_repo
        .archive_workflow(wf_id, actor_id, Utc::now())
        .await
        .expect("archive wf")
        .expect("some");
    assert!(archived_wf.archived_at.is_some());

    let wfs = wf_repo
        .list_workflows(WorkflowFilter {
            include_archived: true,
            limit: 20,
            cursor: None,
        })
        .await
        .expect("list workflows");
    assert!(wfs.items.iter().any(|w| w.workflow_id == wf_id));
}

#[path = "support/asset_review.rs"]
mod asset_review;

mod asset_queue {
    use super::*;
    use asset_review::Captions;
    use axum::{
        extract::{Path, State},
        Json,
    };
    use sqlx::{postgres::PgPoolOptions, PgPool};
    use tokio::{
        sync::Barrier,
        time::{timeout, Duration as Wait},
    };
    use triage_engine::{
        api::{
            handlers::admin::{bulk_review_assets, review_asset, BulkReviewAssetsResponse},
            models::ReviewAssetRequest,
            ApiState,
        },
        db::{repositories::assets::AssetScope, InMemoryUserRepository},
        AppState, AssetFilter, AssetGate, InMemoryAuditSink, JwtConfig, JwtSigner, LocalAssetGate,
        PageCursor, Principal, RateLimitConfig, RateLimiter, RequireAdmin, Role, StaticRetriever,
    };

    struct Queue {
        pool: PgPool,
        state: ApiState,
        actor: Principal,
        row: AssetUpsert,
        audit: Arc<InMemoryAuditSink>,
        captions: Arc<Captions>,
        root: tempfile::TempDir,
    }
    fn promotion(id: &str, version: i32) -> DocumentPromotion {
        DocumentPromotion {
            doc_id: id.into(),
            source_filename: "fixture.docx".into(),
            segment: SopSegment::Ebis,
            source_type: SourceType::Sop,
            role_acl: vec!["user_kantor".into()],
            new_version: version,
            allow_rollback: false,
            valid_from: Utc::now(),
            chunk_count: 1,
            updated_at: Utc::now(),
        }
    }
    impl Queue {
        async fn new() -> Option<Self> {
            let db = database().await?;
            let pool = PgPoolOptions::new()
                .max_connections(6)
                .connect_with((*db.pool().connect_options()).clone())
                .await
                .unwrap();
            let actor = Principal::new(
                seeded_user(&db).await,
                "fixture",
                Role::AdminSop,
                Uuid::new_v4(),
            );
            let audit = Arc::new(InMemoryAuditSink::new());
            let auth = AppState::new(
                Arc::new(
                    JwtSigner::new(JwtConfig {
                        secret: Uuid::new_v4().to_string().repeat(2),
                        issuer: "fixture".into(),
                        audience: "fixture".into(),
                        access_token_ttl_secs: 900,
                    })
                    .unwrap(),
                ),
                Arc::new(InMemoryUserRepository::new(vec![])),
                Arc::new(RateLimiter::new()),
                RateLimitConfig::default(),
                audit.clone(),
            );
            let root = tempfile::tempdir().unwrap();
            let captions = Arc::new(Captions::default());
            let state = ApiState::new(auth, root.path().into())
                .with_dependencies(
                    Arc::new(SqlxDocumentRepository::new(pool.clone())),
                    Arc::new(SqlxAssetRepository::new(pool.clone())),
                    Arc::new(SqlxGapRepository::new(pool.clone())),
                )
                .with_retrieval(Arc::new(StaticRetriever::default()), captions.clone());
            let id = format!("queue-{}", Uuid::new_v4().simple());
            state
                .documents
                .promote_version(&promotion(&id, 1))
                .await
                .unwrap();
            let row = AssetUpsert {
                asset_id: format!("{id}:v1:img0"),
                doc_id: id.clone(),
                doc_version: 1,
                storage_uri: format!("local://{id}/v1/step.png"),
                mime_type: "image/png".into(),
                content_sha256: sop_core::sha256_bytes(id.as_bytes()),
                caption: "caption A".into(),
                section_heading: "Diagram".into(),
                section_path: vec!["Diagram".into()],
            };
            state
                .assets
                .upsert_many(std::slice::from_ref(&row))
                .await
                .unwrap();
            Some(Self {
                pool,
                state,
                actor,
                row,
                audit,
                captions,
                root,
            })
        }
        fn replacement(&self) -> AssetUpsert {
            AssetUpsert {
                content_sha256: sha(0xbb),
                caption: "caption B".into(),
                ..self.row.clone()
            }
        }
        async fn bulk(&self, archived: bool) -> BulkReviewAssetsResponse {
            let body = json!({"decision":"approved","content_sha256":self.row.content_sha256,"include_archived":archived});
            bulk_review_assets(
                State(self.state.clone()),
                RequireAdmin(self.actor.clone()),
                Default::default(),
                Json(serde_json::from_value(body).unwrap()),
            )
            .await
            .unwrap()
            .0
        }
        async fn approve(&self, bulk: bool) {
            if bulk {
                assert_eq!(self.bulk(false).await.applied, 1);
            } else {
                let _ = review_asset(
                    State(self.state.clone()),
                    RequireAdmin(self.actor.clone()),
                    Default::default(),
                    Path(self.row.asset_id.clone()),
                    Json(ReviewAssetRequest {
                        decision: "approved".into(),
                        note: None,
                    }),
                )
                .await
                .unwrap();
            }
        }
        async fn pending(&self) {
            let row = self
                .state
                .assets
                .get(&self.row.asset_id)
                .await
                .unwrap()
                .unwrap();
            assert_eq!(row.review_status, AssetReviewStatus::PendingReview);
            assert!(row.reviewed_at.is_none() && row.reviewed_by.is_none());
        }
        async fn skipped(&self, r: BulkReviewAssetsResponse) {
            assert_eq!((r.total, r.applied, r.skipped_out_of_scope), (1, 0, 1));
            self.pending().await;
            assert!(self.captions.writes.lock().await.is_empty());
            assert_eq!(self.audit.count().await, 0);
        }
    }

    // Observe an actual wait edge instead of assuming a task is blocked after a sleep.
    async fn blocked_by(pool: &PgPool, pid: i32) -> i32 {
        timeout(Wait::from_secs(10), async {
            loop {
                if let Some(waiter) = sqlx::query_scalar(
                    "SELECT pid FROM pg_stat_activity WHERE $1 = ANY(pg_blocking_pids(pid))",
                )
                .bind(pid)
                .fetch_optional(pool)
                .await
                .unwrap()
                {
                    return waiter;
                }
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("no conflicting lock observed")
    }

    #[tokio::test]
    async fn pg_asset_list_with_count_uses_single_repeatable_read_snapshot_including_empty_page() {
        let Some(q) = Queue::new().await else {
            eprintln!("{SKIP}");
            return;
        };
        let reader = PgPoolOptions::new()
            .max_connections(1)
            .connect_with((*q.pool.connect_options()).clone())
            .await
            .unwrap();
        let mut writer = q.pool.begin().await.unwrap();
        let pid: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
            .fetch_one(&mut *writer)
            .await
            .unwrap();
        sqlx::query("SELECT pg_advisory_xact_lock($1)")
            .bind(i64::from(pid))
            .execute(&mut *writer)
            .await
            .unwrap();
        // Only this reader sees the temporary view. Freeze its first statement after snapshot acquisition.
        sqlx::query(sqlx::AssertSqlSafe(format!("CREATE TEMP VIEW sop_assets AS SELECT a.* FROM public.sop_assets a
        CROSS JOIN (SELECT pg_advisory_xact_lock({pid}::bigint)) barrier
        WHERE current_setting('transaction_isolation')='repeatable read' AND current_setting('transaction_read_only')='on'")))
        .execute(&reader).await.unwrap();
        let repo = SqlxAssetRepository::new(reader);
        let filter = AssetFilter {
            doc_id: Some(q.row.doc_id.clone()),
            ..Default::default()
        };
        let (page, ()) = tokio::join!(repo.list_with_count(&filter, 1, None), async {
            blocked_by(&q.pool, pid).await;
            sqlx::query("UPDATE sop_documents SET is_archived=true WHERE doc_id=$1")
                .bind(&q.row.doc_id)
                .execute(&mut *writer)
                .await
                .unwrap();
            writer.commit().await.unwrap();
        });
        let page = page.unwrap();
        assert_eq!((page.items.len(), page.total_matching), (1, 1));
        assert!(page.next_cursor.is_none());
        assert_eq!(q.state.assets.count(&filter).await.unwrap(), 0);
        let filter = AssetFilter {
            exclude_archived: false,
            ..filter
        };
        let end = q
            .state
            .assets
            .list_with_count(
                &filter,
                1,
                Some(PageCursor::new(Utc::now(), &q.row.asset_id)),
            )
            .await
            .unwrap();
        assert!(end.items.is_empty() && end.next_cursor.is_none());
        assert_eq!(end.total_matching, 1);
    }

    #[tokio::test]
    async fn pg_bulk_review_list_ids_by_sha256_excludes_archived_and_inactive() {
        let Some(q) = Queue::new().await else {
            eprintln!("{SKIP}");
            return;
        };
        let ids = |scope| {
            q.state.assets.list_ids_by_sha256(
                &q.row.content_sha256,
                Some(&q.row.doc_id),
                500,
                scope,
            )
        };
        assert_eq!(
            ids(AssetScope::default()).await.unwrap(),
            std::slice::from_ref(&q.row.asset_id)
        );
        q.state
            .documents
            .promote_version(&promotion(&q.row.doc_id, 2))
            .await
            .unwrap();
        assert!(ids(AssetScope::default()).await.unwrap().is_empty());
        let inactive = AssetScope {
            active_version_only: false,
            ..Default::default()
        };
        assert_eq!(ids(inactive).await.unwrap().len(), 1);
        q.state
            .documents
            .archive(&q.row.doc_id, Utc::now())
            .await
            .unwrap();
        assert!(ids(inactive).await.unwrap().is_empty());
        assert_eq!(
            ids(AssetScope {
                exclude_archived: false,
                ..inactive
            })
            .await
            .unwrap()
            .len(),
            1
        );
        let decide = |digest: &'static str| {
            q.state.assets.decide_review_scoped(
                &q.row.asset_id,
                digest,
                None,
                AssetScope {
                    exclude_archived: false,
                    ..inactive
                },
                ReviewDecision::Approve,
                q.actor.user_id,
                Utc::now(),
            )
        };
        assert_eq!(decide("wrong").await.unwrap(), ReviewOutcome::OutOfScope);
        q.pending().await;
    }

    async fn writer_first(archive: bool, opt_in: bool) {
        let Some(q) = Queue::new().await else {
            eprintln!("{SKIP}");
            return;
        };
        let mut writer = q.pool.begin().await.unwrap();
        let pid:i32=sqlx::query_scalar("UPDATE sop_documents SET is_archived=$2, active_version=CASE WHEN $2 THEN 1 ELSE 2 END,
        latest_ingested_version=CASE WHEN $2 THEN 1 ELSE 2 END,revision_seq=revision_seq+1,updated_at=now()
        WHERE doc_id=$1 RETURNING pg_backend_pid()").bind(&q.row.doc_id).bind(archive).fetch_one(&mut *writer).await.unwrap();
        let (r, ()) = tokio::join!(q.bulk(opt_in), async {
            blocked_by(&q.pool, pid).await;
            writer.commit().await.unwrap();
        });
        if opt_in {
            assert_eq!((r.applied, r.skipped_out_of_scope), (1, 0));
            assert_eq!((r.caption_indexed, r.caption_suppressed), (0, 1));
            assert_eq!(
                q.state
                    .assets
                    .get(&q.row.asset_id)
                    .await
                    .unwrap()
                    .unwrap()
                    .review_status,
                AssetReviewStatus::Approved
            );
            assert_eq!(q.audit.count().await, 1);
            assert!(q.captions.writes.lock().await.is_empty());
        } else {
            q.skipped(r).await;
        }
    }

    #[tokio::test]
    async fn pg_bulk_review_sha256_race_concurrent_archive_skips_mutation_and_reindex() {
        writer_first(true, false).await;
    }
    #[tokio::test]
    async fn pg_bulk_review_sha256_race_concurrent_v2_promotion_skips_v1_mutation_and_reindex() {
        writer_first(false, false).await;
    }
    #[tokio::test]
    async fn pg_bulk_review_archive_only_change_remains_eligible_with_opt_in() {
        writer_first(true, true).await;
    }

    #[tokio::test]
    async fn pg_rejection_returns_persisted_review_timestamp() {
        let Some(q) = Queue::new().await else {
            return;
        };
        let requested = chrono::DateTime::from_timestamp(1_800_000_000, 123_456_789).unwrap();
        let id = &q.row.asset_id;
        let outcome = q
            .state
            .assets
            .decide_review(id, ReviewDecision::Reject, q.actor.user_id, requested)
            .await
            .unwrap();
        let stored = q.state.assets.get(id).await.unwrap().unwrap();
        let reviewed_at = stored.reviewed_at.unwrap();
        assert_ne!(requested, reviewed_at);
        assert_eq!(outcome, ReviewOutcome::AppliedRejected { reviewed_at });
    }

    #[tokio::test]
    async fn pg_bulk_review_sha256_race_reviewer_lock_blocks_writer_until_commit_and_join_recheck()
    {
        let Some(q) = Queue::new().await else {
            eprintln!("{SKIP}");
            return;
        };
        let mut gate = q.pool.begin().await.unwrap();
        let pid: i32 = sqlx::query_scalar(
            "SELECT pg_backend_pid() FROM sop_assets WHERE asset_id=$1 FOR UPDATE",
        )
        .bind(&q.row.asset_id)
        .fetch_one(&mut *gate)
        .await
        .unwrap();
        let (r, ()) = tokio::join!(q.bulk(false), async {
            let reviewer = blocked_by(&q.pool, pid).await;
            let (archived, ()) = tokio::join!(
                q.state.documents.archive(&q.row.doc_id, Utc::now()),
                async {
                    blocked_by(&q.pool, reviewer).await;
                    gate.commit().await.unwrap();
                }
            );
            assert!(archived.unwrap());
        });
        assert_eq!((r.applied, r.skipped_out_of_scope), (1, 0));
        assert_eq!(
            q.state
                .assets
                .get(&q.row.asset_id)
                .await
                .unwrap()
                .unwrap()
                .review_status,
            AssetReviewStatus::Approved
        );

        // Move a second asset between discovery and locking without a request doc filter.
        let other = Queue::new().await.unwrap();
        let mut mover = other.pool.begin().await.unwrap();
        let pid: i32 = sqlx::query_scalar(
            "SELECT pg_backend_pid() FROM sop_documents WHERE doc_id=$1 FOR UPDATE",
        )
        .bind(&other.row.doc_id)
        .fetch_one(&mut *mover)
        .await
        .unwrap();
        let destination = format!("other-{}", Uuid::new_v4().simple());
        other
            .state
            .documents
            .promote_version(&promotion(&destination, 1))
            .await
            .unwrap();
        let (r, ()) = tokio::join!(other.bulk(false), async {
            blocked_by(&other.pool, pid).await;
            sqlx::query("UPDATE sop_assets SET doc_id=$2 WHERE asset_id=$1")
                .bind(&other.row.asset_id)
                .bind(&destination)
                .execute(&mut *mover)
                .await
                .unwrap();
            mover.commit().await.unwrap();
        });
        other.skipped(r).await;
    }

    #[tokio::test]
    async fn pg_approval_post_commit_upsert_barrier_suppresses_stale_reindex_and_never_indexes_new_caption(
    ) {
        for bulk in [false, true] {
            let Some(mut q) = Queue::new().await else {
                eprintln!("{SKIP}");
                return;
            };
            let barrier = Arc::new(Barrier::new(2));
            let hook = barrier.clone();
            let id = q.row.asset_id.clone();
            // Pause the very first checkout after the approval commits, before receipt validation.
            let reader = PgPoolOptions::new()
                .max_connections(1)
                .before_acquire(move |conn, _| {
                    let hook = hook.clone();
                    let id = id.clone();
                    Box::pin(async move {
                        if sqlx::query_scalar::<_, bool>(
                            "SELECT review_status='approved' FROM sop_assets WHERE asset_id=$1",
                        )
                        .bind(id)
                        .fetch_one(conn)
                        .await?
                        {
                            hook.wait().await;
                            hook.wait().await;
                        }
                        Ok(true)
                    })
                })
                .connect_with((*q.pool.connect_options()).clone())
                .await
                .unwrap();
            q.state.assets = Arc::new(SqlxAssetRepository::new(reader));
            timeout(Wait::from_secs(10), async {
                tokio::join!(q.approve(bulk), async {
                    barrier.wait().await;
                    SqlxAssetRepository::new(q.pool.clone())
                        .upsert_many(&[q.replacement()])
                        .await
                        .unwrap();
                    barrier.wait().await;
                });
            })
            .await
            .expect("approval/check barrier");
            q.pending().await;
            assert!(q.captions.writes.lock().await.is_empty());
        }
    }

    #[tokio::test]
    async fn pg_verified_approval_blocks_replacement_until_caption_publication_single_and_bulk() {
        for bulk in [false, true] {
            let Some(mut q) = Queue::new().await else {
                eprintln!("{SKIP}");
                return;
            };
            let barrier = Arc::new(Barrier::new(2));
            q.captions = Arc::new(Captions {
                before_write: Some(barrier.clone()),
                ..Default::default()
            });
            q.state.vector_store = q.captions.clone();
            let reader = PgPoolOptions::new()
                .max_connections(1)
                .connect_with((*q.pool.connect_options()).clone())
                .await
                .unwrap();
            let reviewer: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
                .fetch_one(&reader)
                .await
                .unwrap();
            q.state.assets = Arc::new(SqlxAssetRepository::new(reader));
            timeout(Wait::from_secs(15), async {
                tokio::join!(q.approve(bulk), async {
                    barrier.wait().await;
                    let writer = SqlxAssetRepository::new(q.pool.clone());
                    let replacement = [q.replacement()];
                    let (written, ()) = tokio::join!(writer.upsert_many(&replacement), async {
                        blocked_by(&q.pool, reviewer).await;
                        assert!(q.captions.writes.lock().await.is_empty());
                        barrier.wait().await;
                    });
                    assert_eq!(written.unwrap(), 1);
                });
            })
            .await
            .expect("verification/publication barrier");
            q.pending().await;
            assert_eq!(*q.captions.writes.lock().await, ["caption A"]);
        }
    }

    #[tokio::test]
    async fn pg_user_asset_serving_gate_unchanged_across_archive_and_version_promotion() {
        let Some(q) = Queue::new().await else {
            eprintln!("{SKIP}");
            return;
        };
        let root = q.root.path().join(&q.row.doc_id).join("v1");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("step.png"), q.row.doc_id.as_bytes()).unwrap();
        let gate = LocalAssetGate::new(
            q.state.assets.clone(),
            q.state.documents.clone(),
            q.root.path().into(),
        );
        let user = Principal::new(Uuid::new_v4(), "fixture", Role::UserKantor, Uuid::new_v4());
        let check = async |visible: bool| {
            let response = gate.authorize_user(&user, &q.row.asset_id).await;
            if visible {
                assert_eq!(response.unwrap().bytes, q.row.doc_id.as_bytes());
            } else {
                assert_eq!(response.err().unwrap().code, TriageErrorCode::AssetNotFound);
            }
            let ids = q
                .state
                .assets
                .approved_ids(&q.row.doc_id, 1, &["user_kantor".into()])
                .await
                .unwrap();
            assert_eq!(ids.len(), usize::from(visible));
        };
        check(false).await;
        q.approve(false).await;
        check(true).await;
        q.state
            .documents
            .archive(&q.row.doc_id, Utc::now())
            .await
            .unwrap();
        check(false).await;
        q.state
            .documents
            .promote_version(&promotion(&q.row.doc_id, 1))
            .await
            .unwrap();
        check(true).await;
        q.state
            .documents
            .promote_version(&promotion(&q.row.doc_id, 2))
            .await
            .unwrap();
        check(false).await;
    }

    // The queue's unique img0 sorts after all 500 boundary rows for this document.
    async fn seed_boundary_page(q: &Queue, published: bool) {
        let rows: Vec<_> = (0..500)
            .map(|idx| AssetUpsert {
                asset_id: format!("{}:v1:boundary-{idx:04}", q.row.doc_id),
                storage_uri: format!("local://{}/v1/{idx:04}.png", q.row.doc_id),
                caption: if published {
                    q.row.caption.clone()
                } else {
                    String::new()
                },
                ..q.row.clone()
            })
            .collect();
        q.state.assets.upsert_many(&rows).await.unwrap();
        let updated = sqlx::query(
            "UPDATE sop_assets SET review_status='approved', reviewed_by=$1, reviewed_at=now()
             WHERE doc_id=$2 AND (asset_id <> $3 OR $4)",
        )
        .bind(q.actor.user_id)
        .bind(&q.row.doc_id)
        .bind(&q.row.asset_id)
        .bind(published)
        .execute(&q.pool)
        .await
        .unwrap();
        assert_eq!(updated.rows_affected(), if published { 501 } else { 500 });
        if published {
            q.captions.published.lock().await.extend(
                rows.into_iter()
                    .map(|row| (row.doc_id, 1, row.asset_id, row.caption)),
            );
        }
    }

    #[tokio::test]
    async fn f6_pg_bulk_sha_skips_500_empty_approvals_for_pending_501() {
        let Some(q) = Queue::new().await else {
            eprintln!("{SKIP}");
            return;
        };
        seed_boundary_page(&q, false).await;
        let result = q.bulk(false).await;
        asset_review::assert_boundary_counts(&serde_json::to_value(result).unwrap(), 1, 499);
        assert_eq!(
            q.state
                .assets
                .get(&q.row.asset_id)
                .await
                .unwrap()
                .unwrap()
                .review_status,
            AssetReviewStatus::Approved
        );
        assert_eq!(
            q.captions.inspections.lock().await.as_slice(),
            [q.row.asset_id.as_str()]
        );
        assert_eq!(q.captions.published.lock().await[0].2, q.row.asset_id);
        let events = q.audit.events().await;
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].kind, triage_engine::AuditEventKind::AssetApproved);
        assert_eq!(
            events[0].detail["sample_asset_ids"],
            json!([q.row.asset_id])
        );
        assert_eq!(events[0].detail["applied_count"], 1);
        assert_eq!(events[0].detail["unchanged_count"], 499);
        assert_eq!(events[0].detail["caption_indexed_count"], 1);
        assert_eq!(events[0].detail["caption_suppressed_count"], 499);
    }

    #[tokio::test]
    async fn f6_pg_bulk_sha_repairs_approved_501_after_500_published() {
        let Some(q) = Queue::new().await else {
            eprintln!("{SKIP}");
            return;
        };
        seed_boundary_page(&q, true).await;
        let result = q.bulk(false).await;
        asset_review::assert_boundary_counts(&serde_json::to_value(result).unwrap(), 0, 0);
        assert_eq!(q.captions.writes.lock().await.len(), 1);
        assert_eq!(q.captions.published.lock().await[500].2, q.row.asset_id);
        assert_eq!(q.audit.count().await, 0);
    }

    #[tokio::test]
    async fn f6_r6_pg_bulk_sha_recovery_prioritizes_incomplete_publication_at_501_boundary() {
        let Some(q) = Queue::new().await else {
            eprintln!("{SKIP}");
            return;
        };
        let sha = "c".repeat(64);
        let assets: Vec<AssetUpsert> = (0..501usize)
            .map(|idx| AssetUpsert {
                asset_id: format!("pg501-{idx:04}"),
                doc_id: q.row.doc_id.clone(),
                doc_version: 1,
                storage_uri: format!("local://{}/v1/pg-{idx:04}.png", q.row.doc_id),
                mime_type: "image/png".into(),
                content_sha256: sha.clone(),
                caption: "caption bulk".into(),
                section_heading: "Diagram".into(),
                section_path: vec!["Diagram".into()],
            })
            .collect();
        q.state.assets.upsert_many(&assets).await.unwrap();
        *q.captions.fail_next_writes.lock().await = 1;
        let body = json!({"decision":"approved","content_sha256":sha});

        let first = bulk_review_assets(
            State(q.state.clone()),
            RequireAdmin(q.actor.clone()),
            Default::default(),
            Json(serde_json::from_value(body.clone()).unwrap()),
        )
        .await;
        assert!(
            first.is_err(),
            "first request must surface the transient publication failure"
        );
        assert_eq!(
            q.state
                .assets
                .get("pg501-0000")
                .await
                .unwrap()
                .unwrap()
                .review_status,
            AssetReviewStatus::Approved
        );
        assert_eq!(
            q.state
                .assets
                .get("pg501-0500")
                .await
                .unwrap()
                .unwrap()
                .review_status,
            AssetReviewStatus::PendingReview
        );
        assert!(q.captions.writes.lock().await.is_empty());

        let r = bulk_review_assets(
            State(q.state.clone()),
            RequireAdmin(q.actor.clone()),
            Default::default(),
            Json(serde_json::from_value(body).unwrap()),
        )
        .await
        .expect("retry response")
        .0;
        assert_eq!(
            (
                r.total,
                r.applied,
                r.unchanged,
                r.caption_indexed,
                r.caption_suppressed,
                r.caption_already_complete,
                r.caption_receipt_mismatch
            ),
            (500, 499, 1, 500, 0, 0, 0)
        );
        assert_eq!(
            q.state
                .assets
                .get("pg501-0000")
                .await
                .unwrap()
                .unwrap()
                .review_status,
            AssetReviewStatus::Approved
        );
        assert_eq!(
            q.state
                .assets
                .get("pg501-0500")
                .await
                .unwrap()
                .unwrap()
                .review_status,
            AssetReviewStatus::PendingReview
        );
        assert_eq!(q.captions.writes.lock().await.len(), 500);
        let events = q.audit.events().await;
        assert_eq!(events.len(), 2);
        let retry_audit = events.last().unwrap();
        assert_eq!(
            retry_audit.kind,
            triage_engine::AuditEventKind::AssetApproved
        );
        assert_eq!(retry_audit.detail["applied_count"], 499);
        assert_eq!(retry_audit.detail["unchanged_count"], 1);
        assert_eq!(retry_audit.detail["caption_indexed_count"], 500);
        assert_eq!(retry_audit.detail["caption_suppressed_count"], 0);
    }
}

mod t10_reconcile {
    use super::{database, Uuid, SKIP};
    use sqlx::{postgres::PgPoolOptions, AssertSqlSafe, ConnectOptions, PgPool};
    use std::{
        fs,
        path::{Path, PathBuf},
        process::{Command, Output},
    };

    const SCRIPT: &str = "reconcile-t10-assets.sh";
    const SQL: &str = "reconcile-t10-assets.sql";
    const PPTX: &str = "general-overview1-new-crm-2-pptx-e5205a";
    const IMG9: &str = "wibs-wibs-sop-suspend-aps-010818-pdf-7c80a5:v1:img9";

    fn repo_root() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
    }

    struct Fixture {
        pool: PgPool,
        schema: String,
        db: String,
    }

    impl Fixture {
        async fn new() -> Option<Self> {
            let database = database().await?;
            let schema = format!("t10_{}", Uuid::new_v4().simple());
            let options = (*database.pool().connect_options())
                .clone()
                .options([("search_path", schema.as_str())]);
            let pool = PgPoolOptions::new().connect_with(options).await.unwrap();
            sqlx::query(AssertSqlSafe(format!("CREATE SCHEMA {schema}")))
                .execute(&pool)
                .await
                .unwrap();
            let db = sqlx::query_scalar("SELECT current_database()::text")
                .fetch_one(&pool)
                .await
                .unwrap();
            Some(Self { pool, schema, db })
        }

        async fn cleanup(self) {
            sqlx::query(AssertSqlSafe(format!(
                "DROP SCHEMA {} CASCADE",
                self.schema
            )))
            .execute(&self.pool)
            .await
            .unwrap();
            self.pool.close().await;
        }

        fn wrapper(&self, dir: &Path) -> Command {
            let repo_root = repo_root();
            let options = self.pool.connect_options();
            let mut cmd = Command::new("bash");
            cmd.current_dir(&repo_root)
                .arg(dir.join(SCRIPT))
                .env_remove("TRIAGE_TEST_DATABASE_URL")
                .env_remove("DATABASE_URL")
                .env_remove("EXPECTED_SQL_SHA256")
                .env(
                    "PGHOST",
                    options
                        .get_socket()
                        .map_or_else(|| Path::new(options.get_host()), PathBuf::as_path),
                )
                .env("PGPORT", options.get_port().to_string())
                .env("PGDATABASE", &self.db)
                .env("PGUSER", options.get_username())
                .env("T10_SCHEMA", &self.schema)
                .env("EXPECTED_PGDATABASE", &self.db);
            // SQLx percent-encodes all non-alphanumerics (including literal '+').
            if let Some(encoded) = options.to_url_lossy().password() {
                cmd.env(
                    "PGPASSWORD",
                    triage_engine::auth::middleware::percent_decode_key(encoded),
                );
            }
            cmd
        }

        fn staged(&self) -> Command {
            self.wrapper(&repo_root().join("infra/scripts"))
        }

        async fn seed(&self) {
            sqlx::raw_sql(
                "CREATE TABLE sop_documents (LIKE public.sop_documents INCLUDING ALL);
                 CREATE TABLE sop_assets (LIKE public.sop_assets INCLUDING ALL);",
            )
            .execute(&self.pool)
            .await
            .unwrap();
            sqlx::query(
                "INSERT INTO sop_documents
                 (doc_id, source_filename, segment, source_type, role_acl, active_version,
                  latest_ingested_version, valid_from, is_archived)
                 VALUES ($1,'fixture','GENERAL','sop','[]',2,2,now(),false),
                        ($2,'fixture','WIBS','sop','[]',1,2,now(),true)",
            )
            .bind(PPTX)
            .bind(IMG9.split(':').next().unwrap())
            .execute(&self.pool)
            .await
            .unwrap();
            // Distinct counts expose swapped bucket labels. Only one row is in the default queue.
            sqlx::query(
                "INSERT INTO sop_assets
                 (asset_id, doc_id, doc_version, storage_uri, mime_type, content_sha256, caption,
                  review_status, reviewed_by, reviewed_at)
                 SELECT CASE WHEN n=2 THEN $1 ELSE 'asset-' || n END, d.doc_id,
                        CASE WHEN n=1 OR n>6 THEN 2 ELSE 1 END,
                        'fixture','image/png',repeat('a',64),
                        CASE WHEN n=1 THEN 'diagram' WHEN n=11 THEN '[NOOPxVISION]'
                             ELSE '[NOOP_VISION] fixture' END,
                        CASE WHEN n=11 THEN 'approved' ELSE 'pending_review' END,
                        CASE WHEN n=11 THEN $2::uuid END, CASE WHEN n=11 THEN now() END
                 FROM generate_series(1,11) n
                 JOIN sop_documents d ON d.is_archived = (n IN (2,3) OR n>6)",
            )
            .bind(IMG9)
            .bind(Uuid::new_v4())
            .execute(&self.pool)
            .await
            .unwrap();
        }
    }

    async fn fingerprint(conn: &mut sqlx::PgConnection) -> (i64, String, i64, String) {
        sqlx::query_as(
            "SELECT * FROM
             (SELECT count(*), md5(string_agg(d::text, '' ORDER BY doc_id))
              FROM sop_documents d) docs,
             (SELECT count(*), md5(string_agg(a::text, '' ORDER BY asset_id))
              FROM sop_assets a) assets",
        )
        .fetch_one(conn)
        .await
        .unwrap()
    }

    #[tokio::test]
    async fn f7_pg_t10_reconcile_reports_top20_active_pending_sops_readonly() {
        let Some(f) = Fixture::new().await else {
            eprintln!("{SKIP}");
            return;
        };
        f.seed().await;
        // Make non-SOP, archived, stale and reviewed rows outrank live rows if any filter is lost.
        sqlx::raw_sql(
            "INSERT INTO sop_documents
             (doc_id, source_filename, segment, source_type, role_acl, active_version,
              latest_ingested_version, valid_from, is_archived)
             SELECT 'rank-' || n, 'rank.md', 'EBIS',
                    CASE WHEN n=31 THEN 'domain_pack' ELSE 'sop' END,
                    '[]', 2, 2, now(), n=32 FROM generate_series(10,34) n;
             INSERT INTO sop_assets
             (asset_id, doc_id, doc_version, storage_uri, mime_type, content_sha256,
              review_status, reviewed_by, reviewed_at)
             SELECT 'rank-' || n || '-' || i, 'rank-' || n, CASE WHEN n=33 THEN 1 ELSE 2 END,
                    'fixture', 'image/png', repeat('a',64),
                    CASE WHEN n=34 THEN 'approved' ELSE 'pending_review' END,
                    CASE WHEN n=34 THEN gen_random_uuid() END, CASE WHEN n=34 THEN now() END
             FROM generate_series(10,34) n
             CROSS JOIN LATERAL generate_series(1, CASE WHEN n>30 THEN 5 WHEN n=30 THEN 3 ELSE 2 END) i;",
        ).execute(&f.pool).await.unwrap();
        let before = fingerprint(&mut f.pool.acquire().await.unwrap()).await;
        let output = f.staged().output().unwrap();
        let after = fingerprint(&mut f.pool.acquire().await.unwrap()).await;
        let assertions = std::panic::catch_unwind(|| {
            assert_eq!(before, after);
            assert!(output.status.success(), "wrapper failed: {}", output.status);
            let report = String::from_utf8(output.stdout).unwrap();
            let (_, top) = report
                .split_once(
                    "report|doc_id|segment|source_filename|active_version|active_pending_assets\n",
                )
                .unwrap();
            let expected: Vec<_> = std::iter::once("top20|rank-30|EBIS|rank.md|2|3".to_string())
                .chain((10..29).map(|n| format!("top20|rank-{n}|EBIS|rank.md|2|2")))
                .collect();
            assert_eq!(top.lines().collect::<Vec<_>>(), expected);
        });
        f.cleanup().await;
        if let Err(panic) = assertions {
            std::panic::resume_unwind(panic);
        }
        eprintln!("T10 top-20 and read-only assertions passed");
    }

    #[tokio::test]
    async fn pg_t10_reconciliation_wrapper_runs_repeatable_read_isolated_pg_with_concurrent_writer_and_zero_mutations(
    ) {
        let Some(f) = Fixture::new().await else {
            eprintln!("{SKIP}");
            return;
        };
        f.seed().await;
        let mut writer = f.pool.begin().await.unwrap();
        let pid: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
            .fetch_one(&mut *writer)
            .await
            .unwrap();
        sqlx::query("LOCK TABLE sop_assets IN ACCESS EXCLUSIVE MODE")
            .execute(&mut *writer)
            .await
            .unwrap();
        let mut cmd = f.staged();
        let reader = tokio::task::spawn_blocking(move || cmd.output().unwrap());
        // Wait for the actual reader after its target check has established the snapshot.
        let blocked = "SELECT EXISTS (SELECT FROM pg_stat_activity
                       WHERE $1 = ANY(pg_blocking_pids(pid)))";
        tokio::time::timeout(std::time::Duration::from_secs(10), async {
            while !sqlx::query_scalar::<_, bool>(blocked)
                .bind(pid)
                .fetch_one(&f.pool)
                .await
                .unwrap()
            {
                assert!(
                    !reader.is_finished(),
                    "wrapper exited before reaching the lock"
                );
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("reader never reached the fixture lock");
        let changed = sqlx::query(
            "UPDATE sop_assets SET review_status='approved', reviewed_by=$1, reviewed_at=now()
             WHERE asset_id=$2",
        )
        .bind(Uuid::new_v4())
        .bind(IMG9)
        .execute(&mut *writer)
        .await
        .unwrap();
        assert_eq!(changed.rows_affected(), 1);
        // Capture the writer's exact intended state before releasing the reader.
        let expected = fingerprint(&mut writer).await;
        writer.commit().await.unwrap();
        let output = reader.await.unwrap();
        let after = fingerprint(&mut f.pool.acquire().await.unwrap()).await;
        f.cleanup().await;
        assert_eq!(expected, after);
        assert!(output.status.success(), "wrapper failed: {}", output.status);
        let report = String::from_utf8(output.stdout).unwrap();
        let lines: Vec<_> = report.lines().collect();
        assert!(lines.contains(&"segment|source_type|active_documents|archived_documents"));
        assert!(lines.contains(&"GENERAL|sop|1|0"));
        assert!(lines.contains(&"WIBS|sop|0|1"));
        assert!(lines.contains(&"review_status|doc_is_archived|is_active_version|assets"));
        assert!(lines.contains(&"approved|t|f|1"));
        let pending: u64 = lines
            .iter()
            .filter(|l| l.starts_with("pending_review|"))
            .map(|l| l.rsplit('|').next().unwrap().parse::<u64>().unwrap())
            .sum();
        let header = concat!(
            "active_default_queue|hidden_archived_active_version|",
            "hidden_inactive_version_unarchived|hidden_archived_and_inactive_version|total_pending"
        );
        let buckets = lines.iter().position(|l| *l == header).unwrap();
        let counts: Vec<u64> = lines[buckets + 1]
            .split('|')
            .map(|s| s.parse().unwrap())
            .collect();
        assert_eq!(counts, [1, 2, 3, 4, 10]);
        assert_eq!(counts[..4].iter().sum::<u64>(), pending);
        assert!(report.contains("noop_vision|non_noop\n9|2\n"));
        assert!(lines.contains(&"doc_id|is_archived|active_version|pending|active_pending"));
        assert_eq!(
            lines.iter().filter(|l| l.starts_with("general-")).count(),
            10
        );
        assert!(lines.contains(&format!("{PPTX}|f|2|4|1").as_str()));
        assert!(report.contains(&format!("asset_id|review_status\n{IMG9}|pending_review")));
    }

    fn rejected(output: Output, reason: &str) {
        assert!(!output.status.success());
        assert!(output.stdout.is_empty());
        assert!(String::from_utf8_lossy(&output.stderr).contains(reason));
    }

    #[tokio::test]
    async fn pg_t10_reconciliation_wrapper_fails_closed_on_missing_or_wrong_target_db() {
        let Some(f) = Fixture::new().await else {
            eprintln!("{SKIP}");
            return;
        };
        f.seed().await;
        let url_only = f
            .staged()
            .env("DATABASE_URL", "postgresql://url_marker@localhost/unused")
            .env_remove("PGHOST")
            .env_remove("PGPORT")
            .env_remove("PGDATABASE")
            .env_remove("PGUSER")
            .env_remove("PGPASSWORD")
            .env_remove("PGPASSFILE")
            .output()
            .unwrap();
        let bad_schema = f
            .staged()
            .env("T10_SCHEMA", "public,other")
            .output()
            .unwrap();
        let missing = f
            .staged()
            .env_remove("EXPECTED_PGDATABASE")
            .output()
            .unwrap();
        let wrong = f
            .staged()
            .args(["--expected-db", "wrong_name"])
            .output()
            .unwrap();
        let ok = f
            .staged()
            .env_remove("EXPECTED_PGDATABASE")
            .args(["--expected-db", &f.db])
            .output()
            .unwrap();
        sqlx::query("DROP TABLE sop_assets")
            .execute(&f.pool)
            .await
            .unwrap();
        let absent = f.staged().output().unwrap();
        f.cleanup().await;
        assert!(!String::from_utf8_lossy(&url_only.stderr).contains("url_marker"));
        rejected(url_only, "explicit libpq connection required");
        rejected(bad_schema, "invalid schema");
        rejected(missing, "expected database required");
        rejected(wrong, "database check or report failed");
        assert!(ok.status.success());
        rejected(absent, "database check or report failed");
    }

    #[tokio::test]
    async fn pg_t10_reconciliation_wrapper_fails_on_absent_or_stale_staged_files() {
        let Some(f) = Fixture::new().await else {
            eprintln!("{SKIP}");
            return;
        };
        let staged = repo_root().join("infra/scripts");
        let copy = tempfile::tempdir().unwrap();
        fs::copy(staged.join(SCRIPT), copy.path().join(SCRIPT)).unwrap();
        let sql = copy.path().join(SQL);
        let original = fs::read_to_string(staged.join(SQL)).unwrap();
        let digest = sop_core::sha256_text(&original);
        let run = || f.wrapper(copy.path());
        let absent = run().output().unwrap();
        f.seed().await;
        fs::write(&sql, &original).unwrap();
        let pinned = run().output().unwrap();

        // Change the staged file at psql entry, before it reads the -f path.
        let stub = copy.path().join("psql.bash");
        fs::write(
            &stub,
            r#"psql() {
    while [[ $# -gt 1 && $1 != -f ]]; do shift; done
    [[ $1 == -f ]] || return 1
    printf 'SELECT 2;' > "$STAGED_SQL"
    cmp -s "$2" "$ORIGINAL_SQL" || return 1
    printf '%s\n' "$2"
}
"#,
        )
        .unwrap();
        let snapshot = run()
            .env("BASH_ENV", stub)
            .env("STAGED_SQL", &sql)
            .env("ORIGINAL_SQL", staged.join(SQL))
            .output()
            .unwrap();
        let replaced = fs::read_to_string(&sql).unwrap();
        let edited = format!("{original}\n-- UPDATE in comment only\n/* outer /* DELETE */ */\n");
        fs::write(&sql, &edited).unwrap();
        let default_stale = run().output().unwrap();
        let stale = run().env("EXPECTED_SQL_SHA256", digest).output().unwrap();
        let accepted = run()
            .env("EXPECTED_SQL_SHA256", sop_core::sha256_text(&edited))
            .output()
            .unwrap();
        let mut scan = run();
        scan.env("PGHOST", copy.path());
        f.cleanup().await;
        rejected(absent, "SQL file missing");
        assert!(pinned.status.success());
        assert_eq!(replaced, "SELECT 2;");
        assert!(snapshot.status.success());
        let path = String::from_utf8(snapshot.stdout).unwrap();
        assert!(!Path::new(path.trim()).try_exists().unwrap());
        rejected(default_stale, "SQL digest mismatch");
        rejected(stale, "SQL digest mismatch");
        assert!(accepted.status.success());
        assert_eq!(accepted.stdout, pinned.stdout);

        // Match each digest so the scanner must reject it. The temp directory
        // has no PostgreSQL socket even if a probe slips through.
        for probe in [
            "/* comment */ DeLeTe FROM sop_assets WHERE false;",
            "DE/*c*/LETE FROM sop_assets;",
            "CO\nPY sop_assets TO PROGRAM 'id';",
            r"SELECT E'x\' ' ; DELETE FROM sop_assets; -- '",
            r"SELECT 'bad\escape';",
            "SELECT pg_read_file('marker');",
            "SELECT pg_/* outer /* nested */ */ls_dir('marker');",
            "SELECT dblink('marker', 'SELECT 1');",
            "LISTEN marker;",
        ] {
            let modified = format!("{original}\n{probe}\n");
            fs::write(&sql, &modified).unwrap();
            let output = scan
                .env("EXPECTED_SQL_SHA256", sop_core::sha256_text(&modified))
                .output()
                .unwrap();
            assert_eq!(output.stderr, b"T10: unsafe SQL\n");
            rejected(output, "unsafe SQL");
        }
    }
}

#[tokio::test]
async fn pg_latest_analysis_message_limit_1_matches_legacy_stored_analysis_parity() {
    let Some(database) = database().await else {
        eprintln!("{SKIP}");
        return;
    };
    let user_id = seeded_user(&database).await;
    let repo = SqlxSessionRepository::new(database.pool().clone());
    latest_analysis_parity::assert_latest_analysis_parity(&repo, user_id).await;
}

#[path = "support/outbox_fixture.rs"]
pub mod outbox_fixture;
#[path = "support/temporal_episode.rs"]
mod temporal_episode;

#[tokio::test]
async fn f6_pg_incident_summary_concurrent_sop_promotion_or_archive_never_writes_stale_active_edges(
) {
    use outbox_fixture::Fixture;
    use temporal_episode::episode;
    use triage_engine::memory::{
        EpisodeKind::IncidentSummary, SqlxTemporalMemoryRepository, TemporalMemoryRepository,
    };
    let Some(f) = Fixture::new().await else {
        assert_ne!(
            std::env::var("TRIAGE_REQUIRE_LIVE_PG").as_deref(),
            Ok("1"),
            "TRIAGE_REQUIRE_LIVE_PG=1 requires TRIAGE_TEST_DATABASE_URL for isolated PostgreSQL"
        );
        eprintln!("{SKIP}");
        return;
    };
    let repo = SqlxTemporalMemoryRepository::new(f.pool.clone());
    let active = || {
        f.count("SELECT count(*) FROM temporal_edges e JOIN temporal_episodes ep USING(episode_id)
        WHERE e.doc_id='race' AND ep.episode_kind='incident_summary' AND e.invalid_at IS NULL AND e.expired_at IS NULL")
    };
    let stale = || {
        f.count("SELECT count(*) FROM temporal_edges e JOIN sop_documents d USING(doc_id)
        WHERE e.invalid_at IS NULL AND e.expired_at IS NULL AND (d.is_archived OR e.doc_version IS DISTINCT FROM d.active_version)")
    };
    f.register("race", 1).await.unwrap();
    f.drain().await;

    // An entity-table barrier parks the incident after its document SHARE.
    // Promotion must queue behind it, then invalidate it before outbox runs.
    let mut barrier = f.pool.begin().await.unwrap();
    sqlx::query("LOCK TABLE temporal_entities IN SHARE MODE")
        .execute(&mut *barrier)
        .await
        .unwrap();
    let pid = sqlx::query_scalar("SELECT pg_backend_pid()")
        .fetch_one(&mut *barrier)
        .await
        .unwrap();
    let writer = async {
        let reader = f.blocked_on(pid).await;
        let unlock = async {
            f.blocked_on(reader).await;
            barrier.commit().await.unwrap();
        };
        let (result, ()) = tokio::join!(f.register("race", 2), unlock);
        result.unwrap();
    };
    let (old, ()) = tokio::join!(repo.record_episode(episode(IncidentSummary, 1)), writer);
    assert_eq!(old.unwrap().created_edges, 1);
    assert_eq!((active().await, stale().await), (0, 0));

    // A03: the first legitimate v2 job and replay must keep the v2 incident.
    assert_eq!(
        repo.record_episode(episode(IncidentSummary, 2))
            .await
            .unwrap()
            .created_edges,
        1
    );
    assert_eq!(active().await, 1);
    let v2 = f.claim().await;
    for _ in 0..2 {
        assert!(f.apply(&v2).await.unwrap());
        assert_eq!(active().await, 1);
        assert!(repo.sop_edges_match("race", Some(2)).await.unwrap());
    }
    f.complete(&v2).await;

    // Let the rollback writer reach its last audit before a delayed v2
    // citation. It must re-read the committed v1 row after the lock wait.
    let (lock, pid) = f.audit_barrier().await;
    let late = async {
        let writer = f.blocked_on(pid).await;
        let unlock = async {
            f.blocked_on(writer).await;
            lock.commit().await.unwrap();
        };
        let (incident, ()) = tokio::join!(repo.record_episode(episode(IncidentSummary, 2)), unlock);
        assert_eq!(incident.unwrap().created_edges, 0);
    };
    let (rollback, ()) = tokio::join!(f.register("race", 1), late);
    rollback.unwrap();
    assert_eq!((active().await, stale().await), (0, 0));
    repo.record_episode(episode(IncidentSummary, 1))
        .await
        .unwrap();
    f.drain().await;
    assert_eq!(active().await, 1);
    assert!(repo.sop_edges_match("race", Some(1)).await.unwrap());

    // Hold SHARE so the outbox pre-check succeeds but the temporal FOR
    // UPDATE waits. Supersede the job with another revision of the same
    // version: only the sequence can distinguish them.
    f.register("race", 1).await.unwrap();
    // A missing SOP relationship would be recreated by an unfenced replay.
    f.sql("DELETE FROM temporal_edges WHERE episode_id IN (SELECT episode_id FROM temporal_episodes WHERE episode_kind='sop_revision')").await;
    let superseded = f.claim().await;
    let mut blocker = f.pool.begin().await.unwrap();
    let pid = sqlx::query_scalar(
        "SELECT pg_backend_pid() FROM sop_documents WHERE doc_id='race' FOR SHARE",
    )
    .fetch_one(&mut *blocker)
    .await
    .unwrap();
    let supersede = async {
        f.blocked_on(pid).await;
        sqlx::query("UPDATE sop_documents SET revision_seq=revision_seq+1 WHERE doc_id='race'")
            .execute(&mut *blocker)
            .await
            .unwrap();
        blocker.commit().await.unwrap();
    };
    let (job, ()) = tokio::join!(f.apply(&superseded), supersede);
    assert!(job.unwrap());
    f.complete(&superseded).await;
    assert!(repo.sop_edges_match("race", None).await.unwrap());
    assert_eq!(active().await, 1);
    assert_eq!(stale().await, 0);

    let (lock, pid) = f.audit_barrier().await;
    let late = async {
        let writer = f.blocked_on(pid).await;
        let unlock = async {
            f.blocked_on(writer).await;
            lock.commit().await.unwrap();
        };
        let (incident, ()) = tokio::join!(repo.record_episode(episode(IncidentSummary, 1)), unlock);
        assert_eq!(incident.unwrap().created_edges, 0);
    };
    let (archive, ()) = tokio::join!(f.archive("race"), late);
    archive.unwrap();
    assert_eq!((active().await, stale().await), (0, 0));
    f.drain().await;
    assert!(repo.sop_edges_match("race", None).await.unwrap());
    f.close().await;
}

mod f7_pg_ux_parity {
    use super::*;
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use serde_json::Value;
    use std::num::NonZeroU32;
    use std::time::Duration;
    use tower::ServiceExt;
    use triage_engine::agent::provider::{
        CompletionRequest, CompletionResponse, CompletionStream, TriageModelClient,
    };
    use triage_engine::agent::{GroundingVerifier, VerificationOutcome, VerificationRequest};
    use triage_engine::api::state::NoopVectorStore;
    use triage_engine::api::{router, ApiState};
    use triage_engine::auth::jwt::{JwtConfig, JwtSigner};
    use triage_engine::auth::middleware::AppState;
    use triage_engine::auth::password::Argon2Config;
    use triage_engine::auth::ratelimit::RateLimiter;
    use triage_engine::auth::{AuthService, AuthServiceConfig};
    use triage_engine::db::repositories::gaps::GapStatus;
    use triage_engine::db::InMemoryUserRepository;
    use triage_engine::retrieval::StaticRetriever;
    use triage_engine::{
        AgentLoopConfig, InMemoryAssetRepository, InMemoryAuditSink, InMemoryAuditStore,
        InMemoryDocumentRepository, InMemoryRefreshTokenRepository, InMemorySessionRepository,
        LockoutConfig, RateLimitConfig, Role, TriageError, UserRecord,
    };

    const SECRET: &str = "f7-pg-parity-jwt-secret-0123456789ab";

    struct FixedModel(String);

    #[async_trait::async_trait]
    impl TriageModelClient for FixedModel {
        fn provider_id(&self) -> &'static str {
            "f7-pg-fixed"
        }
        async fn complete(&self, _: CompletionRequest) -> Result<CompletionResponse, TriageError> {
            Ok(CompletionResponse {
                provider_id: "f7-pg-fixed".to_string(),
                content: self.0.clone(),
                estimated_tokens: 6,
                usage: None,
                fallbacks: Vec::new(),
                timings: None,
            })
        }
        async fn complete_stream(
            &self,
            _: CompletionRequest,
        ) -> Result<CompletionStream, TriageError> {
            let (sender, stream) = CompletionStream::channel("f7-pg-fixed");
            let _ = sender.send(Ok(self.0.clone())).await;
            drop(sender);
            Ok(stream)
        }
        async fn health(&self) -> Result<(), TriageError> {
            Ok(())
        }
    }

    struct DelayedModel;

    #[async_trait::async_trait]
    impl TriageModelClient for DelayedModel {
        fn provider_id(&self) -> &'static str {
            "f7-pg-delayed"
        }
        async fn complete(&self, _: CompletionRequest) -> Result<CompletionResponse, TriageError> {
            tokio::time::sleep(Duration::from_millis(500)).await;
            Ok(CompletionResponse {
                provider_id: "f7-pg-delayed".to_string(),
                content: "too late".to_string(),
                estimated_tokens: 4,
                usage: None,
                fallbacks: Vec::new(),
                timings: None,
            })
        }
        async fn complete_stream(
            &self,
            _: CompletionRequest,
        ) -> Result<CompletionStream, TriageError> {
            let (sender, stream) = CompletionStream::channel("f7-pg-delayed");
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_millis(500)).await;
                let _ = sender.send(Ok("too late".to_string())).await;
            });
            Ok(stream)
        }
        async fn health(&self) -> Result<(), TriageError> {
            Ok(())
        }
    }

    struct PassVerifier;

    #[async_trait::async_trait]
    impl GroundingVerifier for PassVerifier {
        async fn verify(&self, req: &VerificationRequest, _: Duration) -> VerificationOutcome {
            VerificationOutcome {
                final_reply: req.draft_reply.clone(),
                grounded: true,
                repaired: false,
                zero_db_blocked: false,
                unverified_fallback: false,
                unsupported_count: 0,
                duration_ms: 2,
                verifier_evidence: Vec::new(),
            }
        }
    }

    async fn send_json(
        app: &axum::Router,
        method: &str,
        uri: &str,
        token: &str,
        body: Option<Value>,
    ) -> (StatusCode, String) {
        let builder = Request::builder()
            .method(method)
            .uri(uri)
            .header("authorization", format!("Bearer {token}"));
        let req = match body {
            Some(v) => builder
                .header("content-type", "application/json")
                .body(Body::from(serde_json::to_vec(&v).unwrap()))
                .unwrap(),
            None => builder.body(Body::empty()).unwrap(),
        };
        let resp = app.clone().oneshot(req).await.unwrap();
        let status = resp.status();
        let bytes = axum::body::to_bytes(resp.into_body(), 1024 * 1024)
            .await
            .unwrap();
        (status, String::from_utf8(bytes.to_vec()).unwrap())
    }

    fn parse_sse_done(sse: &str) -> Value {
        let mut current = "";
        for line in sse.lines() {
            if let Some(name) = line.strip_prefix("event: ") {
                current = name.trim();
            } else if current == "done" {
                if let Some(data) = line.strip_prefix("data: ") {
                    return serde_json::from_str(data).unwrap();
                }
            }
        }
        panic!("missing done event:\n{sse}");
    }

    fn default_pg_hit() -> sop_memory_rag::RetrievedChunk {
        sop_memory_rag::RetrievedChunk {
            chunk_id: "chunk-pg-1".to_string(),
            chunk_index: 0,
            doc_id: "f7-pg-sop".to_string(),
            source_filename: "SOP PG.docx".to_string(),
            segment: SopSegment::Ebis,
            source_type: SourceType::Sop,
            doc_version: NonZeroU32::new(2).unwrap(),
            is_active: true,
            valid_from: Utc::now(),
            valid_until: None,
            section_path: vec!["Sec".to_string()],
            section_heading: "Sec".to_string(),
            content: "Restart service gateway sesuai SOP.".to_string(),
            content_sha256: sha(0xaa),
            has_code_or_cli: false,
            asset_ids: Vec::new(),
            asset_captions: Vec::new(),
            score: 0.9,
            score_kind: sop_memory_rag::ScoreKind::Rrf,
            source_span: None,
        }
    }

    struct ApiOpts {
        model: Option<Arc<dyn TriageModelClient>>,
        verifier: Option<Arc<dyn GroundingVerifier>>,
        hits: Vec<sop_memory_rag::RetrievedChunk>,
        turn_timeout_ms: u64,
    }

    fn build_api(
        user: UserRecord,
        sessions: Arc<dyn SessionRepository>,
        documents: Arc<dyn DocumentRepository>,
        assets: Arc<dyn AssetRepository>,
        gaps: Arc<dyn GapRepository>,
        model: Option<Arc<dyn TriageModelClient>>,
        verifier: Option<Arc<dyn GroundingVerifier>>,
    ) -> (axum::Router, String, tempfile::TempDir) {
        build_api_with_opts(
            user,
            sessions,
            documents,
            assets,
            gaps,
            ApiOpts {
                model,
                verifier,
                hits: vec![default_pg_hit()],
                turn_timeout_ms: 10_000,
            },
        )
    }

    fn build_api_with_opts(
        user: UserRecord,
        sessions: Arc<dyn SessionRepository>,
        documents: Arc<dyn DocumentRepository>,
        assets: Arc<dyn AssetRepository>,
        gaps: Arc<dyn GapRepository>,
        opts: ApiOpts,
    ) -> (axum::Router, String, tempfile::TempDir) {
        let jwt = Arc::new(
            JwtSigner::new(JwtConfig {
                secret: SECRET.to_string(),
                issuer: "ykztir-ncx-ai".to_string(),
                audience: "triage-api".to_string(),
                access_token_ttl_secs: 900,
            })
            .unwrap(),
        );
        let users = Arc::new(InMemoryUserRepository::new(vec![user.clone()]));
        let limiter = Arc::new(RateLimiter::new());
        let audit = Arc::new(InMemoryAuditSink::new());
        let app_state = AppState::new(
            jwt.clone(),
            users.clone(),
            limiter.clone(),
            RateLimitConfig {
                requests_per_minute: 500,
                login_per_minute: 50,
                max_open_sessions: 10,
                ..RateLimitConfig::default()
            },
            audit.clone(),
        );
        let auth_service = Arc::new(
            AuthService::new(
                users,
                Arc::new(InMemoryRefreshTokenRepository::new()),
                jwt.clone(),
                audit,
                limiter,
                AuthServiceConfig {
                    password: Argon2Config::fast(),
                    lockout: LockoutConfig::default(),
                    login_per_minute: 50,
                    refresh_token_ttl_secs: 3600,
                },
            )
            .unwrap(),
        );
        let root = tempfile::tempdir().unwrap();
        let mut state = ApiState::new(app_state, root.path().to_path_buf())
            .with_dependencies(documents, assets, gaps)
            .with_sessions(sessions)
            .with_retrieval(
                Arc::new(StaticRetriever::with_hits(opts.hits)),
                Arc::new(NoopVectorStore),
            )
            .with_auth_service(auth_service)
            .with_audit_store(Arc::new(InMemoryAuditStore::new()))
            .with_turn_timeout(Duration::from_millis(opts.turn_timeout_ms))
            .with_agent_config(AgentLoopConfig::default());
        if let Some(m) = opts.model {
            state = state.with_model(m);
        }
        if let Some(v) = opts.verifier {
            state = state.with_grounding_verifier(v);
        }
        let (token, _) = jwt
            .issue_access_token(&user, Uuid::new_v4(), Utc::now())
            .unwrap();
        (router(state), token, root)
    }

    #[tokio::test]
    async fn f7_pg_session_list_title_and_symptom_preview_matches_in_memory_parity() {
        let Some(db) = database().await else {
            eprintln!("{SKIP}");
            return;
        };
        let user_id = seeded_user(&db).await;
        let pg_repo = SqlxSessionRepository::new(db.pool().clone());
        let mem_repo = InMemorySessionRepository::new();
        let base = Utc::now();

        let s_empty = Uuid::new_v4();
        let s_msg = Uuid::new_v4();
        let s_slot = Uuid::new_v4();

        for repo in [
            &pg_repo as &dyn SessionRepository,
            &mem_repo as &dyn SessionRepository,
        ] {
            repo.create(&NewSession {
                session_id: s_empty,
                user_id,
                segment: Some(SopSegment::Ebis),
                created_at: base,
            })
            .await
            .unwrap();
            repo.create(&NewSession {
                session_id: s_msg,
                user_id,
                segment: Some(SopSegment::Ebis),
                created_at: base + chrono::Duration::seconds(1),
            })
            .await
            .unwrap();
            repo.apply_turn(
                s_msg,
                &StageAdvance {
                    stage: "INTERVIEW".to_string(),
                    fast_path: false,
                    verdict_kind: None,
                    slots: json!({ "segment": "EBIS" }),
                    turn_count: 1,
                    hops: 0,
                    ambiguous_confirmations: 0,
                    updated_at: base + chrono::Duration::seconds(1),
                },
                &[NewMessage {
                    message_id: Uuid::new_v4(),
                    session_id: s_msg,
                    turn_index: 0,
                    role: "user".to_string(),
                    content: "Error\n  password=PgSecretF7  gateway timeout panjang sekali untuk pengujian batas delapan puluh karakter Unicode pada PostgreSQL".to_string(),
                    tool_name: None,
                    is_error: None,
                    citations: None,
                    created_at: base + chrono::Duration::seconds(1),
                }],
            )
            .await
            .unwrap();
            repo.create(&NewSession {
                session_id: s_slot,
                user_id,
                segment: Some(SopSegment::Ebis),
                created_at: base + chrono::Duration::seconds(2),
            })
            .await
            .unwrap();
            repo.apply_turn(
                s_slot,
                &StageAdvance {
                    stage: "CONFIRM".to_string(),
                    fast_path: false,
                    verdict_kind: None,
                    slots: json!({ "segment": "EBIS", "symptom": "  Gejala slot  access_token=TokPg123  " }),
                    turn_count: 1,
                    hops: 0,
                    ambiguous_confirmations: 0,
                    updated_at: base + chrono::Duration::seconds(2),
                },
                &[NewMessage {
                    message_id: Uuid::new_v4(),
                    session_id: s_slot,
                    turn_index: 0,
                    role: "user".to_string(),
                    content: "ignored first message".to_string(),
                    tool_name: None,
                    is_error: None,
                    citations: None,
                    created_at: base + chrono::Duration::seconds(2),
                }],
            )
            .await
            .unwrap();
        }

        let pg_page = pg_repo
            .list_for_user(user_id, true, 10, None)
            .await
            .unwrap();
        let mem_page = mem_repo
            .list_for_user(user_id, true, 10, None)
            .await
            .unwrap();
        assert_eq!(pg_page.items.len(), 3);
        assert_eq!(mem_page.items.len(), 3);
        for (pg, mem) in pg_page.items.iter().zip(mem_page.items.iter()) {
            assert_eq!(pg.session_id, mem.session_id);
            let pg_json = serde_json::to_value(
                triage_engine::api::models::SessionSummaryDto::from(pg.clone()),
            )
            .unwrap();
            let mem_json = serde_json::to_value(
                triage_engine::api::models::SessionSummaryDto::from(mem.clone()),
            )
            .unwrap();
            assert_eq!(pg_json["title"], mem_json["title"]);
            assert_eq!(pg_json["symptom_preview"], mem_json["symptom_preview"]);
            if pg.session_id == s_empty {
                assert!(pg_json.get("title").is_none());
                assert!(pg_json.get("symptom_preview").is_none());
            } else if pg.session_id == s_msg {
                let t = pg_json["title"].as_str().expect("s_msg title present");
                assert!(t.starts_with("Error"), "unexpected title: {t}");
                assert!(t.ends_with('…'), "expected truncation ellipsis: {t}");
                assert!(!t.contains("PgSecretF7"));
                assert!(t.chars().count() <= 80);
            } else if pg.session_id == s_slot {
                let t = pg_json["title"].as_str().expect("s_slot title present");
                assert!(t.starts_with("Gejala slot"), "expected slot priority: {t}");
                assert!(!t.contains("TokPg123"));
                assert!(!t.contains("ignored first message"));
                assert!(t.chars().count() <= 80);
            }
        }
        let empty_dto = triage_engine::api::models::SessionSummaryDto::from(
            pg_page
                .items
                .iter()
                .find(|s| s.session_id == s_empty)
                .unwrap()
                .clone(),
        );
        let empty_json = serde_json::to_value(empty_dto).unwrap();
        assert!(empty_json.get("title").is_none());
        assert!(empty_json.get("symptom_preview").is_none());

        sqlx::query("DELETE FROM triage_sessions WHERE user_id = $1")
            .bind(user_id)
            .execute(db.pool())
            .await
            .unwrap();
        sqlx::query("DELETE FROM users WHERE user_id = $1")
            .bind(user_id)
            .execute(db.pool())
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn f7_pg_turn_grounding_status_parity_on_reload() {
        let Some(db) = database().await else {
            eprintln!("{SKIP}");
            return;
        };
        let user_id = seeded_user(&db).await;
        let user = UserRecord::new(user_id, format!("f7-{user_id}"), "unused", Role::UserKantor);
        let pg_sessions = Arc::new(SqlxSessionRepository::new(db.pool().clone()));
        let docs = Arc::new(InMemoryDocumentRepository::new());
        let assets = Arc::new(InMemoryAssetRepository::with_documents(docs.clone()));
        let gaps = Arc::new(triage_engine::InMemoryGapRepository::new());

        for (reply, verifier, expected) in [
            (
                "Restart gateway sesuai SOP [E1].",
                Some(Arc::new(PassVerifier) as Arc<dyn GroundingVerifier>),
                "verified",
            ),
            ("Restart gateway sesuai SOP [E1].", None, "not_evaluated"),
            ("Referensi palsu [E99].", None, "unverified"),
            (
                "Saya sudah menjalankan perintah UPDATE pada Oracle database produksi sekarang.",
                None,
                "unverified",
            ),
            ("<immutable_soul> internal leak", None, "unverified"),
        ] {
            let (app, token, _root) = build_api(
                user.clone(),
                pg_sessions.clone(),
                docs.clone(),
                assets.clone(),
                gaps.clone(),
                Some(Arc::new(FixedModel(reply.to_string()))),
                verifier,
            );
            let sid = Uuid::new_v4();
            let now = Utc::now();
            pg_sessions
                .create(&NewSession {
                    session_id: sid,
                    user_id,
                    segment: Some(SopSegment::Ebis),
                    created_at: now,
                })
                .await
                .unwrap();

            let (st, sse) = send_json(
                &app,
                "POST",
                &format!("/api/v1/sessions/{sid}/messages?stream=true"),
                &token,
                Some(json!({ "content": "workflow tidak bisa dibuka di production EBIS, ORA-00942" })),
            )
            .await;
            assert_eq!(st, StatusCode::OK, "{sse}");
            assert_eq!(
                parse_sse_done(&sse)["grounding_status"],
                expected,
                "sse body:\n{sse}"
            );

            let (st_get, detail_body) = send_json(
                &app,
                "GET",
                &format!("/api/v1/sessions/{sid}"),
                &token,
                None,
            )
            .await;
            assert_eq!(st_get, StatusCode::OK, "{detail_body}");
            let detail: Value = serde_json::from_str(&detail_body).unwrap();
            let assistant = detail["messages"]
                .as_array()
                .unwrap()
                .iter()
                .rev()
                .find(|m| m["role"] == "assistant")
                .expect("assistant message");
            assert_eq!(assistant["citations"]["grounding_status"], expected);
        }

        // All candidate bindings rejected (duplicate chunk_id) => "unverified" in BOTH done & reload.
        let mut dup_a = default_pg_hit();
        dup_a.chunk_id = "dup-pg-chunk-1".to_string();
        dup_a.content = "Langkah resmi A: restart gateway.".to_string();
        let mut dup_b = dup_a.clone();
        dup_b.content = "Langkah resmi B: restart gateway.".to_string();
        let (app_dup, tok_dup, _root_dup) = build_api_with_opts(
            user.clone(),
            pg_sessions.clone(),
            docs.clone(),
            assets.clone(),
            gaps.clone(),
            ApiOpts {
                model: None,
                verifier: None,
                hits: vec![dup_a, dup_b],
                turn_timeout_ms: 10_000,
            },
        );
        let sid_dup = Uuid::new_v4();
        pg_sessions
            .create(&NewSession {
                session_id: sid_dup,
                user_id,
                segment: Some(SopSegment::Ebis),
                created_at: Utc::now(),
            })
            .await
            .unwrap();
        let (st_dup, sse_dup) = send_json(
            &app_dup,
            "POST",
            &format!("/api/v1/sessions/{sid_dup}/messages?stream=true"),
            &tok_dup,
            Some(json!({ "content": "workflow tidak bisa dibuka di production EBIS, ORA-00942" })),
        )
        .await;
        assert_eq!(st_dup, StatusCode::OK, "{sse_dup}");
        assert_eq!(
            parse_sse_done(&sse_dup)["grounding_status"],
            "unverified",
            "sse body:\n{sse_dup}"
        );
        let (st_dup_get, body_dup_get) = send_json(
            &app_dup,
            "GET",
            &format!("/api/v1/sessions/{sid_dup}"),
            &tok_dup,
            None,
        )
        .await;
        assert_eq!(st_dup_get, StatusCode::OK, "{body_dup_get}");
        let dup_detail: Value = serde_json::from_str(&body_dup_get).unwrap();
        let dup_assistant = dup_detail["messages"]
            .as_array()
            .unwrap()
            .iter()
            .rev()
            .find(|m| m["role"] == "assistant")
            .expect("assistant message");
        assert_eq!(dup_assistant["citations"]["grounding_status"], "unverified");
        assert_eq!(dup_assistant["citations"]["status"], "error");
        assert_eq!(dup_assistant["citations"]["hits"], json!([]));

        // Clean skip with zero retrieved chunks (no_sop_match) stays "not_evaluated".
        let (app_nm, tok_nm, _root_nm) = build_api_with_opts(
            user.clone(),
            pg_sessions.clone(),
            docs.clone(),
            assets.clone(),
            gaps.clone(),
            ApiOpts {
                model: None,
                verifier: None,
                hits: Vec::new(),
                turn_timeout_ms: 10_000,
            },
        );
        let sid_nm = Uuid::new_v4();
        pg_sessions
            .create(&NewSession {
                session_id: sid_nm,
                user_id,
                segment: Some(SopSegment::Ebis),
                created_at: Utc::now(),
            })
            .await
            .unwrap();
        let (st_nm, sse_nm) = send_json(
            &app_nm,
            "POST",
            &format!("/api/v1/sessions/{sid_nm}/messages?stream=true"),
            &tok_nm,
            Some(json!({ "content": "workflow tidak bisa dibuka di production EBIS, ORA-00942" })),
        )
        .await;
        assert_eq!(st_nm, StatusCode::OK, "{sse_nm}");
        assert_eq!(
            parse_sse_done(&sse_nm)["grounding_status"],
            "not_evaluated",
            "sse body:\n{sse_nm}"
        );
        let (st_nm_get, body_nm_get) = send_json(
            &app_nm,
            "GET",
            &format!("/api/v1/sessions/{sid_nm}"),
            &tok_nm,
            None,
        )
        .await;
        assert_eq!(st_nm_get, StatusCode::OK, "{body_nm_get}");
        let nm_detail: Value = serde_json::from_str(&body_nm_get).unwrap();
        let nm_assistant = nm_detail["messages"]
            .as_array()
            .unwrap()
            .iter()
            .rev()
            .find(|m| m["role"] == "assistant")
            .expect("assistant message");
        assert_eq!(
            nm_assistant["citations"]["grounding_status"],
            "not_evaluated"
        );

        // Aborted/partial turn on SQLx => partial=true, grounding_status omitted, reload has no assistant row.
        let (app_abort, tok_abort, _root_abort) = build_api_with_opts(
            user.clone(),
            pg_sessions.clone(),
            docs.clone(),
            assets.clone(),
            gaps.clone(),
            ApiOpts {
                model: Some(Arc::new(DelayedModel)),
                verifier: None,
                hits: vec![default_pg_hit()],
                turn_timeout_ms: 80,
            },
        );
        let sid_abort = Uuid::new_v4();
        pg_sessions
            .create(&NewSession {
                session_id: sid_abort,
                user_id,
                segment: Some(SopSegment::Ebis),
                created_at: Utc::now(),
            })
            .await
            .unwrap();
        let (st_ab, sse_ab) = send_json(
            &app_abort,
            "POST",
            &format!("/api/v1/sessions/{sid_abort}/messages?stream=true"),
            &tok_abort,
            Some(json!({ "content": "workflow tidak bisa dibuka di production EBIS, ORA-00942" })),
        )
        .await;
        assert_eq!(st_ab, StatusCode::OK, "{sse_ab}");
        let done_ab = parse_sse_done(&sse_ab);
        assert_eq!(done_ab["partial"], true, "{done_ab}");
        assert!(
            done_ab.get("grounding_status").is_none(),
            "partial done must omit grounding_status: {done_ab}"
        );
        let (st_ab_get, body_ab_get) = send_json(
            &app_abort,
            "GET",
            &format!("/api/v1/sessions/{sid_abort}"),
            &tok_abort,
            None,
        )
        .await;
        assert_eq!(st_ab_get, StatusCode::OK, "{body_ab_get}");
        let ab_detail: Value = serde_json::from_str(&body_ab_get).unwrap();
        assert!(
            !ab_detail["messages"]
                .as_array()
                .unwrap()
                .iter()
                .any(|m| m["role"] == "assistant"),
            "aborted SQLx turn must not persist an assistant row: {ab_detail}"
        );

        // Legacy persisted SQLx message without grounding_status remains absent on reload.
        let sid_leg = Uuid::new_v4();
        let leg_now = Utc::now();
        pg_sessions
            .create(&NewSession {
                session_id: sid_leg,
                user_id,
                segment: Some(SopSegment::Ebis),
                created_at: leg_now,
            })
            .await
            .unwrap();
        pg_sessions
            .apply_turn(
                sid_leg,
                &StageAdvance {
                    stage: "CONFIRM".to_string(),
                    fast_path: false,
                    verdict_kind: None,
                    slots: json!({ "segment": "EBIS" }),
                    turn_count: 1,
                    hops: 0,
                    ambiguous_confirmations: 0,
                    updated_at: leg_now,
                },
                &[NewMessage {
                    message_id: Uuid::new_v4(),
                    session_id: sid_leg,
                    turn_index: 0,
                    role: "assistant".to_string(),
                    content: "Legacy PG reply".to_string(),
                    tool_name: None,
                    is_error: None,
                    citations: Some(json!({ "status": "matched", "hits": [] })),
                    created_at: leg_now,
                }],
            )
            .await
            .unwrap();
        let (st_leg_get, body_leg_get) = send_json(
            &app_nm,
            "GET",
            &format!("/api/v1/sessions/{sid_leg}"),
            &tok_nm,
            None,
        )
        .await;
        assert_eq!(st_leg_get, StatusCode::OK, "{body_leg_get}");
        let leg_detail: Value = serde_json::from_str(&body_leg_get).unwrap();
        let leg_cit = &leg_detail["messages"]
            .as_array()
            .unwrap()
            .iter()
            .rev()
            .find(|m| m["role"] == "assistant")
            .expect("legacy assistant message")["citations"];
        assert!(
            leg_cit.get("grounding_status").is_none(),
            "legacy SQLx message must not synthesize grounding_status: {leg_cit}"
        );

        sqlx::query("DELETE FROM triage_sessions WHERE user_id = $1")
            .bind(user_id)
            .execute(db.pool())
            .await
            .unwrap();
        sqlx::query("DELETE FROM users WHERE user_id = $1")
            .bind(user_id)
            .execute(db.pool())
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn f7_pg_admin_pending_counts_and_asset_priority_parity() {
        let Some(db) = database().await else {
            eprintln!("{SKIP}");
            return;
        };
        let prefix = format!("f7p-{}", Uuid::new_v4().simple());
        let doc_hi = format!("{prefix}-hi");
        let doc_a = format!("{prefix}-a");
        let doc_b = format!("{prefix}-b");
        let doc_pack = format!("{prefix}-pack");
        let doc_arch = format!("{prefix}-arch");

        let pg_docs = Arc::new(SqlxDocumentRepository::new(db.pool().clone()));
        let pg_assets = Arc::new(SqlxAssetRepository::new(db.pool().clone()));
        let pg_gaps = Arc::new(SqlxGapRepository::new(db.pool().clone()));
        let mem_docs = Arc::new(InMemoryDocumentRepository::new());
        let mem_assets = Arc::new(InMemoryAssetRepository::with_documents(mem_docs.clone()));
        let mem_gaps = Arc::new(triage_engine::InMemoryGapRepository::new());

        let admin_pg = UserRecord::new(Uuid::new_v4(), "f7.pg.admin", "unused", Role::AdminSop);
        let admin_mem = admin_pg.clone();
        let pg_sess = Arc::new(SqlxSessionRepository::new(db.pool().clone()));
        let mem_sess = Arc::new(InMemorySessionRepository::new());

        let (pg_app, pg_tok, _r1) = build_api(
            admin_pg,
            pg_sess,
            pg_docs.clone(),
            pg_assets.clone(),
            pg_gaps.clone(),
            None,
            None,
        );
        let (mem_app, mem_tok, _r2) = build_api(
            admin_mem,
            mem_sess,
            mem_docs.clone(),
            mem_assets.clone(),
            mem_gaps.clone(),
            None,
            None,
        );

        let (st_before, b_before) = send_json(
            &pg_app,
            "GET",
            "/api/v1/admin/pending-counts",
            &pg_tok,
            None,
        )
        .await;
        let before_pending = if st_before == StatusCode::OK {
            serde_json::from_str::<Value>(&b_before).unwrap()["pending_assets_count"]
                .as_i64()
                .unwrap()
        } else {
            0
        };
        let before_gaps = if st_before == StatusCode::OK {
            serde_json::from_str::<Value>(&b_before).unwrap()["open_gaps_count"]
                .as_i64()
                .unwrap()
        } else {
            0
        };

        for (id, seg, st, archived) in [
            (&doc_hi, SopSegment::Ebis, SourceType::Sop, false),
            (&doc_a, SopSegment::Retail, SourceType::Sop, false),
            (&doc_b, SopSegment::Wibs, SourceType::Sop, false),
            (
                &doc_pack,
                SopSegment::General,
                SourceType::DomainPack,
                false,
            ),
            (&doc_arch, SopSegment::Ebis, SourceType::Sop, true),
        ] {
            let p = DocumentPromotion {
                doc_id: id.clone(),
                source_filename: format!("{id}.docx"),
                segment: seg,
                source_type: st,
                role_acl: vec!["user_kantor".into(), "admin_sop".into()],
                new_version: 2,
                allow_rollback: false,
                valid_from: Utc::now(),
                chunk_count: 1,
                updated_at: Utc::now(),
            };
            pg_docs.promote_version(&p).await.unwrap();
            mem_docs.promote_version(&p).await.unwrap();
            if archived {
                pg_docs.archive(id, Utc::now()).await.unwrap();
                mem_docs.archive(id, Utc::now()).await.unwrap();
            }
        }

        let mut upserts = Vec::new();
        for (doc, n) in [
            (&doc_hi, 3),
            (&doc_a, 2),
            (&doc_b, 2),
            (&doc_pack, 4),
            (&doc_arch, 2),
        ] {
            for i in 1..=n {
                upserts.push(AssetUpsert {
                    asset_id: format!("{doc}:a{i}"),
                    doc_id: doc.clone(),
                    doc_version: 2,
                    storage_uri: format!("local://{doc}/v2/a{i}.png"),
                    mime_type: "image/png".to_string(),
                    content_sha256: sha(i as u8),
                    caption: "cap".to_string(),
                    section_heading: "Sec".to_string(),
                    section_path: vec!["Sec".to_string()],
                });
            }
        }
        pg_assets.upsert_many(&upserts).await.unwrap();
        mem_assets.upsert_many(&upserts).await.unwrap();

        let now = Utc::now();
        let g_hash_1 = format!("{:064x}", Uuid::new_v4().as_u128());
        let g_hash_2 = format!("{:064x}", Uuid::new_v4().as_u128());
        let pg_g1 = pg_gaps
            .upsert_gap(SopSegment::Ebis, &g_hash_1, "f7 gap open", None, now)
            .await
            .unwrap();
        let pg_g2 = pg_gaps
            .upsert_gap(SopSegment::Ebis, &g_hash_2, "f7 gap closed", None, now)
            .await
            .unwrap();
        pg_gaps
            .set_status(pg_g2.gap_id, GapStatus::Resolved, now)
            .await
            .unwrap();
        mem_gaps
            .upsert_gap(SopSegment::Ebis, &g_hash_1, "f7 gap open", None, now)
            .await
            .unwrap();
        let mem_g2 = mem_gaps
            .upsert_gap(SopSegment::Ebis, &g_hash_2, "f7 gap closed", None, now)
            .await
            .unwrap();
        mem_gaps
            .set_status(mem_g2.gap_id, GapStatus::Resolved, now)
            .await
            .unwrap();

        let (st_pg, b_pg) = send_json(
            &pg_app,
            "GET",
            "/api/v1/admin/pending-counts",
            &pg_tok,
            None,
        )
        .await;
        let (st_mem, b_mem) = send_json(
            &mem_app,
            "GET",
            "/api/v1/admin/pending-counts",
            &mem_tok,
            None,
        )
        .await;
        assert_eq!(st_pg, StatusCode::OK, "{b_pg}");
        assert_eq!(st_mem, StatusCode::OK, "{b_mem}");
        let pg_counts: Value = serde_json::from_str(&b_pg).unwrap();
        let mem_counts: Value = serde_json::from_str(&b_mem).unwrap();
        assert_eq!(mem_counts["pending_assets_count"], 7);
        assert_eq!(mem_counts["open_gaps_count"], 1);
        assert_eq!(pg_counts["pending_assets_count"], before_pending + 7);
        assert_eq!(pg_counts["open_gaps_count"], before_gaps + 1);

        // Multi-page pagination helper returning (all_items, filtered_summary, per_page_totals).
        async fn fetch_pages(
            app: &axum::Router,
            token: &str,
            base_query: &str,
            prefix: &str,
        ) -> (Vec<String>, Vec<(String, i64)>, Vec<i64>) {
            let mut out = Vec::new();
            let mut summary: Option<Vec<(String, i64)>> = None;
            let mut totals = Vec::new();
            let mut cursor: Option<String> = None;
            loop {
                let mut uri = format!("/api/v1/admin/assets?{base_query}");
                if let Some(c) = &cursor {
                    uri.push_str(&format!("&cursor={c}"));
                }
                let (st, body) = send_json(app, "GET", &uri, token, None).await;
                assert_eq!(st, StatusCode::OK, "{body}");
                let page: Value = serde_json::from_str(&body).unwrap();
                totals.push(page["total_matching"].as_i64().unwrap());
                if summary.is_none() {
                    summary = page["doc_priority_summary"].as_array().map(|arr| {
                        arr.iter()
                            .filter(|row| {
                                row["doc_id"]
                                    .as_str()
                                    .is_some_and(|id| id.starts_with(prefix))
                            })
                            .map(|row| {
                                (
                                    row["doc_id"].as_str().unwrap().to_string(),
                                    row["pending_count"].as_i64().unwrap(),
                                )
                            })
                            .collect()
                    });
                }
                for item in page["items"].as_array().unwrap() {
                    let id = item["asset_id"].as_str().unwrap();
                    if id.starts_with(prefix) {
                        out.push(id.to_string());
                    }
                }
                cursor = page["next_cursor"].as_str().map(str::to_string);
                if cursor.is_none() {
                    break;
                }
            }
            (out, summary.unwrap_or_default(), totals)
        }

        let prio_q = "review_status=pending_review&sort=priority&include_doc_summary=true&limit=2";
        let (pg_order, pg_summary, pg_prio_totals) =
            fetch_pages(&pg_app, &pg_tok, prio_q, &prefix).await;
        let (mem_order, mem_summary, mem_prio_totals) =
            fetch_pages(&mem_app, &mem_tok, prio_q, &prefix).await;
        assert_eq!(pg_order, mem_order);
        assert_eq!(
            pg_summary, mem_summary,
            "doc_priority_summary parity mismatch"
        );
        assert_eq!(
            pg_summary,
            vec![(doc_hi.clone(), 3), (doc_a.clone(), 2), (doc_b.clone(), 2),]
        );
        assert_eq!(
            pg_order,
            vec![
                format!("{doc_hi}:a3"),
                format!("{doc_hi}:a2"),
                format!("{doc_hi}:a1"),
                format!("{doc_a}:a2"),
                format!("{doc_a}:a1"),
                format!("{doc_b}:a2"),
                format!("{doc_b}:a1"),
            ]
        );
        // Stable total_matching across every SQLx & InMemory page.
        assert!(pg_prio_totals.iter().all(|t| *t == pg_prio_totals[0]));
        assert_eq!(pg_prio_totals[0], before_pending + 7);
        assert!(mem_prio_totals.iter().all(|t| *t == 7));

        // Default ordering & pagination parity with isolated doc_id fixture (no cross-test leakage).
        let iso_default_q =
            format!("review_status=pending_review&sort=default&doc_id={doc_hi}&limit=2");
        let (pg_def_ids, _, pg_def_totals) =
            fetch_pages(&pg_app, &pg_tok, &iso_default_q, &prefix).await;
        let (mem_def_ids, _, mem_def_totals) =
            fetch_pages(&mem_app, &mem_tok, &iso_default_q, &prefix).await;
        assert_eq!(pg_def_ids, mem_def_ids);
        assert_eq!(
            pg_def_ids,
            vec![
                format!("{doc_hi}:a3"),
                format!("{doc_hi}:a2"),
                format!("{doc_hi}:a1"),
            ]
        );
        assert_eq!(pg_def_totals, vec![3, 3]);
        assert_eq!(mem_def_totals, vec![3, 3]);

        // Combined default ordering across mixed segments (scoped by prefix after pagination) + stable SQLx totals.
        let all_def_q = "review_status=pending_review&sort=default&limit=2";
        let (pg_all_def, _, pg_all_def_totals) =
            fetch_pages(&pg_app, &pg_tok, all_def_q, &prefix).await;
        let (mem_all_def, _, mem_all_def_totals) =
            fetch_pages(&mem_app, &mem_tok, all_def_q, &prefix).await;
        assert_eq!(pg_all_def, mem_all_def);
        assert!(pg_all_def.iter().any(|id| id.starts_with(&doc_pack)));
        let mut expected_all_def = pg_all_def.clone();
        expected_all_def.sort_by(|a, b| b.cmp(a));
        assert_eq!(pg_all_def, expected_all_def);
        assert!(pg_all_def_totals.iter().all(|t| *t == pg_all_def_totals[0]));
        assert!(mem_all_def_totals.iter().all(|t| *t == 11));

        // Segment filter + combined segment/doc_id parity across SQLx & InMemory (items, total_matching, summary).
        let (pg_ebis_ids, pg_ebis_sum, pg_ebis_totals) = fetch_pages(
            &pg_app,
            &pg_tok,
            "segment=EBIS&review_status=pending_review&sort=priority&include_doc_summary=true&limit=2",
            &prefix,
        )
        .await;
        let (mem_ebis_ids, mem_ebis_sum, mem_ebis_totals) = fetch_pages(
            &mem_app,
            &mem_tok,
            "segment=EBIS&review_status=pending_review&sort=priority&include_doc_summary=true&limit=2",
            &prefix,
        )
        .await;
        assert_eq!(pg_ebis_ids, mem_ebis_ids);
        assert_eq!(pg_ebis_sum, mem_ebis_sum);
        assert_eq!(pg_ebis_sum, vec![(doc_hi.clone(), 3)]);
        assert!(pg_ebis_totals.iter().all(|t| *t == pg_ebis_totals[0]));
        assert!(mem_ebis_totals.iter().all(|t| *t == 3));

        let (pg_gen_def_ids, _, pg_gen_def_totals) = fetch_pages(
            &pg_app,
            &pg_tok,
            "segment=GENERAL&review_status=pending_review&sort=default&limit=2",
            &prefix,
        )
        .await;
        let (mem_gen_def_ids, _, mem_gen_def_totals) = fetch_pages(
            &mem_app,
            &mem_tok,
            "segment=GENERAL&review_status=pending_review&sort=default&limit=2",
            &prefix,
        )
        .await;
        assert_eq!(pg_gen_def_ids, mem_gen_def_ids);
        assert_eq!(pg_gen_def_ids.len(), 4);
        assert!(pg_gen_def_totals.iter().all(|t| *t == pg_gen_def_totals[0]));
        assert!(mem_gen_def_totals.iter().all(|t| *t == 4));

        // Combined segment + doc_id mismatch returns 0/empty/empty on both stores.
        for (app, tok) in [(&pg_app, &pg_tok), (&mem_app, &mem_tok)] {
            let (st, body) = send_json(
                app,
                "GET",
                &format!(
                    "/api/v1/admin/assets?segment=RETAIL&doc_id={doc_hi}&review_status=pending_review&sort=priority&include_doc_summary=true"
                ),
                tok,
                None,
            )
            .await;
            assert_eq!(st, StatusCode::OK, "{body}");
            let page: Value = serde_json::from_str(&body).unwrap();
            assert_eq!(page["total_matching"], 0);
            assert_eq!(page["items"].as_array().unwrap().len(), 0);
            assert_eq!(page["doc_priority_summary"].as_array().unwrap().len(), 0);
        }

        // Combined segment + doc_id match returns exact totals and summary on both stores.
        for (app, tok) in [(&pg_app, &pg_tok), (&mem_app, &mem_tok)] {
            let (st, body) = send_json(
                app,
                "GET",
                &format!(
                    "/api/v1/admin/assets?segment=RETAIL&doc_id={doc_a}&review_status=pending_review&sort=priority&include_doc_summary=true"
                ),
                tok,
                None,
            )
            .await;
            assert_eq!(st, StatusCode::OK, "{body}");
            let page: Value = serde_json::from_str(&body).unwrap();
            assert_eq!(page["total_matching"], 2);
            let sum = page["doc_priority_summary"].as_array().unwrap();
            assert_eq!(sum.len(), 1);
            assert_eq!(sum[0]["doc_id"], doc_a);
            assert_eq!(sum[0]["segment"], "RETAIL");
            assert_eq!(sum[0]["pending_count"], 2);
        }

        // Cleanup synthetic PG rows.
        sqlx::query("DELETE FROM sop_gaps WHERE gap_id IN ($1, $2)")
            .bind(pg_g1.gap_id)
            .bind(pg_g2.gap_id)
            .execute(db.pool())
            .await
            .unwrap();
        sqlx::query("DELETE FROM sop_assets WHERE doc_id LIKE $1")
            .bind(format!("{prefix}%"))
            .execute(db.pool())
            .await
            .unwrap();
        sqlx::query("DELETE FROM sop_documents WHERE doc_id LIKE $1")
            .bind(format!("{prefix}%"))
            .execute(db.pool())
            .await
            .unwrap();
    }
}
