# Spec: Hybrid SOP Memory & Retrieval Engine (`crates/sop-memory-rag`) — V1 (100% Pure Rust)

- **Module ID:** `sop-memory-rag` (ref: [capability-map.md](capability-map.md))
- **Design Reference:** [DESIGN.md](../DESIGN.md) (Design 2.5 — [ADR-002](../docs/adr/ADR-002-internal-siebel16-oracle12c-zero-db-advisory-and-knowledge-automation.md) & [ADR-003](../docs/adr/ADR-003-pure-rust-backend-workspace.md))
- **PRD Reference:** [PRD.md](../PRD.md) (PRD 2.5 — FR-1 versioning, FR-2 hybrid retrieval)
- **Quality Contract:** [CONSTRAINTS.md](../CONSTRAINTS.md)
- **Empirical Basis:** [infra/HARDWARE-SIZING.md](../infra/HARDWARE-SIZING.md) §1b–§1c (Spike S2 & Spike S2b, diukur 2026-11-29 di `lightvela-vm`)
- **Upstream Contract:** [SPEC-sop-ingestion.md](SPEC-sop-ingestion.md) §6 (`sop_core::IngestResult`)
- **Status:** `Approved & Hardened (2026-11-29 — Spike S2/S2b Empirically Verified; Two-Pass Adversarial Audits Reconciled; Ready for Phase 2 Plan & TDD)`

---

## 1. Objective

