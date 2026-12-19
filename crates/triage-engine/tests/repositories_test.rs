#[path = "support/latest_analysis_parity.rs"]
mod latest_analysis_parity;

use chrono::{Duration, Utc};
use serde_json::json;
use sop_core::{AssetReviewStatus, SopSegment, SourceType};
use uuid::Uuid;

use triage_engine::db::repositories::{
    parse_review_status, parse_segment, parse_source_type, review_status_to_str, segment_to_str,
    source_type_to_str,
};
use triage_engine::db::{clamp_limit, is_unique_violation, map_db_error, MAX_PAGE_LIMIT};
use triage_engine::error::TriageErrorCode;
use triage_engine::Database;
use triage_engine::{
    AssetFilter, AssetRepository, AssetUpsert, DocumentFilter, DocumentPromotion, DocumentRecord,
    DocumentRepository, InMemoryAssetRepository, InMemoryDocumentRepository,
    InMemorySessionRepository, NewHandover, NewMessage, NewSession, PageCursor, ReviewDecision,
    ReviewOutcome, SessionRepository, StageAdvance,
};

fn sha(seed: u8) -> String {
    format!("{:02x}", seed).repeat(32)
}

fn new_message(session_id: Uuid, turn_index: i32, role: &str) -> NewMessage {
    NewMessage {
        message_id: Uuid::new_v4(),
        session_id,
        turn_index,
        role: role.to_string(),
        content: format!("{role} message"),
        tool_name: None,
        is_error: None,
        citations: None,
        created_at: Utc::now(),
    }
}

fn advance(stage: &str, turn_count: i32) -> StageAdvance {
    StageAdvance {
        stage: stage.to_string(),
        fast_path: false,
        verdict_kind: None,
        slots: json!({ "segment": "EBIS" }),
        turn_count,
        hops: 0,
        ambiguous_confirmations: 0,
        updated_at: Utc::now(),
    }
}

#[test]
fn cursors_round_trip_and_reject_garbage() {
    let timestamp = Utc::now();
    let cursor = PageCursor::new(timestamp, "doc-1");
    let encoded = cursor.encode();
    let decoded = PageCursor::decode(&encoded).expect("decode");
    assert_eq!(decoded.id, "doc-1");
    assert_eq!(decoded.timestamp_micros, timestamp.timestamp_micros());
    assert_eq!(
        decoded.timestamp().expect("timestamp").timestamp_micros(),
        timestamp.timestamp_micros()
    );

    for bad in ["", "not-base64!!", "Zm9v"] {
        let error = PageCursor::decode(bad).expect_err("bad cursor must fail");
        assert_eq!(error.code, TriageErrorCode::InvalidArgument, "{bad}");
    }

    assert_eq!(clamp_limit(0), 1);
    assert_eq!(clamp_limit(-5), 1);
    assert_eq!(clamp_limit(MAX_PAGE_LIMIT + 10), MAX_PAGE_LIMIT);
    assert_eq!(clamp_limit(10), 10);
}

