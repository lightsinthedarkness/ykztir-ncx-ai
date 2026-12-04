# Checklist Eksekusi: `F8-self-hosted-automation` (Phase 3 — Backend + OpenDesign Dashboard)

- **Spec:** [spec/SPEC-self-hosted-automation.md](../spec/SPEC-self-hosted-automation.md)
- **Plan:** [tasks/plan-self-hosted-automation.md](plan-self-hosted-automation.md)
- **Branch:** `feat/self-hosted-automation`

---

## Gate G1 — Persetujuan Spec, Plan & Todo

- [x] **G1** — Fresh-context adversarial review (`code-reviewer`, `a682352a`) atas `SPEC-self-hosted-automation.md`, `plan-self-hosted-automation.md`, `todo-self-hosted-automation.md` → **`APPROVED_WITH_MINOR_NOTES`** (0 Critical; 5 Important + 2 Minor diterapkan di Tasks 0–2: `clap.workspace = true`, paginasi 2 halaman × 100 hingga 200 dokumen, tambah kode error F6/F8 di `web/src/lib/api/wire.ts`, `check:bundle`, `client.test.ts` untuk `perFile: true >= 80%`, scrub-then-truncate sebelum SHA-256, & DB `CHECK` lebih ketat pada `automation_runs`).

---

## Daftar Task Berurutan

- [x] **Task 0** — Migration `0009_self_hosted_automation.sql` + `TriageErrorCode::ApprovalNotFound` + `AuditEventKind::{AutomationRunTriggered, AutomationApprovalReviewed}` + `AutomationRepository` (`InMemory` + `Sqlx` w/ `SELECT ... FOR UPDATE`) + live `postgres_live_test`.
- [x] **Task 1** — `AutomationService` (3 workflow non-DB: `sop_freshness_audit`, `knowledge_consistency_sync`, `periodic_triage_report_draft`) + Admin REST API (`/api/v1/admin/automation/*`) + `triage-automation` CLI + `automation_api_test.rs`.
- [x] **Task 2** — OpenDesign Admin Dashboard (`web/src/features/admin/AutomationPage.tsx`, `router.tsx`, `AppShell.tsx`, `wire.ts`, `client.ts`, `client.test.ts`, `AutomationPage.test.tsx`) menyatukan `F8` Automation + Approvals Queue, `F6` Skill Proposals, & `F7` Bi-Temporal Memory Health/Episodes (`typecheck`, `lint`, `test:cov >= 80%` per file, `build`, `check:bundle <= 500kB`, `check:offline`).
- [x] **Task 3** — Whole-Branch Adversarial Review (`27b0b21a` → fix `efeac00` → re-audit `bdbdf51d` **`APPROVED`**) + Full Gates (`lightvela-vm` `bash ./init.sh` PASS `81.11%` `llvm-cov`, `web/` 6/6 gates `274/274` tests `97.16%` lines `largest=359518B` `check:offline` OK, `0 openssl-sys`, `gitleaks` 0 leaks / 139 commits, GitHub Actions CI Run `47366404015` **4/4 PASS**, `CONSTRAINTS.md` 0 diff) + State Docs & Handoff.

---

## Gate Penuh Sebelum Merge ke `main`

- [x] `cargo fmt --all -- --check` → exit 0 (`efeac00`)
- [x] `cargo clippy --workspace --all-targets -- -D warnings` → exit 0 (`0 warnings`, `efeac00`)
- [x] `cargo test --workspace -- --test-threads=1` → 0 failed (incl. live `postgres_live_test` 12/12, `portal_dist_e2e_test`, `automation_api_test`, `error_mapping_test` 9/9)
- [x] `cargo test zero_db_policy` → PASS (3/3)
- [x] `cargo llvm-cov --workspace --fail-under-lines 80 -- --test-threads=1` → **81.11% lines** (`20,167` total, `3,810` missed) ≥ 80%
- [x] `cargo tree -i openssl-sys` → `error: package ID specification openssl-sys did not match any packages`
- [x] `web/`: `typecheck` (0 err) + `lint` (0 warn) + `test:cov` (`22/22` suites, `274/274` tests, `97.16%` lines, ≥ 80% per file) + `build` (`2.17s`) + `check:bundle` (`OK largest=359518B files=8` ≤ 500,000 B) + `check:offline` OK
- [x] `gitleaks detect --source . --redact --no-banner` → 0 leaks (139 commits scanned)
- [x] GitHub Actions CI → **4/4 job PASS** (Run `47366404015`: `secrets` 11s, `evals-schema` 24s, `web` 29s, `rust` 7m49s)
- [x] `CONSTRAINTS.md` → 0 diff vs `main`
