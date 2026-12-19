# Phase 6B — Backlog Hardening

**20 Desember 2026 · main @ 9cdbc6d · D1–D7 · AC-F6-01 sampai AC-F6-09 · tanpa commit/push**

**ACCEPTED — fresh-context cross-lab final review APPROVED pada ronde 2 (0 CRITICAL / 0 HIGH / 0 MEDIUM).** Setelah ronde 1 CONDITIONAL APPROVAL, revisi dokumen memperbaiki 3 temuan MEDIUM (F65-M-01/02/03). Lihat `reports/f65-final-review-r1.md` dan `reports/f65-final-review-r2.md`. Laporan ini merangkum bukti Verifier dari Coordinator (dispatch `ctx_86a3da425d3a`), [spesifikasi](../../spec/SPEC-F6-backlog-hardening.md) dan [checklist](../../tasks/todo-F6-backlog-hardening.md). Gate tidak dijalankan ulang dalam ronde dokumentasi.

Menurut `git status --porcelain=v1`, sebelum ronde dokumen ini ada 44 modified + 8 untracked = 52 entri. Setelah ronde dokumen ini ada 47 modified + 9 untracked = 56 entri. Proyeksi Coordinator (45 modified + 11 untracked) berbeda karena Git sudah melacak ketiga berkas status di root. Checklist sudah untracked dan hanya laporan ini yang baru.

## Hasil per slice

Angka F6.1–F6.3 mengikuti dispatch Coordinator pada masing-masing slice. Menurut Coordinator, log mentah diarsipkan di workspace Coordinator, di luar repo.

**F6.1 · D1.** `triage-engine/src/agent/{claim_grounding,verifier}.rs` dan `api/handlers/sessions.rs` menerapkan ADR-004 untuk mengikat klaim ke bukti dan memeriksa klaim eksekusi langsung saat streaming. Workspace 749 passed, lines 85.02%.

**F6.2 · D2–D3.** `triage-engine/src/memory/{service,repo_postgres,repo_memory}.rs` dan `db/repositories/hermes.rs` menangani persaingan versi memori dan pemrosesan outbox secara konkuren. Workspace 753 passed.

**F6.3 · D4–D6.** `triage-engine/src/state/machine.rs` menyimpan hash dan status pemotongan bukti. `hermes-eval/src/{sampler,pipeline}.rs` mengaitkan bukti dengan kutipan yang dinilai. `sop-memory-rag/src/{store,transport}.rs` dan `triage-engine/src/api/handlers/admin.rs` menangani persetujuan, paginasi dan retry aset. Gate fix2 menghasilkan 773 passed, lines 85.05%.

**F6.4 · D7.** BM25 memeriksa konflik angka dan satuan per dimensi serta mempertahankan kecocokan literal lintas variasi label. Rincian tes dan audit berikut bersumber dari dispatch Coordinator.

### F6.4 Receipts (observed)

- **Implementasi** oleh codex/gpt-6.3-astra (`ctx_e3efe3c5887a`). Gate-S awal menghasilkan 775 passed, lines 85.10%. Fix cycle 1 oleh codex/gpt-6.3-astra high (`ctx_9e0bb1e35447`) mengubah `crates/sop-memory-rag/src/engine.rs` (+267) dan `crates/sop-memory-rag/tests/retrieval_gate_test.rs` (+253). Gate-S sesudah perbaikan menghasilkan 776 passed / 0 failed / 0 ignored, lines 85.12%.
- **RED** dilaporkan gagal secara lokal oleh implementer. Tidak ada log RED terpisah yang di-commit, sehingga kotak RED tetap terbuka.
- **Tes teramati lulus**
  - `f6_bm25_quantity_conflict_rejects_mismatched_number_or_unit_across_3_of_4_overlap`
  - `f6_bm25_quantity_accepts_exact_and_synonym_unit_matches_without_regressing_non_numeric_queries`
  - `f6_bm25_quantity_preserves_literal_overlap_across_label_variations`
