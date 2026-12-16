# Phase 2 Implementation & Verification Report (`PHASE-2-IMPLEMENTATION-REPORT.md`)

- **Tanggal:** `2026-12-16`
- **Baseline Checkpoint:** `e92a307` (`main`, `origin/main`)
- **Cakupan:** Phase 2A.1 (`CR-P2-01`..`CR-P2-05`) + Phase 2B.1 (*Evidence Identity & Traceability*) + Phase 2B.2 (*Shared Evidence Selection & Context Budget*) + Phase 2B.3 (*Ingestion & Document Parsing Quality*) + Phase 2C (*Retrieval, Expansion & Reranker Calibration*) + Phase 2D (*Claim-Level Grounding Verifier & Fail-Closed Pass 2*) + Phase 2E (*Memory, Topic Switch & Cross-Layer SSE Parity*).
- **Status & Verdict (Current — Round 10 N6 Close-Out):**
  - `VERDICT`: **CONDITIONAL APPROVAL for Phase 2B–2E (owner decision)** — No cycle 4. Round 10 closes `N6` (documentation reconciliation) and records the deferred Phase 2F/3 backlog below.
  - `GIT HAND-OFF STATE (baseline e92a307, uncommitted)`: `59 files changed, 8520 insertions(+), 638 deletions(-)`, **0 commits**.
  - `CLOSED ITEMS`: `H3`, `H4`, `H6` (sequential promotion), `H9` (strict codes/versions), `M1`, `M2` (legacy projection), `M3`, `D6/H5`, `N4/C1` (retained claim >240 chars), `N6` (documentation close-out).
  - `PHASE 2F LIVE ABLATION BENCHMARK (E0..E8)`: **NOT RUN** (menunggu eksekusi lingkungan live Qdrant/LLM & tindak lanjut backlog Phase 2F/3)
  - `LIVE LLM EVALUATION`: **NOT RUN**
  - `PRODUCTION READY`: **NO** (8 butir `P1B-C04` tetap di Phase 3 backlog; Owner T10 sign-off belum dilakukan)
  - `HISTORICAL MILESTONES (superseded, retained for provenance only — NOT current)`: Pre-audit snapshot (`602` passed, `82.90%` lines, `312/312` evals, `328/328` web Vitest `96.64%` lines), intermediate Rounds 2–7 (`617` / `631` / `635` / `81.29%`), and Round 8 baseline (`641` passed, `81.34%` lines).

---

## 1. Ringkasan Implementasi per Sub-Fase

| Sub-Fase | Temuan Ditutup | File Utama yang Diubah | Bukti Perbaikan |
| :--- | :--- | :--- | :--- |
| **Phase 2B.1** | `P1-04` Identity Core | `crates/sop-core/src/{evidence.rs, lib.rs, models.rs}`, `crates/sop-memory-rag/src/{transport.rs, store.rs, models.rs, engine.rs}`, `crates/triage-engine/src/{state/machine.rs, api/sse.rs, retrieval.rs, api/handlers/sessions.rs}` | Model kanonis `UnicodeScalarSpan` (0-based half-open `char`), `EvidenceStage` (6 tahap), `EvidenceRecord`, `TurnEvidenceTrail`, `EvidenceTrailSummary` (zero raw text di log/telemetry), pemisahan `content_sha256` vs `visible_evidence_sha256`, backward-compatible `Option` pada `SopChunk`/`ChunkPayload`/`Citation`/`CitationHit` (`0` SQL migration, `0` re-index wajib). |
| **Phase 2B.2** | `P1-04`, `A1` | `crates/triage-engine/src/agent/{agent_loop.rs, verifier.rs}`, `evals/providers/judge_provider.mjs` | Single shared evidence slice (`select_shared_evidence_slices`) antara generator & verifier (`MAX_VERIFIER_CHUNK_CHARS` diselaraskan ke `1_800`, strict budget `<= 4_500` tanpa overshoot, `has_generator_verifier_parity() == true` pada chunk `1.528c`); `judge_provider.mjs:71` menambahkan `doc_version` pada key dedupe `citationList`. |
| **Phase 2B.3** | `F1-04`, `F1-05` | `crates/sop-ingestion/src/{chunker.rs, parser/docx.rs, parser/xlsx.rs}` | Anti-orphan heading preservation pada blok atomic `<= max_atomic_chars`, perluasan `looks_like_code_or_cli` (`sqlplus`, `tnsping`, `lsnrctl`, `openssl`, `ps -ef`, `grep`, `tail`, `with`, `begin`, `exec`), `source_span` pada `SopChunk`, perbaikan nested table `table_depth` di `docx.rs`, dan perbaikan separator baris pertama non-kosong di `xlsx.rs`. |
| **Phase 2C** | `F2-01`..`F2-05` | `crates/sop-memory-rag/src/{store.rs, engine.rs, tokens.rs, embedder.rs}` | Tambah `chunk_index (Integer)` ke `REQUIRED_PAYLOAD_INDEXES`; aktifkan `normalize_id_stem` & `within_edit_distance_one` + pengecualian token versi `v1`/`v2` di `has_sufficient_bm25_lexical_coverage`; normalisasi `ORA 01017`/`ORA01017` → `ora-01017` & `TNS-*`/`OSB-*`; preservasi `title_and_intent_multiplier` tie-break saat reranker aktif; normalisasi whitespace pada cache key Moka `CachedDenseEmbedder`. |
| **Phase 2D** | `P1-06`, `A2` | `crates/triage-engine/src/agent/{verifier.rs, mod.rs}`, `crates/triage-engine/tests/verifier_test.rs` | Ganti predikat 1-token dengan `verify_claim_grounding` (7 kelompok klaim: negasi, angka, versi dokumen, CLI flags, technical identifiers incl. citation metadata, urutan langkah bernomor, prasyarat wajib) + tolak `evidence_terms.is_empty()` fail-open; perluas `claims_direct_execution` (parafrase ID/EN); Pass 2 fail-closed ke `deterministic_advisory_fallback` (tidak pernah mengembalikan draft ungrounded mentah); naikkan `MAX_VERIFIER_DRAFT_CHARS` ke `6_000`. Teruji **0/7 (0%) false-accept** pada 9 kasus adversarial + **100% pass** pada kontrol positif. |
| **Phase 2E** | `P1-07`, `A3`, `P1-05` (`D1`–`D5`) | `crates/triage-engine/src/api/handlers/sessions.rs`, `web/src/lib/api/sse.ts`, `infra/scripts/uat-live-eval.py` | Deteksi topic shift via `(doc_id, section_heading)` + isolasi `SessionDigest` saat topic shift; pembersihan sitasi lama (`citations = Vec::new()`) saat retrieval follow-up gagal pada `CONFIRM`/`VERDICT`; perbaikan EOF multi-frame flush di `web/src/lib/api/sse.ts`; paritas SSE Python `uat-live-eval.py` (`REPLY_SANITIZED`, `GROUNDING_UNVERIFIED`, `suggestions`, `parse_errors`, `done.partial`/missing `done`, last-write-wins `final_citations`). |

