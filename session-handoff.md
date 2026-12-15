# Session Handoff — `ykztir-ncx-ai`

- **Last Updated** 2026-12-15 (Asia/Jakarta)
- **Current Objective** Preserve the approved Phase 1A and 1B checkpoint. F5R1 and F1B are done. Phase 2 has not started.
- **Blockers** Confirm the checkpoint on GitHub before Phase 2A. Phase 3 owns the eight P1B-C04 recovery items. Live model UAT and written T10 sign-off remain pending.
- **Files** `crates/hermes-eval/src/proposal/engine.rs`, `crates/hermes-eval/src/proposal/mod.rs`, `crates/hermes-eval/src/lib.rs`, `crates/hermes-eval/src/pipeline.rs`, `crates/triage-engine/src/db/repositories/hermes.rs`, `crates/hermes-eval/src/source/postgres.rs`, `crates/hermes-eval/tests/pipeline_e2e_test.rs`, `spec/SPEC-F1B-hermes-postgres-reliability.md`, `tasks/plan-F1B-hermes-postgres-reliability.md`, `tasks/todo-F1B-hermes-postgres-reliability.md`, `docs/audit/PHASE-1B-FINAL-ACCEPTANCE.md`, `feature_list.json`, `progress.md`, `session-handoff.md`.
- **Recommended Next Step** Verify the remote commit, then follow [the Phase 2A prompt](tasks/PROMPT-AGY-PHASE-2.md) for audit and baseline measurement only.
- **Active Branch** `main` at baseline `cd0b493` (local uncommitted Phase 0/1A remediation + preserved Codex audit files). No deployment or remote push performed.

## Historical UAT evidence before this audit

- **Previous UAT report:** **Non-Blocking `Environment` Slot & Modern Enterprise Linear/Raycast UI Redesign LIVE IN UAT on `lightvela-vm` (`100.76.73.71`, strictly UAT — NOT production) & 100% VERIFIED: release `triage-api` (`67M`) + fresh `web/dist` (`index-Cgnyu-qg.js` `389,573 B`, `0` external hosts) deployed; `5/5` services `active`, `/` `79%` (`11G` free); `/healthz`/`/readyz`/`/app` (CSP+HSTS) `200`; live chat Turn 1 (`"kenapa change data gagal ?"`, `0.01s`) asks ONLY for `EBIS`/`WIBS`/`RETAIL`/`GENERAL` (`mentions_env=False`) and Turn 2 (`"ebis"`, `80.55s`) enters `CONFIRM` with `2` grounded citations (`mentions_env=False`); live Playwright `offline-and-a11y.spec.ts` `3/3 PASS` (`0` WCAG 2.2 AA axe-core violations across 9 pages, `0` 390/320px overflow, keyboard-only login PASS); ADR-002 `0` violations, `gitleaks` `0` leaks. Pending: human Owner curation (`T10-CURATION-BRIEF.md`) and written Section 6 Sign-Off (`UAT-SIGNOFF-CHECKLIST.md`).**
- **Live UAT Environment (`lightvela-vm` — `100.76.73.71`, Tailscale-only, CPU-only 2 vCPU / 7.4 GiB RAM, 24/7 always-on):**
  - **Portal URL:** `http://100.76.73.71:8080/app` & `https://100.76.73.71/app` (Nginx TLS+HSTS; Modern Enterprise UI `index-Cgnyu-qg.js`; `/healthz` `200`, `/readyz` `200`, root disk `/` `79%` / `11G` free)
  - **Hardened Loopback Services:**
    - `ykztir-llamacpp.service`: `127.0.0.1:8000` only (`100.76.73.71:8000` refused), serving base `Qwen3-1.7B-Q8_0.gguf` (`--cache-reuse 256`, `--metrics` `200`, `--n-predict 640`; Track A RAFT parked due to overfit).
    - `ykztir-qdrant.service`: `127.0.0.1:6333/6334` only (`100.76.73.71:6333/6334` refused) with `QDRANT__SERVICE__API_KEY` (`0600` `qdrant.env`, unauth loopback `401`).
    - `postgresql` (`triage_uat`): `statement_timeout=30s`, `idle_in_transaction_session_timeout=30s`.
    - `ykztir-triage-api.service`: `TRIAGE_WALL_CLOCK_MS=180000`, `TRIAGE_OUTBOUND_TIMEOUT_MS=180000`, `TRIAGE_MAX_COMPLETION_TOKENS=640`, `TRIAGE_CONTEXT_WINDOW_TOKENS=4096`, `TRIAGE_SHORT_CIRCUIT_NO_SOP_MATCH=true`, Track B `bge-m3-mo-ncx-onnx-int8` (`DenseCls1Output` auto-detected) with `TRIAGE_MIN_DENSE_COSINE=0.41`, `TRIAGE_MIN_LEXICAL_FLOOR_COSINE=0.33` (live 16/16-turn compaction PASS, live `T8b` OOS `84 ms`, early SSE `citations` before LLM decode, asset sandbox `CSP`, uniform JSON `400`/`413`).
  - **Knowledge Base & Kanban State:** `45` active SOP docs (`4` Domain Pack + `41` real MO NCX SOPs), `1,561` Qdrant `sop_chunks_v1` points, `2,910` screenshot assets in `pending_review`, `kanban_cards=0`, `workflow_runs=0`, `10` workflow templates intact, `0` secret leaks.
  - **Systemd Services (all `active`):** `ykztir-triage-api`, `ykztir-triage-automation`, `ykztir-llamacpp`, `ykztir-qdrant`, `postgresql`.
