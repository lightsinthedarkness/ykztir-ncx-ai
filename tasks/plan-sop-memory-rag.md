# Hybrid SOP Memory & Retrieval Engine (`crates/sop-memory-rag`) — Implementation Plan (100% Pure Rust)

> **For agentic workers:** REQUIRED SUB-SKILL: Use `superpowers:executing-plans` + `incremental-implementation` + `test-driven-development` (RED → GREEN → REFACTOR) + `verification-before-completion`. Every task runs `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, and focused tests on `lightvela-vm` before advancing.

- **Module ID:** `sop-memory-rag` (`F2-sop-memory-rag`)
- **Approved Spec:** [spec/SPEC-sop-memory-rag.md](../spec/SPEC-sop-memory-rag.md) *(Approved & Hardened — Spike S2 + S2b empirically verified; two-pass adversarial audits closed in `f7c6e87`)*
- **Task Checklist:** [tasks/todo-sop-memory-rag.md](todo-sop-memory-rag.md)
- **Quality Contract:** [CONSTRAINTS.md](../CONSTRAINTS.md)

---

## 1. Goal & Architecture
Build `crates/sop-memory-rag` (Rust 2021) inside the existing Cargo workspace, consuming `sop_core::IngestResult` to provide:
1. **Race-safe zero-downtime temporal versioning (`v1 → v2`):** `Weak` per-`doc_id` async mutex with `retain()` tombstone cleanup, `max_known_version` rollback guard, `count(exact)` before `set_payload` (`doc_version < new_ver`) & O(1) `ingest_run_id` orphan pruning, and `Err(PartialUpsert)` with `partial_report` on mid-sequence failure.
2. **1× RPC `query_batch` Hybrid Search + Rust RRF:** Leg A Dense (`bge-m3` INT8, `1024` cosine) + Leg B BM25 (`lexical_text` with custom ID/EN stopwords preserving negations `tidak`/`belum`/`not`, `VectorsSelector(["dense"])` for exact Rust cosine on BM25-only hits) + Leg C vector-ranked `strict_tokens` (`Query::new_nearest`, `(?i)` Priority 1–2 `ORA-*`/`SBL-*`/`S_*`/`CX_*`/`EIM_*` and anchored Priority 3 server paths).
3. **Empirically calibrated `NoSopMatch` gate (Spike S2b):** `min_dense_cosine = 0.52`, `min_bm25_solo_score = 3.0`, `min_lexical_floor_cosine = 0.35`, unconditional bypass reserved strictly for Priority 1–2 domain IDs, fallible constructors (`QdrantSopStore::new`, `HybridRetriever::new`) + fail-closed `reranker.is_enabled() && min_rerank_score.is_none()` rejection, and composite key `(doc_id, doc_version, chunk_id)` RRF/dedup.
4. **100% offline-testable production logic:** A thin `QdrantTransport` trait separates gRPC wire calls (`QdrantGrpcTransport`) from `QdrantSopStore` & `HybridRetriever`, keeping offline `cargo llvm-cov --workspace --fail-under-lines 80` safely green without requiring live Qdrant or ONNX weights.

## 2. Dependency Graph
```text
Task 1 (Workspace + error.rs + models.rs + zero_db_policy)
  ├── Task 2 (tokens.rs: strict_tokens, stopwords, lexical_text, cosine, point_id)
  │     └── Task 3 (transport.rs: QdrantTransport trait + QdrantGrpcTransport + test FakeTransport)
  │           ├── Task 4 (store.rs: QdrantSopStore — schema, Weak lock, 7-step upsert, archive, health_check)
  │           └── Task 5 (engine.rs: HybridRetriever — query_batch, Leg B cosine, RRF, NoSopMatch, similar docs, offline retrieval_recall)
  └── Task 6 (embedder.rs + reranker.rs + qdrant_live_test.rs + embedder_live_test.rs + Final Gate & Fresh-Context Review)
