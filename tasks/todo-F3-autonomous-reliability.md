# Task Checklist — Phase 3: Autonomous Agent Reliability (`todo-F3-autonomous-reliability.md`)

- **Feature ID:** `F3-autonomous-reliability`
- **Spec:** [spec/SPEC-F3-autonomous-reliability.md](../spec/SPEC-F3-autonomous-reliability.md)
- **Plan:** [tasks/plan-F3-autonomous-reliability.md](plan-F3-autonomous-reliability.md)
- **Audit:** [docs/audit/PHASE-3A-AUTONOMOUS-RELIABILITY-AUDIT.md](../docs/audit/PHASE-3A-AUTONOMOUS-RELIABILITY-AUDIT.md)
- **Status:** `complete_uncommitted_awaiting_owner_commit_approval` — F3.1–F3.4 sudah diimplementasikan dan diaudit. Perubahan belum di-commit, menunggu persetujuan Owner. Phase 3C belum dimulai.
- **Bukti** — [Laporan Phase 3B](../docs/audit/PHASE-3B-AUTONOMOUS-RELIABILITY-REPORT.md), 2026-12-18, berdasarkan hasil Verifier di dispatch `ctx_0e6c9d3b0585`. Angka workspace per tahap bersifat kumulatif.
- **Cara membaca** — Centang pada nama tes menunjukkan cakupan hasil akhir. Bukti urutan RED sebelum implementasi dan catatan refactor terpisah tidak tersedia, sehingga kedua butir proses tetap terbuka. Hasil Audit B dan C per tahap tercantum di laporan.

---

## Gate 0 — Phase 3A Audit & Gated Docs Approval

Owner memberikan **CONDITIONAL APPROVAL** untuk Phase 3A dan **GO untuk F3.1**. Bukti tersebut tidak merinci persetujuan tiap dokumen atau konfirmasi parameter §7.3 secara terpisah. `init.ps1` tidak dijalankan.

- [x] Owner memberikan persetujuan bersyarat atas audit independen commit `5030023` (`docs/audit/PHASE-3A-AUTONOMOUS-RELIABILITY-AUDIT.md`) dan mengizinkan F3.1 dimulai.
- [ ] Gated Spec diverifikasi & disetujui (`spec/SPEC-F3-autonomous-reliability.md`, termasuk keputusan eksplisit `D1`–`D8`).
- [ ] Staged Implementation Plan diverifikasi & disetujui (`tasks/plan-F3-autonomous-reliability.md`).
- [ ] TDD Task Checklist diverifikasi & disetujui (`tasks/todo-F3-autonomous-reliability.md`).
- [ ] Approval Owner atas Spec/Plan/Todo & konfirmasi parameter default (§7.3 Spec).
- [ ] Baseline health check lulus: `powershell -ExecutionPolicy Bypass -File .\init.ps1` (atau `./init.sh`).

---

## Stage F3.1 — Durability Core, All Workspace Callers & Visual Workflow Execution (`P1-08` + `A4`)

**Bukti F3.1 · putaran 2** — [10 tes PostgreSQL](../crates/triage-engine/tests/f31_postgres_live_test.rs) dalam workspace, `_sqlx_migrations` maksimum `17`. Fmt dan clippy exit 0, workspace 658 passed / 0 failed, zero_db 3/3, guards 7/4/3/7, llvm-cov exit 0 (lines 83.62%), Gitleaks 0 leaks, 100x 2/2 holds, web tsc exit 0 dan Vitest 19/19. Audit B putaran 2 **APPROVED**, Audit C **CONDITIONAL APPROVAL** (LOW).

- [ ] **RED Tests (`F3.1` — tulis tes gagal lebih dulu & catat output gagal yang diharapkan sebelum menulis migrasi/kode):**
  - [x] `pg_migration_0016_to_0017_populated_upgrade_and_rollback_compat`
  - [x] `pg_workflow_retry_reuses_run_and_snapshot_no_drift`
  - [x] `pg_workflow_crash_after_card_node_no_duplicate_card`
  - [x] `pg_workflow_transient_dependency_and_failed_node_retry`
  - [x] `pg_workflow_worker_restart_and_lease_fence_single_effect`
  - [x] `pg_workflow_webhook_lost_response_and_4xx_no_retry`
  - [x] `pg_durable_job_permanent_error_immediate_dead_letter`
  - [x] `pg_durable_job_lease_expired_escalates_dead_letter`
  - [x] `pg_workflow_two_parallel_workers_single_execution`
  - [x] `pg_workflow_approval_replay_idempotent_and_crash_resumable`
