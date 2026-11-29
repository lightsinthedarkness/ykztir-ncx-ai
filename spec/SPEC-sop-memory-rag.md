# Spec: Hybrid SOP Memory & Retrieval Engine (`crates/sop-memory-rag`) — V1 (100% Pure Rust)

- **Module ID:** `sop-memory-rag` (ref: [capability-map.md](capability-map.md))
- **Design Reference:** [DESIGN.md](../DESIGN.md) (Design 2.5 — [ADR-002](../docs/adr/ADR-002-internal-siebel16-oracle12c-zero-db-advisory-and-knowledge-automation.md) & [ADR-003](../docs/adr/ADR-003-pure-rust-backend-workspace.md))
- **PRD Reference:** [PRD.md](../PRD.md) (PRD 2.5 — FR-1 versioning, FR-2 hybrid retrieval)
- **Quality Contract:** [CONSTRAINTS.md](../CONSTRAINTS.md)
- **Empirical Basis:** [infra/HARDWARE-SIZING.md](../infra/HARDWARE-SIZING.md) §1b (Spike S2, diukur 2026-11-29 di `lightvela-vm`)
- **Upstream Contract:** [SPEC-sop-ingestion.md](SPEC-sop-ingestion.md) §6 (`sop_core::IngestResult`)
- **Status:** `Draft (Hardened — 20/20 Adversarial Findings Reconciled; Pending Owner Approval)` (belum boleh dikodekan)

---

## 1. Objective

