-- 0011_durable_jobs.sql
-- Native PostgreSQL FOR UPDATE SKIP LOCKED durable job queue (Slice U3 / F11).

CREATE TABLE IF NOT EXISTS durable_jobs (
    job_id UUID PRIMARY KEY,
    job_kind TEXT NOT NULL CHECK (
        job_kind IN (
            'sop_freshness_audit',
            'knowledge_consistency_sync',
            'periodic_triage_report_draft',
            'hermes_eval_cycle'
        )
    ),
    idempotency_key TEXT NOT NULL CHECK (char_length(idempotency_key) BETWEEN 1 AND 128),
    payload JSONB NOT NULL DEFAULT '{}'::jsonb,
    status TEXT NOT NULL CHECK (status IN ('queued', 'running', 'completed', 'dead_letter')),
    priority INTEGER NOT NULL DEFAULT 0 CHECK (priority BETWEEN -100 AND 100),
    attempts INTEGER NOT NULL DEFAULT 0 CHECK (attempts >= 0),
    max_attempts INTEGER NOT NULL DEFAULT 3 CHECK (max_attempts BETWEEN 1 AND 10),
    run_after TIMESTAMPTZ NOT NULL DEFAULT now(),
    leased_by TEXT NULL CHECK (leased_by IS NULL OR char_length(leased_by) <= 128),
    lease_expires_at TIMESTAMPTZ NULL,
    last_error_code TEXT NULL CHECK (last_error_code IS NULL OR char_length(last_error_code) <= 64),
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    finished_at TIMESTAMPTZ NULL
);

CREATE UNIQUE INDEX IF NOT EXISTS idx_durable_jobs_active_idempotency
    ON durable_jobs (job_kind, idempotency_key)
    WHERE status IN ('queued', 'running');

CREATE INDEX IF NOT EXISTS idx_durable_jobs_queued_claim
    ON durable_jobs (priority DESC, run_after ASC, created_at ASC)
    WHERE status = 'queued';

CREATE INDEX IF NOT EXISTS idx_durable_jobs_running_lease
    ON durable_jobs (lease_expires_at ASC)
    WHERE status = 'running';

CREATE INDEX IF NOT EXISTS idx_durable_jobs_admin_page
    ON durable_jobs (created_at DESC, job_id DESC);
