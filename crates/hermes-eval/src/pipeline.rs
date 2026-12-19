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
use triage_engine::db::repositories::hermes::{
    ProposalArtifact, ProposalClaim, RunLease, SubmissionOutcome,
};
use triage_engine::{SqlxHermesRepository, HERMES_JOB_LEASE_SECS};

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
        self.run_job(since, until, None).await
    }

    pub async fn run_job(
        &self,
        since: DateTime<Utc>,
        until: DateTime<Utc>,
        job: Option<(Uuid, &str)>,
    ) -> Result<EvalRunRecord, TriageError> {
        let run_id = Uuid::new_v4();
        let mut lease = RunLease::standalone(run_id);
        if let Some((_, worker)) = job {
            lease.owner = worker.to_owned();
        }
        let pg = self.repo.postgres();
        let memory_repo = || {
            self.repo.in_memory().ok_or_else(|| {
                TriageError::new(
                    TriageErrorCode::ConfigInvalid,
                    "unsupported embedded repository",
                )
            })
        };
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
        if let Some(db) = pg {
            if let Some(previous) = db.start_run(&run, &lease, job.map(|(id, _)| id)).await? {
                return Ok(previous);
            }
        } else {
            self.repo.create_run(run.clone()).await?;
        }

        let work = async {
            let candidates = self
                .source
                .fetch_candidates(since, until, self.batch_limit)
                .await?;

            let mut sampled = if let Some(db) = pg {
                self.sampler
                    .due_retries(db, self.source.as_ref(), &lease.owner, self.batch_limit)
                    .await?
            } else {
                Vec::new()
            };
            sampled.extend(
                self.sampler
                    .select(candidates, self.repo.as_ref())
                    .await?
                    .into_iter()
                    .map(|item| (item, 0)),
            );
            let mut findings = Vec::with_capacity(sampled.len());

            for (item, _) in &sampled {
                match item.bucket {
                    SampleBucket::Fail => run.sampled_fail_count += 1,
                    SampleBucket::Pass => run.sampled_pass_count += 1,
                }
            }
            if let Some(db) = pg {
                db.checkpoint_run_progress(&run, &lease, "evaluating", Utc::now())
                    .await?;
            }
            for (item, prior) in sampled {
                match self.evaluator.evaluate(&item.candidate).await {
                    Ok(verdict) => {
                        let is_unmeasured = verdict.faithfulness_score.is_none();
                        // H7: forward zero-PII judge evidence metadata into structured logs
                        // (counts + hash prefix only; never raw excerpt text).
                        tracing::debug!(
                            session_id = %item.candidate.session_id,
                            judge_provider = %verdict.judge_provider,
                            excerpt_evaluated = verdict.excerpt_evaluated,
                            included_evidence_count = verdict.included_evidence_count,
                            excluded_evidence_count = verdict.excluded_evidence_count,
                            visible_evidence_sha256_prefix = verdict
                                .visible_evidence_sha256_prefix
                                .as_deref()
                                .unwrap_or(""),
                            "hermes verdict evidence metadata"
                        );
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
                        let accepted = if let Some(db) = pg {
                            db.upsert_finding(&record, &lease, prior, Utc::now())
                                .await?
                        } else {
                            self.repo.insert_finding(record.clone()).await?
                        };
                        if accepted {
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
                        if let Some(db) = pg {
                            db.record_eval_error(
                                &lease,
                                item.candidate.session_id,
                                err.code.as_str(),
                                Utc::now(),
                            )
                            .await?;
                        }
                        run.unmeasured_count += 1;
                    }
                }
            }

            if let Some(db) = pg {
                db.checkpoint_run_progress(&run, &lease, "proposing", Utc::now())
                    .await?;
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
                let regression_yaml = (!change.regression_case_yaml.trim().is_empty())
                    .then_some(change.regression_case_yaml.as_str());
                let embedded = if let Some(db) = pg {
                    if let Some(base) = self.pr_sink.reservation_base().await? {
                        let regression = match regression_yaml {
                            Some(yaml) => Some((
                                crate::proposal::regression_proposal_path_for_branch(
                                    &change.branch_name,
                                )?,
                                crate::proposal::validate_regression_case_yaml(yaml.trim())?,
                            )),
                            None => None,
                        };
                        let artifact = ProposalArtifact::new(
                            change.proposed_content,
                            change.title,
                            base,
                            regression,
                        )?;
                        match db.create_proposal(proposal, artifact, &lease).await {
                            Ok(()) => continue,
                            Err(err) if err.code == TriageErrorCode::ProposalReviewConflict => {
                                continue
                            }
                            Err(err) => return Err(err),
                        }
                    }
                    match db.begin_embedded(&proposal, &lease).await {
                        Ok(tx) => Some(tx),
                        Err(err) if err.code == TriageErrorCode::ProposalReviewConflict => continue,
                        Err(err) => return Err(err),
                    }
                } else {
                    match memory_repo()?.create_proposal(proposal).await {
                        Ok(()) => None,
                        Err(err) if err.code == TriageErrorCode::ProposalReviewConflict => continue,
                        Err(err) => return Err(err),
                    }
                };
                let sub = self
                    .pr_sink
                    .submit_proposal(&ProposalSubmission {
                        proposal_id,
                        artifact_sha256: &change.proposed_content_sha256,
                        segment: change.segment,
                        target_path: &change.target_path,
                        branch_name: &change.branch_name,
                        title: &change.title,
                        diff_summary: &change.diff_summary,
                        proposed_content: &change.proposed_content,
                        regression_case_yaml: regression_yaml,
                    })
                    .await;
                let Ok(sub) = sub else {
                    if embedded.is_none() {
                        memory_repo()?.delete_pending_proposal(proposal_id).await?;
                    }
                    continue;
                };
                if sub.branch_name != change.branch_name {
                    return Err(TriageError::new(
                        TriageErrorCode::ProposalReviewConflict,
                        "sink branch mismatch",
                    ));
                }
                if let Some(tx) = embedded {
                    tx.confirm(sub.pr_url.as_deref(), sub.commit_sha.as_deref())
                        .await?;
                } else if let Some(url) = sub.pr_url {
                    memory_repo()?
                        .update_proposal_pr_url(proposal_id, &url)
                        .await?;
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
            if let Some(db) = pg {
                db.checkpoint_run_progress(&run, &lease, "finalizing", Utc::now())
                    .await?;
            }
            Ok((findings, recorded_proposals))
        };
        let cycle = {
            tokio::pin!(work);
            loop {
                tokio::select! {
                    result=&mut work=>break result,
                    _=tokio::time::sleep(std::time::Duration::from_secs((HERMES_JOB_LEASE_SECS/3) as u64))=>{
                        if let Some(db)=pg{
                            if !db.renew_run_lease(run_id,&lease.owner,lease.attempt,HERMES_JOB_LEASE_SECS,Utc::now()).await?{
                                return Err(TriageError::new(TriageErrorCode::ReviewConflict,"eval run lease lost"))
                            }
                        }
                    }
                }
            }
        };

        let (findings, recorded_proposals) = match cycle {
            Ok(pair) => pair,
            Err(err) => {
                run.status = EvalRunStatus::Failed;
                run.finished_at = Some(Utc::now());
                if let Some(db) = pg {
                    db.finish_leased_run(&run, &lease, Utc::now()).await?;
                } else {
                    self.repo.finish_run(run).await?;
                }
                return Err(err);
            }
        };

        run.status = EvalRunStatus::Completed;
        run.finished_at = Some(Utc::now());
        if let Some(db) = pg {
            db.finish_leased_run(&run, &lease, Utc::now()).await?;
            // The daemon always delegates delivery to the automation worker.
            if job.is_none()
                && (!findings.is_empty()
                    || !recorded_proposals.is_empty()
                    || run.unmeasured_count > 0)
            {
                if let Some(memory) = &self.temporal_memory {
                    if let Err(err) = db.sync_provenance(run_id, memory).await {
                        tracing::warn!(%run_id,code=?err.code,"provenance pending in durable queue");
                    }
                }
            }
            return Ok(run);
        }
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

impl HermesPipeline {
    async fn drive_claim(
        &self,
        db: &SqlxHermesRepository,
        c: ProposalClaim,
    ) -> Result<(), TriageError> {
        if c.artifact
            .as_ref()
            .is_some_and(|a| a.validate(&c.proposal).is_err())
        {
            if !db
                .settle(
                    &c,
                    SubmissionOutcome::Failed("ARTIFACT_IDENTITY_MISMATCH"),
                    Utc::now(),
                )
                .await?
            {
                return Err(TriageError::new(
                    TriageErrorCode::ReviewConflict,
                    "stale artifact claim",
                ));
            }
            return Ok(());
        }
        let work = self.pr_sink.deliver(db, &c);
        tokio::pin!(work);
        let result = loop {
            tokio::select! {
                outcome=&mut work=>break outcome,
                _=tokio::time::sleep(std::time::Duration::from_secs((HERMES_JOB_LEASE_SECS/3) as u64))=>{
                    if !db.renew_proposal_lease(&c,HERMES_JOB_LEASE_SECS,Utc::now()).await?{
                        return Err(TriageError::new(TriageErrorCode::ReviewConflict,"submission lease lost"))
                    }
                }
            }
        };
        let outcome = match result {
            Ok(outcome) => outcome,
            Err(err) if err.code == TriageErrorCode::InvalidArgument => {
                SubmissionOutcome::Failed("INVALID_SUBMISSION_ARTIFACT")
            }
            Err(_) => c.lookup_error("INSPECT_ERROR"),
        };
        if !db.settle(&c, outcome, Utc::now()).await? {
            return Err(TriageError::new(
                TriageErrorCode::ReviewConflict,
                "stale submission acknowledgement",
            ));
        }
        Ok(())
    }

    pub async fn submit_job(
        &self,
        db: &SqlxHermesRepository,
        job: &triage_engine::DurableJobRecord,
        worker: &str,
    ) -> Result<(), TriageError> {
        let id = job.payload["proposal_id"]
            .as_str()
            .and_then(|raw| Uuid::parse_str(raw).ok())
            .ok_or_else(|| {
                TriageError::new(TriageErrorCode::InvalidArgument, "invalid proposal job")
            })?;
        if let Some(c) = db
            .claim_submission(id, worker, HERMES_JOB_LEASE_SECS, Utc::now())
            .await?
        {
            if job.payload["branch_name"] != c.proposal.branch_name
                || c.artifact
                    .as_ref()
                    .is_none_or(|a| job.payload["artifact_sha256"] != a.artifact_sha256)
            {
                db.settle(
                    &c,
                    SubmissionOutcome::Failed("ARTIFACT_IDENTITY_MISMATCH"),
                    Utc::now(),
                )
                .await?;
                return Err(TriageError::new(
                    TriageErrorCode::InvalidArgument,
                    "invalid proposal job identity",
                ));
            }
            self.drive_claim(db, c).await?;
        }
        Ok(())
    }

    pub async fn reconcile(
        &self,
        db: &SqlxHermesRepository,
        worker: &str,
    ) -> Result<(), TriageError> {
        db.reconcile_runs(worker, Utc::now()).await?;
        for _ in 0..triage_engine::MAX_JOBS_PER_CYCLE {
            let Some(c) = db
                .claim_expired_proposal(worker, HERMES_JOB_LEASE_SECS, Utc::now())
                .await?
            else {
                break;
            };
            self.drive_claim(db, c).await?;
        }
        Ok(())
    }
}
