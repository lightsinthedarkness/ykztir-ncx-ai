# Progress Log — NCX Triage & Internal Self-Evolving Autonomous AI (`ykztir-ncx-ai`)

- **Last Updated:** `2026-12-02T00:16:00+07:00` (`Asia/Jakarta`)
- **Active Branch:** `main` (Phase 1 `F0`–`F4` + **P0 AI Runtime Wiring** 100% DONE, audited, zero skipped gates, merged from `feat/p0-ai-runtime-wiring`)
- **Current State:** **PHASE 1 (`F0`–`F4`) + P0 AI RUNTIME WIRING 100% COMPLETE WITH ZERO SKIPPED GATES!** Grounded `<sop_chunk>` injection, multi-turn `triage_messages` + `ContextCompactor`, `AgentLoop` + `RegistryToolExecutor` (`TOOL_RECEIPT`), true SSE streaming (`LocalModelClient` + hardened `SecretStreamScrubber` + `TokenForwarder`), and `TRIAGE_RERANKER_*` env support all verified green (`81.49%` `llvm-cov`, live E2E `255.68s` PASS, `bash ./init.sh` PASS, `0` leaks). Next active module: **`F5-domain-pack-and-evals`**.

---

## 1. Completed Tasks — Detailed Record

### `F0-foundation-docs` (2026-11-26 — 2026-11-29) — DONE
- Locked **Design 2.5 / PRD 2.5 / ADR-001, ADR-002, ADR-003** (100% Pure Rust backend workspace, Zero Direct Oracle 12c DB / Zero Siebel 16 SSH Execution, On-Prem/Intranet First, Domain Context Pack, Office 2-Tier RBAC `user_kantor`/`admin_sop`, Standalone OpenDesign Web Portal).
- Hardened specs & constraints via full-doc review (`6496142`, `c153011`, `0866f44`):
  - **Asset Review Gate** (`PendingReview -> Approved`), **explicit `doc_id` revision binding** (`--doc-id`), **shared `sop-core` Secret Scrubber** across ingest/chat/audit/trace, **Fast Path** (`INTAKE -> ANALYZE -> CONFIRM`), **Agent-Loop Hardening** (stop conditions 6–8 steps / 60s / 3× no-progress, 75% context compaction, tool error-as-observation, cryptographic tool receipts in `prev_hash` append-only Postgres audit log, provider fallback chain, tolerant tool-call parser), backup/rate-limit targets (`infra/HARDWARE-SIZING.md` §2b), human judge calibration 20–30% (`evals/README.md`), and Spikes S1–S3.
- Built & validated **4 Archify Showcase Diagrams** (`ff78b62`, `5390e0c`): Architecture, Lifecycle, RAG Dataflow, End-to-End Triage Sequence (HTML + dual-theme dark/light SVGs).
- Provisioned dev & smoke-test environment on **`lightvela-vm` (`100.76.73.71`, Tailscale-only)**: `rustc 1.100.1`, `cargo-llvm-cov 0.9.2`, `gitleaks 8.30.1`, `mistral.rs` v0.9.5 (`Qwen3-1.7B-Q8_0.gguf` offline local, `:8000`, verified 3.1s from Windows PC), `Qdrant` (`:6333/:6334`), `PostgreSQL 18.6`.

