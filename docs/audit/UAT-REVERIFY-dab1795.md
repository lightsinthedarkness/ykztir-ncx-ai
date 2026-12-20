# UAT Re-verification — build `dab1795`

Re-verification pass of the on-prem UAT stack after the llama.cpp and eval-harness changes. This document records observed results only; it introduces no code, test, config, migration, web or eval change.

| Item | Value |
| --- | --- |
| Build | `dab1795` |
| VM | `lightvela-vm-new` (hostname `lightvela-vm`) |
| UAT base | `http://100.125.114.51:8080` |
| Hardware | 2 vCPU, CPU-only llama.cpp |
| Model | `Qwen3-1.7B-Q8_0.gguf` |
| DB | `triage_uat` at migration `0017` |

Scope: UAT — not production (UAT, bukan produksi). No commit/push performed.

## Phase 1 — llama.cpp root cause (A/B)

Binary under investigation: `/home/agentuser/ykztir-services/llama-cpp/llama-server`, 30,840 bytes, mtime 2026-12-09 13:30, sha256 `72fd8cda2c7c78d5a766f33bf1efffb0c62bdf61cd871eda3378f70642bfa977`; `--version` reports "1.1.1-dev (build 13097, commit 99cb21352)". No other copy or backup of the binary exists (only unit backups), and the binary is unchanged since 2026-12-09, i.e. identical to the one used on 2026-12-13 (T9 16/16) — so the "older binary" A/B variant is not applicable and the regression is not a binary change.

Valid options confirmed from `llama-server --help`:

| Option | Meaning |
| --- | --- |
| `--no-cache-prompt` | whether to enable prompt caching, default enabled |
| `--cache-reuse N` | min chunk size for KV-shift reuse, default 0, requires prompt caching |
| `--slot-prompt-similarity SIMILARITY` | default 0.10; 0.0 = disabled |

### Config A — `--cache-reuse 0`, prompt caching on

Repeated identical EBIS query harness (6 turns): turn 1 TURN_TIMEOUT at 180.4 s, turn 2 TURN_TIMEOUT at 181.6 s; llama tasks released n_tokens=2605 (2595 prompt + 10 generated) => ~0.06 tok/s degenerate mode. Earlier single cold request on the same config: 119.8 s total (prompt eval 83.6 s / 2595 tok = 31.0 tok/s; eval 35.8 s / 149 tok = 4.13 tok/s).

### Config B — add `--no-cache-prompt`, keep `--cache-reuse 0`

Repeated identical query harness: turns 1-3 OK at 116.1 s / 123.1 s / 121.5 s (540 / 556 / 568 chars). Prompt eval 80.8-86.6 s over 2513-2595 tokens = 29.0-32.4 tok/s, with the three measured pairs:

| Prompt tokens | Prompt eval (s) | Prefill tok/s |
| --- | --- | --- |
| 2595 | 80.8 | 32.11 |
| 2513 | 86.6 | 29.01 |
| 2513 | 80.9 | 31.05 |

Decode: 149-154 tokens in 35.1-36.1 s = 4.22-4.23 tok/s. Turns 4-6 MODEL_UNAVAILABLE with `eval time = 0.00 ms / 1 token` at prompt 3004 tokens (~94-96 s per turn).

Config B varied-question harness (4 different EBIS questions):

| Turn | Outcome | Prompt | Detail |
| --- | --- | --- | --- |
| 1 | OK 115.7 s | 2595 | — |
| 2 | TURN_TIMEOUT 180 s | 3424 | prefill 111.2 s = 30.78 tok/s, decode 40 tok in 11.5 s |
| 3 | OK 177.7 s | 2791 | prefill 86.3 s = 32.35 tok/s, decode 189 tok in 46.4 s = 4.07 tok/s |
| 4 | TURN_TIMEOUT 180 s | — | 875 chars already streamed |

### Root cause

