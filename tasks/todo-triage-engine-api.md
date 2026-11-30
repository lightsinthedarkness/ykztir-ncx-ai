# Task Checklist — Module 3 (`crates/triage-engine` — Rust 2021)

Source spec: [spec/SPEC-triage-engine-api.md](../spec/SPEC-triage-engine-api.md) (v2 — temuan audit AGY ditutup)  
Source plan: [tasks/plan-triage-engine-api.md](plan-triage-engine-api.md)  
Status: **Phase 4 TDD berjalan.** Task 1 lulus audit AGY (`2925cd9`) + perbaikan (`f1c79d7`). Task 2 (Auth/RBAC) selesai, menunggu review; Task 3–8 belum disentuh.

## Phase 1: Fondasi, Auth & Lapisan Data (Tasks 1–3)

- [x] **Task 1: Workspace Member, Dependensi Terverifikasi, Config/Error/DTO, HTTP Client & Migrasi `0001`** *(Size: S — 7 files)*
  - Acceptance: crate terdaftar dengan `sqlx [runtime-tokio, tls-rustls]`, `jsonwebtoken [rust_crypto]`, `argon2` via `password_hash::rand_core::OsRng`, `opentelemetry-otlp [reqwest-rustls]`; `cargo tree -i openssl-sys` kosong; `build_outbound_client()` memakai `.no_proxy()` + `redirect::Policy::none()` (diuji tanpa jaringan); `TriageConfig::validate()` menolak konfigurasi tidak sah; setiap `TriageErrorCode` terpetakan ke satu status HTTP; `IngestRegisterRequest` memakai `deny_unknown_fields`; `init.sh` diperbaiki untuk `PATH=$HOME/.local/bin:$PATH` (D7).
  - Verify: `cargo test -p triage-engine --test config_test --test http_client_test --test error_mapping_test && cargo test zero_db_policy && cargo fmt --all -- --check && cargo clippy --workspace --all-targets -- -D warnings`
  - Dependencies: —

- [x] **Task 2: Auth, RBAC, `fid`, Refresh Rotation, Lockout & Rate Limit** *(Size: M — 6 files)*
  - Acceptance: `argon2id` (`m=19_456`, `t=2`, `p=1`); access token memuat `fid`; logout tanpa body mencabut family via `fid` dan idempoten `204`; rotasi refresh + `REFRESH_REUSE_DETECTED`; lockout 5 gagal/15 menit; rate limit 30/menit & 10/menit login; **`?token=` di query ditolak `401 TOKEN_IN_QUERY_FORBIDDEN`** pada semua rute termasuk SSE & assets; `AuthUser`/`RequireAdmin` menolak tanpa bearer/role salah.
  - Verify: `cargo test -p triage-engine --test auth_test --test rbac_test && cargo fmt --all -- --check && cargo clippy --workspace --all-targets -- -D warnings`
  - Dependencies: Task 1

