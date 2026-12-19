# Implementation Plan — Phase 5: Performance Profiling, Engineering Quality & Pre-UAT Consolidation (`plan-F5-performance-engineering.md`)

- **Spec Acuan:** [spec/SPEC-F5-performance-engineering.md](../spec/SPEC-F5-performance-engineering.md)
- **Audit Acuan:** [docs/audit/PHASE-5A-PERFORMANCE-ENGINEERING-AUDIT.md](../docs/audit/PHASE-5A-PERFORMANCE-ENGINEERING-AUDIT.md)
- **Feature ID:** `F5-performance-engineering`
- **Baseline Commit:** `1dcebccf5f0c8c65a9fcf5e7940c1dc8f2822ef7` (`main`, pasca commit & push Phase 4B)
- **Status:** `proposed` (Menunggu Audit A + persetujuan Owner atas Audit + Spec + Plan + Todo pada Gate 0 sebelum memulai TDD `F5.1`)

---

## 1. Peta Tahapan, Prasyarat, & Checklist Wajib Transisi Slice

### 1.1 Urutan Ketergantungan Slice (`F5.1` → `F5.6`)

Eksekusi wajib berurutan ketat sesuai `AGENTS.md` (*Strict Step & Phase Discipline*):

```text
F5.1 (Performance Profiling Instrumentation, Safe SSE Phase Status Across 4 Clients & Benchmark Harness [P2-13 / D1–D3, D9])
  └─▶ F5.2 (Engineering Quality: latest_analysis_message LIMIT 1, Incremental sessions.rs Extraction & Spec Sync [P2-15 / D4])
        └─▶ F5.3 (Fix 13 Pre-Existing test_uat_live_eval.py Failures + N5/H8 Monotonic turn_index Guard [D5] -> pytest 100% PASS)
              └─▶ F5.4 (16-Turn Token Compaction Consistency Probe A->B->A & compaction.rs Hardening [D6])
                    └─▶ F5.5 (Close F4-FINAL-L1..L4 with Regression Tests & Document F4-FINAL-L5 Acceptance [D7])
                          └─▶ F5.6 (Full Gate-S, Fresh-Context Review APPROVED, FINAL-REMEDIATION-REPORT.md & State Close-Out [D8])
```

### 1.2 Prasyarat yang Sudah Terpenuhi di Baseline `1dcebcc`
- **Phase 1A (`F5R1`) & 1B (`F1B`):** LF portability (`.gitattributes`), fail-closed `check_thresholds.mjs`, 3 hash F5, dan Hermes live-PG reliability sudah selesai.
- **Phase 2 (`F2B1`–`F2E`):** 4-tier evidence tracking, shared `select_shared_evidence_slices`, claim-level verifier, section-aware topic isolation, dan SSE `REPLY_SANITIZED`/`partial: true` parity di `evals/`, `web/`, dan `uat-live-eval.py` sudah terpasang (namun 13 tes `test_uat_live_eval.py` tertinggal dari commit `5030023`).
- **Phase 3B (`c6efc0f`):** Reliabilitas agen otonom (`0017_autonomous_reliability.sql`, durable workflow, Kanban lease recovery, transactional outbox) sudah selesai.
- **Phase 4B (`1dcebcc`):** Holdout independen 120 kasus, metrik retrieval granular non-blocking, archive/active-version asset queue + SHA-review race lock, dan rekonsiliasi T10 sudah di-commit & push (dengan 5 LOW non-blocking `F4-FINAL-L1..L5` dan probe 16-turn terbuka eksplisit untuk Phase 5).

### 1.3 Tabel Kepemilikan Slice

