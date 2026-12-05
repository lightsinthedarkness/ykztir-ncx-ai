# Todo (v2) — Slice U1: Runtime Intelligence (`F9-u1-runtime-intelligence`)

- **Spec:** [spec/SPEC-u1-runtime-intelligence.md](../spec/SPEC-u1-runtime-intelligence.md) (v2)
- **Plan:** [tasks/plan-u1-runtime-intelligence.md](plan-u1-runtime-intelligence.md) (v2)

## Gate G1 — Design Audit
- [x] Initial fresh-context adversarial review (`7026da67` → `CHANGES_REQUESTED`: 4 Critical `C1`–`C4`, 5 Required `R1`–`R5`, 3 Minor `M1`–`M3`)
- [x] Gate G1 v2 re-audit confirming all `C1`–`C4` & `R1`–`R5` closed (`7295c1ee` → `APPROVED_WITH_MINOR_NOTES`)

## Implementation Checklist (Strict Sequential TDD)
- [x] **Task 0:** `ThinkStripper` (`MAX_THINK_BYTES = 64 KiB` O(1) tail, ASCII-safe) + Provider contract (`tools`, `response_format`, `TokenUsage`, out-of-band `CompletionStream::take_tool_calls()` w/ `BTreeMap` cap 8, `reasoning_content` suppression, `RigAdapter::complete_stream` preserving `PROVIDER_LOCAL_RIG`, `ProviderChain` `impl TriageModelClient` streaming failover) + tests GREEN (47/47 PASS)
- [x] **Task 1:** Workspace `tokenizers 0.23.2` (`HfTokenizerCounter` bounded `32 MiB` + `HeuristicTokenCounter`), static KV-cache `system_prompt()`, transient `render_messages()` `<session_digest>`/`<turn_guidance>`, `RESERVED_UPPERCASE_TAGS` (`USER_MESSAGE`, `THINK`), `Interview` tool advertisement + execution-time `ToolNotAllowed` guard + `TriageConfig` bounds + tests GREEN (36/36 PASS, 1× `tokenizers 0.23.2`, 0 `openssl-sys`)
- [x] **Task 2:** `HybridStructuredRouter` (full-message `HeuristicRouter` pre-filter, `2_000`-char bounded scrubbed input, stage gating, monotonic refusal, `Confirmation::No` guard, non-destructive slot merge, `#[serde(default)]` + `deny_unknown_fields`, graceful fallback) wired via `ApiState::with_router` + tests GREEN (35/35 PASS)
- [x] **Task 3:** Testable `ModelEnv` + local-only `ProviderChain` wiring + eager `HfTokenizerCounter` load in `api/mod.rs` + OTel parent `Context` & child spans (`triage.router`, `retrieval.hybrid`, `llm.completion` w/ exact-match numeric `gen_ai.usage.*` allowlist & visible `llm.ttft_ms`) + tests GREEN (all 6 workspace crates PASS)

## Final Review & Ship Gates
- [x] Whole-branch fresh-context adversarial review (`code-reviewer` `0adcf6be` → `3af2696` → `195f9609` → `abe40e8` → fresh-context re-audit `0e816610` `APPROVED`)
- [x] Full `lightvela-vm` `bash ./init.sh` PASS (`fmt`, `clippy -D warnings`, workspace tests incl. live PG & `sse_test` 34/34, `zero_db_policy`, `cargo llvm-cov` **81.11% lines** [`21,277` total / `4,019` missed], `gitleaks` 0 leaks / 143 commits, `0 openssl-sys`, `CONSTRAINTS.md 0 diff`)
- [x] Update `feature_list.json`, `progress.md`, `session-handoff.md`; merge `feat/u1-runtime-intelligence` → `main`; push & verify GitHub Actions CI 4/4 `success`; sync `lightvela-vm`
