//! End-to-end Loop 2 Hermes evaluation cycle orchestrator (spec §4, §7).

use std::fs;
use std::path::PathBuf;
use std::sync::Arc;

use chrono::{DateTime, Utc};
use triage_engine::memory::{
    EvalProposalProvenance, EvalProvenanceSyncInput, TemporalMemoryService,
};
use triage_engine::{
    skill_target_path_for_segment, EvalFindingRecord, EvalRunRecord, EvalRunStatus,
    HermesRepository, SampleBucket, SkillProposalRecord, SkillProposalStatus, TriageError,
    TriageErrorCode,
};
use uuid::Uuid;

use crate::evaluator::TraceEvaluator;
use crate::proposal::{
    GitPrSink, ProposalSubmission, SkillProposalEngine, SkillProposalSynthesizer,
};
use crate::sampler::TraceSampler;
use crate::source::TraceSource;

pub struct HermesPipeline {
    pub source: Arc<dyn TraceSource>,
    pub sampler: TraceSampler,
    pub evaluator: Arc<dyn TraceEvaluator>,
    pub proposal_engine: SkillProposalEngine,
    pub synthesizer: Option<Arc<dyn SkillProposalSynthesizer>>,
    pub pr_sink: Arc<dyn GitPrSink>,
    pub repo: Arc<dyn HermesRepository>,
    pub temporal_memory: Option<Arc<TemporalMemoryService>>,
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

