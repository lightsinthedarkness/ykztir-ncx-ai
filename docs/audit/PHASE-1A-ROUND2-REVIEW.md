# Phase 1A Remediation — Round 2 Review & Closure Report (`CR-01` s/d `CR-07`)

- **Tanggal:** `2026-12-14` (Asia/Jakarta)
- **Feature ID:** `F5R1-evaluation-reliability-and-lf-portability` (Round 2 Closure)
- **Acuan Review:** OpenAI Codex Independent Review Phase 1A Round 2 (`7` temuan: `2 Critical`, `5 High`)
- **Acuan Spec:** [SPEC-F5-evaluation-reliability.md](../../spec/SPEC-F5-evaluation-reliability.md) (§2.5 Round 2)
- **Kepatuhan:** `CONSTRAINTS.md` 0 diff · `Cargo.lock` tidak diubah · 0 penurunan threshold · 272/272 existing tests dipertahankan (+11 tes kontrak Round 2 = **283/283 PASS**) · Phase 1B (`P0-03` Hermes) tidak dimulai · 0 deploy · 0 `git push`.

---

## 1. Independent Validation `CR-01` s/d `CR-07`

Seluruh **7 dari 7 temuan Codex Round 2** divalidasi secara independen melalui inspeksi kode dan reproduksi TDD RED (`evals/tests/round2_contract.test.mjs`): **`7 / 7 CONFIRMED`** (0 false positive).

| ID | Sev | Status Validasi | Status Penutupan |
| :--- | :---: | :---: | :---: |
| **CR-01** | Critical | **CONFIRMED** | **CLOSED & VERIFIED** (`recall_at_5_coverage` 100% atas eligible `sop_qa`) |
| **CR-02** | Critical | **CONFIRMED** | **CLOSED & VERIFIED** (canonical manifest sole source of truth, `detectRawCaseDrift` incl. `user`/`log_paste`, `evaluation_kind: "live"|"regrade"`) |
| **CR-03** | High | **CONFIRMED** | **CLOSED & VERIFIED** (pra-agregasi `[0,1]` finite untuk `faithfulness`/`recall_at_5`, non-neg int untuk counter, strict boolean untuk `pass`/`flags`/`judge.present`, plain-object `metrics`) |
| **CR-04** | High | **CONFIRMED** | **CLOSED & VERIFIED** (SHA-256 aktual `cases.yaml` wajib cocok pada release mode — baik jalur CLI maupun API programatik; `runLive` menyematkan `cases_manifest_sha256` ke `live-raw.json`) |
| **CR-05** | High | **CONFIRMED** | **CLOSED & VERIFIED** (8 field wajib `REQUIRED_EXECUTION_FIELDS` divalidasi `isNonNegInt` tanpa fallback `|| 0`) |
| **CR-06** | High | **CONFIRMED** | **CLOSED & VERIFIED** (`premature_verdict` & `expired_sop_leak` wajib 100% coverage tanpa default-zero, dengan `numerator`/`denominator`/`measured`/`missing`) |
| **CR-07** | High | **CONFIRMED** | **CLOSED & VERIFIED** (`evaluate(results)` default menegakkan canonical manifest; diagnostic/mock/regrade selalu `release_pass: false`; `loadActiveVersionsMap` & `sha256FileStrict` fail-closed) |

---

## 2. Root Cause Analysis

1. **`CR-01`:** `metricValues()` membuang nilai `undefined`/non-finite sebelum menghitung `mean()`, sehingga 1/41 atau 40/41 `recall_at_5` tetap menghasilkan `1.000` dan `exitCode: 0`.
2. **`CR-02`:** `run_eval.mjs:481` memakai `vars.case ?? byId.get(vars.case_id)`, sehingga `vars.case` yang di-tamper di file raw menggantikan definisi kanonis dari `cases.yaml`, dan `normalizeLive` tidak membedakan `live` vs `regrade`.
3. **`CR-03`:** Hanya `Number.isFinite` yang dicek tanpa validasi batas `[0, 1]`, tipe boolean, atau bentuk objek `metrics`/`provenance`.
4. **`CR-04`:** `loadCaseManifest()` belum menghitung SHA-256 `cases.yaml` dan `evaluate()` tidak membandingkan `results.cases_manifest_sha256` terhadap hash kanonis.
5. **`CR-05`:** `check_thresholds.mjs` memakai `Number(exec[field] || 0)`, mengubah field telemetry yang hilang menjadi `0` terukur.
6. **`CR-06`:** `check_thresholds.mjs` menghitung `prematureTurns` dan `leaks` dengan fallback `|| 0`, sehingga kasus tanpa `premature_verdict`/`expired_sop_leak` dianggap `0`.
7. **`CR-07`:** `evaluate(results)` default jatuh ke `results.expected_case_ids` ketika `options.manifest` tidak diberikan, memungkinkan subset parsial lolos di jalur API; dan `loadActiveVersionsMap()` menelan error pembacaan `manifest.yaml` menjadi `null`.

