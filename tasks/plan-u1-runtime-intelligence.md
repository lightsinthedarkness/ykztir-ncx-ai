# Plan (v2) — Slice U1: Runtime Intelligence (`F9-u1-runtime-intelligence`)

- **Spec:** [spec/SPEC-u1-runtime-intelligence.md](../spec/SPEC-u1-runtime-intelligence.md) (v2 — all Gate G1 findings `C1`–`C4`, `R1`–`R5`, `M1`–`M3` addressed)
- **Branch:** `feat/u1-runtime-intelligence`
- **Execution Order:** Strict sequential TDD (RED → GREEN → REFACTOR) across 4 vertical tasks.

---

## Task Breakdown

### Task 0 — Provider Contract (`tools`, `response_format`, `TokenUsage`, Out-of-Band Stream `tool_calls`, `RigAdapter::complete_stream`, `ProviderChain` Trait) + Qwen3 `ThinkStripper`
- **Files:**
  - `crates/triage-engine/src/agent/think_filter.rs` (new, exported in `agent/mod.rs`): O(1)-tail ASCII-case-insensitive `ThinkStripper` (`MAX_THINK_BYTES = 64 * 1024` → `Err(ModelUnavailable)`, zero leakage on unclosed `<think>`) + `strip_think_blocks(&str)`.
  - `crates/triage-engine/src/agent/provider/mod.rs`: Add `OpenAiToolDef`, `OpenAiFunctionDef`, `ResponseFormat`, `TokenUsage`, `CompletionRequest::{with_tools, with_response_format}`, `CompletionResponse.usage`, `CompletionStream::{with_provider_id, reported_usage, take_tool_calls}`, and `impl TriageModelClient for ProviderChain` (`provider_id = "provider-chain"`, pre-first-chunk `complete_stream` failover + audit, `health()`). Update existing struct literals in `src/` & `tests/` (`M1`).
  - `crates/triage-engine/src/agent/provider/local.rs`: Serialize `tools`/`tool_choice`/`response_format`/`stream_options.include_usage`; parse native `tool_calls` + ignore `reasoning_content` + reject think-only visible-empty replies in `post_once`; in `pump_sse` tolerate usage-only chunks (`choices: []`), store `TokenUsage`, assemble `delta.tool_calls` in `BTreeMap<u32, AccumulatedToolCall>` (`MAX_ACCUMULATED_TOOL_CALLS = 8`, `<= MAX_MODEL_REPLY_BYTES`) into out-of-band side channel with `saw_content = true`.
  - `crates/triage-engine/src/agent/provider/rig_adapter.rs`: Keep `from_rig_request` signature intact, preserve `tools`/`response_format`, implement `complete_stream()` stamping `PROVIDER_LOCAL_RIG`.
  - `crates/triage-engine/src/agent/agent_loop.rs`: Feed `ThinkStripper` output into `accumulated` & `TokenForwarder` in `streamed_reply`; check `stream.take_tool_calls()` first (calling `forwarder.finish(false)` on native tool calls); reject think-only empty replies with `ModelUnavailable`; propagate `TokenUsage` & visible `ttft_ms` into `LoopOutcome`.
- **TDD Tests:**
  - `crates/triage-engine/tests/streaming_test.rs` & `crates/triage-engine/tests/provider_fallback_test.rs`: Native JSON & SSE `tool_calls` (incl. prose+tool-call interleaving with 0 leak & unbounded `index` cap), `reasoning_content` ignored, usage-only SSE chunk, `ThinkStripper` split-delta TTFT + overflow error + unclosed `<think>` + `<ALIAS_NAME>` preservation, `RigAdapter::complete_stream` provider ID, `ProviderChain::complete_stream` failover + audit event.

### Task 1 — Exact Local `tokenizers 0.23.2` Counter + Static KV-Cache `system` Prefix + Transient Turn Framing + `Interview` Tool Execution Guard
- **Files:**
  - `Cargo.toml` & `crates/triage-engine/Cargo.toml`: Add `tokenizers = { version = "0.23", default-features = false, features = ["onig"] }` (verify `cargo tree -i tokenizers` single version `0.23.2` and `cargo tree -i openssl-sys` empty on `lightvela-vm`).
  - `crates/triage-engine/src/agent/tokenizer.rs` (new): `TokenCounter` trait, `HeuristicTokenCounter`, `HfTokenizerCounter::from_file` (bounded `32 MiB`, `is_file()`, `Tokenizer::from_bytes`, non-panicking fallback to `estimate_tokens`).
  - `crates/triage-engine/src/agent/compaction.rs`: Add `ContextCompactor::with_token_counter(Arc<dyn TokenCounter>)`.
  - `crates/triage-engine/src/agent/parser.rs` & `crates/triage-engine/src/mcp/loop_executor.rs`: Add `description: String` to `ToolSpec` keeping `ToolSpec::new` compatible + `with_description` (`M2`).
  - `crates/triage-engine/src/agent/agent_loop.rs`:
    - Move `"Never echo XML wrapper tags..."` and trust hierarchy once into `SYSTEM_FRAME_RULE`; remove raw `<sop_chunk>`/`<untrusted_log_paste>`/`<temporal_provenance>` tags from `stage_guidance_for()`.
    - Keep `system_prompt()` 100% static (no `<session_digest>` or `Stage:`).
    - Keep `self.history` data-only (`<user_message>` escaped); transiently append `<session_digest>` and `<turn_guidance>` in `render_messages()` for the current turn.
    - Add `b"USER_MESSAGE"` and `b"THINK"` to `RESERVED_UPPERCASE_TAGS`.
    - Attach `OpenAiToolDef`s only when `stage != Interview`, AND reject any parsed `ToolCall` during `Interview` as `ToolNotAllowed` observation without executing `self.tools.execute` (`R3`).
    - Add `AgentLoop::with_token_counter(...)`.
  - `crates/triage-engine/src/config.rs`: Add `tokenizer_path: Option<PathBuf>`, `llm_router_enabled: bool`, `router_timeout_ms: u64` (`1_000..=30_000`, default `8_000`) + validation.