```

## 3. Global Constraints & Risk Mitigations
- **Zero `unsafe`, zero `#[allow(warnings)]`, zero `.unwrap()`/`.expect()`** on untrusted/external inputs, zero `std::env::set_var` in parallel tests, zero `#[ignore]`.
- **Zero Direct DB (`ADR-002`):** `zero_db_policy` must keep passing across updated root `Cargo.toml` / `Cargo.lock` (verify `qdrant-client 1.20.0`, `fastembed 7.8.0` `default-features = false, features = ["onnx", "ort-download-binaries-rustls-tls", "onig"]`, `uuid`, `tracing` introduce 0 Oracle/SSH crates).
- **VM Disk Safety (`lightvela-vm` 7.1 GB free):** Build & test on `lightvela-vm`; clean stale `/tmp` artifacts before `cargo llvm-cov` if disk drops below 2 GB free.
- **Coverage Headroom (`81.83%` baseline vs `80%` floor):** Keep `QdrantGrpcTransport` and ONNX wrapper glue minimal (<150 lines total) so offline unit tests over `FakeTransport` cover ≥85% of `crates/sop-memory-rag`.

---

## 4. Task Breakdown (TDD Vertical Slices)

### Task 1: Workspace Member, Error/DTO Models, Config Validation & `zero_db_policy`
**Files:**
- Edit: `Cargo.toml` (add `"crates/sop-memory-rag"` to `members`; add `qdrant-client = "1.20.0"`, `fastembed = { version = "7.8.0", default-features = false, features = ["onnx", "ort-download-binaries-rustls-tls", "onig"] }`, `uuid = { version = "1", features = ["v4", "v5"] }`, `tracing = "0.1"` to `[workspace.dependencies]`)
- Create: `crates/sop-memory-rag/{Cargo.toml,src/lib.rs,src/error.rs,src/models.rs}`
- Create: `crates/sop-memory-rag/tests/validation_test.rs`

**Steps (RED → GREEN):**
1. Scaffold crate manifest + minimal stubs for `error.rs`, `models.rs`, `lib.rs`.
2. Write failing tests in `validation_test.rs`: `SopMemoryErrorCode` `SCREAMING_SNAKE_CASE` serde/Display + `PartialUpsertReport`; `schemars::schema_for!` on all public DTOs (`SearchRequest`, `SearchResponse`, `RetrievedChunk`, `SimilarDocCandidate`, `UpsertReport`, `SopMemoryConfig`); `SopMemoryConfig` manual `Debug` redacts `api_key` as `"<REDACTED>"`; `SopMemoryConfig::validate()` rejects `NaN`/`Inf`, out-of-range cosines, `rrf_k <= 0.0`, `query_timeout_ms == 0`, `ingest_batch_timeout_ms == 0`, empty `collection`, non-`http`/`https` `qdrant_url`; `validate_for_reranker(true)` rejects `min_rerank_score: None`; `LocalBgem3Config` & `LocalRerankerConfig` validate `max_length` in `1..=8192`.
3. Implement `error.rs` & `models.rs`.
4. Verify: `cargo test -p sop-memory-rag --test validation_test && cargo test zero_db_policy && cargo fmt --all -- --check && cargo clippy --workspace --all-targets -- -D warnings`.

---

### Task 2: `tokens.rs` — `strict_tokens`, ID/EN Stopwords, `lexical_text`, `cosine`, & Scoped `point_id`
**Files:**
- Create: `crates/sop-memory-rag/src/tokens.rs`
- Edit: `crates/sop-memory-rag/src/lib.rs`, `crates/sop-memory-rag/tests/validation_test.rs`

**Steps (RED → GREEN):**
1. Write failing tests covering:
   - `extract_strict_tokens(&str) -> StrictTokens { domain_ids, paths }` (all lowercase, deduped, Priority 1 `(?i)\bORA-\d{4,5}\b` & `(?i)\bSBL-[A-Z]{3}-\d{5}\b` > Priority 2 `(?i)\b(?:S|CX|EIM)_[A-Z0-9_]{2,}\b` > Priority 3 anchored `(?:^|[\s"'(\[=])(/(?:opt|etc|var|usr)/[a-zA-Z0-9_./-]+)` with trailing `.,;)]/` stripped, capped at 64 preserving priority).
   - Verify lowercase `"ora-01017"`, `"s_order_x"` extract cleanly; URLs `"https://example.com/opt/foo"` do NOT extract `/opt/foo`; generic CLI words (`chmod`, `sqlplus`, `openssl`, `-f`) are NOT extracted; `/etc/hosts` goes into `paths` (Priority 3), NOT `domain_ids`.
   - `custom_stopwords()` includes curated ID/EN stopwords and explicitly preserves negations (`tidak`, `belum`, `bukan`, `jangan`, `gagal`, `error`, `not`, `no`, `cannot`, `timeout`, `stop`, `down`, `off`).
   - `build_lexical_text(&section_path, &content, &asset_captions)` joins `section_path` with `" > "` and scrubs secrets via `sop_core::scrub_secrets` (0 `-storepass`/`password=` leaks).
   - `chunk_point_id(doc_id, doc_version, chunk_id)` produces deterministic UUIDv5 distinct across versions/docs; `cosine_similarity(&[f32], &[f32])` handles zero-norm & mismatched length safely without panic.
