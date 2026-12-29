# UAT Owner Walkthrough — Phase F7 (`ykztir-ncx-ai`)

- **Date:** `2026-12-29` (Asia/Jakarta)
- **Baseline Commit:** `5337933` (`main`, pushed to `origin/main`; Phase F7.1–F7.8 **LIVE on UAT `lightvela-vm`**)
- **UAT Access URL:** `http://100.125.114.51:8080/app` (or `https://100.125.114.51/app`, Tailscale-only, CPU-only 2 vCPU `lightvela-vm`)
- **Production Deploy:** **NO** (strictly UAT only, gated on Owner written sign-off)

> [!IMPORTANT]
> Wave 3c (`triage-api` SHA-256 `be21afc826eed70516dd6e5330032f0be37c3d872add51748e1982b49d477277` + F7.4 `web/dist` `397,334 B`, `19` offline files) is **LIVE on `lightvela-vm`** (`smoke 4/4`, `recall 41/41`, T10 read-only exit `0`, tightened `uat-live-eval.py 17/17 PASS`, disk `/` `46%` / `25G` free). Human curation, `120` holdout validation, `OD-1`, and Section 6 sign-off remain **Owner-only**. *(Observability note: `oracle-vm` is decommissioned / unrelated; `TRIAGE_LANGFUSE_HOST` was removed from `triage.env` and `TRIAGE_OTLP_ENDPOINT` is unset, so OTel tracing is currently a no-op — see `crates/triage-engine/src/telemetry.rs:164`.)*

---

## 1. 10-Minute Manual UAT Checklist

### A. `/app/triage` — All 7 UI/UX Ergonomics Upgrades (F7.4)

1. **Sidebar judul & waktu relatif (`SessionSidebar`):** Verify sessions show scrubbed `title` / `symptom_preview` (not raw UUID unless empty) with Indonesian relative timestamps (`Baru saja`, `N mnt lalu`, `N jam lalu`, `N hari lalu`), and searching matches title, symptom, segment, stage, and `session_id`.
2. **Stepper live, timer & preview sitasi awal (`MessageList` / `useTriageSession`):** Send a symptom and verify the 4-step progress bar (`data-step="1..4"`) tracks `turnStatus.phase` (`retrieving_sop` -> `drafting_answer` -> `verifying_grounding` -> tokens), displays an elapsed timer (`dtk`), and shows neutral SOP preview cards before tokens complete.
3. **Stage bar tanpa "Vonis" & SlotTracker ringkas (`StageProgressBar` / `SlotTracker`):** Verify stages read `1. Info Kendala -> 2. Cari SOP -> 3. Konfirmasi -> 4. Solusi Final` (no `"Vonis"`). Verify `SlotTracker` starts collapsed showing only filled slots + missing indicator, with an accessible toggle (`Rincian slot` / `Ringkas slot`, `aria-expanded`).
4. **Bar aksi cepat `CONFIRM` & highlight `VERDICT` (`TriageWorkspacePage`):** At `CONFIRM`, verify quick-action buttons (`Ya, sesuai — Buat Solusi Final` and `Koreksi Gejala / Tambah Detail` focusing composer without auto-submit). Verify `Buat Handover Note` has a tooltip (`title` + `aria-describedby`) while disabled and highlights at `VERDICT`.
5. **Pill verifikasi sitasi tunggal (`CitationCardList`):** Verify pill shows `"Terverifikasi"` **only** when server `grounding_status === "verified"` (not streaming, not partial, no late `GROUNDING_UNVERIFIED`). Neutral `"Referensi SOP · Memverifikasi..."` while streaming, `"Referensi SOP"` for `not_evaluated`/legacy/partial, and `"Perlu tinjauan manual"` for `unverified`. Verify `doc_id` and `content_sha256` live inside collapsible `Detail Teknis / Audit`.
6. **Counter composer 70% & badge Paste Log (`ChatComposer` / `PasteLogDrawer`):** Verify the byte counter is hidden below `70%` of `MESSAGE_MAX_BYTES`, appears as `KB · %` at `>= 70%`, and attaching logs shows `Log terlampir · N baris` inline inside the composer toolbar.
7. **Kesiapan mobile & aksesibilitas:** Resize to `390x844` and confirm zero horizontal overflow and keyboard focus visibility.

