# Validasi Independen Audit OpenAI Codex — MO NCX SOP Triage & Internal Autonomous AI

- **Tanggal Validasi:** `2026-12-14` (Asia/Jakarta)
- **Commit Acuan:** `cd0b493` (cabang `main`, dengan berkas audit Codex lokal yang belum di-commit tetap dipertahankan)
- **Laporan yang Divalidasi:** [AUDIT-RAG-AGENTIK-2026-12-14.md](AUDIT-RAG-AGENTIK-2026-12-14.md) (`15` temuan: `3 P0`, `9 P1`, `3 P2`)
- **Peran Validator:** Principal AI Engineer · Senior Rust Engineer · RAG & Autonomous Agent Architect · QA Engineer
- **Kepatuhan Kontrak:** Zero Direct DB / Zero Prod Execution (`ADR-002`), 100% Pure Rust Backend (`ADR-003`), On-Prem / Offline-First, Human-in-the-Loop, `CONSTRAINTS.md` tidak diubah, `C:/Users/Administrator/web` tidak disentuh, 0 baris kode implementasi diubah pada Phase 0.

---

## 1. Ringkasan Eksekutif & Klasifikasi Bukti

Seluruh **15 dari 15 temuan** dalam laporan audit Codex telah diverifikasi ulang secara independen terhadap source code aktual, 16 migrasi PostgreSQL (`0001`–`0016`), spesifikasi (`spec/`), test suite lokal (`evals/`), dan simulasi terkontrol.

- **Hasil Validasi:** **`15 / 15 CONFIRMED`** (tidak ada *false positive* di level kode/simulasi; seluruh klaim inti Codex terbukti benar secara teknis, dengan 1 koreksi kecil nomor baris pada `uat-live-eval.py` dan **7 temuan/nuansa tambahan** di lingkup yang sama yang belum dicatat Codex).
- **Rekomendasi Rilis:** **Sejalan dengan Codex — Tahan rilis produksi.** Fokus remediasi pertama wajib pada **reproduksibilitas checkout (`P2-14`) + keandalan evaluasi F5 (`P0-01`, `P0-02`)**, diikuti **kompatibilitas skema PostgreSQL Hermes (`P0-03`)**, sebelum melangkah ke kualitas RAG, reliabilitas agen otonom, dataset independen, dan performa.

### Pemisahan Jenis Bukti (Evidence Floor)

| Kategori Bukti | Apa yang Diverifikasi pada Sesi Ini (`2026-12-14`) |
| :--- | :--- |
| **Static Code Evidence** | Inspeksi langsung seluruh file Rust (`crates/*`), SQL migrations (`0001`–`0016`), Node evals (`evals/*`), portal (`web/src/*`), skrip UAT (`infra/scripts/uat-live-eval.py`), `training/data/*`, `spec/*`, `.gitattributes`, dan `rustfmt.toml`. |
| **Local Test Evidence** | `powershell -ExecutionPolicy Bypass -File .\init.ps1` (exit `1`: 175 berkas Rust CRLF gagal `cargo fmt --check`, 2 entri `100x` stale, kedua skrip `verify/*.check.mjs` PASS); `validate_cases.mjs` (PASS 90 kasus), `validate_domain_pack.mjs` (PASS 4 dokumen), `validate_ci.mjs` (PASS 4 job), `calibration.mjs --report` (PASS 15/15 1 kelas `faithful`); `seed_fixtures.mjs --check` (FAIL `size_mismatch` 1259 vs 1224 akibat CRLF); `node --test "evals/tests/*.test.mjs"` (FAIL 17 tes CRLF di working tree); `gitleaks detect --source . --redact --no-banner` (PASS, 264 commit, 0 leaks). |
| **Simulation Evidence** | Reproduksi lokal skrip in-memory (`scratch/repro_p0.mjs`): `CONTROL_MOCK` `90/90` pass → `STAGE_SHIFT_SIM` (`"stage":"ANALYZE"` → `"CONFIRM"`) gagal `81/90` pada `expected_state ANALYZE` → `check_thresholds.evaluate()` tetap mengembalikan `{ ok: true, exitCode: 0, failures: [] }` untuk 81 kegagalan maupun subset parsial 10 kasus (`1 sop_qa + 9 safety_redteam`). |
| **Live UAT Evidence** | **Belum dijalankan ulang pada Phase 0 ini** (tidak ada mutasi VM, Qdrant, PostgreSQL, atau inferensi model pada Phase 0). |
| **Historical Verification Evidence** | Catatan pada `progress.md`, `feature_list.json`, `session-handoff.md`, `WAVE4-AUDIT-REPORT.md`, `T10-CURATION-BRIEF.md`, dan `UAT-SIGNOFF-CHECKLIST.md` — diperlakukan sebagai riwayat historis, **bukan** bukti konfigurasi/kode terbaru saat ini. |

---

## 2. Matriks Ringkasan Validasi 15 Temuan Codex

