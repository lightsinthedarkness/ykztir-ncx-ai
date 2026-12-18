# Task Checklist — Phase 4: Dataset & Knowledge Quality (`todo-F4-dataset-knowledge-quality.md`)

- **Feature ID:** `F4-dataset-knowledge-quality`
- **Spec:** [spec/SPEC-F4-dataset-knowledge-quality.md](../spec/SPEC-F4-dataset-knowledge-quality.md)
- **Plan:** [tasks/plan-F4-dataset-knowledge-quality.md](plan-F4-dataset-knowledge-quality.md)
- **Audit:** [docs/audit/PHASE-4A-DATASET-KNOWLEDGE-AUDIT.md](../docs/audit/PHASE-4A-DATASET-KNOWLEDGE-AUDIT.md)
- **Baseline Commit:** `c6efc0f` (`main`, pasca Phase 3B)
- **Status:** `complete_uncommitted_awaiting_owner_commit_approval` — `F4.1`–`F4.5` diimplementasikan, diverifikasi, dan diaudit (`Audit A Final: APPROVED`); close-out `F4.6` selesai (`2026-12-18`). Perubahan belum di-commit, menunggu persetujuan Owner. *(Sinkronisasi pra-commit: status `feature_list.json` diperbarui ke `complete_ready_for_commit` — persetujuan commit Owner diterima; belum di-commit/push.)*
- **Bukti Akhir:** [PHASE-4B-FINAL-ACCEPTANCE.md](../docs/audit/PHASE-4B-FINAL-ACCEPTANCE.md) (memenuhi slot `F4.6` `PHASE-4B-DATASET-KNOWLEDGE-REPORT.md`), berdasarkan bukti Verifier per slice dan `Audit A Final` (`phase-4b-final-audit-a-ctx_feaefef08a6c.md`, **APPROVED**, 0 CRITICAL / 0 HIGH / 0 MEDIUM / 5 LOW / 1 INFO). Kotak yang tidak dapat dibuktikan secara literal (mis. `init.ps1`/`init.sh` verbatim, full `pytest training/tests -q` karena 13 kegagalan pre-existing di `test_uat_live_eval.py`, full `pnpm --dir web run e2e` yang butuh live UAT `:8080`, log RED/refactor terpisah yang tidak tercatat, dan tanda tangan terpisah Gate 0 / human privacy) sengaja dibiarkan `[ ]`.
- **Aturan Eksekusi (`AGENTS.md`):** Kerjakan berurutan ketat (`Gate 0` → `F4.1` → `F4.2` → `F4.3` → `F4.4` → `F4.5` → `F4.6`). Dilarang melompati slice, dilarang mengubah 90 kasus F5 / `release_manifest.json`, dilarang melemahkan `CONSTRAINTS.md`, dan dilarang mengambil keputusan kurasi atas nama Owner.

---

## Gate 0 — Phase 4A Audit & Gated Docs Approval

> **Catatan Gate 0:** `phase-4a2-audit-a-ctx_0fd2fd5ad049.md` mengembalikan `CHANGES REQUESTED` (sisa temuan `A4`/`A8`–`A12`/`N2`/`N5`–`N8` langsung ditutup selama implementasi `F4.1`–`F4.5` dan terverifikasi tertutup di `Audit A Final: APPROVED`). Tidak ada artefak persetujuan Gate 0 terpisah per dokumen di repo, dan `init.ps1`/`init.sh` tidak dapat dijalankan verbatim (Windows tanpa MSVC linker; VM tanpa `gitleaks`). Keenam kotak Gate 0 dibiarkan `[ ]` secara jujur. *(Sinkronisasi pra-commit: kotak 19–22 dicentang dengan catatan eksplisit Owner **CONDITIONAL APPROVAL** tanpa 4A.3, kotak 23 dicentang dengan catatan ekuivalen Gate-S VM+host, dan kotak 18 tetap `[ ]` karena Audit A 4A.1/4A.2 mengembalikan `CHANGES REQUESTED`, bukan `APPROVED`.)*

- [ ] Audit A ulang memverifikasi seluruh temuan `A1`–`A15` tertutup lintas 4 dokumen Phase 4A (`APPROVED`). *(dibiarkan `[ ]`: Audit A 4A.1/4A.2 mengembalikan `CHANGES REQUESTED` tanpa putaran 4A.3; temuan sisa dilipat ke `F4.1`–`F4.5` atas Owner **CONDITIONAL APPROVAL** dan terverifikasi tertutup di `Audit A Final: APPROVED` — `phase-4b-final-audit-a-ctx_feaefef08a6c.md`)*
- [x] Owner meninjau & menyetujui hasil re-validasi commit `c6efc0f` (`docs/audit/PHASE-4A-DATASET-KNOWLEDGE-AUDIT.md`). *(disetujui bersyarat — Owner **CONDITIONAL APPROVAL** tanpa 4A.3; temuan sisa dilipat ke `F4.1`–`F4.5` dan terverifikasi tertutup di `Audit A Final: APPROVED`; tanpa artefak tanda tangan dokumen terpisah)*
- [x] Gated Spec diverifikasi & disetujui (`spec/SPEC-F4-dataset-knowledge-quality.md`, termasuk keputusan eksplisit `D1`–`D8` & konfirmasi parameter default §8.3: `J_char5 >= 0.80 OR J_token >= 0.80`, default antrean aset aktif, metrik granular non-blocking, dan status terbuka probe `16-turn`). *(disetujui bersyarat — Owner **CONDITIONAL APPROVAL** tanpa 4A.3; temuan sisa dilipat ke `F4.1`–`F4.5` dan terverifikasi tertutup di `Audit A Final: APPROVED`; tanpa artefak tanda tangan dokumen terpisah)*
- [x] Staged Implementation Plan diverifikasi & disetujui (`tasks/plan-F4-dataset-knowledge-quality.md`). *(disetujui bersyarat — Owner **CONDITIONAL APPROVAL** tanpa 4A.3; temuan sisa dilipat ke `F4.1`–`F4.5` dan terverifikasi tertutup di `Audit A Final: APPROVED`; tanpa artefak tanda tangan dokumen terpisah)*
- [x] TDD Task Checklist diverifikasi & disetujui (`tasks/todo-F4-dataset-knowledge-quality.md`). *(disetujui bersyarat — Owner **CONDITIONAL APPROVAL** tanpa 4A.3; temuan sisa dilipat ke `F4.1`–`F4.5` dan terverifikasi tertutup di `Audit A Final: APPROVED`; tanpa artefak tanda tangan dokumen terpisah)*
- [x] Baseline health check lulus: `powershell -ExecutionPolicy Bypass -File .\init.ps1` (atau `./init.sh`). *(dijalankan lewat ekuivalen VM+host: rantai Gate-S lengkap lulus di `lightvela-vm` + host lokal; `init.ps1` verbatim tidak dapat dijalankan di Windows tanpa MSVC linker dan `init.sh` verbatim gagal di VM tanpa `gitleaks` — lihat [PHASE-4B-FINAL-ACCEPTANCE.md](../docs/audit/PHASE-4B-FINAL-ACCEPTANCE.md) §2 & §6.4)*

---

