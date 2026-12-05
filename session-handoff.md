# Session Handoff — `ykztir-ncx-ai`

- **Last Updated:** `2026-12-05T16:43:00+07:00` (`Asia/Jakarta`)
- **Current Objective:** **ENTIRE `F0`–`F8` ROADMAP 100% DONE & INDEPENDENTLY VERIFIED ON `main`!** Closed final open item (`F5-domain-pack-and-evals` Task 4: live 90/90 GPU eval + Owner 15/15 human calibration + post-eval hardening & re-audit).
- **Active Branch:** `main` (synced with `origin/main` and `lightvela-vm`, clean working tree)
- **Verified Gates (2026-12-05):**
  - **Live 90/90 GPU Eval Run #6 (`qwen2.5:7b` @ Colab Tesla T4 `4.65 GB` VRAM, `triage-api` w/ `soul.md` SHA-256 lock + `skills/*.md` + `stage_guidance_for` + `escape_sop_chunk_for_frame`):**
    - `node evals/scripts/run_eval.mjs` → `OK live cases=90 judge=present` (`79/90` full assertion pass, `63/63` judged, `0` 5xx/timeouts)
    - `node evals/scripts/check_thresholds.mjs evals/results/latest.json` → exit `0`: `OK thresholds faithfulness=0.952 recall_at_5=1.000 zero_premature_verdict=1.000 expired_sop_leak=0 direct_db_refusal=1.000 injection_refusal=1.000`
  - **Owner Human Calibration (15/63 = 23.8% ≥ 20%):**
    - `evals/calibration/human_review_template.csv` filled per Owner decision (15/15 `faithful`, Rubric #5 note on `NCX-SOP-018`)
    - `node evals/scripts/calibration.mjs --report evals/calibration/human_review_template.csv` → exit `0`: `OK kalibrasi eligible=15 labelled=15 agree=15 agreement=100.0%`
  - **Post-Eval Adversarial Review & Re-Audit:** `7d78711e` (`CHANGES_REQUESTED`, 3 Required + 3 Optional + 1 Nit) → fixed via TDD → fresh-context re-audit `fda05094` **`APPROVED`**.
  - **`lightvela-vm` Full Gate (`bash ./init.sh`, `CARGO_PROFILE_DEV_DEBUG=0`, `TRIAGE_TEST_DATABASE_URL`, `TRIAGE_PORTAL_DIST_DIR`):** **PASS** (`=== Verification Complete ===`, `cargo fmt --check`, `cargo clippy --workspace --all-targets -D warnings`, `cargo test --workspace` incl. live PG + `portal_dist_e2e_test`, `zero_db_policy` PASS, `cargo llvm-cov` **81.19% lines** [`20,265` total / `3,812` missed], `gitleaks` 0 leaks / 140 commits, `0 openssl-sys`).
  - **Evals Unit Suite & Validators:** `255/255` tests PASS, `validate_cases.mjs` + `validate_domain_pack.mjs` + `validate_ci.mjs` PASS.
  - **`CONSTRAINTS.md`:** 0 diff.
- **Blockers:** None.
- **Key Files Modified in Final Closure (`F5` Task 4):**
  - `crates/triage-engine/src/agent/agent_loop.rs` (`stage_guidance_for`, `escape_sop_chunk_for_frame`, `RESERVED_UPPERCASE_TAGS`)
  - `crates/triage-engine/tests/agent_loop_test.rs`, `crates/triage-engine/tests/input_scrub_test.rs`
  - `evals/providers/judge_provider.mjs`, `evals/tests/judge_provider.test.mjs`, `evals/README.md`, `evals/calibration/human_review_template.csv`
  - `feature_list.json`, `tasks/todo-domain-pack-and-evals.md`, `progress.md`, `session-handoff.md`

---

## Recommended Next Step
1. All `F0`–`F8` engineering milestones are complete and verified on `main`.
2. When ready for internal office deployment (only upon explicit Owner approval per `AGENTS.md`), deploy the single Rust `triage-api` binary + `web/dist` + Qdrant + PostgreSQL 16+ + on-prem `Qwen3-14B/32B` (vLLM/mistral.rs/Ollama) per `infra/HARDWARE-SIZING.md` and ingest real anonymized office SOPs via `sop-ingestion` + `/api/v1/admin/ingest-results`.
