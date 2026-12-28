# Implementation Plan — Phase F7: Pre-UAT Optimization, RAG Tuning, Colab Zero-Login & UI/UX Ergonomics (`plan-F7-uat-readiness-ux-perf.md`)

- **Spec Acuan:** [spec/SPEC-F7-uat-readiness-ux-perf.md](../spec/SPEC-F7-uat-readiness-ux-perf.md)
- **Checklist Acuan:** [tasks/todo-F7-uat-readiness-ux-perf.md](todo-F7-uat-readiness-ux-perf.md)
- **Misi Acuan:** [tasks/orca-mission-f7.md](orca-mission-f7.md)
- **Feature ID:** `F7-uat-readiness-ux-perf`
- **Baseline Kode Ter-Commit (`Observed`):** `2f9bd7e3092ce37f27f2793bbbe560b20d1fdde7` (`main`)
- **Status:** `proposed` (Direvisi untuk menutup `A01-01`..`A01-14`, `B01`..`B11`, dan `C01`..`C09` dari A01c; menunggu re-review cross-lab & persetujuan Gate 0 sebelum registrasi fitur aktif & TDD `F7.1`)

---

## 1. Urutan Fase, Gate Per Slice, & Aturan Eksekusi Serial VM

### 1.1 Diagram Ketergantungan Slice (`Gate 0` → `Preflight` → `F7.1` → `F7.6`)

Eksekusi wajib berurutan ketat sesuai `AGENTS.md` (*Strict Step & Phase Discipline*). Dilarang melompati slice atau memulai slice berikutnya selama slice aktif masih memiliki error, warning, tes gagal, atau temuan `CRITICAL`/`HIGH`/`MEDIUM`:

```text
Gate 0 (Review Cross-Lab Docs SPEC-F7 / plan-F7 / todo-F7 -> APPROVED)
  └─▶ Preflight Tetap (1: checkout lengkap VM & 0 job lain -> 2: PG terisolasi reachable -> 3: staged inputs T10/web/scripts SHA-256 verified -> 4: backup dir ready & 6-unit UAT inventory pinned -> 5: registrasi F7-uat-readiness-ux-perf di feature_list.json + bash ./init.sh)
        └─▶ F7.1 (RAG Normalization + Fix NCX-SOP-009 41/41 + Colab Zero-Login-Prompt & ops_real Holdout Isolation + T10 Top-20 SOP Read-Only Audit)
              └─▶ F7.2 (Latency & Performance: HybridStructuredRouter Smart Bypass ORA/SBL + 3-Branch Verifier <5ms + Original-Baseline Capture + Live Candidate UAT A/B & 17/17 Proof + Strict Rollback)
                    └─▶ F7.3 (Backend UX API, Rust-Only: SessionSummaryDto title/symptom_preview + Server-Owned grounding_status Persisted/SSE + Admin Pending Counters + Asset Priority Filter & Composite Cursor)
                          └─▶ F7.4 (Frontend UI/UX: TS API Contract + Affirmative grounding_status + 7 Ergonomics Fixes di web/src/ + Isolated Server Playwright/axe 1280px/390px + 4x80% Cov + largest < 500000 B)
                                └─▶ F7.5 (Full Verification Gates, Repeat AC-F7-13, Matched Original-to-Final Live Profiles + Derived P2 Verdict, UAT Release Deploy + Backup/Restore Hash+Health, Repeat KV A/B & 17/17, Read-Only HTTP GET Langfuse)
                                      └─▶ F7.6 (Fresh-Context Cross-Lab Final Review Codex+AGY APPROVED, Post-Audit Zero-Error Recheck, Final bash ./init.sh, State Sync, UAT-OWNER-WALKTHROUGH.md, Executive Summary Observed vs Unverified)
```

### 1.2 Siklus Wajib Per Slice (`Implementation TDD` vs `Verification / Close-Out`)

- **Slice Implementasi (`F7.1`–`F7.4`):** Wajib mengikuti 6 gerbang berurutan:
  1. **RED:** Implementer menulis tes regresi bernama (sesuai tabel §3 & `SPEC-F7 §5`) dan merekam kegagalan tes sebelum kode produksi diubah.
  2. **GREEN:** Implementer menulis perubahan minimal & bersih untuk membuat tes RED + seluruh tes existing lulus tanpa `#[ignore]`, `#[allow(...)]`, `@ts-ignore`, atau `eslint-disable`.
  3. **REFACTOR:** Rapikan struktur, verifikasi `0` CR (`git diff --check`), pastikan 0 kebocoran secret/PII, dan ulangi tes terarah.
  4. **Coordinator / Verifier Gates:** Coordinator menjalankan seluruh gate verifikasi slice secara terukur dan mencatat output teramati pada blok `### F7.N Receipts (observed)` di `tasks/todo-F7-uat-readiness-ux-perf.md`.
  5. **Cross-Lab Read-Only Audit:** Auditor independen berkonteks segar dari lab berbeda mengaudit diff slice (wajib **`0` CRITICAL / `0` HIGH / `0` MEDIUM**). **Dilarang self-approval.**
  6. **Post-Audit Zero-Error Gate Recheck (`A01-12`):** Jika audit memicu perbaikan apa pun, seluruh gate verifikasi slice **WAJIB dijalankan ulang hingga hijau 100% pada revisi akhir yang telah diaudit** sebelum slice berikutnya boleh dimulai.
- **Slice Verifikasi & Close-Out (`F7.5`–`F7.6`):** Tidak menggunakan langkah RED implementasi baru; menjalankan gerbang verifikasi menyeluruh, deploy UAT + backup/rollback proof, live profiling, cross-lab final review (**Codex + AGY**), post-audit zero-error recheck, final `bash ./init.sh`, dan sinkronisasi state/dokumen handover.

### 1.3 Disiplin Serial VM `lightvela-vm`, Urutan Preflight Tetap, & Inventaris 6 Unit (`A01-04`, `B08`, `B09`, Non-Negotiable)

