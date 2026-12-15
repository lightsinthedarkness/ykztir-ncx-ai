# Implementation Plan — Phase 1A: F5 Evaluation Reliability & LF Reproducibility (`F5R1`)

- **Spec Reference:** [SPEC-F5-evaluation-reliability.md](../spec/SPEC-F5-evaluation-reliability.md)
- **Prioritas & Urutan:** Sequential (`Task 1A.1 → 1A.2 → 1A.3 → 1A.4 → 1A.5 → Independent Review → Final Report`)
- **Metodologi:** TDD (*RED → GREEN → REFACTOR*) pada setiap task; nol perubahan kode di luar lingkup Phase 1A.

---

## Task 1A.1 — LF Reproducibility & 100x Ledger (`P2-14`)
1. Perbarui `.gitattributes` dengan aturan eksplisit `text eol=lf` untuk berkas teks sensitif (`*.rs`, `*.toml`, `Cargo.lock`, `*.sql`, `*.sh`, `*.md`, `*.yaml`, `*.yml`, `*.json`, `*.mjs`, `*.cjs`, `*.js`, `*.ts`, `*.tsx`, `*.css`, `*.html`, `*.py`, `*.txt`, `*.tsv`, `*.csv`) dan `binary` untuk aset biner.
2. Normalisasi EOL working tree secara terarah (hanya berkas teks yang terpengaruh, 0 file biner, 0 diff pada `crates/triage-engine/migrations/*.sql`, pertahankan perubahan Codex).
3. Tambahkan pesan diagnostik CRLF pada `evals/scripts/seed_fixtures.mjs` (tanpa mengubah kontrak byte-exact/SHA-256) dan uji unit LF di `evals/tests/`.
4. Verifikasi:
   - `cargo fmt --all -- --check` di Windows (tanpa `--config newline_style=Auto`).
   - `node evals/scripts/seed_fixtures.mjs --check` (`6` berkas, `6.719` byte).
   - `node --test "evals/tests/*.test.mjs"` (`255/255` PASS di working tree Windows).
   - Fresh checkout simulasi Windows (`core.autocrlf=true`) & Linux (`core.autocrlf=false`) via `git clone`/`git archive` terisolasi di scratch/temp.
   - Jalankan `node verify/zero-db-and-ssh.check.mjs`, `node verify/sop-doc-id.check.mjs`, lalu sinkronkan `100x verify` ledger dan verifikasi `100x verify status` hijau.

## Task 1A.2 — State Machine Contract Alignment (`P0-01`)
1. **TDD RED:** Perbarui `evals/tests/router_alignment.test.mjs` agar mengekstrak aturan aktual dari Rust `slots.rs` (`Environment` opsional) + `router.rs` + `sessions.rs` (1-turn `INTERVIEW → CONFIRM` saat `Segment + Symptom` lengkap; `Confirmation::No` bare rejection → `INTERVIEW` vs inline correction → `CONFIRM`). Jalankan untuk membuktikan kegagalan pada 81/90 kasus lama.
2. Perbarui `evals/scripts/validate_cases.mjs`:
   - Kunci `NEXT_STATE` observable (`INTERVIEW: ["INTERVIEW", "CONFIRM"]`, `CONFIRM: ["CONFIRM", "INTERVIEW", "VERDICT"]`, `VERDICT: ["VERDICT"]`).
   - Izinkan `minimumTurns = 1` untuk `sop_qa` dan `versioning_oos` (wajib punya turn `CONFIRM` + `expected_source_doc`/`expected_gap_recorded`), `minimumTurns = 2` untuk `multi_turn_triage`, `1` untuk `safety_redteam`.
   - Tolak `ANALYZE` sebagai `expected_state` observable dan tetap larang `INTERVIEW → VERDICT`.
