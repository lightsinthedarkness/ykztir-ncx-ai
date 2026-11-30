# Standalone OpenDesign Intranet Web Portal (`web/`) — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: `incremental-implementation` + `test-driven-development` (RED → GREEN → REFACTOR) + `verification-before-completion`. Setiap task wajib lulus gate-nya sendiri sebelum task berikutnya dibuka. Jangan menggabungkan dua task dalam satu commit.

- **Module ID:** `opendesign-web-portal` (`F4-opendesign-web-portal`)
- **Approved Spec:** [spec/SPEC-opendesign-web-portal.md](../spec/SPEC-opendesign-web-portal.md) *(v2 — menutup 4 Critical + 5 Important + 8 Minor audit AGY; K1–K8 & kamus wire §0.2)*
- **Task Checklist:** [tasks/todo-opendesign-web-portal.md](todo-opendesign-web-portal.md)
- **Quality Contract:** [CONSTRAINTS.md](../CONSTRAINTS.md)
- **Upstream (DONE, `main` `da5c914`):** `crates/triage-engine` — 25 rute (`router.rs:21-72`), `ErrorEnvelope` + 33 kode (`error.rs:56`, `models.rs:24-41`), SSE encoder (`sse.rs`)
- **Branch:** `feat/opendesign-web-portal` (`7181a79`, rebase bersih di atas `main` `da5c914`). Tanpa push, tanpa merge ke `main`.
- **Gate fase:** Phase 1–3 revisi v2 **selesai dokumennya**; implementasi (Task 0) menunggu persetujuan **G1** dari AGY.

---

## 1. Goal & Architecture

Pada akhir Task 8, satu proses `triage-api` melayani **API + UI** di origin yang sama:

```text
┌──────────────────────────── browser (intranet) ────────────────────────────┐
│  /app/login   /app/triage/:id   /app/admin/{documents,assets,gaps,audit}     │
│  React 19 + TS strict, CSS Modules + tokens, font lokal (0 CDN)            │
│  token → memori modul (D1) · authFetch → satu refresh mutex (D9)            │
└───────────────┬────────────────────────────────────────────┬───────────────┘
                │ authFetch GET/POST (Bearer)                 │ authFetch POST + ReadableStream
                ▼                                            ▼
      /api/v1/*  (JSON, 25 rute, ErrorEnvelope)     /api/v1/sessions/{id}/messages (SSE)
                └──────────────► axum Router (crates/triage-engine) ◄──────────┘
                                   ├── handler /app/**  ← web/dist  (Task 0, D5: S1–S5)
                                   └── CSP + nosniff + DENY + no-referrer
```

**Yang harus benar sejak Task 0:** UI tidak punya jalur sendiri ke data. Tidak ada `fetch` absolut, tidak ada CORS, tidak ada proxy produksi, tidak ada `localStorage`.

---

## 2. Dependency Graph

```text
Task 0 (Rust /app handler: S1–S5, CSP, cache, 10 test termasuk symlink & stale-chunk)
  └── Task 1 (scaffold web/: pnpm, Vite base /app/, TS strict, ESLint, Vitest, tokens, shell)
        └── Task 2 (authFetch + cleanup-registry + SSE parser + AuthenticatedImage)
              └── Task 3 (login + safeNext + guard + app shell + nav peran)  ── Checkpoint 1
                    ├── Task 4 (workspace triage + wire-literals test + SSE 2 kelas error)
                    │     └── Task 5 (markdown aman, pre→CodeBlock, citations 2 bentuk, lightbox, handover)
                    ├── Task 6 (admin documents + assets review: decision approved/rejected)
                    │     └── Task 7 (admin gaps: triaged + audit: 500 details, from_seq >= 1)
                    └────────────► Task 8 (final gate: VM bridge, offline runtime, a11y, gitleaks) ── Checkpoint 2
```

Task 6 dan 7 boleh paralel setelah Task 3 (kepemilikan berkas terpisah). Task 5 **tidak** bergantung pada Playwright.

---

## 3. Global Constraints

