# Standalone OpenDesign Intranet Web Portal (`web/`) — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: `incremental-implementation` + `test-driven-development` (RED → GREEN → REFACTOR) + `verification-before-completion`. Setiap task wajib lulus gate-nya sendiri sebelum task berikutnya dibuka. Jangan menggabungkan dua task dalam satu commit.

- **Module ID:** `opendesign-web-portal` (`F4-opendesign-web-portal`)
- **Approved Spec:** [spec/SPEC-opendesign-web-portal.md](../spec/SPEC-opendesign-web-portal.md) *(v1 — kontrak dibaca dari kode `6128286`; selisih K1–K5 di §0.1)*
- **Task Checklist:** [tasks/todo-opendesign-web-portal.md](todo-opendesign-web-portal.md)
- **Quality Contract:** [CONSTRAINTS.md](../CONSTRAINTS.md)
- **Upstream (DONE, `main` `6128286`):** `crates/triage-engine` — 25 rute (`router.rs:21-72`), `ErrorEnvelope` + 33 kode (`error.rs:56`, `models.rs:24-41`), SSE encoder (`sse.rs`)
- **Branch:** `feat/opendesign-web-portal` (base `6128286`). Tanpa push, tanpa merge ke `main`.
- **Gate fase:** Phase 1–3 (Spec + Plan + Checklist) **selesai dokumennya**; implementasi menunggu audit & persetujuan AGY.

---

## 1. Goal & Architecture

Pada akhir Task 8, satu proses `triage-api` melayani **API + UI** di origin yang sama:

```text
┌──────────────────────────── browser (intranet) ────────────────────────────┐
│  /app/login   /app/triage/:id   /app/admin/{documents,assets,gaps,audit}     │
│  React 19 + TS strict, CSS Modules + tokens, font lokal (0 CDN)            │
│  token → memori modul (D1) · AuthenticatedImage → blob URL (revoke wajib)   │
└───────────────┬────────────────────────────────────────────┬───────────────┘
                │ fetch same-origin (Bearer)                 │ fetch POST + ReadableStream
                ▼                                            ▼
      /api/v1/*  (JSON, 25 rute, ErrorEnvelope)     /api/v1/sessions/{id}/messages (SSE)
                └──────────────► axum Router (crates/triage-engine) ◄──────────┘
                                   ├── ServeDir /app/**  ← web/dist  (Task 0, D5)
                                   └── CSP + nosniff + DENY + no-referrer
```

**Yang harus benar sejak Task 0:** UI tidak boleh punya jalur sendiri ke data. Tidak ada `fetch` absolut, tidak ada CORS, tidak ada proxy produksi, tidak ada `localStorage`.

---

## 2. Dependency Graph

```text
Task 0 (Rust /app mount + CSP + cache + test traversal)
  └── Task 1 (scaffold web/: pnpm, Vite, TS strict, ESLint, Vitest, tokens, shell kosong)
        └── Task 2 (api client + auth store + SSE parser + AuthenticatedImage)
              └── Task 3 (login + guard + app shell + nav peran)  ── Checkpoint 1
                    ├── Task 4 (workspace triage: sidebar, empty state, stage/slots, composer, paste log, SSE)
                    │     └── Task 5 (markdown aman, CodeBlock+Copy+advisory, citations, lightbox, NoSopMatch, handover)
                    ├── Task 6 (admin documents + assets review)
                    │     └── Task 7 (admin gaps + audit + verify chain)
                    └────────────► Task 8 (final gate: offline proof, a11y, E2E live, gitleaks, init.sh) ── Checkpoint 2
```

Tasks 6 dan 7 bergantung pada Task 2/3 (client + shell), **bukan** pada Task 4/5 — boleh dikerjakan paralel oleh dua worker setelah Task 3, dengan kepemilikan berkas terpisah (`src/features/admin/documents|assets` vs `gaps|audit`).

---

## 3. Global Constraints & Risk Mitigations

