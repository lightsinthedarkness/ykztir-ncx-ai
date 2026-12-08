# Session Handoff — `ykztir-ncx-ai`

- **Last Updated:** `2026-12-09T02:11:00+07:00` (`Asia/Jakarta`)
- **Current Objective:** **LIVE UAT PILOT ACTIVE ON `lightvela-vm` (`http://100.76.73.71:8080/app`, Tailscale-only) with 41/41 real MO NCX SOPs ingested, Run 2 fine-tuned `Qwen3-4B` GGUF (`avg_score=0.9867`, `0/18` Zero-DB violations) deployed live, and portable VM Migration + GPU `vLLM` Cutover + Live UAT Grounding Eval tooling verified.**
- **Active Branch:** `main` (clean working tree, synced with `origin/main`)
- **Live UAT Environment (`lightvela-vm` — `100.76.73.71`, Tailscale-only, CPU-only 2 vCPU / 7.4 GiB RAM / `14G` free `72%`):**
  - **Portal URL:** `http://100.76.73.71:8080/app` (`/healthz` `200`, `/readyz` `200`)
  - **Active LLM:** `mo-ncx-qwen3-grpo-run2-q4_k_m.gguf` (`Qwen3-4B` Run 2 SFT+GRPO) via `ykztir-mistralrs` (rollback backup `max-seqs.conf.bak-qwen3-1.7b` intact; Production GPU LoRA adapter `mo-ncx-qwen3-grpo-run2-lora.zip` preserved on Google Drive `prabukost2@gmail.com`)
  - **Knowledge Base:** `45` active SOP docs (`4` Domain Pack + `41` real MO NCX SOPs), `1,561` Qdrant `sop_chunks_v1` points, `2,910` screenshot assets in `pending_review`, `0` secret leaks
  - **Systemd Services (all `active`):** `ykztir-triage-api`, `ykztir-triage-automation`, `ykztir-mistralrs`, `ykztir-qdrant`, `postgresql`
  - **Model Dedup:** Removed unused `560 MB` duplicate `/home/agentuser/ykztir-services/models/bge-m3-onnx-int8` (canonical copy at `/opt/ykztir-ncx-ai/models/bge-m3-onnx-int8`).
- **Verified Gap-Closure Gates (`2026-12-09`):**
  - **Multi-Agent Pipeline:** `gap-orchestrator` → `gap-coder` → independent `code-reviewer` (`REQUEST_CHANGES` 1 CRITICAL / 2 HIGH / 5 MEDIUM / 3 LOW → all fixed → re-audit **`PASS`**).
  - **Local Verification:** `py -3 -m pytest training/tests/ -v` (**29 passed, 22 subtests passed**), `bash -n` exit `0` on `backup-migration-bundle.sh` & `restore-migration-bundle.sh`, `gitleaks detect --source . --redact --no-banner` (`0 leaks`).
  - **Live `lightvela-vm` Backup Dry-Run:** `backup-migration-bundle.sh --pg-mode native --qdrant-mode http` exported PG 18.6 (`postgres.dump` + PG 16-safe `postgres.plain.sql.gz` with `tx_timeout_hits=0`, `restrict_hits=0`), Qdrant `sop_chunks_v1` snapshot (downloaded & remote snapshot deleted), `assets.tar.gz`, `skills.tar.gz`, `soul.md`, `bundle_meta.json` (key names only, `ENV_FILES_IN_BUNDLE=0`), and passed `sha256sum --check --strict SHA256SUMS` (**9/9 OK**); temp dry-run directory cleaned up.
- **Blockers:** None for UAT. Full GPU inference speed (`TTFT <= 3.0s`) and Stage 3 online GPU RL await office GPU server (`vLLM` + `mo-ncx-qwen3-grpo-run2-lora.zip`).
- **Files Added/Updated Today:**
  - `infra/scripts/backup-migration-bundle.sh`
  - `infra/scripts/restore-migration-bundle.sh`
  - `infra/docker-compose.vllm.yml`
  - `infra/scripts/uat-live-eval.py`
  - `training/tests/test_uat_live_eval.py`
  - `docs/runbooks/ONPREM-UAT-RUNBOOK.md` (§5.4 Migrasi VM & Cutover Server GPU)
  - `progress.md`, `session-handoff.md`

---

## Recommended Next Step
1. **Execute Gate `T10` (Human UAT & Asset Review):** Admin SOP MO NCX reviews & approves SOP screenshot assets at `http://100.76.73.71:8080/app/admin/assets` and validates live responses across `EBIS`/`RETAIL`/`WIBS`/`GENERAL`.
2. **When Office GPU Server Is Ready:** Follow `docs/runbooks/ONPREM-UAT-RUNBOOK.md` §5.4 (`backup-migration-bundle.sh` → `docker-compose.vllm.yml` with `mo-ncx-qwen3-grpo-run2-lora.zip` → `restore-migration-bundle.sh` → `uat-live-eval.py`).
3. **Production Go-Live:** Strictly gated on `T10` UAT sign-off and explicit written Owner approval per `AGENTS.md`.
