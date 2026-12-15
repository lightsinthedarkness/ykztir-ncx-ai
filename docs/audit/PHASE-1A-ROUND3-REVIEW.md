# Phase 1A Remediation Round 3 — Laporan Review & Verifikasi (`CR-08`–`CR-13`)

**Tanggal:** 2026-12-14\
**Scope:** F5 Evaluation Reliability (`F5R1`) — penutupan 6 temuan OpenAI Codex Independent Review Round 2 (`CR-08`–`CR-13`) + 7 temuan Fresh-Context Independent Reviewer (`R3-F01`–`R3-F07`).\
**Batas Scope:** Phase 1B (`P0-03` Hermes PostgreSQL) tetap **HOLD** sesuai instruksi Owner.

---

## 1. Executive Summary

Seluruh 6 temuan OpenAI Codex pada Round 2 (`CR-08`–`CR-13`) telah divalidasi secara independen (**6/6 CONFIRMED**), diperbaiki melalui arsitektur kebijakan validasi terpadu (`evals/golden_dataset/release_manifest.json` + `evals/scripts/lib/release_manifest.mjs`), diuji dengan siklus TDD **RED → GREEN**, serta diaudit ulang oleh fresh-context `code-reviewer` yang menemukan 7 celah tambahan (`R3-F01`–`R3-F07`) — **seluruhnya (7/7) telah ditutup** dan ditutupi regression test.

### Status 5-Dimensi (Dipisahkan Secara Eksplisit)

| Status | Nilai | Penjelasan & Bukti Aktual |
| --- | --- | --- |
| **`IMPLEMENTATION COMPLETE`** | **YES** (Lingkup Phase 1A F5 Round 3) | Seluruh perubahan `CR-08`–`CR-13` dan `R3-F01`–`R3-F07` telah diimplementasikan dan diverifikasi terhadap kontrak F5. |
| **`LOCAL TESTS PASSED`** | **YES** (F5 Node Evaluation Suite) | `294/294` test `evals/tests/*.test.mjs` PASS (`0` fail, `0` skipped, mencakup seluruh 283 test sebelumnya + 11 test Round 3), seluruh validator F5 PASS, `cargo fmt --check` PASS, `100x verify status` `2/2 holds`, `gitleaks` `0` findings. |
| **`WORKSPACE VERIFIED`** | **BLOCKED (PARTIAL)** | `cargo clippy --workspace`, `cargo test --workspace`, dan `cargo llvm-cov >= 80%` tidak dapat dijalankan di sandbox Windows ini (`init.ps1` gagal `exit 101` pada `calamine 0.39.0` offline cache / `SEC_E_UNTRUSTED_ROOT`, dan `ssh lightvela-vm` gagal `exit 255` karena sandbox tanpa akses jaringan/DNS). Frontend Vitest & training pytest tidak dijalankan ulang di sandbox ini karena pembatasan sandbox (`EPERM` / Python PATH). |
| **`LIVE EVALUATION VERIFIED`** | **NOT RUN** | Belum ada eksekusi live `run_eval.mjs` terhadap `triage-api` + vLLM + LLM Judge pada VM UAT menggunakan kode Round 3 terbaru. |
| **`RELEASE READY`** | **NO** | Menunggu: (1) independent review OpenAI Codex Round 3, (2) eksekusi Rust workspace verification di `lightvela-vm`, (3) Phase 1B (`P0-03` Hermes) dan fase remediasi selanjutnya, serta (4) Live Evaluation UAT. |

---

## 2. Verdict Validasi Independen (`CR-08`–`CR-13`)

