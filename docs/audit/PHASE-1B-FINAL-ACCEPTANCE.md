# Phase 1B Final Acceptance Report — Hermes PostgreSQL Evidence, Idempotency & Integration Reliability (`F1B-hermes-postgres-reliability`)

**Tanggal:** 2026-12-15\
**Scope:** Penyelesaian seluruh sisa acceptance criteria Phase 1B di atas `P0-03` schema compatibility (yang telah APPROVED di Phase 1A): deterministic citation selection, real citation payload contract (`{status, hits, gap}` + legacy array), full-cycle PostgreSQL idempotency & concurrency across 6 scenarios, dan fresh-context independent review.\
**Batas Scope:** Phase 2 tetap **HOLD**. Tidak ada perubahan migration baru, tidak ada kolom dummy, tidak ada push, merge, atau production deploy.

---

## 1. Executive Summary

Seluruh sisa acceptance criteria Phase 1B telah diimplementasikan, diaudit secara independen oleh fresh-context `code-reviewer` (**9/9 temuan `P1B-F01`–`P1B-F09` ditutup**), dan diverifikasi penuh terhadap **isolated PostgreSQL database dengan fresh migrations `0001`–`0016`** di `lightvela-vm`:
- **Rust Formatting & Clippy:** `0` diff, `0` warnings.
- **Rust Workspace Tests (`TRIAGE_TEST_DATABASE_URL` aktif):** **`69 suites · 592 passed · 0 failed · 0 ignored`** (+2 live-PG integration tests baru di `hermes-eval`).
- **Rust Line Coverage (`cargo llvm-cov --fail-under-lines 80`):** **`82.59%` lines** (`35,604` total / `6,197` missed; `79.92%` regions; `74.93%` functions).
- **Local Evaluation, Policy & Secrets:** `evals/tests/*.test.mjs` **`312/312 PASS`**, `100x verify status` **`2/2 holds`**, `gitleaks` **`0` leaks** (`264` commits).
- **Status:** Siap untuk **final independent review OpenAI Codex** sebelum menandai `F1B-hermes-postgres-reliability` sebagai `done` dan membuka Phase 2. (`Live LLM evaluation: NOT RUN`, `Production ready: NO`.)

---

## 2. Root Cause Analysis

1. **Non-Deterministic Citation Selection (`crates/hermes-eval/src/source/postgres.rs`):**
   - Query pasca-`P0-03` awal memakai `LIMIT 8` di dalam subquery **sebelum** `DISTINCT` dan tanpa `ORDER BY` eksplisit. Akibatnya: urutan sitasi tidak deterministik antar-eksekusi, 8 sitasi duplikat dari turn awal dapat membuang sitasi relevan dari turn terbaru, `content_sha256` tidak dicatat untuk traceability, dan casting `::INT` (`INT4`) berisiko overflow untuk `CitationHit.doc_version: u32 > i32::MAX`.
2. **Concurrent Accounting & No-Op Memory Duplication (`crates/hermes-eval/src/pipeline.rs`):**
   - `run.evaluated_count` / `run.unmeasured_count` dinaikkan *sebelum* mengecek hasil `repo.insert_finding()`, sehingga concurrent worker yang kalah `ON CONFLICT DO NOTHING` (`Ok(false)`) tetap menghitung finding yang tidak dipersist.
   - Pada identical re-run (`findings.is_empty() && recorded_proposals.is_empty() && run.unmeasured_count == 0`), `pipeline.rs` tetap memanggil `temporal_memory.record_eval_provenance(...)` dan menulis duplicate `eval_provenance` episodes.
   - `repo.create_proposal()` tidak menangani `TriageErrorCode::ProposalReviewConflict` (dari `UNIQUE (branch_name)` pada concurrent 2-worker) secara idempotent sehingga bisa menggagalkan seluruh run.
3. **Real Citation Payload Contract Gap (`sessions.rs` vs test):**
   - Backend `sessions.rs` menyimpan `triage_messages.citations` sebagai objek `{ "status": "matched", "hits": [CitationHit, ...], "gap": null }`, sedangkan test `P0-03` awal hanya menguji array mentah.

---

## 3. Before vs After Behavior

| Dimensi | Before (Pasca-Phase 1A `P0-03`) | After (Phase 1B Completion) |
| --- | --- | --- |
| **Citation Deduplication & Limit** | `LIMIT 8` sebelum `DISTINCT`, tanpa `ORDER BY` → non-deterministik & duplikat turn awal membuang sitasi turn terbaru. | `GROUP BY` deduplicate **sebelum** `LIMIT 8`, prioritas `latest_turn DESC, latest_created_at DESC`, tie-breaker total (`doc_id ASC, doc_version_num DESC [BIGINT], doc_version_label ASC, source_filename ASC, section_heading ASC, sha_prefix ASC`), + `sha256=<12-char>` provenance. |
| **Citation Payload Contract** | Hanya legacy array yang diuji. | Diuji penuh dengan actual `CitationHit` serialization untuk 8 variasi: object `{status, hits, gap}`, legacy array, empty hits, `NULL`, multiple citations, multiple versions (`v2`, `v10`, `u32::MAX`), repeated (10 duplikat), non-object elements, & missing optional metadata. |
| **Identical Re-Run (No-Op)** | Menulis duplicate `temporal_episodes` (`eval_provenance`) setiap kali dipanggil ulang. | Guard `has_work` → 0 re-judge, 0 duplicate findings, 0 duplicate proposals, 0 duplicate `temporal_episodes`. |
| **Concurrent 2-Worker Execution** | Worker yang kalah `ON CONFLICT DO NOTHING` tetap menaikkan `evaluated_count`; bentrok `branch_name` pada `create_proposal` menggagalkan seluruh run. | `evaluated_count`/`unmeasured_count` hanya naik saat `insert_finding()` mengembalikan `Ok(true)`; `ProposalReviewConflict` ditangani idempotent (`warn` + `continue`); total `evaluated_count` across 2 worker persis sama dengan jumlah sesi unik baru. |

