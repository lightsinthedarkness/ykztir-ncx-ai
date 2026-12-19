# Implementation Plan — Phase 6: Deferred Backlog Hardening & ADR-004 (`plan-F6-backlog-hardening.md`)

- **Spec Acuan:** [spec/SPEC-F6-backlog-hardening.md](../spec/SPEC-F6-backlog-hardening.md)
- **ADR Acuan:** [docs/adr/ADR-004-typed-span-bound-claim-grounding.md](../docs/adr/ADR-004-typed-span-bound-claim-grounding.md)
- **Audit Acuan:** [docs/audit/PHASE-6A-BACKLOG-HARDENING-AUDIT.md](../docs/audit/PHASE-6A-BACKLOG-HARDENING-AUDIT.md)
- **Feature ID:** `F6-backlog-hardening`
- **Baseline Kode Ter-Commit:** `9cdbc6de9e1263d7c019c22cbafb738349bcce4a` (`main`, pasca commit & push Phase 5; working tree saat ini hanya memuat 5 dokumen untracked Phase 6A yang ikut ditinjau di Gate 0)
- **Status:** `proposed` (Menunggu review Phase 6A + persetujuan Owner atas ADR-004, Audit, Spec, Plan, & Todo pada Gate 0 sebelum memulai TDD `F6.1`)

---

## 1. Peta Tahapan, Prasyarat, & Checklist Wajib Transisi Slice

### 1.1 Urutan Ketergantungan Slice (`F6.1` → `F6.5`)

Eksekusi wajib berurutan ketat sesuai `AGENTS.md` (*Strict Step & Phase Discipline*) untuk menutup **9 masalah + 1 keputusan arsitektur lintas `N1`–`N3`**:

```text
F6.1 (Redesign verify_claim_grounding & claims_direct_execution — ADR-004 / D1: N1/H1 verifier+SSE, N2/C2, N3/C2 + Anti-Regresi)
  └─▶ F6.2 (Temporal Memory & Outbox Concurrency — D2 Version race kedua urutan commit + D3 F3.3 NEW-2 fencing lease penuh, 0 migrasi DB)
        └─▶ F6.3 (Evidence H2 / D4, Hermes Judge H7 / D5, & Asset Cap/Scroll/Retry H10 / D6, 0 migrasi DB)
              └─▶ F6.4 (Retrieval Quality — D7 BM25 quantity per-atribut & kredit overlap kanonis)
                    └─▶ F6.5 (Full Gate-S + init aktual, Fresh-Context Cross-Lab Review APPROVED, State Sync & Phase 6 Final Report)
```

### 1.2 Tabel Kepemilikan Slice

