# Implementation Plan — Phase 1B (`F1B-hermes-postgres-reliability`)

## Step 1 — Deterministic Citation Selection (`crates/hermes-eval/src/source/postgres.rs`)
- Ganti subquery `LIMIT 8` sebelum `DISTINCT` menjadi subquery `GROUP BY` (deduplicate sebelum pembatasan) dengan `MAX(mc.turn_index)` & `MAX(mc.created_at)`.
- Urutkan deterministik berdasarkan `latest_turn DESC, latest_created_at DESC, doc_id ASC, doc_version DESC, source_filename ASC, section_heading ASC, sha_prefix ASC` sebelum `LIMIT 8`, lalu `string_agg(ref_line, E'\n' ORDER BY ...)`.
- Sertakan `sha256=<12-char>` pada `ref_line` bila `content_sha256` non-kosong.

## Step 2 — Concurrent Accounting & No-Op Memory Guard (`crates/hermes-eval/src/pipeline.rs`)
- Pindahkan inkremen `run.evaluated_count` / `run.unmeasured_count` ke dalam cabang `if self.repo.insert_finding(record.clone()).await?` agar concurrent conflict (`Ok(false)`) tidak menggelembungkan counter.
- Guard `temporal_memory.record_eval_provenance(...)` agar hanya dipanggil ketika `!findings.is_empty() || !recorded_proposals.is_empty() || run.unmeasured_count > 0` (mencegah duplicate memory records pada identical re-run).

## Step 3 — Full-Cycle PostgreSQL Integration & Citation Contract Tests (`crates/hermes-eval/tests/pipeline_e2e_test.rs`)
- Tambah test `postgres_trace_source_citation_payload_contract_and_deterministic_selection`:
  - Gunakan actual `CitationHit` serialization untuk object `{status, hits, gap}`, legacy array, empty hits, null citations, multiple citations, multiple versions, repeated citations (mis. 10 duplikat di turn 0 + sitasi unik di turn 1 membuktikan deduplicate-before-limit & latest-turn priority!), missing optional metadata, dan cek repeatability (`fetch_candidates` 2x menghasilkan string `transcript_excerpt` byte-identical).
- Tambah test `postgres_hermes_full_cycle_idempotency_and_concurrency`:
  - Jalankan actual `PostgresTraceSource`, `SqlxHermesRepository`, `TraceSampler`, `HermesPipeline`, `TemporalMemoryService` (`SqlxTemporalMemoryRepository`), deterministic synthetic judge, dan isolated `GitPrSink` terhadap isolated PostgreSQL + fresh migrations `0001`–`0016`.
  - Verifikasi ke-6 skenario: (1) First execution, (2) Identical execution (0 duplicate findings/proposals/memory records, 0 re-judge), (3) Incremental execution, (4) Evaluator version change (`v1` -> `v2`, historical preserved), (5) Judge failure (`unmeasured_count` & retry saat pulih), (6) Concurrent 2-worker execution (`tokio::join!`, 0 duplicate persisted findings, total `evaluated_count` akurat, 0 duplicate proposals).

## Step 4 — Independent Review, Full Verification & Deliverables
- Fresh-context `code-reviewer` atas seluruh diff Phase 1B; tutup semua temuan terkonfirmasi.
- Jalankan 5 Rust gates di `lightvela-vm` dengan isolated fresh PostgreSQL DB (`TRIAGE_TEST_DATABASE_URL` aktif) + local gates (`evals`, `100x`, `gitleaks`).
- Tulis `docs/audit/PHASE-1B-FINAL-ACCEPTANCE.md` dan perbarui `progress.md`, `feature_list.json`, `session-handoff.md`, `tasks/todo-F1B-hermes-postgres-reliability.md`.

