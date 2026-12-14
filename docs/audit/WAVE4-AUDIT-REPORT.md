# Laporan Audit Arsitektur & Produk Wave 4 — AI Agentic System, RAG, Kanban, Chat & UI/UX

- **Repositori:** `ykztir-ncx-ai` (`c:\Users\Administrator\LLM`, branch `main`)
- **Baseline Commit Diaudit:** `901287c` (pasca Wave 3; sebelum perubahan implementasi Wave 4)
- **Tanggal Audit:** `2026-12-14`
- **Peran Auditor:** Expert AI Engineer, RAG Architect & UI/UX Auditor (`auditor` swarm worker)
- **Lingkup Inspeksi:** Seluruh crate Rust (`crates/sop-core`, `crates/sop-ingestion`, `crates/sop-memory-rag`, `crates/triage-engine`, `crates/hermes-eval`) dan Frontend OpenDesign (`web/src/*`)
- **Kepatuhan Kontrak:** Zero Direct DB / Zero Prod Execution (`ADR-002`), CPU-only `llama.cpp` (`Qwen3-1.7B-Q8_0`) sebagai target UAT resmi, Track A RAFT tetap diparkir, Zero Secrets & Zero External Hosts.

---

## Ringkasan Eksekutif & Verdict

Secara arsitektur, `ykztir-ncx-ai` pada commit `901287c` **sudah memiliki fondasi produksi yang sangat solid dan disiplin** (100% Pure Rust, zero-DB/zero-SSH guardrail, 3-leg hybrid RAG + fail-closed `NoSopMatch`, Self-RAG grounding verifier, bi-temporal memory, hash-chained audit log, Loop 2 `hermes-eval`, Kanban agentik awal, dan Visual Workflow DAG). **Tidak ditemukan kerentanan `Critical` (RCE, kebocoran kredensial, atau bypass `ADR-002`)** pada baseline ini.

Namun, untuk naik kelas dari *working UAT baseline* menjadi **AI Agentic System + RAG, Kanban kolaboratif, Chat operator, dan portal UI/UX yang matang**, audit menemukan **43 temuan unik** (`46` entri lintas 4 domain termasuk `3` referensi silang: `0 Critical`, `21 High`, `17 Medium`, `5 Low`). **19 dari 21 temuan `High` unik** sudah masuk cakupan implementasi aktif **Wave 4** (`kanban-be`, `kanban-fe`, `chat-be`, `chat-ui`, `agent-be`), termasuk **6 celah P1/High tambahan** di luar kontrak awal yang sudah langsung dieskalasikan ke swarm board (`#17`, `#18`, `#19`) agar ditutup dalam siklus Wave 4 yang sama.

### Jawaban Cepat untuk 4 Pertanyaan Utama

| Pertanyaan | Verdict Baseline (`901287c`) | Celah Utama yang Kurang | Status Penutupan |
| :--- | :--- | :--- | :--- |
| **(a) AI Agentic System + RAG — Sudah sesuai & lengkap?** | **80% siap (Arsitektur inti lengkap & aman, namun beberapa loop lintas-turn & otomasi belum benar-benar tertutup)** | (1) `session_tokens` & `SessionDigest` ter-reset tiap turn HTTP; (2) feedback `unhelpful` belum mendiskreditkan memori episode; (3) belum ada adjacent-chunk window (`chunk_index ± 1`) untuk SOP multi-langkah; (4) `hermes-eval` belum menulis YAML regresi ke branch proposal; (5) Workflow DAG belum punya branch `on_error` & eksekusi paralel; (6) `triage-automation` belum memasang `SopRetriever` ke `WorkflowService`; (7) `LocalAiSummarize` belum punya guard `strip_think_blocks` + `claims_direct_execution`; (8) Active ReAct tool loop & ONNX cross-encoder reranker tertahan constraint CPU-only 2 vCPU. | 7 dari 8 celah `High` ditutup di **Wave 4** (`chat-be`, `agent-be`, `kanban-be`); sub-3s TTFT + active ReAct + ONNX reranker **Deferred (Hardware GPU/vLLM)**; kurasi 2.910 screenshot **Deferred (Owner `T10`)**. |
| **(b) Proses Kanban — Apa yang kurang?** | **65% siap (Papan 5 kolom & AI investigate dasar ada, belum kolaboratif & belum otonom)** | (1) Tidak ada `labels`, `due_at`, `chat_session_id`, `comments`, dan `checklist`; (2) Frontend tidak subscribe ke SSE `/api/v1/admin/kanban/events`; (3) Sesi chat per kartu hilang saat refresh; (4) Tidak ada worker background `auto-triage` di `triage-automation`; (5) Tidak ada Slide-Over Detail Drawer, link navigasi lintas-modul, dan indikator WIP; (6) Agen AI tidak punya tool MCP `kanban_card_lookup`; (7) `investigate_card` menelan error Qdrant sebagai "SOP-Gap" dan meng-hardcode segment `None`. | Semua 7 celah `High` ditutup di **Wave 4** (`kanban-be`, `kanban-fe`, `agent-be`); optimistic locking `expected_version`, server-side filter, dan dedup index feedback masuk **Deferred (Wave 5)**. |
| **(c) Fungsi Chat — Apa yang perlu di-upgrade?** | **75% siap (Guardrail & RAG kuat, namun interaksi operator & sinkronisasi post-stream masih mentah)** | (1) Bug kepatuhan SSE `REPLY_SANITIZED` — draft unsanitized tidak ditimpa di UI; (2) `SESSION_TOKEN_BUDGET_EXHAUSTED` belum punya label error UI; (3) Belum ada follow-up suggestion chips (`event: suggestions`); (4) Budget token & ringkasan sesi hilang antar turn; (5) Belum ada tombol Salin jawaban, shortcut keyboard (`/`, `Ctrl+Enter`, `Esc`), quick segment pills yang langsung tampil; (6) Belum ada auto-scroll streaming, tombol 1-klik `CONFIRM`, auto-title sesi, dan eskalasi 1-klik ke Kanban. | 4 celah `High`/`Medium` prioritas ditutup di **Wave 4** (`chat-be`, `chat-ui`); auto-scroll, tombol 1-klik `CONFIRM`/Retry, auto-title sesi, dan Handover enrichment masuk **Deferred (Wave 5)**. |
| **(d) Design UI/UX — Apa yang harus di-improve?** | **72% siap (Clean token system & offline-first, namun ada 1 bug WCAG 2.4.7, layout mobile/Kanban padat, dan form admin mentah)** | (1) Pelanggaran WCAG 2.2 AA 2.4.7 pada `#paste-log` (`outline: none` tanpa `:focus-within` di `.drawer`); (2) Konfigurasi node Workflow berupa `<textarea>` JSON mentah; (3) Kartu Kanban menampilkan deskripsi penuh tanpa `line-clamp` + 6–7 tombol inline; (4) `AppShell` tanpa media query `<= 640px` (header memakan layar di 390px); (5) `AssetsReviewPage` belum menyediakan UI bulk-review untuk 2.910 screenshot meski endpoint backend sudah ada; (6) Theme toggle tidak persisten & `<ReactFlow>` belum ikut dark mode. | 4 celah `High`/`Medium` utama ditutup di **Wave 4** (`chat-ui`, `kanban-fe`, `agent-be`); bulk-review UI & SOP upload UI, persistensi tema, dan format tanggal terlokalisasi masuk **Deferred (Wave 5 / T10)**. |

### Eskalasi P1/High Baru yang Dikirim ke Swarm Board (Di Luar Kontrak Awal)

Audit menemukan celah `High` tambahan yang belum tercantum di `docs/audit/SWARM-WAVE4-CONTRACT.md` dan langsung mengirim spesifikasi perbaikan ke pemilik file masing-masing:

1. **Board `#17` → `@chat-ui`:** (a) Tangani `notice.code === "REPLY_SANITIZED"` dengan menimpa `content` pesan assistant aktif + label terlokalisasi di `MessageList.tsx`; (b) tambah `SESSION_TOKEN_BUDGET_EXHAUSTED` ke `ERROR_LABEL`; (c) tambahkan `:focus-within` focus ring pada `.drawer` (`triage.module.css`) agar `#paste-log` patuh WCAG 2.2 AA 2.4.7.
2. **Board `#18` → `@kanban-be`:** (a) Wire optional `SopRetriever` ke `WorkflowService` di `bin/triage-automation.rs` agar node DAG `rag_sop_investigate` dan worker `auto-triage` tidak gagal `DependencyUnavailable`; (b) saat mengekstrak `investigate_card` ke `src/kanban/`, jangan menelan error `retriever.search` menjadi "Tidak ada SOP cocok — SOP-Gap", dan infer `segment` hint dari teks/label kartu ketimbang hardcode `None`/`General`.
3. **Board `#19` → `@agent-be` & `@chat-be`:** (a) Tambahkan `strip_think_blocks` + `claims_direct_execution` pada node `LocalAiSummarize` (`workflows/executor.rs:612-617`); (b) tambahkan `colorMode` dark/light pada `<ReactFlow>` (`WorkflowCanvas.tsx:160-176`); (c) catatan koordinasi untuk `@chat-be` mengenai `sessions.rs:1625` (`tools_disabled = true` pada `is_kanban_context`) agar akses `kanban_card_lookup` untuk `AdminSop` konsisten. *(Catatan: `@chat-be` di `#15` sudah mengonfirmasi penyembunyian `kanban_card_lookup` dari `user_kantor` di `agent_loop.rs`.)*

---

## Bagian A — Evaluasi AI Agentic System + RAG

### A.1 Matriks Diagnostik 12-Layer Agent Stack (Baseline `901287c`)

