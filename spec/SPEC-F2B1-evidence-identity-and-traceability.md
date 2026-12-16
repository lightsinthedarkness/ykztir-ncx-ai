# SPEC — Phase 2B.1: Evidence Identity & Traceability (`SPEC-F2B1-evidence-identity-and-traceability.md`)

- **Feature ID:** `F2B1-evidence-identity-and-traceability`
- **Fase:** Phase 2B.1 (Sub-fase pertama dari pecahan Phase 2B: `2B.1` → `2B.2` → `2B.3`)
- **Baseline Commit:** `e92a307`
- **Status:** `in_progress` (Phase 2 remediation applied; awaiting independent Codex re-review & Phase 2F live ablation run)
- **Kepatuhan:** `AGENTS.md`, `CONSTRAINTS.md`, `ADR-002` (Zero Direct DB / Advisory-Only), `ADR-003` (100% Pure Rust Backend, Offline-First), **0 dependency baru**, **0 destructive DB migration**.

---

## 1. Tujuan & Masalah yang Diselesaikan

Audit Phase 2A (`P1-04`, `A1`, `CR-P2-01`, `CR-P2-03`) membuktikan bahwa sistem saat ini tidak memiliki kontrak identitas bukti yang konsisten lintas tahap:
1. `chunk_id` hilang saat `PromptChunk` dikonversi menjadi `Citation` / `CitationHit` (`sessions.rs:1539-1547`, `sse.rs:43-51`), sehingga tidak dapat dilacak chunk mana yang benar-benar masuk prompt vs yang hanya lolos retrieval.
2. Tidak ada pembedaan antara `content_sha256` (isi chunk asli ter-scrub) dengan `visible_evidence_sha256` (isi teks yang benar-benar terlihat oleh generator, verifier, atau judge setelah framing/truncation).
3. Tidak ada perekaman `source_span` maupun `visible_span` dengan satuan offset yang terdokumentasi.
4. Tidak ada struktur terstandar untuk mencatat alasan eksklusi (`exclusion_reason`) ketika suatu chunk dibuang karena budget, duplikasi, atau status aset `PendingReview`.

**Phase 2B.1** menetapkan dan mengimplementasikan **model data, invarians identitas, dan pelacakan 6-tahap (`TurnEvidenceTrail`)** secara backward-compatible, **tanpa** mengubah algoritma pemilihan budget `4.500` (Phase 2B.2) maupun aturan parsing/chunking (Phase 2B.3).

---

## 2. Kontrak 6 Tahap Bukti (`EvidenceStage`)

Setiap turn retrieval wajib dapat merekam dan membedakan 6 koleksi/tahap bukti secara eksplisit:

| Tahap (`EvidenceStage`) | Sumber Aktual | Makna Semantik |
| :--- | :--- | :--- |
| **`retrieved_chunks`** | `HybridRetriever::search` (`sop-memory-rag`) | Seluruh kandidat chunk yang lolos admission gate & `top_k` (sebelum seleksi prompt). |
| **`selected_chunks`** | `RetrievalService::for_turn` (`triage-engine/src/retrieval.rs`) | Chunk yang terpilih pasca penyaringan aset `approved`, role ACL, dan version collapse. |
| **`prompt_included_chunks`** | `AgentLoop::frame_turn_input` (`triage-engine/src/agent/agent_loop.rs`) | Chunk yang **benar-benar masuk ke prompt LLM generator** beserta `visible_span` & `visible_evidence_sha256` pasca pembatasan karakter. |
| **`verifier_evidence`** | `LlmGroundingVerifier::render_evidence_blocks` (`triage-engine/src/agent/verifier.rs`) | Potongan bukti yang **benar-benar terlihat oleh verifier** beserta `visible_span` & `visible_evidence_sha256` (memungkinkan deteksi asimetri `visible_evidence_sha256` generator vs verifier secara objektif). |
| **`final_citations`** | `sessions.rs` (`CitationsEvent` & `triage_messages.citations`) | Sitasi yang dikirim ke user via SSE & disimpan di PostgreSQL, kini membawa `chunk_id` (opsional demi backward compatibility). |
| **`judge_evidence`** | `evals/providers/judge_provider.mjs` & `hermes-eval/src/source/postgres.rs` | Bukti yang benar-benar diterima oleh evaluator (F5 Judge / Hermes LocalJudge) beserta `visible_evidence_sha256` & `truncated`. |

---

## 3. Skema Identitas Bukti Kanonis (`crates/sop-core/src/evidence.rs`)

