# Spec: `F8-self-hosted-automation` — Self-Hosted Non-DB Knowledge Automation, Approvals Queue & OpenDesign Admin Dashboard (Phase 3)

- **Feature ID:** `F8-self-hosted-automation`
- **Status:** Draft v1 (Menunggu Gate G1 Adversarial Review)
- **Authoritative Refs:** [DESIGN.md](../DESIGN.md) (§4 Fase 3, §5), [CONSTRAINTS.md](../CONSTRAINTS.md) (§1, §2, §5), [ADR-002](../docs/adr/ADR-002-internal-siebel16-oracle12c-zero-db-advisory-and-knowledge-automation.md), [ADR-003](../docs/adr/ADR-003-pure-rust-backend-workspace.md)
- **Branch:** `feat/self-hosted-automation`

---

## 1. Tujuan & Batasan Keras

Menghadirkan **automasi pengetahuan terjadwal 100% self-hosted on-prem**, **Human Approvals Queue** (tanpa auto-eksekusi), dan **Dashboard Admin OpenDesign** (`web/src/features/admin/AutomationPage.tsx`, terpisah penuh dari `C:/Users/Administrator/web` dan `ncxall.my.id/dashboard`) yang menyatukan kontrol operasional Fase 2b (`F6`), Fase 2c (`F7`), dan Fase 3 (`F8`):

1. **Zero Direct DB / Zero Prod Execution (`ADR-002`):** Seluruh workflow automasi hanya membaca repository internal (`sop_documents`, `sop_gaps`, `eval_runs`, `skill_proposals`, `temporal_memory`, Qdrant `vector_store`). Dilarang menyentuh Oracle 12c, SSH server produksi, atau melakukan auto-archive/auto-merge tanpa persetujuan manusia.
2. **100% Pure Rust Backend (`ADR-003`) & Standalone OpenDesign Web Portal (`web/`):** Daemon scheduler `triage-automation` dikompilasi di Rust tanpa Python/Node runtime di produksi; portal web dibangun di `web/` dengan Vite + React + CSS Modules (0 inline style, 0 `localStorage`/`sessionStorage`, 0 external host, setiap chunk `<= 500,000` byte, WCAG 2.2 AA).
3. **Secret Scrubbing & Immutable Audit Log:** Setiap ringkasan, draft laporan Markdown, dan `review_note` wajib melewati `sop_core::scrub_secrets`; seluruh trigger workflow dan keputusan approval dicatat ke `audit_log` berantai hash (`AuditEventKind::AutomationRunTriggered`, `AuditEventKind::AutomationApprovalReviewed`).
4. **Zero New Forbidden Dependencies:** Nol `unsafe`, nol `#[allow]`, nol `#[ignore]`, nol `.unwrap()`/`.expect()` di `src/`, nol `openssl-sys`, `CONSTRAINTS.md` 0 diff.

---

## 2. Model Data (`0009_self_hosted_automation.sql`)

Migration baru `crates/triage-engine/migrations/0009_self_hosted_automation.sql`:

### 2.1 `automation_runs`
- `run_id UUID PRIMARY KEY`
- `workflow_kind TEXT NOT NULL CHECK (workflow_kind IN ('sop_freshness_audit', 'knowledge_consistency_sync', 'periodic_triage_report_draft'))`
- `trigger_source TEXT NOT NULL CHECK (trigger_source IN ('manual_admin', 'scheduled_daemon'))`
- `triggered_by UUID NULL REFERENCES users(user_id)`
- `status TEXT NOT NULL CHECK (status IN ('running', 'completed', 'failed'))`
- `items_scanned INT NOT NULL DEFAULT 0 CHECK (items_scanned >= 0)`
- `findings_count INT NOT NULL DEFAULT 0 CHECK (findings_count >= 0)`
- `summary TEXT NOT NULL CHECK (char_length(summary) <= 2000)`
- `started_at TIMESTAMPTZ NOT NULL DEFAULT NOW()`
- `finished_at TIMESTAMPTZ NULL CHECK (finished_at IS NULL OR finished_at >= started_at)`
- Index keyset: `idx_automation_runs_cursor (started_at DESC, run_id DESC)`.