- [x] **GREEN Implementation (`F3.1`):**
  - [x] `migrations/0017_autonomous_reliability.sql`: preflight non-destruktif duplikat `workflow_runs.durable_job_id` (`superseded_durable_job_id`) + partial unique index, preflight non-destruktif duplikat marker historis `SopGap` feedback (1 canonical `linked_feedback_id`, duplikat dipertahankan `NULL`), `workflow_runs.{active_continuation_id,active_continuation_gate_id}`, tabel `workflow_approval_decisions` (`PRIMARY KEY (run_id, node_id, approval_idempotency_key)` + `UNIQUE (run_id, node_id)`) + `sop_revision_outbox_payloads` + `automation_sync_cursors` + `eval_run_errors` + `eval_run_finding_attempts` (bukti attempt per-run immutable + seed dari `eval_findings`) + `skill_proposal_artifacts`, kolom `durable_jobs.dead_letter_escalated_at`, kolom/index lease+cycle Kanban + `dedupe_key` komentar + `linked_feedback_id`, kolom `sop_documents.{revision_seq,content_sha256}`, perluasan `durable_jobs.job_kind` CHECK (6 kinds), kolom & backfill legacy Hermes (`eval_runs.{durable_job_id,lease_owner,lease_expires_at,lease_attempt,eval_stage,proposals_reserved,error_code,provenance_synced_at}`, `eval_findings.{eval_attempts,next_retry_at,is_terminal_unmeasured,retry_lease_owner,retry_lease_until}`, `skill_proposals.submission_state` backfilled lalu `DEFAULT 'reserved' NOT NULL` + kolom bukti kreasi Git durabel — gate state migrasi di `F3.1`, outcome sink Git legacy di `F3.4`), uji downgrade mengarsip/mengkarantina terminal new-kind & dead-lettered/terminal `mode = "resume"` `workflow_run` (termasuk uji requeue-after-restart & lookahead pagination row `jobs/repo_postgres.rs:291-316`), dan grants `triage_app`. Hentikan semua produsen termasuk API/approval, automation dan setiap penulis `durable_jobs`, tunggu transaksi selesai sebelum karantina, pastikan hitungan baris inkompatibel nol di semua status, lalu uji startup `5030023` dengan `TRIAGE_SKIP_MIGRATIONS=true` pada skema `0017`.
  - [x] `jobs/{mod.rs,repo_postgres.rs,repo_memory.rs}`: `is_retryable_error_code`, `fail(..., retryable)`, strict `lease_expires_at > $now` fence pada `complete`/`fail`/`renew_lease`, `enqueue_in_tx`, durable redrive eskalasi `dead_letter_escalated_at`. Untuk `complete`, `fail`, dan `renew_lease`, kunci baris `FOR NO KEY UPDATE` lebih dahulu, lalu gunakan `clock_timestamp()` PostgreSQL setelah lock, tanpa waktu dari caller. Uji ketiga operasi yang terblokir sampai kedaluwarsa. Untuk write workflow, periksa lagi setelah mutasi sebelum commit dan rollback bila lease kedaluwarsa saat jeda.
  - [x] `workflows/{mod.rs,service.rs,repo_postgres.rs,repo_memory.rs,executor.rs}` & `api/handlers/workflows.rs`: `POST /api/v1/admin/workflow-runs/{run_id}/resume` mewajibkan `expected_node_id` & menurunkan `approval_idempotency_key` non-null server-side (`api-auto:<uuid>`) saat absen (`D1`); presedensi replay identik pada kedua API (cek `workflow_approval_decisions` dulu: exact replay → `200 OK` state existing meski di `g2`, mismatched/unkeyed replay → `409`); atomic approval TX + `workflow_approval_decisions` + `active_continuation_id`/`active_continuation_gate_id` + resume payload `{mode: "resume", run_id, workflow_id, gate_node_id, continuation_id, approval_idempotency_key}` + 0 enqueue pada `Reject`/rollback + `Reject` menandai sisa node `skipped` (`D2`); pertahankan `status = 'running'` & binding continuation pada retryable node failure hingga attempt exhaustion (`approve → transient failure → same continuation succeeds`, sementara `superseded g1 stays inert` pasca `g2`); write-fencing `FOR NO KEY UPDATE` pada `durable_jobs` + recheck expiry memakai waktu segar pasca-lock + continuation check pada `update_run` & `upsert_node_run` (`workflows/repo_postgres.rs:502-508, 615-625`, termasuk uji pause antara validasi dan mutasi); lookup-or-create `workflow_run` per `durable_job_id` dengan `graph_snapshot` immutable, retry node `Failed`, preserve `WaitingApproval`, header `Idempotency-Key: ncx-wf:<run_id>:<node_id>`, klasifikasi HTTP 4xx (`InvalidArgument`) vs 408/429/5xx (`DependencyUnavailable`). Setelah ada keputusan di `workflow_approval_decisions` untuk run tersebut, trigger lama wajib diakui tanpa eksekusi node, efek samping, atau perubahan state, termasuk setelah binding hilang di `g2` atau status terminal. Periksa saat dispatch dan pada setiap transaksi write dengan `expected_continuation_id = None` dan `NOT EXISTS` keputusan untuk run itu. Uji reclaim setelah approval sebelum ack trigger, hanya continuation boleh berjalan.
  - [x] `kanban/service.rs` (`301-408`): guard `card_kind == Approval && workflow_run_id.is_some()` **sebelum** jalur generic `move_column` (`381-408`) agar exact replay mengembalikan `200 OK` kartu existing (0 mutasi/audit/enqueue) meski run sudah di `g2`, dan mismatched stale move pada kartu `done`/`blocked_failed` ditolak `409` tanpa masuk jalur move biasa.
  - [x] `bin/triage-automation.rs` (`340-354, 384-393, 414, 461`): periksa return `bool` `job_repo.complete()`, pakai `is_retryable_error_code`, durable redrive eskalasi `LEASE_EXPIRED` & dead-letter, jalankan mode `resume` dengan `continuation_id` & `WorkflowWriteFence`, pertahankan binding continuation pada retryable failure sampai attempt exhaustion.
  - [x] Perbarui seluruh workspace callers & existing tests dalam `F3.1`: `web/src/lib/api/client.ts:596-607`, `web/src/lib/api/client.test.ts:386-389` (argumen ke-3 → `expected_node_id` + assert `expected_node_id` & `review_note`), `web/src/features/admin/WorkflowsPage.tsx:407-416`, `crates/triage-engine/tests/workflows_kanban_api_test.rs:443-494` (jalankan continuation job sebelum assert penyelesaian hilir) `& 520-537, 801-828` (wajib `expected_node_id` + tes 400), `crates/hermes-eval/src/bin/hermes-eval-daemon.rs:213-222`, `crates/triage-engine/tests/jobs_api_test.rs:157-164, 210, 300, 554`, `crates/triage-engine/tests/postgres_live_test.rs:1590, 1743`.
