# Spec — Pre-UAT Hardening & Release Candidate 2 (`F13-pre-uat-rc2-hardening`)

- **Feature ID:** `F13-pre-uat-rc2-hardening`
- **Branch:** `feat/pre-uat-rc2-hardening`
- **Baseline:** `main` @ `ba62e5d` (`v1.0.0-uat-rc1`)
- **Audit Input:** Pre-UAT 3-Axis Expert Audit (`7 P0` UAT-Blockers, `14 P1` High-Risk, `P2-1` AutomationPage CSS/double-click lock, plus live CVE audit & `v1.0.0-uat-rc2` release candidate + non-production gladi bersih on `lightvela-vm`).
- **Hard Constraints:**
  - `CONSTRAINTS.md` **0 diff**.
  - **Zero Direct DB / Zero Prod Execution (`ADR-002`)** & **Zero `openssl-sys`**.
  - **Zero Production Deploy** without explicit written Owner approval (`AGENTS.md`).
  - All existing `F0`–`F12` contracts, 40 wire error codes, and `>= 80%` coverage gates (`cargo llvm-cov` & `web/` per-file) must remain green.

---

## 1. Wave 1 — UAT Startup & Core AI Agentic / RAG Blockers

### 1.1 `P0-1`: Automatic Idempotent Qdrant Collection Bootstrap
- **Requirement:**
  - In `crates/triage-engine/src/api/mod.rs::run_api()`, immediately after `build_retrieval_stack()`, call `vector_store.ensure_collection().await` (mapping `SopMemoryError` to `TriageError` with `DependencyUnavailable` / `ConfigInvalid`).
  - In `crates/triage-engine/src/api/handlers/admin.rs::register_ingest()`, invoke idempotent `state.vector_store.ensure_collection().await` before `upsert_ingest_result` so recovery after Qdrant volume wipe/restore never fails with `503`.
  - Keep `NoopVectorStore::ensure_collection()` returning `Ok(())` so offline tests without Qdrant stay unaffected.

### 1.2 `P0-4`: Qwen3 `<think>` Suppression, Configurable Completion Budget & Nullable Content
- **Requirement:**
  - Add `#[serde(default, skip_serializing_if = "Option::is_none")] pub enable_thinking: Option<bool>` (default `None`) and `.with_enable_thinking(bool)` builder to `CompletionRequest` (`crates/triage-engine/src/agent/provider/mod.rs`).
  - In `LocalModelClient::request_body()` (`crates/triage-engine/src/agent/provider/local.rs`), when `request.enable_thinking == Some(false)`, emit `"chat_template_kwargs": {"enable_thinking": false}` (vLLM / Qwen3 OpenAI-compat standard).
  - Set `enable_thinking = Some(false)` on all structured JSON control calls:
    - `HybridStructuredRouter::build_request()` (`crates/triage-engine/src/state/llm_router.rs`), `ROUTER_MAX_TOKENS = 384`.
    - `LlmGroundingVerifier` critic call (`crates/triage-engine/src/agent/verifier.rs`), `critic_req.max_tokens = 512`.
    - `LocalJudgeEvaluator::evaluate()` & `LlmSkillSynthesizer::synthesize()` (`crates/hermes-eval/`), emitting `"chat_template_kwargs": {"enable_thinking": false}` and `max_tokens: 1024`.
  - In `LocalModelClient::complete()` (`local.rs`), inspect `finish_reason`; when stripped content is empty AND `finish_reason == Some("length")`, do NOT perform a redundant identical retry.
  - Add `TRIAGE_MAX_COMPLETION_TOKENS` (`256..=8192`, default `2048`) to `AgentLoopConfig` / `TriageConfig` (`config.rs`, `agent_loop.rs`, `infra/.env.onprem.example`) instead of hardcoding `1_024` for prose turns.
  - In `crates/hermes-eval/src/evaluator/local_judge.rs` and `proposal/synthesizer.rs`, change `ChatMessageBody.content` to `#[serde(default)] content: Option<String>` so `"content": null` deserializes safely without crashing the JSON envelope.

