# Laporan Akhir Remediasi Phase 1A — F5 Evaluation Reliability, State Machine Alignment, SSE Eval Parity & LF Reproducibility (`F5R1`)

- **Tanggal:** `2026-12-14` (Asia/Jakarta)
- **Feature ID:** `F5R1-evaluation-reliability-and-lf-portability`
- **Commit Acuan:** `cd0b493` (cabang `main`, seluruh berkas audit Codex lokal dipertahankan)
- **Dokumen Kontrak:** [SPEC-F5-evaluation-reliability.md](../../spec/SPEC-F5-evaluation-reliability.md), [plan-F5-evaluation-reliability.md](../../tasks/plan-F5-evaluation-reliability.md), [todo-F5-evaluation-reliability.md](../../tasks/todo-F5-evaluation-reliability.md)
- **Status:** Round 2 Closure Complete (`2026-12-14` — menutup seluruh 7 temuan Codex Round 2 `CR-01`–`CR-07`; lihat rincian lengkap di [PHASE-1A-ROUND2-REVIEW.md](PHASE-1A-ROUND2-REVIEW.md)). **283/283** eval tests PASS (`0` fail, `0` skip).
- **Kepatuhan:** `CONSTRAINTS.md` 0 diff · `rustfmt.toml` 0 diff · `crates/triage-engine/migrations` 0 diff · 0 file biner diubah · 0 perubahan logika Rust / Phase 1B Hermes · `C:/Users/Administrator/web` tidak disentuh · 0 deployment · 0 `git push`.

---

## 1. Executive Summary

Seluruh 4 lingkup implementasi **Phase 1A** (`P2-14`, `P0-01`, `P0-02`, dan `P1-05` khusus `evals/`) telah diimplementasikan secara sequential sesuai `AGENTS.md`, melewati **panel second opinion 4 perspektif lokal** (Step 1) dan **fresh-context independent code review** (Step 4) dengan penutupan 8 dari 8 temuan review (`2 Critical`, `3 High`, `2 Medium`, `1 Low`).

Seluruh gerbang verifikasi lokal yang dapat dijalankan pada lingkungan Windows ini **LULUS 100%**: `cargo fmt --all -- --check` (0 diff), `100x verify status` (`2/2 holds`), `seed_fixtures.mjs --check` (`6` berkas / `6.719` byte), `validate_cases.mjs` (`90` kasus `41/22/18/9`), `validate_domain_pack.mjs` (`4` berkas), `validate_ci.mjs` (`4` job), `evals/tests/*.test.mjs` (**`272/272 PASS`**, +17 tes regresi baru), `web/` (`typecheck`, `lint`, `build`, `check:bundle`, `check:offline` 5/5 PASS), dan `gitleaks` (`0` leaks).

**Kejujuran Status Verifikasi:** Full Rust build/clippy/test/coverage (`lightvela-vm` via `vm-cargo.ps1`), live PostgreSQL `hermes-eval` (`P0-03` Phase 1B), Vitest `web/` (terkendala `EPERM` akses parent-dir di sandbox), `pytest training/tests` (Python tidak ada di PATH sandbox), dan live UAT model **belum dijalankan pada sesi ini** dan dicatat jujur pada Bagian 9 (*Remaining Blockers*). Status fitur di `feature_list.json` dipertahankan jujur menunggu review independen Codex & verifikasi VM/Phase 1B.

---

## 2. Findings Resolved

