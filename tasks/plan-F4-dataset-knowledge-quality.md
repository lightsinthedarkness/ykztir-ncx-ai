# Implementation Plan — Phase 4: Dataset & Knowledge Quality (`plan-F4-dataset-knowledge-quality.md`)

- **Spec Acuan:** [spec/SPEC-F4-dataset-knowledge-quality.md](../spec/SPEC-F4-dataset-knowledge-quality.md)
- **Audit Acuan:** [docs/audit/PHASE-4A-DATASET-KNOWLEDGE-AUDIT.md](../docs/audit/PHASE-4A-DATASET-KNOWLEDGE-AUDIT.md)
- **Feature ID:** `F4-dataset-knowledge-quality`
- **Baseline Commit:** `c6efc0f` (`main`, pasca commit Phase 3B)
- **Status:** `proposed` (Menunggu Audit A ulang + persetujuan Owner atas Audit + Spec + Plan + Todo pada Gate 0 sebelum memulai TDD `F4.1`)

---

## 1. Peta Tahapan, Prasyarat, & Checklist Wajib Transisi Slice

### 1.1 Urutan Ketergantungan Slice (`F4.1` → `F4.6`)

Eksekusi wajib berurutan ketat sesuai `AGENTS.md` (*Strict Step & Phase Discipline*):

```text
F4.1 (Closed Holdout Schema, LF Rules, Zero-Echo Validator & 3-Data-Check Isolation [P1-11 / D1, D2, D8])
  └─▶ F4.2 (Frozen Evidence Catalog + 120-Case Holdout 60/20/20/20 + Manifest + CI + Code Guard [P1-11 / D1–D3])
        └─▶ F4.3 (Additive Granular Metrics + Per-Suite Path Isolation + Holdout Mock/Report [P1-11 / D3, D4])
              └─▶ F4.4 (Archive/Version Asset Queue, REPEATABLE READ Snapshot, SHA-Race Lock & 7-File Web UI [P1-12, A7 / D5, D6])
                    └─▶ F4.5 (T10 Runbooks Reconciliation + REPEATABLE READ READ ONLY Wrapper/SQL [P1-12 / D7])
                          └─▶ F4.6 (Full Workspace Verification, Fresh-Context Review & Phase 4 Close-Out)
```

### 1.2 Prasyarat yang Sudah Terpenuhi di Baseline `c6efc0f`
- **Phase 1A (`F5R1`):** Fail-closed `check_thresholds.mjs`, laporan 7 dimensi, `evals/golden_dataset/release_manifest.json` (3 hash F5: `cases.yaml` `12d19241...`, `case_ids_sha256` `f769270b...`, `release_manifest.json` bytes `39e215fd...`), dan aturan LF `.gitattributes:2–19` sudah aktif.
- **Phase 2 (`F2B1`–`F2E`):** `CitationHit` pada `crates/triage-engine/src/api/sse.rs:43–57` sudah memancarkan `chunk_id`, `section_heading`, `content_sha256`, `visible_evidence_sha256`, dan `truncated` (tanpa teks passage prompt — sehingga atribusi sitasi dilabeli jujur sebagai proxy di `D4`).
- **Phase 3B (`c6efc0f`):** Reliabilitas agen otonom (`0017_autonomous_reliability.sql`, transactional outbox, workflow durability, Hermes crash-recovery) sudah ter-commit. Pada `crates/triage-engine/src/db/repositories/documents.rs`, ketiga jalur arsip (`SqlxDocumentRepository::archive_in_tx` baris `205–214`, `SqlxDocumentRepository::archive` baris `377–390` — keduanya SQLx yang juga memperbarui `revision_seq` dan `updated_at`, serta `InMemoryDocumentRepository::archive` baris `604–620`) hanya memutasi `sop_documents` tanpa menyentuh `sop_assets`.

### 1.3 Tabel Kepemilikan Slice

