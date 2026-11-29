# DESIGN.md — NCX Triage & Internal Self-Evolving Autonomous AI Architecture (Design 2.5 — 100% Pure Rust Backend)

> [!IMPORTANT]
> Dokumen ini merupakan **Design 2.5** (memperbarui Design 2.4 per [ADR-001](docs/adr/ADR-001-hybrid-python-rust-and-jev-orchestrator.md), [ADR-002](docs/adr/ADR-002-internal-siebel16-oracle12c-zero-db-advisory-and-knowledge-automation.md), & [ADR-003](docs/adr/ADR-003-pure-rust-backend-workspace.md)):
> 1. **100% Pure Rust Backend Workspace (`ADR-003`):** Seluruh aplikasi backend — Modul #1 (`crates/sop-ingestion`), Modul #2 (`crates/sop-memory-rag`), dan Modul #3 (`crates/triage-engine`) — berbagi tipe *compile-time* lewat `crates/sop-core` dalam satu **Cargo Workspace (Rust 2021)** tanpa runtime Python untuk aplikasi inti (server LLM default Pure Rust via **`mistral.rs`**, sedangkan sidecar Docker opsional seperti `vLLM`/`LiteLLM`/`Graphiti` bersifat terisolasi jika dipilih).
> 2. **Zero Direct DB / Zero Prod Server Execution (`ADR-002`):** Khusus internal kantor berbasis **Siebel CRM 16 + Oracle Database 12c**. AI **TIDAK terhubung ke Oracle 12c** (baik `SELECT` maupun `UPDATE/DDL` dilarang) dan **TIDAK mengeksekusi perintah ke server produksi**. AI fokus penuh pada **Advisory ("bagaimana caranya...")**, analisa potongan log yang di-paste user di chat, referensi query/command siap salin, **Secret Scrubber** kredensial SOP, serta **Non-DB Knowledge Automation**.
> 3. **100% Intranet / On-Prem First:** Seluruh stack inti (**Rust Workspace**, **Qdrant**, **`mistral.rs` (`candle`)**, **MinIO**, **PostgreSQL 16**, **Langfuse**, **OpenDesign Web Portal**) berjalan mandiri di jaringan internal kantor tanpa internet. **Jev (`TypeSafe AI`, Exception `E1`)** bersifat **opsional** (*redacted payload only*) dengan **Local Structured-Output Engine** (`mistral.rs` `response_format` via `llguidance` / `vLLM` `guided_json`) sebagai *primary offline-ready router*.
> 4. **Domain Context Pack (`knowledge/domain-pack/`) & Office 2-Tier RBAC:** Katalog statis Siebel 16 / Oracle 12c (*read-only*) + login user kantor (`User Kantor` vs `Admin SOP`) + *Immutable Audit Log* + *Auto SOP-Gap Detector*.
> 5. **Standalone OpenDesign Web Portal (`opendesign-web-portal`):** Berdiri sendiri di jaringan internal kantor (mis. `ai.ncxall.my.id` / intranet VPS — terpisah penuh dari `https://ncxall.my.id/dashboard`) dengan protokol SSE Streaming.

---

## 1. Tujuan Arsitektur (3 Pilar Utama — 100% On-Prem Pure Rust)