### `F1-sop-ingestion` (2026-11-29, Branch `feat/sop-ingestion`) — DONE
| Task | Commit | Summary of Work Completed |
| :--- | :---: | :--- |
| **Task 1** | `9932d09` | Scaffolded Rust 2021 Cargo Workspace (`Cargo.toml`, `crates/sop-core`, `crates/sop-test-support`, `crates/sop-ingestion`); implemented all public `serde` + `schemars::JsonSchema` models, `NonZeroU32` `doc_version`, `AssetReviewStatus::PendingReview`, `SCREAMING_SNAKE_CASE` error codes, `make_doc_id` (≤64 chars, ext-qualified), `sha256_*`, synthetic fixture builders, & `zero_db_policy` guard (`8/8` tests). |
| **Task 2** | `30961aa` | Implemented shared `crates/sop-core/src/scrubber.rs` (`secret_scrubber` + negative tests) and async Windows-safe `assets.rs` (`LocalFsAssetStore` & `MinioAssetStore`, traversal/reserved-name/symlink checks before `create_dir_all`, atomic temp-file rename, `v1`/`v2` isolation, rollback `delete_version_dir()`) (`11` tests). |
| **Task 3** | `4707780` | Implemented hardened async `vision.rs` (`NoopVisionCaptioner` + `OpenAiCompatibleVisionCaptioner` with `.no_proxy()`, `redirect::Policy::none()`, DNS pre-resolve + IP pinning, unconditional public/IMDS/IPv4-mapped IPv6 block, `max_tokens=300`, 1× `5xx`-only retry, 3-failure circuit breaker) + **Checkpoint 1** (`26/26` PASS). |
| **Task 4a** | `b8a88dc` | Implemented `parser/mod.rs` (`ResourceLimits` + bounded ZIP decompression-bomb guard + `normalize_image_bytes`) & `parser/docx.rs` (run concat, `styles.xml` `<w:outlineLvl>`, Markdown tables, DrawingML+VML, `TargetMode="External"` rejection). |
| **Task 4b** | `8086f81` | Implemented `parser/pptx.rs` (`<p:sldIdLst>` slide ordering + `../media/` resolution) & `parser/xlsx.rs` (`calamine 0.38` + `xl/media/*` + `max_xlsx_cells`). |
| **Spike S1 + Task 4c** | `16930ef` | Locked `pdf-extract 0.12` + `lopdf 0.42` + `image` PNG re-encode (MIT); implemented `parser/pdf.rs` (born-digital text, raw `/FlateDecode` XObject → PNG, 0-text scanned PDF support, encrypted/corrupt rejection). |
| **Task 4d** | `b920998` | Implemented `parser/script.rs` (`.md`, `.yaml`, `.yml`, `.sh`, `.sql`, `.xml` with `encoding_rs` UTF-8/UTF-16 BOM + binary NUL rejection before `Windows-1252`). |
| **Task 5** | `6201dba` | Implemented UTF-8 char-safe `chunker.rs` (`CommandSafeChunker`: `CodeCli` classification, overlap-safe atomic blocks, `\n`-only split >4800, positional `block_index` asset linking with 0 orphans, single `valid_from`, Vision-independent `content_sha256`). |
| **Task 6** | `4db78cf` | Implemented streaming async `pipeline.rs` (immediate image buffer drop + mid-doc rollback + `--doc-id` override) & `main.rs` (`clap` CLI) + **Checkpoint 2** (`40/40` PASS, `81.07%` line coverage). |
| **Final Adversarial Review & Fix Pass** | `6fbb196` | Fresh-context `code-reviewer` (`ec3618cf`) caught **2 Critical + 6 Important** bugs; all 8 fixed via TDD RED→GREEN in one pass (DOCX off-by-one anchor & nested `<w:p>` textbox stack + `<mc:Fallback>` skip, CLI `--segment EBIS` `ignore_case`, scrubber `<>`/`-storepass=`/`db_password=`/`<Password/>`/HTTP URL fixes, heading/path scrubbing, 0-image re-ingest cleanup, sequential PDF + bounded `flate2` + `image::Limits` 32 MiB + VLM 1 MiB response cap, full regression tests). **8 Minor findings deferred.** |
| **Merge to `main` & VM Sync** | `d99f40d` | Fast-forward merged `feat/sop-ingestion` → `main`, pushed `origin/main`, synced `lightvela-vm` (`init.sh` PASS, `44/44` tests PASS, `gitleaks` 0 leaks), branched `feat/sop-memory-rag`. |

### `F2-sop-memory-rag` (2026-11-29, Branch `feat/sop-memory-rag`) — DONE & APPROVED
- **Spikes S2 & S2b + Two-Pass Spec Audits (`728aaad`, `ea1567b`, `f7c6e87`):** Measured `bge-m3` INT8 (`28.6 ms` p95 embed+hybrid), calibrated `min_dense_cosine = 0.52` / `min_bm25_solo_score = 3.0` / `min_lexical_floor_cosine = 0.45`, locked `max_length = 1024`, `NoopReranker` default on CPU, offline local-disk ONNX loading (`rustls-tls`, zero `hf-hub`), and reconciled all cross-doc updates.
- **Phase 2–3 Plan & Checklist (`3eef452`):** Authored [tasks/plan-sop-memory-rag.md](tasks/plan-sop-memory-rag.md) & [tasks/todo-sop-memory-rag.md](tasks/todo-sop-memory-rag.md) (6 vertical-slice TDD tasks).

