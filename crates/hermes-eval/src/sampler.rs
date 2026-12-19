//! Deterministic trace sampler for Loop 2 (spec §4.1):
//! - 100% of fail/anomaly candidates (`had_error || had_gap || had_refusal || had_post_confirm_correction`).
//! - 10-20% (`1000..=2000` bps) of pass candidates via deterministic `sha256(session_id:salt)`.
//! - Deduplicates against `HermesRepository::has_finding(session_id, evaluator_version)`.

use chrono::{DateTime, Utc};
use sha2::{Digest, Sha256};
use sop_core::{EvidenceRecord, SopSegment};
use triage_engine::{HermesRepository, SampleBucket, TriageError, TriageErrorCode};
use uuid::Uuid;

use crate::config::{MAX_PASS_SAMPLE_RATE_BPS, MIN_PASS_SAMPLE_RATE_BPS};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TraceCandidate {
    pub session_id: Uuid,
    pub segment: SopSegment,
    pub had_error: bool,
    pub had_gap: bool,
    pub had_refusal: bool,
    pub had_post_confirm_correction: bool,
    pub message_count: usize,
    pub transcript_excerpt: String,
    /// H7: `EvidenceStage::JudgeEvidence` records derived only from references that
    /// actually made it into the bounded excerpt (truncated ones are explicitly excluded).
    pub judge_evidence: Vec<EvidenceRecord>,
    pub created_at: DateTime<Utc>,
}