| Layer | Status Baseline | Penilaian & Bukti Utama |
| :--- | :---: | :--- |
| **L1. Prompt & Persona Contract** | Solid | `soul.md` terverifikasi SHA-256 + `skills/<seg>.md` + pembingkaian XML untrusted data (`crates/triage-engine/src/agent/agent_loop.rs`). Celah kecil: `LocalAiSummarize` belum menyaring `<think>` & klaim Zero-DB (`AG-07`). |
| **L2. Ingestion & Chunking** | Baik (Ada Celah) | Parser DOCX/PPTX/XLSX/PDF/TXT pure Rust, heading-aware chunker, OCR `ocrs` tersedia. Celah: PDF scan tanpa teks terkolaps ke 1 chunk (`AG-11`), 2.910 aset gambar masih `[NOOP_VISION]` `pending_review` (`AG-12`). |
| **L3. Memory & Temporal Recall** | **Perlu Perbaikan** | Bi-temporal PostgreSQL + Graphiti opsional sudah ada, tetapi `SessionDigest` ter-reset tiap HTTP turn (`AG-01`) dan feedback `unhelpful` belum mendiskreditkan episode buruk (`AG-02`). |
| **L4. Hybrid Retrieval & Reranking** | Baik (Ada Celah) | 3-leg hybrid (Dense BGE-M3 + BM25 + StrictVector `ORA-*`/`SBL-*`/`S_*`/`CX_*`) + RRF + fail-closed `NoSopMatch`. Celah: belum ada adjacent-chunk window (`AG-03`), `NoopReranker` di CPU (`AG-08`), `sigmoid_logit` belum tersambung & BM25 floor belum memakai stemmer/typo (`AG-09`, `AG-10`). |
| **L5. State Machine & Routing** | Baik | `HybridStructuredRouter` + state machine `INTERVIEW → CONFIRM → VERDICT`. Celah minor: koreksi `Confirmation::No` hardcode `HeuristicRouter` (`AG-13`). |
| **L6. Tool Discipline & MCP** | Baik (Ada Celah) | Static 6-tool non-DB whitelist + SHA-256 receipts (`mcp/registry.rs`). Celah: tool sering dimatikan di runtime CPU (`AG-08`), belum ada `kanban_card_lookup` (`KB-06`), dan `openai_tools_for_stage` masih hardcode filter admin-only (`AG-07b`). |
| **L7. Guardrails & Self-RAG Verifier** | Sangat Kuat | `LlmGroundingVerifier` + 1 repair loop, `claims_direct_execution`, `scrub_secrets`, `sanitize_prompt_leak`. Celah: menyalakan verifier mematikan live streaming token (`AG-08`). |
| **L8. Workflow DAG & Automation** | **Perlu Perbaikan** | Engine DAG 9 jenis node + `HumanApprovalGate` + retry backoff. Celah: tidak ada branch `on_error` & eksekusi masih serial (`AG-05`), dan `triage-automation` tidak menyuntikkan `SopRetriever` (`AG-06`). |
| **L9. Continuous Eval (Loop 2 Hermes)** | Baik (Ada Celah) | `hermes-eval` mengevaluasi sesi & membuat proposal branch `git worktree` terisolasi. Celah: YAML regresi sudah dibangun namun tidak pernah ditulis ke repo (`AG-04`). |
| **L10. Streaming & Rendering** | **Perlu Perbaikan** | SSE early `citations` + `token` + `done` bekerja. Celah: `REPLY_SANITIZED` gagal menimpa draft di UI (`CH-01`), event `tool_call`/`tool_result` terdefinisi tapi tidak pernah di-emit (`AG-14`). |
| **L11. Security & Audit Trail** | Sangat Kuat | RBAC `RequireAdmin`, JWT revocation, loopback-only Qdrant/`llamacpp`, hash-chained audit log (`first_broken_seq: null`). |
| **L12. Hardware & Inference Budget** | Terkendala CPU | 2 vCPU / 7.4 GiB RAM dengan `Qwen3-1.7B-Q8_0` (`43–90 s` per jawaban LLM). Fungsional untuk UAT, tetapi membatasi multi-step ReAct & ONNX reranker (`AG-08`). |

### A.2 Kekuatan Arsitektur yang Sudah Terbangun

- **3-Leg Hybrid Retrieval Pure Rust:** `crates/sop-memory-rag/src/engine.rs:580-657` menggabungkan dense cosine BGE-M3, BM25 Qdrant, dan StrictVector token teknis (`ORA-*`, `SBL-*`, `S_*`, `CX_*`, komponen Siebel) dengan RRF fusion, title/intent multiplier (termasuk stemmer Bahasa Indonesia & typo distance-1 di `engine.rs:162-175`), serta gerbang fail-closed `NoSopMatch` yang otomatis mencatat SOP-Gap.
- **Kepatuhan ADR-002 & Anti-Injection:** Pembingkaian teks tidak tepercaya di XML data tag, detektor klaim eksekusi langsung (`claims_direct_execution`), redaksi rahasia (`scrub_secrets`), dan 0 driver DB Oracle / SSH exec di seluruh workspace.
- **Bi-Temporal Memory & Loop 2 Self-Improvement:** `crates/triage-engine/src/memory/service.rs` menyimpan episode dengan jendela validitas bi-temporal, sementara `crates/hermes-eval/` mengotomatisasi evaluasi sesi tanpa akses `TRIAGE_JWT_SECRET` serta mengajukan proposal perubahan skill lewat `git worktree` terisolasi.

### A.3 Daftar Gap AI Agentic System + RAG

#### `AG-01` — Budget Token Sesi & `SessionDigest` Ter-Reset Setiap Turn HTTP
- **Severity:** `High` | **Layer:** L3 (Memory & Context Budget)
- **Bukti:** `crates/triage-engine/src/api/handlers/sessions.rs:799-845`, `crates/triage-engine/src/agent/agent_loop.rs:913-915,950-952`
- **Akar Masalah & Dampak:** Setiap request `POST /api/v1/sessions/{id}/messages` membuat instance `AgentLoop` baru dengan `session_tokens = 0` dan `session_digest = None`. Akibatnya, batas keamanan `max_session_tokens` tidak pernah terpicu lintas turn, dan ringkasan deterministik (`SessionDigest` pada 75% konteks) hilang di turn berikutnya sehingga percakapan panjang berisiko mengalami degradasi konteks atau pemborosan token CPU.
- **Fix Spec:** Tambah migrasi `0016_session_digest_and_tokens.sql` (`session_tokens BIGINT NOT NULL DEFAULT 0`, `session_digest JSONB NULL` di `triage_sessions`), perbarui `SessionRecord` + repositori InMemory/Sqlx, dan muat/simpan kembali state tersebut melalui `AgentLoop::with_initial_session_state(...)`.
- **Status:** **Covered in Wave 4 (`chat-be`)**

#### `AG-02` — Feedback `Unhelpful` Tidak Mendiskreditkan Memori Episode (Kontaminasi Layer 3)
- **Severity:** `High` | **Layer:** L3 (Memory Hygiene)
- **Bukti:** `crates/triage-engine/src/api/handlers/feedback.rs:171-180`, `crates/triage-engine/src/api/handlers/sessions.rs:1836-1889`, `crates/triage-engine/src/memory/service.rs:676-800`
- **Akar Masalah & Dampak:** Setiap sesi yang mencapai jawaban sukses menulis episode `incident_summary` ke `TemporalMemoryService`. Saat operator menandai jawaban tersebut sebagai `unhelpful` (`Perlu perbaikan`), `feedback.rs` hanya mencatat feedback dan membuat kartu Kanban, tanpa menandai/menginvalidasi episode sesi terkait di memori temporal. Episode keliru terus terpanggil ulang (*memory poisoning*) di sesi masa depan.
- **Fix Spec:** Pada `feedback.rs` saat `rating == Unhelpful`, lakukan best-effort invalidation/suppression marker pada `TemporalMemoryService` untuk `session_id` terkait (non-fatal agar submit feedback tidak gagal bila memori tidak tersedia) sehingga recall masa depan mengecualikan/menurunkan bobot episode tersebut.
- **Status:** **Covered in Wave 4 (`chat-be`)**

#### `AG-03` — Tidak Ada Ekspansi Adjacent-Chunk (`chunk_index ± 1`) untuk SOP Prosedural
- **Severity:** `High` | **Layer:** L4 (RAG Context Completeness)
- **Bukti:** `crates/sop-memory-rag/src/engine.rs:580-657`
- **Akar Masalah & Dampak:** SOP operasional MO NCX umumnya berupa langkah bernomor lintas beberapa chunk berurutan (misal langkah 1–3 di chunk `n`, langkah 4–6 atau prasyarat/catatan di chunk `n+1` atau `n-1`). Retrieval top-K murni sering memotong bagian akhir prosedur sehingga LLM memberi jawaban parsial atau terpaksa melakukan abstention.
- **Fix Spec:** Tambahkan kapabilitas opsional dan terbatas (`expand_adjacent_chunks`) di `sop-memory-rag` untuk mengambil tetangga `chunk_index ± 1` milik dokumen teratas ketika hit memiliki celah langkah, sambil tetap mempertahankan gerbang `NoSopMatch` dan anggaran token konteks (`4096` token).
- **Status:** **Covered in Wave 4 (`chat-be`)**

#### `AG-04` — `hermes-eval` Membangun `regression_case_yaml` tetapi Tidak Pernah Menulisnya ke Proposal Branch
- **Severity:** `High` | **Layer:** L9 (Closed-Loop Evaluation)
- **Bukti:** `crates/hermes-eval/src/proposal/engine.rs:425-432,457`, `crates/hermes-eval/src/pipeline.rs:145-155`
- **Akar Masalah & Dampak:** `ProposedSkillChange` sudah menyusun `regression_case_yaml` yang dianonimkan, tetapi `GitPrSink` / `LocalBranchPrSink` di `pipeline.rs` hanya menuliskan perubahan `skills/<seg>.md` dan mengabaikan YAML regresi. Loop evaluasi tidak pernah menutup siklus menjadi test case regresi permanen.
- **Fix Spec:** Perbarui `GitPrSink` / `LocalBranchPrSink` dan `pipeline.rs` agar ketika `regression_case_yaml` tidak kosong, branch proposal terisolasi turut menulis file ter-scrub & ter-anonimkan ke `evals/golden_dataset/proposals/<proposal_slug>.yaml` dengan validasi zero-IP/zero-secret serta tetap menjaga imutabilitas `soul.md` dan `CONSTRAINTS.md`.
- **Status:** **Covered in Wave 4 (`agent-be`)**

#### `AG-05` — Workflow DAG Tanpa Branch `OnError` dan Eksekusi Sepenuhnya Serial
- **Severity:** `High` | **Layer:** L8 (Agentic Workflow Orchestration)
- **Bukti:** `crates/triage-engine/src/workflows/graph.rs:79-84`, `crates/triage-engine/src/workflows/executor.rs:200,364-404`
- **Akar Masalah & Dampak:** (1) `EdgeBranch` hanya mendukung `Always`, `True`, `False` — jika satu node gagal (misal webhook timeout atau Qdrant error), seluruh workflow langsung abort tanpa bisa mengarahkan ke cabang fallback/notifikasi/Kanban. (2) Eksekusi berjalan serial satu per satu (`executor.rs:200`) meskipun beberapa node dalam satu gelombang topologi saling independen.
- **Fix Spec:** Tambahkan varian `EdgeBranch::OnError` (`"on_error"`) pada `graph.rs` & `executor.rs`, serta jalankan node independen per level topologi secara paralel terbatas (maksimal 4 konkuren demi keamanan CPU 2 vCPU) dengan pengecualian `HumanApprovalGate` tetap serial demi determinisme pause/resume.
- **Status:** **Covered in Wave 4 (`agent-be` + `kanban-fe` wire type)**

