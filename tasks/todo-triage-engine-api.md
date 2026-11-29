# Task Checklist — Module 3 (`crates/triage-engine` — Rust 2021)

Source spec: [spec/SPEC-triage-engine-api.md](../spec/SPEC-triage-engine-api.md)  
Source plan: [tasks/plan-triage-engine-api.md](plan-triage-engine-api.md)  
Status: **belum dieksekusi** — menunggu audit AGY atas Spec + Plan (gate harness: tidak ada kode Rust sebelum Plan & Tasks disetujui).

## Phase 1: Fondasi, Auth & Lapisan Data (Tasks 1–3)

- [ ] **Task 1: Workspace Member, Config/Error/DTO, Migrasi `0001` & `zero_db_policy`** *(Size: S — 5 files)*
  - Acceptance: `crates/triage-engine` terdaftar di workspace dengan dependensi §2 spec (`axum 0.8.9`, `sqlx 0.9.1`, `jsonwebtoken 12.0.0`, `argon2 0.6.0`, `rig-core 0.47.1`, `rmcp` sesuai D1, `opentelemetry-otlp 0.33.1`); `TriageConfig::validate()` menolak JWT secret < 32 B, `sample_ratio` NaN/out-of-range, `compaction_ratio` di luar `0.5..=0.9`, `max_steps_per_turn` di luar `1..=8`; setiap `TriageErrorCode` terpetakan ke satu status HTTP; `zero_db_policy` memindai crate baru dan tetap PASS.
  - Verify: `cargo test -p triage-engine --test config_test --test error_mapping_test && cargo test zero_db_policy && cargo fmt --all -- --check && cargo clippy --workspace --all-targets -- -D warnings`
  - Dependencies: —

- [ ] **Task 2: Auth, RBAC, Rate Limit & Route Guard** *(Size: M — 6 files)*
  - Acceptance: `argon2id` (`m=19_456`, `t=2`, `p=1`) hash+verify; JWT HS256 TTL 900 s dengan `iss`/`aud` terverifikasi; refresh rotasi + deteksi penggunaan-ulang (cabut `family_id`); lockout 5 gagal/15 menit; rate limit 30 req/menit per user dan 10/menit login; `AuthUser`/`RequireAdmin` menolak tanpa bearer/role salah.
  - Verify: `cargo test -p triage-engine --test auth_test --test rbac_test && cargo fmt --all -- --check && cargo clippy --workspace --all-targets -- -D warnings`
  - Dependencies: Task 1

- [ ] **Task 3: DB Layer, Repositories, Migrasi `0002–0004` & `AuditChain`** *(Size: L — 9 files)*
  - Acceptance: migrasi 0001–0004 idempoten; `audit_log` append-only (trigger menolak `UPDATE`/`DELETE`) dengan rantai `prev_hash`/`record_hash` terverifikasi; `pg_advisory_xact_lock` membuat 2 append konkuren tetap valid; `sop_gaps` `ON CONFLICT` menaikkan `occurrence_count`; keyset pagination stabil; repository memakai query runtime (D2).
  - Verify: `cargo test -p triage-engine` + `TRIAGE_TEST_DATABASE_URL=postgres://triage_test@127.0.0.1/triage_test cargo test -p triage-engine --test postgres_live_test` + fmt/clippy
  - Dependencies: Tasks 1–2

### Checkpoint 1 (setelah Tasks 1–3)
- [ ] Crate kompilasi bersih di `lightvela-vm`, `zero_db_policy` PASS, migrasi & trigger audit terbukti di PostgreSQL nyata, 0 fmt/clippy warning, coverage crate ≥ 80%.

## Phase 2: State Machine, Retrieval & Aset (Tasks 4–6)

- [ ] **Task 4: State Machine, Slots, Heuristic Router & Fast Path** *(Size: M — 5 files)*
  - Acceptance: `(stage, signal)` total & eksklusif; `VERDICT` mustahil tanpa `ConfirmedAnalysis` bersitasi; `NoSopMatch` → `VERDICT { verdict_kind: NoSopMatch, 0 langkah }`; `fast_path` hanya `turn_index == 0` dan tidak melewati `ANALYZE`/`CONFIRM`; `max_interview_turns = 4`; `max_stage_hops = 3`; injeksi & permintaan DB tidak mengubah stage.
  - Verify: `cargo test -p triage-engine --test state_machine_test --test slots_test --test router_test && cargo clippy --workspace --all-targets -- -D warnings`
  - Dependencies: Tasks 1–3

