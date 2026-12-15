# SPEC — Phase 1B: Hermes PostgreSQL Evidence, Deterministic Citation Selection, Idempotency & Integration Reliability (`F1B-hermes-postgres-reliability`)

**Tanggal:** 2026-12-15\
**Scope:** Sisa acceptance criteria Phase 1B di atas `P0-03` schema compatibility yang sudah APPROVED (`crates/hermes-eval/`, `crates/triage-engine/src/db/repositories/hermes.rs` hanya bila diperlukan — tanpa perubahan skema migration baru, tanpa kolom dummy, tanpa memperluas scope ke Phase 2).

---

## 1. Masalah & Root Cause yang Diselesaikan

1. **Non-Deterministic Citation Selection (`crates/hermes-eval/src/source/postgres.rs`):**
   - Query sebelumnya melakukan `LIMIT 8` di dalam subquery **sebelum** `DISTINCT` dan tanpa `ORDER BY` eksplisit. Dampaknya: (a) urutan sitasi non-deterministik antar-eksekusi, (b) 8 duplikat sitasi di turn awal dapat mengisi penuh kuota `LIMIT 8` sehingga sitasi relevan dari turn terbaru hilang, dan (c) `content_sha256` untuk traceability provenance tidak disertakan.
2. **Real Citation Payload Contract (`sessions.rs` vs test):**
   - Backend `sessions.rs` menyimpan `triage_messages.citations` sebagai objek `{ "status": "matched", "hits": [CitationHit, ...], "gap": null }`, sedangkan test `P0-03` awal hanya menguji bentuk legacy array `[CitationHit, ...]`.
   - Kontrak wajib mendukung dan menguji ke-8 variasi payload menggunakan serialisasi `CitationHit` aktual: (1) actual object with hits, (2) legacy array, (3) empty hits, (4) null citations, (5) multiple citations, (6) multiple document versions, (7) repeated citations, (8) missing optional metadata (`section_heading`/`content_sha256`/`doc_version`).
3. **Full-Cycle Idempotency & Concurrent Accounting (`crates/hermes-eval/src/pipeline.rs`):**
   - **Bug A (Concurrent accounting):** `run.evaluated_count` / `run.unmeasured_count` dinaikkan *sebelum* mengecek hasil `repo.insert_finding()`. Jika 2 worker berjalan paralel pada dataset yang sama, worker yang kalah `ON CONFLICT (session_id, evaluator_version) DO NOTHING` (`Ok(false)`) tetap melaporkan `evaluated_count > 0` padahal 0 finding baru dipersist.
   - **Bug B (Duplicate temporal memory provenance on no-op run):** Pada identical re-run (`findings.is_empty() && recorded_proposals.is_empty() && run.unmeasured_count == 0`), `pipeline.rs` tetap memanggil `temporal_memory.record_eval_provenance(...)`, menciptakan duplicate/noise provenance record.

---

## 2. Kontrak Spesifikasi

### 2.1 Deterministic Citation Selection (`PostgresTraceSource`)
- Ekstrak elemen sitasi dari `triage_messages.citations`:
  - Jika `jsonb_typeof(mc.citations) = 'array'` → `mc.citations`.
  - Jika `jsonb_typeof(mc.citations) = 'object' AND jsonb_typeof(mc.citations->'hits') = 'array'` → `mc.citations->'hits'`.
  - Selain itu (termasuk `NULL`, `hits: []`, atau objek tanpa array `hits`) → `'[]'::jsonb`.
- **Deduplicate sebelum `LIMIT 8`:** Kelompokkan berdasarkan identitas referensi `(doc_id, source_filename, doc_version, section_heading, sha_prefix)` dengan agregasi `MAX(mc.turn_index) AS latest_turn` dan `MAX(mc.created_at) AS latest_created_at`.
- **Stable Ordering & Tie-Breaker:**
  `ORDER BY latest_turn DESC, latest_created_at DESC, doc_id ASC, doc_version DESC, source_filename ASC, section_heading ASC, sha_prefix ASC LIMIT 8`
  lalu `string_agg(ref_line, E'\n' ORDER BY ...)` dengan urutan identik dan `left(..., 800)`.
