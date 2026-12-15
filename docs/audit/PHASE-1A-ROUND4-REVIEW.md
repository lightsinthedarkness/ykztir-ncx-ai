# Phase 1A Remediation Round 4 — Laporan Review & Verifikasi (`CR-14`–`CR-18`)

**Tanggal:** 2026-12-15\
**Scope:** F5 Evaluation Reliability (`F5R1`) — penyelesaian akar masalah kontrak evaluasi untuk 5 temuan OpenAI Codex Independent Review Round 3 (`CR-14`–`CR-18`) + 5 temuan Fresh-Context Independent Reviewer (`R4-F01`–`R4-F05`), 12 contract invariants, dan full 90-case deterministic offline pipeline integration test.\
**Batas Scope:** Phase 1B (`P0-03` Hermes PostgreSQL) tetap **HOLD**. Tidak ada push, merge, atau production deploy.

---

## 1. Executive Summary

Seluruh 5 temuan OpenAI Codex Round 3 (`CR-14`–`CR-18`) telah divalidasi secara independen (**5/5 CONFIRMED**), diperbaiki pada akar masalah arsitektur kontrak evaluasi (bukan patch per-contoh), diverifikasi melalui **12 table-driven contract invariants** dan **3 full 90-case deterministic offline pipeline integration tests** (Node built-in `node:test`, zero new dependencies), serta diaudit ulang oleh fresh-context `code-reviewer` yang menemukan 5 celah tambahan (`R4-F01`–`R4-F05`) — **seluruhnya (5/5) telah ditutup** dengan regression test.

### Pemisahan 5 Status (Eksplisit)

| Status | Nilai | Bukti Aktual |
| --- | --- | --- |
| **`IMPLEMENTATION COMPLETE`** | **YES** (F5 Round 4) | Seluruh `CR-14`–`CR-18` dan `R4-F01`–`R4-F05` telah diimplementasikan secara terpadu di `release_manifest.mjs`, `check_thresholds.mjs`, dan `run_eval.mjs`. |
| **`LOCAL TESTS PASSED`** | **YES** (F5 Evaluation Suite) | `node --test "evals/tests/*.test.mjs"` → **`310/310 PASS`** (`294` existing + `13` tests di `round4_invariants.test.mjs` + `3` tests di `pipeline_integration.test.mjs`, `0` fail, `0` skipped); seluruh validator F5, `cargo fmt --check`, `100x verify status` (`2/2 holds`), dan `gitleaks` (`0` leaks) **PASS**. |
| **`WORKSPACE VERIFIED`** | **BLOCKED** | `init.ps1` gagal di `cargo clippy` (`exit 101`: cache offline Windows tidak memuat `calamine 0.39.0` / `SEC_E_UNTRUSTED_ROOT`), dan `ssh lightvela-vm` gagal (`exit 255`: sandbox tanpa akses jaringan/DNS). `Cargo.lock` tidak diubah. |
| **`LIVE EVALUATION VERIFIED`** | **NOT RUN** | Belum ada eksekusi live `run_eval.mjs` terhadap `triage-api` + vLLM + LLM Judge di VM UAT. *(Catatan eksplisit: `pipeline_integration.test.mjs` menggunakan synthetic judge HANYA untuk verifikasi kontrak pipeline, BUKAN bukti kualitas model LLM live.)* |
| **`RELEASE READY`** | **NO** | Menunggu: (1) independent review OpenAI Codex Round 4, (2) full Rust workspace verification di `lightvela-vm`, (3) Phase 1B (`P0-03` Hermes) & fase remediasi lanjutan, serta (4) Live Evaluation UAT. |

---

## 2. Verdict Validasi Independen (`CR-14`–`CR-18`)