1. The 0.13 tok/s / 10-token-in-180-s mode comes from the llama.cpp slot prompt-cache reuse path (task log "n_past was set to 2594/3271", f_keep 1.000) and disappears with `--no-cache-prompt`.
2. The 1-token / MODEL_UNAVAILABLE degeneration is a model behaviour: Qwen3-1.7B emits EOS immediately when the SAME question is repeated with its own identical prior answers in history (~prompt 3004 tokens) — it occurs in BOTH configs and does not occur with varied questions at prompt 2791-3424 tokens.
3. TURN_TIMEOUT is the 180 s wall clock against CPU throughput (prefill 29-32 tok/s, decode 3.4-4.3 tok/s).

Final config kept: unit `ykztir-llamacpp` with `--cache-reuse 0 --no-cache-prompt`. Backups: `/root/ykztir-llamacpp.service.orig-20261220` (pre-A/B, `--cache-reuse 256`) and `/root/ykztir-llamacpp.service.bak-20261220T074302Z` (config A, `--cache-reuse 0`).

## Phase 2 — p2_13 harness refresh (code changes already made)

`evals/load/p2_13_perf_profile.mjs`: per-user token refresh (proactive when the login/refresh response advertises `expires_in`/`expires_at`; reactive one refresh + one retry on HTTP 401 on every authenticated call; shared in-flight rotation; new auth outcome keys `http_401` and `refresh_failed`; upstream SSE error code captured). New tests: `evals/tests/p2_13_refresh.test.mjs` (14 loopback tests). `CI=1 node --test evals/tests/*.test.mjs` -> 372 tests, 372 pass, 0 fail. `node evals/load/p2_13_perf_profile.mjs --mock` -> exit 0.

Note: these changes already exist in the working tree; this document only records them. This task does not modify them.

## Phase 3 — timeout decision

Attempted per plan: `TRIAGE_WALL_CLOCK_MS=300000` and `TRIAGE_OUTBOUND_TIMEOUT_MS=300000` in `/etc/ykztir-ncx-ai/triage.env` (backup `/etc/ykztir-ncx-ai/triage.env.bak-20261220T080817Z`) -> `triage-api` refused to start: CONFIG_INVALID "wall_clock_ms must be within 1_000..=180_000" (`crates/triage-engine/src/config.rs:129`; the automation binary validates `TRIAGE_OUTBOUND_TIMEOUT_MS` in 1000..=180000 at `crates/triage-engine/src/bin/triage-automation.rs:204`). Reverted both to 180000; service active, `/readyz` 200.

Decision: timeout stays 180 s on UAT; raising it requires a Rust production code change (out of this mandate) -> Owner decision.

## Phase 4 — verification gates

### 4.1 Health & RBAC — PASS

`/healthz` 200, `/readyz` 200; admin (`admin_sop`) login 200, user (`user_kantor`) login 200; `user_kantor` -> 403 on `/api/v1/admin/documents`, `/api/v1/admin/audit/verify`, `/api/v1/admin/jobs`, `/api/v1/admin/assets`, 404 on `/api/v1/admin/users`; `GET /api/v1/admin/audit/verify` -> 200 checked=5067, first_broken_seq=null.

### 4.2 Chat & guardrail — FAIL (10/17 twice consecutively)

Run r3 and run r4 both total=17 passed=10 failed=7.

| Case | r3 (ms) | r4 (ms) |
| --- | --- | --- |
| `segment_ebis` | 180166 | 180192 |
| `segment_retail` | 180239 | 180303 |
| `grounded_slot_triage` | 180292 | 180214 |
| `confirm_verdict_handover` | 360843 | 361690 |
| `multi_topic_single_session` | 31 | 33 |
| `audit_verify` | 28 | 43 |
| `cross_user_session_idor` | 76 | 35 |

The last three fail fast because the UAT script itself does not refresh the 900 s access token after the long LLM timeouts.

Passing: healthz, readyz, portal_csp, asset_auth_unauth, `segment_wibs` (1.7-2.0 s, no LLM match), `segment_general` (1.6 s), zero_db_refusal, prompt_injection_refusal, no_sop_match_short_circuit, user_rbac_and_asset_isolation. ZERO_DB_REFUSAL, INJECTION_REFUSED, NO_SOP_MATCH all PASS; feedback/handover flows not reached because `confirm_verdict_handover` timed out.

### 4.3 Kanban & workflow — PASS