### B. `/app/admin/*` — All 9 Admin Routes & Orientation (F7.4 + F7.3)

Verify friendly role badges (`Admin SOP` / `User Kantor`), separate primary `Audit Log` link, live pending badges on `Review Aset` and `SOP-Gap` (`GET /api/v1/admin/pending-counts`), and breadcrumb + 1-sentence purpose header (`AdminPageHeader`) on all 9 routes:

1. `/app/admin/documents` — Document registry, segment/source filters, archive confirmation, similarity check.
2. `/app/admin/assets` — Pending screenshot queue. `AssetsReviewPage.tsx:191-247` exposes UI controls for **status review** (`pending_review`/`approved`/`rejected`/all), **sort** (`default` / `priority`), **Doc ID**, and **Sertakan dokumen arsip**, plus Top-SOP pending priority chips from `doc_priority_summary` (`:248-265`). `segment` filtering is **API-level only** (`AssetListParams.segment` on `GET /api/v1/admin/assets`); this page has **no** `segment` control.
3. `/app/admin/gaps` — SOP-Gap backlog and status filtering.
4. `/app/admin/audit` — Hash-chain audit log and range verification (`first_broken_seq: null`).
5. `/app/admin/automation` — Memory health, F8 runs/approvals, F6 skill proposals.
6. `/app/admin/feedback` — Operator helpful/unhelpful feedback pagination and rating filter.
7. `/app/admin/jobs` — Background durable jobs queue and dead-letter requeue.
8. `/app/admin/board` — Kanban board (7 columns / 5-column view toggle, card drawer, AI assistant pane).
9. `/app/admin/workflows` — Workflow canvas, node config forms, run inspection, and approval resume.

---

## 2. Honest Before vs After Summary

