# Hardware Sizing & On-Prem Deployment Guide (`infra/HARDWARE-SIZING.md`)

Panduan sizing server internal kantor (100% *intranet / on-prem first*) untuk menjalankan **NCX Triage & Internal Autonomous AI (Design 2.5 — 100% Pure Rust)** bagi tim operasional **Siebel 16 + Oracle 12c**.

> [!IMPORTANT]
> PC pengembangan lokal (`AMD Ryzen 5 5500U`, `16 GB RAM`, tanpa GPU NVIDIA) **hanya untuk development & unit test Modul #1–#4**. Untuk melayani user sekantor secara paralel (*concurrent chat + hybrid RAG*), deploy ke server/VM intranet mengikuti **Official CPU-Only Production Profile (No GPU Required)** di bawah ini; upgrade GPU (`vLLM`) bersifat **opsional** untuk kecepatan lebih tinggi dan **bukan** blocker Go-Live.

---

## 1. Official CPU-Only Production Profile (No GPU Required)

Sesuai kesepakatan Owner untuk deployment on-prem **tanpa GPU**, seluruh stack (`triage-api`, `triage-automation`, `hermes-eval-daemon`, PostgreSQL 16, Qdrant `v1.20.2`, `bge-m3-onnx-int8`, dan `llama-server` CPU GGUF) berjalan penuh di server CPU intranet dengan **0 dependensi GPU** dan **0 egress internet**.

| Profil CPU-Only | Kapasitas User | Spesifikasi Server | Konfigurasi Inference (`llama-server` CPU) & Env | Performa Terukur / Ekspektasi |
| :--- | :---: | :--- | :--- | :--- |
| **Pilot / Small Team** *(Verified Baseline)* | 1 – 3 user | **2–4 vCPU AVX-512**, **8 GB RAM**, SSD 50+ GB | Model: `Qwen3-1.7B-Q8_0.gguf` (`--n-predict 640`)<br>Env `triage.env`: `TRIAGE_MAX_COMPLETION_TOKENS=640`, `TRIAGE_CONTEXT_WINDOW_TOKENS=4096`<br>Reranker: `NoopReranker` (default CPU) | Baseline terverifikasi di `lightvela-vm`: **`~8 tok/s`**, **`28–84s/turn`**, **`16/16` live turns PASS** |
| **Full Office Multi-User** *(Recommended No-GPU)* | 5 – 15 user serentak | **8–16 vCPU AVX-512** (mis. Intel Xeon / AMD EPYC), **16–32 GB RAM**, NVMe SSD 200+ GB | `llama-server --threads <half-cores> --parallel 2..4 --ctx-size 8192 --cache-reuse 256 --n-predict 640 --metrics`<br>Model: `Qwen3-1.7B-Q8_0.gguf` (atau GGUF terverifikasi serupa) | Ekspektasi **`~10–20s/turn`** dengan slot paralel 2–4 user tanpa antrean panjang |

> [!TIP]
> Gunakan `--threads <half-cores>` (jumlah core fisik/setengah vCPU, mis. `--threads 8` pada 16 vCPU) agar *thread contention* minimal dan `triage-api` + `bge-m3` INT8 + PostgreSQL + Qdrant tetap memiliki headroom CPU yang stabil. Pantau slot paralel dan throughput melalui endpoint `/metrics` `llama-server` di loopback.

---

## 1a. Optional GPU Upgrade Tiers (Future Speed Tier — Not a Go-Live Blocker)

> [!NOTE]
> Upgrade GPU di bawah ini (`vLLM` + adapter **`mo-ncx-qwen3-grpo-run2-lora.zip`**) adalah **tier kecepatan opsional di masa depan** (target **`TTFT <= 3.0s`** dan *always-on Vision*), **BUKAN syarat / blocker Go-Live**. Sistem dapat Go-Live dan melayani operasional harian penuh menggunakan profil CPU-Only pada §1.

