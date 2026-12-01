# Task Checklist — Module 4 (`web/` — Standalone OpenDesign Intranet Web Portal)

Source spec: [spec/SPEC-opendesign-web-portal.md](../spec/SPEC-opendesign-web-portal.md) (v2 — revisi audit AGY: K1–K8, kamus wire §0.2)  
Source plan: [tasks/plan-opendesign-web-portal.md](plan-opendesign-web-portal.md)  
Branch: `feat/opendesign-web-portal` (`7181a79`, rebase di atas `main` `da5c914`)  
Status: **Revisi v2 dokumen selesai; 0 baris kode `web/`, 0 perubahan Rust.** Semua task implementasi masih `[ ]` dan **wajib tetap `[ ]`** sampai bukti perintah+keluaran dicatat pada baris *Bukti*. Menunggu **G1** (persetujuan AGY atas v2).

> **Aturan centang:** satu task boleh `[x]` hanya bila (a) acceptance criteria terpenuhi, (b) baris *Bukti* berisi perintah + keluaran ringkas + exit code, dan (c) gate task itu lulus di lingkungan yang disebut. Tanpa ketiganya, status yang benar adalah `built, unverified — <yang kurang>`.

---

## Riwayat Revisi

| Versi | Tanggal | Isi | Status |
| :--- | :--- | :--- | :--- |
| v1 | 2026-11-30 | Spec/Plan/Todo awal (K1–K5 dari verifikasi kode) | Di-commit `7181a79`; **CHANGES_REQUESTED** oleh audit AGY (`96fc2ce9`) |
| v2 | 2026-12-01 | Menutup **4 Critical** (wire `triaged`, wire `approved`/`rejected`, K8 bentuk wire SSE/citations/500, hardening Task 0 S1–S5), **5 Important** (redirect+`safeNext`, `base /app/`+font, `authFetch`+cleanup, 4 jebakan verifikasi, `pre` vs inline+ kontras), **8 Minor** | Menunggu re-audit **G1** |

---

## Gate Non-Kode (sebelum Task 0)

- [x] **G1: Persetujuan AGY atas revisi v2 — DISETUJUI.** Dasar: [spec/SPEC-opendesign-web-portal.md](../spec/SPEC-opendesign-web-portal.md) — termasuk D1 (token di memori, reload = re-login), D5 (handler static sendiri, S1–S5), D9 (`authFetch` tunggal), dan kamus wire §0.2.
  - Acceptance: AGY menyatakan v2 disetujui atau memberi daftar perubahan; tidak ada task dimulai sebelum ini.
  - Bukti: audit AGY `5c8526e1` atas `277c5d5` → **`APPROVED_WITH_MINOR_NOTES`**: 4/4 Critical, 5/5 Important, 8/8 Minor **PASS** (dicatat di `tasks/worker-inbox.md` putaran Task 0 & 1).

- [x] **G2: Keputusan atas `Cargo.lock` kotor — DITUTUP.**
  - Acceptance: perubahan `Cargo.lock` (+`qdrant-client` dev-dep), `AGENTS.md`, `init.ps1`, dan `verify/` sudah di-commit bersih ke `main` `da5c914`, lalu `feat/opendesign-web-portal` di-rebase bersih (`7181a79`).
  - Bukti: `git log --oneline -1 main` → `da5c914 chore(verify): sync Cargo.lock qdrant-client dev-dep and commit 100x verify harness` (tercatat di inbox AGY; diverifikasi ulang pada putaran v2: `main` = `da5c914`, branch = `7181a79`, `git status --porcelain` bersih kecuali `tasks/worker-inbox.md`).
  - Catatan: `R3` di spec §6.6 kini berstatus selesai; Task 0 tetap memakai `-PullLock` karena fitur `fs` menambah `http-range-header` (R2).

- [x] **G3: Prasyarat build `web/` — VERIFIED.** Registry npm atau mirror internal tersedia (R1); Node 24.22.1 + pnpm 10.6.2 di Windows; Node/npm di `lightvela-vm` dicatat pada Task 8.
  - Verify: `node --version && pnpm --version` → `v24.22.1` / `10.6.2`.
  - Bukti: `node --version; pnpm --version` → `v24.22.1` / `10.6.2` (Windows, 2026-12-01); registry `https://registry.npmjs.org/` PONG 363 ms (diverifikasi AGY, dicatat di inbox).

---

## Phase 1: Rust Mount, Scaffold, Klien & Login (Task 0–3)

