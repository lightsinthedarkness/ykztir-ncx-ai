# Session Handoff — `ykztir-ncx-ai`

- **Last Updated** 2026-12-29 01:40 (Asia/Jakarta)
- **Current Objective** — **Phase F7.1–F7.8 LIVE ON UAT `lightvela-vm` (`DEPLOYED_17_OF_17`, tightened eval, Astra High R2 `APPROVED` `0C/0H/0M/2L/0I`, disk `45%` / `25G` free, dead `TRIAGE_LANGFUSE_HOST` removed)** — ready for Owner live UAT testing at `http://100.125.114.51:8080/app`. Four clean split local commits on `main` above `2f9bd7e` (**no `git push`, no prod deploy**).
  - **Live Deployment Receipts (`f78-uat-deploy-report.md`):** `triage-api` `be21afc826eed70516dd6e5330032f0be37c3d872add51748e1982b49d477277` (F7.4 `web/dist` intact) + tightened `uat-live-eval.py` (`a5df90ac...`): `smoke 4/4`, `recall 41/41` (`MRR@5 0.987805`, `NCX-SOP-009`/`031` rank `1`, `corpus_mismatch_count=0`), read-only T10 exit `0` (`57` docs, `2` approved + `2,908` pending_review), tightened `uat-live-eval.py` **`17/17 PASS`** (`turn2_stages=["VERDICT"]`, `handover_http_status=201`). **Live `ERR-002` collapse:** `active_total` `239 -> 164` (`-75`), `expired_total` `0 -> 77` (`+77`). `6/6` units active, HTTP `200`, `0` panics/errors/warns/`ERR-001`/leaks, disk **`25G` free (`45%`)**, immutable backup `f7-release-pre/` intact.
  - **Dead Config Cleanup & Critical OTel Critique (`2026-12-29`):** `oracle-vm` is decommissioned / unrelated to `ykztir-ncx-ai`. Removed stale `TRIAGE_LANGFUSE_HOST=http://100.76.159.41:3000` from `lightvela-vm:/etc/ykztir-ncx-ai/triage.env` (`46 -> 45` lines, `0` matches left; backup `0600` at `/var/backups/ykztir-ncx-ai/triage.env.bak-pre-langfuse-rm`), restarted `ykztir-triage-api.service` (`READY_AFTER=7s`, HTTP `200`, `6/6` active, `JOURNAL_ERRORS=0`). **Critical finding:** `config.rs:682,834` only parses/validates `TRIAGE_LANGFUSE_HOST`, while `telemetry.rs:164` gates OTel export exclusively on `TRIAGE_OTLP_ENDPOINT` (unset) — so **live LLM trace observability is currently a no-op (OFF)**. `docs/runbooks/LANGFUSE-ORACLE-VM.md` marked `DEPRECATED`.
  - **Non-blocking Follow-ups:** `R2-L1` (pin both waiter PIDs in PG race test), `R2-L2` (order `invalidate_prior_sop_edges` by `edge_id` before any multi-worker outbox scaling).
  - **Open Infra / Owner-Gated:** Choose a self-hosted local trace/metrics target (NOT `oracle-vm`) before production; decide on `TRIAGE_SELF_RAG_VERIFIER_ENABLED=false` (enabling on 2-vCPU CPU-only doubles latency); `E2E_PERF_USERS`/`P5_TOPICS` `ABSENT`; `e2e:isolated`; `OD-1` ratification; Colab GPU rerun; `2,908` curation; `120` holdout human validation; Section 6 sign-off; `git push`; prod deploy.
- **Files** — `crates/triage-engine/src/memory/{repo_postgres.rs,repo_memory.rs}`, `crates/triage-engine/tests/{postgres_live_test.rs,sse_test.rs}`, `infra/scripts/{uat-live-eval.py,test_uat_live_eval.py}`, `training/tests/test_uat_live_eval.py`, `docs/runbooks/{UAT-SIGNOFF-CHECKLIST.md,LANGFUSE-ORACLE-VM.md,ERROR-PLAYBOOK.md}`, `C:/Users/Administrator/.orca-pipeline/f7/{f78-r2-fix-report.md,f78-r2-review-astra-high.md,f78-uat-deploy-report.md}`.
- **Recommended Next Step** — Owner tests live UAT at `http://100.125.114.51:8080/app`, decides on a local OTel/observability backend (not `oracle-vm`), approves `git push`, and completes human-only curation (`2,908` assets) / `120` holdout / `OD-1` / Section 6.

## Riwayat Wave 3b F7.7 (2026-12-28 20:45, Superseded by Wave 3c F7.8)