1. **Multimodal SOP & Siebel 16 / Oracle 12c Domain Grounding (Fase 1):** Menyerap dokumen SOP operasional MO NCX (`SOP EBIS`, `SOP RETAIL`, `SOP WIBS` dalam format `.docx`, `.pdf`, `.xlsx`, `.pptx`, `.md`, `.sh`, `.sql`, `.xml`) termasuk *screenshot* konfigurasi *before/after* + **Domain Context Pack** (`knowledge/domain-pack/`) secara native di **Rust** (`zip`, `quick-xml`, `calamine`, `oxidize-pdf`/`pdf-extract` + `lopdf` + `image`, `reqwest` → local `Qwen2.5-VL`) tanpa kontradiksi antar versi.
2. **Deterministic 4-Stage Triage & Non-DB Knowledge Automation (Fase 1 – 1.5):**
   - **Loop 1 (Triage & Advisory):** **Rust Triage Engine (`Axum` + `Rig` + `sqlx`)** dengan *Offline-First Structured Router* (serta **Jev `Choice`** opsional via Exception `E1`) mengunci alur `INTERVIEW → ANALYZE → CONFIRM → VERDICT` agar AI tidak pernah menebak solusi di pesan pertama.
   - **Non-DB Automation:** Auto-ingestion & versioning SOP (`v1 → v2`), analisa potongan log yang di-paste/upload user di chat, **Auto Handover / Escalation Note Generator**, serta **Auto SOP-Gap Detector** ke backlog Admin saat `NO SOP MATCH`.
3. **Continuous Self-Evaluation & Self-Hosted Knowledge Automation (Fase 2 – 3):**
   - **Loop 2 (Pola Hermes — Fase 2):** Evaluasi otomatis terhadap **Golden Benchmark 80–100 Kasus NCX** ([evals/README.md](evals/README.md)) via `Promptfoo` (+ opsi `Jev Score` pada payload sintetis), memori bi-temporal (**Graphiti**), serta usulan perbaikan `skills/*.md` lewat **Session-Branch Git PR** + *Admin Approval*.
   - **Self-Hosted Internal Automation (Fase 3):** Ekstensi automasi *non-DB / non-prod-destructive* yang 100% *self-hosted on-prem* (mis. *scheduled SOP freshness audit*, *knowledge sync*, *drafting report* terjadwal via Kestra/Temporal internal + *Approvals Queue* manusia).

---

## 2. Diagram Arsitektur

### 2.1 Arsitektur Menyeluruh (Design 2.5 — 100% Pure Rust On-Prem Advisory)

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/diagrams/sop-triage-architecture-dark.svg">
  <source media="(prefers-color-scheme: light)" srcset="docs/diagrams/sop-triage-architecture-light.svg">
  <img alt="NCX Triage & Internal Autonomous AI (Design 2.5 — 100% Pure Rust On-Prem Advisory)" src="docs/diagrams/sop-triage-architecture-dark.svg" width="100%">
</picture>

> Versi interaktif **Archify** (zoom, pan, dark/light toggle): [`docs/diagrams/sop-triage-architecture.html`](docs/diagrams/sop-triage-architecture.html)

<details>
<summary>Detail Topologi Lengkap (Mermaid Two-Loop Pure Rust Source)</summary>

