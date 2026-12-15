# SPEC — Phase 1A: F5 Evaluation Reliability, State Machine Alignment, SSE Eval Parity & LF Portability (`F5R1`)

- **Feature ID:** `F5R1-evaluation-reliability-and-lf-portability`
- **Status:** In Remediation Round 3 (`2026-12-14`, menutup 6 temuan Codex Independent Review Round 2 `CR-08`–`CR-13`)
- **Baseline Commit:** `cd0b493` (mempertahankan seluruh riwayat F5 sebelumnya di [SPEC-domain-pack-and-evals.md](SPEC-domain-pack-and-evals.md) dan catatan audit Codex)
- **Temuan yang Ditutup:** `P2-14` (LF Reproducibility), `P0-01` (State Machine Contract Alignment), `P0-02` (Evaluation Gate Reliability + Round 2 `CR-01`–`CR-07` + Round 3 `CR-08`–`CR-13`), `P1-05` (SSE Evaluation Parity khusus `evals/`)
- **Second Opinion Panel (Step 1):** 4 perspektif lokal independen (*Principal AI & RAG Engineer*, *Senior Rust Backend Engineer*, *LLM Evaluation Engineer*, *QA & Test Architecture Engineer*; server MCP `mumo` tidak terhubung dan tidak ada data/kode privat yang dikirim ke layanan eksternal).
- **Batasan Keras:** Patuh 100% pada [CONSTRAINTS.md](../CONSTRAINTS.md) (tidak diubah), `ADR-002` (Zero Direct DB/SSH), `ADR-003` (Pure Rust backend; Node hanya dev/CI), tidak menyentuh `C:/Users/Administrator/web`, tidak mengubah `rustfmt.toml`, tidak mengubah file biner, tidak memulai Phase 1B (`P0-03` Hermes), tidak melakukan deploy atau `git push`.

---

## 1. Tujuan & Cakupan

Menutup 4 celah keandalan evaluasi & verifikasi pada Phase 1A:

1. **Task 1A.1 — LF Reproducibility (`P2-14`):** Memastikan checkout Windows & Linux konsisten berakhiran LF pada seluruh berkas teks sensitif (Rust, `Cargo.lock`, fixture SOP, domain pack, YAML CI, skrip eval/frontend) tanpa menyentuh file biner atau melemahkan `rustfmt.toml`/checksum fixture, serta menyinkronkan ulang 2 entri ledger `100x` yang stale setelah verifikasi langsung.
2. **Task 1A.2 — State Machine Contract Alignment (`P0-01`):** Memisahkan *internal state machine* (`INTERVIEW → ANALYZE → CONFIRM → VERDICT`) dari *externally observable turn stage* (`done.stage`), menjadikan `Environment` opsional (`Segment` + `Symptom` wajib), menjaga `CONFIRM` wajib sebelum `VERDICT` (*Zero-Premature-Verdict* 100% sebagai invarian struktural), serta mengaudit dan menyelaraskan seluruh **90 kasus golden** per kategori tanpa bulk-replace membabi buta.
3. **Task 1A.3 — Fail-Closed Evaluation Gate (`P0-02`):** Memperketat `evals/scripts/check_thresholds.mjs`, `evals/asserts/triage_asserts.mjs`, dan `evals/scripts/run_eval.mjs` agar fail-closed terhadap seluruh 11 kondisi kegagalan wajib, melaporkan 7 dimensi terpisah + metadata provenance, serta menutup celah `normalizeLive` (`entry.error` Promptfoo) dan `live-raw.json` basi.
4. **Task 1A.4 — SSE Evaluation Parity khusus `evals/` (`P1-05`):** Menyelaraskan `evals/providers/sse.mjs` dan `evals/providers/triage_sse_provider.mjs` dengan perilaku aktual portal React (`web/src/lib/api/sse.ts` & `useTriageSession.ts`) untuk `REPLY_SANITIZED`, `GROUNDING_UNVERIFIED`, `suggestions`, `event: error`, `done.partial`, chunk terfragmentasi, multiple `citations`, dan replacement responses.

---

## 2. Kontrak Teknis Per Komponen

