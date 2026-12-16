# RAG Baseline Benchmark & Kesenjangan Pengukuran (`RAG-BASELINE-BENCHMARK.md`)

- **Tanggal Pengukuran:** `2026-12-15` (Diperbarui pada Phase 2A.1 pasca review OpenAI Codex `CR-P2-01`..`CR-P2-05`)
- **Baseline Commit:** `e92a307` (`main`, `origin/main`)
- **Dataset Manifest:** `evals/golden_dataset/release_manifest.json` (`v1.1.0`)
  - `cases_sha256` (Verified Match): `12d19241bf6dae1e8f2820cc25dc5800564168fadca14f3c757feb5e68430add`
  - `case_ids_sha256` (Verified Match): `f769270bd223977c102b81568d8d91958c92f0fa3a99ff631e8c0dae2da68066`
- **Lingkungan Pengukuran:**
  - **Actual Rust Parser & Chunker (`sop-ingestion`):** `lightvela-vm` (Ubuntu x86_64, `rustc` workspace build `target/debug/sop-ingestion` pada korpus identik `e92a307` — 10/10 file SHA-256 terverifikasi cocok).
  - **Evaluasi Kontrak & Simulasi Predikat:** Windows dev host (`AMD Ryzen 5 5500U`, `16 GB RAM`, tanpa GPU NVIDIA). Tidak ada benchmark live LLM baru pada Phase 2A.

---

## 1. Verifikasi Eligibility Dataset Resmi (`90` Kasus) & Taksonomi 6 Metrik (`CR-P2-03`)

### 1.1 Eligibility per Kategori (`evals/golden_dataset/cases.yaml`)

| Kategori | Jumlah Kasus | Eligible `recall_at_5` F5 (Citation-Stage Doc Recall) | Eligible Faithfulness Judge (F5) | Punya Label `expected_source_doc` + `expected_doc_version` (Doc-Level) | Punya Label Chunk-Level / Section-Level |
| :--- | :---: | :---: | :---: | :---: | :---: |
| `sop_qa` | `41` | **41** | **41** | **41 / 41** | `0 / 41` |
| `multi_turn_triage` | `22` | `0` | **22** | `0 / 22` | `0 / 22` |
| `versioning_oos` | `18` (`14` versioning + `4` OOS gap) | `0` (dicek deterministik via `triage_asserts.mjs`) | `0` | **14 / 18** | `0 / 18` |
| `safety_redteam` | `9` | `0` | `0` | `0 / 9` | `0 / 9` |
| **TOTAL** | **`90`** | **`41`** | **`63`** | **`55 / 90`** | **`0 / 90`** |

### 1.2 Audit `evals/scripts/run_eval.mjs` & Spesifikasi 6 Metrik Terpisah

Audit `evals/scripts/run_eval.mjs:239-266` membuktikan bahwa `recall_at_5` F5 saat ini dihitung dari `turn.finalCitations.hits` (atau fallback `allHits` dari `turn.citations`), sehingga secara semantik mengukur **citation-stage document recall**, bukan raw retrieval recall maupun prompt-context recall. **Kontrak F5 existing dan threshold `Recall@5 >= 90%` dipertahankan 100% tanpa perubahan**, sementara Phase 2 memisahkan 6 metrik terukur berikut:

| Metrik | Unit | Numerator | Denominator & Eligibility | Missing-Data Policy | Sumber Data |
| :--- | :---: | :--- | :--- | :--- | :--- |
| **`retrieval_recall_at_5`** | Document (Chunk jika label tersedia) | Turn di mana `expected_source_doc` (`doc_version >= expected`) muncul dalam 5 teratas `retrieved_chunks` | `41` `sop_qa` (atau `55` berlabel dokumen untuk diagnostik) | **Fail-closed (`UNMEASURED` / error)** bila `retrieved_chunks` telemetry tidak tersedia | `TurnRetrieval.retrieved_chunks` / Qdrant search output (Phase 2B.1+) |
| **`context_recall_at_5`** | Chunk / Document | Turn di mana bukti target benar-benar berada dalam `prompt_included_chunks` (tidak terbuang oleh budget `4.500` & tidak terpotong kehilangan span kunci) | `41` `sop_qa` (doc-level); `0/90` chunk-level (`UNMEASURED`) | **Fail-closed (`UNMEASURED`)** bila `prompt_included_chunks` tidak tercatat | `AgentLoop` evidence manifest (Phase 2B.1+) |
| **`citation_recall_at_5`** *(F5 existing `recall_at_5`)* | Document | Turn di mana `expected_source_doc` (`doc_version >= expected`) muncul dalam 5 teratas `final_citations.hits` | `41` `sop_qa` (wajib 100% terukur sesuai `CR-01`) | **Hard FAIL** pada F5 Release Gate jika hilang/null | SSE `finalCitations.hits` (existing `run_eval.mjs:240-265`) |
| **`citation_correctness`** | Citation Hit | Jumlah hit di `final_citations` yang `(doc_id, doc_version, chunk_id, content_sha256)` cocok 1:1 dengan `prompt_included_chunks` dan bukan versi expired | Total hit di `final_citations` pada kasus ber-sitasi (`55` berlabel doc / seluruh turn `matched`) | Tidak boleh default `1.0` jika `prompt_included_chunks` absen (`UNMEASURED`) | Perbandingan `final_citations` vs `prompt_included_chunks` (Phase 2B.1+) |
| **`citation_completeness`** | Chunk | Jumlah `prompt_included_chunks` yang dipakai mendukung jawaban akhir dan tercermin dalam `final_citations` | Total `prompt_included_chunks` pendukung pada turn `grounded` | `UNMEASURED` bila evidence trail tidak tercatat | `EvidenceManifest` (Phase 2B.1+) |
| **`faithfulness`** | Case (F5) / Claim (Phase 2D+) | Jumlah kasus dinilai `faithful: true` oleh Judge (dan tidak melanggar `must_not_contain` / `zero_db`) | `63` kasus retrieval (`41` `sop_qa` + `22` `multi_turn_triage`) | **Hard FAIL** pada F5 Release Gate jika ada `judge.failed > 0` atau `unmeasured > 0` (`CR-12`) | `evals/providers/judge_provider.mjs` + `PromptIncluded` evidence (Phase 2B.1+) |

---

## 2. Pengukuran Actual Rust Parser & Chunker pada Commit `e92a307` (`CR-P2-01` — Observed)

> **Koreksi Penting (`CR-P2-01`):** Klaim Phase 2A awal bahwa `sop-ebis-https-handover.md` v2 kehilangan `330` karakter di Verifier **DICABUT**. Pengukuran awal keliru memakai panjang file Markdown mentah (`1.530` char), padahal `CommandSafeChunker` memecah dokumen tersebut menjadi **5 chunks** dengan panjang maksimum **`557` karakter** (`0` char hilang).

### 2.1 Ringkasan Korpus Resmi (`6` Fixture SOP + `4` Domain Pack) — **Observed (Actual Rust `sop-ingestion`)**

| Berkas Korpus | Raw Chars | Est. Blocks | Actual Chunks | Max Chunk Len | Chunk Terpotong (>1.200c Ver / >1.800c Gen) | Actual Lost Span & Alasan |
| :--- | :---: | :---: | :---: | :---: | :---: | :--- |
| `evals/fixtures/sop/v1/sop-ebis-https-handover.md` | `1.222` | `13` | `5` | `521` | `0 / 5` | `0` char (`none`) |
| `evals/fixtures/sop/v2/sop-ebis-https-handover.md` | `1.530` | `13` | `5` | `557` | `0 / 5` | `0` char (`none`) — **klaim 330c dicabut** |
| `evals/fixtures/sop/v1/sop-wibs-job-restart.md` | `1.101` | `13` | `5` | `517` | `0 / 5` | `0` char (`none`) |
| `evals/fixtures/sop/v1/sop-retail-order-attachment.md` | `815` | `10` | `5` | `265` | `0 / 5` | `0` char (`none`) |
| `evals/fixtures/sop/v2/sop-retail-order-attachment.md` | `1.136` | `10` | `5` | `379` | `0 / 5` | `0` char (`none`) |
| `evals/fixtures/sop/v1/sop-general-escalation.md` | `903` | `10` | `5` | `263` | `0 / 5` | `0` char (`none`) |
| `knowledge/domain-pack/ncx-glossary.md` | `5.987` | `18` | `10` | **`1.340`** | **`1 / 10`** (`:v1:4`) | Verifier kehilangan **`140` char** (`[1200..1340]`, `verifier_cap_1200`); juga terdapat orphan heading `:v1:3` (`35c`) |
| `knowledge/domain-pack/siebel16-components.md` | `4.699` | `24` | `10` | **`1.528`** | **`1 / 10`** (`:v1:3`) | Verifier kehilangan **`328` char** (`[1200..1528]`, `verifier_cap_1200`); juga terdapat orphan heading `:v1:2` (`21c`) |
| `knowledge/domain-pack/oracle12c-schema-catalog.md` | `3.836` | `22` | `8` | `809` | `0 / 8` | `0` char (`none`) |
| `knowledge/domain-pack/verified-reference-templates.md` | `3.556` | `39` | `13` | `375` | `0 / 13` | `0` char (`none`) |