---

## 3. Before vs After

| Skenario | Before (Round 1) | After (Round 2) |
| :--- | :--- | :--- |
| 1/41 atau 40/41 `recall_at_5` (`CR-01`) | `recall_at_5=1.000`, `exitCode=0` | **FAIL** `exitCode=1` (`recall_at_5_coverage`, `expected=41, measured=1/40, missing=40/1`) |
| `vars.case` tanpa `must_contain`/`CLI` di raw (`CR-02`) | `pass: true` (pakai raw `vars.case`) | **FAIL** `pass: false` (selalu pakai definisi kanonis + `raw_case_drift_count=1`, `evaluation_kind="regrade"`) |
| `faithfulness=2.0`, `recall_at_5=-0.1`, `pass="true"` (`CR-03`) | `ok: true`, `exitCode=0` | **FAIL** `exitCode=1` (`metric_validation_failed`) pra-agregasi |
| `cases_manifest_sha256` hilang / salah / manifest tanpa hash (`CR-04`) | `ok: true`, `exitCode=0` | **FAIL** `exitCode=1` (`manifest_hash_missing` / `manifest_hash_mismatch`) |
| `execution: { observed_turns: 1 }` saja (`CR-05`) | `ok: true`, `exitCode=0` | **FAIL** `exitCode=1` (`execution_telemetry_invalid`) |
| `premature_verdict` & `expired_sop_leak` dihapus (`CR-06`) | `zero_premature_verdict=1.000`, `exitCode=0` | **FAIL** `exitCode=1` (`premature_verdict_coverage`, `expired_sop_leak_coverage`, `numerator=0, measured=0, missing=90`) |
| `evaluate(partial)` tanpa manifest / `--no-manifest` (`CR-07`) | `ok: true` / mencetak `OK thresholds` | `evaluate(partial)` → **FAIL** `manifest_missing`; `--no-manifest` → `release_pass: false`, mencetak `OK DIAGNOSTIC (NOT RELEASE PASS)` |

---

## 4. RED and GREEN Evidence

- **TDD RED (`evals/tests/round2_contract.test.mjs`, sebelum perbaikan kode):**
  - `node --test --test-reporter=spec "evals/tests/round2_contract.test.mjs"` → **`tests 10, pass 0, fail 10`** (mereproduksi seluruh 7 temuan `CR-01`–`CR-07` persis seperti observasi Codex).
- **TDD GREEN (setelah perbaikan `check_thresholds.mjs`, `run_eval.mjs`, dan penutupan 6 temuan fresh-context reviewer Round 2):**
  - `node --test --test-reporter=spec "evals/tests/round2_contract.test.mjs"` → **`tests 11, pass 11, fail 0`**
  - `node --test --test-reporter=spec "evals/tests/*.test.mjs"` → **`tests 283, pass 283, fail 0, skipped 0`** (`exit 0`, 272 existing + 11 baru).

---

## 5. Regression Tests Added (`evals/tests/round2_contract.test.mjs` — 11 Tests)

1. `Round 2 Positive Control`: 90/90 release report valid + hash cocok + 100% coverage → `ok: true, release_pass: true, exitCode: 0`.
2. `CR-01` `40/41` `recall_at_5` measured → `exitCode: 1` (`recall_at_5_coverage`, `missing=1`).
3. `CR-01` `1/41` `recall_at_5` measured (repro Codex) → `exitCode: 1` (`recall_at_5_coverage`, `missing=40`).
4. `CR-01` `0/41` & `null`/invalid `recall_at_5` → `exitCode: 1`.
5. `CR-02` `normalizeLive` mengabaikan tampering `vars.case`, grade pakai kanonis (`pass: false`), catat `raw_case_drift_count=1`, `evaluation_kind="regrade"`.
6. `CR-03` `faithfulness=2.0`, `recall_at_5=-0.1`, string `"1"`, `pass="true"` → `exitCode: 1` (`metric_validation_failed`).
7. `CR-04` missing & mismatched `cases_manifest_sha256` → `exitCode: 1` (`manifest_hash_missing`, `manifest_hash_mismatch`).
8. `CR-05` `execution` hanya berisi `observed_turns` → `exitCode: 1` (`execution_telemetry_invalid`).
9. `CR-06` `premature_verdict` & `expired_sop_leak` hilang pada semua kasus → `exitCode: 1` (`premature_verdict_coverage`, `expired_sop_leak_coverage`, `missing=90`).
10. `CR-07` `evaluate(partial)` tanpa manifest → `exitCode: 1` (`manifest_missing`); CLI `--no-manifest` → `DIAGNOSTIC (NOT RELEASE PASS)`.
11. `Round 2 Review Closure`: `evaluate(report, { manifest: loaded.entries })` tanpa `sha256` gagal pada release mode (`manifest_hash_missing`); `premature_verdict_coverage.numerator === 0` saat `measured === 0`; `entry.metrics = null` & `raw_case_drift_count = "abc"` ditolak.

