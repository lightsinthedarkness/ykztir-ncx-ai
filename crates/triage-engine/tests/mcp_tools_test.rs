//! Gate: MCP principal, five-tool whitelist, ACL/ownership, receipts and truncation (spec §9).

use std::num::NonZeroU32;
use std::sync::Arc;

use chrono::{TimeZone, Utc};
use serde_json::{json, Value};
use sop_core::{sha256_bytes, AssetReviewStatus, SopSegment, SourceType};
use sop_memory_rag::{RetrievedChunk, ScoreKind};
use triage_engine::agent::ToolObservation;
use triage_engine::db::repositories::assets::AssetRecord;
use triage_engine::db::repositories::documents::DocumentPromotion;
use triage_engine::db::repositories::sessions::{NewSession, StageAdvance};
use triage_engine::db::InMemoryUserRepository;
use triage_engine::mcp::{
    McpPrincipal, ToolRegistry, TOOL_ASSET_METADATA, TOOL_DOCUMENT_LIST,
    TOOL_HANDOVER_NOTE_GENERATE, TOOL_KANBAN_CARD_LOOKUP, TOOL_SOP_GAP_RECORD, TOOL_SOP_SEARCH,
    TOOL_TEMPORAL_PROVENANCE, TOOL_WHITELIST,
};
use triage_engine::{
    AuditEventKind, DocumentRepository, InMemoryAssetRepository, InMemoryAuditSink,
    InMemoryDocumentRepository, InMemoryGapRepository, InMemorySessionRepository, RetrievalService,
    Role, SessionRepository, StaticRetriever, TriageErrorCode, UserRecord,
};
use uuid::Uuid;

const DOC_ID: &str = "ebis-doc-mcp";
const PASSWORD: &str = "mcp-test-password-hash";

struct Harness {
    registry: Arc<ToolRegistry>,
    audit: Arc<InMemoryAuditSink>,
    gaps: Arc<InMemoryGapRepository>,
    sessions: Arc<InMemorySessionRepository>,
    documents: Arc<InMemoryDocumentRepository>,
    assets: Arc<InMemoryAssetRepository>,
    engineer: McpPrincipal,
    admin: McpPrincipal,
    verdict_session: Uuid,
    interview_session: Uuid,
    other_session: Uuid,
}

fn user(username: &str, role: Role) -> UserRecord {
    UserRecord::new(Uuid::new_v4(), username, PASSWORD.to_string(), role)
}

fn promotion(version: i32, role_acl: Vec<String>) -> DocumentPromotion {
    DocumentPromotion {
        doc_id: DOC_ID.to_string(),
        source_filename: "SOP Workflow.docx".to_string(),
        segment: SopSegment::Ebis,
        source_type: SourceType::Sop,
        role_acl,
        new_version: version,
        allow_rollback: version == 2,
        valid_from: Utc
            .with_ymd_and_hms(2026, 11, 30, 1, 0, 0)
            .single()
            .expect("timestamp"),
        chunk_count: 1,
        updated_at: Utc::now(),
    }
}

async fn seed_asset_for(
    assets: &InMemoryAssetRepository,
    doc_id: &str,
    doc_version: i32,
    asset_id: &str,
    status: AssetReviewStatus,
    caption: &str,
) {
    assets
        .seed(AssetRecord {
            asset_id: asset_id.to_string(),
            doc_id: doc_id.to_string(),
            doc_version,
            storage_uri: format!("local://{doc_id}/v{doc_version}/{asset_id}.png"),
            mime_type: "image/png".to_string(),
            content_sha256: sha256_bytes(asset_id.as_bytes()),
            caption: caption.to_string(),
            section_heading: "Konfigurasi".to_string(),
            review_status: status,
            reviewed_by: Some(Uuid::new_v4()),
            reviewed_at: Some(Utc::now()),
        })
        .await;
}

async fn seed_asset(
    assets: &InMemoryAssetRepository,
    asset_id: &str,
    status: AssetReviewStatus,
    caption: &str,
) {
    seed_asset_for(assets, DOC_ID, 2, asset_id, status, caption).await;
}