#[tokio::test]
async fn session_lifecycle_and_turn_guard() {
    let repo = InMemorySessionRepository::new();
    let user_id = Uuid::new_v4();
    let session_id = Uuid::new_v4();
    repo.create(&NewSession {
        session_id,
        user_id,
        segment: Some(SopSegment::Ebis),
        created_at: Utc::now(),
    })
    .await
    .expect("create");

    let loaded = repo.load(session_id).await.expect("load").expect("present");
    assert_eq!(loaded.stage, "INTERVIEW");
    assert!(!loaded.is_closed());
    assert_eq!(repo.count_open(user_id).await.expect("count"), 1);

    let messages = vec![
        new_message(session_id, 0, "user"),
        new_message(session_id, 0, "assistant"),
    ];
    repo.apply_turn(session_id, &advance("ANALYZE", 1), &messages)
        .await
        .expect("apply turn");

    let advanced = repo.load(session_id).await.expect("load").expect("present");
    assert_eq!(advanced.stage, "ANALYZE");
    assert_eq!(advanced.turn_count, 1);
    assert_eq!(advanced.slots["segment"], "EBIS");
    assert_eq!(repo.messages_for(session_id).await.len(), 2);

    // A second user message for the same turn is the concurrent-turn guard.
    let duplicate = vec![new_message(session_id, 0, "user")];
    let error = repo
        .apply_turn(session_id, &advance("ANALYZE", 1), &duplicate)
        .await
        .expect_err("duplicate user turn must fail");
    assert_eq!(error.code, TriageErrorCode::StageConflict);
    assert_eq!(
        error.details.as_ref().map(|value| value["reason"].clone()),
        Some(json!("TURN_IN_FLIGHT"))
    );

    // Assistant rows may share the turn.
    let follow_up = vec![new_message(session_id, 0, "assistant")];
    repo.apply_turn(session_id, &advance("CONFIRM", 1), &follow_up)
        .await
        .expect("assistant row may share a turn");

    assert!(repo
        .close(session_id, Utc::now())
        .await
        .expect("close first time"));
    assert!(!repo
        .close(session_id, Utc::now())
        .await
        .expect("close is idempotent"));
    assert_eq!(repo.count_open(user_id).await.expect("count"), 0);

    let closed = repo.load(session_id).await.expect("load").expect("present");
    assert!(closed.is_closed());
}

#[tokio::test]
async fn session_validation_and_pagination() {
    let repo = InMemorySessionRepository::new();
    let user_id = Uuid::new_v4();
    for index in 0..3 {
        repo.create(&NewSession {
            session_id: Uuid::new_v4(),
            user_id,
            segment: None,
            created_at: Utc::now() + Duration::seconds(index),
        })
        .await
        .expect("create");
    }

    let page = repo
        .list_for_user(user_id, false, 2, None)
        .await
        .expect("page");
    assert_eq!(page.items.len(), 2);
    assert!(page.next_cursor.is_some());
    let cursor = PageCursor::decode(page.next_cursor.as_deref().expect("cursor")).expect("decode");
    let second = repo
        .list_for_user(user_id, false, 2, Some(cursor))
        .await
        .expect("second page");
    assert_eq!(second.items.len(), 1);

    let session_id = Uuid::new_v4();
    repo.create(&NewSession {
        session_id,
        user_id,
        segment: None,
        created_at: Utc::now(),
    })
    .await
    .expect("create");

    let bad_stage = repo
        .apply_turn(session_id, &advance("DONE", 1), &[])
        .await
        .expect_err("unknown stage");
    assert_eq!(bad_stage.code, TriageErrorCode::InvalidArgument);

    let blank = vec![NewMessage {
        content: "   ".to_string(),
        ..new_message(session_id, 1, "user")
    }];
    assert_eq!(
        repo.apply_turn(session_id, &advance("ANALYZE", 1), &blank)
            .await
            .expect_err("blank content")
            .code,
        TriageErrorCode::InvalidArgument
    );

    let foreign = vec![new_message(Uuid::new_v4(), 1, "user")];
    assert_eq!(
        repo.apply_turn(session_id, &advance("ANALYZE", 1), &foreign)
            .await
            .expect_err("foreign message")
            .code,
        TriageErrorCode::InvalidArgument
    );

    assert_eq!(
        repo.apply_turn(Uuid::new_v4(), &advance("ANALYZE", 1), &[])
            .await
            .expect_err("unknown session")
            .code,
        TriageErrorCode::SessionNotFound
    );

    let handover = NewHandover {
        handover_id: Uuid::new_v4(),
        session_id,
        created_by: user_id,
        markdown: "ringkasan investigasi".to_string(),
        citations: json!([]),
        created_at: Utc::now(),
    };
    repo.insert_handover(&handover).await.expect("handover");
    assert_eq!(repo.handovers().await.len(), 1);
    let blank_handover = NewHandover {
        markdown: "  ".to_string(),
        ..handover
    };
    assert_eq!(
        repo.insert_handover(&blank_handover)
            .await
            .expect_err("blank handover")
            .code,
        TriageErrorCode::InvalidArgument
    );
}