| Slice | Temuan & Keputusan | Acceptance Criteria | Lapisan Kode / Artefak | Gate Utama |
| :---: | :--- | :--- | :--- | :--- |
| **`F5.1`** | `P2-13` (`D1`–`D3`, `D9`) | `AC-F5-01`, `AC-F5-02` | `.gitattributes`, `crates/sop-memory-rag/src/{models,embedder,engine}.rs`, `crates/triage-engine/src/{retrieval,telemetry,agent/provider/{mod,local},agent/agent_loop,api/sse,api/handlers/sessions}.rs`, `crates/triage-engine/tests/{streaming_test,sse_test}.rs`, `web/src/lib/api/{types,sse}.ts`, `web/src/features/triage/{useTriageSession.ts,MessageList.tsx,components.test.tsx}`, `evals/providers/sse.mjs`, `evals/load/p2_13_perf_profile.mjs`, `evals/tests/perf_profile.test.mjs`, `infra/scripts/uat-live-eval.py` | `Gate-S` + Web gates (incl. `< 500_000 B` & Playwright triage E2E) + `node evals/load/p2_13_perf_profile.mjs --mock` |
| **`F5.2`** | `P2-15` (`D4`) | `AC-F5-03`, `AC-F5-04` | `crates/triage-engine/src/db/repositories/sessions.rs`, `crates/triage-engine/src/api/handlers/{sessions.rs,sessions_retrieval.rs,sessions_analysis.rs}`, `crates/triage-engine/tests/{repositories_test,postgres_live_test,sse_test}.rs`, `spec/capability-map.md`, `spec/SPEC-workflows-and-kanban.md` | `Gate-S` + live-PG parity `pg_latest_analysis_message_*` + **kriteria struktural A3** (`execute_turn_retrieval` dipakai 4 cabang, `0` duplikasi `retrieval.for_turn(` di `sessions.rs`, helper analisis terekstrak; LOC produksi `3.254` → `3.136` dicatat sebagai bukti saja) |
| **`F5.3`** | 13 Pytest Pre-Existing (`D5`) | `AC-F5-05` | `infra/scripts/uat-live-eval.py` (guard `N5/H8` monotonic `turn_index`), `training/tests/test_uat_live_eval.py` (penyelarasan 13 tes + 4 tes negatif baru) | `Gate-S` + **`py -3 -m pytest training/tests -q` 100% PASS (`0 failed`, `0 skipped`)** |
| **`F5.4`** | Probe 16-Turn Compaction (`D6`) | `AC-F5-06` | `crates/triage-engine/src/agent/compaction.rs`, `crates/triage-engine/tests/compaction_probe_test.rs`, `evals/load/p5_compaction_16turn_probe.mjs`, `evals/tests/compaction_probe.test.mjs` | `Gate-S` + 3 tes Rust probe 16–18 turn `A → B → A` + `node evals/load/p5_compaction_16turn_probe.mjs --mock` |
| **`F5.5`** | `F4-FINAL-L1..L5` (`D7`) | `AC-F5-07` | `evals/scripts/check_thresholds.mjs`, `evals/scripts/lib/granular_metrics.mjs`, `evals/README.md`, `evals/tests/granular_metrics.test.mjs`, `web/e2e/admin.spec.ts`, `web/src/features/admin/AssetsReviewPage.test.tsx`, `crates/triage-engine/src/db/repositories/assets.rs` (komentar/invarian saja jika perlu) | `Gate-S` + Web gates (incl. isolated `admin.spec.ts` E2E & `< 500_000 B`) |
| **`F5.6`** | Consolidated Report & Close-Out (`D8`) | `AC-F5-08` (seluruh `AC-F5-01`–`08`) | `docs/audit/FINAL-REMEDIATION-REPORT.md`, `progress.md`, `feature_list.json`, `session-handoff.md` | Full `Gate-S` + full `pytest training/tests -q` 100% PASS + full Web gates + fresh-context `code-reviewer` **`APPROVED`** |

### 1.4 Checklist Wajib Transisi Slice Bersama (`Gate-S` — Wajib Sebelum Setiap Transisi Slice)