- **Format `ref_line` (Provenance-Traceable):**
  `<doc_id> | <source_filename> | v<doc_version>[ | <section_heading>][ | sha256=<12-char>]`
- **Privacy & Batasan Evidence:**
  - Seluruh `transcript_excerpt` tetap melewati `scrub_secrets()`.
  - *Keterbatasan (Phase 2 Scope):* Metadata sitasi (`doc_id`, `source_filename`, `doc_version`, `section_heading`, `content_sha256`) membuktikan **provenance referensi dokumen**, bukan bukti penuh bahwa setiap klaim prosedural dalam jawaban didukung oleh isi chunk teks mentah. Claim-level grounding terhadap teks chunk masuk **Phase 2 RAG Grounding**.

### 2.2 Full-Cycle Idempotency & Accounting (`HermesPipeline`)
- **Accounting akurat:** `run.evaluated_count` / `run.unmeasured_count` untuk verdict `Ok(verdict)` hanya dinaikkan bila `repo.insert_finding()` mengembalikan `Ok(true)`. Jika `Ok(false)` (duplicate conflict oleh concurrent worker), finding tidak dimasukkan ke `findings` dan counter tidak digelembungkan.
- **Zero Duplicate Memory Records pada No-Op Run:** `temporal_memory.record_eval_provenance(...)` hanya dipanggil bila `!findings.is_empty() || !recorded_proposals.is_empty() || run.unmeasured_count > 0`.
- **6 Skenario Wajib (Isolated Live PostgreSQL + Fresh Migrations `0001`–`0016`):**
  1. **First execution:** Eligible sessions diproses, findings tercatat, `EvalRunStatus::Completed`, `evaluator_version` tersimpan, provenance & `[CITED_SOP_CONTEXT]` dapat ditelusuri.
  2. **Identical execution:** Dataset & `evaluator_version` sama → 0 duplicate findings, 0 duplicate proposals, 0 duplicate temporal memory records, 0 evaluasi ulang (`judge_calls == 0`).
  3. **Incremental execution:** Sesi baru ditambahkan → hanya sesi baru eligible yang diproses, existing findings tidak berubah.
  4. **Evaluator version change:** `evaluator_version` baru (`v2`) → sesi dievaluasi ulang pada versi baru, historical findings (`v1`) tetap utuh di `eval_findings`.
  5. **Judge failure & retry:** Mock judge gagal (`Err`) → `unmeasured_count` akurat, tidak dianggap pass, tidak menulis row `eval_findings`, dan otomatis di-retry saat judge pulih pada run berikutnya.
  6. **Concurrent execution:** 2 worker paralel pada dataset sama → `UNIQUE (session_id, evaluator_version)` + `ON CONFLICT DO NOTHING` di PostgreSQL menjamin 0 duplicate persisted findings, total `evaluated_count` across kedua run sama persis dengan jumlah sesi unik (tidak double-counted), dan 0 duplicate proposals (`UNIQUE (branch_name)` + cluster berbasis `findings` yang benar-benar ter-insert).

