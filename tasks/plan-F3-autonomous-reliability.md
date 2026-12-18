# Implementation Plan — Phase 3: Autonomous Agent Reliability (`plan-F3-autonomous-reliability.md`)

- **Spec Acuan:** [spec/SPEC-F3-autonomous-reliability.md](../spec/SPEC-F3-autonomous-reliability.md)
- **Audit Acuan:** [docs/audit/PHASE-3A-AUTONOMOUS-RELIABILITY-AUDIT.md](../docs/audit/PHASE-3A-AUTONOMOUS-RELIABILITY-AUDIT.md)
- **Feature ID:** `F3-autonomous-reliability`
- **Baseline Commit:** `5030023`
- **Status:** `proposed` (Revisi final pasca Audit A; menunggu approval Owner pada Spec + Plan + Todo sebelum memulai TDD `F3.1`)

---

## 1. Peta Tahapan, Kepemilikan Stage & Urutan Ketergantungan

Eksekusi wajib berurutan ketat (`F3.1` → `F3.2` → `F3.3` → `F3.4` → `F3.5`) sesuai `AGENTS.md` (*Strict Step & Phase Discipline*):

```text
F3.1 (Schema 0017 + Durable Jobs Core + All Callers + Workflow Durability [P1-08, A4, D1, D2, D5])
  └─▶ F3.2 (Kanban Auto-Triage Lease, Fenced Writes, Sweeper, Dedupe & Metrics [P1-09, A5, D3])
        └─▶ F3.3 (PG-First Transactional Outbox & SOP/Feedback Consistency Sync [P1-10, A6, AC-F3-06a, D4])
              └─▶ F3.4 (Hermes 8-Scenario Crash-Recovery, Provenance Outbox & Hermes Sync [P1B-C04, AC-F3-06b, D6–D8])
                    └─▶ F3.5 (Full Workspace Gates, Coverage >= 80%, Fresh-Context Review & Report)
```

### 1.1 Tabel Kepemilikan Stage (Queue Kinds, Consistency Checks & Acceptance Criteria)

| Stage | Acceptance Criteria | Owned `durable_jobs.job_kind` | Owned `exec_consistency_sync` Scope | Owned `pg_` Tests |
| :---: | :--- | :--- | :--- | :---: |
| **`F3.1`** | `AC-F3-01`, `AC-F3-02`, `AC-F3-03` | `workflow_run` (modes `trigger` & `resume`) + `0017` CHECK extension | — | `10` |
| **`F3.2`** | `AC-F3-04`, `AC-F3-05` | *(Kanban lease table & sweeper tick)* | — | `5` |
| **`F3.3`** | `AC-F3-06a`, `AC-F3-07` | `outbox_sop_revision_sync`, `outbox_sop_archive_sync`, `outbox_feedback_invalidate`, `outbox_feedback_kanban_escalate` | Full paginated PG ↔ Qdrant (dual-active + canonical sorted `(chunk_id, recomputed_digest)` pairs + archived + legacy hash/payload handling) ↔ actual Temporal per-doc edges ↔ Feedback `unhelpful` (actual incident invalidation + Kanban card) | `5` |
| **`F3.4`** | `AC-F3-06b`, `AC-F3-08` | `hermes_proposal_submit`, `outbox_hermes_eval_provenance` | Hermes inspection extension (`eval_runs` stuck/expired + actual `eval_run:<id>` temporal provenance even when timestamp is set + `skill_proposals` stuck reservations) | `8` |
| **`F3.5`** | Full workspace close-out | — | All checks end-to-end | All `28` + workspace |

### 1.2 Peta 7 Skenario `P1-08` (`CODEX-INDEPENDENT-VALIDATION.md:212`) → Test ID (`F3.1`)