fn chunk(asset_ids: Vec<String>) -> RetrievedChunk {
    RetrievedChunk {
        chunk_id: "chunk-1".to_string(),
        chunk_index: 0,
        doc_id: DOC_ID.to_string(),
        source_filename: "SOP Workflow.docx".to_string(),
        segment: SopSegment::Ebis,
        source_type: SourceType::Sop,
        doc_version: NonZeroU32::new(2).expect("version"),
        is_active: true,
        valid_from: Utc
            .with_ymd_and_hms(2026, 11, 30, 1, 0, 0)
            .single()
            .expect("timestamp"),
        valid_until: None,
        section_path: vec!["Troubleshooting".to_string()],
        section_heading: "Troubleshooting".to_string(),
        content: "restart the gateway".to_string(),
        content_sha256: sha256_bytes(b"chunk"),
        has_code_or_cli: false,
        asset_ids,
        asset_captions: Vec::new(),
        score: 0.91,
        score_kind: ScoreKind::Rrf,
        source_span: None,
    }
}

async fn make_session(sessions: &InMemorySessionRepository, user_id: Uuid, stage: &str) -> Uuid {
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
    if stage != "INTERVIEW" {
        sessions
            .apply_turn(
                session_id,
                &StageAdvance {
                    stage: stage.to_string(),
                    fast_path: false,
                    verdict_kind: Some("grounded".to_string()),
                    slots: json!({ "symptom": "workflow tidak bisa dibuka" }),
                    turn_count: 4,
                    hops: 3,
                    ambiguous_confirmations: 0,
                    updated_at: Utc::now(),
                },
                &[],
            )
            .await
            .expect("advance session");
    }
    session_id
}

async fn harness(max_result_bytes: usize) -> Harness {
    let engineer_user = user("engineer.mcp", Role::UserKantor);
    let admin_user = user("admin.mcp", Role::AdminSop);
    let engineer = McpPrincipal::new(
        engineer_user.user_id,
        engineer_user.username.clone(),
        Role::UserKantor,
    );
    let admin = McpPrincipal::new(
        admin_user.user_id,
        admin_user.username.clone(),
        Role::AdminSop,
    );
    let other = McpPrincipal::new(Uuid::new_v4(), "other.user", Role::UserKantor);

    let documents = Arc::new(InMemoryDocumentRepository::new());
    documents
        .promote_version(&promotion(
            2,
            vec!["user_kantor".to_string(), "admin_sop".to_string()],
        ))
        .await
        .expect("document");

    let assets = Arc::new(InMemoryAssetRepository::with_documents(documents.clone()));
    let approved = format!("{DOC_ID}:v2:img0");
    let pending = format!("{DOC_ID}:v2:img1");
    let long_caption = format!("{DOC_ID}:v2:img2");
    seed_asset(
        &assets,
        &approved,
        AssetReviewStatus::Approved,
        "konfigurasi gateway",
    )
    .await;
    seed_asset(
        &assets,
        &pending,
        AssetReviewStatus::PendingReview,
        "belum direview",
    )
    .await;
    seed_asset(
        &assets,
        &long_caption,
        AssetReviewStatus::Approved,
        &"x".repeat(4_000),
    )
    .await;

    let gaps = Arc::new(InMemoryGapRepository::new());
    let sessions = Arc::new(InMemorySessionRepository::new());
    let verdict_session = make_session(&sessions, engineer_user.user_id, "VERDICT").await;
    let interview_session = make_session(&sessions, engineer_user.user_id, "INTERVIEW").await;
    let other_session = make_session(&sessions, other.user_id, "VERDICT").await;

    let audit = Arc::new(InMemoryAuditSink::new());
    let retriever = Arc::new(StaticRetriever::with_hits(vec![chunk(vec![
        approved, pending,
    ])]));
    let retrieval = RetrievalService::new(retriever, assets.clone(), gaps.clone());
    let registry = Arc::new(
        ToolRegistry::new(
            retrieval,
            gaps.clone(),
            sessions.clone(),
            documents.clone(),
            assets.clone(),
            audit.clone(),
            max_result_bytes,
        )
        .expect("registry"),
    );
    Harness {
        registry,
        audit,
        gaps,
        sessions,
        documents,
        assets,
        engineer,
        admin,
        verdict_session,
        interview_session,
        other_session,
    }
}

async fn call(
    registry: &ToolRegistry,
    tool: &str,
    arguments: Value,
    principal: &McpPrincipal,
) -> ToolObservation {
    let result = registry.call_now(tool, &arguments, principal).await;
    result.observation
}