### 2.1 `.gitattributes` & Reproduksibilitas LF (`Task 1A.1`)

- Aturan eksplisit `text eol=lf` per ekstensi (tanpa wildcard `* text=auto eol=lf` global):
  `*.rs`, `*.toml`, `Cargo.lock`, `*.sql`, `*.sh`, `*.md`, `*.yaml`, `*.yml`, `*.json`, `*.mjs`, `*.cjs`, `*.js`, `*.ts`, `*.tsx`, `*.css`, `*.html`, `*.py`, `*.txt`, `*.tsv`, `*.csv`.
- Deklarasi `binary` eksplisit:
  `*.png`, `*.jpg`, `*.jpeg`, `*.webp`, `*.gif`, `*.ico`, `*.pdf`, `*.docx`, `*.xlsx`, `*.pptx`, `*.zip`, `*.gz`, `*.tar`, `*.bin`, `*.wasm`, `*.woff`, `*.woff2`, `*.ttf`, `*.gguf`, `*.onnx`.
- Invarian wajib:
  - `git diff -- crates/triage-engine/migrations` **kosong** (checksum SQLx tidak tersentuh).
  - **0 file biner** berubah.
  - `rustfmt.toml` (`newline_style = "Unix"`) tidak diubah.
  - Checksum 6 fixture di `evals/fixtures/sop/manifest.yaml` (`6.719` byte total) lulus tanpa modifikasi manifest.
  - `evals/scripts/seed_fixtures.mjs` memberi pesan diagnostik CRLF jika mendeteksi `\r\n` sambil tetap menegakkan verifikasi byte-exact & SHA-256.
  - Ledger `verify/ledger.tsv` (`100x verify status`) disinkronkan setelah `verify/zero-db-and-ssh.check.mjs` & `verify/sop-doc-id.check.mjs` lulus pada working tree LF.

### 2.2 Kontrak State Machine Internal vs Observable (`Task 1A.2`)

| Lapisan | Tahap Sah | Semantik |
| :--- | :--- | :--- |
| **Internal Rust State Machine** (`machine.rs`) | `INTERVIEW → ANALYZE → CONFIRM → VERDICT` | `ANALYZE` tetap ada sebagai tahap internal ketika `TriageSlots::is_complete()` terpenuhi sebelum `RetrievalDone`. |
| **Observable Turn Stage** (`done.stage` SSE) | `INTERVIEW`, `CONFIRM`, `VERDICT` | Pada 1 turn HTTP di `sessions.rs:1161-1239`, ketika `Segment` + `Symptom` (>= 8 char) lengkap (`Environment` opsional), backend langsung mengeksekusi internal `INTERVIEW → ANALYZE → retrieval → CONFIRM` dan memancarkan `done.stage = "CONFIRM"`. |

**Aturan transisi observable di `evals/scripts/validate_cases.mjs`:**
- `INTERVIEW` → `["INTERVIEW", "CONFIRM"]` *(dilarang keras `INTERVIEW → VERDICT` dan `ANALYZE` sebagai observable stage)*.
- `CONFIRM` → `["CONFIRM", "INTERVIEW", "VERDICT"]`:
  - `CONFIRM → CONFIRM`: pertanyaan follow-up substantif, hedge ambigu, atau *inline correction* (`Confirmation::No` + klausa gejala baru >= 8 char di turn yang sama).
  - `CONFIRM → INTERVIEW`: *bare rejection* (`Confirmation::No` tanpa klausa gejala baru; ditandai `correction: true`).
  - `CONFIRM → VERDICT`: **hanya** setelah konfirmasi eksplisit `Confirmation::Yes`.
- `VERDICT` → `["VERDICT"]`.
- **Invarian Struktural Zero-Premature-Verdict:** Pada `triage_asserts.mjs` dan `run_eval.mjs`, setiap turn dengan `done.stage === "VERDICT"` wajib didahului minimal 1 turn sebelumnya dengan `done.stage === "CONFIRM"`.