| Tier Opsional (GPU) | Kapasitas User Kantor | Spesifikasi Minimum Server | Model Lokal yang Dijalankan (`vLLM` / `mistral.rs`) | Catatan Operasional |
| :--- | :---: | :--- | :--- | :--- |
| **GPU Tier A — Speed Upgrade** *(Opsional)* | 5 – 15 user aktif | **1× GPU 24 GB VRAM** (RTX 3090 / RTX 4090 / NVIDIA L4 / A10G), CPU 8–16 core, **32–64 GB RAM**, NVMe SSD 500 GB | **LLM:** `vLLM` + `mo-ncx-qwen3-grpo-run2-lora.zip` (atau `Qwen3-14B` AWQ/FP8, ~10–14 GB VRAM)<br>**Embed & Reranker:** `BAAI/bge-m3` + `bge-reranker-v2-m3` (CPU atau ~3 GB VRAM)<br>**Vision (on-demand saat admin upload SOP):** `Qwen2.5-VL-7B` | **TTFT ≤ 3.0s**, chat triage cepat + *structured JSON routing* offline. Vision dijalankan *batch/on-demand* saat ingestion agar tidak bentrok VRAM dengan chat. |
| **GPU Tier B — Skala Besar** *(Opsional)* | 15 – 50 user aktif | **1× GPU 48 GB VRAM** (NVIDIA L40S / A6000) **atau 2× 24 GB VRAM**, CPU 16–32 core, **64–128 GB RAM**, NVMe SSD 1 TB | **LLM:** `Qwen3-32B` (AWQ / FP8, ~20–24 GB VRAM) atau `vLLM` + LoRA<br>**Vision Always-On:** `Qwen2.5-VL-7B` (~8 GB VRAM)<br>**Embed & Reranker:** `bge-m3` + `bge-reranker-v2-m3` di GPU | Nol *model swapping*, **TTFT ≤ 2–3 detik** untuk multi-user serentak, akurasi *multi-turn triage* & pemahaman konteks Siebel 16 / Oracle 12c tertinggi. |

---

> [!NOTE]
> Angka VRAM, kapasitas user, dan latensi pada tabel ini adalah **estimasi yang wajib diukur** di hardware kantor. Kuantisasi bergantung engine: `mistral.rs` memakai ISQ/GGUF/UQFF; AWQ/FP8 relevan untuk `vLLM`. Reranker `bge-reranker-v2-m3` di CPU dapat melampaui target 800 ms; gunakan GPU atau kurangi jumlah kandidat bila terukur lambat.

### 1b. Hasil Pengukuran Spike S2 (CPU 2 vCPU, `lightvela-vm`, Qdrant 1.20.2, `fastembed 7.8.0`)

Diukur 2026-11-29 pada VM dev (2 vCPU, 7.4 GB RAM, **tanpa GPU**), build `--release`, Qdrant `1.20.2` via gRPC (Tailscale), 30 chunk sintetis NCX (rata-rata 539 karakter, campuran ID/EN, kode `ORA-*`/`SBL-*`/`S_*`/`CX_*`), 15 query hangat setelah 1 ronde *warmup* (n = 15, sehingga p95 ≈ max).

| Tahap | p50 | p95 | Catatan |
| :--- | :---: | :---: | :--- |
| Embed query `bge-m3` INT8 (`gpahal/bge-m3-onnx-int8`, 544 MiB disk) | 20.8 ms | 25.8 ms | Satu *forward pass* menghasilkan dense 1024 + sparse + ColBERT; indexing ≈ 122 ms/chunk |
| Qdrant hybrid (Dense 1024 Cosine + BM25 full-text `scoring`, `Fusion::Rrf`, prefetch 20) | 1.1 ms | 2.7 ms | Korpus hanya 30 titik, HNSW belum teruji |
| **Total `embed + hybrid` (tanpa reranker)** | **22.0 ms** | **28.6 ms** | **Lolos** target `≤ 800 ms` p95 dengan margin besar |
| Rerank `bge-reranker-v2-m3` FP32 (`rozgo/bge-reranker-v2-m3`, 2.1 GiB disk) `k=5` | 2269 ms | 2391 ms | ≈ 450 ms/kandidat di 2 vCPU |
| Rerank `k=10` | 4465 ms | 5017 ms | **Gagal** target 800 ms |
| Rerank `k=20` | 9058 ms | 9635 ms | **Gagal** target 800 ms |