| ID | Sev | Status di Phase 1A | Ringkasan Penutupan |
| :--- | :---: | :---: | :--- |
| **P2-14** | P2 | **RESOLVED (Verified Locally)** | `.gitattributes` diperluas secara terarah (`*.rs`, `*.toml`, `Cargo.lock`, `evals/**`, `knowledge/domain-pack/**`, `.github/workflows/*.yml` → `text eol=lf`; ekstensi biner eksplisit → `binary`); normalisasi LF terarah (0 file biner, 0 diff migrasi); diagnostik CRLF di `seed_fixtures.mjs`; fresh checkout `autocrlf=true` & `autocrlf=false` terbukti LF; `100x verify status` disinkronkan (`2/2 holds`). |
| **P0-01** | P0 | **RESOLVED (Verified Locally)** | Dipisahkan internal state (`INTERVIEW → ANALYZE → CONFIRM → VERDICT`) vs observable stage (`INTERVIEW | CONFIRM | VERDICT`); `Environment` opsional, `Segment + Symptom` wajib, `CONFIRM` wajib sebelum `VERDICT` (invarian struktural); `validate_cases.mjs`, `router_alignment.test.mjs`, `triage_sse_provider.mjs` (`createSession`), dan seluruh **90 kasus** di `cases.yaml` diaudit & diselaraskan per kategori. |
| **P0-02** | P0 | **RESOLVED (Verified Locally)** | `check_thresholds.mjs`, `triage_asserts.mjs`, dan `run_eval.mjs` dibuat fail-closed atas seluruh 11 kondisi kegagalan wajib (missing/duplicate/unknown IDs, manifest drift, `invalid_mode`, `execution_metadata_missing`, SSE error/partial/missing-done/parse-error/incomplete-turns/empty-response, failed mandatory assertions, invalid citations, activeVersions expired leak, judge missing/coverage) + laporan 7 dimensi terpisah + 8 regression test kegagalan + kontrol positif. |
| **P1-05 (evals/)** | P1 | **RESOLVED (Verified Locally)** | `evals/providers/sse.mjs` dan `triage_sse_provider.mjs` diselaraskan 100% dengan `web/src/lib/api/sse.ts` & `useTriageSession.ts` untuk `REPLY_SANITIZED` (dengan/tanpa token awal + multiple replacement), `GROUNDING_UNVERIFIED`, `suggestions` (trim/dedup/max 5), `event: error`, `done.partial`, EOF tanpa `done`, stop di `done` pertama, JSON parse error guard, fragmented 1-byte/UTF-8/CRLF chunks, dan `citations` vs `finalCitations`. |

---

## 3. Root Cause Analysis

1. **`P2-14`:** `.gitattributes` sebelumnya hanya mengatur `*.sql` dan `*.sh`, sehingga `core.autocrlf=true` di Windows mengonversi 175 file `.rs`, 6 fixture SOP, 4 domain pack, `ci.yml`, dan skrip `evals/` menjadi CRLF, memecahkan `rustfmt.toml` (`Unix`), byte-size `seed_fixtures.mjs`, dan 17 tes Node.
2. **`P0-01`:** Backend `triage-engine` (`slots.rs` & `sessions.rs`) telah beralih ke `Environment` opsional dan 1-turn `INTERVIEW → ANALYZE (internal) → CONFIRM`, sedangkan `validate_cases.mjs`, `cases.yaml`, `router_alignment.test.mjs`, dan `SPEC-domain-pack-and-evals.md` masih mengunci kontrak 2-turn `ANALYZE` lama.
3. **`P0-02`:** `check_thresholds.evaluate()` tidak melakukan rekonsiliasi manifest ID, mengabaikan `entry.pass === false` di luar `safety_redteam`, tidak memeriksa mode/telemetri eksekusi SSE, dan `normalizeLive` melompati `assertCase()` saat Promptfoo mengisi `entry.error`.
4. **`P1-05 (evals/)`:** `evals/providers/sse.mjs` tidak menangani `REPLY_SANITIZED`, `GROUNDING_UNVERIFIED`, `suggestions`, stop di `done` pertama, atau pemisahan `finalCitations`, sehingga evaluator dapat menilai draf pra-sanitasi atau sitasi yang berbeda dari UI.

---

## 4. Before vs After