#### `AG-06` — `triage-automation` Tidak Memasang `SopRetriever` pada `WorkflowService`
- **Severity:** `High` | **Layer:** L8 (Scheduled RAG Automation)
- **Bukti:** `crates/triage-engine/src/bin/triage-automation.rs:184-191` vs `crates/triage-engine/src/api/state.rs:244` dan `crates/triage-engine/src/workflows/executor.rs:620-625`
- **Akar Masalah & Dampak:** Berbeda dengan `triage-api` (`api/state.rs:244`), daemon `triage-automation` menginstansiasi `WorkflowService::new(...)` tanpa `.with_retriever(...)`. Akibatnya, setiap workflow terjadwal yang memiliki node `rag_sop_investigate` **pasti gagal** dengan `DependencyUnavailable`, dan worker baru `auto-triage` Kanban juga tidak bisa melakukan pencarian SOP.
- **Fix Spec:** Inisialisasi `Option<Arc<dyn SopRetriever>>` secara opsional di `triage-automation.rs` saat `TRIAGE_BGE_MODEL_PATH` & `TRIAGE_QDRANT_URL` terkonfigurasi (fallback graceful jika tidak disetel agar tidak memboroskan RAM di lingkungan minimal), lalu sambungkan ke `WorkflowService::with_retriever` dan worker `auto-triage`.
- **Status:** **Wave 4 P1 Escalated → `@kanban-be` (Board `#18`)**

#### `AG-07` — Celah Guardrail `LocalAiSummarize` & Filter Tool Admin-Only
- **Severity:** `High` | **Layer:** L1 / L6 (Safety & RBAC Tool Governance)
- **Bukti:**
  - `crates/triage-engine/src/workflows/executor.rs:612-617`: `LocalAiSummarize` hanya menjalankan `scrub_secrets(&resp.content)`, melewatkan `strip_think_blocks` (risiko tag `<think>` Qwen3 bocor ke deskripsi/komentar Kanban via `{{summary}}`) dan `claims_direct_execution` (risiko pelanggaran ADR-002 Zero-DB).
  - `crates/triage-engine/src/agent/agent_loop.rs:1114-1120`: `openai_tools_for_stage` hanya mengecualikan `TOOL_DOCUMENT_LIST` (baris 1119) untuk `user_kantor`; setiap tool admin baru (`kanban_card_lookup`) rawan ikut diiklankan ke non-admin jika filter tidak disentralisasi. Selain itu, `sessions.rs:1625` mematikan semua tool saat `is_kanban_context` aktif.
- **Fix Spec:** (1) Tambahkan `strip_think_blocks` dan `claims_direct_execution` di `workflows/executor.rs:612-617` seperti pola `kanban.rs:404-414`. (2) Pastikan `"kanban_card_lookup"` disembunyikan dari non-`AdminSop` di `agent_loop.rs:1119` (ideal dengan helper `is_admin_only_tool` di `mcp/registry.rs`) dan selaraskan kebijakan `is_kanban_context` untuk `AdminSop` tanpa `log_paste`.
- **Status:** **Wave 4 P1 Escalated → `@agent-be` & `@chat-be` (Board `#15`, `#19`)**

#### `AG-08` — Active Multi-Step ReAct, Streaming + Verifier, dan ONNX Cross-Encoder Reranker Tertahan Hardware CPU-Only
- **Severity:** `High` | **Layer:** L4 / L6 / L7 / L12 (Inference & Agent Autonomy)
- **Bukti:** `crates/triage-engine/src/api/handlers/sessions.rs:1615-1630`, `crates/sop-memory-rag/src/reranker.rs:78-139`
- **Akar Masalah & Dampak:** Pada server UAT CPU-only (`2 vCPU / 7.4 GiB RAM`, `Qwen3-1.7B-Q8_0`), latensi LLM berada di `43–90 s`. Untuk menjaga stabilitas CPU: (1) `sessions.rs:1625-1630` menonaktifkan tool calling hampir di seluruh fase (`CONFIRM` dengan `>1` chunk, `log_paste`, `Interview`, `Verdict`, `is_kanban_context`), sehingga ReAct multi-step hampir tidak pernah aktif; (2) menyalakan `LlmGroundingVerifier` mematikan live streaming (`stream_sink = None` di `sessions.rs:1615-1619`); (3) `reranker.rs` fallback ke `NoopReranker` karena ONNX cross-encoder (`bge-reranker-v2-m3`) terlalu berat di 2 vCPU.
- **Fix Spec:** Setelah tersedia server GPU internal (NVIDIA + `vLLM` + `Qwen3-14B` / `bge-reranker-v2-m3`), aktifkan cross-encoder reranker, izinkan ReAct tool loop terbatas pada state terverifikasi, dan pisahkan post-stream grounding check asinkron agar TTFT turun di bawah 3 detik.
- **Status:** **Deferred — Hardware GPU / `vLLM` Upgrade** *(CPU-only `llama.cpp` adalah target resmi UAT sesuai `session-handoff.md`)*

#### `AG-09` — `sigmoid_logit` Belum Tersambung di Reranker (Skala Skor Raw Logit vs Probabilitas)
- **Severity:** `Medium` | **Layer:** L4 (RAG Scoring)
- **Bukti:** `crates/sop-memory-rag/src/reranker.rs:10-15,121-129`, `crates/sop-memory-rag/src/engine.rs:634`
- **Akar Masalah & Dampak:** Fungsi `sigmoid_logit` sudah didefinisikan tetapi tidak dipanggil saat memetakan output skor reranker ONNX, sehingga ambang `min_rerank_score` membandingkan raw logit (tidak terbatas `[-∞, +∞]`) dengan threshold probabilitas `[0, 1]`. Tidak berdampak selama `NoopReranker` aktif, tetapi akan memecah kalibrasi begitu ONNX reranker dinyalakan.
- **Fix Spec:** Terapkan `sigmoid_logit` secara konsisten di `OnnxReranker::rerank` sebelum membandingkan dengan `min_rerank_score`, lengkap dengan unit test batas logit negatif/positif.
- **Status:** **Deferred (Wave 5 — Prasyarat Aktivasi ONNX Reranker)**

#### `AG-10` — BM25 Lexical Floor Belum Menggunakan Stemmer Bahasa Indonesia & Typo Tolerance; Sparse/ColBERT BGE-M3 Belum Dipakai
- **Severity:** `Medium` | **Layer:** L4 (RAG Recall & Precision)
- **Bukti:** `crates/sop-memory-rag/src/engine.rs:162-175,195-213`, `crates/sop-memory-rag/src/embedder.rs:504`
- **Akar Masalah & Dampak:** (1) `has_sufficient_bm25_lexical_coverage` (`engine.rs:195-213`) masih memakai `.contains()` persis, belum memanfaatkan `normalize_id_stem` dan `within_edit_distance_one` seperti `title_and_intent_multiplier` (`162-175`). Query operator berbahasa Indonesia dengan imbuhan/typo berisiko gagal melewati floor leksikal. (2) `embedder.rs:504` membuang output sparse/ColBERT BGE-M3 dan mengandalkan BM25 Qdrant generik saja.
- **Fix Spec:** Gunakan helper stemmer + edit-distance-1 pada `has_sufficient_bm25_lexical_coverage` untuk token non-kode; evaluasi integrasi learned sparse lexical vector BGE-M3 di Qdrant pada indeks versi berikutnya (`sop_chunks_v2`).
- **Status:** **Deferred (Wave 5 — RAG Precision Tuning)**

#### `AG-11` — Parser PDF Scan & Struktur Tabel/Heading Masih Terbatas
- **Severity:** `Medium` | **Layer:** L2 (Document Ingestion)
- **Bukti:** `crates/sop-ingestion/src/chunker.rs:487-509`, `crates/sop-ingestion/src/parser/pdf.rs:73-78,223-243`
- **Akar Masalah & Dampak:** PDF hasil scan yang hanya berisi gambar akan menggabungkan seluruh aset halaman ke dalam 1 chunk tunggal (`chunker.rs:487-509`), sementara `parser/pdf.rs` belum mengekstrak hierarki heading/tabel PDF maupun kompresi gambar JBIG2/CCITT.
- **Fix Spec:** Pisahkan chunk per halaman/kelompok OCR pada image-only PDF (`chunker.rs`) dan tambahkan deteksi tabel berbasis koordinat teks atau fallback OCR per halaman.
- **Status:** **Deferred (Wave 5 — Ingestion Quality)**

#### `AG-12` — 2.910 Screenshot SOP Masih `pending_review` dengan Caption `[NOOP_VISION]`
- **Severity:** `Medium` | **Layer:** L2 / L4 (Visual Knowledge Coverage)
- **Bukti:** `crates/sop-ingestion/src/vision.rs:61-84`, `crates/triage-engine/src/retrieval.rs:230-239`, `session-handoff.md:13`
- **Akar Masalah & Dampak:** Seluruh 2.910 screenshot hasil ekstraksi SOP masih berstatus `pending_review` dan belum terindeks ke konteks retrieval; bahkan jika disetujui tanpa mengisi caption, `retrieval.rs:232` belum menapis placeholder `[NOOP_VISION]` agar tidak masuk ke prompt LLM.
- **Fix Spec:** (1) Jalankan proses kurasi manusia Owner (`T10-CURATION-BRIEF.md`) dibantu batch OCR/`ocrs` atau VLM opsional untuk caption bermakna; (2) di `retrieval.rs:232`, abaikan caption yang diawali `[NOOP_VISION]` saat menyusun konteks gambar.
- **Status:** **Deferred — Owner `T10` Curation (+ Wave 5 guard `[NOOP_VISION]`)**

#### `AG-13` — Koreksi Inline `Confirmation::No` Hardcode `HeuristicRouter`
- **Severity:** `Low` | **Layer:** L5 (Dialogue Routing)
- **Bukti:** `crates/triage-engine/src/api/handlers/sessions.rs:1336`
- **Akar Masalah & Dampak:** Ketika operator menolak konfirmasi (`Confirmation::No`) sambil langsung menulis koreksi gejala/segmen, kode memanggil `HeuristicRouter` secara langsung alih-alih `state.router()` (`HybridStructuredRouter`), sehingga kasus koreksi bernuansa bahasa alami kehilangan fallback LLM router.
- **Fix Spec:** Ganti pemanggilan `HeuristicRouter` di `sessions.rs:1336` dengan `state.router()` sambil mempertahankan timeout ketat.
- **Status:** **Deferred (Wave 5)**