| Task | Commit | Summary of Work Completed |
| :--- | :---: | :--- |
| **Task 1** | `015c980` | Added `crates/sop-memory-rag` (`qdrant-client 1.20.0`, `fastembed 7.8.0` `rustls-tls`, `uuid`, `tracing`), `error.rs`, `models.rs` (redacted `api_key` `Debug`, finite/range validators, `validate_for_reranker`), `tests/validation_test.rs`, UTF-8 `Cargo.lock` (`zero_db_policy` PASS). |
| **Task 2** | `9756303` | Implemented `tokens.rs`: `extract_strict_tokens` (`(?i)` Priority 1–2 `ORA-*`/`SBL-*`/`S_*`/`CX_*`/`EIM_*` > anchored Priority 3 paths, cap 64), ID/EN `custom_stopwords()` preserving negations, scrubbed `build_lexical_text`, scoped UUIDv5 `chunk_point_id`, safe `cosine_similarity`. |
| **Task 3 / CP 1** | `542acf1` | Implemented thin `QdrantTransport` trait + `QdrantGrpcTransport` + pure filter/query/payload/named-vector helpers (`transport.rs`), `DenseEmbedder` (`embedder.rs`), and `Reranker` + `NoopReranker` (`reranker.rs`). |
| **Task 4** | `0897392` | Implemented `QdrantSopStore<T, E>` (`store.rs`): fallible `new()`, idempotent `ensure_collection()` + `SCHEMA_MISMATCH`, strict step-1 validation, `Weak` per-`doc_id` lock + `retain()`, 7-step upsert-before-deactivate + O(1) `ingest_run_id` prune + `Err(PartialUpsert)` with `partial_report`, length-sorted batching (`batch=1` > 1500 chars), `archive_document`, `active_version`, `health_check` + `tests/versioning_test.rs`. |
| **Task 5** | `b2b2763` | Implemented `HybridRetriever<T, E, R>` (`engine.rs`): fallible `new()`, fail-closed reranker/ACL/segment filters on every `query_batch` leg, Leg B `VectorsSelector(["dense"])` exact Rust cosine, Leg C `Query::new_nearest` vector-ranked `strict_tokens`, calibrated `NoSopMatch` gate, composite key `(doc_id, doc_version, chunk_id)` RRF/dedup, `find_similar_active_documents`, offline `retrieval_recall >= 90%` + `tests/retrieval_gate_test.rs`. |
| **Task 6** | `b3a1bf9` | Implemented offline local-disk `LocalBgem3Embedder` (`Bgem3Embedding::try_new_from_path`, `Arc<tokio::sync::Mutex<_>>`, `lock_owned()` before `spawn_blocking`) & `LocalOnnxReranker` (`OnnxSource::File`, `align_rerank_scores`), live `tests/embedder_live_test.rs` & `tests/qdrant_live_test.rs` (panic-safe `CollectionCleanup`), calibrated `min_lexical_floor_cosine = 0.45`, and offline edge tests crossing `>= 80%` `llvm-cov`. |
| **Adversarial Review & Fix Pass** | `aabc617` | Fresh-context `code-reviewer` (`3aaf5bb8`) found **2 Critical + 3 Important + 6 Minor** issues; ALL 11 fixed & re-audited **`APPROVED`**: `PayloadIndexKind::Incompatible` + strict BM25 schema check (`Multilingual` + `lowercase=true` + non-Snowball), split gRPC base write timeout (`ingest_batch_timeout_ms`) vs `query_timeout_ms` on `health_check`/`query_batch`, bounded 64-point Step-5 upsert batching with mid-batch `PartialUpsert`, deterministic `(score DESC, doc_version DESC, doc_id ASC, chunk_id ASC)` tie-breaking, `(?i)` + backtick server paths, single-pass scrubbing & precomputed `char_lens`, duplicate-index rejection in `align_rerank_scores`, tightened live/concurrency/3rd-clause tests, and full spec reconciliation. |

