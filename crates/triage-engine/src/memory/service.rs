//! High-level bi-temporal memory orchestration service with centralized RBAC enforcement,
//! secret scrubbing, deterministic NCX token extraction, audit logging, and optional Graphiti
//! sidecar sync with mandatory graceful fallback to PostgreSQL.

use std::collections::BTreeSet;
use std::sync::Arc;

use chrono::{DateTime, Utc};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};
use sop_core::{scrub_secrets, SopSegment};
use uuid::Uuid;

use crate::audit::{AuditEvent, AuditEventKind, AuditSink};
use crate::auth::rbac::Role;
use crate::db::PageCursor;
use crate::error::{TriageError, TriageErrorCode};
use crate::memory::graphiti_http::GraphitiSidecarClient;
use crate::memory::{
    segment_as_str, truncate_chars, EntityKind, EpisodeKind, EpisodeListFilter, EpisodePage,
    MemoryRoleAcl, NewTemporalEdge, NewTemporalEntity, ProvenanceFilter, ProvenancePage,
    RecordEpisodeInput, RecordEpisodeOutcome, TemporalEpisode, TemporalMemoryRepository,
    TemporalRelation, MAX_CANONICAL_KEY_CHARS, MAX_DISPLAY_NAME_CHARS, MAX_DOC_ID_CHARS,
    MAX_FACT_CHARS, MAX_QUERY_CHARS, MAX_SOURCE_REF_CHARS, MAX_SUMMARY_CHARS,
};

pub const MAX_ERROR_TOKENS_PER_REVISION: usize = 32;
pub const MAX_PROMPT_PROVENANCE_ITEMS: usize = 5;
pub const MAX_PROMPT_PROVENANCE_CHARS: usize = 1_500;
const PROVENANCE_DEDUP_FETCH_LIMIT: i64 = 50;
const PROVENANCE_DEDUP_MAX_PAGES: usize = 10;
const INCIDENT_VERDICT_FACT_PREFIX: &str = "Incident verdict (";

fn normalize_provenance_key(value: &str) -> String {
    value
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase()
}
pub const MAX_INCIDENT_CITED_DOCS: usize = 5;
pub const MAX_INCIDENT_ERROR_CODES: usize = 8;
pub const MAX_INCIDENT_EDGES: usize = 32;
pub const MAX_INCIDENT_COMPONENT_CHARS: usize = 64;
pub const MAX_INCIDENT_EXCERPT_CHARS: usize = 600;

#[derive(Debug, Clone)]
pub struct SopRevisionSyncInput {
    pub doc_id: String,
    pub doc_version: i32,
    pub source_filename: String,
    pub segment: SopSegment,
    pub valid_from: DateTime<Utc>,
    pub allow_rollback: bool,
    pub chunk_texts: Vec<String>,
    pub actor_user_id: Option<Uuid>,
    pub request_id: Option<String>,
}

#[derive(Debug, Clone)]
pub struct SopArchiveSyncInput {
    pub doc_id: String,
    pub doc_version: Option<i32>,
    pub segment: SopSegment,
    pub archived_at: DateTime<Utc>,
    pub actor_user_id: Option<Uuid>,
    pub request_id: Option<String>,
}

#[derive(Debug, Clone)]
pub struct EvalProposalProvenance {
    pub proposal_id: Uuid,
    pub segment: SopSegment,
    pub target_path: String,
    pub branch_name: String,
    pub finding_count: usize,
}

#[derive(Debug, Clone)]
pub struct EvalProvenanceSyncInput {
    pub run_id: Uuid,
    pub evaluator_version: String,
    pub segments: Vec<SopSegment>,
    pub evaluated_count: usize,
    pub unmeasured_count: usize,
    pub proposals: Vec<EvalProposalProvenance>,
    pub valid_at: DateTime<Utc>,
}

/// Scrubbed episodic summary distilled automatically when a triage session reaches `VERDICT`
/// from `CONFIRM` (F10-u2-self-rag-feedback-memory, spec §5).
#[derive(Debug, Clone)]
pub struct IncidentSummarySyncInput {
    pub session_id: Uuid,
    pub segment: SopSegment,
    pub verdict_kind: crate::state::VerdictKind,
    pub symptom: Option<String>,
    pub component: Option<String>,
    pub error_codes: Vec<String>,
    pub cited_docs: Vec<(String, i32)>,
    pub reply_excerpt: String,
    pub valid_at: DateTime<Utc>,
    pub actor_user_id: Option<Uuid>,
    pub request_id: Option<String>,
}

#[derive(Debug, Clone)]
pub struct ProvenanceQueryInput {
    pub q: Option<String>,
    pub segment: Option<SopSegment>,
    pub doc_id: Option<String>,
    pub as_of: DateTime<Utc>,
    pub include_invalid: bool,
    pub limit: i64,
    pub cursor: Option<PageCursor>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct MemoryHealthReport {
    pub backend: String,
    pub sidecar_configured: bool,
    pub sidecar_reachable: bool,
    pub active_edges: u64,
    pub invalidated_edges: u64,
    pub total_episodes: u64,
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

fn is_token_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'-'
}

fn sanitize_single_line_component(raw: &str) -> Option<String> {
    let scrubbed = scrub_secrets(raw);
    let collapsed: String = scrubbed
        .chars()
        .map(|c| {
            if c.is_control() || c == '<' || c == '>' {
                ' '
            } else {
                c
            }
        })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let trimmed = collapsed.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(truncate_chars(trimmed, MAX_INCIDENT_COMPONENT_CHARS))
    }
}

/// Deterministic extractor for NCX error codes and Siebel/Oracle table identifiers
/// (`ORA-*`, `SBL-*`, `S_*`, `CX_*`, `EIM_*`), deduplicated and capped at 32 tokens.
pub fn extract_ncx_error_tokens(chunks: &[String]) -> Vec<String> {
    let mut seen = BTreeSet::new();
    for raw in chunks {
        let scrubbed = scrub_secrets(raw);
        let bytes = scrubbed.as_bytes();
        let mut i = 0;
        while i < bytes.len() {
            if is_token_char(bytes[i]) {
                let start = i;
                while i < bytes.len() && is_token_char(bytes[i]) {
                    i += 1;
                }
                let token = &scrubbed[start..i];
                let upper = token.to_ascii_uppercase();
                let is_match = (upper.starts_with("ORA-") && upper.len() >= 8)
                    || (upper.starts_with("SBL-") && upper.len() >= 9)
                    || (upper.starts_with("S_") && upper.len() >= 4)
                    || (upper.starts_with("CX_") && upper.len() >= 5)
                    || (upper.starts_with("EIM_") && upper.len() >= 6);
                if is_match && upper.len() <= 64 {
                    seen.insert(upper);
                    if seen.len() >= MAX_ERROR_TOKENS_PER_REVISION {
                        return seen.into_iter().collect();
                    }
                }
            } else {
                i += 1;
            }
        }
    }
    seen.into_iter().collect()
}

pub struct TemporalMemoryService {
    repo: Arc<dyn TemporalMemoryRepository>,
    audit: Arc<dyn AuditSink>,
    sidecar: Option<Arc<GraphitiSidecarClient>>,
}

impl TemporalMemoryService {
    pub fn new(
        repo: Arc<dyn TemporalMemoryRepository>,
        audit: Arc<dyn AuditSink>,
        sidecar: Option<Arc<GraphitiSidecarClient>>,
    ) -> Self {
        Self {
            repo,
            audit,
            sidecar,
        }
    }

