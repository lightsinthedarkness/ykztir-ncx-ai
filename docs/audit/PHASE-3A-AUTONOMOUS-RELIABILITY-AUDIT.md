# Phase 3A — Independent Validation & Gap Analysis: Autonomous Agent Reliability

- **Audit Date:** `2026-12-16` (Asia/Jakarta; revised `2026-12-17` after Audit A verification)
- **Target Repository:** `C:\Users\Administrator\LLM` (branch `main`, HEAD `5030023` — post-Phase 2B–2E checkpoint)
- **Baseline References:** `CODEX-INDEPENDENT-VALIDATION.md` (`P1-08`, `P1-09`, `P1-10`, `A4`–`A6`), `AUDIT-RAG-AGENTIK-2026-12-14.md`, `REMEDIATION-ROADMAP.md` (Phase 3), `PHASE-1B-FINAL-ACCEPTANCE.md` (§13.7 `P1B-C04`), `PHASE-2-IMPLEMENTATION-REPORT.md` (§5)
- **Audit Mode:** **Read-Only Static Code Inspection** (0 production code edits, 0 migrations applied, 0 VM/cargo runs, 0 live PostgreSQL/Qdrant/LLM calls).
- **Evidence Classification Legend:**
  - **Observed (code):** Directly read and verified against commit `5030023` with exact `file:line`.
  - **Simulated / inferred:** Behavioral consequence deduced from observed SQL/Rust control flow without executing against a live DB or daemon.
  - **Cannot confirm:** Runtime behavior, production/UAT data state, or live network/DB/LLM behavior not executable in this read-only docs-only audit.

---

## 1. Executive Summary & Phase 2 Impact Check

### 1.1 Did Phase 2 (`e92a307..5030023`) vs. Full Baseline (`cd0b493..5030023`) Change Phase 3A Scope?

**Observed (code / `git diff --numstat`):**
- **Phase 2 alone (`git diff --numstat e92a307 5030023`):**
  - Touched **zero** lines in `triage-automation.rs`, `workflows/*`, `kanban/*`, `jobs/*`, `api/handlers/feedback.rs`, `automation/service.rs`, or `hermes-eval/src/{pipeline.rs,sampler.rs,proposal/*,bin/*}`.
  - Modified only two Phase 3A-adjacent areas:
    1. `crates/triage-engine/src/api/handlers/admin.rs` (`+53/-0` lines: two new approved-asset caption re-indexing blocks at `468–491` inside `review_asset` and `608–636` inside `bulk_review_assets` — leaving the `P1-10`-audited `register_ingest` (`144–248`) and `archive_document` (`345–397`) paths **unchanged**).
    2. `crates/hermes-eval/src/source/mod.rs` (`+1/-1`), `crates/hermes-eval/src/source/postgres.rs` (`+137/-4`), and `crates/hermes-eval/tests/pipeline_e2e_test.rs` (`+111/-0`) for Phase 2B.1 evidence-trail projection compatibility (unrelated to `P1B-C04` crash recovery).
- **Full baseline range (`git diff --numstat cd0b493 5030023`, spanning Phase 1B `e92a307` + Phase 2 `5030023`):**
  - Includes the Phase 1B Hermes reliability changes landed in `e92a307` across `crates/hermes-eval/src/pipeline.rs` (`+124/-47`, e.g. `139–158`, `177–198`), `crates/hermes-eval/src/proposal/engine.rs` (`+236/-28`, e.g. `506–527`), `crates/hermes-eval/src/proposal/mod.rs` (`+2/-2`, `12–17`), `crates/triage-engine/src/db/repositories/hermes.rs` (`+311/-0`), and `crates/hermes-eval/src/source/postgres.rs` (`+221/-6`). Those Phase 1B commits explicitly deferred all 8 `P1B-C04` crash-recovery scenarios to Phase 3 (`PHASE-1B-FINAL-ACCEPTANCE.md:279–290`).
- **Migration Head Observed:** `crates/triage-engine/migrations/` currently contains `0001_auth.sql` through `0016_session_digest_and_tokens.sql`. Therefore, any new Phase 3 SQL migration MUST start at **`0017_*.sql`** (not `0015_*.sql`, which is already occupied by `0015_kanban_collaboration.sql`).

### 1.2 Finding Status & Severity Matrix

| ID | Area | Original Severity | Re-validated Status (`5030023`) | Touched Since Baseline? | Current Severity |
| :--- | :--- | :---: | :--- | :--- | :---: |
| **`P1-08`** | Durable Workflow Execution | `P1` | **CONFIRMED** (+2 new nuances found) | No (`e92a307..5030023` & `cd0b493..5030023`) | **`P1`** (holds) |
| **`A4`** | Daemon Error Classification & `complete()` Fence | `P1` | **CONFIRMED** | No | **`P1`** (holds) |
| **`P1-09`** | Kanban Autonomous Recovery | `P1` | **CONFIRMED** (+1 new nuance found) | No | **`P1`** (holds) |
| **`A5`** | Kanban Claim-Before-Audit Stranding | `P1` | **CONFIRMED** | No | **`P1`** (holds) |
| **`P1-10`** | Knowledge Consistency (PG / Qdrant / Temporal / Feedback / Hermes) | `P1` | **CONFIRMED** (+2 new nuances found) | Phase 2: `admin.rs` lines `468–491`, `608–636` only (outside `144–248`, `345–397`) | **`P1`** (holds) |
| **`A6`** | 200-Doc Cap, Non-Atomic TX B, 100-Card Feedback Dedupe | `P1` | **CONFIRMED** | No | **`P1`** (holds) |
| **`P1B-C04` (1–8)** | Hermes Crash-Recovery & Measured-Null Retry Policy | `P1` (Phase 3 Mandatory Backlog) | **CONFIRMED (8/8 open)** | Phase 2 (`e92a307..5030023`): `source/{mod.rs,postgres.rs}`, `pipeline_e2e_test.rs`; full range (`cd0b493..5030023`) also changed `pipeline.rs`, `proposal/{engine.rs,mod.rs}`, `db/repositories/hermes.rs` in `e92a307` | **`P1`** (holds) |