| Slice | Temuan & Keputusan | Acceptance Criteria | Lapisan Kode/Artefak | Gate Utama |
| :---: | :--- | :--- | :--- | :--- |
| **`F4.1`** | `P1-11` (`D1`, `D2`, `D8`) | `AC-F4-01` | `.gitattributes`, `evals/scripts/{validate_holdout,check_holdout_isolation}.mjs`, `evals/tests/holdout_validator.test.mjs` | `Gate-S` + `CI=1 node --test evals/tests/holdout_validator.test.mjs` |
| **`F4.2`** | `P1-11` (`D1`–`D3`, `D8`) | `AC-F4-02`, `AC-F4-04` | `evals/holdout_dataset/{evidence_catalog.json,cases.yaml,holdout_manifest.json}`, `.github/workflows/ci.yml`, `evals/tests/holdout_isolation.test.mjs`, `training/tests/test_holdout_isolation.py` | `Gate-S` + `validate_holdout` + `check_holdout_isolation` + `validate_ci` + `pytest training/tests` + manual privacy & pre-staging scan |
| **`F4.3`** | `P1-11` (`D3`, `D4`) | `AC-F4-03`, `AC-F4-04` | `evals/scripts/lib/granular_metrics.mjs`, `evals/asserts/triage_asserts.mjs`, `evals/scripts/{run_eval,check_thresholds}.mjs`, `evals/README.md`, `evals/tests/granular_metrics.test.mjs` | `Gate-S` + `run_eval --mock` (F5 & holdout) + 3-hash & sentinel/env/regrade isolation checks |
| **`F4.4`** | `P1-12`, `A7` (`D5`, `D6`) | `AC-F4-05`, `AC-F4-06`, `AC-F4-07` | `crates/triage-engine/src/{db/repositories/assets.rs,api/models.rs,api/handlers/admin.rs}`, `crates/triage-engine/tests/{assets_gate_test.rs,repositories_test.rs,postgres_live_test.rs}`, **7 berkas Web**: `web/src/lib/api/{types,client,client.test}.ts`, `web/src/features/admin/AssetsReviewPage.{tsx,test.tsx}`, `web/src/app/routes.test.tsx`, `web/e2e/admin.spec.ts` | `Gate-S` + full Web gates (`typecheck`, `lint`, `test:cov`, `build`, `check:bundle` + `< 500_000` proof, `check:offline`, `pnpm --dir web run e2e` desktop/390px/axe) |
| **`F4.5`** | `P1-12` (`D7`) | `AC-F4-08` | `docs/runbooks/{T10-CURATION-BRIEF.md,UAT-SIGNOFF-CHECKLIST.md}`, `infra/scripts/reconcile-t10-assets.{sql,sh}`, `crates/triage-engine/tests/postgres_live_test.rs` | `Gate-S` + `bash -n` + stage & verifikasi SHA-256/prasyarat `reconcile-t10-assets.{sh,sql}` di VM + live-PG wrapper test (concurrent writer + wrong-target + absent/stale fail-closed + 0 row mutations) |
| **`F4.6`** | Close-out | Seluruh `AC-F4-01`–`AC-F4-08` | `docs/audit/PHASE-4B-DATASET-KNOWLEDGE-REPORT.md`, `progress.md`, `feature_list.json`, `session-handoff.md` | `Gate-S` + stage & verifikasi SHA-256/prasyarat `reconcile-t10-assets.{sh,sql}` di VM + full Web gates incl. `e2e` + `init.ps1`/`init.sh` + fresh-context `code-reviewer` `APPROVED` |

### 1.4 Checklist Wajib Transisi Slice Bersama (`Gate-S` — Wajib Sebelum Setiap Transisi Slice)

Setiap slice (`F4.1` → `F4.2` → `F4.3` → `F4.4` → `F4.5` → `F4.6`) **wajib** lulus seluruh perintah berikut dan **mencatat keluaran aktualnya per slice** (bukan hanya di `F4.6`):
1. **LF Verification:** Pastikan seluruh berkas teks baru/diubah berakhiran `LF` (0 `CRLF`).
2. **Rust Formatting & Lint:** `cargo fmt --all -- --check` (`0` diff) dan `cargo clippy --workspace --all-targets -- -D warnings` (`0` warnings).
3. **Live-PG Preflight & Workspace Tests:** Verifikasi environment `TRIAGE_TEST_DATABASE_URL` non-kosong pada isolated PostgreSQL, lalu jalankan `cargo test --workspace -- --test-threads=1` (`100%` pass, `0` failed, `0` ignored).
4. **5 Focused Security/Policy Guards:** `cargo test -p sop-core secret_scrubber`, `cargo test -p triage-engine input_scrub`, `cargo test -p triage-engine asset_review_gate`, `cargo test --workspace zero_db_policy -- --test-threads=1` (`3/3`), `cargo test -p triage-engine jev_redaction`.
5. **Coverage, Secrets & Harness:** `cargo llvm-cov --workspace --fail-under-lines 80 -- --test-threads=1` (`>= 80%` lines), `gitleaks detect --source . --redact --no-banner` (`0` leaks), dan `100x verify status` (`2/2` holds).
6. **Evals & Validators (`CI=1`):** `CI=1 node --test evals/tests/*.test.mjs`, `node evals/scripts/validate_cases.mjs`, `node evals/scripts/validate_domain_pack.mjs`, `node evals/scripts/validate_ci.mjs .github/workflows/ci.yml`, `node evals/scripts/seed_fixtures.mjs --check`; ditambah `node evals/scripts/validate_holdout.mjs`, `node evals/scripts/check_holdout_isolation.mjs`, dan `py -3 -m pytest training/tests -q` sejak `F4.2`; ditambah `node evals/scripts/run_eval.mjs --mock` & `--suite holdout --mock` sejak `F4.3`.
7. **Web Gates + Playwright E2E (Wajib pada `F4.4` & `F4.6`):** `pnpm --dir web run typecheck`, `lint`, `test:cov`, `build`, `check:bundle` (`<= 500_000` byte) **plus verifikasi terpisah batas ketat roadmap `< 500_000` byte (`largest_chunk_bytes < 500_000`)**, `check:offline`, dan `pnpm --dir web run e2e` (Playwright desktop, mobile `390px`, dan `@axe-core/playwright` dengan fixture sintetis aman).

