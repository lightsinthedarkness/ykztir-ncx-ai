# Checklist Eksekusi: `F7-graphiti-temporal-memory` (Phase 2c, v2)

- **Spec:** [spec/SPEC-graphiti-temporal-memory.md](../spec/SPEC-graphiti-temporal-memory.md) (v2)
- **Plan:** [tasks/plan-graphiti-temporal-memory.md](plan-graphiti-temporal-memory.md) (v2)
- **Branch:** `feat/graphiti-temporal-memory`

---

## Gate G1 — Persetujuan Spec, Plan & Todo

- [x] **G1** — Fresh-context adversarial re-audit (`code-reviewer`, `5ec9ee2f`) atas `SPEC-graphiti-temporal-memory.md` v2, `plan-graphiti-temporal-memory.md` v2, `todo-graphiti-temporal-memory.md` v2 (11/11 temuan `aa75a224` ditutup) → **`APPROVED_WITH_MINOR_NOTES`**.
  - Catatan minor yang wajib diterapkan pada Task 0/1:
    1. Identical-bytes rollback (`v1 -> v2 -> v1` dengan hash sama): disambiguasi `source_ref` (`doc:{doc_id}:v{ver}:rollback_from_v{prev}`) bila `allow_version_rollback` aktif & versi aktif berbeda, sambil menjaga replay versi aktif saat ini tetap idempoten.
    2. Re-archive uniqueness: sertakan `doc_version` / timestamp discriminator pada `content_sha256` episode `sop_archive` agar arsip ulang setelah re-ingest tidak tertahan `ON CONFLICT DO NOTHING`.

---

## Daftar Task Berurutan

- [x] **Task 0** — Migration `0008_temporal_memory.sql` (length & bi-temporal `CHECK`s, 2-tuple `PageCursor` index) + Domain Models + `TemporalMemoryRepository` (`InMemory` + `Sqlx`: episode-first idempotency gate, full active-edge invalidation for `v1->v2` & rollback, `ESCAPE '\'` ILIKE, versioned `sop:{doc_id}:v{ver}`) + `AuditEventKind::TemporalEpisodeRecorded` + live `postgres_live_test`.
- [x] **Task 1** — `GraphitiSidecarClient` (pinned local HTTP + 2 MiB cap + scrubber + redacted `Debug` for URL & API key + Postgres fallback) + `TemporalMemoryService` (centralized RBAC) + `GraphitiConfig` (`1_000..=30_000 ms`, syntactic validate) di `TriageConfig`.
- [x] **Task 2** — Wiring ke SOP Ingest/Archive (`admin.rs`, non-fatal post-commit), Triage Prompt `<temporal_provenance>` (`TurnInput` + `escape_for_frame` + `SYSTEM_FRAME_RULE` + `previous_stage` timing di `agent_loop.rs`/`sessions.rs`), & MCP Tool #6 `temporal_provenance_query` (`registry.rs`, `run_mcp()`, `mcp_tools_test.rs`).
- [x] **Task 3** — REST API (`GET /api/v1/memory/provenance`, `GET /api/v1/admin/memory/episodes`, `GET /api/v1/admin/memory/health` w/ `Option<String>` JSON `400 INVALID_ARGUMENT`) + `memory_api_test.rs` + Loop 2 `hermes-eval` `eval_provenance` & `ChainedAuditSink` wiring + `infra/docker-compose.graphiti.yml` (pinned tags, localhost-only, env-only).
- [x] **Task 4** — Whole-Branch Adversarial Review (`a85817c7` → fix `05daab5` → re-audit `ac166590` **`APPROVED`**) + Full Gates (`lightvela-vm` `bash ./init.sh` PASS `81.38%` `llvm-cov`, `0 openssl-sys`, `gitleaks` 0 leaks / 133 commits, GitHub Actions CI Run `47358399828` **4/4 PASS**, `CONSTRAINTS.md` 0 diff) + State Docs & Handoff.

---

## Gate Penuh Sebelum Merge ke `main`

- [x] `cargo fmt --all -- --check` → exit 0 (`05daab5`)
- [x] `cargo clippy --workspace --all-targets -- -D warnings` → exit 0 (`0 warnings`, `05daab5`)
- [x] `cargo test --workspace -- --test-threads=1` → 0 failed (incl. live `postgres_live_test` 11/11, `portal_dist_e2e_test`, `memory_api_test`, `mcp_tools_test` 13/13, `agent_loop_test` 10/10, `config_test` 16/16, `hermes-eval` 12+3)
- [x] `cargo test zero_db_policy` → PASS
- [x] `cargo llvm-cov --workspace --fail-under-lines 80 -- --test-threads=1` → **81.38% lines** (`19,115` total, `3,560` missed) ≥ 80%
- [x] `cargo tree -i openssl-sys` → `error: package ID specification openssl-sys did not match any packages`
- [x] `gitleaks detect --source . --redact --no-banner` → 0 leaks (133 commits scanned)
- [x] GitHub Actions CI → **4/4 job PASS** (Run `47358399828`: `secrets` 13s, `evals-schema` 19s, `web` 31s, `rust` 6m27s)
- [x] `CONSTRAINTS.md` → 0 diff vs `main`