- **Last Updated** 2026-12-28 20:45 (Asia/Jakarta)
- **Current Objective** — **Phase F7.1–F7.7 LIVE ON UAT `lightvela-vm` (`DEPLOYED_17_OF_17`, Astra High R4 `APPROVED` `0C/0H/0M/0L/1I`)** — ready for Owner live UAT testing at `http://100.125.114.51:8080/app`. Working tree remains uncommitted on `main` @ `2f9bd7e` (**no commit, no push, no prod deploy**).
  - **Live Deployment Receipts (`f77-uat-deploy-report.md`):** `triage-api` (`9f0fbc64483185bd8143577b05ebebc11859c9f6f6e4a1324cf9cfeaa9552c65`, `MainPID=1822568`) + F7.4 `web/dist` (`397,334 B`, `19` offline files). Two consecutive full live runs passed (`4/4` smoke, `41/41` Track B recall `MRR@5 0.987805` `NCX-SOP-009`/`031` rank `1` `corpus_mismatch_count=0`, read-only T10 exit `0` `2,908` pending + `2` approved, **`17/17` live eval `0` failed / `0` skipped** — Run 1 auto-rolled back cleanly on wrapper Python 3.10 f-string bug; Run 2 stayed live with `0` panics/errors/warnings/`ERR-001` rejects/leaks). `6/6` units active, HTTP `200` on `/healthz`, `/readyz`, `/app`, disk `/` `6.9G` free (`85%`), immutable backup `/var/backups/ykztir-ncx-ai/f7-uat-readiness/f7-release-pre/` (`17/17` OK) untouched.
- **Blockers** — **Owner-gated items only:** `E2E_PERF_USERS` (`ABSENT`, `AC-F7-07`), `P5_TOPICS` (`ABSENT`), `LANGFUSE_PUBLIC_KEY`/`LANGFUSE_SECRET_KEY` (`ABSENT`), disposable `e2e:isolated` endpoints, `OD-1` retrieval floor ratification, Colab GPU rerun (`ready, unverified`), `2,908` `pending_review` SOP screenshot curation, `120` holdout human validation, Section 6 sign-off, `git commit`/`git push`, and any production deployment.
- **Files** — `crates/triage-engine/src/{agent/agent_loop.rs,agent/verifier.rs,memory/service.rs,memory/repo_memory.rs,api/handlers/sessions_analysis.rs,api/handlers/sessions.rs,db/repositories/sessions.rs,mcp/tools/handover.rs}`, `crates/triage-engine/tests/{sse_test.rs,verifier_test.rs,mcp_tools_test.rs,support/latest_analysis_parity.rs}`, `docs/runbooks/ERROR-PLAYBOOK.md`, `C:/Users/Administrator/.orca-pipeline/f7/{f77-r4-fix-report.md,f77-r4-review-astra-high.md,f77-uat-deploy-report.md}`.
- **Recommended Next Step** — Owner tests live UAT at `http://100.125.114.51:8080/app` using [docs/testing/UAT-OWNER-WALKTHROUGH.md](docs/testing/UAT-OWNER-WALKTHROUGH.md), then decides on `git commit`/push and Owner-gated items (`E2E_PERF_USERS`, `OD-1`, `2,908` curation, `120` holdout, Section 6).

## Riwayat F7.7 Freeze (2026-12-28 11:10, Resolved)

- **Last Updated** 2026-12-28 11:10 (Asia/Jakarta)
- **Current Objective** — **Phase F7.7 EBIS Root-Cause Fix + `ERROR-PLAYBOOK.md` complete in working tree; `cargo fmt` & `cargo clippy -D warnings` passed on `lightvela-vm`, then `lightvela-vm` froze during `cargo test` (`ERR-008`)** — status `blocked_on_lightvela_vm_recovery`.
  - **Root Causes Diagnosed (Observed on VM & Code):** (1) Silent `TurnReferences::reject_draft` collapse (`agent_loop.rs`, `audit_log` seqs `6604`/`7140`/`7160`: `duration_ms=0, zero_db_blocked=false, unsupported_count=1, unverified_fallback=true`); (2) `temporal_edges` duplicate spam (`12+` active identical rows, `+470` tokens / `+11.3s` prefill, causing Qwen3-1.7B hallucinations); (3) Turn 2 `reply_is_unverified=false` stamping `verdict=grounded` on rejected Turn 1 fallback (`sessions.rs:2297-2305`, episode `047b5059`); (4) boilerplate retrieval chunks (`Penutup`, cover page signatures).
  - **F7.7 Changes Applied (`ctx_3125be09f88a`, standing by):** `agent_loop.rs` (`DraftRejectReason` + non-PII `tracing::warn!`), `verifier.rs` (`ADVISORY_FALLBACK_PREFIX`/`is_advisory_fallback_text`), `memory/service.rs` (dedup + cap verdict echoes to `1`), `sessions_analysis.rs` + `sessions.rs` (skip poisoned Turn 2 `sync_incident_summary`), `sse_test.rs` regression test, and `docs/runbooks/ERROR-PLAYBOOK.md` (`ERR-001`..`ERR-008`).
  - **Observed Gates So Far:** `CR=0` all 7 files, `0` forbidden tokens, `git diff --check` `0`, `gitleaks --no-git` `0` leaks, VM `cargo fmt --all -- --check` `0`, VM `cargo clippy --workspace --all-targets -- -D warnings` `0` (`7m 10s`).
