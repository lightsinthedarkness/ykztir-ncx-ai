use std::num::NonZeroU32;
use std::sync::Arc;

use chrono::Utc;
use uuid::Uuid;

use sop_core::SopSegment;
use sop_memory_rag::{MatchStatus, RetrievedChunk, SimilarDocCandidate};

use triage_engine::db::repositories::assets::{
    AssetRepository, AssetUpsert, InMemoryAssetRepository, ReviewDecision,
};
use triage_engine::db::repositories::gaps::InMemoryGapRepository;
use triage_engine::error::TriageErrorCode;
use triage_engine::retrieval::{RetrievalService, StaticRetriever, TurnQuery};
use triage_engine::{Principal, Role};

fn chunk(doc_id: &str, asset_ids: Vec<&str>) -> RetrievedChunk {
    RetrievedChunk {
        chunk_id: format!("{doc_id}-c0"),
        chunk_index: 0,
        doc_id: doc_id.to_string(),
        source_filename: "SOP HTTPS.docx".to_string(),
        segment: SopSegment::Ebis,
        source_type: sop_core::SourceType::Sop,
        doc_version: NonZeroU32::new(2).expect("non-zero"),
        is_active: true,
        valid_from: Utc::now(),
        valid_until: None,
        section_path: vec!["Konfigurasi".to_string()],
        section_heading: "Konfigurasi".to_string(),
        content: "Langkah konfigurasi HTTPS.".to_string(),
        content_sha256: "a".repeat(64),
        has_code_or_cli: false,
        asset_ids: asset_ids.into_iter().map(str::to_string).collect(),
        asset_captions: Vec::new(),
        score: 0.9,
        score_kind: sop_memory_rag::ScoreKind::Rrf,
    }
}

fn asset(doc_id: &str, asset_id: &str) -> AssetUpsert {
    AssetUpsert {
        asset_id: asset_id.to_string(),
        doc_id: doc_id.to_string(),
        doc_version: 2,
        storage_uri: format!("local://{doc_id}/v2/step.png"),
        mime_type: "image/png".to_string(),
        content_sha256: "b".repeat(64),
        caption: "konfigurasi".to_string(),
        section_heading: "Konfigurasi".to_string(),
        section_path: vec!["Konfigurasi".to_string()],
    }
}

struct Fixture {
    service: RetrievalService,
    assets: Arc<InMemoryAssetRepository>,
    gaps: Arc<InMemoryGapRepository>,
    engineer: Principal,
    admin: Principal,
}

fn fixture(hits: Vec<RetrievedChunk>) -> Fixture {
    let assets = Arc::new(InMemoryAssetRepository::new());
    let gaps = Arc::new(InMemoryGapRepository::new());
    let service = RetrievalService::new(
        Arc::new(StaticRetriever::with_hits(hits)),
        assets.clone(),
        gaps.clone(),
    );
    Fixture {
        service,
        assets,
        gaps,
        engineer: Principal::new(
            Uuid::new_v4(),
            "engineer.ebis",
            Role::UserKantor,
            Uuid::new_v4(),
        ),
        admin: Principal::new(Uuid::new_v4(), "admin.sop", Role::AdminSop, Uuid::new_v4()),
    }
}

fn query<'a>(principal: &'a Principal, text: &'a str) -> TurnQuery<'a> {
    TurnQuery {
        principal,
        query: text,
        segment: Some(SopSegment::Ebis),
        include_inactive: false,
        top_k: 5,
        session_id: Some(Uuid::new_v4()),
        now: Utc::now(),
    }
}

#[tokio::test]
async fn include_inactive_is_reserved_for_admins() {
    let fixture = fixture(vec![chunk("ebis-doc", Vec::new())]);
    let mut request = query(&fixture.engineer, "HTTPS Ebis error");
    request.include_inactive = true;
    let error = fixture
        .service
        .for_turn(request)
        .await
        .expect_err("engineer must not see inactive versions");
    assert_eq!(error.code, TriageErrorCode::Forbidden);

    let mut admin_request = query(&fixture.admin, "HTTPS Ebis error");
    admin_request.include_inactive = true;
    assert!(fixture.service.for_turn(admin_request).await.is_ok());
}

#[tokio::test]
async fn empty_queries_are_rejected_before_the_retriever() {
    let fixture = fixture(vec![chunk("ebis-doc", Vec::new())]);
    let error = fixture
        .service
        .for_turn(query(&fixture.engineer, "   "))
        .await
        .expect_err("blank query");
    assert_eq!(error.code, TriageErrorCode::InvalidArgument);
}