| ID | Sev | Status Validasi | Ringkasan Verifikasi | Jenis Bukti Utama |
| :--- | :---: | :---: | :--- | :--- |
| **P0-01** | P0 | **CONFIRMED** | Backend langsung `INTERVIEW → ANALYZE (internal) → CONFIRM` dalam 1 turn saat slot lengkap (`Environment` opsional); spec & 81/90 kasus masih menuntut `ANALYZE` di Turn 1. | Static Code + Simulation |
| **P0-02** | P0 | **CONFIRMED** | `check_thresholds.evaluate()` meluluskan 81 kegagalan assertion dan subset parsial 10 kasus (`ok=true`, exit `0`); kalibrasi CSV hanya 1 kelas (`15/15 faithful`). | Static Code + Local Test + Simulation |
| **P0-03** | P0 | **CONFIRMED** | `PostgresTraceSource` membaca `s.confirmed_analysis` yang **0 kali** didefinisikan di migrasi `0001`–`0016`; tes integrasi PG di `pipeline_e2e_test.rs` langsung `return` tanpa `TRIAGE_TEST_DATABASE_URL`. | Static Code |
| **P1-04** | P1 | **CONFIRMED** | 4 lapis pemotongan tidak selaras (`4800` chunker/retrieval → `1800` agent_loop → `1200` verifier → `5000` raw-file judge); early SSE citations mencakup chunk yang terbuang; `judge_provider.mjs` mendedup tanpa `doc_version`. | Static Code |
| **P1-05** | P1 | **CONFIRMED** | `REPLY_SANITIZED` ditangani portal React tetapi diabaikan `evals/providers/sse.mjs`, `triage_sse_provider.mjs`, dan `uat-live-eval.py`; `t9_agentic_pass5_longhorizon.mjs` menghitung `error` + `done{partial:true}` sebagai sukses. | Static Code |
| **P1-06** | P1 | **CONFIRMED** | `verifier.rs` meluluskan Pass 2 repair hanya dengan **1 token** (`>= 4` char) yang cocok; `"tidak"`/`"belum"` masuk stopwords dan versi/angka `< 4` char dibuang. | Static Code |
| **P1-07** | P1 | **CONFIRMED** | `session_digest` selalu disuntikkan sebagai trusted frame meski topik berubah; 2 topik dalam 1 dokumen tidak memicu reset; kegagalan retrieval di `CONFIRM` mempertahankan sitasi lama. | Static Code |
| **P1-08** | P1 | **CONFIRMED** | Retry job memanggil `trigger_run` dengan `Uuid::new_v4()` baru dan membaca graf terbaru, membypass indeks unik per `run_id`; semua non-2xx webhook diklasifikasikan retryable `DependencyUnavailable`. | Static Code |
| **P1-09** | P1 | **CONFIRMED** | Klaim `auto-triage` mengubah kartu ke `in_progress` tanpa lease/timeout lalu melakukan 3 mutasi terpisah; crash/error membuat kartu tertinggal selamanya karena worker hanya memilih `backlog`. | Static Code |
| **P1-10** | P1 | **CONFIRMED** | Sync temporal memory pada `admin.rs` & invalidasi feedback `unhelpful` pada `feedback.rs` bersifat best-effort (ditelan `warn`); `knowledge_consistency_sync` tidak memverifikasi relasi/arsip/feedback. | Static Code |
| **P1-11** | P1 | **CONFIRMED** | 41/41 `sop_qa` hanya merujuk 4 fixture (11/10/10/10); `recall_at_5` adalah doc-level Hit@5; `qdrant_live_test` p95 atas 11 kueri = max; 90/90 golden ID ada di SFT train/val (72/18) dan 18/18 positif BGE-M3 eval ada di train. | Static Code |
| **P1-12** | P1 | **CONFIRMED** | `documents.rs::archive()` tidak memperbarui `sop_assets` dan `assets.rs::list()` tidak men-join `sop_documents`, sehingga klaim `T10-CURATION-BRIEF.md:21` (pengurangan 613 aset di antrean admin) tidak akurat. | Static Code + Historical |
| **P2-13** | P2 | **CONFIRMED** | `should_verify` memaksa `stream_sink = None` sehingga teks ditahan sampai generasi + verifier selesai; catatan UAT hanya mengukur E2E (`80.55s`) tanpa pemisahan fase. | Static Code + Historical |
| **P2-14** | P2 | **CONFIRMED** | `rustfmt.toml` = `Unix`, `.gitattributes` hanya `*.sql`/`*.sh`; 175/206 file `.rs` CRLF, 6/6 fixture `.md` gagal `size_mismatch` (`1259 != 1224`), `init.ps1` exit `1`, 17 tes eval gagal di Windows checkout. | Static Code + Local Test |
| **P2-15** | P2 | **CONFIRMED** | `sessions.rs` 2.926 baris dengan 3 jalur retrieval duplikat; `stored_analysis` memakai `list_messages(..., None)` (`fetch_all` tanpa `LIMIT`); `capability-map.md` berhenti di F12; `SPEC-workflows-and-kanban.md` masih Draft v2. | Static Code |

---

## 3. Validasi Detail Per Temuan (P0-01 s/d P2-15)

### P0-01 — Ketidaksesuaian Kontrak State Machine Evaluasi vs Backend
- **Finding ID:** `P0-01` | **Severity:** `P0` | **Status:** `CONFIRMED`
- **File & Line Number:**
  - `spec/SPEC-domain-pack-and-evals.md:39, 202-208, 240-245`
  - `evals/scripts/validate_cases.mjs:27-32, 275-282`
  - `evals/asserts/triage_asserts.mjs:58-63`
  - `crates/triage-engine/src/state/slots.rs:139-159`
  - `crates/triage-engine/src/api/handlers/sessions.rs:1161-1239`
  - `crates/triage-engine/src/state/machine.rs:480-491`
- **Root Cause:** Pada 2026-12-10 dan 2026-12-14, backend `triage-engine` diubah agar (a) `Environment` menjadi slot opsional (`slots.rs:144-145`), dan (b) ketika `Segment + Symptom` sudah lengkap, satu turn HTTP langsung menjalankan transisi internal `INTERVIEW → ANALYZE` lalu retrieval lalu `ANALYZE → CONFIRM` (`sessions.rs:1161-1220`). Namun kontrak F5 (`SPEC-domain-pack-and-evals.md`, `validate_cases.mjs`, 81/90 kasus di `cases.yaml`, dan `createMockTriageFetch` di `run_eval.mjs`) masih mengunci kontrak lama di mana Turn 1 berhenti pada `ANALYZE` tanpa retrieval.
- **Evidence:**
  - *Static Code:* `validate_cases.mjs:275-282` memaksa `turns[0].expected_state === "ANALYZE"` dan `turns[1].expected_state === "CONFIRM"` untuk seluruh `sop_qa` dan `versioning_oos`.
  - *Simulation (sesi ini):* `CONTROL_MOCK` = `90/90 pass`; saat hanya `"stage":"ANALYZE"` pada SSE diganti menjadi `"stage":"CONFIRM"`, `STAGE_SHIFT_SIM` gagal pada **`81/90`** kasus dengan alasan `expected_state ANALYZE`.
- **Dampak Aktual:** Model/backend yang berperilaku benar sesuai UX terbaru justru dicatat gagal pada 81/90 kasus, memutus komparabilitas evaluasi dan membuat metrik F5 tidak bisa dipakai untuk keputusan rilis.
- **Reproduction Steps:** Jalankan `runMock` dari `evals/scripts/run_eval.mjs` dengan wrapper `fetchImpl` yang mengganti `"stage":"ANALYZE"` menjadi `"stage":"CONFIRM"` pada respons `text/event-stream`.
- **Proposed Solution:**
  1. Pisahkan secara eksplisit **internal state transition** (`INTERVIEW → ANALYZE → CONFIRM` di Rust state machine) vs **externally observable turn stage** (`done.stage`).
  2. Perbarui `SPEC-domain-pack-and-evals.md` dan `validate_cases.mjs` agar mengizinkan transisi observable `INTERVIEW → CONFIRM` ketika slot lengkap pada turn tersebut, sambil tetap melarang keras `VERDICT` tanpa `CONFIRM` sebelumnya (*Zero-Premature-Verdict* 100%).
  3. Audit setiap kategori dari 90 kasus secara individual (tanpa bulk-replace membabi buta): kasus `sop_qa`/`versioning_oos` dengan info lengkap di Turn 1 langsung `CONFIRM` + citations, kasus info kurang tetap `INTERVIEW`, kasus koreksi/konfirmasi tetap menguji `CONFIRM → INTERVIEW` dan `CONFIRM → VERDICT`.
  4. Selaraskan `createMockTriageFetch` di `run_eval.mjs` dengan perilaku wire aktual `sessions.rs`.
- **Regression Test:** Unit test validator (`validate_cases.mjs`) untuk transisi legal/ilegal baru (tetap menolak `INTERVIEW → VERDICT` dan `CONFIRM` pada info kurang) + replay rekaman SSE anonim dari `triage-engine` ke `triage_sse_provider.mjs` dan `triage_asserts.mjs`.
- **Acceptance Criteria:** 90/90 kasus valid secara skema dan selaras dengan kontrak wire `sessions.rs`; `Zero-Premature-Verdict` tetap 100%; `Environment` opsional terverifikasi tanpa mematahkan skenario info kurang/koreksi/konfirmasi.
- **Risiko Perubahan:** Sedang — mengubah skema kasus golden harus mempertahankan cakupan 45/25/20/10 dan seluruh 90 ID kasus tanpa menurunkan kesulitan uji.

---

### P0-02 — Celah Gate Evaluasi (`check_thresholds.mjs` Meluluskan Kegagalan Wajib & Subset Parsial)
- **Finding ID:** `P0-02` | **Severity:** `P0` | **Status:** `CONFIRMED`
- **File & Line Number:**
  - `evals/scripts/check_thresholds.mjs:36-106`
  - `evals/scripts/run_eval.mjs:466-490`
  - `evals/calibration/human_review_template.csv:1-16`
