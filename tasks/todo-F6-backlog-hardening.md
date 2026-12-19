# Task Checklist — Phase 6: Deferred Backlog Hardening & ADR-004 (`todo-F6-backlog-hardening.md`)

- **Feature ID:** `F6-backlog-hardening`
- **Spec:** [spec/SPEC-F6-backlog-hardening.md](../spec/SPEC-F6-backlog-hardening.md)
- **Plan:** [tasks/plan-F6-backlog-hardening.md](plan-F6-backlog-hardening.md)
- **ADR:** [docs/adr/ADR-004-typed-span-bound-claim-grounding.md](../docs/adr/ADR-004-typed-span-bound-claim-grounding.md)
- **Audit:** [docs/audit/PHASE-6A-BACKLOG-HARDENING-AUDIT.md](../docs/audit/PHASE-6A-BACKLOG-HARDENING-AUDIT.md)
- **Baseline Kode Ter-Commit:** `9cdbc6de9e1263d7c019c22cbafb738349bcce4a` (`main`, pasca commit & push Phase 5; working tree saat ini hanya memuat 5 dokumen untracked Phase 6A yang ikut ditinjau di Gate 0)
- **Status:** `done` — Implementasi dan verifikasi per slice selesai. Dokumen penutupan F6.5 tersedia. Fresh-context cross-lab final review APPROVED (ronde 2). Menunggu persetujuan commit Owner. Belum ada commit/push. 50 kotak tercentang dan 26 terbuka, termasuk 17 kotak RED yang sengaja dibiarkan terbuka.
- **Aturan Eksekusi (`AGENTS.md`):** Kerjakan berurutan ketat (`Gate 0` → `F6.1` → `F6.2` → `F6.3` → `F6.4` → `F6.5`) untuk menutup **9 masalah + 1 keputusan arsitektur lintas `N1`–`N3`**. Dilarang melompati slice, dilarang menambah migrasi SQL atau dependency baru tanpa persetujuan eksplisit Owner, dilarang melemahkan `CONSTRAINTS.md`/`PRD.md`/`ADR-001`–`ADR-003`, dilarang mengubah 90 kasus F5 / 3 hash F5 / 120 holdout F4 / laporan Phase 1–5, dan dilarang mengisi keputusan kurasi atau tanda tangan Owner (`UAT-SIGNOFF-CHECKLIST.md:42–43, 81–87`).

---

## Gate 0 — Phase 6A Docs Review & Owner Approval

- [ ] Review arsitektur Phase 6A memverifikasi 5 dokumen untracked (`ADR-004`, `PHASE-6A-BACKLOG-HARDENING-AUDIT.md`, `SPEC-F6`, `plan-F6`, `todo-F6`) konsisten 1:1 terhadap baseline kode aktual HEAD `9cdbc6d` (`APPROVED`).
- [ ] Owner meninjau & menyetujui `docs/adr/ADR-004-typed-span-bound-claim-grounding.md` (status `Proposed` → `Accepted` saat disetujui).
- [ ] Owner meninjau & menyetujui `docs/audit/PHASE-6A-BACKLOG-HARDENING-AUDIT.md`.
- [ ] Owner meninjau & menyetujui `spec/SPEC-F6-backlog-hardening.md` (termasuk `D1`–`D7`, `AC-F6-01`–`AC-F6-09`, penyempurnaan kontrak replay `H10c` atas `SPEC-F4:200`, dan parameter default §7.3).
- [ ] Owner meninjau & menyetujui `tasks/plan-F6-backlog-hardening.md` dan `tasks/todo-F6-backlog-hardening.md`.
- [ ] Jalankan baseline health check aktual pada `9cdbc6d`: `powershell -ExecutionPolicy Bypass -File .\init.ps1` (dan/atau `./init.sh` pada Linux/VM sesuai `AGENTS.md:18, 77–81`); jika terhalang kendala host (`FINAL-REMEDIATION-REPORT.md:185`), catat keluaran blocker `init` aktual secara terpisah dari bukti parsial VM+host.

---

## Checklist Wajib Transisi Slice Bersama (`Gate-S` — Acuan Wajib Setiap Slice `F6.1`–`F6.5`)

Sebelum berpindah ke slice berikutnya, setiap slice **wajib** menjalankan seluruh gerbang berikut dan mencatat keluaran aktualnya per slice (tidak ditunda ke `F6.5`):
- Eksekusi aktual `init.ps1`/`init.sh` pada Gate 0 baseline & `F6.5` close-out (bila terhalang kendala host, catat blocker aktual & bukti parsial VM+host secara terpisah).
- Verifikasi akhiran `LF` (`0` `CRLF`) untuk seluruh berkas teks baru/diubah.
- `cargo fmt --all -- --check` (`0` diff) & `cargo clippy --workspace --all-targets -- -D warnings` (`0` warnings) di `lightvela-vm`.
- Preflight `TRIAGE_TEST_DATABASE_URL` non-kosong pada isolated PostgreSQL (reset DB gate) + `cargo test --workspace -- --test-threads=1` (`100%` pass, `0` failed, `0` ignored).
- 5 focused guards: `secret_scrubber`, `input_scrub`, `asset_review_gate`, `zero_db_policy` (`3/3`), `jev_redaction`.
- `cargo llvm-cov --workspace --fail-under-lines 80 -- --test-threads=1` (`>= 80%` lines).
- `pytest training/tests -q` (atau ekuivalen `uv run --with pytest`): **100% PASS (`54 passed + 22 subtests, 0 failed`)**.
- Evals & validators (`CI=1`): `CI=1 node --test evals/tests/*.test.mjs`, `validate_cases.mjs` (`90` kasus + 3 hash F5 utuh), `validate_holdout.mjs` (`120`), `check_holdout_isolation.mjs` (`overlap=0`), `validate_domain_pack.mjs`, `validate_ci.mjs .github/workflows/ci.yml`, `seed_fixtures.mjs --check`, `run_eval.mjs --mock` (`90/90`) & `--suite holdout --mock` (`120/120`, `release_pass=false`).
- Web gates (wajib bila `web/` tersentuh): `typecheck`, `lint`, `test:cov`, `build`, `check:bundle` (`< 500_000 B`), `check:offline`, Playwright E2E relevan.
- `gitleaks detect --source . --redact --no-banner` (git, `0` leaks) **DAN** `gitleaks detect --source . --no-git --redact --no-banner` (working tree belum di-commit, `0` leaks), serta `100x verify status` (`2/2` holds).

