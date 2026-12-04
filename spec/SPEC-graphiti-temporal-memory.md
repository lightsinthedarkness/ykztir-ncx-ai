# Spec: `F7-graphiti-temporal-memory` — Bi-Temporal Knowledge Graph & Provenance Integration (Phase 2c, v2)

- **Feature ID:** `F7-graphiti-temporal-memory`
- **Status:** Draft v2 (Menutup 3 Critical + 5 Important + 3 Minor dari Gate G1 v1 `aa75a224`)
- **Authoritative Refs:** [DESIGN.md](../DESIGN.md) (§4 Fase 2, §5), [CONSTRAINTS.md](../CONSTRAINTS.md) (§1, §2, §5), [ADR-002](../docs/adr/ADR-002-internal-siebel16-oracle12c-zero-db-advisory-and-knowledge-automation.md), [ADR-003](../docs/adr/ADR-003-pure-rust-backend-workspace.md)
- **Branch:** `feat/graphiti-temporal-memory`

---

## 1. Tujuan & Batasan Keras

Menghadirkan **memori bi-temporal & provenance** untuk SOP NCX, revisi dokumen (`v1 → v2` termasuk rollback), dan jejak evaluasi Loop 2 (`hermes-eval`), tersinkron deterministik dengan invalidasi Qdrant tanpa split-brain dan tanpa melanggar batasan proyek:

1. **100% Pure Rust Backend Workspace (`ADR-003`):** Aplikasi inti berjalan 100% di Rust tanpa ketergantungan runtime Python.
2. **Offline-First Dual-Backend:**
   - **Canonical Primary Store (Built-In PostgreSQL `sqlx`):** Menyimpan `temporal_episodes`, `temporal_entities`, dan `temporal_edges` secara bi-temporal (`valid_at`/`invalid_at` + `created_at`/`expired_at`) langsung di PostgreSQL 16+. Berjalan 100% offline tanpa container tambahan.
   - **Optional Isolated Graphiti HTTP Sidecar (`getzep/graphiti`):** Aktif hanya jika `TRIAGE_GRAPHITI_BASE_URL` disetel (`CONSTRAINTS.md:16,62`). Menggunakan `build_pinned_local_client` (allowlist loopback/RFC1918/ULA/Tailscale, blokir publik/IMDS/link-local/IPv4-mapped IPv6, `.no_proxy()`, `redirect::Policy::none()`, cap respons `2 MiB`). Jika sidecar tidak aktif/timeout/error, sistem **wajib fallback mulus ke PostgreSQL** (`sidecar_fallback = true`, log `tracing::warn!` tanpa URL/API key) tanpa menggagalkan SOP ingest, Triage, maupun Loop 2.
3. **Zero Direct DB / Zero Prod Execution (`ADR-002`):** Nol crate Oracle/SSH, nol akses DB produksi, seluruh teks episode/entitas/fakta di-scrub lewat `sop_core::scrub_secrets` sebelum persistensi maupun pengiriman ke sidecar.
4. **Zero `openssl-sys` & Zero New Forbidden Dependencies:** Menggunakan crate workspace yang sudah ada (`sqlx`, `reqwest` rustls, `chrono`, `uuid`, `sha2`, `serde`, `schemars`, `axum`, `rmcp`). Nol `unsafe`, nol `#[allow]`, nol `#[ignore]`, nol `.unwrap()`/`.expect()` di `src/`.
5. **Append-Only Provenance (Trait-Layer Enforced):** `TemporalMemoryRepository` sengaja **tidak** menyediakan method `delete`; invalidasi revisi SOP atau arsip dokumen hanya menetapkan `invalid_at` (Valid Time) dan mencatat episode baru.

---

## 2. Model Data Bi-Temporal (`0008_temporal_memory.sql`)

Migration baru di `crates/triage-engine/migrations/0008_temporal_memory.sql` menambahkan 3 tabel:

### 2.1 `temporal_episodes`
- `episode_id UUID PRIMARY KEY`
- `episode_kind TEXT NOT NULL CHECK (episode_kind IN ('sop_revision', 'sop_archive', 'eval_provenance', 'incident_summary'))`
- `segment TEXT NOT NULL CHECK (segment IN ('EBIS', 'RETAIL', 'WIBS', 'GENERAL'))`
- `role_acl TEXT NOT NULL CHECK (role_acl IN ('all_office', 'admin_only'))`
- `source_ref TEXT NOT NULL CHECK (char_length(source_ref) <= 256)` (contoh: `doc:<doc_id>:v<ver>`, `archive:<doc_id>`, `eval_run:<uuid>`)
- `summary TEXT NOT NULL CHECK (char_length(summary) <= 2000)` (wajib scrubbed)
- `valid_at TIMESTAMPTZ NOT NULL`
- `created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()`
- `sidecar_synced BOOLEAN NOT NULL DEFAULT FALSE`
- `content_sha256 TEXT NOT NULL CHECK (content_sha256 ~ '^[0-9a-f]{64}$')`
- `UNIQUE (episode_kind, source_ref, content_sha256)` — menjamin replay idempoten.
- Index keyset: `idx_temporal_episodes_created (created_at DESC, episode_id DESC)`.

### 2.2 `temporal_entities`
- `entity_id UUID PRIMARY KEY`
- `entity_kind TEXT NOT NULL CHECK (entity_kind IN ('sop_document', 'error_code', 'component', 'segment', 'skill_file', 'eval_run'))`
- `canonical_key TEXT NOT NULL CHECK (char_length(canonical_key) <= 256)` — untuk `sop_document`, menggunakan key **berversi** `sop:{doc_id}:v{ver}` sehingga edge `supersedes` selalu berarah `sop:{doc_id}:v2 -> sop:{doc_id}:v1` (bukan self-loop). Contoh lain: `err:SBL-EXL-00151`, `seg:EBIS`, `skill:skills/ebis.md`, `eval_run:<uuid>`.
- `display_name TEXT NOT NULL CHECK (char_length(display_name) <= 256)` (scrubbed)
- `segment TEXT NOT NULL CHECK (segment IN ('EBIS', 'RETAIL', 'WIBS', 'GENERAL'))`
- `created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()`
- `UNIQUE (entity_kind, canonical_key)`

### 2.3 `temporal_edges`
- `edge_id UUID PRIMARY KEY`
- `episode_id UUID NOT NULL REFERENCES temporal_episodes(episode_id)`
- `source_entity_id UUID NOT NULL REFERENCES temporal_entities(entity_id)`
- `target_entity_id UUID NOT NULL REFERENCES temporal_entities(entity_id)`
- `relation TEXT NOT NULL CHECK (relation IN ('applies_to_segment', 'references_error_code', 'targets_component', 'supersedes', 'archived_by', 'evaluated_segment', 'proposed_skill_update'))`
- `fact TEXT NOT NULL CHECK (char_length(fact) <= 500)` (scrubbed)
- `doc_id TEXT NULL CHECK (doc_id IS NULL OR char_length(doc_id) <= 64)`
- `doc_version INTEGER NULL CHECK (doc_version IS NULL OR doc_version >= 1)`
- `segment TEXT NOT NULL CHECK (segment IN ('EBIS', 'RETAIL', 'WIBS', 'GENERAL'))`
- `role_acl TEXT NOT NULL CHECK (role_acl IN ('all_office', 'admin_only'))`
- `valid_at TIMESTAMPTZ NOT NULL`
- `invalid_at TIMESTAMPTZ NULL CHECK (invalid_at IS NULL OR invalid_at >= valid_at)`
- `created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()`
- `expired_at TIMESTAMPTZ NULL CHECK (expired_at IS NULL OR expired_at >= created_at)`
- Indexes:
  - `idx_temporal_edges_doc_active (doc_id, doc_version) WHERE invalid_at IS NULL AND expired_at IS NULL`
  - `idx_temporal_edges_query (segment, role_acl, valid_at DESC, edge_id DESC)` — 2-kolom keyset exact total order yang cocok 1:1 dengan `PageCursor::new(valid_at, edge_id)`.

---

## 3. Semantik Bi-Temporal & Sinkronisasi