1. **Nol perubahan Rust di luar Task 0.** Task 1–8 hanya menulis `web/` (+ baris `.gitignore` yang disetujui pada Task 1).
2. **Kontrak data tidak boleh ditafsirkan ulang.** Nama field = `models.rs`. Bila UI butuh field yang tidak ada, itu **amandemen backend**, bukan penambahan field di tipe TypeScript.
3. **Tidak ada angka ajaib di UI.** Batas 16 KiB / 200 KiB / 1 MiB diambil dari konstanta yang didokumentasikan di `src/lib/api/limits.ts` dengan komentar merujuk `sessions.rs:46-47` dan `router.rs:15`.
4. **Tidak ada inline style** (CSP `style-src 'self'`). Gate ESLint wajib aktif sejak Task 1, bukan ditambahkan belakangan.
5. **Tidak ada pengganti diam-diam** untuk endpoint yang gagal: setiap kegagalan dirender apa adanya + `request_id`.
6. **Mitigasi risiko** `R1–R6` mengikuti spec §6.5. Yang paling mungkin menggigit lebih dulu: `R1` (registry npm) pada Task 1 dan `R3` (`Cargo.lock` kotor) pada Task 0.
7. **Stop rule:** dua kegagalan berturut-turut dengan cara yang sama = berhenti, tulis diagnosis, jangan variasi ketiga.

---

## 4. Task Breakdown (TDD Vertical Slices)

### Task 0: Static Portal Mount di `triage-engine` (`/app`, CSP, cache, traversal) — Size: S, ~8 files

**Files:** `Cargo.toml` (workspace: daftarkan `tower-http`); `crates/triage-engine/Cargo.toml`; `crates/triage-engine/src/api/static_portal.rs` (baru); `src/api/state.rs`; `src/api/router.rs`; `src/api/mod.rs`; `tests/portal_static_test.rs` (baru); `Cargo.lock` (hasil VM).

**Langkah (RED → GREEN):**
1. **RED:** tulis `tests/portal_static_test.rs` dengan 7 kasus spec §6.4. Semua gagal (belum ada `with_portal_static_dir`, belum ada rute `/app`).
2. Daftarkan dependensi: workspace `tower-http = { version = "0.6.11", features = ["fs"] }` + `tower-http.workspace = true` di crate. `0.6.11` sudah ada di `Cargo.lock:4370-4386` sebagai transitif; fitur `fs` menambah `http-range-header` → lockfile berubah (R2).
3. `static_portal.rs`: bangun `ServeDir::new(dir).append_index_html_on_directories(true).fallback(ServeFile::new(dir.join("index.html")))` + layer header (CSP §2.3 spec, `Cache-Control` per jenis berkas). Ekspos sebagai `pub fn portal_router(dir: &Path) -> Router`.
4. `ApiState`: field `portal_static_dir: Option<PathBuf>` (default `None` di `ApiState::new`) + `with_portal_static_dir()`. Semua konstruksi test lama tetap valid.
5. `router(state)`: tambahkan `.nest("/app", portal_router(dir))` **hanya** bila `Some`, **sebelum** `.with_state(state)`. Jangan mengubah rute API.
6. `api/mod.rs::run_api()`: teruskan `config.portal_static_dir.clone()` ke `ApiState`.
7. **GREEN:** 7 kasus lulus; `GET /app` = 404 saat `None` (tidak ada regresi).

**Verify (VM, tanpa MSVC lokal):**
```powershell
powershell -ExecutionPolicy Bypass -File ./scripts/vm-cargo.ps1 -PullLock -CargoCmd "cargo fmt --all -- --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test -p triage-engine --test portal_static_test && cargo test -p triage-engine"
```

**Exit:** CSP terpasang hanya di `/app/**`; traversal 404; 0 test lama berubah perilaku; `Cargo.lock` di-commit bersama task ini.

---

### Task 1: Scaffold `web/` (pnpm, Vite, TS strict, ESLint, Vitest, tokens, shell kosong) — Size: M, ~16 files

**Files:** `.gitignore` (+ `web/node_modules/`, `web/dist/`, `web/coverage/`, `web/test-results/`, `web/playwright-report/`); `web/package.json`; `web/pnpm-lock.yaml`; `web/tsconfig.json`; `web/tsconfig.node.json`; `web/vite.config.ts`; `web/eslint.config.js`; `web/index.html`; `web/playwright.config.ts`; `web/scripts/check-offline-bundle.mjs`; `web/src/main.tsx`; `web/src/app/App.tsx`; `web/src/styles/tokens.css`; `web/src/styles/global.css`; `web/public/fonts/*` (woff2 + OFL); `web/README.md`.

