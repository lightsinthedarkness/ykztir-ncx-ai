# Implementation Plan: `F6-hermes-eval-loop` (Phase 2b, v2)

- **Spec:** [spec/SPEC-hermes-eval-loop.md](../spec/SPEC-hermes-eval-loop.md) (v2 — menutup 11/11 temuan Gate G1 `667f0abd`)
- **Branch:** `feat/hermes-eval-loop`
- **Arah Dependensi:** `crates/hermes-eval` → `crates/triage-engine` → `crates/sop-core` (asiklik; `triage-engine` tidak pernah bergantung pada `hermes-eval`).
- **Build Strategy:** Vertical-slice TDD (`RED → GREEN → REFACTOR`), 1 task pada satu waktu, verifikasi + adversarial review sebelum lanjut.

---

## Urutan Task & Ketergantungan

```text
Task 0 (soul.md + skills/*.md + SkillLoader di triage-engine)
   │
   ▼
Task 1 (Migration 0007_hermes_eval.sql + HermesRepository + Error Codes + AuditEventKind)
   │
   ▼
Task 2 (Scaffold crates/hermes-eval + Pinned Local HTTP + Config + TraceSampler + TraceSources)
   │
   ▼
Task 3 (Dual-Mode TraceEvaluator: LocalJudgeEvaluator + JevClient::score di triage-engine/src/jev/)
   │
   ▼
Task 4 (SkillProposalEngine + IP/Advisory Guard + Isolated Worktree LocalBranchPrSink + HttpGitPrSink)
   │
   ▼
Task 5 (Admin REST API di triage-engine: /eval-runs, /skill-proposals, /benchmark, /review)
   │
   ▼
Task 6 (hermes-eval-daemon CLI + E2E Integration Test + Docs & Full Gate)
```

---

## Rincian Tiap Task

### Task 0 — `soul.md`, `skills/*.md`, & `SkillLoader` (`crates/triage-engine`)
- **Artefak:** `soul.md`, `skills/{ebis,retail,wibs,general}.md`, `crates/triage-engine/src/agent/skills.rs` (minimal 3-key frontmatter parser tanpa crate YAML, anti-symlink `symlink_metadata`, open-once `is_file()` + `take(MAX+1)` + exact-bytes SHA-256, `<immutable_soul>` precedence framing), validasi absolute path + 64-hex SHA-256 + `tracing::warn!` di `TriageConfig::validate()`, wiring opsional ke `sessions.rs`.
- **TDD:** SHA-256 mismatch (`SOUL_INTEGRITY_MISMATCH`), symlink/traversal/Windows case-insensitive/ADS rejection, frontmatter segment mismatch, size caps (16 KiB / 32 KiB), scrubbing, backward compatibility saat env tidak diset.

### Task 1 — Migration `0007_hermes_eval.sql`, `HermesRepository`, Error Codes & Audit Events (`crates/triage-engine`)
- **Artefak:** `crates/triage-engine/migrations/0007_hermes_eval.sql` (dengan `evaluator_version` pada `eval_findings`, CHECK constraint DB untuk `target_path`, `status`, `benchmark_passed`, `faithfulness_score`, 64-char SHA-256, `reviewed_by REFERENCES users(user_id)`, composite cursor indexes), `crates/triage-engine/src/db/repositories/hermes.rs` (`HermesRepository` trait + `InMemoryHermesRepository` + `SqlxHermesRepository` memakai `SELECT ... FOR UPDATE` pada `record_benchmark` & `review_proposal`), tambah 5 `TriageErrorCode` ke `error.rs` + `tests/error_mapping_test.rs`, tambah `AuditEventKind::{SkillProposalBenchmarked, SkillProposalReviewed}`.
- **TDD:** unit tests `InMemoryHermesRepository`, update `error_mapping_test.rs`, live `postgres_live_test` (uji CHECK constraint menolak `soul.md` & `approved` tanpa `benchmark_passed`, `UNIQUE (session_id, evaluator_version)`, dan concurrency `FOR UPDATE`).

### Task 2 — Scaffold `crates/hermes-eval`, Pinned Local HTTP, `HermesConfig`, `TraceSampler`, & `TraceSources`
- **Artefak:** Tambah `"crates/hermes-eval"` ke root `Cargo.toml`; tambah `build_pinned_local_client` (DNS pre-resolve, loopback/RFC1918/ULA only, blokir publik/IMDS/link-local/IPv4-mapped IPv6/unspecified, `.resolve_to_addrs(...)`, `.no_proxy()`, `redirect::Policy::none()`) di `triage-engine::http_client` (atau shared helper); `crates/hermes-eval/src/{config.rs,sampler.rs,source/{mod.rs,postgres.rs,langfuse.rs}}`; verifikasi/perluas `zero_db_policy` agar memindai `crates/hermes-eval`.
- **TDD:** determinisme sampler (100% fail, 10–20% pass, tolak luar `[1000..=2000]`), deduplikasi, derivasi `PostgresTraceSource` (`is_error`, `sop_gaps`, `audit_log`, `ambiguous_confirmations`), wiremock `LangfuseTraceSource` (cap 2 MiB, private-IP guard, redacted auth `Debug`), `zero_db_policy` PASS.