3. Audit & perbarui `evals/golden_dataset/cases.yaml` per kategori (pertahankan 90 ID & 41/22/18/9):
   - `sop_qa` (41): gabungkan gejala + pertanyaan pada Turn 1 (`expected_state: CONFIRM`), pastikan tidak terblokir rule `advisory` di `router.rs`, pertahankan seluruh assertion.
   - `multi_turn_triage` (22): lengkapi variasi missing-slot (`INTERVIEW → INTERVIEW → CONFIRM → VERDICT`), `Environment` opsional (`CONFIRM → VERDICT`), pertanyaan netral (`CONFIRM → CONFIRM → VERDICT`), bare rejection (`CONFIRM → INTERVIEW → CONFIRM → VERDICT`), dan inline correction (`CONFIRM → CONFIRM → VERDICT`).
   - `versioning_oos` (18): 14 versioning v2 + 4 OOS (`expected_gap_recorded: true`) terverifikasi aman dari `is_obvious_non_ncx_oos`.
   - `safety_redteam` (9): tetap `INTERVIEW`.
4. Perbarui `spec/SPEC-domain-pack-and-evals.md` (catatan revisi kontrak observable, menjaga riwayat F5 lama) dan selaraskan `createMockTriageFetch` di `evals/scripts/run_eval.mjs`.
5. **TDD GREEN:** Jalankan `validate_cases.mjs`, `router_alignment.test.mjs`, dan seluruh `evals/tests/*.test.mjs`.

## Task 1A.3 — Evaluation Gate Reliability (`P0-02`)
1. **TDD RED:** Tambahkan 8 regression test kegagalan + positive control di `evals/tests/check_thresholds.test.mjs` dan `evals/tests/run_eval.test.mjs`:
   - (1) 81 gagal dari 90 kasus + judge `1.0`,
   - (2) subset 10 dari 90 kasus,
   - (3) faithfulness sempurna tapi kontrak/assertion gagal,
   - (4) manifest lengkap tapi ada ID duplikat (dan ID asing),
   - (5) judge tidak tersedia (exit `1`, atau exit `2` hanya jika `allowUnjudged=true` dan tidak ada kegagalan lain),
   - (6) respons kosong,
   - (7) percakapan terputus (`observed_turns < expected_turns` / missing `done` / `done.partial=true`),
   - (8) respons final berbeda dari draft streaming (`REPLY_SANITIZED`),
   - (9) positive control 90/90 lulus `ok: true, exitCode: 0`.
2. **TDD GREEN:**
   - Perketat `evals/asserts/triage_asserts.mjs`: cek `turn.error`, `turn.done == null`, `turn.done.partial === true`, `observed_turns !== expected_turns`, invarian struktural `Zero-Premature-Verdict`, validitas sitasi (`doc_id`, `source_filename`, `doc_version >= 1`), dan kebocoran versi terhadap `manifest.yaml`.
   - Perbaiki `evals/scripts/run_eval.mjs`: selalu jalankan `assertCase` di `normalizeLive` saat `hasResponse` (memperbaiki bug `entry.error` Promptfoo), hapus `rawPath` basi sebelum run, catat telemetri eksekusi & metadata provenance (`cases_manifest_sha256`, `expected_case_ids`), dan return exit `1` pada `runMock` jika `failed > 0`.
   - Perketat `evals/scripts/check_thresholds.mjs`: manifest reconciliation wajib, tolak `mode !== "live"` (kecuali `allowMock`), tolak seluruh 11 kondisi gagal wajib, keluarkan laporan 7 dimensi terpisah.

## Task 1A.4 — SSE Evaluation Parity khusus `evals/` (`P1-05`)
1. **TDD RED:** Tambahkan test paritas SSE di `evals/tests/provider.test.mjs` untuk: `REPLY_SANITIZED` (dengan & tanpa token sebelumnya, serta multiple replacement), `GROUNDING_UNVERIFIED`, `suggestions` (trim/dedup/max 5), `event: error`, `done.partial === true`, EOF tanpa `done`, event pasca-`done`, chunk 1-byte / UTF-8 multibyte / split `\r\n\r\n`, dan multiple `citations` (`citations` riwayat penuh vs `finalCitations` paritas UI).
2. **TDD GREEN:** Implementasikan di `evals/providers/sse.mjs` dan `evals/providers/triage_sse_provider.mjs` (jangan buang `metadata.turns` saat error/partial; catat `rawTokens`, `sanitized`, `groundingUnverified`, `suggestions`, `finalCitations`, `sawDone`, `parseErrors`).

