//! Integration tests for Durable PostgreSQL Job Queue semantics & Admin REST API (`F11` / SPEC-u3 §3).

use std::sync::Arc;

use axum::body::{to_bytes, Body};
use axum::http::{header, Request, StatusCode};
use chrono::{Duration as ChronoDuration, Utc};
use tower::ServiceExt;
use triage_engine::api::router::router;
use triage_engine::api::state::ApiState;
use triage_engine::db::InMemoryUserRepository;
use triage_engine::{
    AppState, Argon2Config, AuditEventKind, DurableJobKind, DurableJobPage, DurableJobRecord,
    DurableJobRepository, DurableJobStatus, EnqueueJobInput, ErrorEnvelope, InMemoryAuditSink,
    InMemoryDurableJobRepository, JwtConfig, JwtSigner, RateLimitConfig, RateLimiter, Role,
    TriageErrorCode, UserRecord,
};
use uuid::Uuid;

fn build_app() -> (
    axum::Router,
    Arc<InMemoryDurableJobRepository>,
    Arc<InMemoryAuditSink>,
    String,
    String,
) {
    let pw = Argon2Config::fast();
    let office = UserRecord::new(
        Uuid::new_v4(),
        "office.jobs",
        pw.hash_password("Pass123456!").expect("hash"),
        Role::UserKantor,
    );
    let admin = UserRecord::new(
        Uuid::new_v4(),
        "admin.jobs",
        pw.hash_password("Pass123456!").expect("hash"),
        Role::AdminSop,
    );
    let users = Arc::new(InMemoryUserRepository::new(vec![
        office.clone(),
        admin.clone(),
    ]));
    let jwt = Arc::new(
        JwtSigner::new(JwtConfig {
            secret: "j".repeat(32),
            issuer: "ykztir-ncx-ai".to_string(),
            audience: "triage-api".to_string(),
            access_token_ttl_secs: 900,
        })
        .expect("jwt"),
    );
    let audit = Arc::new(InMemoryAuditSink::new());
    let limiter = Arc::new(RateLimiter::new());
    let app_state = AppState::new(
        jwt.clone(),
        users,
        limiter,
        RateLimitConfig::default(),
        audit.clone(),
    );
    let jobs = Arc::new(InMemoryDurableJobRepository::new());
    let tmp = tempfile::tempdir().expect("tempdir");
    let state = ApiState::new(app_state, tmp.path().to_path_buf()).with_jobs(jobs.clone());
    let (office_tok, _) = jwt
        .issue_access_token(&office, Uuid::new_v4(), Utc::now())
        .expect("office jwt");
    let (admin_tok, _) = jwt
        .issue_access_token(&admin, Uuid::new_v4(), Utc::now())
        .expect("admin jwt");
    (router(state), jobs, audit, office_tok, admin_tok)
}

async fn json_body<T: serde::de::DeserializeOwned>(resp: axum::response::Response) -> T {
    let bytes = to_bytes(resp.into_body(), 1024 * 1024)
        .await
        .expect("read body");
    serde_json::from_slice(&bytes).expect("parse json")
}