fn document(doc_id: &str) -> DocumentRecord {
    DocumentRecord {
        doc_id: doc_id.to_string(),
        source_filename: "SOP Config HTTPS Ebis.docx".to_string(),
        segment: SopSegment::Ebis,
        source_type: SourceType::Sop,
        role_acl: vec!["user_kantor".to_string(), "admin_sop".to_string()],
        active_version: 2,
        latest_ingested_version: 2,
        valid_from: Utc::now(),
        is_archived: false,
        chunk_count: 12,
        updated_at: Utc::now(),
    }
}

fn promotion(doc_id: &str, version: i32) -> DocumentPromotion {
    DocumentPromotion {
        doc_id: doc_id.to_string(),
        source_filename: "SOP Config HTTPS Ebis.docx".to_string(),
        segment: SopSegment::Ebis,
        source_type: SourceType::Sop,
        role_acl: vec!["user_kantor".to_string(), "admin_sop".to_string()],
        new_version: version,
        allow_rollback: false,
        valid_from: Utc::now(),
        chunk_count: 15,
        updated_at: Utc::now(),
    }
}

#[tokio::test]
async fn document_version_guard_and_promotion() {
    let repo = InMemoryDocumentRepository::new();
    let doc_id = "ebis-sop-https-docx-abc123";

    let unknown = repo
        .verify_version_locked(doc_id, 1, false)
        .await
        .expect("guard");
    assert!(unknown.allowed);
    assert_eq!(unknown.registry_version, None);

    repo.seed(document(doc_id)).await;

    let forward = repo
        .verify_version_locked(doc_id, 3, false)
        .await
        .expect("guard");
    assert!(forward.allowed);
    assert_eq!(forward.registry_version, Some(2));

    let stale = repo
        .verify_version_locked(doc_id, 1, false)
        .await
        .expect("guard");
    assert!(!stale.allowed);
    assert_eq!(stale.registry_version, Some(2));

    let rollback = repo
        .verify_version_locked(doc_id, 1, true)
        .await
        .expect("guard");
    assert!(rollback.allowed);

    assert_eq!(
        repo.verify_version_locked(doc_id, 0, false)
            .await
            .expect_err("zero version")
            .code,
        TriageErrorCode::InvalidArgument
    );
    assert_eq!(
        repo.verify_version_locked("  ", 1, false)
            .await
            .expect_err("blank doc_id")
            .code,
        TriageErrorCode::InvalidArgument
    );

    repo.promote_version(&promotion(doc_id, 3))
        .await
        .expect("promote");
    let stored = repo.get(doc_id).await.expect("get").expect("present");
    assert_eq!(stored.active_version, 3);
    assert_eq!(stored.latest_ingested_version, 3);
    assert_eq!(stored.chunk_count, 15);

    let mut no_acl = promotion(doc_id, 4);
    no_acl.role_acl = Vec::new();
    assert_eq!(
        repo.promote_version(&no_acl)
            .await
            .expect_err("empty acl")
            .code,
        TriageErrorCode::InvalidArgument
    );

    assert!(repo.archive(doc_id, Utc::now()).await.expect("archive"));
    assert!(!repo
        .archive(doc_id, Utc::now())
        .await
        .expect("archive twice"));

    let visible = repo
        .list(&DocumentFilter::default(), 10, None)
        .await
        .expect("list");
    assert!(
        visible.items.is_empty(),
        "archived documents are hidden by default"
    );
    let all = repo
        .list(
            &DocumentFilter {
                include_archived: true,
                ..DocumentFilter::default()
            },
            10,
            None,
        )
        .await
        .expect("list");
    assert_eq!(all.items.len(), 1);
}