| # | Skenario `P1-08` | Test ID (`pg_`) |
| :-: | :--- | :--- |
| 1 | Crash pasca node sukses (`create_kanban_card`) | `pg_workflow_crash_after_card_node_no_duplicate_card` |
| 2 | Worker restart mid-run (termasuk heartbeat, **lease loss sesudah renewal**, write-fence `FOR NO KEY UPDATE` + fresh post-lock expiry check pada `update_run`/`upsert_node_run`, & uji pause antara validasi dan mutasi) | `pg_workflow_worker_restart_and_lease_fence_single_effect` |
| 3 | Webhook sukses di receiver tetapi respons hilang / 408 / timeout (plus 4xx non-retryable) | `pg_workflow_webhook_lost_response_and_4xx_no_retry` |
| 4 | Edit graf workflow di antara retry | `pg_workflow_retry_reuses_run_and_snapshot_no_drift` |
| 5 | 2 worker paralel berlomba klaim/eksekusi | `pg_workflow_two_parallel_workers_single_execution` |
| 6 | Approval diterima ulang (presedensi replay pada kedua API: exact replay `g1` → `200 OK` state existing meski di `g2`, mismatched/unkeyed replay `g1` → `409`; approve, reject + 0 enqueue, rollback + 0 enqueue, omitted server-derived key, Kanban stale move guard pada kartu `done`, **`approve → transient failure → same continuation succeeds`**, **`superseded g1 stays inert`** pasca `g2` tercapai/disetujui, crash pasca approval, concurrent Direct + Kanban) | `pg_workflow_approval_replay_idempotent_and_crash_resumable` |
| 7 | DB/model sementara down (`ModelUnavailable`/`DependencyUnavailable`) + retry node `Failed` | `pg_workflow_transient_dependency_and_failed_node_retry` |

---

## 2. Rincian Stage, Entry/Exit Gates & Perintah Verifikasi

Setiap stage implementasi (`F3.1`–`F3.4`) **wajib** mengikuti alur TDD ketat: **RED (tulis tes gagal & tangkap output gagal) → GREEN (implementasi minimal) → REFACTOR & Re-Verify → Stage Review, Adversarial Audit, Debugging & Evidence Gate** sebelum lanjut ke stage berikutnya (`AGENTS.md:70–74`).

