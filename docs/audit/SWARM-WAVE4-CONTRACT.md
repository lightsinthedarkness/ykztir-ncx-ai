# Wave 4 Swarm Contract — Agentic System + Kanban + Chat + UI/UX

Shared rules and interface contracts for every swarm worker. Read this fully before editing anything.
Repo: `c:\Users\Administrator\LLM` (branch `main`, HEAD `901287c`). Everyone works in this same working copy.

## 1. Mandatory project rules (from AGENTS.md / CONSTRAINTS.md)
- Read `AGENTS.md` and `CONSTRAINTS.md` first. Never weaken `CONSTRAINTS.md`.
- **ADR-002 Zero-DB / Zero-SSH:** never add Oracle DB drivers (`oracle`/`sibyl`/`oci`/`odpi`) or SSH exec crates, never `Command::new("sqlplus"|"ssh")`. AI output stays advisory.
- **Zero secrets:** never print/commit credentials, tokens, `/etc/ykztir-ncx-ai/*.env` contents, or passwords from SOP docs. All new free text that reaches prompts, DB, audit log, SSE, or logs goes through `sop_core::scrub_secrets`.
- No `#[allow(warnings)]`, `unsafe`, `todo!()`, `unimplemented!()`, `.unwrap()/.expect()` on untrusted runtime input in `src/`, no `#[ignore]`, no `std::env::set_var` in parallel tests, no `@ts-ignore` / `eslint-disable`.
- New untrusted text in LLM prompts must be framed in escaped XML data tags (see `agent_loop.rs` / `kanban.rs::investigate_card`).
- Every new admin endpoint uses `RequireAdmin`; every mutation appends a hash-chained audit event.
- Web: no external hosts (`check:offline`), WCAG 2.2 AA, responsive 390px, Vitest per-file coverage >= 80%, largest chunk < 500 kB.
- Do NOT touch `C:\Users\Administrator\web`, `oracle-vm`, or Section 6 of `docs/runbooks/UAT-SIGNOFF-CHECKLIST.md`. No production deploy.
- Track A RAFT model is parked — never re-enable it.

## 2. Tooling facts (Windows host, no MSVC linker)
- Rust cannot be built locally. **Only `rust-gate` runs** `powershell -ExecutionPolicy Bypass -File .\scripts\vm-cargo.ps1 -CargoCmd "..."` (needs `BypassSandbox: true`; it rsyncs `crates/`, `Cargo.toml`, `Cargo.lock` from this working copy to the single shared dir on `lightvela-vm` — concurrent runs clobber each other, and the VM has only 2 vCPU). Authors ask `@rust-gate` for runs and name the packages/tests.
- `vm-cargo.ps1` syncs only `crates/`, `Cargo.toml`, `Cargo.lock`. Migrations live in `crates/triage-engine/migrations/` so they sync.
- Formatting: run fmt check with `--config newline_style=Auto`.
- Web gates (local, run from `web/`): `pnpm run typecheck`, `pnpm run lint`, `pnpm exec vitest run`, `pnpm run build`, `pnpm run check:bundle`, `pnpm run check:offline` (use `BypassSandbox: true` for vitest if it hits EPERM on `C:\Users\Administrator\package.json`).
- Git binary: `& 'C:\Program Files\Git\cmd\git.exe'` (not on PATH). Git writes need `BypassSandbox: true`. **Workers do not commit**; `rust-gate` commits milestones with path-scoped `git add` only after both Rust and Web gates are green. Never push.
- Secret scan: `gitleaks detect --no-git --source <path> --redact --no-banner`; ADR-002 check: `node verify/zero-db-and-ssh.check.mjs`.