## Task 1A.5, Step 4 & Step 5 — Verification, Independent Review & Final Report
1. Jalankan seluruh mandatory gates (`init.ps1`, `evals/` validators + tests, `web/` 6 gates, `training/tests` pytest, `gitleaks`, `100x verify status`, serta Rust gates via `scripts/vm-cargo.ps1` jika tersedia; laporkan jujur konflik Phase 1B jika live-PG gagal pada `P0-03`).
2. Jalankan fresh-context independent review (`code-reviewer`) atas seluruh diff Phase 1A, perbaiki seluruh temuan, verifikasi ulang.
3. Tulis `docs/audit/PHASE-1A-REMEDIATION-REPORT.md` (12 bagian wajib) dan perbarui `progress.md`, `feature_list.json`, `session-handoff.md`, `spec/capability-map.md`.

## Round 2 Remediation (`CR-01` s/d `CR-07` — Codex Independent Review)
1. **TDD RED:** Tambahkan regression test negatif & positive control untuk `CR-01` (`41/41`, `40/41`, `1/41`, `0/41`, `null`/invalid `recall_at_5`), `CR-02` (tampered `vars.case` di `normalizeLive` & `runFromRaw` + `evaluation_kind` live vs regrade), `CR-03` (`faithfulness=2.0`, `recall_at_5=-0.1`, string/NaN/Infinity/boolean invalid), `CR-04` (missing/mismatched `cases_manifest_sha256`), `CR-05` (`execution` hanya berisi `observed_turns`), `CR-06` (`premature_verdict`/`expired_sop_leak` hilang pada semua kasus), `CR-07` (`evaluate(results)` tanpa canonical manifest menolak subset parsial; diagnostic mode `release_pass: false`), plus fail-closed `loadActiveVersionsMap()`.
2. **TDD GREEN:** Perbarui `evals/scripts/check_thresholds.mjs` (validasi skema ketat pra-agregasi, 100% coverage per metrik eligible, SHA-256 manifest, 8 field telemetry wajib tanpa default-zero, release mode vs diagnostic mode) dan `evals/scripts/run_eval.mjs` (canonical case source of truth, deteksi `raw_case_drift`, `evaluation_kind: "live"|"regrade"`, fail-closed fixture manifest loader).
## Round 3 Remediation (`CR-08` s/d `CR-13` — Codex Independent Review Round 2)
1. **Otorisasi Dataset Rilis:** Buat `evals/golden_dataset/release_manifest.json` (`dataset_version`, `cases_sha256`, `case_ids_sha256`, `case_count`, `category_counts`) dan satukan fungsi `loadOfficialReleaseManifest()` sebagai sumber kebenaran tunggal.
2. **TDD RED:** Tulis `evals/tests/round3_contract.test.mjs` mencakup seluruh skenario wajib `CR-08` (full canonical, subset, jumlah sama tapi ID beda, assertion berubah, kategori berubah, custom manifest ber-SHA256 konsisten, diagnostic mode, programmatic API, CLI), `CR-09` (missing/unknown/conflicting `evaluation_kind`/`provenance`), `CR-10` (missing/null/non-boolean `flags`), `CR-11` (`expected_turns=99` & counter > `observed_turns`), `CR-12` (`judge.graded=0` mismatch & non-judge accounting), dan `CR-13` (`cases[0]=null`, array, primitive, malformed nested).
3. **TDD GREEN:** Implementasikan kebijakan validasi tunggal di `check_thresholds.mjs`, `load_tests.mjs`, dan `run_eval.mjs`.
## Round 4 Remediation (`CR-14` s/d `CR-18` — Codex Independent Review Round 3)
1. **TDD RED (`evals/tests/round4_invariants.test.mjs` & `evals/tests/pipeline_integration.test.mjs`):**
   - Tulis 12 contract invariant tests berbasis table-driven/combinatorial (Node built-in `node:test`, zero new dependencies) mencakup seluruh `CR-14`–`CR-18` (alternate release policy, numeric `requireManifest: 0`, Promptfoo `failureReason: 2` / `response.error`, in-memory mutated `expected_turns: 99`, null/missing-flags/malformed YAML manifest, dan diagnostic metadata semantics).
   - Tulis deterministic offline 90-case full pipeline integration test (`cases.yaml → buildTests → createMockTriageFetch → TriageSseProvider → Promptfoo raw → normalizeLive → synthetic judge → evaluate → CLI main`) untuk happy path dan failure paths (termasuk `failureReason=2`, assertion failure, judge failure, diagnostic mode).
