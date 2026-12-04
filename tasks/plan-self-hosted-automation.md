# Plan: `F8-self-hosted-automation` (Phase 3 — Backend + OpenDesign Dashboard)

- **Spec:** [spec/SPEC-self-hosted-automation.md](../spec/SPEC-self-hosted-automation.md)
- **Branch:** `feat/self-hosted-automation`
- **Strategy:** 5 sequential vertical-slice TDD tasks covering Pure Rust automation engine, PostgreSQL migration & repo, Admin REST API + scheduler CLI, OpenDesign Admin Dashboard (`web/`), and whole-branch audit + full VM/CI gates.

---

## Task Breakdown

### Task 0 — Migration `0009_self_hosted_automation.sql`, Error/Audit Variants & `AutomationRepository` (`InMemory` + `Sqlx`)
- **Files:**
  - `crates/triage-engine/migrations/0009_self_hosted_automation.sql`
  - `crates/triage-engine/src/error.rs` (add `TriageErrorCode::ApprovalNotFound` → 404) + `crates/triage-engine/tests/error_mapping_test.rs`
  - `crates/triage-engine/src/audit/mod.rs` (add `AuditEventKind::{AutomationRunTriggered, AutomationApprovalReviewed}`)
  - `crates/triage-engine/src/automation/mod.rs`, `repo_memory.rs`, `repo_postgres.rs` (`SqlxAutomationRepository` w/ `SELECT ... FOR UPDATE` on `decide_approval` & 2-tuple `PageCursor`)
  - `crates/triage-engine/tests/postgres_live_test.rs` (live PG test: create run + pending approval, DB `CHECK` rejects pending w/ reviewer or approved w/o reviewer, atomic `SELECT ... FOR UPDATE` approve + double-review `ReviewConflict`, pagination)
- **Verify:** `cargo test -p triage-engine automation` + `error_mapping_test` + live `postgres_live_test`.

### Task 1 — `AutomationService` (3 Non-DB Workflows) + Admin REST API + `triage-automation` CLI
- **Files:**
  - `crates/triage-engine/src/automation/service.rs` (`AutomationService` running `sop_freshness_audit`, `knowledge_consistency_sync`, `periodic_triage_report_draft` with `scrub_secrets`, SHA-256 draft hashing, audit logging, zero auto-archive/auto-approve)
  - `crates/triage-engine/src/api/state.rs` & `crates/triage-engine/src/api/mod.rs` (wire `Arc<dyn AutomationRepository>` + `Arc<AutomationService>`)
  - `crates/triage-engine/src/api/handlers/automation.rs` + `crates/triage-engine/src/api/handlers/mod.rs` + `crates/triage-engine/src/api/router.rs` (`POST/GET /api/v1/admin/automation/runs`, `GET /api/v1/admin/automation/approvals`, `POST /api/v1/admin/automation/approvals/{id}/review`)
  - `crates/triage-engine/src/bin/triage-automation.rs` (`clap` CLI: `--workflow`, `--once`, `--interval-secs >= 300`, `--stale-days 1..=3650`, `SIGINT`/`SIGTERM`)
  - `crates/triage-engine/tests/automation_api_test.rs` (RBAC 403 + `AUTHZ_DENIED`, all 3 workflows, approve/reject + `409 REVIEW_CONFLICT` + `404 APPROVAL_NOT_FOUND`, JSON `400 INVALID_ARGUMENT`, `audit_log` hash-chain verify)
- **Verify:** `cargo test -p triage-engine --test automation_api_test` + `clippy -D warnings`.

### Task 2 — OpenDesign Web Portal Dashboard (`web/` — `/admin/automation`)
- **Files:**
  - `web/src/lib/api/types.ts` & `web/src/lib/api/client.ts` (typed methods for `F8` automation runs/approvals, `F6` skill proposals, `F7` temporal memory health & episodes)
  - `web/src/features/admin/AutomationPage.tsx` & `web/src/features/admin/AutomationPage.module.css` (lazy-loaded OpenDesign Admin Dashboard: Non-DB Automation Runner, Human Approvals Queue for `F8` drafts via `SafeMarkdown` + `F6` Skill Proposals, and `F7` Bi-Temporal Memory Health & Episodes)
  - `web/src/app/router.tsx` (lazy `/admin/automation` route) & `web/src/components/AppShell.tsx` (add `"Otomasi & Approval"` to `ADMIN_LINKS`)
  - `web/src/features/admin/AutomationPage.test.tsx` (Vitest tests covering trigger runs, approve/reject `F8` & `F6` proposals, `409` conflict handling, `F7` health/episodes rendering, error states — ≥ 80% per-file coverage)
  - Update existing `AppShell.test.tsx` / `router.test.tsx` if nav link counts are asserted
- **Verify:** `pnpm --dir web run typecheck`, `lint`, `test:cov`, `build`, `check:chunks`, `check:offline`.

### Task 3 — Whole-Branch Adversarial Review, Full Gate Verification (`lightvela-vm` + GitHub Actions CI), & Final State Docs
- Fresh-context `code-reviewer` adversarial review across both Rust & `web/` diff; close all findings & re-audit `APPROVED`.
- Full gates: `lightvela-vm` `bash ./init.sh` (including `web/dist` rebuilt + `portal_dist_e2e_test`, `cargo llvm-cov >= 80%`, `0 openssl-sys`, `gitleaks` 0 leaks) + GitHub Actions CI **4/4 PASS** (`secrets`, `evals-schema`, `web`, `rust`) + `CONSTRAINTS.md` 0 diff.
- Update `tasks/todo-self-hosted-automation.md`, `feature_list.json`, `progress.md`, `session-handoff.md`, and Obsidian `AI-Memory`.
