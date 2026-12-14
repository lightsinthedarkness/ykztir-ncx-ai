//! Integration & security tests for Visual Workflow Builder & Unified Operations Kanban (`F15`).

use std::sync::Arc;

use async_trait::async_trait;
use axum::body::{to_bytes, Body};
use axum::http::{header, Request, StatusCode};
use chrono::Utc;
use serde_json::json;
use tower::ServiceExt;
use triage_engine::api::router::router;
use triage_engine::api::state::ApiState;
use triage_engine::db::InMemoryUserRepository;
use triage_engine::{
    validate_and_scrub_graph, AppState, Argon2Config, AuditEventKind, ChainedAuditSink,
    CompletionRequest, CompletionResponse, ErrorEnvelope, InMemoryAuditStore,
    InMemoryDurableJobRepository, InMemoryKanbanRepository, InMemoryWorkflowRepository, JwtConfig,
    JwtSigner, KanbanCardKind, KanbanCardPage, KanbanCardRecord, KanbanColumn, KanbanPriority,
    RateLimitConfig, RateLimiter, Role, TriageError, TriageErrorCode, TriageModelClient,
    UserRecord, WorkflowEdge, WorkflowGraph, WorkflowNode, WorkflowNodeKind, WorkflowNodePosition,
    WorkflowNodeStatus, WorkflowPage, WorkflowRecord, WorkflowRunDetail, WorkflowRunPage,
    WorkflowRunStatus,
};
use uuid::Uuid;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

struct StubModel {
    reply: String,
}

#[async_trait]
impl TriageModelClient for StubModel {
    fn provider_id(&self) -> &'static str {
        "stub-local"
    }

    async fn health(&self) -> Result<(), TriageError> {
        Ok(())
    }

    async fn complete(
        &self,
        request: CompletionRequest,
    ) -> Result<CompletionResponse, TriageError> {
        assert_eq!(request.enable_thinking, Some(false));
        assert!(request.messages[0]
            .content
            .contains("<untrusted_workflow_input>"));
        Ok(CompletionResponse {
            provider_id: "stub-local".to_string(),
            content: self.reply.clone(),
            estimated_tokens: 16,
            usage: None,
            fallbacks: Vec::new(),
        })
    }
}

fn build_app(
    model: Option<Arc<dyn TriageModelClient>>,
    webhook_allowlist: Vec<triage_engine::AllowedOrigin>,
) -> (
    axum::Router,
    Arc<InMemoryAuditStore>,
    Arc<InMemoryKanbanRepository>,
    Arc<InMemoryWorkflowRepository>,
    String,
    String,
) {
    let pw = Argon2Config::fast();
    let office = UserRecord::new(
        Uuid::new_v4(),
        "office.wf",
        pw.hash_password("Pass123456!").expect("hash"),
        Role::UserKantor,
    );
    let admin = UserRecord::new(
        Uuid::new_v4(),
        "admin.wf",
        pw.hash_password("Pass123456!").expect("hash"),
        Role::AdminSop,
    );
    let users = Arc::new(InMemoryUserRepository::new(vec![
        office.clone(),
        admin.clone(),
    ]));
    let jwt = Arc::new(
        JwtSigner::new(JwtConfig {
            secret: "w".repeat(32),
            issuer: "ykztir-ncx-ai".to_string(),
            audience: "triage-api".to_string(),
            access_token_ttl_secs: 900,
        })
        .expect("jwt"),
    );
    let audit_store = Arc::new(InMemoryAuditStore::new());
    let audit = Arc::new(ChainedAuditSink::new(audit_store.clone()));
    let limiter = Arc::new(RateLimiter::new());
    let app_state = AppState::new(
        jwt.clone(),
        users,
        limiter,
        RateLimitConfig::default(),
        audit,
    );
    let kanban = Arc::new(InMemoryKanbanRepository::new());
    let workflows = Arc::new(InMemoryWorkflowRepository::new());
    let jobs = Arc::new(InMemoryDurableJobRepository::new());
    let tmp = tempfile::tempdir().expect("tempdir");
    let mut state = ApiState::new(app_state, tmp.path().to_path_buf())
        .with_audit_store(audit_store.clone())
        .with_jobs(jobs)
        .with_kanban(kanban.clone())
        .with_workflows(workflows.clone())
        .with_workflow_webhook_allowlist(webhook_allowlist);
    if let Some(m) = model {
        state = state.with_model(m);
    }
    let (office_tok, _) = jwt
        .issue_access_token(&office, Uuid::new_v4(), Utc::now())
        .expect("office jwt");
    let (admin_tok, _) = jwt
        .issue_access_token(&admin, Uuid::new_v4(), Utc::now())
        .expect("admin jwt");
    (
        router(state),
        audit_store,
        kanban,
        workflows,
        office_tok,
        admin_tok,
    )
}

async fn json_body<T: serde::de::DeserializeOwned>(resp: axum::response::Response) -> T {
    let bytes = to_bytes(resp.into_body(), 2 * 1024 * 1024)
        .await
        .expect("read body");
    serde_json::from_slice(&bytes).expect("parse json")
}

#[test]
fn dag_validator_rejects_cycles_orphans_bad_ancestors_and_scrubs_secrets() {
    // 1. Cycle rejected
    let cyclic = WorkflowGraph {
        nodes: vec![
            WorkflowNode {
                id: "t1".into(),
                kind: WorkflowNodeKind::ManualTrigger,
                label: "Start".into(),
                position: WorkflowNodePosition { x: 0.0, y: 0.0 },
                config: json!({}),
            },
            WorkflowNode {
                id: "a1".into(),
                kind: WorkflowNodeKind::KnowledgeConsistencySync,
                label: "A".into(),
                position: WorkflowNodePosition { x: 100.0, y: 0.0 },
                config: json!({}),
            },
            WorkflowNode {
                id: "a2".into(),
                kind: WorkflowNodeKind::PeriodicTriageReportDraft,
                label: "B".into(),
                position: WorkflowNodePosition { x: 200.0, y: 0.0 },
                config: json!({}),
            },
        ],
        edges: vec![
            WorkflowEdge {
                id: "e1".into(),
                source: "t1".into(),
                target: "a1".into(),
                condition_branch: triage_engine::EdgeBranch::Always,
            },
            WorkflowEdge {
                id: "e2".into(),
                source: "a1".into(),
                target: "a2".into(),
                condition_branch: triage_engine::EdgeBranch::Always,
            },
            WorkflowEdge {
                id: "e3".into(),
                source: "a2".into(),
                target: "a1".into(),
                condition_branch: triage_engine::EdgeBranch::Always,
            },
        ],
    };
    let err = validate_and_scrub_graph(cyclic).expect_err("cycle must fail");
    assert_eq!(err.code, TriageErrorCode::InvalidArgument);

    // 2. Non-ancestor source_node_id rejected
    let bad_ancestor = WorkflowGraph {
        nodes: vec![
            WorkflowNode {
                id: "t1".into(),
                kind: WorkflowNodeKind::ManualTrigger,
                label: "Start".into(),
                position: WorkflowNodePosition { x: 0.0, y: 0.0 },
                config: json!({}),
            },
            WorkflowNode {
                id: "c1".into(),
                kind: WorkflowNodeKind::ConditionBranch,
                label: "Check".into(),
                position: WorkflowNodePosition { x: 100.0, y: 0.0 },
                config: json!({
                    "source_node_id": "a2",
                    "field_path": "findings_count",
                    "operator": "gte",
                    "compare_value": 0
                }),
            },
            WorkflowNode {
                id: "a2".into(),
                kind: WorkflowNodeKind::SopFreshnessAudit,
                label: "Audit".into(),
                position: WorkflowNodePosition { x: 200.0, y: 0.0 },
                config: json!({}),
            },
        ],
        edges: vec![
            WorkflowEdge {
                id: "e1".into(),
                source: "t1".into(),
                target: "c1".into(),
                condition_branch: triage_engine::EdgeBranch::Always,
            },
            WorkflowEdge {
                id: "e2".into(),
                source: "c1".into(),
                target: "a2".into(),
                condition_branch: triage_engine::EdgeBranch::True,
            },
        ],
    };
    assert_eq!(
        validate_and_scrub_graph(bad_ancestor)
            .expect_err("downstream source_node_id must fail")
            .code,
        TriageErrorCode::InvalidArgument
    );

    // 3. Valid graph scrubs secrets in label and config
    let valid = WorkflowGraph {
        nodes: vec![
            WorkflowNode {
                id: "t1".into(),
                kind: WorkflowNodeKind::ScheduleTrigger,
                label: "Cron password=supersecret".into(),
                position: WorkflowNodePosition { x: 0.0, y: 0.0 },
                config: json!({ "interval_secs": 900 }),
            },
            WorkflowNode {
                id: "k1".into(),
                kind: WorkflowNodeKind::CreateKanbanCard,
                label: "Create Card".into(),
                position: WorkflowNodePosition { x: 200.0, y: 0.0 },
                config: json!({
                    "title": "Check API_KEY=leakvalue123",
                    "description": "details",
                    "column_status": "backlog"
                }),
            },
        ],
        edges: vec![WorkflowEdge {
            id: "e1".into(),
            source: "t1".into(),
            target: "k1".into(),
            condition_branch: triage_engine::EdgeBranch::Always,
        }],
    };
    let validated = validate_and_scrub_graph(valid).expect("valid graph");
    assert_eq!(validated.schedule_interval_secs, Some(900));
    assert!(!validated.graph.nodes[0].label.contains("supersecret"));
    assert!(!validated.graph.nodes[1]
        .config
        .to_string()
        .contains("leakvalue123"));
}

