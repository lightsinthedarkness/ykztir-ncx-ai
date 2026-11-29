# Session Handoff — `ykztir-ncx-ai`

- **Last Updated:** `2026-11-29T21:42:00+07:00` (`Asia/Jakarta`)
- **Current Objective:** **Module #1 (`F1-sop-ingestion`) is DONE & MERGED TO `main` (`d99f40d`).** **Module #2 (`F2-sop-memory-rag`) Phase 1 Spec (`spec/SPEC-sop-memory-rag.md`) is APPROVED & HARDENED** (Spike S2 + S2b empirically measured on `lightvela-vm`, two-pass adversarial audits reconciled, cross-doc stack synced). Ready for **Phase 2 (`tasks/plan.md` + `tasks/todo.md`) → Phase 4 TDD** on `crates/sop-memory-rag`.
- **Active Branch:** `feat/sop-memory-rag` (off `main` `d99f40d`)

---

## Architecture Lock (Design 2.5 — `ADR-001`, `ADR-002`, & `ADR-003`)
- **100% Pure Rust Backend (`ADR-003`):** Single Cargo Workspace (Rust 2021):
  - `crates/sop-core` *(DONE)* + `crates/sop-test-support` *(DONE)* + `crates/sop-ingestion` *(DONE, merged to `main`)*
  - `crates/sop-memory-rag` *(SPEC APPROVED — NEXT: Phase 2 Plan & TDD)* → `crates/triage-engine` *(PENDING)*
- **Module #2 Locked Decisions (Spike S2 + S2b + Owner Approval):**
  - Direct `qdrant-client 1.20.0` (no `rig-qdrant`) + `fastembed 7.8.0` (`default-features = false`, `["onnx", "ort-download-binaries-rustls-tls", "onig"]`, 100% offline local-disk ONNX loading, zero `hf-hub`).
  - Single-RPC `query_batch`: Leg A Dense `bge-m3` INT8 (`max_length = 1024`, `batch=1` for chunks `> 1500` chars) + Leg B BM25 Full-Text (`TokenizerType::Multilingual`, custom ID/EN `StopwordsSet` keeping negations `tidak`/`belum`/`not`, `with_vectors(true)`) + Leg C vector-ranked `strict_tokens` (`(?i)` `ORA-*`/`SBL-*`/`S_*`/`CX_*`/`EIM_*`/paths ONLY) → Rust RRF + calibrated `NoSopMatch` gate (`min_dense_cosine = 0.52`, `min_bm25_solo_score = 3.0`, `min_lexical_floor_cosine = 0.35`).
  - Reranker behind `Reranker` trait (`is_enabled()`): `NoopReranker` default on CPU/dev; `LocalOnnxReranker` GPU opt-in (requiring `min_rerank_score: Some(_)`).
  - Document inventory/listing for Admin Panel (`PRD.md` FR-4.4) and Asset Review Gate URL serving remain in **Module #3 (`PostgreSQL 16` + `triage-engine`)**.
- **Hard Boundary (`ADR-002`):** Zero direct Oracle 12c DB connections and zero SSH execution on Siebel 16 production servers (`zero_db_policy` green).
- **Standalone UI (Module #4):** `web/` (`opendesign-web-portal`) served by Rust Axum, separate from `https://ncxall.my.id/dashboard` (`C:/Users/Administrator/web` untouched).

---

## Active Environments
- **Local Windows PC (`c:/Users/Administrator/LLM`):** Primary editor & git repo (`rustfmt`, `gitleaks` work locally; lacks MSVC Build Tools).
- **Remote Dev/Build VM (`lightvela-vm`, Tailscale `100.76.73.71`):**
  - Ubuntu 26.04.1 LTS (2 vCPU, 7.4 GB RAM, **`7.1 GB` free disk** at 85% after deleting duplicate `fastembed_cache` & unused CPU reranker), `rustc 1.100.1`, `cargo-llvm-cov 0.9.2`, `gitleaks 8.30.1`.
  - Active Tailscale-only services: `ykztir-mistralrs` (`:8000`, `Qwen3-1.7B-Q8_0.gguf`), `ykztir-qdrant` (`1.20.2`, `:6333` HTTP / `:6334` gRPC), `postgresql` (`18.6`).
  - Pre-staged local models: `~/ykztir-services/models/bge-m3-onnx-int8` (`560 MB`), `~/ykztir-services/models/qwen3-1.7b` (`1.8 GB`).

---

## Key Files
- **Authoritative Docs (Synced):** `DESIGN.md`, `PRD.md`, `CONSTRAINTS.md`, `AGENTS.md`, `docs/adr/ADR-001..003.md`, `infra/HARDWARE-SIZING.md` (§1b Spike S2 + §1c Spike S2b), `spec/capability-map.md`
- **Module #2 Approved Spec:** `spec/SPEC-sop-memory-rag.md`
- **Module #1 (DONE):** `Cargo.toml`, `Cargo.lock`, `crates/sop-core/`, `crates/sop-test-support/`, `crates/sop-ingestion/`, `spec/SPEC-sop-ingestion.md`
- **State & Tracking:** `feature_list.json` (`F0`/`F1` = `done`, `F2` = `in_progress`), `progress.md`

---

## Blockers & Deferred Items
- **Blockers:** None for Module #2 Phase 2 Plan & TDD.
- **Open Empirical Calibration (Waiting on Owner Real Data):** Re-verify Spike S1 PDFs, `Recall@5 >= 90%`, and `NoSopMatch` thresholds (`0.52`/`3.0`/`0.35`) once 5–10 anonymized real MO NCX SOPs + 20–30 Q&A pairs are provided; Spike S3 (`Qwen3-14B/32B` on office GPU).
- **8 Deferred Minors from Module #1 Review (`ec3618cf`):** Tracked in Obsidian handoff.

---

## Recommended Next Step
1. **Phase 2 & 3 (`planning-and-task-breakdown` + `writing-plans`):** Write Module #2 TDD vertical-slice plan (`tasks/plan-sop-memory-rag.md` / `tasks/todo.md`) for `crates/sop-memory-rag`.
2. **Phase 4 TDD (`crates/sop-memory-rag`):** Implement Task-by-Task (`error`/`models` → `tokens` → `transport` → `store` → `engine` → `embedder`/`reranker`) and verify offline `cargo llvm-cov >= 80%` + live Qdrant `1.20.2` (`100.76.73.71:6334`) & `LocalBgem3Embedder` integration tests on `lightvela-vm`.