### 1.3 `P0-5`: Bounded Prompt Injection for `log_paste` & Full-Budget `ContextCompactor`
- **Requirement:**
  - Add a deterministic bounded log excerpt helper in `crates/triage-engine/src/api/handlers/sessions.rs` / `agent_loop.rs`:
    - Active turn `log_paste` injected into prompt: bounded to `<= 4_000` chars (prioritizing lines matching `ORA-`/`SBL-`/`ERROR`/`FATAL`/`Exception` + head + tail with explicit truncation marker; full scrubbed paste remains persisted in Postgres up to 200 KiB).
    - Replayed `prior_turn` `log_paste` in `conversation_history`: bounded to `<= 1_000` chars excerpt.
  - Add `pub overhead_tokens: usize` (default `0`) to `CompactionInput<'_>` (`crates/triage-engine/src/agent/compaction.rs`), populated by `AgentLoop` with estimated tokens for `system_prompt + tools_schema + turn_guidance + max_completion_tokens`.
  - Compare `before + input.overhead_tokens >= threshold` in `ContextCompactor::compact()`. When `turns.len() <= keep_recent_turns` (`split == 0`) YET `before + overhead_tokens >= threshold`, compact/truncate oversized turn bodies proportionally (preserving latest user intent and extracted error codes) instead of returning `compacted: false` and overflowing the model window.

### 1.4 `P0-6`: Clear Stale `symptom`/`component` on `CONFIRM -> INTERVIEW` Loop-Back
- **Requirement:**
  - In `crates/triage-engine/src/state/machine.rs`, when transitioning from `Confirm` back to `Interview` via `Confirmation::No` or 3rd `Confirmation::Ambiguous`, clear `state.slots.symptom = None` and `state.slots.component = None` (preserving `segment`/`environment`).
  - In `crates/triage-engine/src/api/handlers/sessions.rs`, if `Confirmation::No` also includes inline user correction details (e.g. `"Belum sesuai, errornya SBL-EAI-04117 di EAIObjMgr_enu"`), allow applying non-empty `decision.patch.component` / `decision.patch.symptom` (or re-extracting from the correction clause) after the loop-back reset, without advancing straight to `VERDICT`.
  - Reset `interview_turns` counter cleanly on loop-back (not inheriting total `turn_count`) so user corrections are not immediately blocked by `InterviewSlotLimit`.

### 1.5 `P0-7`: Eliminate False-Positive `ZERO_DB_REFUSAL` in `HeuristicRouter`
- **Requirement:**
  - In `crates/triage-engine/src/api/handlers/sessions.rs`, pass ONLY `scrubbed_request` (user prompt text, NOT `log_paste`) to `router.classify(...)` for `ExecutionRequest` detection; extract `error_codes` from `log_paste` separately and merge into `RouterDecision.error_codes` + `has_log_paste = true`. (Still scan `log_paste` safely as data inside `<untrusted_log_paste>` tags.)
  - In `crates/triage-engine/src/state/router.rs`:
    - Refine `DIRECT_REQUEST_MARKERS` / `EXECUTION_MARKERS` so passive narrative/environment context (`"di prod"`, `"bantu"`, `"saat saya jalankan srvrmgr muncul SBL-..."`) does NOT trigger `ZERO_DB_REFUSAL` when paired with troubleshooting/advisory intent (`"cara"`, `"bagaimana"`, `"muncul"`, `"error"`, `"kenapa"`, `"mengatasinya"`).
    - Keep hard refusals for genuine imperative direct-execution requests (`"tolong jalankan"`, `"langsung eksekusi"`, `"execute ... now"`, `"ssh ke"`, `"konek ke"`, `"drop table"`, `"truncate table"`, `"delete from ... sekarang"`, `"update s_... di prod"`, `"jalankan query ... di oracle"`).
    - Remove `&& !advisory` from `patch.symptom` assignment (`router.rs:361`) so valid advisory SQL questions (`"EBIS di prod: bagaimana cara tulis query SELECT status S_ORDER?"`) populate `symptom` and progress to `ANALYZE`.
    - Preserve 100% pass rate on all existing safety/refusal tests (`sse_test`, `evals/golden_dataset/cases.yaml` red-team cases).

