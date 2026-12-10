# ECC + AddyOsmani Swarm Playbook — `ykztir-ncx-ai`

Standard multi-agent `/swarm` configuration combining **`affaan-m/ECC` (`v2.2.3`)** (stack-specific technical skills & rules) with **`addyosmani/agent-skills`** (SDLC engineering process skills), enforcing a strict **2–4 focused skills per worker** budget to keep context windows lean and sharp.

- **ECC Provenance:** [ECC-PROVENANCE.md](ECC-PROVENANCE.md) (`affaan-m/ECC` `v2.2.3`, commit `4adeee6732a12d1540f49a4d50a38ce8c97f9a53`)
- **Skill Roots:**
  - **Project-Local (`ECC` + Domain):** `c:\Users\Administrator\LLM\.agents\skills\<skill>\SKILL.md`
  - **Project-Local ECC Rules:** `c:\Users\Administrator\LLM\.agents\rules\ecc\<group>\<rule>.md`
  - **AddyOsmani SDLC Skills:** `C:\Users\Administrator\.gemini\config\plugins\agent-skills\skills\<skill>\SKILL.md`
- **Hard Guardrails:** [CONSTRAINTS.md](../CONSTRAINTS.md), `ADR-002` (Zero Direct Oracle 12c DB / Zero Siebel 16 SSH Execution), `ADR-003` (100% Pure Rust backend), zero secrets in logs/git, read-only testers vs disjoint-ownership builders/fixers.

---

## Playbook A — All-Layer UAT & Audit Swarm (6 Parallel Testers + Monitor)

| Worker | Role | AddyOsmani Process Skill (1) | ECC & Domain Stack Skills (2–3) | ECC Rules | Mode |
| :--- | :--- | :--- | :--- | :--- | :---: |
| **`ecc-prompt`** | Prompt, Context & Grounding | `source-driven-development` | `agent-eval`, `llm-evaluation`, `qdrant-search-quality` | `common/testing.md` | Read-only |
| **`ecc-code`** | Code & Quality Gates | `test-driven-development` | `rust-testing`, `react-testing`, `verification-loop` | `rust/coding-style.md`, `rust/testing.md`, `typescript/testing.md` | Read-only |
| **`ecc-user`** | User E2E & WCAG 2.2 AA | `accessibility-engineering` | `e2e-testing`, `react-patterns`, `web-design-guidelines` | `typescript/coding-style.md`, `typescript/patterns.md` | Read-only |
| **`ecc-perf`** | Performance, DB & Ops | `performance-optimization`, `observability-and-instrumentation` | `postgres-patterns`, `prompt-caching-strategy` | `common/performance.md` | Read-only |
| **`ecc-pentest`** | Security & Pentest | `security-and-hardening` | `security-review`, `agent-security-hardening`, `security-audit` | `common/security.md`, `rust/security.md`, `typescript/security.md` | Read-only |
| **`ecc-reviewer`** | Arch Review & Verdict Lead | `code-review-and-quality` | `agent-architecture-audit`, `rust-patterns`, `verification-loop` | `common/code-review.md`, `common/agents.md`, `rust/patterns.md` | Read-only |
| **`ecc-monitor`** | Stall Monitor | *(built-in `swarm_monitor`)* | — | — | Monitor |

---

## Playbook B — Feature / Fix Build Swarm (Disjoint Parallel Implementation)

Each builder owns a strictly disjoint file set and **never** runs `git commit` until `ecc-reviewer` + verification gates pass.

