//! Offline-first PostgreSQL trace source reading completed sessions from `triage_sessions`,
//! `triage_messages`, `sop_gaps`, and `audit_log` (spec §4.2, Gate G1 v2 minor note #2).
//!
//! Evidence boundary (Phase 1B vs Phase 2): `[CITED_SOP_CONTEXT]` records deterministic document
//! provenance (`doc_id`, `source_filename`, `doc_version`, `section_heading`, `content_sha256`
//! prefix) extracted from persisted `triage_messages.citations`. It proves reference provenance
//! rather than full claim-level grounding against raw chunk text (deferred to Phase 2).

use chrono::{DateTime, Utc};
use sop_core::{
    scrub_secrets, visible_slice_and_hash, EvidenceRecord, EvidenceStage, EvidenceTruncationReason,
    SopSegment,
};
use sqlx::{PgPool, Row};
use triage_engine::db::map_db_error;
use triage_engine::TriageError;
use uuid::Uuid;

use crate::sampler::TraceCandidate;
use crate::source::TraceSource;

pub const MAX_HERMES_EXCERPT_CHARS: usize = 2_000;

/// Builds `EvidenceStage::JudgeEvidence` records when Hermes reads a scrubbed session excerpt
/// and its persisted JSONB citations payload (backward-compatible with both legacy JSONB array
/// / 7-field hits and Phase 2B.1 `{status, hits, gap, evidence_trail}` payloads).
pub fn build_judge_evidence_from_citations(
    citations_json: &serde_json::Value,
    raw_excerpt: &str,
    max_excerpt_chars: usize,
) -> Vec<EvidenceRecord> {
    let audit = visible_slice_and_hash(raw_excerpt, max_excerpt_chars);
    let hits: &[serde_json::Value] = if let Some(arr) = citations_json.as_array() {
        arr.as_slice()
    } else if let Some(arr) = citations_json
        .get("hits")
        .and_then(serde_json::Value::as_array)
    {
        arr.as_slice()
    } else {
        &[]
    };
    let mut records = Vec::with_capacity(hits.len());
    for hit in hits {
        let Some(obj) = hit.as_object() else {
            continue;
        };
        let doc_id = obj
            .get("doc_id")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("unknown")
            .to_string();
        let doc_version_u32 = obj
            .get("doc_version")
            .and_then(serde_json::Value::as_u64)
            .and_then(|v| u32::try_from(v).ok())
            .and_then(std::num::NonZeroU32::new)
            .unwrap_or(std::num::NonZeroU32::MIN);
        let chunk_id = obj
            .get("chunk_id")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("")
            .to_string();
        let content_sha256 = obj
            .get("content_sha256")
            .and_then(serde_json::Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| audit.content_sha256.clone());
        let source_filename = scrub_secrets(
            obj.get("source_filename")
                .and_then(serde_json::Value::as_str)
                .unwrap_or(""),
        );
        let section_heading = scrub_secrets(
            obj.get("section_heading")
                .and_then(serde_json::Value::as_str)
                .unwrap_or(""),
        );
        let hit_truncated = obj
            .get("truncated")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false);
        let truncated = audit.truncated || hit_truncated;
        records.push(EvidenceRecord {
            stage: EvidenceStage::JudgeEvidence,
            doc_id,
            doc_version: doc_version_u32,
            chunk_id,
            content_sha256,
            source_filename,
            section_heading,
            source_span: None,
            visible_span: Some(audit.visible_span),
            visible_evidence_sha256: Some(audit.visible_evidence_sha256.clone()),
            truncated,
            truncation_reason: if truncated {
                Some(EvidenceTruncationReason::HermesExcerptCap)
            } else {
                None
            },
            exclusion_reason: None,
        });
    }
    records
}

pub const DEFAULT_IDLE_CUTOFF_SECS: i64 = 900;

#[derive(Debug, Clone)]
pub struct PostgresTraceSource {
    pool: PgPool,
    idle_cutoff_secs: i64,
}