---

## Slice F6.1 — Redesign `verify_claim_grounding` & `claims_direct_execution` (`ADR-004` / `D1`)

- [ ] **RED Tests (`F6.1` — tulis 5 tes gagal lebih dulu & catat output gagal sebelum implementasi):**
  - [x] `crates/triage-engine/tests/verifier_test.rs`: `f6_n1_wrapped_adverb_execution_claim_blocked_and_reading_guide_not_overblocked`
  - [ ] `crates/triage-engine/tests/sse_test.rs`: `f6_n1_sse_streaming_blocks_wrapped_adverb_and_3line_target_with_zero_token_leak_and_streams_safe_guide`
  - [x] `crates/triage-engine/tests/verifier_test.rs`: `f6_n2_cross_target_quantity_and_mixed_case_filename_resolved_by_typed_spans`
  - [x] `crates/triage-engine/tests/verifier_test.rs`: `f6_n3_separated_unicode_minus_quantity_rejected_against_positive_evidence`
  - [x] `crates/triage-engine/tests/verifier_test.rs`: `f6_typed_span_claim_grounding_preserves_legacy_true_positives_and_rejects_all_7_adversarial_groups`
- [x] **GREEN Implementation (`F6.1` — 0 dependency baru, 0 migrasi DB, API publik 100% kompatibel):**
  - [x] `crates/triage-engine/src/agent/claim_grounding.rs` (+ daftar modul di `agent/mod.rs`): implementasikan `ClaimSpan { start, end }`, `TypedClaim` dengan `source_id`, `ClaimKind`, lexer `SignedDecimal` pra-whitespace-split (`U+2212 −`, `U+FE63`, `U+FF0D`, ASCII `-`/`+` terpisah spasi pasca `=`/`:`), tokenisasi filename case-insensitive berbasis konteks sintaksis (bukan kapitalisasi), sub-clause splitter + target binding lokal + aturan target ambigu + isolasi batas `PromptChunk`, dan typed execution clause classifier (prioritas peran gramatikal `"manual"` adverbia vs nomina dokumentasi, carry multi-baris sampai predikat+target selesai, aturan aman flush predikat tanpa target).
  - [x] `crates/triage-engine/src/agent/verifier.rs`: delegasikan `verify_claim_grounding`, `claims_direct_execution`, `has_incomplete_first_person_lead`, dan `is_non_terminating_dot` ke representasi typed span-bound; hapus flat-bag `EvidenceSpan` dan heuristik word-list per kasus; pastikan pemanggil (`sessions.rs:454–528, 983–999, 2093`, `investigate.rs`, `executor.rs`) kompatibel tanpa breaking API change.
- [x] **REFACTOR & Re-Verify (`F6.1`):** Bersihkan dead code di `verifier.rs`, verifikasi 0 `CRLF`, dan pastikan 100% `verifier_test` + `sse_test` (termasuk `sse_test.rs:5140–5183` & tes SSE baru) + `streaming_test` hijau.
- [x] **Slice F6.1 DoD — `Gate-S`, Review & Adversarial Audit:**
  - [x] Seluruh **`Gate-S`** (Rust VM fmt/clippy/workspace live-PG/5 guards/`llvm-cov >= 80%`, `pytest` 100% `54+22`, evals/validators, `gitleaks` git+`--no-git` `0`, `100x 2/2`) lulus & bukti aktual tercatat per slice.
  - [x] Diff review & adversarial audit per slice selesai (`0` CRITICAL / `0` HIGH) sebelum lanjut ke `F6.2`.

### F6.1 Receipts (observed)

