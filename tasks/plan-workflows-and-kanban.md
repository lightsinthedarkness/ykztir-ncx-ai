# Implementation Plan — Visual Workflow Builder & Unified Operations Kanban (`F15-workflows-and-kanban`)

- **Spec:** [SPEC-workflows-and-kanban.md](../spec/SPEC-workflows-and-kanban.md)
- **Branch:** `feat/F15-workflows-and-kanban`
- **Methodology:** `incremental-implementation` + `test-driven-development` (RED → GREEN → REFACTOR) + fresh-context adversarial review before merge.

---

## Slice Breakdown & Execution Order

### Task 0 — Frontend Visual Canvas CSP & Bundle Spike (`web/`)
- **Goal:** Verify empirically whether `@xyflow/react` (`xyflow/xyflow`, MIT) satisfies ALL 4 hard constraints under strict `PORTAL_CSP` (`style-src 'self'`, zero `'unsafe-inline'`):
  1. `pnpm --dir web audit --prod` (`0` vulnerabilities)
  2. `pnpm --dir web run check:bundle` (all JS chunks `<= 500,000 B`)
  3. `pnpm --dir web run check:offline` (`0` external hosts)
  4. Headless Playwright CSP check against `PORTAL_CSP` (`0` `securitypolicyviolation` events when rendering/dragging/zooming/connecting nodes)
- **Decision Gate:** Lock `@xyflow/react` if all 4 pass; otherwise lock the zero-CSP pure React + SVG geometry `WorkflowCanvas` (identical `xyflow`-compatible JSON schema). Record observed spike output before Task 4.

### Task 1 — Migration `0014`, Shared Enums, Error Codes & Audit Events (`crates/triage-engine`)
- Add `crates/triage-engine/migrations/0014_workflows_and_kanban.sql` (extend `durable_jobs.job_kind` CHECK to include `'workflow_run'`; create `workflows`, `workflow_runs`, `workflow_node_runs`, `kanban_cards`, indexes, and conditional `triage_app` grants).
- Update `MIGRATOR` doc in `crates/triage-engine/src/lib.rs`.
- Add `DurableJobKind::WorkflowRun` in `crates/triage-engine/src/jobs/mod.rs` and update `repo_memory.rs` / `repo_postgres.rs` / `triage-automation.rs` match arms.
- Add `TriageErrorCode::{WorkflowNotFound, WorkflowRunNotFound, KanbanCardNotFound}` (`40` → `43`) + `AuditEventKind::{WorkflowSaved, WorkflowArchived, WorkflowRunTriggered, WorkflowRunResumed, KanbanCardCreated, KanbanCardMoved, KanbanCardArchived}`.
- **TDD Proof:** `error_mapping_test`, `postgres_live_test` migration `0014` schema + `durable_jobs` `'workflow_run'` insert check.

### Task 2 — Kanban Domain, Repositories (`InMemory` + `Sqlx`) & Service (`crates/triage-engine/src/kanban/`)
- Implement `kanban/mod.rs`, `kanban/repo_memory.rs`, `kanban/repo_postgres.rs`, `kanban/service.rs`:
  - CRUD + cursor pagination + filter by `column_status`, `card_kind`, `priority`, `include_archived`.
  - Secret scrubbing on `title`, `description`, `review_note`.
  - Idempotent upsert/create by `(workflow_run_id, workflow_node_id)` and dead-letter `linked_job_id`.
  - `move_card` enforcing server-side approval gate rules + hash-chain audit logging.
- **TDD Proof:** Unit tests (`kanban_service_test`) + live PostgreSQL `postgres_live_test` round-trip, unique partial index idempotency, and cursor pagination.

### Task 3 — Pure Rust Workflow DAG Graph Validator, Repositories & Executor (`crates/triage-engine/src/workflows/`)
- Implement `workflows/mod.rs`, `workflows/graph.rs`, `workflows/repo_memory.rs`, `workflows/repo_postgres.rs`, `workflows/executor.rs`, `workflows/service.rs`:
  - Closed 10-variant `WorkflowNodeKind` enum + Kahn topological sort cycle detection + bounds validation + secret scrubbing.
  - Safe `condition_branch` evaluator (dot-path JSON field comparison, zero `eval`).
  - `local_ai_summarize` with `<untrusted_workflow_input>` framing + `enable_thinking: Some(false)` + output scrubbing.
  - `human_approval_gate` pause + atomic Kanban card creation + `resume_run` (`SELECT FOR UPDATE` concurrency lock, downstream continuation on `approve`, rejection & card move to `blocked_failed` on `reject`).
  - `create_kanban_card` with safe template token interpolation (`{{summary}}`, `{{run_id}}`) + scrubbing.
  - `internal_webhook` fail-closed allowlist (`TRIAGE_WORKFLOW_WEBHOOK_ALLOWLIST`) + existing SSRF private-IP pinned HTTP client.
  - Wire `DurableJobKind::WorkflowRun` scheduling & dead-letter Kanban escalation into `crates/triage-engine/src/bin/triage-automation.rs`.