#### `AG-14` — Event SSE `tool_call`/`tool_result` Tidak Di-Emit & `rig-core` Hanya Sebagai Normalizer
- **Severity:** `Low` | **Layer:** L6 / L10 (Agent Observability)
- **Bukti:** `crates/triage-engine/src/api/sse.rs:90-107`, `crates/triage-engine/src/agent/agent_loop.rs:1460-1551`, `crates/triage-engine/src/agent/provider/rig_adapter.rs:1-8,116-129`
- **Akar Masalah & Dampak:** Tipe `ToolCallEvent`/`ToolResultEvent` sudah terdefinisi di `api/sse.rs`, tetapi `AgentLoop` tidak pernah memancarkannya ke klien SSE sehingga operator tidak melihat jejak eksekusi tool secara live. *(Catatan: penggunaan `rig-core` terbatas sebagai message normalizer adalah keputusan keamanan Spike S5 yang disengaja agar kontrol whitelist MCP tetap 100% deterministik — cukup didokumentasikan.)*
- **Fix Spec:** Emit event `tool_call` dan `tool_result` ter-scrub dari `AgentLoop` ke `SseEvent` saat tool MCP dieksekusi, lalu tampilkan badge progres ringkas di UI chat.
- **Status:** **Deferred (Wave 5 — Selaras Aktivasi ReAct)**

---

## Bagian B — Evaluasi Proses Kanban

### B.1 Kondisi Baseline (`901287c`)
Pada akhir Wave 3, modul Kanban sudah memiliki papan 5 kolom (`backlog`, `triage`, `in_progress`, `review`, `done`), CRUD dasar, endpoint `POST .../investigate` (RAG + LLM advisory dengan framing XML), endpoint SSE `GET /api/v1/admin/kanban/events` di sisi server, eskalasi otomatis dari feedback `unhelpful`, serta `BoardAssistantPane` per kartu. Namun alur kerja operasional tim masih terhambat karena belum mendukung kolaborasi, sinkronisasi real-time di browser, dan triase otonom.

### B.2 Daftar Gap Proses Kanban

#### `KB-01` — Tidak Ada Kolaborasi Kartu (`labels`, `due_at`, `chat_session_id`, `comments`, `checklist`) & Deskripsi Terpotong
- **Severity:** `High`
- **Bukti:** `crates/triage-engine/migrations/0014_workflows_and_kanban.sql:107-134`, `crates/triage-engine/src/kanban/mod.rs:155-174`, `crates/triage-engine/src/api/handlers/kanban.rs:442-448`
- **Akar Masalah & Dampak:** Skema kartu hanya menyimpan `title`, `description`, `priority`, `status`, dan ID relasi. Tidak ada label kategorisasi, tenggat waktu (SLA `due_at`), checklist sub-tugas, maupun utas komentar/aktivitas. Lebih parah lagi, `investigate_card` (`kanban.rs:442-448`) menempelkan hasil investigasi AI ke kolom `description` berbatas 4.000 karakter sehingga deskripsi asli insiden bisa terpotong.
- **Fix Spec:** Tambah migrasi `0015_kanban_collaboration.sql` (`labels TEXT[]`, `due_at TIMESTAMPTZ`, `chat_session_id UUID` pada `kanban_cards`; tabel `kanban_card_comments` dengan `author_kind ∈ {human, ai, system}` dan `kanban_card_checklist_items` maks 50 item/kartu), endpoint REST CRUD lengkap dengan `RequireAdmin` + audit log + SSE, serta simpan hasil `investigate` sebagai komentar `ai` (mempertahankan appendix deskripsi untuk kompatibilitas mundur).
- **Status:** **Covered in Wave 4 (`kanban-be` + `kanban-fe`)**

#### `KB-02` — Frontend Kanban Tidak Berlangganan Live SSE `/api/v1/admin/kanban/events`
- **Severity:** `High`
- **Bukti:** `crates/triage-engine/src/api/handlers/kanban.rs:282-311` vs `web/src/features/admin/KanbanBoardPage.tsx` (tidak ada referensi `/kanban/events`)
- **Akar Masalah & Dampak:** Backend sudah menyediakan stream SSE `kanban_update`, tetapi UI papan Kanban tidak pernah menghubungkannya. Perubahan kartu oleh admin lain, eskalasi feedback, atau eksekusi workflow tidak muncul sampai pengguna melakukan refresh manual.
- **Fix Spec:** Tambahkan helper authenticated `fetch` streaming (bukan `EventSource`, dilarang membawa JWT di query string URL) di `web/src/lib/api/client.ts`, konsumsi di `KanbanBoardPage.tsx` dengan auto-sync state, indikator live, reconnect backoff, dan `AbortController` cleanup saat unmount.
- **Status:** **Covered in Wave 4 (`kanban-fe`)**

#### `KB-03` — Sesi Chat `BoardAssistantPane` Hanya Tersimpan di React State (Hilang Saat Refresh)
- **Severity:** `High`
- **Bukti:** `web/src/features/admin/BoardAssistantPane.tsx:26-27`
- **Akar Masalah & Dampak:** `sessionsByScope` disimpan di state lokal memori browser. Saat admin menutup tab atau me-refresh halaman, seluruh riwayat diskusi AI pada kartu Kanban tersebut terputus dari kartunya.
- **Fix Spec:** Persist `chat_session_id` pada kartu lewat `PATCH /api/v1/admin/kanban/cards/{card_id}` saat sesi baru dibuat dari `BoardAssistantPane`, dan pulihkan `selectedCard.chat_session_id` ketika kartu dibuka kembali (dengan tetap menjaga `targetSessionId` race guard).
- **Status:** **Covered in Wave 4 (`kanban-be` + `kanban-fe`)**

#### `KB-04` — Belum Ada Worker Background `auto-triage` di `triage-automation`
- **Severity:** `High`
- **Bukti:** `crates/triage-engine/src/bin/triage-automation.rs` (hanya menjalankan scheduler workflow & evaluasi, belum ada loop triase kartu Kanban)
- **Akar Masalah & Dampak:** Kartu `backlog` baru (termasuk yang otomatis lahir dari feedback `unhelpful` atau webhook) tetap diam menunggu admin menekan tombol `Investigasi AI` secara manual satu per satu.
- **Fix Spec:** Ekstrak logika investigasi kartu menjadi fungsi reusable di `crates/triage-engine/src/kanban/` (satu jalur kode bersama handler HTTP), lalu jalankan pass `auto-triage` terbatas di `triage-automation.rs` (maksimal 1 kartu `backlog` non-arsip berlabel `auto-triage` per tick agar aman di CPU 2 vCPU).
- **Status:** **Covered in Wave 4 (`kanban-be`)**

#### `KB-05` — Tidak Ada Slide-Over Detail Drawer, Navigasi Relasi Lintas-Modul, dan Indikator WIP Limit
- **Severity:** `High`
- **Bukti:** `web/src/features/admin/KanbanBoardPage.tsx:553-610,769-885`
- **Akar Masalah & Dampak:** Form edit kartu berada inline di bagian atas halaman (menggeser papan dan memutus fokus konteks), ID relasi (`workflow_run_id`, `linked_gap_id`, `linked_job_id`) hanya teks mati tanpa link ke halaman admin terkait, dan kolom `in_progress` tidak memberi peringatan saat beban kerja (WIP) menumpuk.
- **Fix Spec:** Bangun `KanbanCardDrawer.tsx` (slide-over accessible WCAG 2.2 AA, tutup via `Escape`, responsif 390px) yang memuat edit metadata, label chips, `due_at` + overdue badge, checklist interaktif, timeline komentar, link klik ke `/admin/workflows`, `/admin/gaps`, `/admin/jobs`, serta tombol 1-klik `Investigasi AI` & `Buka Asisten AI`; tambah soft WIP warning badge pada kolom `in_progress` (misal `> 5` kartu).
- **Status:** **Covered in Wave 4 (`kanban-fe`)**

#### `KB-06` — Agen Chat Admin Tidak Dapat Membaca Status Kartu Kanban via MCP
- **Severity:** `High`
- **Bukti:** `crates/triage-engine/src/mcp/registry.rs:41-48`
- **Akar Masalah & Dampak:** Daftar 6 tool MCP statis hanya mencakup pencarian SOP, riwayat sesi, dokumen, dan handover — belum ada tool read-only bagi admin untuk menanyakan status/daftar kartu Kanban aktif langsung dari antarmuka chat agentik.
- **Fix Spec:** Tambah tool MCP read-only `kanban_card_lookup` (khusus `admin_sop`, advisory-only, zero DB/SSH) pada whitelist `mcp/registry.rs` dan sambungkan `.with_kanban(state.kanban.clone())` di `sessions.rs`.
- **Status:** **Covered in Wave 4 (`agent-be` + `chat-be`, Board `#11`, `#15`)**

#### `KB-07` — `investigate_card` Menelan Error Qdrant Menjadi "SOP-Gap" & Hardcode `segment: None`
- **Severity:** `High`
- **Bukti:** `crates/triage-engine/src/api/handlers/kanban.rs:357,363-366,371`
- **Akar Masalah & Dampak:** (1) Baris `363-366` menangkap error dari `retriever.search` dan mengubahnya diam-diam menjadi `Vec::new()`, sehingga saat Qdrant/embedder mengalami gangguan, AI justru mencatat hasil palsu `"Tidak ada SOP cocok — perlukan tinjauan SOP-Gap"`. (2) Baris `357` dan `371` meng-hardcode `segment: None` dan `SopSegment::General` tanpa memanfaatkan petunjuk segmen (`EBIS`/`RETAIL`/`WIBS`) dari judul, deskripsi, atau label kartu.
- **Fix Spec:** Saat mengekstrak fungsi investigasi ke `src/kanban/`, bedakan error retrieval (kembalikan error atau tulis catatan kegagalan retrieval eksplisit, bukan SOP-Gap) dan infer `segment` hint dari label/judul/deskripsi kartu.
- **Status:** **Wave 4 P1 Escalated → `@kanban-be` (Board `#18`)**

#### `KB-08` — Tidak Ada Optimistic Locking (`expected_version`) pada Update/Move Kartu
- **Severity:** `Medium`
- **Bukti:** `crates/triage-engine/src/api/handlers/kanban.rs:204-251`
- **Akar Masalah & Dampak:** Dua admin (atau admin + worker `auto-triage`) yang menyunting atau memindahkan kartu yang sama secara bersamaan akan saling menimpa perubahan terakhir secara diam-diam (*lost update*).
- **Fix Spec:** Tambahkan kolom `version INT NOT NULL DEFAULT 1` pada `kanban_cards` dan field opsional `expected_version` pada `PATCH` & `POST /move` yang mengembalikan `409 Conflict` bila versi tidak cocok.
- **Status:** **Deferred (Wave 5 — Multi-Admin Concurrency Hardening)**