| Slice | Temuan & Keputusan | Acceptance Criteria | Lapisan Kode / Artefak | Gate Utama |
| :---: | :--- | :--- | :--- | :--- |
| **`F6.1`** | `Redesign` (`ADR-004`), `N1/H1`, `N2/C2`, `N3/C2` (`D1`) | `AC-F6-01`, `AC-F6-02` | `crates/triage-engine/src/agent/{verifier.rs,claim_grounding.rs,mod.rs}`, `crates/triage-engine/tests/{verifier_test.rs,sse_test.rs}` | `Gate-S` + 5 tes baru `f6_n1_*`..`f6_typed_span_*` (verifier + SSE streaming) + 100% existing `verifier_test`/`sse_test`/`streaming_test` |
| **`F6.2`** | `Version race` (`D2`), `F3.3 NEW-2` (`D3`) | `AC-F6-03`, `AC-F6-04` | `crates/triage-engine/src/memory/{mod.rs,service.rs,repo_postgres.rs,repo_memory.rs}`, `crates/triage-engine/src/api/handlers/admin.rs`, `crates/triage-engine/src/automation/service.rs`, `crates/triage-engine/tests/{postgres_live_test.rs,repositories_test.rs,f33_postgres_live_test.rs}` | `Gate-S` + live-PG concurrency tests (kedua urutan commit `Version race` dengan barrier & outbox ditahan + fencing lease penuh `consistency_tick`) |
| **`F6.3`** | `H2` (`D4`), `H7` (`D5`), `H10` (`D6`) | `AC-F6-05`, `AC-F6-06`, `AC-F6-07` | `crates/triage-engine/src/{state/machine.rs,retrieval.rs,api/sse.rs,api/handlers/{sessions_analysis.rs,sessions.rs,admin.rs},db/repositories/assets.rs}`, `crates/hermes-eval/src/{sampler.rs,source/{postgres.rs,langfuse.rs},evaluator/{mod.rs,local_judge.rs,jev_score.rs},pipeline.rs}`, `crates/sop-memory-rag/src/{transport.rs,store.rs}`, `crates/triage-engine/tests/{sse_test.rs,assets_gate_test.rs,support/asset_review.rs,agent_loop_test.rs,compaction_probe_test.rs,compaction_test.rs,router_test.rs,state_machine_test.rs,verifier_test.rs}`, `crates/hermes-eval/tests/pipeline_e2e_test.rs`, `crates/sop-memory-rag/tests/versioning_test.rs` | `Gate-S` + 6 tes baru `f6_h2_*`, `f6_h7_*`, `f6_h10_*` + `asset_review_gate` guard + kontrak lama `assets_gate_test.rs:770–801` tetap hijau |
| **`F6.4`** | `BM25 quantity` (`D7`) | `AC-F6-08` | `crates/sop-memory-rag/src/engine.rs`, `crates/sop-memory-rag/tests/retrieval_gate_test.rs` | `Gate-S` + 2 tes deterministik `f6_bm25_quantity_*` (SOP & DomainPack) |
| **`F6.5`** | Full Verification, Review & Close-Out | `AC-F6-09` (seluruh `AC-F6-01`–`09`) | `tasks/todo-F6-backlog-hardening.md`, `feature_list.json`, `progress.md`, `session-handoff.md`, laporan akhir Phase 6 (`docs/audit/PHASE-6-BACKLOG-HARDENING-REPORT.md` atau nama dari Coordinator) | Full `Gate-S` (termasuk `init` aktual + `gitleaks` git & `--no-git`) + fresh-context cross-lab code review **`APPROVED`** + 3 hash F5 utuh + UAT signoff `42–43`/`81–87` kosong |

### 1.3 Checklist Wajib Transisi Slice Bersama (`Gate-S` — Wajib Sebelum Setiap Transisi Slice)

Setiap slice (`F6.1` → `F6.5`) **wajib** lulus seluruh perintah berikut dan **mencatat keluaran aktualnya per slice**:
1. **Baseline & Close-Out `init` (`AGENTS.md:18, 77–81`):** Jalankan aktual `powershell -ExecutionPolicy Bypass -File .\init.ps1` (dan/atau `./init.sh` pada Linux/VM) pada Gate 0 baseline dan `F6.5` close-out. Bila terhalang oleh kendala host yang diketahui (`FINAL-REMEDIATION-REPORT.md:185`), catat keluaran blocker `init` aktual secara eksplisit dan terpisah dari bukti parsial/ekuivalen VM+host.
2. **LF Verification:** Seluruh berkas teks baru/diubah berakhiran `LF` (`0` `CRLF`).
3. **Rust Formatting & Lint (`lightvela-vm`):** `cargo fmt --all -- --check` (`0` diff) dan `cargo clippy --workspace --all-targets -- -D warnings` (`0` warnings).
4. **Live-PG Preflight & Workspace Tests (`lightvela-vm`):** `TRIAGE_TEST_DATABASE_URL` non-kosong pada isolated PostgreSQL (reset DB gate sebelum run bersih) + `cargo test --workspace -- --test-threads=1` (`100%` pass, `0` failed, `0` ignored).
5. **5 Focused Security/Policy Guards:** `cargo test -p sop-core secret_scrubber`, `cargo test -p triage-engine input_scrub`, `cargo test -p triage-engine asset_review_gate`, `cargo test --workspace zero_db_policy -- --test-threads=1` (`3/3`), `cargo test -p triage-engine jev_redaction`.
6. **Coverage (`>= 80%`):** `cargo llvm-cov --workspace --fail-under-lines 80 -- --test-threads=1`.
7. **Training Pytest (100% PASS):** `pytest training/tests -q` (atau ekuivalen `uv run --with pytest` di host) — `54 passed + 22 subtests, 0 failed`.
8. **Evals & Validators (`CI=1`):** `CI=1 node --test evals/tests/*.test.mjs`, `validate_cases.mjs` (`90` kasus + 3 hash F5 utuh), `validate_holdout.mjs` (`120` kasus), `check_holdout_isolation.mjs` (`overlap=0`), `validate_domain_pack.mjs`, `validate_ci.mjs .github/workflows/ci.yml`, `seed_fixtures.mjs --check`, `run_eval.mjs --mock` (`90/90`), `run_eval.mjs --suite holdout --mock` (`120/120`, `release_pass=false`).
9. **Web Portal Gates (wajib bila `web/` tersentuh):** `pnpm --dir web run typecheck`, `lint`, `test:cov`, `build` (VM bila esbuild `EPERM`), `check:bundle` (`< 500_000 B`), `check:offline`, Playwright E2E relevan.
10. **Security (Git + Working Tree), Harness & Review:** `gitleaks detect --source . --redact --no-banner` (`0` leaks) **DAN** `gitleaks detect --source . --no-git --redact --no-banner` (`0` leaks untuk perubahan belum di-commit), `100x verify status` (`2/2` holds), diff review + adversarial audit per slice (`0` CRITICAL / `0` HIGH).

