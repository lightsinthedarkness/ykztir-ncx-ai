# Phase 4B — Final Acceptance Report: Dataset & Knowledge Quality (`P1-11`, `P1-12`, `A7`)

> **Document Role Note:** This document is the Owner-requested final acceptance report for Phase 4B and fulfils the `F4.6` "`docs/audit/PHASE-4B-DATASET-KNOWLEDGE-REPORT.md`" deliverable slot in [tasks/plan-F4-dataset-knowledge-quality.md](../../tasks/plan-F4-dataset-knowledge-quality.md).

- **Date:** `2026-12-18` (Asia/Jakarta)
- **Feature ID:** `F4-dataset-knowledge-quality`
- **Repository / Base Commit:** `C:\Users\Administrator\LLM` · branch `main` @ `c6efc0f412be6708b130601cacb6fe1b982de010`
- **Status:** **Phase 4B `F4.1`–`F4.5` implemented, verified, and audited; `F4.6` documentation & state close-out complete. Uncommitted in the working tree — awaiting Owner review and commit/push approval. No commit, push, or deploy has been made.**
- **Authoritative References:** [PHASE-4A-DATASET-KNOWLEDGE-AUDIT.md](PHASE-4A-DATASET-KNOWLEDGE-AUDIT.md), [SPEC-F4-dataset-knowledge-quality.md](../../spec/SPEC-F4-dataset-knowledge-quality.md), [plan-F4-dataset-knowledge-quality.md](../../tasks/plan-F4-dataset-knowledge-quality.md), [todo-F4-dataset-knowledge-quality.md](../../tasks/todo-F4-dataset-knowledge-quality.md)

---

## 1. Executive Summary & Scope

Phase 4B closes `P1-11` (narrow 4-fixture evaluation corpus, doc-level retrieval metric, and 100% training/eval overlap), `P1-12` (archive/version-unaware admin asset queue and T10 curation reconciliation), and `A7` (`list_ids_by_sha256()` missing `sop_documents` filter + TOCTOU review/reindex race) across slices `F4.1` through `F4.5`, followed by `F4.6` final fresh-context review and close-out:

- **Invariants Preserved:**
  - **0** new PostgreSQL schema migrations (`migrations/` untouched).
  - **0** new Cargo or pnpm dependencies (`Cargo.toml`, `Cargo.lock`, `package.json`, `pnpm-lock.yaml` untouched).
  - **0** changes to `CONSTRAINTS.md`, `evals/fixtures/sop/*`, or the 90-case F5 golden dataset & `release_manifest.json` (all 3 F5 SHA-256 digests verified byte-identical throughout).
  - **0** Owner curation decisions taken (`docs/runbooks/UAT-SIGNOFF-CHECKLIST.md` lines `42–43` remain `[ ]`, Section 6 lines `81–87` remain 100% empty).
  - **0** direct Oracle 12c / Siebel 16 DB or SSH dependencies (`ADR-002`, `zero_db_policy` `3/3`, `100x` `2/2 holds`).
  - **0** CRLF bytes across all Phase 4B files.
- **Pre-Close-Out Working Tree State (vs `c6efc0f`):** `34` modified/added + `13` untracked = `49` concrete files (including the 4 Phase-4A docs), plus the 5 Phase 4B `F4.6` close-out files (`docs/audit/PHASE-4B-FINAL-ACCEPTANCE.md`, `tasks/todo-F4-dataset-knowledge-quality.md`, `progress.md`, `feature_list.json`, `session-handoff.md`).
- **Execution Environment:** Rust and Linux Web build/bundle/offline gates ran on `lightvela-vm` against isolated live PostgreSQL `triage_gate` (reset before runs; backups kept); evals, gitleaks, 100x, Vitest, typecheck, lint, and isolated Playwright E2E ran locally.

---

## 2. Per-Slice Implementation & Verifier Receipts (`F4.1`–`F4.6`)

All numbers below are the exact Verifier receipts recorded per slice; workspace Rust test counts are cumulative snapshots.

