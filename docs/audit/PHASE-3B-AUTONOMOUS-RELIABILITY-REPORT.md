# Phase 3B — Autonomous Agent Reliability

**2026-12-18 · F3.1–F3.4 implemented and audited · Uncommitted, awaiting Owner commit approval**

The Owner gave [Phase 3A](PHASE-3A-AUTONOMOUS-RELIABILITY-AUDIT.md) conditional approval and authorized F3.1 to start. Audit B approved each slice. Audit C gave conditional approval with LOW findings and an informational note on F3.4. Phase 3C has not started.

The gate results and Owner decisions below come from the Verifier handoff in Orca dispatch `ctx_0e6c9d3b0585`. The documentation pass checked the source files, audit reports and Git snapshot without rerunning gates. The [checklist](../../tasks/todo-F3-autonomous-reliability.md) distinguishes delivered work from missing evidence.

## Scope and decisions D1–D8

The [implementation plan](../../tasks/plan-F3-autonomous-reliability.md) covers recovery after interrupted work, duplicate delivery and stale writes. The following decisions summarize [the specification, §4](../../spec/SPEC-F3-autonomous-reliability.md).

| Decision | Contract |
| --- | --- |
| D1 | Direct resume requires `expected_node_id`. Both approval paths check recorded decisions first, return existing state on exact replay and reject stale mismatches. |
| D2 | Commit the decision, workflow state, card and audit together. Only approval queues a continuation, whose binding survives retryable failures. |
| D3 | Claim unassigned backlog cards atomically with their audit. Only the current worker may write, the sweeper recovers expired attempts, and human takeover clears the lease. |
| D4 | Compare active versions, ordered chunk IDs and recomputed digests, and actual temporal records. Persist scan progress and require a full clean rescan within budget. |
| D5 | Preserve duplicates and backfill legacy state on upgrade. Before downgrade, stop producers, drain incompatible work and quarantine terminal new kinds and resume jobs. |
| D6 | Persist immutable proposal artifacts and per-run attempts in PostgreSQL. Count reservations separately and require confirmed submission for benchmarking, approval and proposal provenance. |
| D7 | Record Git ownership durably, verify parent, paths, hashes and trailers before adoption, and delete only owned refs at the expected tip. Preserve ambiguous refs. |
| D8 | Claim due NULL verdicts independently of sampling, with concurrency checks per session and evaluator version. Retry after 5, 15 and 45 minutes and stop on measurement or the fourth NULL. |

## Slices F3.1–F3.4

### F3.1 — Durable workflow execution (P1-08, A4)

[Migration 0017](../../crates/triage-engine/migrations/0017_autonomous_reliability.sql) adds the durable state. [Workflow execution](../../crates/triage-engine/src/workflows/service.rs) reuses the run and graph snapshot, fences writes by lease and continuation, and handles approval replay across the API and Kanban. The web caller supplies the expected node.

The [10 PostgreSQL tests](../../crates/triage-engine/tests/f31_postgres_live_test.rs) cover populated upgrade and rollback compatibility, retry without graph drift, crash after card creation, transient dependencies, worker restart, webhook responses, permanent failure, expired leases, approval replay and parallel workers. Round 2 finished with 658 workspace passes and 83.62% line coverage. Audit B approved round 2. Audit C gave conditional approval.

### F3.2 — Kanban autonomous recovery (P1-09, A5)

[Kanban recovery](../../crates/triage-engine/src/kanban/repo_postgres.rs) couples claims to audit writes, checks ownership on subsequent writes and recovers expired claims. [Investigation](../../crates/triage-engine/src/kanban/investigate.rs) deduplicates descriptions and comments across retries.

The [5 PostgreSQL tests](../../crates/triage-engine/tests/f32_postgres_live_test.rs) cover crashes after claim, description or comment writes, audit failure, escalation after exhausted attempts, human work and the oldest unfinished card metric. The workspace had 663 passes and 83.67% line coverage. Audit B approved. Audit C gave conditional approval.

### F3.3 — Knowledge consistency and transactional outbox (P1-10, A6, AC-F3-06a)

[SOP changes](../../crates/triage-engine/src/db/repositories/documents.rs) and [feedback](../../crates/triage-engine/src/db/repositories/feedback.rs) enqueue work in the same PostgreSQL transaction as the mutation. [Consistency sync](../../crates/triage-engine/src/automation/service.rs) resumes scans from a stored cursor, detects stale versions and repairs missing temporal data.

