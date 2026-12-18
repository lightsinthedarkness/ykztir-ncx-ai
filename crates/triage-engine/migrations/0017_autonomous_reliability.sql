-- F3.1 / D5. Keep schema 0017 on binary downgrade to 5030023.
-- Stop automation, API/approval handlers, Hermes and every other producer or
-- writer of durable_jobs (including enqueue_in_tx). Drain in-flight transactions.
-- Cancel/drain incompatible queued/running work, quarantine and remove all
-- incompatible rows including completed/dead_letter. Before restarting require:
-- SELECT count(*) FROM durable_jobs
-- WHERE job_kind NOT IN ('sop_freshness_audit','knowledge_consistency_sync',
--     'periodic_triage_report_draft','hermes_eval_cycle','workflow_run')
-- OR (job_kind='workflow_run' AND payload->>'mode'='resume');
-- Must be zero across ALL statuses, including admin lookahead and requeue.
-- Start old binaries with TRIAGE_SKIP_MIGRATIONS=true. Their default embedded
-- migrator rejects version 0017 missing from the old set.

ALTER TABLE durable_jobs DROP CONSTRAINT durable_jobs_job_kind_check,
    ADD CONSTRAINT durable_jobs_job_kind_check CHECK (job_kind IN (
        'sop_freshness_audit','knowledge_consistency_sync','periodic_triage_report_draft',
        'hermes_eval_cycle','workflow_run','outbox_sop_revision_sync','outbox_sop_archive_sync',
        'outbox_feedback_invalidate','outbox_feedback_kanban_escalate',
        'outbox_hermes_eval_provenance','hermes_proposal_submit')),
    ADD COLUMN dead_letter_escalated_at timestamptz;
CREATE INDEX idx_jobs_missing_escalation ON durable_jobs(updated_at,job_id)
    WHERE status='dead_letter' AND dead_letter_escalated_at IS NULL;

ALTER TABLE workflow_runs ADD COLUMN superseded_durable_job_id uuid,
    ADD COLUMN active_continuation_id uuid,
    ADD COLUMN active_continuation_gate_id text,
    ADD CHECK ((active_continuation_id IS NULL) = (active_continuation_gate_id IS NULL));
WITH ranked AS (
    SELECT run_id, row_number() OVER (
        PARTITION BY durable_job_id ORDER BY created_at DESC, run_id DESC) AS rn
    FROM workflow_runs WHERE durable_job_id IS NOT NULL
)
UPDATE workflow_runs w SET superseded_durable_job_id=w.durable_job_id,durable_job_id=NULL
FROM ranked r WHERE r.run_id=w.run_id AND r.rn>1;
CREATE UNIQUE INDEX idx_workflow_runs_durable_job_unique ON workflow_runs(durable_job_id)
    WHERE durable_job_id IS NOT NULL;

CREATE TABLE workflow_approval_decisions (
    run_id uuid NOT NULL REFERENCES workflow_runs(run_id) ON DELETE CASCADE,
    node_id text NOT NULL,
    approval_idempotency_key text NOT NULL,
    decision text NOT NULL CHECK (decision IN ('approve','reject')),
    actor_user_id uuid NOT NULL REFERENCES users(user_id),
    review_note text,
    decided_at timestamptz NOT NULL,
    PRIMARY KEY (run_id,node_id,approval_idempotency_key),
    UNIQUE (run_id,node_id)
);

ALTER TABLE kanban_cards ADD COLUMN linked_feedback_id uuid,
    ADD COLUMN auto_triage_lease_owner text CHECK (length(auto_triage_lease_owner)<=128),
    ADD COLUMN auto_triage_lease_until timestamptz,
    ADD COLUMN auto_triage_attempt_id uuid,
    ADD COLUMN auto_triage_cycle_id uuid,
    ADD COLUMN auto_triage_attempts integer NOT NULL DEFAULT 0 CHECK (auto_triage_attempts>=0),
    ADD COLUMN auto_triage_last_error text CHECK (length(auto_triage_last_error)<=128);
