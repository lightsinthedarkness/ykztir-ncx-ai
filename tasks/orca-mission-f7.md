# ORCA FINAL MISSION — MO NCX SOP Triage AI (`ykztir-ncx-ai`) Pre-UAT Optimization, RAG Tuning, Colab Zero-Login & UI/UX Ergonomics

Bertindaklah sebagai **Orca Lead Coordinator** di tab **Hermes Agent (`deepseek-v4.1-flash:free`)** untuk repositori `c:\Users\Administrator\LLM` (`ykztir-ncx-ai`, Design 2.5 — 100% Pure Rust Backend + OpenDesign React Portal).

Tujuan akhir misi ini: menyelesaikan seluruh perbaikan **RAG/Retrieval, Latency/Performance, Colab Zero-Login-Prompt (`ops_real`), dan 7 perbaikan UI/UX** secara end-to-end dengan standar **zero-error**, lalu mem-build, memverifikasi, dan men-deploy ke **UAT `lightvela-vm`** sehingga Owner dapat langsung melakukan **testing Live UAT** di browser segera setelah misi selesai.

---

## 0. Aturan Keras & Batasan (Non-Negotiable)

1. **Startup Wajib:** Sebelum menyentuh kode, baca `AGENTS.md`, `CONSTRAINTS.md`, `progress.md`, `feature_list.json`, dan `docs/audit/PHASE-6B-FINAL-ACCEPTANCE.md` (jangan mengerjakan ulang item Phase 6B `F6.1–F6.4` yang sudah ditutup).
2. **Invarian proyek yang DILARANG dilanggar:**
   - **100% Pure Rust Backend (`ADR-003`)** & **Zero Direct DB / Zero Prod SSH (`ADR-002`)** — dilarang menambah driver Oracle/SSH atau memanggil `sqlplus`/`ssh`.
   - **Dilarang melemahkan `CONSTRAINTS.md`**, menghapus/men-skip tes (`#[ignore]`), atau menambah `#[allow(...)]` / `@ts-ignore` / `eslint-disable`.
   - **Zero secrets / PII / cookie / token leaks** di kode, notebook, tes, log, chunk, audit, dan OTel Langfuse (`gitleaks` git & `--no-git` wajib `0`).
   - **Hanya deploy ke UAT `lightvela-vm`** (wajib backup binary & `web/dist` sebelum replace). **DILARANG deploy ke produksi**, **DILARANG menyentuh host lain** (`oracle-vm`, `muse-docker`, dll.) atau `C:\Users\Administrator\web`.
   - **Batas wewenang Owner (JANGAN dilanggar):**
     - Jangan mengubah `docs/runbooks/UAT-SIGNOFF-CHECKLIST.md` baris `42–43` atau Section 6 (`81–87`).
     - Jangan memalsukan `human_validated: true` pada `120` kasus di `evals/holdout_dataset/`.
     - Jangan melakukan auto-approve massal pada `2.908` aset `pending_review` (hanya bangun fitur bantu prioritas kurasi & jalankan dry-run audit).
     - Jangan mengklaim eksekusi Colab GPU jika GPU tidak benar-benar dijalankan — pastikan 3 notebook + `ops_real` 100% siap jalan tanpa prompt login & tandai status eksekusi GPU secara jujur (`ready, unverified` bila belum dijalankan di GPU).
3. **Strict Step & Phase Discipline (`AGENTS.md`):**
   - Urutan wajib: **Spec (`spec/SPEC-F7-uat-readiness-ux-perf.md`) -> Plan (`tasks/plan-F7-uat-readiness-ux-perf.md`) -> Todo (`tasks/todo-F7-uat-readiness-ux-perf.md`) -> TDD Slice (`RED -> GREEN -> REFACTOR`) -> Cross-Lab Adversarial Review -> Zero-Error Gate -> UAT Deploy & Live Proof -> Close-Out**.
   - **Dilarang lanjut ke slice berikutnya** selama slice saat ini masih memiliki error, warning, tes gagal, atau temuan `CRITICAL`/`HIGH`/`MEDIUM` yang belum tertutup.
   - **Anti-Hallucination & Evidence Floor:** Jangan pernah mengklaim `PASS`/`verified`/`done` tanpa menyertakan perintah aktual & output teramati dari sesi ini. Pisahkan **Observed / Calculated / Proposed / Unverified**.