---

## 4. Full-Cycle PostgreSQL Integration Evidence (6 Skenario)

Test: `hermes-eval::pipeline_e2e_test::postgres_hermes_full_cycle_idempotency_and_concurrency` — dijalankan nyata terhadap isolated PostgreSQL (`triage_test_verify`, migrations `0001`–`0016`) menggunakan actual `PostgresTraceSource`, `SqlxHermesRepository`, `TraceSampler`, `HermesPipeline`, `TemporalMemoryService` (`SqlxTemporalMemoryRepository` + `ChainedAuditSink`), deterministic synthetic judge, dan isolated `GitPrSink`:

| Skenario | Verifikasi Aktual | Status |
| --- | --- | --- |
| **Scenario 1 — First execution** | 3 eligible fail sessions → `EvalRunStatus::Completed`, `evaluator_version` tersimpan, `evaluated_count=3`, `unmeasured_count=0`, `proposals_created=1`, `eval_findings=3`, `temporal_episodes ('eval_provenance')` bertambah `+1`. | **PASS** |
| **Scenario 2 — Identical execution** | Dataset & `evaluator_version` sama → `judge.calls` tetap `3` (0 re-judge), `evaluated_count=0`, `proposals_created=0`, `eval_findings` tetap `3`, `pr_sink.submissions` tetap `1`, `temporal_episodes` tidak bertambah. | **PASS** |
| **Scenario 3 — Incremental execution** | Tambah 1 sesi baru (`s4`) → hanya `s4` diproses (`evaluated_count=1`, `judge.calls=4`), `eval_findings=4`, existing `s1..s3` utuh. | **PASS** |
| **Scenario 4 — Evaluator version change** | Ganti ke `v2` → 4 sesi dievaluasi pada `v2` (`evaluated_count=4`), historical `v1` findings tetap `4`, `v2` findings `4`. | **PASS** |
| **Scenario 5 — Judge failure & retry** | Mock judge `Err` pada `s5` → `unmeasured_count=1`, `evaluated_count=0`, `has_finding(s5, v1) == false` (tidak dianggap pass). Saat judge pulih & run ulang → otomatis di-retry (`evaluated_count=1`, `unmeasured_count=0`, `has_finding(s5, v1) == true`). | **PASS** |
| **Scenario 6 — Concurrent 2-worker execution** | 2 worker paralel (`tokio::join!`) pada 3 sesi baru (`s6..s8`, mencapai `min_cluster_size=3`) → keduanya `Completed`, 0 duplicate persisted findings (`eval_findings` tepat `8`), `run_a.evaluated_count + run_b.evaluated_count == 3`, `<= 1` proposal baru. | **PASS** |

---

## 5. Idempotency Architecture: Jaminan DB vs Perbaikan Aplikasi

- **Dijamin Database (PostgreSQL `0007_hermes_eval.sql`):**
  - `eval_findings`: `UNIQUE (session_id, evaluator_version)` + `INSERT ... ON CONFLICT DO NOTHING` (`SqlxHermesRepository::insert_finding` mengembalikan `rows_affected() > 0`).
  - `skill_proposals`: `UNIQUE (branch_name)` memetakan unique violation ke `TriageErrorCode::ProposalReviewConflict`.
- **Diperbaiki pada Lapisan Aplikasi (`crates/hermes-eval/src/pipeline.rs`):**
  - Counter `evaluated_count`/`unmeasured_count` disinkronkan secara ketat dengan hasil `insert_finding() == Ok(true)`.
  - `temporal_memory.record_eval_provenance()` di-guard oleh `has_work` agar no-op re-run tidak menulis episode duplikat.
  - `ProposalReviewConflict` pada `create_proposal()` ditangani secara idempotent di bawah concurrency.

---

## 6. Citation Contract Verification & Evidence Boundary

Test: `hermes-eval::pipeline_e2e_test::postgres_trace_source_citation_payload_contract_and_deterministic_selection` — **PASS** (termasuk repeatability byte-identical pada 2 pemanggilan `fetch_candidates` berurutan):
- Memverifikasi ke-8 bentuk payload dengan actual `CitationHit`: object `{status, hits, gap}`, legacy array, empty hits, `NULL`, multiple citations, multiple versions (`u32::MAX > v10 > v2` via `BIGINT`), 10 repeated citations di turn 0 yang ter-deduplikasi & dikalahkan oleh 8 sitasi unik turn 1–2 (`LIMIT 8`), non-object elements (`"non-object-string"`, `null`), dan missing optional metadata (`v?`).
- **Batasan Evidence (Honest Boundary — Phase 2 Scope):** `[CITED_SOP_CONTEXT]` membuktikan **provenance referensi dokumen** (`doc_id`, `source_filename`, `doc_version`, `section_heading`, `sha256` 12-char) dan diskrub oleh `scrub_secrets()`. Ini **belum** memverifikasi bahwa setiap klaim prosedural dalam teks jawaban didukung oleh potongan teks chunk mentah — claim-level grounding terhadap isi chunk adalah lingkup **Phase 2 RAG Grounding**.

---

## 7. Regression Test Results & 8. Actual Rust Workspace Coverage

