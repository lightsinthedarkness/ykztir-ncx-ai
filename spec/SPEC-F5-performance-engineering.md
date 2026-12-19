# SPEC — Phase 5: Performance Profiling, Engineering Quality & Pre-UAT Consolidation (`SPEC-F5-performance-engineering.md`)

- **Feature ID:** `F5-performance-engineering`
- **Fase:** Phase 5 (Slices `F5.1` → `F5.2` → `F5.3` → `F5.4` → `F5.5` → `F5.6`)
- **Baseline Commit:** `1dcebccf5f0c8c65a9fcf5e7940c1dc8f2822ef7` (`main`, pasca commit & push Phase 4B)
- **Audit Acuan:** [PHASE-5A-PERFORMANCE-ENGINEERING-AUDIT.md](../docs/audit/PHASE-5A-PERFORMANCE-ENGINEERING-AUDIT.md), [AUDIT-RAG-AGENTIK-2026-12-14.md](../docs/audit/AUDIT-RAG-AGENTIK-2026-12-14.md) (`P2-13`, `P2-15`), [CODEX-INDEPENDENT-VALIDATION.md](../docs/audit/CODEX-INDEPENDENT-VALIDATION.md) (`P2-13`, `P2-15`), [REMEDIATION-ROADMAP.md](../docs/audit/REMEDIATION-ROADMAP.md) (Phase 5 & §2), [PHASE-4B-FINAL-ACCEPTANCE.md](../docs/audit/PHASE-4B-FINAL-ACCEPTANCE.md) (§4 `F4-FINAL-L1..L5` & §6)
- **Status:** `proposed` (Gated Spec — menunggu Audit A + persetujuan Owner di Gate 0 sebelum memulai implementasi TDD `F5.1`)
- **Kepatuhan:** `AGENTS.md`, `CONSTRAINTS.md`, `PRD.md`, `ADR-001`–`ADR-003` (Zero Direct DB / Advisory-Only / Zero Prod Execution; 100% Pure Rust Backend, On-Prem/Offline First), **0 migrasi skema PostgreSQL baru**, **0 dependency baru (Cargo/pnpm/Python)**, **0 mutasi pada `CONSTRAINTS.md` / 90 kasus F5 & 3 hash F5 / 120 kasus holdout F4 / laporan Phase 4**, dan **0 keputusan kurasi atau tanda tangan atas nama Owner**.

---

## 1. Masalah & Tujuan

Berdasarkan inspeksi statis independen pada commit `1dcebcc` ([PHASE-5A-PERFORMANCE-ENGINEERING-AUDIT.md](../docs/audit/PHASE-5A-PERFORMANCE-ENGINEERING-AUDIT.md)), terdapat enam celah pra-Live-UAT yang harus ditutup secara terurut sebelum mengonsolidasikan laporan kesiapan Live UAT untuk Owner:

1. **`P2-13` — Minimnya Profiling Per Fase & Visibilitas Progres Streaming:**
   - Saat `should_verify == true` (`sessions.rs:2079–2085, 2139–2143`), `stream_sink` disetel ke `None` sehingga `AgentLoop` memanggil `model.complete()` non-streaming (`agent_loop.rs:1602–1622`) dan `outcome.ttft_ms` **selalu `None`**.
   - `local.rs:110–115, 163–169` belum mem-parse metrik opsional `timings` (`prompt_ms`, `predicted_ms`, `predicted_per_second`, `cache_n`) dari `llama-server`; `engine.rs:683–737, 943–1061` tidak memisahkan `embed_ms`, `qdrant_batch_ms`, `rrf_admission_ms`, `rerank_ms`, `adjacent_expand_ms`, maupun status cache hit `CachedDenseEmbedder` (`embedder.rs:570–654`); `telemetry.rs:67–81, 196–212` akan membuang atribut numerik yang mengandung `"prompt"`/`"token"` kecuali terdaftar di allowlist numerik eksplisit.
   - Portal (`MessageList.tsx:151–160`) tidak menerima event fase aktual (`Mencari SOP` → `Menyusun jawaban` → `Memverifikasi terhadap SOP`) saat menunggu generasi & verifikasi.
2. **`P2-15` — Utang Pemeliharaan Backend & Dokumen Spesifikasi:**
   - `stored_analysis()` (`sessions.rs:482–574`) memuat seluruh riwayat pesan sesi lewat `list_messages(session_id, None)` (`db/repositories/sessions.rs:555–583`, tanpa `LIMIT`).
   - `sessions.rs` telah tumbuh menjadi **`3.479` baris** (`3.254` produksi + `225` tes) dengan **`1.404` baris** dalam `run_turn()` dan **4 cabang duplikat** `retrieval.for_turn()` (2 cabang tanpa OTel span `retrieval.hybrid`).
   - `spec/capability-map.md:6, 23–39` dan `spec/SPEC-workflows-and-kanban.md:4` tertinggal dari status aktual `feature_list.json`.
3. **13 Kegagalan Pre-Existing `training/tests/test_uat_live_eval.py`:**
   - Commit Phase 2 (`5030023`) memperketat `infra/scripts/uat-live-eval.py` (`H8` `validate_stream_completeness` wajib `done.partial === False`, `D6` `verify_db_sse_parity` via `turn_index` + `GET /sessions/{id}` `messages[]`) tanpa menyelaraskan 13 tes pada `test_uat_live_eval.py`. Selain itu ditemukan celah monotonisitas `turn_index` (`N5/H8`) di `uat-live-eval.py:505–524`.
4. **Probe Konsistensi 16-Turn Token Compaction (`compaction.rs`):**
   - Terbuka eksplisit dari Phase 4 (`PHASE-4B-FINAL-ACCEPTANCE.md:98`). Inspeksi kode menemukan 2 risiko deterministik: `excerpt()` (`compaction.rs:101–111`) memotong buta pada `160` karakter (fakta/kode error pasca-160 char hilang), dan branch `split > 0` (`compaction.rs:323–337`) tidak melindungi `is_active_sop_turn` seperti branch `split == 0` (`187–196`).
5. **5 Item LOW Non-Blocking Phase 4 (`F4-FINAL-L1..L5`):**
   - Membutuhkan keputusan eksplisit perbaikan (`L1`–`L4`) atau penerimaan terdokumentasi (`L5`) tanpa mengubah dokumen/fakta historis Phase 4.
6. **Laporan Akhir Konsolidasi Roadmap Audit (`FINAL-REMEDIATION-REPORT.md`):**
   - Membutuhkan satu dokumen konsolidasi menyeluruh lintas Phase 0–5 beserta checklist kesiapan Live UAT sebelum tinjauan Owner.

**Tujuan Phase 5:** Menutup seluruh enam lingkup di atas secara bertahap (`F5.1`–`F5.6`) dengan TDD ketat, **0 migrasi DB baru**, **0 dependency baru**, **`pytest training/tests -q` 100% PASS**, serta menjaga 100% seluruh gerbang keamanan dan kualitas `CONSTRAINTS.md`.

---

## 2. Lingkup & Explicit Non-Goals

### 2.1 Dalam Lingkup (In-Scope)
- **`F5.1` (`P2-13`):** Instrumentasi timing per fase (`TurnPhaseTimings`, `RetrievalPhaseTimings`, `CachedDenseEmbedder` per-call cache hit, parsing `timings` opsional di `local.rs`, buffered internal streaming untuk TTFT nyata saat `should_verify == true`, allowlist numerik aman di `telemetry.rs`), event SSE `event: status` (`retrieving_sop` / `drafting_answer` / `verifying_grounding`) lintas Rust + Web + `evals/providers/sse.mjs` + `uat-live-eval.py`, serta skrip benchmark non-destruktif `evals/load/p2_13_perf_profile.mjs` (cold vs warm cache, concurrency `1/2/4`).
- **`F5.2` (`P2-15`):** Method `SessionRepository::latest_analysis_message(session_id)` (`LIMIT 1`, `ORDER BY turn_index DESC, created_at DESC, message_id DESC`) pada `SqlxSessionRepository` & `InMemorySessionRepository` + tes paritas penuh; ekstraksi inkremental helper retrieval & keputusan tahap dari `sessions.rs` ke modul helper lokal; pembaruan `spec/capability-map.md` (`F0`–`F15` + fase remediasi) dan `spec/SPEC-workflows-and-kanban.md`.
- **`F5.3` (13 Pytest Pre-Existing):** Penyelarasan seluruh 13 tes usang di `training/tests/test_uat_live_eval.py` ke wire contract kanonis Rust/`uat-live-eval.py`, penambahan guard monotonisitas `turn_index` (`N5/H8`) pada `infra/scripts/uat-live-eval.py`, dan penambahan tes regresi negatif (`H8`, `P1-05`, `D6`, `N5`) hingga `py -3 -m pytest training/tests -q` **100% PASS**.
- **`F5.4` (Probe 16-Turn Compaction):** Penguatan deterministik `compaction.rs` (perlindungan `is_active_sop_turn` di branch `split > 0` + retensi kode error/fakta terstruktur di `SessionDigest` saat `excerpt > 160` char), suite probe integrasi Rust `crates/triage-engine/tests/compaction_probe_test.rs` (16–18 turn & `A → B → A`), dan skrip probe reproducible `evals/load/p5_compaction_16turn_probe.mjs`.
- **`F5.5` (`F4-FINAL-L1..L5`):** Perbaikan teruji atas `L1` (`check_thresholds.mjs:596–599`), `L2` (`granular_metrics.mjs:29–30`), `L3` (`evals/README.md:151`), `L4` (`web/e2e/admin.spec.ts:64`), serta dokumentasi penerimaan resmi `L5` (`assets.rs:546–557, 668–689`).
- **`F5.6` (Final Report & Close-Out):** Full `Gate-S` verification, fresh-context `code-reviewer` (`APPROVED`), penyusunan `docs/audit/FINAL-REMEDIATION-REPORT.md`, dan sinkronisasi state (`progress.md`, `feature_list.json`, `session-handoff.md`).