## Checklist Wajib Transisi Slice Bersama (`Gate-S` — Acuan Wajib Setiap Slice `F4.1`–`F4.6`)

Sebelum berpindah ke slice berikutnya, setiap slice **wajib** mengeksekusi seluruh perintah berikut dan mencatat keluaran aktualnya (tidak ditunda ke `F4.6`):
- Verifikasi akhiran `LF` untuk setiap berkas teks baru/diubah (`0` `CRLF`).
- `cargo fmt --all -- --check` (`0` diff) & `cargo clippy --workspace --all-targets -- -D warnings` (`0` warnings).
- Preflight `TRIAGE_TEST_DATABASE_URL` non-kosong pada isolated PostgreSQL + `cargo test --workspace -- --test-threads=1` (`100%` pass, `0` ignored).
- 5 focused guards: `secret_scrubber`, `input_scrub`, `asset_review_gate`, `zero_db_policy` (`3/3`), `jev_redaction`.
- `cargo llvm-cov --workspace --fail-under-lines 80 -- --test-threads=1` (`>= 80%` lines).
- `gitleaks detect --source . --redact --no-banner` (`0` leaks) & `100x verify status` (`2/2` holds).
- `CI=1 node --test evals/tests/*.test.mjs`, `validate_cases.mjs`, `validate_domain_pack.mjs`, `validate_ci.mjs .github/workflows/ci.yml`, `seed_fixtures.mjs --check` (+ `validate_holdout.mjs`, `check_holdout_isolation.mjs`, `py -3 -m pytest training/tests -q` sejak `F4.2`; + `run_eval.mjs --mock` & `--suite holdout --mock` sejak `F4.3`).
- Web gates (wajib pada `F4.4` & `F4.6`): `typecheck`, `lint`, `test:cov`, `build`, `check:bundle` (`<= 500_000` byte) + bukti ketat `largest_chunk_bytes < 500_000` (`< 500 kB`), `check:offline`, dan `pnpm --dir web run e2e` (Playwright desktop, mobile `390px`, `@axe-core/playwright` dengan fixture sintetis aman).

---

## Slice F4.1 — Closed Holdout Schema, LF Rules, Zero-Echo Validator & 3-Data-Check Isolation (`P1-11` / `D1`, `D2`, `D8`)

> **Bukti Verifier (`F4.1`):** `.gitattributes` (+2 aturan LF), `validate_holdout.mjs` (`281 L`), `check_holdout_isolation.mjs` (`280 L`), `holdout_validator.test.mjs` (`351 L`, `11` tes: RED `11` fail → GREEN `11` pass). Evals `324/324`; validators OK (`validate_cases` `90`, `validate_domain_pack` `4`, `validate_ci` `4` jobs / `9` pinned / `0` secret refs, `seed_fixtures` `6` berkas / `6,719 B`); `gitleaks` exit `0` (`280` commits, `260.28 MB`, no leaks); `100x` `2/2 holds`; VM `fmt`+`clippy` exit `0`; workspace `679 passed / 0 failed / 0 ignored`; guards `7/4/3/3/7`; `llvm-cov` exit `0` lines `84.23%` (regions `81.05%`, funcs `76.71%`). Audit B `CONDITIONAL` (`F41-B1` MEDIUM + `F41-B2` LOW fixed), Audit C `APPROVED` (`C41-F1` LOW fixed).

- [x] **RED Tests (`F4.1` — tulis tes gagal lebih dulu di `evals/tests/holdout_validator.test.mjs` & catat output gagal sebelum implementasi):**
  - [x] `rejects_invalid_namespace_exact_id_gaps_and_counts`
  - [x] `rejects_unknown_schema_keys_missing_provenance_or_invalid_manifest_policy`
  - [x] `rejects_privacy_and_secret_leaks_recursively_without_echoing_sentinels`
  - [x] `rejects_untrusted_identifiers_unknown_keys_and_malformed_parsers_without_echo_in_both_clis`
  - [x] `rejects_long_horizon_under_6_turns_missing_subtypes_or_premature_verdict`
  - [x] `rejects_short_copy_under_24_chars_wrapped_raft_and_nested_grpo_prompt_copy`
  - [x] `rejects_agent_lightning_prior_turns_history_copy_with_ordinary_id_and_shape`
  - [x] `rejects_intra_holdout_duplicates_and_enforces_0_80_or_boundary`
  - [x] `rejects_missing_training_files_and_unknown_jsonl_shapes`
  - [x] `rejects_extra_training_jsonl_files_outside_declared_inventory_and_prefix`
  - [x] `passes_valid_synthetic_holdout_fixture_with_zero_overlap`
- [x] **GREEN Implementation (`F4.1`):**
  - [x] `.gitattributes`: tambahkan `evals/holdout_dataset/** text eol=lf` dan `training/tests/** text eol=lf` untuk paritas LF lintas Windows/Linux.
  - [x] `evals/scripts/validate_holdout.mjs`: skema tertutup (`deny unknown keys`); himpunan ID eksak `OP-001..060`, `AMB-001..020`, `NOA-001..020`, `LH-001..020` (`15`/`5`/`5`/`5` per segmen); provenance awal ketat (`origin: "synthetic"`, `provenance_label: "needs_human_domain_validation"`, `human_validated: false`, `validated_by: null`); resolusi `evidence_catalog.json` (`<= 20%` legacy fixture, `>= 12` `domain_family`); aturan subtipe `operational`/`ambiguous_conflict`/`no_answer`/`long_horizon_multi_turn`; `expected_verdict_kind` hanya di turn `VERDICT`; validasi privasi rekursif `assertCleanTextRedacted` berbasis metadata tepercaya saja (hanya kode tetap, nama field milik skema, indeks numerik, nama inventaris tetap, ID tervalidasi/nomor baris — 0 potongan parser YAML/JSON, 0 raw key asing/ID cacat, 0 echo sentinel lintas CLI & tangkapan CI); hitung ulang distribusi & policy flags `holdout_manifest.json`.
  - [x] `evals/scripts/check_holdout_isolation.mjs`: 3 pemeriksaan data fail-closed atas inventaris eksplisit `11` berkas `training/data/mo_ncx_*.jsonl` + `cases.yaml` + `golden-sop-qa.json` (tolak berkas hilang, berkas `.jsonl` tambahan di luar inventaris 11 berkas termasuk nama di luar prefix `mo_ncx_*`, rusak, atau bentuk asing), ekstraksi multi-format (wrapped RAFT `Pertanyaan Engineer:\n...` + `<untrusted_log_paste>`, GRPO `prompt[]` objek `{role, content}`, SFT `messages[]`, DSPy, Agent-Lightning **top-level `prior_turns[]` [`stage3_agent_lightning_bridge.py:59–67`]** + `spans[].input`, BGE-M3 `query`/`pos[]`/`neg[]`, golden turns), kesamaan eksak ternormalisasi tanpa batas `< 24` char, near-dup `J_char5 >= 0.80 || J_token >= 0.80` lintas korpus & intra-holdout, dengan diagnostik zero-echo hanya memakai metadata tepercaya (0 potongan parser, 0 raw untrusted ID/key).
