# Todo — Slice U3: Evidence-Driven Hermes Synthesis, Durable PG Job Queue, `moka` Caching & Local `ocrs` OCR Fallback (`F11-u3-hermes-synthesis-durable-cache-ocr`)

- **Spec:** [spec/SPEC-u3-hermes-synthesis-durable-cache-ocr.md](../spec/SPEC-u3-hermes-synthesis-durable-cache-ocr.md)
- **Plan:** [tasks/plan-u3-hermes-synthesis-durable-cache-ocr.md](plan-u3-hermes-synthesis-durable-cache-ocr.md)

## Gate G1 — Design Audit
- [x] Gate G1 v1 adversarial review (`code-reviewer` `987471cb`) → `CHANGES_REQUESTED` (`C1`–`C4`, `R1`–`R6`, `M1`–`M4`) → all 14 findings resolved in v2
- [x] Gate G1 v2 fresh-context re-audit (`code-reviewer` `4d7525e6`) → `APPROVED_WITH_MINOR_NOTES` (14/14 resolved, 0 Critical/Required)

## Implementation Checklist (Strict Sequential TDD)
- [x] **Task 0 (`21fc44c`):** Evidence-driven LLM skill synthesis (`LlmSkillSynthesizer` 256 KiB cap + untrusted framing, `validate_synthesized_draft` blocking XML/fence/heading/IPv4+IPv6, `build_proposal_with_synthesizer` pre-validating frontmatter + deterministic fallback) + anonymized `render_regression_case_yaml` draft surfaced in `diff_summary` in `crates/hermes-eval` (`20/20` tests PASS)
- [x] **Task 1 (`0264f95`):** Durable PostgreSQL job queue (`0011_durable_jobs.sql` w/ partial indexes, bounded-retry `enqueue`, CTE `FOR UPDATE SKIP LOCKED` lease reclaim/dead-letter, `expected_attempt`-fenced `complete`/`fail`, backoff retries, atomic `requeue_dead_letter` w/ field reset & `23505 -> 409`, Admin `/api/v1/admin/jobs` + `/requeue`, `TriageErrorCode::JobNotFound` + `error_mapping_test.rs` `[40]` + `wire.ts` & `wire-literals.test.ts` `39 -> 40` sync, wired into `triage-automation` & `hermes-eval-daemon`)
- [x] **Task 2 (`1311bcf`):** `moka 0.12` concurrent in-process cache (`CachedDenseEmbedder` `sop_core::sha256_text`-keyed + `sync_stats().await` in `sop-memory-rag` & generic `hybrid_retriever` in `api/mod.rs` + tamper-proof SHA-256-keyed `SkillLoader` cache w/ `Arc<AtomicU64>` + miss-only scrub in `triage-engine`)
- [x] **Task 3 (`df1895d`):** Optional pure-Rust local `ocrs 0.14` + `rten 0.28` OCR fallback (`OcrConfig` w/ `max_model_bytes`, `OcrEngineProvider`, `OcrsLocalEngine` w/ `8_192`px limits & open-once `rten::Model::load`, `OcrFallbackCaptioner` w/ `CaptionStatus::Ok` + `reset_circuit_breaker()` delegation + pre-alloc size check, `enum CliCaptioner` CLI flags in `sop-ingestion`, `0 openssl-sys`)

## Final Review & Ship Gates
- [x] Whole-branch fresh-context adversarial review (`code-reviewer` `719c6590`) → fixed all 6 findings (`R1`, `R2`, `M1`–`M4`) in `1b9a136` → fresh-context re-audit (`ac2489ab`) **`APPROVED`**
- [x] 6/6 `web/` gates PASS (`278/278`, `97.18%` lines, `largest=364538B`, 0 external hosts) + full `lightvela-vm` `bash ./init.sh` PASS (`fmt`, `clippy -D warnings`, workspace tests incl. live PG 18.6 `14/14` & `portal_dist_e2e_test`, `cargo test zero_db_policy`, `llvm-cov` **80.67% lines** [`23,898` total / `4,619` missed], `gitleaks` 0 leaks / 159 commits, `0 openssl-sys`, `CONSTRAINTS.md` 0 diff)
- [x] Update `feature_list.json`, `progress.md`, `session-handoff.md`; merge `feat/u3-hermes-synthesis-durable-cache-ocr` → `main`; push & verify GitHub Actions CI 4/4 `success`; sync `lightvela-vm`
