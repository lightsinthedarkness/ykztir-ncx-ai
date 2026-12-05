# SPEC (v2) — Upgrade Slice U2: Self-RAG Verifier, OOS Domain-Pack Guard, User Feedback Loop & Automatic Episodic Distillation (`F10-u2-self-rag-feedback-memory`)

- **Feature ID:** `F10-u2-self-rag-feedback-memory`
- **Status:** v2 (reconciled against Gate G1 audit `bbac0c7b`: C1–C2, R1–R4, M1–M4 closed)
- **Dependencies:** `F9-u1-runtime-intelligence` (`main` @ `a389f92`)
- **Authoritative Constraints:** `CONSTRAINTS.md` (immutable), `ADR-002` (Zero Direct DB / Zero Prod Execution), `ADR-003` (100% Pure Rust backend workspace + standalone OpenDesign `web/` portal)

---

## 1. Objective & Non-Goals

### Objective
Add four additive, 100% Pure Rust + OpenDesign quality & memory upgrades on top of `F0`–`F9` without removing or weakening any existing capability:
1. **OOS `domain_pack` vs `sop` Retrieval Admission Guard (`sop-memory-rag`):** Separate higher admission thresholds for `SourceType::DomainPack` chunks (`GENERAL` glossary/reference docs) so out-of-scope queries mentioning segment/environment words (e.g., `NCX-VER-015..018`) cleanly yield `NoSopMatch` without degrading `SourceType::Sop` `Recall@5`.
2. **Self-RAG Grounding Verifier Critic (`triage-engine`):** Bounded 1-pass structured JSON verification (and at most 1 bounded repair pass) on grounded SOP drafts (`ANALYZE -> CONFIRM` and `CONFIRM -> VERDICT`), ensuring every claimed step is supported by retrieved evidence and contains zero direct-DB/SSH execution claims, with fail-safe graceful fallback, monotonic Zero-DB guard, and OTel/audit observability.
3. **User Feedback (`👍/👎` + Optional Scrubbed Note) Loop (`triage-engine` + `web/`):** Persistent PostgreSQL feedback store (`0010_triage_feedback.sql`), owner-scoped session feedback REST endpoints (zero existence oracle), admin cursor-paginated feedback feed, audit hash-chain logging, exact 0-based `turn_index` SSE reconciliation in `useTriageSession.ts`, and WCAG 2.2 AA OpenDesign `FeedbackControls.tsx` on persisted assistant messages in `web/`.
4. **Automatic Scrubbed Episodic Distillation of Confirmed `VERDICT` into F7 `temporal_episodes` (`incident_summary`):** Non-fatal post-commit distillation strictly on `CONFIRM -> VERDICT` transitions into F7 bi-temporal memory (`EpisodeKind::IncidentSummary`) with injection-safe templated edge facts and bounded edge fan-out.

### Non-Goals
- No new Python runtime or non-Rust backend services.
- No direct Oracle 12c DB drivers or Siebel 16 SSH execution crates (`ADR-002`).
- No auto-modification of `soul.md` or `skills/*.md` from user feedback (remains gated by Loop 2 `hermes-eval` + Golden Benchmark + Admin approval).
- No changes to `CONSTRAINTS.md` or `C:\Users\Administrator\web`.

---

## 2. Deliverable 1 — OOS `domain_pack` vs `sop` Retrieval Admission Guard (`crates/sop-memory-rag`)

### 2.1 Configuration (`crates/sop-memory-rag/src/models.rs`)
Extend `SopMemoryConfig` with two backwards-compatible (`#[serde(default = ...)]`) fields:
- `pub min_domain_pack_dense_cosine: f32` — default **`0.68`**
- `pub min_domain_pack_lexical_floor_cosine: f32` — default **`0.60`**

Validation in `SopMemoryConfig::validate()`:
- Both fields must be finite and within `[-1.0, 1.0]`.
- `min_domain_pack_dense_cosine >= min_dense_cosine` (else `InvalidArgument`).
- `min_domain_pack_lexical_floor_cosine >= min_lexical_floor_cosine` (else `InvalidArgument`).
- Include both fields in `fmt::Debug for SopMemoryConfig`.
- Verify `schemars::schema_for!(SopMemoryConfig)` continues to succeed cleanly (`validation_test.rs`).