Setiap slice (`F5.1` → `F5.6`) **wajib** lulus seluruh perintah berikut dan **mencatat keluaran aktualnya per slice** (tidak ditunda ke `F5.6`):
1. **LF Verification:** Seluruh berkas teks baru/diubah berakhiran `LF` (`0` `CRLF`).
2. **Rust Formatting & Lint (`lightvela-vm`):** `cargo fmt --all -- --check` (`0` diff) dan `cargo clippy --workspace --all-targets -- -D warnings` (`0` warnings).
3. **Live-PG Preflight & Workspace Tests (`lightvela-vm`):** Verifikasi `TRIAGE_TEST_DATABASE_URL` non-kosong pada isolated PostgreSQL (reset DB gate bila perlu sebelum run bersih), lalu `cargo test --workspace -- --test-threads=1` (`100%` pass, `0` failed, `0` ignored).
4. **5 Focused Security/Policy Guards:** `cargo test -p sop-core secret_scrubber`, `cargo test -p triage-engine input_scrub`, `cargo test -p triage-engine asset_review_gate`, `cargo test --workspace zero_db_policy -- --test-threads=1` (`3/3`), `cargo test -p triage-engine jev_redaction`.
5. **Coverage, Secrets & Harness:** `cargo llvm-cov --workspace --fail-under-lines 80 -- --test-threads=1` (`>= 80%` lines), `gitleaks detect --source . --redact --no-banner` (`0` leaks), dan `100x verify status` (`2/2` holds).
6. **Evals & Training Pytest (`CI=1`):** `CI=1 node --test evals/tests/*.test.mjs`, `node evals/scripts/validate_cases.mjs` (`90` kasus + 3 hash F5 utuh), `node evals/scripts/validate_holdout.mjs` (`120` kasus), `node evals/scripts/check_holdout_isolation.mjs` (`overlap=0`), `node evals/scripts/validate_domain_pack.mjs`, `node evals/scripts/validate_ci.mjs .github/workflows/ci.yml`, `node evals/scripts/seed_fixtures.mjs --check`, `node evals/scripts/run_eval.mjs --mock` (`90/90`), `node evals/scripts/run_eval.mjs --suite holdout --mock` (`120/120`, `release_pass=false`), serta `py -3 -m pytest training/tests -q` (**mulai `F5.3` wajib 100% PASS `0 failed`**; pada `F5.1`–`F5.2` minimal `test_holdout_isolation.py` `2/2` PASS + catat status pre-existing).
7. **Web Gates (Wajib pada `F5.1`, `F5.5`, & `F5.6`):** `pnpm --dir web run typecheck`, `lint`, `test:cov`, `build` (di VM bila Windows esbuild `EPERM`), `check:bundle` (`<= 500_000` byte) + bukti ketat `largest_chunk_bytes < 500_000`, `check:offline`, dan Playwright E2E terisolasi/relevan (desktop + `390px` + `@axe-core/playwright` `0` serious/critical).

---

## 2. Rincian Implementasi Per Slice (`F5.1`–`F5.6`)

Setiap slice (`F5.1`–`F5.5`) **wajib** mengikuti alur TDD ketat: **RED (tulis tes gagal & catat output gagal) → GREEN (implementasi minimal) → REFACTOR & Re-Verify → `Gate-S` + Slice Diff Review & Adversarial Audit**.

