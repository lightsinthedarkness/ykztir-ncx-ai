# Task Checklist — Module 2 (`crates/sop-memory-rag` — Rust 2021)

Source spec: [spec/SPEC-sop-memory-rag.md](../spec/SPEC-sop-memory-rag.md)  
Source plan: [tasks/plan-sop-memory-rag.md](plan-sop-memory-rag.md)

## Phase 1: Foundation, Tokens & Transport Boundary (Tasks 1–3)

- [x] **Task 1: Workspace Member, Error/DTO Models, Config Validation & `zero_db_policy`** *(Size: S — 4 files)*
  - Acceptance: `crates/sop-memory-rag` added to workspace with verified deps (`qdrant-client 1.20.0`, `fastembed 7.8.0` `rustls-tls`, `uuid`, `tracing`); all public DTOs derive `Serialize/Deserialize/JsonSchema`; `SopMemoryConfig` redacts `api_key` in `Debug` & validates finite thresholds/timeouts/URL; `validate_for_reranker(true)` rejects `None`; `zero_db_policy` PASS.
  - Verify: `cargo test -p sop-memory-rag --test validation_test && cargo test zero_db_policy && cargo fmt --all -- --check && cargo clippy --workspace --all-targets -- -D warnings`
  - Dependencies: None

- [x] **Task 2: `tokens.rs` — `strict_tokens`, ID/EN Stopwords, `lexical_text`, `cosine`, & Scoped `point_id`** *(Size: S — 2 files)*
  - Acceptance: `extract_strict_tokens` uses `(?i)` Priority 1–2 (`ORA-*`/`SBL-*`/`S_*`/`CX_*`/`EIM_*`) > anchored Priority 3 paths (strip trailing punct, ignore URLs, exclude generic CLI `chmod`/`sqlplus`/`openssl`), cap 64; `custom_stopwords()` preserves troubleshooting negations (`tidak`/`belum`/`not`); `build_lexical_text` joins `section_path` (`" > "`) + scrubs secrets; `chunk_point_id` scoped `(doc_id, doc_version, chunk_id)`; `cosine_similarity` panic-free.
  - Verify: `cargo test -p sop-memory-rag --test validation_test && cargo clippy --workspace --all-targets -- -D warnings`
  - Dependencies: Task 1

- [x] **Task 3: `transport.rs` — Thin `QdrantTransport` Trait, `QdrantGrpcTransport` & Reranker/Embedder Traits** *(Size: M — 4 files)*
  - Acceptance: Narrow `QdrantTransport` trait covers all Qdrant 1.20 RPCs (`query_batch` with `VectorsSelector(["dense"])`, `scroll` with `OrderBy` `Desc`, `count(exact=true)`, `set_payload`, `delete_points`); `QdrantGrpcTransport` extracts named `"dense"` vectors from `VectorsOptions::Vectors` without `.unwrap()`; `DenseEmbedder`, `Reranker` (`is_enabled()`), & `NoopReranker` compile cleanly.
  - Verify: `cargo test -p sop-memory-rag && cargo fmt --all -- --check && cargo clippy --workspace --all-targets -- -D warnings`
  - Dependencies: Tasks 1–2

### Checkpoint 1 (After Tasks 1–3)
- [x] `crates/sop-memory-rag` compiles cleanly on `lightvela-vm` with `fastembed` `rustls-tls` + `qdrant-client 1.20.0`, `zero_db_policy` PASS, 0 fmt/clippy warnings.

## Phase 2: Core Production Store & Hybrid Retrieval Engine (Tasks 4–5)