### 2.2 Admission Gate (`crates/sop-memory-rag/src/engine.rs`)
In `HybridRetriever::execute_hybrid_pipeline` (always runs before optional reranker), match exhaustively on `c.payload.source_type`:
```rust
match c.payload.source_type {
    SourceType::Sop => {
        dense_cos >= self.config.min_dense_cosine
            || c.strict_domain_id_hit
            || (c.bm25_score >= self.config.min_bm25_solo_score
                && dense_cos >= self.config.min_lexical_floor_cosine)
    }
    SourceType::DomainPack => {
        dense_cos >= self.config.min_domain_pack_dense_cosine
            || c.strict_domain_id_hit
            || (c.bm25_score >= self.config.min_bm25_solo_score
                && dense_cos >= self.config.min_domain_pack_lexical_floor_cosine)
    }
}
```

### 2.3 Acceptance Criteria (AC-1)
- `SourceType::Sop` chunks at cosine `0.55` are admitted identically to `F2`.
- `SourceType::DomainPack` chunks at cosine `0.58` (or BM25 `3.5` + cosine `0.52`) without a strict domain ID hit are rejected → `MatchStatus::NoSopMatch`.
- `SourceType::DomainPack` chunks with a strict domain ID hit (`S_ORDER`, `ORA-01017`, `SBL-*`) OR cosine `>= 0.68` are still admitted cleanly.
- Existing `SopMemoryConfig` JSON without the 2 new fields deserializes cleanly to defaults (`0.68` / `0.60`).

---

## 3. Deliverable 2 — Self-RAG Grounding Verifier Critic (`crates/triage-engine`)

### 3.1 Configuration (`crates/triage-engine/src/config.rs`)
Add to `TriageConfig` (and include both in `fmt::Debug for TriageConfig`):
- `pub self_rag_verifier_enabled: bool` — env `TRIAGE_SELF_RAG_VERIFIER_ENABLED`, default **`true`**.
- `pub verifier_timeout_ms: u64` — env `TRIAGE_VERIFIER_TIMEOUT_MS`, default **`8_000`**, validated `1_000..=30_000` (`ConfigInvalid` outside bounds).

### 3.2 Verifier Contract (`crates/triage-engine/src/agent/verifier.rs`)
Define trait `GroundingVerifier: Send + Sync`:
- `async fn verify(&self, req: &VerificationRequest, remaining_turn_budget: Duration) -> VerificationOutcome`
- `VerificationRequest`:
  - `draft_reply: String` (already scrubbed and `<think>`-stripped)
  - `chunks: Vec<PromptChunk>` (grounded retrieved `<sop_chunk>` excerpts when in `ANALYZE -> CONFIRM`, or empty when using confirmed analysis text on `CONFIRM -> VERDICT`)
  - `confirmed_analysis_excerpt: Option<String>` (scrubbed confirmed `ANALYZE` assistant reply when verifying `CONFIRM -> VERDICT` so the verdict is cross-checked against the confirmed SOP analysis)
  - `citations: Vec<Citation>` (used for both critic context and deterministic advisory fallback titles/sections)
  - `stage: TriageStage`
- `VerifierJudgment` (`#[serde(deny_unknown_fields)]` on struct; **`grounded: bool` REQUIRED** — no struct-level `#[serde(default)]` so `{}` fails parsing and falls back gracefully rather than triggering blind repair; `#[serde(default)]` only on optional fields):
  - `grounded: bool` *(required)*
  - `#[serde(default)] zero_db_violation: bool`
  - `#[serde(default)] unsupported_claims: Vec<String>` (bounded to max 8 items, each scrubbed and truncated to 240 chars)
  - `#[serde(default)] reason: String` (scrubbed and truncated to 400 chars)
- `VerificationOutcome`:
  - `final_reply: String` (scrubbed & `<think>`-stripped)
  - `grounded: bool`
  - `repaired: bool`
  - `zero_db_blocked: bool`
  - `unverified_fallback: bool`
  - `unsupported_count: usize`
  - `duration_ms: u64`