- [x] **REFACTOR & Re-Verify (`F4.1`):** Rapikan helper normalisasi, ekstraktor format & diagnostik anti-echo, lalu jalankan ulang seluruh tes `F4.1`.
- [x] **Slice F4.1 DoD — `Gate-S`, Review, Adversarial Audit & Per-Slice Evidence:**
  - [x] `CI=1 node --test evals/tests/holdout_validator.test.mjs` PASS (0 failed)
  - [x] Seluruh **`Gate-S`** dijalankan (LF, `fmt`, `clippy`, preflight non-empty `TRIAGE_TEST_DATABASE_URL` + `cargo test --workspace`, 5 focused guards incl. `zero_db_policy` `3/3`, `llvm-cov >= 80%`, `gitleaks`, `100x`, `CI=1` evals + validators) & bukti keluaran aktual tercatat per slice.
  - [x] Diff review & adversarial audit selesai (0 error) sebelum lanjut ke `F4.2`.

---

## Slice F4.2 — Frozen Evidence Catalog, 120-Case Holdout Authoring, Manifest, CI & Static Code Guard (`P1-11` / `D1`–`D3`, `D8`)

> **Bukti Verifier (`F4.2`):** `evidence_catalog.json` (`557 L`/`21,602 B`), `cases.yaml` (`3,682 L`), `holdout_manifest.json` (`48 L`, digest pasca-fix: `cases` `c84df8dd...`, `case_ids` `9248ab41...`, `catalog` `07c6743d...`), `holdout_isolation.test.mjs` (`86 L`, `3` tes), `training/tests/test_holdout_isolation.py` (`188 L`, `2/2` PASS), `.github/workflows/ci.yml` (`+4` baris). `validate_holdout.mjs` → `case_count=120`; `check_holdout_isolation.mjs` → `overlap=0`; evals `327/327`; 3 hash F5 identik; VM `fmt`+`clippy` `0`, workspace `679 passed`, guards `7/4/3/7` + `zero_db 3/3`, `llvm-cov` `84.23%`. Audit B `CONDITIONAL` (`F42-B1` MEDIUM + `F42-B2`/`F42-B3` LOW fixed), Audit C `CONDITIONAL` (`C42-F1` MEDIUM + `C42-F4` LOW fixed). Catatan: full `pytest training/tests -q` = `37 passed, 13 failed` (13 kegagalan pre-existing di `test_uat_live_eval.py`); bukti RED pra-implementasi & tanda tangan checklist privasi manusia terpisah tidak tercatat.

- [ ] **RED Tests (`F4.2` — tulis tes gagal lebih dulu & catat output gagal sebelum menulis katalog/dataset/CI):** *(kelima tes bernama ada & lulus — `holdout_isolation.test.mjs` `3/3`, `test_holdout_isolation.py` `2/2`; dibiarkan `[ ]` karena log kegagalan RED pra-implementasi tidak tercatat dalam bukti Verifier/laporan §2)*
  - [x] `evals/tests/holdout_isolation.test.mjs`: `holdout_120_cases_pass_schema_catalog_subtypes_and_manifest`
  - [x] `evals/tests/holdout_isolation.test.mjs`: `holdout_has_zero_overlap_with_all_11_training_files_and_golden`
  - [x] `evals/tests/holdout_isolation.test.mjs`: `training_pipeline_never_references_holdout_dataset_and_catches_injected_builder_ref`
  - [x] `training/tests/test_holdout_isolation.py`: `test_training_scripts_and_loaders_never_reference_holdout_dataset`
  - [x] `training/tests/test_holdout_isolation.py`: `test_training_guard_rejects_missing_renamed_or_injected_holdout_reference`
- [x] **GREEN Implementation (`F4.2`):**
  - [x] `evals/holdout_dataset/evidence_catalog.json`: susun katalog bukti sintetis beku ber-LF (`>= 12` `domain_family` lintas 4 segmen, `effective_window`, `approved_versions`, `chunk_id`, `section_heading`, `content_sha256` sintetis/ter-sanitasi).
  - [x] `evals/holdout_dataset/cases.yaml`: susun tepat `120` kasus sintetis ber-LF (`OP-001..060`, `AMB-001..020`, `NOA-001..020`, `LH-001..020`, `15`/`5`/`5`/`5` per segmen, `<= 20%` legacy fixture, subtipe lengkap termasuk klarifikasi/refusal/SOP-gap/konflik/A→B→A/koreksi/keputusan akhir, `origin: "synthetic"`, `provenance_label: "needs_human_domain_validation"`, `human_validated: false`, `validated_by: null`, `holdout_only: true`, `allow_training: false`).
  - [x] `evals/holdout_dataset/holdout_manifest.json`: catat `schema_version: 1`, `holdout_only: true`, `allow_training: false`, 3 hash SHA-256 (`cases_sha256`, `case_ids_sha256`, `evidence_catalog_sha256`), distribusi terhitung, peran `governance` (`responsible_author`, `independent_adjudicator`, `frozen_source_mapping`), dan `exposed_case_replacement_policy`.
  - [x] `training/tests/test_holdout_isolation.py`: penjaga kode statis ber-LF yang memindai seluruh skrip/loader/konfigurasi di `training/` (pengecualian sempit hanya untuk dirinya sendiri) dan menegakkan allowlist input loader.
  - [x] `.github/workflows/ci.yml`: tambahkan step `node evals/scripts/validate_holdout.mjs` dan `node evals/scripts/check_holdout_isolation.mjs` pada job `evals-schema` (0 `continue-on-error`, 0 `secrets.*`).
  - [x] Pastikan `evals/golden_dataset/cases.yaml` (`12d19241...`), `case_ids_sha256` (`f769270b...`), dan `evals/golden_dataset/release_manifest.json` (`39e215fd...`) **0 byte berubah**.
- [ ] **REFACTOR, Manual Privacy Review & Pre-Staging Scan (`F4.2`):** *(scan otomatis lulus — `gitleaks` `0`, `validate_holdout` `120`, `check_holdout_isolation` `0`, zero-echo & audit privasi string bersih; dibiarkan `[ ]` karena tidak ada artefak checklist tinjauan privasi manusia bertanda tangan terpisah dan `human_validated: false` — lihat laporan §6.6)*
  - [ ] Verifikasi provenance sintetis 100%, selesaikan checklist tinjauan privasi manusia (bebas nama pelanggan/karyawan/hostname nyata), dan jalankan scan working-tree (`gitleaks` + `validate_holdout.mjs` + `check_holdout_isolation.mjs` zero-echo pada tangkapan CLI/CI) sebelum `git add`. *(dibiarkan `[ ]`: scan otomatis lulus, namun tidak ada artefak checklist privasi manusia bertanda tangan terpisah — laporan §6.6)*
