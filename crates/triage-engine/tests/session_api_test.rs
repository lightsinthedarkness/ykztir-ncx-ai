use std::num::NonZeroU32;
use std::sync::Arc;

use chrono::Utc;
use uuid::Uuid;

use sop_core::{SopSegment, SourceType};
use std::sync::Mutex;

use sop_memory_rag::{
    MatchStatus, RetrievedChunk, ScoreKind, SearchRequest, SearchResponse, SimilarDocCandidate,
    SopMemoryError, SopRetriever,
};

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
        source_span: None,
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

async fn linked_assets(id: &str, version: i32) -> Arc<InMemoryAssetRepository> {
    use triage_engine::{DocumentPromotion, DocumentRepository, InMemoryDocumentRepository};
    let documents = Arc::new(InMemoryDocumentRepository::new());
    documents
        .promote_version(&DocumentPromotion {
            doc_id: id.into(),
            source_filename: "fixture.docx".into(),
            segment: SopSegment::Ebis,
            source_type: SourceType::Sop,
            role_acl: vec!["user_kantor".into(), "admin_sop".into()],
            new_version: version,
            allow_rollback: false,
            valid_from: Utc::now(),
            chunk_count: 1,
            updated_at: Utc::now(),
        })
        .await
        .unwrap();
    Arc::new(InMemoryAssetRepository::with_documents(documents))
}

async fn fixture(hits: Vec<RetrievedChunk>) -> Fixture {
    let assets = linked_assets("ebis-doc", 2).await;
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
        source_type: None,
        include_inactive: false,
        top_k: 5,
        session_id: Some(Uuid::new_v4()),
        now: Utc::now(),
    }
}

#[tokio::test]
async fn include_inactive_is_reserved_for_admins() {
    let fixture = fixture(vec![chunk("ebis-doc", Vec::new())]).await;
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
    let fixture = fixture(vec![chunk("ebis-doc", Vec::new())]).await;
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
    )])
    .await;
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
    let fixture = fixture(vec![chunk("ebis-doc", vec!["ebis-doc:v2:img0"])]).await;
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
    let fixture = fixture(Vec::new()).await;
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
    let assets = linked_assets("ebis-doc", 2).await;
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

/// Wraps StaticRetriever and records exactly what reached Module #2.
#[derive(Debug, Default)]
struct SpyRetriever {
    hits: Vec<RetrievedChunk>,
    requests: Mutex<Vec<SearchRequest>>,
    similar_titles: Mutex<Vec<String>>,
    expanded_calls: std::sync::atomic::AtomicUsize,
}

impl SpyRetriever {
    fn with_hits(hits: Vec<RetrievedChunk>) -> Self {
        Self {
            hits,
            ..Self::default()
        }
    }

    fn requests(&self) -> Vec<SearchRequest> {
        self.requests.lock().expect("requests").clone()
    }

    fn similar_titles(&self) -> Vec<String> {
        self.similar_titles.lock().expect("titles").clone()
    }

    fn expanded_calls(&self) -> usize {
        self.expanded_calls
            .load(std::sync::atomic::Ordering::SeqCst)
    }
}

#[async_trait::async_trait]
impl SopRetriever for SpyRetriever {
    async fn search(&self, request: SearchRequest) -> Result<SearchResponse, SopMemoryError> {
        self.requests.lock().expect("requests").push(request);
        if self.hits.is_empty() {
            return Ok(SearchResponse {
                status: MatchStatus::NoSopMatch,
                hits: Vec::new(),
                timings: Default::default(),
            });
        }
        Ok(SearchResponse {
            status: MatchStatus::Matched,
            hits: self.hits.clone(),
            timings: Default::default(),
        })
    }

    async fn search_expanded(
        &self,
        request: SearchRequest,
    ) -> Result<SearchResponse, SopMemoryError> {
        self.expanded_calls
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        self.search(request).await
    }

    async fn find_similar_active_documents(
        &self,
        _caller_role: &str,
        title_text: &str,
        _segment: Option<SopSegment>,
        limit: usize,
    ) -> Result<Vec<SimilarDocCandidate>, SopMemoryError> {
        self.similar_titles
            .lock()
            .expect("titles")
            .push(title_text.to_string());
        let _ = limit;
        Ok(Vec::new())
    }
}

#[tokio::test]
async fn the_retriever_receives_the_jwt_role_and_scrubbed_text() {
    let spy = Arc::new(SpyRetriever::with_hits(vec![chunk("ebis-doc", Vec::new())]));
    let assets = linked_assets("ebis-doc", 2).await;
    let gaps = Arc::new(InMemoryGapRepository::new());
    let service = RetrievalService::new(spy.clone(), assets, gaps.clone());
    let engineer = Principal::new(
        Uuid::new_v4(),
        "engineer.ebis",
        Role::UserKantor,
        Uuid::new_v4(),
    );

    service
        .for_turn(query(
            &engineer,
            "login gagal dengan password=sup3rsecret sekarang",
        ))
        .await
        .expect("retrieval");
    let requests = spy.requests();
    assert_eq!(requests.len(), 1);
    assert_eq!(
        requests[0].caller_role, "user_kantor",
        "role comes from the principal"
    );
    assert!(
        requests[0].query.contains("REDACTED"),
        "{}",
        requests[0].query
    );
    assert!(
        !requests[0].query.contains("sup3rsecret"),
        "{}",
        requests[0].query
    );

    // The same scrubbed text is what gets persisted as the SOP-gap row.
    let spy_empty = Arc::new(SpyRetriever::default());
    let gaps_two = Arc::new(InMemoryGapRepository::new());
    let service_two = RetrievalService::new(
        spy_empty,
        linked_assets("ebis-doc", 2).await,
        gaps_two.clone(),
    );
    service_two
        .for_turn(query(&engineer, "cara reset password=sup3rsecret"))
        .await
        .expect("retrieval");
    let stored = gaps_two.all().await;
    assert_eq!(stored.len(), 1);
    assert!(
        !stored[0].query_text.contains("sup3rsecret"),
        "{}",
        stored[0].query_text
    );
    assert!(
        stored[0].query_text.contains("REDACTED"),
        "{}",
        stored[0].query_text
    );
}

