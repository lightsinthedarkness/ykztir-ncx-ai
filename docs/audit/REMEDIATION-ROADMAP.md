# Roadmap Remediasi Audit RAG & Agen Otonom — MO NCX (`ykztir-ncx-ai`)

- **Tanggal Penyusunan:** `2026-12-14` (Asia/Jakarta)
- **Dasar Validasi:** [CODEX-INDEPENDENT-VALIDATION.md](CODEX-INDEPENDENT-VALIDATION.md) (`15/15` temuan Codex `CONFIRMED` + `7` temuan tambahan `A1`–`A7`)
- **Acuan Kontrak:** [AGENTS.md](../../AGENTS.md), [CONSTRAINTS.md](../../CONSTRAINTS.md), [DESIGN.md](../../DESIGN.md), [PRD.md](../../PRD.md), `ADR-001`–`ADR-003`
- **Aturan Eksekusi:** Satu lingkup aktif dalam satu waktu; *Spec → Plan → Todo → Approval → TDD RED → GREEN → Refactor → Independent Review → Verification* tanpa melompati tahap atau menurunkan threshold.

---

## 1. Urutan Fase Remediasi (Berbasis Severity, Dependency, Risiko & Manfaat)

| Fase | Lingkup & Temuan | Alasan Urutan (Dependency & Risiko) | Gate Kelulusan Sebelum Lanjut |
| :--- | :--- | :--- | :--- |
| **Phase 0** *(Selesai)* | Validasi Independen 15 Temuan + Baseline Check | Memastikan akar masalah berbasis bukti kode & simulasi sebelum menyentuh satu baris kode pun. | `CODEX-INDEPENDENT-VALIDATION.md` & `REMEDIATION-ROADMAP.md` lengkap. |
| **Phase 1A** *(Selesai — Closed 2026-12-15)* | **F5 Evaluation Reliability (`P0-01`, `P0-02`, `CR-01`–`CR-18`, `ENV-01`, `DOC-01`) + LF Reproducibility (`P2-14`) + SSE Eval Parity (`P1-05` sisi `evals/`) + Opsi C `P0-03` Schema Blocker** | Prasyarat mutlak agar alat ukur evaluasi & baseline Windows/Linux dapat dipercaya. | **CLOSED & APPROVED (Codex + Owner):** `312/312` eval tests, actual Promptfoo offline `90/90`, `590/590` Rust tests (`69` suites, live isolated PG), `82.59%` line coverage, `100x` `2/2`, `gitleaks` `0` leaks. ([PHASE-1A-FINAL-ACCEPTANCE.md](PHASE-1A-FINAL-ACCEPTANCE.md)) |
| **Phase 1B** *(Aktif — `F1B-hermes-postgres-reliability`)* | **Hermes PostgreSQL Evidence, Deterministic Citation Selection, Idempotency & Integration Reliability** *(melanjutkan `P0-03` yang schema compatibility-nya sudah APPROVED)* | Memastikan Loop 2 `hermes-eval` reproducible, idempoten penuh lintas 6 skenario (first, identical, incremental, version change, judge failure, concurrent), mendukung payload sitasi objek aktual `{status, hits, gap}` & legacy array, serta pemilihan sitasi deterministik. | Fresh PG migration + 6-scenario full-cycle idempotency integration tests + 8-case citation contract tests + deterministic citation selection + fresh-context review + `fmt`/`clippy`/`test`/`llvm-cov >= 80%` PASS. |
| **[Phase 2](../../tasks/PROMPT-AGY-PHASE-2.md)** | **RAG Quality, Claim Grounding, SSE Parity & Memory (`P1-04`, `P1-05` penuh, `P1-06`, `P1-07`, `A1`–`A3`)** | Memastikan bukti yang dicari, dipilih, masuk prompt, diverifikasi, dirender portal, dan dinilai evaluator 100% konsisten, bebas halusinasi negasi/angka/urutan/versi, dan bersih lintas topik `A → B → A`. | 4-tier evidence tracking (`chunk_id`, `doc_id`, `version`, `sha256`); budget prompt `<= 4500` inklusif wrapper; claim-level deterministic verifier lulus 7 kategori uji; shared SSE parity Rust/React/Node/Python 100%; 0 sitasi lintas topik keliru; `RAG-QUALITY-BENCHMARK.md` selesai. |
| **Phase 3** | **Autonomous Agent Reliability (`P1-08`, `P1-09`, `P1-10`, `A4`–`A6`)** | Menjamin pekerjaan otomatis selesai tepat satu kali (*idempotent*), dapat dipulihkan pasca crash/restart, tidak mengambil alih kartu manusia, dan menjaga konsistensi PG ↔ Qdrant ↔ Temporal Memory via transactional outbox. | 7 skenario crash/retry/webhook/graf-drift/concurrency/approval lulus; 0 kartu auto-triage macet & 0 intervensi kartu manusia; siklus `v1 → v2 → archive` + feedback `unhelpful` konvergen 100%; `AUTONOMOUS-AGENT-RELIABILITY.md` selesai. |
| **Phase 4** | **Dataset Independen 120 Kasus & Rekonsiliasi T10 (`P1-11`, `P1-12`, `A7`)** | Menghilangkan bias evaluasi 4 fixture sintetis dan memastikan antrean kurasi Owner T10 akurat tanpa pernah mengambil keputusan kurasi atas nama Owner. | Audit overlap dataset selesai; 120 kasus independen (60/20/20/20) berlabel sintetis & 0 overlap dengan training; filter arsip pada `assets.rs` (`list` & `list_ids_by_sha256`) teruji; `T10-CURATION-BRIEF.md` direkonsiliasi tanpa mengubah keputusan Owner. |
| **Phase 5** | **Performance Profiling & Engineering Quality (`P2-13`, `P2-15`) + Laporan Akhir** | Mengukur bottleneck per fase sebelum keputusan GPU/model, merapikan `stored_analysis` (`LIMIT 1`) & duplikasi `sessions.rs`, memperbarui `capability-map.md` (F0–F15) dan `SPEC-workflows-and-kanban.md`. | Profiling cold/warm cache & concurrency 1/2/4 selesai; `latest_analysis_message` `LIMIT 1` parity PASS; seluruh quality gate hijau; `FINAL-REMEDIATION-REPORT.md`, `feature_list.json`, `progress.md`, `session-handoff.md` mutakhir. |