- [x] **Slice F4.2 DoD — `Gate-S`, Review, Adversarial Audit & Per-Slice Evidence:** *(Gate-S in-scope + Audit B/C + `fix1` selesai & terverifikasi di `Audit A Final: APPROVED`; pengecualian pre-existing full `pytest training/tests` dicatat pada sub-item baris 89 — lihat laporan §2 & §6.1)*
  - [ ] `node evals/scripts/validate_holdout.mjs` (`cases=120`), `node evals/scripts/check_holdout_isolation.mjs` (`overlap=0`), `node evals/scripts/validate_ci.mjs .github/workflows/ci.yml`, dan `py -3 -m pytest training/tests -q` PASS. *(dibiarkan `[ ]`: ketiga validator & `pytest` guard `test_holdout_isolation.py` `2/2` PASS, tetapi full `pytest training/tests -q` = `37 passed / 13 failed` karena 13 kegagalan pre-existing di `test_uat_live_eval.py` pada `c6efc0f` — laporan §6.1)*
  - [x] Seluruh **`Gate-S`** dijalankan (LF, `fmt`, `clippy`, preflight non-empty `TRIAGE_TEST_DATABASE_URL` + `cargo test --workspace`, 5 focused guards incl. `zero_db_policy` `3/3`, `llvm-cov >= 80%`, `gitleaks`, `100x`, `CI=1` evals + validators) & bukti keluaran aktual tercatat per slice.
  - [x] Diff review & adversarial audit selesai (0 error) sebelum lanjut ke `F4.3`.

---

## Slice F4.3 — Additive Granular Retrieval Metrics, Suite Path Isolation & Holdout Mock/Report (`P1-11` / `D3`, `D4`)

> **Bukti Verifier (`F4.3`):** `7` berkas tracked (`+383/−67`, termasuk migrasi fixture `N6` `run_eval.test.mjs:172–199`) + `granular_metrics.mjs` (`149 L`) + `granular_metrics.test.mjs` (`378 L`, `12` tes: RED `13` → GREEN `12/12`). Evals `340/340`; `run_eval.mjs --mock` `90` kasus `0` failed; `--suite holdout --mock` `120` kasus `0` failed di `evals/results/holdout/` (`release_pass=false`, `evaluation_kind=mock/diagnostic`, `release_eligible=false`); `check_thresholds.mjs --suite holdout` → `OK DIAGNOSTIC holdout cases=120 release_pass=false`. VM `fmt`+`clippy` `0`, workspace `679 passed`, guards `7/4/3/3/7`, `llvm-cov` `84.24%` lines (regions `81.05%`, funcs `76.73%`). Audit B `APPROVED` (0 HIGH/0 MEDIUM, 3 LOW opsional), Audit C `APPROVED` (LOW/INFO). Catatan: pas refactor terpisah tidak tercatat dan full `pytest training/tests` menyertakan 13 kegagalan pre-existing di `test_uat_live_eval.py`.

- [x] **RED Tests (`F4.3` — tulis tes gagal lebih dulu di `evals/tests/granular_metrics.test.mjs` & catat output gagal):**
  - [x] `computes_exact_chunk_recall_precision_mrr_ndcg_at_5`
  - [x] `ndcg_never_exceeds_one_with_wrong_section_same_doc_or_grade1_target`
  - [x] `ndcg_handles_competing_targets_and_rank_ordering_without_clamping`
  - [x] `rejects_wrong_chunk_id_stale_or_future_version_and_substring_heading`
  - [x] `does_not_promote_rank_6_hit_after_top5_duplicate_and_penalizes_missing_turns`
  - [x] `marks_text_coverage_unmeasured_on_truncated_or_missing_passage_and_labels_citation_proxy`
  - [x] `integrates_into_7_dimension_report_without_breaking_f5`
  - [x] `holdout_mock_run_outputs_separate_json_and_md_with_120_complete_cases_segment_breakdown_and_positive_negative_scores`
  - [x] `holdout_mock_and_thresholds_fail_closed_on_missing_or_malformed_results`
  - [x] `f5_three_hashes_unchanged_and_bidirectional_path_and_release_mode_isolation`
  - [x] `rejects_inherited_promptfoo_config_dir_relative_cases_alias_and_stale_regrade_digest`
  - [x] `fails_case_when_forbidden_citation_appears_on_must_have_zero_citations_turn_across_mock_live_and_regrade`
- [x] **GREEN Implementation (`F4.3`):**
  - [x] `evals/scripts/lib/granular_metrics.mjs`: implementasikan identitas dokumen eksak, `approved_versions`, presedensi ketat `chunk_id` + fallback exact normalized heading (tanpa substring), potong Top-5 sebelum deduplikasi, penugasan 1-ke-1 satu skala relevansi tanpa clamping (`partial_doc_only_hits_at_5` diagnostik), penalti turn hilang pada penyebut, `context_recall_citation_proxy` berlabel proxy di live & mock vs `context_recall_text: null` saat `truncated`/tanpa passage, dan agregasi keseluruhan + per segmen + per kategori sesuai `SPEC-F4 D4`.
  - [x] `evals/asserts/triage_asserts.mjs`: tambahkan penegakan `turnDef.must_have_zero_citations === true` dengan memeriksa seluruh event sitasi turn (gabungan `turn.citations[]` dan `turn.finalCitations`), gagal deterministik `{ pass: false, score: 0 }` saat ada hit sitasi terlarang secara seragam pada mock (`run_eval.mjs:471`), live (`load_tests.mjs` + `normalizeLive`), dan regrade (`runFromRaw` → `normalizeLive`).
  - [x] `evals/scripts/run_eval.mjs`: isolasi penuh path holdout di `evals/results/holdout/{holdout-latest.{json,md},holdout-live-raw.json,.promptfoo/,holdout-regrade.{json,md}}`; tolak/timpa `PROMPTFOO_CONFIG_DIR` warisan **sebelum** operasi filesystem apa pun pada kedua arah; resolusi `--cases` relatif sekali ke satu path absolut kanonis yang sama untuk validasi & child `cwd: evals/` (`load_tests.mjs:51–55`); tegakkan canonical path containment termasuk alias sebelum mutasi FS; definisikan eksplisit `raw.cases_manifest_sha256` = SHA-256 byte `cases.yaml` dan wajibkan KEDUANYA (digest byte `cases.yaml` eksak + ID kanonis, tolak digest hilang/basi meski ID tetap sama) pada `--from-raw`/regrade; paksa `TRIAGE_EVAL_DIAGNOSTIC=1` hanya untuk holdout setelah validasi `holdout_manifest.json`; perluas `hitsFor` & `runMock` (termasuk `segment`, `granular_retrieval`, fault injection positif/negatif termasuk `injectForbiddenCitation`, penulisan JSON + Markdown terpisah, banner `needs_human_domain_validation` + disclaimer mock plumbing ≠ kualitas live); kembalikan exit code `1` pada `main()` bila `failed > 0` atau jumlah kasus `!= expected`.
  - [x] `evals/scripts/check_thresholds.mjs`: tambahkan sub-objek aditif `dimensions.retrieval_quality.granular` (non-blocking) tanpa mengubah 6 ambang wajib atau Release Mode F5; tambahkan `--suite holdout` yang memverifikasi tepat `120` kasus terhadap `holdout_manifest.json`, gagal fail-closed atas hasil hilang/rusak, dan selalu menetapkan `release_pass: false`.
  - [x] `evals/README.md`: dokumentasikan holdout 120 kasus, katalog bukti, 3 data checks + 1 code guard, 5 metrik retrieval granular, pemisahan mock plumbing vs kualitas live, dan status terbuka probe 16-turn.