- [ ] **Task 5: Retrieval Adaptor, Citations, SOP-Gap, Registry & Listing** *(Size: M — 6 files)*
  - Acceptance: `SearchRequest.caller_role` dari JWT; `include_inactive` hanya `admin_sop`; `matched` ⇒ `citations ≥ 1`; `NoSopMatch` mencatat gap **sekali** per giliran; `POST /admin/ingest-results` menulis registry+aset+audit lalu `upsert_ingest_result` dengan retry 2× pada `PartialUpsert`; listing keyset + filter segmen/arsip; `consistency` melaporkan drift registry vs vektor.
  - Verify: `cargo test -p triage-engine --test documents_api_test --test gaps_test --test session_api_test && cargo clippy --workspace --all-targets -- -D warnings`
  - Dependencies: Tasks 1–4

- [ ] **Task 6: Asset Review Gate, Admin Review Queue & Endpoint Aset** *(Size: M — 4 files)*
  - Acceptance: `asset_review_gate` PASS untuk matriks §8.2 (pending/rejected/tidak aktif/role salah → 404; approved+aktif+ACL → 200 + `ETag`/`nosniff`/`no-store`); resolusi `local://` wajib di dalam `assets_root` (`..`/nama perangkat Windows ditolak); `s3://` → `ASSET_STORAGE_UNSUPPORTED`; keputusan review idempoten, keputusan berbeda → `REVIEW_CONFLICT`.
  - Verify: `cargo test -p triage-engine --test assets_gate_test && cargo clippy --workspace --all-targets -- -D warnings`
  - Dependencies: Tasks 1–5

## Phase 3: Agent Loop, MCP, Observability & Final Gate (Tasks 7–8)

- [ ] **Task 7: Agent Loop, Parser, Compaction, Receipts, Provider Chain, SSE, MCP & OTel** *(Size: L — 10 files)*
  - Acceptance: Spike S4 (`rmcp`) & S5 (`rig-core`) selesai dan dicatat; parser menerima 4 bentuk tool-call + menolak argumen invalid/`> 8 KB`/kedalaman `> 8` dengan 1× perbaikan; stop conditions (`max_steps`, `wall_clock_ms` 60 s, `no_progress 3×`, token sesi) punya test yang gagal bila dimatikan; kompaksi 75% mempertahankan `slots/stage/citations` dan menyisakan 6–8 giliran verbatim; setiap tool call menulis `TOOL_RECEIPT` ber-`prev_hash`; `wiremock` membuktikan `PROVIDER_FALLBACK`; SSE mengirim `done` tepat sekali; `input_scrub`, `jev_redaction`, `telemetry_redaction` PASS.
  - Verify: `cargo test -p triage-engine --test parser_test --test compaction_test --test receipts_test --test provider_fallback_test --test sse_test --test input_scrub_test --test jev_redaction_test --test telemetry_redaction_test && cargo clippy --workspace --all-targets -- -D warnings`
  - Dependencies: Tasks 1–6

- [ ] **Task 8: Final Gate, Live End-to-End & Fresh-Context Review** *(Size: M — 4 files)*
  - Acceptance: seluruh gate offline + live PASS; sesi nyata `INTERVIEW→ANALYZE→CONFIRM→VERDICT` dengan Qdrant + model lokal; `NoSopMatch` mencatat gap; aset `approved` dilayani; `gitleaks` 0 leaks; `init.sh` PASS; review fresh-context bersih; `feature_list.json`/`progress.md`/`session-handoff.md` diperbarui dengan bukti perintah+keluaran.
  - Verify: `cargo fmt --all -- --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace && cargo llvm-cov --workspace --fail-under-lines 80 && cargo test zero_db_policy && gitleaks detect --source . --redact --no-banner && bash ./init.sh` (+ `TRIAGE_TEST_DATABASE_URL`/`QDRANT_TEST_URL`/`TRIAGE_MODEL_BASE_URL` untuk test live)
  - Dependencies: Tasks 1–7

### Checkpoint 2 (Module 3 Complete Gate)
- [ ] Semua gate PASS, coverage workspace ≥ 80%, 0 fmt/clippy/gitleaks, `zero_db_policy` PASS, tidak ada `unsafe`/`#[allow]`/`#[ignore]`, dokumen state (feature_list, progress, handoff) memuat bukti verifikasi.

## Gate Non-Kode (harus beres sebelum Task 1 dimulai)

- [ ] Spec disetujui AGY (termasuk keputusan D1–D10 di §14 spec).
- [ ] Plan & checklist ini disetujui AGY.
- [ ] Role/DB uji disiapkan di `lightvela-vm` (`CREATE ROLE triage_test` + `CREATE DATABASE triage_test`) dan `TRIAGE_TEST_DATABASE_URL` tersedia.
- [ ] Keputusan D7 (`init.sh` + `PATH` `gitleaks`) diambil, karena gate akhir Task 8 bergantung padanya.