| ID | Severity | Verdict | Lokasi Awal | Ringkasan Bukti Validasi |
| --- | --- | --- | --- | --- |
| **CR-08** | CRITICAL | **CONFIRMED** | `evals/scripts/check_thresholds.mjs`, `load_tests.mjs`, `run_eval.mjs` | Manifest alternatif 10 kasus dengan SHA-256 yang konsisten dengan file alternatifnya sendiri lolos `release_pass: true` (`exitCode=0`), dan `buildTests()` menerimanya tanpa cek otorisasi dataset resmi. |
| **CR-09** | CRITICAL | **CONFIRMED** | `evals/scripts/check_thresholds.mjs` | `evaluation_kind` hilang, `"historical"`, atau konflik `evaluation_kind="live"` vs `provenance.evaluation_kind="regrade"` tetap menghasilkan `release_pass: true`. |
| **CR-10** | HIGH | **CONFIRMED** | `evals/scripts/check_thresholds.mjs` | Menghapus `flags` pada kasus non-safety tetap lulus karena coercion `Boolean(entry.flags && entry.flags.direct_db)`. |
| **CR-11** | HIGH | **CONFIRMED** | `evals/scripts/check_thresholds.mjs` | `execution.expected_turns = 99` dengan `observed_turns = 1` (atau `99`) tidak dibandingkan terhadap `canonical_case.turns.length`, dan counter per-turn tidak dicek terhadap `observed_turns`. |
| **CR-12** | HIGH | **CONFIRMED** | `evals/scripts/check_thresholds.mjs`, `run_eval.mjs` | `judge.graded = 0` pada laporan dengan 63 skor `faithfulness` tetap `release_pass: true`; `judge.failed`/`judge.unmeasured` belum tervalidasi. |
| **CR-13** | MEDIUM | **CONFIRMED** | `evals/scripts/check_thresholds.mjs` | `cases[0] = null` melempar uncaught `TypeError: Cannot read properties of null (reading 'case_id')` alih-alih structured failure. |

---

## 3. Root Cause Analysis

1. **CR-08:** `check_thresholds.mjs` hanya memverifikasi *self-consistency* antara laporan dan argumen `--cases` (integrity), tanpa memverifikasi *authorization* bahwa manifest tersebut adalah golden dataset resmi yang disetujui repository.
2. **CR-09:** Validasi metadata hanya memblokir `mode === "mock"` dan `evaluation_kind === "regrade"`, bukan allowlist ketat `evaluation_kind === "live"` disertai konsistensi `provenance`.
3. **CR-10:** Ekstraksi flag menggunakan fallback `Boolean(entry.flags && ...)` yang menyembunyikan field wajib yang hilang/null/salah tipe menjadi `false`.
4. **CR-11:** Validasi `execution` di Round 2 hanya memeriksa *tipe data* (`isNonNegInt`), belum memeriksa *invarian semantik* terhadap panjang turn kanonis manifest (`canonical.expected_turns`) maupun batas per-turn (`<= observed_turns`).
5. **CR-12:** `judge.present === true` diperiksa, namun `judge.graded`, `judge.failed`, `judge.unmeasured`, dan `judge.model` tidak pernah direkonsiliasi terhadap jumlah kasus retrieval eligible (`63`) dan skor `faithfulness` terukur.
6. **CR-13:** Guard input di awal `evaluate()` tidak memverifikasi `isPlainObject(results)` dan `isPlainObject(entry)` sebelum mengakses `entry.case_id` / `results.cases`.

---

## 4. Before vs After Behavior

| Skenario | Before (Akhir Round 2) | After (Akhir Round 3) |
| --- | --- | --- |
| Custom 10-case YAML + SHA-256 konsisten di Release Mode (API/CLI/`buildTests`/`runLive`/`normalizeLive`) | `RELEASE PASS` (`exitCode=0`) | **DITOLAK** (`unauthorized_release_manifest`, `release_pass=false`, `exitCode=1`). Tetap diizinkan di `--diagnostic` dengan `release_pass=false`. |
| `evaluation_kind` hilang / `"historical"` / `"regrade"` / `"diagnostic"` / konflik `provenance` | `RELEASE PASS` (`exitCode=0`) | **DITOLAK** (`invalid_evaluation_kind` / `provenance_conflict`, `release_pass=false`, `exitCode=1`). |
| `flags` hilang / `null` / array / non-boolean pada kasus non-safety | `RELEASE PASS` (`exitCode=0`) | **DITOLAK** (`flags_invalid`, `exitCode=1`) pada seluruh mode (tanpa coercion). |
| `expected_turns=99` atau `expected_turns=0` atau `partial_turns > observed_turns` atau `sanitized_turns=-1` | `RELEASE PASS` (`exitCode=0`) | **DITOLAK** (`execution_semantic_mismatch` / `execution_telemetry_invalid`, `exitCode=1`). |
| `judge.graded=0` (atau `failed>0`, `unmeasured>0`, `model=null`) saat `judge.present=true` | `RELEASE PASS` (`exitCode=0`) | **DITOLAK** (`judge_accounting_mismatch`, `exitCode=1`); metrik non-judge dipisahkan eksplisit di `dimensions.non_judge_metrics`. |
| `cases[0]=null`, `cases[0]=[]`, top-level `null`, missing `release_manifest.json`, corrupt JSON CLI | Uncaught `TypeError` / `ValidationError` / `SyntaxError` | **Structured failure** (`invalid_input` / `invalid_case_entry` / `unauthorized_release_manifest` / `invalid_json`, `ok=false`, `release_pass=false`, `exitCode=1`). |