#[tokio::test]
async fn durable_job_idempotency_fencing_same_worker_backoff_and_lease_reclaim() {
    let repo = InMemoryDurableJobRepository::new();
    let t0 = Utc::now();

    // Oversized payload rejected with 413
    let too_big = repo
        .enqueue(EnqueueJobInput {
            job_kind: DurableJobKind::HermesEvalCycle,
            idempotency_key: "big".to_string(),
            payload: serde_json::json!({ "blob": "a".repeat(20_000) }),
            priority: 0,
            max_attempts: 2,
            run_after: t0,
            now: t0,
        })
        .await
        .expect_err("oversized");
    assert_eq!(too_big.code, TriageErrorCode::PayloadTooLarge);

    // Enqueue + duplicate active idempotency + payload secret scrubbing
    let first = repo
        .enqueue(EnqueueJobInput {
            job_kind: DurableJobKind::SopFreshnessAudit,
            idempotency_key: "bucket:1".to_string(),
            payload: serde_json::json!({ "stale_days": 90, "note": "password=topsecret" }),
            priority: 10,
            max_attempts: 2,
            run_after: t0,
            now: t0,
        })
        .await
        .expect("enqueue 1");
    assert!(first.inserted);
    assert!(!first.job.payload.to_string().contains("topsecret"));

    let dup = repo
        .enqueue(EnqueueJobInput {
            job_kind: DurableJobKind::SopFreshnessAudit,
            idempotency_key: "bucket:1".to_string(),
            payload: serde_json::json!({ "stale_days": 30 }),
            priority: 10,
            max_attempts: 2,
            run_after: t0,
            now: t0,
        })
        .await
        .expect("enqueue dup");
    assert!(!dup.inserted);
    assert_eq!(dup.job.job_id, first.job.job_id);

    // Claim attempt 1 with worker-a (lease 60s)
    let c1 = repo
        .claim_next("worker-a", &[DurableJobKind::SopFreshnessAudit], 60, t0)
        .await
        .expect("claim 1")
        .expect("job");
    assert_eq!(c1.attempts, 1);
    assert_eq!(c1.status, DurableJobStatus::Running);

    // Lease expires at t0 + 61s -> SAME worker-a reclaims attempt 2!
    let t1 = t0 + ChronoDuration::seconds(61);
    let c2 = repo
        .claim_next("worker-a", &[DurableJobKind::SopFreshnessAudit], 60, t1)
        .await
        .expect("claim 2")
        .expect("reclaimed");
    assert_eq!(c2.job_id, c1.job_id);
    assert_eq!(c2.attempts, 2);

    // Stale attempt 1 from the SAME worker-a must be fenced!
    assert!(!repo
        .complete(c1.job_id, "worker-a", c1.attempts, t1)
        .await
        .expect("stale complete"));
    assert!(repo
        .fail(c1.job_id, "worker-a", c1.attempts, "STALE_ERR", true, t1)
        .await
        .expect("stale fail")
        .is_none());

    // Attempt 2 fails -> hits max_attempts (2) -> dead_letter
    let failed = repo
        .fail(
            c2.job_id,
            "worker-a",
            c2.attempts,
            "DEPENDENCY_UNAVAILABLE",
            true,
            t1,
        )
        .await
        .expect("fail 2")
        .expect("dead_letter");
    assert_eq!(failed.status, DurableJobStatus::DeadLetter);
    assert_eq!(
        failed.last_error_code.as_deref(),
        Some("DEPENDENCY_UNAVAILABLE")
    );
    assert!(failed.finished_at.is_some());

    // Exponential backoff retry (attempts < max_attempts) + LEASE_EXPIRED dead-lettering
    let backoff_job = repo
        .enqueue(EnqueueJobInput {
            job_kind: DurableJobKind::KnowledgeConsistencySync,
            idempotency_key: "backoff:1".to_string(),
            payload: serde_json::json!({}),
            priority: 5,
            max_attempts: 2,
            run_after: t1,
            now: t1,
        })
        .await
        .expect("enqueue backoff")
        .job;
    let b1 = repo
        .claim_next(
            "worker-b",
            &[DurableJobKind::KnowledgeConsistencySync],
            30,
            t1,
        )
        .await
        .expect("claim b1")
        .expect("b1");
    assert_eq!(b1.job_id, backoff_job.job_id);
    assert_eq!(b1.attempts, 1);

    // Fail attempt 1 of 2 -> queued with run_after = t1 + 30s
    let requeued_retry = repo
        .fail(
            b1.job_id,
            "worker-b",
            b1.attempts,
            "MODEL_UNAVAILABLE",
            true,
            t1,
        )
        .await
        .expect("fail b1")
        .expect("retry");
    assert_eq!(requeued_retry.status, DurableJobStatus::Queued);
    assert_eq!(requeued_retry.leased_by, None);
    assert_eq!(requeued_retry.finished_at, None);
    assert_eq!(requeued_retry.run_after, t1 + ChronoDuration::seconds(30));

    // Not claimable at t1 + 29s, claimable at t1 + 30s (attempt 2/2)
    assert!(repo
        .claim_next(
            "worker-b",
            &[DurableJobKind::KnowledgeConsistencySync],
            30,
            t1 + ChronoDuration::seconds(29)
        )
        .await
        .expect("before backoff")
        .is_none());
    let b2 = repo
        .claim_next(
            "worker-b",
            &[DurableJobKind::KnowledgeConsistencySync],
            30,
            t1 + ChronoDuration::seconds(30),
        )
        .await
        .expect("at backoff")
        .expect("b2");
    assert_eq!(b2.attempts, 2);

    // Let attempt 2/2 lease expire -> claim_next transitions it to dead_letter (LEASE_EXPIRED)
    let after_expiry = t1 + ChronoDuration::seconds(61);
    assert!(repo
        .claim_next(
            "worker-b",
            &[DurableJobKind::KnowledgeConsistencySync],
            30,
            after_expiry
        )
        .await
        .expect("expire scan")
        .is_none());
    let dead_page = repo
        .list_admin(triage_engine::DurableJobFilter {
            status: Some(DurableJobStatus::DeadLetter),
            job_kind: Some(DurableJobKind::KnowledgeConsistencySync),
            limit: 10,
            cursor: None,
        })
        .await
        .expect("list dead");
    let expired_rec = dead_page
        .items
        .iter()
        .find(|r| r.job_id == backoff_job.job_id)
        .expect("expired dead_letter");
    assert_eq!(
        expired_rec.last_error_code.as_deref(),
        Some("LEASE_EXPIRED")
    );
    assert!(expired_rec.finished_at.is_some());
}

