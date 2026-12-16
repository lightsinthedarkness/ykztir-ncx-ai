# Referensi Riset Primer RAG (`RAG-RESEARCH-REFERENCES.md`)

- **Tanggal Verifikasi:** `2026-12-15`
- **Prinsip (`ADR-003` & `CONSTRAINTS.md`):** 100% Pure Rust backend, on-prem/offline-first, tidak menambah dependency/framework baru hanya karena populer. Setiap rekomendasi upgrade menyertakan kompatibilitas Rust/offline, biaya resource, manfaat, dan alternatif.

---

## 1. Dokumentasi Primer Stack & Tooling

| Sumber | URL Resmi | Versi / Konteks | Lisensi | Kompatibilitas Rust & Offline | Relevansi & Rekomendasi untuk `ykztir-ncx-ai` |
| :--- | :--- | :--- | :---: | :--- | :--- |
| **Qdrant Documentation** (Universal Query API, Hybrid RRF/DBSF, Native BM25) | https://qdrant.tech/documentation/ | Qdrant `1.20.2` / `qdrant-client 1.20.0` (sudah terpasang) | Apache-2.0 | **100% Native Rust gRPC, Air-Gapped** | Mendukung `Prefetch` + server-side `Fusion::Rrf` & `Fusion::Dbsf` serta native payload `TextIndexParams` BM25 + payload index `Integer` (`chunk_index`). **Catatan Arsitektur (`CR-P2-05`):** Implementasi existing `engine.rs:619-667` menghitung RRF **lokal di Rust** (`rrf_k=60.0`), BUKAN Qdrant server-side fusion. **Rekomendasi:** Uji ablasinya (`E3a` Rust weighted RRF vs `E3b` Qdrant server-side `DBSF`) & tambahkan index `chunk_index` (`E5a`) tanpa dependency baru. |
| **`fastembed-rs`** (`Anush008/fastembed-rs`) | https://github.com/Anush008/fastembed-rs | `fastembed 7.8.0` (sudah terpasang) | Apache-2.0 | **100% Native Rust ONNX, Offline via `try_new_from_path`** | Mendukung dense, sparse (lexical weights), dan multi-vector (ColBERT) BGE-M3 dalam satu forward pass ONNX. Saat ini `embedder.rs` membuang output sparse & ColBERT pada `Joint3Output`. **Rekomendasi:** Evaluasi aktivasi sparse lexical weights BGE-M3 atau tetap pakai Qdrant BM25 + `normalize_id_stem` (lebih ringan di CPU 2 vCPU). |
| **Rig** (`0xPlaygrounds/rig`) | https://github.com/0xPlaygrounds/rig | `rig-core 0.47.1` (sudah terpasang) | MIT | **100% Native Rust, Offline** | Menyediakan abstraksi agent/retriever/tool-calling yang sudah dipakai di `triage-engine`. Tidak perlu menambah `rig-qdrant` (`AGENTS.md`); `SopRetriever` tetap dibungkus langsung agar kontrol budget, framing, dan evidence tracking tetap eksplisit. |
| **FlagEmbedding** (`FlagOpen/FlagEmbedding` — BGE-M3 & BGE-Reranker-v2-m3) | https://github.com/FlagOpen/FlagEmbedding | `BAAI/bge-m3` INT8 & `bge-reranker-v2-m3` (sudah pre-staged) | MIT | **Offline ONNX (CPU/GPU)** | BGE-M3 mendukung konteks hingga 8192 token (multilingual ID/EN), tetapi Spike S2b membuktikan `max_length=2048` butuh 4.44s di 2 vCPU vs 1.53s pada `max_length=1024`. `bge-reranker-v2-m3` FP32 butuh 2.39s (`k=5`) di 2 vCPU CPU; layak aktif hanya dengan model terkuantisasi INT8 atau server ≥8 vCPU / GPU. |
| **Ragas** (`explodinggradients/ragas`) | https://docs.ragas.io/ | Ragas `0.4.x` (referensi metodologi) | Apache-2.0 | **Python dev/eval only** (BUKAN runtime Rust) | **Prinsip yang diadopsi ke Rust/Node:** Dekomposisi **Faithfulness** menjadi *claim extraction → per-claim entailment/support verification* (alih-alih 1-token overlap), serta pemisahan **Context Precision** (ranking relevansi potongan) dan **Context Recall** (cakupan ground-truth dalam konteks). Tidak perlu mengimpor library Python Ragas ke runtime. |
| **Promptfoo** (`promptfoo/promptfoo`) | https://www.promptfoo.dev/docs/ | `promptfoo 0.126.0` (sudah terpasang di `evals/`) | MIT | **Node.js dev/CI only** (`CONSTRAINTS.md` §5) | Sudah terintegrasi fail-closed pada Phase 1A (`312/312` tests + offline 90/90 smoke). **Rekomendasi:** Pertahankan sebagai harness evaluasi kontrak & perluas laporan metrik RAG (MRR@10, nDCG@10, Context Precision/Recall, Claim Support) pada Phase 2F. |

