# Session Handoff — `ykztir-ncx-ai`

- **Last Updated:** `2026-12-06T15:52:00+07:00` (`Asia/Jakarta`)
- **Current Objective:** **`F0`–`F13` ALL 100% DONE, REVIEWED (`APPROVED`), AND VERIFIED — Pre-UAT Expert Audit Remediation (`7 P0 + 14 P1 + P2-1`) complete for offline release candidate `v1.0.0-uat-rc2` (100% Pure Rust backend + OpenDesign Web Portal, Zero Direct DB / Zero Prod Execution, `0 openssl-sys`).**
- **Active Branch:** `main` (clean after `F13` fast-forward merge, push, CI verification, `v1.0.0-uat-rc2` release build, & non-production live gladi bersih on `lightvela-vm`)
- **Verified Gates (`F13-pre-uat-rc2-hardening`, 2026-12-06):**
  - **Waves 1–3 Delivered:** Gate G1 (`e3cdce0`), Wave 1 (`ce38a72`), Wave 2 (`9be49ce`), Wave 3 (`c4ded3b`).
  - **Adversarial Review & Re-Audit:** Whole-Branch Review (`6c956627`) → fix (`c31fb46`) → re-audit (`62ace283`) → R2 closure (`2eab828`) → final re-audit **`APPROVED`** (`62ace283`, 0 Critical, 0 Required).
  - **`web/` 6/6 Gates & CVE Audit:** `typecheck` 0 err, `lint` 0 warn, `test:cov` **25/25 suites / 288/288 tests** (`>= 80%` per-file), `build`, `check:bundle` `OK largest=365593B files=10`, `check:offline` `OK (14 files)`, `pnpm --dir web audit --prod` **0 vulnerabilities** (`exit 0`).
  - **Invariants & Evals:** `100x verify status` **2/2 `holds`** (`zero-db-and-ssh-policy`, `sop-doc-id-bounds-and-collision`), `evals` `255/255` PASS.
  - **`lightvela-vm` Full Gate (`bash ./init.sh`):** **PASS** (`=== Verification Complete ===`, `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`, full workspace tests incl. live PG 18.6 & `portal_dist_e2e_test` & `triage-api --hash-password` CLI PHC verification, `cargo llvm-cov` **80.34% lines** [`24,789` total / `4,874` missed], `OPENSSL_SYS_COUNT=0`, `gitleaks` 0 leaks / 173 commits, `CONSTRAINTS.md` 0 diff).
- **Blockers:** None.
- **Key Files Delivered in `F13`:**
  - `spec/SPEC-pre-uat-rc2-hardening.md`, `tasks/plan-pre-uat-rc2-hardening.md`, `tasks/todo-pre-uat-rc2-hardening.md`
  - `crates/triage-engine/migrations/0012_audit_and_cursor_indexes.sql`
  - `crates/triage-engine/src/{api/mod.rs,api/router.rs,api/handlers/{admin,hermes,sessions}.rs,auth/mod.rs,agent/{agent_loop,compaction,provider/{mod,local},rig_adapter}.rs,audit/events.rs,bin/{triage-api,triage-automation}.rs,config.rs,http_client.rs,jev/client.rs,jobs/{mod,repo_memory,repo_postgres}.rs,mcp/tools/search.rs,retrieval.rs,state/{llm_router,machine,router}.rs,telemetry.rs}`
  - `crates/sop-core/src/scrubber.rs`, `crates/sop-ingestion/src/parser/{mod,pdf}.rs`
  - `crates/hermes-eval/src/{bin/hermes-eval-daemon.rs,config.rs,evaluator/{jev_score,local_judge}.rs,proposal/synthesizer.rs,source/postgres.rs}`
  - `web/src/features/admin/{AutomationPage.tsx,AutomationPage.test.tsx}`
  - `infra/{docker-compose.onprem.yml,.env.onprem.example,.env.automation.example,.env.hermes.example,scripts/onprem-uat-smoke.sh,systemd/ykztir-{triage-automation,hermes-eval}.service}`
  - `docs/runbooks/ONPREM-UAT-RUNBOOK.md`, `feature_list.json`, `progress.md`, `session-handoff.md`

---

## Recommended Next Step
1. **Execute Intranet UAT Pilot using `v1.0.0-uat-rc2` (No Production Deploy Without Explicit Owner Approval):**
   - Transfer `/home/agentuser/ykztir-releases/ykztir-ncx-ai-v1.0.0-uat-rc2-linux-x86_64.tar.gz` (+ `.sha256`) to the office intranet UAT host and follow [docs/runbooks/ONPREM-UAT-RUNBOOK.md](docs/runbooks/ONPREM-UAT-RUNBOOK.md).
   - Provision initial UAT admin via pure-Rust `triage-api --hash-password`, pre-stage 5 `bge-m3-onnx-int8` files, ingest 5–10 anonymized MO NCX SOP documents, and verify backup → restore → `GET /api/v1/admin/audit/verify` (`first_broken_seq: null`).
2. **Production Deployment:** Strictly gated on UAT sign-off and explicit written Owner approval per `AGENTS.md`.
