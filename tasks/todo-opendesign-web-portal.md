# Task Checklist — Module 4 (`web/` — Standalone OpenDesign Intranet Web Portal)

Source spec: [spec/SPEC-opendesign-web-portal.md](../spec/SPEC-opendesign-web-portal.md) (v1 — kontrak dibaca dari kode `6128286`)  
Source plan: [tasks/plan-opendesign-web-portal.md](plan-opendesign-web-portal.md)  
Branch: `feat/opendesign-web-portal` (base `6128286`)  
Status: **Phase 1–3 (Spec + Plan + Checklist) selesai sebagai dokumen; 0 baris kode `web/`, 0 perubahan Rust.** Semua task di bawah masih `[ ]` dan **wajib tetap `[ ]`** sampai bukti perintah+keluaran dicatat pada baris *Bukti*. Menunggu audit & persetujuan AGY.

> **Aturan centang:** satu task boleh `[x]` hanya bila (a) acceptance criteria terpenuhi, (b) baris *Bukti* berisi perintah + keluaran ringkas + exit code, dan (c) gate task itu lulus di lingkungan yang disebut. Tanpa ketiganya, status yang benar adalah `built, unverified — <yang kurang>`.

---

## Gate Non-Kode (sebelum Task 0)

- [ ] **G1: Persetujuan AGY atas Spec.** Dasar: [spec/SPEC-opendesign-web-portal.md](../spec/SPEC-opendesign-web-portal.md) — termasuk keputusan **D1 (token di memori, reload = re-login)** dan penerimaan selisih **K1–K5**.
  - Acceptance: AGY menyatakan spec disetujui atau memberi daftar perubahan; tidak ada task dimulai sebelum ini.
- [ ] **G2: Keputusan atas `Cargo.lock` kotor.** Worktree memiliki `Cargo.lock` termodifikasi (belum commit, bukan milik putaran ini) dan `AGENTS.md`/`init.ps1` juga termodifikasi.
  - Acceptance: Owner/AGY memutuskan (commit terpisah, stash, atau revert). Task 0 **tidak** mencampur perubahan itu.
- [ ] **G3: Prasyarat build `web/`.** Registry npm atau mirror internal tersedia untuk `pnpm install` (R1); Node 24.22.1 + pnpm 10.6.2 terpasang.
  - Verify: `node --version && pnpm --version` → `v24.22.1` / `10.6.2`.

---

## Phase 1: Rust Mount, Scaffold, Klien & Login (Task 0–3)

- [ ] **Task 0: Static Portal Mount di `triage-engine` (`/app`, CSP, cache, traversal)** *(Size: S — ~8 files)*
  - Acceptance: `ApiState::with_portal_static_dir(Option<PathBuf>)` ada dan default `None` (perilaku hari ini tidak berubah); rute `/app` + `/app/{*path}` hanya aktif bila di-set; fallback SPA mengembalikan `index.html`; CSP `default-src 'self'; img-src 'self' blob:; style-src 'self'; script-src 'self'; connect-src 'self'; font-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'self'; object-src 'none'` **hanya** pada `/app/**`; `index.html` → `no-cache`, aset ber-hash → immutable; `/app/../Cargo.toml` dan `/app/%2e%2e/...` → `404` tanpa kebocoran byte; `/api/v1/auth/me` tanpa bearer tetap `401`; dependensi `tower-http 0.6.11` fitur `fs`.
  - Verify (VM): `powershell -ExecutionPolicy Bypass -File ./scripts/vm-cargo.ps1 -PullLock -CargoCmd "cargo fmt --all -- --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test -p triage-engine --test portal_static_test && cargo test -p triage-engine"`
  - Dependencies: G1, G2
  - Bukti: _(belum ada)_

