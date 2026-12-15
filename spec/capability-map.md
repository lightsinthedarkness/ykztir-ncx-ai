# Capability Map: MO NCX SOP Triage AI (`sop-triage-ai`) — Fase 1–3, Upgrade U1–U3 & UAT (100% Pure Rust Backend)

- **Design Reference:** [DESIGN.md](../DESIGN.md) (Design 2.5 — 100% Pure Rust On-Prem Siebel 16 / Oracle 12c Advisory)
- **ADR Reference:** [ADR-001](../docs/adr/ADR-001-hybrid-python-rust-and-jev-orchestrator.md), [ADR-002](../docs/adr/ADR-002-internal-siebel16-oracle12c-zero-db-advisory-and-knowledge-automation.md), & [ADR-003](../docs/adr/ADR-003-pure-rust-backend-workspace.md)
- **PRD Reference:** [PRD.md](../PRD.md) (PRD 2.5)
- **Status** F0 through F15, F5R1 and F1B are done. [Phase 2A](../tasks/PROMPT-AGY-PHASE-2.md) has not started.

## Module Table

| Module id | Stack / Crate | Responsibility | Depends on |
| :--- | :--- | :--- | :--- |
| `sop-ingestion` | **Rust** (`crates/sop-core` + `crates/sop-ingestion`: `zip`, `quick-xml`, `calamine`, `oxidize-pdf`/`lopdf`, `image`, `reqwest`) | Parser multimodal `.docx`/`.pdf`/`.xlsx`/`.pptx`, skrip, & `knowledge/domain-pack/` per segmen (`EBIS`/`RETAIL`/`WIBS`/`GENERAL`), *Command-Safe Chunker*, lokal Vision-LLM deskripsi *screenshot* `before/after`, penyimpanan aset gambar ke LocalFS/MinIO, & struct `IngestResult` | — |
| `sop-memory-rag` | **Rust** (`crates/sop-memory-rag`: `qdrant-client 1.20.0`, `fastembed 7.8.0` offline local-disk) | Hybrid Memory Engine: Qdrant 1.20+ 1× RPC `query_batch` (Dense `bge-m3` INT8 + BM25 Full-Text ber-stopword ID/EN + `strict_tokens` vector-ranked) + Rust RRF + Reranker opsional (`NoopReranker` default CPU; GPU opt-in) + Temporal Versioning (`doc_version`, `valid_from`, `valid_until`, `is_active`, `segment`, `role_acl`) mengonsumsi `IngestResult` | `sop-ingestion` |
| `triage-engine-api` | **Rust** (`crates/triage-engine`: `Axum`, `Rig`, `rmcp`, `sqlx`, `jsonwebtoken`) | 100% On-Prem 4-Stage Triage (`INTERVIEW → ANALYZE → CONFIRM → VERDICT`), *Offline-First Local Guided Router* (+ **Jev** opsional `E1`), **Zero Direct DB**, Office 2-Tier RBAC + *Immutable Audit Log*, Non-DB MCP Tools (`rmcp`: *Auto Handover Note*, *Auto SOP-Gap Detector*, *SOP Search*), Private LLM (`mistral.rs`/`vLLM`/`Ollama`), & Langfuse OTel | `sop-memory-rag` |
| `opendesign-web-portal` | **OpenDesign** (`web/` — Standalone Intranet App) | **Standalone Web App Mandiri berbasis OpenDesign** (intranet kantor, terpisah penuh dari `ncxall.my.id/dashboard`): Login Kantor, Chat Triage 4-tahap, Paste Log, *Auto Handover Note*, penampil blok CLI/query referensi & screenshot SOP, serta Panel Admin SOP & SOP-Gap | `triage-engine-api` |

## Build Order

```text
sop-ingestion (Rust) ──► sop-memory-rag (Rust) ──► triage-engine-api (Rust) ──► opendesign-web-portal (OpenDesign)
```

## Completed Fase 2, Fase 3, Upgrade Slices & On-Prem UAT Modules (`F5`–`F12`)