#[tokio::test]
async fn similar_titles_are_scrubbed_before_reaching_the_retriever() {
    let spy = Arc::new(SpyRetriever::default());
    let service = RetrievalService::new(
        spy.clone(),
        linked_assets("ebis-doc", 2).await,
        Arc::new(InMemoryGapRepository::new()),
    );
    let admin = Principal::new(Uuid::new_v4(), "admin.sop", Role::AdminSop, Uuid::new_v4());
    service
        .similar_documents(&admin, "SOP HTTPS password=sup3rsecret", None, 5)
        .await
        .expect("similar");
    let titles = spy.similar_titles();
    assert_eq!(titles.len(), 1);
    assert!(!titles[0].contains("sup3rsecret"), "{}", titles[0]);
    assert!(titles[0].contains("REDACTED"), "{}", titles[0]);
}

#[tokio::test]
async fn h10_unapproved_asset_placeholder_chunk_is_excluded_and_m3_expansion_wires_search_expanded()
{
    let placeholder_hit = RetrievedChunk {
        chunk_id: "img-only:v1:0".to_string(),
        chunk_index: 0,
        doc_id: "img-only".to_string(),
        source_filename: "diagram.pdf".to_string(),
        segment: SopSegment::Ebis,
        source_type: SourceType::Sop,
        doc_version: NonZeroU32::new(1).expect("nz"),
        is_active: true,
        valid_from: Utc::now(),
        valid_until: None,
        section_path: vec!["Diagram".to_string()],
        section_heading: "Diagram".to_string(),
        // Use the exact canonical placeholder emitted by chunker.rs (H10).
        content: sop_core::format_image_only_placeholder("Diagram"),
        content_sha256: "f".repeat(64),
        has_code_or_cli: false,
        asset_ids: vec!["pending-asset-1".to_string()],
        asset_captions: vec!["PENDING_SECRET_ID".to_string()],
        score: 0.9,
        score_kind: ScoreKind::Rrf,
        source_span: None,
    };
    let spy = Arc::new(SpyRetriever::with_hits(vec![placeholder_hit]));
    let assets = linked_assets("img-only", 1).await;
    let gaps = Arc::new(InMemoryGapRepository::new());
    let service = RetrievalService::new(spy.clone(), assets.clone(), gaps.clone())
        .with_expand_adjacent_chunks(true);
    let engineer = Principal::new(Uuid::new_v4(), "eng", Role::UserKantor, Uuid::new_v4());

    // 1. Pending asset: placeholder-only chunk is excluded -> NoSopMatch + gap recorded.
    let pending_outcome = service
        .for_turn(query(&engineer, "cek diagram"))
        .await
        .expect("pending retrieval");
    assert!(!pending_outcome.is_match());
    assert!(pending_outcome.citations.is_empty());
    assert!(pending_outcome.prompt_chunks.is_empty());
    assert_eq!(gaps.all().await.len(), 1);
    assert_eq!(
        spy.expanded_calls(),
        1,
        "with_expand_adjacent_chunks(true) must invoke search_expanded"
    );

    // 2. Rejected asset: still excluded -> NoSopMatch.
    let mut img_asset = asset("img-only", "pending-asset-1");
    img_asset.doc_version = 1;
    img_asset.caption = "PENDING_SECRET_ID".to_string();
    assets
        .upsert_many(std::slice::from_ref(&img_asset))
        .await
        .expect("upsert asset");
    assets
        .decide_review(
            "pending-asset-1",
            ReviewDecision::Reject,
            Uuid::new_v4(),
            Utc::now(),
        )
        .await
        .expect("reject asset");
    let rejected_outcome = service
        .for_turn(query(&engineer, "cek diagram"))
        .await
        .expect("rejected retrieval");
    assert!(!rejected_outcome.is_match());
    assert!(rejected_outcome.citations.is_empty());

    // 3. Approved asset: placeholder chunk with approved caption is now admitted!
    let approved_assets = linked_assets("img-only", 1).await;
    approved_assets
        .upsert_many(&[img_asset])
        .await
        .expect("upsert approved asset");
    approved_assets
        .decide_review(
            "pending-asset-1",
            ReviewDecision::Approve,
            Uuid::new_v4(),
            Utc::now(),
        )
        .await
        .expect("approve asset");
    let approved_service =
        RetrievalService::new(spy.clone(), approved_assets, gaps).with_expand_adjacent_chunks(true);
    let approved_outcome = approved_service
        .for_turn(query(&engineer, "cek diagram"))
        .await
        .expect("approved retrieval");
    assert!(approved_outcome.is_match());
    assert_eq!(approved_outcome.citations.len(), 1);
    assert!(approved_outcome.prompt_chunks[0]
        .content
        .contains("Approved Screenshot/OCR pending-asset-1"));
    assert_eq!(spy.expanded_calls(), 3);
}