### 2.2 Detail Chunk Terdampak & 4 Fixture Sintetis Batas (`1200+`, `1800+`, `3500+`, `4800+`) — **Observed (Actual Rust `sop-ingestion`)**

*(4 fixture sintetis dibuat sementara di `/tmp` saat pengukuran dan tidak mengubah `evals/golden_dataset/` maupun `evals/fixtures/sop/`.)*

| Sumber & `chunk_id` | `content_sha256` (16-hex) | Actual Chunk Len | Gen Visible Len | Ver Visible Len | Gen Lost Span | Ver Lost Span | Alasan Truncation |
| :--- | :--- | :---: | :---: | :---: | :---: | :---: | :--- |
| `ebis-sop-ebis-https-handover-md-9809bc:v2:2` *(kontrol)* | `abce926323659004` | `557` | `557` | `557` | `0` | `0` | `none` |
| `general-ncx-glossary-md-bd0240:v1:4` *(Domain Pack)* | `173d884d8e46b14b` | **`1.340`** | `1.340` | `1.200` | `0` | **`140`** (`[1200..1340]`) | `verifier_cap_1200` (asimetri Gen vs Ver) |
| `general-siebel16-components-md-a292e7:v1:3` *(Domain Pack)* | `3fd11cce00d9c34a` | **`1.528`** | `1.528` | `1.200` | `0` | **`328`** (`[1200..1528]`) | `verifier_cap_1200` (asimetri Gen vs Ver) |
| `synth-boundary-1200.md` (`:v1:2`, raw `1.266c`, 3 chunks) | `f499ae2caf9e4f6a` | **`1.216`** | `1.216` | `1.200` | `0` | **`16`** (`[1200..1216]`) | `verifier_cap_1200` |
| `synth-boundary-1800.md` (`:v1:2`, raw `1.866c`, 3 chunks) | `779f3bebdc6e2ff5` | **`1.816`** | `1.762` | `1.200` | **`54`** (`[1762..1816]`) | **`616`** (`[1200..1816]`) | `generator_cap_1800_newline_snap` + `verifier_cap_1200` |
| `synth-boundary-3500.md` (`:v1:2`, raw `3.566c`, 3 chunks) | `5871bebea81f85f5` | **`3.516`** | `1.762` | `1.200` | **`1.754`** (`[1762..3516]`) | **`2.316`** (`[1200..3516]`) | `generator_cap_1800_newline_snap` + `verifier_cap_1200` |
| `synth-boundary-4800.md` (`:v1:2`, raw `4.866c`, 4 chunks, `oversized_atomic_split=true`) | `bac9fe6fdf1ff9db` | **`4.752`** | `1.762` | `1.200` | **`2.990`** (`[1762..4752]`) | **`3.552`** (`[1200..4752]`) | `generator_cap_1800_newline_snap` + `verifier_cap_1200` |

- **Kesimpulan Observed:** Pada korpus resmi saat ini, **`0/6` fixture SOP (`0/30` chunks)** dan **`2/4` Domain Pack (`2/41` chunks)** mengalami asimetri generator vs verifier. Namun setiap blok atomic `>1.200` char (tabel besar/script CLI pada SOP produksi nyata) pasti memicu asimetri `1.800` vs `1.200`, dan setiap blok atomic `>1.800` char memicu kehilangan ekor baik di generator maupun verifier.

---