---

## 2. Rincian Implementasi Per Slice (`F6.1`–`F6.5`)

Setiap slice (`F6.1`–`F6.4`) **wajib** mengikuti siklus TDD ketat: **RED (tulis tes gagal & catat output gagal) → GREEN (implementasi arsitektural bersih) → REFACTOR & Re-Verify → `Gate-S` + Slice Diff Review & Adversarial Audit**.

### Slice `F6.1` — Redesign `verify_claim_grounding` & `claims_direct_execution` (`ADR-004` / `D1`)
- **Entry Gate:** Review Phase 6A `APPROVED`, Owner menyetujui Gate 0 (`ADR-004`, `PHASE-6A-BACKLOG-HARDENING-AUDIT.md`, `SPEC-F6`, `plan-F6`, `todo-F6`), dan baseline kode `9cdbc6d` (+ 5 dokumen Phase 6A) terverifikasi termasuk eksekusi `init` aktual (atau catatan blocker + bukti parsial terpisah).
- **Objective:** Menghentikan pola patch-regex/daftar-kata per kasus dengan mengganti mesin internal `verify_claim_grounding` & `claims_direct_execution` menjadi representasi klaim **typed + span-bound** (`ClaimSpan`, `TypedClaim` dengan `source_id`, `ClaimKind`, lexer signed decimal pra-split, tokenisasi filename case-insensitive berbasis konteks sintaksis, prioritas peran gramatikal `"manual"`, target binding lokal & aturan target ambigu, carry multi-baris sampai predikat & target selesai, aturan aman flush predikat tanpa target) dengan mempertahankan 100% kompatibilitas API publik dan menguji langsung kedua jalur SSE flush (`sessions.rs:454–528, 983–999`).
- **Files Expected to Change / Add:**
  - `crates/triage-engine/src/agent/claim_grounding.rs` *(baru — `ClaimSpan`, `TypedClaim { span, source_id, clause_id, targets, kind }`, `ClaimKind`, `ExecutionPredicateRole`, lexer `SignedDecimal` pra-split, tokenisasi filename berbasis konteks sintaksis independen kapitalisasi, sub-clause splitter + target binding lokal + aturan target ambigu + isolasi batas sumber, dan typed execution clause classifier dengan prioritas peran gramatikal & carry sampai predikat+target)*
  - `crates/triage-engine/src/agent/verifier.rs` *(delegasikan `verify_claim_grounding`, `claims_direct_execution`, `has_incomplete_first_person_lead`, dan `is_non_terminating_dot` ke `claim_grounding.rs`; hapus flat-bag `EvidenceSpan` dan heuristik word-list rapuh; pertahankan seluruh signature & tipe publik)*
  - `crates/triage-engine/src/agent/mod.rs` *(daftarkan sub-modul privat `claim_grounding`)*
  - `crates/triage-engine/tests/verifier_test.rs` *(tambah 4 tes RED→GREEN Phase 6 meliputi variasi kapitalisasi, koordinasi 2 target, tanda terpisah, ambiguitas `"manual"`, batas sumber, kontrol positif; pertahankan 100% tes existing)*
  - `crates/triage-engine/tests/sse_test.rs` *(tambah 1 tes SSE streaming RED→GREEN menguji kedua contoh persis `N1` sebagai delta SSE melintasi newline flush `sessions.rs:454–528`, blank line, carry 3 baris sampai target, dan tail flush `sessions.rs:983–999`: nol token klaim terlarang & kalimat aman lolos selaras `sse_test.rs:5140–5183`)*
