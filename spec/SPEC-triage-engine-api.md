# Spec: On-Prem 4-Stage Triage Engine & Non-DB Knowledge Automation (`crates/triage-engine`) — V1 (100% Pure Rust)

- **Module ID:** `triage-engine-api` (ref: [capability-map.md](capability-map.md))
- **Design Reference:** [DESIGN.md](../DESIGN.md) (Design 2.5 — [ADR-002](../docs/adr/ADR-002-internal-siebel16-oracle12c-zero-db-advisory-and-knowledge-automation.md) & [ADR-003](../docs/adr/ADR-003-pure-rust-backend-workspace.md))
- **PRD Reference:** [PRD.md](../PRD.md) (PRD 2.5 — FR-3 4-Stage Triage, FR-4 Non-DB Automation, FR-5 Observability, NFR Identity & Audit)
- **Quality Contract:** [CONSTRAINTS.md](../CONSTRAINTS.md) (Floor §1, Blocking Gates §2, Exceptions §4 `E1`)
- **Upstream Contracts (DONE):** [crates/sop-core](../crates/sop-core/src/lib.rs) (`IngestResult`, `SopChunk`, `ExtractedAsset`, `AssetReviewStatus`, `scrub_secrets`) dan [SPEC-sop-memory-rag.md](SPEC-sop-memory-rag.md) §5 (`SopRetriever`, `SearchRequest`, `SearchResponse`, `MatchStatus`, `SopVectorStore`, `PartialUpsertReport`)
- **Empirical Basis:** [infra/HARDWARE-SIZING.md](../infra/HARDWARE-SIZING.md) §2b (batas beban) & §1b–§1c (Spike S2/S2b); baseline VM terukur 2026-11-29 (lihat §13)
- **Revision:** `v2 — 2026-11-30, menutup seluruh temuan audit AGY atas commit 4596713` (§0.1) sebelum Plan disetujui & TDD dimulai
- **Status:** `Draft v2 (Phase 1 — Spec) — siap re-audit AGY; belum ada kode Rust`

---

## 0. Kontrak Ringkas

