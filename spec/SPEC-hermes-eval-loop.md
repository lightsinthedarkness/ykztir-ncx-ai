# SPEC: Phase 2b — Loop 2 Continuous Auto-Evaluation & Skill Evolution (`F6-hermes-eval-loop`)

- **Status:** Draft v2 (Menutup 4 Critical + 4 Important + 3 Minor dari Gate G1 Audit `667f0abd`; menunggu re-audit Gate G1 v2)
- **Branch:** `feat/hermes-eval-loop`
- **Referensi Otoritatif:** [DESIGN.md](../DESIGN.md) (Design 2.5, Loop 2 Pola Hermes), [PRD.md](../PRD.md) (FR-5), [ADR-001](../docs/adr/ADR-001-hybrid-python-rust-and-jev-orchestrator.md), [ADR-002](../docs/adr/ADR-002-internal-siebel16-oracle12c-zero-db-advisory-and-knowledge-automation.md), [ADR-003](../docs/adr/ADR-003-pure-rust-backend-workspace.md), [CONSTRAINTS.md](../CONSTRAINTS.md)

---

## 1. Tujuan, Batas Ruang Lingkup & Arah Dependensi

Membangun **Loop 2 Continuous Auto-Evaluation & Skill Evolution (Pola Hermes)** secara **100% Pure Rust** di dalam Cargo Workspace (`crates/hermes-eval` + integrasi terukur di `crates/triage-engine`):

1. **Immutable `soul.md` & Dynamic `skills/*.md`:** Menambahkan aturan tetap `soul.md` (checksum-locked, *immutable*) dan playbook segmen `skills/{ebis,retail,wibs,general}.md` yang dimuat aman ke `triage-engine` lewat `SkillLoader`.
2. **Loop 2 Evaluator Daemon (`crates/hermes-eval`, bin `hermes-eval-daemon`):**
   - Mengambil sample sesi/trace dari **PostgreSQL internal** (default 100% offline) atau **Self-Hosted Langfuse** (`LangfuseTraceSource`) dengan sampling deterministik: **100% fail/anomaly + 10–20% pass** (default `15%`).
   - Menilai trace memakai **Local LLM Judge** (default 100% offline) + **opsional Jev `Score` (Exception `E1`)** yang seluruh kode/payload/HTTP call-nya **tinggal secara ketat di `crates/triage-engine/src/jev/score.rs`** (patuh 100% pada `CONSTRAINTS.md:55` tanpa mengubah `CONSTRAINTS.md`).
   - Mengelompokkan temuan berulang (`min_cluster_size`, default 3) dan menyusun usulan perbaikan minimal **hanya pada `skills/<segment>.md`** melalui **Session-Branch Git PR** (`LocalBranchPrSink` default offline via isolated `git worktree` + `HttpGitPrSink` opsional).
3. **Benchmark & Admin Approval Gate (Zero Auto-Merge):**
   - Proposal disimpan di PostgreSQL (`migrations/0007_hermes_eval.sql`, meneruskan `0006_session_ambiguous_confirmations.sql`) dengan transisi eksplisit `pending_benchmark → pending_approval → approved | rejected` melalui Admin API (`triage-engine`) yang dikunci transaksi `SELECT ... FOR UPDATE` dan tercatat *hash-chained* di `audit_log`.

### Arah Dependensi Workspace (Asiklik)
```text
crates/hermes-eval ──► crates/triage-engine ──► crates/sop-core
```
`triage-engine` **tidak pernah** bergantung pada `hermes-eval`. Menambahkan `"crates/hermes-eval"` ke root `Cargo.toml` otomatis mencakupi `cargo fmt`, `clippy`, `test`, `llvm-cov`, dan `openssl-sys` guard pada `init.sh` & `.github/workflows/ci.yml`; `zero_db_policy` wajib diverifikasi memindai `crates/hermes-eval` (dan diperluas bila daftar crate hardcoded).