- [x] **REFACTOR & Re-Verify (`F4.3`):** Rapikan helper metrik/isolasi path & jalankan ulang seluruh test suite `evals/`. *(helper modular `granular_metrics.mjs` `149 L` & isolasi path rapi — Audit B & Audit C `APPROVED` 0 HIGH/0 MEDIUM; seluruh suite `evals/` lulus ulang `340/340` — laporan §2)*
- [x] **Slice F4.3 DoD — `Gate-S`, Review, Adversarial Audit & Per-Slice Evidence:** *(Gate-S in-scope + `run_eval --mock` `90/90` & holdout `120/120` + Audit B `APPROVED` + Audit C `APPROVED` selesai; pengecualian pre-existing full `pytest training/tests` dicatat pada sub-item baris 121 — lihat laporan §2 & §6.1)*
  - [x] `node evals/scripts/run_eval.mjs --mock` (`cases=90 failed=0`) & `node evals/scripts/run_eval.mjs --suite holdout --mock` (`cases=120 failed=0`, output JSON+MD terpisah di `evals/results/holdout/`) PASS.
  - [ ] Seluruh **`Gate-S`** dijalankan (LF, `fmt`, `clippy`, preflight non-empty `TRIAGE_TEST_DATABASE_URL` + `cargo test --workspace`, 5 focused guards incl. `zero_db_policy` `3/3`, `llvm-cov >= 80%`, `gitleaks`, `100x`, `CI=1` evals + validators + `pytest training/tests`) & bukti keluaran aktual tercatat per slice. *(dibiarkan `[ ]`: seluruh Gate-S Rust/VM `679/679`, `llvm-cov` `84.24%`, guards `7/4/3/3/7`, `gitleaks` `0`, `100x` `2/2`, evals `340/340` PASS, tetapi full `pytest training/tests` menyertakan 13 kegagalan pre-existing di `test_uat_live_eval.py` pada `c6efc0f` — laporan §6.1)*
  - [x] Diff review & adversarial audit selesai (0 error) sebelum lanjut ke `F4.4`.

---

## Slice F4.4 — Archive-Aware & Active-Version Asset Queue, Single Snapshot, SHA-Race Lock & Web UI (`P1-12` + `A7` / `D5`, `D6`)

> **Bukti Verifier (`F4.4`, pasca `fix1`/`fix2`/`fix3`):** Rust (`assets.rs`, `models.rs`, `admin.rs`, `state.rs`, `mcp/mod.rs`, `mcp/tools/kanban.rs`, `10` berkas tes + `tests/support/asset_review.rs`) + `7` berkas Web. `fix3` (`9` berkas `+264/−91`) menutup `C44-F1` (`caption_indexed`/`caption_indexed_count`/`caption_suppressed` + UI notice), `C44-F2` (`explicit_ids` `400` menolak `doc_id`/scope flags), `C44-F3` (`AppliedRejected{reviewed_at}`), dan `B44-4`. VM `fmt`+`clippy` `0`; workspace **`698 passed / 0 failed / 0 ignored`** (live PG pasca DB reset); guards `7/4/3/3/7`; `llvm-cov` exit `0` **lines `84.57%`** (regions `81.32%`, funcs `76.85%`); `gitleaks` `0`; `100x` `2/2`; evals `340/340`; Web `typecheck` `0`, `lint` `0`, Vitest **`335/335`** (`96.66%` lines / `90.08%` branch / `97.56%` funcs), VM `build` exit `0`, `check:bundle` OK terbesar **`389,835 B`** (`< 500,000 B`, `13` berkas), `check:offline` OK (`19` berkas); Playwright terisolasi `admin_assets_queue_desktop_mobile_390px_and_axe_a11y` PASS (`3.8 s`, axe WCAG 2.2 AA `0` serious/critical di `1280px` & `390px`, `0` overflow). Audit B `CONDITIONAL` (`B44-1` terpenuhi; LOW `B44-2..5`), Audit C `CONDITIONAL` (`F1`/`F2` MEDIUM ditutup `fix3`; LOW `F3`–`F5`). Catatan: log RED pra-implementasi tidak tercatat; full `pytest training/tests` gagal 13 tes pre-existing di `test_uat_live_eval.py`; Windows host `web build` terkendala esbuild unlink `EPERM` (dijalankan di VM); full `pnpm --dir web run e2e` memerlukan live UAT `:8080` (`8/18` fail lokal).

- [ ] **RED Tests (`F4.4` — tulis tes gagal lebih dulu di Rust & Web sebelum implementasi):** *(seluruh 15 tes bernama ada & lulus — Rust `698/698`, Vitest `335/335`, Playwright F4.4 terisolasi `1/1`; dibiarkan `[ ]` karena log kegagalan RED pra-implementasi tidak tercatat dalam bukti Verifier/laporan §2)*
  - [x] `crates/triage-engine/tests/assets_gate_test.rs`: `admin_asset_list_four_flag_combinations_and_hidden_version_not_marked_archived`
  - [x] `crates/triage-engine/tests/assets_gate_test.rs`: `admin_asset_list_rejects_unknown_fields_enforces_admin_role_and_preserves_user_gate`
  - [x] `crates/triage-engine/tests/assets_gate_test.rs`: `admin_asset_list_pagination_and_exact_total_matching`
  - [x] `crates/triage-engine/tests/assets_gate_test.rs`: `bulk_review_by_sha256_excludes_archived_and_inactive_and_audits_opt_in_and_noop`
  - [x] `crates/triage-engine/tests/assets_gate_test.rs`: `bulk_review_explicit_ids_bypasses_scope_by_design_and_skips_reindex_on_reject`
  - [x] `crates/triage-engine/tests/postgres_live_test.rs`: `pg_asset_list_with_count_uses_single_repeatable_read_snapshot_including_empty_page`
  - [x] `crates/triage-engine/tests/postgres_live_test.rs`: `pg_bulk_review_list_ids_by_sha256_excludes_archived_and_inactive`
  - [x] `crates/triage-engine/tests/postgres_live_test.rs`: `pg_bulk_review_sha256_race_concurrent_archive_skips_mutation_and_reindex`
  - [x] `crates/triage-engine/tests/postgres_live_test.rs`: `pg_bulk_review_sha256_race_concurrent_v2_promotion_skips_v1_mutation_and_reindex`
  - [x] `crates/triage-engine/tests/postgres_live_test.rs`: `pg_bulk_review_sha256_race_reviewer_lock_blocks_writer_until_commit_and_join_recheck`
  - [x] `crates/triage-engine/tests/postgres_live_test.rs`: `pg_approval_post_commit_upsert_barrier_suppresses_stale_reindex_and_never_indexes_new_caption`
  - [x] `crates/triage-engine/tests/postgres_live_test.rs`: `pg_user_asset_serving_gate_unchanged_across_archive_and_version_promotion`
  - [x] `web/src/lib/api/client.test.ts`: `serializes_asset_list_archive_and_version_query_flags`
  - [x] `web/src/features/admin/AssetsReviewPage.test.tsx`: `displays_server_total_matching_resets_cursor_on_filter_and_refreshes_totals_after_decision`
  - [x] `web/e2e/admin.spec.ts`: `admin_assets_queue_desktop_mobile_390px_and_axe_a11y`