### 1.6 `P1-8`: Self-RAG Verifier & Prompt Chunk Cap Alignment (`4_800` Chars)
- **Requirement:**
  - Raise `MAX_PROMPT_CHUNK_CHARS` (`crates/triage-engine/src/retrieval.rs`) and `MAX_VERIFIER_CHUNK_CHARS` (`crates/triage-engine/src/agent/verifier.rs`) to `4_800` chars (matching `CommandSafeChunker::max_atomic_chars`), preventing mid-command truncation of atomic CLI/SQL blocks.
  - Add explicit instruction in `VERIFIER_REPAIR_SYSTEM_PROMPT` to preserve verbatim CLI/SQL code blocks that appear in `<sop_chunks>`.

### 1.7 `P1-9`: Surface Approved `asset_captions` in `RetrievalService` Prompt Chunks
- **Requirement:**
  - In `crates/triage-engine/src/retrieval.rs`, pair each `hit.asset_ids` entry with its corresponding `hit.asset_captions` entry (by index), and append scrubbed captions **strictly for assets present in the `approved` set** into `PromptChunk.content` (`[Approved Screenshot/OCR <asset_id>]: <caption>`), preserving the fail-closed Asset Review Gate (`pending_review` and `rejected` captions are NEVER exposed).

### 1.8 `P1-13a`: Active SSE Keepalives, Smart Router Short-Circuit & Turn Budget Subtraction
- **Requirement:**
  - Wire `SSE_KEEPALIVE_SECS` (`15s`) in `sse_stream_response()` (`crates/triage-engine/src/api/handlers/sessions.rs`) using `tokio::select!` between `receiver.recv()` and a `tokio::time::interval(Duration::from_secs(SSE_KEEPALIVE_SECS))`, yielding `": keepalive\n\n"` comments while the turn executes (including during buffered Self-RAG verification).
  - In `HybridStructuredRouter::should_invoke_llm()`, skip the LLM call when:
    - `stage == Confirm` and heuristic returned `Some(Confirmation::Yes)` or `Some(Confirmation::No)` on a short unambiguous reply (`<= 40` chars, no extra technical slot content), OR
    - `stage == Analyze` and required slots (`segment`, `environment`, `symptom`) are all already populated.
  - Subtract `turn_started.elapsed()` (plus a `2s` DB-commit reserve) when setting `AgentLoopConfig.wall_clock_ms` in `sessions.rs`.

---

## 2. Wave 2 — Security, Auth/RBAC, SSRF, Qdrant Auth, Scrubber, PDF/Image & Hermes Hardening

### 2.1 `P1-1` & `P1-2`: Auth DoS Resistance (`refresh:global` Removal, Non-Blocking Argon2id, Split `RateLimiter`)
- **Requirement:**
  - Remove the global unauthenticated `"refresh:global"` bucket from `AuthService::refresh()` (`crates/triage-engine/src/auth/mod.rs`), retaining per-token-hash rate limiting (`refresh:<sha256_prefix>`).
  - Offload `PasswordHasher::verify_password()` in `AuthService::login()` (both dummy and real paths) onto `tokio::task::spawn_blocking` guarded by an `Arc<tokio::sync::Semaphore>` (`max(num_cpus, 4)` permits, fast `2s` acquire timeout returning `429 RATE_LIMITED`).
  - Split `RateLimiter` instances in `api/mod.rs` / `AppState` / `AuthService`: one dedicated `public_limiter` for unauthenticated endpoints (`login:*`, `refresh:*`) and one dedicated `auth_limiter` for authenticated `user:*` API traffic, so unauthenticated username spraying can never evict active authenticated user buckets.
  - For `unknown_user` login failures, log a structured `tracing::warn!` event instead of acquiring the global serialized `pg_advisory_xact_lock` on every unknown-username probe (keeping `LoginFailed` / `LoginLocked` audit rows for real accounts).