- **Tests (RED First — Concrete Names, 1:1 dengan `SPEC-F6 §5`):**
  - `f6_n1_wrapped_adverb_execution_claim_blocked_and_reading_guide_not_overblocked`
  - `f6_n1_sse_streaming_blocks_wrapped_adverb_and_3line_target_with_zero_token_leak_and_streams_safe_guide`
  - `f6_n2_cross_target_quantity_and_mixed_case_filename_resolved_by_typed_spans`
  - `f6_n3_separated_unicode_minus_quantity_rejected_against_positive_evidence`
  - `f6_typed_span_claim_grounding_preserves_legacy_true_positives_and_rejects_all_7_adversarial_groups`
- **Acceptance:** `AC-F6-01`, `AC-F6-02`.
- **Verification Gates (`F6.1`):** Seluruh **`Gate-S`** (§1.3) + 0 dependency baru + 0 perubahan pemanggil publik yang memecahkan kontrak.
- **DoD (`F6.1`):** 5 tes baru + 100% existing `verifier_test`/`sse_test`/`streaming_test` hijau, `Gate-S` tercatat per slice, diff review & adversarial audit `0` CRITICAL/`0` HIGH.

### Slice `F6.2` — Temporal Memory & Outbox Concurrency (`Version race` & `F3.3 NEW-2` / `D2`–`D3`)
- **Entry Gate:** Slice `F6.1` 100% hijau (`Gate-S` tercatat) & lolos stage review gate.
- **Objective:** Menjamin `Version race` pada **kedua urutan commit sejak commit** (in-tx invalidation di `register_ingest`/`archive_document`, `FOR SHARE ORDER BY doc_id` + derivasi `(doc_id, doc_version)` langsung dari `input.edges` di `record_episode` tanpa field Serde baru, validasi ulang revisi/versi/arsip job outbox di bawah `FOR UPDATE`, urutan entity upsert deterministik), dan memecah `AutomationService::consistency_tick` menjadi transaksi singkat + protokol lease/fencing berbasis `clock_timestamp()` di **setiap transaksi mutasi singkat** (`inspect_registry_row`, `scan_feedback`, renewal, release saat error, finalize) sehingga `0` transaksi PG luar terbuka saat memanggil `scan_pages`/Qdrant (`F3.3 NEW-2`), keduanya dengan **0 migrasi DB baru**.
- **Files Expected to Change / Add:**
  - `crates/triage-engine/src/memory/mod.rs` *(pertahankan `RecordEpisodeInput` tanpa field Serde baru; tambahkan kontrak internal/helper fencing revisi outbox untuk `SopRevision`/`SopArchive` jika diperlukan)*
  - `crates/triage-engine/src/memory/service.rs` *(pertahankan early-filter summary di `sync_incident_summary` dan teruskan metadata revisi yang diharapkan pada jalur outbox `record_sop_revision`/`record_sop_archive`)*
  - `crates/triage-engine/src/memory/repo_postgres.rs` *(turunkan `(doc_id, doc_version)` dari `input.edges` di bawah `FOR SHARE ORDER BY doc_id` untuk `IncidentSummary`; sediakan helper invalidasi in-tx untuk dipanggil `admin.rs`; validasi ulang `(revision_seq, active_version, is_archived)` di bawah `FOR UPDATE` pada mutasi temporal outbox; urutkan `upsert_entity` deterministik menurut `(entity_kind, canonical_key)`)*
  - `crates/triage-engine/src/api/handlers/admin.rs` *(panggil helper invalidasi `temporal_edges` tak berlaku di dalam transaksi write `register_ingest` `:182–199` dan `archive_document` `:440–452`)*
  - `crates/triage-engine/src/memory/repo_memory.rs` *(paritas validasi aktif & invalidasi atomik di dalam kunci mutex `record_episode`)*
  - `crates/triage-engine/src/automation/service.rs` *(teruskan revisi yang diharapkan ke jalur temporal outbox `:800–817`; tambahkan field lease `#[serde(default)]` pada `SyncCursor` & `busy: bool` pada `ConsistencyOutcome`; pecah `AutomationService::consistency_tick` `:962–1079` menjadi transaksi singkat berbasis `clock_timestamp()` dengan TTL, renewal, status `busy`, takeover, dan wajib `assert_lease_held_in_tx(cycle, token, unexpired)` pada `inspect_registry_row` `:1143–1180`, `scan_feedback` `:1202–1212`, renewal, release saat error, & finalize)*
  - `crates/triage-engine/tests/{postgres_live_test.rs,repositories_test.rs,f33_postgres_live_test.rs}` *(tambah 4 tes RED→GREEN mencakup kedua urutan commit dengan barrier, outbox ditahan, job lama, rollback `v2 → v1`, zero outer tx pada pool kecil, status busy, takeover saat scan tertahan, audit/repair/cursor fencing, reset saat konvergen, dan pemulihan error)*