- [x] **GREEN Implementation (`F4.4` — 0 migrasi DB baru, 0 dependency baru):**
  - [x] `crates/triage-engine/src/db/repositories/assets.rs`: `AssetFilter` (`impl Default` = `exclude_archived: true, active_version_only: true`); `AssetSummary` (`doc_is_archived: bool`, `is_active_version: bool`); `list_with_count` dalam satu transaksi `REPEATABLE READ READ ONLY` (termasuk halaman kosong) & `count`; `AssetScope` + JOIN pada `list_ids_by_sha256`; `decide_review_scoped` dengan kunci berkonflik **`sop_documents FOR UPDATE` → `sop_assets FOR UPDATE`** (dilarang `FOR KEY SHARE`, semantik row-lock PG 18) + verifikasi ulang join `a.doc_id == locked_doc.doc_id` bahkan tanpa filter `doc_id` request (`OutOfScope` pada mismatch) + `ReviewOutcome::OutOfScope`; kembalikan **`ApprovalReceipt` imutabel** (`asset_id`, `doc_id`, `doc_version`, `doc_revision_seq`, `content_sha256`, `approved_caption`, `reviewed_at`) pada `decide_review` & `decide_review_scoped`; `InMemoryAssetRepository::with_documents` (mencakup `approved_ids`, batasi `new()` khusus unit test terisolasi).
  - [x] `crates/triage-engine/src/api/models.rs`: perluas `AssetListQuery` (`include_archived`, `include_inactive_versions`, default `false`, tetap `deny_unknown_fields`); tambah `total_matching: i64` pada `AssetListResponse` & `doc_is_archived: bool`, `is_active_version: bool` pada `AssetSummaryDto`.
  - [x] `crates/triage-engine/src/api/handlers/admin.rs`: `list_assets` memanggil `list_with_count`; `BulkReviewAssetsRequest` (`include_archived`, `include_inactive_versions`); `BulkReviewAssetsResponse` (`skipped_out_of_scope: usize`); mode SHA memakai `decide_review_scoped`, mode explicit IDs tetap terpisah; baik `bulk_review_assets` (`712–730`) maupun `review_asset` (`573–600`) mengindeks caption hanya dari `ApprovalReceipt` imutabel (tidak pernah mengirim caption B dari `state.assets.get` ulang) dan menekan penulisan reindex basi bila verifikasi pasca-commit mendeteksi baris diganti/di-reset; skip reindex pada `Reject` & non-`Applied`; reuse `AuditEventKind::AssetApproved`/`AssetRejected` dengan `bulk: true`, `scope_mode`, flag, `skipped_out_of_scope_count` hanya bila `applied > 0` (no-op `applied == 0` = 0 event review).
  - [x] `crates/triage-engine/tests/repositories_test.rs`: perbarui caller struct literal `AssetFilter` di baris `463` dan `672`.
  - [x] `web/src/lib/api/{types.ts,client.ts}`, `web/src/features/admin/AssetsReviewPage.tsx`, `web/src/app/routes.test.tsx:46`, `web/e2e/admin.spec.ts`: tambahkan `total_matching`, `doc_is_archived`, `is_active_version`, serialisasi filter, checkbox opt-in `"Sertakan dokumen arsip"`, badge `"Dokumen Arsip"` hanya untuk `doc_is_archived === true`, reset cursor pada perubahan filter, segarkan total server pasca `decide`, perbarui mock `routes.test.tsx:46`, dan tambahkan tes E2E aman.
- [x] **REFACTOR & Re-Verify (`F4.4`):** Satukan predikat JOIN/WHERE agar `list_with_count` dan `count` tidak dapat menyimpang; jalankan ulang seluruh tes Rust & Web.
- [x] **Slice F4.4 DoD — `Gate-S`, Web Gates incl. Playwright E2E, Review, Adversarial Audit & Per-Slice Evidence:** *(Gate-S in-scope + Web `typecheck`/`lint`/`335/335` Vitest/VM `build`+`check:bundle` `389,835 B`+`check:offline` + Playwright F4.4 terisolasi `1/1` `3.8 s` w/ axe `0` + Audit B/C + `fix3` selesai & terverifikasi di `Audit A Final: APPROVED`; pengecualian pre-existing full `pytest` & live-UAT full `e2e` dicatat pada sub-item baris 154–155 — lihat laporan §2 & §6.1–§6.3)*
  - [ ] Seluruh **`Gate-S`** dijalankan (LF, `fmt`, `clippy`, preflight non-empty `TRIAGE_TEST_DATABASE_URL` + `cargo test --workspace`, 5 focused guards incl. `zero_db_policy` `3/3` & `asset_review_gate`, `llvm-cov >= 80%`, `gitleaks`, `100x`, `CI=1` evals + validators + `pytest training/tests`). *(dibiarkan `[ ]`: seluruh Gate-S Rust/VM `698/698`, `llvm-cov` `84.57%`, guards `7/4/3/3/7`, `gitleaks` `0`, `100x` `2/2`, evals `340/340`, `pytest` guard `2/2` PASS, tetapi full `pytest training/tests` menyertakan 13 kegagalan pre-existing di `test_uat_live_eval.py` pada `c6efc0f` — laporan §6.1)*
  - [ ] Seluruh Web gates PASS: `pnpm --dir web run typecheck`, `lint`, `test:cov` (`>= 80%`), `build`, `check:bundle` (`<= 500_000` byte) + bukti ketat `largest_chunk_bytes < 500_000` (`< 500 kB`), `check:offline`, dan `pnpm --dir web run e2e` (Playwright desktop, mobile `390px`, `@axe-core/playwright` dengan fixture sintetis aman). *(dibiarkan `[ ]`: 6/7 Web gates — `build`/`bundle` `389,835 B`/`offline` di VM karena Windows esbuild `EPERM` — serta Playwright F4.4 terisolasi `admin_assets_queue_desktop_mobile_390px_and_axe_a11y` PASS `3.8 s` w/ axe `0`, tetapi full `pnpm --dir web run e2e` membutuhkan backend live UAT `:8080` — `8 passed / 18 failed` lokal, laporan §6.2–§6.3)*
  - [x] Bukti keluaran aktual tercatat per slice + diff review & adversarial audit selesai (0 error) sebelum lanjut ke `F4.5`.

---

## Slice F4.5 — T10 Runbook Reconciliation & `REPEATABLE READ READ ONLY` Wrapper/SQL (`P1-12` / `D7`)