| ID | Severity | Verdict | Lokasi Awal | Bukti Validasi |
| --- | --- | --- | --- | --- |
| **CR-14** | CRITICAL | **CONFIRMED** | `evals/scripts/check_thresholds.mjs:81-86,243` | Public `evaluate()` mengizinkan injeksi `releaseManifestPath` alternatif untuk subset 10 kasus menjadi `release_pass: true`; `options = { requireManifest: 0 }` melewati cek manifest (falsy coercion) dan menghasilkan `release_pass: true`. |
| **CR-15** | CRITICAL | **CONFIRMED** | `evals/scripts/run_eval.mjs:536-576` | Pada `promptfoo@0.126.0`, `ResultFailureReason = { NONE: 0, ASSERT: 1, ERROR: 2 }`. Saat `hasResponse === true` dan `entry.failureReason === 2` (`ERROR`) / `response.error` ada, `normalizeLive()` hanya menjalankan `assertCase()` dan mengabaikan execution error sehingga `case.pass=true`, `release_pass=true`, `exitCode=0`. |
| **CR-16** | HIGH | **CONFIRMED** | `evals/scripts/lib/release_manifest.mjs:102-127`, `check_thresholds.mjs:243` | Mutasi in-memory `candidateManifest.entries[0].expected_turns = 99` (sambil mempertahankan properti `sha256` lama) lolos `verifyAgainstOfficialRelease()` dan menghasilkan `release_pass: true`. |
| **CR-17** | HIGH | **CONFIRMED** | `evals/scripts/lib/release_manifest.mjs:40-55`, `check_thresholds.mjs:65-75` | Malformed YAML melempar uncaught `YAMLParseError`; `null` manifest entry & missing `flags` di manifest melempar uncaught `TypeError`; `validateCasesText` belum dipanggil di jalur otorisasi resmi. |
| **CR-18** | MEDIUM | **CONFIRMED** | `evals/scripts/run_eval.mjs:648-657`, `check_thresholds.mjs:180-220` | Diagnostic run pada dataset resmi memancarkan `evaluation_kind: "diagnostic"` bersamaan dengan `official_release_authorized: true`, bertentangan dengan matriks kontrak. |

---

## 3. Root Cause Analysis

1. **CR-14:** Tidak ada strict option schema validator di pintu masuk `evaluate()`, dan parameter `releaseManifestPath` yang awalnya dipakai untuk test injection terekspos langsung pada public Release Mode tanpa pemisahan kebijakan resmi repository.
2. **CR-15:** Cabang `if (caseDef && hasResponse)` di `normalizeLive()` memprioritaskan `assertCase()` secara eksklusif dan tidak memeriksa `entry.failureReason` (`ResultFailureReason.ERROR = 2`), `entry.success === false`, maupun `response.error`.
3. **CR-16:** `verifyAgainstOfficialRelease()` memercayai properti `.sha256` yang dilaporkan oleh objek candidate in-memory tanpa memuat snapshot resmi dari disk dan merekonsiliasi field semantik (`case_id`, `category`, `expected_turns`, `flags`) secara 1:1.
4. **CR-17:** `loadCaseManifest()` dan `normalizeManifestOption()` langsung melakukan dereferensi nested properties (`item.id`, `m.flags.direct_db`) dan `parseYaml()`/`readFileSync()` tanpa validasi skema pra-akses dan tanpa `validateCasesText` untuk dataset resmi.
5. **CR-18:** Satu field boolean (`official_release_authorized`) dipakai untuk mencampur dua konsep berbeda: otorisasi dataset (`dataset_authorized`) vs kelayakan rilis dari run tersebut (`release_eligible`).

---

## 4. Before vs After Evidence

| Skenario | Before (Akhir Round 3) | After (Akhir Round 4) |
| --- | --- | --- |
| `evaluate(report10, { manifest: sub10, releaseManifestPath: altPolicy })` | `release_pass: true, exitCode: 0` | **DITOLAK** (`unauthorized_release_manifest`, `release_pass: false, exitCode: 1`). |
| `evaluate(report, { requireManifest: 0 })` / non-boolean / unknown option | `release_pass: true, exitCode: 0` | **DITOLAK** (`invalid_options`, `release_pass: false, exitCode: 1`). |
| Promptfoo `failureReason=2` / `success=false` (bukan `ASSERT=1`) / `response.error` (string/object) dengan metadata utuh | `case.pass: true, release_pass: true, exitCode: 0` | `case.pass: false`, `execution.execution_errors: 1`, `failure_kind: evaluator/provider_execution_error`, judge tetap boleh mendiagnosis, `evaluate` + CLI **FAIL** (`execution_errors`, `exitCode: 1`). Legitimate regrade atas `failureReason=1` tetap bekerja. |
| Mutasi in-memory `expected_turns=99` / `flags` dengan `sha256` lama | `release_pass: true, exitCode: 0` | **DITOLAK** (`canonical_semantic_drift` / `unauthorized_release_manifest`, `release_pass: false`) + Release Mode selalu memakai deep-frozen official snapshot dari disk. |
| `null` manifest entry, missing `flags`, malformed YAML, `loadCaseManifest(null / dir)` | Uncaught `TypeError` / `YAMLParseError` / `EISDIR` | **Structured failure** (`manifest_invalid`, `ok: false, release_pass: false, exitCode: 1`, zero uncaught exceptions) + `validateCasesText` dijalankan di `loadImmutableOfficialManifest()`. |
| Diagnostic run pada dataset resmi 90 kasus | `evaluation_kind: "diagnostic"` + `official_release_authorized: true` | `dataset_authorized: true`, `evaluation_mode: "diagnostic"`, `release_eligible: false`, `official_release_authorized: false`, `release_pass: false`. Kontradiksi provenance ditolak oleh `check_thresholds.mjs`. |