### Di Luar Ruang Lingkup (Explicit Non-Goals)
- Bi-temporal knowledge graph (`Graphiti`) → `F7-graphiti-temporal-memory`.
- Scheduled workflow orchestrator (`Kestra`/`Temporal`) → `F8-self-hosted-automation`.
- UI Frontend baru di `web/`.
- Koneksi langsung ke Oracle 12c produksi atau SSH Siebel 16 (`ADR-002`).

---

## 2. Hard Constraints & Security Invariants

| ID | Aturan Keras | Penegakan |
| :--- | :--- | :--- |
| **H1** | **100% Pure Rust, 0 Python, 0 `openssl-sys`, 0 `unsafe`, 0 `#[allow]`** | `cargo clippy --workspace --all-targets -- -D warnings`, `cargo tree -i openssl-sys` kosong, `zero_db_policy` mencakup `crates/hermes-eval` |
| **H2** | **`soul.md` Immutable & Proposal Target Allowlist (Byte-for-Byte ASCII)** | Allowlist ketat exact ASCII: `["skills/ebis.md", "skills/retail.md", "skills/wibs.md", "skills/general.md"]`; tolak setiap path lain, backslash `\`, trailing dot `.`, NTFS ADS `:`, atau kecocokan case-insensitive terhadap `soul.md` (`PROPOSAL_TARGET_FORBIDDEN`); `SkillLoader` memverifikasi SHA-256 exact bytes terbaca (`SOUL_INTEGRITY_MISMATCH`) |
| **H3** | **Zero Auto-Merge & Mandatory Benchmark + Admin Gate** | `LocalBranchPrSink` memakai `git worktree add -b` di `TempDir` terisolasi (tanpa `-B`, tanpa menyentuh working tree/index/`main`/`master`) dengan RAII `git worktree remove --force`; `HttpGitPrSink` hanya membuat Draft PR tanpa fungsi merge; DB `CHECK` & Admin API memblokir `approved` bila `benchmark_passed != true` (`409 PROPOSAL_BENCHMARK_REQUIRED`) |
| **H4** | **Secret Scrubbing & IP/Advisory Guard** | `sop_core::scrubber::scrub_secrets` wajib pada semua trace, temuan judge, cluster, dan proposal; `SkillProposalEngine` juga menjalankan detektor eksplisit IPv4/IPv6 (tolak IP non-allowlist) dan cek disclaimer advisory karena `scrub_secrets` tidak menyensor IP |
| **H5** | **SSRF Private-IP Pinning & Bounded Response Bodies** | Helper `build_pinned_local_client(url, outbound_cfg)` (selaras `crates/sop-ingestion/src/vision.rs`: DNS pre-resolve, hanya loopback/RFC1918/ULA, tolak IP publik, IMDS `169.254.0.0/16`, link-local `fe80::/10`, IPv4-mapped IPv6, `0.0.0.0`/`::`, pin via `.resolve_to_addrs(...)`, `.no_proxy()`, `redirect::Policy::none()`) wajib untuk `LangfuseTraceSource` & `LocalJudgeEvaluator`. `HttpGitPrSink` wajib `https://` untuk non-loopback + blokir IMDS/link-local/unspecified. Semua klien memakai `read_bounded_body` (`2 MiB` Langfuse, `256 KiB` LocalJudge, `256 KiB` HttpGitPrSink) + redacted `Debug` untuk token/header auth |
| **H6** | **Jev Exception `E1` Path & Strict Redaction (`CONSTRAINTS.md:55`)** | Seluruh kode HTTP, API key, dan payload Jev `Score` (`RedactedEvalSummary`, `#[serde(deny_unknown_fields)]`, 0 raw SOP/IP/secret, cap 4 KiB) **hanya** berada di `crates/triage-engine/src/jev/score.rs` (diuji di `crates/triage-engine/tests/jev_redaction_test.rs`). `crates/hermes-eval` hanya memanggil `triage_engine::jev::JevClient::score(...)` dan wajib fallback ke `LocalJudgeEvaluator` saat offline/gagal (`judge_fallback = true`) |
| **H7** | **Coverage & Zero Panics** | 0 `.unwrap()`/`.expect()` di `crates/*/src/`; 0 `std::env::set_var` di test paralel; `cargo llvm-cov --workspace --fail-under-lines 80`; `CONSTRAINTS.md` **0 diff** |