- [ ] **Task 1: Scaffold `web/` (Vite + React + TS strict + Vitest + ESLint + tokens + shell)** *(Size: M — ~16 files)*
  - Acceptance: `pnpm install --frozen-lockfile` lulus dari clone bersih; `tsc --noEmit` 0 error dengan `strict`/`noUncheckedIndexedAccess`/`exactOptionalPropertyTypes`; ESLint 0 warning dan **sudah** melarang `localStorage`/`sessionStorage`/`indexedDB`, atribut `style`, dan `dangerouslySetInnerHTML`; `tokens.css` memuat seluruh token spec §4.2 + blok `html[data-theme="dark"]`; `index.html` `lang="id"` tanpa preconnect/script eksternal; font woff2 lokal + lisensi OFL; `vite build` menghasilkan `dist/` dan `check-offline-bundle.mjs` lulus (allowlist namespace saja); `.gitignore` menutup `web/node_modules/`, `web/dist/`, `web/coverage/`, `web/test-results/`, `web/playwright-report/`.
  - Verify: `cd web && pnpm install --frozen-lockfile && pnpm run typecheck && pnpm run lint && pnpm run test -- --run && pnpm run build && node scripts/check-offline-bundle.mjs`
  - Dependencies: G3
  - Bukti: _(belum ada)_

- [ ] **Task 2: Typed API Client, Auth Store (memory-only), SSE Parser & `AuthenticatedImage`** *(Size: L — ~11 files)*
  - Acceptance: `types.ts` mencerminkan persis DTO spec §5.1 (tanpa field karangan, tanpa `any`); `client.ts` memetakan `ErrorEnvelope` → `ApiError {status, code, message, requestId, details}` dan menangani body non-JSON; refresh **mutex** tunggal (3× 401 serentak → 1 panggilan `/auth/refresh`, maksimal 1 retry); `sse.ts` menangani chunk terpotong, `data:` ganda, komentar, `done` terminal, EOF tanpa `done`; `AuthenticatedImage` memakai `fetch`+Bearer → blob URL dan memanggil `revokeObjectURL` seimbang (unmount/ganti/logout); nol `token=` pada URL; `limits.ts` memuat 16 KiB / 200 KiB dengan rujukan baris kode.
  - Verify: `cd web && pnpm run test -- --run src/lib src/components && pnpm run typecheck && pnpm run lint` (coverage `src/lib` ≥ 80%)
  - Dependencies: Task 1
  - Bukti: _(belum ada)_

- [ ] **Task 3: Login Kantor + Protected Routes + App Shell + Nav Peran** *(Size: M — ~9 files)*
  - Acceptance: router `basename="/app"`; login menangani `401` generik, `423` (hitung-mundur dari `details.locked_until`), `429` (`details.retry_after_secs`), `503`; `admin_sop` diarahkan ke `/app/admin/documents`, `user_kantor` ke `/app/triage`; nav admin hanya dirender untuk `admin_sop`; `403` dirender sebagai halaman "Akses ditolak"; logout memanggil `POST /auth/logout` best-effort lalu membersihkan token; skip-link + `<main id="main">` ada.
  - Verify: `cd web && pnpm run test -- --run src/app src/features/auth` + `pnpm exec playwright test --grep "login"` (setelah E2E harness Task 8 tersedia; sebelum itu minimal smoke manual terhadap `triage-api` lokal)
  - Dependencies: Task 2
  - Bukti: _(belum ada)_

### Checkpoint 1 (setelah Task 0–3)

- [ ] UI `web/dist` termuat dari `triage-api` di `/app` **tanpa** pelanggaran CSP (konsol browser bersih), login nyata berhasil untuk kedua peran, dan 0 request lintas origin pada halaman login + triage kosong. Gate: `typecheck`, `lint`, unit test hijau, `vite build`, `check-offline-bundle` lulus, `cargo test -p triage-engine` hijau.
  - Bukti: _(belum ada)_

---

## Phase 2: Workspace Triage & Panel Admin (Task 4–7)

