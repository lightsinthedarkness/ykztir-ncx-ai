//! Self-hosted non-DB knowledge automation service (F8 spec §3).
//!
//! Strictly advisory / non-DB per ADR-002: reads internal repositories only, paginates
//! safely across `MAX_PAGE_LIMIT = 100` up to 200 items, scrubs & truncates before SHA-256
//! hashing, and queues drafts in `automation_approvals` without ever auto-executing.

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

    /// Paginates active documents across `MAX_PAGE_LIMIT = 100` up to `MAX_AUTOMATION_SCAN_ITEMS` (200).
    async fn collect_active_documents(&self) -> Result<Vec<DocumentSummary>, TriageError> {
        let mut all = Vec::new();
        let mut cursor: Option<PageCursor> = None;
        let filter = DocumentFilter {
            include_archived: false,
            ..DocumentFilter::default()
        };
        while all.len() < MAX_AUTOMATION_SCAN_ITEMS {
            let remaining = MAX_AUTOMATION_SCAN_ITEMS.saturating_sub(all.len());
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
        all.truncate(MAX_AUTOMATION_SCAN_ITEMS);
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
        let docs = self.collect_active_documents().await?;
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
        let docs = self.collect_active_documents().await?;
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
            let expected = u32::try_from(doc.active_version).ok();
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
