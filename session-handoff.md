# Session Handoff — `ykztir-ncx-ai`

- **Last Updated:** `2026-12-07T11:34:00+07:00` (`Asia/Jakarta`)
- **Current Objective:** **LIVE UAT PILOT ACTIVE ON `lightvela-vm` (`http://100.76.73.71:8080/app`, Tailscale-only) with live UAT feedback fix (`b49987c`) and Owner-approved Clean Conversational Chat + `BloopAI/vibe-kanban` Automation UI (`3e358b6`..`e16f29e`). Ready for Office UAT & real sanitized SOP document ingestion.**
- **Active Branch:** `main` (`e16f29e` + handoff doc commit, clean working tree)
- **Live UAT Environment (`lightvela-vm` — `100.76.73.71`, Tailscale-only):**
  - **Portal URL:** `http://100.76.73.71:8080/app` (`/healthz` `ok`, `/readyz` `ready`)
  - **Deployed Backend:** Patched `triage-api` (`b49987c`, `TRIAGE_LLM_ROUTER_ENABLED=false`, `TRIAGE_MODEL_ENABLE_THINKING=false` for fast CPU-only `Qwen3-1.7B` responses)
  - **Deployed Frontend (`web/dist`):** Clean Conversational `Chat` (`/triage`) + `BloopAI/vibe-kanban`-inspired `Automation` (`/admin/board` with Quick-Trigger bar & Split AI Chat Pane) + 4-tab primary navbar (`Chat`, `Automation`, `Basis SOP`, `Audit Log`) + Vibe-Kanban monochrome/burnt-orange WCAG 2.2 AA theme tokens (`e16f29e`)
  - **Systemd Services (all `active`):** `ykztir-triage-api`, `ykztir-triage-automation`, `ykztir-mistralrs`, `ykztir-qdrant`, `postgresql`
  - **UAT Accounts (credentials ONLY in `0600 root:root` `/etc/ykztir-ncx-ai/uat-smoke-creds.env` on `lightvela-vm`):** `uat_admin` (`admin_sop`), `uat_user` (`user_kantor`)
- **Verified Gates (2026-12-07):**
  - Rust: `config_test` `16/16`, `router_test` `14/14`, `clippy -D warnings`, release `triage-api` live 2-turn SSE test (`cannot update sblprd.s_inv_prof` + `di environment prod`, `T2=7s`, zero false refusal).
  - Web: `typecheck` `0` err, `lint` `0` warn, `vitest` **27/27 suites / 298/298 tests** (`>= 80%` per-file), `build` (`2.50s`), `check:bundle` `OK largest=368453B`, `check:offline` `OK (19 files, 0 external hosts)`.
  - Live Playwright E2E on `http://100.76.73.71:8080`: **5/5 PASS** (`workflows-and-kanban.spec.ts` + `offline-and-a11y.spec.ts`) + post-theme `axe-core` `0` serious/critical across 9 pages (`11.3s`).
- **Blockers:** None.
- **Files Updated Today:** `crates/triage-engine/src/{config,agent/agent_loop,api/state,api/mod,api/handlers/sessions,state/router,state/llm_router}.rs`, `crates/triage-engine/tests/router_test.rs`, `web/src/styles/tokens.css`, `web/src/components/{AppShell.tsx,AppShell.module.css}`, `web/src/features/triage/{GuidedEmptyState.tsx,TriageWorkspacePage.tsx,MessageList.tsx,ChatComposer.tsx,triage.module.css,components.test.tsx}`, `web/src/features/admin/{BoardAssistantPane.tsx,KanbanBoardPage.tsx,KanbanBoardPage.module.css,KanbanBoardPage.test.tsx}`, `web/src/app/routes.test.tsx`, `web/e2e/{offline-and-a11y,workflows-and-kanban,automation}.spec.ts`, `progress.md`, `session-handoff.md`.

---

## Recommended Next Step
1. **Ingest Real Sanitized Office SOP Docs into UAT:** Upload/ingest real sanitized office SOP documents (e.g., `S_INV_PROF`, EBIS/RETAIL/WIBS troubleshooting SOPs) via `/opt/ykztir-ncx-ai/bin/sop-ingestion` + `/app/admin/documents` so `Chat` answers real office cases with grounded SOP citations.
2. **Cut Optional `v1.0.0-uat-rc5` Release Tarball** if packaging today's router fix + Vibe-Kanban UI redesign for air-gapped on-prem handoff.
3. **Production Deployment:** Strictly gated on UAT sign-off and explicit written Owner approval per `AGENTS.md`.