- **RED** — Laporan implementer `phase-6b-f61-codex-20a9e5e7.md` (§ RED isolated probe) merekam kegagalan empat tes verifier serta `sink_prefix_probe` dan `sink_check::wrapped_sink_deltas`. Output RED tes HTTP SSE `f6_n1_sse_*` tidak terekam. Kotak SSE dan induk RED tetap terbuka. Kelima tes awal lulus pada gate akhir.
- **Diff terhadap `9cdbc6d`** — Di `crates/triage-engine/src/`, tambah `agent/claim_grounding.rs`, daftarkan di `agent/mod.rs` (+1), delegasikan di `agent/verifier.rs` (−1672/+15) dan perbarui guard SSE di `api/handlers/sessions.rs` (+11/−1). Di `crates/triage-engine/tests/`, `verifier_test.rs` (+835) dan `sse_test.rs` (+128). Tautan ADR-004 di `spec/SPEC-F6-backlog-hardening.md:68`. 0 byte CR, 0 dependency baru, 0 migrasi baru.
- **35 tes F6.1** — 5 tes awal `f6_*` + 10 `f6_r1_*` + 6 `f6_r2_*` + 5 `f6_r3_*` + 4 `f6_r4_*` + 5 `f6_r5_*`. Tanpa `#[ignore]`.
- **Gate-S setelah fix5** — Hasil yang dilaporkan koordinator Phase 6B (dispatch `ctx_ba7173e639e2`):
  - VM `cargo fmt --all -- --check && cargo clippy --workspace --all-targets -- -D warnings` exit 0. Setelah reset PostgreSQL live `triage_gate`, `cargo test --workspace --no-fail-fast -- --test-threads=1` menghasilkan **749 passed / 0 failed / 0 ignored**.
  - Guards lulus — `sop-core secret_scrubber` 7, `triage-engine input_scrub` 4, `asset_review_gate` 3, `--workspace zero_db_policy` 3, `jev_redaction` 7.
  - `cargo llvm-cov --workspace --fail-under-lines 80 -- --test-threads=1` exit 0, **lines 85.02%**, regions 81.82%, funcs 77.29%, 0 failed.
  - `CI=1 node --test evals/tests/*.test.mjs` 349/349, validators OK, `gitleaks` git dan `--no-git` 0 leak, `100x verify status` exit 0, `pytest training/tests -q` **54 passed + 22 subtests passed**.
- **Review** — 5 ronde perbaikan (fix1–fix5). Audit B (antigravity gemini-4-neon high) **APPROVED** ronde 5 (0 HIGH/MEDIUM/LOW). Audit C (DeepSeek via Hermes one-shot) **APPROVED** ronde 5. Laporan di `C:\Users\Administrator\.orca-pipeline\reports\` — `f61-audit-b.md` dan `f61-audit-c-rereview5.log`.
- **Status** — Working tree belum di-commit, menunggu review Owner di akhir Phase 6B.

---

## Slice F6.2 — Temporal Memory & Outbox Concurrency (`Version race` & `F3.3 NEW-2` / `D2`–`D3`)

- [ ] **RED Tests (`F6.2` — tulis 4 tes gagal lebih dulu & catat output gagal sebelum implementasi):** keempat tes ada dan lulus pada gate akhir, tetapi output kegagalan RED (sebelum implementasi) tidak terekam; kotak induk & 4 anak tetap `[ ]` (lihat `F6.2 Receipts`).
  - [ ] `crates/triage-engine/tests/postgres_live_test.rs`: `f6_pg_incident_summary_concurrent_sop_promotion_or_archive_never_writes_stale_active_edges` — ada & lulus di gate akhir; output RED tidak terekam.
  - [ ] `crates/triage-engine/tests/repositories_test.rs`: `f6_in_memory_temporal_memory_validates_active_version_atomically_inside_record_episode` — ada & lulus di gate akhir; output RED tidak terekam.
  - [ ] `crates/triage-engine/tests/f33_postgres_live_test.rs`: `f6_consistency_sync_holds_zero_outer_pg_transaction_across_qdrant_scan_pages` — ada & lulus di gate akhir; output RED tidak terekam.
  - [ ] `crates/triage-engine/tests/f33_postgres_live_test.rs`: `f6_consistency_sync_concurrent_workers_fence_cursor_updates_without_pool_starvation` — ada & lulus di gate akhir; output RED tidak terekam.
- [x] **GREEN Implementation (`F6.2` — 0 migrasi DB baru, 0 dependency baru):** *(terbukti pada diff aktual + Audit B/C; 1 catatan LOW non-blocking pada binding `$5` = `F62-B-L2`/`F62-C-L1`)*
  - [x] `crates/triage-engine/src/memory/{mod.rs,service.rs,repo_postgres.rs,repo_memory.rs}` & `crates/triage-engine/src/api/handlers/admin.rs` (`Version race`): (1) turunkan `(doc_id, doc_version)` langsung dari `input.edges` (0 field Serde baru pada `RecordEpisodeInput`) di bawah `SELECT doc_id, active_version, is_archived FROM sop_documents WHERE doc_id = ANY($1) ORDER BY doc_id FOR SHARE` pada `record_episode` & jatuhkan edge basi; (2) invalidasi `temporal_edges` tak berlaku **di dalam transaksi write** `register_ingest` (`admin.rs:182–199`) dan `archive_document` (`admin.rs:440–452`) agar 0 edge aktif basi tersisa sejak commit bahkan saat outbox ditahan; (3) validasi ulang `(revision_seq, active_version, is_archived)` di bawah `FOR UPDATE` pada jalur outbox (`automation/service.rs:800–817`, `repo_postgres.rs:157–174`) agar job lama tidak merusak insiden versi baru; (4) urutkan `upsert_entity` deterministik menurut `(entity_kind, canonical_key)`; (5) paritas atomik di `InMemoryTemporalMemoryRepository`.
  - [x] `crates/triage-engine/src/automation/service.rs` (`F3.3 NEW-2`): tambahkan field lease `#[serde(default)]` pada `SyncCursor` & `busy: bool` pada `ConsistencyOutcome`; pecah `AutomationService::consistency_tick` (`:962–1079`) menjadi transaksi singkat berbasis `clock_timestamp()` (TTL, renewal, status `busy`, aturan takeover, 0 transaksi PG luar lintas `scan_pages`/Qdrant/`sop_edges_match`/`scan_feedback`/`inspect_consistency`) dengan verifikasi `assert_lease_held_in_tx(cycle_id, lease_token, unexpired)` di awal **setiap transaksi mutasi singkat** (`inspect_registry_row` `:1143–1180`, `scan_feedback` `:1202–1212`, renewal, release saat error, & finalize) sehingga worker lama dibatalkan dengan 0 efek samping.
