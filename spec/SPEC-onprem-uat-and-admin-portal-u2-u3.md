# SPEC — On-Prem UAT Readiness & OpenDesign Admin Portal U2/U3 (`F12-onprem-uat-and-admin-portal-u2-u3`)

- **Feature ID:** `F12-onprem-uat-and-admin-portal-u2-u3`
- **Status:** Draft v2 (all Gate G1 v1 findings `C1`–`C2`, `R1`–`R5`, `M1`–`M4` from `b0ca2b04` addressed — ready for Gate G1 v2 re-audit)
- **Dependencies:** `F11-u3-hermes-synthesis-durable-cache-ocr` (`main` @ `20cf776`, CI run `47572421190` 4/4 `success`)
- **Authoritative Constraints:** `CONSTRAINTS.md` (immutable), `ADR-002` (Zero Direct DB / Zero Prod Execution), `ADR-003` (100% Pure Rust backend, standalone OpenDesign intranet web portal, offline bundle, zero production deploy without explicit Owner approval)

---

## 1. Objective & Non-Goals

### Objective
Close the operational UI and UAT readiness gap after Upgrade Slices U1–U3 (`F9`–`F11`) with two additive deliverables:
1. **OpenDesign Admin Portal Tabs for U2 Feedback & U3 Durable Jobs (`web/`):**
   - Expose the already-shipped backend endpoints `GET /api/v1/admin/feedback` (U2) and `GET /api/v1/admin/jobs` + `POST /api/v1/admin/jobs/{job_id}/requeue` (U3) inside the standalone OpenDesign Admin Portal as two code-split (`React.lazy`) WCAG 2.2 AA pages: `/admin/feedback` (`Feedback User`) and `/admin/jobs` (`Antrean Job`).
2. **On-Premises UAT Deployment Package & Runbook (`infra/` + `docs/runbooks/`):**
   - Provide hardened, loopback-bound, zero-secret on-prem infrastructure templates (`infra/docker-compose.onprem.yml`, `infra/.env.onprem.example`, `infra/.env.hermes.example`, `infra/systemd/*.service`), a non-destructive UAT preflight/smoke script (`infra/scripts/onprem-uat-smoke.sh`), and a complete Indonesian UAT/Backup/Restore/Rollback runbook (`docs/runbooks/ONPREM-UAT-RUNBOOK.md`).

### Non-Goals
- **Zero production deployment** (templates and runbook only; no service installed or started in production without explicit Owner sign-off).
- Zero backend Rust schema/API changes (reuses verified U2 `GET /api/v1/admin/feedback` and U3 `GET /api/v1/admin/jobs` + `POST /api/v1/admin/jobs/{job_id}/requeue` contracts as-is).
- Zero external runtime assets, CDNs, storage/cookies, inline styles, or `dangerouslySetInnerHTML` in `web/` (preserving CSP + offline bundle + `<= 500,000 B` chunk budget).
- Zero changes to `CONSTRAINTS.md` or `C:\Users\Administrator\web`.

---

## 2. Deliverable 1 — OpenDesign Admin Portal Tabs for U2 Feedback & U3 Durable Jobs (`web/`)

### 2.1 Wire Literals, DTO Types & API Client (`web/src/lib/api/`)
- `web/src/lib/api/wire.ts`:
  - Add `DURABLE_JOB_KINDS = ["sop_freshness_audit", "knowledge_consistency_sync", "periodic_triage_report_draft", "hermes_eval_cycle"] as const;` and `export type DurableJobKind = (typeof DURABLE_JOB_KINDS)[number];`.
  - Add `DURABLE_JOB_STATUSES = ["queued", "running", "completed", "dead_letter"] as const;` and `export type DurableJobStatus = (typeof DURABLE_JOB_STATUSES)[number];`.