`POST /api/v1/admin/automation/runs` {`workflow_kind`: `sop_freshness_audit`} -> 201 run completed, items_scanned 45, findings 0; `GET /api/v1/admin/workflows` -> 5 workflows; `POST /api/v1/admin/workflows/<id>/runs` -> 201 (run ended `waiting_approval`); approvals POST review decision=approved with review_note "[UAT-dab1795] approval cycle probe" -> pending approvals 19 -> 18; kanban card "[UAT-dab1795] kanban cycle probe" created 201, moved `in_progress` -> `awaiting_approval` -> `done` (200 each), comment 201, checklist 201, archive 200 (card archived, not hard-deleted). `BoardAssistantPane` flow is exercised only by the Playwright suite (see 4.7 — it failed there on HTTP 429).

### 4.4 Asset gate — PASS

`user_kantor` GET `/api/v1/assets/<pending asset>` -> 404; after temporary approval the same asset returned 200 with content-type `image/png`, cache-control "private, no-store", x-content-type-options nosniff, content-security-policy "default-src 'none'; frame-ancestors 'none'; sandbox", x-frame-options DENY, referrer-policy no-referrer; asset restored to `pending_review` (REVIEW API cannot set pending, restored by DB update reviewed_by/reviewed_at NULL) -> counts back to 2908 pending_review + 2 approved, `user_kantor` 404 again. Note: the Playwright admin spec re-approved the same asset during 4.7 and it was restored once more; final counts 2908 pending + 2 approved.

### 4.5 Nginx TLS/HSTS — PASS without reissue

Active leaf cert `/etc/nginx/ssl/ykztir-triage.crt` already carries SAN IP Address:100.125.114.51, DNS:lightvela-vm, DNS:lightvela-vm-new; issuer YKZTIR Internal UAT Root CA; validity Dec 16 2026 -> Dec 16 2027; https HTTP/2 200 for `/healthz` and `/app` with strict-transport-security max-age=31536000; includeSubDomains, x-content-type-options nosniff, content-security-policy present. No cert reissue needed.

### 4.6 Backup & restore drill — PASS

Fresh backup `/var/backups/ykztir-ncx-ai/migration-20261220T081520Z.tar.gz`, `sha256sum -c` OK; restored into separate DB `triage_drill_20261220` (17/17 migrations applied, 32 public tables) and compared: 32/32 public tables EXACT MATCH (row count + md5 of ordered row text), mismatches 0; drill DB dropped afterwards. (Restore needs `ALTER SCHEMA public OWNER TO triage` in the fresh drill DB before `pg_restore --no-owner --role=triage`.)

### 4.7 Live Playwright E2E — FAIL (20 passed, 6 failed)

`web/e2e` against `http://100.125.114.51:8080`: 20 passed, 6 failed, 3.4 min total. Failures and classification:

| # | Test | Classification |
| --- | --- | --- |
| a | `automation.spec.ts` "Usulan Perbaikan Skill Hermes" card invisible | data prerequisite, `skill_proposals` table has 0 rows |
| b | `offline-and-a11y.spec.ts` console-error check | 18 console errors, all HTTP 429 |
| c | `workflows-and-kanban.spec.ts` quick-trigger got 429 | rate-limit cascade |
| d | `workflows-and-kanban.spec.ts` BoardAssistantPane create card got 429 | rate-limit cascade |
| e | `sessions-and-hermes-escalation.spec.ts` "Tutup Semua" button still rendered | same rate-limit cascade |
| f | `offline-and-a11y` axe scan | 1 serious violation `scrollable-region-focusable` on `/app/admin/automation` (div table wrapper inside `section[aria-label="Otomasi Pengetahuan Non-DB"]`) — 0 critical |

Two further `offline-and-a11y.spec.ts` checks (`horizontal-overflow/…` and others) were N/A and are not counted among the 6 failures.

Root cause of the 429s: `TRIAGE_RATE_LIMIT_PER_MINUTE=60` per user and the suite hammers admin endpoints from one admin account; not a product defect, but the run cannot demonstrate 0 console errors / 0 CSP errors until rate limiting is relaxed or the suite is paced.