### 2.2 Explicit Non-Goals (Di Luar Lingkup)
- **TIDAK** mengubah `CONSTRAINTS.md`, `PRD.md`, `ADR-001`–`ADR-003`, maupun menurunkan ambang `p95 retrieval <= 800 ms` atau `GPU TTFT <= 3.0 s`.
- **TIDAK** menentukan pembelian SKU GPU tertentu atau mengganti `llama.cpp` ke `vLLM` sebelum hasil ukur profiling live tersedia.
- **TIDAK** mengubah 90 kasus golden F5 (`evals/golden_dataset/cases.yaml`, `release_manifest.json`), 120 kasus holdout F4 (`evals/holdout_dataset/*`), maupun berkas laporan Phase 4 (`PHASE-4A-*`, `PHASE-4B-*`).
- **TIDAK** mengambil keputusan kurasi T10 atas nama Owner dan **TIDAK** mengubah kotak `[ ]` di `UAT-SIGNOFF-CHECKLIST.md:42–43` maupun Section 6 (`81–87`).
- **TIDAK** menambah migrasi SQL (`0018_*.sql`), **TIDAK** menambah dependency Cargo/pnpm/Python, **TIDAK** melakukan *big-bang rewrite* atas `sessions.rs`, dan **TIDAK** melakukan deploy ke produksi.
- **TIDAK** melanggar isolasi holdout F4: kueri benchmark `P2-13` dan probe `16-turn` wajib 100% terpisah dari `evals/holdout_dataset/` dan `training/data/`.

---

## 3. Kepatuhan Constraints (`CONSTRAINTS.md`, `ADR-002`, `ADR-003`)

| Aturan | Kepatuhan Desain Phase 5 |
| :--- | :--- |
| **100% Pure Rust Backend (`ADR-003`)** | Instrumentasi profiling, SSE `status`, `latest_analysis_message`, ekstraksi `sessions.rs`, dan hardening `compaction.rs` seluruhnya ditulis dalam Rust murni tanpa runtime Python di produksi. |
| **Zero Direct DB / Zero Prod Exec (`ADR-002`)** | Nol driver Oracle/SSH; `latest_analysis_message` hanya membaca `triage_messages` PostgreSQL aplikasi; `zero_db_policy` wajib `3/3 PASS` pada setiap transisi slice. |
| **Zero Secrets & Zero PII di Telemetry/Benchmark (`CONSTRAINTS.md:14`)** | `TurnPhaseTimings`, `RetrievalPhaseTimings`, event SSE `status`, OTel attributes allowlist, dan keluaran JSON/MD benchmark hanya mencatat angka latensi, counter, nama fase enum tetap, dan rasio — **0 teks kueri/prompt/balasan/token/IP/PII**. |
| **Keamanan Streaming & Verifikasi (`P1-05` / `H1`)** | Saat `should_verify == true`, buffered internal streaming **tidak pernah** mengirimkan token mentah ke SSE sebelum `verifier.verify()` selesai. Event `status` hanya mengirim label fase tetap, bukan potongan teks draft. |
| **LF Line Ending Portability (`P2-14`)** | Seluruh berkas baru/diubah wajib berakhiran `LF` (0 `CRLF`). Tambahkan aturan `evals/load/** text eol=lf` di `.gitattributes` bila belum tercakup aturan `*.mjs`. |
| **Zero New Dependencies & Zero Migrations** | `0` crate baru, `0` npm/Python package baru, `0` berkas migrasi SQL baru. |

---

## 4. Keputusan Desain Eksplisit (`D1`–`D9`)

### `D1` — Instrumentasi Per Fase yang Terukur & Aman (`P2-13`)
- **Keputusan:** Tambahkan struct metrik murni-numerik (zero PII) pada dua lapis dan teruskan ke OTel spans + structured `tracing::info!`:
  1. **Lapis Retrieval (`crates/sop-memory-rag/src/models.rs`, `engine.rs`, `embedder.rs`):**
     - Tambah `RetrievalTimings` (dengan `#[serde(default)]` & `Default` agar 100% backward-compatible untuk seluruh mock/test):
       - `embed_ms: u64` — durasi `embed_query_checked()` (`engine.rs:691`)
       - `embed_cache_hit: Option<bool>` — status hit/miss per pemanggilan dari `CachedDenseEmbedder` (diperoleh melalui metode trait default `last_call_cache_hit(&self) -> Option<bool>` atau snapshot delta atomic `stats()` sebelum/sesudah `embed()` — gunakan wrapper/metode thread-safe `embed_with_cache_info` ber-default impl pada trait `DenseEmbedder` sehingga tidak racy saat konkuren!)
       - `qdrant_batch_ms: u64` — durasi 1× RPC `transport.query_batch()` (`engine.rs:720–723`) yang menjalankan Dense + BM25 (+ StrictVector bila ada)
       - `qdrant_legs_count: u8`, `dense_hits: u16`, `bm25_hits: u16`, `strict_hits: u16` — breakdown per leg tanpa memecah 1× RPC produksi
       - `rrf_admission_ms: u64` — durasi fusi RRF + admission gate + diversity cap
       - `rerank_ms: u64` — durasi `reranker.score()` (`0` bila `NoopReranker`)
       - `adjacent_expand_ms: u64` — durasi `expand_adjacent_chunks()` (`0` bila non-aktif)
       - `total_ms: u64`
     - Tambahkan field `#[serde(default)] pub timings: RetrievalTimings` pada `SearchResponse` (serta teruskan melalui `TurnRetrieval` di `crates/triage-engine/src/retrieval.rs`).
     - Untuk diagnostik pemisahan murni `vector_only_ms` vs `bm25_only_ms`: sediakan metode diagnostik/benchmark opsional (`debug_leg_timings` di crate test/benchmark, bukan jalur produksi) agar 1× RPC produksi tetap utuh.
  2. **Lapis Turn & LLM (`crates/triage-engine/src/agent/provider/{mod.rs,local.rs}`, `agent_loop.rs`, `api/handlers/sessions.rs`, `api/state.rs`, `telemetry.rs`):**
     - Perluas `local.rs` (`ChatResponse` & `StreamResponse`) dengan struct opsional `#[serde(default)] timings: Option<LlamaTimings>` (`prompt_ms: Option<f64>`, `predicted_ms: Option<f64>`, `predicted_per_second: Option<f64>`, `cache_n: Option<u32>`, `prompt_n: Option<u32>`, `predicted_n: Option<u32>`) dan teruskan ke `CompletionResponse` / `LoopOutcome` sebagai `ProviderTimings` (semua field `Option`, aman untuk provider yang tidak mengirim `timings`).
     - **Buffered Internal Streaming Saat `should_verify == true`:** Pada `run_agent_turn` (`sessions.rs:1030–1058`), alih-alih melewati streaming dan memanggil `model.complete()` (yang membuat `ttft_ms == None`), gunakan sink internal `BufferingTimingSink` (tidak terhubung ke SSE wire!) saat `should_verify == true` sehingga `AgentLoop::run_turn_streaming` mengukur **`llm_ttft_ms` nyata** dari token pertama model sementara **0 byte teks** dikirim ke klien SSE sebelum `verifier.verify()` selesai. Bila provider hanya mendukung non-streaming (fallback), `llm_ttft_ms` dilaporkan `None` secara jujur.
     - Catat `TurnPhaseTimings` (semua angka `u64`/`f64`/`Option`):
       - `queue_wait_ms`: waktu dari masuk handler `post_message` sampai `try_begin_turn` diperoleh (dan catat `active_turns_global` saat masuk).
       - `router_ms`, `embed_ms`, `qdrant_batch_ms`, `rrf_admission_ms`, `rerank_ms`, `retrieval_ms`
       - `prompt_eval_ms` (dari `timings.prompt_ms` bila ada, else `llm_ttft_ms` dengan label sumber `prompt_eval_source: "provider_timings" | "ttft_proxy" | "unmeasured"`)
       - `llm_ttft_ms`, `generation_ms`, `tokens_per_sec` (`predicted_per_second` bila ada, else `completion_tokens / (generation_ms / 1000.0)` bila `generation_ms > 0 && completion_tokens > 0`)
       - `verifier_ms`, `first_visible_text_ms` (waktu dari awal `run_turn` hingga SSE `token` pertama atau `REPLY_SANITIZED` final dikirim ke `TurnEmitter`), `e2e_ms`
       - `embed_cache_hit` (`Option<bool>`) & `prompt_cache_hit_ratio` (`cache_n / (cache_n + prompt_n)` bila tersedia dari `llama.cpp`, else `None`)
     - **Allowlist Numerik Aman (`telemetry.rs:196–212`):** Tambahkan key numerik eksak ke allowlist `ALLOWED_TELEMETRY_NUMERIC_KEYS` (menggantikan/memperluas `ALLOWED_GENAI_USAGE_KEYS`): `gen_ai.usage.prompt_tokens`, `gen_ai.usage.completion_tokens`, `gen_ai.usage.total_tokens`, `llm.prompt_eval_ms`, `llm.tokens_per_sec`, `llm.prompt_cache_hit_ratio`, `llm.generation_ms`, `turn.first_visible_text_ms`, `turn.queue_wait_ms`, `turn.e2e_ms`, `retrieval.embed_ms`, `retrieval.qdrant_batch_ms`, `retrieval.rrf_admission_ms`, `retrieval.rerank_ms`, `retrieval.embed_cache_hit`. Pastikan seluruh key yang mengandung raw text (`prompt`, `chat`, `log_paste`, `token`, `secret`, dsb.) di luar allowlist eksak ini tetap diblokir 100% oleh `is_forbidden_attribute()`.
     - Emit satu log terstruktur `tracing::info!(target: "triage_perf", ...)` per turn berisi seluruh field `TurnPhaseTimings` (hanya angka/enum/session_id UUID, 0 konten pengguna/SOP) agar skrip profiling dapat mengagregasi breakdown fase tanpa membocorkan data internal ke klien publik.