- `web/src/lib/api/types.ts`:
  - Re-export `DurableJobKind`, `DurableJobStatus`.
  - Add `DurableJobDto` matching `crates/triage-engine/src/jobs/mod.rs::DurableJobRecord` exactly (`job_id`, `job_kind`, `idempotency_key`, `payload: JsonValue`, `status`, `priority`, `attempts`, `max_attempts`, `run_after`, `leased_by`, `lease_expires_at`, `last_error_code`, `created_at`, `updated_at`, `finished_at`).
  - Add `DurableJobListResponse { items: DurableJobDto[]; next_cursor: string | null }`.
- `web/src/lib/api/client.ts`:
  - Existing `api.listAdminFeedback({ rating?, limit?, cursor? })` already calls `GET /api/v1/admin/feedback`.
  - Add `api.listAdminJobs({ status?, jobKind?, limit?, cursor? }): Promise<DurableJobListResponse>` calling `GET /api/v1/admin/jobs` (mapping `jobKind` → query param `job_kind`).
  - Add `api.requeueDurableJob(jobId: string): Promise<DurableJobDto>` calling `POST /api/v1/admin/jobs/{encodeURIComponent(jobId)}/requeue`.

### 2.2 Lazy Admin Page 1 — `/admin/feedback` (`web/src/features/admin/FeedbackPage.tsx`)
- Heading `<h1>Feedback User</h1>` inside `.page` (`admin.module.css`).
- Filter controls:
  - Rating `<select>` (`Semua rating`, `Membantu (helpful)`, `Kurang membantu (unhelpful)`), sending `rating` only when non-empty.
  - Refresh button (`Muat Ulang`) disabled while loading.
- Data loading & race safety:
  - Generation ref (`generation.current`) cancels stale in-flight responses when filter changes or refresh runs.
  - Cursor pagination (`Muat lebih banyak` button when `nextCursor !== null`) appends items deduplicated by `feedback_id`.
- Table (`<table className={adminStyles.table}>` with `<th scope="col">`):
  - Columns: `Rating`, `Alasan`, `Sesi / Turn`, `Catatan`, `Waktu`.
  - Renders `note` strictly as plain React text (never HTML/innerHTML).
  - Guards empty state with `!loading && items.length === 0` so initial fetch does not flash an empty row.
  - Accessible `role="alert"` error banner using `adminStyles.banner + " " + adminStyles.bannerError` (including `requestId` when present).

### 2.3 Lazy Admin Page 2 — `/admin/jobs` (`web/src/features/admin/JobsPage.tsx`)
- Heading `<h1>Antrean Job</h1>` inside `.page` (`admin.module.css`).
- Filter controls:
  - Status `<select>` (`Semua status`, `queued`, `running`, `completed`, `dead_letter`).
  - Job kind `<select>` (`Semua jenis`, `sop_freshness_audit`, `knowledge_consistency_sync`, `periodic_triage_report_draft`, `hermes_eval_cycle`).
  - Refresh button (`Muat Ulang`) disabled while loading.
- Data loading & race safety:
  - Generation ref (`generation.current`) prevents stale filter/pagination responses from clobbering newer state.
  - Cursor pagination (`Muat lebih banyak` when `nextCursor !== null`) deduplicates by `job_id`.
  - Synchronous `requeuingRef = useRef<string | null>(null)` paired with `requeuingId` state blocks same-tick double clicks.
- Table (`<th scope="col">`):
  - Columns: `Jenis Job`, `Status`, `Percobaan`, `Worker / Error`, `Kunci Idempotensi`, `Aksi`.
  - Guards empty state with `!loading && items.length === 0`.
  - Displays `{attempts} / {max_attempts}`, `leased_by` and `last_error_code` safely (never renders raw `payload` JSON in table cells).
  - For rows with `status === "dead_letter"`: renders `Antrekan Ulang` primary button with unique WCAG `aria-label={"Antrekan ulang job " + job.job_id}` and `disabled={requeuingId !== null}`.
  - Clicking `Antrekan Ulang` calls `api.requeueDurableJob(job.job_id)`:
    - On `200 OK`: removes row if active status filter is `"dead_letter"` (else replaces row with updated `queued` DTO) and sets `role="status"` banner (`adminStyles.banner + " " + adminStyles.bannerOk`).
    - On `ApiError` with `code === "REVIEW_CONFLICT"` or `code === "JOB_NOT_FOUND"`: calls `await load(null)` FIRST and THEN calls `setFailure(toFailure(error))` so the `role="alert"` banner (`adminStyles.banner + " " + adminStyles.bannerError`, including `requestId`) survives the list refresh!

