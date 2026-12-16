# Phase 2 Implementation Roadmap (`PHASE-2-IMPLEMENTATION-ROADMAP.md`)

- **Tanggal:** `2026-12-15` (Diperbarui pada Phase 2A.1: Phase 2B dipecah menjadi `2B.1`, `2B.2`, `2B.3`) · **Baseline Commit:** `e92a307`
- **Status:** **PLAN FOR OWNER & CODEX REVIEW (HOLD — Phase 2B belum dimulai)**
- **Aturan Disiplin:** Satu fitur aktif pada satu waktu (`feature_list.json`), alur wajib `Spec → Plan → Tasks → Approval → TDD RED → GREEN → REFACTOR → Fresh-Context Review → Verification` (`cargo fmt`, `clippy -D warnings`, `cargo test --workspace` dengan `TRIAGE_TEST_DATABASE_URL`, `zero_db_policy`, `llvm-cov >= 80%`, `evals`, `gitleaks`). **0 dependency baru**, **0 Oracle DB / SSH exec (`ADR-002`)**, **0 melemahkan `CONSTRAINTS.md`**.

---

## 1. Urutan Dependensi Sub-Fase (2B → 2C → 2D → 2E → 2F)

```mermaid
flowchart LR
    P2A["Phase 2A / 2A.1\nAudit & Baseline\n(Codex Review Gate)"] --> P2B1["Phase 2B.1\nEvidence Identity &\nTraceability"]
    P2B1 --> P2B2["Phase 2B.2\nShared Selection &\nContext Budget"]
    P2B2 --> P2B3["Phase 2B.3\nIngestion & Parsing\nQuality (F1-01..05)"]
    P2B2 --> P2C["Phase 2C\nRetrieval, Expansion &\nReranker Calibration\n(F2-01..05)"]
    P2B2 --> P2D["Phase 2D\nClaim-Level Grounding\n& Fail-Closed Verifier\n(P1-06, A2)"]
    P2C --> P2E["Phase 2E\nMemory, Topic Switch\n& Cross-Layer SSE Parity\n(P1-07, A3, P1-05/D1..D6)"]
    P2D --> P2E
    P2E --> P2F["Phase 2F\nControlled Ablations &\nFinal Phase 2 Benchmark\n(E0..E8)"]
    P2F -.-> P3["Phase 3 (HOLD)\nAutonomous Reliability\n(incl. P1B-C04 8 items)"]
```

---

## 2. Rincian Sub-Fase, Kriteria Penerimaan, Tes Regresi & Rollback

### Phase 2B.1 — Evidence Identity & Traceability (`P1-04` Identity Core — Spec/Plan/Tasks Ready for Review)
- **Dokumen Resmi:** [spec/SPEC-F2B1-evidence-identity-and-traceability.md](../../spec/SPEC-F2B1-evidence-identity-and-traceability.md), [tasks/plan-F2B1-evidence-identity-and-traceability.md](../../tasks/plan-F2B1-evidence-identity-and-traceability.md), [tasks/todo-F2B1-evidence-identity-and-traceability.md](../../tasks/todo-F2B1-evidence-identity-and-traceability.md).
- **Perubahan Inti:** Model identitas bukti kanonis di `sop-core` (`UnicodeScalarSpan`, `EvidenceStage`, `EvidenceExclusionReason`, `EvidenceRecord`, `TurnEvidenceTrail`) untuk melacak 6 tahap (`retrieved_chunks`, `selected_chunks`, `prompt_included_chunks`, `verifier_evidence`, `final_citations`, `judge_evidence`) dengan pemisahan `content_sha256` (original) vs `visible_sha256` (teks terlihat), satuan offset **Unicode scalar value (`char` index)**, backward compatibility penuh (Qdrant, PostgreSQL JSONB, SSE, React, Hermes, Promptfoo, Python UAT), dan zero raw sensitive evidence di log/telemetry.

### Phase 2B.2 — Shared Evidence Selection & Context Budget (`P1-04`, `A1`)
- **Perubahan Inti:** Single framed-slice source of truth antara generator dan verifier (`generator_visible_sha256 == verifier_visible_sha256`), penghapusan overshoot budget `4.500` char pada `frame_turn_input`, sinkronisasi `final_citations` dengan `prompt_included_chunks`, bounded scrubbed chunk excerpt untuk Hermes `PostgresTraceSource`, dan perbaikan `evals/providers/judge_provider.mjs` (`doc_version` di key dedupe `citationList`).
- **Rollback:** Terisolasi pada builder prompt/verifier/citations tanpa destructive migration.