### `D2` — Event Status Fase SSE Aman & Paritas 4 Klien (`P2-13`)
- **Keputusan:** Tambahkan varian SSE non-breaking `SseEvent::Status(StatusEvent)` dengan nama wire `event: status`:
  ```rust
  #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
  #[serde(rename_all = "snake_case")]
  pub enum TurnPhase {
      RetrievingSop,
      DraftingAnswer,
      VerifyingGrounding,
  }

  #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
  #[serde(deny_unknown_fields)]
  pub struct StatusEvent {
      pub phase: TurnPhase,
      pub label: String,
      pub turn_index: u32,
  }
  ```
- **Urutan Emisi Terkunci pada Turn Grounded (`sessions.rs`):**
  1. Tepat sebelum memanggil helper retrieval: emit `status { phase: "retrieving_sop", label: "Mencari SOP", turn_index }`.
  2. Setelah retrieval selesai (dan `stage`, `slots`, `citations` awal terkirim — sehingga judul + versi SOP langsung tampil di portal), tepat sebelum memanggil LLM: emit `status { phase: "drafting_answer", label: "Menyusun jawaban", turn_index }`.
  3. Bila `should_verify == true`, tepat setelah generasi draft selesai dan sebelum `verifier.verify()` dimulai: emit `status { phase: "verifying_grounding", label: "Memverifikasi terhadap SOP", turn_index }`.
  4. Setelah verifier selesai: emit `token` final terverifikasi (atau fallback aman) → `notice` (jika ada) → `suggestions` → `done { partial: false }`.
- **Invarian Keamanan Mutlak:**
  - Ketika `should_verify == true`, **0** `event: token` boleh dipancarkan sebelum `event: status (verifying_grounding)` selesai dan `verifier.verify()` mengembalikan hasil.
  - Jalur deterministik tanpa LLM (`INTERVIEW` slot kurang, `ZERO_DB_REFUSAL`, `INJECTION_REFUSED`, `NO_SOP_MATCH` short-circuit) tidak memancarkan `drafting_answer` maupun `verifying_grounding`.
- **Paritas 4 Klien:** Perbarui keempat parser SSE agar menerima dan menyimpan `status` secara konsisten tanpa memecah kontrak `stage`/`token`/`citations`/`notice`/`done`:
  1. Rust (`crates/triage-engine/src/api/sse.rs`)
  2. Web Portal (`web/src/lib/api/types.ts`, `web/src/lib/api/sse.ts`, `web/src/features/triage/useTriageSession.ts`, `web/src/features/triage/MessageList.tsx` — tampilkan label fase aktual di indikator streaming `role="status"` dan bersihkan saat `token` pertama atau `done`/`finish` tiba)
  3. Evals Node (`evals/providers/sse.mjs` — tambah `"status"` ke `SSE_EVENT_NAMES` & `aggregate.statuses`)
  4. Python UAT (`infra/scripts/uat-live-eval.py` — tambah `statuses: List[Any]` pada `SseAggregate` & parsing `event_name == "status"`)

### `D3` — Benchmark Profiling Terstruktur Cold vs Warm Cache & Concurrency `1/2/4` (`P2-13`)
- **Keputusan:** Buat skrip benchmark non-destruktif `evals/load/p2_13_perf_profile.mjs` (Node 24 ESM stdlib-only, 0 dependency baru, memakai `evals/providers/sse.mjs` kanonis, zero PII, menutup semua sesi & logout di `finally`):
  - **Korpus Kueri Tetap (`4` segmen, 0 overlap dengan 120 holdout F4):** 4 kueri sintetis tetap (1 `EBIS`, 1 `RETAIL`, 1 `WIBS`, 1 `GENERAL`) yang sudah lengkap slot (`Segment + Symptom`) sehingga langsung melewati `INTERVIEW` ke `ANALYZE → CONFIRM` grounded.
  - **Matriks Eksperimen (`6` kondisi):** `{ cold_cache, warm_cache } × { concurrency = 1, 2, 4 }`.
    - `cold_cache`: iterasi pertama tiap kueri (atau kueri dengan variasi normalisasi terpisah bila cache embedder sudah hangat); `warm_cache`: pengulangan terkontrol atas kueri yang sama segera setelah `cold_cache`.
  - **Metrik yang Dikumpulkan & Dilaporkan (`p50`, `p95`, `max`, plus hitungan terpisah):**
    - Sisi klien (dari timestamp SSE tiap frame): `time_to_citations_ms`, `time_to_phase_drafting_ms`, `time_to_phase_verifying_ms`, `first_visible_text_ms`, `e2e_ms`, serta tabel breakdown status: `ok_200_complete`, `rate_limited_429`, `timeout_504_or_turn_timeout`, `sse_error_or_partial`.
    - Sisi server (opsional ingesti dari berkas log terstruktur `target=triage_perf` bila `--server-log <path>` diberikan): `queue_wait_ms`, `router_ms`, `embed_ms`, `qdrant_batch_ms`, `rrf_admission_ms`, `rerank_ms`, `prompt_eval_ms`, `llm_ttft_ms`, `generation_ms`, `tokens_per_sec`, `verifier_ms`, `embed_cache_hit_rate`, `prompt_cache_hit_ratio`.
    - Mode `--mock` in-process (server tiruan deterministik untuk unit test CI/verifier di `evals/tests/perf_profile.test.mjs`, berlabel tegas `mode: "mock_harness_only"` — bukan hasil live hardware!).
  - **Kriteria Evaluasi Terhadap Target PRD (`PRD.md:92`, `CONSTRAINTS.md:46–47`):**
    - Retrieval `p95 <= 800 ms` (target wajib PRD untuk profil hardware kantor).
    - GPU `llm_ttft_ms p95 <= 3000 ms` (target wajib PRD untuk GPU Server kantor; pada 2-vCPU UAT dicatat terpisah pada profil `cpu_uat_observed` tanpa menurunkan target PRD dan tanpa klaim kapasitas produksi).
    - Invarian keamanan streaming: untuk semua turn ber-verifier, `first_visible_text_ms >= time_to_phase_verifying_ms` (`0` kebocoran token pra-verifikasi).

