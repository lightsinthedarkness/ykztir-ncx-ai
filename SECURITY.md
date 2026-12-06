# Security Policy — `ykztir-ncx-ai`

## Supported Versions

| Version | Status |
| :--- | :--- |
| `main` / `v1.0.0-uat-rc*` | Active UAT hardening & security support |

## Security Architecture & Invariants

`ykztir-ncx-ai` is an internal, offline-capable, **advisory-only** MO NCX SOP triage assistant built on strict defense-in-depth invariants (see [CONSTRAINTS.md](CONSTRAINTS.md) and [ADR-002](docs/adr/ADR-002-internal-siebel16-oracle12c-zero-db-advisory-and-knowledge-automation.md)):

- **Zero Direct Production DB / Zero SSH Execution:** Oracle 12c drivers (`oracle`, `sibyl`, `oci`, `oci-sys`, `odpic-sys`) and SSH crates (`ssh2`, `russh`, `openssh`, `thrussh`, `libssh-rs`, `async-ssh2-tokio`) are banned in `deny.toml` and verified by CI (`zero_db_policy`) and `100x verify`.
- **100% Pure-Rust TLS (`rustls`):** Zero `openssl-sys` or `openssl` dependencies across the workspace.
- **Immutable Policy & Tamper-Evident Audit:** `soul.md` integrity is enforced via `TRIAGE_SOUL_SHA256` on startup and on every segment load before cache lookup; `audit_log` uses cryptographic hash chaining plus PostgreSQL triggers and non-superuser role (`triage_app`) `UPDATE`/`DELETE`/`TRUNCATE` revocations.
- **Least-Privilege Runtime Isolation:** `triage-automation` and `hermes-eval-daemon` never receive `TRIAGE_JWT_SECRET`; Hermes Loop 2 operates strictly inside isolated `git worktree` directories with empty `core.hooksPath` and requires human approval + benchmark floor (`Recall@5 >= 0.90`, `Faithfulness >= 0.95`).
- **Offline Intranet Web Portal:** Memory-only JWT sessions (no `localStorage`/`sessionStorage`/`cookie`), strict CSP (`default-src 'self'`), no `rehype-raw`, zero external CDNs or telemetry.

## Reporting a Vulnerability

**Do NOT open a public GitHub issue for security vulnerabilities.**

Please report suspected vulnerabilities privately using **GitHub Security Advisories** ("Report a vulnerability" under the repository's **Security** tab) or contact the repository owner directly through internal channels.

Include:
1. Affected component (`crates/*`, `web/`, or `infra/`) and commit SHA / release tag.
2. Concrete reproduction steps or minimal sanitized PoC (never include real customer data, production IPs, or live credentials).
3. Impact assessment and any suggested remediation.

### Response Targets
- Initial acknowledgment: within **2 business days**
- Triage & severity confirmation: within **5 business days**
- Remediation target for confirmed Critical/High issues: prioritized in the next release candidate before UAT/production sign-off.