---

## 1. Orkestrasi Model (Hermes DeepSeek Free sebagai Coordinator + Coding · Codex & AGY sebagai Spec/Cross-Lab Reviewer) & Adaptive Thinking

Gunakan tab **Hermes (`deepseek-v4.1-flash:free`)** ini sebagai **Orca Lead Coordinator** (hemat biaya), dispatch worker melalui `orca` CLI (`orca orchestration ...` / `orca agent launch` / `delegate_task`), dan sesuaikan level *thinking/reasoning* dengan kompleksitas konteks tiap tugas. **Dilarang self-approval:** setiap hasil coding **DeepSeek (Hermes)** wajib diaudit *fresh-context* lintas-lab oleh **Codex** dan/atau **AGY**:

| Fase / Slice | Role Eksekusi (Worker) | Cross-Lab Reviewer (Fresh Context) | Level Thinking / Reasoning |
| :--- | :--- | :--- | :--- |
| **Koordinasi Global (Orca Run)** | **Hermes (`deepseek-v4.1-flash:free`)** sebagai Coordinator | — | **`medium`–`high`** (perencanaan, dispatch, & verifikasi bukti) |
| **Phase 0–1:** Audit baseline, Spec, Plan, & Todo (`SPEC/plan/todo-F7`) | **AGY** (atau **Codex**) via `orca` | **Codex** (bila AGY penulis) / **AGY** (bila Codex penulis) | **`high`** (konteks arsitektur lintas Rust + React + UAT) |
| **Slice 1 (RAG + Colab Zero-Login):** Kamus normalisasi NCX + fix `NCX-SOP-009` (`40/41 -> 41/41`) + Colab Zero-Login-Prompt (`AUTO_MOUNT_DRIVE=False`, `userdata`) + dry-run Top-20 aset | **DeepSeek (via Hermes)** | **Codex** + **AGY** | **`high`** (presisi algoritma retrieval, admission gate, & keamanan notebook) |
| **Slice 2 (Latency & Performance):** Smart bypass `HybridStructuredRouter` + Deterministic-first verifier fast-path + A/B audit KV cache `llama-server` | **DeepSeek (via Hermes)** *(atau **Codex** bila butuh presisi tinggi pada verifier/SSE)* | **Codex** + **AGY** *(fresh-context berbeda dari implementer)* | **`xhigh`** (kritis: Zero-DB & grounding tidak boleh regresi saat memangkas latensi) |
| **Slice 3 (Backend UX API):** Field `title`/`symptom_preview` di `SessionSummaryDto` + pending counter Admin & filter prioritas `/api/v1/admin/assets` | **DeepSeek (via Hermes)** | **Codex** | **`medium`** (kontrak API, scrubbing, & parity InMemory/SQLx) |
| **Slice 4 (Frontend UI/UX — 7 Poin):** Perbaikan UI/UX di `web/src/` (sidebar title, bug stepper `MessageList.tsx` + timer + early citation preview, label ramah user, tombol cepat `CONFIRM`, sitasi ringkas, composer/paste-log bersih, orientasi Admin + badge pending) | **DeepSeek (via Hermes)** | **AGY** (UI/UX & a11y) + **Codex** (state/SSE) | **`medium`** (komponen & CSS) · **`high`** (sinkronisasi SSE `useTriageSession.ts`, `MessageList.tsx`, & Playwright/axe) |
| **Slice 5 (Build, UAT Deploy & Live Profiling):** Build release `lightvela-vm`, deploy UAT, `smoke`, `uat-live-eval.py`, live `p2_13_perf_profile.mjs`, live `p5_compaction_16turn_probe.mjs`, cek Langfuse | **Coordinator (Hermes)** + **AGY** | **Codex** | **`high`** (verifikasi sistem live & analisis metrik Before vs After) |
| **Slice 6 (Final Review & Close-Out):** Fresh-context final review gabungan + update `progress.md`, `feature_list.json`, `session-handoff.md`, & `UAT-OWNER-WALKTHROUGH.md` | **Codex + AGY** (Review) · **Hermes DeepSeek** (Docs sync) | Cross-Lab (**Codex + AGY**) | **`high`** (final review) · **`low`–`medium`** (close-out docs) |