| Gate | Perintah | Status | Bukti Output Aktual |
| --- | --- | --- | --- |
| **Rust Formatting** | `cargo fmt --all -- --check` (`lightvela-vm` & lokal) | **PASS** | `0` diff (`exit 0`) |
| **Rust Clippy** | `cargo clippy --workspace --all-targets -- -D warnings` (`lightvela-vm`) | **PASS** | `0` warnings (`exit 0`) |
| **Rust Workspace Tests (Live PG)** | `cargo test --workspace -- --test-threads=1` (`TRIAGE_TEST_DATABASE_URL` aktif, `triage_test_verify` fresh migrations `0001`–`0016`) | **PASS** | **`SUITES=69 · PASSED=592 · FAILED=0 · IGNORED=0`** (`exit 0`) |
| **Rust Zero-DB Policy** | `cargo test --workspace zero_db_policy -- --test-threads=1` (`lightvela-vm`) | **PASS** | `0` failed (`exit 0`) |
| **Rust Coverage >= 80% (Live PG)** | `cargo llvm-cov --workspace --fail-under-lines 80 -- --test-threads=1` (`lightvela-vm`, `TRIAGE_TEST_DATABASE_URL` aktif) | **PASS** | **`82.59%` lines** (`35,604` total / `6,197` missed; `79.92%` regions; `74.93%` functions; `exit 0`) |
| **Local Evaluation Suite** | `node --test "evals/tests/*.test.mjs"` | **PASS** | **`312/312 PASS`** (`0` fail, `0` skipped) |
| **100x Formal Invariants** | `100x verify status` | **PASS** | `2/2 holds` (`exit 0`) |
| **Gitleaks Secret Scan** | `gitleaks detect --source . --redact --no-banner` | **PASS** | `264 commits scanned`, `0` leaks (`exit 0`) |

---

## 9. Independent Review Findings (`P1B-F01`–`P1B-F09`) & Penutupan

Fresh-context `Phase 1B Independent Reviewer` memberikan verdict awal **`REQUEST CHANGES`** dengan 9 temuan (`4 CRITICAL` di draft test awal, `1 HIGH`, `2 MEDIUM`, `2 LOW`); **seluruh 9/9 telah ditutup dan diverifikasi pada `lightvela-vm`**:
- `P1B-F01`–`P1B-F04` (CRITICAL — test types & `temporal_episodes` table name): diperbaiki (`PrSubmission`, `TemporalMemoryService::new(..., ChainedAuditSink, None)`, `SkillProposalEngine::new(3).expect(...)`, `temporal_episodes WHERE episode_kind = 'eval_provenance'`).
- `P1B-F05` (HIGH — `INT4` overflow pada `doc_version`): diganti ke `btrim(...) ~ '^[0-9]{1,18}$'` → `::BIGINT`, diuji dengan `u32::MAX`.
- `P1B-F06` (MEDIUM — concurrent `create_proposal` conflict): ditangani idempotent pada `TriageErrorCode::ProposalReviewConflict`.
- `P1B-F07` (MEDIUM — cakupan `LIMIT 8`, non-object, `u32::MAX`, concurrent cluster): seluruh skenario ditambahkan dan lulus di `pipeline_e2e_test.rs`.
- `P1B-F08`–`P1B-F09` (LOW — tie-breaker `doc_version_label ASC`, `s.session_id DESC`, doc-comment evidence boundary): ditambahkan di `postgres.rs`.

---

## 10. Remaining Risks & 11. Phase 2 Readiness Recommendation

- **Remaining Risks:**
  1. Pada concurrent 2-worker yang berjalan tepat bersamaan pada detik yang sama sebelum finding pertama ter-insert, kedua worker tetap dapat memanggil LLM judge sebelum salah satu menang `ON CONFLICT DO NOTHING` (eksekusi DB & proposal tetap 100% bebas duplikat; serialisasi lintas-worker melalui lease/durable job masuk Phase 3 `P1-08`).
  2. `[CITED_SOP_CONTEXT]` saat ini hanya menyediakan metadata provenance dokumen, bukan teks chunk penuh (masuk Phase 2 RAG Grounding).
  3. Live LLM evaluation terhadap stack UAT belum dijalankan (`NOT RUN`); sistem belum `Production ready`.
- **Phase 2 Readiness Recommendation:**
  - **Phase 1B (`F1B-hermes-postgres-reliability`):** **READY FOR FINAL CODEX SIGN-OFF & CLOSURE.**
  - **Phase 2 (RAG Quality, Claim Grounding, SSE Parity & Memory):** Tetap **HOLD** sampai OpenAI Codex menyetujui Phase 1B dan Owner memberikan keputusan formal untuk memulai Phase 2.

---

## 12. Phase 1B Final Targeted Correction (`P1B-C01` & `P1B-C02`) — 2026-12-15

Menindaklanjuti keputusan Owner atas `CONDITIONAL APPROVAL` OpenAI Codex terhadap Phase 1B, dilakukan validasi independen, TDD RED/GREEN, fresh-context independent review, dan full workspace verification terhadap `P1B-C01` dan `P1B-C02` tanpa menambah migration baru maupun dependency baru.

### 12.1 Independent Validation & Root Cause Analysis

| Finding | Severity | Independent Verdict | Lokasi Kode | Root Cause |
| :--- | :--- | :--- | :--- | :--- |
| **`P1B-C01`** Concurrent Proposal Loss | **HIGH** | **`CONFIRMED`** | `crates/hermes-eval/src/pipeline.rs:118` | `proposal_engine.cluster_failures(&findings)` hanya mengagregasi `findings` lokal milik masing-masing worker. Saat 3 failing sessions terpartisi `2+1` atau `1+2` antar 2 worker concurrent dengan `min_cluster_size = 3`, masing-masing worker hanya melihat `2` dan `1` sehingga keduanya menghasilkan `0` proposal, dan run berikutnya melewati ketiga sesi karena `has_finding(session_id, evaluator_version)` sudah `true`. |
| **`P1B-C02`** Proposal Conflict & Side-Effect Accounting | **MEDIUM** | **`CONFIRMED`** | `crates/hermes-eval/src/pipeline.rs:151-204`, `crates/hermes-eval/tests/pipeline_e2e_test.rs:774` | (1) `InMemoryPrSink` di test menambahkan suffix counter `-n` pada `branch_name` sehingga same-branch conflict tidak pernah benar-benar diuji. (2) `pipeline.rs` memanggil `pr_sink.submit_proposal()` **sebelum** `repo.create_proposal()`, sehingga dua worker concurrent dapat menimbulkan duplicate external sink side effects sebelum constraint PostgreSQL `UNIQUE (branch_name)` menolak baris kedua. |