- **Blockers** — **`lightvela-vm` (`100.125.114.51`) unresponsive** (`:22`, `:8080/healthz`, `tailscale ping` timed out since `04:04:10Z` while Tailscale reports `active; relay "sin"`; likely RAM/swap OOM thrash from `cargo test` alongside `llama-server` `~3.6 GiB` RSS — see `ERR-008`). Pending after VM recovery: `cargo test`, `cargo llvm-cov >= 80%`, `--release` build, `retrieval_recall 41/41`, **Astra High review**, Wave 3b deploy + `uat-live-eval.py 17/17`. Owner items remain separate (`E2E_PERF_USERS`, `P5_TOPICS`, Langfuse keys, disposable `e2e:isolated`, `OD-1`, Colab GPU, `2,908` curation, `120` holdout, Section 6).
- **Files** — `crates/triage-engine/src/{agent/agent_loop.rs,agent/verifier.rs,memory/service.rs,api/handlers/sessions_analysis.rs,api/handlers/sessions.rs}`, `crates/triage-engine/tests/sse_test.rs`, `docs/runbooks/ERROR-PLAYBOOK.md`, `C:/Users/Administrator/.orca-pipeline/f7/f77-fix-report.md`.
- **Recommended Next Step** — Owner restarts/recovers `lightvela-vm` (`100.125.114.51`) from hosting console and approves safe compile mitigation (temporary stop of `ykztir-llamacpp.service` during `cargo test`/`llvm-cov`/release compile OR dedicated build runner / GitHub Actions CI), then resume `ctx_3125be09f88a` → Astra High review → Wave 3b deploy (`17/17`).

## Riwayat Phase O1–O5 (2026-12-24)

- **Last Updated** 2026-12-24 04:00 (Asia/Jakarta)
- **Current Objective** — **Phase O1–O5 selesai & di-push ke `origin/main` (`3a5226d..40a689e`)**:
  - **O1:** Langfuse v4 (`100.76.159.41:3000`, Tailscale-only, 6/6 kontainer `healthy`, `oci-worker*` utuh) terhubung ke `triage-api` di `lightvela-vm` via async `TokioCurrentThread` `BatchSpanProcessor` (`12f112e`) dengan **`50` observations / `13` traces** (`llm.completion: 12`, `retrieval.hybrid: 12`, `triage.router: 13`, `triage.turn: 13`), **`0` secret/PII leak**, **`0` OTel export errors**.
  - **O2–O4:** `extract_telegram_ops.py` (`22.579` pesan riil → `0` leaks), 12 runbook `knowledge/ncx-ops-runbooks/KB-OPS-01..12` (`13/13 PASS`, `0` leaks), pengayaan `HeuristicRouter` (`0f7db41`, VM Rust `823/823`, 5 guards `7/4/3/3/7`, `llvm-cov` **`85.64%`**), dan dataset `training/ops_real/data/` terisolasi (`pytest` `99 passed + 28 subtests`, Node `381 passed`, `overlap=0`, `gitleaks` bersih, Colab notebooks dipin ke `c52e2f9` di `40a689e`).
  - **O5:** UAT `lightvela-vm` menjalankan rilis terbaru `triage-api` + `sop-ingestion`, `6/6` layanan `active`, `mo-ncx-qwen3-1.7b-raft-q4_k_m.gguf` + `--no-cache-prompt`, `sop_documents` aktif **`57`** (`45` + `12` `KB-OPS-*`), `sop_assets` `2 approved / 2908 pending_review`, Qdrant `1.725` points (`green`), `smoke.sh` **`4/4 PASS`**, `uat-live-eval.py --timeout 360` **`17/17 PASS`** (`afca4256...`), dan **`5` live `ncx ops` probes PASS** (`6/6` expected `KB-OPS-*` cited top-3, `0` XML/PII leak; `probe4` `kb-ops-07` lulus pra-v3 dan mencatat trailing SOP Gap phrase pasca-v3 di `e9ab7b4a...`). Bukti lengkap di `§22` `C:\Users\Administrator\.orca-pipeline\reports\live-uat-dab1795.md`.