---

## 2. Skill Wajib (ECC + Superpowers + Agent Skills)

Setiap worker **WAJIB** membaca dan menerapkan `SKILL.md` yang sesuai sebelum menulis kode/dokumen:
- **Define & Plan:** `brainstorming`, `spec-driven-development`, `constraint-driven-development`, `writing-plans`, `planning-and-task-breakdown`, `api-and-interface-design`.
- **Rust Backend, RAG & Perf (Slice 1–3):** `rust-patterns`, `rust-testing`, `postgres-patterns`, `qdrant-search-quality`, `hybrid-search-implementation`, `prompt-caching-strategy`, `performance-optimization`, `agent-architecture-audit`, `agent-security-hardening`, `test-driven-development` (`RED -> GREEN -> REFACTOR`).
- **Frontend UI/UX (Slice 4):** `frontend-ui-engineering`, `frontend-design`, `web-design-guidelines`, `typescript-patterns`, `react-patterns`, `react-testing`, `accessibility-engineering`, `e2e-testing`.
- **QA, Audit & Verification (Slice 5–6):** `systematic-debugging`, `verification-before-completion`, `verification-loop`, `code-review-and-quality`, `security-review`, `gstack-qa`, `observability-and-instrumentation`.

---

## 3. Ruang Lingkup Tugas Lengkap (Semua Poin Wajib Selesai)

### Slice 1 — RAG Retrieval, Colab Zero-Login-Prompt & Curation Accelerator
1. **Normalisasi Istilah & Typo Operasional NCX (`crates/triage-engine/src/api/handlers/sessions_retrieval.rs`):**
   - Perluas `normalize_ncx_typos` dari 6 kata hardcode menjadi kamus normalisasi operasional terstruktur (typo umum, singkatan, dan sinonim istilah lapangan NCX dari `knowledge/domain-pack/` & `knowledge/ncx-ops-runbooks/`, 0 PII).
   - Pastikan exact error code (`ORA-*`, `SBL-*`, `TNS-*`, `OSB-*`) tetap utuh dan query OOS tidak mengalami false-positive.
2. **Perbaikan Miss `NCX-SOP-009` (`retrieval_recall --expected-cases 41`):**
   - Investigasi akar penyebab miss `NCX-SOP-009` (`40/41` pada UAT r11).
   - Perbaiki secara bersih dengan bukti `cargo test -p triage-engine --example retrieval_recall` & recall mencapai **`41/41`** tanpa melemahkan OOS admission gate (`0.55/3.0/0.45`) atau `retrieval_gate_test`.