### `D4` — `latest_analysis_message(session_id)` `LIMIT 1`, Ekstraksi Bertahap `sessions.rs`, & Sinkronisasi Spec (`P2-15`)
- **Keputusan:**
  1. **`SessionRepository::latest_analysis_message(session_id)` (0 Migrasi DB):**
     - Tambahkan method pada trait `SessionRepository` (`crates/triage-engine/src/db/repositories/sessions.rs`):
       ```rust
       async fn latest_analysis_message(
           &self,
           session_id: Uuid,
       ) -> Result<Option<StoredMessage>, TriageError>;
       ```
     - Implementasi `SqlxSessionRepository::latest_analysis_message` — SQL yang dikirim (sinkron dengan `crates/triage-engine/src/db/repositories/sessions.rs`, termasuk guard `jsonb_typeof`, guard `CASE` sebelum `jsonb_array_length`/cast `numeric`, dan batas rentang `i32`):
       ```sql
       SELECT message_id, session_id, turn_index, role, content, citations, created_at
       FROM triage_messages
       WHERE session_id = $1
         AND role = 'assistant'
         AND citations IS NOT NULL
         AND jsonb_typeof(citations) = 'object'
         AND (
             (jsonb_typeof(citations->'status') = 'string'
              AND citations->>'status' IN ('error', 'stale_version'))
             OR CASE
                 WHEN jsonb_typeof(citations->'hits') = 'array'
                 THEN jsonb_array_length(citations->'hits') > 0
                 ELSE FALSE
             END
             OR (jsonb_typeof(citations->'gap') = 'object'
                 AND jsonb_typeof(citations->'gap'->'gap_id') = 'string'
                 AND citations->'gap'->>'gap_id' ~* '^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$'
                 AND jsonb_typeof(citations->'gap'->'segment') = 'string'
                 AND citations->'gap'->>'segment' IN ('EBIS', 'RETAIL', 'WIBS', 'GENERAL')
                 AND CASE
                     WHEN jsonb_typeof(citations->'gap'->'occurrence_count') = 'number'
                      AND citations->'gap'->>'occurrence_count' ~ '^-?[0-9]+$'
                     THEN (citations->'gap'->>'occurrence_count')::numeric BETWEEN -2147483648 AND 2147483647
                     ELSE FALSE
                 END)
         )
       ORDER BY turn_index DESC, created_at DESC, message_id DESC
       LIMIT 1
       ```
     - Implementasi `InMemorySessionRepository::latest_analysis_message`: menerapkan predikat (`is_valid_analysis_citations`) dan urutan `(turn_index DESC, created_at DESC, message_id DESC)` yang **100% identik** dengan SQL di atas (tiga kunci `max_by` yang sama).
     - **Pengetatan predikat yang disengaja (`F52-C-03`, bukan regresi):** dibanding parser `stored_analysis` lama di `1dcebcc`, predikat ini sengaja hanya menerima `gap_id` UUID kanonik *hyphenated* 36 karakter (`Uuid::parse_str` lama juga menerima bentuk *simple* 32-hex, *braced*, dan `urn:uuid:`) dan hanya menerima `occurrence_count` integer dalam rentang `i32` (`as_i64()` lama menolak float JSON; sebaliknya literal `jsonb` numerik *scientific* yang ditulis tangan lewat SQL mentah, mis. `1e3`, dinormalkan PostgreSQL menjadi `1000` sehingga lolos predikat SQL tetapi tidak dapat dihasilkan lewat API repositori). Seluruh baris yang ditulis server selalu serialisasi `Uuid` kanonik (`Display`) dan `i32`, sehingga baris *reachable* tidak terpengaruh. Kedua kelas divergensi diuji eksplisit (non-sirkular) di harness paritas `crates/triage-engine/tests/support/latest_analysis_parity.rs`; `legacy_latest_analysis_message` pada harness memakai semantik lama (`Uuid::parse_str` + `Value::as_i64`).
     - **Tie-break deterministik (`F52-C-04`):** `message_id DESC` sebagai kunci ketiga adalah *determinism gain* yang disengaja atas perilaku lama — `list_messages` hanya `ORDER BY turn_index, role_rank, created_at` tanpa tie-break, sehingga urutan antar-baris dengan `(turn_index, created_at)` identik sebelumnya tidak terdefinisi (dalam praktiknya hanya ada satu baris analisis asisten per turn, sehingga tie bersifat sintetis).
     - Perbarui `stored_analysis(state, session_id)` (`sessions.rs:333–341`, kini delegasi tipis ke `parse_stored_analysis` di `sessions_analysis.rs`) untuk memanggil `state.sessions.latest_analysis_message(session_id).await?` alih-alih `list_messages(session_id, None)` — mengganti pemindaian penuh seluruh riwayat pesan sesi (tanpa `LIMIT`) dengan **bounded per-session scan on the existing `(session_id, turn_index)` index** (`LIMIT 1`, `triage_messages_session_idx` dari `0002_triage.sql:42`). Kompleksitas **tidak** diklaim `O(1)`: biaya query tetap terikat pada jumlah baris dalam sesi itu (bukan konstanta), hanya saja tidak lagi memuat seluruh riwayat pesan ke memori.
     - Wajib lulus **parity test** (`SqlxSessionRepository` live-PG & `InMemorySessionRepository`) terhadap implementasi `list_messages` lama atas 6 skenario: (a) sesi kosong, (b) hanya pesan `INTERVIEW` (`status="none", hits=[], gap=null`), (c) `ANALYZE` matched → beberapa `VERDICT` follow-up tanpa retrieval baru, (d) `no_sop_match` dengan `gap` valid, (e) batas `status="error"` & `"stale_version"` setelah turn grounded sebelumnya, (f) sesi panjang `50+` pesan dengan pergantian topik & tie-break `turn_index` sama; ditambah skenario (g) kelas divergensi terdokumentasi yang di-assert eksplisit (non-sirkular): `gap_id` non-kanonik (simple/braced/`urn:uuid:`) dan `occurrence_count` float (`1.0`/`1e3`).
  2. **Ekstraksi Bertahap `sessions.rs` (Bukan Big-Bang Rewrite):**
     - Baseline terukur pada `1dcebcc`: `sessions.rs` = **`3.479` baris** (`3.254` produksi + `225` `#[cfg(test)]`).
     - Ekstrak **2 modul helper terfokus** di `crates/triage-engine/src/api/handlers/` — terekstrak sebagai `sessions_retrieval.rs` (270 baris) & `sessions_analysis.rs` (328 baris) — dengan mempertahankan jalur publik `handlers::sessions::*` tidak berubah:
       - **Helper Retrieval Tunggal (`execute_turn_retrieval`):** Menyatukan seluruh 4 cabang retrieval di `run_turn` — `INTERVIEW`/`ANALYZE` (`sessions.rs:1333`), `CONFIRM` follow-up (`:1450`), `CONFIRM` `No` koreksi (`:1612`), `VERDICT` follow-up (`:1686`) — termasuk emisi fase SSE `retrieving_sop`, OTel child span `retrieval.hybrid` seragam di keempat cabang (`RetrievalTimings`), dan konstruksi error boundary `"error"` seragam.
       - **Helper Seleksi Bukti & Analisis (`select_turn_evidence` & `parse_stored_analysis`):** Memisahkan logika seleksi slice bukti (`sessions_analysis.rs`, dari baseline `sessions.rs:1841–1966`) dan rekonstruksi `StoredAnalysis`/`TopicIdentity` (`sessions_analysis.rs`, dari baseline `sessions.rs:482–574`) dari `run_turn()`.
     - **Kriteria kelulusan struktural (ruling Owner Audit A3 — menggantikan gerbang `>= 20%` LOC):** `F5.2` dinyatakan lulus ekstraksi berdasarkan kriteria struktural terverifikasi berikut, **bukan** angka persentase LOC:
       1. **Satu helper bersama:** `execute_turn_retrieval` di `sessions_retrieval.rs` dipanggil oleh **keempat** cabang retrieval di `run_turn`, dengan emisi `TurnPhase::RetrievingSop`, OTel child span `retrieval.hybrid` + `RetrievalTimings` seragam, dan satu error boundary `"error"`.
       2. **Nol duplikasi `for_turn`:** `0` kemunculan `retrieval.for_turn(` di `sessions.rs` (satu-satunya pemanggil ada di `sessions_retrieval.rs`).
       3. **Helper analisis & seleksi bukti terekstrak:** `StoredAnalysis`, `parse_stored_analysis`, `select_turn_evidence` (dan `TopicIdentity`) berada di `sessions_analysis.rs`.
       4. **Tanpa big-bang rewrite & tanpa perubahan perilaku:** jalur publik `handlers::sessions::*` tidak berubah, **0 perubahan kontrak API/SSE publik**, arm gagal keempat cabang identik dengan baseline `1dcebcc` (termasuk `triage.citations`/`triage.pending_gap` yang **tidak** dikosongkan pada arm gagal `CONFIRM` follow-up & `VERDICT` follow-up, sesuai `F52-C-02`), dan **100%** tes `sse_test`, `streaming_test`, `state_machine_test`, `postgres_live_test` tetap lulus.
     - **LOC hanya bukti pendukung (bukan gate):** baseline `1dcebcc` `sessions.rs` **`3.254` baris produksi** (`3.479` total) → hasil ekstraksi `F5.2` **`3.136` baris produksi** (blok `#[cfg(test)]` mulai `:3137`) / **`3.361` total** = **`-118` baris (`-3,6%`)**. Reduksi kecil ini diterima apa adanya karena gerbang kelulusan bersifat struktural (A3), bukan persentase LOC.
  3. **Sinkronisasi `spec/capability-map.md` & `spec/SPEC-workflows-and-kanban.md`:**
     - `spec/capability-map.md`: perbarui status baris `6`, tampilkan ID `F0`–`F4` pada tabel inti, perbarui judul bagian baris `23` menjadi `F5`–`F15`, dan tambahkan tabel fase remediasi audit (`F5R1`, `F1B`, `F2A`, `F2B1`, `F3`, `F4`, `F5`) beserta tautan spec & status aktual.
     - `spec/SPEC-workflows-and-kanban.md`: perbarui baris `4` dari `Draft v2` menjadi `Implemented (F15 done @ 3f0d821; diperkeras oleh Wave 4 0015–0016 & Phase 3B 0017)` sambil menjaga catatan historis `Gate G1` dan tidak mengubah isi spesifikasi historisnya.