| Module id | Feature ID | Spec | Stack / Scope |
| :--- | :---: | :--- | :--- |
| `domain-pack-and-evals` | `F5` | [SPEC-domain-pack-and-evals.md](SPEC-domain-pack-and-evals.md) | `knowledge/domain-pack/` (4 dok), `evals/` (90 kasus golden dataset + Promptfoo harness) |
| `hermes-eval-loop` | `F6` | [SPEC-hermes-eval-loop.md](SPEC-hermes-eval-loop.md) | `crates/hermes-eval` (`hermes-eval-daemon`), Loop 2 sampling, clustering, isolated `git worktree` proposals |
| `graphiti-temporal-memory` | `F7` | [SPEC-graphiti-temporal-memory.md](SPEC-graphiti-temporal-memory.md) | PG `0008_temporal_memory.sql` bi-temporal episodes/edges, MCP tool #6, optional `Graphiti` sidecar |
| `self-hosted-automation` | `F8` | [SPEC-self-hosted-automation.md](SPEC-self-hosted-automation.md) | PG `0009_self_hosted_automation.sql`, `triage-automation` non-DB daemon, `/admin/automation` portal |
| `u1-runtime-intelligence` | `F9` | [SPEC-u1-runtime-intelligence.md](SPEC-u1-runtime-intelligence.md) | Qwen3 `<think>` filter, native tool-calling, `ProviderChain`, `HybridStructuredRouter`, offline `tokenizers`, GenAI OTel |
| `u2-self-rag-feedback-memory` | `F10` | [SPEC-u2-self-rag-feedback-memory.md](SPEC-u2-self-rag-feedback-memory.md) | OOS Domain-Pack floor, Self-RAG Verifier Critic, PG `0010_triage_feedback.sql` + UI, `VERDICT` episodic distillation |
| `u3-hermes-synthesis-durable-cache-ocr` | `F11` | [SPEC-u3-hermes-synthesis-durable-cache-ocr.md](SPEC-u3-hermes-synthesis-durable-cache-ocr.md) | LLM Skill Synthesizer + regression YAML draft, PG `0011_durable_jobs.sql` (`SKIP LOCKED`), `moka` caches, pure-Rust `ocrs`/`rten` OCR |
| `onprem-uat-and-admin-portal-u2-u3` | `F12` | [SPEC-onprem-uat-and-admin-portal-u2-u3.md](SPEC-onprem-uat-and-admin-portal-u2-u3.md) | `/admin/feedback` & `/admin/jobs` portal tabs, `infra/docker-compose.onprem.yml`, `infra/systemd/*.service`, `onprem-uat-smoke.sh`, `ONPREM-UAT-RUNBOOK.md` |
| `pre-uat-rc2-hardening` | `F13` | [SPEC-pre-uat-rc2-hardening.md](SPEC-pre-uat-rc2-hardening.md) | Pre-UAT RC2 hardening (7 P0 + 14 P1 + P2-1 across RAG, auth, SSRF, PDF/PNG, Hermes, tracing) |
| `pre-uat-rc3-closure` | `F14` | [SPEC-pre-uat-rc3-closure.md](SPEC-pre-uat-rc3-closure.md) | Pre-UAT RC3 closure (RustSec CVE upgrades, streaming/auth/DB/ops hardening, `SECURITY.md`) |
| `workflows-and-kanban` | `F15` | [SPEC-workflows-and-kanban.md](SPEC-workflows-and-kanban.md) | Visual Workflow Builder (`/admin/workflows`, Pure Rust DAG) & Unified Operations Kanban Board (`/admin/board`, PG `0014`–`0016`) |
| `evaluation-reliability-and-lf` | `F5R1` | [SPEC-F5-evaluation-reliability.md](SPEC-F5-evaluation-reliability.md) | Phase 1A Audit Remediation: LF portability (`P2-14`), observable state machine alignment (`P0-01`), fail-closed eval gate (`P0-02`), SSE eval parity (`P1-05` `evals/`) |
| `hermes-eval` | `F1B` | [SPEC-F1B-hermes-postgres-reliability.md](SPEC-F1B-hermes-postgres-reliability.md) | PostgreSQL findings, citation selection and proposal identity |