fn asset(asset_id: &str, seed: u8) -> AssetUpsert {
    AssetUpsert {
        asset_id: asset_id.to_string(),
        doc_id: "ebis-sop-https-docx-abc123".to_string(),
        doc_version: 2,
        storage_uri: "local://ebis-sop-https-docx-abc123/v2/step1.png".to_string(),
        mime_type: "image/png".to_string(),
        content_sha256: sha(seed),
        caption: "halaman konfigurasi HTTPS".to_string(),
        section_heading: "Konfigurasi HTTPS".to_string(),
        section_path: vec!["Konfigurasi".to_string()],
    }
}

#[tokio::test]
async fn asset_review_gate_rules() {
    let repo = InMemoryAssetRepository::new();
    let admin = Uuid::new_v4();
    let seed = asset("ebis-sop-https-docx-abc123:v2:img0", 0x10);
    repo.upsert_many(std::slice::from_ref(&seed))
        .await
        .expect("upsert");

    let stored = repo
        .get(&seed.asset_id)
        .await
        .expect("get")
        .expect("present");
    assert_eq!(stored.review_status, AssetReviewStatus::PendingReview);
    assert_eq!(stored.content_sha256, seed.content_sha256);
    assert!(repo
        .approved_ids(&seed.doc_id, 2, &["user_kantor".to_string()])
        .await
        .expect("approved ids")
        .is_empty());

    assert!(matches!(
        repo.decide_review(&seed.asset_id, ReviewDecision::Approve, admin, Utc::now())
            .await
            .expect("approve"),
        ReviewOutcome::Applied(_)
    ));
    assert_eq!(
        repo.decide_review(&seed.asset_id, ReviewDecision::Approve, admin, Utc::now())
            .await
            .expect("approve again"),
        ReviewOutcome::Unchanged
    );
    assert_eq!(
        repo.decide_review(&seed.asset_id, ReviewDecision::Reject, admin, Utc::now())
            .await
            .expect("conflicting decision"),
        ReviewOutcome::Conflict
    );
    assert_eq!(
        repo.approved_ids(&seed.doc_id, 2, &["user_kantor".to_string()])
            .await
            .expect("approved ids")
            .len(),
        1
    );
    assert!(repo
        .approved_ids(&seed.doc_id, 2, &[])
        .await
        .expect("no roles")
        .is_empty());
    assert_eq!(
        repo.decide_review("missing", ReviewDecision::Approve, admin, Utc::now())
            .await
            .expect_err("unknown asset")
            .code,
        TriageErrorCode::AssetNotFound
    );

    // Identical (storage_uri, mime_type, content_sha256) keeps the approval.
    repo.upsert_many(std::slice::from_ref(&seed))
        .await
        .expect("re-upsert");
    assert_eq!(
        repo.get(&seed.asset_id)
            .await
            .expect("get")
            .expect("present")
            .review_status,
        AssetReviewStatus::Approved
    );

    // A changed payload digest returns the asset to pending review.
    let mut changed = seed.clone();
    changed.content_sha256 = sha(0x11);
    repo.upsert_many(&[changed]).await.expect("changed upsert");
    let reset = repo
        .get(&seed.asset_id)
        .await
        .expect("get")
        .expect("present");
    assert_eq!(reset.review_status, AssetReviewStatus::PendingReview);
    assert_eq!(reset.reviewed_by, None);

    let listed = repo
        .list(
            &AssetFilter {
                review_status: Some(AssetReviewStatus::PendingReview),
                doc_id: None,
                ..Default::default()
            },
            10,
            None,
        )
        .await
        .expect("list");
    assert_eq!(listed.items.len(), 1);
    assert_eq!(listed.items[0].content_sha256, sha(0x11));
}