### 3.1 SOP Revision Sync (`DOC --> GRAPHITI`)
Dipanggil di `crates/triage-engine/src/api/handlers/admin.rs` tepat setelah `register_ingest_result` menyelesaikan TX B (`promote_version` sudah commit):
1. **Failure semantics:** Karena TX B (Qdrant + `sop_documents`) sudah commit, kegagalan sinkronisasi memori temporal (baik PostgreSQL maupun sidecar) dicatat lewat `tracing::warn!` dan **tidak** mengembalikan 500 / tidak menggagalkan response ingest.
2. **Urutan atomik anti-replay-wipe & aman terhadap `allow_version_rollback`:**
   - Di dalam transaksi PostgreSQL:
     a. **Langkah 1 (Idempotency Gate):** `INSERT INTO temporal_episodes (...) VALUES (...) ON CONFLICT (episode_kind, source_ref, content_sha256) DO NOTHING RETURNING episode_id`. Jika tidak mengembalikan baris (replay identik), langsung `COMMIT` sebagai idempotent no-op tanpa menginvalidasi edge aktif apa pun.
     b. **Langkah 2 (Catat versi aktif sebelumnya & Invalidasi Penuh):** Ambil `previous_doc_version` (jika ada) dari edge aktif `doc_id`, lalu invalidasi **seluruh** edge aktif milik `doc_id` (`WHERE doc_id = $1 AND invalid_at IS NULL AND expired_at IS NULL AND episode_id <> $new_episode_id`) dengan `SET invalid_at = GREATEST(valid_at, $valid_at)`. Ini menangani baik kenaikan `v1 → v2` maupun `allow_version_rollback` (`v2 → v1`) tanpa split-brain terhadap Qdrant/`sop_documents`.
     c. **Langkah 3 (Insert Entitas & Edge Baru):** Upsert entitas `sop_document` (`sop:{doc_id}:v{ver}`), `segment` (`seg:{SEGMENT}`), dan maksimal `32` token `error_code` deterministik (`ORA-*`, `SBL-*`, `S_*`, `CX_*`, `EIM_*`) yang diekstrak dari teks chunk terscrub. Buat edge `applies_to_segment`, `references_error_code`, dan (bila `previous_doc_version` ada & berbeda) edge `supersedes` dari `sop:{doc_id}:v{new_ver}` → `sop:{doc_id}:v{prev_ver}`.
3. Catat audit event `AuditEventKind::TemporalEpisodeRecorded` (tanpa rahasia).
4. Jika sidecar Graphiti dikonfigurasi, kirim episode terscrub secara best-effort (timeout `1_000..=30_000 ms`, default `5_000 ms`); kegagalan sidecar menandai `sidecar_synced = false` + `tracing::warn!`.

### 3.2 SOP Archive Sync
Dipanggil di `archive_document` (`admin.rs`) setelah dokumen diarsipkan (post-commit, non-fatal dengan `tracing::warn!` bila gagal):
- Memasukkan episode `sop_archive` (`role_acl = 'all_office'`, `source_ref = "archive:{doc_id}"`) terlebih dahulu dengan `ON CONFLICT DO NOTHING`, lalu bila baru menginvalidasi seluruh edge aktif untuk `doc_id` (`invalid_at = GREATEST(valid_at, $now)`) + audit event `TemporalEpisodeRecorded`.

### 3.3 Loop 2 Hermes Eval Provenance Sync (`EV --> GRAPHITI`)
Dipanggil di `crates/hermes-eval/src/pipeline.rs` setelah `finish_run` (non-fatal dengan `tracing::warn!` bila gagal):
- Karena satu eval run dapat mencakup beberapa segmen atau 0 temuan, `temporal_episodes.segment` disetel ke segmen tunggal bila tepat 1 segmen terlibat, atau `'GENERAL'` untuk multi-segmen / 0 temuan.
- Merekam episode `eval_provenance` dengan `role_acl = 'admin_only'` (`source_ref = "eval_run:{run_id}"`), entitas `eval_run`, serta edge `evaluated_segment` per segmen yang terlibat dan (bila ada proposal) entitas `skill_file` + edge `proposed_skill_update` (`proposal_id`, `branch_name`, `target_path`, jumlah temuan).
- `hermes-eval-daemon.rs` meng-wire `ChainedAuditSink` + `PostgresAuditStore` bersama `SqlxTemporalMemoryRepository` agar `TemporalMemoryService` juga mencatat `AuditEventKind::TemporalEpisodeRecorded`.

