# AGENTS.md — MO NCX SOP Triage & Internal Autonomous AI (`LLM` — 100% Pure Rust)

Short operating map for AI coding agents working in `c:/Users/Administrator/LLM`.
Read `CONSTRAINTS.md` before writing code. Do not weaken it to make a change pass.

## Authoritative Docs
- Intent: [docs/intent/sop-triage-ai.md](docs/intent/sop-triage-ai.md)
- Architecture (Design 2.5 — 100% Pure Rust): [DESIGN.md](DESIGN.md), [ADR-001](docs/adr/ADR-001-hybrid-python-rust-and-jev-orchestrator.md), [ADR-002](docs/adr/ADR-002-internal-siebel16-oracle12c-zero-db-advisory-and-knowledge-automation.md), & [ADR-003](docs/adr/ADR-003-pure-rust-backend-workspace.md)
- Product Requirements (PRD 2.5): [PRD.md](PRD.md)
- Infra & Evals: [infra/HARDWARE-SIZING.md](infra/HARDWARE-SIZING.md), [docs/runbooks/ONPREM-UAT-RUNBOOK.md](docs/runbooks/ONPREM-UAT-RUNBOOK.md), [knowledge/domain-pack/README.md](knowledge/domain-pack/README.md), [evals/README.md](evals/README.md)
- Quality Contract: [CONSTRAINTS.md](CONSTRAINTS.md)
- Module Map: [spec/capability-map.md](spec/capability-map.md)
- State & Progress: [feature_list.json](feature_list.json), [progress.md](progress.md)

## Startup Workflow (Every Session)
1. Read `progress.md` and `feature_list.json` to identify the **single** active feature/module.
2. Read `CONSTRAINTS.md` and the active module spec in `spec/SPEC-<module>.md`.
3. Run `powershell -ExecutionPolicy Bypass -File .\init.ps1` (or `./init.sh`) to verify baseline health.
4. Follow the gated skill pipeline strictly — never skip from Spec to Code without Plan & Tasks approval.

## Mandatory Skill Pipeline (`superpowers` + `addyosmani/agent-skills`)
- **Define:** `interview-me` → `brainstorming` → `doubt-driven-development`
- **Specify:** `spec-driven-development` + `api-and-interface-design` + `constraint-driven-development`
- **Plan:** `planning-and-task-breakdown` + `writing-plans` + `source-driven-development`
- **UI Design (Module 4):** **OpenDesign** standalone Web App (`opendesign-web-portal`, terpisah penuh dari `ncxall.my.id/dashboard`)
- **Build & Verify:** `incremental-implementation` + `test-driven-development` (RED → GREEN → REFACTOR) + `observability-and-instrumentation` + `verification-before-completion`
- **Review & Ship:** `code-review-and-quality` + `security-and-hardening` + `code-simplification` + `documentation-and-adrs`

## Project Domain & ECC Skills (`.agents/skills/` — 45 Installed)
- **Strict QA & Test Audit Pack (Top-Starred):** `gstack-qa` (`qa`) & `gstack-qa-only` (`qa-only`) (`garrytan/gstack@aca69b8f54cc`, 143.7k★), `webapp-testing` (`anthropics/skills@c82f95bc9d46`, 207.3k★), `test-gap-audit` (`github/awesome-copilot@661f6a79af55`, 42.1k★)
- **ECC Harness (`affaan-m/ECC` `v2.2.3`, rules at `.agents/rules/ecc/{common,rust,typescript}/`, provenance [ECC-PROVENANCE.md](.agents/ECC-PROVENANCE.md)):**
  - *Rust & DB:* `rust-patterns`, `rust-testing`, `postgres-patterns`, `database-migrations`
  - *Frontend (`web/`):* `typescript-patterns`, `react-patterns`, `react-testing`, `vite-patterns`, `e2e-testing`
  - *Agentic, MCP, Security & Verification:* `mcp-server-patterns`, `agent-security-hardening`, `agent-architecture-audit`, `agent-eval`, `prompt-caching-strategy`, `verification-loop`, `security-review`
- **Cloudflare Multi-Phase Security Audit:** `security-audit` (`cloudflare/security-audit-skill`, `AI-AND-LLM.md`, `WEB-PROTOCOL-AND-AUTH.md`, `DATA-ISOLATION-AND-LIFECYCLE.md`, `validate-findings.cjs`)
- **Discovery & Visual Docs:** `find-skills`, `archify`, `archify-pr`
- **RAG & Retrieval Patterns:** `qdrant-search-quality`, `rag-implementation`, `hybrid-search-implementation` *(plus legacy pattern refs: `docling`, `langchain-rag`, `deep-agents-memory`)*
- **Inference & Orchestration Patterns:** `vllm-deploy-docker` *(plus legacy pattern refs: `langgraph-fundamentals`, `langgraph-persistence`, `langgraph-human-in-the-loop`, `fastapi`)*
- **Module 4 (`web/` — `opendesign-web-portal`):** `frontend-design`, `web-design-guidelines`, `design-brief`, `workers-best-practices`
- **Observability, Testing & Eval:** `langfuse`, `llm-evaluation`, `agent-self-evaluation`, `promptfoo-evals` *(plus legacy refs: `python-testing-patterns`, `deepeval`)*