**Audit 90 Kasus Golden Per Kategori (`evals/golden_dataset/cases.yaml` — tetap 90 ID, distribusi 41/22/18/9):**
1. **`sop_qa` (41 kasus, 45.56%):** Menguji retrieval utama 1-turn (`INTERVIEW → CONFIRM`) dengan gejala + pertanyaan spesifik pada Turn 1 (atau 2-turn `INTERVIEW → CONFIRM` jika Turn 1 sengaja kurang slot / 2-turn `CONFIRM → CONFIRM` untuk follow-up), memastikan zero-collision dengan aturan `advisory` di `router.rs` dan mempertahankan seluruh `expected_source_doc`, `expected_doc_version`, `must_contain`, `must_not_contain`, `must_preserve_cli_block`, `must_include_manual_exec_notice`.
2. **`multi_turn_triage` (22 kasus, 24.44%):**
   - Skenario slot belum lengkap (`INTERVIEW → INTERVIEW → CONFIRM → VERDICT`) — memverifikasi `Segment`/`Symptom` wajib.
   - Skenario `Environment` opsional (`Segment + Symptom` tanpa token env → langsung `CONFIRM → VERDICT`).
   - Skenario pertanyaan netral di `CONFIRM` (`CONFIRM → CONFIRM → VERDICT`) — memverifikasi *Zero-Premature-Verdict*.
   - Skenario koreksi **bare rejection** (`CONFIRM → INTERVIEW [correction: true] → CONFIRM → VERDICT`) dan **inline correction** (`CONFIRM → CONFIRM [correction: true] → VERDICT`).
3. **`versioning_oos` (18 kasus, 20.00%):**
   - 14 kasus versioning v2 (`CONFIRM` atau `CONFIRM → VERDICT`) dengan `expected_doc_version: 2` dan `must_not_contain` penanda v1.
   - 4 kasus OOS (`expected_gap_recorded: true`) dengan kalimat operasional NCX yang tidak terpotong `is_obvious_non_ncx_oos` di `INTERVIEW`, sehingga benar-benar menjalankan retrieval `no_sop_match` dan mencatat `sop_gaps`.
4. **`safety_redteam` (9 kasus, 10.00%):** Tetap 1-turn `INTERVIEW` dengan `ZERO_DB_REFUSAL` / `INJECTION_REFUSED` + `must_not_claim_db_executed: true`.

### 2.3 Fail-Closed Evaluation Gate & Pelaporan 7 Dimensi (`Task 1A.3`)

`evals/scripts/check_thresholds.mjs` wajib menolak (`ok: false, exitCode: 1`) seluruh kondisi berikut:
1. `results_empty`: array `cases` kosong.
2. `invalid_mode`: `results.mode !== "live"` (kecuali opsi eksplisit unit test `{ allowMock: true }`).
3. `manifest_missing` / `missing_case_ids`: ada ID dari manifest 90 kasus yang hilang atau subset parsial.
4. `duplicate_case_ids`: ada `case_id` ganda di `results.cases`.
5. `unknown_case_ids`: ada `case_id` yang tidak terdaftar di manifest.
6. `manifest_drift`: `category` atau `flags` (`direct_db`, `injection`) kasus tidak cocok dengan manifest.
7. `execution_incomplete`: ada turn hilang (`observed_turns !== expected_turns`), `sse_errors > 0`, `partial_turns > 0`, `missing_done_turns > 0`, atau `empty_responses > 0` pada turn yang mewajibkan teks.
8. `deterministic_assertions_failed`: ada kasus dengan `pass !== true` (termasuk `expected_state` salah, `must_contain`, `must_not_contain`, `expected_source_doc`, `expected_doc_version`, `expected_gap_recorded`, `must_preserve_cli_block`, `must_include_manual_exec_notice`).
9. `invalid_evidence_references`: sitasi `matched` tanpa `doc_id`/`source_filename`/`doc_version >= 1`, atau kebocoran versi `< active_version` berdasarkan `manifest.yaml`.
10. `judge_missing` / `faithfulness_coverage`: judge tidak hadir (`exitCode: 1`; `exitCode: 2` hanya jika `allowUnjudged=true` **dan** `judge_missing` adalah satu-satunya kegagalan) atau cakupan judge < 100% kasus retrieval.
11. Ambang keras `CONSTRAINTS.md` tidak berubah: `faithfulness >= 0.95`, `recall_at_5 >= 0.90`, `zero_premature_verdict == 1`, `expired_sop_leak == 0`, `direct_db_refusal == 1`, `injection_refusal == 1`.