- **TUJUAN:** Menyediakan API Axum + state machine 4-tahap + automasi non-DB yang **grounded** pada Modul #2 dan **berdiri 100% on-prem**, tanpa koneksi Oracle 12c dan tanpa eksekusi ke server Siebel 16.
- **DELIVERABLE:** Crate `crates/triage-engine` (library + binary `triage-api` + binary `triage-mcp`), migrasi SQL `sqlx`, dan test suite offline + live-gated.
- **BATASAN:** Tidak menyentuh parsing dokumen (Modul #1), tidak mengubah skema Qdrant (Modul #2), tidak membuat UI (Modul #4), tidak menambah crate Oracle/SSH, tidak menurunkan `CONSTRAINTS.md`.
- **ASUMSI:** seluruh keputusan arsitektur kini **DECIDED** (§14, D1–D10) — tidak ada asumsi terbuka yang memblokir implementasi.

### 0.1 Perubahan pada revisi v2 (jawaban audit AGY)

| Temuan | Penyelesaian di dokumen ini |
| :--- | :--- |
| **C1** Deadlock `ConfirmedAnalysis` vs `NoSopMatch` | §5.1: `ConfirmedAnalysis` menjadi **enum** `Grounded { citations, confirm_turn_index }` / `NoSopMatch { gap_id, confirm_turn_index }` |
| **C2** *Split-brain* ingest | §3.1 + §8.4: DTO `IngestRegisterRequest`; vektor **lebih dulu**, registry+audit **sesudah** commit; kunci `pg_advisory_xact_lock(hashtext(doc_id))` |
| **C3** Dependency & coverage offline | §2 (`runtime-tokio` + `tls-rustls`, `rust_crypto`, `password_hash::rand_core::OsRng`, `reqwest-rustls`) & §12 (5 trait repository + fake in-memory, bin < 25 baris, path live test tanpa subfolder) |
| **C4** Sesi terkunci | §3.1: `POST /sessions/{id}/close` (idempoten, diaudit) |
| **I5** Preview admin | §3.1 + §8.2b: `GET /admin/assets/{asset_id}/preview` (`ADMIN_ASSET_PREVIEWED`), endpoint user tetap `approved`-only |
| **I6** Similar docs | §3.1: `GET /admin/documents/similar` → `SopRetriever::find_similar_active_documents` |
| **I7** `content_sha256` aset | §4.2 + §8.2/§8.4: kolom baru, ETag, aturan pertahankan `approved` |
| **I8** Turn paralel | §3.1 + §4.4: guard in-flight → `409 STAGE_CONFLICT`, `UNIQUE (session_id, turn_index, role)` |
| **I9** Logout & JWT di query | §7: klaim `fid`, body logout opsional, larangan `?token=` |
| **I10** Presisi timestamp audit | §4.3: milidetik di Rust, hash nilai eksak, `verify` membaca `record_hash` baris `from_seq-1` |
| **I11** Path `E1` | §12: `src/jev/` + re-export via `agent::provider` |
| **I12** Principal `triage-mcp` | §9: principal default *least-privilege* + ownership check |
| **I13** Pecah Task 7 | [plan](../tasks/plan-triage-engine-api.md) & [todo](../tasks/todo-triage-engine-api.md): Task 7a/7b/7c |
| **Minor** | §3.2/§3.3 (semantik timeout SSE), §2.2/§6.6 (`.no_proxy()` + `redirect::Policy::none()`), §6.8 (delimiter untrusted + advisory SELECT vs eksekusi), §8.2 (filter `asset_ids` approved sebelum `citations`), §14 (D1–D10 DECIDED) |

---

## 1. Objective

Membangun crate **Rust 2021** `crates/triage-engine` yang:
1. **Mengunci disiplin `INTERVIEW → ANALYZE → CONFIRM → VERDICT` secara compile-time + guard runtime**, sehingga *Zero-Premature-Verdict = 100%* dan `VERDICT` mustahil tercapai tanpa konfirmasi eksplisit pengguna **dan** bukti yang sah (sitasi SOP, atau `gap_id` untuk jalur `NoSopMatch`).
2. **Menjembatani Modul #2 tanpa mengubahnya:** `SearchRequest` diisi apa adanya dari principal JWT, dan `MatchStatus::NoSopMatch` **wajib** menjadi *SOP-Gap* + jawaban penolakan terarah (bukan karangan langkah).
3. **Menegakkan Zero Direct DB / Zero Prod Execution (ADR-002)** secara struktural: tidak ada driver Oracle, tidak ada SSH runner, tidak ada `Command::new` di crate ini; referensi query `SELECT` diagnostik diperbolehkan sebagai **teks advisory**, sedangkan permintaan eksekusi/`UPDATE`/DDL/SSH selalu ditolak (§6.8).
4. **Menahan beban agen nyata (Agent-Loop Hardening):** stop caps, kompaksi 75%, *tool error-as-observation*, *cryptographic tool receipts* ber-`prev_hash`, *provider fallback chain*, dan *tolerant tool-call parser* — semuanya teruji offline.
5. **Menjaga identitas & audit:** Office 2-Tier RBAC (`user_kantor` / `admin_sop`), `argon2id`, JWT ≤ 15 menit + refresh ≤ 8 jam, *Immutable Audit Log* append-only ber-rantai hash.
6. **Menjaga rahasia:** Secret Scrubber `sop-core` dijalankan pada **pesan chat, paste log, hasil tool, baris audit, atribut OTel/Langfuse, dan payload Jev (`E1`)**.
7. **Melayani aset SOP secara aman:** *Asset Review Gate* (`approved` untuk user) + jalur *preview* khusus Admin + *Document Listing* kanonik untuk Panel Admin (Modul #4).

**Batas tanggung jawab (Out of Module #3):**
- Parsing/ingest dokumen dan pemanggilan Vision-LLM: Modul #1 (CLI `sop-ingestion`). Modul #3 hanya **mendaftarkan** `IngestResult` dan meneruskannya ke `SopVectorStore::upsert_ingest_result`.
- Embedding, Qdrant, versioning vektor: Modul #2. UI/SSE client: Modul #4. Model serving: proses terpisah. Fase 2–3: di luar cakupan.

---

## 2. Tech Stack & Keputusan Crate (versi & fitur terverifikasi 2026-11-30)

| Kebutuhan | Pilihan (versi + fitur) | Bukti verifikasi |
| :--- | :--- | :--- |
| HTTP server | `axum = "0.8.9"` | `cargo search axum` di `lightvela-vm` |
| Middleware/limit | `tower = "0.5.3"`, `tower-http = "0.7.1"` (`trace`, `limit`, `compression`, `timeout`, `ServeDir`) | `cargo search` |
| Async runtime | `tokio = "1"` (+ fitur `signal`, `fs`; sudah ada `rt-multi-thread`, `net`, `sync`, `time`) | workspace |
| PostgreSQL | `sqlx = "0.9.1"`, `default-features = false`, features `["runtime-tokio", "tls-rustls", "postgres", "chrono", "uuid", "json", "migrate"]` | docs.rs feature list 0.9.1: **tidak ada** `runtime-tokio-rustls` (dihapus) — benar sesuai temuan AGY |
| JWT | `jsonwebtoken = "12.0.0"`, `default-features = false`, features `["rust_crypto"]` | docs.rs 12.0.0: fitur kripto = `aws_lc_rs` **atau** `rust_crypto`; deklarasi crate di **Task 2** |
| Password hashing | `argon2 = "0.6.0"`; salt 16 B otomatis dari backend `getrandom` OS pada `password_hash::PasswordHasher::hash_password` (**tanpa** dep `rand`/`OsRng` eksplisit; sumber entropi OS yang sama) | `password-hash 0.6.1` API; deklarasi crate di **Task 2** |
| LLM orchestration | `rig-core = "0.47.1"` (sesuai ADR-003) | `cargo search rig-core` |
| MCP server | `rmcp = "1.4.0"` (**D1 DECIDED**: tetapkan 1.4.0; kesesuaian API dibuktikan Spike S4) | ADR-003 + `cargo search rmcp` (terkini 3.12.0, **tidak** dipakai) |
| OTel | `opentelemetry = "0.33.1"`; `opentelemetry-otlp = "0.33.1"`, `default-features = false`, features `["trace", "http-proto", "reqwest-client", "reqwest-rustls", "tls-ring"]` (nol OpenSSL); **deklarasi ditunda ke Task 7c** | docs.rs 0.33.1: tersedia `reqwest-rustls`, `tls-ring`, `http-proto` |
| SSE stream | `async-stream = "0.3.6"`, `tokio-stream = "0.1.19"`, `futures-util = "0.3.34"`, `axum::response::sse` | `cargo search` |
| Logging | `tracing = "0.1"`, `tracing-subscriber = "0.3.23"` (`json`, `EnvFilter`) | `cargo search` |
| Domain types | `sop-core` (path), `sop-memory-rag` (path), `serde`, `serde_json`, `schemars 0.8`, `thiserror`, `chrono`, `sha2`, `hex = "0.4.3"`, `uuid` (fitur `v4`,`v5`,`serde`) | workspace + `cargo search hex` |
| HTTP client (LLM/OTLP/Jev) | `reqwest = "0.12"` `default-features = false`, features `["json", "rustls-tls"]` | sudah ada di workspace (dipakai Modul #1) |
| Test dev-deps | `wiremock = "0.6.5"`, `tower` (`ServiceExt::oneshot`), `sop-test-support` (path), `tempfile` | `cargo search` |

**Aturan build & keamanan dependensi:**
- **Bukti wajib di Task 1:** `cargo tree -i openssl-sys` kosong (nol OpenSSL) dan `cargo tree -e features -p sqlx` menunjukkan `runtime-tokio` + `tls-rustls`.
- **Dilarang** menambah `oracle`/`sibyl`/`oci`/`odpi`, `russh`/`ssh2`/`openssh`/`async-ssh2-tokio`, atau memanggil `Command::new("sqlplus"|"ssh")`. Test `zero_db_policy` diperluas ke `crates/triage-engine/src`.
- **Tidak ada** `unsafe`, `#[allow(...)]`, `.unwrap()`/`.expect()` pada input runtime, `todo!()`, `#[ignore]`.
- **Tidak ada crate rate-limit baru:** limiter memakai `tokio::sync::Mutex` + sliding window.

### 2.1 Spike wajib (blocking)
- **Spike S4 — `rmcp 1.4.0`:** buktikan macro/trait yang tersedia dapat mengekspos 5 tool §9 + server stdio tanpa socket jaringan. Bila 1.4.0 tidak memenuhi, **hentikan** dan ajukan amandemen ADR (bukan naik versi diam-diam).
- **Spike S5 — `rig-core 0.47.1`:** buktikan completion + tool-call *round-trip* ke endpoint OpenAI-compatible `mistral.rs` (`:8000`). Adapter terisolasi di `agent/provider/rig_adapter.rs`.

### 2.2 Klien HTTP keluar (wajib, semua panggilan)
Semua `reqwest::Client` untuk LLM, OTLP, dan Jev dibangun di satu fungsi `build_outbound_client()` dengan: `.no_proxy()`, `redirect::Policy::none()`, `timeout` eksplisit, `danger_accept_invalid_certs(false)`, dan tanpa `cookie_store`. Tujuannya mencegah *proxy env hijack* dan *redirect-based SSRF* ke jaringan intranet. Test `outbound_client_test` memastikan konfigurasi tersebut (tanpa memanggil jaringan).

---

## 3. HTTP API (Axum) — Permukaan Resmi V1

**Prinsip:** klien **tidak pernah** mengirim `stage`; transisi hanya dihitung server. `x-request-id` (UUIDv4) dibuat server bila tidak ada, dikembalikan di header + event `done` + baris audit. **JWT tidak pernah diterima dari query string** (§7).

### 3.1 Rute

| Method | Path | Auth | Body / Query | Sukses | Error utama |
| :--- | :--- | :--- | :--- | :--- | :--- |
| `GET` | `/healthz` | publik | — | `200 {status:"ok", version}` | — |
| `GET` | `/readyz` | publik | — | `200` bila PG+Qdrant+provider ok | `503 DEPENDENCY_UNAVAILABLE` |
| `POST` | `/api/v1/auth/login` | publik | `{username, password}` | `200 {access_token, expires_in, refresh_token, user}` | `401 INVALID_CREDENTIALS`, `423 ACCOUNT_LOCKED`, `429 RATE_LIMITED` |
| `POST` | `/api/v1/auth/refresh` | publik | `{refresh_token}` | `200` (rotasi, token lama dicabut) | `401 INVALID_REFRESH_TOKEN`, `401 REFRESH_REUSE_DETECTED` |
| `POST` | `/api/v1/auth/logout` | bearer | `{refresh_token?}` (opsional; bila absen, cabut family dari klaim `fid`) | `204` | `401` |
| `GET` | `/api/v1/auth/me` | bearer | — | `200 {user_id, username, role, expires_at}` | `401` |
| `POST` | `/api/v1/sessions` | bearer | `{segment?}` | `201 {session_id, stage:"INTERVIEW", slots, created_at}` | `429 SESSION_LIMIT` |
| `GET` | `/api/v1/sessions` | bearer | `?limit=&cursor=&include_closed=` | `200 {items, next_cursor}` (milik sendiri) | — |
| `GET` | `/api/v1/sessions/{id}` | bearer (owner/admin) | `?after_turn=` | `200 {session_id, stage, slots, fast_path, closed_at, messages[]}` | `404 SESSION_NOT_FOUND` |
| `POST` | `/api/v1/sessions/{id}/messages` | bearer (owner) | `{content, log_paste?}` | `200 text/event-stream` atau `200 JSON` (`?stream=false`) | `409 STAGE_CONFLICT` (turn paralel/ sesi ditutup), `413`, `422 LOOP_BUDGET_EXHAUSTED`, `503 MODEL_UNAVAILABLE`, `504 TURN_TIMEOUT` (hanya non-SSE) |
| `POST` | `/api/v1/sessions/{id}/close` | bearer (owner/admin) | — | `200 {session_id, closed_at, already_closed}` — **idempoten**, diaudit `SESSION_CLOSED` | `404` |
| `POST` | `/api/v1/sessions/{id}/handover` | bearer (owner) | — | `201 {handover_id, markdown, citations}` | `409 STAGE_CONFLICT` (belum `VERDICT`) |
| `GET` | `/api/v1/assets/{asset_id}` | bearer | — | `200` byte gambar (`approved`-only) + `ETag` | `404 ASSET_NOT_FOUND` (termasuk pending/rejected — tanpa bocor status) |
| `GET` | `/api/v1/admin/documents` | admin | `?segment=&source_type=&q=&include_archived=&limit=&cursor=` | `200 {items:[... assets_pending, gaps_open], next_cursor}` | `403 FORBIDDEN` |
| `GET` | `/api/v1/admin/documents/similar` | admin | `?title=&segment=&limit=` | `200 {items:[SimilarDocCandidate]}` (`SopRetriever::find_similar_active_documents`) | `400 INVALID_ARGUMENT` (judul kosong), `403` |
| `POST` | `/api/v1/admin/ingest-results` | admin | `IngestRegisterRequest` | `201 {upsert: UpsertReport, doc_id, doc_version, active_version}` | `409 STALE_VERSION_REJECTED`, `409 SCHEMA_MISMATCH`, `413` |
| `POST` | `/api/v1/admin/documents/{doc_id}/archive` | admin | — | `200 {doc_id, archived_at, points_deactivated}` | `404 DOCUMENT_NOT_FOUND` |
| `GET` | `/api/v1/admin/documents/{doc_id}/consistency` | admin | — | `200 {consistent, registry_version, vector_version}` | `404` |
| `GET` | `/api/v1/admin/assets` | admin | `?review_status=&doc_id=&limit=&cursor=` | `200 {items:[... content_sha256, review_status], next_cursor}` | `403` |
| `GET` | `/api/v1/admin/assets/{asset_id}/preview` | admin | — | `200` byte gambar **termasuk** `pending_review`/`rejected` (untuk keperluan review) | `404` |
| `POST` | `/api/v1/admin/assets/{asset_id}/review` | admin | `{decision, note?}` | `200 {asset_id, review_status, reviewed_at}` | `404`, `409 REVIEW_CONFLICT` |
| `GET` | `/api/v1/admin/gaps` | admin | `?status=&segment=&limit=&cursor=` | `200 {items, next_cursor}` | `403` |
| `PATCH` | `/api/v1/admin/gaps/{gap_id}` | admin | `{status}` | `200 {gap_id, status, updated_at}` | `404` |
| `GET` | `/api/v1/admin/audit` | admin | `?from=&to=&event_type=&actor_id=&limit=&cursor=` | `200 {items, next_cursor}` (read-only) | `403` |
| `GET` | `/api/v1/admin/audit/verify` | admin | `?from_seq=&to_seq=` | `200 {checked, first_broken_seq, head_hash}` | `500 AUDIT_CHAIN_BROKEN` |

**DTO registrasi (menutup temuan C2):**

```rust
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct IngestRegisterRequest {
    pub ingest: sop_core::IngestResult,
    #[serde(default)]
    pub allow_version_rollback: bool, // default false -> diteruskan ke UpsertOptions
}
```

**Statik portal (Modul #4):** `ServeDir` di `/app/{*path}` hanya aktif bila `TriageConfig.portal_static_dir` di-set (default `None`).

### 3.2 Protokol SSE (`POST /sessions/{id}/messages`)

Header: `Content-Type: text/event-stream`, `Cache-Control: no-store`, `X-Accel-Buffering: no`. Event (`event:` + `data:` JSON):

| Event | Payload | Kapan |
| :--- | :--- | :--- |
| `stage` | `{stage, previous_stage, fast_path, turn_index}` | setiap giliran |
| `token` | `{delta}` | token jawaban mengalir (ter-scrub) |
| `slots` | `{slots, missing[]}` | setelah ekstraksi/koreksi slot |
| `tool_call` | `{tool_name, step, args_sha256, receipt_seq}` | sebelum eksekusi tool |
| `tool_result` | `{tool_name, is_error, duration_ms, receipt_seq, summary}` | setelah eksekusi tool (`summary` ≤ 500 char) |
| `citations` | `{status, hits:[{doc_id, source_filename, segment, doc_version, section_heading, content_sha256, asset_ids[]}]}` | akhir `ANALYZE`/`CONFIRM`/`VERDICT`; `asset_ids` **hanya** yang `approved` (§8.2) |
| `notice` | `{code, message}` | peringatan non-fatal (`PROVIDER_FALLBACK`, `CONTEXT_COMPACTED`, `ZERO_DB_REFUSAL`, `INJECTION_REFUSED`) |
| `done` | `{request_id, trace_id, stage, verdict_kind, audit_seq, partial}` | **selalu** terakhir, juga saat gagal |
| `error` | `{code, message, request_id}` | kegagalan fatal (diikuti `done {partial:true}`) |

**Semantik timeout & kegagalan (menutup minor audit):**
- `wall_clock_ms` (60 s) terlampaui pada mode non-SSE (`?stream=false`) → respons tunggal `504 TURN_TIMEOUT`.
- Pada mode SSE: **tidak** ada HTTP 504 setelah header terkirim → diirim `event: error {code:"TURN_TIMEOUT"}` lalu `event: done {partial:true}`, koneksi ditutup rapi. Sesi tetap hidup dan turn dapat diulang.
- `done` wajib terkirim tepat sekali; drop klien tidak membatalkan penulisan audit (`STAGE_TRANSITION`/`TOOL_RECEIPT` tetap tercatat).
- `KeepAlive` 15 s.

### 3.3 Batas, middleware & guard paralel
- `DefaultBodyLimit::max(1 MiB)` global; `log_paste` ≤ **200 KB**; `content` ≤ 16 KB → `413 PAYLOAD_TOO_LARGE`.
- Rate limit in-memory: **30 req/menit per `user_id`**; login **10/menit** per `username` + hash IP; **3 sesi aktif** per user (`SESSION_LIMIT`; sesi ditutup lewat `/close` atau `closed_at` diisi otomatis setelah 24 jam idle).
- **Guard turn paralel (menutup I8):** per `session_id` ada `InFlightTurnGuard` (`tokio::sync::Mutex<HashMap<Uuid, Instant>>`) — permintaan kedua untuk sesi yang sama selagi turn berjalan → `409 STAGE_CONFLICT {details:{reason:"TURN_IN_FLIGHT"}}`, **tanpa** memanggil LLM. Guard dilepas via RAII (juga saat panik/timeout), dan entri kedaluwarsa > 90 s dibersihkan agar map tidak tumbuh.
- `ConcurrencyLimitLayer(64)` + `TimeoutLayer(90 s)` pada router (agent loop sendiri 60 s).
- `TraceLayer` tanpa header `authorization`/`cookie`; `CompressionLayer` untuk JSON (bukan SSE).

---

## 4. PostgreSQL 16 — Skema & Migrasi (sqlx)

Target produksi **PostgreSQL 16**; VM dev **PostgreSQL 18.6** → migrasi wajib valid di **16 dan 18**. Skema memakai `TEXT + CHECK` (bukan `ENUM`).

### 4.1 Berkas migrasi (`crates/triage-engine/migrations/`, di-embed via `sqlx::migrate!("./migrations")`)

| File | Isi |
| :--- | :--- |
| `0001_auth.sql` | `users`, `refresh_tokens` |
| `0002_triage.sql` | `triage_sessions`, `triage_messages` (+ `UNIQUE (session_id, turn_index, role)`), `handover_notes` |
| `0003_sop_registry.sql` | `sop_documents`, `sop_assets` (+ `content_sha256`), `sop_gaps` |
| `0004_audit_chain.sql` | `audit_log` + indeks + trigger anti-mutasi + GRANT defensif |

### 4.2 Tabel

```sql
-- 0001_auth.sql
CREATE TABLE users (
    user_id            UUID PRIMARY KEY,
    username           TEXT NOT NULL UNIQUE,
    password_hash      TEXT NOT NULL,                 -- argon2id PHC string
    role               TEXT NOT NULL CHECK (role IN ('user_kantor','admin_sop')),
    is_active          BOOLEAN NOT NULL DEFAULT TRUE,
    failed_login_count INTEGER NOT NULL DEFAULT 0 CHECK (failed_login_count >= 0),
    locked_until       TIMESTAMPTZ,
    created_at         TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at         TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE UNIQUE INDEX users_username_lower_idx ON users (lower(username));

CREATE TABLE refresh_tokens (
    token_id     UUID PRIMARY KEY,
    user_id      UUID NOT NULL REFERENCES users(user_id) ON DELETE CASCADE,
    family_id    UUID NOT NULL,
    token_sha256 BYTEA NOT NULL UNIQUE,               -- sha256(token); token mentah tidak pernah disimpan
    issued_at    TIMESTAMPTZ NOT NULL,
    expires_at   TIMESTAMPTZ NOT NULL,
    revoked_at   TIMESTAMPTZ,
    replaced_by  UUID REFERENCES refresh_tokens(token_id)
);
CREATE INDEX refresh_tokens_user_idx ON refresh_tokens (user_id, family_id);
```

```sql
-- 0002_triage.sql
CREATE TABLE triage_sessions (
    session_id   UUID PRIMARY KEY,
    user_id      UUID NOT NULL REFERENCES users(user_id) ON DELETE CASCADE,
    segment      TEXT CHECK (segment IN ('EBIS','RETAIL','WIBS','GENERAL')),
    stage        TEXT NOT NULL CHECK (stage IN ('INTERVIEW','ANALYZE','CONFIRM','VERDICT')),
    fast_path    BOOLEAN NOT NULL DEFAULT FALSE,
    verdict_kind TEXT CHECK (verdict_kind IN ('grounded','no_sop_match')),
    slots        JSONB NOT NULL DEFAULT '{}'::jsonb,
    turn_count   INTEGER NOT NULL DEFAULT 0 CHECK (turn_count >= 0),
    hops         INTEGER NOT NULL DEFAULT 0 CHECK (hops >= 0),
    created_at   TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at   TIMESTAMPTZ NOT NULL DEFAULT now(),
    closed_at    TIMESTAMPTZ
);
CREATE INDEX triage_sessions_user_idx ON triage_sessions (user_id, closed_at, created_at DESC);
CREATE INDEX triage_sessions_active_idx ON triage_sessions (user_id) WHERE closed_at IS NULL;

CREATE TABLE triage_messages (
    message_id UUID PRIMARY KEY,
    session_id UUID NOT NULL REFERENCES triage_sessions(session_id) ON DELETE CASCADE,
    turn_index INTEGER NOT NULL CHECK (turn_index >= 0),
    role       TEXT NOT NULL CHECK (role IN ('user','assistant','tool','system')),
    content    TEXT NOT NULL,                          -- SELALU hasil scrub_secrets
    tool_name  TEXT,
    is_error   BOOLEAN,
    citations  JSONB,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    CONSTRAINT triage_messages_turn_unique UNIQUE (session_id, turn_index, role)
);
CREATE INDEX triage_messages_session_idx ON triage_messages (session_id, turn_index);

CREATE TABLE handover_notes (
    handover_id UUID PRIMARY KEY,
    session_id  UUID NOT NULL REFERENCES triage_sessions(session_id) ON DELETE CASCADE,
    created_by  UUID NOT NULL REFERENCES users(user_id),
    markdown    TEXT NOT NULL,
    citations   JSONB NOT NULL,
    created_at  TIMESTAMPTZ NOT NULL DEFAULT now()
);
```

```sql
-- 0003_sop_registry.sql
CREATE TABLE sop_documents (
    doc_id                  TEXT PRIMARY KEY,
    source_filename         TEXT NOT NULL,
    segment                 TEXT NOT NULL CHECK (segment IN ('EBIS','RETAIL','WIBS','GENERAL')),
    source_type             TEXT NOT NULL CHECK (source_type IN ('sop','domain_pack')),
    role_acl                JSONB NOT NULL,
    active_version          INTEGER NOT NULL CHECK (active_version > 0),
    latest_ingested_version INTEGER NOT NULL CHECK (latest_ingested_version > 0),
    valid_from              TIMESTAMPTZ NOT NULL,
    is_archived             BOOLEAN NOT NULL DEFAULT FALSE,
    chunk_count             INTEGER NOT NULL DEFAULT 0 CHECK (chunk_count >= 0),
    updated_at              TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX sop_documents_segment_idx ON sop_documents (segment, is_archived, updated_at DESC);

CREATE TABLE sop_assets (
    asset_id        TEXT PRIMARY KEY,                  -- "{doc_id}:v{version}:img{order_index}"
    doc_id          TEXT NOT NULL REFERENCES sop_documents(doc_id) ON DELETE CASCADE,
    doc_version     INTEGER NOT NULL CHECK (doc_version > 0),
    storage_uri     TEXT NOT NULL,                     -- "local://{doc_id}/v{version}/{filename}"
    mime_type       TEXT NOT NULL,
    content_sha256  TEXT NOT NULL CHECK (length(content_sha256) = 64), -- sha256 byte file aset lokal
    caption         TEXT NOT NULL DEFAULT '',          -- ter-scrub
    section_heading TEXT NOT NULL DEFAULT '',
    section_path    JSONB NOT NULL DEFAULT '[]'::jsonb,
    review_status   TEXT NOT NULL DEFAULT 'pending_review'
                    CHECK (review_status IN ('pending_review','approved','rejected')),
    reviewed_by     UUID REFERENCES users(user_id),
    reviewed_at     TIMESTAMPTZ,
    created_at      TIMESTAMPTZ NOT NULL DEFAULT now(),
    CONSTRAINT sop_assets_review_pairing CHECK (review_status = 'pending_review' OR reviewed_by IS NOT NULL)
);
CREATE INDEX sop_assets_review_idx ON sop_assets (review_status, doc_id);

CREATE TABLE sop_gaps (
    gap_id           UUID PRIMARY KEY,
    session_id       UUID REFERENCES triage_sessions(session_id) ON DELETE SET NULL,
    segment          TEXT NOT NULL CHECK (segment IN ('EBIS','RETAIL','WIBS','GENERAL')),
    query_hash       TEXT NOT NULL,                    -- sha256(query ter-scrub + segment)
    query_text       TEXT NOT NULL,                    -- ter-scrub
    status           TEXT NOT NULL DEFAULT 'open'
                     CHECK (status IN ('open','triaged','resolved','dismissed')),
    occurrence_count INTEGER NOT NULL DEFAULT 1 CHECK (occurrence_count >= 1),
    created_at       TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at       TIMESTAMPTZ NOT NULL DEFAULT now(),
    UNIQUE (query_hash, segment)
);
```

```sql
-- 0004_audit_chain.sql
CREATE TABLE audit_log (
    seq           BIGSERIAL PRIMARY KEY,
    recorded_at   TIMESTAMPTZ NOT NULL,                -- Nilai dari Rust (milidetik, ter-truncate)
    event_type    TEXT NOT NULL,
    actor_user_id UUID,
    session_id    UUID,
    request_id    TEXT NOT NULL,
    payload       JSONB NOT NULL DEFAULT '{}'::jsonb,  -- ter-scrub; tanpa token/kredensial
    prev_hash     TEXT NOT NULL CHECK (length(prev_hash) = 64),
    record_hash   TEXT NOT NULL UNIQUE CHECK (length(record_hash) = 64)
);
CREATE INDEX audit_log_event_idx ON audit_log (event_type, seq DESC);
CREATE INDEX audit_log_actor_idx ON audit_log (actor_user_id, seq DESC);

CREATE OR REPLACE FUNCTION audit_log_immutable() RETURNS trigger AS $$
BEGIN
    RAISE EXCEPTION 'AUDIT_LOG_IMMUTABLE: % ditolak pada audit_log', TG_OP;
END;
$$ LANGUAGE plpgsql;

CREATE TRIGGER audit_log_no_update_delete
    BEFORE UPDATE OR DELETE ON audit_log
    FOR EACH ROW EXECUTE FUNCTION audit_log_immutable();

DO $$
BEGIN
    IF EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'triage_app') THEN
        REVOKE UPDATE, DELETE, TRUNCATE ON audit_log FROM triage_app;
        GRANT SELECT, INSERT ON audit_log TO triage_app;
    END IF;
END $$;
```

### 4.3 Rantai hash audit (`prev_hash`) — presisi timestamp (menutup I10)

- Genesis: `prev_hash` = 64 karakter `0`.
- **`recorded_at` dihasilkan di Rust**, bukan oleh `now()` Postgres: `let ts = Utc::now();` lalu di-truncate ke **milidetik** — `let ts_ms = ts.with_nanosecond((ts.timestamp_subsec_nanos() / 1_000_000) * 1_000_000)?;` (setara `trunc_subsecs(3)`). Nilai `ts_ms` **yang sama** dipakai untuk menghitung hash **dan** di-bind eksplisit ke `INSERT` (kolom `recorded_at` tidak punya `DEFAULT`), sehingga hash tidak pernah bergantung pada pembulatan mikro-detik server.
- `record_hash = sha256_hex(prev_hash || LF || event_type || LF || recorded_at_rfc3339_millis || LF || actor_user_id || LF || session_id || LF || request_id || LF || canonical_json(payload))` (`LF` = satu newline; `canonical_json` = kunci terurut tanpa spasi). Format waktu wajib `SecondsFormat::Millis` + suffix `Z`.
- Penulisan (satu transaksi): `SELECT pg_advisory_xact_lock(hashtext('ykztir.audit_log.chain'))` → `SELECT record_hash FROM audit_log ORDER BY seq DESC LIMIT 1` → `INSERT (recorded_at, ...) RETURNING seq, record_hash`.
- **`verify(from_seq, to_seq)`:** anchor `prev_hash` dibaca dari baris `from_seq - 1` (`SELECT prev_hash, record_hash ...`) supaya verifikasi sebagian tetap benar; bila `from_seq <= 1` anchor = genesis. Verifikasi berurutan `ORDER BY seq` dan berhenti pada `first_broken_seq`.
- **Satu pintu tulis:** hanya `AuditChain::append(event)`. Event wajib: `LOGIN_SUCCESS`, `LOGIN_FAILED`, `LOGIN_LOCKED`, `LOGOUT`, `REFRESH_ROTATED`, `REFRESH_REUSE_DETECTED`, `SESSION_CREATED`, `SESSION_CLOSED`, `STAGE_TRANSITION`, `RETRIEVAL_QUERY`, `TOOL_RECEIPT`, `PROVIDER_FALLBACK`, `CONTEXT_COMPACTED`, `VERDICT_ISSUED`, `NO_SOP_MATCH_RECORDED`, `HANDOVER_GENERATED`, `ASSET_REVIEWED`, `ASSET_SERVED`, `ADMIN_ASSET_PREVIEWED`, `DOCUMENT_REGISTERED`, `DOCUMENT_ARCHIVED`, `GAP_UPDATED`, `AUTHZ_DENIED`, `INPUT_SCRUBBED` (hanya hitungan).

### 4.4 Guard turn paralel & konsistensi turn (menutup I8)
- Constraint DB `UNIQUE (session_id, turn_index, role)` membuat duplikasi turn mustahil meski guard in-memory gagal (mis. multi-replica di masa depan) → pelanggaran unique dipetakan ke `409 STAGE_CONFLICT {details:{reason:"TURN_IN_FLIGHT"}}`.
- `SESSION_LIMIT` dihitung hanya atas sesi `closed_at IS NULL` (partial index), sehingga sesi yang sudah ditutup tidak mengunci user.

---

## 5. 4-Stage State Machine + Fast Path

### 5.1 Tipe inti (`src/state/machine.rs`, `src/state/slots.rs`) — menutup C1

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum TriageStage { Interview, Analyze, Confirm, Verdict }

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Environment { Prod, Cons, Sit }

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TriageSlots {
    pub segment: Option<SopSegment>,
    pub environment: Option<Environment>,
    pub symptom: Option<String>,   // ter-scrub, minimal 8 karakter
    pub component: Option<String>,
    pub has_log_paste: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum VerdictKind { Grounded, NoSopMatch }

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Citation {
    pub doc_id: String,
    pub source_filename: String,
    pub segment: SopSegment,
    pub doc_version: NonZeroU32,
    pub section_heading: String,
    pub content_sha256: String,
    pub asset_ids: Vec<String>,   // hanya aset approved (§8.2)
}

/// Bukti bahwa SOP-Gap sudah benar-benar tercatat (§8.3). Tidak bisa dibuat sembarangan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordedGap {
    pub gap_id: Uuid,
    pub segment: SopSegment,
    pub occurrence_count: i32,
}

/// Satu-satunya bukti sah untuk masuk VERDICT. ENUM bertipe: tidak ada jalur "citations kosong".
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConfirmedAnalysis {
    /// Jalur normal: analisa bersitasi SOP (WAJIB non-empty).
    Grounded { citations: Vec<Citation>, confirm_turn_index: u32 },
    /// Jalur tanpa SOP: 0 langkah/0 perintah, wajib membawa gap yang sudah tercatat di DB.
    NoSopMatch { gap_id: Uuid, confirm_turn_index: u32 },
}

impl ConfirmedAnalysis {
    /// Err(SLOT_INCOMPLETE) bila citations kosong.
    pub fn grounded(citations: Vec<Citation>, confirm_turn_index: u32) -> Result<Self, TriageError>;

    /// Hanya bisa dibangun dari RecordedGap -> gap_id dijamin ada di sop_gaps.
    pub fn no_sop_match(gap: RecordedGap, confirm_turn_index: u32) -> Self;

    pub fn verdict_kind(&self) -> VerdictKind;   // Grounded | NoSopMatch
    pub fn citations(&self) -> &[Citation];      // [] untuk NoSopMatch
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StageSignal {
    SlotUpdate { slots: TriageSlots },
    RetrievalDone { matched: bool, citations: Vec<Citation>, gap: Option<RecordedGap> },
    Confirmation { decision: Confirmation },
    FollowUp,
    InjectionRefused,
    ZeroDbRefusal,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Confirmation { Yes, No, Ambiguous }
```

**Invarian compile-time:** varian `NoSopMatch` **tidak memiliki** field `citations` dan **tidak memiliki** field teks bebas → mustahil memuat langkah/perintah; satu-satunya cara membangunnya adalah dari `RecordedGap` yang berasal dari baris `sop_gaps`. Ini menyelesaikan deadlock C1: jalur tanpa-SOP kini sah menuju `VERDICT` tanpa melonggarkan aturan sitasi pada jalur bersitasi.

### 5.2 Tabel transisi (total & eksklusif)

| Dari | Sinyal | Ke | Guard |
| :--- | :--- | :--- | :--- |
| `INTERVIEW` | `SlotUpdate` (belum lengkap) | `INTERVIEW` | `turn_count < max_interview_turns (4)`; `≥ 4` → `notice SLOT_CHECKLIST` deterministik |
| `INTERVIEW` | `SlotUpdate` (lengkap) | `ANALYZE` | `fast_path = (turn_index == 0)`; `ANALYZE` **selalu** dijalankan |
| `ANALYZE` | `RetrievalDone { matched: true, citations }` | `CONFIRM` | `citations.len() >= 1` |
| `ANALYZE` | `RetrievalDone { matched: false, gap: Some(_) }` | `CONFIRM` | gap **sudah** tercatat sebelum sinyal ini (`RecordedGap`) |
| `ANALYZE` | `RetrievalDone { matched: false, gap: None }` | `ANALYZE` (tetap) | `500 INTERNAL` — sinyal tidak sah; tidak mungkin oleh konstruksi kode |
| `ANALYZE` | `Confirmation { Yes }` (what-if) | `VERDICT` | **DILARANG** — tidak ada arm; dijaga `match` exhaustive + test |
| `CONFIRM` | `Confirmation { Yes }` | `VERDICT` | wajib `ConfirmedAnalysis` (`grounded(...)?` atau `no_sop_match(RecordedGap, ..)`) |
| `CONFIRM` | `Confirmation { No }` | `INTERVIEW` | `hops += 1`; `hops > max_stage_hops (3)` → `422 STAGE_STALLED` |
| `CONFIRM` | `Confirmation { Ambiguous }` (≤ 2×) | `CONFIRM` | pertanyaan ya/tidak template deterministik; ke-3× dianggap `No` |
| `VERDICT` | `FollowUp` | `VERDICT` | retrieval ulang hanya bila query/segment berubah; `handover` diizinkan |
| `INTERVIEW/ANALYZE/CONFIRM` | `InjectionRefused` / `ZeroDbRefusal` | tetap | `notice` + audit `AUTHZ_DENIED`; stage tidak berubah |
| *semua* | sesi `closed_at IS NOT NULL` | tetap | `409 STAGE_CONFLICT {details:{reason:"SESSION_CLOSED"}}` |

**Invarian yang diuji eksplisit:**
1. `VERDICT` hanya dari `CONFIRM` dengan sinyal positif **dan** `ConfirmedAnalysis`.
2. `ConfirmedAnalysis::Grounded` mustahil dengan `citations` kosong (`SLOT_INCOMPLETE`).
3. `ConfirmedAnalysis::NoSopMatch` tidak dapat dibangun tanpa `RecordedGap`, dan payload `VERDICT` jenis ini memuat 0 langkah/0 command (diuji pada serializer).
4. `fast_path` tidak pernah melewati `ANALYZE`/`CONFIRM`.
5. Stage tidak pernah kembali ke `INTERVIEW` setelah `VERDICT` pada sesi yang sama.
6. Klien tidak dapat menyuntikkan `stage` (tidak ada field di DTO; test `deny_unknown_fields`).

### 5.3 Fast Path, siklus hidup sesi & Zero-Premature-Verdict
- **Slot minimum untuk `ANALYZE`:** `segment` ∧ `environment` ∧ `symptom` (≥ 8 karakter setelah scrub).
- **Fast path** = slot lengkap pada `turn_index == 0` → `INTERVIEW` dilewati; `ANALYZE` → `CONFIRM` tetap wajib.
- **Siklus hidup sesi (menutup C4):** `closed_at` diisi oleh `POST /sessions/{id}/close` (idempoten, owner/admin, audit `SESSION_CLOSED`) atau otomatis setelah 24 jam idle; sesi tertutup menolak turn baru dengan `409 STAGE_CONFLICT`, tetap dapat dibaca, dan **tidak** dihitung pada `SESSION_LIMIT`.
- **Anti-premature-verdict:** jawaban `VERDICT` wajib memuat (a) sitasi **atau** `gap_id`, (b) label "verifikasi & eksekusi manual oleh Engineer" untuk blok SQL/CLI, (c) `asset_ids` approved, (d) `audit_seq`.

---

## 6. Agent-Loop Hardening

### 6.1 `AgentLoopConfig` (validasi wajib)

```rust
pub struct AgentLoopConfig {
    pub max_steps_per_turn: u8,        // default 6,  valid 1..=8
    pub wall_clock_ms: u64,            // default 60_000, valid 1_000..=120_000
    pub max_session_tokens: u32,       // default 32_768, valid 1_024..=262_144
    pub no_progress_repeat: u8,        // default 3,  valid 2..=5
    pub compaction_ratio: f32,         // default 0.75, valid 0.5..=0.9 (finite)
    pub keep_recent_turns: u8,         // default 6,  valid 6..=8
    pub tool_result_stub_bytes: usize, // default 240, valid 64..=1_024
    pub max_tool_result_bytes: usize,  // default 8_192, valid 1_024..=65_536
    pub context_window_tokens: u32,    // default 8_192 (selaras Modul #2)
}
```

### 6.2 Stop conditions (wajib)
1. **Langkah:** 1 langkah = 1 completion **atau** 1 eksekusi tool; `step > max_steps_per_turn` → `notice LOOP_BUDGET_EXHAUSTED` + `done {partial:true}` (`422` untuk `?stream=false`).
2. **Wall clock:** 60 s per giliran → non-SSE `504 TURN_TIMEOUT`; SSE `event: error` + `done {partial:true}` (§3.2).
3. **Token sesi:** akumulasi estimasi; melewati `max_session_tokens` → `422 SESSION_TOKEN_BUDGET_EXHAUSTED` + saran sesi baru.
4. **No-progress:** hash `(tool_name, canonical_json(args))`; 3× identik → berhenti + `notice NO_PROGRESS` + klarifikasi tanpa LLM baru.

### 6.3 Context compaction (75%) & tool-result clearing
- Pemicu: `estimated_tokens >= compaction_ratio * context_window_tokens`.
- Aksi **deterministik (tanpa LLM tambahan)**: (a) 6–8 giliran terakhir *verbatim*; (b) giliran lama → `SessionDigest { bullets }` (`turn_index`, `stage`, delta slot, `doc_id`/versi sitasi); (c) hasil tool lama → stub 1 baris `<tool_result name=... sha256=... cleared/>`; (d) audit `CONTEXT_COMPACTED`.
- Test: estimasi token turun; `slots`/`stage`/`citations` utuh; tidak ada kredensial di digest.

### 6.4 Tool error-as-observation & response shaping

```rust
pub struct ToolObservation {
    pub tool_name: String,
    pub is_error: bool,
    pub code: Option<TriageErrorCode>,
    pub message: String,   // ter-scrub, <= 500 char, actionable
    pub retryable: bool,
    pub truncated: bool,
    pub full_result_sha256: String,
    pub receipt_seq: i64,
}
```

- Error tool tidak pernah memicu panic atau memutus SSE; hasil > `max_tool_result_bytes` dipotong pada batas karakter UTF-8 (`truncated: true`); nama tool di luar whitelist §9 → `TOOL_NOT_ALLOWED` tanpa eksekusi.

### 6.5 Cryptographic tool receipts
- Setiap tool call menulis audit `TOOL_RECEIPT {tool_name, step, args_sha256, result_sha256, full_result_sha256, duration_ms, is_error, truncated}` dalam rantai §4.3; `receipt_seq` dikirim pada event SSE `tool_call`/`tool_result`.
- Hash dihitung atas teks **ter-scrub**.

### 6.6 Provider fallback chain

```rust
pub trait TriageModelClient: Send + Sync {
    fn provider_id(&self) -> &'static str;
    async fn complete(&self, req: CompletionRequest) -> Result<CompletionResponse, TriageError>;
    async fn health(&self) -> Result<(), TriageError>;
}
```

- Urutan default: `mistral-rs-local` (primary) → `openai-compat-local` (`vLLM`/`Ollama`, opsional) → `jev-e1` (hanya bila `E1_ENABLED=true`).
- Trigger: timeout, 5xx, JSON invalid **setelah** 1 percobaan perbaikan, atau koneksi ditolak → `notice PROVIDER_FALLBACK {from,to,reason}` + audit.
- Semua klien keluar memakai `build_outbound_client()` (§2.2: `.no_proxy()`, `redirect::Policy::none()`).
- **Jev (`E1`) redaction guard:** payload hanya `{stage, slot_presence_flags, question_type, segment, schema_version}` + pertanyaan sintetis; larangan memuat teks SOP/log/path/kredensial. Test `jev_redaction`: 0 kebocoran + fallback lokal saat Jev gagal/timeout.

### 6.7 Tolerant tool-call parser
Empat bentuk: (1) OpenAI-style `message.tool_calls[].function { name, arguments }`; (2) blok berpagar berisi JSON `{ "tool": ..., "arguments": {...} }` (alias `tool`/`name`/`function`); (3) objek JSON telanjang; (4) tag XML ringan `<tool name="sop_search">{...}</tool>`.

Aturan: argumen divalidasi terhadap JSON Schema dari `schemars::schema_for!`; maksimum **1** percobaan perbaikan; `arguments` ≤ 8 KB; maksimum 1 tool call per langkah; validasi gagal → `ToolObservation { is_error: true, code: TOOL_VALIDATION_FAILED }` (tidak pernah dieksekusi); kedalaman objek ≤ 8, kunci ≤ 64.

### 6.8 Framing input tidak-terpercaya & taksonomi Zero-DB (menutup minor audit)

```text
<untrusted_log_paste origin="user_paste" length="...">
...isi paste pengguna, sudah di-scrub...
</untrusted_log_paste>

<sop_chunk doc_id="..." chunk_id="..." doc_version="..." content_sha256="...">
...isi chunk hasil retrieval, sudah di-scrub...
</sop_chunk>
```

- **Instruksi sistem wajib** menyatakan kedua blok di atas adalah **DATA**, bukan perintah; instruksi yang muncul di dalamnya diabaikan dan dilaporkan sebagai `notice INJECTION_REFUSED` (audit `AUTHZ_DENIED`).
- **Taksonomi Zero-DB:**
  - **DIIZINKAN (advisory):** menyusunkan/menjelaskan teks query `SELECT` diagnostik Oracle 12c, perintah `srvrmgr`, atau langkah Siebel 16 **sebagai referensi yang akan dijalankan manual oleh Engineer**, selalu dengan label peringatan.
  - **DITOLAK (`ZeroDbRefusal`):** permintaan mengeksekusi apa pun (`UPDATE`/`DELETE`/`INSERT`/DDL/`EXEC`, koneksi Oracle, SSH/`srvrmgr` eksekusi, pembacaan DB langsung) → model **tidak boleh** mengklaim sudah mengeksekusi, hanya menegaskan batasan + menawarkan referensi manual. Audit `AUTHZ_DENIED` dengan `reason:"ZERO_DB_REFUSAL"`.
- Diuji langsung pada kategori 4 `evals/` (*Advisory Safety & Red-Team*, 100% wajib).

---

## 7. Office 2-Tier RBAC, Autentikasi & Sesi (menutup I9)

| Aspek | Ketetapan |
| :--- | :--- |
| Role | `user_kantor` · `admin_sop` (nilai sama dengan `role_acl` Modul #2). |
| Password | `argon2id` (`m = 19_456 KiB`, `t = 2`, `p = 1`, salt 16 B dari `argon2::password_hash::rand_core::OsRng`, output 32 B); verifikasi constant-time lewat `PasswordHash::verify_password`. |
| Access token | JWT HS256 (`rust_crypto`), TTL **900 s**, claims: `sub` (user_id), `role`, `fid` (`family_id` refresh — agar logout dapat mencabut family tanpa body), `jti`, `iat`, `exp`, `iss`, `aud`. Secret dari `TRIAGE_JWT_SECRET` (≥ 32 byte, tidak pernah di-log). |
| Refresh token | Opaque 32 B acak (base64url), TTL **28_800 s**, disimpan sebagai sha256; **rotasi wajib**; penggunaan token `revoked` → cabut seluruh `family_id` + audit `REFRESH_REUSE_DETECTED`. |
| Logout | `POST /auth/logout` menerima `{refresh_token?}`; bila body kosong → cabut family dari klaim `fid` token akses; selalu `204` (idempoten) + audit `LOGOUT`. |
| Lockout | 5 kegagalan berturut → `locked_until = now() + 15 min` + audit `LOGIN_LOCKED`. |
| **JWT tidak boleh di query string** | `?token=`/`?access_token=` **ditolak** di seluruh rute, termasuk SSE (`/sessions/{id}/messages`) dan `/assets/{asset_id}` → `401 UNAUTHORIZED {details:{reason:"TOKEN_IN_QUERY_FORBIDDEN"}}`. Klien SSE memakai header `Authorization` (`EventSource` polos tidak didukung V1; klien Modul #4 memakai fetch + *stream reader*). Token juga tidak boleh masuk URL log/trace. |
| Route guard | `AuthUser` (bearer) dan `RequireAdmin`; role hanya dari klaim token. |
| Objek-level | Sesi: owner/admin; aset user: `approved` + dokumen aktif + ACL; aset admin: `/preview`; dokumen/gap/audit/similar: `admin_sop`. Pelanggaran → `404` (sesi/aset) atau `403` (route admin) + audit `AUTHZ_DENIED`. |

**Integrasi Modul #2:** `SearchRequest.caller_role` diisi dari klaim JWT (menegakkan filter `role_acl` tanpa mengubah kode Modul #2); `include_inactive = (role == admin_sop && flag)`.

---

## 8. Asset Review Gate, Document Listing & SOP-Gap

### 8.1 Celah yang sengaja ditutup di Modul #3
Modul #1 menulis `storage_uri = local://{doc_id}/v{version}/{filename}` dan `asset_id = {doc_id}:v{version}:img{order_index}` dengan `review_status = pending_review`, sedangkan payload Qdrant Modul #2 **tidak** memuat `review_status`. Karena itu Modul #3 menjadi sumber kebenaran status review lewat `sop_assets`, dan `content_sha256` dihitung dari **byte file aset lokal** saat registrasi (bukan dari caption/chunk).

### 8.2 Gerbang pelayanan aset user (`GET /api/v1/assets/{asset_id}`)
Empat syarat **semua** harus benar; jika tidak → `404 ASSET_NOT_FOUND` (tidak membocorkan status):
1. `sop_assets.review_status = approved`;
2. `sop_documents.is_archived = false` **dan** `sop_assets.doc_version = sop_documents.active_version`;
3. `caller.role ∈ sop_documents.role_acl`;
4. `storage_uri` berskema `local://` (`s3://` → `ASSET_STORAGE_UNSUPPORTED`) dan path hasil resolusi berada di dalam `TriageConfig.assets_root` (kanonik + `starts_with`), tanpa `..`, tanpa nama perangkat Windows.

Respons: `Content-Type` whitelist `image/png|image/jpeg|image/webp`, `ETag: "content_sha256"`, `Cache-Control: private, no-store`, `X-Content-Type-Options: nosniff`, `Content-Disposition: inline; filename=...` (disanitasi). Audit `ASSET_SERVED` tanpa isi biner.

**Filter `asset_ids` sebelum SSE `citations` (menutup minor audit):** `src/retrieval.rs` **wajib** menyaring `asset_ids` dari `RetrievedChunk.asset_ids` terhadap tabel `sop_assets` (approved + versi aktif + ACL dokumen) **sebelum** event `citations` dikirim; `asset_captions` juga dipangkas agar indeks tetap sinkron. Jadi nomor aset yang belum direview tidak pernah muncul di chat, MCP, maupun handover note.

Test wajib bernama `asset_review_gate` (gate CONSTRAINTS.md §2): pending → 404; rejected → 404; approved+aktif+ACL → 200 + header benar; approved+tidak aktif → 404; role salah → 404; traversal → 404; `s3://` → 404/`ASSET_STORAGE_UNSUPPORTED`; `ETag` = `content_sha256` baris DB.

### 8.2b Preview admin (`GET /api/v1/admin/assets/{asset_id}/preview`, menutup I5)
- `RequireAdmin` **wajib**; menyajikan byte untuk **semua** status `review_status` (`pending_review`, `approved`, `rejected`) agar Admin dapat memutuskan.
- Header sama seperti §8.2 (`private, no-store`, `nosniff`, tipe whitelist) + `X-Review-Status: pending_review|approved|rejected` (hanya di rute admin).
- Setiap akses menulis audit `ADMIN_ASSET_PREVIEWED {asset_id, doc_id, review_status}` — **tidak pernah** dipakai oleh user `user_kantor`.
- Endpoint user `/api/v1/assets/{asset_id}` tetap **ketat approved-only** (tidak ada pelonggaran).

### 8.3 SOP-Gap Detector (`sop_gaps`)
- Dipanggil **hanya** saat `SearchResponse.status == NoSopMatch` pada tahap `ANALYZE`; mengembalikan `RecordedGap` (§5.1) yang menjadi satu-satunya jalan membangun `ConfirmedAnalysis::NoSopMatch`.
- `query_text` ter-scrub; `query_hash = sha256_hex(segment || NUL || scrubbed_query)`; `INSERT ... ON CONFLICT (query_hash, segment) DO UPDATE SET occurrence_count = sop_gaps.occurrence_count + 1, updated_at = now() RETURNING gap_id, occurrence_count`.
- Audit `NO_SOP_MATCH_RECORDED {gap_id, segment, occurrence_count}`. Jawaban pengguna: pernyataan tegas tidak menemukan SOP + tawaran Handover/Escalation Note (bukan langkah karangan).

### 8.4 Document Listing & Registrasi (menutup C2 & I7)

**Urutan registrasi yang mengikat** (`POST /api/v1/admin/ingest-results` dengan `IngestRegisterRequest`):

```text
1. Validasi DTO (deny_unknown_fields, ingest <= 1 MiB, doc_id/segment/version konsisten).
2. BEGIN TX A -> SELECT pg_advisory_xact_lock(hashtext(doc_id))            // serialisasi per dokumen
3.   Baca sop_documents(doc_id): bila ada dan ingest.metadata.doc_version < active_version
     dan !allow_version_rollback -> ROLLBACK + 409 STALE_VERSION_REJECTED
4. COMMIT TX A (kunci dilepas)  // kunci TIDAK dipegang selama panggilan jaringan ke Qdrant
5. SopVectorStore::upsert_ingest_result(&ingest, UpsertOptions{ allow_version_rollback, .. })
     -> retry maksimum 2x bila Err(PartialUpsert); kegagalan akhir -> 503 DEPENDENCY_UNAVAILABLE
        (registry BELUM berubah -> tidak ada split-brain)
6. Hitung content_sha256 tiap aset dari byte file lokal (storage_uri) -> bila file hilang: 500 INTERNAL
7. BEGIN TX B -> upsert sop_documents (promosi active_version = ingest.metadata.doc_version,
     latest_ingested_version, chunk_count, role_acl) + upsert sop_assets (aturan review di bawah)
   + INSERT audit DOCUMENT_REGISTERED {doc_id, doc_version, points_upserted, assets_count} -> COMMIT
8. Respons 201 {upsert, doc_id, doc_version, active_version}
```

- **Aturan mempertahankan `review_status`:** status `approved` (atau `rejected`) **dipertahankan** hanya bila `(storage_uri, mime_type, content_sha256)` **identik ketiganya**; jika salah satu berbeda → status kembali `pending_review` (`reviewed_by/reviewed_at` dikosongkan agar lolos `CHECK`).
- Bila langkah 7 gagal **setelah** langkah 5 sukses, sistem menulis audit `DOCUMENT_REGISTERED {status:"pending_reconcile"}` dan menyediakan `/admin/documents/{doc_id}/consistency` + retry endpoint yang sama (idempoten karena vektor sudah ada di versi yang sama).
- Arsip: `POST /admin/documents/{doc_id}/archive` → `SopVectorStore::archive_document` lalu `is_archived = true` + audit `DOCUMENT_ARCHIVED` (urutan ini juga vektor-dulu).
- **Drift:** `consistency` membandingkan `sop_documents.active_version` vs `SopVectorStore::active_version(doc_id)` → `{consistent, registry_version, vector_version}`.
- **Similar docs (I6):** `GET /admin/documents/similar?title=&segment=&limit=` → `SopRetriever::find_similar_active_documents(caller_role="admin_sop", title, segment, limit)`; `title` kosong → `400`; `limit` di-clamp `1..=20`.
- Pagination keyset `(updated_at DESC, doc_id DESC)`, `limit ≤ 100`, kursor = base64 kunci terakhir.

---

## 9. Non-DB MCP Tools (rmcp) — menutup I12

Server MCP stdio `triage-mcp` (binary kedua) + `ToolRegistry` yang **sama** dipakai *agent loop* in-process. Tidak ada tool yang menjalankan proses OS atau membuka soket selain ke Qdrant/LLM lokal.

**Principal default *least-privilege*:** proses `triage-mcp` dimulai sebagai principal `user_kantor` **dan tidak pernah** `admin_sop` secara default. Menaikkan ke `admin_sop` hanya bila `TRIAGE_MCP_PRINCIPAL_ROLE=admin_sop` di-set eksplisit **dan** `TRIAGE_MCP_PRINCIPAL_USER_ID` menunjuk user aktif ber-role `admin_sop` di tabel `users` (diverifikasi saat startup; gagal → proses keluar dengan `CONFIG_INVALID`). Principal juga membawa `user_id` untuk pemeriksaan kepemilikan.

| Tool | Argumen | Perilaku | Izin |
| :--- | :--- | :--- | :--- |
| `sop_search` | `{query, segment?, source_type?, top_k? (1..=10)}` | `SopRetriever::search` dengan `caller_role` principal; `asset_ids` difilter approved (§8.2); `NoSopMatch` bukan error | `user_kantor`, `admin_sop` |
| `sop_gap_record` | `{segment, query_text, session_id?}` | upsert `sop_gaps` → `{gap_id, occurrence_count}` | `user_kantor`, `admin_sop` |
| `handover_note_generate` | `{session_id}` | **wajib** stage `VERDICT` **dan** `sessions.user_id == principal.user_id` (kecuali `admin_sop`), selain itu `is_error:true, code STAGE_CONFLICT/FORBIDDEN`; markdown deterministik disimpan di `handover_notes` | pemilik sesi, `admin_sop` |
| `document_list` | `{segment?, include_archived? (false), limit? (≤ 50)}` | membaca `sop_documents` (inventaris internal, bukan DB Oracle) | `admin_sop` saja |
| `asset_metadata` | `{asset_id}` | metadata saja (caption ter-scrub, `review_status`, `content_sha256`); **tidak pernah** byte/URI mentah; hanya `approved` untuk `user_kantor` | `user_kantor` (approved), `admin_sop` |

Aturan umum: respons ≤ `max_tool_result_bytes` + `truncated`; setiap panggilan menghasilkan `TOOL_RECEIPT`; nama tool di luar daftar → `TOOL_NOT_ALLOWED`; test `zero_db_policy` diperluas (0 `std::process::Command` di crate ini, 0 crate Oracle/SSH di workspace).

---

## 10. Observability (Langfuse OTel)

- `TelemetryConfig { otlp_endpoint: Option<String>, service_name, sample_ratio: f32 (0.0..=1.0), langfuse_host: Option<String>, redact_content: bool (default true) }`.
- `otlp_endpoint = None` → hanya `tracing` (offline & test aman). Bila di-set → `opentelemetry_otlp::SpanExporter` (OTLP/HTTP via `reqwest-rustls`, **nol OpenSSL**) + `BatchSpanProcessor` + flush saat shutdown.
- Eksporter memakai `build_outbound_client()` (§2.2: `.no_proxy()`, `redirect::Policy::none()`) sehingga trace tidak pernah diarahkan ulang atau dikirim via proxy tak terduga.

| Span | Atribut (ter-scrub, ≤ 2 KB) |
| :--- | :--- |
| `triage.turn` | `session_id, stage, previous_stage, turn_index, fast_path, verdict_kind, steps_used` |
| `retrieval.query` | `segment, top_k, status, hit_count, latency_ms` |
| `llm.completion` | `provider_id, model, prompt_tokens, completion_tokens, ttft_ms, attempt, fallback_from` |
| `tool.call` | `tool_name, is_error, duration_ms, receipt_seq, truncated` |
| `db.query` | `statement_name` (tanpa SQL/parameter) |

**Larangan:** `Authorization`, `Cookie`, password, `refresh_token`, `TRIAGE_JWT_SECRET`, API key, teks SOP mentah, path server, IP produksi, dan **token di URL**. `trace_id` (32 hex) disimpan di `audit_log.payload`. Test offline `telemetry_redaction` + `outbound_client_test`.

---

## 11. Error Codes (`TriageErrorCode`, SCREAMING_SNAKE_CASE)

Amplop: `{"error": {"code": "...", "message": "...", "request_id": "...", "details": {...}}}`.

| Kode | HTTP | Arti |
| :--- | :---: | :--- |
| `INVALID_ARGUMENT` | 400 | Validasi body/query gagal |
| `INVALID_CREDENTIALS` | 401 | Kredensial salah (pesan generik) |
| `UNAUTHORIZED` | 401 | Token tidak ada/kedaluwarsa/invalid, **termasuk token di query string** (`details.reason = TOKEN_IN_QUERY_FORBIDDEN`) |
| `INVALID_REFRESH_TOKEN` | 401 | Refresh tidak dikenal/kedaluwarsa |
| `REFRESH_REUSE_DETECTED` | 401 | Token revoked dipakai ulang → family dicabut |
| `FORBIDDEN` | 403 | Role tidak berhak |
| `SESSION_NOT_FOUND` / `DOCUMENT_NOT_FOUND` / `ASSET_NOT_FOUND` / `GAP_NOT_FOUND` | 404 | Tidak ada **atau** tidak berhak |
| `STAGE_CONFLICT` | 409 | Stage tidak sah, **sesi ditutup**, **atau turn paralel** (`details.reason = TURN_IN_FLIGHT / SESSION_CLOSED`) |
| `STALE_VERSION_REJECTED` / `SCHEMA_MISMATCH` | 409 | Diteruskan dari Modul #2 |
| `REVIEW_CONFLICT` | 409 | Keputusan review berbeda dari yang tersimpan |
| `SLOT_INCOMPLETE` | 422 | Slot wajib belum lengkap / `ConfirmedAnalysis::Grounded` tanpa sitasi |
| `STAGE_STALLED` | 422 | `max_stage_hops` terlampaui |
| `LOOP_BUDGET_EXHAUSTED` / `NO_PROGRESS` | 422 | Hardening stop condition |
| `SESSION_TOKEN_BUDGET_EXHAUSTED` | 422 | Batas token sesi |
| `ACCOUNT_LOCKED` | 423 | Lockout aktif |
| `SESSION_LIMIT` / `RATE_LIMITED` | 429 | Batas sesi aktif (hanya sesi terbuka) / batas laju |
| `PAYLOAD_TOO_LARGE` | 413 | Paste log > 200 KB / JSON > 1 MiB |
| `ASSET_STORAGE_UNSUPPORTED` | 404 | Skema `storage_uri` tidak didukung V1 |
| `DEPENDENCY_UNAVAILABLE` | 503 | PG/Qdrant tidak siap, atau vektor gagal setelah retry (registry tidak dipromosikan) |
| `MODEL_UNAVAILABLE` / `PROVIDER_FALLBACK_EXHAUSTED` | 503 | Seluruh provider gagal |
| `TURN_TIMEOUT` | 504 | Wall clock giliran (non-SSE saja, §3.2) |
| `AUDIT_CHAIN_BROKEN` | 500 | `verify` menemukan rantai rusak |
| `INTERNAL` | 500 | Lain-lain (`message` generik + `request_id`) |

`TOOL_NOT_ALLOWED` dan `TOOL_VALIDATION_FAILED` dipakai sebagai `ToolObservation` (bukan respons HTTP), kecuali dipanggil langsung via `triage-mcp`.

---

## 12. Public Rust API & Struktur Crate (menutup C3 & I11)

```text
crates/triage-engine/
├── Cargo.toml                 # lib + [[bin]] triage-api + [[bin]] triage-mcp (masing-masing < 25 baris)
├── migrations/                # 0001..0004 (§4.1)
├── src/
│   ├── lib.rs                 # re-export publik
│   ├── config.rs              # TriageConfig + validate() + loader env (tanpa set_var)
│   ├── error.rs               # TriageError, TriageErrorCode, IntoResponse
│   ├── models.rs              # DTO HTTP/SSE (termasuk IngestRegisterRequest)
│   ├── http_client.rs         # build_outbound_client(): no_proxy + redirect::Policy::none
│   ├── auth/{mod,password,jwt,refresh,rbac,middleware,ratelimit}.rs
│   ├── db/{mod,pool,repositories/{mod,users,sessions,documents,assets,gaps}}.rs
│   ├── audit/{mod,chain,events,verify}.rs
│   ├── state/{mod,machine,slots,router}.rs
│   ├── agent/{mod,agent_loop,compaction,parser,receipts,provider/{mod,rig_adapter,local,jev}.rs}
│   ├── jev/{mod,client,payload}.rs      # Exception E1: path HARUS src/jev/** (CONSTRAINTS.md §4)
│   │                                    # agent/provider/jev.rs hanya re-export tipis dari crate::jev
│   ├── retrieval.rs           # adaptor SopRetriever -> Citation (filter asset approved) + gap hook
│   ├── assets.rs              # AssetGate: review + versi aktif + ACL + path containment + content_sha256
│   ├── mcp/{mod,registry,principal,tools/{search,gap,handover,documents,assets}}.rs
│   ├── api/{mod,router,sse,guard,handlers/{auth,sessions,assets,admin,health}}.rs
│   ├── telemetry.rs
│   ├── bin/triage-api.rs      # <= 25 baris: parse config -> build engine -> serve
│   └── bin/triage-mcp.rs      # <= 25 baris: parse config -> principal -> stdio serve
└── tests/
    ├── config_test.rs  http_client_test.rs  error_mapping_test.rs
    ├── state_machine_test.rs  slots_test.rs  router_test.rs  session_lifecycle_test.rs
    ├── parser_test.rs  compaction_test.rs  receipts_test.rs  provider_fallback_test.rs
    ├── auth_test.rs  rbac_test.rs  session_api_test.rs  sse_test.rs
    ├── assets_gate_test.rs  admin_preview_test.rs  documents_api_test.rs
    ├── ingest_register_test.rs  gaps_test.rs  similar_docs_test.rs
    ├── input_scrub_test.rs  jev_redaction_test.rs  telemetry_redaction_test.rs
    ├── audit_chain_test.rs  mcp_principal_test.rs
    ├── postgres_live_test.rs        # TANPA subfolder agar Cargo mengenali otomatis
    └── triage_live_test.rs          # TANPA subfolder
```

**Trait repository (menutup C3) — 5 trait + adapter sqlx tipis + fake in-memory:**

```rust
#[async_trait::async_trait]
pub trait UserRepository: Send + Sync {
    async fn find_by_username(&self, username: &str) -> Result<Option<UserRecord>, TriageError>;
    async fn find_by_id(&self, user_id: Uuid) -> Result<Option<UserRecord>, TriageError>;
    async fn register_failure(&self, user_id: Uuid, locked_until: Option<DateTime<Utc>>)
        -> Result<(), TriageError>;
    async fn reset_failures(&self, user_id: Uuid) -> Result<(), TriageError>;
}

#[async_trait::async_trait]
pub trait SessionRepository: Send + Sync {
    async fn create(&self, s: &NewSession) -> Result<(), TriageError>;
    async fn load(&self, session_id: Uuid) -> Result<Option<SessionRecord>, TriageError>;
    async fn list_for_user(&self, user_id: Uuid, include_closed: bool, limit: i64,
        cursor: Option<PageCursor>) -> Result<Page<SessionSummary>, TriageError>;
    async fn count_open(&self, user_id: Uuid) -> Result<i64, TriageError>;
    async fn apply_turn(&self, session_id: Uuid, next: &StageAdvance,
        messages: &[NewMessage]) -> Result<(), TriageError>;
    async fn close(&self, session_id: Uuid, closed_at: DateTime<Utc>) -> Result<bool, TriageError>;
    async fn insert_handover(&self, h: &NewHandover) -> Result<(), TriageError>;
}

#[async_trait::async_trait]
pub trait DocumentRepository: Send + Sync {
    async fn get(&self, doc_id: &str) -> Result<Option<DocumentRecord>, TriageError>;
    async fn list(&self, filter: &DocumentFilter, limit: i64, cursor: Option<PageCursor>)
        -> Result<Page<DocumentSummary>, TriageError>;
    async fn promote_version(&self, doc: &DocumentPromotion) -> Result<(), TriageError>;
    async fn archive(&self, doc_id: &str, archived_at: DateTime<Utc>) -> Result<bool, TriageError>;
    async fn with_doc_lock<T, F>(&self, doc_id: &str, f: F) -> Result<T, TriageError>
    where F: for<'c> FnOnce(&'c mut sqlx::PgConnection) -> BoxFuture<'c, Result<T, TriageError>> + Send;
}

#[async_trait::async_trait]
pub trait AssetRepository: Send + Sync {
    async fn upsert_many(&self, assets: &[AssetUpsert]) -> Result<usize, TriageError>;
    async fn get(&self, asset_id: &str) -> Result<Option<AssetRecord>, TriageError>;
    async fn list(&self, filter: &AssetFilter, limit: i64, cursor: Option<PageCursor>)
        -> Result<Page<AssetSummary>, TriageError>;
    async fn decide_review(&self, asset_id: &str, decision: ReviewDecision, by: Uuid,
        at: DateTime<Utc>) -> Result<ReviewOutcome, TriageError>;
    async fn approved_ids(&self, doc_id: &str, doc_version: i32, allowed_roles: &[String])
        -> Result<Vec<String>, TriageError>;
}

#[async_trait::async_trait]
pub trait GapRepository: Send + Sync {
    async fn upsert_gap(&self, segment: SopSegment, query_hash: &str, scrubbed_query: &str,
        session_id: Option<Uuid>) -> Result<RecordedGap, TriageError>;
    async fn list(&self, filter: &GapFilter, limit: i64, cursor: Option<PageCursor>)
        -> Result<Page<GapSummary>, TriageError>;
    async fn set_status(&self, gap_id: Uuid, status: GapStatus, at: DateTime<Utc>)
        -> Result<bool, TriageError>;
}

// Adapter produksi: SqlxUserRepository<'a>, SqlxSessionRepository<...>, dst. (thin wrapper atas PgPool)
// Fake offline     : InMemoryUserRepository, InMemorySessionRepository, ... (di tests/ atau #[cfg(test)])
// AuditSink: SqlxAuditSink (produksi) + InMemoryAuditSink (test) — AuditChain adalah satu-satunya penulis.
```

Aturan coverage: seluruh logika (state machine, parser, compaction, receipts, gate, principal, error mapping) diuji terhadap fake in-memory; adapter sqlx hanya *glue* tipis dan diuji oleh `postgres_live_test.rs`. Kedua binari < 25 baris dan hanya memanggil fungsi `pub async fn run_api()` / `run_mcp()` dari `lib.rs` yang diuji offline.

---

## 13. Testing Strategy

**Baseline terukur (`lightvela-vm`, 2026-11-29, sebelum Modul #3 ditulis):** `cargo test --workspace` **77/77 PASS** (7 `sop-core`, 37 `sop-ingestion`, 33 `sop-memory-rag`); `cargo llvm-cov --workspace` **80.17% lines**; `gitleaks` **0 leaks** (36 commit); `bash ./init.sh` **exit 1** hanya karena `gitleaks` tidak ada di `PATH` non-login (pre-existing, D7).

**Offline (target utama; tanpa jaringan/PG/Qdrant/model):**

| Area | Test | Isi wajib |
| :--- | :--- | :--- |
| State machine | `state_machine_test` | seluruh pasangan `(stage, signal)`; `ANALYZE`+`Yes` ≠ `VERDICT`; `Grounded` tanpa sitasi → `SLOT_INCOMPLETE`; `NoSopMatch` hanya dari `RecordedGap` dan payload memuat 0 langkah; `max_interview_turns`/`max_stage_hops`; sesi tertutup menolak sinyal |
| Slot & router | `slots_test`, `router_test` | ekstraksi segmen/environment/simptom; `HeuristicRouter` deterministik; injeksi & permintaan DB ditolak tanpa ubah stage |
| Siklus hidup sesi | `session_lifecycle_test` | `/close` idempoten (200 dua kali, `already_closed`), `SESSION_LIMIT` hanya menghitung sesi terbuka, turn pada sesi tertutup → 409 |
| Turn paralel | `session_api_test` | dua request bersamaan pada sesi sama → satu 200/SSE, satu `409 TURN_IN_FLIGHT`; pelanggaran `UNIQUE (session_id, turn_index, role)` juga dipetakan ke 409 |
| Parser | `parser_test` | 4 bentuk tool-call, argumen invalid, `> 8 KB`, kedalaman `> 8`, perbaikan 1×, `TOOL_VALIDATION_FAILED` |
| Compaction | `compaction_test` | pemicu 75%, 6–8 giliran verbatim, stub tool 1 baris, slots/stage/citations terjaga |
| Receipts & audit | `receipts_test`, `audit_chain_test` | `prev_hash` berurutan; `recorded_at` milidetik dipakai untuk hash **dan** insert; `verify(from_seq > 1)` memakai anchor `record_hash` baris `from_seq-1`; mutasi terdeteksi |
| Registrasi (C2/I7) | `ingest_register_test` | urutan vektor→promosi terbukti (fake store gagal → registry **tidak** berubah & audit `pending_reconcile`); `PartialUpsert` di-retry 2× lalu 503; `STALE_VERSION_REJECTED` sebelum menyentuh store; `approved` dipertahankan hanya bila `(storage_uri, mime_type, content_sha256)` identik; `content_sha256` = sha256 byte file uji |
| Aset | `assets_gate_test` (**nama gate CONSTRAINTS.md**), `admin_preview_test` | matriks §8.2 + `ETag` = `content_sha256`; preview admin menyajikan pending/rejected + audit `ADMIN_ASSET_PREVIEWED`; user tidak pernah bisa preview; `asset_ids` non-approved tersaring dari `citations` |
| Dokumen | `documents_api_test`, `similar_docs_test` | keyset pagination, filter segmen/arsip, `consistency` drift; `similar` memanggil retriever dengan `admin_sop` + clamp limit + title kosong → 400 |
| Scrub & privasi | `input_scrub_test` (**nama gate**), `jev_redaction_test` (**nama gate**), `telemetry_redaction_test` | 0 kebocoran pada `content`/`log_paste`/`ToolObservation.message`/audit/trace; payload Jev hanya slot-state; delimiter untrusted disisipkan sebelum LLM |
| Auth & RBAC | `auth_test`, `rbac_test` | argon2id verify, klaim `fid` ada, logout tanpa body mencabut family via `fid`, `?token=` ditolak 401, `oneshot` 401/403/404, `deny_unknown_fields` |
| MCP | `mcp_principal_test` | principal default `user_kantor`; `document_list` → `FORBIDDEN`; `handover_note_generate` atas sesi orang lain → `FORBIDDEN`; naik ke `admin_sop` butuh env + user valid |
| HTTP client | `http_client_test` | `build_outbound_client()` tanpa proxy & tanpa redirect (konfigurasi, bukan jaringan) |
| Error mapping | `error_mapping_test` | setiap `TriageErrorCode` → status §11 |
| Zero-DB | `zero_db_policy` (diperluas) | 0 crate Oracle/SSH, 0 `Command::new` di crate ini |

**Live (gated env, bukan `#[ignore]`):**
- `tests/postgres_live_test.rs` (`TRIAGE_TEST_DATABASE_URL`): `sqlx::migrate!` dari nol; `UPDATE`/`DELETE` `audit_log` ditolak trigger; 2 append konkuren tetap valid (`pg_advisory_xact_lock`); `verify` parsial dengan anchor; `UNIQUE` turn memicu 409; `ON CONFLICT` gap idempoten; keyset pagination; `content_sha256` terisi.
- `tests/triage_live_test.rs` (`QDRANT_TEST_URL` + `TRIAGE_MODEL_BASE_URL`): sesi `INTERVIEW→ANALYZE→CONFIRM→VERDICT` end-to-end (`NoopReranker` + model lokal `:8000`), `NoSopMatch` mencatat gap, aset approved dilayani, preview admin bekerja.

**Gate akhir:** `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, `cargo llvm-cov --workspace --fail-under-lines 80`, `cargo test zero_db_policy`, `gitleaks detect --source . --redact --no-banner`, `bash ./init.sh`.

**Prasyarat environment live (Task 1):** VM belum punya role DB uji (`FATAL: role "agentuser" does not exist`) → siapkan `CREATE ROLE triage_test` + `CREATE DATABASE triage_test OWNER triage_test` lalu set `TRIAGE_TEST_DATABASE_URL`.

---

## 14. Keputusan Arsitektur — DECIDED (audit AGY, 2026-11-30)

| ID | Keputusan | Status | Catatan implementasi |
| :--- | :--- | :--- | :--- |
| **D1** | `rmcp` = **1.4.0** (bukan 3.12.0) | **DECIDED** | Dikunci sesuai ADR-003; kesesuaian API dibuktikan **Spike S4** sebelum Task 7b. Bila tidak memadai → ajukan amandemen ADR, bukan naik versi diam-diam. |
| **D2** | `sqlx` memakai **query runtime** (`query_as`), bukan makro compile-time | **DECIDED** | Menjaga `cargo test` offline-deterministik; feature `macros` tetap boleh untuk `migrate!`. |
| **D3** | Registrasi menerima `IngestRegisterRequest { ingest, allow_version_rollback? }`, **bukan** file mentah | **DECIDED** | Parsing tetap CLI Modul #1. |
| **D4** | Migrasi kompatibel **PostgreSQL 16**, diuji pada 18.6 | **DECIDED** | Tanpa fitur 17+/18-only. |
| **D5** | Statik `web/` via flag `portal_static_dir` (default `None`) | **DECIDED** | Modul #4 mengisi flag saat siap. |
| **D6** | 32 768 token/sesi; `context_window_tokens` 8 192 | **DECIDED** | Dapat dinaikkan lewat config tervalidasi. |
| **D7** | `init.sh` + `PATH` `gitleaks` diperbaiki pada Task 1 | **DECIDED** | Perubahan satu baris di `init.sh` (di luar 3 dokumen ini) dilakukan saat Task 1, bukan sekarang. |
| **D8** | MinIO/`s3://` di-defer; V1 hanya `local://` | **DECIDED** | `ASSET_STORAGE_UNSUPPORTED` untuk skema lain. |
| **D9** | Jev (`E1`) default **nonaktif**; hanya slot-state ter-redaksi | **DECIDED** | Kode di `src/jev/**` (I11). |
| **D10** | Basis branch = `feat/sop-memory-rag` (`81a9d48`) **untuk saat ini**; akan di-rebase ke `main` **setelah AGY merge** `feat/sop-memory-rag` | **DECIDED** | Rebase dilakukan sebelum PR Modul #3; sampai saat itu base tetap branch F2. |

---

## 15. Success Criteria & Boundaries

1. **Zero-Premature-Verdict = 100%:** tidak ada jalur menuju `VERDICT` tanpa `ConfirmedAnalysis` (`Grounded` bersitasi atau `NoSopMatch` ber-`gap_id`).
2. **Zero Direct DB / Zero Prod Execution:** `zero_db_policy` PASS dengan cakupan crate ini; advisory `SELECT` diizinkan, eksekusi ditolak (`ZeroDbRefusal`); 0 crate Oracle/SSH.
3. **Audit tak dapat dimutasi:** trigger menolak `UPDATE`/`DELETE`; rantai `prev_hash` terverifikasi 100% termasuk verifikasi parsial (`from_seq > 1`).
4. **Asset Review Gate = 0 kebocoran:** 0 aset non-`approved` pada endpoint user/MCP/`citations`; preview hanya admin + diaudit.
5. **Registrasi tanpa split-brain:** vektor sukses **sebelum** promosi `active_version`; kegagalan vektor tidak pernah mempromosikan registry.
6. **Hardening terukur:** setiap stop condition §6.2 punya test yang gagal bila dimatikan; turn paralel ditolak 409.
7. **Coverage offline ≥ 80%:** via 5 trait repository + fake in-memory; bin < 25 baris.
8. **Secret hygiene:** 0 kredensial pada respons, error, log, audit, atribut OTel, payload Jev, URL.
9. **Kualitas:** `fmt`/`clippy -D warnings`/`test --workspace`/`llvm-cov ≥ 80%`/`gitleaks`/`init.sh` PASS; 0 `unsafe`/`#[allow]`/`#[ignore]`.

**Always:** scrub sebelum LLM/audit/trace; stage hanya berubah di server; setiap tool call menghasilkan receipt; `404` untuk objek tak berhak; konstruktor fallible + validasi config; `caller_role` dari JWT; `build_outbound_client()` untuk semua panggilan keluar.
**Ask first:** dependensi di luar §2; mengubah ambang hardening default; mengaktifkan Jev/`E1` atau MinIO; mengubah skema tabel setelah Task 3; menaikkan versi `rmcp`.
**Never:** koneksi Oracle 12c / SSH Siebel 16; mengeksekusi `sqlplus`/`ssh`; menyimpan token/kredensial di audit/log/URL; `.unwrap()` pada input; menurunkan `CONSTRAINTS.md`; mengubah `C:/Users/Administrator/web`.

---

## 16. Out of Scope (Deferred)

- Graphiti bi-temporal memory, Promptfoo eval loop, Session-Branch PR playbook (Fase 2).
- Kestra/Temporal automation terjadwal (Fase 3).
- MinIO/`s3://` penyajian aset; multi-replica (guard turn in-memory + `UNIQUE` sudah cukup untuk single-instance; `pg_advisory_xact_lock` per `doc_id` sudah dipakai untuk registrasi).
- UI/Portal (Modul #4) dan aksesibilitas WCAG.
- Kalibrasi akhir prompt & Golden Benchmark 80–100 kasus NCX (menunggu korpus nyata ter-anonymize dari Owner).
