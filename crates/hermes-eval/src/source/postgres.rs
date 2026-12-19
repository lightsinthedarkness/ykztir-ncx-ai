//! Offline-first PostgreSQL trace source reading completed sessions from `triage_sessions`,
//! `triage_messages`, `sop_gaps`, and `audit_log` (spec §4.2, Gate G1 v2 minor note #2).
//!
//! Evidence boundary (Phase 1B vs Phase 2): `[CITED_SOP_CONTEXT]` records deterministic document
//! provenance (`doc_id`, `source_filename`, `doc_version`, `section_heading`, `content_sha256`
//! prefix) extracted from persisted `triage_messages.citations`. It proves reference provenance
//! rather than full claim-level grounding against raw chunk text (deferred to Phase 2).

use chrono::{DateTime, Utc};
use sop_core::{
    scrub_secrets, visible_slice_and_hash, EvidenceExclusionReason, EvidenceRecord, EvidenceStage,
    EvidenceTruncationReason, SopSegment,
};
use sqlx::{PgPool, Row};
use triage_engine::db::map_db_error;
use triage_engine::TriageError;
use uuid::Uuid;

use crate::sampler::TraceCandidate;
use crate::source::TraceSource;

pub const MAX_HERMES_EXCERPT_CHARS: usize = 2_000;
/// Explicit reserved budget for the `[CITED_SOP_CONTEXT]` header + deduped reference lines
/// so long conversation turns can never crowd out all SOP provenance (H7 / D5).
pub const MAX_CITED_SOP_CONTEXT_CHARS: usize = 800;

#[derive(Debug, Clone, PartialEq, Eq)]
struct CitedReference {
    doc_id: String,
    source_filename: String,
    doc_version_label: String,
    doc_version_u32: u32,
    chunk_id: String,
    section_heading: String,
    content_sha256: String,
    visible_evidence_sha256: String,
    hit_truncated: bool,
}

fn json_trimmed_string(obj: &serde_json::Map<String, serde_json::Value>, key: &str) -> String {
    match obj.get(key) {
        Some(serde_json::Value::String(s)) => s.trim().to_string(),
        Some(serde_json::Value::Number(n)) => n.to_string(),
        _ => String::new(),
    }
}

fn json_truncated_flag(obj: &serde_json::Map<String, serde_json::Value>, key: &str) -> bool {
    match obj.get(key) {
        Some(serde_json::Value::Bool(flag)) => *flag,
        Some(serde_json::Value::String(s)) => s.trim().eq_ignore_ascii_case("true"),
        _ => false,
    }
}

fn parse_cited_references(citations_json: &serde_json::Value) -> Vec<CitedReference> {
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
    let mut out = Vec::with_capacity(hits.len());
    for hit in hits {
        let Some(obj) = hit.as_object() else {
            continue;
        };
        let doc_id = {
            let raw = json_trimmed_string(obj, "doc_id");
            if raw.is_empty() {
                "unknown".to_string()
            } else {
                raw
            }
        };
        let source_filename = {
            let raw = json_trimmed_string(obj, "source_filename");
            if raw.is_empty() {
                "unknown".to_string()
            } else {
                raw
            }
        };
        let version_raw = json_trimmed_string(obj, "doc_version");
        let doc_version_label = if version_raw.is_empty() {
            "?".to_string()
        } else {
            version_raw
        };
        let doc_version_u32 = doc_version_label
            .parse::<u32>()
            .ok()
            .filter(|value| *value > 0)
            .unwrap_or(1);
        let chunk_id = json_trimmed_string(obj, "chunk_id");
        let section_heading = json_trimmed_string(obj, "section_heading");
        let content_sha256 = json_trimmed_string(obj, "content_sha256");
        let visible_evidence_sha256 = json_trimmed_string(obj, "visible_evidence_sha256");
        let hit_truncated = json_truncated_flag(obj, "truncated");
        let reference = CitedReference {
            doc_id,
            source_filename,
            doc_version_label,
            doc_version_u32,
            chunk_id,
            section_heading,
            content_sha256,
            visible_evidence_sha256,
            hit_truncated,
        };
        // Deduplicate on the same normalized identity fields used by the SQL contract.
        let duplicate = out.iter().any(|existing: &CitedReference| {
            existing.doc_id == reference.doc_id
                && existing.source_filename == reference.source_filename
                && existing.doc_version_label == reference.doc_version_label
                && existing.doc_version_u32 == reference.doc_version_u32
                && existing.chunk_id == reference.chunk_id
                && existing.section_heading == reference.section_heading
                && existing.content_sha256 == reference.content_sha256
                && existing.visible_evidence_sha256 == reference.visible_evidence_sha256
                && existing.hit_truncated == reference.hit_truncated
        });
        if !duplicate {
            out.push(reference);
        }
    }
    out
}