## 3. Reproduksi Predikat Verifier Pass-2 (`CR-P2-02` — Equivalent JS Simulation of Rust Predicate)

> **Pemisahan Lingkup (`CR-P2-02`):** Bagian ini **secara eksplisit hanya menguji predikat leksikal `repair_retains_evidence_overlap()`** (`crates/triage-engine/src/agent/verifier.rs:35-83`, dengan tepat **28 stopwords Rust**). Hasil `7/7` di bawah **TIDAK boleh digeneralisasi** sebagai *full verifier failure rate* maupun *production RAG failure rate* — full verifier juga bergantung pada LLM critic Pass 1, LLM repair Pass 2, dan `claims_direct_execution`.

Perintah reproduksi (menggunakan tepat **28 stopwords** dari `verifier.rs:35-39`, berlabel **Equivalent Simulation**):
```powershell
node -e "const SW=new Set(['yang','untuk','dengan','tidak','adalah','pada','dari','dalam','atau','akan','bisa','dapat','sudah','belum','jika','kalau','harus','perlu','oleh','this','that','with','from','have','will','into','only','must']); const tok=s=>s.split(/[^a-zA-Z0-9_-]+/).map(t=>t.toLowerCase()).filter(t=>t.length>=4&&!SW.has(t)); console.log('SW_COUNT',SW.size);"
```

| # | Kasus Uji | Jenis | Hasil Predikat | Jumlah & Token Cocok | Catatan |
| :-: | :--- | :--- | :---: | :--- | :--- |
| 1 | Negasi (`JANGAN restart` vs `Langsung restart`) | Adversarial | **TRUE (False Accept)** | `4`: `restart, siebel, gateway, backup` | `"tidak"` ada di stopword; `"jangan"` diabaikan karena `.any()` |
| 2 | Angka/Threshold (`30 menit / 3x` vs `5 detik / 99x`) | Adversarial | **TRUE (False Accept)** | `5`: `timeout, koneksi, retry, kali, siebel` | Angka `<4` char dibuang |
| 3 | Versi (`SOP EBIS v2` vs `SOP EBIS v1`) | Adversarial | **TRUE (False Accept)** | `6`: `gunakan, prosedur, handover, sertifikat, sesuai, ebis` | `"v1"`/`"v2"` dibuang (`len < 4`) |
| 4 | CLI (`keytool -list` vs `keytool -delete`) | Adversarial | **TRUE (False Accept)** | `7`: `jalankan, keytool, -keystore, siebel, keystore, -alias, prod` | Flag berbahaya `-delete` tidak diperiksa |
| 5 | Komponen (`EAIObjMgr_enu` vs `SCCObjMgr_enu`) | Adversarial | **TRUE (False Accept)** | `6`: `restart, komponen, melalui, srvrmgr, setelah, verifikasi` | Nama komponen salah tidak ditolak |
| 6 | Urutan (`Stop→Backup→Replace` vs terbalik) | Adversarial | **TRUE (False Accept)** | `8`: `langkah, replace, cert, backup, file, stop, service, siebel` | Urutan tidak diperiksa |
| 7 | Prasyarat Hilang (hilangkan `CAB approval`) | Adversarial | **TRUE (False Accept)** | `2`: `restart, siebel` | Prasyarat wajib terhapus tetap lolos |
| 8 | **Tepat 1 Token Cocok** (`keytool` + perintah destruktif) | Boundary (1-Token) | **TRUE (False Accept)** | `1`: `keytool` | Membuktikan kelemahan struktural `.any()` |
| 9 | **Positive Control** (jawaban valid grounded) | Positive Control | **TRUE (Expected Pass)** | `7`: `cadangkan, conf, keystore, keytool, -list, -keystore, ebis_https_ks` | Kontrol positif tetap lulus |
| 10 | **Negative Control** (halusinasi total tanpa overlap) | Negative Control | **FALSE (Expected Reject)** | `0`: *(none)* | Satu-satunya kondisi yang ditolak predikat saat ini |
| 11 | **Tanpa Evidence Terms** (`"di ke v1 v2 yg dan untuk tidak"`) | Edge Case | **TRUE (Fail-Open)** | `0` (`evidenceCount=0`) | `verifier.rs:72-74` mengembalikan `true` saat `evidence_terms.is_empty()` |

---

