# ECC Swarm Playbook — `ykztir-ncx-ai`

Standard multi-agent `/swarm` configuration for this repository, strictly bound to **project-installed `affaan-m/ECC` (`v2.2.3`) skills & rules** in `.agents/skills/` and `.agents/rules/ecc/` (plus project-local domain skills in `.agents/skills/`).

- **Provenance:** [ECC-PROVENANCE.md](ECC-PROVENANCE.md) (`affaan-m/ECC` `v2.2.3`, commit `4adeee6732a12d1540f49a4d50a38ce8c97f9a53`)
- **Orchestration Rules:** [.agents/rules/ecc/common/agents.md](rules/ecc/common/agents.md) + [CONSTRAINTS.md](../CONSTRAINTS.md)
- **Hard Guardrails:** `ADR-002` (Zero Direct Oracle 12c DB / Zero Siebel 16 SSH Execution), `ADR-003` (100% Pure Rust backend), zero secrets in logs/git, read-only testers vs disjoint-ownership fixers.

---

## 1. Wave 1 — All-Layer UAT & Audit Swarm (6 Parallel Testers + Monitor)

Every worker **must** load its assigned project-local `SKILL.md` and ECC rules before executing.

| Worker Name | Role | Project-Local ECC Skills (`.agents/skills/`) | Project-Local Domain Skills (`.agents/skills/`) | ECC Rules (`.agents/rules/ecc/`) | Mode |
| :--- | :--- | :--- | :--- | :--- | :---: |
| **`prompt-tester`** | Prompt, Context & Grounding | `agent-eval`, `prompt-caching-strategy` | `llm-evaluation`, `rag-implementation`, `qdrant-search-quality`, `hybrid-search-implementation` | `common/testing.md` | Read-only |
| **`code-tester`** | Code & Quality Gates | `rust-testing`, `react-testing`, `typescript-patterns`, `vite-patterns`, `verification-loop` | — | `rust/coding-style.md`, `rust/testing.md`, `typescript/testing.md`, `common/testing.md` | Read-only |
| **`user-tester`** | User E2E & UI/A11y | `e2e-testing`, `react-patterns` | `web-design-guidelines` | `typescript/coding-style.md`, `typescript/patterns.md` | Read-only |
| **`perf-tester`** | Performance, DB & Ops | `prompt-caching-strategy`, `postgres-patterns` | `vllm-deploy-docker`, `qdrant-search-quality` | `common/performance.md` | Read-only |
| **`pentest-auditor`** | Security & Pentest | `security-review`, `agent-security-hardening` | `security-audit` | `common/security.md`, `rust/security.md`, `typescript/security.md` | Read-only |
| **`reviewer`** | Arch Review & Verdict Lead | `agent-architecture-audit`, `rust-patterns`, `mcp-server-patterns`, `verification-loop` | `agent-self-evaluation` | `common/code-review.md`, `common/agents.md`, `rust/patterns.md` | Read-only |
| **`monitor`** | Stall Monitor | *(built-in `swarm_monitor`)* | — | — | Monitor |

---

## 2. Wave 2 — Disjoint Fix Swarm (Launched Only on `NO-GO` / `CONDITIONAL GO`)

To prevent file conflicts when fixing P0/P1/P2 findings in parallel, each fixer owns a strictly disjoint file set and **never** runs `git commit` (coordinator commits only after `reviewer` + re-testers verify green).

| Fixer Name | Owned Paths (Disjoint) | Project-Local ECC Skills (`.agents/skills/`) | ECC Rules (`.agents/rules/ecc/`) |
| :--- | :--- | :--- | :--- |
| **`rust-fixer`** | `crates/**` | `rust-patterns`, `rust-testing`, `qdrant-search-quality`, `agent-security-hardening` | `rust/patterns.md`, `rust/security.md`, `rust/testing.md`, `rust/coding-style.md` |
| **`web-fixer`** | `web/**` | `react-patterns`, `react-testing`, `typescript-patterns`, `vite-patterns`, `e2e-testing`, `web-design-guidelines` | `typescript/patterns.md`, `typescript/security.md`, `typescript/testing.md`, `typescript/coding-style.md` |
| **`db-ops-fixer`** | `migrations/**`, `infra/**`, `scripts/**`, `training/**` | `postgres-patterns`, `database-migrations`, `vllm-deploy-docker`, `verification-loop` | `common/security.md`, `common/performance.md`, `common/git-workflow.md` |

---

## 3. Delegation & Verification Contract

1. **Evidence Before Verdict (`verification-loop`):** Every worker must cite exact commands, exit codes, HTTP status codes, and observed counts. Unverified checks must be labeled `unverified — <missing check>`.
2. **Completion Contract (`rules/ecc/common/agents.md`):**
   - Workers post `@reviewer [done] <summary + evidence>` when finished (never fire-and-forget).
   - `reviewer` cross-verifies all 5 tester reports + git diff against `CONSTRAINTS.md`, then posts `@coordinator [done] <GO / CONDITIONAL GO / NO-GO>`.
   - Coordinator posts `[done] <summary>` (no `@`) when reporting final status so `monitor` goes quiet, and kills finished workers once the swarm is complete.
3. **Mandatory Pre-Commit Gates (Coordinator):**
   - `cargo fmt --all -- --check --config newline_style=Auto`
   - `cargo clippy --workspace --all-targets -- -D warnings`
   - `cargo test --workspace`
   - `web/`: `npm run typecheck`, `lint`, `test`, `build`, `check:bundle`, `check:offline`
   - `gitleaks detect --source . --redact --no-banner` (`0` leaks)
   - Update `progress.md` & `session-handoff.md` before committing.

---

## 4. Quick Launch Prompt

Use this prompt with `/swarm` to run an ECC-strict UAT verification swarm:

```text
/swarm Jalankan All-Layer UAT Verification Swarm menggunakan playbook .agents/ECC-SWARM-PLAYBOOK.md (100% skill & rules project dari affaan-m/ECC v2.2.3 + .agents/skills/):
1. prompt-tester
2. code-tester
3. user-tester
4. perf-tester
5. pentest-auditor
6. reviewer (+ monitor)
Target UAT: http://100.76.73.71:8080/app (read-only pada repo, zero secrets di output).
```
