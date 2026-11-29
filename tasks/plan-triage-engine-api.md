# On-Prem 4-Stage Triage Engine & Non-DB Knowledge Automation (`crates/triage-engine`) — Implementation Plan (100% Pure Rust)

> **For agentic workers:** REQUIRED SUB-SKILL: `incremental-implementation` + `test-driven-development` (RED → GREEN → REFACTOR) + `verification-before-completion`. Setiap task menjalankan `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, dan test terfokus di `lightvela-vm` sebelum lanjut.

- **Module ID:** `triage-engine-api` (`F3-triage-engine-api`)
- **Approved Spec:** [spec/SPEC-triage-engine-api.md](../spec/SPEC-triage-engine-api.md) *(status: Draft Phase 1 — menunggu audit AGY; plan ini tidak dieksekusi sebelum spec disetujui)*
- **Task Checklist:** [tasks/todo-triage-engine-api.md](todo-triage-engine-api.md)
- **Quality Contract:** [CONSTRAINTS.md](../CONSTRAINTS.md)
- **Upstream (DONE):** `crates/sop-core`, `crates/sop-ingestion`, `crates/sop-memory-rag` (contract §5 spec Modul #2)
- **Branch:** `feat/triage-engine-api` (base: `feat/sop-memory-rag` `f7c6e87`/`81a9d48` — `main` belum memuat F2, §14 D10)

---

## 1. Goal & Architecture

Bangun `crates/triage-engine` (Rust 2021) di dalam Cargo Workspace yang sudah ada untuk menyediakan:
1. **HTTP API Axum + SSE** dengan 2-tier RBAC (`user_kantor`/`admin_sop`), `argon2id`, JWT ≤ 15 menit, refresh berotasi ≤ 8 jam, rate limit 30 req/menit, 3 sesi aktif/user.
2. **State machine 4-tahap compile-time + Fast Path** (`INTERVIEW → ANALYZE → CONFIRM → VERDICT`) dengan `ConfirmedAnalysis` sebagai satu-satunya bukti sah menuju `VERDICT` dan `NoSopMatch` yang selalu mencatat *SOP-Gap*.
3. **Agent-Loop Hardening:** `max_steps_per_turn` (6–8), `wall_clock_ms` 60 s, no-progress 3×, kompaksi 75% (6–8 giliran verbatim), tool result ≤ 8 KB, *tool error-as-observation*, *tool receipts* ber-rantai `prev_hash`, *provider fallback chain*, *tolerant tool-call parser*.
4. **Immutable Audit Log append-only** PostgreSQL (rantai hash + `pg_advisory_xact_lock` + trigger anti-mutasi) sebagai satu-satunya jalur audit.
5. **Asset Review Gate + Document Listing** (registry kanonik `sop_documents`/`sop_assets`/`sop_gaps`) dengan 0 kebocoran aset `pending_review`.
6. **Non-DB MCP Tools (rmcp)** — `sop_search`, `sop_gap_record`, `handover_note_generate`, `document_list`, `asset_metadata` — tanpa shell/DB Oracle.
7. **Langfuse OTel** dengan atribut ter-redaksi + `trace_id` yang dapat direkonsiliasi ke audit.
8. **100% offline-testable:** seluruh dependensi eksternal (PG, Qdrant, model, MCP) di balik trait; test offline memakai fake sehingga `cargo test --workspace` tetap deterministik dan `llvm-cov ≥ 80%` terjaga.

## 2. Dependency Graph

```text
Task 1 (workspace + config/error/DTO + migrasi 0001 + zero_db_policy)
  ├── Task 2 (auth/RBAC/rate-limit + route guard + auth_test/rbac_test)
  │     └── Task 3 (pool + repositories + migrasi 0002–0004 + AuditChain + trigger live)
  │           ├── Task 4 (state machine + slots + HeuristicRouter + Fast Path, murni offline)
  │           │     └── Task 5 (retrieval adaptor + citations + gap + registry/documents/ingest-results)
  │           │           ├── Task 6 (Asset Review Gate + admin review + assets_gate_test)
  │           │           └── Task 7 (agent loop + parser + compaction + receipts + provider chain + SSE + MCP + OTel)
  └── Task 8 (final gate: live PG/Qdrant/LLM, llvm-cov, gitleaks, init.sh, fresh-context review, docs sync)
