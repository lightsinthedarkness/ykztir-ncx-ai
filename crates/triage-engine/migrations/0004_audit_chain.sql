-- 0004_audit_chain.sql — append-only hash-chained audit log (Task 3)
-- recorded_at is supplied by Rust (millisecond precision) and bound explicitly so the hashed
-- value and the stored value are byte-identical; there is deliberately no DEFAULT now().

CREATE TABLE audit_log (
    seq           BIGSERIAL PRIMARY KEY,
    recorded_at   TIMESTAMPTZ NOT NULL,
    event_type    TEXT NOT NULL,
    actor_user_id UUID,
    session_id    UUID,
    request_id    TEXT NOT NULL,
    payload       JSONB NOT NULL DEFAULT '{}'::jsonb,
    prev_hash     TEXT NOT NULL CHECK (length(prev_hash) = 64),
    record_hash   TEXT NOT NULL UNIQUE CHECK (length(record_hash) = 64),
    CONSTRAINT audit_log_request_id_not_blank CHECK (length(btrim(request_id)) > 0)
);

CREATE INDEX audit_log_event_idx ON audit_log (event_type, seq DESC);
CREATE INDEX audit_log_actor_idx ON audit_log (actor_user_id, seq DESC);

CREATE OR REPLACE FUNCTION audit_log_immutable() RETURNS trigger AS $$
BEGIN
    RAISE EXCEPTION 'AUDIT_LOG_IMMUTABLE: % ditolak pada audit_log', TG_OP;
END;
$$ LANGUAGE plpgsql;

CREATE TRIGGER audit_log_no_update_delete
    BEFORE UPDATE OR DELETE ON audit_log
    FOR EACH ROW EXECUTE FUNCTION audit_log_immutable();

-- Defensive grants: the application role may only append and read.
DO $$
BEGIN
    IF EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'triage_app') THEN
        REVOKE UPDATE, DELETE, TRUNCATE ON audit_log FROM triage_app;
        GRANT SELECT, INSERT ON audit_log TO triage_app;
        GRANT USAGE, SELECT ON SEQUENCE audit_log_seq_seq TO triage_app;
    END IF;
END $$;