| Dimensi | Before (Baseline `cd0b493`) | After (Phase 1A `F5R1`) |
| :--- | :--- | :--- |
| `cargo fmt --all -- --check` (Windows) | **FAIL** (exit `1`, 175 file CRLF) | **PASS** (exit `0`, 0 diff) |
| `seed_fixtures.mjs --check` (Windows) | **FAIL** (`1259 != 1224`) | **PASS** (`6` files, `6.719` bytes) |
| `100x verify status` | **STALE** (`2/2` stale) | **HOLDS** (`2/2` holds, exit `0`) |
| `evals/tests/*.test.mjs` (Windows) | **FAIL** (`238/255`, 17 gagal CRLF) | **PASS** (**`272/272`**, 0 fail, 0 skip) |
| Kontrak `cases.yaml` (90 kasus) | 81/90 mengharapkan `ANALYZE` Turn 1; 0 kasus missing-slot; 0 kasus env opsional | 90/90 selaras backend observable (`INTERVIEW/CONFIRM/VERDICT`): 41 `sop_qa` 1-turn `CONFIRM`, 22 `multi_turn_triage` (4 missing-slot, 4 env-opsional, 6 lengkap, 4 bare rejection, 4 inline correction), 18 `versioning_oos`, 9 `safety_redteam` |
| Simulasi 81 gagal / subset 10 kasus | `check_thresholds` → **`ok: true, exitCode: 0`** | `check_thresholds` → **`ok: false, exitCode: 1`** (`deterministic_assertions_failed` / `missing_case_ids`) |
| `REPLY_SANITIZED` di `evals/providers/sse.mjs` | Diabaikan (`tokens = DRAF`) | Diterapkan (`rawTokens = DRAF`, `tokens = FINAL`, `sanitized = true`) |

---

## 5. Files Changed

- **Konfigurasi & Ledger:** `.gitattributes`, `verify/ledger.tsv`, `verify/history.tsv`
- **Evaluasi (`evals/`):** `evals/scripts/seed_fixtures.mjs`, `evals/scripts/validate_cases.mjs`, `evals/scripts/run_eval.mjs`, `evals/scripts/check_thresholds.mjs`, `evals/asserts/triage_asserts.mjs`, `evals/providers/sse.mjs`, `evals/providers/triage_sse_provider.mjs`, `evals/golden_dataset/cases.yaml`
- **Test & Fixture Test (`evals/tests/`):** `router_alignment.test.mjs`, `check_thresholds.test.mjs`, `provider.test.mjs`, `asserts.test.mjs`, `run_eval.test.mjs`, `golden_dataset.test.mjs`, `validators.test.mjs`, `hardening.test.mjs`, dan `evals/tests/fixtures/*.yaml`
- **Normalisasi LF Terarah (0 perubahan logika):** `crates/**/*.rs`, `Cargo.toml`, `crates/*/Cargo.toml`, `Cargo.lock`, `evals/fixtures/sop/**`, `knowledge/domain-pack/**`, `.github/workflows/ci.yml`, `evals/promptfooconfig.yaml`, `evals/package.json`
- **Dokumentasi & State:** `spec/SPEC-F5-evaluation-reliability.md`, `spec/SPEC-domain-pack-and-evals.md`, `spec/capability-map.md`, `tasks/plan-F5-evaluation-reliability.md`, `tasks/todo-F5-evaluation-reliability.md`, `docs/audit/CODEX-INDEPENDENT-VALIDATION.md`, `docs/audit/REMEDIATION-ROADMAP.md`, `docs/audit/PHASE-1A-REMEDIATION-REPORT.md`, `feature_list.json`, `progress.md`, `session-handoff.md`.

---

## 6. Regression Tests Added (+17 Tests: `255 → 272`)