---

## 2. Hasil Verifikasi Terkini — Coordinator-Verified Gate Evidence (Current — Round 10 Close-Out)

- **Verdict:** **CONDITIONAL APPROVAL for Phase 2B–2E (owner decision)** — No cycle 4.
- **Git State at Hand-Off:** `59 files changed, 8520 insertions(+), 638 deletions(-)`, **0 commits** (uncommitted on baseline `e92a307`).

| Gate | Perintah / Lingkup | Hasil Aktual (Exact) | Status |
| :--- | :--- | :--- | :---: |
| **Rust Format** | `cargo fmt --all -- --check` | `exit 0` | **PASS** |
| **Rust Clippy** | `cargo clippy --workspace --all-targets -- -D warnings` | `exit 0` | **PASS** |
| **Rust Workspace Tests** | `cargo test --workspace -- --test-threads=1` | `exit 0` · `69 suites · 646 passed, 0 failed, 0 ignored` | **PASS** |
| **Live PostgreSQL** | isolated `triage_gate` db, migrations by test | `exit 0` · `646 passed, 0 failed` | **PASS** |
| **Zero-DB Policy Guard (`ADR-002`)** | `cargo test zero_db_policy` | `exit 0` · `3/3` | **PASS** |
| **Rust Coverage (`>= 80%`)** | `cargo llvm-cov --workspace --fail-under-lines 80` | `exit 0` · `lines 81.37% (region 79.11, fn 72.07)` | **PASS** |
| **Secrets Scan** | `gitleaks detect --source . --redact --no-banner` | `exit 0` · `no leaks` | **PASS** |
| **100x Verification Ledger** | `100x verify status` | `exit 0` · `both invariants holds` | **PASS** |
| **Evals** | `node judge` · `python test_uat_live_eval` | `node judge 13/13` · `python test_uat_live_eval 10/10` | **PASS** |
| **Web Frontend** | `Vitest` · `tsc --noEmit` · Linux `pnpm build` | `Vitest 18/18` · `tsc --noEmit 0` · `Linux pnpm build exit 0 (4.48s)` | **PASS** |

---

## 3. Closed Items & Deferred Backlog — Phase 2F/3

### Closed Items
`H3`, `H4`, `H6` (sequential promotion), `H9` (strict codes/versions), `M1`, `M2` (legacy projection), `M3`, `D6/H5`, `N4/C1` (retained claim >240 chars), `N6` (documentation close-out).

### Deferred Backlog — Phase 2F/3 (Conditional Approval)