**Langkah:**
1. `pnpm init` + pasang dependensi spec §2.1; kunci lockfile; `pnpm install --frozen-lockfile` harus lulus dari kondisi bersih.
2. `tsconfig` `strict: true` + `noUncheckedIndexedAccess` + `exactOptionalPropertyTypes`; `vite.config.ts`: `server.host="127.0.0.1"`, `server.proxy["/api"]={target:"http://127.0.0.1:8080",changeOrigin:false}`, `build.target="es2022"`, `test.coverage.thresholds` 80% + `include: ["src/lib/**","src/features/**"]`.
3. `eslint.config.js`: `@typescript-eslint` strict + aturan wajib sejak awal —
   - `no-restricted-globals`: `localStorage`, `sessionStorage`, `indexedDB`;
   - `no-restricted-syntax`: `JSXAttribute[name.name='style']` (CSP) dan `JSXAttribute[name.name='dangerouslySetInnerHTML']`;
   - `jsx-a11y` recommended.
4. `tokens.css` = tabel token spec §4.2 **apa adanya** (termasuk blok `html[data-theme="dark"]`); `global.css` = reset ringan, `body` tanpa `overflow-x`, fokus `:focus-visible` dengan `outline` token.
5. `index.html`: `<html lang="id" data-theme="light">`, `<meta name="color-scheme">`, **nol** `<link rel="preconnect">`/`<script src="http...">`.
6. Font: sediakan woff2 Inter + JetBrains Mono, simpan di `public/fonts/` + `LICENSE-OFL.txt`; `@font-face` lokal dengan `font-display: swap`. Catat asal berkas di `web/README.md`.
7. `App.tsx` (sementara): shell dengan `<header>`, `<nav>` kosong, `<main>` "Portal siap" — cukup untuk smoke.
8. `check-offline-bundle.mjs`: pindai `dist/**` untuk `https?://` dengan allowlist namespace spec §6.3 butir 2; exit 1 bila ada temuan lain.

**Verify:**
```bash
cd web
pnpm install --frozen-lockfile
pnpm run typecheck && pnpm run lint
pnpm run test -- --run
pnpm run build && node scripts/check-offline-bundle.mjs
```

**Exit:** build menghasilkan `dist/index.html` tanpa URL eksternal; ESLint 0 warning; tidak ada `style=`/`dangerouslySetInnerHTML` di `src/`; `.gitignore` menutup `node_modules`/`dist`/`coverage`.

---

### Task 2: Typed API Client, Auth Store (memory-only), SSE Parser & `AuthenticatedImage` — Size: L, ~11 files

**Files:** `web/src/lib/api/{types.ts,client.ts,auth.ts,sessions.ts,admin.ts,assets.ts,limits.ts}`; `web/src/lib/auth/{store.ts,token-lifecycle.ts}`; `web/src/lib/sse.ts`; `web/src/components/AuthenticatedImage.tsx`; test: `client.test.ts`, `sse.test.ts`, `store.test.ts`, `AuthenticatedImage.test.tsx`.