impl PostgresTraceSource {
    pub fn new(pool: PgPool) -> Self {
        Self {
            pool,
            idle_cutoff_secs: DEFAULT_IDLE_CUTOFF_SECS,
        }
    }

    pub fn with_idle_cutoff_secs(mut self, secs: i64) -> Self {
        self.idle_cutoff_secs = secs.max(0);
        self
    }
}

fn parse_segment_str(raw: &str) -> SopSegment {
    match raw {
        "EBIS" => SopSegment::Ebis,
        "RETAIL" => SopSegment::Retail,
        "WIBS" => SopSegment::Wibs,
        _ => SopSegment::General,
    }
}

#[async_trait::async_trait]
impl TraceSource for PostgresTraceSource {
    fn kind(&self) -> &'static str {
        "postgres"
    }

    async fn fetch_candidates(
        &self,
        since: DateTime<Utc>,
        until: DateTime<Utc>,
        limit: usize,
    ) -> Result<Vec<TraceCandidate>, TriageError> {
        let clamped_limit = i64::try_from(limit.clamp(1, 1_000)).unwrap_or(100);
        self.load_candidates(Some((since, until)), None, clamped_limit)
            .await
    }

    async fn fetch_candidates_by_ids(
        &self,
        ids: &[Uuid],
    ) -> Result<Vec<TraceCandidate>, TriageError> {
        self.load_candidates(None, Some(ids), ids.len() as i64)
            .await
    }
}