- [x] **Task 0: Handler Static Portal di `triage-engine` (S1–S5) + 15 uji** *(Size: S — 6 files)*
  - Acceptance: `ApiState::with_portal_static_dir(Option<PathBuf>)` default `None`; rute `/app` + `/app/{*path}` hanya aktif bila di-set; **S1** menolak `..`, `%2e`, backslash (`U+005C`), NUL (`U+0000`), `:` → `404 + no-store` sebelum disk; **S2** `canonicalize` + `starts_with(root)` + `is_file()` (symlink escape tertutup); **S3** fallback `index.html` hanya untuk path navigasi tanpa ekstensi — `/app/assets/*` atau file berekstensi yang hilang = `404`, tidak pernah HTML; **S4** `immutable` hanya bila 200 + `/app/assets/` + bukan `text/html`; **S5** direktori/`index.html` hilang → 404/500 bersih tanpa panic; CSP persis spec §2.3 hanya pada `/app/**`; `/api/v1/auth/me` tanpa bearer tetap `401`; CSP tidak menempel di `/api/v1/*`.
  - Verify (VM): `powershell -ExecutionPolicy Bypass -File ./scripts/vm-cargo.ps1 -PullLock -CargoCmd "cargo fmt --all -- --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test -p triage-engine --test portal_static_test && cargo test -p triage-engine && cargo tree -i openssl-sys && cargo test zero_db_policy"`
  - Dependencies: G1, G3
  - **Delivered:** `crates/triage-engine/src/api/static_portal.rs` (baru; handler sendiri tanpa dependensi baru), `src/api/{mod,router,state}.rs` (module + `ApiState::with_portal_static_dir` + mount kondisional `/app`, `/app/`, `/app/{*path}`), `tests/portal_static_test.rs` (baru; 12 test). CSP persis string inbox (`base-uri 'self'`); `index.html` + semua 404 = `no-store`; aset ber-hash = `immutable`.
  - **Verifikasi (2026-12-01, `lightvela-vm`, `vm-cargo.ps1`):** `cargo fmt --all -- --check` → exit 0; `cargo clippy --workspace --all-targets -- -D warnings` → exit 0; `cargo test -p triage-engine --test portal_static_test` → **12 passed, 0 failed** (termasuk symlink escape, stale-chunk 404, probe traversal, no-panic); `cargo test --workspace` → exit 0; `cargo test -p sop-ingestion --test models_test zero_db_policy` → **2 passed**; `cargo tree -i openssl-sys` → `package ID specification did not match any packages`.
  - **Audit fixes (Langkah A, Important #1–#4):** read terbatas + anti-TOCTOU (`File::open` sekali → `metadata` → `take(MAX+1).read_to_end` + timeout 5 dtk); CSP `base-uri 'none'` selaras SPEC §2.3; S1 menolak `%25` + metakarakter ter-encode (`%2e`/`%5c`/`%00`/`%2f`/`%3a`), `CurDir`, dotfile, nama device Windows (reuse `WINDOWS_RESERVED_NAMES`), ekstensi `webmanifest/xml/avif/ttf/otf`; HTML selalu `no-store`. Verifikasi ulang VM: **15 test passed**, fmt/clippy exit 0, `zero_db_policy` 2 passed.

- [x] **Task 1: Scaffold `web/` (`base: "/app/"`, TS strict, ESLint, Vitest, tokens v2)** *(Size: M — 15 files + `.gitignore`)*
  - Acceptance: `pnpm install --frozen-lockfile` lulus dari clone bersih; `vite.config.ts` menetapkan **`base: "/app/"`**, proxy `/api`, coverage `include` = `src/lib/**` + `src/features/**` + **`src/components/**`**, `exclude` = `src/lib/api/types.ts`, `**/*.d.ts`, `src/main.tsx`, `perFile: true`; skrip **`test`** (cepat, tanpa ambang) **dan `test:cov`** (gate ≥ 80%) terpisah; ESLint melarang `localStorage`/`sessionStorage`/`indexedDB`, atribut `style`, `dangerouslySetInnerHTML`; `tokens.css` memuat token v2 (termasuk `--border-control` `#737F91`, `--text-muted` `#525D70`, `--stage-interview` `#4A5568`) + blok dark; font woff2 di **`src/assets/fonts/`** + `LICENSE-OFL.txt`; `index.html` `lang="id"` tanpa preconnect; `vite build` → `dist/` dan `check-offline-bundle.mjs` (dua kelas: html/css ketat, js allowlist `https://react.dev/errors/` saja) lulus; `.gitignore` menutup `web/node_modules/`, `web/dist/`, `web/coverage/`, `web/test-results/`, `web/playwright-report/`.
  - Verify: `cd web && pnpm install --frozen-lockfile && pnpm run typecheck && pnpm run lint && pnpm run test && pnpm run build && node scripts/check-offline-bundle.mjs`
  - Dependencies: G3
  - **Delivered:** `.gitignore` (+5 entri `web/`); `web/{package.json,pnpm-lock.yaml,.npmrc,tsconfig.json,vite.config.ts,eslint.config.js,index.html,README.md}`; `web/src/{main.tsx,App.tsx,App.test.tsx,vite-env.d.ts}`; `web/src/styles/{tokens.css,global.css}`; `web/scripts/check-offline-bundle.mjs`. Toolchain **dipin ke major spec**: vite 7.3.8, typescript 5.9.3, vitest 3.2.7, eslint 9.39.5, @vitejs/plugin-react 5.2.0, coverage-v8 3.2.7 (instalasi pertama sempat menarik vite 8/TS 7 lalu diturunkan). `.npmrc` memakai `node-linker=hoisted` + `store-dir=.pnpm-store` (store default di luar sandbox → EPERM; junction pnpm tidak bisa ditembus sandbox).
  - **Verifikasi (2026-12-01, Windows):** `pnpm run typecheck` → exit 0; `pnpm run lint` → exit 0, **6 berkas** linted, 0 error/0 warning; `pnpm run test` → **2 passed** (1 file); `pnpm run build` → `dist/index.html` 0.54 kB, `dist/assets/index-*.js` 223.20 kB, `index-*.css` 10.17 kB, 12 woff2 lokal, semua di `/app/assets/`; `pnpm run check:offline` → `OK — scanned 3 file(s), no external host`; `gitleaks detect --source .` → 0 leaks (75 commits).
  - **Catatan lingkungan:** `pnpm run test`/`build` butuh akses penuh (sandbox workspace-write memblokir spawn esbuild dengan pipa stdio → `EPERM`); gate dijalankan sekali dengan approval.
  - **Audit fixes (Langkah A, Important #5–#6 + polish):** `check-offline-bundle.mjs` kini case-insensitive + `ws/wss`, menolak referensi protocol-relative di `.html`/`.css`, membatasi `www.w3.org` ke path namespace (4 + MathML), memindai `.svg/.webmanifest/.json`, gagal bila `scanned===0` atau tanpa `.html`; ESLint menutup bypass `window/globalThis/self.localStorage|sessionStorage|indexedDB`, `document.cookie`, `setAttribute('style')`, assignment `style`, dan `innerHTML/outerHTML`; `tsconfig.node.json` memisahkan tipe Node dari `src/`; `.sr-only` + `clip-path`, `overflow-x: clip`.

- [x] **Task 2: Typed API Client, `authFetch` + Refresh Mutex, Cleanup Registry, SSE Parser & `AuthenticatedImage`** *(Size: L — 14 files)*
  - Acceptance: `types.ts` memakai **union literal persis kamus wire §0.2** (`triaged`, `approved`/`rejected`, `no_sop_match`, `grounded`, `sop`/`domain_pack`, `EBIS`…`GENERAL`); **dua tipe citations terpisah** (`MessageCitations` envelope vs `HandoverCitations = CitationHit[]`); `authFetch` satu-satunya jalur (dipakai `client.ts`, `sse.ts`, `AuthenticatedImage`) dengan **satu refresh mutex** (3× 401 serentak → 1 refresh, maksimal 1 retry); `cleanup-registry` meng-`abort()` semua stream dan me-`revokeObjectURL` semua `blob:` pada logout/`REFRESH_REUSE_DETECTED`; `sse.ts` membedakan non-2xx JSON vs 200 stream, `details` hanya di jalur JSON; `AuthenticatedImage` memakai `authFetch` + revoke seimbang; nol `token=` pada URL; nol `fetch` mentah di `src/`.
  - Verify: `cd web && pnpm run typecheck && pnpm run lint && pnpm run test:cov && pnpm run build && pnpm run check:offline`
  - Dependencies: Task 1
  - **Delivered:** `src/lib/api/wire.ts` (array literal runtime + union turunan + 33 kode error), `src/lib/api/types.ts` (DTO 25 rute, `MessageCitationsEnvelope` vs `CitationHit[]` terpisah, `ApiError`), `src/lib/cleanup-registry.ts` (`registerAbort`/`registerBlobUrl`/`releaseBlobUrl`/`cleanupAll`/`activeCounts`), `src/lib/auth/store.ts` (memory-only + `ensureRefreshed` single-flight + `revokeSession`), `src/lib/api/auth-fetch.ts` (`authFetch` + `toApiError`/`parseErrorEnvelope` + `refreshAccessToken`), `src/lib/api/client.ts` (19 method bertipe), `src/lib/api/sse.ts` (`streamMessage` + `dispatchEvent`), `src/components/AuthenticatedImage.tsx`; 7 berkas test.
  - **Verifikasi (2026-12-01, `lightvela-vm`, Node 22.22.2 / pnpm 10.33.0, `pnpm-lock.yaml` identik):** `pnpm run typecheck` → exit 0; `pnpm run lint` → exit 0; `pnpm run test:cov` → **8 suites, 65 tests passed**, coverage **All 99.52% stmt / 97.61% branch / 100% funcs / 99.52% lines**; per-file terendah **97.56%** (`AuthenticatedImage.tsx`) — ambang 80% per file lulus; `pnpm run build` → `✓ built in 958ms`; `pnpm run check:offline` → `OK - scanned 3 file(s) (1 html)`.
  - **Catatan lingkungan:** gate web Windows diblokir sandbox (spawn esbuild → `EPERM`, eskalasi ditolak reviewer), sehingga gate dijalankan di `lightvela-vm` dengan lockfile yang sama; `pnpm-lock.yaml` tidak berubah pada Task 2.
  - **Audit fixes (Langkah A, 2 Critical + 4 Important):** `sessionEpoch` monotonik + `commitRefreshedSession(expectedEpoch, tokens)` (refresh basi tidak pernah menulis token), refresh dibatalkan via `registerAbort` saat revoke/logout, `refreshInFlight` dibersihkan hanya bila identitas promise sama, semua `401` dari `/auth/refresh` memicu revoke; `AuthenticatedImage` memakai ref callback + deps `[src]` saja, cek `cancelled` sebelum callback/createObjectURL, `unregister()` di `finally`; `authFetch` menolak path non-same-origin, tanpa bearer di `/auth/login`/`/auth/refresh`, logout tidak memicu refresh, body 401 di-cancel sebelum retry, upload stream tidak di-retry; `sse.ts` menangani signal pre-aborted, flush decoder + event EOF tanpa `

`, `releaseLock` di `finally`; `client.ts` memakai `SourceType`/`AssetReviewStatus`, trim `note`, handover tanpa body; `clearSession()` memanggil `cleanupAll()`. Verifikasi VM: **89 tests passed**, coverage 99.85% stmt / 98.46% branch, per-file min 99.23%.

- [x] **Task 3: Login Kantor, `safeNext`, Protected Routes & App Shell** *(Size: M — 15 files)*
  - Acceptance: `basename: "/app"` konsisten dengan `base: "/app/"`; **`safeNext()`** hanya menerima satu `/` di awal, menolak `//`, `http:`, `https:`, `javascript:`, `data:`, whitespace/control, dan menormalkan prefix `/app` sehingga tidak pernah `/app/app/...`; **redirect pasca-login seragam `/app/triage` untuk kedua peran**; login menangani `401` generik, `423` (`locked_until`), `429` (`retry_after_secs`), `503`; nav admin hanya `admin_sop`; `user_kantor` di `/app/admin/*` → halaman "Akses ditolak"; logout → `clear()` + `cleanupRegistry.clearAll()`.
  - Verify: `cd web && pnpm run typecheck && pnpm run lint && pnpm run test:cov && pnpm run build && pnpm run check:offline`
  - Dependencies: Task 2
  - **Delivered:** `react-router-dom` 7.18.7 + `pnpm-lock.yaml`; `src/app/router.tsx` (route table + `createAppRouter()` dengan `basename: "/app"`), `src/app/routes.test.tsx`; `src/lib/auth/safe-next.ts` + test; `src/features/auth/LoginPage.tsx` + CSS Module + test, `src/features/auth/login-errors.ts`; `src/components/{ProtectedRoute,AdminRoute,AppShell,AppShell.module.css,PlaceholderPage}.tsx`; `src/main.tsx` memakai `RouterProvider`. `src/App.tsx`/`src/App.test.tsx` dihapus (digantikan AppShell + router). `check-offline-bundle.mjs` memakai tabel URL inert eksplisit (namespace W3C, `react.dev/errors`, warning react-router, base `http://localhost`).
  - **Verifikasi (2026-12-01, `lightvela-vm`, Node 22.22.2 / pnpm 10.33.0):** `pnpm run typecheck` → exit 0 (Windows); `pnpm run lint` → exit 0 (Windows); `pnpm run test:cov` → **10 suites, 121 tests passed**, coverage **All 99.49% stmt / 96.58% branch / 100% funcs / 99.49% lines**, per-file terendah **97.53%** (`AppShell.tsx`) — ambang 80% per file lulus; `pnpm run build` → **330.44 kB** JS / 13.25 kB CSS, `✓ built in 1.46s`; `node scripts/check-offline-bundle.mjs` → `OK - scanned 3 file(s) (1 html)`. `safeNext` menolak `//`, skema, backslash, whitespace/control; redirect pasca-login seragam `/triage`; `user_kantor` tidak melihat menu admin dan mendapat layar 403; logout selalu `revokeSession()` walau API gagal.
  - **Catatan:** gate `test:cov`/`build`/`check:offline` dijalankan di `lightvela-vm` karena sandbox Windows memblokir spawn esbuild (`EPERM`); typecheck/lint dijalankan native di Windows.
  - **Audit fixes (Langkah A, I-0..I-5 + polish):** `src/test/setup.ts` membungkus `Request` untuk menjembatani realm `AbortSignal` jsdom ↔ undici Node 24 (reproduced & fixed pada Node 24.22.1; `request-signal.test.ts` mengunci perilaku); `assertSameOrigin` menolak backslash + control char; `safeNext` memeriksa control char mentah, men-strip `/app?…`/`/app#…`, menolak `/login`, memvalidasi origin via `new URL`; token `--accent-fg` (light 8.5:1, dark 6.9:1) dipakai tombol login; password dibersihkan saat gagal, cooldown 429/423 menonaktifkan submit, `DEPENDENCY_UNAVAILABLE` dipetakan, alasan terminasi keamanan (`REFRESH_REUSE_DETECTED`) tampil di login; `INERT_SCRIPT_URLS` divalidasi ketat (protocol/port/path, `http://localhost` sebagai basis); guard `AuthenticatedImage` + epoch logout `AppShell` + landmark 404 + CSS mati dihapus. Verifikasi VM: **139 tests passed**, coverage 99.17% stmt / 96.38% branch, per-file min 83.33%.

### Checkpoint 1 (setelah Task 0–3)

- [ ] `web/dist` termuat dari `triage-api` di `/app` **tanpa** pelanggaran CSP; login nyata berhasil untuk kedua peran dan keduanya mendarat di `/app/triage`; `?next=//evil.com` dan `?next=javascript:…` jatuh aman; 0 request lintas origin. Gate: `typecheck`, `lint`, `test:cov`, `vite build`, `check-offline-bundle`, `cargo test -p triage-engine` (+ `cargo tree -i openssl-sys`, `zero_db_policy`).
  - Bukti: _(belum ada)_

---

## Phase 2: Workspace Triage & Panel Admin (Task 4–7)

- [x] **Task 4: Workspace Triage Inti (Sidebar, Empty State, Stage/Slot, Composer, Paste Log, SSE)** *(Size: L — 12 files)*
  - Acceptance: `wire-literals.test.ts` mengunci setiap nilai §0.2 dan menolak `in_progress`/`approve`/`reject`; sidebar memakai `include_closed` + `next_cursor`; **Sesi baru** memunculkan dialog tutup-sesi saat `429 SESSION_LIMIT`; **Tutup sesi** idempoten; sesi tertutup dideteksi via **`details?.reason === "SESSION_CLOSED"`**; 4 chip segmen membuat sesi; stage bar + Fast Path dari `stage`; `verdict_kind` `grounded`/`no_sop_match` berlabel Indonesia; slot tracker dari `missing[]`; composer menghitung **byte UTF-8** (`TextEncoder`) 16 KiB / 200 KiB; **`Enter` kirim hanya di composer, `Shift+Enter` newline; `PasteLogDrawer` `Enter` = newline, kirim via tombol/`Ctrl+Enter`**; Batalkan → `abort()`; **dua kelas error** (pre-turn JSON dengan `details` vs in-turn `200` SSE `event: error` tanpa `details`) ditangani berbeda; `role="log"` + `aria-live="polite"`.
  - Verify: `cd web && pnpm run test:cov -- src/features/triage src/lib/api`
  - Dependencies: Checkpoint 1
  - **Delivered:** `src/lib/api/limits.ts` (16 KiB / 200 KiB byte helpers); `src/features/triage/{triage.module.css,types.ts,StageProgressBar,SlotTracker,MessageList,ChatComposer,PasteLogDrawer,SessionSidebar,GuidedEmptyState,useTriageSession,TriageWorkspacePage}` + 2 berkas test. Router memakai `TriageWorkspacePage` untuk `/triage` & `/triage/:sessionId`. Sidebar: list + filter Aktif/Semua + `next_cursor` + tutup sesi + banner 429 SESSION_LIMIT. Empty state: 4 chip segmen + 3 contoh gejala/segmen; contoh gejala memicu `createSession` lalu turn pertama via router state. Composer: byte UTF-8, Enter kirim / Shift+Enter newline, Hentikan via `AbortController`. Paste Log: 200 KiB, Enter = newline, banner scrub. SSE: stage/slots/token/citations/notice/error/done + `done {partial}` + pre-turn `409 TURN_IN_FLIGHT`/`SESSION_CLOSED` (mengunci composer), `413`, `404`. Nol `dangerouslySetInnerHTML`, nol inline style, warna hanya dari token.
  - **Verifikasi (2026-12-01, `lightvela-vm`, Node 22.22.2):** `pnpm run test:cov` → **13 suites, 176 tests passed**, coverage All **98.55% stmt / 93.3% branch / 100% funcs**, per-file terendah **81.81%** (`SlotTracker` branches) — ambang 80% per-file lulus (`COV=0`); `pnpm run build` → JS **351.82 kB** (gzip 112.65), CSS 18.61 kB, `✓ built in 1.50s` (`BUILD=0`); `node scripts/check-offline-bundle.mjs` → `OK - scanned 3 file(s)` (`OFFLINE=0`). Windows: `typecheck` & `lint` exit 0.
  - **Audit fixes (Langkah A, 2 Critical + 6 Important):** guard generasi pada `useTriageSession` (session switch/reload/unmount membatalkan stream & respons `getSession` basi), `sse.ts` memeriksa `signal.aborted` sebelum dispatch; `loadedSessionId` menggantikan `loaded` (tidak pernah di-set pada `failed`) + gerbang `pendingFirstMessage`; chip segmen memakai `filterButton`/`primaryButton` (cascade benar); `.main` 1280px + `.workspace` maks 72ch; paste log >200 KiB memblokir kirim tanpa menghapus log, whitespace-only tidak dikirim, `Kosongkan` nonaktif saat kosong; `detail.segment` dipertahankan di slot & `citations` direset pada `sendStart`; sidebar generation + dedup `session_id` + tombol muat nonaktif saat loading + `limitNotice` dibersihkan setelah tutup sesi; a11y (target 24px, `aria-expanded`/`aria-controls`/`aria-invalid`/`aria-describedby`, `aria-current`, label tutup sesi, prefix “Belum diisi:”), tombol “Muat ulang sesi” pada balasan parsial, `requestId` ditampilkan. Verifikasi VM: **183 tests passed**, coverage 97.64% stmt / 92.5% branch, per-file min 81.81%.
  - **Catatan:** gate `test:cov`/`build`/`check:offline` di `lightvela-vm` (sandbox Windows memblokir spawn esbuild). Dua iterasi coverage diperlukan: `??` per stage-class (branch) dan tiga handler sidebar yang belum dipanggil; keduanya ditutup sebelum commit.

- [x] **Task 5: SafeMarkdown, Advisory CodeBlock, Citation Cards + Lightbox, GapBanner & Handover Modal** *(Size: M — 10 files)*
  - Acceptance: `react-markdown` tanpa `rehype-raw` dan tanpa `dangerouslySetInnerHTML`; **override `pre`** → `CodeBlock` sementara inline `code` tetap `<code>` ringan (tanpa Copy/banner); `urlTransform` menolak `//`, `javascript:`, `data:`, whitespace/control; **Copy fallback memakai `<textarea class="sr-only">` tanpa atribut `style`**; setiap blok berpagar punya **Copy** + banner advisory; nol kontrol eksekusi (uji negatif DOM); `CitationCard` menerima `CitationHit` dari event `citations` maupun `HandoverResponse.citations` (array); thumbnail hanya `asset_ids` pada hit via `AuthenticatedImage`; lightbox `<dialog>` + `Esc` + fokus kembali; `no_sop_match` → panel SOP-Gap tanpa langkah rekaan; handover aktif hanya `VERDICT`, `409` menonaktifkan; Copy Markdown = teks mentah.
  - Verify: `cd web && pnpm run test:cov -- src/components src/features/triage` + `pnpm run typecheck && pnpm run lint`. **Tanpa** Playwright di task ini (file `web/e2e/` belum ada).
  - Dependencies: Task 4
  - **Delivered:** `src/components/{CodeBlock,SafeMarkdown,ScreenshotLightbox}.tsx` + `markdown.module.css`; `src/lib/clipboard.ts`; `src/lib/url/safe-url.ts`; `src/features/triage/{CitationCardList,GapBanner,HandoverModal}.tsx` + `citation.module.css`; integrasi `MessageList` (SafeMarkdown untuk jawaban asisten, CitationCardList, GapBanner) dan `TriageWorkspacePage` (tombol “Buat Handover Note” hanya aktif di VERDICT + modal). `react-markdown` 10.1.0 + `remark-gfm` 4.0.1 **tanpa `rehype-raw`**: raw HTML di-escape jadi teks; `urlTransform` allowlist (`http(s)`, `/app/…`, `#`) menolak `javascript:`/`data:`/`vbscript:`/`//`/backslash/control; inline code ringan vs fenced → CodeBlock (Copy + banner advisory ADR-002, nol tombol eksekusi, fallback `.sr-only`); thumbnail hanya `asset_ids` via AuthenticatedImage + lightbox (Escape/backdrop/focus restore); GapBanner untuk `no_sop_match`.
  - **Verifikasi (2026-12-01, `lightvela-vm`):** `pnpm run test:cov` → **15 suites, 206 tests passed**, `COV=0`, per-file terendah 81.81% (SlotTracker branches), `clipboard.ts` 87% setelah fallback diuji; `pnpm run build` → `✓ built in 2.20s`, `BUILD=0`; `node scripts/check-offline-bundle.mjs` → `OK - scanned 3 file(s)`, `OFFLINE=0` setelah menambahkan dua path dokumentasi github.com **eksak** (`hast-util-to-jsx-runtime`, `react-markdown changelog`) — tanpa wildcard. Windows: `typecheck` & `lint` exit 0.
  - **Catatan:** gate `test:cov`/`build`/`check:offline` dijalankan di `lightvela-vm` (sandbox Windows memblokir spawn esbuild). Dua iterasi perbaikan test: ekspektasi XSS diubah menjadi “raw HTML menjadi teks” (perilaku react-markdown tanpa rehype-raw) dan cleanup GapBanner; satu iterasi coverage untuk cabang `clipboard.ts`.

- [ ] **Task 6: Panel Admin — Dokumen SOP & Antrean Review Aset** *(Size: M — ~9 files)*
  - Acceptance: filter dokumen memakai wire `segment` (`EBIS`…`GENERAL`) dan `source_type` (`sop`/`domain_pack`) + `q` + `include_archived` + kursor; similar docs `limit=5` menampilkan `score`; consistency menampilkan `registry_version` vs `vector_version` + badge merah saat `consistent=false`; arsip via dialog konfirmasi `source_filename` + `active_version`; antrean aset default `pending_review`; pratinjau endpoint admin + `X-Review-Status`; **aksi review mengirim `{"decision":"approved"}` atau `{"decision":"rejected"}`** (bukan `approve`/`reject`), `note` wajib saat rejected; `409 REVIEW_CONFLICT` ditangani; `user_kantor` tidak dapat membuka halaman.
  - Verify: `cd web && pnpm run test:cov -- src/features/admin/documents src/features/admin/assets`
  - Dependencies: Checkpoint 1
  - Bukti: _(belum ada)_

- [ ] **Task 7: Panel Admin — SOP-Gap (`triaged`) & Audit (500 details, `from_seq ≥ 1`)** *(Size: M — ~7 files)*
  - Acceptance: tabel gap dengan filter `status` wire; **`PATCH /admin/gaps/{gap_id}` mengirim `{"status":"triaged"}`** (bukan `in_progress`), transisi `open → triaged → resolved|dismissed`; `404 GAP_NOT_FOUND` → baris dihapus + banner; tabel audit hanya `from_seq`/`to_seq`/`cursor`/`limit`; `payload` read-only; verifikasi rantai memvalidasi **integer ≥ 1**; **jalur 200** hanya saat `first_broken_seq === null`; **jalur 500 `AUDIT_CHAIN_BROKEN`** membaca `error.details.first_broken_seq` + `error.details.checked` dan menampilkan banner merah + `request_id` tanpa aksi perbaikan.
  - Verify: `cd web && pnpm run test:cov -- src/features/admin/gaps src/features/admin/audit` + `pnpm run typecheck && pnpm run lint`
  - Dependencies: Checkpoint 1
  - Bukti: _(belum ada)_

---

## Phase 3: Final Gate (Task 8)

- [ ] **Task 8: Final Gate — Jembatan Windows↔VM, Offline Runtime, A11y, DoD** *(Size: M — ~7 files)*
  - Acceptance: alur jembatan **tertulis dan dijalankan**: build `web/dist` di Windows → salin ke `lightvela-vm` → seed user uji (Argon2id PHC, DB `triage_test`) → `triage-api` di VM dengan `TRIAGE_PORTAL_STATIC_DIR` → SSH port-forward `127.0.0.1:8080` → Playwright dari Windows; E2E login→triage→VERDICT→handover lulus; E2E admin review (`approved`) + verifikasi rantai (jalur 200 **dan** 500 dengan details) lulus; **0** request lintas origin; axe 0 serious/critical pada 5 halaman; 390 px & 320 px tanpa `scrollWidth > clientWidth`; keyboard-only menyelesaikan login + kirim pesan; `gitleaks` 0; `./init.sh` PASS di VM; bukti terekam di checklist ini.
  - Verify: `cd web && pnpm install --frozen-lockfile && pnpm run typecheck && pnpm run lint && pnpm run test:cov && pnpm run build && node scripts/check-offline-bundle.mjs && pnpm exec playwright test`; `gitleaks detect --source . --redact --no-banner`; VM: `cargo fmt --all -- --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace && cargo llvm-cov --workspace --fail-under-lines 80 && ./init.sh`
  - Dependencies: Task 5, Task 6, Task 7
  - Bukti: _(belum ada)_

### Checkpoint 2 (Module 4 Complete Gate)

- [ ] **DoD spec §8.1 tercapai penuh dengan bukti:** 25 rute terpetakan, wire §0.2 ditegakkan, 0 token di storage, 0 tombol eksekusi, 10/10 uji `portal_static_test` (symlink + stale chunk + traversal + no-panic), RBAC terbukti, axe 0 serious/critical, 390/320 px bersih, seluruh gate hijau (`tsc`, lint, `test:cov` ≥ 80%, `vite build`, Playwright, `cargo fmt/clippy/test`, `cargo llvm-cov ≥ 80%`, `gitleaks` 0, `init.sh`), dan repo restartable dari `init.sh`.
  - Bukti: _(belum ada)_

---

## Ringkasan Gate Perintah

| Gate | Perintah | Lulus bila |
| :--- | :--- | :--- |
| Typecheck | `cd web && pnpm run typecheck` | exit 0, 0 error |
| Lint | `cd web && pnpm run lint` | exit 0, `--max-warnings=0` |
| Unit/komponen (cepat) | `cd web && pnpm run test` | exit 0 tanpa ambang |
| Coverage (gate) | `cd web && pnpm run test:cov` | semua lulus, `src/lib`+`src/features`+`src/components` ≥ 80% |
| Build | `cd web && pnpm run build` | `dist/` terbentuk dengan aset `/app/assets/` |
| Offline statis | `node web/scripts/check-offline-bundle.mjs` | html/css tanpa host; js hanya allowlist `react.dev/errors` |
| E2E + a11y | `cd web && pnpm exec playwright test` (setelah `web/e2e/` ada) | semua lulus, 0 request lintas origin, 0 axe serious/critical |
| Rust (`/app`) | VM: `cargo test -p triage-engine --test portal_static_test` | 10 kasus lulus |
| Rust policy | VM: `cargo tree -i openssl-sys` + `cargo test zero_db_policy` | kosong / PASS |
| Rust penuh | VM: `cargo fmt --all -- --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace && cargo llvm-cov --workspace --fail-under-lines 80` | exit 0 |
| Rahasia | `gitleaks detect --source . --redact --no-banner` | 0 leaks |
| Repo | VM: `./init.sh` | `=== Verification Complete ===` |

**Larangan gate:** menurunkan ambang coverage, menambah `eslint-disable`/`@ts-ignore` tanpa baris `CONSTRAINTS.md` §4, menghapus/menandai `skip` test yang gagal, melemahkan CSP, atau menormalisasi wire literal di klien.