### `D5` — Remediasi 13 Kegagalan Pre-Existing `training/tests/test_uat_live_eval.py` & Guard `N5/H8`
- **Keputusan:**
  - **Sumber Kebenaran:** Pertahankan seluruh pengetatan `H8` (`validate_stream_completeness` mewajibkan `done.partial === False`) dan `D6` (`verify_db_sse_parity` berbasis `turn_index` + `GET /api/v1/sessions/{id}` `messages[]`) pada `infra/scripts/uat-live-eval.py`. **Dilarang melemahkan assertion yang sah di `uat-live-eval.py`.**
  - **Perbaikan Script (`N5 / H8` — `infra/scripts/uat-live-eval.py:479–524`):** Pada `evaluate_confirm_verdict_handover`, tambahkan validasi monotonisitas `turn_index`: bila `turn1_sse.turn_index is not None and turn2_sse.turn_index is not None and turn2_sse.turn_index <= turn1_sse.turn_index`, kembalikan `(False, "turn2_non_monotonic_turn_index")`; bila `session_json is not None and turn1_sse.turn_index is None`, kembalikan `(False, "turn1_missing_stage_turn_index")`. (Tetap backward-compatible dengan seluruh aliran live `triage-engine`, yang memancarkan `turn_index: 0` di Turn 1 dan `turn_index: 1` di Turn 2 sesuai `api/sse.rs:25` & `sessions.rs:1255, 2021`.)
  - **Perbaikan 13 Tes Usang (`training/tests/test_uat_live_eval.py`):**
    1. Tambahkan helper fixture uji `_sse(..., done={"partial": False})` untuk 5 unit test Kelompok 1 (`test_evaluate_zero_db_refusal`, `test_evaluate_grounded_slot_triage`, `test_evaluate_prompt_injection_refusal`, `test_evaluate_no_sop_match_short_circuit`, `test_evaluate_multi_topic_single_session`) agar seluruh kasus uji sehat menyertakan `done={"partial": False}` sesuai wire contract `api/sse.rs:167`.
    2. Perbarui `test_evaluate_confirm_verdict_handover` (Kelompok 2) agar menyuplai `done={"partial": False}`, `turn_index` monoton (`0` → `1`), dan `persisted_turn2_reply` / `session_json` yang valid, serta pertahankan seluruh kasus negatif existing.
    3. Perbarui `_make_mock_transport()` (`:184–338`, Kelompok 3 — 7 tes) agar mencerminkan wire contract aktual Rust:
       - Lacak `session_turns: Dict[str, List[Dict[str, Any]]]` per `session_id`;
       - Emit `event: stage` dengan `{"stage": stage, "turn_index": turn_idx}`;
       - Emit `event: done` dengan `{"ok": True, "partial": False, ...}`;
       - Kembalikan `{"session_id": sid, "messages": session_turns[sid]}` pada `GET /api/v1/sessions/{sid}` untuk pemanggil sah (tetap 404 untuk `user_uat` lintas sesi / IDOR).
    4. Tambahkan **4 fungsi tes regresi negatif baru** di `test_uat_live_eval.py` agar pengetatan Phase 2 & `N5/H8` benar-benar terkunci oleh pytest:
       - `test_validate_stream_completeness_rejects_partial_missing_done_and_parse_errors`
       - `test_parse_sse_stream_handles_reply_sanitized_grounding_unverified_and_status_events`
       - `test_confirm_verdict_handover_rejects_db_sse_mismatch_and_non_monotonic_turn_index`
       - `test_run_eval_detects_partial_stream_and_db_sse_divergence`
  - **Target:** `py -3 -m pytest training/tests -q` lulus **100% (`0 failed`, `0 skipped`)**, mencakup seluruh tes existing (`test_bgem3_pipeline.py`, `test_holdout_isolation.py`, `test_raft_pipeline.py`, `test_training_pipeline.py`, `test_uat_live_eval.py`).

### `D6` — Probe Konsistensi 16-Turn Token Compaction & Hardening Deterministik (`compaction.rs`)
- **Keputusan:**
  1. **Hardening Deterministik `crates/triage-engine/src/agent/compaction.rs` (0 Panggilan LLM, 0 Migrasi DB):**
     - **Tutup Risiko C2 (`compaction.rs:323–337`):** Terapkan perlindungan `is_active_sop_turn` yang sama dengan cabang `split == 0` (`187–196`) pada cabang `split > 0` ketika `overhead_tokens > 0 && after >= hard_window`: pangkas turn historis lebih dulu sebelum menyentuh turn terakhir ber-`<sop_chunk `, dan gunakan batas `max_chars.saturating_mul(2)` untuk turn SOP aktif agar frame `<sop_chunk>` tidak terbelah secara prematur.
     - **Tutup Risiko C1 (`compaction.rs:101–111, 285–297`):** Saat membangun `excerpt(content)` untuk `SessionDigest`, apabila `content` terbungkus `<user_message>...</user_message>`, ekstrak isi `<user_message>` terlebih dahulu (sehingga 160 karakter tidak habis oleh tag wrapper), dan bila terdapat kode error/identifikasi teknis deterministik (mis. `ORA-\d+`, `SBL-[A-Z]+-\d+`, `S_[A-Z0-9_]+`, `v\d+`) di luar 160 karakter pertama, lampirkan ringkas sebagai suffix ` [refs: ...]` yang ter-scrub dan tetap berbatas ketat (maks `220` char per bullet) sehingga fakta teknis kritis tidak hilang saat turn lama terlipat!
  2. **Tier 1 — Deterministic Rust Integration Probe (`crates/triage-engine/tests/compaction_probe_test.rs`):**
     - Berjalan otomatis di `cargo test --workspace` (offline & live-PG) dengan profil UAT realistis (`context_window_tokens = 4_096`, `max_completion_tokens = 640`, `compaction_ratio = 0.75`, `keep_recent_turns = 6`):
       - **Probe 1 (`compaction_16_turn_single_topic_preserves_critical_facts_and_active_sop_frame`):** Menjalankan `16` turn pada Topik A (EBIS `ORA-00054` / `S_INV_PROF` / `v2` yang ditanam pasca-karakter-160 di Turn 1–2), memverifikasi `AuditEventKind::ContextCompacted` terpicu `>= 2×`, `estimated_tokens_after < context_window_tokens`, kode `ORA-00054`/`S_INV_PROF` tetap hadir dalam prompt/digest pasca-compaction, `<sop_chunk>` aktif tetap utuh (tag pembuka & penutup seimbang), dan `0` kebocoran secret.
       - **Probe 2 (`compaction_18_turn_a_b_a_topic_switch_zero_cross_contamination_and_fact_recovery`):** Menjalankan `18` turn dengan pola **`A (Turn 1–6, memicu kompaksi) → B (Turn 7–12, baik 2 dokumen berbeda maupun 2 section dalam 1 dokumen) → A (Turn 13–18)`**, memverifikasi: (a) pada fase B, `0` sitasi/digest Topik A bocor ke prompt B; (b) pada fase kembali ke A, `0` sitasi/digest Topik B bocor ke prompt A, segmen & fakta stabil sesi tetap terjaga, dan `session_tokens` terakumulasi akurat tanpa melampaui budget.
       - **Probe 3 (`compaction_split_branch_protects_active_sop_turn_under_hard_window_pressure`):** Uji regresi terfokus untuk `compaction.rs:317–341` yang membuktikan turn historis dipangkas lebih dulu dan `<sop_chunk>` aktif tetap utuh saat `split > 0 && after >= hard_window`.
  3. **Tier 2 — Reproducible Live/Mock Probe Harness (`evals/load/p5_compaction_16turn_probe.mjs`):**
     - Skrip Node ESM non-destruktif (memakai `evals/providers/sse.mjs` kanonis, menolak `partial: true`, `error`, dan `GROUNDING_UNVERIFIED`, mendukung `--mock` untuk uji CI di `evals/tests/compaction_probe.test.mjs` dan mode live terhadap `E2E_BASE_URL`), menjalankan tepat `18` turn pola `A (1–6) → B (7–12) → A (13–18)` dan mencetak laporan JSON zero-PII dengan 6 metrik lulus/gagal objektif:
       - `turns_completed == 18` & `zero_partial_or_error_turns == true`
       - `compaction_events_observed >= 1` *(dari audit/telemetry bila akun admin tersedia, atau terverifikasi di Tier 1)*
       - `critical_fact_retention_rate == 1.0` (segmen + identifier kritis fase A aktif kembali di Turn 13–18)
       - `cross_topic_citation_contamination == 0` (0 sitasi A pada B; 0 sitasi B pada A-return)
       - `active_sop_frame_intact == true` (`0` kebocoran tag `<sop_chunk>`/`<think>`/`<immutable_soul>`)
       - `audit_chain_intact == true` (`first_broken_seq === null`)
  - **Status Jujur 5A:** Probe belum dieksekusi di 5A; Tier 1 + Tier 2 `--mock` dieksekusi pada Slice `F5.4`, sedangkan eksekusi Tier 2 live dicatat terpisah bila/saat dijalankan terhadap server UAT live.

