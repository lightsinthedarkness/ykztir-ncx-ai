# Todo — Pre-UAT Hardening & Release Candidate 2 (`F13-pre-uat-rc2-hardening`)

- **Spec:** [spec/SPEC-pre-uat-rc2-hardening.md](../spec/SPEC-pre-uat-rc2-hardening.md)
- **Plan:** [tasks/plan-pre-uat-rc2-hardening.md](plan-pre-uat-rc2-hardening.md)

## Gate G1 — Design Audit
- [x] Direct Gate G1 cross-check against `verify/sop-doc-id.check.mjs`, `audit/chain.rs`, `http_client.rs`, `provider/local.rs`, `agent_loop.rs`, `sessions.rs`, and `automation/service.rs` — all 7 contract points verified compatible (`0` breaking changes)

## Wave 1 — UAT Startup & Core AI Agentic / RAG Blockers
- [ ] `P0-1`: Call `vector_store.ensure_collection().await` at `run_api()` startup & idempotently before `upsert_ingest_result`
- [ ] `P0-4`: Add `enable_thinking: Option<bool>` (`chat_template_kwargs`), `TRIAGE_MAX_COMPLETION_TOKENS` (`2048`), `finish_reason == "length"` no-retry guard, and `Option<String>` `content` in `hermes-eval`
- [ ] `P0-5`: Cap `log_paste` prompt injection (`4000` active / `1000` prior) + `overhead_tokens` & oversized single-turn compaction in `ContextCompactor`
- [ ] `P0-6`: Clear `slots.symptom`/`component` on `Confirmation::No` & 3rd `Ambiguous`, handle inline correction & reset `interview_turns`
- [ ] `P0-7`: Separate `log_paste` from `ExecutionRequest` refusal, eliminate false-positive `"jalankan"`+`"di prod"` refusals, remove `&& !advisory` symptom block
- [ ] `P1-8`, `P1-9`, `P1-13a`: Align prompt/verifier chunk caps to `4_800`, include approved-only `asset_captions`, wire `SSE_KEEPALIVE_SECS` keepalives, smart router short-circuit, & turn-budget subtraction

## Wave 2 — Security, Auth, SSRF, Qdrant Auth, Scrubber, PDF/Image & Hermes Hardening
- [ ] `P1-1` & `P1-2`: Remove `"refresh:global"`, offload Argon2id to `spawn_blocking` + `Semaphore`, split public vs auth `RateLimiter`, replace serialized `unknown_user` DB audit writes
- [ ] `P1-4` & `P1-5`: Enforce IP-pinning across `LocalModelClient`/`JevClient`/`init_telemetry`/`TRIAGE_QDRANT_URL`; wire `TRIAGE_QDRANT_API_KEY`; digest-pin `qdrant/qdrant:v1.20.2@sha256:d2775927...` + `QDRANT__SERVICE__API_KEY` + smoke header
- [ ] `P1-6` & `P1-7`: Extend `scrubber.rs` (`srvrmgr /p`, `srcstorepass`/`deststorepass`, URI creds, `Basic`/`X-Api-Key`, `curl -u`, JSON/YAML `:`) & sync `100x verify`; fail closed on PDF multi-filter & check `lopdf` before `pdf-extract`; bound-decode PNG/JPEG
- [ ] `P1-11`: XML-frame `<transcript_excerpt>` + JSON Schema in `LocalJudgeEvaluator`, join `triage_feedback`/`hops > 0` + deterministic ordering in `PostgresTraceSource`, add `HERMES_JUDGE_API_KEY` & `HERMES_OUTBOUND_TIMEOUT_MS`, enforce benchmark thresholds in `api/handlers/hermes.rs`

## Wave 3 — Operability, Logging, Daemons, Runbook, UI & `v1.0.0-uat-rc2`
- [ ] `P1-12`: Add `tracing-subscriber` (`0 openssl-sys`) across 3 daemons, populate `audit_log.session_id`, add migration `0012_audit_and_cursor_indexes.sql`
- [ ] `P1-10`: Wire `TRIAGE_MIN_RERANK_SCORE`, fix `AgentLoop` assistant/tool role alternation & stage/role tool filtering, add approved chunk excerpts to `sop_search`
- [ ] `P1-13b` & `P1-14`: Add `--poll-secs 15`, completed-bucket dedup, `1800s` Hermes lease/heartbeat, slim Qdrant-only `AutomationConfig` + `.env.automation.example` (no `TRIAGE_JWT_SECRET`, no ONNX load), and `16 MiB` limit on `/api/v1/admin/ingest-results`
- [ ] `P0-2`, `P0-3`, `P1-3`, `P2-1`: Add `triage-api --hash-password`, harden `ONPREM-UAT-RUNBOOK.md` (BGE-M3 staging, stdin-only curl ingest, `assets`/`backups`/`psql` perms), and fix `AutomationPage.tsx` banner CSS + `useRef` lock

## Final Review, Release & Live Gladi Bersih
- [ ] Run CVE audits (`pnpm audit` + `cargo audit`), whole-branch adversarial review (`code-reviewer` + `security-auditor`) → fix → re-audit `APPROVED`
- [ ] Pass 6/6 `web/` gates, `100x verify status` (`2/2 holds`), and full `lightvela-vm` `bash ./init.sh` (`llvm-cov >= 80%`, `postgres_live_test`, `portal_dist_e2e_test`, `0 openssl-sys`, `gitleaks 0 leaks`, `CONSTRAINTS.md 0 diff`)
- [ ] Update `feature_list.json`, `progress.md`, `session-handoff.md`; merge → push → verify CI 4/4 `success`
- [ ] Build **`v1.0.0-uat-rc2`** offline tarball + `SHA256SUMS` + annotated tag & execute non-production live UAT gladi bersih on `lightvela-vm`
