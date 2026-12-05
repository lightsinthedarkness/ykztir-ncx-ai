# Implementation Plan (v2) — Slice U2: Self-RAG Verifier, OOS Domain-Pack Guard, User Feedback Loop & Episodic Distillation (`F10-u2-self-rag-feedback-memory`)

- **Spec:** [spec/SPEC-u2-self-rag-feedback-memory.md](../spec/SPEC-u2-self-rag-feedback-memory.md) (v2)
- **Branch:** `feat/u2-self-rag-feedback-memory` (branched from `main` @ `a389f92`)
- **Execution Order:** Strictly sequential TDD (RED → GREEN → REFACTOR), 0 skipped gates.

## Task Breakdown

### Task 0 — OOS `domain_pack` vs `sop` Retrieval Admission Guard (`crates/sop-memory-rag`)
- **Files:**
  - `crates/sop-memory-rag/src/models.rs` (`min_domain_pack_dense_cosine = 0.68`, `min_domain_pack_lexical_floor_cosine = 0.60`, `#[serde(default)]`, `validate()`, `Debug`)
  - `crates/sop-memory-rag/src/engine.rs` (exhaustive `match c.payload.source_type` splitting `SourceType::Sop` vs `SourceType::DomainPack`)
  - `crates/sop-memory-rag/tests/validation_test.rs` & `crates/sop-memory-rag/tests/retrieval_gate_test.rs`
- **Verify:** `cargo test -p sop-memory-rag` + `cargo clippy -p sop-memory-rag --all-targets -- -D warnings`.

### Task 1 — Self-RAG Grounding Verifier Critic (`crates/triage-engine`)
- **Files:**
  - `crates/triage-engine/src/config.rs` (`self_rag_verifier_enabled`, `verifier_timeout_ms` `1_000..=30_000`, `Debug`)
  - `crates/triage-engine/src/audit/mod.rs` (`AuditEventKind::GroundingVerified`)
  - `crates/triage-engine/src/telemetry.rs` (`verifier_span_attributes`)
  - `crates/triage-engine/src/agent/verifier.rs` (new: `GroundingVerifier`, `LlmGroundingVerifier`, `VerifierJudgment` w/ required `grounded: bool` + `deny_unknown_fields`, `claims_direct_execution` deterministic monotonic guard, remaining turn-budget clamping, `VerificationRequest` w/ `chunks`, `confirmed_analysis_excerpt`, `citations`, bounded 1-pass verify + max 1 repair + fail-closed Zero-DB advisory fallback + graceful fallback)
  - `crates/triage-engine/src/agent/mod.rs`, `src/lib.rs`, `src/api/state.rs`, `src/api/mod.rs`, `src/api/handlers/sessions.rs` (triggers on `ANALYZE -> CONFIRM` with `prompt_chunks` AND `CONFIRM -> VERDICT` with `confirmed_analysis_excerpt` + `citations`; buffered `sink = None`; single post-commit SSE emission + optional `GROUNDING_UNVERIFIED` notice + `triage.verifier` child span)
  - `crates/triage-engine/tests/verifier_test.rs` (new) + `tests/config_test.rs` + `tests/telemetry_redaction_test.rs`
- **Verify:** `cargo test -p triage-engine --test verifier_test --test config_test --test telemetry_redaction_test --test sse_test`.