#[tokio::test]
async fn mcp_principal_defaults_to_least_privilege() {
    let admin_user = user("admin.mcp", Role::AdminSop);
    let engineer_user = user("engineer.mcp", Role::UserKantor);
    let users = InMemoryUserRepository::new(vec![admin_user.clone(), engineer_user.clone()]);

    let default = McpPrincipal::resolve(|_| None, &users)
        .await
        .expect("default");
    assert_eq!(default.role, Role::UserKantor);
    assert_eq!(default.user_id, Uuid::nil());

    let promoted = McpPrincipal::resolve(
        |key| match key {
            "TRIAGE_MCP_PRINCIPAL_ROLE" => Some("admin_sop".to_string()),
            "TRIAGE_MCP_PRINCIPAL_USER_ID" => Some(admin_user.user_id.to_string()),
            _ => None,
        },
        &users,
    )
    .await
    .expect("admin");
    assert_eq!(promoted.role, Role::AdminSop);

    let admin_without_user = McpPrincipal::resolve(
        |key| (key == "TRIAGE_MCP_PRINCIPAL_ROLE").then(|| "admin_sop".to_string()),
        &users,
    )
    .await;
    assert_eq!(
        admin_without_user.expect_err("admin needs a user").code,
        TriageErrorCode::ConfigInvalid
    );

    let admin_as_engineer = McpPrincipal::resolve(
        |key| match key {
            "TRIAGE_MCP_PRINCIPAL_ROLE" => Some("admin_sop".to_string()),
            "TRIAGE_MCP_PRINCIPAL_USER_ID" => Some(engineer_user.user_id.to_string()),
            _ => None,
        },
        &users,
    )
    .await;
    assert_eq!(
        admin_as_engineer.expect_err("non-admin user").code,
        TriageErrorCode::ConfigInvalid
    );

    let unknown_role = McpPrincipal::resolve(
        |key| (key == "TRIAGE_MCP_PRINCIPAL_ROLE").then(|| "root".to_string()),
        &users,
    )
    .await;
    assert_eq!(
        unknown_role.expect_err("unknown role").code,
        TriageErrorCode::ConfigInvalid
    );

    // An admin user id without an explicit role stays least-privilege.
    let downgraded = McpPrincipal::resolve(
        |key| (key == "TRIAGE_MCP_PRINCIPAL_USER_ID").then(|| admin_user.user_id.to_string()),
        &users,
    )
    .await
    .expect("downgraded");
    assert_eq!(downgraded.role, Role::UserKantor);

    let missing_user = McpPrincipal::resolve(
        |key| (key == "TRIAGE_MCP_PRINCIPAL_USER_ID").then(|| Uuid::new_v4().to_string()),
        &users,
    )
    .await;
    assert_eq!(
        missing_user.expect_err("unknown user").code,
        TriageErrorCode::ConfigInvalid
    );

    let invalid_uuid = McpPrincipal::resolve(
        |key| (key == "TRIAGE_MCP_PRINCIPAL_USER_ID").then(|| "not-a-uuid".to_string()),
        &users,
    )
    .await;
    assert_eq!(
        invalid_uuid.expect_err("invalid uuid").code,
        TriageErrorCode::ConfigInvalid
    );

    let mut inactive_user = user("inactive.mcp", Role::UserKantor);
    inactive_user.is_active = false;
    let inactive_users = InMemoryUserRepository::new(vec![inactive_user.clone()]);
    let inactive = McpPrincipal::resolve(
        |key| (key == "TRIAGE_MCP_PRINCIPAL_USER_ID").then(|| inactive_user.user_id.to_string()),
        &inactive_users,
    )
    .await;
    assert_eq!(
        inactive.expect_err("inactive user").code,
        TriageErrorCode::ConfigInvalid
    );
}

#[tokio::test]
async fn mcp_document_list_is_admin_only() {
    let harness = harness(8_192).await;
    let observation = call(
        &harness.registry,
        TOOL_DOCUMENT_LIST,
        json!({ "limit": 10 }),
        &harness.engineer,
    )
    .await;
    assert!(!observation.ok);
    assert_eq!(observation.error_code, Some(TriageErrorCode::Forbidden));

    let admin = harness
        .registry
        .call_now(TOOL_DOCUMENT_LIST, &json!({ "limit": 10 }), &harness.admin)
        .await;
    assert!(admin.observation.ok, "{}", admin.observation.message);
    let text = serde_json::to_string(&admin.structured.expect("structured")).expect("json");
    assert!(text.contains(DOC_ID));
    assert!(!text.contains("local://"), "no raw storage URI may leak");
}