### Stage `F3.1` — Durability Core, All Workspace Callers & Visual Workflow Execution (`P1-08` + `A4`)
- **Entry Gate:** Spec, Plan, dan Todo `F3` disetujui Owner; baseline `5030023` diverifikasi via `powershell -ExecutionPolicy Bypass -File .\init.ps1` (atau `./init.sh`).
- **File Target (termasuk seluruh workspace caller, Kanban approval replay guard, & existing tests):**
  - `crates/triage-engine/migrations/0017_autonomous_reliability.sql` *(DDL aditif + preflight non-destruktif duplikat `workflow_runs.durable_job_id` & duplikat marker historis `SopGap` feedback [1 canonical link, duplikat dipertahankan `NULL`] + `workflow_runs.{active_continuation_id,active_continuation_gate_id}` + `workflow_approval_decisions` [PK non-null + `UNIQUE (run_id, node_id)`] + `automation_sync_cursors` + `eval_run_errors` + `eval_run_finding_attempts` [bukti attempt per-run immutable + seed dari `eval_findings`] + `eval_runs.{lease_attempt,eval_stage,proposals_reserved,error_code}` + `eval_findings.{retry_lease_owner,retry_lease_until}` + `skill_proposals.submission_state` backfilled lalu `DEFAULT 'reserved' NOT NULL` & kolom bukti kreasi Git durabel + backfill legacy proposals/runs/findings [gate state migrasi di `F3.1`; outcome sink Git legacy di `F3.4`] + grants `triage_app`)* Hentikan semua produsen termasuk API/approval, automation dan setiap penulis `durable_jobs`, tunggu transaksi selesai sebelum karantina, pastikan hitungan baris inkompatibel nol di semua status, lalu uji startup `5030023` dengan `TRIAGE_SKIP_MIGRATIONS=true` pada skema `0017`.
  - `crates/triage-engine/src/jobs/{mod.rs,repo_postgres.rs,repo_memory.rs}` (`is_retryable_error_code`, `fail(..., retryable)`, strict `lease_expires_at > $now` fence pada `complete`/`fail`/`renew_lease`, `enqueue_in_tx`, `dead_letter_escalated_at` durable redrive) Untuk `complete`, `fail`, dan `renew_lease`, kunci baris `FOR NO KEY UPDATE` lebih dahulu, lalu gunakan `clock_timestamp()` PostgreSQL setelah lock, tanpa waktu dari caller. Uji ketiga operasi yang terblokir sampai kedaluwarsa. Untuk write workflow, periksa lagi setelah mutasi sebelum commit dan rollback bila lease kedaluwarsa saat jeda.
  - `crates/triage-engine/src/workflows/{mod.rs,service.rs,repo_postgres.rs,repo_memory.rs,executor.rs}` & `crates/triage-engine/src/api/handlers/workflows.rs` (`POST /api/v1/admin/workflow-runs/{run_id}/resume` mewajibkan `expected_node_id` & menurunkan `approval_idempotency_key` non-null server-side saat absen per `D1`; presedensi replay identik pada kedua API: cek `workflow_approval_decisions` dulu — exact replay → `200 OK` state existing meski di `g2`, mismatched/unkeyed replay → `409`; atomic approval TX + `workflow_approval_decisions` + `active_continuation_id`/`active_continuation_gate_id` + resume payload `{mode: "resume", run_id, workflow_id, gate_node_id, continuation_id, approval_idempotency_key}` + 0 enqueue pada `Reject`/rollback + `Reject` menandai sisa node `skipped` per `D2`; pertahankan `status = 'running'` & binding continuation saat retryable node failure hingga attempt exhaustion [`executor.rs:543-559, 685-699`, `triage-automation.rs:340-354`]; write-fencing `FOR NO KEY UPDATE` pada `durable_jobs` + recheck expiry dengan waktu segar pasca-lock + continuation check pada `update_run` & `upsert_node_run` [`workflows/repo_postgres.rs:502-508, 615-625`]; 1 `durable_job_id` = 1 `workflow_run` immutable `graph_snapshot`, retry node `Failed`, preserve `WaitingApproval`, `Idempotency-Key: ncx-wf:<run_id>:<node_id>`, HTTP 4xx → `InvalidArgument` non-retryable vs 408/429/5xx → `DependencyUnavailable`) Setelah ada keputusan di `workflow_approval_decisions` untuk run tersebut, trigger lama wajib diakui tanpa eksekusi node, efek samping, atau perubahan state, termasuk setelah binding hilang di `g2` atau status terminal. Periksa saat dispatch dan pada setiap transaksi write dengan `expected_continuation_id = None` dan `NOT EXISTS` keputusan untuk run itu. Uji reclaim setelah approval sebelum ack trigger, hanya continuation boleh berjalan.
  - `crates/triage-engine/src/kanban/service.rs` (lines `301-408`: guard `card_kind == Approval && workflow_run_id.is_some()` **sebelum** jalur generic `move_column` `381-408` agar exact replay mengembalikan `200 OK` kartu existing [0 mutasi/audit/enqueue] meski di `g2`, dan mismatched stale move pada kartu `done`/`blocked_failed` ditolak `409` tanpa masuk jalur move biasa)
  - `crates/triage-engine/src/bin/triage-automation.rs` (lines `340-354, 384-393, 414, 461`: cek return `bool` `job_repo.complete()`, pakai `is_retryable_error_code`, durable redrive eskalasi `LEASE_EXPIRED` & dead-letter, jalankan mode `resume` dengan `continuation_id` & `WorkflowWriteFence`, pertahankan binding continuation pada retryable failure sampai exhaustion)
  - **Workspace callers & existing tests yang wajib diperbarui dalam `F3.1` agar workspace hijau sebelum maju:**
    - `web/src/lib/api/client.ts` (lines `596-607`: kirim `expected_node_id` wajib & `approval_idempotency_key` opsional ke `POST /api/v1/admin/workflow-runs/{run_id}/resume`)
    - `web/src/lib/api/client.test.ts` (lines `386-389`: perbarui pemanggilan `api.resumeWorkflowRun` argumen ke-3 menjadi `expected_node_id`, teruskan `review_note`/opsional `approval_idempotency_key`, dan assert `expected_node_id` serta `review_note` pada body request)
    - `web/src/features/admin/WorkflowsPage.tsx` (lines `407-416`: teruskan `paused_node_id` aktif sebagai `expected_node_id`)
    - `crates/triage-engine/tests/workflows_kanban_api_test.rs` (lines `443-494`: eksekusi/drain continuation job yang di-enqueue sebelum assert penyelesaian node hilir `n_card` & `run.status == Completed` sesuai `S:130`; lines `520-537, 801-828`: sertakan `expected_node_id` + uji 400 saat `expected_node_id` hilang)
    - `crates/hermes-eval/src/bin/hermes-eval-daemon.rs` (lines `213-222`: update panggilan `job_repo.fail(...)` dengan `is_retryable_error_code(err.code)`)
    - `crates/triage-engine/tests/jobs_api_test.rs` (lines `157-164, 210, 300, 554`: update panggilan `fail(...)`)
    - `crates/triage-engine/tests/postgres_live_test.rs` (lines `1590, 1743`: update panggilan `fail(...)`)
