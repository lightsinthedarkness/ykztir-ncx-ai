-- 0016_session_digest_and_tokens.sql — persist cumulative session token budget and compacted SessionDigest across HTTP turns.
-- PostgreSQL 16 and 18 compatible.

ALTER TABLE triage_sessions
    ADD COLUMN IF NOT EXISTS session_tokens BIGINT NOT NULL DEFAULT 0
        CHECK (session_tokens >= 0),
    ADD COLUMN IF NOT EXISTS session_digest JSONB NULL
        CHECK (session_digest IS NULL OR jsonb_typeof(session_digest) = 'object');