2. Implement `tokens.rs`.
3. Verify: `cargo test -p sop-memory-rag --test validation_test && cargo clippy --workspace --all-targets -- -D warnings`.

---

### Task 3: `transport.rs` — Thin `QdrantTransport` Trait, `QdrantGrpcTransport` & Offline `FakeTransport`
**Files:**
- Create: `crates/sop-memory-rag/src/transport.rs`
- Create: `crates/sop-memory-rag/src/embedder.rs` (trait `DenseEmbedder` only + `DeterministicMockEmbedder` in `tests/` helper or `#[cfg(test)]`)
- Create: `crates/sop-memory-rag/src/reranker.rs` (trait `Reranker` + `NoopReranker`)
- Edit: `crates/sop-memory-rag/src/lib.rs`

**Steps (RED → GREEN):**
1. Define narrow `#[async_trait] pub trait QdrantTransport: Send + Sync` covering only the exact Qdrant 1.20 RPCs needed by `store.rs` and `engine.rs`:
   - `health_check(collection)`
   - `collection_schema(collection)` → `Option<CollectionSchemaInfo>` (`dense_dim`, `dense_distance`, existing payload index map)
   - `create_collection(collection, dense_dim)`
   - `create_payload_index(collection, spec)`
   - `max_doc_version(collection, doc_id, active_only)` (uses `ScrollPointsBuilder::order_by(OrderByBuilder::new("doc_version").direction(Direction::Desc))`, `limit = 1`)
   - `upsert_points(collection, points)` (`wait = true`)
   - `count_points(collection, filter)` (`exact = true`)
   - `set_payload(collection, filter, payload)` (`wait = true`)
   - `delete_points(collection, filter)` (`wait = true`)
   - `query_batch(collection, legs)` (uses `QueryBatchPointsBuilder`, `VectorsSelector(["dense"])` on BM25 leg, extracts named `"dense"` vector from `VectorsOptions::Vectors` without `.unwrap()`)
2. Implement `QdrantGrpcTransport` (using `qdrant-client 1.20.0`, optional `api_key`, `timeout`) and pure protobuf/payload conversion helpers with unit tests for payload round-trip + named-vector extraction.
3. Verify: `cargo test -p sop-memory-rag && cargo fmt --all -- --check && cargo clippy --workspace --all-targets -- -D warnings`.

### Checkpoint 1 (After Tasks 1–3)
- `crates/sop-memory-rag` compiles cleanly on `lightvela-vm` (`fastembed` `rustls-tls` + `qdrant-client 1.20.0`), `zero_db_policy` passes, `validation_test` & `transport` conversion tests pass with 0 clippy warnings.

---

### Task 4: `store.rs` — `QdrantSopStore<T, E>` (Schema, `Weak` Lock, 7-Step Zero-Downtime Upsert, Archive, Health)
**Files:**
- Create: `crates/sop-memory-rag/src/store.rs`
- Create: `crates/sop-memory-rag/tests/versioning_test.rs`
- Edit: `crates/sop-memory-rag/src/lib.rs`