- **Named `pg_` Tests (`10`):**
  - `pg_migration_0016_to_0017_populated_upgrade_and_rollback_compat`
  - `pg_workflow_retry_reuses_run_and_snapshot_no_drift`
  - `pg_workflow_crash_after_card_node_no_duplicate_card`
  - `pg_workflow_transient_dependency_and_failed_node_retry`
  - `pg_workflow_worker_restart_and_lease_fence_single_effect`
  - `pg_workflow_webhook_lost_response_and_4xx_no_retry`
  - `pg_durable_job_permanent_error_immediate_dead_letter`
  - `pg_durable_job_lease_expired_escalates_dead_letter`
  - `pg_workflow_two_parallel_workers_single_execution`
  - `pg_workflow_approval_replay_idempotent_and_crash_resumable`
- **Exit Gate & Verifikasi (`F3.1`):**
  - `cargo fmt --all -- --check` (0 diff)
  - `cargo clippy --workspace --all-targets -- -D warnings` (0 warnings)
  - `cargo test --workspace -- --test-threads=1` dengan `TRIAGE_TEST_DATABASE_URL` aktif (100% PASS, 0 failed, 0 ignored, 10/10 tes `F3.1` terverifikasi berjalan pada isolated PG migrasi `0017`)
  - Verifikasi caller web (`npm --prefix web run typecheck` & `npm --prefix web run test`) untuk update `client.ts` / `client.test.ts` / `WorkflowsPage.tsx`
  - Stage diff review, adversarial audit, debugging & bukti output tercatat sebelum maju ke `F3.2`.

### Stage `F3.2` — Kanban Autonomous Recovery (`P1-09` + `A5` + `D3`)
- **Entry Gate:** Stage `F3.1` 100% hijau & lolos stage review gate.
- **File Target:**
  - `crates/triage-engine/src/kanban/{mod.rs,repo_postgres.rs,repo_memory.rs,service.rs,investigate.rs}`
  - `crates/triage-engine/src/bin/triage-automation.rs` (sweeper stale lease & log metrik `oldest_unfinished_auto_triage_card_age_secs`)