### 2.2 `automation_approvals`
- `approval_id UUID PRIMARY KEY`
- `run_id UUID NOT NULL REFERENCES automation_runs(run_id) ON DELETE CASCADE`
- `workflow_kind TEXT NOT NULL CHECK (workflow_kind IN ('sop_freshness_audit', 'knowledge_consistency_sync', 'periodic_triage_report_draft'))`
- `title TEXT NOT NULL CHECK (char_length(title) <= 256)`
- `draft_markdown TEXT NOT NULL CHECK (char_length(draft_markdown) <= 16000)`
- `draft_sha256 TEXT NOT NULL CHECK (draft_sha256 ~ '^[0-9a-f]{64}$')`
- `status TEXT NOT NULL CHECK (status IN ('pending', 'approved', 'rejected'))`
- `reviewed_by UUID NULL REFERENCES users(user_id)`
- `review_note TEXT NULL CHECK (review_note IS NULL OR char_length(review_note) <= 1000)`
- `reviewed_at TIMESTAMPTZ NULL`
- `created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()`
- DB `CHECK`:
  `((status = 'pending' AND reviewed_by IS NULL AND reviewed_at IS NULL) OR (status IN ('approved', 'rejected') AND reviewed_by IS NOT NULL AND reviewed_at IS NOT NULL))`
- Index keyset: `idx_automation_approvals_cursor (created_at DESC, approval_id DESC)`.

---

## 3. Tiga Workflow Non-DB Deterministik (`crates/triage-engine/src/automation/`)

1. **`sop_freshness_audit`:** Memindai maksimal `200` dokumen aktif (`is_archived = false`) dari `DocumentRepository`; mendeteksi dokumen dengan usia `now - updated_at >= stale_days` (`1..=3650`, default `180`). Menyusun draft Markdown terscrub dan membuat 1 item `automation_approvals` (`status = 'pending'`) bila `findings_count > 0` (tidak pernah auto-archive).
2. **`knowledge_consistency_sync`:** Memindai maksimal `200` dokumen dari `DocumentRepository`, membandingkan `active_version` dengan `vector_store.active_version(...)`, serta menyertakan ringkasan `temporal_memory.health()`. Bila ditemukan drift (`findings_count > 0`), membuat 1 item `automation_approvals` (`status = 'pending'`) berisi daftar drift & rekomendasi perbaikan manual.
3. **`periodic_triage_report_draft`:** Mengagregasi backlog `sop_gaps` (`open` & `triaged`), jumlah `eval_runs` & `skill_proposals` (`pending_benchmark` / `pending_approval`), serta metrik `temporal_memory.health()` menjadi draft laporan periodik Markdown terscrub dan selalu memasukkannya ke `automation_approvals` (`status = 'pending'`) untuk disetujui Admin sebelum distribusi.

---

## 4. Kontrak REST API Admin & Error Codes

- Tambahan `TriageErrorCode::ApprovalNotFound` (`404 NOT_FOUND`, ditambahkan ke `TriageErrorCode::ALL` + `error_mapping_test.rs`).
- Tambahan `AuditEventKind::{AutomationRunTriggered, AutomationApprovalReviewed}`.
- Seluruh endpoint dilindungi `RequireAdmin` (`user_kantor` → `403 FORBIDDEN` + `AUTHZ_DENIED`); seluruh query DTO bertipe `Option<String>` dan divalidasi manual agar selalu mengembalikan JSON `400 INVALID_ARGUMENT`:
  1. `POST /api/v1/admin/automation/runs` — body `{ workflow_kind, stale_days?: u32 }` → `201 Created` `{ run, approval }`.
  2. `GET /api/v1/admin/automation/runs` — query `workflow_kind?`, `limit? (1..=100)`, `cursor?` → `200 OK` `{ items, next_cursor }`.
  3. `GET /api/v1/admin/automation/approvals` — query `status?`, `workflow_kind?`, `limit? (1..=100)`, `cursor?` → `200 OK` `{ items, next_cursor }`.
  4. `POST /api/v1/admin/automation/approvals/{approval_id}/review` — body `{ decision: "approved" | "rejected", review_note?: String }` → menggunakan `SELECT ... FOR UPDATE`; sudah diputuskan → `409 REVIEW_CONFLICT`; tidak ada → `404 APPROVAL_NOT_FOUND`; mencatat `AuditEventKind::AutomationApprovalReviewed` (dengan `note_present: bool`, `review_note` di-scrub).

