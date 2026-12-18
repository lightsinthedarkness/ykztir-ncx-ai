//! PostgreSQL `sqlx` adapter for [`TemporalMemoryRepository`].

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use sqlx::{PgPool, Postgres, QueryBuilder, Row, Transaction};
use uuid::Uuid;

use crate::db::{clamp_limit, map_db_error, PageCursor};
use crate::error::{TriageError, TriageErrorCode};
use crate::memory::{
    escape_ilike_pattern, parse_segment_str, segment_as_str, EntityKind, EpisodeKind,
    EpisodeListFilter, EpisodePage, MemoryHealthCounts, MemoryRoleAcl, NewTemporalEntity,
    ProvenanceFilter, ProvenancePage, RecordEpisodeInput, RecordEpisodeOutcome, TemporalEdgeView,
    TemporalEpisode, TemporalMemoryRepository, TemporalRelation,
};

#[derive(Debug, Clone)]
pub struct SqlxTemporalMemoryRepository {
    pool: PgPool,
}

impl SqlxTemporalMemoryRepository {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    async fn upsert_entity(
        tx: &mut Transaction<'_, Postgres>,
        entity: &NewTemporalEntity,
    ) -> Result<Uuid, TriageError> {
        let candidate_id = Uuid::new_v4();
        let row = sqlx::query(
            "INSERT INTO temporal_entities (entity_id, entity_kind, canonical_key, display_name, segment)
             VALUES ($1, $2, $3, $4, $5)
             ON CONFLICT (entity_kind, canonical_key)
             DO UPDATE SET display_name = temporal_entities.display_name
             RETURNING entity_id",
        )
        .bind(candidate_id)
        .bind(entity.entity_kind.as_str())
        .bind(&entity.canonical_key)
        .bind(&entity.display_name)
        .bind(segment_as_str(entity.segment))
        .fetch_one(&mut **tx)
        .await
        .map_err(|e| map_db_error("upsert temporal_entity", e))?;

        row.try_get("entity_id")
            .map_err(|e| map_db_error("read entity_id", e))
    }
}

#[async_trait]
impl TemporalMemoryRepository for SqlxTemporalMemoryRepository {
    async fn sop_edges_match(&self, id: &str, version: Option<i32>) -> Result<bool, TriageError> {
        sqlx::query_scalar("SELECT CASE WHEN $2::int IS NULL THEN count(*)=0 ELSE
            count(*) FILTER (WHERE ep.episode_kind='sop_revision' AND e.relation='applies_to_segment')>0
            AND bool_and(e.doc_version IS NOT DISTINCT FROM $2 AND src.canonical_key='sop:'||$1||':v'||$2::text) END
            FROM temporal_edges e JOIN temporal_entities src ON src.entity_id=e.source_entity_id
            JOIN temporal_entities dst ON dst.entity_id=e.target_entity_id
            JOIN temporal_episodes ep ON ep.episode_id=e.episode_id
            WHERE e.doc_id=$1 AND src.entity_kind='sop_document' AND e.invalid_at IS NULL AND e.expired_at IS NULL")
            .bind(id).bind(version).fetch_one(&self.pool).await.map_err(|e|map_db_error("inspect active SOP edges",e))
    }

    async fn active_incident_exists(&self, source_ref: &str) -> Result<bool, TriageError> {
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM temporal_edges e JOIN temporal_episodes ep USING(episode_id)
            WHERE ep.episode_kind='incident_summary' AND ep.source_ref=$1 AND e.invalid_at IS NULL AND e.expired_at IS NULL)")
            .bind(source_ref).fetch_one(&self.pool).await.map_err(|e|map_db_error("inspect incident edges",e))
    }
    async fn active_doc_version(&self, doc_id: &str) -> Result<Option<i32>, TriageError> {
        let row = sqlx::query(
            "SELECT active_version
             FROM sop_documents
             WHERE doc_id = $1
               AND is_archived = FALSE",
        )
        .bind(doc_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(|e| map_db_error("read active sop_documents version", e))?;

        match row {
            Some(r) => r
                .try_get("active_version")
                .map(Some)
                .map_err(|e| map_db_error("decode active sop_documents version", e)),
            None => Ok(None),
        }
    }

    async fn record_episode(
        &self,
        input: RecordEpisodeInput,
    ) -> Result<RecordEpisodeOutcome, TriageError> {
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|e| map_db_error("begin temporal episode tx", e))?;

        // Lock an identical episode on replay. Keep its active edges and
        // rebuild missing SOP relationships without duplicating history.
        let inserted_row = sqlx::query(
            "INSERT INTO temporal_episodes (
                 episode_id, episode_kind, segment, role_acl, source_ref, summary,
                 valid_at, content_sha256
             ) VALUES ($1, $2, $3, $4, $5, $6, $7, $8)
             ON CONFLICT (episode_kind, source_ref, content_sha256) DO NOTHING
             RETURNING episode_id",
        )
        .bind(input.episode_id)
        .bind(input.episode_kind.as_str())
        .bind(segment_as_str(input.segment))
        .bind(input.role_acl.as_str())
        .bind(&input.source_ref)
        .bind(&input.summary)
        .bind(input.valid_at)
        .bind(&input.content_sha256)
        .fetch_optional(&mut *tx)
        .await
        .map_err(|e| map_db_error("insert temporal_episode", e))?;