impl PostgresTraceSource {
    async fn load_candidates(
        &self,
        window: Option<(DateTime<Utc>, DateTime<Utc>)>,
        ids: Option<&[Uuid]>,
        limit: i64,
    ) -> Result<Vec<TraceCandidate>, TriageError> {
        let (since, until) = window.unzip();
        let idle_cutoff = until.map(|end| end - chrono::Duration::seconds(self.idle_cutoff_secs));
        // Uses live triage-engine schema:
        // - Refusals are recorded as AUTHZ_DENIED (with session_id in JSONB payload) or STAGE_TRANSITION.
        // - Only completed (`closed_at IS NOT NULL`) or idle (`updated_at <= idle_cutoff`) sessions are
        //   sampled so in-progress INTERVIEW sessions are never prematurely deduplicated.
        let rows = sqlx::query(
            "SELECT s.session_id,
                    COALESCE(s.segment, 'GENERAL') AS segment,
                    s.created_at,
                    (
                        EXISTS (
                            SELECT 1 FROM triage_messages m
                            WHERE m.session_id = s.session_id AND m.is_error = TRUE
                        )
                        OR EXISTS (
                            SELECT 1 FROM triage_feedback f
                            WHERE f.session_id = s.session_id AND f.rating = 'unhelpful'
                        )
                    ) AS had_error,
                    (
                        EXISTS (SELECT 1 FROM sop_gaps g WHERE g.session_id = s.session_id)
                        OR COALESCE(s.verdict_kind = 'no_sop_match', FALSE)
                    ) AS had_gap,
                    EXISTS (
                        SELECT 1 FROM audit_log a
                        WHERE (a.session_id = s.session_id OR a.payload->>'session_id' = s.session_id::text)
                          AND a.event_type IN ('AUTHZ_DENIED', 'STAGE_TRANSITION')
                          AND (
                              a.payload::text ILIKE '%zero_db_refusal%'
                              OR a.payload::text ILIKE '%injection_refused%'
                          )
                    ) AS had_refusal,
                    (COALESCE(s.hops, 0) > 0 OR COALESCE(s.ambiguous_confirmations, 0) > 0) AS had_post_confirm_correction,
                    (SELECT COUNT(*)::BIGINT FROM triage_messages m WHERE m.session_id = s.session_id) AS message_count,
                    COALESCE((
                        SELECT string_agg(
                            m.role || ': ' || left(m.content, 300),
                            E'\\n'
                            ORDER BY m.turn_index ASC, m.role_order ASC, m.created_at ASC
                        )
                        FROM (
                            SELECT role, content, created_at, turn_index,
                                   CASE role WHEN 'user' THEN 0 WHEN 'tool' THEN 1 ELSE 2 END AS role_order
                            FROM triage_messages
                            WHERE session_id = s.session_id
                            ORDER BY turn_index DESC, role_order DESC, created_at DESC
                            LIMIT 8
                        ) m
                    ), '') || COALESCE((
                        SELECT E'\\n[CITED_SOP_CONTEXT]\\n' || left(
                            string_agg(
                                cited.ref_line,
                                E'\\n'
                                ORDER BY cited.latest_turn DESC,
                                         cited.latest_created_at DESC,
                                         cited.doc_id ASC,
                                         cited.doc_version_num DESC,
                                         cited.doc_version_label ASC,
                                         cited.source_filename ASC,
                                         cited.section_heading ASC,
                                         cited.sha_prefix ASC
                            ),
                            800
                        )
                        FROM (
                            SELECT
                                dedup.doc_id,
                                dedup.source_filename,
                                dedup.doc_version_label,
                                dedup.doc_version_num,
                                dedup.section_heading,
                                dedup.sha_prefix,
                                dedup.latest_turn,
                                dedup.latest_created_at,
                                dedup.doc_id
                                || ' | ' || dedup.source_filename
                                || ' | v' || dedup.doc_version_label
                                || CASE
                                    WHEN dedup.chunk_id <> '' THEN
                                        ' | chunk=' || left(dedup.chunk_id, 64)
                                    ELSE ''
                                END
                                || CASE
                                    WHEN dedup.section_heading <> '' THEN
                                        ' | ' || left(dedup.section_heading, 120)
                                    ELSE ''
                                END
                                || CASE
                                    WHEN dedup.sha_prefix <> '' THEN
                                        ' | sha256=' || dedup.sha_prefix
                                    ELSE ''
                                END
                                || CASE
                                    WHEN dedup.visible_sha_prefix <> '' THEN
                                        ' | visible_sha256=' || dedup.visible_sha_prefix
                                    ELSE ''
                                END
                                || CASE
                                    WHEN dedup.hit_truncated THEN ' | truncated=true'
                                    ELSE ''
                                END AS ref_line
                            FROM (
                                SELECT
                                    COALESCE(NULLIF(btrim(elem->>'doc_id'), ''), 'unknown') AS doc_id,
                                    COALESCE(NULLIF(btrim(elem->>'source_filename'), ''), 'unknown') AS source_filename,
                                    COALESCE(NULLIF(btrim(elem->>'doc_version'), ''), '?') AS doc_version_label,
                                    CASE
                                        WHEN btrim(COALESCE(elem->>'doc_version', '')) ~ '^[0-9]{1,18}$'
                                            THEN btrim(elem->>'doc_version')::BIGINT
                                        ELSE 0::BIGINT
                                    END AS doc_version_num,
                                    COALESCE(btrim(elem->>'chunk_id'), '') AS chunk_id,
                                    COALESCE(btrim(elem->>'section_heading'), '') AS section_heading,
                                    left(COALESCE(btrim(elem->>'content_sha256'), ''), 12) AS sha_prefix,
                                    left(COALESCE(btrim(elem->>'visible_evidence_sha256'), ''), 12) AS visible_sha_prefix,
                                    CASE
                                        WHEN lower(COALESCE(btrim(elem->>'truncated'), '')) = 'true' THEN TRUE
                                        ELSE FALSE
                                    END AS hit_truncated,
                                    MAX(mc.turn_index) AS latest_turn,
                                    MAX(mc.created_at) AS latest_created_at
                                FROM triage_messages mc
                                CROSS JOIN LATERAL jsonb_array_elements(
                                    CASE
                                        WHEN jsonb_typeof(mc.citations) = 'array' THEN mc.citations
                                        WHEN jsonb_typeof(mc.citations) = 'object'
                                             AND jsonb_typeof(mc.citations->'hits') = 'array' THEN mc.citations->'hits'
                                        ELSE '[]'::jsonb
                                    END
                                ) AS elem
                                WHERE mc.session_id = s.session_id
                                  AND mc.citations IS NOT NULL
                                  AND jsonb_typeof(elem) = 'object'
                                GROUP BY 1, 2, 3, 4, 5, 6, 7, 8, 9
                            ) dedup
                            ORDER BY dedup.latest_turn DESC,
                                     dedup.latest_created_at DESC,
                                     dedup.doc_id ASC,
                                     dedup.doc_version_num DESC,
                                     dedup.doc_version_label ASC,
                                     dedup.source_filename ASC,
                                     dedup.section_heading ASC,
                                     dedup.sha_prefix ASC
                            LIMIT 8
                        ) cited
                    ), '') || CASE
                        WHEN s.session_digest IS NOT NULL AND length(s.session_digest::text) > 2 THEN
                            E'\\n[SESSION_DIGEST]\\n' || left(s.session_digest::text, 400)
                        ELSE ''
                    END AS transcript_excerpt,
                    COALESCE((
                        SELECT mc.citations
                        FROM triage_messages mc
                        WHERE mc.session_id = s.session_id
                          AND mc.citations IS NOT NULL
                        ORDER BY mc.turn_index DESC, mc.created_at DESC
                        LIMIT 1
                    ), '[]'::jsonb) AS latest_citations
             FROM triage_sessions s
             WHERE s.session_id = ANY($5::uuid[])
               OR ($5 IS NULL AND s.created_at >= $1
               AND s.created_at <= $2
               AND (s.closed_at IS NOT NULL OR s.updated_at <= $4))
             ORDER BY s.created_at DESC, s.session_id DESC
             LIMIT $3",
        )
        .bind(since)
        .bind(until)
        .bind(limit)
        .bind(idle_cutoff)
        .bind(ids)
        .fetch_all(&self.pool)
        .await
        .map_err(|e| map_db_error("fetch postgres trace candidates", e))?;

        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            let session_id: Uuid = row
                .try_get("session_id")
                .map_err(|e| map_db_error("read session_id", e))?;
            let segment_raw: String = row
                .try_get("segment")
                .map_err(|e| map_db_error("read segment", e))?;
            let created_at: DateTime<Utc> = row
                .try_get("created_at")
                .map_err(|e| map_db_error("read created_at", e))?;
            let had_error: bool = row
                .try_get("had_error")
                .map_err(|e| map_db_error("read had_error", e))?;
            let had_gap: bool = row
                .try_get("had_gap")
                .map_err(|e| map_db_error("read had_gap", e))?;
            let had_refusal: bool = row
                .try_get("had_refusal")
                .map_err(|e| map_db_error("read had_refusal", e))?;
            let had_post_confirm_correction: bool = row
                .try_get("had_post_confirm_correction")
                .map_err(|e| map_db_error("read had_post_confirm_correction", e))?;
            let message_count_i64: i64 = row
                .try_get("message_count")
                .map_err(|e| map_db_error("read message_count", e))?;
            let excerpt: String = row
                .try_get("transcript_excerpt")
                .map_err(|e| map_db_error("read transcript_excerpt", e))?;
            let latest_citations: serde_json::Value = row
                .try_get("latest_citations")
                .unwrap_or_else(|_| serde_json::json!([]));
            let scrubbed_excerpt = scrub_secrets(&excerpt);
            // H7: Record JudgeEvidence metadata & hash at actual scrubbed excerpt read time.
            let judge_evidence = build_judge_evidence_from_citations(
                &latest_citations,
                &scrubbed_excerpt,
                MAX_HERMES_EXCERPT_CHARS,
            );
            tracing::debug!(
                session_id = %session_id,
                judge_evidence_count = judge_evidence.len(),
                truncated_count = judge_evidence.iter().filter(|r| r.truncated).count(),
                "recorded hermes judge_evidence for sampled trace candidate"
            );

            out.push(TraceCandidate {
                session_id,
                segment: parse_segment_str(&segment_raw),
                had_error,
                had_gap,
                had_refusal,
                had_post_confirm_correction,
                message_count: usize::try_from(message_count_i64.max(0)).unwrap_or(0),
                transcript_excerpt: scrubbed_excerpt,
                created_at,
            });
        }
        Ok(out)
    }
}