### 12.2 Before vs After Concurrency & Side-Effect Behavior

| Aspek | Before (Pre-Correction) | After (`P1B-C01` + `P1B-C02` Zero Migration) |
| :--- | :--- | :--- |
| **Sumber Agregasi Cluster** | `findings` lokal per worker (`2+1` / `1+2` → `0` proposal permanen) | `HermesRepository::list_findings_in_window(since, until, evaluator_version)` dengan `LEFT JOIN triage_sessions s ON s.session_id = f.session_id`, filter `COALESCE(s.created_at, f.created_at) >= since AND <= until`, `ORDER BY f.created_at ASC, f.finding_id ASC LIMIT 10000` (selaras dengan `PostgresTraceSource` & kompatibel dengan `LangfuseTraceSource`) |
| **Determinisme `branch_name`** | Menggunakan `Utc::now()` di `build_proposal_with_synthesizer` (rentan drift lintas tengah malam UTC) | Menggunakan timestamp akhir window `until` yang deterministik lintas worker dan lintas retry |
| **Urutan Eksekusi Proposal** | `submit_proposal()` → `create_proposal()` (duplicate sink calls sebelum `UNIQUE (branch_name)`) | **DB-First Reservation:** `has_proposal_branch(&branch)` → `create_proposal(pr_url: None)` → hanya pemenang reservasi memanggil `submit_proposal()` → best-effort `update_proposal_pr_url()` (dengan `scrub_secrets`); jika sink `Err` → rollback `delete_pending_proposal()` (`status = 'pending_benchmark' AND benchmark_report_sha256 IS NULL`) |
| **Recovery Pasca Sink Outage** | Cluster hilang secara diam-diam karena sesi sudah berstatus `has_finding = true` | `delete_pending_proposal()` membebaskan `branch_name`; run berikutnya membaca 3 findings dari PostgreSQL tanpa re-judging (`evaluated_count = 0`) dan memulihkan tepat `1` proposal baru |

### 12.3 TDD RED → GREEN & 10-Scenario Deterministic Partition Test Matrix

- **TDD RED (Observed on `lightvela-vm`, isolated PG `triage_test_verify`):** Sebelum perubahan produksi, `postgres_hermes_concurrent_partitions_and_proposal_side_effects` gagal tepat pada Scenario 3 (`2+1`):
  `assertion left == right failed: 3: concurrent 2+1: eligible cluster MUST produce EXACTLY 1 persisted proposal (P1B-C01) — left: 0, right: 1`.
- **Sinkronisasi Deterministik:** Menggunakan `tokio::sync::Barrier`, `PartitionedPostgresSource`, dan `ExactBranchPrSink` (mempertahankan `branch_name` asli tanpa suffix counter; 0 penggunaan `sleep`), dengan fixture sesi ke-3 memiliki `created_at` dalam `[since, until]` dan `updated_at`/`closed_at = until + 2h` untuk memverifikasi ketepatan predikat window.

| # | Skenario (`postgres_hermes_concurrent_partitions_and_proposal_side_effects`) | `judge_calls` | `findings_inserted` | `proposal_attempts` | `successful_sink_submissions` | `persisted_proposals` | `temporal_memory_episodes` | Status |
| :-: | :--- | :-: | :-: | :-: | :-: | :-: | :-: | :-: |
| 1 | Single worker, 3 matching failures | `3` | `3` | `1` | `1` | `1` | `> before` | **PASS** |
| 2 | Concurrent workers, partition `3+0` (immediate post-`join!`) | `3` | `3` | `1` | `1` | `1` | `> before` (`+0` on follow-up) | **PASS** |
| 3 | Concurrent workers, partition `2+1` (immediate post-`join!`) | `3` | `3` | `1` | `1` | `1` | `> before` (`+0` on follow-up) | **PASS** |
| 4 | Concurrent workers, partition `1+2` (immediate post-`join!`) | `3` | `3` | `1` | `1` | `1` | `> before` (`+0` on follow-up) | **PASS** |
| 5 | Concurrent workers, partition `0+3` (immediate post-`join!`) | `3` | `3` | `1` | `1` | `1` | `> before` (`+0` on follow-up) | **PASS** |
| 6 | Identical subsequent execution (re-run pada `2+1`) | `+0` (`3`) | `+0` (`3`) | `+0` (`1`) | `+0` (`1`) | `+0` (`1`) | `+0` (exact equal) | **PASS** |
| 7 | Concurrent same-branch identity conflict (2 worker melihat 3 sesi) | `6` (2×3) | `3` (`eval_a + eval_b = 3`) | `1` | `1` | `1` (`prop_a + prop_b = 1`) | `> before` | **PASS** |
| 8 | Proposal sink failure → recovery (Run 1 fail, Run 2 pulih) | `3` (Run 2: `+0`) | `3` | `1` → `2` | `0` → `1` | `0` → `1` | `> before` | **PASS** |
| 9 | Incremental new eligible session (`RETAIL`, belum cukup cluster) | `4` (`+1`) | `4` (`+1`) | `2` (`+0`) | `1` (`+0`) | `1` (`+0`) | unchanged/consistent | **PASS** |
| 10 | Evaluator version change (`v1` → `v2`, historical `v1` utuh) | `8` (`+4`) | `v1: 4`, `v2: 4` | `2` (`+0`) | `1` (`+0`) | `1` (`r_v2.proposals_created = 0`) | `> before_v2` | **PASS** |

### 12.4 Non-Blocking Backlog — Perbedaan Judge `Err` vs `Ok(EvalVerdict { faithfulness_score: None })`