Membangun crate **100% Pure Rust 2021** `crates/sop-memory-rag` yang mengonsumsi `sop_core::IngestResult` (keluaran Modul #1) dan menyediakan mesin indeks, versioning temporal, serta pencarian hibrida yang aman dan terukur untuk Modul #3 (`triage-engine`).

**Masalah nyata yang diselesaikan:**
1. **SOP basi tidak muncul (`Expired SOP Leakage = 0%`).** Revisi `v1 → v2` dokumen yang sama mengaktifkan `v2` dan menonaktifkan versi lebih lama secara aman dari *race condition* tanpa jendela *zero-active* dan tanpa kebangkitan versi basi (dengan syarat *retry* bila terjadi `Err(PartialUpsert)`).
2. **Kode error & pengenal teknis ketat ketemu presisi.** Spike S2b membuktikan `TokenizerType::Multilingual` memecah `ora-01017` menjadi `["ora", "01017"]` sehingga BM25 saja sempat menempatkan `ORA-12154` di peringkat #1. Solusinya: **Dense `bge-m3` INT8 + BM25 full-text Qdrant 1.20 (ber-stopword ID/EN tanpa membuang negasi) + Leg C `strict_tokens` terurut vektor dense** dalam 1× RPC `query_batch`, lalu fusi **RRF sisi Rust**.
3. **Akses fail-closed.** Setiap pencarian wajib membawa `caller_role` non-kosong ter-*trim* (`role_acl`), filter `is_active`, dan filter segmen (`EBIS`/`RETAIL`/`WIBS`/`GENERAL`); chunk tanpa ACL tidak pernah diindeks maupun dikembalikan.
4. **Gerbang `NoSopMatch` terkalibrasi (anti *false positive* stopword & anti-CLI OOD).** Berdasarkan Spike S2b (maks OOD Indonesia `0.494`, min in-domain `0.552`), query di luar domain seperti *"bagaimana cara memasak nasi goreng..."*, *"jadwal cuti tahunan"*, atau *"cara chmod file musik di laptop pribadi"* wajib menghasilkan `MatchStatus::NoSopMatch` (`hits = []`) agar Modul #3 mencatat *SOP-Gap*.
5. **Pertahanan berlapis Secret Scrubber.** Seluruh teks (`content`, `section_path`, `section_heading`, `asset_captions`, `lexical_text`, query, dan `title_text`) melewati `sop_core::scrub_secrets` sebelum embedding, upsert, pencarian, maupun logging (`tracing` & `SopMemoryError.message` tidak pernah menggemakan teks mentah).
6. **Sitasi & audit lengkap.** Setiap hasil membawa `doc_id`, `source_filename`, `segment`, `source_type`, `doc_version`, `chunk_index`, `valid_from`, `valid_until`, `is_active`, `content_sha256`, `section_path`, `section_heading`, `asset_ids`, dan `asset_captions` ter-scrub (PRD FR-2). **Byte/URL gambar tidak pernah dilayani Modul #2** (*Asset Review Gate* tetap tanggung jawab Modul #3).

**Batas tanggung jawab (Out of Module #2):**
- Parsing dokumen: Modul #1 (`crates/sop-ingestion`).
- Inventaris/daftar dokumen untuk Panel Admin (`PRD.md` FR-4.4), RBAC/login/JWT, *Asset Review Gate* & penyajian URL gambar, audit log, LLM, SSE, & multi-replica `pg_advisory_xact_lock`: **Modul #3 (`crates/triage-engine` + PostgreSQL 16 sebagai canonical document registry)**.
- UI: Modul #4 (`web/`). Bi-temporal graph (Graphiti): Fase 2.

---

## 2. Tech Stack & Keputusan Crate (Terverifikasi Compile & Runtime)

| Kebutuhan | Pilihan | Status Workspace & Verifikasi |
| :--- | :--- | :--- |
| Vector DB client | `qdrant-client = "1.20.0"` (gRPC `:6334`, target Qdrant `≥ 1.20.2`) | **Baru** — diverifikasi Spike S2 & S2b: `query_batch` (`QueryBatchPointsBuilder`), `with_vectors(true)`, `TextIndexParamsBuilder::bm25_scoring()`, `StopwordsSet`, `disabled_stemmer()`, `ScrollPointsBuilder::order_by(OrderByBuilder::new(...).direction(Direction::Desc))`, `count(CountPointsBuilder::new(...).exact(true))` |
| Embedder lokal | `fastembed = "7.8.0"` — `Bgem3Embedding` (`gpahal/bge-m3-onnx-int8`, dense `1024`) via `try_new_from_path` + `InitOptionsUserDefined::with_max_length` | **Baru** — Spike S2/S2b: `rustls-tls` compile PASS; query p95 `25.8 ms`; chunk 4.800 char di `max_length=1024` = `1.53 s` (`RSS 1.24 GB`) |
| Reranker lokal (opsional) | `fastembed::TextRerank` (`rozgo/bge-reranker-v2-m3`) via `try_new_from_user_defined(OnnxSource::File, ...)` | **Opsional** — `NoopReranker` default di CPU/dev; aktif hanya di server GPU / CPU besar yang lolos `≤ 800 ms` p95 |
| ID titik & run ID | `uuid = { version = "1", features = ["v4", "v5"] }` | **Baru** — UUIDv5 scoped `(doc_id, doc_version, chunk_id)` & UUIDv4 `ingest_run_id` |
| Logging terstruktur | `tracing = "0.1"` | **Baru** di workspace (bukan bawaan sebelumnya) |
| Regex & core | `regex`, `tokio`, `async-trait`, `serde`, `serde_json`, `schemars`, `thiserror`, `chrono`, `sop-core` | Sudah ada di workspace |

**Konfigurasi fitur `fastembed` (terverifikasi compile di Spike S2b):** `default-features = false`, fitur `["onnx", "ort-download-binaries-rustls-tls", "onig"]` — bebas `hf-hub`, bebas `image-models`, bebas `libssl-dev`. Untuk build benar-benar *air-gapped* tanpa internet saat kompilasi, alihkan ke `ort-load-dynamic` + pre-stage `libonnxruntime.so` terverifikasi checksum.

**Keputusan `rig-qdrant` (Disetujui Owner):** Modul ini memakai `qdrant-client 1.20.0` langsung (tanpa `rig-qdrant`, yang hanya mendukung dense satu-vektor) dan mengekspos trait async `SopRetriever` untuk dibungkus langsung oleh *tool* `rig-core` di Modul #3. Dokumen `DESIGN.md`, `PRD.md`, `ADR-003`, `capability-map.md`, `AGENTS.md`, dan `feature_list.json` telah disinkronkan.

**Pemuatan model, panjang konteks & konkurensi (hasil Spike S2b):**
- Model dimuat **100% dari disk lokal** (`LocalBgem3Config` / `LocalRerankerConfig`, nol unduhan runtime).
- **Default `LocalBgem3Config.max_length = 1024`** (rentang valid `1..=8192`; dapat dinaikkan ke `2048` di server GPU / RAM besar) dan `LocalRerankerConfig.max_length = 1024`. Alasan empiris Spike S2b di 2 vCPU: pada chunk 4.800 char, `max_length = 1024` (`batch = 1`) memakan **`1.53 s` / `1.24 GB` RSS**, sedangkan `2048` (`batch = 2`) melonjak ke **`9.22 s` / `2.76 GB` RSS**.
- **Peringatan heuristik panjang chunk:** Karena `fastembed` tidak mengekspos jumlah token internal dan kita tidak menambah dependensi `tokenizers`, `QdrantSopStore::upsert_ingest_result` (yang memiliki `chunk_id`) mencatat `tracing::warn!(chunk_id, char_len, max_length)` bila `lexical_text.chars().count() > max_length * 3` (**tanpa teks mentah**).
- **Konkurensi & pemisahan timeout:** Instance ONNX dibungkus **`Arc<tokio::sync::Mutex<_>>`**. Pemanggil mengambil **`lock_owned()` sebelum `tokio::task::spawn_blocking`** di bawah timeout terpisah: `query_timeout_ms` (default **`5_000 ms`**) untuk chat dan `ingest_batch_timeout_ms` (default **`60_000 ms`**) untuk batch ingestion. *(Catatan: timeout membatalkan `JoinHandle`, bukan thread OS ONNX; pemisahan timeout + pembatasan konkurensi ingestion di Modul #3 mencegah kelaparan lock).*
- Saat ingestion, chunk diurutkan menurut panjang karakter; chunk `> 1500` char dipaksa **`batch_size = 1`** agar tidak memicu padding kuadratik $O(B \cdot L^2)$ dan menjaga RSS tetap datar.

---

## 3. Qdrant Collection Schema & Protokol Versioning Temporal

### 3.1 Koleksi & indeks payload (`ensure_collection()`, idempoten)
- Nama koleksi: `SopMemoryConfig.collection` (default `sop_chunks_v1`).
- Named vector `"dense"`: dimensi `1024`, `Distance::Cosine`.
- **Idempotensi penuh (anti deadlock partial-init):**
  1. Jika koleksi belum ada, buat koleksi dengan named vector `"dense"` (`1024`, `Cosine`).
  2. Jika koleksi sudah ada, verifikasi bahwa `"dense"` berdimensi `1024` **dan** `Distance::Cosine`; ketidakcocokan → `SCHEMA_MISMATCH`.
  3. Untuk setiap indeks payload di bawah: jika belum ada, buat dengan `wait = true`; jika sudah ada dengan tipe/parameter tidak kompatibel → `SCHEMA_MISMATCH`.
  4. *(Kebijakan migrasi)* Perubahan daftar `StopwordsSet` di masa depan wajib memakai koleksi berversi baru (mis. `sop_chunks_v2` + Qdrant alias), bukan menimpa indeks `sop_chunks_v1` secara diam-diam.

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
| `strict_tokens` | `Keyword` | array pengenal teknis **ketat** huruf kecil (error code, tabel Siebel/NCX, path sistem) |
| `lexical_text` | `Text` (`TokenizerType::Multilingual`, `lowercase(true)`, custom ID/EN `StopwordsSet` **tanpa negasi**, `disabled_stemmer()`, `bm25_scoring()`) | terverifikasi Spike S2b di Qdrant `1.20.2` (query 100% stopword mengembalikan `Ok(0 hits)`) |

**Daftar stopword kustom `lexical_text` (tanpa negasi — `tidak`, `belum`, `not`, `gagal`, `error` TETAP dipertahankan untuk troubleshooting):**
- Indonesia: `yang`, `dan`, `di`, `ke`, `dari`, `untuk`, `pada`, `dengan`, `cara`, `bagaimana`, `ini`, `itu`, `adalah`, `atau`, `bisa`, `dapat`, `apa`, `kenapa`, `mengapa`, `siapa`, `kapan`, `dimana`, `jika`, `bila`, `kalau`, `agar`, `supaya`, `sebagai`, `oleh`, `dalam`, `akan`, `sudah`, `telah`, `harus`, `perlu`, `saat`, `ketika`, `tentang`, `saya`, `kami`, `kita`, `anda`, `mereka`, `ada`, `juga`, `hanya`, `lebih`, `sangat`, `ya`, `nya`.
- Inggris: `the`, `a`, `an`, `is`, `are`, `was`, `were`, `be`, `been`, `to`, `of`, `in`, `for`, `on`, `with`, `at`, `by`, `from`, `as`, `it`, `this`, `that`, `or`, `and`, `how`, `what`, `why`, `when`, `where`, `can`, `do`, `does`, `if`.

### 3.2 Payload per titik, `strict_tokens` & Point ID
- Field tersimpan: `chunk_id`, `chunk_index`, `doc_id`, `source_filename`, `source_file_sha256`, `segment`, `source_type`, `doc_version`, `is_active`, `valid_from`, `valid_until` (RFC3339 atau `null`), `role_acl`, `section_path`, `section_heading`, `content`, `has_code_or_cli`, `oversized_atomic_split`, `asset_ids`, `asset_captions`, `content_sha256`, `lexical_text`, `strict_tokens`, `ingest_run_id`.
- **Scrub & hash ulang:** `content`, `section_heading`, `section_path`, dan `asset_captions` di-scrub lewat `sop_core::scrub_secrets`; `content_sha256` dihitung ulang dengan `sop_core::sha256_text(&scrubbed_content)`.
- **`lexical_text`:** `format!("{}\n{}\n{}", section_path.join(" > "), scrubbed_content, scrubbed_captions.join("\n"))`. Vektor dense dihitung dari `lexical_text` yang sama.
- **`strict_tokens` (pengenal teknis ber-spesifisitas tinggi saja — *case-insensitive* `(?i)`, dinormalisasi huruf kecil, diprioritaskan sebelum batas 64 token/chunk):**
  1. **Prioritas 1 — Kode error Oracle/Siebel:** `(?i)\bORA-\d{4,5}\b`, `(?i)\bSBL-[A-Z]{3}-\d{5}\b`
  2. **Prioritas 2 — Nama tabel Siebel/NCX:** `(?i)\b(?:S|CX|EIM)_[A-Z0-9_]{2,}\b`
  3. **Prioritas 3 — Path konfigurasi/biner server:** `(?i)(?:^|[\s"'(\[=`])(/(?:opt|etc|var|usr)/[a-zA-Z0-9_./-]+)` (pangkas tanda baca ujung `.`, `,`, `;`, `)`, `]`, `/`) — berpartisipasi di Leg C & RRF, namun **hanya Prioritas 1–2** (`ORA-*`/`SBL-*`/`S_*`/`CX_*`/`EIM_*`) yang mendapat bypass `min_dense_cosine` tanpa syarat (Prioritas 3 tetap memerlukan `dense_cosine >= min_lexical_floor_cosine` agar path umum seperti `/etc/hosts` tidak membobol `NoSopMatch`).
  - *Bukan `strict_tokens`:* kata/perintah CLI umum (`chmod`, `chown`, `openssl`, `sqlplus`, `systemctl`, flag `-f`/`-v`) **tidak** masuk `strict_tokens` agar query OOD seperti *"cara chmod file musik di laptop pribadi"* tidak pernah membobol `NoSopMatch`; kata-kata tersebut tetap ditangani oleh BM25 + Dense.
- **Point ID (tercakup per dokumen & versi):** `Uuid::new_v5(&CHUNK_POINT_NAMESPACE, format!("{}\0{}\0{}", doc_id, doc_version, chunk_id).as_bytes())`.

### 3.3 Protokol upsert zero-downtime & anti-race (`upsert_ingest_result`)
1. **Validasi input ketat (fail-closed, sebelum lock/Qdrant):**
   - `opts.batch_size == 0` → `INVALID_ARGUMENT`.
   - `metadata.doc_id.is_empty()` atau `metadata.doc_id != metadata.doc_id.trim()` → `INVALID_CHUNK`.
   - `!metadata.is_active` atau `metadata.valid_until.is_some()` → `INVALID_CHUNK`.
   - `result.chunks.is_empty()` → `INVALID_CHUNK`.
   - Tiap chunk: `chunk_id.is_empty()` atau `chunk_id != chunk_id.trim()`, `content.trim().is_empty()`, `!chunk.is_active`, `chunk.valid_until.is_some()`, `doc_id`/`doc_version`/`segment`/`source_type` tidak sama dengan `metadata`, `asset_ids.len() != asset_captions.len()`, atau `chunk_id` duplikat → `INVALID_CHUNK`.
   - Tiap chunk: `role_acl.is_empty()` atau ada entri `r.is_empty() || r != r.trim()` → `INVALID_ROLE_ACL`.
2. **Akuisisi per-`doc_id` async lock (eviction otomatis via `Weak` + tombstone cleanup):** `QdrantSopStore` memegang `Mutex<HashMap<String, Weak<tokio::sync::Mutex<()>>>>` dan memanggil `map.retain(|_, w| w.strong_count() > 0)` saat akuisisi lock untuk menserialisasi mutasi dokumen yang sama dalam satu proses tanpa pertumbuhan *tombstone* tak terbatas. *(Multi-replica di Modul #3 wajib menambah PostgreSQL `pg_advisory_xact_lock(hash(doc_id))`.)*
3. **Guard urutan versi (di dalam lock):** baca `max_known_version(doc_id)` (`scroll` dengan `order_by("doc_version", Direction::Desc)`, `limit = 1`, lintas titik aktif maupun terarsip). Bila `Some(max_v)` dan `metadata.doc_version < max_v` dan `!opts.allow_version_rollback` → `STALE_VERSION_REJECTED`.
4. **Scrub, `strict_tokens`, warning heuristik, & Embed:** scrub seluruh field (§3.2), hasilkan `run_id = Uuid::new_v4().to_string()`, catat `tracing::warn!` bila `lexical_text.chars().count() > max_length * 3`, urutkan menurut panjang & embed per batch (`batch_size = 1` untuk chunk `> 1500` char) di bawah `ingest_batch_timeout_ms` + validasi dimensi & `is_finite()`.
5. **Upsert titik versi baru (`wait = true`):** simpan dengan `is_active = true`, `valid_from = metadata.valid_from`, `valid_until = null`, `ingest_run_id = run_id`.
6. **Hitung & nonaktifkan versi lain (`wait = true`):**
   - Filter: `!opts.allow_version_rollback` → `doc_id == X AND is_active == true AND doc_version < new_ver`; rollback eksplisit → `doc_id == X AND is_active == true AND NOT doc_version == new_ver`.
   - Hitung dengan `count(exact = true)` lalu `set_payload` (`wait = true`): `is_active = false`, `valid_until = Utc::now().max(metadata.valid_from).to_rfc3339()`.
   - Kegagalan di langkah 6 mengembalikan **`Err(SopMemoryError { code: PartialUpsert, partial_report: Some(...), .. })`**.
7. **Hitung & hapus chunk yatim versi sama O(1) (`wait = true`):**
   - Filter: `doc_id == X AND doc_version == new_ver AND NOT ingest_run_id == run_id`.
   - Hitung dengan `count(exact = true)` lalu `delete_points` (`wait = true`).
   - Kegagalan di langkah 7 mengembalikan **`Err(SopMemoryError { code: PartialUpsert, partial_report: Some(...), .. })`**.
8. Kembalikan `Ok(UpsertReport { points_upserted, points_deactivated, points_pruned })`. Operasi idempoten; **catatan:** bila pemanggil menerima `Err(PartialUpsert)` pada langkah 6, pemanggil (Modul #3) wajib melakukan *retry* agar jaminan `Expired SOP Leakage = 0%` pulih penuh.

### 3.4 Arsip dokumen, `active_version`, & `health_check`
- `archive_document(doc_id, archived_at)`: tolak `doc_id.is_empty() || doc_id != doc_id.trim()` (`INVALID_ARGUMENT`), akuisisi per-`doc_id` lock, `count(exact = true)` pada `doc_id == X AND is_active == true`, lalu `set_payload` (`wait = true`) → `is_active = false`, `valid_until = archived_at.to_rfc3339()`.
- `active_version(doc_id)`: tolak `doc_id.is_empty() || doc_id != doc_id.trim()` (`INVALID_ARGUMENT`), jalankan `scroll` dengan `doc_id == X AND is_active == true`, `order_by("doc_version", Direction::Desc)`, `limit = 1` → deterministik `MAX(doc_version)`.
- `health_check()`: verifikasi konektivitas gRPC Qdrant + keberadaan koleksi target.

---

## 4. Hybrid Search, Filter Wajib & Gerbang `NoSopMatch`

### 4.1 Alur (1× RPC `query_batch`, Semua Leg Terurut Semantik, `VectorsSelector(["dense"])` di Leg B)
```text
SearchRequest ─► validasi + scrub(query) ─► extract_strict_tokens(query) + embed(query) [query_timeout_ms]
 ─► Qdrant 1× RPC `query_batch` (filter keamanan F wajib dipasang di SETIAP leg):
      Leg A (Dense):  Query::new_nearest(q_vec), using "dense", filter F, with_payload=true, limit P
      Leg B (BM25):   Query::new_text(query), using "lexical_text", filter F, with_payload=true,
                      with_vectors=VectorsSelector(["dense"]), limit P   ← ekstrak named vector "dense" tanpa .unwrap()
      Leg C (Strict): HANYA jika query punya strict_tokens (ORA-*/SBL-*/S_*/CX_*/path):
                      Query::new_nearest(q_vec), using "dense", filter (F AND strict_tokens match any),
                      with_payload=true, limit P   ← terurut dense cosine, TIDAK PERNAH urutan UUID!
 ─► Untuk kandidat BM25-only (tidak muncul di top-P Leg A): hitung cosine eksak di Rust terhadap q_vec dari vektor "dense" Leg B (~0.01 ms)
 ─► Fusi RRF sisi Rust pada composite key `(doc_id, doc_version, chunk_id)` (k = config.rrf_k, default 60.0) + simpan (dense_cosine, bm25_score, strict_domain_id_hit)
 ─► Gerbang admisi dasar §4.3 (SELALU jalan sebelum rerank!)
 ─► Jika reranker.is_enabled(): cek fail-closed `min_rerank_score.is_some()` + rerank ≤ rerank_candidates (validasi is_finite()) + filter >= min_rerank_score
 ─► Dedup composite key `(doc_id, doc_version, chunk_id)` + highest-version collapse (hanya saat include_inactive == false)
 ─► Potong ke top_k ─► SearchResponse { status: Matched | NoSopMatch, hits }