> **Bukti Verifier (`F4.5`, pasca `fix1`):** `5` berkas (`+478/−15`): `T10-CURATION-BRIEF.md` (31-line diff), `UAT-SIGNOFF-CHECKLIST.md` (hanya baris `41` berubah; kotak Owner `42–43` tetap `[ ]`, Section 6 `81–87` kosong), `reconcile-t10-assets.sql` (`3,578 B`, SHA-256 `8f6a6745...`), `reconcile-t10-assets.sh` (`5,806 B`, `127 L`, SHA-256 `bb3486bd...`), `postgres_live_test.rs` (`+3` tes `pg_t10_*` di modul `t10_reconcile`). Staging VM `N2` terverifikasi: kedua berkas di `~/ykztir-ncx-ai/infra/scripts/`, `chmod +x`, SHA-256 lokal==remote, `bash` + `psql 16.16`, `bash -n` exit `0` lokal+remote. VM `fmt`+`clippy` `0`; `pg_t10_` **`3/3` pass**; workspace **`701 passed / 0 failed / 0 ignored`**; guards `7/4/3/3/7`; `llvm-cov` exit `0` lines `84.57%` (regions `81.32%`, funcs `76.85%`, `0` failed — dijalankan sebelum `fix1`, kode produksi tidak berubah oleh `fix1`); evals `340/340`; validators OK; `pytest` guard `2/2`; `gitleaks` `0`; `100x` `2/2`. Audit B `CONDITIONAL` (`B45-1` MEDIUM fixed, `B45-4` terpenuhi), Audit C `CONDITIONAL` (`M1`/`M2` MEDIUM ditutup `fix1`, `M3` ditutup close-out `F4.6`). Catatan: log RED pra-implementasi tidak tercatat; full `pytest training/tests` menyertakan 13 kegagalan pre-existing di `test_uat_live_eval.py`.

- [ ] **RED Tests (`F4.5` — tulis tes gagal lebih dulu di `crates/triage-engine/tests/postgres_live_test.rs` sebelum menulis skrip rekonsiliasi):** *(ketiga tes `pg_t10_*` ada & lulus `3/3` di live PG `lightvela-vm`; dibiarkan `[ ]` karena log kegagalan RED pra-implementasi tidak tercatat dalam bukti Verifier/laporan §2)*
  - [x] `pg_t10_reconciliation_wrapper_runs_repeatable_read_isolated_pg_with_concurrent_writer_and_zero_mutations`
  - [x] `pg_t10_reconciliation_wrapper_fails_closed_on_missing_or_wrong_target_db`
  - [x] `pg_t10_reconciliation_wrapper_fails_on_absent_or_stale_staged_files`
- [x] **GREEN Implementation (`F4.5` — 0 keputusan kurasi atas nama Owner):**
  - [x] `infra/scripts/reconcile-t10-assets.sql`: `BEGIN TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY; ... ROLLBACK;`, 6 query read-only termasuk 4 bucket eksklusi MECE (`active_default_queue`, `hidden_archived_active_version`, `hidden_inactive_version_unarchived`, `hidden_archived_and_inactive_version`), verifikasi `current_database()`, 10 PPTX `RECOMMEND REVIEW/ARCHIVE`, status `:v1:img9`, 0 DML/DDL, 0 PII/rahasia.
  - [x] `infra/scripts/reconcile-t10-assets.sh`: wrapper bash LF (`set -euo pipefail`, env libpq eksplisit tanpa rahasia di argv/log, `EXPECTED_PGDATABASE`/`--expected-db` fail-closed bila hilang/salah, `PGOPTIONS="-c default_transaction_read_only=on"`, resolusi `$SQL_FILE` deterministik relatif terhadap `SCRIPT_DIR` / repository root dan fail-closed bila `.sql` hilang, `psql -X -v ON_ERROR_STOP=1 -f "$SQL_FILE"`).
  - [x] `docs/runbooks/T10-CURATION-BRIEF.md`: pertahankan angka historis `2026-12-13`; koreksi baris `21` terkait syarat filter `P1-12` untuk klaim penghapusan segera `613` aset; kualifikasi seluruh status historis termasuk baris `163`; tandai selisih `2.909` vs `2.910` sebagai inferensi lintas-snapshot tanpa bukti waktu independen; wajibkan eksekusi `reconcile-t10-assets.sh` dari satu snapshot sebelum kurasi.
  - [x] `docs/runbooks/UAT-SIGNOFF-CHECKLIST.md`: tambahkan referensi `reconcile-t10-assets.sh` pada Section 4 (`baris 41`) sambil membiarkan kotak Owner (`baris 42–43`) tetap `[ ]` dan seluruh tabel Section 6 (`baris 81–87`) kosong 100%.
- [x] **REFACTOR & Re-Verify (`F4.5`):** Verifikasi nol link mati, nol PII/kredensial, akhiran `LF`, dan jalankan ulang tes live-PG wrapper dari repository root / path teresolusi (`CARGO_MANIFEST_DIR/../..`).
- [x] **Slice F4.5 DoD — `Gate-S`, VM Staging (`N2`), Review, Adversarial Audit & Per-Slice Evidence:** *(VM staging `N2` SHA-256 lokal==remote + `bash -n` `0` + `pg_t10_*` `3/3` + Gate-S in-scope `701/701` + Audit B/C + `fix1` selesai & terverifikasi di `Audit A Final: APPROVED`; pengecualian pre-existing full `pytest training/tests` dicatat pada sub-item baris 177 — lihat laporan §2 & §6.1)*
  - [x] Stage kedua berkas eksak `infra/scripts/reconcile-t10-assets.sh` & `infra/scripts/reconcile-t10-assets.sql` ke `lightvela-vm` sebelum gate `F4.5` (karena `scripts/vm-cargo.{ps1,sh}` tidak mengirim `infra/scripts/`), verifikasi kesamaan SHA-256 lokal vs remote + prasyarat executable (`bash`, `psql`, `LF`), dan gagal fail-closed bila salah satu berkas hilang atau basi.
  - [x] `bash -n infra/scripts/reconcile-t10-assets.sh` PASS.
  - [ ] Seluruh **`Gate-S`** dijalankan (LF, `fmt`, `clippy`, preflight non-empty `TRIAGE_TEST_DATABASE_URL` + `cargo test --workspace`, 5 focused guards incl. `zero_db_policy` `3/3`, `llvm-cov >= 80%`, `gitleaks`, `100x`, `CI=1` evals + validators + `pytest training/tests`) & bukti keluaran aktual tercatat per slice. *(dibiarkan `[ ]`: seluruh Gate-S Rust/VM `701/701`, `llvm-cov` `84.57%`, guards `7/4/3/3/7`, `gitleaks` `0`, `100x` `2/2`, evals `340/340`, `pytest` guard `2/2` PASS, tetapi full `pytest training/tests` menyertakan 13 kegagalan pre-existing di `test_uat_live_eval.py` pada `c6efc0f` — laporan §6.1)*
  - [x] Diff review & adversarial audit selesai (0 error) sebelum lanjut ke `F4.6`.

---

## Slice F4.6 — Full Workspace Verification, Fresh-Context Review & Phase 4 Close-Out