| Kondisi Judge | `unmeasured_count` | Persist di `eval_findings` | `has_finding(session_id, eval_ver)` | Retry Eligibility pada `evaluator_version` Sama |
| :--- | :--- | :--- | :--- | :--- |
| **(A) Judge returning `Err(...)`** (timeout, HTTP 5xx, malformed JSON) | `+1` | **Tidak ditulis** | `false` | **Otomatis di-retry** pada run berikutnya sampai judge pulih |
| **(B) Judge returning `Ok(EvalVerdict { faithfulness_score: None, .. })`** (judge hidup tetapi skor tidak terukur) | `+1` | **Ditulis** dengan `faithfulness_score = NULL` | `true` | **Tidak di-retry** pada `evaluator_version` yang sama (perlu bump `evaluator_version` atau kebijakan retry khusus) |

- **Keputusan:** Kebijakan retry lebih luas untuk kasus **(B)** (mis. TTL re-evaluation atau flag `recheck_unmeasured`) dicatat ke **Backlog Phase 3 (Autonomous Agent Reliability)** agar lingkup Phase 1B tetap terfokus dan zero-migration.

### 12.5 Fresh-Context Independent Review (`Phase 1B Targeted Correction Reviewer`)

Review adversarial konteks baru menghasilkan **8 temuan** (`1 CRITICAL`, `3 HIGH`, `3 MEDIUM`, `1 LOW`) — seluruh **`8/8` temuan ditutup dan diverifikasi ulang**:
1. **CRITICAL #1 (`hermes.rs`):** Predikat `s.updated_at` & `INNER JOIN triage_sessions` tidak cocok dengan `PostgresTraceSource` (`s.created_at`) dan memutus `LangfuseTraceSource` → diubah menjadi `LEFT JOIN triage_sessions` + `COALESCE(s.created_at, f.created_at)` + regresi `updated_at = until + 2h`.
2. **HIGH #2 (`pipeline_e2e_test.rs`):** `p_reconcile` dipanggil sebelum assert `proposals == 1` pada Scenarios 2–5 → assertion diperketat langsung pasca `tokio::join!(p_a, p_b)` (`run_a.proposals_created + run_b.proposals_created == 1`), lalu `p_reconcile` dijadikan strict no-op check.
3. **HIGH #3 (`pipeline.rs`):** `?` pada `update_proposal_pr_url` pasca `submit_proposal` sukses dapat membatalkan run → diubah ke best-effort `tracing::warn!` agar accounting `proposals_created` & `temporal_memory` tetap akurat.
4. **HIGH #4 (`spec/SPEC-F1B-hermes-postgres-reliability.md` & `hermes.rs`):** Spec disinkronkan ke `list_findings_in_window` dan ditambahkan batas atas defensif `LIMIT 10000`.
5. **MEDIUM #5 (`hermes.rs`):** Ditambahkan unit test untuk `list_findings_in_window`, `has_proposal_branch`, `update_proposal_pr_url` (`Ok`, `ProposalNotFound`, scrubbing), dan `delete_pending_proposal`.
6. **MEDIUM #6 (`pipeline.rs` & `hermes.rs`):** Warning saat `sub.branch_name != change.branch_name`, `scrub_secrets(pr_url)` di `update_proposal_pr_url`, dan guard `AND benchmark_report_sha256 IS NULL` di `delete_pending_proposal`.
7. **MEDIUM #7 (`pipeline_e2e_test.rs`):** Melengkapi assertion seluruh 6 counter di Scenarios 1–10.
8. **LOW #8 (`pipeline_e2e_test.rs`):** Menghapus counter suffix pada `InMemoryPrSink` di test `postgres_hermes_full_cycle_idempotency_and_concurrency` dan memperketat assertion `<= 1` menjadi `== 1`.

### 12.6 Actual Final Verification Output (2026-12-15, Post-Correction)

Seluruh gate dijalankan pada `lightvela-vm` terhadap ephemeral isolated PostgreSQL `triage_test_verify` (fresh migrations `0001`–`0016`, `TRIAGE_TEST_DATABASE_URL` aktif tanpa mencetak kredensial) dan lokal:

| Gate | Command | Observed Result | Status |
| :--- | :--- | :--- | :-: |
| Rust Format | `cargo fmt --all -- --check` | `0` diff | **PASS** |
| Rust Clippy | `cargo clippy --workspace --all-targets -- -D warnings` | `0` warnings, `0` errors | **PASS** |
| Rust Workspace Tests (Live PG) | `cargo test --workspace -- --test-threads=1` | **`69` suites · `593` passed · `0` failed · `0` ignored** (termasuk `postgres_hermes_concurrent_partitions_and_proposal_side_effects` 10 skenario) | **PASS** |
| Zero-DB Policy | `cargo test --workspace zero_db_policy -- --test-threads=1` | `3/3` policy tests PASS | **PASS** |
| Rust Line Coverage (Live PG) | `cargo llvm-cov --workspace --fail-under-lines 80 -- --test-threads=1` | **`82.60%` lines** (`35,816` total / `6,233` missed; `79.83%` regions; `74.66%` functions; `pipeline.rs` `81.25%` lines, `hermes.rs` `85.14%` lines) | **PASS** |
| Evaluation Suite | `node --test "evals/tests/*.test.mjs"` | **`312/312` PASS** (`0` fail, `0` skip) | **PASS** |
| Formal Invariants | `100x verify status` | **`2/2` holds** | **PASS** |
| Secret Scan | `gitleaks detect --source . --redact --no-banner` & `--no-git` on `hermes.rs` | **`0` leaks** (`264` commits + working tree clean) | **PASS** |

### 12.7 Remaining Limitations & Phase 2 Readiness

