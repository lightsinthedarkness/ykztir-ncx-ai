# CLAUDE.md — Operating Instructions for External Harnesses (DSH / ZCode Desktop)

Read `AGENTS.md` and `CONSTRAINTS.md` before doing anything in this repository.

## Worker vs Reviewer Protocol
- **External workers (DSH / ZCode Desktop):** Work strictly on a feature branch (e.g. `feat/triage-engine-api`), one task per commit, following TDD (`RED -> GREEN -> REFACTOR`). Never push or merge directly to `main`, never weaken `CONSTRAINTS.md` or `ADR-001..003`, and never touch `C:\Users\Administrator\web`.
- **Antigravity (AGY):** Performs adversarial review, independent verification, and merges approved branches to `main`.

## Rust Build & Verification on `lightvela-vm`
This Windows workstation has no MSVC Build Tools; run all Rust verification gates on `lightvela-vm` (`100.125.114.51`, passwordless SSH via Tailscale) using:
- **PowerShell:** `powershell -ExecutionPolicy Bypass -File .\scripts\vm-cargo.ps1 [-PullLock] -CargoCmd "cargo fmt --all -- --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace && cargo llvm-cov --workspace --fail-under-lines 80 && gitleaks detect --source . --redact --no-banner"`
- **Git Bash:** `bash ./scripts/vm-cargo.sh [--pull-lock] "cargo fmt --all -- --check && ..."`