```

## 3. Global Constraints & Risk Mitigations

- **Zero `unsafe`, zero `#[allow(warnings)]`, zero `.unwrap()`/`.expect()` pada input runtime, zero `std::env::set_var` di test paralel, zero `#[ignore]`.**
- **Zero Direct DB (ADR-002):** `zero_db_policy` diperluas ke `crates/triage-engine` (scan `Cargo.toml`, `Cargo.lock`, sumber untuk `Command::new("sqlplus"/"ssh")`).
- **Test offline-first:** PG/Qdrant/model/MCP hanya di test `live/` yang digerbangi env (`TRIAGE_TEST_DATABASE_URL`, `QDRANT_TEST_URL`, `TRIAGE_MODEL_BASE_URL`); tanpa env → test berhenti awal dengan pesan jelas (pola Modul #2, bukan `#[ignore]`).
- **Coverage headroom:** baseline workspace **80.17% lines** — margin tipis. Setiap modul tipis (`db/pool.rs`, `telemetry.rs`, `bin/*.rs`) harus kecil dan dipanggil dari test offline, atau coverage akan jatuh di bawah 80% saat crate ketiga bertambah.
- **VM disk:** `lightvela-vm` ~10 GB bebas; bersihkan `target/llvm-cov-target` di antara run penuh.
- **Kontrak Modul #2 tidak diubah:** `SearchRequest/SearchResponse/MatchStatus`, `SopRetriever`, `SopVectorStore` dipakai apa adanya; `caller_role` diisi dari JWT.
- **Rahasia:** semua teks melewati `sop_core::scrub_secrets` sebelum LLM, audit, trace, dan penyimpanan.

## 4. Task Breakdown (TDD Vertical Slices)

### Task 1: Workspace Member, Config/Error/DTO, Migrasi `0001` & `zero_db_policy` (Size: S — 5 files)
**Files:**
- Edit: `Cargo.toml` (members + `axum`, `tower`, `tower-http`, `sqlx`, `jsonwebtoken`, `argon2`, `rand`, `rig-core`, `rmcp`, `opentelemetry`, `opentelemetry-otlp`, `async-stream`, `tokio-stream`, `futures-util`, `tracing-subscriber`, `hex`; tokio fitur `signal`/`fs`)
- Create: `crates/triage-engine/{Cargo.toml, src/lib.rs, src/config.rs, src/error.rs, src/models.rs, migrations/0001_auth.sql}`
- Create: `crates/triage-engine/tests/{config_test.rs, error_mapping_test.rs}`

**Steps (RED → GREEN):**
1. Scaffold crate + manifest; daftarkan ke workspace.
2. Tulis test gagal: `TriageConfig::validate()` menolak `TRIAGE_JWT_SECRET` < 32 byte, `sample_ratio` NaN/`>1`, `compaction_ratio` di luar `0.5..=0.9`, `max_steps_per_turn` di luar `1..=8`, `assets_root` non-absolut, `otlp_endpoint` non-http(s); `TriageErrorCode` serde/Display SCREAMING_SNAKE_CASE; `IntoResponse` memetakan **setiap** kode ke status §11; `schemars::schema_for!` untuk semua DTO publik.
3. Implement `config.rs` (loader `from_env` **tanpa** `set_var`), `error.rs`, `models.rs` (`#[serde(deny_unknown_fields)]` pada DTO request).
4. Perluas `zero_db_policy` (di `crates/sop-ingestion/tests/models_test.rs` atau test baru) agar memindai `crates/triage-engine`.
5. Verify: `cargo test -p triage-engine --test config_test --test error_mapping_test && cargo test zero_db_policy && cargo fmt --all -- --check && cargo clippy --workspace --all-targets -- -D warnings`.

### Task 2: Auth, RBAC, Rate Limit & Route Guard (Size: M — 6 files)
**Files:** `src/auth/{password,jwt,refresh,rbac,middleware,ratelimit}.rs`, `tests/{auth_test.rs, rbac_test.rs}`

**Steps (RED → GREEN):**
1. Test gagal: `argon2id` hash+verify (round-trip, salah password gagal, parameter `m/t/p` sesuai §7), JWT exp/iss/aud/nbf, token kedaluwarsa ditolak, rotasi refresh mencabut token lama, pemakaian token `revoked` mencabut satu `family_id`, `lockout` setelah 5 gagal (`ACCOUNT_LOCKED`), rate limit 30/menit dan 10/menit login, ekstraktor `AuthUser`/`RequireAdmin` menolak tanpa bearer/role salah (via `tower::ServiceExt::oneshot`).
2. Implement modul auth memakai `argon2`, `jsonwebtoken 12`, `tokio::sync::Mutex` sliding window; semua kegagalan auth diaudit lewat `AuditSink` (fake di test).
3. Verify: `cargo test -p triage-engine --test auth_test --test rbac_test` + fmt/clippy.

### Task 3: DB Layer, Repositories, Migrasi `0002–0004` & `AuditChain` (Size: L — 9 files)
**Files:** `migrations/0002_triage.sql`, `0003_sop_registry.sql`, `0004_audit_chain.sql`; `src/db/{mod,pool,repositories/{users,sessions,documents,assets,gaps}}.rs`; `src/audit/{mod,chain,events}.rs`; `tests/{audit_chain_test.rs, gaps_test.rs}`; `tests/live/postgres_live_test.rs`

**Steps (RED → GREEN):**
1. Test offline: `canonical_json` stabil, `record_hash` cocok dengan vektor tetap, `prev_hash` berurutan, mutasi payload terdeteksi, `InMemoryAudit` tidak menyimpan token/kredensial.
2. Tulis migrasi; repository memakai **query runtime** (D2) dengan `query_as` + tipe domain.
3. Test live (`TRIAGE_TEST_DATABASE_URL`): migrasi dari DB kosong; `UPDATE`/`DELETE` `audit_log` → error trigger; 2 append konkuren (`tokio::join!`) → rantai valid; `ON CONFLICT` gap menaikkan `occurrence_count`; keyset pagination `(updated_at, doc_id)`.
4. Verify: `cargo test -p triage-engine` (offline) + `TRIAGE_TEST_DATABASE_URL=... cargo test -p triage-engine --test postgres_live_test` + fmt/clippy.

### Checkpoint 1 (setelah Task 1–3)
- Crate compile bersih di `lightvela-vm`, `zero_db_policy` PASS, migrasi 0001–0004 idempoten, rantai audit + trigger anti-mutasi terbukti di PostgreSQL nyata, 0 fmt/clippy warning.

### Task 4: State Machine, Slots, Heuristic Router & Fast Path (Size: M — 5 files)
**Files:** `src/state/{mod,machine,slots,router}.rs`, `tests/{state_machine_test.rs, slots_test.rs, router_test.rs}`

**Steps (RED → GREEN):**
1. Test gagal untuk **seluruh** pasangan `(TriageStage, StageSignal)`: `ANALYZE`+`Confirmation::Yes` → tidak menghasilkan `VERDICT`; `CONFIRM`+`Yes` tanpa `ConfirmedAnalysis` → `SLOT_INCOMPLETE`; `NoSopMatch` → `CONFIRM` → `VERDICT { verdict_kind: NoSopMatch, langkah = 0 }`; `max_interview_turns = 4`; `max_stage_hops = 3`; `fast_path` hanya pada `turn_index == 0`; `InjectionRefused`/`ZeroDbRefusal` tidak mengubah stage.
2. Implement mesin + `HeuristicRouter` deterministik (regex/keyword ID/EN; dipakai offline & sebagai fallback terakhir router terstruktur).
3. Verify: `cargo test -p triage-engine --test state_machine_test --test slots_test --test router_test` + fmt/clippy.

### Task 5: Retrieval Adaptor, Citations, SOP-Gap, Document Registry & Listing (Size: M — 6 files)
**Files:** `src/retrieval.rs`, `src/api/handlers/admin.rs`, `src/db/repositories/{documents,gaps}.rs`, `tests/{documents_api_test.rs, gaps_test.rs, session_api_test.rs}`

**Steps (RED → GREEN):**
1. Test gagal dengan `FakeRetriever`: `SearchRequest.caller_role` = role JWT; `include_inactive` hanya admin; `Matched` → `citations.len() ≥ 1`; `NoSopMatch` → gap dicatat **sekali** per giliran; `POST /admin/ingest-results` menulis registry + aset + audit, `STALE_VERSION_REJECTED` diteruskan, `PartialUpsert` di-retry 2×; listing keyset + filter segmen/arsip; `consistency` melaporkan drift.
2. Implement adaptor, handler admin, repository.
3. Verify: `cargo test -p triage-engine --test documents_api_test --test gaps_test --test session_api_test` + fmt/clippy.

### Task 6: Asset Review Gate, Admin Review Queue & Endpoint Aset (Size: M — 4 files)
**Files:** `src/assets.rs`, `src/api/handlers/{assets,admin}.rs`, `tests/assets_gate_test.rs`

**Steps (RED → GREEN):**
1. Test wajib bernama `asset_review_gate`: matriks §8.2 (pending/rejected/tidak-aktif/role salah → 404; approved+aktif+ACL → 200 + `ETag`/`nosniff`/`no-store`); `local://` di dalam `assets_root`; `../` dan nama perangkat Windows ditolak; `s3://` → `ASSET_STORAGE_UNSUPPORTED`; `mime_type` di luar whitelist ditolak; `POST /admin/assets/{id}/review` idempoten untuk keputusan sama, `REVIEW_CONFLICT` untuk keputusan berbeda.
2. Implement `AssetGate` + handler.
3. Verify: `cargo test -p triage-engine --test assets_gate_test` + fmt/clippy.

### Task 7: Agent Loop, Parser, Compaction, Receipts, Provider Chain, SSE, MCP Tools & OTel (Size: L — 10 files)
**Files:** `src/agent/{agent_loop,compaction,parser,receipts,provider/*}.rs`, `src/api/sse.rs`, `src/mcp/{registry,tools/*}.rs`, `src/telemetry.rs`, `src/bin/{triage-api,triage-mcp}.rs`, `tests/{parser_test,compaction_test,receipts_test,provider_fallback_test,sse_test,input_scrub_test,jev_redaction_test,telemetry_redaction_test}.rs`

**Steps (RED → GREEN):**
1. Spike S4 & S5 lebih dulu (rmcp + rig-core) — hasil dicatat di plan saat eksekusi.
2. Test gagal: 4 bentuk tool-call + argumen invalid + `> 8 KB` + kedalaman `> 8` + perbaikan 1×; stop conditions (`max_steps`, `no_progress 3×`, `token budget`); kompaksi mempertahankan `slots/stage/citations`; `ToolObservation` untuk semua error tool; receipt `prev_hash` & `args_sha256` deterministik; `wiremock` provider gagal → fallback + `notice`; SSE urutan `stage→token→citations→done` dan `done` selalu ada; `input_scrub` (chat, paste log, tool message, audit, atribut trace); `jev_redaction` (payload hanya slot-state + fallback lokal); `telemetry_redaction`.
3. Implement; `triage-mcp` hanya mengekspos 5 tool whitelist.
4. Verify: `cargo test -p triage-engine` (seluruh test offline) + fmt/clippy.

### Task 8: Final Gate, Live End-to-End & Fresh-Context Review (Size: M — 4 files)
**Files:** `tests/live/{postgres_live_test.rs, triage_live_test.rs}`, `progress.md`, `feature_list.json`, `session-handoff.md`

**Steps:**
1. Full offline: `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, `cargo llvm-cov --workspace --fail-under-lines 80`, `cargo test zero_db_policy`.
2. Live di `lightvela-vm`: `TRIAGE_TEST_DATABASE_URL` + `QDRANT_TEST_URL` + `TRIAGE_MODEL_BASE_URL` → sesi `INTERVIEW→ANALYZE→CONFIRM→VERDICT` nyata, `NoSopMatch` mencatat gap, aset `approved` dilayani.
3. `gitleaks detect --source . --redact --no-banner` + `bash ./init.sh` (dengan `PATH=$HOME/.local/bin:$PATH`; D7).
4. Fresh-context adversarial review (subagent `code-reviewer`) atas seluruh crate; perbaiki Critical/Important via TDD; re-verify semua gate.
5. Update `feature_list.json` (`F3`), `progress.md`, `session-handoff.md` + handoff Obsidian.

### Checkpoint 2 (Module 3 Complete Gate)
- Seluruh gate offline + live PASS, `llvm-cov ≥ 80%`, 0 fmt/clippy/gitleaks, `zero_db_policy` PASS, review fresh-context bersih, dokumen state diperbarui.

## 5. Estimasi Ukuran & Risiko

| Task | Ukuran | Risiko utama | Mitigasi |
| :--- | :---: | :--- | :--- |
| 1 | S | `sqlx 0.9` menarik banyak dependensi transitif → coverage & build time | `default-features = false` + hanya fitur yang dipakai |
| 2 | M | Parameter `argon2` memperlambat test | Parameter produksi di kode, parameter test diturunkan lewat `Argon2Config` di-inject |
| 3 | L | Trigger + advisory lock bisa deadlock | `pg_advisory_xact_lock` per transaksi, tanpa lock bersarang; test konkuren wajib |
| 4 | M | Guard state machine bocor | `match` exhaustive + test per pasangan + tidak ada default arm |
| 5 | M | Kontrak Modul #2 berubah | Pakai trait yang ada; `PartialUpsert` di-retry, bukan diabaikan |
| 6 | M | Path traversal pada `local://` | Kanonik + `starts_with` + tolak `..`/nama perangkat |
| 7 | L | `rmcp`/`rig-core` API berbeda dari asumsi | Spike S4/S5 sebelum implementasi; adaptor terisolasi |
| 8 | M | Coverage jatuh karena crate baru | Test offline menyeluruh; hindari glue tebal |