```mermaid
flowchart TD
    subgraph GIT["Git Repository (Single Source of Truth — On-Prem)"]
        W["workspace.yaml (Manifest Agent, Segmen, Policies)"]
        SOUL["soul.md (Aturan Tetap & Zero-Direct-DB Boundary — Immutable)"]
        SKILLS["skills/*.md (Playbook & SOP Dinamis)"]
        DOMAIN["knowledge/domain-pack/ (Static Siebel 16 & Oracle 12c Glossary/Schema)"]
        EVALS["evals/golden_dataset/ (80-100 Kasus Uji NCX Ter-anonymize)"]
    end

    subgraph INGEST["Ingestion & Multimodal Context Layer (Fase 1 — 100% Rust Crates)"]
        FILES["File SOP MO NCX (EBIS / RETAIL / WIBS: DOCX, PDF, XLSX, PPTX, Scripts)"]
        DOC["crates/sop-ingestion (Rust: zip + quick-xml + calamine + oxidize-pdf/lopdf + image + Command-Safe Chunker)"]
        VLM["Local Vision-LLM (Qwen2.5-VL via reqwest Private Allowlist)"]
        ART["MinIO / LocalFS (SOP Screenshot Assets — Intranet)"]
        QDRANT["crates/sop-memory-rag → Qdrant 1.20 Hybrid (qdrant-client + fastembed-rs)"]
        GRAPHITI["Graphiti (Bi-Temporal Knowledge Graph — Fase 2)"]
    end

    subgraph LOOP1["LOOP 1: TRIAGE ADVISORY & NON-DB KNOWLEDGE AUTOMATION (Rust crates/triage-engine)"]
        UI["OpenDesign Web Portal (Standalone Intranet — Chat Triage, Paste Log, Handover Note & Admin SOP)"]
        AUTH["Office Auth & 2-Tier RBAC (LDAP/AD or JWT · User Kantor vs Admin SOP)"]
        TR["Rust Triage Orchestrator (Axum + Rig · 4-Stage State Machine + Local Guided JSON Router)"]
        AUTO["Non-DB Automation Workers (Auto Handover Note + Auto SOP-Gap Detector + Log Analyzer)"]
        JEV["Jev Router & Judge (Optional Cloud E1 · Redacted Choice/Score · Local Fallback)"]
    end

    subgraph INFRA["100% On-Prem GPU Inference, State & Observability"]
        LITE["LiteLLM Gateway (Opsional - quota isolation; default: langsung ke mistral.rs)"]
        LLM["Local LLM (mistral.rs default - vLLM/Ollama opsional: Qwen3-14B / 32B)"]
        PG["PostgreSQL 16 (sqlx Session Checkpointer + Office RBAC + SOP-Gap + Immutable Audit Log)"]
        RC["Redis Cache / Queue (Self-Hosted — Fase 2)"]
        LF["Langfuse Self-Hosted + OpenTelemetry (opentelemetry-rust)"]
    end

    subgraph LOOP2["LOOP 2: CONTINUOUS EVALUATION — Pola Hermes (Fase 2, Self-Hosted)"]
        EV["Evaluator Pipeline (100% Fail + 10-20% Pass Sampling)"]
        PF["Promptfoo (Golden Benchmark Gate + Red-Team Zero-DB Check)"]
        CR["Session-Branch Change Request (Git PR + Admin Approval)"]
    end

    FILES --> DOC --> QDRANT
    DOMAIN --> DOC
    FILES --> VLM --> QDRANT
    VLM --> ART
    DOC --> GRAPHITI

    GIT --> TR
    QDRANT --> TR
    GRAPHITI --> TR
    ART --> UI

    UI <--> AUTH <--> TR
    TR <--> AUTO
    TR -.->|"Optional Redacted State (E1)"| JEV
    TR --> LITE --> LLM
    TR <--> PG
    AUTO <--> PG
    LITE <--> RC

    TR -.-> LF
    LF --> EV
    EV -.->|"Optional Synthetic Eval (E1)"| JEV
    EV -->|"Provenance + Snapshot"| GRAPHITI
    EV --> CR --> PF
    EVALS --> PF
    PF -->|"Lolos Benchmark + Admin Approval"| SKILLS
```

</details>

### 2.2 Alur Wajib 4-Tahap SOP Triage State Machine (Rust Axum/Rig + Local/Jev Router — Fase 1)

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/diagrams/sop-triage-lifecycle-dark.svg">
  <source media="(prefers-color-scheme: light)" srcset="docs/diagrams/sop-triage-lifecycle-light.svg">
  <img alt="NCX 4-Stage SOP Triage State Machine (Rust Axum/Rig + Jev)" src="docs/diagrams/sop-triage-lifecycle-dark.svg" width="100%">
</picture>

> Versi interaktif **Archify** (zoom, pan, dark/light toggle): [`docs/diagrams/sop-triage-lifecycle.html`](docs/diagrams/sop-triage-lifecycle.html)

### 2.3 Alur Data Multimodal SOP Ingestion & Hybrid RAG (Pure Rust)

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/diagrams/sop-rag-dataflow-dark.svg">
  <source media="(prefers-color-scheme: light)" srcset="docs/diagrams/sop-rag-dataflow-light.svg">
  <img alt="NCX Multimodal SOP Ingestion & Hybrid RAG Data Flow (Pure Rust)" src="docs/diagrams/sop-rag-dataflow-dark.svg" width="100%">
