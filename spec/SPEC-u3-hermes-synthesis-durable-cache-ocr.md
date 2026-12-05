# SPEC — Upgrade Slice U3: Evidence-Driven Hermes Skill Synthesis, Durable PG Job Queue, `moka` Caching & Local Pure-Rust `ocrs` OCR Fallback (`F11-u3-hermes-synthesis-durable-cache-ocr`)

- **Feature ID:** `F11-u3-hermes-synthesis-durable-cache-ocr`
- **Status:** Draft v2 (Gate G1 audit findings `C1`–`C4`, `R1`–`R6`, `M1`–`M4` addressed — ready for Gate G1 v2 re-audit)
- **Dependencies:** `F10-u2-self-rag-feedback-memory` (`main` @ `da8e5f7`, CI run `47557072633` 4/4 `success`)
- **Authoritative Constraints:** `CONSTRAINTS.md` (immutable), `ADR-002` (Zero Direct DB / Zero Prod Execution), `ADR-003` (100% Pure Rust backend workspace, zero Python/C++ OCR runtime, zero `openssl-sys`)

---

## 1. Objective & Non-Goals

### Objective
Add four production-hardening, 100% Pure Rust upgrades on top of `F0`–`F10` without removing or weakening any existing capability:
1. **Evidence-Driven LLM Skill Synthesis & Auto-Regression Case Draft (`crates/hermes-eval`):** Upgrade Loop 2 proposal generation from static boilerplate to optional evidence-driven local LLM synthesis (hardened against XML/markdown prompt breakout, validated through `validate_proposed_skill_content`, with mandatory deterministic fallback) plus scrubbed, anonymized Golden Regression Case YAML draft generation — while preserving `H2` (`skills/{ebis,retail,wibs,general}.md`-only Git write allowlist).
2. **Durable PostgreSQL Job Queue (`0011_durable_jobs.sql`, `crates/triage-engine` + daemons):** Native `sqlx 0.9.1` `FOR UPDATE SKIP LOCKED` durable job queue with lease expiry reclaim/dead-letter, attempt-fenced worker completion/failure, exponential backoff retries, dead-letter queue, Admin REST APIs (`/api/v1/admin/jobs`, `/api/v1/admin/jobs/{job_id}/requeue`), and integration into `triage-automation` & `hermes-eval-daemon` (zero external job-queue crate, zero `sqlx` duplication).
3. **`moka` Concurrent In-Process Cache (`moka 0.12`, `crates/sop-memory-rag` + `crates/triage-engine`):** Bounded async `moka::future::Cache` (`CachedDenseEmbedder`) for hot single-query BGE-M3 embeddings (`sop_core::sha256_text` keyed, zero raw query text stored in keys) + tamper-proof SHA-256-keyed `moka::sync::Cache` in `SkillLoader` skipping repeated regex scrubbing & frontmatter parsing on hot turns without weakening `soul.md` integrity checks.
4. **Optional Pure-Rust Local `ocrs` OCR Fallback (`ocrs 0.14` + `rten 0.28`, `crates/sop-ingestion`):** Offline pure-Rust OCR fallback (`OcrEngineProvider`, `OcrsLocalEngine`, `OcrFallbackCaptioner`) invoked automatically when VLM captioning returns `CaptionStatus::Noop` or `CaptionStatus::Failed`, bounded by model/image/dimension limits, scrubbed via `sop_core::scrub_secrets`, zero Tesseract/C++/Python, zero `openssl-sys`.

### Non-Goals
- No external `apalis` crate (avoids `sqlx 0.8` vs `0.9.1` duplication and keeps zero `openssl-sys`).
- No auto-modification of `evals/golden_dataset/cases.yaml` or `soul.md` (`H2` and 90-case CI validator remain strictly human-gated).
- No schema change to `0007_hermes_eval.sql`.
- No new variant added to `sop_core::CaptionStatus` (`Ok | Noop | Failed` contract unchanged).
- No binary `.rten` OCR model weights committed to git (loaded from operator-supplied local disk paths, offline unit-tested via `OcrEngineProvider` fake).
- No changes to `CONSTRAINTS.md` or `C:\Users\Administrator\web`.

---

## 2. Deliverable 1 — Evidence-Driven LLM Skill Synthesis & Regression Case Draft (`crates/hermes-eval`)

