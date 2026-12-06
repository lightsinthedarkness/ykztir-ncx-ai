# Session Handoff — `ykztir-ncx-ai`

- **Last Updated:** `2026-12-07T01:25:00+07:00` (`Asia/Jakarta`)
- **Current Objective:** **`v1.0.0-uat-rc4` LIVE UAT PILOT ACTIVE & FULLY VERIFIED ON `lightvela-vm` (`http://100.76.73.71:8080/app`, Tailscale-only) — all `F0`–`F15` features (16/16), CI 4/4, authenticated preflight smoke, live Playwright E2E `5/5`, and PostgreSQL Backup & Restore drill `100%` PASS. Ready for Office UAT Sign-Off.**
- **Active Branch:** `main` (`a80c3b4` + UAT evidence doc commit, tagged `v1.0.0-uat-rc4`)
- **Live UAT Environment (`lightvela-vm` — `100.76.73.71`, Tailscale-only):**
  - **Portal URL:** `http://100.76.73.71:8080/app` (`/healthz` `ok`, `/readyz` `ready`)
  - **Release Artifact:** `/home/agentuser/ykztir-releases/ykztir-ncx-ai-v1.0.0-uat-rc4-linux-x86_64.tar.gz` (`44M`, SHA-256 `d54a3d22f5519dc6a97d318997312d0c984152591c9b9b0a664da2491d2710b0`, `LDD_OK=0_FORBIDDEN_LIBS`) unpacked to `/opt/ykztir-ncx-ai`
  - **Systemd Services (all `active`):** `ykztir-triage-api.service` (`ProtectHome=true`, `ProtectSystem=strict`), `ykztir-triage-automation.service` (`MemoryDenyWriteExecute=true`, zero JWT secret), `ykztir-mistralrs.service` (`Qwen3-1.7B-Q8_0.gguf` `:8000`)
  - **Data Stores:** PG 18.6 `triage_uat` (migrations `0001`–`0014`, least-privilege `triage_app`), Qdrant v1.20.2 `sop_chunks_v1` (`4` active Domain Pack docs / `41` points), local ONNX `bge-m3-onnx-int8` at `/opt/ykztir-ncx-ai/models/bge-m3-onnx-int8`
  - **UAT Accounts (credentials stored ONLY in `0600 root:root` `/etc/ykztir-ncx-ai/uat-smoke-creds.env` on `lightvela-vm`):** `uat_admin` (`admin_sop`), `uat_user` (`user_kantor`)
  - **Host Disk:** `72%` used (`14G` free on `/`)
- **Verified Live UAT Gates (2026-12-07):**
  - **GitHub Actions CI (`main` Run `47680774072`):** **4/4 `success`** (`secrets` 10s, `evals-schema` 18s, `web` 39s, `rust` 9m0s).
  - **Domain Pack + `onprem-uat-smoke.sh` (`CHECK_QDRANT=1`):** **PASS** (4/4 docs `HTTP 201`, authenticated tier PASS, session revoked on exit).
  - **Live Playwright E2E against `http://100.76.73.71:8080`:** **5/5 PASS (`50.5s`)** — 9-page axe-core (`0` serious/critical, `0` cross-origin, `0` CSP), `390px`/`320px` `0` overflow, keyboard-only live triage (`7.2s`), `user_kantor` RBAC 403, and full F15 visual workflow drag/zoom/save/run → Kanban approve → resume → audit verify.
  - **PostgreSQL Backup & Restore Drill:** `pg_dump -Fc` (`110,275 B`) → `pg_restore --exit-on-error` into temp `triage_uat_restore_drill` → **`100%` row-count match** (`audit_log=75`, `kanban_cards=9`, `sop_documents=4`, `users=2`, `workflows=3`) → cleaned up.
  - **Live Audit Hash Chain:** `GET /api/v1/admin/audit/verify` → `{"checked":76,"first_broken_seq":null}` (`SESSION_REVOKED_HTTP=204`).
- **Operational Note (CPU-only UAT VM):** After long idle periods (>24h), `ykztir-mistralrs` model weights may be swapped out on the 7.4 GiB VM, making the very first LLM turn slower (~60–90s) until paged back into RAM (warm latency ~1s / `~20 tok/s`). Before a live demo, send 1 warmup prompt or restart `ykztir-mistralrs`.
- **Blockers:** None.
- **Files Updated This Session:** `progress.md`, `session-handoff.md` (zero secrets written; release code untouched since `a80c3b4` / `v1.0.0-uat-rc4`).

---

## Recommended Next Step
1. **Owner & Office Team UAT Pilot:** Access `http://100.76.73.71:8080/app` over Tailscale, retrieve UAT credentials via `ssh lightvela-vm 'sudo cat /etc/ykztir-ncx-ai/uat-smoke-creds.env'`, ingest real sanitized office SOP documents via `/opt/ykztir-ncx-ai/bin/sop-ingestion` + `/app/admin/documents`, and complete UAT *Target Acceptance* sign-off in [docs/runbooks/ONPREM-UAT-RUNBOOK.md](docs/runbooks/ONPREM-UAT-RUNBOOK.md).
2. **Production Deployment:** Strictly gated on UAT sign-off and explicit written Owner approval per `AGENTS.md`.
