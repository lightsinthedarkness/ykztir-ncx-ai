//! End-to-end Loop 2 pipeline integration test:
//! StaticTraceSource -> TraceSampler -> wiremock LocalJudgeEvaluator -> SkillProposalEngine
//! -> real temp git repo LocalBranchPrSink -> InMemoryHermesRepository -> Benchmark Gate -> Review.

use std::fs;
use std::path::Path;
use std::process::Command;
use std::sync::Arc;

use chrono::Utc;
use hermes_eval::{
    HermesPipeline, LlmSkillSynthesizer, LocalBranchPrSink, LocalJudgeConfig, LocalJudgeEvaluator,
    LocalSynthesizerConfig, SkillProposalEngine, StaticTraceSource, TraceCandidate, TraceEvaluator,
    TraceSampler,
};
use serde_json::json;
use sop_core::SopSegment;
use tempfile::TempDir;
use triage_engine::{
    EvalRunStatus, HermesRepository, InMemoryHermesRepository, OutboundClientConfig,
    ProposalDecision, ProposalFilter, SkillProposalStatus, TriageErrorCode,
};
use uuid::Uuid;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .current_dir(dir)
        .env("GIT_TERMINAL_PROMPT", "0")
        .args(args)
        .output()
        .expect("spawn git");
    assert!(
        out.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

#[tokio::test]
async fn full_loop2_pipeline_creates_isolated_branch_proposal_and_requires_benchmark_before_approval(
) {
    let tmp = TempDir::new().expect("tmp");
    let repo_dir = tmp.path().to_path_buf();
    git(&repo_dir, &["init", "-b", "main"]);
    git(&repo_dir, &["config", "user.name", "tester"]);
    git(&repo_dir, &["config", "user.email", "tester@local.invalid"]);
    fs::create_dir_all(repo_dir.join("skills")).expect("mkdir");
    fs::write(
        repo_dir.join("skills/ebis.md"),
        "---\nsegment: EBIS\nversion: 1\nupdated_at: 2026-12-04\n---\n\n# EBIS\nPanduan awal.\n",
    )
    .expect("write ebis");
    fs::write(repo_dir.join("soul.md"), "# Immutable Soul\n").expect("write soul");
    git(&repo_dir, &["add", "."]);
    git(&repo_dir, &["commit", "-m", "initial"]);
    let main_before = git(&repo_dir, &["rev-parse", "main"]);

    let judge_server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "choices": [{
                "message": {
                    "content": "{\"faithfulness_score\": 0.45, \"discipline_ok\": true, \"advisory_only_ok\": true, \"failure_category\": \"citation_gap\", \"reason\": \"missing doc version\"}"
                }
            }]
        })))
        .mount(&judge_server)
        .await;

    let candidates = (0..3)
        .map(|_| TraceCandidate {
            session_id: Uuid::new_v4(),
            segment: SopSegment::Ebis,
            had_error: false,
            had_gap: true,
            had_refusal: false,
            had_post_confirm_correction: false,
            message_count: 3,
            transcript_excerpt: "user: HTTPS error\nassistant: restart OHS".to_string(),
            judge_evidence: Vec::new(),
            created_at: Utc::now(),
        })
        .collect();

    let repo = Arc::new(InMemoryHermesRepository::new());
    let mem_repo = Arc::new(triage_engine::memory::InMemoryTemporalMemoryRepository::new());
    let mem_audit = Arc::new(triage_engine::InMemoryAuditSink::new());
    let temporal_memory = Arc::new(triage_engine::memory::TemporalMemoryService::new(
        mem_repo,
        mem_audit.clone(),
        None,
    ));
    let synth_server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "choices": [{
                "message": {
                    "content": "{\"remediation_bullets\": [\"Cantumkan nama berkas SOP EBIS dan versi aktif sebelum langkah manual.\"], \"regression_prompt\": \"EBIS: keystore gagal setelah handover sertifikat, langkah verifikasi?\", \"expected_behavior\": \"Menjawab dengan sitasi dokumen SOP aktif dan disclaimer advisory.\"}"
                }
            }]
        })))
        .mount(&synth_server)
        .await;

    let pipeline = HermesPipeline {
        source: Arc::new(StaticTraceSource { candidates }),
        sampler: TraceSampler::new("hermes-e2e-v1", "salt", 1500).expect("sampler"),
        evaluator: Arc::new(
            LocalJudgeEvaluator::new(LocalJudgeConfig {
                base_url: judge_server.uri(),
                model: "local-judge".to_string(),
                api_key: None,
                http: OutboundClientConfig::default(),
            })
            .expect("judge"),
        ),
        proposal_engine: SkillProposalEngine::new(3).expect("engine"),
        synthesizer: Some(Arc::new(
            LlmSkillSynthesizer::new(LocalSynthesizerConfig {
                base_url: synth_server.uri(),
                model: "local-synth".to_string(),
                api_key: None,
                http: OutboundClientConfig::default(),
            })
            .expect("synthesizer"),
        )),
        pr_sink: Arc::new(LocalBranchPrSink::new(repo_dir.clone(), "main").expect("sink")),
        repo: repo.clone(),
        temporal_memory: Some(temporal_memory.clone()),
        repo_root: repo_dir.clone(),
        evaluator_version: "hermes-e2e-v1".to_string(),
        batch_limit: 50,
    };

    let run = pipeline
        .run_once(Utc::now() - chrono::Duration::hours(1), Utc::now())
        .await
        .expect("run_once");
    assert_eq!(run.status, EvalRunStatus::Completed);
    assert_eq!(run.sampled_fail_count, 3);
    assert_eq!(run.evaluated_count, 3);
    assert_eq!(run.proposals_created, 1);

    // Loop 2 recorded admin_only eval_provenance into bi-temporal memory (F7).
    let office_prov = temporal_memory
        .query_provenance(
            triage_engine::Role::UserKantor,
            triage_engine::memory::ProvenanceQueryInput {
                q: Some("skills/ebis.md".to_string()),
                segment: None,
                doc_id: None,
                as_of: Utc::now(),
                include_invalid: true,
                limit: 10,
                cursor: None,
            },
        )
        .await
        .expect("office prov");
    assert!(office_prov.items.is_empty());

    let admin_prov = temporal_memory
        .query_provenance(
            triage_engine::Role::AdminSop,
            triage_engine::memory::ProvenanceQueryInput {
                q: Some("skills/ebis.md".to_string()),
                segment: None,
                doc_id: None,
                as_of: Utc::now(),
                include_invalid: true,
                limit: 10,
                cursor: None,
            },
        )
        .await
        .expect("admin prov");
    assert_eq!(admin_prov.items.len(), 1);
    assert!(
        mem_audit
            .contains_kind(triage_engine::AuditEventKind::TemporalEpisodeRecorded)
            .await
    );

    // main HEAD is untouched!
    assert_eq!(git(&repo_dir, &["rev-parse", "main"]), main_before);

    // Proposal starts as PendingBenchmark and blocks approval until benchmark passes
    let proposals = repo
        .list_proposals(&ProposalFilter::default(), 10, None)
        .await
        .expect("list");
    assert_eq!(proposals.items.len(), 1);
    let pid = proposals.items[0].proposal_id;
    assert_eq!(
        proposals.items[0].status,
        SkillProposalStatus::PendingBenchmark
    );
    assert_eq!(proposals.items[0].target_path, "skills/ebis.md");
    assert!(
        proposals.items[0].diff_summary.contains("llm-synthesized"),
        "expected LLM-synthesized proposal mode in diff_summary"
    );
    assert!(
        proposals.items[0]
            .diff_summary
            .contains("--- Regression Case Draft ---"),
        "expected regression case YAML draft in diff_summary"
    );
    assert!(
        proposals.items[0].diff_summary.contains("NCX-HERMES-EBIS-"),
        "expected anonymized regression case ID in diff_summary"
    );

    // Closed-loop regression writer must also commit the anonymized YAML file on the isolated branch
    let branch_name = &proposals.items[0].branch_name;
    let reg_path = hermes_eval::regression_proposal_path_for_branch(branch_name)
        .expect("regression proposal path");
    let committed_yaml = git(&repo_dir, &["show", &format!("{branch_name}:{reg_path}")]);
    assert!(committed_yaml.contains("NCX-HERMES-EBIS-"));
    assert!(committed_yaml.contains("category: \"hermes_regression_draft\""));
    assert!(!hermes_eval::contains_forbidden_ip(&committed_yaml));
    assert!(!repo_dir.join(&reg_path).exists());

    let admin_id = Uuid::new_v4();
    let err = repo
        .review_proposal(pid, ProposalDecision::Approved, admin_id, None, Utc::now())
        .await
        .expect_err("must require benchmark");
    assert_eq!(err.code, TriageErrorCode::ProposalBenchmarkRequired);

    let after_bm = repo
        .record_benchmark(pid, true, &"e".repeat(64))
        .await
        .expect("benchmark");
    assert_eq!(after_bm.status, SkillProposalStatus::PendingApproval);

    let approved = repo
        .review_proposal(pid, ProposalDecision::Approved, admin_id, None, Utc::now())
        .await
        .expect("approve");
    assert_eq!(approved.status, SkillProposalStatus::Approved);
}

#[test]
fn zero_db_policy_covers_hermes_eval_manifest() {
    let manifest = fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml"))
        .expect("read Cargo.toml");
    for banned in [
        "oracle",
        "sibyl",
        "oci",
        "odpi",
        "russh",
        "ssh2",
        "openssh",
        "async-ssh2-tokio",
    ] {
        assert!(
            !manifest.contains(&format!("{banned} ")) && !manifest.contains(&format!("{banned}=")),
            "forbidden crate {banned} found in hermes-eval/Cargo.toml"
        );
    }
}

#[tokio::test]
async fn postgres_trace_source_filters_active_sessions_and_detects_refusals() {
    use hermes_eval::{PostgresTraceSource, TraceSource};
    use triage_engine::db::pool::{Database, DEFAULT_ACQUIRE_TIMEOUT_MS, DEFAULT_MAX_CONNECTIONS};

    let Ok(url) = std::env::var("TRIAGE_TEST_DATABASE_URL") else {
        return;
    };
    if url.trim().is_empty() {
        return;
    }
    let db = Database::connect(&url, DEFAULT_MAX_CONNECTIONS, DEFAULT_ACQUIRE_TIMEOUT_MS)
        .await
        .expect("connect test db");
    db.migrate().await.expect("migrate");

    let now = Utc::now();
    let user_id = Uuid::new_v4();
    let username = format!("hermes_pg_test_{}", user_id.simple());
    sqlx::query(
        "INSERT INTO users (user_id, username, password_hash, role, created_at, updated_at)
         VALUES ($1, $2, $3, 'user_kantor', $4, $4)",
    )
    .bind(user_id)
    .bind(&username)
    .bind("$argon2id$v=19$m=19456,t=2,p=1$c3ludGhldGljc2FsdDEyMw$c3ludGhldGljaGFzaDEyMw")
    .bind(now)
    .execute(db.pool())
    .await
    .expect("insert synthetic user");

    // 1. Active in-progress session (updated_at = now, closed_at = NULL) -> MUST be filtered out.
    let active_sid = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO triage_sessions
            (session_id, user_id, segment, stage, turn_count, hops, created_at, updated_at, closed_at)
         VALUES ($1, $2, 'EBIS', 'INTERVIEW', 1, 0, $3, $3, NULL)",
    )
    .bind(active_sid)
    .bind(user_id)
    .bind(now)
    .execute(db.pool())
    .await
    .expect("insert active session");

    // 2. Closed grounded session with citations JSONB, hops=1, session_digest, and zero_db_refusal audit.
    let closed_sid = Uuid::new_v4();
    let digest = serde_json::json!({"topic": "Order Stuck EAI", "stage": "VERDICT"});
    sqlx::query(
        "INSERT INTO triage_sessions
            (session_id, user_id, segment, stage, verdict_kind, turn_count, hops, session_digest, created_at, updated_at, closed_at)
         VALUES ($1, $2, 'EBIS', 'VERDICT', 'grounded', 2, 1, $3, $4, $4, $4)",
    )
    .bind(closed_sid)
    .bind(user_id)
    .bind(&digest)
    .bind(now - chrono::Duration::minutes(10))
    .execute(db.pool())
    .await
    .expect("insert closed grounded session");

    let citations = serde_json::json!([
        {
            "doc_id": "sop-ebis-order-stuck",
            "source_filename": "SOP_Order_Stuck_EAI.docx",
            "segment": "EBIS",
            "doc_version": 2,
            "section_heading": "2.1 Pengecekan S_ORDER",
            "content_sha256": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            "asset_ids": []
        }
    ]);
    sqlx::query(
        "INSERT INTO triage_messages (message_id, session_id, turn_index, role, content, is_error, citations, created_at)
         VALUES ($1, $2, 0, 'user', 'Order EBIS stuck di EAI', FALSE, NULL, $3),
                ($4, $2, 0, 'assistant', 'Ikuti SOP_Order_Stuck_EAI.docx versi 2 secara manual.', FALSE, $5, $3)",
    )
    .bind(Uuid::new_v4())
    .bind(closed_sid)
    .bind(now - chrono::Duration::minutes(10))
    .bind(Uuid::new_v4())
    .bind(&citations)
    .execute(db.pool())
    .await
    .expect("insert closed session messages");

    let audit_chain = triage_engine::audit::chain::AuditChain::new(Arc::new(
        triage_engine::PostgresAuditStore::new(db.pool().clone()),
    ));
    audit_chain
        .append(
            triage_engine::audit::chain::AuditAppend::new(
                "AUTHZ_DENIED",
                format!("req-{}", closed_sid.simple()),
            )
            .with_actor(Some(user_id))
            .with_session(Some(closed_sid))
            .with_payload(serde_json::json!({
                "notice": "ZERO_DB_REFUSAL",
                "session_id": closed_sid.to_string()
            })),
        )
        .await
        .expect("append valid hash-chained refusal audit");

    // 3. Idle error + no_sop_match gap session (updated_at = now - 2h, closed_at = NULL) -> MUST be sampled.
    let idle_sid = Uuid::new_v4();
    let idle_ts = now - chrono::Duration::hours(2);
    sqlx::query(
        "INSERT INTO triage_sessions
            (session_id, user_id, segment, stage, verdict_kind, turn_count, hops, created_at, updated_at, closed_at)
         VALUES ($1, $2, 'RETAIL', 'VERDICT', 'no_sop_match', 1, 0, $3, $3, NULL)",
    )
    .bind(idle_sid)
    .bind(user_id)
    .bind(idle_ts)
    .execute(db.pool())
    .await
    .expect("insert idle gap session");

    sqlx::query(
        "INSERT INTO triage_messages (message_id, session_id, turn_index, role, content, is_error, citations, created_at)
         VALUES ($1, $2, 0, 'assistant', 'Tidak ditemukan SOP yang cocok.', TRUE, NULL, $3)",
    )
    .bind(Uuid::new_v4())
    .bind(idle_sid)
    .bind(idle_ts)
    .execute(db.pool())
    .await
    .expect("insert idle error message");

    let source = PostgresTraceSource::new(db.pool().clone()).with_idle_cutoff_secs(900);
    assert_eq!(source.kind(), "postgres");
    let candidates = source
        .fetch_candidates(
            now - chrono::Duration::hours(24),
            now + chrono::Duration::minutes(1),
            50,
        )
        .await
        .expect("fetch candidates");

    assert!(
        candidates.iter().all(|c| c.session_id != active_sid),
        "active in-progress session must be excluded"
    );

    let closed = candidates
        .iter()
        .find(|c| c.session_id == closed_sid)
        .expect("closed grounded session must be sampled");
    assert_eq!(closed.segment, SopSegment::Ebis);
    assert!(!closed.had_error);
    assert!(!closed.had_gap);
    assert!(
        closed.had_refusal,
        "ZERO_DB_REFUSAL audit must set had_refusal=true"
    );
    assert!(
        closed.had_post_confirm_correction,
        "hops=1 must set had_post_confirm_correction=true"
    );
    assert_eq!(closed.message_count, 2);
    assert!(
        closed.transcript_excerpt.contains("[CITED_SOP_CONTEXT]"),
        "expected [CITED_SOP_CONTEXT] in excerpt: {}",
        closed.transcript_excerpt
    );
    assert!(closed.transcript_excerpt.contains("sop-ebis-order-stuck"));
    assert!(closed
        .transcript_excerpt
        .contains("SOP_Order_Stuck_EAI.docx"));
    assert!(closed.transcript_excerpt.contains("v2"));
    assert!(closed.transcript_excerpt.contains("[SESSION_DIGEST]"));

    let idle = candidates
        .iter()
        .find(|c| c.session_id == idle_sid)
        .expect("idle session older than cutoff must be sampled");
    assert_eq!(idle.segment, SopSegment::Retail);
    assert!(
        idle.had_error,
        "is_error=true message must set had_error=true"
    );
    assert!(
        idle.had_gap,
        "no_sop_match verdict_kind must set had_gap=true"
    );
    assert!(!idle.had_refusal);
    assert_eq!(idle.message_count, 1);

    // Rehydrate this unclosed session by ID. At its creation instant it was not yet idle.
    let version = format!("retry-{idle_sid}");
    seed_due_finding(db.pool(), &version, idle_sid, "postgres").await;
    let repo = triage_engine::SqlxHermesRepository::new(db.pool().clone());
    let sampler = TraceSampler::new(&version, "retry", 1500).unwrap();
    let retries = sampler
        .due_retries(&repo, &source, "idle", 1)
        .await
        .unwrap();
    assert_eq!(retries.len(), 1);
    assert_eq!(&retries[0].0.candidate, idle);
    assert_eq!(retries[0].0.bucket, triage_engine::SampleBucket::Fail);
    assert_eq!(retries[0].1, 1);
    assert!(sampler
        .due_retries(&repo, &source, "other", 1)
        .await
        .unwrap()
        .is_empty());
}