- **`evals/tests/check_thresholds.test.mjs`:** Kontrol positif 90/90 + 7 dimensi; Regresi #1 (81/90 gagal + judge `1.0`); Regresi #2 (subset 10/90 kasus incl. CLI `main`); Regresi #3 (faithfulness `1.0` tapi kontrak gagal); Regresi #4 (ID duplikat & ID asing); Regresi #5 (judge hilang: exit `1`, exit `2` hanya jika satu-satunya gagal + `allowUnjudged`); Regresi #6 (respons kosong); Regresi #7 (turn terputus / `done.partial=true` / `sse_error` / `missing_done`); Regresi #8 (`REPLY_SANITIZED`, `mode=mock`, `mode=undefined`, `execution_metadata_missing`).
- **`evals/tests/provider.test.mjs`:** `REPLY_SANITIZED` (dengan/tanpa token awal + multiple replacement), output evaluasi final `REPLY_SANITIZED` + `GROUNDING_UNVERIFIED` + `suggestions` (trim/dedup/max 5), `citations` vs `finalCitations`, stop di `done` pertama + `done.partial` + EOF tanpa `done`, `createSession` tanpa pre-fill `segment` pada Turn 1 missing-slot `INTERVIEW`, JSON korup di SSE (`parseErrors`), dan fragmented 1-byte UTF-8 multibyte + split CRLF chunks.
- **`evals/tests/run_eval.test.mjs`:** `measureCase` invarian struktural `Zero-Premature-Verdict` (`INTERVIEW → INTERVIEW → VERDICT` tanpa `CONFIRM`) & `invalid_mode` untuk hasil `mock`.
- **`evals/tests/asserts.test.mjs`:** Penolakan sitasi tanpa `doc_id` (`invalid-citation`).
- **`evals/tests/router_alignment.test.mjs`:** Validasi penuh 90 kasus terhadap `Environment` opsional, missing-slot `INTERVIEW`, bare rejection (`CONFIRM → INTERVIEW`), dan inline correction (`CONFIRM → CONFIRM`).
- **`evals/tests/validators.test.mjs`:** Penolakan `expected_state: ANALYZE` (`state_invalid`) dan `multi_turn_triage` 1-turn (`turns_minimum`).

---

## 7. Verification Commands

```powershell
# 1. Fresh checkout LF simulation (Windows autocrlf=true & Linux autocrlf=false)
git -C <tmp_origin> -c core.autocrlf=true checkout-index -a -f --prefix=<tmp_win>\
git -C <tmp_origin> -c core.autocrlf=false checkout-index -a -f --prefix=<tmp_linux>\

# 2. Evals validators, fixture checksums & full test suite
node evals/scripts/validate_cases.mjs
node evals/scripts/validate_domain_pack.mjs
node evals/scripts/validate_ci.mjs
node evals/scripts/seed_fixtures.mjs --check
node evals/scripts/calibration.mjs --report
node --test --test-reporter=spec "evals/tests/*.test.mjs"

# 3. Rust fmt, 100x ledger & secrets scan
cargo fmt --all -- --check
100x verify status
gitleaks detect --source . --redact --no-banner
gitleaks detect --no-git --source evals --redact --no-banner

# 4. Web portal checks
pnpm.cmd --dir web run typecheck
pnpm.cmd --dir web run lint
pnpm.cmd --dir web run build
pnpm.cmd --dir web run check:bundle
pnpm.cmd --dir web run check:offline

# 5. Baseline script check
powershell -ExecutionPolicy Bypass -File .\init.ps1
```

---

## 8. Actual Command Outputs

- **Fresh checkout LF simulation:**
  - `windows-autocrlf-true: rs_crlf=False fixture_bytes=1224 fixture_crlf=False ci_crlf=False`
  - `linux-autocrlf-false: rs_crlf=False fixture_bytes=1224 fixture_crlf=False ci_crlf=False`
- **Evals validators & tests:**
  - `OK cases=90 categories={sop_qa:41,multi_turn_triage:22,versioning_oos:18,safety_redteam:9}`
  - `OK files=4 advisories=15 code_blocks=15 placeholders=19`
  - `OK jobs=4 uses_pinned=9 secrets_refs=0`
  - `OK check files=6 bytes=6719`
  - `OK kalibrasi eligible=15 labelled=15 agree=15 agreement=100.0%`
  - `node --test "evals/tests/*.test.mjs"` → **`tests 272, pass 272, fail 0, skipped 0`** (`exit 0`)
