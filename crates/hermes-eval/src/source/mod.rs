//! Trace source abstraction for Loop 2 (`PostgresTraceSource` default offline +
//! `LangfuseTraceSource` optional self-hosted).

pub mod langfuse;
pub mod postgres;

use chrono::{DateTime, Utc};
use triage_engine::TriageError;
use uuid::Uuid;

use crate::sampler::TraceCandidate;

pub use langfuse::{LangfuseSourceConfig, LangfuseTraceSource, MAX_LANGFUSE_RESPONSE_BYTES};
pub use postgres::{build_judge_evidence_from_citations, PostgresTraceSource};

#[async_trait::async_trait]
pub trait TraceSource: Send + Sync {
    fn kind(&self) -> &'static str;

    async fn fetch_candidates(
        &self,
        since: DateTime<Utc>,
        until: DateTime<Utc>,
        limit: usize,
    ) -> Result<Vec<TraceCandidate>, TriageError>;

    /// Rehydrate already sampled sessions independently of the current window.
    async fn fetch_candidates_by_ids(
        &self,
        ids: &[Uuid],
    ) -> Result<Vec<TraceCandidate>, TriageError>;
}

/// Offline in-memory trace source for deterministic unit & pipeline tests.
#[derive(Debug, Default, Clone)]
pub struct StaticTraceSource {
    pub candidates: Vec<TraceCandidate>,
}

#[async_trait::async_trait]
impl TraceSource for StaticTraceSource {
    fn kind(&self) -> &'static str {
        "postgres"
    }

    async fn fetch_candidates(
        &self,
        _since: DateTime<Utc>,
        _until: DateTime<Utc>,
        limit: usize,
    ) -> Result<Vec<TraceCandidate>, TriageError> {
        Ok(self.candidates.iter().take(limit).cloned().collect())
    }

    async fn fetch_candidates_by_ids(
        &self,
        ids: &[Uuid],
    ) -> Result<Vec<TraceCandidate>, TriageError> {
        Ok(self
            .candidates
            .iter()
            .filter(|c| ids.contains(&c.session_id))
            .cloned()
            .collect())
    }
}