---

## 5. Contract Invariants & Evaluasi Tooling Testing

### Evaluasi Dependency (Section 3)
- Evaluasi `fast-check`, `stryker-js`, `ajv`, `json-schema`, dan `promptfoo@0.126.0`: karena proyek bersifat **on-prem / offline-first** dengan lockfile terkunci dan sandbox tanpa jaringan, penambahan dependency baru tidak diperlukan. Node.js `v24.22.1` built-in `node:test` + table-driven & combinatorial invariant generators mencukupi tanpa menambah biaya maintenance atau risiko supply-chain.

### 12 Contract Invariants (`evals/tests/round4_invariants.test.mjs`)
1. Incomplete dataset (`1`, `10`, `45`, `89` dari 90) never passes release.
2. Unauthorized dataset & alternate `releaseManifestPath` never pass release (`CR-14`).
3. Invalid evaluation options (`requireManifest: 0`, `"false"`, `null`, `allowDiagnostic: 1`, `allowMock: 1`, `allowUnjudged: "1"`, `options = null / [] / primitive`, unknown keys, non-string `expectedCaseIds`) never pass release (`CR-14`, `R4-F05`).
4. Execution error (`failureReason=2`, `failureReason=3`, `success=false` tanpa `failureReason=1`, `response.error` string/object, `execution_errors > 0`) never passes release (`CR-15`, `R4-F02`).
5. Missing any of the 8 required telemetry fields never passes release.
6. Invalid judge accounting (`graded=0/62/64`, `failed=1`, `unmeasured=1`, `model=""`, `present=false & graded=63`) never passes release.
7. Diagnostic mode never passes release & provenance memisahkan `dataset_authorized`, `evaluation_mode`, `release_eligible`, `official_release_authorized` (`CR-18`, `R4-F01`).
8. Regrade never passes release.
9. Mock never passes release.
10. Invalid manifest (`null` entry, missing `flags`, malformed YAML, invalid YAML structure, `loadCaseManifest(null/dir)`) never causes uncaught exception (`CR-17`, `R4-F03`).
11. Canonical in-memory semantic drift (`expected_turns=99`, mutated `flags`) never passes release (`CR-16`).
12. Valid canonical 90-case positive control remains `RELEASE PASS` (`exitCode=0`).

---

## 6. TDD RED dan GREEN

- **TDD RED (sebelum implementasi Round 4):**
  - `node --test "evals/tests/round4_invariants.test.mjs"` → **`6/12` pass, `6/12` fail** (mereproduksi seluruh `CR-14`, `CR-15`, `CR-16`, `CR-17` raw `YAMLParseError`, `CR-18`).
  - `node --test "evals/tests/pipeline_integration.test.mjs"` → **`0/3` pass, `3/3` fail** (`execution error entry must have pass=false`, `dataset_authorized`).
- **TDD GREEN (setelah implementasi + penutupan `R4-F01`–`R4-F05`):**
  - `node --test "evals/tests/*.test.mjs"` → **`310/310 PASS`** (`fail 0`, `cancelled 0`, `skipped 0`, `ALL_EVAL_EXIT=0`).

---

## 7. Full 90-Case Offline Pipeline Integration Test Results