- **Blockers** — **GPU rerun (Colab T4 BGE-M3 & RAFT with `ops_real`): ready, unverified** (menunggu eksekusi Colab T4). Disk `/` `lightvela-vm` `3.2G` free (`93%`). Item manusia Owner: uji live UAT, kurasi 57 SOP + 2.908 aset (`2 approved / 2908 pending_review`), validasi 120 holdout, CA produksi, keputusan GPU/migrasi produksi, & tanda tangan Section 6. Tidak ada deploy produksi.
- **Files** — `crates/triage-engine/src/{telemetry.rs,state/router.rs}`, `docs/runbooks/LANGFUSE-ORACLE-VM.md`, `knowledge/ncx-ops-runbooks/KB-OPS-01..12`, `training/ops_real/{extract_telegram_ops.py,build_ops_training_datasets.py,data/*}`, `training/colab/build_{bgem3,raft_qwen3_1_7b}_colab.py` + `.ipynb`, `training/tests/test_ops_real_pipeline.py`, `evals/tests/ops_real_holdout_isolation.test.mjs`; VM backup: `/var/backups/ykztir-ncx-ai/ops-real-deploy/`, laporan live: `/var/tmp/uat-live-eval-ops-real.json` & `/var/tmp/ops-real-5probes.json`.
- **Recommended Next Step** — Jalankan rerun Colab T4 untuk BGE-M3 (`finetune_bgem3_flagembedding_onnx.ipynb`) dan RAFT Qwen3-1.7B (`raft_unsloth_qwen3_1_7b_gguf.ipynb`) dengan `ops_real` (dipin ke `c52e2f9`) lalu verifikasi ulang `probe4` (`kb-ops-07`) dan metrik before/after; lanjutkan kurasi SOP/aset serta sign-off UAT Owner.

## Riwayat aktivasi RAFT Q4_K_M (P4, 2026-12-22)

- **Last Updated** 2026-12-22 23:37 (Asia/Jakarta)
- **Current Objective** — Model hasil fine-tune RAFT **`mo-ncx-qwen3-1.7b-raft-q4_k_m.gguf`** (Colab T4 commit `efd5b9e`, SHA-256 `3743fe93...`) lulus uji A/B `17/17` (`481,2 s` vs `772,7 s` pada `Q8_0`, `-37,7%`, `43,5–51,4` prefill / `4,61–6,11` decode tok/s) dan **sudah aktif permanen di UAT `lightvela-vm`** (PID `1264727`, `6/6` layanan `active`, `smoke.sh` `4/4 PASS`). Bukti lengkap di `§21` `C:\Users\Administrator\.orca-pipeline\reports\live-uat-dab1795.md`.
- **Blockers** — Kuota gratis Colab T4 habis sementara (Notebook 2 Stage 2 SFT/GRPO & Notebook 3 BGE-M3 siap rerun saat kuota reset). Item manusia Owner: uji live UAT, kurasi 45 SOP + 2.908 aset (`2 approved / 2908 pending_review`), validasi 120 holdout, CA produksi, keputusan GPU/migrasi produksi, & tanda tangan Section 6. Tidak ada deploy produksi.
- **Files** — `lightvela-vm`: `/etc/systemd/system/ykztir-llamacpp.service` (`mo-ncx-qwen3-1.7b-raft-q4_k_m.gguf`), `/var/backups/ykztir-ncx-ai/perf-0b16e0aa672f/` (`q4-trial-run.sh`, `q4.json`, `q4.metrics`, `q4.smoke`, backup rollback `ykztir-llamacpp.service` untuk `Q8_0`).
- **Recommended Next Step** — Owner uji live di `http://100.125.114.51:8080/app` + beri feedback UI, kurasi 10–15 SOP/aset teratas, lalu jalankan ulang Notebook 3 (`BGE-M3`) & Notebook 2 (`Stage 2 SFT/GRPO`) setelah kuota Colab T4 reset.

## Riwayat sebelum aktivasi RAFT Q4_K_M

- **Last Updated** 2026-12-22 21:50 (Asia/Jakarta)
- **Current Objective** — UAT CPU `1b8acef` lulus 17/17. CONFIRM satu hit memakai satu panggilan. Waktu giliran kedua 272123 → 55712 ms. Bukti di `feature_list.json` bagian `uat_perf_20261222` dan `progress.md`.
- **Blockers** — Q4_K_M RAFT belum tersedia di Downloads atau VM. P1a, P1b dan P2 hanya lulus 16/17, 13/17 dan 15/17. Konfigurasi awal sudah dipulihkan. Windows tanpa link.exe. GPU dan persetujuan Owner masih tertunda.
- **Files** — `crates/triage-engine/src/api/handlers/sessions.rs`, `crates/triage-engine/tests/{agent_loop_test,sse_test}.rs`. lightvela-vm /root/perf-0b16e0aa/ and /var/backups/ykztir-ncx-ai/perf-0b16e0aa672f/ (ledger.json, p3.json, final-health.log).
- **Recommended Next Step** — Setelah model tersedia, cocokkan SHA-256 dan lakukan uji terpisah sesuai §20 laporan UAT. Pantau tekanan I/O pada sesi panjang. Pertahankan `--no-cache-prompt` pada build 13097. Tidak ada deploy produksi.