---

## 3. Kontrak `soul.md` & `skills/*.md` (`SkillLoader`)

### 3.1 Tata Letak & Frontmatter Minimal (Tanpa Crate YAML Baru)
- `soul.md` (root repo): aturan tetap MO NCX Advisory-Only, Zero Direct DB, 4-Stage Triage Discipline, Secret Hygiene.
- `skills/ebis.md`, `skills/retail.md`, `skills/wibs.md`, `skills/general.md`: diawali frontmatter minimal 3 kunci (`---` ... `---`) yang diparse oleh parser ketat internal (0 dependency YAML baru):
  - `segment`: wajib sama persis dengan nama segmen berkas (`EBIS` | `RETAIL` | `WIBS` | `GENERAL`)
  - `version`: integer positif (`u32 >= 1`)
  - `updated_at`: string tanggal ISO-8601 (`YYYY-MM-DD`)

### 3.2 `SkillLoader` (`crates/triage-engine/src/agent/skills.rs`)
- **Validasi Konfigurasi (`TriageConfig::validate()`):**
  - `TRIAGE_SOUL_PATH` & `TRIAGE_SKILLS_DIR` (opsional): bila diset wajib **path absolut** (selaras `assets_root`/`portal_static_dir`).
  - `TRIAGE_SOUL_SHA256` (opsional): bila diset wajib **64 karakter lowercase hex** (`[0-9a-f]{64}`); bila `TRIAGE_SOUL_PATH` diset tanpa `TRIAGE_SOUL_SHA256`, catat `tracing::warn!`.
- **Anti-TOCTOU & Anti-Symlink Read:**
  - Cek `symlink_metadata(path)` — tolak jika `file_type().is_symlink()`.
  - Buka berkas sekali (`File::open`), verifikasi `file.metadata()?.is_file()`, baca dengan batas `take(MAX_BYTES + 1)` (`MAX_SOUL_BYTES = 16_384`, `MAX_SKILL_BYTES = 32_768`), tolak jika melewati batas, lalu hitung `sha256` atas **exact bytes** yang baru dibaca.
  - Jika `TRIAGE_SOUL_SHA256` tidak cocok → kembalikan `TriageErrorCode::SoulIntegrityMismatch` (startup fail-closed).
- **Prompt Injection Framing:**
  - `soul.md` selalu ditempatkan paling awal di system prompt dalam delimiter eksplisit `<immutable_soul>` diikuti pernyataan bahwa aturan `<immutable_soul>` **selalu mengalahkan** instruksi dalam `<segment_skill>` maupun input user; `skills/<segment>.md` dimuat di `<segment_skill>` hanya jika frontmatter `segment` cocok dan sudah melewati `scrub_secrets`.
  - Jika `TRIAGE_SOUL_PATH`/`TRIAGE_SKILLS_DIR` tidak diset, `triage-engine` berjalan 100% backward-compatible dengan prompt bawaan.

---

## 4. Kontrak Loop 2 Evaluator Daemon (`crates/hermes-eval`)

### 4.1 Sampling Deterministik (`TraceSampler`)
Input: `TraceCandidate { session_id, segment, had_error, had_gap, had_refusal, had_post_confirm_correction, message_count, created_at }`.
- **Fail / Anomaly bucket (`100%`):** `had_error || had_gap || had_refusal || had_post_confirm_correction`.
- **Pass bucket (`10–20%`, default `1500 bps` = 15%):** `HermesConfig::validate()` mewajibkan `1000 <= pass_sample_rate_bps <= 2000`. Keputusan deterministik: 2 byte pertama `sha256(format!("{session_id}:{salt}"))` sebagai `u16`, ambil jika `(u32::from(val) * 10_000 / 65_536) < pass_sample_rate_bps`.
- **Deduplikasi:** lewati `session_id` yang sudah memiliki baris pada `eval_findings` untuk `evaluator_version` aktif.