File: `evals/tests/pipeline_integration.test.mjs`\
Alur: `Canonical Golden Dataset (90) → buildTests(releaseMode=true) → createMockTriageFetch → createTriageProvider (Triage SSE Provider) → Promptfoo-compatible Raw Results → normalizeLive → Synthetic Judge → evaluate → CLI main()`.

> **Catatan Penting:** Synthetic judge digunakan **hanya** untuk memverifikasi kontrak pipeline, propagasi error, dan akuntansi judge (`63/63` kasus retrieval). Hasil ini **tidak** membuktikan kualitas model LLM live.

1. **Happy Path (90/90):** `PASS` — `judge.calls=63`, `dataset_authorized=true`, `evaluation_mode="release"`, `release_eligible=true`, `official_release_authorized=true`, `evaluate` `release_pass=true, exitCode=0`, CLI `OK RELEASE PASS` (`exit 0`).
2. **Failure Path `CR-15` (`failureReason=2` pada 1/90 kasus dengan metadata utuh):** `PASS` — `cases[0].pass=false`, `execution_errors=1`, `failure_kind="evaluator_execution_error"`, `judge.calls=63` (diagnosis tetap jalan), `evaluate` `release_pass=false, exitCode=1`, CLI `exit 1` (`execution_errors`).
3. **Failure Path `CR-15` & `CR-18` (Legitimate Regrade atas `failureReason=1`):** `PASS` — `cases[0].pass=true` (assertion di-regrade deterministik), `execution_errors=0`, `dataset_authorized=true`, `evaluation_mode="diagnostic"`, `release_eligible=false`, `official_release_authorized=false`, `evaluate` menolak release (`release_pass=false, exitCode=1`).

---

## 8. Verification Gate Results

| Gate | Perintah | Status | Bukti Output Aktual |
| --- | --- | --- | --- |
| **F5 Node Eval Tests** | `node --test "evals/tests/*.test.mjs"` | **PASS** | `310/310 PASS`, `0` fail, `0` skipped (`exit 0`, `4.28s`) |
| **Golden Dataset Validator** | `node evals/scripts/validate_cases.mjs` | **PASS** | `OK cases=90 categories={sop_qa:41,multi_turn_triage:22,versioning_oos:18,safety_redteam:9}` (`exit 0`) |
| **Domain Pack Validator** | `node evals/scripts/validate_domain_pack.mjs` | **PASS** | `OK files=4 advisories=15 code_blocks=15 placeholders=19` (`exit 0`) |
| **CI Workflow Validator** | `node evals/scripts/validate_ci.mjs` | **PASS** | `OK jobs=4 uses_pinned=9 secrets_refs=0` (`exit 0`) |
| **Seed Fixtures Check** | `node evals/scripts/seed_fixtures.mjs --check` | **PASS** | `OK check files=6 bytes=6719` (`exit 0`) |
| **Calibration Report** | `node evals/scripts/calibration.mjs --report` | **PASS** | `OK kalibrasi eligible=15 labelled=15 agree=15 agreement=100.0%` (`exit 0`) |
| **Cargo Format** | `cargo fmt --all -- --check` | **PASS** | `0` diff (`exit 0`) |
| **100x Formal Invariants** | `100x verify status` | **PASS** | `2/2 holds` (`zero-db-and-ssh-policy`, `sop-doc-id-bounds-and-collision`) (`exit 0`) |
| **Gitleaks Secret Scan** | `gitleaks detect --source . --redact --no-banner` | **PASS** | `264 commits scanned`, `0` leaks (`exit 0`) |
| **Baseline `init.ps1`** | `powershell -ExecutionPolicy Bypass -File .\init.ps1` | **BLOCKED** | `100x` & `cargo fmt` PASS; gagal di `cargo clippy` (`exit 101`, offline `calamine 0.39.0` / `SEC_E_UNTRUSTED_ROOT`). |
| **Rust Clippy / Test / LLVM-Cov (`lightvela-vm`)** | `ssh lightvela-vm ...` | **BLOCKED** | `Could not resolve hostname lightvela-vm` (`exit 255`) dari sandbox. |
| **Live Evaluation UAT** | `node evals/scripts/run_eval.mjs` (live) | **NOT RUN** | Membutuhkan stack UAT live (`triage-api` + vLLM + LLM Judge). |