- [x] **Task 3: Pool, 5 Trait Repository + Fake In-Memory, Migrasi `0002–0004`, `AuditChain`** *(Size: L — 12 files)*
  - **Binding note AGY (2026-11-30):** `0002_triage.sql` memakai **partial unique index** `UNIQUE (session_id, turn_index) WHERE role = 'user'` — bukan `UNIQUE (session_id, turn_index, role)` — agar assistant/tool message pada giliran yang sama tidak bertabrakan; error pelanggaran tetap dipetakan ke `409 STAGE_CONFLICT {details.reason = TURN_IN_FLIGHT}`.
  - Acceptance: `UserRepository`/`SessionRepository`/`DocumentRepository`/`AssetRepository`/`GapRepository` ada dengan adapter sqlx tipis + fake in-memory; migrasi memuat partial unique index `UNIQUE (session_id, turn_index) WHERE role = 'user'` (lihat binding note), `sop_assets.content_sha256`, partial index sesi terbuka; `recorded_at` milidetik dari Rust dipakai untuk hash **dan** `INSERT`; `verify(from_seq > 1)` memakai anchor `record_hash` baris `from_seq-1`; trigger menolak `UPDATE/DELETE`; 2 append konkuren tetap valid.
  - Verify: `cargo test -p triage-engine` + `TRIAGE_TEST_DATABASE_URL=postgres://triage_test@127.0.0.1/triage_test cargo test -p triage-engine --test postgres_live_test` + fmt/clippy
  - **Delivered (2026-11-30):** migrasi `0002_triage.sql` (partial unique index `WHERE role = 'user'`), `0003_sop_registry.sql` (`sop_assets.content_sha256`), `0004_audit_chain.sql` (tanpa `DEFAULT now()`, trigger anti-mutasi, grant defensif); `db/pool.rs`; 5 repository (`users`,`sessions`,`documents`,`assets`,`gaps`) dengan adapter sqlx runtime + fake in-memory; `audit/{chain,events,store_postgres}.rs`; test `audit_chain_test`,`gaps_test`,`repositories_test`,`postgres_live_test`.
  - **Deviasi tercatat (disetujui AGY):** tambahan `audit/store_postgres.rs` & `tests/repositories_test.rs`; audit `request_id` menolak whitespace internal; `Database` memakai `Debug` yang meredaksi pool; test gap memakai hash unik per run agar idempoten.
  - **Verifikasi (2026-11-30):** workspace **187 test PASS**; live PostgreSQL **9/9 PASS** (termasuk rotate refresh token atomik + 2 rotasi konkuren, pagination aset/dokumen, TRUNCATE ditolak trigger) dan idempoten saat dijalankan ulang; `cargo llvm-cov --workspace --fail-under-lines 80` → **80.49% lines**; `gitleaks` 0 leaks; `cargo tree -i openssl-sys` → tidak ada paket; `bash ./init.sh` → `=== Verification Complete ===`.
  - **Audit fixes (2026-11-30, temuan AGY 5 Critical + 8 Important):** `SqlxRefreshTokenRepository` (rotate 1 transaksi + `FOR UPDATE`); pagination aset via `asset_id` (bukan `reviewed_at` yang NULL) dan kursor dari baris terakhir; `PageCursor` mikrodetik; `AuditChain::verify` menolak anchor hilang, memeriksa kontinuitas `seq`, `head_hash=None` saat kosong; payload audit di-scrub `sop_core::scrub_secrets` sebelum hash + `event_type` menolak whitespace/control; advisory lock 2-arg bernamespace (`AUDIT_LOCK_NS=1`, `DOC_LOCK_NS=2`); canonical JSON eksplisit (tahan `preserve_order`); `promote_version` me-recheck versi di dalam lock + un-archive saat re-ingest; `map_db_error` generic (log via `tracing`); migrasi `0005` trigger `BEFORE TRUNCATE`; kursor UUID divalidasi; paritas `Sqlx`/`InMemory` (close/archive tak dikenal → `Ok(false)`, tolak 2 user-row per turn, `strpos` menggantikan `ILIKE`, clamp `failed_login_count`, validasi `doc_id` aset).
  - Dependencies: Tasks 1–2
  - Dependencies: Tasks 1–2

### Checkpoint 1 (setelah Tasks 1–3)
- [x] Compile bersih tanpa OpenSSL (`cargo tree -i openssl-sys` → tidak ada paket), `zero_db_policy` PASS, migrasi idempoten (0001–0004 dari nol di PostgreSQL 18.6), rantai audit milidetik + trigger + `verify` parsial terbukti, `llvm-cov` 80.62% lines.

## Phase 2: State Machine, Retrieval, Registrasi & Aset (Tasks 4–6)

- [x] **Task 4: State Machine (enum `ConfirmedAnalysis`), Slots, Router, Fast Path & Endpoint `/close`** *(Size: M — 6 files)*
  - Acceptance: `ConfirmedAnalysis::Grounded { citations }` (`grounded(vec![])` → `SLOT_INCOMPLETE`) dan `NoSopMatch { gap_id }` hanya dari `RecordedGap`; `ANALYZE + Yes` tidak pernah menghasilkan `VERDICT`; payload `VERDICT` jenis `NoSopMatch` memuat 0 langkah/0 command; `POST /sessions/{id}/close` idempoten + audit `SESSION_CLOSED`; `SESSION_LIMIT` hanya menghitung sesi terbuka; turn pada sesi tertutup → 409; `fast_path` hanya `turn_index == 0`; `max_interview_turns = 4` & `max_stage_hops = 3`.
  - Verify: `cargo test -p triage-engine --test state_machine_test --test slots_test --test router_test --test session_lifecycle_test && cargo clippy --workspace --all-targets -- -D warnings`
  - **Delivered (2026-11-30):** `src/state/{mod,machine,slots,router}.rs` — `ConfirmedAnalysis` enum bertipe (`Grounded` menolak sitasi kosong → `SLOT_INCOMPLETE`; `NoSopMatch` hanya dari `RecordedGap`), `match` eksplisit 24 pasangan `(stage, signal)` tanpa wildcard, `max_interview_turns=4`/`max_stage_hops=3`, fast path hanya `turn_count==0`, `InjectionRefused`/`ZeroDbRefusal` tidak mengubah stage, `HeuristicRouter` deterministik (segmen, environment, `ORA-*`/`SBL-*`, simptom, konfirmasi ID/EN negation-aware, taksonomi advisory-SELECT vs eksekusi), semua teks di-scrub `sop_core::scrub_secrets`.
  - **Minor Task 3 sekaligus:** `asset_id.is_empty()` lebih dulu, clamp `failed_login_count` via `try_from` (`.unwrap_or(0)` baca / `.unwrap_or(i32::MAX)` tulis), komentar kursor `micros|id` & daftar migrasi `0001..0005` disinkronkan, `schemars` fitur `uuid1` untuk `RecordedGap`.
  - **Verifikasi (2026-11-30):** workspace **215 test PASS** (36 blok ok, 0 FAILED); live PostgreSQL **9/9 PASS**; `cargo llvm-cov --workspace --fail-under-lines 80` → **81.10% lines** (state: machine 86.57%, router 97.71%, slots 87.91%); `gitleaks` 0 leaks; `bash ./init.sh` → `=== Verification Complete ===`.
  - Dependencies: Tasks 1–3

