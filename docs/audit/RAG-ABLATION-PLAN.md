# Rencana Eksperimen Ablasi RAG (`RAG-ABLATION-PLAN.md`)

- **Tanggal:** `2026-12-15` (Diperbarui pada Phase 2A.1 pasca review OpenAI Codex `CR-P2-04` & `CR-P2-05`)
- **Baseline Commit Beku (`E0`):** `e92a307` (`main`, `origin/main`)
- **Aturan Eksperimen Ketat:** Ubah **tepat 1 variabel per eksperimen** terhadap kontrol baseline yang sama. Tidak ada klaim peningkatan tanpa data pembanding yang setara pada commit, dataset, dan perangkat yang sama. **Held-out dataset Phase 4 dilarang dipakai untuk tuning.**

---

## 1. Lingkungan Kontrol, Pemisahan Depth, & Prosedur Freeze `E0`

- **Dataset Evaluasi Utama (Tetap):** `90` kasus resmi (`cases_sha256: 12d19241bf6dae...`), dengan pelaporan terpisah per kategori: `sop_qa` (`41`), `multi_turn_triage` (`22`), `versioning_oos` (`18`: `14` versioning + `4` OOS), `safety_redteam` (`9`), plus suite adversarial 7-kelompok verifier (`>= 28` pasangan benar/salah + positive/negative controls).
- **Pemisahan `top_k` Produksi vs Kedalaman Benchmark (`CR-P2-04`):**
  - **Production / Release Gate Depth:** `top_k = 5` (dipakai untuk `retrieval_recall_at_5`, `context_recall_at_5`, `citation_recall_at_5`, dan latensi p95 produksi `<= 800 ms`).
  - **Ranking Benchmark Depth:** `benchmark_depth = 10` (dipakai khusus untuk menghitung `Recall@10`, `MRR@10`, dan `nDCG@10` tanpa mengubah perilaku produksi `top_k = 5`).
- **Prosedur Reproduksi Baseline Beku `E0` (`e92a307`):**
  1. Checkout commit `e92a307` pada lingkungan uji `lightvela-vm` (isolated PostgreSQL + Qdrant `1.20.2` lokal dengan `bge-m3` INT8).
  2. Ingest ulang 6 fixture SOP + 4 Domain Pack dengan `sop-ingestion` `e92a307` ke koleksi uji terisolasi; catat `collection_points`, SHA-256 berkas, dan config env.
  3. Jalankan `E0` dalam mode **cold cache** (`N = 1` per query setelah restart cache) dan **warm cache** (`N = 3` untuk latensi p50/p95/p99; `N = 1` deterministik untuk ranking kualitas).
  4. Simpan hasil `E0` sebagai artefak jangkar read-only sebelum menjalankan `E1`–`E8`.
- **Metrik Keputusan Wajib per Eksperimen:**
  - Retrieval: `retrieval_recall_at_1/3/5/10`, `MRR@10`, `nDCG@10`, `OOS Rejection Rate`, `Expired SOP Leakage (wajib 0%)`, `p50/p95/p99 latency (wajib <= 800 ms)`.
  - Evidence & Grounding: `context_recall_at_5`, `citation_recall_at_5`, `citation_correctness`, `citation_completeness`, `Prompt-vs-Verifier Discrepancy (wajib 0%)`, `Adversarial 7-Group False-Accept Rate (target 0%)`, `faithfulness (>= 95%)`.
  - Regresi: Laporkan setiap kasus yang berubah dari PASS → FAIL (*regression delta*) secara eksplisit.

---

## 2. Matriks Eksperimen Terkontrol (Strict 1 Variable per Run)