- [ ] **REFACTOR & Re-Verify (`F3.1`):** Rapikan helper/SQL duplikat tanpa mengubah perilaku, lalu jalankan ulang seluruh tes `F3.1` (termasuk `npm --prefix web run typecheck` & `npm --prefix web run test`).
- [x] **Stage F3.1 Review, Debugging & Evidence Gate:** Review diff, audit adversarial, pastikan 0 error, dan catat bukti output dari `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, dan `cargo test --workspace -- --test-threads=1` (dengan `TRIAGE_TEST_DATABASE_URL` aktif, 10/10 tes `F3.1` dieksekusi pada isolated PG migrasi `0017`).

---

## Stage F3.2 — Kanban Autonomous Recovery (`P1-09` + `A5` + `D3`)

**Bukti F3.2** — [Tes PostgreSQL](../crates/triage-engine/tests/f32_postgres_live_test.rs) 5 passed / 0 failed. Fmt dan clippy exit 0, workspace 663 passed / 0 failed, zero_db 3/3, guards 7/4/3/7, llvm-cov exit 0 (lines 83.67%, regions 80.93%, functions 76.24%, 663 passed), Gitleaks 0 leaks, 100x 2/2 holds, web tsc exit 0 dan Vitest 19/19. Audit B **APPROVED**, Audit C **CONDITIONAL APPROVAL**.

- [ ] **RED Tests (`F3.2` — tulis tes gagal lebih dulu & catat output gagal yang diharapkan):**
  - [x] `pg_kanban_auto_triage_crash_recovery_after_claim_desc_comment`
  - [x] `pg_kanban_auto_triage_audit_failure_recovers_after_lease_expiry`
  - [x] `pg_kanban_auto_triage_escalates_blocked_failed_after_max_attempts`
  - [x] `pg_kanban_sweeper_never_touches_human_in_progress_card`
  - [x] `pg_kanban_oldest_auto_card_age_metric`
- [x] **GREEN Implementation (`F3.2`):**
  - [x] `kanban/{mod.rs,repo_postgres.rs,repo_memory.rs,service.rs}`: initial claim (`backlog -> in_progress`, `auto_triage_lease_owner IS NULL`) + `audit.append_in_tx` dalam 1 PG TX (rollback mengembalikan ke `backlog`); active-worker writes ter-fence `(owner, attempt_id, lease_until > $now, column, human state)` (stale worker → `ReviewConflict` dan **tidak pernah mengekskalasi**); expired-lease sweeper recovery/escalation dalam TX PG atomik membandingkan prior non-null owner, prior attempt_id, `lease_until <= $now`, `in_progress`, `archived_at IS NULL`, `assignee_user_id IS NULL` (rotasi attempt atau eskalasi sekali ke `blocked_failed`); clear lease saat human move/assign; query `oldest_unfinished_auto_triage_card_age_secs(now) -> Option<i64>` (`None` bila kosong).
  - [x] `kanban/investigate.rs` & `bin/triage-automation.rs`: idempotent description marker `<!-- auto_triage_cycle:<cycle_id> -->` + `dedupe_key` komentar AI/eskalasi memakai `ON CONFLICT (card_id, dedupe_key) WHERE dedupe_key IS NOT NULL DO NOTHING` dalam commit ter-fence, pemanggilan sweeper & pencatatan metrik per tick.
- [ ] **REFACTOR & Re-Verify (`F3.2`):** Rapikan kode & jalankan ulang seluruh tes `F3.2`.
- [x] **Stage F3.2 Review, Debugging & Evidence Gate:** Review diff, audit adversarial, pastikan 0 error, dan catat bukti output dari `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, dan `cargo test --workspace -- --test-threads=1` (dengan `TRIAGE_TEST_DATABASE_URL` aktif, 5/5 tes `F3.2` dieksekusi).