- [x] **REFACTOR & Re-Verify (`F6.2`):** Verifikasi `migrations/` `0` diff, urutan kunci `ORDER BY doc_id` + urutan `upsert_entity` bebas deadlock, 0 `CRLF`, dan jalankan ulang seluruh tes `F6.2` (kedua urutan commit dengan barrier, outbox ditahan, job lama, rollback `v2 → v1`, takeover/audit/repair/cursor/reset/error recovery). *(Terverifikasi: `migrations/` `0` diff & 0 `CR` pada 12 berkas Rust (Audit B baris scope); keempat tes `F6.2` hijau dalam gate `753 passed / 0 failed / 0 ignored`; skenario barrier, outbox ditahan, job lama, rollback `v2 → v1`, takeover/audit/repair dicatat CLOSED di Audit B & C.)*
- [x] **Slice F6.2 DoD — `Gate-S`, Review & Adversarial Audit:**
  - [x] Seluruh **`Gate-S`** (termasuk live-PG `postgres_live_test` & `f33_postgres_live_test`, `llvm-cov >= 80%`, `pytest` 100% `54+22`, evals/validators, `gitleaks` git+`--no-git` `0`, `100x 2/2`) lulus & bukti aktual tercatat per slice. *(753 passed / 0 failed / 0 ignored; `llvm-cov` lines 85.06%; `100x verify status` exit 0 `2/2 holds`; detail di `F6.2 Receipts`.)*
  - [x] Diff review & adversarial audit per slice selesai (`0` CRITICAL / `0` HIGH) sebelum lanjut ke `F6.3`. *(Audit B APPROVED 0 CRITICAL/HIGH/MEDIUM + 3 LOW non-blocking; Audit C APPROVED 2 LOW + INFO.)*

### F6.2 Receipts (observed)

- **RED** — Output kegagalan (RED) keempat tes `F6.2` sebelum implementasi tidak terekam pada bukti yang tersedia; yang teramati hanya keberadaan keempat tes di working tree dan status lulusnya pada gate akhir. Karena itu kotak RED (induk + 4 anak) dibiarkan `[ ]`; tidak ada klaim RED `[x]`.
- **Diff terhadap `9cdbc6d` (khusus `F6.2`)** — `crates/triage-engine/src/`: `api/handlers/admin.rs` (+11), `automation/service.rs` (+224/−33), `db/repositories/hermes.rs` (+16/−1), `memory/mod.rs` (+30/−3), `memory/repo_memory.rs` (+64/−37), `memory/repo_postgres.rs` (+213/−99), `memory/service.rs` (+58/−31). `crates/triage-engine/tests/`: `f33_postgres_live_test.rs` (+176/−427; 866 → 615 baris, 603 baris ditulis ulang dengan 5 tes pre-existing dipertahankan — `pg_outbox_atomic_...`, `pg_feedback_kanban_...`, `pg_sop_lifecycle_...`, `pg_outbox_ignores_stale_...`, `pg_consistency_sync_scans_...` — dan helper `metadata`/`chunk`/`asset` + `Fixture` pindah ke `tests/support/outbox_fixture.rs`), `postgres_live_test.rs` (+138), `repositories_test.rs` (+63). Berkas baru: `tests/support/outbox_fixture.rs`, `tests/support/temporal_episode.rs`. `Cargo.lock` **+1 baris** (`"serde_json"` di bawah `[[package]] name = "sop-core"`; lock drift pre-existing dari `[dev-dependencies] serde_json.workspace = true` — 0 crate/versi baru, `Cargo.toml` `0` diff, 0 dependency baru). 0 `CR` pada seluruh berkas di atas. Diff `F6.1` (`agent/*`, `api/handlers/sessions.rs`) berada di working tree yang sama dan sudah disetujui pada slice sebelumnya.
- **4 tes `F6.2`** — `f6_pg_incident_summary_concurrent_sop_promotion_or_archive_never_writes_stale_active_edges` (`tests/postgres_live_test.rs:3343`), `f6_in_memory_temporal_memory_validates_active_version_atomically_inside_record_episode` (`tests/repositories_test.rs:894`), `f6_consistency_sync_holds_zero_outer_pg_transaction_across_qdrant_scan_pages` (`tests/f33_postgres_live_test.rs:452`), `f6_consistency_sync_concurrent_workers_fence_cursor_updates_without_pool_starvation` (`tests/f33_postgres_live_test.rs:521`). Tanpa `#[ignore]`; lulus pada gate akhir.
- **Gate-S (nilai direkam koordinator Phase 6B; agen Riset & Docs hanya mengutip — tidak menjalankan ulang gate VM):**
  - VM `cargo fmt --all -- --check && cargo clippy --workspace --all-targets -- -D warnings` exit 0.
  - `cargo test --workspace --no-fail-fast -- --test-threads=1` (PostgreSQL live `triage_gate` direset) = **753 passed / 0 failed / 0 ignored** (F6.1: 749 passed; selisih 4 = 4 tes `F6.2`).
  - 5 focused guards: 7 / 4 / 3 / 3 / 7 (`secret_scrubber`, `input_scrub`, `asset_review_gate`, `zero_db_policy`, `jev_redaction`).
  - `cargo llvm-cov --workspace --fail-under-lines 80 -- --test-threads=1` exit 0 — **lines 85.06%**, regions 81.80%, funcs 77.34% (F6.1: 85.02% / 81.82% / 77.29%).
  - `CI=1 node --test evals/tests/*.test.mjs` 349/349; validators OK; `gitleaks` git + `--no-git` 0 leak; `pytest training/tests -q` **54 passed + 22 subtests passed** (tidak berubah dari F6.1); 0 CR; `100x verify status` exit 0 (`2/2 holds`) — dicapai di sesi housekeeping ini setelah normalisasi LF `verify/history.tsv` + `100x verify sync`.