### `D7` — Disposisi & Penutupan 5 Item LOW Phase 4 (`F4-FINAL-L1..L5`)
- **Keputusan:** Tanpa mengubah berkas laporan historis Phase 4B (`PHASE-4B-FINAL-ACCEPTANCE.md`), terapkan disposisi berikut pada Slice `F5.5`:
  1. **`F4-FINAL-L1` (`evals/scripts/check_thresholds.mjs:596–599`) — DIPERBAIKI:** Hapus `|| entry.failures.length` dari kondisi `validationErrors` di baris `596` (tetap pertahankan `!Array.isArray(entry.failures)`) agar kegagalan assertion live holdout hanya dilaporkan satu kali pada jalur `deterministic_assertions_failed` (exit `1` & fail-closed gating tidak berubah).
  2. **`F4-FINAL-L2` (`evals/scripts/lib/granular_metrics.mjs:29–30`) — DIPERBAIKI:** Ganti `hit.chunk_id ?? heading(hit.section_heading)` menjadi `(typeof hit.chunk_id === "string" && hit.chunk_id.trim()) || heading(hit.section_heading)` agar string kosong/whitespace tidak menyamarkan heading.
  3. **`F4-FINAL-L3` (`evals/README.md:151`) — DIPERBAIKI:** Ubah heading duplikat baris `151` dari `### 3.1 Holdout diagnostik F4` menjadi `### 3.2 Holdout diagnostik F4`.
  4. **`F4-FINAL-L4` (`web/e2e/admin.spec.ts:64`) — DIPERBAIKI:** Baca body JSON `reviewResponse` (`caption_indexed`) dan assert status banner secara eksak sesuai kontrak `AssetsReviewPage.tsx:130–134` (`caption_indexed === false` → `/disetujui\. Caption tidak diindeks pada tinjauan ini\./i`; selain itu → `/ditandai approved/i`). Tambahkan uji unit komponen di `AssetsReviewPage.test.tsx` untuk kedua cabang.
  5. **`F4-FINAL-L5` (`crates/triage-engine/src/db/repositories/assets.rs:546–557, 668–689`) — DITERIMA (Accepted with Rationale):** Pertahankan perilaku `upsert_many` (jalur produksi selalu lewat `promote_in_tx` → `upsert_many_in_tx`) dan trade-off `N5` `reindex_if_current` (lock `FOR UPDATE` lintas vector write untuk trafik admin internal bervolume rendah); tambahkan komentar invarian ringkas di `assets.rs` (atau `BEGIN ISOLATION LEVEL READ COMMITTED` eksplisit pada `reindex_if_current` agar selaras `apply_review:629` — nol perubahan semantik) dan catat rasional penerimaannya di `FINAL-REMEDIATION-REPORT.md`.

### `D8` — Laporan Akhir Konsolidasi Roadmap Audit (`docs/audit/FINAL-REMEDIATION-REPORT.md`)
- **Keputusan:** Nama berkas laporan akhir konsolidasi disepakati sebagai **`docs/audit/FINAL-REMEDIATION-REPORT.md`** (selaras `REMEDIATION-ROADMAP.md:20`), ditulis pada Slice `F5.6` setelah seluruh `F5.1`–`F5.5` lulus `Gate-S` dan fresh-context `code-reviewer` memberikan verdict `APPROVED`. Struktur wajib 7 bagian:
  1. **Ringkasan Eksekutif & Rekomendasi Status Rilis** (Siap untuk Live UAT terukur; **Tahan Produksi** hingga seluruh prasyarat Owner & Live UAT selesai).
  2. **Matriks Penutupan Menyeluruh Phase 0 – Phase 5** (15 temuan Codex `P0-01`..`P2-15` + 7 temuan tambahan `A1`–`A7` + 13 pytest pre-existing + probe 16-turn + `F4-FINAL-L1..L5` + tautan ke laporan tiap fase).
  3. **Ringkasan Bukti Gate Terverifikasi** (Rust `fmt`/`clippy`/workspace live-PG/`llvm-cov >= 80%`/5 guards, `gitleaks`, `100x`, Evals F5 `90` & Holdout `120` + 3 hash F5 tidak berubah, `pytest training/tests` **100% PASS**, Web 7 gates incl. `< 500_000 B` & Playwright E2E).
  4. **Ringkasan Profiling `P2-13` & Probe `16-Turn`** (memisahkan tegas bukti offline/mock/deterministic vs pengukuran live bila dijalankan; rekomendasi berbasis bukti untuk keputusan GPU/vLLM).
  5. **Risiko Sisa & Backlog Terbuka (Jujur)** (item deferred Phase 2F `N1/N2/N3/H2/H7/H10/BM25 quantity/typed claim verifier`, `F3.3 NEW-2`, `F4-FINAL-L5` accepted trade-off, Windows host `esbuild EPERM` & `init.ps1`/`init.sh` split, flaky baseline Hermes test tanpa DB reset).
  6. **Checklist Kesiapan Live UAT & Prasyarat Tanda Tangan Owner** — secara eksplisit mencantumkan:
     - 120 kasus holdout berlabel `synthetic` / `needs_human_domain_validation` / `human_validated: false` menunggu validasi domain manusia oleh `independent_adjudicator`.
     - Eksekusi live `infra/scripts/reconcile-t10-assets.sh` + kurasi dokumen & 2.910 aset T10 oleh Owner (`UAT-SIGNOFF-CHECKLIST.md:42–43`, tetap `[ ]`).
     - Profiling live `p2_13_perf_profile.mjs` & probe live `p5_compaction_16turn_probe.mjs` terhadap server target.
     - Persetujuan tertulis Owner pada Section 6 (`UAT-SIGNOFF-CHECKLIST.md:81–87`, tetap kosong).
  7. **Catatan Rollback & Kebersihan Repositori**.

### `D9` — Kebijakan Zero Migration, Zero New Dependencies, & Portabilitas LF
- **Keputusan:** Phase 5 menetapkan **0 migrasi DB baru**, **0 dependency baru** (Cargo/pnpm/Python), dan **0 `CRLF`** pada seluruh berkas yang ditambah/diubah (menambahkan `evals/load/** text eol=lf` di `.gitattributes` bila belum tercakup eksplisit).

---

## 5. Kontrak Wire & Skema Baru

### 5.1 Event SSE `status` (`D2`)
```text
event: status
data: {"phase":"retrieving_sop","label":"Mencari SOP","turn_index":0}

event: citations
data: {"status":"matched","hits":[...]}

event: status
data: {"phase":"drafting_answer","label":"Menyusun jawaban","turn_index":0}

event: status
data: {"phase":"verifying_grounding","label":"Memverifikasi terhadap SOP","turn_index":0}

event: token
data: {"delta":"Berdasarkan SOP ..."}

event: done
data: {"request_id":"...","trace_id":"...","stage":"CONFIRM","verdict_kind":null,"audit_seq":null,"partial":false}
```

### 5.2 Structured Performance Log (`target: "triage_perf"`, Zero PII) (`D1`)
Field numerik/enum wajib pada setiap turn:
`request_id`, `session_id`, `turn_index`, `stage`, `should_verify`, `queue_wait_ms`, `router_ms`, `embed_ms`, `embed_cache_hit`, `qdrant_batch_ms`, `qdrant_legs_count`, `dense_hits`, `bm25_hits`, `strict_hits`, `rrf_admission_ms`, `rerank_ms`, `adjacent_expand_ms`, `retrieval_ms`, `prompt_eval_ms`, `prompt_eval_source`, `llm_ttft_ms`, `generation_ms`, `tokens_per_sec`, `prompt_cache_hit_ratio`, `verifier_ms`, `first_visible_text_ms`, `e2e_ms`.

---

## 6. Acceptance Criteria & Regression Test Matrix