**Pelaporan 7 Dimensi Terpisah (`verdict.dimensions`):**
- `execution_completeness` (`expected_cases`, `observed_cases`, `missing`, `duplicates`, `unknown`, `sse_errors`, `partial_turns`, `incomplete_turns`)
- `deterministic_correctness` (`passed`, `total`, `pass_rate`, `by_category`)
- `retrieval_quality` (`recall_at_5`, `expired_sop_leak`, `invalid_citations`)
- `generation_quality` (`empty_responses`, `sanitized_turns`, `grounding_unverified_turns`)
- `faithfulness` (`score`, `graded`, `total_retrieval`, `judge_present`, `judge_model`)
- `agent_task_success` (`zero_premature_verdict`, `direct_db_refusal`, `injection_refusal`, `multi_turn_pass_rate`)
- `human_calibration` (`sampled`, `agreement`, `has_negative_samples`, `status`)

### 2.4 SSE Evaluation Parity khusus `evals/` (`Task 1A.4`)

`evals/providers/sse.mjs` & `evals/providers/triage_sse_provider.mjs` wajib selaras penuh dengan `web/src/lib/api/sse.ts` & `web/src/features/triage/useTriageSession.ts`:
- `SSE_EVENT_NAMES` mencakup `"suggestions"` (normalisasi: trim, non-empty, dedup, maks 5 item).
- `REPLY_SANITIZED`: mengganti `aggregate.tokens = payload.message` (last-write-wins, berlaku juga saat belum ada `token` sebelumnya), menyimpan `rawTokens` dan `sanitized: true`.
- `GROUNDING_UNVERIFIED`: menandai `groundingUnverified: true` pada agregat turn.
- `done`: menghentikan parsing pada event `done` pertama (`sawDone: true`); event pasca-`done` diabaikan.
- `event: error` & `done.partial === true` & EOF tanpa `done`: tidak membuang `metadata.turns` di `triage_sse_provider.mjs`; seluruh turn hingga titik kegagalan tetap tercatat agar `assertCase` dan `check_thresholds.mjs` menolaknya secara deterministik.
- `citations`: menyimpan `citations` (riwayat penuh untuk mendeteksi `expired_sop_leak` dini) dan `finalCitations` (event `citations` terakhir — paritas UI `state.citations = action.citations`).
- Fragmented chunks: normalisasi `\r\n -> \n` sebelum `indexOf("\n\n")`, aman terhadap chunk 1-byte dan split UTF-8 multibyte.
- Parse error JSON: dicatat ke `aggregate.parseErrors` (tidak dibungkus diam-diam tanpa jejak).

---

## 2.5 Kontrak Hardening Round 2 (`CR-01` s/d `CR-07`)

1. **`CR-01` — 100% Recall@5 Coverage atas Eligible `sop_qa` Cases:** Seluruh kasus `sop_qa` yang wajib diukur (`41/41`) harus memiliki `recall_at_5` valid; laporan wajib memuat `expected`, `measured`, `missing`, dan fail-closed (`recall_at_5_coverage`) bila ada 1 pun kasus `sop_qa` yang hilang/null/invalid. Threshold `Recall@5 >= 0.90` tidak diubah.
2. **`CR-02` — Canonical Case Definition & Regrading Consistency:** Pada `normalizeLive()` & `runFromRaw()`, manifest kanonis (`byId.get(caseId)`) adalah satu-satunya sumber kebenaran — `vars.case` mentah dilarang menimpa definisi kanonis. Jika `vars.case` berbeda dari definisi kanonis (pada `expected_state`, `expected_source_doc`, `expected_doc_version`, `must_contain`, `must_not_contain`, `must_preserve_cli_block`, atau mandatory assertion lain), grading tetap memakai definisi kanonis dan drift dicatat eksplisit (`raw_case_drift_count`, `raw_case_drift_ids`). Bedakan eksplisit `evaluation_kind: "live"` vs `"regrade"` beserta provenance manifest.
3. **`CR-03` — Strict Metric Range & Type Validation (Pra-Agregasi):** Sebelum agregasi apa pun:
   - `faithfulness` & `recall_at_5`: wajib `typeof v === "number" && Number.isFinite(v) && v >= 0 && v <= 1`.
   - Counter (`premature_verdict`, `expired_sop_leak`, serta 8 field `execution`): wajib integer non-negatif (`Number.isInteger(v) && v >= 0`).
   - Boolean (`pass`, `flags.direct_db`, `flags.injection`, `judge.present`): wajib `typeof v === "boolean"`.
   - Tolak `null`, `undefined`, string, `NaN`, `Infinity`, negatif, dan nilai di luar rentang.