- **Review** — Audit B (antigravity `gemini-4-neon`, effort high): **APPROVED**, 0 CRITICAL / 0 HIGH / 0 MEDIUM, 3 LOW non-blocking — (1) `verify/history.tsv` 28 byte CR + `100x verify sync` (ditutup di sesi housekeeping ini), (2) binding defensif `$5` pada `record_sop_if_current`, (3) renewal lease opsional di loop `eval_runs`. Audit C (DeepSeek via Hermes one-shot): **APPROVED**, 2 LOW + INFO saja. Laporan: `C:\Users\Administrator\.orca-pipeline\reports\f62-audit-b.md` dan `C:\Users\Administrator\.orca-pipeline\reports\f62-audit-c-run.log`.
- **Status** — Gate F6.2 selesai. Working tree belum di-commit.

---

## Slice F6.3 — Evidence (`H2`), Hermes Judge (`H7`), & Asset Cap/Scroll/Retry (`H10`) (`D4`–`D6`)

- [ ] **RED Tests (`F6.3` — tulis 6 tes gagal lebih dulu & catat output gagal sebelum implementasi):**
  - [ ] `crates/triage-engine/tests/sse_test.rs`: `f6_h2_confirm_to_verdict_preserves_visible_evidence_sha256_and_truncated_metadata`
  - [ ] `crates/triage-engine/tests/sse_test.rs`: `f6_h2_legacy_stored_citations_without_visible_hash_remain_backward_compatible`
  - [ ] `crates/hermes-eval/tests/pipeline_e2e_test.rs`: `f6_h7_trace_candidate_retains_judge_evidence_matching_exact_evaluated_excerpt_hash`
  - [ ] `crates/sop-memory-rag/tests/versioning_test.rs`: `f6_h10_upsert_blocks_unapproved_captions_even_when_assets_vec_is_empty`
  - [ ] `crates/sop-memory-rag/tests/versioning_test.rs`: `f6_h10_reindex_approved_asset_caption_paginates_beyond_2048_chunks`
  - [ ] `crates/triage-engine/tests/assets_gate_test.rs`: `f6_h10_unchanged_approval_retry_reindexes_after_transient_store_failure_and_reject_never_reindexes`