- [x] **Task 4: `store.rs` — `QdrantSopStore<T, E>` (Schema, `Weak` Lock, 7-Step Zero-Downtime Upsert, Archive, Health)** *(Size: M — 2 files)*
  - Acceptance: Fallible `QdrantSopStore::new()`; idempotent `ensure_collection()` + `SCHEMA_MISMATCH`; strict step-1 validation (untrimmed `doc_id`/`role_acl`, `is_active`, `valid_until`); defense-in-depth scrub + recomputed `content_sha256`; `Weak` per-`doc_id` lock + `retain()` cleanup serializes concurrent `v2`/`v3`; 7-step upsert-before-deactivate (`doc_version < new_ver`) + O(1) `ingest_run_id` prune + `Err(PartialUpsert)` with `partial_report`; length-sorted batching (`batch=1` for `> 1500` chars) + char heuristic `tracing::warn!`; `archive_document`, `active_version`, `health_check`.
  - Verify: `cargo test -p sop-memory-rag --test versioning_test && cargo clippy --workspace --all-targets -- -D warnings`
  - Dependencies: Tasks 1–3

- [x] **Task 5: `engine.rs` — `HybridRetriever<T, E, R>` (1× `query_batch`, Rust RRF, `NoSopMatch` Gate, Similar Docs, Offline `retrieval_recall`)** *(Size: M — 2 files)*
  - Acceptance: Fallible `HybridRetriever::new()` + fail-closed `search()` reranker check; security filter `F` on every `query_batch` leg; Leg B BM25-only exact Rust cosine via `"dense"` vector; Leg C `Query::new_nearest` vector-ranked `strict_tokens`; calibrated `NoSopMatch` gate (`0.52`/`3.0`/`0.35`, Priority 1–2 bypass only, rejects `chmod`/`/etc/hosts`/`nasi goreng`); composite key `(doc_id, doc_version, chunk_id)` RRF/dedup preserving `v1`+`v2` when `include_inactive=true` and collapsing to all chunks of `max_doc_version` when `false`; `find_similar_active_documents()` admin-only grouped by `doc_id` (`P = max(40, limit*8)`); offline `retrieval_recall` ≥ 90%.
  - Verify: `cargo test -p sop-memory-rag --test retrieval_gate_test && cargo test -p sop-memory-rag retrieval_recall && cargo clippy --workspace --all-targets -- -D warnings`
  - Dependencies: Tasks 1–4

## Phase 3: Local ONNX Models, Live Qdrant Integration & Final Gate (Task 6)

- [x] **Task 6: `LocalBgem3Embedder`, `LocalOnnxReranker`, Live Qdrant `1.20.2` & Model Tests + Final Audit Gate** *(Size: M — 4 files)*
  - Acceptance: Offline local-disk `LocalBgem3Embedder` (`max_length=1024`) & `LocalOnnxReranker` wrapped in `Arc<tokio::sync::Mutex<_>>` + `lock_owned()` before `spawn_blocking` under separate query/ingest timeouts; `qdrant_live_test.rs` (with teardown guard) passes all real Qdrant `1.20.2` tests (all-stopword `0 hits`, 10 OOD ID → `NoSopMatch`, near-collision `ora-01017`/`s_order_x` #1, negation `"tidak bisa login"`, `v1→v2` zero leakage, `role_acl`, live `retrieval_recall >= 90%`, 3-leg p95 ≤ 800 ms); `embedder_live_test.rs` passes on `~/ykztir-services/models/bge-m3-onnx-int8`; offline `cargo llvm-cov --workspace --fail-under-lines 80` PASS; fresh-context adversarial code review clean.
  - Verify: `cargo fmt --all -- --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace && cargo llvm-cov --workspace --fail-under-lines 80 && gitleaks detect --source . --redact --no-banner && bash ./init.sh` (+ live `qdrant_live_test` & `embedder_live_test` on `lightvela-vm`)
  - Dependencies: Tasks 1–5

### Checkpoint 2 (Module 2 Complete Gate)
- [x] All offline & live tests PASS, offline workspace `llvm-cov >= 80%`, `0` fmt/clippy/gitleaks issues, `zero_db_policy` PASS, Fresh-Context Code Review clean (`APPROVED` after resolving 11/11 findings in `aabc617`), `feature_list.json` (`F2` = `done`), `progress.md`, `session-handoff.md`, & Obsidian handoff updated.
