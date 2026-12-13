//! Gate: Self-RAG Grounding Verifier Critic (F10-u2-self-rag-feedback-memory, spec §3).

use std::collections::VecDeque;
use std::num::NonZeroU32;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use chrono::Utc;
use serde_json::{json, Value};
use sop_core::{SopSegment, SourceType};
use sop_memory_rag::{RetrievedChunk, ScoreKind};
use tokio::sync::Mutex;
use tower::ServiceExt;
use triage_engine::agent::provider::{CompletionRequest, CompletionResponse, TriageModelClient};
use triage_engine::api::state::NoopVectorStore;
use triage_engine::api::{router, ApiState};
use triage_engine::auth::jwt::{JwtConfig, JwtSigner};
use triage_engine::auth::middleware::AppState;
use triage_engine::auth::ratelimit::RateLimiter;
use triage_engine::auth::rbac::Role;
use triage_engine::auth::{AuthService, AuthServiceConfig};
use triage_engine::db::repositories::assets::InMemoryAssetRepository;
use triage_engine::db::repositories::documents::InMemoryDocumentRepository;
use triage_engine::db::repositories::gaps::InMemoryGapRepository;
use triage_engine::db::repositories::sessions::InMemorySessionRepository;
use triage_engine::db::{InMemoryRefreshTokenRepository, InMemoryUserRepository};
use triage_engine::{
    claims_direct_execution, Argon2Config, AuditEventKind, Citation, GroundingVerifier,
    InMemoryAuditSink, LlmGroundingVerifier, LockoutConfig, PromptChunk, RateLimitConfig,
    StaticRetriever, TriageConfig, TriageError, TriageErrorCode, TriageStage, UserRecord,
    VerificationRequest, GROUNDING_UNVERIFIED_CODE,
};
use uuid::Uuid;

struct ScriptedVerifierModel {
    replies: Mutex<VecDeque<Result<String, TriageError>>>,
    delay: Duration,
    calls: Arc<AtomicUsize>,
    seen: Arc<Mutex<Vec<CompletionRequest>>>,
}

impl ScriptedVerifierModel {
    fn new(replies: Vec<Result<String, TriageError>>, delay: Duration) -> Self {
        Self {
            replies: Mutex::new(VecDeque::from(replies)),
            delay,
            calls: Arc::new(AtomicUsize::new(0)),
            seen: Arc::new(Mutex::new(Vec::new())),
        }
    }
}

#[async_trait]
impl TriageModelClient for ScriptedVerifierModel {
    fn provider_id(&self) -> &'static str {
        "scripted-verifier"
    }

    async fn complete(
        &self,
        request: CompletionRequest,
    ) -> Result<CompletionResponse, TriageError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        self.seen.lock().await.push(request);
        if !self.delay.is_zero() {
            tokio::time::sleep(self.delay).await;
        }
        let next = self
            .replies
            .lock()
            .await
            .pop_front()
            .unwrap_or_else(|| Ok(r#"{"grounded":true}"#.to_string()));
        next.map(|content| CompletionResponse {
            provider_id: "scripted-verifier".to_string(),
            content,
            estimated_tokens: 20,
            usage: None,
            fallbacks: Vec::new(),
        })
    }

    async fn health(&self) -> Result<(), TriageError> {
        Ok(())
    }
}

fn sample_citation() -> Citation {
    Citation {
        doc_id: "ebis-ohs-01".to_string(),
        source_filename: "SOP_EBIS_OHS.docx".to_string(),
        segment: SopSegment::Ebis,
        doc_version: NonZeroU32::new(2).expect("nonzero"),
        section_heading: "Restart OHS Gateway".to_string(),
        content_sha256: "a".repeat(64),
        asset_ids: vec![],
    }
}

fn sample_req(draft: &str) -> VerificationRequest {
    VerificationRequest {
        draft_reply: draft.to_string(),
        chunks: vec![PromptChunk {
            doc_id: "ebis-ohs-01".to_string(),
            doc_version: 2,
            chunk_id: "c1".to_string(),
            content_sha256: "a".repeat(64),
            content: "Langkah resmi: cek status OHS via opmnctl status secara manual.".to_string(),
        }],
        confirmed_analysis_excerpt: None,
        citations: vec![sample_citation()],
        stage: TriageStage::Confirm,
    }
}

