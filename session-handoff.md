# Session Handoff — `ykztir-ncx-ai`

- **Last Updated:** `2026-11-29T23:17:00+07:00` (`Asia/Jakarta`)
- **Current Objective:** **Module #1 (`F1-sop-ingestion`) is DONE & MERGED TO `main` (`d99f40d`).** **Module #2 (`F2-sop-memory-rag`, `crates/sop-memory-rag`) is DONE, VERIFIED, & `APPROVED`** after fresh-context adversarial code review + re-audit (`aabc617`: 11/11 findings resolved, `77/77` offline tests PASS, `80.17%` offline `llvm-cov`, live `embedder_live_test` & `qdrant_live_test` PASS, `0` clippy/fmt/gitleaks issues, `init.sh` PASS). Ready to merge `feat/sop-memory-rag` → `main` and start **Module #3 (`F3-triage-engine-api`)**.
- **Active Branch:** `feat/sop-memory-rag` (off `main` `d99f40d`, pushed to `origin/feat/sop-memory-rag`)

---

## Architecture Lock (Design 2.5 — `ADR-001`, `ADR-002`, & `ADR-003`)
- **100% Pure Rust Backend (`ADR-003`):** Single Cargo Workspace (Rust 2021):
  - `crates/sop-core` *(DONE)* + `crates/sop-test-support` *(DONE)* + `crates/sop-ingestion` *(DONE, merged to `main`)*
  - `crates/sop-memory-rag` *(DONE & APPROVED on `feat/sop-memory-rag`)* → `crates/triage-engine` *(NEXT: Phase 1 Spec)*
- **Module #2 Shipped Implementation (`crates/sop-memory-rag`):**
  - Direct `qdrant-client 1.20.0` + `fastembed 7.8.0` (`default-features = false`, `["onnx", "ort-download-binaries-rustls-tls", "onig"]`, 100% offline local-disk ONNX loading, zero `hf-hub`).
  - Single-RPC `query_batch`: Leg A Dense `bge-m3` INT8 (`max_length = 1024`, `batch=1` for chunks `> 1500` chars) + Leg B BM25 Full-Text (`TokenizerType::Multilingual`, custom ID/EN `StopwordsSet` preserving negations, `VectorsSelector(["dense"])`) + Leg C vector-ranked `strict_tokens` (`(?i)` `ORA-*`/`SBL-*`/`S_*`/`CX_*`/`EIM_*` + anchored/backtick paths) → Rust RRF + calibrated `NoSopMatch` gate (`min_dense_cosine = 0.52`, `min_bm25_solo_score = 3.0`, `min_lexical_floor_cosine = 0.45`, Priority 1–2 unconditional bypass only).
  - Strict fail-closed `ensure_collection()` (`PayloadIndexKind::Incompatible` prevents silent overwrite), split gRPC base timeout (`ingest_batch_timeout_ms` 60s vs `query_timeout_ms` 5s on reads), 64-point batched Step-5 upsert + `PartialUpsert` recovery report, `Weak` per-`doc_id` async lock, deterministic `(score DESC, doc_version DESC, doc_id ASC, chunk_id ASC)` tie-breaking, `NoopReranker` default on CPU + `LocalOnnxReranker` GPU opt-in.
- **Hard Boundary (`ADR-002`):** Zero direct Oracle 12c DB connections and zero SSH execution on Siebel 16 production servers (`zero_db_policy` green).
- **Standalone UI (Module #4):** `web/` (`opendesign-web-portal`) served by Rust Axum, separate from `https://ncxall.my.id/dashboard` (`C:/Users/Administrator/web` untouched).

---

## Active Environments
- **Local Windows PC (`c:/Users/Administrator/LLM`):** Primary editor & git repo (`rustfmt`, `gitleaks` work locally; lacks MSVC Build Tools).
- **Remote Dev/Build VM (`lightvela-vm`, Tailscale `100.76.73.71`):**
  - Ubuntu 26.04.1 LTS (2 vCPU, 7.4 GB RAM, `~10 GB` free disk after clearing stale `target/debug` + `target/release`), `rustc 1.100.1`, `cargo-llvm-cov 0.9.2`, `gitleaks 8.30.1`.
  - Active Tailscale-only services: `ykztir-mistralrs` (`:8000`, `Qwen3-1.7B-Q8_0.gguf`), `ykztir-qdrant` (`1.20.2`, `:6333` HTTP / `:6334` gRPC, `collections: []`), `postgresql` (`18.6`).
  - Pre-staged local models: `~/ykztir-services/models/bge-m3-onnx-int8` (`560 MB`), `~/ykztir-services/models/qwen3-1.7b` (`1.8 GB`).

---

## Key Files
- **Authoritative Docs (Synced):** `DESIGN.md`, `PRD.md`, `CONSTRAINTS.md`, `AGENTS.md`, `docs/adr/ADR-001..003.md`, `infra/HARDWARE-SIZING.md` (§1b Spike S2 + §1c Spike S2b), `spec/capability-map.md`
- **Module #1 (DONE, merged):** `crates/sop-core/`, `crates/sop-test-support/`, `crates/sop-ingestion/`, `spec/SPEC-sop-ingestion.md`
- **Module #2 (DONE & APPROVED):** `crates/sop-memory-rag/`, `spec/SPEC-sop-memory-rag.md`, `tasks/plan-sop-memory-rag.md`, `tasks/todo-sop-memory-rag.md`
- **State & Tracking:** `feature_list.json` (`F0`/`F1`/`F2` = `done`, `F3`/`F4` = `pending`), `progress.md`

---

## Blockers & Deferred Items
- **Blockers:** None for merging `feat/sop-memory-rag` → `main` or starting Module #3 (`F3-triage-engine-api`).
- **Open Empirical Calibration (Waiting on Owner Real Data):** Re-verify Spike S1 PDFs, `Recall@5 >= 90%`, and `NoSopMatch` thresholds (`0.52`/`3.0`/`0.45`) once 5–10 anonymized real MO NCX SOPs + 20–30 Q&A pairs are provided; Spike S3 (`Qwen3-14B/32B` on office GPU).
- **8 Deferred Minors from Module #1 Review (`ec3618cf`):** Tracked in Obsidian handoff.

---

## Recommended Next Step
1. **Merge `feat/sop-memory-rag` → `main`** (with Owner confirmation), push `origin/main`, sync `lightvela-vm` `main`, and cut `feat/triage-engine-api`.
2. **Module #3 (`F3-triage-engine-api`) — Phase 1 Spec:** Write & audit `spec/SPEC-triage-engine-api.md` covering `crates/triage-engine` (`axum`, `rig-core`, `rmcp`, `sqlx` PostgreSQL, 4-Stage State Machine + Fast Path, Agent-Loop Hardening, Office 2-Tier RBAC, Asset Review Gate & Document Listing, Non-DB MCP Tools).
