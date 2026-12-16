# Implementation Plan — Phase 2B.1: Evidence Identity & Traceability (`plan-F2B1-evidence-identity-and-traceability.md`)

- **Spec Acuan:** [spec/SPEC-F2B1-evidence-identity-and-traceability.md](../spec/SPEC-F2B1-evidence-identity-and-traceability.md)
- **Feature ID:** `F2B1-evidence-identity-and-traceability`
- **Status:** **CONDITIONAL APPROVAL for Phase 2B–2E (Owner Decision; Round 10 N6 Close-Out, No Cycle 4 — Coordinator-Verified Gates: `fmt` 0, `clippy -D warnings` 0, `cargo test` 646/646, Live PG `triage_gate` 646/646, `zero_db_policy` 3/3, `llvm-cov` 81.37% lines [region 79.11, fn 72.07], `gitleaks` 0, `100x` 2/2, evals 13/13 & 10/10, web Vitest 18/18 / `tsc` 0 / Linux `pnpm build` 0 [4.48s]; Deferred Backlog in Phase 2F/3)**

---

## 1. File Produksi yang Direncanakan Berubah (Scope Ketat Phase 2B.1)

| # | File | Perubahan Terencana | Risiko |
| :-: | :--- | :--- | :---: |
| 1 | `crates/sop-core/src/evidence.rs` *(baru)* & `crates/sop-core/src/lib.rs` | Definisikan `UnicodeScalarSpan`, `EvidenceStage`, `EvidenceTruncationReason`, `EvidenceExclusionReason`, `EvidenceRecord`, `TurnEvidenceTrail`, `EvidenceTrailSummary`, plus helper `visible_slice_and_hash()` (scrub-then-slice-then-sha256) & `has_generator_verifier_parity()`. | Rendah (additive) |
| 2 | `crates/sop-core/src/models.rs` | Tambah `#[serde(default, skip_serializing_if = "Option::is_none")] pub source_span: Option<UnicodeScalarSpan>` pada `SopChunk`. | Rendah (backward-compatible) |
| 3 | `crates/sop-memory-rag/src/transport.rs` & `crates/sop-memory-rag/src/store.rs` | Propagasikan `source_span: Option<UnicodeScalarSpan>` pada `ChunkPayload` (`serde(default, skip_serializing_if = "Option::is_none")`) dan `RetrievedChunk`. | Rendah (0 re-index wajib) |
| 4 | `crates/triage-engine/src/state/machine.rs` & `crates/triage-engine/src/api/sse.rs` | Tambah `#[serde(default, skip_serializing_if = "Option::is_none")] pub chunk_id: Option<String>` (serta `visible_evidence_sha256: Option<String>`, `truncated: Option<bool>`) pada `Citation` & `CitationHit`. | Sedang (wire JSON; wajib tes backward-compat 7-field) |
| 5 | `crates/triage-engine/src/retrieval.rs` | Isi `chunk_id` saat membangun `Citation` dari `RetrievedChunk`; rekam tahap `retrieved_chunks` dan `selected_chunks` (termasuk `exclusion_reason` bila ada) ke `TurnEvidenceTrail`. | Sedang |
| 6 | `crates/triage-engine/src/agent/agent_loop.rs` & `crates/triage-engine/src/agent/verifier.rs` | Rekam `prompt_included_chunks` (dengan `visible_span`, `visible_evidence_sha256`, `truncated`, `truncation_reason`, `exclusion_reason` untuk chunk yang melampaui budget `4.500`) dan `verifier_evidence` (dengan `visible_span` & `visible_evidence_sha256` aktual). *(Perbaikan asimetri budget sendiri dilakukan di Phase 2B.2 agar 2B.1 tetap terisolasi pada pelacakan & identitas.)* | Sedang |
| 7 | `crates/triage-engine/src/api/handlers/sessions.rs` | Rekam tahap `final_citations` pada `TurnEvidenceTrail`, simpan ringkasan metadata/hash-only (`evidence_trail`, 0 raw text) secara opsional pada JSONB `triage_messages.citations`, dan emit `tracing::info!` dengan `redacted_summary()` (zero raw SOP text). | Sedang |
| 8 | `crates/hermes-eval/src/source/postgres.rs` | Pastikan query JSONB `triage_messages.citations` membaca `chunk_id` secara opsional (tetap aman untuk baris lama tanpa `chunk_id`) & rekam `judge_evidence` metadata. | Rendah |
| 9 | `web/src/lib/api/types.ts` *(opsional)* & `evals/scripts/run_eval.mjs` *(verifikasi)* | Pastikan tipe `CitationHit` opsional menerima `chunk_id?: string` tanpa mengubah kontrak F5/UI; verifikasi `312/312` evals & `328/328` Vitest. | Rendah |