### Phase 2B.3 — Ingestion & Document Parsing Quality (`F1-01`–`F1-05`)
- **Perubahan Inti:** Gate caption OCR/VLM `PendingReview`/`Rejected` agar tidak meloloskan placeholder kosong ke LLM (`F1-01`); graceful warning untuk PDF non-Flate/DCT (`F1-02`); token-aware split / tail preservation untuk blok atomic besar (`F1-03`); anti-orphan heading & post-atomic overlap (`F1-04`); perluasan `looks_like_code_or_cli`, nested DOCX table, XLSX blank row 0, dan perekaman `source_span` (`F1-05`).
- **Rollback:** Semua field baru bersifat `Option` (`serde(default)`); tidak memerlukan destructive migration atau re-index wajib (re-index memperkaya `source_span`).

### Phase 2C — Retrieval, Adjacent Expansion & Reranker Calibration (`F2-01`–`F2-05`)
- **Lingkup Kode:** `crates/sop-memory-rag/src/{store.rs, engine.rs, tokens.rs, reranker.rs, embedder.rs}`, `crates/triage-engine/src/{retrieval.rs, api/mod.rs}`.
- **Perubahan Inti:**
  1. Tambahkan `chunk_index` (`Integer`) ke `REQUIRED_PAYLOAD_INDEXES` Qdrant dan aktifkan `expand_adjacent_chunks` terkonfigurasi pada jalur `RetrievalService::for_turn` (`F2-01`).
  2. Terapkan `normalize_id_stem` + `within_edit_distance_one` di `has_sufficient_bm25_lexical_coverage` (`F2-02`) tanpa melonggarkan OOD rejection.
  3. Perluas normalisasi `strict_tokens` (`ORA 01017` → `ora-01017`, `TNS-*`, `OSB-*`) & tangani token versi `v1`/`v2` pada lexical coverage (`F2-03`).
  4. Kalibrasi skor `LocalOnnxReranker` (`sigmoid_logit` terdokumentasi + preservasi tie-breaking lifecycle intent, `F2-04`) dan normalisasi whitespace ringan pada Moka cache key + env override (`F2-05`).
- **Kriteria Penerimaan:** Seluruh tes OOD Indonesia tetap `0%` false admission; morfologi Indonesia & 1-char typo lulus BM25 admission; `expand_adjacent_chunks` memulihkan langkah `chunk_index ± 1`; latensi hybrid p95 tetap `<= 800 ms`.
- **Tes Regresi TDD:** Unit & integration tests untuk `F2-01`–`F2-05` + kalibrasi OOD Indonesia.
- **Rollback:** Feature flag env (`TRIAGE_EXPAND_ADJACENT_CHUNKS=false`, `NoopReranker` default) memungkinkan fallback instan ke perilaku `e92a307`.

### Phase 2D — Verifikasi Klaim & Fail-Closed Grounding (`P1-06`, `A2`)
- **Lingkup Kode:** `crates/triage-engine/src/agent/verifier.rs`, `crates/triage-engine/tests/verifier_test.rs`.
- **Perubahan Inti:**
  1. Ganti `repair_retains_evidence_overlap` 1-token dengan **deterministic claim-level checks** efisien di Rust: (a) deteksi inversi negasi (`jangan`/`tidak boleh`/`dilarang` vs instruksi afirmatif), (b) pencocokan angka/threshold/unit, (c) pencocokan versi dokumen (`v1`/`v2`) terhadap sitasi aktif, (d) subset/verbatim check blok perintah CLI/SQL terhadap chunk prompt, (e) pencocokan identitas komponen/file (`EAIObjMgr` vs `SCCObjMgr`), (f) urutan langkah bernomor & prasyarat eksplisit.
  2. Perluas `claims_direct_execution` melampaui 22 substring kaku (pola parafrase aktif/pasif Indonesia & Inggris).
  3. Hilangkan silent fail-open ketika Pass 1 sudah memvonis `grounded: false` lalu Pass 2 gagal/timeout (kembalikan fallback advisory aman + `GROUNDING_UNVERIFIED` / `REPLY_SANITIZED`, bukan draft ungrounded mentah), dan hapus pemotongan diam-diam `draft_reply > 2.400` char sebelum verifikasi.