impl TraceCandidate {
    pub fn is_fail_bucket(&self) -> bool {
        self.had_error || self.had_gap || self.had_refusal || self.had_post_confirm_correction
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SampledTrace {
    pub candidate: TraceCandidate,
    pub bucket: SampleBucket,
}

#[derive(Debug, Clone)]
pub struct TraceSampler {
    evaluator_version: String,
    salt: String,
    pass_sample_rate_bps: u32,
}

impl TraceSampler {
    pub fn new(
        evaluator_version: impl Into<String>,
        salt: impl Into<String>,
        pass_sample_rate_bps: u32,
    ) -> Result<Self, TriageError> {
        if !(MIN_PASS_SAMPLE_RATE_BPS..=MAX_PASS_SAMPLE_RATE_BPS).contains(&pass_sample_rate_bps) {
            return Err(TriageError::new(
                TriageErrorCode::ConfigInvalid,
                "pass_sample_rate_bps must be within 1000..=2000",
            ));
        }
        Ok(Self {
            evaluator_version: evaluator_version.into(),
            salt: salt.into(),
            pass_sample_rate_bps,
        })
    }

    pub fn should_sample_pass(&self, session_id: Uuid) -> bool {
        let mut hasher = Sha256::new();
        hasher.update(session_id.to_string().as_bytes());
        hasher.update(b":");
        hasher.update(self.salt.as_bytes());
        let digest = hasher.finalize();
        let val = u16::from_be_bytes([digest[0], digest[1]]);
        let scaled = (u32::from(val) * 10_000) / 65_536;
        scaled < self.pass_sample_rate_bps
    }

    pub async fn due_retries(
        &self,
        repo: &triage_engine::SqlxHermesRepository,
        source: &dyn crate::source::TraceSource,
        worker: &str,
        limit: usize,
    ) -> Result<Vec<(SampledTrace, i32)>, TriageError> {
        let due = repo
            .claim_due_null_retry_sessions(
                &self.evaluator_version,
                worker,
                triage_engine::HERMES_JOB_LEASE_SECS,
                Utc::now(),
                limit as i64,
            )
            .await?;
        if due.is_empty() {
            return Ok(Vec::new());
        }
        let ids: Vec<_> = due.iter().map(|item| item.session_id).collect();
        let mut candidates: std::collections::HashMap<_, _> = source
            .fetch_candidates_by_ids(&ids)
            .await?
            .into_iter()
            .map(|c| (c.session_id, c))
            .collect();
        let mut retries = Vec::with_capacity(due.len());
        for item in due {
            if let Some(candidate) = candidates.remove(&item.session_id) {
                retries.push((
                    SampledTrace {
                        candidate,
                        bucket: item.bucket,
                    },
                    item.prior_attempts,
                ));
            } else {
                tracing::warn!(session_id = %item.session_id, source = source.kind(), "due retry trace unavailable");
            }
        }
        Ok(retries)
    }

    pub async fn select<R: HermesRepository + ?Sized>(
        &self,
        candidates: Vec<TraceCandidate>,
        repo: &R,
    ) -> Result<Vec<SampledTrace>, TriageError> {
        let mut out = Vec::new();
        for candidate in candidates {
            if repo
                .has_finding(candidate.session_id, &self.evaluator_version)
                .await?
            {
                continue;
            }
            if candidate.is_fail_bucket() {
                out.push(SampledTrace {
                    candidate,
                    bucket: SampleBucket::Fail,
                });
            } else if self.should_sample_pass(candidate.session_id) {
                out.push(SampledTrace {
                    candidate,
                    bucket: SampleBucket::Pass,
                });
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use triage_engine::{
        EvalFindingRecord, EvalRunRecord, EvalRunStatus, InMemoryHermesRepository,
    };

    fn mk(id: Uuid, fail: bool) -> TraceCandidate {
        TraceCandidate {
            session_id: id,
            segment: SopSegment::Ebis,
            had_error: fail,
            had_gap: false,
            had_refusal: false,
            had_post_confirm_correction: false,
            message_count: 3,
            transcript_excerpt: "user: test".to_string(),
            judge_evidence: Vec::new(),
            created_at: Utc::now(),
        }
    }

    #[tokio::test]
    async fn sampler_takes_all_fails_and_10_to_20_percent_passes_deterministically() {
        assert!(TraceSampler::new("v1", "salt", 500).is_err());
        assert!(TraceSampler::new("v1", "salt", 2500).is_err());

        let sampler = TraceSampler::new("v1", "salt-fixed", 1500).expect("sampler");
        let repo = InMemoryHermesRepository::new();

        let mut candidates = Vec::new();
        for _ in 0..20 {
            candidates.push(mk(Uuid::new_v4(), true));
        }
        for _ in 0..400 {
            candidates.push(mk(Uuid::new_v4(), false));
        }

        let first = sampler
            .select(candidates.clone(), &repo)
            .await
            .expect("select 1");
        let second = sampler.select(candidates, &repo).await.expect("select 2");
        assert_eq!(first, second, "sampling must be 100% deterministic");

        let fails = first
            .iter()
            .filter(|s| s.bucket == SampleBucket::Fail)
            .count();
        let passes = first
            .iter()
            .filter(|s| s.bucket == SampleBucket::Pass)
            .count();
        assert_eq!(fails, 20);
        assert!(
            (35..=90).contains(&passes),
            "expected ~15% of 400 passes (35..=90), got {passes}"
        );
    }

    #[tokio::test]
    async fn sampler_deduplicates_already_evaluated_sessions() {
        let sampler = TraceSampler::new("v1", "salt", 1500).expect("sampler");
        let repo = InMemoryHermesRepository::new();
        let run_id = Uuid::new_v4();
        repo.create_run(EvalRunRecord {
            run_id,
            evaluator_version: "v1".to_string(),
            source_kind: "postgres".to_string(),
            sampled_fail_count: 0,
            sampled_pass_count: 0,
            evaluated_count: 0,
            unmeasured_count: 0,
            proposals_created: 0,
            status: EvalRunStatus::Running,
            started_at: Utc::now(),
            finished_at: None,
        })
        .await
        .expect("run");

        let s1 = Uuid::new_v4();
        let s2 = Uuid::new_v4();
        repo.insert_finding(EvalFindingRecord {
            finding_id: Uuid::new_v4(),
            run_id,
            session_id: s1,
            evaluator_version: "v1".to_string(),
            segment: SopSegment::Ebis,
            sample_bucket: SampleBucket::Fail,
            judge_provider: "local".to_string(),
            judge_fallback: false,
            faithfulness_score: Some(0.9),
            discipline_ok: true,
            advisory_only_ok: true,
            failure_category: None,
            reason: "ok".to_string(),
            created_at: Utc::now(),
        })
        .await
        .expect("insert");

        let selected = sampler
            .select(vec![mk(s1, true), mk(s2, true)], &repo)
            .await
            .expect("select");
        assert_eq!(selected.len(), 1);
        assert_eq!(selected[0].candidate.session_id, s2);
    }
}
