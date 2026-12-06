# Implementation Plan — On-Prem UAT Readiness & OpenDesign Admin Portal U2/U3 (`F12-onprem-uat-and-admin-portal-u2-u3`)

- **Spec:** [spec/SPEC-onprem-uat-and-admin-portal-u2-u3.md](../spec/SPEC-onprem-uat-and-admin-portal-u2-u3.md) (v2)
- **Branch:** `feat/onprem-uat-and-admin-portal-u2-u3` (branched from `main` @ `20cf776`)
- **Execution Order:** Strictly sequential TDD (RED → GREEN → REFACTOR), 0 skipped gates.

## Task Breakdown

### Task 0 — OpenDesign Admin Portal U2 Feedback & U3 Durable Jobs (`web/`)
- **Files:**
  - `web/src/lib/api/wire.ts` (add `DURABLE_JOB_KINDS`, `DURABLE_JOB_STATUSES` + types) & `web/src/lib/api/wire-literals.test.ts`
  - `web/src/lib/api/types.ts` (add `DurableJobDto`, `DurableJobListResponse`, re-export `DurableJobKind`/`DurableJobStatus`)
  - `web/src/lib/api/client.ts` (add `listAdminJobs`, `requeueDurableJob`) & `web/src/lib/api/client.test.ts` (tests for `listAdminFeedback`, `listAdminJobs`, `requeueDurableJob`)
  - `web/src/features/admin/FeedbackPage.tsx` (new lazy page `/admin/feedback` w/ rating filter, cursor pagination + dedup, generation race guard, `!loading && items.length === 0` empty state, `adminStyles.bannerError` alert) + `FeedbackPage.test.tsx` (new)
  - `web/src/features/admin/JobsPage.tsx` (new lazy page `/admin/jobs` w/ status & job_kind filter, cursor pagination + dedup, synchronous `requeuingRef` + `requeuingId` lock, unique `aria-label`, `await load(null)` BEFORE `setFailure` on `409`/`404`, `adminStyles.bannerOk`/`bannerError`) + `JobsPage.test.tsx` (new)
  - `web/src/app/router.tsx`, `web/src/components/AppShell.tsx`, `web/src/app/routes.test.tsx`
- **Verify:** All 6/6 `web/` gates (`typecheck`, `lint`, `test:cov >= 80%` lines/stmts/funcs/branches per file via `web/vite.config.ts`, `build`, `check:bundle <= 500000 B`, `check:offline` 0 external hosts).

### Task 1 — On-Prem UAT Deployment Package, Hardened `systemd` Units, Smoke Script & Runbook (`infra/` + `docs/runbooks/`)
- **Files:**
  - `infra/docker-compose.onprem.yml` (new: pinned PG 16 SHA-256 digest w/ parameterized `pg_isready` + Qdrant `v1.20.2`, `127.0.0.1` only, zero secrets)
  - `infra/.env.onprem.example` (new: `systemd`-safe `TRIAGE_*` vars, gRPC `6334` vs HTTP `6333`, optional vars commented out)
  - `infra/.env.hermes.example` (new: least-privilege `TRIAGE_DATABASE_URL` + all verified `HERMES_*` vars, zero `TRIAGE_JWT_SECRET`)
  - `infra/systemd/ykztir-triage-api.service` (new: `ReadOnlyPaths=/opt/ykztir-ncx-ai /var/lib/ykztir-ncx-ai/assets`, zero `ReadWritePaths`, full safe hardening)
  - `infra/systemd/ykztir-triage-automation.service` (new: `EnvironmentFile=/etc/ykztir-ncx-ai/triage.env`)
  - `infra/systemd/ykztir-hermes-eval.service` (new: `EnvironmentFile=/etc/ykztir-ncx-ai/hermes.env`, `ReadWritePaths=/var/lib/ykztir-ncx-ai/repo`)
  - `infra/scripts/onprem-uat-smoke.sh` (new, LF: case-insensitive CSP check, stdin-only credentials/Bearer via `--data-binary @-` & `curl --config -`, `EXIT` trap revoking `refresh_token` on `/api/v1/auth/logout`)
  - `docs/runbooks/ONPREM-UAT-RUNBOOK.md` (new: complete Indonesian UAT, Argon2id user seeding, `{"ingest": ...}` envelope + asset staging, Hermes repo ownership, backup/restore + post-restore audit verification, rollback & Owner sign-off guide)
- **Verify:** `bash -n infra/scripts/onprem-uat-smoke.sh`, YAML parse validation of `docker-compose.onprem.yml`, `gitleaks` 0 leaks, and `portal_dist_e2e_test` against rebuilt `web/dist` (from Task 0).

### Final Review & Ship Gates
1. Whole-branch fresh-context adversarial review (`code-reviewer`) across all `web/`, `infra/`, and `docs/runbooks/` changes → fix any findings via TDD → fresh-context re-audit **`APPROVED`**.
2. Run 6/6 `web/` gates + sync `web/dist` to `lightvela-vm` + full `lightvela-vm` `bash ./init.sh` (`fmt`, `clippy -D warnings`, workspace tests incl. `portal_dist_e2e_test` & live PG `14/14`, `zero_db_policy`, `llvm-cov >= 80%`, `gitleaks 0 leaks`, `0 openssl-sys`, `CONSTRAINTS.md 0 diff`).
3. Update `tasks/todo-onprem-uat-and-admin-portal-u2-u3.md`, `feature_list.json`, `progress.md`, `session-handoff.md`; merge `feat/onprem-uat-and-admin-portal-u2-u3` → `main`; push & verify GitHub Actions CI **4/4 `success`**; sync `lightvela-vm`.
