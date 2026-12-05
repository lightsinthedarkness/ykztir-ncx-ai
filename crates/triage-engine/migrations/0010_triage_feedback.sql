-- 0010_triage_feedback.sql — user feedback ratings on assistant triage messages (F10-u2)
-- PostgreSQL 16 compatible. Application role: triage_app.

CREATE TABLE triage_feedback (
    feedback_id UUID PRIMARY KEY,
    session_id  UUID NOT NULL REFERENCES triage_sessions(session_id) ON DELETE CASCADE,
    turn_index  INTEGER NOT NULL CHECK (turn_index >= 0),
    user_id     UUID NOT NULL REFERENCES users(user_id) ON DELETE CASCADE,
    rating      TEXT NOT NULL CHECK (rating IN ('helpful', 'unhelpful')),
    reason_code TEXT NULL CHECK (
        reason_code IS NULL OR reason_code IN (
            'inaccurate',
            'incomplete',
            'wrong_sop',
            'unsafe_or_off_topic',
            'other'
        )
    ),
    note        TEXT NULL CHECK (note IS NULL OR char_length(note) <= 500),
    created_at  TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at  TIMESTAMPTZ NOT NULL DEFAULT now(),
    UNIQUE (session_id, turn_index, user_id),
    CONSTRAINT triage_feedback_reason_requires_unhelpful
        CHECK (rating = 'unhelpful' OR reason_code IS NULL)
);

CREATE INDEX idx_triage_feedback_admin_page
    ON triage_feedback (created_at DESC, feedback_id DESC);

CREATE INDEX idx_triage_feedback_session_user
    ON triage_feedback (session_id, user_id, turn_index);