---

## 2. Detailed Audit: `P1-08` & `A4` — Durable Workflow Execution

### 2.1 Audit Checklist & Observed Evidence

1. **Idempotency & Stable Execution Identity — CONFIRMED (Gap Open)**
   - **Observed (code):** `crates/triage-engine/src/bin/triage-automation.rs:326-336` invokes `workflow_service.trigger_run(TriggerWorkflowRunInput { workflow_id, ..., durable_job_id: Some(claimed.job_id), ... })` on every `DurableJobKind::WorkflowRun` attempt.
   - **Observed (code):** `crates/triage-engine/src/workflows/service.rs:272-303` unconditionally creates a brand-new `run_id: Uuid::new_v4()` (line `287`) and calls `self.deps.workflows.create_run(...)` (`repo_postgres.rs:409-444`).
   - **Observed (code):** `crates/triage-engine/migrations/0014_workflows_and_kanban.sql:60-82` defines `durable_job_id UUID NULL REFERENCES durable_jobs(job_id) ON DELETE SET NULL` with **no `UNIQUE` constraint** on `durable_job_id`.
   - **Simulated / inferred:** On retry attempt 2 of the same `durable_job_id`, a second `workflow_runs` row with a new `run_id` is inserted. Consequently, both `UNIQUE (run_id, node_id)` on `workflow_node_runs` (`0014_workflows_and_kanban.sql:103`) and `idx_kanban_cards_workflow_node_unique (workflow_run_id, workflow_node_id)` (`0014_workflows_and_kanban.sql:144-146`) are bypassed, allowing already-succeeded nodes (e.g., `create_kanban_card`, `internal_webhook`) to execute a second time.

2. **Workflow Graph Snapshot — CONFIRMED (Drift on Retry)**
   - **Observed (code):** `workflow_runs.graph_snapshot JSONB NOT NULL` exists (`0014_workflows_and_kanban.sql:64`), and `execute_run` parses strictly from `run.graph_snapshot` (`crates/triage-engine/src/workflows/executor.rs:226`).
   - **Observed (code):** However, because `trigger_run` calls `self.get_workflow(input.workflow_id).await?` (`workflows/service.rs:276`) and copies `workflow.graph.clone()` (`service.rs:290`) on every retry of `durable_job_id`, any edit to the workflow definition between attempt 1 and attempt 2 causes attempt 2 to capture a **different** graph snapshot.

3. **Retry Classification, Backoff, & `A4` Daemon Handling — CONFIRMED**
   - **Observed (code):** `crates/triage-engine/src/workflows/executor.rs:173-209` (`execute_node_with_retries`) retries only `DependencyUnavailable | ModelUnavailable | TurnTimeout` up to `max_retries` (`0..=3`) with linear sleep `250ms * attempt` (`executor.rs:207`).
   - **Observed (code):** `crates/triage-engine/src/workflows/executor.rs:1195-1200` maps **all** non-2xx HTTP webhook responses (`!(200..300)`) — including permanent client errors `400`, `401`, `403`, `404`, `422` — to `TriageErrorCode::DependencyUnavailable`, making them retryable both in-node and at the durable job layer for **unhandled** node failures. Note that per `workflows/executor.rs:526-551`, a node failure handled by an `OnError` edge (`527-529`) increments `handled_error_count` and need not fail the workflow run or the durable job; durable retries apply only when an **unhandled** node failure (`530-559`) or service-level error fails the job.
   - **Observed (code) [`A4`]:** `crates/triage-engine/src/bin/triage-automation.rs:340-354` and `384-393` call `job_repo.fail(...)` unconditionally for all errors — including non-retryable `InvalidArgument` (lines `311-323`), `ToolNotAllowed` (`executor.rs:1145-1161`), `WorkflowNotFound` (`workflows/service.rs:169-176`, line `175` inside `get_workflow`), and `ReviewConflict` (`workflows/service.rs:276-281`, line `279` inside `trigger_run`). `SqlxDurableJobRepository::fail()` (`jobs/repo_postgres.rs:232-270`) has no `retryable: bool` / immediate dead-letter path; it always re-queues with exponential backoff `30 * 2^(attempts - 1)` capped at `3600s` (`jobs/mod.rs:157-163`) until `attempts >= max_attempts`.
   - **Observed (code) [`A4`]:** `crates/triage-engine/src/bin/triage-automation.rs:374-376` discards the `bool` lease-fence result: `let _ = job_repo.complete(claimed.job_id, &worker_id, claimed.attempts, Utc::now()).await?;` — unlike built-in workflows at lines `437-457` which log a warning when `completed == false`.