| Slice | Scope & Key Deliverables | Focused / Slice Tests & Artifacts | Rust VM & Security Gates (`lightvela-vm` + local) | Evals / Python / Web Gates | Audit Verdicts & Fixes Applied |
| :---: | :--- | :--- | :--- | :--- | :--- |
| **`F4.1`** | Closed holdout schema, LF rules (`.gitattributes` +2 LF rules), zero-echo validator (`validate_holdout.mjs`, `281 L`) & 3-data-check isolation (`check_holdout_isolation.mjs`, `280 L`) (`P1-11` / `D1`, `D2`, `D8`) | `holdout_validator.test.mjs` (`351 L`, `11` named tests; **RED 11 fail → GREEN 11 pass**) | `fmt`+`clippy` exit `0`; workspace `679 passed / 0 failed / 0 ignored`; guards `secret_scrubber 7 / input_scrub 4 / asset_review_gate 3 / zero_db_policy 3/3 / jev_redaction 7`; `llvm-cov` exit `0` lines `84.23%` (regions `81.05%`, funcs `76.71%`); `gitleaks` exit `0` (`280` commits, `260.28 MB`, no leaks); `100x` `2/2 holds` | Evals `324/324`; validators OK (`validate_cases` `90`, `validate_domain_pack` `4`, `validate_ci` `4` jobs / `9` pinned / `0` secret refs, `seed_fixtures` `6` files / `6,719 B`) | **Audit B:** `CONDITIONAL` (0 HIGH; MEDIUM `F41-B1` + LOW `F41-B2` fixed). **Audit C:** `APPROVED` (LOW/INFO; `C41-F1` LOW fixed). |
| **`F4.2`** | Frozen synthetic `evidence_catalog.json` (`557 L` / `21,602 B`), 120-case holdout `cases.yaml` (`3,682 L`), `holdout_manifest.json` (`48 L`), JS & Python static code guards (`holdout_isolation.test.mjs` `86 L`, `test_holdout_isolation.py` `188 L`), `.github/workflows/ci.yml` (`+4` lines) (`P1-11` / `D1`–`D3`) | `validate_holdout.mjs` → `case_count=120`; `check_holdout_isolation.mjs` → `overlap=0`; distribution: category `60/20/20/20`, segments `30` each, OP subtypes `12×5`, AMB `7/5/4/4`, NOA `8/6/6`, LH `8/6/6`, `16` domain families, `60` sections, `100` evidence-bearing, `8` legacy (all OP, `<= 20%`) | `fmt`+`clippy` exit `0`; workspace `679 passed / 0 failed / 0 ignored`; guards `7/4/3/7` + `zero_db 3/3`; `llvm-cov` `84.23%` lines | Evals `327/327` (`holdout_isolation.test.mjs` `3` tests); `pytest` guard `2/2` (`test_holdout_isolation.py`) | **Audit B:** `CONDITIONAL` (0 HIGH; MEDIUM `F42-B1` + LOW `F42-B2`/`F42-B3` fixed). **Audit C:** `CONDITIONAL` (MEDIUM `C42-F1` + LOW `C42-F4` fixed). |
| **`F4.3`** | Additive non-blocking granular retrieval metrics (`granular_metrics.mjs` `149 L`), `must_have_zero_citations` in `triage_asserts.mjs`, per-suite path/`PROMPTFOO_CONFIG_DIR`/regrade-digest isolation in `run_eval.mjs` & `check_thresholds.mjs`, `evals/README.md`, `N6` fixture migration (`run_eval.test.mjs:172–199`); `7` tracked files (`+383/−67`) (`P1-11` / `D3`, `D4`) | `granular_metrics.test.mjs` (`378 L`, `12` tests; **RED 13 → GREEN 12/12**); `run_eval.mjs --mock` `90` cases `0` failed; `--suite holdout --mock` `120` cases `0` failed under `evals/results/holdout/` (`release_pass=false`, `evaluation_kind=mock/diagnostic`, `release_eligible=false`); `check_thresholds.mjs --suite holdout` → `OK DIAGNOSTIC holdout cases=120 release_pass=false` | `fmt`+`clippy` exit `0`; workspace `679 passed / 0 failed / 0 ignored`; guards `7/4/3/3/7`; `llvm-cov` `84.24%` lines (regions `81.05%`, funcs `76.73%`) | Evals `340/340` | **Audit B:** `APPROVED` (0 HIGH / 0 MEDIUM, 3 LOW optional). **Audit C:** `APPROVED` (LOW/INFO only). |
| **`F4.4`** | Archive/active-version asset queue, single `REPEATABLE READ READ ONLY` `list_with_count`, `sop_documents FOR UPDATE → sop_assets FOR UPDATE` SHA-review race lock, immutable `ApprovalReceipt` & stale reindex suppression, Admin API & 7-file Web UI (`assets.rs`, `models.rs`, `admin.rs`, `state.rs`, `mcp/mod.rs`, `mcp/tools/kanban.rs`, 10 test files + `tests/support/asset_review.rs` + 7 web files) (`P1-12`, `A7` / `D5`, `D6`) | Implemented by fallback worker (Codex usage limit; Hermes/River) + `fix1` clippy (`from_ref`), `fix2` e2e `scrollIntoView`, `fix3` (`9` files `+264/−91`: `C44-F1` `caption_indexed`/`caption_indexed_count`/`caption_suppressed` + UI notice, `C44-F2` `explicit_ids` `400` on `doc_id`/scope flags, `C44-F3` `AppliedRejected{reviewed_at}`, `B44-4`) | After `fix3`: VM `fmt`+`clippy` exit `0`; workspace **`698 passed / 0 failed / 0 ignored`** (live PG after DB reset); guards `7/4/3/3/7`; `llvm-cov` exit `0` **lines `84.57%`** (regions `81.32%`, funcs `76.85%`, `0` failed); `gitleaks` `0`; `100x` `2/2` | Evals `340/340`; Web `typecheck` `0`, `lint` `0`, Vitest **`335/335`** (stmts `96.66%` / branch `90.08%` / funcs `97.56%` / lines `96.66%`); VM Web `build` exit `0`, `check:bundle` OK largest **`389,835 B`** (`< 500,000 B`, `13` files), `check:offline` OK (`19` files); Playwright isolated `admin_assets_queue_desktop_mobile_390px_and_axe_a11y` PASS (`3.8 s`, axe WCAG 2.2 AA `0` serious/critical at `1280px` & `390px`, `0` horizontal overflow) | **Audit B:** `CONDITIONAL` (0 HIGH; `B44-1` `llvm-cov` receipt satisfied at `84.57%`; LOW `B44-2..5`). **Audit C:** `CONDITIONAL` (0 HIGH; `F1`/`F2` MEDIUM fixed in `fix3`; LOW `F3`/`F4`/`F5`). |
| **`F4.5`** | T10 runbook reconciliation (`T10-CURATION-BRIEF.md` 31-line diff; `UAT-SIGNOFF-CHECKLIST.md` only line `41` changed, lines `42–43` `[ ]` & Section 6 `81–87` empty), `reconcile-t10-assets.sql` (`3,578 B`), `reconcile-t10-assets.sh` (`5,806 B`, `127 L`), `postgres_live_test.rs` `+3` `pg_t10_*` tests (`t10_reconcile`); `5` files (`+478/−15`) (`P1-12` / `D7`, `N2`) | VM staging `N2`: both files staged to `~/ykztir-ncx-ai/infra/scripts/`, `chmod +x`, SHA-256 local==remote verified; `bash` + `psql 16.16` present; `bash -n` exit `0` local+remote; focused `pg_t10_` **`3/3` pass** | After `fix1`: VM `fmt`+`clippy` exit `0`; workspace **`701 passed / 0 failed / 0 ignored`**; guards `7/4/3/3/7`; `llvm-cov` exit `0` **lines `84.57%`** (regions `81.32%`, funcs `76.85%`, `0` failed — run before `fix1`, production code unchanged by `fix1`); `gitleaks` `0`; `100x` `2/2` | Evals `340/340`; validators OK; `pytest` guard `2/2` | **Audit B:** `CONDITIONAL` (0 HIGH; `B45-1` MEDIUM fixed, `B45-4` `llvm-cov` satisfied). **Audit C:** `CONDITIONAL` (0 HIGH; `M1`/`M2` MEDIUM fixed by `fix1`: whole-stream SQL scanner, E-string reject, deny-list, single temp copy, pinned default SQL digest; `M3` evidence recording = this close-out). |
| **`F4.6`** | Final fresh-context code review (`Audit A Final`) & documentation/state close-out (`PHASE-4B-FINAL-ACCEPTANCE.md`, `todo-F4`, `progress.md`, `feature_list.json`, `session-handoff.md`) | `46/46` named `SPEC-F4 §6` regression tests verified 1:1; `49/49` pre-close-out files verified `0` CRLF; local read-only verification commands all exit `0` | Independent read-only checks: `gitleaks` (`280` commits, no leaks), `100x` `2/2 holds`, `bash -n` + `/tmp` SQL-scanner probes exit `0` | Independent read-only checks: `validate_holdout` `120`, `check_holdout_isolation` `0`, `validate_cases` `90`, `validate_ci` OK, `49/49` focused eval tests, `2/2` pytest holdout guard | **Audit A Final** (`phase-4b-final-audit-a-ctx_feaefef08a6c.md`, Antigravity `gemini-4-neon` high — Codex weekly limit fallback): **`APPROVED`** (0 CRITICAL, 0 HIGH, 0 MEDIUM, 5 LOW non-blocking, 1 INFO). |