### 1.5 Explicitly Out of Scope (Phase 4)
- Mutasi apa pun pada `evals/golden_dataset/cases.yaml` (`90` kasus), `evals/golden_dataset/release_manifest.json`, atau `evals/fixtures/sop/*`.
- Perubahan ambang di `CONSTRAINTS.md`, penambahan migrasi SQL (`0018_*.sql`), atau dependency baru.
- Keputusan kurasi dokumen/aset T10 di UAT live atau pengisian Section 4 (`42–43`) / Section 6 (`81–87`) `UAT-SIGNOFF-CHECKLIST.md` atas nama Owner.
- Probe `16-turn` kompaksi token (`REMEDIATION-ROADMAP.md:48`, `compaction.rs:1`), fine-tuning LLM/embedding, profiling latency CPU (`P2-13`), atau refactor `sessions.rs` (`P2-15`) — dibiarkan terbuka secara eksplisit untuk Phase 5 / live UAT.

---

## 2. Rincian Implementasi Per Slice (`F4.1`–`F4.6`)

Setiap slice (`F4.1`–`F4.5`) **wajib** mengikuti alur TDD ketat: **RED (tulis tes gagal & catat output gagal) → GREEN (implementasi minimal) → REFACTOR & Re-Verify → `Gate-S` + Slice Review & Adversarial Audit**.

### Slice `F4.1` — Closed Holdout Schema, LF Rules, Zero-Echo Validator & 3-Data-Check Isolation (`P1-11`)
- **Entry Gate:** Audit A ulang `APPROVED`, Owner menyetujui Gate 0 (`PHASE-4A-DATASET-KNOWLEDGE-AUDIT.md`, `SPEC-F4`, `plan-F4`, `todo-F4`), dan baseline `c6efc0f` diverifikasi bersih via `init.ps1` / `./init.sh`.
- **Objective:** Membangun validator skema tertutup anti-echo (`validate_holdout.mjs`) dan mesin 3 pemeriksaan data isolasi multi-format (`check_holdout_isolation.mjs`) sebelum 120 kasus ditulis, serta mengunci LF di `.gitattributes`.
- **Files Expected to Change / Add:**
  - `.gitattributes` *(tambah `evals/holdout_dataset/** text eol=lf` dan `training/tests/** text eol=lf`)*
  - `evals/scripts/validate_holdout.mjs` *(baru — skema tertutup deny-unknown-keys; himpunan ID eksak `OP-001..060`, `AMB-001..020`, `NOA-001..020`, `LH-001..020`; 4 segmen merata; provenance awal ketat `origin: "synthetic"`, `provenance_label: "needs_human_domain_validation"`, `human_validated: false`, `validated_by: null`; resolusi ke `evidence_catalog.json` + `<= 20%` legacy fixture + `>= 12` `domain_family`; aturan subtipe `operational`/`ambiguous_conflict`/`no_answer`/`long_horizon_multi_turn`; `expected_verdict_kind` hanya di turn `VERDICT`; validasi privasi rekursif `assertCleanTextRedacted` berbasis metadata tepercaya saja — hanya kode tetap, nama field milik skema, indeks, nama inventaris tetap, ID tervalidasi/nomor baris, nol potongan parser YAML/JSON, nol raw key asing/ID cacat, nol echo sentinel; hitung ulang distribusi & policy flags `holdout_manifest.json`)*
  - `evals/scripts/check_holdout_isolation.mjs` *(baru — inventaris eksplisit 11 berkas `training/data/mo_ncx_*.jsonl` + `cases.yaml` + `golden-sop-qa.json`, fail-closed pada berkas hilang, berkas `.jsonl` tambahan di luar inventaris termasuk nama di luar prefix `mo_ncx_*`, maupun bentuk asing; ekstraktor wrapped RAFT `Pertanyaan Engineer:\n...` + `<untrusted_log_paste>`, GRPO `prompt[]` objek `{role, content}`, SFT `messages[]`, DSPy, Agent-Lightning **top-level `prior_turns[]` (`stage3_agent_lightning_bridge.py:59–67`)** + `spans[].input`, BGE-M3 `query`/`pos[]`/`neg[]`, golden turns; normalisasi & himpunan terkunci; exact ID + exact normalized equality untuk seluruh teks non-kosong tanpa batas `< 24` char + near-dup `J_char5 >= 0.80 || J_token >= 0.80` lintas korpus & intra-holdout; diagnostik zero-echo hanya memakai metadata tepercaya tanpa raw untrusted ID/key/parser excerpt)*
  - `evals/tests/holdout_validator.test.mjs` *(baru — unit tests RED→GREEN)*
- **Tests (RED First — Concrete Names, 1:1 dengan `SPEC-F4 §6`):**
  - `rejects_invalid_namespace_exact_id_gaps_and_counts`
  - `rejects_unknown_schema_keys_missing_provenance_or_invalid_manifest_policy`
  - `rejects_privacy_and_secret_leaks_recursively_without_echoing_sentinels`
  - `rejects_untrusted_identifiers_unknown_keys_and_malformed_parsers_without_echo_in_both_clis`
  - `rejects_long_horizon_under_6_turns_missing_subtypes_or_premature_verdict`
  - `rejects_short_copy_under_24_chars_wrapped_raft_and_nested_grpo_prompt_copy`
  - `rejects_agent_lightning_prior_turns_history_copy_with_ordinary_id_and_shape`
  - `rejects_intra_holdout_duplicates_and_enforces_0_80_or_boundary`
  - `rejects_missing_training_files_and_unknown_jsonl_shapes`
  - `rejects_extra_training_jsonl_files_outside_declared_inventory_and_prefix`
  - `passes_valid_synthetic_holdout_fixture_with_zero_overlap`