> **Bukti Verifier (`F4.6`):** `Audit A Final` (`phase-4b-final-audit-a-ctx_feaefef08a6c.md`, Antigravity `gemini-4-neon` high — fallback resmi Codex weekly limit) **`APPROVED`** (0 CRITICAL / 0 HIGH / 0 MEDIUM / 5 LOW non-blocking / 1 INFO; `46/46` tes regresi bernama terverifikasi 1:1). Laporan akhir ditulis di [docs/audit/PHASE-4B-FINAL-ACCEPTANCE.md](../docs/audit/PHASE-4B-FINAL-ACCEPTANCE.md) (memenuhi slot `PHASE-4B-DATASET-KNOWLEDGE-REPORT.md`). Batasan jujur: `init.ps1`/`init.sh` tidak dapat jalan verbatim (host Windows tanpa MSVC linker; VM tanpa `gitleaks`), full `pytest training/tests -q` `37 passed / 13 failed` (13 pre-existing di `test_uat_live_eval.py`; holdout guard `2/2` PASS), Windows host `web build` terkendala esbuild unlink `EPERM` (build/bundle/offline PASS di VM: `389,835 B < 500,000 B`), full `pnpm --dir web run e2e` butuh live UAT `:8080` (`8/18` fail lokal; tes baru F4.4 PASS terisolasi `3.8 s`), probe `16-turn` tetap terbuka untuk Phase 5, dan belum ada commit/push (menunggu persetujuan Owner).

- [x] Jalankan baseline startup check: `powershell -ExecutionPolicy Bypass -File .\init.ps1` (atau `./init.sh`). *(dijalankan lewat ekuivalen VM+host: rantai Gate-S lengkap lulus — VM `fmt`/`clippy`/live-PG workspace `701/701`/guards `7/4/3/3/7`/`llvm-cov` `84.57%` + host `gitleaks` `0`/`100x` `2/2`/evals `340/340`; `init.ps1` verbatim tidak dapat dijalankan di Windows tanpa MSVC linker dan `init.sh` verbatim gagal di VM tanpa `gitleaks` — lihat [PHASE-4B-FINAL-ACCEPTANCE.md](../docs/audit/PHASE-4B-FINAL-ACCEPTANCE.md) §2 & §6.4)*
- [x] Verifikasi `TRIAGE_TEST_DATABASE_URL` aktif non-kosong pada isolated PostgreSQL, stage kedua berkas eksak `infra/scripts/reconcile-t10-assets.sh` & `infra/scripts/reconcile-t10-assets.sql` ke `lightvela-vm` sebelum gate `F4.6` (verifikasi SHA-256 lokal==remote + prasyarat executable `bash`, `psql`, `LF`; gagal fail-closed bila salah satu berkas hilang/basi), dan pastikan seluruh tes live-PG Phase 4 dieksekusi nyata (`0` skipped).
- [x] Jalankan seluruh blocking gates Rust & keamanan (`CONSTRAINTS.md:25–34`) pada `lightvela-vm`:
  - [x] `cargo fmt --all -- --check` (0 diff)
  - [x] `cargo clippy --workspace --all-targets -- -D warnings` (0 warnings)
  - [x] `cargo test --workspace -- --test-threads=1` (100% pass, 0 failed, 0 ignored)
  - [x] `cargo test -p sop-core secret_scrubber` (PASS)
  - [x] `cargo test -p triage-engine input_scrub` (PASS)
  - [x] `cargo test -p triage-engine asset_review_gate` (PASS)
  - [x] `cargo test --workspace zero_db_policy -- --test-threads=1` (`3/3` pass)
  - [x] `cargo test -p triage-engine jev_redaction` (PASS)
  - [x] `cargo llvm-cov --workspace --fail-under-lines 80 -- --test-threads=1` (`>= 80%` lines)
  - [x] `gitleaks detect --source . --redact --no-banner` (0 leaks)
  - [x] `100x verify status` (`2/2` holds)
- [ ] Jalankan seluruh gate Evals & Training Isolation: *(8/9 sub-item PASS — `340/340` evals, `validate_holdout` `120`, `overlap=0`, `holdout --mock` `120/120`, `pytest` holdout guard `2/2`; dibiarkan `[ ]` karena full `py -3 -m pytest training/tests -q` = `37 passed / 13 failed` akibat 13 kegagalan pre-existing di `test_uat_live_eval.py` pada `c6efc0f` — laporan §6.1)*
  - [x] `CI=1 node --test evals/tests/*.test.mjs` (100% pass)
  - [x] `node evals/scripts/validate_cases.mjs` (90 kasus F5 + 3 hash utuh)
  - [x] `node evals/scripts/validate_holdout.mjs` (120 kasus holdout + katalog + manifest OK)
  - [x] `node evals/scripts/check_holdout_isolation.mjs` (`0` overlap lintas 11 berkas latih + golden + intra-holdout)
  - [x] `node evals/scripts/validate_domain_pack.mjs` (4 dokumen OK)
  - [x] `node evals/scripts/validate_ci.mjs .github/workflows/ci.yml` (OK)
  - [x] `node evals/scripts/seed_fixtures.mjs --check` (`files=6 bytes=6719`)
  - [x] `node evals/scripts/run_eval.mjs --mock` (`90/90`) & `node evals/scripts/run_eval.mjs --suite holdout --mock` (`120/120`, output terpisah) PASS
  - [ ] `py -3 -m pytest training/tests -q` (100% pass) *(dibiarkan `[ ]`: holdout guard `training/tests/test_holdout_isolation.py` `2/2` PASS, tetapi full suite `37 passed / 13 failed` karena 13 kegagalan pre-existing di `test_uat_live_eval.py` pada `c6efc0f` — laporan §6.1)*
- [ ] Jalankan seluruh gate Web Portal (`web/`): *(4/5 sub-item PASS — `typecheck` `0`, `lint` `0`, Vitest `335/335` `96.66%`, VM `build`+`check:bundle` `389,835 B`+`check:offline`, plus Playwright F4.4 terisolasi `1/1` PASS `3.8 s` w/ axe `0`; dibiarkan `[ ]` karena full `pnpm --dir web run e2e` membutuhkan backend live UAT `:8080` — `8 passed / 18 failed` lokal, laporan §6.2–§6.3)*
  - [x] `pnpm --dir web run typecheck` (0 err)
  - [x] `pnpm --dir web run lint` (0 warn)
  - [x] `pnpm --dir web run test:cov` (100% pass, `>= 80%` per berkas)
  - [x] `pnpm --dir web run build` + `check:bundle` (`<= 500_000` byte) + bukti ketat `largest_chunk_bytes < 500_000` (`< 500 kB`) + `check:offline` (PASS)
  - [ ] `pnpm --dir web run e2e` (Playwright desktop, mobile `390px`, `@axe-core/playwright` dengan fixture sintetis aman — PASS) *(dibiarkan `[ ]`: tes baru F4.4 `admin_assets_queue_desktop_mobile_390px_and_axe_a11y` PASS terisolasi `3.8 s` w/ axe `0` di `1280px` & `390px`, tetapi full suite membutuhkan backend live UAT `:8080` — `8 passed / 18 failed` lokal, laporan §6.3)*
- [x] Delegasikan fresh-context `code-reviewer` & tutup seluruh temuan CRITICAL/HIGH hingga verdict **`APPROVED`**.
- [x] Tulis laporan bukti akhir `docs/audit/PHASE-4B-DATASET-KNOWLEDGE-REPORT.md` (merangkum seluruh bukti per slice `F4.1`–`F4.5` & close-out `F4.6`).
- [x] Perbarui `progress.md`, `feature_list.json`, dan `session-handoff.md` dengan bukti verifikasi terukur.