---

## Stage F3.3 — Knowledge Consistency & Transactional Outbox (`P1-10` + `A6` + `AC-F3-06a` + `D4`)

**Bukti F3.3** — [Tes PostgreSQL](../crates/triage-engine/tests/f33_postgres_live_test.rs) 5 passed / 0 failed. Fmt dan clippy exit 0, workspace 668 passed / 0 failed, zero_db 3/3, guards 7/4/3/7, llvm-cov exit 0 (lines 83.90%, regions 81.00%, functions 76.52%, 668 passed), Gitleaks 0 leaks, 100x 2/2 holds, web tsc exit 0 dan Vitest 19/19. Audit B **CONDITIONAL → APPROVED** pada putaran 2, Audit C **CONDITIONAL APPROVAL**. NEW-2 LOW (transaksi PostgreSQL selama `scan_pages`) ditunda.

- [ ] **RED Tests (`F3.3` — tulis tes gagal lebih dulu & catat output gagal yang diharapkan):**
  - [x] `pg_outbox_atomic_with_sop_and_feedback_mutations`
  - [x] `pg_feedback_kanban_dedupe_beyond_100_cards`
  - [x] `pg_sop_lifecycle_v1_v2_archive_transient_failure_recovery`
  - [x] `pg_outbox_ignores_stale_v1_event_after_v2_or_archive`
  - [x] `pg_consistency_sync_scans_over_200_with_dual_active_and_hash_parity`