#[tokio::test]
async fn mcp_sop_search_filters_pending_assets() {
    let harness = harness(8_192).await;
    let result = harness
        .registry
        .call_now(
            TOOL_SOP_SEARCH,
            &json!({ "query": "gateway down" }),
            &harness.engineer,
        )
        .await;
    assert!(
        result.observation.ok,
        "search must succeed: {}",
        result.observation.message
    );
    let structured = result.structured.expect("structured");
    assert_eq!(structured["status"], "matched");
    let citations = structured["citations"].as_array().expect("citations");
    assert_eq!(citations.len(), 1);
    let asset_ids = citations[0]["asset_ids"].as_array().expect("asset ids");
    assert_eq!(asset_ids.len(), 1, "only the approved asset survives");
    assert!(asset_ids[0].as_str().unwrap_or("").ends_with("img0"));
    assert!(!result.text.contains("img1"));
}

#[tokio::test]
async fn mcp_sop_search_reports_no_match_without_error() {
    let harness = harness(8_192).await;
    let gaps = harness.gaps.clone();
    let audit = Arc::new(InMemoryAuditSink::new());
    let retrieval = RetrievalService::new(
        Arc::new(StaticRetriever::default()),
        harness.assets.clone(),
        gaps.clone(),
    );
    let registry = ToolRegistry::new(
        retrieval,
        gaps.clone(),
        harness.sessions.clone(),
        harness.documents.clone(),
        harness.assets.clone(),
        audit,
        8_192,
    )
    .expect("registry");
    let result = registry
        .call_now(
            TOOL_SOP_SEARCH,
            &json!({ "query": "unknown symptom" }),
            &harness.engineer,
        )
        .await;
    assert!(result.observation.ok);
    let structured = result.structured.expect("structured");
    assert_eq!(structured["status"], "no_sop_match");
    assert!(structured["gap"].is_object());
    assert_eq!(gaps.all().await.len(), 1);
}

#[tokio::test]
async fn mcp_gap_record_scrubs_and_upserts() {
    let harness = harness(8_192).await;
    let arguments = json!({
        "segment": "EBIS",
        "query_text": "password=hunter2 at ORA-00942"
    });
    let first = harness
        .registry
        .call_now(TOOL_SOP_GAP_RECORD, &arguments, &harness.engineer)
        .await;
    assert!(first.observation.ok, "{}", first.observation.message);
    let gaps = harness.gaps.all().await;
    assert_eq!(gaps.len(), 1);
    assert!(!gaps[0].query_text.contains("hunter2"));
    assert!(gaps[0].query_text.contains("REDACTED_SECRET"));

    let second = harness
        .registry
        .call_now(TOOL_SOP_GAP_RECORD, &arguments, &harness.engineer)
        .await;
    assert!(second.observation.ok);
    assert_eq!(harness.gaps.all().await[0].occurrence_count, 2);

    let foreign = harness
        .registry
        .call_now(
            TOOL_SOP_GAP_RECORD,
            &json!({
                "segment": "EBIS",
                "query_text": "foreign session",
                "session_id": harness.other_session
            }),
            &harness.engineer,
        )
        .await;
    assert!(!foreign.observation.ok);
    assert_eq!(
        foreign.observation.error_code,
        Some(TriageErrorCode::SessionNotFound),
        "a foreign session must be indistinguishable from a missing one"
    );
}

#[tokio::test]
async fn mcp_handover_requires_owner_and_verdict() {
    let harness = harness(8_192).await;
    let foreign = call(
        &harness.registry,
        TOOL_HANDOVER_NOTE_GENERATE,
        json!({ "session_id": harness.other_session }),
        &harness.engineer,
    )
    .await;
    assert_eq!(
        foreign.error_code,
        Some(TriageErrorCode::SessionNotFound),
        "ownership denial must not reveal that the session exists"
    );

    let early = call(
        &harness.registry,
        TOOL_HANDOVER_NOTE_GENERATE,
        json!({ "session_id": harness.interview_session }),
        &harness.engineer,
    )
    .await;
    assert_eq!(early.error_code, Some(TriageErrorCode::StageConflict));

    let result = harness
        .registry
        .call_now(
            TOOL_HANDOVER_NOTE_GENERATE,
            &json!({ "session_id": harness.verdict_session }),
            &harness.engineer,
        )
        .await;
    assert!(result.observation.ok, "{}", result.observation.message);
    let structured = result.structured.expect("structured");
    let markdown = structured["markdown"].as_str().expect("markdown");
    assert!(markdown.contains("Handover Note"));
    assert!(markdown.contains("VERDICT"));
    assert!(markdown.contains("- Grounding: not_evaluated\n"));
    assert!(!markdown.contains("local://"));
    assert_eq!(harness.sessions.handovers().await.len(), 1);
}