- [x] **Task 5: Retrieval, Filter `asset_ids` Approved, Gap, Registrasi Berurutan, Listing & Similar Docs** *(Size: L — 7 files)*
  - **Binding note AGY (2026-11-30):** sebelum Qdrant upsert di `POST /admin/ingest-results`, validasi **keberadaan file aset lokal** (`local://` di dalam `assets_root`) **dan** hitung `content_sha256` lebih dulu; file hilang → `500 INTERNAL` tanpa mempromosikan `active_version`.
  - Acceptance: `citations` hanya memuat `asset_ids` yang `approved` (versi aktif + ACL); `NoSopMatch` mencatat `RecordedGap` sekali per giliran; `/admin/ingest-results` memakai `IngestRegisterRequest` dan urutan §8.4 — **vektor dulu** (retry 2× `PartialUpsert`, gagal → 503 tanpa mengubah registry), kunci `pg_advisory_xact_lock(hashtext(doc_id))`, promosi `active_version` + audit `DOCUMENT_REGISTERED` sesudahnya; `content_sha256` dihitung dari byte file lokal; status `approved` dipertahankan hanya bila `(storage_uri, mime_type, content_sha256)` identik; `/admin/documents/similar` memanggil `find_similar_active_documents` (title kosong → 400); guard turn paralel → `409 TURN_IN_FLIGHT`.
  - Verify: `cargo test -p triage-engine --test documents_api_test --test gaps_test --test ingest_register_test --test similar_docs_test --test session_api_test && cargo clippy --workspace --all-targets -- -D warnings`
  - **Delivered (2026-11-30):** `src/retrieval.rs` (adaptor `SopRetriever` → `Citation` dengan filter aset `approved`, `include_inactive` khusus `admin_sop`, gap sekali per query via `GapRepository`, plus `StaticRetriever` offline) dan `src/api/{mod,state,models}.rs` + `src/api/handlers/admin.rs` (POST ingest-results, GET documents, GET documents/similar, GET consistency, POST archive). Urutan ingest: TX A `verify_version_locked` → validasi file aset lokal + `content_sha256` (traversal/`..`/drive/8 MiB) → `upsert_ingest_result` (retry 2× `PartialUpsert`, `StaleVersionRejected` diteruskan) → TX B `promote_version` + `upsert_many` + audit `DOCUMENT_REGISTERED`.
  - **Deviasi tercatat:** `AuthContext` trait agar `ApiState` (auth + repositori + retriever + vector store) memakai ekstraktor yang sama; file tambahan `src/api/{state,models}.rs` dan `src/api/handlers/mod.rs`; `NoopVectorStore` untuk test yang tidak menyentuh Qdrant; test retriever ada di `session_api_test.rs` (bukan menambah berkas baru), `gaps_test.rs` tetap menguji repo; `sop-memory-rag` kini dependensi crate; `tempfile` jadi dev-dependency.
  - **Verifikasi (2026-11-30):** workspace **237 test PASS** (38 blok ok, 0 FAILED); live PostgreSQL **9/9 PASS**; `llvm-cov` **81.37% lines** (api/handlers/admin 81.85%, retrieval 82.90%, api/state 84.62%); `gitleaks` 0 leaks; `bash ./init.sh` → `=== Verification Complete ===`.
  - Dependencies: Tasks 1–4

