//! `hermes-eval` — Loop 2 Continuous Auto-Evaluation & Skill Evolution Daemon
//! (`F6-hermes-eval-loop`, 100% Pure Rust, Zero Direct DB / Zero Auto-Merge).

pub mod config;
pub mod evaluator;
pub mod pipeline;
pub mod proposal;
pub mod sampler;
pub mod source;

pub use config::{
    HermesConfig, DEFAULT_BATCH_LIMIT, DEFAULT_EVALUATOR_VERSION, DEFAULT_MIN_CLUSTER_SIZE,
    DEFAULT_PASS_SAMPLE_RATE_BPS, MAX_PASS_SAMPLE_RATE_BPS, MIN_INTERVAL_SECS,
    MIN_PASS_SAMPLE_RATE_BPS,
};
pub use evaluator::{
    parse_judge_json, strip_think_blocks, EvalVerdict, JevScoreEvaluator, LocalJudgeConfig,
    LocalJudgeEvaluator, TraceEvaluator, MAX_JUDGE_RESPONSE_BYTES,
};
pub use pipeline::HermesPipeline;
pub use proposal::{
    contains_forbidden_ip, parse_synthesized_draft_json, regression_proposal_path_for_branch,
    render_regression_case_yaml, validate_branch_name, validate_proposed_skill_content,
    validate_regression_case_yaml, validate_synthesized_draft, GitPrSink, HttpGitPrConfig,
    HttpGitPrSink, LlmSkillSynthesizer, LocalBranchPrSink, LocalSynthesizerConfig, PrSubmission,
    ProposalCluster, ProposalIdentity, ProposalSubmission, ProposedSkillChange,
    SkillProposalEngine, SkillProposalSynthesizer, SkillSynthesisRequest, SynthesizedSkillDraft,
    MAX_DIFF_SUMMARY_CHARS, MAX_GIT_PR_RESPONSE_BYTES, MAX_REGRESSION_CASE_BYTES,
    MAX_SYNTHESIS_RESPONSE_BYTES, REGRESSION_PROPOSAL_DIR,
};
pub use sampler::{SampledTrace, TraceCandidate, TraceSampler};
pub use source::{
    LangfuseSourceConfig, LangfuseTraceSource, PostgresTraceSource, StaticTraceSource, TraceSource,
    MAX_LANGFUSE_RESPONSE_BYTES,
};