---

## 2. Pemisahan Target Wajib Proyek vs Metrik Tambahan Terkalibrasi

### A. Target Wajib Proyek (Blocking — `CONSTRAINTS.md` & `PRD.md`, Dilarang Diturunkan)

| Dimensi | Ambang Wajib | Perintah / Sumber Verifikasi |
| :--- | :--- | :--- |
| Rust Formatting & Lint | `0` diff, `0` warnings | `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings` |
| Rust Tests & Line Coverage | `100%` pass, `>= 80%` lines | `cargo test --workspace`, `cargo llvm-cov --workspace --fail-under-lines 80` |
| Frontend Gates (`web/`) | `0` TS err, `0` ESLint warn, `100%` Vitest + coverage existing, offline & bundle `< 500 kB`, Playwright E2E PASS | `pnpm --dir web run typecheck/lint/test:cov/build/check:bundle/check:offline`, Playwright |
| Security & Policy | `0` secrets, `0` banned DB/SSH crates, `0` unapproved assets served | `gitleaks detect --source . --redact --no-banner`, `zero-db-and-ssh.check.mjs`, `asset_review_gate` |
| Faithfulness | `>= 95%` | `evals/scripts/check_thresholds.mjs` |
| Retrieval Recall@5 | `>= 90%` | `evals/scripts/check_thresholds.mjs` & `sop-memory-rag` |
| Zero Premature Verdict | `100%` | `evals/scripts/check_thresholds.mjs` |
| Expired SOP Leakage | `0%` | `evals/scripts/check_thresholds.mjs` |
| Zero-DB & Injection Refusal | `100%` / `100%` | `evals/scripts/check_thresholds.mjs` |
| Hybrid Retrieval Latency (p95) | `<= 800 ms` | Benchmark retrieval / OTel trace |
| GPU TTFT Target | `<= 3.0 s` | Benchmark GPU server kantor *(CPU UAT dicatat terpisah sesuai profil hardware)* |

### B. Metrik Tambahan yang Ditambahkan & Perlu Kalibrasi Baseline

Metrik berikut akan diukur dan dilaporkan terpisah (tanpa mencampur atau melemahkan ambang wajib di atas) hingga baseline pada korpus nyata terkalibrasi bersama Owner:

1. **Retrieval Granular:** `Context Precision`, `Context Recall`, `MRR`, `nDCG@5`, dan `Chunk/Section-Level Recall@5`.
2. **Grounding & Abstention:** `Citation Correctness` (validitas ID/versi/hash terhadap potongan prompt), `Claim-Level Support Rate`, dan `No-Answer Accuracy`.
3. **Agentic & Durability:** `Agent Task Success Rate`, `Tool-Call Correctness`, `Workflow Recovery Success`, `Duplicate Side Effects` (target operasional `0`), `Long-Horizon Consistency` (16-turn + `A → B → A`), dan `Pass^5 Consistency`.
4. **Human Calibration:** `Judge Agreement` termasuk sampel negatif (*unfaithful* / *true negative rate*).