#[tokio::test]
async fn asset_upsert_validation() {
    let repo = InMemoryAssetRepository::new();
    for (mime_type, content_sha256) in [
        ("image/gif".to_string(), sha(0x20)),
        ("image/png".to_string(), "deadbeef".to_string()),
        ("image/png".to_string(), sha(0xab).to_uppercase()),
    ] {
        let mut candidate = asset("asset-1", 0x20);
        candidate.mime_type = mime_type;
        candidate.content_sha256 = content_sha256;
        assert_eq!(
            repo.upsert_many(&[candidate])
                .await
                .expect_err("invalid asset")
                .code,
            TriageErrorCode::InvalidArgument
        );
    }

    let mut blank = asset("  ", 0x20);
    blank.asset_id = "  ".to_string();
    assert_eq!(
        repo.upsert_many(&[blank]).await.expect_err("blank id").code,
        TriageErrorCode::InvalidArgument
    );
}

#[tokio::test]
async fn database_connect_validates_arguments_before_touching_the_network() {
    for (url, max_connections) in [
        ("", 8),
        ("mysql://localhost/db", 8),
        ("postgres://127.0.0.1/db", 0),
        ("postgres://127.0.0.1/db", 65),
    ] {
        let error = Database::connect(url, max_connections, 1_000)
            .await
            .expect_err("invalid arguments must be rejected offline");
        assert_eq!(
            error.code,
            TriageErrorCode::ConfigInvalid,
            "{url}/{max_connections}"
        );
    }
}

#[test]
fn database_error_mapping_covers_every_sqlx_shape() {
    let row_not_found = map_db_error("load", sqlx::Error::RowNotFound);
    assert_eq!(row_not_found.code, TriageErrorCode::Internal);
    let pool_timeout = map_db_error("load", sqlx::Error::PoolTimedOut);
    assert_eq!(pool_timeout.code, TriageErrorCode::DependencyUnavailable);
    let pool_closed = map_db_error("load", sqlx::Error::PoolClosed);
    assert_eq!(pool_closed.code, TriageErrorCode::DependencyUnavailable);
    let io = map_db_error("load", sqlx::Error::Io(std::io::Error::other("boom")));
    assert_eq!(io.code, TriageErrorCode::DependencyUnavailable);
    assert!(!is_unique_violation(&sqlx::Error::RowNotFound, "any"));
}

#[test]
fn registry_conversion_helpers_round_trip() {
    for segment in [
        SopSegment::Ebis,
        SopSegment::Retail,
        SopSegment::Wibs,
        SopSegment::General,
    ] {
        assert_eq!(
            parse_segment(segment_to_str(segment)).expect("segment"),
            segment
        );
    }
    for source_type in [SourceType::Sop, SourceType::DomainPack] {
        assert_eq!(
            parse_source_type(source_type_to_str(source_type)).expect("source type"),
            source_type
        );
    }
    for status in [
        AssetReviewStatus::PendingReview,
        AssetReviewStatus::Approved,
        AssetReviewStatus::Rejected,
    ] {
        assert_eq!(
            parse_review_status(review_status_to_str(status)).expect("review status"),
            status
        );
    }
    assert_eq!(
        parse_segment("UNKNOWN").expect_err("unknown segment").code,
        TriageErrorCode::Internal
    );
    assert_eq!(
        parse_source_type("unknown")
            .expect_err("unknown source type")
            .code,
        TriageErrorCode::Internal
    );
    assert_eq!(
        parse_review_status("unknown")
            .expect_err("unknown review status")
            .code,
        TriageErrorCode::Internal
    );
}

