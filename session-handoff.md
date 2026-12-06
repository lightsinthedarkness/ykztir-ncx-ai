# Session Handoff — `ykztir-ncx-ai`

- **Last Updated:** `2026-12-06T11:49:00+07:00` (`Asia/Jakarta`)
- **Current Objective:** **`F0`–`F8` + Upgrade Slices U1 (`F9`), U2 (`F10`), U3 (`F11`) + On-Prem UAT Readiness & OpenDesign Admin Portal U2/U3 (`F12`) ALL 100% DONE, REVIEWED, AND VERIFIED (100% Pure Rust backend + OpenDesign Web Portal, Zero Direct DB / Zero Prod Execution, `0 openssl-sys`).**
- **Active Branch:** `main` (clean after `F12` fast-forward merge, push, CI verification, and `lightvela-vm` sync)
- **Verified Gates (`F9`–`F12`, 2026-12-06):**
  - **U1 (`F9-u1-runtime-intelligence`):** Merged (`a389f92`), GitHub Actions CI Run `47549337334` **4/4 `success`**.
  - **U2 (`F10-u2-self-rag-feedback-memory`):** Merged (`42fdd95` + `da8e5f7`), GitHub Actions CI Run `47557072633` **4/4 `success`**.
  - **U3 (`F11-u3-hermes-synthesis-durable-cache-ocr`):** Merged (`20cf776`), GitHub Actions CI Run `47572421190` **4/4 `success`** (`web` 27s, `rust` 9m6s, `evals-schema` 15s, `secrets` 12s).
  - **F12 (`F12-onprem-uat-and-admin-portal-u2-u3`):**
    - Gate G1 v2 Spec/Plan/Todo Audit (`c6c13a27`): `APPROVED_WITH_MINOR_NOTES` (11/11 closed).
    - Whole-Branch Adversarial Review (`f1662dce`) → fix `184fafb` (closing `R1`–`R2`, `M1`–`M5`) → Fresh-Context Re-Audit (`50eabbe5`): **`APPROVED`** (0 Critical, 0 Required).
    - `web/` 6/6 Gates: `typecheck` 0 err, `lint` 0 warn, `test:cov` **25/25 suites / 288/288 tests** (`>= 80%` per-file across stmts/branch/funcs/lines), `build` 2.07s (`FeedbackPage` 2.83 kB, `JobsPage` 4.35 kB), `check:bundle` `OK largest=365593B files=10`, `check:offline` `OK (14 files)`.
    - `infra/` Checks: `LF_OK`, `BASH_SYNTAX_OK`, `COMPOSE_YAML_OK ['postgres', 'qdrant']`, `MOJIBAKE_ZERO_HITS`.
    - `lightvela-vm` Full Gate (`bash ./init.sh`, `CARGO_PROFILE_DEV_DEBUG=0`, `TRIAGE_TEST_DATABASE_URL`, `TRIAGE_PORTAL_DIST_DIR=~/ykztir-ncx-ai/web/dist`): **PASS** (`=== Verification Complete ===`, `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `portal_dist_e2e_test` 1/1 on rebuilt `web/dist`, live PG 18.6 `postgres_live_test` 14/14, `zero_db_policy` PASS, `cargo llvm-cov` **80.67% lines** [`23,898` total / `4,619` missed], `OPENSSL_SYS_COUNT=0`, `gitleaks` 0 leaks / 166 commits, `CONSTRAINTS.md` 0 diff).
- **Blockers:** None.
- **Key Files Delivered in `F12`:**
  - `spec/SPEC-onprem-uat-and-admin-portal-u2-u3.md`, `tasks/plan-onprem-uat-and-admin-portal-u2-u3.md`, `tasks/todo-onprem-uat-and-admin-portal-u2-u3.md`
  - `web/src/lib/api/{wire.ts,wire-literals.test.ts,types.ts,client.ts,client.test.ts}`
  - `web/src/features/admin/{FeedbackPage.tsx,FeedbackPage.test.tsx,JobsPage.tsx,JobsPage.test.tsx}`
  - `web/src/components/AppShell.tsx`, `web/src/app/{router.tsx,routes.test.tsx}`
  - `infra/docker-compose.onprem.yml`, `infra/.env.onprem.example`, `infra/.env.hermes.example`
  - `infra/systemd/ykztir-{triage-api,triage-automation,hermes-eval}.service`
  - `infra/scripts/onprem-uat-smoke.sh`, `docs/runbooks/ONPREM-UAT-RUNBOOK.md`, `.gitignore`
  - `feature_list.json`, `progress.md`, `session-handoff.md`

---

## Recommended Next Step
1. **Execute Intranet UAT Pilot (No Production Deploy Without Explicit Owner Approval):**
   - Follow [docs/runbooks/ONPREM-UAT-RUNBOOK.md](docs/runbooks/ONPREM-UAT-RUNBOOK.md) on the office intranet UAT host (`infra/docker-compose.onprem.yml`, `infra/.env.{onprem,hermes}.example`, `infra/systemd/*.service`, `infra/scripts/onprem-uat-smoke.sh`).
   - Ingest 5–10 anonymized real MO NCX SOP documents (`sop-ingestion` → `POST /api/v1/admin/ingest-results`), review assets, validate `/admin/feedback` and `/admin/jobs`, and verify backup → restore → `GET /api/v1/admin/audit/verify` (`first_broken_seq: null`).
2. **Production Deployment:** Strictly gated on UAT sign-off and explicit written Owner approval per `AGENTS.md`.