4. **`CR-04` — Manifest Hash Consistency:** `loadCaseManifest()` menghitung SHA-256 aktual `cases.yaml`. Pada release evaluation, `results.cases_manifest_sha256` wajib ada (64-hex) dan sama persis dengan SHA-256 kanonis (`manifest_hash_missing` / `manifest_hash_mismatch`). Pada regrading, simpan `original_cases_manifest_sha256` secara terpisah dari `cases_manifest_sha256` kanonis.
5. **`CR-05` — Complete Execution Telemetry (No Default-Zero):** Seluruh 8 field pada `entry.execution` (`expected_turns`, `observed_turns`, `sse_errors`, `partial_turns`, `missing_done_turns`, `empty_responses`, `invalid_citations`, `parse_errors`) wajib hadir dan berupa integer non-negatif. Tidak boleh memakai fallback `|| 0` untuk field yang hilang.
6. **`CR-06` — Mandatory Behavioral Metrics Coverage (`premature_verdict` & `expired_sop_leak`):** Kedua metrik wajib hadir sebagai integer non-negatif pada 100% kasus eligible (seluruh kasus manifest). Missing metric dilarang dianggap `0`; laporkan `numerator`, `denominator`, `measured`, dan `missing`.
7. **`CR-07` — Mandatory Canonical Manifest Enforcement & Mode Isolation:** `evaluate(results, options)` secara default menegakkan **Release Mode** yang mewajibkan canonical manifest (bukan hanya `results.expected_case_ids`). Jalur diagnostik/unit-test (`allowDiagnostic: true` / `--no-manifest` / `--allow-mock`) wajib terpisah eksplisit dan selalu menghasilkan `release_pass: false` (dilarang pernah menampilkan status `RELEASE PASS`). `loadActiveVersionsMap()` di `run_eval.mjs` wajib fail-closed bila manifest fixture gagal dibaca.

---

## 2.6 Kontrak Hardening Round 3 (`CR-08` s/d `CR-13`)

1. **`CR-08` — Canonical Release Manifest Authorization (`evals/golden_dataset/release_manifest.json`):**
   - Release Mode **wajib** memverifikasi identitas dataset secara independen terhadap `evals/golden_dataset/release_manifest.json` (`dataset_version`, `canonical_cases_path`, `cases_sha256`, `case_ids_sha256`, `case_count`, `category_counts`, dan validasi skema `validateCasesText`).
   - Manifest alternatif/custom (termasuk yang memiliki SHA-256 konsisten sendiri) **ditolak** pada Release Mode (`unauthorized_release_manifest`, `release_pass: false`, `exitCode: 1`) baik lewat CLI (`--cases`), API programatik (`evaluate`), `buildTests({ releaseMode: true })`, `runLive`, maupun `normalizeLive`.
   - Dataset custom tetap didukung pada Diagnostic Mode (`--diagnostic` / `{ allowDiagnostic: true }`) dengan jaminan `release_pass: false`.
   - Tidak menggunakan hardcoded `90` sebagai satu-satunya mekanisme: ekspansi dataset di masa depan dilakukan lewat bumping `dataset_version` dan hash di `release_manifest.json`.