### 2.4 Router & Shell Integration
- `web/src/app/router.tsx`:
  - Add lazy routes `feedback` (`FeedbackPage`) and `jobs` (`JobsPage`) under `/admin` (`AdminRoute`).
- `web/src/components/AppShell.tsx`:
  - Add `{ to: "/admin/feedback", label: "Feedback User" }` and `{ to: "/admin/jobs", label: "Antrean Job" }` to `ADMIN_LINKS` (visible strictly for `admin_sop`).

### 2.5 Acceptance Criteria (AC-1)
- `pnpm run typecheck`, `pnpm run lint` (0 warnings), `pnpm run test:cov` (`>= 80%` lines/stmts/funcs/branches per file via `web/vite.config.ts`), `pnpm run build`, `pnpm run check:bundle` (all JS chunks `<= 500,000 B`), and `pnpm run check:offline` (0 external hosts) ALL PASS.
- `user_kantor` visiting `/admin/feedback` or `/admin/jobs` receives `403 Akses Ditolak` and sees neither admin link.
- `admin_sop` can filter, paginate (deduped), and requeue `dead_letter` jobs with synchronous double-click guard and surviving `409 REVIEW_CONFLICT` / `404 JOB_NOT_FOUND` alert after refresh.

---

## 3. Deliverable 2 — On-Prem UAT Deployment Package & Hardened Runbook (`infra/` + `docs/runbooks/`)

### 3.1 `infra/docker-compose.onprem.yml`
- Pinned images only (zero `:latest`):
  - `postgres`: `postgres:16@sha256:e8a7960781a4aeb21928aa4565124f0e469bd27e0bcc4321d8b9102145312f84` (exact CI digest pin), `127.0.0.1:5432:5432`, healthcheck `pg_isready -U "$$POSTGRES_USER" -d "$$POSTGRES_DB"`, named volume `pg_data`, env vars `POSTGRES_USER`, `POSTGRES_PASSWORD:?`, `POSTGRES_DB`.
  - `qdrant`: `qdrant/qdrant:v1.20.2` (matches `infra/HARDWARE-SIZING.md` & `lightvela-vm`), `127.0.0.1:6333:6333` (HTTP snapshots & host-side `/readyz`) & `127.0.0.1:6334:6334` (gRPC), named volume `qdrant_data`. Readiness verified host-side via `GET http://127.0.0.1:6333/readyz` (no unverified container `curl` healthcheck).
- Loopback-only bindings (`127.0.0.1`), `restart: unless-stopped`, zero hardcoded secrets, zero Oracle/Siebel containers.

### 3.2 `infra/.env.onprem.example` & `infra/.env.hermes.example`
- Strict `systemd` `EnvironmentFile=` compatible syntax: `KEY=VALUE` only (zero `export`, zero `${VAR}` interpolation, zero inline `#` comments on value lines).
- Optional variables commented out (`# KEY=...`) with explicit comments documenting fail-closed startup couplings (`TRIAGE_JWT_SECRET >= 32 bytes`, `TRIAGE_SOUL_SHA256 = 64 lowercase hex`, all-or-nothing Qdrant/BGE triple with gRPC port `http://127.0.0.1:6334` vs HTTP `6333`, all-or-nothing reranker pair requiring Qdrant+BGE, `TRIAGE_MODEL_*` / `TRIAGE_FALLBACK_*` requiring `TRIAGE_MODEL_BASE_URL`).
- Least-privilege split:
  - `infra/.env.onprem.example` (`/etc/ykztir-ncx-ai/triage.env`, `0600 root:root`): all verified `TRIAGE_*` env vars from `crates/triage-engine/src/config.rs` and `crates/triage-engine/src/api/mod.rs` (used by `ykztir-triage-api.service` and `ykztir-triage-automation.service`).
  - `infra/.env.hermes.example` (`/etc/ykztir-ncx-ai/hermes.env`, `0600 root:root`): `TRIAGE_DATABASE_URL` plus ALL verified `HERMES_*` env vars from `crates/hermes-eval/src/config.rs` (`HERMES_JUDGE_BASE_URL`, `HERMES_JUDGE_MODEL`, `HERMES_REPO_ROOT`, `HERMES_BASE_REF`, `HERMES_EVALUATOR_VERSION`, `HERMES_SAMPLE_SALT`, `HERMES_PASS_SAMPLE_RATE_BPS`, `HERMES_MIN_CLUSTER_SIZE`, `HERMES_BATCH_LIMIT`, `HERMES_E1_ENABLED=false`, and commented optional `HERMES_LANGFUSE_{BASE_URL,PUBLIC_KEY,SECRET_KEY}`) — never exposing `TRIAGE_JWT_SECRET` to the Hermes daemon!
