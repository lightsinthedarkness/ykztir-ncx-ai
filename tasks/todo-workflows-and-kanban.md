# Todo Checklist — Visual Workflow Builder & Unified Operations Kanban (`F15-workflows-and-kanban`)

## Gate G1 — Spec, Plan & Adversarial Review (Before Code)
- [x] Create feature branch `feat/F15-workflows-and-kanban` from clean `main` (`3b485d7`)
- [x] Author `spec/SPEC-workflows-and-kanban.md`
- [x] Author `tasks/plan-workflows-and-kanban.md`
- [x] Author `tasks/todo-workflows-and-kanban.md`
- [x] Run Gate G1 adversarial review on Spec + Plan + Todo and close all Critical/Required findings (`R1`–`R6` & `M1` closed in Draft v2; subagent hit 429 so direct source cross-check performed against `http_client.rs`, `0004_audit_chain.sql`, `0011_durable_jobs.sql`, `jobs/repo_postgres.rs`, `static_portal.rs`, `triage-automation.rs`)
- [ ] Obtain explicit Owner approval on Spec & Plan before starting Task 0

## Task 0 — Visual Canvas CSP & Chunk Budget Spike (`web/`)
- [ ] Test `@xyflow/react` under Vite `manualChunks`, `check:bundle` (`<= 500,000 B`), `check:offline`, `pnpm audit --prod`, and live `PORTAL_CSP` (`style-src 'self'`) in Playwright
- [ ] Lock canvas implementation choice (`@xyflow/react` vs zero-CSP pure React+SVG `WorkflowCanvas`) with observed evidence

## Task 1 — Migration `0014`, Error Codes, Audit Events & DurableJobKind (`crates/triage-engine`)
- [ ] Create `crates/triage-engine/migrations/0014_workflows_and_kanban.sql` (alter `durable_jobs` CHECK, create 4 tables + indexes + `triage_app` grants)
- [ ] Update `MIGRATOR` doc in `crates/triage-engine/src/lib.rs`
- [ ] Add `DurableJobKind::WorkflowRun` across `jobs/` & `triage-automation.rs`
- [ ] Add 3 `TriageErrorCode` variants (`43` total) & 7 `AuditEventKind` variants + update `error_mapping_test`

## Task 2 — Kanban Domain, Repositories & Service (`crates/triage-engine/src/kanban/`)
- [ ] Implement `kanban/{mod,repo_memory,repo_postgres,service}.rs`
- [ ] Add unit tests & live PG tests in `postgres_live_test.rs` (CRUD, cursor pagination, idempotency unique indexes, approval move guards, scrubbing, audit)

## Task 3 — Pure Rust Workflow DAG Engine (`crates/triage-engine/src/workflows/`)
- [ ] Implement `workflows/{mod,graph,repo_memory,repo_postgres,executor,service}.rs`
- [ ] Enforce closed 10-node whitelist, Kahn cycle detection, bounds, secret scrubbing, safe `condition_branch`, local AI summarize framing, `human_approval_gate` pause/resume (`SELECT FOR UPDATE`), `create_kanban_card`, fail-closed SSRF-pinned `internal_webhook`
- [ ] Wire scheduled `workflow_run` enqueue & dead-letter Kanban card escalation into `triage-automation.rs` + `infra/.env.*.example` (`TRIAGE_WORKFLOW_WEBHOOK_ALLOWLIST`)
- [ ] Add comprehensive unit & integration tests

## Task 4 — Admin REST API Handlers & E2E Rust Tests (`crates/triage-engine/src/api/`)
- [ ] Add `api/handlers/{workflows,kanban}.rs`, routes in `api/router.rs`, and state wiring in `api/{state,mod}.rs`
- [ ] Add `crates/triage-engine/tests/workflows_kanban_api_test.rs` (RBAC 403, full DAG pause -> Kanban move -> resume -> audit/verify, optimistic concurrency 409)

## Task 5 — OpenDesign Web Portal: Kanban Board & Visual Workflow Builder (`web/`)
- [ ] Sync `web/src/lib/api/{wire,types,client}.ts` + `client.test.ts` + `JobsPage.tsx` (43 error codes, `workflow_run` job kind, workflow/kanban endpoints)
- [ ] Implement lazy `KanbanBoardPage.tsx` (`/admin/board`) + CSS + Vitest tests (`>= 80%` per-file)
- [ ] Implement lazy `WorkflowsPage.tsx` + `WorkflowCanvas.tsx` (`/admin/workflows`) + CSS + Vitest tests (`>= 80%` per-file)
- [ ] Wire routes in `web/src/app/router.tsx` & nav links in `web/src/components/AppShell.tsx`
- [ ] Add Playwright E2E test verifying Kanban, Visual Workflow Builder, RBAC 403, axe-core WCAG, and `0` CSP violations

## Task 6 — Review, Full Verification & Closure
- [ ] Run all Web gates (`typecheck`, `lint`, `test:cov`, `build`, `check:bundle`, `check:offline`, `audit --prod`, Playwright E2E)
- [ ] Run `lightvela-vm` `bash ./init.sh` (fmt, clippy `-D warnings`, workspace tests, `cargo llvm-cov >= 80%`, `gitleaks`), `cargo audit`, `cargo deny check`
- [ ] Run `100x verify status` (`2/2 holds`) & `node evals/scripts/validate_ci.mjs`
- [ ] Run Whole-Branch Fresh-Context Adversarial Review (`code-reviewer`) and resolve all Critical/Required findings
- [ ] Update `feature_list.json`, `progress.md`, `session-handoff.md` and wait for Owner merge/release confirmation