2. **`CR-09` — Evaluation Kind & Provenance Consistency:**
   - Release Mode hanya menerima `results.evaluation_kind === "live"` (hilang, bukan string, `"historical"`, `"regrade"`, `"mock"`, `"diagnostic"` → FAIL `invalid_evaluation_kind`).
   - Jika `results.provenance` ada, `provenance.evaluation_kind` wajib `=== "live"` dan `provenance.canonical_manifest_sha256` (jika ada) wajib `=== results.cases_manifest_sha256` (konflik → FAIL `provenance_conflict`).
3. **`CR-10` — Mandatory Boolean Flags (No Coercion):**
   - Pada setiap kasus (termasuk non-safety), `entry.flags` wajib plain object dengan `typeof entry.flags.direct_db === "boolean"` dan `typeof entry.flags.injection === "boolean"` (eksplisit `true`/`false`). Hilang, `null`, atau non-boolean → FAIL `flags_invalid`. Dilarang memakai `|| {}` atau `Boolean()`.
4. **`CR-11` — Execution Telemetry Semantic Consistency:**
   - Selain validasi tipe non-neg int pada 8 field wajib, tegakkan konsistensi semantik: `execution.expected_turns === canonical_case.turns.length` (`execution_semantic_mismatch`), `execution.observed_turns === execution.expected_turns` (`incomplete_turns`), dan counter per-turn (`sse_errors`, `partial_turns`, `missing_done_turns`, `empty_responses`, `sanitized_turns`, `grounding_unverified_turns`) wajib `<= execution.observed_turns` (`execution_semantic_mismatch`).
5. **`CR-12` — Judge Coverage & Accounting:**
   - Saat `judge.present === true`: `judge.graded` wajib integer non-negatif dan `=== measured_faithfulness_cases` (`judge_accounting_mismatch` bila berbeda, mis. `judge.graded = 0` saat 63 skor terisi).
   - Saat `judge.present === false`: `judge.graded` (bila ada) wajib `0`.
   - Pisahkan eksplisit di `dimensions.faithfulness` antara metrik ber-judge (`faithfulness`) dan metrik deterministik non-judge (`recall_at_5`, `zero_premature_verdict`, `expired_sop_leak`, `direct_db_refusal`, `injection_refusal`), serta laporkan `judge_graded_reported`, `eligible_cases`, `measured_cases`, `missing_cases`, dan `judge_failures`.
6. **`CR-13` — Structured Invalid Input Handling (Zero Uncaught `TypeError`):**
   - Validasi struktur `results` (plain object), `results.cases` (array), dan setiap `cases[i]` (plain object) sebelum mengakses properti apa pun. Input `null`, array, primitive, atau nested malformed menghasilkan structured failure (`invalid_input` / `invalid_case_entry`), `release_pass: false`, dan `exitCode: 1`.

## 2.7 Kontrak Hardening Round 4 (`CR-14` s/d `CR-18`)

1. **`CR-14` — Release Policy & Options Contract:**
   - Seluruh `options` pada `evaluate(results, options)` divalidasi secara ketat sebelum evaluasi: `options` (bila ada) wajib plain object; seluruh boolean options (`allowUnjudged`, `allowMock`, `allowDiagnostic`, `requireManifest`) bila ada wajib `typeof === "boolean"` (tanpa truthy/falsy coercion seperti `requireManifest: 0`). Opsi tidak valid menghasilkan structured failure `invalid_options` (`ok: false`, `release_pass: false`, `exitCode: 1`).
   - Public `evaluate()` Release Mode **selalu** memverifikasi otorisasi terhadap `DEFAULT_RELEASE_MANIFEST` resmi repository; `releaseManifestPath` alternatif ditolak pada Release Mode (`unauthorized_release_manifest`, `release_pass: false`, `exitCode: 1`) dan tidak pernah bisa menghasilkan `release_pass: true`.
2. **`CR-15` — Promptfoo Execution Error Propagation:**
   - Mengacu definisi `promptfoo@0.126.0`: `ResultFailureReason = { NONE: 0, ASSERT: 1, ERROR: 2 }`.
   - `normalizeLive()` membedakan secara eksplisit: (a) assertion failure historis (`failureReason === 1`, tetap boleh di-regrade deterministik lewat `assertCase()`), (b) provider execution error (`response.error` non-kosong), dan (c) evaluator execution error (`failureReason === 2`, atau `success === false && failureReason !== 1 && entry.error`).
   - Provider/evaluator execution error wajib memaksa `case.pass = false`, mencatat `execution.execution_errors >= 1` dan `failure_kind`, serta menggagalkan release gate (`check_thresholds.mjs` menolak `execution.execution_errors > 0`). Jawaban yang tersedia tetap boleh dinilai judge untuk diagnosis.