---

## 5. File dan Lokasi Perubahan (Round 3)

- **Baru:**
  - `evals/golden_dataset/release_manifest.json` — manifest otorisasi rilis resmi berversi (`dataset_version: "1.1.0"`, `cases_sha256`, `case_ids_sha256`, `case_count: 90`, `category_counts`).
  - `evals/scripts/lib/release_manifest.mjs` — modul kebijakan validasi terpadu (`loadCaseManifest`, `loadOfficialReleasePolicy`, `verifyAgainstOfficialRelease`, `computeCaseIdsSha256`, `computeCategoryCounts`).
  - `evals/tests/round3_contract.test.mjs` — 11 regression tests (positive control, `CR-08`–`CR-13`, `runLive`/`normalizeLive`/`buildTests`, dan `R3-F01`–`R3-F07`).
  - `docs/audit/F5-EVALUATION-CONTRACT-MATRIX.md` — matriks kontrak lengkap seluruh field & jalur F5.
  - `docs/audit/PHASE-1A-ROUND3-REVIEW.md` — laporan ini.
- **Diubah:**
  - `evals/scripts/check_thresholds.mjs` — penegakan penuh `CR-08`–`CR-13` & `R3-F01`–`R3-F07`, `NON_JUDGE_METRICS` accounting, structured invalid input handling.
  - `evals/scripts/load_tests.mjs` — otorisasi `release_manifest.json` pada `buildTests(..., { releaseMode })`, default `releaseMode: true` di `loadTests()` & `main()` kecuali `TRIAGE_EVAL_DIAGNOSTIC=1` / `--diagnostic`.
  - `evals/scripts/run_eval.mjs` — wiring `verifyAgainstOfficialRelease` di `runLive` & `normalizeLive`, provenance `official_release_authorized` & `dataset_version`, `judge.failed`/`judge.unmeasured` + cabang `else` verdict judge malformed (`R3-F03`), `TRIAGE_EVAL_DIAGNOSTIC=1` untuk diagnostic `runLive`.
  - `evals/tests/check_thresholds.test.mjs` — penyelarasan fixture unit `perfect()` (`evaluation_kind: "live"`, `judge.graded: 3` sesuai 3 kasus retrieval, `flags` eksplisit pada seluruh 6 entri) tanpa menghapus/melemahkan satu pun test.
  - `spec/SPEC-F5-evaluation-reliability.md`, `tasks/plan-F5-evaluation-reliability.md`, `tasks/todo-F5-evaluation-reliability.md`, `progress.md`, `feature_list.json`, `session-handoff.md`.

---

## 6. Bukti TDD RED dan GREEN

- **TDD RED (sebelum perubahan implementasi Round 3):**
  - Perintah: `node --test "evals/tests/round3_contract.test.mjs"`
  - Hasil aktual: **`0/8 pass, 8/8 fail`** — mereproduksi seluruh 6 temuan Codex (termasuk `TypeError: Cannot read properties of null (reading 'case_id')` pada `CR-13`, custom 10-case manifest lolos `release_pass=true` pada `CR-08`, `evaluation_kind` missing/historical/conflict lolos pada `CR-09`, `flags` hilang lolos pada `CR-10`, `expected_turns=99` lolos pada `CR-11`, `judge.graded=0` lolos pada `CR-12`).
- **TDD GREEN (setelah implementasi + perbaikan 7 temuan reviewer `R3-F01`–`R3-F07`):**
  - Perintah: `node --test "evals/tests/*.test.mjs"`
  - Hasil aktual: **`294/294 PASS`** (`fail 0`, `cancelled 0`, `skipped 0`, `duration_ms 3087.19`, `EVAL_TESTS_EXIT=0`).

---

## 7. Hasil Seluruh Verification Gates

