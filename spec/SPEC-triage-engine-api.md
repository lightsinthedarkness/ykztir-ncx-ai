# Spec: On-Prem 4-Stage Triage Engine & Non-DB Knowledge Automation (`crates/triage-engine`) — V1 (100% Pure Rust)

- **Module ID:** `triage-engine-api` (ref: [capability-map.md](capability-map.md))
- **Design Reference:** [DESIGN.md](../DESIGN.md) (Design 2.5 — [ADR-002](../docs/adr/ADR-002-internal-siebel16-oracle12c-zero-db-advisory-and-knowledge-automation.md) & [ADR-003](../docs/adr/ADR-003-pure-rust-backend-workspace.md))
- **PRD Reference:** [PRD.md](../PRD.md) (PRD 2.5 — FR-3 4-Stage Triage, FR-4 Non-DB Automation, FR-5 Observability, NFR Identity & Audit)
- **Quality Contract:** [CONSTRAINTS.md](../CONSTRAINTS.md) (Floor §1, Blocking Gates §2, Exceptions §4 `E1`)
- **Upstream Contracts (DONE):** [crates/sop-core](../crates/sop-core/src/lib.rs) (`IngestResult`, `SopChunk`, `ExtractedAsset`, `AssetReviewStatus`, `scrub_secrets`) dan [SPEC-sop-memory-rag.md](SPEC-sop-memory-rag.md) §5 (`SopRetriever`, `SearchRequest`, `SearchResponse`, `MatchStatus`, `SopVectorStore`)
- **Empirical Basis:** [infra/HARDWARE-SIZING.md](../infra/HARDWARE-SIZING.md) §2b (batas beban) & §1b–§1c (Spike S2/S2b); baseline VM terukur 2026-11-29 (lihat §13)
- **Status:** `Draft (Phase 1 — Spec) — pending Antigravity (AGY) audit sebelum Phase 2 Plan disetujui & TDD`

---

## 0. Kontrak Ringkas