### Task 2 — User Feedback (`👍/👎` + Scrubbed Note) Backend & OpenDesign `web/` UI
- **Backend Files:**
  - `crates/triage-engine/migrations/0010_triage_feedback.sql` (LF, incl. `CHECK (rating = 'unhelpful' OR reason_code IS NULL)`)
  - `crates/triage-engine/src/audit/mod.rs` (`AuditEventKind::FeedbackSubmitted`)
  - `crates/triage-engine/src/db/repositories/feedback.rs` (new: `FeedbackRating`, `FeedbackReasonCode`, `FeedbackRecord`, `UpsertFeedback` preserving `feedback_id`/`created_at`, `FeedbackAdminFilter`, `FeedbackPage`, `FeedbackRepository`, `InMemoryFeedbackRepository`, `SqlxFeedbackRepository`)
  - `crates/triage-engine/src/db/repositories/mod.rs`, `src/db/mod.rs`, `src/lib.rs`
  - `crates/triage-engine/src/api/handlers/feedback.rs` (new: `submit_session_feedback` w/ `String`+`parse_str` → `400 INVALID_ARGUMENT`, `turn_index >= 0`, raw note `<= 500` check before scrub+clamp, `list_session_feedback`, `list_admin_feedback` w/ `Option<String>` query params)
  - `crates/triage-engine/src/api/handlers/mod.rs`, `src/api/router.rs`, `src/api/state.rs`, `src/api/mod.rs`
  - `crates/triage-engine/tests/feedback_api_test.rs` (new) + `crates/triage-engine/tests/postgres_live_test.rs`
- **Frontend Files (`web/`):**
  - `web/src/lib/api/wire.ts`, `web/src/lib/api/types.ts`, `web/src/lib/api/client.ts`, `web/src/lib/api/client.test.ts`
  - `web/src/features/triage/useTriageSession.ts` (reconcile `event.turn_index` in `onStage`, `persisted` flag on streamed turns, non-fatal `listSessionFeedback`, `submitFeedback`)
  - `web/src/features/triage/FeedbackControls.tsx` + `FeedbackControls.test.tsx` (new: WCAG 2.2 AA `aria-pressed` buttons, compact `unhelpful` reason/note form, zero inline styles)
  - `web/src/features/triage/MessageList.tsx` (`GROUNDING_UNVERIFIED` notice label, `message.role === "assistant" && message.persisted !== false` guard), `triage.module.css`, `TriageWorkspacePage.tsx`, `TriageWorkspacePage.test.tsx` (incl. live-streamed turn feedback submission without reload + partial turn hidden guard)
- **Verify:** Rust `feedback_api_test` + `postgres_live_test` on `lightvela-vm`; local `web/` 6/6 gates (`typecheck`, `lint`, `test:cov >= 80%` per-file, `build`, `check:bundle <= 500 KB`, `check:offline`).

### Task 3 — Automatic Scrubbed Episodic Distillation of Confirmed `VERDICT` into F7 (`incident_summary`)
- **Files:**
  - `crates/triage-engine/src/memory/service.rs` (`IncidentSummarySyncInput`, `sync_incident_summary`: scrubbed `summary`, strictly templated injection-free `TemporalEdge.fact`, `cited_docs <= 5`, `error_codes <= 8`, total edges `<= 32`, `invalidate_active_doc_id: None`, `outcome.inserted`)
  - `crates/triage-engine/src/memory/mod.rs`, `src/lib.rs`
  - `crates/triage-engine/src/api/handlers/sessions.rs` (non-fatal post-commit call strictly gated on `previous_stage == TriageStage::Confirm && stage == TriageStage::Verdict && decision.refusal.is_none()`)
  - `crates/triage-engine/tests/memory_api_test.rs` + `crates/triage-engine/tests/sse_test.rs`
- **Verify:** `memory_api_test`, `sse_test`, full workspace tests on `lightvela-vm`.

### Final Review & Ship Gates
1. Whole-branch fresh-context adversarial review (`code-reviewer`) across Rust + `web/` → fix any Required/Critical via TDD → fresh-context re-audit **`APPROVED`**.
2. Rebuild `web/dist` + pass all 6 `web/` gates + run full `lightvela-vm` `bash ./init.sh` (`fmt`, `clippy -D warnings`, workspace tests incl. live PG & `portal_dist_e2e_test`, `zero_db_policy`, `cargo llvm-cov >= 80%`, `gitleaks 0 leaks`, `0 openssl-sys`, `CONSTRAINTS.md 0 diff`).
3. Update `tasks/todo-u2-self-rag-feedback-memory.md`, `feature_list.json`, `progress.md`, `session-handoff.md`; merge `feat/u2-self-rag-feedback-memory` → `main`; push & verify GitHub Actions CI **4/4 `success`**; sync `lightvela-vm`.