#### `KB-09` — Deduplikasi Kartu Feedback Rapuh & Kurang Indeks Relasi/Filter Server-Side
- **Severity:** `Medium`
- **Bukti:** `crates/triage-engine/src/api/handlers/feedback.rs:213-232`, `crates/triage-engine/src/api/handlers/kanban.rs:82-159`, `crates/triage-engine/migrations/0014_workflows_and_kanban.sql:126`
- **Akar Masalah & Dampak:** (1) `feedback.rs:213-232` mencegah kartu duplikat dengan memindai 100 kartu `sop_gap` pertama via pencarian substring pada `description` — akan gagal jika kartu `sop_gap` melebihi 100 atau deskripsi diedit. (2) `linked_gap_id` belum memiliki indeks/FK. (3) Endpoint `GET /cards` belum mendukung filter server-side `q`, `label`, `assignee_user_id`.
- **Fix Spec:** Tambah kolom `linked_feedback_id UUID NULL` dengan `UNIQUE` partial index, indeks pada `linked_gap_id`, dan parameter query `q`/`label`/`assignee_user_id` di `GET /api/v1/admin/kanban/cards`.
- **Status:** **Deferred (Wave 5 — Skala Operasional Produksi)**

#### `KB-10` — `BoardAssistantPane` Tidak Merender `CitationCardList` & `triage.notices`, serta Arsip Tanpa Konfirmasi/Undo
- **Severity:** `Medium`
- **Bukti:** `web/src/features/admin/BoardAssistantPane.tsx:185-200`, `web/src/features/admin/KanbanBoardPage.tsx:253-274`
- **Akar Masalah & Dampak:** Jawaban asisten AI di panel kanan Kanban tidak menampilkan kartu sitasi SOP maupun banner peringatan (`notices`), sehingga admin tidak dapat memverifikasi sumber SOP langsung dari papan. Selain itu, tombol `Arsipkan` langsung mengarsipkan kartu tanpa konfirmasi atau tombol *Undo*.
- **Fix Spec:** Render `<CitationCardList>` ringkas & notice banner di `BoardAssistantPane`, dan tambahkan toast *Undo* atau dialog konfirmasi saat mengarsipkan kartu.
- **Status:** **Deferred (Wave 5)**

#### `KB-11` — Drag-and-Drop Reorder Posisi Kartu Dalam Satu Kolom Belum Dipersist
- **Severity:** `Low`
- **Bukti:** `web/src/features/admin/KanbanBoardPage.tsx` (move antar kolom ada, belum ada pengurutan `position` antar kartu dalam satu kolom)
- **Akar Masalah & Dampak:** Admin belum dapat menyusun prioritas visual urutan kartu secara manual di dalam kolom yang sama lewat drag-and-drop.
- **Fix Spec:** Kirim `position` target ke endpoint `POST /cards/{id}/move` saat drop di atas kartu saudara dalam kolom yang sama.
- **Status:** **Deferred (Wave 5)**

---

## Bagian C — Evaluasi Fungsi Chat

### C.1 Kondisi Baseline (`901287c`)
Antarmuka chat triage (`web/src/features/triage/*`) sudah terintegrasi penuh dengan mesin state `INTERVIEW → CONFIRM → VERDICT`, SSE streaming, early citations (tampil sebelum decode LLM selesai), `PasteLogDrawer` dengan secret scrubbing, `FeedbackControls`, dan `HandoverModal`. Celah terbesar berada pada kepatuhan pembaruan post-stream, kontinuitas sesi lintas-turn, dan produktivitas operator saat menangani antrean tiket harian.

### C.2 Daftar Gap Fungsi Chat

#### `CH-01` — Bug Kepatuhan SSE `REPLY_SANITIZED` Tidak Menimpa Draft Streamed & Label Error Kurang
- **Severity:** `High`
- **Bukti:** `crates/triage-engine/src/api/handlers/sessions.rs:1739-1743,1944-1953`, `web/src/features/triage/useTriageSession.ts:206-207`, `web/src/features/triage/MessageList.tsx:15-35`
- **Akar Masalah & Dampak:** Jika guard pasca-stream (`claims_direct_execution` ADR-002 atau `sanitize_prompt_leak`) mendeteksi pelanggaran setelah token terlanjur dikirim ke browser, backend memancarkan `event: notice` dengan `code: "REPLY_SANITIZED"` dan `message: <sanitized_reply>`. Namun `useTriageSession.ts:206-207` hanya mendorongnya ke `state.notices` tanpa mengganti `content` pesan assistant yang sedang tampil! Dampaknya ganda: teks yang melanggar Zero-DB/guardrail tetap terlihat di gelembung chat, sementara jawaban markdown lengkap malah muncul di banner peringatan tanpa label `REPLY_SANITIZED`. Selain itu, `MessageList.tsx:15-27` belum memiliki label terlokalisasi untuk `SESSION_TOKEN_BUDGET_EXHAUSTED` (yang mulai aktif lintas-turn pada Wave 4).
- **Fix Spec:** Di `useTriageSession.ts`, saat menerima `notice.code === "REPLY_SANITIZED"`, ganti `content` pesan assistant aktif dengan `notice.message` dan simpan notice pendek terlokalisasi (`"Jawaban disesuaikan agar tetap patuh pada pedoman keamanan & advisory."`); tambahkan `REPLY_SANITIZED` ke `NOTICE_LABEL` dan `SESSION_TOKEN_BUDGET_EXHAUSTED` ke `ERROR_LABEL` di `MessageList.tsx`.
- **Status:** **Wave 4 P1 Escalated → `@chat-ui` (Board `#17`)**

#### `CH-02` — Tidak Ada Follow-Up Suggestion Chips (`event: suggestions`)
- **Severity:** `High`
- **Bukti:** `crates/triage-engine/src/api/sse.rs`, `web/src/lib/api/sse.ts`, `web/src/features/triage/MessageList.tsx`
- **Akar Masalah & Dampak:** Setelah menerima jawaban triage atau daftar prasyarat SOP, operator harus mengetik ulang pertanyaan lanjutan secara manual (seperti langkah verifikasi, parameter error terkait, atau permintaan draft handover), memperlambat alur kerja di meja operasional.
- **Fix Spec:** Backend (`chat-be`) memancarkan `event: suggestions` (`{"items": string[]}`, 0..=3 saran Bahasa Indonesia `<= 120` karakter, ter-scrub, diturunkan secara deterministik dari heading SOP tersitasi/slot kosong tanpa panggilan LLM tambahan) setelah `citations` dan sebelum `done`. Frontend (`chat-ui`) mem-parsing event tersebut di `sse.ts` dan merender chip 1-klik di bawah pesan assistant terakhir (nonaktif saat streaming).
- **Status:** **Covered in Wave 4 (`chat-be` + `chat-ui`, Board `#14`)**

#### `CH-03` — Persistensi Budget Token & `SessionDigest` Lintas-Turn (Lihat juga `AG-01`)
- **Severity:** `High`
- **Bukti:** `crates/triage-engine/src/api/handlers/sessions.rs:799-845`
- **Akar Masalah & Dampak:** Percakapan chat multi-turn panjang kehilangan ringkasan otomatis di turn berikutnya dan tidak menegakkan kuota token sesi.
- **Fix Spec:** Diselesaikan bersama `AG-01` melalui migrasi `0016_session_digest_and_tokens.sql` dan `with_initial_session_state`.
- **Status:** **Covered in Wave 4 (`chat-be`)**

#### `CH-04` — Produktivitas Chat Operator (Salin Jawaban, Shortcut Keyboard, Quick Segment Pills & Visual Stage)
- **Severity:** `Medium`
- **Bukti:** `web/src/features/triage/MessageList.tsx:150-180`, `web/src/features/triage/GuidedEmptyState.tsx:53,132`, `web/src/features/triage/StageProgressBar.tsx:45-60`
- **Akar Masalah & Dampak:** (1) Operator tidak bisa menyalin jawaban SOP/langkah troubleshooting dengan 1 klik (hanya ada tombol salin di dalam blok kode). (2) Tidak ada shortcut keyboard standar (`/` fokus composer, `Ctrl/Cmd+Enter` kirim, `Escape` tutup `PasteLogDrawer`/lightbox). (3) `GuidedEmptyState.tsx:132` menyembunyikan contoh pertanyaan sampai pill diklik dan baris `53` diam-diam mengasumsikan `GENERAL`. (4) Perbedaan visual tahap `INTERVIEW` / `CONFIRM` / `VERDICT` dan progres streaming masih lemah.
- **Fix Spec:** Tambah tombol `Salin` (`Tersalin`) ber-`aria-label` pada pesan assistant, pasang Quick Segment Pills (`EBIS`/`RETAIL`/`WIBS`/`GENERAL`) + starter prompts terstruktur yang langsung terlihat, implementasikan shortcut keyboard aksesibel, serta pertajam indikator stage & streaming progress di Context Bar.
- **Status:** **Covered in Wave 4 (`chat-ui`)**

#### `CH-05` — Tidak Ada Auto-Scroll Cerdas Saat Token Streaming
- **Severity:** `Medium`
- **Bukti:** `web/src/features/triage/TriageWorkspacePage.tsx:370-392`, `web/src/features/admin/BoardAssistantPane.tsx:177-203`
- **Akar Masalah & Dampak:** Ketika jawaban panjang mulai mengalir dari `llama.cpp`, area percakapan tidak otomatis menggulir mengikuti pesan terbaru sehingga operator harus menggulir manual berkali-kali.
- **Fix Spec:** Tambahkan `useEffect` auto-scroll yang hanya aktif bila pengguna sudah berada dekat bagian bawah container (`sticky-bottom`), berhenti otomatis jika pengguna sedang menggulir ke atas membaca pesan lama, disertai tombol melayang `Ke pesan terbaru`.
- **Status:** **Deferred (Wave 5)**