### Slice `F5.1` — Performance Profiling Instrumentation, Safe SSE Phase Visibility & Benchmark Harness (`P2-13` / `D1`–`D3`, `D9`)
- **Entry Gate:** Audit A Phase 5A `APPROVED`, Owner menyetujui Gate 0 (`PHASE-5A-PERFORMANCE-ENGINEERING-AUDIT.md`, `SPEC-F5`, `plan-F5`, `todo-F5`), dan baseline `1dcebcc` diverifikasi bersih.
- **Objective:** Menambahkan instrumentasi latensi per fase yang terukur & aman (zero PII, zero DB migration, zero new deps), mengukur `llm_ttft_ms` nyata saat `should_verify == true` lewat buffered internal streaming tanpa membocorkan draft pra-verifikasi, memancarkan event SSE `status` (`Mencari SOP` → `Menyusun jawaban` → `Memverifikasi terhadap SOP`) lintas 4 klien, dan menyediakan skrip benchmark terstruktur cold vs warm cache & concurrency `1/2/4`.
- **Files Expected to Change / Add:**
  - `.gitattributes` *(pastikan aturan LF eksplisit mencakup `evals/load/**`)*
  - `crates/sop-memory-rag/src/models.rs` *(tambah `RetrievalTimings` dengan `#[serde(default)]` & `Default` pada `SearchResponse`)*
  - `crates/sop-memory-rag/src/embedder.rs` *(tambah metode thread-safe `embed_with_cache_info` pada `DenseEmbedder` dengan default impl `cache_hit: None`, di-override oleh `CachedDenseEmbedder` untuk mengembalikan status cache hit/miss per pemanggilan tanpa race)*
  - `crates/sop-memory-rag/src/engine.rs` *(ukur `embed_ms`, `embed_cache_hit`, `qdrant_batch_ms`, `qdrant_legs_count`, `dense_hits`, `bm25_hits`, `strict_hits`, `rrf_admission_ms`, `rerank_ms`, `adjacent_expand_ms`, `total_ms` dan isi `SearchResponse.timings`)*
  - `crates/triage-engine/src/retrieval.rs` *(teruskan `RetrievalTimings` pada `TurnRetrieval`)*
  - `crates/triage-engine/src/agent/provider/{mod.rs,local.rs}` *(tambah `ProviderTimings` opsional & parse `timings` opsional dari `llama-server` pada `ChatResponse` dan `StreamResponse`)*
  - `crates/triage-engine/src/agent/agent_loop.rs` *(teruskan `ProviderTimings` di `LoopOutcome`)*
  - `crates/triage-engine/src/telemetry.rs` *(perluas allowlist numerik eksplisit `ALLOWED_TELEMETRY_NUMERIC_KEYS` + helper `retrieval_span_attributes_with_timings` / `llm_completion_attributes_with_timings` / `turn_perf_attributes` sambil menjaga blokir ketat terhadap key teks mentah/rahasia)*
  - `crates/triage-engine/src/api/sse.rs` *(tambah `TurnPhase`, `StatusEvent`, `SseEvent::Status` dengan nama wire `"status"`)*
  - `crates/triage-engine/src/api/handlers/sessions.rs` *(ukur `queue_wait_ms`, `first_visible_text_ms`, `e2e_ms`; gunakan `BufferingTimingSink` internal saat `should_verify == true` agar `llm_ttft_ms` terukur nyata tanpa mengirim token mentah ke SSE; emit `event: status` pada 3 fase aktual; emit structured `tracing::info!(target: "triage_perf", ...)`)*
  - `web/src/lib/api/{types.ts,sse.ts}` & `web/src/features/triage/{useTriageSession.ts,MessageList.tsx,components.test.tsx}` *(parsing `event: status`, tampilkan label fase aktual di indikator streaming, bersihkan saat `token`/`done`/`finish`)*
  - `evals/providers/sse.mjs` & `infra/scripts/uat-live-eval.py` *(paritas parsing `event: status`)*
  - `evals/load/p2_13_perf_profile.mjs` *(baru — benchmark terstruktur cold vs warm cache & concurrency `1/2/4`, 4 segmen sintetis bebas overlap holdout, mode `--mock` + live, zero PII, penutupan sesi & logout di `finally`)*
  - `crates/sop-memory-rag/src/engine.rs` (unit test) / `crates/triage-engine/tests/{streaming_test.rs,sse_test.rs}` / `evals/tests/perf_profile.test.mjs` *(baru — tes RED→GREEN)*
- **Tests (RED First — Concrete Names, 1:1 dengan `SPEC-F5 §6`):**
  - `hybrid_search_populates_phase_timings_and_embed_cache_hit_flag`
  - `local_client_parses_optional_llama_timings_and_tolerates_absent_timings`
  - `buffered_verified_turn_measures_real_llm_ttft_without_streaming_unverified_tokens`
  - `telemetry_allowlist_permits_numeric_perf_keys_and_blocks_raw_prompt_or_secret_keys`
  - `sse_emits_phase_status_events_in_order_without_exposing_unverified_draft`
  - `sse_skips_llm_phase_status_on_deterministic_interview_and_refusal_turns`
  - `triage_ui_renders_live_sse_phase_labels_and_clears_on_first_token_or_done` *(Vitest)*
  - `sse_parser_tracks_status_phases_and_preserves_sanitized_reply_parity` *(Node test)*
  - `p2_13_perf_profile_mock_reports_cold_warm_c1_c2_c4_percentiles_and_429_counts_zero_pii` *(Node test)*