#[tokio::test]
async fn mcp_handover_qualifies_rejected_verified_and_not_evaluated_verdicts() {
    use triage_engine::db::repositories::sessions::NewMessage;

    let harness = harness(8_192).await;
    let seed_verdict_case =
        |analysis_verified: Value, grounding_status: &str, include_verified_followup: bool| {
            let sessions = harness.sessions.clone();
            let owner_id = harness.engineer.user_id;
            let grounding_status = grounding_status.to_string();
            async move {
                let sid = make_session(&sessions, owner_id, "VERDICT").await;
                let hit = json!({
                    "doc_id": DOC_ID,
                    "source_filename": "SOP Workflow.docx",
                    "segment": "EBIS",
                    "doc_version": 2,
                    "section_heading": "Troubleshooting",
                    "content_sha256": sha256_bytes(b"chunk"),
                    "asset_ids": []
                });
                let mut messages = vec![NewMessage {
                    message_id: Uuid::new_v4(),
                    session_id: sid,
                    turn_index: 1,
                    role: "assistant".to_string(),
                    content: "verdict issued".to_string(),
                    tool_name: None,
                    is_error: None,
                    citations: Some(json!({
                        "status": "matched",
                        "hits": [hit],
                        "gap": null,
                        "grounding_status": grounding_status,
                        "analysis_verified": analysis_verified
                    })),
                    created_at: Utc::now(),
                }];
                if include_verified_followup {
                    messages.push(NewMessage {
                        message_id: Uuid::new_v4(),
                        session_id: sid,
                        turn_index: 2,
                        role: "assistant".to_string(),
                        content: "follow-up verified B".to_string(),
                        tool_name: None,
                        is_error: None,
                        citations: Some(json!({
                            "status": "matched",
                            "hits": [{
                                "doc_id": "doc-followup-b",
                                "source_filename": "SOP B.docx",
                                "segment": "EBIS",
                                "doc_version": 1,
                                "section_heading": "B",
                                "content_sha256": sha256_bytes(b"chunk-b"),
                                "asset_ids": []
                            }],
                            "gap": null,
                            "grounding_status": "verified",
                            "verdict_followup": true
                        })),
                        created_at: Utc::now(),
                    });
                }
                sessions
                    .apply_turn(
                        sid,
                        &StageAdvance {
                            stage: "VERDICT".to_string(),
                            fast_path: false,
                            verdict_kind: Some("grounded".to_string()),
                            slots: json!({ "symptom": "workflow error" }),
                            turn_count: if include_verified_followup { 3 } else { 2 },
                            hops: 0,
                            ambiguous_confirmations: 0,
                            updated_at: Utc::now(),
                        },
                        &messages,
                    )
                    .await
                    .expect("seed verdict messages");
                sid
            }
        };

    let rejected_sid = seed_verdict_case(json!(false), "unverified", true).await;
    let verified_sid = seed_verdict_case(json!(true), "verified", false).await;
    let unevaluated_sid = seed_verdict_case(json!(null), "not_evaluated", false).await;

    let cases = [
        (
            rejected_sid,
            "- Grounding: unverified\n",
            "- Verdict: grounded (unverified analysis)\n",
        ),
        (
            verified_sid,
            "- Grounding: verified\n",
            "- Verdict: grounded\n",
        ),
        (
            unevaluated_sid,
            "- Grounding: not_evaluated\n",
            "- Verdict: grounded\n",
        ),
    ];
    for (sid, expected_grounding, expected_verdict) in cases {
        let res = harness
            .registry
            .call_now(
                TOOL_HANDOVER_NOTE_GENERATE,
                &json!({ "session_id": sid }),
                &harness.engineer,
            )
            .await;
        assert!(res.observation.ok, "{}", res.observation.message);
        let returned_md = res.structured.expect("structured")["markdown"]
            .as_str()
            .expect("markdown")
            .to_string();
        let stored = harness
            .sessions
            .handovers()
            .await
            .into_iter()
            .find(|h| h.session_id == sid)
            .expect("stored handover");
        for md in [&returned_md, &stored.markdown] {
            assert!(md.contains(expected_grounding), "missing grounding: {md}");
            assert!(md.contains(expected_verdict), "missing verdict: {md}");
            assert!(md.contains(DOC_ID), "missing cited doc: {md}");
            assert!(
                !md.contains("doc-followup-b"),
                "verdict follow-up B must not leak into handover: {md}"
            );
        }
        assert_eq!(stored.citations.as_array().map(Vec::len), Some(1));
        assert_eq!(stored.citations[0]["doc_id"], DOC_ID);
    }
}