- [ ] **Task 4: Workspace Triage Inti (Sidebar, Empty State, Stage/Slots, Composer, Paste Log, SSE)** *(Size: L — ~13 files)*
  - Acceptance: sidebar memuat `GET /sessions` dengan `include_closed` + `next_cursor` (Muat lagi); **Sesi baru** memunculkan dialog tutup-sesi saat `429 SESSION_LIMIT`; **Tutup sesi** idempoten (`already_closed` ditangani); empty state 4 chip segmen membuat sesi via `POST /sessions`; stage bar + Fast Path dari `stage`; slot tracker dari `missing[]`; composer menegakkan batas **byte** (`TextEncoder`) 16 KiB / 200 KiB; Paste Log menampilkan badge scrub; Batalkan memanggil `abort()`; `409 TURN_IN_FLIGHT` tampil sebagai banner tanpa auto-retry; `422` non-fatal; `notice` dirender sebagai kartu; `role="log"` + `aria-live="polite"`.
  - Verify: `cd web && pnpm run test -- --run src/features/triage` (coverage ≥ 80%) + `pnpm run typecheck && pnpm run lint`
  - Dependencies: Checkpoint 1
  - Bukti: _(belum ada)_

- [ ] **Task 5: Render Aman, Blok Kode Advisory, Sitasi, Lightbox, `NoSopMatch` & Handover** *(Size: M — ~10 files)*
  - Acceptance: `react-markdown` tanpa `rehype-raw` dan tanpa `dangerouslySetInnerHTML`; `urlTransform` menolak skema selain `http/https/mailto`/relatif; setiap blok kode memakai `CodeBlock` dengan **Copy** + banner "Referensi advisory — verifikasi manual sebelum dijalankan."; nol kontrol eksekusi (uji negatif DOM); thumbnail hanya dari `asset_ids` pada hit sitasi via `AuthenticatedImage`; lightbox `<dialog>` dengan `Esc` + fokus kembali; `NoSopMatch` → panel SOP-Gap tanpa langkah rekaan; handover hanya aktif di `VERDICT`, `409` menonaktifkan tombol; Copy Markdown menyalin teks mentah.
  - Verify: `cd web && pnpm run test -- --run src/components src/features/triage` + `pnpm exec playwright test --grep "markdown|xss|handover"`
  - Dependencies: Task 4
  - Bukti: _(belum ada)_

- [ ] **Task 6: Panel Admin — Dokumen SOP & Antrean Review Aset** *(Size: M — ~9 files)*
  - Acceptance: tabel dokumen dengan filter `segment`/`source_type`/`q`/`include_archived` + kursor; similar docs (`limit=5` default) menampilkan `score`; consistency menampilkan `registry_version` vs `vector_version` dan badge merah saat `consistent=false`; arsip via dialog konfirmasi yang menyebut `source_filename` + `active_version`; antrean aset default `pending_review`; pratinjau memakai endpoint admin + `X-Review-Status`; approve/reject mengirim `{decision, note?}` (note wajib saat reject di klien); `409 REVIEW_CONFLICT` ditangani; `user_kantor` tidak dapat membuka halaman.
  - Verify: `cd web && pnpm run test -- --run src/features/admin/documents src/features/admin/assets`
  - Dependencies: Checkpoint 1
  - Bukti: _(belum ada)_

- [ ] **Task 7: Panel Admin — SOP-Gap Backlog & Audit Log + Verifikasi Rantai** *(Size: M — ~7 files)*
  - Acceptance: tabel gap dengan filter `status`/`segment` + kursor; `PATCH /admin/gaps/{gap_id}` dengan transisi eksplisit; `404 GAP_NOT_FOUND` → baris dihapus + banner; tabel audit hanya memakai `from_seq`/`to_seq`/`cursor`/`limit` (K4); kolom sesuai `AuditRecordDto`; `payload` read-only; tombol verifikasi menampilkan `checked` + `head_hash` saat utuh, dan `first_broken_seq`/`AUDIT_CHAIN_BROKEN` sebagai banner merah tanpa aksi perbaikan.
  - Verify: `cd web && pnpm run test -- --run src/features/admin/gaps src/features/admin/audit` + `pnpm run typecheck && pnpm run lint`
  - Dependencies: Checkpoint 1
  - Bukti: _(belum ada)_