### `F3-triage-engine-api` (2026-11-30, Branch `feat/triage-engine-api`) — DONE & APPROVED_WITH_MINOR_NOTES
- **Spec & Plan v2 (`538e42e` → `d04f040`):** `spec/SPEC-triage-engine-api.md`, `tasks/plan-triage-engine-api.md`, `tasks/todo-triage-engine-api.md` audited `APPROVED_WITH_MINOR_NOTES`.
- **Incremental TDD Delivery + Per-Task Adversarial Reviews (`2925cd9` → `5ac0a73`, 20 commits):**
  - **Task 1 (`2925cd9` → `f1c79d7`):** `crates/triage-engine` scaffold, `config.rs`, `error.rs` (33 codes + 500 wire sanitization), `models.rs`, `http_client.rs` (`.no_proxy()`, `redirect::Policy::none()`, private-IP pinning), `0001_auth.sql`, extended `zero_db_policy` — `APPROVED`.
  - **Task 2 (`4c011ff` → `74adf89`):** Argon2id auth, HS256 JWT (`rust_crypto`), atomic `RefreshTokenRepository::rotate`, logout IDOR fix, case-insensitive login + pruned `RateLimiter`, dummy Argon2id timing protection, `RequireAdmin` `AUTHZ_DENIED` audit, `%XX` query-token blocking — `APPROVED`.
  - **Task 3 + CP 1 (`2a0249c` → `38c3784`):** Migrations `0002..0005` (PG 16+ compatible, `BEFORE UPDATE/DELETE/TRUNCATE` triggers on `audit_log`), 5 `Sqlx*` + `InMemory*` repositories, `AuditChain` (recursive `scrub_secrets`, canonical `BTreeMap` JSON, `pg_advisory_xact_lock`, strict `verify`) — `APPROVED`.
  - **Task 4 (`0f2d908` → `5d209ac` → `f1fb763`):** 4-stage `StateMachine` (24 explicit arms, encapsulated `ConfirmedAnalysis`, `fast_path` guard), `TriageSlots`, `HeuristicRouter` (`contains_word` asymmetric boundary, Zero-DB taxonomy, negation-aware confirmation) — `APPROVED`.
  - **Task 5 (`6ea701c` → `f1fb763`):** `RetrievalService`, ordered ingest pipeline (`TX A` → local asset validation + `content_sha256` → Qdrant upsert + 2× `PartialUpsert` retry → `TX B`), `/documents`, `/documents/similar`, `/consistency`, `/archive` — `APPROVED`.
  - **Task 6 (`8fd6e80` → `dd3f76d`):** `LocalAssetGate` (lexical + canonical containment, `is_file()`, bounded `take(MAX+1)`, `content_sha256` integrity check on serve & preview, `ASSET_STORAGE_UNSUPPORTED` on `s3://`, `Content-Disposition: inline`, `AUTHZ_DENIED` on 404), admin preview & review queue — `APPROVED`.
  - **Task 7a (`e137eb3` → `e9d2e7f`):** Spike S5 (`rig-core 0.47.1`), `src/jev/**` (Exception `E1` structural whitelist, `e1_enabled=false` default), `read_bounded_body`, tolerant 4-format tool-call parser, compaction, cryptographic receipts, 8 KB tool-result/hash parity, `AgentLoop` — `APPROVED`.
  - **Task 7b (`43c7e21` → `0f8d5dd`):** Spike S4 (`rmcp = "=1.4.0"` stdio MCP, 0 `openssl-sys`), `ToolRegistry` (5 non-DB tools, `scrub_json`, 8 KiB/depth 8/64 key arg bounds, `actor_user_id` on `ToolReceipt`, zero session oracle), `triage-mcp.rs` (9 lines) — `APPROVED`.
  - **Task 7c (`71a4343` → `8271c21` → `33a6381`):** SSE encoder (`stage→token→citations→done`), full Axum router, `InFlightTurnGuard`, `X-Request-Id` allowlist & propagation, `log_paste` + `content` scrubbing & `INPUT_SCRUBBED` audit, `HardenedOtlpClient` (`opentelemetry-otlp` `reqwest-rustls`, 0 `openssl-sys`), real `QdrantSopStore` + `HybridRetriever` + `TriageModelClient` wiring with `decision.refusal` guard, `triage-api.rs` (9 lines) — `APPROVED`.
  - **Task 8 (`5ac0a73`):** Env-gated live E2E `tests/triage_live_test.rs` (773 lines, panic-safe Qdrant cleanup, no `#[ignore]`) verified against live PostgreSQL 18.6 + Qdrant 1.20.2 + `bge-m3-onnx-int8` + `mistral.rs` (`Qwen3-1.7B-Q8_0.gguf`).
  - **Whole-Branch Adversarial Review (`8f2bb81f`):** `APPROVED_WITH_MINOR_NOTES` (0 Critical, all hard constraints PASS; both Important hardening items closed in `c2bfcf5` with regression tests).
  - **Pre-Module-4 Security & API Readiness Audit Patch (`fix/triage-api-portal-readiness`):** Closed all 5 Must-Fix frontend-breaking API/state bugs + 4 security/config hardenings: (1) seeded Guided Empty State `segment` into `slots` & `triage_state()`; (2) exposed `segment`, `verdict_kind`, and `messages[].citations` on `GET /sessions/{id}`; (3) emitted `slots` & refusal `notice` SSE events + persisted `fast_path`; (4) added migration `0006_session_ambiguous_confirmations.sql` & wired `max_open_sessions` from `TriageConfig`; (5) accepted `cursor` + exposed `session_id` on `GET /admin/audit` with 1,000-row chunked `verify_store`; (6) added global browser security headers middleware (`nosniff`, `DENY`, `no-referrer`, `no-store`), `refresh` rate-limiting, 64 KiB OTLP response cap, HTTPS-only non-loopback `JevConfig`, and `.gitattributes` LF enforcement for SQLx migrations (`334` tests PASS, `80.39%` `llvm-cov`, `0` OpenSSL, `0` leaks, `100x verify` 2/2 `holds`).