## Step 5 — Targeted Correction (`P1B-C01` & `P1B-C02`, Owner Conditional Approval)
1. **TDD RED:** Tambahkan 10-scenario deterministic regression test matrix (`postgres_hermes_concurrent_partitions_and_proposal_side_effects`) dengan `tokio::sync::Barrier` (tanpa `sleep`), memaksa partisi `3+0`, `2+1`, `1+2`, `0+3`, identical re-run, same-branch conflict dengan sink yang mempertahankan `branch_name` asli, sink failure & recovery, incremental, dan evaluator version change, dengan accounting terpisah (`judge_calls`, `findings_inserted`, `proposal_attempts`, `successful_sink_submissions`, `persisted_proposals`, `temporal_memory_episodes`). Buktikan RED pada partisi `2+1` / `1+2` & sink conflict.
2. **TDD GREEN (`hermes.rs` + `pipeline.rs`):**
   - Tambah `list_findings_for_sessions`, `has_proposal_branch`, `update_proposal_pr_url`, `delete_pending_proposal` di `HermesRepository` (`SqlxHermesRepository` + `InMemoryHermesRepository`) tanpa migration baru.
   - Perbarui `HermesPipeline::run_once`: DB-backed cluster aggregation + DB-First Reservation (`has_proposal_branch` → `create_proposal` → `submit_proposal` → `update_proposal_pr_url` / rollback `delete_pending_proposal` on sink error).
3. **Independent Review, Full Verification & Update Report:**
   - Fresh-context `code-reviewer`, tutup semua temuan, jalankan 5 Rust gates di `lightvela-vm` + local gates, perbarui `docs/audit/PHASE-1B-FINAL-ACCEPTANCE.md` dan state harness.

## Step 6 — Final Identity Correction (`P1B-C03` & `P1B-C05`) & Phase 3 Backlog (`P1B-C04`)
1. **TDD RED (`crates/hermes-eval/tests/pipeline_e2e_test.rs`):**
   - Tambah `postgres_hermes_synthesizer_evidence_identity_and_midnight_window` dengan `synthesizer: Some(...)` (controllable synthetic `SkillProposalSynthesizer`), actual `PostgresTraceSource`, `SqlxHermesRepository`, `HermesPipeline`, `SkillProposalEngine`, dan isolated `ExactBranchPrSink`, menguji Skenario A–I (identical wording, different wording, fallback vs synthesis, rolling window crossing UTC midnight, identical no-op `synthesizer_calls == 0`, incremental new evidence, different failure category, different segment, evaluator version change policy) dengan accounting 6 metrik (`judge_calls`, `synthesizer_calls`, `proposal_attempts`, `successful_sink_submissions`, `persisted_proposals`, `temporal_memory_episodes`).
   - Perbaiki Scenario 7 (`P1B-C05`) menggunakan barrier pada titik yang dijamin dicapai (`BarrierTraceSource` / `BarrierHermesRepo` dengan `tokio::time::timeout` terbatas + pesan actionable, tanpa `sleep`) dan repeated execution test.
   - Jalankan di `lightvela-vm` untuk membuktikan RED pada Skenario B/C/D/E sebelum implementasi.
2. **TDD GREEN (`crates/hermes-eval/src/proposal/engine.rs` & `crates/hermes-eval/src/pipeline.rs`):**
   - Tambah `session_ids: Vec<Uuid>` (sorted unique) pada `ProposalCluster`, tambah `ProposalIdentity` + `SkillProposalEngine::derive_proposal_identity()`, gunakan `base_skill_date_compact` + `evidence_fingerprint[..12]` untuk `branch_name` (sambil mempertahankan `proposed_content_sha256` sebagai hash konten aktual), dan ekspor `ProposalIdentity`.
   - Di `HermesPipeline::run_once`: panggil `derive_proposal_identity()` + `repo.has_proposal_branch()` **sebelum** `build_proposal_with_synthesizer()` agar identical no-op runs tidak membuang LLM synthesis calls.
3. **Fresh-Context Independent Review, Full 5 Rust Gates & Final Acceptance:**
   - Fresh-context `code-reviewer`, tutup semua temuan, jalankan 5 Rust gates di `lightvela-vm` (`TRIAGE_TEST_DATABASE_URL` aktif, `llvm-cov >= 80%`) + local gates, perbarui `docs/audit/PHASE-1B-FINAL-ACCEPTANCE.md` (termasuk `P1B-C04` Phase 3 backlog) dan state harness, lalu STOP untuk final review OpenAI Codex.