#### `CH-06` — Belum Ada Tombol 1-Klik `CONFIRM` (`Ya, sesuai` / `Belum sesuai`) dan Tombol Retry Turn Gagal
- **Severity:** `Medium`
- **Bukti:** `web/src/features/triage/MessageList.tsx:135-144`, `web/src/features/triage/TriageWorkspacePage.tsx:337-343`
- **Akar Masalah & Dampak:** Saat state berada di `CONFIRM`, operator tetap harus mengetik "ya" atau "belum" secara manual. Begitu pula saat turn gagal karena timeout/koneksi, tidak ada tombol `Coba lagi` untuk mengirim ulang pertanyaan terakhir.
- **Fix Spec:** Tampilkan tombol aksi cepat kontekstual `Ya, lanjut ke solusi` / `Belum, perbaiki konteks` saat `stage === "CONFIRM"` (tidak sedang streaming) dan tombol `Coba lagi` pada banner error non-budget.
- **Status:** **Deferred (Wave 5)**

#### `CH-07` — Label Sidebar Sesi Berupa UUID Mentah (`Sesi <8-char>`) & Pencarian Terbatas
- **Severity:** `Medium`
- **Bukti:** `web/src/features/triage/SessionSidebar.tsx:48-51,98,228`
- **Akar Masalah & Dampak:** Daftar riwayat menampilkan `Sesi a1b2c3d4` yang tidak bermakna bagi operator saat mencari kasus sebelumnya; kotak pencarian juga disembunyikan hingga jumlah sesi `>= 6` dan tidak mencari isi pesan/judul gejala.
- **Fix Spec:** Simpan `title` ringkas otomatis (diambil dari kalimat pertanyaan pertama ter-scrub maks 60 karakter) di `triage_sessions`, tampilkan di sidebar bersama badge segmen, dan selalu tampilkan input pencarian untuk daftar riwayat.
- **Status:** **Deferred (Wave 5)**

#### `CH-08` — Handover Note Kurang Kaya Konteks Operasional
- **Severity:** `Medium`
- **Bukti:** `crates/triage-engine/src/api/handlers/sessions.rs:2191-2205`, `crates/triage-engine/src/mcp/tools/handover.rs:56-93`
- **Akar Masalah & Dampak:** Output Markdown Handover Note saat ini hanya mencantumkan `doc_id` mentah dan hash SHA-256 tanpa mencantumkan ringkasan gejala, komponen/error code (`ORA-*`/`SBL-*`), nama file SOP ramah-baca, serta langkah yang sudah dikonfirmasi operator.
- **Fix Spec:** Perkaya template Handover Note dengan slot terisi (`segment`, `symptom`, `error_codes`, `environment`), judul/nama file dokumen SOP tersitasi, dan ringkasan langkah terverifikasi (tetap melalui `scrub_secrets`).
- **Status:** **Deferred (Wave 5)**

#### `CH-09` — Tidak Ada Eskalasi 1-Klik ke Kanban dari Chat & Ekspor Transkrip
- **Severity:** `Medium`
- **Bukti:** `web/src/features/triage/TriageWorkspacePage.tsx` (belum ada aksi buat kartu Kanban dari sesi aktif / ekspor `.md`)
- **Akar Masalah & Dampak:** Saat chat mencapai `NO_SOP_MATCH` atau `VERDICT` yang butuh tindak lanjut tim, admin/lead harus berpindah halaman dan menyalin konteks secara manual ke `/admin/board`.
- **Fix Spec:** Tambahkan tombol `Eskalasi ke Kanban` (untuk `admin_sop`, otomatis mengisi `chat_session_id` dan ringkasan ter-scrub) serta tombol `Ekspor Markdown` untuk arsip tiket internal.
- **Status:** **Deferred (Wave 5)**

#### `CH-10` — Tidak Ada Badge Indikator Saat Log Terlampir di `PasteLogDrawer` yang Tertutup
- **Severity:** `Low`
- **Bukti:** `web/src/features/triage/PasteLogDrawer.tsx:36`
- **Akar Masalah & Dampak:** Jika operator menempelkan log error lalu menutup drawer sebelum mengirim pesan, tidak ada indikator jumlah karakter/baris pada tombol toggle sehingga operator lupa bahwa log masih terlampir.
- **Fix Spec:** Tampilkan badge hitungan baris/karakter (misal `Log terlampir · 420 kar`) pada tombol toggle `PasteLogDrawer` saat isi non-kosong.
- **Status:** **Deferred (Wave 5)**

#### `CH-11` — Progres Eksekusi MCP Tool Belum Tampil Live di UI Chat (Lihat juga `AG-14`)
- **Severity:** `Low`
- **Bukti:** `crates/triage-engine/src/api/sse.rs:90-107`, `web/src/features/triage/MessageList.tsx`
- **Akar Masalah & Dampak:** Operator tidak mengetahui apakah asisten sedang mencari SOP, membaca dokumen, atau memeriksa kartu Kanban saat menunggu respons.
- **Fix Spec:** Setelah backend memancarkan `tool_call`/`tool_result` (`AG-14`), tampilkan chip status minimalis non-teknis di area progres streaming.
- **Status:** **Deferred (Wave 5)**

---

## Bagian D — Evaluasi Design UI/UX

### D.1 Kondisi Baseline (`901287c`)
Portal web OpenDesign (`web/`) memiliki arsitektur token warna & tipografi yang rapi (`tokens.css`), pemakaian `SafeMarkdown` tanpa `dangerouslySetInnerHTML`, nol host eksternal (`check:offline` lulus 100%), dan bundle terjaga di bawah 500 kB (`375 kB`). Meski hasil `axe-core` otomatis mencatat 0 error, inspeksi kode manual menemukan celah aksesibilitas keyboard WCAG 2.2 AA, kepadatan antarmuka mobile/Kanban, dan UX halaman admin yang belum ramah pengguna non-developer.

### D.2 Daftar Gap Design UI/UX

#### `UX-01` — Pelanggaran WCAG 2.2 AA 2.4.7 (Focus Visible) pada `PasteLogDrawer`
- **Severity:** `High`
- **Bukti:** `web/src/features/triage/PasteLogDrawer.tsx:48`, `web/src/features/triage/triage.module.css:727,953-961`
- **Akar Masalah & Dampak:** Textarea `#paste-log` memakai class `.textarea` yang mendefinisikan `outline: none` (`triage.module.css:727`) dengan asumsi wrapper-nya memberi cincin `:focus-within` seperti pada `.composerBox`. Namun `.drawer` (`triage.module.css:953-961`) tidak memiliki aturan `:focus-within` maupun `:focus-visible`, sehingga pengguna keyboard sama sekali tidak melihat indikator fokus saat mengetik di Paste Log.
- **Fix Spec:** Tambahkan aturan `.drawer:focus-within` atau `.drawer .textarea:focus-visible` dengan border aksen dan `box-shadow` focus ring berkontras tinggi sesuai token `tokens.css`.
- **Status:** **Wave 4 P1 Escalated → `@chat-ui` (Board `#17`)**

#### `UX-02` — Form Konfigurasi Node Workflow Berupa `<textarea>` JSON Mentah
- **Severity:** `High`
- **Bukti:** `web/src/features/admin/WorkflowsPage.tsx:554-562`
- **Akar Masalah & Dampak:** Admin SOP harus menyunting string JSON mentah secara manual untuk setiap tipe node (`rag_sop_investigate`, `condition_branch`, `create_kanban_card`, `schedule_trigger`, dll.), sangat rawan salah ketik sintaks dan memperlambat adopsi Visual Workflow Editor.
- **Fix Spec:** Bangun Schema-Driven Node Config Form untuk 8 jenis node utama di `WorkflowsPage.tsx` (dengan input terstruktur, dropdown opsi, validasi inline) beserta tombol toggle untuk tetap dapat melihat/menyunting JSON mentah bagi power user.
- **Status:** **Covered in Wave 4 (`agent-be`)**

#### `UX-03` — Kepadatan Kartu Kanban (Deskripsi Tanpa Clamp + 6–7 Tombol Inline) & Overflow Mobile 390px
- **Severity:** `High`
- **Bukti:** `web/src/features/admin/KanbanBoardPage.tsx:769-885`, `web/src/features/admin/KanbanBoardPage.module.css:87-95,265-272`
- **Akar Masalah & Dampak:** Setiap kartu merender `card.description` tanpa `line-clamp` (kartu yang sudah diinvestigasi AI memanjang ratusan piksel ke bawah) dan menumpuk 6–7 tombol aksi sekaligus di badan kartu. Di layar 390px, grid 5 kolom + split assistant pane menimbulkan kepadatan ekstrem dan scroll horizontal yang melelahkan.
- **Fix Spec:** Batasi pratinjau deskripsi pada kartu dengan 2–3 baris (`-webkit-line-clamp`), pindahkan kontrol detail/edit/relasi/komentar/checklist ke `KanbanCardDrawer`, dan tampilkan hanya badge ringkas (prioritas, label, due date, progres checklist, 1 tombol buka detail/AI) pada kartu papan.
- **Status:** **Covered in Wave 4 (`kanban-fe`)**

#### `UX-04` — Halaman Kurasi `AssetsReviewPage` Belum Punya UI Bulk-Review & `DocumentsPage` Tanpa Upload SOP
- **Severity:** `High`
- **Bukti:** `web/src/features/admin/AssetsReviewPage.tsx:1-316` vs `crates/triage-engine/src/api/handlers/admin.rs:505-636`; `web/src/features/admin/DocumentsPage.tsx:1-464`
- **Akar Masalah & Dampak:** Backend sudah menyediakan endpoint `POST /api/v1/admin/assets/bulk-review` (`admin.rs:505-636`), tetapi `AssetsReviewPage.tsx` hanya mendukung klik satu per satu. Mengkurasi **2.910 screenshot `pending_review`** (`T10`) secara satu-per-satu tidak realistis secara ergonomis. Selain itu, `DocumentsPage.tsx` belum memiliki formulir unggah dokumen SOP langsung dari portal admin.
- **Fix Spec:** Tambahkan checkbox seleksi multi-item + toolbar aksi massal (`Setujui terpilih` / `Tolak terpilih` / `Pilih semua di halaman` memanggil `bulk-review`) beserta filter per dokumen di `AssetsReviewPage.tsx`; tambahkan dialog unggah SOP aman di `DocumentsPage.tsx`.
- **Status:** **Deferred (Wave 5 — Akselerator Kurasi `T10` Owner)** *(CLI/script + API bulk-review sudah tersedia di backend untuk `T10`)*