- **Acceptance:** `AC-F4-01`.
- **Verification Gates (`F4.1`):** Seluruh **`Gate-S`** (§1.4, dengan bukti aktual tercatat) + `CI=1 node --test evals/tests/holdout_validator.test.mjs`.

### Slice `F4.2` — Frozen Evidence Catalog, 120-Case Holdout Authoring, Manifest, CI & Static Code Guard (`P1-11`)
- **Entry Gate:** Slice `F4.1` 100% hijau (`Gate-S` tercatat) & lolos stage review gate.
- **Objective:** Menyusun `evidence_catalog.json` sintetis beku dan `120` kasus holdout independen (`60`/`20`/`20`/`20`) ber-LF dengan `0` overlap lintas 11 berkas latih + golden + intra-holdout, menyelesaikan tinjauan privasi manusia & scan working-tree pra-staging, mengunci `holdout_manifest.json`, dan memasang CI + penjaga kode statis (JS + pytest).
- **Files Expected to Change / Add:**
  - `evals/holdout_dataset/evidence_catalog.json` *(baru — katalog bukti sintetis beku mencakup `>= 12` `domain_family` lintas 4 segmen dengan `effective_window`, `approved_versions`, `chunk_id`, `section_heading`, `content_sha256`)*
  - `evals/holdout_dataset/cases.yaml` *(baru — tepat `120` kasus `OP-001..060`, `AMB-001..020`, `NOA-001..020`, `LH-001..020` dengan subtipe lengkap, provenance awal eksplisit, `<= 20%` legacy fixture, zero PII)*
  - `evals/holdout_dataset/holdout_manifest.json` *(baru — `schema_version: 1`, `holdout_only: true`, `allow_training: false`, 3 SHA-256 [`cases`, `case_ids`, `evidence_catalog`], distribusi terhitung, peran `governance`, `exposed_case_replacement_policy`)*
  - `evals/tests/holdout_isolation.test.mjs` *(baru — validasi 120 kasus nyata + 0 overlap 11 berkas latih + static code guard `training/` dengan uji negatif builder disuntik referensi holdout)*
  - `training/tests/test_holdout_isolation.py` *(baru, ber-LF — pytest guard memindai seluruh loader/script/config `training/` dengan pengecualian sempit hanya pada dirinya sendiri, menegakkan allowlist input loader, serta menguji berkas hilang/berganti nama/referensi disuntik)*
  - `.github/workflows/ci.yml` *(tambah step `node evals/scripts/validate_holdout.mjs` & `node evals/scripts/check_holdout_isolation.mjs` di job `evals-schema`)*
- **Tests (RED First — Concrete Names, 1:1 dengan `SPEC-F4 §6`):**
  - `holdout_120_cases_pass_schema_catalog_subtypes_and_manifest`
  - `holdout_has_zero_overlap_with_all_11_training_files_and_golden`
  - `training_pipeline_never_references_holdout_dataset_and_catches_injected_builder_ref`
  - `test_training_scripts_and_loaders_never_reference_holdout_dataset` *(pytest)*
  - `test_training_guard_rejects_missing_renamed_or_injected_holdout_reference` *(pytest)*
- **Acceptance:** `AC-F4-02`, `AC-F4-04` (preservasi 3 hash F5).
- **Human Privacy & Pre-Staging Process Gate (`A8`):** Sebelum `git add`, verifikasi (1) 100% provenance sintetis (0 copy-paste log/tiket UAT), (2) manual privacy checklist bebas nama pelanggan/karyawan/hostname nyata, dan (3) working-tree scan (`gitleaks` + `validate_holdout.mjs` + `check_holdout_isolation.mjs` zero-echo pada tangkapan CLI/CI).
- **Verification Gates (`F4.2`):** Seluruh **`Gate-S`** (§1.4, dengan bukti aktual tercatat) + verifikasi 3 hash F5 tidak berubah.

