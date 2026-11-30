# Session Handoff — `ykztir-ncx-ai`

- **Last Updated:** `2026-11-30T22:48:00+07:00` (`Asia/Jakarta`)
- **Current Objective:** **Module #1 (`F1-sop-ingestion`)**, **Module #2 (`F2-sop-memory-rag`)**, and **Module #3 (`F3-triage-engine-api`, `crates/triage-engine`)** are **DONE, INDEPENDENTLY VERIFIED on `lightvela-vm`, & MERGED TO `main`** (Whole-Branch Adversarial Review `8f2bb81f` `APPROVED_WITH_MINOR_NOTES` + both Important hardening items closed & verified: `332` tests PASS incl. live PostgreSQL + Qdrant + BGE-M3 + mistral.rs E2E, `80.41%` offline / `81.49%` live `llvm-cov`, `0` OpenSSL, `0` gitleaks). Ready to begin **Module #4 (`F4-opendesign-web-portal`)**.
- **Active Branch:** `main` (synced with `origin/main` and `lightvela-vm`)

---

## Architecture Lock (Design 2.5 — `ADR-001`, `ADR-002`, & `ADR-003`)
- **100% Pure Rust Backend (`ADR-003`):** Single Cargo Workspace (Rust 2021):
  - `crates/sop-core` *(DONE)* + `crates/sop-test-support` *(DONE)* + `crates/sop-ingestion` *(DONE, merged)*
  - `crates/sop-memory-rag` *(DONE, merged `3e5155d`)*
  - `crates/triage-engine` *(DONE & APPROVED_WITH_MINOR_NOTES on `feat/triage-engine-api` @ `5ac0a73`)*
- **Module #3 Shipped Implementation (`crates/triage-engine`):**
  - `axum` HTTP/SSE API (`triage-api` 9-line entrypoint), `rmcp = "=1.4.0"` stdio MCP server (`triage-mcp` 9-line entrypoint, 5 non-DB tools), `rig-core 0.47.1`, `sqlx` PostgreSQL 16/18 (`migrations/0001..0005`), `opentelemetry-otlp` (`reqwest-rustls` via `HardenedOtlpClient`, 0 `openssl-sys`).
  - 4-stage `StateMachine` (`INTERVIEW -> ANALYZE -> CONFIRM -> VERDICT` + `fast_path`), `HeuristicRouter` (asymmetric word-boundary matching, Zero-DB refusal taxonomy), `LocalAssetGate` (canonical containment + SHA-256 tamper check + uniform 404 + admin preview), `AuditChain` (append-only PG triggers + recursive secret scrubbing + `pg_advisory_xact_lock`), `JevPayload` (`E1_ENABLED=false` default), and env-gated live E2E `tests/triage_live_test.rs`.
- **Hard Boundary (`ADR-002`):** Zero direct Oracle 12c DB connections and zero SSH execution on Siebel 16 production servers (`zero_db_policy` green, 0 `openssl-sys`).
- **Standalone UI (Module #4 — NEXT):** `web/` (`opendesign-web-portal`) served by Rust Axum, separate from `https://ncxall.my.id/dashboard` (`C:/Users/Administrator/web` untouched).

---

## Active Environments
- **Local Windows PC (`c:/Users/Administrator/LLM`):** Primary editor & git repo (`rustfmt`, `gitleaks` work locally; lacks MSVC Build Tools).
- **Remote Dev/Build VM (`lightvela-vm`, Tailscale `100.76.73.71`):**
  - Ubuntu 26.04.1 LTS, `rustc 1.100.1`, `cargo-llvm-cov 0.9.2`, `gitleaks 8.30.1`.
  - Active Tailscale-only services: `ykztir-mistralrs` (`100.76.73.71:8000`, `Qwen3-1.7B-Q8_0.gguf`), `ykztir-qdrant` (`1.20.2`, `100.76.73.71:6333/:6334`), `postgresql` (`18.6`, test DB `triage_test` with URL in `~/.triage_test_env` mode `600`).
  - Pre-staged local models: `~/ykztir-services/models/bge-m3-onnx-int8`, `~/ykztir-services/models/qwen3-1.7b`.

---

## Key Files
- **Authoritative Docs:** `DESIGN.md`, `PRD.md`, `CONSTRAINTS.md`, `AGENTS.md`, `docs/adr/ADR-001..003.md`, `spec/capability-map.md`
- **Module #3 (DONE & APPROVED_WITH_MINOR_NOTES):** `crates/triage-engine/`, `spec/SPEC-triage-engine-api.md`, `tasks/plan-triage-engine-api.md`, `tasks/todo-triage-engine-api.md`
- **State & Tracking:** `feature_list.json` (`F0`/`F1`/`F2`/`F3` = `done`, `F4` = `pending`), `progress.md`

---

## Blockers & Deferred Items
- **Blockers:** None for starting Module #4 (`F4-opendesign-web-portal`).
- **Whole-Branch Review Hardening Items (`8f2bb81f`):** Both Important items (`assets.rs`/`admin.rs` validated `request_id_from(&headers)` + `sessions.rs` `frame_untrusted_log_paste` with `SYSTEM_FRAME_RULE`) **CLOSED** with regression tests before merge.
- **Open Empirical Calibration (Waiting on Owner Real Data):** Re-verify Spike S1 PDFs, `Recall@5 >= 90%`, and `NoSopMatch` thresholds once 5–10 anonymized real MO NCX SOPs + 20–30 Q&A pairs are provided.

---

## Recommended Next Step
1. Start **Module #4 (`F4-opendesign-web-portal`)** — cut `feat/opendesign-web-portal` off `main`, run Phase 1 Spec (`spec/SPEC-opendesign-web-portal.md`) + OpenDesign standalone intranet web portal consuming `crates/triage-engine` API & SSE stream.
