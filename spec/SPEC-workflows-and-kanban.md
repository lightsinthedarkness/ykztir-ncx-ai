# SPEC — Visual Workflow Builder & Unified Operations Kanban (`F15-workflows-and-kanban`)

- **Feature ID:** `F15-workflows-and-kanban`
- **Status:** Implemented (`F15-workflows-and-kanban` done @ `3f0d821`; extended by Wave 4 `0015`–`0016` & Phase 3B `0017`; historical note: Gate G1 adversarial audit complete — `R1`–`R6` & `M1` closed before Task 0)
- **Branch:** `feat/F15-workflows-and-kanban`
- **Dependencies:** `F14-pre-uat-rc3-closure` (`main` @ `3b485d7`, tag `v1.0.0-uat-rc3`)
- **Authoritative Constraints:** `CONSTRAINTS.md` (immutable), `ADR-002` (Zero Direct DB / Zero Prod Execution), `ADR-003` (100% Pure Rust backend, standalone OpenDesign intranet web portal, strict CSP `style-src 'self'`, offline bundle, `<= 500,000 B` per JS chunk)

---

## 1. Objective & Non-Goals

### Objective
Extend the `ykztir-ncx-ai` self-hosted automation platform with two tightly integrated, air-gapped on-prem operational capabilities designed to scale to many concurrent automations without flooding human operators:

1. **Built-in Visual Workflow Builder & Pure Rust DAG Execution Engine (`/admin/workflows`):**
   - Visual node-and-edge DAG editor inside the standalone OpenDesign Web Portal (modeled on `xyflow/xyflow` node/edge schema) backed by a 100% Pure Rust DAG execution engine in `crates/triage-engine`.
   - Durable execution through the existing PostgreSQL `FOR UPDATE SKIP LOCKED` job queue (`durable_jobs`, `job_kind = 'workflow_run'`), supporting manual runs, scheduled daemon runs, conditional branching, local LLM summarization, human approval pauses, Kanban card emission, and SSRF-pinned internal webhooks.
2. **Unified Operations Kanban Board (`/admin/board`):**
   - Dedicated PostgreSQL-backed Kanban board (`kanban_cards`) separating **high-volume machine execution logs** (`/admin/workflows` & `/admin/jobs`) from **human-actionable work items** across 5 columns: `Backlog`, `In Progress`, `Awaiting Approval`, `Blocked / Failed`, and `Done`.
   - Two-way workflow synergy: DAG nodes (`create_kanban_card`, `human_approval_gate`) and dead-letter escalations create/update cards automatically; approving/moving a workflow-gated card out of `Awaiting Approval` resumes or rejects the paused DAG run atomically with full SHA-256 hash-chain audit logging.

### Non-Goals
- **Zero Direct DB / Zero Prod Execution (`ADR-002`):** No SQL query nodes, no Oracle 12c drivers, no SSH/shell/code-execution nodes, no arbitrary JavaScript/Python expression `eval()`. Every node kind belongs to a static closed Rust whitelist.
- **No external runtime sidecars or SaaS connectors:** No external n8n/Redis/Python containers required; 100% Pure Rust single-workspace backend + offline React/Vite bundle.
- **No weakening of `PORTAL_CSP` (`style-src 'self'`):** Never add `'unsafe-inline'` or `'unsafe-eval'` to CSP. Never weaken `CONSTRAINTS.md`, `web/scripts/check-chunk-size.mjs` (`500,000 B`), or `web/scripts/check-offline-bundle.mjs`.
- **No production deployment** without explicit Owner approval.

---

## 2. Database Schema (`0014_workflows_and_kanban.sql`)

Additive migration compatible with both owner (`triage`) via `triage-api --migrate-only` and least-privilege runtime role (`triage_app`):

