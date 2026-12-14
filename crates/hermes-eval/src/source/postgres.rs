//! Offline-first PostgreSQL trace source reading completed sessions from `triage_sessions`,
//! `triage_messages`, `sop_gaps`, and `audit_log` (spec §4.2, Gate G1 v2 minor note #2).

use chrono::{DateTime, Utc};
use sop_core::{scrub_secrets, SopSegment};
use sqlx::{PgPool, Row};
use triage_engine::db::map_db_error;
use triage_engine::TriageError;
use uuid::Uuid;

use crate::sampler::TraceCandidate;
use crate::source::TraceSource;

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
        let idle_cutoff = until - chrono::Duration::seconds(self.idle_cutoff_secs);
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
                    ), '') || CASE
                        WHEN s.confirmed_analysis IS NOT NULL AND length(s.confirmed_analysis::text) > 2 THEN
                            E'\\n[CITED_SOP_CONTEXT]\\n' || left(s.confirmed_analysis::text, 800)
                        ELSE ''
                    END AS transcript_excerpt
             FROM triage_sessions s
             WHERE s.created_at >= $1
               AND s.created_at <= $2
               AND (s.closed_at IS NOT NULL OR s.updated_at <= $4)
             ORDER BY s.created_at DESC
             LIMIT $3",
        )
        .bind(since)
        .bind(until)
        .bind(clamped_limit)
        .bind(idle_cutoff)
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

            out.push(TraceCandidate {
                session_id,
                segment: parse_segment_str(&segment_raw),
                had_error,
                had_gap,
                had_refusal,
                had_post_confirm_correction,
                message_count: usize::try_from(message_count_i64.max(0)).unwrap_or(0),
                transcript_excerpt: scrub_secrets(&excerpt),
                created_at,
            });
        }
        Ok(out)
    }
}
