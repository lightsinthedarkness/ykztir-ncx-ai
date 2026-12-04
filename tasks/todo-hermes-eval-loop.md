# Checklist Eksekusi: `F6-hermes-eval-loop` (Phase 2b, v2)

- **Spec:** [spec/SPEC-hermes-eval-loop.md](../spec/SPEC-hermes-eval-loop.md) (v2)
- **Plan:** [tasks/plan-hermes-eval-loop.md](plan-hermes-eval-loop.md) (v2)
- **Branch:** `feat/hermes-eval-loop`

---

## Gate G1 — Persetujuan Spec, Plan & Todo

- [x] **G1** — Fresh-context adversarial re-audit (`code-reviewer`, `13bdb9a9`) atas `SPEC-hermes-eval-loop.md` v2, `plan-hermes-eval-loop.md` v2, `todo-hermes-eval-loop.md` v2 (11/11 temuan `667f0abd` CLOSED) → **`APPROVED_WITH_MINOR_NOTES`**.
  - Catatan implementasi minor yang wajib diterapkan:
    1. Task 1: tambahkan `SoulIntegrityMismatch` ke 500-class wire sanitization di `ErrorEnvelope::from(&TriageError)` + `wire_envelope_sanitizes_internal_and_config_errors`.
    2. Task 2: `PostgresTraceSource` gunakan `audit_log.event_type = 'STAGE_TRANSITION'` (JSONB `payload` `zero_db_refusal`/`injection_refused`) dan `verdict_kind = 'no_sop_match'`, bukan `event_kind`/`verdict_kind = 'refused'`.
    3. Task 4: `HttpGitPrSink` pin DNS via `.resolve_to_addrs(...)` anti-DNS-rebinding; `LocalBranchPrSink` pakai empty subdir di `TempDir` untuk `core.hooksPath` agar portabel Linux+Windows.
    4. Task 5: validasi `report_sha256` 64-hex & `recall_at_5`/`faithfulness` finite `0.0..=1.0` (`400 INVALID_ARGUMENT`), serta `scrub_secrets` pada `review_note` sebelum simpan/kembali.

---

## Daftar Task Berurutan

- [x] **Task 0** — `soul.md` (immutable) + `skills/{ebis,retail,wibs,general}.md` + `SkillLoader` di `crates/triage-engine`.
  - Acceptance: minimal 3-key frontmatter parser (0 crate YAML); open-once anti-symlink/TOCTOU + exact-bytes SHA-256 (`SOUL_INTEGRITY_MISMATCH`); absolute path + 64-hex validation + `tracing::warn!` tanpa hash; `<immutable_soul>` precedence framing; `scrub_secrets`; backward-compatible saat env kosong.
  - Verify: `cargo test -p triage-engine skills` + `gitleaks`.
- [x] **Task 1** — Migration `0007_hermes_eval.sql` + `HermesRepository` (`InMemory` + `Sqlx` w/ `SELECT ... FOR UPDATE`) + 5 `TriageErrorCode` (+ `error_mapping_test.rs`) + `AuditEventKind::{SkillProposalBenchmarked, SkillProposalReviewed}`.
  - Acceptance: `eval_findings.evaluator_version` hadir + `UNIQUE (session_id, evaluator_version)`; DB CHECK menolak `soul.md` & menolak `pending_approval`/`approved` tanpa `benchmark_passed = TRUE`; composite cursor indexes; `postgres_live_test` PASS.
  - Verify: `cargo test -p triage-engine` (incl. `TRIAGE_TEST_DATABASE_URL`).
- [x] **Task 2** — Scaffold `crates/hermes-eval` + `build_pinned_local_client` + `HermesConfig` + `TraceSampler` + `PostgresTraceSource` & `LangfuseTraceSource`.
  - Acceptance: 100% fail + 10–20% pass deterministik (`1000..=2000` bps); dedup; derivasi sinyal Postgres terdokumentasi & teruji; `build_pinned_local_client` (loopback/RFC1918/ULA only, blokir publik/IMDS/link-local) + cap 2 MiB; `zero_db_policy` mencakup `crates/hermes-eval` & `0 openssl-sys`.
  - Verify: `cargo test -p hermes-eval` + `cargo test zero_db_policy`.
