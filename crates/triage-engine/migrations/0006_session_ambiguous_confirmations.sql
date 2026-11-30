-- 0006_session_ambiguous_confirmations.sql — persist consecutive ambiguous confirmations across HTTP turns.
-- PostgreSQL 16 and 18 compatible.

ALTER TABLE triage_sessions
    ADD COLUMN IF NOT EXISTS ambiguous_confirmations INTEGER NOT NULL DEFAULT 0
    CHECK (ambiguous_confirmations >= 0);