---

## 3. Cryptographic Integrity Digests (Verified Exact)

### 3.1 F5 Golden Dataset Preservation (`D3` — Unchanged Throughout Phase 4B)
- `evals/golden_dataset/cases.yaml` (`90` cases intact): `12d19241bf6dae1e8f2820cc25dc5800564168fadca14f3c757feb5e68430add`
- `case_ids_sha256`: `f769270bd223977c102b81568d8d91958c92f0fa3a99ff631e8c0dae2da68066`
- `evals/golden_dataset/release_manifest.json`: `39e215fd46704aac0757c2cc1a34dfdc457ee6c7f16ba8f3abe0fd73c3072ad7`

### 3.2 Holdout Manifest Digests (`F4.2` — Post-Fix)
- `evals/holdout_dataset/cases.yaml` (`cases_sha256`): `c84df8dd2dda5333dd189d3e4b382fe3f55dd6b612a69bdc983607c5a6b68ab3`
- `case_ids_sha256`: `9248ab41d8130a101cd2e9963e4a0a2f874ac5daa9e9faa3559da2c3bc83224b`
- `evals/holdout_dataset/evidence_catalog.json` (`evidence_catalog_sha256`): `07c6743d23bfb29b4f968e130285b2d69eb3b515b599ac591cc6d834bd17b4e5`

