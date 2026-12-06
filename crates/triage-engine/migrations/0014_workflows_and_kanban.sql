-- 0014_workflows_and_kanban.sql
-- Visual Workflow DAG definitions/runs and Unified Operations Kanban Board (F15).
-- Strictly non-DB knowledge automation & advisory orchestration (ADR-002).

-- 1. Extend durable_jobs.job_kind CHECK constraint to include 'workflow_run'.
DO $$
DECLARE
    constraint_name TEXT;
BEGIN
    SELECT c.conname INTO constraint_name
    FROM pg_constraint c
    WHERE c.conrelid = 'durable_jobs'::regclass
      AND c.contype = 'c'
      AND pg_get_constraintdef(c.oid) LIKE '%job_kind%';

    IF constraint_name IS NOT NULL THEN
        EXECUTE format('ALTER TABLE durable_jobs DROP CONSTRAINT %I', constraint_name);
    END IF;

    ALTER TABLE durable_jobs
        ADD CONSTRAINT durable_jobs_job_kind_check CHECK (
            job_kind IN (
                'sop_freshness_audit',
                'knowledge_consistency_sync',
                'periodic_triage_report_draft',
                'hermes_eval_cycle',
                'workflow_run'
            )
        );
END $$;

-- 2. Declarative Visual Workflow definitions (xyflow-compatible graph JSON).
CREATE TABLE IF NOT EXISTS workflows (
    workflow_id UUID PRIMARY KEY,
    name TEXT NOT NULL CHECK (char_length(name) BETWEEN 1 AND 128),
    description TEXT NOT NULL DEFAULT '' CHECK (char_length(description) <= 1000),
    is_active BOOLEAN NOT NULL DEFAULT FALSE,
    trigger_kind TEXT NOT NULL CHECK (trigger_kind IN ('manual_trigger', 'schedule_trigger')),
    schedule_interval_secs INTEGER NULL CHECK (
        schedule_interval_secs IS NULL
        OR schedule_interval_secs BETWEEN 300 AND 604800
    ),
    graph_json JSONB NOT NULL,
    version INTEGER NOT NULL DEFAULT 1 CHECK (version >= 1),
    created_by UUID NULL REFERENCES users(user_id) ON DELETE SET NULL,
    updated_by UUID NULL REFERENCES users(user_id) ON DELETE SET NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    archived_at TIMESTAMPTZ NULL
);

CREATE INDEX IF NOT EXISTS idx_workflows_active_schedule
    ON workflows (is_active, trigger_kind)
    WHERE archived_at IS NULL;

CREATE INDEX IF NOT EXISTS idx_workflows_page
    ON workflows (updated_at DESC, workflow_id DESC);

