-- Phase 3 Self-Hosted Non-DB Knowledge Automation & Human Approvals Queue (F8-self-hosted-automation).
-- Strictly advisory / non-DB per ADR-002: automation creates pending human-approval drafts, never auto-executes.

CREATE TABLE automation_runs (
    run_id UUID PRIMARY KEY,
    workflow_kind TEXT NOT NULL CHECK (
        workflow_kind IN (
            'sop_freshness_audit',
            'knowledge_consistency_sync',
            'periodic_triage_report_draft'
        )
    ),
    trigger_source TEXT NOT NULL CHECK (
        trigger_source IN ('manual_admin', 'scheduled_daemon')
    ),
    triggered_by UUID NULL REFERENCES users(user_id),
    status TEXT NOT NULL CHECK (status IN ('running', 'completed', 'failed')),
    items_scanned INT NOT NULL DEFAULT 0 CHECK (items_scanned >= 0),
    findings_count INT NOT NULL DEFAULT 0 CHECK (findings_count >= 0),
    summary TEXT NOT NULL CHECK (char_length(summary) <= 2000),
    started_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    finished_at TIMESTAMPTZ NULL,
    CHECK (
        (status = 'running' AND finished_at IS NULL)
        OR (status IN ('completed', 'failed') AND finished_at IS NOT NULL AND finished_at >= started_at)
    ),
    CHECK (
        (trigger_source = 'manual_admin' AND triggered_by IS NOT NULL)
        OR (trigger_source = 'scheduled_daemon' AND triggered_by IS NULL)
    )
);

CREATE INDEX idx_automation_runs_cursor
    ON automation_runs (started_at DESC, run_id DESC);

CREATE TABLE automation_approvals (
    approval_id UUID PRIMARY KEY,
    run_id UUID NOT NULL REFERENCES automation_runs(run_id) ON DELETE CASCADE,
    workflow_kind TEXT NOT NULL CHECK (
        workflow_kind IN (
            'sop_freshness_audit',
            'knowledge_consistency_sync',
            'periodic_triage_report_draft'
        )
    ),
    title TEXT NOT NULL CHECK (char_length(title) <= 256),
    draft_markdown TEXT NOT NULL CHECK (char_length(draft_markdown) <= 16000),
    draft_sha256 TEXT NOT NULL CHECK (draft_sha256 ~ '^[0-9a-f]{64}$'),
    status TEXT NOT NULL CHECK (status IN ('pending', 'approved', 'rejected')),
    reviewed_by UUID NULL REFERENCES users(user_id),
    review_note TEXT NULL CHECK (review_note IS NULL OR char_length(review_note) <= 1000),
    reviewed_at TIMESTAMPTZ NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    CHECK (
        (status = 'pending' AND reviewed_by IS NULL AND reviewed_at IS NULL)
        OR (status IN ('approved', 'rejected') AND reviewed_by IS NOT NULL AND reviewed_at IS NOT NULL)
    )
);

CREATE INDEX idx_automation_approvals_cursor
    ON automation_approvals (created_at DESC, approval_id DESC);