#[tokio::test]
async fn document_listing_filters_and_pagination() {
    let repo = InMemoryDocumentRepository::new();
    let mut ebis = document("ebis-doc-1");
    ebis.segment = SopSegment::Ebis;
    ebis.source_type = SourceType::Sop;
    let mut retail = document("retail-doc-2");
    retail.segment = SopSegment::Retail;
    retail.source_type = SourceType::DomainPack;
    retail.source_filename = "kamus NCX.yaml".to_string();
    retail.updated_at = Utc::now() - Duration::seconds(10);
    repo.seed(ebis).await;
    repo.seed(retail).await;

    let page = repo
        .list(&DocumentFilter::default(), 1, None)
        .await
        .expect("first page");
    assert_eq!(page.items.len(), 1);
    let cursor = PageCursor::decode(page.next_cursor.as_deref().expect("cursor")).expect("decode");
    let second = repo
        .list(&DocumentFilter::default(), 1, Some(cursor))
        .await
        .expect("second page");
    assert_eq!(second.items.len(), 1);
    assert_ne!(page.items[0].doc_id, second.items[0].doc_id);

    let by_segment = repo
        .list(
            &DocumentFilter {
                segment: Some(SopSegment::Retail),
                ..DocumentFilter::default()
            },
            10,
            None,
        )
        .await
        .expect("segment filter");
    assert_eq!(by_segment.items.len(), 1);
    assert_eq!(by_segment.items[0].doc_id, "retail-doc-2");

    let by_source = repo
        .list(
            &DocumentFilter {
                source_type: Some(SourceType::DomainPack),
                ..DocumentFilter::default()
            },
            10,
            None,
        )
        .await
        .expect("source filter");
    assert_eq!(by_source.items.len(), 1);

    let by_query = repo
        .list(
            &DocumentFilter {
                query: Some("kamus".to_string()),
                ..DocumentFilter::default()
            },
            10,
            None,
        )
        .await
        .expect("query filter");
    assert_eq!(by_query.items.len(), 1);
    assert_eq!(by_query.items[0].doc_id, "retail-doc-2");
}

#[tokio::test]
async fn asset_listing_paginates_and_filters() {
    let repo = InMemoryAssetRepository::new();
    let admin = Uuid::new_v4();
    let mut upserts = Vec::new();
    for index in 0..3u8 {
        let mut candidate = asset(&format!("asset-{index}"), 0x30 + index);
        candidate.doc_version = 2;
        upserts.push(candidate);
    }
    repo.upsert_many(&upserts).await.expect("upsert");
    assert!(matches!(
        repo.decide_review("asset-0", ReviewDecision::Approve, admin, Utc::now())
            .await
            .expect("approve"),
        ReviewOutcome::Applied(_)
    ));

    let approved = repo
        .list(
            &AssetFilter {
                review_status: Some(AssetReviewStatus::Approved),
                doc_id: Some("ebis-sop-https-docx-abc123".to_string()),
                ..Default::default()
            },
            10,
            None,
        )
        .await
        .expect("list");
    assert_eq!(approved.items.len(), 1);
    assert_eq!(approved.items[0].asset_id, "asset-0");

    let page = repo
        .list(&AssetFilter::default(), 2, None)
        .await
        .expect("page");
    assert_eq!(page.items.len(), 2);
    let cursor = PageCursor::decode(page.next_cursor.as_deref().expect("cursor")).expect("decode");
    let rest = repo
        .list(&AssetFilter::default(), 2, Some(cursor))
        .await
        .expect("page 2");
    assert_eq!(rest.items.len(), 1);
    assert!(rest.next_cursor.is_none());
}

#[tokio::test]
async fn session_rejects_too_many_messages_in_one_turn() {
    let repo = InMemorySessionRepository::new();
    let user_id = Uuid::new_v4();
    let session_id = Uuid::new_v4();
    repo.create(&NewSession {
        session_id,
        user_id,
        segment: None,
        created_at: Utc::now(),
    })
    .await
    .expect("create");

    let mut messages = vec![new_message(session_id, 0, "user")];
    for _ in 0..8 {
        messages.push(new_message(session_id, 0, "assistant"));
    }
    assert_eq!(
        repo.apply_turn(session_id, &advance("ANALYZE", 1), &messages)
            .await
            .expect_err("message cap")
            .code,
        TriageErrorCode::InvalidArgument
    );
}