#[tokio::test]
async fn mcp_asset_metadata_hides_pending_and_never_exposes_uri() {
    let harness = harness(8_192).await;
    let pending = format!("{DOC_ID}:v2:img1");
    let approved = format!("{DOC_ID}:v2:img0");
    let observation = call(
        &harness.registry,
        TOOL_ASSET_METADATA,
        json!({ "asset_id": pending }),
        &harness.engineer,
    )
    .await;
    assert_eq!(observation.error_code, Some(TriageErrorCode::AssetNotFound));

    let admin = harness
        .registry
        .call_now(
            TOOL_ASSET_METADATA,
            &json!({ "asset_id": pending }),
            &harness.admin,
        )
        .await;
    assert!(admin.observation.ok);
    assert!(!admin.text.contains("local://"));

    let approved_result = harness
        .registry
        .call_now(
            TOOL_ASSET_METADATA,
            &json!({ "asset_id": approved }),
            &harness.engineer,
        )
        .await;
    assert!(approved_result.observation.ok);
}

#[tokio::test]
async fn mcp_asset_metadata_enforces_status_version_archive_and_acl() {
    let base = harness(8_192).await;
    let rejected = format!("{DOC_ID}:v2:img3");
    seed_asset(
        &base.assets,
        &rejected,
        AssetReviewStatus::Rejected,
        "rejected shot",
    )
    .await;
    let denied = call(
        &base.registry,
        TOOL_ASSET_METADATA,
        json!({ "asset_id": rejected }),
        &base.engineer,
    )
    .await;
    assert_eq!(denied.error_code, Some(TriageErrorCode::AssetNotFound));
    let admin = base
        .registry
        .call_now(
            TOOL_ASSET_METADATA,
            &json!({ "asset_id": rejected }),
            &base.admin,
        )
        .await;
    assert!(admin.observation.ok);
    assert!(admin.text.contains("rejected"));

    // An archived document hides its approved asset from user_kantor.
    base.documents
        .archive(DOC_ID, Utc::now())
        .await
        .expect("archive");
    let archived = call(
        &base.registry,
        TOOL_ASSET_METADATA,
        json!({ "asset_id": format!("{DOC_ID}:v2:img0") }),
        &base.engineer,
    )
    .await;
    assert_eq!(archived.error_code, Some(TriageErrorCode::AssetNotFound));

    // A newer active version hides the stale v2 asset from user_kantor.
    let stale = harness(8_192).await;
    stale
        .documents
        .promote_version(&promotion(
            3,
            vec!["user_kantor".to_string(), "admin_sop".to_string()],
        ))
        .await
        .expect("v3");
    let stale_denied = call(
        &stale.registry,
        TOOL_ASSET_METADATA,
        json!({ "asset_id": format!("{DOC_ID}:v2:img0") }),
        &stale.engineer,
    )
    .await;
    assert_eq!(
        stale_denied.error_code,
        Some(TriageErrorCode::AssetNotFound)
    );

    // admin_sop-only ACL: the engineer gets 404, the admin gets metadata.
    let acl = harness(8_192).await;
    let mut acl_doc = promotion(2, vec!["admin_sop".to_string()]);
    acl_doc.doc_id = "admin-doc-mcp".to_string();
    acl.documents
        .promote_version(&acl_doc)
        .await
        .expect("acl document");
    let acl_asset = "admin-doc-mcp:v2:img0";
    seed_asset_for(
        &acl.assets,
        "admin-doc-mcp",
        2,
        acl_asset,
        AssetReviewStatus::Approved,
        "admin only",
    )
    .await;
    let acl_denied = call(
        &acl.registry,
        TOOL_ASSET_METADATA,
        json!({ "asset_id": acl_asset }),
        &acl.engineer,
    )
    .await;
    assert_eq!(acl_denied.error_code, Some(TriageErrorCode::AssetNotFound));
    let acl_admin = acl
        .registry
        .call_now(
            TOOL_ASSET_METADATA,
            &json!({ "asset_id": acl_asset }),
            &acl.admin,
        )
        .await;
    assert!(acl_admin.observation.ok);
}