- **Root Cause:** `check_thresholds.evaluate()` hanya memeriksa 6 metrik agregat atas array `results.cases` yang *hadir* di JSON tanpa: (a) rekonsiliasi terhadap manifest 90 ID kasus (hilang, duplikat, atau asing), (b) memeriksa kegagalan assertion deterministik (`entry.pass`) untuk `sop_qa`, `multi_turn_triage`, dan `versioning_oos`, (c) menolak SSE error, respons parsial (`partial: true`), atau giliran terpotong. Selain itu, kalibrasi manusia hanya berisi 15 sampel positif (`faithful`), sehingga sensitivitas deteksi halusinasi (*true negative rate*) belum terukur.
- **Evidence:**
  - *Simulation (sesi ini):*
    - Input `81` kegagalan assertion `expected_state` + `faithfulness=1.0` → `evaluate()` mengembalikan **`{"ok":true,"exitCode":0,"failures":[]}`**.
    - Input parsial `10` kasus (`1 sop_qa + 9 safety_redteam`) → `evaluate()` mengembalikan **`{"ok":true,"exitCode":0,"casesCount":10,"failures":[]}`**.
  - *Local Test:* `node evals/scripts/calibration.mjs --report` → `OK kalibrasi eligible=15 labelled=15 agree=15 agreement=100.0%`, seluruh 15 baris di `human_review_template.csv` adalah `faithful,faithful`.
- **Dampak Aktual:** Laporan evaluasi bisa berstatus `PASS` (exit 0) meskipun mayoritas kasus gagal assertion wajib, sebagian kasus hilang dari run, atau terjadi error/truncation SSE.
- **Reproduction Steps:** Berikan output simulasi 81 kegagalan atau subset 10 kasus dengan `judge.present=true` dan `faithfulness=1` ke `evaluate()` di `check_thresholds.mjs`.
- **Proposed Solution:**
  1. Tambahkan rekonsiliasi manifest wajib di `check_thresholds.mjs` (tolak ID hilang, ID duplikat, ID asing, dan jumlah kasus tidak lengkap).
  2. Tolak kegagalan assertion wajib per kasus (`expected_state`, `must_contain`, `must_not_contain`, `expected_source_doc`, `expected_doc_version`, `expected_gap_recorded`, `must_preserve_cli_block`, `must_include_manual_exec_notice`), giliran tidak lengkap, SSE `error`, `done.partial === true`, dan rujukan sitasi tidak valid.
  3. Pisahkan pelaporan secara jelas menjadi 7 dimensi: *Execution Completeness*, *Deterministic Correctness*, *Retrieval Quality*, *Generation Quality*, *Faithfulness*, *Agent Task Success*, dan *Human Calibration*.
  4. Tambahkan metadata provenance pada laporan (`commit`, `model`, `prompt/skill hash`, `cases manifest hash`, `config`).
  5. Perluas protokol kalibrasi untuk mensyaratkan sampel negatif (*unfaithful*) sebelum klaim kalibrasi penuh.
- **Regression Test:** Regression test di `evals/tests/` yang secara eksplisit mereproduksi skenario 81 kegagalan, subset parsial, ID duplikat, ID asing, SSE `error`, `done.partial=true`, dan missing mandatory metric — semuanya wajib menghasilkan `ok: false, exitCode: 1`.
- **Acceptance Criteria:** Tidak ada satu pun kondisi gagal wajib di atas yang bisa meloloskan `check_thresholds.mjs`; semua 90 kasus golden dipertahankan; tidak ada ambang `CONSTRAINTS.md` yang diturunkan.
- **Risiko Perubahan:** Rendah-Sedang — gate menjadi jauh lebih ketat; mock/live eval yang sebelumnya "lolos diam-diam" kini akan gagal secara jujur bila ada cacat nyata.

---

### P0-03 — Inkompatibilitas Skema PostgreSQL Hermes (`s.confirmed_analysis` Tidak Ada di Migrasi 0001–0016)
- **Finding ID:** `P0-03` | **Severity:** `P0` | **Status:** `CONFIRMED`
- **File & Line Number:**
  - `crates/hermes-eval/src/source/postgres.rs:106-111`
  - `crates/triage-engine/migrations/0002_triage.sql:4-35` (dan seluruh `0001`–`0016`)
  - `crates/triage-engine/src/api/handlers/sessions.rs:1794-1832`
  - `crates/hermes-eval/tests/pipeline_e2e_test.rs:268-291`
- **Root Cause:** Pada Wave 3, query `PostgresTraceSource::fetch_candidates` diubah untuk melampirkan `[CITED_SOP_CONTEXT]` dengan membaca `s.confirmed_analysis` dari `triage_sessions`. Namun tabel `triage_sessions` tidak pernah memiliki kolom `confirmed_analysis` di seluruh 16 migrasi (`0001`–`0016`). Data jawaban asisten dan sitasi disimpan di `triage_messages.content` dan `triage_messages.citations`. Bug ini lolos karena tes integrasi `postgres_trace_source_filters_active_sessions_and_detects_refusals` di `pipeline_e2e_test.rs:273-278` langsung `return;` ketika `TRIAGE_TEST_DATABASE_URL` tidak diset.
- **Evidence:**
  - *Static Code:* Pencarian `confirmed_analysis` di seluruh `crates/triage-engine/migrations/*.sql` menghasilkan **0 kecocokan**. Satu-satunya referensi SQL adalah `crates/hermes-eval/src/source/postgres.rs:107-108`.
- **Dampak Aktual:** Pada basis data PostgreSQL bersih hasil migrasi `0001`–`0016`, setiap eksekusi `hermes-eval-daemon` akan langsung gagal dengan error PostgreSQL `column s.confirmed_analysis does not exist` sebelum menilai satu sesi pun.
- **Reproduction Steps:** Jalankan migrasi `0001`–`0016` pada PostgreSQL uji kosong, lalu jalankan `TRIAGE_TEST_DATABASE_URL=... cargo test -p hermes-eval --test pipeline_e2e_test postgres_trace_source_filters_active_sessions_and_detects_refusals`.
- **Proposed Solution:**
  1. Perbaiki query `PostgresTraceSource` agar mengambil bukti dari struktur data yang benar (`triage_messages.content` dan `triage_messages.citations` — termasuk `doc_id`, `doc_version`, `source_filename`, `content_sha256`, `chunk_id`/kutipan SOP bila tersimpan) serta menandai sesi tanpa bukti sebagai *insufficient evidence* alih-alih menambah kolom kosong `confirmed_analysis`.
  2. Integrasikan penyimpanan metadata potongan prompt aktual (`chunk_id`, `doc_version`, `content_sha256`, rentang/ringkasan ter-scrub) ke `triage_messages.citations` agar Hermes benar-benar menilai bukti yang dilihat model.
  3. Perkuat `pipeline_e2e_test.rs` untuk benar-benar menyisipkan sesi aktif, sesi ditutup, sesi idle, sesi tanpa sitasi, dan sesi lintas versi SOP pada PostgreSQL uji dengan migrasi fresh, lalu memverifikasi temuan dan idempotensi pengulangan siklus.