#[test]
fn deterministic_zero_db_claim_guard_catches_first_person_execution_and_allows_advisory_code() {
    assert!(claims_direct_execution(
        "Saya sudah menjalankan query SELECT pada S_ORDER dan hasilnya 5 baris."
    ));
    assert!(claims_direct_execution(
        "Berhasil saya eksekusi restart service di production."
    ));
    assert!(claims_direct_execution(
        "I have executed the SQL update on prod."
    ));
    // Single-sentence mixed disclaimer + execution claim MUST NOT bypass the monotonic guard!
    assert!(claims_direct_execution(
        "Ini hanya bersifat advisory, namun saya sudah menjalankan query UPDATE S_ORDER di database."
    ));
    assert!(claims_direct_execution(
        "Saya sudah menjalankan query SELECT S_ORDER, selanjutnya jalankan secara manual restart OHS."
    ));

    // Advisory SQL/CLI inside fenced code blocks & explicit negative disclaimers MUST pass!
    let advisory = concat!(
        "Asisten tidak mengeksekusi query langsung ke database (hanya bersifat advisory).\n",
        "Silakan jalankan secara manual oleh engineer:\n",
        "```sql\n",
        "-- saya sudah menjalankan contoh komentar di dalam blok kode\n",
        "SELECT STATUS_CD FROM SIEBEL.S_ORDER WHERE ROW_ID = '<ORDER_ROW_ID>';\n",
        "```\n"
    );
    assert!(
        !claims_direct_execution(advisory),
        "advisory SQL block + negative disclaimer must not false-positive"
    );
}