```
`P = max(20, top_k × 4)` untuk `search()`.

### 4.2 Filter wajib (fail-closed)
- `query.trim().is_empty()` → `EMPTY_QUERY`.
- `caller_role.is_empty() || caller_role != caller_role.trim()` → `INVALID_ROLE_ACL`.
- `include_inactive == true` saat `caller_role != "admin_sop"` → `UNAUTHORIZED_INACTIVE_ACCESS`.
- `is_active == true` (kecuali `caller_role == "admin_sop"` dan `include_inactive == true`).
- `role_acl` mengandung `caller_role`.
- Segmen: `segment == Some(s)` dan `include_general == true` (default) → `segment ∈ {s, GENERAL}`; `include_general == false` → `segment == s`; `segment == None` → semua segmen.
- `source_type`: opsional (`sop` / `domain_pack`).
- `top_k`: di-*clamp* ke `1..=20`.

### 4.3 Gerbang admisi `NoSopMatch` (terkalibrasi Spike S2b, anti-bypass)
1. **Gerbang dasar (SELALU dijalankan sebelum reranker):** kandidat lolos hanya jika memenuhi minimal satu syarat:
   - `dense_cosine >= config.min_dense_cosine` (default **`0.52`** — Spike S2b: maks OOD Indonesia = `0.494`, min in-domain = `0.552`), **ATAU**
   - `strict_domain_id_hit == true` (kecocokan eksak pada pengenal domain **Prioritas 1–2** `ORA-*`/`SBL-*`/`S_*`/`CX_*`/`EIM_*` — bukan kata CLI umum maupun path OS generik seperti `/etc/hosts`!), **ATAU**
   - `bm25_score >= config.min_bm25_solo_score` (default **`3.0`**) **DAN** `dense_cosine >= config.min_lexical_floor_cosine` (default **`0.45`**) *(berkat `VectorsSelector(["dense"])` di Leg B, kandidat BM25-only tetap punya `dense_cosine` eksak sehingga tidak pernah gugur semu pada korpus besar!)*.
2. **Gerbang reranker (saat `reranker.is_enabled() == true`):**
   - Ditegakkan keras pada konstruktor fallible **`HybridRetriever::new(...) -> Result<Self, SopMemoryError>`** (wajib memanggil `config.validate_for_reranker(reranker.is_enabled())?`) **dan** cek *fail-closed* tambahan di `search()` (`Err(INVALID_ARGUMENT)` bila `reranker.is_enabled() && min_rerank_score.is_none()`) — mustahil ada bypass `None`!
   - `LocalOnnxReranker` (`fastembed::TextRerank`) menghasilkan skor *raw logit* (`f32`, tak terbatas, positif = relevan, negatif = tidak relevan; titik awal kalibrasi `0.0` di GPU). Kandidat dengan `score < th` dibuang.
3. Jika 0 kandidat tersisa → `SearchResponse { status: MatchStatus::NoSopMatch, hits: vec![] }`.
4. *Catatan kalibrasi:* Nilai awal `0.52` / `3.0` / `0.45` terkalibrasi pada Spike S2b (10 OOD vs 10 in-domain NCX + live Qdrant `1.20.2`) dan wajib diverifikasi ulang pada korpus SOP nyata ter-anonymize dari Owner.

### 4.4 Dedup & kontrol versi di sisi pencarian
- Deduplikasi dan akumulasi RRF memakai **composite key `(doc_id, doc_version, chunk_id)`** (konsisten dengan cakupan Point ID di §3.2 — mencegah kolisi lintas versi/dokumen bila pemanggil memakai `chunk_id` non-berversi).
- **Hanya saat `req.include_inactive == false`:** per `doc_id`, pertahankan **seluruh** chunk milik `max_doc_version(doc_id)` dan buang chunk ber-`doc_version` lebih rendah. Saat `include_inactive == true` (`admin_sop`), seluruh versi (`v1` & `v2`) tetap dikembalikan.

### 4.5 Deteksi kemungkinan revisi (PRD FR-1)
`find_similar_active_documents(caller_role, title_text, segment, limit)`:
- Hanya `caller_role == "admin_sop"`, selain itu → `UNAUTHORIZED`.
- `title_text.trim().is_empty()` → `EMPTY_QUERY`; `title_text` di-scrub lewat `sop_core::scrub_secrets`.
- `limit == 0` → `Ok(vec![])`; `limit > 20` → di-*clamp* ke `20`.
- Menjalankan pencarian hybrid pada titik `is_active == true`, `source_type == sop`, `role_acl` mengandung `admin_sop`, dan filter segmen (`include_general = true`) dengan **`P = max(40, limit * 8)`** (mencegah 1 dokumen multi-chunk mendominasi seluruh pool) + gerbang admisi §4.3.
- Dikelompokkan **per `doc_id`** (pertahankan skor tertinggi per dokumen) lalu dipotong ke `limit`, mengembalikan `Vec<SimilarDocCandidate>` (memuat `segment` agar Panel Admin tahu apakah kandidat berasal dari segmen sama atau `GENERAL`).

### 4.6 Batas keamanan tambahan
- Hasil hanya membawa `asset_ids` + `asset_captions` ter-scrub (**tidak ada URL/byte gambar**).
- Query & `title_text` di-scrub sebelum embed, query, dan log; `SopMemoryError.message` dan `tracing` **tidak pernah** memuat teks mentah atau `api_key`.

---

## 5. Public Rust API (`crates/sop-memory-rag/src/lib.rs`)

Seluruh DTO/enum publik wajib `#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]` (kecuali `SopMemoryConfig` dengan `Debug` manual meredaksi `api_key`).