Membangun crate **100% Pure Rust 2021** `crates/sop-memory-rag` yang mengonsumsi `sop_core::IngestResult` (keluaran Modul #1) dan menyediakan mesin indeks, versioning temporal, serta pencarian hibrida yang aman untuk Modul #3 (`triage-engine`).

**Masalah nyata yang diselesaikan:**
1. **SOP basi tidak pernah muncul (`Expired SOP Leakage = 0%`).** Revisi `v1 → v2` dokumen yang sama menaikkan `v2` sebagai versi aktif dan menonaktifkan versi lebih lama secara aman dari *race condition* tanpa jendela *zero-active* dan tanpa kebangkitan versi basi.
2. **Kode error & pengenal teknis eksak ketemu presisi.** Query seperti `ORA-01017`, `SBL-EAI-04307`, `S_ORDER_X`, `CX_NCX_ORD`, `srvrmgr`, atau `keytool -importcert` tidak boleh terpecah/tercampur dengan `ORA-12154` atau `S_ORDER` — digabungkan lewat **Dense `bge-m3` INT8 + BM25 full-text Qdrant 1.20 (dengan stopword ID/EN) + `exact_tokens` Keyword index** dalam 1 RPC `query_batch` lalu fusi **RRF sisi Rust**.
3. **Akses fail-closed.** Setiap pencarian wajib membawa `caller_role` non-kosong (`role_acl`), filter `is_active`, dan filter segmen (`EBIS`/`RETAIL`/`WIBS`/`GENERAL`); chunk tanpa ACL tidak pernah diindeks maupun dikembalikan.
4. **Gerbang `NoSopMatch` deterministik (tahan *false positive* stopword).** Query di luar domain — termasuk kalimat natural Indonesia seperti *"bagaimana cara memasak nasi goreng di rumah untuk keluarga yang enak"* — wajib menghasilkan `MatchStatus::NoSopMatch` (`hits = []`) agar Modul #3 mencatat *SOP-Gap* dan tidak berhalusinasi.
5. **Pertahanan berlapis Secret Scrubber.** Seluruh teks (`content`, `section_path`, `section_heading`, `asset_captions`, `lexical_text`, query, dan `title_text`) melewati `sop_core::scrub_secrets` sebelum embedding, upsert, pencarian, maupun logging (`tracing` & `SopMemoryError.message` tidak pernah menggemakan teks mentah).
6. **Sitasi & audit lengkap.** Setiap hasil membawa `doc_id`, `source_filename`, `segment`, `source_type`, `doc_version`, `chunk_index`, `valid_from`, `valid_until`, `is_active`, `content_sha256`, `section_path`, `section_heading`, `asset_ids`, dan `asset_captions` ter-scrub (PRD FR-2). **Byte/URL gambar tidak pernah dilayani Modul #2** (*Asset Review Gate* tetap di Modul #3).

**Batas tanggung jawab (Out of Module #2):**
- Parsing dokumen: Modul #1 (`crates/sop-ingestion`).
- Inventaris/daftar dokumen untuk Panel Admin (`PRD.md` FR-4.4), RBAC/login/JWT, *Asset Review Gate*, audit log, LLM, SSE, & multi-replica `pg_advisory_xact_lock`: **Modul #3 (`crates/triage-engine` + PostgreSQL 16 sebagai canonical document registry)**.
- UI: Modul #4 (`web/`). Bi-temporal graph (Graphiti): Fase 2.

---

## 2. Tech Stack & Keputusan Crate (Terverifikasi dari Source Crate)

| Kebutuhan | Pilihan | Dasar Verifikasi |
| :--- | :--- | :--- |
| Vector DB client | `qdrant-client = "1.20.0"` (gRPC `:6334`, target server Qdrant `≥ 1.20.2`) | Diverifikasi langsung dari source crate & Spike S2: `query_batch` (`QueryBatchPointsBuilder`), `TextIndexParamsBuilder::bm25_scoring()`, `Query::new_text`, `ScrollPointsBuilder::order_by(OrderByBuilder::new(...).direction(Direction::Desc))`, `count(CountPointsBuilder::new(...).exact(true))` |
| Embedder lokal | `fastembed = "7.8.0"` — `Bgem3Embedding` (`gpahal/bge-m3-onnx-int8`, dense `1024`) via `try_new_from_path` + `InitOptionsUserDefined::with_max_length` | Spike S2: load 3.5 s, embed query p95 25.8 ms, RSS ≈ 1.1 GB; mendukung konteks hingga `8192` token |
| Reranker lokal (opsional) | `fastembed::TextRerank` (`rozgo/bge-reranker-v2-m3`) via `try_new_from_user_defined(OnnxSource::File, ...)` + `RerankInitOptionsUserDefined::with_max_length` | Spike S2: ≈ 450 ms/kandidat di 2 vCPU → **bukan default di CPU kecil** (`NoopReranker` default; aktif di GPU / CPU besar) |
| ID titik & run ID | `uuid = { version = "1", features = ["v4", "v5"] }` | UUIDv5 deterministik (scoped per `doc_id + doc_version + chunk_id`) & UUIDv4 untuk `ingest_run_id` |
| Regex token eksak | `regex = "1"` | Ekstraksi deterministik `exact_tokens` (`ORA-*`, `SBL-*`, `S_*`/`CX_*`, flag CLI, path `/opt/...`) |
| Lain-lain | `tokio`, `async-trait`, `serde`, `serde_json`, `schemars`, `thiserror`, `chrono`, `tracing`, `sop-core` | Sudah ada di workspace |

**Konfigurasi fitur `fastembed`:** `default-features = false`, fitur `["onnx", "ort-download-binaries-rustls-tls", "onig"]` (diverifikasi ada di `fastembed-7.8.0/Cargo.toml` baris 161 — konsisten `rustls` tanpa dependensi `libssl-dev`, nol `hf-hub`, nol `image-models`). Untuk build benar-benar *air-gapped*, tukar ke fitur `ort-load-dynamic` + pre-stage `libonnxruntime.so`.

**Catatan `rig-qdrant` (`ADR-003`):** `rig-qdrant 0.47.1` hanya membungkus pencarian dense satu-vektor dan tidak mengekspos `query_batch` hybrid BM25 + `exact_tokens` + `set_payload` versioning. Modul ini memakai `qdrant-client` langsung dan mengekspos trait async `SopRetriever` untuk dibungkus sebagai *tool* `rig-core` oleh Modul #3. Deviasi ini dicatat di **Open Question O1**; bila disetujui Owner, `DESIGN.md`, `PRD.md`, `ADR-003`, dan `spec/capability-map.md` diperbarui bersama.

**Pemuatan model & konkurensi (air-gapped + non-blocking):**
- Model dimuat **100% dari path lokal** lewat `LocalBgem3Config` / `LocalRerankerConfig` (nol unduhan runtime).
- Default panjang konteks dinaikkan dari bawaan `fastembed` (`512` token — yang diam-diam memotong ekor chunk CLI/SQL `4800` karakter & seluruh `asset_captions`) menjadi **`max_length = 2048`** untuk `LocalBgem3Config` (rentang valid `1..=8192`) dan **`max_length = 1024`** untuk `LocalRerankerConfig` (`1..=8192`). Setiap input yang mencapai batas `max_length` mencatat `tracing::warn!` (hanya `chunk_id` / panjang token, **tanpa teks mentah**).
- Karena `embed()`/`rerank()` butuh `&mut self`, instance dibungkus **`Arc<tokio::sync::Mutex<_>>`**. Pemanggil mengambil **`lock_owned()` SEBELUM `tokio::task::spawn_blocking`** di bawah `tokio::time::timeout(request_timeout, ...)` dan melepaskan lock setelah tiap batch — bebas *mutex poisoning*, tidak mengikat thread pool saat menunggu lock, dan mematuhi batas waktu.
- Saat ingestion, chunk diurutkan menurut panjang karakter sebelum di-batch; chunk panjang (`> 1500` karakter) dibatasi ukuran batch `1..=2` agar tidak memicu padding kuadratik $O(B \cdot L^2)$ yang menunda query chat aktif.

---

## 3. Qdrant Collection Schema & Protokol Versioning Temporal

### 3.1 Koleksi & indeks payload (`ensure_collection()`, idempoten)
- Nama koleksi: `SopMemoryConfig.collection` (default `sop_chunks_v1`).
- Named vector `"dense"`: dimensi `1024`, `Distance::Cosine`.
- **Idempotensi penuh (anti deadlock partial-init):**
  1. Jika koleksi belum ada, buat koleksi dengan named vector `"dense"` (`1024`, `Cosine`).
  2. Jika koleksi sudah ada, verifikasi bahwa `"dense"` berdimensi `1024` **dan** `Distance::Cosine`; ketidakcocokan → `SCHEMA_MISMATCH`.
  3. Untuk setiap indeks payload di tabel bawah: jika belum ada, buat dengan `wait = true`; jika sudah ada dengan tipe/parameter tidak kompatibel (mis. `lexical_text` tanpa `bm25_scoring`) → `SCHEMA_MISMATCH` (tidak menimpa diam-diam).

| Field payload | Tipe indeks Qdrant | Catatan |
| :--- | :--- | :--- |
| `doc_id` | `Keyword` | filter versioning & arsip |
| `segment` | `Keyword` | `EBIS`/`RETAIL`/`WIBS`/`GENERAL` (UPPERCASE, sesuai `SopSegment`) |
| `source_type` | `Keyword` | `sop` / `domain_pack` |
| `doc_version` | `Integer` | mendukung `order_by` & `Range` (`lt`) |
| `is_active` | `Bool` | |
| `valid_from` | `Datetime` | RFC3339 |
| `role_acl` | `Keyword` | array peran |
| `ingest_run_id` | `Keyword` | UUIDv4 per pemanggilan `upsert_ingest_result` untuk pruning O(1) |
| `exact_tokens` | `Keyword` | array token teknis huruf kecil hasil ekstraksi regex |
| `lexical_text` | `Text` (`TokenizerType::Multilingual`, `lowercase(true)`, custom ID/EN `StopwordsSet`, tanpa stemmer, `bm25_scoring()`) | stopword kustom mencegah *false positive* BM25 pada kata umum Indonesia/Inggris |

**Daftar stopword kustom `lexical_text` (tanpa stemmer):**
- Indonesia: `yang`, `dan`, `di`, `ke`, `dari`, `untuk`, `pada`, `dengan`, `cara`, `bagaimana`, `ini`, `itu`, `adalah`, `atau`, `tidak`, `bisa`, `dapat`, `apa`, `kenapa`, `mengapa`, `siapa`, `kapan`, `dimana`, `jika`, `bila`, `kalau`, `agar`, `supaya`, `sebagai`, `oleh`, `dalam`, `akan`, `sudah`, `belum`, `telah`, `harus`, `perlu`, `saat`, `ketika`, `tentang`, `saya`, `kami`, `kita`, `anda`, `mereka`, `ada`, `juga`, `hanya`, `lebih`, `sangat`, `ya`, `nya`.
- Inggris: `the`, `a`, `an`, `is`, `are`, `was`, `were`, `be`, `been`, `to`, `of`, `in`, `for`, `on`, `with`, `at`, `by`, `from`, `as`, `it`, `this`, `that`, `or`, `and`, `not`, `how`, `what`, `why`, `when`, `where`, `can`, `do`, `does`, `if`.

### 3.2 Payload per titik, `exact_tokens` & Point ID
- Field tersimpan: `chunk_id`, `chunk_index`, `doc_id`, `source_filename`, `source_file_sha256`, `segment`, `source_type`, `doc_version`, `is_active`, `valid_from`, `valid_until` (RFC3339 atau `null`), `role_acl`, `section_path`, `section_heading`, `content`, `has_code_or_cli`, `oversized_atomic_split`, `asset_ids`, `asset_captions`, `content_sha256`, `lexical_text`, `exact_tokens`, `ingest_run_id`.
- **Scrub & hash ulang:** `content`, `section_heading`, `section_path`, dan `asset_captions` di-scrub lewat `sop_core::scrub_secrets`; `content_sha256` dihitung ulang dengan `sop_core::sha256_text(&scrubbed_content)` agar selalu sinkron dengan teks tersimpan.
- **`lexical_text`:** `format!("{}\n{}\n{}", section_path_joined, scrubbed_content, scrubbed_captions_joined)` (memakai `section_path.join(" > ")` agar sub-judul berulang seperti `"Before Changes"` tetap membawa konteks bab induknya). Vektor dense dihitung dari `lexical_text` yang sama.
- **`exact_tokens` (ekstraksi deterministik huruf kecil, deduplikasi, maks 64 token/chunk):** regex mencocokkan kode error Oracle/Siebel (`\bORA-\d{4,5}\b`, `\bSBL-[A-Z]{3}-\d{5}\b`), tabel Siebel/NCX (`\b(?:S|CX|EIM)_[A-Z0-9_]{2,}\b`), flag CLI (`(?:^|\s)(--?[a-zA-Z][a-zA-Z0-9_-]{1,})`), path sistem (`/(?:opt|etc|var|usr)/[a-zA-Z0-9_./-]+`), serta biner operasional (`\b(?:srvrmgr|keytool|lsnrctl|sqlplus|logrotate|systemctl|openssl|chmod|chown)\b`). Nilai disimpan huruf kecil di array `exact_tokens`.
- **Point ID (tercakup per dokumen & versi):** `Uuid::new_v5(&CHUNK_POINT_NAMESPACE, format!("{}\0{}\0{}", doc_id, doc_version, chunk_id).as_bytes())` — mencegah bentrok lintas dokumen walau pemanggil di luar Modul #1 memakai `chunk_id` lokal.

### 3.3 Protokol upsert zero-downtime & anti-race (`upsert_ingest_result`)
1. **Validasi input (fail-closed, sebelum lock/Qdrant):**
   - `opts.batch_size == 0` → `INVALID_ARGUMENT`.
   - `metadata.doc_id.trim().is_empty()` atau `metadata.is_active == false` → `INVALID_CHUNK`.
   - `result.chunks.is_empty()` → `INVALID_CHUNK`.
   - Tiap chunk: `chunk_id.trim().is_empty()`, `content.trim().is_empty()`, `doc_id`/`doc_version`/`segment`/`source_type` tidak sama dengan `metadata`, `asset_ids.len() != asset_captions.len()`, atau `chunk_id` duplikat → `INVALID_CHUNK`.
   - Tiap chunk: `role_acl.is_empty()` atau ada entri `role.trim().is_empty()` → `INVALID_ROLE_ACL`.
2. **Akuisisi per-`doc_id` async lock:** `QdrantSopStore` memegang peta lock per `doc_id` (`Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>`) untuk menserialisasi seluruh mutasi (`upsert_ingest_result`, `archive_document`) terhadap dokumen yang sama dalam satu proses. *(Catatan multi-replica: Modul #3 wajib membungkus mutasi dokumen dengan PostgreSQL `pg_advisory_xact_lock(hash(doc_id))`.)*
3. **Guard urutan versi (di dalam lock):** baca `max_known_version(doc_id)` menggunakan `scroll` dengan `order_by("doc_version", Direction::Desc)` dan `limit = 1` (lintas titik aktif maupun terarsip). Bila `Some(max_v)` dan `metadata.doc_version < max_v` dan `!opts.allow_version_rollback` → `STALE_VERSION_REJECTED` (mencegah versi lama hidup kembali meski versi baru telah diarsipkan).
4. **Scrub, `exact_tokens`, & Embed:** scrub seluruh field (§3.2), hasilkan `run_id = Uuid::new_v4().to_string()`, urutkan chunk menurut panjang lalu embed per batch (`batch_size`, dibatasi `1..=2` untuk chunk `> 1500` char) via `DenseEmbedder::embed` + validasi dimensi & `is_finite()`.
5. **Upsert titik versi baru (`wait = true`):** simpan seluruh titik baru dengan `is_active = true`, `valid_from = metadata.valid_from`, `valid_until = null`, `ingest_run_id = run_id`.
6. **Hitung & nonaktifkan versi lain (`wait = true`):**
   - Filter target:
     - Upgrade normal (`!opts.allow_version_rollback`): `doc_id == X AND is_active == true AND doc_version < new_ver` (bahkan pada skenario multi-proses, proses lambat versi lama tidak pernah bisa menonaktifkan versi lebih baru).
     - Rollback eksplisit (`opts.allow_version_rollback`): `doc_id == X AND is_active == true AND NOT doc_version == new_ver`.
   - Hitung jumlah titik terdampak dengan `count(exact = true)` pada filter tersebut, lalu jalankan `set_payload` (`wait = true`) mengubah `is_active = false` dan `valid_until = Utc::now().max(metadata.valid_from).to_rfc3339()` (menjamin `valid_until >= valid_from`).
   - Jika gagal di sini: kembalikan **`Err(SopMemoryError { code: PartialUpsert, partial_report: Some(...), .. })`** (bukan `Ok`!).
7. **Hitung & hapus chunk yatim versi yang sama O(1) (`wait = true`):**
   - Filter target: `doc_id == X AND doc_version == new_ver AND NOT ingest_run_id == run_id`.
   - Jalankan `count(exact = true)` lalu `delete_points` (`wait = true`) — O(1) tanpa mengirim daftar ratusan `has_id`.
   - Jika gagal di sini: kembalikan **`Err(SopMemoryError { code: PartialUpsert, partial_report: Some(...), .. })`**.
8. Kembalikan `Ok(UpsertReport { points_upserted, points_deactivated, points_pruned })`. Operasi 100% aman diulang (*idempotent*).

### 3.4 Arsip dokumen & pemeriksaan kesehatan
- `archive_document(doc_id, archived_at)`: validasi `!doc_id.trim().is_empty()`, akuisisi per-`doc_id` lock, jalankan `count(exact = true)` pada `doc_id == X AND is_active == true`, lalu `set_payload` (`wait = true`) → `is_active = false`, `valid_until = archived_at.to_rfc3339()`. Mengembalikan `Ok(count)`. Titik tidak dihapus (jejak audit).
- `active_version(doc_id)`: validasi `!doc_id.trim().is_empty()`, jalankan `scroll` dengan filter `doc_id == X AND is_active == true`, `order_by("doc_version", Direction::Desc)`, `limit = 1` → deterministik `MAX(doc_version)`.
- `health_check()`: memverifikasi konektivitas gRPC Qdrant + keberadaan koleksi target (untuk probe `/healthz`/`/readyz` Modul #3).

---

## 4. Hybrid Search, Filter Wajib & Gerbang `NoSopMatch`

### 4.1 Alur (Single-RPC `query_batch` + Rust-Side RRF + Transparansi Skor)
```text
SearchRequest ─► validasi + scrub(query) ─► extract_exact_tokens(query) + embed(query)
 ─► Qdrant 1× RPC `query_batch` (filter keamanan F wajib dipasang di SETIAP leg):
      Leg A (Dense):        Query::new_nearest(vec), using "dense", filter F, limit P
      Leg B (BM25):         Query::new_text(query), using "lexical_text", filter F, limit P
      Leg C (Exact, opt):   hanya jika query punya exact_tokens → filter F + must(exact_tokens match any), limit P
 ─► Rust-side RRF (k = config.rrf_k, default 60.0) sambil menyimpan raw (dense_cosine, bm25_score, exact_hit)
 ─► (opsional) Reranker atas ≤ rerank_candidates (validasi output is_finite())
 ─► Gerbang admisi NoSopMatch (§4.3)
 ─► Dedup chunk_id + highest-version collapse (hanya saat include_inactive == false)
 ─► Potong ke top_k ─► SearchResponse { status: Matched | NoSopMatch, hits }
```
`P = max(20, top_k × 4)`. Tidak pernah mengandalkan filter luar tunggal — filter keamanan `F` wajib ditempelkan pada **setiap** leg di `query_batch`.

### 4.2 Filter wajib (fail-closed)
- `query.trim().is_empty()` → `EMPTY_QUERY`.
- `caller_role.trim().is_empty()` → `INVALID_ROLE_ACL`.
- `include_inactive == true` saat `caller_role.trim() != "admin_sop"` → `UNAUTHORIZED_INACTIVE_ACCESS`.
- `is_active == true` (kecuali `caller_role.trim() == "admin_sop"` dan `include_inactive == true`).
- `role_acl` mengandung `caller_role.trim()`.
- Segmen: `segment == Some(s)` dan `include_general == true` (default) → `segment ∈ {s, GENERAL}`; `include_general == false` → `segment == s`; `segment == None` → semua segmen.
- `source_type`: opsional (`sop` / `domain_pack`).
- `top_k`: di-*clamp* ke `1..=20`.

### 4.3 Gerbang admisi `NoSopMatch` (dua kondisi, anti *false positive* stopword)
Karena kita menjalankan `query_batch` dalam 1 RPC (~2–3 ms), Rust melihat skor mentah setiap leg sebelum memutuskan `Matched` vs `NoSopMatch`:
1. **Ketika reranker nonaktif (`NoopReranker`):** kandidat lolos hanya jika:
   - `dense_cosine >= config.min_dense_cosine` (default `0.40`, wajib dikalibrasi pada golden set nyata), **ATAU**
   - `exact_token_hit == true` (kode/tabel/flag teknis seperti `ORA-01017`, `S_ORDER_X`, `-importcert` cocok eksak di `exact_tokens`), **ATAU**
   - `bm25_score >= config.min_bm25_solo_score` (default `2.5`) **DAN** `dense_cosine >= config.min_lexical_floor_cosine` (default `0.25`).
   - *(Akibatnya, query di luar domain seperti "bagaimana cara memasak nasi goreng di rumah" tidak punya `exact_token_hit`, kata umum dibuang stopword BM25, dan `dense_cosine < min_dense_cosine` → 0 kandidat lolos → **`MatchStatus::NoSopMatch`**.)*
2. **Ketika reranker aktif (`LocalOnnxReranker`):** kandidat yang lolos tahap RRF di-rerank (maks `rerank_candidates`); jika `min_rerank_score = Some(th)`, hanya kandidat dengan `rerank_score >= th` yang dipertahankan.
3. Jika 0 kandidat tersisa → `SearchResponse { status: MatchStatus::NoSopMatch, hits: vec![] }`.
4. Semua ambang (`min_dense_cosine`, `min_lexical_floor_cosine`, `min_bm25_solo_score`, `min_rerank_score`, `rrf_k`) divalidasi terhingga (`is_finite()`) oleh `SopMemoryConfig::validate()` sebelum dipakai — `NaN`/`Inf` ditolak keras (`INVALID_ARGUMENT`).

### 4.4 Dedup & kontrol versi di sisi pencarian
- Deduplikasi per `chunk_id` (pertahankan skor tertinggi).
- **Hanya saat `req.include_inactive == false`:** bila jendela singkat §3.3 membuat dua `doc_version` dari `doc_id` yang sama muncul bersama, cari `max_doc_version` per `doc_id` dan pertahankan **seluruh** chunk milik `max_doc_version` tersebut sambil membuang chunk dengan `doc_version` lebih rendah.
- Saat `req.include_inactive == true` (audit histori oleh `admin_sop`), seluruh versi tetap dipertahankan apa adanya agar Admin dapat membandingkan `v1` vs `v2`.

### 4.5 Deteksi kemungkinan revisi (PRD FR-1)
`find_similar_active_documents(caller_role, title_text, segment, limit)`:
- Hanya `caller_role.trim() == "admin_sop"`, selain itu → `UNAUTHORIZED`.
- `title_text.trim().is_empty()` → `EMPTY_QUERY`; `title_text` di-scrub lewat `sop_core::scrub_secrets`.
- `limit == 0` → `Ok(vec![])`; `limit > 20` → di-*clamp* ke `20`.
- Menjalankan pencarian hybrid pada titik `is_active == true`, `source_type == sop`, `role_acl` mengandung `admin_sop`, dan filter segmen (`include_general = true`) dengan gerbang admisi §4.3 (judul tak terkait → `Ok(vec![])`).
- Dikelompokkan/dideduplikasi **per `doc_id`** (pertahankan skor tertinggi per dokumen) lalu dipotong ke `limit`, mengembalikan `Vec<SimilarDocCandidate>`.

### 4.6 Batas keamanan tambahan
- Hasil hanya membawa `asset_ids` + `asset_captions` ter-scrub (**tidak ada URL/byte gambar**).
- Query & `title_text` di-scrub sebelum embed, query, dan log; `SopMemoryError.message` dan `tracing` **tidak pernah** memuat isi mentah query, chunk, atau `api_key`.

---

## 5. Public Rust API (`crates/sop-memory-rag/src/lib.rs`)

Seluruh DTO/enum publik wajib `#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]` (kecuali `SopMemoryConfig` yang memakai `Debug` manual untuk meredaksi `api_key`).

```rust
use chrono::{DateTime, Utc};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::num::NonZeroU32;
use std::path::PathBuf;

#[async_trait::async_trait]
pub trait DenseEmbedder: Send + Sync {
    fn dimension(&self) -> usize;
    async fn embed(&self, texts: &[String]) -> Result<Vec<Vec<f32>>, SopMemoryError>;
}

#[async_trait::async_trait]
pub trait Reranker: Send + Sync {
    /// Mengembalikan skor sejajar dengan `documents` (lebih besar = lebih relevan; semua wajib `is_finite()`).
    async fn score(&self, query: &str, documents: &[String]) -> Result<Vec<f32>, SopMemoryError>;
}

#[async_trait::async_trait]
pub trait SopVectorStore: Send + Sync {
    async fn ensure_collection(&self) -> Result<(), SopMemoryError>;
    async fn health_check(&self) -> Result<(), SopMemoryError>;
    async fn upsert_ingest_result(
        &self,
        result: &sop_core::IngestResult,
        opts: UpsertOptions,
    ) -> Result<UpsertReport, SopMemoryError>;
    async fn archive_document(
        &self,
        doc_id: &str,
        archived_at: DateTime<Utc>,
    ) -> Result<u64, SopMemoryError>;
    async fn active_version(&self, doc_id: &str) -> Result<Option<NonZeroU32>, SopMemoryError>;
}

#[async_trait::async_trait]
pub trait SopRetriever: Send + Sync {
    async fn search(&self, req: SearchRequest) -> Result<SearchResponse, SopMemoryError>;
    async fn find_similar_active_documents(
        &self,
        caller_role: &str,
        title_text: &str,
        segment: Option<sop_core::SopSegment>,
        limit: usize,
    ) -> Result<Vec<SimilarDocCandidate>, SopMemoryError>;
}

#[derive(Clone, Serialize, Deserialize, JsonSchema)]
pub struct SopMemoryConfig {
    pub qdrant_url: String,               // http/https gRPC, mis. "http://100.76.73.71:6334"
    pub api_key: Option<String>,          // opsional; manual Debug wajib mencetak "<REDACTED>"
    pub collection: String,               // default "sop_chunks_v1"
    pub min_dense_cosine: f32,            // default 0.40, valid [-1.0, 1.0] (kalibrasi wajib)
    pub min_lexical_floor_cosine: f32,    // default 0.25, valid [-1.0, 1.0]
    pub min_bm25_solo_score: f32,         // default 2.5, valid >= 0.0
    pub rrf_k: f32,                       // default 60.0, valid > 0.0
    pub min_rerank_score: Option<f32>,    // None bila reranker nonaktif; finite bila Some
    pub rerank_candidates: usize,         // default 10, clamp 1..=20
    pub request_timeout_ms: u64,          // default 5_000, valid > 0
}
// impl SopMemoryConfig { pub fn validate(&self) -> Result<(), SopMemoryError> { ... } }

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct LocalBgem3Config {
    pub model_path: PathBuf,
    pub tokenizer_dir: PathBuf,
    pub max_length: usize, // default 2048, valid 1..=8192
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct LocalRerankerConfig {
    pub model_path: PathBuf,
    pub tokenizer_dir: PathBuf,
    pub max_length: usize, // default 1024, valid 1..=8192
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, JsonSchema)]
pub struct UpsertOptions {
    pub batch_size: usize,            // default 8; 0 ditolak INVALID_ARGUMENT
    pub allow_version_rollback: bool, // default false
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct UpsertReport {
    pub points_upserted: usize,
    pub points_deactivated: u64,
    pub points_pruned: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PartialUpsertReport {
    pub failed_step: String,
    pub points_upserted: usize,
    pub points_deactivated: u64,
    pub points_pruned: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct SearchRequest {
    pub query: String,
    pub caller_role: String,
    pub segment: Option<sop_core::SopSegment>,
    pub include_general: bool, // default true
    pub source_type: Option<sop_core::SourceType>,
    pub top_k: usize,          // default 5, clamp 1..=20
    pub include_inactive: bool, // hanya "admin_sop"
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MatchStatus { Matched, NoSopMatch }

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ScoreKind { Rrf, Reranker }

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct RetrievedChunk {
    pub chunk_id: String,
    pub chunk_index: usize,
    pub doc_id: String,
    pub source_filename: String,
    pub segment: sop_core::SopSegment,
    pub source_type: sop_core::SourceType,
    pub doc_version: NonZeroU32,
    pub is_active: bool,
    pub valid_from: DateTime<Utc>,
    pub valid_until: Option<DateTime<Utc>>,
    pub section_path: Vec<String>,
    pub section_heading: String,
    pub content: String,
    pub content_sha256: String,
    pub has_code_or_cli: bool,
    pub asset_ids: Vec<String>,
    pub asset_captions: Vec<String>,
    pub score: f32,
    pub score_kind: ScoreKind,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct SearchResponse {
    pub status: MatchStatus,
    pub hits: Vec<RetrievedChunk>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct SimilarDocCandidate {
    pub doc_id: String,
    pub source_filename: String,
    pub doc_version: NonZeroU32,
    pub valid_from: DateTime<Utc>,
    pub score: f32,
}
```

**Error contract (`crates/sop-memory-rag/src/error.rs`):**
`SopMemoryError { pub code: SopMemoryErrorCode, pub message: String, pub partial_report: Option<PartialUpsertReport> }` (`thiserror`), dengan `SopMemoryErrorCode` ber-`SCREAMING_SNAKE_CASE` (`Serialize`, `Deserialize`, `JsonSchema`):
`INVALID_ARGUMENT`, `INVALID_CHUNK`, `INVALID_ROLE_ACL`, `EMPTY_QUERY`, `UNAUTHORIZED`, `UNAUTHORIZED_INACTIVE_ACCESS`, `STALE_VERSION_REJECTED`, `PARTIAL_UPSERT`, `SCHEMA_MISMATCH`, `EMBEDDING_FAILED`, `RERANK_FAILED`, `QDRANT_UNAVAILABLE`, `MODEL_LOAD_FAILED`. Tidak ada `.unwrap()`/`.expect()` pada input atau respons eksternal.

---

## 6. Commands

```powershell
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo llvm-cov --workspace --fail-under-lines 80
cargo test zero_db_policy
cargo test -p sop-memory-rag retrieval_recall
gitleaks detect --source . --redact --no-banner
# Tes Qdrant hidup (di lightvela-vm / mesin dengan Tailscale):
$env:QDRANT_TEST_URL = "http://100.76.73.71:6334"; cargo test -p sop-memory-rag --test qdrant_live_test
# Tes model ONNX lokal sungguhan:
$env:SOP_BGE_M3_DIR = "/home/agentuser/ykztir-services/models/bge-m3-onnx-int8"; cargo test -p sop-memory-rag --test embedder_live_test
```
Build/test/coverage dijalankan di `lightvela-vm` (PC Windows lokal tidak memiliki MSVC Build Tools).

---

## 7. Workspace Structure

```text
crates/sop-memory-rag/
├── Cargo.toml
├── src/
│   ├── lib.rs         # re-export API publik
│   ├── error.rs       # SopMemoryError, SopMemoryErrorCode, PartialUpsertReport
│   ├── models.rs      # DTO, SopMemoryConfig::validate() & manual Debug
│   ├── tokens.rs      # ekstraksi exact_tokens + daftar stopword ID/EN + builder lexical_text
│   ├── embedder.rs    # DenseEmbedder, LocalBgem3Embedder (tokio::sync::Mutex + spawn_blocking)
│   ├── reranker.rs    # Reranker, NoopReranker, LocalOnnxReranker
│   ├── transport.rs   # thin QdrantTransport trait + QdrantGrpcTransport (qdrant-client 1.20.0)
│   ├── store.rs       # QdrantSopStore<T: QdrantTransport, E: DenseEmbedder>: schema, lock, versioning, arsip
│   └── engine.rs      # HybridRetriever<T, E, R>: query_batch, Rust RRF, NoSopMatch gate, similar docs
└── tests/
    ├── validation_test.rs     # config validate, chunk/ACL/scrub, exact_tokens, error redaction (offline)
    ├── versioning_test.rs     # QdrantSopStore nyata + FakeTransport: urutan, lock konkurensi, rollback, partial error, pruning O(1) (offline)
    ├── retrieval_gate_test.rs # HybridRetriever nyata + FakeTransport: filter fail-closed, stopword NoSopMatch, exact_tokens boost, collapse versi, offline retrieval_recall >= 90%
    ├── qdrant_live_test.rs    # Qdrant 1.20.2 nyata (teardown guard, stopword OOD, near-collision ORA-01017 vs ORA-12154 & S_ORDER_X vs S_ORDER, v1->v2, live retrieval_recall)
    └── embedder_live_test.rs  # LocalBgem3Embedder (dim 1024, max_length 2048, INT8 cosine >= 0.999)
```
Perubahan workspace: tambahkan `crates/sop-memory-rag` ke `members` di `Cargo.toml` root.

---

## 8. Testing Strategy

**Offline (selalu berjalan di `cargo test --workspace`, nol jaringan/Qdrant/model, ≥ 80% `llvm-cov`):**
Karena seluruh logika bisnis `QdrantSopStore` dan `HybridRetriever` memanggil trait tipis `QdrantTransport`, pengujian offline mengeksekusi **kode produksi sesungguhnya** (bukan mock terpisah) terhadap `FakeTransport`:
- **Validasi & hygiene:** `SopMemoryConfig::validate()` menolak `NaN`/`Inf`/`timeout=0`/`url` tak valid; `batch_size=0` → `INVALID_ARGUMENT`; metadata/chunk tidak konsisten, `role_acl` kosong atau `[""]`, `asset_ids`/`asset_captions` tak sejajar, `is_active=false` → ditolak; `api_key` ter-redaksi di `Debug`; kredensial tidak pernah tiba di embedder/payload/error/log; `content_sha256` dihitung ulang pasca-scrub.
- **Versioning & konkurensi:** `v1 → v2` menjalankan urutan *upsert → count+deactivate (`doc_version < new_ver`) → count+prune (`NOT ingest_run_id`)*; dua upsert konkuren `v2` & `v3` terserialisasi oleh lock per-`doc_id` (0 race, `v3` aktif); `v1` sesudah `v2` (baik aktif maupun terarsip) → `STALE_VERSION_REJECTED`; rollback eksplisit mengeset `valid_until = Utc::now().max(valid_from)`; kegagalan langkah 6/7 mengembalikan `Err(PartialUpsert)` dengan `partial_report`.
- **Hybrid, ACL & `NoSopMatch`:** filter `is_active` + `role_acl` + `segment` hadir pada **setiap** leg `query_batch`; non-admin ditolak untuk `include_inactive` & `find_similar_active_documents`; query OOD Bahasa Indonesia penuh stopword → `NoSopMatch`; near-collision `ORA-01017` vs `ORA-12154` & `S_ORDER_X` vs `S_ORDER` menang tepat via `exact_tokens`; collapse versi hanya terjadi saat `include_inactive == false` dan menjaga semua chunk milik versi tertinggi; `NaN` dari embedder/reranker ditolak keras; **`retrieval_recall` offline** memastikan Recall@5 ≥ 90% pada 15+ query sintetis.
- **`zero_db_policy`:** tetap hijau across entire workspace (nol crate Oracle/SSH).

**Live Qdrant (`qdrant_live_test.rs`, di-gate `QDRANT_TEST_URL`, bukan `#[ignore]`):**
Setiap tes memakai koleksi `test_sop_<uuid>` dengan *cleanup guard* (menghapus koleksi walau tes panic). Memverifikasi pada Qdrant 1.20.2 nyata: `ensure_collection()` idempoten + deteksi `SchemaMismatch`, `query_batch` dense+BM25+`exact_tokens`, query stopword Indonesia (`"bagaimana cara memasak nasi goreng di rumah untuk keluarga yang enak"`) → `NoSopMatch`, near-collision `ORA-01017` vs `ORA-12154` & `S_ORDER_X` vs `S_ORDER` → peringkat 1, `v1 → v2` tanpa kebocoran versi lama, isolasi `role_acl`, `archive_document`, `find_similar_active_documents` grouped per `doc_id`, dan `retrieval_recall` live (uji regresi sintetis; kalibrasi kualitas nyata tetap menunggu korpus SOP Owner).

**Model lokal sungguhan (`embedder_live_test.rs`, di-gate `SOP_BGE_M3_DIR`):**
Memuat `LocalBgem3Embedder` offline (`max_length = 2048`), memverifikasi dimensi `1024`, teks 4800 char tidak terpotong di 512 token, dan stabilitas INT8 lintas ukuran batch (`cosine >= 0.999`).

---

## 9. Success Criteria & Boundaries

1. **Zero Expired SOP Leakage & Race-Safe Versioning:** `v1 → v2` dan upsert konkuren tidak pernah meninggalkan 0 versi aktif maupun membangkitkan versi basi; kegagalan parsial selalu `Err(PartialUpsert)`.
2. **Fail-Closed Access:** 0 chunk tanpa/dengan `role_acl` tak cocok dikembalikan; filter terpasang di setiap leg `query_batch`; non-admin ditolak untuk `include_inactive` & `find_similar_active_documents`.
3. **Presisi Hybrid & Exact Identifiers:** `ORA-01017` tidak tertukar `ORA-12154`, `S_ORDER_X` tidak tertukar `S_ORDER` di Qdrant 1.20.2 nyata; tidak ada pemotongan diam-diam di 512 token pada chunk CLI/SQL `4800` char.
4. **`NoSopMatch` Tahan Stopword Indonesia:** query OOD Bahasa Indonesia penuh kata umum (`bagaimana`, `cara`, `di`, `yang`, `untuk`) mengembalikan `MatchStatus::NoSopMatch` (`hits = []`).
5. **Secret Hygiene:** 0 kredensial di payload Qdrant, input embedder, `api_key` `Debug`, error message, atau log.
6. **Latensi:** `embed + hybrid` p95 ≤ 800 ms (Spike S2: 28.6 ms p95 di 2 vCPU tanpa reranker); reranker hanya aktif jika terukur lolos target yang sama.
7. **Air-Gapped & Zero-DB:** 100% pemuatan model dari disk lokal (`rustls`, nol `hf-hub`); nol crate Oracle/SSH (`zero_db_policy`).
8. **Quality Gates:** `cargo fmt --check`, `cargo clippy -D warnings`, `cargo test --workspace`, `cargo llvm-cov --workspace --fail-under-lines 80`, `gitleaks` PASS.

**Boundaries**
- **Always:** `wait = true` pada tulis; per-`doc_id` lock pada mutasi; filter keamanan di setiap leg `query_batch`; scrub sebelum embed/upsert/query/log; validasi config & output float `is_finite()`; ID titik scoped `(doc_id, doc_version, chunk_id)`.
- **Ask first:** menambah dependensi di luar §2; mengubah skema koleksi; mengaktifkan reranker secara default; mengubah ambang produksi `NoSopMatch`.
- **Never:** `.unwrap()`/`.expect()` pada input/respons eksternal; `#[allow(warnings)]`/`unsafe`; mengunduh model saat runtime; melayani byte/URL gambar; menyentuh Oracle/SSH; menurunkan `CONSTRAINTS.md`; `#[ignore]` pada tes; menggemakan teks mentah pada error/log.

---

## 10. Open Questions (Perlu Keputusan Owner Sebelum Phase 2 Plan)

1. **O1 — Arsitektur Hybrid Fusion (`C1` + `C6`):** Setuju memakai **1× RPC `query_batch`** (Leg A dense + Leg B BM25 ber-stopword ID/EN + Leg C `exact_tokens` Keyword) dengan **fusi RRF sisi Rust + gerbang admisi 2-kondisi** agar query OOD Indonesia tidak *false positive* dan kode seperti `ORA-01017` / `S_ORDER_X` tetap presisi?
2. **O2 — Konteks Embedding `max_length = 2048` (`C4`):** Setuju menaikkan `max_length` BGE-M3 dari `512` ke **`2048`** token (dan reranker `1024`) dengan *length-sorted batching* (`1..=2` untuk chunk panjang) agar ekor blok CLI/SQL `4800` karakter dan `asset_captions` tidak terpotong diam-diam?
3. **O3 — Sinkronisasi Stack & Registry (`ADR-003` + `O1`/`O2`/`I8`):**
   - **(a)** Setuju memakai `qdrant-client` langsung (melepas `rig-qdrant`) dan menjadikan `NoopReranker` default di CPU/dev (reranker aktif hanya di server GPU/CPU besar yang lolos `≤ 800 ms` p95), lalu menyinkronkan `DESIGN.md`, `PRD.md`, `ADR-003`, dan `spec/capability-map.md`?
   - **(b)** Setuju inventaris/daftar dokumen untuk Panel Admin (`PRD.md` FR-4.4) dipegang oleh PostgreSQL di Modul #3 sehingga Modul #2 fokus penuh sebagai *vector search & lifecycle engine*?
4. **O4 — Kalibrasi Ambang Produksi (`min_dense_cosine = 0.40`, `min_bm25_solo_score = 2.5`):** Nilai awal ini perlu dikalibrasi ulang begitu korpus SOP NCX ter-anonymize nyata tersedia dari Owner.

---

## 11. Out of Scope (Deferred)

- ColBERT multivector & vektor sparse BGE-M3; DBSF/Formula fusion tuning; HNSW/quantization tuning untuk korpus besar.
- Pencarian lintas-koleksi, penyimpanan bi-temporal Graphiti (Fase 2).
- Autentikasi/RBAC, daftar dokumen Panel Admin (PostgreSQL), pelayanan gambar & *Asset Review Gate*, `pg_advisory_xact_lock` multi-replica (Modul #3), dan UI (Modul #4).
- Kalibrasi ambang & pengukuran `Recall@5 ≥ 90%` pada SOP NCX nyata (menunggu data Owner).