### 3.1 Satuan Offset Unicode (`UnicodeScalarSpan`)
- **Definisi Eksplisit:** Offset menggunakan **0-based half-open Unicode scalar value (`char`) indices `[start_char, end_char)`**, setara dengan `str::chars().enumerate()` di Rust (BUKAN UTF-8 byte offset, BUKAN UTF-16 code unit).
- **Invarians Wajib:**
  - `start_char <= end_char`
  - `end_char <= total_chars` (di mana `total_chars = text.chars().count()`)
  - Panjang teks terlihat dalam scalar value = `end_char - start_char`.
  - **Konversi Lintas Runtime:** Konsumen JavaScript (UTF-16) wajib mengiris menggunakan `Array.from(str).slice(start_char, end_char).join("")` (bukan `str.slice()`), dan Python 3 menggunakan indexing `str[start_char:end_char]` (sudah Unicode scalar value).

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
pub struct UnicodeScalarSpan {
    pub start_char: usize,
    pub end_char: usize,
    pub total_chars: usize,
}
```

### 3.2 Identitas Bukti & Pemisahan Hash (`EvidenceRecord`)

> **Aturan Verifikasi Isi (Anti Length-Only Assumption):** Dua potongan bukti pada tahap berbeda (mis. `prompt_included_chunks` vs `verifier_evidence`) **DILARANG** dianggap identik hanya karena `visible_span` / panjang karakternya sama. Kesetaraan isi **WAJIB** diverifikasi melalui `visible_evidence_sha256` (SHA-256 hex lowercase 64-char atas teks terlihat aktual pasca scrubbing & framing/truncation).

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum EvidenceStage {
    RetrievedChunks,
    SelectedChunks,
    PromptIncludedChunks,
    VerifierEvidence,
    FinalCitations,
    JudgeEvidence,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum EvidenceTruncationReason {
    RetrievalCap,
    GeneratorChunkCap,
    GeneratorTotalBudget,
    VerifierChunkCap,
    VerifierTotalBudget,
    JudgePerDocCap,
    JudgeTotalBudget,
    HermesExcerptCap,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum EvidenceExclusionReason {
    BudgetExceeded,
    ChunkCapLimit,
    DuplicateChunk,
    SupersededVersion,
    UnapprovedAssetPlaceholder,
    ZeroVisibleText,
    CitationFiltered,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct EvidenceRecord {
    pub stage: EvidenceStage,
    pub doc_id: String,
    pub doc_version: NonZeroU32,
    pub chunk_id: String,
    /// SHA-256 hex (64 chars) dari isi chunk asli pasca secret scrubbing (UTUH, sebelum truncation tahap).
    pub content_sha256: String,
    pub source_filename: String,
    pub section_heading: String,
    /// Rentang offset Unicode scalar pada dokumen sumber asli (None jika belum tersedia dari payload Qdrant lama).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_span: Option<UnicodeScalarSpan>,
    /// Rentang offset Unicode scalar pada chunk yang benar-benar terlihat di tahap ini.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub visible_span: Option<UnicodeScalarSpan>,
    /// SHA-256 hex (64 chars) dari teks yang BENAR-BENAR terlihat di tahap ini (terpisah dari content_sha256!).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub visible_evidence_sha256: Option<String>,
    pub truncated: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub truncation_reason: Option<EvidenceTruncationReason>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exclusion_reason: Option<EvidenceExclusionReason>,
}
```

### 3.3 `TurnEvidenceTrail` & Helper Verifikasi
- `TurnEvidenceTrail` menyimpan 6 vektor terpisah (`retrieved_chunks`, `selected_chunks`, `prompt_included_chunks`, `verifier_evidence`, `final_citations`, `judge_evidence`) plus helper deterministik:
  - `has_generator_verifier_parity(&self) -> bool`: memeriksa untuk setiap `chunk_id` pada `prompt_included_chunks` bahwa `verifier_evidence` memiliki `chunk_id` sama **DAN** `visible_evidence_sha256` identik (bukan sekadar panjang sama!).
  - `prompt_citation_discrepancies(&self) -> Vec<String>`: mendeteksi `chunk_id` yang ada di `final_citations` tetapi tidak ada di `prompt_included_chunks` (atau sebaliknya).
  - `redacted_summary(&self) -> EvidenceTrailSummary`: menghasilkan ringkasan numerik & hash-only untuk logging/OTel tanpa 1 karakter pun teks SOP mentah.

---

## 4. Matriks Backward Compatibility (7 Lapisan)

