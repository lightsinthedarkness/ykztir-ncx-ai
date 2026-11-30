-- 0002_triage.sql — triage session state, messages and handover notes (Task 3)
-- PostgreSQL 16 compatible. Application role: triage_app.

CREATE TABLE triage_sessions (
    session_id   UUID PRIMARY KEY,
    user_id      UUID NOT NULL REFERENCES users(user_id) ON DELETE CASCADE,
    segment      TEXT CHECK (segment IN ('EBIS','RETAIL','WIBS','GENERAL')),
    stage        TEXT NOT NULL CHECK (stage IN ('INTERVIEW','ANALYZE','CONFIRM','VERDICT')),
    fast_path    BOOLEAN NOT NULL DEFAULT FALSE,
    verdict_kind TEXT CHECK (verdict_kind IN ('grounded','no_sop_match')),
    slots        JSONB NOT NULL DEFAULT '{}'::jsonb,
    turn_count   INTEGER NOT NULL DEFAULT 0 CHECK (turn_count >= 0),
    hops         INTEGER NOT NULL DEFAULT 0 CHECK (hops >= 0),
    created_at   TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at   TIMESTAMPTZ NOT NULL DEFAULT now(),
    closed_at    TIMESTAMPTZ,
    CONSTRAINT triage_sessions_verdict_kind_requires_verdict
        CHECK (verdict_kind IS NULL OR stage = 'VERDICT')
);

CREATE INDEX triage_sessions_user_idx ON triage_sessions (user_id, closed_at, created_at DESC);
CREATE INDEX triage_sessions_active_idx ON triage_sessions (user_id) WHERE closed_at IS NULL;

CREATE TABLE triage_messages (
    message_id UUID PRIMARY KEY,
    session_id UUID NOT NULL REFERENCES triage_sessions(session_id) ON DELETE CASCADE,
    turn_index INTEGER NOT NULL CHECK (turn_index >= 0),
    role       TEXT NOT NULL CHECK (role IN ('user','assistant','tool','system')),
    content    TEXT NOT NULL,
    tool_name  TEXT,
    is_error   BOOLEAN,
    citations  JSONB,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    CONSTRAINT triage_messages_content_not_blank CHECK (length(btrim(content)) > 0)
);

-- Binding note AGY: one *user* message per turn; assistant/tool rows may share a turn.
CREATE UNIQUE INDEX triage_messages_one_user_per_turn
    ON triage_messages (session_id, turn_index)
    WHERE role = 'user';

CREATE INDEX triage_messages_session_idx ON triage_messages (session_id, turn_index);

CREATE TABLE handover_notes (
    handover_id UUID PRIMARY KEY,
    session_id  UUID NOT NULL REFERENCES triage_sessions(session_id) ON DELETE CASCADE,
    created_by  UUID NOT NULL REFERENCES users(user_id),
    markdown    TEXT NOT NULL,
    citations   JSONB NOT NULL,
    created_at  TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE INDEX handover_notes_session_idx ON handover_notes (session_id, created_at DESC);