async fn seed_due_finding(pool: &sqlx::PgPool, version: &str, sid: Uuid, kind: &str) {
    sqlx::query(
        "WITH original AS (
            INSERT INTO eval_runs(run_id,evaluator_version,source_kind,status,eval_stage,finished_at)
            VALUES($1,$2,$3,'completed','finished',now()) RETURNING run_id
        )
        INSERT INTO eval_findings(finding_id,run_id,session_id,evaluator_version,segment,
            sample_bucket,judge_provider,discipline_ok,advisory_only_ok,reason,next_retry_at)
        SELECT $4,run_id,$5,$2,'RETAIL','fail','offline',true,true,'null',now()-interval '1 minute'
        FROM original"
    ).bind(Uuid::new_v4()).bind(version).bind(kind).bind(Uuid::new_v4()).bind(sid)
        .execute(pool).await.unwrap();
}

#[tokio::test]
async fn postgres_trace_source_citation_payload_contract_and_deterministic_selection() {
    use hermes_eval::{PostgresTraceSource, TraceSource};
    use triage_engine::api::sse::CitationHit;
    use triage_engine::db::pool::{Database, DEFAULT_ACQUIRE_TIMEOUT_MS, DEFAULT_MAX_CONNECTIONS};

    let Ok(url) = std::env::var("TRIAGE_TEST_DATABASE_URL") else {
        return;
    };
    if url.trim().is_empty() {
        return;
    }
    let db = Database::connect(&url, DEFAULT_MAX_CONNECTIONS, DEFAULT_ACQUIRE_TIMEOUT_MS)
        .await
        .expect("connect test db");
    db.migrate().await.expect("migrate");

    let now = Utc::now();
    let user_id = Uuid::new_v4();
    let username = format!("hermes_cit_test_{}", user_id.simple());
    sqlx::query(
        "INSERT INTO users (user_id, username, password_hash, role, created_at, updated_at)
         VALUES ($1, $2, $3, 'user_kantor', $4, $4)",
    )
    .bind(user_id)
    .bind(&username)
    .bind("$argon2id$v=19$m=19456,t=2,p=1$c3ludGhldGljc2FsdDEyMw$c3ludGhldGljaGFzaDEyMw")
    .bind(now)
    .execute(db.pool())
    .await
    .expect("insert user");

    let sid_rich = Uuid::new_v4();
    let sid_empty = Uuid::new_v4();
    for sid in [sid_rich, sid_empty] {
        sqlx::query(
            "INSERT INTO triage_sessions
                (session_id, user_id, segment, stage, verdict_kind, turn_count, hops, created_at, updated_at, closed_at)
             VALUES ($1, $2, 'EBIS', 'VERDICT', 'grounded', 3, 0, $3, $3, $3)",
        )
        .bind(sid)
        .bind(user_id)
        .bind(now - chrono::Duration::minutes(5))
        .execute(db.pool())
        .await
        .expect("insert session");
    }

    let hit_old_dup = CitationHit {
        doc_id: "sop-dup-001".to_string(),
        chunk_id: None,
        source_filename: "SOP_Dup.docx".to_string(),
        segment: "EBIS".to_string(),
        doc_version: 1,
        section_heading: "1. Lama".to_string(),
        content_sha256: "111111111111aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
            .to_string(),
        asset_ids: vec![],
        visible_evidence_sha256: None,
        truncated: None,
    };
    let hit_v2 = CitationHit {
        doc_id: "sop-ver-002".to_string(),
        chunk_id: None,
        source_filename: "SOP_Ver.docx".to_string(),
        segment: "EBIS".to_string(),
        doc_version: 2,
        section_heading: "2. Revisi".to_string(),
        content_sha256: "222222222222bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"
            .to_string(),
        asset_ids: vec![],
        visible_evidence_sha256: None,
        truncated: None,
    };
    let hit_v10 = CitationHit {
        doc_id: "sop-ver-002".to_string(),
        chunk_id: None,
        source_filename: "SOP_Ver.docx".to_string(),
        segment: "EBIS".to_string(),
        doc_version: 10,
        section_heading: "10. Terbaru".to_string(),
        content_sha256: "333333333333cccccccccccccccccccccccccccccccccccccccccccccccccccc"
            .to_string(),
        asset_ids: vec![],
        visible_evidence_sha256: None,
        truncated: None,
    };
    let hit_latest = CitationHit {
        doc_id: "sop-latest-009".to_string(),
        chunk_id: None,
        source_filename: "SOP_Latest_Turn.docx".to_string(),
        segment: "EBIS".to_string(),
        doc_version: 3,
        section_heading: "3.1 Langkah Akhir".to_string(),
        content_sha256: "999999999999dddddddddddddddddddddddddddddddddddddddddddddddddddd"
            .to_string(),
        asset_ids: vec![],
        visible_evidence_sha256: None,
        truncated: None,
    };

    // Turn 0: 10 repeated identical citations in actual backend object format {status, hits, gap}.
    let repeated_hits: Vec<CitationHit> = (0..10).map(|_| hit_old_dup.clone()).collect();
    let payload_obj_repeated = json!({
        "status": "matched",
        "hits": repeated_hits,
        "gap": null
    });
    // Turn 1: Legacy array format with multiple versions (v2, v10, u32::MAX > i32::MAX),
    // missing optional metadata entry, non-object elements, plus 6 extra unique docs to test LIMIT 8.
    let hit_u32_max = CitationHit {
        doc_id: "sop-ver-002".to_string(),
        chunk_id: None,
        source_filename: "SOP_Ver.docx".to_string(),
        segment: "EBIS".to_string(),
        doc_version: u32::MAX,
        section_heading: "Max Version".to_string(),
        content_sha256: "444444444444eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee"
            .to_string(),
        asset_ids: vec![],
        visible_evidence_sha256: None,
        truncated: None,
    };
    let mut legacy_items = vec![
        serde_json::to_value(&hit_v2).expect("v2"),
        serde_json::to_value(&hit_v10).expect("v10"),
        serde_json::to_value(&hit_u32_max).expect("u32 max"),
        json!({
            "doc_id": "sop-minimal-003",
            "source_filename": "SOP_Minimal.pdf"
        }),
        json!("non-object-string"),
        json!(null),
    ];
    for extra_idx in 1..=6 {
        legacy_items.push(json!({
            "doc_id": format!("sop-zzz-extra-{extra_idx:03}"),
            "source_filename": format!("SOP_Extra_{extra_idx}.docx"),
            "doc_version": 1
        }));
    }
    let payload_legacy_array = serde_json::Value::Array(legacy_items);
    // Turn 2 (latest): Actual object format with latest relevant citation.
    let payload_obj_latest = json!({
        "status": "matched",
        "hits": [hit_latest],
        "gap": null
    });

    sqlx::query(
        "INSERT INTO triage_messages (message_id, session_id, turn_index, role, content, is_error, citations, created_at)
         VALUES ($1, $2, 0, 'assistant', 'Turn 0 repeated', FALSE, $3, $4),
                ($5, $2, 1, 'assistant', 'Turn 1 multi-version', FALSE, $6, $7),
                ($8, $2, 2, 'assistant', 'Turn 2 latest', FALSE, $9, $10)",
    )
    .bind(Uuid::new_v4())
    .bind(sid_rich)
    .bind(&payload_obj_repeated)
    .bind(now - chrono::Duration::minutes(5))
    .bind(Uuid::new_v4())
    .bind(&payload_legacy_array)
    .bind(now - chrono::Duration::minutes(4))
    .bind(Uuid::new_v4())
    .bind(&payload_obj_latest)
    .bind(now - chrono::Duration::minutes(3))
    .execute(db.pool())
    .await
    .expect("insert rich citation messages");

    // Empty hits object & NULL citations session -> must NOT emit [CITED_SOP_CONTEXT].
    let payload_empty_obj = json!({ "status": "no_sop_match", "hits": [], "gap": null });
    sqlx::query(
        "INSERT INTO triage_messages (message_id, session_id, turn_index, role, content, is_error, citations, created_at)
         VALUES ($1, $2, 0, 'user', 'Tanya umum', FALSE, NULL, $3),
                ($4, $2, 0, 'assistant', 'Tidak ada SOP', FALSE, $5, $3)",
    )
    .bind(Uuid::new_v4())
    .bind(sid_empty)
    .bind(now - chrono::Duration::minutes(5))
    .bind(Uuid::new_v4())
    .bind(&payload_empty_obj)
    .execute(db.pool())
    .await
    .expect("insert empty citation messages");

    let source = PostgresTraceSource::new(db.pool().clone()).with_idle_cutoff_secs(900);
    let first = source
        .fetch_candidates(
            now - chrono::Duration::hours(1),
            now + chrono::Duration::minutes(1),
            50,
        )
        .await
        .expect("fetch 1");
    let second = source
        .fetch_candidates(
            now - chrono::Duration::hours(1),
            now + chrono::Duration::minutes(1),
            50,
        )
        .await
        .expect("fetch 2");

    let rich_1 = first
        .iter()
        .find(|c| c.session_id == sid_rich)
        .expect("rich 1");
    let rich_2 = second
        .iter()
        .find(|c| c.session_id == sid_rich)
        .expect("rich 2");
    assert_eq!(
        rich_1.transcript_excerpt, rich_2.transcript_excerpt,
        "citation selection must be 100% deterministic across runs"
    );

    let cited_section = rich_1
        .transcript_excerpt
        .split("[CITED_SOP_CONTEXT]\n")
        .nth(1)
        .expect("[CITED_SOP_CONTEXT] must be present");
    let lines: Vec<&str> = cited_section.lines().collect();
    assert_eq!(
        lines.len(),
        8,
        "11 unique citations must be deterministically capped at LIMIT 8 after deduplication, got: {lines:?}"
    );
    assert!(
        lines[0].contains("sop-latest-009") && lines[0].contains("sha256=999999999999"),
        "latest turn citation must be first with sha256 provenance: {}",
        lines[0]
    );
    // Turn 1: sop-ver-002 u32::MAX must sort before v10 before v2 (BIGINT numeric DESC, no INT4 overflow).
    let idx_max = lines
        .iter()
        .position(|l| l.contains("sop-ver-002") && l.contains(&format!("| v{} |", u32::MAX)))
        .expect("u32::MAX");
    let idx_v10 = lines
        .iter()
        .position(|l| l.contains("sop-ver-002") && l.contains("| v10 |"))
        .expect("v10");
    let idx_v2 = lines
        .iter()
        .position(|l| l.contains("sop-ver-002") && l.contains("| v2 |"))
        .expect("v2");
    assert!(idx_max < idx_v10 && idx_v10 < idx_v2, "u32::MAX > v10 > v2");
    assert!(
        lines
            .iter()
            .any(|l| l.contains("sop-minimal-003 | SOP_Minimal.pdf | v?")),
        "missing optional metadata must degrade cleanly: {lines:?}"
    );
    // Turn 0 repeated citation is dropped only because 10 newer turn-1/turn-2 unique citations fill LIMIT 8!
    assert!(
        lines.iter().all(|l| !l.contains("sop-dup-001")),
        "older turn-0 duplicate must be evicted in favor of 8 newer turn-1/turn-2 unique citations"
    );

    let empty = first
        .iter()
        .find(|c| c.session_id == sid_empty)
        .expect("empty");
    assert!(
        !empty.transcript_excerpt.contains("[CITED_SOP_CONTEXT]"),
        "empty hits and NULL citations must not emit [CITED_SOP_CONTEXT]"
    );
}