- **Perubahan Kunci:**
  - **Initial claim (`backlog -> in_progress`, HANYA di sini `auto_triage_lease_owner IS NULL`):** kecualikan kartu ter-assign/terarsip (`archived_at IS NULL AND assignee_user_id IS NULL AND auto_triage_lease_owner IS NULL`); tetapkan `owner`/`until`/`attempt_id`/`cycle_id`/`attempts` + `audit.append_in_tx` dalam 1 transaksi PG (rollback klaim+audit mengembalikan kartu ke `backlog` tanpa menaikkan `attempts`).
  - **Active-worker writes (lease aktif `> $now`):** seluruh mutasi agen aktif (`update_card`, `add_comment`, `move_card`, `release_lease`, eskalasi error permanen oleh pemilik aktif) di-fence pada `(card_id, auto_triage_lease_owner, auto_triage_attempt_id, auto_triage_lease_until > $now, column_status = 'in_progress', archived_at IS NULL, assignee_user_id IS NULL)`; pekerja usang ditolak (`ReviewConflict`) dan **tidak pernah mengekskalasi**.
  - **Expired-lease sweeper recovery & escalation (transaksi PG atomik terpisah):** bandingkan **prior non-null owner, prior attempt_id, `auto_triage_lease_until <= $now`, `column_status = 'in_progress'`, `archived_at IS NULL`, `assignee_user_id IS NULL`** secara atomik (`FOR UPDATE SKIP LOCKED`), lalu rotasi attempt (`attempts < MAX`) atau eskalasi sekali ke `blocked_failed` (`attempts >= MAX`) dalam transaksi yang sama.
  - Human `move_card` / `update_card` (`actor_user_id: Some(_)`) membersihkan kolom lease agen.
  - Idempotent description marker `<!-- auto_triage_cycle:<cycle_id> -->` + `kanban_card_comments.dedupe_key` memakai predikat konflik partial-index yang cocok: `ON CONFLICT (card_id, dedupe_key) WHERE dedupe_key IS NOT NULL DO NOTHING` + commit akhir atomik ter-fence + metrik `oldest_unfinished_auto_triage_card_age_secs(now) -> Option<i64>` (`None` bila kosong).
- **Named `pg_` Tests (`5`):**
  - `pg_kanban_auto_triage_crash_recovery_after_claim_desc_comment`
  - `pg_kanban_auto_triage_audit_failure_recovers_after_lease_expiry`
  - `pg_kanban_auto_triage_escalates_blocked_failed_after_max_attempts`
  - `pg_kanban_sweeper_never_touches_human_in_progress_card`
  - `pg_kanban_oldest_auto_card_age_metric`
- **Exit Gate & Verifikasi (`F3.2`):**
  - `cargo fmt --all -- --check` (0 diff)
  - `cargo clippy --workspace --all-targets -- -D warnings` (0 warnings)
  - `cargo test --workspace -- --test-threads=1` dengan `TRIAGE_TEST_DATABASE_URL` aktif (100% PASS, 0 failed, 0 ignored, 5/5 tes `F3.2` terverifikasi berjalan)
  - Stage diff review, adversarial audit, debugging & bukti output tercatat sebelum maju ke `F3.3`.