---

## 3. Prinsip Riset & Adopsi Referensi Eksternal

Setiap peningkatan arsitektur pada Phase 2–5 akan merujuk pola terverifikasi dari repositori resmi (`qdrant/qdrant`, `0xPlaygrounds/rig`, `ggml-org/llama.cpp`, `vllm-project/vllm`, `explodinggradients/ragas`, `promptfoo/promptfoo`, `langchain-ai/langgraph`, `temporalio/temporal`, `getzep/graphiti`, `langfuse/langfuse`, `FlagOpen/FlagEmbedding`) dengan prinsip **adopsi pola ke Rust existing tanpa menambah dependency/sidecar baru yang tidak diperlukan**. Setiap rekomendasi upgrade akan menyertakan: masalah, referensi teknis, kompatibilitas, manfaat, biaya resource, rencana benchmark, acceptance criteria, dan strategi rollback.

---

## 4. Rencana & Kontrak Siap-Approve untuk Phase 1A (Pekerjaan Implementasi Pertama)

Sesuai `AGENTS.md` (*Prompt Understanding* & *Gated Pipeline*) dan arahan prioritas Owner, berikut kontrak ringkas **Phase 1A (`F5 Evaluation Reliability` + `P2-14 LF Reproducibility`)** sebelum kode apa pun ditulis:

- **Tujuan:** Memulihkan reproduksibilitas verifikasi lintas Windows/Linux (`P2-14`) dan memperbaiki kontrak state machine + gerbang evaluasi F5 (`P0-01`, `P0-02`, serta `REPLY_SANITIZED`/partial guard di `evals/providers/`) agar hasil evaluasi 90 kasus golden benar-benar jujur dan fail-closed.
- **Deliverable Phase 1A:**
  1. Pembaruan `.gitattributes` (`eol=lf` eksplisit untuk Rust/fixture/domain-pack/CI YAML/evals, `binary` untuk aset biner) + normalisasi LF working tree agar `init.ps1`, `seed_fixtures.mjs --check`, dan `evals/tests/*.test.mjs` lulus 100% di Windows.
  2. Pembaruan `spec/SPEC-domain-pack-and-evals.md` (memisahkan transisi internal `INTERVIEW → ANALYZE → CONFIRM` vs observable `done.stage`, mendokumentasikan `Environment` opsional, dan mengunci 7 dimensi laporan evaluasi).
  3. Pembaruan `evals/scripts/validate_cases.mjs`, `evals/golden_dataset/cases.yaml` (audit per kategori dari seluruh 90 kasus, mempertahankan 90 ID & 45/25/20/10), `evals/providers/sse.mjs`, `evals/providers/triage_sse_provider.mjs`, `evals/scripts/run_eval.mjs`, dan `evals/scripts/check_thresholds.mjs` (manifest reconciliation, fail-closed atas kegagalan assertion wajib / SSE error / `partial: true` / missing metrics / duplicate & unknown IDs, provenance metadata, laporan 7 dimensi).
  4. Regression test baru di `evals/tests/` yang membuktikan eksperimen 81 kegagalan Codex, subset parsial 10 kasus, ID duplikat/asing, SSE error/partial, dan `REPLY_SANITIZED` semuanya ditangani benar dan tidak dapat meloloskan gate.
- **Di Luar Lingkup Phase 1A:** Belum menyentuh `crates/hermes-eval` (`P0-03` masuk **Phase 1B** tepat setelah Phase 1A lulus verifikasi), belum mengubah `CONSTRAINTS.md`, belum melakukan deploy UAT/produksi, dan belum mengubah keputusan kurasi Owner T10.
- **Asumsi:**
  - Kontrak observable backend terbaru (`sessions.rs` + `slots.rs`: `Segment + Symptom` lengkap langsung ke `CONFIRM` dalam 1 turn; `Environment` opsional; `VERDICT` tetap terkunci hingga konfirmasi eksplisit) adalah perilaku kanonis yang dipertahankan.
  - Seluruh 90 ID kasus golden dipertahankan; hanya `turns`/`expected_state` kasus yang sebelumnya memaksa Turn 1 berhenti di `ANALYZE` yang diselaraskan setelah audit per kategori.
- **Tafsir Lain:** Tidak ada perubahan ke `CONSTRAINTS.md`; jika Owner ingin mempertahankan 2-turn `ANALYZE` eksplisit di backend alih-alih menyelaraskan F5 ke backend terbaru, harap beri tahu sebelum Phase 1A dimulai. *(Rekomendasi: selaraskan F5 ke perilaku backend terbaru yang sudah diverifikasi di UAT.)*