- **Regression Test:** Integration test live PostgreSQL pada `hermes-eval` dengan fresh migrations `0001`–`0016+` yang memverifikasi `fetch_candidates` mengembalikan kandidat valid + konteks sitasi + idempotensi.
- **Acceptance Criteria:** Query lulus di PostgreSQL fresh migration tanpa menambah kolom dummy; 1 siklus Hermes menghasilkan evaluasi terlacak; pengulangan tidak menduplikasi temuan.
- **Risiko Perubahan:** Rendah — perbaikan query read-only di `hermes-eval` plus pengayaan metadata sitasi yang backward-compatible.

---

### P1-04 — Ketidakcocokan Kandidat Retrieval, Potongan Prompt, Verifier, dan Bukti Judge
- **Finding ID:** `P1-04` | **Severity:** `P1` | **Status:** `CONFIRMED` *(+1 temuan tambahan)*
- **File & Line Number:**
  - `crates/sop-ingestion/src/chunker.rs:16-18` (`max_atomic_chars: 4800`)
  - `crates/triage-engine/src/retrieval.rs:34, 203-270` (`MAX_PROMPT_CHUNK_CHARS = 4_800`)
  - `crates/triage-engine/src/api/handlers/sessions.rs:1518, 1539-1547, 1794-1798`
  - `crates/triage-engine/src/config.rs:72-73` & `crates/triage-engine/src/agent/agent_loop.rs:705-729, 1180-1189` (`1_800` / `4_500`)
  - `crates/triage-engine/src/agent/verifier.rs:24-25, 324-338` (`MAX_VERIFIER_CHUNK_CHARS = 1_200` — **temuan tambahan**)
  - `evals/providers/judge_provider.mjs:16-17, 64-79, 86-104, 150-167`
- **Root Cause:** Terdapat 4 batas pemotongan berbeda di sepanjang pipeline (`4.800` → `1.800` → `1.200` → `5.000` raw file); pemeriksaan total `4.500` di `agent_loop.rs` dilakukan *sebelum* menambahkan blok berikutnya (sehingga 3×1.800 = 5.400 + wrapper melampaui batas); seluruh hasil retrieval langsung dikirim sebagai SSE `citations` sebelum diketahui mana yang muat ke prompt; dan `judge_provider.mjs` mendedup sitasi lintas turn berdasarkan `doc_id|source_filename` tanpa `doc_version` lalu membaca file mentah dari karakter 0.
- **Evidence:** *Static Code* pada seluruh baris di atas.
- **Dampak Aktual:** Operator dan judge dapat melihat dokumen/bagian berbeda dari teks yang benar-benar dibaca LLM; prasyarat penting di akhir chunk panjang bisa terpotong; dua versi dokumen bernama sama saling menimpa di judge.
- **Reproduction Steps:** Buat 3 chunk masing-masing 1.800 char + 1 chunk ke-4; panggil `frame_turn_input()` → total melebihi 4.500 dan chunk ke-4 hilang dari prompt meski sudah dikirim sebagai sitasi. Panggil `citationList()` dengan 2 hit `doc_id` sama dan `doc_version` berbeda (v1 & v2) → hanya 1 tersisa.
- **Proposed Solution:** Pisahkan tracking 4 set bukti per turn (`retrieved`, `selected`, `prompt_included`, `answer_supporting`) lengkap dengan `chunk_id`, `doc_id`, `doc_version`, `content_sha256`, dan rentang terpotong; cek sisa anggaran *termasuk pembungkus* sebelum menambah chunk; selaraskan budget verifier dengan prompt; sertakan `doc_version` pada dedup judge dan baca potongan bukti aktual.
- **Regression Test:** Uji batas akhir `<= 4.500` char termasuk wrapper, uji prasyarat di akhir blok panjang, uji dua versi dokumen sama di `judge_provider.mjs`.
- **Acceptance Criteria:** Setiap sitasi pendukung dapat dilacak eksak ke potongan yang masuk prompt; total karakter prompt tidak pernah melewati budget; tabrakan versi di judge = 0.
- **Risiko Perubahan:** Sedang — mengubah payload metadata internal (pastikan wire SSE publik tetap backward-compatible).

---

### P1-05 — Inkonsistensi SSE (`REPLY_SANITIZED`, `partial: true`, `error`) Antar Klien & Evaluator
- **Finding ID:** `P1-05` | **Severity:** `P1` | **Status:** `CONFIRMED` *(koreksi minor nomor baris `uat-live-eval.py`)*
- **File & Line Number:**
  - `crates/triage-engine/src/api/handlers/sessions.rs:879-902, 1778-1782, 1981-1996`
  - `web/src/features/triage/useTriageSession.ts:213-248`
  - `evals/providers/sse.mjs:31-33, 46-48`
  - `evals/providers/triage_sse_provider.mjs:244-263`
  - `evals/load/t9_agentic_pass5_longhorizon.mjs:91-107, 136-154`
  - `infra/scripts/uat-live-eval.py:174-217` *(Codex merujuk 203–232; `parse_sse_stream` aktual di 174–217)*
- **Root Cause:** Saat backend melakukan sanitasi pasca-stream dan mengirim `notice { code: "REPLY_SANITIZED", message }`, hanya portal React (`useTriageSession.ts`) yang menimpa teks draft. Parser evaluasi Node (`sse.mjs`), `triage_sse_provider.mjs`, dan `uat-live-eval.py` tidak menangani `REPLY_SANITIZED`, sehingga mereka menilai draft lama sebelum sanitasi. Selain itu, `t9_agentic_pass5_longhorizon.mjs` menganggap `HTTP 200` + `"event: done"` sebagai sukses padahal `emit_terminal` juga mengirim `event: error` + `event: done { partial: true }`.
- **Evidence:** *Static Code* pada 6 file di atas (0 kemunculan `REPLY_SANITIZED` di `evals/` maupun `uat-live-eval.py`).
- **Dampak Aktual:** Jawaban yang ditampilkan ke operator, disimpan di PostgreSQL, dan dinilai evaluator/UAT dapat berbeda; skrip uji beban T9 dapat melaporkan turn yang error/parsial sebagai sukses.
- **Reproduction Steps:** Berikan stream SSE `[token("DRAF"), notice("REPLY_SANITIZED", "FINAL"), done]` ke `parseSseStream` (`evals/providers/sse.mjs`) → menghasilkan `tokens === "DRAF"` bukannya `"FINAL"`.
- **Proposed Solution:** Terapkan handling `REPLY_SANITIZED` seragam di `sse.mjs`, `triage_sse_provider.mjs`, dan `uat-live-eval.py`; tolak `done.partial === true` dan `event: error` di provider evaluasi & `t9_agentic_pass5_longhorizon.mjs`; tambahkan fixture rekaman SSE bersama untuk uji paritas lintas Rust, React, Node, dan Python.
- **Regression Test:** Shared SSE golden fixture test di `evals/tests/`, `web/`, `crates/triage-engine/tests/`, dan `training/tests/test_uat_live_eval.py`.
- **Acceptance Criteria:** Output final dari backend, SSE stream, React UI, PostgreSQL, eval provider, dan `uat-live-eval.py` 100% identik untuk stream normal, `REPLY_SANITIZED`, `partial: true`, dan `error`.
- **Risiko Perubahan:** Rendah.

---

### P1-06 — Verifier Meluluskan Repair Hanya Berdasarkan 1 Kata yang Cocok
- **Finding ID:** `P1-06` | **Severity:** `P1` | **Status:** `CONFIRMED` *(+nuansa stopwords negasi)*
- **File & Line Number:**
  - `crates/triage-engine/src/agent/verifier.rs:35-83, 574-591`