#[tokio::test]
async fn full_workflow_pause_kanban_move_resume_and_audit_chain_e2e() {
    let model: Arc<dyn TriageModelClient> = Arc::new(StubModel {
        reply: "Ringkasan AI bersih tanpa password=secret123".to_string(),
    });
    let (app, audit_store, _kanban, _wf, office_tok, admin_tok) = build_app(Some(model), vec![]);

    // 1. user_kantor receives 403 on both workflows and kanban endpoints
    for uri in ["/api/v1/admin/workflows", "/api/v1/admin/kanban/cards"] {
        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(uri)
                    .header(header::AUTHORIZATION, format!("Bearer {office_tok}"))
                    .body(Body::empty())
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(resp.status(), StatusCode::FORBIDDEN);
    }

    // 2. Create workflow: manual_trigger -> sop_freshness_audit -> condition_branch (true) ->
    //    local_ai_summarize -> human_approval_gate -> create_kanban_card
    //    (plus false branch skipped_node)
    let create_payload = json!({
        "name": "Audit SOP Otomatis + Approval",
        "description": "Alur audit SOP ber-approval",
        "is_active": true,
        "graph": {
            "nodes": [
                { "id": "n_trig", "kind": "manual_trigger", "label": "Manual", "position": { "x": 0, "y": 0 }, "config": {} },
                { "id": "n_audit", "kind": "sop_freshness_audit", "label": "Audit SOP", "position": { "x": 200, "y": 0 }, "config": { "stale_days": 90 } },
                { "id": "n_cond", "kind": "condition_branch", "label": "Cek Scan", "position": { "x": 400, "y": 0 }, "config": { "source_node_id": "n_audit", "field_path": "items_scanned", "operator": "gte", "compare_value": 0 } },
                { "id": "n_skip", "kind": "periodic_triage_report_draft", "label": "False Branch", "position": { "x": 600, "y": 150 }, "config": {} },
                { "id": "n_ai", "kind": "local_ai_summarize", "label": "Ringkas AI", "position": { "x": 600, "y": 0 }, "config": { "source_node_id": "n_audit", "instruction": "Ringkas temuan SOP.", "max_tokens": 256 } },
                { "id": "n_gate", "kind": "human_approval_gate", "label": "Approval Admin", "position": { "x": 800, "y": 0 }, "config": { "title": "Setujui hasil audit {{run_id}}", "description": "{{summary}}", "priority": "high" } },
                { "id": "n_card", "kind": "create_kanban_card", "label": "Buat Kartu Follow-up", "position": { "x": 1000, "y": 0 }, "config": { "title": "Tindak lanjut SOP", "description": "{{summary}}", "column_status": "backlog", "priority": "medium", "card_kind": "workflow_task" } }
            ],
            "edges": [
                { "id": "e1", "source": "n_trig", "target": "n_audit" },
                { "id": "e2", "source": "n_audit", "target": "n_cond" },
                { "id": "e3", "source": "n_cond", "target": "n_ai", "condition_branch": "true" },
                { "id": "e4", "source": "n_cond", "target": "n_skip", "condition_branch": "false" },
                { "id": "e5", "source": "n_ai", "target": "n_gate" },
                { "id": "e6", "source": "n_gate", "target": "n_card" }
            ]
        }
    });
    let create_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/admin/workflows")
                .header(header::AUTHORIZATION, format!("Bearer {admin_tok}"))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(create_payload.to_string()))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(create_resp.status(), StatusCode::CREATED);
    let wf: WorkflowRecord = json_body(create_resp).await;
    assert_eq!(wf.version, 1);

    // 3. Optimistic version conflict on PUT with wrong expected_version -> 409
    let conflict_put = app
        .clone()
        .oneshot(
            Request::builder()
                .method("PUT")
                .uri(format!("/api/v1/admin/workflows/{}", wf.workflow_id))
                .header(header::AUTHORIZATION, format!("Bearer {admin_tok}"))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    json!({
                        "expected_version": 99,
                        "name": "Stale Edit",
                        "description": "",
                        "is_active": true,
                        "graph": wf.graph
                    })
                    .to_string(),
                ))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(conflict_put.status(), StatusCode::CONFLICT);

    // 4. Trigger run -> pauses at n_gate (`waiting_approval`), skips n_skip, scrubs AI output
    let run_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/api/v1/admin/workflows/{}/runs", wf.workflow_id))
                .header(header::AUTHORIZATION, format!("Bearer {admin_tok}"))
                .body(Body::empty())
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(run_resp.status(), StatusCode::CREATED);
    let detail: WorkflowRunDetail = json_body(run_resp).await;
    assert_eq!(detail.run.status, WorkflowRunStatus::WaitingApproval);
    assert_eq!(detail.run.paused_node_id.as_deref(), Some("n_gate"));
    let ai_node = detail
        .node_runs
        .iter()
        .find(|n| n.node_id == "n_ai")
        .expect("n_ai");
    assert_eq!(ai_node.status, WorkflowNodeStatus::Completed);
    assert!(!ai_node.output_json.to_string().contains("secret123"));

    // 5. Approval Kanban card exists in `awaiting_approval`
    let cards_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/admin/kanban/cards?column_status=awaiting_approval")
                .header(header::AUTHORIZATION, format!("Bearer {admin_tok}"))
                .body(Body::empty())
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(cards_resp.status(), StatusCode::OK);
    let cards: KanbanCardPage = json_body(cards_resp).await;
    assert_eq!(cards.items.len(), 1);
    let approval_card = &cards.items[0];
    assert_eq!(approval_card.card_kind, KanbanCardKind::Approval);
    assert_eq!(approval_card.workflow_run_id, Some(detail.run.run_id));

    // 6. Moving approval card directly to `backlog` is rejected with 409 REVIEW_CONFLICT
    let bad_move = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!(
                    "/api/v1/admin/kanban/cards/{}/move",
                    approval_card.card_id
                ))
                .header(header::AUTHORIZATION, format!("Bearer {admin_tok}"))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    json!({ "target_column": "backlog" }).to_string(),
                ))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(bad_move.status(), StatusCode::CONFLICT);
    let bad_env: ErrorEnvelope = json_body(bad_move).await;
    assert_eq!(bad_env.error.code, TriageErrorCode::ReviewConflict);

    // 7. Moving approval card to `done` resumes the workflow and creates the downstream card!
    let approve_move = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!(
                    "/api/v1/admin/kanban/cards/{}/move",
                    approval_card.card_id
                ))
                .header(header::AUTHORIZATION, format!("Bearer {admin_tok}"))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    json!({
                        "target_column": "done",
                        "review_note": "Approved via Kanban board"
                    })
                    .to_string(),
                ))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(approve_move.status(), StatusCode::OK);
    let moved_card: KanbanCardRecord = json_body(approve_move).await;
    assert_eq!(moved_card.column_status, KanbanColumn::Done);
    assert_eq!(
        moved_card.review_note.as_deref(),
        Some("Approved via Kanban board")
    );

    // 8. Verify run is now Completed and downstream n_card created a `workflow_task` card
    let final_run_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/api/v1/admin/workflow-runs/{}", detail.run.run_id))
                .header(header::AUTHORIZATION, format!("Bearer {admin_tok}"))
                .body(Body::empty())
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(final_run_resp.status(), StatusCode::OK);
    let final_detail: WorkflowRunDetail = json_body(final_run_resp).await;
    assert_eq!(final_detail.run.status, WorkflowRunStatus::Completed);
    let downstream = final_detail
        .node_runs
        .iter()
        .find(|n| n.node_id == "n_card")
        .expect("n_card");
    assert_eq!(downstream.status, WorkflowNodeStatus::Completed);
    let skipped = final_detail
        .node_runs
        .iter()
        .find(|n| n.node_id == "n_skip")
        .expect("n_skip");
    assert_eq!(skipped.status, WorkflowNodeStatus::Skipped);

    let backlog_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/admin/kanban/cards?column_status=backlog")
                .header(header::AUTHORIZATION, format!("Bearer {admin_tok}"))
                .body(Body::empty())
                .expect("req"),
        )
        .await
        .expect("resp");
    let backlog_cards: KanbanCardPage = json_body(backlog_resp).await;
    assert_eq!(backlog_cards.items.len(), 1);
    assert_eq!(
        backlog_cards.items[0].card_kind,
        KanbanCardKind::WorkflowTask
    );

    // 9. Double-resume returns 409 REVIEW_CONFLICT
    let dup_resume = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!(
                    "/api/v1/admin/workflow-runs/{}/resume",
                    detail.run.run_id
                ))
                .header(header::AUTHORIZATION, format!("Bearer {admin_tok}"))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(json!({ "decision": "approve" }).to_string()))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(dup_resume.status(), StatusCode::CONFLICT);

    // 10. Audit hash-chain remains unbroken and contains F15 events
    let verify_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/admin/audit/verify")
                .header(header::AUTHORIZATION, format!("Bearer {admin_tok}"))
                .body(Body::empty())
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(verify_resp.status(), StatusCode::OK);
    let verify_json: serde_json::Value = json_body(verify_resp).await;
    assert_eq!(verify_json["first_broken_seq"], serde_json::Value::Null);

    let list_audit_resp = app
        .oneshot(
            Request::builder()
                .uri("/api/v1/admin/audit?limit=100")
                .header(header::AUTHORIZATION, format!("Bearer {admin_tok}"))
                .body(Body::empty())
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(list_audit_resp.status(), StatusCode::OK);
    let audit_json: serde_json::Value = json_body(list_audit_resp).await;
    let items = audit_json["items"].as_array().expect("audit items");
    assert!(items
        .iter()
        .any(|r| r["event_type"] == AuditEventKind::WorkflowSaved.as_str()));
    assert!(items
        .iter()
        .any(|r| r["event_type"] == AuditEventKind::WorkflowRunResumed.as_str()));
    assert!(items
        .iter()
        .any(|r| r["event_type"] == AuditEventKind::KanbanCardCreated.as_str()));
    let _ = audit_store;
}

