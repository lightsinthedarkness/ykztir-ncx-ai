# Phase 2A.1 — Remediasi Review Independen OpenAI Codex (`PHASE-2A-CODEX-REMEDIATION.md`)

- **Tanggal:** `2026-12-15`
- **Baseline Commit:** `e92a307` (`main`, `origin/main` terverifikasi; zero production code edits)
- **Trigger:** OpenAI Codex Independent Review Phase 2A — Verdict: **CONDITIONAL APPROVAL** (5 temuan: `CR-P2-01` s.d. `CR-P2-05`)
- **Ruang Lingkup:** Validasi independen, eksekusi pengukuran Rust aktual (`sop-ingestion` pada `lightvela-vm`), pembaruan 6 deliverable Phase 2A, dan review fresh-context sebelum penyusunan Spec/Plan/Tasks Phase 2B.1.

---

## 1. Matriks Validasi Independen (`CR-P2-01` s.d. `CR-P2-05`)

| ID | Judul | Verdict Validasi | Bukti Kode & Root Cause | Status Koreksi |
| :--- | :--- | :---: | :--- | :---: |
| **`CR-P2-01`** | Truncation Measurement Validity | **CONFIRMED** | Pengukuran Phase 2A awal memakai panjang berkas Markdown mentah, bukan output `CommandSafeChunker` (`crates/sop-ingestion/src/chunker.rs:269-473`). Eksekusi `sop-ingestion` Rust aktual pada 6 fixture SOP & 4 Domain Pack membuktikan **0/6 fixture SOP** terpotong (EBIS v2 terpecah menjadi 5 chunk, maks `557` char — **klaim 330 char hilang dicabut**), sedangkan **2/4 Domain Pack** (`2/41` chunk: `ncx-glossary` chunk #4 `1.340c` & `siebel16-components` chunk #3 `1.528c`) benar-benar terpotong di Verifier (`140c` & `328c` hilang). | **CLOSED** |
| **`CR-P2-02`** | Verifier Reproduction Fidelity | **CONFIRMED** | `crates/triage-engine/src/agent/verifier.rs:35-39` memiliki tepat **28 stopwords**, sementara simulasi sebelumnya di `RAG-BASELINE-BENCHMARK.md:52` memakai 38 stopwords. Reproduksi ulang dengan tepat 28 stopwords Rust mengonfirmasi `7/7` pasangan adversarial tetap lolos (`2–8` token cocok), ditambah `EXACT-1-TOKEN`, `POS-CTRL`, `NEG-CTRL`, dan `EDGE NoEvidenceTerms` (fail-open). Dipisahkan tegas antara *lexical overlap predicate*, *full verifier behavior*, dan *end-to-end RAG quality*. | **CLOSED** |
| **`CR-P2-03`** | Retrieval, Context & Citation Metrics | **CONFIRMED** | `evals/scripts/run_eval.mjs:239-265` menghitung `recall_at_5` dari `turn.finalCitations.hits` (atau fallback `allHits` dari `turn.citations`). Ini adalah **citation-stage document recall**, bukan raw retrieval recall atau prompt-context recall. Kontrak F5 & threshold `>= 90%` dipertahankan 100%, sambil menambahkan spesifikasi 6 metrik terpisah (`retrieval_recall_at_5`, `context_recall_at_5`, `citation_recall_at_5`, `citation_correctness`, `citation_completeness`, `faithfulness`). | **CLOSED** |
| **`CR-P2-04`** | Controlled Ablation Design | **CONFIRMED** | `E4`, `E5`, dan `E6` pada `RAG-ABLATION-PLAN.md` awal menggabungkan 2–4 variabel dalam satu eksperimen, dan `MRR@10`/`nDCG@10` belum memisahkan `top_k=5` produksi dari `benchmark_depth=10`. Seluruh eksperimen dipecah menjadi 1 variabel per baris (`E4a–E4c`, `E5a–E5d`, `E6a–E6c`), baseline `E0` dibekukan pada `e92a307` dengan prosedur reproduksi eksplisit, dan holdout Phase 4 dilarang untuk tuning. | **CLOSED** |
| **`CR-P2-05`** | Retrieval Architecture Accuracy | **CONFIRMED** | `crates/sop-memory-rag/src/engine.rs:569-667` menghitung RRF **lokal di Rust** (`1.0 / (rrf_k + (rank + 1) as f32)`, default `rrf_k = 60.0` di `models.rs:53`), bukan Qdrant server-side `Fusion::Rrf`. `QueryLeg::StrictVector` kondisional (`if !strict.is_empty()` di `engine.rs:587`), sehingga query tanpa strict token hanya menjalankan **2 leg** (`Dense` + `BM25`). Seluruh dokumen kini membedakan: Parameter Aktif, Parameter Configurable, Proposal Eksperimen, dan Fitur Belum Digunakan. | **CLOSED** |

---

## 2. Koreksi Sebelum vs Sesudah (`Before / After`)

| Dokumen | Sebelum (Phase 2A Awal) | Sesudah (Phase 2A.1 Terkoreksi) |
| :--- | :--- | :--- |
| **`RAG-BASELINE-BENCHMARK.md`** | Mengukur panjang berkas Markdown mentah (`2/6` SOP >1200c, klaim EBIS v2 hilang `330` char); simulasi verifier memakai 38 stopwords; tidak ada taksonomi metrik 6 lapis. | Tabel **Observed (Actual Rust `sop-ingestion`)** untuk 6 SOP + 4 Domain Pack + 4 synthetic boundary fixtures (`1200+`/`1800+`/`3500+`/`4800+`) dengan `chunk_id`, `content_sha256`, `gen_visible_len`, `ver_visible_len`, `lost_span`; klaim EBIS v2 `330` char **dicabut**; simulasi verifier memakai tepat **28 stopwords Rust** + `EXACT-1-TOKEN`, `POS-CTRL`, `NEG-CTRL`, `NoEvidenceTerms` (diberi label eksplisit *Equivalent JS Simulation of Rust Predicate*); taksonomi 6 metrik terpisah (`CR-P2-03`). |
| **`RAG-CURRENT-ARCHITECTURE.md`** | Menyebut `Fusion::Rrf` & selalu `3-leg`; contoh EBIS v2 mengklaim 1–2 chunk dan `330` char hilang di verifier. | Diperbaiki: **RRF lokal Rust (`rrf_k=60.0`)** vs Qdrant server-side fusion (belum dipakai), **2–3 leg kondisional** (`StrictVector` hanya bila `!strict.is_empty()`), pemisahan 4 kategori parameter (Aktif / Configurable / Eksperimen / Belum Digunakan), contoh nyata diganti ke jejak terukur **EBIS v2 (`5` chunks, `0` hilang)** dan **Domain Pack `siebel16-components.md` chunk #3 (`1.528c` → `1.200c`, `328c` hilang)**. |
| **`RAG-ABLATION-PLAN.md`** | `E4`/`E5`/`E6` multi-variabel; tidak memisahkan `top_k=5` produksi dari `benchmark_depth=10`; prosedur freeze `E0` kurang eksplisit. | Dipecah menjadi 1-variabel murni: `E0` (frozen `e92a307`), `E1`, `E2`, `E3a`/`E3b`, `E4a`/`E4b`/`E4c`, `E5a`/`E5b`/`E5c`/`E5d`, `E6a`/`E6b`/`E6c`, `E7`, `E8`; pemisahan `top_k=5` produksi vs `benchmark_depth=10` untuk `MRR@10`/`nDCG@10`. |
| **`PHASE-2A-RAG-AUDIT.md`** | Mengutip `2/6` SOP terpotong dan `7/7` tanpa pemisahan cakupan predikat vs sistem end-to-end. | Diperbarui sesuai angka Rust aktual (`0/6` SOP, `2/4` Domain Pack `2/41` chunks, 4 synthetic boundaries) dan pemisahan 3 tingkat perilaku verifier (`CR-P2-02`) serta 6 metrik (`CR-P2-03`). |
| **`RAG-RESEARCH-REFERENCES.md`** | Menyebut Qdrant `Fusion::Rrf` seolah sama dengan implementasi existing. | Diperjelas bahwa implementasi existing memakai **Rust-side RRF** (`engine.rs:628`), sementara Qdrant server-side `Fusion::Rrf`/`Fusion::Dbsf` adalah **proposal eksperimen `E3b`**. |
| **`PHASE-2-IMPLEMENTATION-ROADMAP.md`** | Phase 2B digabung dalam satu fase besar. | Phase 2B dipecah berurutan menjadi **2B.1** (Evidence Identity & Traceability), **2B.2** (Shared Evidence Selection & Context Budget), dan **2B.3** (Ingestion & Document Parsing Quality). |

---

## 3. Perintah Reproduksi & Hasil Teramati vs Simulasi

### 3.1 Observed (Actual Rust `sop-ingestion` Execution pada `lightvela-vm`)
- **Verifikasi Paritas Korpus (10/10 SHA-256 identik antara Windows `e92a307` dan `lightvela-vm`):**
  ```powershell
  node -e "const fs=require('fs'),c=require('crypto'); for (const f of ['evals/fixtures/sop/v1/sop-ebis-https-handover.md','evals/fixtures/sop/v2/sop-ebis-https-handover.md','evals/fixtures/sop/v1/sop-wibs-job-restart.md','evals/fixtures/sop/v1/sop-retail-order-attachment.md','evals/fixtures/sop/v2/sop-retail-order-attachment.md','evals/fixtures/sop/v1/sop-general-escalation.md','knowledge/domain-pack/ncx-glossary.md','knowledge/domain-pack/siebel16-components.md','knowledge/domain-pack/oracle12c-schema-catalog.md','knowledge/domain-pack/verified-reference-templates.md']) { console.log(c.createHash('sha256').update(fs.readFileSync(f)).digest('hex').slice(0,12), f); }"
  ```
- **Build & Eksekusi Binary Rust `sop-ingestion` (`lightvela-vm`, read-only):**
  ```bash
  export PATH=$HOME/.cargo/bin:$PATH
  cd ~/ykztir-ncx-ai && CARGO_PROFILE_DEV_DEBUG=0 CARGO_INCREMENTAL=0 cargo build -p sop-ingestion --bin sop-ingestion
  # Dijalankan pada 6 fixture SOP + 4 Domain Pack + 4 synthetic boundary fixtures di /tmp (di luar repo)
  ```
- **Hasil Observed Ringkas:**
  - **6 Fixture SOP (`30` chunks total):** `0/30` chunks terpotong di generator (`1.800`) maupun verifier (`1.200`). EBIS v2 (`1.530` raw chars) menghasilkan **5 chunks**, maks **`557` chars** (`ebis-sop-ebis-https-handover-md-9809bc:v2:2`, `sha256: abce926323659004`).
  - **4 Domain Pack (`41` chunks total):** **`2/41` chunks** mengalami asimetri generator vs verifier:
    1. `general-ncx-glossary-md-bd0240:v1:4` (`1.340` chars, `sha256: 173d884d8e46b14b`) → Gen `1.340`, Ver `1.200` (**`140` chars hilang**).
    2. `general-siebel16-components-md-a292e7:v1:3` (`1.528` chars, `sha256: 3fd11cce00d9c34a`) → Gen `1.528`, Ver `1.200` (**`328` chars hilang**).
    - Selain itu teramati 2 *orphan heading-only chunks* (`F1-04`): `ncx-glossary:v1:3` (`35` chars) dan `siebel16-components:v1:2` (`21` chars).
  - **4 Synthetic Boundary Fixtures (`/tmp`, tanpa menyentuh golden dataset resmi):**
    - `1200+` (`1.216c` chunk) → Gen `1.216` (`0` hilang), Ver `1.200` (**`16c` hilang**).
    - `1800+` (`1.816c` chunk) → Gen `1.762` (**`54c` hilang**, newline-snap), Ver `1.200` (**`616c` hilang**).
    - `3500+` (`3.516c` chunk) → Gen `1.762` (**`1.754c` hilang**), Ver `1.200` (**`2.316c` hilang**).
    - `4800+` (`4.752c` + `63c` split) → chunk #2: Gen `1.762` (**`2.990c` hilang**), Ver `1.200` (**`3.552c` hilang**).

### 3.2 Simulated (Equivalent 1:1 JS Simulation of Rust `repair_retains_evidence_overlap`, `verifier.rs:35-83`)
- Menggunakan tepat **28 stopwords Rust** (`STOPWORDS_COUNT: 28`):
  - `7/7` pasangan adversarial lolos (`2–8` token cocok).
  - `EXACT-1-TOKEN` lolos dengan `1` token (`keytool`).
  - `POS-CTRL Valid` lolos (`7` token cocok).
  - `NEG-CTRL ZeroOverlap` ditolak (`false`, `0` token cocok).
  - `EDGE NoEvidenceTerms` (`evidence_terms.is_empty() == true`) **fail-open (`true`)** (`verifier.rs:72-74`).
- **Batas Klaim:** Hasil ini menguji **lexical overlap predicate** secara terisolasi, BUKAN full verifier behavior dan BUKAN tingkat kegagalan produksi.

---

## 4. Unresolved Blockers & Residual Risks

- **Unresolved Blockers (Tetap di Luar Cakupan Phase 2A):**
  - Live LLM evaluation (`Qwen3-1.7B` / GPU target) = **`NOT RUN`**.
  - Live Qdrant `bge-m3` baseline `E0` (`Recall@1/3/5/10`, `MRR@10`, `nDCG@10`) = **`NOT RUN`** (dijadwalkan di Phase 2F setelah 2B–2E siap atau pada freeze run `E0` terpisah).
  - Chunk-level relevance labels = **`0/90` (`UNMEASURED`)**.
  - Production Ready = **`NO`**.
- **Residual Risks:**
  - `parsed_block_count` pada tabel pengukuran dihitung melalui parser Markdown setara (`sop-ingestion` CLI saat ini tidak memancarkan `parsed_block_count` di `ingest_result.json`); angka chunk aktual (`chunk_id`, panjang, `content_sha256`, `has_code_or_cli`, `oversized_atomic_split`) adalah 100% **Observed** langsung dari `ingest_result.json` Rust.
  - 8 butir crash-recovery `P1B-C04` tetap dipertahankan sebagai mandatory acceptance criteria Phase 3.