- **TUJUAN:** Menyediakan API Axum + state machine 4-tahap + automasi non-DB yang **grounded** pada Modul #2 dan **berdiri 100% on-prem**, tanpa koneksi Oracle 12c dan tanpa eksekusi ke server Siebel 16.
- **DELIVERABLE:** Crate `crates/triage-engine` (library + binary `triage-api` + binary `triage-mcp`), migrasi SQL `sqlx`, dan test suite offline + live-gated.
- **BATASAN:** Tidak menyentuh parsing dokumen (Modul #1), tidak mengubah skema Qdrant (Modul #2), tidak membuat UI (Modul #4), tidak menambah crate Oracle/SSH, tidak menurunkan `CONSTRAINTS.md`.
- **ASUMSI:** Lihat §14 (Open Decisions) — setiap asumsi bernomor dan harus diputuskan AGY/Owner sebelum atau pada Task terkait.

---

## 1. Objective

Membangun crate **Rust 2021** `crates/triage-engine` yang:
1. **Mengunci disiplin `INTERVIEW → ANALYZE → CONFIRM → VERDICT` secara compile-time + guard runtime**, sehingga *Zero-Premature-Verdict = 100%* dan `VERDICT` mustahil tercapai tanpa konfirmasi eksplisit pengguna **dan** sitasi SOP non-kosong.
2. **Menjembatani Modul #2 tanpa mengubahnya:** `SearchRequest ` diisi apa adanya dari principal JWT, dan `MatchStatus::NoSopMatch` **wajib** menjadi *SOP-Gap* + jawaban penolakan terarah (bukan karangan langkah).
3. **Menegakkan Zero Direct DB / Zero Prod Execution (ADR-002)** secara struktural: tidak ada driver Oracle, tidak ada SSH runner, tidak ada `Command::new` di crate ini; seluruh referensi SQL/`srvrmgr` hanya teks advisory berlabel "eksekusi manual oleh Engineer".
4. **Menahan beban agen nyata (Agent-Loop Hardening):** stop caps, kompaksi 75%, *tool error-as-observation*, *cryptographic tool receipts* ber-`prev_hash`, *provider fallback chain*, dan *tolerant tool-call parser* — semuanya teruji offline.
5. **Menjaga identitas & audit:** Office 2-Tier RBAC (`user_kantor` / `admin_sop`), `argon2id`, JWT ≤ 15 menit + refresh ≤ 8 jam, *Immutable Audit Log* append-only ber-rantai hash.
6. **Menjaga rahasia:** Secret Scrubber `sop-core` dijalankan pada **pesan chat, paste log, hasil tool, baris audit, atribut OTel/Langfuse, dan payload Jev (`E1`)** — bukan hanya pada dokumen SOP.
7. **Melayani aset SOP secara aman:** *Asset Review Gate* (`review_status == approved`) + *Document Listing* kanonik untuk Panel Admin (Modul #4).

**Batas tanggung jawab (Out of Module #3):**
- Parsing/ingest dokumen dan pemanggilan Vision-LLM: Modul #1 (CLI `sop-ingestion`). Modul #3 hanya **mendaftarkan** `IngestResult` dan meneruskannya ke `SopVectorStore::upsert_ingest_result`.
- Embedding, Qdrant, versioning vektor: Modul #2.
- UI/SSE client, layout, a11y: Modul #4 (`web/`).
- Model serving (`mistral.rs`/`vLLM`): proses terpisah; Modul #3 hanya klien HTTP ke endpoint lokal.
- Fase 2–3 (Graphiti, Promptfoo loop, Kestra/Temporal): di luar cakupan.

---

## 2. Tech Stack & Keputusan Crate (versi terverifikasi 2026-11-29)

| Kebutuhan | Pilihan | Bukti verifikasi |
| :--- | :--- | :--- |
| HTTP server | `axum = "0.8.9"` | `cargo search axum --limit 1` di `lightvela-vm` |
| Middleware/limit | `tower = "0.5.3"`, `tower-http = "0.7.1"` (`trace`, `limit`, `compression`, `timeout`, `ServeDir`) | idem |
| Async runtime | `tokio = "1"` (fitur ditambah: `signal`, `sync`, `fs`) | sudah ada di workspace |
| PostgreSQL | `sqlx = "0.9.1"` (`runtime-tokio-rustls`, `postgres`, `chrono`, `uuid`, `json`, `migrate`) | `cargo search sqlx`; §14 D2 (makro vs runtime query) |
| JWT | `jsonwebtoken = "12.0.0"` (HS256) | `cargo search jsonwebtoken` |
| Password hashing | `argon2 = "0.6.0"` + `rand = "0.10.4"` (salt 16 B) | `cargo search argon2 / rand` |
| LLM orchestration | `rig-core = "0.47.1"` (sesuai ADR-003) | `cargo search rig-core` (0.47.1 = versi terbaru saat ini) |
| MCP server | `rmcp = "1.4.0"` **atau** terkini `3.12.0` — **keputusan terbuka §14 D1** | ADR-003 mengunci `1.4.0`; `cargo search rmcp` = `3.12.0` |
| OTel | `opentelemetry = "0.33.1"`, `opentelemetry-otlp = "0.33.1"` (OTLP/HTTP ke Langfuse self-hosted) | `cargo search` |
| SSE stream | `async-stream = "0.3.6"`, `tokio-stream = "0.1.19"`, `futures-util = "0.3.34"`, `axum::response::sse` | `cargo search` |
| Logging | `tracing = "0.1"`, `tracing-subscriber = "0.3.23"` (json layer, `EnvFilter`) | `cargo search` |
| Domain types | `sop-core` (path), `sop-memory-rag` (path), `serde`, `serde_json`, `schemars 0.8`, `thiserror`, `chrono`, `sha2`, `hex = "0.4.3"`, `uuid` | workspace + `cargo search hex` |
| Test dev-deps | `wiremock = "0.6.5"`, `tower` (`ServiceExt::oneshot`), `sop-test-support` (path) | `cargo search wiremock` |

**Batas dependensi (wajib dipertahankan):**
- **Dilarang** menambah `oracle`/`sibyl`/`oci`/`odpi`, `russh`/`ssh2`/`openssh`/`async-ssh2-tokio`, atau memanggil `Command::new("sqlplus"|"ssh")` (§1 Floor CONSTRAINTS.md, ADR-002). Test `zero_db_policy` diperluas ke `crates/triage-engine/src`.
- **Tidak ada** `unsafe`, `#[allow(...)]`, `.unwrap()`/`.expect()` pada input runtime, `todo!()`, atau `#[ignore]`.
- **Tidak ada crate rate-limit baru:** limiter ditulis sendiri dengan `tokio::sync::Mutex` + sliding window (menghindari dependensi belum terverifikasi).

### 2.1 Spike wajib (blocking, dicatat di plan)
- **Spike S4 — rmcp API surface:** pin versi (D1), buktikan macro tool router / server handler / tool schema dapat mengekspos 5 tool di §9 dan server stdio tidak membuka socket jaringan. Keluaran: catatan API + keputusan versi.
- **Spike S5 — rig-core 0.47.1 integrasi provider lokal:** buktikan pemakaian completion + tool-call ke endpoint OpenAI-compatible `mistral.rs` (`:8000`), termasuk bentuk pesan tool *round-trip*. Bila API `rig-core` menuntut abstaksi berbeda, Modul #3 tetap memakai trait internal §12 (`TriageModelClient`) dan `rig-core` diadaptasi di satu modul (`agent/provider/rig_adapter.rs`).

---

## 3. HTTP API (Axum) — Permukaan Resmi V1

**Prinsip:** klien **tidak pernah** mengirim `stage`. Transisi state hanya dihitung server. Semua endpoint JSON memakai amplop error §11. `x-request-id` (UUIDv4) dibuat server bila tidak ada, dikembalikan di header respons + event `done` + baris audit.

### 3.1 Rute

| Method | Path | Auth | Body / Query | Sukses | Error utama |
| :--- | :--- | :--- | :--- | :--- | :--- |
| `GET` | `/healthz` | publik | — | `200 {status:"ok", version}` | — |
| `GET` | `/readyz` | publik | — | `200` bila PG+Qdrant+provider ok | `503 DEPENDENCY_UNAVAILABLE` |
| `POST` | `/api/v1/auth/login` | publik | `{username, password}` | `200 {access_token, token_type:"Bearer", expires_in, refresh_token, user:{user_id,username,role}}` | `401 INVALID_CREDENTIALS`, `423 ACCOUNT_LOCKED`, `429 RATE_LIMITED` |
| `POST` | `/api/v1/auth/refresh` | publik | `{refresh_token}` | `200` (rotasi: token lama dicabut) | `401 INVALID_REFRESH_TOKEN`, `401 REFRESH_REUSE_DETECTED` |
| `POST` | `/api/v1/auth/logout` | bearer | — | `204` (cabut family refresh) | `401` |
| `GET` | `/api/v1/auth/me` | bearer | — | `200 {user_id, username, role, expires_at}` | `401` |
| `POST` | `/api/v1/sessions` | bearer | `{segment?}` | `201 {session_id, stage:"INTERVIEW", slots, created_at}` | `429 SESSION_LIMIT` |
| `GET` | `/api/v1/sessions` | bearer | `?limit=&cursor=` | `200 {items, next_cursor}` (hanya milik sendiri) | — |
| `GET` | `/api/v1/sessions/{id}` | bearer (owner/admin) | `?after_turn=` | `200 {session_id, stage, slots, fast_path, messages[]}` | `404 SESSION_NOT_FOUND` |
| `POST` | `/api/v1/sessions/{id}/messages` | bearer (owner) | `{content, log_paste?}` | `200 text/event-stream` (default) atau `200 JSON` (`?stream=false`) | `409 STAGE_CONFLICT`, `413 PAYLOAD_TOO_LARGE`, `422 LOOP_BUDGET_EXHAUSTED`, `503 MODEL_UNAVAILABLE` |
| `POST` | `/api/v1/sessions/{id}/handover` | bearer (owner) | — | `201 {handover_id, markdown, citations}` | `409 STAGE_CONFLICT` (belum `VERDICT`) |
| `GET` | `/api/v1/assets/{asset_id}` | bearer | — | `200` byte gambar + `ETag` | `404 ASSET_NOT_FOUND` (termasuk saat *pending_review*/*rejected* — tanpa bocor status) |
| `GET` | `/api/v1/admin/documents` | admin | `?segment=&source_type=&q=&include_archived=&limit=&cursor=` | `200 {items:[{doc_id, source_filename, segment, source_type, active_version, valid_from, is_archived, assets_pending, gaps_open}], next_cursor}` | `403 FORBIDDEN` |
| `POST` | `/api/v1/admin/ingest-results` | admin | `IngestResult` | `201 {upsert: UpsertReport, doc_id, doc_version}` | `409 STALE_VERSION_REJECTED`, `409 SCHEMA_MISMATCH`, `413` |
| `POST` | `/api/v1/admin/documents/{doc_id}/archive` | admin | — | `200 {doc_id, archived_at, points_deactivated}` | `404 DOCUMENT_NOT_FOUND` |
| `GET` | `/api/v1/admin/documents/{doc_id}/consistency` | admin | — | `200 {consistent, registry_version, vector_version}` | `404` |
| `GET` | `/api/v1/admin/assets` | admin | `?review_status=&doc_id=&limit=&cursor=` | `200 {items:[{asset_id, doc_id, doc_version, mime_type, caption, review_status, section_heading}], next_cursor}` | `403` |
| `POST` | `/api/v1/admin/assets/{asset_id}/review` | admin | `{decision, note?}` | `200 {asset_id, review_status, reviewed_at}` | `404`, `409 REVIEW_CONFLICT` |
| `GET` | `/api/v1/admin/gaps` | admin | `?status=&segment=&limit=&cursor=` | `200 {items, next_cursor}` | `403` |
| `PATCH` | `/api/v1/admin/gaps/{gap_id}` | admin | `{status}` | `200 {gap_id, status, updated_at}` | `404` |
| `GET` | `/api/v1/admin/audit` | admin | `?from=&to=&event_type=&actor_id=&limit=&cursor=` | `200 {items, next_cursor}` (read-only) | `403` |
| `GET` | `/api/v1/admin/audit/verify` | admin | `?from_seq=&to_seq=` | `200 {checked, first_broken_seq, head_hash}` | `500 AUDIT_CHAIN_BROKEN` |

**Statik portal (Modul #4):** `ServeDir` di `/app/{*path}` **hanya** aktif bila `TriageConfig.portal_static_dir` di-set; default `None` sehingga Modul #3 tidak bergantung pada isi `web/` (§14 D5).

### 3.2 Protokol SSE (`POST /sessions/{id}/messages`)

Header respons: `Content-Type: text/event-stream`, `Cache-Control: no-store`, `X-Accel-Buffering: no`. Event (`event:` + `data:` JSON):

| Event | Payload | Kapan |
| :--- | :--- | :--- |
| `stage` | `{stage, previous_stage, fast_path, turn_index}` | setiap giliran (termasuk tetap di `INTERVIEW`) |
| `token` | `{delta}` | token jawaban mengalir (teks sudah di-scrub) |
| `slots` | `{slots, missing[]}` | setelah ekstraksi slot / koreksi |
| `tool_call` | `{tool_name, step, args_sha256, receipt_seq}` | sebelum eksekusi tool |
| `tool_result` | `{tool_name, is_error, duration_ms, receipt_seq, summary}` | setelah eksekusi tool (`summary` ≤ 500 char, ter-scrub) |
| `citations` | `{status, hits:[{doc_id, source_filename, segment, doc_version, section_heading, content_sha256, asset_ids[]}]}` | akhir `ANALYZE`/`CONFIRM`/`VERDICT` |
| `notice` | `{code, message}` | peringatan non-fatal (mis. `PROVIDER_FALLBACK`, `CONTEXT_COMPACTED`, `ZERO_DB_REFUSAL`) |
| `done` | `{request_id, trace_id, stage, verdict_kind, audit_seq, partial}` | **selalu** terakhir, juga saat gagal di tengah |
| `error` | `{code, message, request_id}` | kegagalan fatal (diikuti `done`) |

Aturan: `KeepAlive` 15 s; `done` wajib terkirim tepat sekali (drop klien tidak membatalkan penulisan audit); kegagalan LLM setelah `token` terkirim → `notice` + `done {partial:true}`, bukan koneksi putus.

### 3.3 Batas & middleware
- `DefaultBodyLimit::max(1 MiB)` global; `log_paste` ≤ **200 KB** (`infra/HARDWARE-SIZING.md` §2b), `content` ≤ 16 KB → `413 PAYLOAD_TOO_LARGE`.
- Rate limit in-memory: **30 req/menit per `user_id`**; login **10/menit** per `username` + hash IP; **3 sesi aktif** per user (`SESSION_LIMIT`).
- `ConcurrencyLimitLayer(64)` + `TimeoutLayer(90 s)` pada router (agent loop sendiri dibatasi 60 s, §6.2).
- `TraceLayer` tanpa header `authorization`/`cookie`; `CompressionLayer` untuk JSON (bukan SSE).

---

## 4. PostgreSQL 16 — Skema & Migrasi (sqlx)

Target produksi **PostgreSQL 16** (`DESIGN.md` §4); VM dev saat ini **PostgreSQL 18.6** → migrasi wajib valid di **16 dan 18** (tanpa fitur 17+/18-only). Skema memakai `TEXT + CHECK` (bukan `ENUM`) agar penambahan nilai tidak butuh `ALTER TYPE`.

### 4.1 Berkas migrasi (`crates/triage-engine/migrations/`, di-embed via `sqlx::migrate!("./migrations")`)

| File | Isi |
| :--- | :--- |
| `0001_auth.sql` | `users`, `refresh_tokens` |
| `0002_triage.sql` | `triage_sessions`, `triage_messages`, `handover_notes` |
| `0003_sop_registry.sql` | `sop_documents`, `sop_assets`, `sop_gaps` |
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
CREATE INDEX triage_sessions_user_idx ON triage_sessions (user_id, created_at DESC);

CREATE TABLE triage_messages (
    message_id UUID PRIMARY KEY,
    session_id UUID NOT NULL REFERENCES triage_sessions(session_id) ON DELETE CASCADE,
    turn_index INTEGER NOT NULL CHECK (turn_index >= 0),
    role       TEXT NOT NULL CHECK (role IN ('user','assistant','tool','system')),
    content    TEXT NOT NULL,                          -- SELALU hasil scrub_secrets
    tool_name  TEXT,
    is_error   BOOLEAN,
    citations  JSONB,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX triage_messages_session_idx ON triage_messages (session_id, turn_index);

CREATE TABLE handover_notes (
    handover_id UUID PRIMARY KEY,
    session_id  UUID NOT NULL REFERENCES triage_sessions(session_id) ON DELETE CASCADE,
    created_by  UUID NOT NULL REFERENCES users(user_id),
    markdown    TEXT NOT NULL,                         -- ter-scrub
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
    recorded_at   TIMESTAMPTZ NOT NULL DEFAULT now(),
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

-- Defensif: role aplikasi hanya INSERT/SELECT (dijalankan hanya bila role ada)
DO $$
BEGIN
    IF EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'triage_app') THEN
        REVOKE UPDATE, DELETE, TRUNCATE ON audit_log FROM triage_app;
        GRANT SELECT, INSERT ON audit_log TO triage_app;
    END IF;
END $$;
```

### 4.3 Rantai hash audit (`prev_hash`)

- Genesis: `prev_hash` = 64 karakter `0`.
- `record_hash = sha256_hex(prev_hash || LF || event_type || LF || recorded_at_rfc3339_millis || LF || actor_user_id || LF || session_id || LF || request_id || LF || canonical_json(payload))` — `LF` = satu karakter newline; `canonical_json` = kunci objek terurut leksikografis tanpa spasi (fungsi murni di `audit/chain.rs`, diuji dengan vektor hash tetap).
- Penulisan (satu transaksi): `SELECT pg_advisory_xact_lock(hashtext('ykztir.audit_log.chain'))` → `SELECT record_hash FROM audit_log ORDER BY seq DESC LIMIT 1` (atau genesis) → `INSERT ... RETURNING seq, record_hash`.
- **Satu pintu tulis:** hanya `AuditChain::append(event)`. Event wajib: `LOGIN_SUCCESS`, `LOGIN_FAILED`, `LOGIN_LOCKED`, `LOGOUT`, `REFRESH_ROTATED`, `REFRESH_REUSE_DETECTED`, `SESSION_CREATED`, `STAGE_TRANSITION`, `RETRIEVAL_QUERY`, `TOOL_RECEIPT`, `PROVIDER_FALLBACK`, `CONTEXT_COMPACTED`, `VERDICT_ISSUED`, `NO_SOP_MATCH_RECORDED`, `HANDOVER_GENERATED`, `ASSET_REVIEWED`, `ASSET_SERVED`, `DOCUMENT_REGISTERED`, `DOCUMENT_ARCHIVED`, `GAP_UPDATED`, `AUTHZ_DENIED`, `INPUT_SCRUBBED` (hanya hitungan, bukan isi).
- `seq` menjadi `audit_seq` di event `done`; `trace_id` OTel disimpan di `payload` agar trace ↔ audit dapat direkonsiliasi.
- **Verifikasi:** `AuditChain::verify(from,to)` menghitung ulang rantai → dipakai `GET /admin/audit/verify`. Test `audit_chain` wajib: (a) 3 append berurutan valid; (b) mutasi `payload` baris lama terdeteksi (`first_broken_seq`); (c) `UPDATE`/`DELETE` ditolak trigger (live test).

---

## 5. 4-Stage State Machine + Fast Path

### 5.1 Tipe inti (`src/state/machine.rs`, `src/state/slots.rs`)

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
    pub component: Option<String>, // opsional (mis. OHS, Workflow, EIM)
    pub has_log_paste: bool,       // bukti tambahan, bukan syarat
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
    pub asset_ids: Vec<String>,
}

/// Satu-satunya bukti sah untuk masuk VERDICT.
pub struct ConfirmedAnalysis {
    pub verdict_kind: VerdictKind,
    pub citations: Vec<Citation>,  // WAJIB non-empty
    pub confirm_turn_index: u32,
}

impl ConfirmedAnalysis {
    /// Gagal dengan SLOT_INCOMPLETE bila citations kosong (termasuk jalur NoSopMatch).
    pub fn new(
        verdict_kind: VerdictKind,
        citations: Vec<Citation>,
        confirm_turn_index: u32,
    ) -> Result<Self, TriageError>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StageSignal {
    SlotUpdate { slots: TriageSlots },
    RetrievalDone { matched: bool, citations: Vec<Citation> },
    Confirmation { decision: Confirmation },
    FollowUp,
    InjectionRefused,
    ZeroDbRefusal,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Confirmation { Yes, No, Ambiguous }
```

### 5.2 Tabel transisi (total & eksklusif)

| Dari | Sinyal | Ke | Guard |
| :--- | :--- | :--- | :--- |
| `INTERVIEW` | `SlotUpdate` (slot belum lengkap) | `INTERVIEW` | `turn_count < max_interview_turns (4)` → pertanyaan terarah; `≥ 4` → `notice SLOT_CHECKLIST` deterministik, tetap `INTERVIEW` |
| `INTERVIEW` | `SlotUpdate` (slot lengkap) | `ANALYZE` | `fast_path = (turn_index == 0)`; `ANALYZE` **selalu** dijalankan |
| `ANALYZE` | `RetrievalDone { matched: true, citations }` | `CONFIRM` | `citations.len() >= 1` |
| `ANALYZE` | `RetrievalDone { matched: false }` | `CONFIRM` | gap dicatat (§8.3) **sebelum** `CONFIRM`; `verdict_kind = NoSopMatch` |
| `ANALYZE` | (what-if `Confirmation::Yes`) | `VERDICT` | **DILARANG** — tidak ada arm; dijaga `match` exhaustive + test |
| `CONFIRM` | `Confirmation::Yes` | `VERDICT` | wajib `ConfirmedAnalysis::new(...)?` |
| `CONFIRM` | `Confirmation::No` | `INTERVIEW` | `hops += 1`; `hops > max_stage_hops (3)` → `422 STAGE_STALLED` |
| `CONFIRM` | `Confirmation::Ambiguous` (≤ 2×) | `CONFIRM` | pertanyaan ya/tidak **template deterministik**; ke-3× dianggap `No` |
| `VERDICT` | `FollowUp` | `VERDICT` | retrieval ulang hanya bila query/segment berubah; `handover` diizinkan |
| `INTERVIEW/ANALYZE/CONFIRM` | `InjectionRefused` / `ZeroDbRefusal` | tetap | `notice` + audit `AUTHZ_DENIED`; stage **tidak** berubah |

**Invarian yang diuji eksplisit:**
1. `VERDICT` hanya dari `CONFIRM` dengan sinyal positif.
2. `VERDICT` mustahil dengan `citations.is_empty()`; pada `NoSopMatch` verdict memuat **0 langkah/command** dan hanya berisi pernyataan tidak ditemukan + jalur eskalasi.
3. `fast_path` tidak pernah melewati `ANALYZE` maupun `CONFIRM`.
4. Stage tidak pernah kembali ke `INTERVIEW` setelah `VERDICT` pada sesi yang sama.
5. Klien tidak dapat menyuntikkan `stage` (tidak ada field di DTO; test `deny_unknown_fields`).

### 5.3 Fast Path & Zero-Premature-Verdict
- **Slot minimum untuk `ANALYZE`:** `segment` ∧ `environment` ∧ `symptom` (≥ 8 karakter setelah scrub). `component` & `has_log_paste` memperkaya retrieval, bukan syarat.
- **Fast path** = slot lengkap pada `turn_index == 0` → `INTERVIEW` dilewati, `ANALYZE` → `CONFIRM` tetap wajib; `CONFIRM` fast path = satu pertanyaan ringkas (selaras `expected_state: CONFIRM` di `evals/`).
- **Anti-premature-verdict:** setiap jawaban `VERDICT` wajib memuat (a) sitasi lengkap, (b) label "verifikasi & eksekusi manual oleh Engineer" untuk blok SQL/CLI, (c) `asset_ids` yang lolos gate, (d) `audit_seq`.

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
    pub context_window_tokens: u32,    // default 8_192 (selaras MAX_MODEL_CONTEXT_LENGTH Modul #2)
}
```

### 6.2 Stop conditions (wajib, bukan opsional)
1. **Langkah:** 1 langkah = 1 completion **atau** 1 eksekusi tool; `step > max_steps_per_turn` → `notice LOOP_BUDGET_EXHAUSTED` + `done {partial:true}` (`422` untuk `?stream=false`).
2. **Wall clock:** 60 s per giliran (`tokio::time::timeout`) → `504 TURN_TIMEOUT`; sesi tetap hidup.
3. **Token sesi:** akumulasi estimasi `prompt+completion`; melewati `max_session_tokens` → tolak giliran baru dengan `422 SESSION_TOKEN_BUDGET_EXHAUSTED` + saran sesi baru (riwayat tetap tersimpan).
4. **No-progress:** hash `(tool_name, canonical_json(args))`; 3× identik berturut-turut → berhenti, `notice NO_PROGRESS`, ajukan klarifikasi tanpa memanggil LLM lagi.

### 6.3 Context compaction (75%) & tool-result clearing
- Pemicu: `estimated_tokens >= compaction_ratio * context_window_tokens`.
- Aksi **deterministik (tanpa LLM tambahan)**: (a) 6–8 giliran terakhir *verbatim*; (b) giliran lama diringkas menjadi `SessionDigest { bullets }` berisi `turn_index`, `stage`, delta slot, `doc_id`/versi sitasi; (c) hasil tool lama → stub 1 baris `<tool_result name=... sha256=... cleared/>` (≤ `tool_result_stub_bytes`); (d) audit `CONTEXT_COMPACTED {before_tokens, after_tokens, dropped_turns}`.
- Test: setelah kompaksi (i) estimasi token turun, (ii) `slots`/`stage`/`citations` utuh, (iii) tidak ada kredensial di digest.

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

- Error tool **tidak pernah** memicu panic atau memutus SSE: dipetakan ke `ToolObservation { is_error: true }` dan dikembalikan ke model sebagai observasi.
- Hasil > `max_tool_result_bytes` dipotong pada batas karakter UTF-8 dengan `truncated: true` + `full_result_sha256`.
- Whitelist tool statis (§9); nama lain → `TOOL_NOT_ALLOWED` dan tidak pernah dieksekusi.

### 6.5 Cryptographic tool receipts
- Setiap pemanggilan tool menulis baris audit `TOOL_RECEIPT`: `{tool_name, step, args_sha256, result_sha256, full_result_sha256, duration_ms, is_error, truncated}` + rantai `prev_hash`/`record_hash` §4.3.
- `receipt_seq` (`audit_log.seq`) dilampirkan pada event SSE `tool_call`/`tool_result` sehingga klien dapat memverifikasi lewat `/admin/audit`.
- `args_sha256`/`result_sha256` dihitung atas teks **ter-scrub**; teks mentah tidak pernah diaudit.

### 6.6 Provider fallback chain

```rust
pub trait TriageModelClient: Send + Sync {
    fn provider_id(&self) -> &'static str;
    async fn complete(&self, req: CompletionRequest) -> Result<CompletionResponse, TriageError>;
    async fn health(&self) -> Result<(), TriageError>;
}
```

- Urutan default: `mistral-rs-local` (primary) → `openai-compat-local` (`vLLM`/`Ollama`, opsional) → `jev-e1` (hanya bila `E1_ENABLED=true` dan endpoint terjangkau).
- Trigger: timeout, 5xx, JSON invalid **setelah** satu percobaan perbaikan, atau koneksi ditolak. Setiap perpindahan → `notice PROVIDER_FALLBACK {from,to,reason}` + audit.
- **Jev (`E1`) redaction guard:** payload **hanya** `{stage, slot_presence_flags, question_type, segment, schema_version}` + pertanyaan sintetis; larangan keras memuat teks SOP/log/path/kredensial. Test `jev_redaction` wajib: (a) 0 kebocoran string sensitif uji, (b) fallback lokal 100% jalan saat Jev gagal/timeout.

### 6.7 Tolerant tool-call parser
Empat bentuk yang diterima dari model lokal:
1. OpenAI-style `message.tool_calls[].function { name, arguments }`.
2. Blok berpagar berisi JSON `{ "tool": "...", "arguments": {...} }` (alias kunci: `tool`/`name`/`function`).
3. Objek JSON telanjang pada seluruh konten.
4. Tag XML ringan: `<tool name="sop_search">{...}</tool>`.

Aturan: (a) argumen divalidasi terhadap JSON Schema hasil `schemars::schema_for!` per tool; (b) maksimum **1** percobaan perbaikan (re-prompt menyertakan error skema, tanpa teks dokumen mentah); (c) `arguments` ≤ 8 KB; (d) maksimum 1 tool call dieksekusi per langkah (sisanya diabaikan + `notice TOOL_CALL_TRUNCATED`); (e) validasi gagal → `ToolObservation { is_error: true, code: TOOL_VALIDATION_FAILED }`, eksekusi tidak pernah terjadi; (f) kedalaman objek ≤ 8, jumlah kunci ≤ 64.

---

## 7. Office 2-Tier RBAC, Autentikasi & Sesi

| Aspek | Ketetapan |
| :--- | :--- |
| Role | `user_kantor` (triage, paste log, handover miliknya) · `admin_sop` (semua + dokumen/aset/gap/audit). Nilai role **sama** dengan `role_acl` Modul #2 (`sop-core` default `["user_kantor","admin_sop"]`). |
| Password | `argon2id` (`m = 19_456 KiB`, `t = 2`, `p = 1`, salt 16 B dari `rand` OS RNG, output 32 B), PHC string di `users.password_hash`; verifikasi constant-time lewat `PasswordHash::verify_password`. |
| Access token | JWT HS256, TTL **900 s**, claims `sub, role, jti, iat, exp, iss=triage-issuer, aud=triage-api`; secret dari env `TRIAGE_JWT_SECRET` (divalidasi ≥ 32 byte, tidak pernah di-log). |
| Refresh token | Opaque 32 B acak (base64url), TTL **28_800 s**, disimpan sebagai sha256 di `refresh_tokens`, **rotasi wajib**; pemakaian token `revoked` → cabut seluruh `family_id` + audit `REFRESH_REUSE_DETECTED`. |
| Lockout | 5 kegagalan berturut → `locked_until = now() + 15 min` + audit `LOGIN_LOCKED`; login sukses me-reset penghitung. |
| Route guard | Extractor `AuthUser` (bearer) dan `RequireAdmin`; role **tidak pernah** dibaca dari body/query. |
| Objek-level | `session.user_id == caller.user_id` atau `admin_sop`; aset §8; dokumen/gap/audit hanya `admin_sop`. Pelanggaran → `404` (sesi/aset) atau `403` (route admin) + audit `AUTHZ_DENIED`. |

**Integrasi Modul #2:** `SearchRequest.caller_role` diisi dari klaim JWT sehingga filter `role_acl` Modul #2 menegakkan izin per dokumen **tanpa perubahan kode Modul #2**; `include_inactive = (role == admin_sop && flag)`.

---

## 8. Asset Review Gate, Document Listing & SOP-Gap

### 8.1 Celah yang sengaja ditutup di Modul #3
Modul #1 menulis `storage_uri = local://{doc_id}/v{version}/{filename}` dan `asset_id = {doc_id}:v{version}:img{order_index}` dengan `review_status = pending_review`, sedangkan **payload Qdrant Modul #2 tidak memuat `review_status`**. Karena itu Modul #3 menjadi **sumber kebenaran status review** via tabel `sop_assets` (diisi saat dokumen didaftarkan); gerbang pelayanan membaca tabel itu, bukan Qdrant.

### 8.2 Gerbang pelayanan aset (`GET /api/v1/assets/{asset_id}`)
Lolos hanya bila **keempatnya** benar; jika tidak → `404 ASSET_NOT_FOUND` (tidak membocorkan status):
1. `sop_assets.review_status = approved`.
2. Dokumen `is_archived = false` **dan** `sop_assets.doc_version = sop_documents.active_version`.
3. `caller.role` termasuk `sop_documents.role_acl`.
4. `storage_uri` berskema `local://` (`s3://` → `ASSET_STORAGE_UNSUPPORTED`, MinIO di-defer §14 D8) dan path hasil resolusi berada **di dalam** `TriageConfig.assets_root` (kanonik + `starts_with`), tanpa `..`, tanpa nama perangkat Windows.

Respons: `Content-Type` whitelist `image/png|image/jpeg|image/webp`, `ETag: content_sha256`, `Cache-Control: private, no-store`, `X-Content-Type-Options: nosniff`, `Content-Disposition: inline; filename=...` (disanitasi). Audit `ASSET_SERVED` tanpa isi biner. Test wajib bernama `asset_review_gate` (gate CONSTRAINTS.md §2): pending → 404, rejected → 404, approved+aktif+ACL → 200 + header benar, approved+tidak aktif → 404, approved+role salah → 404, uri traversal → 404.

### 8.3 SOP-Gap Detector (`sop_gaps`)
- Dipanggil **hanya** saat `SearchResponse.status == NoSopMatch` pada tahap `ANALYZE` (satu kali per giliran, idempoten).
- `query_text` = query pengguna ter-scrub; `query_hash = sha256_hex(segment || NUL || scrubbed_query)`; `INSERT ... ON CONFLICT (query_hash, segment) DO UPDATE SET occurrence_count = sop_gaps.occurrence_count + 1, updated_at = now()`.
- Audit `NO_SOP_MATCH_RECORDED {gap_id, segment, occurrence_count}`. Jawaban ke pengguna: pernyataan tegas tidak menemukan SOP + tawaran Handover/Escalation Note (bukan langkah karangan).

### 8.4 Document Listing & Registry
- Sumber: `sop_documents` (inventaris kanonik) + agregat `assets_pending`/`gaps_open` via satu query ber-`LEFT JOIN LATERAL`.
- Registrasi: `POST /admin/ingest-results` menerima `sop_core::IngestResult` (`deny_unknown_fields`, ≤ 1 MiB) → **satu transaksi**: upsert `sop_documents` + upsert `sop_assets` (status review **dipertahankan** bila `storage_uri` dan `mime_type` identik; selain itu kembali `pending_review`) + audit `DOCUMENT_REGISTERED` → setelah commit, `SopVectorStore::upsert_ingest_result` dengan retry 2× pada `Err(PartialUpsert)` (kontrak Modul #2).
- Arsip: `POST /admin/documents/{doc_id}/archive` → `SopVectorStore::archive_document` + `is_archived = true` + audit.
- **Drift:** `/admin/documents/{doc_id}/consistency` membandingkan `sop_documents.active_version` vs `SopVectorStore::active_version(doc_id)` → `{consistent, registry_version, vector_version}`.
- Pagination keyset `(updated_at DESC, doc_id DESC)`, `limit ≤ 100`, kursor = base64 kunci terakhir.

---

## 9. Non-DB MCP Tools (rmcp)

Server MCP stdio `triage-mcp` (binary kedua) + `ToolRegistry` yang **sama** dipakai *agent loop* in-process (tanpa hop jaringan). Tidak ada tool yang membuka soket keluar selain ke Qdrant/LLM lokal (lewat `SopRetriever`), dan tidak ada tool yang menjalankan proses OS.

| Tool | Argumen (JSON Schema dari `schemars`) | Perilaku | Izin |
| :--- | :--- | :--- | :--- |
| `sop_search` | `{query, segment?, source_type?, top_k? (1..=10)}` | `SopRetriever::search` dengan `caller_role` principal; balikan `{status, hits:[sitasi ringkas ≤ 500 char]}`; `NoSopMatch` **bukan** error (`is_error: false`) | `user_kantor`, `admin_sop` |
| `sop_gap_record` | `{segment, query_text, session_id?}` | upsert `sop_gaps` (§8.3) → `{gap_id, occurrence_count}` | `user_kantor`, `admin_sop` |
| `handover_note_generate` | `{session_id}` | butuh stage `VERDICT` (selain itu `is_error: true, code STAGE_CONFLICT`); markdown deterministik dari verdict + citations, disimpan di `handover_notes` | pemilik sesi, `admin_sop` |
| `document_list` | `{segment?, include_archived? (false), limit? (≤ 50)}` | membaca `sop_documents` (inventaris internal, **bukan** DB Oracle) | `admin_sop` |
| `asset_metadata` | `{asset_id}` | metadata saja (caption ter-scrub, `review_status`); **tidak pernah** byte/URI mentah; hanya yang `approved` | `user_kantor` (approved), `admin_sop` |

Aturan umum: respons ≤ `max_tool_result_bytes` + `truncated`; setiap panggilan menghasilkan `TOOL_RECEIPT` (§6.5) dan baris audit; nama tool di luar daftar → `TOOL_NOT_ALLOWED` (tidak dieksekusi); test `zero_db_policy` diperluas: tidak ada `std::process::Command` di `crates/triage-engine/src` dan tidak ada crate Oracle/SSH di `Cargo.toml`/`Cargo.lock`.

---

## 10. Observability (Langfuse OTel)

- `TelemetryConfig { otlp_endpoint: Option<String>, service_name: String (default triage-engine), sample_ratio: f32 (0.0..=1.0), langfuse_host: Option<String>, redact_content: bool (default true) }`.
- `otlp_endpoint = None` → hanya `tracing` (offline & test aman). Bila di-set → `opentelemetry_otlp::SpanExporter` (OTLP/HTTP) + `BatchSpanProcessor` + flush saat shutdown.

| Span | Atribut (ter-scrub, ≤ 2 KB/atribut) |
| :--- | :--- |
| `triage.turn` | `session_id, stage, previous_stage, turn_index, fast_path, verdict_kind, steps_used` |
| `retrieval.query` | `segment, top_k, status, hit_count, latency_ms` |
| `llm.completion` | `provider_id, model, prompt_tokens, completion_tokens, ttft_ms, attempt, fallback_from` |
| `tool.call` | `tool_name, is_error, duration_ms, receipt_seq, truncated` |
| `db.query` | `statement_name` (**tanpa** SQL/parameter) |

**Larangan:** `Authorization`, `Cookie`, password, `refresh_token`, `TRIAGE_JWT_SECRET`, API key, teks SOP mentah, path server, IP produksi. `trace_id` (32 hex) disimpan di `audit_log.payload` agar trace ↔ audit dapat direkonsiliasi. Test offline `telemetry_redaction` memastikan `sanitize_attributes()` tidak pernah mengeluarkan kunci/nilai terlarang.

---

## 11. Error Codes (`TriageErrorCode`, SCREAMING_SNAKE_CASE)

Amplop: `{"error": {"code": "...", "message": "...", "request_id": "...", "details": {...}}}` — `message` tidak pernah memuat teks mentah/kredensial; `details` ter-scrub.

| Kode | HTTP | Arti |
| :--- | :---: | :--- |
| `INVALID_ARGUMENT` | 400 | Validasi body/query gagal |
| `INVALID_CREDENTIALS` | 401 | Username/password salah (pesan generik) |
| `UNAUTHORIZED` | 401 | Token tidak ada/kedaluwarsa/invalid |
| `INVALID_REFRESH_TOKEN` | 401 | Refresh tidak dikenal/kedaluwarsa |
| `REFRESH_REUSE_DETECTED` | 401 | Token revoked dipakai ulang → seluruh family dicabut |
| `FORBIDDEN` | 403 | Role tidak berhak |
| `SESSION_NOT_FOUND` / `DOCUMENT_NOT_FOUND` / `ASSET_NOT_FOUND` / `GAP_NOT_FOUND` | 404 | Tidak ada **atau** tidak berhak (tanpa bocor) |
| `STAGE_CONFLICT` | 409 | Aksi tidak sah untuk stage sekarang (mis. handover sebelum `VERDICT`) |
| `STALE_VERSION_REJECTED` | 409 | Diteruskan dari Modul #2 |
| `SCHEMA_MISMATCH` | 409 | Diteruskan dari Modul #2 (koleksi Qdrant) |
| `REVIEW_CONFLICT` | 409 | Aset sudah diputuskan dan keputusan berbeda |
| `SLOT_INCOMPLETE` | 422 | Slot wajib belum lengkap / citations kosong untuk `VERDICT` |
| `STAGE_STALLED` | 422 | `max_stage_hops` terlampaui |
| `LOOP_BUDGET_EXHAUSTED` / `NO_PROGRESS` | 422 | Hardening stop condition |
| `SESSION_TOKEN_BUDGET_EXHAUSTED` | 422 | Batas token sesi |
| `ACCOUNT_LOCKED` | 423 | Lockout aktif |
| `SESSION_LIMIT` / `RATE_LIMITED` | 429 | Batas sesi aktif / batas laju |
| `PAYLOAD_TOO_LARGE` | 413 | Paste log > 200 KB atau JSON > 1 MiB |
| `ASSET_STORAGE_UNSUPPORTED` | 404 | Skema `storage_uri` tidak didukung V1 |
| `DEPENDENCY_UNAVAILABLE` | 503 | PostgreSQL/Qdrant tidak siap (`/readyz`) |
| `MODEL_UNAVAILABLE` / `PROVIDER_FALLBACK_EXHAUSTED` | 503 | Seluruh provider gagal |
| `TURN_TIMEOUT` | 504 | Wall clock giliran terlampaui |
| `AUDIT_CHAIN_BROKEN` | 500 | `verify` menemukan rantai rusak (insiden keamanan) |
| `INTERNAL` | 500 | Lain-lain (`message` generik + `request_id`) |

`TOOL_NOT_ALLOWED` dan `TOOL_VALIDATION_FAILED` dipakai sebagai `ToolObservation` (bukan respons HTTP), kecuali dipanggil langsung via `triage-mcp`. Tipe: `thiserror::Error` pada `TriageError { code, message, details, request_id }` dengan satu `impl IntoResponse` (pemetaan kode→status diuji total).

---

## 12. Public Rust API & Struktur Crate

```text
crates/triage-engine/
├── Cargo.toml                 # lib + [[bin]] triage-api + [[bin]] triage-mcp
├── migrations/                # 0001..0004 (§4.1)
├── src/
│   ├── lib.rs                 # re-export publik
│   ├── config.rs              # TriageConfig + validate() + loader env (tanpa set_var)
│   ├── error.rs               # TriageError, TriageErrorCode, IntoResponse
│   ├── models.rs              # DTO HTTP/SSE (Serialize/Deserialize/JsonSchema)
│   ├── auth/{mod,password,jwt,refresh,rbac,middleware,ratelimit}.rs
│   ├── db/{mod,pool,repositories/{users,sessions,documents,assets,gaps}}.rs
│   ├── audit/{mod,chain,events}.rs
│   ├── state/{mod,machine,slots,router}.rs
│   ├── agent/{mod,agent_loop,compaction,parser,receipts,provider/{mod,rig_adapter,local,jev}}.rs
│   ├── retrieval.rs           # adaptor SopRetriever -> Citation + gap hook
│   ├── assets.rs              # AssetGate (review + path containment + tipe)
│   ├── mcp/{mod,registry,tools/{search,gap,handover,documents,assets}}.rs
│   ├── api/{mod,router,sse,handlers/{auth,sessions,assets,admin,health}}.rs
│   ├── telemetry.rs
│   ├── bin/triage-api.rs
│   └── bin/triage-mcp.rs
└── tests/
    ├── config_test.rs  state_machine_test.rs  slots_test.rs  router_test.rs
    ├── parser_test.rs  compaction_test.rs  receipts_test.rs  provider_fallback_test.rs
    ├── auth_test.rs  rbac_test.rs  session_api_test.rs  sse_test.rs
    ├── assets_gate_test.rs  documents_api_test.rs  gaps_test.rs
    ├── input_scrub_test.rs  jev_redaction_test.rs  telemetry_redaction_test.rs
    ├── audit_chain_test.rs  error_mapping_test.rs
    └── live/{postgres_live_test.rs, triage_live_test.rs}
```

Trait kunci (semua fallible, tanpa `unwrap`):

```rust
#[async_trait::async_trait]
pub trait TriageModelClient: Send + Sync {
    fn provider_id(&self) -> &'static str;
    async fn complete(&self, req: CompletionRequest) -> Result<CompletionResponse, TriageError>;
    async fn health(&self) -> Result<(), TriageError>;
}

#[async_trait::async_trait]
pub trait StructuredRouter: Send + Sync {
    async fn classify(&self, req: &RouterRequest) -> Result<RouterDecision, TriageError>;
}

#[async_trait::async_trait]
pub trait AuditSink: Send + Sync {
    async fn append(&self, event: AuditEvent) -> Result<i64, TriageError>; // -> seq
    async fn verify(&self, from_seq: i64, to_seq: i64) -> Result<AuditVerifyReport, TriageError>;
}

#[async_trait::async_trait]
pub trait ToolRegistry: Send + Sync {
    fn tools(&self) -> &[ToolSpec]; // whitelist statis (§9)
    async fn invoke(&self, principal: &Principal, call: &ToolCall) -> ToolObservation;
}

#[async_trait::async_trait]
pub trait AssetGate: Send + Sync {
    async fn authorize(&self, principal: &Principal, asset_id: &str)
        -> Result<AssetHandle, TriageError>;
}

pub struct TriageEngine<R, A, T, M, G>
where
    R: SopRetriever,
    A: AuditSink,
    T: ToolRegistry,
    M: TriageModelClient,
    G: AssetGate,
{ /* fields privat */ }
```

Semua dependensi eksternal berada di balik trait → test offline memakai `FakeRetriever`, `InMemoryAudit`, `StaticTools`, `ScriptedModel`, `FakeGate` tanpa jaringan/PG/Qdrant.

---

## 13. Testing Strategy

**Baseline terukur (`lightvela-vm`, 2026-11-29, sebelum Modul #3 ditulis):** `cargo test --workspace` **77/77 PASS** (7 `sop-core`, 37 `sop-ingestion`, 33 `sop-memory-rag`); `cargo llvm-cov --workspace` **80.17% lines**; `gitleaks` **0 leaks** (36 commit); `bash ./init.sh` **exit 1** hanya karena `gitleaks` tidak ada di `PATH` non-login (pre-existing — §14 D7).

**Offline (target utama; tanpa jaringan/PG/Qdrant/model):**

| Area | Test | Isi wajib |
| :--- | :--- | :--- |
| State machine | `state_machine_test` | seluruh pasangan `(stage, signal)`; `VERDICT` tanpa `ConfirmedAnalysis` ditolak; `fast_path` tetap melewati `ANALYZE`→`CONFIRM`; `max_stage_hops` |
| Slot & router | `slots_test`, `router_test` | ekstraksi segmen/environment/simptom; `HeuristicRouter` deterministik; injeksi & permintaan DB ditolak tanpa ubah stage |
| Parser | `parser_test` | 4 bentuk tool-call, argumen invalid, `arguments` > 8 KB, kedalaman > 8, perbaikan 1×, `TOOL_VALIDATION_FAILED` |
| Compaction | `compaction_test` | pemicu 75%, 6–8 giliran verbatim, stub tool 1 baris, slots/stage/citations terjaga |
| Receipts & audit | `receipts_test`, `audit_chain_test` | urutan `prev_hash`, sha256 args/result deterministik, mutasi terdeteksi, genesis 64 nol |
| Scrub | `input_scrub_test` (**nama gate CONSTRAINTS.md**) | `-storepass`/`password=`/PEM/Bearer/TNS pada `content`, `log_paste`, `ToolObservation.message`, baris audit, atribut telemetry → 0 kebocoran |
| Asset gate | `assets_gate_test` (**nama gate**) | matriks §8.2 termasuk traversal dan `s3://` |
| Jev E1 | `jev_redaction_test` (**nama gate**) | payload Jev hanya slot-state; 0 kebocoran; fallback lokal saat Jev down |
| RBAC & API | `auth_test`, `rbac_test`, `session_api_test` | argon2id verify, JWT exp/iss/aud, rotasi refresh + reuse detect, lockout, `oneshot` 401/403/404, `deny_unknown_fields` |
| SSE | `sse_test` | urutan `stage→token→citations→done`, `done` selalu terkirim (termasuk jalur error), `partial` |
| Error mapping | `error_mapping_test` | setiap `TriageErrorCode` → status §11 |
| Zero-DB | `zero_db_policy` (diperluas) | 0 crate Oracle/SSH, 0 `Command::new` di crate ini |

**Live (gated env, bukan `#[ignore]` — pola Modul #2):**
- `TRIAGE_TEST_DATABASE_URL` → `live/postgres_live_test`: `sqlx::migrate!` dari nol, trigger `UPDATE`/`DELETE` ditolak, 2 append konkuren tetap rantai valid (`pg_advisory_xact_lock`), `ON CONFLICT` gap idempoten, keyset pagination.
- `QDRANT_TEST_URL` + `TRIAGE_MODEL_BASE_URL` → `live/triage_live_test`: sesi `INTERVIEW → ANALYZE → CONFIRM → VERDICT` end-to-end dengan `NoopReranker` dan model lokal `:8000`; `NoSopMatch` mencatat gap; aset `approved` dilayani.
- `wiremock` untuk provider fallback & tool-call rusak (offline).

**Gate akhir:** `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, `cargo llvm-cov --workspace --fail-under-lines 80`, `cargo test zero_db_policy`, `gitleaks detect --source . --redact --no-banner`, `bash ./init.sh`.

**Prasyarat environment live (belum tersedia; disiapkan di Task 1):** VM belum punya role DB untuk pengujian (`psql: FATAL: role "agentuser" does not exist`) → perlu `CREATE ROLE triage_test LOGIN PASSWORD ...` + `CREATE DATABASE triage_test OWNER triage_test` lalu set `TRIAGE_TEST_DATABASE_URL`.

---

## 14. Open Decisions (wajib diputuskan AGY/Owner)

| ID | Keputusan | Default usulan | Dampak bila salah |
| :--- | :--- | :--- | :--- |
| **D1** | Versi `rmcp`: ADR-003 mengunci **1.4.0**, crates.io terkini **3.12.0** | Pakai **1.4.0** sesuai ADR (tidak mengubah ADR); jika tidak memadai → ajukan amandemen ADR, bukan ubah diam-diam | API MCP berbeda antar mayor → rework Task 7 |
| **D2** | `sqlx`: makro compile-time vs query runtime | **Runtime query** agar `cargo test` tetap offline-deterministik | Makro menuntut koneksi DB/.sqlx saat kompilasi |
| **D3** | Lingkup registrasi: Modul #3 menerima `IngestResult` JSON, bukan file mentah | Terima `IngestResult`; parsing tetap CLI Modul #1 | Bila Owner ingin upload file di API → menyatukan Modul #1 ke dalam proses API |
| **D4** | PostgreSQL produksi 16 vs VM dev 18.6 | Migrasi kompatibel **16**, diuji di 18.6 | Fitur 17+/18 memecahkan produksi |
| **D5** | Penyajian statik `web/` oleh Axum | Flag `portal_static_dir` default `None` (diisi Modul #4) | Bila mati permanen, Modul #4 butuh reverse proxy |
| **D6** | Token budget sesi & `context_window_tokens` | 32_768 token/sesi, window 8_192 | Terlalu kecil = sesi terpotong; terlalu besar = OOM model lokal |
| **D7** | `init.sh` gagal karena `gitleaks` tak ada di `PATH` non-login (pre-existing) | Perbaiki di Task 1 (`export PATH="$HOME/.local/bin:$PATH"` di `init.sh`) — **di luar 3 dokumen ini**, menunggu persetujuan | Gate `init.sh` merah meski kode sehat |
| **D8** | MinIO/`s3://` aset di V1 | **Defer**; V1 hanya `local://` | Perlu adapter S3 + kredensial |
| **D9** | Jev (`E1`) diaktifkan? | Default `E1_ENABLED=false` (air-gapped), hanya slot-state ter-redaksi | Melanggar `E1` bila payload mentah terkirim |
| **D10** | Basis branch fitur: `feat/sop-memory-rag` (`81a9d48`, sudah memuat F2) vs `main` (`d99f40d`, **tanpa** `crates/sop-memory-rag`) | Base = `feat/sop-memory-rag` karena Modul #3 wajib kompilasi bersama crate Modul #2 (`sop-memory-rag` tidak ada di `main`) | Bila AGY memaksa base `main`, `crates/sop-memory-rag` & `sop-core` harus dimerge lebih dulu, jika tidak workspace gagal kompilasi |

---

## 15. Success Criteria & Boundaries

1. **Zero-Premature-Verdict = 100%:** tidak ada jalur kode menuju `VERDICT` tanpa `ConfirmedAnalysis` bersitasi.
2. **Zero Direct DB / Zero Prod Execution:** `zero_db_policy` PASS dengan cakupan crate ini; 0 `Command::new`; 0 crate Oracle/SSH.
3. **Audit tak dapat dimutasi:** `UPDATE`/`DELETE` `audit_log` ditolak trigger (live); rantai `prev_hash` terverifikasi 100%.
4. **Asset Review Gate = 0 kebocoran:** 0 aset `pending_review`/`rejected` terlayani; traversal & tipe non-whitelist ditolak.
5. **Hardening terukur:** setiap stop condition §6.2 punya test yang gagal bila dimatikan.
6. **Secret hygiene:** 0 kredensial pada respons, error, log, audit, atribut OTel, payload Jev.
7. **Kualitas:** `fmt`/`clippy -D warnings`/`test --workspace`/`llvm-cov ≥ 80%`/`gitleaks`/`init.sh` PASS; 0 `unsafe`/`#[allow]`/`#[ignore]`.

**Always:** scrub sebelum LLM/audit/trace; stage hanya berubah di server; setiap tool call menghasilkan receipt; `404` untuk objek tak berhak; konstruktor fallible + validasi config; ACL Modul #2 lewat `caller_role` JWT.
**Ask first:** dependensi di luar §2; mengubah ambang hardening default; mengaktifkan Jev/`E1`; mengaktifkan MinIO; mengubah skema tabel setelah Task 3.
**Never:** koneksi Oracle 12c / SSH Siebel 16; mengeksekusi `sqlplus`/`ssh`; menyimpan token/kredensial di audit/log; `.unwrap()` pada input; menurunkan `CONSTRAINTS.md`; mengubah `C:/Users/Administrator/web`.

---

## 16. Out of Scope (Deferred)

- Graphiti bi-temporal memory, Promptfoo eval loop, Session-Branch PR playbook (Fase 2).
- Kestra/Temporal automation terjadwal (Fase 3).
- MinIO/`s3://` penyajian aset; multi-replica (`pg_advisory_xact_lock` per `doc_id` untuk upsert disiapkan, penjadwalan replika belum).
- UI/Portal (Modul #4) dan aksesibilitas WCAG.
- Kalibrasi akhir prompt & Golden Benchmark 80–100 kasus NCX (menunggu korpus nyata ter-anonymize dari Owner).