- **Acceptance:** `AC-F5-01`, `AC-F5-02`.
- **Verification Gates (`F5.1`):** Seluruh **`Gate-S`** (§1.4) + seluruh Web gates (incl. `< 500_000 B` & Playwright triage E2E terisolasi) + `node evals/load/p2_13_perf_profile.mjs --mock` PASS.
- **DoD (`F5.1`):** 9 tes bernama hijau, `Gate-S` + Web gates tercatat per slice, diff review & adversarial audit 0 error.

### Slice `F5.2` — Engineering Quality: `latest_analysis_message` (`LIMIT 1`), Incremental `sessions.rs` Extraction & Spec Sync (`P2-15` / `D4`)
- **Entry Gate:** Slice `F5.1` 100% hijau (`Gate-S` + Web gates tercatat) & lolos stage review gate.
- **Objective:** Mengganti pemindaian penuh `list_messages(session_id, None)` pada `stored_analysis()` dengan query DB `latest_analysis_message(session_id)` (`LIMIT 1`, 0 migrasi) yang 100% paritas (modulo tie-break deterministik `message_id DESC` & pengetatan predikat terdokumentasi di `SPEC-F5 D4`), menyatukan 4 cabang retrieval duplikat dan mengekstrak helper secara inkremental dari `sessions.rs` sesuai **kriteria struktural Owner Audit A3** (satu `execute_turn_retrieval` dipakai keempat cabang, `0` duplikasi `retrieval.for_turn(` di `sessions.rs`, `StoredAnalysis`/`parse_stored_analysis`/`select_turn_evidence` terekstrak; LOC produksi `3.254` → `3.136` = `-3,6%` dicatat sebagai bukti saja), serta memutakhirkan `spec/capability-map.md` dan `spec/SPEC-workflows-and-kanban.md`.
- **Files Expected to Change / Add:**
  - `crates/triage-engine/src/db/repositories/sessions.rs` *(tambah trait method `latest_analysis_message(session_id)` + implementasi SQLx `LIMIT 1` dengan predikat JSONB analisis valid & tie-break `ORDER BY turn_index DESC, created_at DESC, message_id DESC` + implementasi identik di `InMemorySessionRepository`)*
  - `crates/triage-engine/src/api/handlers/sessions.rs` *(ganti `list_messages(..., None)` di `stored_analysis` ke `latest_analysis_message`, panggil helper retrieval & seleksi bukti terpadu; catat baseline vs post-extraction LOC produksi `3.254` → `3.136` sebagai bukti pendukung, bukan gate)*
  - `crates/triage-engine/src/api/handlers/sessions_retrieval.rs` *(baru — `execute_turn_retrieval` tunggal untuk keempat cabang + OTel span `retrieval.hybrid` seragam + `TurnPhase::RetrievingSop` + `RetrievalTimings` + error boundary)*
  - `crates/triage-engine/src/api/handlers/sessions_analysis.rs` *(baru — `StoredAnalysis`, `parse_stored_analysis`, `select_turn_evidence`)*
  - `crates/triage-engine/src/api/handlers/mod.rs` *(daftarkan modul helper internal)*
  - `crates/triage-engine/tests/{repositories_test.rs,postgres_live_test.rs,sse_test.rs}` *(parity tests & unified retrieval path test)*
  - `spec/capability-map.md` *(mutakhirkan status baris `6`, ID `F0`–`F15`, dan tabel fase remediasi `F5R1`/`F1B`/`F2A`/`F2B1`/`F3`/`F4`/`F5`)*
  - `spec/SPEC-workflows-and-kanban.md` *(mutakhirkan header status baris `4` dari `Draft v2` ke status aktual `Implemented` dengan mempertahankan catatan historis `Gate G1`)*
- **Tests (RED First — Concrete Names, 1:1 dengan `SPEC-F5 §6`):**
  - `in_memory_latest_analysis_message_matches_legacy_scan_across_all_edge_cases`
  - `pg_latest_analysis_message_limit_1_matches_legacy_stored_analysis_parity`
  - `all_four_retrieval_paths_use_unified_error_boundary_and_phase_telemetry`