### Slice `F4.3` — Additive Granular Retrieval Metrics, Suite Path Isolation & Holdout Mock/Report (`P1-11`)
- **Entry Gate:** Slice `F4.2` 100% hijau (`Gate-S` tercatat) & lolos stage review gate.
- **Objective:** Mengimplementasikan 5 metrik retrieval granular (`SPEC-F4 D4`) tanpa clamping dengan atribusi proxy jujur, mengisolasi penuh seluruh path output/raw/cache/regrade per suite (`SPEC-F4 D3`), dan memperluas mock/report holdout (`SPEC-F4 §5.2`).
- **Files Expected to Change / Add:**
  - `evals/scripts/lib/granular_metrics.mjs` *(baru — identitas dokumen eksak, `approved_versions`, presedensi ketat `chunk_id` + fallback exact normalized heading tanpa substring, potong Top-5 sebelum deduplikasi, penugasan target 1-ke-1 satu skala relevansi tanpa clamping, `partial_doc_only_hits_at_5`, penalti turn hilang di penyebut, `context_recall_citation_proxy` vs `context_recall_text: null` saat `truncated`/tanpa passage, agregasi keseluruhan + per segmen + per kategori)*
  - `evals/asserts/triage_asserts.mjs` *(tambahkan penegakan `turnDef.must_have_zero_citations === true` dengan memeriksa seluruh event sitasi turn — gabungan `turn.citations[]` dan `turn.finalCitations` — sehingga setiap hit sitasi terlarang menggagalkan kasus `{ pass: false, score: 0 }` secara seragam lintas mock [`run_eval.mjs:471`], live [`load_tests.mjs` + `normalizeLive`], dan regrade [`runFromRaw` → `normalizeLive`])*
  - `evals/scripts/run_eval.mjs` *(isolasi path penuh `evals/results/holdout/{holdout-latest.{json,md},holdout-live-raw.json,.promptfoo/,holdout-regrade.{json,md}}`; tolak/timpa `PROMPTFOO_CONFIG_DIR` warisan **sebelum** operasi filesystem apa pun pada kedua arah; resolusi `--cases` relatif sekali ke satu path absolut kanonis yang identik untuk validasi & child `cwd: evals/` [`load_tests.mjs:51–55`]; tegakkan canonical path containment termasuk alias sebelum mutasi FS; definisikan eksplisit `raw.cases_manifest_sha256` = SHA-256 byte berkas `cases.yaml` dan wajibkan KEDUANYA [digest byte `cases.yaml` eksak + ID kanonis, tolak digest hilang/basi meski ID tetap sama] pada `--from-raw`/regrade; paksa `TRIAGE_EVAL_DIAGNOSTIC=1` hanya untuk holdout setelah validasi `holdout_manifest.json`; perluas `hitsFor` & `runMock` menyertakan `segment` + `granular_retrieval` + fault injection positif/negatif termasuk `injectForbiddenCitation` + menulis JSON & Markdown terpisah; `main()` exit `1` bila `failed > 0` atau jumlah kasus `!= expected`)*
  - `evals/scripts/check_thresholds.mjs` *(tambah `dimensions.retrieval_quality.granular` aditif non-blocking; dukung `--suite holdout` dengan verifikasi tepat 120 kasus terhadap `holdout_manifest.json`, gagal fail-closed atas hasil hilang/rusak, `release_pass: false` selalu, dan blokir laporan holdout dari Release Mode F5)*
  - `evals/README.md` *(dokumentasikan holdout 120 kasus, katalog bukti, 3 data checks + 1 code guard, 5 metrik granular, pemisahan mock plumbing vs kualitas live, dan status terbuka probe 16-turn)*
  - `evals/tests/granular_metrics.test.mjs` *(baru — unit & integration tests RED→GREEN)*
- **Tests (RED First — Concrete Names, 1:1 dengan `SPEC-F4 §6`):**
  - `computes_exact_chunk_recall_precision_mrr_ndcg_at_5`
  - `ndcg_never_exceeds_one_with_wrong_section_same_doc_or_grade1_target`
  - `ndcg_handles_competing_targets_and_rank_ordering_without_clamping`
  - `rejects_wrong_chunk_id_stale_or_future_version_and_substring_heading`
  - `does_not_promote_rank_6_hit_after_top5_duplicate_and_penalizes_missing_turns`
  - `marks_text_coverage_unmeasured_on_truncated_or_missing_passage_and_labels_citation_proxy`
  - `integrates_into_7_dimension_report_without_breaking_f5`
  - `holdout_mock_run_outputs_separate_json_and_md_with_120_complete_cases_segment_breakdown_and_positive_negative_scores`
  - `holdout_mock_and_thresholds_fail_closed_on_missing_or_malformed_results`
  - `f5_three_hashes_unchanged_and_bidirectional_path_and_release_mode_isolation`
  - `rejects_inherited_promptfoo_config_dir_relative_cases_alias_and_stale_regrade_digest`
  - `fails_case_when_forbidden_citation_appears_on_must_have_zero_citations_turn_across_mock_live_and_regrade`
- **Acceptance:** `AC-F4-03`, `AC-F4-04`.
- **Verification Gates (`F4.3`):** Seluruh **`Gate-S`** (§1.4, dengan bukti aktual tercatat) + `node evals/scripts/run_eval.mjs --mock` (`90` kasus, `0` failed) + `node evals/scripts/run_eval.mjs --suite holdout --mock` (`120` kasus, `0` failed, JSON+MD terpisah di `evals/results/holdout/`) + bersihkan artefak hasil tak terlacak bila perlu.

