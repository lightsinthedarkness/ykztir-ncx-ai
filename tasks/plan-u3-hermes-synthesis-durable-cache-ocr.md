# Implementation Plan — Slice U3: Evidence-Driven Hermes Synthesis, Durable PG Job Queue, `moka` Caching & Local `ocrs` OCR Fallback (`F11-u3-hermes-synthesis-durable-cache-ocr`)

- **Spec:** [spec/SPEC-u3-hermes-synthesis-durable-cache-ocr.md](../spec/SPEC-u3-hermes-synthesis-durable-cache-ocr.md) (v2)
- **Branch:** `feat/u3-hermes-synthesis-durable-cache-ocr` (branched from `main` @ `da8e5f7`, CI run `47557072633` 4/4 `success`)
- **Execution Order:** Strictly sequential TDD (RED → GREEN → REFACTOR), 0 skipped gates.

## Task Breakdown

### Task 0 — Evidence-Driven LLM Skill Synthesis & Regression Case Draft (`crates/hermes-eval`)
- **Files:**
  - `crates/hermes-eval/src/proposal/synthesizer.rs` (new: `MAX_SYNTHESIS_RESPONSE_BYTES = 256 KiB`, `SkillSynthesisRequest`, `SynthesizedSkillDraft`, `validate_synthesized_draft` blocking `<`/`>`/```` ``` ````/`---`/control chars/leading `#`/IPv4+compressed-IPv6, `SkillProposalSynthesizer`, `LlmSkillSynthesizer` w/ pinned local client + untrusted-evidence framing + `<think>` strip + `Debug` redaction)
  - `crates/hermes-eval/src/proposal/engine.rs` (strengthen `contains_forbidden_ip` for compressed IPv6, add `ProposedSkillChange.{regression_case_yaml, synthesized_by_llm}`, `render_regression_case_yaml` aligned with `evals/golden_dataset/cases.yaml`, `build_proposal_with_synthesizer` pre-validating frontmatter before LLM call + deterministic fallback)
  - `crates/hermes-eval/src/proposal/mod.rs`, `src/pipeline.rs` (`synthesizer: Option<Arc<dyn SkillProposalSynthesizer>>`, append scrubbed regression YAML draft into `diff_summary` `<= 4_000` chars), `src/lib.rs`, `src/bin/hermes-eval-daemon.rs`
  - `crates/hermes-eval/tests/pipeline_e2e_test.rs` + unit tests in `synthesizer.rs` & `engine.rs`
- **Verify:** `cargo test -p hermes-eval` + `cargo clippy -p hermes-eval --all-targets -- -D warnings`.

### Task 1 — Durable PostgreSQL Job Queue (`0011_durable_jobs.sql`, `crates/triage-engine` + daemons + `web/` wire sync)
- **Files:**
  - `crates/triage-engine/migrations/0011_durable_jobs.sql` (LF; `durable_jobs` table + partial indexes `idx_durable_jobs_active_idempotency`, `idx_durable_jobs_queued_claim`, `idx_durable_jobs_running_lease`, `idx_durable_jobs_admin_page`)
  - `crates/triage-engine/src/error.rs` (`TriageErrorCode::JobNotFound` → `404`, `[TriageErrorCode; 40]`), `crates/triage-engine/src/audit/mod.rs` (`AuditEventKind::DurableJobRequeued`), `web/src/lib/api/wire.ts` (add `"JOB_NOT_FOUND"` → 40 error codes), `web/src/lib/api/wire-literals.test.ts` (`39 -> 40` + `"JOB_NOT_FOUND"` assertion)
  - `crates/triage-engine/src/jobs/{mod.rs, repo_memory.rs, repo_postgres.rs}` (new: `DurableJobKind`, `DurableJobStatus`, `MAX_JOBS_PER_CYCLE = 32`, `retry_backoff_secs`, `DurableJobRepository`, `InMemoryDurableJobRepository`, `SqlxDurableJobRepository` w/ bounded-retry idempotent `enqueue`, CTE `FOR UPDATE SKIP LOCKED` expired-lease dead-lettering + `claim_next`, `expected_attempt`-fenced `complete`/`fail`, 2-tuple `PageCursor` admin list, atomic `requeue_dead_letter` resetting all run fields and mapping `idx_durable_jobs_active_idempotency` `23505` → `409 REVIEW_CONFLICT`)
  - `crates/triage-engine/src/api/handlers/jobs.rs` (new: `list_admin_jobs`, `requeue_dead_letter_job` w/ `Path<String>` UUID parse + `DURABLE_JOB_REQUEUED` audit event), `src/api/{handlers/mod.rs, router.rs, state.rs, mod.rs}`, `src/lib.rs`
  - `crates/triage-engine/src/bin/triage-automation.rs` & `crates/hermes-eval/src/bin/hermes-eval-daemon.rs` (enqueue + drain `<= MAX_JOBS_PER_CYCLE` durable jobs w/ validated payload + `--once` error propagation vs daemon retry-continue)
  - `crates/triage-engine/tests/jobs_api_test.rs` (new) + `tests/postgres_live_test.rs` + `tests/error_mapping_test.rs` (`[(TriageErrorCode, u16); 40]`)
- **Verify:** `jobs_api_test`, `error_mapping_test`, `postgres_live_test` (live PG 18.6) on `lightvela-vm`; `web/` `wire-literals.test.ts` + 6/6 gates.

### Task 2 — `moka` Concurrent In-Process Cache (`crates/sop-memory-rag` + `crates/triage-engine`)
- **Files:**
  - `Cargo.toml`, `crates/sop-memory-rag/Cargo.toml`, `crates/triage-engine/Cargo.toml` (`moka = { version = "0.12", default-features = false, features = ["future", "sync"] }`)
  - `crates/sop-memory-rag/src/embedder.rs` (`EmbeddingCacheConfig`, `EmbeddingCacheStats`, `CachedDenseEmbedder<E>` using `sop_core::sha256_text` + `sync_stats().await`) + `src/lib.rs`
  - `crates/triage-engine/src/agent/skills.rs` (tamper-proof `(segment, soul_sha256, skill_sha256)`-keyed `moka::sync::Cache`, `Arc<AtomicU64>` counters preserving `Clone`, `scrub_secrets` on miss only, `cache_stats()`)
  - `crates/triage-engine/src/api/mod.rs` (generalize `hybrid_retriever<E: DenseEmbedder + 'static, R: Reranker + 'static>` & wrap `LocalBgem3Embedder` in `CachedDenseEmbedder` inside `build_retrieval_stack_from`)
  - Unit tests in `sop-memory-rag` & `triage-engine` (`skills.rs`)
- **Verify:** `cargo tree -i openssl-sys` (empty) + `cargo test -p sop-memory-rag -p triage-engine` + Pull UTF-8 `Cargo.lock`.

### Task 3 — Optional Pure-Rust Local `ocrs` OCR Fallback (`crates/sop-ingestion`)
- **Files:**
  - `Cargo.toml`, `crates/sop-ingestion/Cargo.toml` (`ocrs = "0.14"`, `rten = { version = "0.28", default-features = false, features = ["rten_format"] }`)
  - `crates/sop-ingestion/src/ocr.rs` (new: `OcrConfig` validating `max_model_bytes` & `max_ocr_chars`, `OcrEngineProvider`, `OcrsLocalEngine` w/ `image::Limits` alloc + `8_192`px dimension caps, `OcrFallbackCaptioner<V, O>` w/ `Arc<O>`, `CaptionStatus::Ok` check, pre-allocation size guard, and `reset_circuit_breaker()` delegation)
  - `crates/sop-ingestion/src/lib.rs`, `crates/sop-ingestion/src/main.rs` (`--ocr-detection-model`, `--ocr-recognition-model` fail-closed pair + `enum CliCaptioner`)
  - `crates/sop-ingestion/tests/ocr_test.rs` (new)
- **Verify:** `cargo tree -i openssl-sys` (empty) + `cargo test -p sop-ingestion` + Pull UTF-8 `Cargo.lock`.

### Final Review & Ship Gates
1. Whole-branch fresh-context adversarial review (`code-reviewer`) across all 4 crates + `web/src/lib/api/{wire.ts,wire-literals.test.ts}` → fix any findings via TDD → fresh-context re-audit **`APPROVED`**.
2. Run 6/6 `web/` gates + full `lightvela-vm` `bash ./init.sh` (`fmt`, `clippy -D warnings`, full workspace tests incl. live PG & `portal_dist_e2e_test`, `cargo test zero_db_policy`, `cargo llvm-cov >= 80%`, `gitleaks 0 leaks`, `0 openssl-sys`, `CONSTRAINTS.md 0 diff`).
3. Update `tasks/todo-u3-hermes-synthesis-durable-cache-ocr.md`, `feature_list.json`, `progress.md`, `session-handoff.md`; merge `feat/u3-hermes-synthesis-durable-cache-ocr` → `main`; push & verify GitHub Actions CI **4/4 `success`**; sync `lightvela-vm`.