- **Acceptance:** `AC-F5-03`, `AC-F5-04`.
- **Verification Gates (`F5.2`):** Seluruh **`Gate-S`** (§1.4) + catat bukti **kriteria struktural A3** (`execute_turn_retrieval` dipanggil 4 cabang, `0` `retrieval.for_turn(` di `sessions.rs`, helper analisis di `sessions_analysis.rs`) dan catat LOC produksi `sessions.rs` sebelum (`3.254`) vs sesudah (`3.136`, `-118` baris / `-3,6%`) sebagai **evidence saja** (bukan gate persentase).
- **DoD (`F5.2`):** 3 tes bernama + seluruh workspace live-PG hijau, kriteria struktural A3 terverifikasi (LOC tercatat sebagai bukti), spec sinkron, `Gate-S` tercatat, diff review & audit 0 error.

### Slice `F5.3` — Perbaikan 13 Kegagalan Pre-Existing `training/tests/test_uat_live_eval.py` & Guard `N5/H8` (`D5`)
- **Entry Gate:** Slice `F5.2` 100% hijau (`Gate-S` tercatat) & lolos stage review gate.
- **Objective:** Menyelesaikan seluruh 13 kegagalan pre-existing pada `training/tests/test_uat_live_eval.py` tanpa melemahkan satu pun assertion sah di `infra/scripts/uat-live-eval.py`, menambahkan guard monotonisitas `turn_index` (`N5/H8`) di `uat-live-eval.py`, dan mengunci 4 skenario negatif baru agar `py -3 -m pytest training/tests -q` lulus **100% (`0 failed`)**.
- **Files Expected to Change / Add:**
  - `infra/scripts/uat-live-eval.py` *(tambahkan validasi monotonisitas `turn2_sse.turn_index > turn1_sse.turn_index` & `turn1_missing_stage_turn_index` pada `evaluate_confirm_verdict_handover` — menutup `N5/H8` tanpa melemahkan satu pun guard existing)*
  - `training/tests/test_uat_live_eval.py` *(selaraskan 5 unit test Kelompok 1 dengan helper `_sse(..., done={"partial": False})`, selaraskan `test_evaluate_confirm_verdict_handover` Kelompok 2 dengan `done.partial=False` + `turn_index` monoton + `persisted_turn2_reply`/`session_json`, perbarui `_make_mock_transport()` Kelompok 3 agar memancarkan `"partial": False`, `stage.turn_index`, dan `GET /sessions/{id}` `messages[]` sesuai wire contract Rust, serta tambahkan 4 tes negatif baru)*
- **Tests (RED First — Concrete Names, 1:1 dengan `SPEC-F5 §6`):**
  - Seluruh 18 tes existing di `training/tests/test_uat_live_eval.py` (5 existing pass + 13 diperbaiki → 18/18 PASS)
  - 4 tes regresi negatif baru:
    - `test_validate_stream_completeness_rejects_partial_missing_done_and_parse_errors`
    - `test_parse_sse_stream_handles_reply_sanitized_grounding_unverified_and_status_events`
    - `test_confirm_verdict_handover_rejects_db_sse_mismatch_and_non_monotonic_turn_index`
    - `test_run_eval_detects_partial_stream_and_db_sse_divergence`
- **Acceptance:** `AC-F5-05`.
- **Verification Gates (`F5.3`):** Seluruh **`Gate-S`** (§1.4) dengan **`py -3 -m pytest training/tests -q` 100% PASS (`0 failed`, `0 skipped`)** (menjadi blocking gate untuk `F5.3`–`F5.6`!).
- **DoD (`F5.3`):** Full `pytest training/tests -q` 100% PASS, 0 pelemahan di `uat-live-eval.py`, `Gate-S` tercatat, diff review & audit 0 error.