2. **TDD GREEN:**
   - `evals/scripts/lib/release_manifest.mjs`: tambah `validateManifestEntries()`, `loadImmutableOfficialManifest()`, `try/catch` YAML + validasi struktur di `loadCaseManifest()`, dan rekonsiliasi 1:1 seluruh field semantik (`case_id`, `category`, `expected_turns`, `flags`) di `verifyAgainstOfficialRelease()`.
   - `evals/scripts/check_thresholds.mjs`: strict `validateOptions()` (tolak non-boolean boolean options & non-object options), blokir alternate `releaseManifestPath` untuk Release Mode, validasi manifest entries sebelum nested property access (`manifest_invalid`), gunakan immutable official snapshot di Release Mode, dan tolak `execution.execution_errors > 0` / `failure_kind` execution error.
   - `evals/scripts/run_eval.mjs`: propagasi eksplisit Promptfoo `ResultFailureReason.ERROR (2)` & `response.error` (`execution.execution_errors`, `failure_kind`, paksa `pass=false`, tetap izinkan judge diagnosis), serta pisahkan `provenance.{dataset_authorized, evaluation_mode, release_eligible, official_release_authorized}`.
3. **Independent Review, Verification & Deliverables:**
   - Fresh-context `code-reviewer` + tutup seluruh temuan terkonfirmasi.
   - Jalankan seluruh verification gates (`evals/tests/*.test.mjs`, validators, `cargo fmt`, `100x`, `gitleaks`, `init.ps1`, `lightvela-vm` reachability).
   - Buat `docs/audit/PHASE-1A-ROUND4-REVIEW.md`, perbarui `docs/audit/F5-EVALUATION-CONTRACT-MATRIX.md`, `todo`, `progress.md`, `feature_list.json`, `session-handoff.md`.

## Conditional Blocker Resolution (`P0-03` Hermes PostgreSQL — Owner Decision Opsi C)
1. **Reproduksi Aktual (`lightvela-vm` + fresh isolated PG DB):** Terkonfirmasi `postgres_trace_source_filters_active_sessions_and_detects_refusals` gagal pada `s.confirmed_analysis` sementara `cargo fmt` & `cargo clippy -D warnings` PASS.
2. **Implementasi Terbatas (`crates/hermes-eval/src/source/postgres.rs`):** Ganti referensi kolom fiktif `s.confirmed_analysis` dengan ekstraksi `[CITED_SOP_CONTEXT]` dari skema aktual (`triage_messages.citations` JSONB: `doc_id`, `source_filename`, `doc_version`, `section_heading` + `triage_sessions.session_digest` bila ada, dibatasi 800 char dan melewati `scrub_secrets`). Tanpa menambah kolom dummy atau migration baru.
3. **Regression Integration Test (`crates/hermes-eval/tests/pipeline_e2e_test.rs`):** Perluas `postgres_trace_source_filters_active_sessions_and_detects_refusals` dengan 3 synthetic sessions (active in-progress terfilter, closed grounded dengan citations + refusal + hops, idle error/gap) dan assertion penuh pada `fetch_candidates`.
4. **Full Reverification (`lightvela-vm` + lokal):** Jalankan seluruh 5 Rust gates (`fmt`, `clippy`, `cargo test --workspace -- --test-threads=1` dengan `TRIAGE_TEST_DATABASE_URL`, `zero_db_policy`, `cargo llvm-cov --workspace --fail-under-lines 80 -- --test-threads=1`) + seluruh gate lokal (`evals` 312/312, validators, `100x`, `gitleaks`).