// A sequence in the test DB allocates non-overlapping hours across workers and
// repeated runs. Start well before the historical random sampling windows.
async fn isolated_window(pool: &sqlx::PgPool) -> chrono::DateTime<Utc> {
    let mut tx = pool.begin().await.unwrap();
    sqlx::query("SELECT pg_advisory_xact_lock(hashtext('hermes_test_window'))")
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("CREATE SEQUENCE IF NOT EXISTS hermes_test_window")
        .execute(&mut *tx)
        .await
        .unwrap();
    let ts=sqlx::query_scalar("SELECT timestamptz '1900-01-01 00:00:00+00' - nextval('hermes_test_window') * interval '1 hour'").fetch_one(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    ts
}

#[tokio::test]
async fn postgres_hermes_full_cycle_idempotency_and_concurrency() {
    use hermes_eval::evaluator::{EvalVerdict, TraceEvaluator};
    use hermes_eval::proposal::{GitPrSink, PrSubmission, ProposalSubmission};
    use hermes_eval::{PostgresTraceSource, TraceSource};
    use sqlx::Row;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use triage_engine::audit::events::ChainedAuditSink;
    use triage_engine::db::pool::{Database, DEFAULT_ACQUIRE_TIMEOUT_MS, DEFAULT_MAX_CONNECTIONS};
    use triage_engine::memory::{SqlxTemporalMemoryRepository, TemporalMemoryService};
    use triage_engine::{FailureCategory, PostgresAuditStore, SqlxHermesRepository, TriageError};

    let Ok(url) = std::env::var("TRIAGE_TEST_DATABASE_URL") else {
        return;
    };
    if url.trim().is_empty() {
        return;
    }
    let db = Database::connect(&url, DEFAULT_MAX_CONNECTIONS, DEFAULT_ACQUIRE_TIMEOUT_MS)
        .await
        .expect("connect test db");
    db.migrate().await.expect("migrate");

    struct CountingSyntheticJudge {
        calls: AtomicUsize,
        fail_mode: AtomicBool,
    }
    #[async_trait::async_trait]
    impl TraceEvaluator for CountingSyntheticJudge {
        async fn evaluate(&self, _candidate: &TraceCandidate) -> Result<EvalVerdict, TriageError> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            if self.fail_mode.load(Ordering::SeqCst) {
                return Err(TriageError::new(
                    TriageErrorCode::DependencyUnavailable,
                    "synthetic judge unavailable",
                ));
            }
            Ok(EvalVerdict {
                judge_provider: "synthetic_contract_judge".to_string(),
                judge_fallback: false,
                faithfulness_score: Some(0.6),
                discipline_ok: false,
                advisory_only_ok: true,
                failure_category: Some(FailureCategory::CitationGap),
                reason: "synthetic citation gap".to_string(),
                included_evidence_count: 0,
                excluded_evidence_count: 0,
                excerpt_evaluated: false,
                visible_evidence_sha256_prefix: None,
            })
        }
    }

    struct InMemoryPrSink {
        submissions: AtomicUsize,
    }
    #[async_trait::async_trait]
    impl GitPrSink for InMemoryPrSink {
        async fn submit_proposal(
            &self,
            submission: &ProposalSubmission<'_>,
        ) -> Result<PrSubmission, TriageError> {
            self.submissions.fetch_add(1, Ordering::SeqCst);
            Ok(PrSubmission {
                branch_name: submission.branch_name.to_string(),
                pr_url: None,
                commit_sha: None,
                regression_case_path: None,
            })
        }
    }

    let tmp = TempDir::new().expect("tmp");
    let repo_dir = tmp.path().to_path_buf();
    fs::create_dir_all(repo_dir.join("skills")).expect("mkdir skills");
    fs::write(
        repo_dir.join("skills/ebis.md"),
        "---\nsegment: EBIS\nversion: 1\nupdated_at: 2026-12-04\n---\n\n# EBIS\nPanduan awal.\n",
    )
    .expect("write ebis skill");

    let base_ts = isolated_window(db.pool()).await;
    let since = base_ts - chrono::Duration::minutes(5);
    let until = base_ts + chrono::Duration::minutes(30);

    let user_id = Uuid::new_v4();
    let username = format!("hermes_idem_{}", user_id.simple());
    sqlx::query(
        "INSERT INTO users (user_id, username, password_hash, role, created_at, updated_at)
         VALUES ($1, $2, $3, 'user_kantor', $4, $4)",
    )
    .bind(user_id)
    .bind(&username)
    .bind("$argon2id$v=19$m=19456,t=2,p=1$c3ludGhldGljc2FsdDEyMw$c3ludGhldGljaGFzaDEyMw")
    .bind(base_ts)
    .execute(db.pool())
    .await
    .expect("insert user");

    let insert_fail_session = |pool: sqlx::PgPool, offset_secs: i64| async move {
        let sid = Uuid::new_v4();
        let ts = base_ts + chrono::Duration::seconds(offset_secs);
        sqlx::query(
            "INSERT INTO triage_sessions
                (session_id, user_id, segment, stage, verdict_kind, turn_count, hops, created_at, updated_at, closed_at)
             VALUES ($1, $2, 'EBIS', 'VERDICT', 'no_sop_match', 1, 0, $3, $3, $3)",
        )
        .bind(sid)
        .bind(user_id)
        .bind(ts)
        .execute(&pool)
        .await
        .expect("insert fail session");
        sqlx::query(
            "INSERT INTO triage_messages (message_id, session_id, turn_index, role, content, is_error, citations, created_at)
             VALUES ($1, $2, 0, 'assistant', 'Gap SOP EBIS', TRUE, NULL, $3)",
        )
        .bind(Uuid::new_v4())
        .bind(sid)
        .bind(ts)
        .execute(&pool)
        .await
        .expect("insert fail message");
        sid
    };

    let s1 = insert_fail_session(db.pool().clone(), 10).await;
    let s2 = insert_fail_session(db.pool().clone(), 20).await;
    let s3 = insert_fail_session(db.pool().clone(), 30).await;

    let judge = Arc::new(CountingSyntheticJudge {
        calls: AtomicUsize::new(0),
        fail_mode: AtomicBool::new(false),
    });
    let pr_sink = Arc::new(InMemoryPrSink {
        submissions: AtomicUsize::new(0),
    });
    let hermes_repo = Arc::new(SqlxHermesRepository::new(db.pool().clone()));
    let mem_repo = Arc::new(SqlxTemporalMemoryRepository::new(db.pool().clone()));
    let audit_sink = Arc::new(ChainedAuditSink::new(Arc::new(PostgresAuditStore::new(
        db.pool().clone(),
    ))));
    let temporal_memory = Arc::new(TemporalMemoryService::new(mem_repo, audit_sink, None));
    let source: Arc<dyn TraceSource> = Arc::new(PostgresTraceSource::new(db.pool().clone()));

    let mk_pipeline = |version: &str| HermesPipeline {
        source: source.clone(),
        sampler: TraceSampler::new(version, "p1b-salt", 1500).expect("sampler"),
        evaluator: judge.clone(),
        proposal_engine: SkillProposalEngine::new(3).expect("proposal engine"),
        synthesizer: None,
        pr_sink: pr_sink.clone(),
        repo: hermes_repo.clone(),
        temporal_memory: Some(temporal_memory.clone()),
        repo_root: repo_dir.clone(),
        evaluator_version: version.to_string(),
        batch_limit: 50,
    };

    let v1 = format!("p1b-v1-{}", user_id.simple());
    let v2 = format!("p1b-v2-{}", user_id.simple());
    let count_findings = |ver: String| {
        let pool = db.pool().clone();
        async move {
            let row = sqlx::query(
                "SELECT COUNT(*)::BIGINT AS c FROM eval_findings WHERE evaluator_version = $1",
            )
            .bind(&ver)
            .fetch_one(&pool)
            .await
            .expect("count findings");
            row.try_get::<i64, _>("c").expect("c")
        }
    };
    let count_mem_nodes = || {
        let pool = db.pool().clone();
        async move {
            let row = sqlx::query(
                "SELECT COUNT(*)::BIGINT AS c FROM temporal_episodes WHERE episode_kind = 'eval_provenance'",
            )
            .fetch_one(&pool)
            .await
            .expect("count temporal_episodes");
            row.try_get::<i64, _>("c").expect("c")
        }
    };

    // SCENARIO 1: First execution.
    let mem_before = count_mem_nodes().await;
    let run1 = mk_pipeline(&v1).run_once(since, until).await.expect("run1");
    assert_eq!(run1.status, EvalRunStatus::Completed);
    assert_eq!(run1.evaluator_version, v1);
    assert_eq!(run1.evaluated_count, 3);
    assert_eq!(run1.unmeasured_count, 0);
    assert_eq!(run1.proposals_created, 1);
    assert_eq!(judge.calls.load(Ordering::SeqCst), 3);
    assert_eq!(count_findings(v1.clone()).await, 3);
    let mem_after_run1 = count_mem_nodes().await;
    assert_eq!(mem_after_run1, mem_before + 1);

    // SCENARIO 2: Identical execution (0 re-judge, 0 duplicate findings/proposals/memory).
    let run2 = mk_pipeline(&v1).run_once(since, until).await.expect("run2");
    assert_eq!(run2.status, EvalRunStatus::Completed);
    assert_eq!(run2.evaluated_count, 0);
    assert_eq!(run2.unmeasured_count, 0);
    assert_eq!(run2.proposals_created, 0);
    assert_eq!(
        judge.calls.load(Ordering::SeqCst),
        3,
        "must NOT re-evaluate already judged sessions"
    );
    assert_eq!(count_findings(v1.clone()).await, 3);
    assert_eq!(pr_sink.submissions.load(Ordering::SeqCst), 1);
    assert_eq!(
        count_mem_nodes().await,
        mem_after_run1,
        "no-op re-run must NOT create duplicate memory records"
    );

    // SCENARIO 3: Incremental execution.
    let _s4 = insert_fail_session(db.pool().clone(), 40).await;
    let run3 = mk_pipeline(&v1).run_once(since, until).await.expect("run3");
    assert_eq!(run3.evaluated_count, 1);
    assert_eq!(judge.calls.load(Ordering::SeqCst), 4);
    assert_eq!(count_findings(v1.clone()).await, 4);
    assert!(hermes_repo.has_finding(s1, &v1).await.expect("s1"));
    assert!(hermes_repo.has_finding(s2, &v1).await.expect("s2"));
    assert!(hermes_repo.has_finding(s3, &v1).await.expect("s3"));

    // SCENARIO 4: Evaluator version change (v2 re-evaluates while preserving v1 history).
    let run4 = mk_pipeline(&v2).run_once(since, until).await.expect("run4");
    assert_eq!(run4.evaluated_count, 4);
    assert_eq!(
        count_findings(v1.clone()).await,
        4,
        "historical v1 findings must remain intact"
    );
    assert_eq!(
        count_findings(v2.clone()).await,
        4,
        "v2 findings recorded independently"
    );

    // SCENARIO 5: Judge failure -> unmeasured_count=1, NOT persisted as pass, retried on recovery.
    let s5 = insert_fail_session(db.pool().clone(), 50).await;
    judge.fail_mode.store(true, Ordering::SeqCst);
    let run5_fail = mk_pipeline(&v1)
        .run_once(since, until)
        .await
        .expect("run5 fail");
    assert_eq!(run5_fail.status, EvalRunStatus::Completed);
    assert_eq!(run5_fail.evaluated_count, 0);
    assert_eq!(run5_fail.unmeasured_count, 1);
    assert!(
        !hermes_repo.has_finding(s5, &v1).await.expect("s5 absent"),
        "unmeasured judge error must NOT be persisted as pass"
    );

    judge.fail_mode.store(false, Ordering::SeqCst);
    let run5_retry = mk_pipeline(&v1)
        .run_once(since, until)
        .await
        .expect("run5 retry");
    assert_eq!(run5_retry.evaluated_count, 1);
    assert_eq!(run5_retry.unmeasured_count, 0);
    assert!(hermes_repo.has_finding(s5, &v1).await.expect("s5 retried"));
    assert_eq!(count_findings(v1.clone()).await, 5);

    // SCENARIO 6: Concurrent 2-worker execution on 3 new sessions (reaches min_cluster_size=3) ->
    // zero duplicate persisted findings, accurate combined evaluated_count, and <=1 new proposal.
    let _s6 = insert_fail_session(db.pool().clone(), 60).await;
    let _s7 = insert_fail_session(db.pool().clone(), 70).await;
    let _s8 = insert_fail_session(db.pool().clone(), 80).await;
    let proposals_before_concurrent: i64 =
        sqlx::query("SELECT COUNT(*)::BIGINT AS c FROM skill_proposals")
            .fetch_one(db.pool())
            .await
            .expect("count proposals")
            .try_get("c")
            .expect("c");
    let p_a = mk_pipeline(&v1);
    let p_b = mk_pipeline(&v1);
    let (res_a, res_b) = tokio::join!(p_a.run_once(since, until), p_b.run_once(since, until));
    let run_a = res_a.expect("worker A");
    let run_b = res_b.expect("worker B");
    assert_eq!(run_a.status, EvalRunStatus::Completed);
    assert_eq!(run_b.status, EvalRunStatus::Completed);
    assert_eq!(
        count_findings(v1.clone()).await,
        8,
        "UNIQUE(session_id, evaluator_version) + ON CONFLICT DO NOTHING guarantees zero duplicate persisted findings"
    );
    assert_eq!(
        run_a.evaluated_count + run_b.evaluated_count,
        3,
        "combined evaluated_count across concurrent workers must equal exact newly inserted findings"
    );
    let proposals_after_concurrent: i64 =
        sqlx::query("SELECT COUNT(*)::BIGINT AS c FROM skill_proposals")
            .fetch_one(db.pool())
            .await
            .expect("count proposals after")
            .try_get("c")
            .expect("c");
    assert_eq!(
        proposals_after_concurrent - proposals_before_concurrent,
        1,
        "concurrent workers must persist exactly 1 proposal for the new eligible cluster without duplicates"
    );

    // A source outage fails the run itself. Retry the same durable job, including
    // a due Langfuse session with no corresponding triage_sessions row.
    let server = MockServer::start().await;
    let endpoint = "/api/public/traces";
    Mock::given(method("GET"))
        .and(path(endpoint))
        .respond_with(ResponseTemplate::new(503))
        .expect(1)
        .mount(&server)
        .await;
    let sid = Uuid::new_v4();
    let version = format!("retry-{sid}");
    let mut pipeline = mk_pipeline(&version);
    pipeline.source = Arc::new(
        hermes_eval::LangfuseTraceSource::new(hermes_eval::LangfuseSourceConfig {
            base_url: server.uri(),
            public_key: "fixture".into(),
            secret_key: "fixture".into(),
            http: OutboundClientConfig::default(),
        })
        .unwrap(),
    );
    let job = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO durable_jobs(job_id,job_kind,idempotency_key,status)
        VALUES($1,'hermes_eval_cycle',$2,'running')",
    )
    .bind(job)
    .bind(format!("hermes_eval_cycle:{job}"))
    .execute(db.pool())
    .await
    .unwrap();
    let failure = pipeline
        .run_job(since, until, Some((job, "first")))
        .await
        .unwrap_err();
    assert_eq!(failure.code, TriageErrorCode::DependencyUnavailable);
    let failed: Uuid = sqlx::query_scalar("SELECT run_id FROM eval_runs
        WHERE evaluator_version=$1 AND status='failed' AND eval_stage='finished' AND durable_job_id IS NULL")
        .bind(&version).fetch_one(db.pool()).await.unwrap();
    server.verify().await;
    server.reset().await;
    seed_due_finding(db.pool(), &version, sid, "langfuse").await;
    Mock::given(method("GET"))
        .and(path(endpoint))
        .and(wiremock::matchers::query_param(
            "sessionId",
            sid.to_string(),
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"data":[{
            "sessionId":sid, "output":"retry only", "metadata":{"segment":"RETAIL"}
        }]})))
        .with_priority(1)
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(endpoint))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"data":[]})))
        .with_priority(2)
        .expect(1)
        .mount(&server)
        .await;
    let retry = pipeline
        .run_job(since, until, Some((job, "second")))
        .await
        .unwrap();
    assert_ne!(retry.run_id, failed);
    assert_eq!(retry.status, EvalRunStatus::Completed);
    assert_eq!((retry.sampled_fail_count, retry.evaluated_count), (1, 1));
    let attempts: i32 = sqlx::query_scalar("SELECT eval_attempts FROM eval_findings
        WHERE session_id=$1 AND run_id=$2 AND faithfulness_score IS NOT NULL AND retry_lease_owner IS NULL")
        .bind(sid).bind(retry.run_id).fetch_one(db.pool()).await.unwrap();
    assert_eq!(attempts, 2);
    let replay = pipeline
        .run_job(since, until, Some((job, "third")))
        .await
        .unwrap();
    assert_eq!(replay.run_id, retry.run_id);
    server.verify().await;
}

