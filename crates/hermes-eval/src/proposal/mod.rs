//! Skill proposal generation, privacy/advisory validation, and zero-auto-merge Git PR sinks
//! (spec §4.4, §2 H2–H5).

pub mod engine;
pub mod git_http;
pub mod git_local;
pub mod synthesizer;

use sop_core::SopSegment;
use triage_engine::db::repositories::hermes::{ProposalClaim, SubmissionOutcome};
use triage_engine::{SqlxHermesRepository, TriageError, TriageErrorCode};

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
    pub proposal_id: uuid::Uuid,
    pub artifact_sha256: &'a str,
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
    /// Embedded sinks finish within the caller's transaction. Both Git adapters
    /// opt into replay using the immutable artifact and the durable job queue.
    async fn reservation_base(&self) -> Result<Option<String>, TriageError> {
        Ok(None)
    }
    async fn deliver(
        &self,
        _repo: &SqlxHermesRepository,
        _claim: &ProposalClaim,
    ) -> Result<SubmissionOutcome, TriageError> {
        Err(TriageError::new(
            TriageErrorCode::ConfigInvalid,
            "sink cannot handle a durable submission",
        ))
    }
    async fn submit_proposal(
        &self,
        proposal: &ProposalSubmission<'_>,
    ) -> Result<PrSubmission, TriageError>;
}

impl<'a> ProposalSubmission<'a> {
    fn from_claim(claim: &'a ProposalClaim) -> Result<Self, TriageError> {
        let p = &claim.proposal;
        let a = claim.artifact.as_ref().ok_or_else(|| {
            TriageError::new(TriageErrorCode::InvalidArgument, "missing artifact")
        })?;
        Ok(Self {
            proposal_id: p.proposal_id,
            artifact_sha256: &a.artifact_sha256,
            segment: p.segment,
            target_path: &p.target_path,
            branch_name: &p.branch_name,
            title: &a.pr_title,
            diff_summary: &p.diff_summary,
            proposed_content: &a.proposed_content,
            regression_case_yaml: a.regression_case_yaml.as_deref(),
        })
    }
    fn markers(&self) -> String {
        format!(
            "Hermes-Proposal-Id: {}\nHermes-Artifact-Sha256: {}",
            self.proposal_id, self.artifact_sha256
        )
    }
}

#[cfg(test)]
fn fixture_claim(base: String) -> ProposalClaim {
    use triage_engine::{
        db::repositories::hermes::ProposalArtifact, SkillProposalRecord, SkillProposalStatus,
    };
    let content = "---\nsegment: EBIS\nversion: 2\nupdated_at: 2026-12-04\n---\n# EBIS\nUpdated.\n";
    let title = "chore(skills): tighten EBIS playbook for citation_gap (v2)";
    let artifact = ProposalArtifact::new(content.into(), title.into(), base, None).unwrap();
    let proposal = SkillProposalRecord {
        proposal_id: uuid::Uuid::new_v4(),
        run_id: uuid::Uuid::new_v4(),
        segment: SopSegment::Ebis,
        target_path: "skills/ebis.md".into(),
        branch_name: "hermes/skill-ebis-20261204-deadbeef".into(),
        pr_url: None,
        diff_summary: "Cluster citation_gap (3 findings, deterministic) on skills/ebis.md: fixture"
            .into(),
        proposed_content_sha256: artifact.target_content_sha256.clone(),
        benchmark_passed: false,
        benchmark_report_sha256: None,
        status: SkillProposalStatus::PendingBenchmark,
        reviewed_by: None,
        review_note: None,
        reviewed_at: None,
        created_at: chrono::Utc::now(),
    };
    ProposalClaim {
        proposal,
        artifact: Some(artifact),
        creation: None,
        owner: "fixture".into(),
        attempt: 1,
        last_error: None,
    }
}