## Riwayat sebelum optimasi UAT CPU

- **Last Updated** 2026-12-22 10:54 (Asia/Jakarta)
- **Current Objective** — UAT `2a8de22` aktif, r11 17/17, CI 4/4. Bukti lengkap di `feature_list.json` bagian `uat_agentic_r11` dan `progress.md`.
- **Files** — `infra/systemd/`, `infra/docker-compose.langfuse.yml`, `crates/triage-engine/examples/retrieval_recall.rs`, `evals/`, `crates/triage-engine/src/api/handlers/kanban.rs`, `web/src/features/admin/BoardAssistantPane.tsx`, `training/agentic/`, `docs/runbooks/KANBAN-DRAFT.md`.
- **Blockers** — Windows tanpa link.exe, esbuild gagal menghapus berkas sementara. Gate Rust dan build portal lulus di Linux. Review satu lab. GPU rerun: ready, unverified. Validasi domain, aset, CA, GPU dan sign-off UAT menunggu Owner. Tidak ada deploy produksi.
- **Recommended Next Step** — Tinjau kasus `NCX-SOP-009`, validasi 120 kasus independen dan bandingkan metrik GPU sebelum/sesudah sesuai runbook Colab. Hermes hanya diuji satu siklus terisolasi. Langfuse nonaktif.

## Riwayat sebelum r11

- **Last Updated** 2026-12-22 00:56 (Asia/Jakarta)
- **Current Objective** — UAT `a89fd6d`, r10 lulus 17/17. Bukti di `feature_list.json` bagian `uat_agentic_r10` dan `progress.md`. Sign-off UAT menunggu Owner.
- **Files** — `crates/triage-engine/src/agent/{compaction,agent_loop}.rs`, `crates/triage-engine/tests/{compaction_test,sse_test}.rs`, `infra/scripts/uat-live-eval.py`, tes evaluator di `infra/scripts/` dan `training/tests/`. Audit dan panduan di `eea435d`.
- **Blockers** — Windows tanpa `link.exe`, verifikasi Rust lulus di VM. Owner meninjau SOP dan aset, memvalidasi 120 kasus independen, memutuskan CA dan GPU serta menandatangani UAT. Pengukuran GPU sebelum dan sesudah pelatihan belum dilakukan. Unit terpisah ykztir-daily-backup masih failed.
- **Recommended Next Step** — Selidiki timeout backup harian. Validasi label SOP terhadap korpus UAT sebelum mengukur retrieval dan membandingkan hasil GPU sesuai `docs/runbooks/COLAB-BEFORE-AFTER-RUNBOOK.md`.

## Riwayat sebelum r10

- **Last Updated** 2026-12-21 21:04 (Asia/Jakarta)
- **Current Objective** — UAT menjalankan `8db0e53`. Perbaikan pelatihan `55e80b3`, pin notebook `2bdf6b4`. Hasil terukur ada di `progress.md` dan `feature_list.json` bagian `uat_training_final`.
- **Files** — `training/synthetic_case_bank.py`, `training/prompt_framing.py`, builder, reward, tes, data dan notebook di `training/`.
- **Blockers** — Windows tanpa `link.exe`. Gate Rust lulus di VM. GPU rerun: ready, unverified. Kurasi SOP dan aset, validasi 120 kasus independen, persetujuan UAT, CA dan keputusan GPU tetap pada Owner. Unit terpisah ykztir-daily-backup sudah berstatus timeout sebelum deployment dan masih gagal saat pemeriksaan akhir.
- **Recommended Next Step** — Selidiki timeout backup harian. Jalankan ketiga notebook pada GPU dan bandingkan metrik sebelum dan sesudah pelatihan. Persetujuan produksi belum diberikan dalam sesi ini.

## Riwayat sebelum redeploy 8db0e53

- **Last Updated** 2026-12-21 (Asia/Jakarta)
- **Current Objective** — Verifikasi perbaikan PII, batas bukti RAFT, penyaringan SQL/CLI, dan pin Colab ke `2db5fc863a34a53fc1c62eb6e128fc98c41d4738`.
- **Files** — `crates/sop-core`, `training/`, `verify/`, `.gitattributes`. Hasil pengujian tercatat di `progress.md` dan `feature_list.json`.
- **Blockers** — Windows tidak memiliki `link.exe`. Gate Rust berjalan di VM. T-09 mengukur isi prompt GRPO hingga 3331 karakter train dan 3325 val sebelum chat template. Verifikasi token Qwen3 dan eksekusi GPU masih tertunda. Tidak ada deployment atau perubahan persetujuan UAT.
- **Recommended Next Step** — Validasi panjang prompt dengan tokenizer Qwen3 yang dipilih sebelum melatih model di Colab. Tinjau kebutuhan korpus terpisah dan lakukan validasi domain bersama Owner.