CREATE INDEX idx_kanban_cards_auto_triage_lease ON kanban_cards(auto_triage_lease_until)
    WHERE archived_at IS NULL AND column_status='in_progress'
        AND auto_triage_lease_owner IS NOT NULL AND assignee_user_id IS NULL;
-- Only cast well-formed historical markers, leaving malformed text untouched.
WITH markers AS (
    SELECT card_id,archived_at,created_at,
        substring(description FROM '\[feedback:([0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12})\]')::uuid AS feedback_id
    FROM kanban_cards WHERE card_kind='sop_gap'
), ranked AS (
    SELECT card_id,feedback_id,row_number() OVER (
        PARTITION BY feedback_id ORDER BY (archived_at IS NULL) DESC,created_at,card_id) AS rn
    FROM markers WHERE feedback_id IS NOT NULL
)
UPDATE kanban_cards c SET linked_feedback_id=r.feedback_id
FROM ranked r WHERE r.card_id=c.card_id AND r.rn=1;
CREATE UNIQUE INDEX idx_kanban_cards_feedback_unique ON kanban_cards(linked_feedback_id)
    WHERE linked_feedback_id IS NOT NULL;
ALTER TABLE kanban_card_comments ADD COLUMN dedupe_key text CHECK (length(dedupe_key)<=128);
CREATE UNIQUE INDEX idx_kanban_card_comments_dedupe ON kanban_card_comments(card_id,dedupe_key)
    WHERE dedupe_key IS NOT NULL;

ALTER TABLE sop_documents ADD COLUMN revision_seq bigint NOT NULL DEFAULT 1,
    ADD COLUMN content_sha256 text;
CREATE TABLE sop_revision_outbox_payloads (
    doc_id text NOT NULL, revision_seq bigint NOT NULL, doc_version integer NOT NULL,
    content_sha256 text NOT NULL, chunk_count integer NOT NULL, allow_rollback boolean NOT NULL,
    scrubbed_chunks_json jsonb NOT NULL, created_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (doc_id,revision_seq)
);
CREATE TABLE automation_sync_cursors (
    sync_kind text PRIMARY KEY, cursor_value text, cycle_id uuid NOT NULL,
    scanned_count bigint NOT NULL, drift_count bigint NOT NULL, updated_at timestamptz NOT NULL
);

ALTER TABLE eval_runs
    ADD COLUMN durable_job_id uuid REFERENCES durable_jobs(job_id) ON DELETE SET NULL,
    ADD COLUMN lease_owner text, ADD COLUMN lease_expires_at timestamptz,
    ADD COLUMN lease_attempt integer NOT NULL DEFAULT 1 CHECK (lease_attempt>=1),
    ADD COLUMN eval_stage text NOT NULL DEFAULT 'sampling'
        CHECK (eval_stage IN ('sampling','evaluating','proposing','finalizing','finished')),
    ADD COLUMN proposals_reserved integer NOT NULL DEFAULT 0 CHECK (proposals_reserved>=0),
    ADD COLUMN error_code text CHECK (length(error_code)<=128),
    ADD COLUMN provenance_synced_at timestamptz;
CREATE UNIQUE INDEX idx_eval_runs_durable_job_unique ON eval_runs(durable_job_id)
    WHERE durable_job_id IS NOT NULL;
UPDATE eval_runs SET lease_expires_at=started_at+interval '30 minutes' WHERE status='running';
UPDATE eval_runs SET eval_stage='finished' WHERE status<>'running';

ALTER TABLE eval_findings
    ADD COLUMN eval_attempts integer NOT NULL DEFAULT 1 CHECK (eval_attempts>=1),
    ADD COLUMN next_retry_at timestamptz,
    ADD COLUMN is_terminal_unmeasured boolean NOT NULL DEFAULT false,
    ADD COLUMN retry_lease_owner text, ADD COLUMN retry_lease_until timestamptz;