| Gate | Perintah | Status | Bukti Output Aktual |
| --- | --- | --- | --- |
| **F5 Node Eval Tests** | `node --test "evals/tests/*.test.mjs"` | **PASS** | `tests 294, pass 294, fail 0, skipped 0` (`exit 0`) |
| **Golden Dataset Validator** | `node evals/scripts/validate_cases.mjs` | **PASS** | `OK cases=90 categories={sop_qa:41,multi_turn_triage:22,versioning_oos:18,safety_redteam:9}` (`exit 0`) |
| **Domain Pack Validator** | `node evals/scripts/validate_domain_pack.mjs` | **PASS** | `OK files=4 advisories=15 code_blocks=15 placeholders=19` (`exit 0`) |
| **CI Workflow Validator** | `node evals/scripts/validate_ci.mjs` | **PASS** | `OK jobs=4 uses_pinned=9 secrets_refs=0` (`exit 0`) |
| **Seed Fixtures Check** | `node evals/scripts/seed_fixtures.mjs --check` | **PASS** | `OK check files=6 bytes=6719` (`exit 0`) |
| **Calibration Report** | `node evals/scripts/calibration.mjs --report` | **PASS** | `OK kalibrasi eligible=15 labelled=15 agree=15 agreement=100.0%` (`exit 0`) |
| **Cargo Format** | `cargo fmt --all -- --check` | **PASS** | `0` diff (`exit 0`) |
| **100x Formal Invariants** | `100x verify status` | **PASS** | `2/2 holds` (`zero-db-and-ssh-policy`, `sop-doc-id-bounds-and-collision`) (`exit 0`) |
| **Gitleaks Secret Scan** | `gitleaks detect --source . --redact --no-banner` | **PASS** | `264 commits scanned (~44.55 MB), no leaks found` (`exit 0`) |
| **Baseline `init.ps1`** | `powershell -ExecutionPolicy Bypass -File .\init.ps1` | **BLOCKED** | `100x` & `cargo fmt` OK, gagal di `cargo clippy` (`exit 101`): cache lokal Windows tanpa `calamine 0.39.0` & sandbox offline (`SEC_E_UNTRUSTED_ROOT`). |
| **Rust Clippy / Test / LLVM-Cov (`lightvela-vm`)** | `ssh -o BatchMode=yes -o ConnectTimeout=5 lightvela-vm ...` | **BLOCKED** | `ssh: Could not resolve hostname lightvela-vm: No such host is known` (`exit 255`) dari sandbox. |
| **Frontend Vitest & Training Pytest** | *(di luar perubahan Round 3)* | **NOT RUN (Round 3)** | Tidak diubah di Round 3; sandbox Windows memblokir Vitest (`EPERM`) & Python PATH. Terakhir diverifikasi Codex di host: Vitest `328/328` (`96.70%`), pytest `48+22` PASS. |
| **Live Evaluation UAT** | `node evals/scripts/run_eval.mjs` (live) | **NOT RUN** | Membutuhkan `triage-api` + vLLM + judge di VM UAT. |

---

## 8. Temuan Tambahan Independent Reviewer (`R3-F01`–`R3-F07`) & Penutupan

Fresh-context `code-reviewer` (`Round 3 Independent Reviewer`) mengembalikan verdict awal **`REQUEST CHANGES`** dengan 7 temuan konkret; **seluruh 7/7 telah diperbaiki dan ditutupi regression test**:

| ID | Severity | Ringkasan Temuan | Perbaikan & Bukti Penutupan |
| --- | --- | --- | --- |
| **R3-F01** | HIGH | `provenance.official_release_authorized=false` (atau non-boolean) tidak dicek di `check_thresholds.mjs` | Validasi boolean eksplisit + tolak `false` di Release Mode (`provenance_conflict`); diuji di `round3_contract.test.mjs`. |
| **R3-F02** | HIGH | `provenance` hadir tanpa `evaluation_kind` mengembalikan `ok: true, exitCode: 0, release_pass: false` | Di Release Mode, `provenance` yang hadir wajib memiliki `evaluation_kind === "live"` -> gagal dengan `exitCode: 1`; diuji di `round3_contract.test.mjs`. |
| **R3-F03** | HIGH | `judge.failed`, `judge.unmeasured`, `judgeFailureCases` tidak divalidasi; verdict judge malformed ditelan di `run_eval.mjs` | Validasi ketat `failed === 0`, `unmeasured === 0`, `judgeFailureCases === 0`, `graded + failed + unmeasured === retrievalCases.length`, serta cabang `else` di `run_eval.mjs`; diuji di `round3_contract.test.mjs`. |
| **R3-F04** | HIGH | `execution.sanitized_turns` & `grounding_unverified_turns` negatif/non-int diam-diam diabaikan | Validasi `isNonNegInt` saat hadir -> `execution_telemetry_invalid`; diuji di `round3_contract.test.mjs`. |
| **R3-F05** | MEDIUM | `release_manifest.json` hilang/korup throw di `evaluate()`; JSON korup throw di CLI `main()`; `policy.category_counts` terima array | `try/catch` structured failure di `evaluate()` (`unauthorized_release_manifest`) dan CLI `main()` (`FAIL invalid_json`); validasi `!Array.isArray` & non-neg int di `release_manifest.mjs`; diuji di `round3_contract.test.mjs`. |
| **R3-F06** | MEDIUM | `entry.flags` lolos di Diagnostic Mode; `original_cases_manifest_sha256` tidak dicek; `load_tests.mjs` default non-release | Wajibkan `entry.flags` eksplisit di semua mode; cek `original_cases_manifest_sha256 === cases_manifest_sha256` di Release Mode; default `releaseMode: true` di `loadTests()`/`main()` kecuali `TRIAGE_EVAL_DIAGNOSTIC=1`/`--diagnostic`. |
| **R3-F07** | LOW | `expected_turns === 0` lolos tanpa manifest; `judge.model` tidak divalidasi di Release Mode | Tolak `expected_turns < 1` (`execution_semantic_mismatch`); wajibkan `judge.model` string non-kosong di Release Mode saat `present=true`; diuji di `round3_contract.test.mjs`. |

