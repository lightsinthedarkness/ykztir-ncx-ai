# Todo (v2) — Slice U2: Self-RAG Verifier, OOS Domain-Pack Guard, User Feedback Loop & Episodic Distillation (`F10-u2-self-rag-feedback-memory`)

- **Spec:** [spec/SPEC-u2-self-rag-feedback-memory.md](../spec/SPEC-u2-self-rag-feedback-memory.md) (v2)
- **Plan:** [tasks/plan-u2-self-rag-feedback-memory.md](plan-u2-self-rag-feedback-memory.md) (v2)

## Gate G1 — Design Audit
- [x] Initial fresh-context adversarial review (`bbac0c7b` → `CHANGES_REQUESTED`: 2 Critical `C1`–`C2`, 4 Required `R1`–`R4`, 4 Minor `M1`–`M4`)
- [x] Gate G1 v2 re-audit confirming all `C1`–`C2`, `R1`–`R4`, `M1`–`M4` closed (`38cd4417` → `APPROVED_WITH_MINOR_NOTES`)

## Implementation Checklist (Strict Sequential TDD)
- [x] **Task 0:** OOS `domain_pack` vs `sop` retrieval admission guard (`SopMemoryConfig` + exhaustive `match` in `HybridRetriever` + unit/retrieval gate tests, 35/35 PASS)
- [x] **Task 1:** Self-RAG Grounding Verifier Critic (`verifier.rs` w/ required `grounded`, monotonic `claims_direct_execution`, turn-budget clamp, `ANALYZE -> CONFIRM` + `CONFIRM -> VERDICT` triggers, single post-commit SSE emission, `triage.verifier` span, `GroundingVerified` audit + 61/61 PASS)
- [x] **Task 2:** User Feedback (`👍/👎` + scrubbed note) Loop (`0010_triage_feedback.sql` w/ `CHECK`, `FeedbackRepository` InMemory+Sqlx, session/admin REST handlers, `AuditEventKind::FeedbackSubmitted`, `useTriageSession.ts` `turn_index` reconciliation + `FeedbackControls.tsx` + 6/6 `web/` gates 278/278 PASS + `postgres_live_test` 13/13 PASS)
- [x] **Task 3:** Automatic scrubbed episodic distillation on `CONFIRM -> VERDICT` into F7 `temporal_episodes` (`IncidentSummarySyncInput`, `sync_incident_summary` w/ templated edge facts & `<= 32` cap & `invalidate_active_doc_id: None`, non-fatal post-commit wiring in `sessions.rs` + 42/42 PASS)

## Final Review & Ship Gates
- [ ] Whole-branch fresh-context adversarial review (`code-reviewer`, Rust + `web/`) → fix findings via TDD → re-audit `APPROVED`
- [ ] All 6 `web/` gates PASS + full `lightvela-vm` `bash ./init.sh` PASS (`fmt`, `clippy -D warnings`, workspace tests incl. live PG & `portal_dist_e2e_test`, `zero_db_policy`, `llvm-cov >= 80%`, `gitleaks 0 leaks`, `0 openssl-sys`, `CONSTRAINTS.md 0 diff`)
- [ ] Update `feature_list.json`, `progress.md`, `session-handoff.md`; merge `feat/u2-self-rag-feedback-memory` → `main`; push & verify GitHub Actions CI 4/4 `success`; sync `lightvela-vm`