## Rust Workspace Crates (`ADR-003`)
- **Shared Core & Fixtures:** `crates/sop-core` (`serde`, `schemars`, `chrono`, `sha2`, `thiserror`) + `crates/sop-test-support`
- **Module 1 (`crates/sop-ingestion`):** `zip`, `quick-xml`, `calamine`, `pdf-extract`/`lopdf`, `image`, `encoding_rs`, `ocrs`/`rten` (pure-Rust OCR), `reqwest`, `clap`
- **Module 2 (`crates/sop-memory-rag`):** `qdrant-client` (`1.20.0`), `fastembed` (`7.8.0` `rustls-tls`, offline local-disk), `moka` (`0.12`), `uuid`, `tracing` *(tanpa `rig-qdrant`; `SopRetriever` dibungkus langsung oleh `rig-core` di Modul #3)*
- **Module 3 (`crates/triage-engine`):** `axum`, `tokio`, `rig-core` (`0.47.1`), `rmcp` (`1.4.0`), `sqlx`, `tokenizers` (`0.23`), `moka` (`0.12`), `jsonwebtoken`, `argon2`, `opentelemetry-otlp` *(termasuk binary `triage-api`, `triage-automation`, & `triage-mcp`)*
- **Loop 2 Eval (`crates/hermes-eval`):** `hermes-eval-daemon` — continuous evaluation, LLM skill synthesizer, anonymized golden regression case drafter, & isolated `git worktree` proposal branches (tanpa `TRIAGE_JWT_SECRET`)

## Verification Commands
On Windows (no local MSVC linker), execute Rust gates on `lightvela-vm` via `powershell -ExecutionPolicy Bypass -File .\scripts\vm-cargo.ps1 [-PullLock] -CargoCmd "..."` (or `bash ./scripts/vm-cargo.sh [--pull-lock] "..."` in Git Bash):
```powershell
./init.sh
powershell -ExecutionPolicy Bypass -File .\init.ps1
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo llvm-cov --workspace --fail-under-lines 80
gitleaks detect --source . --redact --no-banner
100x verify status
```

## Scope Rules
- **One feature at a time:** Work strictly on one unfinished feature in `feature_list.json` following `spec/capability-map.md` build order.
- **Stay in scope:** Never mix unrelated refactors, skip Spec/Plan gates, or touch `C:/Users/Administrator/web`.
- **Zero Direct DB / Zero Prod Execution (`ADR-002`):** Never add Oracle 12c DB drivers (`oracle`/`sibyl`/`oci`) or Siebel 16 SSH exec crates to `Cargo.toml`.
- **Never commit secrets or real customer/server credentials** (including passwords found inside sample SOP docs) into code, tests, docs, or git.
- **Never weaken `CONSTRAINTS.md`** or skip failing tests to reach green.
- **No production deploy without explicit Owner approval.**
- **Explicit Owner approval required for any action outside the active context:** Never provision, modify, or deploy services/containers to another VM/host (e.g., `oracle-vm`, `muse-docker`, or any host outside the explicitly requested target), or add out-of-scope phases to worker/Orca mandates, without explicit Owner confirmation first.

## Strict Step & Phase Discipline (Non-Negotiable)
1. **Review, Audit, Debug & Zero-Error Gate:** Never advance to the next step or task without completing review, adversarial audit, debugging, and verifying **zero errors** on the current step.
2. **No Next Step While Current Step Is Incomplete:** Never start the next step if any acceptance criterion, test, or verification gate of the current step is still incomplete or unverified.
3. **No Next Phase or Step Skipping:** Never advance to the next phase, merge a module as "done", or skip any step if a preceding step in the checklist/spec was not executed. If a skipped step is discovered, **immediately return to that step/phase** and complete it before moving forward.
4. **Strict Sequential Execution:** Every process has an explicit step-by-step checklist and phase order (`spec/` → `tasks/plan-*.md` → `tasks/todo-*.md` → `feature_list.json`); skipping any step or downgrading a required acceptance criterion to "optional" is forbidden.

## Definition of Done
A feature is **done only when**:
- Target behavior meets all acceptance criteria in its `spec/SPEC-<module>.md`.
- Required verification (`./init.sh` / `init.ps1`, `cargo fmt --check`, `cargo clippy -D warnings`, `cargo test --workspace`, `cargo llvm-cov >= 80%`, `gitleaks`) actually ran and passed.
- **Verification Evidence** (command and output) is recorded in `feature_list.json` and `progress.md`.
- The repository remains clean and restartable from `./init.sh` / `init.ps1`.

## End of Session
Before ending a session:
1. Re-run verification and record observed output in `progress.md` and `feature_list.json`.
2. Update `session-handoff.md` with `Last Updated`, `Current Objective`, `Blockers`, `Files`, and `Recommended Next Step`.
3. Leave a clean, restartable git state for the next session.