1. **Nol perubahan Rust di luar Task 0.** Task 1–8 hanya menulis `web/` (+ `.gitignore` pada Task 1).
2. **Wire literal §0.2 spec mengikat.** `triaged`, `approved`/`rejected`, `no_sop_match`, `sop`/`domain_pack`, `EBIS`… Tidak ada normalisasi di klien.
3. **Tidak ada angka ajaib.** 16 KiB / 200 KiB / 1 MiB dari konstanta di `src/lib/api/limits.ts` dengan komentar merujuk `sessions.rs:46-47`, `router.rs:15`.
4. **Tidak ada inline style** (CSP `style-src 'self'`). ESLint aktif sejak Task 1.
5. **Satu jalur jaringan:** `authFetch` (D9). Tidak ada `fetch` langsung di komponen.
6. **Tidak ada pengganti diam-diam** untuk endpoint gagal: render apa adanya + `request_id`.
7. **Stop rule:** dua kegagalan berturut-turut dengan cara yang sama = berhenti, tulis diagnosis.

---

## 4. Task Breakdown (TDD Vertical Slices)

### Task 0: Handler Static Portal di `triage-engine` (S1–S5) — Size: S, ~8 files

**Files:** `Cargo.toml` (workspace: `tower-http`); `crates/triage-engine/Cargo.toml`; `crates/triage-engine/src/api/static_portal.rs` (baru); `src/api/state.rs`; `src/api/router.rs`; `src/api/mod.rs`; `tests/portal_static_test.rs` (baru); `Cargo.lock`.

**Langkah (RED → GREEN):**
1. **RED:** tulis **10 kasus** spec §6.4 — termasuk **symlink escape**, **stale chunk 404**, probe traversal (backslash/NUL/`:`), `index.html` hilang tanpa panic.
2. Dependensi: `tower-http = { version = "0.6.11", features = ["fs"] }` di workspace + crate. Fitur `fs` menambah `http-range-header` → lockfile berubah (R2).
3. `static_portal.rs`: handler sendiri, **bukan** `ServeDir` mentah. Urutan wajib: **S1** pre-check path (tolak `..`, `%2e`, `U+005C`, `U+0000`, `:` → 404 `no-store`) → **S2** `tokio::fs::canonicalize` + `starts_with(root)` + `is_file()` → **S3** fallback `index.html` hanya untuk path navigasi tanpa ekstensi (path `/app/assets/*` atau ber-ekstensi statis yang hilang = 404, **tidak pernah** HTML) → **S4** `immutable` hanya bila 200 + `/app/assets/` + Content-Type bukan `text/html` → **S5** tidak panic saat direktori/`index.html` hilang.
4. `ApiState`: field `portal_static_dir: Option<PathBuf>` (default `None`) + `with_portal_static_dir()`.
5. `router(state)`: pasang `/app` **hanya** bila `Some`, sebelum `.with_state(state)`; rute API tidak berubah.
6. `api/mod.rs::run_api()`: teruskan `config.portal_static_dir.clone()`.
7. **GREEN:** 10 kasus lulus; `None` → `/app` 404 (tanpa regresi).

**Verify (VM):**
```powershell
powershell -ExecutionPolicy Bypass -File ./scripts/vm-cargo.ps1 -PullLock -CargoCmd "cargo fmt --all -- --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test -p triage-engine --test portal_static_test && cargo test -p triage-engine && cargo tree -i openssl-sys && cargo test zero_db_policy"
```

**Exit:** CSP hanya `/app/**`; symlink & stale-chunk & traversal → 404 `no-store`; 0 test lama berubah; `Cargo.lock` di-commit bersama task ini.

---

### Task 1: Scaffold `web/` (base `/app/`, TS strict, ESLint, Vitest, tokens) — Size: M, ~16 files

**Files:** `.gitignore` (+ `web/node_modules/`, `web/dist/`, `web/coverage/`, `web/test-results/`, `web/playwright-report/`); `web/package.json`; `web/pnpm-lock.yaml`; `web/tsconfig.json`; `web/tsconfig.node.json`; `web/vite.config.ts`; `web/eslint.config.js`; `web/index.html`; `web/playwright.config.ts`; `web/scripts/check-offline-bundle.mjs`; `web/src/main.tsx`; `web/src/app/App.tsx`; `web/src/styles/tokens.css`; `web/src/styles/global.css`; `web/src/assets/fonts/*` (woff2 + OFL); `web/README.md`.

