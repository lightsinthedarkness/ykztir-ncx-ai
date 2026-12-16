# Arsitektur RAG Aktual & Jejak Bukti (`RAG-CURRENT-ARCHITECTURE.md`)

- **Tanggal:** `2026-12-15` (Diperbarui pada Phase 2A.1 pasca review OpenAI Codex `CR-P2-01` & `CR-P2-05`)
- **Baseline Commit:** `e92a307`
- **Status:** **Observed** dari kode aktual di `crates/sop-ingestion`, `crates/sop-memory-rag`, `crates/triage-engine`, `crates/hermes-eval`, `evals/`, dan `web/src/`.

---

## 1. Diagram Aliran RAG Aktual End-to-End

```mermaid
flowchart TD
    A["SOP Source (.docx/.pptx/.xlsx/.pdf/.md/.sh/.sql)"] --> B["sop-ingestion Parser + OcrFallbackCaptioner (ocrs/rten <=2000c)"]
    B --> C["CommandSafeChunker (max=1200c, overlap=150c, max_atomic=4800c)"]
    C -->|"SopChunk: chunk_id, doc_id, doc_version, content_sha256 (NO char_span)"| D["QdrantSopStore::upsert_ingest_result"]
    D -->|"bge-m3 INT8 max_length=1024 tok; PendingReview OCR indexed!"| E[("Qdrant 1.20.2\nDense 1024 + BM25 + strict_tokens")]

    U["User Turn (POST /sessions/:id/messages)"] --> S["sessions.rs: Slot Router (INTERVIEW / CONFIRM / VERDICT)"]
    S -->|"top_k=5, is_active=true, seg+[GENERAL]"| R["HybridRetriever::search\n2-3 Leg query_batch: Dense + BM25 + conditional StrictVector"]
    E --> R
    R -->|"Rust-local RRF (rrf_k=60.0) + Admission Gate + Optional Reranker (Noop default)"| RET["RetrievalService::for_turn\nPromptChunk <=4800c (+Approved OCR only)"]
    RET -->|"Early SSE event: citations (ALL retrieved hits, NO chunk_id)"| SSE1["SSE Stream -> React / Node / Python"]
    RET -->|"PromptChunk[]"| AL["AgentLoop::frame_turn_input\n<=1800c/chunk, budget 4500c (incl. XML, overshoot bug)"]
    AL -->|"Chunks 4-5 silently dropped if >4500c"| COMP["ContextCompactor (8192 tok * 0.75)"]
    COMP --> LLM["Local LLM (llama-server Qwen3-1.7B CPU)"]
    LLM --> VER["LlmGroundingVerifier\nPass 1 Critic (<=1200c/chunk, draft <=2400c)\nPass 2 Repair (1-token overlap >=4 chars, 28 stopwords)"]
    VER -->|"sanitize + scrub + zero_db_guard"| DB[("PostgreSQL 16\ntriage_messages + citations JSONB (NO chunk_id, NO text)")]
    DB -->|"REPLY_SANITIZED / GROUNDING_UNVERIFIED / suggestions / done"| SSE2["SSE Finalize"]
    DB -->|"Last 8 msgs @300c + Metadata-only [CITED_SOP_CONTEXT] <=800c (0 chunk text)"| HERMES["Hermes Loop 2 LocalJudgeEvaluator"]
    SSE2 -->|"Raw SOP file <=5000c/doc (<=12000c total), dedupe without doc_version"| F5J["F5 Eval judge_provider.mjs"]
```

### 1.1 Klasifikasi Parameter Retrieval (`CR-P2-05` — Observed)

Untuk mencegah ambiguitas antara kondisi produksi aktual dan opsi eksperimen, parameter dipisahkan ke dalam 4 status eksplisit:

| Kategori | Parameter & Implementasi Aktual | Lokasi Kode |
| :--- | :--- | :--- |
| **Aktif (Default Produksi)** | Embedding `LocalBgem3Embedder` (`bge-m3` INT8 ONNX lokal, `1024` dim, `max_length = 1024` token); L2 norm + Qdrant `Distance::Cosine` + Rust `cosine_similarity` (`tokens.rs:299-322`) | `sop-memory-rag/src/{embedder.rs, models.rs:10-11,208, transport.rs:592}` |
| **Aktif (Default Produksi)** | **2–3 Leg `query_batch`:** Leg 0 `Dense` + Leg 1 `Bm25` (`TokenizerType::Multilingual`, `disabled_stemmer()`, 84 custom stopwords ID+EN) + **Leg 2 `StrictVector` kondisional** (`if !strict.is_empty()` di `engine.rs:587`; query tanpa strict token hanya menjalankan **2 leg**) | `sop-memory-rag/src/{engine.rs:569-596, transport.rs:345-386,630-647, tokens.rs:18-104,139-241}` |
| **Aktif (Default Produksi)** | **Fusion lokal di Rust (BUKAN Qdrant server-side fusion):** Unweighted RRF `1.0 / (rrf_k + (rank + 1) as f32)` dengan default `rrf_k = 60.0` (`models.rs:53`), `prefetch_limit = max(top_k*10, 50)`, `top_k = 5`, highest-version collapse per `doc_id`, `max_per_doc = 3` | `sop-memory-rag/src/{engine.rs:619-667, models.rs:48-55}` |
| **Aktif (Default Produksi)** | Admission Gate: `SourceType::Sop` (`min_dense_cosine=0.55`, `min_lexical_floor_cosine=0.45`, `min_bm25_solo_score=3.0`) & `SourceType::DomainPack` (`0.68` / `0.60`); `NoopReranker` default di CPU; Moka `CachedDenseEmbedder` (`max_capacity=1024`, `ttl=900s`) | `sop-memory-rag/src/{engine.rs:671-710, models.rs:48-55, embedder.rs:16-19}` |
| **Configurable (Via Env / Config)** | `TRIAGE_MIN_DENSE_COSINE`, `TRIAGE_MIN_LEXICAL_FLOOR_COSINE`, `TRIAGE_RERANKER_MODEL_PATH` + `TRIAGE_RERANKER_TOKENIZER_DIR` + `TRIAGE_MIN_RERANK_SCORE` (`LocalOnnxReranker`, `rerank_candidates=20`), `SopMemoryConfig.{rrf_k, query_timeout_ms}`, `SearchRequest.{top_k, include_inactive}` | `triage-engine/src/api/mod.rs:440-485`, `sop-memory-rag/src/models.rs:24-40` |
| **Belum Digunakan di Produksi** | `expand_adjacent_chunks` (`HybridRetriever.expand_adjacent_chunks` default `false` di `engine.rs:302,349`, `RetrievalService::for_turn` memanggil `.search()` bukan `.search_expanded()`, dan `chunk_index` belum masuk `REQUIRED_PAYLOAD_INDEXES`); output sparse & ColBERT pada `fastembed` BGE-M3 `Joint3Output` dibuang | `sop-memory-rag/src/{engine.rs:302,349,355, store.rs:21-62}`, `triage-engine/src/retrieval.rs:170-172` |
| **Proposal Eksperimen (Phase 2F)** | Qdrant server-side `Fusion::Rrf` / `Fusion::Dbsf` (`E3b`), Weighted Rust RRF (`E3a`), BM25 morphology/typo admission (`E4a`/`E4b`), strict token normalization `ORA 01017`/`TNS-*`/`OSB-*` (`E4c`), reranker INT8 & sigmoid calibration (`E6a`–`E6c`) | `docs/audit/RAG-ABLATION-PLAN.md` |

---

## 2. Peta Titik Pemotongan & Kehilangan Informasi (Truncation & Drop Map)