4. **Checkpoint Recovery (`workflow_node_runs`) — CONFIRMED (+New Nuance #1)**
   - **Observed (code):** `crates/triage-engine/src/workflows/executor.rs:245-294` loads `existing_node_runs` and skips `Completed` and `Skipped` nodes, while falling through for `Pending | Running` (`executor.rs:292`).
   - **Observed (code) [NEW NUANCE #1]:** At `executor.rs:283-288`, `WorkflowNodeStatus::Failed` executes `continue;`! Even once `durable_job_id` is bound to a single `run_id`, resuming a failed run with the current `execute_run` logic would **skip** the previously failed node instead of retrying it. Similarly, `WorkflowNodeStatus::WaitingApproval` at `executor.rs:289-291` executes `continue;` instead of preserving the paused run state.

5. **Lease Expiration, Reclaim vs. Fence, Heartbeat & Dead-Letter — PARTIAL (Gaps Open)**
   - **Observed (code):** `durable_jobs` already has `leased_by`, `lease_expires_at`, `attempts`, `max_attempts`, and `dead_letter` (`0011_durable_jobs.sql:16-23`). `SqlxDurableJobRepository::claim_next` (`jobs/repo_postgres.rs:130-173`) sweeps expired `running` leases: rows with `attempts >= max_attempts` transition to `dead_letter` (`last_error_code = 'LEASE_EXPIRED'`, `131-154`), while rows with `attempts < max_attempts` become eligible for reclaim via `FOR UPDATE SKIP LOCKED` (`158-165`).
   - **Observed (code) [Expiry vs. Reclaim distinction]:** Lease **expiry** (`lease_expires_at <= now`) only permits **reclaim** or dead-lettering by `claim_next` (`158-165`); it does **not** itself invalidate `complete()` (`jobs/repo_postgres.rs:212-220`) or `fail()` (`jobs/repo_postgres.rs:246-257`), which predicate solely on `(job_id, status = 'running', leased_by, attempts)` without checking `lease_expires_at > $now`. Until another worker actually reclaims or dead-letters the row, a late worker with an expired lease can still commit `complete()` or `fail()`.
   - **Observed (code) [Gaps]:**
     - When `claim_next` transitions an expired job to `dead_letter` (`jobs/repo_postgres.rs:131-154`), `triage-automation.rs` is never notified, so `workflow_service.escalate_dead_letter_job(...)` is **not** called for `LEASE_EXPIRED` dead-letter jobs (no Kanban `dead_letter` card is created).
     - `DurableJobRepository` (`jobs/mod.rs` / `jobs/repo_postgres.rs`) has **no lease renewal / heartbeat** method; a workflow run exceeding `DEFAULT_JOB_LEASE_SECS` (`300s`, `jobs/mod.rs:22`) becomes reclaimable mid-execution.
     - `triage-automation.rs:357-364, 396-403, 471-478` swallow errors from `escalate_dead_letter_job` via `let _ = ...`.

6. **Duplicate Side-Effect Prevention — CONFIRMED (Gap Open)**
   - **Observed (code):** `crates/triage-engine/src/workflows/executor.rs:1178-1182` sends `client.post(raw_url).json(&payload).send().await` with **no `Idempotency-Key` header**.
   - **Observed (code):** Kanban card deduplication (`idx_kanban_cards_workflow_node_unique`, `0014:144-146`) is scoped to `(workflow_run_id, workflow_node_id)` and is therefore defeated when retries create a new `workflow_run_id`.

7. **Human Approval Persistence & Replay — PARTIAL (+New Nuance #2 & Multi-Gate / Kanban Replay Gaps)**
   - **Observed (code):** `workflows/repo_postgres.rs:542-548` (`claim_waiting_run_for_resume`) acquires the row lock on `workflow_runs` via `SELECT status, paused_node_id FROM workflow_runs WHERE run_id = $1 FOR UPDATE`, then rejects with `ReviewConflict` only when the run is not in `waiting_approval` (`558-563`), has no `paused_node_id` (`567-572`), or when a supplied `expected_node_id` does not match `paused_node_id` (`573-582`), before updating and committing at `592-607`.
   - **Observed (code) [Multi-Gate & Kanban Replay Gaps Across Entry Points]:** Multi-gate workflows can advance from gate `g1` directly to gate `g2` (`workflows/executor.rs:1643-1664`).
     - *Direct HTTP API:* `POST /api/v1/admin/workflow-runs/{run_id}/resume` (`api/router.rs:155-157`) invokes `resume_workflow_run` (`api/handlers/workflows.rs:275-296`), which hardcodes `expected_node_id: None` (`287`); current callers `web/src/lib/api/client.ts:596-608`, `web/src/lib/api/client.test.ts:386-389` (which passes `review_note` as arg 3 and asserts only `review_note`), `web/src/features/admin/WorkflowsPage.tsx:407-416`, and `tests/workflows_kanban_api_test.rs:520-537, 801-828` omit `expected_node_id` (and `tests/workflows_kanban_api_test.rs:443-494` asserts immediate downstream completion after Kanban approval without running a queued continuation). **Simulated / inferred:** once a `g1` approval advances the run to `waiting_approval` at `g2`, a retried direct-API `g1` request is **not** rejected and will silently approve `g2`.
     - *Kanban `move_card`:* `kanban/service.rs:303-342` checks `expected_node_id: existing.workflow_node_id.clone()` (`335`) **only** while `existing.card_kind == KanbanCardKind::Approval && existing.column_status == KanbanColumn::AwaitingApproval` (`303-305`). **Simulated / inferred:** once a `g1` approval card has transitioned to `done` (or `blocked_failed`), a replayed `move_card` on that card bypasses `303-379` entirely and falls through to the ordinary `self.repo.move_column(...)` + `self.audit.append(...)` path (`kanban/service.rs:381-409`), mutating/re-auditing the card without validating workflow approval state.
   - **Observed (code) [NEW NUANCE #2 — Approve vs. Reject Post-Claim Non-Atomic Steps]:**
     - On **Approve** with a linked Kanban card (`workflows/service.rs:365-448`), **four** separate non-atomic operations execute after `claim_waiting_run_for_resume` commits (`repo_postgres.rs:607`): (1) linked `kanban.move_column(Done)` (`service.rs:381-400`, skipped only if no linked card exists), (2) `audit.append` (`service.rs:415`), (3) `upsert_node_run(Completed)` (`service.rs:419-437`), and (4) inline `execute_run` (`service.rs:438-447`).
     - On **Reject** (`workflows/service.rs:365-415, 449-524`), after `claim_waiting_run_for_resume` commits (`status = 'rejected'`), it executes: (1) linked `kanban.move_column(BlockedFailed)` (`381-400`), (2) `audit.append` (`415`), (3) `upsert_node_run(Failed)` for `paused_node_id` (`450-468`), (4) marking all remaining unexecuted nodes `Skipped` via a loop of `upsert_node_run` calls (`471-495`), and (5) `update_run(Rejected)` with the rejection summary (`496-514`).
   - **Simulated / inferred:** If the API process crashes after `claim_waiting_run_for_resume` commits (`status = 'running'`, `paused_node_id = NULL`) and before `execute_run` finishes, the run is stranded in `running`: when the original `durable_job` paused and its `complete()` fence succeeded (`triage-automation.rs:373-376`), that prior job was already marked `completed`, and no resume job was enqueued in `durable_jobs`. Similarly, a crash mid-rejection leaves downstream nodes un-skipped and summary un-updated. Furthermore, there is no approval idempotency key for safe client retries after a network timeout.

---

## 3. Detailed Audit: `P1-09` & `A5` — Kanban Autonomous Recovery

### 3.1 Audit Checklist & Observed Evidence

1. **Missing Lease Metadata on Claim — CONFIRMED**
   - **Observed (code):** `crates/triage-engine/src/kanban/repo_postgres.rs:588-620` (`claim_backlog_card_by_label`) runs `UPDATE kanban_cards SET column_status = 'in_progress', review_note = $2, updated_at = $3 WHERE card_id = (SELECT card_id FROM kanban_cards WHERE archived_at IS NULL AND column_status = 'backlog' AND $1 = ANY(labels) ... LIMIT 1 FOR UPDATE SKIP LOCKED)` against `&self.pool`. Notably, the predicate does **not** exclude `assignee_user_id IS NOT NULL` on backlog cards.
   - **Observed (code):** `migrations/0014_workflows_and_kanban.sql:107-134` and `0015_kanban_collaboration.sql:7-11` define **no** lease owner, lease expiry, attempt ID, or attempt counter columns on `kanban_cards`.

2. **Permanent Stranding in `in_progress` After Crash or Audit Failure (`A5`) — CONFIRMED (Split by Failure Window)**
   - **Observed (code) [`A5`]:** `crates/triage-engine/src/kanban/service.rs:647-665` (`claim_auto_triage_card`) calls `self.repo.claim_backlog_card_by_label(...)` starting at line `649` and awaits it at line `650` (committing `backlog -> in_progress` against `&self.pool` in `kanban/repo_postgres.rs:588-620`) **before** calling `self.audit.append(ev).await?` at line `665`.
   - **Observed (code):** `crates/triage-engine/src/kanban/investigate.rs:297-345` executes 3 separate non-atomic DB + audit mutations: `update_card` (`297-312`), `add_comment` (`315-326`), and `move_card` (`329-345`, which calls `kanban/service.rs:381-408` — committing `move_column` at `381-393` before `audit.append` at `408`).
   - **Observed (code):** `crates/triage-engine/src/bin/triage-automation.rs:492-514` only calls `run_auto_triage_tick`, which only claims `column_status = 'backlog'`. No stale-lease sweeper exists.
   - **Simulated / inferred (4 distinct failure windows; automatic stranding applies strictly before `move_column` commits and only to automatic recovery — a human can still move the card manually):**
     1. *After committed claim (`service.rs:649-650`, `repo_postgres.rs:588-620`) and before `update_card` (`investigate.rs:297-312`), including `audit.append` failure at `service.rs:665`:* card is stranded in `in_progress` with no description appendix and no AI comment (a crash here cannot duplicate a comment that was never inserted).
     2. *After `update_card` (`investigate.rs:297-312`) and before `add_comment` (`315-326`):* card is stranded in `in_progress` with the description appendix persisted; re-running investigation would duplicate the description appendix only.
     3. *After `add_comment` (`315-326`) and before `move_column` commits (`investigate.rs:329-345`, `service.rs:381-393`):* card is stranded in `in_progress` with both description appendix and AI comment persisted; re-running investigation would duplicate both.
     4. *After `move_column` commits (`service.rs:381-393`) and before/during `audit.append` (`service.rs:408`):* the card has already moved to `awaiting_approval` (not stranded in `in_progress`), but the move audit event is lost.

3. **Human vs. Agent Card Isolation — CONFIRMED (Gap Open)**
   - **Observed (code):** `kanban_cards` has `assignee_user_id` (`0014:128`) and `labels` (`0015:8`), but no `auto_triage_lease_owner` column. An already-assigned `backlog` card with label `auto-triage` passes `claim_backlog_card_by_label` (`repo_postgres.rs:593-609`), and a human engineer can manually drag an `auto-triage`-labelled card into `in_progress` (with or without assigning themselves). Without an explicit agent lease owner column and `assignee_user_id IS NULL` guards on both claim and sweep, a naive sweeper targeting `column_status = 'in_progress' AND 'auto-triage' = ANY(labels)` would hijack human-owned cards.

4. **Duplicate AI Comments & Duplicate Description Appendix on Re-claim — CONFIRMED (+New Nuance #3)**
   - **Observed (code):** `migrations/0015_kanban_collaboration.sql:18-25` (`kanban_card_comments`) has no `attempt_id` or `dedupe_key` column/unique index.
   - **Observed (code) [NEW NUANCE #3]:** `investigate.rs:279-312` appends `\n\n---\n[AI Investigation · ...]` to `card.description` via `update_card` without any idempotency marker check. As split in item 2 above, a retry after window #2 duplicates the description appendix, and a retry after window #3 duplicates both the description appendix and the AI comment.

5. **Escalation After N Attempts & Oldest Auto Card Age Metric — CONFIRMED (Missing)**
   - **Observed (code):** Neither `kanban/service.rs`, `kanban/investigate.rs`, nor `triage-automation.rs` tracks auto-triage attempt counts, escalates repeatedly failing cards to `blocked_failed`, or computes/emits an "oldest unfinished auto-triage card age" metric.

---

## 4. Detailed Audit: `P1-10` & `A6` — Knowledge Consistency

### 4.1 Audit Checklist & Observed Evidence

1. **Distinct Failure Windows in `admin.rs` + Swallowed Sync Failures — CONFIRMED (+New Nuance #4)**
   - **Observed (code) — Pre-Vector PG Check & Window (a): Failed vector write before PG mutation:**
     - `register_ingest` first runs TX A (`state.documents.verify_version_locked` at `crates/triage-engine/src/api/handlers/admin.rs:121-128`), returning the distinct `TriageErrorCode::StaleVersionRejected` (`stale_version_error` at `98-105, 127`) before local asset hashing (`130-134`), `ensure_collection` (`138-142`), and vector upsert (`144-176`). During vector upsert (`150-176`), `SopMemoryErrorCode::StaleVersionRejected` (`166-168`) likewise returns the distinct `stale_version_error(None, version)`, whereas exhausted `PartialUpsert` (`157-165`) and other vector errors (`169-174`) return `DependencyUnavailable` without mutating PG (leaving Qdrant potentially partially updated on exhausted `PartialUpsert`).
     - `archive_document` (`crates/triage-engine/src/api/handlers/admin.rs:345-355`) calls `state.vector_store.archive_document(&doc_id, now)` **first** and propagates Qdrant failure as `DependencyUnavailable` before calling `state.documents.archive`.
   - **Observed (code) — Window (b): Post-vector failure sub-windows (separating PG mutation, asset write, and audit failure per `db/repositories/documents.rs:344-362`):**
     - *Window (b1) — Failed PG promotion or archive after Qdrant success:* In `register_ingest` (`admin.rs:144-176` → `191`), if `documents.promote_version` fails before committing, Qdrant has already activated the new version (and deactivated/pruned prior points) while PG has **not** promoted — creating PG ↔ Qdrant version drift. In `archive_document` (`admin.rs:345-355` → `355`), if `documents.archive` fails before persisting, Qdrant has deactivated the document while PG still reports it active.
     - *Window (b2) — Failed asset write after committed PG promotion:* `documents.promote_version` commits its own transaction at `db/repositories/documents.rs:344-347` **before** `assets.upsert_many` (`admin.rs:192`) runs. If `assets.upsert_many` fails, the PG document promotion is **already committed in place** (matching Qdrant), while `sop_assets` and the `DocumentRegistered` audit event are incomplete/missing.
     - *Window (b3) — Failed audit after committed PG promotion or archive:* Because `documents.promote_version` commits at `db/repositories/documents.rs:344-347` and `documents.archive` persists directly on `&self.pool` at `db/repositories/documents.rs:352-362` **before** `audit.append` (`admin.rs:193-210` and `admin.rs:362-373`), an `audit.append` failure **leaves the PG document promotion or archive committed in place** (alongside Qdrant), while returning an error to the caller and dropping the audit trail.
   - **Observed (code) — Window (c): Post-commit temporal memory warning with HTTP success return:**
     - `crates/triage-engine/src/api/handlers/admin.rs:212-234, 236-248`: `register_ingest` swallows `state.temporal_memory.record_sop_revision(...)` failures with `tracing::warn!` (`229-233`) and returns `201 Created` (`236-248`).
     - `crates/triage-engine/src/api/handlers/admin.rs:374-391, 392-397`: `archive_document` swallows `state.temporal_memory.record_sop_archive(...)` failures with `tracing::warn!` (`386-390`) and returns `200 OK` (`392-397`).
     - `crates/triage-engine/src/api/handlers/feedback.rs:171-189`: `submit_session_feedback` (`Unhelpful`) swallows `state.temporal_memory.invalidate_incident_for_session(...)` failures with `tracing::warn!`.
     - `crates/triage-engine/src/api/handlers/feedback.rs:190-197, 298-328`: `escalate_unhelpful_feedback_to_kanban` swallows Kanban creation errors with `tracing::warn!` (`321-327`) and audit errors with `let _ = ...` (`300`).
     - **[NEW NUANCE #4] Observed (code):** `crates/hermes-eval/src/pipeline.rs:289-317` also swallows `memory.record_eval_provenance(...)` failures with `tracing::warn!` after `finish_run` commits, with no durable outbox retry.

2. **Non-Atomic "TX B" & Bounded Dedupe (`A6`) — CONFIRMED**
   - **Observed (code) [`A6`]:** `crates/triage-engine/src/api/handlers/admin.rs:178-210` is labeled `// TX B: registry promotion, asset rows and the audit record`, but executes `documents.promote_version` (`191`, which commits its own transaction at `db/repositories/documents.rs:344-347`), `assets.upsert_many` (`192`), and `audit.append` (`193-210`) as **three separate non-atomic calls**, producing Windows (b1), (b2), and (b3) above (where failures in `assets.upsert_many` or `audit.append` leave the PG `sop_documents` promotion committed in place). Similarly, `archive_document` commits `documents.archive` (`db/repositories/documents.rs:352-362`) separately from `audit.append` (`admin.rs:362-373`).
   - **Observed (code) [`A6`]:** `crates/triage-engine/src/api/handlers/feedback.rs:230-250` deduplicates Kanban escalation for unhelpful feedback by listing at most `limit: 100` `SopGap` cards (`238`) and scanning `description.contains(&marker)` in memory. Once >100 `SopGap` cards exist, duplicate cards can be created; additionally, no DB unique constraint backs feedback-to-Kanban deduplication.

3. **`exec_consistency_sync` Gaps (`A6` + Hermes Gap) — CONFIRMED (+New Nuance #5)**
   - **Observed (code):** `crates/triage-engine/src/automation/service.rs:31, 100-122` (`collect_active_documents`) hard-caps scanning at `MAX_AUTOMATION_SCAN_ITEMS = 200` and sets `include_archived: false` (`104`).
   - **Observed (code):** `crates/triage-engine/src/automation/service.rs:275-332` (`exec_consistency_sync`):
     - Compares only `vector_store.active_version(&doc.doc_id)` against `doc.active_version` for those ≤200 active docs (and `max(active_version)` cannot detect simultaneously active `v1` and `v2` points or same-version chunk corruption).
     - **Never checks archived documents** (an archived doc that failed Qdrant deactivation or was partially restored is invisible).
     - **Never checks content hash** (`content_sha256` / chunk count parity).
     - Calls only `self.temporal_memory.health().await?` (`307`), reporting aggregate counts (`active_edges`, `invalidated_edges`, `total_episodes`) without reconciling per-`(doc_id, version, hash, is_archived)` relations in `temporal_entities`/`temporal_edges` or Graphiti sidecar.
     - **[NEW NUANCE #5] Observed (code):** `exec_consistency_sync` has **zero coverage** of Hermes tables (`eval_runs`, `eval_findings`, `skill_proposals` in `0007_hermes_eval.sql`) and zero coverage of `triage_feedback` (`unhelpful` sessions whose temporal incident was never invalidated or whose Kanban card is missing).

4. **Transactional Outbox Feasibility Over Existing `durable_jobs` — VERIFIED FEASIBLE**
   - **Observed (code):** `0011_durable_jobs.sql` and `0014_workflows_and_kanban.sql:5-30` already establish the pattern of extending `durable_jobs.job_kind` via `ALTER TABLE durable_jobs DROP/ADD CONSTRAINT durable_jobs_job_kind_check`.
   - **Simulated / inferred:** Adding outbox job kinds (e.g., `outbox_sop_revision_sync`, `outbox_sop_archive_sync`, `outbox_feedback_invalidate`, `outbox_feedback_kanban_escalate`, `outbox_hermes_eval_provenance`, `hermes_proposal_submit`) and enqueuing them inside the **same `sqlx::Transaction<'_, Postgres>`** as `promote_version`, `archive`, `submit_feedback`, or `finish_run` (with PG committed first so vector-first drift is eliminated) requires **zero new distributed infrastructure** (no Kafka, no RabbitMQ, no Debezium) and reuses `FOR UPDATE SKIP LOCKED`, exponential backoff, and dead-letter escalation in `triage-automation`.

---

## 5. Detailed Audit: `P1B-C04` — 8 Mandatory Crash-Recovery Scenarios (Hermes)

The 8 scenarios below are reproduced **literally** from `docs/audit/PHASE-1B-FINAL-ACCEPTANCE.md` (§13.7, lines `283–290`) and freshly audited against `crates/hermes-eval/src/{pipeline.rs,sampler.rs,proposal/git_local.rs,proposal/git_http.rs,bin/hermes-eval-daemon.rs,source/postgres.rs}` and `crates/triage-engine/{migrations/0007_hermes_eval.sql,src/db/repositories/hermes.rs}`.

| # | Verbatim Scenario (`PHASE-1B-FINAL-ACCEPTANCE.md:283–290`) | Observed (code) (`file:line`) | Simulated / Inferred Outcome & Gap | Design Closure (No New Infra) |
| :-: | :--- | :--- | :--- | :--- |
| **1** | **Crash after database reservation before Git submit** (row `pending_benchmark` tertinggal tanpa branch Git). | `pipeline.rs:197-207` inserts `pending_benchmark` via `create_proposal` (`db/repositories/hermes.rs:981-990`, `UNIQUE(branch_name)` at `0007:62`). `has_proposal_branch` (`db/repositories/hermes.rs:966-979`, called at `pipeline.rs:156-158`) skips any existing `branch_name`. | *Inferred:* Crash before `submit_proposal` (`pipeline.rs:211`) leaves an orphaned `pending_benchmark` row with no branch/PR that permanently blocks re-submission of that `branch_name`. | Store validated immutable artifact in PG + `submission_state = 'reserved'` + `reservation_lease_until` + atomic `hermes_proposal_submit` outbox job in same PG TX; reconciler re-drives or expires unsubmitted reservations. |
| **2** | **Crash after successful Git side effect before persistence acknowledgement** (`pr_url` / `eval_runs` status belum tercatat). | `hermes-eval-daemon.rs:109-112` uses `LocalBranchPrSink`, whose `submit_proposal` (`git_local.rs:274-283`) returns `pr_url: None, commit_sha: Some(...)` even on success; `HttpGitPrSink` (`git_http.rs:122-153`) returns `pr_url: parsed.html_url, commit_sha: None`. `pipeline.rs:232-250` calls `update_proposal_pr_url` (`db/repositories/hermes.rs:1021-1044`, errors swallowed with `warn!`) only when `pr_url` is `Some`, and calls `finish_run` separately at `287`. | *Inferred:* Crash **before** URL persistence (HTTP sink) leaves `pr_url = NULL` and `eval_runs.status = 'running'`; crash **after** URL persistence (or on local sink where `pr_url` is always `None`) still leaves `commit_sha` unrecorded and `eval_runs` stuck `running` with `proposals_created = 0`. | Persist `commit_sha` and `pr_url` via idempotent outbox/reconciler that verifies Git/HTTP ownership proof and adopts existing side effects; add `eval_runs.lease_expires_at` sweeper to finalize orphaned `running` runs with exact counts. |
| **3** | **Local branch created but commit failed** (partial local Git state). | `git_local.rs:229-247` runs `git worktree add -b <branch>` (forbidding `-B`) and constructs `WorktreeGuard` (`90-99`), which removes only the worktree directory on `drop`, not the branch ref. If `git add`/`git commit` fails (`git_local.rs:274-275`), `pipeline.rs:258-268` calls `delete_pending_proposal` (`db/repositories/hermes.rs:1046-1056`). | *Inferred:* An empty local branch remains at `base_ref` while the DB row is deleted; subsequent attempts fail `git worktree add -b` (`already exists`). Also `drop` does not execute on `SIGKILL`. | Record durable creation evidence tied to reservation + worktree; replace separate inspect+`branch -D` with atomic ownership-fenced `git update-ref -d refs/heads/<branch> <base_commit_sha>`; verify parent/paths/hashes/trailers before adoption; preserve foreign/unknown refs. |
| **4** | **Reservation rollback failure** (`delete_pending_proposal` gagal saat DB tidak tersedia sesudah sink error). | `pipeline.rs:258-268` invokes conditional `delete_pending_proposal(proposal_id)` (`db/repositories/hermes.rs:1046-1056`, guarding `status = 'pending_benchmark' AND benchmark_report_sha256 IS NULL`) and swallows DB errors with `tracing::warn!`. | *Inferred:* If DB is unavailable during rollback after sink error, the `pending_benchmark` row stays in PG and permanently blocks `branch_name` via `has_proposal_branch` (`db/repositories/hermes.rs:966-979`). | Replace best-effort inline delete with durable state machine (`reserved` → `submitting` → `reconciling` / `submitted` / `failed`) + lease TTL so expired reservations are reconciled once DB returns. |
| **5** | **Ambiguous external submission result** (network timeout pasca HTTP/Git request terkirim). | `git_http.rs:111-153` sends `POST /pulls` without `Idempotency-Key`, without `Hermes-Proposal-Id`/`Hermes-Artifact-Sha256` markers in the PR body (`111-126`), and without pre-flight/post-timeout lookup; any transport error (`129-134`) or non-2xx HTTP status (`135-140`) returns `DependencyUnavailable`, causing `pipeline.rs:258-268` to attempt `delete_pending_proposal`. | *Inferred:* On network timeout after the remote server created the Draft PR, deleting the DB row leaves an untracked external PR; HTTP `422` ("already exists") is a **possible subsequent response** on retry (not an observed loop in current code) that would be misclassified as retryable `DependencyUnavailable`. | Send `Idempotency-Key: hermes:<branch_name>` AND both PR body markers (`Hermes-Proposal-Id`, `Hermes-Artifact-Sha256`) on `POST /pulls`, perform mandatory verified `inspect_existing` (`GET /pulls?head=...&state=all` matching repo/head/base/state/evidence, exempting `408`/`429` as transient) before submit and after timeout/422; never blindly delete on timeout; bound unmatched `422` as terminal failure. |
| **6** | **Stale reservation reconciliation** (lease/TTL reconciliation untuk `pending_benchmark` tanpa branch/PR). | `0007_hermes_eval.sql:52-81` defines no lease/TTL or `submission_state` columns; neither `hermes-eval-daemon.rs` nor `triage-automation.rs` sweeps stale `pending_benchmark` rows or expired `running` `eval_runs`. | *Inferred:* Any stale reservation or orphaned `running` `eval_runs` row remains stuck indefinitely without manual SQL intervention. | Add `submission_state`, `lease_owner`, `reservation_lease_until`, `submission_attempts`, `last_submission_error` on `skill_proposals` + `lease_expires_at` on `eval_runs`, with fenced reconciler in `hermes-eval-daemon` (backfilling legacy rows in `0017`). |
| **7** | **Durable retry and recovery** (transactional outbox / durable job queue dengan idempotency key eksternal). | `hermes-eval-daemon.rs:150-233` claims `HermesEvalCycle` from `durable_jobs`, but `pipeline.rs:47-62` creates a new `eval_runs` row per attempt, submits proposals inline without outbox (`211-250`), swallows `record_eval_provenance` (`289-317`), and `hermes-eval-daemon.rs:213-222` calls `job_repo.fail(...)` without retryability classification or dead-letter escalation. | *Inferred:* Retries duplicate `eval_runs`, drop provenance syncs, and waste retries on permanent errors. | Bind `eval_runs.durable_job_id` (unique), move proposal submission (`hermes_proposal_submit`) & eval provenance (`outbox_hermes_eval_provenance`) to transactional outbox with deterministic idempotency keys, classify retryable vs permanent errors, and escalate dead-letters. |
| **8** | **Judge `Ok(EvalVerdict { faithfulness_score: None })` retry policy** (kebijakan re-evaluation selektif untuk verdict terukur-null). | `pipeline.rs:106-113` logs evaluator `Err` without inserting a finding (leaving the session eligible for re-sampling on a later cycle without scheduling a timed retry). Conversely, `Ok(EvalVerdict { faithfulness_score: None })` inserts a row via `insert_finding` (`db/repositories/hermes.rs:904-912`, `ON CONFLICT (session_id, evaluator_version) DO NOTHING`); `sampler.rs:82-99` calls `has_finding` (`db/repositories/hermes.rs:884-902`) over candidates from `source/postgres.rs:310-320` and skips any session with an existing row regardless of `faithfulness_score IS NULL`. | *Inferred:* Measured-null verdicts are **permanently locked out** from re-evaluation for that `evaluator_version` (whereas evaluator `Err` is merely left eligible without backoff scheduling). | Add `eval_attempts`, `next_retry_at`, `is_terminal_unmeasured`, `retry_lease_owner`, `retry_lease_until` to `eval_findings`; claim due null-retry rows independently of the rolling sampling window with attempt/due CAS; enforce bounded attempts (`1..=4`, delays `5m`/`15m`/`45m`) and conditional upsert protecting measured (`IS NOT NULL`) rows. |

---

## 6. Scope Inspected & Verification Limitations

### 6.1 Files Inspected (Commit `5030023`)
- `CONSTRAINTS.md`, `DESIGN.md`, `PRD.md`, `docs/adr/ADR-002-*.md`, `docs/adr/ADR-003-*.md`
- `docs/audit/{CODEX-INDEPENDENT-VALIDATION.md,AUDIT-RAG-AGENTIK-2026-12-14.md,REMEDIATION-ROADMAP.md,PHASE-1B-FINAL-ACCEPTANCE.md,PHASE-2-IMPLEMENTATION-REPORT.md}`
- `crates/triage-engine/migrations/{0007_hermes_eval.sql,0011_durable_jobs.sql,0014_workflows_and_kanban.sql,0015_kanban_collaboration.sql}`
- `crates/triage-engine/src/{error.rs,http_client.rs,agent/skills.rs,bin/triage-automation.rs}`
- `crates/triage-engine/src/jobs/{mod.rs,repo_postgres.rs}`
- `crates/triage-engine/src/workflows/{service.rs,repo_postgres.rs,executor.rs}`
- `crates/triage-engine/src/kanban/{service.rs,repo_postgres.rs,investigate.rs}`
- `crates/triage-engine/src/api/{mod.rs,router.rs}`
- `crates/triage-engine/src/api/handlers/{admin.rs,feedback.rs,jobs.rs,workflows.rs,hermes.rs}`
- `crates/triage-engine/src/automation/service.rs`
- `crates/triage-engine/src/memory/{service.rs,repo_postgres.rs}`
- `crates/triage-engine/src/db/repositories/{documents.rs,hermes.rs}`
- `crates/sop-memory-rag/src/{store.rs,transport.rs}`
- `crates/triage-engine/tests/workflows_kanban_api_test.rs`
- `crates/hermes-eval/src/{pipeline.rs,sampler.rs,source/postgres.rs,proposal/mod.rs,proposal/git_local.rs,proposal/git_http.rs,bin/hermes-eval-daemon.rs}`
- `crates/hermes-eval/tests/pipeline_e2e_test.rs`
- `web/src/lib/api/{client.ts,client.test.ts}`, `web/src/features/admin/WorkflowsPage.tsx`

### 6.2 What Could NOT Be Verified (Cannot Confirm)
- **Live PostgreSQL / Qdrant / Graphiti / Git server execution:** No database queries, migrations, or fault-injection tests were executed in this read-only docs-only dispatch.
- **Live UAT database state:** Cannot confirm whether any stranded `in_progress` Kanban cards, orphaned `pending_benchmark` proposals, duplicate `workflow_runs.durable_job_id` rows, or drifted Qdrant/temporal-memory records currently exist on the UAT server (`lightvela-vm`).
- **Live LLM / Judge latency & null-verdict rate:** Cannot confirm real-world frequency of `EvalVerdict { faithfulness_score: None }` under live `Qwen3` models.
- **Compiler / test execution:** No `cargo` or VM commands were run per dispatch hard scope.