        let cycle: Result<(Vec<EvalFindingRecord>, Vec<EvalProposalProvenance>), TriageError> = async {
            let candidates = self
                .source
                .fetch_candidates(since, until, self.batch_limit)
                .await?;

            let sampled = self.sampler.select(candidates, self.repo.as_ref()).await?;
            let mut findings = Vec::with_capacity(sampled.len());

            for item in sampled {
                match item.bucket {
                    SampleBucket::Fail => run.sampled_fail_count += 1,
                    SampleBucket::Pass => run.sampled_pass_count += 1,
                }
                match self.evaluator.evaluate(&item.candidate).await {
                    Ok(verdict) => {
                        let is_unmeasured = verdict.faithfulness_score.is_none();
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
                            if is_unmeasured {
                                run.unmeasured_count += 1;
                            } else {
                                run.evaluated_count += 1;
                            }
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

            let mut recorded_proposals: Vec<EvalProposalProvenance> = Vec::new();
            let cluster_source_findings = self
                .repo
                .list_findings_in_window(since, until, &self.evaluator_version)
                .await?;
            let clusters = self
                .proposal_engine
                .cluster_failures(&cluster_source_findings);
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
                // P1B-C03: Derive deterministic evidence-based proposal identity BEFORE LLM synthesis
                // so identical no-op runs, midnight rolling windows, and evaluator_version bumps on
                // identical evidence skip redundant LLM inference calls.
                let identity = match self
                    .proposal_engine
                    .derive_proposal_identity(&cluster, &existing_md)
                {
                    Ok(id) => id,
                    Err(err) => {
                        tracing::warn!(
                            target = target_rel,
                            error = %err,
                            "proposal identity rejected by guard"
                        );
                        continue;
                    }
                };
                if self.repo.has_proposal_branch(&identity.branch_name).await? {
                    continue;
                }

                let change = match self
                    .proposal_engine
                    .build_proposal_with_synthesizer(
                        &cluster,
                        &existing_md,
                        self.synthesizer.as_deref(),
                        until,
                    )
                    .await
                {
                    Ok(c) => c,
                    Err(err) => {
                        tracing::warn!(target = target_rel, error = %err, "proposal rejected by guard");
                        continue;
                    }
                };

                // P1B-C02: DB-first reservation enforces UNIQUE (branch_name) before external side effects.
                let proposal_id = Uuid::new_v4();
                let finding_count = cluster.count;
                let proposal = SkillProposalRecord {
                    proposal_id,
                    run_id,
                    segment: change.segment,
                    target_path: change.target_path.clone(),
                    branch_name: change.branch_name.clone(),
                    pr_url: None,
                    diff_summary: change.diff_summary.clone(),
                    proposed_content_sha256: change.proposed_content_sha256.clone(),
                    benchmark_passed: false,
                    benchmark_report_sha256: None,
                    status: SkillProposalStatus::PendingBenchmark,
                    reviewed_by: None,
                    review_note: None,
                    reviewed_at: None,
                    created_at: Utc::now(),
                };
                match self.repo.create_proposal(proposal).await {
                    Ok(()) => {}
                    Err(err) if err.code == TriageErrorCode::ProposalReviewConflict => {
                        tracing::warn!(
                            branch = %change.branch_name,
                            "proposal branch_name already reserved by concurrent worker; skipping sink submission"
                        );
                        continue;
                    }
                    Err(err) => return Err(err),
                }

                let regression_yaml = (!change.regression_case_yaml.trim().is_empty())
                    .then_some(change.regression_case_yaml.as_str());
                match self
                    .pr_sink
                    .submit_proposal(&ProposalSubmission {
                        segment: change.segment,
                        target_path: &change.target_path,
                        branch_name: &change.branch_name,
                        title: &change.title,
                        diff_summary: &change.diff_summary,
                        proposed_content: &change.proposed_content,
                        regression_case_yaml: regression_yaml,
                    })
                    .await
                {
                    Ok(sub) => {
                        if sub.branch_name != change.branch_name {
                            tracing::warn!(
                                expected_branch = %change.branch_name,
                                sink_branch = %sub.branch_name,
                                "GitPrSink returned a branch_name different from the reserved branch"
                            );
                        }
                        if let Some(ref url) = sub.pr_url {
                            if let Err(err) =
                                self.repo.update_proposal_pr_url(proposal_id, url).await
                            {
                                tracing::warn!(
                                    proposal_id = %proposal_id,
                                    error = %err,
                                    "failed to persist pr_url after committed sink submission; keeping reservation"
                                );
                            }
                        }
                        recorded_proposals.push(EvalProposalProvenance {
                            proposal_id,
                            segment: change.segment,
                            target_path: change.target_path,
                            branch_name: change.branch_name,
                            finding_count,
                        });
                        run.proposals_created += 1;
                    }
                    Err(err) => {
                        tracing::warn!(
                            branch = %change.branch_name,
                            error = %err,
                            "GitPrSink submission failed for cluster; releasing pending reservation"
                        );
                        if let Err(rollback_err) =
                            self.repo.delete_pending_proposal(proposal_id).await
                        {
                            tracing::warn!(
                                proposal_id = %proposal_id,
                                error = %rollback_err,
                                "failed to release pending proposal reservation after sink error"
                            );
                        }
                    }
                }
            }

            Ok((findings, recorded_proposals))
        }
        .await;

        let (findings, recorded_proposals) = match cycle {
            Ok(pair) => pair,
            Err(err) => {
                run.status = EvalRunStatus::Failed;
                run.finished_at = Some(Utc::now());
                let _ = self.repo.finish_run(run).await;
                return Err(err);
            }
        };

        run.status = EvalRunStatus::Completed;
        run.finished_at = Some(Utc::now());
        self.repo.finish_run(run.clone()).await?;

        if let Some(ref memory) = self.temporal_memory {
            let has_work =
                !findings.is_empty() || !recorded_proposals.is_empty() || run.unmeasured_count > 0;
            if has_work {
                let segments: Vec<_> = findings
                    .iter()
                    .map(|f| f.segment)
                    .chain(recorded_proposals.iter().map(|p| p.segment))
                    .collect();
                if let Err(err) = memory
                    .record_eval_provenance(EvalProvenanceSyncInput {
                        run_id,
                        evaluator_version: self.evaluator_version.clone(),
                        segments,
                        evaluated_count: usize::try_from(run.evaluated_count.max(0)).unwrap_or(0),
                        unmeasured_count: usize::try_from(run.unmeasured_count.max(0)).unwrap_or(0),
                        proposals: recorded_proposals,
                        valid_at: run.finished_at.unwrap_or_else(Utc::now),
                    })
                    .await
                {
                    tracing::warn!(
                        run_id = %run_id,
                        code = ?err.code,
                        "post-run temporal memory eval provenance sync failed"
                    );
                }
            }
        }
        Ok(run)
    }
}