</picture>

> Versi interaktif **Archify**: [`docs/diagrams/sop-rag-dataflow.html`](docs/diagrams/sop-rag-dataflow.html)

### 2.4 Alur Request End-to-End Triage Agent (Sequence)

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/diagrams/sop-triage-sequence-dark.svg">
  <source media="(prefers-color-scheme: light)" srcset="docs/diagrams/sop-triage-sequence-light.svg">
  <img alt="NCX Triage Agent End-to-End Request Sequence (Pure Rust On-Prem)" src="docs/diagrams/sop-triage-sequence-dark.svg" width="100%">
</picture>

> Versi interaktif **Archify**: [`docs/diagrams/sop-triage-sequence.html`](docs/diagrams/sop-triage-sequence.html)

---

## 3. Batasan Arsitektural & Pola Terbaik (Design 2.5)

| Prinsip / Pola | Implementasi di Design 2.5 | Manfaat |
| :--- | :--- | :--- |
| **100% Pure Rust Backend (`ADR-003`)** | 1 Cargo Workspace (`sop-core`, `sop-ingestion`, `sop-memory-rag`, `triage-engine`) tanpa Python runtime | 1 binary statis (logika API < 256 MB RAM di luar bobot model ML in-process ~1.2 GB RSS per Spike S2/S2b), *compile-time type safety* lintas modul, mudah di-deploy di intranet tanpa *virtualenv/wheel hell*. |
| **Zero Direct DB / Prod Touch (`ADR-002`)** | Nol driver Oracle 12c (`SELECT`/`UPDATE` dilarang), nol SSH exec ke server Siebel 16 | 0% risiko merusak/membebani database & server produksi kantor; AI aman dipakai seluruh tim operasional. |
| **On-Prem / Intranet First** | Semua layanan inti (`vLLM`, `Qdrant`, `MinIO`, `PostgreSQL`, `Langfuse`, `OpenDesign`) jalan 100% lokal di LAN kantor; **Jev (`E1`)** opsional dengan *local fallback* penuh | Sistem tetap 100% fungsional di jaringan kantor tanpa akses internet keluar (*air-gapped ready*). |
| **Domain Context Pack (`knowledge/domain-pack/`)** | Katalog statis tabel `S_*`/`CX_*`, komponen Siebel 16, kamus NCX, & template referensi | Menjawab *"bagaimana caranya..."* secara presisi tanpa halusinasi sintaks Oracle 12c atau komponen Siebel 16. |
| **OpenDesign Standalone Web Portal** | Portal web mandiri (`opendesign-web-portal`) terpisah penuh dari `ncxall.my.id/dashboard` | Ruang layar penuh untuk Chat Triage, blok CLI/query referensi, pratinjau screenshot SOP, & Panel Admin SOP + SOP-Gap. |

---

## 4. Stack Teknologi Bertahap (100% Pure Rust Backend — Verified GitHub Repos)

> **Sumber tunggal stack:** tabel pada bagian ini adalah acuan resmi. PRD, ADR, spec, dan infra harus konsisten dengannya; bila stack berubah, ubah di sini lebih dulu agar dokumen tidak drift.

