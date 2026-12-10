# ECC (Everything Claude Code) Curated Integration Provenance

- **Upstream Repository:** `https://github.com/affaan-m/ECC`
- **Upstream Version:** `2.2.3`
- **Upstream Commit SHA:** `4adeee6732a12d1540f49a4d50a38ce8c97f9a53`
- **License:** MIT
- **Installed Date:** `2026-12-06`
- **Swarm Playbook:** [ECC-SWARM-PLAYBOOK.md](ECC-SWARM-PLAYBOOK.md) (100% project-local ECC skill & rule binding for `/swarm` UAT & fix waves)
- **Curation Strategy:** Stack-scoped install for `ykztir-ncx-ai` (100% Pure Rust backend + OpenDesign React/TypeScript/Vite frontend + PostgreSQL + MCP + Agentic/RAG/Security). Excludes 230+ unrelated language/domain skills (Swift, Laravel, Java, Kotlin, Blender, Godot, DeFi, etc.) to preserve context window efficiency.

## Installed Curated ECC Skills (16 in `.agents/skills/`)
- **Rust:** `rust-patterns`, `rust-testing`
- **Frontend (`web/`):** `typescript-patterns`, `react-patterns`, `react-testing`, `vite-patterns`, `e2e-testing`
- **Database:** `postgres-patterns`, `database-migrations`
- **Agentic / MCP / Eval:** `mcp-server-patterns`, `agent-security-hardening`, `agent-architecture-audit`, `agent-eval`, `prompt-caching-strategy`
- **Verification & Security:** `verification-loop`, `security-review`

*(Preserved existing workspace skills without collision, e.g. `agent-self-evaluation`, `find-skills`, `qdrant-search-quality`, `langfuse`, `promptfoo-evals`.)*

## Installed Curated ECC Rules (21 files in `.agents/rules/ecc/`)
- `README.md`
- `common/` (10): `agents.md`, `code-review.md`, `coding-style.md`, `development-workflow.md`, `git-workflow.md`, `hooks.md`, `patterns.md`, `performance.md`, `security.md`, `testing.md`
- `rust/` (5): `coding-style.md`, `hooks.md`, `patterns.md`, `security.md`, `testing.md`
- `typescript/` (5): `coding-style.md`, `hooks.md`, `patterns.md`, `security.md`, `testing.md`

## ECC Compliance Audit Summary (`2026-12-06`)
| ECC Domain | Status | Evidence / Alignment Action |
| :--- | :---: | :--- |
| Rust Security & Unsafe (`rules/rust/security.md`) | **PASS** | `0 unsafe`, `0 dbg!`, `0 openssl-sys`, `0` banned Oracle/SSH crates; added [deny.toml](../deny.toml) & [.github/dependabot.yml](../.github/dependabot.yml). |
| Rust Formatting & Lint (`rules/rust/coding-style.md`) | **PASS** | `cargo fmt --check` & `cargo clippy --workspace --all-targets -- -D warnings` enforced in CI + `init.sh`; added [rustfmt.toml](../rustfmt.toml) & [.editorconfig](../.editorconfig). |
| TypeScript & React Hygiene (`rules/typescript/*`) | **PASS** | `0 console.log`, `0 : any`, `0 dangerouslySetInnerHTML` in `web/src/`; strict `tsc --noEmit` + ESLint `--max-warnings 0`. |
| Testing & Coverage >= 80% (`rules/common/testing.md`) | **PASS** | Rust `cargo llvm-cov` `80.34% >= 80%`, `web/` `288/288` tests `>= 80%` per-file across stmts/branch/funcs/lines, Playwright E2E `7/7`, `evals` `255/255`. |
| Secret Scanning (`rules/common/security.md`) | **PASS** | `gitleaks 8.30.1` (`0 leaks`) across all installed ECC skills/rules and full git history. |
| File Size Soft Ceiling `<= 800` lines (`rules/common/coding-style.md`) | **TRACKED (Post-UAT)** | 5 Rust modules exceed 800 lines (including inline `#[cfg(test)]` suites): `crates/triage-engine/src/api/handlers/sessions.rs` (1690), `crates/triage-engine/src/memory/service.rs` (1362), `crates/triage-engine/src/agent/agent_loop.rs` (1303), `crates/triage-engine/src/db/repositories/hermes.rs` (1276), `crates/sop-memory-rag/src/transport.rs` (1110). Deferred cleanly until after UAT pilot to preserve RC2 stability. |