- **Ronde 1** di `C:\Users\Administrator\.orca-pipeline\reports\`. Audit B (`f64-audit-b.md`) CHANGES REQUESTED dengan 0 CRITICAL, 1 HIGH F64-B-01, 3 MEDIUM F64-B-02/03/04, 3 LOW F64-B-05/06/07. Audit C (`f64-audit-c.md`) APPROVED dengan 0 CRITICAL/HIGH/MEDIUM, 6 LOW.
- **Ronde 2** setelah fix cycle 1. Audit B (`f64-audit-b-r2.md`) APPROVED dengan 0 CRITICAL, 0 HIGH, 0 MEDIUM, 4 LOW + 2 informational non-blocking. Audit C (`f64-audit-c-r2.md`) APPROVED dengan 0 CRITICAL, 0 HIGH, 0 MEDIUM, 7 LOW.

**F6.5 · AC-F6-09.** Review gabungan ronde 1 (`f65-final-review-r1.md`) menemukan kekurangan bukti F6.3, status checklist yang kedaluwarsa dan kesalahan jumlah migrasi. Ketiganya sudah diperbaiki. Ronde 2 APPROVED (0 CRITICAL / 0 HIGH / 0 MEDIUM). AC-F6-09 terpenuhi.

Risiko sisa ronde 2 (tidak menghalangi persetujuan) — LOW (F65-R2-01, F65-R2-02, F65-R2-03, F65-R2-04, F65-R2-05) · INFO (F65-R2-06, F65-R2-07, F65-R2-08, F65-R2-09, F65-R2-10, F65-R2-11).

## Bukti gate akhir

Pembanding berasal dari [laporan Phase 5](FINAL-REMEDIATION-REPORT.md). Rust berjalan di lightvela-vm melalui `scripts/vm-cargo.ps1`. Tanda — berarti angka pembanding tidak disertakan.

| Gate | Phase 5 | Phase 6B |
|---|---|---|
| Format dan lint | — | `cargo fmt --all -- --check && cargo clippy --workspace --all-targets -- -D warnings` exit 0 |
| PostgreSQL terisolasi `triage_gate`, skema direset | 714 passed | `cargo test --workspace --no-fail-fast -- --test-threads=1` 776 passed / 0 failed / 0 ignored, WS_EXIT=0 |
| 5 guard | — | secret_scrubber, input_scrub, asset_review_gate, zero_db_policy (3/3 matched), jev_redaction semuanya exit 0 |
| `cargo llvm-cov --workspace --fail-under-lines 80 -- --test-threads=1` | lines 84.79% | exit 0, lines 85.12%, regions 81.93%, functions 77.54% |
| `pytest training/tests -q` (Hermes Python 3.14.9) | 54+22 | 54 passed, 22 subtests passed, exit 0 |
| `CI=1 node --test evals/tests/*.test.mjs` | 349/349 | 349 tests, 349 pass, 0 fail, exit 0 |
| Web host | 340/340 | `pnpm exec vitest run` 29 files / 340 tests passed, `pnpm run typecheck` dan `pnpm run lint` semuanya exit 0 |
| Web VM Linux | 390581 B | `pnpm build` exit 0 (built in 4.40s), `pnpm run check:bundle` OK largest=390581B files=13 (< 500000), `pnpm run check:offline` OK scanned 19 file(s) no external host |
| Gitleaks git dan working tree | 0 | `gitleaks detect --source . --redact --no-banner` dan varian `--no-git` masing-masing 0 leaks exit 0 pada hasil akhir |
| `100x verify status` | exit 0 | exit 0, 2/2 holds (zero-db-and-ssh-policy, sop-doc-id-bounds-and-collision) |

**Validator dan simulasi** semuanya exit 0.

- validate_cases.mjs OK cases=90
- validate_holdout.mjs OK 120
- check_holdout_isolation.mjs overlap=0
- validate_domain_pack.mjs OK files=4 advisories=15
- validate_ci.mjs OK jobs=4 uses_pinned=9 secrets_refs=0
- seed_fixtures.mjs --check OK check files=6 bytes=6719
- run_eval.mjs --mock OK cases=90 failed=0
- run_eval.mjs --suite holdout --mock OK cases=120 failed=0.

Pemindaian awal `--no-git` menandai `training/tests/__pycache__/test_training_pipeline.cpython-314-pytest-9.2.0.pyc` sebagai generic-api-key. Menurut Coordinator, `git ls-files` menunjukkan 0 berkas __pycache__ terlacak. Pemindaian ulang setelah pembersihan bytecode menghasilkan 0 leaks.

## Audit per slice

Nama laporan relatif terhadap `C:\Users\Administrator\.orca-pipeline\reports\`. Ringkasan ronde penutup F6.1 dan F6.2 mengikuti checklist.

| Slice / ronde | Audit B | Audit C |
|---|---|---|
| F6.1 awal | CHANGES REQUESTED `f61-audit-b.md` | CHANGES REQUESTED `f61-audit-c-run.log` |
| F6.1 fix1–fix4 | `f61-audit-b.md` memuat dua entri fix1 (CHANGES REQUESTED dan CONDITIONAL APPROVAL), fix2 dan fix3 APPROVED, fix4 CONDITIONAL APPROVAL | CHANGES REQUESTED `f61-audit-c-rereview.log`, `rereview2.log` sampai `rereview4.log` (prefiks sama) |
| F6.1 fix5 | APPROVED `f61-audit-b.md` | APPROVED `f61-audit-c-rereview5.log` |
| F6.2 | APPROVED `f62-audit-b.md` | APPROVED `f62-audit-c-run.log` |
| F6.3 R1 | CHANGES REQUESTED `f63-audit-b.md` | CHANGES REQUESTED `f63-audit-c.md` |
| F6.3 R2 | APPROVED `f63-audit-b-r2.md` | APPROVED `f63-audit-c-r2.md` |
| F6.4 R1 | CHANGES REQUESTED `f64-audit-b.md` | APPROVED `f64-audit-c.md` |
| F6.4 R2 | APPROVED `f64-audit-b-r2.md` | APPROVED `f64-audit-c-r2.md` |
| F6.5 R1 | Review gabungan lintas lab | CONDITIONAL APPROVAL · `f65-final-review-r1.md` |
| F6.5 R2 | Review gabungan lintas lab | APPROVED · `f65-final-review-r2.md` |

## Invarian dan keamanan

- Inventaris verifikasi mencakup `verify/history.tsv` (3 baris baru `zero-db-and-ssh-policy`) dan `verify/ledger.tsv` (kolom commit `no-commit`, `covers_hash` baru `8ce9cfe69cf38fad`). Coordinator mencatat `100x verify status` exit 0 (2/2 holds).

- Tidak ada perubahan pada 17 berkas migrasi terlacak di `crates/triage-engine/migrations/` (0 diff, 0 berkas baru), Cargo.toml, web/ (termasuk package.json dan pnpm-lock.yaml), CONSTRAINTS.md, PRD.md, ADR-001 hingga ADR-003 atau FINAL-REMEDIATION-REPORT.md. Batas akses ADR-002 dan arsitektur Rust ADR-003 tetap berlaku. Berkas baru dan berubah memakai LF (0 byte CR).
- Cargo.lock bertambah tepat 1 baris untuk menyinkronkan edge serde_json milik sop-core yang sudah tercantum di Cargo.toml pada HEAD. Ada 0 paket baru dan 0 dependency baru. Syarat literal diff kosong pada lockfile tetap terbuka.
- UAT-SIGNOFF-CHECKLIST.md baris 42–43 tetap `[ ]`, bagian 6 baris 81–87 kosong.
- Ketiga hash F5 utuh.

- evals/golden_dataset/cases.yaml sha256 12d19241bf6dae1e8f2820cc25dc5800564168fadca14f3c757feb5e68430add
- release_manifest.json case_ids_sha256 f769270bd223977c102b81568d8d91958c92f0fa3a99ff631e8c0dae2da68066
- release_manifest.json sha256 39e215fd46704aac0757c2cc1a34dfdc457ee6c7f16ba8f3abe0fd73c3072ad7.

## Risiko sisa dan batasan

- Setelah pytest, hapus direktori `__pycache__` yang tidak terlacak sebelum menjalankan gitleaks `--no-git` karena bytecode fixture scrubber di `training/tests/__pycache__/` memicu satu temuan saat review R1 dan `git ls-files` menunjukkan 0 berkas cache terlacak sehingga commit tidak terdampak.
- Implementasi bawaan `QdrantTransport::scroll_chunks_page` memanggil scroll lama satu halaman dan mengembalikan `next_offset = None`. Hanya `QdrantGrpcTransport` dan fake dalam tes yang mendukung paginasi.
- Implementasi bawaan `TemporalMemoryRepository::record_sop_if_current` mengembalikan `DependencyUnavailable`. Repositori in-memory mewarisi perilaku ini. Produksi tidak terdampak karena `triage-automation.rs` membangun repositori SQLx.

- **Blocker host Windows** — `powershell -ExecutionPolicy Bypass -File .\init.ps1` dijalankan dan keluar dengan exit 101. MSVC melaporkan `could not exec the linker link.exe` saat membangun skrip serde dan crossbeam-utils. Bukti VM dan host di atas dicatat terpisah.
- Owner belum menandatangani UAT. Sebanyak 120 kasus holdout belum divalidasi manusia. Hasil mock tidak memberi izin rilis.
- Coordinator mencatat antigravity gemini-4-neon high untuk B bila tersedia dan DeepSeek via Hermes untuk C pada F6.1–F6.3. Ada perbedaan atribusi pada F6.3 R1 karena `f63-audit-c.md` menyebut Hermes/Claude.
- Pada F6.4 antigravity mengembalikan 429 RESOURCE_EXHAUSTED, nous mencapai limit harian dan river mengembalikan HTTP 402. Sesuai fallback yang disetujui Owner, kedua audit memakai DeepSeek via Hermes one-shot (harbor, deepseek-v4.1-flash-1017, reasoning medium). Keduanya memakai model yang sama.

## Checklist review Owner

- [ ] Periksa diff terhadap 9cdbc6d, ADR-004, bukti Gate-S, perubahan Cargo.lock dan temuan LOW tersisa.
- [ ] Tinjau hasil review gabungan dan pastikan AC-F6-09 terpenuhi sebelum menyetujui commit.
- [ ] Pisahkan keputusan commit/push dari validasi holdout dan tanda tangan UAT.

Usulan pesan commit — `Harden claim grounding, temporal memory, outbox concurrency, evidence tracking, asset recovery and BM25 quantity matching.`