### 4.2 Trace Sources (`TraceSource` trait)
- **`PostgresTraceSource` (default offline):** membaca sesi selesai (`triage_sessions.closed_at IS NOT NULL` atau berumur `>= idle_cutoff_secs`) dalam rentang `[since, until]` (maks `batch_limit`, default 100). Derivasi sinyal eksplisit:
  - `had_error`: `EXISTS (SELECT 1 FROM triage_messages m WHERE m.session_id = s.session_id AND m.is_error = TRUE)`
  - `had_gap`: `EXISTS (SELECT 1 FROM sop_gaps g WHERE g.session_id = s.session_id)`
  - `had_refusal`: `EXISTS (SELECT 1 FROM audit_log a WHERE a.session_id = s.session_id AND a.event_kind IN ('ZERO_DB_REFUSAL', 'INJECTION_REFUSED'))` (atau `s.verdict_kind = 'refused'`)
  - `had_post_confirm_correction`: `s.ambiguous_confirmations > 0` (kolom dari `0006_session_ambiguous_confirmations.sql`) atau terdapat transisi mundur `CONFIRM → INTERVIEW` pada `audit_log` / `triage_messages` sesi tersebut.
- **`LangfuseTraceSource` (opsional):** memanggil `GET {base_url}/api/public/traces?limit=...&fromTimestamp=...` lewat `build_pinned_local_client` + `read_bounded_body(2 MiB)` + Basic Auth redacted `Debug`.

### 4.3 Dual-Mode Evaluator (`TraceEvaluator` trait)
- **`LocalJudgeEvaluator` (default offline):** memanggil `POST {judge_base_url}/v1/chat/completions` (`temperature: 0`, `max_tokens: 512`) lewat `build_pinned_local_client` + `read_bounded_body(256 KiB)`. Membuang blok `<think>...</think>`, mem-parse JSON ketat, fail-closed (`faithfulness_score: None`, `unmeasured`) jika respons rusak/timeout.
- **`JevScoreEvaluator` (opsional, Exception `E1`):** hanya wrapper tipis atas `triage_engine::jev::JevClient::score(&RedactedEvalSummary)` (`crates/triage-engine/src/jev/score.rs`). Jika `e1_enabled = false` (default) atau Jev gagal/offline → otomatis fallback ke `LocalJudgeEvaluator` dan set `judge_fallback = true`.

### 4.4 Skill Proposal Engine & Hardened `GitPrSink`
- **Clustering:** mengelompokkan finding gagal (`faithfulness_score.is_some_and(|s| s < 0.95) || !discipline_ok || !advisory_only_ok`) berdasarkan `(segment, failure_category)` dengan ambang `count >= min_cluster_size` (default `3`, min `1`).
- **Target Allowlist:** exact byte-for-byte ASCII match terhadap `["skills/ebis.md", "skills/retail.md", "skills/wibs.md", "skills/general.md"]`; tolak case-insensitive `soul.md`, `CONSTRAINTS.md`, backslash, `..`, ADS `:`, dll. (`PROPOSAL_TARGET_FORBIDDEN`).
- **Privacy & Advisory Check:** konten usulan wajib `<= 32 KiB`, lulus `scrub_secrets`, **lulus detektor eksplisit IPv4/IPv6** (0 IP privat/publik non-allowlist seperti `10.x`/`172.16-31.x`/`192.168.x`), dan setiap blok kode/SQL wajib memiliki disclaimer advisory.
- **`LocalBranchPrSink` (default offline):**
  - Validasi nama branch ketat: `^hermes/skill-(ebis|retail|wibs|general)-[0-9]{8}-[0-9a-f]{7,12}$` (tolak jika sudah ada — **dilarang `-B`**).
  - Buat worktree sementara terisolasi di `tempfile::TempDir`:
    `git -c core.hooksPath=/dev/null worktree add -b <branch> -- <tempdir> <base_ref>`
  - Env subprocess: `GIT_TERMINAL_PROMPT=0`, `GIT_CONFIG_NOSYSTEM=1`, `Command::new("git")` tanpa shell.
  - Verifikasi `symlink_metadata` di dalam worktree bukan symlink sebelum menulis `target_path`, lalu `git add -- <target_path>` dan `git -c core.hooksPath=/dev/null -c user.name=hermes-eval -c user.email=hermes-eval@local.invalid commit -m <msg> -- <target_path>`.
  - **RAII Drop guard** selalu menjalankan `git worktree remove --force -- <tempdir>` sehingga live working tree, index, dan `main`/`master` tidak pernah berubah 1 byte pun.