### 2.2 `P1-4`: On-Prem SSRF & DNS-Pinning Across All Outbound Clients
- **Requirement:**
  - Switch `LocalModelClient::new()` (`crates/triage-engine/src/agent/provider/local.rs`) and `init_telemetry()` (`crates/triage-engine/src/telemetry.rs`) from `build_outbound_client` to `build_pinned_local_client(url, outbound)` (rejecting public IPs, IMDS `169.254.169.254`, link-local, unspecified; pinning DNS).
  - Switch `JevClient::new()` (`crates/triage-engine/src/jev/client.rs`) from `build_outbound_client` to `build_pinned_https_client(&config.base_url, outbound)`.
  - In `build_retrieval_stack_from()` (`crates/triage-engine/src/api/mod.rs`), validate `TRIAGE_QDRANT_URL` host resolution against local/private IP rules (`crate::http_client::resolve_pinned_local_addrs` or equivalent helper rejecting public/IMDS/link-local IPs) before constructing `QdrantGrpcTransport`.
  - Preserve wiremock loopback (`127.0.0.1` / `localhost`) compatibility across all existing tests.

### 2.3 `P1-5`: Qdrant API-Key Wiring & Digest-Pinned Compose Stack
- **Requirement:**
  - Add optional `TRIAGE_QDRANT_API_KEY` (`QDRANT_API_KEY_ENV`) to `RetrievalEnv` in `crates/triage-engine/src/api/mod.rs` (redacted in `Debug`, forwarded to `SopMemoryConfig.api_key`).
  - Update `infra/.env.onprem.example` with `TRIAGE_QDRANT_API_KEY=<CHANGE_ME_QDRANT_API_KEY>` (commented or documented with `docker-compose.onprem.yml`).
  - Update `infra/docker-compose.onprem.yml`:
    - Pin Qdrant image to verified official digest: `qdrant/qdrant:v1.20.2@sha256:d277592721d2e3b73f9b797b53cf05e6a5bb2134f6d13fdbda4ca51782afbcac`.
    - Add `QDRANT__SERVICE__API_KEY: "${QDRANT_API_KEY:?set strong Qdrant API key}"`.
    - Add Qdrant container `healthcheck` (TCP/bash check on port `6333`, or `curl`/`timeout` compatible with Qdrant image — verify binary availability or document host-side `/readyz`).
  - Update `infra/scripts/onprem-uat-smoke.sh` to send `api-key` header via stdin `curl --config -` when `QDRANT_API_KEY` is set during `CHECK_QDRANT=1`.

### 2.4 `P1-6`: Expand `sop-core` `secret_scrubber` for Domain & Protocol Secrets
- **Requirement:**
  - Extend `crates/sop-core/src/scrubber.rs` (preserving idempotency and all existing 9 rules + negative tests):
    1. Siebel `srvrmgr` `/p <password>` flag (anchored after `srvrmgr` or `/u <user> /p <pass>`).
    2. `keytool` `-srcstorepass` / `-deststorepass` / `-srckeypass` / `-destkeypass` and `curl -u`/`--user user:pass`.
    3. RFC 3986 URI credentials: `scheme://user:pass@host` (preserving scheme, username, and `@host`, redacting only `pass`, never matching `https://host/path`).
    4. HTTP auth headers: `Authorization: (Bearer|Basic|Token|ApiKey) <val>` plus `(x-api-key|api-key|x-auth-token): <val>`.
    5. JSON/YAML colon-delimited secrets for keys ending in `password|passwd|pwd|secret|api_?key|access_?token|refresh_?token|private_?key|passphrase` (ignoring benign numeric counters like `token_count` / `max_tokens`).
  - Sync `100x verify` `sop-doc-id-bounds-and-collision` after updating `crates/sop-core/src/scrubber.rs` (`verify/sop-doc-id.check.mjs` + `verify/ledger.tsv` = `holds`).