```rust
use chrono::{DateTime, Utc};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::num::NonZeroU32;
use std::path::PathBuf;

#[async_trait::async_trait]
pub trait DenseEmbedder: Send + Sync {
    fn dimension(&self) -> usize;
    fn max_length(&self) -> usize;
    async fn embed(&self, texts: &[String]) -> Result<Vec<Vec<f32>>, SopMemoryError>;
}

#[async_trait::async_trait]
pub trait Reranker: Send + Sync {
    /// `false` untuk `NoopReranker`; `true` untuk reranker aktif (`LocalOnnxReranker`).
    fn is_enabled(&self) -> bool;
    /// Mengembalikan skor sejajar dengan `documents` (lebih besar = lebih relevan; semua wajib `is_finite()`).
    /// Untuk `LocalOnnxReranker` (`fastembed::TextRerank`), skor berupa raw cross-encoder logit.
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
    pub api_key: Option<String>,          // opsional; manual Debug mencetak "<REDACTED>"
    pub collection: String,               // default "sop_chunks_v1"
    pub min_dense_cosine: f32,            // default 0.52 (Spike S2b), valid [-1.0, 1.0]
    pub min_lexical_floor_cosine: f32,    // default 0.45 (Spike S2b + live Qdrant 1.20.2), valid [-1.0, 1.0]
    pub min_bm25_solo_score: f32,         // default 3.0  (Spike S2b), valid >= 0.0
    pub rrf_k: f32,                       // default 60.0, valid > 0.0
    pub min_rerank_score: Option<f32>,    // None saat NoopReranker; WAJIB Some(finite) saat reranker aktif
    pub rerank_candidates: usize,         // default 10, clamp 1..=20
    pub query_timeout_ms: u64,            // default 5_000, valid > 0
    pub ingest_batch_timeout_ms: u64,     // default 60_000, valid > 0
}
// impl SopMemoryConfig {
//   pub fn validate(&self) -> Result<(), SopMemoryError> { ... }
//   pub fn validate_for_reranker(&self, reranker_enabled: bool) -> Result<(), SopMemoryError> { ... }
// }

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct LocalBgem3Config {
    pub model_path: PathBuf,
    pub tokenizer_dir: PathBuf,
    pub max_length: usize, // default 1024 (Spike S2b), valid 1..=8192
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct LocalRerankerConfig {
    pub model_path: PathBuf,
    pub tokenizer_dir: PathBuf,
    pub max_length: usize, // default 1024, valid 1..=8192
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, JsonSchema)]
pub struct UpsertOptions {
    pub batch_size: usize,            // default 8 (chunk > 1500 char dipaksa 1); 0 -> INVALID_ARGUMENT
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
    pub include_general: bool,  // default true
    pub source_type: Option<sop_core::SourceType>,
    pub top_k: usize,           // default 5, clamp 1..=20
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
    pub segment: sop_core::SopSegment,
    pub doc_version: NonZeroU32,
    pub valid_from: DateTime<Utc>,
    pub score: f32,
}

// Fallible constructors (wajib menegakkan validasi config — mustahil bypass di runtime):
// impl<T: QdrantTransport, E: DenseEmbedder> QdrantSopStore<T, E> {
//     pub fn new(config: SopMemoryConfig, transport: Arc<T>, embedder: Arc<E>) -> Result<Self, SopMemoryError> {
//         config.validate()?; ...
//     }
// }
// impl<T: QdrantTransport, E: DenseEmbedder, R: Reranker> HybridRetriever<T, E, R> {
//     pub fn new(config: SopMemoryConfig, transport: Arc<T>, embedder: Arc<E>, reranker: Arc<R>) -> Result<Self, SopMemoryError> {
//         config.validate_for_reranker(reranker.is_enabled())?; ...
//     }
// }
```

