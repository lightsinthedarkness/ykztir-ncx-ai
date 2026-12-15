//! Skill proposal generation, privacy/advisory validation, and zero-auto-merge Git PR sinks
//! (spec §4.4, §2 H2–H5).

pub mod engine;
pub mod git_http;
pub mod git_local;
pub mod synthesizer;

use sop_core::SopSegment;
use triage_engine::TriageError;

pub use engine::{
    contains_forbidden_ip, regression_proposal_path_for_branch, render_regression_case_yaml,
    validate_branch_name, validate_proposed_skill_content, validate_regression_case_yaml,
    ProposalCluster, ProposalIdentity, ProposedSkillChange, SkillProposalEngine,
    MAX_DIFF_SUMMARY_CHARS, MAX_REGRESSION_CASE_BYTES, REGRESSION_PROPOSAL_DIR,
};
pub use git_http::{HttpGitPrConfig, HttpGitPrSink, MAX_GIT_PR_RESPONSE_BYTES};
pub use git_local::LocalBranchPrSink;
pub use synthesizer::{
    parse_synthesized_draft_json, validate_synthesized_draft, LlmSkillSynthesizer,
    LocalSynthesizerConfig, SkillProposalSynthesizer, SkillSynthesisRequest, SynthesizedSkillDraft,
    MAX_SYNTHESIS_RESPONSE_BYTES,
};

#[derive(Debug, Clone, Copy)]
pub struct ProposalSubmission<'a> {
    pub segment: SopSegment,
    pub target_path: &'a str,
    pub branch_name: &'a str,
    pub title: &'a str,
    pub diff_summary: &'a str,
    pub proposed_content: &'a str,
    pub regression_case_yaml: Option<&'a str>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrSubmission {
    pub branch_name: String,
    pub pr_url: Option<String>,
    pub commit_sha: Option<String>,
    pub regression_case_path: Option<String>,
}

/// Sink for proposing a single `skills/<segment>.md` change (plus an optional anonymized
/// golden regression case under `evals/golden_dataset/proposals/`) without ever merging to `main`.
#[async_trait::async_trait]
pub trait GitPrSink: Send + Sync {
    async fn submit_proposal(
        &self,
        proposal: &ProposalSubmission<'_>,
    ) -> Result<PrSubmission, TriageError>;
}