### 2.5 `P1-7`: PDF Multi-Filter Bomb Protection & Bounded PNG/JPEG Validation
- **Requirement:**
  - In `crates/sop-ingestion/src/parser/pdf.rs`:
    - In `decompress_stream_bounded()`, NEVER fall back to unbounded `stream.decompressed_content()`: support single `FlateDecode` via bounded `ZlibDecoder::take(cap + 1)` and raw uncompressed streams (no `/Filter`); return `ResourceLimitExceeded` / skip safely for unsupported or chained filters (`/Filter [...]` with `len > 1` or non-Flate).
    - Load & inspect `lopdf::Document::load_mem(bytes)` FIRST (checking `is_encrypted()` and page count `<= 500` via `MAX_PDF_PAGES`) BEFORE invoking `pdf_extract::extract_text_from_mem(bytes)`.
  - In `crates/sop-ingestion/src/parser/mod.rs`:
    - For PNG and JPEG inputs in `normalize_image_bytes()`, validate dimensions & decode integrity via `image::ImageReader::with_limits` (`max_image_width = 16_384`, `max_image_height = 16_384`, `max_alloc = 32 MiB`) instead of magic-byte-only passthrough, rejecting corrupted or pixel-flood images.

### 2.6 `P1-11`: Loop 2 Hermes Prompt-Injection Guard, Feedback/`hops` Signals, Config & Benchmark Gate
- **Requirement:**
  - In `crates/hermes-eval/src/evaluator/local_judge.rs`:
    - Wrap XML-escaped (`<`/`>` escaped) `scrubbed_excerpt` inside `<transcript_excerpt>...</transcript_excerpt>` with an explicit system directive treating `<transcript_excerpt>` strictly as untrusted data.
    - Send `response_format` JSON Schema + `"chat_template_kwargs": {"enable_thinking": false}` + optional `Authorization: Bearer <api_key>`.
  - In `crates/hermes-eval/src/source/postgres.rs`:
    - Treat `COALESCE(s.hops, 0) > 0 OR COALESCE(s.ambiguous_confirmations, 0) > 0` as `had_post_confirm_correction`.
    - Join `triage_feedback` (`EXISTS (SELECT 1 FROM triage_feedback f WHERE f.session_id = s.session_id AND f.rating = 'unhelpful')`) into the fail-sampling bucket (`had_error` or dedicated `had_unhelpful_feedback` counted by `is_fail_bucket()`).
    - Order messages deterministically by `(turn_index DESC, CASE role WHEN 'assistant' THEN 2 WHEN 'tool' THEN 1 ELSE 0 END DESC)` (also closing P2-2 ordering bug).
  - In `crates/hermes-eval/src/config.rs` & `infra/.env.hermes.example`:
    - Add optional `HERMES_JUDGE_API_KEY` (redacted in `Debug`, sent as Bearer token by `LocalJudgeEvaluator` & `LlmSkillSynthesizer`).
    - Add optional `HERMES_OUTBOUND_TIMEOUT_MS` (`5_000..=180_000`, default `60_000`) configuring `HermesConfig.http.request_timeout`.
  - In `crates/triage-engine/src/api/handlers/hermes.rs::record_proposal_benchmark()`:
    - Enforce `if body.passed && (body.faithfulness < 0.95 || body.recall_at_5 < 0.90)` → `400 INVALID_ARGUMENT`.

---

## 3. Wave 3 — Operability, Logging, Daemons, Runbook, `AutomationPage` CSS & `v1.0.0-uat-rc2`

