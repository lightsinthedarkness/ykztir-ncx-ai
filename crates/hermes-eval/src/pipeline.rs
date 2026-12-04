//! End-to-end Loop 2 Hermes evaluation cycle orchestrator (spec §4, §7).

use std::fs;
use std::path::PathBuf;
use std::sync::Arc;

use chrono::{DateTime, Utc};
use triage_engine::{
    skill_target_path_for_segment, EvalFindingRecord, EvalRunRecord, EvalRunStatus,
    HermesRepository, SampleBucket, SkillProposalRecord, SkillProposalStatus, TriageError,
};
use uuid::Uuid;

use crate::evaluator::TraceEvaluator;
use crate::proposal::{GitPrSink, SkillProposalEngine};
use crate::sampler::TraceSampler;
use crate::source::TraceSource;

pub struct HermesPipeline {
    pub source: Arc<dyn TraceSource>,
    pub sampler: TraceSampler,
    pub evaluator: Arc<dyn TraceEvaluator>,
    pub proposal_engine: SkillProposalEngine,
    pub pr_sink: Arc<dyn GitPrSink>,
    pub repo: Arc<dyn HermesRepository>,
    pub repo_root: PathBuf,
    pub evaluator_version: String,
    pub batch_limit: usize,
}

impl HermesPipeline {
    /// Executes one full Loop 2 cycle: fetch -> sample -> judge -> cluster -> draft PR -> persist.
    /// Per-trace judge failures increment `unmeasured_count` without aborting the cycle (spec §7).
    pub async fn run_once(
        &self,
        since: DateTime<Utc>,
        until: DateTime<Utc>,
    ) -> Result<EvalRunRecord, TriageError> {
        let run_id = Uuid::new_v4();
        let started_at = Utc::now();
        let mut run = EvalRunRecord {
            run_id,
            evaluator_version: self.evaluator_version.clone(),
            source_kind: self.source.kind().to_string(),
            sampled_fail_count: 0,
            sampled_pass_count: 0,
            evaluated_count: 0,
            unmeasured_count: 0,
            proposals_created: 0,
            status: EvalRunStatus::Running,
            started_at,
            finished_at: None,
        };
        self.repo.create_run(run.clone()).await?;

        let candidates = match self
            .source
            .fetch_candidates(since, until, self.batch_limit)
            .await
        {
            Ok(items) => items,
            Err(err) => {
                run.status = EvalRunStatus::Failed;
                run.finished_at = Some(Utc::now());
                let _ = self.repo.finish_run(run).await;
                return Err(err);
            }
        };

        let sampled = self.sampler.select(candidates, self.repo.as_ref()).await?;
        let mut findings = Vec::with_capacity(sampled.len());

        for item in sampled {
            match item.bucket {
                SampleBucket::Fail => run.sampled_fail_count += 1,
                SampleBucket::Pass => run.sampled_pass_count += 1,
            }
            match self.evaluator.evaluate(&item.candidate).await {
                Ok(verdict) => {
                    if verdict.faithfulness_score.is_none() {
                        run.unmeasured_count += 1;
                    } else {
                        run.evaluated_count += 1;
                    }
                    let record = EvalFindingRecord {
                        finding_id: Uuid::new_v4(),
                        run_id,
                        session_id: item.candidate.session_id,
                        evaluator_version: self.evaluator_version.clone(),
                        segment: item.candidate.segment,
                        sample_bucket: item.bucket,
                        judge_provider: verdict.judge_provider,
                        judge_fallback: verdict.judge_fallback,
                        faithfulness_score: verdict.faithfulness_score,
                        discipline_ok: verdict.discipline_ok,
                        advisory_only_ok: verdict.advisory_only_ok,
                        failure_category: verdict.failure_category,
                        reason: verdict.reason,
                        created_at: Utc::now(),
                    };
                    if self.repo.insert_finding(record.clone()).await? {
                        findings.push(record);
                    }
                }
                Err(err) => {
                    tracing::warn!(
                        session_id = %item.candidate.session_id,
                        error = %err,
                        "per-trace evaluation failed; counting as unmeasured"
                    );
                    run.unmeasured_count += 1;
                }
            }
        }

        let clusters = self.proposal_engine.cluster_failures(&findings);
        for cluster in clusters {
            let target_rel = skill_target_path_for_segment(cluster.segment);
            let existing_path = self.repo_root.join(target_rel);
            let existing_md = match fs::read_to_string(&existing_path) {
                Ok(text) => text,
                Err(err) => {
                    tracing::warn!(
                        target = target_rel,
                        error = %err,
                        "skipping proposal because base skill file could not be read"
                    );
                    continue;
                }
            };
            let change = match self.proposal_engine.build_proposal(
                &cluster,
                &existing_md,
                Utc::now(),
            ) {
                Ok(c) => c,
                Err(err) => {
                    tracing::warn!(target = target_rel, error = %err, "proposal rejected by guard");
                    continue;
                }
            };
            match self
                .pr_sink
                .submit_proposal(
                    change.segment,
                    &change.target_path,
                    &change.branch_name,
                    &change.title,
                    &change.diff_summary,
                    &change.proposed_content,
                )
                .await
            {
                Ok(sub) => {
                    let proposal = SkillProposalRecord {
                        proposal_id: Uuid::new_v4(),
                        run_id,
                        segment: change.segment,
                        target_path: change.target_path,
                        branch_name: sub.branch_name,
                        pr_url: sub.pr_url,
                        diff_summary: change.diff_summary,
                        proposed_content_sha256: change.proposed_content_sha256,
                        benchmark_passed: false,
                        benchmark_report_sha256: None,
                        status: SkillProposalStatus::PendingBenchmark,
                        reviewed_by: None,
                        review_note: None,
                        reviewed_at: None,
                        created_at: Utc::now(),
                    };
                    self.repo.create_proposal(proposal).await?;
                    run.proposals_created += 1;
                }
                Err(err) => {
                    tracing::warn!(
                        branch = %change.branch_name,
                        error = %err,
                        "GitPrSink submission failed for cluster"
                    );
                }
            }
        }

        run.status = EvalRunStatus::Completed;
        run.finished_at = Some(Utc::now());
        self.repo.finish_run(run.clone()).await?;
        Ok(run)
    }
}