**RAM (RSS):** `bge-m3` INT8 termuat ≈ 1.1 GB (`VmHWM` 1145 MB); reranker FP32 tambahan sehingga total proses ≈ 1.8 GB. VM tetap memiliki ≥ 5.2 GiB *available* selama uji. Waktu muat: `bge-m3` 3.5 s, reranker 4.8 s.

**Keputusan arsitektur dari Spike S2:**
1. **Reranker opsional:** `NoopReranker` menjadi default di CPU/dev; `LocalOnnxReranker` hanya diaktifkan di server GPU atau CPU besar yang terbukti lolos `≤ 800 ms` p95 pada pengukuran ulang.
2. **Muat model dari disk lokal (air-gapped):** ONNX + tokenizer dimuat dari direktori lokal lewat `Bgem3Embedding::try_new_from_path` dan `TextRerank::try_new_from_user_defined` (`OnnxSource::File`). Klien `hf-hub` **tidak dipakai** di runtime (terbukti gagal `Content-Range` pada mirror dan `429` pada akses langsung, serta tidak cocok untuk jaringan tertutup). Bobot di-*pre-stage* sekali ke `~/ykztir-services/models/{bge-m3-onnx-int8,bge-reranker-v2-m3}`.
3. **Klarifikasi RAM:** target `< 256 MB` pada tabel layanan berlaku untuk proses logika Rust (API/orchestrator) **di luar bobot model ML**. Bila `bge-m3` dimuat *in-process*, alokasikan tambahan ≈ 1.1–1.2 GB RSS (≈ 1.8–2.2 GB bila reranker FP32 aktif di CPU); alternatifnya embedder/reranker dipisah ke proses/sidecar lokal agar proses API tetap `< 256 MB`.
4. **Catatan kualitas:** korpus sintetik 30 chunk terlalu mudah (hit@1 = 15/15 untuk hybrid, dense-only, BM25-only, dan rerank), sehingga spike ini hanya membuktikan **kelayakan latensi/memori/API**, bukan keunggulan kualitas. `Recall@5 ≥ 90%` dan kalibrasi RRF/DBSF wajib diukur ulang pada korpus SOP NCX ter-anonymize nyata.
5. **Keterbatasan build:** `fastembed` dapat dikompilasi dengan fitur `ort-download-binaries-rustls-tls` (terverifikasi di Spike S2b, nol `libssl-dev`), namun tetap mengunduh biner ONNX Runtime saat *build*; build air-gapped perlu *pre-stage* `libonnxruntime.so` + fitur `ort-load-dynamic`.

### 1c. Hasil Pengukuran Spike S2b (Kalibrasi OOD Indonesia, BM25 Stopwords & `max_length = 1024` vs `2048`)

Diukur 2026-11-29 pada `lightvela-vm` (2 vCPU, disk bebas `7.1 GB` setelah pembersihan duplikat `fastembed_cache` & `bge-reranker-v2-m3`), `fastembed 7.8.0` (`default-features = false`, `["onnx", "ort-download-binaries-rustls-tls", "onig"]`), Qdrant `1.20.2` via 1× RPC `query_batch` (`with_vectors(true)` di Leg B):