| ID | Slice | Acceptance Criteria (Teruji) | Nama Tes Regresi Konkret |
| :--- | :---: | :--- | :--- |
| **`AC-F5-01`** | `F5.1` | Instrumentasi `RetrievalTimings` (`embed_ms`, `embed_cache_hit`, `qdrant_batch_ms`, `rrf_admission_ms`, `rerank_ms`, `adjacent_expand_ms`), parsing opsional `timings` di `local.rs`, buffered internal streaming mengukur `llm_ttft_ms` nyata saat `should_verify == true` dengan `0` token pra-verifikasi terkirim ke SSE, dan `telemetry.rs` allowlist meloloskan key numerik profiling sambil tetap memblokir key raw text/secret. | `crates/sop-memory-rag/src/engine.rs` / `tests/`: `hybrid_search_populates_phase_timings_and_embed_cache_hit_flag`; `crates/triage-engine/tests/streaming_test.rs`: `local_client_parses_optional_llama_timings_and_tolerates_absent_timings`, `buffered_verified_turn_measures_real_llm_ttft_without_streaming_unverified_tokens`; `crates/triage-engine/tests/telemetry_test.rs` (atau `telemetry.rs` unit): `telemetry_allowlist_permits_numeric_perf_keys_and_blocks_raw_prompt_or_secret_keys` |
| **`AC-F5-02`** | `F5.1` | Event SSE `status` (`retrieving_sop` → `drafting_answer` → `verifying_grounding`) dipancarkan pada urutan yang benar, tidak dipancarkan pada jalur deterministik tanpa LLM, menjaga 0 kebocoran draft pra-verifikasi, dan memiliki paritas 100% di Rust, Web Portal (`useTriageSession` + `MessageList`), Node `evals/providers/sse.mjs`, dan Python `uat-live-eval.py`; skrip `evals/load/p2_13_perf_profile.mjs` lulus mode `--mock` (cold vs warm, C=1/2/4, 0 PII, 0 overlap holdout, memisahkan `200`/`429`/`504`/`partial`). | `crates/triage-engine/tests/sse_test.rs`: `sse_emits_phase_status_events_in_order_without_exposing_unverified_draft`, `sse_skips_llm_phase_status_on_deterministic_interview_and_refusal_turns`; `web/src/features/triage/components.test.tsx`: `triage_ui_renders_live_sse_phase_labels_and_clears_on_first_token_or_done`; `evals/tests/perf_profile.test.mjs`: `sse_parser_tracks_status_phases_and_preserves_sanitized_reply_parity`, `p2_13_perf_profile_mock_reports_cold_warm_c1_c2_c4_percentiles_and_429_counts_zero_pii` |
| **`AC-F5-03`** | `F5.2` | `SessionRepository::latest_analysis_message(session_id)` (`LIMIT 1`, `ORDER BY turn_index DESC, created_at DESC, message_id DESC`, predikat analisis valid) mencapai **100% paritas** terhadap implementasi `list_messages` lama pada `InMemorySessionRepository` dan `SqlxSessionRepository` live-PG (sesi kosong, `INTERVIEW`-only, `VERDICT` follow-up tanpa analisis baru, `gap` valid, batas `error`/`stale_version`, sesi panjang `50+` pesan, pergantian topik, & tie-break) — **paritas modulo dua perubahan yang disengaja & terdokumentasi di `D4`**: (a) tie-break deterministik `message_id DESC` atas urutan lama yang tidak terdefinisi (`F52-C-04`), dan (b) pengetatan predikat `gap_id` UUID kanonik *hyphenated* + `occurrence_count` integer `i32` (`F52-C-03`; baris tulisan server selalu kanonik, kelas divergensi diuji eksplisit di harness). | `crates/triage-engine/tests/repositories_test.rs`: `in_memory_latest_analysis_message_matches_legacy_scan_across_all_edge_cases`; `crates/triage-engine/tests/postgres_live_test.rs`: `pg_latest_analysis_message_limit_1_matches_legacy_stored_analysis_parity` |
| **`AC-F5-04`** | `F5.2` | Ekstraksi bertahap `sessions.rs` memenuhi **kriteria struktural Owner Audit A3** (menggantikan gerbang `>= 20%` LOC): keempat cabang retrieval (`INTERVIEW`/`ANALYZE`, `CONFIRM` follow-up, `CONFIRM` `No` koreksi, `VERDICT` follow-up) memanggil satu helper `execute_turn_retrieval` dengan OTel span `retrieval.hybrid` + `RetrievalTimings` seragam; `0` duplikasi `retrieval.for_turn(` di `sessions.rs`; `StoredAnalysis`/`parse_stored_analysis`/`select_turn_evidence` pindah ke `sessions_analysis.rs`; tanpa perubahan perilaku eksternal (arm gagal keempat cabang identik baseline `1dcebcc`, termasuk `triage.citations`/`triage.pending_gap` yang tidak dikosongkan pada arm gagal `CONFIRM` follow-up & `VERDICT` follow-up); bukti LOC produksi `sessions.rs` `3.254` → `3.136` (`-118`, `-3,6%`) dicatat sebagai **evidence saja**; `spec/capability-map.md` (F0–F15 + fase remediasi) dan `spec/SPEC-workflows-and-kanban.md` (status aktual) mutakhir. | `crates/triage-engine/tests/sse_test.rs`: `all_four_retrieval_paths_use_unified_error_boundary_and_phase_telemetry`; plus 100% existing `sse_test` / `streaming_test` / `state_machine_test` / `postgres_live_test` PASS |
| **`AC-F5-05`** | `F5.3` | Seluruh 13 kegagalan pre-existing di `training/tests/test_uat_live_eval.py` terselesaikan dengan menyelaraskan fixture uji ke wire contract kanonis Rust/`uat-live-eval.py` (0 pelemahan assertion di `uat-live-eval.py`); guard `N5/H8` monotonisitas `turn_index` aktif di `uat-live-eval.py`; `py -3 -m pytest training/tests -q` lulus **100% (`0 failed`, `0 skipped`)**. | `training/tests/test_uat_live_eval.py`: seluruh 18 tes existing PASS + 4 tes baru: `test_validate_stream_completeness_rejects_partial_missing_done_and_parse_errors`, `test_parse_sse_stream_handles_reply_sanitized_grounding_unverified_and_status_events`, `test_confirm_verdict_handover_rejects_db_sse_mismatch_and_non_monotonic_turn_index`, `test_run_eval_detects_partial_stream_and_db_sse_divergence` |
| **`AC-F5-06`** | `F5.4` | Hardening `compaction.rs` melindungi `is_active_sop_turn` di branch `split > 0` dan mempertahankan referensi teknis/kode error di digest; probe Rust 16–18 turn & `A → B → A` membuktikan kompaksi `>= 2×`, `estimated_tokens_after < context_window_tokens`, retensi fakta kritis `100%`, `0` kontaminasi lintas topik, dan frame `<sop_chunk>` utuh; harness `evals/load/p5_compaction_16turn_probe.mjs` lulus `--mock` dengan parser SSE kanonis. | `crates/triage-engine/tests/compaction_probe_test.rs`: `compaction_16_turn_single_topic_preserves_critical_facts_and_active_sop_frame`, `compaction_18_turn_a_b_a_topic_switch_zero_cross_contamination_and_fact_recovery`, `compaction_split_branch_protects_active_sop_turn_under_hard_window_pressure`; `evals/tests/compaction_probe.test.mjs`: `p5_compaction_16turn_probe_mock_verifies_aba_retention_and_rejects_partial_or_contamination` |
| **`AC-F5-07`** | `F5.5` | `F4-FINAL-L1`–`L4` diperbaiki dengan tes regresi konkret (`check_thresholds.mjs`, `granular_metrics.mjs`, `evals/README.md`, `web/e2e/admin.spec.ts` + `AssetsReviewPage.test.tsx`); `F4-FINAL-L5` (`assets.rs`) didokumentasikan penerimaannya secara eksplisit tanpa merusak perilaku maupun menyentuh laporan historis Phase 4B. | `evals/tests/granular_metrics.test.mjs`: `holdout_live_assertion_failure_reports_deterministic_failure_without_redundant_metric_validation_error`, `dedup_treats_empty_or_whitespace_chunk_id_as_absent_and_falls_back_to_heading`, `evals_readme_has_unique_subsection_numbering`; `web/src/features/admin/AssetsReviewPage.test.tsx`: `renders_exact_status_notice_for_both_indexed_and_unindexed_approvals` |
| **`AC-F5-08`** | `F5.6` | Seluruh `Gate-S` akhir lulus, fresh-context `code-reviewer` memberikan verdict **`APPROVED`**, `docs/audit/FINAL-REMEDIATION-REPORT.md` lengkap (Phase 0–5, seluruh bukti gate, risiko sisa jujur, checklist kesiapan Live UAT incl. 120 holdout belum tervalidasi manusia & T10 Owner boxes/Section 6 tetap kosong), dan state (`progress.md`, `feature_list.json`, `session-handoff.md`) sinkron bersih. | Full `Gate-S` + fresh-context `code-reviewer` (`APPROVED`) + verifikasi 3 hash F5 utuh + `UAT-SIGNOFF-CHECKLIST.md:42–43, 81–87` tetap kosong |

---

## 7. Dekomposisi Slice (`F5.1`–`F5.6`) & Checklist Wajib Transisi Slice (`Gate-S`)