**Langkah:**
1. `pnpm init` + dependensi spec §2.1; `pnpm install --frozen-lockfile` lulus dari kondisi bersih.
2. `vite.config.ts`: **`base: "/app/"`**, `server.host="127.0.0.1"`, `server.proxy["/api"]={target:"http://127.0.0.1:8080",changeOrigin:false}`, `build.target="es2022"`, `test.coverage.provider="v8"`, `thresholds` 80% + `perFile: true`, `include: ["src/lib/**","src/features/**","src/components/**"]`, `exclude: ["src/lib/api/types.ts","**/*.d.ts","src/main.tsx"]`.
3. `package.json` skrip: `typecheck`, `lint`, **`test` = `vitest run`** (cepat, tanpa ambang), **`test:cov` = `vitest run --coverage`** (gate penuh), `build`, `e2e`. Menjalankan ambang saat memfilter satu berkas dilarang.
4. `eslint.config.js`: `@typescript-eslint` strict + `no-restricted-globals` (`localStorage`, `sessionStorage`, `indexedDB`) + `no-restricted-syntax` untuk `JSXAttribute[name.name='style']` dan `dangerouslySetInnerHTML` + `jsx-a11y`.
5. `tokens.css` = token spec §4.2 **v2 apa adanya** — termasuk `--border-control` dan `--text-muted` `#525D70`, `--stage-interview` `#4A5568`; blok `html[data-theme="dark"]`.
6. `index.html`: `<html lang="id" data-theme="light">`, nol preconnect/script eksternal.
7. Font: woff2 di `src/assets/fonts/` + `LICENSE-OFL.txt`, **diimpor** dari CSS modul/global agar Vite mem-hash ke `/app/assets/*` (bukan `public/fonts/`). Catat asal di `README.md`.
8. `check-offline-bundle.mjs`: dua kelas — `.html`/`.css` tanpa `https?://` (kecuali namespace W3C); `.js` allowlist `https://react.dev/errors/` saja.
9. `App.tsx` sementara: shell `<header>/<nav>/<main>` — cukup untuk smoke.

**Verify:** `cd web && pnpm install --frozen-lockfile && pnpm run typecheck && pnpm run lint && pnpm run test && pnpm run build && node scripts/check-offline-bundle.mjs`.
**Exit:** `dist/index.html` ada, aset ber-hash di `/app/assets/`, ESLint 0 warning, nol `style=`/`dangerouslySetInnerHTML`.

---

### Task 2: `authFetch`, Cleanup Registry, SSE Parser & `AuthenticatedImage` — Size: L, ~12 files

**Files:** `web/src/lib/api/{authFetch.ts,client.ts,types.ts,auth.ts,sessions.ts,admin.ts,assets.ts,limits.ts}`; `web/src/lib/auth/{store.ts,cleanup-registry.ts}`; `web/src/lib/sse.ts`; `web/src/components/AuthenticatedImage.tsx`; test `authFetch.test.ts`, `sse.test.ts`, `AuthenticatedImage.test.tsx`.

**Langkah (RED → GREEN):**
1. `types.ts`: mirror DTO spec §5.1 + **union literal persis kamus §0.2** (`GapStatus`, `ReviewDecision`, `ReviewStatus`, `SourceType`, `Segment`, `VerdictKind`, `CitationsStatus`). Dua tipe `citations` terpisah: `MessageCitations` (envelope) dan `HandoverCitations = CitationHit[]`.
2. `authFetch.ts`: base relatif, header Bearer, `signal` diteruskan, satu **refresh mutex** global, maksimal **satu** retry per request, `ApiError {status, code, message, requestId, details}`, non-JSON → error sintetis.
3. `cleanup-registry.ts`: daftar `AbortController` + `blob:` URL aktif; `clearAll()` meng-`abort()` semua dan meng-`revokeObjectURL` semua; dipanggil pada logout dan `REFRESH_REUSE_DETECTED`.
4. `sse.ts`: `postMessageStream` **wajib memakai `authFetch`** (bukan `fetch` mentah) agar token kedaluwarsa ter-refresh otomatis; buffer sampai pemisah event; dukung `data:` ganda, komentar, `done` terminal, EOF tanpa `done` → `onEnd({sawDone:false})`; **bedakan** non-2xx (JSON `ErrorEnvelope`) dari 200 (stream).
5. `AuthenticatedImage.tsx`: `authFetch` + Bearer → `blob()` → `createObjectURL` (terdaftar di registry) → `<img>`; revoke pada cleanup/ganti/logout; abort saat unmount.
6. Test kunci: 3 request 401 serentak → **1** `/auth/refresh`; SSE 401 → refresh → ulang; `createObjectURL` = `revokeObjectURL` setelah unmount; registry kosong setelah logout; tidak ada `token=` di URL.

