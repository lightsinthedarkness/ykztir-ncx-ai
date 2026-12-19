//! In-memory fake for [`TemporalMemoryRepository`] used by offline unit and API tests.

use std::collections::HashMap;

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
        let now = Utc::now();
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
                valid_at: input.valid_at,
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
                    let clamped_invalid_at = if input.valid_at < edge.view.valid_at {
                        edge.view.valid_at
                    } else {
                        input.valid_at
                    };
                    edge.view.invalid_at = Some(clamped_invalid_at);
                    invalidated_edges = invalidated_edges.saturating_add(1);
                }
            }
        }

        let mut created_edges = 0u64;
        for edge in input.edges {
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
                    valid_at: edge.valid_at,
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
        let needle = filter.q.as_deref().map(str::to_lowercase);

        let state = self.state.lock().await;
        let mut rows: Vec<TemporalEdgeView> = state
            .edges
            .iter()
            .filter(|e| e.expired_at.is_none())
            .filter(|e| e.view.valid_at <= filter.as_of)
            .filter(|e| {
                if filter.include_invalid {
                    true
                } else {
                    e.view.invalid_at.is_none_or(|inv| inv > filter.as_of)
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
