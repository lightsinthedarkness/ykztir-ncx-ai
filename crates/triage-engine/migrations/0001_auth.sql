-- 0001_auth.sql — Office identity, 2-tier RBAC and refresh-token rotation (Task 1)
-- PostgreSQL 16 compatible (no 17+/18-only syntax). Application role: triage_app.

CREATE TABLE users (
    user_id            UUID PRIMARY KEY,
    username           TEXT NOT NULL UNIQUE,
    password_hash      TEXT NOT NULL,
    role               TEXT NOT NULL CHECK (role IN ('user_kantor','admin_sop')),
    is_active          BOOLEAN NOT NULL DEFAULT TRUE,
    failed_login_count INTEGER NOT NULL DEFAULT 0 CHECK (failed_login_count >= 0),
    locked_until       TIMESTAMPTZ,
    created_at         TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at         TIMESTAMPTZ NOT NULL DEFAULT now(),
    CONSTRAINT users_username_not_blank CHECK (length(btrim(username)) > 0),
    CONSTRAINT users_username_trimmed CHECK (username = btrim(username)),
    CONSTRAINT users_password_hash_not_blank CHECK (length(btrim(password_hash)) > 0)
);

CREATE UNIQUE INDEX users_username_lower_idx ON users (lower(username));

CREATE TABLE refresh_tokens (
    token_id     UUID PRIMARY KEY,
    user_id      UUID NOT NULL REFERENCES users(user_id) ON DELETE CASCADE,
    family_id    UUID NOT NULL,
    token_sha256 BYTEA NOT NULL UNIQUE,
    issued_at    TIMESTAMPTZ NOT NULL,
    expires_at   TIMESTAMPTZ NOT NULL,
    revoked_at   TIMESTAMPTZ,
    replaced_by  UUID REFERENCES refresh_tokens(token_id),
    CONSTRAINT refresh_tokens_sha256_len CHECK (octet_length(token_sha256) = 32),
    CONSTRAINT refresh_tokens_expiry_after_issue CHECK (expires_at > issued_at)
);

CREATE INDEX refresh_tokens_user_idx ON refresh_tokens (user_id, family_id);
CREATE INDEX refresh_tokens_expiry_idx ON refresh_tokens (expires_at);
