//! Skill proposal generation, privacy/advisory validation, and zero-auto-merge Git PR sinks
//! (spec §4.4, §2 H2–H5).

pub mod engine;
pub mod git_http;
pub mod git_local;

use sop_core::SopSegment;
use triage_engine::TriageError;

pub use engine::{
    contains_forbidden_ip, validate_branch_name, validate_proposed_skill_content, ProposalCluster,
    ProposedSkillChange, SkillProposalEngine,
};
pub use git_http::{HttpGitPrConfig, HttpGitPrSink, MAX_GIT_PR_RESPONSE_BYTES};
pub use git_local::LocalBranchPrSink;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrSubmission {
    pub branch_name: String,
    pub pr_url: Option<String>,
    pub commit_sha: Option<String>,
}

/// Sink for proposing a single `skills/<segment>.md` change without ever merging to `main`.
#[async_trait::async_trait]
pub trait GitPrSink: Send + Sync {
    async fn submit_proposal(
        &self,
        segment: SopSegment,
        target_path: &str,
        branch_name: &str,
        title: &str,
        diff_summary: &str,
        proposed_content: &str,
    ) -> Result<PrSubmission, TriageError>;
}