### Fase 1 — Multimodal SOP RAG, Advisory Triage & Standalone Portal (Intranet Kantor)
| Lapisan | Komponen / Crate | Repositori Terverifikasi | Peran |
| :--- | :--- | :--- | :--- |
| **Shared Domain Types** | `crates/sop-core` (`serde`, `chrono`, `sha2`, `thiserror`, `schemars`) | `serde-rs/serde`, `dtolnay/thiserror`, `GREsau/schemars` | Kontrak tipe tunggal *compile-time* (`SopMetadata`, `SopChunk`, `ExtractedAsset`, `IngestResult`) dipakai Mod 1, 2, & 3. |
| **Document Ingestion (Mod 1)** | `crates/sop-ingestion` (`zip`, `quick-xml`, `calamine`, `oxidize-pdf`/`lopdf`, `image`, `encoding_rs`, `reqwest`, `clap`) | `zip-rs/zip2`, `tafia/quick-xml`, `tafia/calamine`, `bzsanti/oxidize-pdf`, `J-F-Liu/lopdf`, `image-rs/image` | Parse `.docx`/`.pptx`/`.xlsx`/`.pdf`/skrip & `.yaml`/`.md` `domain-pack/`, **Secret Scrubber** kredensial SOP, jaga blok CLI/XML/SQL utuh, ekstrak berurutan *screenshot* `before/after` + panggil lokal `Qwen2.5-VL`. |
| **Hybrid Memory & RAG (Mod 2)** | `crates/sop-memory-rag` (`qdrant-client` `1.20.0`, `fastembed` `7.8.0` `rustls-tls`) → **Qdrant 1.20+** | `qdrant/rust-client`, `Anush008/fastembed-rs`, `qdrant/qdrant` | Pencarian hibrida 1× RPC `query_batch` (Dense `bge-m3` INT8 + BM25 Full-Text ber-stopword ID/EN + `strict_tokens` vector-ranked) + Rust RRF + reranker opsional (`NoopReranker` default CPU; `bge-reranker-v2-m3` di GPU) + temporal versioning (`is_active`, `role_acl`). Model ONNX dimuat 100% dari disk lokal (nol `hf-hub`). |
| **State, Auth & Assets** | **PostgreSQL 16** (`sqlx`) + **MinIO** | `launchbadge/sqlx`, `minio/minio` | Checkpointer sesi Rust, Office 2-Tier RBAC (`user_kantor`/`admin_sop` via `jsonwebtoken` + `argon2`), *canonical* inventaris dokumen SOP Panel Admin, *SOP-Gap* log, *Immutable Audit Log*, & penyimpanan gambar SOP. |
| **Triage Engine & Non-DB Auto (Mod 3)** | `crates/triage-engine` (`axum`, `tokio`, `rig-core` `0.47.1`, `rmcp` `1.4.0`, `tower-http`) + Local Structured Router (+ **Jev** opsional `E1`) | `tokio-rs/axum`, `tokio-rs/tokio`, `0xPlaygrounds/rig`, `modelcontextprotocol/rust-sdk` (`rmcp`) | State machine 4-tahap, *Agent Loop Hardening* (stop conditions, context compaction 75%, tool error-as-observation, cryptographic tool receipts, provider fallback chain, tolerant tool-call parser), analisa log paste user, *Auto Handover Note*, *Auto SOP-Gap Detector*, Non-DB Knowledge MCP Tools (`rmcp`), Static Serving Portal `web/`, & SSE Streaming API. |
| **Private LLM & Vision Inference** | **`mistral.rs` (`candle`)** *(Default Pure Rust: `response_format` via `llguidance`, ISQ/GGUF)* · atau sidecar Docker opsional **vLLM** (`guided_json`, AWQ/FP8) / **Ollama** (+ **LiteLLM** opsional) | `EricLBuehler/mistral.rs`, `huggingface/candle`, `vllm-project/vllm`, `BerriAI/litellm` | Model Hugging Face privat (`Qwen3-14B/32B` + `Qwen2.5-VL-7B` — lihat [infra/HARDWARE-SIZING.md](infra/HARDWARE-SIZING.md)); opsi `mistral.rs` menjaga **100% zero-Python hingga inference engine**. |
| **Observability** | **Langfuse** (Self-Hosted) + `opentelemetry-otlp` | `langfuse/langfuse`, `open-telemetry/opentelemetry-rust` | Trace *end-to-end* tiap sesi *triage* & latensi retrieval di intranet kantor. |
| **Frontend UI (Mod 4)** | **OpenDesign** Standalone Web Portal (`web/`) | Standalone di repo ini | Portal Web AI intranet mandiri (terpisah dari `ncxall.my.id/dashboard`): Login Kantor, Chat Triage, Paste Log, Handover Note, & Panel Admin SOP/SOP-Gap. |