- **TDD Proof:** Unit tests for DAG validation (cycle, orphan, max nodes, bad branch), webhook fail-closed/SSRF block, approval pause/resume E2E, and live PostgreSQL transaction lock test.

### Task 4 — Admin REST API Surface & Wiring (`crates/triage-engine/src/api/`)
- Wire `WorkflowService` and `KanbanService` into `ApiState` (`api/state.rs`, `api/mod.rs`).
- Add handlers `crates/triage-engine/src/api/handlers/workflows.rs` and `kanban.rs` + routes in `api/router.rs` (all strictly `admin_sop` RBAC, `request_id` propagated to audit).
- Wire `KanbanService::move_card` approval-card transitions cleanly to `WorkflowService::resume_run` (breaking circular dependency via trait/coordinator method).
- **TDD Proof:** Integration test suite `crates/triage-engine/tests/workflows_kanban_api_test.rs` covering `user_kantor` `403`, full DAG create → trigger → pause → Kanban card visible → move card to `done` → DAG resumes & completes → `audit/verify` clean, optimistic `expected_version` `409`, and invalid approval move `409`.

### Task 5 — OpenDesign Web Portal: Wire Types, Kanban Board (`/admin/board`) & Visual Workflow Builder (`/admin/workflows`)
- Sync `web/src/lib/api/wire.ts` (43 error codes, `workflow_run` job kind, Kanban & Workflow literals), `types.ts`, `client.ts` (+ `client.test.ts`), and `JobsPage.tsx` (`workflow_run` filter option).
- Build lazy `web/src/features/admin/KanbanBoardPage.tsx` + `KanbanBoardPage.module.css` + `KanbanBoardPage.test.tsx`:
  - 5 columns, `Board | Table` toggle, filter chips, create modal/form, native HTML5 DnD + WCAG keyboard move buttons + approval actions (`Setujui & Lanjutkan` / `Tolak` with `review_note`), sync `mutatingRef` lock & generation ref.
- Build lazy `web/src/features/admin/WorkflowsPage.tsx` + `WorkflowCanvas.tsx` + `WorkflowsPage.module.css` + `WorkflowsPage.test.tsx`:
  - Saved workflow list + 2 non-DB templates, visual node-and-edge canvas (per Task 0 CSP/bundle decision), 10-node palette, node/edge property inspector, save/archive/run controls, and execution history panel with per-node status highlighting + inline resume.
- Register both lazy routes in `web/src/app/router.tsx` and links in `web/src/components/AppShell.tsx`.
- Add Playwright E2E spec verifying `/admin/board` & `/admin/workflows` flows, `user_kantor` `403`, axe-core WCAG 0 serious/critical, and **0 CSP violations** under live `triage-api`.

### Task 6 — Whole-Branch Adversarial Review, Full Gates & Release Readiness
- Run all local web gates (`typecheck`, `lint`, `test:cov >= 80%` per-file, `build`, `check:bundle`, `check:offline`, `audit --prod`, Playwright E2E).
- Run `lightvela-vm` `bash ./init.sh` (fmt, clippy `-D warnings`, workspace tests incl. live PG 18.6 & `portal_dist_e2e_test`, `cargo llvm-cov >= 80%`, `gitleaks`), `cargo audit`, `cargo deny check`, `100x verify status`.
- Run independent fresh-context adversarial code review (`code-reviewer`) and resolve all Critical/Required findings before merge to `main`.
- Update `feature_list.json`, `progress.md`, `session-handoff.md`, and runbook/env notes for `TRIAGE_WORKFLOW_WEBHOOK_ALLOWLIST`.

---

## Risk Mitigations
- **CSP `style-src 'self'` regression:** Mitigated by Task 0 empirical Playwright CSP spike before writing UI code; zero weakening of `PORTAL_CSP`.
- **Circular service dependency (`KanbanService` ↔ `WorkflowService`):** Mitigated by an explicit coordinator or `WorkflowResumer` trait object injected at `ApiState` construction time (clean acyclic Rust module graph).
- **Double-resume race on `AwaitingApproval`:** Mitigated by `SELECT ... FOR UPDATE` on `workflow_runs` inside a single PostgreSQL transaction (and mutex lock in `InMemory` fake) returning `409 REVIEW_CONFLICT` to any second caller.
- **Line coverage drop below 80%:** Every new Rust module and React file ships with unit + integration tests in the same commit (`>= 80%` per-file in `web/`, `>= 80%` workspace in Rust).