- [x] **GREEN Implementation (`F6.3` — 0 migrasi DB baru, 0 dependency baru):**
  - [x] `H2` (`state/machine.rs`, `retrieval.rs`, `api/sse.rs`, `api/handlers/{sessions_analysis.rs,sessions.rs}`, + 18 literal tes `Citation` terinventarisasi): tambahkan `visible_evidence_sha256: Option<String>` dan `truncated: Option<bool>` (`#[serde(default, skip_serializing_if = "Option::is_none")]`) pada `Citation`; propagasikan di `parse_stored_analysis`, `CitationHit::from(&Citation)`, dan `select_turn_evidence`; jaga kompatibilitas objek JSONB `{ "hits": [...] }` lama (`db/repositories/sessions.rs:665–678`) dan proyeksi 7-field `LegacyCitationHit` utuh.
  - [x] `H7` (`crates/hermes-eval/src/{sampler.rs,source/postgres.rs,source/langfuse.rs,evaluator/mod.rs,evaluator/local_judge.rs,evaluator/jev_score.rs,pipeline.rs}`): ubah `PostgresTraceSource::load_candidates` (`:166`) menyusun satu excerpt berbujet (`MAX_HERMES_EXCERPT_CHARS = 2_000`) dengan ruang eksplisit untuk `[CITED_SOP_CONTEXT]`; turunkan `TraceCandidate.judge_evidence` hanya dari referensi yang masuk excerpt dan pisahkan yang terpotong via `EvidenceExclusionReason::BudgetExceeded`; selaraskan hash teks logis pra-XML-escape di `LocalJudgeEvaluator` agar cocok pasca-XML-decoding; pastikan `JevScoreEvaluator` E1 (`jev_score.rs:23–53`) tidak mengatribusikan excerpt lokal; perbarui seluruh konstruktor `TraceCandidate`/`EvalVerdict` terinventarisasi & propagasikan metadata zero-PII di `EvalVerdict`/`HermesPipeline`.
  - [x] `H10a` (`crates/sop-memory-rag/src/store.rs`): hapus bypass `enforce_asset_review = !result.assets.is_empty()` (`:491`) agar seluruh caption disaring ketat terhadap `approved_asset_ids` (dan selaraskan fixture tes sintetis `sop-memory-rag` bila diperlukan).
  - [x] `H10b` (`crates/sop-memory-rag/src/{transport.rs,store.rs}` & `crates/sop-memory-rag/tests/versioning_test.rs`): tambahkan scroll per halaman dengan cursor opaque pada `QdrantTransport` (bukan mengumpulkan semua chunk di satu `Vec`), proses `reindex_approved_asset_caption` per halaman dengan batch embed/upsert berbatas mengacu `UpsertOptions::default().batch_size`/`LONG_CHUNK_CHAR_THRESHOLD`/`UPSERT_POINTS_BATCH_SIZE` (`store.rs:18–19, 573–587`), dan lengkapi fake scroll realistis di `versioning_test.rs` (match hanya sesudah `2.048`, offset, batas batch, gagal di tengah, retry tanpa kehilangan chunk).
  - [x] `H10c` (`crates/triage-engine/src/db/repositories/assets.rs`, `crates/triage-engine/src/api/handlers/admin.rs`, `crates/sop-memory-rag/src/store.rs`, `crates/triage-engine/tests/support/asset_review.rs`): pisahkan pemilihan `pending_review` dari pemulihan publikasi belum lengkap untuk single, bulk explicit `asset_ids`, dan bulk `content_sha256` (pertahankan scope, batas 500, receipt dari `reviewed_by`/`reviewed_at` tersimpan di bawah guard `assets.rs:278–317, 676–696`, audit, & hitungan); bedakan publikasi lengkap vs gagal/parsial dengan memeriksa data chunk aktual sehingga replay sukses = `0` write tambahan & `caption_indexed=false` (`assets_gate_test.rs:770–801` tetap hijau utuh), dan perbaiki hanya chunk belum sesuai pada gagal/parsial; pastikan `Reject`/`Conflict`/`OutOfScope`/receipt basi tetap `0` reindex.
- [x] **REFACTOR & Re-Verify (`F6.3`):** Verifikasi `asset_review_gate` guard, `assets_gate_test.rs:770–801` utuh, `F4-FINAL-L5` invariant utuh, `migrations/` `0` diff, 0 `CRLF`, dan jalankan ulang seluruh tes `F6.3`.
- [x] **Slice F6.3 DoD — `Gate-S`, Review & Adversarial Audit:**
  - [x] Seluruh **`Gate-S`** (Rust VM + live-PG + 5 guards + `llvm-cov >= 80%` + `pytest` 100% `54+22` + evals/validators + `gitleaks` git+`--no-git` `0` + `100x 2/2`) lulus & bukti aktual tercatat per slice.
  - [x] Diff review & adversarial audit per slice selesai (`0` CRITICAL / `0` HIGH) sebelum lanjut ke `F6.4`.

### F6.3 Receipts (observed)

- **RED** — Output gagal sebelum implementasi F6.3 tidak diarsipkan dalam artefak yang dapat diakses dari repo. Kotak RED induk dan enam tes tetap terbuka.
- **Berkas** — Kelompok berikut mengacu pada `git diff --name-only 9cdbc6d` di bawah `crates/`. Beberapa berkas juga berubah di slice lain.
  - H2 — `triage-engine/src/{state/machine,retrieval,api/sse,api/handlers/sessions,api/handlers/sessions_analysis}.rs` dan `triage-engine/tests/{sse,agent_loop,compaction_probe,compaction,router,state_machine}_test.rs`.
  - H7 — `hermes-eval/src/{sampler,pipeline,source/postgres,source/langfuse,evaluator/mod,evaluator/local_judge,evaluator/jev_score}.rs` dan `hermes-eval/tests/pipeline_e2e_test.rs`.
  - H10 — `sop-memory-rag/src/{store,transport}.rs`, `sop-memory-rag/tests/versioning_test.rs`, `triage-engine/src/{db/repositories/assets,api/handlers/admin}.rs` dan `triage-engine/tests/{assets_gate_test,support/asset_review}.rs`.
- **AC-F6-07** — Hasil gate akhir menurut Coordinator.
  - `f6_h2_confirm_to_verdict_preserves_visible_evidence_sha256_and_truncated_metadata` — ok
  - `f6_h2_legacy_stored_citations_without_visible_hash_remain_backward_compatible` — ok
  - `f6_h7_trace_candidate_retains_judge_evidence_matching_exact_evaluated_excerpt_hash` — ok
  - `f6_h10_upsert_blocks_unapproved_captions_even_when_assets_vec_is_empty` — ok
  - `f6_h10_reindex_approved_asset_caption_paginates_beyond_2048_chunks` — ok
  - `f6_h10_unchanged_approval_retry_reindexes_after_transient_store_failure_and_reject_never_reindexes` — ok