1. **Extend `durable_jobs.job_kind` CHECK constraint:**
   - Inside an idempotent PostgreSQL `DO $$` block, locate and drop the existing `job_kind` check constraint on `durable_jobs` (via `pg_constraint` matching `conrelid = 'durable_jobs'::regclass AND contype = 'c' AND pg_get_constraintdef(oid) LIKE '%job_kind%'`) and add `durable_jobs_job_kind_check` allowing:
     `'sop_freshness_audit'`, `'knowledge_consistency_sync'`, `'periodic_triage_report_draft'`, `'hermes_eval_cycle'`, `'workflow_run'`.
2. **Table `workflows`:**
   - `workflow_id UUID PRIMARY KEY`
   - `name TEXT NOT NULL CHECK (char_length(name) BETWEEN 1 AND 128)`
   - `description TEXT NOT NULL DEFAULT '' CHECK (char_length(description) <= 1000)`
   - `is_active BOOLEAN NOT NULL DEFAULT FALSE`
   - `trigger_kind TEXT NOT NULL CHECK (trigger_kind IN ('manual_trigger', 'schedule_trigger'))`
   - `schedule_interval_secs INTEGER NULL CHECK (schedule_interval_secs IS NULL OR schedule_interval_secs BETWEEN 300 AND 604800)`
   - `graph_json JSONB NOT NULL` (stores validated `{ nodes: [...], edges: [...] }` in `xyflow`-compatible JSON shape)
   - `version INTEGER NOT NULL DEFAULT 1 CHECK (version >= 1)`
   - `created_by UUID NULL REFERENCES users(user_id) ON DELETE SET NULL`
   - `updated_by UUID NULL REFERENCES users(user_id) ON DELETE SET NULL`
   - `created_at TIMESTAMPTZ NOT NULL DEFAULT now()`
   - `updated_at TIMESTAMPTZ NOT NULL DEFAULT now()`
   - `archived_at TIMESTAMPTZ NULL`
3. **Table `workflow_runs`:**
   - `run_id UUID PRIMARY KEY`
   - `workflow_id UUID NOT NULL REFERENCES workflows(workflow_id) ON DELETE RESTRICT`
   - `workflow_version INTEGER NOT NULL CHECK (workflow_version >= 1)`
   - `graph_snapshot JSONB NOT NULL` *(immutable frozen copy of the validated `WorkflowGraph` at run start — prevents version drift if the workflow is edited or archived while paused at `waiting_approval`)*
   - `trigger_source TEXT NOT NULL CHECK (trigger_source IN ('manual_admin', 'scheduled_daemon', 'kanban_resume'))`
   - `status TEXT NOT NULL CHECK (status IN ('queued', 'running', 'waiting_approval', 'completed', 'failed', 'rejected'))`
   - `triggered_by UUID NULL REFERENCES users(user_id) ON DELETE SET NULL`
   - `durable_job_id UUID NULL REFERENCES durable_jobs(job_id) ON DELETE SET NULL`
   - `paused_node_id TEXT NULL CHECK (paused_node_id IS NULL OR char_length(paused_node_id) BETWEEN 1 AND 64)`
   - `summary TEXT NOT NULL DEFAULT '' CHECK (char_length(summary) <= 2000)`
   - `error_code TEXT NULL CHECK (error_code IS NULL OR char_length(error_code) <= 64)`
   - `started_at TIMESTAMPTZ NULL`
   - `finished_at TIMESTAMPTZ NULL`
   - `created_at TIMESTAMPTZ NOT NULL DEFAULT now()`
   - `updated_at TIMESTAMPTZ NOT NULL DEFAULT now()`