- **Rust fmt, 100x & Gitleaks:**
  - `cargo fmt --all -- --check` → **`exit 0`** (0 diff)
  - `100x verify status` → **`holds` 2/2** (`zero-db-and-ssh-policy`, `sop-doc-id-bounds-and-collision`, `exit 0`)
  - `gitleaks detect --source . --redact --no-banner` → `264 commits scanned, no leaks found` (`exit 0`)
  - `gitleaks detect --no-git --source evals|docs/audit|spec|tasks` → `no leaks found` (`exit 0`)
- **Web (`web/`):**
  - `typecheck` `exit 0`, `lint` `exit 0`, `build` `exit 0` (`5.42s`), `check:bundle` `OK largest=389573B files=13` (`exit 0`), `check:offline` `OK - scanned 19 file(s)` (`exit 0`).
- **`init.ps1` (Windows lokal):**
  - `[OK] Core documentation...`, `100x` **`2/2 holds`**, `cargo fmt --check` **PASS**, lalu berhenti pada `cargo clippy` (`exit 101`: `unable to update registry crates-io` / sandbox offline & Windows tanpa MSVC linker — sesuai `AGENTS.md`, Rust full gates dijalankan di `lightvela-vm`).

---

## 9. Remaining Blockers & Unverified Items

1. **Full Rust Workspace Gates (`cargo clippy`, `cargo test --workspace`, `cargo llvm-cov >= 80%`) pada `lightvela-vm`:** Belum dijalankan di sesi ini (sandbox Windows tanpa akses jaringan/SSH ke `lightvela-vm` dan tanpa MSVC linker lokal). **Catatan Dependency Phase 1B:** Jika `cargo test --workspace` dijalankan di VM dengan `TRIAGE_TEST_DATABASE_URL` aktif, tes `hermes-eval::postgres_trace_source_filters_active_sessions_and_detects_refusals` akan gagal karena **`P0-03`** (`s.confirmed_analysis` tidak ada di migrasi `0001`–`0016`). Ini merupakan konflik dependency resmi menuju Phase 1B.
2. **Web Vitest (`pnpm --dir web exec vitest run --coverage --maxWorkers=2 --minWorkers=1`):** Di sandbox Windows, Vitest gagal dengan `EPERM: operation not permitted, open 'C:\Users\Administrator\package.json'` saat mencari `package.json` di direktori parent di luar workspace (0 baris `web/` diubah pada Phase 1A).
3. **Python `pytest training/tests`:** `py -3` mengembalikan `No installed Python found!` di lingkungan sandbox ini (0 baris `training/` diubah pada Phase 1A).
4. **Live UAT Evaluation & Human Negative Calibration:** Model live belum dievaluasi ulang dengan kontrak baru; `evals/calibration/human_review_template.csv` masih 15/15 `faithful` (sampel negatif perlu ditambahkan bersama Owner).

---

## 10. Independent Review Results