- **Remaining Limitations:**
  - `InMemoryHermesRepository::list_findings_in_window` tidak memiliki tabel `triage_sessions` sehingga menyaring berdasarkan `evaluator_version` saja (terdokumentasi di trait doc comment; produksi menggunakan `SqlxHermesRepository`).
  - `SkillProposalEngine::assemble_change` memasukkan `cluster.count` ke `proposed_content` → `short_sha` → `branch_name`; re-run identik menghasilkan `0` duplikat, sementara tambahan failing finding baru di segmen & kategori yang sama dalam window yang sama akan membentuk proposal baru yang merefleksikan bukti tambahan.
  - Kebijakan retry untuk Judge `Ok(EvalVerdict { faithfulness_score: None })` didefer ke Phase 3.
  - Live LLM evaluation belum dijalankan (`NOT RUN`); Production Ready tetap **`NO`**.
- **Readiness Verdict:** Seluruh temuan `P1B-C01` dan `P1B-C02` telah ditutup dan diverifikasi penuh. Phase 1B siap untuk **final sign-off OpenAI Codex**. Phase 2 tetap **HOLD**.

---

## 13. Phase 1B Final Identity Correction (`P1B-C03` & `P1B-C05`) & Phase 3 Backlog (`P1B-C04`) — 2026-12-15

Menindaklanjuti keputusan Owner atas review OpenAI Codex (`P1B-C01: CLOSED`, `P1B-C02: APPROVED FOR IDENTICAL BRANCH IDENTITY`, `P1B-C03: TARGETED CORRECTION REQUIRED`, `P1B-C04: DEFER TO PHASE 3`, `P1B-C05: TARGETED TEST CORRECTION REQUIRED`), dilakukan validasi independen, TDD RED/GREEN, fresh-context independent review, dan full workspace verification tanpa migration baru maupun dependency baru.

### 13.1 Independent Validation (`P1B-C03` & `P1B-C05`)

| Finding | Verdict | Lokasi Kode | Root Cause |
| :--- | :---: | :--- | :--- |
| **`P1B-C03`** Deterministic Proposal Identity | **`CONFIRMED`** | `crates/hermes-eval/src/proposal/engine.rs:454-478`, `crates/hermes-eval/src/pipeline.rs:139-159` | `branch_name` dibentuk dari `until.format("%Y%m%d")` dan `sha256(proposed_content)[..8]` yang menyertakan teks hasil `LlmSkillSynthesizer`. Akibatnya, evidence identik menghasilkan `branch_name` berbeda ketika wording LLM berubah, fallback vs LLM terjadi bersamaan, atau rolling window melintasi tengah malam UTC. Selain itu, `has_proposal_branch()` dipanggil **sesudah** `build_proposal_with_synthesizer()` sehingga no-op run membuang inference LLM. |
| **`P1B-C05`** Concurrency Test Reliability | **`CONFIRMED`** | `crates/hermes-eval/tests/pipeline_e2e_test.rs:1495-1515` | Scenario 7 menggunakan `barrier_after: Some((3, barrier.clone()))` di dalam `SyncSyntheticJudge::evaluate()`. Jika Worker A lebih dulu menyimpan finding ke PostgreSQL sebelum Worker B menyelesaikan `TraceSampler::select()`, Worker B mendapat `< 3` judge calls dan tidak pernah mencapai barrier (deadlock). |

### 13.2 Evidence Identity Design Decision (Zero Migration)

Memisahkan 5 identitas secara eksplisit di `crates/hermes-eval/src/proposal/engine.rs` (`ProposalIdentity`, `derive_proposal_identity`):

1. **Evidence Identity (`evidence_fingerprint` — 64-char SHA-256 hex):** SHA-256 dari tuple kanonis:
   `v1|seg=<SEGMENT>|cat=<failure_category>|base_ver=<fm.version>|base_sha=<sha256(LF-normalized base_skill)>|sessions=<sorted_unique_session_ids>`
   - Menolak `session_ids` kosong (`TriageErrorCode::InvalidArgument`); menormalisasi `\r\n` → `\n` pada `base_skill` agar identik lintas Windows/Linux; men-deduplikasi `session_ids` sebelum menghitung `count` / `min_cluster_size` di `cluster_failures()`.
   - **Independen** dari wording hasil LLM, mode fallback vs LLM, tanggal rolling window (`until` / `Utc::now()`), dan `evaluator_version`.
2. **Git Branch Identity (`branch_name`):** `hermes/skill-<seg>-<base_skill_YYYYMMDD>-<evidence_fingerprint[..12]>` — tetap 100% lolos `validate_branch_name` (`^hermes/skill-(ebis|retail|wibs|general)-[0-9]{8}-[0-9a-f]{7,12}$`) dan `skill_proposals_branch_name_key` (`UNIQUE (branch_name)`) tanpa perubahan schema/migration. `base_skill_YYYYMMDD` berasal dari prefix ISO `YYYY-MM-DD` / `YYYYMMDD` pada frontmatter `updated_at` base skill (fallback `"00000000"`).
3. **Proposal Content Hash (`proposed_content_sha256`):** Tetap `sha256_bytes(proposed_content.as_bytes())`, merepresentasikan konten markdown aktual yang diusulkan.
4. **Evaluation Run Identity (`run_id`):** UUID unik per eksekusi `run_once()`.
5. **Evaluator Version (`evaluator_version`):** Mengatur re-evaluation pada `eval_findings` (`UNIQUE (session_id, evaluator_version)`), **tidak** dimasukkan ke `evidence_fingerprint`. Proposal baru hanya diizinkan bila evidence operasional berubah (`session_ids` berubah, `failure_category` berubah, `segment` berubah, atau `base_skill` berubah).

### 13.3 Before vs After Behavior