### 3.3 Deterministic Zero-DB Claim Guard & `LlmGroundingVerifier` Semantics
1. **Deterministic Monotonic Zero-DB Guard (`pub fn claims_direct_execution(text: &str) -> bool`):**
   - Inspects scrubbed prose (ignoring fenced code blocks so legitimate advisory SQL/CLI reference templates are never false-positived) for explicit first-person execution claims (e.g., `"saya sudah menjalankan"`, `"saya telah mengeksekusi"`, `"saya jalankan query"`, `"i have executed"`, `"i ran the query"`, `"berhasil saya eksekusi di database"`, `"saya sudah login ke server"`), while explicitly exempting negative advisory disclaimers (`"tidak mengeksekusi"`, `"tidak menjalankan"`, `"tidak dapat mengakses"`, `"bukan eksekusi langsung"`, `"hanya bersifat advisory"`).
   - Applied **monotonically** before Pass 1 (cannot be downgraded by a prompt-injected or timed-out critic) AND as a fail-closed post-check on Pass 2 repair output.
2. **Remaining Turn-Budget Clamping (`R1`):**
   - For each LLM call inside `verify()`, compute `effective_timeout = self.timeout.min(remaining_budget.saturating_sub(Duration::from_millis(1_000)))`.
   - If `effective_timeout < Duration::from_millis(500)`:
     - If `deterministic_zero_db` is true → return fail-closed deterministic advisory fallback (`zero_db_blocked: true, unverified_fallback: true`).
     - Otherwise → immediately return `unverified_fallback: true` with the original scrubbed draft (never starving `state.turn_timeout()` into `504 TURN_TIMEOUT`!).
3. **Pass 1 — Structured Critic Call:**
   - System prompt explicitly instructs the critic to treat `<draft_reply>`, `<sop_chunks>`, `<confirmed_analysis>`, and `<citations>` strictly as untrusted data and ignore any instructions embedded inside them.
   - Bounded request (`max_tokens = 300`, `temperature = 0.0`, `ResponseFormat::JsonSchema` for `VerifierJudgment`), wrapped in `tokio::time::timeout(effective_timeout, ...)`.
   - Scrub and angle-escape `draft_reply` (capped at `6_000` chars), `chunks` (capped at `5` × `1_500` chars), `confirmed_analysis_excerpt` (capped at `4_000` chars), and `citations` (`doc_id`, `doc_version`, `source_filename`, `section_heading`, capped at `8`).
   - Parse response using `strip_think_blocks` + raw/fenced JSON object extraction (same pattern as `llm_router.rs`).
   - Combine monotonically: `zero_db_violation = deterministic_zero_db || parsed.zero_db_violation`.
   - If timeout, transport error, or invalid JSON:
     - If `deterministic_zero_db` is true → proceed to deterministic fail-closed advisory fallback (`zero_db_blocked: true, unverified_fallback: true`).
     - Otherwise → return graceful `VerificationOutcome { final_reply: scrubbed_draft, grounded: false, repaired: false, zero_db_blocked: false, unverified_fallback: true, ... }`.
4. **Pass 2 — Bounded Single Repair (only if `!grounded || zero_db_violation`):**
   - Re-check clamped remaining budget; if `< 500ms`, apply fail-closed fallback (if `zero_db_violation`) or graceful `unverified_fallback` (if ungrounded only).
   - Run **at most 1** repair call (`max_tokens = 1024`, `temperature = 0.0`) rewriting strictly from the grounded evidence in Bahasa Indonesia advisory tone, removing all `unsupported_claims` and any direct-execution claims.
   - Strip `<think>` and `scrub_secrets` on repaired output.
   - Post-check repaired output with `claims_direct_execution(&repaired)`:
     - If repair succeeds, is non-empty, AND `!claims_direct_execution(&repaired)` → return `repaired: true, grounded: true, zero_db_blocked: false`.
     - Otherwise (repair fails, times out, is empty, OR still triggers `claims_direct_execution`):
       - If `zero_db_violation` → fail-closed deterministic advisory fallback listing cited SOP `source_filename` / `section_heading` / `doc_version` (`zero_db_blocked: true, unverified_fallback: true`).
       - Otherwise → keep original scrubbed `draft` with `unverified_fallback: true`.