**Error contract (`crates/sop-memory-rag/src/error.rs`):**
`SopMemoryError { pub code: SopMemoryErrorCode, pub message: String, pub partial_report: Option<PartialUpsertReport> }` (`thiserror`), dengan `SopMemoryErrorCode` ber-`SCREAMING_SNAKE_CASE` (`Serialize`, `Deserialize`, `JsonSchema`):
`INVALID_ARGUMENT`, `INVALID_CHUNK`, `INVALID_ROLE_ACL`, `EMPTY_QUERY`, `UNAUTHORIZED`, `UNAUTHORIZED_INACTIVE_ACCESS`, `STALE_VERSION_REJECTED`, `PARTIAL_UPSERT`, `SCHEMA_MISMATCH`, `EMBEDDING_FAILED`, `RERANK_FAILED`, `QDRANT_UNAVAILABLE`, `MODEL_LOAD_FAILED`.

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

---

## 7. Workspace Structure

```text
crates/sop-memory-rag/
├── Cargo.toml
├── src/
│   ├── lib.rs         # re-export API publik
│   ├── error.rs       # SopMemoryError, SopMemoryErrorCode, PartialUpsertReport
│   ├── models.rs      # DTO, SopMemoryConfig::validate() & manual Debug
│   ├── tokens.rs      # ekstraksi strict_tokens ((?i) + prioritas), stopword ID/EN (tanpa negasi), lexical_text, cosine()
│   ├── embedder.rs    # DenseEmbedder, LocalBgem3Embedder (tokio::sync::Mutex + spawn_blocking)
│   ├── reranker.rs    # Reranker (is_enabled), NoopReranker, LocalOnnxReranker
│   ├── transport.rs   # thin QdrantTransport trait + QdrantGrpcTransport (qdrant-client 1.20.0)
│   ├── store.rs       # QdrantSopStore<T, E>: schema, Weak per-doc_id lock, versioning, arsip, health_check
│   └── engine.rs      # HybridRetriever<T, E, R>: query_batch, Leg B cosine, Rust RRF, NoSopMatch gate, similar docs
└── tests/
    ├── validation_test.rs     # config validate (incl. reranker+None), untrimmed doc_id/role_acl, strict_tokens (?i)/priority, scrub, error redaction (offline)
    ├── versioning_test.rs     # QdrantSopStore nyata + FakeTransport: urutan, lock konkurensi, rollback, PartialUpsert, pruning O(1) (offline)
    ├── retrieval_gate_test.rs # HybridRetriever nyata + FakeTransport: filter fail-closed, BM25-only vector cosine, strict_tokens vs generic CLI OOD, stopword NoSopMatch, collapse versi, offline retrieval_recall >= 90%
    ├── qdrant_live_test.rs    # Qdrant 1.20.2 nyata (teardown guard, 10 OOD ID + all-stopword + chmod OOD, near-collision ora-01017 vs ORA-12154 & S_ORDER_X vs S_ORDER, negasi "tidak bisa login", v1->v2, live retrieval_recall)
    └── embedder_live_test.rs  # LocalBgem3Embedder (dim 1024, max_length 1024, 4800-char chunk, INT8 repeat >= 0.9999 & cross-batch >= 0.98)
```