- [x] **Task 3** — Dual-Mode `TraceEvaluator` (`LocalJudgeEvaluator` + `JevClient::score` Exception E1 di `crates/triage-engine/src/jev/score.rs`).
  - Acceptance: E1 `Score` 100% di dalam `crates/triage-engine/src/jev/**` (0 diff `CONSTRAINTS.md`), test redaksi di `tests/jev_redaction_test.rs`; `LocalJudgeEvaluator` pakai `build_pinned_local_client` + cap 256 KiB + `<think>` stripping + fail-closed `None`; wajib fallback offline (`judge_fallback = true`).
  - Verify: `cargo test -p triage-engine jev_redaction` + `cargo test -p hermes-eval evaluator`.
- [x] **Task 4** — `SkillProposalEngine` + IP/Advisory Guard + Isolated Worktree `LocalBranchPrSink` & `HttpGitPrSink`.
  - Acceptance: exact ASCII allowlist + reject `soul.md`/`SOUL.MD`/`CONSTRAINTS.md`/`\`/`..`/ADS (`PROPOSAL_TARGET_FORBIDDEN`); detektor IPv4/IPv6 + advisory disclaimer eksplisit; real temp `git` repo test (`git worktree add -b` di `TempDir`, `-c core.hooksPath=/dev/null`, `GIT_TERMINAL_PROMPT=0`, RAII `worktree remove --force`, `main` 0 perubahan); `HttpGitPrSink` HTTPS-only non-loopback + cap 256 KiB + 0 auto-merge.
  - Verify: `cargo test -p hermes-eval proposal`.
- [x] **Task 5** — Admin REST API di `triage-engine` (`GET /eval-runs`, `GET /skill-proposals`, `POST /skill-proposals/{id}/benchmark`, `POST /skill-proposals/{id}/review`).
  - Acceptance: `RequireAdmin` (`403 FORBIDDEN` + `AUTHZ_DENIED` audit untuk `user_kantor`); `PageCursor` keyset; `SELECT ... FOR UPDATE` anti-TOCTOU; `409 PROPOSAL_BENCHMARK_REQUIRED`; `409 PROPOSAL_REVIEW_CONFLICT`; `404 PROPOSAL_NOT_FOUND`; `rejected` sah dari `pending_benchmark`; `note_present: bool` & `audit_log` hash-chain verify PASS.
  - Verify: `cargo test -p triage-engine hermes_api`.
- [x] **Task 6** — `hermes-eval-daemon` CLI (`--once` exit 0/1, `--interval-secs >= 60`, `SIGTERM`/`SIGINT` graceful shutdown) + E2E Integration Test + Whole-Branch Adversarial Review & Fix (`ec133ca8` → `fcfc16c` → re-audit `5f997c56` `APPROVED`) + Coverage & SQL NULL Fix (`6ab1dfd`, `9012646`) + State Docs & Full Gate.
  - Acceptance: full pipeline E2E PASS (`12/12` unit + `3/3` integration incl. live Postgres `postgres_trace_source_filters_active_sessions_and_detects_refusals`); `bash ./init.sh` (`=== Verification Complete ===`, `llvm-cov` **80.42%** lines); `0 openssl-sys`; `gitleaks` 0 leaks; GitHub Actions CI Run `47340701419` **4/4 PASS**; Whole-Branch Adversarial Review `5f997c56` **`APPROVED`**.

---

## Gate Penuh Sebelum Merge ke `main`

- [x] `cargo fmt --all -- --check` → exit 0 (`9012646`)
- [x] `cargo clippy --workspace --all-targets -- -D warnings` → exit 0 (`0 warnings`, `9012646`)
- [x] `cargo test --workspace -- --test-threads=1` → 0 failed (incl. `postgres_live_test`, `portal_dist_e2e_test`, & live `postgres_trace_source_filters_active_sessions_and_detects_refusals`)
- [x] `cargo test zero_db_policy` → PASS (mencakup `crates/hermes-eval`)
- [x] `cargo llvm-cov --workspace --fail-under-lines 80 -- --test-threads=1` → **80.42% lines** (`17,182` lines, `3,364` missed) ≥ 80%
- [x] `cargo tree -i openssl-sys` → `error: package ID specification openssl-sys did not match any packages`
- [x] `gitleaks detect --source . --redact --no-banner` → 0 leaks (127 commits scanned)
- [x] GitHub Actions CI → **4/4 job PASS** (Run `47340701419`: `secrets` 11s, `evals-schema` 17s, `web` 33s, `rust` 7m59s)
- [x] `CONSTRAINTS.md` → 0 diff vs `main`