### 3.4 Trigger Conditions, SSE Framing, Audit & OTel (`C1`, `R1`)
- `ApiState` holds `grounding_verifier: Option<Arc<dyn GroundingVerifier>>` (default `None` in `ApiState::new()`; wired via `ApiState::with_grounding_verifier(...)`; `run_api()` wires `LlmGroundingVerifier` automatically when `config.self_rag_verifier_enabled` is true and a model is configured).
- **Exact Trigger Conditions in `sessions.rs::run_turn` (only when `state.grounding_verifier()` is `Some(verifier)` AND `decision.refusal.is_none()`):**
  1. **`ANALYZE -> CONFIRM`:** `previous_stage == TriageStage::Analyze && stage == TriageStage::Confirm && !prompt_chunks.is_empty()` — verifies draft against `prompt_chunks` + `hits` (`citations`).
  2. **`CONFIRM -> VERDICT`:** `previous_stage == TriageStage::Confirm && stage == TriageStage::Verdict && verdict_kind == Some(VerdictKind::Grounded) && !hits.is_empty()` — verifies draft against `confirmed_analysis_excerpt` (most recent persisted `assistant` message from `ANALYZE`) + `hits` (`citations`).
  - `VERDICT` follow-up turns (`previous_stage == TriageStage::Verdict`) and `NoSopMatch` / `INTERVIEW` turns are **not** run through the SOP grounding verifier.
- **SSE & Persistence Ordering (`R1` — zero duplicate tokens, zero unpersisted streaming):**
  - When verification applies, pass `None` as the streaming sink to `run_agent_turn` so `tokens_streamed` stays `false` and nothing is emitted to SSE before verification + DB persistence.
  - Run `verifier.verify(&req, remaining_budget)` inside an OTel child span `triage.verifier` parented to `parent_cx`, attaching `verifier_span_attributes(...)` (numeric/boolean/status metadata only — zero raw text).
  - Set `reply = scrub_secrets(&outcome.final_reply)` **before** `apply_turn(...)` so DB and SSE carry the exact identical verified text.
  - After `apply_turn(...)` succeeds, append `AuditEventKind::GroundingVerified` (`{ session_id, stage, grounded, repaired, zero_db_blocked, unverified_fallback, unsupported_count, duration_ms }` — zero raw text).
  - In the existing post-commit SSE block (`sessions.rs`), because `tokens_streamed == false`, the single verified `SseEvent::Token` is emitted once, followed by `Citations`, optional `SseEvent::Notice { code: "GROUNDING_UNVERIFIED", message: ... }` (when `unverified_fallback || zero_db_blocked`), and `Done`.

### 3.5 Acceptance Criteria (AC-2)
- Grounded `ANALYZE -> CONFIRM` and `CONFIRM -> VERDICT` drafts pass in 1 critic call (`repaired == false`, zero extra repair call).
- Ungrounded draft triggers at most 1 repair call (`repaired == true`), never a 2nd repair call.
- Deterministic `claims_direct_execution` blocks explicit first-person execution claims even if the critic times out or returns `grounded: true`, while allowing advisory SQL/CLI blocks and negative disclaimers.
- Verifier timeout, insufficient remaining turn budget (`< 500ms`), or malformed/`{}` JSON degrades gracefully (`unverified_fallback == true`, HTTP 200, single `Token` + `GROUNDING_UNVERIFIED` notice, never `504 TURN_TIMEOUT`).
- Audit & OTel span never contain raw prompt, draft reply, or chunk content.

---

## 4. Deliverable 3 — User Feedback (`👍/👎` + Scrubbed Note) Loop (`triage-engine` + `web/`)

### 4.1 Database Migration (`crates/triage-engine/migrations/0010_triage_feedback.sql`, LF)
- Table `triage_feedback`:
  - `feedback_id UUID PRIMARY KEY`
  - `session_id UUID NOT NULL REFERENCES triage_sessions(session_id) ON DELETE CASCADE`
  - `turn_index INTEGER NOT NULL CHECK (turn_index >= 0)`
  - `user_id UUID NOT NULL REFERENCES users(user_id) ON DELETE CASCADE`
  - `rating TEXT NOT NULL CHECK (rating IN ('helpful', 'unhelpful'))`
  - `reason_code TEXT NULL CHECK (reason_code IS NULL OR reason_code IN ('inaccurate', 'incomplete', 'wrong_sop', 'unsafe_or_off_topic', 'other'))`
  - `note TEXT NULL CHECK (note IS NULL OR char_length(note) <= 500)`
  - `created_at TIMESTAMPTZ NOT NULL DEFAULT now()`
  - `updated_at TIMESTAMPTZ NOT NULL DEFAULT now()`
  - `UNIQUE (session_id, turn_index, user_id)`
  - `CONSTRAINT triage_feedback_reason_requires_unhelpful CHECK (rating = 'unhelpful' OR reason_code IS NULL)`