#[tokio::test]
async fn admin_jobs_api_enforces_rbac_pagination_conflict_and_audited_requeue() {
    let (app, jobs, audit, office_tok, admin_tok) = build_app();
    let t0 = Utc::now();

    // Seed 2 jobs (one dead_letter, one queued)
    let j1 = jobs
        .enqueue(EnqueueJobInput {
            job_kind: DurableJobKind::HermesEvalCycle,
            idempotency_key: "k1".to_string(),
            payload: serde_json::json!({"lookback_hours": 24}),
            priority: 5,
            max_attempts: 1,
            run_after: t0,
            now: t0,
        })
        .await
        .expect("j1")
        .job;
    let c1 = jobs
        .claim_next("w1", &[DurableJobKind::HermesEvalCycle], 60, t0)
        .await
        .expect("claim")
        .expect("c1");
    let _ = jobs
        .fail(c1.job_id, "w1", c1.attempts, "MODEL_UNAVAILABLE", true, t0)
        .await
        .expect("fail");

    let j2 = jobs
        .enqueue(EnqueueJobInput {
            job_kind: DurableJobKind::PeriodicTriageReportDraft,
            idempotency_key: "k2".to_string(),
            payload: serde_json::json!({}),
            priority: 1,
            max_attempts: 3,
            run_after: t0,
            now: t0 + ChronoDuration::seconds(1),
        })
        .await
        .expect("j2")
        .job;

    // 1. Non-admin gets 403 FORBIDDEN
    let forbidden = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/admin/jobs")
                .header(header::AUTHORIZATION, format!("Bearer {office_tok}"))
                .body(Body::empty())
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(forbidden.status(), StatusCode::FORBIDDEN);

    // 2. Admin list pagination (limit=1 -> cursor -> page 2)
    let resp1 = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/admin/jobs?limit=1")
                .header(header::AUTHORIZATION, format!("Bearer {admin_tok}"))
                .body(Body::empty())
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(resp1.status(), StatusCode::OK);
    let page1: DurableJobPage = json_body(resp1).await;
    assert_eq!(page1.items.len(), 1);
    assert_eq!(page1.items[0].job_id, j2.job_id);
    let cursor = page1.next_cursor.expect("cursor");

    let resp2 = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/api/v1/admin/jobs?limit=1&cursor={cursor}"))
                .header(header::AUTHORIZATION, format!("Bearer {admin_tok}"))
                .body(Body::empty())
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(resp2.status(), StatusCode::OK);
    let page2: DurableJobPage = json_body(resp2).await;
    assert_eq!(page2.items.len(), 1);
    assert_eq!(page2.items[0].job_id, j1.job_id);

    // 3. Malformed UUID -> 400 INVALID_ARGUMENT JSON
    let bad_uuid = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/admin/jobs/not-a-uuid/requeue")
                .header(header::AUTHORIZATION, format!("Bearer {admin_tok}"))
                .body(Body::empty())
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(bad_uuid.status(), StatusCode::BAD_REQUEST);
    let bad_env: ErrorEnvelope = json_body(bad_uuid).await;
    assert_eq!(bad_env.error.code, TriageErrorCode::InvalidArgument);

    // 4. Unknown UUID -> 404 JOB_NOT_FOUND
    let missing = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/api/v1/admin/jobs/{}/requeue", Uuid::new_v4()))
                .header(header::AUTHORIZATION, format!("Bearer {admin_tok}"))
                .body(Body::empty())
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(missing.status(), StatusCode::NOT_FOUND);
    let miss_env: ErrorEnvelope = json_body(missing).await;
    assert_eq!(miss_env.error.code, TriageErrorCode::JobNotFound);

    // 5. Non-dead_letter job -> 409 REVIEW_CONFLICT
    let conflict_non_dl = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/api/v1/admin/jobs/{}/requeue", j2.job_id))
                .header(header::AUTHORIZATION, format!("Bearer {admin_tok}"))
                .body(Body::empty())
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(conflict_non_dl.status(), StatusCode::CONFLICT);
    let conf_env: ErrorEnvelope = json_body(conflict_non_dl).await;
    assert_eq!(conf_env.error.code, TriageErrorCode::ReviewConflict);

    // 6. Active-key collision on dead_letter requeue -> 409 REVIEW_CONFLICT
    let active_same_key = jobs
        .enqueue(EnqueueJobInput {
            job_kind: DurableJobKind::HermesEvalCycle,
            idempotency_key: "k1".to_string(),
            payload: serde_json::json!({}),
            priority: 0,
            max_attempts: 2,
            run_after: t0,
            now: t0,
        })
        .await
        .expect("active dup");
    assert!(active_same_key.inserted);
    let active_conflict = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/api/v1/admin/jobs/{}/requeue", j1.job_id))
                .header(header::AUTHORIZATION, format!("Bearer {admin_tok}"))
                .body(Body::empty())
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(active_conflict.status(), StatusCode::CONFLICT);

    // Complete active_same_key so j1 can be requeued cleanly
    let c_active = jobs
        .claim_next("w2", &[DurableJobKind::HermesEvalCycle], 60, t0)
        .await
        .expect("claim active")
        .expect("job");
    assert!(jobs
        .complete(c_active.job_id, "w2", c_active.attempts, t0)
        .await
        .expect("complete active"));

    // 7. Requeue dead_letter resets all run fields and emits audited DURABLE_JOB_REQUEUED
    let req_ok = app
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/api/v1/admin/jobs/{}/requeue", j1.job_id))
                .header(header::AUTHORIZATION, format!("Bearer {admin_tok}"))
                .header("x-request-id", "req-job-requeue-1")
                .body(Body::empty())
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(req_ok.status(), StatusCode::OK);
    let requeued: DurableJobRecord = json_body(req_ok).await;
    assert_eq!(requeued.status, DurableJobStatus::Queued);
    assert_eq!(requeued.attempts, 0);
    assert_eq!(requeued.leased_by, None);
    assert_eq!(requeued.lease_expires_at, None);
    assert_eq!(requeued.last_error_code, None);
    assert_eq!(requeued.finished_at, None);

    let events = audit.events().await;
    let ev = events
        .iter()
        .find(|e| e.kind == AuditEventKind::DurableJobRequeued)
        .expect("audit event");
    assert_eq!(ev.request_id.as_deref(), Some("req-job-requeue-1"));
    assert_eq!(ev.detail["job_id"], j1.job_id.to_string());
    assert_eq!(ev.detail["previous_status"], "dead_letter");
}