#[tokio::test]
async fn citations_keep_only_approved_assets() {
    let fixture = fixture(vec![chunk(
        "ebis-doc",
        vec!["ebis-doc:v2:img0", "ebis-doc:v2:img1"],
    )]);
    fixture
        .assets
        .upsert_many(&[
            asset("ebis-doc", "ebis-doc:v2:img0"),
            asset("ebis-doc", "ebis-doc:v2:img1"),
        ])
        .await
        .expect("upsert");
    fixture
        .assets
        .decide_review(
            "ebis-doc:v2:img0",
            ReviewDecision::Approve,
            Uuid::new_v4(),
            Utc::now(),
        )
        .await
        .expect("approve");

    let result = fixture
        .service
        .for_turn(query(&fixture.engineer, "HTTPS Ebis error"))
        .await
        .expect("retrieval");
    assert_eq!(result.status, MatchStatus::Matched);
    assert_eq!(result.citations.len(), 1);
    assert_eq!(
        result.citations[0].asset_ids,
        vec!["ebis-doc:v2:img0".to_string()],
        "pending assets never reach a citation"
    );
    assert!(result.recorded_gap.is_none());
}

#[tokio::test]
async fn pending_assets_are_filtered_out_but_the_citation_survives() {
    let fixture = fixture(vec![chunk("ebis-doc", vec!["ebis-doc:v2:img0"])]);
    fixture
        .assets
        .upsert_many(&[asset("ebis-doc", "ebis-doc:v2:img0")])
        .await
        .expect("upsert");

    let result = fixture
        .service
        .for_turn(query(&fixture.engineer, "HTTPS Ebis error"))
        .await
        .expect("retrieval");
    // The SOP text itself is still valid evidence; only the unreviewed screenshot is dropped.
    assert_eq!(result.status, MatchStatus::Matched);
    assert_eq!(result.citations.len(), 1);
    assert!(result.citations[0].asset_ids.is_empty());
    assert!(result.recorded_gap.is_none());
}

#[tokio::test]
async fn no_sop_match_records_one_gap_and_returns_its_proof() {
    let fixture = fixture(Vec::new());
    let first = fixture
        .service
        .for_turn(query(&fixture.engineer, "cara reset password SAP"))
        .await
        .expect("retrieval");
    let first_gap = first.recorded_gap.clone().expect("gap");
    assert_eq!(first_gap.segment, SopSegment::Ebis);
    assert_eq!(first_gap.occurrence_count, 1);
    assert_eq!(fixture.gaps.all().await.len(), 1, "one row per query hash");

    // A repeat of the same query raises the counter, it does not create a second row.
    let second = fixture
        .service
        .for_turn(query(&fixture.engineer, "cara reset password SAP"))
        .await
        .expect("retrieval");
    let second_gap = second.recorded_gap.expect("gap");
    assert_eq!(second_gap.gap_id, first_gap.gap_id);
    assert_eq!(second_gap.occurrence_count, 2);
    assert_eq!(fixture.gaps.all().await.len(), 1);
}

#[tokio::test]
async fn similar_documents_requires_admin_and_scrubs_the_title() {
    let similar = vec![SimilarDocCandidate {
        doc_id: "ebis-old".to_string(),
        source_filename: "SOP lama.docx".to_string(),
        segment: SopSegment::Ebis,
        doc_version: NonZeroU32::new(1).expect("non-zero"),
        valid_from: Utc::now(),
        score: 0.8,
    }];
    let assets = Arc::new(InMemoryAssetRepository::new());
    let gaps = Arc::new(InMemoryGapRepository::new());
    let service = RetrievalService::new(
        Arc::new(StaticRetriever::with_similar(similar)),
        assets,
        gaps,
    );
    let engineer = Principal::new(Uuid::new_v4(), "engineer", Role::UserKantor, Uuid::new_v4());
    let admin = Principal::new(Uuid::new_v4(), "admin", Role::AdminSop, Uuid::new_v4());

    let error = service
        .similar_documents(&engineer, "HTTPS Ebis", None, 5)
        .await
        .expect_err("engineer must not search similar docs");
    assert_eq!(error.code, TriageErrorCode::Forbidden);

    let found = service
        .similar_documents(&admin, "  HTTPS Ebis  ", None, 5)
        .await
        .expect("admin search");
    assert_eq!(found.len(), 1);

    let error = service
        .similar_documents(&admin, "   ", None, 5)
        .await
        .expect_err("blank title");
    assert_eq!(error.code, TriageErrorCode::InvalidArgument);
}
