# Session Handoff — `ykztir-ncx-ai`

- **Last Updated:** `2026-12-01T19:31:00+07:00` (`Asia/Jakarta`)
- **Current Objective:** **ALL PHASE-1 MODULES (`F0`–`F4`) COMPLETE & INDEPENDENTLY VERIFIED!**
  - `F0-foundation-docs` (`DONE`), `F1-sop-ingestion` (`DONE`, merged `d99f40d`), `F2-sop-memory-rag` (`DONE`, merged `3e5155d`), `F3-triage-engine-api` (`DONE`, merged `c8d85ab` + readiness patch `6128286` + Gate G2 `da5c914`), and **`F4-opendesign-web-portal` (`DONE` on `feat/opendesign-web-portal` @ `252deb6`, Whole-Branch Review `18dbd7d8` 0 Critical + 1 Important & 3 Minor fixed)**.
  - Ready for Owner confirmation to merge `feat/opendesign-web-portal` → `main`, push `origin/main`, and sync `lightvela-vm`.
- **Active Branch:** `feat/opendesign-web-portal` (rebased cleanly on `main` @ `da5c914`, HEAD `252deb6`)

---

## Architecture Lock (Design 2.5 — `ADR-001`, `ADR-002`, & `ADR-003`)
- **100% Pure Rust Backend (`ADR-003`):** Single Cargo Workspace (Rust 2021):
  - `crates/sop-core` *(DONE)* + `crates/sop-test-support` *(DONE)* + `crates/sop-ingestion` *(DONE)*
  - `crates/sop-memory-rag` *(DONE)*
  - `crates/triage-engine` *(DONE — incl. hardened `api/static_portal.rs` `/app` mount + `portal_static_test.rs` + `portal_dist_e2e_test.rs`)*
- **Standalone OpenDesign Intranet Web Portal (`F4-opendesign-web-portal` — `web/` — DONE):**
  - Vite 7.3.8 + React 19.3.1 + TS 5.9.3 + `react-router-dom` 7.18.7 (`base: "/app/"`, `basename: "/app"`), local `@fontsource-variable/{inter,jetbrains-mono}`, OpenDesign WCAG 2.2 AA `tokens.css`, 0 external CDN hosts (`check:offline` PASS).
  - Memory-only D1 auth (`auth/store.ts` + single-flight `ensureRefreshed` + `cleanup-registry.ts`), `authFetch` same-origin guard, `safeNext`, `SafeMarkdown` (no `rehype-raw`, blocks `<img>`), Advisory `CodeBlock` (ADR-002 banner, 0 execute buttons), `AuthenticatedImage` + `ScreenshotLightbox` (`modal-stack.ts`), 4-Stage Triage Workspace + Paste Log + GapBanner + Handover Modal, and full Admin Panel (`DocumentsPage`, `AssetsReviewPage`, `GapsPage`, `AuditPage` + hash-chain verify).
- **Hard Boundary (`ADR-002`):** Zero direct Oracle 12c DB connections, zero SSH execution on Siebel 16 production servers (`zero_db_policy` 2/2 PASS, 0 `openssl-sys`), and zero edits to `C:/Users/Administrator/web` (`ncxall.my.id/dashboard`).

---

## Latest Verification Evidence (`252deb6`, 2026-12-01)
- **Web (`Windows` `Node v24.22.1` / `pnpm 10.6.2`):** `typecheck` PASS, `lint` PASS (0 warnings), `test:cov` **20/20 suites, 265/265 tests PASS, 97.11% lines / 92.00% branch / 99.53% funcs** (≥ 80% per-file).
- **Web Build & Offline (`lightvela-vm` `Node v22.22.2` / `pnpm 10.33.0`):** `pnpm run build` PASS (`2.28s`), `pnpm run check:offline` PASS (`OK - scanned 3 file(s)`).
- **Rust Workspace (`lightvela-vm` `rustc 1.100.1`, PG 18.6 `triage_test`):** `cargo fmt --check` PASS, `cargo clippy --workspace --all-targets -- -D warnings` PASS, `portal_dist_e2e_test` **1/1 PASS**, `zero_db_policy` **2/2 PASS**, `cargo llvm-cov --workspace --fail-under-lines 80 -- --test-threads=1` **PASS — 350/350 tests, 80.49% lines**, `cargo tree -i openssl-sys` empty.
- **Secrets & Hygiene:** `gitleaks` **0 leaks** (90 commits scanned), `CONSTRAINTS.md` **0 diffs**.

---

## Active Environments
- **Local Windows PC (`c:/Users/Administrator/LLM`):** Primary editor & git repo (`Node v24.22.1`, `pnpm 10.6.2`, `rustfmt`, `gitleaks`).
- **Remote Dev/Build VM (`lightvela-vm`, Tailscale `100.76.73.71`):**
  - Ubuntu 26.04.1 LTS, `rustc 1.100.1`, `cargo-llvm-cov 0.9.2`, `Node v22.22.2`, `pnpm 10.33.0`.
  - Services: `postgresql` 18.6 (`triage_test`), `ykztir-qdrant` 1.20.2 (`:6333/:6334`), `ykztir-mistralrs` (`:8000`, `Qwen3-1.7B-Q8_0.gguf` standby fallback), and optional Colab T4 bridge (`127.0.0.1:8001` via `~/ykztir-services/bin/colab-bridge.py` + `use-colab-inkling2.sh` for `inkling2-mini-ncx`).

---

## Key Files
- **Authoritative Docs:** `DESIGN.md`, `PRD.md`, `CONSTRAINTS.md`, `AGENTS.md`, `docs/adr/ADR-001..003.md`, `spec/capability-map.md`
- **Module #4 (DONE & VERIFIED):** `web/`, `crates/triage-engine/src/api/static_portal.rs`, `crates/triage-engine/tests/{portal_static_test,portal_dist_e2e_test}.rs`, `spec/SPEC-opendesign-web-portal.md`, `tasks/plan-opendesign-web-portal.md`, `tasks/todo-opendesign-web-portal.md`
- **State & Tracking:** `feature_list.json` (`F0`–`F4` all `done`), `progress.md`

---

## Blockers & Deferred Items
- **Blockers:** None for merging `feat/opendesign-web-portal` → `main`.
- **Open UAT / Empirical Calibration (Waiting on Owner Real Data):**
  1. Ingest 5–10 anonymized real MO NCX SOP documents + 20–30 real field Q&A pairs for real-corpus `Recall@5 >= 90%` & `NoSopMatch` calibration.
  2. Optional pre-release Playwright/axe visual browser smoke at 390/320 px on live `triage-api` `/app`.

---

## Recommended Next Step
1. Confirm merge of `feat/opendesign-web-portal` → `main`, push `origin/main`, and sync `lightvela-vm`.
2. Begin real-data MO NCX SOP ingestion & evaluation calibration (`evals/`).
