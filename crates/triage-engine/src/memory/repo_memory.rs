//! In-memory fake for [`TemporalMemoryRepository`] used by offline unit and API tests.

use std::collections::{HashMap, HashSet};

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use sop_core::SopSegment;
use tokio::sync::Mutex;
use uuid::Uuid;

use crate::db::{clamp_limit, PageCursor};
use crate::error::TriageError;
use crate::memory::{
    EntityKind, EpisodeKind, EpisodeListFilter, EpisodePage, MemoryHealthCounts, MemoryRoleAcl,
    NewTemporalEntity, ProvenanceFilter, ProvenancePage, RecordEpisodeInput, RecordEpisodeOutcome,
    TemporalEdgeView, TemporalEpisode, TemporalMemoryRepository,
};

#[derive(Debug, Clone)]
struct StoredEntity {
    entity_id: Uuid,
    entity_kind: EntityKind,
    canonical_key: String,
    display_name: String,
    segment: SopSegment,
}

#[derive(Debug, Clone)]
struct StoredEdge {
    episode_kind: EpisodeKind,
    view: TemporalEdgeView,
    expired_at: Option<DateTime<Utc>>,
}

#[derive(Default)]
struct State {
    active_versions: HashMap<String, i32>,
    episodes: Vec<TemporalEpisode>,
    episode_dedup: HashMap<(EpisodeKind, String, String), Uuid>,
    entities: HashMap<(EntityKind, String), StoredEntity>,
    edges: Vec<StoredEdge>,
}

/// Matches PostgreSQL `TIMESTAMPTZ` and `PageCursor` microsecond precision so sub-microsecond
/// ties cannot diverge between in-memory sorting and decoded cursor comparisons.
fn truncate_to_micros(ts: DateTime<Utc>) -> DateTime<Utc> {
    DateTime::from_timestamp_micros(ts.timestamp_micros()).unwrap_or(ts)
}

