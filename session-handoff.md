# Session Handoff — `ykztir-ncx-ai`

- **Last Updated** `2026-12-16T21:30:00+07:00` (Asia/Jakarta)
- **Current Objective** Phase 1A (`F5R1`), Phase 1B (`F1B`), and Phase 2A (`F2A`) are CLOSED (`done`). Phase 2 (`2B.1`–`2E`) received **CONDITIONAL APPROVAL (owner decision)** with no cycle 4. Round 10 closes `N6` (documentation reconciliation) and records the exact coordinator-verified gate evidence (`646` passed on workspace + isolated live PG `triage_gate`, `llvm-cov` `81.37%` lines / `79.11` region / `72.07` fn, `zero_db_policy` `3/3`, `gitleaks` `0`, `100x` `2/2`, evals `13/13` & `10/10`, web Vitest `18/18` / `tsc` `0` / Linux `pnpm build` `4.48s`) and the deferred Phase 2F/3 backlog on uncommitted `e92a307` (`59 files changed, 8520 insertions(+), 638 deletions(-)`, 0 commits).
- **Closed Items** `H3`, `H4`, `H6` (sequential promotion), `H9` (strict codes/versions), `M1`, `M2` (legacy projection), `M3`, `D6/H5`, `N4/C1` (retained claim >240 chars), `N6` (documentation close-out).
- **Blockers / Deferred Backlog (Phase 2F/3)**
  - `N1 / H1`: Wrapped execution-claim leak: `"Saya sudah secara manual\n"` + `"melakukan restart server Siebel."` passes; `"Saya sudah membaca panduan restart aplikasi\n"` + `"Server Siebel dikelola oleh operator."` wrongly blocked (adverb discards the subject).
  - `N2 / C2`: Cross-target quantity: evidence `"Atur timeout 10 detik untuk gateway.SQL database memakai timeout 20 detik."` grounds `"Atur timeout gateway 20 detik"`; mixed-case filenames `backup.Sql` / `restore.Sql` / `backup.sql` still mis-resolve.
  - `N3 / C2`: `"Timeout gateway=− 1.5 detik"` (separated U+2212) still grounds.
  - `N5 / H8`: Replayed or contradictory `turn_index` (VERDICT 0 + CONFIRM 0; VERDICT 1 then CONFIRM 0) still reported as `confirm_verdict_handover_verified`.
  - `H2`: Citation rebuilt on confirmation without `visible_evidence_sha256`/truncation metadata (`sessions.rs:520-529,1946-1962`, `api/sse.rs:94-106`).
  - `H7`: Hermes judge evidence: `hermes-eval/src/source/postgres.rs:22,32,357-379` hashes a capped excerpt, logs counts, discards records.
  - `H10`: `store.rs:364,696` asset 2,048 limit + empty-assets exception; `admin.rs:462-476,638` skips reindex on unchanged approval after a failed refresh.
  - `Version race`: `memory/service.rs:725,916` validates before `memory/repo_postgres.rs:82,165` opens the write transaction.
  - `BM25 quantity`: `engine.rs:355-398` accepts 3-of-4 term overlap: `timeout koneksi 30 menit` vs `... 99 menit` (predicate only).
  - `Redesign`: `verify_claim_grounding` needs a span-bound, typed claim representation instead of case-by-case string/clause matching — the recurring N-class leaks are the symptom.
  - Phase 2F live ablations (`E0`–`E8`) and Live LLM evaluation remain `NOT RUN`; `P1B-C04` 8 crash-recovery items remain in Phase 3 backlog; Production Ready remains `NO`.
- **Files** `docs/audit/PHASE-2-IMPLEMENTATION-REPORT.md`, `progress.md`, `feature_list.json`, `session-handoff.md`, `tasks/plan-F2B1-evidence-identity-and-traceability.md`, `tasks/todo-F2B1-evidence-identity-and-traceability.md`, plus the uncommitted Phase 2B–2E workspace diff (`59 files changed, 8520 insertions(+), 638 deletions(-)`, 0 commits on `e92a307`).
- **Recommended Next Step** Proceed per Owner decision: commit/checkpoint Phase 2B–2E on `main` when authorized, then execute Phase 2F controlled ablations (`E0`–`E8`) and address the deferred Phase 2F/3 backlog (starting with the typed span-bound `verify_claim_grounding` redesign and remaining `N1`/`N2`/`N3`/`N5`/`H2`/`H7`/`H10`/tx-race/BM25 items).
- **Active Branch** `main` at GitHub checkpoint `e92a307` (`origin/main` synced; all Phase 2 changes are uncommitted local changes; no commit/push/merge/deploy performed).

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