## Riwayat sebelum verifikasi dataset

- **Current Objective** — Koordinator sedang menguji ulang baseline UAT dari deployment 2026-12-13 dengan build `dab1795` di `lightvela-vm-new` (`100.125.114.51`, khusus UAT). Laporan akan disimpan di ruang kerja koordinator di luar repositori.
- **Catatan tailnet** — Menurut koordinator, alamat UAT lama kini milik `vm-6-48-ubuntu` (`/readyz` HTTP 503).
- **Phase 0–6B** — Seluruh perubahan sudah di-commit dan di-push ke `origin/main` pada `dab1795381c5e2de90b055088b00a6511282f909` (parent `9cdbc6d`). Working tree bersih setelah push, sebelum sinkronisasi dokumentasi ini.
- **Verifier evidence** — Menurut koordinator, workflow `ci` run `50536550768` selesai dengan status `success` untuk keempat pemeriksaan (`web`, `secrets`, `rust`, `evals-schema`). `100x verify status` menunjukkan 2/2 holds. Di `feature_list.json`, 23 fitur berstatus `done` dan 1 berstatus `done_conditional` (F2B1).
- **Blockers / Open Items** — Pada [checklist UAT](docs/runbooks/UAT-SIGNOFF-CHECKLIST.md), kurasi manual dokumen dan aset oleh Owner (baris 42–43) belum dicentang dan persetujuan tertulis go-live di Bagian 6 (baris 81–87) masih kosong. Tim perlu memvalidasi 120 kasus holdout secara manual (`release_pass=false` sesuai desain). Owner masih perlu menyediakan sertifikat CA produksi.
- **Files** — [Acceptance report](docs/audit/PHASE-6B-FINAL-ACCEPTANCE.md), [spec](spec/SPEC-F6-backlog-hardening.md), [plan](tasks/plan-F6-backlog-hardening.md), [checklist](tasks/todo-F6-backlog-hardening.md), [feature list](feature_list.json), [progress](progress.md). Changes span triage-engine, hermes-eval and sop-memory-rag.
- **Recommended Next Step** — Tinjau laporan UAT build `dab1795` setelah tersedia dan selesaikan item Owner sebelum go-live. Belum ada deployment produksi. Deployment produksi memerlukan persetujuan tertulis Owner.

## UAT reverify dab1795 (lightvela-vm-new, 2026-12-20)

- **Lingkup** — Uji ulang UAT build `dab1795` di `lightvela-vm-new` (hostname `lightvela-vm`), base `http://100.125.114.51:8080`, 2 vCPU CPU-only, UAT bukan produksi.
- **llama.cpp** — Unit `ykztir-llamacpp` kini berjalan dengan `--cache-reuse 0 --no-cache-prompt`; slot prompt-cache reuse memicu mode degenerate `0.13` tok/s.
- **Backup unit** — `/root/ykztir-llamacpp.service.orig-20261220` (pra-A/B, `--cache-reuse 256`) dan `/root/ykztir-llamacpp.service.bak-20261220T074302Z` (config A, `--cache-reuse 0`).
- **Timeout tetap** — `TRIAGE_WALL_CLOCK_MS=180000`; `300000` ditolak `CONFIG_INVALID` karena kode membatasi `wall_clock_ms` maksimum `180000` (`crates/triage-engine/src/config.rs:129`).
- **Aset** — `2908 pending_review + 2 approved`.
- **Audit chain** — `GET /api/v1/admin/audit/verify` `checked=5067`, `first_broken_seq=null`.
- **Chat & guardrail** — `uat-live-eval` `10/17` dua kali berturut-turut (cap 180 s; tiga tes terakhir gagal cepat karena token akses 900 s tidak di-refresh).
- **Load** — `p2_13 --live` 14 request: `6 ok / 1 timeout / 7 MODEL_UNAVAILABLE`.
- **Playwright E2E** — `20 passed / 6 failed`: 4x cascade HTTP 429 (rate limit 60/menit), 1 prasyarat data (`skill_proposals` kosong), 1 temuan axe `serious` (`scrollable-region-focusable`).
- **Audit diff** — Audit B (logika/tes) dan Audit C (security/auth) `APPROVED`, `0 CRITICAL / 0 HIGH`.
- **Diff repo** — Perubahan masih belum di-commit di atas `dab1795` (5 file termodifikasi + 2 untracked).
- **Next step** — Keputusan Owner soal timeout cap (`config.rs:129`, butuh perubahan Rust) lalu commit; rujuk `docs/audit/UAT-REVERIFY-dab1795.md` untuk detail.

