# Todo — Pre-UAT Hardening & Release Candidate 2 (`F13-pre-uat-rc2-hardening`)

- **Spec:** [spec/SPEC-pre-uat-rc2-hardening.md](../spec/SPEC-pre-uat-rc2-hardening.md)
- **Plan:** [tasks/plan-pre-uat-rc2-hardening.md](plan-pre-uat-rc2-hardening.md)

## Gate G1 — Design Audit
- [x] Direct Gate G1 cross-check against `verify/sop-doc-id.check.mjs`, `audit/chain.rs`, `http_client.rs`, `provider/local.rs`, `agent_loop.rs`, `sessions.rs`, and `automation/service.rs` — all 7 contract points verified compatible (`0` breaking changes) (`e3cdce0`)

## Wave 1 — UAT Startup & Core AI Agentic / RAG Blockers (`ce38a72`)
- [x] `P0-1`: Call `vector_store.ensure_collection().await` at `run_api()` startup & idempotently before `upsert_ingest_result`
- [x] `P0-4`: Add `enable_thinking: Option<bool>` (`chat_template_kwargs`), `TRIAGE_MAX_COMPLETION_TOKENS` (`2048`), `finish_reason == "length"` no-retry guard, and `Option<String>` `content` in `hermes-eval`
- [x] `P0-5`: Cap `log_paste` prompt injection (`4000` active / `1000` prior) + `overhead_tokens` (incl. `max_completion_tokens`) & oversized turn compaction in `ContextCompactor`
- [x] `P0-6`: Clear `slots.symptom`/`component` on `Confirmation::No` & 3rd `Ambiguous`, preserve word-boundary inline correction & reset `interview_turns`
- [x] `P0-7`: Separate `log_paste` from `ExecutionRequest` refusal, eliminate false-positive passive troubleshooting refusals while keeping destructive DDL/DML hard-refused, remove `&& !advisory` symptom block
- [x] `P1-8`, `P1-9`, `P1-13a`: Align prompt/verifier chunk caps to `4_800`, include approved-only `asset_captions`, wire `SSE_KEEPALIVE_SECS` keepalives, smart router short-circuit, & turn-budget subtraction

## Wave 2 — Security, Auth, SSRF, Qdrant Auth, Scrubber, PDF/Image & Hermes Hardening (`9be49ce`)
- [x] `P1-1` & `P1-2`: Remove `"refresh:global"`, offload Argon2id to `spawn_blocking` + `Semaphore`, split public vs auth `RateLimiter`, rate-cap `unknown_user` DB audit writes
- [x] `P1-4` & `P1-5`: Enforce IP-pinning across `LocalModelClient`/`JevClient`/`init_telemetry`/`TRIAGE_QDRANT_URL`; wire `TRIAGE_QDRANT_API_KEY`; digest-pin `qdrant/qdrant:v1.20.2@sha256:d2775927...` + `QDRANT__SERVICE__API_KEY` + JSON-escaped smoke header
- [x] `P1-6` & `P1-7`: Extend `scrubber.rs` (`srvrmgr /p` + multiline `/u.../p`, `srcstorepass`/`deststorepass`, URI creds, `Basic`/`X-Api-Key`, quoted/unquoted `curl -u`, JSON/YAML `*secret`) & sync `100x verify`; fail closed on PDF multi-filter & check `lopdf` before `pdf-extract`; bound-decode PNG/JPEG
- [x] `P1-11`: XML-frame `<transcript_excerpt>` + JSON Schema in `LocalJudgeEvaluator`, join `triage_feedback`/`hops > 0` + deterministic ordering in `PostgresTraceSource`, add `HERMES_JUDGE_API_KEY` & `HERMES_OUTBOUND_TIMEOUT_MS` (up to `180_000` aligned with `MAX_OUTBOUND_TIMEOUT_MS`), enforce benchmark thresholds in `api/handlers/hermes.rs`

## Wave 3 — Operability, Logging, Daemons, Runbook, UI & `v1.0.0-uat-rc2` (`c4ded3b`)
- [x] `P1-12`: Add `tracing-subscriber` (`0 openssl-sys`) across 3 daemons, populate `audit_log.session_id`, add migration `0012_audit_and_cursor_indexes.sql`
- [x] `P1-10`: Wire `TRIAGE_MIN_RERANK_SCORE`, fix `AgentLoop` assistant/tool role alternation & fail-closed stage/role tool filtering, add approved chunk excerpts to `sop_search`
- [x] `P1-13b` & `P1-14`: Add `--poll-secs 15`, terminal-bucket dedup (`has_terminal_key` covering `completed` + `dead_letter`), `1800s` Hermes lease, slim Qdrant-only `AutomationConfig` + `.env.automation.example` (no `TRIAGE_JWT_SECRET`, no ONNX load, `MemoryDenyWriteExecute=true`), and `16 MiB` route-scoped body limit on `/api/v1/admin/ingest-results`
- [x] `P0-2`, `P0-3`, `P1-3`, `P2-1`: Add `triage-api --hash-password`, harden `ONPREM-UAT-RUNBOOK.md` (BGE-M3 5-file staging, stdin-only curl ingest + authenticated compact logout, `assets`/`backups`/`psql` perms), and fix `AutomationPage.tsx` banner CSS + `useRef` mutex

## Final Review, Verification & Release
- [x] CVE audits: `pnpm --dir web audit --prod` **0 vulnerabilities** (`exit 0`); dev-only `vitest/tinypool` & offline `evals/promptfoo` findings noted (not bundled/deployed); `cargo-audit` not installed on `lightvela-vm`
- [x] Whole-branch adversarial review (`6c956627`) → fix (`c31fb46`) → re-audit (`62ace283`) → R2 closure (`2eab828`) → final re-audit **`APPROVED`** (`62ace283`, 0 Critical, 0 Required)
- [x] Passed 6/6 `web/` gates (`25/25` suites / `288/288` tests, `check:bundle` `365,593B`, `check:offline` `14 files`), `100x verify status` (`2/2 holds`), `evals` (`255/255`), and full `lightvela-vm` `bash ./init.sh` (`llvm-cov 80.34% >= 80%`, `postgres_live_test`, `portal_dist_e2e_test`, `OPENSSL_SYS_COUNT=0`, `gitleaks 0 leaks / 173 commits`, `CONSTRAINTS.md 0 diff`)
- [x] Update `feature_list.json`, `progress.md`, `session-handoff.md`; merge → push → verify CI 4/4 `success` → build `v1.0.0-uat-rc2` & run non-production live UAT gladi bersih on `lightvela-vm`