#[tokio::test]
async fn session_cursor_requires_a_uuid_id() {
    let repo = InMemorySessionRepository::new();
    let user_id = Uuid::new_v4();
    repo.create(&NewSession {
        session_id: Uuid::new_v4(),
        user_id,
        segment: None,
        created_at: Utc::now(),
    })
    .await
    .expect("create");

    let bogus = PageCursor {
        timestamp_micros: Utc::now().timestamp_micros(),
        id: "not-a-uuid".to_string(),
    };
    let error = repo
        .list_for_user(user_id, false, 5, Some(bogus))
        .await
        .expect_err("bad cursor must be rejected");
    assert_eq!(error.code, TriageErrorCode::InvalidArgument);
}

#[tokio::test]
async fn duplicate_user_rows_in_one_slice_are_rejected() {
    let repo = InMemorySessionRepository::new();
    let user_id = Uuid::new_v4();
    let session_id = Uuid::new_v4();
    repo.create(&NewSession {
        session_id,
        user_id,
        segment: None,
        created_at: Utc::now(),
    })
    .await
    .expect("create");

    let messages = vec![
        new_message(session_id, 0, "user"),
        new_message(session_id, 0, "user"),
    ];
    let error = repo
        .apply_turn(session_id, &advance("ANALYZE", 1), &messages)
        .await
        .expect_err("two user rows for one turn must conflict");
    assert_eq!(error.code, TriageErrorCode::StageConflict);
}

#[tokio::test]
async fn close_and_archive_unknown_ids_are_no_ops() {
    let sessions = InMemorySessionRepository::new();
    assert!(!sessions
        .close(Uuid::new_v4(), Utc::now())
        .await
        .expect("unknown session close"));

    let documents = InMemoryDocumentRepository::new();
    assert!(!documents
        .archive("missing-doc", Utc::now())
        .await
        .expect("unknown document archive"));
}

#[tokio::test]
async fn stale_promotion_is_rejected_and_reingest_unarchives() {
    let repo = InMemoryDocumentRepository::new();
    let doc_id = "ebis-doc-stale";
    repo.promote_version(&promotion(doc_id, 3))
        .await
        .expect("promote v3");

    let error = repo
        .promote_version(&promotion(doc_id, 1))
        .await
        .expect_err("stale promotion must be rejected under the lock");
    assert_eq!(error.code, TriageErrorCode::StaleVersionRejected);

    let mut rollback = promotion(doc_id, 1);
    rollback.allow_rollback = true;
    repo.promote_version(&rollback)
        .await
        .expect("explicit rollback is allowed");
    assert_eq!(
        repo.get(doc_id)
            .await
            .expect("get")
            .expect("present")
            .active_version,
        1
    );

    assert!(repo.archive(doc_id, Utc::now()).await.expect("archive"));
    repo.promote_version(&promotion(doc_id, 2))
        .await
        .expect("re-ingest");
    let stored = repo.get(doc_id).await.expect("get").expect("present");
    assert_eq!(stored.active_version, 2);
    assert!(
        !stored.is_archived,
        "a re-ingested document must be visible again"
    );
}

/// Regression (AGY I6): messages that share a turn and a timestamp must still come back in
/// the deterministic role order user -> tool -> assistant.
#[tokio::test]
async fn list_messages_uses_a_deterministic_role_tie_breaker() {
    let repo = InMemorySessionRepository::new();
    let session_id = Uuid::new_v4();
    repo.create(&NewSession {
        session_id,
        user_id: Uuid::new_v4(),
        segment: None,
        created_at: Utc::now(),
    })
    .await
    .expect("create");

    let messages = vec![
        new_message(session_id, 0, "assistant"),
        new_message(session_id, 0, "tool"),
        new_message(session_id, 0, "user"),
    ];
    repo.apply_turn(session_id, &advance("ANALYZE", 1), &messages)
        .await
        .expect("seed turn");

    let listed = repo.list_messages(session_id, None).await.expect("list");
    let roles: Vec<&str> = listed.iter().map(|message| message.role.as_str()).collect();
    assert_eq!(roles, vec!["user", "tool", "assistant"]);
}

