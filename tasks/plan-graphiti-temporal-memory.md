# Plan: `F7-graphiti-temporal-memory` (Phase 2c, v2)

- **Spec:** [spec/SPEC-graphiti-temporal-memory.md](../spec/SPEC-graphiti-temporal-memory.md) (v2)
- **Branch:** `feat/graphiti-temporal-memory`
- **Strategy:** 5 vertical-slice TDD tasks, strictly sequential, zero new forbidden dependencies, 100% offline-first PostgreSQL canonical store + optional pinned Graphiti HTTP sidecar.

---

## Task Breakdown

### Task 0 — Migration `0008_temporal_memory.sql`, Domain Models & `TemporalMemoryRepository` (`InMemory` + `Sqlx`)
- **Files:**
  - `crates/triage-engine/migrations/0008_temporal_memory.sql` (length `CHECK`s, bi-temporal `CHECK`s, `(segment, role_acl, valid_at DESC, edge_id DESC)` index matching 2-tuple `PageCursor`)
  - `crates/triage-engine/src/memory/mod.rs` (domain types, `TemporalMemoryRepository` trait — intentionally no delete method for append-only provenance)
  - `crates/triage-engine/src/memory/repo_memory.rs` (`InMemoryTemporalMemoryRepository`)
  - `crates/triage-engine/src/memory/repo_postgres.rs` (`SqlxTemporalMemoryRepository`: insert-episode-first `ON CONFLICT DO NOTHING` idempotency gate → full active-edge invalidation `WHERE doc_id = $1 AND invalid_at IS NULL AND expired_at IS NULL AND episode_id <> $new` → insert versioned `sop:{doc_id}:v{ver}` + `supersedes` edge; `ILIKE ... ESCAPE '\'` wildcard escaping for `S_ORDER`/`CX_*`; `valid_at <= as_of AND expired_at IS NULL` retained for `include_invalid = true`)
  - `crates/triage-engine/src/audit/mod.rs` (add `AuditEventKind::TemporalEpisodeRecorded`)
  - `crates/triage-engine/tests/postgres_live_test.rs` (live PG test: `v1 -> v2` + rollback `v2 -> v1`, idempotent replay does NOT wipe active edges, point-in-time `as_of` w/ `include_invalid`, `S_ORDER` literal escape, DB `CHECK`s, `admin_only` isolation)
- **Verify:** `cargo test -p triage-engine memory` + live `postgres_live_test`.

### Task 1 — `GraphitiSidecarClient` (Pinned Local HTTP) + `TemporalMemoryService` + `TriageConfig`
- **Files:**
  - `crates/triage-engine/src/memory/graphiti_http.rs` (`GraphitiSidecarConfig` redacting both `base_url` & `api_key` in `Debug`, `GraphitiSidecarClient::new` using `build_pinned_local_client` + `read_bounded_body(2 MiB)` + `scrub_secrets`, `sync_episode`, `health_check`)
  - `crates/triage-engine/src/memory/service.rs` (`TemporalMemoryService`: deterministic error-code extraction capped at 32, `record_sop_revision`, `record_sop_archive`, `record_eval_provenance`, centralized RBAC in `query_provenance(role, query)`, `health` w/ fail-open-to-Postgres fallback)
  - `crates/triage-engine/src/config.rs` (`GraphitiConfig` syntactic validation only in `validate()`, `timeout_ms` `1_000..=30_000`, redacted `Debug` for `graphiti_base_url` & `graphiti_api_key`)
  - `crates/triage-engine/src/lib.rs` (export `pub mod memory;`)
- **Verify:** unit tests (wiremock sidecar 200 & 500 fallback, public/IMDS SSRF rejection, secret scrubbing, redacted `Debug`, `v1 -> v2` superseding & archive).

