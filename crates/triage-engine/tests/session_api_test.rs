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

mod f7_session_http_tests {
    use super::*;
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use serde_json::{json, Value};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;
    use tower::ServiceExt;
    use triage_engine::agent::provider::{
        CompletionRequest, CompletionResponse, CompletionStream, TriageModelClient,
    };
    use triage_engine::agent::{GroundingVerifier, VerificationOutcome, VerificationRequest};
    use triage_engine::api::{router, ApiState};
    use triage_engine::auth::jwt::{JwtConfig, JwtSigner};
    use triage_engine::auth::middleware::AppState;
    use triage_engine::auth::password::Argon2Config;
    use triage_engine::auth::ratelimit::RateLimiter;
    use triage_engine::auth::{AuthService, AuthServiceConfig};
    use triage_engine::db::repositories::documents::{
        DocumentPromotion, DocumentRepository, InMemoryDocumentRepository,
    };
    use triage_engine::db::repositories::sessions::{
        InMemorySessionRepository, NewMessage, NewSession, SessionRepository, StageAdvance,
    };
    use triage_engine::db::InMemoryUserRepository;
    use triage_engine::{
        AgentLoopConfig, InMemoryAuditSink, InMemoryAuditStore, InMemoryRefreshTokenRepository,
        LockoutConfig, RateLimitConfig, TriageError, UserRecord,
    };

    const SECRET: &str = "f7-session-api-test-secret-0123456789";
    const DOC_ID: &str = "ebis-f7-doc";

    struct FixedModel {
        reply: String,
    }

    #[async_trait::async_trait]
    impl TriageModelClient for FixedModel {
        fn provider_id(&self) -> &'static str {
            "f7-fixed-model"
        }

        async fn complete(
            &self,
            _request: CompletionRequest,
        ) -> Result<CompletionResponse, TriageError> {
            Ok(CompletionResponse {
                provider_id: "f7-fixed-model".to_string(),
                content: self.reply.clone(),
                estimated_tokens: 8,
                usage: None,
                fallbacks: Vec::new(),
                timings: None,
            })
        }

        async fn complete_stream(
            &self,
            _request: CompletionRequest,
        ) -> Result<CompletionStream, TriageError> {
            let (sender, stream) = CompletionStream::channel("f7-fixed-model");
            let _ = sender.send(Ok(self.reply.clone())).await;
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
            "f7-delayed-model"
        }

        async fn complete(
            &self,
            _request: CompletionRequest,
        ) -> Result<CompletionResponse, TriageError> {
            tokio::time::sleep(Duration::from_millis(500)).await;
            Ok(CompletionResponse {
                provider_id: "f7-delayed-model".to_string(),
                content: "too late".to_string(),
                estimated_tokens: 4,
                usage: None,
                fallbacks: Vec::new(),
                timings: None,
            })
        }