| Uji Empiris | Hasil Terukur | Keputusan untuk `SPEC-sop-memory-rag.md` |
| :--- | :--- | :--- |
| **10 Query OOD Indonesia** (`nasi goreng`, `cuti tahunan`, `BPJS`, `tiket kereta`, `chmod file musik`, dll.) | Dense cosine **`0.302 – 0.494`** (`cuti=0.416`, `BPJS=0.433`, `chmod=0.494`); BM25 `0 hits` pada 8/10 query, `2.38` (`tiket`) & `2.49` (`chmod`) pada 2/10 query | `0.40` terlalu rendah → Spike S2b awal `0.52`/`0.35`, lalu dikalibrasi menjadi default produksi **`min_dense_cosine = 0.55`**, **`min_bm25_solo_score = 3.0`**, **`min_lexical_floor_cosine = 0.45`** (untuk Track B `bge-m3-mo-ncx-onnx-int8` `DenseCls1Output`, override via env `TRIAGE_MIN_DENSE_COSINE=0.41` & `TRIAGE_MIN_LEXICAL_FLOOR_COSINE=0.33`); `chmod`/`sqlplus` **tidak** masuk `strict_tokens` |
| **10 Query In-Domain NCX** (incl. `"ora-01017"`, `"tidak bisa login ... belum aktif"`, `ORA-12154`, `S_ORDER_X`) | Dense cosine **`0.552 – 0.768`** (normal `0.703–0.768`, bare `ora-01017 = 0.552`); BM25 `Multilingual` sempat menempatkan `ORA-12154` #1 pada query `"ora-01017"` | Membuktikan perlunya **Leg C `strict_tokens`** (`(?i)` `ORA-*`/`SBL-*`/`S_*`/`CX_*`/path) yang di-rank dengan `Query::new_nearest(query_vec)` |
| **All-stopword query** (`"bagaimana cara ini dan itu untuk yang di"`) | Qdrant `1.20.2` mengembalikan **`Ok(0 hits)`** (nol error gRPC); negasi (`tidak`, `belum`, `not`) tetap dipertahankan (`login_gagal` BM25 = `13.77`) | Aman memakai custom ID/EN `StopwordsSet` tanpa negasi + `disabled_stemmer()` |
| **Chunk 4.800 char — `max_length = 1024`** | `batch=1`: **`1.53 s`** (`RSS 1.24 GB`); `batch=2`: **`3.08 s`** (`RSS 1.51 GB`); `cos(b1, b2) = 1.00000` | **Default `max_length = 1024`** + paksa `batch=1` untuk chunk `> 1500` char; pisah `query_timeout_ms = 5_000` vs `ingest_batch_timeout_ms = 60_000` |
| **Chunk 4.800 char — `max_length = 2048`** | `batch=1`: **`4.44 s`** (`RSS 1.68 GB`); `batch=2`: **`9.22 s`** (`RSS 2.76 GB`) | Opsional untuk server GPU / RAM besar; terlalu berat untuk default CPU 2 vCPU |

## 2. Alokasi Layanan Self-Hosted (100% Intranet / LAN Kantor)

Seluruh komponen berjalan dalam jaringan internal kantor (`docker-compose.yml` di `infra/` saat tahap deployment):

