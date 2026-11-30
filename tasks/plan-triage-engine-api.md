# On-Prem 4-Stage Triage Engine & Non-DB Knowledge Automation (`crates/triage-engine`) — Implementation Plan (100% Pure Rust)

> **For agentic workers:** REQUIRED SUB-SKILL: `incremental-implementation` + `test-driven-development` (RED → GREEN → REFACTOR) + `verification-before-completion`. Setiap task menjalankan `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, dan test terfokus di `lightvela-vm` sebelum lanjut.

- **Module ID:** `triage-engine-api` (`F3-triage-engine-api`)
- **Approved Spec:** [spec/SPEC-triage-engine-api.md](../spec/SPEC-triage-engine-api.md) *(v2 — menutup seluruh temuan audit AGY atas commit 4596713)*
- **Task Checklist:** [tasks/todo-triage-engine-api.md](todo-triage-engine-api.md)
- **Quality Contract:** [CONSTRAINTS.md](../CONSTRAINTS.md)
- **Upstream (DONE):** `crates/sop-core`, `crates/sop-ingestion`, `crates/sop-memory-rag`
- **Branch:** `feat/triage-engine-api` (base `81a9d48` = `feat/sop-memory-rag`; rebase ke `main` setelah AGY merge — spec D10 **DECIDED**)

---

## 1. Goal & Architecture

Bangun `crates/triage-engine` (Rust 2021) di dalam Cargo Workspace yang ada untuk menyediakan:
1. **HTTP API Axum + SSE** dengan 2-tier RBAC (`user_kantor`/`admin_sop`), `argon2id`, JWT 15 menit (klaim `fid`) + refresh berotasi 8 jam, rate limit 30 req/menit, 3 sesi **terbuka**/user, dan endpoint `/close` agar user tidak terkunci.
2. **State machine 4-tahap compile-time + Fast Path**, dengan `ConfirmedAnalysis` berupa **enum bertipe** (`Grounded { citations }` / `NoSopMatch { gap_id }`) sehingga jalur tanpa-SOP sah tanpa melonggarkan aturan sitasi.
3. **Agent-Loop Hardening:** stop caps, kompaksi 75%, *tool error-as-observation*, *tool receipts* ber-`prev_hash`, *provider fallback chain*, *tolerant tool-call parser*, framing input tidak-terpercaya (`<untrusted_log_paste>` / `<sop_chunk>`).
4. **Immutable Audit Log append-only** PostgreSQL: `recorded_at` milidetik dari Rust dipakai untuk hash **dan** insert; `pg_advisory_xact_lock`; trigger anti-mutasi; `verify` dengan anchor `from_seq-1`.
5. **Registrasi dokumen tanpa split-brain:** `IngestRegisterRequest` → kunci per `doc_id` → `upsert_ingest_result` (retry 2× `PartialUpsert`) **sebelum** promosi `active_version` + audit `DOCUMENT_REGISTERED`.
6. **Asset Review Gate + preview admin + `content_sha256`** dan **Document Listing/Similar Docs** untuk Panel Admin.
7. **Non-DB MCP Tools (rmcp 1.4.0)** dengan principal *least-privilege* default `user_kantor`.
8. **Langfuse OTel** (eksporter `reqwest-rustls`, nol OpenSSL) dengan atribut ter-redaksi.
9. **Offline-first & coverage-safe:** 5 trait repository + adapter sqlx tipis + fake in-memory; bin < 25 baris; live test di `tests/*_live_test.rs` (bukan subfolder).

## 2. Dependency Graph

```text
Task 1 (workspace + deps terverifikasi + config/error/DTO + http_client + migrasi 0001 + zero_db_policy)
  ├── Task 2 (auth/RBAC/fid/refresh/lockout/rate limit + auth_test/rbac_test/http_client_test)
  │     └── Task 3 (pool + 5 repository trait & adapter sqlx + fake in-memory + migrasi 0002–0004
  │           │    + AuditChain milidetik + trigger + verify anchor + postgres_live_test)
  │           ├── Task 4 (state machine enum + slots + HeuristicRouter + Fast Path + session_lifecycle)
  │           │     └── Task 5 (retrieval adaptor + filter asset_ids approved + gap RecordedGap
  │           │           │    + registry/ingest-results berurutan + documents listing + similar docs)
  │           │           └── Task 6 (Asset Review Gate + admin preview + review queue + content_sha256)
  │           └── Task 7a (Spike S5 rig-core, parser, compaction, receipts, provider chain, jev/, agent loop)
  │                 └── Task 7b (Spike S4 rmcp 1.4.0, ToolRegistry, principal, 5 tool, triage-mcp)
  │                       └── Task 7c (SSE streaming, handover endpoint, telemetry.rs, triage-api wiring)
  │                             └── Task 8 (final gate: live PG/Qdrant/LLM, llvm-cov, gitleaks, init.sh, review, docs)
```

## 3. Global Constraints & Risk Mitigations

- **Zero `unsafe`, zero `#[allow(warnings)]`, zero `.unwrap()`/`.expect()` pada input runtime, zero `std::env::set_var` di test paralel, zero `#[ignore]`.**
- **Zero Direct DB (ADR-002):** `zero_db_policy` diperluas ke `crates/triage-engine`; advisory `SELECT` hanya teks, eksekusi ditolak (`ZeroDbRefusal`).
- **Offline-first:** PG/Qdrant/model hanya di `tests/postgres_live_test.rs` & `tests/triage_live_test.rs` yang digerbangi env; tanpa env → berhenti awal dengan pesan jelas.
- **Coverage headroom:** baseline workspace **80.17%**. Semua logika diuji lewat fake repository; adapter sqlx, `telemetry.rs`, dan kedua binari dibuat tipis (bin < 25 baris, hanya memanggil `run_api()`/`run_mcp()`).
- **Nol OpenSSL:** `sqlx [runtime-tokio, tls-rustls]`, `jsonwebtoken [rust_crypto]`, `opentelemetry-otlp [reqwest-rustls]`; bukti `cargo tree -i openssl-sys` kosong pada Task 1.
- **Kontrak Modul #2 tidak diubah:** `SopRetriever`/`SopVectorStore` dipakai apa adanya.

## 4. Task Breakdown (TDD Vertical Slices)

### Task 1: Workspace Member, Dependensi Terverifikasi, Config/Error/DTO, HTTP Client & Migrasi `0001` (Size: S — 7 files)
**Files:** `Cargo.toml`; `crates/triage-engine/{Cargo.toml,src/lib.rs,src/config.rs,src/error.rs,src/models.rs,src/http_client.rs,migrations/0001_auth.sql}`; `tests/{config_test.rs,http_client_test.rs,error_mapping_test.rs}`

**Steps (RED → GREEN):**
1. Daftarkan crate + dependensi sesuai spec §2 (`sqlx runtime-tokio + tls-rustls`, `jsonwebtoken rust_crypto`, `opentelemetry-otlp reqwest-rustls`); buktikan `cargo tree -i openssl-sys` kosong.
2. Test gagal: `TriageConfig::validate()` (JWT secret < 32 B, `sample_ratio` NaN/out-of-range, `compaction_ratio` di luar `0.5..=0.9`, `max_steps_per_turn` di luar `1..=8`, `assets_root` non-absolut); `build_outbound_client()` tanpa proxy + tanpa redirect; `TriageErrorCode` SCREAMING_SNAKE_CASE; `IntoResponse` memetakan setiap kode (total `match`); `IngestRegisterRequest` menolak field tak dikenal.
3. Implement; juga perbaiki D7 (`export PATH="$HOME/.local/bin:$PATH"` di `init.sh`).
4. Verify: `cargo test -p triage-engine --test config_test --test http_client_test --test error_mapping_test && cargo test zero_db_policy && cargo fmt --all -- --check && cargo clippy --workspace --all-targets -- -D warnings`.

### Task 2: Auth, RBAC, `fid`, Refresh Rotation, Lockout & Rate Limit (Size: M — 6 files)
**Files:** `src/auth/{password,jwt,refresh,rbac,middleware,ratelimit}.rs`; `tests/{auth_test.rs,rbac_test.rs}`

**Steps (RED → GREEN):**
1. Test gagal: `argon2id` (`m=19_456`, `t=2`, `p=1`, salt `password_hash::rand_core::OsRng`) round-trip + salah password; klaim `fid` ada di access token; `logout` tanpa body mencabut family dari `fid`; rotasi refresh + `REFRESH_REUSE_DETECTED` mencabut satu family; lockout 5×15 menit; rate limit 30/menit & 10/menit login; `?token=` pada rute mana pun → `401 UNAUTHORIZED {reason: TOKEN_IN_QUERY_FORBIDDEN}`; `AuthUser`/`RequireAdmin` via `oneshot`.
2. Implement; semua kegagalan auth diaudit lewat `AuditSink` fake.
3. Verify: `cargo test -p triage-engine --test auth_test --test rbac_test && cargo clippy --workspace --all-targets -- -D warnings`.

### Task 3: Pool, 5 Trait Repository, Mock In-Memory, Migrasi `0002–0004`, `AuditChain` (Size: L — 12 files)
**Files:** `migrations/{0002_triage,0003_sop_registry,0004_audit_chain}.sql`; `src/db/{mod,pool}.rs`; `src/db/repositories/{mod,users,sessions,documents,assets,gaps}.rs`; `src/audit/{mod,chain,events,verify}.rs`; `tests/{audit_chain_test.rs,gaps_test.rs,postgres_live_test.rs}`

**Steps (RED → GREEN):**
1. Test offline: `canonical_json` stabil; `record_hash` vektor tetap dengan `recorded_at` milidetik; `prev_hash` berurutan; `verify(from_seq > 1)` memakai anchor `record_hash` baris `from_seq-1`; mutasi payload terdeteksi; fake repository tidak menyimpan kredensial.
2. Tulis migrasi (termasuk `UNIQUE (session_id, turn_index, role)`, `sop_assets.content_sha256`, partial index sesi terbuka) + trait/adapter sqlx + fake in-memory.
3. Test live (`TRIAGE_TEST_DATABASE_URL`): migrasi dari nol; trigger menolak `UPDATE/DELETE`; 2 append konkuren valid; `ON CONFLICT` gap idempoten; keyset pagination.
4. Verify: `cargo test -p triage-engine` + `TRIAGE_TEST_DATABASE_URL=... cargo test -p triage-engine --test postgres_live_test` + fmt/clippy.

### Checkpoint 1 (setelah Task 1–3)
- Crate compile bersih (nol OpenSSL), `zero_db_policy` PASS, migrasi 0001–0004 idempoten, rantai audit milidetik + trigger + `verify` parsial terbukti di PostgreSQL nyata, coverage offline ≥ 80% terjaga.

### Task 4: State Machine (enum `ConfirmedAnalysis`), Slots, Router, Fast Path & Siklus Sesi (Size: M — 6 files)
**Files:** `src/state/{mod,machine,slots,router}.rs`; `src/api/handlers/sessions.rs` (close); `tests/{state_machine_test.rs,slots_test.rs,router_test.rs,session_lifecycle_test.rs}`

**Steps (RED → GREEN):**
1. Test gagal untuk seluruh `(stage, signal)`: `ANALYZE+Yes` ≠ `VERDICT`; `grounded(vec![])` → `SLOT_INCOMPLETE`; `no_sop_match(RecordedGap)` → payload 0 langkah; `max_interview_turns`/`max_stage_hops`; `POST /close` idempoten (`already_closed`), `SESSION_LIMIT` hanya sesi terbuka, turn pada sesi tertutup → 409.
2. Implement mesin + `HeuristicRouter` deterministik + handler `/close`.
3. Verify: `cargo test -p triage-engine --test state_machine_test --test slots_test --test router_test --test session_lifecycle_test && cargo clippy --workspace --all-targets -- -D warnings`.

### Task 5: Retrieval Adaptor, Filter Aset Approved, Gap, Registrasi Berurutan, Listing & Similar Docs (Size: L — 7 files)
**Files:** `src/retrieval.rs`; `src/api/handlers/admin.rs`; `tests/{documents_api_test.rs,gaps_test.rs,ingest_register_test.rs,similar_docs_test.rs,session_api_test.rs}`

**Steps (RED → GREEN):**
1. Test gagal (`FakeRetriever` + fake repository): `caller_role` dari JWT; `include_inactive` admin-only; `asset_ids` non-approved **tersaring** sebelum `citations`; `NoSopMatch` → `RecordedGap` dicatat sekali; `/admin/ingest-results` mengikuti urutan §8.4 (fake store gagal → registry **tidak** berubah, audit `pending_reconcile`; `PartialUpsert` retry 2× lalu 503; `STALE_VERSION_REJECTED` sebelum store); `content_sha256` dari byte file; `approved` dipertahankan hanya bila `(storage_uri, mime_type, content_sha256)` identik; `similar` memanggil retriever `admin_sop` (title kosong → 400, limit clamp); guard turn paralel → 409.
2. Implement.
3. Verify: `cargo test -p triage-engine --test documents_api_test --test gaps_test --test ingest_register_test --test similar_docs_test --test session_api_test && cargo clippy --workspace --all-targets -- -D warnings`.

### Task 6: Asset Review Gate, Preview Admin & Review Queue (Size: M — 4 files)
**Files:** `src/assets.rs`; `src/api/handlers/{assets,admin}.rs`; `tests/{assets_gate_test.rs,admin_preview_test.rs}`

**Steps (RED → GREEN):**
1. Test wajib `asset_review_gate`: matriks §8.2 (pending/rejected/tidak aktif/role salah → 404; approved+aktif+ACL → 200 + `ETag = content_sha256`/`nosniff`/`no-store`); `local://` di dalam `assets_root`; traversal & nama perangkat Windows ditolak; `s3://` → `ASSET_STORAGE_UNSUPPORTED`; mime di luar whitelist ditolak. Test `admin_preview`: admin melihat pending/rejected + audit `ADMIN_ASSET_PREVIEWED`; `user_kantor` → 403.
2. Implement.
3. Verify: `cargo test -p triage-engine --test assets_gate_test --test admin_preview_test && cargo clippy --workspace --all-targets -- -D warnings`.

### Task 7a: Spike S5 + Tool-Call Parser, Compaction, Receipts, Provider Chain, `src/jev/`, Agent Loop (Size: L — 9 files)
**Files:** `src/agent/{mod,agent_loop,compaction,parser,receipts,provider/{mod,rig_adapter,local,jev}}.rs`; `src/jev/{mod,client,payload}.rs`; `tests/{parser_test,compaction_test,receipts_test,provider_fallback_test,input_scrub_test,jev_redaction_test}.rs`

**Spike S5 (2026-11-30, `lightvela-vm`):**
- `cargo info rig-core@0.47.1` → crate tersedia, `rust-version = 1.97.1`, fitur default `derive + rustls`.
- Dipakai `default-features = false` (tanpa `reqwest`): `Cargo.lock` menambah `rig-core 0.47.1`, `rig-http 0.47.1`, `schemars 1.2.3`; `rig-reqwest`/`reqwest 0.13` **tidak** ikut.
- `schemars 1.2.3` hidup berdampingan dengan `schemars 0.8.22` (dua major; tidak ada tipe schema yang menyeberang, jadi tidak ada konflik).
- **Temuan transport:** fitur `reqwest` rig memakai `rig-reqwest 0.47.1` → `reqwest 0.13` + `ReqwestClient::from(reqwest::Client)`, sedangkan klien keluar engine adalah `reqwest 0.12` dari `build_outbound_client()` (`.no_proxy()`, `redirect::Policy::none()`). Memakai transport rig akan melewati invariant §2.2, jadi adaptor minimal memakai kontrak request rig (`CompletionRequest`/`Message` + `validate_message_content`) lalu mengirim lewat transport OpenAI-compatible yang hardened.
- `cargo check -p triage-engine --all-targets` PASS. `cargo tree -i openssl-sys` → `error: package ID specification openssl-sys did not match any packages` (pohon kosong, tidak ada OpenSSL).

**Steps (RED → GREEN):**
1. **Spike S5** (`rig-core 0.47.1` ↔ `mistral.rs` `:8000`, tool-call round-trip) — hasil di atas; round-trip model live tetap ditunda ke Task 8 (tidak ada server model di VM saat task ini).
   - *Deviasi tercatat:* `tests/agent_loop_test.rs` ditambahkan di luar daftar 6 test untuk membuktikan stop conditions §6.2 (`max_steps`, `no_progress`, token sesi, wall clock) dan tool error-as-observation.
2. Test gagal: 4 bentuk tool-call + argumen invalid + `> 8 KB` + kedalaman `> 8` + perbaikan 1×; stop conditions (`max_steps`, `no_progress 3×`, token sesi) yang gagal bila dimatikan; kompaksi mempertahankan `slots/stage/citations` dan 6–8 giliran verbatim; receipt `prev_hash`/`args_sha256` deterministik; `wiremock` → `PROVIDER_FALLBACK`; framing `<untrusted_log_paste>`/`<sop_chunk>` disisipkan; `input_scrub` + `jev_redaction` PASS.
3. Implement; Jev client **hanya** di `src/jev/**` (re-export tipis via `agent::provider::jev`) agar sesuai `CONSTRAINTS.md` Exception `E1`.
4. Verify: `cargo test -p triage-engine --test parser_test --test compaction_test --test receipts_test --test provider_fallback_test --test input_scrub_test --test jev_redaction_test && cargo clippy --workspace --all-targets -- -D warnings`.

### Task 7b: Spike S4 + ToolRegistry, 5 MCP Tool, Principal & `triage-mcp` (Size: M — 6 files)
**Files:** `src/mcp/{mod,registry,principal,tools/{search,gap,handover,documents,assets}}.rs`; `src/bin/triage-mcp.rs` (< 25 baris); `tests/mcp_principal_test.rs`

**Steps (RED → GREEN):**
1. **Spike S4** (`rmcp 1.4.0`: macro/trait, schema tool, stdio tanpa socket) — catat hasilnya; bila 1.4.0 tidak memadai, hentikan dan ajukan amandemen ADR.
   **Hasil Spike S4 (2026-11-30, `lightvela-vm`):**
   - `rmcp = "=1.4.0"` (pin exact; resolver sempat memilih 1.8.0 sebelum dipin) dengan `default-features = false, features = ["server", "transport-io"]` → `cargo check` **PASS**.
   - Tidak ada fitur HTTP/reqwest yang diaktifkan; `cargo tree -i openssl-sys` → `did not match any packages` (pohon kosong).
   - API terverifikasi: `ServerHandler` (`get_info`/`list_tools`/`call_tool`), `CallToolResult` non-exhaustive lewat `success`/`error`, `ListToolsResult { tools, ..Default::default() }`, `ServerCapabilities::builder().enable_tools()`, dan `transport::stdio()`. Stdio saja, tanpa socket/process.
   - *Deviasi tercatat:* principal berada di `src/mcp/mod.rs` (bukan `principal.rs`), test bernama `tests/mcp_tools_test.rs` sesuai inbox, dan `run_mcp()` memakai `StaticRetriever` offline sampai wiring Qdrant di Task 7c/8.
2. Test gagal: principal default `user_kantor` (tidak pernah `admin_sop` default); `document_list` → `FORBIDDEN` untuk `user_kantor`; `handover_note_generate` sesi orang lain → `FORBIDDEN`; tool di luar whitelist → `TOOL_NOT_ALLOWED`; respons > batas → `truncated`; setiap panggilan menulis `TOOL_RECEIPT`.
3. Implement + `run_mcp()` untuk binari tipis.
4. Verify: `cargo test -p triage-engine --test mcp_principal_test && cargo clippy --workspace --all-targets -- -D warnings`.

### Task 7c: SSE Streaming, Handover Endpoint, Telemetry & Wiring `triage-api` (Size: M — 6 files)
**Files:** `src/api/{router,sse,guard}.rs`; `src/api/handlers/{sessions,health}.rs`; `src/telemetry.rs`; `src/bin/triage-api.rs` (< 25 baris); `tests/{sse_test.rs,telemetry_redaction_test.rs}`

**Steps (RED → GREEN):**
1. Test gagal: urutan event `stage→token→citations→done`; `done` tepat sekali termasuk jalur error; timeout SSE → `event: error` + `done {partial:true}` (sedangkan `?stream=false` → 504); `POST /handover` hanya di `VERDICT` (selain itu 409) dan memuat sitasi approved; `telemetry_redaction` (tanpa token/URL/kredensial, `statement_name` saja).
2. Implement + `run_api()`.
   **Delivered (2026-11-30):** `src/api/sse.rs` (encoder stage/token/slots/citations/notice/tool/error/done), `src/api/router.rs` (seluruh rute + `DefaultBodyLimit` 1 MiB + middleware `x-request-id`), `src/api/handlers/{auth,sessions,health}.rs`, `src/api/{models,state}.rs` (DTO, auth service opsional, in-flight guard, timeout), `src/telemetry.rs` (OTLP `reqwest-rustls`, redaksi atribut 2 KiB, `statement_name` saja), `src/api/mod.rs` (`run_api` + wiring Qdrant/BGE via env), `src/bin/triage-api.rs` (8 baris), `tests/{sse_test,telemetry_redaction_test}.rs`.
   - *Deviasi tercatat:* static portal `/app` belum dipasang (D5: defer ke Module #4); `GET /sessions/{id}` kini menyajikan riwayat via `SessionRepository::list_messages`; giliran memakai state machine dan opsional `TriageModelClient` (deterministik saat model tidak di-wire); `run_api`/`run_mcp` memakai `StaticRetriever` hanya bila trio env Qdrant/BGE kosong, dan **fail closed** `CONFIG_INVALID` bila parsial.
   **Audit fixes AGY (2026-11-30, 1 Critical + 8 Important):** `run_api` membangun satu `QdrantGrpcTransport` + `LocalBgem3Embedder` dan memakainya untuk `HybridRetriever` **dan** `QdrantSopStore`; guard turn memakai `std::sync::Mutex`; `x-request-id` divalidasi allowlist lalu dipropagasikan ke `done`/`error`/audit; `log_paste` di-scrub, disimpan, menandai `has_log_paste`, dan mengaudit `INPUT_SCRUBBED`; 5 endpoint (`/auth/me`, `GET/PATCH /admin/gaps`, `GET /admin/audit`, `/admin/audit/verify`) ditambahkan; OTLP memakai klien hardened `build_outbound_client` + sampler + marker `log_paste/prompt/chat` + `trace_id`; audit `SESSION_CREATED/HANDOVER_GENERATED/VERDICT_ISSUED/AUTHZ_DENIED` dan Confirm/handover membaca analisis tersimpan (tanpa double-count `sop_gaps`); `list_messages(after_turn)` pada SQLx + in-memory; `TriageModelClient` opsional di `ApiState`/`run_api`; `SIGTERM` di Unix.
3. Verify: `cargo test -p triage-engine --test sse_test --test telemetry_redaction_test && cargo clippy --workspace --all-targets -- -D warnings`.

### Task 8: Final Gate, Live End-to-End & Fresh-Context Review (Size: M — 4 files)
**Files:** `tests/{postgres_live_test.rs,triage_live_test.rs}`, `progress.md`, `feature_list.json`, `session-handoff.md`

**Steps:**
1. Offline penuh: `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, `cargo llvm-cov --workspace --fail-under-lines 80`, `cargo test zero_db_policy`.
2. Live: `TRIAGE_TEST_DATABASE_URL` + `QDRANT_TEST_URL` + `TRIAGE_MODEL_BASE_URL` → sesi `INTERVIEW→ANALYZE→CONFIRM→VERDICT` nyata, `NoSopMatch` mencatat gap, aset approved dilayani, preview admin bekerja.
3. `gitleaks detect --source . --redact --no-banner` + `bash ./init.sh` (D7 sudah diperbaiki pada Task 1).
4. Fresh-context adversarial review (subagent `code-reviewer`); perbaiki Critical/Important via TDD; re-verify.
5. Update `feature_list.json`/`progress.md`/`session-handoff.md` dengan bukti perintah + keluaran.

### Checkpoint 2 (Module 3 Complete Gate)
- Semua gate PASS, coverage workspace ≥ 80%, 0 fmt/clippy/gitleaks, `zero_db_policy` PASS, review fresh-context bersih, dokumen state diperbarui.

## 5. Estimasi Ukuran & Risiko

| Task | Ukuran | Risiko utama | Mitigasi |
| :--- | :---: | :--- | :--- |
| 1 | S | Fitur crate berubah antar versi | Bukti `cargo tree` + test konfigurasi |
| 2 | M | Parameter `argon2` memperlambat test | Parameter produksi di kode, di-inject untuk test |
| 3 | L | Trigger + advisory lock deadlock | Satu kunci per transaksi; test konkuren wajib |
| 4 | M | Guard state machine bocor | `match` exhaustive; enum `ConfirmedAnalysis` bertipe |
| 5 | L | Split-brain registrasi | Urutan §8.4 diuji dengan fake store yang gagal |
| 6 | M | Path traversal / kebocoran aset | Kanonik + `starts_with` + matriks test |
| 7a | L | API `rig-core` berbeda | Spike S5 + adapter terisolasi |
| 7b | M | API `rmcp 1.4.0` berbeda | Spike S4; stop & ajukan ADR bila gagal |
| 7c | M | SSE bocor resource | `done` dijamin + flush audit |
| 8 | M | Coverage jatuh karena crate baru | Trait repository + fake; bin tipis |