### `F4-opendesign-web-portal` (2026-12-01, Branch `feat/opendesign-web-portal`) — DONE & VERIFIED
- **Spec & Plan v2 (`7181a79` → `277c5d5`):** `spec/SPEC-opendesign-web-portal.md`, `tasks/plan-opendesign-web-portal.md`, `tasks/todo-opendesign-web-portal.md` audited `APPROVED_WITH_MINOR_NOTES` (`5c8526e1`), Gates G1/G2/G3 green.
- **Incremental TDD Delivery + Per-Task Adversarial Reviews (`464d041` → `252deb6`):**
  - **Task 0 (`464d041` → `40839a2`):** `crates/triage-engine/src/api/static_portal.rs` (0 new Cargo deps, S1–S5 hardened, single `File::open` + `metadata` + `take(MAX+1)` + 5s timeout, `PORTAL_CSP` with `base-uri 'none'`, uniform `no-store` for HTML, `immutable` only on 200 `/app/assets/` non-HTML) + `tests/portal_static_test.rs` (15/15 PASS) — `APPROVED`.
  - **Task 1 (`d6239d4` → `40839a2`):** `web/` scaffold (Vite 7.3.8, React 19.3.1, TS 5.9.3 strict split `tsconfig.json` + `tsconfig.node.json`, ESLint 9 flat banning storage/cookie/inline style/innerHTML, Vitest 3.2.7 + v8 coverage ≥ 80% per-file, local `@fontsource-variable/{inter,jetbrains-mono}`, OpenDesign WCAG 2.2 AA `tokens.css`, `scripts/check-offline-bundle.mjs`) — `APPROVED`.
  - **Task 2 (`be09947` → `b27a6f9` → `61b0d26`):** `wire.ts`, `types.ts`, `cleanup-registry.ts`, `auth/store.ts` (`sessionEpoch`, `commitRefreshedSession`, single-flight `ensureRefreshed`, `clearSession`→`cleanupAll`), `auth-fetch.ts` (same-origin guard, `/logout` no-refresh, `REFRESH_REUSE_DETECTED` reason), `client.ts`, `sse.ts`, `AuthenticatedImage.tsx` — `APPROVED`.
  - **Task 3 (`32848f2` → `61b0d26`):** `react-router-dom` 7.18.7 (`basename: "/app"`), `safe-next.ts`, `LoginPage.tsx` (password clear, 429/423 cooldown, 503, `--accent-fg` contrast), `ProtectedRoute`, `AdminRoute`, `AppShell`, `web/src/test/setup.ts` (Node 24 `jsdom` `AbortSignal` ↔ undici `Request` Proxy) — `APPROVED`.
  - **Task 4 (`7f544e5` → `47e0b1a`):** `TriageWorkspacePage`, `useTriageSession` (`generationRef`, `loadedSessionId`, `abortRef` identity), `SessionSidebar`, `GuidedEmptyState`, `StageProgressBar`, `SlotTracker`, `ChatComposer` (16 KiB UTF-8), `PasteLogDrawer` (200 KiB UTF-8), `MessageList` (`role="log"`, partial reload, `requestId`) — `APPROVED`.
  - **Task 5 (`1463ba5` → `ec92f18`):** `react-markdown 10.1.0` + `remark-gfm 4.0.1` (no `rehype-raw`), `SafeMarkdown` (blocks `<img>`, case-insensitive external links), `safe-url.ts`, `CodeBlock` (Copy `.sr-only` + ADR-002 advisory banner), `CitationCardList`, `ScreenshotLightbox`, `modal-stack.ts`, `GapBanner`, `HandoverModal`, `--surface-scrim` — `APPROVED`.
  - **Task 6 (`ef7ab36` → `95f200a`):** `DocumentsPage` (list/filter/cursor/similar/consistency/archive modal on `modal-stack` + `archivingId`/`archivingRef` + `<th scope="col">`), `AssetsReviewPage` (default `pending_review`, `AuthenticatedImage` admin preview, wire `"approved"|"rejected"`, `409 REVIEW_CONFLICT`) — `APPROVED`.
  - **Task 7 (`34bcc82` → `9635d26`):** `GapsPage` (wire `"open"|"triaged"|"resolved"|"dismissed"`, `role="status"`), `AuditPage` + `audit-range.ts` (`from_seq`/`to_seq` ≥ 1, `cursor`, `200 OK` & `500 AUDIT_CHAIN_BROKEN` `details`), `PlaceholderPage.tsx` removed — `APPROVED`.
  - **Task 8 (`b76970b` → `70af944`) + Whole-Branch & Playwright/CSP Adversarial Reviews (`18dbd7d8`, `0268dd4a`):** `portal_dist_e2e_test.rs`, `text/javascript; charset=utf-8` MIME fix, `web/README.md`, `web/playwright.config.ts`, `web/e2e/{helpers,login-triage,admin,offline-and-a11y}.spec.ts` (**7/7 PASS** in 38.8s against live `triage-api` + `web/dist`: `?next` open-redirect, 4-stage EBIS→`VERDICT`→Handover→Copy `"Tersalin"`, RBAC 403, asset review `{"decision":"approved"}` 200 OK, audit hash-chain 200 & 500 `AUDIT_CHAIN_BROKEN`, `@axe-core/playwright` 0 serious/critical across 6 pages, 390/320px 0 overflow, keyboard-only login+send, 0 cross-origin, 0 CSP violations). Real Playwright run caught a live `font-src -> data` CSP violation from Vite inlining a 2.03 kB `.woff2` font — fixed cleanly via `build.assetsInlineLimit: 0` (`DATA_FONT_COUNT=0`). All 3 Required + 3 Minor items from `0268dd4a` closed & re-verified; `bash ./init.sh` PASS (`=== Verification Complete ===`).