### 3.3 T10 Reconciliation Scripts (`F4.5` — Local == Remote `lightvela-vm` `N2` Staged)
- `infra/scripts/reconcile-t10-assets.sh` (git mode `100755`): `bb3486bda2f3eb93807241d04673230e618d8b0388a4b423d6e401bef994fde7`
- `infra/scripts/reconcile-t10-assets.sql` (git mode `100644`, matches `PINNED_SQL_SHA256`): `8f6a6745dd4d30ecb47427cb9ecb0aaf9996d2745969101af6cdb18a1adffe6e`

---

## 4. Final Fresh-Context Review Verdict & Non-Blocking Items

- **Report:** `C:\Users\Administrator\.orca-pipeline\reports\phase-4b-final-audit-a-ctx_feaefef08a6c.md`
- **Reviewer:** Antigravity (`gemini-4-neon`, effort high — official fallback after Codex weekly usage limit)
- **Verdict:** **`APPROVED`** — **0 CRITICAL**, **0 HIGH**, **0 MEDIUM**, **5 LOW** (non-blocking), **1 INFO**. All prior Audit B / Audit C blocking and MEDIUM findings (`F41-B1/B2/C41-F1`, `F42-B1/B2/B3/C42-F1/F4`, `B44-1/B44-4/C44-F1/F2/F3`, `B45-1/B45-3/B45-4/C45-M1/M2`) were verified closed in the working tree.