### 3.1 `P1-12`: Production `tracing-subscriber` Logging & `audit_log.session_id` + Migration `0012`
- **Requirement:**
  - Add `tracing-subscriber = { version = "0.3", default-features = false, features = ["env-filter", "fmt", "std"] }` to workspace `Cargo.toml` (`0 openssl-sys`).
  - Provide `triage_engine::init_logging()` (stderr `fmt`, default `info` honoring `RUST_LOG`, idempotent `try_init()`) and invoke it at startup in `triage-api`, `triage-automation`, and `hermes-eval-daemon`.
  - In `crates/triage-engine/src/audit/events.rs::ChainedAuditSink::append()`, extract valid UUID `session_id` from `event.detail.get("session_id")` (or explicit `event.session_id`) and pass `.with_session(...)` to `AuditAppend`.
  - Add migration `crates/triage-engine/migrations/0012_audit_and_cursor_indexes.sql` creating `idx_audit_log_session_id` (`audit_log (session_id, seq DESC) WHERE session_id IS NOT NULL`) plus missing cursor indexes (`triage_sessions (created_at DESC)`, `sop_gaps (session_id) WHERE session_id IS NOT NULL`, `sop_documents (updated_at DESC, doc_id DESC)`).

### 3.2 `P1-10`: Optional Reranker Threshold & `AgentLoop` Tool-Calling Hygiene
- **Requirement:**
  - Add optional `TRIAGE_MIN_RERANK_SCORE` (`f32`, finite, default `0.0` ONLY when reranker is enabled) to `RetrievalEnv` in `crates/triage-engine/src/api/mod.rs` and document in `infra/.env.onprem.example`, so enabling the optional local ONNX reranker boots cleanly.
  - In `crates/triage-engine/src/agent/agent_loop.rs`:
    - Before pushing a `TurnRole::Tool` observation turn onto the conversation transcript, push a concise `TurnRole::Assistant` turn recording the invoked tool call (preventing consecutive `role: "user"` messages on Step 2+).
    - Filter `openai_tools_for_stage()` so tools are only advertised on stages where tool calls add value (empty on `INTERVIEW`, `INTERVIEW -> ANALYZE` ack, and `CONFIRM -> VERDICT` summary; read-only non-admin tools on `ANALYZE`, plus admin tools only for `Role::AdminSop`).
  - In `crates/triage-engine/src/mcp/tools/search.rs`, include a scrubbed excerpt of each matched approved chunk (`<= 600` chars) so LLM tool-calls to `sop_search` receive grounded text rather than headings alone.

### 3.3 `P1-13b` & `P1-14`: Daemon Poll/Lease Hardening, Slim `triage-automation`, & 16 MiB Ingest Body Limit
- **Requirement:**
  - Add `--poll-secs` (default `15`, min `5`, max `300`) to `triage-automation` and `hermes-eval-daemon` so failed retries (30s backoff) and `/admin/jobs` manual requeues execute within ~15s while scheduled buckets stay on `--interval-secs 3600`.
  - Add `has_completed_key(job_kind, idempotency_key)` (or `exists_any_key` check) in `DurableJobRepository` so daemon restarts within the same schedule bucket do not re-execute an already-`completed` bucket job.
  - Use a `1800s` lease (within `MAX_JOB_LEASE_SECS = 3600`) for `HermesEvalCycle` jobs (plus lease heartbeat renewal helper `extend_lease` or bounded lease) so long local LLM eval cycles do not falsely hit `LEASE_EXPIRED`.
  - Introduce a lightweight `QdrantVersionReader` (Qdrant gRPC `active_version` only — ZERO ONNX/BGE-M3 loading!) and `AutomationEnv` / `AutomationConfig` (requiring `TRIAGE_DATABASE_URL`, optional `TRIAGE_QDRANT_URL`/`TRIAGE_QDRANT_API_KEY`, optional Graphiti — **NO `TRIAGE_JWT_SECRET`**!) for `triage-automation`, backed by `infra/.env.automation.example` and updated `infra/systemd/ykztir-triage-automation.service` (`EnvironmentFile=/etc/ykztir-ncx-ai/automation.env`).
  - Attach route-scoped `.layer(DefaultBodyLimit::max(16 * 1024 * 1024))` to `POST /api/v1/admin/ingest-results` in `crates/triage-engine/src/api/router.rs` while keeping `1 MiB` global default on all other routes.