#[tokio::test]
async fn internal_webhook_fail_closed_and_exact_origin_allowlist() {
    let mock = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/hook"))
        .respond_with(ResponseTemplate::new(200).set_body_string("ok"))
        .mount(&mock)
        .await;

    let hook_url = format!("{}/hook", mock.uri());
    let wf_body = json!({
        "name": "Webhook Test",
        "description": "",
        "is_active": false,
        "graph": {
            "nodes": [
                { "id": "t1", "kind": "manual_trigger", "label": "Start", "position": { "x": 0, "y": 0 }, "config": {} },
                { "id": "w1", "kind": "internal_webhook", "label": "Notify", "position": { "x": 200, "y": 0 }, "config": { "url": hook_url } }
            ],
            "edges": [
                { "id": "e1", "source": "t1", "target": "w1" }
            ]
        }
    });

    // Empty allowlist -> fail-closed TOOL_NOT_ALLOWED
    let (app_closed, _, _, _, _, admin_tok) = build_app(None, vec![]);
    let created: WorkflowRecord = json_body(
        app_closed
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/admin/workflows")
                    .header(header::AUTHORIZATION, format!("Bearer {admin_tok}"))
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(wf_body.to_string()))
                    .expect("req"),
            )
            .await
            .expect("resp"),
    )
    .await;
    let failed_detail: WorkflowRunDetail = json_body(
        app_closed
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!(
                        "/api/v1/admin/workflows/{}/runs",
                        created.workflow_id
                    ))
                    .header(header::AUTHORIZATION, format!("Bearer {admin_tok}"))
                    .body(Body::empty())
                    .expect("req"),
            )
            .await
            .expect("resp"),
    )
    .await;
    assert_eq!(failed_detail.run.status, WorkflowRunStatus::Failed);
    assert_eq!(
        failed_detail.run.error_code.as_deref(),
        Some("TOOL_NOT_ALLOWED")
    );

    // Exact origin allowlist -> succeeds cleanly
    let allowlist = triage_engine::workflows::parse_webhook_allowlist(&mock.uri()).expect("origin");
    let (app_open, _, _, _, _, admin_tok_2) = build_app(None, allowlist);
    let created2: WorkflowRecord = json_body(
        app_open
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/admin/workflows")
                    .header(header::AUTHORIZATION, format!("Bearer {admin_tok_2}"))
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(wf_body.to_string()))
                    .expect("req"),
            )
            .await
            .expect("resp"),
    )
    .await;
    let ok_detail: WorkflowRunDetail = json_body(
        app_open
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!(
                        "/api/v1/admin/workflows/{}/runs",
                        created2.workflow_id
                    ))
                    .header(header::AUTHORIZATION, format!("Bearer {admin_tok_2}"))
                    .body(Body::empty())
                    .expect("req"),
            )
            .await
            .expect("resp"),
    )
    .await;
    assert_eq!(ok_detail.run.status, WorkflowRunStatus::Completed);
}