**Steps (RED → GREEN):**
1. Write failing offline tests in `versioning_test.rs` driving the **real** `QdrantSopStore` over a stateful `FakeTransport`:
   - `QdrantSopStore::new()` rejects invalid config (`NaN`, empty collection, bad URL).
   - `ensure_collection()` creates missing collection & all 10 payload indexes; idempotent retry after partial init creates only missing indexes; mismatched dim (`768`), distance (`Dot`), or incompatible index type returns `SCHEMA_MISMATCH`.
   - Step-1 fail-closed validation: `batch_size == 0` (`INVALID_ARGUMENT`), empty/untrimmed `doc_id` or `chunk_id`, `!metadata.is_active`, `metadata.valid_until.is_some()`, `!chunk.is_active`, `chunk.valid_until.is_some()`, mismatched metadata/chunk fields, `asset_ids.len() != asset_captions.len()`, duplicate `chunk_id`, empty or untrimmed `role_acl` (`INVALID_ROLE_ACL`).
   - Defense-in-depth scrub: plaintext `-storepass` / `password=` in `content`, `section_path`, `section_heading`, `asset_captions` is scrubbed before embedding & upsert, and `content_sha256` is recomputed on scrubbed content; raw secrets never appear in `SopMemoryError.message`.
   - 7-step ordering & zero-downtime versioning: `v1 → v2` executes `upsert(v2)` **before** `count + set_payload(doc_version < 2)` **before** `count + delete_points(NOT ingest_run_id)`; returns accurate `UpsertReport`; re-ingest with fewer chunks prunes trailing orphans O(1).
   - Concurrent `v2` & `v3` upserts on same `doc_id` serialize cleanly via `Weak` lock map (+ `retain` cleanup verified) — never leaves 0 active versions and never regresses to `v2`.
   - Stale version guard: uploading `v1` after `v2` (whether `v2` is active OR archived!) returns `STALE_VERSION_REJECTED`; `allow_version_rollback = true` succeeds and sets `valid_until = Utc::now().max(metadata.valid_from)` (never `< valid_from`).
   - Mid-sequence failure in step 6 or step 7 returns `Err(SopMemoryError { code: PartialUpsert, partial_report: Some(...), .. })`.
   - Length-sorted batching forces `batch_size = 1` for chunks `> 1500` chars; `archive_document()` & `active_version()` reject untrimmed `doc_id` and return exact counts / `MAX(doc_version)`; `health_check()` delegates cleanly; non-finite / wrong-dim embedder output fails `EMBEDDING_FAILED`.
2. Implement `store.rs`.
3. Verify: `cargo test -p sop-memory-rag --test versioning_test && cargo clippy --workspace --all-targets -- -D warnings`.

---

### Task 5: `engine.rs` — `HybridRetriever<T, E, R>` (1× `query_batch`, Rust RRF, `NoSopMatch` Gate, Similar Docs, Offline `retrieval_recall`)
**Files:**
- Create: `crates/sop-memory-rag/src/engine.rs`
- Create: `crates/sop-memory-rag/tests/retrieval_gate_test.rs`
- Edit: `crates/sop-memory-rag/src/lib.rs`

**Steps (RED → GREEN):**
1. Write failing offline tests in `retrieval_gate_test.rs` driving the **real** `HybridRetriever` over `FakeTransport`:
   - `HybridRetriever::new()` enforces `config.validate_for_reranker(reranker.is_enabled())` (rejects active reranker with `min_rerank_score: None`!).
   - Fail-closed filters: empty query (`EMPTY_QUERY`), empty/untrimmed `caller_role` (`INVALID_ROLE_ACL`), non-admin `include_inactive = true` (`UNAUTHORIZED_INACTIVE_ACCESS`), segment `Some(Ebis)` + `include_general = true` → `{EBIS, GENERAL}` vs `false` → `{EBIS}`, `role_acl` filter attached to **every** leg of `query_batch`, query scrubbed before embed/search.
   - Leg B BM25-only hit (outside top-P Leg A) has exact `dense_cosine` computed from Leg B's returned `"dense"` vector and passes `bm25 >= 3.0 && dense >= 0.35` (does NOT get dropped!).
   - Leg C `strict_tokens` runs with `Query::new_nearest(q_vec)` (never unranked UUID scan); Priority 1–2 (`ora-01017`, `s_order_x`) passes gate even on bare code, whereas Priority 3 (`/etc/hosts`) & generic CLI (`chmod`) require `dense >= 0.35` / `0.52` → OOD *"cara chmod file musik"* & *"/etc/hosts"* & *"bagaimana cara memasak nasi goreng"* return `MatchStatus::NoSopMatch` (`hits = []`).
   - Composite key `(doc_id, doc_version, chunk_id)` RRF & dedup: `include_inactive = true` (`admin_sop`) preserves BOTH `v1` and `v2` even when `chunk_id` is non-versioned (`"c0"`); `include_inactive = false` collapses to **all** chunks of `max_doc_version(doc_id)`.
   - Active reranker (`MockReranker`): validates `is_finite()` & output length (`RERANK_FAILED` on `NaN`), applies `min_rerank_score`, emits `ScoreKind::Reranker`; `NoopReranker` emits `ScoreKind::Rrf`.
   - `find_similar_active_documents()`: non-admin → `UNAUTHORIZED`; `limit == 0` → `Ok(vec![])`; `limit > 20` clamped; uses `P = max(40, limit * 8)`; groups by `doc_id` (max score) and returns `segment` + `valid_from`; unrelated title → `Ok(vec![])`.
   - **`retrieval_recall` offline test:** 15 synthetic MO NCX queries verify **Recall@5 ≥ 90%** deterministically without network.