**Langkah (RED → GREEN):**
1. `types.ts`: mirror **persis** DTO spec §5.1 (21 tipe + union `SseEvent`). Tanpa field tambahan, tanpa `any`.
2. `client.ts`: `request<T>()` — base relatif, header Bearer, parse `ErrorEnvelope` → `ApiError { status, code, message, requestId, details }`; non-JSON → `ApiError` sintetis tanpa kebocoran body; `signal` diteruskan.
3. `token-lifecycle.ts` + `store.ts`: token di closure modul; `getAccessToken()`, `setSession()`, `clear()`, `subscribe()`; **refresh mutex** (satu promise in-flight, 401 beruntun menunggu yang sama, maksimal satu retry). Test: 3 request 401 serentak → 1 `/auth/refresh`.
4. `sse.ts`: `postMessageStream(sessionId, body, { signal, onEvent })` — `fetch` POST, cek `res.ok`, `res.body.getReader()`, buffer sampai pemisah event (baris kosong ganda), dukung `data:` ganda, abaikan baris komentar berawalan titik dua, hentikan pada `done`, laporkan `onEnd({sawDone})`. Test: chunk terpotong di tengah blok `data:`; `error` lalu `done{partial:true}`; EOF tanpa `done`.
5. `AuthenticatedImage.tsx`: props `{ src, alt, onStatus? }` → `fetch` Bearer → `blob` → `createObjectURL` → `<img>`; cleanup `revokeObjectURL`; abort saat unmount; state `loading|ready|error`. Test: hitung `createObjectURL` vs `revokeObjectURL` setelah unmount & ganti `src`; tegaskan tidak ada `token=` di URL.
6. `limits.ts`: `MESSAGE_MAX_BYTES = 16*1024`, `LOG_PASTE_MAX_BYTES = 200*1024`, komentar merujuk `sessions.rs:46-47`.

**Verify:** `pnpm run test -- --run src/lib src/components` + coverage `src/lib` ≥ 80% + typecheck + lint.

**Exit:** nol akses storage persisten (dijaga ESLint); parser SSE lulus semua kasus tepi; `AuthenticatedImage` tidak pernah memakai `<img src="/api/...">` langsung.

---

### Task 3: Login Kantor + Protected Routes + App Shell + Nav Peran — Size: M, ~9 files

**Files:** `web/src/app/{router.tsx,RequireAuth.tsx,RequireRole.tsx,AppShell.tsx,NotFoundPage.tsx}`; `web/src/features/auth/LoginPage.tsx` (+ `LoginPage.module.css`); `web/src/components/{ErrorBanner.tsx,RequestIdTag.tsx}`; test `LoginPage.test.tsx`, `router.test.tsx`.

**Langkah:**
1. Router `createBrowserRouter` dengan `basename="/app"` — **wajib**, karena server me-mount UI di `/app` (Task 0) sedangkan dev server memakai `base: "/app/"`.
2. `LoginPage`: form aksesibel (label nyata, `autocomplete="username"`/`"current-password"`), fokus awal, Enter submit; tangani `401/423/429/503` sesuai spec §3.2 (hitung-mundur 423 dari `details.locked_until`, 429 dari `details.retry_after_secs`).
3. `RequireAuth`: tanpa token → `/app/login?next=<path>`; `RequireRole`: `admin_sop` only; `user_kantor` → halaman "Akses ditolak" (bukan redirect diam-diam).
4. `AppShell`: skip-link "Lewati ke konten", header (nama user, peran, tombol Keluar), nav kondisional, `<main id="main">`. Logout: `POST /auth/logout` (best-effort) → `clear()`.
5. Test: login sukses `user_kantor` → `/app/triage`; `admin_sop` → `/app/admin/documents` **dan** nav admin tampil; `user_kantor` tidak melihat nav admin; `403` dirender sebagai halaman, bukan crash.

**Verify:** `pnpm run test -- --run src/app src/features/auth` + lint + typecheck.
**Exit (Checkpoint 1):** UI termuat di bawah CSP tanpa pelanggaran; login nyata berhasil terhadap `triage-api` lokal; **nol** request lintas origin.

---

### Task 4: Workspace Triage Inti — Size: L, ~13 files

**Files:** `web/src/features/triage/{TriagePage.tsx,SessionSidebar.tsx,GuidedEmptyState.tsx,StageProgress.tsx,SlotTracker.tsx,MessageList.tsx,Composer.tsx,PasteLogDrawer.tsx,RefusalNotice.tsx,useSessionStream.ts}` + CSS Modules; test per komponen + `useSessionStream.test.tsx`.

