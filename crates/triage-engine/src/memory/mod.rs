//! Bi-temporal knowledge graph & provenance memory (F7-graphiti-temporal-memory).
//!
//! Offline-first PostgreSQL canonical store with append-only provenance (`TemporalMemoryRepository`
//! intentionally exposes no delete method) plus optional pinned Graphiti HTTP sidecar sync.

pub mod graphiti_http;
pub mod repo_memory;
pub mod repo_postgres;
pub mod service;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use sop_core::SopSegment;
use uuid::Uuid;

use crate::db::PageCursor;
use crate::error::{TriageError, TriageErrorCode};

pub const MAX_SOURCE_REF_CHARS: usize = 256;
pub const MAX_SUMMARY_CHARS: usize = 2_000;
pub const MAX_CANONICAL_KEY_CHARS: usize = 256;
pub const MAX_DISPLAY_NAME_CHARS: usize = 256;
pub const MAX_FACT_CHARS: usize = 500;
pub const MAX_QUERY_CHARS: usize = 256;
pub const MAX_DOC_ID_CHARS: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum EpisodeKind {
    SopRevision,
    SopArchive,
    EvalProvenance,
    IncidentSummary,
}

impl EpisodeKind {
    pub fn as_str(self) -> &'static str {
        match self {
            EpisodeKind::SopRevision => "sop_revision",
            EpisodeKind::SopArchive => "sop_archive",
            EpisodeKind::EvalProvenance => "eval_provenance",
            EpisodeKind::IncidentSummary => "incident_summary",
        }
    }

    pub fn parse_str(raw: &str) -> Result<Self, TriageError> {
        match raw {
            "sop_revision" => Ok(EpisodeKind::SopRevision),
            "sop_archive" => Ok(EpisodeKind::SopArchive),
            "eval_provenance" => Ok(EpisodeKind::EvalProvenance),
            "incident_summary" => Ok(EpisodeKind::IncidentSummary),
            _ => Err(TriageError::new(
                TriageErrorCode::InvalidArgument,
                format!("unsupported episode_kind: {raw}"),
            )),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum EntityKind {
    SopDocument,
    ErrorCode,
    Component,
    Segment,
    SkillFile,
    EvalRun,
}

impl EntityKind {
    pub fn as_str(self) -> &'static str {
        match self {
            EntityKind::SopDocument => "sop_document",
            EntityKind::ErrorCode => "error_code",
            EntityKind::Component => "component",
            EntityKind::Segment => "segment",
            EntityKind::SkillFile => "skill_file",
            EntityKind::EvalRun => "eval_run",
        }
    }

    pub fn parse_str(raw: &str) -> Result<Self, TriageError> {
        match raw {
            "sop_document" => Ok(EntityKind::SopDocument),
            "error_code" => Ok(EntityKind::ErrorCode),
            "component" => Ok(EntityKind::Component),
            "segment" => Ok(EntityKind::Segment),
            "skill_file" => Ok(EntityKind::SkillFile),
            "eval_run" => Ok(EntityKind::EvalRun),
            _ => Err(TriageError::new(
                TriageErrorCode::InvalidArgument,
                format!("unsupported entity_kind: {raw}"),
            )),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TemporalRelation {
    AppliesToSegment,
    ReferencesErrorCode,
    TargetsComponent,
    Supersedes,
    ArchivedBy,
    EvaluatedSegment,
    ProposedSkillUpdate,
}

impl TemporalRelation {
    pub fn as_str(self) -> &'static str {
        match self {
            TemporalRelation::AppliesToSegment => "applies_to_segment",
            TemporalRelation::ReferencesErrorCode => "references_error_code",
            TemporalRelation::TargetsComponent => "targets_component",
            TemporalRelation::Supersedes => "supersedes",
            TemporalRelation::ArchivedBy => "archived_by",
            TemporalRelation::EvaluatedSegment => "evaluated_segment",
            TemporalRelation::ProposedSkillUpdate => "proposed_skill_update",
        }
    }

    pub fn parse_str(raw: &str) -> Result<Self, TriageError> {
        match raw {
            "applies_to_segment" => Ok(TemporalRelation::AppliesToSegment),
            "references_error_code" => Ok(TemporalRelation::ReferencesErrorCode),
            "targets_component" => Ok(TemporalRelation::TargetsComponent),
            "supersedes" => Ok(TemporalRelation::Supersedes),
            "archived_by" => Ok(TemporalRelation::ArchivedBy),
            "evaluated_segment" => Ok(TemporalRelation::EvaluatedSegment),
            "proposed_skill_update" => Ok(TemporalRelation::ProposedSkillUpdate),
            _ => Err(TriageError::new(
                TriageErrorCode::InvalidArgument,
                format!("unsupported temporal relation: {raw}"),
            )),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MemoryRoleAcl {
    AllOffice,
    AdminOnly,
}

impl MemoryRoleAcl {
    pub fn as_str(self) -> &'static str {
        match self {
            MemoryRoleAcl::AllOffice => "all_office",
            MemoryRoleAcl::AdminOnly => "admin_only",
        }
    }

    pub fn parse_str(raw: &str) -> Result<Self, TriageError> {
        match raw {
            "all_office" => Ok(MemoryRoleAcl::AllOffice),
            "admin_only" => Ok(MemoryRoleAcl::AdminOnly),
            _ => Err(TriageError::new(
                TriageErrorCode::InvalidArgument,
                format!("unsupported role_acl: {raw}"),
            )),
        }
    }
}

pub fn segment_as_str(segment: SopSegment) -> &'static str {
    match segment {
        SopSegment::Ebis => "EBIS",
        SopSegment::Retail => "RETAIL",
        SopSegment::Wibs => "WIBS",
        SopSegment::General => "GENERAL",
    }
}

pub fn parse_segment_str(raw: &str) -> Result<SopSegment, TriageError> {
    match raw {
        "EBIS" => Ok(SopSegment::Ebis),
        "RETAIL" => Ok(SopSegment::Retail),
        "WIBS" => Ok(SopSegment::Wibs),
        "GENERAL" => Ok(SopSegment::General),
        _ => Err(TriageError::new(
            TriageErrorCode::InvalidArgument,
            format!("unsupported segment: {raw}"),
        )),
    }
}

/// Truncates a string to at most `max_chars` Unicode scalar values.
pub fn truncate_chars(input: &str, max_chars: usize) -> String {
    input.chars().take(max_chars).collect()
}

/// Escapes SQL `ILIKE` wildcard characters (`\`, `%`, `_`) using `\` as the escape character
/// so NCX identifiers like `S_ORDER`, `CX_ACCOUNT`, and `EIM_ORDER` match literally.
pub fn escape_ilike_pattern(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            '\\' | '%' | '_' => {
                out.push('\\');
                out.push(ch);
            }
            other => out.push(other),
        }
    }
    out
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TemporalEpisode {
    pub episode_id: Uuid,
    pub episode_kind: EpisodeKind,
    pub segment: SopSegment,
    pub role_acl: MemoryRoleAcl,
    pub source_ref: String,
    pub summary: String,
    pub valid_at: DateTime<Utc>,
    pub created_at: DateTime<Utc>,
    pub sidecar_synced: bool,
    pub content_sha256: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct NewTemporalEntity {
    pub entity_kind: EntityKind,
    pub canonical_key: String,
    pub display_name: String,
    pub segment: SopSegment,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct NewTemporalEdge {
    pub source: NewTemporalEntity,
    pub target: NewTemporalEntity,
    pub relation: TemporalRelation,
    pub fact: String,
    pub doc_id: Option<String>,
    pub doc_version: Option<i32>,
    pub segment: SopSegment,
    pub role_acl: MemoryRoleAcl,
    pub valid_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordEpisodeInput {
    pub episode_id: Uuid,
    pub episode_kind: EpisodeKind,
    pub segment: SopSegment,
    pub role_acl: MemoryRoleAcl,
    pub source_ref: String,
    pub summary: String,
    pub valid_at: DateTime<Utc>,
    pub content_sha256: String,
    /// Replace prior SOP relationships and obsolete versions atomically.
    /// An archive also retires current-version incidents.
    pub invalidate_active_doc_id: Option<String>,
    pub edges: Vec<NewTemporalEdge>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordEpisodeOutcome {
    pub inserted: bool,
    pub episode_id: Uuid,
    pub invalidated_edges: u64,
    pub created_edges: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TemporalEdgeView {
    pub edge_id: Uuid,
    pub episode_id: Uuid,
    pub source_kind: EntityKind,
    pub source_key: String,
    pub source_name: String,
    pub target_kind: EntityKind,
    pub target_key: String,
    pub target_name: String,
    pub relation: TemporalRelation,
    pub fact: String,
    pub doc_id: Option<String>,
    pub doc_version: Option<i32>,
    pub segment: SopSegment,
    pub role_acl: MemoryRoleAcl,
    pub valid_at: DateTime<Utc>,
    pub invalid_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProvenanceFilter {
    pub q: Option<String>,
    pub segment: Option<SopSegment>,
    pub doc_id: Option<String>,
    pub as_of: DateTime<Utc>,
    pub include_invalid: bool,
    pub allow_admin_only: bool,
    pub limit: i64,
    pub cursor: Option<PageCursor>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EpisodeListFilter {
    pub episode_kind: Option<EpisodeKind>,
    pub segment: Option<SopSegment>,
    pub limit: i64,
    pub cursor: Option<PageCursor>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProvenancePage {
    pub items: Vec<TemporalEdgeView>,
    pub next_cursor: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EpisodePage {
    pub items: Vec<TemporalEpisode>,
    pub next_cursor: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
pub struct MemoryHealthCounts {
    pub active_edges: u64,
    pub invalidated_edges: u64,
    pub total_episodes: u64,
}

impl RecordEpisodeInput {
    fn retain_current_incidents(&mut self, active: impl Fn(&str) -> Option<i32>) {
        if self.episode_kind == EpisodeKind::IncidentSummary {
            self.edges
                .retain(|edge| match (&edge.doc_id, edge.doc_version) {
                    (Some(id), Some(version)) => active(id) == Some(version),
                    (None, None) => true,
                    _ => false,
                });
        }
    }
}

/// Append-only bi-temporal memory repository port (intentionally exposes no delete method).
#[async_trait]
pub trait TemporalMemoryRepository: Send + Sync {
    /// Verify live graph rows, independently of the episode delivery marker.
    async fn sop_edges_match(
        &self,
        _doc_id: &str,
        _version: Option<i32>,
    ) -> Result<bool, TriageError> {
        Err(TriageError::new(
            TriageErrorCode::DependencyUnavailable,
            "graph verification requires PostgreSQL",
        ))
    }
    async fn active_incident_exists(&self, _source_ref: &str) -> Result<bool, TriageError> {
        Err(TriageError::new(
            TriageErrorCode::DependencyUnavailable,
            "incident verification requires PostgreSQL",
        ))
    }
    async fn active_doc_version(&self, doc_id: &str) -> Result<Option<i32>, TriageError>;

    async fn record_episode(
        &self,
        input: RecordEpisodeInput,
    ) -> Result<RecordEpisodeOutcome, TriageError>;

    /// Only the durable outbox may write against a registry revision.
    /// Adapters without a transactional registry must fail closed.
    async fn record_sop_if_current(
        &self,
        _input: RecordEpisodeInput,
        _revision_seq: i64,
        _version: i32,
        _gap_codes: &[String],
    ) -> Result<RecordEpisodeOutcome, TriageError> {
        Err(TriageError::new(
            TriageErrorCode::DependencyUnavailable,
            "outbox requires a transactional SOP registry",
        ))
    }

    async fn mark_sidecar_synced(&self, episode_id: Uuid) -> Result<(), TriageError>;

    /// Soft-invalidates all active `temporal_edges` linked to any `incident_summary` episode
    /// matching `source_ref` (e.g. `session:<uuid>`), preserving append-only provenance.
    async fn invalidate_incident_edges_by_source_ref(
        &self,
        source_ref: &str,
        invalidated_at: DateTime<Utc>,
    ) -> Result<u64, TriageError>;

    /// Soft-invalidates active `no_sop_match` incident edges referencing any of `error_codes`
    /// when a new or revised SOP covering those codes becomes active (H6).
    async fn invalidate_no_sop_match_edges_for_codes(
        &self,
        _error_codes: &[String],
        _invalidated_at: DateTime<Utc>,
    ) -> Result<u64, TriageError> {
        Ok(0)
    }

    async fn query_provenance(
        &self,
        filter: ProvenanceFilter,
    ) -> Result<ProvenancePage, TriageError>;

    async fn list_episodes(&self, filter: EpisodeListFilter) -> Result<EpisodePage, TriageError>;

    async fn health_counts(&self) -> Result<MemoryHealthCounts, TriageError>;
}

pub use graphiti_http::{
    GraphitiSidecarClient, GraphitiSidecarConfig, DEFAULT_GRAPHITI_GROUP_ID,
    DEFAULT_GRAPHITI_TIMEOUT_MS, MAX_GRAPHITI_RESPONSE_BYTES, MAX_GRAPHITI_TIMEOUT_MS,
    MIN_GRAPHITI_TIMEOUT_MS,
};
pub use repo_memory::InMemoryTemporalMemoryRepository;
pub use repo_postgres::SqlxTemporalMemoryRepository;
pub use service::{
    extract_ncx_error_tokens, EvalProposalProvenance, EvalProvenanceSyncInput,
    IncidentSummarySyncInput, MemoryHealthReport, ProvenanceQueryInput, SopArchiveSyncInput,
    SopRevisionSyncInput, TemporalMemoryService,
};

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Duration;

    fn sample_entity(kind: EntityKind, key: &str, name: &str) -> NewTemporalEntity {
        NewTemporalEntity {
            entity_kind: kind,
            canonical_key: key.to_string(),
            display_name: name.to_string(),
            segment: SopSegment::Ebis,
        }
    }

    #[test]
    fn enum_and_ilike_helpers_roundtrip_and_escape_ncx_underscores() {
        for kind in [
            EpisodeKind::SopRevision,
            EpisodeKind::SopArchive,
            EpisodeKind::EvalProvenance,
            EpisodeKind::IncidentSummary,
        ] {
            assert_eq!(EpisodeKind::parse_str(kind.as_str()).expect("kind"), kind);
        }
        assert!(EpisodeKind::parse_str("invalid").is_err());

        for kind in [
            EntityKind::SopDocument,
            EntityKind::ErrorCode,
            EntityKind::Component,
            EntityKind::Segment,
            EntityKind::SkillFile,
            EntityKind::EvalRun,
        ] {
            assert_eq!(EntityKind::parse_str(kind.as_str()).expect("ek"), kind);
        }
        assert!(EntityKind::parse_str("invalid").is_err());

        for rel in [
            TemporalRelation::AppliesToSegment,
            TemporalRelation::ReferencesErrorCode,
            TemporalRelation::TargetsComponent,
            TemporalRelation::Supersedes,
            TemporalRelation::ArchivedBy,
            TemporalRelation::EvaluatedSegment,
            TemporalRelation::ProposedSkillUpdate,
        ] {
            assert_eq!(TemporalRelation::parse_str(rel.as_str()).expect("rel"), rel);
        }
        assert!(TemporalRelation::parse_str("invalid").is_err());

        for acl in [MemoryRoleAcl::AllOffice, MemoryRoleAcl::AdminOnly] {
            assert_eq!(MemoryRoleAcl::parse_str(acl.as_str()).expect("acl"), acl);
        }
        assert!(MemoryRoleAcl::parse_str("root").is_err());

        assert_eq!(escape_ilike_pattern("S_ORDER%\\1"), r"S\_ORDER\%\\1");
        assert_eq!(truncate_chars("abcdef", 3), "abc");
    }

    #[tokio::test]
    async fn in_memory_repository_enforces_idempotent_replay_bitemporal_as_of_and_acl() {
        let repo = InMemoryTemporalMemoryRepository::new();
        let t1 = Utc::now() - Duration::hours(2);
        let t2 = Utc::now() - Duration::hours(1);
        let doc_id = "sop-ebis-01";
        let sha1 = "1".repeat(64);
        let sha2 = "2".repeat(64);

        let v1_input = RecordEpisodeInput {
            episode_id: Uuid::new_v4(),
            episode_kind: EpisodeKind::SopRevision,
            segment: SopSegment::Ebis,
            role_acl: MemoryRoleAcl::AllOffice,
            source_ref: format!("doc:{doc_id}:v1"),
            summary: "SOP v1".to_string(),
            valid_at: t1,
            content_sha256: sha1.clone(),
            invalidate_active_doc_id: Some(doc_id.to_string()),
            edges: vec![NewTemporalEdge {
                source: sample_entity(EntityKind::SopDocument, "sop:sop-ebis-01:v1", "SOP v1"),
                target: sample_entity(EntityKind::ErrorCode, "err:SBL-EXL-00151", "SBL-EXL-00151"),
                relation: TemporalRelation::ReferencesErrorCode,
                fact: "SOP v1 handles SBL-EXL-00151 on S_ORDER".to_string(),
                doc_id: Some(doc_id.to_string()),
                doc_version: Some(1),
                segment: SopSegment::Ebis,
                role_acl: MemoryRoleAcl::AllOffice,
                valid_at: t1,
            }],
        };
        let r1 = repo.record_episode(v1_input.clone()).await.expect("v1");
        assert!(r1.inserted);
        assert_eq!(r1.created_edges, 1);

        // Identical replay must be a no-op and must NOT wipe active v1 edges.
        let replay = repo.record_episode(v1_input).await.expect("replay");
        assert!(!replay.inserted);
        assert_eq!(replay.invalidated_edges, 0);
        assert_eq!(repo.active_doc_version(doc_id).await.expect("ver"), Some(1));

        // v2 invalidates v1 and creates active v2 edge.
        let r2 = repo
            .record_episode(RecordEpisodeInput {
                episode_id: Uuid::new_v4(),
                episode_kind: EpisodeKind::SopRevision,
                segment: SopSegment::Ebis,
                role_acl: MemoryRoleAcl::AllOffice,
                source_ref: format!("doc:{doc_id}:v2"),
                summary: "SOP v2".to_string(),
                valid_at: t2,
                content_sha256: sha2,
                invalidate_active_doc_id: Some(doc_id.to_string()),
                edges: vec![NewTemporalEdge {
                    source: sample_entity(EntityKind::SopDocument, "sop:sop-ebis-01:v2", "SOP v2"),
                    target: sample_entity(EntityKind::SopDocument, "sop:sop-ebis-01:v1", "SOP v1"),
                    relation: TemporalRelation::Supersedes,
                    fact: "SOP v2 supersedes v1".to_string(),
                    doc_id: Some(doc_id.to_string()),
                    doc_version: Some(2),
                    segment: SopSegment::Ebis,
                    role_acl: MemoryRoleAcl::AllOffice,
                    valid_at: t2,
                }],
            })
            .await
            .expect("v2");
        assert!(r2.inserted);
        assert_eq!(r2.invalidated_edges, 1);
        assert_eq!(
            repo.active_doc_version(doc_id).await.expect("ver2"),
            Some(2)
        );

        // Admin-only episode must be invisible when allow_admin_only = false.
        let admin_ep = Uuid::new_v4();
        repo.record_episode(RecordEpisodeInput {
            episode_id: admin_ep,
            episode_kind: EpisodeKind::EvalProvenance,
            segment: SopSegment::Ebis,
            role_acl: MemoryRoleAcl::AdminOnly,
            source_ref: format!("eval_run:{admin_ep}"),
            summary: "internal eval".to_string(),
            valid_at: t2,
            content_sha256: "3".repeat(64),
            invalidate_active_doc_id: None,
            edges: vec![NewTemporalEdge {
                source: sample_entity(EntityKind::EvalRun, "eval_run:1", "Eval 1"),
                target: sample_entity(EntityKind::Segment, "seg:EBIS", "EBIS"),
                relation: TemporalRelation::EvaluatedSegment,
                fact: "Internal eval finding".to_string(),
                doc_id: None,
                doc_version: None,
                segment: SopSegment::Ebis,
                role_acl: MemoryRoleAcl::AdminOnly,
                valid_at: t2,
            }],
        })
        .await
        .expect("admin ep");
        repo.mark_sidecar_synced(admin_ep).await.expect("synced");

        // Point-in-time at t1 returns only v1 (even with include_invalid=true, future t2 excluded).
        let at_t1 = repo
            .query_provenance(ProvenanceFilter {
                q: None,
                segment: Some(SopSegment::Ebis),
                doc_id: Some(doc_id.to_string()),
                as_of: t1,
                include_invalid: true,
                allow_admin_only: false,
                limit: 10,
                cursor: None,
            })
            .await
            .expect("at t1");
        assert_eq!(at_t1.items.len(), 1);
        assert_eq!(at_t1.items[0].doc_version, Some(1));

        // At now, user_kantor sees only active v2 (not admin_only, not invalidated v1).
        let office_now = repo
            .query_provenance(ProvenanceFilter {
                q: None,
                segment: Some(SopSegment::Ebis),
                doc_id: None,
                as_of: Utc::now(),
                include_invalid: false,
                allow_admin_only: false,
                limit: 10,
                cursor: None,
            })
            .await
            .expect("office now");
        assert_eq!(office_now.items.len(), 1);
        assert_eq!(office_now.items[0].doc_version, Some(2));

        // Admin sees both active v2 and admin_only eval edge.
        let admin_now = repo
            .query_provenance(ProvenanceFilter {
                q: None,
                segment: Some(SopSegment::Ebis),
                doc_id: None,
                as_of: Utc::now(),
                include_invalid: false,
                allow_admin_only: true,
                limit: 10,
                cursor: None,
            })
            .await
            .expect("admin now");
        assert_eq!(admin_now.items.len(), 2);

        let counts = repo.health_counts().await.expect("counts");
        assert_eq!(counts.active_edges, 2);
        assert_eq!(counts.invalidated_edges, 1);
        assert_eq!(counts.total_episodes, 3);

        let eps = repo
            .list_episodes(EpisodeListFilter {
                episode_kind: Some(EpisodeKind::EvalProvenance),
                segment: None,
                limit: 10,
                cursor: None,
            })
            .await
            .expect("list eps");
        assert_eq!(eps.items.len(), 1);
        assert!(eps.items[0].sidecar_synced);
    }
}