### 2.3 Targeted Correction (`P1B-C01` & `P1B-C02`) — DB-Backed Cluster Aggregation & Pre-Sink Conflict Guard (Zero Migration)
- **`P1B-C01` (Concurrent Proposal Loss):**
  - `HermesRepository` menambahkan 4 metode ringan di atas tabel existing (`0007_hermes_eval.sql`, tanpa migration baru):
    - `list_findings_in_window(since, until, evaluator_version)` — membaca seluruh persisted findings dalam window evaluasi secara deterministik (`LEFT JOIN triage_sessions s ON s.session_id = f.session_id`, filter `COALESCE(s.created_at, f.created_at) >= since AND <= until` agar selaras dengan `PostgresTraceSource` sekaligus tetap kompatibel dengan `LangfuseTraceSource`, `ORDER BY f.created_at ASC, f.finding_id ASC LIMIT 10000`).
    - `has_proposal_branch(branch_name)` — cek eksistensi `branch_name` pada `skill_proposals`.
    - `update_proposal_pr_url(proposal_id, pr_url)` — melengkapi `pr_url` (dengan `scrub_secrets`) secara best-effort pasca `submit_proposal()` sukses tanpa membatalkan status `Completed` apabila terjadi error DB transien.
    - `delete_pending_proposal(proposal_id)` — rollback reservasi `status = 'pending_benchmark' AND benchmark_report_sha256 IS NULL` secara aman hanya jika `submit_proposal()` gagal (`Err`), agar tidak ada silent loss pada recovery run berikutnya dan tidak pernah menghapus proposal yang sudah memiliki hasil benchmark.
  - `HermesPipeline::run_once` mengagregasi cluster dari **persisted findings** (`list_findings_in_window`) dan memakai timestamp `until` yang deterministik untuk `build_proposal_with_synthesizer`, sehingga partisi concurrent `3+0`, `2+1`, `1+2`, dan `0+3` selalu menghasilkan keputusan bisnis yang identik dengan eksekusi serial (`tepat 1 proposal`, tanpa perlu run tambahan).
  - Catatan perilaku incremental: `SkillProposalEngine::assemble_change` menyertakan `cluster.count` ke dalam `proposed_content` → `short_sha` → `branch_name`, sehingga re-run identik memiliki `branch_name` sama (0 duplikat), sementara tambahan failing finding baru di segmen & kategori yang sama pada window yang sama akan membentuk proposal versi terbaru yang mencerminkan bukti tambahan.
- **`P1B-C02` (Proposal Conflict & Side-Effect Accounting):**
  - Urutan eksekusi proposal diubah menjadi **DB-First Reservation**:
    1. Cek `repo.has_proposal_branch(&change.branch_name)` → jika sudah ada, langsung `continue` (**0 sink call**).
    2. Reservasi atomik lewat `repo.create_proposal(proposal)` (mengandalkan `UNIQUE (branch_name)` PostgreSQL) **sebelum** memanggil `pr_sink.submit_proposal()`. Jika `ProposalReviewConflict` → langsung `continue` (**0 sink call**, tidak menimpa proposal existing).
    3. Hanya pemenang reservasi yang memanggil `pr_sink.submit_proposal()`. Jika sukses & mengembalikan `pr_url`, panggil `repo.update_proposal_pr_url()` secara best-effort (dan log peringatan jika `sub.branch_name != change.branch_name`). Jika sink gagal (`Err`), panggil `repo.delete_pending_proposal(proposal_id)` agar cluster dapat dipulihkan pada run berikutnya.
- **Non-Blocking Backlog (Phase 3):** Perbedaan antara (A) Judge returning `Err` (`unmeasured_count += 1`, tidak menulis `eval_findings`, otomatis di-retry saat judge pulih) vs (B) Judge returning `Ok(EvalVerdict { faithfulness_score: None })` (`unmeasured_count += 1`, dipersist dengan `faithfulness_score = NULL`, tidak di-retry pada `evaluator_version` yang sama). Kebijakan retry lebih luas untuk (B) dicatat ke backlog Phase 3.

