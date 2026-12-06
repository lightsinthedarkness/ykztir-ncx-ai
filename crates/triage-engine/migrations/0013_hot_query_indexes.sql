-- Migration 0013: Hot recurring query partial indexes (F14 P2-6).
-- Additive-only indexes (safe across zero-downtime restarts and rollback).

CREATE INDEX IF NOT EXISTS idx_durable_jobs_terminal_idempotency
    ON durable_jobs (job_kind, idempotency_key)
    WHERE status IN ('completed', 'dead_letter');

CREATE INDEX IF NOT EXISTS idx_refresh_tokens_family_active
    ON refresh_tokens (family_id)
    WHERE revoked_at IS NULL;