- [x] **Task 6: Asset Review Gate, Preview Admin & Review Queue** *(Size: M — 4 files)*
  - Acceptance: `asset_review_gate` PASS (pending/rejected/tidak aktif/role salah → 404; approved+aktif+ACL → 200 + `ETag = content_sha256`, `no-store`, `nosniff`); `GET /admin/assets/{id}/preview` menyajikan pending/rejected **hanya** untuk admin + audit `ADMIN_ASSET_PREVIEWED`; endpoint user tetap approved-only; `local://` di dalam `assets_root`; traversal & `s3://` ditolak; keputusan review idempoten, konflik → `REVIEW_CONFLICT`.
  - Verify: `cargo test -p triage-engine --test assets_gate_test --test admin_preview_test && cargo clippy --workspace --all-targets -- -D warnings`
  - **Delivered (2026-11-30):** `src/assets.rs` (helper `resolve_local_asset_path`/`resolve_within_root`/`read_local_asset` + `AssetGate` trait + `LocalAssetGate`), `src/api/handlers/assets.rs` (`GET /api/v1/assets/{id}`, `GET /api/v1/admin/assets/{id}/preview`), dan di `admin.rs` (`GET /api/v1/admin/assets`, `POST /api/v1/admin/assets/{id}/review`). User path: pending/rejected/archived/versi bukan aktif/role tidak cocok/`s3://`/mime di luar whitelist/traversal/reserved name/symlink → `404 ASSET_NOT_FOUND`; sukses → `200` + `ETag: "<content_sha256>"` + `X-Content-Type-Options: nosniff` + `Cache-Control: private, no-store`. Preview admin → semua status + header `X-Review-Status` + audit `ADMIN_ASSET_PREVIEWED`. Review idempoten (`200`), konflik → `409 REVIEW_CONFLICT`, audit `ASSET_APPROVED`/`ASSET_REJECTED`.
  - **Verifikasi (2026-11-30):** workspace **249 test PASS** (39 blok ok, 0 FAILED); `cargo test -p triage-engine asset_review_gate` → 2 test gate + `asset_review_gate_rules` PASS; live PostgreSQL **9/9 PASS**; `llvm-cov` **81.89% lines**; `gitleaks` 0 leaks; `bash ./init.sh` → `=== Verification Complete ===` (exit 0).
  - Dependencies: Tasks 1–5

## Phase 3: Agent Loop, MCP, Observability & Final Gate (Tasks 7a–8)

- [x] **Task 7a: Spike S5 + Parser, Compaction, Receipts, Provider Chain, `src/jev/`, Agent Loop** *(Size: L — 9 files)*
  - Acceptance: hasil Spike S5 (`rig-core 0.47.1` ↔ model lokal) dicatat di plan; parser menerima 4 bentuk tool-call dan menolak argumen invalid/`> 8 KB`/kedalaman `> 8` dengan 1× perbaikan; stop conditions gagal bila dimatikan (`max_steps`, `no_progress 3×`, token sesi, 60 s); kompaksi 75% menyisakan 6–8 giliran verbatim dan menjaga `slots/stage/citations`; `TOOL_RECEIPT` ber-`prev_hash`; `wiremock` membuktikan `PROVIDER_FALLBACK`; framing `<untrusted_log_paste>`/`<sop_chunk>` disisipkan sebelum LLM; Jev **hanya** di `src/jev/**`; `input_scrub` + `jev_redaction` PASS.
  - Verify: `cargo test -p triage-engine --test parser_test --test compaction_test --test receipts_test --test provider_fallback_test --test input_scrub_test --test jev_redaction_test && cargo clippy --workspace --all-targets -- -D warnings`
  - **Delivered (2026-11-30):** `src/jev/{mod,client,payload}.rs` (payload hanya stage/presence/segment/question sintetis, `.no_proxy()` + `redirect::Policy::none()` lewat `build_outbound_client`, `E1_ENABLED=false` default, hop Jev hanya ditambahkan saat flag true); `src/agent/{mod,parser,compaction,receipts,agent_loop,provider/{mod,rig_adapter,local,jev}}.rs`; `tests/{parser,compaction,receipts,provider_fallback,input_scrub,jev_redaction,agent_loop}_test.rs`.
  - **Deviasi tercatat:** `tests/agent_loop_test.rs` ditambahkan di luar 6 test wajib untuk stop conditions §6.2 dan tool error-as-observation; `rig-core 0.47.1` dipakai `default-features=false` (kontrak request + normalisasi prompt saja) karena transport `rig-reqwest` memakai reqwest 0.13, yang akan melewati `build_outbound_client` (bukti Spike S5 di plan); `AuditEventKind` baru `TOOL_RECEIPT`/`CONTEXT_COMPACTED`/`PROVIDER_FALLBACK`.
  - **Verifikasi (2026-11-30):** workspace **284 test PASS** (0 FAILED; 33 test baru Task 7a); `cargo test -p triage-engine jev_redaction` PASS; `input_scrub` PASS; `cargo test zero_db_policy` PASS; `cargo llvm-cov --workspace --fail-under-lines 80` → **81.40% lines** (live env); `cargo tree -i openssl-sys` → `did not match any packages` (kosong); `gitleaks` 0 leaks (46 commit); `bash ./init.sh` → `=== Verification Complete ===` (exit 0; `CARGO_PROFILE_DEV_DEBUG=0` agar muat di disk 50 GB).
  - Dependencies: Tasks 1–4