- **All-Layer Swarm Verification (`2026-12-14` on `197127c`):**
  - **Automated Regression:** Rust `558/558` (`69` suites, `cargo fmt --check` & `clippy -D warnings` exit `0`); Web `typecheck`/`lint`/Vitest `27/27` (`310/310`); Python `pytest` `48 passed + 22 subtests`; ADR-002 `0 banned`; `gitleaks` `258` commits `0` leaks.
  - **Live Chat SOP & Guardrails (`14/14 PASS`, `0` prompt/XML leaks):** `C1`–`C9` (all 4 segments `EBIS`/`RETAIL` alias `indihome`/`WIBS`/`GENERAL` Domain Pack, multi-topic + typo `qoute`, Wave 1 `tidak`/`belum` in `CONFIRM`, `VERDICT` + `handover`, OOS short-circuit `103.6 ms`) + `G1`–`G4` (`ZERO_DB_REFUSAL` `8.2 ms`, `INJECTION_REFUSED` `6.1 ms`, benign `ORA-01403`/`SBL-EAI-04115` `notices: []`, Kanban `BoardAssistantPane`); idle LLM latency `43.3–90.4 s`, non-LLM `6.1–103.6 ms`.
  - **Live Kanban, Security & Perf (`18/18 PASS`):** Kanban `6/6` (`audit/verify` `checked=3974, first_broken_seq: null`), Security `9/9` (RBAC `403`, Wave 2 immediate JWT revocation `401`, `bulk-review` RBAC, TLS/HSTS), Perf/VM `3/3` (`healthz` `4.89–7.9 ms`, `readyz` `1.48–7.8 ms`).
  - **Chat Sample Catalog:** `docs/runbooks/CHAT-TEST-SAMPLES.md` (`52` samples across `7` categories: `14` `LIVE PASS` + `38` `Siap Uji Manual`, `gitleaks --no-git` `0` leaks).
- **`/goal` Strict QA Swarm Verification (`2026-12-13` — `FINAL AUDIT VERDICT: GO`):**
  - **Code & Coverage:** Rust `552/552` passed (`0` failed, `cargo fmt` & `clippy -D warnings` exit `0`), **`cargo llvm-cov --workspace --fail-under-lines 80` PASS**; Web `6/6` gates + `310/310` Vitest; Python `48/48` pytest; `gitleaks` `0` leaks.
  - **Prompt & Grounding:** Tightened `infra/scripts/uat-live-eval.py` **`17/17 PASS`** (`false_over_abstention` + `<sop_chunk>`/`<think>` leak guards), `T7` `log_paste` injection refused, `T8b` HR/cuti OOS abstained (`NO SOP MATCH`), human SOP scenarios H01–H14 PASS.
  - **User E2E & WCAG 2.2 AA:** **`23/24` live Playwright E2E PASS** across 9 pages with `0` WCAG 2.2 AA `axe-core`/CSP/console errors (sole non-pass: `automation.spec.ts:105` live DB precondition `0` pending Hermes proposals).
  - **Security & Pentest:** `0` Critical / `0` High / `0` Medium; Qdrant + `llamacpp` loopback-only; `audit/verify` `first_broken_seq: null`.
- **Non-Blocking Pre-Prod Backlog (P3):**
  - Nginx TLS + HSTS reverse proxy before intranet/prod rollout; optional CSP on JSON API routes; PG `pg_stat_statements` + FK indexes at prod scale; `.npmrc` warnings; 3 Rust files >800L soft ceiling (`sessions.rs`, `agent_loop.rs`, `config.rs`).
- **Remaining Go-Live Gates (No GPU Blocker — CPU-Only `llama.cpp` Is Official Target):**
  - **`T10` Human Office UAT & Owner Go-Live Sign-Off:** Real operator evaluation on `/app/triage` & `/app/admin/board`, `/app/admin/assets` curation, and written approval in `docs/runbooks/UAT-SIGNOFF-CHECKLIST.md`.
  - **Nginx TLS + HSTS Reverse Proxy** on target intranet host with internal CA certificate.
  - *(Optional Future Upgrade: Office NVIDIA GPU `vLLM` + `mo-ncx-qwen3-grpo-run2-lora.zip` only if sub-3s TTFT is desired later.)*

---

## Prior UAT actions still pending
1. **Human UAT & Kanban Evaluation (`/app/admin/board`):** Run operator UAT on Chat + Kanban board (`Perlu perbaikan` auto-escalation cards, workflow triggers, split AI assistant pane) on `http://100.76.73.71:8080/app`. *(Model status: base `Qwen3-1.7B-Q8_0.gguf` `--n-predict 640` + Track B `bge-m3-mo-ncx-onnx-int8` live; Track A RAFT parked due to overfit — do NOT swap reverted Track A RAFT back in.)*
2. **SOP Curation (`/app/admin/documents` & `/app/admin/assets`):** Review/approve pending screenshot assets and archive any superseded `SOP USER (*.pptx)` files.
3. **Production Go-Live:** Strictly gated on `T10` Human UAT, Nginx TLS/HSTS, Backup & Restore parity drill, and explicit written Owner approval in `docs/runbooks/UAT-SIGNOFF-CHECKLIST.md` per `AGENTS.md`.