---

## 8. Testing Strategy

- **Offline (`cargo test --workspace`, nol jaringan/Qdrant/model, target ≥ 80% `llvm-cov`):** seluruh logika produksi `QdrantSopStore`, `HybridRetriever`, `tokens`, dan `models` diuji langsung lewat trait tipis `QdrantTransport` + `FakeTransport` (menjaga margin coverage di atas 80%). Mencakup seluruh skenario validasi, konstruktor fallible `new()`, *race* upsert konkuren, `PartialUpsert`, BM25-only cosine via `VectorsSelector(["dense"])`, Leg C vector-ranked `strict_tokens`, penolakan OOD `chmod`/`/etc/hosts`/`nasi goreng`, dedup composite key `(doc_id, doc_version, chunk_id)` pada `include_inactive = true`, reranker aktif + `min_rerank_score: None` → `INVALID_ARGUMENT`, serta `retrieval_recall` offline (Recall@5 ≥ 90%).
- **Live Qdrant (`qdrant_live_test.rs`, gerbang `QDRANT_TEST_URL`, teardown guard per-koleksi `test_sop_<uuid>`, bukan `#[ignore]`):** memverifikasi seluruh perilaku nyata di Qdrant `1.20.2` termasuk all-stopword query (`Ok(0 hits)`), negasi `"tidak bisa login"`, near-collision `ora-01017` vs `ORA-12154` & `S_ORDER_X` vs `S_ORDER`, 10 OOD Indonesia → `NoSopMatch`, `v1 → v2` zero leakage, `role_acl`, dan `retrieval_recall` live.
- **Model Lokal (`embedder_live_test.rs`, gerbang `SOP_BGE_M3_DIR`):** memverifikasi pemuatan offline `bge-m3` INT8 (`max_length = 1024`), dimensi `1024`, chunk 4.800 char, determinisme berulang (`cosine >= 0.9999`), dan stabilitas INT8 lintas ukuran batch (`cosine >= 0.98`).

