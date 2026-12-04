# Session Handoff — `ykztir-ncx-ai`

- **Last Updated:** `2026-12-04T22:43:00+07:00` (`Asia/Jakarta`)
- **Current Objective:** **Phase 3 (`F8-self-hosted-automation`) — 100% DONE & INDEPENDENTLY VERIFIED on `feat/self-hosted-automation` (`efeac00`) covering Pure Rust Non-DB Automation Engine + Human Approvals Queue + `triage-automation` CLI + Standalone OpenDesign Admin Dashboard (`web/` `/admin/automation`); awaiting Owner review before merging to `main`.**
- **Active Branch:** `feat/self-hosted-automation` (branched off `main` @ `a51aa31`, pushed to `origin/feat/self-hosted-automation`, synced to `lightvela-vm`)
- **Verified Gates (`efeac00`):**
  - **GitHub Actions CI Run `47366404015`** (`https://github.com/lightsinthedarkness/ykztir-ncx-ai/actions/runs/47366404015`): **4/4 PASS** (`secrets` 11s, `evals-schema` 24s, `web` 29s, `rust` 7m49s).
  - **`web/` OpenDesign Portal Gates:** `typecheck` 0 err, `lint` 0 warn, `test:cov` **22/22 suites / 274/274 tests / 97.16% lines** (`>= 80%` per-file), `build` 2.17s, `check:bundle` `OK largest=359518B files=8`, `check:offline` OK.
  - **`lightvela-vm` `bash ./init.sh`** (`CARGO_PROFILE_DEV_DEBUG=0`, `TRIAGE_TEST_DATABASE_URL`, `TRIAGE_PORTAL_DIST_DIR`): **PASS** (`=== Verification Complete ===`, `cargo fmt --check`, `cargo clippy -D warnings`, all workspace tests incl. live `postgres_live_test` 12/12, `portal_dist_e2e_test`, `automation_api_test`, `error_mapping_test` 9/9, `zero_db_policy` 3/3, `cargo llvm-cov` **81.11% lines**, `gitleaks` 0 leaks / 139 commits).
  - **`cargo tree -i openssl-sys`:** absent (`did not match any packages`).
  - **`CONSTRAINTS.md`:** 0 diff vs `main`.
  - **Adversarial Reviews:** Gate G1 (`a682352a` `APPROVED_WITH_MINOR_NOTES`), Whole-Branch Review (`27b0b21a` → `efeac00` → re-audit `bdbdf51d` **`APPROVED`**).
- **Remaining Roadmap Item:**
  - Across the entire `F0`–`F8` roadmap, **only `F5-domain-pack-and-evals` Task 4** (live 90/90 GPU eval on `Qwen3-14B/32B` + 15 human calibration labels in `evals/calibration/human_review_template.csv`) remains open.
- **Key Files (`F8-self-hosted-automation`):**
  - Backend: `crates/triage-engine/migrations/0009_self_hosted_automation.sql`, `crates/triage-engine/src/automation/{mod,repo_memory,repo_postgres,service}.rs`, `crates/triage-engine/src/api/handlers/automation.rs`, `crates/triage-engine/src/bin/triage-automation.rs`, `crates/triage-engine/tests/automation_api_test.rs`
  - Dashboard (`web/`): `web/src/features/admin/AutomationPage.{tsx,module.css,test.tsx}`, `web/src/app/router.tsx`, `web/src/components/AppShell.tsx`, `web/src/lib/api/{wire,types,client,client.test}.ts`
  - Docs: `spec/SPEC-self-hosted-automation.md`, `tasks/plan-self-hosted-automation.md`, `tasks/todo-self-hosted-automation.md`

---

## Recommended Next Step
1. Owner reviews `feat/self-hosted-automation` (`a51aa31..HEAD`).
2. Upon Owner approval, fast-forward merge `feat/self-hosted-automation` → `main`, push `origin/main`, and sync `lightvela-vm`.
3. When an office GPU endpoint (`Qwen3-14B/32B`) is available, run `F5` Task 4 live 90/90 eval + 15 human calibration labels to close the final `in_progress` item.