pub(crate) fn normalize_edge_fact(fact: &str) -> String {
    fact.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

#[derive(Default)]
pub struct InMemoryTemporalMemoryRepository {
    state: Mutex<State>,
}

impl InMemoryTemporalMemoryRepository {
    pub fn new() -> Self {
        Self::default()
    }

    fn upsert_entity(state: &mut State, input: &NewTemporalEntity) -> StoredEntity {
        let key = (input.entity_kind, input.canonical_key.clone());
        if let Some(existing) = state.entities.get(&key) {
            return existing.clone();
        }
        let created = StoredEntity {
            entity_id: Uuid::new_v4(),
            entity_kind: input.entity_kind,
            canonical_key: input.canonical_key.clone(),
            display_name: input.display_name.clone(),
            segment: input.segment,
        };
        state.entities.insert(key, created.clone());
        created
    }
}

#[async_trait]
impl TemporalMemoryRepository for InMemoryTemporalMemoryRepository {
    async fn active_doc_version(&self, doc_id: &str) -> Result<Option<i32>, TriageError> {
        Ok(self.state.lock().await.active_versions.get(doc_id).copied())
    }

    async fn record_episode(
        &self,
        mut input: RecordEpisodeInput,
    ) -> Result<RecordEpisodeOutcome, TriageError> {
        let mut state = self.state.lock().await;
        input.retain_current_incidents(|id| state.active_versions.get(id).copied());
        let version = input.edges.first().and_then(|e| e.doc_version);
        let dedup_key = (
            input.episode_kind,
            input.source_ref.clone(),
            input.content_sha256.clone(),
        );
        let now = truncate_to_micros(Utc::now());
        let episode_valid_at = truncate_to_micros(input.valid_at);
        let existing = state.episode_dedup.get(&dedup_key).copied();
        if let Some(id) = existing {
            // A rollback may need to rebuild a previously invalidated SOP.
            // Never resurrect incident edges on replay.
            if !matches!(
                input.episode_kind,
                EpisodeKind::SopRevision | EpisodeKind::SopArchive
            ) {
                return Ok(RecordEpisodeOutcome {
                    inserted: false,
                    episode_id: id,
                    invalidated_edges: 0,
                    created_edges: 0,
                });
            }
            input.episode_id = id;
        } else {
            state.episode_dedup.insert(dedup_key, input.episode_id);
            state.episodes.push(TemporalEpisode {
                episode_id: input.episode_id,
                episode_kind: input.episode_kind,
                segment: input.segment,
                role_acl: input.role_acl,
                source_ref: input.source_ref,
                summary: input.summary,
                valid_at: episode_valid_at,
                created_at: now,
                sidecar_synced: false,
                content_sha256: input.content_sha256,
            });
        }
        let mut invalidated_edges = 0u64;
        if let Some(ref doc_id) = input.invalidate_active_doc_id {
            match (input.episode_kind, version) {
                (EpisodeKind::SopRevision, Some(v)) => {
                    state.active_versions.insert(doc_id.clone(), v);
                }
                (EpisodeKind::SopArchive, _) => {
                    state.active_versions.remove(doc_id);
                }
                _ => {}
            }
            for edge in &mut state.edges {
                if edge.view.doc_id.as_deref() == Some(doc_id.as_str())
                    && edge.view.invalid_at.is_none()
                    && edge.expired_at.is_none()
                    && edge.view.episode_id != input.episode_id
                    && (input.episode_kind == EpisodeKind::SopArchive
                        || edge.view.doc_version != version
                        || edge.episode_kind == EpisodeKind::SopRevision)
                {
                    let clamped_invalid_at = if episode_valid_at < edge.view.valid_at {
                        edge.view.valid_at
                    } else {
                        episode_valid_at
                    };
                    edge.view.invalid_at = Some(clamped_invalid_at);
                    invalidated_edges = invalidated_edges.saturating_add(1);
                }
            }
        }

        let mut created_edges = 0u64;
        let mut seen_incident = if input.episode_kind == EpisodeKind::IncidentSummary {
            Some(HashSet::with_capacity(input.edges.len()))
        } else {
            None
        };
        for edge in input.edges {
            if let Some(ref mut seen) = seen_incident {
                let norm_fact = normalize_edge_fact(&edge.fact);
                let dedup_key = (
                    edge.source.entity_kind,
                    edge.source.canonical_key.clone(),
                    edge.target.entity_kind,
                    edge.target.canonical_key.clone(),
                    edge.relation,
                    norm_fact.clone(),
                    edge.segment,
                    edge.role_acl,
                );
                if !seen.insert(dedup_key) {
                    continue;
                }
                // Deduplication superseding follows write order: the latest committed write stays
                // active and prior rows remain append-only with `expired_at` set.
                for prior in &mut state.edges {
                    if prior.episode_kind == EpisodeKind::IncidentSummary
                        && prior.view.episode_id != input.episode_id
                        && prior.view.invalid_at.is_none()
                        && prior.expired_at.is_none()
                        && prior.view.source_kind == edge.source.entity_kind
                        && prior.view.source_key == edge.source.canonical_key
                        && prior.view.target_kind == edge.target.entity_kind
                        && prior.view.target_key == edge.target.canonical_key
                        && prior.view.relation == edge.relation
                        && prior.view.segment == edge.segment
                        && prior.view.role_acl == edge.role_acl
                        && normalize_edge_fact(&prior.view.fact) == norm_fact
                    {
                        prior.expired_at = Some(truncate_to_micros(now.max(prior.view.created_at)));
                    }
                }
            }
            if existing.is_some()
                && state.edges.iter().any(|e| {
                    e.view.episode_id == input.episode_id
                        && e.view.invalid_at.is_none()
                        && e.expired_at.is_none()
                        && e.view.source_kind == edge.source.entity_kind
                        && e.view.source_key == edge.source.canonical_key
                        && e.view.target_kind == edge.target.entity_kind
                        && e.view.target_key == edge.target.canonical_key
                        && e.view.relation == edge.relation
                })
            {
                continue;
            }
            let src = Self::upsert_entity(&mut state, &edge.source);
            let dst = Self::upsert_entity(&mut state, &edge.target);
            let _ = (src.entity_id, dst.entity_id, src.segment, dst.segment);
            state.edges.push(StoredEdge {
                episode_kind: input.episode_kind,
                view: TemporalEdgeView {
                    edge_id: Uuid::new_v4(),
                    episode_id: input.episode_id,
                    source_kind: src.entity_kind,
                    source_key: src.canonical_key,
                    source_name: src.display_name,
                    target_kind: dst.entity_kind,
                    target_key: dst.canonical_key,
                    target_name: dst.display_name,
                    relation: edge.relation,
                    fact: edge.fact,
                    doc_id: edge.doc_id,
                    doc_version: edge.doc_version,
                    segment: edge.segment,
                    role_acl: edge.role_acl,
                    valid_at: truncate_to_micros(edge.valid_at),
                    invalid_at: None,
                    created_at: now,
                },
                expired_at: None,
            });
            created_edges = created_edges.saturating_add(1);
        }

        Ok(RecordEpisodeOutcome {
            inserted: existing.is_none(),
            episode_id: input.episode_id,
            invalidated_edges,
            created_edges,
        })
    }

    async fn mark_sidecar_synced(&self, episode_id: Uuid) -> Result<(), TriageError> {
        let mut state = self.state.lock().await;
        if let Some(ep) = state
            .episodes
            .iter_mut()
            .find(|e| e.episode_id == episode_id)
        {
            ep.sidecar_synced = true;
        }
        Ok(())
    }

    async fn invalidate_incident_edges_by_source_ref(
        &self,
        source_ref: &str,
        invalidated_at: DateTime<Utc>,
    ) -> Result<u64, TriageError> {
        let invalidated_at = truncate_to_micros(invalidated_at);
        let mut state = self.state.lock().await;
        let matching_episodes: std::collections::HashSet<Uuid> = state
            .episodes
            .iter()
            .filter(|ep| {
                ep.episode_kind == EpisodeKind::IncidentSummary && ep.source_ref == source_ref
            })
            .map(|ep| ep.episode_id)
            .collect();
        if matching_episodes.is_empty() {
            return Ok(0);
        }
        let mut invalidated = 0u64;
        for edge in &mut state.edges {
            if matching_episodes.contains(&edge.view.episode_id)
                && edge.view.invalid_at.is_none()
                && edge.expired_at.is_none()
            {
                let clamped = if invalidated_at < edge.view.valid_at {
                    edge.view.valid_at
                } else {
                    invalidated_at
                };
                edge.view.invalid_at = Some(clamped);
                invalidated = invalidated.saturating_add(1);
            }
        }
        Ok(invalidated)
    }

    async fn invalidate_no_sop_match_edges_for_codes(
        &self,
        error_codes: &[String],
        invalidated_at: DateTime<Utc>,
    ) -> Result<u64, TriageError> {
        if error_codes.is_empty() {
            return Ok(0);
        }
        let invalidated_at = truncate_to_micros(invalidated_at);
        let target_keys: std::collections::HashSet<String> = error_codes
            .iter()
            .map(|code| format!("err:{code}"))
            .collect();
        let mut state = self.state.lock().await;
        let mut invalidated = 0u64;
        for edge in &mut state.edges {
            if edge.view.doc_id.is_none()
                && edge.view.invalid_at.is_none()
                && edge.expired_at.is_none()
                && edge.view.fact.starts_with("Unmatched incident (")
                && target_keys.contains(&edge.view.source_key)
            {
                let clamped = if invalidated_at < edge.view.valid_at {
                    edge.view.valid_at
                } else {
                    invalidated_at
                };
                edge.view.invalid_at = Some(clamped);
                invalidated = invalidated.saturating_add(1);
            }
        }
        Ok(invalidated)
    }

    async fn query_provenance(
        &self,
        filter: ProvenanceFilter,
    ) -> Result<ProvenancePage, TriageError> {
        let limit = usize::try_from(clamp_limit(filter.limit)).unwrap_or(20);
        let cursor_tuple = match &filter.cursor {
            Some(c) => Some((
                c.timestamp()?,
                Uuid::parse_str(&c.id).map_err(|_| {
                    crate::error::TriageError::new(
                        crate::error::TriageErrorCode::InvalidArgument,
                        "cursor edge_id is not a valid UUID",
                    )
                })?,
            )),
            None => None,
        };
        let as_of = truncate_to_micros(filter.as_of);
        let needle = filter.q.as_deref().map(str::to_lowercase);

        let state = self.state.lock().await;
        let mut rows: Vec<TemporalEdgeView> = state
            .edges
            .iter()
            .filter(|e| e.expired_at.is_none())
            .filter(|e| e.view.valid_at <= as_of)
            .filter(|e| {
                if filter.include_invalid {
                    true
                } else {
                    e.view.invalid_at.is_none_or(|inv| inv > as_of)
                }
            })
            .filter(|e| filter.allow_admin_only || e.view.role_acl == MemoryRoleAcl::AllOffice)
            .filter(|e| filter.segment.is_none_or(|seg| e.view.segment == seg))
            .filter(|e| {
                filter
                    .doc_id
                    .as_deref()
                    .is_none_or(|d| e.view.doc_id.as_deref() == Some(d))
            })
            .filter(|e| {
                needle.as_deref().is_none_or(|n| {
                    e.view.fact.to_lowercase().contains(n)
                        || e.view.source_key.to_lowercase().contains(n)
                        || e.view.source_name.to_lowercase().contains(n)
                        || e.view.target_key.to_lowercase().contains(n)
                        || e.view.target_name.to_lowercase().contains(n)
                })
            })
            .map(|e| e.view.clone())
            .collect();

        rows.sort_by(|a, b| {
            b.valid_at
                .cmp(&a.valid_at)
                .then_with(|| b.edge_id.cmp(&a.edge_id))
        });

        if let Some((cursor_ts, cursor_id)) = cursor_tuple {
            rows.retain(|r| {
                r.valid_at < cursor_ts || (r.valid_at == cursor_ts && r.edge_id < cursor_id)
            });
        }

        let has_more = rows.len() > limit;
        rows.truncate(limit);
        let next_cursor = if has_more {
            rows.last()
                .map(|last| PageCursor::new(last.valid_at, last.edge_id.to_string()).encode())
        } else {
            None
        };

        Ok(ProvenancePage {
            items: rows,
            next_cursor,
        })
    }

    async fn list_episodes(&self, filter: EpisodeListFilter) -> Result<EpisodePage, TriageError> {
        let limit = usize::try_from(clamp_limit(filter.limit)).unwrap_or(20);
        let cursor_tuple = match &filter.cursor {
            Some(c) => Some((
                c.timestamp()?,
                Uuid::parse_str(&c.id).map_err(|_| {
                    crate::error::TriageError::new(
                        crate::error::TriageErrorCode::InvalidArgument,
                        "cursor episode_id is not a valid UUID",
                    )
                })?,
            )),
            None => None,
        };

        let state = self.state.lock().await;
        let mut rows: Vec<TemporalEpisode> = state
            .episodes
            .iter()
            .filter(|e| filter.episode_kind.is_none_or(|k| e.episode_kind == k))
            .filter(|e| filter.segment.is_none_or(|s| e.segment == s))
            .cloned()
            .collect();

        rows.sort_by(|a, b| {
            b.created_at
                .cmp(&a.created_at)
                .then_with(|| b.episode_id.cmp(&a.episode_id))
        });

        if let Some((cursor_ts, cursor_id)) = cursor_tuple {
            rows.retain(|r| {
                r.created_at < cursor_ts || (r.created_at == cursor_ts && r.episode_id < cursor_id)
            });
        }

        let has_more = rows.len() > limit;
        rows.truncate(limit);
        let next_cursor = if has_more {
            rows.last()
                .map(|last| PageCursor::new(last.created_at, last.episode_id.to_string()).encode())
        } else {
            None
        };

        Ok(EpisodePage {
            items: rows,
            next_cursor,
        })
    }

    async fn health_counts(&self) -> Result<MemoryHealthCounts, TriageError> {
        let state = self.state.lock().await;
        let mut active_edges = 0u64;
        let mut invalidated_edges = 0u64;
        for edge in &state.edges {
            if edge.expired_at.is_some() {
                continue;
            }
            if edge.view.invalid_at.is_none() {
                active_edges = active_edges.saturating_add(1);
            } else {
                invalidated_edges = invalidated_edges.saturating_add(1);
            }
        }
        Ok(MemoryHealthCounts {
            active_edges,
            invalidated_edges,
            total_episodes: u64::try_from(state.episodes.len()).unwrap_or(u64::MAX),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::memory::{EntityKind, NewTemporalEdge, NewTemporalEntity, TemporalRelation};

    #[tokio::test]
    async fn query_provenance_cursor_handles_sub_microsecond_ties_across_page_boundary() {
        let repo = InMemoryTemporalMemoryRepository::new();
        let tied_ts = DateTime::parse_from_rfc3339("2026-12-28T10:00:00.123456789Z")
            .expect("rfc3339 timestamp")
            .with_timezone(&Utc);
        let entity = |key: &str| NewTemporalEntity {
            entity_kind: EntityKind::ErrorCode,
            canonical_key: key.to_string(),
            display_name: key.to_string(),
            segment: SopSegment::Ebis,
        };
        let edges: Vec<NewTemporalEdge> = (0..51)
            .map(|idx| NewTemporalEdge {
                source: entity(&format!("err:TIE-{idx:03}")),
                target: entity(&format!("err:DST-{idx:03}")),
                relation: TemporalRelation::ReferencesErrorCode,
                fact: format!("sub-microsecond tie edge {idx:03}"),
                doc_id: None,
                doc_version: None,
                segment: SopSegment::Ebis,
                role_acl: MemoryRoleAcl::AllOffice,
                valid_at: tied_ts,
            })
            .collect();
        repo.record_episode(RecordEpisodeInput {
            episode_id: Uuid::new_v4(),
            episode_kind: EpisodeKind::IncidentSummary,
            segment: SopSegment::Ebis,
            role_acl: MemoryRoleAcl::AllOffice,
            source_ref: "tie-fixture".to_string(),
            summary: "sub-microsecond tie pagination test".to_string(),
            valid_at: tied_ts,
            content_sha256: "a".repeat(64),
            invalidate_active_doc_id: None,
            edges,
        })
        .await
        .expect("record tied edges");

        let page1 = repo
            .query_provenance(ProvenanceFilter {
                segment: Some(SopSegment::Ebis),
                doc_id: None,
                q: None,
                as_of: tied_ts,
                allow_admin_only: true,
                include_invalid: false,
                limit: 50,
                cursor: None,
            })
            .await
            .expect("page 1");
        assert_eq!(page1.items.len(), 50);
        let cursor = page1
            .next_cursor
            .as_deref()
            .map(PageCursor::decode)
            .transpose()
            .expect("decode cursor")
            .expect("next_cursor present");
        let page2 = repo
            .query_provenance(ProvenanceFilter {
                segment: Some(SopSegment::Ebis),
                doc_id: None,
                q: None,
                as_of: tied_ts,
                allow_admin_only: true,
                include_invalid: false,
                limit: 50,
                cursor: Some(cursor),
            })
            .await
            .expect("page 2");
        assert_eq!(
            page2.items.len(),
            1,
            "row 51 sharing sub-microsecond .123456789 timestamp must not be skipped"
        );
        assert_eq!(
            page2.items[0].valid_at.timestamp_subsec_nanos(),
            123_456_000,
            "stored valid_at must be normalized to microsecond precision"
        );
        assert!(page2.next_cursor.is_none());
        let last_p1 = page1.items.last().expect("row 50").edge_id;
        let only_p2 = page2.items[0].edge_id;
        assert!(
            only_p2 < last_p1,
            "row 51 UUID must be strictly smaller than row 50 UUID"
        );
        let mut all_ids: Vec<Uuid> = page1
            .items
            .iter()
            .chain(page2.items.iter())
            .map(|e| e.edge_id)
            .collect();
        all_ids.sort();
        all_ids.dedup();
        assert_eq!(all_ids.len(), 51, "all 51 distinct edges must be returned");
    }

    #[tokio::test]
    async fn incident_summary_soft_expires_duplicate_active_edges_preserving_sop_and_history() {
        let repo = InMemoryTemporalMemoryRepository::new();
        let now = Utc::now();
        let doc_id = "ebis-sop-dedup";
        let doc_entity = NewTemporalEntity {
            entity_kind: EntityKind::SopDocument,
            canonical_key: format!("sop:{doc_id}:v1"),
            display_name: format!("{doc_id} v1"),
            segment: SopSegment::Ebis,
        };
        let seg_entity = NewTemporalEntity {
            entity_kind: EntityKind::Segment,
            canonical_key: "seg:EBIS".to_string(),
            display_name: "EBIS".to_string(),
            segment: SopSegment::Ebis,
        };
        let base_fact =
            format!("Incident verdict (grounded) in segment EBIS cited SOP {doc_id} v1");
        let make_edge = |fact: String| NewTemporalEdge {
            source: doc_entity.clone(),
            target: seg_entity.clone(),
            relation: TemporalRelation::AppliesToSegment,
            fact,
            doc_id: Some(doc_id.to_string()),
            doc_version: Some(1),
            segment: SopSegment::Ebis,
            role_acl: MemoryRoleAcl::AllOffice,
            valid_at: now,
        };

        // Seed matching sop_revision edge that must never be expired by incident summaries.
        let sop_ep = repo
            .record_episode(RecordEpisodeInput {
                episode_id: Uuid::new_v4(),
                episode_kind: EpisodeKind::SopRevision,
                segment: SopSegment::Ebis,
                role_acl: MemoryRoleAcl::AllOffice,
                source_ref: format!("doc:{doc_id}:v1"),
                summary: "sop revision baseline".to_string(),
                valid_at: now,
                content_sha256: "1".repeat(64),
                invalidate_active_doc_id: Some(doc_id.to_string()),
                edges: vec![make_edge(base_fact.clone())],
            })
            .await
            .expect("seed sop revision");
        assert!(sop_ep.inserted);

        let ep1 = Uuid::new_v4();
        let ep2 = Uuid::new_v4();
        let ep3 = Uuid::new_v4();
        let out1 = repo
            .record_episode(RecordEpisodeInput {
                episode_id: ep1,
                episode_kind: EpisodeKind::IncidentSummary,
                segment: SopSegment::Ebis,
                role_acl: MemoryRoleAcl::AllOffice,
                source_ref: "session:dedup-1".to_string(),
                summary: "incident 1".to_string(),
                valid_at: now,
                content_sha256: "2".repeat(64),
                invalidate_active_doc_id: None,
                edges: vec![make_edge(format!("  {base_fact}  "))],
            })
            .await
            .expect("incident 1");
        assert_eq!(out1.created_edges, 1);

        // Include an intra-call normalized duplicate differing only by whitespace and case.
        let out2 = repo
            .record_episode(RecordEpisodeInput {
                episode_id: ep2,
                episode_kind: EpisodeKind::IncidentSummary,
                segment: SopSegment::Ebis,
                role_acl: MemoryRoleAcl::AllOffice,
                source_ref: "session:dedup-2".to_string(),
                summary: "incident 2".to_string(),
                valid_at: now,
                content_sha256: "3".repeat(64),
                invalidate_active_doc_id: None,
                edges: vec![
                    make_edge(format!(
                        "\t{}\n",
                        base_fact.replace(' ', "   ").to_ascii_uppercase()
                    )),
                    make_edge(base_fact.clone()),
                ],
            })
            .await
            .expect("incident 2");
        assert_eq!(out2.created_edges, 1);

        let out3 = repo
            .record_episode(RecordEpisodeInput {
                episode_id: ep3,
                episode_kind: EpisodeKind::IncidentSummary,
                segment: SopSegment::Ebis,
                role_acl: MemoryRoleAcl::AllOffice,
                source_ref: "session:dedup-3".to_string(),
                summary: "incident 3".to_string(),
                valid_at: now,
                content_sha256: "4".repeat(64),
                invalidate_active_doc_id: None,
                edges: vec![make_edge(base_fact.clone())],
            })
            .await
            .expect("incident 3");
        assert_eq!(out3.created_edges, 1);

        {
            let state = repo.state.lock().await;
            let inc_edges: Vec<&StoredEdge> = state
                .edges
                .iter()
                .filter(|e| e.episode_kind == EpisodeKind::IncidentSummary)
                .collect();
            assert_eq!(
                inc_edges.len(),
                3,
                "all 3 incident edges must remain append-only"
            );
            let active_inc: Vec<&&StoredEdge> = inc_edges
                .iter()
                .filter(|e| e.view.invalid_at.is_none() && e.expired_at.is_none())
                .collect();
            assert_eq!(active_inc.len(), 1);
            assert_eq!(active_inc[0].view.episode_id, ep3);
            for old_ep in [ep1, ep2] {
                let row = inc_edges
                    .iter()
                    .find(|e| e.view.episode_id == old_ep)
                    .expect("prior incident preserved");
                assert!(row.view.invalid_at.is_none());
                let exp = row.expired_at.expect("prior duplicate soft-expired");
                assert!(exp >= row.view.created_at);
            }
            let sop_row = state
                .edges
                .iter()
                .find(|e| e.episode_kind == EpisodeKind::SopRevision)
                .expect("sop_revision preserved");
            assert!(sop_row.view.invalid_at.is_none());
            assert!(sop_row.expired_at.is_none());
        }

        let inv = repo
            .invalidate_incident_edges_by_source_ref("session:dedup-3", Utc::now())
            .await
            .expect("invalidate session 3");
        assert_eq!(inv, 1);

        let state = repo.state.lock().await;
        let active_inc_after = state
            .edges
            .iter()
            .filter(|e| {
                e.episode_kind == EpisodeKind::IncidentSummary
                    && e.view.invalid_at.is_none()
                    && e.expired_at.is_none()
            })
            .count();
        assert_eq!(active_inc_after, 0);
        let sop_row_after = state
            .edges
            .iter()
            .find(|e| e.episode_kind == EpisodeKind::SopRevision)
            .expect("sop_revision still present");
        assert!(sop_row_after.view.invalid_at.is_none());
        assert!(sop_row_after.expired_at.is_none());
    }

    #[tokio::test]
    async fn incident_summary_normalizes_unicode_whitespace_case_and_unnormalized_rows() {
        let repo = InMemoryTemporalMemoryRepository::new();
        let now = truncate_to_micros(Utc::now());
        let src = NewTemporalEntity {
            entity_kind: EntityKind::Segment,
            canonical_key: "seg:EBIS".to_string(),
            display_name: "EBIS".to_string(),
            segment: SopSegment::Ebis,
        };
        let dst = NewTemporalEntity {
            entity_kind: EntityKind::ErrorCode,
            canonical_key: "err:UNI-01".to_string(),
            display_name: "UNI-01".to_string(),
            segment: SopSegment::Ebis,
        };
        let make_edge = |fact: &str| NewTemporalEdge {
            source: src.clone(),
            target: dst.clone(),
            relation: TemporalRelation::ReferencesErrorCode,
            fact: fact.to_string(),
            doc_id: None,
            doc_version: None,
            segment: SopSegment::Ebis,
            role_acl: MemoryRoleAcl::AllOffice,
            valid_at: now,
        };
        let record_fact = |seed: char, fact: &str| RecordEpisodeInput {
            episode_id: Uuid::new_v4(),
            episode_kind: EpisodeKind::IncidentSummary,
            segment: SopSegment::Ebis,
            role_acl: MemoryRoleAcl::AllOffice,
            source_ref: format!("session:uni-{seed}"),
            summary: format!("unicode norm {seed}"),
            valid_at: now,
            content_sha256: seed.to_string().repeat(64),
            invalidate_active_doc_id: None,
            edges: vec![make_edge(fact)],
        };

        // 1. Seed a pre-existing unnormalized stored row directly.
        let seeded_ep = Uuid::new_v4();
        let seeded_edge_id = Uuid::new_v4();
        {
            let mut state = repo.state.lock().await;
            state.edges.push(StoredEdge {
                episode_kind: EpisodeKind::IncidentSummary,
                view: TemporalEdgeView {
                    edge_id: seeded_edge_id,
                    episode_id: seeded_ep,
                    source_kind: src.entity_kind,
                    source_key: src.canonical_key.clone(),
                    source_name: src.display_name.clone(),
                    target_kind: dst.entity_kind,
                    target_key: dst.canonical_key.clone(),
                    target_name: dst.display_name.clone(),
                    relation: TemporalRelation::ReferencesErrorCode,
                    fact: "  A\u{00A0}\u{00A0}B  ".to_string(),
                    doc_id: None,
                    doc_version: None,
                    segment: SopSegment::Ebis,
                    role_acl: MemoryRoleAcl::AllOffice,
                    valid_at: now,
                    invalid_at: None,
                    created_at: now,
                },
                expired_at: None,
            });
        }

        // NBSP + ASCII control/tab/newline whitespace supersede the pre-existing unnormalized row.
        let r_nbsp = repo
            .record_episode(record_fact('1', "A\u{00A0}B"))
            .await
            .expect("nbsp");
        let r_ws = repo
            .record_episode(record_fact('2', "\tA  \n B\t"))
            .await
            .expect("ws");
        let r_low = repo
            .record_episode(record_fact('3', "a b"))
            .await
            .expect("lower");
        assert_eq!(
            (
                r_nbsp.created_edges,
                r_ws.created_edges,
                r_low.created_edges
            ),
            (1, 1, 1)
        );

        // Non-ASCII uppercase ("CAFÉ" / "ÜBER") collapses with lowercase ("café" / "über").
        let r_cafe_hi = repo
            .record_episode(record_fact('4', "CAFÉ"))
            .await
            .expect("CAFÉ");
        let r_cafe_lo = repo
            .record_episode(record_fact('5', "café"))
            .await
            .expect("café");
        let r_uber_hi = repo
            .record_episode(record_fact('6', "ÜBER"))
            .await
            .expect("ÜBER");
        let r_uber_lo = repo
            .record_episode(record_fact('7', "über"))
            .await
            .expect("über");
        assert_eq!(
            (
                r_cafe_hi.created_edges,
                r_cafe_lo.created_edges,
                r_uber_hi.created_edges,
                r_uber_lo.created_edges
            ),
            (1, 1, 1, 1)
        );

        let state = repo.state.lock().await;
        assert_eq!(
            state.edges.len(),
            8,
            "pre-seeded row plus 7 incident edges remain append-only"
        );
        let seeded_after = state
            .edges
            .iter()
            .find(|e| e.view.edge_id == seeded_edge_id)
            .expect("pre-seeded row preserved");
        assert!(
            seeded_after.expired_at.is_some(),
            "pre-existing unnormalized row must be soft-expired"
        );
        let mut active_facts: Vec<String> = state
            .edges
            .iter()
            .filter(|e| e.view.invalid_at.is_none() && e.expired_at.is_none())
            .map(|e| e.view.fact.clone())
            .collect();
        active_facts.sort();
        assert_eq!(active_facts, vec!["a b", "café", "über"]);
    }
}