#[tokio::test]
async fn kanban_manual_crud_archive_and_reject_workflow_flow() {
    let (app, _, _, _, _, admin_tok) = build_app(None, vec![]);

    // Create manual card + update + archive
    let created: KanbanCardRecord = json_body(
        app.clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/admin/kanban/cards")
                    .header(header::AUTHORIZATION, format!("Bearer {admin_tok}"))
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        json!({
                            "title": "Review SOP Siebel",
                            "description": "Periksa password=hiddenpass",
                            "priority": "urgent"
                        })
                        .to_string(),
                    ))
                    .expect("req"),
            )
            .await
            .expect("resp"),
    )
    .await;
    assert_eq!(created.priority, KanbanPriority::Urgent);
    assert!(!created.description.contains("hiddenpass"));

    let updated: KanbanCardRecord = json_body(
        app.clone()
            .oneshot(
                Request::builder()
                    .method("PATCH")
                    .uri(format!("/api/v1/admin/kanban/cards/{}", created.card_id))
                    .header(header::AUTHORIZATION, format!("Bearer {admin_tok}"))
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        json!({ "title": "Review SOP Siebel v2" }).to_string(),
                    ))
                    .expect("req"),
            )
            .await
            .expect("resp"),
    )
    .await;
    assert_eq!(updated.title, "Review SOP Siebel v2");

    let archived: KanbanCardRecord = json_body(
        app.clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!(
                        "/api/v1/admin/kanban/cards/{}/archive",
                        created.card_id
                    ))
                    .header(header::AUTHORIZATION, format!("Bearer {admin_tok}"))
                    .body(Body::empty())
                    .expect("req"),
            )
            .await
            .expect("resp"),
    )
    .await;
    assert!(archived.archived_at.is_some());

    // Create workflow with approval gate, trigger, then reject via resume endpoint
    let wf: WorkflowRecord = json_body(
        app.clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/admin/workflows")
                    .header(header::AUTHORIZATION, format!("Bearer {admin_tok}"))
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        json!({
                            "name": "Reject Flow",
                            "description": "",
                            "is_active": true,
                            "graph": {
                                "nodes": [
                                    { "id": "t1", "kind": "manual_trigger", "label": "Start", "position": { "x": 0, "y": 0 }, "config": {} },
                                    { "id": "g1", "kind": "human_approval_gate", "label": "Gate", "position": { "x": 200, "y": 0 }, "config": { "title": "Butuh review" } },
                                    { "id": "c1", "kind": "create_kanban_card", "label": "Downstream", "position": { "x": 400, "y": 0 }, "config": { "title": "Never created" } }
                                ],
                                "edges": [
                                    { "id": "e1", "source": "t1", "target": "g1" },
                                    { "id": "e2", "source": "g1", "target": "c1" }
                                ]
                            }
                        })
                        .to_string(),
                    ))
                    .expect("req"),
            )
            .await
            .expect("resp"),
    )
    .await;
    let detail: WorkflowRunDetail = json_body(
        app.clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/api/v1/admin/workflows/{}/runs", wf.workflow_id))
                    .header(header::AUTHORIZATION, format!("Bearer {admin_tok}"))
                    .body(Body::empty())
                    .expect("req"),
            )
            .await
            .expect("resp"),
    )
    .await;
    let rejected: WorkflowRunDetail = json_body(
        app.clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!(
                        "/api/v1/admin/workflow-runs/{}/resume",
                        detail.run.run_id
                    ))
                    .header(header::AUTHORIZATION, format!("Bearer {admin_tok}"))
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        json!({ "decision": "reject", "review_note": "Belum sesuai SOP" })
                            .to_string(),
                    ))
                    .expect("req"),
            )
            .await
            .expect("resp"),
    )
    .await;
    assert_eq!(rejected.run.status, WorkflowRunStatus::Rejected);
    let skipped_c1 = rejected
        .node_runs
        .iter()
        .find(|n| n.node_id == "c1")
        .expect("c1");
    assert_eq!(skipped_c1.status, WorkflowNodeStatus::Skipped);

    // List workflows & runs endpoints work
    let wfs: WorkflowPage = json_body(
        app.clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/admin/workflows")
                    .header(header::AUTHORIZATION, format!("Bearer {admin_tok}"))
                    .body(Body::empty())
                    .expect("req"),
            )
            .await
            .expect("resp"),
    )
    .await;
    assert_eq!(wfs.items.len(), 1);
    let runs: WorkflowRunPage = json_body(
        app.oneshot(
            Request::builder()
                .uri("/api/v1/admin/workflow-runs")
                .header(header::AUTHORIZATION, format!("Bearer {admin_tok}"))
                .body(Body::empty())
                .expect("req"),
        )
        .await
        .expect("resp"),
    )
    .await;
    assert_eq!(runs.items.len(), 1);
}