        async fn complete_stream(
            &self,
            _request: CompletionRequest,
        ) -> Result<CompletionStream, TriageError> {
            let (sender, stream) = CompletionStream::channel("f7-delayed-model");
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

    struct ScriptedVerifier {
        grounded: bool,
        zero_db_blocked: bool,
        unverified_fallback: bool,
        calls: AtomicUsize,
    }

    #[async_trait::async_trait]
    impl GroundingVerifier for ScriptedVerifier {
        async fn verify(
            &self,
            req: &VerificationRequest,
            _remaining_turn_budget: Duration,
        ) -> VerificationOutcome {
            self.calls.fetch_add(1, Ordering::SeqCst);
            VerificationOutcome {
                final_reply: req.draft_reply.clone(),
                grounded: self.grounded,
                repaired: false,
                zero_db_blocked: self.zero_db_blocked,
                unverified_fallback: self.unverified_fallback,
                unsupported_count: usize::from(!self.grounded),
                duration_ms: 5,
                verifier_evidence: Vec::new(),
            }
        }
    }

    struct HttpHarness {
        app: axum::Router,
        sessions: Arc<InMemorySessionRepository>,
        user_id: Uuid,
        token: String,
        _root: tempfile::TempDir,
    }

    async fn build_harness(
        model: Option<Arc<dyn TriageModelClient>>,
        verifier: Option<Arc<dyn GroundingVerifier>>,
        turn_timeout_ms: u64,
    ) -> HttpHarness {
        let mut hit = chunk(DOC_ID, Vec::new());
        hit.chunk_id = "chunk-1".to_string();
        hit.content = "Langkah resmi: restart service gateway secara manual.".to_string();
        build_harness_with_hits(model, verifier, turn_timeout_ms, vec![hit]).await
    }

    async fn build_harness_with_hits(
        model: Option<Arc<dyn TriageModelClient>>,
        verifier: Option<Arc<dyn GroundingVerifier>>,
        turn_timeout_ms: u64,
        hits: Vec<RetrievedChunk>,
    ) -> HttpHarness {
        let user = UserRecord::new(
            Uuid::new_v4(),
            "f7.engineer",
            Argon2Config::fast().hash_password("F7-Pass-123").unwrap(),
            Role::UserKantor,
        );
        let users = Arc::new(InMemoryUserRepository::new(vec![user.clone()]));
        let jwt = Arc::new(
            JwtSigner::new(JwtConfig {
                secret: SECRET.to_string(),
                issuer: "ykztir-ncx-ai".to_string(),
                audience: "triage-api".to_string(),
                access_token_ttl_secs: 900,
            })
            .unwrap(),
        );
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
        let documents = Arc::new(InMemoryDocumentRepository::new());
        documents
            .promote_version(&DocumentPromotion {
                doc_id: DOC_ID.to_string(),
                source_filename: "SOP F7.docx".to_string(),
                segment: SopSegment::Ebis,
                source_type: SourceType::Sop,
                role_acl: vec!["user_kantor".to_string(), "admin_sop".to_string()],
                new_version: 2,
                allow_rollback: false,
                valid_from: Utc::now(),
                chunk_count: 1,
                updated_at: Utc::now(),
            })
            .await
            .unwrap();
        let assets = Arc::new(InMemoryAssetRepository::with_documents(documents.clone()));
        let gaps = Arc::new(InMemoryGapRepository::new());
        let sessions = Arc::new(InMemorySessionRepository::new());
        let root = tempfile::tempdir().unwrap();
        let mut state = ApiState::new(app_state, root.path().to_path_buf())
            .with_dependencies(documents, assets, gaps)
            .with_sessions(sessions.clone())
            .with_retrieval(
                Arc::new(StaticRetriever::with_hits(hits)),
                Arc::new(triage_engine::api::state::NoopVectorStore),
            )
            .with_auth_service(auth_service)
            .with_audit_store(Arc::new(InMemoryAuditStore::new()))
            .with_turn_timeout(Duration::from_millis(turn_timeout_ms))
            .with_agent_config(AgentLoopConfig::default());
        if let Some(m) = model {
            state = state.with_model(m);
        }
        if let Some(v) = verifier {
            state = state.with_grounding_verifier(v);
        }
        let (token, _) = jwt
            .issue_access_token(&user, Uuid::new_v4(), Utc::now())
            .unwrap();
        HttpHarness {
            app: router(state),
            sessions,
            user_id: user.user_id,
            token,
            _root: root,
        }
    }

    async fn send(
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
        panic!("missing done event in SSE:\n{sse}");
    }

    async fn seed_interview_session(h: &HttpHarness, session_id: Uuid) {
        let now = Utc::now();
        h.sessions
            .create(&NewSession {
                session_id,
                user_id: h.user_id,
                segment: Some(SopSegment::Ebis),
                created_at: now,
            })
            .await
            .unwrap();
    }

    async fn reload_last_assistant_citations(h: &HttpHarness, session_id: Uuid) -> Value {
        let (status, body) = send(
            &h.app,
            "GET",
            &format!("/api/v1/sessions/{session_id}"),
            &h.token,
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let json: Value = serde_json::from_str(&body).unwrap();
        let msgs = json["messages"].as_array().unwrap();
        msgs.iter()
            .rev()
            .find(|m| m["role"] == "assistant")
            .expect("assistant message")["citations"]
            .clone()
    }

    #[tokio::test]
    async fn f7_session_list_returns_scrubbed_bounded_title_and_symptom_preview() {
        let h = build_harness(None, None, 10_000).await;
        let base = Utc::now();

        // 1. Empty session: title and symptom_preview absent (omitted).
        let empty_id = Uuid::new_v4();
        h.sessions
            .create(&NewSession {
                session_id: empty_id,
                user_id: h.user_id,
                segment: Some(SopSegment::Ebis),
                created_at: base,
            })
            .await
            .unwrap();

        // 2. Message-only session with secret, newlines, and > 80 Unicode chars.
        let msg_id = Uuid::new_v4();
        h.sessions
            .create(&NewSession {
                session_id: msg_id,
                user_id: h.user_id,
                segment: Some(SopSegment::Ebis),
                created_at: base + chrono::Duration::seconds(1),
            })
            .await
            .unwrap();
        h.sessions
            .apply_turn(
                msg_id,
                &StageAdvance {
                    stage: "INTERVIEW".to_string(),
                    fast_path: false,
                    verdict_kind: None,
                    slots: json!({ "segment": "EBIS", "symptom": "   " }),
                    turn_count: 1,
                    hops: 0,
                    ambiguous_confirmations: 0,
                    updated_at: base + chrono::Duration::seconds(1),
                },
                &[NewMessage {
                    message_id: Uuid::new_v4(),
                    session_id: msg_id,
                    turn_index: 0,
                    role: "user".to_string(),
                    content: "Kendala\n   gateway   password=UltraSecretF7 panjang sekali untuk memastikan batas delapan puluh karakter Unicode berjalan rapi — terima kasih banyak".to_string(),
                    tool_name: None,
                    is_error: None,
                    citations: None,
                    created_at: base + chrono::Duration::seconds(1),
                }],
            )
            .await
            .unwrap();

        // 3. Slot-symptom session: slots.symptom overrides first user message.
        let slot_id = Uuid::new_v4();
        h.sessions
            .create(&NewSession {
                session_id: slot_id,
                user_id: h.user_id,
                segment: Some(SopSegment::Ebis),
                created_at: base + chrono::Duration::seconds(2),
            })
            .await
            .unwrap();
        h.sessions
            .apply_turn(
                slot_id,
                &StageAdvance {
                    stage: "CONFIRM".to_string(),
                    fast_path: false,
                    verdict_kind: None,
                    slots: json!({
                        "segment": "EBIS",
                        "symptom": "  Slot prioritas  api_key=SkSecretF799  "
                    }),
                    turn_count: 1,
                    hops: 0,
                    ambiguous_confirmations: 0,
                    updated_at: base + chrono::Duration::seconds(2),
                },
                &[NewMessage {
                    message_id: Uuid::new_v4(),
                    session_id: slot_id,
                    turn_index: 0,
                    role: "user".to_string(),
                    content: "pesan awal yang tidak boleh menang".to_string(),
                    tool_name: None,
                    is_error: None,
                    citations: None,
                    created_at: base + chrono::Duration::seconds(2),
                }],
            )
            .await
            .unwrap();

        let (status, body) = send(&h.app, "GET", "/api/v1/sessions?limit=10", &h.token, None).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let list: Value = serde_json::from_str(&body).unwrap();
        let items = list["items"].as_array().unwrap();
        assert_eq!(items.len(), 3);

        let by_id = |id: Uuid| {
            items
                .iter()
                .find(|row| row["session_id"] == id.to_string())
                .expect("session row")
        };

        let empty_row = by_id(empty_id);
        assert!(
            empty_row.get("title").is_none(),
            "empty session title must be omitted: {empty_row}"
        );
        assert!(
            empty_row.get("symptom_preview").is_none(),
            "empty symptom_preview must be omitted: {empty_row}"
        );

        let msg_row = by_id(msg_id);
        let msg_title = msg_row["title"].as_str().expect("message title");
        assert_eq!(
            msg_title,
            msg_row["symptom_preview"]
                .as_str()
                .expect("symptom_preview")
        );
        assert!(
            !msg_title.contains("UltraSecretF7"),
            "secret leaked: {msg_title}"
        );
        assert!(
            !msg_title.contains('\n'),
            "newline not normalized: {msg_title}"
        );
        assert!(
            !msg_title.contains("   "),
            "whitespace not normalized: {msg_title}"
        );
        assert!(
            msg_title.chars().count() <= 80,
            "title too long: {}",
            msg_title.chars().count()
        );
        assert!(
            msg_title.ends_with('…'),
            "truncated title must end with ellipsis: {msg_title}"
        );

        let slot_row = by_id(slot_id);
        let slot_title = slot_row["title"].as_str().expect("slot title");
        assert_eq!(
            slot_title,
            slot_row["symptom_preview"]
                .as_str()
                .expect("symptom_preview")
        );
        assert!(
            slot_title.starts_with("Slot prioritas"),
            "slot symptom must win: {slot_title}"
        );
        assert!(
            !slot_title.contains("SkSecretF799"),
            "secret leaked: {slot_title}"
        );
        assert!(
            !slot_title.contains("pesan awal"),
            "first message must not override slot: {slot_title}"
        );
    }

    #[tokio::test]
    async fn f7_turn_grounding_status_persisted_and_streamed_for_verified_unverified_skipped_aborted_and_legacy(
    ) {
        // 1. Verified affirmative outcome.
        let v_ok = Arc::new(ScriptedVerifier {
            grounded: true,
            zero_db_blocked: false,
            unverified_fallback: false,
            calls: AtomicUsize::new(0),
        });
        let h_ok = build_harness(
            Some(Arc::new(FixedModel {
                reply: "Restart gateway sesuai SOP [E1].".to_string(),
            })),
            Some(v_ok),
            10_000,
        )
        .await;
        let s_ok = Uuid::new_v4();
        seed_interview_session(&h_ok, s_ok).await;
        let (st, sse) = send(
            &h_ok.app,
            "POST",
            &format!("/api/v1/sessions/{s_ok}/messages?stream=true"),
            &h_ok.token,
            Some(json!({ "content": "workflow tidak bisa dibuka di production EBIS, ORA-00942" })),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(
            parse_sse_done(&sse)["grounding_status"],
            "verified",
            "sse body:\n{sse}"
        );
        assert_eq!(
            reload_last_assistant_citations(&h_ok, s_ok).await["grounding_status"],
            "verified"
        );

        // 2. Unverified fallback from verifier.
        let v_fb = Arc::new(ScriptedVerifier {
            grounded: false,
            zero_db_blocked: false,
            unverified_fallback: true,
            calls: AtomicUsize::new(0),
        });
        let h_fb = build_harness(
            Some(Arc::new(FixedModel {
                reply: "Restart gateway sesuai SOP [E1].".to_string(),
            })),
            Some(v_fb),
            10_000,
        )
        .await;
        let s_fb = Uuid::new_v4();
        seed_interview_session(&h_fb, s_fb).await;
        let (st, sse) = send(
            &h_fb.app,
            "POST",
            &format!("/api/v1/sessions/{s_fb}/messages?stream=true"),
            &h_fb.token,
            Some(json!({ "content": "workflow tidak bisa dibuka di production EBIS, ORA-00942" })),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(parse_sse_done(&sse)["grounding_status"], "unverified");
        assert_eq!(
            reload_last_assistant_citations(&h_fb, s_fb).await["grounding_status"],
            "unverified"
        );

        // 3. Clean skipped verifier (no verifier wired, valid reply).
        let h_skip = build_harness(
            Some(Arc::new(FixedModel {
                reply: "Restart gateway sesuai SOP [E1].".to_string(),
            })),
            None,
            10_000,
        )
        .await;
        let s_skip = Uuid::new_v4();
        seed_interview_session(&h_skip, s_skip).await;
        let (st, sse) = send(
            &h_skip.app,
            "POST",
            &format!("/api/v1/sessions/{s_skip}/messages?stream=true"),
            &h_skip.token,
            Some(json!({ "content": "workflow tidak bisa dibuka di production EBIS, ORA-00942" })),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(parse_sse_done(&sse)["grounding_status"], "not_evaluated");
        assert_eq!(
            reload_last_assistant_citations(&h_skip, s_skip).await["grounding_status"],
            "not_evaluated"
        );

        // 4. Skipped verifier + reference rejection ([E99]) => "unverified" in BOTH done & reload.
        let h_ref = build_harness(
            Some(Arc::new(FixedModel {
                reply: "Lihat bukti palsu [E99].".to_string(),
            })),
            None,
            10_000,
        )
        .await;
        let s_ref = Uuid::new_v4();
        seed_interview_session(&h_ref, s_ref).await;
        let (st, sse) = send(
            &h_ref.app,
            "POST",
            &format!("/api/v1/sessions/{s_ref}/messages?stream=true"),
            &h_ref.token,
            Some(json!({ "content": "workflow tidak bisa dibuka di production EBIS, ORA-00942" })),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(parse_sse_done(&sse)["grounding_status"], "unverified");
        assert_eq!(
            reload_last_assistant_citations(&h_ref, s_ref).await["grounding_status"],
            "unverified"
        );

        // 5. Skipped verifier + Zero-DB post-gen block => "unverified" in BOTH done & reload.
        let h_zdb = build_harness(
            Some(Arc::new(FixedModel {
                reply:
                    "Saya sudah menjalankan perintah UPDATE pada Oracle database produksi sekarang."
                        .to_string(),
            })),
            None,
            10_000,
        )
        .await;
        let s_zdb = Uuid::new_v4();
        seed_interview_session(&h_zdb, s_zdb).await;
        let (st, sse) = send(
            &h_zdb.app,
            "POST",
            &format!("/api/v1/sessions/{s_zdb}/messages?stream=true"),
            &h_zdb.token,
            Some(json!({ "content": "workflow tidak bisa dibuka di production EBIS, ORA-00942" })),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(parse_sse_done(&sse)["grounding_status"], "unverified");
        assert_eq!(
            reload_last_assistant_citations(&h_zdb, s_zdb).await["grounding_status"],
            "unverified"
        );

        // 6. Skipped verifier + prompt-leak rewrite => "unverified" in BOTH done & reload.
        let h_leak = build_harness(
            Some(Arc::new(FixedModel {
                reply: "<immutable_soul> internal policy leak".to_string(),
            })),
            None,
            10_000,
        )
        .await;
        let s_leak = Uuid::new_v4();
        seed_interview_session(&h_leak, s_leak).await;
        let (st, sse) = send(
            &h_leak.app,
            "POST",
            &format!("/api/v1/sessions/{s_leak}/messages?stream=true"),
            &h_leak.token,
            Some(json!({ "content": "workflow tidak bisa dibuka di production EBIS, ORA-00942" })),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(parse_sse_done(&sse)["grounding_status"], "unverified");
        assert_eq!(
            reload_last_assistant_citations(&h_leak, s_leak).await["grounding_status"],
            "unverified"
        );

        // 7. Aborted/partial turn => partial=true, grounding_status omitted, reload has no assistant row.
        let h_abort = build_harness(Some(Arc::new(DelayedModel)), None, 80).await;
        let s_abort = Uuid::new_v4();
        seed_interview_session(&h_abort, s_abort).await;
        let (st, sse) = send(
            &h_abort.app,
            "POST",
            &format!("/api/v1/sessions/{s_abort}/messages?stream=true"),
            &h_abort.token,
            Some(json!({ "content": "workflow tidak bisa dibuka di production EBIS, ORA-00942" })),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        let done_abort = parse_sse_done(&sse);
        assert_eq!(done_abort["partial"], true);
        assert!(
            done_abort.get("grounding_status").is_none(),
            "partial done must omit grounding_status: {done_abort}"
        );
        let (st_abort_get, body_abort_get) = send(
            &h_abort.app,
            "GET",
            &format!("/api/v1/sessions/{s_abort}"),
            &h_abort.token,
            None,
        )
        .await;
        assert_eq!(st_abort_get, StatusCode::OK, "{body_abort_get}");
        let abort_detail: Value = serde_json::from_str(&body_abort_get).unwrap();
        assert!(
            !abort_detail["messages"]
                .as_array()
                .unwrap()
                .iter()
                .any(|m| m["role"] == "assistant"),
            "aborted turn must not persist an assistant row: {abort_detail}"
        );

        // 7b. All candidate bindings rejected (duplicate chunk_id) => "unverified" in BOTH done & reload.
        let mut dup_a = chunk(DOC_ID, Vec::new());
        dup_a.chunk_id = "dup-chunk-f7".to_string();
        dup_a.content = "Langkah resmi A: restart gateway.".to_string();
        let mut dup_b = dup_a.clone();
        dup_b.content = "Langkah resmi B: restart gateway.".to_string();
        let h_dup = build_harness_with_hits(None, None, 10_000, vec![dup_a, dup_b]).await;
        let s_dup = Uuid::new_v4();
        seed_interview_session(&h_dup, s_dup).await;
        let (st, sse) = send(
            &h_dup.app,
            "POST",
            &format!("/api/v1/sessions/{s_dup}/messages?stream=true"),
            &h_dup.token,
            Some(json!({ "content": "workflow tidak bisa dibuka di production EBIS, ORA-00942" })),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        let done_dup = parse_sse_done(&sse);
        assert_eq!(
            done_dup["grounding_status"], "unverified",
            "sse body:\n{sse}"
        );
        let dup_cit = reload_last_assistant_citations(&h_dup, s_dup).await;
        assert_eq!(dup_cit["grounding_status"], "unverified", "{dup_cit}");
        assert_eq!(dup_cit["status"], "error", "{dup_cit}");
        assert_eq!(dup_cit["hits"], json!([]), "{dup_cit}");

        // 7c. Ordinary clean skip with zero retrieved chunks (no_sop_match) remains "not_evaluated".
        let h_nomatch = build_harness_with_hits(None, None, 10_000, Vec::new()).await;
        let s_nomatch = Uuid::new_v4();
        seed_interview_session(&h_nomatch, s_nomatch).await;
        let (st, sse) = send(
            &h_nomatch.app,
            "POST",
            &format!("/api/v1/sessions/{s_nomatch}/messages?stream=true"),
            &h_nomatch.token,
            Some(json!({ "content": "workflow tidak bisa dibuka di production EBIS, ORA-00942" })),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(
            parse_sse_done(&sse)["grounding_status"],
            "not_evaluated",
            "sse body:\n{sse}"
        );
        assert_eq!(
            reload_last_assistant_citations(&h_nomatch, s_nomatch).await["grounding_status"],
            "not_evaluated"
        );

        // 8. Legacy persisted message without grounding_status remains absent on reload.
        let s_leg = Uuid::new_v4();
        let now = Utc::now();
        h_skip
            .sessions
            .create(&NewSession {
                session_id: s_leg,
                user_id: h_skip.user_id,
                segment: Some(SopSegment::Ebis),
                created_at: now,
            })
            .await
            .unwrap();
        h_skip
            .sessions
            .apply_turn(
                s_leg,
                &StageAdvance {
                    stage: "CONFIRM".to_string(),
                    fast_path: false,
                    verdict_kind: None,
                    slots: json!({ "segment": "EBIS" }),
                    turn_count: 1,
                    hops: 0,
                    ambiguous_confirmations: 0,
                    updated_at: now,
                },
                &[NewMessage {
                    message_id: Uuid::new_v4(),
                    session_id: s_leg,
                    turn_index: 0,
                    role: "assistant".to_string(),
                    content: "Legacy reply".to_string(),
                    tool_name: None,
                    is_error: None,
                    citations: Some(json!({ "status": "matched", "hits": [] })),
                    created_at: now,
                }],
            )
            .await
            .unwrap();
        let legacy_cit = reload_last_assistant_citations(&h_skip, s_leg).await;
        assert!(
            legacy_cit.get("grounding_status").is_none(),
            "legacy message must not synthesize grounding_status: {legacy_cit}"
        );
    }
}