- **Gate-S fix2** — Menurut Coordinator, workspace 773 passed / 0 failed / 0 ignored pada PostgreSQL terisolasi `triage_gate` setelah reset skema. Lima guard exit 0 (`zero_db_policy` 3/3). `llvm-cov` exit 0 (lines 85.05%, regions 81.85%, functions 77.41%). pytest 54 passed + 22 subtests, evals 349/349, gitleaks git dan `--no-git` masing-masing 0 leaks, `100x verify status` exit 0 (2/2 holds), migrasi 0 diff, 0 byte CR.
- **Audit** — R1 `f63-audit-b.md` dan `f63-audit-c.md` masing-masing CHANGES REQUESTED. Fix2 (`ctx_3715cb1277df`) mengubah 7 berkas. R2 `f63-audit-b-r2.md` APPROVED (0 CRITICAL/HIGH/MEDIUM, 3 LOW non-blocking) dan `f63-audit-c-r2.md` APPROVED (0 CRITICAL/HIGH/MEDIUM).
- **Reviewer** — Dispatch Coordinator `ctx_021c820cfab2` mencatat kedua ronde B memakai Antigravity `gemini-4-neon` high dan kedua ronde C memakai DeepSeek via Hermes one-shot dalam rantai fallback yang disetujui. Namun, baris TRY di `f63-audit-c.md` R1 mencatat `provider=nous model=anthropic/claude-sonnet-4.6 reasoning=medium`. Identitas model C R1 belum terkonfirmasi.
- **Status** — Working tree belum di-commit, menunggu review Owner di akhir Phase 6B.

---

## Slice F6.4 — Retrieval Quality: `BM25 quantity` (`D7`)

- [ ] **RED Tests (`F6.4` — tulis 2 tes deterministik gagal lebih dulu & catat output gagal sebelum implementasi):**
  - [ ] `crates/sop-memory-rag/tests/retrieval_gate_test.rs`: `f6_bm25_quantity_conflict_rejects_mismatched_number_or_unit_across_3_of_4_overlap`
  - [ ] `crates/sop-memory-rag/tests/retrieval_gate_test.rs`: `f6_bm25_quantity_accepts_exact_and_synonym_unit_matches_without_regressing_non_numeric_queries`
- [x] **GREEN Implementation (`F6.4` — 0 dependency baru, deterministik murni Rust):**
  - [x] `crates/sop-memory-rag/src/engine.rs`: tambahkan evaluasi konflik kuantitas **per kuantitas/dimensi** (menolak 2 pasangan dengan 1 konflik seperti `"timeout 30 menit retry 3 kali"` vs `"timeout 99 menit retry 3 kali"` dan konflik nilai & satuan dalam dimensi sama, mendukung bentuk signed/satuan rapat, mengecualikan versi & langkah) serta kredit overlap bentuk kanonis untuk kueri pendek dua arah (`"timeout 30 menit"` ↔ `"timeout 30m"`) tanpa melemahkan syarat konteks minimal 2 token (`engine.rs:125–130, 359–402`), untuk jalur SOP maupun DomainPack.
- [x] **REFACTOR & Re-Verify (`F6.4`):** Verifikasi nol regresi pada seluruh `retrieval_gate_test` & suite `sop-memory-rag`, 0 `CRLF`.
- [x] **Slice F6.4 DoD — `Gate-S`, Review & Adversarial Audit:**
  - [x] Seluruh **`Gate-S`** (Rust VM + live-PG + 5 guards + `llvm-cov >= 80%` + `pytest` 100% `54+22` + evals/validators + `gitleaks` git+`--no-git` `0` + `100x 2/2`) lulus & bukti aktual tercatat per slice.
  - [x] Diff review & adversarial audit per slice selesai (`0` CRITICAL / `0` HIGH) sebelum lanjut ke `F6.5`.

### F6.4 Receipts (observed)

- **Implementasi** oleh codex/gpt-6.3-astra (`ctx_e3efe3c5887a`). Gate-S awal menghasilkan 775 passed, lines 85.10%. Fix cycle 1 oleh codex/gpt-6.3-astra high (`ctx_9e0bb1e35447`) mengubah `crates/sop-memory-rag/src/engine.rs` (+267) dan `crates/sop-memory-rag/tests/retrieval_gate_test.rs` (+253). Gate-S sesudah perbaikan menghasilkan 776 passed / 0 failed / 0 ignored, lines 85.12%.
- **RED** dilaporkan gagal secara lokal oleh implementer. Tidak ada log RED terpisah yang di-commit, sehingga kotak RED tetap terbuka.
- **Tes teramati lulus**
  - `f6_bm25_quantity_conflict_rejects_mismatched_number_or_unit_across_3_of_4_overlap`
  - `f6_bm25_quantity_accepts_exact_and_synonym_unit_matches_without_regressing_non_numeric_queries`
  - `f6_bm25_quantity_preserves_literal_overlap_across_label_variations`