- **Tests (RED First — Concrete Names, 1:1 dengan `SPEC-F6 §5`):**
  - `f6_pg_incident_summary_concurrent_sop_promotion_or_archive_never_writes_stale_active_edges`
  - `f6_in_memory_temporal_memory_validates_active_version_atomically_inside_record_episode`
  - `f6_consistency_sync_holds_zero_outer_pg_transaction_across_qdrant_scan_pages`
  - `f6_consistency_sync_concurrent_workers_fence_cursor_updates_without_pool_starvation`
- **Acceptance:** `AC-F6-03`, `AC-F6-04`.
- **Verification Gates (`F6.2`):** Seluruh **`Gate-S`** (§1.3) + verifikasi `0` migrasi SQL baru (`migrations/` `0` diff).
- **DoD (`F6.2`):** 4 tes baru + seluruh `f33_postgres_live_test`/`postgres_live_test`/`repositories_test` hijau, `Gate-S` tercatat, diff review & adversarial audit `0` CRITICAL/`0` HIGH.

### Slice `F6.3` — Evidence (`H2`), Hermes Judge (`H7`), & Asset Cap/Scroll/Retry (`H10`) (`D4`–`D6`)
- **Entry Gate:** Slice `F6.2` 100% hijau (`Gate-S` tercatat) & lolos stage review gate.
- **Objective:** Mempertahankan `visible_evidence_sha256` & `truncated` pada konfirmasi sitasi `CONFIRM → VERDICT` dengan inventaris lengkap 23 konstruktor Rust `Citation` (`H2`); menyusun satu excerpt berbujet beruang referensi eksplisit + `judge_evidence` akurat (memisahkan terpotong via `EvidenceExclusionReason::BudgetExceeded`) + hash teks logis pra-XML-escape + non-atribusi Jev E1 (`H7`); serta menutup 3 celah `H10` (hapus empty-assets bypass, scroll per halaman via cursor opaque + batch berbatas + fake scroll realistis, dan pemulihan publikasi belum lengkap untuk single, bulk ID, dan bulk SHA tanpa menulis ulang replay sukses, menghormati kontrak `assets_gate_test.rs:770–801`).
- **Files Expected to Change / Add:**
  - `crates/triage-engine/src/state/machine.rs` *(tambah field `Option` `visible_evidence_sha256` & `truncated` pada `Citation` dengan `#[serde(default, skip_serializing_if = "Option::is_none")]`)*
  - `crates/triage-engine/src/{retrieval.rs,api/sse.rs,api/handlers/{sessions_analysis.rs,sessions.rs}}` *(propagasikan kedua field di `parse_stored_analysis`, `CitationHit::from(&Citation)`, `select_turn_evidence`; perbarui konstruktor `Citation` produksi `retrieval.rs:319`, `sse.rs:331`, `sessions.rs:3310,3321`; jaga `LegacyCitationHit` 7-field & pembacaan objek JSONB `hits` lama `db/repositories/sessions.rs:665–678`)*
  - `crates/triage-engine/tests/{agent_loop_test.rs,compaction_probe_test.rs,compaction_test.rs,router_test.rs,state_machine_test.rs,verifier_test.rs}` *(selaraskan 18 literal `Citation { ... }` tes terinventarisasi)*
  - `crates/hermes-eval/src/{sampler.rs,source/postgres.rs,source/langfuse.rs,evaluator/mod.rs,evaluator/local_judge.rs,evaluator/jev_score.rs,pipeline.rs}` *(ubah `PostgresTraceSource::load_candidates` menyusun satu excerpt berbujet beruang referensi eksplisit + turunkan `judge_evidence` hanya dari referensi yang masuk & pisahkan yang terpotong dengan `EvidenceExclusionReason::BudgetExceeded`; selaraskan hashing teks logis pra-XML-escape di `LocalJudgeEvaluator`; jaga `JevScoreEvaluator` E1 tidak mengatribusikan excerpt lokal; perbarui konstruktor `TraceCandidate`/`EvalVerdict` terinventarisasi; propagasikan metadata zero-PII di `EvalVerdict`/`HermesPipeline`)*
  - `crates/sop-memory-rag/src/{transport.rs,store.rs}` *(hapus bypass `enforce_asset_review = !result.assets.is_empty()` `:491`; tambahkan scroll per halaman dengan cursor opaque pada `QdrantTransport` & proses `reindex_approved_asset_caption` per halaman dengan batch embed/upsert berbatas mengacu `UpsertOptions::default().batch_size`/`LONG_CHUNK_CHAR_THRESHOLD`/`UPSERT_POINTS_BATCH_SIZE` dan hanya menulis chunk yang belum sesuai; tambah inspeksi read-only / check-before-write bila diperlukan)*
  - `crates/triage-engine/src/db/repositories/assets.rs`, `crates/triage-engine/src/api/handlers/admin.rs`, & `crates/triage-engine/tests/support/asset_review.rs` *(pisahkan pemilihan `pending_review` vs pemulihan publikasi belum lengkap untuk single, bulk ID, dan bulk SHA dengan filter scope & batas 500; bangun `ApprovalReceipt` dari `reviewed_by`/`reviewed_at` tersimpan di bawah guard `assets.rs:278–317, 676–696`; pastikan replay approval yang sudah terpublikasi = `0` write tambahan & `caption_indexed: false` sehingga `assets_gate_test.rs:770–801` tetap hijau; `Reject`/`Conflict`/`OutOfScope` tetap `0` reindex)*
  - `crates/triage-engine/tests/{sse_test.rs,assets_gate_test.rs}`, `crates/hermes-eval/tests/pipeline_e2e_test.rs`, `crates/sop-memory-rag/tests/versioning_test.rs` *(lengkapi fake scroll realistis di `versioning_test.rs`; tambah 6 tes RED→GREEN; selaraskan fixture `IngestResult` sintetis bila terdampak `H10a`)*