**Langkah:**
1. `SessionSidebar`: `GET /sessions` dengan filter `include_closed`, tombol *Muat lagi* via `next_cursor`, tombol **Sesi baru** (dialog batas 3 saat `429 SESSION_LIMIT`), tombol **Tutup sesi** (idempoten, tampilkan `already_closed`).
2. `GuidedEmptyState`: 4 chip segmen + 3 contoh gejala per segmen (statis); klik → `POST /sessions {segment}` → navigasi.
3. `useSessionStream`: state mesin `idle → sending → streaming → done|error|aborted`; memanggil `postMessageStream`; memperbarui `stage`/`slots`/`citations`/`notice` dari event; pada `error` menyimpan `{code, message, requestId}`; pada EOF tanpa `done` menandai `partial`.
4. `Composer` + `PasteLogDrawer`: batas byte (UTF-8, bukan jumlah karakter — pakai `TextEncoder`), penghitung sisa, badge scrub, tombol Batalkan → `abort()`.
5. `StageProgress`: 4 langkah dari `stage`; badge Fast Path; `aria-current="step"`; tanpa animasi bila `prefers-reduced-motion`.
6. `SlotTracker`: `missing[]` → chip kekurangan; nilai tak dikenal dirender apa adanya.
7. `MessageList`: `role="log"`, `aria-live="polite"` pada balasan terakhir; teks pengguna selalu teks biasa.
8. `RefusalNotice`: `ZERO_DB_REFUSAL`/`INJECTION_REFUSED` → kartu peringatan dengan bahasa tegas, bukan toast.
9. Test integrasi (MSW): urutan `stage→slots→token→citations→done`; `409 TURN_IN_FLIGHT`; `413`; `422 LOOP_BUDGET_EXHAUSTED`; abort di tengah stream.

**Verify:** `pnpm run test -- --run src/features/triage` + coverage ≥ 80% untuk `src/features/triage` + lint.
**Exit:** alur INTERVIEW → VERDICT dapat diselesaikan di UI terhadap server nyata; tidak ada auto-retry pada 409.

---

### Task 5: Render Aman, Blok Kode Advisory, Sitasi, Lightbox, `NoSopMatch` & Handover — Size: M, ~10 files

**Files:** `web/src/components/{Markdown.tsx,CodeBlock.tsx,CitationCard.tsx,Lightbox.tsx,GapBanner.tsx}`; `web/src/features/triage/HandoverModal.tsx`; test `Markdown.test.tsx`, `CodeBlock.test.tsx`, `CitationCard.test.tsx`, `HandoverModal.test.tsx`.

**Langkah:**
1. `Markdown`: `react-markdown` + `remark-gfm` **tanpa** `rehype-raw`; `urlTransform` allowlist; `components.code` → `CodeBlock`; tautan eksternal `rel="noopener noreferrer" target="_blank"`, hanya untuk `http(s)`.
2. `CodeBlock`: `<pre><code>` + label bahasa + **Copy** + banner advisory tetap. Uji negatif: tidak ada `onClick` yang mengeksekusi/`fetch` dari blok.
3. `CitationCard`: `source_filename`, `section_heading`, `segment`, `doc_version`, hash dipotong; thumbnail via `AuthenticatedImage` **hanya** untuk `asset_ids` yang ada di hit; klik → `Lightbox`.
4. `Lightbox`: `<dialog>` + `showModal()`, `Esc`, fokus kembali ke pemicu, `aria-label` dari `caption`.
5. `GapBanner`: status `NoSopMatch` → pesan jujur "dicatat sebagai SOP-Gap"; nol langkah rekaan.
6. `HandoverModal`: aktif hanya saat `stage==="VERDICT"`; `POST /handover`; render aman; **Copy Markdown** = teks mentah; `409` → nonaktifkan + segarkan detail.
7. Test XSS: HTML mentah, tautan `javascript:`, dan event handler di dalam konten → tidak ada eksekusi/atribut berbahaya.

**Verify:** `pnpm run test -- --run src/components src/features/triage && pnpm exec playwright test --grep "markdown|xss|handover"`.
**Exit:** nol `dangerouslySetInnerHTML` di `src/`; copy bekerja tanpa Clipboard API (fallback diuji).

---

### Task 6: Panel Admin — Dokumen SOP & Antrean Review Aset — Size: M, ~9 files

**Files:** `web/src/features/admin/documents/{DocumentsPage.tsx,SimilarDocsDialog.tsx,ArchiveDialog.tsx}`; `web/src/features/admin/assets/{AssetsPage.tsx,ReviewDialog.tsx,ReviewStatusBadge.tsx}`; `web/src/lib/api/{admin,assets}.ts` (perluasan); test `DocumentsPage.test.tsx`, `AssetsPage.test.tsx`.