2. Implement `engine.rs`.
3. Verify: `cargo test -p sop-memory-rag --test retrieval_gate_test && cargo test -p sop-memory-rag retrieval_recall && cargo clippy --workspace --all-targets -- -D warnings`.

---

### Task 6: Local ONNX `LocalBgem3Embedder` / `LocalOnnxReranker`, Live Qdrant `1.20.2` Integration Tests & Final Gate
**Files:**
- Edit: `crates/sop-memory-rag/src/embedder.rs` (add `LocalBgem3Embedder` using `Bgem3Embedding::try_new_from_path`, `Arc<tokio::sync::Mutex<_>>`, `lock_owned()` + `spawn_blocking` + timeout)
- Edit: `crates/sop-memory-rag/src/reranker.rs` (add `LocalOnnxReranker` using `TextRerank::try_new_from_user_defined(OnnxSource::File, ...)`, `Arc<tokio::sync::Mutex<_>>`, `lock_owned()` + `spawn_blocking` + timeout)
- Create: `crates/sop-memory-rag/tests/qdrant_live_test.rs` (gated on `QDRANT_TEST_URL`, Drop/teardown cleanup guard for `test_sop_<uuid>`)
- Create: `crates/sop-memory-rag/tests/embedder_live_test.rs` (gated on `SOP_BGE_M3_DIR`)

**Steps (RED → GREEN):**
1. Write `LocalBgem3Embedder` & `LocalOnnxReranker` with offline config/missing-path error tests (`MODEL_LOAD_FAILED`, `INVALID_ARGUMENT` on `max_length == 0 || > 8192`) so error paths are covered offline too.
2. Write `qdrant_live_test.rs` testing real Qdrant `1.20.2` (`http://100.76.73.71:6334`):
   - `ensure_collection()` idempotency + `SCHEMA_MISMATCH` on dim mismatch.
   - All-stopword BM25 query (`Ok(0 hits)`), 10 OOD Indonesian queries + `"chmod file musik"` + `"/etc/hosts"` → `MatchStatus::NoSopMatch`.
   - Near-collision `"ora-01017"` vs `ORA-12154` & `"s_order_x"` vs `S_ORDER` → rank #1; negation `"tidak bisa login ... belum aktif"` → rank #1.
   - `v1 → v2` zero expired SOP leakage, `role_acl` isolation, `archive_document`, `find_similar_active_documents` grouped by `doc_id`, and live `retrieval_recall` (Recall@5 ≥ 90%) + measured 3-leg `query_batch` latency p95 ≤ 800 ms.
3. Write `embedder_live_test.rs` testing real `~/ykztir-services/models/bge-m3-onnx-int8` (`dim == 1024`, `max_length == 1024`, 4,800-char chunk, INT8 batch stability `cosine >= 0.999`).
4. Run full verification suite on `lightvela-vm` (offline AND live):
   - `cargo fmt --all -- --check`
   - `cargo clippy --workspace --all-targets -- -D warnings`
   - `cargo test --workspace`
   - `QDRANT_TEST_URL=http://100.76.73.71:6334 SOP_BGE_M3_DIR=$HOME/ykztir-services/models/bge-m3-onnx-int8 cargo test -p sop-memory-rag --test qdrant_live_test --test embedder_live_test`
   - `cargo llvm-cov --workspace --fail-under-lines 80`
   - `cargo test zero_db_policy`
   - `gitleaks detect --source . --redact --no-banner`
   - `bash ./init.sh`
5. Run fresh-context whole-branch adversarial review (`code-reviewer` subagent) on `crates/sop-memory-rag`, fix any Critical/Important findings via TDD, re-verify all gates, and update `feature_list.json`, `progress.md`, `session-handoff.md`, & Obsidian handoff!

### Checkpoint 2 (Module 2 Complete Gate)
- Offline `cargo test --workspace` + live `qdrant_live_test` + `embedder_live_test` all PASS, `cargo llvm-cov --workspace --fail-under-lines 80` PASS (offline!), `0` clippy/fmt/gitleaks issues, `zero_db_policy` PASS, Fresh-Context Code Review clean, harness & Obsidian updated.
