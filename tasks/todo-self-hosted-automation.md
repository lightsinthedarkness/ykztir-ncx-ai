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
- [ ] **Task 1** — `AutomationService` (3 workflow non-DB: `sop_freshness_audit`, `knowledge_consistency_sync`, `periodic_triage_report_draft`) + Admin REST API (`/api/v1/admin/automation/*`) + `triage-automation` CLI + `automation_api_test.rs`.
- [ ] **Task 2** — OpenDesign Admin Dashboard (`web/src/features/admin/AutomationPage.tsx`, `router.tsx`, `AppShell.tsx`, `wire.ts`, `client.ts`, `client.test.ts`, `AutomationPage.test.tsx`) menyatukan `F8` Automation + Approvals Queue, `F6` Skill Proposals, & `F7` Bi-Temporal Memory Health/Episodes (`typecheck`, `lint`, `test:cov >= 80%` per file, `build`, `check:bundle <= 500kB`, `check:offline`).
- [ ] **Task 3** — Whole-Branch Adversarial Review (`APPROVED`) + Full Gates (`lightvela-vm` `bash ./init.sh`, `llvm-cov >= 80%`, `0 openssl-sys`, `gitleaks` 0 leaks, GitHub Actions CI 4/4 PASS, `CONSTRAINTS.md` 0 diff) + State Docs & Handoff.

---

## Gate Penuh Sebelum Merge ke `main`

- [ ] `cargo fmt --all -- --check` → exit 0
- [ ] `cargo clippy --workspace --all-targets -- -D warnings` → exit 0
- [ ] `cargo test --workspace -- --test-threads=1` → 0 failed (incl. live `postgres_live_test` & `portal_dist_e2e_test`)
- [ ] `cargo test zero_db_policy` → PASS
- [ ] `cargo llvm-cov --workspace --fail-under-lines 80 -- --test-threads=1` → lines ≥ 80%
- [ ] `cargo tree -i openssl-sys` → `did not match any packages`
- [ ] `web/`: `typecheck` + `lint` (0 warn) + `test:cov` (≥ 80% per file) + `build` + `check:bundle` (≤ 500,000 B) + `check:offline`
- [ ] `gitleaks detect --source . --redact --no-banner` → 0 leaks
- [ ] GitHub Actions CI → 4/4 job PASS
- [ ] `CONSTRAINTS.md` → 0 diff