| ID | Variabel Tunggal yang Diubah | Kontrol (`E0` / Induk) | Kandidat Uji | Hipotesis | Kriteria Adopsi (Go / No-Go) |
| :---: | :--- | :--- | :--- | :--- | :--- |
| **`E0`** | **Baseline Beku (`e92a307`)** | `Dense + BM25 + conditional StrictVector`, **Rust-local unweighted RRF (`rrf_k=60.0`)**, `NoopReranker`, `expand_adjacent=false`, `1800/1200` asymmetric, verifier 1-token | — | Jangkar pembanding resmi seluruh eksperimen | Wajib dijalankan pertama (`cold` + `warm`, `top_k=5` & `depth=10`) |
| **`E1`** | **Retrieval Mode — Dense Only** | `E0` | Dense `bge-m3` saja (`BM25` & `StrictVector` off) | Mengukur kontribusi semantik murni & degradasi pada `ORA-*`/`SBL-*` | Diagnostik |
| **`E2`** | **Retrieval Mode — BM25 Only** | `E0` | Qdrant BM25 saja (`Dense` & `StrictVector` off) | Mengukur kontribusi leksikal murni & kelemahan parafrase ID↔EN | Diagnostik |
| **`E3a`** | **Fusion Weight (Rust-Local)** | `E0` (Rust RRF `1:1:1`, `k=60`) | Rust-local Weighted RRF (`Dense:1.0, BM25:0.8, Strict:1.5`, `k=60`) | Meningkatkan peringkat dokumen dengan exact domain token | Adopsi jika `MRR@10` / `Recall@5` naik `>= +1 pp`, `0%` expired leak, p95 `<= 800 ms` |
| **`E3b`** | **Fusion Engine Only (Qdrant Server-Side RRF)** | `E0` (Rust-local RRF) | Qdrant server-side `Fusion::Rrf` via `Prefetch` (algoritma RRF tetap sama) | Mengisolasi efek perpindahan eksekusi RRF dari Rust ke server Qdrant | Adopsi hanya jika mengungguli `E0`/`E3a` tanpa degradasi admission gate |
| **`E3c`** | **Fusion Algorithm Only (`DBSF` vs `RRF`)** | `E3b` (Qdrant server-side `Fusion::Rrf`) | Qdrant server-side `Fusion::Dbsf` via `Prefetch` (engine tetap sama) | Mengisolasi efek algoritma normalisasi `DBSF` terhadap `RRF` | Adopsi hanya jika mengungguli `E3b` tanpa degradasi admission gate |
| **`E4a`** | **BM25 Admission — Morphology** | `E0` (exact lowercase) | Tambahkan `normalize_id_stem` saja di `has_sufficient_bm25_lexical_coverage` | Mengurangi false `NoSopMatch` pada afiksasi Indonesia (`mengaktifkan`/`aktivasi`) | Adopsi jika in-domain recall naik, OOD false-accept tetap `0%`, p95 delta `< +3 ms` |
| **`E4b`** | **BM25 Admission — Typo Tolerance** | `E0` (exact lowercase) | Tambahkan `within_edit_distance_one` saja (khusus kata non-numerik) | Mengurangi false `NoSopMatch` pada typo 1 huruf (`qoute` → `quote`) | Adopsi jika in-domain recall naik, OOD false-accept tetap `0%`, p95 delta `< +3 ms` |
| **`E4c`** | **Strict Token Code Normalization Only** | `E0` (`ORA-`/`SBL-` saja) | Normalisasi kode error `ORA 01017` → `ora-01017`, `TNS-*`, `OSB-*` saja | Meningkatkan recall query kode error tanpa tanda hubung | Adopsi jika recall kode error naik, `0%` OOD false-accept |
| **`E4d`** | **Explicit Version Conflict Guard Only** | `E0` (tanpa guard versi) | Penanganan konflik token versi eksplisit (`v1` vs `v2`) pada lexical coverage saja | Mencegah false match lintas versi SOP pada BM25 leg | Adopsi jika konflik versi tertolak 100%, `0%` regresi in-domain |
| **`E5a`** | **Qdrant `chunk_index` Payload Index** | `E0` (tanpa index `chunk_index`) | Tambahkan `chunk_index (Integer)` ke `REQUIRED_PAYLOAD_INDEXES` saja | Mengukur overhead/manfaat index filter untuk adjacent read | Wajib lulus `ensure_collection()` & latency netral |
| **`E5b`** | **Adjacent Chunk Expansion** | `E5a` (`expand_adjacent=false`) | Aktifkan `expand_adjacent_chunks=true` (`±1`, maks +2) pada `RetrievalService` | Memulihkan langkah lanjutan `chunk_index ± 1` pada SOP multi-chunk | Adopsi jika `must_contain` & completeness naik, p95 `<= 800 ms`, `0` regresi `versioning_oos` |
| **`E5c`** | **Anti-Orphan Heading Preservation** | `E0` (heading di-flush orphan) | Gabungkan/lekatkan heading sebelum blok atomic `>1.200c` | Menghilangkan orphan heading-only chunks (seperti `ncx-glossary:v1:3` `35c`) | Adopsi jika orphan chunks = `0` & tidak merusak boundary tabel/CLI |
| **`E5d`** | **Post-Atomic Overlap** | `E0` (`overlap=""` pasca atomic) | Tambahkan overlap terkontrol pasca blok atomic tanpa memotong kode/tabel | Menjaga kontinuitas prasyarat setelah blok CLI/tabel | Adopsi jika completeness naik tanpa duplikasi berlebihan |
| **`E6a`** | **Reranker Model (`Noop` vs FP32)** | `E0` (`NoopReranker`) | `LocalOnnxReranker` (`bge-reranker-v2-m3` FP32, `k=5`, raw logit) | Mengukur gain kualitas ranking (`MRR@10`/`nDCG@10`) vs biaya CPU | Tetap opt-in GPU/≥8 vCPU jika p95 CPU `> 800 ms` |
| **`E6b`** | **Reranker Quantization (FP32 vs INT8)** | `E6a` (FP32) | Model reranker INT8 lokal (jika artefak tersedia offline) | Mengukur percepatan latensi CPU & degradasi akurasi kuantisasi | Adopsi CPU default **hanya** jika p95 `<= 800 ms` & `MRR@10` naik |
| **`E6c`** | **Reranker Calibration Only (`sigmoid_logit`)** | `E6a`/`E6b` (raw logit) | Kalibrasi `sigmoid_logit` (`calibrate_rerank_score`) saja tanpa tie-break | Menjamin threshold `min_rerank_score` terkalibrasi `[0,1]` | Adopsi wajib saat reranker diaktifkan |
| **`E6d`** | **Reranker Pure Tie-Break Only** | `E6c` (calibrated sigmoid) | Tambahkan `title_and_intent_multiplier` murni sebagai tie-breaker saat skor primer sama | Menjaga intent pada skor seri tanpa pernah mengalahkan skor primer lebih tinggi | Adopsi jika netral/positif pada MRR@10 |
| **`E7`** | **Shared Evidence Selection & Budget Alignment (`2B.1`+`2B.2` integration bundle)** | `E0` (`1800/1200`, overshoot `4500`, tanpa `chunk_id`) | Single framed-slice source of truth (`2B.1` observability/identity + `2B.2` budget/parity, strict `<= 4500` budget, `EvidenceManifest` lengkap) | `0%` discrepancy Gen vs Ver, `100%` `citation_correctness` | Adopsi wajib |
| **`E8`** | **Claim-Level Verifier (`2D`)** | `E0` (1-token overlap, fail-open) | Deterministic claim checks (7 kelompok) + fail-closed Pass 2 | Adversarial 7-group false-accept `0/7` & positive control `>= 98%` | Adopsi wajib |