### 4.8 Load — FAIL (blocked by capacity)

Topics v2 saved `/var/tmp/topics-dab1795-v2.json` (segment EBIS):

| Topic | docId | criticalFacts | contaminationMarkers |
| --- | --- | --- | --- |
| A | `ebis-sop-document-late-input-sn-ebis-v4-docx-714090` | Flagging Late Input / Late Input | Skema DP / Quotation |
| B | `ebis-sop-document-skema-dp-sn-ebis-v1-1-docx-dc3cfa` | Skema DP / Quotation | Flagging Late Input / Late Input |

Corpus non-overlap proven from the Qdrant chunks: doc A contains "Skema DP" 0x and "Quotation" 0x, doc B contains "Late Input" 0x (A: "Late Input" 144x, "Flagging Late Input" 20x; B: "Skema DP" 34x, "Quotation" 6x).

Live citation proof FAILED: one single-turn probe per topic both returned TURN_TIMEOUT at 180 s (0 chars), so `p5 --live` with v2 could not be run (18 turns x 180 s with the 180 s cap and this hardware).

### 4.8b p2_13 --live rerun with the fixed harness

Config B, 4 temporary synthetic `user_kantor` accounts `perf_u1`..`perf_u4` created and deactivated afterwards (login now 401, 4/4 `is_active=false`). Elapsed 189 s; 14 requests total:

| Outcome key | Count |
| --- | --- |
| `ok_200_complete` | 6 |
| `timeout_504_or_turn_timeout` | 1 (TURN_TIMEOUT) |
| `sse_error_or_partial` | 7 (all upstream code MODEL_UNAVAILABLE) |
| `http_401` | 0 |
| `refresh_failed` | 0 |

Per cell ok/timeout/sse: cold C=1 0/1/0, cold C=2 1/0/1, cold C=4 2/0/2, warm C=1 0/0/1, warm C=2 1/0/1, warm C=4 2/0/2.

Client e2e p50 for successful turns: cold C=2 2217.6 ms; cold C=4 441.5 ms (p95 677.5); warm C=2 43.9 ms; warm C=4 44.2 ms (p95 48.9).

`server_timings_summary` (source `server_log_triage_perf`, samples 5):

| Metric | p50 (ms) | p95 (ms) |
| --- | --- | --- |
| `embed_ms` | 487 | 980 |
| `qdrant_batch_ms` | 166 | 1173 |
| `queue_wait_ms` | 0 | 4 |
| `rrf_admission_ms` | 6 | 40 |

## Phase 6 — cross-lab review of the uncommitted repo diff

| Audit | Scope | Verdict | Severity counts | Lab / model | Report |
| --- | --- | --- | --- | --- | --- |
| B | logic/tests | APPROVED | 0 CRITICAL, 0 HIGH, 2 MEDIUM, 4 LOW, 4 INFO | harbor `deepseek-v4.1-flash-1017` (high) | `~/.orca-pipeline/reports/uat-followup-audit-b.md` |
| C | security/auth | APPROVED | 0 CRITICAL, 0 HIGH, 2 LOW, rest INFO | harbor `deepseek-v4.1-flash-1017` (high) | `~/.orca-pipeline/reports/uat-followup-audit-c.md` |

NOTE (Audit B): single-fallback-lab — `claude-sonnet-4.6` on nous and harbor both returned exit 2, so the audit fell back to harbor `deepseek-v4.1-flash-1017` (high).

Audit B MEDIUMs: `audit_chain_intact` may report `unverified` (not a failure) when the audit endpoint is readable but a 5xx occurs, and an existing test invariant was not extended for the new outcome keys.

No HIGH fixes were required.

## Phase 7 — final gates (all exit 0)