### Slice `F5.4` — 16-Turn Token Compaction Consistency Probe (`compaction.rs`, pola `A → B → A`) & Hardening (`D6`)
- **Entry Gate:** Slice `F5.3` 100% hijau (`Gate-S` + `pytest` 100% PASS tercatat) & lolos stage review gate.
- **Objective:** Menutup 2 risiko deterministik yang ditemukan di `compaction.rs` (`is_active_sop_turn` pada cabang `split > 0` dan ekstraksi isi `<user_message>` + referensi kode error/tabel di `excerpt()`), lalu mengeksekusi probe konsistensi 16–18 turn & `A → B → A` (Tier 1 Rust integration test + Tier 2 reproducible Node harness `--mock`).
- **Files Expected to Change / Add:**
  - `crates/triage-engine/src/agent/compaction.rs` *(lindungi `is_active_sop_turn` pada cabang `split > 0` `317–341` agar turn historis dipangkas sebelum turn SOP aktif; perbaiki `excerpt()` `101–111` agar membuka wrapper `<user_message>` dan melampirkan referensi teknis ter-scrub `[refs: ...]` berbatas ketat `<= 220` char bila kode error/tabel berada setelah karakter ke-160)*
  - `crates/triage-engine/tests/compaction_probe_test.rs` *(baru — 3 probe deterministik: 16-turn single-topic deep compaction, 18-turn `A → B → A` topic switch + zero contamination + fact recovery, dan `split > 0` active SOP frame protection)*
  - `evals/load/p5_compaction_16turn_probe.mjs` *(baru — harness probe reproducible 18-turn `A → B → A` berbasis `evals/providers/sse.mjs`, mendukung `--mock` dan live UAT, zero PII, 6 metrik lulus/gagal objektif)*
  - `evals/tests/compaction_probe.test.mjs` *(baru — uji harness `--mock` incl. fault injection `partial: true` dan kontaminasi sitasi lintas topik)*
- **Tests (RED First — Concrete Names, 1:1 dengan `SPEC-F5 §6`):**
  - `compaction_16_turn_single_topic_preserves_critical_facts_and_active_sop_frame`
  - `compaction_18_turn_a_b_a_topic_switch_zero_cross_contamination_and_fact_recovery`
  - `compaction_split_branch_protects_active_sop_turn_under_hard_window_pressure`
  - `p5_compaction_16turn_probe_mock_verifies_aba_retention_and_rejects_partial_or_contamination` *(Node test)*
- **Acceptance:** `AC-F5-06`.
- **Verification Gates (`F5.4`):** Seluruh **`Gate-S`** (§1.4, incl. `pytest training/tests -q` 100% PASS) + `node evals/load/p5_compaction_16turn_probe.mjs --mock` PASS.
- **DoD (`F5.4`):** 4 tes probe hijau, `Gate-S` tercatat, diff review & audit 0 error.

### Slice `F5.5` — Penutupan & Disposisi 5 Item LOW Phase 4 (`F4-FINAL-L1`–`F4-FINAL-L5`) (`D7`)
- **Entry Gate:** Slice `F5.4` 100% hijau (`Gate-S` tercatat) & lolos stage review gate.
- **Objective:** Memperbaiki `F4-FINAL-L1`–`L4` dengan tes regresi konkret dan mendokumentasikan penerimaan rasional `F4-FINAL-L5` tanpa mengubah satu pun fakta/dokumen laporan historis Phase 4B.
- **Files Expected to Change / Add:**
  - `evals/scripts/check_thresholds.mjs` *(`L1`, baris `596–599`: hapus `|| entry.failures.length` dari kondisi `validationErrors` sambil tetap memeriksa `!Array.isArray(entry.failures)`)*
  - `evals/scripts/lib/granular_metrics.mjs` *(`L2`, baris `29–30`: perlakukan `chunk_id` kosong/whitespace sebagai absent sehingga fallback ke `heading(hit.section_heading)`)*
  - `evals/README.md` *(`L3`, baris `151`: ubah duplikat `### 3.1 Holdout diagnostik F4` menjadi `### 3.2 Holdout diagnostik F4`)*
  - `evals/tests/granular_metrics.test.mjs` *(tambah 3 tes regresi untuk `L1`, `L2`, `L3`)*
  - `web/e2e/admin.spec.ts` *(`L4`, baris `64`: selaraskan assertion banner status dengan payload JSON `reviewResponse.caption_indexed`)*
  - `web/src/features/admin/AssetsReviewPage.test.tsx` *(tambah tes unit dua cabang status `caption_indexed === true` vs `false`)*
  - `crates/triage-engine/src/db/repositories/assets.rs` *(`L5`: opsional hanya komentar invarian eksplisit atau `BEGIN ISOLATION LEVEL READ COMMITTED` konsisten dengan `apply_review:629` — nol perubahan perilaku)*