- **Tests (RED First — Concrete Names, 1:1 dengan `SPEC-F6 §5`):**
  - `f6_h2_confirm_to_verdict_preserves_visible_evidence_sha256_and_truncated_metadata`
  - `f6_h2_legacy_stored_citations_without_visible_hash_remain_backward_compatible`
  - `f6_h7_trace_candidate_retains_judge_evidence_matching_exact_evaluated_excerpt_hash`
  - `f6_h10_upsert_blocks_unapproved_captions_even_when_assets_vec_is_empty`
  - `f6_h10_reindex_approved_asset_caption_paginates_beyond_2048_chunks`
  - `f6_h10_unchanged_approval_retry_reindexes_after_transient_store_failure_and_reject_never_reindexes`
- **Acceptance:** `AC-F6-05`, `AC-F6-06`, `AC-F6-07`.
- **Verification Gates (`F6.3`):** Seluruh **`Gate-S`** (§1.3) + `asset_review_gate` guard PASS + `0` migrasi DB baru.
- **DoD (`F6.3`):** 6 tes baru + kontrak lama `assets_gate_test.rs:770–801` + seluruh workspace hijau, `Gate-S` tercatat, diff review & adversarial audit `0` CRITICAL/`0` HIGH.

### Slice `F6.4` — Retrieval Quality: `BM25 quantity` (`D7`)
- **Entry Gate:** Slice `F6.3` 100% hijau (`Gate-S` tercatat) & lolos stage review gate.
- **Objective:** Menambahkan evaluasi konflik kuantitas **per kuantitas/dimensi** (menolak 2 pasangan dengan 1 konflik maupun konflik nilai & satuan dalam dimensi sama) dan kredit overlap kanonis untuk kueri pendek dua arah (`"timeout 30 menit"` ↔ `"timeout 30m"`) tanpa melemahkan syarat konteks minimal 2 token di dalam `has_sufficient_bm25_lexical_coverage` (`crates/sop-memory-rag/src/engine.rs:125–130, 313–403`) untuk jalur SOP maupun DomainPack.
- **Files Expected to Change / Add:**
  - `crates/sop-memory-rag/src/engine.rs` *(tambah ekstraktor kuantitas+satuan+dimensi deterministik, evaluasi konflik per kuantitas/dimensi sebelum rasio overlap, dan kredit overlap bentuk kanonis dengan syarat minimal `>= 1` token konteks non-kuantitas)*
  - `crates/sop-memory-rag/tests/retrieval_gate_test.rs` *(tambah 2 tes deterministik RED→GREEN mencakup kueri pendek dua arah, dua pasangan dengan satu konflik, bentuk signed/satuan rapat, pengecualian versi/langkah, serta jalur SOP & DomainPack)*