---

## 9. Independent Reviewer Findings (`R4-F01`–`R4-F05`) & Penutupan

Fresh-context `Round 4 Independent Reviewer` memberikan verdict awal **`REQUEST CHANGES`** dengan 5 temuan konkret; **seluruh 5/5 telah ditutup** dan diverifikasi dengan regression test:

| ID | Severity | Temuan | Perbaikan & Penutupan |
| --- | --- | --- | --- |
| **R4-F01** | HIGH | `check_thresholds.mjs` tidak memvalidasi `provenance.{dataset_authorized, evaluation_mode, release_eligible}` & kontradiksi internal | Validasi tipe, tolak nilai non-release pada Release Mode, dan tolak kontradiksi dengan `official_release_authorized=true` (`provenance_conflict`); diuji di `round4_invariants.test.mjs`. |
| **R4-F02** | HIGH | `normalizeLive()` meloloskan `success=false` tanpa `failureReason=1`, `failureReason` tak dikenal, serta `response.error`/`entry.error` berbentuk object | Ditambahkan `extractErrorText()` + kondisi fail-closed `hasUnknownOrErrorFailureReason || (entry.success === false && rawFailureReason !== 1)`; diuji di `round4_invariants.test.mjs`. |
| **R4-F03** | MEDIUM | `loadCaseManifest()` tidak menangani `null`/directory (`EISDIR`) & `loadImmutableOfficialManifest()` belum memanggil `validateCasesText` | Validasi non-empty string path + `try/catch` `readFileSync` -> `ValidationError("manifest_invalid")` + pemanggilan `validateCasesText()` dan cek `category_counts` di `loadImmutableOfficialManifest()`. |
| **R4-F04** | MEDIUM | `execution_errors` tidak diekspos di `dimensions.execution_completeness` & hilang di `runMock()` catch fallback | Ditambahkan `execution_errors` ke `dimensions.execution_completeness` dan `execution_errors: 1` pada fallback `runMock()`. |
| **R4-F05** | LOW | `validateOptions()` mengabaikan unknown keys & elemen non-string `expectedCaseIds` | Ditambahkan whitelist `KNOWN_OPTION_KEYS` & validasi string non-kosong pada elemen `expectedCaseIds`. |

---

## 10. Remaining Blockers & Remaining Risks

- **Remaining Blockers:**
  1. Full Rust workspace verification (`cargo clippy`, `cargo test --workspace`, `cargo llvm-cov >= 80%`) terblokir di sandbox Windows offline (wajib dijalankan di `lightvela-vm` oleh host/CI).
  2. Phase 1B (`P0-03` Hermes PostgreSQL `s.confirmed_analysis`) tetap **HOLD** sampai OpenAI Codex menyetujui Phase 1A Round 4.
  3. Live Evaluation UAT belum dijalankan ulang terhadap model live.
- **Remaining Risks:**
  1. Subagent reviewer berjalan di runtime read-only tanpa shell; eksekusi langsung seluruh `310/310` test dijalankan di sesi utama dan akan diverifikasi ulang secara independen oleh OpenAI Codex.
  2. Saat dataset diperluas di Phase 4, `evals/golden_dataset/release_manifest.json` wajib diperbarui secara eksplisit (by design).

---

## 11. Git Diff Summary

- Kumulatif `evals/`, `spec/`, `tasks/`: 34 berkas diubah (`+2447 / -704`) + berkas baru Round 3/4 (`evals/golden_dataset/release_manifest.json`, `evals/scripts/lib/release_manifest.mjs`, `evals/tests/round3_contract.test.mjs`, `evals/tests/round4_invariants.test.mjs`, `evals/tests/pipeline_integration.test.mjs`, `docs/audit/F5-EVALUATION-CONTRACT-MATRIX.md`, `docs/audit/PHASE-1A-ROUND3-REVIEW.md`, `docs/audit/PHASE-1A-ROUND4-REVIEW.md`).
- Berkas terlarang dipastikan **0 diff / tidak disentuh**: `CONSTRAINTS.md`, `rustfmt.toml`, `Cargo.lock`, `crates/triage-engine/migrations/`, `docs/audit/AUDIT-RAG-AGENTIK-2026-12-14.md`, dan `C:/Users/Administrator/web`.
