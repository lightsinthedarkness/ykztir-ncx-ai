# Session Handoff — `ykztir-ncx-ai`

- **Last Updated:** `2026-12-04T14:18:00+07:00` (`Asia/Jakarta`)
- **Current Objective:** **Phase 2a (`F5-domain-pack-and-evals`) — Tasks 0–3, 5–7 DONE & VERIFIED; awaiting decision on Task 4 live GPU 90/90 eval + 15 human calibration labels vs merging `feat/domain-pack-and-evals` → `main` and starting `F6-hermes-eval-loop`.**
- **Active Branch:** `feat/domain-pack-and-evals` (pushed to `origin/feat/domain-pack-and-evals`, synced to `lightvela-vm`)
- **Verified Gates (`78af91c`):**
  - **GitHub Actions CI Run #1** (`https://github.com/lightsinthedarkness/ykztir-ncx-ai/actions/runs/47285488854`): **4/4 PASS** (`secrets`, `evals-schema`, `web`, `rust`).
  - **`lightvela-vm` `bash ./init.sh`** (`CARGO_PROFILE_DEV_DEBUG=0`, `TRIAGE_TEST_DATABASE_URL`, `TRIAGE_PORTAL_DIST_DIR`): **PASS** (`=== Verification Complete ===`, `cargo llvm-cov` **81.51% lines**, `zero_db_policy` 2/2, `gitleaks` 0 leaks, disk 79% / 11G free).
  - **Playwright E2E (`lightvela-vm`, live `triage-api` + lazy `web/dist`):** **7/7 PASS (19.8s)** — 0 CSP, 0 cross-origin, 0 axe-core serious/critical across 6 pages (incl. WCAG 2.5.3 preview fallback fix), 0 overflow 390/320px, keyboard-only PASS.
  - **Web (`269/269` tests, `97.1%` lines, `OK largest=357565B files=7`, `check:offline` OK)** & **Evals (`253/253` tests Windows + Linux, 3 validators PASS)**.
- **Blockers (Task 4 only):**
  1. CPU-only `ykztir-mistralrs` (`Qwen3-1.7B`) on `lightvela-vm` OOM-restarts around case #28 (though all 27/27 `sop_qa` cases reached after Rust fix `702b9d4` scored **`Recall@5 = 100%`**). Full 90/90 live run + `Faithfulness >= 95%` requires a stable GPU endpoint (`Qwen3-14B/32B`).
  2. Human calibration (`evals/calibration/human_review_template.csv`, 15 retrieval rows) requires human labels (`agreement >= 80%`).
- **Key Files:**
  - `.github/workflows/ci.yml`, `web/vite.config.ts`, `web/scripts/check-chunk-size.mjs`, `web/src/app/router.tsx`, `web/src/features/admin/AssetsReviewPage.tsx`
  - `crates/triage-engine/src/api/handlers/sessions.rs` (`build_retrieval_query`)
  - `knowledge/domain-pack/*`, `evals/golden_dataset/cases.yaml`, `evals/providers/*`, `evals/scripts/*`, `tasks/todo-domain-pack-and-evals.md`

---

## Recommended Next Step
1. **Option A (Complete Task 4 first):** Point `TRIAGE_MODEL_BASE_URL` & `TRIAGE_JUDGE_BASE_URL` at a GPU endpoint, run `node evals/scripts/run_eval.mjs` (90/90) + label 15 rows in `evals/calibration/human_review_template.csv` → mark `F5` `done` → merge `feat/domain-pack-and-evals` → `main` → start `F6-hermes-eval-loop`.
2. **Option B (Merge verified code/CI/web/evals now):** Fast-forward merge `feat/domain-pack-and-evals` → `main` (keeping `F5` honestly `in_progress` until GPU/human calibration runs), then start `F6-hermes-eval-loop` spec/plan on `feat/hermes-eval-loop`.