The [5 PostgreSQL tests](../../crates/triage-engine/tests/f33_postgres_live_test.rs) cover atomic mutations, feedback deduplication, SOP lifecycle recovery, stale events and paginated reconciliation with dual-active versions and hash checks. The workspace had 668 passes and 83.90% line coverage. Audit B approved round 2 with NEW-2 deferred. Audit C gave conditional approval.

### F3.4 — Hermes crash recovery, provenance outbox and sync (P1B-C04 1–8, AC-F3-06b, D6–D8)

[Hermes](../../crates/triage-engine/src/db/repositories/hermes.rs) records immutable attempts, reconciles reservations and queues provenance when submissions settle. The [Git](../../crates/hermes-eval/src/proposal/git_local.rs) and [HTTP](../../crates/hermes-eval/src/proposal/git_http.rs) sinks check existing work before adoption. Due NULL verdicts can be retried outside the sampling window.

The [8 PostgreSQL tests](../../crates/triage-engine/tests/f34_postgres_live_test.rs) cover crashes before Git and before acknowledgement, local commit failure, database outage during rollback, ambiguous HTTP timeout, stale reservations, provenance retry and selective NULL retry. After fix round 3 the workspace had 679 passes and 84.23% line coverage. Audit B approved on re-review. Audit C gave conditional approval.

Test-only changes isolated deterministic windows in [pipeline_e2e_test.rs](../../crates/hermes-eval/tests/pipeline_e2e_test.rs) and restored the unknown-kind simulation in [f31_postgres_live_test.rs](../../crates/triage-engine/tests/f31_postgres_live_test.rs). Final coverage ran without resetting the gate database.

## Gate receipts

These are successive workspace snapshots. Counts overlap across slices. The [gate definitions](../../CONSTRAINTS.md) and [stage commands](../../tasks/plan-F3-autonomous-reliability.md) identify the checks. The final Verifier figures take precedence over preliminary estimates in the reviews, including the F3.3 coverage estimate.

| Verifier receipt | F3.1 round 2 | F3.2 | F3.3 | F3.4 after fix round 3 |
| --- | --- | --- | --- | --- |
| PostgreSQL slice | 10 tests in workspace | 5 passed / 0 failed | 5 passed / 0 failed | 8 passed / 0 failed |
| Rust fmt and clippy | exit 0 | exit 0 | exit 0 | exit 0 |
| Workspace | 658 passed / 0 failed | 663 passed / 0 failed | 668 passed / 0 failed | **679 passed / 0 failed / 0 ignored** |
| `zero_db_policy` | 3/3 | 3/3 | 3/3 | 3/3 |
| Focused guards¹ | 7/4/3/7 | 7/4/3/7 | 7/4/3/7 | 7/4/3/7 |
| `llvm-cov` exit / lines | 0 / 83.62% | 0 / 83.67% | 0 / 83.90% | **0 / 84.23%** |
| Regions / functions | — | 80.93% / 76.24% | 81.00% / 76.52% | 81.05% / 76.71% |
| Tests passed under coverage | — | 663 | 668 | 679 |
| Gitleaks | 0 leaks | 0 leaks | 0 leaks | exit 0, `no leaks found` |
| `100x verify status` | 2/2 holds | 2/2 holds | 2/2 holds | 2/2 holds |
| Web | `tsc` exit 0, Vitest 19/19 | `tsc` exit 0, Vitest 19/19 | `tsc` exit 0, Vitest 19/19 | typecheck exit 0, 28 files / 330 tests passed |

¹ In order, `secret_scrubber`, `input_scrub`, `asset_review_gate`, `jev_redaction`. A dash means the handoff supplied no figure. The final invariants were `zero-db-and-ssh-policy` and `sop-doc-id-bounds-and-collision`. The Verifier reported `_sqlx_migrations` max version `17`.