**Langkah:**
1. `DocumentsPage`: tabel + filter `segment`/`source_type`/`q`/`include_archived`, paginasi `cursor`; kolom sesuai `DocumentSummaryDto`.
2. `SimilarDocsDialog`: `GET /admin/documents/similar?title=&segment=&limit=5`; tampilkan `score` + `doc_version`; nol aksi tulis.
3. Konsistensi: tombol per baris → `GET /admin/documents/{doc_id}/consistency`; `consistent=false` → badge merah + teks saran re-ingest (tanpa aksi).
4. `ArchiveDialog`: konfirmasi menyebut `source_filename` + `active_version`; `POST .../archive`; ringkasan `points_deactivated`.
5. `AssetsPage`: filter `review_status` (default `pending_review`); pratinjau via `AuthenticatedImage` **dengan** pembacaan `X-Review-Status`.
6. `ReviewDialog`: `decision` (`approve`/`reject`) + `note` wajib saat reject (validasi klien); `POST .../review`; `409 REVIEW_CONFLICT` → pesan + refresh baris.
7. **Catatan teknis:** `AuthenticatedImage` memakai `fetch` sehingga header respons tersedia; jangan menurunkan ke `<img src>` demi header itu. Bila `X-Review-Status` tidak terbaca (mis. cache), badge memakai `review_status` dari baris tabel.

**Verify:** `pnpm run test -- --run src/features/admin/documents src/features/admin/assets`.
**Exit:** `user_kantor` tidak dapat membuka kedua halaman (guard + `403`); approve/reject memperbarui baris tanpa memuat ulang seluruh tabel.

---

### Task 7: Panel Admin — SOP-Gap Backlog & Audit Log + Verifikasi Rantai — Size: M, ~7 files

**Files:** `web/src/features/admin/gaps/{GapsPage.tsx,GapStatusSelect.tsx}`; `web/src/features/admin/audit/{AuditPage.tsx,AuditDetailDrawer.tsx,VerifyChainButton.tsx}`; test `GapsPage.test.tsx`, `AuditPage.test.tsx`.

**Langkah:**
1. `GapsPage`: tabel `GET /admin/gaps?status=&segment=&limit=&cursor=`; ubah status via `PATCH /admin/gaps/{gap_id}`; transisi eksplisit `open → in_progress → resolved|dismissed`; `404 GAP_NOT_FOUND` → hapus baris + banner.
2. `AuditPage`: tabel `GET /admin/audit?from_seq=&to_seq=&limit=&cursor=` (**hanya empat parameter** — K4); kolom sesuai `AuditRecordDto`; `payload` di drawer sebagai JSON read-only dalam `<pre>`, hash penuh via tooltip.
3. `VerifyChainButton`: `GET /admin/audit/verify`; sukses + `first_broken_seq===null` → banner hijau `checked` + `head_hash`; `first_broken_seq` terisi **atau** `500 AUDIT_CHAIN_BROKEN` → banner merah + `seq` + `request_id`; tidak ada tombol perbaikan.
4. Test: `from_seq`/`to_seq` divalidasi klien (bilangan bulat ≥ 0); `500` dirender sebagai kondisi terduga (bukan unhandled rejection).

**Verify:** `pnpm run test -- --run src/features/admin/gaps src/features/admin/audit` + lint + typecheck.
**Exit:** kedua halaman selesai; nol filter yang tidak ada di kontrak.

---

### Task 8: Final Gate — Offline Proof, A11y, E2E Live, DoD — Size: M, ~6 files

**Files:** `web/e2e/{login-triage.spec.ts,admin.spec.ts,offline-and-a11y.spec.ts}`; `web/playwright.config.ts` (final); `web/README.md` (cara jalan); `tasks/todo-opendesign-web-portal.md` (isi bukti); `progress.md` + `feature_list.json` (**hanya** bila AGY mengizinkan pembaruan state).