### Slice `F4.4` — Archive-Aware & Active-Version Asset Queue, Single Snapshot, SHA-Race Lock & Web UI (`P1-12` + `A7`)
- **Entry Gate:** Slice `F4.3` 100% hijau (`Gate-S` tercatat) & lolos stage review gate.
- **Objective:** Menutup `P1-12` dan `A7` pada seluruh stack Rust + PostgreSQL + Web UI (0 migrasi, 0 dependency baru) termasuk snapshot tunggal `REPEATABLE READ READ ONLY`, proteksi race TOCTOU 2-koneksi, kompatibilitas audit event existing, seluruh caller terdampak, dan Playwright E2E.
- **Files Expected to Change / Add:**
  - **Rust Backend & Tests (`6` berkas):**
    - `crates/triage-engine/src/db/repositories/assets.rs` *(perluas `AssetFilter` dengan `impl Default` `exclude_archived: true, active_version_only: true`; tambah `doc_is_archived: bool` & `is_active_version: bool` pada `AssetSummary`; tambah `list_with_count` dalam satu transaksi `REPEATABLE READ READ ONLY`, `count`, `AssetScope`, `list_ids_by_sha256(..., scope)`, `decide_review_scoped` dengan kunci berkonflik **`sop_documents FOR UPDATE` → `sop_assets FOR UPDATE`** [dilarang `FOR KEY SHARE`, semantik row-lock PG 18] + verifikasi ulang join `a.doc_id == locked_doc.doc_id` bahkan tanpa filter `doc_id` request [`OutOfScope` pada mismatch] + `ReviewOutcome::OutOfScope`; kembalikan **`ApprovalReceipt` imutabel** [`asset_id`, `doc_id`, `doc_version`, `doc_revision_seq`, `content_sha256`, `approved_caption`, `reviewed_at`] pada `decide_review` & `decide_review_scoped`; tambah `InMemoryAssetRepository::with_documents` mencakup `approved_ids`, batasi `new()` hanya untuk unit test terisolasi)*
    - `crates/triage-engine/src/api/models.rs` *(`AssetListQuery`: `include_archived`, `include_inactive_versions` default `false`, tetap `deny_unknown_fields`; `AssetListResponse`: `total_matching: i64`; `AssetSummaryDto`: `doc_is_archived: bool`, `is_active_version: bool`)*
    - `crates/triage-engine/src/api/handlers/admin.rs` *(`list_assets` memanggil `list_with_count`; `BulkReviewAssetsRequest`: `include_archived`, `include_inactive_versions`; `BulkReviewAssetsResponse`: `skipped_out_of_scope: usize`; mode SHA memanggil `decide_review_scoped`, mode explicit IDs tetap terpisah; baik `bulk_review_assets` [`712–730`] maupun `review_asset` [`573–600`] mengindeks caption hanya dari `ApprovalReceipt` imutabel [tidak pernah membaca caption B dari `state.assets.get` ulang] dan menekan penulisan reindex basi bila pemeriksaan pasca-commit mendeteksi baris diganti/di-reset; skip reindex pada `Reject` & non-`Applied`; reuse `AuditEventKind::AssetApproved`/`AssetRejected` dengan `bulk: true`, `scope_mode`, flag, `skipped_out_of_scope_count` hanya saat `applied > 0`)*
    - `crates/triage-engine/tests/repositories_test.rs` *(perbarui struct literal `AssetFilter` pada baris `463` & `672`)*
    - `crates/triage-engine/tests/assets_gate_test.rs` *(tautkan `InMemoryDocumentRepository` ke `InMemoryAssetRepository::with_documents` + tes 4 kombinasi flag, unknown fields, role 403, pagination, hidden version `doc_is_archived=false`, audit opt-in & no-op, explicit IDs & skip reindex on reject, user gate unchanged)*
    - `crates/triage-engine/tests/postgres_live_test.rs` *(tes live-PG snapshot `REPEATABLE READ` termasuk empty page, bulk SHA filter, kedua urutan serial 2-koneksi [writer commit dulu → `OutOfScope` pada arsip/promosi v2; reviewer pegang `sop_documents FOR UPDATE` dulu → writer menunggu & join recheck tanpa filter `doc_id`], barrier test pasca-commit [commit digest A → upsert ganti baris ke digest B + caption B → re-read menekan indexing caption B], dan gerbang serving `user_kantor` nyata)*
  - **Web Portal & Tests (`7` berkas — memenuhi anggaran `>= 5` berkas):**
    - `web/src/lib/api/types.ts` *(`total_matching`, `doc_is_archived`, `is_active_version`, opsi filter)*
    - `web/src/lib/api/client.ts` *(serialisasi query `include_archived` & `include_inactive_versions`)*
    - `web/src/lib/api/client.test.ts` *(tes serialisasi query parameter)*
    - `web/src/features/admin/AssetsReviewPage.tsx` *(tampilkan `total_matching`, checkbox `"Sertakan dokumen arsip"`, badge `"Dokumen Arsip"` hanya saat `doc_is_archived === true`, reset cursor pada perubahan filter, segarkan total server pasca `decide`)*
    - `web/src/features/admin/AssetsReviewPage.test.tsx` *(perbarui fixture + tes total, filter/cursor reset, refresh total pasca keputusan)*
    - `web/src/app/routes.test.tsx` *(perbarui mock `api.listAssets` di baris `46` menambahkan `total_matching: 0` agar `web/tsconfig.json:30–32` lulus)*
    - `web/e2e/admin.spec.ts` *(uji Playwright `/admin/assets` desktop + mobile `390px` + `@axe-core/playwright` dengan fixture sintetis aman)*
