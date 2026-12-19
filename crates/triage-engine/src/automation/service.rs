//! Self-hosted non-DB knowledge automation service (F8 spec §3).
//!
//! Strictly advisory / non-DB per ADR-002: reads internal repositories only, paginates
//! by immutable document ID for consistency scans, scrubs & truncates before SHA-256
//! hashing, and queues drafts in `automation_approvals` without ever auto-executing.

use crate::db::repositories::{
    documents::{append_in_tx, enqueue_document, sync_db, Tx},
    feedback::enqueue_feedback,
    parse_segment,
};
use crate::{
    AuditAppend, DurableJobKind as Kind, DurableJobRecord, DurableJobRepository, SessionRepository,
    SqlxDurableJobRepository, SqlxFeedbackRepository, SqlxSessionRepository,
    DEFAULT_JOB_LEASE_SECS,
};
use sop_memory_rag::{store::canonical_chunks_sha256, UpsertOptions, UpsertReport};
use sqlx::{
    postgres::{PgAdvisoryLock, PgAdvisoryLockKey},
    PgPool,
};

use std::sync::Arc;

use chrono::{DateTime, Utc};
use serde_json::json;
use sha2::{Digest, Sha256};
use sop_core::scrub_secrets;
use sop_memory_rag::SopVectorStore;
use uuid::Uuid;

use crate::audit::{AuditEvent, AuditEventKind, AuditSink};
use crate::automation::{
    ApprovalDecision, ApprovalStatus, AutomationApprovalFilter, AutomationApprovalPage,
    AutomationApprovalRecord, AutomationRepository, AutomationRunFilter, AutomationRunPage,
    AutomationRunRecord, AutomationRunStatus, AutomationWorkflowKind, TriggerSource,
    MAX_APPROVAL_DRAFT_CHARS, MAX_APPROVAL_TITLE_CHARS, MAX_AUTOMATION_SUMMARY_CHARS,
    MAX_REVIEW_NOTE_CHARS,
};
use crate::db::repositories::documents::{DocumentFilter, DocumentRepository, DocumentSummary};
use crate::db::repositories::gaps::{GapFilter, GapRepository, GapStatus};
use crate::db::repositories::hermes::{HermesRepository, ProposalFilter, SkillProposalStatus};
use crate::db::PageCursor;
use crate::error::{TriageError, TriageErrorCode};
use crate::memory::{segment_as_str, truncate_chars, TemporalMemoryService};

pub const MAX_AUTOMATION_SCAN_ITEMS: usize = 200;
pub const DEFAULT_STALE_DAYS: u32 = 180;
pub const MIN_STALE_DAYS: u32 = 1;
pub const MAX_STALE_DAYS: u32 = 3_650;

#[derive(Debug, Clone)]
pub struct TriggerWorkflowInput {
    pub workflow_kind: AutomationWorkflowKind,
    pub trigger_source: TriggerSource,
    pub triggered_by: Option<Uuid>,
    pub stale_days: Option<u32>,
    pub request_id: Option<String>,
    pub now: DateTime<Utc>,
}

#[derive(Debug, Clone)]
pub struct TriggerWorkflowOutcome {
    pub run: AutomationRunRecord,
    pub approval: Option<AutomationApprovalRecord>,
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    let digest = hasher.finalize();
    let mut hex = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut hex, "{b:02x}");
    }
    hex
}

fn scrub_and_truncate(raw: &str, max_chars: usize) -> String {
    truncate_chars(&scrub_secrets(raw), max_chars)
}

pub struct AutomationService {
    automation: Arc<dyn AutomationRepository>,
    documents: Arc<dyn DocumentRepository>,
    gaps: Arc<dyn GapRepository>,
    hermes: Arc<dyn HermesRepository>,
    vector_store: Arc<dyn SopVectorStore>,
    temporal_memory: Arc<TemporalMemoryService>,
    audit: Arc<dyn AuditSink>,
}

impl AutomationService {
    pub fn new(
        automation: Arc<dyn AutomationRepository>,
        documents: Arc<dyn DocumentRepository>,
        gaps: Arc<dyn GapRepository>,
        hermes: Arc<dyn HermesRepository>,
        vector_store: Arc<dyn SopVectorStore>,
        temporal_memory: Arc<TemporalMemoryService>,
        audit: Arc<dyn AuditSink>,
    ) -> Self {
        Self {
            automation,
            documents,
            gaps,
            hermes,
            vector_store,
            temporal_memory,
            audit,
        }
    }

    async fn collect_documents(
        &self,
        include_archived: bool,
        limit: usize,
    ) -> Result<Vec<DocumentSummary>, TriageError> {
        let mut all = Vec::new();
        let mut cursor: Option<PageCursor> = None;
        let filter = DocumentFilter {
            include_archived,
            ..DocumentFilter::default()
        };
        while all.len() < limit {
            let remaining = limit.saturating_sub(all.len());
            let page_limit = i64::try_from(remaining.min(100)).unwrap_or(100);
            let page = self.documents.list(&filter, page_limit, cursor).await?;
            if page.items.is_empty() {
                break;
            }
            all.extend(page.items);
            match page.next_cursor {
                Some(raw) => cursor = Some(PageCursor::decode(&raw)?),
                None => break,
            }
        }
        all.truncate(limit);
        Ok(all)
    }