- **Kriteria Penerimaan:** **`0/7` (0%) false-accept** pada seluruh 7 kelompok klaim adversarial (negasi, angka, versi, CLI/SQL, komponen, urutan, prasyarat hilang); `>= 98%` positive control pass pada jawaban grounded valid; zero-DB parafrase tertolak 100%.
- **Tes Regresi TDD:** Suite adversarial 7 kelompok klaim (pasangan benar & salah hampir identik) + Pass-2 failure fail-closed test.
- **Rollback:** Terisolasi penuh di `verifier.rs` (0 perubahan DB/schema); mudah di-revert bila muncul false-positive tak terduga.

### Phase 2E — Memori, Perpindahan Topik & Cross-Layer SSE Parity (`P1-07`, `A3`, `P1-05` / `D1`–`D6`)
- **Lingkup Kode:** `crates/triage-engine/src/{api/handlers/sessions.rs, agent/compaction.rs, memory/service.rs, memory/repo_postgres.rs}`, `web/src/lib/api/sse.ts`, `evals/providers/triage_sse_provider.mjs`, `infra/scripts/uat-live-eval.py`.
- **Perubahan Inti:**
  1. **Topic Switch (`A → B → A`) & Same-SOP Section Switch:** Deteksi perpindahan topik memakai `(doc_id, primary_chunk_id/section_heading)`, reset/scope `SessionDigest` dan `slots.component` saat topik berganti, dan cegah `sync_incident_summary` mencampur slot Topik A dengan sitasi Topik B.
  2. **Retrieval Failure Safety:** Pada `CONFIRM` & `VERDICT` follow-up, kegagalan retrieval (`Err`) wajib membersihkan sitasi lama dan mengembalikan error/notice terstruktur (bukan membocorkan sitasi Turn 1 atau menjalankan LLM tanpa verifier).
  3. **Mid-Session SOP Revision (`v1 → v2`):** Verifikasi status aktif dokumen sebelum `CONFIRM → VERDICT` / `handover` dan cegah `sync_incident_summary` menulis edge aktif `v1` dengan `valid_at > v2.valid_from`; invalidasi edge `no_sop_match` saat SOP baru masuk untuk error code terkait.
  4. **Cross-Layer SSE Parity:** Perbaiki `infra/scripts/uat-live-eval.py` (`D1`–`D4`: `REPLY_SANITIZED`, `done.partial`, missing `done`, JSON parse error, last-write-wins `final_citations`, `GROUNDING_UNVERIFIED`, `suggestions`), perbaiki React EOF multi-frame flush (`D5`), dan tambahkan DB-vs-SSE `triage_messages.content` parity check (`D6`).
- **Kriteria Penerimaan:** Lulus uji `A → B → A`, dua topik dalam 1 SOP, retrieval outage pada follow-up, SOP `v1 → v2` saat sesi aktif, serta 100% paritas jawaban akhir antara Rust SSE, PostgreSQL, React, Node, dan Python UAT.
- **Tes Regresi TDD:** Integration tests di `session_api_test.rs` / `memory_service_test.rs`, Vitest `sse.test.ts`, Node `provider.test.mjs`, dan Python `test_uat_live_eval.py`.
- **Rollback:** Tidak memerlukan destructive DB migration; perubahan logic terisolasi per modul.

### Phase 2F — Eksperimen Ablasi & Final Benchmark Phase 2
- Jalankan eksperimen `E0`–`E8` sesuai [RAG-ABLATION-PLAN.md](RAG-ABLATION-PLAN.md) pada lingkungan yang disetujui Owner, dokumentasikan hasil sebelum vs sesudah di `docs/audit/RAG-QUALITY-BENCHMARK.md`, dan verifikasi seluruh quality gates sebelum masuk Phase 3 (yang mencakup 8 butir backlog `P1B-C04` dari [PHASE-1B-FINAL-ACCEPTANCE.md](PHASE-1B-FINAL-ACCEPTANCE.md) §13.7).