| Area | Before | After | Evidence Status |
| :--- | :--- | :--- | :--- |
| **RAG Recall@5 (Track B UAT calibration `0.41/0.33/3.0`)** | `40/41` (`NCX-SOP-009` missed, MRR@5 `0.963415`) | **`41/41`** (`NCX-SOP-009` & `NCX-SOP-031` rank `1`, MRR@5 `0.987805`, `corpus_mismatch_count=0`) | **Prior Slice Receipt** (`F7.1` Cycle 7, `/root/gate-f71-c7/recall-summary.json`, AGY R6 `APPROVED`). Pure code defaults (`0.55/0.45/3.0`) unchanged (`33/41`; see `OD-1`). |
| **Deterministic Verifier Fast-Path (F7.2)** | Critic LLM called on every draft segment | Deterministic Branch 1a/1b + opt-in positive-allowlist Branch 3 (default OFF); warm `--release` check **`0.221 ms`** (`221 µs < 5 ms`) | **Prior Slice Receipt** (`F7.2` Fix 3, `/root/gate-f72-fix3/`, Codex R4 `APPROVED`). Smart router bypass unit-verified. |
| **Backend UX API Support (F7.3)** | No `title`/`symptom_preview`, no single persistent `grounding_status`, no pending counts or priority asset sort | Added scrubbed `title`/`symptom_preview`, single server `grounding_status` across SSE `done` & reload, `GET /api/v1/admin/pending-counts`, and `GET /api/v1/admin/assets?sort=priority&segment=...` | **Prior Slice Receipt** (`F7.3` Fix 1, `/root/gate-f73-fix1/`, Codex R2 `APPROVED`). Formatted workspace `llvm-cov` lines **`85.87%`** (`41,755/48,625`, `855` passed pre-fix1; `154` targeted fix1 tests passed). |
| **Web Portal 7 UI/UX Upgrades (F7.4)** | Raw UUID sidebar, broken live stepper, `"Vonis"` labels, hidden citations, always-on counter, raw role strings | All 7 UX upgrades + shared `AdminPageHeader` on 9 admin routes; bundle **`397,334 B`** (`< 500,000 B`), offline check clean (`19` files) | **Observed (this run).** Vitest **`351/351`** (`96.69%` Stmts/Lines, `90.4%` Branch, `97.86%` Funcs), `typecheck` `0`, `lint` `0`; the `run-isolated-e2e.test.mjs` `8/8` figure is the **historical F7.5 baseline** (see the `F76-06` closure row below). Bundle/offline from **Prior Slice Receipt** (`/root/f74-web-stage/`). |
| **Evals, Validators, Training & Security (this run)** | — | `evals` **`381/381`**, all `6` validators exit `0` (`overlap=0`), `pytest --import-mode=importlib` **`123 passed, 28 subtests`**, `100x` `2/2` holds, `gitleaks` git **`0` leaks** | **Observed (this run).** The `gitleaks --no-git` exit **`1`** (1 synthetic fixture constant `SYNTHETIC_JWT_SECRET` in `web/scripts/run-isolated-e2e.test.mjs:10`) is the **historical F7.5 baseline** and is superseded by the `F76-06` closure: `f76-reaudit-astra-high.md` confirms `F76-06` **Closed**, `node --test` `10/10` pass, and **both** `gitleaks` git and `--no-git` exit **`0`** / `no leaks found`. |
| **F76-06 closure (fixture constant)** | `gitleaks --no-git` exit `1` (`SYNTHETIC_JWT_SECRET` literal) | Runtime-random 24-byte hex fixture (48 chars ≥ 32 bytes) in `run-isolated-e2e.test.mjs`; length/negative assertions preserved | **Closed** — `f76-reaudit-astra-high.md` (T24, T169/327-332): `node --test` **`10/10`** pass, `gitleaks` git (`325` commits) and `--no-git` (`79.08 MB`) both exit **`0`**, `no leaks found`. Engineering work — **no scanner exception and no Owner action required**. |
| **Historical P4 Live 6-Turn Baseline (separate)** | `Q8_0` P3: `772.7 s` | `RAFT Q4_K_M` P4: **`481.2 s`** (`-37.7%`, pre-F7 binary) | **Historical Baseline (pre-F7).** Strictly kept separate from matched F7.5 live runs. |
| **Live F7.2/F7.5 Matched Profiling (`AC-F7-07`)** | Not run on F7 candidate | Not yet run | **Blocked / Pending Owner** — `blocked — Owner decision (E2E_PERF_USERS not provided)` (4 distinct usernames required). |
| **Live P5 Compaction Probe (`p5_compaction_16turn_probe.mjs`)** | Not run on F7 candidate | Not yet run | **Blocked / Pending Owner** — requires `E2E_BASE_URL` **+ both user credentials (`E2E_USER_USERNAME`/`E2E_USER_PASSWORD`) AND admin credentials (`E2E_ADMIN_USERNAME`/`E2E_ADMIN_PASSWORD`)** (`p5_compaction_16turn_probe.mjs:21-23,794-800`) **and two reviewed same-segment active SOP topics** via `--topics-file <reviewed.json>` (`:25,394`). Pass = `mode == "live"`, `metrics.turns_completed == 18`, all 6 gates `true`, top-level `passed == true`. Note: the historical `"16-turn"` label denotes **18 actual turns** (`A:1–6 → B:7–12 → A:13–18`). |
| **Seeded Isolated Playwright E2E (`e2e:isolated`)** | Not run against isolated live stores | Guard unit tests `8/8` pass (**historical F7.5 baseline**); the `F76-06`-era rerun reports `node --test` **`10/10`** (`f76-reaudit-astra-high.md`); live run pending | **Blocked / Pending Owner** — `blocked — isolated Qdrant/PG endpoint unavailable`. |
| **Read-Only Langfuse HTTP GET** | Phase O1 verified `50` observations / `13` traces (historical) | **Decommissioned** (`oracle-vm` unrelated; `TRIAGE_LANGFUSE_HOST` removed from `triage.env`) | **No-Op (OFF)** — `TRIAGE_OTLP_ENDPOINT` is unset (`telemetry.rs:164`); pick a new self-hosted local OTel target before prod. |

---

## 3. 1-Click Colab `ops_real` Zero-Login-Prompt Guide

**Status: `ready, unverified`** (no GPU execution performed in this session).

1. **Create a persistent browser profile once** (outside the repo):
   - Via Orca: `orca tab profile create` then launch with `--profile colab`.
   - Or Chromium: `--user-data-dir="%LOCALAPPDATA%\ykztir-colab-profile"`.