### Stage `F3.3` — Knowledge Consistency & Transactional Outbox (`P1-10` + `A6` + `AC-F3-06a` + `D4`)
- **Entry Gate:** Stage `F3.2` 100% hijau & lolos stage review gate.
- **File Target:**
  - `crates/sop-memory-rag/src/transport.rs` (lines `53-79, 938-965`: tambah `ChunkPayload.revision_seq` + decoding backward-compatible untuk payload Qdrant legacy pre-`0017` yang belum memiliki field `revision_seq`) & `crates/sop-memory-rag/src/store.rs` (`inspect_document_versions(doc_id)` mengembalikan seluruh versi aktif, chunk count, `canonical_chunks_sha256` dari pasangan terurut kanonis `(chunk_id, recomputed_scrubbed_content_sha256)`, `stored_vs_recomputed_mismatch_count`, dan `max_revision_seq`)
  - `crates/triage-engine/src/db/repositories/{documents.rs,assets.rs,feedback.rs}` (`revision_seq` monotonik, `content_sha256`, `sop_revision_outbox_payloads`, mutasi dalam transaksi PG bersama `audit.append_in_tx` & `enqueue_in_tx`)
  - `crates/triage-engine/src/api/handlers/{admin.rs,feedback.rs}` (PG-first jalur tunggal — hapus/larang jalur legacy vector-first; atomic TX B `promote_version` + `assets` + scrubbed payload + audit + `outbox_sop_revision_sync`; atomic `archive` + audit + `outbox_sop_archive_sync`; kontrak deferred response counters eksplisit pada `admin.rs:236-246, 392-396`; atomic `feedback(Unhelpful)` + audit + `outbox_feedback_invalidate` + `outbox_feedback_kanban_escalate`; ganti dedupe 100-card dengan `linked_feedback_id` unique constraint)
  - `crates/triage-engine/src/memory/{mod.rs,service.rs,repo_postgres.rs}` (query verifikasi aktual `temporal_entities`/`temporal_edges` untuk `sop:{doc_id}:v{ver}` aktif/terarsip & invalidasi insiden `session:{session_id}` pada feedback `unhelpful`; jalur repair memulihkan entity & edge yang hilang bahkan ketika baris `temporal_episodes` identik masih ada, menembus early-return `memory/repo_postgres.rs:108-130`)
  - `crates/triage-engine/src/automation/service.rs` & `crates/triage-engine/src/bin/triage-automation.rs` (worker capability guard: hanya worker ber-embedder penuh `has_full_retrieval_env == true` mengklaim `outbox_sop_revision_sync`; consumer outbox ter-serialisasi per `doc_id` via PG advisory lock + post-write PG re-check repair; `exec_consistency_sync` dengan `ConsistencySyncConfig` cursor pagination tersimpan di `automation_sync_cursors` & **uji cursor restart mid-pass**, `include_archived: true`, deteksi dual-active `v1+v2` + canonical sorted pairs hash parity [menangkap chunk swap] + legacy hash backfill vs legacy payload hilang + cek aktual temporal & feedback Kanban + auto-enqueue repair + **budget terpisah `N_dirty`, `N_repair`, `N_clean`** [`N_total = 4 + 3 + 3 = 10` untuk fixture `250` doc; cap produksi `200`] + **definisi cap-exceeded outcome** + entire clean rescan `drift_count == 0, unrepairable_drift_count == 0, pending_repairs == 0, truncated == false`)
- **Named `pg_` Tests (`5`):**
  - `pg_outbox_atomic_with_sop_and_feedback_mutations`
  - `pg_feedback_kanban_dedupe_beyond_100_cards`
  - `pg_sop_lifecycle_v1_v2_archive_transient_failure_recovery`
  - `pg_outbox_ignores_stale_v1_event_after_v2_or_archive`
  - `pg_consistency_sync_scans_over_200_with_dual_active_and_hash_parity`
- **Exit Gate & Verifikasi (`F3.3`):**
  - `cargo fmt --all -- --check` (0 diff)
  - `cargo clippy --workspace --all-targets -- -D warnings` (0 warnings)
  - `cargo test --workspace -- --test-threads=1` dengan `TRIAGE_TEST_DATABASE_URL` aktif (100% PASS, 0 failed, 0 ignored, 5/5 tes `F3.3` terverifikasi berjalan)
  - Stage diff review, adversarial audit, debugging & bukti output tercatat sebelum maju ke `F3.4`.