---

## 5. Daemon CLI Terjadwal (`crates/triage-engine/src/bin/triage-automation.rs`)

- Binary Rust `triage-automation` (`clap` CLI):
  - `--workflow` (`sop_freshness_audit` | `knowledge_consistency_sync` | `periodic_triage_report_draft` | `all`, default `all`)
  - `--once` (jalankan 1 siklus lalu exit `0`/`1`)
  - `--interval-secs` (default `3600`, minimal `300`)
  - `--stale-days` (default `180`, rentang `1..=3650`)
  - Graceful shutdown pada `SIGINT` / `SIGTERM`.
- Tanpa runtime Python/Node/Kestra wajib; seluruh state tersimpan di PostgreSQL dan diaudit lewat `ChainedAuditSink`.

---

## 6. Dashboard Admin OpenDesign (`web/`)

Menambahkan halaman lazy-loaded **`web/src/features/admin/AutomationPage.tsx`** + **`AutomationPage.module.css`** pada rute `/admin/automation` (link navigasi `"Otomasi & Approval"` pada `AppShell.tsx` khusus `admin_sop`):

1. **Panel Otomasi Pengetahuan (`F8`):** 3 tombol trigger manual (`Audit Kesegaran SOP`, `Cek Konsistensi`, `Draft Laporan Periodik`), tabel riwayat run (`<th scope="col">`), status live (`role="status"`).
2. **Panel Antrean Persetujuan (`F8` Approvals + `F6` Skill Proposals):**
   - Daftar `automation_approvals` (filter `pending`/`approved`/`rejected`), pratinjau draft Markdown via `SafeMarkdown` (zero raw HTML), input catatan review, tombol `Setujui` & `Tolak` (menangani `409 REVIEW_CONFLICT`).
   - Daftar `skill_proposals` (`F6`) menampilkan status benchmark (`benchmark_passed`) dan aksi `Setujui` (hanya aktif saat `pending_approval`) / `Tolak` (aktif pada `pending_benchmark` & `pending_approval`).
3. **Panel Memori Bi-Temporal (`F7`):** Kartu ringkasan `GET /api/v1/admin/memory/health` (`backend`, `active_edges`, `invalidated_edges`, `total_episodes`, status sidecar) + daftar episode terbaru (`GET /api/v1/admin/memory/episodes`).
4. **Kepatuhan Gate Frontend (`web/`):**
   - Typecheck `0` error, ESLint `0` warning (0 inline style, 0 `localStorage`/`sessionStorage`, 0 `dangerouslySetInnerHTML`).
   - Vitest unit test `AutomationPage.test.tsx` dengan coverage **≥ 80% per berkas**.
   - `pnpm run build` + `check:chunks` (semua chunk `<= 500,000` B) + `check:offline` (0 external host).

---

## 7. Kriteria Penerimaan (Acceptance Criteria)

1. Migration `0009_self_hosted_automation.sql` + `SqlxAutomationRepository` (`SELECT ... FOR UPDATE`, DB `CHECK` constraints) terverifikasi di live PostgreSQL (`postgres_live_test`).
2. Ketiga workflow non-DB berjalan deterministik, men-scrub rahasia, tidak pernah auto-archive/auto-approve, dan mencatat `audit_log` hash-chain valid.
3. REST API `/api/v1/admin/automation/*` menolak `user_kantor` dengan `403 FORBIDDEN` + `AUTHZ_DENIED`, menolak double-review dengan `409 REVIEW_CONFLICT`, dan mengembalikan JSON `400 INVALID_ARGUMENT` pada input malformed.
4. Dashboard OpenDesign `/admin/automation` lulus `typecheck`, `lint`, `test:cov >= 80%` per berkas, `build`, `check:chunks <= 500,000 B`, dan `check:offline`.
5. Seluruh gate keras `CONSTRAINTS.md` PASS: `lightvela-vm` `bash ./init.sh`, `cargo llvm-cov >= 80%`, `0 openssl-sys`, `gitleaks` 0 leaks, GitHub Actions CI **4/4 PASS**, `CONSTRAINTS.md` 0 diff.