3. **Colab Zero-Login-Prompt & Persistent Auth Readiness (`training/colab/*.py` & `.ipynb`):**
   - Pada `build_raft_qwen3_1_7b_colab.py`, `build_bgem3_colab.py`, dan `build_stage2_colab_notebook.py`:
     - Tambahkan flag di Cell 1: `AUTO_MOUNT_DRIVE = False` (default `False` agar *Run All* tidak pernah terhenti menunggu popup OAuth `drive.mount("/content/drive")`).
     - Jalankan `drive.mount()` **hanya jika** `AUTO_MOUNT_DRIVE is True` atau `/content/drive/MyDrive` sudah ter-mount (`os.path.isdir("/content/drive/MyDrive")`).
     - Tambahkan helper aman pembaca opsional `HF_TOKEN` dari `google.colab.userdata.get("HF_TOKEN")` dengan fallback `os.environ.get("HF_TOKEN")` (**dilarang** memanggil `huggingface_hub.login()` interaktif dan **dilarang** mencetak nilai token ke stdout).
     - Pastikan seluruh artefak (`*.gguf`, `*.sha256`, `bge-m3-mo-ncx-onnx-int8/`, `lora.zip`) tersimpan konsisten di `/content/exports/` dengan checksum SHA-256.
   - Regenerasi ketiga `.ipynb` (dengan `INCLUDE_OPS_REAL = True`), verifikasi `ast.parse` semua sel kode, `pytest training/tests -q`, `check_holdout_isolation.mjs` (`overlap=0`), dan `gitleaks` (`0` leaks).
   - Perbarui `docs/runbooks/COLAB-BEFORE-AFTER-RUNBOOK.md`: sinkronkan `PINNED_REF` dan dokumentasikan setup 1-kali sesi Google persisten (via `orca tab profile create` + `--profile colab` atau `--user-data-dir="%LOCALAPPDATA%\ykztir-colab-profile"` di luar repo) + Colab Secrets agar user tidak pernah diminta login ulang.
4. **Curation Accelerator (Read-Only Report):**
   - Jalankan dry-run/audit `reconcile-t10-assets.sh` (tanpa auto-approve) untuk merangkum Top-20 SOP aktif dengan aset `pending_review` terbanyak sebagai panduan kurasi cepat bagi Owner.

### Slice 2 — Optimasi Latensi & Performa Chat (Tanpa Melemahkan Grounding)
1. **Smart Bypass `HybridStructuredRouter` (`crates/triage-engine/src/state/llm_router.rs`):**
   - Skip panggilan LLM router ketika `HeuristicRouter` sudah *high-confidence* (slot wajib + `ORA-/SBL-` jelas pada `INTERVIEW`, atau pola konfirmasi eksplisit tidak ambigu pada `CONFIRM`).
   - Pertahankan 100% monotonic refusal (`Injection`, `ExecutionRequest`) dengan tes regresi RED -> GREEN.
2. **Deterministic-First Verifier Fast-Path (`crates/triage-engine/src/agent/verifier.rs`, `crates/triage-engine/src/api/handlers/sessions.rs`):**
   - Jalankan pemeriksaan deterministik cepat (`claims_direct_execution` + `verify_claim_grounding`, `< 5 ms`) sebelum LLM Critic Pass 1.
   - Terapkan fast-path terkalibrasi yang tetap **100% fail-closed** untuk Zero-DB, blok CLI/SQL, angka/versi kritis, dan `VERDICT`, sambil memangkas panggilan LLM Critic redundan pada kasus sederhana — diverifikasi penuh oleh `verifier_test`, `streaming_test`, dan `uat-live-eval.py` (`17/17 PASS`).
3. **Audit Terukur KV/Prompt Cache (`lightvela-vm` `llama-server`):**
   - Uji A/B terkontrol `--cache-reuse` vs `--no-cache-prompt` di UAT `lightvela-vm`. Aktifkan kembali **hanya jika** `uat-live-eval.py` lulus `17/17` (`0` regresi); jika tidak, dokumentasikan akar penyebab & pertahankan `--no-cache-prompt` dengan bukti angka.

### Slice 3 — Backend Support untuk UX & Admin Prioritas
1. **Ringkasan Judul Sesi (`SessionSummaryDto`):**
   - Tambahkan field additive backward-compatible `title` / `symptom_preview` (hasil `scrub_secrets`, `<= 80` char dari `slots.symptom` atau pesan user pertama) pada listing sesi agar sidebar UI tidak lagi menampilkan UUID mentah.
   - Pastikan parity penuh antara `InMemorySessionRepository` dan `SqlxSessionRepository` (usahakan 0 migrasi baru bila bisa dibaca efisien; jika butuh indeks/kolom baru pastikan migrasi idempoten).