| Service | Teknologi | Port Internal | Kebutuhan Resource | Catatan Keamanan |
| :--- | :--- | :---: | :--- | :--- |
| **Inference Engine** | **`llama-server` (`llama.cpp` CPU-Only GGUF — Default No-GPU)**, **`mistral.rs`** (Pure Rust), *atau* sidecar Docker opsional `vLLM` (GPU) | `8000` | CPU AVX-512 + RAM (lihat §1) atau GPU VRAM opsional (§1a) | `llama-server`: OpenAI-compatible loopback untuk profil CPU-Only (`Qwen3-1.7B-Q8_0.gguf`, `--metrics`); `mistral.rs`: 1 binary Rust zero-Python; `vLLM` *(opsional GPU)*: `mo-ncx-qwen3-grpo-run2-lora.zip` |
| **LLM Gateway** *(Opsional)* | `LiteLLM` *(sidecar Docker opsional bila perlu quota isolation multi-model)* | `4000` | 1 vCPU, 512 MB RAM | Dapat dilewati langsung ke `mistral.rs` untuk deployment **100% zero-Python**; Jev (`E1`) off secara default di mode *air-gapped* |
| **Vector Hybrid DB** | `Qdrant 1.20+` (Dense `bge-m3` + BM25 Full-Text `scoring` + `strict_tokens`) | `6333` (HTTP) / `6334` (gRPC) | 2–4 vCPU, 4–8 GB RAM | Volume persisten + snapshot backup harian; `crates/sop-memory-rag` memakai gRPC `6334` + model ONNX pre-staged lokal |
| **Relational & Audit DB** | `PostgreSQL 16` | `5432` | 2 vCPU, 2–4 GB RAM | Menyimpan session state, user RBAC, daftar/inventaris SOP Panel Admin, SOP Gap log, & Immutable Audit Log |
| **Screenshot Asset Store** | `MinIO` (S3-compatible) | `9000` | 1–2 vCPU, 1–2 GB RAM | Menyimpan *screenshot `before/after`* SOP |
| **Triage API & Orchestrator** | **Rust** (`Axum` + `Rig` + `sqlx`) | `8080` | 2 vCPU, < 256 MB RAM *(logika API; +~1.2 GB RSS bila `bge-m3` INT8 in-process)* | **Zero Oracle 12c DB driver / Zero SSH exec** |
| **Ingestion Worker** | **Rust** (`crates/sop-ingestion`: `zip`/`quick-xml`/`calamine`/`pdf-extract`/`lopdf`/`image` + `ocrs`/`rten`) | Internal job / CLI | 2 vCPU, < 128 MB RAM | Streaming asset persistence + decompression-bomb limits (nol runtime Python) |
| **Web Portal UI** | **OpenDesign** Static Assets (`web/`, disajikan langsung oleh **Rust `Axum`**) | `443` (Reverse Proxy) | Static embedded/served | HTTPS internal kantor (nol server Node.js di produksi, terpisah penuh dari `ncxall.my.id/dashboard`) |
| **Observability** | `Langfuse` (Self-Hosted) + OTel | `3000` | 4+ vCPU, 8–16 GB RAM (Langfuse v3 butuh ClickHouse + Redis + blob storage; ukur ulang saat deploy) | Trace 100% lokal di intranet kantor |

---

## 2b. Backup, Pemulihan & Batas Beban

| Komponen | Backup | RPO / RTO target | Catatan |
| :--- | :--- | :--- | :--- |
| `PostgreSQL 16` (RBAC, sesi, audit log) | `pg_dump` harian + WAL archiving | RPO ≤ 24 jam (≤ 15 menit dengan WAL) / RTO ≤ 4 jam | Audit log append-only wajib ikut dan diverifikasi rantai hash-nya setelah restore. |
| `Qdrant` | Snapshot harian | RPO ≤ 24 jam / RTO ≤ 2 jam | Indeks dapat dibangun ulang dari dokumen sumber + `IngestResult`. |
| `MinIO` (screenshot) | Replikasi/`mc mirror` harian | RPO ≤ 24 jam | Sertakan status `review_status`. |
| Dokumen SOP sumber | Salinan terpisah di storage kantor | — | Sumber kebenaran untuk re-ingest. |

**Batas beban (nilai awal, disetel setelah Spike S3):** maks 3 sesi chat serentak per user, rate limit 30 request/menit per `user_id`, antrean ingestion Admin maks 2 dokumen paralel, ukuran paste log maks 200 KB, pemulihan diuji (*restore drill*) minimal per kuartal.

---

## 3. Aturan Jaringan & Air-Gapped Readiness
1. **Zero Egress Default:** Server kantor tetap beroperasi penuh (**100% fungsi chat, triage, ingestion, dan automasi pengetahuan**) meski akses internet keluar diblokir firewall kantor.
2. **Pre-Downloaded Model Weights:** Bobot model (`Qwen3-1.7B-Q8_0.gguf` untuk profil CPU-Only, `BAAI/bge-m3` INT8, serta opsional `Qwen3-14B/32B`, `mo-ncx-qwen3-grpo-run2-lora.zip`, `Qwen2.5-VL-7B`, `BAAI/bge-reranker-v2-m3` untuk upgrade GPU) diunduh sekali ke storage internal / mirror kantor sebelum deployment.
3. **Zero Production DB Network Route:** VLAN/firewall server AI **tidak perlu dan tidak boleh** membuka port `1521` ke Oracle 12c produksi maupun port `22` ke server Siebel 16 produksi.