- **Tests (RED First — Concrete Names, 1:1 dengan `SPEC-F6 §5`):**
  - `f6_bm25_quantity_conflict_rejects_mismatched_number_or_unit_across_3_of_4_overlap`
  - `f6_bm25_quantity_accepts_exact_and_synonym_unit_matches_without_regressing_non_numeric_queries`
- **Acceptance:** `AC-F6-08`.
- **Verification Gates (`F6.4`):** Seluruh **`Gate-S`** (§1.3) + seluruh `retrieval_gate_test` & evals PASS.
- **DoD (`F6.4`):** 2 tes baru + seluruh `sop-memory-rag` & workspace hijau, `Gate-S` tercatat, diff review & adversarial audit `0` CRITICAL/`0` HIGH.

### Slice `F6.5` — Full Verification, Fresh-Context Cross-Lab Review & Close-Out
- **Entry Gate:** Seluruh `F6.1`–`F6.4` 100% hijau (`Gate-S` & audit per slice tercatat).
- **Objective:** Menjalankan seluruh rantai verifikasi `Gate-S` penuh (termasuk eksekusi `init.ps1`/`init.sh` aktual atau laporan blocker eksplisit terpisah + `gitleaks` git & `--no-git`), menyelesaikan fresh-context cross-lab code review hingga verdict **`APPROVED`** (`0` CRITICAL / `0` HIGH / `0` MEDIUM), menyinkronkan seluruh state files, dan menyusun laporan akhir Phase 6 dengan bukti gate aktual (dibandingkan secara jujur terhadap baseline Phase 5).
- **Files Expected to Change / Add:**
  - `tasks/todo-F6-backlog-hardening.md` *(sinkronisasi status checkbox sesuai bukti aktual)*
  - `feature_list.json`, `progress.md`, `session-handoff.md` *(sinkronisasi state & bukti verifikasi)*
  - Laporan akhir Phase 6 (`docs/audit/PHASE-6-BACKLOG-HARDENING-REPORT.md` atau nama file dari Coordinator)
- **Tests / Checks (`AC-F6-09`):**
  - Eksekusi `init.ps1`/`init.sh` aktual (`AGENTS.md:18, 77–81`; bila terhalang kendala host, catat blocker aktual & bukti parsial VM+host secara terpisah).
  - Full `Gate-S` (Rust fmt/clippy/workspace live-PG/5 guards/`llvm-cov >= 80%`, `pytest training/tests -q` `54 passed + 22 subtests, 0 failed`, evals/validators, Web gates bila `web/` tersentuh, `gitleaks` git + `--no-git` `0`, `100x verify status` `2/2`).
  - Fresh-context cross-lab code review **`APPROVED`**.
  - Invarian utuh: `0` migrasi DB baru, `0` dependency baru, 3 hash F5 utuh (`cases.yaml` `12d19241...`, `case_ids_sha256` `f769270b...`, `release_manifest.json` `39e215fd...`), `UAT-SIGNOFF-CHECKLIST.md:42–43` tetap `[ ]` & Section 6 (`81–87`) tetap kosong, `0` `CRLF`.
- **Acceptance:** `AC-F6-09` (seluruh `AC-F6-01`–`AC-F6-09`).
- **DoD (`F6.5`):** Full `Gate-S` hijau, fresh-context cross-lab review `APPROVED`, laporan akhir + state sinkron bersih, siap review & approval commit Owner (tanpa commit/push/deploy tanpa persetujuan Owner).