### Task 2 — Wiring into SOP Ingest/Archive (`admin.rs`), Triage Prompt (`agent_loop.rs` & `sessions.rs`), & MCP Tool #6 (`temporal_provenance_query` incl. `run_mcp()`)
- **Files:**
  - `crates/triage-engine/src/api/state.rs`, `crates/triage-engine/src/api/mod.rs`, & `crates/triage-engine/src/mcp/mod.rs` (`run_mcp()` wired with `SqlxTemporalMemoryRepository` + `TemporalMemoryService`)
  - `crates/triage-engine/src/api/handlers/admin.rs` (non-fatal post-TX-B `record_sop_revision` & post-archive `record_sop_archive` logging `tracing::warn!` on error)
  - `crates/triage-engine/src/agent/agent_loop.rs` & `crates/triage-engine/src/api/handlers/sessions.rs` (`TurnInput.temporal_provenance`, `escape_for_frame` + `scrub_secrets` in `frame_turn_input` after `<sop_chunk>`, updated `SYSTEM_FRAME_RULE`, triggered on `matches!(previous_stage, TriageStage::Analyze | TriageStage::Verdict) || triage.stage == TriageStage::Verdict`)
  - `crates/triage-engine/src/mcp/tools/provenance.rs` + `crates/triage-engine/src/mcp/tools/mod.rs` + `crates/triage-engine/src/mcp/registry.rs` (`TOOL_TEMPORAL_PROVENANCE`, `TOOL_WHITELIST: [&str; 6]`, `ToolRegistry`/`ToolContext` take `Arc<TemporalMemoryService>`, `TOOL_RECEIPT`)
  - `crates/triage-engine/tests/mcp_tools_test.rs` (update whitelist assertion + test `temporal_provenance_query` RBAC, scrubbing, & tag breakout)
- **Verify:** `cargo test -p triage-engine mcp_tools` + `documents_api_test` + `session_api_test` + `agent_loop_test`.

### Task 3 — REST API Endpoints (`memory.rs`) + Loop 2 `hermes-eval` Provenance Integration + Optional Docker Compose
- **Files:**
  - `crates/triage-engine/src/api/handlers/memory.rs` (`GET /api/v1/memory/provenance`, `GET /api/v1/admin/memory/episodes`, `GET /api/v1/admin/memory/health`; `Option<String>` query DTOs returning JSON `400 INVALID_ARGUMENT` on malformed input + `doc_id.len() <= 64`)
  - `crates/triage-engine/src/api/router.rs` + `crates/triage-engine/src/api/handlers/mod.rs`
  - `crates/triage-engine/tests/memory_api_test.rs` (ingest `v1 -> v2` → point-in-time `as_of` → archive invalidation → `user_kantor` ACL isolation & `403 FORBIDDEN` on admin routes → JSON `400 INVALID_ARGUMENT` → `/admin/memory/health`)
  - `crates/hermes-eval/src/pipeline.rs` + `crates/hermes-eval/src/bin/hermes-eval-daemon.rs` (wire `ChainedAuditSink` + `PostgresAuditStore` + `SqlxTemporalMemoryRepository` + `TemporalMemoryService`, record `eval_provenance` `admin_only` episode with `GENERAL` for multi-segment/empty runs) + `crates/hermes-eval/tests/pipeline_e2e_test.rs`
  - `infra/docker-compose.graphiti.yml` (localhost-only, pinned image tags, env-var-only config, 0 hardcoded credentials)
- **Verify:** `cargo test -p triage-engine memory_api` + `cargo test -p hermes-eval`.

### Task 4 — Whole-Branch Adversarial Review, Full Gate Verification (`lightvela-vm` + GitHub Actions CI), & State Docs
- Fresh-context `code-reviewer` adversarial review of entire `main..feat/graphiti-temporal-memory` diff; fix all Required/Important findings and re-audit until `APPROVED`.
- Full gates on `lightvela-vm` (`bash ./init.sh`, `cargo llvm-cov >= 80%`, `0 openssl-sys`, `gitleaks` 0 leaks) + GitHub Actions CI **4/4 PASS** + `CONSTRAINTS.md` 0 diff.
- Update `tasks/todo-graphiti-temporal-memory.md`, `feature_list.json`, `progress.md`, `session-handoff.md`, and Obsidian `AI-Memory`.