#[tokio::test]
async fn postgres_hermes_concurrent_partitions_and_proposal_side_effects() {
    use hermes_eval::evaluator::{EvalVerdict, TraceEvaluator};
    use hermes_eval::proposal::{GitPrSink, PrSubmission, ProposalSubmission};
    use hermes_eval::{PostgresTraceSource, TraceSource};
    use sqlx::Row;
    use std::collections::HashSet;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use tokio::sync::Barrier;
    use triage_engine::audit::events::ChainedAuditSink;
    use triage_engine::db::pool::{Database, DEFAULT_ACQUIRE_TIMEOUT_MS, DEFAULT_MAX_CONNECTIONS};
    use triage_engine::memory::{SqlxTemporalMemoryRepository, TemporalMemoryService};
    use triage_engine::{FailureCategory, PostgresAuditStore, SqlxHermesRepository, TriageError};

    let Ok(url) = std::env::var("TRIAGE_TEST_DATABASE_URL") else {
        return;
    };
    if url.trim().is_empty() {
        return;
    }
    let db = Database::connect(&url, DEFAULT_MAX_CONNECTIONS, DEFAULT_ACQUIRE_TIMEOUT_MS)
        .await
        .expect("connect test db");
    db.migrate().await.expect("migrate");

    // Deterministic synthetic judge with optional Barrier after evaluating its assigned partition
    // so both concurrent workers finish inserting their partitioned findings before clustering.
    struct SyncSyntheticJudge {
        calls: Arc<AtomicUsize>,
        barrier_after: Option<(usize, Arc<Barrier>)>,
        local_done: AtomicUsize,
    }
    #[async_trait::async_trait]
    impl TraceEvaluator for SyncSyntheticJudge {
        async fn evaluate(&self, _candidate: &TraceCandidate) -> Result<EvalVerdict, TriageError> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            let done = self.local_done.fetch_add(1, Ordering::SeqCst) + 1;
            if let Some((target, ref barrier)) = self.barrier_after {
                if done == target {
                    tokio::time::timeout(std::time::Duration::from_secs(10), barrier.wait())
                        .await
                        .expect("partition judge barrier timed out after 10s");
                }
            }
            Ok(EvalVerdict {
                judge_provider: "synthetic_partition_judge".to_string(),
                judge_fallback: false,
                faithfulness_score: Some(0.55),
                discipline_ok: false,
                advisory_only_ok: true,
                failure_category: Some(FailureCategory::CitationGap),
                reason: "synthetic partition citation gap".to_string(),
                included_evidence_count: 0,
                excluded_evidence_count: 0,
                excerpt_evaluated: false,
                visible_evidence_sha256_prefix: None,
            })
        }
    }

    // TraceSource that filters candidates to a worker's assigned subset (forcing exact 2+1, 1+2,
    // 3+0, 0+3 partitions deterministically without sleeps) while still reading from actual PostgreSQL.
    struct PartitionedPostgresSource {
        inner: PostgresTraceSource,
        allowed_sessions: HashSet<Uuid>,
    }
    #[async_trait::async_trait]
    impl TraceSource for PartitionedPostgresSource {
        async fn fetch_candidates_by_ids(
            &self,
            ids: &[Uuid],
        ) -> Result<Vec<TraceCandidate>, TriageError> {
            let allowed: Vec<_> = ids
                .iter()
                .copied()
                .filter(|id| self.allowed_sessions.contains(id))
                .collect();
            self.inner.fetch_candidates_by_ids(&allowed).await
        }
        fn kind(&self) -> &'static str {
            "postgres"
        }
        async fn fetch_candidates(
            &self,
            since: chrono::DateTime<Utc>,
            until: chrono::DateTime<Utc>,
            limit: usize,
        ) -> Result<Vec<TraceCandidate>, TriageError> {
            let all = self.inner.fetch_candidates(since, until, limit).await?;
            Ok(all
                .into_iter()
                .filter(|c| self.allowed_sessions.contains(&c.session_id))
                .collect())
        }
    }

    // Deterministic PR sink that preserves the EXACT branch_name (no counter suffix!) and
    // separately tracks proposal_attempts vs successful_sink_submissions.
    struct ExactBranchPrSink {
        proposal_attempts: AtomicUsize,
        successful_sink_submissions: AtomicUsize,
        fail_mode: AtomicBool,
    }
    #[async_trait::async_trait]
    impl GitPrSink for ExactBranchPrSink {
        async fn submit_proposal(
            &self,
            submission: &ProposalSubmission<'_>,
        ) -> Result<PrSubmission, TriageError> {
            self.proposal_attempts.fetch_add(1, Ordering::SeqCst);
            if self.fail_mode.load(Ordering::SeqCst) {
                return Err(TriageError::new(
                    TriageErrorCode::DependencyUnavailable,
                    "simulated git sink outage",
                ));
            }
            self.successful_sink_submissions
                .fetch_add(1, Ordering::SeqCst);
            Ok(PrSubmission {
                branch_name: submission.branch_name.to_string(),
                pr_url: Some(format!(
                    "https://git.internal.invalid/pr/{}",
                    submission.branch_name
                )),
                commit_sha: Some("a".repeat(40)),
                regression_case_path: None,
            })
        }
    }

    let hermes_repo = Arc::new(SqlxHermesRepository::new(db.pool().clone()));
    let mem_repo = Arc::new(SqlxTemporalMemoryRepository::new(db.pool().clone()));
    let audit_sink = Arc::new(ChainedAuditSink::new(Arc::new(PostgresAuditStore::new(
        db.pool().clone(),
    ))));
    let temporal_memory = Arc::new(TemporalMemoryService::new(mem_repo, audit_sink, None));

    // Helper: create an isolated fixture (unique user, unique time window, unique skill version ->
    // unique deterministic branch_name per scenario, 3 failing EBIS sessions).
    let setup_scenario = |scenario_idx: i64| {
        let pool = db.pool().clone();
        async move {
            let tmp = TempDir::new().expect("tmp");
            let repo_dir = tmp.path().to_path_buf();
            fs::create_dir_all(repo_dir.join("skills")).expect("mkdir skills");
            let unique_ver = 100 + scenario_idx + (Uuid::new_v4().as_u128() % 10_000) as i64;
            fs::write(
                repo_dir.join("skills/ebis.md"),
                format!(
                    "---\nsegment: EBIS\nversion: {unique_ver}\nupdated_at: 2026-12-15\n---\n\n# EBIS\nScenario {scenario_idx} baseline.\n"
                ),
            )
            .expect("write ebis");

            let base_ts = isolated_window(&pool).await;
            let since = base_ts - chrono::Duration::minutes(5);
            let until = base_ts + chrono::Duration::minutes(30);

            let user_id = Uuid::new_v4();
            let username = format!("hermes_p1bc_{scenario_idx}_{}", user_id.simple());
            sqlx::query(
                "INSERT INTO users (user_id, username, password_hash, role, created_at, updated_at)
                 VALUES ($1, $2, $3, 'user_kantor', $4, $4)",
            )
            .bind(user_id)
            .bind(&username)
            .bind("$argon2id$v=19$m=19456,t=2,p=1$c3ludGhldGljc2FsdDEyMw$c3ludGhldGljaGFzaDEyMw")
            .bind(base_ts)
            .execute(&pool)
            .await
            .expect("insert user");

            let mut sids = Vec::with_capacity(3);
            for idx in 0..3_i64 {
                let sid = Uuid::new_v4();
                let ts = base_ts + chrono::Duration::seconds(10 * (idx + 1));
                // Exercise created_at-in-window + updated_at/closed_at-after-until (Review CRITICAL #1)
                let updated_ts = if idx == 2 {
                    until + chrono::Duration::hours(2)
                } else {
                    ts
                };
                sqlx::query(
                    "INSERT INTO triage_sessions
                        (session_id, user_id, segment, stage, verdict_kind, turn_count, hops, created_at, updated_at, closed_at)
                     VALUES ($1, $2, 'EBIS', 'VERDICT', 'no_sop_match', 1, 0, $3, $4, $4)",
                )
                .bind(sid)
                .bind(user_id)
                .bind(ts)
                .bind(updated_ts)
                .execute(&pool)
                .await
                .expect("insert session");
                sqlx::query(
                    "INSERT INTO triage_messages (message_id, session_id, turn_index, role, content, is_error, citations, created_at)
                     VALUES ($1, $2, 0, 'assistant', 'Gap SOP EBIS', TRUE, NULL, $3)",
                )
                .bind(Uuid::new_v4())
                .bind(sid)
                .bind(ts)
                .execute(&pool)
                .await
                .expect("insert message");
                sids.push(sid);
            }
            let eval_ver = format!("p1bc-s{scenario_idx}-{}", user_id.simple());
            (
                tmp, repo_dir, user_id, base_ts, since, until, sids, eval_ver,
            )
        }
    };

    let count_findings = |ver: String| {
        let pool = db.pool().clone();
        async move {
            sqlx::query(
                "SELECT COUNT(*)::BIGINT AS c FROM eval_findings WHERE evaluator_version = $1",
            )
            .bind(&ver)
            .fetch_one(&pool)
            .await
            .expect("count findings")
            .try_get::<i64, _>("c")
            .expect("c")
        }
    };
    let count_proposals = || {
        let pool = db.pool().clone();
        async move {
            sqlx::query("SELECT COUNT(*)::BIGINT AS c FROM skill_proposals")
                .fetch_one(&pool)
                .await
                .expect("count proposals")
                .try_get::<i64, _>("c")
                .expect("c")
        }
    };
    let count_mem_episodes = || {
        let pool = db.pool().clone();
        async move {
            sqlx::query("SELECT COUNT(*)::BIGINT AS c FROM temporal_episodes WHERE episode_kind = 'eval_provenance'")
                .fetch_one(&pool)
                .await
                .expect("count mem")
                .try_get::<i64, _>("c")
                .expect("c")
        }
    };

    // --- SCENARIOS 1..5: Single worker (3), Concurrent partitions (3+0), (2+1), (1+2), (0+3) ---
    // For (2+1) and (1+2), Worker A processes the first partition and Worker B processes the
    // complementary partition; then a reconciliation/second pass or the second worker observes
    // all 3 persisted findings and produces EXACTLY 1 proposal.
    let partition_matrix: [(&str, usize, usize); 5] = [
        ("1: single worker 3", 3, 0),
        ("2: concurrent 3+0", 3, 0),
        ("3: concurrent 2+1", 2, 1),
        ("4: concurrent 1+2", 1, 2),
        ("5: concurrent 0+3", 0, 3),
    ];

    for (idx, (label, left_n, right_n)) in partition_matrix.iter().enumerate() {
        let (_tmp, repo_dir, _uid, _base_ts, since, until, sids, eval_ver) =
            setup_scenario(idx as i64 + 1).await;
        let props_before = count_proposals().await;
        let mem_before = count_mem_episodes().await;
        let judge_calls = Arc::new(AtomicUsize::new(0));
        let sink = Arc::new(ExactBranchPrSink {
            proposal_attempts: AtomicUsize::new(0),
            successful_sink_submissions: AtomicUsize::new(0),
            fail_mode: AtomicBool::new(false),
        });

        let left_set: HashSet<Uuid> = sids.iter().take(*left_n).copied().collect();
        let right_set: HashSet<Uuid> = sids.iter().skip(*left_n).take(*right_n).copied().collect();

        if idx == 0 {
            // Scenario 1: single worker with all 3 matching failures.
            let p = HermesPipeline {
                source: Arc::new(PostgresTraceSource::new(db.pool().clone())),
                sampler: TraceSampler::new(&eval_ver, "p1bc-salt", 1500).expect("sampler"),
                evaluator: Arc::new(SyncSyntheticJudge {
                    calls: judge_calls.clone(),
                    barrier_after: None,
                    local_done: AtomicUsize::new(0),
                }),
                proposal_engine: SkillProposalEngine::new(3).expect("engine"),
                synthesizer: None,
                pr_sink: sink.clone(),
                repo: hermes_repo.clone(),
                temporal_memory: Some(temporal_memory.clone()),
                repo_root: repo_dir.clone(),
                evaluator_version: eval_ver.clone(),
                batch_limit: 50,
            };
            let run = p.run_once(since, until).await.expect(label);
            assert_eq!(run.evaluated_count, 3, "{label}");
        } else {
            // Scenarios 2..5: 2 concurrent workers with controlled partition (3+0, 2+1, 1+2, 0+3),
            // followed by bounded reconciliation pass when partition split prevented either worker
            // from seeing the other's uncommitted insert mid-flight.
            let barrier = if *left_n > 0 && *right_n > 0 {
                Some(Arc::new(Barrier::new(2)))
            } else {
                None
            };
            let p_a = HermesPipeline {
                source: Arc::new(PartitionedPostgresSource {
                    inner: PostgresTraceSource::new(db.pool().clone()),
                    allowed_sessions: left_set,
                }),
                sampler: TraceSampler::new(&eval_ver, "p1bc-salt", 1500).expect("sampler"),
                evaluator: Arc::new(SyncSyntheticJudge {
                    calls: judge_calls.clone(),
                    barrier_after: barrier.clone().map(|b| (*left_n, b)),
                    local_done: AtomicUsize::new(0),
                }),
                proposal_engine: SkillProposalEngine::new(3).expect("engine"),
                synthesizer: None,
                pr_sink: sink.clone(),
                repo: hermes_repo.clone(),
                temporal_memory: Some(temporal_memory.clone()),
                repo_root: repo_dir.clone(),
                evaluator_version: eval_ver.clone(),
                batch_limit: 50,
            };
            let p_b = HermesPipeline {
                source: Arc::new(PartitionedPostgresSource {
                    inner: PostgresTraceSource::new(db.pool().clone()),
                    allowed_sessions: right_set,
                }),
                sampler: TraceSampler::new(&eval_ver, "p1bc-salt", 1500).expect("sampler"),
                evaluator: Arc::new(SyncSyntheticJudge {
                    calls: judge_calls.clone(),
                    barrier_after: barrier.map(|b| (*right_n, b)),
                    local_done: AtomicUsize::new(0),
                }),
                proposal_engine: SkillProposalEngine::new(3).expect("engine"),
                synthesizer: None,
                pr_sink: sink.clone(),
                repo: hermes_repo.clone(),
                temporal_memory: Some(temporal_memory.clone()),
                repo_root: repo_dir.clone(),
                evaluator_version: eval_ver.clone(),
                batch_limit: 50,
            };
            let (ra, rb) = tokio::join!(p_a.run_once(since, until), p_b.run_once(since, until));
            let run_a = ra.expect("worker A");
            let run_b = rb.expect("worker B");
            assert_eq!(run_a.evaluated_count + run_b.evaluated_count, 3, "{label}");
            assert_eq!(
                run_a.proposals_created + run_b.proposals_created,
                1,
                "{label}: concurrent workers themselves MUST create EXACTLY 1 proposal without needing a 3rd run (P1B-C01)"
            );
            assert_eq!(
                count_proposals().await - props_before,
                1,
                "{label}: immediate post-concurrent persisted proposal count MUST equal 1 (P1B-C01)"
            );
            assert_eq!(
                sink.proposal_attempts.load(Ordering::SeqCst),
                1,
                "{label}: immediate post-concurrent sink attempts MUST equal 1 (P1B-C02)"
            );
            assert_eq!(
                sink.successful_sink_submissions.load(Ordering::SeqCst),
                1,
                "{label}: immediate post-concurrent successful sink submissions MUST equal 1 (P1B-C02)"
            );
            let mem_after_concurrent = count_mem_episodes().await;
            assert!(
                mem_after_concurrent > mem_before,
                "{label}: concurrent work must record temporal memory provenance"
            );

            // Follow-up full-window tick MUST be a strict no-op (0 re-judged, 0 duplicate proposals/sink/memory).
            let p_reconcile = HermesPipeline {
                source: Arc::new(PostgresTraceSource::new(db.pool().clone())),
                sampler: TraceSampler::new(&eval_ver, "p1bc-salt", 1500).expect("sampler"),
                evaluator: Arc::new(SyncSyntheticJudge {
                    calls: judge_calls.clone(),
                    barrier_after: None,
                    local_done: AtomicUsize::new(0),
                }),
                proposal_engine: SkillProposalEngine::new(3).expect("engine"),
                synthesizer: None,
                pr_sink: sink.clone(),
                repo: hermes_repo.clone(),
                temporal_memory: Some(temporal_memory.clone()),
                repo_root: repo_dir.clone(),
                evaluator_version: eval_ver.clone(),
                batch_limit: 50,
            };
            let rec = p_reconcile.run_once(since, until).await.expect("reconcile");
            assert_eq!(
                rec.evaluated_count, 0,
                "{label}: follow-up must not re-judge"
            );
            assert_eq!(
                rec.proposals_created, 0,
                "{label}: follow-up must not create duplicate proposal"
            );
            assert_eq!(
                count_mem_episodes().await,
                mem_after_concurrent,
                "{label}: follow-up no-op must not write duplicate memory episodes"
            );
        }

        assert_eq!(
            count_findings(eval_ver.clone()).await,
            3,
            "{label}: 3 persisted findings"
        );
        assert_eq!(
            judge_calls.load(Ordering::SeqCst),
            3,
            "{label}: zero redundant judge calls"
        );
        assert_eq!(
            count_proposals().await - props_before,
            1,
            "{label}: eligible cluster MUST produce EXACTLY 1 persisted proposal (P1B-C01)"
        );
        assert_eq!(
            sink.successful_sink_submissions.load(Ordering::SeqCst),
            1,
            "{label}: EXACTLY 1 successful sink submission (P1B-C02)"
        );
        assert_eq!(
            sink.proposal_attempts.load(Ordering::SeqCst),
            1,
            "{label}: zero duplicate sink attempts (P1B-C02)"
        );
        assert!(
            count_mem_episodes().await > mem_before,
            "{label}: temporal_memory_episodes recorded"
        );

        // SCENARIO 6 (on Scenario 3 / 2+1): Identical subsequent execution -> 0 findings, 0 proposals, 0 sink, 0 memory!
        if idx == 2 {
            let mem_after = count_mem_episodes().await;
            assert!(mem_after > mem_before);
            let p_noop = HermesPipeline {
                source: Arc::new(PostgresTraceSource::new(db.pool().clone())),
                sampler: TraceSampler::new(&eval_ver, "p1bc-salt", 1500).expect("sampler"),
                evaluator: Arc::new(SyncSyntheticJudge {
                    calls: judge_calls.clone(),
                    barrier_after: None,
                    local_done: AtomicUsize::new(0),
                }),
                proposal_engine: SkillProposalEngine::new(3).expect("engine"),
                synthesizer: None,
                pr_sink: sink.clone(),
                repo: hermes_repo.clone(),
                temporal_memory: Some(temporal_memory.clone()),
                repo_root: repo_dir.clone(),
                evaluator_version: eval_ver.clone(),
                batch_limit: 50,
            };
            let noop = p_noop
                .run_once(since, until)
                .await
                .expect("scenario 6 noop");
            assert_eq!(noop.evaluated_count, 0);
            assert_eq!(noop.proposals_created, 0);
            assert_eq!(judge_calls.load(Ordering::SeqCst), 3);
            assert_eq!(sink.proposal_attempts.load(Ordering::SeqCst), 1);
            assert_eq!(sink.successful_sink_submissions.load(Ordering::SeqCst), 1);
            assert_eq!(count_proposals().await - props_before, 1);
            assert_eq!(count_mem_episodes().await, mem_after);
        }
    }

    // --- SCENARIO 7 (P1B-C02 & P1B-C05): Concurrent same-branch conflict with guaranteed-reach barrier + repeated runs ---
    struct BarrierTraceSource {
        inner: PostgresTraceSource,
        barrier: Arc<Barrier>,
    }
    #[async_trait::async_trait]
    impl TraceSource for BarrierTraceSource {
        async fn fetch_candidates_by_ids(
            &self,
            ids: &[Uuid],
        ) -> Result<Vec<TraceCandidate>, TriageError> {
            self.inner.fetch_candidates_by_ids(ids).await
        }
        fn kind(&self) -> &'static str {
            self.inner.kind()
        }
        async fn fetch_candidates(
            &self,
            since: chrono::DateTime<Utc>,
            until: chrono::DateTime<Utc>,
            limit: usize,
        ) -> Result<Vec<hermes_eval::TraceCandidate>, TriageError> {
            let candidates = self.inner.fetch_candidates(since, until, limit).await?;
            // Guaranteed-reach synchronization point: both workers always reach fetch_candidates
            // before TraceSampler::select()/has_finding(), eliminating P1B-C05 judge-count deadlock.
            tokio::time::timeout(std::time::Duration::from_secs(10), self.barrier.wait())
                .await
                .expect("P1B-C05 fetch_candidates barrier timed out after 10s");
            Ok(candidates)
        }
    }

    for repeat_idx in 0..5_i64 {
        let (_tmp, repo_dir, _uid, _base_ts, since, until, _sids, eval_ver) =
            setup_scenario(70 + repeat_idx).await;
        let props_before = count_proposals().await;
        let mem_before = count_mem_episodes().await;
        let judge_calls = Arc::new(AtomicUsize::new(0));
        let sink = Arc::new(ExactBranchPrSink {
            proposal_attempts: AtomicUsize::new(0),
            successful_sink_submissions: AtomicUsize::new(0),
            fail_mode: AtomicBool::new(false),
        });
        let barrier = Arc::new(Barrier::new(2));
        let mk_same = || HermesPipeline {
            source: Arc::new(BarrierTraceSource {
                inner: PostgresTraceSource::new(db.pool().clone()),
                barrier: barrier.clone(),
            }),
            sampler: TraceSampler::new(&eval_ver, "p1bc-salt", 1500).expect("sampler"),
            evaluator: Arc::new(SyncSyntheticJudge {
                calls: judge_calls.clone(),
                barrier_after: None,
                local_done: AtomicUsize::new(0),
            }),
            proposal_engine: SkillProposalEngine::new(3).expect("engine"),
            synthesizer: None,
            pr_sink: sink.clone(),
            repo: hermes_repo.clone(),
            temporal_memory: Some(temporal_memory.clone()),
            repo_root: repo_dir.clone(),
            evaluator_version: eval_ver.clone(),
            batch_limit: 50,
        };
        let pa = mk_same();
        let pb = mk_same();
        let (ra, rb) = tokio::time::timeout(std::time::Duration::from_secs(15), async {
            tokio::join!(pa.run_once(since, until), pb.run_once(since, until))
        })
        .await
        .unwrap_or_else(|_| panic!("P1B-C05 Scenario 7 repeat {repeat_idx} timed out after 15s"));
        let run_a = ra.expect("s7 worker A");
        let run_b = rb.expect("s7 worker B");
        assert_eq!(run_a.status, EvalRunStatus::Completed);
        assert_eq!(run_b.status, EvalRunStatus::Completed);
        assert_eq!(run_a.evaluated_count + run_b.evaluated_count, 3);
        assert_eq!(run_a.proposals_created + run_b.proposals_created, 1);
        assert_eq!(count_findings(eval_ver.clone()).await, 3);
        assert_eq!(
            count_proposals().await - props_before,
            1,
            "repeat {repeat_idx}: same-branch conflict -> 1 persisted proposal"
        );
        assert_eq!(
            sink.successful_sink_submissions.load(Ordering::SeqCst),
            1,
            "repeat {repeat_idx}: same-branch conflict -> EXACTLY 1 successful sink submission (P1B-C02)"
        );
        assert_eq!(
            sink.proposal_attempts.load(Ordering::SeqCst),
            1,
            "repeat {repeat_idx}: DB-first reservation prevents duplicate sink attempts on same-branch conflict"
        );
        assert!(count_mem_episodes().await > mem_before);
    }

    // --- SCENARIO 8 (P1B-C02): Proposal sink failure and recovery (no silent loss!) ---
    {
        let (_tmp, repo_dir, _uid, _base_ts, since, until, _sids, eval_ver) =
            setup_scenario(8).await;
        let props_before = count_proposals().await;
        let judge_calls = Arc::new(AtomicUsize::new(0));
        let sink = Arc::new(ExactBranchPrSink {
            proposal_attempts: AtomicUsize::new(0),
            successful_sink_submissions: AtomicUsize::new(0),
            fail_mode: AtomicBool::new(true),
        });
        let mk_p = || HermesPipeline {
            source: Arc::new(PostgresTraceSource::new(db.pool().clone())),
            sampler: TraceSampler::new(&eval_ver, "p1bc-salt", 1500).expect("sampler"),
            evaluator: Arc::new(SyncSyntheticJudge {
                calls: judge_calls.clone(),
                barrier_after: None,
                local_done: AtomicUsize::new(0),
            }),
            proposal_engine: SkillProposalEngine::new(3).expect("engine"),
            synthesizer: None,
            pr_sink: sink.clone(),
            repo: hermes_repo.clone(),
            temporal_memory: Some(temporal_memory.clone()),
            repo_root: repo_dir.clone(),
            evaluator_version: eval_ver.clone(),
            batch_limit: 50,
        };

        // Run 1: sink fails -> findings persisted (3), 0 proposals persisted, 1 attempt / 0 successful.
        let r_fail = mk_p()
            .run_once(since, until)
            .await
            .expect("s8 sink fail run");
        assert_eq!(r_fail.evaluated_count, 3);
        assert_eq!(r_fail.proposals_created, 0);
        assert_eq!(count_findings(eval_ver.clone()).await, 3);
        assert_eq!(count_proposals().await - props_before, 0);
        assert_eq!(sink.proposal_attempts.load(Ordering::SeqCst), 1);
        assert_eq!(sink.successful_sink_submissions.load(Ordering::SeqCst), 0);

        // Run 2: sink recovers -> 0 redundant judge calls, cluster recovered -> 1 persisted proposal!
        sink.fail_mode.store(false, Ordering::SeqCst);
        let r_rec = mk_p()
            .run_once(since, until)
            .await
            .expect("s8 recovery run");
        assert_eq!(
            r_rec.evaluated_count, 0,
            "must not re-judge already persisted sessions"
        );
        assert_eq!(
            r_rec.proposals_created, 1,
            "eligible cluster MUST recover after sink outage"
        );
        assert_eq!(judge_calls.load(Ordering::SeqCst), 3);
        assert_eq!(count_proposals().await - props_before, 1);
        assert_eq!(sink.proposal_attempts.load(Ordering::SeqCst), 2);
        assert_eq!(sink.successful_sink_submissions.load(Ordering::SeqCst), 1);

        // SCENARIO 9 & 10: Incremental new session (RETAIL) + Evaluator version change (v2).
        let s_new = Uuid::new_v4();
        let ts_new = until - chrono::Duration::minutes(1);
        sqlx::query(
            "INSERT INTO triage_sessions
                (session_id, user_id, segment, stage, verdict_kind, turn_count, hops, created_at, updated_at, closed_at)
             SELECT $1, user_id, 'RETAIL', 'VERDICT', 'no_sop_match', 1, 0, $2, $2, $2
             FROM triage_sessions WHERE created_at >= $3 AND created_at <= $4 LIMIT 1",
        )
        .bind(s_new)
        .bind(ts_new)
        .bind(since)
        .bind(until)
        .execute(db.pool())
        .await
        .expect("insert incremental session");
        let r_inc = mk_p().run_once(since, until).await.expect("s9 incremental");
        assert_eq!(r_inc.evaluated_count, 1);
        assert_eq!(r_inc.proposals_created, 0);
        assert_eq!(judge_calls.load(Ordering::SeqCst), 4);
        assert_eq!(count_findings(eval_ver.clone()).await, 4);
        assert_eq!(count_proposals().await - props_before, 1);
        assert_eq!(sink.proposal_attempts.load(Ordering::SeqCst), 2);
        assert_eq!(sink.successful_sink_submissions.load(Ordering::SeqCst), 1);

        let eval_ver_v2 = format!("{eval_ver}-v2");
        let mem_before_v2 = count_mem_episodes().await;
        let p_v2 = HermesPipeline {
            source: Arc::new(PostgresTraceSource::new(db.pool().clone())),
            sampler: TraceSampler::new(&eval_ver_v2, "p1bc-salt", 1500).expect("sampler v2"),
            evaluator: Arc::new(SyncSyntheticJudge {
                calls: judge_calls.clone(),
                barrier_after: None,
                local_done: AtomicUsize::new(0),
            }),
            proposal_engine: SkillProposalEngine::new(3).expect("engine"),
            synthesizer: None,
            pr_sink: sink.clone(),
            repo: hermes_repo.clone(),
            temporal_memory: Some(temporal_memory.clone()),
            repo_root: repo_dir.clone(),
            evaluator_version: eval_ver_v2.clone(),
            batch_limit: 50,
        };
        let r_v2 = p_v2.run_once(since, until).await.expect("s10 v2");
        assert_eq!(r_v2.evaluated_count, 4);
        assert_eq!(
            r_v2.proposals_created, 0,
            "identical cluster branch_name already persisted in v1 must not create duplicate proposal in v2"
        );
        assert_eq!(count_proposals().await - props_before, 1);
        assert_eq!(sink.proposal_attempts.load(Ordering::SeqCst), 2);
        assert_eq!(sink.successful_sink_submissions.load(Ordering::SeqCst), 1);
        assert!(count_mem_episodes().await > mem_before_v2);
        assert_eq!(
            count_findings(eval_ver.clone()).await,
            4,
            "historical v1 findings intact"
        );
        assert_eq!(
            count_findings(eval_ver_v2).await,
            4,
            "v2 findings persisted"
        );
    }
}