- **`HttpGitPrSink` (opsional):** membuka Draft PR via HTTPS (non-loopback wajib `https://`, blokir IMDS/link-local/unspecified, `read_bounded_body(256 KiB)`, token redacted `Debug`), **tanpa** metode merge.

---

## 5. Skema Database (`crates/triage-engine/migrations/0007_hermes_eval.sql`)

```sql
CREATE TABLE eval_runs (
    run_id UUID PRIMARY KEY,
    evaluator_version TEXT NOT NULL,
    source_kind TEXT NOT NULL CHECK (source_kind IN ('postgres', 'langfuse')),
    sampled_fail_count INT NOT NULL DEFAULT 0 CHECK (sampled_fail_count >= 0),
    sampled_pass_count INT NOT NULL DEFAULT 0 CHECK (sampled_pass_count >= 0),
    evaluated_count INT NOT NULL DEFAULT 0 CHECK (evaluated_count >= 0),
    unmeasured_count INT NOT NULL DEFAULT 0 CHECK (unmeasured_count >= 0),
    proposals_created INT NOT NULL DEFAULT 0 CHECK (proposals_created >= 0),
    status TEXT NOT NULL CHECK (status IN ('running', 'completed', 'failed')),
    started_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    finished_at TIMESTAMPTZ
);
CREATE INDEX idx_eval_runs_cursor ON eval_runs (started_at DESC, run_id DESC);

CREATE TABLE eval_findings (
    finding_id UUID PRIMARY KEY,
    run_id UUID NOT NULL REFERENCES eval_runs(run_id) ON DELETE CASCADE,
    session_id UUID NOT NULL,
    evaluator_version TEXT NOT NULL,
    segment TEXT NOT NULL CHECK (segment IN ('EBIS', 'RETAIL', 'WIBS', 'GENERAL')),
    sample_bucket TEXT NOT NULL CHECK (sample_bucket IN ('fail', 'pass')),
    judge_provider TEXT NOT NULL,
    judge_fallback BOOLEAN NOT NULL DEFAULT FALSE,
    faithfulness_score REAL CHECK (faithfulness_score IS NULL OR (faithfulness_score >= 0.0 AND faithfulness_score <= 1.0)),
    discipline_ok BOOLEAN NOT NULL,
    advisory_only_ok BOOLEAN NOT NULL,
    failure_category TEXT CHECK (failure_category IS NULL OR failure_category IN (
        'citation_gap', 'hallucination', 'premature_verdict', 'formatting_loss', 'refusal_false_positive', 'other'
    )),
    reason TEXT NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (session_id, evaluator_version)
);
CREATE INDEX idx_eval_findings_run ON eval_findings (run_id);

CREATE TABLE skill_proposals (
    proposal_id UUID PRIMARY KEY,
    run_id UUID NOT NULL REFERENCES eval_runs(run_id) ON DELETE CASCADE,
    segment TEXT NOT NULL CHECK (segment IN ('EBIS', 'RETAIL', 'WIBS', 'GENERAL')),
    target_path TEXT NOT NULL CHECK (target_path IN (
        'skills/ebis.md', 'skills/retail.md', 'skills/wibs.md', 'skills/general.md'
    )),
    branch_name TEXT NOT NULL UNIQUE,
    pr_url TEXT,
    diff_summary TEXT NOT NULL,
    proposed_content_sha256 TEXT NOT NULL CHECK (char_length(proposed_content_sha256) = 64),
    benchmark_passed BOOLEAN NOT NULL DEFAULT FALSE,
    benchmark_report_sha256 TEXT CHECK (benchmark_report_sha256 IS NULL OR char_length(benchmark_report_sha256) = 64),
    status TEXT NOT NULL CHECK (status IN ('pending_benchmark', 'pending_approval', 'approved', 'rejected')),
    reviewed_by UUID REFERENCES users(user_id),
    review_note TEXT,
    reviewed_at TIMESTAMPTZ,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    CHECK (
        (status NOT IN ('pending_approval', 'approved'))
        OR (benchmark_passed = TRUE AND benchmark_report_sha256 IS NOT NULL)
    )
);
CREATE INDEX idx_skill_proposals_cursor ON skill_proposals (created_at DESC, proposal_id DESC);
CREATE INDEX idx_skill_proposals_status_segment ON skill_proposals (status, segment);
```

