//! Dual-mode Loop 2 TraceEvaluator (`LocalJudgeEvaluator` default offline +
//! `JevScoreEvaluator` thin wrapper over `triage_engine::jev::JevClient::score`).

pub mod jev_score;
pub mod local_judge;

use triage_engine::{FailureCategory, TriageError};

use crate::sampler::TraceCandidate;

pub use jev_score::JevScoreEvaluator;
pub use local_judge::{
    parse_judge_json, strip_think_blocks, LocalJudgeConfig, LocalJudgeEvaluator,
    MAX_JUDGE_RESPONSE_BYTES,
};

#[derive(Debug, Clone, PartialEq)]
pub struct EvalVerdict {
    pub judge_provider: String,
    pub judge_fallback: bool,
    pub faithfulness_score: Option<f32>,
    pub discipline_ok: bool,
    pub advisory_only_ok: bool,
    pub failure_category: Option<FailureCategory>,
    pub reason: String,
    /// H7 zero-PII judge evidence metadata: number of `judge_evidence` records that
    /// actually entered the evaluated excerpt.
    pub included_evidence_count: usize,
    /// H7 zero-PII judge evidence metadata: number of references excluded from the excerpt.
    pub excluded_evidence_count: usize,
    /// True only when the provider read the local scrubbed transcript excerpt (never Jev E1).
    pub excerpt_evaluated: bool,
    /// First 12 hex chars of the evaluated excerpt's canonical pre-XML-escape SHA-256.
    pub visible_evidence_sha256_prefix: Option<String>,
}

impl EvalVerdict {
    pub fn is_failure(&self) -> bool {
        self.faithfulness_score.is_some_and(|s| s < 0.95)
            || !self.discipline_ok
            || !self.advisory_only_ok
    }
}

#[async_trait::async_trait]
pub trait TraceEvaluator: Send + Sync {
    async fn evaluate(&self, candidate: &TraceCandidate) -> Result<EvalVerdict, TriageError>;
}