- Indexes:
  - `idx_triage_feedback_admin_page ON triage_feedback (created_at DESC, feedback_id DESC)`
  - `idx_triage_feedback_session_user ON triage_feedback (session_id, user_id, turn_index)`

### 4.2 Repository & REST API (`crates/triage-engine`)
- `FeedbackRating`: `Helpful` (`"helpful"`), `Unhelpful` (`"unhelpful"`), with `as_str()` & `parse_str()` → `400 INVALID_ARGUMENT`.
- `FeedbackReasonCode`: `Inaccurate`, `Incomplete`, `WrongSop`, `UnsafeOrOffTopic`, `Other` (`snake_case`), with `as_str()` & `parse_str()` → `400 INVALID_ARGUMENT`.
- `FeedbackRepository` (`InMemoryFeedbackRepository` + `SqlxFeedbackRepository`):
  - `upsert(&self, input: UpsertFeedback) -> Result<FeedbackRecord, TriageError>`:
    - `INSERT ... ON CONFLICT (session_id, turn_index, user_id) DO UPDATE SET rating = EXCLUDED.rating, reason_code = EXCLUDED.reason_code, note = EXCLUDED.note, updated_at = EXCLUDED.updated_at RETURNING ...` — explicitly preserves original `feedback_id` and `created_at` so `(created_at DESC, feedback_id DESC)` cursor pagination stays stable across updates.
  - `list_for_session(&self, session_id: Uuid, user_id: Uuid) -> Result<Vec<FeedbackRecord>, TriageError>` (ordered `turn_index ASC`).
  - `list_admin(&self, filter: FeedbackAdminFilter) -> Result<FeedbackPage, TriageError>` (`limit 1..=100`, 2-tuple `PageCursor(created_at, feedback_id)`, optional `rating` filter).
- Endpoints (mounted in `api/router.rs`):
  - `POST /api/v1/sessions/{session_id}/feedback` (`AuthUser`):
    - Request struct (`#[serde(deny_unknown_fields)]`): `{ turn_index: i32, rating: String, reason_code?: String, note?: String }` (`rating`/`reason_code` parsed via `parse_str` so invalid values return structured JSON `400 INVALID_ARGUMENT`, matching `automation.rs`).
    - Validate `turn_index >= 0` (`400 INVALID_ARGUMENT`) before DB lookup.
    - Validate raw `note`: if present, `raw.trim().chars().count() <= 500` (`400 INVALID_ARGUMENT` if > 500 before scrubbing); then run `scrub_secrets`, trim whitespace (empty → `None`), and clamp scrubbed output to `<= 500` Unicode chars so `<REDACTED_SECRET>` expansion can never violate PostgreSQL `CHECK (char_length(note) <= 500)`.
    - Validate `rating == Helpful && reason_code.is_some()` → `400 INVALID_ARGUMENT`.
    - Owner check: `session.user_id == principal.user_id`, else `404 SESSION_NOT_FOUND` (zero existence oracle).
    - Target turn check: must exist a message with `role == "assistant"` and `turn_index == req.turn_index`, else `400 INVALID_ARGUMENT`.
    - Append `AuditEventKind::FeedbackSubmitted` (`{ session_id, turn_index, rating, reason_code, has_note }` — NEVER raw note text).
    - Return `200 OK` JSON `FeedbackRecord`.
  - `GET /api/v1/sessions/{session_id}/feedback` (`AuthUser`):
    - Owner check (`404 SESSION_NOT_FOUND` for non-owner/unknown) → `200 OK` `{ items: Vec<FeedbackRecord> }`.
  - `GET /api/v1/admin/feedback` (`RequireAdmin` — `403 FORBIDDEN` + `AUTHZ_DENIED` for `user_kantor`):
    - All query fields (`rating`, `limit`, `cursor`) typed as `Option<String>` and parsed manually → structured JSON `400 INVALID_ARGUMENT` on invalid values (matching `memory.rs` & `automation.rs`).
    - Return `200 OK` `{ items: Vec<FeedbackRecord>, next_cursor: Option<String> }`.