### `P0-ai-runtime-wiring` (2026-12-01 — 2026-12-02, Branch `feat/p0-ai-runtime-wiring`) — DONE & VERIFIED
- **Implementation (`4607d1f`):** Wired grounded `<sop_chunk>` text from `RetrievalService` + multi-turn `triage_messages` with `ContextCompactor` + `AgentLoop` + `RegistryToolExecutor` (`TOOL_RECEIPT` in `audit_log`) into HTTP `POST /api/v1/sessions/{id}/messages`, added true SSE token streaming (`LocalModelClient::complete_stream` + `SecretStreamScrubber` + `TokenForwarder`), and added `TRIAGE_RERANKER_MODEL_PATH`/`TRIAGE_RERANKER_TOKENIZER_DIR` env support (`NoopReranker` default; partial/no-Qdrant = `CONFIG_INVALID`).
- **Two-Pass Fresh-Context Adversarial Review & Fix (`c3a519fb` → `2aab663` → `5145eeb9` → final C1 fix):** Closed all 3 Critical (`SecretStreamScrubber` punctuation/multi-line PEM/XML split-closer/`<ns:Password>`/`<Password/>`, UTF-8 multi-byte whitespace `size_boundary`, `TokenForwarder` preamble tool-call hold) + 4 Important (`LoopToolResult` pre-truncation `full_result_sha256`/`truncated`, `ApiState` `TriageConfig.agent` wiring, deterministic role tie-breaker in `list_messages`, reranker/Qdrant validation order) + 3 Minor (`pump_sse` fail-fast line cap & whitespace-only content, `SessionDigest` merge cap 64, `<session_digest>` framing escape).
- **Observed Verification Evidence (`lightvela-vm` `rustc 1.100.1`, PG 18.6 `triage_test`):**
  - `cargo fmt --all -- --check`: **PASS**
  - `cargo clippy --workspace --all-targets -- -D warnings`: **PASS** (0 warnings, `0 unsafe`, `0 #[allow]`, `0 #[ignore]`, `0 .unwrap()/.expect()` in `src/`)
  - `bash ./init.sh` (with `TRIAGE_TEST_DATABASE_URL` + `TRIAGE_PORTAL_DIST_DIR`): **PASS — `=== Verification Complete ===`** (`cargo llvm-cov` **81.49% lines**, `14,076` lines, `2,605` missed; `zero_db_policy` 2/2; `portal_dist_e2e_test` PASS; `postgres_live_test` 9/9 PASS; `streaming_test` PASS)
  - Live E2E (`mistral.rs` Qwen3 + Qdrant + PostgreSQL): **PASS (`255.68s`)**
  - `cargo tree -i openssl-sys`: **PASS — empty**; `gitleaks`: **PASS — 0 leaks**; `CONSTRAINTS.md` **0 diffs**.

---

## 2. Observed Verification Evidence (Latest — `70af944`, 2026-12-01)
- **Web Unit/Lint/Types (`Windows` `Node v24.22.1` / `pnpm 10.6.2`):**
  - `pnpm run typecheck`: **PASS** (0 errors)
  - `pnpm run lint`: **PASS** (0 errors, 0 warnings)
  - `pnpm run test:cov`: **PASS — 20/20 suites, 265/265 tests, 97.11% lines / 92.01% branch / 99.53% funcs** (≥ 80% per-file)
- **Web Real-Browser E2E & Accessibility (`Windows` Playwright Chromium 159 → live `triage-api` + `web/dist` on `lightvela-vm`):**
  - `pnpm exec playwright test`: **PASS — 7/7 passed (38.8s)** — 0 CSP violations (`exposeFunction` across all navigations), 0 cross-origin requests, `@axe-core/playwright` **0 serious/critical across 6 pages**, 390px & 320px 0 horizontal overflow, keyboard-only login + send PASS.
- **Web Build & Offline Gate (`lightvela-vm` `Node v22.22.2` / `pnpm 10.33.0`):**
  - `pnpm run build`: **PASS** (`2.29s`, `assetsInlineLimit: 0`, `DATA_FONT_COUNT=0`, 13 local `.woff2` files)
  - `pnpm run check:offline`: **PASS** (`OK - scanned 3 file(s) (1 html), no external host outside the inert allowlist.`)