| Skenario | Before (`P1B-C03`) | After (`P1B-C03` + Pre-Synthesis Guard) |
| :--- | :--- | :--- |
| **Different valid LLM wording pada evidence identik** | `branch_name` berbeda → **2** proposals & **2** Git submissions | `evidence_fingerprint` & `branch_name` identik → `UNIQUE (branch_name)` menjamin **1** proposal, **1** Git submission, **0** overwrite |
| **Deterministic fallback vs LLM synthesis pada evidence identik** | `branch_name` berbeda → **2** proposals & **2** Git submissions | `branch_name` identik → **1** proposal, **1** Git submission, **0** overwrite |
| **Rolling window melintasi tengah malam UTC (`23:59` → `00:30`)** | `date_compact` berubah → **2** proposals + redundant LLM call | `base_skill_YYYYMMDD` + `evidence_fingerprint` tetap sama → **`0`** proposal baru & **`0`** `synthesizer_calls` tambahan |
| **Identical subsequent no-op run & `v1→v2` pada evidence identik** | Memanggil LLM synthesizer sebelum cek `has_proposal_branch` | Pre-synthesis `derive_proposal_identity` + `has_proposal_branch` → **`0`** `synthesizer_calls` tambahan |
| **Scenario 7 concurrency barrier (`P1B-C05`)** | Barrier pada `judge_calls == 3` (rentan deadlock akibat `has_finding`) | `BarrierTraceSource` pada `fetch_candidates` (dijamin dicapai kedua worker) + bounded timeout 10s/15s + **5x repeated runs** (0 `sleep`) |

### 13.4 TDD RED → GREEN & Synthetic LLM Integration Test Matrix (`synthesizer: Some(...)`)

- **TDD RED (Observed on `lightvela-vm`):** Sebelum perbaikan, `postgres_hermes_synthesizer_evidence_identity_and_midnight_window` gagal tepat pada **Scenario B**:
  `assertion left == right failed: P1B-C03 Scenario B: different LLM wording on identical evidence MUST produce EXACTLY 1 proposal — left: 2, right: 1`.
- **TDD GREEN (`postgres_hermes_synthesizer_evidence_identity_and_midnight_window` + unit test `derive_proposal_identity_invariants_and_single_field_sensitivity`):**

| # | Skenario (`synthesizer: Some(...)`) | `judge_calls` | `synthesizer_calls` | `proposal_attempts` | `successful_sink_submissions` | `persisted_proposals` | `temporal_memory_episodes` | Non-Overwrite / Hash | Status |
| :-: | :--- | :-: | :-: | :-: | :-: | :-: | :-: | :--- | :-: |
| **A** | Identical evidence + identical LLM wording (2 workers concurrent) | `3..=6` (`eval=3`) | `2` (both raced) | `1` | `1` | `1` | `> before` | `persisted_sha == sha256(content)` | **PASS** |
| **B** | Identical evidence + **different valid LLM wording** (2 workers concurrent) | `3..=6` (`eval=3`) | `2` (both raced) | `1` | `1` | `1` | `> before` | `persisted_sha == sha256(winner)` | **PASS** |
| **C** | Identical evidence + **deterministic fallback vs LLM synthesis** (2 workers) | `3..=6` (`eval=3`) | `2` (1 Err, 1 Ok) | `1` | `1` | `1` | `> before` | `persisted_sha == sha256(winner)` | **PASS** |
| **D** | Identical evidence + **rolling window crossing UTC midnight** (`23:59 → 00:30`) | `3` (`+0`) | `1` (`+0`) | `1` (`+0`) | `1` (`+0`) | `1` (`+0`) | unchanged (`+0`) | Pre-synthesis guard skipped LLM | **PASS** |
| **E** | Identical subsequent **no-op execution** | `3` (`+0`) | `1` (`+0`) | `1` (`+0`) | `1` (`+0`) | `1` (`+0`) | unchanged (`+0`) | Strict no-op | **PASS** |
| **F** | **Incremental genuinely new evidence** (+1 EBIS failing session) | `7` (`+1`) | `2` (`+1`) | `2` (`+1`) | `2` (`+1`) | `2` (`+1`) | `> before` | New fingerprint → new proposal | **PASS** |
| **G** | **Different failure category** (`Hallucination` vs `CitationGap`) | `3` (of 6 G+H) | `1` (of 2 G+H) | `1` (of 2 G+H) | `1` (of 2 G+H) | `1` (of 2 G+H) | `> before` | Single-field sensitivity also unit-tested | **PASS** |
| **H** | **Different segment** (`RETAIL` vs `EBIS`) | `3` (of 6 G+H) | `1` (of 2 G+H) | `1` (of 2 G+H) | `1` (of 2 G+H) | `1` (of 2 G+H) | `> before` | Single-field sensitivity also unit-tested | **PASS** |
| **I1** | Evaluator version change (`v1→v2`) on **identical evidence** | `6` (`+3`) | `1` (`+0`) | `1` (`+0`) | `1` (`+0`) | `1` (`+0`) | `> before` | `v1: 3`, `v2: 3` findings; `0` dup proposal | **PASS** |
| **I2** | Evaluator version change (`v2`) with **genuinely new evidence** | `9` (`+2`) | `3` (`+1`) | `3` (`+1`) | `3` (`+1`) | `3` (`+1`) | `> before` | Policy permits new proposal on new evidence | **PASS** |

- **Barrier Reliability Test (`P1B-C05`):** Scenario 7 (`BarrierTraceSource` pada `fetch_candidates` dengan bounded timeout `10s`/`15s`, zero `sleep`) dijalankan **5 iterasi berturut-turut** pada isolated PostgreSQL dan lulus `5/5` dengan `evaluated_count = 3`, `proposals_created = 1`, `proposal_attempts = 1`, `successful_sink_submissions = 1`, `persisted_proposals = 1` tanpa deadlock maupun flakiness.

### 13.5 Fresh-Context Independent Review (`Phase 1B Identity Correction Reviewer`)