#[test]
fn dag_validation_conditions_allowlist_and_secret_key_scrubbing_comprehensive() {
    use triage_engine::workflows::{
        evaluate_condition, is_url_origin_allowed, parse_webhook_allowlist,
    };
    use triage_engine::{ConditionOperator, EdgeBranch};

    let trig = |id: &str| WorkflowNode {
        id: id.into(),
        kind: WorkflowNodeKind::ManualTrigger,
        label: "Start".into(),
        position: WorkflowNodePosition { x: 0.0, y: 0.0 },
        config: json!({}),
    };
    let edge = |id: &str, src: &str, tgt: &str, branch: EdgeBranch| WorkflowEdge {
        id: id.into(),
        source: src.into(),
        target: tgt.into(),
        condition_branch: branch,
    };

    // Empty graph
    assert_eq!(
        validate_and_scrub_graph(WorkflowGraph {
            nodes: vec![],
            edges: vec![],
        })
        .expect_err("empty")
        .code,
        TriageErrorCode::InvalidArgument
    );

    // Bad node id, NaN pos, non-object config, duplicate node id
    assert_eq!(
        validate_and_scrub_graph(WorkflowGraph {
            nodes: vec![WorkflowNode {
                id: "bad id!".into(),
                ..trig("t1")
            }],
            edges: vec![],
        })
        .expect_err("bad id")
        .code,
        TriageErrorCode::InvalidArgument
    );
    assert_eq!(
        validate_and_scrub_graph(WorkflowGraph {
            nodes: vec![WorkflowNode {
                position: WorkflowNodePosition {
                    x: f64::NAN,
                    y: 0.0
                },
                ..trig("t1")
            }],
            edges: vec![],
        })
        .expect_err("nan pos")
        .code,
        TriageErrorCode::InvalidArgument
    );
    assert_eq!(
        validate_and_scrub_graph(WorkflowGraph {
            nodes: vec![WorkflowNode {
                config: json!("not-an-object"),
                ..trig("t1")
            }],
            edges: vec![],
        })
        .expect_err("non-object config")
        .code,
        TriageErrorCode::InvalidArgument
    );
    assert_eq!(
        validate_and_scrub_graph(WorkflowGraph {
            nodes: vec![trig("t1"), trig("t1")],
            edges: vec![],
        })
        .expect_err("dup node")
        .code,
        TriageErrorCode::InvalidArgument
    );

    // Edge errors: bad edge id, dup edge id, self-loop, missing src/tgt, conditional on non-condition, dup tuple
    let base_nodes = vec![
        trig("t1"),
        WorkflowNode {
            id: "a1".into(),
            kind: WorkflowNodeKind::KnowledgeConsistencySync,
            label: "".into(),
            position: WorkflowNodePosition { x: 100.0, y: 0.0 },
            config: json!({}),
        },
    ];
    for bad_edges in [
        vec![edge("bad edge", "t1", "a1", EdgeBranch::Always)],
        vec![
            edge("e1", "t1", "a1", EdgeBranch::Always),
            edge("e1", "t1", "a1", EdgeBranch::Always),
        ],
        vec![edge("e1", "t1", "t1", EdgeBranch::Always)],
        vec![edge("e1", "missing", "a1", EdgeBranch::Always)],
        vec![edge("e1", "t1", "missing", EdgeBranch::Always)],
        vec![edge("e1", "t1", "a1", EdgeBranch::True)],
        vec![
            edge("e1", "t1", "a1", EdgeBranch::Always),
            edge("e2", "t1", "a1", EdgeBranch::Always),
        ],
    ] {
        assert_eq!(
            validate_and_scrub_graph(WorkflowGraph {
                nodes: base_nodes.clone(),
                edges: bad_edges,
            })
            .expect_err("bad edges")
            .code,
            TriageErrorCode::InvalidArgument
        );
    }

    // Multiple triggers, 0 triggers, trigger with incoming edge, orphan non-trigger
    assert_eq!(
        validate_and_scrub_graph(WorkflowGraph {
            nodes: vec![trig("t1"), trig("t2")],
            edges: vec![],
        })
        .expect_err("two triggers")
        .code,
        TriageErrorCode::InvalidArgument
    );
    assert_eq!(
        validate_and_scrub_graph(WorkflowGraph {
            nodes: vec![base_nodes[1].clone()],
            edges: vec![],
        })
        .expect_err("no trigger")
        .code,
        TriageErrorCode::InvalidArgument
    );
    assert_eq!(
        validate_and_scrub_graph(WorkflowGraph {
            nodes: base_nodes.clone(),
            edges: vec![edge("e1", "a1", "t1", EdgeBranch::Always)],
        })
        .expect_err("trigger incoming")
        .code,
        TriageErrorCode::InvalidArgument
    );

    // >5 approval gates
    let mut gate_nodes = vec![trig("t1")];
    let mut gate_edges = vec![];
    for i in 1..=6 {
        gate_nodes.push(WorkflowNode {
            id: format!("g{i}"),
            kind: WorkflowNodeKind::HumanApprovalGate,
            label: format!("Gate {i}"),
            position: WorkflowNodePosition {
                x: (i * 50) as f64,
                y: 0.0,
            },
            config: json!({ "title": "Approve" }),
        });
        gate_edges.push(edge(
            &format!("eg{i}"),
            "t1",
            &format!("g{i}"),
            EdgeBranch::Always,
        ));
    }
    assert_eq!(
        validate_and_scrub_graph(WorkflowGraph {
            nodes: gate_nodes,
            edges: gate_edges,
        })
        .expect_err("too many gates")
        .code,
        TriageErrorCode::InvalidArgument
    );

    // Node config validations (bad schedule interval, wrong type, stale_days, field_path, operator, ai instruction/max_tokens, approval title/desc/priority, kanban done/approval/dead_letter, webhook bad url/scheme/creds)
    let check_node_err = |node: WorkflowNode| {
        let g = WorkflowGraph {
            nodes: vec![trig("t1"), node],
            edges: vec![edge("e1", "t1", "n1", EdgeBranch::Always)],
        };
        assert_eq!(
            validate_and_scrub_graph(g).expect_err("config err").code,
            TriageErrorCode::InvalidArgument
        );
    };
    assert_eq!(
        validate_and_scrub_graph(WorkflowGraph {
            nodes: vec![WorkflowNode {
                id: "t1".into(),
                kind: WorkflowNodeKind::ScheduleTrigger,
                label: "S".into(),
                position: WorkflowNodePosition { x: 0.0, y: 0.0 },
                config: json!({ "interval_secs": 10 }),
            }],
            edges: vec![],
        })
        .expect_err("low interval")
        .code,
        TriageErrorCode::InvalidArgument
    );
    assert_eq!(
        validate_and_scrub_graph(WorkflowGraph {
            nodes: vec![WorkflowNode {
                id: "t1".into(),
                kind: WorkflowNodeKind::ScheduleTrigger,
                label: "S".into(),
                position: WorkflowNodePosition { x: 0.0, y: 0.0 },
                config: json!({ "interval_secs": "bad" }),
            }],
            edges: vec![],
        })
        .expect_err("string interval")
        .code,
        TriageErrorCode::InvalidArgument
    );
    check_node_err(WorkflowNode {
        id: "n1".into(),
        kind: WorkflowNodeKind::SopFreshnessAudit,
        label: "A".into(),
        position: WorkflowNodePosition { x: 0.0, y: 0.0 },
        config: json!({ "stale_days": 0 }),
    });
    check_node_err(WorkflowNode {
        id: "n1".into(),
        kind: WorkflowNodeKind::ConditionBranch,
        label: "C".into(),
        position: WorkflowNodePosition { x: 0.0, y: 0.0 },
        config: json!({ "source_node_id": "t1", "field_path": "a..b", "operator": "eq" }),
    });
    check_node_err(WorkflowNode {
        id: "n1".into(),
        kind: WorkflowNodeKind::ConditionBranch,
        label: "C".into(),
        position: WorkflowNodePosition { x: 0.0, y: 0.0 },
        config: json!({ "source_node_id": "t1", "field_path": "x", "operator": "eval" }),
    });
    check_node_err(WorkflowNode {
        id: "n1".into(),
        kind: WorkflowNodeKind::LocalAiSummarize,
        label: "AI".into(),
        position: WorkflowNodePosition { x: 0.0, y: 0.0 },
        config: json!({ "source_node_id": "t1", "instruction": "", "max_tokens": 256 }),
    });
    check_node_err(WorkflowNode {
        id: "n1".into(),
        kind: WorkflowNodeKind::LocalAiSummarize,
        label: "AI".into(),
        position: WorkflowNodePosition { x: 0.0, y: 0.0 },
        config: json!({ "source_node_id": "t1", "instruction": "ok", "max_tokens": 9999 }),
    });
    check_node_err(WorkflowNode {
        id: "n1".into(),
        kind: WorkflowNodeKind::HumanApprovalGate,
        label: "G".into(),
        position: WorkflowNodePosition { x: 0.0, y: 0.0 },
        config: json!({ "title": "" }),
    });
    check_node_err(WorkflowNode {
        id: "n1".into(),
        kind: WorkflowNodeKind::HumanApprovalGate,
        label: "G".into(),
        position: WorkflowNodePosition { x: 0.0, y: 0.0 },
        config: json!({ "title": "Ok", "description": "x".repeat(2001) }),
    });
    check_node_err(WorkflowNode {
        id: "n1".into(),
        kind: WorkflowNodeKind::CreateKanbanCard,
        label: "K".into(),
        position: WorkflowNodePosition { x: 0.0, y: 0.0 },
        config: json!({ "title": "Ok", "column_status": "done" }),
    });
    // R3: create_kanban_card must reject reserved approval and dead_letter kinds
    check_node_err(WorkflowNode {
        id: "n1".into(),
        kind: WorkflowNodeKind::CreateKanbanCard,
        label: "K".into(),
        position: WorkflowNodePosition { x: 0.0, y: 0.0 },
        config: json!({ "title": "Spoof", "card_kind": "approval" }),
    });
    check_node_err(WorkflowNode {
        id: "n1".into(),
        kind: WorkflowNodeKind::CreateKanbanCard,
        label: "K".into(),
        position: WorkflowNodePosition { x: 0.0, y: 0.0 },
        config: json!({ "title": "Spoof", "card_kind": "dead_letter" }),
    });
    for bad_url in [
        "not-a-url",
        "ftp://127.0.0.1/hook",
        "http://user:pass@127.0.0.1:8080/hook",
    ] {
        check_node_err(WorkflowNode {
            id: "n1".into(),
            kind: WorkflowNodeKind::InternalWebhook,
            label: "W".into(),
            position: WorkflowNodePosition { x: 0.0, y: 0.0 },
            config: json!({ "url": bad_url }),
        });
    }

    // M3: Key-name-aware secret scrubbing on free-form config
    let scrubbed = validate_and_scrub_graph(WorkflowGraph {
        nodes: vec![WorkflowNode {
            config: json!({ "api_key": "raw-unprefixed-secret", "token": "tok123", "safe": "ok" }),
            ..trig("t1")
        }],
        edges: vec![],
    })
    .expect("valid");
    assert_eq!(scrubbed.graph.nodes[0].config["api_key"], "[REDACTED]");
    assert_eq!(scrubbed.graph.nodes[0].config["token"], "[REDACTED]");
    assert_eq!(scrubbed.graph.nodes[0].config["safe"], "ok");

    // All ConditionOperator branches
    let payload = json!({
        "n": 10,
        "f": 10.0,
        "s": "Siebel Order Stuck",
        "empty_s": "   ",
        "b_true": true,
        "b_false": false,
        "arr": ["EBIS", "DGS"],
        "empty_arr": [],
        "obj": { "k": 1 },
        "empty_obj": {},
        "nil": null
    });
    assert!(evaluate_condition(
        &payload,
        "n",
        ConditionOperator::NonEmpty,
        None
    ));
    assert!(evaluate_condition(
        &payload,
        "s",
        ConditionOperator::NonEmpty,
        None
    ));
    assert!(!evaluate_condition(
        &payload,
        "empty_s",
        ConditionOperator::NonEmpty,
        None
    ));
    assert!(evaluate_condition(
        &payload,
        "b_true",
        ConditionOperator::NonEmpty,
        None
    ));
    assert!(!evaluate_condition(
        &payload,
        "b_false",
        ConditionOperator::NonEmpty,
        None
    ));
    assert!(evaluate_condition(
        &payload,
        "arr",
        ConditionOperator::NonEmpty,
        None
    ));
    assert!(!evaluate_condition(
        &payload,
        "empty_arr",
        ConditionOperator::NonEmpty,
        None
    ));
    assert!(evaluate_condition(
        &payload,
        "obj",
        ConditionOperator::NonEmpty,
        None
    ));
    assert!(!evaluate_condition(
        &payload,
        "empty_obj",
        ConditionOperator::NonEmpty,
        None
    ));
    assert!(!evaluate_condition(
        &payload,
        "nil",
        ConditionOperator::NonEmpty,
        None
    ));
    assert!(evaluate_condition(
        &payload,
        "n",
        ConditionOperator::Eq,
        Some(&json!(10.0))
    ));
    assert!(evaluate_condition(
        &payload,
        "n",
        ConditionOperator::Neq,
        Some(&json!(9))
    ));
    assert!(evaluate_condition(
        &payload,
        "missing",
        ConditionOperator::Neq,
        Some(&json!(1))
    ));
    assert!(evaluate_condition(
        &payload,
        "n",
        ConditionOperator::Gt,
        Some(&json!(5))
    ));
    assert!(evaluate_condition(
        &payload,
        "n",
        ConditionOperator::Gte,
        Some(&json!(10))
    ));
    assert!(evaluate_condition(
        &payload,
        "n",
        ConditionOperator::Lt,
        Some(&json!(11))
    ));
    assert!(evaluate_condition(
        &payload,
        "n",
        ConditionOperator::Lte,
        Some(&json!(10))
    ));
    assert!(!evaluate_condition(
        &payload,
        "s",
        ConditionOperator::Gt,
        Some(&json!(5))
    ));
    assert!(evaluate_condition(
        &payload,
        "s",
        ConditionOperator::Contains,
        Some(&json!("order"))
    ));
    assert!(evaluate_condition(
        &payload,
        "arr",
        ConditionOperator::Contains,
        Some(&json!("ebis"))
    ));
    assert!(!evaluate_condition(
        &payload,
        "n",
        ConditionOperator::Contains,
        Some(&json!("10"))
    ));

    // Webhook allowlist parser & matcher
    let origins = parse_webhook_allowlist("http://127.0.0.1:8080, https://hook.local").expect("ok");
    assert_eq!(origins.len(), 2);
    assert!(is_url_origin_allowed(
        &reqwest::Url::parse("http://127.0.0.1:8080/notify").expect("u"),
        &origins
    ));
    assert!(!is_url_origin_allowed(
        &reqwest::Url::parse("http://127.0.0.1:8081/notify").expect("u"),
        &origins
    ));
    assert!(!is_url_origin_allowed(
        &reqwest::Url::parse("http://u:p@127.0.0.1:8080/notify").expect("u"),
        &origins
    ));
    assert!(parse_webhook_allowlist("ftp://127.0.0.1").is_err());
    assert!(parse_webhook_allowlist("http://u:p@127.0.0.1:8080").is_err());
    assert!(parse_webhook_allowlist("not a url").is_err());
}