- [ ] **Task 7b: Spike S4 + `ToolRegistry`, 5 MCP Tool, Principal & `triage-mcp`** *(Size: M — 6 files)*
  - Acceptance: hasil Spike S4 (`rmcp **1.4.0**`) dicatat; principal default `user_kantor` (naik ke `admin_sop` hanya via env + user valid); `document_list` ditolak untuk `user_kantor`; `handover_note_generate` memeriksa kepemilikan sesi; tool di luar whitelist → `TOOL_NOT_ALLOWED`; respons besar → `truncated`; setiap panggilan menulis receipt; `triage-mcp` < 25 baris dan tidak membuka socket jaringan.
  - Verify: `cargo test -p triage-engine --test mcp_principal_test && cargo clippy --workspace --all-targets -- -D warnings`
  - Dependencies: Task 7a

- [ ] **Task 7c: SSE Streaming, Handover Endpoint, Telemetry & Wiring `triage-api`** *(Size: M — 6 files)*
  - Reminder gate: `cargo tree -i openssl-sys` **wajib kosong** setelah `opentelemetry-otlp [reqwest-rustls]` masuk manifest.
  - Acceptance: urutan event `stage→token→citations→done`; `done` tepat sekali termasuk jalur error; timeout SSE → `event: error` + `done {partial:true}` sedangkan `?stream=false` → `504 TURN_TIMEOUT`; `POST /handover` hanya pada `VERDICT` (selain itu 409) dan memuat sitasi approved; `telemetry_redaction` PASS (tanpa token/URL/kredensial, `db.query` hanya `statement_name`); `triage-api` < 25 baris.
  - Verify: `cargo test -p triage-engine --test sse_test --test telemetry_redaction_test && cargo clippy --workspace --all-targets -- -D warnings`
  - Dependencies: Tasks 7a–7b

- [ ] **Task 8: Final Gate, Live End-to-End & Fresh-Context Review** *(Size: M — 4 files)*
  - Acceptance: seluruh gate offline + live PASS; sesi nyata `INTERVIEW→ANALYZE→CONFIRM→VERDICT` via Qdrant + model lokal; `NoSopMatch` mencatat gap; aset approved dilayani; preview admin bekerja; `gitleaks` 0 leaks; `init.sh` PASS; review fresh-context bersih; `feature_list.json`/`progress.md`/`session-handoff.md` memuat bukti.
  - Verify: `cargo fmt --all -- --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace && cargo llvm-cov --workspace --fail-under-lines 80 && cargo test zero_db_policy && gitleaks detect --source . --redact --no-banner && bash ./init.sh` (+ env `TRIAGE_TEST_DATABASE_URL`/`QDRANT_TEST_URL`/`TRIAGE_MODEL_BASE_URL` untuk test live)
  - Dependencies: Tasks 1–7c

### Checkpoint 2 (Module 3 Complete Gate)
- [ ] Semua gate PASS, coverage workspace ≥ 80%, 0 fmt/clippy/gitleaks, `zero_db_policy` PASS, tidak ada `unsafe`/`#[allow]`/`#[ignore]`, dokumen state memuat bukti verifikasi.

## Gate Non-Kode (sebelum Task 1)

- [x] Spec v2 + Plan v2 + checklist ini **disetujui AGY** (`APPROVED_WITH_MINOR_NOTES`, 2026-11-30) (semua D1–D10 sudah **DECIDED** di spec §14).
- [ ] Role/DB uji disiapkan di `lightvela-vm` (`CREATE ROLE triage_test` + `CREATE DATABASE triage_test OWNER triage_test`) dan `TRIAGE_TEST_DATABASE_URL` tersedia.
- [ ] Rebase ke `main` dijadwalkan **setelah** AGY merge `feat/sop-memory-rag` (D10), sebelum PR Modul #3.