Review adversarial konteks baru menghasilkan **0 CRITICAL, 3 HIGH, 2 MEDIUM, 3 LOW** — seluruh **`7/7` temuan wajib/rekomendasi ditutup** (1 opsional micro-optimization `derive_proposal_identity` call reuse dibiarkan sederhana agar tidak mengubah public signature):
- **HIGH #1:** Menambahkan `synth_calls == 2`, `judge_calls in 3..=6`, serta non-overwrite `persisted_sha == sha256(submitted[0])` pada Scenarios A, B, dan C.
- **HIGH #2:** Menambahkan Scenario I Part 2 (`v2` dengan bukti baru → `+1` proposal) dan melengkapi assertion seluruh 6 metrik pada Scenarios D, F, G, H, I.
- **HIGH #3 + MEDIUM #4 + LOW #6:** Menolak `session_ids.is_empty()`, men-deduplikasi `session_ids` sebelum `min_cluster_size`/count di `cluster_failures()`, menormalisasi `\r\n` → `\n` pada `base_skill_sha`, memperketat `compact_date_from_frontmatter` ke prefix `YYYY-MM-DD`/`YYYYMMDD`, dan menambahkan unit test `derive_proposal_identity_invariants_and_single_field_sensitivity`.
- **MEDIUM #5 + LOW #7:** Menggunakan stride disjoint 5 hari per `case_tag` (0% risiko birthday collision) dan menguji single-field sensitivity secara terisolasi pada `engine.rs`.

### 13.6 Actual Final Verification Output (2026-12-15, Post-`P1B-C03`/`P1B-C05`)

| Gate | Command | Observed Result | Status |
| :--- | :--- | :--- | :-: |
| Rust Format | `cargo fmt --all -- --check` | `0` diff | **PASS** |
| Rust Clippy | `cargo clippy --workspace --all-targets -- -D warnings` | `0` warnings, `0` errors | **PASS** |
| Rust Workspace Tests (Live PG) | `cargo test --workspace -- --test-threads=1` (`TRIAGE_TEST_DATABASE_URL` aktif) | **`69` suites · `595` passed · `0` failed · `0` ignored** (incl. `derive_proposal_identity_invariants_and_single_field_sensitivity` & `postgres_hermes_synthesizer_evidence_identity_and_midnight_window`) | **PASS** |
| Zero-DB Policy | `cargo test --workspace zero_db_policy -- --test-threads=1` | `3/3` policy tests PASS | **PASS** |
| Rust Line Coverage (Live PG) | `cargo llvm-cov --workspace --fail-under-lines 80 -- --test-threads=1` | **`82.68%` lines** (`35,972` total / `6,232` missed; `79.91%` regions; `74.71%` functions; `engine.rs` **`91.35%`**, `hermes.rs` **`85.14%`**, `pipeline.rs` **`79.72%`** / `100%` fn) | **PASS** |
| Evaluation Suite | `node --test "evals/tests/*.test.mjs"` | **`312/312` PASS** (`0` fail, `0` skip) | **PASS** |
| Formal Invariants | `100x verify status` | **`2/2` holds** | **PASS** |
| Secret Scan | `gitleaks detect --source . --redact --no-banner` & `--no-git` on `crates/hermes-eval` | **`0` leaks** (`264` commits + working tree clean) | **PASS** |

### 13.7 Mandatory Phase 3 Autonomous Reliability Backlog (`P1B-C04` — Documented Only)

Seluruh skenario crash & distributed recovery berikut **secara eksplisit dicatat sebagai mandatory acceptance criteria Phase 3 (Autonomous Agent Reliability)** dan **tidak** diimplementasikan di Phase 1B. Phase 1B **tidak** mengklaim exactly-once external side effects untuk skenario crash di bawah ini:

1. **Crash after database reservation before Git submit** (row `pending_benchmark` tertinggal tanpa branch Git).
2. **Crash after successful Git side effect before persistence acknowledgement** (`pr_url` / `eval_runs` status belum tercatat).
3. **Local branch created but commit failed** (partial local Git state).
4. **Reservation rollback failure** (`delete_pending_proposal` gagal saat DB tidak tersedia sesudah sink error).
5. **Ambiguous external submission result** (network timeout pasca HTTP/Git request terkirim).
6. **Stale reservation reconciliation** (lease/TTL reconciliation untuk `pending_benchmark` tanpa branch/PR).
7. **Durable retry and recovery** (transactional outbox / durable job queue dengan idempotency key eksternal).
8. **Judge `Ok(EvalVerdict { faithfulness_score: None })` retry policy** (kebijakan re-evaluation selektif untuk verdict terukur-null).

### 13.8 Remaining Limitations & Formal Phase 1B Closure Recommendation

- **Remaining Limitations:**
  - `P1B-C04` crash-recovery & durable external side-effect reconciliation didefer ke Phase 3 (§13.7).
  - Live LLM evaluation belum dijalankan (`NOT RUN`); Production Ready tetap **`NO`**.
  - `InMemoryHermesRepository::list_findings_in_window` tidak memiliki tabel `triage_sessions` sehingga menyaring by `evaluator_version` (produksi menggunakan `SqlxHermesRepository`).
- **Formal Recommendation:** Seluruh acceptance criteria Phase 1B (`P0-03`, deterministic citation selection, real citation payload contract, full-cycle idempotency, `P1B-C01`, `P1B-C02`, `P1B-C03`, `P1B-C05`, serta dokumentasi backlog `P1B-C04`) telah terpenuhi dengan bukti verifikasi aktual pada isolated PostgreSQL (`69 suites · 595/595 passed`, `82.68%` lines). **Direkomendasikan untuk penutupan formal Phase 1B setelah final independent review OpenAI Codex.** Phase 2 tetap **HOLD**.

## 14. Penutupan teknis 15 Desember 2026

Codex menyetujui penutupan F1B berdasarkan review kode dan bukti VM pada bagian 13.6. Hasil PostgreSQL dan coverage berasal dari AGY. Kompilasi ulang lokal terhambat cache calamine 0.39.0. Delapan butir pemulihan pada bagian 13.7 tetap wajib untuk Phase 3. UAT model live belum dijalankan.
