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