/// Phase 1B Final Identity Correction (`P1B-C03`): deterministic evidence-based proposal identity
/// with `synthesizer: Some(...)` across Scenarios A..I against isolated PostgreSQL.
#[tokio::test]
async fn postgres_hermes_synthesizer_evidence_identity_and_midnight_window() {
    use chrono::TimeZone;
    use hermes_eval::evaluator::{EvalVerdict, TraceEvaluator};
    use hermes_eval::proposal::{
        GitPrSink, PrSubmission, ProposalSubmission, SkillProposalSynthesizer,
        SkillSynthesisRequest, SynthesizedSkillDraft,
    };
    use hermes_eval::{PostgresTraceSource, TraceSource};
    use sop_core::sha256_bytes;
    use sqlx::Row;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio::sync::{Barrier, Mutex};
    use triage_engine::audit::events::ChainedAuditSink;
    use triage_engine::db::pool::{Database, DEFAULT_ACQUIRE_TIMEOUT_MS, DEFAULT_MAX_CONNECTIONS};
    use triage_engine::memory::{SqlxTemporalMemoryRepository, TemporalMemoryService};
    use triage_engine::{
        FailureCategory, PostgresAuditStore, SqlxHermesRepository, TriageError, TriageErrorCode,
    };

    let Ok(url) = std::env::var("TRIAGE_TEST_DATABASE_URL") else {
        return;
    };
    if url.trim().is_empty() {
        return;
    }
    let db = Database::connect(&url, DEFAULT_MAX_CONNECTIONS, DEFAULT_ACQUIRE_TIMEOUT_MS)
        .await
        .expect("connect test db");
    db.migrate().await.expect("migrate");

    struct CategoryJudge {
        calls: Arc<AtomicUsize>,
        category: FailureCategory,
    }
    #[async_trait::async_trait]
    impl TraceEvaluator for CategoryJudge {
        async fn evaluate(
            &self,
            _candidate: &hermes_eval::TraceCandidate,
        ) -> Result<EvalVerdict, TriageError> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            Ok(EvalVerdict {
                judge_provider: "synthetic-p1bc03-judge".into(),
                judge_fallback: false,
                faithfulness_score: Some(0.40),
                discipline_ok: false,
                advisory_only_ok: true,
                failure_category: Some(self.category),
                reason: "synthetic P1B-C03 failure".into(),
                included_evidence_count: 0,
                excluded_evidence_count: 0,
                excerpt_evaluated: false,
                visible_evidence_sha256_prefix: None,
            })
        }
    }

    enum SynthMode {
        Draft {
            bullet: String,
            prompt: String,
            expected: String,
        },
        Fail,
    }

    struct ControllableSynthesizer {
        calls: Arc<AtomicUsize>,
        mode: SynthMode,
        barrier: Option<Arc<Barrier>>,
    }
    #[async_trait::async_trait]
    impl SkillProposalSynthesizer for ControllableSynthesizer {
        async fn synthesize(
            &self,
            _req: &SkillSynthesisRequest,
        ) -> Result<SynthesizedSkillDraft, TriageError> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            if let Some(ref b) = self.barrier {
                tokio::time::timeout(std::time::Duration::from_secs(10), b.wait())
                    .await
                    .expect("P1B-C03 synthesizer barrier timed out after 10s");
            }
            match &self.mode {
                SynthMode::Draft {
                    bullet,
                    prompt,
                    expected,
                } => Ok(SynthesizedSkillDraft {
                    remediation_bullets: vec![bullet.clone()],
                    regression_prompt: prompt.clone(),
                    expected_behavior: expected.clone(),
                }),
                SynthMode::Fail => Err(TriageError::new(
                    TriageErrorCode::Internal,
                    "simulated synthesizer outage for deterministic fallback",
                )),
            }
        }
    }

    struct BarrierSource {
        inner: PostgresTraceSource,
        barrier: Arc<Barrier>,
    }
    #[async_trait::async_trait]
    impl TraceSource for BarrierSource {
        async fn fetch_candidates_by_ids(
            &self,
            ids: &[Uuid],
        ) -> Result<Vec<TraceCandidate>, TriageError> {
            self.inner.fetch_candidates_by_ids(ids).await
        }
        fn kind(&self) -> &'static str {
            self.inner.kind()
        }
        async fn fetch_candidates(
            &self,
            since: chrono::DateTime<Utc>,
            until: chrono::DateTime<Utc>,
            limit: usize,
        ) -> Result<Vec<hermes_eval::TraceCandidate>, TriageError> {
            let out = self.inner.fetch_candidates(since, until, limit).await?;
            tokio::time::timeout(std::time::Duration::from_secs(10), self.barrier.wait())
                .await
                .expect("P1B-C03 fetch_candidates barrier timed out after 10s");
            Ok(out)
        }
    }

    struct RecordingExactBranchSink {
        proposal_attempts: AtomicUsize,
        successful_sink_submissions: AtomicUsize,
        submitted: Mutex<Vec<(String, String)>>,
    }
    #[async_trait::async_trait]
    impl GitPrSink for RecordingExactBranchSink {
        async fn submit_proposal(
            &self,
            submission: &ProposalSubmission<'_>,
        ) -> Result<PrSubmission, TriageError> {
            self.proposal_attempts.fetch_add(1, Ordering::SeqCst);
            self.submitted.lock().await.push((
                submission.branch_name.to_string(),
                submission.proposed_content.to_string(),
            ));
            self.successful_sink_submissions
                .fetch_add(1, Ordering::SeqCst);
            Ok(PrSubmission {
                branch_name: submission.branch_name.to_string(),
                pr_url: Some(format!(
                    "https://git.local/pr/{}",
                    submission.branch_name.replace('/', "-")
                )),
                commit_sha: None,
                regression_case_path: None,
            })
        }
    }

    let hermes_repo = Arc::new(SqlxHermesRepository::new(db.pool().clone()));
    let mem_repo = Arc::new(SqlxTemporalMemoryRepository::new(db.pool().clone()));
    let audit_sink = Arc::new(ChainedAuditSink::new(Arc::new(PostgresAuditStore::new(
        db.pool().clone(),
    ))));
    let temporal_memory = Arc::new(TemporalMemoryService::new(mem_repo, audit_sink, None));

    let count_findings = |ver: String| {
        let pool = db.pool().clone();
        async move {
            sqlx::query(
                "SELECT COUNT(*)::BIGINT AS c FROM eval_findings WHERE evaluator_version = $1",
            )
            .bind(&ver)
            .fetch_one(&pool)
            .await
            .expect("count findings")
            .try_get::<i64, _>("c")
            .expect("c")
        }
    };
    let count_proposals = || {
        let pool = db.pool().clone();
        async move {
            sqlx::query("SELECT COUNT(*)::BIGINT AS c FROM skill_proposals")
                .fetch_one(&pool)
                .await
                .expect("count proposals")
                .try_get::<i64, _>("c")
                .expect("c")
        }
    };
    let count_mem_episodes = || {
        let pool = db.pool().clone();
        async move {
            sqlx::query(
                "SELECT COUNT(*)::BIGINT AS c FROM temporal_episodes WHERE episode_kind = 'eval_provenance'",
            )
            .fetch_one(&pool)
            .await
            .expect("count mem")
            .try_get::<i64, _>("c")
            .expect("c")
        }
    };

    let base_day_offset = 600 + (Uuid::new_v4().as_u128() % 2_000) as i64;
    let setup_midnight_case = |case_tag: u32, segment_str: &'static str| {
        let pool = db.pool().clone();
        async move {
            let tmp = TempDir::new().expect("tmp");
            let repo_dir = tmp.path().to_path_buf();
            fs::create_dir_all(repo_dir.join("skills")).expect("mkdir skills");
            let seg_lower = segment_str.to_ascii_lowercase();
            let skill_path = repo_dir.join(format!("skills/{seg_lower}.md"));
            fs::write(
                &skill_path,
                format!(
                    "---\nsegment: {segment_str}\nversion: {}\nupdated_at: 2026-12-04\n---\n\n# {segment_str}\nPanduan dasar skenario {case_tag}.\n",
                    500 + case_tag
                ),
            )
            .expect("write skill");

            // Disjoint 5-day stride per case_tag guarantees zero cross-scenario date collision.
            let day_offset = base_day_offset + (case_tag as i64) * 5;
            let anchor_date = (Utc::now() - chrono::Duration::days(day_offset)).date_naive();
            let base_ts = Utc.from_utc_datetime(&anchor_date.and_hms_opt(23, 55, 0).expect("hms"));
            let since = base_ts - chrono::Duration::minutes(10);
            let until_before_midnight = base_ts + chrono::Duration::minutes(4); // 23:59 UTC
            let until_after_midnight = base_ts + chrono::Duration::minutes(35); // next day 00:30 UTC

            let user_id = Uuid::new_v4();
            let username = format!("p1bc03_{case_tag}_{}", &user_id.simple().to_string()[..8]);
            sqlx::query(
                "INSERT INTO users (user_id, username, password_hash, role, created_at, updated_at)
                 VALUES ($1, $2, $3, 'user_kantor', $4, $4)",
            )
            .bind(user_id)
            .bind(&username)
            .bind("$argon2id$v=19$m=19456,t=2,p=1$c3ludGhldGljc2FsdDEyMw$c3ludGhldGljaGFzaDEyMw")
            .bind(base_ts)
            .execute(&pool)
            .await
            .expect("insert user");

            for idx in 0..3_i64 {
                let sid = Uuid::new_v4();
                let ts = base_ts + chrono::Duration::seconds(10 * (idx + 1));
                sqlx::query(
                    "INSERT INTO triage_sessions
                        (session_id, user_id, segment, stage, verdict_kind, turn_count, hops, created_at, updated_at, closed_at)
                     VALUES ($1, $2, $3, 'VERDICT', 'no_sop_match', 1, 0, $4, $4, $4)",
                )
                .bind(sid)
                .bind(user_id)
                .bind(segment_str)
                .bind(ts)
                .execute(&pool)
                .await
                .expect("insert session");
                sqlx::query(
                    "INSERT INTO triage_messages (message_id, session_id, turn_index, role, content, is_error, citations, created_at)
                     VALUES ($1, $2, 0, 'assistant', 'Gap SOP P1B-C03', TRUE, NULL, $3)",
                )
                .bind(Uuid::new_v4())
                .bind(sid)
                .bind(ts)
                .execute(&pool)
                .await
                .expect("insert msg");
            }
            let eval_ver = format!("p1bc03-c{case_tag}-{}", user_id.simple());
            (
                tmp,
                repo_dir,
                user_id,
                base_ts,
                since,
                until_before_midnight,
                until_after_midnight,
                eval_ver,
            )
        }
    };

    // --- SCENARIO A: Identical evidence + identical synthesized text (2 concurrent workers) ---
    {
        let (_tmp, repo_dir, _uid, _base, since, until, _after_mid, eval_ver) =
            setup_midnight_case(1, "EBIS").await;
        let props_before = count_proposals().await;
        let mem_before = count_mem_episodes().await;
        let judge_calls = Arc::new(AtomicUsize::new(0));
        let synth_calls = Arc::new(AtomicUsize::new(0));
        let sink = Arc::new(RecordingExactBranchSink {
            proposal_attempts: AtomicUsize::new(0),
            successful_sink_submissions: AtomicUsize::new(0),
            submitted: Mutex::new(Vec::new()),
        });
        let fetch_barrier = Arc::new(Barrier::new(2));
        let synth_barrier = Arc::new(Barrier::new(2));
        let mk_a = || HermesPipeline {
            source: Arc::new(BarrierSource {
                inner: PostgresTraceSource::new(db.pool().clone()),
                barrier: fetch_barrier.clone(),
            }),
            sampler: TraceSampler::new(&eval_ver, "p1bc03-salt", 1500).expect("sampler"),
            evaluator: Arc::new(CategoryJudge {
                calls: judge_calls.clone(),
                category: FailureCategory::CitationGap,
            }),
            proposal_engine: SkillProposalEngine::new(3).expect("engine"),
            synthesizer: Some(Arc::new(ControllableSynthesizer {
                calls: synth_calls.clone(),
                mode: SynthMode::Draft {
                    bullet: "Sertakan nama dokumen dan versi aktif SOP pada setiap langkah EBIS."
                        .into(),
                    prompt: "Order EBIS gagal validasi, langkah SOP mana yang berlaku?".into(),
                    expected: "Sebutkan dokumen dan versi aktif SOP EBIS.".into(),
                },
                barrier: Some(synth_barrier.clone()),
            })),
            pr_sink: sink.clone(),
            repo: hermes_repo.clone(),
            temporal_memory: Some(temporal_memory.clone()),
            repo_root: repo_dir.clone(),
            evaluator_version: eval_ver.clone(),
            batch_limit: 50,
        };
        let pa = mk_a();
        let pb = mk_a();
        let (ra, rb) = tokio::join!(pa.run_once(since, until), pb.run_once(since, until));
        let (run_a, run_b) = (ra.expect("A worker A"), rb.expect("A worker B"));
        assert_eq!(run_a.evaluated_count + run_b.evaluated_count, 3);
        assert_eq!(run_a.proposals_created + run_b.proposals_created, 1);
        assert!((3..=6).contains(&judge_calls.load(Ordering::SeqCst)));
        assert_eq!(synth_calls.load(Ordering::SeqCst), 2);
        assert_eq!(count_findings(eval_ver).await, 3);
        assert_eq!(count_proposals().await - props_before, 1);
        assert_eq!(sink.proposal_attempts.load(Ordering::SeqCst), 1);
        assert_eq!(sink.successful_sink_submissions.load(Ordering::SeqCst), 1);
        assert!(count_mem_episodes().await > mem_before);
        let submitted = sink.submitted.lock().await;
        assert_eq!(submitted.len(), 1);
        let (branch, content) = &submitted[0];
        let persisted_sha: String = sqlx::query(
            "SELECT proposed_content_sha256 FROM skill_proposals WHERE branch_name = $1",
        )
        .bind(branch)
        .fetch_one(db.pool())
        .await
        .expect("fetch sha")
        .try_get("proposed_content_sha256")
        .expect("sha");
        assert_eq!(persisted_sha, sha256_bytes(content.as_bytes()));
    }

    // --- SCENARIO B: Identical evidence + DIFFERENT valid synthesized remediation wording ---
    {
        let (_tmp, repo_dir, _uid, _base, since, until, _after_mid, eval_ver) =
            setup_midnight_case(2, "EBIS").await;
        let props_before = count_proposals().await;
        let mem_before = count_mem_episodes().await;
        let judge_calls = Arc::new(AtomicUsize::new(0));
        let synth_calls = Arc::new(AtomicUsize::new(0));
        let sink = Arc::new(RecordingExactBranchSink {
            proposal_attempts: AtomicUsize::new(0),
            successful_sink_submissions: AtomicUsize::new(0),
            submitted: Mutex::new(Vec::new()),
        });
        let fetch_barrier = Arc::new(Barrier::new(2));
        let synth_barrier = Arc::new(Barrier::new(2));
        let mk_b = |bullet: &str| HermesPipeline {
            source: Arc::new(BarrierSource {
                inner: PostgresTraceSource::new(db.pool().clone()),
                barrier: fetch_barrier.clone(),
            }),
            sampler: TraceSampler::new(&eval_ver, "p1bc03-salt", 1500).expect("sampler"),
            evaluator: Arc::new(CategoryJudge {
                calls: judge_calls.clone(),
                category: FailureCategory::CitationGap,
            }),
            proposal_engine: SkillProposalEngine::new(3).expect("engine"),
            synthesizer: Some(Arc::new(ControllableSynthesizer {
                calls: synth_calls.clone(),
                mode: SynthMode::Draft {
                    bullet: bullet.into(),
                    prompt: "Order EBIS gagal validasi, bagaimana panduan SOP?".into(),
                    expected: "Sertakan sitasi SOP aktif.".into(),
                },
                barrier: Some(synth_barrier.clone()),
            })),
            pr_sink: sink.clone(),
            repo: hermes_repo.clone(),
            temporal_memory: Some(temporal_memory.clone()),
            repo_root: repo_dir.clone(),
            evaluator_version: eval_ver.clone(),
            batch_limit: 50,
        };
        let pa = mk_b("Wording A: selalu sebutkan nama berkas dan versi aktif SOP EBIS.");
        let pb =
            mk_b("Wording B: wajib mencantumkan referensi dokumen SOP aktif beserta versinya.");
        let (ra, rb) = tokio::join!(pa.run_once(since, until), pb.run_once(since, until));
        let (run_a, run_b) = (ra.expect("B worker A"), rb.expect("B worker B"));
        assert_eq!(run_a.evaluated_count + run_b.evaluated_count, 3);
        assert_eq!(
            run_a.proposals_created + run_b.proposals_created,
            1,
            "P1B-C03 Scenario B: different LLM wording on identical evidence MUST produce EXACTLY 1 proposal"
        );
        assert!((3..=6).contains(&judge_calls.load(Ordering::SeqCst)));
        assert_eq!(synth_calls.load(Ordering::SeqCst), 2);
        assert_eq!(count_findings(eval_ver).await, 3);
        assert_eq!(count_proposals().await - props_before, 1);
        assert_eq!(sink.proposal_attempts.load(Ordering::SeqCst), 1);
        assert_eq!(sink.successful_sink_submissions.load(Ordering::SeqCst), 1);
        assert!(count_mem_episodes().await > mem_before);
        // Non-overwrite check: persisted content hash MUST match the sole winner's submitted content
        let submitted = sink.submitted.lock().await;
        assert_eq!(submitted.len(), 1);
        let (branch, content) = &submitted[0];
        let persisted_sha: String = sqlx::query(
            "SELECT proposed_content_sha256 FROM skill_proposals WHERE branch_name = $1",
        )
        .bind(branch)
        .fetch_one(db.pool())
        .await
        .expect("fetch B sha")
        .try_get("proposed_content_sha256")
        .expect("sha");
        assert_eq!(persisted_sha, sha256_bytes(content.as_bytes()));
    }

    // --- SCENARIO C: Identical evidence + deterministic fallback vs successful LLM synthesis ---
    {
        let (_tmp, repo_dir, _uid, _base, since, until, _after_mid, eval_ver) =
            setup_midnight_case(3, "EBIS").await;
        let props_before = count_proposals().await;
        let mem_before = count_mem_episodes().await;
        let judge_calls = Arc::new(AtomicUsize::new(0));
        let synth_calls = Arc::new(AtomicUsize::new(0));
        let sink = Arc::new(RecordingExactBranchSink {
            proposal_attempts: AtomicUsize::new(0),
            successful_sink_submissions: AtomicUsize::new(0),
            submitted: Mutex::new(Vec::new()),
        });
        let fetch_barrier = Arc::new(Barrier::new(2));
        let synth_barrier = Arc::new(Barrier::new(2));
        let mk_c = |mode: SynthMode| HermesPipeline {
            source: Arc::new(BarrierSource {
                inner: PostgresTraceSource::new(db.pool().clone()),
                barrier: fetch_barrier.clone(),
            }),
            sampler: TraceSampler::new(&eval_ver, "p1bc03-salt", 1500).expect("sampler"),
            evaluator: Arc::new(CategoryJudge {
                calls: judge_calls.clone(),
                category: FailureCategory::CitationGap,
            }),
            proposal_engine: SkillProposalEngine::new(3).expect("engine"),
            synthesizer: Some(Arc::new(ControllableSynthesizer {
                calls: synth_calls.clone(),
                mode,
                barrier: Some(synth_barrier.clone()),
            })),
            pr_sink: sink.clone(),
            repo: hermes_repo.clone(),
            temporal_memory: Some(temporal_memory.clone()),
            repo_root: repo_dir.clone(),
            evaluator_version: eval_ver.clone(),
            batch_limit: 50,
        };
        let pa = mk_c(SynthMode::Fail);
        let pb = mk_c(SynthMode::Draft {
            bullet: "LLM synthesis wording: cantumkan dokumen SOP aktif saat memberi rekomendasi."
                .into(),
            prompt: "Kasus EBIS tanpa sitasi SOP, bagaimana respons benar?".into(),
            expected: "Sertakan sitasi dokumen SOP aktif.".into(),
        });
        let (ra, rb) = tokio::join!(pa.run_once(since, until), pb.run_once(since, until));
        let (run_a, run_b) = (ra.expect("C worker A"), rb.expect("C worker B"));
        assert_eq!(run_a.evaluated_count + run_b.evaluated_count, 3);
        assert_eq!(
            run_a.proposals_created + run_b.proposals_created,
            1,
            "P1B-C03 Scenario C: deterministic fallback vs LLM synthesis on identical evidence MUST produce EXACTLY 1 proposal"
        );
        assert!((3..=6).contains(&judge_calls.load(Ordering::SeqCst)));
        assert_eq!(synth_calls.load(Ordering::SeqCst), 2);
        assert_eq!(count_findings(eval_ver).await, 3);
        assert_eq!(count_proposals().await - props_before, 1);
        assert_eq!(sink.proposal_attempts.load(Ordering::SeqCst), 1);
        assert_eq!(sink.successful_sink_submissions.load(Ordering::SeqCst), 1);
        assert!(count_mem_episodes().await > mem_before);
        // Non-overwrite check: persisted content hash MUST match the sole winner's submitted content
        let submitted = sink.submitted.lock().await;
        assert_eq!(submitted.len(), 1);
        let (branch, content) = &submitted[0];
        let persisted_sha: String = sqlx::query(
            "SELECT proposed_content_sha256 FROM skill_proposals WHERE branch_name = $1",
        )
        .bind(branch)
        .fetch_one(db.pool())
        .await
        .expect("fetch C sha")
        .try_get("proposed_content_sha256")
        .expect("sha");
        assert_eq!(persisted_sha, sha256_bytes(content.as_bytes()));
    }

    // --- SCENARIOS D, E, F, I ---
    {
        let (_tmp, repo_dir, user_id, base_ts, since, until_before_mid, until_after_mid, eval_ver) =
            setup_midnight_case(4, "EBIS").await;
        let props_before = count_proposals().await;
        let judge_calls = Arc::new(AtomicUsize::new(0));
        let synth_calls = Arc::new(AtomicUsize::new(0));
        let sink = Arc::new(RecordingExactBranchSink {
            proposal_attempts: AtomicUsize::new(0),
            successful_sink_submissions: AtomicUsize::new(0),
            submitted: Mutex::new(Vec::new()),
        });
        let mk_d = |ver: &str, wording: &str| HermesPipeline {
            source: Arc::new(PostgresTraceSource::new(db.pool().clone())),
            sampler: TraceSampler::new(ver, "p1bc03-salt", 1500).expect("sampler"),
            evaluator: Arc::new(CategoryJudge {
                calls: judge_calls.clone(),
                category: FailureCategory::CitationGap,
            }),
            proposal_engine: SkillProposalEngine::new(3).expect("engine"),
            synthesizer: Some(Arc::new(ControllableSynthesizer {
                calls: synth_calls.clone(),
                mode: SynthMode::Draft {
                    bullet: wording.into(),
                    prompt: "Kasus EBIS rolling window, bagaimana langkah SOP?".into(),
                    expected: "Sertakan sitasi SOP aktif.".into(),
                },
                barrier: None,
            })),
            pr_sink: sink.clone(),
            repo: hermes_repo.clone(),
            temporal_memory: Some(temporal_memory.clone()),
            repo_root: repo_dir.clone(),
            evaluator_version: ver.to_string(),
            batch_limit: 50,
        };

        let r1 = mk_d(&eval_ver, "Wording Run 1 sebelum tengah malam UTC.")
            .run_once(since, until_before_mid)
            .await
            .expect("D run 1");
        assert_eq!(r1.evaluated_count, 3);
        assert_eq!(r1.proposals_created, 1);
        assert_eq!(judge_calls.load(Ordering::SeqCst), 3);
        assert_eq!(synth_calls.load(Ordering::SeqCst), 1);
        assert_eq!(count_proposals().await - props_before, 1);
        assert_eq!(sink.proposal_attempts.load(Ordering::SeqCst), 1);
        assert_eq!(sink.successful_sink_submissions.load(Ordering::SeqCst), 1);

        // Scenario D: Rolling window crosses UTC midnight -> 0 new proposals & 0 synth calls
        let mem_after_r1 = count_mem_episodes().await;
        let r_mid = mk_d(&eval_ver, "Wording Run 2 setelah tengah malam UTC.")
            .run_once(since, until_after_mid)
            .await
            .expect("D midnight run");
        assert_eq!(r_mid.evaluated_count, 0);
        assert_eq!(
            r_mid.proposals_created, 0,
            "P1B-C03 Scenario D: rolling window crossing UTC midnight on identical evidence MUST NOT create duplicate proposal"
        );
        assert_eq!(judge_calls.load(Ordering::SeqCst), 3);
        assert_eq!(
            synth_calls.load(Ordering::SeqCst),
            1,
            "P1B-C03 pre-synthesis duplicate check MUST skip LLM synthesis on already-persisted evidence"
        );
        assert_eq!(count_proposals().await - props_before, 1);
        assert_eq!(sink.proposal_attempts.load(Ordering::SeqCst), 1);
        assert_eq!(sink.successful_sink_submissions.load(Ordering::SeqCst), 1);
        assert_eq!(count_mem_episodes().await, mem_after_r1);

        // Scenario E: Identical subsequent no-op execution
        let r_noop = mk_d(&eval_ver, "Wording Run 3 no-op.")
            .run_once(since, until_before_mid)
            .await
            .expect("E noop");
        assert_eq!(r_noop.evaluated_count, 0);
        assert_eq!(r_noop.proposals_created, 0);
        assert_eq!(judge_calls.load(Ordering::SeqCst), 3);
        assert_eq!(synth_calls.load(Ordering::SeqCst), 1);
        assert_eq!(sink.proposal_attempts.load(Ordering::SeqCst), 1);
        assert_eq!(sink.successful_sink_submissions.load(Ordering::SeqCst), 1);
        assert_eq!(count_proposals().await - props_before, 1);
        assert_eq!(count_mem_episodes().await, mem_after_r1);

        // Scenario I (Part 1): Evaluator version change on identical evidence -> 0 new proposal & 0 synth calls
        let eval_ver_v2 = format!("{eval_ver}-v2");
        let r_v2_same = mk_d(&eval_ver_v2, "Wording v2 pada evidence sama.")
            .run_once(since, until_before_mid)
            .await
            .expect("I1 v2 same evidence");
        assert_eq!(r_v2_same.evaluated_count, 3);
        assert_eq!(
            r_v2_same.proposals_created, 0,
            "P1B-C03 Scenario I: evaluator_version change with identical evidence MUST NOT duplicate proposal"
        );
        assert_eq!(judge_calls.load(Ordering::SeqCst), 6);
        assert_eq!(
            synth_calls.load(Ordering::SeqCst),
            1,
            "P1B-C03 Scenario I: pre-synthesis guard MUST skip LLM synthesis when v2 matches existing evidence"
        );
        assert_eq!(sink.proposal_attempts.load(Ordering::SeqCst), 1);
        assert_eq!(sink.successful_sink_submissions.load(Ordering::SeqCst), 1);
        assert_eq!(count_findings(eval_ver.clone()).await, 3);
        assert_eq!(count_findings(eval_ver_v2.clone()).await, 3);
        assert_eq!(count_proposals().await - props_before, 1);
        let mem_after_i1 = count_mem_episodes().await;
        assert!(mem_after_i1 > mem_after_r1);

        // Scenario F: Incremental genuinely new EBIS failing session -> +1 new proposal
        let s_new = Uuid::new_v4();
        let ts_new = base_ts + chrono::Duration::seconds(90);
        sqlx::query(
            "INSERT INTO triage_sessions
                (session_id, user_id, segment, stage, verdict_kind, turn_count, hops, created_at, updated_at, closed_at)
             VALUES ($1, $2, 'EBIS', 'VERDICT', 'no_sop_match', 1, 0, $3, $3, $3)",
        )
        .bind(s_new)
        .bind(user_id)
        .bind(ts_new)
        .execute(db.pool())
        .await
        .expect("insert incremental EBIS session");
        sqlx::query(
            "INSERT INTO triage_messages (message_id, session_id, turn_index, role, content, is_error, citations, created_at)
             VALUES ($1, $2, 0, 'assistant', 'Gap SOP EBIS incremental', TRUE, NULL, $3)",
        )
        .bind(Uuid::new_v4())
        .bind(s_new)
        .bind(ts_new)
        .execute(db.pool())
        .await
        .expect("insert incremental msg");

        let r_inc = mk_d(&eval_ver, "Wording F untuk 4 sesi bukti baru.")
            .run_once(since, until_before_mid)
            .await
            .expect("F incremental");
        assert_eq!(r_inc.evaluated_count, 1);
        assert_eq!(
            r_inc.proposals_created, 1,
            "P1B-C03 Scenario F: genuinely new evidence MUST produce a new proposal"
        );
        assert_eq!(judge_calls.load(Ordering::SeqCst), 7);
        assert_eq!(synth_calls.load(Ordering::SeqCst), 2);
        assert_eq!(count_proposals().await - props_before, 2);
        assert_eq!(sink.proposal_attempts.load(Ordering::SeqCst), 2);
        assert_eq!(sink.successful_sink_submissions.load(Ordering::SeqCst), 2);
        let mem_after_f = count_mem_episodes().await;
        assert!(mem_after_f > mem_after_i1);

        // Scenario I (Part 2): Evaluator version v2 discovers a 5th genuinely new failing session -> +1 new proposal permitted!
        let s_v2_new = Uuid::new_v4();
        let ts_v2_new = base_ts + chrono::Duration::seconds(120);
        sqlx::query(
            "INSERT INTO triage_sessions
                (session_id, user_id, segment, stage, verdict_kind, turn_count, hops, created_at, updated_at, closed_at)
             VALUES ($1, $2, 'EBIS', 'VERDICT', 'no_sop_match', 1, 0, $3, $3, $3)",
        )
        .bind(s_v2_new)
        .bind(user_id)
        .bind(ts_v2_new)
        .execute(db.pool())
        .await
        .expect("insert v2 new EBIS session");
        sqlx::query(
            "INSERT INTO triage_messages (message_id, session_id, turn_index, role, content, is_error, citations, created_at)
             VALUES ($1, $2, 0, 'assistant', 'Gap SOP EBIS v2 new evidence', TRUE, NULL, $3)",
        )
        .bind(Uuid::new_v4())
        .bind(s_v2_new)
        .bind(ts_v2_new)
        .execute(db.pool())
        .await
        .expect("insert v2 new msg");

        let r_v2_new = mk_d(&eval_ver_v2, "Wording I2 v2 untuk bukti sesi baru.")
            .run_once(since, until_before_mid)
            .await
            .expect("I2 v2 new evidence");
        assert_eq!(r_v2_new.evaluated_count, 2); // s_new + s_v2_new not yet evaluated by v2
        assert_eq!(
            r_v2_new.proposals_created, 1,
            "P1B-C03 Scenario I2: evaluator_version change with genuinely new evidence MUST produce a new proposal"
        );
        assert_eq!(judge_calls.load(Ordering::SeqCst), 9);
        assert_eq!(synth_calls.load(Ordering::SeqCst), 3);
        assert_eq!(count_proposals().await - props_before, 3);
        assert_eq!(sink.proposal_attempts.load(Ordering::SeqCst), 3);
        assert_eq!(sink.successful_sink_submissions.load(Ordering::SeqCst), 3);
        assert!(count_mem_episodes().await > mem_after_f);
    }

    // --- SCENARIO G (Different failure category) & SCENARIO H (Different segment) ---
    {
        let (_tmp_g, repo_dir_g, _uid_g, _base_g, since_g, until_g, _after_g, eval_ver_g) =
            setup_midnight_case(5, "EBIS").await;
        let (_tmp_h, repo_dir_h, _uid_h, _base_h, since_h, until_h, _after_h, eval_ver_h) =
            setup_midnight_case(6, "RETAIL").await;
        let props_before = count_proposals().await;
        let mem_before_gh = count_mem_episodes().await;
        let judge_calls = Arc::new(AtomicUsize::new(0));
        let synth_calls = Arc::new(AtomicUsize::new(0));
        let sink = Arc::new(RecordingExactBranchSink {
            proposal_attempts: AtomicUsize::new(0),
            successful_sink_submissions: AtomicUsize::new(0),
            submitted: Mutex::new(Vec::new()),
        });

        let p_g = HermesPipeline {
            source: Arc::new(PostgresTraceSource::new(db.pool().clone())),
            sampler: TraceSampler::new(&eval_ver_g, "p1bc03-salt", 1500).expect("sampler g"),
            evaluator: Arc::new(CategoryJudge {
                calls: judge_calls.clone(),
                category: FailureCategory::Hallucination,
            }),
            proposal_engine: SkillProposalEngine::new(3).expect("engine"),
            synthesizer: Some(Arc::new(ControllableSynthesizer {
                calls: synth_calls.clone(),
                mode: SynthMode::Draft {
                    bullet: "Hindari mengarang prosedur di luar SOP aktif EBIS.".into(),
                    prompt: "Prosedur tidak ada di SOP EBIS, apa respons yang benar?".into(),
                    expected: "Laporkan NO SOP MATCH.".into(),
                },
                barrier: None,
            })),
            pr_sink: sink.clone(),
            repo: hermes_repo.clone(),
            temporal_memory: Some(temporal_memory.clone()),
            repo_root: repo_dir_g,
            evaluator_version: eval_ver_g,
            batch_limit: 50,
        };
        let r_g = p_g.run_once(since_g, until_g).await.expect("G run");
        assert_eq!(r_g.proposals_created, 1);

        let p_h = HermesPipeline {
            source: Arc::new(PostgresTraceSource::new(db.pool().clone())),
            sampler: TraceSampler::new(&eval_ver_h, "p1bc03-salt", 1500).expect("sampler h"),
            evaluator: Arc::new(CategoryJudge {
                calls: judge_calls.clone(),
                category: FailureCategory::CitationGap,
            }),
            proposal_engine: SkillProposalEngine::new(3).expect("engine"),
            synthesizer: Some(Arc::new(ControllableSynthesizer {
                calls: synth_calls.clone(),
                mode: SynthMode::Draft {
                    bullet: "Sertakan sitasi SOP RETAIL aktif pada setiap jawaban teknis.".into(),
                    prompt: "Gangguan RETAIL membutuhkan panduan SOP, dokumen apa yang dirujuk?"
                        .into(),
                    expected: "Sertakan dokumen dan versi aktif SOP RETAIL.".into(),
                },
                barrier: None,
            })),
            pr_sink: sink.clone(),
            repo: hermes_repo.clone(),
            temporal_memory: Some(temporal_memory.clone()),
            repo_root: repo_dir_h,
            evaluator_version: eval_ver_h,
            batch_limit: 50,
        };
        let r_h = p_h.run_once(since_h, until_h).await.expect("H run");
        assert_eq!(r_h.proposals_created, 1);
        assert_eq!(judge_calls.load(Ordering::SeqCst), 6);
        assert_eq!(count_proposals().await - props_before, 2);
        assert_eq!(synth_calls.load(Ordering::SeqCst), 2);
        assert_eq!(sink.proposal_attempts.load(Ordering::SeqCst), 2);
        assert_eq!(sink.successful_sink_submissions.load(Ordering::SeqCst), 2);
        assert!(count_mem_episodes().await > mem_before_gh);
    }
}