4. **Table `workflow_node_runs`:**
   - `node_run_id UUID PRIMARY KEY`
   - `run_id UUID NOT NULL REFERENCES workflow_runs(run_id) ON DELETE CASCADE`
   - `node_id TEXT NOT NULL CHECK (char_length(node_id) BETWEEN 1 AND 64)`
   - `node_kind TEXT NOT NULL CHECK (char_length(node_kind) BETWEEN 1 AND 64)`
   - `status TEXT NOT NULL CHECK (status IN ('pending', 'running', 'waiting_approval', 'completed', 'skipped', 'failed'))`
   - `output_json JSONB NOT NULL DEFAULT '{}'::jsonb`
   - `error_code TEXT NULL CHECK (error_code IS NULL OR char_length(error_code) <= 64)`
   - `started_at TIMESTAMPTZ NULL`
   - `finished_at TIMESTAMPTZ NULL`
   - `UNIQUE (run_id, node_id)`
5. **Table `kanban_cards`:**
   - `card_id UUID PRIMARY KEY`
   - `title TEXT NOT NULL CHECK (char_length(title) BETWEEN 1 AND 200)`
   - `description TEXT NOT NULL DEFAULT '' CHECK (char_length(description) <= 4000)`
   - `column_status TEXT NOT NULL CHECK (column_status IN ('backlog', 'in_progress', 'awaiting_approval', 'blocked_failed', 'done'))`
   - `position INTEGER NOT NULL DEFAULT 0 CHECK (position >= 0)`
   - `priority TEXT NOT NULL DEFAULT 'medium' CHECK (priority IN ('low', 'medium', 'high', 'urgent'))`
   - `card_kind TEXT NOT NULL DEFAULT 'manual' CHECK (card_kind IN ('workflow_task', 'sop_gap', 'approval', 'dead_letter', 'manual'))`
   - `workflow_id UUID NULL REFERENCES workflows(workflow_id) ON DELETE SET NULL`
   - `workflow_run_id UUID NULL REFERENCES workflow_runs(run_id) ON DELETE SET NULL`
   - `workflow_node_id TEXT NULL CHECK (workflow_node_id IS NULL OR char_length(workflow_node_id) BETWEEN 1 AND 64)`
   - `linked_gap_id UUID NULL`
   - `linked_job_id UUID NULL REFERENCES durable_jobs(job_id) ON DELETE SET NULL`
   - `assignee_user_id UUID NULL REFERENCES users(user_id) ON DELETE SET NULL`
   - `created_by UUID NULL REFERENCES users(user_id) ON DELETE SET NULL`
   - `review_note TEXT NULL CHECK (review_note IS NULL OR char_length(review_note) <= 1000)`
   - `archived_at TIMESTAMPTZ NULL`
   - `created_at TIMESTAMPTZ NOT NULL DEFAULT now()`
   - `updated_at TIMESTAMPTZ NOT NULL DEFAULT now()`
6. **Indexes & Least-Privilege Grants:**
   - `idx_workflows_active_schedule ON workflows (is_active, trigger_kind) WHERE archived_at IS NULL`
   - `idx_workflows_page ON workflows (updated_at DESC, workflow_id DESC)`
   - `idx_workflow_runs_page ON workflow_runs (created_at DESC, run_id DESC)`
   - `idx_workflow_runs_workflow ON workflow_runs (workflow_id, created_at DESC, run_id DESC)`
   - `idx_kanban_cards_board ON kanban_cards (updated_at DESC, card_id DESC) WHERE archived_at IS NULL` *(matches 2-tuple `db::PageCursor` `(updated_at DESC, card_id DESC)`; optional filtered index on `(column_status, updated_at DESC, card_id DESC) WHERE archived_at IS NULL`)*
   - `idx_kanban_cards_workflow_node_unique ON kanban_cards (workflow_run_id, workflow_node_id) WHERE workflow_run_id IS NOT NULL AND workflow_node_id IS NOT NULL`
   - `idx_kanban_cards_dead_letter_unique ON kanban_cards (linked_job_id) WHERE linked_job_id IS NOT NULL AND card_kind = 'dead_letter'`
   - Conditional `DO $$` grant `SELECT, INSERT, UPDATE, DELETE` on all 4 new tables to `triage_app` if role `triage_app` exists.