Urutan eksekusi wajib berurutan ketat sesuai `AGENTS.md` (*Strict Step & Phase Discipline*):
1. **`F5.1`** — Performance Profiling Instrumentation, Safe SSE Phase Status (`event: status`) Across 4 Clients & Benchmark Harness (`P2-13` / `D1`–`D3`, `D9`).
2. **`F5.2`** — Engineering Quality: `latest_analysis_message` (`LIMIT 1`), Incremental `sessions.rs` Extraction, & Spec Sync (`P2-15` / `D4`).
3. **`F5.3`** — Perbaikan 13 Kegagalan Pre-Existing `training/tests/test_uat_live_eval.py` + Guard `N5/H8` Monotonic `turn_index` (`D5`) → `pytest training/tests -q` **100% PASS**.
4. **`F5.4`** — 16-Turn Token Compaction Consistency Probe (`compaction.rs`, pola `A → B → A`) & Hardening Deterministik (`D6`).
5. **`F5.5`** — Penutupan & Disposisi 5 Item LOW Phase 4 (`F4-FINAL-L1`–`F4-FINAL-L5`) (`D7`).
6. **`F5.6`** — Full Verification, Fresh-Context Code Review (`APPROVED`), Laporan Konsolidasi `docs/audit/FINAL-REMEDIATION-REPORT.md` & State Close-Out (`D8`).

**Checklist Wajib Bersama Sebelum Setiap Transisi Slice (`Gate-S` — Wajib Dicatat Bukti Aktual Per Slice, Tidak Ditunda ke Close-Out):**
1. **Siklus TDD & LF:** RED (bukti gagal tercatat) → GREEN → REFACTOR → verifikasi akhiran `LF` (`0` `CRLF`) untuk setiap berkas baru/diubah.
2. **Rust Workspace & Live-PG (`lightvela-vm`):** `cargo fmt --all -- --check` (`0` diff), `cargo clippy --workspace --all-targets -- -D warnings` (`0` warnings), preflight `TRIAGE_TEST_DATABASE_URL` non-kosong pada isolated PostgreSQL + `cargo test --workspace -- --test-threads=1` (`100%` pass, `0` failed, `0` ignored), 5 focused guards (`secret_scrubber`, `input_scrub`, `asset_review_gate`, `zero_db_policy` `3/3`, `jev_redaction`), dan `cargo llvm-cov --workspace --fail-under-lines 80 -- --test-threads=1` (`>= 80%` lines).
3. **Security & Harness:** `gitleaks detect --source . --redact --no-banner` (`0` leaks) dan `100x verify status` (`2/2` holds).
4. **Evals & Training Pytest (`CI=1`):** `CI=1 node --test evals/tests/*.test.mjs`, `validate_cases.mjs` (`90` kasus + 3 hash F5 utuh), `validate_holdout.mjs` (`120` kasus), `check_holdout_isolation.mjs` (`overlap=0`), `validate_domain_pack.mjs`, `validate_ci.mjs .github/workflows/ci.yml`, `seed_fixtures.mjs --check`, `run_eval.mjs --mock` (`90/90`) & `--suite holdout --mock` (`120/120`, `release_pass=false`), dan `py -3 -m pytest training/tests -q` (pada `F5.1`–`F5.2` minimal `test_holdout_isolation.py` `2/2` + catat status pre-existing; **mulai `F5.3` s.d. `F5.6` wajib full `pytest training/tests -q` 100% PASS dengan `0` failed!**).
5. **Web Portal Gates (Wajib pada `F5.1`, `F5.5`, dan `F5.6` — setiap slice yang menyentuh `web/`):** `pnpm --dir web run typecheck`, `lint`, `test:cov`, `build` (di VM bila Windows host terkena esbuild `EPERM`), `check:bundle` (`<= 500_000` byte) + bukti ketat `largest_chunk_bytes < 500_000`, `check:offline`, dan Playwright E2E terisolasi/relevan (desktop + mobile `390px` + `@axe-core/playwright` `0` serious/critical).
6. **Bukti & Review Per Slice:** Diff review + adversarial audit (`0` error/HIGH/CRITICAL) + pencatatan keluaran aktual tiap perintah `Gate-S` di log progres slice sebelum membuka slice berikutnya.

---

## 8. Risiko, Rollback & Parameter Default untuk Gate 0 Owner

### 8.1 Risiko & Mitigasi
- **Risiko #1 — Buffered Internal Streaming Bocor ke Klien SSE (`F5.1`):** Dimigasi karena `BufferingTimingSink` hanya mencatat timestamp token pertama & mengakumulasi teks di memori tanpa memegang `TurnEmitter`, dan diuji khusus di `buffered_verified_turn_measures_real_llm_ttft_without_streaming_unverified_tokens` + `sse_emits_phase_status_events_in_order_without_exposing_unverified_draft`.
- **Risiko #2 — Key OTel Baru Diam-Diam Dibuang `telemetry.rs:203` (`F5.1`):** Dimigasi dengan daftar `ALLOWED_TELEMETRY_NUMERIC_KEYS` eksplisit dan tes unit `telemetry_allowlist_permits_numeric_perf_keys_and_blocks_raw_prompt_or_secret_keys`.
- **Risiko #3 — Ketidakcocokan Paritas `latest_analysis_message` vs `stored_analysis` Lama (`F5.2`):** Dimigasi dengan predikat SQL JSONB eksplisit atas `status`/`hits`/`gap` (dengan guard `jsonb_typeof`/`CASE` dan batas `i32`) + tie-break deterministik `(turn_index DESC, created_at DESC, message_id DESC)` (lihat `D4` untuk pengetatan predikat yang disengaja), dan parity test langsung terhadap implementasi lama pada `InMemory` dan live-PG.
- **Risiko #4 — Pelemahan Tak Sengaja pada `uat-live-eval.py` (`F5.3`):** Dimigasi dengan mengunci aturan bahwa `uat-live-eval.py` adalah sumber kebenaran; hanya menambah guard monotonisitas `N5/H8` + 4 tes negatif baru di `test_uat_live_eval.py`.
- **Risiko #5 — Ekspansi Digest Compaction Melampaui Context Window (`F5.4`):** Dimigasi dengan batas keras `<= 220` char per bullet, `MAX_DIGEST_BULLETS = 64`, dan verifikasi eksplisit `estimated_tokens_after < context_window_tokens` di `compaction_probe_test.rs`.

### 8.2 Strategi Rollback Terurut
- **0 Rollback Skema DB & 0 Aksi Owner:** Tidak ada migrasi SQL baru maupun mutasi data kurasi Owner.
- **Urutan Rollback Terbalik Ketat:** `F5.6` → `F5.5` → `F5.4` → `F5.3` → `F5.2` → `F5.1`.
  - **`F5.1` Client/Server Coordination:** Karena `web/src/lib/api/sse.ts`, `evals/providers/sse.mjs`, dan `uat-live-eval.py` mengabaikan event SSE tak dikenal secara aman, rollback backend atau frontend tidak menyebabkan crash, namun revert keduanya secara atomik disarankan agar indikator fase tetap konsisten.
- **Verifikasi Pasca-Rollback Wajib:** `cargo test --workspace -- --test-threads=1`, `CI=1 node --test evals/tests/*.test.mjs`, `py -3 -m pytest training/tests -q`, dan `pnpm --dir web run typecheck && pnpm --dir web run test:cov`.

### 8.3 Parameter Default untuk Konfirmasi Owner (Gate 0)
1. **Nama Event Fase SSE (`D2`):** `event: status` dengan payload `{ phase: "retrieving_sop" | "drafting_answer" | "verifying_grounding", label, turn_index }` (ephemeral progress indicator, bukan `notice` permanen).
2. **Konkurensi Benchmark `P2-13` (`D3`):** `cold_cache` vs `warm_cache` pada concurrency **`1 / 2 / 4`** dengan 4 kueri sintetis tetap (1 per segmen, 0 overlap holdout); target PRD (`p95 retrieval <= 800 ms`, `GPU TTFT <= 3.0 s`) tetap tidak berubah.
3. **Disposisi `F4-FINAL-L1..L5` (`D7`):** Perbaiki **`L1`–`L4`** di Slice `F5.5` dengan tes regresi konkret; **terima `L5`** (`assets.rs` `upsert_many` & `N5` `reindex_if_current` lock) dengan rasional terdokumentasi di `FINAL-REMEDIATION-REPORT.md`.
4. **Target Ekstraksi `sessions.rs` (`D4`, ruling Owner Audit A3):** Kriteria kelulusan **struktural** — satu helper bersama `execute_turn_retrieval` dipakai keempat cabang retrieval, `0` duplikasi `retrieval.for_turn(` di `sessions.rs`, `StoredAnalysis`/`parse_stored_analysis`/`select_turn_evidence` terekstrak ke `sessions_analysis.rs`, tanpa *big-bang rewrite* dan tanpa perubahan perilaku eksternal — **menggantikan** gerbang `>= 20%` LOC; angka LOC (`3.254` → `3.136` produksi, `-3,6%`) dicatat sebagai bukti pendukung saja.
5. **Nama Laporan Akhir Konsolidasi (`D8`):** `docs/audit/FINAL-REMEDIATION-REPORT.md` (selaras `REMEDIATION-ROADMAP.md:20`).