- **TDD Tests:**
  - `crates/triage-engine/tests/agent_loop_test.rs`: Migrate 3 assertions (`L371`, `L409`, `L590-608`) from `req.system` to rendered user message WITHOUT weakening assertions + add byte-identical `req.system` KV-cache test across all 4 stages & compaction + `Interview` tool-execution rejection test + `<USER_MESSAGE>`/`<THINK>` reserved tag test.
  - `crates/triage-engine/tests/input_scrub_test.rs`: Confirm `input_scrub_user_message_cannot_forge_a_frame` passes untouched.
  - `crates/triage-engine/tests/compaction_test.rs` & `crates/triage-engine/tests/config_test.rs`: `HfTokenizerCounter` from synthetic local JSON tokenizer, oversized/missing file error, new config bounds.

### Task 2 — Hybrid Structured Router (`LocalGuidedJsonRouter` + `HeuristicRouter` Pre-Filter & Fallback)
- **Files:**
  - `crates/triage-engine/src/state/router.rs` & `crates/triage-engine/src/state/slots.rs`: Add `#[serde(default)]` alongside `#[serde(deny_unknown_fields)]` on `RouterDecision` & `SlotPatch`.
  - `crates/triage-engine/src/state/llm_router.rs` (new, exported in `state/mod.rs`): `HybridStructuredRouter` (full-message 0 ms `HeuristicRouter` refusal pre-filter → stage gating skipping `Verdict` / full-slot `Analyze` → bounded `2_000`-char scrubbed `<user_message>` input → bounded `response_format` JSON Schema LLM call → monotonic refusal, `Confirmation::No` preservation, non-destructive slot merge, scrubbed/clamped fields → graceful fallback).
  - `crates/triage-engine/src/api/state.rs` & `crates/triage-engine/src/api/handlers/sessions.rs`: Add `router: Arc<dyn StructuredRouter>` (default `HeuristicRouter`) + `.with_router(...)` on `ApiState`, call `state.router().classify(...)` in `run_turn()`.
- **TDD Tests:**
  - `crates/triage-engine/tests/router_test.rs`: Heuristic refusal short-circuit (LLM never called), 200 KiB `log_paste` truncation guard, paraphrased Indonesian slot extraction, `Confirmation::No` non-override guard, non-overwrite of existing `segment`/slots, `<think>`-wrapped JSON handling, timeout/malformed-JSON fallback, secret scrubbing on extracted slots.

### Task 3 — Testable `ModelEnv` + Local `ProviderChain` Wiring + OTel GenAI Child Spans
- **Files:**
  - `crates/triage-engine/src/api/mod.rs`: Add `ModelEnv` + `build_model_from(env, config, audit)` (primary `RigAdapter(LocalModelClient)` + optional fallback `LocalModelClient` wrapped in `ProviderChain`, fail-closed on partial fallback config, never putting `JevProvider` into prose replies), eager `HfTokenizerCounter` startup load, and `HybridStructuredRouter` wiring in `run_api()`.
  - `crates/triage-engine/src/telemetry.rs` & `crates/triage-engine/src/api/handlers/sessions.rs`: Exact-match allowlist for numeric `gen_ai.usage.{prompt,completion,total}_tokens`, typed `llm_completion_attributes(...)`, parent `opentelemetry::Context` attaching `turn_span` + child spans `triage.router`, `retrieval.hybrid`, `llm.completion` with visible `llm.ttft_ms`.
- **TDD Tests:**
  - `crates/triage-engine/tests/telemetry_redaction_test.rs`: Numeric `gen_ai.usage.*` allowed while `prompt`/`token`/`refresh_token`/`api_key` stay strictly dropped; child spans share parent `trace_id`.
  - `crates/triage-engine/tests/provider_fallback_test.rs` & `crates/triage-engine/tests/session_api_test.rs`: `ModelEnv` partial-config rejection, 2-hop local `ProviderChain` streaming failover, `ApiState::with_model()` router preservation.

---

## Verification & Exit Gates
1. Gate G1 v2 re-audit `APPROVED` before coding.
2. Per-task TDD (`RED → GREEN → REFACTOR`) verified on `lightvela-vm` via `scripts/vm-cargo.ps1`.
3. Whole-branch fresh-context adversarial review + re-audit `APPROVED`.
4. Full `lightvela-vm` `bash ./init.sh` (`fmt`, `clippy -D warnings`, workspace tests incl. live PG, `zero_db_policy`, `llvm-cov >= 80%`, `gitleaks 0 leaks`, `0 openssl-sys`, `CONSTRAINTS.md 0 diff`).
5. Merge `feat/u1-runtime-intelligence` → `main`, push `origin/main`, verify GitHub Actions CI 4/4 `success`, sync `lightvela-vm`, update `feature_list.json` / `progress.md` / `session-handoff.md`.