7. Update `MIGRATOR` doc comment in `crates/triage-engine/src/lib.rs` to reflect `0001..=0014`.

---

## 3. Pure Rust DAG Workflow Engine (`crates/triage-engine/src/workflows/`)

### 3.1 Graph Schema & Static Validation (`graph.rs`)
- **Bounds:**
  - `MAX_WORKFLOW_NODES = 50`, `MAX_WORKFLOW_EDGES = 100`, `MAX_WORKFLOW_GRAPH_BYTES = 131_072` (128 KiB), `MAX_NODE_OUTPUT_BYTES = 32_768` (32 KiB).
  - Node ID regex/validator: ASCII `[a-zA-Z0-9_-]`, length `1..=64`.
  - Edge `condition_branch`: `"always"` (default) | `"true"` | `"false"`.
- **Static Whitelist (`WorkflowNodeKind` — 10 closed non-DB variants):**
  1. `manual_trigger` (root trigger; no incoming edges)
  2. `schedule_trigger` (root trigger; `interval_secs` `300..=604800`, default `3600`; no incoming edges)
  3. `sop_freshness_audit` (`stale_days` `1..=3650`, default `180`)
  4. `knowledge_consistency_sync` (no required config)
  5. `periodic_triage_report_draft` (no required config)
  6. `condition_branch` (`source_node_id`, `field_path` `[a-zA-Z0-9_.]` max 4 segments, `operator` in `eq | neq | gt | gte | lt | lte | contains | non_empty`, `compare_value: Option<serde_json::Value>`)
  7. `local_ai_summarize` (`source_node_id`, `instruction` `1..=1000` chars, `max_tokens` `64..=1024` default `512`)
  8. `human_approval_gate` (`title` `1..=200` chars, `description` `0..=2000` chars, `priority` default `high`)
  9. `create_kanban_card` (`title` `1..=200` chars, `description` `0..=2000` chars, `column_status` in `backlog | in_progress | awaiting_approval | blocked_failed`, `priority`, `card_kind` in `workflow_task | sop_gap | approval | dead_letter`)
  10. `internal_webhook` (`url` strictly validated against `TRIAGE_WORKFLOW_WEBHOOK_ALLOWLIST`, `source_node_id` optional)
- **Structural Validation Rules (returns `400 INVALID_ARGUMENT` on violation):**
  - At least 1 node; no duplicate node IDs or edge IDs; all edge endpoints exist; no self-loops; no duplicate `(source, target, condition_branch)`.
  - **Exactly 1 trigger root node** (`manual_trigger` or `schedule_trigger`) with in-degree `0`; no non-trigger node may have in-degree `0`.
  - **Kahn's topological sort** must visit all `N` nodes (rejects any cycle).
  - At most `MAX_APPROVAL_GATES_PER_WORKFLOW = 5` `human_approval_gate` nodes per workflow.
  - Every `condition_branch` edge with `"true"` or `"false"` must originate from a `condition_branch` node.
  - **Strict Upstream Ancestor Check:** Any node config referencing `source_node_id` (`condition_branch`, `local_ai_summarize`, `internal_webhook`) MUST reference a node ID that is a strict upstream ancestor of the current node in the DAG (prevents dangling references to parallel or downstream nodes).
  - All string config fields (`name`, `description`, `title`, `instruction`) are scrubbed via `sop_core::scrub_secrets` before persistence.