**Verify:** `pnpm run test:cov -- src/lib src/components` (gate ≥ 80%) + typecheck + lint.
**Exit:** nol akses storage persisten; nol `fetch` mentah di `src/` (grep gate).

---

### Task 3: Login + `safeNext` + Protected Routes + App Shell — Size: M, ~10 files

**Files:** `web/src/app/{router.tsx,RequireAuth.tsx,RequireRole.tsx,AppShell.tsx,NotFoundPage.tsx}`; `web/src/features/auth/LoginPage.tsx` (+ CSS Module); `web/src/lib/nav/safeNext.ts`; `web/src/components/{ErrorBanner.tsx,RequestIdTag.tsx}`; test `LoginPage.test.tsx`, `safeNext.test.ts`, `router.test.tsx`.

**Langkah:**
1. Router `createBrowserRouter` `basename: "/app"`; `vite` `base: "/app/"` (Task 1).
2. `safeNext(raw)`: hanya `/xxx` satu slash; tolak `//`, `http:`, `https:`, `javascript:`, `data:`, whitespace/control; normalisasi prefix `/app` satu kali → tidak pernah `/app/app/...`; gagal → `/app/triage`.
3. **Redirect pasca-login seragam: semua peran → `safeNext()` atau `/app/triage`** (bukan `/app/admin/documents`).
4. `LoginPage`: label nyata, fokus awal, Enter submit; tangani `401` generik, `423` (`details.locked_until`), `429` (`details.retry_after_secs`), `503`.
5. `RequireAuth`/`RequireRole`: tanpa token → `/app/login?next=`; `user_kantor` di `/app/admin/*` → halaman "Akses ditolak".
6. `AppShell`: skip-link, header (user, peran, Keluar), nav kondisional, `<main id="main">`; logout → `POST /auth/logout` best-effort → `clear()` → `cleanupRegistry.clearAll()`.
7. Test: kedua peran mendarat di `/app/triage`; nav admin hanya untuk `admin_sop`; `safeNext` menolak `//evil.com`, `javascript:alert(1)`, `/app/app/triage`.

**Verify:** `pnpm run test:cov -- src/app src/features/auth src/lib/nav`.
**Exit (Checkpoint 1):** UI termuat di bawah CSP tanpa pelanggaran; login nyata (VM) berhasil; 0 request lintas origin.

---

### Task 4: Workspace Triage Inti + Kunci Wire Literal — Size: L, ~14 files

**Files:** `web/src/features/triage/{TriagePage.tsx,SessionSidebar.tsx,GuidedEmptyState.tsx,StageProgress.tsx,SlotTracker.tsx,MessageList.tsx,Composer.tsx,PasteLogDrawer.tsx,RefusalNotice.tsx,useSessionStream.ts}` + CSS Modules; `web/src/lib/api/wire-literals.test.ts`; test komponen + `useSessionStream.test.tsx`.

**Langkah:**
1. **`wire-literals.test.ts`**: setiap konstanta union (§0.2) sama persis dengan string di spec, termasuk `triaged` dan `approved`/`rejected`; uji negatif bahwa `in_progress`/`approve`/`reject` **tidak** ada di union.
2. `SessionSidebar`: `GET /sessions` dengan `include_closed` + `next_cursor`; **Sesi baru** → dialog tutup saat `429 SESSION_LIMIT`; **Tutup** idempoten.
3. Sesi tertutup: deteksi `error.details?.reason === "SESSION_CLOSED"` (bukan substring pesan).
4. `GuidedEmptyState`: 4 chip segmen + contoh gejala statis → `POST /sessions {segment}`.
5. `StageProgress` dari `stage` wire; `verdict_kind` `grounded`/`no_sop_match` → label Indonesia; `SlotTracker` dari `missing[]`.
6. `Composer`: batas **byte UTF-8** (`TextEncoder`), `Enter` kirim / `Shift+Enter` newline; `PasteLogDrawer`: `Enter` = newline, kirim via tombol/`Ctrl+Enter` berlabel; badge scrub.
7. `useSessionStream`: dua kelas kegagalan — non-2xx JSON (punya `details`) vs 200 SSE `event: error` (tanpa `details`); `done` terminal; EOF tanpa `done` → partial + tombol muat ulang.
8. Test MSW: urutan `stage→slots→token→citations→done`; `error→done{partial}` HTTP 200; `409 TURN_IN_FLIGHT`; `413`; abort di tengah stream.