| ID | Severity | Location | Summary (Non-Blocking) |
| :--- | :---: | :--- | :--- |
| **`F4-FINAL-L1`** | LOW | `evals/scripts/check_thresholds.mjs:596-599` | Carried from `F43-B1`: `--suite holdout` checks `entry.failures.length` unconditionally, adding a redundant `metric_validation_failed` beside `deterministic_assertions_failed` on genuine failing live holdout cases (`exit 1` and gating unaffected). |
| **`F4-FINAL-L2`** | LOW | `evals/scripts/lib/granular_metrics.mjs:29-30` | Carried from `F43-B2`: `unique()` uses `hit.chunk_id ?? heading(hit.section_heading)`; empty-string `""` is non-nullish (non-triggering on Rust `CitationHit` which omits absent `chunk_id`). |
| **`F4-FINAL-L3`** | LOW | `evals/README.md:99,151` | Carried from `F43-B3`: duplicate subsection heading `### 3.1` at lines `99` and `151`. |
| **`F4-FINAL-L4`** | LOW | `web/e2e/admin.spec.ts:64` | Carried from `B45-2`: pre-existing live E2E test matches `/ditandai approved/i`; with `F4.4 fix3`, `AssetsReviewPage.tsx:132` renders `disetujui. Caption tidak diindeks pada tinjauan ini.` when `caption_indexed === false` (relevant only on live UAT without a linked Qdrant point). |
| **`F4-FINAL-L5`** | LOW | `crates/triage-engine/src/db/repositories/assets.rs:546-557,668-689` | Carried from `B44-2`, `B44-3`/`C45-L5`, `C44-F6`: standalone `upsert_many` does not pre-lock `sop_documents` (untriggered in production because `register_ingest` runs `promote_in_tx` first); `reindex_if_current` holds PG `FOR UPDATE` locks across the vector-store call (accepted `N5` trade-off for internal admin traffic) and relies on PG default `READ COMMITTED`. |
| **`F4-FINAL-I1`** | INFO | `admin.rs:668-676`, `postgres_live_test.rs:2710-2712`, close-out docs | Documents `F4.4 fix3` `explicit_ids` `400` hardening (below), missing `eprintln!("{SKIP}")` nit in `pg_rejection_returns_persisted_review_timestamp`, and F4.6 close-out evidence sync (satisfied by this close-out). |

---

## 5. Contract Amendments vs Audited `SPEC-F4` (Audit-Driven Hardening)

The following intentional hardenings were introduced during `F4.3`–`F4.5` in response to Phase 4A/4B audits and are strictly safer than the original `SPEC-F4` wording:

1. **`F4.4` (`C44-F2`, `crates/triage-engine/src/api/handlers/admin.rs:668-676`) — Fail-Closed `explicit_ids` Scope Guard:** `SPEC-F4` line `201` described `include_archived` / `include_inactive_versions` as no-ops in `explicit_ids` mode. `F4.4 fix3` tightened `POST /api/v1/admin/assets/bulk-review` in `explicit_ids` mode to return **`400 INVALID_ARGUMENT`** if `doc_id`, `include_archived`, or `include_inactive_versions` is supplied, preventing callers from silently assuming scope filtering occurred.
2. **`F4.4` (`C44-F1` & `C44-F3`, `assets.rs` / `models.rs` / `admin.rs` / `AssetsReviewPage.tsx`) — Caption Publication Observability & DB Rejection Timestamp:** Single and bulk approval responses now expose `caption_indexed`, `caption_indexed_count`, and `caption_suppressed`, with an explicit Web UI notice when caption indexing is suppressed/skipped; rejection outcomes return `ReviewOutcome::AppliedRejected { reviewed_at }` populated from PostgreSQL `RETURNING reviewed_at` instead of caller wall-clock time.
3. **`F4.5` (`C45-M1`, `C45-M2`, `B45-1`, `infra/scripts/reconcile-t10-assets.sh`) — Pinned SQL Digest & Whole-Stream Read-Only Scanner:** The wrapper now copies the SQL script once into a private `mktemp` file, enforces a pinned default `PINNED_SQL_SHA256` (`8f6a6745...`), rejects `E'...'` and backslash escapes in single-quoted string literals, applies a whole-stream `awk` SQL scanner with statement/function allowlists and deny-lists, and rejects `DATABASE_URL`-only invocation without explicit libpq/target verification.
4. **`F4.3` (`N6`, `evals/tests/run_eval.test.mjs:172-199`) — Regrade Test Migration:** Migrated the pre-existing `runFromRaw` test fixture to assert fail-closed rejection when `cases_manifest_sha256` is absent while preserving positive judge/report coverage with the full canonical ID set and exact `cases.yaml` byte digest.

---

## 6. Known Limitations & Pre-Existing Issues (Stated Honestly)