| Worker | Owned Paths (Disjoint) | AddyOsmani Process Skills | ECC Stack Skills | ECC Rules |
| :--- | :--- | :--- | :--- | :--- |
| **`spec-planner`** | `spec/**`, `tasks/**`, `docs/adr/**` | `spec-driven-development`, `planning-and-task-breakdown`, `api-and-interface-design`, `documentation-and-adrs` | `rust-patterns`, `postgres-patterns` | `common/agents.md` |
| **`rust-builder`** | `crates/**` | `incremental-implementation`, `debugging-and-error-recovery` | `rust-patterns`, `rust-testing`, `agent-security-hardening` | `rust/patterns.md`, `rust/security.md`, `rust/testing.md` |
| **`web-builder`** | `web/**` | `frontend-ui-engineering`, `accessibility-engineering` | `react-patterns`, `react-testing`, `typescript-patterns`, `vite-patterns` | `typescript/patterns.md`, `typescript/security.md`, `typescript/testing.md` |
| **`db-ops-builder`** | `migrations/**`, `infra/**`, `scripts/**`, `training/**` | `ci-cd-and-automation`, `deprecation-and-migration` | `postgres-patterns`, `database-migrations`, `vllm-deploy-docker` | `common/security.md`, `common/performance.md` |
| **`code-reviewer`** | Read-only diff audit | `code-review-and-quality`, `code-simplification` | `agent-architecture-audit`, `verification-loop` | `common/code-review.md`, `common/testing.md` |

---

## Playbook C — Go-Live / Release Swarm (`T9` GPU Cutover & `T10` Human UAT)

| Worker | Focus | AddyOsmani Process Skills | ECC & Domain Skills |
| :--- | :--- | :--- | :--- |
| **`gpu-cutover`** | Office NVIDIA GPU `vLLM` + LoRA `T9` (`TTFT <= 3.0s`, 16-turn compaction) | `performance-optimization`, `observability-and-instrumentation` | `vllm-deploy-docker`, `prompt-caching-strategy`, `agent-eval` |
| **`migration-drill`** | Backup/Restore bundle parity & zero-downtime cutover | `deprecation-and-migration`, `ci-cd-and-automation` | `postgres-patterns`, `database-migrations` |
| **`release-security`** | Pre-production security & secret hygiene gate | `security-and-hardening` | `security-review`, `security-audit`, `agent-security-hardening` |
| **`release-lead`** | Go-Live checklist, rollback plan, Owner Sign-Off pack | `shipping-and-launch`, `documentation-and-adrs` | `verification-loop` |

---

## Delegation & Verification Contract

1. **Context Hygiene:** Load only the 2–4 skills assigned to your role — never bulk-load unrelated skills.
2. **Evidence Before Verdict (`verification-loop`):** Every worker cites exact commands, exit codes, HTTP status codes, and observed counts; untested items must be marked `unverified — <missing check>`.
3. **Completion Contract (`rules/ecc/common/agents.md`):**
   - Testers/builders post `@ecc-reviewer [done] <summary + evidence>` (never fire-and-forget).
   - `ecc-reviewer` cross-verifies all reports against `CONSTRAINTS.md` and posts `@coordinator [done] <GO / CONDITIONAL GO / NO-GO>`.
   - Coordinator posts `[done] <summary>` (no `@`) so `ecc-monitor` goes quiet, runs pre-commit gates (`fmt`, `clippy`, `test`, `web` 6 gates, `gitleaks`), updates `progress.md` & `session-handoff.md`, and kills finished workers.

---

## Quick Launch Prompts

### A. UAT & Audit Swarm (ECC + AddyOsmani)
```text
/swarm Jalankan Playbook A (UAT & Audit Swarm — ECC + AddyOsmani) dari .agents/ECC-SWARM-PLAYBOOK.md:
1. ecc-prompt
2. ecc-code
3. ecc-user
4. ecc-perf
5. ecc-pentest
6. ecc-reviewer (+ ecc-monitor)
Target UAT: http://100.76.73.71:8080/app (read-only pada repo, zero secrets di output).
```

### B. Feature / Fix Build Swarm (ECC + AddyOsmani)
```text
/swarm Jalankan Playbook B (Feature/Fix Build Swarm — ECC + AddyOsmani) dari .agents/ECC-SWARM-PLAYBOOK.md untuk task: <deskripsi fitur/fix>.
Gunakan ownership disjoint (rust-builder, web-builder, db-ops-builder) + code-reviewer (+ ecc-monitor). Jangan git commit sebelum reviewer PASS.
```

### C. Go-Live / Release Swarm (`T9` GPU + `T10` Sign-Off)
```text
/swarm Jalankan Playbook C (Go-Live / Release Swarm — ECC + AddyOsmani) dari .agents/ECC-SWARM-PLAYBOOK.md untuk persiapan T9 GPU cutover & T10 Owner Sign-Off (no production deploy tanpa approval tertulis Owner).
```