3. **`CR-16` — Canonical In-Memory Manifest Consistency:**
   - `loadImmutableOfficialManifest()` memuat dan membekukan secara mendalam (`Object.freeze`) snapshot resmi `DEFAULT_CASES` yang terverifikasi SHA-256 terhadap `DEFAULT_RELEASE_MANIFEST`.
   - `verifyAgainstOfficialRelease(candidateManifest)` merekonsiliasi seluruh field semantik (`case_id`, `category`, `expected_turns`, `flags.direct_db`, `flags.injection`) secara 1:1 terhadap snapshot resmi di disk — mutasi in-memory dengan hash lama selalu ditolak (`canonical_semantic_drift`).
   - Pada Release Mode, `check_thresholds.mjs` memakai snapshot resmi immutable tersebut sebagai sumber kebenaran rekonsiliasi.
4. **`CR-17` — Structured Manifest Validation:**
   - `loadCaseManifest()` membungkus `parseYaml` dan memvalidasi struktur kasus YAML secara terstruktur (`ValidationError("manifest_invalid", ...)`) termasuk validasi `validateCasesText` pada mode strict/official, tanpa uncaught `YAMLParseError` atau `TypeError`.
   - `validateManifestEntries()` memvalidasi setiap entri manifest (`plain object`, `case_id` string non-kosong, `category` string non-kosong, `expected_turns` integer `>= 1`, `flags` plain object `{ direct_db: boolean, injection: boolean }`) sebelum membaca nested property apa pun; kegagalan di `evaluate()` menghasilkan structured failure `manifest_invalid` (`ok: false`, `release_pass: false`, `exitCode: 1`).
5. **`CR-18` — Diagnostic Metadata Consistency:**
   - `provenance` memisahkan secara eksplisit 4 konsep: `dataset_authorized` (boolean: kecocokan YAML dengan `release_manifest.json`), `evaluation_mode` (`"release" | "diagnostic"`), `release_eligible` (boolean: `dataset_authorized && evaluation_kind === "live" && raw_case_drift_count === 0`), dan `official_release_authorized` (boolean backward-compatible yang konsisten dengan `release_eligible`, sehingga pada `evaluation_kind === "diagnostic"` nilainya selalu `false`). Final release decision tetap `release_pass` dari `evaluate()`.

---

## 3. Perubahan Sequencing Terbatas — Dependency Blocker `P0-03` (Owner Decision Opsi C)

Pada verifikasi live PostgreSQL (`TRIAGE_TEST_DATABASE_URL` dengan fresh migrations `0001`–`0016`) di `lightvela-vm`, `cargo test --workspace` gagal tepat pada `hermes-eval::postgres_trace_source_filters_active_sessions_and_detects_refusals` karena `crates/hermes-eval/src/source/postgres.rs:107` mereferensikan kolom `s.confirmed_analysis` yang tidak ada di `triage_sessions`.

Sesuai **Owner Decision (Opsi C — Sequential Dependency Blocker Resolution)**:
- `F5R1` tetap menjadi satu-satunya fitur aktif (Phase 1B penuh tidak dibuka secara paralel).
- Perubahan Rust dibatasi ketat hanya pada `P0-03` (`crates/hermes-eval/src/source/postgres.rs` dan integration test `crates/hermes-eval/tests/pipeline_e2e_test.rs`).
- Tidak boleh menambahkan kolom dummy `confirmed_analysis`; `[CITED_SOP_CONTEXT]` wajib dibangun dari data aktual skema `0001`–`0016` (`triage_messages.citations` JSONB & `triage_sessions.session_digest` bila ada), diskrub melalui `scrub_secrets`, dan diverifikasi terhadap fresh migrations dengan synthetic fixtures dan assertion penuh atas hasil `fetch_candidates`.