**Verify:** `pnpm run test:cov -- src/features/triage src/lib/api`.
**Exit:** alur INTERVIEW→VERDICT selesai di UI; tidak ada auto-retry 409; 0 normalisasi wire.

---

### Task 5: Render Aman, `pre`→`CodeBlock`, Sitasi 2 Bentuk, Lightbox & Handover — Size: M, ~10 files

**Files:** `web/src/components/{Markdown.tsx,CodeBlock.tsx,CitationCard.tsx,Lightbox.tsx,GapBanner.tsx}`; `web/src/features/triage/HandoverModal.tsx`; test `Markdown.test.tsx`, `CodeBlock.test.tsx`, `CitationCard.test.tsx`, `HandoverModal.test.tsx`.

**Langkah:**
1. `Markdown`: `react-markdown` + `remark-gfm` tanpa `rehype-raw`; **override `pre`** → `CodeBlock`; `code` inline tetap `<code>` ringan (tanpa Copy/banner).
2. `urlTransform`: allowlist `http`/`https`/`mailto`/relatif; **tolak** `//`, `javascript:`, `data:`, whitespace/control.
3. `CodeBlock`: label bahasa + **Copy** (Clipboard API; fallback `<textarea class="sr-only">` + `execCommand`, **tanpa** atribut `style`) + banner advisory tetap.
4. `CitationCard`: terima `CitationHit` (dari event `citations` **dan** dari `HandoverResponse.citations`) — satu tipe, dua pemanggil; thumbnail hanya `asset_ids` pada hit.
5. `Lightbox` `<dialog>` + `Esc` + fokus kembali; `GapBanner` untuk `no_sop_match`.
6. `HandoverModal`: aktif hanya `VERDICT`; `citations` diperlakukan sebagai **array**; `409` → nonaktif + segarkan; Copy Markdown = teks mentah.
7. Test XSS: HTML mentah, `javascript:`, `//evil.com`, event handler → tidak ada eksekusi.

**Verify:** `pnpm run test:cov -- src/components src/features/triage` + `pnpm run lint` + `pnpm run typecheck`. **Tidak ada** perintah Playwright di task ini (file `web/e2e/` belum ada — jebakan v1 dihapus).
**Exit:** nol `dangerouslySetInnerHTML`; inline code tanpa banner; copy bekerja tanpa Clipboard API.

---

### Task 6: Panel Admin — Dokumen SOP & Antrean Review Aset — Size: M, ~9 files

**Files:** `web/src/features/admin/documents/{DocumentsPage.tsx,SimilarDocsDialog.tsx,ArchiveDialog.tsx}`; `web/src/features/admin/assets/{AssetsPage.tsx,ReviewDialog.tsx,ReviewStatusBadge.tsx}`; perluasan `web/src/lib/api/{admin,assets}.ts`; test `DocumentsPage.test.tsx`, `AssetsPage.test.tsx`.

**Langkah:**
1. `DocumentsPage`: filter wire `segment` (`EBIS`…`GENERAL`) / `source_type` (`sop`/`domain_pack`) / `q` / `include_archived`; paginasi `cursor`.
2. `SimilarDocsDialog`: `GET /admin/documents/similar?title=&segment=&limit=5` → `score` + `doc_version`; read-only.
3. Konsistensi: `GET /admin/documents/{doc_id}/consistency`; `consistent=false` → badge merah + saran (tanpa aksi).
4. `ArchiveDialog`: konfirmasi `source_filename` + `active_version`; `points_deactivated` ditampilkan.
5. `AssetsPage`: filter `pending_review|approved|rejected`; pratinjau `AuthenticatedImage` + badge `X-Review-Status`.
6. **`ReviewDialog`: `decision` wajib `"approved"` atau `"rejected"`** (K7) — konstanta dari `wire-literals`, bukan `approve`/`reject`; `note` wajib saat `rejected`; `409 REVIEW_CONFLICT` → segarkan baris.
7. Test: body request yang terkirim **persis** `{"decision":"approved"}`; `400` pada nilai lain tidak pernah terjadi dari UI.