| Tahap | File & Baris | Batas Aktual | Apa yang Terpotong / Hilang? |
| :--- | :--- | :--- | :--- |
| **1. Chunking** | `sop-ingestion/src/chunker.rs:16-18,203-204` | `max_chars=1200`, `overlap=150`, `max_atomic=4800` | `start_block`/`end_block` dibuang; `char_offset` & `page_number` tidak disimpan; heading sebelum blok atomic `>1.200c` menjadi orphan chunk; overlap `0` pasca blok atomic. |
| **2. Embedding (BGE-M3)** | `sop-memory-rag/src/models.rs:208`, `store.rs:333,372` | `max_length=1024` token (~3.000–3.500 char) | Ekor atomic chunk `>3.500` char + `asset_captions` di akhir `lexical_text` terpotong oleh tokenizer ONNX. |
| **3. Retrieval Adaptor** | `triage-engine/src/retrieval.rs:34,93-98,240-244` | `MAX_PROMPT_CHUNK_CHARS=4_800`, `top_k=5` | Caption OCR hanya ditambahkan bila `review_status=approved` (PDF scan `PendingReview` tinggal placeholder); `adjacent_expansion` tidak aktif di produksi. |
| **4. Prompt Framing** | `triage-engine/src/config.rs:72-73`, `agent_loop.rs:699-729,1180-1189` | `1_800` char/chunk, total `4_500` char (**termasuk XML wrapper ~180 char/chunk**) | Cek `>= 4_500` dilakukan *sebelum* menambah chunk berikutnya (overshoot); chunk 4–5 dibuang diam-diam; `section_heading` dibuang dari `<sop_chunk>`; prasyarat di char `1.801..4.800` hilang total. |
| **5. Context Compaction** | `triage-engine/src/agent/compaction.rs:21,180-210,316-337` | `8192 * 0.75 = 6144` tok; digest `160` char/turn | Head+tail trim dapat memotong frame `<sop_chunk>` di tengah; `SessionDigest` mempertahankan `citation: doc v1` lintas topik. |
| **6. Grounding Verifier** | `triage-engine/src/agent/verifier.rs:22-27,319-366,441` | `1_200` char/chunk, total `4_500`, `draft <= 2_400`, `analysis <= 1_500` | **Asimetri `1.800` vs `1.200` char**: fakta valid di char `1.201..1.800` dilihat generator tetapi tak terlihat verifier (terbukti nyata pada 2 chunk tabel Domain Pack). `content_sha256` hilang; klaim draft `>2.400` char tak diperiksa critic. |
| **7. SSE & DB Persistence** | `triage-engine/src/api/sse.rs:43-51`, `sessions.rs:1539-1547,1794-1798` | `CitationHit` tanpa `chunk_id` & tanpa teks chunk | Early `citations` dikirim sebelum LLM selesai untuk seluruh retrieved hits, meski sebagian chunk dibuang pada tahap #4. |
| **8. Hermes Loop 2** | `hermes-eval/src/source/postgres.rs:99,109,125,186-190` | `8` pesan @ `300` char; `[CITED_SOP_CONTEXT]` `8` baris @ `800` char | **0 karakter isi chunk** dikirim ke `LocalJudgeEvaluator`; hanya metadata `doc_id \| filename \| vN \| heading \| sha256=<12>`. |
| **9. F5 Eval Judge** | `evals/providers/judge_provider.mjs:16-17,64-104` | `MAX_CITATION_CHARS = 5_000`, `MAX_TOTAL_CITATION_CHARS = 12_000` | Memuat raw file SOP/Domain-Pack dari disk (bukan chunk aktual yang masuk prompt); `citationList()` (`L71`) men-deduplikasi `doc_id\|source_filename` **tanpa `doc_version`**. |

---

## 3. Jejak Dua Contoh Bukti Nyata (Observed via Actual Rust `sop-ingestion`)

### 3.1 Contoh A — Fixture SOP (`evals/fixtures/sop/v2/sop-ebis-https-handover.md`, `0` Truncation)
- **Ingestion (`sop-ingestion` aktual):** File `1.530` char dipecah oleh `CommandSafeChunker` berdasarkan 5 heading menjadi **5 chunks**: `v2:0` (`271c`), `v2:1` (`269c`), `v2:2` (`557c`, `has_code_or_cli=true`, `sha256: abce926323659004`), `v2:3` (`243c`), `v2:4` (`167c`).
- **Retrieval & Framing:** Seluruh 5 chunk berada jauh di bawah `1.200c` dan `1.800c`, sehingga **0 karakter hilang** di generator maupun verifier. Namun **`chunk_id` tetap hilang** di `CitationHit` (`sessions.rs:1539-1547`), dan Hermes hanya menerima metadata tanpa isi chunk.

### 3.2 Contoh B — Domain Pack (`knowledge/domain-pack/siebel16-components.md`, Asimetri Nyata `328` Char Hilang)
- **Ingestion (`sop-ingestion` aktual):** File `4.699` char dipecah menjadi **10 chunks**, termasuk:
  - `general-siebel16-components-md-a292e7:v1:2` (`21` char — **orphan heading-only chunk** `"1. Peta komponen inti"`).
  - `general-siebel16-components-md-a292e7:v1:3` (**`1.528` char**, `sha256: 3fd11cce00d9c34a`, tabel Markdown komponen inti Siebel 16).
- **Prompt Framing (`agent_loop.rs:705-729`):** Generator melihat seluruh **`1.528` karakter** (`<= 1.800` char).
- **Grounding Verifier (`verifier.rs:329-333`):** `render_evidence_blocks` memotong chunk yang sama pada **`MAX_VERIFIER_CHUNK_CHARS = 1.200`**, membuang **`328` karakter terakhir** (`[1200..1528]`) sehingga fakta valid di baris tabel bagian bawah terlihat oleh generator tetapi **tidak terlihat oleh verifier**.