---

## 9. Success Criteria & Boundaries

1. **Zero Expired SOP Leakage & Race-Safe Versioning:** `v1 → v2` dan upsert konkuren tidak meninggalkan 0 versi aktif maupun membangkitkan versi basi; kegagalan parsial selalu `Err(PartialUpsert)` (dan 0% leakage pulih penuh setelah *retry*).
2. **Fail-Closed Access:** 0 chunk tanpa/dengan `role_acl` tak cocok dikembalikan; filter terpasang di setiap leg `query_batch`; non-admin ditolak untuk `include_inactive` & `find_similar_active_documents`.
3. **Presisi Hybrid & Pengenal Ketat:** `ora-01017` menang atas `ORA-12154`, `S_ORDER_X` menang atas `S_ORDER`, negasi `"tidak bisa login"` terjawab tepat, dan BM25-only recall pada korpus > 20 chunk tetap hidup berkat `VectorsSelector(["dense"])`.
4. **`NoSopMatch` Tahan Stopword & CLI OOD:** query OOD Bahasa Indonesia (*"nasi goreng"*, *"cuti tahunan"*, *"BPJS"*, *"chmod file musik"*, *"/etc/hosts"*) → `MatchStatus::NoSopMatch` (`hits = []`); reranker aktif tanpa `min_rerank_score` ditolak keras di `HybridRetriever::new()` & `search()`.
5. **Secret Hygiene:** 0 kredensial di payload Qdrant, input embedder, `api_key` `Debug`, error message, atau log.
6. **Latensi:** `embed + hybrid` p95 ≤ 800 ms (baseline Spike S2: `28.6 ms` p95 untuk 2-leg 539-char di 2 vCPU; 3-leg `query_batch` pada `max_length = 1024` diverifikasi ulang di `qdrant_live_test.rs`); reranker hanya diaktifkan bila terukur lolos target yang sama.
7. **Air-Gapped & Zero-DB:** 100% pemuatan model dari disk lokal (`rustls-tls`, nol `hf-hub`); nol crate Oracle/SSH (`zero_db_policy`).
8. **Quality Gates:** `cargo fmt --check`, `cargo clippy -D warnings`, `cargo test --workspace`, `cargo llvm-cov --workspace --fail-under-lines 80`, `gitleaks` PASS.