| Item | One-line record |
| :--- | :--- |
| **N1 / H1** | Wrapped execution-claim leak: `"Saya sudah secara manual\n"` + `"melakukan restart server Siebel."` passes; `"Saya sudah membaca panduan restart aplikasi\n"` + `"Server Siebel dikelola oleh operator."` wrongly blocked (adverb discards the subject) |
| **N2 / C2** | Cross-target quantity: evidence `"Atur timeout 10 detik untuk gateway.SQL database memakai timeout 20 detik."` grounds `"Atur timeout gateway 20 detik"`; mixed-case filenames `backup.Sql` / `restore.Sql` / `backup.sql` still mis-resolve |
| **N3 / C2** | `"Timeout gateway=− 1.5 detik"` (separated U+2212) still grounds |
| **N5 / H8** | Replayed or contradictory `turn_index` (VERDICT 0 + CONFIRM 0; VERDICT 1 then CONFIRM 0) still reported as `confirm_verdict_handover_verified` |
| **H2** | Citation rebuilt on confirmation without `visible_evidence_sha256`/truncation metadata (`sessions.rs:520-529,1946-1962`, `api/sse.rs:94-106`) |
| **H7** | Hermes judge evidence: `hermes-eval/src/source/postgres.rs:22,32,357-379` hashes a capped excerpt, logs counts, discards records |
| **H10** | `store.rs:364,696` asset 2,048 limit + empty-assets exception; `admin.rs:462-476,638` skips reindex on unchanged approval after a failed refresh |
| **Version race** | `memory/service.rs:725,916` validates before `memory/repo_postgres.rs:82,165` opens the write transaction |
| **BM25 quantity** | `engine.rs:355-398` accepts 3-of-4 term overlap: `timeout koneksi 30 menit` vs `... 99 menit` (predicate only) |
| **Redesign** | `verify_claim_grounding` needs a span-bound, typed claim representation instead of case-by-case string/clause matching — the recurring N-class leaks are the symptom |

---

## 4. Hasil Verifikasi Historis Pre-Audit (Historical Milestones Only — NOT Current)

> Catatan: Angka historis sebelumnya (`602` / `617` / `631` / `635` / `641` / `81.29%` / `81.34%` / `82.90%`) adalah milestone historis sebelum penutupan Round 10 dan telah digantikan oleh tabel Coordinator-Verified di Bagian 2.

| Gate | Perintah | Hasil Historis (`2026-12-16` Pre-Audit) | Status |
| :--- | :--- | :--- | :---: |
| **Rust Format** | `cargo fmt --all -- --check` | `0` diff | **HISTORICAL** |
| **Rust Clippy** | `cargo clippy --workspace --all-targets -- -D warnings` | `0` warnings, `0` errors | **HISTORICAL** |
| **Rust Workspace + Live Isolated PG** | `cargo test --workspace -- --test-threads=1` (`lightvela-vm`, DB `triage_test_verify`, migrations `0001`–`0016`, `TRIAGE_TEST_DATABASE_URL` aktif) | **`69` suites · `602` passed · `0` failed · `0` ignored** | **HISTORICAL** |
| **Zero-DB Policy Guard (`ADR-002`)** | `cargo test --workspace zero_db_policy -- --test-threads=1` | **`3/3` passed** (`0` banned Oracle/SSH crates) | **HISTORICAL** |
| **Rust Line Coverage (`>= 80%`)** | `cargo llvm-cov --workspace --fail-under-lines 80 -- --test-threads=1` (`lightvela-vm` live PG) | **`82.90%` lines** (`36,833` total / `6,299` missed; `80.24%` regions; `75.30%` functions) | **HISTORICAL** |
| **F5 Evaluation Suite** | `node --test "evals/tests/*.test.mjs"` | **`312/312` passed** (`0` fail, `0` skip) | **HISTORICAL** |
| **Dataset / Domain Pack / CI / Fixtures** | `validate_cases`, `validate_domain_pack`, `validate_ci`, `seed_fixtures --check` | `90` cases (`41/22/18/9`), `4` domain pack, `4` CI jobs, `6/6` fixtures (`6,719 B`) | **HISTORICAL** |
| **Web Frontend (6 Gates)** | `typecheck`, `lint`, `vitest run --coverage --maxWorkers=2 --minWorkers=1`, `build`, `check:bundle`, `check:offline` | `0` TS err, `0` ESLint warn, **`28/28` suites · `328/328` tests · `96.64%` lines**, bundle `389,692 B`, `19` offline files `0` external hosts | **HISTORICAL** |
| **100x Verification Ledger** | `100x verify status` | **`2/2 holds`** (`zero-db-and-ssh-policy` + `sop-doc-id-bounds-and-collision`) | **HISTORICAL** |
| **Secrets Scan** | `gitleaks detect --no-git` pada `crates`, `evals`, `web/src`, `infra/scripts`, `docs/audit`, `spec`, `tasks` | **`0` leaks** | **HISTORICAL** |

---

## 5. Batasan & Pekerjaan Tersisa

- **Phase 2F (Live Controlled Ablations `E0`–`E8`):** Belum dijalankan; siap dieksekusi di `lightvela-vm` bersama tindak lanjut backlog Phase 2F/3 di atas.
- **Phase 3 (HOLD):** Autonomous Agent Reliability (`P1-08`–`P1-10` + 8 butir `P1B-C04` crash-recovery backlog + deferred Phase 2F/3 backlog termasuk redesign `verify_claim_grounding`).
- **Phase 4 & 5 (HOLD):** Dataset & Knowledge Quality (`P1-11`–`P1-12`) dan Performance & Engineering Quality (`P2-13`–`P2-15`).
- **Tidak ada commit, push, merge, atau production deploy yang dilakukan.**