#[tokio::test]
async fn rejection_is_applied_without_an_approval_receipt() {
    let repo = InMemoryAssetRepository::new();
    let row = asset("reject", 5);
    repo.upsert_many(&[row]).await.expect("seed");
    let reviewed_at = Utc::now();
    assert_eq!(
        repo.decide_review(
            "reject",
            ReviewDecision::Reject,
            Uuid::new_v4(),
            reviewed_at
        )
        .await
        .expect("reject"),
        ReviewOutcome::AppliedRejected { reviewed_at }
    );
    let stored = repo.get("reject").await.unwrap().unwrap();
    assert_eq!(stored.reviewed_at, Some(reviewed_at));
}

#[tokio::test]
async fn in_memory_latest_analysis_message_matches_legacy_scan_across_all_edge_cases() {
    let repo = InMemorySessionRepository::new();
    latest_analysis_parity::assert_latest_analysis_parity(&repo, Uuid::new_v4()).await;
}

#[path = "support/temporal_episode.rs"]
mod temporal_episode;

#[tokio::test]
async fn f6_in_memory_temporal_memory_validates_active_version_atomically_inside_record_episode() {
    use temporal_episode::episode;
    use triage_engine::memory::{
        EpisodeKind::{IncidentSummary, SopArchive, SopRevision},
        InMemoryTemporalMemoryRepository, TemporalMemoryRepository,
    };
    let repo = InMemoryTemporalMemoryRepository::new();
    let record = |input| repo.record_episode(input);
    assert_eq!(
        record(episode(IncidentSummary, 1))
            .await
            .unwrap()
            .created_edges,
        0
    );
    let first = episode(SopRevision, 1);
    record(first.clone()).await.unwrap();
    let late = episode(IncidentSummary, 1);
    assert_eq!(repo.active_doc_version("race").await.unwrap(), Some(1));
    record(episode(IncidentSummary, 1)).await.unwrap();
    // Simulate a promotion between the service pre-check and record_episode.
    assert_eq!(
        record(episode(SopRevision, 2))
            .await
            .unwrap()
            .invalidated_edges,
        2
    );
    assert_eq!(record(late).await.unwrap().created_edges, 0);
    let mut mixed = episode(IncidentSummary, 2);
    mixed.edges.extend(episode(IncidentSummary, 1).edges);
    assert_eq!(record(mixed).await.unwrap().created_edges, 1);
    let refresh = episode(SopRevision, 2);
    assert_eq!(record(refresh.clone()).await.unwrap().invalidated_edges, 1);
    assert_eq!(record(refresh).await.unwrap().invalidated_edges, 0);
    assert_eq!(repo.health_counts().await.unwrap().active_edges, 2);
    let (revision, incident) = tokio::join!(record(first), record(episode(IncidentSummary, 2)));
    revision.unwrap();
    incident.unwrap();
    assert_eq!(repo.active_doc_version("race").await.unwrap(), Some(1));
    assert_eq!(repo.health_counts().await.unwrap().active_edges, 1);
    record(episode(IncidentSummary, 1)).await.unwrap();
    assert_eq!(
        record(episode(SopArchive, 1))
            .await
            .unwrap()
            .invalidated_edges,
        2
    );
    assert_eq!(
        record(episode(IncidentSummary, 1))
            .await
            .unwrap()
            .created_edges,
        0
    );
    assert_eq!(repo.active_doc_version("race").await.unwrap(), None);
}