#### `UX-05` — `AppShell` Tanpa Media Query Mobile (`<= 640px`), `aria-current` Sub-Nav, dan Audit Kontras/Spacing
- **Severity:** `Medium`
- **Bukti:** `web/src/components/AppShell.module.css:22-136`, `web/src/components/AppShell.tsx:133`
- **Akar Masalah & Dampak:** `AppShell.module.css` tidak memiliki aturan responsif untuk layar kecil (`<= 640px`): header atas + sub-navigasi admin membungkus menjadi 3–4 baris tinggi dan padding horizontal `48px` menyempitkan ruang konten di viewport `390px`. Selain itu, tautan admin bersarang di `AppShell.tsx:133` belum konsisten menyetel `aria-current="page"`.
- **Fix Spec:** Tambahkan breakpoint responsif `<= 640px` di `AppShell.module.css` (padding rapat, tab horizontal scrollable atau menu ringkas), perbaiki `aria-current`, serta audit kontras, focus-visible, dan kesetaraan dark/light di `tokens.css` & `triage.module.css`.
- **Status:** **Covered in Wave 4 (`chat-ui`)**

#### `UX-06` — `<ReactFlow>` Tidak Mengikuti Mode Gelap (`data-theme="dark"`)
- **Severity:** `Medium`
- **Bukti:** `web/src/features/admin/WorkflowCanvas.tsx:160-176`
- **Akar Masalah & Dampak:** Komponen `<ReactFlow>` tidak menerima prop `colorMode`, sehingga `<Controls>` dan `<MiniMap>` tetap tampil terang menyilaukan saat portal berada di tema gelap.
- **Fix Spec:** Baca tema aktif (`dark`/`light`) dan teruskan ke `colorMode` pada `<ReactFlow>` serta sesuaikan warna latar/border MiniMap dengan CSS custom properties dari `tokens.css`.
- **Status:** **Wave 4 Escalated (Best-Effort) → `@agent-be` (Board `#19`) / Fallback Wave 5**

#### `UX-07` — Pilihan Tema Gelap/Terang Tidak Persisten & Mengabaikan `prefers-color-scheme`
- **Severity:** `Medium`
- **Bukti:** `web/src/components/AppShell.tsx:72-94`
- **Akar Masalah & Dampak:** Preferensi tema pengguna kembali ke default setiap kali halaman dimuat ulang dan tidak menghormati pengaturan OS `prefers-color-scheme: dark`.
- **Fix Spec:** Simpan pilihan tema di `localStorage` (dengan fallback `window.matchMedia('(prefers-color-scheme: dark)')` saat belum ada pilihan eksplisit) dan sinkronkan atribut `data-theme` sebelum render pertama untuk mencegah *flash of unstyled theme*.
- **Status:** **Deferred (Wave 5)**

#### `UX-08` — Format Timestamp ISO-8601 Mentah & Label Teknis di Tabel Admin
- **Severity:** `Medium`
- **Bukti:** `web/src/features/admin/DocumentsPage.tsx:302`, `web/src/features/admin/GapsPage.tsx:211`, `web/src/features/admin/AuditPage.tsx:164,180,258`, `web/src/features/admin/FeedbackPage.tsx:155`
- **Akar Masalah & Dampak:** Empat halaman admin menampilkan string ISO mentah (`2026-12-14T08:45:20.123456Z`) ketimbang tanggal lokal ramah-baca, dan `AuditPage.tsx:164,180` menampilkan label teknis mentah `from_seq`/`to_seq`.
- **Fix Spec:** Buat helper bersama `formatDateTimeId(iso)` berbasis `Intl.DateTimeFormat('id-ID', ...)` (dengan tooltip ISO lengkap di `title`) dan terjemahkan label filter `AuditPage` menjadi `Urutan Awal` / `Urutan Akhir`.
- **Status:** **Deferred (Wave 5)**

#### `UX-09` — Placeholder Loading Berupa Teks Polos Tanpa Skeleton
- **Severity:** `Low`
- **Bukti:** `web/src/features/triage/TriageWorkspacePage.tsx:336`, `web/src/features/triage/SessionSidebar.tsx:194`
- **Akar Masalah & Dampak:** Saat memuat daftar sesi atau riwayat pesan, tampilan hanya menampilkan string teks statis yang menyebabkan pergeseran tata letak (*layout shift*) saat data masuk.
- **Fix Spec:** Ganti teks loading polos dengan komponen skeleton CSS ringan (`prefers-reduced-motion` aware) yang menjaga dimensi layout tetap stabil.
- **Status:** **Deferred (Wave 5)**

#### `UX-10` — Aksi Destruktif Ringan (`Arsipkan` Kartu) Tanpa Konfirmasi / Undo (Lihat juga `KB-10`)
- **Severity:** `Low`
- **Bukti:** `web/src/features/admin/KanbanBoardPage.tsx:253-274`
- **Akar Masalah & Dampak:** Klik tak sengaja pada tombol arsip langsung menghilangkan kartu dari tampilan aktif.
- **Fix Spec:** Sediakan toast `Kartu diarsipkan — Urungkan` selama 5 detik atau modal konfirmasi ringan dengan fokus keyboard otomatis.
- **Status:** **Deferred (Wave 5)**

---

## Bagian E — Matriks Master Prioritas, Cakupan Wave 4 & Deferred Roadmap

### E.1 Ringkasan Statistik Temuan

| Domain | Critical | High | Medium | Low | Total | Covered / Escalated di Wave 4 | Deferred |
| :--- | :---: | :---: | :---: | :---: | :---: | :---: | :---: |
| **(A) AI Agentic + RAG** | 0 | 8 | 4 | 2 | **14** | 7 (`chat-be`, `agent-be`, `kanban-be`) | 7 |
| **(B) Proses Kanban** | 0 | 7 | 3 | 1 | **11** | 7 (`kanban-be`, `kanban-fe`, `agent-be`) | 4 |
| **(C) Fungsi Chat** | 0 | 3 | 6 | 2 | **11** | 4 (`chat-be`, `chat-ui`) | 7 |
| **(D) Design UI/UX** | 0 | 4 | 4 | 2 | **10** | 5 (`chat-ui`, `kanban-fe`, `agent-be`) | 5 |
| **Total (termasuk 3 cross-ref)** | **0** | **22** *(21 unik)* | **17** *(17 unik)* | **7** *(5 unik)* | **46** *(43 unik)* | **23 entri (22 unik: 19 High, 3 Med)** | **23 entri (21 unik)** |

*(Catatan: 3 item merupakan referensi silang lintas domain — `CH-03`↔`AG-01` [High], `CH-11`↔`AG-14` [Low], dan `UX-10`↔`KB-10` [Low] — sehingga jumlah celah unik adalah **43 temuan**, dan **19 dari 21 temuan `High` unik** ditangani langsung di Wave 4! Dua temuan `High` yang sengaja ditunda adalah `AG-08` karena ketergantungan hardware GPU/vLLM dan `UX-04` karena endpoint backend bulk-review + skrip sudah tersedia untuk kurasi `T10`.)*

### E.2 Tabel Pemetaan Lengkap Semua Temuan