**Boundaries**
- **Always:** `wait = true` pada tulis; `Weak` per-`doc_id` lock + `retain` cleanup; filter keamanan di setiap leg `query_batch`; `Query::new_nearest` pada Leg C; `VectorsSelector(["dense"])` pada Leg B; konstruktor fallible `new()`; composite key `(doc_id, doc_version, chunk_id)` untuk RRF/dedup; scrub sebelum embed/upsert/query/log; validasi `is_finite()` & untrimmed input.
- **Ask first:** menambah dependensi di luar §2; mengubah skema koleksi; mengaktifkan reranker secara default; mengubah ambang produksi `NoSopMatch`.
- **Never:** `.unwrap()`/`.expect()` pada input/respons eksternal; `#[allow(warnings)]`/`unsafe`; mengunduh model saat runtime; melayani byte/URL gambar; menyentuh Oracle/SSH; menurunkan `CONSTRAINTS.md`; `#[ignore]` pada tes; menggemakan teks mentah pada error/log.

---

## 10. Out of Scope (Deferred)

- ColBERT multivector & vektor sparse BGE-M3; DBSF/Formula fusion tuning; HNSW/quantization tuning untuk korpus besar.
- Pencarian lintas-koleksi, penyimpanan bi-temporal Graphiti (Fase 2).
- Autentikasi/RBAC, daftar dokumen Panel Admin (PostgreSQL), pelayanan gambar & *Asset Review Gate*, `pg_advisory_xact_lock` multi-replica (Modul #3), dan UI (Modul #4).
- Kalibrasi akhir ambang `NoSopMatch` & pengukuran `Recall@5 ≥ 90%` pada SOP NCX nyata ter-anonymize (menunggu data Owner).