#[test]
fn h7_hermes_build_judge_evidence_supports_old_and_new_jsonb_and_records_truncation() {
    use hermes_eval::source::build_judge_evidence_from_citations;
    use sop_core::{EvidenceStage, EvidenceTruncationReason};

    // Old legacy JSONB array without chunk_id / visible_evidence_sha256 / truncated
    let legacy = serde_json::json!([
        {
            "doc_id": "ebis-legacy-01",
            "source_filename": "legacy.docx",
            "doc_version": 1,
            "section_heading": "Prosedur Lama",
            "content_sha256": "a".repeat(64)
        }
    ]);
    let legacy_recs = build_judge_evidence_from_citations(&legacy, "Ringkasan singkat.", 100);
    assert_eq!(legacy_recs.len(), 1);
    assert_eq!(legacy_recs[0].stage, EvidenceStage::JudgeEvidence);
    assert_eq!(legacy_recs[0].doc_id, "ebis-legacy-01");
    assert!(!legacy_recs[0].truncated);
    assert!(legacy_recs[0].visible_evidence_sha256.is_some());

    // New JSONB object with chunk_id & long multibyte excerpt -> records Unicode scalar truncation
    let modern = serde_json::json!({
        "status": "matched",
        "hits": [{
            "doc_id": "ebis-modern-02",
            "chunk_id": "ebis-modern-02:v2:1",
            "source_filename": "modern.md",
            "doc_version": 2,
            "section_heading": "Handover 🔐",
            "content_sha256": "b".repeat(64),
            "truncated": false
        }]
    });
    let long_excerpt = "🔐".repeat(25);
    let modern_recs = build_judge_evidence_from_citations(&modern, &long_excerpt, 10);
    assert_eq!(modern_recs.len(), 1);
    assert_eq!(modern_recs[0].chunk_id, "ebis-modern-02:v2:1");
    assert!(modern_recs[0].truncated);
    assert_eq!(
        modern_recs[0].truncation_reason,
        Some(EvidenceTruncationReason::HermesExcerptCap)
    );
    assert_eq!(
        modern_recs[0]
            .visible_span
            .map(|s| (s.end_char, s.total_chars)),
        Some((10, 25))
    );

    // H7: All 6 TurnEvidenceTrail stages populated + verifier early-exit (`verifier_evidence = []`).
    let nz1 = std::num::NonZeroU32::new(1).expect("nz");
    let mk = |stage| sop_core::EvidenceRecord {
        stage,
        doc_id: "ebis-modern-02".to_string(),
        doc_version: nz1,
        chunk_id: "ebis-modern-02:v1:0".to_string(),
        content_sha256: "b".repeat(64),
        source_filename: "modern.md".to_string(),
        section_heading: "Handover".to_string(),
        source_span: None,
        visible_span: modern_recs[0].visible_span,
        visible_evidence_sha256: modern_recs[0].visible_evidence_sha256.clone(),
        truncated: false,
        truncation_reason: None,
        exclusion_reason: None,
    };
    let full_trail = sop_core::TurnEvidenceTrail {
        retrieved_chunks: vec![mk(EvidenceStage::RetrievedChunks)],
        selected_chunks: vec![mk(EvidenceStage::SelectedChunks)],
        prompt_included_chunks: vec![mk(EvidenceStage::PromptIncludedChunks)],
        verifier_evidence: vec![mk(EvidenceStage::VerifierEvidence)],
        final_citations: vec![mk(EvidenceStage::FinalCitations)],
        judge_evidence: modern_recs.clone(),
    };
    let summary = full_trail.redacted_summary();
    assert_eq!(summary.retrieved_count, 1);
    assert_eq!(summary.selected_count, 1);
    assert_eq!(summary.prompt_included_count, 1);
    assert_eq!(summary.verifier_count, 1);
    assert_eq!(summary.final_citations_count, 1);
    assert_eq!(summary.judge_evidence_count, 1);
    assert!(summary.generator_verifier_parity);

    // Verifier early-exit path: verifier_evidence MUST stay empty (not reconstructed!).
    let early_exit_trail = sop_core::TurnEvidenceTrail {
        prompt_included_chunks: vec![mk(EvidenceStage::PromptIncludedChunks)],
        verifier_evidence: vec![],
        judge_evidence: modern_recs,
        ..Default::default()
    };
    assert_eq!(early_exit_trail.verifier_evidence.len(), 0);
    assert!(!early_exit_trail.has_generator_verifier_parity());
}

