# Session Handoff — `ykztir-ncx-ai`

- **Last Updated:** `2026-12-10T02:50:00+07:00` (`Asia/Jakarta`)
- **Current Objective:** **All-Layer UAT Swarm Verification completed with `GO` verdict (6/6 tracks PASS, 0 P0 / 0 P1 open, deployed & live-verified on `lightvela-vm`); ready for `T10` Human UAT / Kanban workflow evaluation & Owner Go-Live Sign-Off.**
- **Active Branch:** `main` (clean working tree after swarm fix commit, synced with `origin/main`)
- **Live UAT Environment (`lightvela-vm` — `100.76.73.71`, Tailscale-only, CPU-only 2 vCPU / 7.4 GiB RAM, 24/7 always-on):**
  - **Portal URL:** `http://100.76.73.71:8080/app` (`/healthz` `200`, `/readyz` `200`, root disk `/` `72%` / `14G` free)
  - **Active LLM Engine:** `ykztir-llamacpp.service` (`ggml-org/llama.cpp` pure-CPU AVX-512 `b13097`, bound to loopback **`127.0.0.1:8000`** only — `100.76.73.71:8000` refused) serving `Qwen3-1.7B-Q8_0.gguf` for timeout-free 2-vCPU UAT.
    - *Saved Artifacts for Office GPU Production (`vLLM`):* `mo-ncx-qwen3-grpo-run2-q4_k_m.gguf` on `lightvela-vm` disk and `mo-ncx-qwen3-grpo-run2-lora.zip` (`118.7 MB`) on Google Drive (`prabukost2@gmail.com`).
  - **Knowledge Base & Kanban State:** `45` active SOP docs (`4` Domain Pack + `41` real MO NCX SOPs), `1,561` Qdrant `sop_chunks_v1` points, `2,910` screenshot assets in `pending_review`, `kanban_cards=0`, `workflow_runs=0`, `10` workflow templates intact, `0` secret leaks.
  - **Systemd Services (all `active`):** `ykztir-triage-api`, `ykztir-triage-automation`, `ykztir-llamacpp`, `ykztir-qdrant`, `postgresql`.
- **All-Layer UAT Swarm Verification (`2026-12-10` — `GO`, 6/6 Tracks PASS):**
  - **Code & Quality Gates:** Rust `505/505` passed (`0` failed, `cargo fmt` & `clippy -D warnings` exit `0`), Web `6/6` gates + `300/300` Vitest + `371.61 kB` bundle, Python `31/31` pytest, `gitleaks` `0` leaks.
  - **Prompt & Grounding:** `infra/scripts/uat-live-eval.py` **`13/13 PASS`** (incl. `grounded_slot_triage` with `5` citations), `T7` `log_paste` injection refused (`3 ms`), `T8b` HR/cuti out-of-scope abstained (`NO SOP MATCH` via BM25 lexical-coverage guard in `crates/sop-memory-rag/src/engine.rs`; `4/4` OOS `0` hits & `5/5` in-domain `3/3` hits).
  - **User E2E & WCAG 2.2 AA:** Fixed `<ol>` inside `<div role="log">` in `web/src/features/triage/MessageList.tsx`; `13/13` live pages/states `0` `axe-core` violations & `0` CSP/external-origin errors.
  - **Security & Pentest:** `0` Critical / `0` High / `0` Medium; `log_paste` injection refused while benign SQL traces stay allowed; `ykztir-llamacpp` loopback-only; `audit/verify` `first_broken_seq: null`.
  - **Ops & Infra:** `scripts/vm-cargo.ps1` defaults to `CARGO_INCREMENTAL=0 RUSTFLAGS="-C debuginfo=0"`, `restore-migration-bundle.sh` restarts `ykztir-triage-automation` if active pre-restore.
- **Non-Blocking Post-UAT Backlog (P2/P3):**
  - Emit deterministic `NO_SOP_MATCH` reply without invoking LLM (avoids `86.8s` CPU latency and 1.7B `<turn_guidance>` XML tag echo).
  - Emit SSE `citations` immediately post-retrieval before LLM decode; add `CSP` on `/api/v1/assets/{id}`; JSON `TriageError` on Axum `400`/`413`; run `cargo llvm-cov --workspace --fail-under-lines 80` on next Rust PR.
- **Blockers (Production Cutover Only):**
  - Full GPU speed (`TTFT <= 3.0s`) & `T9` 16-turn live compaction await office NVIDIA GPU server (`infra/docker-compose.vllm.yml` + `mo-ncx-qwen3-grpo-run2-lora.zip`).
  - `T10` Human UAT & Admin SOP asset curation (`/app/admin/assets`) + Owner Go-Live Sign-Off pending.

---

## Recommended Next Step
1. **Human UAT & Kanban Evaluation (`/app/admin/board`):** Run operator UAT on Chat + Kanban board (`Perlu perbaikan` auto-escalation cards, workflow triggers, split AI assistant pane) on `http://100.76.73.71:8080/app`.
2. **SOP Curation (`/app/admin/documents` & `/app/admin/assets`):** Review/approve pending screenshot assets and archive any superseded `SOP USER (*.pptx)` files.
3. **Production Go-Live:** Strictly gated on `T9` GPU verification, `T10` Human UAT, and explicit written Owner approval per `AGENTS.md`.