        let inserted = inserted_row.is_some();
        let episode_id: Uuid = if let Some(row) = inserted_row {
            row.try_get("episode_id")
                .map_err(|e| map_db_error("decode episode", e))?
        } else {
            let existing = sqlx::query_scalar(
                "SELECT episode_id FROM temporal_episodes
                WHERE episode_kind=$1 AND source_ref=$2 AND content_sha256=$3 FOR UPDATE",
            )
            .bind(input.episode_kind.as_str())
            .bind(&input.source_ref)
            .bind(&input.content_sha256)
            .fetch_one(&mut *tx)
            .await
            .map_err(|e| map_db_error("lock replayed episode", e))?;
            // Never resurrect an invalidated incident on replay.
            if !matches!(
                input.episode_kind,
                EpisodeKind::SopRevision | EpisodeKind::SopArchive | EpisodeKind::EvalProvenance
            ) {
                tx.commit()
                    .await
                    .map_err(|e| map_db_error("commit replay", e))?;
                return Ok(RecordEpisodeOutcome {
                    inserted: false,
                    episode_id: existing,
                    invalidated_edges: 0,
                    created_edges: 0,
                });
            }
            existing
        };

        // Step 2: invalidate ALL active edges for doc_id (handles both v1->v2 and rollback v2->v1).
        let invalidated_edges = if let Some(ref doc_id) = input.invalidate_active_doc_id {
            let res = sqlx::query(
                "UPDATE temporal_edges
                 SET invalid_at = GREATEST(valid_at, $2)
                 WHERE doc_id = $1
                   AND invalid_at IS NULL
                   AND expired_at IS NULL
                   AND episode_id <> $3
                   AND ($4 OR doc_version IS DISTINCT FROM $5 OR episode_id IN (SELECT episode_id FROM temporal_episodes WHERE episode_kind='sop_revision'))",
            )
            .bind(doc_id)
            .bind(input.valid_at)
            .bind(episode_id)
            .bind(inserted || input.episode_kind == EpisodeKind::SopArchive)
            .bind(input.edges.first().and_then(|edge|edge.doc_version))
            .execute(&mut *tx)
            .await
            .map_err(|e| map_db_error("invalidate prior temporal_edges", e))?;
            res.rows_affected()
        } else {
            0
        };

