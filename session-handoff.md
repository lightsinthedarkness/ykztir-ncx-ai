# Session Handoff — `ykztir-ncx-ai`

- **Last Updated:** `2026-12-12T12:46:00+07:00` (`Asia/Jakarta`)
- **Current Objective:** **Track B (`bge-m3-mo-ncx-onnx-int8`) is DEPLOYED & LIVE on `lightvela-vm` (`1,561/1,561` Qdrant `sop_chunks_v1` re-embedded in-place, `DenseCls1Output` auto-detect, `TRIAGE_MIN_DENSE_COSINE=0.41` / `TRIAGE_MIN_LEXICAL_FLOOR_COSINE=0.33`, `16/17` live `uat-live-eval.py` / 100% retrieval PASS); remaining optional step is downloading Track A (`mo-ncx-qwen3-1.7b-raft-q8_0.gguf`) from `prabukost2@gmail.com` Drive to swap `ykztir-llamacpp.service`, plus `T10` Human Office UAT & Owner Sign-Off.**
- **Active Branch:** `main` (clean working tree, synced with `origin/main`)
- **Live UAT Environment (`lightvela-vm` — `100.76.73.71`, Tailscale-only, CPU-only 2 vCPU / 7.4 GiB RAM, 24/7 always-on):**
  - **Portal URL:** `http://100.76.73.71:8080/app` (`/healthz` `200`, `/readyz` `200`, root disk `/` `72%` / `14G` free)
  - **Hardened Loopback Services:**
    - `ykztir-llamacpp.service`: `127.0.0.1:8000` only (`100.76.73.71:8000` refused), serving `Qwen3-1.7B-Q8_0.gguf` (`--cache-reuse 256`, `--metrics` `200`, `--n-predict 512`).
    - `ykztir-qdrant.service`: `127.0.0.1:6333/6334` only (`100.76.73.71:6333/6334` refused) with `QDRANT__SERVICE__API_KEY` (`0600` `qdrant.env`, unauth loopback `401`).
    - `postgresql` (`triage_uat`): `statement_timeout=30s`, `idle_in_transaction_session_timeout=30s`.
    - `ykztir-triage-api.service`: `TRIAGE_WALL_CLOCK_MS=180000`, `TRIAGE_OUTBOUND_TIMEOUT_MS=180000`, `TRIAGE_MAX_COMPLETION_TOKENS=512`, `TRIAGE_CONTEXT_WINDOW_TOKENS=4096`, `TRIAGE_SHORT_CIRCUIT_NO_SOP_MATCH=true` (live 16/16-turn compaction PASS, live `T8b` OOS `84 ms`, early SSE `citations` before LLM decode, asset sandbox `CSP`, uniform JSON `400`/`413`).
  - **Knowledge Base & Kanban State:** `45` active SOP docs (`4` Domain Pack + `41` real MO NCX SOPs), `1,561` Qdrant `sop_chunks_v1` points, `2,910` screenshot assets in `pending_review`, `kanban_cards=0`, `workflow_runs=0`, `10` workflow templates intact, `0` secret leaks.
  - **Systemd Services (all `active`):** `ykztir-triage-api`, `ykztir-triage-automation`, `ykztir-llamacpp`, `ykztir-qdrant`, `postgresql`.
- **ECC + AddyOsmani Swarm Verification (`2026-12-10` — `GO`, 6/6 Tracks PASS, 0 P0 / 0 P1 / 0 P2):**
  - **Code & Coverage:** Rust `522/522` passed (`0` failed, `cargo fmt` & `clippy -D warnings` exit `0`), **`cargo llvm-cov --workspace --fail-under-lines 80` PASS at `80.69%`**; Web `6/6` gates + `305/305` Vitest + `372.12 kB` bundle; Python `31/31` pytest; `gitleaks` `0` leaks.
  - **Prompt & Grounding:** `infra/scripts/uat-live-eval.py --timeout 185` **`13/13 PASS`** (`grounded_slot_triage`: `200`, `5` citations, `1709` chars, `96.98s`), `T7` `log_paste` injection refused (`11 ms`), `T8b` HR/cuti OOS abstained (`NO SOP MATCH`).
  - **User E2E & WCAG 2.2 AA:** **`13/13` live views `0` `axe-core` violations**, `16/16` responsive reflow, `/app/admin/assets` `4/4` lazy `/preview` `200 OK` (`0` HTTP `429`).
  - **Security & Pentest:** `0` Critical / `0` High / `0` Medium; Qdrant + `llamacpp` loopback-only; `audit/verify` `first_broken_seq: null`.
- **Non-Blocking Pre-Prod Backlog (P3):**
  - Nginx TLS + HSTS reverse proxy before intranet/prod rollout; optional CSP on JSON API routes; `ykztir-llamacpp` `--metrics` + unit description sync; PG `pg_stat_statements` + FK indexes at prod scale; JSON `413` envelope; `.npmrc` warnings; 3 Rust files >800L soft ceiling (`sessions.rs`, `agent_loop.rs`, `config.rs`).
- **Remaining Go-Live Gates (No GPU Blocker — CPU-Only `llama.cpp` Is Official Target):**
  - **`T10` Human Office UAT & Owner Go-Live Sign-Off:** Real operator evaluation on `/app/triage` & `/app/admin/board`, `/app/admin/assets` curation, and written approval in `docs/runbooks/UAT-SIGNOFF-CHECKLIST.md`.
  - **Nginx TLS + HSTS Reverse Proxy** on target intranet host with internal CA certificate.
  - *(Optional Future Upgrade: Office NVIDIA GPU `vLLM` + `mo-ncx-qwen3-grpo-run2-lora.zip` only if sub-3s TTFT is desired later.)*

---

## Recommended Next Step
1. **Run Training on Free Google Colab T4 (Optional Quality Boost):**
   - **Track A (LLM RAFT):** Upload `training/colab/raft_unsloth_qwen3_1_7b_gguf.ipynb` + `training/data/mo_ncx_raft_{train,val}.jsonl` to Google Colab T4 -> export `mo-ncx-qwen3-1.7b-raft-q8_0.gguf` -> swap into `ykztir-llamacpp.service` on `lightvela-vm` and re-run `infra/scripts/uat-live-eval.py`.
   - **Track B (RAG BGE-M3):** Upload `training/colab/finetune_bgem3_flagembedding_onnx.ipynb` + `training/data/mo_ncx_bgem3_{train,eval}.jsonl` to Google Colab T4 -> export `bge-m3-mo-ncx-onnx-int8.tar.gz` -> replace `/opt/ykztir-ncx-ai/models/bge-m3-onnx-int8` and re-index Qdrant `sop_chunks_v1`.
2. **Human UAT & Kanban Evaluation (`/app/admin/board`):** Run operator UAT on Chat + Kanban board (`Perlu perbaikan` auto-escalation cards, workflow triggers, split AI assistant pane) on `http://100.76.73.71:8080/app`.
3. **SOP Curation (`/app/admin/documents` & `/app/admin/assets`):** Review/approve pending screenshot assets and archive any superseded `SOP USER (*.pptx)` files.
4. **Production Go-Live:** Strictly gated on `T10` Human UAT, Nginx TLS/HSTS, and explicit written Owner approval per `AGENTS.md`.