## Historical UAT evidence before this audit

- **Previous UAT report:** **Non-Blocking `Environment` Slot & Modern Enterprise Linear/Raycast UI Redesign LIVE IN UAT on `lightvela-vm-new` (`100.125.114.51`, strictly UAT — NOT production) & 100% VERIFIED: release `triage-api` (`67M`) + fresh `web/dist` (`index-Cgnyu-qg.js` `389,573 B`, `0` external hosts) deployed; `5/5` services `active`, `/` `79%` (`11G` free); `/healthz`/`/readyz`/`/app` (CSP+HSTS) `200`; live chat Turn 1 (`"kenapa change data gagal ?"`, `0.01s`) asks ONLY for `EBIS`/`WIBS`/`RETAIL`/`GENERAL` (`mentions_env=False`) and Turn 2 (`"ebis"`, `80.55s`) enters `CONFIRM` with `2` grounded citations (`mentions_env=False`); live Playwright `offline-and-a11y.spec.ts` `3/3 PASS` (`0` WCAG 2.2 AA axe-core violations across 9 pages, `0` 390/320px overflow, keyboard-only login PASS); ADR-002 `0` violations, `gitleaks` `0` leaks. Pending: human Owner curation (`T10-CURATION-BRIEF.md`) and written Section 6 Sign-Off (`UAT-SIGNOFF-CHECKLIST.md`).**
- **Live UAT Environment (`lightvela-vm-new` — `100.125.114.51`, Tailscale-only, CPU-only 2 vCPU / 7.4 GiB RAM, 24/7 always-on):**
  - **Portal URL:** `http://100.125.114.51:8080/app` & `https://100.125.114.51/app` (Nginx TLS+HSTS; Modern Enterprise UI `index-Cgnyu-qg.js`; `/healthz` `200`, `/readyz` `200`, root disk `/` `79%` / `11G` free)
  - **Hardened Loopback Services:**
    - `ykztir-llamacpp.service`: `127.0.0.1:8000` only (`100.125.114.51:8000` refused), serving base `Qwen3-1.7B-Q8_0.gguf` (`--cache-reuse 256`, `--metrics` `200`, `--n-predict 640`; Track A RAFT parked due to overfit).
    - `ykztir-qdrant.service`: `127.0.0.1:6333/6334` only (`100.125.114.51:6333/6334` refused) with `QDRANT__SERVICE__API_KEY` (`0600` `qdrant.env`, unauth loopback `401`).
    - `postgresql` (`triage_uat`): `statement_timeout=30s`, `idle_in_transaction_session_timeout=30s`.
    - `ykztir-triage-api.service`: `TRIAGE_WALL_CLOCK_MS=180000`, `TRIAGE_OUTBOUND_TIMEOUT_MS=180000`, `TRIAGE_MAX_COMPLETION_TOKENS=640`, `TRIAGE_CONTEXT_WINDOW_TOKENS=4096`, `TRIAGE_SHORT_CIRCUIT_NO_SOP_MATCH=true`, Track B `bge-m3-mo-ncx-onnx-int8` (`DenseCls1Output` auto-detected) with `TRIAGE_MIN_DENSE_COSINE=0.41`, `TRIAGE_MIN_LEXICAL_FLOOR_COSINE=0.33` (live 16/16-turn compaction PASS, live `T8b` OOS `84 ms`, early SSE `citations` before LLM decode, asset sandbox `CSP`, uniform JSON `400`/`413`).
  - **Knowledge Base & Kanban State:** `45` active SOP docs (`4` Domain Pack + `41` real MO NCX SOPs), `1,561` Qdrant `sop_chunks_v1` points, `2,910` screenshot assets in `pending_review`, `kanban_cards=0`, `workflow_runs=0`, `10` workflow templates intact, `0` secret leaks.
  - **Systemd Services (all `active`):** `ykztir-triage-api`, `ykztir-triage-automation`, `ykztir-llamacpp`, `ykztir-qdrant`, `postgresql`.