| Lapisan | Kontrak Existing | Perubahan Phase 2B.1 | Jaminan Backward Compatibility |
| :--- | :--- | :--- | :--- |
| **1. Qdrant Payload (`ChunkPayload`)** | 23 field wajib tanpa `source_span` | Tambah `#[serde(default, skip_serializing_if = "Option::is_none")] pub source_span: Option<UnicodeScalarSpan>` pada `SopChunk` & `ChunkPayload` | Point existing di Qdrant tanpa `source_span` ter-deserialize sebagai `None`; **0 re-index wajib**. |
| **2. PostgreSQL JSONB (`triage_messages.citations`)** | `{ "status", "hits": [...], "gap" }` | Tambah field opsional `chunk_id` pada `CitationHit` dan opsional `"evidence_trail"` (metadata + hash only, **0 raw text**) pada JSONB payload | **0 SQL migration**; query existing tetap membaca `status`, `hits`, `gap`. |
| **3. SSE Wire (`CitationHit` di `sse.rs:43`)** | `#[serde(deny_unknown_fields)]` dengan 7 field wajib | Tambah `#[serde(default, skip_serializing_if = "Option::is_none")] pub chunk_id: Option<String>` (dan `visible_evidence_sha256: Option<String>`, `truncated: Option<bool>`) | JSON lama (7 field tanpa `chunk_id`) tetap valid saat deserialize; event `citations` tetap memiliki `status` & `hits`. |
| **4. React Frontend (`web/src/lib/api/`)** | Membaca `doc_id`, `source_filename`, `doc_version`, `section_heading`, `content_sha256`, `asset_ids` | Tambah properti opsional `chunk_id?: string` pada tipe TypeScript jika disentuh; zero breaking UI change | Konsumen lama mengabaikan field opsional baru; seluruh 328 Vitest tetap PASS. |
| **5. Hermes Evaluator (`postgres.rs`)** | Ekstrak `hits` dari objek `{status, hits, gap}` maupun legacy array | Tetap kompatibel 100% dengan baris historis tanpa `chunk_id`; opsional baca `chunk_id` jika tersedia | Seluruh tes Phase 1B (`595/595`) tetap PASS. |
| **6. Promptfoo (`evals/`)** | `isValidCitationHit`, `measureCase`, `check_thresholds`, `judge_provider.mjs` | **Tidak mengubah threshold F5 maupun kontrak Release Gate.** `isValidCitationHit` menerima field opsional `chunk_id`. | Seluruh `312/312` eval tests tetap PASS. |
| **7. Python UAT (`uat-live-eval.py`)** | Membaca `hits` via `.get(...)` | Tidak ada perubahan breaking pada schema SSE; `uat-live-eval.py` tetap kompatibel. | Zero breaking change pada skrip UAT. |

---

## 5. Aturan Keamanan & Privasi (`CONSTRAINTS.md` §1)

1. **Zero Raw Evidence in Logs/Telemetry:** `EvidenceRecord`, `TurnEvidenceTrail`, dan `tracing::info!/debug!` **TIDAK BOLEH** memuat teks isi chunk (`content`), potongan SOP, log paste mentah, atau secret. Hanya metadata ter-scrub yang masuk allowlist (`doc_id`, `doc_version`, `chunk_id`, `source_filename`, `section_heading`, `content_sha256`, `visible_evidence_sha256`, `UnicodeScalarSpan`, `truncated`, `truncation_reason`, dan `exclusion_reason`) yang dicatat.
2. **Scrub Before Hash:** `content_sha256` dan `visible_evidence_sha256` selalu dihitung **sesudah** `sop_core::scrub_secrets()`.
3. **Zero Direct DB / Zero Prod Execution (`ADR-002`):** Tidak menambah crate DB/SSH atau memanggil subprocess eksternal.

---

## 6. Kriteria Penerimaan (Acceptance Criteria)

1. `UnicodeScalarSpan` menegakkan invariant `start_char <= end_char <= total_chars` dengan uji multibyte UTF-8 (emoji, em-dash `—`, karakter non-ASCII).
2. `content_sha256` dan `visible_evidence_sha256` terpisah secara eksplisit: jika teks dipotong (`truncated = true`), `visible_evidence_sha256 != content_sha256`; jika dua teks memiliki panjang sama tetapi isi berbeda (`"keytool -list"` vs `"keytool -dele"`), `has_generator_verifier_parity()` wajib mengembalikan **`false`**.
3. Seluruh 6 tahap (`retrieved_chunks`, `selected_chunks`, `prompt_included_chunks`, `verifier_evidence`, `final_citations`, `judge_evidence`) terekam pada `TurnEvidenceTrail` untuk setiap turn grounded tanpa menyimpan raw SOP text di log/telemetry.
4. Backward compatibility terverifikasi via unit/integration tests pada Qdrant `ChunkPayload` lama, PostgreSQL JSONB lama, `CitationHit` 7-field lama, Hermes `PostgresTraceSource`, dan `evals/` `312/312` tests.
5. Seluruh 5 Rust gates pada `lightvela-vm` (`fmt`, `clippy -D warnings`, `cargo test --workspace` dengan `TRIAGE_TEST_DATABASE_URL`, `zero_db_policy`, `llvm-cov >= 80%`) + `evals` (`312/312`) + `100x` (`2/2`) + `gitleaks` (`0` leaks) PASS.