### Stage `F3.4` — Hermes 8-Scenario Crash-Recovery, Provenance Outbox & Hermes Sync (`P1B-C04` + `AC-F3-06b` + `D6`–`D8`)
- **Entry Gate:** Stage `F3.3` 100% hijau & lolos stage review gate.
- **File Target:**
  - `crates/triage-engine/src/api/handlers/hermes.rs` (lines `187-191, 235-245`) & `crates/triage-engine/src/db/repositories/hermes.rs` (lines `1171-1196, 1235-1270`: tegakkan gate `submission_state == 'submitted'` pada `record_benchmark` dan jalur `ProposalDecision::Approved` di `review_proposal`; tx-aware `create_proposal` + `skill_proposal_artifacts` + `enqueue_in_tx(hermes_proposal_submit)` dengan default `'reserved'`; fenced `submission_state`/`lease_owner`/`commit_sha`/`reservation_lease_until` & bukti kreasi Git durabel; pisahkan `proposals_reserved` vs `proposals_created`; `eval_run_errors`, **`eval_run_finding_attempts` immutable** ditulis atomik pada setiap `upsert_finding` agar rekonsiliasi Run A kedaluwarsa tidak terpolusi/kehilangan attempt saat Run B mengukur baris `NULL` milik A, `eval_stage`, `renew_run_lease` & stale-owner rejection pada `eval_runs`; `claim_due_null_retry_sessions` [`FOR UPDATE SKIP LOCKED`] + CAS attempt/due pada `upsert_finding`; atomic `finish_run` & enqueue `outbox_hermes_eval_provenance` hanya saat seluruh reservasi terminal dengan snapshot eksklusif proposal `submitted`)
  - `crates/triage-engine/src/automation/service.rs`, `crates/triage-engine/src/memory/{service.rs,repo_postgres.rs}`, & `crates/triage-engine/src/bin/triage-automation.rs` (perluasan `exec_consistency_sync` untuk inspeksi Hermes: stuck `eval_runs`, stuck `skill_proposals`, serta verifikasi **aktual** entity `EvalRun` & episode `eval_run:<run_id>` di tabel temporal bahkan saat `provenance_synced_at` terisi — termasuk **repair existing episode dengan missing edges** dan kasus run **hanya evaluator errors tanpa segmen/proposal** dengan upsert `EvalRun` entity walau `edges` kosong; consumer `outbox_hermes_eval_provenance`)
  - `crates/hermes-eval/src/proposal/{mod.rs,git_local.rs,git_http.rs}` (rekam bukti kreasi Git durabel di PG + `<wt>/.hermes-reservation.json`, ganti `git branch -D` dengan atomic `git update-ref -d refs/heads/<branch> <base_commit_sha>`, verifikasi parent/paths/hashes/trailers sebelum adopsi, pertahankan branch asing pada exact base & tip berubah, `git worktree prune`; `HttpGitPrSink::submit_proposal` [`git_http.rs:111-126`] **wajib mengirim kedua marker body `Hermes-Proposal-Id` & `Hermes-Artifact-Sha256` pada `POST /pulls`** [diverifikasi pada captured request] bersama header `Idempotency-Key`; `HttpGitPrSink::inspect_existing` menerima hanya PR `open`, menolak `closed` sebagai `EXTERNAL_PR_ALREADY_CLOSED`, retry reconciling tanpa re-POST pada lookup transient error [`408`/`429`/`5xx`/timeout/network], **fail cepat pada lookup 4xx selain `408`/`429`** [selaras `S:224`], terminal `UNMATCHED_422_NO_PR`, HTTP 400/401/403/404 non-retryable)
  - `crates/hermes-eval/src/{pipeline.rs,sampler.rs,bin/hermes-eval-daemon.rs}` (bind `eval_runs.durable_job_id`, catat `eval_run_errors` & `eval_stage`, renew run lease, outbox worker `hermes_proposal_submit`, fenced stale reservation/run reconciler termasuk **outcome sink Git legacy `0016` yang digate di `F3.4`** [wajib bukti kepemilikan independen + single parent + exact `{target_path}` tanpa file lain; match ambigu/unverifiable → `LEGACY_UNVERIFIABLE_NEEDS_REVIEW` + ref dipertahankan utuh], selective re-eval jadwal `1..4` [`5m`/`15m`/`45m`] dengan claim/CAS concurrent-safe independen dari sampling window & uji urutan Run B mengukur baris `NULL` Run A sebelum A direkonsiliasi, dead-letter escalation)