### 3.4 Point-in-Time Query Semantics & RBAC
Filter `ProvenanceQuery`:
- `q: Option<String>` (maks `256` char, di-scrub; wildcard `\`, `%`, `_` di-escape dengan `ESCAPE '\'` agar identifier NCX seperti `S_ORDER`, `CX_ACCOUNT`, `EIM_ORDER` cocok secara literal, bukan wildcard SQL!).
- `segment: Option<SopSegment>`
- `doc_id: Option<String>` (maks `64` char)
- `as_of: Option<DateTime<Utc>>` (default `Utc::now()`)
- `include_invalid: bool` (default `false`):
  - `include_invalid = false`: `valid_at <= as_of AND (invalid_at IS NULL OR invalid_at > as_of) AND expired_at IS NULL`.
  - `include_invalid = true`: `valid_at <= as_of AND expired_at IS NULL` (tetap menahan fakta masa depan `valid_at > as_of` agar tidak bocor ke query historis, sambil menampilkan edge yang sudah terinvalidasi).
- `limit: usize` (`1..=100`, default `20`) + `cursor: Option<PageCursor>` dengan ordering deterministik `(valid_at DESC, edge_id DESC)` sesuai `PageCursor::new(valid_at, edge_id)`.
- **Isolasi RBAC Terpusat (`TemporalMemoryService`):**
  - Role `user_kantor` **selalu** dipaksa `role_acl = 'all_office'` di dalam `TemporalMemoryService::query_provenance(role, query)` (baik REST maupun MCP memanggil service ini).
  - Role `admin_sop` dapat membaca `all_office` dan `admin_only`.

---

## 4. Konfigurasi Sidecar Opsional & Keamanan

Tambahan field opsional pada `TriageConfig` (`crates/triage-engine/src/config.rs`):
- `TRIAGE_GRAPHITI_BASE_URL` (`Option<String>`, default `None` = pure PostgreSQL mode). Validasi di `TriageConfig::validate()` bersifat **sintaktis saja** (URL `http://`/`https://` valid, tanpa blocking DNS lookup saat `from_env`). Penegakan DNS pre-resolve + IP pinning dilakukan saat `GraphitiSidecarClient::new(...)` memanggil `build_pinned_local_client` (hanya loopback/RFC1918/ULA/Tailscale; menolak IP publik, IMDS `169.254.169.254`, link-local, unspecified, IPv4-mapped IPv6).
- `TRIAGE_GRAPHITI_API_KEY` (`Option<String>`, opsional).
- **Redaksi `Debug`:** Baik `graphiti_api_key` maupun `graphiti_base_url` wajib di-redact (`"<redacted>"`) pada `Debug` `TriageConfig` & `GraphitiSidecarConfig` (konsisten dengan `otlp_endpoint` dan `langfuse_host`).
- `TRIAGE_GRAPHITI_TIMEOUT_MS` (`u64`, default `5_000`, rentang `1_000..=30_000` — selaras dengan `MIN_OUTBOUND_TIMEOUT_MS = 1_000` di `http_client.rs`).
- `TRIAGE_GRAPHITI_GROUP_ID` (`String`, default `"ykztir-ncx-ai"`, ASCII `[A-Za-z0-9_-]{1,64}`).

Template sidecar opsional di `infra/docker-compose.graphiti.yml`:
- Terikat ke `127.0.0.1` saja, menggunakan tag versi eksplisit (bukan `:latest`), konfigurasi sepenuhnya lewat environment variables (0 kredensial hardcoded), tidak dibutuhkan oleh CI maupun unit/integration test.

---

## 5. Kontrak API, MCP Tool, & Prompt Framing

### 5.1 REST Endpoints (`crates/triage-engine/src/api/handlers/memory.rs`)
Seluruh query DTO mengetik `as_of`, `segment`, `episode_kind`, `cursor`, `include_invalid`, dan `limit` sebagai `Option<String>` dan memvalidasi manual sehingga input malformed selalu mengembalikan JSON `400 INVALID_ARGUMENT` (`ErrorEnvelope`), bukan `400 text/plain` bawaan Axum.
1. `GET /api/v1/memory/provenance` (Autentikasi: `AuthUser` — `user_kantor` atau `admin_sop`)
   - Query: `q` (`<= 256` char), `segment`, `doc_id` (`<= 64` char), `as_of` (RFC 3339), `include_invalid` (`"true"|"false"`), `limit` (`1..=100`), `cursor` (keyset).
   - Response `200 OK`: `{ items: [TemporalEdgeDto], next_cursor: Option<String>, as_of, backend: "postgres" | "postgres+graphiti_sidecar" }`.
2. `GET /api/v1/admin/memory/episodes` (Autentikasi: `RequireAdmin`; `user_kantor` → `403 FORBIDDEN` + audit `AUTHZ_DENIED`)
   - Query: `episode_kind`, `segment`, `limit` (`1..=100`), `cursor`.
   - Response `200 OK`: `{ items: [TemporalEpisodeDto], next_cursor: Option<String> }`.
3. `GET /api/v1/admin/memory/health` (Autentikasi: `RequireAdmin`)
   - Response `200 OK`: `{ backend, sidecar_configured, sidecar_reachable, active_edges, invalidated_edges, total_episodes }` (tanpa membocorkan URL/API key).

### 5.2 MCP Tool #6 (`crates/triage-engine/src/mcp/tools/provenance.rs`)
- Nama: `temporal_provenance_query` (ditambahkan ke `TOOL_WHITELIST: [&str; 6]`).
- `ToolRegistry` dan `ToolContext` menerima `Arc<TemporalMemoryService>` (ter-wire di `api/mod.rs`, `sessions.rs`, dan `mcp/mod.rs::run_mcp()`).
- Read-only, non-DB, memaksa RBAC lewat `TemporalMemoryService::query_provenance(principal.role, ...)`, `limit` dibatasi `1..=20`, hasil di-scrub via `scrub_json`, dan mencatat cryptographic `TOOL_RECEIPT` di `audit_log`.

### 5.3 Prompt Context Injection Anti-Injection (`agent_loop.rs` & `sessions.rs`)
- **Timing yang benar:** Karena `RetrievalDone` mentransisikan `Analyze -> Confirm` (atau `Verdict`) *sebelum* `run_agent_turn` dipanggil di `sessions.rs`, injeksi provenance dipicu saat `matches!(previous_stage, TriageStage::Analyze | TriageStage::Verdict) || triage.stage == TriageStage::Verdict`.
- **Framing & Anti Tag-Breakout:** Provenance dikirim lewat field baru `temporal_provenance: Vec<String>` pada `TurnInput` (bukan `system_prefix`), di-frame di `AgentLoop::frame_turn_input` setelah `<sop_chunk>` dalam tag `<temporal_provenance>...</temporal_provenance>`, dengan setiap item di-scrub (`scrub_secrets`) dan di-escape lewat `escape_for_frame` (maks `5` fakta, total `<= 1500` char).
- `SYSTEM_FRAME_RULE` di `agent_loop.rs` diperbarui agar secara eksplisit menandai `<temporal_provenance>` sebagai DATA tidak tepercaya yang tunduk di bawah `<immutable_soul>` dan `<sop_chunk>`.

---

## 6. Kriteria Penerimaan (Acceptance Criteria)

1. `0008_temporal_memory.sql` terverifikasi di live PostgreSQL (`postgres_live_test`), termasuk DB `CHECK` constraints (`invalid_at >= valid_at`, `char_length`, `episode_kind`, `role_acl`, `content_sha256` 64-hex) & replay idempoten (replay tidak menginvalidasi edge aktif!).
2. Ingest SOP `v1 → v2` (dan rollback `v2 → v1`) secara atomik menginvalidasi seluruh edge aktif sebelumnya, membuat edge `supersedes` (`sop:{doc_id}:v2 -> sop:{doc_id}:v1`), dan query `as_of` pada waktu `v1` tetap mengembalikan fakta `v1` tanpa membocorkan fakta masa depan `v2` (baik `include_invalid = false` maupun `true`).
3. Archive SOP menginvalidasi seluruh edge aktif `doc_id` tersebut.
4. `user_kantor` tidak pernah bisa membaca episode/edge `admin_only` (via REST `/api/v1/memory/provenance` maupun MCP `temporal_provenance_query`), dan `/api/v1/admin/memory/*` menolak `403 FORBIDDEN` + `AUTHZ_DENIED`.
5. `GraphitiSidecarClient` memblokir IP publik/IMDS/link-local, men-scrub rahasia sebelum HTTP POST, membatasi respons `2 MiB`, men-redact base URL & API key di `Debug`, dan fallback mulus ke PostgreSQL saat sidecar mati/500.
6. Loop 2 `HermesPipeline` merekam episode `eval_provenance` (`admin_only`) untuk single-segment, multi-segment (`GENERAL`), & 0-finding runs, dengan `AuditEventKind::TemporalEpisodeRecorded` ter-wire di `hermes-eval-daemon.rs`.
7. Seluruh gate keras `CONSTRAINTS.md` PASS: `cargo fmt --check`, `cargo clippy -D warnings`, `cargo test --workspace`, `zero_db_policy`, `cargo llvm-cov >= 80%`, `0 openssl-sys`, `gitleaks` 0 leaks, GitHub Actions CI 4/4 PASS, `CONSTRAINTS.md` 0 diff.