#[tokio::test]
async fn c1_arc_drop_zero_leak_and_full_api_crud_pagination_and_edge_cases() {
    // C1 regression test: verify ApiState::workflow_and_kanban_services() creates zero Arc cycle
    let pw = Argon2Config::fast();
    let admin = UserRecord::new(
        Uuid::new_v4(),
        "admin.c1",
        pw.hash_password("Pass123456!").expect("hash"),
        Role::AdminSop,
    );
    let users = Arc::new(InMemoryUserRepository::new(vec![admin.clone()]));
    let jwt = Arc::new(
        JwtSigner::new(JwtConfig {
            secret: "w".repeat(32),
            issuer: "ykztir-ncx-ai".to_string(),
            audience: "triage-api".to_string(),
            access_token_ttl_secs: 900,
        })
        .expect("jwt"),
    );
    let audit_store = Arc::new(InMemoryAuditStore::new());
    let audit = Arc::new(ChainedAuditSink::new(audit_store.clone()));
    let app_state = AppState::new(
        jwt.clone(),
        users,
        Arc::new(RateLimiter::new()),
        RateLimitConfig::default(),
        audit,
    );
    let tmp = tempfile::tempdir().expect("tmp");
    let state = ApiState::new(app_state, tmp.path().to_path_buf())
        .with_audit_store(audit_store)
        .with_kanban(Arc::new(InMemoryKanbanRepository::new()))
        .with_workflows(Arc::new(InMemoryWorkflowRepository::new()));

    let (wf_weak, kb_weak) = {
        let (wf, kb) = state.workflow_and_kanban_services();
        // Exercise escalate_dead_letter_job idempotency directly
        let job_id = Uuid::new_v4();
        wf.escalate_dead_letter_job(job_id, "workflow_run", "TIMEOUT", Utc::now())
            .await
            .expect("escalate 1");
        wf.escalate_dead_letter_job(job_id, "workflow_run", "TIMEOUT", Utc::now())
            .await
            .expect("escalate 2 idempotent");
        (Arc::downgrade(&wf), Arc::downgrade(&kb))
    };
    assert_eq!(wf_weak.strong_count(), 0, "WorkflowService must not leak");
    assert_eq!(kb_weak.strong_count(), 0, "KanbanService must not leak");

    // Full API CRUD: KnowledgeConsistencySync + PeriodicTriageReportDraft + PUT + DELETE + 404 + cursor
    let (app, _audit_store, _kanban, _wf, _office_tok, admin_tok) = build_app(None, vec![]);
    let graph_sync = json!({
        "nodes": [
            { "id": "t1", "kind": "manual_trigger", "label": "Start", "position": { "x": 0, "y": 0 }, "config": {} },
            { "id": "s1", "kind": "knowledge_consistency_sync", "label": "Sync", "position": { "x": 150, "y": 0 }, "config": {} },
            { "id": "r1", "kind": "periodic_triage_report_draft", "label": "Report", "position": { "x": 300, "y": 0 }, "config": {} }
        ],
        "edges": [
            { "id": "e1", "source": "t1", "target": "s1", "condition_branch": "always" },
            { "id": "e2", "source": "s1", "target": "r1", "condition_branch": "always" }
        ]
    });

    let created: WorkflowRecord = json_body(
        app.clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/admin/workflows")
                    .header(header::AUTHORIZATION, format!("Bearer {admin_tok}"))
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        json!({
                            "name": "Sync + Report",
                            "description": "d",
                            "is_active": true,
                            "graph": graph_sync
                        })
                        .to_string(),
                    ))
                    .expect("req"),
            )
            .await
            .expect("resp"),
    )
    .await;

    // GET single workflow + 404 on unknown
    let got: WorkflowRecord = json_body(
        app.clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/admin/workflows/{}", created.workflow_id))
                    .header(header::AUTHORIZATION, format!("Bearer {admin_tok}"))
                    .body(Body::empty())
                    .expect("req"),
            )
            .await
            .expect("resp"),
    )
    .await;
    assert_eq!(got.workflow_id, created.workflow_id);

    let not_found = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/api/v1/admin/workflows/{}", Uuid::new_v4()))
                .header(header::AUTHORIZATION, format!("Bearer {admin_tok}"))
                .body(Body::empty())
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(not_found.status(), StatusCode::NOT_FOUND);

    // PUT update success + stale 409
    let updated: WorkflowRecord = json_body(
        app.clone()
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri(format!("/api/v1/admin/workflows/{}", created.workflow_id))
                    .header(header::AUTHORIZATION, format!("Bearer {admin_tok}"))
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        json!({
                            "expected_version": 1,
                            "name": "Sync + Report v2",
                            "description": "updated",
                            "is_active": true,
                            "graph": graph_sync
                        })
                        .to_string(),
                    ))
                    .expect("req"),
            )
            .await
            .expect("resp"),
    )
    .await;
    assert_eq!(updated.version, 2);

    let stale_put = app
        .clone()
        .oneshot(
            Request::builder()
                .method("PUT")
                .uri(format!("/api/v1/admin/workflows/{}", created.workflow_id))
                .header(header::AUTHORIZATION, format!("Bearer {admin_tok}"))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    json!({
                        "expected_version": 1,
                        "name": "Stale",
                        "description": "",
                        "is_active": true,
                        "graph": graph_sync
                    })
                    .to_string(),
                ))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(stale_put.status(), StatusCode::CONFLICT);

    // Trigger run executing KnowledgeConsistencySync & PeriodicTriageReportDraft
    let run_detail: WorkflowRunDetail = json_body(
        app.clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!(
                        "/api/v1/admin/workflows/{}/runs",
                        created.workflow_id
                    ))
                    .header(header::AUTHORIZATION, format!("Bearer {admin_tok}"))
                    .body(Body::empty())
                    .expect("req"),
            )
            .await
            .expect("resp"),
    )
    .await;
    assert_eq!(run_detail.run.status, WorkflowRunStatus::Completed);
    assert_eq!(run_detail.node_runs.len(), 3);

    // Trigger a second run and exercise cursor pagination on GET /workflow-runs
    let _run2: WorkflowRunDetail = json_body(
        app.clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!(
                        "/api/v1/admin/workflows/{}/runs",
                        created.workflow_id
                    ))
                    .header(header::AUTHORIZATION, format!("Bearer {admin_tok}"))
                    .body(Body::empty())
                    .expect("req"),
            )
            .await
            .expect("resp"),
    )
    .await;
    let rp1: WorkflowRunPage = json_body(
        app.clone()
            .oneshot(
                Request::builder()
                    .uri(format!(
                        "/api/v1/admin/workflow-runs?workflow_id={}&status=completed&limit=1",
                        created.workflow_id
                    ))
                    .header(header::AUTHORIZATION, format!("Bearer {admin_tok}"))
                    .body(Body::empty())
                    .expect("req"),
            )
            .await
            .expect("resp"),
    )
    .await;
    assert_eq!(rp1.items.len(), 1);
    let r_cur = rp1.next_cursor.expect("run cursor");
    let rp2: WorkflowRunPage = json_body(
        app.clone()
            .oneshot(
                Request::builder()
                    .uri(format!(
                        "/api/v1/admin/workflow-runs?limit=5&cursor={r_cur}"
                    ))
                    .header(header::AUTHORIZATION, format!("Bearer {admin_tok}"))
                    .body(Body::empty())
                    .expect("req"),
            )
            .await
            .expect("resp"),
    )
    .await;
    assert_eq!(rp2.items.len(), 1);

    // POST archive workflow + verify running archived workflow returns 409
    let arch_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!(
                    "/api/v1/admin/workflows/{}/archive",
                    created.workflow_id
                ))
                .header(header::AUTHORIZATION, format!("Bearer {admin_tok}"))
                .body(Body::empty())
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(arch_resp.status(), StatusCode::OK);

    let run_arch = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!(
                    "/api/v1/admin/workflows/{}/runs",
                    created.workflow_id
                ))
                .header(header::AUTHORIZATION, format!("Bearer {admin_tok}"))
                .body(Body::empty())
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(run_arch.status(), StatusCode::CONFLICT);

    // LocalAiSummarize without configured model fails gracefully with Failed run status
    let ai_wf: WorkflowRecord = json_body(
        app.clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/admin/workflows")
                    .header(header::AUTHORIZATION, format!("Bearer {admin_tok}"))
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        json!({
                            "name": "No Model AI",
                            "description": "",
                            "is_active": true,
                            "graph": {
                                "nodes": [
                                    { "id": "t1", "kind": "manual_trigger", "label": "Start", "position": { "x": 0, "y": 0 }, "config": {} },
                                    { "id": "ai1", "kind": "local_ai_summarize", "label": "AI", "position": { "x": 150, "y": 0 }, "config": { "source_node_id": "t1", "instruction": "Ringkas" } }
                                ],
                                "edges": [
                                    { "id": "e1", "source": "t1", "target": "ai1", "condition_branch": "always" }
                                ]
                            }
                        })
                        .to_string(),
                    ))
                    .expect("req"),
            )
            .await
            .expect("resp"),
    )
    .await;
    let ai_fail: WorkflowRunDetail = json_body(
        app.clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!(
                        "/api/v1/admin/workflows/{}/runs",
                        ai_wf.workflow_id
                    ))
                    .header(header::AUTHORIZATION, format!("Bearer {admin_tok}"))
                    .body(Body::empty())
                    .expect("req"),
            )
            .await
            .expect("resp"),
    )
    .await;
    assert_eq!(ai_fail.run.status, WorkflowRunStatus::Failed);
    assert_eq!(
        ai_fail.run.error_code.as_deref(),
        Some("DEPENDENCY_UNAVAILABLE")
    );

    // Kanban PATCH + cursor pagination + archived PATCH 409 + 404
    let mut card_ids = Vec::new();
    for i in 1..=2 {
        let c: KanbanCardRecord = json_body(
            app.clone()
                .oneshot(
                    Request::builder()
                        .method("POST")
                        .uri("/api/v1/admin/kanban/cards")
                        .header(header::AUTHORIZATION, format!("Bearer {admin_tok}"))
                        .header(header::CONTENT_TYPE, "application/json")
                        .body(Body::from(
                            json!({
                                "title": format!("Card {i}"),
                                "description": "desc",
                                "priority": "high",
                                "card_kind": "manual"
                            })
                            .to_string(),
                        ))
                        .expect("req"),
                )
                .await
                .expect("resp"),
        )
        .await;
        card_ids.push(c.card_id);
    }

    let patched: KanbanCardRecord = json_body(
        app.clone()
            .oneshot(
                Request::builder()
                    .method("PATCH")
                    .uri(format!("/api/v1/admin/kanban/cards/{}", card_ids[0]))
                    .header(header::AUTHORIZATION, format!("Bearer {admin_tok}"))
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        json!({
                            "title": "Card 1 Updated",
                            "description": "new desc",
                            "priority": "urgent"
                        })
                        .to_string(),
                    ))
                    .expect("req"),
            )
            .await
            .expect("resp"),
    )
    .await;
    assert_eq!(patched.title, "Card 1 Updated");
    assert_eq!(patched.priority, KanbanPriority::Urgent);

    let kb_p1: KanbanCardPage = json_body(
        app.clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/admin/kanban/cards?column_status=backlog&limit=1")
                    .header(header::AUTHORIZATION, format!("Bearer {admin_tok}"))
                    .body(Body::empty())
                    .expect("req"),
            )
            .await
            .expect("resp"),
    )
    .await;
    assert_eq!(kb_p1.items.len(), 1);
    let kb_cur = kb_p1.next_cursor.expect("kb cursor");
    let kb_p2: KanbanCardPage = json_body(
        app.clone()
            .oneshot(
                Request::builder()
                    .uri(format!(
                        "/api/v1/admin/kanban/cards?column_status=backlog&limit=5&cursor={kb_cur}"
                    ))
                    .header(header::AUTHORIZATION, format!("Bearer {admin_tok}"))
                    .body(Body::empty())
                    .expect("req"),
            )
            .await
            .expect("resp"),
    )
    .await;
    assert_eq!(kb_p2.items.len(), 1);

    let del_ok = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!(
                    "/api/v1/admin/kanban/cards/{}/archive",
                    card_ids[0]
                ))
                .header(header::AUTHORIZATION, format!("Bearer {admin_tok}"))
                .body(Body::empty())
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(del_ok.status(), StatusCode::OK);

    let patch_arch = app
        .clone()
        .oneshot(
            Request::builder()
                .method("PATCH")
                .uri(format!("/api/v1/admin/kanban/cards/{}", card_ids[0]))
                .header(header::AUTHORIZATION, format!("Bearer {admin_tok}"))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(json!({ "title": "After Archive" }).to_string()))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(patch_arch.status(), StatusCode::CONFLICT);

    let del_404 = app
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!(
                    "/api/v1/admin/kanban/cards/{}/archive",
                    Uuid::new_v4()
                ))
                .header(header::AUTHORIZATION, format!("Bearer {admin_tok}"))
                .body(Body::empty())
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(del_404.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn f15_domain_parsers_clamps_and_inmemory_repo_pagination_coverage() {
    use triage_engine::kanban::{clamp_limit, validate_position};
    use triage_engine::workflows::{clamp_workflow_limit, WorkflowRepository};
    use triage_engine::{WorkflowFilter, WorkflowResumeDecision, WorkflowTriggerSource};

    for col in [
        "backlog",
        "in_progress",
        "awaiting_approval",
        "blocked_failed",
        "done",
    ] {
        assert_eq!(KanbanColumn::parse_str(col).expect("col").as_str(), col);
    }
    assert!(KanbanColumn::parse_str("nope").is_err());
    for prio in ["low", "medium", "high", "urgent"] {
        assert_eq!(KanbanPriority::parse_str(prio).expect("p").as_str(), prio);
    }
    assert!(KanbanPriority::parse_str("nope").is_err());
    for kind in [
        "workflow_task",
        "sop_gap",
        "approval",
        "dead_letter",
        "manual",
    ] {
        assert_eq!(KanbanCardKind::parse_str(kind).expect("k").as_str(), kind);
    }
    assert!(KanbanCardKind::parse_str("nope").is_err());
    assert_eq!(WorkflowResumeDecision::Approve.as_str(), "approve");
    assert_eq!(WorkflowResumeDecision::Reject.as_str(), "reject");
    assert!(validate_position(-1).is_err());
    assert!(validate_position(0).is_ok());
    assert_eq!(clamp_limit(0), 100);
    assert_eq!(clamp_limit(9999), 200);
    assert_eq!(clamp_workflow_limit(0), 50);
    assert_eq!(clamp_workflow_limit(9999), 100);

    for src in ["manual_admin", "scheduled_daemon", "kanban_resume"] {
        assert_eq!(
            WorkflowTriggerSource::parse_str(src).expect("src").as_str(),
            src
        );
    }
    assert!(WorkflowTriggerSource::parse_str("nope").is_err());
    for st in [
        "queued",
        "running",
        "waiting_approval",
        "completed",
        "failed",
        "rejected",
    ] {
        assert_eq!(WorkflowRunStatus::parse_str(st).expect("st").as_str(), st);
    }
    assert!(WorkflowRunStatus::parse_str("nope").is_err());
    for ns in [
        "pending",
        "running",
        "waiting_approval",
        "completed",
        "skipped",
        "failed",
    ] {
        assert_eq!(WorkflowNodeStatus::parse_str(ns).expect("ns").as_str(), ns);
    }
    assert!(WorkflowNodeStatus::parse_str("nope").is_err());

    // InMemoryWorkflowRepository scheduled + cursor pagination + missing-run/workflow paths
    let repo = InMemoryWorkflowRepository::new();
    let now = Utc::now();
    let g = WorkflowGraph {
        nodes: vec![WorkflowNode {
            id: "t1".into(),
            kind: WorkflowNodeKind::ScheduleTrigger,
            label: "Cron".into(),
            position: WorkflowNodePosition { x: 0.0, y: 0.0 },
            config: json!({ "interval_secs": 3600 }),
        }],
        edges: vec![],
    };
    for i in 0..2 {
        repo.create_workflow(WorkflowRecord {
            workflow_id: Uuid::new_v4(),
            name: format!("Sched {i}"),
            description: String::new(),
            is_active: true,
            trigger_kind: WorkflowNodeKind::ScheduleTrigger,
            schedule_interval_secs: Some(3600),
            graph: g.clone(),
            version: 1,
            created_by: None,
            updated_by: None,
            created_at: now + chrono::Duration::seconds(i),
            updated_at: now + chrono::Duration::seconds(i),
            archived_at: None,
        })
        .await
        .expect("create");
    }
    let sched = repo.list_active_scheduled_workflows().await.expect("sched");
    assert_eq!(sched.len(), 2);
    let p1 = repo
        .list_workflows(WorkflowFilter {
            include_archived: false,
            limit: 1,
            cursor: None,
        })
        .await
        .expect("p1");
    assert_eq!(p1.items.len(), 1);
    let cur =
        triage_engine::PageCursor::decode(p1.next_cursor.as_deref().expect("cur")).expect("decode");
    let p2 = repo
        .list_workflows(WorkflowFilter {
            include_archived: false,
            limit: 5,
            cursor: Some(cur),
        })
        .await
        .expect("p2");
    assert_eq!(p2.items.len(), 1);
    assert!(repo
        .claim_waiting_run_for_resume(Uuid::new_v4(), None, WorkflowResumeDecision::Approve, now)
        .await
        .is_err());
}

#[tokio::test]
async fn manual_kanban_card_create_rejects_reserved_card_kinds() {
    let (app, _audit_store, _kanban, _wf, _office_tok, admin_tok) = build_app(None, vec![]);

    for reserved_kind in ["approval", "dead_letter"] {
        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/admin/kanban/cards")
                    .header(header::AUTHORIZATION, format!("Bearer {admin_tok}"))
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        json!({
                            "title": format!("Attempt reserved {reserved_kind}"),
                            "card_kind": reserved_kind
                        })
                        .to_string(),
                    ))
                    .expect("req"),
            )
            .await
            .expect("resp");
        assert_eq!(
            resp.status(),
            StatusCode::BAD_REQUEST,
            "reserved card_kind={reserved_kind} must be rejected"
        );
        let env: ErrorEnvelope = json_body(resp).await;
        assert_eq!(env.error.code, TriageErrorCode::InvalidArgument);
    }

    let ok_resp = app
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/admin/kanban/cards")
                .header(header::AUTHORIZATION, format!("Bearer {admin_tok}"))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    json!({
                        "title": "Normal manual card",
                        "card_kind": "manual"
                    })
                    .to_string(),
                ))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(ok_resp.status(), StatusCode::CREATED);
}