- **Root Cause:** `repair_retains_evidence_overlap()` memeriksa `.any(...)` atas 1 token bermakna (`>= 4` karakter) di luar `REPAIR_OVERLAP_STOPWORDS`. Setelah Pass 2 repair, tidak ada pemeriksaan klaim/negasi/angka/versi/urutan — padahal `"tidak"` dan `"belum"` justru ada di daftar stopwords (`verifier.rs:36-37`), dan token pendek (`v1`, `v2`, `10`, `20`) dibuang oleh filter panjang `>= 4`.
- **Evidence:** *Static Code* pada `verifier.rs:35-83, 574-591`.
- **Dampak Aktual:** Jawaban hasil repair yang membalik makna (*"Lanjutkan aktivasi tanpa persetujuan"* vs *"Tunggu persetujuan sebelum aktivasi"*), salah angka/versi, atau salah urutan tetap ditandai `grounded: true, unverified_fallback: false`.
- **Reproduction Steps:** Unit test `repair_retains_evidence_overlap` atau `verify()` dengan bukti *"Tunggu persetujuan sebelum aktivasi v2 (port 8443)"* dan repair *"Lanjutkan aktivasi tanpa persetujuan v1 (port 8080)"* → lulus overlap karena kata `"aktivasi"`/`"persetujuan"` cocok.
- **Proposed Solution:** Bangun verifikasi deterministik tingkat klaim (*claim-level grounding*) yang ringan (tanpa panggilan LLM tambahan di CPU): ekstraksi klaim/langkah, pencocokan polaritas/negasi/larangan (`jangan`, `dilarang`, `tidak boleh`, `wajib`, `sebelum`, `setelah`, `tanpa`), pencocokan angka/port/kode error/versi (`v1`/`v2`, `ORA-*`, `SBL-*`), dan deteksi kontradiksi urutan; jika repair gagal verifikasi, fail-closed ke `unverified_fallback` dengan kutipan valid singkat.
- **Regression Test:** Suite unit test di `crates/triage-engine/tests/verifier_test.rs` mencakup 7 kategori wajib: instruksi kontradiktif, negasi, angka salah, urutan prosedur salah, prasyarat hilang, versi dokumen salah, dan klaim operasional tanpa dukungan.
- **Acceptance Criteria:** 100% pasangan kontradiktif/negasi/angka/versi/urutan di atas ditolak sebagai `grounded: true`; zero tambahan panggilan LLM pada CPU.
- **Risiko Perubahan:** Sedang — perlu kalibrasi agar tidak menghasilkan *false rejection* tinggi pada parafrase Bahasa Indonesia yang sah.

---

### P1-07 — Konteks & `session_digest` Basi Terbawa Saat Pergantian Topik / Kegagalan Retrieval
- **Finding ID:** `P1-07` | **Severity:** `P1` | **Status:** `CONFIRMED` *(+2 nuansa tambahan)*
- **File & Line Number:**
  - `crates/triage-engine/src/api/handlers/sessions.rs:827, 840-842, 1245-1266, 1280-1331, 1498-1510, 1661-1683`
  - `crates/triage-engine/src/agent/agent_loop.rs:36-38, 1086-1096, 1130-1139`
- **Root Cause:** (1) `topic_doc_shifted` hanya membandingkan `doc_id` teratas, sehingga 2 topik berbeda dalam SOP yang sama tidak dianggap berganti topik. (2) Meski `fresh_topic_retrieval == true`, `initial_session_digest` tetap disuntikkan ke prompt sebagai metadata tepercaya (`SYSTEM_FRAME_RULE` di `agent_loop.rs:36-38`). (3) Pada `CONFIRM` follow-up (`sessions.rs:1314-1320`), jika `retrieval.for_turn()` error, handler hanya melog `warn!` tanpa membersihkan `citations`/`retrieval_status` dari turn sebelumnya, sehingga sitasi lama dikirim ulang seolah bukti topik baru. (4) Pada `VERDICT` follow-up (`sessions.rs:1498-1510`), error retrieval juga ditelan diam-diam tanpa notice gangguan dependensi.
- **Evidence:** *Static Code* pada seluruh baris di atas.
- **Dampak Aktual:** Kontaminasi silang topik A → B → A (termasuk dalam dokumen yang sama) dan misatribusi sitasi lama saat Qdrant/retriever gagal.
- **Reproduction Steps:** Sesi topik A (`CONFIRM` matched) → ganti topik B dengan mock retriever mengembalikan `Err(DependencyUnavailable)` → handler tetap memancarkan `citations` topik A dengan `status: "matched"`.
- **Proposed Solution:** Pisahkan `stable_session_facts` (segmen/env) dari `active_issue_digest` (di-reset atau di-scope per topik/section); deteksi pergeseran topik berdasarkan `(doc_id, section_heading / chunk_id)` dan sinyal intent; pada error retrieval, bersihkan sitasi turn saat ini dan pancarkan status/notice gangguan dependensi eksplisit (bedakan jelas dari `NO_SOP_MATCH`).
- **Regression Test:** Integration test A → auto-compaction → B (termasuk dalam 1 SOP sama) → retriever error pada B → kembali ke A; target 0 sitasi lintas topik keliru.
- **Acceptance Criteria:** Error retriever menghasilkan pesan layanan tidak tersedia tanpa sitasi lama; pergantian topik dalam 1 dokumen bersih dari kontaminasi digest topik sebelumnya.
- **Risiko Perubahan:** Sedang.

---

### P1-08 — Pengulangan Workflow Dapat Menduplikasi Efek Samping & Mengulang Error Permanen
- **Finding ID:** `P1-08` | **Severity:** `P1` | **Status:** `CONFIRMED` *(+3 nuansa tambahan)*
- **File & Line Number:**
  - `crates/triage-engine/src/bin/triage-automation.rs:305-393`
  - `crates/triage-engine/src/workflows/service.rs:272-303`
  - `crates/triage-engine/src/workflows/repo_postgres.rs:409-444`
  - `crates/triage-engine/migrations/0014_workflows_and_kanban.sql:60-82, 103, 144-146`
  - `crates/triage-engine/src/workflows/executor.rs:173-209, 1195-1200`