- **Tests (RED First — Concrete Names, 1:1 dengan `SPEC-F5 §6`):**
  - `holdout_live_assertion_failure_reports_deterministic_failure_without_redundant_metric_validation_error`
  - `dedup_treats_empty_or_whitespace_chunk_id_as_absent_and_falls_back_to_heading`
  - `evals_readme_has_unique_subsection_numbering`
  - `renders_exact_status_notice_for_both_indexed_and_unindexed_approvals` *(Vitest)*
- **Acceptance:** `AC-F5-07`.
- **Verification Gates (`F5.5`):** Seluruh **`Gate-S`** (§1.4, incl. `pytest training/tests -q` 100% PASS) + seluruh Web gates (incl. `< 500_000 B` & isolated `admin.spec.ts` E2E).
- **DoD (`F5.5`):** `L1`–`L4` tertutup dengan tes regresi, `L5` terdokumentasi eksplisit, laporan Phase 4B 0 diff, `Gate-S` + Web gates tercatat, diff review & audit 0 error.

### Slice `F5.6` — Full Verification, Fresh-Context Review, Consolidated `FINAL-REMEDIATION-REPORT.md` & State Close-Out (`D8`)
- **Entry Gate:** Slices `F5.1`–`F5.5` seluruhnya hijau (`Gate-S` tercatat per slice) & lolos stage review gate.
- **Objective:** Menjalankan seluruh gate close-out penuh (`Gate-S`, full `pytest training/tests -q` 100% PASS, seluruh Web gates incl. `< 500_000 B` & Playwright E2E, verifikasi 3 hash F5 & zero Owner mutation), mendelegasikan fresh-context `code-reviewer` hingga verdict **`APPROVED`**, menyusun laporan konsolidasi akhir **`docs/audit/FINAL-REMEDIATION-REPORT.md`** (merangkum Phase 0–5 + checklist kesiapan Live UAT), dan menyinkronkan `progress.md`, `feature_list.json`, `session-handoff.md`.
- **Files Expected to Change / Add:**
  - `docs/audit/FINAL-REMEDIATION-REPORT.md` *(baru — laporan konsolidasi seluruh roadmap audit Phase 0–5 sebelum Live UAT sesuai `SPEC-F5 D8`)*
  - `progress.md`, `feature_list.json`, `session-handoff.md` *(pembaruan state pasca verifikasi penuh; tinggalkan working tree bersih/siap tinjauan Owner tanpa commit/push sebelum persetujuan Owner)*
- **Acceptance:** `AC-F5-08` (dan agregasi `AC-F5-01`–`AC-F5-07`).
- **Exit Gate (`F5.6`):** Seluruh **`Gate-S`** (§1.4) + `py -3 -m pytest training/tests -q` **100% PASS** + seluruh Web gates + 3 hash F5 utuh + `UAT-SIGNOFF-CHECKLIST.md:42–43, 81–87` tetap kosong + fresh-context `code-reviewer` verdict **`APPROVED`** (0 CRITICAL / 0 HIGH terbuka).

---

## 3. Urutan Rollback Terkoordinasi (`D9`)

1. **Urutan Terbalik Ketat:** `F5.6` → `F5.5` → `F5.4` → `F5.3` → `F5.2` → `F5.1`.
2. **Nol Migrasi DB / Nol Aksi Owner:** Tidak ada downgrade skema PostgreSQL dan tidak ada pemulihan keputusan kurasi Owner.
3. **Koordinasi `F5.1` Client/Server:** Revert frontend (`web/src/...`) dan evaluator (`evals/providers/sse.mjs`, `uat-live-eval.py`) secara atomik bersama backend (`api/sse.rs`, `sessions.rs`) agar ekspektasi `event: status` tetap selaras.
4. **Verifikasi Ulang Pasca-Rollback:** Jalankan `cargo test --workspace -- --test-threads=1`, `CI=1 node --test evals/tests/*.test.mjs`, `py -3 -m pytest training/tests -q`, dan `pnpm --dir web run typecheck && pnpm --dir web run test:cov`.