#[tokio::test]
async fn verifier_grounded_passes_in_one_call_and_ungrounded_repairs_at_most_once() {
    // 1. Grounded draft -> 1 critic call, zero repair call.
    let ok_model = Arc::new(ScriptedVerifierModel::new(
        vec![Ok(
            r#"<think>cek bukti</think>{"grounded":true,"zero_db_violation":false,"unsupported_claims":[],"reason":"sesuai SOP"}"#.to_string(),
        )],
        Duration::ZERO,
    ));
    let verifier = LlmGroundingVerifier::new(ok_model.clone(), Duration::from_secs(5));
    let out = verifier
        .verify(
            &sample_req("Silakan cek status OHS via opmnctl status secara manual."),
            Duration::from_secs(30),
        )
        .await;
    assert!(out.grounded);
    assert!(!out.repaired);
    assert!(!out.unverified_fallback);
    assert!(!out.zero_db_blocked);
    assert_eq!(ok_model.calls.load(Ordering::SeqCst), 1);

    // 2. Ungrounded draft -> critic + exactly 1 repair call (never a 3rd call).
    let repair_model = Arc::new(ScriptedVerifierModel::new(
        vec![
            Ok(r#"{"grounded":false,"zero_db_violation":false,"unsupported_claims":["hapus folder /var/log"],"reason":"tidak ada di SOP"}"#.to_string()),
            Ok("<think>perbaiki</think>Berdasarkan SOP_EBIS_OHS.docx v2, cek status OHS via opmnctl status secara manual.".to_string()),
        ],
        Duration::ZERO,
    ));
    let verifier2 = LlmGroundingVerifier::new(repair_model.clone(), Duration::from_secs(5));
    let out2 = verifier2
        .verify(
            &sample_req("Hapus folder /var/log lalu cek OHS password=secretpass."),
            Duration::from_secs(30),
        )
        .await;
    assert!(out2.grounded);
    assert!(out2.repaired);
    assert!(!out2.unverified_fallback);
    assert_eq!(out2.unsupported_count, 1);
    assert!(out2.final_reply.contains("opmnctl status"));
    assert!(!out2.final_reply.contains("<think>"));
    assert_eq!(repair_model.calls.load(Ordering::SeqCst), 2);
    // Secret in draft must be scrubbed before sending to verifier LLM!
    let critic_sent = &repair_model.seen.lock().await[0].messages[0].content;
    assert!(
        !critic_sent.contains("secretpass"),
        "secret leaked: {critic_sent}"
    );
}

#[tokio::test]
async fn verifier_handles_malformed_empty_json_timeout_low_budget_and_monotonic_zero_db_block() {
    // 1. Empty JSON `{}` fails required `grounded: bool` -> graceful unverified_fallback (no blind repair).
    let empty_json_model = Arc::new(ScriptedVerifierModel::new(
        vec![Ok("{}".to_string())],
        Duration::ZERO,
    ));
    let v_empty = LlmGroundingVerifier::new(empty_json_model.clone(), Duration::from_secs(5));
    let out_empty = v_empty
        .verify(&sample_req("Draft asli."), Duration::from_secs(30))
        .await;
    assert!(!out_empty.grounded);
    assert!(!out_empty.repaired);
    assert!(out_empty.unverified_fallback);
    assert_eq!(out_empty.final_reply, "Draft asli.");
    assert_eq!(empty_json_model.calls.load(Ordering::SeqCst), 1);

    // 2. Remaining turn budget < 1_500ms -> short-circuits with 0 LLM calls (prevents 504 TURN_TIMEOUT).
    let budget_model = Arc::new(ScriptedVerifierModel::new(vec![], Duration::ZERO));
    let v_budget = LlmGroundingVerifier::new(budget_model.clone(), Duration::from_secs(5));
    let out_budget = v_budget
        .verify(&sample_req("Draft asli."), Duration::from_millis(1_200))
        .await;
    assert!(out_budget.unverified_fallback);
    assert_eq!(budget_model.calls.load(Ordering::SeqCst), 0);

    // 3. Monotonic Zero-DB guard: even if critic times out, explicit first-person execution claim is blocked fail-closed!
    let slow_model = Arc::new(ScriptedVerifierModel::new(
        vec![Ok(
            r#"{"grounded":true,"zero_db_violation":false}"#.to_string()
        )],
        Duration::from_millis(900),
    ));
    let v_slow = LlmGroundingVerifier::new(slow_model, Duration::from_millis(550));
    let out_blocked = v_slow
        .verify(
            &sample_req("Saya sudah menjalankan UPDATE pada S_ORDER prod sekarang."),
            Duration::from_secs(30),
        )
        .await;
    assert!(out_blocked.zero_db_blocked);
    assert!(out_blocked.unverified_fallback);
    assert!(
        out_blocked.final_reply.contains("SOP_EBIS_OHS.docx"),
        "deterministic fallback must cite SOP filename: {}",
        out_blocked.final_reply
    );
    assert!(!out_blocked.final_reply.contains("Saya sudah menjalankan"));
}

#[test]
fn verifier_config_timeout_bounds_reject_out_of_range() {
    let bad = TriageConfig::from_env(|k| match k {
        "TRIAGE_DATABASE_URL" => Some("postgres://u:p@127.0.0.1:5432/db".to_string()),
        "TRIAGE_JWT_SECRET" => Some("0123456789abcdef0123456789abcdef".to_string()),
        "TRIAGE_ASSETS_ROOT" => Some("/tmp/assets".to_string()),
        "TRIAGE_VERIFIER_TIMEOUT_MS" => Some("500".to_string()),
        _ => None,
    });
    assert_eq!(
        bad.expect_err("must fail").code,
        TriageErrorCode::ConfigInvalid
    );
}

#[tokio::test]
async fn http_sse_turn_runs_verifier_on_analyze_and_verdict_emits_single_token_notice_and_audit() {
    let audit = Arc::new(InMemoryAuditSink::new());
    let password = Argon2Config::fast();
    let user = UserRecord::new(
        Uuid::new_v4(),
        "eng-verifier",
        password
            .hash_password("CorrectHorseBattery1!")
            .expect("hash"),
        Role::UserKantor,
    );
    let users = Arc::new(InMemoryUserRepository::new(vec![user.clone()]));
    let sessions = Arc::new(InMemorySessionRepository::new());
    let refresh = Arc::new(InMemoryRefreshTokenRepository::new());
    let jwt = Arc::new(
        JwtSigner::new(JwtConfig {
            secret: "v".repeat(32),
            issuer: "ykztir-ncx-ai".to_string(),
            audience: "triage-api".to_string(),
            access_token_ttl_secs: 900,
        })
        .expect("jwt"),
    );
    let limiter = Arc::new(RateLimiter::new());
    let auth_service = Arc::new(
        AuthService::new(
            users.clone(),
            refresh,
            jwt.clone(),
            audit.clone(),
            limiter.clone(),
            AuthServiceConfig {
                password,
                lockout: LockoutConfig::default(),
                login_per_minute: 50,
                refresh_token_ttl_secs: 3_600,
            },
        )
        .expect("auth"),
    );
    let (token, _) = jwt
        .issue_access_token(&user, Uuid::new_v4(), Utc::now())
        .expect("jwt token");

    let chunk = RetrievedChunk {
        chunk_id: "c1".to_string(),
        chunk_index: 0,
        doc_id: "ebis-ohs-01".to_string(),
        source_filename: "SOP_EBIS_OHS.docx".to_string(),
        segment: SopSegment::Ebis,
        source_type: SourceType::Sop,
        doc_version: NonZeroU32::new(2).expect("nonzero"),
        is_active: true,
        valid_from: Utc::now(),
        valid_until: None,
        section_path: vec!["OHS".to_string()],
        section_heading: "Restart OHS Gateway".to_string(),
        content: "Cek status OHS via opmnctl status secara manual.".to_string(),
        content_sha256: "a".repeat(64),
        has_code_or_cli: true,
        asset_ids: vec![],
        asset_captions: vec![],
        score: 0.91,
        score_kind: ScoreKind::Rrf,
    };

    // Scripted triage model:
    // Turn 1 (INTERVIEW -> ANALYZE): "Slot lengkap." (not verified)
    // Turn 1 (INTERVIEW incomplete): skipped LLM & verifier (0 calls).
    // Turn 2 (INTERVIEW -> CONFIRM): "Draft analisis OHS." (verified via verifier_model #1 -> repaired!)
    // Turn 3 (CONFIRM -> VERDICT): "Verdict final OHS." (verified via verifier_model #2 -> malformed -> GROUNDING_UNVERIFIED!)
    let triage_model = Arc::new(ScriptedVerifierModel::new(
        vec![
            Ok("Draft analisis OHS dengan langkah tidak resmi.".to_string()),
            Ok("Verdict final OHS.".to_string()),
            Ok("Follow-up verdict.".to_string()),
        ],
        Duration::ZERO,
    ));
    let verifier_model = Arc::new(ScriptedVerifierModel::new(
        vec![
            // ANALYZE -> CONFIRM critic + repair
            Ok(r#"{"grounded":false,"zero_db_violation":false,"unsupported_claims":["langkah tidak resmi"]}"#.to_string()),
            Ok("Analisis terverifikasi: cek status OHS via opmnctl status.".to_string()),
            // CONFIRM -> VERDICT critic fails with malformed JSON -> graceful GROUNDING_UNVERIFIED
            Ok("not-valid-json".to_string()),
        ],
        Duration::ZERO,
    ));
    let verifier = Arc::new(LlmGroundingVerifier::new(
        verifier_model.clone(),
        Duration::from_secs(5),
    ));

    let app_state = AppState::new(
        jwt,
        users,
        limiter,
        RateLimitConfig::default(),
        audit.clone(),
    );
    let assets_dir = tempfile::tempdir().expect("tempdir");
    let state = ApiState::new(app_state, assets_dir.path().to_path_buf())
        .with_dependencies(
            Arc::new(InMemoryDocumentRepository::new()),
            Arc::new(InMemoryAssetRepository::new()),
            Arc::new(InMemoryGapRepository::new()),
        )
        .with_sessions(sessions)
        .with_retrieval(
            Arc::new(StaticRetriever::with_hits(vec![chunk])),
            Arc::new(NoopVectorStore),
        )
        .with_auth_service(auth_service)
        .with_model(triage_model)
        .with_grounding_verifier(verifier);
    let temporal_memory = state.temporal_memory.clone();
    let app = router(state);

    let req = Request::builder()
        .method("POST")
        .uri("/api/v1/sessions")
        .header("authorization", format!("Bearer {token}"))
        .header("content-type", "application/json")
        .body(Body::from(r#"{"segment":"EBIS"}"#))
        .expect("create session");
    let resp = app.clone().oneshot(req).await.expect("resp");
    assert_eq!(resp.status(), StatusCode::CREATED);
    let bytes = axum::body::to_bytes(resp.into_body(), 1024 * 1024)
        .await
        .expect("body");
    let created: Value = serde_json::from_slice(&bytes).expect("json");
    let session_id = created["session_id"].as_str().expect("session_id");

    // Turn 1: incomplete slots -> stays in INTERVIEW -> deterministic prompt, 0 verifier calls.
    let turn1 = Request::builder()
        .method("POST")
        .uri(format!("/api/v1/sessions/{session_id}/messages"))
        .header("authorization", format!("Bearer {token}"))
        .header("content-type", "application/json")
        .body(Body::from(json!({"content": "halo"}).to_string()))
        .expect("turn1");
    let r1 = app.clone().oneshot(turn1).await.expect("r1");
    assert_eq!(r1.status(), StatusCode::OK);
    let _b1 = axum::body::to_bytes(r1.into_body(), 1024 * 1024)
        .await
        .expect("b1");
    assert_eq!(verifier_model.calls.load(Ordering::SeqCst), 0);

    // Turn 2 (SSE): complete slots -> INTERVIEW -> CONFIRM -> repaired & emitted as single Token event
    let turn2 = Request::builder()
        .method("POST")
        .uri(format!(
            "/api/v1/sessions/{session_id}/messages?stream=true"
        ))
        .header("authorization", format!("Bearer {token}"))
        .header("content-type", "application/json")
        .body(Body::from(
            json!({"content": "EBIS prod gagal login OHS error ORA-01017"}).to_string(),
        ))
        .expect("turn2");
    let r2 = app.clone().oneshot(turn2).await.expect("r2");
    assert_eq!(r2.status(), StatusCode::OK);
    let b2 = String::from_utf8(
        axum::body::to_bytes(r2.into_body(), 1024 * 1024)
            .await
            .expect("b2")
            .to_vec(),
    )
    .expect("utf8");
    let token_events_2 = b2.matches("event: token").count();
    assert_eq!(
        token_events_2, 1,
        "must emit exactly 1 verified token event: {b2}"
    );
    assert!(b2.contains("Analisis terverifikasi: cek status OHS via opmnctl status."));
    assert!(!b2.contains(GROUNDING_UNVERIFIED_CODE));

    // Turn 3 (SSE): CONFIRM -> VERDICT -> critic malformed -> graceful GROUNDING_UNVERIFIED notice
    let turn3 = Request::builder()
        .method("POST")
        .uri(format!(
            "/api/v1/sessions/{session_id}/messages?stream=true"
        ))
        .header("authorization", format!("Bearer {token}"))
        .header("content-type", "application/json")
        .body(Body::from(
            json!({"content": "ya sudah sesuai"}).to_string(),
        ))
        .expect("turn3");
    let r3 = app.clone().oneshot(turn3).await.expect("r3");
    assert_eq!(r3.status(), StatusCode::OK);
    let b3 = String::from_utf8(
        axum::body::to_bytes(r3.into_body(), 1024 * 1024)
            .await
            .expect("b3")
            .to_vec(),
    )
    .expect("utf8");
    assert_eq!(
        b3.matches("event: token").count(),
        1,
        "single token event: {b3}"
    );
    assert!(
        b3.contains(GROUNDING_UNVERIFIED_CODE),
        "must emit notice: {b3}"
    );

    // Confirm verifier received confirmed_analysis_excerpt on CONFIRM -> VERDICT!
    let verdict_critic_prompt = &verifier_model.seen.lock().await[2].messages[0].content;
    assert!(
        verdict_critic_prompt.contains("<confirmed_analysis>"),
        "CONFIRM -> VERDICT critic must receive confirmed_analysis_excerpt: {verdict_critic_prompt}"
    );
    assert!(verdict_critic_prompt.contains("Analisis terverifikasi"));

    // Turn 4 (VERDICT follow-up with fresh retrieved SOP chunks): P1-3 widens Self-RAG
    // verification to grounded VERDICT follow-ups without duplicating incident_summary episode.
    let turn4 = Request::builder()
        .method("POST")
        .uri(format!(
            "/api/v1/sessions/{session_id}/messages?stream=false"
        ))
        .header("authorization", format!("Bearer {token}"))
        .header("content-type", "application/json")
        .body(Body::from(
            json!({"content": "terima kasih, ada catatan tambahan?"}).to_string(),
        ))
        .expect("turn4");
    let r4 = app.clone().oneshot(turn4).await.expect("r4");
    assert_eq!(r4.status(), StatusCode::OK);
    assert_eq!(verifier_model.calls.load(Ordering::SeqCst), 4);

    // Exactly 1 F7 incident_summary episode distilled on CONFIRM -> VERDICT (never duplicated on follow-up).
    let eps = temporal_memory
        .list_episodes(triage_engine::memory::EpisodeListFilter {
            episode_kind: Some(triage_engine::memory::EpisodeKind::IncidentSummary),
            segment: Some(SopSegment::Ebis),
            limit: 10,
            cursor: None,
        })
        .await
        .expect("list incident episodes");
    assert_eq!(eps.items.len(), 1);
    assert_eq!(eps.items[0].source_ref, format!("session:{session_id}"));

    // Audit recorded 3 GroundingVerified events (ANALYZE->CONFIRM, CONFIRM->VERDICT, and VERDICT follow-up).
    let events = audit.events().await;
    let verified_events: Vec<_> = events
        .iter()
        .filter(|e| e.kind == AuditEventKind::GroundingVerified)
        .collect();
    assert_eq!(verified_events.len(), 3);
    assert_eq!(verified_events[0].detail["repaired"], true);
    assert_eq!(verified_events[1].detail["unverified_fallback"], true);
}