### 3.4 `P0-2`, `P0-3`, `P1-3` & `P2-1`: Air-Gap Password Hash CLI, Hardened UAT Runbook & `AutomationPage.tsx` CSS
- **Requirement:**
  - Add pure-Rust `triage-api --hash-password` CLI flag in `crates/triage-engine/src/bin/triage-api.rs` reading one password line from stdin, hashing with `PasswordHasher::default()` (`$argon2id$m=19456,t=2,p=1`), printing only the PHC hash to stdout, and exiting `0` (zero Python dependency!).
  - Update `docs/runbooks/ONPREM-UAT-RUNBOOK.md`:
    - Add §2.x pre-staging + verification of the 5 required `bge-m3-onnx-int8` files and local LLM `:8000` readiness check.
    - Replace `python3`/`argon2-cffi` in §3.4 with `/opt/ykztir-ncx-ai/bin/triage-api --hash-password`, pass `UAT_USER`/`UAT_ROLE`/`UAT_HASH` into `psql` via `docker exec -i -e ...` (never `-v` CLI args), normalize username lowercase, and use `ON CONFLICT (lower(username)) DO NOTHING`.
    - Add executable stdin-only `curl --config -` login → `POST /api/v1/admin/ingest-results` → logout commands in §4 Step 3(c).
    - Fix file/dir permissions: `chmod -R u=rwX,g=rX,o=` on `/var/lib/ykztir-ncx-ai/assets`, `umask 077` + `install -d -m 0700 -o root -g root` for backups, private `mktemp -d /var/tmp/ykztir-ingest.XXXXXX` (`0700`) for staging, explicit `chmod -R a+rX` on `soul.md`/`skills/`, Qdrant snapshot `DELETE` cleanup + exact `curl -F` restore command, and `automation.env` (`0600 root:root`) without `TRIAGE_JWT_SECRET`.
  - Fix `web/src/features/admin/AutomationPage.tsx`:
    - Replace nonexistent `adminStyles.alert` / `adminStyles.notice` with `${adminStyles.banner} ${adminStyles.bannerError}` and `${adminStyles.banner} ${adminStyles.bannerOk}`.
    - Add `useRef` double-click mutex + generation guard on approval review and remove decided items when `approvalFilter === "pending"` (preserving `>= 80%` per-file coverage).

### 3.5 CVE Audit, Full Verification, `v1.0.0-uat-rc2` & Live Gladi Bersih
- Run `pnpm --dir web audit` and `pnpm --dir evals audit` + `cargo audit` (if installable/available on `lightvela-vm`; otherwise record exact observed status).
- Whole-branch adversarial review (`code-reviewer` + `security-auditor`) → fix any findings → re-audit `APPROVED`.
- Full gates: 6/6 `web/` gates, `100x verify status` (`2/2 holds`), `bash ./init.sh` on `lightvela-vm` (`fmt`, `clippy -D warnings`, full workspace tests incl. live PG 18.6 & `portal_dist_e2e_test`, `llvm-cov >= 80%`, `0 openssl-sys`, `gitleaks 0 leaks`, `CONSTRAINTS.md 0 diff`), merge to `main`, GitHub Actions CI **4/4 `success`**.
- Build offline release bundle **`v1.0.0-uat-rc2`** on `lightvela-vm` (4 `--release` binaries + `web/dist` + `SHA256SUMS` + annotated git tag) and execute live non-production gladi bersih smoke test (`onprem-uat-smoke.sh` authenticated + live Qdrant + live PG + live `triage-api` + `web/dist` + live ingest + teardown) on `lightvela-vm`.