2. **Counter Pending Admin & Filter Prioritas Aset:**
   - Tambahkan metrik ringan terautentikasi `admin_sop` untuk jumlah item pending (`pending_assets_count`, `open_gaps_count`) serta opsi filter/pengelompokan prioritas per dokumen aktif di `/api/v1/admin/assets`.

### Slice 4 — 7 Perbaikan UI/UX Ergonomics (`web/src/`)
Wajib memenuhi WCAG 2.2 AA (`0` serious/critical `axe-core` di `1280px` & `390px`), `0` external host (`check:offline`), bundle `< 500 KB`, dan coverage `>= 80%` per file:
1. **`SessionSidebar.tsx`:** Tampilkan `title`/`symptom_preview` + waktu relatif sebagai judul utama kartu sesi (fallback `Sesi <shortId>` hanya jika kosong) dan dukung pencarian berdasarkan judul/gejala.
2. **`MessageList.tsx` + `useTriageSession.ts` (Fix Bug UX Progress):**
   - Sinkronkan `streamStep` & progress bar langsung dengan `turnStatus.phase` (`retrieving_sop` -> `drafting_answer` -> `verifying_grounding` -> streaming token).
   - Tambahkan **live elapsed timer** (`dtk`) & keterangan singkat fase verifikasi agar user paham sistem sedang bekerja (bukan hang).
   - Tampilkan **kartu preview referensi SOP** segera setelah event `citations` masuk (sebelum jawaban selesai diverifikasi/di-stream).
3. **`StageProgressBar.tsx` & `SlotTracker.tsx`:**
   - Ubah label tahap menjadi **`1. Info Kendala -> 2. Cari SOP -> 3. Konfirmasi -> 4. Solusi Final`** (hilangkan istilah `"Vonis"`).
   - Buat `SlotTracker` ringkas/collapsible (tampilkan hanya slot terisi + indikator ringkas info kurang; hilangkan noise `Paste log: tidak` & `Komponen: —`).
4. **`TriageWorkspacePage.tsx`:**
   - Tambahkan **bar tombol aksi cepat** saat tahap `CONFIRM` (`Ya, sesuai — Buat Solusi Final` dan `Koreksi Gejala / Tambah Detail`).
   - Beri tooltip jelas pada tombol `Buat Handover Note` saat disabled, dan sorot saat tahap `VERDICT`.
5. **`CitationCardList.tsx`:**
   - Tampilkan **pill ringkas nama dokumen + versi + segmen + badge terverifikasi** secara langsung terlihat di bawah jawaban.
   - Pindahkan hash teknis (`doc_id`, `SHA-256`) ke sub-bagian collapsible `"Detail Teknis / Audit"`.
6. **`ChatComposer.tsx` & `PasteLogDrawer.tsx`:**
   - Sembunyikan counter byte saat input `< 70%` kapasitas; tampilkan format KB/persen saat mendekati batas.
   - Integrasikan pemicu `Paste Log` sebagai tombol lampiran di toolbar composer dengan badge indikator (`Log terlampir · N baris`) saat terisi.
7. **`AppShell.tsx` & `web/src/features/admin/*`:**
   - Ubah badge role mentah (`admin_sop` / `user_kantor`) menjadi **`Admin SOP`** / **`User Kantor`**.
   - Tambahkan **breadcrumb + deskripsi tujuan halaman 1 kalimat** di setiap halaman Admin (`Automation` & `Basis SOP`) agar fungsi tiap sub-tab langsung dipahami.
   - Tampilkan **counter badge pending** pada sub-tab `Review Aset` dan `SOP-Gap`.