### 3.2 Deterministic DAG Executor (`executor.rs`)
- Executes nodes in deterministic topological order (`Kahn` tie-broken by `node_id` ascending).
- Tracks `HashMap<String, serde_json::Value>` of scrubbed node outputs persisted in `workflow_node_runs`.
- **Branching & Skipping:** A non-root node runs iff at least one incoming edge is active (source node `Completed` AND edge `condition_branch` matches `"always"` or the source `condition_branch` node's `"true"`/`"false"` result). Otherwise the node is marked `Skipped`.
- **Node Semantics:**
  - `sop_freshness_audit` / `knowledge_consistency_sync` / `periodic_triage_report_draft`: delegates directly to existing `AutomationService::trigger_workflow` (zero code duplication, preserves `ADR-002`).
  - `condition_branch`: pure safe JSON path lookup + typed comparison (no scripting engine, no `eval`).
  - `local_ai_summarize`: wraps scrubbed upstream output inside `<untrusted_workflow_input>...</untrusted_workflow_input>`, calls local `ModelProvider::complete` with `enable_thinking: Some(false)` and `max_tokens <= 1024`, scrubs output before storing. If no `ModelProvider` is wired (e.g., daemon without LLM config), fails node cleanly with `DEPENDENCY_UNAVAILABLE`.
  - `human_approval_gate`: marks node `waiting_approval`, sets run `status = waiting_approval`, `paused_node_id = Some(node_id)`, idempotently creates a Kanban card in `awaiting_approval` (`card_kind = 'approval'`, linked to `(run_id, node_id)`), and stops further execution until resumed.
  - `create_kanban_card`: interpolates safe `{{summary}}` / `{{run_id}}` tokens from upstream output (plain text, scrubbed, capped), idempotently creates card via `KanbanRepository`.
  - `internal_webhook`: **fail-closed by default** — parses both `TRIAGE_WORKFLOW_WEBHOOK_ALLOWLIST` entries and target `url` via `reqwest::Url::parse`, rejects any URL containing `username`/`password`, requires an **exact `(scheme, lowercased_host, port_or_known_default)` origin tuple match** (never naive string prefix matching), and builds the client via `http_client::build_pinned_private_client` (`is_allowed_private_ip` + DNS `.resolve_to_addrs(...)` pinning + `no_proxy()` + `redirect::Policy::none()` + `10s` timeout + IMDS blocked + `64 KiB` bounded response read). When allowlist is empty or origin does not match, fails cleanly with `TOOL_NOT_ALLOWED`. Sends scrubbed JSON payload with zero env credentials injected.
- **Resume Flow & Lock Ordering (`resume_run` — Zero AB-BA Deadlock):**
  - **Global lock order:** ALWAYS acquire `SELECT ... FOR UPDATE` on `workflow_runs` FIRST, then update `kanban_cards` SECOND. Every execution and resume reads strictly from immutable `run.graph_snapshot` (never mutating `workflows.graph_json`).
  - Only valid when `run.status == WaitingApproval` (else `409 REVIEW_CONFLICT`).
  - On `decision == Approve`: marks paused `human_approval_gate` node `Completed` (with `{ decision: "approved", review_note }`), moves linked Kanban card to `done` (storing `review_note`), sets run `Running`, and resumes topological execution of remaining unexecuted nodes (reloading prior `Completed`/`Skipped` node outputs from `workflow_node_runs`). If execution hits a subsequent `human_approval_gate` node (multi-gate DAG), it cleanly pauses at that next gate (`status = waiting_approval`, `paused_node_id = Some(next_gate_id)`) and creates that gate's Kanban card.
  - On `decision == Reject`: marks paused node `Failed` (`error_code = "REJECTED_BY_ADMIN"`), marks run `Rejected`, moves linked Kanban card to `blocked_failed` (storing `review_note`), and marks remaining downstream nodes `Skipped`.
- **Daemon Integration (`triage-automation.rs`):**
  - When `--workflow all` (default) or `--workflow workflow_run`, includes `DurableJobKind::WorkflowRun` in `allowed_kinds`, queries active `schedule_trigger` workflows from `workflows`, and enqueues `wf:<workflow_id>:<bucket>` (`bucket = now / schedule_interval_secs`) if not already terminal/active.
  - `local_ai_summarize` inside `triage-automation` uses an optional `ModelProvider` only if `TRIAGE_MODEL_BASE_URL` is configured (no JWT secret required); otherwise fails that node cleanly with `DEPENDENCY_UNAVAILABLE`.
  - When `job_repo.fail(...)` exhausts retries (`claimed.attempts >= claimed.max_attempts`, transitioning to `dead_letter`), idempotently creates a Kanban card in `blocked_failed` (`card_kind = 'dead_letter'`, `linked_job_id = Some(job_id)`).

---

## 4. Unified Operations Kanban Service (`crates/triage-engine/src/kanban/`)

- **5 Columns (`KanbanColumn`):** `backlog`, `in_progress`, `awaiting_approval`, `blocked_failed`, `done`.
- **4 Priorities (`KanbanPriority`):** `low`, `medium`, `high`, `urgent`.
- **5 Card Kinds (`KanbanCardKind`):** `workflow_task`, `sop_gap`, `approval`, `dead_letter`, `manual`.
- **Server-Side Move & Approval Coupling (`move_card`):**
  - Validates `target_column` and `position` (`0..=10_000`).
  - **Approval Gate Enforcement & Deadlock-Free Delegation:** Reads `card` without holding a row lock on `kanban_cards`. If `card.card_kind == Approval && card.workflow_run_id.is_some()` and `card.column_status == AwaitingApproval`:
    - Moving to `done` delegates directly to `WorkflowService::resume_run(run_id, Approve, review_note)` (which acquires `workflow_runs FOR UPDATE` first, then updates `kanban_cards` — zero AB-BA deadlock).
    - Moving to `blocked_failed` delegates directly to `WorkflowService::resume_run(run_id, Reject, review_note)`.
    - Moving directly to `backlog` or `in_progress` is rejected with `409 REVIEW_CONFLICT` (`"approval-gated card must be approved (done) or rejected (blocked_failed)"`).
  - Listing uses standard 2-tuple `db::PageCursor` (`updated_at DESC, card_id DESC`, `limit` `1..=200`, default `100`); frontend sorts loaded cards within each column by `(position ASC, updated_at DESC)`.
  - Every create, move, update, and archive scrubs text via `scrub_secrets` and appends a hash-chained `AuditEvent` (`KanbanCardCreated`, `KanbanCardMoved`, `KanbanCardArchived`).

---

## 5. Error Codes, Audit Events & REST API Contract

### 5.1 Error Codes (`crates/triage-engine/src/error.rs` & `web/src/lib/api/wire.ts`)
Add 3 codes (total `40` → `43`, verified by exhaustive `error_mapping_test` and `wire.ts` sync):
- `WorkflowNotFound` → `WORKFLOW_NOT_FOUND` (`404 NOT_FOUND`)
- `WorkflowRunNotFound` → `WORKFLOW_RUN_NOT_FOUND` (`404 NOT_FOUND`)
- `KanbanCardNotFound` → `KANBAN_CARD_NOT_FOUND` (`404 NOT_FOUND`)

### 5.2 Audit Events (`crates/triage-engine/src/audit/mod.rs`)
Add 7 variants: `WorkflowSaved`, `WorkflowArchived`, `WorkflowRunTriggered`, `WorkflowRunResumed`, `KanbanCardCreated`, `KanbanCardMoved`, `KanbanCardArchived`.

### 5.3 Admin REST Endpoints (All strictly `admin_sop` RBAC)
- `GET /api/v1/admin/workflows` — cursor-paginated list (`include_archived`, `limit`, `cursor`)
- `POST /api/v1/admin/workflows` — create + validate DAG (`201 Created`)
- `GET /api/v1/admin/workflows/{workflow_id}` — full workflow detail incl. `graph`
- `PUT /api/v1/admin/workflows/{workflow_id}` — update with optimistic `expected_version` (`409 REVIEW_CONFLICT` on mismatch)
- `POST /api/v1/admin/workflows/{workflow_id}/archive` — soft-archive & deactivate schedule
- `POST /api/v1/admin/workflows/{workflow_id}/runs` — trigger manual run (executes immediately when synchronous or returns updated run with `node_runs`)
- `GET /api/v1/admin/workflow-runs` — cursor-paginated runs (`workflow_id`, `status`, `limit`, `cursor`)
- `GET /api/v1/admin/workflow-runs/{run_id}` — run detail + `node_runs[]`
- `POST /api/v1/admin/workflow-runs/{run_id}/resume` — `{ decision: "approve" | "reject", review_note? }`
- `GET /api/v1/admin/kanban/cards` — cursor-paginated cards (`column_status`, `card_kind`, `priority`, `include_archived`, `limit`, `cursor`)
- `POST /api/v1/admin/kanban/cards` — create manual Kanban card (`201 Created`)
- `PATCH /api/v1/admin/kanban/cards/{card_id}` — update title/description/priority/assignee
- `POST /api/v1/admin/kanban/cards/{card_id}/move` — `{ target_column, position?, review_note? }`
- `POST /api/v1/admin/kanban/cards/{card_id}/archive` — soft-archive card

---

## 6. Standalone OpenDesign Web Portal (`web/`)

### 6.1 Strict CSP (`style-src 'self'`), Offline & Bundle Invariant
- `PORTAL_CSP` in `crates/triage-engine/src/api/static_portal.rs` MUST remain unchanged (`style-src 'self'`, zero `'unsafe-inline'`).
- **Task 0 Visual Canvas CSP & Size Gate:**
  - Primary target: `@xyflow/react` (`xyflow/xyflow`, 39.3k★ MIT) in a dedicated lazy chunk (`manualChunks: { xyflow: ["@xyflow/react"] }`), importing `@xyflow/react/dist/style.css` statically.
  - **Mandatory verification:** Before committing to `@xyflow/react`, verify in Vite production build + Playwright headless Chromium against live `PORTAL_CSP` (`style-src 'self'`):
    1. Every chunk in `web/dist/assets/*.js` is `<= 500,000 B` (`pnpm run check:bundle`).
    2. `pnpm run check:offline` reports `0` external hosts.
    3. `pnpm --dir web audit --prod` reports `0` vulnerabilities.
    4. Playwright CSP test reports **`0` CSP violations** during drag, connect, zoom, and node selection.
  - **Deterministic Zero-CSP Fallback (same `xyflow`-compatible `nodes`/`edges` JSON contract):** If `@xyflow/react` triggers ANY `style-src` / `style-src-attr` CSP violation under strict `style-src 'self'` OR exceeds the `500,000 B` chunk ceiling, implement `WorkflowCanvas.tsx` using pure React + SVG geometric attributes (`transform="translate(x,y)"`, cubic Bezier `<path>`, pan/zoom/drag, port connect, and keyboard navigation) — guaranteeing `0` CSP violations, `0` npm CVEs, and `< 40 KB` chunk size without weakening `PORTAL_CSP`.

### 6.2 Lazy Admin Page 1 — `/admin/board` (`KanbanBoardPage.tsx`)
- Added to `web/src/app/router.tsx` (lazy) and `ADMIN_LINKS` in `AppShell.tsx` (`"Papan Kanban"`).
- Controls: View toggle (`Papan Kanban | Tabel`), filter chip `card_kind` (`Semua | Workflow | SOP-Gap | Approval | Dead-Letter`), filter `priority`, tombol `+ Kartu Baru` (inline form/drawer), tombol `Muat Ulang`.
- 5 columns (`Backlog`, `In Progress`, `Awaiting Approval`, `Blocked / Failed`, `Done`) with item counts.
- **Dual Interaction (Mouse + Keyboard WCAG 2.2 AA):**
  - Native HTML5 drag-and-drop between columns (zero inline styles, zero CSP violations).
  - Explicit keyboard controls on every card: `Pindah Kiri`, `Pindah Kanan`, or column `<select>`, plus dedicated `Setujui & Lanjutkan` / `Tolak` buttons with `review_note` input for `Awaiting Approval` workflow cards.
- Concurrency guards: synchronous `mutatingRef` (prevents double-click) + `generation` ref (cancels stale loads) + surviving `role="alert"` error banners on `409 REVIEW_CONFLICT` / `404 KANBAN_CARD_NOT_FOUND`.

### 6.3 Lazy Admin Page 2 — `/admin/workflows` (`WorkflowsPage.tsx`)
- Added to `web/src/app/router.tsx` (lazy) and `ADMIN_LINKS` in `AppShell.tsx` (`"Workflow Visual"`).
- Layout:
  - Left sidebar: Saved workflows list + `+ Workflow Baru` + 2 built-in non-DB templates (`Audit SOP -> Approval -> Kanban`, `Laporan Periodik -> Ringkasan AI -> Kanban`) + toggle `Aktif/Nonaktif`.
  - Center canvas: Interactive visual DAG canvas (`WorkflowCanvas.tsx`) with node drag, connect source → target, delete node/edge, zoom/fit controls, and live status badge per node (`completed` / `running` / `waiting_approval` / `failed` / `skipped`) when inspecting a run.
  - Right inspector: Add-node palette (10 whitelisted non-DB node kinds grouped by Trigger / Knowledge & AI / Flow & Governance / Integration) + Selected node/edge property editor + `Simpan Workflow` + `Jalankan Sekarang`.
  - Bottom execution history panel: Cursor-paginated `workflow_runs` table; selecting a run highlights node execution results on the canvas and exposes inline `Setujui` / `Tolak` when `waiting_approval`.

---

## 7. Acceptance Criteria (Definition of Done)

- **AC-1 (DB & Zero-DB Policy):** Migration `0014_workflows_and_kanban.sql` applies cleanly on live PostgreSQL 18.6 (`lightvela-vm`), `triage_app` grants work with `TRIAGE_SKIP_MIGRATIONS=true`, `zero_db_policy` passes, `100x verify status` `2/2 holds`, and `0 openssl-sys` crates.
- **AC-2 (DAG Validation & Security):** Cycle rejection, disconnected node rejection, invalid node kind rejection, `internal_webhook` fail-closed when allowlist empty + SSRF private-IP block, and secret scrubbing across workflow configs/node outputs/Kanban cards all proven by Rust unit & integration tests.
- **AC-3 (DAG Execution + Human Approval + Kanban Synergy):** End-to-end Rust integration test proves: `manual_trigger -> sop_freshness_audit -> condition_branch -> human_approval_gate (pauses + spawns awaiting_approval card) -> move card to done (resumes DAG) -> create_kanban_card -> run completed` + `audit/verify` hash-chain intact (`first_broken_seq: null`).
- **AC-4 (Daemon Scheduling & Dead-Letter Escalation):** `triage-automation` processes `DurableJobKind::WorkflowRun` and creates idempotent `blocked_failed` (`dead_letter`) Kanban card when a job dead-letters.
- **AC-5 (OpenDesign Web Portal Quality & CSP):** `pnpm --dir web run typecheck`, `lint` (`0` warnings), `test:cov` (`>= 80%` per-file lines/stmts/funcs/branches), `build`, `check:bundle` (`<= 500,000 B`), `check:offline` (`0` external hosts), `pnpm --dir web audit --prod` (`0` vulnerabilities), and Playwright E2E + axe-core WCAG + `0` CSP violations on `/admin/board` and `/admin/workflows` all PASS.
- **AC-6 (Full Workspace Gates):** `lightvela-vm` `bash ./init.sh` (fmt, clippy `-D warnings`, workspace tests, `cargo llvm-cov >= 80%`, `gitleaks` 0 leaks), `cargo audit`, `cargo deny check`, and GitHub Actions CI `4/4` all PASS.