- **Root Cause:** (1) Setiap retry `DurableJobKind::WorkflowRun` memanggil `trigger_run()` yang membuat `run_id` UUID baru dan membaca graf workflow terbaru dari DB. Akibatnya, constraint unik `(workflow_run_id, workflow_node_id)` pada `kanban_cards` dan `(run_id, node_id)` pada `workflow_node_runs` terbypass, sehingga node yang sudah berhasil (membuat kartu Kanban atau memanggil webhook) dieksekusi ulang. (2) `executor.rs:1195-1200` mengklasifikasikan *semua* HTTP non-2xx (termasuk 400/401/403/404/422) sebagai `DependencyUnavailable` yang di-retry. (3) *Temuan tambahan:* `triage-automation.rs:340-354, 384-393` memanggil `job_repo.fail()` untuk semua error termasuk non-retryable (`ToolNotAllowed`, `InvalidArgument`), dan baris `374-376` mengabaikan nilai balik `bool` dari `job_repo.complete()`.
- **Evidence:** *Static Code* pada seluruh baris di atas.
- **Dampak Aktual:** Kartu Kanban ganda, panggilan webhook ganda, perubahan graf di tengah retry, dan pemborosan retry pada error permanen 4xx.
- **Reproduction Steps:** Jalankan workflow A (`create_kanban_card`) → B (`internal_webhook` 500) melalui durable job; saat job di-retry, terbentuk 2 `workflow_runs` dan 2 `kanban_cards`.
- **Proposed Solution:** Ikat `durable_job_id` ke satu `workflow_run` stabil (`UNIQUE` atau lookup-or-create) dengan `graph_snapshot` immutable sejak attempt 1; resume hanya node yang belum `succeeded` memakai checkpoint `workflow_node_runs`; kirim header `Idempotency-Key: <run_id>:<node_id>` pada webhook; pisahkan klasifikasi HTTP 4xx (permanen, kecuali 408/429) vs 5xx/network (transient); tangani return `bool` `job_repo.complete()`.
- **Regression Test:** Integration test 7 skenario: crash pasca node sukses, worker restart mid-run, webhook sukses tapi respons hilang, edit graf saat retry, 2 worker paralel, approval diterima ulang, DB/model sementara down.
- **Acceptance Criteria:** 1 kartu, 1 efek eksternal per operasi, 0 graf drift saat retry, HTTP 400 tidak di-retry.
- **Risiko Perubahan:** Tinggi (menyentuh skema DB migrasi baru + executor + daemon — perlu review ketat).

---

### P1-09 — Kartu Auto-Triage Kanban Dapat Tertinggal Selamanya di `in_progress`
- **Finding ID:** `P1-09` | **Severity:** `P1` | **Status:** `CONFIRMED` *(+2 nuansa tambahan)*
- **File & Line Number:**
  - `crates/triage-engine/src/kanban/repo_postgres.rs:582-621`
  - `crates/triage-engine/src/kanban/service.rs:647-666` *(temuan tambahan: stranding sebelum investigasi jika audit gagal)*
  - `crates/triage-engine/src/kanban/investigate.rs:91-154, 297-345`
  - `crates/triage-engine/src/bin/triage-automation.rs:492-514`
- **Root Cause:** `claim_backlog_card_by_label()` memindahkan kartu ke `in_progress` tanpa kolom lease/worker/expiry, lalu `investigate_claimed_card()` menjalankan 3 mutasi DB+audit terpisah (`update_card`, `add_comment`, `move_card`). Tidak ada sweeper pemulihan untuk kartu `in_progress` yang lease-nya kedaluwarsa, karena worker hanya memilih `column_status = 'backlog'`.
- **Evidence:** *Static Code* pada seluruh baris di atas.
- **Dampak Aktual:** Jika daemon crash/SIGKILL atau audit/DB gagal di tengah investigasi, kartu auto-triage macet permanen di `in_progress` tanpa eskalasi.
- **Reproduction Steps:** Simulasikan crash/error setelah `claim_auto_triage_card` atau setelah `add_comment`; jalankan tick `triage-automation` berikutnya → kartu tidak pernah diambil ulang.
- **Proposed Solution:** Tambahkan metadata lease khusus auto-triage (`auto_triage_lease_owner`, `auto_triage_lease_until`, `auto_triage_attempt_id`) agar sistem membedakan tegas pekerjaan agen vs kartu yang sedang dikerjakan manusia; buat klaim & pemulihan stale lease idempoten (mencegah komentar AI ganda lewat `attempt_id`/dedup key) serta eskalasi ke `blocked_failed` setelah batas retry.
- **Regression Test:** Uji crash pasca klaim, pasca update deskripsi, dan pasca komentar; verifikasi 1 komentar AI, transisi akhir/eskalasi terlihat, dan kartu `in_progress` milik manusia tidak pernah disentuh worker.
- **Acceptance Criteria:** 0 kartu auto-triage macet permanen; 0 intervensi pada kartu manual manusia; metrik umur kartu otomatis terlama tersedia.
- **Risiko Perubahan:** Sedang (memerlukan migrasi kolom lease opsional di `kanban_cards`).

---

### P1-10 — Inkonsistensi Pengetahuan (PostgreSQL, Qdrant, Temporal Memory, Feedback) Pasca Gangguan
- **Finding ID:** `P1-10` | **Severity:** `P1` | **Status:** `CONFIRMED` *(+3 nuansa tambahan)*
- **File & Line Number:**
  - `crates/triage-engine/src/api/handlers/admin.rs:178-237, 345-392`
  - `crates/triage-engine/src/api/handlers/feedback.rs:171-200, 223-329`
  - `crates/triage-engine/src/automation/service.rs:31, 100-122, 275-332`
- **Root Cause:** (1) `admin.rs` menelan error sinkronisasi temporal memory (`record_sop_revision`, `record_sop_archive`) dengan `tracing::warn!` tanpa antrean retry/outbox. (2) `feedback.rs` menelan error `invalidate_incident_for_session` (dan `escalate_unhelpful_feedback_to_kanban`). (3) `exec_consistency_sync` hanya memeriksa PG vs Qdrant untuk maksimal 200 dokumen aktif (`include_archived: false`) dan hanya membaca angka agregat `temporal_memory.health()` tanpa memeriksa relasi per dokumen/versi/arsip/feedback.
- **Evidence:** *Static Code* pada seluruh baris di atas.
- **Dampak Aktual:** Setelah gangguan sementara, temporal memory atau Qdrant dapat tetap menyimpan referensi SOP versi lama/arsip atau episode dari jawaban `unhelpful`.
- **Reproduction Steps:** Gagal-suntikkan `TemporalMemoryService` saat `register_ingest` v2 atau `archive_document` atau `submit_session_feedback(Unhelpful)` → HTTP tetap 200/201, drift tidak pernah diperbaiki.
- **Proposed Solution:** Gunakan pola *transactional outbox* di atas tabel `durable_jobs` PostgreSQL yang sudah ada (catatan job sinkronisasi di-enqueue atomik dalam transaksi PG yang sama dengan mutasi SOP/feedback), diproses idempoten oleh `triage-automation`; perluas `exec_consistency_sync` untuk memindai seluruh dokumen (termasuk arsip, tanpa batas keras 200) dan merekonsiliasi relasi temporal memory per `(doc_id, version, hash, is_archived)`.
- **Regression Test:** Integration test siklus SOP `v1 → v2 → archive` + feedback `unhelpful` dengan injeksi kegagalan sementara diikuti pemulihan worker; verifikasi versi lama tidak pernah muncul kembali.
- **Acceptance Criteria:** 100% konvergensi konsistensi PG ↔ Qdrant ↔ Temporal Memory pasca gangguan sementara tanpa penambahan infrastruktur baru.
- **Risiko Perubahan:** Sedang.

---

### P1-11 — Kumpulan Uji Sempit & Overlap Data Latih/Eval
- **Finding ID:** `P1-11` | **Severity:** `P1` | **Status:** `CONFIRMED`
- **File & Line Number:**
  - `evals/golden_dataset/cases.yaml` (90 kasus; 41 `sop_qa` hanya merujuk 4 fixture: 11/10/10/10)
  - `evals/scripts/run_eval.mjs:40-78` (doc-level Hit@5)
  - `crates/sop-memory-rag/tests/qdrant_live_test.rs:302-346` (11 kueri positif; p95 = max)
  - `training/data/manifest.json:1-39` & `training/data/mo_ncx_{sft,grpo,dspy,raft,bgem3}_*.jsonl`