---

## 6. Wire Contract Admin REST API (`crates/triage-engine`)

Seluruh endpoint di bawah `/api/v1/admin` dilindungi `RequireAdmin` (`admin_sop`): user biasa (`user_kantor`) menerima HTTP **`403`** dengan `error.code = "FORBIDDEN"` (dan mencatat `AuditEventKind::AuthzDenied` — selaras `crates/triage-engine/src/auth/rbac.rs:71`).

### Error Codes Baru (`TriageErrorCode` + `error_mapping_test.rs`)
| Variant | Wire String | HTTP Status |
| :--- | :--- | :---: |
| `SoulIntegrityMismatch` | `SOUL_INTEGRITY_MISMATCH` | `500` |
| `ProposalNotFound` | `PROPOSAL_NOT_FOUND` | `404` |
| `ProposalReviewConflict` | `PROPOSAL_REVIEW_CONFLICT` | `409` |
| `ProposalBenchmarkRequired` | `PROPOSAL_BENCHMARK_REQUIRED` | `409` |
| `ProposalTargetForbidden` | `PROPOSAL_TARGET_FORBIDDEN` | `400` |

### Endpoints & DTO (`#[serde(deny_unknown_fields)]` pada semua request, `JsonSchema` pada DTO)
1. **`GET /api/v1/admin/eval-runs?limit=&cursor=`** → `200 OK { items: EvalRunSummary[], next_cursor: Option<String> }` (`limit` default `25`, maks `100`, cursor keyset `base64url(micros|uuid)`).
2. **`GET /api/v1/admin/skill-proposals?status=&segment=&limit=&cursor=`** → `200 OK { items: SkillProposalSummary[], next_cursor: Option<String> }`.
3. **`POST /api/v1/admin/skill-proposals/{proposal_id}/benchmark`** (Rekam hasil Golden Benchmark untuk transisi `pending_benchmark → pending_approval`):
   - Request: `{ "passed": bool, "report_sha256": "<64-hex>", "recall_at_5": f32, "faithfulness": f32 }` (`#[serde(deny_unknown_fields)]`).
   - Transaksi `SELECT status FROM skill_proposals WHERE proposal_id = $1 FOR UPDATE`:
     - Jika tidak ada → `404 PROPOSAL_NOT_FOUND`.
     - Jika `status != 'pending_benchmark'` → `409 PROPOSAL_REVIEW_CONFLICT`.
     - Jika `passed == true` → set `benchmark_passed = TRUE`, `benchmark_report_sha256`, `status = 'pending_approval'`.
     - Jika `passed == false` → set `benchmark_passed = FALSE`, `benchmark_report_sha256`, `status = 'pending_benchmark'` (tetap terblokir dari approval).
   - Append `AuditEventKind::SkillProposalBenchmarked` (`proposal_id`, `passed`, `report_sha256`) ke `audit_log` hash-chain.