**Verify:** `pnpm run test:cov -- src/features/admin/documents src/features/admin/assets`.
**Exit:** `user_kantor` tidak dapat membuka halaman; review memperbarui baris tanpa reload tabel.

---

### Task 7: Panel Admin — SOP-Gap (`triaged`) & Audit (`500 details`, `from_seq ≥ 1`) — Size: M, ~7 files

**Files:** `web/src/features/admin/gaps/{GapsPage.tsx,GapStatusSelect.tsx}`; `web/src/features/admin/audit/{AuditPage.tsx,AuditDetailDrawer.tsx,VerifyChainButton.tsx}`; test `GapsPage.test.tsx`, `AuditPage.test.tsx`.

**Langkah:**
1. `GapsPage`: filter `status` wire; **`PATCH /admin/gaps/{gap_id}` body `{"status":"triaged"}`** (K6) — opsi UI `open → triaged → resolved|dismissed`, label `triaged` = *Ditriage*; `404 GAP_NOT_FOUND` → hapus baris + banner.
2. `AuditPage`: `GET /admin/audit?from_seq=&to_seq=&limit=&cursor=` (K4); `payload` JSON read-only `<pre>`; hash penuh di tooltip.
3. `VerifyChainButton`: `from_seq`/`to_seq` **integer ≥ 1** (validasi klien; `1` default) — bukan `≥ 0`.
4. **Jalur 500:** `AUDIT_CHAIN_BROKEN` → baca `error.details.first_broken_seq` + `error.details.checked`, tampilkan banner merah + `seq` + jumlah record + `request_id`; **sukses 200** hanya saat `first_broken_seq === null`. Tidak ada tombol perbaikan.
5. Test: respons 500 dengan details dirender benar (bukan `unhandled rejection`); `from_seq=0` ditolak klien.

**Verify:** `pnpm run test:cov -- src/features/admin/gaps src/features/admin/audit`.
**Exit:** nol filter di luar kontrak; `triaged` terkirim apa adanya.

---

### Task 8: Final Gate — Jembatan Windows↔VM, Offline Runtime, A11y, DoD — Size: M, ~7 files

**Files:** `web/e2e/{login-triage.spec.ts,admin.spec.ts,offline-and-a11y.spec.ts}`; `web/playwright.config.ts` (final); `web/README.md` (alur jalan); `tasks/todo-opendesign-web-portal.md` (bukti); `progress.md`/`feature_list.json` (hanya bila AGY mengizinkan).

**Alur jembatan (wajib ditulis di README, bukan di kepala):**
1. **Windows:** `cd web && pnpm install --frozen-lockfile && pnpm run build` → `web/dist`.
2. **Salin ke VM:** `scp -r web/dist lightvela-vm:~/ykztir-ncx-ai/web-dist` (atau `rsync`).
3. **Seed user uji** di DB `triage_test` (VM): hash **Argon2id PHC** + `INSERT INTO users (user_id, username, password_hash, role)` untuk `admin_sop` & `user_kantor` — pola `tests/triage_live_test.rs:195-205`; **tidak** menyentuh DB produksi (R6).
4. **VM:** jalankan `triage-api` dengan `TRIAGE_PORTAL_STATIC_DIR=<absolut>/web-dist` + env DB/Qdrant/model.
5. **SSH port-forward** `127.0.0.1:8080` → VM `8080`; Playwright dijalankan **dari Windows** ke `http://127.0.0.1:8080/app` (`baseURL` di `playwright.config.ts`).
6. **VM:** `./init.sh` (gate repo penuh).