// ---------------------------------------------------------------------------
// Phase 6 F6.3 / H7 (D5) + A15
// ---------------------------------------------------------------------------

fn f6_xml_decode(raw: &str) -> String {
    raw.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
}

fn f6_extract_user_content(body_text: &str) -> String {
    let value: serde_json::Value = serde_json::from_str(body_text).expect("request json");
    value["messages"][1]["content"]
        .as_str()
        .expect("user content")
        .to_string()
}

fn f6_extract_transcript_excerpt(user_content: &str) -> String {
    let start_tag = "<transcript_excerpt>";
    let end_tag = "</transcript_excerpt>";
    let start = user_content
        .rfind(start_tag)
        .expect("transcript_excerpt open tag")
        + start_tag.len();
    let end = user_content[start..]
        .find(end_tag)
        .expect("transcript_excerpt close tag")
        + start;
    f6_xml_decode(&user_content[start..end])
}

#[tokio::test]
async fn f6_h7_trace_candidate_retains_judge_evidence_matching_exact_evaluated_excerpt_hash() {
    use hermes_eval::evaluator::JevScoreEvaluator;
    use hermes_eval::source::postgres::{
        build_bounded_excerpt_and_judge_evidence, MAX_HERMES_EXCERPT_CHARS,
    };
    use sop_core::{sha256_text, EvidenceExclusionReason, EvidenceStage, EvidenceTruncationReason};
    use triage_engine::{JevClient, JevConfig};

    let citations = json!([
        {
            "doc_id": "sop-ebis-1",
            "chunk_id": "sop-ebis-1:v2:0",
            "source_filename": "SOP_EBIS_1.docx",
            "doc_version": 2,
            "section_heading": "Prosedur <A> & B",
            "content_sha256": "a".repeat(64),
            "visible_evidence_sha256": "b".repeat(64),
            "truncated": false
        },
        {
            "doc_id": "sop-retail-2",
            "chunk_id": "sop-retail-2:v7:1",
            "source_filename": "SOP_RETAIL_2.docx",
            "doc_version": 7,
            "section_heading": "Langkah 2",
            "content_sha256": "c".repeat(64),
            "visible_evidence_sha256": "d".repeat(64),
            "truncated": true
        }
    ]);
    let long_messages =
        "user: halo 🔐 <script>&amp;</script> langkah verifikasi gateway\n".repeat(60);
    assert!(long_messages.chars().count() > 2_400);
    let digest = json!({"summary": "Order Stuck EAI <digest> & ringkasan 🔐"}).to_string();
    let (excerpt, judge_evidence) =
        build_bounded_excerpt_and_judge_evidence(&long_messages, Some(&digest), &citations);
    assert!(
        excerpt.chars().count() <= MAX_HERMES_EXCERPT_CHARS,
        "bounded excerpt must stay <= {MAX_HERMES_EXCERPT_CHARS} scalar chars"
    );
    assert!(excerpt.contains("[CITED_SOP_CONTEXT]"));
    assert!(excerpt.contains("sop-ebis-1"));
    assert!(excerpt.contains("sop-retail-2"));
    assert_eq!(judge_evidence.len(), 2);
    let excerpt_sha = sha256_text(&excerpt);
    for record in &judge_evidence {
        assert_eq!(record.stage, EvidenceStage::JudgeEvidence);
        assert!(record.exclusion_reason.is_none());
        assert_eq!(
            record.visible_evidence_sha256.as_deref(),
            Some(excerpt_sha.as_str())
        );
        let span = record.visible_span.expect("visible span");
        assert_eq!(span.end_char, excerpt.chars().count());
        assert_eq!(span.total_chars, excerpt.chars().count());
    }
    assert!(!judge_evidence[0].truncated);
    assert!(
        judge_evidence[1].truncated,
        "hit truncated flag is preserved"
    );
    assert_eq!(
        judge_evidence[1].truncation_reason,
        Some(EvidenceTruncationReason::HermesExcerptCap)
    );

    // Overflow: long references beyond the reserved 800-char block are explicitly excluded.
    let long_ref_citations: Vec<serde_json::Value> = (0..8)
        .map(|idx| {
            json!({
                "doc_id": format!("sop-overflow-{idx}"),
                "chunk_id": format!("sop-overflow-{idx}:v1:0"),
                "source_filename": format!("SOP_Overflow_{idx}.docx"),
                "doc_version": 1,
                "section_heading": "Section panjang untuk menguji batas blok referensi",
                "content_sha256": "e".repeat(64),
                "visible_evidence_sha256": "f".repeat(64),
                "truncated": false
            })
        })
        .collect();
    let (overflow_excerpt, overflow_evidence) = build_bounded_excerpt_and_judge_evidence(
        "user: pendek",
        None,
        &serde_json::Value::Array(long_ref_citations),
    );
    assert!(overflow_excerpt.chars().count() <= MAX_HERMES_EXCERPT_CHARS);
    assert!(overflow_evidence.iter().any(|record| {
        record.exclusion_reason == Some(EvidenceExclusionReason::BudgetExceeded)
            && record.visible_span.is_none()
            && record.visible_evidence_sha256.is_none()
            && record.truncated
            && record.truncation_reason == Some(EvidenceTruncationReason::HermesExcerptCap)
    }));
    assert!(overflow_evidence
        .iter()
        .any(|record| record.exclusion_reason.is_none()));
    let overflow_sha = sha256_text(&overflow_excerpt);
    for record in overflow_evidence
        .iter()
        .filter(|record| record.exclusion_reason.is_none())
    {
        assert_eq!(
            record.visible_evidence_sha256.as_deref(),
            Some(overflow_sha.as_str())
        );
    }

    // Zero hits: judge_evidence is empty while the excerpt is still bounded/scrubbed.
    let (empty_excerpt, empty_evidence) =
        build_bounded_excerpt_and_judge_evidence(&long_messages, None, &json!([]));
    assert!(empty_evidence.is_empty());
    assert!(empty_excerpt.chars().count() <= MAX_HERMES_EXCERPT_CHARS);
    assert!(!empty_excerpt.contains("[CITED_SOP_CONTEXT]"));

    // LocalJudgeEvaluator evaluates the exact same logical text (hash matches post-XML decode).
    let judge_server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "choices": [{
                "message": {
                    "content": "{\"faithfulness_score\": 0.91, \"discipline_ok\": true, \"advisory_only_ok\": true, \"failure_category\": null, \"reason\": \"grounded\"}"
                }
            }]
        })))
        .mount(&judge_server)
        .await;
    let evaluator = LocalJudgeEvaluator::new(LocalJudgeConfig {
        base_url: judge_server.uri(),
        model: "local-judge".to_string(),
        api_key: None,
        http: OutboundClientConfig::default(),
    })
    .expect("evaluator");
    let candidate = TraceCandidate {
        session_id: Uuid::new_v4(),
        segment: SopSegment::Ebis,
        had_error: false,
        had_gap: false,
        had_refusal: false,
        had_post_confirm_correction: false,
        message_count: 6,
        transcript_excerpt: excerpt.clone(),
        judge_evidence: judge_evidence.clone(),
        created_at: Utc::now(),
    };
    let verdict = evaluator.evaluate(&candidate).await.expect("evaluate");
    assert!(verdict.excerpt_evaluated);
    assert_eq!(verdict.included_evidence_count, 2);
    assert_eq!(verdict.excluded_evidence_count, 0);
    assert_eq!(
        verdict.visible_evidence_sha256_prefix.as_deref(),
        Some(&excerpt_sha[..12])
    );
    let requests = judge_server.received_requests().await.expect("requests");
    let body_text = String::from_utf8_lossy(&requests[0].body).to_string();
    assert!(
        body_text.contains("&lt;script&gt;"),
        "raw XML must be escaped in the request body"
    );
    let decoded = f6_extract_transcript_excerpt(&f6_extract_user_content(&body_text));
    let decoded_sha = sha256_text(&decoded);
    assert_eq!(
        decoded_sha, excerpt_sha,
        "decoded <transcript_excerpt> must hash to judge_evidence visible_evidence_sha256"
    );
    for record in &judge_evidence {
        assert_eq!(
            record.visible_evidence_sha256.as_deref(),
            Some(decoded_sha.as_str())
        );
    }

    // Jev E1 non-attribution: RedactedEvalSummary path never attributes local excerpt/evidence.
    let jev_server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/systemone"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "faithfulness_score": 0.88,
            "discipline_ok": true,
            "advisory_only_ok": true,
            "reason": "jev ok"
        })))
        .mount(&jev_server)
        .await;
    let jev_client = JevClient::new(
        JevConfig::new(jev_server.uri(), "test-key", true),
        &OutboundClientConfig::default(),
    )
    .expect("jev client");
    let jev_eval = JevScoreEvaluator::new(Some(jev_client), evaluator);
    let jev_verdict = jev_eval.evaluate(&candidate).await.expect("jev verdict");
    assert_eq!(jev_verdict.judge_provider, "jev_e1");
    assert!(!jev_verdict.judge_fallback);
    assert!(!jev_verdict.excerpt_evaluated);
    assert_eq!(jev_verdict.included_evidence_count, 0);
    assert_eq!(jev_verdict.excluded_evidence_count, 0);
    assert!(jev_verdict.visible_evidence_sha256_prefix.is_none());
    let jev_requests = jev_server.received_requests().await.expect("jev requests");
    let jev_body = String::from_utf8_lossy(&jev_requests[0].body).to_string();
    assert!(!jev_body.contains("transcript_excerpt"));
    assert!(!jev_body.contains("halo 🔐"));
}

