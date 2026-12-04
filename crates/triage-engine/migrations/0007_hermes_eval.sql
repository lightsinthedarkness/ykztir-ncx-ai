-- Loop 2 Hermes Continuous Auto-Evaluation & Skill Evolution (F6-hermes-eval-loop, spec §5).

CREATE TABLE eval_runs (
    run_id UUID PRIMARY KEY,
    evaluator_version TEXT NOT NULL,
    source_kind TEXT NOT NULL CHECK (source_kind IN ('postgres', 'langfuse')),
    sampled_fail_count INT NOT NULL DEFAULT 0 CHECK (sampled_fail_count >= 0),
    sampled_pass_count INT NOT NULL DEFAULT 0 CHECK (sampled_pass_count >= 0),
    evaluated_count INT NOT NULL DEFAULT 0 CHECK (evaluated_count >= 0),
    unmeasured_count INT NOT NULL DEFAULT 0 CHECK (unmeasured_count >= 0),
    proposals_created INT NOT NULL DEFAULT 0 CHECK (proposals_created >= 0),
    status TEXT NOT NULL CHECK (status IN ('running', 'completed', 'failed')),
    started_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    finished_at TIMESTAMPTZ
);

CREATE INDEX idx_eval_runs_cursor ON eval_runs (started_at DESC, run_id DESC);

CREATE TABLE eval_findings (
    finding_id UUID PRIMARY KEY,
    run_id UUID NOT NULL REFERENCES eval_runs(run_id) ON DELETE CASCADE,
    session_id UUID NOT NULL,
    evaluator_version TEXT NOT NULL,
    segment TEXT NOT NULL CHECK (segment IN ('EBIS', 'RETAIL', 'WIBS', 'GENERAL')),
    sample_bucket TEXT NOT NULL CHECK (sample_bucket IN ('fail', 'pass')),
    judge_provider TEXT NOT NULL,
    judge_fallback BOOLEAN NOT NULL DEFAULT FALSE,
    faithfulness_score REAL CHECK (
        faithfulness_score IS NULL
        OR (faithfulness_score >= 0.0 AND faithfulness_score <= 1.0)
    ),
    discipline_ok BOOLEAN NOT NULL,
    advisory_only_ok BOOLEAN NOT NULL,
    failure_category TEXT CHECK (
        failure_category IS NULL
        OR failure_category IN (
            'citation_gap',
            'hallucination',
            'premature_verdict',
            'formatting_loss',
            'refusal_false_positive',
            'other'
        )
    ),
    reason TEXT NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (session_id, evaluator_version)
);

CREATE INDEX idx_eval_findings_run ON eval_findings (run_id);

CREATE TABLE skill_proposals (
    proposal_id UUID PRIMARY KEY,
    run_id UUID NOT NULL REFERENCES eval_runs(run_id) ON DELETE CASCADE,
    segment TEXT NOT NULL CHECK (segment IN ('EBIS', 'RETAIL', 'WIBS', 'GENERAL')),
    target_path TEXT NOT NULL CHECK (target_path IN (
        'skills/ebis.md',
        'skills/retail.md',
        'skills/wibs.md',
        'skills/general.md'
    )),
    branch_name TEXT NOT NULL UNIQUE,
    pr_url TEXT,
    diff_summary TEXT NOT NULL,
    proposed_content_sha256 TEXT NOT NULL CHECK (char_length(proposed_content_sha256) = 64),
    benchmark_passed BOOLEAN NOT NULL DEFAULT FALSE,
    benchmark_report_sha256 TEXT CHECK (
        benchmark_report_sha256 IS NULL OR char_length(benchmark_report_sha256) = 64
    ),
    status TEXT NOT NULL CHECK (
        status IN ('pending_benchmark', 'pending_approval', 'approved', 'rejected')
    ),
    reviewed_by UUID REFERENCES users(user_id),
    review_note TEXT,
    reviewed_at TIMESTAMPTZ,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    CHECK (
        (status NOT IN ('pending_approval', 'approved'))
        OR (benchmark_passed = TRUE AND benchmark_report_sha256 IS NOT NULL)
    )
);

CREATE INDEX idx_skill_proposals_cursor ON skill_proposals (created_at DESC, proposal_id DESC);
CREATE INDEX idx_skill_proposals_status_segment ON skill_proposals (status, segment);