1. **Pre-Existing `training/tests/test_uat_live_eval.py` Failures (`13`):** Running full `pytest training/tests -q` yields **`37 passed, 13 failed`**; all `13` failures are inside `training/tests/test_uat_live_eval.py`, pre-existing on a clean `c6efc0f` worktree (`35 passed, 13 failed` before Phase 4; `37 passed` now = `+2` new Phase 4 holdout isolation tests in `training/tests/test_holdout_isolation.py`). Out of Phase 4 scope.
2. **Windows Host `web` Build `EPERM` Quirk:** `pnpm --dir web run build` on the Windows host fails on an esbuild temporary-file unlink `EPERM` quirk. The build, `check:bundle`, and `check:offline` gates were executed on the exact same sources on `lightvela-vm` (exit `0`, largest chunk `389,835 B` `< 500,000 B`, `13` bundle files, `19` offline files).
3. **Full `pnpm --dir web run e2e` Requires Live UAT Backend (`:8080`):** Running the full Playwright suite locally against a bare preview produces `8 passed / 18 failed` (all `18` failures are pre-existing specs requiring live UAT login/real data at `:8080`). The new F4.4 spec `admin_assets_queue_desktop_mobile_390px_and_axe_a11y` passed in isolation (`3.8 s`) against a local static+auth-mock server (`0` WCAG 2.2 AA `axe-core` serious/critical violations at `1280px` & `390px`, `0` horizontal overflow).
4. **Verbatim `init.ps1` / `init.sh` Split Across Host & VM:** `init.ps1` cannot run verbatim on Windows (no local MSVC linker), and `init.sh` cannot run verbatim on `lightvela-vm` (VM lacks `gitleaks`). The equivalent full `Gate-S` chain was executed across VM + host and recorded above.
5. **Pre-Existing Flaky Hermes Pipeline Test:** `postgres_hermes_synthesizer_evidence_identity_and_midnight_window` can flake on repeated runs against a non-reset database; it passed cleanly after gate-DB reset (baseline flake, not introduced by Phase 4).
6. **Explicit Phase 4 Scope Boundaries Still Open:**
   - The `16-turn` token-compaction consistency probe (`REMEDIATION-ROADMAP.md:48`, `compaction.rs:1`) remains explicitly open for Phase 5 / live UAT.
   - All `120` holdout cases carry `origin: "synthetic"`, `provenance_label: "needs_human_domain_validation"`, `human_validated: false`, and `validated_by: null` pending independent human domain adjudication; mock runs verify harness plumbing only, not live model/retrieval quality.
   - T10 Owner curation (`docs/runbooks/UAT-SIGNOFF-CHECKLIST.md:42–43`) and written Section 6 Sign-Off (`81–87`) remain untouched and reserved for the Owner.

---

## 7. Rollback Notes (`D8`)

- **0 PostgreSQL Schema Migrations & 0 Owner Rollback:** Reverting Phase 4B requires no database downgrade and reverses no Owner curation decisions.
- **Strict Reverse Order:** `F4.6` → `F4.5` → `F4.4` → `F4.3` → `F4.2` → `F4.1`.
  - **`F4.4` Client/Server Coordination:** Revert `web/src/**` and `web/e2e/admin.spec.ts` **before or atomically with** `crates/triage-engine` (`admin.rs`, `models.rs`, `assets.rs`) so the frontend does not send `include_archived`/`include_inactive_versions` to an older backend enforcing `#[serde(deny_unknown_fields)]`.
  - **`F4.2` ↔ `F4.1` CI/Validator Coordination:** Revert `.github/workflows/ci.yml` **before or atomically with** removing `evals/scripts/validate_holdout.mjs` and `evals/scripts/check_holdout_isolation.mjs`.
- **Post-Rollback Verification:** Re-run `validate_cases.mjs`, `validate_ci.mjs`, `CI=1 node --test evals/tests/*.test.mjs`, `cargo test --workspace -- --test-threads=1`, `cargo test -p triage-engine asset_review_gate`, and `pnpm --dir web run typecheck && pnpm --dir web run test:cov`.

---

## 8. Next Step — Owner Approval Required

All Phase 4B slices (`F4.1`–`F4.5`) and `F4.6` close-out artifacts are complete and **uncommitted** in the working tree on `main` (`c6efc0f412be6708b130601cacb6fe1b982de010`).

**Awaiting Owner review and commit/push approval — no commit or push has been made.**