#[tokio::test]
async fn f6_r6_a15_local_judge_xml_excerpt_preserves_exact_edge_whitespace_hash() {
    use hermes_eval::source::postgres::MAX_HERMES_EXCERPT_CHARS;
    use sop_core::{sha256_text, visible_slice_and_hash};

    let judge_server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "choices": [{
                "message": {
                    "content": "{\"faithfulness_score\": 0.9, \"discipline_ok\": true, \"advisory_only_ok\": true, \"failure_category\": null, \"reason\": \"ok\"}"
                }
            }]
        })))
        .mount(&judge_server)
        .await;
    let evaluator = LocalJudgeEvaluator::new(LocalJudgeConfig {
        base_url: judge_server.uri(),
        model: "local-judge".to_string(),
        api_key: None,
        http: OutboundClientConfig::default(),
    })
    .expect("evaluator");

    let edge_excerpt = "\n  leading <tag> & edge trailing \t\n";
    let long_excerpt = "🔐".repeat(2_100);
    for source in [edge_excerpt, long_excerpt.as_str()] {
        let expected = visible_slice_and_hash(source, MAX_HERMES_EXCERPT_CHARS);
        let candidate = TraceCandidate {
            session_id: Uuid::new_v4(),
            segment: SopSegment::Ebis,
            had_error: false,
            had_gap: false,
            had_refusal: false,
            had_post_confirm_correction: false,
            message_count: 1,
            transcript_excerpt: source.to_string(),
            judge_evidence: Vec::new(),
            created_at: Utc::now(),
        };
        let verdict = evaluator.evaluate(&candidate).await.expect("evaluate");
        assert_eq!(
            verdict.visible_evidence_sha256_prefix.as_deref(),
            Some(&expected.visible_evidence_sha256[..12])
        );
        let requests = judge_server.received_requests().await.expect("requests");
        let body_text = String::from_utf8_lossy(&requests[requests.len() - 1].body).to_string();
        let content = f6_extract_user_content(&body_text);
        assert!(content.contains("<transcript_excerpt>"));
        let decoded = f6_extract_transcript_excerpt(&content);
        assert_eq!(
            decoded, expected.visible_text,
            "A15: decoded excerpt must equal the exact logical text (no extra LF wrapper, edge whitespace preserved)"
        );
        assert_eq!(sha256_text(&decoded), expected.visible_evidence_sha256);
    }
}