- Inert placeholders only (`<CHANGE_ME_...>`, zero high-entropy tokens, `gitleaks` 0 leaks).

### 3.3 Hardened `systemd` Unit Templates (`infra/systemd/`)
All 3 units include `After=network-online.target`, `Wants=network-online.target`, `User=ykztir`, `Group=ykztir`, `NoNewPrivileges=true`, `PrivateTmp=true`, `ProtectSystem=strict`, `ProtectHome=true`, `ProtectKernelTunables=true`, `ProtectKernelModules=true`, `ProtectControlGroups=true`, `LockPersonality=true`, `RestrictSUIDSGID=true`, `Restart=on-failure`, `RestartSec=5s` (explicitly omitting `MemoryDenyWriteExecute=true` because ONNX Runtime `fastembed`/`ort` may require JIT mappings):
- `infra/systemd/ykztir-triage-api.service`: `EnvironmentFile=/etc/ykztir-ncx-ai/triage.env`, `ExecStart=/opt/ykztir-ncx-ai/bin/triage-api`, `ReadOnlyPaths=/opt/ykztir-ncx-ai /var/lib/ykztir-ncx-ai/assets` (zero `ReadWritePaths` — `triage-api` only reads approved assets!).
- `infra/systemd/ykztir-triage-automation.service`: `EnvironmentFile=/etc/ykztir-ncx-ai/triage.env`, `ExecStart=/opt/ykztir-ncx-ai/bin/triage-automation --workflow all --interval-secs 3600`, `ReadOnlyPaths=/opt/ykztir-ncx-ai /var/lib/ykztir-ncx-ai/assets`.
- `infra/systemd/ykztir-hermes-eval.service`: `EnvironmentFile=/etc/ykztir-ncx-ai/hermes.env`, `ExecStart=/opt/ykztir-ncx-ai/bin/hermes-eval-daemon --interval-secs 3600 --lookback-hours 24`, `ReadOnlyPaths=/opt/ykztir-ncx-ai`, `ReadWritePaths=/var/lib/ykztir-ncx-ai/repo`.

### 3.4 Non-Destructive UAT Smoke Script (`infra/scripts/onprem-uat-smoke.sh`, LF)
- Strict `set -euo pipefail`, validates `BASE_URL` (default `http://127.0.0.1:8080`, requires `http://` or `https://`), uses `curl --fail --silent --show-error --max-time 15 --noproxy '*'`.
- Checks:
  1. `GET /healthz` (`200`), `GET /readyz` (`200`), `GET /app` (`200` + case-insensitive `grep -iq '^content-security-policy:'`), and optional host-side Qdrant `GET ${QDRANT_HTTP_URL:-http://127.0.0.1:6333}/readyz` when `CHECK_QDRANT=1`.
  2. Optional authenticated admin check when `UAT_ADMIN_USERNAME` and `UAT_ADMIN_PASSWORD` are supplied via environment (never CLI args, never echoed to stdout/stderr):
     - Builds login JSON safely via `python3` or `node` (zero shell interpolation/injection) and streams it to `curl --data-binary @-` (password NEVER appears in `/proc/<pid>/cmdline`!).
     - Captures BOTH `access_token` and `refresh_token` and immediately registers an `EXIT` trap that revokes `{"refresh_token": "..."}` via `POST /api/v1/auth/logout` (passing `Authorization: Bearer ...` via `curl --config -` stdin so tokens NEVER appear in `/proc/<pid>/cmdline`!).
     - Calls `GET /api/v1/admin/documents`, `GET /api/v1/admin/feedback`, `GET /api/v1/admin/jobs`, and `GET /api/v1/admin/audit/verify` passing the Bearer header exclusively via `curl --config -` stdin.