    pub async fn run_workflow(
        &self,
        input: TriggerWorkflowInput,
    ) -> Result<TriggerWorkflowOutcome, TriageError> {
        let stale_days = input.stale_days.unwrap_or(DEFAULT_STALE_DAYS);
        if !(MIN_STALE_DAYS..=MAX_STALE_DAYS).contains(&stale_days) {
            return Err(TriageError::new(
                TriageErrorCode::InvalidArgument,
                format!("stale_days must be within {MIN_STALE_DAYS}..={MAX_STALE_DAYS}"),
            ));
        }

        let run_id = Uuid::new_v4();
        let mut run = AutomationRunRecord {
            run_id,
            workflow_kind: input.workflow_kind,
            trigger_source: input.trigger_source,
            triggered_by: input.triggered_by,
            status: AutomationRunStatus::Running,
            items_scanned: 0,
            findings_count: 0,
            summary: "running".to_string(),
            started_at: input.now,
            finished_at: None,
        };
        self.automation.create_run(run.clone()).await?;

        let exec_res = match input.workflow_kind {
            AutomationWorkflowKind::SopFreshnessAudit => {
                self.exec_freshness_audit(stale_days, input.now).await
            }
            AutomationWorkflowKind::KnowledgeConsistencySync => {
                self.exec_consistency_sync(input.now).await
            }
            AutomationWorkflowKind::PeriodicTriageReportDraft => {
                self.exec_periodic_report(input.now).await
            }
        };

        let (items_scanned, findings_count, summary_raw, maybe_draft) = match exec_res {
            Ok(tuple) => tuple,
            Err(err) => {
                run.status = AutomationRunStatus::Failed;
                run.summary = scrub_and_truncate(&err.message, MAX_AUTOMATION_SUMMARY_CHARS);
                run.finished_at = Some(Utc::now().max(input.now));
                let _ = self.automation.finish_run(run).await;
                return Err(err);
            }
        };

        let finished_at = Utc::now().max(input.now);
        run.status = AutomationRunStatus::Completed;
        run.items_scanned = i32::try_from(items_scanned).unwrap_or(i32::MAX);
        run.findings_count = i32::try_from(findings_count).unwrap_or(i32::MAX);
        run.summary = scrub_and_truncate(&summary_raw, MAX_AUTOMATION_SUMMARY_CHARS);
        run.finished_at = Some(finished_at);
        self.automation.finish_run(run.clone()).await?;

        let approval = if let Some((title_raw, draft_raw)) = maybe_draft {
            let title = scrub_and_truncate(&title_raw, MAX_APPROVAL_TITLE_CHARS);
            let draft_markdown = scrub_and_truncate(&draft_raw, MAX_APPROVAL_DRAFT_CHARS);
            let draft_sha256 = sha256_hex(draft_markdown.as_bytes());
            let record = AutomationApprovalRecord {
                approval_id: Uuid::new_v4(),
                run_id,
                workflow_kind: input.workflow_kind,
                title,
                draft_markdown,
                draft_sha256,
                status: ApprovalStatus::Pending,
                reviewed_by: None,
                review_note: None,
                reviewed_at: None,
                created_at: finished_at,
            };
            self.automation.create_approval(record.clone()).await?;
            Some(record)
        } else {
            None
        };

        let mut event = AuditEvent::new(
            AuditEventKind::AutomationRunTriggered,
            input.triggered_by,
            json!({
                "run_id": run.run_id,
                "workflow_kind": run.workflow_kind.as_str(),
                "trigger_source": run.trigger_source.as_str(),
                "items_scanned": run.items_scanned,
                "findings_count": run.findings_count,
                "approval_id": approval.as_ref().map(|a| a.approval_id),
            }),
        );
        if let Some(req_id) = input.request_id {
            event = event.with_request_id(req_id);
        }
        if let Err(err) = self.audit.append(event).await {
            tracing::warn!(
                run_id = %run.run_id,
                code = ?err.code,
                "failed to append AutomationRunTriggered audit event"
            );
        }

        Ok(TriggerWorkflowOutcome { run, approval })
    }

    async fn exec_freshness_audit(
        &self,
        stale_days: u32,
        now: DateTime<Utc>,
    ) -> Result<(usize, usize, String, Option<(String, String)>), TriageError> {
        let docs = self
            .collect_documents(false, MAX_AUTOMATION_SCAN_ITEMS)
            .await?;
        let scanned = docs.len();
        let cutoff = now - chrono::Duration::days(i64::from(stale_days));
        let mut stale_lines = Vec::new();
        for doc in &docs {
            if doc.updated_at <= cutoff {
                let age_days = (now - doc.updated_at).num_days().max(0);
                stale_lines.push(format!(
                    "- `{}` (v{}, segmen {}, file: `{}`) — usia **{} hari** (batas {} hari)",
                    doc.doc_id,
                    doc.active_version,
                    segment_as_str(doc.segment),
                    scrub_secrets(&doc.source_filename),
                    age_days,
                    stale_days
                ));
            }
        }
        let findings = stale_lines.len();
        let summary = format!(
            "Audit kesegaran SOP memindai {scanned} dokumen aktif; ditemukan {findings} SOP berumur >= {stale_days} hari."
        );
        let draft = if findings > 0 {
            let title = format!("Audit Kesegaran SOP: {findings} dokumen perlu review manual");
            let body = format!(
                "# Draft Audit Kesegaran SOP (Non-DB Advisory)\n\n\
                 Dipindai: **{scanned}** dokumen aktif (batas usia: **{stale_days} hari**).\n\n\
                 ## Dokumen Perlu Review Admin SOP\n{}\n\n\
                 > **Catatan ADR-002:** Sistem tidak pernah mengarsipkan SOP secara otomatis. \
                 Admin SOP wajib meninjau dan mengunggah revisi baru bila masih relevan.",
                stale_lines.join("\n")
            );
            Some((title, body))
        } else {
            None
        };
        Ok((scanned, findings, summary, draft))
    }

    async fn exec_consistency_sync(
        &self,
        _now: DateTime<Utc>,
    ) -> Result<(usize, usize, String, Option<(String, String)>), TriageError> {
        if self.documents.postgres_pool().is_some() {
            let outcome = self
                .consistency_tick(ConsistencySyncConfig::default())
                .await?;
            let summary = serde_json::to_string(&outcome).map_err(|_| invalid_cursor())?;
            return Ok((outcome.scanned_count, outcome.drift_count, summary, None));
        }
        // Offline adapters have no PostgreSQL cursor or durable repair queue.
        let docs = self.collect_documents(true, usize::MAX).await?;
        let scanned = docs.len();
        let mut drift_lines = Vec::new();
        for doc in &docs {
            let vector_ver = self
                .vector_store
                .active_version(&doc.doc_id)
                .await
                .map_err(|_| {
                    TriageError::new(
                        TriageErrorCode::DependencyUnavailable,
                        "vector store unavailable during consistency audit",
                    )
                })?
                .map(|v| v.get());
            let expected = if doc.is_archived {
                None
            } else {
                u32::try_from(doc.active_version).ok()
            };
            if vector_ver != expected {
                drift_lines.push(format!(
                    "- `{}` (segmen {}): PostgreSQL `v{}` vs Qdrant `{}`",
                    doc.doc_id,
                    segment_as_str(doc.segment),
                    doc.active_version,
                    vector_ver
                        .map(|v| format!("v{v}"))
                        .unwrap_or_else(|| "none".to_string())
                ));
            }
        }
        let mem_health = self.temporal_memory.health().await?;
        let findings = drift_lines.len();
        let summary = format!(
            "Cek konsistensi memindai {scanned} dokumen aktif; drift={findings}; memori temporal={} ({} edge aktif, {} episode).",
            mem_health.backend, mem_health.active_edges, mem_health.total_episodes
        );
        let draft = if findings > 0 {
            let title = format!("Drift Konsistensi SOP: {findings} dokumen tidak sinkron");
            let body = format!(
                "# Draft Laporan Drift Konsistensi (PostgreSQL vs Qdrant)\n\n\
                 Dipindai: **{scanned}** dokumen aktif.\n\
                 Memori Bi-Temporal: `{}` (`{}` edge aktif, `{}` edge terinvalidasi, `{}` episode).\n\n\
                 ## Daftar Drift Terdeteksi\n{}\n\n\
                 > **Catatan ADR-002:** Re-ingest dokumen terkait melalui Admin SOP setelah verifikasi manual.",
                mem_health.backend,
                mem_health.active_edges,
                mem_health.invalidated_edges,
                mem_health.total_episodes,
                drift_lines.join("\n")
            );
            Some((title, body))
        } else {
            None
        };
        Ok((scanned, findings, summary, draft))
    }