- **Tests (RED First — Concrete Names, 1:1 dengan `SPEC-F4 §6`):**
  - Rust in-memory (`assets_gate_test.rs`):
    - `admin_asset_list_four_flag_combinations_and_hidden_version_not_marked_archived`
    - `admin_asset_list_rejects_unknown_fields_enforces_admin_role_and_preserves_user_gate`
    - `admin_asset_list_pagination_and_exact_total_matching`
    - `bulk_review_by_sha256_excludes_archived_and_inactive_and_audits_opt_in_and_noop`
    - `bulk_review_explicit_ids_bypasses_scope_by_design_and_skips_reindex_on_reject`
  - Rust live-PG (`postgres_live_test.rs`):
    - `pg_asset_list_with_count_uses_single_repeatable_read_snapshot_including_empty_page`
    - `pg_bulk_review_list_ids_by_sha256_excludes_archived_and_inactive`
    - `pg_bulk_review_sha256_race_concurrent_archive_skips_mutation_and_reindex`
    - `pg_bulk_review_sha256_race_concurrent_v2_promotion_skips_v1_mutation_and_reindex`
    - `pg_bulk_review_sha256_race_reviewer_lock_blocks_writer_until_commit_and_join_recheck`
    - `pg_approval_post_commit_upsert_barrier_suppresses_stale_reindex_and_never_indexes_new_caption`
    - `pg_user_asset_serving_gate_unchanged_across_archive_and_version_promotion`
  - Web Vitest & Playwright:
    - `serializes_asset_list_archive_and_version_query_flags` *(client.test.ts)*
    - `displays_server_total_matching_resets_cursor_on_filter_and_refreshes_totals_after_decision` *(AssetsReviewPage.test.tsx)*
    - `admin_assets_queue_desktop_mobile_390px_and_axe_a11y` *(web/e2e/admin.spec.ts)*
- **Acceptance:** `AC-F4-05`, `AC-F4-06`, `AC-F4-07`.
- **Verification Gates (`F4.4`):** Seluruh **`Gate-S`** (§1.4, termasuk seluruh Web gates + `pnpm --dir web run e2e` + bukti ketat `largest_chunk_bytes < 500_000`, dengan bukti aktual tercatat).

### Slice `F4.5` — T10 Runbook Reconciliation & `REPEATABLE READ READ ONLY` Wrapper/SQL (`P1-12`)
- **Entry Gate:** Slice `F4.4` 100% hijau (`Gate-S` + Web gates tercatat) & lolos stage review gate.
- **Objective:** Memperbaiki ketidakakuratan narasi di `T10-CURATION-BRIEF.md`, menambahkan rujukan rekonsiliasi di `UAT-SIGNOFF-CHECKLIST.md` (mempertahankan angka historis & membiarkan keputusan/tanda tangan Owner kosong), serta menyediakan skrip/wrapper rekonsiliasi `REPEATABLE READ READ ONLY` yang fail-closed atas target DB dan diuji bersama concurrent writer pada isolated PG.
- **Files Expected to Change / Add:**
  - `docs/runbooks/T10-CURATION-BRIEF.md` *(pertahankan angka historis `2026-12-13`; koreksi baris `21` terkait syarat filter `P1-12` untuk klaim penghapusan segera `613` aset; kualifikasi seluruh status historis termasuk baris `163`; jelaskan selisih `2.909` vs `2.910` sebagai inferensi tanpa bukti waktu independen; wajibkan eksekusi `reconcile-t10-assets.sh` dari satu snapshot sebelum kurasi)*
  - `docs/runbooks/UAT-SIGNOFF-CHECKLIST.md` *(tambah referensi `reconcile-t10-assets.sh` pada Section 4 baris `41`; **biarkan baris `42–43` `[ ]` dan Section 6 `81–87` kosong 100%**)*
  - `infra/scripts/reconcile-t10-assets.sql` *(baru — `BEGIN TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY; ... ROLLBACK;`, 6 query agregasi read-only termasuk 4 bucket eksklusi MECE, verifikasi `current_database()`, 0 PII/rahasia)*
  - `infra/scripts/reconcile-t10-assets.sh` *(baru, ber-LF — `set -euo pipefail`, pengaturan koneksi libpq eksplisit tanpa rahasia di argv/log, `EXPECTED_PGDATABASE`/`--expected-db` fail-closed bila hilang/salah, `PGOPTIONS="-c default_transaction_read_only=on"`, selesaikan `$SQL_FILE` deterministik relatif terhadap `SCRIPT_DIR` / repository root dan gagal fail-closed bila `.sql` hilang, `psql -X -v ON_ERROR_STOP=1 -f "$SQL_FILE"`)*
  - `crates/triage-engine/tests/postgres_live_test.rs` *(tambah 3 tes eksekusi nyata wrapper `.sh` + `.sql` pada isolated PG yang menyelesaikan path dari `CARGO_MANIFEST_DIR/../..` + `.current_dir(&repo_root)` dan gagal fail-closed bila berkas staged hilang/basi)*