## 3. File ownership (one owner per file — ask the owner on the board for changes)
| Owner | Files |
| :--- | :--- |
| `kanban-be` | `crates/triage-engine/src/kanban/**`, `crates/triage-engine/src/api/handlers/kanban.rs`, `crates/triage-engine/src/api/router.rs`, `crates/triage-engine/src/api/state.rs`, `crates/triage-engine/src/bin/triage-automation.rs`, `crates/triage-engine/migrations/0015_*.sql`, `crates/triage-engine/tests/workflows_kanban_api_test.rs` (kanban tests), `crates/triage-engine/src/error.rs` (new error codes) |
| `kanban-fe` | `web/src/features/admin/KanbanBoardPage.*`, `web/src/features/admin/BoardAssistantPane.*`, new `web/src/features/admin/KanbanCard*`, `web/src/lib/api/client.ts`, `web/src/lib/api/types.ts`, `web/src/lib/api/wire.ts` |
| `chat-be` | `crates/triage-engine/src/api/handlers/sessions.rs`, `crates/triage-engine/src/agent/{agent_loop,compaction,verifier}.rs`, `crates/triage-engine/src/db/repositories/sessions.rs`, `crates/triage-engine/migrations/0016_*.sql`, `crates/sop-memory-rag/**`, `crates/triage-engine/tests/sse_test.rs` |
| `chat-ui` | `web/src/features/triage/**`, `web/src/components/**`, `web/src/app/**`, `web/src/styles/**`, `web/src/lib/api/sse.ts`, `web/e2e/**` |
| `agent-be` | `crates/hermes-eval/**`, `crates/triage-engine/src/workflows/**`, `crates/triage-engine/src/api/handlers/workflows.rs`, `crates/triage-engine/src/mcp/**`, `web/src/features/admin/WorkflowsPage.*`, `web/src/features/admin/WorkflowCanvas.*`, `web/src/features/admin/workflow-templates.ts`, `web/src/features/admin/AutomationPage.*` |
| `auditor` | `docs/audit/WAVE4-AUDIT-REPORT.md` (only) |
| `rust-gate` / `web-gate` | read-only reviewers; they report, authors fix |

If you need a change in a file you do not own (e.g. a new `TriageErrorCode`, a route, a TS type), post `@<owner>` with the exact request.

## 4. Interface contracts
### 4.1 Kanban collaboration (kanban-be ⇄ kanban-fe)
- Migration `0015_kanban_collaboration.sql`:
  - `kanban_cards` add `labels TEXT[] NOT NULL DEFAULT '{}'`, `due_at TIMESTAMPTZ NULL`, `chat_session_id UUID NULL`.
  - `kanban_card_comments(comment_id UUID PK, card_id UUID FK→kanban_cards ON DELETE CASCADE, author_user_id UUID NULL, author_kind TEXT CHECK IN ('human','ai','system'), body TEXT (1..=2000), created_at TIMESTAMPTZ)` + index `(card_id, created_at)`.
  - `kanban_card_checklist_items(item_id UUID PK, card_id UUID FK CASCADE, text TEXT (1..=300), done BOOL DEFAULT false, position INT, created_at, updated_at)` + index `(card_id, position)`; max 50 items/card.
- DTO `KanbanCardDto` gains `labels: string[]` (<= 8, each `^[a-z0-9][a-z0-9-]{0,31}$`), `due_at: string | null` (RFC3339), `chat_session_id: string | null`.
- `PATCH /api/v1/admin/kanban/cards/{card_id}` additionally accepts `labels`, `due_at` (nullable), `chat_session_id` (nullable).
- `GET|POST /api/v1/admin/kanban/cards/{card_id}/comments` → `{items: KanbanCommentDto[]}` / `201 KanbanCommentDto`; `KanbanCommentDto = {comment_id, card_id, author_user_id, author_kind, body, created_at}`.
- `GET|POST /api/v1/admin/kanban/cards/{card_id}/checklist`, `PATCH|DELETE /api/v1/admin/kanban/cards/{card_id}/checklist/{item_id}`; `KanbanChecklistItemDto = {item_id, card_id, text, done, position, created_at, updated_at}`.
- `POST .../investigate` additionally writes the findings as an `ai` comment (keep the description appendix for backward compatibility).
- SSE `GET /api/v1/admin/kanban/events`, `event: kanban_update`, data `{event_kind, card_id, column_status, at}`; `event_kind ∈ card_created|card_updated|card_moved|card_archived|card_investigated|comment_added|checklist_updated`. Frontend must use authenticated `fetch` streaming (not `EventSource`, which cannot send the bearer token) and reconnect with backoff.
- Auto-triage worker in `triage-automation`: every tick, claim at most 1 non-archived `backlog` card labelled `auto-triage` and run the same investigation logic (extract it into a reusable function in `src/kanban/`), so the HTTP handler and worker share one code path.

### 4.2 Chat suggestions SSE (chat-be ⇄ chat-ui)
- New SSE event `event: suggestions`, data `{"items": string[]}` (0..=3 items, each <= 120 chars, scrubbed, deterministic from cited SOP section headings / missing slots — no extra LLM call), emitted after `citations` and before `done`. Unknown events must be ignored by old clients.
- chat-ui adds the event to the SSE parser in `web/src/lib/api/sse.ts` and renders clickable follow-up chips.

### 4.3 Migration numbering
`0015` = kanban-be, `0016` = chat-be. agent-be needs a migration → use `0017`.

## 5. Definition of done (per worker)
Code + tests written, the owner's gates green (Rust via `rust-gate`, Web via local pnpm), no secrets, then post `@coordinator [done] <summary + evidence>` and `@web-gate`/`@rust-gate` for review as instructed in your brief.