    async fn exec_periodic_report(
        &self,
        now: DateTime<Utc>,
    ) -> Result<(usize, usize, String, Option<(String, String)>), TriageError> {
        let open_gaps = self
            .gaps
            .list(
                &GapFilter {
                    status: Some(GapStatus::Open),
                    ..GapFilter::default()
                },
                100,
                None,
            )
            .await?;
        let triaged_gaps = self
            .gaps
            .list(
                &GapFilter {
                    status: Some(GapStatus::Triaged),
                    ..GapFilter::default()
                },
                100,
                None,
            )
            .await?;
        let pending_proposals = self
            .hermes
            .list_proposals(
                &ProposalFilter {
                    status: Some(SkillProposalStatus::PendingApproval),
                    ..ProposalFilter::default()
                },
                100,
                None,
            )
            .await?;
        let pending_benchmark = self
            .hermes
            .list_proposals(
                &ProposalFilter {
                    status: Some(SkillProposalStatus::PendingBenchmark),
                    ..ProposalFilter::default()
                },
                100,
                None,
            )
            .await?;
        let eval_runs = self.hermes.list_runs(20, None).await?;
        let mem_health = self.temporal_memory.health().await?;

        let scanned = open_gaps.items.len()
            + triaged_gaps.items.len()
            + pending_proposals.items.len()
            + pending_benchmark.items.len()
            + eval_runs.items.len();
        let findings = open_gaps.items.len() + pending_proposals.items.len();

        let summary = format!(
            "Draft laporan periodik: {} SOP-Gap terbuka, {} triaged, {} skill proposal menunggu approval, {} eval run terakhir.",
            open_gaps.items.len(),
            triaged_gaps.items.len(),
            pending_proposals.items.len(),
            eval_runs.items.len()
        );
        let title = format!("Draft Laporan Periodik MO NCX ({})", now.format("%Y-%m-%d"));
        let body = format!(
            "# Draft Laporan Periodik Operasional MO NCX ({})\n\n\
             ## Ringkasan Knowledge & Evaluasi\n\
             - **SOP-Gap Terbuka (`open`):** {}\n\
             - **SOP-Gap Ditindaklanjuti (`triaged`):** {}\n\
             - **Skill Proposal Menunggu Approval (`F6`):** {}\n\
             - **Skill Proposal Menunggu Benchmark (`F6`):** {}\n\
             - **Eval Runs Terbaru (`F6`):** {}\n\
             - **Memori Bi-Temporal (`F7`):** `{}` ({} edge aktif, {} terinvalidasi, {} episode)\n\n\
             > **Catatan ADR-002:** Draft ini 100% non-DB / advisory dan memerlukan persetujuan Admin SOP sebelum dibagikan.",
            now.format("%Y-%m-%d"),
            open_gaps.items.len(),
            triaged_gaps.items.len(),
            pending_proposals.items.len(),
            pending_benchmark.items.len(),
            eval_runs.items.len(),
            mem_health.backend,
            mem_health.active_edges,
            mem_health.invalidated_edges,
            mem_health.total_episodes
        );
        Ok((scanned, findings, summary, Some((title, body))))
    }

    pub async fn list_runs(
        &self,
        filter: AutomationRunFilter,
    ) -> Result<AutomationRunPage, TriageError> {
        self.automation.list_runs(filter).await
    }

    pub async fn list_approvals(
        &self,
        filter: AutomationApprovalFilter,
    ) -> Result<AutomationApprovalPage, TriageError> {
        self.automation.list_approvals(filter).await
    }

    pub async fn review_approval(
        &self,
        approval_id: Uuid,
        decision: ApprovalDecision,
        reviewer_id: Uuid,
        review_note: Option<String>,
        request_id: Option<String>,
        reviewed_at: DateTime<Utc>,
    ) -> Result<AutomationApprovalRecord, TriageError> {
        // Gate G1 minor #1: normalize whitespace-only notes to None, validate char count, scrub.
        let cleaned_note = match review_note {
            Some(raw) => {
                let trimmed = raw.trim();
                if trimmed.is_empty() {
                    None
                } else if trimmed.chars().count() > MAX_REVIEW_NOTE_CHARS {
                    return Err(TriageError::new(
                        TriageErrorCode::InvalidArgument,
                        format!("review_note must be at most {MAX_REVIEW_NOTE_CHARS} characters"),
                    ));
                } else {
                    Some(scrub_and_truncate(trimmed, MAX_REVIEW_NOTE_CHARS))
                }
            }
            None => None,
        };
        let note_present = cleaned_note.is_some();
        let record = self
            .automation
            .decide_approval(
                approval_id,
                decision,
                reviewer_id,
                cleaned_note,
                reviewed_at,
            )
            .await?;

        let mut event = AuditEvent::new(
            AuditEventKind::AutomationApprovalReviewed,
            Some(reviewer_id),
            json!({
                "approval_id": record.approval_id,
                "run_id": record.run_id,
                "workflow_kind": record.workflow_kind.as_str(),
                "decision": record.status.as_str(),
                "note_present": note_present,
            }),
        );
        if let Some(req_id) = request_id {
            event = event.with_request_id(req_id);
        }
        self.audit.append(event).await?;
        Ok(record)
    }
}

pub fn outbox_kinds(full_embedding: bool, transport: bool) -> Vec<Kind> {
    let mut kinds = vec![
        Kind::OutboxHermesEvalProvenance,
        Kind::OutboxFeedbackInvalidate,
        Kind::OutboxFeedbackKanbanEscalate,
    ];
    if transport {
        kinds.push(Kind::OutboxSopArchiveSync);
        if full_embedding {
            kinds.push(Kind::OutboxSopRevisionSync);
        }
    }
    kinds
}

fn bad_job() -> TriageError {
    TriageError::new(
        TriageErrorCode::InvalidArgument,
        "invalid knowledge outbox payload",
    )
}

fn vector_failure(_: sop_memory_rag::SopMemoryError) -> TriageError {
    TriageError::new(
        TriageErrorCode::DependencyUnavailable,
        "knowledge vector operation failed",
    )
}

impl AutomationService {
    fn pool(&self) -> Result<&PgPool, TriageError> {
        self.documents.postgres_pool().ok_or_else(|| {
            TriageError::new(
                TriageErrorCode::ConfigInvalid,
                "knowledge sync requires PostgreSQL",
            )
        })
    }