- **VM Staging & Prasyarat Eksekusi (`N2` — Wajib Sebelum `F4.5` dan `F4.6`):** Karena `scripts/vm-cargo.ps1:10,21–24` dan `scripts/vm-cargo.sh:19,23–26` hanya memaketkan `Cargo.toml`, `Cargo.lock`, `crates`, `init.sh`, `CONSTRAINTS.md`, dan `knowledge` (tidak mengirim `infra/scripts/` dan tidak menghapus salinan lama pada VM daur ulang), sebelum menjalankan gate `F4.5` & `F4.6` di `lightvela-vm` wajib men-stage kedua berkas eksak `infra/scripts/reconcile-t10-assets.sh` dan `infra/scripts/reconcile-t10-assets.sql` (akhiran `LF`, mode executable `.sh`), memverifikasi kesamaan SHA-256 lokal vs remote + prasyarat executable (`bash`, `psql`), menjalankan wrapper dari repository root atau path teresolusi, dan gagal fail-closed jika salah satu berkas hilang atau basi.
- **Tests (RED First — Concrete Names, 1:1 dengan `SPEC-F4 §6`):**
  - `pg_t10_reconciliation_wrapper_runs_repeatable_read_isolated_pg_with_concurrent_writer_and_zero_mutations`
  - `pg_t10_reconciliation_wrapper_fails_closed_on_missing_or_wrong_target_db`
  - `pg_t10_reconciliation_wrapper_fails_on_absent_or_stale_staged_files`
- **Acceptance:** `AC-F4-08`.
- **Verification Gates (`F4.5`):** Stage & verifikasi SHA-256 lokal==remote + prasyarat (`bash`, `psql`, `LF`) untuk `infra/scripts/reconcile-t10-assets.{sh,sql}` di `lightvela-vm` (gagal bila hilang/basi) + seluruh **`Gate-S`** (§1.4, dengan bukti aktual tercatat) + `bash -n infra/scripts/reconcile-t10-assets.sh`.

### Slice `F4.6` — Full Workspace Verification, Fresh-Context Review & Phase 4 Close-Out
- **Entry Gate:** Slices `F4.1`–`F4.5` seluruhnya hijau (`Gate-S` tercatat per slice) & lolos stage review gate.
- **Objective:** Menjalankan seluruh gate close-out (`init.ps1`/`init.sh`, staging & verifikasi SHA-256/prasyarat `infra/scripts/reconcile-t10-assets.{sh,sql}` di `lightvela-vm`, `Gate-S` penuh, seluruh Web gates incl. `pnpm --dir web run e2e` & bukti `< 500_000` byte), mendelegasikan fresh-context `code-reviewer` hingga verdict `APPROVED`, menulis laporan bukti `docs/audit/PHASE-4B-DATASET-KNOWLEDGE-REPORT.md`, dan memperbarui state repo (`progress.md`, `feature_list.json`, `session-handoff.md`).
- **Files Expected to Change / Add:**
  - `docs/audit/PHASE-4B-DATASET-KNOWLEDGE-REPORT.md` *(baru — seluruh bukti terukur lintas `F4.1`–`F4.5`)*
  - `progress.md`, `feature_list.json`, `session-handoff.md` *(pembaruan state pasca verifikasi penuh)*
- **Exit Gate (`F4.6`):** `init.ps1`/`init.sh` PASS + stage & verifikasi SHA-256 lokal==remote + prasyarat (`bash`, `psql`, `LF`) untuk `infra/scripts/reconcile-t10-assets.{sh,sql}` di `lightvela-vm` (gagal bila hilang/basi) + seluruh **`Gate-S`** (§1.4) + seluruh Web gates termasuk `pnpm --dir web run e2e` (desktop, `390px`, axe) & bukti `< 500_000` byte + fresh-context `code-reviewer` verdict **`APPROVED`** (0 temuan CRITICAL/HIGH terbuka).

---

## 3. Urutan Rollback Terkoordinasi (`D8`)

Jika diperlukan rollback pada atau setelah implementasi Phase 4:
1. **Urutan Terbalik Ketat:** `F4.6` → `F4.5` → `F4.4` → `F4.3` → `F4.2` → `F4.1`.
2. **Koordinasi Versi Client/Server (`F4.4`):** Revert berkas Web (`web/src/...`, `web/e2e/admin.spec.ts`) **sebelum atau secara atomik bersama** backend Rust (`admin.rs`, `models.rs`, `assets.rs`) agar UI baru tidak memanggil backend lama yang menolak field asing (`#[serde(deny_unknown_fields)]`).
3. **Koordinasi CI/Validator (`F4.2` ↔ `F4.1`):** Revert step `.github/workflows/ci.yml` **sebelum atau secara atomik bersama** penghapusan `validate_holdout.mjs` / `check_holdout_isolation.mjs`.
4. **Verifikasi Ulang Pasca-Rollback:** Jalankan `node evals/scripts/validate_cases.mjs`, `node evals/scripts/validate_ci.mjs .github/workflows/ci.yml`, `CI=1 node --test evals/tests/*.test.mjs`, `cargo test --workspace -- --test-threads=1`, `cargo test -p triage-engine asset_review_gate`, dan `pnpm --dir web run typecheck && pnpm --dir web run test:cov`.
5. **Nol Migrasi / Nol Aksi Owner:** Tidak ada rollback skema PostgreSQL maupun pemulihan kurasi Owner yang diperlukan.