- **Named `pg_` Tests (`8`):**
  - `pg_hermes_c04_1_crash_after_reservation_before_git`
  - `pg_hermes_c04_2_crash_after_git_before_ack`
  - `pg_hermes_c04_3_local_branch_commit_failure_cleanup`
  - `pg_hermes_c04_4_rollback_failure_db_down_reconciles`
  - `pg_hermes_c04_5_ambiguous_http_timeout_adopts_pr`
  - `pg_hermes_c04_6_stale_reservation_ttl_reconciliation`
  - `pg_hermes_c04_7_durable_outbox_retry_and_provenance`
  - `pg_hermes_c04_8_measured_null_verdict_selective_retry`
- **Exit Gate & Verifikasi (`F3.4`):**
  - `cargo fmt --all -- --check` (0 diff)
  - `cargo clippy --workspace --all-targets -- -D warnings` (0 warnings)
  - `cargo test --workspace -- --test-threads=1` dengan `TRIAGE_TEST_DATABASE_URL` aktif (100% PASS, 0 failed, 0 ignored, 8/8 tes `F3.4` terverifikasi berjalan)
  - Stage diff review, adversarial audit, debugging & bukti output tercatat sebelum maju ke `F3.5`.

### Stage `F3.5` — Full Workspace Verification, Adversarial Review & Close-Out
- **Entry Gate:** Stages `F3.1`–`F3.4` seluruhnya hijau & lolos stage review gate.
- **Aktivitas:**
  1. Verifikasi baseline startup: `powershell -ExecutionPolicy Bypass -File .\init.ps1` (atau `./init.sh`).
  2. Jalankan seluruh blocking gates & focused guards (`CONSTRAINTS.md:25–34`) pada `lightvela-vm` dengan `TRIAGE_TEST_DATABASE_URL` terverifikasi non-kosong (fail hard bila unset/kosong agar tes tidak early-return seperti `crates/hermes-eval/tests/pipeline_e2e_test.rs:273–279`; verifikasi `_sqlx_migrations` max version = `17` dan 28/28 tes `pg_` + `postgres_trace_source_filters_active_sessions_and_detects_refusals` benar-benar dieksekusi, `0` skipped):
     - `cargo fmt --all -- --check`
     - `cargo clippy --workspace --all-targets -- -D warnings`
     - `cargo test --workspace -- --test-threads=1`
     - `cargo test -p sop-core secret_scrubber`
     - `cargo test -p triage-engine input_scrub`
     - `cargo test -p triage-engine asset_review_gate`
     - `cargo test --workspace zero_db_policy -- --test-threads=1`
     - `cargo test -p triage-engine jev_redaction`
     - `cargo llvm-cov --workspace --fail-under-lines 80 -- --test-threads=1`
     - `gitleaks detect --source . --redact --no-banner`
     - `100x verify status`
  3. Delegasikan fresh-context `code-reviewer` & audit kepatuhan `CONSTRAINTS.md`/`ADR-002`; tutup seluruh temuan CRITICAL/HIGH hingga verdict **`APPROVED`**.
  4. Tulis laporan bukti `docs/audit/AUTONOMOUS-AGENT-RELIABILITY.md` dan perbarui `progress.md`, `feature_list.json`, `session-handoff.md`.
- **Exit Gate:** `init` PASS, 0 errors, 0 warnings, 28/28 tes `pg_` + live Hermes PG test dieksekusi nyata pada isolated PG migrasi `0017` (0 early-return/skip), seluruh 5 focused guards PASS (`zero_db_policy` `3/3 PASS`), coverage `>= 80%`, `gitleaks` 0 leaks, `100x verify status` `2/2` holds, fresh-context review verdict **`APPROVED`**.