---

## 2. Urutan Implementasi TDD (Incremental Slices)

1. **Slice 1 (`sop-core`):** Tulis RED unit tests untuk `UnicodeScalarSpan` (ASCII + multibyte UTF-8 `—`/emoji, invalid bounds), `visible_slice_and_hash()` (verifikasi same-length different-content produces different `visible_evidence_sha256`), `has_generator_verifier_parity()`, `prompt_citation_discrepancies()`, dan `redacted_summary()` (memastikan 0 raw content masuk output). Implementasikan GREEN di `crates/sop-core/src/evidence.rs`.
2. **Slice 2 (`sop-memory-rag`):** Tulis RED deserialization backward-compat test untuk `ChunkPayload` Qdrant lama (tanpa `source_span`) & baru (dengan `source_span`). Implementasikan GREEN di `transport.rs`/`store.rs`.
3. **Slice 3 (`triage-engine` wire & retrieval):** Tulis RED tests untuk `CitationHit` backward-compat (JSON 7-field lama vs JSON dengan `chunk_id`), `TurnRetrieval` merekam `retrieved_chunks` & `selected_chunks`, `AgentLoop` merekam `prompt_included_chunks` (termasuk `BudgetExceeded` exclusion), dan `LlmGroundingVerifier` merekam `verifier_evidence` (membuktikan deteksi asimetri `visible_evidence_sha256` pada chunk `1.528` char). Implementasikan GREEN.
4. **Slice 4 (`sessions.rs` & `hermes-eval`):** Tulis RED integration tests (isolated PG) bahwa `triage_messages.citations` menyimpan `chunk_id` + metadata `evidence_trail` tanpa raw SOP text, `PostgresTraceSource` membaca baik baris lama maupun baru, dan log/telemetry tidak membocorkan raw SOP text. Implementasikan GREEN.
5. **Slice 5 (Verification & Fresh-Context Review):** Jalankan seluruh 5 Rust gates di `lightvela-vm` (dengan `TRIAGE_TEST_DATABASE_URL` aktif), `evals` (`312/312`), `web/` Vitest (`328/328`), `100x` (`2/2`), `gitleaks` (`0` leaks), dan fresh-context `code-reviewer`.

---

## 3. Strategi Rollback & Risiko Kompatibilitas

- **Risiko #1 — `#[serde(deny_unknown_fields)]` pada `CitationHit` (`sse.rs:42`):** Jika ada tes atau konsumen Rust yang meng-deserialize `CitationHit` tanpa `chunk_id`, wajib menggunakan `#[serde(default, skip_serializing_if = "Option::is_none")]` agar payload 7-field lama tetap valid 100%.
- **Risiko #2 — Ukuran JSONB `triage_messages.citations`:** `evidence_trail` hanya menyimpan metadata + hash (tanpa raw text chunk), dibatasi jumlah item `<= top_k * 2`, sehingga tambahan ukuran per turn `< 2 KiB`.
- **Risiko #3 — Kebocoran Data Sensitif ke Telemetry:** Dicegah dengan unit test khusus yang menyuntikkan marker rahasia ke `chunk.content` dan menegaskan `serde_json::to_string(&trail)` serta `format!("{:?}", trail.redacted_summary())` mengandung `0` kemunculan marker tersebut.
- **Rollback Strategy:** 100% additive dengan `Option` + `serde(default)` dan **0 SQL migration**; seluruh Phase 2B.1 dapat di-revert bersih dalam 1 git revert tanpa re-index Qdrant maupun rollback skema PostgreSQL.