- **Rust Workspace & Repo Harness (`lightvela-vm` `rustc 1.100.1`, PostgreSQL 18.6 `triage_test`):**
  - `bash ./init.sh` (with `TRIAGE_TEST_DATABASE_URL` + `TRIAGE_PORTAL_DIST_DIR`): **PASS — `=== Verification Complete ===`** (`cargo fmt --check`, `cargo clippy -D warnings`, `350/350` workspace tests incl. `portal_dist_e2e_test` & `postgres_live_test`, `zero_db_policy` 2/2, `cargo llvm-cov` **80.49% lines**, `gitleaks` **0 leaks**)
  - `cargo tree -i openssl-sys`: **PASS — empty** (0 OpenSSL)
- **Repo Hygiene & Secrets (`Windows`):**
  - `gitleaks detect --source . --redact --no-banner`: **PASS — 0 leaks** (93 commits scanned)
  - `CONSTRAINTS.md` diff (`da5c914..70af944`): **0 diffs**; `C:\Users\Administrator\web` untouched.

### Previous Milestone Evidence (`5ac0a73`, `F3-triage-engine-api`)
- `cargo fmt --all -- --check`: **PASS** (0 diffs)
- `cargo clippy --workspace --all-targets -- -D warnings`: **PASS** (0 warnings, `0 unsafe`, `0 #[allow]`, `0 #[ignore]`, `0 .unwrap()/.expect()` in `src/`)
- `cargo test --workspace` (on `lightvela-vm` with live PostgreSQL + Qdrant + BGE-M3 + mistral.rs): **PASS — 330 tests, 0 failed** (including live `embedder_live_test`, `qdrant_live_test`, `postgres_live_test`, and `triage_live_test` E2E)
- `cargo test zero_db_policy`: **PASS — 2/2**
- `cargo llvm-cov --workspace --fail-under-lines 80`: **PASS — 81.49% lines** (`12,872` lines, `2,382` missed)
- `cargo tree -i openssl-sys`: **PASS — empty** (`error: package ID specification openssl-sys did not match any packages`)
- `gitleaks detect --source . --redact --no-banner`: **PASS — 0 leaks** (46 commits scanned)
- `CONSTRAINTS.md` diff (`3e5155d..5ac0a73`): **0 diffs**; `tasks/worker-inbox.md`: **untracked**