- **Satu Job VM pada Satu Waktu:** Coordinator menjalankan seluruh gate Rust di `lightvela-vm` secara **serial** melalui `powershell -ExecutionPolicy Bypass -File .\scripts\vm-cargo.ps1` dengan `CARGO_BUILD_JOBS=1` (sole writer & coordinator-only serial VM gates). **Dilarang menjalankan 2 job VM bersamaan** agar tidak terjadi OOM, lock contention Cargo, atau gangguan layanan UAT.
- **Urutan Preflight Tetap (`B08`, `B09` — karena `scripts/vm-cargo.ps1:10,21-28` tidak menyalin `infra/scripts` maupun `web` dan Git mencatat `init.sh`, `onprem-uat-smoke.sh`, `uat-live-eval.py` sebagai mode `100644`):**
  1. Konfirmasi checkout lengkap hadir di `lightvela-vm` dan 0 job VM lain berjalan.
  2. Konfirmasi PostgreSQL terisolasi dapat dijangkau (`TRIAGE_TEST_DATABASE_URL`, skema direset sebelum run). **Tolak** hasil uji PG yang early-return atau skipped (`postgres_live_test.rs:29-33,3229-30,3292-95,3444-48`).
  3. Stage pasangan eksak `infra/scripts/reconcile-t10-assets.{sh,sql}`, input `web/`, dan skrip live (`onprem-uat-smoke.sh`, `uat-live-eval.py`, dll.) ke ruang build VM terisolasi dan **verifikasi `sha256sum` lokal == remote**.
  4. Pastikan direktori backup `/var/backups/ykztir-ncx-ai/f7-uat-readiness/` siap dan **tangkap inventaris otoritatif 6 unit systemd UAT** dari konfigurasi UAT terotorisasi sebelum replace (mis. `systemctl list-units --type=service --state=active` terfilter ke unit aplikasi UAT plus `postgresql`/proxy; pin tepat 6 nama unit tersebut di todo receipt tanpa mengarang nama, dan identifikasi dependensi tambahan terpisah).
  5. **BARU KEMUDIAN** daftarkan `F7-uat-readiness-ux-perf` pada `feature_list.json` dan jalankan **`bash ./init.sh`** (catatan: `init.sh:48-62` sendiri menjalankan fmt/clippy/tests/coverage), baru diikuti gate per-slice. Jangan pernah memanggil `init.sh`, `onprem-uat-smoke.sh`, atau `uat-live-eval.py` secara langsung tanpa `bash` / `python3`.
  6. Untuk eksekusi `reconcile-t10-assets.sh`, preflight `--expected-db` / `EXPECTED_PGDATABASE` dan kredensial libpq read-only terproteksi (`PGHOST`, `PGPORT`, `PGDATABASE`, `PGUSER`, serta `PGPASSWORD` atau `PGPASSFILE` readable, dengan `DATABASE_URL` tidak diset, per `reconcile-t10-assets.sh:9-31`).
  7. Simpan hasil build `web/dist` rilis di direktori build terisolasi **terpisah** dari direktori yang sedang disajikan (`/opt/ykztir-ncx-ai/web/dist`) sampai backup ke `/var/backups/ykztir-ncx-ai/f7-uat-readiness/` selesai diverifikasi SHA-256.

---

## 2. Kepemilikan Role, Berkas yang Diizinkan, & Pemetaan AC Per Slice

| Slice | Implementer | Verifier / Gate Runner | Cross-Lab Auditor (Fresh Context, Read-Only) | Level Thinking | Acceptance Criteria |
| :---: | :--- | :--- | :--- | :---: | :--- |
| **Gate 0** | **AGY** (docs `SPEC/plan/todo-F7`) | **Coordinator (Hermes DeepSeek Free)** | **Codex** | `high` | Gate 0 review + preflight `init` & registrasi `feature_list.json` |
| **`F7.1`** | **DeepSeek (via Hermes)** | **Coordinator (Hermes)** *(serial VM + host)* | **Codex + AGY** | `high` | `AC-F7-01`..`AC-F7-04` |
| **`F7.2`** | **DeepSeek (via Hermes)** *(atau **Codex** bila butuh presisi tinggi verifier/SSE)* | **Coordinator (Hermes)** *(serial VM + UAT candidate A/B & 17/17)* | **Codex + AGY** *(berbeda dari implementer)* | `xhigh` | `AC-F7-05`..`AC-F7-07` |
| **`F7.3`** | **DeepSeek (via Hermes)** *(Rust-only)* | **Coordinator (Hermes)** *(serial VM + host)* | **Codex** | `medium` | `AC-F7-08`..`AC-F7-09` |
| **`F7.4`** | **DeepSeek (via Hermes)** *(TS API + React UI)* | **Coordinator (Hermes)** *(host + isolated Playwright + staged VM build)* | **AGY** (UI/UX & a11y) + **Codex** (state/SSE) | `medium`–`high` | `AC-F7-10`..`AC-F7-13` |
| **`F7.5`** | **Coordinator (Hermes)** + **AGY** | **Coordinator (Hermes)** *(serial VM + isolated E2E + live UAT)* | **Codex** | `high` | `AC-F7-13` (repeat), `AC-F7-14`..`AC-F7-17` (+ `AC-F7-07` repeat) |
| **`F7.6`** | **Hermes DeepSeek** (docs sync & walkthrough) | **Coordinator (Hermes)** | **Codex + AGY** (Combined Final Review) | `high` (review) · `low`–`medium` (docs) | `AC-F7-18`..`AC-F7-19` |

---

## 3. Rincian Rencana Eksekusi Per Slice (`F7.1`–`F7.6`)