- Verified with `bash -n infra/scripts/onprem-uat-smoke.sh` (0 syntax errors).

### 3.5 Runbook (`docs/runbooks/ONPREM-UAT-RUNBOOK.md`)
Complete Indonesian operational guide covering:
1. Arsitektur on-prem & batas Zero Direct DB (`ADR-002`).
2. Build offline release binary Rust + `web/dist` (`pnpm run build` + `check:bundle` + `check:offline`).
3. Setup PostgreSQL + Qdrant (`infra/docker-compose.onprem.yml` + verifikasi `http://127.0.0.1:6333/readyz`), lock `sha256sum soul.md`, file env `0600 root:root` (`/etc/ykztir-ncx-ai/triage.env` & `/etc/ykztir-ncx-ai/hermes.env`), prasyarat `git` + kepemilikan `/var/lib/ykztir-ncx-ai/repo` (`chown -R ykztir:ykztir`), instalasi unit `systemd`, serta **provisioning awal akun UAT (`admin_sop` & `user_kantor`)** menggunakan hash `$argon2id$` (`m=19456,t=2,p=1`) tanpa password plaintext di riwayat shell.
4. Prosedur UAT Pilot 5–10 dokumen SOP MO NCX teranonimisasi: `sop-ingestion` (dengan/tanpa `--ocr-detection-model` & `--ocr-recognition-model`) → **salin `<output_dir>/assets/*` ke `/var/lib/ykztir-ncx-ai/assets/` terlebih dahulu** → bungkus envelope `{"ingest": <ingest_result.json>, "allow_version_rollback": false}` → `POST /api/v1/admin/ingest-results` → review aset → uji 4-stage triage → feedback `👍/👎` → verifikasi `/admin/feedback`, `/admin/jobs`, `/admin/audit`, `/admin/automation`, serta eksekusi `infra/scripts/onprem-uat-smoke.sh`.
5. Backup, Restore & Rollback (PostgreSQL `pg_dump --format=custom`, Qdrant HTTP `6333` snapshot API, arsip `assets_root`, **verifikasi pasca-restore `GET /api/v1/admin/audit/verify`** sesuai `infra/HARDWARE-SIZING.md`, SOP v2→v1 rollback & binary rollback).
6. Gate Persetujuan Owner (tidak ada deploy produksi tanpa sign-off tertulis Owner).

### 3.6 Acceptance Criteria (AC-2)
- `docker-compose.onprem.yml` valid YAML; zero `:latest`, semua port `127.0.0.1`, `pg_isready` parameterized via `$$POSTGRES_USER` / `$$POSTGRES_DB`, zero hardcoded secrets.
- `bash -n infra/scripts/onprem-uat-smoke.sh` PASS (LF line endings), zero secrets/tokens in curl CLI args, `EXIT` trap revokes `refresh_token`.
- `gitleaks detect --source . --redact --no-banner` PASS (0 leaks).
- Semua env var di `infra/.env.onprem.example`, `infra/.env.hermes.example`, dan `docs/runbooks/ONPREM-UAT-RUNBOOK.md` 100% cocok dengan kode Rust aktual.
- `portal_dist_e2e_test` PASS terhadap `web/dist` yang dibangun ulang dari Task 0; `CONSTRAINTS.md` 0 diff; `bash ./init.sh` & CI 4/4 `success`.