UPDATE eval_findings SET next_retry_at=now() WHERE faithfulness_score IS NULL;
CREATE TABLE eval_run_errors (
    run_id uuid NOT NULL REFERENCES eval_runs(run_id) ON DELETE CASCADE,
    session_id uuid NOT NULL, evaluator_version text NOT NULL, error_code text NOT NULL,
    created_at timestamptz NOT NULL, PRIMARY KEY(run_id,session_id)
);
CREATE TABLE eval_run_finding_attempts (
    run_id uuid NOT NULL REFERENCES eval_runs(run_id) ON DELETE CASCADE,
    session_id uuid NOT NULL, evaluator_version text NOT NULL,
    outcome text NOT NULL CHECK (outcome IN ('measured','null_verdict')),
    recorded_at timestamptz NOT NULL, PRIMARY KEY(run_id,session_id)
);
INSERT INTO eval_run_finding_attempts(run_id,session_id,evaluator_version,outcome,recorded_at)
SELECT DISTINCT ON (run_id,session_id) run_id,session_id,evaluator_version,
    CASE WHEN faithfulness_score IS NULL THEN 'null_verdict' ELSE 'measured' END,created_at
FROM eval_findings ORDER BY run_id,session_id,created_at DESC,finding_id DESC;

ALTER TABLE skill_proposals
    ADD COLUMN submission_state text CHECK (submission_state IN
        ('reserved','submitting','submitted','reconciling','failed')),
    ADD COLUMN commit_sha text CHECK (length(commit_sha) BETWEEN 7 AND 64),
    ADD COLUMN lease_owner text CHECK (length(lease_owner)<=128),
    ADD COLUMN reservation_lease_until timestamptz,
    ADD COLUMN submission_attempts integer NOT NULL DEFAULT 0 CHECK (submission_attempts>=0),
    ADD COLUMN last_submission_error text CHECK (length(last_submission_error)<=128),
    ADD COLUMN git_creation_token uuid, ADD COLUMN git_branch_created_at timestamptz,
    ADD COLUMN git_ref_created_oid text, ADD COLUMN git_worktree_path text;
UPDATE skill_proposals SET submission_state='submitted'
WHERE pr_url IS NOT NULL OR status IN ('pending_approval','approved','rejected');
UPDATE skill_proposals SET submission_state='reconciling',reservation_lease_until=now()
WHERE status='pending_benchmark' AND pr_url IS NULL AND commit_sha IS NULL;
ALTER TABLE skill_proposals ALTER COLUMN submission_state SET DEFAULT 'reserved',
    ALTER COLUMN submission_state SET NOT NULL;
UPDATE eval_runs r SET proposals_reserved=(SELECT count(*) FROM skill_proposals p WHERE p.run_id=r.run_id);
CREATE TABLE skill_proposal_artifacts (
    proposal_id uuid PRIMARY KEY REFERENCES skill_proposals(proposal_id) ON DELETE CASCADE,
    proposed_content text NOT NULL, pr_title text NOT NULL, regression_case_path text,
    regression_case_yaml text, artifact_sha256 text NOT NULL, base_commit_sha text NOT NULL,
    target_content_sha256 text NOT NULL, regression_content_sha256 text,
    created_at timestamptz NOT NULL DEFAULT now()
);
DO $$
BEGIN
    IF EXISTS (SELECT 1 FROM pg_roles WHERE rolname='triage_app') THEN
        REVOKE UPDATE, DELETE, TRUNCATE ON workflow_approval_decisions, sop_revision_outbox_payloads,
            eval_run_errors, eval_run_finding_attempts, skill_proposal_artifacts FROM triage_app;
        GRANT SELECT, INSERT ON workflow_approval_decisions, sop_revision_outbox_payloads,
            eval_run_errors, eval_run_finding_attempts, skill_proposal_artifacts TO triage_app;
        GRANT SELECT, INSERT, UPDATE ON automation_sync_cursors TO triage_app;
    END IF;
END $$;