    pub async fn sop_edges_match(
        &self,
        doc_id: &str,
        version: Option<i32>,
    ) -> Result<bool, TriageError> {
        self.repo.sop_edges_match(doc_id, version).await
    }
    pub async fn active_incident_exists(&self, session_id: Uuid) -> Result<bool, TriageError> {
        self.repo
            .active_incident_exists(&format!("session:{session_id}"))
            .await
    }

    pub fn backend_label(&self) -> &'static str {
        if self.sidecar.is_some() {
            "postgres+graphiti_sidecar"
        } else {
            "postgres"
        }
    }

    async fn best_effort_sidecar_sync(&self, episode: &TemporalEpisode) {
        let Some(ref sidecar) = self.sidecar else {
            return;
        };
        match sidecar.sync_episode(episode).await {
            Ok(()) => {
                if let Err(err) = self.repo.mark_sidecar_synced(episode.episode_id).await {
                    tracing::warn!(
                        episode_id = %episode.episode_id,
                        code = ?err.code,
                        "failed to mark temporal episode sidecar_synced"
                    );
                }
            }
            Err(err) => {
                tracing::warn!(
                    episode_id = %episode.episode_id,
                    code = ?err.code,
                    sidecar_fallback = true,
                    "graphiti sidecar sync failed; canonical postgres store remains authoritative"
                );
            }
        }
    }

    pub async fn record_sop_revision(
        &self,
        input: SopRevisionSyncInput,
    ) -> Result<RecordEpisodeOutcome, TriageError> {
        self.record_sop_revision_at(input, None).await
    }

    pub(crate) async fn record_sop_revision_at(
        &self,
        input: SopRevisionSyncInput,
        expected_seq: Option<i64>,
    ) -> Result<RecordEpisodeOutcome, TriageError> {
        let doc_id = truncate_chars(input.doc_id.trim(), MAX_DOC_ID_CHARS);
        let safe_filename = truncate_chars(&scrub_secrets(&input.source_filename), 180);
        let tokens = extract_ncx_error_tokens(&input.chunk_texts);
        let prev_active = self.repo.active_doc_version(&doc_id).await?;

        // Always include `valid_from` in `content_sha256` so identical replays of the same
        // revision remain idempotent no-ops, while rollbacks (v1->v2->v1), re-promotions
        // (v1->v2->v1->v2), and re-ingests after archive with a newer `valid_from` execute.
        let source_ref = match prev_active {
            Some(prev) if input.allow_rollback && prev != input.doc_version => truncate_chars(
                &format!("doc:{doc_id}:v{}:rollback_from_v{prev}", input.doc_version),
                MAX_SOURCE_REF_CHARS,
            ),
            _ => truncate_chars(
                &format!("doc:{doc_id}:v{}", input.doc_version),
                MAX_SOURCE_REF_CHARS,
            ),
        };

        let seg_str = segment_as_str(input.segment);
        let summary_raw = if tokens.is_empty() {
            format!(
                "SOP {doc_id} v{} ({safe_filename}) active for segment {seg_str}.",
                input.doc_version
            )
        } else {
            format!(
                "SOP {doc_id} v{} ({safe_filename}) active for segment {seg_str}; tokens: {}.",
                input.doc_version,
                tokens.join(", ")
            )
        };
        let summary = truncate_chars(&scrub_secrets(&summary_raw), MAX_SUMMARY_CHARS);
        let hash_input = format!(
            "{doc_id}|{}|{seg_str}|{safe_filename}|{}|{}",
            input.doc_version,
            tokens.join(","),
            input.valid_from.timestamp_micros()
        );
        let content_sha256 = sha256_hex(hash_input.as_bytes());

        let doc_entity = NewTemporalEntity {
            entity_kind: EntityKind::SopDocument,
            canonical_key: truncate_chars(
                &format!("sop:{doc_id}:v{}", input.doc_version),
                MAX_CANONICAL_KEY_CHARS,
            ),
            display_name: truncate_chars(
                &format!("{safe_filename} (v{})", input.doc_version),
                MAX_DISPLAY_NAME_CHARS,
            ),
            segment: input.segment,
        };
        let seg_entity = NewTemporalEntity {
            entity_kind: EntityKind::Segment,
            canonical_key: format!("seg:{seg_str}"),
            display_name: seg_str.to_string(),
            segment: input.segment,
        };

        let mut edges = Vec::with_capacity(tokens.len() + 2);
        edges.push(NewTemporalEdge {
            source: doc_entity.clone(),
            target: seg_entity,
            relation: TemporalRelation::AppliesToSegment,
            fact: truncate_chars(
                &format!(
                    "SOP {doc_id} v{} ({safe_filename}) applies to segment {seg_str}",
                    input.doc_version
                ),
                MAX_FACT_CHARS,
            ),
            doc_id: Some(doc_id.clone()),
            doc_version: Some(input.doc_version),
            segment: input.segment,
            role_acl: MemoryRoleAcl::AllOffice,
            valid_at: input.valid_from,
        });

        if let Some(prev_ver) = prev_active.filter(|&v| v != input.doc_version) {
            let prev_entity = NewTemporalEntity {
                entity_kind: EntityKind::SopDocument,
                canonical_key: truncate_chars(
                    &format!("sop:{doc_id}:v{prev_ver}"),
                    MAX_CANONICAL_KEY_CHARS,
                ),
                display_name: truncate_chars(
                    &format!("{doc_id} (v{prev_ver})"),
                    MAX_DISPLAY_NAME_CHARS,
                ),
                segment: input.segment,
            };
            edges.push(NewTemporalEdge {
                source: doc_entity.clone(),
                target: prev_entity,
                relation: TemporalRelation::Supersedes,
                fact: truncate_chars(
                    &format!("SOP {doc_id} v{} supersedes v{prev_ver}", input.doc_version),
                    MAX_FACT_CHARS,
                ),
                doc_id: Some(doc_id.clone()),
                doc_version: Some(input.doc_version),
                segment: input.segment,
                role_acl: MemoryRoleAcl::AllOffice,
                valid_at: input.valid_from,
            });
        }

        for token in &tokens {
            let err_entity = NewTemporalEntity {
                entity_kind: EntityKind::ErrorCode,
                canonical_key: truncate_chars(&format!("err:{token}"), MAX_CANONICAL_KEY_CHARS),
                display_name: truncate_chars(token, MAX_DISPLAY_NAME_CHARS),
                segment: input.segment,
            };
            edges.push(NewTemporalEdge {
                source: doc_entity.clone(),
                target: err_entity,
                relation: TemporalRelation::ReferencesErrorCode,
                fact: truncate_chars(
                    &format!(
                        "SOP {doc_id} v{} ({safe_filename}) references {token}",
                        input.doc_version
                    ),
                    MAX_FACT_CHARS,
                ),
                doc_id: Some(doc_id.clone()),
                doc_version: Some(input.doc_version),
                segment: input.segment,
                role_acl: MemoryRoleAcl::AllOffice,
                valid_at: input.valid_from,
            });
        }

        let episode_id = Uuid::new_v4();
        let episode = RecordEpisodeInput {
            episode_id,
            episode_kind: EpisodeKind::SopRevision,
            segment: input.segment,
            role_acl: MemoryRoleAcl::AllOffice,
            source_ref: source_ref.clone(),
            summary: summary.clone(),
            valid_at: input.valid_from,
            content_sha256: content_sha256.clone(),
            invalidate_active_doc_id: Some(doc_id.clone()),
            edges,
        };
        let outcome = if let Some(seq) = expected_seq {
            self.repo
                .record_sop_if_current(episode, seq, input.doc_version, &tokens)
                .await?
        } else {
            self.repo.record_episode(episode).await?
        };

        let mut invalidated_gaps = 0u64;
        if expected_seq.is_none() && !tokens.is_empty() {
            invalidated_gaps = self
                .repo
                .invalidate_no_sop_match_edges_for_codes(&tokens, input.valid_from)
                .await?;
        }

        if outcome.inserted {
            let _ = self
                .audit
                .append(AuditEvent {
                    kind: AuditEventKind::TemporalEpisodeRecorded,
                    actor_user_id: input.actor_user_id,
                    request_id: input.request_id,
                    detail: json!({
                        "episode_id": outcome.episode_id,
                        "episode_kind": "sop_revision",
                        "doc_id": doc_id,
                        "doc_version": input.doc_version,
                        "invalidated_edges": outcome.invalidated_edges.saturating_add(invalidated_gaps),
                        "created_edges": outcome.created_edges,
                    }),
                })
                .await;

            let ep = TemporalEpisode {
                episode_id: outcome.episode_id,
                episode_kind: EpisodeKind::SopRevision,
                segment: input.segment,
                role_acl: MemoryRoleAcl::AllOffice,
                source_ref,
                summary,
                valid_at: input.valid_from,
                created_at: Utc::now(),
                sidecar_synced: false,
                content_sha256,
            };
            self.best_effort_sidecar_sync(&ep).await;
        }
        Ok(outcome)
    }

    pub async fn record_sop_archive(
        &self,
        input: SopArchiveSyncInput,
    ) -> Result<RecordEpisodeOutcome, TriageError> {
        self.record_sop_archive_at(input, None).await
    }

    pub(crate) async fn record_sop_archive_at(
        &self,
        input: SopArchiveSyncInput,
        expected_seq: Option<i64>,
    ) -> Result<RecordEpisodeOutcome, TriageError> {
        let doc_id = truncate_chars(input.doc_id.trim(), MAX_DOC_ID_CHARS);
        let ver_label = input
            .doc_version
            .map(|v| format!("v{v}"))
            .unwrap_or_else(|| "active".to_string());
        // Gate G1 v2 minor #2: include version & timestamp discriminator so re-archiving
        // after re-ingestion is never suppressed by ON CONFLICT DO NOTHING.
        let source_ref = truncate_chars(
            &format!("archive:{doc_id}:{ver_label}"),
            MAX_SOURCE_REF_CHARS,
        );
        let summary = truncate_chars(
            &scrub_secrets(&format!(
                "SOP {doc_id} ({ver_label}) archived at {}.",
                input.archived_at.to_rfc3339()
            )),
            MAX_SUMMARY_CHARS,
        );
        let content_sha256 = sha256_hex(
            format!(
                "archive|{doc_id}|{ver_label}|{}",
                input.archived_at.timestamp_micros()
            )
            .as_bytes(),
        );
        let episode_id = Uuid::new_v4();
        let episode = RecordEpisodeInput {
            episode_id,
            episode_kind: EpisodeKind::SopArchive,
            segment: input.segment,
            role_acl: MemoryRoleAcl::AllOffice,
            source_ref: source_ref.clone(),
            summary: summary.clone(),
            valid_at: input.archived_at,
            content_sha256: content_sha256.clone(),
            invalidate_active_doc_id: Some(doc_id.clone()),
            edges: Vec::new(),
        };
        let outcome = if let Some(seq) = expected_seq {
            let version = input.doc_version.ok_or_else(|| {
                TriageError::new(TriageErrorCode::InvalidArgument, "missing archive version")
            })?;
            self.repo
                .record_sop_if_current(episode, seq, version, &[])
                .await?
        } else {
            self.repo.record_episode(episode).await?
        };

        if outcome.inserted {
            let _ = self
                .audit
                .append(AuditEvent {
                    kind: AuditEventKind::TemporalEpisodeRecorded,
                    actor_user_id: input.actor_user_id,
                    request_id: input.request_id,
                    detail: json!({
                        "episode_id": outcome.episode_id,
                        "episode_kind": "sop_archive",
                        "doc_id": doc_id,
                        "invalidated_edges": outcome.invalidated_edges,
                    }),
                })
                .await;

            let ep = TemporalEpisode {
                episode_id: outcome.episode_id,
                episode_kind: EpisodeKind::SopArchive,
                segment: input.segment,
                role_acl: MemoryRoleAcl::AllOffice,
                source_ref,
                summary,
                valid_at: input.archived_at,
                created_at: Utc::now(),
                sidecar_synced: false,
                content_sha256,
            };
            self.best_effort_sidecar_sync(&ep).await;
        }
        Ok(outcome)
    }

    pub(crate) fn eval_episode(input: &EvalProvenanceSyncInput) -> RecordEpisodeInput {
        let unique_segments: Vec<SopSegment> = {
            let mut set = Vec::new();
            for s in &input.segments {
                if !set.contains(s) {
                    set.push(*s);
                }
            }
            set
        };
        let ep_segment = if unique_segments.len() == 1 {
            unique_segments[0]
        } else {
            SopSegment::General
        };
        let source_ref =
            truncate_chars(&format!("eval_run:{}", input.run_id), MAX_SOURCE_REF_CHARS);
        let summary = truncate_chars(
            &scrub_secrets(&format!(
                "Hermes eval run {} ({}) evaluated {} sessions ({} unmeasured), created {} skill proposal(s).",
                input.run_id,
                input.evaluator_version,
                input.evaluated_count,
                input.unmeasured_count,
                input.proposals.len()
            )),
            MAX_SUMMARY_CHARS,
        );
        let content_sha256 = sha256_hex(
            format!(
                "eval|{}|{}|{}|{}|{}",
                input.run_id,
                input.evaluator_version,
                input.evaluated_count,
                input.unmeasured_count,
                input.proposals.len()
            )
            .as_bytes(),
        );

        let eval_entity = NewTemporalEntity {
            entity_kind: EntityKind::EvalRun,
            canonical_key: format!("eval_run:{}", input.run_id),
            display_name: truncate_chars(
                &format!("Eval run {} ({})", input.run_id, input.evaluator_version),
                MAX_DISPLAY_NAME_CHARS,
            ),
            segment: ep_segment,
        };

        let mut edges = Vec::new();
        for seg in &unique_segments {
            let seg_str = segment_as_str(*seg);
            edges.push(NewTemporalEdge {
                source: eval_entity.clone(),
                target: NewTemporalEntity {
                    entity_kind: EntityKind::Segment,
                    canonical_key: format!("seg:{seg_str}"),
                    display_name: seg_str.to_string(),
                    segment: *seg,
                },
                relation: TemporalRelation::EvaluatedSegment,
                fact: truncate_chars(
                    &format!(
                        "Hermes eval run {} evaluated segment {seg_str} ({} sessions)",
                        input.run_id, input.evaluated_count
                    ),
                    MAX_FACT_CHARS,
                ),
                doc_id: None,
                doc_version: None,
                segment: *seg,
                role_acl: MemoryRoleAcl::AdminOnly,
                valid_at: input.valid_at,
            });
        }

        for prop in &input.proposals {
            let skill_path = scrub_secrets(&prop.target_path);
            let branch = scrub_secrets(&prop.branch_name);
            edges.push(NewTemporalEdge {
                source: eval_entity.clone(),
                target: NewTemporalEntity {
                    entity_kind: EntityKind::SkillFile,
                    canonical_key: truncate_chars(
                        &format!("skill:{skill_path}"),
                        MAX_CANONICAL_KEY_CHARS,
                    ),
                    display_name: truncate_chars(&skill_path, MAX_DISPLAY_NAME_CHARS),
                    segment: prop.segment,
                },
                relation: TemporalRelation::ProposedSkillUpdate,
                fact: truncate_chars(
                    &format!(
                        "Proposal {} ({branch}) targets {skill_path} from {} finding(s)",
                        prop.proposal_id, prop.finding_count
                    ),
                    MAX_FACT_CHARS,
                ),
                doc_id: None,
                doc_version: None,
                segment: prop.segment,
                role_acl: MemoryRoleAcl::AdminOnly,
                valid_at: input.valid_at,
            });
        }

        RecordEpisodeInput {
            episode_id: Uuid::new_v4(),
            episode_kind: EpisodeKind::EvalProvenance,
            segment: ep_segment,
            role_acl: MemoryRoleAcl::AdminOnly,
            source_ref,
            summary,
            valid_at: input.valid_at,
            content_sha256,
            invalidate_active_doc_id: None,
            edges,
        }
    }

    pub async fn record_eval_provenance(
        &self,
        input: EvalProvenanceSyncInput,
    ) -> Result<RecordEpisodeOutcome, TriageError> {
        let request = Self::eval_episode(&input);
        let ep_segment = request.segment;
        let source_ref = request.source_ref.clone();
        let summary = request.summary.clone();
        let content_sha256 = request.content_sha256.clone();
        let outcome = self.repo.record_episode(request).await?;
        if outcome.inserted {
            let _ = self
                .audit
                .append(AuditEvent {
                    kind: AuditEventKind::TemporalEpisodeRecorded,
                    actor_user_id: None,
                    request_id: None,
                    detail: json!({
                        "episode_id": outcome.episode_id,
                        "episode_kind": "eval_provenance",
                        "run_id": input.run_id,
                        "created_edges": outcome.created_edges,
                    }),
                })
                .await;

            let ep = TemporalEpisode {
                episode_id: outcome.episode_id,
                episode_kind: EpisodeKind::EvalProvenance,
                segment: ep_segment,
                role_acl: MemoryRoleAcl::AdminOnly,
                source_ref,
                summary,
                valid_at: input.valid_at,
                created_at: Utc::now(),
                sidecar_synced: false,
                content_sha256,
            };
            self.best_effort_sidecar_sync(&ep).await;
        }
        Ok(outcome)
    }

    /// Distills a confirmed `VERDICT` triage outcome into an append-only F7 `incident_summary`
    /// episode (`all_office`) with strictly templated, injection-free graph edges and bounded fan-out.
    pub async fn sync_incident_summary(
        &self,
        input: IncidentSummarySyncInput,
    ) -> Result<RecordEpisodeOutcome, TriageError> {
        let seg_str = segment_as_str(input.segment);
        let verdict_str = input.verdict_kind.as_str();
        let source_ref = truncate_chars(
            &format!("session:{}", input.session_id),
            MAX_SOURCE_REF_CHARS,
        );

        let full_scrubbed_symptom = input
            .symptom
            .as_deref()
            .map(|s| scrub_secrets(s).trim().to_string())
            .filter(|s| !s.is_empty());
        let full_scrubbed_excerpt = scrub_secrets(&input.reply_excerpt).trim().to_string();

        let scrubbed_symptom = full_scrubbed_symptom
            .as_deref()
            .map(|s| truncate_chars(s, 300));
        let clean_component = input
            .component
            .as_deref()
            .and_then(sanitize_single_line_component);
        let scrubbed_excerpt = truncate_chars(&full_scrubbed_excerpt, MAX_INCIDENT_EXCERPT_CHARS);

        // Deduplicate & validate cited docs against DB CHECK bounds (doc_id <= 64, doc_version >= 1)
        // AND re-validate against the active version in temporal memory so a stale v1 citation is
        // never written as active after v2 became active (H6).
        let mut vetted_docs: Vec<(String, i32)> = Vec::new();
        let mut seen_docs = BTreeSet::new();
        for (raw_doc_id, ver) in &input.cited_docs {
            let trimmed = raw_doc_id.trim();
            if trimmed.is_empty() || *ver < 1 {
                continue;
            }
            let doc_id = truncate_chars(&scrub_secrets(trimmed), MAX_DOC_ID_CHARS);
            if doc_id.is_empty() {
                continue;
            }
            match self.repo.active_doc_version(&doc_id).await? {
                Some(active_ver) if active_ver == *ver => {}
                other => {
                    tracing::warn!(
                        doc_id = %doc_id,
                        cited_version = *ver,
                        active_version = ?other,
                        "skipping stale or unavailable cited SOP version in sync_incident_summary"
                    );
                    continue;
                }
            }
            if seen_docs.insert((doc_id.clone(), *ver)) {
                vetted_docs.push((doc_id, *ver));
                if vetted_docs.len() >= MAX_INCIDENT_CITED_DOCS {
                    break;
                }
            }
        }

        // Extract canonical NCX error/table tokens strictly from scrubbed user inputs and
        // router-extracted error codes — never from unverified LLM reply prose (monologue
        // poisoning prevention).
        let _ = full_scrubbed_excerpt;
        let mut token_sources = Vec::new();
        if let Some(sym) = &full_scrubbed_symptom {
            token_sources.push(sym.clone());
        }
        for code in &input.error_codes {
            token_sources.push(code.clone());
        }
        let mut vetted_codes = extract_ncx_error_tokens(&token_sources);
        vetted_codes.truncate(MAX_INCIDENT_ERROR_CODES);

        // Episode summary stays in temporal_episodes.summary (never interpolated into cross-user edge facts).
        let mut summary_parts = vec![format!(
            "Ringkasan insiden sesi {} ({seg_str}, verdict={verdict_str}).",
            input.session_id
        )];
        if let Some(comp) = &clean_component {
            summary_parts.push(format!("Komponen: {comp}."));
        }
        if let Some(sym) = &scrubbed_symptom {
            summary_parts.push(format!("Gejala: {sym}."));
        }
        if !vetted_codes.is_empty() {
            summary_parts.push(format!("Kode NCX: {}.", vetted_codes.join(", ")));
        }
        if !vetted_docs.is_empty() {
            let refs: Vec<String> = vetted_docs
                .iter()
                .map(|(doc, ver)| format!("{doc} v{ver}"))
                .collect();
            summary_parts.push(format!("Sitasi SOP: {}.", refs.join(", ")));
        }
        if !scrubbed_excerpt.is_empty() {
            summary_parts.push(format!("Ringkasan: {scrubbed_excerpt}"));
        }
        let summary = truncate_chars(&scrub_secrets(&summary_parts.join(" ")), MAX_SUMMARY_CHARS);
        let content_sha256 = sha256_hex(summary.as_bytes());

        let seg_entity = NewTemporalEntity {
            entity_kind: EntityKind::Segment,
            canonical_key: format!("seg:{seg_str}"),
            display_name: seg_str.to_string(),
            segment: input.segment,
        };

        // Build strictly templated edges from vetted identifiers only (capped at MAX_INCIDENT_EDGES).
        let mut edges = Vec::new();
        let mut push_edge = |edge: NewTemporalEdge| {
            if edges.len() < MAX_INCIDENT_EDGES {
                edges.push(edge);
            }
        };

        if !vetted_docs.is_empty() {
            for (doc_id, doc_version) in &vetted_docs {
                let doc_entity = NewTemporalEntity {
                    entity_kind: EntityKind::SopDocument,
                    canonical_key: truncate_chars(
                        &format!("sop:{doc_id}:v{doc_version}"),
                        MAX_CANONICAL_KEY_CHARS,
                    ),
                    display_name: truncate_chars(
                        &format!("{doc_id} v{doc_version}"),
                        MAX_DISPLAY_NAME_CHARS,
                    ),
                    segment: input.segment,
                };
                push_edge(NewTemporalEdge {
                    source: doc_entity.clone(),
                    target: seg_entity.clone(),
                    relation: TemporalRelation::AppliesToSegment,
                    fact: truncate_chars(
                        &format!(
                            "Incident verdict ({verdict_str}) in segment {seg_str} cited SOP {doc_id} v{doc_version}"
                        ),
                        MAX_FACT_CHARS,
                    ),
                    doc_id: Some(doc_id.clone()),
                    doc_version: Some(*doc_version),
                    segment: input.segment,
                    role_acl: MemoryRoleAcl::AllOffice,
                    valid_at: input.valid_at,
                });
                for code in &vetted_codes {
                    push_edge(NewTemporalEdge {
                        source: doc_entity.clone(),
                        target: NewTemporalEntity {
                            entity_kind: EntityKind::ErrorCode,
                            canonical_key: truncate_chars(
                                &format!("err:{code}"),
                                MAX_CANONICAL_KEY_CHARS,
                            ),
                            display_name: truncate_chars(code, MAX_DISPLAY_NAME_CHARS),
                            segment: input.segment,
                        },
                        relation: TemporalRelation::ReferencesErrorCode,
                        fact: truncate_chars(
                            &format!(
                                "Incident ({verdict_str}, {seg_str}) linked SOP {doc_id} v{doc_version} to {code}"
                            ),
                            MAX_FACT_CHARS,
                        ),
                        doc_id: Some(doc_id.clone()),
                        doc_version: Some(*doc_version),
                        segment: input.segment,
                        role_acl: MemoryRoleAcl::AllOffice,
                        valid_at: input.valid_at,
                    });
                }
                if let Some(comp) = &clean_component {
                    push_edge(NewTemporalEdge {
                        source: doc_entity,
                        target: NewTemporalEntity {
                            entity_kind: EntityKind::Component,
                            canonical_key: truncate_chars(
                                &format!("comp:{}", comp.to_ascii_lowercase()),
                                MAX_CANONICAL_KEY_CHARS,
                            ),
                            display_name: truncate_chars(comp, MAX_DISPLAY_NAME_CHARS),
                            segment: input.segment,
                        },
                        relation: TemporalRelation::TargetsComponent,
                        fact: truncate_chars(
                            &format!(
                                "Incident ({verdict_str}, {seg_str}) cited SOP {doc_id} v{doc_version} for component {comp}"
                            ),
                            MAX_FACT_CHARS,
                        ),
                        doc_id: Some(doc_id.clone()),
                        doc_version: Some(*doc_version),
                        segment: input.segment,
                        role_acl: MemoryRoleAcl::AllOffice,
                        valid_at: input.valid_at,
                    });
                }
            }
        } else {
            for code in &vetted_codes {
                push_edge(NewTemporalEdge {
                    source: NewTemporalEntity {
                        entity_kind: EntityKind::ErrorCode,
                        canonical_key: truncate_chars(
                            &format!("err:{code}"),
                            MAX_CANONICAL_KEY_CHARS,
                        ),
                        display_name: truncate_chars(code, MAX_DISPLAY_NAME_CHARS),
                        segment: input.segment,
                    },
                    target: seg_entity.clone(),
                    relation: TemporalRelation::AppliesToSegment,
                    fact: truncate_chars(
                        &format!(
                            "Unmatched incident ({verdict_str}) in segment {seg_str} reported error {code}"
                        ),
                        MAX_FACT_CHARS,
                    ),
                    doc_id: None,
                    doc_version: None,
                    segment: input.segment,
                    role_acl: MemoryRoleAcl::AllOffice,
                    valid_at: input.valid_at,
                });
            }
        }

        let episode_id = Uuid::new_v4();
        let outcome = self
            .repo
            .record_episode(RecordEpisodeInput {
                episode_id,
                episode_kind: EpisodeKind::IncidentSummary,
                segment: input.segment,
                role_acl: MemoryRoleAcl::AllOffice,
                source_ref: source_ref.clone(),
                summary: summary.clone(),
                valid_at: input.valid_at,
                content_sha256: content_sha256.clone(),
                invalidate_active_doc_id: None,
                edges,
            })
            .await?;

        if outcome.inserted {
            let _ = self
                .audit
                .append(AuditEvent {
                    kind: AuditEventKind::TemporalEpisodeRecorded,
                    actor_user_id: input.actor_user_id,
                    request_id: input.request_id,
                    detail: json!({
                        "episode_id": outcome.episode_id,
                        "episode_kind": "incident_summary",
                        "session_id": input.session_id,
                        "verdict_kind": verdict_str,
                        "created_edges": outcome.created_edges,
                    }),
                })
                .await;

            let ep = TemporalEpisode {
                episode_id: outcome.episode_id,
                episode_kind: EpisodeKind::IncidentSummary,
                segment: input.segment,
                role_acl: MemoryRoleAcl::AllOffice,
                source_ref,
                summary,
                valid_at: input.valid_at,
                created_at: Utc::now(),
                sidecar_synced: false,
                content_sha256,
            };
            self.best_effort_sidecar_sync(&ep).await;
        }
        Ok(outcome)
    }

    /// Soft-invalidates active `incident_summary` edges previously distilled from `session_id`
    /// (for example, when an operator rates a turn `unhelpful`) so flawed episodic recalls no
    /// longer pollute `prompt_provenance_lines` while preserving append-only audit history.
    pub async fn invalidate_incident_for_session(
        &self,
        session_id: Uuid,
        reason_code: Option<&str>,
        invalidated_at: DateTime<Utc>,
        actor_user_id: Option<Uuid>,
        request_id: Option<String>,
    ) -> Result<u64, TriageError> {
        let source_ref = truncate_chars(&format!("session:{session_id}"), MAX_SOURCE_REF_CHARS);
        let invalidated_edges = self
            .repo
            .invalidate_incident_edges_by_source_ref(&source_ref, invalidated_at)
            .await?;
        if invalidated_edges > 0 {
            let safe_reason = reason_code.map(|r| truncate_chars(&scrub_secrets(r), 64));
            let _ = self
                .audit
                .append(AuditEvent {
                    kind: AuditEventKind::TemporalEpisodeRecorded,
                    actor_user_id,
                    request_id,
                    detail: json!({
                        "action": "incident_edges_invalidated",
                        "session_id": session_id,
                        "reason_code": safe_reason,
                        "invalidated_edges": invalidated_edges,
                    }),
                })
                .await;
        }
        Ok(invalidated_edges)
    }

    /// Centralized RBAC-enforced provenance query used by both REST API and MCP tool #6.
    pub async fn query_provenance(
        &self,
        role: Role,
        query: ProvenanceQueryInput,
    ) -> Result<ProvenancePage, TriageError> {
        let q = match query.q {
            Some(raw) => {
                let trimmed = raw.trim();
                if trimmed.is_empty() {
                    None
                } else if trimmed.chars().count() > MAX_QUERY_CHARS {
                    return Err(TriageError::new(
                        TriageErrorCode::InvalidArgument,
                        format!("q must be at most {MAX_QUERY_CHARS} characters"),
                    ));
                } else {
                    Some(scrub_secrets(trimmed))
                }
            }
            None => None,
        };
        let doc_id = match query.doc_id {
            Some(raw) => {
                let trimmed = raw.trim();
                if trimmed.is_empty() {
                    None
                } else if trimmed.chars().count() > MAX_DOC_ID_CHARS {
                    return Err(TriageError::new(
                        TriageErrorCode::InvalidArgument,
                        format!("doc_id must be at most {MAX_DOC_ID_CHARS} characters"),
                    ));
                } else {
                    Some(trimmed.to_string())
                }
            }
            None => None,
        };

        let allow_admin_only = matches!(role, Role::AdminSop);
        self.repo
            .query_provenance(ProvenanceFilter {
                q,
                segment: query.segment,
                doc_id,
                as_of: query.as_of,
                include_invalid: query.include_invalid,
                allow_admin_only,
                limit: query.limit,
                cursor: query.cursor,
            })
            .await
    }

    /// Compact, scrubbed, office-safe active provenance lines for `TurnInput.temporal_provenance`.
    pub async fn prompt_provenance_lines(
        &self,
        segment: SopSegment,
        query_hint: Option<&str>,
        as_of: DateTime<Utc>,
    ) -> Vec<String> {
        // Always force UserKantor (`all_office`) for prompt context so admin_only eval metadata
        // never leaks into triage chat completions.
        let Some(hint) = query_hint
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| truncate_chars(s, MAX_QUERY_CHARS))
        else {
            // Never inject unrelated segment-wide recent incidents when no entity/doc hint exists.
            return Vec::new();
        };
        let mut out = Vec::new();
        let mut seen_triples = BTreeSet::new();
        let mut seen_verdict_docs = BTreeSet::new();
        let mut total_chars = 0usize;
        let mut cursor: Option<PageCursor> = None;

        for _ in 0..PROVENANCE_DEDUP_MAX_PAGES {
            if out.len() >= MAX_PROMPT_PROVENANCE_ITEMS {
                break;
            }
            let page = match self
                .query_provenance(
                    Role::UserKantor,
                    ProvenanceQueryInput {
                        q: Some(hint.clone()),
                        segment: Some(segment),
                        doc_id: None,
                        as_of,
                        include_invalid: false,
                        limit: PROVENANCE_DEDUP_FETCH_LIMIT,
                        cursor: cursor.clone(),
                    },
                )
                .await
            {
                Ok(p) => p,
                Err(_) => return out,
            };

            let mut items = page.items;
            items.sort_by(|a, b| {
                b.valid_at
                    .cmp(&a.valid_at)
                    .then_with(|| b.edge_id.cmp(&a.edge_id))
            });

            for edge in items {
                if out.len() >= MAX_PROMPT_PROVENANCE_ITEMS {
                    break;
                }
                let triple = (
                    normalize_provenance_key(&edge.fact),
                    normalize_provenance_key(&edge.source_key),
                    normalize_provenance_key(&edge.target_key),
                );
                if !seen_triples.insert(triple) {
                    continue;
                }
                if edge.relation == TemporalRelation::AppliesToSegment
                    && edge
                        .fact
                        .trim_start()
                        .starts_with(INCIDENT_VERDICT_FACT_PREFIX)
                {
                    let doc_key = normalize_provenance_key(
                        edge.doc_id.as_deref().unwrap_or(edge.source_key.as_str()),
                    );
                    if !seen_verdict_docs.insert(doc_key) {
                        continue;
                    }
                }
                let line = scrub_secrets(&format!(
                    "[{}] {} ({} -> {})",
                    edge.valid_at.format("%Y-%m-%d"),
                    edge.fact,
                    edge.source_key,
                    edge.target_key
                ));
                let line_len = line.chars().count();
                if total_chars.saturating_add(line_len) > MAX_PROMPT_PROVENANCE_CHARS {
                    return out;
                }
                total_chars = total_chars.saturating_add(line_len);
                out.push(line);
            }
            if out.len() >= MAX_PROMPT_PROVENANCE_ITEMS {
                break;
            }
            let Some(encoded_cursor) = page.next_cursor else {
                break;
            };
            match PageCursor::decode(&encoded_cursor) {
                Ok(next) => cursor = Some(next),
                Err(_) => break,
            }
        }
        out
    }

    pub async fn list_episodes(
        &self,
        filter: EpisodeListFilter,
    ) -> Result<EpisodePage, TriageError> {
        self.repo.list_episodes(filter).await
    }

    pub async fn health(&self) -> Result<MemoryHealthReport, TriageError> {
        let counts = self.repo.health_counts().await?;
        let sidecar_configured = self.sidecar.is_some();
        let sidecar_reachable = match &self.sidecar {
            Some(client) => client.health_check().await,
            None => false,
        };
        Ok(MemoryHealthReport {
            backend: self.backend_label().to_string(),
            sidecar_configured,
            sidecar_reachable,
            active_edges: counts.active_edges,
            invalidated_edges: counts.invalidated_edges,
            total_episodes: counts.total_episodes,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audit::InMemoryAuditSink;
    use crate::memory::graphiti_http::GraphitiSidecarConfig;
    use crate::memory::InMemoryTemporalMemoryRepository;
    use chrono::Duration;
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    #[test]
    fn extractor_finds_ncx_codes_and_caps_at_32() {
        let chunks = vec![
            "Error SBL-EXL-00151 and ORA-01403 on S_ORDER and CX_ORDER_ITEM via EIM_ORDER"
                .to_string(),
            "ignore short s_a and secret -storepass MyPass123".to_string(),
        ];
        let tokens = extract_ncx_error_tokens(&chunks);
        assert!(tokens.contains(&"SBL-EXL-00151".to_string()));
        assert!(tokens.contains(&"ORA-01403".to_string()));
        assert!(tokens.contains(&"S_ORDER".to_string()));
        assert!(tokens.contains(&"CX_ORDER_ITEM".to_string()));
        assert!(tokens.contains(&"EIM_ORDER".to_string()));
        assert!(!tokens.iter().any(|t| t.contains("MYPASS")));
    }

    #[tokio::test]
    async fn service_handles_v1_v2_rollback_archive_eval_and_sidecar_fallback() {
        let repo = Arc::new(InMemoryTemporalMemoryRepository::new());
        let audit = Arc::new(InMemoryAuditSink::default());
        let err_server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/episodes"))
            .respond_with(ResponseTemplate::new(503))
            .mount(&err_server)
            .await;
        let sidecar = Arc::new(
            GraphitiSidecarClient::new(GraphitiSidecarConfig {
                base_url: err_server.uri(),
                api_key: None,
                timeout_ms: 2_000,
                group_id: "ykztir-ncx-ai".to_string(),
            })
            .expect("sidecar"),
        );
        let svc = TemporalMemoryService::new(repo.clone(), audit.clone(), Some(sidecar));

        let t1 = Utc::now() - Duration::minutes(30);
        let t2 = Utc::now() - Duration::minutes(20);
        let t3 = Utc::now() - Duration::minutes(10);

        // v1 succeeds even though sidecar returns 503 (mandatory fallback to Postgres).
        let r1 = svc
            .record_sop_revision(SopRevisionSyncInput {
                doc_id: "sop-1".to_string(),
                doc_version: 1,
                source_filename: "SOP-EBIS.docx".to_string(),
                segment: SopSegment::Ebis,
                valid_from: t1,
                allow_rollback: false,
                chunk_texts: vec!["Check SBL-EXL-00151 on S_ORDER".to_string()],
                actor_user_id: None,
                request_id: None,
            })
            .await
            .expect("v1");
        assert!(r1.inserted);
        assert_eq!(r1.created_edges, 3); // applies_to_segment + 2 error codes

        // v2 invalidates v1 and creates supersedes edge sop:sop-1:v2 -> sop:sop-1:v1.
        let r2 = svc
            .record_sop_revision(SopRevisionSyncInput {
                doc_id: "sop-1".to_string(),
                doc_version: 2,
                source_filename: "SOP-EBIS-v2.docx".to_string(),
                segment: SopSegment::Ebis,
                valid_from: t2,
                allow_rollback: false,
                chunk_texts: vec!["Updated ORA-01403".to_string()],
                actor_user_id: None,
                request_id: None,
            })
            .await
            .expect("v2");
        assert!(r2.inserted);
        assert_eq!(r2.invalidated_edges, 3);

        // Identical-bytes rollback v2 -> v1 with allow_rollback=true succeeds!
        let r3 = svc
            .record_sop_revision(SopRevisionSyncInput {
                doc_id: "sop-1".to_string(),
                doc_version: 1,
                source_filename: "SOP-EBIS.docx".to_string(),
                segment: SopSegment::Ebis,
                valid_from: t3,
                allow_rollback: true,
                chunk_texts: vec!["Check SBL-EXL-00151 on S_ORDER".to_string()],
                actor_user_id: None,
                request_id: None,
            })
            .await
            .expect("rollback v1");
        assert!(r3.inserted);
        assert_eq!(repo.active_doc_version("sop-1").await.expect("v"), Some(1));

        // Eval provenance (admin_only) is invisible to UserKantor, visible to AdminSop.
        svc.record_eval_provenance(EvalProvenanceSyncInput {
            run_id: Uuid::new_v4(),
            evaluator_version: "f6-v1".to_string(),
            segments: vec![SopSegment::Ebis, SopSegment::Retail],
            evaluated_count: 5,
            unmeasured_count: 0,
            proposals: vec![EvalProposalProvenance {
                proposal_id: Uuid::new_v4(),
                segment: SopSegment::Ebis,
                target_path: "skills/ebis.md".to_string(),
                branch_name: "hermes/ebis-1".to_string(),
                finding_count: 3,
            }],
            valid_at: t3,
        })
        .await
        .expect("eval provenance");

        let office_eval = svc
            .query_provenance(
                Role::UserKantor,
                ProvenanceQueryInput {
                    q: Some("hermes/ebis-1".to_string()),
                    segment: None,
                    doc_id: None,
                    as_of: Utc::now(),
                    include_invalid: true,
                    limit: 10,
                    cursor: None,
                },
            )
            .await
            .expect("office eval");
        assert!(office_eval.items.is_empty());

        let admin_eval = svc
            .query_provenance(
                Role::AdminSop,
                ProvenanceQueryInput {
                    q: Some("hermes/ebis-1".to_string()),
                    segment: None,
                    doc_id: None,
                    as_of: Utc::now(),
                    include_invalid: true,
                    limit: 10,
                    cursor: None,
                },
            )
            .await
            .expect("admin eval");
        assert_eq!(admin_eval.items.len(), 1);

        // Archive invalidates all remaining active edges for sop-1.
        let arch = svc
            .record_sop_archive(SopArchiveSyncInput {
                doc_id: "sop-1".to_string(),
                doc_version: Some(1),
                segment: SopSegment::Ebis,
                archived_at: Utc::now(),
                actor_user_id: None,
                request_id: None,
            })
            .await
            .expect("archive");
        assert!(arch.inserted);
        assert!(arch.invalidated_edges >= 1);
        assert_eq!(repo.active_doc_version("sop-1").await.expect("none"), None);

        let health = svc.health().await.expect("health");
        assert_eq!(health.backend, "postgres+graphiti_sidecar");
        assert!(health.sidecar_configured);
        assert!(!health.sidecar_reachable);
        assert!(health.total_episodes >= 5);
    }

    #[tokio::test]
    async fn service_covers_32_token_cap_sidecar_200_empty_eval_and_prompt_fallback() {
        let many_tokens: Vec<String> = (1000..1050).map(|n| format!("ORA-0{n}")).collect();
        let extracted = extract_ncx_error_tokens(&[many_tokens.join(" ")]);
        assert_eq!(extracted.len(), MAX_ERROR_TOKENS_PER_REVISION);

        let ok_server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/episodes"))
            .respond_with(ResponseTemplate::new(200).set_body_string(r#"{"ok":true}"#))
            .mount(&ok_server)
            .await;
        Mock::given(method("GET"))
            .and(path("/healthcheck"))
            .respond_with(ResponseTemplate::new(200))
            .mount(&ok_server)
            .await;

        let repo = Arc::new(InMemoryTemporalMemoryRepository::new());
        let audit = Arc::new(InMemoryAuditSink::default());
        let sidecar = Arc::new(
            GraphitiSidecarClient::new(GraphitiSidecarConfig {
                base_url: ok_server.uri(),
                api_key: None,
                timeout_ms: 2_000,
                group_id: "ykztir-ncx-ai".to_string(),
            })
            .expect("sidecar"),
        );
        let svc = TemporalMemoryService::new(repo.clone(), audit, Some(sidecar));

        let now = Utc::now();
        let rev = svc
            .record_sop_revision(SopRevisionSyncInput {
                doc_id: "sop-ok-1".to_string(),
                doc_version: 1,
                source_filename: "SOP-WIBS.docx".to_string(),
                segment: SopSegment::Wibs,
                valid_from: now - Duration::minutes(5),
                allow_rollback: false,
                chunk_texts: vec!["Check SBL-EXL-00999".to_string()],
                actor_user_id: None,
                request_id: None,
            })
            .await
            .expect("rev");
        assert!(rev.inserted);

        // 0-finding eval run maps episode segment to GENERAL and marks sidecar_synced = true.
        svc.record_eval_provenance(EvalProvenanceSyncInput {
            run_id: Uuid::new_v4(),
            evaluator_version: "f6-v1".to_string(),
            segments: Vec::new(),
            evaluated_count: 0,
            unmeasured_count: 0,
            proposals: Vec::new(),
            valid_at: now,
        })
        .await
        .expect("empty eval");
        let eps = svc
            .list_episodes(EpisodeListFilter {
                episode_kind: Some(EpisodeKind::EvalProvenance),
                segment: Some(SopSegment::General),
                limit: 10,
                cursor: None,
            })
            .await
            .expect("eps");
        assert_eq!(eps.items.len(), 1);
        assert!(eps.items[0].sidecar_synced);

        let health = svc.health().await.expect("health");
        assert!(health.sidecar_reachable);

        // prompt_provenance_lines hits directly on matching hints and returns empty on misses
        // (preventing cross-session recency pollution).
        let direct = svc
            .prompt_provenance_lines(SopSegment::Wibs, Some("SBL-EXL-00999"), now)
            .await;
        assert!(!direct.is_empty());
        let fallback = svc
            .prompt_provenance_lines(SopSegment::Wibs, Some("unmatched free text"), now)
            .await;
        assert!(fallback.is_empty());
    }

    #[tokio::test]
    async fn invalidate_incident_for_session_scopes_to_session_incident_edges_and_is_idempotent() {
        let repo = Arc::new(InMemoryTemporalMemoryRepository::new());
        let audit = Arc::new(InMemoryAuditSink::default());
        let svc = TemporalMemoryService::new(repo.clone(), audit.clone(), None);
        let now = Utc::now();
        let sid_bad = Uuid::new_v4();
        let sid_good = Uuid::new_v4();

        for (doc_id, filename) in [
            ("doc-ebis-1", "SOP-EBIS-1.docx"),
            ("doc-ebis-2", "SOP-EBIS-2.docx"),
        ] {
            svc.record_sop_revision(SopRevisionSyncInput {
                doc_id: doc_id.to_string(),
                doc_version: 1,
                source_filename: filename.to_string(),
                segment: SopSegment::Ebis,
                valid_from: now - Duration::minutes(10),
                allow_rollback: false,
                chunk_texts: vec![format!("Prosedur {doc_id}")],
                actor_user_id: None,
                request_id: None,
            })
            .await
            .expect("seed active sop revision");
        }

        svc.sync_incident_summary(IncidentSummarySyncInput {
            session_id: sid_bad,
            segment: SopSegment::Ebis,
            verdict_kind: crate::state::VerdictKind::Grounded,
            symptom: Some("Error ORA-01017 pada login".to_string()),
            component: Some("EAIObjMgr".to_string()),
            error_codes: vec!["ORA-01017".to_string()],
            cited_docs: vec![("doc-ebis-1".to_string(), 1)],
            reply_excerpt: "Ringkasan buruk".to_string(),
            valid_at: now - Duration::minutes(2),
            actor_user_id: None,
            request_id: None,
        })
        .await
        .expect("sync bad");

        svc.sync_incident_summary(IncidentSummarySyncInput {
            session_id: sid_good,
            segment: SopSegment::Ebis,
            verdict_kind: crate::state::VerdictKind::Grounded,
            symptom: Some("Error ORA-01017 pada sesi lain".to_string()),
            component: None,
            error_codes: vec!["ORA-01017".to_string()],
            cited_docs: vec![("doc-ebis-2".to_string(), 1)],
            reply_excerpt: "Ringkasan baik".to_string(),
            valid_at: now - Duration::minutes(1),
            actor_user_id: None,
            request_id: None,
        })
        .await
        .expect("sync good");

        let invalidated = svc
            .invalidate_incident_for_session(sid_bad, Some("inaccurate"), now, None, None)
            .await
            .expect("invalidate");
        assert!(invalidated >= 2);

        // Idempotent second call invalidates 0 additional edges.
        let second = svc
            .invalidate_incident_for_session(sid_bad, Some("inaccurate"), now, None, None)
            .await
            .expect("second invalidate");
        assert_eq!(second, 0);

        // Good session edges remain active in recall; bad session edges are excluded.
        let recall = svc
            .prompt_provenance_lines(SopSegment::Ebis, Some("ORA-01017"), now)
            .await;
        assert!(recall.iter().any(|line| line.contains("doc-ebis-2")));
        assert!(!recall.iter().any(|line| line.contains("doc-ebis-1")));
    }

    #[tokio::test]
    async fn prompt_provenance_lines_deduplicates_spam_and_caps_verdict_echoes() {
        let repo = Arc::new(InMemoryTemporalMemoryRepository::new());
        let audit = Arc::new(InMemoryAuditSink::default());
        let svc = TemporalMemoryService::new(repo.clone(), audit, None);
        let now = Utc::now();

        // Older distinct SOP revision edge (beyond page 1's 50 rows) that must survive
        // behind 55 newer identical spam rows plus duplicate/distinct component edges.
        svc.record_sop_revision(SopRevisionSyncInput {
            doc_id: "ebis-spam-doc".to_string(),
            doc_version: 1,
            source_filename: "SOP-EBIS-SPAM.docx".to_string(),
            segment: SopSegment::Ebis,
            valid_from: now - Duration::days(15),
            allow_rollback: false,
            chunk_texts: vec!["Check SBL-EXL-00404".to_string()],
            actor_user_id: None,
            request_id: None,
        })
        .await
        .expect("seed sop revision");

        // 55 newer duplicate incident verdict episodes (> PROVENANCE_DEDUP_FETCH_LIMIT=50)
        // with identical (fact, source_key, target_key), pushing the SOP revision into page 2.
        for minutes_ago in (1..=55).rev() {
            svc.sync_incident_summary(IncidentSummarySyncInput {
                session_id: Uuid::new_v4(),
                segment: SopSegment::Ebis,
                verdict_kind: crate::state::VerdictKind::Grounded,
                symptom: Some("Order stuck".to_string()),
                component: None,
                error_codes: vec![],
                cited_docs: vec![("ebis-spam-doc".to_string(), 1)],
                reply_excerpt: format!("Replay {minutes_ago}"),
                valid_at: now - Duration::minutes(minutes_ago),
                actor_user_id: None,
                request_id: None,
            })
            .await
            .expect("sync duplicate incident");
        }
        // Non-verdict duplicate component edge across two different dates (must collapse to newest).
        for days_ago in [4_i64, 1_i64] {
            svc.sync_incident_summary(IncidentSummarySyncInput {
                session_id: Uuid::new_v4(),
                segment: SopSegment::Ebis,
                verdict_kind: crate::state::VerdictKind::Grounded,
                symptom: Some("EAI timeout".to_string()),
                component: Some("EAIObjMgr_enu".to_string()),
                error_codes: vec![],
                cited_docs: vec![("ebis-spam-doc".to_string(), 1)],
                reply_excerpt: format!("Dup component {days_ago}d"),
                valid_at: now - Duration::days(days_ago),
                actor_user_id: None,
                request_id: None,
            })
            .await
            .expect("sync duplicate component across dates");
        }
        // Distinct component edge + newest verdict label variant.
        svc.sync_incident_summary(IncidentSummarySyncInput {
            session_id: Uuid::new_v4(),
            segment: SopSegment::Ebis,
            verdict_kind: crate::state::VerdictKind::NoSopMatch,
            symptom: Some("Order stuck".to_string()),
            component: Some("WorkflowMgr".to_string()),
            error_codes: vec![],
            cited_docs: vec![("ebis-spam-doc".to_string(), 1)],
            reply_excerpt: "Variant verdict".to_string(),
            valid_at: now - Duration::seconds(30),
            actor_user_id: None,
            request_id: None,
        })
        .await
        .expect("sync variant verdict");

        let lines = svc
            .prompt_provenance_lines(SopSegment::Ebis, Some("ebis-spam-doc"), now)
            .await;
        assert_eq!(
            lines.len(),
            5,
            "expected all 5 distinct provenance slots filled: {lines:?}"
        );
        let verdict_lines: Vec<&String> = lines
            .iter()
            .filter(|line| line.contains("Incident verdict ("))
            .collect();
        assert_eq!(
            verdict_lines.len(),
            1,
            "duplicate/variant verdict echoes for one doc_id must collapse to 1: {lines:?}"
        );
        assert!(
            verdict_lines[0].contains("(no_sop_match)"),
            "dedup must retain the single newest verdict edge: {lines:?}"
        );
        let eai_lines: Vec<&String> = lines
            .iter()
            .filter(|line| line.contains("EAIObjMgr_enu"))
            .collect();
        assert_eq!(
            eai_lines.len(),
            1,
            "non-verdict component duplicate across dates must collapse to 1: {lines:?}"
        );
        assert!(
            eai_lines[0].contains(&(now - Duration::days(1)).format("%Y-%m-%d").to_string()),
            "component duplicate dedup must retain the newer date: {eai_lines:?}"
        );
        assert!(
            lines.iter().any(|line| line.contains("WorkflowMgr")),
            "distinct component edge must survive: {lines:?}"
        );
        assert!(
            lines
                .iter()
                .any(|line| line.contains("SOP-EBIS-SPAM.docx") && line.contains("applies to segment")),
            "older SOP revision (with source_filename) behind >50 duplicates must survive via bounded pagination: {lines:?}"
        );
        assert!(
            lines.iter().any(|line| line.contains("SBL-EXL-00404")),
            "underlying error-code edge behind >50 duplicates must survive via bounded pagination: {lines:?}"
        );
    }
}