-- 3. Immutable-snapshot Workflow runs.
CREATE TABLE IF NOT EXISTS workflow_runs (
    run_id UUID PRIMARY KEY,
    workflow_id UUID NOT NULL REFERENCES workflows(workflow_id) ON DELETE RESTRICT,
    workflow_version INTEGER NOT NULL CHECK (workflow_version >= 1),
    graph_snapshot JSONB NOT NULL,
    trigger_source TEXT NOT NULL CHECK (
        trigger_source IN ('manual_admin', 'scheduled_daemon', 'kanban_resume')
    ),
    status TEXT NOT NULL CHECK (
        status IN ('queued', 'running', 'waiting_approval', 'completed', 'failed', 'rejected')
    ),
    triggered_by UUID NULL REFERENCES users(user_id) ON DELETE SET NULL,
    durable_job_id UUID NULL REFERENCES durable_jobs(job_id) ON DELETE SET NULL,
    paused_node_id TEXT NULL CHECK (
        paused_node_id IS NULL OR char_length(paused_node_id) BETWEEN 1 AND 64
    ),
    summary TEXT NOT NULL DEFAULT '' CHECK (char_length(summary) <= 2000),
    error_code TEXT NULL CHECK (error_code IS NULL OR char_length(error_code) <= 64),
    started_at TIMESTAMPTZ NULL,
    finished_at TIMESTAMPTZ NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE INDEX IF NOT EXISTS idx_workflow_runs_page
    ON workflow_runs (created_at DESC, run_id DESC);

CREATE INDEX IF NOT EXISTS idx_workflow_runs_workflow
    ON workflow_runs (workflow_id, created_at DESC, run_id DESC);

-- 4. Per-node execution trace & scrubbed outputs.
CREATE TABLE IF NOT EXISTS workflow_node_runs (
    node_run_id UUID PRIMARY KEY,
    run_id UUID NOT NULL REFERENCES workflow_runs(run_id) ON DELETE CASCADE,
    node_id TEXT NOT NULL CHECK (char_length(node_id) BETWEEN 1 AND 64),
    node_kind TEXT NOT NULL CHECK (char_length(node_kind) BETWEEN 1 AND 64),
    status TEXT NOT NULL CHECK (
        status IN ('pending', 'running', 'waiting_approval', 'completed', 'skipped', 'failed')
    ),
    output_json JSONB NOT NULL DEFAULT '{}'::jsonb,
    error_code TEXT NULL CHECK (error_code IS NULL OR char_length(error_code) <= 64),
    started_at TIMESTAMPTZ NULL,
    finished_at TIMESTAMPTZ NULL,
    UNIQUE (run_id, node_id)
);

-- 5. Unified Operations Kanban Cards (human-actionable work items).
CREATE TABLE IF NOT EXISTS kanban_cards (
    card_id UUID PRIMARY KEY,
    title TEXT NOT NULL CHECK (char_length(title) BETWEEN 1 AND 200),
    description TEXT NOT NULL DEFAULT '' CHECK (char_length(description) <= 4000),
    column_status TEXT NOT NULL CHECK (
        column_status IN ('backlog', 'in_progress', 'awaiting_approval', 'blocked_failed', 'done')
    ),
    position INTEGER NOT NULL DEFAULT 0 CHECK (position >= 0),
    priority TEXT NOT NULL DEFAULT 'medium' CHECK (
        priority IN ('low', 'medium', 'high', 'urgent')
    ),
    card_kind TEXT NOT NULL DEFAULT 'manual' CHECK (
        card_kind IN ('workflow_task', 'sop_gap', 'approval', 'dead_letter', 'manual')
    ),
    workflow_id UUID NULL REFERENCES workflows(workflow_id) ON DELETE SET NULL,
    workflow_run_id UUID NULL REFERENCES workflow_runs(run_id) ON DELETE SET NULL,
    workflow_node_id TEXT NULL CHECK (
        workflow_node_id IS NULL OR char_length(workflow_node_id) BETWEEN 1 AND 64
    ),
    linked_gap_id UUID NULL,
    linked_job_id UUID NULL REFERENCES durable_jobs(job_id) ON DELETE SET NULL,
    assignee_user_id UUID NULL REFERENCES users(user_id) ON DELETE SET NULL,
    created_by UUID NULL REFERENCES users(user_id) ON DELETE SET NULL,
    review_note TEXT NULL CHECK (review_note IS NULL OR char_length(review_note) <= 1000),
    archived_at TIMESTAMPTZ NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE INDEX IF NOT EXISTS idx_kanban_cards_board
    ON kanban_cards (updated_at DESC, card_id DESC)
    WHERE archived_at IS NULL;

CREATE INDEX IF NOT EXISTS idx_kanban_cards_column_page
    ON kanban_cards (column_status, updated_at DESC, card_id DESC)
    WHERE archived_at IS NULL;

CREATE UNIQUE INDEX IF NOT EXISTS idx_kanban_cards_workflow_node_unique
    ON kanban_cards (workflow_run_id, workflow_node_id)
    WHERE workflow_run_id IS NOT NULL AND workflow_node_id IS NOT NULL;

CREATE UNIQUE INDEX IF NOT EXISTS idx_kanban_cards_dead_letter_unique
    ON kanban_cards (linked_job_id)
    WHERE linked_job_id IS NOT NULL AND card_kind = 'dead_letter';

-- 6. Least-privilege runtime grants for triage_app (when provisioned).
DO $$
BEGIN
    IF EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'triage_app') THEN
        GRANT SELECT, INSERT, UPDATE, DELETE ON workflows, workflow_runs, workflow_node_runs, kanban_cards TO triage_app;
    END IF;
END $$;