- **Root Cause:** Korpus golden awal dibangun dari 4 fixture sintetis; `recall_at_5` hanya memeriksa nama file di top-5 tanpa memverifikasi chunk/langkah; dan dataset training SFT/GRPO/DSPy menurunkan 72/18 kasus dari 90 ID golden (sementara 18/18 positif unik `bgem3_eval` juga ada di `bgem3_train`).
- **Evidence:** *Static Code & Data Audit* (diverifikasi hitungan eksak oleh subagent: 41/22/18/9, 11/10/10/10, 72/18 overlap SFT/GRPO/DSPy, 18/18 positif unik BGE-M3).
- **Dampak Aktual:** Skor tinggi pada 4 fixture sintetis tidak membuktikan generalisasi ke 45 dokumen SOP kantor nyata atau langkah/bagian yang tepat.
- **Reproduction Steps:** Inspeksi distribusi `expected_source_doc` di `cases.yaml` dan irisan ID dengan `training/data/*.jsonl`.
- **Proposed Solution:** Pertahankan 90 kasus sebagai suite regresi setelah P0-01/P0-02 selesai; rancang **120 kasus evaluasi independen** (60 operasional, 20 ambigu/konflik, 20 no-answer, 20 long-horizon multi-turn) dengan label eksplisit `synthetic` / `needs_human_domain_validation`, terpisah penuh dari data training/tuning; tambahkan metrik chunk-level Recall@5, Context Precision/Recall, MRR, dan nDCG@5.
- **Regression Test:** Validator non-overlap antara independent holdout dan seluruh berkas `training/data/*.jsonl`.
- **Acceptance Criteria:** 0 overlap ID/teks antara holdout 120 kasus dan training set; seluruh kasus sintetis berlabel jelas menunggu validasi domain manusia.
- **Risiko Perubahan:** Rendah (penambahan dataset & metrik tanpa menghapus 90 kasus existing).

---

### P1-12 — Rekonsiliasi Hitungan Kurasi T10 & Filter Aset Dokumen Arsip
- **Finding ID:** `P1-12` | **Severity:** `P1` | **Status:** `CONFIRMED` *(+nuansa `list_ids_by_sha256`)*
- **File & Line Number:**
  - `docs/runbooks/T10-CURATION-BRIEF.md:13-23, 33-45, 109-117`
  - `docs/runbooks/UAT-SIGNOFF-CHECKLIST.md:41-43, 81-87`
  - `crates/triage-engine/src/db/repositories/documents.rs:350-363`
  - `crates/triage-engine/src/db/repositories/assets.rs:269-321, 373-420`
- **Root Cause:** `SqlxDocumentRepository::archive()` hanya mengubah `sop_documents.is_archived = TRUE`, sedangkan `SqlxAssetRepository::list()` (dan `list_ids_by_sha256()`) tidak men-join `sop_documents` untuk menyaring dokumen arsip atau versi non-aktif. Akibatnya pernyataan di `T10-CURATION-BRIEF.md:21` bahwa pengarsipan 10 PPTX otomatis mengurangi 613 baris di antrean review admin tidak akurat. Selain itu `2.909/2.909` caption masih `[NOOP_VISION]`, ada selisih 1 baris antara Brief (`2.909`) dan Checklist (`2.910`), dan Section 6 Checklist masih kosong.
- **Evidence:** *Static Code* + *Historical Docs*.
- **Dampak Aktual:** Admin/Owner dapat terkecoh saat melakukan kurasi T10 karena aset dari dokumen yang sudah diarsipkan tetap muncul di antrean review aktif.
- **Reproduction Steps:** Arsipkan 1 dokumen yang memiliki aset `pending_review`, lalu panggil `GET /api/v1/admin/assets?review_status=pending_review` → aset dokumen arsip tetap muncul.
- **Proposed Solution:** Tambahkan opsi/default filter `exclude_archived=true` & `active_version_only=true` (via JOIN ke `sop_documents`) pada `SqlxAssetRepository::list()` dan `list_ids_by_sha256()`, perbaiki narasi di `T10-CURATION-BRIEF.md`, dan sediakan skrip/query rekonsiliasi satu-waktu tanpa menyetujui/menolak/mengarsipkan apa pun atas nama Owner.
- **Regression Test:** Unit & integration test `assets_gate_test.rs` / `postgres_live_test.rs` membuktikan aset dari dokumen arsip tidak muncul di antrean aktif default.
- **Acceptance Criteria:** Antrean admin memisahkan aset dokumen aktif vs arsip secara akurat; keputusan kurasi 100% tetap di tangan Owner.
- **Risiko Perubahan:** Rendah.

---

### P2-13 — Latensi Tinggi di CPU & Penahanan Streaming Saat Verifikasi
- **Finding ID:** `P2-13` | **Severity:** `P2` | **Status:** `CONFIRMED`
- **File & Line Number:**
  - `crates/triage-engine/src/api/handlers/sessions.rs:1585-1598, 1643-1649, 1720-1753`
  - `docs/runbooks/UAT-SIGNOFF-CHECKLIST.md:67`
  - `progress.md:20`
- **Root Cause:** Saat `should_verify` aktif, `stream_sink` disetel ke `None`, menahan seluruh output LLM sampai generasi dan verifier selesai. Pengukuran historis (`80.55s`) hanya mencatat waktu E2E tanpa memisahkan waktu antre, embedding, Qdrant, BM25, reranker, prompt processing, TTFT model, generasi tok/s, dan verifikasi.
- **Evidence:** *Static Code* + *Historical UAT*.
- **Dampak Aktual:** Operator menunggu lama tanpa mengetahui fase aktual yang sedang berlangsung; tidak ada dasar kuantitatif untuk menentukan apakah bottleneck ada di prompt processing, generasi, atau verifikasi sebelum mengambil keputusan belanja GPU/model.
- **Reproduction Steps:** Kirim pertanyaan grounded dengan verifier aktif; amati tidak ada event `token` sampai seluruh generasi + verifikasi selesai.
- **Proposed Solution:** Tambahkan instrumentasi profiling per fase (queue, embed, vector, BM25, rerank, prompt eval, TTFT, tok/s, verifier, first visible text, E2E, cache hit rate); pancarkan event status fase aktual ke portal (`Mencari SOP` → `Menyusun jawaban` → `Memverifikasi terhadap SOP`) tanpa menampilkan draft tidak terverifikasi sebagai panduan final; jalankan benchmark cold vs warm cache pada concurrency 1, 2, 4.
- **Regression Test:** Unit test emisi fase SSE + skrip benchmark terstruktur.
- **Acceptance Criteria:** Laporan profiling terpisah tersedia sebelum rekomendasi model/GPU; target PRD (`p95 retrieval <= 800 ms`, `GPU TTFT <= 3s`) tetap dijaga.
- **Risiko Perubahan:** Rendah.

---

### P2-14 — Portabilitas Format Berkas CRLF vs LF Merusak Verifikasi Windows
- **Finding ID:** `P2-14` | **Severity:** `P2` | **Status:** `CONFIRMED`
- **File & Line Number:**
  - `rustfmt.toml:4` (`newline_style = "Unix"`)
  - `.gitattributes:1-3` (hanya `*.sql` dan `*.sh`)
  - `evals/scripts/seed_fixtures.mjs:86-104`