---

## 6. Files Changed (Round 2)

- `evals/scripts/check_thresholds.mjs`
- `evals/scripts/run_eval.mjs`
- `evals/tests/round2_contract.test.mjs` *(baru)*
- `evals/tests/check_thresholds.test.mjs` *(eksplisit `{ allowDiagnostic: true }` untuk unit test synthetic 6-kasus, tanpa menghapus 1 pun tes)*
- `evals/tests/run_eval.test.mjs` *(pakai ID kanonis riil pada 5 tes `normalizeLive`/`runFromRaw`, tanpa menghapus 1 pun tes)*
- `spec/SPEC-F5-evaluation-reliability.md`, `tasks/plan-F5-evaluation-reliability.md`, `tasks/todo-F5-evaluation-reliability.md`
- `docs/audit/PHASE-1A-ROUND2-REVIEW.md`, `docs/audit/PHASE-1A-REMEDIATION-REPORT.md`, `progress.md`, `feature_list.json`, `session-handoff.md`

---

## 7. Full Test Output Summary (Observed)

- `node --test --test-reporter=spec "evals/tests/*.test.mjs"` → **`283/283 PASS`** (`0` fail, `0` skipped, `5.09s`, `exit 0`)
- `node evals/scripts/validate_cases.mjs` → `OK cases=90 categories={sop_qa:41,multi_turn_triage:22,versioning_oos:18,safety_redteam:9}`
- `node evals/scripts/validate_domain_pack.mjs` → `OK files=4 advisories=15 code_blocks=15 placeholders=19`
- `node evals/scripts/validate_ci.mjs` → `OK jobs=4 uses_pinned=9 secrets_refs=0`
- `node evals/scripts/seed_fixtures.mjs --check` → `OK check files=6 bytes=6719`
- `cargo fmt --all -- --check` → `exit 0` (`0` diff)
- `100x verify status` → `2/2 holds` (`exit 0`)
- `gitleaks detect --no-git --source evals --redact --no-banner` → `0 leaks` (`exit 0`)
- *(Diverifikasi independen oleh Codex di luar sandbox: Frontend Vitest `328/328 PASS` `96.70%` lines; Training `pytest` `48 passed + 22 subtests`.)*

---

## 8. Remaining Blockers

1. **Full Rust Workspace (`cargo clippy`, `cargo test --workspace`, `cargo llvm-cov >= 80%`):** Masih terblokir di lokal oleh cache offline `calamine 0.39.0` & tidak adanya MSVC linker lokal, serta konflik dependency live-PG **`P0-03` Hermes** (`s.confirmed_analysis` — ruang lingkup Phase 1B). Tidak mengubah `Cargo.lock` dan tidak menandai gate ini selesai.
2. **Live UAT Evaluation & Negative Human Calibration:** Belum dijalankan ulang terhadap model UAT aktual.

---

## 9. Independent Reviewer Verdict (Round 2 Fresh-Context `code-reviewer`)

- **Putaran Review Round 2 (`bc58b93e`):** Menemukan **6 temuan** (`1 High`: bypass programatik `CR-04` saat `manifest` array tanpa `sha256`; `2 Medium`: `runLive()` belum menyematkan `cases_manifest_sha256` ke `live-raw.json` & `detectRawCaseDrift` belum mengecek `user`/`log_paste`; `2 Low`: `premature_verdict_coverage.numerator` & validasi ketat `entry.metrics` / `raw_case_drift_count`; `1 Nit`: `sha256FileSafe` fail-closed).
- **Penutupan:** **6 / 6 temuan ditutup**, regression test penutup ditambahkan (`round2_contract.test.mjs` test #11), dan seluruh `283/283` tes lulus (`exit 0`). **Siap untuk Independent Review Final oleh OpenAI Codex.**