| ID | Domain | Severity | Ringkasan Gap (`file:line` di `901287c`) | Penugasan / Status | Justifikasi Jika Deferred |
| :--- | :--- | :---: | :--- | :--- | :--- |
| `AG-01` | Agent/RAG | `High` | `session_tokens` & `SessionDigest` reset tiap turn (`sessions.rs:799-845`, `agent_loop.rs:913-952`) | **Wave 4: `chat-be`** | — |
| `AG-02` | Agent/RAG | `High` | Feedback `unhelpful` tidak invalidasi episode memori (`feedback.rs:171-180`, `memory/service.rs:676-800`) | **Wave 4: `chat-be`** | — |
| `AG-03` | Agent/RAG | `High` | Tidak ada adjacent-chunk window `chunk_index ± 1` (`sop-memory-rag/src/engine.rs:580-657`) | **Wave 4: `chat-be`** | — |
| `AG-04` | Agent/RAG | `High` | `hermes-eval` tidak menulis `regression_case_yaml` (`proposal/engine.rs:425-457`, `pipeline.rs:145-155`) | **Wave 4: `agent-be`** | — |
| `AG-05` | Agent/RAG | `High` | Workflow DAG tanpa `EdgeBranch::OnError` & eksekusi serial (`graph.rs:79-84`, `executor.rs:200,364-404`) | **Wave 4: `agent-be` + `kanban-fe`** | — |
| `AG-06` | Agent/RAG | `High` | `triage-automation.rs:184-191` tanpa `.with_retriever(...)` | **Wave 4 P1 (`#18`): `kanban-be`** | — |
| `AG-07` | Agent/RAG | `High` | `LocalAiSummarize` (`executor.rs:612-617`) tanpa `<think>` & Zero-DB guard; filter tool admin (`agent_loop.rs:1119`) | **Wave 4 P1 (`#15`,`#19`): `agent-be` + `chat-be`** | — |
| `AG-08` | Agent/RAG | `High` | Active ReAct tool loop, concurrent streaming+verifier, & ONNX reranker (`sessions.rs:1615-1630`, `reranker.rs:78-139`) | **Deferred (GPU)** | Server UAT CPU-only 2 vCPU (`43–90 s`); butuh GPU/vLLM (`Qwen3-14B` + `bge-reranker-v2-m3`) |
| `AG-09` | Agent/RAG | `Medium` | `sigmoid_logit` tidak dipanggil di reranker (`reranker.rs:10-15,121-129`, `engine.rs:634`) | **Deferred (Wave 5)** | Hanya aktif setelah ONNX cross-encoder reranker dinyalakan (`AG-08`) |
| `AG-10` | Agent/RAG | `Medium` | BM25 lexical floor tanpa stemmer/typo (`engine.rs:195-213`); sparse/ColBERT BGE-M3 belum dipakai (`embedder.rs:504`) | **Deferred (Wave 5)** | Optimasi presisi RAG tahap lanjut & memerlukan re-index koleksi `v2` |
| `AG-11` | Agent/RAG | `Medium` | PDF scan terkolaps ke 1 chunk (`chunker.rs:487-509`); parser tabel/JBIG2 (`parser/pdf.rs:73-78,223-243`) | **Deferred (Wave 5)** | Mayoritas SOP aktif sudah terindeks baik (45 dok / 1.561 chunk); peningkatan untuk ingestion baru |
| `AG-12` | Agent/RAG | `Medium` | 2.910 screenshot `pending_review` ber-caption `[NOOP_VISION]` (`vision.rs:61-84`, `retrieval.rs:230-239`) | **Deferred (Owner `T10`)** | Bergantung kurasi manusia Owner (`T10-CURATION-BRIEF.md`) + opsi batch OCR/VLM |
| `AG-13` | Agent/RAG | `Low` | `Confirmation::No` hardcode `HeuristicRouter` (`sessions.rs:1336`) | **Deferred (Wave 5)** | Dampak minor; fallback heuristik masih menangani pola standar |
| `AG-14` | Agent/RAG | `Low` | `ToolCallEvent`/`ToolResultEvent` tidak di-emit (`api/sse.rs:90-107`, `agent_loop.rs:1460-1551`) | **Deferred (Wave 5)** | Selaras dengan aktivasi multi-step ReAct pada hardware GPU |
| `KB-01` | Kanban | `High` | Tidak ada `labels`, `due_at`, `chat_session_id`, `comments`, `checklist` (`0014:107-134`, `kanban.rs:442-448`) | **Wave 4: `kanban-be` + `kanban-fe`** | — |
| `KB-02` | Kanban | `High` | Frontend tidak subscribe SSE `/api/v1/admin/kanban/events` (`kanban.rs:282-311`, `KanbanBoardPage.tsx`) | **Wave 4: `kanban-fe`** | — |
| `KB-03` | Kanban | `High` | `BoardAssistantPane.tsx:26-27` hanya simpan sesi di React state | **Wave 4: `kanban-be` + `kanban-fe`** | — |
| `KB-04` | Kanban | `High` | Belum ada worker background `auto-triage` di `triage-automation.rs` | **Wave 4: `kanban-be`** | — |
| `KB-05` | Kanban | `High` | Tidak ada `KanbanCardDrawer`, clickable relasi, & WIP badge (`KanbanBoardPage.tsx:553-610,769-885`) | **Wave 4: `kanban-fe`** | — |
| `KB-06` | Kanban | `High` | Tidak ada MCP tool `kanban_card_lookup` (`mcp/registry.rs:41-48`) | **Wave 4: `agent-be` + `chat-be`** | — |
| `KB-07` | Kanban | `High` | `investigate_card` telan error Qdrant jadi SOP-Gap & hardcode segment `None` (`kanban.rs:357,363-366,371`) | **Wave 4 P1 (`#18`): `kanban-be`** | — |
| `KB-08` | Kanban | `Medium` | Tidak ada optimistic locking `expected_version` (`kanban.rs:204-251`) | **Deferred (Wave 5)** | Risiko konflik rendah saat UAT 1–2 admin; wajib sebelum multi-admin skala besar |
| `KB-09` | Kanban | `Medium` | Dedup feedback scan 100 kartu (`feedback.rs:213-232`), tanpa indeks `linked_gap_id` & server-side filter (`kanban.rs:82-159`) | **Deferred (Wave 5)** | Aman pada volume awal (`<100` kartu UAT); perlu migrasi indeks saat skala produksi |
| `KB-10` | Kanban | `Medium` | `BoardAssistantPane.tsx:185-200` tanpa `<CitationCardList>`/`notices`; arsip tanpa Undo (`KanbanBoardPage.tsx:253-274`) | **Deferred (Wave 5)** | Fitur lanjutan kualitas pengalaman papan admin |
| `KB-11` | Kanban | `Low` | Drag-reorder urutan kartu intra-kolom belum persist `position` | **Deferred (Wave 5)** | Prioritas rendah dibanding kolaborasi & real-time sync |
| `CH-01` | Chat | `High` | `REPLY_SANITIZED` tidak menimpa draft streamed (`sessions.rs:1944-1953`, `useTriageSession.ts:206-207`, `MessageList.tsx:15-35`) | **Wave 4 P1 (`#17`): `chat-ui`** | — |
| `CH-02` | Chat | `High` | Belum ada follow-up suggestion chips (`event: suggestions`) | **Wave 4: `chat-be` + `chat-ui`** | — |
| `CH-03` | Chat | `High` | Cross-turn `session_tokens` & `SessionDigest` (`sessions.rs:799-845`) | **Wave 4: `chat-be`** | *(Terkait `AG-01`)* |
| `CH-04` | Chat | `Medium` | Copy Answer, keyboard shortcuts, Quick Segment Pills & visual stage (`MessageList.tsx`, `GuidedEmptyState.tsx`, `StageProgressBar.tsx`) | **Wave 4: `chat-ui`** | — |
| `CH-05` | Chat | `Medium` | Tidak ada auto-scroll cerdas selama streaming (`TriageWorkspacePage.tsx:370-392`, `BoardAssistantPane.tsx:177-203`) | **Deferred (Wave 5)** | Tidak memblokir fungsionalitas inti; mudah ditambahkan tanpa ubah kontrak API |
| `CH-06` | Chat | `Medium` | Tidak ada tombol 1-klik `CONFIRM` & tombol Retry turn gagal (`MessageList.tsx:135-144`, `TriageWorkspacePage.tsx:337-343`) | **Deferred (Wave 5)** | Sebagian terbantu `event: suggestions` di Wave 4; tombol khusus di Wave 5 |
| `CH-07` | Chat | `Medium` | Sidebar menampilkan UUID `Sesi <8-char>` & search tersembunyi `<6` sesi (`SessionSidebar.tsx:48-51,98,228`) | **Deferred (Wave 5)** | Membutuhkan kolom `title` baru di `triage_sessions` |
| `CH-08` | Chat | `Medium` | Handover Note tanpa gejala/error/nama file ramah-baca (`sessions.rs:2191-2205`, `handover.rs:56-93`) | **Deferred (Wave 5)** | Format saat ini tetap aman & terverifikasi SHA-256 untuk UAT |
| `CH-09` | Chat | `Medium` | Tidak ada eskalasi 1-klik ke Kanban & ekspor transkrip `.md` | **Deferred (Wave 5)** | Eskalasi otomatis via tombol `Perlu perbaikan` sudah berjalan |
| `CH-10` | Chat | `Low` | `PasteLogDrawer.tsx:36` tanpa badge indikator saat terlipat | **Deferred (Wave 5)** | Polish ergonomi kecil |
| `CH-11` | Chat | `Low` | Progres live tool call tidak tampil di UI chat (`api/sse.rs:90-107`) | **Deferred (Wave 5)** | Menunggu backend emit `AG-14` |
| `UX-01` | UI/UX | `High` | Pelanggaran WCAG 2.2 AA 2.4.7 di `#paste-log` (`PasteLogDrawer.tsx:48`, `triage.module.css:727,953-961`) | **Wave 4 P1 (`#17`): `chat-ui`** | — |
| `UX-02` | UI/UX | `High` | Konfigurasi node Workflow berupa `<textarea>` JSON mentah (`WorkflowsPage.tsx:554-562`) | **Wave 4: `agent-be`** | — |
| `UX-03` | UI/UX | `High` | Deskripsi Kanban tanpa `line-clamp`, 6–7 tombol inline, padat di 390px (`KanbanBoardPage.*`) | **Wave 4: `kanban-fe`** | — |
| `UX-04` | UI/UX | `High` | `AssetsReviewPage.tsx` tanpa UI bulk-review (API `admin.rs:505-636` sudah ada); `DocumentsPage.tsx` tanpa upload SOP | **Deferred (Wave 5 / `T10`)** | Tidak menghentikan UAT inti; API bulk-review backend sudah aktif dan bisa dibantu script kurasi Owner `T10` |
| `UX-05` | UI/UX | `Medium` | `AppShell.module.css:22-136` tanpa breakpoint `<= 640px`, `aria-current` (`AppShell.tsx:133`), audit kontras/spacing | **Wave 4: `chat-ui`** | — |
| `UX-06` | UI/UX | `Medium` | `<ReactFlow>` tanpa `colorMode` dark theme (`WorkflowCanvas.tsx:160-176`) | **Wave 4 (`#19`): `agent-be` (opsional) / Wave 5** | Jika tidak sempat masuk patch Wave 4 `agent-be`, masuk prioritas pertama Wave 5 |
| `UX-07` | UI/UX | `Medium` | Theme toggle tidak persisten di `localStorage` & abaikan `prefers-color-scheme` (`AppShell.tsx:72-94`) | **Deferred (Wave 5)** | Polish preferensi pengguna |
| `UX-08` | UI/UX | `Medium` | Timestamp ISO mentah (`DocumentsPage`, `GapsPage`, `AuditPage`, `FeedbackPage`) & label `from_seq`/`to_seq` | **Deferred (Wave 5)** | Tidak mempengaruhi integritas data/fungsionalitas |
| `UX-09` | UI/UX | `Low` | Loading teks polos tanpa skeleton (`TriageWorkspacePage.tsx:336`, `SessionSidebar.tsx:194`) | **Deferred (Wave 5)** | Polish visual minor |
| `UX-10` | UI/UX | `Low` | Arsip kartu Kanban tanpa konfirmasi/undo (`KanbanBoardPage.tsx:253-274`) | **Deferred (Wave 5)** | *(Terkait `KB-10`)* |

### E.3 Roadmap Pasca-Wave 4 yang Direkomendasikan

1. **Gerbang Wajib Sebelum Go-Live Produksi (Non-Kode):**
   - **Kurasi Owner (`T10`):** Tinjau & setujui aset screenshot penting (`2.910 pending_review`), arsipkan dokumen `SOP USER (*.pptx)` yang superseded, dan selesaikan evaluasi UAT manusia + persetujuan tertulis pada Section 6 `docs/runbooks/UAT-SIGNOFF-CHECKLIST.md`.
   - **Infrastruktur Intranet:** Reverse proxy Nginx TLS + HSTS dengan sertifikat CA internal serta latihan *Backup & Restore parity drill*.
2. **Wave 5 — Software Polish & Production Scale Hardening:**
   - **Akselerator Admin & Skalabilitas:** UI Bulk-Review di `AssetsReviewPage` (`UX-04`), optimistic locking `expected_version` (`KB-08`), unique `linked_feedback_id` & server-side Kanban filter (`KB-09`), format tanggal `Intl.DateTimeFormat` (`UX-08`), persistensi tema (`UX-07`).
   - **Ergonomi Chat & Presisi RAG:** Auto-scroll streaming (`CH-05`), tombol 1-klik `CONFIRM`/Retry (`CH-06`), auto-title sesi (`CH-07`), Handover Note kaya konteks (`CH-08`), 1-klik eskalasi Kanban (`CH-09`), BM25 stemmer/typo floor (`AG-10`), filter `[NOOP_VISION]` (`AG-12`), dan chunking per halaman untuk PDF scan (`AG-11`).
3. **Upgrade Opsional Hardware GPU (`vLLM`):**
   - Hanya diperlukan bila organisasi membutuhkan **TTFT < 3 detik**, **active multi-step ReAct**, dan **cross-encoder reranking** (`AG-08`, `AG-09`, `AG-14`). Disarankan mengganti inferensi CPU `Qwen3-1.7B` dengan `vLLM` + `Qwen3-14B` serta mengaktifkan `bge-reranker-v2-m3` ONNX dengan kalibrasi `sigmoid_logit`.