### Fase 2 — Hermes Continuous Self-Evaluation & Bi-Temporal Memory (Self-Hosted)
- **Graphiti** (`getzep/graphiti`) untuk *bi-temporal knowledge graph* tersinkron dengan invalidasi Qdrant.
- **Promptfoo** (`promptfoo/promptfoo`) terhadap **Golden Benchmark 80–100 Kasus NCX** ([evals/README.md](evals/README.md)) (+ opsi `Jev Score` pada payload sintetis).
- *Session-Branch Git PR* untuk `skills/*.md` (dilarang *auto-merge*, wajib approval Admin).
- **Redis Cache** (`allkeys-lru`) terpisah dari **Redis Queue** (`noeviction` + AOF).

### Fase 3 — Self-Hosted Knowledge & Workflow Automation (Non-DB)
- **Kestra / Temporal (Self-Hosted)** untuk *scheduled SOP freshness checks*, *batch knowledge audit*, & pelaporan berkala berbasis dokumen/log input (tetap **Zero Direct DB / Zero Prod Touch**).

---

## 5. Mitigasi 8 Celah Kritis (Design 2.5)

1. **Zero Direct DB / Prod Execution (`ADR-002`):** Nol crate driver Oracle 12c & nol SSH runner di `Cargo.toml`; AI hanya memberi referensi query/command siap salin lengkap dengan peringatan verifikasi manual.
2. **Split-Brain Context (SOP Basi):** Satu *ingestion pipeline* Rust (`crates/sop-ingestion`); semua chunk Qdrant wajib membawa `doc_version`, `valid_from`, `valid_until`, `is_active`, `segment`, `role_acl`. Upload revisi otomatis menandai versi lama `is_active=false`.
3. **Multimodal SOP & Siebel/Oracle Blind Spot:** Gambar tertanam diekstrak deterministik dari XML/PDF ke MinIO + dideskripsikan Vision-LLM lokal; ditambah `knowledge/domain-pack/` agar istilah & struktur Siebel 16 / Oracle 12c selalu akurat. Screenshot baru berstatus `pending_review` dan baru dilayani setelah Admin menyetujui (mencegah kredensial tampak di gambar).
4. **Premature Verdict / Hallucinated Command:** Transisi ke `VERDICT` dikunci oleh *compile-time enum state machine* Rust + *Local Guided JSON* (atau Jev opsional `E1`) dan blok CLI/XML/SQL dilindungi *command-safe chunker* + *Hybrid BM25+Vector*.
5. **Auto-Merge & Judge Gaming (Loop Hermes):** `soul.md` *immutable*; perubahan `skills/*.md` wajib via Git PR + *Golden Benchmark* + *Admin Approval*.
6. **On-Prem Privacy & Optional Cloud Boundary (`E1`):** Default 100% offline/intranet; panggilan Jev opsional dibatasi keras oleh `CONSTRAINTS.md` Exception `E1` (hanya *redacted slot state / synthetic eval*, nol SOP mentah/IP/kredensial).
7. **Indirect Prompt Injection & Blind Observability:** Potongan log yang di-paste user diperlakukan sebagai *untrusted data*, di-scrub (Secret Scrubber `sop-core`) sebelum masuk LLM/audit log/trace; semua sesi & `NO SOP MATCH` tercatat di *Immutable Audit Log* PostgreSQL + `trace_id` OTel ke Langfuse lokal.
8. **Production Agent-Loop Hardening (Modul #3 — Pola Praktik Terbaik & ZeroClaw):**
   - **Stop Conditions Eksplisit:** Batas keras `max_steps` per giliran (default `6–8`), *wall-clock timeout* (`60s` chat), batas token per sesi, dan deteksi *no-progress* (pemanggilan tool + argumen identik `3×` berturut-turut → berhenti & eskalasi ke user).
   - **Context Compaction (75%) & Tool-Result Clearing:** Saat riwayat percakapan mencapai ~75% jendela konteks, ringkas giliran lama (pertahankan 6–8 giliran terakhir *verbatim*) dan ganti hasil tool lama menjadi stub 1 baris untuk mencegah *context rot* pada LLM lokal.
   - **Tool Error-as-Observation & Output Shaping:** Hasil tool MCP (`rmcp`) dipaginasi/ringkas; kegagalan tool dikembalikan ke model sebagai observasi terstruktur (`is_error: true` + pesan aksi), bukan memicu crash sesi.
   - **Cryptographic Tool Receipts:** Setiap eksekusi tool MCP menghasilkan *receipt* ter-hash yang dirantai ke `prev_hash` di *Immutable Audit Log* PostgreSQL.
   - **Provider Fallback Chain:** Rantai fallback deterministik (`mistral.rs` lokal *primary* → *fallback* lokal / Jev `E1` opsional) agar sesi tidak putus saat satu endpoint terganggu.
   - **Tolerant Tool-Call Parser:** Parser + validasi JSON Schema ketat untuk menangani variasi format *tool call* dari model lokal (`Qwen3` GGUF/ISQ).

---

## 6. Struktur Repositori (`c:/Users/Administrator/LLM`)

```text
LLM/
├── AGENTS.md                   # Peta kerja & harness rules untuk AI coding agent
├── CONSTRAINTS.md              # Kontrak kualitas terukur (Floor + Zero-DB + 100% Rust + E1)
├── DESIGN.md                   # Dokumen ini (Design 2.5 — 100% Pure Rust On-Prem Advisory)
├── PRD.md                      # Product Requirements Document (PRD 2.5)
├── Cargo.toml                  # Rust Cargo Workspace root (dibuat di Phase 4 TDD)
├── feature_list.json           # Pelacakan fitur & bukti verifikasi per slice
├── progress.md                 # Log progres & status terakhir lintas sesi
├── init.ps1 / init.sh          # Skrip baseline health-check Windows & Bash
├── docs/
│   ├── intent/sop-triage-ai.md # Statement of Intent terkonfirmasi
│   ├── adr/                    # ADR-001, ADR-002 (On-Prem Zero-DB), & ADR-003 (Pure Rust)
│   └── diagrams/               # Diagram Archify (Architecture & 4-Stage Lifecycle)
├── knowledge/
│   └── domain-pack/            # Katalog statis Siebel 16, Oracle 12c, & glosarium NCX (Read-Only)
├── spec/
│   ├── capability-map.md       # Peta 4 modul & urutan build (Phase 0)
│   └── SPEC-<module>.md        # Spesifikasi detail per modul (Phase 1)
├── tasks/
│   ├── plan.md                 # Rencana teknis Rust TDD (Phase 2)
│   └── todo.md                 # Daftar tugas vertical-slice Rust TDD (Phase 3)
├── evals/                      # Golden Benchmark 80-100 Kasus NCX (Promptfoo + README)
├── infra/                      # HARDWARE-SIZING.md & Docker Compose On-Prem
├── crates/
│   ├── sop-core/               # Shared Rust domain models & error types (serde + schemars)
│   ├── sop-test-support/       # Shared dev-only synthetic fixtures (zero dead_code clippy warnings)
│   ├── sop-ingestion/          # Modul #1: Multimodal Rust parser, Secret Scrubber, chunker, vision, async assets, CLI
│   ├── sop-memory-rag/         # Modul #2: Qdrant Hybrid + fastembed + temporal ACL
│   └── triage-engine/          # Modul #3: Axum + Rig 4-Stage Triage, RBAC, Non-DB Auto
└── web/                        # Modul #4: Standalone OpenDesign Intranet Web Portal
```