#[tokio::test]
async fn kanban_investigate_card_moves_backlog_to_awaiting_approval_and_sse_requires_admin() {
    let (app, _audit_store, _kanban, _wf, user_tok, admin_tok) = build_app(None, vec![]);

    // Non-admin is blocked from both SSE stream and investigate endpoint.
    let sse_forbid = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/admin/kanban/events")
                .header(header::AUTHORIZATION, format!("Bearer {user_tok}"))
                .body(Body::empty())
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(sse_forbid.status(), StatusCode::FORBIDDEN);

    let created: KanbanCardRecord = json_body(
        app.clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/admin/kanban/cards")
                    .header(header::AUTHORIZATION, format!("Bearer {admin_tok}"))
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        json!({
                            "title": "Investigate EBIS Late Input SN",
                            "description": "Order stuck di prod EBIS",
                            "card_kind": "sop_gap",
                            "priority": "high"
                        })
                        .to_string(),
                    ))
                    .expect("req"),
            )
            .await
            .expect("resp"),
    )
    .await;
    assert_eq!(created.column_status, KanbanColumn::Backlog);

    let inv_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!(
                    "/api/v1/admin/kanban/cards/{}/investigate",
                    created.card_id
                ))
                .header(header::AUTHORIZATION, format!("Bearer {admin_tok}"))
                .body(Body::empty())
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(inv_resp.status(), StatusCode::OK);
    let body: serde_json::Value = json_body(inv_resp).await;
    assert_eq!(
        body["card"]["column_status"].as_str(),
        Some("awaiting_approval")
    );
    let desc = body["card"]["description"].as_str().unwrap_or("");
    assert!(
        desc.contains("[AI Investigation"),
        "description must contain AI Investigation block: {desc}"
    );
}