    /// True permits fenced completion. False means contention or lost ownership.
    pub async fn execute_outbox(
        &self,
        job: &DurableJobRecord,
        worker: &str,
    ) -> Result<bool, TriageError> {
        let pool = self.pool()?;
        let repo = SqlxDurableJobRepository::new(pool.clone());
        let renew = || {
            repo.renew_lease(
                job.job_id,
                worker,
                job.attempts,
                DEFAULT_JOB_LEASE_SECS,
                Utc::now(),
            )
        };
        if !renew().await? {
            return Ok(false);
        }
        let work = async {
            match job.job_kind {
                Kind::OutboxHermesEvalProvenance => {
                    let id = job
                        .payload
                        .get("run_id")
                        .and_then(|v| v.as_str())
                        .and_then(|id| Uuid::parse_str(id).ok())
                        .ok_or_else(bad_job)?;
                    crate::SqlxHermesRepository::new(pool.clone())
                        .sync_provenance(id, &self.temporal_memory)
                        .await?;
                    Ok(true)
                }
                Kind::OutboxFeedbackInvalidate | Kind::OutboxFeedbackKanbanEscalate => {
                    self.sync_feedback(pool, job).await
                }
                Kind::OutboxSopRevisionSync | Kind::OutboxSopArchiveSync => {
                    self.sync_document(pool, job, worker).await
                }
                _ => Err(bad_job()),
            }
        };
        tokio::pin!(work);
        loop {
            tokio::select! {
                result=&mut work=>return result,
                _=tokio::time::sleep(std::time::Duration::from_secs((DEFAULT_JOB_LEASE_SECS/3) as u64))=>{
                    if !renew().await?{
                        // Do not abandon an in-flight vector write and release
                        // the document lock before its post-write recheck.
                        work.await?;
                        return Ok(false);
                    }
                }
            }
        }
    }