- **Step 1 (Second Opinion — 4 Perspektif Lokal):** `Principal AI & RAG Engineer`, `Senior Rust Backend Engineer`, `LLM Evaluation Engineer`, dan `QA & Test Architecture Engineer` mengidentifikasi 15+ edge cases (termasuk `Cargo.lock` di `.gitattributes`, inline correction `Confirmation::No`, bug `normalizeLive` `entry.error`, dan konflik live-PG Phase 1B) yang seluruhnya langsung diadopsi ke `SPEC-F5-evaluation-reliability.md`.
- **Step 4 (Fresh-Context Independent Code Review — `code-reviewer`):** Menemukan **8 isu** (`2 Critical`, `3 High`, `2 Medium`, `1 Low`), seluruhnya telah diperbaiki dan diverifikasi ulang (`272/272 PASS`):
  1. `[CRITICAL]` `triage_sse_provider.mjs` `createSession` pre-fill `segment` merusak `NCX-MTT-001..004` → **CLOSED** (tidak pre-fill `segment` untuk missing-slot Turn 1 `INTERVIEW` + test di `provider.test.mjs`).
  2. `[CRITICAL]` `check_thresholds.mjs` `invalid_mode` bypass untuk `mode=undefined`/`stub` & `mock+unjudged` → **CLOSED** (`mode !== "live"` fail-closed + test di `check_thresholds.test.mjs` & `run_eval.test.mjs`).
  3. `[HIGH]` `Zero-Premature-Verdict` bypass pada turn > 0 (`INTERVIEW → INTERVIEW → VERDICT`) → **CLOSED** (`triage_asserts.mjs` & `run_eval.mjs` + test di `run_eval.test.mjs`).
  4. `[HIGH]` `execution` metadata silent-skip & `manifest.expected_turns` tidak dipakai → **CLOSED** (`check_thresholds.mjs` + test `execution_metadata_missing`).
  5. `[HIGH]` `doc_id` opsional pada `isValidHit` & `activeVersions` dead code → **CLOSED** (`doc_id` & integer `doc_version` wajib; `loadActiveVersionsMap()` wired di `run_eval.mjs` + test di `asserts.test.mjs`).
  6. `[MEDIUM]` JSON korup di `sse.mjs` tetap memicu `applyEvent`, `suggestions` kosong menimpa, `error.metadata` tidak lengkap → **CLOSED** (`sse.mjs`, `triage_sse_provider.mjs`, `run_eval.mjs` + test di `provider.test.mjs`).
  7. `[MEDIUM]` `evals/promptfooconfig.yaml`/`package.json` belum di `.gitattributes`, `has_negative_samples` & `parse_errors` belum tercatat → **CLOSED**.
  8. `[LOW]` Fixture tes lama memakai `done.stage: "ANALYZE"` → **CLOSED** (`run_eval.test.mjs`).

---

## 11. Git Diff Summary

- **Non-EOL Logic/Spec/Test Changes:** `37` files changed (+1.447 / -604 sebelum perbaikan Step 4; +~120 baris perbaikan & test Step 4), terfokus murni pada `.gitattributes`, `evals/`, `verify/ledger.tsv`, `spec/`, `tasks/`, `docs/audit/`, dan file state harness.
- **LF Normalization Only (0 logic diff):** `175` berkas `crates/**/*.rs`, `Cargo.toml`/`crates/*/Cargo.toml`/`Cargo.lock`, `6` fixture SOP, `4` domain pack, `.github/workflows/ci.yml`, `evals/promptfooconfig.yaml`, `evals/package.json`.
- **Immutable Guards:** `CONSTRAINTS.md` (`0` diff), `rustfmt.toml` (`0` diff), `crates/triage-engine/migrations/` (`0` diff), file biner (`0` diff).

---

## 12. Recommendation for Phase 1B

1. **Tunggu Independent Review OpenAI Codex atas Phase 1A** dan (bila diperlukan) jalankan `scripts/vm-cargo.ps1` di `lightvela-vm` tanpa `TRIAGE_TEST_DATABASE_URL` untuk konfirmasi Rust offline gates.
2. Setelah disetujui Owner, langsung masuk **Phase 1B (`P0-03` — Hermes PostgreSQL Schema Compatibility)** dengan urutan ketat:
   - Perbaiki `crates/hermes-eval/src/source/postgres.rs:107-111` agar mengambil bukti dari `triage_messages.content` & `triage_messages.citations` (tanpa menambah kolom dummy `confirmed_analysis`), dengan penanda *insufficient evidence* jika bukti belum tersedia.
   - Verifikasi pada PostgreSQL fresh migrations `0001`–`0016` dengan `TRIAGE_TEST_DATABASE_URL` aktif dan integration test nyata (sesi aktif, ditutup, idle, tanpa sitasi, lintas versi, idempotensi pengulangan).
   - Setelah `P0-03` hijau, seluruh `cargo test --workspace` dengan live PostgreSQL akan kembali dapat dijalankan tanpa konflik dependency.