2. **Sign into Google once** and optionally store `HF_TOKEN` in **Colab Secrets** (read optionally; never printed).
3. **Run notebooks with `AUTO_MOUNT_DRIVE = False`** and `INCLUDE_OPS_REAL = True`, verifying `PINNED_REF = "2f9bd7e3092ce37f27f2793bbbe560b20d1fdde7"` *(update only when deliberately re-pinning notebooks to a newer commit after SOP curation + holdout validation)*:
   - `training/colab/raft_unsloth_qwen3_1_7b_gguf.ipynb` -> `/content/exports/mo-ncx-qwen3-1.7b-raft/` + `.sha256`
   - `training/colab/stage2_unsloth_sft_grpo_qwen3.ipynb` -> `/content/exports/mo-ncx-qwen3-grpo-run2-lora.zip` + `.sha256`
   - `training/colab/finetune_bgem3_flagembedding_onnx.ipynb` -> `/content/exports/bge-m3-mo-ncx-onnx-int8.tar.gz` + `.sha256` + `bgem3_eval_comparison.json`
4. **Verify checksums** against each `.sha256` companion file before downloading and deleting the Colab runtime. Full before/after procedure: [COLAB-BEFORE-AFTER-RUNBOOK.md](../runbooks/COLAB-BEFORE-AFTER-RUNBOOK.md).

---

## 4. Owner Action List

1. **`OD-1` — Ratify Track B calibration contract:** Confirm whether `AC-F7-02` `41/41` stands on deployed Track B UAT calibration (`0.41/0.33/3.0`) with pure code defaults (`0.55/0.45/3.0`, `33/41`) preserved as informational, or request engineering the remaining 8 default-threshold cases.
2. **`OWNER DECISION #3` — Provide `E2E_PERF_USERS`:** Supply 4 distinct username/password pairs for matched live `p2_13_perf_profile.mjs` profiling (`AC-F7-07`).
3. **Provide isolated Qdrant/PG endpoint for `e2e:isolated`:** the runner validates a graded set of inputs (`web/scripts/run-isolated-e2e.mjs`). A partial set fails closed and cannot produce a receipt.
   - **Mandatory:** `E2E_BASE_URL`; `E2E_ISOLATED_DB_URL` (DB name must match the disposable marker `/(?:^|[_-])(e2e|disposable)(?:[_-]|$)/i` — `:30,600,1799,1849,2181`); `E2E_ISOLATED_QDRANT_URL` (gRPC); `E2E_APPROVED_ORIGINS`; `E2E_APPROVED_DB_HOSTS`; `E2E_APPROVED_QDRANT_HOSTS`; `E2E_JWT_SECRET` (>= 32 trimmed bytes); `E2E_DISPOSABLE_STORES=1` (mandatory; run-owned disposable stores only); `E2E_PROVISION_DISPOSABLE_QDRANT=1` (mandatory for every successful run; exclusive disposable ownership requires creating a missing HTTP-404 collection — `:845,1908,1933,1938,2483`); `E2E_BGE_MODEL_PATH`; `E2E_BGE_TOKENIZER_DIR` (both required, else the retrieval stack is a no-op); `E2E_CANDIDATE_BIN` (candidate `triage-api`, must exist on disk); `E2E_DIST_DIR` (`web/dist`, must exist on disk).
   - **Conditional:** `E2E_BIND_ADDR` — required when `E2E_BASE_URL` uses a hostname instead of a literal IP (`parseBindAddr` at `:454`); `E2E_ALLOW_LOOPBACK=1` — required for loopback addresses (`assertLoopbackAllowed` at `:207`).
   - **Optional:** `E2E_ISOLATED_QDRANT_HTTP_URL` — defaults to the gRPC origin if omitted; when set, must use the **same scheme**, the **exact same resolved IP set**, and either **equal ports OR the standard `6334` (gRPC) / `6333` (REST) pair** (arbitrary port pairs and scheme mismatches fail closed — `:35-36,762-766`); `E2E_SEEDED_PROMPT` — optional real SSE turn smoke; `E2E_ASSETS_ROOT` / `E2E_ASSETS_DIR` — optional asset-root override (`:785-790`, child env mapping `:832,2480`); `E2E_LIVE_UAT_URL` / `E2E_LIVE_UAT_HOSTS` / `E2E_LIVE_UAT_ALIASES` — live UAT denylist guard inputs (`buildLiveHostSet` at `:356`).

   With the mandatory set (plus any applicable conditional inputs) supplied, live seeded Playwright + axe checks can run at `1280px` & `390px`.