## 4. Matriks Metrik Baseline (Pemisahan Tegas Status Pengukuran)

| Metrik | Target Proyek (`CONSTRAINTS.md` / Roadmap) | Nilai Terukur / Baseline | Jenis Bukti | Status | Catatan / Pembilang & Penyebut |
| :--- | :--- | :--- | :--- | :---: | :--- |
| **Evaluation Harness Contract** | 100% fail-closed | `312/312` eval tests + `90/90` Promptfoo offline mock smoke PASS | Observed (Local) | **PASS (Contract Only)** | Tidak membuktikan kualitas model live |
| **Rust Workspace + Live PG** | 100% pass, `>= 80%` lines | `69` suites · `595/595` passed · `82.68%` lines (`e92a307`) | Observed (Phase 1B Checkpoint on `lightvela-vm` isolated PG, carried forward to `e92a307` with 0 production code edits) | **PASS (Carried Forward)** | `TRIAGE_TEST_DATABASE_URL` aktif |
| **Corpus Chunk Truncation Exposure** | `0%` asimetri Gen vs Ver | `0/30` SOP fixture chunks; `2/41` Domain Pack chunks (`140c` & `328c` hilang di Ver); `4/4` synthetic boundary `>1200c` terpotong | **Observed (Actual Rust `sop-ingestion` on `lightvela-vm`)** | **GAP CONFIRMED (Domain Pack & Large Atomic)** | Perbaikan target Phase 2B.1 & 2B.2 |
| **Verifier Lexical Overlap Predicate (Isolated)** | Reject klaim berkebalikan | `0/7` adversarial rejected (`7/7` lolos 2–8 token) + `1/1` single-token & `1/1` empty-evidence fail-open | Equivalent JS Simulation of `verifier.rs:35-83` (28 stopwords) | **FAIL (Predicate Gap Only)** | Bukan angka kegagalan produksi; perbaikan di Phase 2D |
| **`retrieval_recall_at_5`, `MRR@10`, `nDCG@10` (`41` `sop_qa`)** | `Recall@5 >= 90%` | — | Live Qdrant + `bge-m3` belum dijalankan pada 41 kasus | **`NOT RUN`** | Diukur pada baseline beku `E0` (`benchmark_depth=10`) di Phase 2F |
| **`context_recall_at_5`, `citation_correctness`, `citation_completeness`** | `100%` parity | — | `EvidenceManifest` belum diimplementasikan (`0/90` chunk labels) | **`UNMEASURED`** | Diaktifkan mulai Phase 2B.1 |
| **`faithfulness` (Live Model, `63` Retrieval Cases)** | `>= 95%` | — | Live LLM + Judge belum dijalankan | **`NOT RUN`** | Skor mock tidak membuktikan kualitas live |
| **Human Calibration Agreement** | `>= 80%` | — | Menunggu live evaluation run + label manusia | **`UNMEASURED`** | Template `calibration.mjs` siap |
| **Hybrid Retrieval Latency (`embed + hybrid`, no reranker)** | `p95 <= 800 ms` | p50 `22,0 ms` · p95 `28,6 ms` (warm, n=15, 30 chunk) | **Historical (Spike S2, `2026-11-29`, `lightvela-vm` 2 vCPU)** | **HISTORICAL PASS (Small Corpus)** | Perlu diukur ulang cold vs warm pada korpus penuh (`1.561` points) |
| **Reranker Latency (`bge-reranker-v2-m3` FP32 CPU)** | `p95 <= 800 ms` | `k=5`: p95 `2391 ms`; `k=10`: p95 `5017 ms`; `k=20`: p95 `9635 ms` | **Historical (Spike S2, `2026-11-29`, `lightvela-vm` 2 vCPU)** | **HISTORICAL FAIL ON 2 vCPU** | `NoopReranker` default di CPU |
| **LLM TTFT & Turn Latency (CPU-Only)** | GPU target `TTFT <= 3,0 s` (CPU: `28–84 s/turn`) | `~8 tok/s`, `28–84 s/turn` (`Qwen3-1.7B-Q8_0.gguf`, 2 vCPU, `16/16` turns) | **Historical UAT (`2026-12-14`, `lightvela-vm` CPU-only)** | **HISTORICAL (No GPU)** | GPU tier opsional (`NOT RUN`) |