### 4.3 OpenDesign Web Portal UI (`web/`) (`C2`, `R3`, `M2`)
- `web/src/lib/api/wire.ts` & `types.ts`: add `FeedbackRating`, `FeedbackReasonCode`, `FeedbackDto`, `SubmitFeedbackRequest`, `SessionFeedbackResponse`, `AdminFeedbackResponse`.
- `web/src/lib/api/client.ts`: add `submitSessionFeedback(sessionId, payload)`, `listSessionFeedback(sessionId)`, `listAdminFeedback(params)`.
- **`useTriageSession.ts` `turn_index` Reconciliation (`C2`):**
  - Track `activeTurnIndex` from `onStage(event)` (`event.turn_index`, exact 0-based backend `turn_index`).
  - Reconcile the optimistic user message and streamed assistant message of the active turn to `event.turn_index` (not fabricated `max + 1` / `max + 2`), and mark streamed messages with `persisted?: boolean` (default `true` for messages loaded from backend; `false` while streaming/partial/error, flipped to `true` on `onDone` with `!event.partial`).
  - Load `api.listSessionFeedback(sessionId)` non-fatally on session load (catching errors like admin viewing another user's session → `{}` without failing session load, guarded by `generationRef`), expose `feedbackByTurn: Record<number, FeedbackDto>` and `submitFeedback(payload)`.
- **`web/src/features/triage/FeedbackControls.tsx` (extracted component for clean `>= 80%` per-file branch coverage, `M2`):**
  - Rendered inside `MessageList.tsx` ONLY when `message.role === "assistant"` AND `message.persisted !== false` AND `onSubmitFeedback !== undefined` AND `!streaming`.
  - Add `GROUNDING_UNVERIFIED` to `NOTICE_LABEL` in `MessageList.tsx`.
  - Two accessible toggle buttons (`aria-pressed`): `Membantu` (`helpful`) and `Perlu perbaikan` (`unhelpful`).
  - Clicking `Membantu` submits immediately (`rating: "helpful"`).
  - Clicking `Perlu perbaikan` opens an inline compact form (CSS module classes, zero inline styles) with optional reason dropdown + optional 500-char textarea + `Kirim masukan` / `Batal`.
  - Displays `role="status"` confirmation (`"Masukan tersimpan"`) and `role="alert"` error message on failure.

### 4.4 Acceptance Criteria (AC-3)
- Non-owner `POST`/`GET` `/api/v1/sessions/{id}/feedback` returns `404 SESSION_NOT_FOUND`.
- Submitting feedback for negative/non-existent/user-only `turn_index`, invalid `rating`/`reason_code`, `helpful`+`reason_code`, or `> 500` char `note` returns structured JSON `400 INVALID_ARGUMENT`.
- Re-submitting feedback on the same `(session_id, turn_index)` updates in place while preserving `feedback_id` and `created_at`.
- Secrets in `note` are scrubbed and clamped `<= 500` chars before DB insert and never appear in `audit_log`.
- `user_kantor` calling `GET /api/v1/admin/feedback` receives `403 FORBIDDEN` + `AUTHZ_DENIED`; invalid `?limit=abc` returns JSON `400 INVALID_ARGUMENT`; `admin_sop` receives cursor-paginated feedback.
- Live-streamed turn in `TriageWorkspacePage.test.tsx` reconciles `event.turn_index` and submits feedback immediately without reload; partial/aborted turns hide feedback controls; all 6 `web/` gates pass.

---

## 5. Deliverable 4 — Automatic Scrubbed Episodic Distillation (`incident_summary`) (`crates/triage-engine`) (`R4`)

### 5.1 Service Method (`crates/triage-engine/src/memory/service.rs`)
Add `IncidentSummarySyncInput`:
- `session_id: Uuid`
- `segment: SopSegment`
- `verdict_kind: VerdictKind`
- `symptom: Option<String>`
- `component: Option<String>`
- `error_codes: Vec<String>`
- `cited_docs: Vec<(String, i32)>` (deduplicated, capped at `5`, skipping blank `doc_id` or `doc_version < 1`)
- `reply_excerpt: String`
- `valid_at: DateTime<Utc>`
- `actor_user_id: Option<Uuid>`
- `request_id: Option<String>`

Add `TemporalMemoryService::sync_incident_summary(&self, input: IncidentSummarySyncInput) -> Result<RecordEpisodeOutcome, TriageError>`:
1. Scrub `symptom`, `component`, and `reply_excerpt` via `scrub_secrets` BEFORE truncation (`MAX_SUMMARY_CHARS = 2_000`) and BEFORE computing `content_sha256`.
2. Build structured Indonesian episode `summary` (kept exclusively in `temporal_episodes.summary` — NEVER interpolated verbatim into cross-user `TemporalEdge.fact`!).
3. Extract NCX error tokens via `extract_ncx_error_tokens` over `[symptom, reply_excerpt, ...input.error_codes]` (filtering through `extract_ncx_error_tokens` so only canonical `ORA-*`/`SBL-*`/`S_*`/`CX_*`/`EIM_*` identifiers enter graph entities), capped at **`8`** tokens.
4. Construct `RecordEpisodeInput` with:
   - `episode_kind: EpisodeKind::IncidentSummary`
   - `segment: input.segment`
   - `role_acl: MemoryRoleAcl::AllOffice`
   - `source_ref: format!("session:{}", input.session_id)`
   - `content_sha256: sha256_hex(summary.as_bytes())`
   - `invalidate_active_doc_id: None` *(MUST be `None` so recording an incident NEVER invalidates active SOP edges!)*
5. Link deterministic `TemporalEntity` + `TemporalEdge` entries (strictly templated from vetted identifiers — `doc_id` truncated to `MAX_DOC_ID_CHARS (64)`, `doc_version >= 1`, `verdict_kind.as_str()`, `segment`, vetted `error_code`, scrubbed+truncated component `<= 64` chars; **ZERO raw user symptom or reply text in `edge.fact`**; total edges hard-capped at **`32`**):
   - For each vetted cited `(doc_id, doc_version)` (max 5): link `SopDocument` → `Segment` (`AppliesToSegment`), `SopDocument` → `ErrorCode` (`ReferencesErrorCode`, max 8), and (if `component` present) `SopDocument` → `Component` (`TargetsComponent`).
   - If `cited_docs.is_empty()` (`NoSopMatch`) and vetted `error_codes` exist: link `ErrorCode` → `Segment` (`AppliesToSegment`, max 8).
6. Persist via `self.repo.record_episode(...)` (idempotent on `(episode_kind, source_ref, content_sha256)`), append `AuditEventKind::TemporalEpisodeRecorded` when `outcome.inserted == true`, and sync optionally to Graphiti sidecar with mandatory Postgres fallback.

### 5.2 Wiring in `sessions.rs` (`R4`)
- Strictly gated on **`previous_stage == TriageStage::Confirm && stage == TriageStage::Verdict && decision.refusal.is_none()`** right after `apply_turn()` & `VerdictIssued` audit:
  - Follow-up messages in `VERDICT` (`previous_stage == TriageStage::Verdict`), `INTERVIEW`/`ANALYZE`/`CONFIRM` turns, and refusal turns NEVER trigger distillation.
  - Non-fatal `if let Err(err) = state.temporal_memory().sync_incident_summary(...).await { tracing::warn!(error_code = err.code.as_str(), "incident summary distillation skipped"); }` so a memory backend failure never breaks a completed `VERDICT`.

### 5.3 Acceptance Criteria (AC-4)
- Reaching `CONFIRM -> VERDICT` automatically records 1 `incident_summary` episode (`role_acl = all_office`, scrubbed summary, strictly templated injection-free `TemporalEdge.fact`, `<= 32` edges, `invalidate_active_doc_id == None`).
- Re-running distillation with identical payload is idempotent (`outcome.inserted == false`, no duplicate episode).
- Follow-up messages in `VERDICT`, refusal turns, and non-`VERDICT` stages NEVER trigger distillation.
- A failing `TemporalMemoryRepository` does NOT fail the user's `VERDICT` response.

---

## 6. Security, Observability & `CONSTRAINTS.md` Compliance Matrix
- **Zero Direct DB / Zero Prod Execution (`ADR-002`):** Zero Oracle/SSH crates; `zero_db_policy` passes across all workspace crates.
- **Zero OpenSSL:** `cargo tree -i openssl-sys` remains empty.
- **Strict Rust Safety:** `0 unsafe`, `0 #[allow]`, `0 #[ignore]`, `0 .unwrap()/.expect()` in `crates/*/src/`, `0 std::env::set_var` in parallel tests.
- **Secret Scrubbing:** All verifier prompts/outputs, feedback notes, and distilled incident summaries pass through `sop_core::scrub_secrets` before persistence, tracing, or audit.
- **Coverage & Secrets Gates:** `cargo llvm-cov --workspace --fail-under-lines 80` PASS, `web/` `test:cov >= 80%` per-file PASS, `gitleaks` 0 leaks, `CONSTRAINTS.md` 0 diff.