### Slice 5 — Full Verification, UAT Deploy (`lightvela-vm`) & Live Profiling
1. **Rust & Security Gates (`lightvela-vm` via `scripts/vm-cargo.ps1`, isolated PG):**
   - `cargo fmt --all -- --check` & `cargo clippy --workspace --all-targets -- -D warnings` (exit `0`)
   - `cargo test --workspace -- --test-threads=1` (`100%` pass, `0` failed, `0` ignored)
   - 5 guards (`secret_scrubber`, `input_scrub`, `asset_review_gate`, `zero_db_policy`, `jev_redaction`) all pass
   - `cargo llvm-cov --workspace --fail-under-lines 80 -- --test-threads=1` (exit `0`, lines `>= 80%`)
2. **Web, Evals, Training & Hygiene Gates:**
   - `pnpm --dir web run typecheck`, `lint`, `vitest run --coverage --testTimeout=15000`, VM Linux `pnpm build`, `check:bundle`, `check:offline`
   - Playwright E2E + `@axe-core/playwright` (`1280px` & `390px`, `0` critical/serious, `0` horizontal overflow) mencakup seluruh 7 perbaikan UX
   - `CI=1 node --test evals/tests/*.test.mjs` & semua validator (`validate_cases`, `validate_holdout`, `check_holdout_isolation` `overlap=0`, `validate_domain_pack`, `validate_ci`, `seed_fixtures --check`)
   - `pytest training/tests infra/scripts/test_uat_live_eval.py -q` (`0` failed)
   - `gitleaks detect --source . --redact --no-banner` (git & `--no-git`, `0` leaks; bersihkan `__pycache__` lebih dulu)
   - `100x verify status` (`2/2 holds`) & `git diff --check` (`0` CR)
3. **Deploy ke UAT `lightvela-vm` & Live Proof:**
   - Backup binary & `web/dist` lama di `/var/backups/ykztir-ncx-ai/f7-uat-readiness/`
   - Deploy `triage-api` + `web/dist` release ke UAT `lightvela-vm`; verifikasi `6/6` layanan `active`, `/healthz=200`, `/readyz=200`
   - Jalankan `CHECK_QDRANT=1 onprem-uat-smoke.sh` (`4/4 PASS`)
   - Jalankan `uat-live-eval.py --timeout 360` (`17/17 PASS`, `0` failed, `0` skipped) dan catat perbandingan latensi **Before vs After** terhadap baseline P4 (`481,2 s` total 6 turn)
   - Jalankan **live profiling** `node evals/load/p2_13_perf_profile.mjs` (`cold/warm x C=1/2/4`) dan **live compaction probe** `node evals/load/p5_compaction_16turn_probe.mjs` terhadap UAT `lightvela-vm`; simpan report JSON + SHA-256
   - Verifikasi trace OTel di Langfuse (`0` PII leak, `0` OTel export error)

### Slice 6 — Cross-Lab Final Review & Handover Siap Uji UAT
1. Jalankan **Fresh-Context Cross-Lab Final Review** (**Codex + AGY**) atas seluruh diff: wajib **`APPROVED` (`0` CRITICAL / `0` HIGH / `0` MEDIUM)** sebelum close-out.
2. Perbarui `progress.md`, `feature_list.json`, `session-handoff.md`, dan buat **`docs/testing/UAT-OWNER-WALKTHROUGH.md`** berisi:
   - Panduan akses UAT & checklist skenario uji manual 10 menit di `/app/triage` dan `/app/admin/*`
   - Tabel **Before vs After** (Recall@5 `40/41 -> 41/41`, latency `p50/p95` cold/warm `C=1/2/4`, 6-turn total, 16-turn compaction, 7 upgrade UI/UX)
   - Panduan 1-klik menjalankan Colab `ops_real` dengan profil login persisten (tanpa popup login ulang)
   - Daftar jujur item yang tetap menunggu aksi Owner (eksekusi Colab GPU `ops_real`, kurasi aset `pending_review`, validasi SME `120` holdout, dan tanda tangan Section 6).
3. **Jangan push ke remote atau deploy ke produksi** tanpa persetujuan eksplisit Owner. Akhiri dengan ringkasan eksekutif berbukti (`Observed` vs `Unverified`) agar Owner bisa langsung masuk ke tahap testing UAT.