### 2.4 Final Identity Correction (`P1B-C03` & `P1B-C05`) & Phase 3 Backlog (`P1B-C04`)
- **`P1B-C03` (Deterministic Evidence-Based Proposal Identity — Zero Migration):**
  - Memisahkan secara eksplisit 5 identitas:
    1. **Evidence Identity (`evidence_fingerprint` — 64-char SHA-256 hex):** SHA-256 dari canonical tuple `(segment, failure_category, base_skill_version, base_skill_sha256, sorted_unique_session_ids)`. **Independen** dari wording hasil `LlmSkillSynthesizer`, fallback vs LLM mode, dan tanggal rolling window (`until` / `Utc::now()`).
    2. **Git Branch Identity (`branch_name`):** `hermes/skill-{seg_lower}-{base_skill_date_compact}-{evidence_fingerprint[..12]}` (tetap 100% mematuhi `validate_branch_name` `^hermes/skill-(ebis|retail|wibs|general)-[0-9]{8}-[0-9a-f]{7,12}$`, tanpa migration baru; `base_skill_date_compact` berasal dari frontmatter `updated_at` base skill sehingga stabil lintas tengah malam UTC).
    3. **Proposal Content Hash (`proposed_content_sha256`):** Tetap `sha256_bytes(proposed_content.as_bytes())`, merepresentasikan konten aktual yang diusulkan.
    4. **Evaluation Run Identity (`run_id`):** UUID unik per `run_once()`.
    5. **Evaluator Version (`evaluator_version`):** Mengatur re-evaluation di `eval_findings`, **tidak** dimasukkan ke `evidence_fingerprint`. Proposal baru diperbolehkan hanya jika bukti aktual berubah (`session_ids` berubah, `failure_category` berubah, `segment` berubah, atau `base_skill` berubah).
  - **Pre-Synthesis Duplicate Guard:** `HermesPipeline::run_once` menghitung `ProposalIdentity` melalui `SkillProposalEngine::derive_proposal_identity(&cluster, &existing_md)` dan memeriksa `repo.has_proposal_branch(&identity.branch_name)` **sebelum** memanggil `build_proposal_with_synthesizer()` agar identical no-op runs dan `evaluator_version` change dengan evidence identik memiliki `synthesizer_calls == 0`.
  - **Atomic DB Coordination:** Jika dua worker concurrent lolos pre-check lalu menghasilkan wording LLM berbeda atau fallback vs LLM, keduanya menghasilkan `branch_name` identik dan PostgreSQL `UNIQUE (branch_name)` menjamin tepat 1 pemenang (`ProposalReviewConflict` untuk worker kedua, 0 duplicate sink submission, 0 overwrite).
- **`P1B-C05` (Concurrency Test Reliability):**
  - Sinkronisasi barrier di Scenario 7 tidak boleh bergantung pada jumlah `judge_calls` (yang dapat berkurang akibat `has_finding()`).
  - Gunakan barrier pada titik yang **dijamin dicapai** oleh kedua worker (mis. pasca `fetch_candidates` sebelum `sampler.select` dan/atau di `list_findings_in_window`) dengan `tokio::time::timeout` terbatas + pesan kegagalan actionable (tanpa `sleep`) serta uji repeated execution untuk membuktikan bebas deadlock/flakiness.
- **`P1B-C04` (Mandatory Phase 3 Autonomous Reliability Backlog — Documented Only, Not Implemented in Phase 1B):**
  - Crash setelah DB reservation sebelum Git submit; crash setelah Git submit berhasil sebelum persistence acknowledgement; local branch dibuat tetapi commit gagal; kegagalan rollback reservation; ambiguous external submission result; stale reservation reconciliation; durable retry & recovery; serta kebijakan retry untuk Judge `Ok(EvalVerdict { faithfulness_score: None })`. Phase 1B **tidak** mengklaim exactly-once external side effects untuk skenario crash tersebut.

---

## 3. Acceptance Criteria
- Seluruh 6 skenario idempotency & 8 bentuk citation payload lulus pada isolated PostgreSQL dengan fresh migrations `0001`–`0016`.
- `cargo fmt --all -- --check`: `0` diff.
- `cargo clippy --workspace --all-targets -- -D warnings`: `0` warnings.
- `cargo test --workspace -- --test-threads=1` (`TRIAGE_TEST_DATABASE_URL` aktif): `100%` pass, `0` failed, `0` ignored.
- `cargo test --workspace zero_db_policy -- --test-threads=1`: pass.
- `cargo llvm-cov --workspace --fail-under-lines 80 -- --test-threads=1`: `>= 80%` lines.
- Fresh-context independent review (`code-reviewer`): seluruh temuan terkonfirmasi ditutup.
- Laporan akhir: `docs/audit/PHASE-1B-FINAL-ACCEPTANCE.md`.
