-- Migration 0012: Audit session lookup & admin cursor pagination indexes (F13 P1-12).
-- Additive-only indexes (safe across zero-downtime restarts and rollback).

CREATE INDEX IF NOT EXISTS idx_audit_log_session_id
    ON audit_log (session_id, seq DESC)
    WHERE session_id IS NOT NULL;

CREATE INDEX IF NOT EXISTS idx_triage_sessions_created_desc
    ON triage_sessions (created_at DESC);

CREATE INDEX IF NOT EXISTS idx_sop_gaps_session_id
    ON sop_gaps (session_id)
    WHERE session_id IS NOT NULL;

CREATE INDEX IF NOT EXISTS idx_sop_documents_updated_doc
    ON sop_documents (updated_at DESC, doc_id DESC);