#[tokio::test]
async fn mcp_argument_limits_are_enforced_before_deserialization() {
    let harness = harness(8_192).await;
    let huge = json!({ "query": "x".repeat(9_000) });
    let observation = call(&harness.registry, TOOL_SOP_SEARCH, huge, &harness.engineer).await;
    assert_eq!(
        observation.error_code,
        Some(TriageErrorCode::ToolValidationFailed)
    );

    let mut deep = json!("leaf");
    for _ in 0..9 {
        deep = json!({ "n": deep });
    }
    let observation = call(
        &harness.registry,
        TOOL_SOP_SEARCH,
        json!({ "query": deep }),
        &harness.engineer,
    )
    .await;
    assert_eq!(
        observation.error_code,
        Some(TriageErrorCode::ToolValidationFailed)
    );

    let mut wide = serde_json::Map::new();
    for index in 0..65 {
        wide.insert(format!("k{index}"), json!(index));
    }
    let observation = call(
        &harness.registry,
        TOOL_SOP_SEARCH,
        Value::Object(wide),
        &harness.engineer,
    )
    .await;
    assert_eq!(
        observation.error_code,
        Some(TriageErrorCode::ToolValidationFailed)
    );
}

#[tokio::test]
async fn mcp_unknown_tools_and_fields_are_observations() {
    let harness = harness(8_192).await;
    let unknown = call(
        &harness.registry,
        "shell_exec",
        json!({}),
        &harness.engineer,
    )
    .await;
    assert!(!unknown.ok);
    assert_eq!(unknown.error_code, Some(TriageErrorCode::ToolNotAllowed));

    let invalid = call(
        &harness.registry,
        TOOL_SOP_SEARCH,
        json!({ "query": "x", "extra": true }),
        &harness.engineer,
    )
    .await;
    assert!(!invalid.ok);
    assert_eq!(
        invalid.error_code,
        Some(TriageErrorCode::ToolValidationFailed)
    );

    let events = harness.audit.events().await;
    let receipts = events
        .iter()
        .filter(|event| event.kind == AuditEventKind::ToolReceipt)
        .collect::<Vec<_>>();
    assert_eq!(receipts.len(), 2, "every call writes a receipt");
    for receipt in receipts {
        assert_eq!(
            receipt.actor_user_id,
            Some(harness.engineer.user_id),
            "MCP tool execution must be attributed in audit_log"
        );
    }
}

#[tokio::test]
async fn mcp_large_results_are_truncated_and_receipted() {
    let harness = harness(1_024).await;
    let result = harness
        .registry
        .call_now(
            TOOL_ASSET_METADATA,
            &json!({ "asset_id": format!("{DOC_ID}:v2:img2") }),
            &harness.admin,
        )
        .await;
    assert!(result.observation.ok);
    assert!(result.observation.truncated);
    assert!(result.observation.message.chars().count() <= 500);
    assert!(result.text.len() <= 1_024);
    assert!(result.structured.is_none());

    let events = harness.audit.events().await;
    let receipt = events
        .iter()
        .find(|event| event.kind == AuditEventKind::ToolReceipt)
        .expect("receipt");
    assert_eq!(receipt.detail["truncated"], true);
}

#[tokio::test]
async fn mcp_tool_definitions_match_the_whitelist() {
    assert_eq!(
        TOOL_WHITELIST,
        [
            TOOL_SOP_SEARCH,
            TOOL_SOP_GAP_RECORD,
            TOOL_HANDOVER_NOTE_GENERATE,
            TOOL_DOCUMENT_LIST,
            TOOL_ASSET_METADATA,
            TOOL_TEMPORAL_PROVENANCE,
            TOOL_KANBAN_CARD_LOOKUP,
        ]
    );
    for banned in ["shell", "sqlplus", "ssh", "oracle", "siebel"] {
        assert!(!TOOL_WHITELIST.iter().any(|name| name.contains(banned)));
    }
    let harness = harness(8_192).await;
    let definitions = harness.registry.tool_definitions();
    let names: Vec<String> = definitions
        .iter()
        .map(|tool| tool.name.to_string())
        .collect();
    let expected: Vec<String> = TOOL_WHITELIST.iter().map(|name| name.to_string()).collect();
    assert_eq!(names, expected);
    for definition in &definitions {
        assert!(!definition.input_schema.is_empty());
    }
}