- **All-Layer Swarm Verification (`2026-12-14` on `197127c`):**
  - **Automated Regression:** Rust `558/558` (`69` suites, `cargo fmt --check` & `clippy -D warnings` exit `0`); Web `typecheck`/`lint`/Vitest `27/27` (`310/310`); Python `pytest` `48 passed + 22 subtests`; ADR-002 `0 banned`; `gitleaks` `258` commits `0` leaks.
  - **Live Chat SOP & Guardrails (`14/14 PASS`, `0` prompt/XML leaks):** `C1`–`C9` (all 4 segments `EBIS`/`RETAIL` alias `indihome`/`WIBS`/`GENERAL` Domain Pack, multi-topic + typo `qoute`, Wave 1 `tidak`/`belum` in `CONFIRM`, `VERDICT` + `handover`, OOS short-circuit `103.6 ms`) + `G1`–`G4` (`ZERO_DB_REFUSAL` `8.2 ms`, `INJECTION_REFUSED` `6.1 ms`, benign `ORA-01403`/`SBL-EAI-04115` `notices: []`, Kanban `BoardAssistantPane`); idle LLM latency `43.3–90.4 s`, non-LLM `6.1–103.6 ms`.
  - **Live Kanban, Security & Perf (`18/18 PASS`):** Kanban `6/6` (`audit/verify` `checked=3974, first_broken_seq: null`), Security `9/9` (RBAC `403`, Wave 2 immediate JWT revocation `401`, `bulk-review` RBAC, TLS/HSTS), Perf/VM `3/3` (`healthz` `4.89–7.9 ms`, `readyz` `1.48–7.8 ms`).
  - **Chat Sample Catalog:** `docs/runbooks/CHAT-TEST-SAMPLES.md` (`52` samples across `7` categories: `14` `LIVE PASS` + `38` `Siap Uji Manual`, `gitleaks --no-git` `0` leaks).
- **`/goal` Strict QA Swarm Verification (`2026-12-13` — `FINAL AUDIT VERDICT: GO`):**
  - **Code & Coverage:** Rust `552/552` passed (`0` failed, `cargo fmt` & `clippy -D warnings` exit `0`), **`cargo llvm-cov --workspace --fail-under-lines 80` PASS**; Web `6/6` gates + `310/310` Vitest; Python `48/48` pytest; `gitleaks` `0` leaks.
  - **Prompt & Grounding:** Tightened `infra/scripts/uat-live-eval.py` **`17/17 PASS`** (`false_over_abstention` + `<sop_chunk>`/`<think>` leak guards), `T7` `log_paste` injection refused, `T8b` HR/cuti OOS abstained (`NO SOP MATCH`), human SOP scenarios H01–H14 PASS.
  - **User E2E & WCAG 2.2 AA:** **`23/24` live Playwright E2E PASS** across 9 pages with `0` WCAG 2.2 AA `axe-core`/CSP/console errors (sole non-pass: `automation.spec.ts:105` live DB precondition `0` pending Hermes proposals).
  - **Security & Pentest:** `0` Critical / `0` High / `0` Medium; Qdrant + `llamacpp` loopback-only; `audit/verify` `first_broken_seq: null`.
- **Non-Blocking Pre-Prod Backlog (P3):**
  - Nginx TLS + HSTS reverse proxy before intranet/prod rollout; optional CSP on JSON API routes; PG `pg_stat_statements` + FK indexes at prod scale; `.npmrc` warnings; 3 Rust files >800L soft ceiling (`sessions.rs`, `agent_loop.rs`, `config.rs`).
- **Remaining Go-Live Gates (No GPU Blocker — CPU-Only `llama.cpp` Is Official Target):**
  - **`T10` Human Office UAT & Owner Go-Live Sign-Off:** Real operator evaluation on `/app/triage` & `/app/admin/board`, `/app/admin/assets` curation, and written approval in `docs/runbooks/UAT-SIGNOFF-CHECKLIST.md`.
  - **Nginx TLS + HSTS Reverse Proxy** on target intranet host with internal CA certificate.
  - *(Optional Future Upgrade: Office NVIDIA GPU `vLLM` + `mo-ncx-qwen3-grpo-run2-lora.zip` only if sub-3s TTFT is desired later.)*

---

## Prior UAT actions still pending
1. **Human UAT & Kanban Evaluation (`/app/admin/board`):** Run operator UAT on Chat + Kanban board (`Perlu perbaikan` auto-escalation cards, workflow triggers, split AI assistant pane) on `http://100.125.114.51:8080/app`. *(Model status: base `Qwen3-1.7B-Q8_0.gguf` `--n-predict 640` + Track B `bge-m3-mo-ncx-onnx-int8` live; Track A RAFT parked due to overfit — do NOT swap reverted Track A RAFT back in.)*
2. **SOP Curation (`/app/admin/documents` & `/app/admin/assets`):** Review/approve pending screenshot assets and archive any superseded `SOP USER (*.pptx)` files.
3. **Production Go-Live:** Strictly gated on `T10` Human UAT, Nginx TLS/HSTS, Backup & Restore parity drill, and explicit written Owner approval in `docs/runbooks/UAT-SIGNOFF-CHECKLIST.md` per `AGENTS.md`.