- [x] **GREEN Implementation (`F3.3`):**
  - [x] `sop-memory-rag/src/transport.rs` (`53-79, 938-965`: tambah `ChunkPayload.revision_seq` + decoding backward-compatible untuk payload Qdrant legacy pre-`0017`) & `sop-memory-rag/src/store.rs`: implementasikan `inspect_document_versions(doc_id)` mengembalikan seluruh versi aktif, chunk count, `canonical_chunks_sha256` dari pasangan terurut kanonis `(chunk_id, recomputed_scrubbed_content_sha256)` (menangkap chunk swap), `stored_vs_recomputed_mismatch_count`, dan `max_revision_seq`.
  - [x] `api/handlers/admin.rs` + `db/repositories/{documents.rs,assets.rs}`: PG-first jalur tunggal (larang jalur legacy vector-first); atomic TX B (`promote_version` + `revision_seq` + `content_sha256` + `assets.upsert_many` + `sop_revision_outbox_payloads` ter-scrub + `audit.append_in_tx` + `enqueue_in_tx(outbox_sop_revision_sync)`) dan atomic `archive` + `audit.append_in_tx` + `enqueue_in_tx(outbox_sop_archive_sync)` dengan kontrak deferred response counters (`admin.rs:236-246, 392-396`: `points_upserted = 0` / `points_deactivated = 0`, `sync_status = "queued"`, `revision_seq`, `outbox_job_id`).
  - [x] `api/handlers/feedback.rs` + `db/repositories/feedback.rs`: atomic `feedback(Unhelpful)` + `audit.append_in_tx` + `enqueue_in_tx(outbox_feedback_invalidate)` + `enqueue_in_tx(outbox_feedback_kanban_escalate)`; gunakan `linked_feedback_id` unique constraint (hapus scan 100 kartu).
  - [x] `bin/triage-automation.rs`: capability guard (hanya worker ber-embedder penuh `has_full_retrieval_env == true` mengklaim `outbox_sop_revision_sync`, bukan jalur version-only `NoopDenseEmbedder`); consumer outbox 4 kind `F3.3` ter-serialisasi per `doc_id` (PG advisory lock) + post-write PG re-check repair (menangani consumer `v1` terjeda pasca baca PG saat `v2`/arsip selesai).
  - [x] `automation/service.rs` + `memory/{mod.rs,service.rs,repo_postgres.rs}`: repair memulihkan entity/edge yang hilang walau baris `temporal_episodes` identik sudah ada (menembus early-return `memory/repo_postgres.rs:108-130`); `exec_consistency_sync` dengan `ConsistencySyncConfig` cursor pagination tersimpan di `automation_sync_cursors` + **uji cursor restart mid-pass** (fixture `50 × 2 = 100` atas `250` dokumen memaksa ≥3 tick), `include_archived: true`, deteksi dual-active `v1+v2` + canonical sorted pairs hash parity + legacy hash backfill vs legacy payload hilang + cek aktual temporal edges & invalidasi insiden feedback `unhelpful` + auto-enqueue repair + **budget terpisah `N_dirty = 4`, `N_repair = 3`, `N_clean = 3`** (`N_total = 10`, cap produksi `200`) + **cap-exceeded outcome** + entire clean rescan (`drift_count == 0, unrepairable_drift_count == 0, pending_repairs == 0, truncated == false`).