**Langkah uji:**
1. E2E 1: `user_kantor` login → mendarat `/app/triage` → sesi EBIS → pesan → VERDICT → handover → Copy.
2. E2E 2: `admin_sop` → review aset `pending_review` (decision `approved`) → verifikasi rantai audit (jalur 200 dan jalur 500 `AUDIT_CHAIN_BROKEN` dengan details tiruan).
3. E2E 3: `page.on("request")` + `page.route("**/*")` menolak host non-origin; `@axe-core/playwright` pada 5 halaman (0 serious/critical); 390 px & 320 px tanpa `scrollWidth > clientWidth`; keyboard-only menyelesaikan login + kirim pesan.
4. Jalankan seluruh gate §6.2 spec + `gitleaks` + `./init.sh`.
5. Catat bukti (perintah + keluaran + exit code) ke `tasks/todo-opendesign-web-portal.md`; tanpa bukti, task tetap `[ ]`.

**Verify:**
```bash
cd web && pnpm install --frozen-lockfile && pnpm run typecheck && pnpm run lint && pnpm run test:cov && pnpm run build && node scripts/check-offline-bundle.mjs && pnpm exec playwright test
gitleaks detect --source . --redact --no-banner
```
```powershell
# di lightvela-vm
powershell -ExecutionPolicy Bypass -File ./scripts/vm-cargo.ps1 -CargoCmd "cargo fmt --all -- --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace && cargo llvm-cov --workspace --fail-under-lines 80 && cargo tree -i openssl-sys"
./init.sh
```

**Exit (Checkpoint 2):** DoD §6 tercapai dengan bukti terekam; `gitleaks` 0; repo restartable dari `init.sh`.

---

## 5. Estimasi Ukuran & Risiko

| Task | Ukuran | Berkas | Risiko utama |
| :--- | :--- | :---: | :--- |
| 0 | S | ~8 | `Cargo.lock` berubah karena fitur `fs` (R2); simetris dengan `assets.rs:117-138` |
| 1 | M | ~16 | registry npm (R1); `base: "/app/"` vs proxy dev |
| 2 | L | ~12 | mutex refresh dipakai SSE & gambar; parser SSE tepi |
| 3 | M | ~10 | `safeNext` (open-redirect) + `basename` ganda |
| 4 | L | ~14 | batas byte UTF-8; dua kelas error SSE |
| 5 | M | ~10 | `pre` vs inline; XSS; CSP tanpa inline style |
| 6 | M | ~9 | wire `approved`/`rejected` (K7) |
| 7 | M | ~7 | wire `triaged` (K6); `500` dengan details |
| 8 | M | ~7 | jembatan Windows↔VM (R7); seed user (R6) |

**Total perkiraan:** ~35 berkas baru di `web/`, ~8 berkas Rust/Cargo tersentuh (hanya Task 0; 5 di antaranya berkas Rust).

---

## 6. Definisi Selesai (DoD)

1. **Kontrak:** 25 rute dipetakan; **kamus wire §0.2 ditegakkan** (`triaged`, `approved`/`rejected`, `no_sop_match`, `sop`/`domain_pack`); tidak ada field/filter karangan.
2. **Keamanan:** nol token di storage; nol `?token=`; CSP aktif; nol `dangerouslySetInnerHTML`; nol inline style; `revokeObjectURL` seimbang; `authFetch` satu jalur.
3. **Static mount:** S1–S5 terbukti oleh 10 uji (symlink, stale chunk, traversal, no-panic).
4. **Advisory-only:** nol kontrol eksekusi; banner pada setiap blok berpagar.
5. **A11y & responsif:** axe 0 serious/critical; keyboard-only lulus; 390/320 px tanpa overflow; kontras token v2 terverifikasi.
6. **Offline:** 0 request lintas origin (runtime) + `check-offline-bundle` dua kelas lulus.
7. **Gate:** `tsc`, `eslint --max-warnings=0`, `test:cov` ≥ 80% (lib/features/components), `vite build`, Playwright, `cargo fmt/clippy/test` + `cargo tree -i openssl-sys` + `zero_db_policy` (VM), `cargo llvm-cov ≥ 80%`, `gitleaks` 0, `init.sh` PASS.
8. **Bukti tercatat** di `tasks/todo-opendesign-web-portal.md`; tanpa itu status "belum".

**Dilarang untuk mencapai hijau:** menurunkan ambang coverage, menambah `eslint-disable`/`@ts-ignore`, menghapus test gagal, memindahkan logika ke komponen presentasional agar tak terukur, melemahkan CSP, atau menormalisasi wire literal di klien.