---

## 2. Paper Ilmiah & Benchmark IR/RAG yang Relevan

| Paper / Benchmark | Referensi Primer | Temuan Kunci | Implikasi Langsung pada `ykztir-ncx-ai` |
| :--- | :--- | :--- | :--- |
| **BEIR** (Thakur et al., 2021) | NeurIPS 2021 Datasets & Benchmarks (`https://huggingface.co/BeIR`) | Retrieval dense zero-shot sering kalah dari BM25 pada istilah teknis langka, kode error, dan entitas domain-spesifik; hybrid dense + lexical unggul konsisten out-of-domain. | Memvalidasi arsitektur 2–3 leg (`Dense + BM25 + conditional StrictVector`), sekaligus menyoroti kelemahan `F2-02`/`F2-03` (morfologi Indonesia, typo 1 char, dan variasi format kode error `ORA 01017`/`TNS-*`). |
| **MTEB** (Muennighoff et al., 2023) | EACL 2023 (`https://huggingface.co/spaces/mteb/leaderboard`) | Mengukur embedding pada retrieval, reranking, clustering, STS; menunjukkan pentingnya evaluasi per-tugas & multilingual (ID/EN). | `bge-m3` tetap pilihan tepat untuk korpus campuran ID–EN; kualitas retrieval harus diukur dengan `Recall@K`, `MRR@10`, dan `nDCG@10`, bukan hanya `hit@1` pada korpus 30 chunk mudah. |
| **ColBERTv2** (Santhanam et al., 2022) | NAACL 2022 (`https://arxiv.org/abs/2112.01488`) | *Late interaction* token-level (`MaxSim`) dengan kompresi residual memberikan akurasi tinggi untuk kecocokan frasa/parameter teknis dibanding single-vector pooling. | **Penilaian Biaya/Manfaat:** Multi-vector ColBERT pada CPU 2 vCPU menambah jejak memori & latensi Qdrant secara signifikan. **Alternatif lebih hemat di CPU:** pertahankan single-vector `bge-m3` INT8 + perbaiki BM25 (`normalize_id_stem` + typo) + `strict_tokens` + adjacent expansion; pertimbangkan ColBERT/reranker INT8 hanya pada profil ≥8 vCPU atau GPU. |
| **Lost in the Middle** (Liu et al., 2024) | TACL 2024 (`https://arxiv.org/abs/2307.03172`) | LLM memiliki kurva performa berbentuk U: akurasi paling tinggi di awal (*primacy*) dan akhir (*recency*) konteks, turun tajam untuk informasi di tengah konteks panjang. | Memperkuat temuan `P1-04`/`A1`: jangan memotong ekor prasyarat chunk secara diam-diam, batasi noise chunk yang tidak relevan, dan tempatkan chunk ber-skor tertinggi di posisi awal (atau ujung) prompt dalam anggaran terkalibrasi tanpa overshoot. |
| **Corrective RAG / CRAG** (Yan et al., 2024) | arXiv:2401.15884 (`https://arxiv.org/abs/2401.15884`) | Evaluator retrieval ringan mengklasifikasikan hasil menjadi *Correct / Ambiguous / Incorrect* sebelum generasi, dan melakukan *decompose-then-recompose* untuk membuang noise. | Di lingkungan air-gapped MO NCX (tanpa web fallback!), prinsip CRAG diterjemahkan menjadi: (1) admission gate berbasis bukti yang akurat (`Correct` → generate, `Ambiguous` → minta klarifikasi/slot, `Incorrect` → `NO SOP MATCH`), dan (2) **deterministic claim-level verification + fail-closed** ketika bukti tidak mendukung klaim (bukan fail-open). |

---

## 3. Catatan Akses Sumber

- Seluruh 11 sumber primer di atas berhasil diverifikasi melalui pencarian dokumentasi resmi dan referensi arXiv/GitHub pada `2026-12-15` tanpa mengirim data internal proyek. Tidak ada sumber yang tidak dapat diakses.
- **Keputusan Dependency:** **0 dependency crate/package baru** diusulkan untuk Phase 2B–2F; seluruh remediasi dapat dibangun di atas stack Rust existing (`qdrant-client 1.20.0`, `fastembed 7.8.0`, `rig-core 0.47.1`, `sqlx`, `moka`, `regex`, `sha2`).