    async fn sync_feedback(
        &self,
        pool: &PgPool,
        job: &DurableJobRecord,
    ) -> Result<bool, TriageError> {
        let id = job.payload["feedback_id"]
            .as_str()
            .and_then(|s| Uuid::parse_str(s).ok())
            .ok_or_else(bad_job)?;
        let mut tx = pool.begin().await.map_err(sync_db)?;
        let Some(record) = SqlxFeedbackRepository::lock_unhelpful(&mut tx, id).await? else {
            return Ok(true);
        };
        if job.job_kind == Kind::OutboxFeedbackInvalidate {
            self.temporal_memory
                .invalidate_incident_for_session(
                    record.session_id,
                    record.reason_code.map(|r| r.as_str()),
                    record.updated_at,
                    Some(record.user_id),
                    Some(job.job_id.to_string()),
                )
                .await?;
        } else {
            let messages = SqlxSessionRepository::new(pool.clone())
                .list_messages(record.session_id, None)
                .await?;
            let card = crate::api::handlers::feedback::feedback_card(&record, &messages);
            let added=sqlx::query("INSERT INTO kanban_cards(card_id,title,description,column_status,priority,card_kind,linked_feedback_id,created_by)
                VALUES($1,$2,$3,'awaiting_approval','high','sop_gap',$4,$5)
                ON CONFLICT(linked_feedback_id) WHERE linked_feedback_id IS NOT NULL DO NOTHING")
                .bind(card.card_id).bind(card.title).bind(card.description).bind(id).bind(record.user_id)
                .execute(&mut *tx).await.map_err(sync_db)?.rows_affected();
            if added == 1 {
                append_in_tx(&mut tx,AuditAppend::new(AuditEventKind::KanbanCardCreated.as_str(),job.job_id.to_string())
                    .with_actor(Some(record.user_id)).with_payload(json!({"source":"user_feedback_unhelpful","card_id":card.card_id,"feedback_id":id,"card_kind":"sop_gap","column_status":"awaiting_approval"}))).await?;
            }
        }
        tx.commit().await.map_err(sync_db)?;
        Ok(true)
    }

    async fn sync_document(
        &self,
        pool: &PgPool,
        job: &DurableJobRecord,
        worker: &str,
    ) -> Result<bool, TriageError> {
        let id = job.payload["doc_id"].as_str().ok_or_else(bad_job)?;
        let seq = job.payload["expected_revision_seq"]
            .as_i64()
            .ok_or_else(bad_job)?;
        let archive = job.job_kind == Kind::OutboxSopArchiveSync;
        let expected_version = if archive {
            None
        } else {
            let version = job.payload["doc_version"]
                .as_i64()
                .and_then(|v| i32::try_from(v).ok())
                .filter(|v| *v > 0)
                .ok_or_else(bad_job)?;
            Some(version)
        };
        let mut conn = pool.acquire().await.map_err(sync_db)?;
        let key = sqlx::query_scalar("SELECT hashtextextended('sop_outbox:' || $1::text,0)")
            .bind(id)
            .fetch_one(&mut *conn)
            .await
            .map_err(sync_db)?;
        // SQLx uses pg_try_advisory_lock(bigint) and queues unlock on Drop,
        // including cancellation during embedding or a failed lease renewal.
        let lock = PgAdvisoryLock::with_key(PgAdvisoryLockKey::BigInt(key));
        let mut guard = match lock.try_acquire(conn).await.map_err(sync_db)? {
            sqlx::Either::Left(g) => g,
            sqlx::Either::Right(mut conn) => {
                sqlx::query("UPDATE durable_jobs SET status='queued',attempts=attempts-1,leased_by=NULL,lease_expires_at=NULL,
                    run_after=clock_timestamp()+interval '1 second',updated_at=clock_timestamp()
                    WHERE job_id=$1 AND status='running' AND leased_by=$2 AND attempts=$3 AND lease_expires_at>clock_timestamp()")
                    .bind(job.job_id).bind(worker).bind(job.attempts).execute(&mut *conn).await.map_err(sync_db)?;
                return Ok(false);
            }
        };
        type CurrentRevision = (i64, i32, bool, String, DateTime<Utc>);
        let current: Option<CurrentRevision> = sqlx::query_as("SELECT revision_seq,active_version,is_archived,segment,updated_at FROM sop_documents WHERE doc_id=$1")
            .bind(id).fetch_optional(guard.as_mut()).await.map_err(sync_db)?;
        let Some((actual, version, archived, segment, updated)) = current else {
            return Ok(true);
        };
        if actual != seq
            || archive != archived
            || expected_version.is_some_and(|expected| expected != version)
        {
            return Ok(true);
        }
        self.vector_store
            .ensure_collection()
            .await
            .map_err(vector_failure)?;
        let (counts, revision) = if archive {
            let n = self
                .vector_store
                .archive_document(id, updated)
                .await
                .map_err(vector_failure)?;
            (
                UpsertReport {
                    points_upserted: 0,
                    points_deactivated: n,
                    points_pruned: 0,
                },
                None,
            )
        } else {
            let (sqlx::types::Json(mut ingest),rollback,digest,count):(sqlx::types::Json<sop_core::IngestResult>,bool,String,i32)=
                sqlx::query_as("SELECT scrubbed_chunks_json,allow_rollback,content_sha256,chunk_count FROM sop_revision_outbox_payloads WHERE doc_id=$1 AND revision_seq=$2 AND doc_version=$3")
                .bind(id).bind(seq).bind(version).fetch_one(guard.as_mut()).await.map_err(sync_db)?;
            if ingest.metadata.doc_id != id
                || i64::from(ingest.metadata.doc_version.get()) != i64::from(version)
                || usize::try_from(count).ok() != Some(ingest.chunks.len())
                || canonical_chunks_sha256(
                    ingest
                        .chunks
                        .iter()
                        .map(|c| (c.chunk_id.as_str(), c.content.as_str())),
                )
                .map_err(|_| bad_job())?
                    != digest
            {
                return Err(bad_job());
            }
            // Review status may have changed since enqueue. Trust only PostgreSQL.
            let approved:Vec<String>=sqlx::query_scalar("SELECT asset_id FROM sop_assets WHERE doc_id=$1 AND doc_version=$2 AND review_status='approved'")
                .bind(id).bind(version).fetch_all(guard.as_mut()).await.map_err(sync_db)?;
            for asset in &mut ingest.assets {
                asset.review_status = if approved.contains(&asset.asset_id) {
                    sop_core::AssetReviewStatus::Approved
                } else {
                    sop_core::AssetReviewStatus::PendingReview
                };
            }
            for c in &mut ingest.chunks {
                for (asset, caption) in c.asset_ids.iter().zip(&mut c.asset_captions) {
                    if !approved.contains(asset) {
                        caption.clear();
                    }
                }
            }
            // PG already fenced rollback and re-ingest. Deactivate every other
            // version, including an unexpected higher one in a drifted mirror.
            let report = self
                .vector_store
                .upsert_revision(
                    &ingest,
                    UpsertOptions {
                        batch_size: crate::api::handlers::admin::DEFAULT_UPSERT_BATCH,
                        allow_version_rollback: true,
                    },
                    seq,
                )
                .await
                .map_err(vector_failure)?;
            let input = crate::memory::SopRevisionSyncInput {
                doc_id: id.to_owned(),
                doc_version: version,
                source_filename: ingest.metadata.source_filename,
                segment: ingest.metadata.segment,
                valid_from: ingest.metadata.valid_from,
                allow_rollback: rollback,
                chunk_texts: ingest.chunks.into_iter().map(|c| c.content).collect(),
                actor_user_id: None,
                request_id: Some(job.job_id.to_string()),
            };
            (report, Some(input))
        };
        // Re-read on a fresh pool connection so a lost lock session cannot
        // suppress repair. Repeat after Temporal to cover a concurrent commit.
        if !repair_if_superseded(pool, id, seq).await? {
            let result = if let Some(input) = revision {
                self.temporal_memory
                    .record_sop_revision_at(input, Some(seq))
                    .await
            } else {
                self.temporal_memory
                    .record_sop_archive_at(
                        crate::memory::SopArchiveSyncInput {
                            doc_id: id.into(),
                            doc_version: Some(version),
                            segment: parse_segment(&segment)?,
                            archived_at: updated,
                            actor_user_id: None,
                            request_id: Some(job.job_id.to_string()),
                        },
                        Some(seq),
                    )
                    .await
            };
            if let Err(error) = result {
                if error.code != TriageErrorCode::StaleVersionRejected {
                    return Err(error);
                }
            }
            repair_if_superseded(pool, id, seq).await?;
        }
        let mut tx = pool.begin().await.map_err(sync_db)?;
        append_in_tx(&mut tx,AuditAppend::new("DOCUMENT_VECTOR_SYNCED",job.job_id.to_string()).with_payload(json!({
            "doc_id":id,"revision_seq":seq,"archived":archive,"points_upserted":counts.points_upserted,
            "points_deactivated":counts.points_deactivated,"points_pruned":counts.points_pruned
        }))).await?;
        tx.commit().await.map_err(sync_db)?;
        guard.release_now().await.map_err(sync_db)?;
        Ok(true)
    }
}

async fn repair_if_superseded(pool: &PgPool, id: &str, seq: i64) -> Result<bool, TriageError> {
    let mut tx = pool.begin().await.map_err(sync_db)?;
    let (latest,version,archived):(i64,i32,bool)=sqlx::query_as("SELECT revision_seq,active_version,is_archived FROM sop_documents WHERE doc_id=$1 FOR SHARE")
        .bind(id).fetch_one(&mut *tx).await.map_err(sync_db)?;
    if latest != seq {
        let mut queued =
            enqueue_document(&mut tx, id, latest, (!archived).then_some(version)).await?;
        // A newer worker may already have written and still be waiting for
        // its acknowledgement. That job cannot fence this late write.
        if queued.job.status == crate::DurableJobStatus::Running {
            queued = crate::db::repositories::documents::enqueue_sync(
                &mut tx,
                queued.job.job_kind,
                format!("repair:{}", queued.job.idempotency_key),
                queued.job.payload,
            )
            .await?;
        }
        audit_repair(&mut tx, &queued).await?;
    }
    tx.commit().await.map_err(sync_db)?;
    Ok(latest != seq)
}

pub(crate) async fn audit_repair(
    tx: &mut Tx<'_>,
    outcome: &crate::EnqueueJobOutcome,
) -> Result<(), TriageError> {
    if outcome.inserted {
        append_in_tx(
            tx,
            AuditAppend::new(
                "CONSISTENCY_REPAIR_ENQUEUED",
                outcome.job.job_id.to_string(),
            )
            .with_payload(
                json!({"job_kind":outcome.job.job_kind.as_str(),"job_id":outcome.job.job_id}),
            ),
        )
        .await?;
    }
    Ok(())
}
const REPAIR_TICKS: usize = 3;
const MAX_SYNC_TICKS: usize = 200;
const LEGACY_MANUAL: &str = "LEGACY_PAYLOAD_MISSING_MANUAL_REINGEST";

#[derive(Debug, Clone, Copy)]
pub struct ConsistencySyncConfig {
    pub page_size: usize,
    pub max_pages_per_tick: usize,
    pub lease_ttl_secs: i32,
}

impl Default for ConsistencySyncConfig {
    fn default() -> Self {
        Self {
            page_size: 100,
            max_pages_per_tick: 100,
            lease_ttl_secs: 60,
        }
    }
}
impl ConsistencySyncConfig {
    pub fn tick_budget(self, total_docs: usize) -> usize {
        let capacity = self
            .page_size
            .saturating_mul(self.max_pages_per_tick)
            .max(1);
        let clean = total_docs.div_ceil(capacity).max(1);
        let dirty = clean.saturating_add(1);
        dirty
            .saturating_add(REPAIR_TICKS)
            .saturating_add(clean)
            .min(MAX_SYNC_TICKS)
    }
}

#[derive(Debug, Default, Clone, serde::Serialize, serde::Deserialize)]
pub struct ConsistencyOutcome {
    pub scanned_count: usize,
    pub drift_count: usize,
    pub unrepairable_drift_count: usize,
    pub pending_repairs: i64,
    pub converged: bool,
    pub truncated: bool,
    pub cap_exceeded: bool,
    #[serde(default)]
    pub busy: bool,
}

#[derive(Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
enum ScanPhase {
    #[default]
    Dirty,
    Drain,
    Clean,
}

/// Store pass boundaries and cumulative counts together with the keyset.
/// A partial clean pass can never be mistaken for an entire clean pass.
#[derive(Default, serde::Serialize, serde::Deserialize)]
struct SyncCursor {
    #[serde(default)]
    lease_token: Option<Uuid>,
    #[serde(default)]
    lease_expires_at: Option<DateTime<Utc>>,
    after: Option<String>,
    phase: ScanPhase,
    ticks: usize,
    budget: usize,
    #[serde(default)]
    last_pass: Option<ConsistencyOutcome>,
    #[serde(default)]
    interrupted: bool,
    outcome: ConsistencyOutcome,
}

#[derive(sqlx::FromRow)]
struct RegistryRow {
    doc_id: String,
    revision_seq: i64,
    active_version: i32,
    is_archived: bool,
    chunk_count: i32,
    content_sha256: Option<String>,
    has_payload: bool,
}

async fn pending_repairs(tx: &mut Tx<'_>) -> Result<i64, TriageError> {
    sqlx::query_scalar("SELECT count(*) FROM durable_jobs WHERE status IN ('queued','running')
        AND job_kind IN ('outbox_sop_revision_sync','outbox_sop_archive_sync','outbox_feedback_invalidate','outbox_feedback_kanban_escalate','outbox_hermes_eval_provenance')")
        .fetch_one(&mut **tx).await.map_err(sync_db)
}

fn invalid_cursor() -> TriageError {
    TriageError::new(TriageErrorCode::Internal, "invalid knowledge sync cursor")
}

#[derive(Clone, Copy)]
pub(crate) struct ConsistencyLease {
    cycle: Uuid,
    token: Uuid,
    ttl: chrono::Duration,
    expires_at: DateTime<Utc>,
}

fn lease_lost() -> TriageError {
    TriageError::new(
        TriageErrorCode::StageConflict,
        "knowledge consistency lease lost",
    )
}

async fn database_now(tx: &mut Tx<'_>) -> Result<DateTime<Utc>, TriageError> {
    sqlx::query_scalar("SELECT clock_timestamp()")
        .fetch_one(&mut **tx)
        .await
        .map_err(sync_db)
}

async fn lock_cursor(tx: &mut Tx<'_>) -> Result<(Uuid, SyncCursor, DateTime<Utc>), TriageError> {
    // Evaluate the clock outside the locking subquery, after any row wait.
    let (cycle, raw, now): (Uuid, Option<String>, DateTime<Utc>) = sqlx::query_as(
        "SELECT cycle_id,cursor_value,clock_timestamp() FROM (
            SELECT cycle_id,cursor_value FROM automation_sync_cursors
            WHERE sync_kind='knowledge_consistency_sync' FOR UPDATE
        ) AS locked_cursor",
    )
    .fetch_optional(&mut **tx)
    .await
    .map_err(sync_db)?
    .ok_or_else(lease_lost)?;
    let cursor = raw
        .as_deref()
        .map(serde_json::from_str)
        .transpose()
        .map_err(|_| invalid_cursor())?
        .unwrap_or_default();
    Ok((cycle, cursor, now))
}

async fn assert_lease_held_in_tx(
    tx: &mut Tx<'_>,
    expected_cycle: Uuid,
    expected_token: Uuid,
) -> Result<(SyncCursor, DateTime<Utc>), TriageError> {
    let (cycle, stored, now) = lock_cursor(tx).await?;
    if cycle != expected_cycle
        || stored.lease_token != Some(expected_token)
        || !stored.lease_expires_at.is_some_and(|exp| exp > now)
    {
        return Err(lease_lost());
    }
    Ok((stored, now))
}

// The row lock protects cycle and token until commit. Time can still advance
// during a uniqueness, row or audit-chain wait. Check it after the last write.
pub(crate) async fn commit_before_expiry(
    mut tx: Tx<'_>,
    expires_at: DateTime<Utc>,
) -> Result<(), TriageError> {
    if database_now(&mut tx).await? >= expires_at {
        tx.rollback().await.map_err(sync_db)?;
        return Err(lease_lost());
    }
    tx.commit().await.map_err(sync_db)
}

impl ConsistencyLease {
    pub(crate) async fn fence(self, tx: &mut Tx<'_>) -> Result<DateTime<Utc>, TriageError> {
        let (stored, _) = assert_lease_held_in_tx(tx, self.cycle, self.token).await?;
        stored.lease_expires_at.ok_or_else(lease_lost)
    }

    async fn store(self, tx: &mut Tx<'_>, cursor: &SyncCursor) -> Result<(), TriageError> {
        let raw = serde_json::to_string(cursor).map_err(|_| invalid_cursor())?;
        sqlx::query("UPDATE automation_sync_cursors SET cycle_id=$1,cursor_value=$2,updated_at=clock_timestamp()
            WHERE sync_kind='knowledge_consistency_sync'")
            .bind(self.cycle).bind(raw).execute(&mut **tx).await.map_err(sync_db)?;
        Ok(())
    }

    async fn renew(&mut self, pool: &PgPool, between_pages: bool) -> Result<(), TriageError> {
        if !between_pages {
            let now: DateTime<Utc> = sqlx::query_scalar("SELECT clock_timestamp()")
                .fetch_one(pool)
                .await
                .map_err(sync_db)?;
            if self.expires_at - now >= self.ttl / 3 {
                return Ok(());
            }
        }
        let mut tx = pool.begin().await.map_err(sync_db)?;
        let (mut stored, now) = assert_lease_held_in_tx(&mut tx, self.cycle, self.token).await?;
        let previous = stored.lease_expires_at.ok_or_else(lease_lost)?;
        self.expires_at = now + self.ttl;
        // Renew the persisted checkpoint only. A failed scan must retry its
        // entire uncommitted suffix, even if a renewal was already committed.
        stored.lease_expires_at = Some(self.expires_at);
        self.store(&mut tx, &stored).await?;
        commit_before_expiry(tx, previous).await
    }

    async fn release(self, pool: &PgPool) -> Result<(), TriageError> {
        let mut tx = pool.begin().await.map_err(sync_db)?;
        let (mut stored, _) = assert_lease_held_in_tx(&mut tx, self.cycle, self.token).await?;
        let expires = stored.lease_expires_at.take().ok_or_else(lease_lost)?;
        stored.lease_token = None;
        self.store(&mut tx, &stored).await?;
        commit_before_expiry(tx, expires).await
    }
}

impl AutomationService {
    pub async fn consistency_tick(
        &self,
        cfg: ConsistencySyncConfig,
    ) -> Result<ConsistencyOutcome, TriageError> {
        if cfg.page_size == 0
            || cfg.max_pages_per_tick == 0
            || cfg.page_size >= i64::MAX as usize
            || cfg.lease_ttl_secs <= 0
        {
            return Err(TriageError::new(
                TriageErrorCode::InvalidArgument,
                "invalid scan budget",
            ));
        }
        let pool = self.pool()?;
        let mut tx = pool.begin().await.map_err(sync_db)?;
        sqlx::query("INSERT INTO automation_sync_cursors(sync_kind,cycle_id,scanned_count,drift_count,updated_at)
            VALUES('knowledge_consistency_sync',$1,0,0,clock_timestamp()) ON CONFLICT DO NOTHING")
            .bind(Uuid::new_v4()).execute(&mut *tx).await.map_err(sync_db)?;
        let (mut cycle, mut cursor, now) = lock_cursor(&mut tx).await?;
        if cursor.lease_token.is_some() && cursor.lease_expires_at.ok_or_else(invalid_cursor)? > now
        {
            tx.commit().await.map_err(sync_db)?;
            return Ok(ConsistencyOutcome {
                busy: true,
                truncated: true,
                ..Default::default()
            });
        }
        let pending = pending_repairs(&mut tx).await?;
        if cursor.budget == 0 || cursor.outcome.cap_exceeded {
            cycle = Uuid::new_v4();
            let total: i64 = sqlx::query_scalar("SELECT count(*) FROM sop_documents")
                .fetch_one(&mut *tx)
                .await
                .map_err(sync_db)?;
            // Resume a capped partial pass at its last key. Require a fresh
            // whole clean pass afterwards, even if the remaining suffix is clean.
            let partial = cursor.after.is_some();
            cursor = SyncCursor {
                budget: cfg.tick_budget(total as usize),
                phase: if partial || pending > 0 {
                    ScanPhase::Dirty
                } else {
                    ScanPhase::Clean
                },
                after: cursor.after,
                outcome: if partial {
                    cursor.outcome
                } else {
                    ConsistencyOutcome::default()
                },
                ..Default::default()
            };
        }
        let ttl = chrono::Duration::seconds(i64::from(cfg.lease_ttl_secs));
        let lease = ConsistencyLease {
            cycle,
            token: Uuid::new_v4(),
            ttl,
            expires_at: database_now(&mut tx).await? + ttl,
        };
        cursor.lease_token = Some(lease.token);
        cursor.lease_expires_at = Some(lease.expires_at);
        cursor.outcome.cap_exceeded = false;
        lease.store(&mut tx, &cursor).await?;
        commit_before_expiry(tx, lease.expires_at).await?;

        let result = self.scan_and_finalize(cfg, lease, cursor, pending).await;
        if result.is_err() {
            if let Err(err) = lease.release(pool).await {
                tracing::warn!(%cycle,code=?err.code,"consistency lease release declined");
            }
        }
        result
    }

    async fn scan_and_finalize(
        &self,
        cfg: ConsistencySyncConfig,
        mut lease: ConsistencyLease,
        mut cursor: SyncCursor,
        pending: i64,
    ) -> Result<ConsistencyOutcome, TriageError> {
        let pool = self.pool()?;
        let cycle = lease.cycle;
        cursor.ticks += 1;

        // A repair appearing during a clean pass disqualifies that pass.
        // Finish its suffix before draining, without discarding the last key.
        if cursor.phase == ScanPhase::Clean && pending > 0 {
            cursor.interrupted = true;
        }
        if cursor.phase == ScanPhase::Drain && pending == 0 {
            cursor.phase = ScanPhase::Clean;
            cursor.after = None;
            cursor.last_pass = Some(std::mem::take(&mut cursor.outcome));
            cursor.interrupted = false;
        }
        if cursor.phase != ScanPhase::Drain {
            self.scan_pages(&mut lease, cfg, &mut cursor).await?;
            if cursor.after.is_none() {
                self.scan_feedback(&mut lease, &mut cursor.outcome).await?;
                lease.renew(pool, true).await?;
                cursor.outcome.drift_count += crate::SqlxHermesRepository::new(pool.clone())
                    .inspect_consistency_with_lease(Some(lease))
                    .await?;
            }
        }
        let mut tx = pool.begin().await.map_err(sync_db)?;
        let expires = lease.fence(&mut tx).await?;
        cursor.lease_token = None;
        cursor.lease_expires_at = None;
        let result = &mut cursor.outcome;
        result.pending_repairs = pending_repairs(&mut tx).await?;
        let finished = cursor.after.is_none() && cursor.phase != ScanPhase::Drain;
        result.converged = finished
            && cursor.phase == ScanPhase::Clean
            && !cursor.interrupted
            && result.drift_count == 0
            && result.unrepairable_drift_count == 0
            && result.pending_repairs == 0;
        if finished && !result.converged {
            cursor.phase = ScanPhase::Drain;
        }
        result.truncated = !result.converged;
        result.cap_exceeded = !result.converged && cursor.ticks >= cursor.budget;
        // Report the last observed unresolved counts if the cap fell before
        // this pass reached the drifting page. Keep the partial counters
        // independently so resumption never double counts those rows.
        let mut report = result.clone();
        if let Some(previous) = cursor
            .last_pass
            .as_ref()
            .filter(|_| result.cap_exceeded && !finished && result.drift_count == 0)
        {
            report.drift_count = previous.drift_count;
            report.unrepairable_drift_count = previous.unrepairable_drift_count;
        }
        if result.cap_exceeded {
            tracing::warn!(%cycle,ticks=cursor.ticks,drift=report.drift_count,pending=report.pending_repairs,"ConsistencySyncCapExceeded");
            append_in_tx(
                &mut tx,
                AuditAppend::new("CONSISTENCY_SYNC_CAP_EXCEEDED", cycle.to_string()).with_payload(
                    json!({"ticks":cursor.ticks,"budget":cursor.budget,"result":report}),
                ),
            )
            .await?;
        }
        let result = report;
        let value = if result.converged {
            None
        } else {
            Some(serde_json::to_string(&cursor).map_err(|_| invalid_cursor())?)
        };
        sqlx::query("UPDATE automation_sync_cursors SET cycle_id=$1,cursor_value=$2,scanned_count=$3,drift_count=$4,updated_at=clock_timestamp() WHERE sync_kind='knowledge_consistency_sync'")
            .bind(cycle).bind(value).bind(result.scanned_count as i64).bind(result.drift_count as i64).execute(&mut *tx).await.map_err(sync_db)?;
        commit_before_expiry(tx, expires).await?;
        Ok(result)
    }

    async fn scan_pages(
        &self,
        lease: &mut ConsistencyLease,
        cfg: ConsistencySyncConfig,
        cursor: &mut SyncCursor,
    ) -> Result<(), TriageError> {
        // Include archived rows. Unlike updated_at, doc_id is immutable and
        // repairs or promotions never move a row behind the paging boundary.
        let pool = self.pool()?;
        for page in 0..cfg.max_pages_per_tick {
            if page > 0 {
                lease.renew(pool, true).await?;
            }
            let rows=sqlx::query_as::<_,RegistryRow>("SELECT d.doc_id,d.revision_seq,d.active_version,d.is_archived,d.chunk_count,d.content_sha256,
                EXISTS(SELECT 1 FROM sop_revision_outbox_payloads p WHERE p.doc_id=d.doc_id AND p.revision_seq=d.revision_seq) AS has_payload
                FROM sop_documents d WHERE ($1::text IS NULL OR d.doc_id>$1) ORDER BY d.doc_id LIMIT $2")
                .bind(&cursor.after).bind(cfg.page_size as i64+1).fetch_all(pool).await.map_err(sync_db)?;
            let more = rows.len() > cfg.page_size;
            for doc in rows.into_iter().take(cfg.page_size) {
                lease.renew(pool, false).await?;
                self.inspect_registry_row(*lease, &doc, &mut cursor.outcome)
                    .await?;
                cursor.outcome.scanned_count += 1;
                cursor.after = Some(doc.doc_id);
            }
            if !more {
                cursor.after = None;
                break;
            }
        }
        Ok(())
    }

    async fn inspect_registry_row(
        &self,
        lease: ConsistencyLease,
        doc: &RegistryRow,
        out: &mut ConsistencyOutcome,
    ) -> Result<(), TriageError> {
        let id = &doc.doc_id;
        let versions = match self.vector_store.inspect_document_versions(id).await {
            Ok(v) => Some(v),
            Err(e) if e.code == sop_memory_rag::SopMemoryErrorCode::InvalidChunk => None,
            Err(e) => return Err(vector_failure(e)),
        };
        let version = (!doc.is_archived).then_some(doc.active_version);
        let edges_ok = self.temporal_memory.sop_edges_match(id, version).await?;
        let mut backfill = None;
        let vector_ok = match versions.as_deref() {
            Some([]) => doc.is_archived,
            Some([v]) if !doc.is_archived => {
                let integrity = i64::from(v.version) == i64::from(doc.active_version)
                    && Some(v.active_chunk_count) == usize::try_from(doc.chunk_count).ok()
                    && v.stored_vs_recomputed_mismatch_count == 0
                    && (!doc.has_payload
                        || (v.min_revision_seq == doc.revision_seq
                            && v.max_revision_seq == doc.revision_seq));
                if integrity && doc.content_sha256.is_none() && !doc.has_payload {
                    backfill = Some(&v.canonical_chunks_sha256);
                }
                integrity
                    && (backfill.is_some()
                        || doc.content_sha256.as_ref() == Some(&v.canonical_chunks_sha256))
            }
            _ => false,
        };
        if vector_ok && edges_ok && backfill.is_none() {
            return Ok(());
        }
        let mut tx = self.pool()?.begin().await.map_err(sync_db)?;
        let expires = lease.fence(&mut tx).await?;
        if let Some(hash) = backfill {
            let updated=sqlx::query("UPDATE sop_documents SET content_sha256=$3 WHERE doc_id=$1 AND revision_seq=$2 AND content_sha256 IS NULL")
                .bind(id).bind(doc.revision_seq).bind(hash).execute(&mut *tx).await.map_err(sync_db)?.rows_affected();
            if updated > 0 {
                append_in_tx(
                    &mut tx,
                    AuditAppend::new("LEGACY_HASH_BACKFILLED", "consistency")
                        .with_payload(json!({"doc_id":id,"revision_seq":doc.revision_seq})),
                )
                .await?;
            }
        }
        if !vector_ok || !edges_ok {
            out.drift_count += 1;
            if !doc.is_archived && !doc.has_payload {
                out.unrepairable_drift_count += 1;
                let description = truncate_chars(
                    &format!("{LEGACY_MANUAL} {}", scrub_secrets(id)),
                    crate::kanban::MAX_KANBAN_DESC_CHARS,
                );
                // Stable primary key, even across retries or concurrent scans.
                let key = sha256_hex(format!("legacy-reingest:{id}").as_bytes());
                sqlx::query("INSERT INTO kanban_cards(card_id,title,description,column_status,priority,card_kind)
                    VALUES($1::text::uuid,'Re-ingest SOP',$2,'awaiting_approval','high','sop_gap') ON CONFLICT(card_id) DO NOTHING")
                    .bind(&key[..32]).bind(description).execute(&mut *tx).await.map_err(sync_db)?;
                append_in_tx(
                    &mut tx,
                    AuditAppend::new(LEGACY_MANUAL, "consistency")
                        .with_payload(json!({"doc_id":id,"revision_seq":doc.revision_seq})),
                )
                .await?;
            } else {
                let queued = enqueue_document(&mut tx, id, doc.revision_seq, version).await?;
                audit_repair(&mut tx, &queued).await?;
            }
        }
        commit_before_expiry(tx, expires).await?;
        Ok(())
    }

    async fn scan_feedback(
        &self,
        lease: &mut ConsistencyLease,
        out: &mut ConsistencyOutcome,
    ) -> Result<(), TriageError> {
        let mut after: Option<Uuid> = None;
        let pool = self.pool()?;
        loop {
            lease.renew(pool, true).await?;
            let rows:Vec<(Uuid,Uuid,bool)>=sqlx::query_as("SELECT f.feedback_id,f.session_id,c.card_id IS NOT NULL
                FROM triage_feedback f LEFT JOIN kanban_cards c ON c.linked_feedback_id=f.feedback_id
                WHERE f.rating='unhelpful' AND ($1::uuid IS NULL OR f.feedback_id>$1) ORDER BY f.feedback_id LIMIT 100")
                .bind(after).fetch_all(pool).await.map_err(sync_db)?;
            if rows.is_empty() {
                break;
            }
            for (id, session, linked) in rows {
                lease.renew(pool, false).await?;
                after = Some(id);
                let active = self.temporal_memory.active_incident_exists(session).await?;
                if linked && !active {
                    continue;
                }
                out.drift_count += 1;
                let mut tx = pool.begin().await.map_err(sync_db)?;
                let expires = lease.fence(&mut tx).await?;
                for (kind, needed) in [
                    (Kind::OutboxFeedbackInvalidate, active),
                    (Kind::OutboxFeedbackKanbanEscalate, !linked),
                ] {
                    if needed {
                        let queued = enqueue_feedback(&mut tx, kind, id, session).await?;
                        audit_repair(&mut tx, &queued).await?;
                    }
                }
                commit_before_expiry(tx, expires).await?;
            }
        }
        Ok(())
    }
}