fn take_chars(value: &str, max_chars: usize) -> String {
    value.chars().take(max_chars).collect()
}

fn reference_line(reference: &CitedReference) -> String {
    let mut line = format!(
        "{} | {} | v{}",
        scrub_secrets(&reference.doc_id),
        scrub_secrets(&reference.source_filename),
        scrub_secrets(&reference.doc_version_label)
    );
    if !reference.chunk_id.is_empty() {
        let chunk = take_chars(&scrub_secrets(&reference.chunk_id), 64);
        line.push_str(&format!(" | chunk={chunk}"));
    }
    if !reference.section_heading.is_empty() {
        let heading = take_chars(&scrub_secrets(&reference.section_heading), 120);
        line.push_str(&format!(" | {heading}"));
    }
    if !reference.content_sha256.is_empty() {
        let prefix = take_chars(&reference.content_sha256, 12);
        line.push_str(&format!(" | sha256={prefix}"));
    }
    if !reference.visible_evidence_sha256.is_empty() {
        let prefix = take_chars(&reference.visible_evidence_sha256, 12);
        line.push_str(&format!(" | visible_sha256={prefix}"));
    }
    if reference.hit_truncated {
        line.push_str(" | truncated=true");
    }
    line
}

/// H7/D5: Assembles ONE deterministic bounded excerpt (`<= MAX_HERMES_EXCERPT_CHARS` Unicode
/// scalar chars) with explicit reserved space for `[CITED_SOP_CONTEXT]` references, then derives
/// `judge_evidence` strictly from the references that actually made it into that excerpt.
pub fn build_bounded_excerpt_and_judge_evidence(
    messages_raw: &str,
    digest_raw: Option<&str>,
    citations_json: &serde_json::Value,
) -> (String, Vec<EvidenceRecord>) {
    let references = parse_cited_references(citations_json);

    let ref_header = "\n[CITED_SOP_CONTEXT]\n";
    let ref_cap = if references.is_empty() {
        0
    } else {
        MAX_CITED_SOP_CONTEXT_CHARS.min(MAX_HERMES_EXCERPT_CHARS)
    };
    let mut ref_block = String::new();
    let mut included = vec![false; references.len()];
    if !references.is_empty() && ref_header.chars().count() <= ref_cap {
        ref_block.push_str(ref_header);
        let mut used_chars = ref_header.chars().count();
        let mut has_line = false;
        for (idx, reference) in references.iter().enumerate() {
            let line = reference_line(reference);
            let line_chars = line.chars().count();
            let separator = usize::from(has_line);
            if used_chars + separator + line_chars <= ref_cap {
                if has_line {
                    ref_block.push('\n');
                }
                ref_block.push_str(&line);
                used_chars += separator + line_chars;
                has_line = true;
                included[idx] = true;
            }
        }
        if !has_line {
            ref_block.clear();
        }
    }

    let ref_chars = ref_block.chars().count();
    let remaining = MAX_HERMES_EXCERPT_CHARS.saturating_sub(ref_chars);
    let scrubbed_messages = scrub_secrets(messages_raw);
    let messages_chars = scrubbed_messages.chars().count();
    let messages_part: String = if messages_chars > remaining {
        scrubbed_messages.chars().take(remaining).collect()
    } else {
        scrubbed_messages
    };
    let used_chars = ref_chars + messages_part.chars().count();
    let mut digest_part = String::new();
    if let Some(raw_digest) = digest_raw {
        let digest_header = "\n[SESSION_DIGEST]\n";
        let header_chars = digest_header.chars().count();
        let room = MAX_HERMES_EXCERPT_CHARS.saturating_sub(used_chars);
        if room > header_chars {
            let scrubbed_digest = scrub_secrets(raw_digest);
            digest_part.push_str(digest_header);
            digest_part.extend(scrubbed_digest.chars().take(room - header_chars));
        }
    }

    let raw_excerpt = format!("{messages_part}{ref_block}{digest_part}");
    // Canonical hash/span is defined over the scrubbed logical text AFTER assembly and BEFORE
    // XML escaping (LocalJudgeEvaluator slices + hashes the identical scrubbed text).
    let audit = visible_slice_and_hash(&raw_excerpt, MAX_HERMES_EXCERPT_CHARS);
    let excerpt = audit.visible_text;

    let mut judge_evidence = Vec::with_capacity(references.len());
    for (idx, reference) in references.iter().enumerate() {
        let doc_version = std::num::NonZeroU32::new(reference.doc_version_u32)
            .unwrap_or(std::num::NonZeroU32::MIN);
        let content_sha256 = if reference.content_sha256.is_empty() {
            audit.content_sha256.clone()
        } else {
            reference.content_sha256.clone()
        };
        let source_filename = scrub_secrets(&reference.source_filename);
        let section_heading = scrub_secrets(&reference.section_heading);
        if included[idx] {
            let truncated = audit.truncated || reference.hit_truncated;
            judge_evidence.push(EvidenceRecord {
                stage: EvidenceStage::JudgeEvidence,
                doc_id: reference.doc_id.clone(),
                doc_version,
                chunk_id: reference.chunk_id.clone(),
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
        } else {
            judge_evidence.push(EvidenceRecord {
                stage: EvidenceStage::JudgeEvidence,
                doc_id: reference.doc_id.clone(),
                doc_version,
                chunk_id: reference.chunk_id.clone(),
                content_sha256,
                source_filename,
                section_heading,
                source_span: None,
                visible_span: None,
                visible_evidence_sha256: None,
                truncated: true,
                truncation_reason: Some(EvidenceTruncationReason::HermesExcerptCap),
                exclusion_reason: Some(EvidenceExclusionReason::BudgetExceeded),
            });
        }
    }
    (excerpt, judge_evidence)
}

/// Legacy/test compatibility helper. Production uses [`build_bounded_excerpt_and_judge_evidence`]
/// to account for the excerpt budget before attributing evidence.
///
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
                    ), '') AS messages_text,
                    CASE
                        WHEN s.session_digest IS NOT NULL AND length(s.session_digest::text) > 2 THEN
                            left(s.session_digest::text, 400)
                        ELSE NULL
                    END AS session_digest_text,
                    COALESCE((
                        SELECT jsonb_agg(top.elem ORDER BY top.latest_turn DESC,
                                                      top.latest_created DESC,
                                                      top.doc_id ASC,
                                                      top.doc_version_num DESC,
                                                      top.doc_version_label ASC,
                                                      top.source_filename ASC,
                                                      top.section_heading ASC,
                                                      top.sha_prefix ASC,
                                                      top.chunk_id ASC,
                                                      top.visible_sha_prefix ASC,
                                                      top.hit_truncated ASC)
                        FROM (
                            SELECT ranked.elem,
                                   ranked.latest_turn,
                                   ranked.latest_created,
                                   ranked.doc_id,
                                   ranked.doc_version_num,
                                   ranked.doc_version_label,
                                   ranked.source_filename,
                                   ranked.section_heading,
                                   ranked.sha_prefix,
                                   ranked.chunk_id,
                                   ranked.visible_sha_prefix,
                                   ranked.hit_truncated
                            FROM (
                                SELECT DISTINCT ON (
                                    b.doc_id,
                                    b.source_filename,
                                    b.doc_version_label,
                                    b.doc_version_num,
                                    b.chunk_id,
                                    b.section_heading,
                                    b.sha_prefix,
                                    b.visible_sha_prefix,
                                    b.hit_truncated
                                )
                                       b.elem,
                                       b.doc_id,
                                       b.source_filename,
                                       b.doc_version_label,
                                       b.doc_version_num,
                                       b.section_heading,
                                       b.sha_prefix,
                                       b.chunk_id,
                                       b.visible_sha_prefix,
                                       b.hit_truncated,
                                       b.latest_turn,
                                       b.latest_created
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
                                        (lower(COALESCE(btrim(elem->>'truncated'), '')) = 'true') AS hit_truncated,
                                        elem,
                                        mc.turn_index AS latest_turn,
                                        mc.created_at AS latest_created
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
                                ) b
                                ORDER BY b.doc_id,
                                         b.source_filename,
                                         b.doc_version_label,
                                         b.doc_version_num,
                                         b.chunk_id,
                                         b.section_heading,
                                         b.sha_prefix,
                                         b.visible_sha_prefix,
                                         b.hit_truncated,
                                         b.latest_turn DESC,
                                         b.latest_created DESC
                            ) ranked
                            ORDER BY ranked.latest_turn DESC,
                                     ranked.latest_created DESC,
                                     ranked.doc_id ASC,
                                     ranked.doc_version_num DESC,
                                     ranked.doc_version_label ASC,
                                     ranked.source_filename ASC,
                                     ranked.section_heading ASC,
                                     ranked.sha_prefix ASC,
                                     ranked.chunk_id ASC,
                                     ranked.visible_sha_prefix ASC,
                                     ranked.hit_truncated ASC
                            LIMIT 8
                        ) top
                    ), '[]'::jsonb) AS cited_hits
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
            let messages_text: String = row
                .try_get("messages_text")
                .map_err(|e| map_db_error("read messages_text", e))?;
            let session_digest_text: Option<String> = row
                .try_get("session_digest_text")
                .map_err(|e| map_db_error("read session_digest_text", e))?;
            let cited_hits: serde_json::Value = row
                .try_get("cited_hits")
                .unwrap_or_else(|_| serde_json::json!([]));
            let (excerpt, judge_evidence) = build_bounded_excerpt_and_judge_evidence(
                &messages_text,
                session_digest_text.as_deref(),
                &cited_hits,
            );
            tracing::debug!(
                session_id = %session_id,
                judge_evidence_count = judge_evidence.len(),
                truncated_count = judge_evidence.iter().filter(|r| r.truncated).count(),
                excluded_count = judge_evidence
                    .iter()
                    .filter(|r| r.exclusion_reason.is_some())
                    .count(),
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
                transcript_excerpt: excerpt,
                judge_evidence,
                created_at,
            });
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn oversized_reference_leaves_full_message_budget() {
        let messages = "x".repeat(MAX_HERMES_EXCERPT_CHARS);
        let hits = serde_json::json!([{"doc_id": "d".repeat(MAX_CITED_SOP_CONTEXT_CHARS)}]);
        let (excerpt, evidence) = build_bounded_excerpt_and_judge_evidence(&messages, None, &hits);
        assert_eq!(excerpt, messages);
        assert_eq!(evidence.len(), 1);
        assert_eq!(
            evidence[0].exclusion_reason,
            Some(EvidenceExclusionReason::BudgetExceeded)
        );
    }
}