### Task 3 — Dual-Mode `TraceEvaluator` (`LocalJudgeEvaluator` + Jev `Score` E1 di `triage-engine/src/jev/score.rs`)
- **Artefak:** `crates/triage-engine/src/jev/score.rs` (`RedactedEvalSummary` `#[serde(deny_unknown_fields)]`, 0 raw SOP/IP/secret, cap 4 KiB, `JevClient::score(...)`) + test di `crates/triage-engine/tests/jev_redaction_test.rs` (patuh ketat `CONSTRAINTS.md:55`); `crates/hermes-eval/src/evaluator/{mod.rs,local_judge.rs,jev_score.rs}` (wrapper tipis atas `JevClient::score` dengan fallback wajib ke `LocalJudgeEvaluator`).
- **TDD:** wiremock `LocalJudgeEvaluator` (`build_pinned_local_client`, cap 256 KiB, `<think>` stripping, malformed JSON → `faithfulness_score: None` fail-closed, scrubbing), `jev_redaction_test` (0 raw SOP/IP/secret di wiremock request), fallback `judge_fallback = true`.

### Task 4 — `SkillProposalEngine` + IP/Advisory Guard + Isolated Worktree `LocalBranchPrSink` & `HttpGitPrSink`
- **Artefak:** `crates/hermes-eval/src/proposal/{mod.rs,engine.rs,git_local.rs,git_http.rs}`.
- **TDD:** clustering `min_cluster_size`, exact ASCII allowlist + reject `soul.md`/`SOUL.MD`/`CONSTRAINTS.md`/`\`/`..`/ADS (`PROPOSAL_TARGET_FORBIDDEN`), explicit IPv4/IPv6 + advisory disclaimer detector, real temporary `git init` repo test untuk `LocalBranchPrSink` (`git worktree add -b` di `TempDir`, `-c core.hooksPath=/dev/null`, `GIT_TERMINAL_PROMPT=0`, `GIT_CONFIG_NOSYSTEM=1`, RAII `worktree remove --force`, branch `hermes/skill-*` tercipta & `main` HEAD tidak berubah 1 byte pun, tolak branch duplikat), wiremock `HttpGitPrSink` (HTTPS-only non-loopback, cap 256 KiB, draft PR only).

### Task 5 — Admin REST API di `triage-engine`
- **Artefak:** `crates/triage-engine/src/api/handlers/hermes.rs`, route wiring di `api/router.rs`: `GET /api/v1/admin/eval-runs`, `GET /api/v1/admin/skill-proposals`, `POST /api/v1/admin/skill-proposals/{id}/benchmark`, `POST /api/v1/admin/skill-proposals/{id}/review`.
- **TDD:** `user_kantor` → HTTP `403` `FORBIDDEN` + `AUTHZ_DENIED` audit; `PageCursor` keyset pagination; `POST /benchmark` (`pending_benchmark → pending_approval`, `409 PROPOSAL_REVIEW_CONFLICT` jika sudah ditinjau); `POST /review` (`409 PROPOSAL_BENCHMARK_REQUIRED`, `409 PROPOSAL_REVIEW_CONFLICT`, `404 PROPOSAL_NOT_FOUND`, `rejected` sah dari `pending_benchmark`, `note_present: bool` di audit log, `audit_log` hash-chain verify PASS).

### Task 6 — `hermes-eval-daemon` CLI, Pipeline Orchestrator, E2E Test & Full Gate
- **Artefak:** `crates/hermes-eval/src/pipeline.rs`, `crates/hermes-eval/src/bin/hermes-eval-daemon.rs` (`--once` exit 0/1 semantics, `--interval-secs >= 60` graceful shutdown), E2E integration test, update `feature_list.json`, `progress.md`, `session-handoff.md`.
- **Full Gate:** `bash ./init.sh` di `lightvela-vm` (`fmt`, `clippy -D warnings`, `cargo test --workspace -- --test-threads=1`, `zero_db_policy`, `llvm-cov >= 80%`, `0 openssl-sys`), `gitleaks` 0 leaks, GitHub Actions CI 4/4 PASS, Whole-Branch Adversarial Review `APPROVED`.