#[tokio::test]
async fn temporal_provenance_tool_enforces_rbac_and_validates_args() {
    use triage_engine::memory::{
        EvalProposalProvenance, EvalProvenanceSyncInput, InMemoryTemporalMemoryRepository,
        SopRevisionSyncInput, TemporalMemoryService,
    };

    let audit = Arc::new(InMemoryAuditSink::new());
    let mem_repo = Arc::new(InMemoryTemporalMemoryRepository::new());
    let mem_svc = Arc::new(TemporalMemoryService::new(mem_repo, audit.clone(), None));
    mem_svc
        .record_sop_revision(SopRevisionSyncInput {
            doc_id: "sop-mcp-1".to_string(),
            doc_version: 1,
            source_filename: "SOP-EBIS.docx".to_string(),
            segment: SopSegment::Ebis,
            valid_from: Utc::now() - chrono::Duration::minutes(5),
            allow_rollback: false,
            chunk_texts: vec!["Fix SBL-EXL-00151 on S_ORDER".to_string()],
            actor_user_id: None,
            request_id: None,
        })
        .await
        .expect("seed sop");
    mem_svc
        .record_eval_provenance(EvalProvenanceSyncInput {
            run_id: Uuid::new_v4(),
            evaluator_version: "f6-v1".to_string(),
            segments: vec![SopSegment::Ebis],
            evaluated_count: 2,
            unmeasured_count: 0,
            proposals: vec![EvalProposalProvenance {
                proposal_id: Uuid::new_v4(),
                segment: SopSegment::Ebis,
                target_path: "skills/ebis.md".to_string(),
                branch_name: "hermes/secret-branch".to_string(),
                finding_count: 2,
            }],
            valid_at: Utc::now() - chrono::Duration::minutes(2),
        })
        .await
        .expect("seed eval");

    let gaps = Arc::new(InMemoryGapRepository::new());
    let sessions = Arc::new(InMemorySessionRepository::new());
    let documents = Arc::new(InMemoryDocumentRepository::new());
    let assets = Arc::new(InMemoryAssetRepository::with_documents(documents.clone()));
    let retrieval = RetrievalService::new(
        Arc::new(StaticRetriever::default()),
        assets.clone(),
        gaps.clone(),
    );
    let registry = ToolRegistry::new(
        retrieval,
        gaps,
        sessions,
        documents,
        assets,
        audit.clone(),
        8_192,
    )
    .expect("registry")
    .with_temporal_memory(mem_svc);

    let engineer = McpPrincipal::new(Uuid::new_v4(), "eng", Role::UserKantor);
    let admin = McpPrincipal::new(Uuid::new_v4(), "adm", Role::AdminSop);

    // Engineer cannot read admin_only eval provenance.
    let eng_eval = registry
        .call_now(
            TOOL_TEMPORAL_PROVENANCE,
            &json!({ "q": "hermes/secret-branch", "limit": 5 }),
            &engineer,
        )
        .await;
    assert!(!eng_eval.observation.is_error());
    assert!(eng_eval.text.contains("\"items\":[]"));

    // Admin can read admin_only eval provenance.
    let adm_eval = registry
        .call_now(
            TOOL_TEMPORAL_PROVENANCE,
            &json!({ "q": "hermes/secret-branch", "limit": 5 }),
            &admin,
        )
        .await;
    assert!(!adm_eval.observation.is_error());
    assert!(adm_eval.text.contains("hermes/secret-branch"));

    // Engineer can read office SOP provenance.
    let eng_sop = registry
        .call_now(
            TOOL_TEMPORAL_PROVENANCE,
            &json!({ "q": "SBL-EXL-00151", "segment": "EBIS", "limit": 5 }),
            &engineer,
        )
        .await;
    assert!(!eng_sop.observation.is_error());
    assert!(eng_sop.text.contains("SBL-EXL-00151"));

    // Invalid limit (> 20 or 0) and invalid as_of fail closed as observation errors.
    for bad_args in [
        json!({ "limit": 99 }),
        json!({ "limit": 0 }),
        json!({ "as_of": "not-a-timestamp" }),
    ] {
        let bad = registry
            .call_now(TOOL_TEMPORAL_PROVENANCE, &bad_args, &engineer)
            .await;
        assert!(bad.observation.is_error(), "args={bad_args}");
    }

    // Valid RFC 3339 as_of succeeds.
    let valid_as_of = registry
        .call_now(
            TOOL_TEMPORAL_PROVENANCE,
            &json!({ "as_of": Utc::now().to_rfc3339(), "segment": "EBIS", "limit": 5 }),
            &engineer,
        )
        .await;
    assert!(!valid_as_of.observation.is_error());
}