        if input.episode_kind == EpisodeKind::EvalProvenance {
            // Error-only runs have no edges on which to piggyback the entity upsert.
            let entity = NewTemporalEntity {
                entity_kind: EntityKind::EvalRun,
                canonical_key: input.source_ref.clone(),
                display_name: format!(
                    "Eval run {}",
                    input.source_ref.trim_start_matches("eval_run:")
                ),
                segment: input.segment,
            };
            let src = Self::upsert_entity(&mut tx, &entity).await?;
            if !inserted {
                sqlx::query("UPDATE temporal_episodes SET summary=$2,segment=$3,role_acl=$4 WHERE episode_id=$1")
                    .bind(episode_id).bind(&input.summary).bind(segment_as_str(input.segment)).bind(input.role_acl.as_str()).execute(&mut *tx).await.map_err(|e|map_db_error("repair eval episode",e))?;
                let expected: Vec<_> = input
                    .edges
                    .iter()
                    .map(|edge| {
                        serde_json::json!([
                            edge.relation.as_str(),
                            edge.target.canonical_key,
                            edge.fact,
                            edge.target.entity_kind.as_str()
                        ])
                    })
                    .collect();
                sqlx::query("UPDATE temporal_edges e SET invalid_at=greatest(e.valid_at,now()),expired_at=now()
                    FROM temporal_entities dst WHERE e.target_entity_id=dst.entity_id AND e.episode_id=$1 AND e.invalid_at IS NULL AND e.expired_at IS NULL
                    AND (e.source_entity_id<>$2 OR NOT EXISTS(SELECT FROM jsonb_array_elements($3::jsonb) x WHERE x.value=jsonb_build_array(e.relation,dst.canonical_key,e.fact,dst.entity_kind)))")
                    .bind(episode_id).bind(src).bind(serde_json::json!(expected)).execute(&mut *tx).await.map_err(|e|map_db_error("repair eval edges",e))?;
            }
        }
        // Step 3: upsert entities and insert new bi-temporal edges.
        let mut created_edges = 0u64;
        for edge in &input.edges {
            let src_id = Self::upsert_entity(&mut tx, &edge.source).await?;
            let dst_id = Self::upsert_entity(&mut tx, &edge.target).await?;
            if !inserted {
                let exists:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM temporal_edges WHERE episode_id=$1 AND source_entity_id=$2 AND target_entity_id=$3 AND relation=$4 AND invalid_at IS NULL AND expired_at IS NULL AND ($5::text IS NULL OR fact=$5))")
                    .bind(episode_id).bind(src_id).bind(dst_id).bind(edge.relation.as_str()).bind((input.episode_kind==EpisodeKind::EvalProvenance).then_some(edge.fact.as_str())).fetch_one(&mut *tx).await.map_err(|e|map_db_error("check replay edge",e))?;
                if exists {
                    continue;
                }
            }
            let edge_id = Uuid::new_v4();
            sqlx::query(
                "INSERT INTO temporal_edges (
                     edge_id, episode_id, source_entity_id, target_entity_id,
                     relation, fact, doc_id, doc_version, segment, role_acl, valid_at
                 ) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11)",
            )
            .bind(edge_id)
            .bind(episode_id)
            .bind(src_id)
            .bind(dst_id)
            .bind(edge.relation.as_str())
            .bind(&edge.fact)
            .bind(&edge.doc_id)
            .bind(edge.doc_version)
            .bind(segment_as_str(edge.segment))
            .bind(edge.role_acl.as_str())
            .bind(edge.valid_at)
            .execute(&mut *tx)
            .await
            .map_err(|e| map_db_error("insert temporal_edge", e))?;
            created_edges = created_edges.saturating_add(1);
        }

        tx.commit()
            .await
            .map_err(|e| map_db_error("commit temporal episode tx", e))?;

        Ok(RecordEpisodeOutcome {
            inserted,
            episode_id,
            invalidated_edges,
            created_edges,
        })
    }

    async fn mark_sidecar_synced(&self, episode_id: Uuid) -> Result<(), TriageError> {
        sqlx::query("UPDATE temporal_episodes SET sidecar_synced = TRUE WHERE episode_id = $1")
            .bind(episode_id)
            .execute(&self.pool)
            .await
            .map_err(|e| map_db_error("mark temporal_episode sidecar_synced", e))?;
        Ok(())
    }

    async fn invalidate_incident_edges_by_source_ref(
        &self,
        source_ref: &str,
        invalidated_at: DateTime<Utc>,
    ) -> Result<u64, TriageError> {
        let res = sqlx::query(
            "UPDATE temporal_edges e
             SET invalid_at = GREATEST(e.valid_at, $2)
             FROM temporal_episodes ep
             WHERE e.episode_id = ep.episode_id
               AND ep.episode_kind = 'incident_summary'
               AND ep.source_ref = $1
               AND e.invalid_at IS NULL
               AND e.expired_at IS NULL",
        )
        .bind(source_ref)
        .bind(invalidated_at)
        .execute(&self.pool)
        .await
        .map_err(|e| map_db_error("invalidate incident temporal_edges", e))?;
        Ok(res.rows_affected())
    }

    async fn invalidate_no_sop_match_edges_for_codes(
        &self,
        error_codes: &[String],
        invalidated_at: DateTime<Utc>,
    ) -> Result<u64, TriageError> {
        if error_codes.is_empty() {
            return Ok(0);
        }
        let keys: Vec<String> = error_codes
            .iter()
            .map(|code| format!("err:{code}"))
            .collect();
        let res = sqlx::query(
            "UPDATE temporal_edges e
             SET invalid_at = GREATEST(e.valid_at, $2)
             FROM temporal_entities src
             WHERE e.source_entity_id = src.entity_id
               AND e.doc_id IS NULL
               AND e.fact LIKE 'Unmatched incident (%'
               AND src.canonical_key = ANY($1)
               AND e.invalid_at IS NULL
               AND e.expired_at IS NULL",
        )
        .bind(&keys)
        .bind(invalidated_at)
        .execute(&self.pool)
        .await
        .map_err(|e| map_db_error("invalidate no_sop_match temporal_edges", e))?;
        Ok(res.rows_affected())
    }

    async fn query_provenance(
        &self,
        filter: ProvenanceFilter,
    ) -> Result<ProvenancePage, TriageError> {
        let limit = clamp_limit(filter.limit);
        let cursor_tuple = match &filter.cursor {
            Some(c) => {
                let ts = c.timestamp()?;
                let id = Uuid::parse_str(&c.id).map_err(|_| {
                    TriageError::new(
                        TriageErrorCode::InvalidArgument,
                        "cursor edge_id is not a valid UUID",
                    )
                })?;
                Some((ts, id))
            }
            None => None,
        };

        let mut qb: QueryBuilder<Postgres> = QueryBuilder::new(
            "SELECT e.edge_id, e.episode_id,
                    s.entity_kind AS source_kind, s.canonical_key AS source_key, s.display_name AS source_name,
                    t.entity_kind AS target_kind, t.canonical_key AS target_key, t.display_name AS target_name,
                    e.relation, e.fact, e.doc_id, e.doc_version, e.segment, e.role_acl,
                    e.valid_at, e.invalid_at, e.created_at
             FROM temporal_edges e
             JOIN temporal_entities s ON s.entity_id = e.source_entity_id
             JOIN temporal_entities t ON t.entity_id = e.target_entity_id
             WHERE e.expired_at IS NULL
               AND e.valid_at <= ",
        );
        qb.push_bind(filter.as_of);

        if !filter.include_invalid {
            qb.push(" AND (e.invalid_at IS NULL OR e.invalid_at > ");
            qb.push_bind(filter.as_of);
            qb.push(")");
        }
        if !filter.allow_admin_only {
            qb.push(" AND e.role_acl = 'all_office'");
        }
        if let Some(seg) = filter.segment {
            qb.push(" AND e.segment = ");
            qb.push_bind(segment_as_str(seg));
        }
        if let Some(ref doc_id) = filter.doc_id {
            qb.push(" AND e.doc_id = ");
            qb.push_bind(doc_id.clone());
        }
        if let Some(ref raw_q) = filter.q {
            let escaped = format!("%{}%", escape_ilike_pattern(raw_q));
            qb.push(" AND (e.fact ILIKE ");
            qb.push_bind(escaped.clone());
            qb.push(" ESCAPE '\\' OR s.canonical_key ILIKE ");
            qb.push_bind(escaped.clone());
            qb.push(" ESCAPE '\\' OR s.display_name ILIKE ");
            qb.push_bind(escaped.clone());
            qb.push(" ESCAPE '\\' OR t.canonical_key ILIKE ");
            qb.push_bind(escaped.clone());
            qb.push(" ESCAPE '\\' OR t.display_name ILIKE ");
            qb.push_bind(escaped);
            qb.push(" ESCAPE '\\')");
        }
        if let Some((cursor_ts, cursor_id)) = cursor_tuple {
            qb.push(" AND (e.valid_at, e.edge_id) < (");
            qb.push_bind(cursor_ts);
            qb.push(", ");
            qb.push_bind(cursor_id);
            qb.push(")");
        }

        qb.push(" ORDER BY e.valid_at DESC, e.edge_id DESC LIMIT ");
        qb.push_bind(limit.saturating_add(1));

        let rows = qb
            .build()
            .fetch_all(&self.pool)
            .await
            .map_err(|e| map_db_error("query temporal provenance", e))?;

        let limit_usize = usize::try_from(limit).unwrap_or(20);
        let has_more = rows.len() > limit_usize;
        let mut items = Vec::with_capacity(rows.len().min(limit_usize));
        for row in rows.into_iter().take(limit_usize) {
            let source_kind_raw: String = row
                .try_get("source_kind")
                .map_err(|e| map_db_error("decode source_kind", e))?;
            let target_kind_raw: String = row
                .try_get("target_kind")
                .map_err(|e| map_db_error("decode target_kind", e))?;
            let relation_raw: String = row
                .try_get("relation")
                .map_err(|e| map_db_error("decode relation", e))?;
            let segment_raw: String = row
                .try_get("segment")
                .map_err(|e| map_db_error("decode segment", e))?;
            let acl_raw: String = row
                .try_get("role_acl")
                .map_err(|e| map_db_error("decode role_acl", e))?;

            items.push(TemporalEdgeView {
                edge_id: row
                    .try_get("edge_id")
                    .map_err(|e| map_db_error("decode edge_id", e))?,
                episode_id: row
                    .try_get("episode_id")
                    .map_err(|e| map_db_error("decode episode_id", e))?,
                source_kind: EntityKind::parse_str(&source_kind_raw)?,
                source_key: row
                    .try_get("source_key")
                    .map_err(|e| map_db_error("decode source_key", e))?,
                source_name: row
                    .try_get("source_name")
                    .map_err(|e| map_db_error("decode source_name", e))?,
                target_kind: EntityKind::parse_str(&target_kind_raw)?,
                target_key: row
                    .try_get("target_key")
                    .map_err(|e| map_db_error("decode target_key", e))?,
                target_name: row
                    .try_get("target_name")
                    .map_err(|e| map_db_error("decode target_name", e))?,
                relation: TemporalRelation::parse_str(&relation_raw)?,
                fact: row
                    .try_get("fact")
                    .map_err(|e| map_db_error("decode fact", e))?,
                doc_id: row
                    .try_get("doc_id")
                    .map_err(|e| map_db_error("decode doc_id", e))?,
                doc_version: row
                    .try_get("doc_version")
                    .map_err(|e| map_db_error("decode doc_version", e))?,
                segment: parse_segment_str(&segment_raw)?,
                role_acl: MemoryRoleAcl::parse_str(&acl_raw)?,
                valid_at: row
                    .try_get("valid_at")
                    .map_err(|e| map_db_error("decode valid_at", e))?,
                invalid_at: row
                    .try_get("invalid_at")
                    .map_err(|e| map_db_error("decode invalid_at", e))?,
                created_at: row
                    .try_get("created_at")
                    .map_err(|e| map_db_error("decode created_at", e))?,
            });
        }

        let next_cursor = if has_more {
            items
                .last()
                .map(|last| PageCursor::new(last.valid_at, last.edge_id.to_string()).encode())
        } else {
            None
        };

        Ok(ProvenancePage { items, next_cursor })
    }

    async fn list_episodes(&self, filter: EpisodeListFilter) -> Result<EpisodePage, TriageError> {
        let limit = clamp_limit(filter.limit);
        let cursor_tuple = match &filter.cursor {
            Some(c) => {
                let ts = c.timestamp()?;
                let id = Uuid::parse_str(&c.id).map_err(|_| {
                    TriageError::new(
                        TriageErrorCode::InvalidArgument,
                        "cursor episode_id is not a valid UUID",
                    )
                })?;
                Some((ts, id))
            }
            None => None,
        };

        let mut qb: QueryBuilder<Postgres> = QueryBuilder::new(
            "SELECT episode_id, episode_kind, segment, role_acl, source_ref, summary,
                    valid_at, created_at, sidecar_synced, content_sha256
             FROM temporal_episodes
             WHERE TRUE",
        );

        if let Some(kind) = filter.episode_kind {
            qb.push(" AND episode_kind = ");
            qb.push_bind(kind.as_str());
        }
        if let Some(seg) = filter.segment {
            qb.push(" AND segment = ");
            qb.push_bind(segment_as_str(seg));
        }
        if let Some((cursor_ts, cursor_id)) = cursor_tuple {
            qb.push(" AND (created_at, episode_id) < (");
            qb.push_bind(cursor_ts);
            qb.push(", ");
            qb.push_bind(cursor_id);
            qb.push(")");
        }
        qb.push(" ORDER BY created_at DESC, episode_id DESC LIMIT ");
        qb.push_bind(limit.saturating_add(1));

        let rows = qb
            .build()
            .fetch_all(&self.pool)
            .await
            .map_err(|e| map_db_error("list temporal episodes", e))?;

        let limit_usize = usize::try_from(limit).unwrap_or(20);
        let has_more = rows.len() > limit_usize;
        let mut items = Vec::with_capacity(rows.len().min(limit_usize));
        for row in rows.into_iter().take(limit_usize) {
            let kind_raw: String = row
                .try_get("episode_kind")
                .map_err(|e| map_db_error("decode episode_kind", e))?;
            let seg_raw: String = row
                .try_get("segment")
                .map_err(|e| map_db_error("decode segment", e))?;
            let acl_raw: String = row
                .try_get("role_acl")
                .map_err(|e| map_db_error("decode role_acl", e))?;
            items.push(TemporalEpisode {
                episode_id: row
                    .try_get("episode_id")
                    .map_err(|e| map_db_error("decode episode_id", e))?,
                episode_kind: EpisodeKind::parse_str(&kind_raw)?,
                segment: parse_segment_str(&seg_raw)?,
                role_acl: MemoryRoleAcl::parse_str(&acl_raw)?,
                source_ref: row
                    .try_get("source_ref")
                    .map_err(|e| map_db_error("decode source_ref", e))?,
                summary: row
                    .try_get("summary")
                    .map_err(|e| map_db_error("decode summary", e))?,
                valid_at: row
                    .try_get::<DateTime<Utc>, _>("valid_at")
                    .map_err(|e| map_db_error("decode valid_at", e))?,
                created_at: row
                    .try_get::<DateTime<Utc>, _>("created_at")
                    .map_err(|e| map_db_error("decode created_at", e))?,
                sidecar_synced: row
                    .try_get("sidecar_synced")
                    .map_err(|e| map_db_error("decode sidecar_synced", e))?,
                content_sha256: row
                    .try_get("content_sha256")
                    .map_err(|e| map_db_error("decode content_sha256", e))?,
            });
        }

        let next_cursor = if has_more {
            items
                .last()
                .map(|last| PageCursor::new(last.created_at, last.episode_id.to_string()).encode())
        } else {
            None
        };

        Ok(EpisodePage { items, next_cursor })
    }

    async fn health_counts(&self) -> Result<MemoryHealthCounts, TriageError> {
        let row = sqlx::query(
            "SELECT
                 (SELECT COUNT(*)::BIGINT FROM temporal_edges WHERE invalid_at IS NULL AND expired_at IS NULL) AS active_edges,
                 (SELECT COUNT(*)::BIGINT FROM temporal_edges WHERE invalid_at IS NOT NULL AND expired_at IS NULL) AS invalidated_edges,
                 (SELECT COUNT(*)::BIGINT FROM temporal_episodes) AS total_episodes",
        )
        .fetch_one(&self.pool)
        .await
        .map_err(|e| map_db_error("count temporal memory health", e))?;

        let active: i64 = row
            .try_get("active_edges")
            .map_err(|e| map_db_error("decode active_edges", e))?;
        let invalidated: i64 = row
            .try_get("invalidated_edges")
            .map_err(|e| map_db_error("decode invalidated_edges", e))?;
        let total: i64 = row
            .try_get("total_episodes")
            .map_err(|e| map_db_error("decode total_episodes", e))?;

        Ok(MemoryHealthCounts {
            active_edges: u64::try_from(active.max(0)).unwrap_or(0),
            invalidated_edges: u64::try_from(invalidated.max(0)).unwrap_or(0),
            total_episodes: u64::try_from(total.max(0)).unwrap_or(0),
        })
    }
}