- **Ronde 1** di `C:\Users\Administrator\.orca-pipeline\reports\`. Audit B (`f64-audit-b.md`) CHANGES REQUESTED dengan 0 CRITICAL, 1 HIGH F64-B-01, 3 MEDIUM F64-B-02/03/04, 3 LOW F64-B-05/06/07. Audit C (`f64-audit-c.md`) APPROVED dengan 0 CRITICAL/HIGH/MEDIUM, 6 LOW.
- **Ronde 2** setelah fix cycle 1. Audit B (`f64-audit-b-r2.md`) APPROVED dengan 0 CRITICAL, 0 HIGH, 0 MEDIUM, 4 LOW + 2 informational non-blocking. Audit C (`f64-audit-c-r2.md`) APPROVED dengan 0 CRITICAL, 0 HIGH, 0 MEDIUM, 7 LOW.

---

## Slice F6.5 — Full Verification, Fresh-Context Cross-Lab Review & Close-Out

- [x] Jalankan seluruh **`Gate-S`** akhir pada working tree final (baseline Phase 5 sebagai acuan: workspace `714 passed`, `llvm-cov` lines `84.79%`, evals `349/349`, pytest `54 passed + 22 subtests`, web `340/340` & build `390 581 B`, `gitleaks` git+`--no-git` `0`, `100x exit 0`):
- [x] `powershell -ExecutionPolicy Bypass -File .\init.ps1` dijalankan di Windows, exit 101 (blocker MSVC, `could not exec the linker link.exe`). Bukti VM dan host dicatat terpisah.
  - [x] `cargo fmt --all -- --check` (`0` diff) & `cargo clippy --workspace --all-targets -- -D warnings` (`0` warnings) di `lightvela-vm`.
  - [x] `cargo test --workspace --no-fail-fast -- --test-threads=1` pada isolated live PG reset (`100%` pass, `0` failed, `0` ignored; `>= 731` passed incl. 17 tes baru `F6.1`–`F6.4`).
  - [x] 5 focused guards PASS (`secret_scrubber`, `input_scrub`, `asset_review_gate`, `zero_db_policy` `3/3`, `jev_redaction`).
  - [x] `cargo llvm-cov --workspace --fail-under-lines 80 -- --test-threads=1` (exit `0`, lines `>= 80%`).
  - [x] `pytest training/tests -q` (atau ekuivalen `uv run --with pytest`): **100% PASS (`54 passed + 22 subtests, 0 failed`)**.
  - [x] Evals & validators (`CI=1`): `evals/tests/*.test.mjs` PASS, `validate_cases.mjs` (`90` kasus), `validate_holdout.mjs` (`120`), `check_holdout_isolation.mjs` (`overlap=0`), `validate_domain_pack.mjs`, `validate_ci.mjs .github/workflows/ci.yml`, `seed_fixtures.mjs --check`, `run_eval.mjs --mock` (`90/90`) & `--suite holdout --mock` (`120/120`).
  - [ ] Konfirmasi `release_pass=false` pada hasil holdout. Bukti Coordinator hanya mencantumkan `cases=120 failed=0`.
  - [x] Web gates (bila `web/` tersentuh: `typecheck`, `lint`, `test:cov`, `build`, `check:bundle` `< 500_000 B`, `check:offline`, Playwright E2E; bila `web/` `0` diff, catat verifikasi `0` diff secara jujur).
  - [x] `gitleaks detect --source . --redact --no-banner` (git, `0` leaks) **DAN** `gitleaks detect --source . --no-git --redact --no-banner` (working tree belum di-commit, `0` leaks), serta `100x verify status` (exit `0`, `2/2` holds).
- [ ] Verifikasi invarian proteksi tetap 100% utuh:
  - [ ] `0` migrasi SQL baru (`migrations/` `0` diff) & `0` dependency baru (`Cargo.toml`, `Cargo.lock`, `package.json`, `pnpm-lock.yaml` `0` diff). **Selisih** — 0 migrasi dan 0 dependency baru, tetapi Cargo.lock +1 baris serde_json untuk sop-core yang sudah ada di manifest HEAD.
  - [x] 3 hash golden F5 utuh (`cases.yaml` `12d19241...`, `case_ids_sha256` `f769270b...`, `release_manifest.json` `39e215fd...`).
  - [x] `docs/runbooks/UAT-SIGNOFF-CHECKLIST.md` baris `42–43` tetap `[ ]` & Section 6 (`81–87`) tetap kosong.
  - [x] `CONSTRAINTS.md`, `PRD.md`, `ADR-001`–`ADR-003`, & laporan historis Phase 1–5 `0` diff; seluruh berkas baru/diubah LF (`0` `CRLF`).
- [x] Selesaikan **fresh-context cross-lab code review** atas seluruh diff Phase 6B hingga verdict **`APPROVED`** (`0` CRITICAL / `0` HIGH / `0` MEDIUM). Ronde 1 CONDITIONAL APPROVAL. Revisi dokumen memperbaiki 3 temuan MEDIUM (F65-M-01/02/03). Ronde 2 APPROVED (0 CRITICAL / 0 HIGH / 0 MEDIUM). Lihat `reports/f65-final-review-r1.md` dan `reports/f65-final-review-r2.md`.
  - Risiko sisa ronde 2 (tidak menghalangi persetujuan) — LOW (F65-R2-01, F65-R2-02, F65-R2-03, F65-R2-04, F65-R2-05) · INFO (F65-R2-06, F65-R2-07, F65-R2-08, F65-R2-09, F65-R2-10, F65-R2-11).
  - Audit per slice — F6.1 APPROVED (r5), F6.2 APPROVED, F6.3 APPROVED (r2), F6.4 APPROVED (r2), F6.5 final review APPROVED (r2).
- [x] Tulis laporan akhir Phase 6 (nama berkas & angka gate dari Coordinator, membandingkan jujur dengan baseline Phase 5).
- [x] Sinkronkan `tasks/todo-F6-backlog-hardening.md`, `feature_list.json`, `progress.md`, dan `session-handoff.md` dengan bukti aktual (tanpa commit/push/deploy sebelum persetujuan eksplisit Owner).

Bukti terperinci dan perbandingan Phase 5 tersedia di [laporan penerimaan Phase 6B](../docs/audit/PHASE-6B-FINAL-ACCEPTANCE.md).