#[tokio::test]
async fn workflow_rag_sop_investigate_node_executes_and_returns_structured_output() {
    let (app, _audit_store, _kanban, _wf, _user_tok, admin_tok) = build_app(None, vec![]);

    let wf: WorkflowRecord = json_body(
        app.clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/admin/workflows")
                    .header(header::AUTHORIZATION, format!("Bearer {admin_tok}"))
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        json!({
                            "name": "RAG SOP Investigate Flow",
                            "description": "Tests rag_sop_investigate node",
                            "is_active": true,
                            "graph": {
                                "nodes": [
                                    {
                                        "id": "n1",
                                        "kind": "manual_trigger",
                                        "label": "Start",
                                        "position": { "x": 0.0, "y": 0.0 },
                                        "config": {}
                                    },
                                    {
                                        "id": "n2",
                                        "kind": "rag_sop_investigate",
                                        "label": "Investigate SOP",
                                        "position": { "x": 200.0, "y": 0.0 },
                                        "config": {
                                            "query": "Change Data Late Input SN {{nodes.n1.trigger}}",
                                            "segment": "EBIS",
                                            "top_k": 3,
                                            "max_retries": 1
                                        }
                                    }
                                ],
                                "edges": [
                                    {
                                        "id": "e1",
                                        "source": "n1",
                                        "target": "n2",
                                        "condition_branch": "always"
                                    }
                                ]
                            }
                        })
                        .to_string(),
                    ))
                    .expect("req"),
            )
            .await
            .expect("resp"),
    )
    .await;

    let run_detail: WorkflowRunDetail = json_body(
        app.oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/api/v1/admin/workflows/{}/runs", wf.workflow_id))
                .header(header::AUTHORIZATION, format!("Bearer {admin_tok}"))
                .body(Body::empty())
                .expect("req"),
        )
        .await
        .expect("resp"),
    )
    .await;

    assert_eq!(run_detail.run.status, WorkflowRunStatus::Completed);
    let n2 = run_detail
        .node_runs
        .iter()
        .find(|n| n.node_id == "n2")
        .expect("n2 node run");
    assert_eq!(n2.status, WorkflowNodeStatus::Completed);
    assert!(n2.output_json.get("citation_count").is_some());
    assert!(n2.output_json.get("summary").is_some());
}