#[tokio::test]
async fn f13_has_terminal_key_automation_config_and_16mib_ingest_body_limit() {
    // 1. AutomationConfig boots without TRIAGE_JWT_SECRET and redacts Debug.
    let cfg = triage_engine::AutomationConfig::from_env(|k| match k {
        "TRIAGE_DATABASE_URL" => Some("postgres://u:secret@127.0.0.1:5432/db".to_string()),
        _ => None,
    })
    .expect("automation config must not require JWT secret");
    assert!(!format!("{cfg:?}").contains("secret"));

    // 2. has_terminal_key detects both completed AND dead_letter schedule bucket jobs
    //    (preventing daemon restarts or poll ticks from triggering a dead-letter storm).
    let repo = InMemoryDurableJobRepository::new();
    let now = Utc::now();
    assert!(!repo
        .has_terminal_key(DurableJobKind::SopFreshnessAudit, "sop_freshness_audit:42")
        .await
        .expect("check before"));
    let job = repo
        .enqueue(EnqueueJobInput {
            job_kind: DurableJobKind::SopFreshnessAudit,
            idempotency_key: "sop_freshness_audit:42".to_string(),
            payload: serde_json::json!({}),
            priority: 0,
            max_attempts: 3,
            run_after: now,
            now,
        })
        .await
        .expect("enqueue")
        .job;
    let claimed = repo
        .claim_next("w1", &[DurableJobKind::SopFreshnessAudit], 60, now)
        .await
        .expect("claim")
        .expect("job");
    assert_eq!(claimed.job_id, job.job_id);
    assert!(repo
        .complete(claimed.job_id, "w1", claimed.attempts, now)
        .await
        .expect("complete"));
    assert!(repo
        .has_terminal_key(DurableJobKind::SopFreshnessAudit, "sop_freshness_audit:42")
        .await
        .expect("check after complete"));

    // Dead-lettered bucket job must ALSO return true for has_terminal_key!
    let dead_job = repo
        .enqueue(EnqueueJobInput {
            job_kind: DurableJobKind::HermesEvalCycle,
            idempotency_key: "hermes_eval_cycle:99".to_string(),
            payload: serde_json::json!({}),
            priority: 0,
            max_attempts: 1,
            run_after: now,
            now,
        })
        .await
        .expect("enqueue dead")
        .job;
    let dead_claimed = repo
        .claim_next("w1", &[DurableJobKind::HermesEvalCycle], 60, now)
        .await
        .expect("claim dead")
        .expect("job");
    let _ = repo
        .fail(
            dead_claimed.job_id,
            "w1",
            dead_claimed.attempts,
            "MODEL_UNAVAILABLE",
            true,
            now,
        )
        .await
        .expect("fail to dead_letter");
    assert_eq!(dead_claimed.job_id, dead_job.job_id);
    assert!(repo
        .has_terminal_key(DurableJobKind::HermesEvalCycle, "hermes_eval_cycle:99")
        .await
        .expect("dead_letter must be terminal"));

    // 3. Route-scoped 16 MiB body cap on /api/v1/admin/ingest-results vs 1 MiB global cap.
    let (app, _jobs, _audit, _office_tok, admin_tok) = build_app();
    let two_mib_payload = format!("{{\"pad\":\"{}\"}}", "a".repeat(2 * 1024 * 1024));

    // Global 1 MiB cap blocks 2 MiB on /api/v1/auth/login -> 413 PAYLOAD_TOO_LARGE
    let resp_login = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/auth/login")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(two_mib_payload.clone()))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(resp_login.status(), StatusCode::PAYLOAD_TOO_LARGE);

    // /api/v1/admin/ingest-results allows >1 MiB (up to 16 MiB) past DefaultBodyLimit -> 400 (NOT 413)
    let resp_ingest = app
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/admin/ingest-results")
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::AUTHORIZATION, format!("Bearer {admin_tok}"))
                .body(Body::from(two_mib_payload))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_ne!(
        resp_ingest.status(),
        StatusCode::PAYLOAD_TOO_LARGE,
        "ingest-results must allow >1 MiB payloads up to 16 MiB"
    );
}