**Langkah:**
1. Jalankan `triage-api` lokal dengan `TRIAGE_PORTAL_STATIC_DIR=<absolut>/web/dist`; siapkan user uji `admin_sop` + `user_kantor` lewat SQL fixture di DB uji (pola `tests/triage_live_test.rs:195-205`), **bukan** produksi (R6).
2. E2E 1: login `user_kantor` → buat sesi EBIS → kirim pesan → selesaikan hingga VERDICT → handover → Copy.
3. E2E 2: login `admin_sop` → review satu aset `pending_review` → verifikasi rantai audit → tampilkan banner.
4. E2E 3: `page.on("request")` menolak seluruh host non-origin; `@axe-core/playwright` pada 5 halaman (0 serious/critical); cek 390 px & 320 px tanpa `scrollWidth > clientWidth`; keyboard-only menyelesaikan login + kirim pesan.
5. Jalankan seluruh gate spec §6.2 + `gitleaks` + `./init.sh`.
6. Tulis bukti (perintah + keluaran) ke `tasks/todo-opendesign-web-portal.md`; tanpa bukti, task tetap `[ ]`.

**Verify:**
```bash
cd web && pnpm install --frozen-lockfile && pnpm run typecheck && pnpm run lint && pnpm run test -- --run && pnpm run build && node scripts/check-offline-bundle.mjs && pnpm exec playwright test
gitleaks detect --source . --redact --no-banner
./init.sh
```
```powershell
powershell -ExecutionPolicy Bypass -File ./scripts/vm-cargo.ps1 -CargoCmd "cargo fmt --all -- --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace && cargo llvm-cov --workspace --fail-under-lines 80"
```

**Exit (Checkpoint 2):** DoD §6 tercapai dengan bukti terekam; `gitleaks` 0; repo dapat dijalankan ulang dari `init.sh`.

---

## 5. Estimasi Ukuran & Risiko

| Task | Ukuran | Berkas | Risiko utama |
| :--- | :--- | :---: | :--- |
| 0 | S | ~8 | `Cargo.lock` kotor (R3), VM `--PullLock` (R2) |
| 1 | M | ~16 | registry npm (R1), font lokal & lisensi |
| 2 | L | ~11 | mutex refresh, parser SSE tepi |
| 3 | M | ~9 | `basename="/app"` vs dev server |
| 4 | L | ~13 | batas byte UTF-8 vs karakter; abort |
| 5 | M | ~10 | XSS markdown; CSP & inline style |
| 6 | M | ~9 | `X-Review-Status` lewat `AuthenticatedImage` |
| 7 | M | ~7 | `500 AUDIT_CHAIN_BROKEN` sebagai kondisi normal |
| 8 | M | ~6 | user uji (R6), E2E live butuh DB + model |

**Total perkiraan:** ~34 berkas baru di `web/`, ~8 berkas Rust/Cargo tersentuh (hanya Task 0; 5 di antaranya berkas Rust).

---

## 6. Definisi Selesai (DoD)

1. **Kontrak:** seluruh 25 rute dipetakan; tidak ada field DTO yang dikarang; tidak ada filter query di luar kontrak.
2. **Keamanan:** nol token di storage; nol `?token=`; CSP aktif; nol `dangerouslySetInnerHTML`; nol inline style; `revokeObjectURL` seimbang.
3. **Advisory-only:** nol kontrol eksekusi; banner pada setiap blok kode.
4. **Aksesibilitas & responsif:** axe 0 serious/critical; keyboard-only lulus; 390/320 px tanpa overflow.
5. **Offline:** 0 request lintas origin (bukti runtime) + `check-offline-bundle.mjs` lulus.
6. **Gate:** `tsc`, `eslint --max-warnings=0`, Vitest ≥ 80% (`src/lib`, `src/features`), `vite build`, Playwright, `cargo fmt/clippy/test` (VM), `cargo llvm-cov ≥ 80%`, `gitleaks` 0, `init.sh` PASS.
7. **Bukti tercatat:** perintah + keluaran di `tasks/todo-opendesign-web-portal.md`; tanpa itu status tetap "belum".

**Yang tidak boleh dilakukan untuk mencapai hijau:** menurunkan ambang coverage, menambah `eslint-disable`/`@ts-ignore`, menghapus test yang gagal, memindahkan logika ke komponen presentasional agar tak terukur, atau melemahkan CSP.