### Previous Milestone Evidence (`aabc617`, `F2-sop-memory-rag`)
- `cargo fmt --all -- --check`: **PASS** (0 diffs)
- `cargo clippy --workspace --all-targets -- -D warnings`: **PASS** (0 warnings, `0 unsafe`, `0 #[allow]`)
- `cargo test --workspace` (offline): **PASS — 77/77** (`7` `sop-core`, `37` `sop-ingestion`, `33` `sop-memory-rag`: `8` lib unit, `10` validation, `6` versioning, `7` retrieval_gate, `2` offline-guarded live tests)
- `cargo test -p sop-core secret_scrubber`: **PASS — 7/7**
- `cargo test zero_db_policy`: **PASS — 1/1** (scans `Cargo.toml`, `Cargo.lock`, & `crates/*/src`)
- `cargo llvm-cov --workspace --fail-under-lines 80` (offline): **PASS — 80.17% lines** (`4,382` lines; `79.24%` regions)
- `SOP_BGE_M3_DIR=~/ykztir-services/models/bge-m3-onnx-int8 cargo test -p sop-memory-rag --test embedder_live_test`: **PASS** (`5.81s`, dim `1024`, `max_length=1024`, 4,800-char chunk, repeat `>= 0.9999`, cross-batch `>= 0.98`)
- `QDRANT_TEST_URL=http://100.76.73.71:6334 SOP_BGE_M3_DIR=... cargo test -p sop-memory-rag --test qdrant_live_test`: **PASS** (`5.04s`, idempotent `ensure_collection` 2× with strict BM25 schema validation, 11/11 OOD `NoSopMatch`, all-stopword `0 hits`, near-collision `ora-01017`/`s_order_x` #1, negation `"tidak bisa login"`, `role_acl`, `v1→v2` zero leakage, `find_similar_active_documents`, `archive_document`, live Recall@5 ≥ 90%, p95 ≤ 800 ms, Qdrant `collections: []`)
- `gitleaks detect --source . --redact --no-banner`: **PASS — 0 leaks** (36 commits scanned)
- `bash ./init.sh` (on `lightvela-vm`): **PASS** (`=== Verification Complete ===`)
- `100x verify status` (`verify/ledger.tsv` + `.100x/` initialized 2026-11-30): **PASS — 2/2 `holds`** (`zero-db-and-ssh-policy` + `sop-doc-id-bounds-and-collision`, exhaustive with seeded `verify/red/*.txt` proofs; `gitleaks` 55 commits scanned, 0 leaks)

---

## 3. Errors Encountered & Fixes Log
1. **Windows MSVC linker missing (`link.exe` resolved to Git's GNU `link.exe`):** Resolved by installing Rust `1.100.1` + `cargo-llvm-cov` + `gitleaks` on `lightvela-vm` (`100.76.73.71`, Linux native `gcc`/`ld`) and syncing via tar-over-SSH while editing locally in `c:/Users/Administrator/LLM`.
2. **`dl.min.io` binary download `HTTP 410 Gone`:** Resolved using `LocalFsAssetStore` on dev VM (and S3 Rust option `RustFS`/`Garage` for later).
3. **Hugging Face `HTTP 429` on anonymous VM IP:** Resolved by pre-downloading `Qwen3-1.7B-Q8_0.gguf` locally via `hf-mirror.com` (`~/ykztir-services/models/qwen3-1.7b/`).
4. **`mistralrs` GGUF tokenizer vocab mismatch (`151669` vs `151936`):** Resolved by removing `-t tokenizer.json` so `mistralrs` uses the tokenizer embedded inside the GGUF.
5. **`calamine 0.26.1` vs `zip 2.6.1` compile error:** Upgraded to `calamine = "0.38"`; aligned `lopdf = "0.42"` with `pdf-extract = "0.12"`.
6. **PowerShell 5.1 `>` redirection corrupted `Cargo.lock` as UTF-16LE:** Fixed by writing raw UTF-8 bytes via Python (`open('Cargo.lock', 'wb').write(...)`).
7. **Rust 1.100 strict Clippy lints (`type_complexity`, `field_reassign_with_default`, `chunks_exact_to_as_chunks`, `dead_code`, `manual_pattern_char_comparison`, `too_many_arguments`):** Refactored cleanly with zero `#[allow]`.
8. **Module #1 Fresh-Context Review Critical & Important Bugs (8 total):** DOCX off-by-one image anchor across sections, DOCX nested `<w:p>` textbox clobbering, CLI `--segment EBIS` case rejection, scrubber edge cases (`<>`, `-storepass=`, `db_password=`, `<Password/>`, HTTP URL false match), unscrubbed `section_heading`/`section_path`, 0-image re-ingest stale assets, unbounded PDF/image/vision memory allocations — all fixed via TDD RED→GREEN in `6fbb196`.
9. **`fastembed` `hf-hub` failure (`Content-Range missing` on `hf-mirror.com`, `429` on direct HF):** Resolved by switching to 100% offline local-disk loading (`try_new_from_path`, `OnnxSource::File`) with `default-features = false, features = ["onnx", "ort-download-binaries-rustls-tls", "onig"]`.
10. **Spec Audit Regressions & Calibration Traps (`96ee0506` + Spike S2b):** Unranked UUID Leg C + generic CLI (`chmod`) OOD bypass, BM25-only hit dropped when outside Dense top-P (fixed via `VectorsSelector(["dense"])`), `min_dense_cosine = 0.40` false-passing OOD Indonesian queries (`cuti=0.416`, `BPJS=0.433` → calibrated to `0.52`), `max_length = 2048` batch-2 spiking to `9.22 s` / `2.76 GB` RSS (locked default `1024` + `batch=1` for long chunks).
11. **Live Qdrant `/etc/hosts` OOD bypass & INT8 cross-batch cosine:** Removed `strict_path_hit` lower-floor bypass in `engine.rs`, calibrated `min_lexical_floor_cosine = 0.45`, and split INT8 determinism test (`>= 0.9999` identical repeat vs `>= 0.98` cross-batch dynamic quantization).
12. **`lightvela-vm` `ENOSPC` during `cargo llvm-cov` (`target/debug` grew to 11 GB across iterations):** Cleared stale `target/debug` + `target/release` (freed 12 GB → 76% used) and added targeted offline unit tests bringing workspace line coverage from `78.49%` → `80.17%`.
13. **Module #2 Fresh-Context Review (11 findings in `3aaf5bb8`, fixed in `aabc617` & re-audited `APPROVED`):** `classify_payload_schema` dropping non-BM25/unknown indexes (fixed via `PayloadIndexKind::Incompatible` + strict BM25 params check), `QdrantGrpcTransport` 5s timeout capping write RPCs (fixed via `ingest_batch_timeout_ms` base timeout + `query_timeout` on reads), unbounded single-RPC Step-5 upsert (fixed via 64-point batches + `PartialUpsert`), tie-break determinism, `(?i)`/backtick path regex, duplicate rerank index guard, and tightened tests/spec sync.

---

## 4. Next Steps
1. **Merge `feat/opendesign-web-portal` → `main`:** After Owner confirmation, fast-forward merge `feat/opendesign-web-portal` into `main`, push `origin/main`, and sync `lightvela-vm`.
2. **Real-Data UAT & Empirical Calibration (Owner Data):** Ingest 5–10 anonymized real MO NCX SOP documents + 20–30 real field Q&A pairs for real-corpus `Recall@5 >= 90%` & `NoSopMatch` calibration, plus optional live Playwright/axe visual smoke on `/app`.
3. **Production Deployment (Requires Explicit Owner Approval):** Only after UAT sign-off and explicit Owner go-ahead.