| Final F3.4 check | Verifier receipt |
| --- | --- |
| Evals · `CI=1 node --test tests/*.test.mjs` | 313/313 passed, exit 0 |
| `validate_cases`, `validate_domain_pack`, `validate_ci` | Each exited 0 |
| `seed_fixtures --check` | OK, `files=6 bytes=6719` |
| Web · Node 24 · `pnpm exec vitest run`, `pnpm run typecheck` | 28 files / 330 tests passed, typecheck exit 0 |
| Linux VM · `pnpm build`, `check:bundle`, `check:offline` | Build exit 0, bundle OK (largest 389724 B, 13 files), offline OK (19 files) |

## Cross-lab audits

Report paths below are relative to `C:\Users\Administrator\.orca-pipeline\reports\` on the review host.

| Slice | Audit B | Audit C |
| --- | --- | --- |
| F3.1 | Round 2 **APPROVED** · `f31-audit-b-round2.md` | **CONDITIONAL APPROVAL** · LOW only · `f31-audit-c-nous.md` |
| F3.2 | **APPROVED** · `f32-audit-b.md` | **CONDITIONAL APPROVAL** · `f32-audit-c-nous.md` |
| F3.3 | Round 1 CONDITIONAL → round 2 **APPROVED** · `f33-audit-b.md`, `f33-audit-b-round2.md` | **CONDITIONAL APPROVAL** · `f33-audit-c-nous.md` |
| F3.4 | Round 1 CHANGES REQUESTED → round 2 **APPROVED** · `f34-audit-b.md`, `f34-audit-b-round2.md` | **CONDITIONAL APPROVAL** · LOW only plus INFO · `f34-audit-c-nous.md` |

F3.4 Audit B closed NEW-1 through NEW-3 (HIGH) and NEW-4 and NEW-5 (LOW). Fix round 3 addressed Audit C F1–F3 with a lease check before worktree creation, HTTPS validation for PR URLs and canonical path checks for cleanup. Audit B round 2 verified these fixes. Audit C's recorded verdict remains conditional.

## Deferred and accepted findings

- **F3.3 · Audit B NEW-2 · LOW** — The PostgreSQL transaction spans `scan_pages` calls to Qdrant. Shortening the transaction remains deferred operational hardening.
- **F3.4 · Audit C F4 · INFO** — A time-of-check/time-of-use window remains between checking and writing a worktree file in `write_worktree_file_no_symlinks`. Accepted for reporting only.
- The earlier Audit C reports retain their individual conditions. Only the dispositions above are recorded here as accepted or deferred by the close-out handoff.

## Uncommitted state

The Verifier snapshot on `main` at `5030023b16819ed27f7e774bf9ab1427d94db6e8` preceded this documentation sync. Local Git inspection before editing matched it. `git status --short` had **54 entries = 45 modified tracked files + 9 untracked files**. `git diff --shortstat` reported `45 files changed, 7346 insertions(+), 1643 deletions(-)`. Neither `Cargo.toml` nor `Cargo.lock` changed.

The untracked paths at that point were

```text
?? crates/triage-engine/migrations/0017_autonomous_reliability.sql
?? crates/triage-engine/tests/f31_postgres_live_test.rs
?? crates/triage-engine/tests/f32_postgres_live_test.rs
?? crates/triage-engine/tests/f33_postgres_live_test.rs
?? crates/triage-engine/tests/f34_postgres_live_test.rs
?? docs/audit/PHASE-3A-AUTONOMOUS-RELIABILITY-AUDIT.md
?? spec/SPEC-F3-autonomous-reliability.md
?? tasks/plan-F3-autonomous-reliability.md
?? tasks/todo-F3-autonomous-reliability.md
```

## What was NOT run

- `init.ps1` was not run.
- The optional environment-gated [triage_live_test.rs](../../crates/triage-engine/tests/triage_live_test.rs#L594) was not run. Its `points_upserted >= 1` assertion predates F3.3's queued PostgreSQL response. Updating this assertion remains a carry-over.
- No commit or push occurred for Phase 3B.

The slice counts identify 10 + 5 + 5 + 8 = 28 PostgreSQL cases. The handoff does not establish the separate F3.5 no-skip check for `postgres_trace_source_filters_active_sessions_and_detects_refusals`, the initial RED logs or a distinct refactor pass for each slice. Those checklist items remain open.

## Next step for the Owner

Review the uncommitted changes, including the untracked migration, tests and documents. Approve a single Phase 3B commit or separate commits per slice, then complete Phase 3B close-out. Phase 3C has not started.
