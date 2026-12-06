# Todo — On-Prem UAT Readiness & OpenDesign Admin Portal U2/U3 (`F12-onprem-uat-and-admin-portal-u2-u3`)

- **Spec:** [spec/SPEC-onprem-uat-and-admin-portal-u2-u3.md](../spec/SPEC-onprem-uat-and-admin-portal-u2-u3.md)
- **Plan:** [tasks/plan-onprem-uat-and-admin-portal-u2-u3.md](plan-onprem-uat-and-admin-portal-u2-u3.md)

## Gate G1 — Design Audit
- [x] Gate G1 v1 adversarial review (`code-reviewer` `b0ca2b04`) → `CHANGES_REQUESTED` (`C1`–`C2`, `R1`–`R5`, `M1`–`M4`) → all 11 findings resolved in v2
- [x] Gate G1 v2 fresh-context re-audit (`code-reviewer` `c6c13a27`) → `APPROVED_WITH_MINOR_NOTES` (11/11 resolved, 0 Critical/Required)

## Implementation Checklist (Strict Sequential TDD)
- [ ] **Task 0 (`web/`):** Add `DURABLE_JOB_KINDS`/`DURABLE_JOB_STATUSES` in `wire.ts`, `DurableJobDto`/`DurableJobListResponse` in `types.ts`, `listAdminJobs`/`requeueDurableJob` in `client.ts`, lazy pages `FeedbackPage.tsx` (`/admin/feedback`) & `JobsPage.tsx` (`/admin/jobs` w/ `requeuingRef`, `adminStyles.bannerOk`/`bannerError`, unique `aria-label`, refresh-before-alert on `409`/`404`), `AppShell` nav links, `router.tsx` routes, and full unit/route tests passing 6/6 `web/` gates (`>= 80%` lines/stmts/funcs/branches per file)
- [ ] **Task 1 (`infra/` + `docs/runbooks/`):** Add `infra/docker-compose.onprem.yml` (parameterized `pg_isready`, host-side Qdrant `readyz`), `infra/.env.onprem.example` + least-privilege `infra/.env.hermes.example` (`0600 root:root`, `systemd`-safe), 3 hardened `infra/systemd/*.service` templates (`ReadOnlyPaths` for `triage-api` assets, explicit `EnvironmentFile=`), LF `infra/scripts/onprem-uat-smoke.sh` (stdin-only creds/Bearer, case-insensitive CSP, `EXIT` trap logout), and `docs/runbooks/ONPREM-UAT-RUNBOOK.md` (Argon2id seeding, `{"ingest": ...}` + asset staging, Hermes repo ownership, post-restore audit verify)

## Final Review & Ship Gates
- [ ] Whole-branch fresh-context adversarial review (`code-reviewer`) → fix any findings via TDD → re-audit `APPROVED`
- [ ] 6/6 `web/` gates PASS + full `lightvela-vm` `bash ./init.sh` PASS (incl. `portal_dist_e2e_test` against rebuilt `web/dist`, `llvm-cov >= 80%`, `gitleaks 0 leaks`, `0 openssl-sys`, `CONSTRAINTS.md 0 diff`)
- [ ] Update `feature_list.json`, `progress.md`, `session-handoff.md`; merge `feat/onprem-uat-and-admin-portal-u2-u3` → `main`; push & verify GitHub Actions CI 4/4 `success`; sync `lightvela-vm`
