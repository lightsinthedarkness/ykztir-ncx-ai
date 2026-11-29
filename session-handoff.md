# Session Handoff — `ykztir-ncx-ai`

- **Last Updated:** `2026-11-29T19:50:30+07:00` (`Asia/Jakarta`)
- **Current Objective:** **Module #1 (`F1-sop-ingestion` — 100% Pure Rust) is COMPLETE & VERIFIED** (`44/44` tests PASS, `81.83%` line coverage, `0` clippy/fmt/gitleaks issues, fresh-context adversarial review 2 Critical + 6 Important fixed via TDD). Awaiting Owner branch-integration choice before starting **Module #2 (`F2-sop-memory-rag`)**.
- **Active Branch:** `feat/sop-ingestion` at `6fbb196` (10 local commits ahead of `origin/feat/sop-ingestion`; `main` at `5390e0c`)
- **Obsidian Synced Handoff:** `AI-Memory/handoffs/2026-11-29T195030+0700_antigravity_mo-ncx-sop-triage-ai_4626aab7.md`

---

## Architecture Lock (Design 2.5 — `ADR-001`, `ADR-002`, & `ADR-003`)
- **100% Pure Rust Backend (`ADR-003`):** Single Cargo Workspace (Rust 2021):
  - `crates/sop-core` *(DONE)* + `crates/sop-test-support` *(DONE)* + `crates/sop-ingestion` *(DONE)*
  - `crates/sop-memory-rag` *(NEXT)* → `crates/triage-engine` *(PENDING)*
- **Hard Boundary (`ADR-002`):** Zero direct Oracle 12c DB connections (`SELECT`/`UPDATE`/`DDL` prohibited) and zero SSH execution on Siebel 16 production servers (`zero_db_policy` passing across `Cargo.toml`, `Cargo.lock`, & `crates/*/src`).
- **100% Intranet / On-Prem First:** `mistral.rs` default Pure Rust inference (`llguidance`), optional Jev (`E1` redacted only + offline local fallback), Office 2-Tier RBAC (`user_kantor` / `admin_sop`), Shared Secret Scrubber (`sop-core`), Asset Review Gate (`PendingReview -> Approved`), Append-Only Hash-Chain Audit Log + Cryptographic Tool Receipts.
- **Standalone UI (Module #4):** `web/` (`opendesign-web-portal`) served by Rust Axum, completely separate from `https://ncxall.my.id/dashboard` (`C:/Users/Administrator/web` untouched).

---

## Active Environments
- **Local Windows PC (`c:/Users/Administrator/LLM`):** Primary editor & git repo (`rustfmt`, `gitleaks`, `init.ps1` work locally; lacks MSVC C++ Build Tools for local `cargo build`).
- **Remote Dev/Build VM (`lightvela-vm`, Tailscale `100.76.73.71`):**
  - Ubuntu 26.04.1 LTS (2 vCPU, 7.4 GB RAM, no local GPU) — handles all Rust builds/tests/coverage cleanly (`rustc 1.100.1`, `cargo-llvm-cov 0.9.2`, `gitleaks 8.30.1`).
  - Active Tailscale-only services: `ykztir-mistralrs` (`http://100.76.73.71:8000/v1`, offline `Qwen3-1.7B-Q8_0.gguf`), `ykztir-qdrant` (`http://100.76.73.71:6333` / gRPC `6334`), `postgresql` (`18.6`).
- **Google Colab T4 (`~/vela-colab-llm` on VM):** On-demand GPU for synthetic/anonymized benchmarks only (never real office SOPs).

---

## Key Files
- **Authoritative Docs:** `DESIGN.md`, `PRD.md`, `CONSTRAINTS.md`, `AGENTS.md`, `docs/intent/sop-triage-ai.md`, `docs/adr/ADR-001..003.md`, `infra/HARDWARE-SIZING.md`, `knowledge/domain-pack/README.md`, `evals/README.md`
- **Archify Visuals (4 diagrams):** `docs/diagrams/sop-triage-{architecture,lifecycle,sequence}.{html,dark.svg,light.svg}`, `docs/diagrams/sop-rag-dataflow.{html,dark.svg,light.svg}`
- **Module 1 Implementation & Tests (DONE):** `Cargo.toml`, `Cargo.lock`, `crates/sop-core/`, `crates/sop-test-support/`, `crates/sop-ingestion/`, `spec/SPEC-sop-ingestion.md`, `tasks/plan.md`, `tasks/todo.md`
- **State & Tracking:** `feature_list.json` (`F0` & `F1` = `done`), `progress.md` (includes full error/fix log)

---

## Blockers & Deferred Items
- **Blockers:** None for Module #2 work. (Optional: install Visual Studio C++ Build Tools on Windows PC if local Windows `cargo build` is desired; otherwise continue building on `lightvela-vm`.)
- **Open Empirical Spikes:**
  - **Spike S1 (real PDFs):** Synthetic PDFs pass with `pdf-extract 0.12` + `lopdf 0.42`; re-verify when anonymized real NCX PDFs are provided.
  - **Spike S2 (before Module #2 Spec):** Benchmark `bge-m3` + `bge-reranker-v2-m3` CPU vs GPU latency against 800 ms p95 target.
  - **Spike S3 (before locking office GPU tier):** Measure VRAM & TTFT of `Qwen3-14B/32B` on office GPU.
- **8 Deferred Minors from Module #1 Review (`ec3618cf`):** Documented in Obsidian handoff & review summary (`xlsx` blank row header, `chunker` generic verb SQL detection & overlap cap, `assets` `create_new` & `try_exists` propagation, `script` `#word` ATX heading, `vision` per-doc circuit breaker before Mod #3, `parser` `!meta.is_file()`).

---

## Recommended Next Step
1. Confirm branch integration for `feat/sop-ingestion` (push & merge to `main` vs push for PR) and sync `lightvela-vm`.
2. Start **Module #2 (`F2-sop-memory-rag`)**: run **Spike S2** → write `spec/SPEC-sop-memory-rag.md` (`spec-driven-development` + `qdrant-search-quality` + `hybrid-search-implementation`) → `doubt-driven-development` → TDD plan → implement against live Qdrant (`100.76.73.71:6333`).
