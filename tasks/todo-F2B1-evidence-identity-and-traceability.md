# Task Checklist — Phase 2B.1: Evidence Identity & Traceability (`todo-F2B1-evidence-identity-and-traceability.md`)

- **Feature ID:** `F2B1-evidence-identity-and-traceability`
- **Status:** **CONDITIONAL APPROVAL for Phase 2B–2E (Owner Decision; Round 10 N6 Close-Out, No Cycle 4 — Coordinator-Verified: `fmt` 0, `clippy -D warnings` 0, `cargo test` 646/646, Live PG `triage_gate` 646/646, `zero_db_policy` 3/3, `llvm-cov` 81.37% lines [region 79.11, fn 72.07], `gitleaks` 0, `100x` 2/2, evals 13/13 & 10/10, web Vitest 18/18 / `tsc` 0 / Linux `pnpm build` 0 [4.48s]; Closed: `H3`, `H4`, `H6`, `H9`, `M1`, `M2` legacy projection, `M3`, `D6/H5`, `N4/C1`, `N6`; Deferred Backlog in Phase 2F/3)**

---

## Gate 0 — Persiapan & Persetujuan
- [x] Phase 2A.1 remediation (`CR-P2-01`..`CR-P2-05`) selesai & direview fresh-context.
- [x] Spec (`spec/SPEC-F2B1-evidence-identity-and-traceability.md`) selesai.
- [x] Plan (`tasks/plan-F2B1-evidence-identity-and-traceability.md`) selesai.
- [x] Tasks (`tasks/todo-F2B1-evidence-identity-and-traceability.md`) selesai.
- [ ] Unconditional sign-off & Phase 2F/3 backlog closure (Owner decision: **CONDITIONAL APPROVAL for Phase 2B–2E**, no cycle 4; deferred backlog `N1/H1`, `N2/C2`, `N3/C2`, `N5/H8`, `H2`, `H7`, `H10`, Version race, BM25 quantity, `verify_claim_grounding` redesign recorded in `PHASE-2-IMPLEMENTATION-REPORT.md`).

## Task 1 — `sop-core` Evidence Identity & Unicode Scalar Span (TDD)
- [x] RED/GREEN: `crates/sop-core/src/evidence.rs` (`UnicodeScalarSpan` with deserialize bounds check, `visible_slice_and_hash()`, multiset `has_generator_verifier_parity()`, `deny_unknown_fields`, zero-raw-text guard) & `source_span` on `SopChunk` (coordinator-verified: workspace & live PG `646` passed, `llvm-cov` `81.37%` lines).

## Task 2 — `sop-memory-rag` Backward-Compatible Qdrant Payload (TDD)
- [ ] RED/GREEN: Optional `source_span` on `ChunkPayload` & `RetrievedChunk`, backward-compatible deserialization, `H9` strict-code conflict gate (CLOSED), `M3` tie-break & embedder cache (CLOSED); `H10` (`store.rs:364,696` / `admin.rs:462-476,638`) & BM25 quantity (`engine.rs:355-398`) deferred to Phase 2F/3.

## Task 3 — `triage-engine` 6-Stage Trail & `CitationHit` Backward Compatibility (TDD)
- [ ] RED/GREEN: `H3`, `H4`, `H6`, `M1`, `M2` (legacy projection), `D6/H5`, `N4/C1` CLOSED & coordinator-verified (`646` passed); `N1/H1`, `N2/C2`, `N3/C2`, `H2`, Version race (`memory/service.rs:725,916` vs `repo_postgres.rs:82,165`), and `verify_claim_grounding` typed span-bound redesign deferred to Phase 2F/3.

## Task 4 — `hermes-eval`, `evals/`, & `web/` Compatibility Verification (TDD)
- [ ] RED/GREEN: `judge_provider.mjs` (`13/13`), `uat-live-eval.py` (`10/10`), `sse.ts` (`18/18` Vitest, `tsc` `0`, Linux `pnpm build` `4.48s`); `N5/H8` (replayed/contradictory `turn_index`) & `H7` (`hermes-eval/src/source/postgres.rs:22,32,357-379`) deferred to Phase 2F/3.
- [x] Live-PG `PostgresTraceSource` & full coverage verification (coordinator-verified: isolated `triage_gate` db, migrations by test, exit `0` · `646` passed, `0` failed; `cargo llvm-cov` exit `0` · lines `81.37%` [region `79.11`, fn `72.07`]; Linux `pnpm build` exit `0` [`4.48s`]).

## Task 5 — Full Verification & Close-Out
- [x] `cargo fmt --all -- --check` & `cargo clippy --workspace --all-targets -- -D warnings` (coordinator-verified: exit `0`)
- [x] `cargo test --workspace -- --test-threads=1` & `cargo test zero_db_policy` (coordinator-verified: exit `0` · `69 suites · 646 passed, 0 failed, 0 ignored`; `zero_db_policy` exit `0` · `3/3`)
- [x] `cargo llvm-cov --workspace --fail-under-lines 80` & live PostgreSQL `triage_gate` (coordinator-verified: live PG exit `0` · `646` passed, `0` failed; `llvm-cov` exit `0` · lines `81.37%` [region `79.11`, fn `72.07`]; `gitleaks` exit `0` · no leaks; `100x verify status` exit `0` · both invariants holds; evals `13/13` & `10/10`; web Vitest `18/18` / `tsc --noEmit` `0` / Linux `pnpm build` exit `0` [`4.48s`])
- [ ] Phase 2F/3 deferred backlog closure & full unconditional sign-off (Owner decision: **CONDITIONAL APPROVAL for Phase 2B–2E**, `N6` documentation close-out complete)