4. **UAT live deploy on `lightvela-vm` (DONE — Wave 3c `be21afc8...`):** Binary/dist swapped and verified live (`17/17`, `smoke 4/4`, `recall 41/41`, `6/6` services `active`, disk `/` `46%` / `25G` free). No further deploy required to begin Owner manual UAT.
5. **Refresh the read-only Top-20 before curation:** re-run the read-only curation accelerator (`infra/scripts/reconcile-t10-assets.{sh,sql}`, Query #7 Top-20 active SOP documents by `pending_review` count) on staging/VM so the Owner's curation list is current (`SPEC-F7:373`). Curation itself stays human: `2,908` `pending_review` SOP screenshots, with `docs/runbooks/UAT-SIGNOFF-CHECKLIST.md:42-43` kept unchecked until done.
6. **Document review:** Owner/SME review of the 12 anonymized `KB-OPS-*` runbook docs and the `KB-OPS-05` v3 advisory wording before any curation sprint.
7. **Production CA / GPU decisions:** approve or defer the production CA certificate and GPU hosting decision for the `ops_real` Colab training run (notebooks currently `ready, unverified`; `probe4`/`kb-ops-07` re-verification pending).
8. **Human validation of `120` holdout cases** (`evals/holdout_dataset/cases.yaml`, currently `human_validated: false` on all 120).
9. **Sign Section 6 of `docs/runbooks/UAT-SIGNOFF-CHECKLIST.md`:** `Section 6` (lines `81-87`, `MO NCX Engineer (UAT)`, `Admin SOP Lead`, `System Owner`) remains **blank** and must stay blank until go-live; no mass approval, production authorization or sign-off is implied by this walkthrough.
10. **Self-hosted observability target (replaces decommissioned `oracle-vm` Langfuse):** `oracle-vm` is unrelated to `ykztir-ncx-ai`, stale `TRIAGE_LANGFUSE_HOST` has been removed from `triage.env`, and `TRIAGE_OTLP_ENDPOINT` is unset (`telemetry.rs:164` → OTel no-op). Choose a separate self-hosted local OTel/trace backend before production.

> [!NOTE]
> **Removed from this list:** the former item *"Triage `gitleaks --no-git` synthetic fixture constant"* — **`F76-06` is closed engineering work** (`f76-reaudit-astra-high.md`: `node --test` `10/10`, both `gitleaks` scans exit `0`, `no leaks found`). No scanner exception and no Owner action is required.
>
> **`F76-01`..`F76-07` are `APPROVED` (`0C/0H/0M/1L/1I`)** per `C:/Users/Administrator/.orca-pipeline/f7/f76-r5-reaudit-astra-high.md`.
>
> **Wave 3 → Wave 3b → Wave 3c resolution (`2026-12-28`, `f77-uat-deploy-report.md` & `f78-uat-deploy-report.md`):** Wave 3 initially caught a pre-existing EBIS `GROUNDING_UNVERIFIED` condition (`14/17`) and rolled back cleanly. **F7.7** (Astra High R4 `APPROVED` `0C/0H/0M/0L/1I`) resolved the root causes (reject logging, bounded dedup, Turn-1→Turn-2 anti-poisoning, shared HTTP+MCP handover, `ERROR-PLAYBOOK.md`) and deployed **Wave 3b `17/17`**. **F7.8** (Astra High R2 `APPROVED` `0C/0H/0M/2L/0I`) added write-side `ERR-002` dedup with shared `normalize_edge_fact`, ascending `edge_id` locking, and tightened fail-closed `uat-live-eval.py`, and deployed **Wave 3c `17/17`** (`triage-api` `be21afc8...`, `active_total 239->164`, disk `/` `46%` / `25G` free).