- [ ] **REFACTOR & Re-Verify (`F3.3`):** Rapikan kode & jalankan ulang seluruh tes `F3.3`.
- [x] **Stage F3.3 Review, Debugging & Evidence Gate:** Review diff, audit adversarial, pastikan 0 error, dan catat bukti output dari `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, dan `cargo test --workspace -- --test-threads=1` (dengan `TRIAGE_TEST_DATABASE_URL` aktif, 5/5 tes `F3.3` dieksekusi).

---

## Stage F3.4 — Hermes 8-Scenario Crash-Recovery, Provenance Outbox & Hermes Sync (`P1B-C04` + `AC-F3-06b` + `D6`–`D8`)

**Bukti F3.4 · setelah perbaikan putaran 3** — [Tes PostgreSQL](../crates/triage-engine/tests/f34_postgres_live_test.rs) 8 passed / 0 failed. Fmt dan clippy exit 0, workspace **679 passed / 0 failed / 0 ignored**, zero_db 3/3, guards 7/4/3/7, llvm-cov exit 0 (**lines 84.23%**, regions 81.05%, functions 76.71%, 679 passed) tanpa reset database, Gitleaks exit 0 (`no leaks found`), 100x 2/2 holds. Audit B **CHANGES REQUESTED → APPROVED** pada putaran 2. Audit C **CONDITIONAL APPROVAL** (LOW), F1–F3 diperbaiki pada putaran 3, F4 (TOCTOU) diterima sebagai INFO.

**Evals dan web** — `CI=1 node --test tests/*.test.mjs` 313/313 passed, exit 0. `validate_cases`, `validate_domain_pack`, `validate_ci` exit 0, `seed_fixtures --check` OK (`files=6 bytes=6719`). Node 24 Vitest 28 files / 330 tests passed, typecheck exit 0. Linux VM build exit 0, bundle OK (terbesar 389724 B, 13 file), offline OK (19 file).

- [ ] **RED Tests (`F3.4` — 8 Wajib §13.7 + `AC-F3-06b`; tulis tes gagal lebih dulu & catat output gagal yang diharapkan):**
  - [x] `pg_hermes_c04_1_crash_after_reservation_before_git`
  - [x] `pg_hermes_c04_2_crash_after_git_before_ack`
  - [x] `pg_hermes_c04_3_local_branch_commit_failure_cleanup`
  - [x] `pg_hermes_c04_4_rollback_failure_db_down_reconciles`
  - [x] `pg_hermes_c04_5_ambiguous_http_timeout_adopts_pr`
  - [x] `pg_hermes_c04_6_stale_reservation_ttl_reconciliation`
  - [x] `pg_hermes_c04_7_durable_outbox_retry_and_provenance`
  - [x] `pg_hermes_c04_8_measured_null_verdict_selective_retry`
- [x] **GREEN Implementation (`F3.4`):**
  - [x] `triage-engine/src/api/handlers/hermes.rs` (`187-191, 235-245`) & `triage-engine/src/db/repositories/hermes.rs` (`1171-1196, 1235-1270`): tegakkan confirmation gate `submission_state == 'submitted'` pada `record_benchmark` dan jalur `ProposalDecision::Approved` di `review_proposal`; tx-aware `create_proposal` + `skill_proposal_artifacts` + `enqueue_in_tx(hermes_proposal_submit)` (default `'reserved'`, payload < 512B); fenced `submission_state`/`lease_owner`/`commit_sha`/`reservation_lease_until` & bukti kreasi Git durabel; pisahkan `proposals_reserved` vs `proposals_created`; `eval_run_errors`, **`eval_run_finding_attempts` immutable** ditulis atomik pada setiap `upsert_finding` (beserta uji urutan Run B mengukur baris `NULL` milik Run A sebelum Run A kedaluwarsa direkonsiliasi), `eval_stage`, `renew_run_lease` & stale-owner rejection; `claim_due_null_retry_sessions` (`FOR UPDATE SKIP LOCKED`) + CAS attempt/due pada `upsert_finding` melindungi concurrent `NULL` & skor terukur (`IS NOT NULL`); atomic `finish_run` & enqueue `outbox_hermes_eval_provenance` saat seluruh reservasi terminal dengan snapshot eksklusif proposal `submitted`.
  - [x] `triage-engine/src/automation/service.rs`, `triage-engine/src/memory/{service.rs,repo_postgres.rs}`, & `bin/triage-automation.rs`: perluas `exec_consistency_sync` untuk inspeksi Hermes (stuck `eval_runs`, stuck `skill_proposals`, serta verifikasi **aktual** entity `EvalRun` & episode `eval_run:<run_id>` di tabel temporal bahkan saat `provenance_synced_at` terisi — termasuk **repair existing episode dengan missing edges** dan **run hanya evaluator errors tanpa segmen/proposal** yang tetap meng-upsert entity `EvalRun` walau `edges` kosong) + consumer `outbox_hermes_eval_provenance`.
  - [x] `hermes-eval/src/proposal/{mod.rs,git_local.rs,git_http.rs}`: rekam bukti kreasi Git durabel di PG + `<wt>/.hermes-reservation.json`, ganti `git branch -D` dengan atomic ownership-fenced `git update-ref -d refs/heads/<branch> <base_commit_sha>`, verifikasi parent/paths/hashes/trailers sebelum adopsi, pertahankan branch asing pada exact base & tip berubah, `git worktree prune`; `HttpGitPrSink::submit_proposal` (`git_http.rs:111-126`) **wajib mengirim kedua marker body `Hermes-Proposal-Id` & `Hermes-Artifact-Sha256` pada `POST /pulls`** (diverifikasi pada captured request) bersama header `Idempotency-Key`; `HttpGitPrSink::inspect_existing` menerima hanya PR `open`, menolak `closed` (`EXTERNAL_PR_ALREADY_CLOSED`), retry reconciling tanpa re-POST pada lookup transient error (`408`/`429`/`5xx`/timeout/network), **fail cepat pada lookup 4xx selain `408`/`429`** (selaras `S:224`), terminal `UNMATCHED_422_NO_PR`, HTTP 400/401/403/404 non-retryable.
  - [x] `hermes-eval/src/{pipeline.rs,sampler.rs,bin/hermes-eval-daemon.rs}`: bind `eval_runs.durable_job_id`, catat `eval_run_errors` & `eval_stage`, renew run lease, outbox worker `hermes_proposal_submit`, fenced stale reservation/run reconciler termasuk **outcome sink Git legacy `0016` yang digate di `F3.4`** (wajib bukti kepemilikan independen + single parent + exact `{target_path}` tanpa file lain; match ambigu/unverifiable → `LEGACY_UNVERIFIABLE_NEEDS_REVIEW` + ref dipertahankan utuh), selective re-eval jadwal `1..4` (`5m`/`15m`/`45m`) dengan claim/CAS concurrent-safe independen dari sampling window & batas sebelum/pada deadline per `D8`, dead-letter escalation.
- [ ] **REFACTOR & Re-Verify (`F3.4`):** Rapikan kode & jalankan ulang seluruh tes `F3.4`.
- [x] **Stage F3.4 Review, Debugging & Evidence Gate:** Review diff, audit adversarial, pastikan 0 error, dan catat bukti output dari `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, dan `cargo test --workspace -- --test-threads=1` (dengan `TRIAGE_TEST_DATABASE_URL` aktif, 8/8 tes `F3.4` dieksekusi).

---

## Stage F3.5 — Full Workspace Verification, Review & Close-Out

**Batas bukti** — Hasil per tahap mencakup 10 + 5 + 5 + 8 = 28 tes `pg_`. Bukti gabungan untuk pemeriksaan variabel lingkungan dan eksekusi tes trace tanpa skip belum tersedia. Hasil Verifier di bawah mencakup pemeriksaan lokal dan VM. Audit B menyetujui tiap tahap. Laporan dispatch memakai nama [PHASE-3B-AUTONOMOUS-RELIABILITY-REPORT.md](../docs/audit/PHASE-3B-AUTONOMOUS-RELIABILITY-REPORT.md). Butir dengan nama laporan lama tetap terbuka. Tes opsional `triage_live_test.rs` belum dijalankan dan masih memuat asersi lama `points_upserted >= 1`.

- [ ] Jalankan baseline startup check: `powershell -ExecutionPolicy Bypass -File .\init.ps1` (atau `./init.sh`).
- [ ] Verifikasi `TRIAGE_TEST_DATABASE_URL` aktif non-kosong pada isolated PostgreSQL (fail hard bila unset/kosong agar tidak early-return seperti `crates/hermes-eval/tests/pipeline_e2e_test.rs:273-279`), catat bukti eksekusi nyata 28/28 tes `pg_` + `postgres_trace_source_filters_active_sessions_and_detects_refusals` (`0` skipped), dan verifikasi `_sqlx_migrations` max version = `17` (`0017_autonomous_reliability.sql`).
- [ ] Jalankan seluruh blocking gates & focused guards (`CONSTRAINTS.md:25-34`) pada `lightvela-vm`:
  - [x] `cargo fmt --all -- --check` (0 diff)
  - [x] `cargo clippy --workspace --all-targets -- -D warnings` (0 warnings)
  - [x] `cargo test --workspace -- --test-threads=1` (100% pass, 0 failed, 0 ignored)
  - [x] `cargo test -p sop-core secret_scrubber` (PASS)
  - [x] `cargo test -p triage-engine input_scrub` (PASS)
  - [x] `cargo test -p triage-engine asset_review_gate` (PASS)
  - [x] `cargo test --workspace zero_db_policy -- --test-threads=1` (`3/3` pass)
  - [x] `cargo test -p triage-engine jev_redaction` (PASS)
  - [x] `cargo llvm-cov --workspace --fail-under-lines 80 -- --test-threads=1` (`>= 80%` lines)
  - [x] `gitleaks detect --source . --redact --no-banner` (0 leaks)
  - [x] `100x verify status` (`2/2` holds)
- [ ] Fresh-context `code-reviewer` review + tutup seluruh temuan CRITICAL/HIGH hingga verdict **`APPROVED`** (selaras dengan Exit Gate `plan-F3-autonomous-reliability.md`).
- [ ] Tulis `docs/audit/AUTONOMOUS-AGENT-RELIABILITY.md` dengan bukti output aktual.
- [x] Perbarui `progress.md`, `feature_list.json`, dan `session-handoff.md`.