---

## Phase 3: Final Gate (Task 8)

- [ ] **Task 8: Final Gate — Offline Proof, A11y, E2E Live, DoD** *(Size: M — ~6 files)*
  - Acceptance: E2E login→triage→VERDICT→handover lulus terhadap `triage-api` nyata yang menyajikan `web/dist`; E2E admin (review aset + verifikasi rantai) lulus; **0** request lintas origin (ditegakkan `page.on("request")`/`page.route`); `@axe-core/playwright` 0 pelanggaran serious/critical pada 5 halaman; 390 px & 320 px tanpa `scrollWidth > clientWidth`; alur keyboard-only menyelesaikan login + kirim pesan; `gitleaks` 0; `./init.sh` PASS; bukti terekam di checklist ini.
  - Verify: `cd web && pnpm install --frozen-lockfile && pnpm run typecheck && pnpm run lint && pnpm run test -- --run && pnpm run build && node scripts/check-offline-bundle.mjs && pnpm exec playwright test` lalu `gitleaks detect --source . --redact --no-banner` lalu `./init.sh`, dan di VM `cargo test --workspace && cargo llvm-cov --workspace --fail-under-lines 80`.
  - Dependencies: Task 5, Task 6, Task 7
  - Bukti: _(belum ada)_

### Checkpoint 2 (Module 4 Complete Gate)

- [ ] **DoD spec §8.1 tercapai penuh dengan bukti:** 25 rute terpetakan, 0 token di storage, 0 tombol eksekusi, RBAC `user_kantor` vs `admin_sop` terbukti, axe 0 serious/critical, 390/320 px bersih, seluruh gate hijau (`tsc`, lint, Vitest ≥ 80%, `vite build`, Playwright, `cargo fmt/clippy/test`, `cargo llvm-cov ≥ 80%`, `gitleaks` 0, `init.sh`), dan repo dapat dijalankan ulang dari `init.sh`.
  - Bukti: _(belum ada)_

---

## Ringkasan Gate Perintah (rujukan cepat)

| Gate | Perintah | Lulus bila |
| :--- | :--- | :--- |
| Typecheck | `cd web && pnpm run typecheck` | exit 0, 0 error |
| Lint | `cd web && pnpm run lint` | exit 0, `--max-warnings=0` |
| Unit/komponen | `cd web && pnpm run test -- --run` | semua lulus, coverage `src/lib`+`src/features` ≥ 80% |
| Build | `cd web && pnpm run build` | `dist/` terbentuk |
| Offline statis | `node web/scripts/check-offline-bundle.mjs` | 0 URL eksternal di luar allowlist namespace |
| E2E + a11y | `cd web && pnpm exec playwright test` | semua lulus, 0 request lintas origin, 0 axe serious/critical |
| Rust (`/app`) | VM: `cargo test -p triage-engine --test portal_static_test` | 7 kasus lulus |
| Rust penuh | VM: `cargo fmt --all -- --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace && cargo llvm-cov --workspace --fail-under-lines 80` | exit 0 |
| Rahasia | `gitleaks detect --source . --redact --no-banner` | 0 leaks |
| Repo | `./init.sh` (atau `init.ps1`) | `=== Verification Complete ===` |

**Larangan gate:** menurunkan ambang coverage, menambah `eslint-disable`/`@ts-ignore` tanpa baris `CONSTRAINTS.md` §4, menghapus/menandai `skip` test yang gagal, atau melemahkan CSP untuk "sementara".