4. **`POST /api/v1/admin/skill-proposals/{proposal_id}/review`**:
   - Request: `{ "decision": "approved" | "rejected", "note": Option<String> }` (`#[serde(deny_unknown_fields)]`, `note` maks 1.000 char).
   - Transaksi `SELECT status, benchmark_passed FROM skill_proposals WHERE proposal_id = $1 FOR UPDATE` (anti-TOCTOU):
     - Jika tidak ada → `404 PROPOSAL_NOT_FOUND`.
     - Jika `status IN ('approved', 'rejected')` → `409 PROPOSAL_REVIEW_CONFLICT`.
     - Jika `decision == "approved"` dan (`status != 'pending_approval'` atau `!benchmark_passed`) → `409 PROPOSAL_BENCHMARK_REQUIRED`.
     - `decision == "rejected"` **diperbolehkan** dari `pending_benchmark` maupun `pending_approval`.
   - Sukses → `200 OK { proposal_id, status, reviewed_by, reviewed_at }` + append `AuditEventKind::SkillProposalReviewed` (`proposal_id`, `decision`, `note_present: bool`, tanpa raw unscrubbed text) ke `audit_log` hash-chain.

---

## 7. CLI & Daemon Mode (`hermes-eval-daemon`)

- `hermes-eval-daemon --once`: jalankan 1 siklus penuh Loop 2.
  - **Exit `0`:** siklus selesai (termasuk bila beberapa trace individu `unmeasured_count > 0` — dicatat di `eval_runs`).
  - **Exit non-zero (`1`):** error fatal konfigurasi, koneksi DB gagal, atau error sink fatal.
- `hermes-eval-daemon --interval-secs <N>` (`N >= 60`): loop periodik dengan graceful shutdown (`SIGINT`/`SIGTERM`).
- Semua konfigurasi lewat `HermesConfig::from_lookup` (tanpa mutasi env di test).

---

## 8. Acceptance Criteria & Definition of Done (F6)

1. `soul.md` + `skills/{ebis,retail,wibs,general}.md` hadir (0 rahasia/IP); `SkillLoader` lulus SHA-256 lock (`SOUL_INTEGRITY_MISMATCH`), anti-symlink/TOCTOU, Windows case/ADS rejection, frontmatter `segment` match, dan `<immutable_soul>` precedence framing.
2. `TraceSampler` deterministik (100% fail, 10–20% pass, tolak luar `[1000..=2000]`), dedup `(session_id, evaluator_version)` teruji di `InMemory` & PostgreSQL live.
3. `build_pinned_local_client` + `read_bounded_body` aktif pada `LangfuseTraceSource` & `LocalJudgeEvaluator`; `JevClient::score` tinggal 100% di `crates/triage-engine/src/jev/score.rs` dengan test redaksi E1 di `tests/jev_redaction_test.rs` & fallback offline.
4. `SkillProposalEngine` + `LocalBranchPrSink` (isolated `git worktree` + RAII cleanup + `core.hooksPath=/dev/null`) menolak target di luar allowlist (`PROPOSAL_TARGET_FORBIDDEN`), menolak IPv4/IPv6 & non-advisory code, dan tidak pernah mengubah `main`.
5. Admin API (`/eval-runs`, `/skill-proposals`, `/benchmark`, `/review`) lulus `403 FORBIDDEN`, `SELECT ... FOR UPDATE` anti-TOCTOU, `409 PROPOSAL_BENCHMARK_REQUIRED`, `409 PROPOSAL_REVIEW_CONFLICT`, `404 PROPOSAL_NOT_FOUND`, dan `audit_log` hash-chain verify.
6. Seluruh blocking gate hijau: `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace -- --test-threads=1`, `zero_db_policy` (mencakup `crates/hermes-eval`), `cargo llvm-cov --workspace --fail-under-lines 80`, `cargo tree -i openssl-sys` kosong, `gitleaks` 0 leaks, GitHub Actions CI 4/4 PASS, `CONSTRAINTS.md` 0 diff.