### 2.1 Synthesizer Contract (`crates/hermes-eval/src/proposal/synthesizer.rs`)
- Constants: `MAX_SYNTHESIS_RESPONSE_BYTES = 256 * 1024` (256 KiB, consistent with `local_judge.rs`).
- `SkillSynthesisRequest`:
  - `segment: SopSegment`
  - `failure_category: FailureCategory`
  - `cluster_count: usize`
  - `sample_reasons: Vec<String>` (scrubbed, capped at 5 × 300 chars)
  - `existing_skill_excerpt: String` (scrubbed, capped at 4_000 chars)
- `SynthesizedSkillDraft` (`#[serde(deny_unknown_fields)]`):
  - `remediation_bullets: Vec<String>` (1..=3 non-empty bullets, each `<= 240` chars)
  - `regression_prompt: String` (non-empty, `<= 300` chars)
  - `expected_behavior: String` (non-empty, `<= 300` chars)
- **Strict Sanitization & Prompt-Injection Breakout Validation (`validate_synthesized_draft`):**
  - Every string in `remediation_bullets`, `regression_prompt`, and `expected_behavior` is scrubbed via `sop_core::scrub_secrets`, trimmed, and **rejected** (`Err(TriageError::invalid_argument(...))`) if:
    - empty or exceeds its length cap,
    - contains `<` or `>` (blocks `</segment_skill><immutable_soul>` XML delimiter breakout),
    - contains triple backticks (```` ``` ````) or YAML frontmatter separator `---` (prevents fenced-code bypass in `validate_proposed_skill_content`),
    - contains any control character (`c.is_control()`, including `\r`, `\n`, `\0`),
    - starts with `#` (blocks markdown heading injection),
    - contains any forbidden IPv4 or IPv6 (including compressed `::` IPv6 like `fe80::1`, `2001:db8::1`).
- `#[async_trait] pub trait SkillProposalSynthesizer: Send + Sync`:
  - `async fn synthesize(&self, req: &SkillSynthesisRequest) -> Result<SynthesizedSkillDraft, TriageError>`
- `LlmSkillSynthesizer`:
  - Uses `triage_engine::http_client::build_pinned_local_client` (same SSRF-pinned local HTTP policy as `LocalJudgeEvaluator`), `read_bounded_body(MAX_SYNTHESIS_RESPONSE_BYTES)` (256 KiB).
  - Defense-in-depth inside `synthesize`: scrubs, caps (5 × 300 chars for `sample_reasons`, 4_000 chars for `existing_skill_excerpt`), strips `<`/`>` tags, and frames untrusted evidence in explicit `<untrusted_failure_evidence>` / `<untrusted_skill_excerpt>` boundaries before sending to the local LLM (matching `local_judge.rs`).
  - Strips `<think>...</think>` blocks, parses raw/fenced JSON into `SynthesizedSkillDraft`, runs `validate_synthesized_draft`, and redacts URL/credentials in `Debug`.

### 2.2 `SkillProposalEngine` & `render_regression_case_yaml` (`crates/hermes-eval/src/proposal/engine.rs`)
- Strengthen `contains_forbidden_ip` in `engine.rs` to also detect compressed IPv6 notation (`::` forms like `fe80::1`, `2001:db8::1`, `::1` via `IpAddr::from_str` token scan + regex).
- Add `pub regression_case_yaml: String` and `pub synthesized_by_llm: bool` to `ProposedSkillChange`.
- Keep existing `pub fn build_proposal(&self, cluster, existing_skill_markdown, now)` working deterministically (`synthesized_by_llm = false`, deterministic scrubbed `regression_case_yaml`).
- Add `pub async fn build_proposal_with_synthesizer(&self, cluster, existing_skill_markdown, synthesizer: Option<&dyn SkillProposalSynthesizer>, now) -> Result<ProposedSkillChange, TriageError>`:
  - **Pre-validation first:** Validate `existing_skill_markdown` frontmatter, segment, and `target_path` *before* calling `synth.synthesize(...)` so invalid inputs fail fast without wasting an LLM call.
  - If `synthesizer` is `Some(synth)`: invoke `synth.synthesize(...)`; if it returns `Ok(draft)` passing `validate_synthesized_draft` AND assembling `proposed_raw` passes `validate_proposed_skill_content(&target_path, cluster.segment, &proposed_raw)`, return `synthesized_by_llm = true` + synthesized `regression_case_yaml`.
  - If `synthesizer` is `None` OR errors OR fails validation → log `tracing::warn!` (error code only) and transparently fall back to deterministic `build_proposal(...)` (`synthesized_by_llm = false`).
- `pub fn render_regression_case_yaml(segment: SopSegment, failure_category: FailureCategory, date_compact: &str, short_sha: &str, prompt: &str, expected: &str) -> String`:
  - Scrubs secrets, strips control chars/newlines, replaces any IPv4 or IPv6 (including compressed `::` IPv6) literals with `<HOST_REDACTED>`, escapes YAML double-quoted strings cleanly (`\` and `"`), and emits keys aligned with `evals/golden_dataset/cases.yaml`:
    - `id: "NCX-HERMES-{SEG}-{date_compact}-{short_sha}"`
    - `category: "hermes_regression_draft"`
    - `segment: "{segment}"`
    - `notes: "Auto-drafted regression candidate (human review required before merging to cases.yaml)"`
    - `turns:` with `user` (`prompt`) and `expected_behavior` (`expected`).
- `HermesPipeline` (`pipeline.rs`):
  - Add `pub synthesizer: Option<Arc<dyn SkillProposalSynthesizer>>` (wired automatically in `hermes-eval-daemon` from `cfg.judge_base_url` + `cfg.judge_model`).
  - Surface `regression_case_yaml` cleanly inside the persisted `SkillProposalRecord.diff_summary` (appended after a `\n\n--- Regression Case Draft ---\n` section, scrubbed and truncated safely on char boundary to `<= 4_000` chars) so Admin reviewers can inspect/copy it without altering `0007_hermes_eval.sql` or weakening `H2`.
  - `GitPrSink` continues writing **only** `skills/{ebis,retail,wibs,general}.md` (`H2`).

### 2.3 Acceptance Criteria (AC-1)
- Valid LLM-synthesized bullets populate the proposed `skills/<segment>.md` diff (`synthesized_by_llm == true`), pass `validate_synthesized_draft` and `validate_proposed_skill_content`, and append the scrubbed regression YAML draft into `diff_summary` (`<= 4_000` chars).
- LLM synthesis failure, timeout, malformed JSON, XML breakout (`</segment_skill>`), triple-backtick injection (```` ``` ````), or IPv4/compressed-IPv6 leak transparently falls back to deterministic `build_proposal` (`synthesized_by_llm == false`, zero pipeline crash).
- Invalid `existing_skill_markdown` fails fast before invoking the synthesizer.
- `GitPrSink` never writes outside `ALLOWED_SKILL_TARGETS` (`skills/{ebis,retail,wibs,general}.md`).

---

## 3. Deliverable 2 — Durable PostgreSQL Job Queue (`crates/triage-engine` + daemons)

### 3.1 Database Migration (`crates/triage-engine/migrations/0011_durable_jobs.sql`, LF)
- Table `durable_jobs`:
  - `job_id UUID PRIMARY KEY`
  - `job_kind TEXT NOT NULL CHECK (job_kind IN ('sop_freshness_audit', 'knowledge_consistency_sync', 'periodic_triage_report_draft', 'hermes_eval_cycle'))`
  - `idempotency_key TEXT NOT NULL CHECK (char_length(idempotency_key) BETWEEN 1 AND 128)`
  - `payload JSONB NOT NULL DEFAULT '{}'::jsonb`
  - `status TEXT NOT NULL CHECK (status IN ('queued', 'running', 'completed', 'dead_letter'))`
  - `priority INTEGER NOT NULL DEFAULT 0 CHECK (priority BETWEEN -100 AND 100)`
  - `attempts INTEGER NOT NULL DEFAULT 0 CHECK (attempts >= 0)`
  - `max_attempts INTEGER NOT NULL DEFAULT 3 CHECK (max_attempts BETWEEN 1 AND 10)`
  - `run_after TIMESTAMPTZ NOT NULL DEFAULT now()`
  - `leased_by TEXT NULL CHECK (leased_by IS NULL OR char_length(leased_by) <= 128)`
  - `lease_expires_at TIMESTAMPTZ NULL`
  - `last_error_code TEXT NULL CHECK (last_error_code IS NULL OR char_length(last_error_code) <= 64)`
  - `created_at TIMESTAMPTZ NOT NULL DEFAULT now()`
  - `updated_at TIMESTAMPTZ NOT NULL DEFAULT now()`
  - `finished_at TIMESTAMPTZ NULL`
- Indexes:
  - `CREATE UNIQUE INDEX idx_durable_jobs_active_idempotency ON durable_jobs (job_kind, idempotency_key) WHERE status IN ('queued', 'running');`
  - `CREATE INDEX idx_durable_jobs_queued_claim ON durable_jobs (priority DESC, run_after ASC, created_at ASC) WHERE status = 'queued';`
  - `CREATE INDEX idx_durable_jobs_running_lease ON durable_jobs (lease_expires_at ASC) WHERE status = 'running';`
  - `CREATE INDEX idx_durable_jobs_admin_page ON durable_jobs (created_at DESC, job_id DESC);`

### 3.2 Repository & Worker Semantics (`crates/triage-engine/src/jobs/`)
- Module `crates/triage-engine/src/jobs/{mod.rs, repo_memory.rs, repo_postgres.rs}`:
  - `DurableJobKind`: `SopFreshnessAudit`, `KnowledgeConsistencySync`, `PeriodicTriageReportDraft`, `HermesEvalCycle`.
  - `DurableJobStatus`: `Queued`, `Running`, `Completed`, `DeadLetter`.
  - `pub const MAX_JOBS_PER_CYCLE: usize = 32;`
  - `pub fn retry_backoff_secs(attempts: i32) -> i64`: `30 * 2^(attempts - 1)` clamped to `3_600` seconds (30s, 60s, 120s, ... <= 1h).
  - `DurableJobRepository` trait (`InMemoryDurableJobRepository` + `SqlxDurableJobRepository`):
    - `enqueue(&self, input: EnqueueJobInput) -> Result<EnqueueJobOutcome, TriageError>`:
      - Validates `idempotency_key` trimmed `1..=128` chars, `priority` `-100..=100`, `max_attempts` `1..=10`, scrubs JSON payload strings, enforces serialized payload `<= 16_384` bytes.
      - Uses bounded retry loop (up to 3 attempts): `INSERT ... ON CONFLICT (job_kind, idempotency_key) WHERE status IN ('queued', 'running') DO NOTHING RETURNING *`; if `None`, `SELECT ... WHERE job_kind = $1 AND idempotency_key = $2 AND status IN ('queued', 'running') LIMIT 1` (`fetch_optional`); if `Some(existing)` return `EnqueueJobOutcome { inserted: false, job: existing }`, else retry insert (handles the rare race where the conflicting active row completed between `INSERT` and `SELECT`).
    - `claim_next(&self, worker_id: &str, allowed_kinds: &[DurableJobKind], lease_secs: i64, now: DateTime<Utc>) -> Result<Option<DurableJobRecord>, TriageError>`:
      - Validates non-empty trimmed `worker_id <= 128` chars, `lease_secs` within `10..=3_600`, non-empty `allowed_kinds`.
      - Inside a single DB transaction (`Sqlx`):
        1. Dead-letters expired running jobs without lock contention via bounded CTE:
           `WITH expired AS (SELECT job_id FROM durable_jobs WHERE status = 'running' AND lease_expires_at <= $1 AND attempts >= max_attempts AND job_kind = ANY($2) FOR UPDATE SKIP LOCKED LIMIT 100) UPDATE durable_jobs SET status = 'dead_letter', last_error_code = 'LEASE_EXPIRED', finished_at = $1, lease_expires_at = NULL, updated_at = $1 FROM expired WHERE durable_jobs.job_id = expired.job_id`.
        2. Selects 1 eligible row (`(status = 'queued' AND run_after <= $1) OR (status = 'running' AND lease_expires_at <= $1 AND attempts < max_attempts)`) matching `job_kind = ANY($2)` ordered by `priority DESC, run_after ASC, created_at ASC FOR UPDATE SKIP LOCKED LIMIT 1`.
        3. Updates `status = 'running'`, `attempts = attempts + 1`, `leased_by = worker_id`, `lease_expires_at = now + lease_secs`, `updated_at = now` and returns the claimed `DurableJobRecord`.
    - `complete(&self, job_id: Uuid, worker_id: &str, expected_attempt: i32, now: DateTime<Utc>) -> Result<bool, TriageError>`:
      - Fenced with `WHERE job_id = $1 AND status = 'running' AND leased_by = $2 AND attempts = $3` (prevents both cross-worker AND same-`worker_id` stale-attempt completion!) → sets `status = 'completed'`, `finished_at = $4`, `lease_expires_at = NULL`, `updated_at = $4`.
    - `fail(&self, job_id: Uuid, worker_id: &str, expected_attempt: i32, error_code: &str, now: DateTime<Utc>) -> Result<Option<DurableJobRecord>, TriageError>`:
      - Fenced with `WHERE job_id = $1 AND status = 'running' AND leased_by = $2 AND attempts = $3`; if `attempts < max_attempts`, transitions to `queued` with `run_after = now + retry_backoff_secs(attempts)`, `leased_by = NULL`, `lease_expires_at = NULL`; else transitions to `dead_letter` with `finished_at = now`, `lease_expires_at = NULL`. Always stores scrubbed, truncated `last_error_code <= 64` chars (no raw error details/secrets).
    - `list_admin(&self, filter: DurableJobFilter) -> Result<DurableJobPage, TriageError>`: 2-tuple `PageCursor(created_at, job_id)`, `limit 1..=100`, optional `status` & `job_kind`.
    - `requeue_dead_letter(&self, job_id: Uuid, now: DateTime<Utc>) -> Result<DurableJobRecord, TriageError>`:
      - Atomic transaction (`SELECT status FROM durable_jobs WHERE job_id = $1 FOR UPDATE`):
        - Not found → `404 TriageErrorCode::JobNotFound`.
        - Found with `status != 'dead_letter'` → `409 TriageErrorCode::ReviewConflict`.
        - Found with `status == 'dead_letter'` → `UPDATE durable_jobs SET status = 'queued', attempts = 0, run_after = $now, leased_by = NULL, lease_expires_at = NULL, last_error_code = NULL, finished_at = NULL, updated_at = $now WHERE job_id = $job_id RETURNING *`.
        - Intercepts `db::is_unique_violation(&err, "idx_durable_jobs_active_idempotency")` (and checks active `(job_kind, idempotency_key)` collision in `InMemoryDurableJobRepository`) → maps cleanly to `409 TriageErrorCode::ReviewConflict` (never `500 INTERNAL`).

### 3.3 Admin REST API, Error Taxonomy, Audit & Daemon Wiring
- Error taxonomy sync (39 → 40 error codes):
  - `crates/triage-engine/src/error.rs`: add `TriageErrorCode::JobNotFound` (`"JOB_NOT_FOUND"`, `StatusCode::NOT_FOUND`, update `[TriageErrorCode; 40]`).
  - `crates/triage-engine/tests/error_mapping_test.rs`: update `[(TriageErrorCode, u16); 40]`.
  - `web/src/lib/api/wire.ts`: add `"JOB_NOT_FOUND"` to `ERROR_CODES` (40 entries).
  - `web/src/lib/api/wire-literals.test.ts`: update `toHaveLength(40)` and assert `"JOB_NOT_FOUND"`.
- Audit event:
  - Add `AuditEventKind::DurableJobRequeued` (`"DURABLE_JOB_REQUEUED"`).
  - Audit detail carries `{ "job_id": ..., "job_kind": ..., "previous_status": "dead_letter" }` (zero raw payload) with `request_id_from(&headers)`.
- `ApiState` & Router:
  - Add `pub jobs: Arc<dyn DurableJobRepository>` to `ApiState` (default `Arc::new(InMemoryDurableJobRepository::new())` in `ApiState::new()`, `.with_jobs(...)` wired to `SqlxDurableJobRepository` in `api/mod.rs::run_api()`).
  - Mount in `api/router.rs`:
    - `GET /api/v1/admin/jobs` (`RequireAdmin`, `Option<String>` query params `status`, `job_kind`, `limit`, `cursor` → JSON `400 INVALID_ARGUMENT`).
    - `POST /api/v1/admin/jobs/{job_id}/requeue` (`RequireAdmin`, `Path<String>` + `Uuid::parse_str` → JSON `400 INVALID_ARGUMENT` on malformed UUID, appends `AuditEventKind::DurableJobRequeued`, returns `200 OK` JSON `DurableJobRecord`).
- Daemon wiring (`triage-automation` & `hermes-eval-daemon`):
  - Enqueue idempotent durable jobs per cycle with validated JSON payload (`{"stale_days": u32}` for `triage-automation`, `{"lookback_hours": i64}` for `hermes-eval-daemon`, falling back safely to CLI values if absent) and drain up to `MAX_JOBS_PER_CYCLE` (32) claimed jobs via `claim_next` → execute → `complete(job_id, worker_id, claimed.attempts, now)` / `fail(job_id, worker_id, claimed.attempts, err.code.as_str(), now)`.
  - Error semantics: on execution failure, call `repo.fail(...)` first; in `--once` mode return `Err(err)` (preserving exit-code-1 contract), while in daemon mode (`!cli.once`) log `tracing::warn!` (error code only) and continue to the next cycle so exponential backoff retries execute.

### 3.4 Acceptance Criteria (AC-2)
- Concurrent/duplicate `enqueue` with the same `(job_kind, idempotency_key)` while queued/running inserts only 1 row (`inserted == false` on second call).
- `claim_next` enforces `FOR UPDATE SKIP LOCKED` (never double-claims), increments `attempts`, and reclaims expired leases (or dead-letters expired leases at `attempts >= max_attempts` via bounded `FOR UPDATE SKIP LOCKED` CTE).
- Stale worker calling `complete`/`fail` after lease transfer — **including the same `worker_id` holding a stale `expected_attempt`** — is fenced (`false`/`None`).
- Failing a job retries with exponential backoff until `max_attempts`, then transitions to `dead_letter`; `POST /api/v1/admin/jobs/{id}/requeue` resets `dead_letter` → `queued` (`attempts = 0`, `finished_at = None`, `last_error_code = None`, `run_after = now`), returns `409 REVIEW_CONFLICT` on active-key collision or non-`dead_letter`, returns `404 JOB_NOT_FOUND` on unknown ID, `400 INVALID_ARGUMENT` on malformed UUID, `403 FORBIDDEN` for non-admin, and writes `DURABLE_JOB_REQUEUED` audit event.
- Live PostgreSQL test verifies `0011_durable_jobs.sql`, `FOR UPDATE SKIP LOCKED` claim, same-worker stale-attempt fencing, backoff retry, dead-letter, active-key requeue `409` conflict, clean requeue reset, and 2-tuple keyset cursor pagination.

---

## 4. Deliverable 3 — `moka` Concurrent In-Process Cache (`crates/sop-memory-rag` + `crates/triage-engine`)

### 4.1 Dependency
- Workspace `Cargo.toml`: `moka = { version = "0.12", default-features = false, features = ["future", "sync"] }` (`0 openssl-sys`).

### 4.2 Hot Query Embedding Cache (`crates/sop-memory-rag/src/embedder.rs`)
- `EmbeddingCacheConfig { max_capacity: u64 (default 1_024, validated 1..=100_000), ttl_secs: u64 (default 900, validated 1..=86_400) }`.
- `CachedDenseEmbedder<E: DenseEmbedder>`:
  - `new(inner: E, config: EmbeddingCacheConfig) -> Result<Self, SopMemoryError>` (validates config + `inner.dimension() > 0 && inner.max_length() > 0`).
  - `impl DenseEmbedder for CachedDenseEmbedder<E>`:
    - If `texts.len() != 1`, delegates directly to `self.inner.embed(texts)` (batch ingestion bypasses query cache).
    - If `texts.len() == 1`, computes `key = sop_core::sha256_text(&format!("{}|{}|{}", dim, max_len, texts[0]))`, checks `self.cache.get(&key).await`:
      - Hit → increments `hits`, returns `vec![(*arc_vec).clone()]`.
      - Miss → increments `misses`, calls `self.inner.embed(texts).await?`, validates returned vector length & finiteness, inserts `Arc::new(vec)` into `self.cache`, returns result.
  - Exposes `stats() -> EmbeddingCacheStats { hits: u64, misses: u64, entry_count: u64 }` AND `pub async fn sync_stats(&self) -> EmbeddingCacheStats` (calls `self.cache.run_pending_tasks().await` first for deterministic `entry_count` verification).
  - Generalize `crates/triage-engine/src/api/mod.rs::hybrid_retriever<E: DenseEmbedder + 'static, R: Reranker + 'static>` and wrap `LocalBgem3Embedder` in `CachedDenseEmbedder` inside `build_retrieval_stack_from(&RetrievalEnv)`.

### 4.3 Tamper-Proof SHA-256-Keyed `SkillLoader` Cache (`crates/triage-engine/src/agent/skills.rs`)
- Add an internal bounded `moka::sync::Cache<SkillCacheKey, LoadedPromptContext>` (`max_capacity = 16`, `ttl = 300s`) and `Arc<AtomicU64>` hit/miss counters inside `SkillLoader` (preserving `#[derive(Debug, Clone)]`!).
  - `SkillCacheKey = (SopSegment, String /* soul_sha256 */, Option<String> /* skill_sha256 */)`.
  - `load_for_segment()` STILL performs open-once non-symlink bounded read + real-time SHA-256 hash of `soul.md` (enforcing `expected_soul_sha256` fail-closed!) and `skills/<segment>.md` — guaranteeing **zero TOCTOU / mtime-granularity tampering window** — and performs the `moka` cache lookup **before** running `scrub_secrets(&raw_soul)` and `scrub_secrets(&raw_skill)` + frontmatter parsing, so cache hits skip all regex scrubbing & parsing!
  - Expose `pub fn cache_stats(&self) -> (u64, u64)` (`hits`, `misses`) for deterministic tests.

### 4.4 Acceptance Criteria (AC-3)
- `CachedDenseEmbedder` calls inner embedder once for repeated single-query texts (`hits == 1, misses == 1, entry_count == 1` via `sync_stats().await`), bypasses cache for multi-text batches (`len > 1`), never caches errors, and validates config bounds.
- `SkillLoader` remains `Clone`, hits cache on repeated `load_for_segment` with identical file bytes (`hits >= 1`), AND immediately rejects same-millisecond, same-byte-length `soul.md` tampering with `SoulIntegrityMismatch`!

---

## 5. Deliverable 4 — Optional Pure-Rust Local `ocrs` OCR Fallback (`crates/sop-ingestion`)

### 5.1 Dependencies
- Workspace `Cargo.toml`:
  - `ocrs = "0.14"` (note: `rten` is an unconditional dependency of `ocrs 0.14`, not an optional feature flag)
  - `rten = { version = "0.28", default-features = false, features = ["rten_format"] }`
- Verify `cargo tree -i openssl-sys` remains completely empty!

### 5.2 OCR Module (`crates/sop-ingestion/src/ocr.rs`)
- Constants: `DEFAULT_MAX_OCR_CHARS = 2_000`, `MAX_OCR_MODEL_BYTES = 64 * 1024 * 1024` (64 MiB), `MAX_OCR_IMAGE_BYTES = 32 * 1024 * 1024` (32 MiB), `MAX_OCR_IMAGE_DIMENSION = 8_192`.
- `OcrConfig { detection_model_path: PathBuf, recognition_model_path: PathBuf, max_ocr_chars: usize, max_model_bytes: u64 }` with `validate()` checking non-empty paths, `max_ocr_chars` in `1..=16_000`, and `max_model_bytes` in `1..=MAX_OCR_MODEL_BYTES`.
- `pub trait OcrEngineProvider: Send + Sync`:
  - `fn extract_text(&self, image_bytes: &[u8]) -> Result<String, SopIngestionError>`
- `OcrsLocalEngine`:
  - `from_config(config: OcrConfig) -> Result<Self, SopIngestionError>`: checks `symlink_metadata` (rejects symlinks & non-files), checks file size `1..=config.max_model_bytes` (or open-once bounded read via `Model::load` if supported by `rten 0.28`, otherwise bounded `Model::load_file` for operator-supplied local model paths), builds `ocrs::OcrEngine`.
  - `extract_text(&self, image_bytes: &[u8]) -> Result<String, SopIngestionError>`: rejects empty or `> MAX_OCR_IMAGE_BYTES`, decodes image with `image::Limits` (`max_alloc = Some(MAX_OCR_IMAGE_BYTES as u64)`, `max_image_width = Some(MAX_OCR_IMAGE_DIMENSION)`, `max_image_height = Some(MAX_OCR_IMAGE_DIMENSION)`), converts to RGB8, runs `ocrs::ImageSource::from_bytes` → `prepare_input` → `get_text`, scrubs via `sop_core::scrub_secrets`, truncates to `max_ocr_chars` on char boundary.
- `OcrFallbackCaptioner<V: VisionCaptioner, O: OcrEngineProvider + 'static>`:
  - Stores `vision: V`, `ocr: Arc<O>`, `max_ocr_chars: usize`.
  - Implements `VisionCaptioner`:
    - Delegates `reset_circuit_breaker(&self)` directly to `self.vision.reset_circuit_breaker()`!
    - Runs `self.vision.caption_image(...)` first.
    - When inner status is `CaptionStatus::Ok` → returns inner result directly (never runs OCR unnecessarily).
    - When inner status is `CaptionStatus::Noop` or `CaptionStatus::Failed`:
      - Rejects `image_bytes.is_empty() || image_bytes.len() > MAX_OCR_IMAGE_BYTES` *before* allocating `image_bytes.to_vec()` (returns inner result cleanly).
      - Runs `ocr.extract_text(&owned_bytes)` inside `tokio::task::spawn_blocking`.
      - If `Ok(text)` and trimmed non-empty → scrubs via `scrub_secrets`, truncates to `max_ocr_chars` on char boundary, returns `CaptionResult { caption: format!("[LOCAL_OCR] {text}"), status: CaptionStatus::Ok }`.
      - If `Ok("")` or `Err(_)` (or `JoinError`) → non-fatal, returns the inner `CaptionResult` unchanged.
- CLI `crates/sop-ingestion/src/main.rs`:
  - Add optional `--ocr-detection-model <PATH>` and `--ocr-recognition-model <PATH>`.
  - Fail closed (exit non-zero with clear stderr message) if only one of the two OCR model flags is provided.
  - Use a clean `enum CliCaptioner` wrapper dispatching `VisionCaptioner` (including `reset_circuit_breaker`) across VLM/Noop × OCR on/off without duplicating `SopIngestionPipeline::new`.

### 5.3 Acceptance Criteria (AC-4)
- `OcrFallbackCaptioner` skips OCR when VLM returns `CaptionStatus::Ok` and delegates `reset_circuit_breaker()` to inner `V`.
- `OcrFallbackCaptioner` invokes OCR when VLM returns `CaptionStatus::Noop` or `CaptionStatus::Failed`, scrubs secrets (`password=...`), prefixes `[LOCAL_OCR] `, and returns `CaptionStatus::Ok`.
- OCR failure, blank text, or oversized image falls back gracefully to the inner VLM result without failing ingestion or allocating oversized buffers.
- `OcrsLocalEngine::from_config` rejects missing files, symlinks, and oversized/zero-byte model files cleanly with typed `SopIngestionError`; `OcrConfig::validate()` enforces `max_model_bytes` and `max_ocr_chars` bounds.
- `cargo tree -i openssl-sys` remains empty (`0 openssl-sys`).

---

## 6. Security, Observability & `CONSTRAINTS.md` Compliance Matrix
- **Zero Direct DB / Zero Prod Execution (`ADR-002`):** Zero Oracle/SSH crates; `cargo test zero_db_policy` passes across all workspace crates.
- **Zero OpenSSL:** `cargo tree -i openssl-sys` remains empty even with `moka 0.12`, `ocrs 0.14`, and `rten 0.28`.
- **Strict Rust Safety:** `0 unsafe`, `0 #[allow]`, `0 #[ignore]`, `0 .unwrap()/.expect()` in `crates/*/src/`, `0 std::env::set_var` in parallel tests.
- **Coverage & Secrets Gates:** `cargo llvm-cov --workspace --fail-under-lines 80` PASS, `web/` 6/6 gates PASS (with 40 synced error codes in `wire.ts` + `wire-literals.test.ts`), `gitleaks` 0 leaks, `CONSTRAINTS.md` 0 diff.