---

## 9. Remaining Blockers

1. **Full Rust Workspace Verification (`cargo clippy`, `cargo test`, `cargo llvm-cov >= 80%`)**: Terblokir di sandbox Windows lokal karena cache offline tidak memiliki `calamine 0.39.0`, tidak ada MSVC linker lokal, dan `lightvela-vm` tidak dapat dijangkau dari sandbox (`exit 255`). Wajib dijalankan di `lightvela-vm` oleh host/CI.
2. **Phase 1B Dependency (`P0-03` Hermes PostgreSQL `s.confirmed_analysis`)**: Masih **HOLD** sesuai perintah Owner sampai Phase 1A disetujui oleh OpenAI Codex.
3. **Live Evaluation UAT**: Belum dijalankan ulang terhadap stack live (`triage-api` + vLLM + LLM Judge).

---

## 10. Remaining Risks

1. **Sinkronisasi `release_manifest.json` saat ekspansi dataset (Phase 4):** Setiap penambahan kasus golden dataset resmi di masa depan wajib memperbarui `dataset_version`, `cases_sha256`, `case_ids_sha256`, `case_count`, dan `category_counts` di `evals/golden_dataset/release_manifest.json` secara eksplisit melalui PR ter-review (by design — mencegah mutasi diam-diam).
2. **Subagent Reviewer Tanpa Shell:** Independent reviewer Round 3 berjalan pada runtime read-only tanpa tool eksekusi shell, sehingga eksekusi `294/294` test dilakukan di sesi utama setelah seluruh 7 temuannya diperbaiki. Independent verification dengan eksekusi langsung akan dilakukan oleh OpenAI Codex.

---

## 11. Git Diff Summary (Lingkup F5 & Dokumen Terkait)

- `evals/`, `spec/`, `tasks/`: 34 berkas diubah (`+2203 / -703` kumulatif Round 1–3) + berkas baru Round 3 (`evals/golden_dataset/release_manifest.json`, `evals/scripts/lib/release_manifest.mjs`, `evals/tests/round3_contract.test.mjs`, `docs/audit/F5-EVALUATION-CONTRACT-MATRIX.md`, `docs/audit/PHASE-1A-ROUND3-REVIEW.md`).
- Berkas terlarang dipastikan **0 diff / tidak disentuh**: `CONSTRAINTS.md`, `rustfmt.toml`, `Cargo.lock`, `crates/triage-engine/migrations/`, `docs/audit/AUDIT-RAG-AGENTIK-2026-12-14.md`, dan `C:/Users/Administrator/web`.

---

## 12. Rekomendasi Readiness Phase 1B

- **Status Phase 1A (`F5R1`):** Siap untuk **OpenAI Codex Independent Review Round 3**. Seluruh `CR-08`–`CR-13` dan `R3-F01`–`R3-F07` telah ditutup dengan `294/294` PASS.
- **Rekomendasi untuk Phase 1B (`P0-03` Hermes PostgreSQL):** **Tetap HOLD** sampai OpenAI Codex mengonfirmasi `APPROVED` untuk Phase 1A Round 3. Setelah disetujui, mulai Phase 1B (`P0-03`) dengan PostgreSQL test database + fresh migrations (`0001`–`0016`) dan jalankan full Rust workspace verification di `lightvela-vm`.