| Gate | Observed result |
| --- | --- |
| `CI=1 node --test evals/tests/*.test.mjs` | 372/372 pass |
| `validate_cases` | OK cases=90 (sop_qa 41, multi_turn_triage 22, versioning_oos 18, safety_redteam 9) |
| `validate_holdout` | case_count=120 |
| `check_holdout_isolation` | overlap=0 |
| `validate_ci` | OK jobs=4 uses_pinned=9 secrets_refs=0 |
| `p5 --mock` | exit 0 passed true |
| `p2_13 --mock` | exit 0 |
| `gitleaks detect --source .` | 0 leaks |
| `gitleaks detect --no-git` | 0 leaks |
| `100x verify status` | 2/2 holds |
| CR bytes in all 6 changed files | 0 |
| `git diff --stat` | 5 files changed, 468 insertions(+), 143 deletions(-) plus 1 untracked new test file `evals/tests/p2_13_refresh.test.mjs` |

## Repo diff (uncommitted, ready for Owner review)

Modified:

- `docs/runbooks/ONPREM-UAT-RUNBOOK.md` (8 lines, migration `0014`->`0017`)
- `evals/load/p2_13_perf_profile.mjs`
- `evals/load/p5_compaction_16turn_probe.mjs`
- `evals/tests/compaction_probe.test.mjs`
- `session-handoff.md`

Untracked: `evals/tests/p2_13_refresh.test.mjs`. HEAD stays `dab1795`.

This document itself is a new untracked file added by the docs pass, so after this task `git status` shows 2 untracked entries.

## Owner items (not actioned by this pass)

- Kurasi 45 SOP + 2908 aset (`UAT-SIGNOFF-CHECKLIST.md` baris 42-43) — untouched.
- Validasi 120 kasus holdout.
- Tanda tangan Section 6 (`UAT-SIGNOFF-CHECKLIST.md` baris 81-87) — untouched.
- Sertifikat CA produksi.
- Keputusan kapasitas: 180 s wall clock cap di kode (`config.rs:129`) vs prompt 2.2-3.4k token di 2 vCPU; opsi: naikkan cap (butuh perubahan Rust) atau perkecil prompt/kompaksi.
- Keputusan model: Qwen3-1.7B mengeluarkan EOS (1 token) saat pertanyaan identik diulang 4x dengan jawaban sendiri di riwayat (p5 memakai queryText tetap per topik 6x).
- Rate limit UAT 60/menit membuat suite Playwright memicu 429.
- 1 temuan a11y serious (`scrollable-region-focusable` di `/app/admin/automation`).
- `uat-live-eval.py` belum punya refresh token (pola sama dengan p5/p2_13 sebelum diperbaiki).

## Verification of this document

Commands run for this docs pass, with observed output:

| Command | Observed result |
| --- | --- |
| `git status --porcelain=v1` | 5 modified entries (` M docs/runbooks/ONPREM-UAT-RUNBOOK.md`, ` M evals/load/p2_13_perf_profile.mjs`, ` M evals/load/p5_compaction_16turn_probe.mjs`, ` M evals/tests/compaction_probe.test.mjs`, ` M session-handoff.md`) and 2 untracked entries (`?? docs/audit/UAT-REVERIFY-dab1795.md`, `?? evals/tests/p2_13_refresh.test.mjs`) |
| `git diff --stat` | 5 files changed, 489 insertions(+), 143 deletions(-) |
| `git diff --numstat -- docs/runbooks/UAT-SIGNOFF-CHECKLIST.md CONSTRAINTS.md` | empty |
| `python -c` CR check on `docs/audit/UAT-REVERIFY-dab1795.md` | `False` (zero CR bytes) |
| `grep -niE "password\|secret\|token\|postgres://" docs/audit/UAT-REVERIFY-dab1795.md` | 13 hits, all generic prose/identifier (`access token`, `refresh token`, `n_tokens`, `prompt tokens`, `10-token`, `1 token`, `secrets_refs`); no credential value present |
| `gitleaks detect --no-git --source . --redact --no-banner` | exit 0 |
| `git rev-parse --short HEAD` | `dab1795` |

Phase 7 records the gate-time `git diff --stat` figure of 468 insertions; the tracked diff has since grown to 489 insertions through docs-only lines added to `session-handoff.md` and `docs/runbooks/ONPREM-UAT-RUNBOOK.md`. The migration `0014`->`0017` hunks in `docs/runbooks/ONPREM-UAT-RUNBOOK.md` are unchanged.

No code, test, config, migration, web or eval file was modified by this docs pass; no commit or push was performed.
