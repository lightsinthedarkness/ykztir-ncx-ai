# Session Handoff — `ykztir-ncx-ai`

- **Last Updated** `2026-12-18` (Asia/Jakarta)
- **Current Objective** — Obtain Owner approval to commit Phase 3B on `main` at `5030023b16819ed27f7e774bf9ab1427d94db6e8`. F3.1–F3.4 are implemented and audited in the working tree. Audit B approved all slices and Audit C gave conditional approval. Phase 3C has not started.
- **Verifier evidence** — The [Phase 3B report](docs/audit/PHASE-3B-AUTONOMOUS-RELIABILITY-REPORT.md) records the final workspace result of **679 passed / 0 failed / 0 ignored**, **84.23%** line coverage, `313/313` evals and `28 files / 330 tests` passing in the web suite. The pre-documentation snapshot contained `45` modified tracked and `9` untracked files. No commit or push occurred for Phase 3B.
- **Blockers** — Owner commit approval is pending. The earlier Phase 3A conditional approval and F3.1 go-ahead authorized implementation only.
  - The Verifier did not run `init.ps1` or the optional [live triage test](crates/triage-engine/tests/triage_live_test.rs#L594). The F3.3 queued response leaves its `points_upserted >= 1` assertion stale. The [task checklist](tasks/todo-F3-autonomous-reliability.md) records outstanding evidence.
  - F3.3 Audit B NEW-2 remains deferred (transaction spans `scan_pages`). F3.4 Audit C F1–F3 were fixed in round 3. F4 is an accepted informational finding about the check and write of a worktree file.
- **Files** — [Spec](spec/SPEC-F3-autonomous-reliability.md), [plan](tasks/plan-F3-autonomous-reliability.md), [checklist](tasks/todo-F3-autonomous-reliability.md), [Phase 3A audit](docs/audit/PHASE-3A-AUTONOMOUS-RELIABILITY-AUDIT.md), [Phase 3B report](docs/audit/PHASE-3B-AUTONOMOUS-RELIABILITY-REPORT.md), [progress](progress.md) and [feature list](feature_list.json).
  - Include the untracked [migration](crates/triage-engine/migrations/0017_autonomous_reliability.sql) and PostgreSQL suites [F3.1](crates/triage-engine/tests/f31_postgres_live_test.rs), [F3.2](crates/triage-engine/tests/f32_postgres_live_test.rs), [F3.3](crates/triage-engine/tests/f33_postgres_live_test.rs) and [F3.4](crates/triage-engine/tests/f34_postgres_live_test.rs) in the review alongside tracked changes in `triage-engine`, `sop-memory-rag`, `hermes-eval` and `web/src`.
- **Recommended Next Step** — Owner reviews the changes and approves a single commit or commits per slice. Complete Phase 3B close-out after approval.

The [Phase 2 implementation report](docs/audit/PHASE-2-IMPLEMENTATION-REPORT.md) and [progress history](progress.md) retain the earlier backlog.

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