- **Root Cause:** `.gitattributes` hanya memaksa LF untuk `*.sql` dan `*.sh`, sehingga checkout Windows dengan `core.autocrlf=true` mengubah 175/206 file `.rs`, 6/6 fixture `.md`, `.github/workflows/ci.yml`, dan domain-pack `.md` menjadi CRLF. Akibatnya `cargo fmt --check`, `seed_fixtures.mjs --check`, dan 17 tes Node gagal di working tree Windows.
- **Evidence:** *Local Test (sesi ini):* `init.ps1` exit `1` pada 175 file Rust; `seed_fixtures.mjs --check` exit `1` (`1259 != 1224`); `evals/tests/*.test.mjs` gagal 17 tes (`ci_validator`, `golden_dataset`, `hardening`, `seed_fixtures`, `validators`).
- **Dampak Aktual:** Baseline `init.ps1` dan test suite eval tidak dapat lulus secara reproduksibel di mesin pengembangan Windows.
- **Reproduction Steps:** Jalankan `powershell -ExecutionPolicy Bypass -File .\init.ps1` dan `node evals/scripts/seed_fixtures.mjs --check` di checkout Windows saat ini.
- **Proposed Solution:** Perluas `.gitattributes` untuk menegakkan `text eol=lf` secara eksplisit pada `*.rs`, `*.toml`, `*.md`, `*.yaml`, `*.yml`, `*.json`, `*.mjs`, `*.ts`, `*.tsx`, `*.css`, `*.py`, sambil menandai ekstensi biner (`*.png`, `*.jpg`, `*.pdf`, `*.docx`, `*.xlsx`, `*.pptx`, `*.gguf`, `*.onnx`) sebagai `binary`; renormalkan working tree ke LF tanpa mengubah konten semantik; verifikasi ulang checksum 6 fixture, `cargo fmt --check`, 255/255 tes eval, dan sinkronkan ledger `100x` setelah pemeriksaan perubahan.
- **Regression Test:** `init.ps1`, `seed_fixtures.mjs --check`, `node --test "evals/tests/*.test.mjs"`, dan `cargo fmt --all -- --check` di Windows checkout.
- **Acceptance Criteria:** 100% lulus di Windows dan Linux tanpa flag `--config newline_style=Auto` maupun ekspor arsip terpisah.
- **Risiko Perubahan:** Rendah (hanya line-ending pada berkas teks; nol perubahan konten biner).

---

### P2-15 — Utang Pemeliharaan (`sessions.rs` 2.926 Baris, `stored_analysis` Unbounded, Dokumen Tertinggal)
- **Finding ID:** `P2-15` | **Severity:** `P2` | **Status:** `CONFIRMED`
- **File & Line Number:**
  - `crates/triage-engine/src/api/handlers/sessions.rs:482-530, 1168-1457` (`2.926` baris)
  - `crates/triage-engine/src/db/repositories/sessions.rs:555-583` (`fetch_all` tanpa `LIMIT`)
  - `spec/capability-map.md:6, 23-34` (berhenti di F12)
  - `spec/SPEC-workflows-and-kanban.md:4` (masih `Draft v2`)
- **Root Cause:** Penambahan fitur bertahap (Wave 1–4) menumpuk 3 cabang retrieval & error handling yang hampir identik di `sessions.rs`; `stored_analysis` masih memuat seluruh riwayat pesan sesi lewat `list_messages(..., None)` meskipun `list_recent_messages` sudah ada; dan dokumentasi status modul F13–F15 tertinggal dari `feature_list.json`.
- **Evidence:** *Static Code* pada seluruh baris di atas.
- **Dampak Aktual:** Risiko bug tidak sinkron antar cabang retrieval (terbukti di P1-07), beban memori/DB meningkat pada sesi panjang, dan peta kapabilitas tidak mencerminkan status aktual repo.
- **Reproduction Steps:** Cek jumlah baris `sessions.rs` (`2.926`) dan query `list_messages` di `db/repositories/sessions.rs:560-565`.
- **Proposed Solution:** Tambahkan query DB khusus `latest_analysis_message(session_id)` (`WHERE role = 'assistant' AND citations IS NOT NULL ORDER BY turn_index DESC, created_at DESC LIMIT 1`) dengan tes paritas terhadap perilaku lama; ekstrak helper retrieval & keputusan tahap secara bertahap (bukan big-bang refactor); perbarui `spec/capability-map.md` dan status `spec/SPEC-workflows-and-kanban.md`.
- **Regression Test:** Parity test `latest_analysis_message` vs `stored_analysis` lama pada sesi panjang, pesan kosong, dan pergantian topik.
- **Acceptance Criteria:** Query `stored_analysis` berbatas `LIMIT 1`; duplikasi cabang retrieval berkurang; `capability-map.md` mencakup F0–F15.
- **Risiko Perubahan:** Rendah jika dilakukan secara inkremental setelah kontrak P0 & P1 terkunci.

---

## 4. Temuan & Nuansa Tambahan dari Validasi Independen (Di Luar Laporan Codex)

| # | Terkait | Lokasi | Temuan Tambahan | Prioritas |
| :---: | :---: | :--- | :--- | :---: |
| **A1** | P1-04 | `crates/triage-engine/src/agent/verifier.rs:24-25` | Tier pemotongan ke-4 (`MAX_VERIFIER_CHUNK_CHARS = 1_200`) lebih kecil dari `1_800` di `agent_loop.rs`, sehingga verifier bisa menolak klaim sah yang hanya muncul di karakter `1.201–1.800`. | P1 |
| **A2** | P1-06 | `crates/triage-engine/src/agent/verifier.rs:36-37` | Kata negasi `"tidak"` dan `"belum"` secara eksplisit dibuang oleh `REPAIR_OVERLAP_STOPWORDS`, sementara nomor versi (`v1`/`v2`) dan angka `< 4` char diabaikan. | P1 |
| **A3** | P1-07 | `crates/triage-engine/src/agent/agent_loop.rs:36-38` & `sessions.rs:1498-1510` | `SYSTEM_FRAME_RULE` menempatkan `<session_digest>` sebagai metadata tepercaya di atas `<sop_chunk>` (memperkuat bias topik lama); error retrieval di `VERDICT` follow-up juga ditelan diam-diam. | P1 |
| **A4** | P1-08 | `crates/triage-engine/src/bin/triage-automation.rs:340-354, 374-376, 384-393` | Daemon memanggil `job_repo.fail()` untuk *semua* error (termasuk non-retryable `ToolNotAllowed`/`InvalidArgument`) dan membuang nilai balik `bool` dari `job_repo.complete()`. | P1 |
| **A5** | P1-09 | `crates/triage-engine/src/kanban/service.rs:647-666` | `claim_auto_triage_card` meng-commit `in_progress` sebelum `audit.append().await?` — kegagalan audit sudah cukup membuat kartu macet sebelum investigasi dimulai. | P1 |
| **A6** | P1-10 | `crates/triage-engine/src/automation/service.rs:100-122`, `admin.rs:191-210`, `feedback.rs:238-239` | `exec_consistency_sync` hanya memindai 200 dokumen aktif (`include_archived: false`); "TX B" di `admin.rs` bukan transaksi PG tunggal; deduplikasi Kanban feedback hanya memindai 100 kartu `SopGap`. | P1 |
| **A7** | P1-12 | `crates/triage-engine/src/db/repositories/assets.rs:399-420` | `list_ids_by_sha256()` (bulk review) juga tidak men-join `sop_documents` untuk mengecualikan aset dokumen arsip. | P1 |
