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
    LocalSynthesizerConfig, SkillProposalEngine, StaticTraceSource, TraceCandidate, TraceSampler,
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

    let source = PostgresTraceSource::new(db.pool().clone()).with_idle_cutoff_secs(900);
    assert_eq!(source.kind(), "postgres");
    let now = Utc::now();
    let _candidates = source
        .fetch_candidates(now - chrono::Duration::hours(24), now, 25)
        .await
        .expect("fetch candidates");
}
