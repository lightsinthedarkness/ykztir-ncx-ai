# Progress Log — NCX Triage & Internal Self-Evolving Autonomous AI (`ykztir-ncx-ai`)

- **Last Updated:** `2026-11-28T01:10:00+07:00`
- **Current State:** Pre-coding 100% complete (**Design 2.5 / PRD 2.5 / ADR-003 — 100% Pure Rust Backend Workspace** hardened via `doubt-driven-development` 19/19 findings + `source-driven-development` + `documentation-and-adrs`; cross-model skipped per Owner; paused at Coding Gate pending `rustup`).

## What Was Completed (2026-11-26 — 2026-11-27)
- **Foundation & Architecture (`F0-foundation-docs`):**
  - Locked **Design 2.5 / PRD 2.5 / ADR-003 (100% Pure Rust Backend)** + **ADR-002 (On-Prem Siebel 16 / Oracle 12c Zero-Direct-DB Advisory)**:
    - Unified all 3 backend modules into one Rust Cargo Workspace (`crates/sop-core`, `crates/sop-ingestion`, `crates/sop-memory-rag`, `crates/triage-engine`) backed by verified top-star Rust repos (`zip-rs/zip2`, `tafia/quick-xml`, `tafia/calamine`, `J-F-Liu/lopdf`, `qdrant/rust-client`, `0xPlaygrounds/rig`, `Anush008/fastembed-rs`, `tokio-rs/axum`, `launchbadge/sqlx`, `modelcontextprotocol/rust-sdk` `rmcp`, plus Pure-Rust inference option `EricLBuehler/mistral.rs` / `huggingface/candle`).
    - Zero Python runtime required on office server; unified `CONSTRAINTS.md` blocking gates (`cargo fmt`, `cargo clippy -D warnings`, `cargo test`, `cargo llvm-cov >= 80%`, `zero_db_policy`, `jev_redaction`, `gitleaks`).
    - Converted `spec/SPEC-sop-ingestion.md`, `tasks/plan.md`, and `tasks/todo.md` to 100% Pure Rust while preserving all 14 hardened adversarial security/correctness findings.
    - Regenerated Archify Design 2.5 Architecture dual-theme SVGs & HTML (`showcase`, 0 diagnostics).
- **Module 1 Pre-Coding (`F1-sop-ingestion`):**
  - Ready for Phase 4 TDD (`crates/sop-core` + `crates/sop-ingestion`) once `rustup` is installed.

## Verification Evidence
- `init.ps1`: PASS (Design 2.5, ADR-001/002/003, infra/evals/domain-pack verified; reports `[WARN] Rust toolchain not installed yet`).
- `validate-harness.mjs`: 100/100 (all 5 subsystems 5/5).
- `gitleaks detect --source . --redact --no-banner`: 0 leaks found.
- Full repo audit & drift scan: 0 broken links, 0 stale Python/Docling/Design 2.4 active claims, 0 SVG stale hits.

## Next Step
- **STOPPED AT CODING GATE** per Owner instruction. Next step when Owner says go: install `rustup` (`winget install Rustlang.Rustup`) and begin Phase 4 TDD Task 1 (`Cargo.toml` workspace + `crates/sop-core`).

## 2026-11-28 — Full-doc review & reconcile
- Review isi penuh semua dokumen inti; perbaikan diterapkan (commit 6496142 + lanjutan): Asset Review Gate, doc_id eksplisit, scrubber shared di sop-core (+input_scrub guard), Task 4 dipecah 4a-4d, perintah cargo -p, penyeragaman mistral.rs, audit log append-only, TLS/JWT, backup & rate limit, Spike S1-S3.
- Lisensi crate PDF terverifikasi via crates.io API: oxidize-pdf 5.6.1 MIT, pdf-extract 0.12.1 MIT, lopdf 0.47.0 MIT.
- Masih terbuka (butuh pengukuran, bukan dokumen): Spike S1 (PDF), S2 (latensi reranker), S3 (VRAM/TTFT). Coding Gate tetap tertutup.

## 2026-11-28 — Dev/Smoke-Test Stack terpasang di lightvela-vm (Tailscale 100.76.73.71)
- Terpasang & terverifikasi di VM Ubuntu 26.04.1 (2 vCPU, 7.4 GB RAM, tanpa GPU): rustc 1.100.1, cargo 1.100.1, rustfmt, clippy, llvm-tools-preview, cargo-llvm-cov 0.9.2, gitleaks 8.30.1, repo ~/ykztir-ncx-ai (feat/sop-ingestion c153011).
- Layanan aktif (systemd, Tailscale-only 100.76.73.71): ykztir-mistralrs (mistral.rs v0.9.5 Pure Rust + lokal Qwen3-1.7B-Q8_0.gguf, port 8000), ykztir-qdrant (Qdrant Pure Rust, port 6333/6334), postgresql 18.6.
- Bukti verifikasi: bash ./init.sh di VM PASS ([OK] Rust detected); tes dari PC Windows via Tailscale PASS (Qdrant readyz OK, /v1/models loaded, /v1/chat/completions 3.1s). Sisa resource VM: 15 GB disk, 2.2 GB RAM available. Coding Gate tetap tertutup.

## 2026-11-29 — Module #1 (F1-sop-ingestion) Complete & Verified (100% Pure Rust)
- Implemented Tasks 1-6 via TDD (RED->GREEN->REFACTOR) across Cargo.toml, crates/sop-core, crates/sop-test-support, & crates/sop-ingestion on branch feat/sop-ingestion.
- Fresh-context adversarial code review (subagent ec3618cf) surfaced 2 Critical + 6 Important findings (DOCX section-anchor off-by-one, nested <w:p> textbox stack, CLI --segment EBIS ignore_case, Secret Scrubber edge cases, heading/path scrubbing, 0-image re-ingest cleanup, PDF/image/vision memory caps, DNS pinning & limit tests) — all 8 fixed via TDD RED->GREEN in one pass (8 Minor findings deferred).
- Observed Verification Evidence (lightvela-vm rustc 1.100.1): cargo fmt --all -- --check PASS; cargo clippy --workspace --all-targets -- -D warnings PASS (0 warnings); cargo test --workspace 44/44 PASS; cargo test -p sop-core secret_scrubber 7/7 PASS; cargo test zero_db_policy 1/1 PASS; cargo llvm-cov --workspace --fail-under-lines 80 PASS (81.83% lines, 86.77% functions); gitleaks 0 leaks; bash ./init.sh PASS.