### Slice `F7.1` — RAG Retrieval, Colab Zero-Login-Prompt & Curation Accelerator
- **Entry Gate:** Gate 0 review `SPEC-F7` / `plan-F7` / `todo-F7` selesai (`APPROVED`); urutan preflight tetap selesai (checkout lengkap VM → PG terisolasi → staging & SHA-256 check pasangan T10/`web/`/skrip live → backup dir & inventaris 6 unit UAT terpin → registrasi `F7-uat-readiness-ux-perf` belum selesai di `feature_list.json` → preflight `bash ./init.sh` lulus).
- **Role:** Implementer = DeepSeek (via Hermes); Verifier/Gate Runner = Coordinator; Cross-Lab Auditor = Codex + AGY.
- **Berkas yang Diizinkan Disentuh:**
  - `crates/triage-engine/src/api/handlers/sessions_retrieval.rs` *(kamus normalisasi NCX terstruktur)*
  - `crates/sop-memory-rag/src/engine.rs` *(dan/atau helper normalizer bersama di `crates/sop-memory-rag/src/` bila investigasi `NCX-SOP-009` membutuhkannya tanpa mengubah ambang OOS `0.55/3.0/0.45` di `models.rs:48-50` maupun `api/mod.rs:580-610`)*
  - `crates/triage-engine/examples/retrieval_recall.rs` *(hanya bila diperlukan diagnostik tanpa melonggarkan kontrak `Case::matches` / `presence`)*
  - `crates/triage-engine/tests/retrieval_normalization_test.rs` *(baru — tes RED→GREEN `AC-F7-01`)*
  - `crates/sop-memory-rag/tests/retrieval_gate_test.rs` *(tambah tes RED→GREEN `AC-F7-02`)*
  - `training/colab/build_raft_qwen3_1_7b_colab.py`, `training/colab/build_bgem3_colab.py`, `training/colab/build_stage2_colab_notebook.py`
  - `training/colab/raft_unsloth_qwen3_1_7b_gguf.ipynb`, `training/colab/finetune_bgem3_flagembedding_onnx.ipynb`, `training/colab/stage2_unsloth_sft_grpo_qwen3.ipynb`
  - `training/tests/test_colab_zero_login.py` *(baru — tes RED→GREEN `AC-F7-03` termasuk `ops_real` merged-split holdout isolation positive & negative controls)* & penyesuaian minimal tes training existing untuk path `/content/exports/`
  - `docs/runbooks/COLAB-BEFORE-AFTER-RUNBOOK.md`
  - `infra/scripts/reconcile-t10-assets.sql`, `infra/scripts/reconcile-t10-assets.sh` *(Query #7 Top-20 `source_type='sop'` read-only + update `PINNED_SQL_SHA256`)*
  - `crates/triage-engine/tests/postgres_live_test.rs` *(tambah tes RED→GREEN `AC-F7-04`)*
- **Tes RED First (1:1 dengan `SPEC-F7 §5`):**
  1. `f7_ncx_typo_normalization_expands_ops_terms_preserves_error_codes_and_blocks_oos_drift` (`crates/triage-engine/tests/retrieval_normalization_test.rs`)
  2. `f7_ncx_sop_009_synonym_retrieval_hits_top5_without_weakening_oos_gate` (`crates/sop-memory-rag/tests/retrieval_gate_test.rs`)
  3. `test_all_colab_notebooks_zero_login_prompt_exports_and_ast_valid` (`training/tests/test_colab_zero_login.py`) & `test_ops_real_merged_splits_holdout_isolation_with_positive_and_negative_controls` (`training/tests/test_holdout_isolation.py:236`)
  4. `f7_pg_t10_reconcile_reports_top20_active_pending_sops_readonly` (`crates/triage-engine/tests/postgres_live_test.rs`)
- **Gate Coordinator & Exit Criteria:**
  - Serial VM (setelah staging + SHA-256 check pasangan T10; isolated PG wajib, 0 early-return/skip): `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test -p triage-engine --example retrieval_recall`, `cargo test -p sop-memory-rag --test retrieval_gate_test -- --test-threads=1` (assert non-zero tereksekusi termasuk tes F7), `cargo test --workspace -- --test-threads=1` (incl. `pg_t10_*`), 5 guards, `cargo llvm-cov --workspace --fail-under-lines 80 -- --test-threads=1`.
  - Host: `pytest training/tests -q` (mencakup byte terregenerasi `assert_zero_leak`, `ast.parse` semua sel kode, partisipasi non-kosong `ops_real` di ketiga notebook, dan `ops_real` merged-split holdout isolation positive+negative controls), `node evals/scripts/check_holdout_isolation.mjs` (`overlap=0`), `bash -n infra/scripts/reconcile-t10-assets.sh`, `gitleaks` (git & `--no-git`, `0` leaks pasca bersihkan `__pycache__`), `git diff --check` (`0` CR).
  - Live read-only UAT check: `retrieval_recall --expected-cases 41` (provenance & `input_sha256` terpin, diagnosis `NCX-SOP-009` terekam, ambang efektif `0.55/3.0/0.45` — **lihat `SPEC-F7 §4 D2` "Catatan kalibrasi AC-F7-02": nilai kode/default `0.55/3.0/0.45` wajib tidak berubah, sedangkan eksekusi live memakai kalibrasi Track B UAT `0.41/0.33/3.0` yang terdokumentasi dan cross-check default murni dicatat terpisah**, `"status": "MEASURED"`, **`hits_at_5=41`**, `corpus_mismatch_count=0`) & staged read-only dry-run `reconcile-t10-assets.sh --expected-db <db>` dengan libpq terproteksi (Top-20 `source_type='sop'` report, 0 auto-approve).
  - Cross-Lab Read-Only Audit (Codex + AGY): `0` CRITICAL / `0` HIGH / `0` MEDIUM + post-audit zero-error gate recheck.

### Slice `F7.2` — Optimasi Latensi & Performa Chat + Live Candidate Proof (`OWNER DECISION #2`, `B01`, `B03`, `B04`, `B06`, `B10`, `C01`, `C02`, `C05`, `C06`, `C08`)
- **Entry Gate:** Slice `F7.1` hijau 100% + audit lintas-lab `APPROVED` + post-audit gate bersih.
- **Role:** Implementer = DeepSeek (via Hermes) *(atau Codex untuk presisi tinggi verifier/SSE)*; Verifier/Gate Runner = Coordinator; Cross-Lab Auditor = Codex + AGY *(berbeda dari implementer)*.
- **Berkas yang Diizinkan Disentuh:**
  - `crates/triage-engine/src/state/llm_router.rs` *(smart bypass `should_invoke_llm` pada `INTERVIEW` — slot wajib lengkap + `ORA-`/`SBL-` saja per `router.rs:273-286,562,590-595`, BUKAN `TNS-`/`OSB-` atau `component`-only — & `CONFIRM` eksplisit tidak ambigu, mempertahankan bypass refusal di `:59-61`)*
  - `crates/triage-engine/src/state/router.rs` *(hanya bila diperlukan helper confidence/pola konfirmasi eksplisit tanpa mengklaim TNS/OSB sebagai router signal)*
  - `crates/triage-engine/src/agent/verifier.rs` *(3 cabang terurut ketat `D5` #2, `C01`, `C06` tanpa menyentuh `claim_grounding.rs`: Branch 1a tertutup 2 predikat keras [unresolved-ref early return + `claims_direct_execution`], `0` critic, monotonic reject, menang atas 1b; Branch 1b `!claim_check.grounded` merutekan masuk loop critic per-segmen 1 call/segmen berhenti saat ditolak + `<= 1` repair & melarang Branch 3 fast-accept, monotonic reject berlaku pada Branch 1a & draf ditolak critic + Pass 2 repair tanpa menimpa vonis critic Pass-1 `grounded: true`; Branch 2 per-segmen; Branch 3 disabled by default kecuali dikirim bersama `f7_verifier_safe_accept_positive_and_near_miss_calibration`)*
  - `crates/triage-engine/src/api/handlers/sessions.rs` *(propagasi metrik fast-path zero-PII & integrasi bersih tanpa melonggarkan `should_verify`)*
  - `crates/triage-engine/src/telemetry.rs` *(hanya bila perlu menambah key allowlist numerik/bool non-PII untuk `verifier.fast_path`)*
  - `crates/triage-engine/tests/router_test.rs`, `crates/triage-engine/tests/verifier_test.rs` *(**HANYA menambah tes baru** — DILARANG mengedit assertion existing pada `:161-210`, `:855-873`, `:1254-1278`, `:2497-2519`; aturan TDD: bila tes terproteksi gagal, sesuaikan implementasi, jangan pernah mengubah tes)*, `crates/triage-engine/tests/streaming_test.rs`, `crates/triage-engine/tests/sse_test.rs`
  - **Berkas DILARANG disentuh di `F7.2` (`C01`):** `crates/triage-engine/src/agent/claim_grounding.rs` (predikat & ambang `verify_claim_grounding` di `:67-79,1056,1197-1223,1447-1481,1538-1540` tidak boleh diubah).
- **Tes RED First (1:1 dengan `SPEC-F7 §5`):**
  1. `f7_hybrid_router_smart_bypasses_high_confidence_interview_and_confirm_preserving_monotonic_refusal` (`crates/triage-engine/tests/router_test.rs` — incl. non-bypass untuk slot tak lengkap, `component`-only, & balasan `CONFIRM` ambigu)
  2. `f7_verifier_deterministic_first_fast_path_skips_redundant_critic_and_stays_fail_closed_for_verdict_cli_and_zerodb` (`crates/triage-engine/tests/verifier_test.rs` — menambahkan fixture independen multi-segmen pass segmen 1 & late-reject segmen 2 dengan assert visited segment IDs, stop point, & repair count; fixture overlap-only, typed-only `verifier.rs:41-58`, & mixed `1a+1b` dengan exact call counts & safe output; adversarial CLI/SQL/inline `opmnctl`/angka/versi/`VERDICT`; no-early-token SSE; seluruh tes terproteksi `:161-210`, `:855-873`, `:1254-1278`, `:2497-2519` tetap lulus tak diubah)
  3. `f7_verifier_safe_accept_positive_and_near_miss_calibration` (`crates/triage-engine/tests/verifier_test.rs` — positive fixture pair, near-miss fixture routed ke Branch 2, & aturan overlap leksikal terukur; Branch 3 disabled by default tanpa suite ini)
  4. `f7_verifier_deterministic_checks_under_5ms_release` (`crates/triage-engine/tests/verifier_test.rs` — protokol timing `< 5 ms` `--release` pada `lightvela-vm` mengukur kedua cek deterministik di dalam 1 interval, 0 LLM call)
- **Gate Coordinator, Matched Original Baseline (`B06`, `C08`), Live Candidate Proof (`OWNER DECISION #2`, `B01`, `C02`, `C05`), & Exit Criteria:**
  - Serial VM (isolated PG wajib): `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace -- --test-threads=1` (incl. `router_test`, `verifier_test`, `streaming_test`, `sse_test`), `cargo test --release -p triage-engine --test verifier_test f7_verifier_deterministic_checks_under_5ms_release -- --nocapture` (`< 5 ms`), 5 guards, `cargo llvm-cov --workspace --fail-under-lines 80 -- --test-threads=1`.
  - Host: `gitleaks` (git & `--no-git`, `0`), `100x verify status` (`2/2 holds`), `git diff --check` (`0` CR).
  - Cross-Lab Read-Only Audit kode kandidat `F7.2` (Codex + AGY, fresh context berbeda dari implementer): `0` CRITICAL / `0` HIGH / `0` MEDIUM (+ post-audit gate recheck).
  - **Capture Matched "Before" Baselines Sebelum Penggantian Pertama `F7.2` (`B06`, `C08`):** Sebelum mengganti binary UAT asli, tangkap kedua profil live `"before"` (`p2_13_perf_profile.mjs --live` mengikuti aturan stop `OWNER DECISION #3` di bawah, dan `p5_compaction_16turn_probe.mjs --live --topics-file <reviewed.json>` dengan kredensial user+admin) terhadap binary/config UAT **asli** dan pin seluruh metadata (`triage-api` SHA-256, unit config `ykztir-llamacpp.service` + drop-ins, model file, query/topics + SHA-256, cache-prep sequence, vCPU/RAM) — atau pulihkan & verifikasi penuh state asli dari `f7-2-pre-candidate/` sebelum mengambil baseline `F7.5`. **Aturan stop lengkap (`OWNER DECISION #3`, verbatim dari `SPEC-F7` §2.1 #3):** dilarang membuat akun baru dan dilarang mengedit berkas kredensial secara mandiri; jika input terproteksi `E2E_PERF_USERS` berisi empat username berbeda dari Owner tidak tersedia saat eksekusi, wajib catat status **`blocked — Owner decision (E2E_PERF_USERS not provided)`** dan berhenti untuk meminta arahan Owner.
  - **Live Candidate Proof di Dalam `F7.2` (`OWNER DECISION #2`, `B01`, `B08`, `B09`, `C02`, `C05` — wajib lulus SEBELUM `F7.3` dimulai):**
    1. **Snapshot Lossless Immutable Pra-Kandidat (`C02`):** Simpan di luar repo ke `/var/backups/ykztir-ncx-ai/f7-uat-readiness/f7-2-pre-candidate/` salinan **asli dan lossless** (tanpa masking/redaksi pada berkas backup; redaksi hanya pada receipt): (a) binary `triage-api` asli, (b) berkas unit `ykztir-llamacpp.service` asli **beserta seluruh drop-in overrides/systemd fragments yang berlaku**, dan (c) arsip + manifest `web/dist` asli — masing-masing dengan `sha256sum` asli.
    2. **Pin `--cache-reuse` Nonzero & Kontrol No-Cache (`C05`):** Pin nilai nonzero `--cache-reuse` terotorisasi langsung dari output `llama-server --help` pada binary terpasang (bukan nilai historis dari `ONPREM-UAT-RUNBOOK.md:102,186-187` atau `feature_list.json:45`) dan kontrol `--cache-reuse 0 --no-cache-prompt`.
    3. **Deploy Kandidat & Eksekusi A/B dengan Bukti Aktivasi Per-Arm (`C05`):** Deploy kandidat `F7.2` ke UAT `lightvela-vm` + verifikasi `sha256sum` terpasang, restart, 6/6 unit terpin `is-active`, `/healthz=200`, `/readyz=200`. Untuk **SETIAP arm**, tahan seluruh input lain konstan, rekam **bukti aktivasi per-arm** (flag efektif teredaksi dari `systemctl show -p ExecStart` / effective args, hash model+binary+`web/dist`, hasil restart, health unit+endpoints, dan hash output JSON), lalu jalankan **`python3 infra/scripts/uat-live-eval.py --timeout 360 --json`** (admin+user creds terproteksi) dan assert **`passed=17 AND failed=0 AND skipped=0`**. Switch tanpa bukti aktivasi = *incomplete proof*.
    4. **Aturan Rollback Master (`B01`, `C02`):** Jika nonzero `--cache-reuse` terpin lulus `17/17` zero-skips dengan bukti aktivasi lengkap, aktifkan nilai tersebut. **Flag-only rejection** diizinkan **HANYA** bila perbandingan selesai penuh **DAN** binary kandidat sehat **yang sama** lulus kontrol `--cache-reuse 0 --no-cache-prompt` `17/17` zero-skips beserta keputusan terekam (pulihkan & verifikasi unit/drop-ins no-cache via hash+restart+health, catat akar penyebab arm ditolak sebelum `F7.3`). Install/hash/restart/health gagal, kegagalan kontrol no-cache, **atau bukti kandidat yang terputus/tidak lengkap (*incomplete proof*)** → **WAJIB restore-and-stop penuh** (pulihkan binary `triage-api` + unit `ykztir-llamacpp.service` lossless + seluruh drop-ins/fragments + `web/dist` dari `f7-2-pre-candidate/`, verifikasi `sha256sum` asli, `systemctl daemon-reload` & restart, 6/6 unit terpin `is-active`, `/healthz=200`, `/readyz=200`), catat akar penyebab, dan **DILARANG masuk `F7.3`** sampai kandidat perbaikan terreview lulus `17/17` zero-skips. Mempertahankan kandidat gagal tidak diizinkan; *"expected negative comparison"* hanya sah jika diotorisasi eksplisit oleh Owner.

### Slice `F7.3` — Backend Support untuk UX, Grounding Status Persisten, & Admin Prioritas (Rust-Only, `B05`, `C04`, `C09`)
- **Entry Gate:** Slice `F7.2` hijau 100% termasuk live candidate A/B + `17/17` proof (atau restore+fix+pass) & audit lintas-lab `APPROVED`.
- **Role:** Implementer = DeepSeek (via Hermes); Verifier/Gate Runner = Coordinator; Cross-Lab Auditor = Codex.
- **Berkas yang Diizinkan Disentuh (Rust-Only; seluruh `web/**` TS adalah milik eksklusif `F7.4` sesuai `A01-13` & `B05`):**
  - `crates/triage-engine/src/db/repositories/sessions.rs` (`SessionSummary` `:89-98` — field opsional Rust polos tanpa atribut serde, `SqlxSessionRepository::list_for_user` `:712`, `InMemorySessionRepository::list_for_user` `:997`)
  - `crates/triage-engine/src/db/repositories/assets.rs` *(priority sort `source_type='sop'`, composite cursor `(pending_count, doc_id, asset_id)`, Top-20 doc summary query, parity InMemory/SQLx, menjaga default ordering utuh)*
  - `crates/triage-engine/src/db/repositories/gaps.rs` *(`count_open`, parity InMemory/SQLx)*
  - `crates/triage-engine/src/api/models.rs` (`SessionSummaryDto` `:333-342` dengan atribut serde + `From<SessionSummary>` `:344-356`, `GroundingStatus`, `AssetListQuery`, `AssetListResponse` `:241-246`, `AdminPendingCountsResponse`, `AssetDocPriorityDto`)
  - `crates/triage-engine/src/api/sse.rs` (`DoneEvent` `:159-168` — field opsional `grounding_status`)
  - `crates/triage-engine/src/api/router.rs` (`GET /api/v1/admin/pending-counts`)
  - `crates/triage-engine/src/api/handlers/admin.rs` (`pending_counts`, pembaruan `list_assets`)
  - `crates/triage-engine/src/api/handlers/sessions.rs` (`SessionSummaryDto` `:170`, satu aturan final `grounding_status` pasca rewrite `:2126-2132,3039-3046`, persist ke `triage_messages.citations` JSON envelope `:2165-2176,2199-2208`, expose di `message_dto` `:200-207` & SSE `DoneEvent` `:1048-1055,2442-2449`)
  - `crates/triage-engine/tests/{session_api_test.rs,sse_test.rs,assets_gate_test.rs,postgres_live_test.rs,repositories_test.rs}`
- **Tes RED First (1:1 dengan `SPEC-F7 §5`):**
  1. `f7_session_list_returns_scrubbed_bounded_title_and_symptom_preview` (`crates/triage-engine/tests/session_api_test.rs`)
  2. `f7_pg_session_list_title_and_symptom_preview_matches_in_memory_parity` (`crates/triage-engine/tests/postgres_live_test.rs`)
  3. `f7_turn_grounding_status_persisted_and_streamed_for_verified_unverified_skipped_aborted_and_legacy` (`crates/triage-engine/tests/session_api_test.rs` & `sse_test.rs` — satu aturan server `C04`: verified pada jawaban final, unverified/fallback, skipped verifier bersih `not_evaluated`, **skipped-verifier-plus-rejection** [`sessions.rs:2053-2057`, `:2103-2123`, & prompt-leak rewrite `:2126-2132,3039-3046`] → `"unverified"` identik di SSE `done` maupun reload, aborted/partial non-verified, dan legacy reload absent)
  4. `f7_pg_turn_grounding_status_parity_on_reload` (`crates/triage-engine/tests/postgres_live_test.rs` — mencakup **skipped-verifier-plus-rejection** pada SQLx persistence path vs SSE `done` & reload)
  5. `f7_admin_pending_counts_and_asset_priority_filter_enforce_rbac_and_accuracy` (`crates/triage-engine/tests/assets_gate_test.rs` — mencakup RBAC, eksklusi domain pack, ties, multi-page cursor tanpa gaps/duplikat, total akurat, default ordering utuh)
  6. `f7_pg_admin_pending_counts_and_asset_priority_parity` (`crates/triage-engine/tests/postgres_live_test.rs`)
- **Gate Coordinator & Exit Criteria:**
  - Serial VM (isolated PG wajib, 0 early-return/skip): `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace -- --test-threads=1` (incl. `session_api_test`, `sse_test`, `assets_gate_test`, `postgres_live_test`), 5 guards, `cargo llvm-cov --workspace --fail-under-lines 80 -- --test-threads=1`, `0` migrasi baru.
  - Host: `gitleaks` (git & `--no-git`, `0`), `git diff --check` (`0` CR).
  - Cross-Lab Read-Only Audit (Codex): `0` CRITICAL / `0` HIGH / `0` MEDIUM + post-audit zero-error gate recheck.

### Slice `F7.4` — 7 Perbaikan UI/UX Ergonomics & Harness E2E Terisolasi (`web/src/`, Pemilik Eksklusif Klien TS, `B05`, `B07`, `B11`, `C03`, `C04`)
- **Entry Gate:** Slice `F7.3` hijau 100% + audit lintas-lab `APPROVED` + post-audit gate bersih.
- **Role:** Implementer = DeepSeek (via Hermes) *(pemilik eksklusif harness E2E terisolasi `C03` & klien TS)*; Verifier/Gate Runner = Coordinator; Cross-Lab Auditor = AGY (UI/UX & a11y) + Codex (state/SSE).
- **Berkas yang Diizinkan Disentuh:**
  - `web/src/lib/api/{types.ts,client.ts,client.test.ts}` *(kepemilikan eksklusif `F7.4`: tipe `title`/`symptom_preview`, `grounding_status` di `MessageCitationsEnvelope` & SSE `done`, `AdminPendingCountsResponse`, `AssetDocPriorityDto`, `getAdminPendingCounts`, parameter `sort`/`includeDocSummary`)*
  - `web/src/features/triage/SessionSidebar.tsx` *(Item 1)*
  - `web/src/features/triage/MessageList.tsx` & `web/src/features/triage/useTriageSession.ts` *(Item 2 — termasuk neutral preview state, konsumsi satu aturan `grounding_status` milik server di SSE `done` & reload riwayat, serta propagasi late `GROUNDING_UNVERIFIED` notice)*
  - `web/src/features/triage/StageProgressBar.tsx` & `web/src/features/triage/SlotTracker.tsx` *(Item 3 — filled-only + missing-slot indicator + collapsible)*
  - `web/src/features/triage/TriageWorkspacePage.tsx` *(Item 4)*
  - `web/src/features/triage/CitationCardList.tsx` & `web/src/features/triage/citation.module.css` *(Item 5 — `"Terverifikasi"` HANYA saat `grounding_status === "verified"` untuk jawaban akhir, status netral `"Referensi SOP"` pada `not_evaluated` bersih/legacy/aborted, preview netral saat streaming, status tak terverifikasi pada `unverified` [incl. skipped-plus-rejection]/late notice/fallback, collapsible `"Detail Teknis / Audit"`)*
  - `web/src/features/triage/ChatComposer.tsx`, `web/src/features/triage/PasteLogDrawer.tsx`, `web/src/features/triage/triage.module.css` *(Item 6 — batas eksak 70% KB+persen + tombol Paste Log di toolbar)*
  - `web/src/components/AppShell.tsx`, `web/src/components/AppShell.module.css` *(Item 7: badge `Admin SOP`/`User Kantor`, mempertahankan `Audit Log` sebagai tautan primer terpisah sesuai `:20-45`, & kedua counter badge pending `Review Aset` + `SOP-Gap`)*
  - `web/src/features/admin/{AdminPageHeader.tsx,admin.module.css,AssetsReviewPage.tsx,AutomationPage.tsx,DocumentsPage.tsx,GapsPage.tsx,AuditPage.tsx,FeedbackPage.tsx,JobsPage.tsx,KanbanBoardPage.tsx,WorkflowsPage.tsx}` *(Item 7: header breadcrumb + deskripsi 1 kalimat di semua 9 rute `web/src/app/router.tsx:69-81` & kontrol prioritas dokumen)*
  - **Harness E2E Terisolasi Executable (`C03`, milik worker `F7.4`):** `web/e2e/**` (`chat-flows.spec.ts`, `admin.spec.ts`), `web/playwright.config.ts`, `web/scripts/run-isolated-e2e.mjs`, `web/scripts/run-isolated-e2e.test.mjs`, dan `web/package.json` *(penambahan script `"e2e:isolated"`)*
  - Tes Vitest: `web/src/features/triage/{components.test.tsx,useTriageSession.test.tsx,TriageWorkspacePage.test.tsx,citations.test.tsx}`, `web/src/app/routes.test.tsx`, `web/src/features/admin/AssetsReviewPage.test.tsx`
- **Tes RED First (1:1 dengan `SPEC-F7 §5`):**
  1. `f7_sidebar_renders_title_relative_time_and_searches_by_symptom` (`web/src/features/triage/components.test.tsx`)
  2. `f7_message_list_syncs_stepper_with_turn_status_timer_and_early_citations` (`web/src/features/triage/components.test.tsx` — incl. status preview netral saat streaming)
  3. `f7_stage_bar_removes_vonis_and_slot_tracker_is_compact_collapsible` (`web/src/features/triage/components.test.tsx` — incl. filled-only + missing-slot indicator)
  4. `f7_confirm_quick_actions_and_handover_tooltip_highlight` (`web/src/features/triage/TriageWorkspacePage.test.tsx`)
  5. `f7_citations_show_compact_pills_and_collapse_technical_hashes` (`web/src/features/triage/citations.test.tsx` — incl. seluruh skenario `B05` & `C04`: skipped verifier bersih `not_evaluated`, **skipped-plus-rejection `unverified` identik saat SSE `done` & reload**, abort/`partial`, late `GROUNDING_UNVERIFIED` notice, fallback reply, afirmatif `verified`, & legacy reload tanpa `grounding_status`)
  6. `f7_composer_hides_counter_below_70pct_and_integrates_paste_log_badge` (`web/src/features/triage/components.test.tsx` — incl. batas eksak 70% tersembunyi `< 70%` dan KB+persen pada `>= 70%`)
  7. `f7_admin_shell_shows_friendly_role_breadcrumbs_and_pending_badges` (`web/src/app/routes.test.tsx` — incl. semua 9 rute `web/src/app/router.tsx:69-81`, `Audit Log` terpisah, & kedua counter badge pending)
  8. `f7_isolated_e2e_harness_rejects_missing_loopback_live_and_alias_origins` (`web/scripts/run-isolated-e2e.test.mjs` — tes negatif guard pra-startup `C03`: tolak origin kosong, loopback default tak disetujui, host UAT live, dan alias DNS/IP/Tailscale sebelum startup `triage-api`)
  9. `f7_triage_7_ux_improvements_and_axe_1280_390` (`web/e2e/chat-flows.spec.ts`)
  10. `f7_admin_orientation_and_pending_badges_axe_1280_390` (`web/e2e/admin.spec.ts`)
- **Gate Coordinator & Exit Criteria:**
  - `pnpm --dir web run typecheck` (0 err), `pnpm --dir web run lint` (0 warn), `pnpm --dir web exec vitest run --coverage --testTimeout=15000` (100% pass, **`statements >= 80%`, `branches >= 80%`, `functions >= 80%`, `lines >= 80%`** per file), `node --test web/scripts/run-isolated-e2e.test.mjs` (tes negatif guard harness lulus).
  - Staged VM Linux (serial, 1 job VM, `web/` hash-checked & `dist` terpisah dari served tree): `pnpm build`, `pnpm run check:bundle` PASS **AND** **`largest < 500000` bytes**, `pnpm run check:offline` (`0` external hosts).
  - **Eksekusi Harness E2E Terisolasi Executable (`OWNER DECISION #4`, `B07`, `C03`):** Jalankan `E2E_BASE_URL=<approved-isolated-origin> E2E_ISOLATED_DB_URL=<isolated-pg> E2E_ISOLATED_QDRANT_COLLECTION=<isolated-col> pnpm --dir web run e2e:isolated` — harness memvalidasi origin & resource DB/Qdrant **sebelum startup** (`src/api/mod.rs:78-86,139-148`), menyalakan kandidat `triage-api` + `web/dist` terisolasi, men-seed role sintetis + satu aset `pending_review`, menjalankan Playwright + `@axe-core/playwright` pada `1280px` & `390px` (`0` critical/serious, `0` horizontal overflow, 7 alur UX), melakukan **teardown + verifikasi reset pada sukses MAUPUN gagal**, serta membersihkan `E2E_BASE_URL` & `BASE_URL` sebelum live probes.
  - `gitleaks` (git & `--no-git`, `0`), `git diff --check` (`0` CR).
  - Cross-Lab Read-Only Audit (AGY UI/UX & a11y + Codex state/SSE): `0` CRITICAL / `0` HIGH / `0` MEDIUM + post-audit zero-error gate recheck.

### Slice `F7.5` — Full Verification, UAT Deploy (`lightvela-vm`) & Live Profiling (`B02`, `B06`, `B07`, `B08`, `B09`, `C02`, `C03`, `C05`, `C07`, `C08`)
- **Entry Gate:** Slices `F7.1`–`F7.4` seluruhnya hijau + audit lintas-lab `APPROVED` + post-audit gate bersih.
- **Role:** Executor = Coordinator (Hermes) + AGY; Verifier/Gate Runner = Coordinator (serial VM); Cross-Lab Auditor = Codex.
- **Urutan Eksekusi Serial (Satu Job VM pada Satu Waktu, tanpa RED step baru):**
  1. **Staging Preflight & Full Rust + Security Gates (`lightvela-vm` via `scripts/vm-cargo.ps1`, isolated PG wajib, 0 early-return/skip):**
     - Stage & verifikasi `sha256sum` lokal == remote untuk pasangan T10, `web/`, dan skrip live ke ruang build VM terisolasi.
     - Jalankan `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace -- --test-threads=1` (isolated PG, 0 failed, 0 ignored), 5 guards (`secret_scrubber`, `input_scrub`, `asset_review_gate`, `zero_db_policy`, `jev_redaction`), `cargo test --release -p triage-engine --test verifier_test f7_verifier_deterministic_checks_under_5ms_release -- --nocapture`, dan `cargo llvm-cov --workspace --fail-under-lines 80 -- --test-threads=1`.
  2. **Repeat `AC-F7-13` Web/Isolated-E2E Harness, Evals, Validators, Training & Hygiene Gates:**
     - `pnpm --dir web run typecheck`, `pnpm --dir web run lint`, `pnpm --dir web exec vitest run --coverage --testTimeout=15000` (keempat metrik per-file `>= 80%`), `node --test web/scripts/run-isolated-e2e.test.mjs`.
     - Staged VM Linux `pnpm build` (terpisah dari served tree), `pnpm run check:bundle` (`largest < 500000` bytes), `pnpm run check:offline` (`0` external hosts).
     - **Repeat `AC-F7-13` (`B07`, `C03`):** Jalankan harness E2E terisolasi (`E2E_BASE_URL=<approved-isolated-origin> E2E_ISOLATED_DB_URL=<isolated-pg> E2E_ISOLATED_QDRANT_COLLECTION=<isolated-col> pnpm --dir web run e2e:isolated` — validasi pra-startup sebelum `src/api/mod.rs:78-86,139-148`, start kandidat + seed sintetis, Playwright + axe `1280px` & `390px` untuk 7 alur UX, **teardown & verifikasi reset pada sukses MAUPUN gagal**, lalu bersihkan `E2E_BASE_URL` & `BASE_URL` sebelum menyentuh UAT live).
     - `CI=1 node --test evals/tests/*.test.mjs`, 6 validators (`validate_cases.mjs`, `validate_holdout.mjs`, `check_holdout_isolation.mjs` `overlap=0`, `validate_domain_pack.mjs`, `validate_ci.mjs .github/workflows/ci.yml`, `seed_fixtures.mjs --check`), `ops_real` merged-split holdout isolation (`test_ops_real_merged_splits_holdout_isolation_with_positive_and_negative_controls`), `pytest training/tests infra/scripts/test_uat_live_eval.py -q`.
     - Bersihkan `__pycache__` tidak terlacak lalu jalankan `gitleaks detect --source . --redact --no-banner` (git, `0`) & `--no-git` (`0`), `100x verify status` (`2/2 holds`), `git diff --check` (`0` CR).
  3. **Verifikasi Receipt Matched Original "Before" Baselines (`B02`, `B06`, `C07`, `C08`, `OWNER DECISION #3`):**
     - Verifikasi bahwa kedua receipt baseline original `"before"` (`p2_13` & `p5`) terhadap binary/config UAT **asli** sudah ditangkap sebelum penggantian pertama `F7.2` (dengan pin binary SHA-256, unit config `ykztir-llamacpp.service` + drop-ins, model file, query/topics + SHA-256, cache-prep sequence, vCPU/RAM); jika belum, **WAJIB pulihkan + verifikasi penuh state asli dari `f7-2-pre-candidate/` terlebih dahulu** sebelum mengambil baseline `"before"`. Setiap pasangan perbandingan lain wajib dilabeli **`candidate-to-final`** (atau **`release-to-candidate`**).
     - **Cross-reference aturan stop `OWNER DECISION #3` (`C08`):** Berlaku aturan stop lengkap verbatim pada bagian `F7.2` di atas (untuk P2 `p2_13_perf_profile.mjs --live`, diperlukan empat username berbeda dari Owner pada `E2E_PERF_USERS`; jika tidak tersedia, wajib catat **`blocked — Owner decision (E2E_PERF_USERS not provided)`** dan berhenti untuk meminta arahan Owner).
  4. **UAT `lightvela-vm` Snapshot Lossless Immutable `f7-release-pre/`, Release Deploy, & Verifikasi Deploy/Restore (`B08`, `B09`, `C02`):**
     - Simpan salinan **asli dan lossless** (tanpa masking/redaksi pada backup; redaksi hanya pada receipt) ke snapshot immutable terpisah `/var/backups/ykztir-ncx-ai/f7-uat-readiness/f7-release-pre/`: binary `triage-api` pra-release, berkas unit `ykztir-llamacpp.service` asli **beserta seluruh drop-in overrides/systemd fragments yang berlaku**, dan arsip + manifest `web/dist` asli — masing-masing lengkap dengan `sha256sum` asli & perintah rollback eksplisit.
     - Build `--release --locked` (`CARGO_BUILD_JOBS=1`), pasang `triage-api` + `web/dist` ke UAT `lightvela-vm`; catat verifikasi `sha256sum` artefak terpasang == build, hasil `systemctl restart`, satu hasil `systemctl is-active` per unit dari 6 unit UAT terpin (ketergantungan tambahan dicatat terpisah), `/healthz = 200`, `/readyz = 200` (kegagalan install/hash/restart/health atau bukti tak lengkap memicu **restore-and-stop** dari `f7-release-pre/` dengan verifikasi hash asli + unit/drop-ins + restart + health yang sama).
     - Jalankan **authenticated** `CHECK_QDRANT=1 UAT_ADMIN_USERNAME=... UAT_ADMIN_PASSWORD=... bash infra/scripts/onprem-uat-smoke.sh` **`4/4 PASS`** (pastikan env uji `E2E_BASE_URL`/`BASE_URL` dibersihkan dari harness E2E lalu diikat eksplisit ke UAT; verifikasi tier `[4/4]` terautentikasi tereksekusi).
  5. **Live Recall, T10 Audit, Repeat KV Cache A/B & Final `17/17`, Matched "After" Probes, & Read-Only Langfuse (`B02`, `B06`, `B08`, `C05`):**
     - Live `retrieval_recall --expected-cases 41` → `"status": "MEASURED"`, **`hits_at_5=41`**, `corpus_mismatch_count=0`, `input_sha256`.
     - Staged read-only `reconcile-t10-assets.sh --expected-db <db>` (libpq terproteksi) → simpan ringkasan Top-20 active `source_type='sop'` `pending_review` (0 auto-approve).
     - **Repeat `AC-F7-07` pada release final (`C05`):** Pin nilai nonzero `--cache-reuse` terotorisasi dari `llama-server --help` binary terpasang (bukan nilai historis) & kontrol `--cache-reuse 0 --no-cache-prompt`; tahan input lain konstan; untuk **SETIAP arm**, rekam bukti aktivasi per-arm (flag efektif teredaksi `systemctl show -p ExecStart`, hash model+binary+`web/dist`, hasil restart, health unit+endpoints, hash JSON output) & assert **`python3 infra/scripts/uat-live-eval.py --timeout 360 --json`** (admin+user creds terproteksi) **`passed=17 AND failed=0 AND skipped=0`** (switch tak terbukti = *incomplete proof* → restore-and-stop) + catat perbandingan 6-turn terpisah terhadap baseline historis P4 (`481,2 s`, *reported in* `progress.md:12`).
     - Matched **"after"** live `p2_13_perf_profile.mjs --live` (`E2E_BASE_URL` + 4 username berbeda Owner di `E2E_PERF_USERS` — mematuhi aturan stop verbatim `OWNER DECISION #3` pada bagian `F7.2` di atas): simpan JSON mentah **tanpa modifikasi** + `sha256sum` (P2 **tidak** memiliki field top-level `passed`, `p2_13_perf_profile.mjs:882-913,937-942`), dan hitung **derived Coordinator review verdict** (`mode=live`, 6 sel unik `cold/warm × C=1/2/4`, per-sel `C` attempts & completions, `C` sampel e2e, 0 outcome selain sukses, 0 invariant violations, 4 username unik). Labeli perbandingan `candidate-to-final` / `release-to-candidate` terpisah bila ada.
     - Matched **"after"** live `p5_compaction_16turn_probe.mjs --live --topics-file <reviewed.json>` (kredensial **user DAN admin wajib** — tidak opsional — + 2 SOP aktif segmen sama terreview): validasi `mode=live`, `metrics.turns_completed=18` (pisahkan jujur dari label misi `"16-turn"`), **6/6 gate internal `true`**, top-level **`passed=true`**, & simpan JSON mentah + `sha256sum`.
     - **Read-Only HTTP GET Langfuse (`OWNER DECISION #1`):** query `GET /api/public/v2/observations` pada endpoint terdokumentasi di `docs/runbooks/LANGFUSE-ORACLE-VM.md` (**tanpa SSH ke `oracle-vm`**, tanpa modifikasi host lain), korelasikan trace ID non-kosong + time window dengan `journalctl -u ykztir-triage-api` (`0` OTel export error, `0` PII leak; fail-closed `blocked — Owner direction required` bila unreachable/unauthorized/kosong).
  6. **Cross-Lab Verification Audit (Codex):** Validasi bukti live, SHA-256, derived P2 verdict, dan zero regressions (`0` CRITICAL / `0` HIGH / `0` MEDIUM) + post-audit recheck bila ada koreksi.

### Slice `F7.6` — Cross-Lab Final Review & Handover Siap Uji UAT
- **Entry Gate:** Slice `F7.5` seluruhnya hijau + UAT live proof & audit Codex selesai.
- **Role:** Cross-Lab Final Review = **Codex + AGY** (fresh context); Docs Sync = **Hermes DeepSeek**; Gate Runner = Coordinator.
- **Berkas yang Diizinkan Disentuh:**
  - `progress.md`, `feature_list.json`, `session-handoff.md`
  - `tasks/todo-F7-uat-readiness-ux-perf.md` *(pengisian bukti teramati & penutupan kotak oleh Verifier/Coordinator)*
  - `docs/testing/UAT-OWNER-WALKTHROUGH.md` *(baru)*
- **Berkas yang DILARANG Disentuh:** `CONSTRAINTS.md`, `docs/runbooks/UAT-SIGNOFF-CHECKLIST.md` (`42–43`, `81–87`), `evals/golden_dataset/cases.yaml`, `evals/holdout_dataset/*`, laporan historis Phase 1–6B.
- **Exit Criteria (`AC-F7-18`, `AC-F7-19`):**
  - Fresh-context cross-lab final review oleh **Codex (`APPROVED`)** **DAN** **AGY (`APPROVED`)** (`0` CRITICAL / `0` HIGH / `0` MEDIUM).
  - Jika ada temuan audit yang diperbaiki, **wajib jalankan ulang seluruh zero-error gate pada revisi final yang telah direview** (`A01-12`).
  - Final **`bash ./init.sh`** (`B08`) pada checkout lengkap di `lightvela-vm` lulus.
  - Seluruh state files & `docs/testing/UAT-OWNER-WALKTHROUGH.md` (termasuk label terpisah original-to-final, candidate-to-final, P4 6-turn historis `481,2 s`, & derived P2 verdict) tersinkron 1:1 dengan bukti teramati, diikuti post-sync diff check mencakup berkas baru/untracked, `0` CR LF, dan kedua scan `gitleaks` (`git` & `--no-git`).
  - Serahkan **Ringkasan Eksekutif Berbukti (`Observed` vs `Unverified`)** sesuai Misi §3 Slice 6 butir 3, baris 145 (`C09`); tidak ada `git push` atau deploy produksi.
