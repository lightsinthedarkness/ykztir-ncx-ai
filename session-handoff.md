# Session Handoff — `ykztir-ncx-ai`

- **Last Updated:** `2026-12-09T17:06:00+07:00` (`Asia/Jakarta`)
- **Current Objective:** **Chat Triage UX & CPU-only `llama.cpp` UAT stabilized and verified (`9cca81b`); moving next to Kanban / Automation (`/app/admin/board`) testing & review.**
- **Active Branch:** `main` (clean working tree, synced with `origin/main`)
- **Live UAT Environment (`lightvela-vm` — `100.76.73.71`, Tailscale-only, CPU-only 2 vCPU / 7.4 GiB RAM, 24/7 always-on):**
  - **Portal URL:** `http://100.76.73.71:8080/app` (`/healthz` `200`, `/readyz` `200`)
  - **Active LLM Engine:** `ykztir-llamacpp.service` (`ggml-org/llama.cpp` pure-CPU AVX-512 `b13097`, `--ctx-size 8192 --threads 2 --cache-reuse 256 --flash-attn auto --reasoning off --no-webui`) serving `Qwen3-1.7B-Q8_0.gguf` for timeout-free 2-vCPU UAT.
    - *Saved Artifacts for Office GPU Production (`vLLM`):* `mo-ncx-qwen3-grpo-run2-q4_k_m.gguf` on `lightvela-vm` disk and `mo-ncx-qwen3-grpo-run2-lora.zip` (`118.7 MB`) on Google Drive (`prabukost2@gmail.com`).
    - *Rollback Backup:* `ykztir-mistralrs.service` disabled but intact on disk.
  - **Chat Triage UAT Settings:** `TRIAGE_SELF_RAG_VERIFIER_ENABLED=false` (CPU UAT single-pass streaming; deterministic Zero-DB refusal, SOP citations, and secret scrubber remain 100% active), `TRIAGE_WALL_CLOCK_MS=120000`, `TRIAGE_OUTBOUND_TIMEOUT_MS=120000`.
  - **Knowledge Base:** `45` active SOP docs (`4` Domain Pack + `41` real MO NCX SOPs), `1,561` Qdrant `sop_chunks_v1` points, `2,910` screenshot assets in `pending_review`, `0` secret leaks.
  - **Systemd Services (all `active`):** `ykztir-triage-api`, `ykztir-triage-automation`, `ykztir-llamacpp`, `ykztir-qdrant`, `postgresql`.
- **Verified Chat UX & Infra Commits (`2026-12-09`):**
  - `1f42eb8` / `a977b9e` / `a4eafb5`: Portable VM migration bundle (`backup-migration-bundle.sh` & `restore-migration-bundle.sh`, isolated live restore `PASS`), `infra/docker-compose.vllm.yml`, `infra/scripts/uat-live-eval.py` (`12/12 PASS` live), Runbook §5.4.
  - `06e3b97` / `c918f94` / `21d842c` / `9cca81b`:
    - Instant (`0.01s`) context-aware `INTERVIEW` replies acknowledging filled slots and never re-asking already-answered segments.
    - Eliminated extra `"ketik lanjut"` turn: `INTERVIEW` immediately runs SOP retrieval once all 3 slots (`segment`, `environment`, `symptom`) are complete.
    - Bounded SOP chunk prompt framing (`900` chars/chunk, `2,200` chars/turn) + disabled redundant `search_sop` tool loops on grounded `CONFIRM` turns + filtered deterministic slot handoffs from LLM history + forbade false `"Tidak ada SOP yang cocok"` when `<sop_chunk>` is present.
    - **Live 3/3 Real SOP Chat Verification (`9cca81b`):** Direct 1-turn `EBIS` `"kenapa change data di prod gagal ?"` (`31.5s`, `5` citations), 2-turn `"kenapa change data gagal ?"` → `"prod"` (`0.01s` + `31.5s`, `5` citations), and 1-turn `EBIS` `Total OTC not same with Termin Value` (`77.2s`, `5` citations) — all `PASS`.
  - **UAT Content Finding Logged:** `SOP USER (4) - Order Management (AO).pptx` is tagged under `GENERAL`, so queries for `"order ao di ebis"` rank it above `EBIS` `01 Activation Agreement v1.pdf` / `SOP Account & QAO` — Admin SOP can archive outdated `SOP USER (*.pptx)` files in `/app/admin/documents` or refine `skills/ebis.md` via the feedback → Kanban evaluation loop.
- **Blockers:**
  - Full GPU speed (`TTFT <= 3.0s`) & `T9` 16-turn live compaction await office NVIDIA GPU server (`vLLM` + `mo-ncx-qwen3-grpo-run2-lora.zip`).
  - `T10` Human UAT & Admin SOP asset curation (`/app/admin/assets`) + Owner Go-Live Sign-Off pending.

---

## Recommended Next Step
1. **Kanban & Automation UAT (`/app/admin/board`):** Test end-to-end Kanban board, workflow triggers, feedback (`Perlu perbaikan`) auto-escalation cards, split AI assistant pane, and card lifecycle transitions on `http://100.76.73.71:8080/app/admin/board`.
2. **SOP Curation (`/app/admin/documents` & `/app/admin/assets`):** Archive outdated `SOP USER (*.pptx)` docs if superseded by `EBIS`/`RETAIL`/`WIBS` SOPs, and review screenshot assets for `T10`.
3. **Production Go-Live:** Strictly gated on `T9` GPU verification, `T10` Human UAT, and explicit written Owner approval per `AGENTS.md`.
