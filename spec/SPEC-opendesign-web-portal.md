# Spec: Standalone OpenDesign Intranet Web Portal (`web/`) — Module #4 V1

- **Module ID:** `opendesign-web-portal` (`F4-opendesign-web-portal`) — ref: [capability-map.md](capability-map.md)
- **Design Reference:** [DESIGN.md](../DESIGN.md) — Design 2.5 (prinsip 3 & 5, tabel [_OpenDesign Standalone Web Portal_](../DESIGN.md), pohon repo `web/`)
- **PRD Reference:** [PRD.md](../PRD.md) — FR-4 (*Standalone OpenDesign Web Portal*), NFR Autentikasi & Sesi, NFR Aksesibilitas & Responsive, tahap Fase 1 butir 4
- **Quality Contract:** [CONSTRAINTS.md](../CONSTRAINTS.md) — Floor §1, Blocking Gates §2 (baris *Frontend UI (`opendesign-web-portal`)*)
- **ADR:** [ADR-002](../docs/adr/ADR-002-internal-siebel16-oracle12c-zero-db-advisory-and-knowledge-automation.md) (Zero Direct DB / Zero Prod Execution), [ADR-003](../docs/adr/ADR-003-pure-rust-backend-workspace.md) (backend 100% Rust; UI bukan bagian workspace Cargo)
- **Upstream Contract (DONE & MERGED, `main` `da5c914`; kode API `6128286`):** [crates/triage-engine/src/api/router.rs](../crates/triage-engine/src/api/router.rs), [models.rs](../crates/triage-engine/src/api/models.rs), [sse.rs](../crates/triage-engine/src/api/sse.rs), [error.rs](../crates/triage-engine/src/error.rs), serta handler [sessions.rs](../crates/triage-engine/src/api/handlers/sessions.rs), [auth.rs](../crates/triage-engine/src/api/handlers/auth.rs), [assets.rs](../crates/triage-engine/src/api/handlers/assets.rs), [admin.rs](../crates/triage-engine/src/api/handlers/admin.rs), [gaps.rs](../crates/triage-engine/src/api/handlers/gaps.rs), [audit.rs](../crates/triage-engine/src/api/handlers/audit.rs)
- **Sibling Spec:** [SPEC-triage-engine-api.md](SPEC-triage-engine-api.md) §3 (permukaan HTTP), §7 (RBAC 2-tier), §8.2 (asset gate), §11 (error codes)
- **Branch:** `feat/opendesign-web-portal` (`7181a79`, rebase bersih di atas `main` `da5c914`)
- **Revision:** `v2 — 2026-12-01, menutup 4 Critical + 5 Important + 8 Minor dari audit AGY (96fc2ce9) atas 7181a79` (§0.1 + §0.2)
- **Status:** `Draft v2 (Revisi Audit AGY) — Phase 1–3; 0 baris kode web/, 0 perubahan Rust; menunggu re-audit & G1`

---

## 0. Kontrak Ringkas

- **TUJUAN:** Menyediakan **Standalone Web App intranet** di `web/` yang menjadi antarmuka resmi `triage-engine`: login kantor, workspace triage 4-tahap dengan Paste Log, sitasi SOP + pratinjau *screenshot* ber-gate, *Auto Handover Note*, dan Panel Admin SOP/SOP-Gap/Audit — **terpisah penuh** dari `ncxall.my.id/dashboard`.
- **DELIVERABLE:** Dokumen ini + [plan](../tasks/plan-opendesign-web-portal.md) + [todo](../tasks/todo-opendesign-web-portal.md). Implementasi (Task 0–8) **belum** dimulai pada putaran ini.
- **BATASAN:** Tidak menulis kode `web/` atau Rust dulu; tidak menyentuh `C:/Users/Administrator/web`; tidak menambah driver Oracle/SSH; tidak menurunkan `CONSTRAINTS.md`; UI **advisory-only** (tidak pernah ada tombol eksekusi ke Oracle/Siebel).
- **ASUMSI:** Seluruh keputusan desain **DECIDED** (§7, D1–D9); tidak ada pertanyaan terbuka yang memblokir Plan. Ketergantungan *build-time* pada registry npm dicatat sebagai risiko `R1` (§6.6), bukan asumsi tersembunyi.

**Konvensi sitasi kode di dokumen ini** (agar tidak ambigu): `router.rs`, `sse.rs`, `state.rs`, `models.rs` (DTO) berada di `crates/triage-engine/src/api/`; `sessions.rs`, `auth.rs`, `assets.rs`, `admin.rs`, `gaps.rs`, `audit.rs` berada di `crates/triage-engine/src/api/handlers/`; `error.rs`, `config.rs`, dan `models.rs` untuk `ErrorEnvelope`/`INTERNAL_ERROR_MESSAGE` berada di `crates/triage-engine/src/` (yang terakhir selalu ditulis dengan path penuh); `slots.rs`, `machine.rs` berada di `crates/triage-engine/src/state/`; `middleware.rs`, `ratelimit.rs`, `mod.rs` (auth) berada di `crates/triage-engine/src/auth/`.

### 0.1 Selisih kontrak: hasil verifikasi ulang kode vs dokumen sebelumnya

Delapan selisih ditemukan saat membaca ulang `crates/triage-engine`; **K1–K5** dari v1 dan **K6–K8** dari audit AGY. Semua memengaruhi wire dan karena itu mengikat implementasi.

| # | Klaim lama | Kontrak aktual (bukti) | Dampak ke UI |
| :--- | :--- | :--- | :--- |
| **K1** | "21 rute aktual" | **25 rute**: 2 health + **23** di bawah `/api/v1` (24 pemanggilan `.route()`, karena `GET`+`POST` berbagi `/api/v1/sessions`) — `router.rs:21-72` | Matriks §5.1 memuat 25 baris |
| **K2** | `423 ACCOUNT_LOCKED` → `retry_after_secs` | `details.locked_until` (RFC3339) — `auth/mod.rs:449-456`. `retry_after_secs` hanya milik `429 RATE_LIMITED` — `auth/ratelimit.rs:67-76` | Hitung-mundur 423 dari `locked_until`; 429 dari `retry_after_secs` |
| **K3** | `SESSION_LIMIT` = 409 | `SESSION_LIMIT` → **429** (`error.rs:155-157`); pemicu `max_open_sessions` default 3 (`config.rs:149-152`) di `sessions.rs:86-93` | Dialog tutup sesi dipicu **429** `code=SESSION_LIMIT` |
| **K4** | `AuditQuery` + filter lain | Hanya `from_seq`, `to_seq`, `cursor`, `limit` — `models.rs:479-487` | Filter audit hanya `from_seq`/`to_seq` + kursor |
| **K5** | "diperbarui live dari event SSE" | `sse_response()` mengembalikan **satu body utuh** (`encode_events`) — `sessions.rs:733-744`; `TokenEvent.delta` = seluruh `reply` — `sessions.rs:689-691`; `SSE_KEEPALIVE_SECS` tidak dipakai (`sse.rs:17`) | Parser inkremental, tetapi UI tidak menjanjikan token-per-token |
| **K6** | *(v1: gap status `in_progress`)* | **Wire gap status = `open` / `triaged` / `resolved` / `dismissed`** — `handlers/gaps.rs:20-31`, `db/repositories/gaps.rs:17-45`. Nilai `in_progress` ditolak `400 INVALID_ARGUMENT` | Nilai JSON **wajib `triaged`**; label UI boleh *Ditriage / Sedang Ditindaklanjuti* |
| **K7** | *(v1: `decision: "approve" / "reject"`)* | **Wire decision = `approved` / `rejected`** — `handlers/admin.rs:348-354`. Nilai lain ditolak `400` | Body wajib `{"decision":"approved"}`/`{"decision":"rejected"}`; label tombol tetap *Setujui/Tolak* |
| **K8** | *(v1: literal wire longgar)* | Empat jebakan bentuk: (a) `citations.status` = `matched` / `no_sop_match` (`sessions.rs:463-470`), `verdict_kind` = `grounded` / `no_sop_match` (`machine.rs:66-79`), bukan `NoSopMatch`; (b) `MessageDto.citations` = `{status: matched|no_sop_match|none, hits: CitationHit[], gap: {gap_id,segment,occurrence_count}|null}` (`sessions.rs:573-577`) — **berbeda** dari `HandoverResponse.citations` = `CitationHit[]` (`sessions.rs:949`); (c) error **di dalam** `run_turn()` kembali **HTTP 200 text/event-stream** berisi `event: error` + `done{partial:true}` (`sessions.rs:843-855`); (d) hanya `INTERNAL` & `CONFIG_INVALID` yang diredaksi (`src/models.rs:47-65`), dan `500 AUDIT_CHAIN_BROKEN` membawa `details.first_broken_seq` + `details.checked` (`audit.rs:96-105`) | Tipe union dipisah per endpoint (§5.1); penanganan SSE dibedakan dari HTTP error (§3.3.5/§5.2); audit membaca `details` |

**Dua rute yang mudah terlewat:** `GET /api/v1/admin/documents/similar` (`router.rs:47-50`) dan `POST /api/v1/admin/ingest-results` (`router.rs:45`).

### 0.2 Kamus wire literal (mengikat; tidak boleh ditafsirkan ulang)

| Dimensi | Nilai wire yang sah | Sumber |
| :--- | :--- | :--- |
| `SopSegment` | `EBIS`, `RETAIL`, `WIBS`, `GENERAL` | `crates/sop-core/src/models.rs:15-16` (`rename_all = "UPPERCASE"`) |
| `SourceType` | `sop`, `domain_pack` | `crates/sop-core/src/models.rs:24-28` (`snake_case`) |
| `stage` | `INTERVIEW`, `ANALYZE`, `CONFIRM`, `VERDICT` | `state/machine.rs:22-29` |
| `verdict_kind` (detail, `done`) | `grounded`, `no_sop_match` | `state/machine.rs:66-79` |
| `citations.status` (event SSE) | `matched`, `no_sop_match` | `sessions.rs:463-470` |
| `message.citations.status` | `matched`, `no_sop_match`, `none` | `sessions.rs:573-577` |
| `review_status` | `pending_review`, `approved`, `rejected` | `api/models.rs:155-161,210-222` |
| `decision` (review request) | `approved`, `rejected` | `handlers/admin.rs:348-354` |
| `status` (gap) | `open`, `triaged`, `resolved`, `dismissed` | `handlers/gaps.rs:20-31` |
| `role` | `user_kantor`, `admin_sop` | `auth/rbac.rs:10-11` |

**Aturan:** tipe TypeScript memakai union literal persis tabel ini; tidak ada normalisasi di klien (tidak ada pemetaan `triaged → in_progress` atau sebaliknya). Uji unit `wire-literals.test.ts` (Task 4) mengunci setiap nilai.

---

## 1. Tujuan, Batasan & Non-Goals

### 1.1 Tujuan

1. **Satu aplikasi intranet mandiri** untuk siklus kerja engineer NOC/MO NCX: masuk → pilih segmen → ceritakan gejala → baca analisa bersitasi → konfirmasi → terima vonis + langkah + referensi query → salin *handover note*.
2. **Kepatuhan struktural pada ADR-002:** UI hanya **menampilkan** teks SQL/CLI/XML sebagai referensi siap salin. Tidak ada tombol, *deep link*, atau *command* yang mengeksekusi apa pun ke Oracle/Siebel.
3. **Offline-first yang dapat dibuktikan:** nol permintaan ke host di luar origin aplikasi (font, ikon, CSS, JS ter-bundle). Dibuktikan otomatis (§6.3).
4. **Kesetaraan akses:** WCAG 2.2 AA, navigasi keyboard penuh, bebas *overflow* pada 390 px maupun desktop lebar.
5. **Kejujuran informasi:** `no_sop_match` ditampilkan sebagai *SOP-Gap tercatat*, bukan solusi karangan; error server ditampilkan dengan `request_id` tanpa membocorkan detail internal.

### 1.2 Non-Goals (eksplisit)

- **Bukan** `ncxall.my.id/dashboard`; tidak ada impor aset, cookie, sesi, tema, atau auth dari portal itu. `C:/Users/Administrator/web` tidak disentuh.
- **Bukan** alat eksekusi: tidak ada terminal, runner query, SSH/DB driver di klien.
- **Bukan** editor SOP: unggah/registrasi dokumen tetap jalur Modul #1 + `POST /api/v1/admin/ingest-results` (integrasi mesin, bukan browser).
- **Bukan** aplikasi mobile native, bukan PWA offline, bukan multi-bahasa.
- **Bukan** tempat menyimpan kredensial: tidak ada `localStorage`/`sessionStorage` untuk token (D1).

---

## 2. Arsitektur Frontend & Integrasi `triage-engine`

### 2.1 Stack & toolchain (DECIDED, D2)

Diverifikasi di mesin Windows pada 2026-11-30: `node v24.22.1`, `npm 12.0.1`, `pnpm 10.6.2`. VM `lightvela-vm` menjalankan kompilasi Rust dan `triage-api` (versi Node/npm di VM dicatat ulang pada Task 8; audit menyebut `v22.22.2`/`10.9.7`, belum diverifikasi ulang pada putaran ini). Direktori `web/` **belum ada**.

| Lapisan | Pilihan | Alasan |
| :--- | :--- | :--- |
| Runtime build | **Node 24.22.1** (Windows) | Sudah ada; tidak menambah runtime baru |
| Package manager | **pnpm 10.6.2** + `pnpm-lock.yaml` ter-commit | Deterministik; satu lockfile untuk CI |
| Framework | **React 19 + TypeScript 5 (strict)** | Ekosistem uji komponen paling matang (Testing Library) |
| Bundler | **Vite 7**, `base: "/app/"` | Dev proxy `/api`; output statis tanpa Node di produksi |
| Router | **react-router** (`createBrowserRouter`, `basename: "/app"`) | Deep-link `/app/triage/:sessionId` + guard peran |
| Styling | **CSS Modules + CSS Custom Properties** (D4) | Nol runtime CSS-in-JS; token bisa di-override tema |
| Markdown | **react-markdown + remark-gfm, tanpa `rehype-raw`** (D3) | HTML mentah tidak pernah dirender |
| Uji | **Vitest + Testing Library + Playwright** (+ `@axe-core/playwright`) | Unit/komponen cepat; E2E & a11y nyata |
| Lint/type | **ESLint (flat config) + `tsc --noEmit`** | Gate §6.2 |

**Catatan versi:** angka mayor adalah **target rentang**; versi eksak dikunci di `web/pnpm-lock.yaml` pada Task 1 dan dibuktikan `pnpm install --frozen-lockfile` (risiko `R1`).

### 2.2 Struktur direktori `web/`

```text
web/
├── index.html
├── package.json
├── pnpm-lock.yaml
├── tsconfig.json / tsconfig.node.json
├── vite.config.ts          # base: "/app/", proxy /api, coverage thresholds
├── eslint.config.js
├── playwright.config.ts
├── scripts/check-offline-bundle.mjs
└── src/
    ├── main.tsx
    ├── assets/fonts/       # woff2 + LICENSE (OFL) — diimpor agar Vite mem-hash ke /app/assets/*
    ├── app/                # router, guards, AppShell, error boundary
    ├── lib/
    │   ├── api/            # authFetch.ts, client.ts, types.ts, auth.ts, sessions.ts, admin.ts, assets.ts, limits.ts
    │   ├── auth/           # store.ts (memory-only), cleanup-registry.ts
    │   ├── sse.ts          # parser ReadableStream + AbortController (via authFetch)
    │   └── format/
    ├── components/         # AuthenticatedImage, CodeBlock, Markdown, Lightbox, StateView, ErrorBanner
    ├── features/
    │   ├── auth/
    │   ├── triage/
    │   └── admin/
    └── styles/             # tokens.css, global.css, *.module.css
```

**Font wajib diimpor sebagai aset** (`src/assets/fonts/*.woff2`), **bukan** `public/fonts/`: dengan begitu Vite mem-hash ke `/app/assets/*` dan mendapat `immutable` dari aturan cache §2.3, bukan tertahan `no-store` global `router.rs:92-94`.

### 2.3 Kontrak mount same-origin `/app` (Task 0, DECIDED D5)

**Kondisi awal yang terbukti:** `router.rs:19-77` **tidak** punya rute `/app`; tidak ada `ServeDir`/`ServeFile`; `tower-http` belum menjadi dependensi langsung (`crates/triage-engine/Cargo.toml:7-38`) meski `0.6.11` ada di `Cargo.lock:4370-4386` sebagai transitif. `portal_static_dir` sudah ada, wajib absolut, default `None` (`config.rs:209,467,527-530`, `tests/config_test.rs:59`).

**ServeDir mentah tidak cukup.** Ia mengikuti symlink dan fallback global dapat menyamarkan file hilang sebagai `200 text/html`. Karena itu `static_portal.rs` wajib memakai handler sendiri dengan lima aturan berikut, dieksekusi **berurutan**:

| # | Aturan | Perilaku |
| :--- | :--- | :--- |
| **S1** | Pre-check path **sebelum** menyentuh disk: tolak raw maupun percent-decoded yang memuat `..`, `%2e`, backslash (`U+005C`), NUL (`U+0000`), atau `:` | `404` + `Cache-Control: no-store` |
| **S2** | Untuk kandidat file: `tokio::fs::canonicalize`, lalu wajib `starts_with(canonical_root)` **dan** `is_file()` — pola yang sama dengan `assets.rs:117-138` | Gagal → `404` (symlink escape tertutup) |
| **S3** | Fallback `index.html` **hanya** untuk path navigasi tanpa ekstensi file. Request ke `/app/assets/*` atau path berekstensi statis (`.js`, `.css`, `.woff2`, `.png`, `.map`, dst.) yang tidak ditemukan | `404` + `no-store`; **tidak pernah** fallback HTML |
| **S4** | `Cache-Control: public, max-age=31536000, immutable` **hanya bila** `status == 200` **dan** path di bawah `/app/assets/` **dan** `Content-Type` bukan `text/html` | Selain itu `no-cache`/`no-store` sesuai tabel |
| **S5** | Direktori statis atau `index.html` hilang | `404`/`500` bersih, **tidak panic**, `no-store` |

**Matriks cache:**

| Kondisi respons | `Cache-Control` |
| :--- | :--- |
| `200` + `/app/assets/**` + bukan `text/html` | `public, max-age=31536000, immutable` |
| `200` `index.html` (langsung atau fallback SPA) | `no-cache` |
| `404` dari S1/S2/S3 atau S5 | `no-store` |
| file statis lain `200` di luar `/app/assets/` | `no-cache` |

**Rute & header:**

| Aspek | Ketetapan |
| :--- | :--- |
| Aktivasi | Hanya bila `portal_static_dir = Some(dir)`; `None` → nol rute `/app` (perilaku hari ini) |
| Rute | `GET /app` dan `GET /app/{*path}` |
| CSP (hanya `/app/**`) | `default-src 'self'; img-src 'self' blob:; style-src 'self'; script-src 'self'; connect-src 'self'; font-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'self'; object-src 'none'` |
| Header lain | `X-Content-Type-Options: nosniff` + `X-Frame-Options: DENY` + `Referrer-Policy: no-referrer` (sudah global, `router.rs:80-96`) |
| API | Semua `/api/v1/*`, `/healthz`, `/readyz` tidak berubah; tanpa CORS tambahan |

**Konsekuensi keras bagi UI:** `style-src 'self'` (tanpa `'unsafe-inline'`) memblokir atribut `style="..."` **dan** `<style>` inline. Karena itu: (a) token tema di-set lewat kelas pada `<html data-theme="dark">`; (b) ESLint `no-restricted-syntax` melarang `JSXAttribute[name.name='style']`; (c) fallback `<textarea>` untuk Copy wajib memakai kelas `.sr-only` dari `global.css`, **bukan** `setAttribute("style", ...)`; (d) lebar/posisi dinamis memakai kelas atau elemen native `<dialog>`/`<progress>`.

### 2.4 Dev proxy (tanpa CORS)

`vite.config.ts`: `base: "/app/"`, `server.host = "127.0.0.1"`, `server.proxy = { "/api": { target: "http://127.0.0.1:8080", changeOrigin: false } }`. Tidak ada header CORS di sisi Rust. Pengembangan **wajib** lewat proxy ini.

### 2.5 Model penyajian

Produksi = **satu proses Rust** (`triage-api`) yang melayani API **dan** `web/dist` di origin yang sama. Tidak ada Nginx wajib, tidak ada server Node di produksi. `web/dist` tidak di-commit (`.gitignore` sudah mengabaikan `dist/` rekursif; Task 1 menambah `web/node_modules/`, `web/coverage/`, `web/test-results/`, `web/playwright-report/`).

---

## 3. Peta Halaman, Alur UX & RBAC

### 3.1 Peta rute klien & aturan redirect

| Rute | Halaman | Peran | Guard |
| :--- | :--- | :--- | :--- |
| `/app/login` | Login Kantor | publik | Sudah punya sesi valid → redirect (`next` bila sah, selain itu `/app/triage`) |
| `/app` | *Dispatcher* | semua | **semua peran → `/app/triage`** |
| `/app/triage` | Workspace Triage (tanpa sesi aktif) | semua | Bearer wajib |
| `/app/triage/:sessionId` | Workspace Triage (sesi terpilih) | semua | 404 server → "sesi tidak ditemukan" |
| `/app/admin/documents` | Registry Dokumen SOP | `admin_sop` | `RequireRole` + nav disembunyikan |
| `/app/admin/assets` | Antrean Review Aset | `admin_sop` | idem |
| `/app/admin/gaps` | Backlog SOP-Gap | `admin_sop` | idem |
| `/app/admin/audit` | Audit Log & Verifikasi Rantai | `admin_sop` | idem |
| `*` | 404 | semua | — |

**Redirect pasca-login diseragamkan: semua peran → `/app/triage`.** `admin_sop` tidak "dilempar" ke panel admin; ia menavigasi sendiri lewat nav. Satu aturan, tiga dokumen, tanpa pengecualian.

**Validasi `?next=` (wajib, di satu util `safeNext()`):** terima hanya string yang (a) diawali **tepat satu** `/` (tolak `//host`, tolak tanpa `/`), (b) tidak memuat skema (`http:`, `https:`, `javascript:`, `data:`), (c) tidak memuat whitespace/control, (d) dinormalisasi: buang prefix `/app` satu kali sebelum dipasang ke `basename`, sehingga tidak pernah lahir `/app/app/...`. Gagal → jatuh ke `/app/triage`.

### 3.2 Login Kantor (`/app/login`)

- Form: `username`, `password`, tombol *Masuk*; fokus awal `username`; `autocomplete="username"`/`"current-password"`.
- Sukses `200`: simpan token **di memori** (D1), `user.role`; redirect ke `safeNext()` bila sah, selain itu `/app/triage`.
- `401 INVALID_CREDENTIALS`: "Username atau password salah" (generik).
- `423 ACCOUNT_LOCKED`: hitung-mundur dari `details.locked_until` (K2).
- `429 RATE_LIMITED`: hitung-mundur dari `details.retry_after_secs`; submit nonaktif sampai habis.
- `503 DEPENDENCY_UNAVAILABLE`: "Layanan belum siap" + `request_id` + *Coba lagi*.
- Kata sandi tidak pernah di-log, tidak masuk state global, field di-*clear* setelah gagal.

### 3.3 Workspace Triage (`/app/triage`, `/app/triage/:sessionId`)

#### 3.3.1 Sidebar Riwayat Sesi
- `GET /api/v1/sessions?limit=25&cursor=&include_closed=` → `{items: SessionSummaryDto[], next_cursor}`.
- Baris: `session_id` (potong 8 + tooltip), `stage`, `segment`, `turn_count`, `updated_at`, badge *tertutup* bila `closed_at`.
- Filter **Aktif** / **Semua**; *Muat lagi* memakai `next_cursor` (keyset, tanpa nomor halaman).
- **Sesi baru**: `POST /api/v1/sessions {segment?}` → `201`; `429 {code:SESSION_LIMIT}` → dialog "Batas 3 sesi aktif" + daftar sesi terbuka + aksi tutup (K3).
- **Tutup sesi**: `POST /api/v1/sessions/{id}/close` → `{session_id, closed_at, already_closed}`; idempoten (`already_closed=true` tetap sukses).
- Sesi tertutup: composer dikunci; deteksi wajib lewat **`error.details?.reason === "SESSION_CLOSED"`** (`sessions.rs:55-58`), bukan pencocokan substring pesan.

#### 3.3.2 Guided Empty State
- Empat chip: **EBIS**, **RETAIL**, **WIBS**, **GENERAL** + 3 contoh gejala statis per segmen.
- Klik chip → `POST /sessions {segment}` → navigasi `/app/triage/{session_id}`, textarea fokus.
- Tidak ada janji SOP di luar korpus.

#### 3.3.3 4-Stage Progress Bar & Slot Tracker
- Empat tahap: **INTERVIEW → ANALYZE → CONFIRM → VERDICT** (`stage` wire = §0.2). Sumber kebenaran = `SessionDetailResponse.stage` dan event `stage`.
- Badge **Fast Path** bila `fast_path=true`.
- Slot tracker merender `slots.missing[]` apa adanya; nilai yang dikenali: `segment`, `environment`, `symptom` (`state/slots.rs:139-156`). Label: *Segmen*, *Environment (prod/cons/sit)*, *Gejala*. Nilai tak dikenal dirender apa adanya.
- `verdict_kind` dirender dari wire §0.2: `grounded` → *Bersitasi SOP*, `no_sop_match` → *Tanpa SOP (Gap)*.

#### 3.3.4 Chat & Paste Log Drawer
- **Pesan**: `<textarea>` dengan penghitung **sisa byte UTF-8** terhadap **16 KiB** (`TextEncoder().encode(text).length`, `MAX_CONTENT_BYTES` `sessions.rs:46`), bukan jumlah karakter. Kirim nonaktif bila kosong/melebihi.
- **Semantik Enter:** di composer chat, `Enter` = kirim, `Shift+Enter` = baris baru. Di `PasteLogDrawer`, `Enter` **tetap** baris baru (tidak mengirim); kirim hanya lewat tombol atau `Ctrl+Enter` yang diberi label eksplisit.
- **Paste Log** (drawer): batas **200 KiB** (`MAX_LOG_PASTE_BYTES`, `sessions.rs:47`); badge wajib: *"Log akan otomatis di-scrub dari password/token sebelum diproses."* (benar: server menjalankan `scrub_secrets`).
- Kirim: `POST /api/v1/sessions/{id}/messages` body `{content, log_paste?}`; default SSE (`stream` default `true`, `sessions.rs:827`).
- **Batalkan** → `AbortController.abort()`; UI kembali siap tanpa menghapus pesan yang sudah tampil.
- `409 STAGE_CONFLICT {details.reason:"TURN_IN_FLIGHT"}` → banner "Giliran sebelumnya masih diproses" + *Coba lagi* (tanpa auto-retry).
- `413 PAYLOAD_TOO_LARGE` → tandai field yang melebihi (pesan vs log).
- `422` (`LOOP_BUDGET_EXHAUSTED`, `NO_PROGRESS`, `STAGE_STALLED`, `SLOT_INCOMPLETE`, `SESSION_TOKEN_BUDGET_EXHAUSTED`) → **hanya muncul sebagai HTTP JSON pada jalur pre-turn**; bila terjadi **di dalam** turn, bentuknya `event: error` (§3.3.5).
- `notice` (`ZERO_DB_REFUSAL`, `INJECTION_REFUSED`, `PROVIDER_FALLBACK`, `CONTEXT_COMPACTED`) → kartu peringatan di dalam alur; `message` dirender sebagai teks biasa.

#### 3.3.5 Kontrak SSE klien (termasuk jalur error)
- Transport: `authFetch` `POST` + `ReadableStream` (`getReader()`) + `TextDecoder`; **bukan** `EventSource`.
- **Dua kelas kegagalan yang berbeda bentuk:**
  1. **Pre-turn (HTTP non-2xx JSON `ErrorEnvelope`):** auth, 404 sesi, `409 SESSION_CLOSED`/`TURN_IN_FLIGHT`, `413`, `429`. Body dibaca sebelum parser stream dimulai; `details` **tersedia**.
  2. **In-turn (HTTP `200 text/event-stream`):** `event: error {code, message, request_id}` lalu `event: done {partial:true}`. `ErrorEvent` **tidak memiliki** `details` (`sse.rs:120-126`), sehingga UI tidak boleh mengandalkan `details.reason` pada jalur ini. Berlaku untuk `STAGE_STALLED`, `SLOT_INCOMPLETE`, `STAGE_CONFLICT` (`NO_PENDING_ANALYSIS`), `MODEL_UNAVAILABLE`, `DEPENDENCY_UNAVAILABLE`, `INTERNAL`, `TURN_TIMEOUT` (`sessions.rs:843-855`).
- Urutan normal: `stage → slots → token → [citations] → [notice] → done` (`sessions.rs:678-716`).
- `done` = terminal; reader di-`cancel()`; event setelah `done` diabaikan. EOF tanpa `done` → UI menandai *partial* + tombol *Muat ulang sesi*.
- `tool_call`/`tool_result` didefinisikan (`sse.rs:90-107`) tetapi tidak dipancarkan jalur turn saat ini; parser mengenalinya, UI tidak bergantung padanya.
- `aria-live="polite"` pada wadah jawaban; `role="log"` pada daftar pesan.

### 3.4 Sitasi SOP, Blok Referensi CLI/SQL & Screenshot

- Kartu sitasi dari `citations` (bentuk berbeda per endpoint — §5.1): `source_filename`, `section_heading`, `segment`, `doc_version`; `doc_id`/`content_sha256` dipotong + tooltip.
- **Fenced code block → `CodeBlock`**: label bahasa, tombol **Copy**, banner tetap **"Referensi advisory — verifikasi manual sebelum dijalankan."**
- **Inline code tetap ringan**: override `pre` (bukan `code`) di `react-markdown`, sehingga `ORA-01017` inline tetap `<code>` monospace **tanpa** tombol Copy/banner. Hanya blok berpagar yang mendapat banner.
- **Copy**: Clipboard API; fallback `<textarea class="sr-only">` + `execCommand("copy")` — **tanpa** atribut `style` (CSP).
- **Dilarang** tombol/menu "Jalankan", "Eksekusi", "Kirim ke server", atau tautan ke `sqlplus`/`ssh` (uji negatif §6.1).
- `urlTransform`: hanya `http`/`https`/`mailto` + path relatif; **tolak** `//` (protocol-relative), skema lain, dan string ber-whitespace/control.
- Thumbnail **hanya** untuk `asset_ids` pada `hits[]` (server sudah memfilter `approved`); `AuthenticatedImage` (`fetch` + Bearer → `blob:`) dengan `revokeObjectURL` pada cleanup/ganti/logout.
- Lightbox: `<dialog>` native, `Esc` menutup, fokus kembali ke pemicu, `aria-label` dari `caption` + `section_heading`.
- **`no_sop_match`:** panel jujur — "Tidak ada SOP yang cocok. Pertanyaan ini dicatat sebagai **SOP-Gap** untuk ditinjau Admin." Nol langkah rekaan, nol sitasi palsu.

### 3.5 Auto Handover Note

- Tombol aktif **hanya** saat `stage === "VERDICT"`; selain itu nonaktif + tooltip.
- `POST /api/v1/sessions/{id}/handover` → `201 {handover_id, markdown, citations}` di mana **`citations` = `CitationHit[]`** (`sessions.rs:949`), **bukan** envelope analisa.
- `409 STAGE_CONFLICT` (pesan "a handover note is only available at VERDICT", `sessions.rs:918-921`) → nonaktifkan tombol + segarkan detail.
- Markdown dirender aman (D3); **Copy Markdown** menyalin teks mentah; modal `<dialog>` dengan fokus terperangkap dan `Esc`.

### 3.6 Panel Admin (`admin_sop` only)

#### 3.6.1 Dokumen SOP — `/app/admin/documents`
- `GET /api/v1/admin/documents?segment=&source_type=&q=&include_archived=&limit=&cursor=` → `{items: DocumentSummaryDto[], next_cursor}`.
- Filter memakai wire §0.2: `segment` = `EBIS|RETAIL|WIBS|GENERAL`, `source_type` = `sop|domain_pack`.
- Kolom: `source_filename`, `segment`, `source_type`, `active_version`, `latest_ingested_version`, `chunk_count`, `valid_from`, status arsip; `q` di-trim server (kosong = tanpa filter).
- **Duplikat judul:** `GET /admin/documents/similar?title=&segment=&limit=5` → `{items: SimilarDocumentDto[]}`; tampilkan `score` + `doc_version`.
- **Konsistensi:** `GET /admin/documents/{doc_id}/consistency` → `{doc_id, consistent, registry_version, vector_version}`; `consistent=false` → badge merah + saran re-ingest lewat Modul #1 (tanpa aksi UI).
- **Arsipkan:** `POST /admin/documents/{doc_id}/archive` dengan dialog konfirmasi menyebut `source_filename` + `active_version`; hasil `{doc_id, archived, points_deactivated}`.

#### 3.6.2 Antrean Review Aset — `/app/admin/assets`
- `GET /admin/assets?review_status=&doc_id=&limit=&cursor=`; filter wire `pending_review|approved|rejected` (default tampilan `pending_review`).
- Pratinjau via `GET /admin/assets/{asset_id}/preview` memakai `AuthenticatedImage`; header `X-Review-Status` dibaca dari respons `fetch` eksplisit dan ditampilkan sebagai badge (`assets.rs:77-79,143`).
- **Aksi review:** `POST /admin/assets/{asset_id}/review` body **`{"decision":"approved"|"rejected", "note"?}`** (K7; `parse_review_decision` menolak nilai lain dengan `400`). Label tombol tetap *Setujui*/*Tolak*; catatan wajib saat menolak (validasi klien).
- `409 REVIEW_CONFLICT` → "Aset sudah ditinjau pengguna lain" + segarkan baris, tanpa auto-retry.
- Rasio aspek dipertahankan (`object-fit: contain`), tanpa memuat ulang seluruh tabel.

#### 3.6.3 Backlog SOP-Gap — `/app/admin/gaps`
- `GET /admin/gaps?status=&segment=&limit=&cursor=` → `{items: GapSummaryDto[], next_cursor}`; kolom `query_text` (clamp 2 baris + tooltip), `segment`, `status`, `occurrence_count`, `created_at`, `updated_at`, `session_id`.
- **Ubah status:** `PATCH /admin/gaps/{gap_id}` body `{"status": "open"|"triaged"|"resolved"|"dismissed"}` — **wire `triaged`, bukan `in_progress`** (K6). Transisi UI: `open → triaged → resolved | dismissed`; label `triaged` = *Ditriage (sedang ditindaklanjuti)*.
- `404 GAP_NOT_FOUND` → hapus baris + banner; `400 INVALID_ARGUMENT` → tolak di klien sebelum kirim (union literal).

#### 3.6.4 Audit Log & Verifikasi Rantai — `/app/admin/audit`
- `GET /admin/audit?from_seq=&to_seq=&limit=&cursor=` (K4) → `{items: AuditRecordDto[], next_cursor}`; kolom `seq`, `event_type`, `actor_user_id`, `session_id`, `request_id`, `recorded_at`, `record_hash`/`prev_hash` (potong). `payload` di drawer sebagai JSON read-only `<pre>`.
- **Verifikasi rantai** `GET /admin/audit/verify?from_seq=&to_seq=`: `from_seq`/`to_seq` adalah **integer ≥ 1** (BIGSERIAL 1-based; server juga `max(1)`, `audit.rs:94`).
  - **Rantai utuh → HTTP `200`** `{checked, first_broken_seq: null, head_hash}` → banner hijau.
  - **Rantai rusak → HTTP `500 AUDIT_CHAIN_BROKEN`** (bukan `200`), dengan `error.details.first_broken_seq` dan `error.details.checked` (`audit.rs:96-105`). UI membaca kedua detail itu untuk menampilkan `seq` pertama yang rusak + jumlah record diperiksa, **tetap** menampilkan `request_id`. Tidak ada aksi perbaikan dari UI.
  - `first_broken_seq` pada body `200` hanya mungkin `null`; nilai non-null selalu datang dari jalur `500`.

### 3.7 Matriks peran

| Kemampuan | `user_kantor` | `admin_sop` |
| :--- | :---: | :---: |
| Login, `/me`, logout, refresh | ya | ya |
| Sesi milik sendiri (list/detail/messages/close/handover) | ya | ya |
| Aset `approved` via `/api/v1/assets/{id}` | ya | ya |
| Panel Dokumen / Aset / Gap / Audit | tidak (`403` ditangani, nav tersembunyi) | ya |
| Pratinjau aset non-`approved` | tidak | ya |

**Prinsip:** server adalah otoritas (`AuthUser`/`RequireAdmin`). Guard klien hanya UX; `403` selalu dianggap kondisi normal.

---

## 4. Arah Visual OpenDesign, Aksesibilitas (WCAG 2.2 AA) & Responsivitas

### 4.1 Arah estetika — *clinical operations console*

1. **Hierarki lewat kepadatan, bukan warna.** Satu aksen biru kantor; warna semantik hanya untuk status.
2. **Kode adalah warga kelas satu.** Blok berpagar memakai monospace, latar gelap, dan banner advisory; inline code tetap ringan.
3. **Keadaan sistem selalu terlihat.** Empat keadaan eksplisit: *idle*, *memuat* (skeleton), *kosong* (dengan alasan), *gagal* (dengan `request_id`). Tidak ada indikator proses tanpa teks.

### 4.2 Design Tokens (DECIDED, D4)

Didefinisikan di `web/src/styles/tokens.css`; tema gelap menimpa lewat `html[data-theme="dark"]`. **Tidak ada warna hard-coded di komponen.**

| Grup | Token | Nilai (terang) | Gelap |
| :--- | :--- | :--- | :--- |
| Permukaan | `--surface-canvas` | `#F7F8FA` | `#0B1220` |
| | `--surface-raised` | `#FFFFFF` | `#131C2B` |
| | `--surface-sunken` | `#EEF1F5` | `#0F172A` |
| Garis | `--border-subtle` | `#DCE1E8` | `#243247` |
| | `--border-strong` | `#B9C2CE` | `#3A4A62` |
| | **`--border-control`** | **`#737F91`** (≥ 3:1 di atas putih) | **`#64748B`** |
| Teks | `--text-primary` | `#101828` | `#E6EDF6` |
| | `--text-secondary` | `#475467` | `#A8B4C6` |
| | **`--text-muted`** | **`#525D70`** (≈ 5.87:1 di atas `--surface-sunken`) | `#8A97AC` |
| Aksen | `--accent` | `#1F4E79` | `#5A9BD8` |
| | `--accent-hover` | `#17405F` | `#7CB2E4` |
| | `--focus-ring` | `#2563EB` | `#93C5FD` |
| Semantik | `--ok-fg` / `--ok-bg` | `#1E7B4D` / `#E6F4EC` | `#7BD3A6` / `#0F2A1D` |
| | `--warn-fg` / `--warn-bg` | `#8A5A00` / `#FFF4D6` | `#F2C766` / `#2B2109` |
| | `--danger-fg` / `--danger-bg` | `#B42318` / `#FDECEA` | `#FCA5A5` / `#2C1213` |
| | `--info-fg` / `--info-bg` | `#1F4E79` / `#E8F0F7` | `#9EC5E8` / `#12233A` |
| Stage | `--stage-interview` | **`#4A5568`** (≈ 6.6:1 di atas `--surface-sunken`) | `#94A3B8` |
| | `--stage-analyze` | `#1F4E79` | `#5A9BD8` |
| | `--stage-confirm` | `#8A5A00` | `#F2C766` |
| | `--stage-verdict` | `#1E7B4D` | `#7BD3A6` |
| Kode | `--code-bg` / `--code-fg` | `#0F172A` / `#E2E8F0` | `#060B14` / `#DCE6F2` |
| Spasi | `--space-1..8` | `4, 8, 12, 16, 24, 32, 48, 64 px` | sama |
| Radius | `--radius-sm/md/lg` | `4 / 8 / 12 px` | sama |
| Tipografi | `--font-sans` | `"Inter", system-ui, sans-serif` | sama |
| | `--font-mono` | `"JetBrains Mono", ui-monospace, monospace` | sama |
| | `--text-xs..2xl` | `12 / 13 / 14 / 16 / 18 / 22 px`, line-height 1.5 | sama |
| Bayangan | `--shadow-1`/`--shadow-2` | `0 1px 2px rgba(16,24,40,.06)` / `0 8px 24px rgba(16,24,40,.12)` | lebih pekat |

**Kontras:** nilai `--text-muted` dan `--stage-interview` **diubah** pada v2 karena kombinasi v1 berada di bawah 4.5:1 pada `--surface-sunken`; angka ≈ 5.87:1 / ≈ 6.6:1 dihitung dengan rumus kontras WCAG 2.x dari nilai heksadesimal di tabel, dan tetap **wajib** diverifikasi `@axe-core/playwright` (bukan diklaim manual). `--border-control` menutup WCAG 1.4.11 untuk batas input/form (≥ 3:1).

**Font:** `Inter` + `JetBrains Mono` di-bundle lokal sebagai `.woff2` **diimpor dari `web/src/assets/fonts/`** (Vite mem-hash → `/app/assets/*`, cache `immutable`) + `LICENSE-OFL.txt`; `font-display: swap`; nol `fonts.googleapis.com`/`fonts.gstatic.com`/`cdn.*`.

**Monospace wajib** untuk: `ORA-*`/`SBL-*`/`PLS-*`, CLI, SQL, XML, hash, `request_id`, `session_id`, `gap_id`.

### 4.3 Aksesibilitas — WCAG 2.2 AA (mengikat)

| Butir | Kewajiban |
| :--- | :--- |
| Kontras (1.4.3/1.4.11) | Teks ≥ 4.5:1; teks besar, batas komponen (`--border-control`), fokus ≥ 3:1; diverifikasi axe-core |
| Fokus (2.4.7/2.4.11) | `outline: 2px solid var(--focus-ring)` + offset 2px; tidak pernah `outline: none` tanpa pengganti; tidak terpotong `overflow` |
| Keyboard (2.1.1) | Alur penuh tanpa mouse; `Esc` menutup drawer/modal; `Enter` mengirim **hanya** di composer chat (§3.3.4); `Tab` urut visual |
| Tidak bergantung warna (1.4.1) | Status = ikon/bentuk + label, bukan warna saja |
| Nama & peran (4.1.2) | Kontrol punya label nyata/`aria-label`; ikon dekoratif `aria-hidden` |
| Streaming (4.1.3) | `aria-live="polite"`, `aria-atomic="false"`, `role="log"`; **tidak** assertive |
| Target sentuh (2.5.8) | ≥ 24×24 px |
| Zoom/reflow (1.4.10) | 320 px tanpa scroll horizontal; 200% zoom terbaca |
| Gerak (2.3.3) | Transisi ≤ 150 ms `opacity`/`transform`; hormati `prefers-reduced-motion` |
| Bahasa | `<html lang="id">`; istilah Siebel/Oracle tidak diterjemahkan (D7) |

### 4.4 Responsivitas

Breakpoint: `< 640`, `640–1023`, `≥ 1024`, `≥ 1440`.
- **390 px:** satu kolom; sidebar = drawer; stage bar = 4 titik + label aktif; tabel admin = kartu bertumpuk; blok kode `overflow-x: auto` (halaman tidak melebar).
- **Desktop:** sidebar 280 px, percakapan maksimal `72ch`, panel sitasi kanan (≥ 1280 px) atau di bawah jawaban.
- Tanpa `overflow` horizontal pada `body` di lebar mana pun (diuji Playwright).

---

## 5. Keamanan Frontend, Error Handling & Kontrak API

### 5.1 Matriks 25 rute (kontrak aktual)

Sumber: `router.rs:21-72`. Auth: `public`, `bearer` (`AuthUser`), `admin` (`RequireAdmin`). Semua error non-2xx = `ErrorEnvelope` (kecuali `/readyz` yang memakai bentuk setara tanpa `details`).

| # | Method | Path | Auth | Request | Sukses | Error utama |
| :---: | :--- | :--- | :--- | :--- | :--- | :--- |
| 1 | GET | `/healthz` | public | — | 200 `{status, version}` | — |
| 2 | GET | `/readyz` | public | — | 200 `{status:"ready"}` | 503 `DEPENDENCY_UNAVAILABLE` |
| 3 | POST | `/api/v1/auth/login` | public | `{username, password}` | 200 `TokenResponse` | 401 `INVALID_CREDENTIALS`, 423 `ACCOUNT_LOCKED`, 429 `RATE_LIMITED` |
| 4 | POST | `/api/v1/auth/refresh` | public | `{refresh_token}` | 200 `TokenResponse` (rotasi) | 401 `INVALID_REFRESH_TOKEN`, 401 `REFRESH_REUSE_DETECTED` |
| 5 | POST | `/api/v1/auth/logout` | bearer | `{refresh_token?}` opsional | **204** | 401 |
| 6 | GET | `/api/v1/auth/me` | bearer | — | 200 `MeResponse` | 401 |
| 7 | GET | `/api/v1/sessions` | bearer | `?limit=&cursor=&include_closed=` | 200 `{items, next_cursor}` | 401, 400 |
| 8 | POST | `/api/v1/sessions` | bearer | `{segment?}` (`EBIS|RETAIL|WIBS|GENERAL`) | **201** `SessionCreatedResponse` | 429 `SESSION_LIMIT` |
| 9 | GET | `/api/v1/sessions/{session_id}` | bearer | `?after_turn=` | 200 `SessionDetailResponse` | 404 `SESSION_NOT_FOUND` |
| 10 | POST | `/api/v1/sessions/{session_id}/messages` | bearer | `{content, log_paste?}` + `?stream=` | 200 SSE (default) **atau** 200 `TurnResponse` (`stream=false`); error in-turn = 200 SSE `event: error` | 409 `STAGE_CONFLICT`, 413, 429, 504 (hanya non-SSE) |
| 11 | POST | `/api/v1/sessions/{session_id}/close` | bearer | — | 200 `CloseSessionResponse` | 404 |
| 12 | POST | `/api/v1/sessions/{session_id}/handover` | bearer | — | **201** `HandoverResponse` (`citations: CitationHit[]`) | 409 `STAGE_CONFLICT` (belum VERDICT) |
| 13 | POST | `/api/v1/admin/ingest-results` | admin | `IngestRegisterRequest` | 201 `RegisterIngestResponse` | 409 `STALE_VERSION_REJECTED`, 409 `SCHEMA_MISMATCH`, 413 — **tidak dipakai UI V1** (§1.2, §7 D8, §8.2) |
| 14 | GET | `/api/v1/admin/documents` | admin | `?segment=&source_type=&q=&include_archived=&limit=&cursor=` | 200 `DocumentListResponse` | 400, 403 |
| 15 | GET | `/api/v1/admin/documents/similar` | admin | `?title=&segment=&limit=` | 200 `SimilarDocumentResponse` | 400 (judul kosong), 403 |
| 16 | GET | `/api/v1/admin/documents/{doc_id}/consistency` | admin | — | 200 `ConsistencyResponse` | 404 `DOCUMENT_NOT_FOUND` |
| 17 | POST | `/api/v1/admin/documents/{doc_id}/archive` | admin | — | 200 `ArchiveDocumentResponse` | 404 |
| 18 | GET | `/api/v1/assets/{asset_id}` | bearer | — | 200 byte + `ETag` (hanya `approved`) | 404 `ASSET_NOT_FOUND` (termasuk pending/rejected) |
| 19 | GET | `/api/v1/admin/assets` | admin | `?review_status=&doc_id=&limit=&cursor=` (`pending_review|approved|rejected`) | 200 `AssetListResponse` | 400, 403 |
| 20 | GET | `/api/v1/admin/assets/{asset_id}/preview` | admin | — | 200 byte + `X-Review-Status` | 404 |
| 21 | POST | `/api/v1/admin/assets/{asset_id}/review` | admin | `{decision: "approved"|"rejected", note?}` | 200 `ReviewAssetResponse` | 400 (decision lain), 404, 409 `REVIEW_CONFLICT` |
| 22 | GET | `/api/v1/admin/gaps` | admin | `?status=&segment=&limit=&cursor=` (`open|triaged|resolved|dismissed`) | 200 `GapListResponse` | 400, 403 |
| 23 | PATCH | `/api/v1/admin/gaps/{gap_id}` | admin | `{status: "open"|"triaged"|"resolved"|"dismissed"}` | 200 `GapPatchResponse` | 400 (mis. `in_progress`), 404 `GAP_NOT_FOUND` |
| 24 | GET | `/api/v1/admin/audit` | admin | `?from_seq=&to_seq=&limit=&cursor=` | 200 `AuditListResponse` | 400, 403 |
| 25 | GET | `/api/v1/admin/audit/verify` | admin | `?from_seq=&to_seq=` (integer ≥ 1) | **200** `AuditVerifyResponse` **hanya** bila rantai utuh | **500 `AUDIT_CHAIN_BROKEN`** + `details.first_broken_seq`, `details.checked` |

**DTO yang mengikat UI** (`crates/triage-engine/src/api/models.rs`):

| DTO | Field | Baris |
| :--- | :--- | :--- |
| `TokenResponse` | `access_token, expires_in, refresh_token, user{user_id, username, role}` | 265-271 |
| `MeResponse` | `user_id, username, role, expires_at` | 421-427 |
| `CreateSessionRequest` | `segment?` | 286-291 |
| `SessionCreatedResponse` | `session_id, stage, slots, created_at` | 293-299 |
| `SessionSummaryDto` | `session_id, stage, segment, turn_count, created_at, updated_at, closed_at` | 320-329 |
| `SessionDetailResponse` | `session_id, segment, stage, verdict_kind, slots, fast_path, closed_at, messages[]` | 360-370 |
| `MessageDto` | `turn_index, role, content, citations?, created_at` — `citations` = **envelope analisa** (lihat bawah) | 351-358 |
| `MessageRequest` | `content, log_paste?` | 379-385 |
| `TurnResponse` | `stage, previous_stage, fast_path, reply, citations, verdict_kind, done` | 394-403 |
| `CloseSessionResponse` | `session_id, closed_at, already_closed` | 405-410 |
| `HandoverResponse` | `handover_id, markdown, citations` — `citations` = **`CitationHit[]`** | 412-417 |
| `DocumentSummaryDto` | `doc_id, source_filename, segment, source_type, active_version, latest_ingested_version, valid_from, is_archived, chunk_count, updated_at` | 65-77 |
| `SimilarDocumentDto` | `doc_id, source_filename, segment, doc_version, valid_from, score` | 102-110 |
| `ConsistencyResponse` | `doc_id, consistent, registry_version, vector_version` | 117-123 |
| `ArchiveDocumentResponse` | `doc_id, archived, points_deactivated` | 136-141 |
| `AssetSummaryDto` | `asset_id, doc_id, doc_version, mime_type, content_sha256, caption, section_heading, review_status` | 143-153 |
| `ReviewAssetRequest` / `ReviewAssetResponse` | `{decision, note?}` / `{asset_id, review_status, reviewed_at}` | 224-242 |
| `GapSummaryDto` | `gap_id, session_id, segment, query_text, status, occurrence_count, created_at, updated_at` | 448-458 |
| `GapPatchResponse` | `gap_id, status, updated_at` | 472-477 |
| `AuditRecordDto` | `seq, event_type, actor_user_id, session_id, request_id, payload, recorded_at, prev_hash, record_hash` | 489-500 |
| `AuditVerifyResponse` | `checked, first_broken_seq, head_hash` | 515-520 |
| `RegisterIngestResponse` | `doc_id, doc_version, active_version, points_upserted, points_deactivated, points_pruned, assets_registered` | 125-134 |

**Dua bentuk `citations` yang berbeda tipenya** (K8b) — kedua tipe **wajib** dideklarasikan terpisah di `types.ts`:

| Asal | Tipe wire |
| :--- | :--- |
| `MessageDto.citations` (`GET /sessions/{id}`) | `{ status: "matched" | "no_sop_match" | "none"; hits: CitationHit[]; gap: { gap_id: string; segment: "EBIS" | "RETAIL" | "WIBS" | "GENERAL"; occurrence_count: number } | null } | null` |
| `HandoverResponse.citations` (`POST /handover`) | `CitationHit[]` (flat array) |
| `CitationHit` | `{ doc_id, source_filename, segment, doc_version, section_heading, content_sha256, asset_ids: string[] }` |

**Event SSE** (`sse.rs:19-126`): `stage`, `slots`, `token`, `citations`, `notice`, `tool_call`, `tool_result`, `done`, `error` — field persis seperti `sse.rs`; `error` **tanpa** `details`. Semua payload memakai `deny_unknown_fields`.

### 5.2 Format error & matriks UX

`ErrorEnvelope` = `{ "error": { "code", "message", "request_id"?, "details"? } }` (`crates/triage-engine/src/models.rs:24-38`).

**Redaksi 500 — koreksi v2:** hanya **`INTERNAL`** dan **`CONFIG_INVALID`** yang `message`-nya diganti `"internal server error"` dan `details`-nya dibuang (`src/models.rs:43-68`). Kode 500 lain — terutama **`AUDIT_CHAIN_BROKEN`** — tetap mengirim `message` dan `details` apa adanya. Klaim v1 "semua 500 menyembunyikan detail" **salah** dan tidak boleh dipakai sebagai asumsi UI.

| Kode | HTTP | Perlakuan UI |
| :--- | :---: | :--- |
| `INVALID_ARGUMENT` | 400 | Tandai field; bila tak jelas → banner + `request_id` |
| `INVALID_CREDENTIALS` | 401 | Pesan generik di form login |
| `UNAUTHORIZED` | 401 | Refresh **sekali** (authFetch); gagal → bersihkan state → `/app/login` |
| `INVALID_REFRESH_TOKEN` | 401 | Sama, tanpa retry |
| `REFRESH_REUSE_DETECTED` | 401 | Logout paksa + cancel semua stream + revoke semua blob URL + pesan "Sesi diakhiri karena alasan keamanan" |
| `FORBIDDEN` | 403 | Halaman "Akses ditolak"; nav admin disembunyikan |
| `SESSION_NOT_FOUND`, `DOCUMENT_NOT_FOUND`, `ASSET_NOT_FOUND`, `GAP_NOT_FOUND`, `ASSET_STORAGE_UNSUPPORTED` | 404 | Empty state objek; 404 aset tidak membedakan pending/rejected |
| `STAGE_CONFLICT` | 409 | Pre-turn: baca `details.reason` — `TURN_IN_FLIGHT` → banner giliran berjalan; `SESSION_CLOSED` → kunci composer; `NO_PENDING_ANALYSIS` → minta ulang ANALYZE. In-turn: tidak ada `details`, cukup banner dari `code`+`message` |
| `STALE_VERSION_REJECTED`, `SCHEMA_MISMATCH` | 409 | Hanya ingest (bukan UI V1); bila muncul → banner + `request_id` |
| `REVIEW_CONFLICT` | 409 | "Sudah ditinjau pengguna lain" + segarkan baris |
| `SLOT_INCOMPLETE`, `STAGE_STALLED`, `LOOP_BUDGET_EXHAUSTED`, `NO_PROGRESS`, `SESSION_TOKEN_BUDGET_EXHAUSTED` | 422 (pre-turn) / 200 SSE `error` (in-turn) | Banner non-fatal + saran; sesi tetap terbuka |
| `PAYLOAD_TOO_LARGE` | 413 | Tandai field (16 KiB pesan / 200 KiB log) |
| `ACCOUNT_LOCKED` | 423 | Hitung-mundur `details.locked_until` |
| `SESSION_LIMIT` | 429 | Dialog tutup sesi lama |
| `RATE_LIMITED` | 429 | Hitung-mundur `details.retry_after_secs`; nonaktifkan aksi |
| `DEPENDENCY_UNAVAILABLE` | 503 | "Layanan belum siap" + coba lagi |
| `MODEL_UNAVAILABLE`, `PROVIDER_FALLBACK_EXHAUSTED` | 503 | Banner + satu percobaan ulang manual |
| `TURN_TIMEOUT` | 504 (non-SSE) / `error` SSE | Tandai jawaban terpotong + tombol ulangi |
| **`AUDIT_CHAIN_BROKEN`** | **500** | Banner merah; baca `details.first_broken_seq` + `details.checked`; tampilkan `request_id`; tanpa aksi perbaikan |
| `TOOL_NOT_ALLOWED`, `TOOL_VALIDATION_FAILED` | 502 | Banner "tool internal menolak permintaan" + `request_id` |
| `CONFIG_INVALID`, `INTERNAL` | 500 | Banner generik + `request_id` (message memang diredaksi) |

**SSE `event: error`** memakai tabel yang sama, tetapi hanya `code`/`message`/`request_id` yang tersedia (`sse.rs:120-126`); UI tidak boleh membaca `details` pada jalur ini.

**Setiap tampilan error menyertakan `request_id`** (body; bila absen, header `x-request-id`, `router.rs:98-121`) + tombol *Salin*. Tidak ada stack trace, path server, SQL, atau nama tabel yang tampil.

### 5.3 Matriks keamanan frontend

| Kontrol | Ketetapan | Cara dibuktikan |
| :--- | :--- | :--- |
| **Token storage** (D1) | Hanya memori modul (`src/lib/auth/store.ts`); nol `localStorage`/`sessionStorage`/`IndexedDB`/`document.cookie` | ESLint `no-restricted-globals` + test unit + grep gate |
| **`?token=` diblokir** | Klien tidak pernah membentuknya; server menolak token di query (`auth/middleware.rs:119-127` → 401) | Test URL builder + E2E memastikan `<img src>` tanpa token |
| **`authFetch()` tunggal** | Satu wrapper dipakai `client.ts`, `sse.ts`, `AuthenticatedImage`; **satu** refresh mutex global; maksimal satu retry per request | Test: 3 request 401 serentak → 1 `/auth/refresh`; SSE & gambar ikut ter-refresh |
| **Cleanup terpusat** | `cleanup-registry` menampung `AbortController` aktif + `blob:` URL aktif; logout/`REFRESH_REUSE_DETECTED` → `abort()` semua + `revokeObjectURL` semua | Test: registry kosong setelah logout; jumlah create = revoke |
| **`AuthenticatedImage`** | `authFetch` + Bearer → `blob()` → `createObjectURL`; revoke pada cleanup/ganti/logout | Test komponen menghitung revoke = create |
| **CSP** | String §2.3; hanya `/app/**` | Uji Rust header + Playwright konsol bersih |
| **Tanpa inline style** | Konsekuensi `style-src 'self'` | ESLint `no-restricted-syntax`; fallback Copy memakai `.sr-only` |
| **XSS/Markdown** (D3) | `react-markdown` tanpa `rehype-raw`; nol `dangerouslySetInnerHTML`; `urlTransform` menolak `//`, skema asing, whitespace/control | Uji unit payload HTML, `javascript:`, `//evil` |
| **Blok kode** | `<pre><code>` teks murni; Copy = Clipboard API | Uji negatif: nol elemen eksekusi |
| **AbortController** | Semua fetch/read dibatalkan pada unmount, ganti sesi, logout, Batalkan | Test tanpa `setState` setelah unmount |
| **CSRF** | Tidak ada cookie; mutasi memakai `Authorization` | Desain + tidak ada CORS |
| **Clickjacking** | `X-Frame-Options: DENY` + `frame-ancestors 'none'` | Uji header Rust |
| **Rahasia** | Tidak ada token/kredensial di log/URL/error UI | `gitleaks` + review diff |
| **Advisory-only** | Nol tombol eksekusi; banner pada setiap blok berpagar | Uji negatif DOM |

### 5.4 Kontrak `authFetch`

- Base relatif `/api/v1/...`; **tidak ada** base absolut (melanggar `connect-src 'self'`).
- Header: `Authorization: Bearer <access>`, `Accept` sesuai (`application/json` / `text/event-stream`), `Content-Type` hanya bila ada body.
- `x-request-id` tidak dikirim klien; hanya dibaca untuk ditampilkan.
- `401` → satu refresh (mutex) → ulangi **sekali**; gagal/refresh gagal → `clear()` + cleanup registry + `/app/login`.
- Respons non-JSON → `ApiError` sintetis; jangan `JSON.parse` tanpa guard.

---

## 6. Strategi Pengujian & Quality Gates

### 6.1 Piramida uji & cakupan coverage

| Lapis | Alat | Cakupan minimum |
| :--- | :--- | :--- |
| Unit (`src/lib/`) | Vitest | `authFetch` (retry 401, mutex, antrean), parsing `ErrorEnvelope`, `sse.ts` (chunk terpotong, `data:` ganda, komentar, `done` terminal, EOF tanpa `done`, `event: error` tanpa `details`), `safeNext()`, `wire-literals.test.ts` |
| Komponen (`src/components/`) | Vitest + Testing Library | `AuthenticatedImage` (revoke lifecycle), `CodeBlock` (copy + banner, inline tanpa banner), `Markdown` (XSS + `//`), `StageProgress`, `SlotTracker`, `Composer` (batas byte UTF-8, Enter/Shift+Enter), `LoginPage` (401/423/429) |
| Integrasi fitur | Vitest + MSW | Urutan `stage→slots→token→citations→done`; `error→done{partial}` dengan HTTP 200; `409` pre-turn; `429 SESSION_LIMIT`; `500 AUDIT_CHAIN_BROKEN` + details |
| E2E | Playwright + `@axe-core/playwright` | Login→triage→VERDICT→handover; admin review (`approved`/`rejected`) & audit verify; 390 px; **nol** request lintas origin; nol pelanggaran CSP/axe |
| Rust | `cargo test -p triage-engine --test portal_static_test` | 10 kasus §6.4 |

**Ambang coverage (koreksi v2):** `lines/functions/branches/statements ≥ 80%` untuk **`src/lib/**`, `src/features/**`, dan `src/components/**`** — `src/components/` masuk karena `AuthenticatedImage`, `Markdown`, `CodeBlock` adalah jalur keamanan. Dikecualikan: `src/lib/api/types.ts` (tipe murni), `**/*.d.ts`, `src/main.tsx`. `perFile: true`.

**Dua skrip berbeda:** `pnpm run test` = `vitest run` (cepat, tanpa ambang; dipakai saat memfilter satu berkas), `pnpm run test:cov` = `vitest run --coverage` (gate penuh; wajib sejak Task 2). Menjalankan gate berambang sambil memfilter satu berkas adalah jebakan yang dilarang.

### 6.2 Gate per task

```bash
cd web
pnpm install --frozen-lockfile
pnpm run typecheck          # tsc --noEmit
pnpm run lint               # eslint . --max-warnings=0
pnpm run test               # cepat (tanpa ambang)
pnpm run test:cov           # gate: coverage >= 80% (lib/features/components)
pnpm run build              # vite build (base /app/)
node scripts/check-offline-bundle.mjs
pnpm exec playwright test   # hanya setelah web/e2e/*.spec.ts ada (Task 8)
```
```powershell
# Rust (di lightvela-vm; mesin Windows tanpa MSVC)
powershell -ExecutionPolicy Bypass -File ./scripts/vm-cargo.ps1 -CargoCmd "cargo fmt --all -- --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test -p triage-engine --test portal_static_test && cargo tree -i openssl-sys && cargo test zero_db_policy"
gitleaks detect --source . --redact --no-banner
./init.sh
```

### 6.3 Bukti "offline" yang tidak bisa dibodohi

1. **Runtime (otoritatif):** Playwright `page.on("request")` + `page.route("**/*")` — hanya origin aplikasi, `blob:`, dan `data:` yang diizinkan; host lain `abort()` dan **menggagalkan tes**.
2. **Statis, dua kelas (koreksi v2):**
   - `.html`/`.css`: **nol** `https?://` kecuali namespace XML W3C (`http://www.w3.org/2000/svg`, `.../1999/xhtml`, `.../1999/xlink`, `.../XML/1998/namespace`).
   - `.js`: allowlist minimal terdokumentasi — hanya `https://react.dev/errors/` (string pesan error React 19, **tidak pernah di-fetch**). Setiap host lain → gagal. Allowlist ini hidup di satu konstanta dengan komentar; menambah host butuh persetujuan (Ask first §8.3).
3. **Jaringan:** E2E dijalankan dengan rute yang memblokir host eksternal, sehingga kegagalan CDN tampil sebagai kegagalan tes.

### 6.4 Uji Rust untuk `/app` (Task 0) — 10 kasus

Berkas baru `crates/triage-engine/tests/portal_static_test.rs`, memakai fixture in-memory (`ApiState::new` + `with_portal_static_dir`):

1. `None` → `GET /app` = **404** (perilaku hari ini).
2. `Some(tmp)` + `index.html` → `GET /app` = 200, `text/html`, CSP persis §2.3, `Cache-Control: no-cache`.
3. `GET /app/triage/abc` → 200 `index.html` (fallback SPA, `no-cache`).
4. `GET /app/assets/app-abc123.js` → 200 `application/javascript` + `public, max-age=31536000, immutable`.
5. **`GET /app/assets/stale-chunk.js` (tidak ada di disk) → 404 + `no-store`, Content-Type bukan `text/html`** (anti cache-poisoning).
6. **Symlink escape:** `tmp/escape.js` → symlink ke file di luar root → `404`; tidak ada byte file luar.
7. **Probe traversal:** `/app/../Cargo.toml`, `/app/%2e%2e/%2e%2e/etc/passwd`, backslash-encoded (`%5c`), NUL (`%00`), dan `/app/C:%2fWindows` → **404 + `no-store`**, tidak pernah 200 HTML.
8. `index.html` tidak ada (direktori ada) → 404 bersih, **tidak panic**.
9. `GET /api/v1/auth/me` tanpa bearer tetap `401` (nest statis tidak membajak API).
10. CSP **tidak** dipasang pada respons `/api/v1/*`.

### 6.5 Gate khusus Task 0

Selain fmt/clippy/test: `cargo tree -i openssl-sys` (kosong) dan `cargo test zero_db_policy` wajib dijalankan pada task yang menyentuh `crates/triage-engine`.

### 6.6 Risiko & mitigasi

| ID | Risiko | Dampak | Mitigasi |
| :--- | :--- | :--- | :--- |
| `R1` | Build butuh registry npm sekali saat Task 1 | Build gagal di intranet ketat | Lockfile ter-commit + `--frozen-lockfile`; mirror/Verdaccio dicatat sebagai prasyarat |
| `R2` | Fitur `fs` `tower-http` menambah `http-range-header` ke `Cargo.lock` | Lockfile berubah | Task 0 memakai `-PullLock` dan men-commit lockfile hasil VM |
| `R3` | `Cargo.lock` dulu kotor | Bentrok | **Ditutup**: sudah di-commit di `main` `da5c914` (Gate G2) |
| `R4` | SSE ter-buffer (K5) | UI tampak "diam" | Skeleton + label tahap + `aria-busy`; tanpa klaim token-per-token |
| `R5` | `style-src 'self'` memblokir inline style | Layout rusak senyap | ESLint + uji CSP Playwright + fallback Copy `.sr-only` |
| `R6` | Tidak ada endpoint/CLI pembuatan user | E2E login tak bisa disiapkan | Seed user uji Argon2id PHC via SQL di DB `triage_test` (pola `tests/triage_live_test.rs:195-205`); bukan produksi |
| `R7` | Jembatan Windows ↔ VM untuk E2E | E2E tak bisa dijalankan di satu mesin | Alur eksplisit Task 8 di plan: build `dist` di Windows → salin ke VM → `triage-api` di VM → SSH port-forward 8080 → Playwright dari Windows |

---

## 7. Keputusan Arsitektur Terkunci (DECIDED)

| ID | Keputusan | Status | Konsekuensi / batas |
| :--- | :--- | :--- | :--- |
| **D1** | **Token di memori saja.** `access_token` + `refresh_token` pada closure modul; refresh otomatis sekali saat 401. **Reload = sesi hilang → login ulang bersih.** Cookie `HttpOnly; SameSite=Strict` **ditolak untuk V1** karena `POST /auth/login` mengembalikan token di body JSON (`models.rs:265-271`, `handlers/auth.rs:34-39`) dan tidak men-set cookie; menambah jalur cookie = amandemen backend di luar gate Phase 1–3. | **DECIDED** | Nol `localStorage`/`sessionStorage`/cookie untuk token |
| **D2** | **pnpm 10.6.2 + React 19 + TypeScript 5 strict + Vite 7**, `base: "/app/"` sejak Task 1, lockfile ter-commit; Node 24.22.1 (Windows). Satu package manager. | **DECIDED** | Dev & prod memakai prefix `/app/` yang sama |
| **D3** | **Markdown aman tanpa HTML mentah:** `react-markdown` + `remark-gfm`, tanpa `rehype-raw`/`dangerouslySetInnerHTML`; `urlTransform` hanya `http`/`https`/`mailto`/relatif, **tolak** `//` + whitespace/control; `pre` → `CodeBlock`, inline `code` tetap ringan | **DECIDED** | HTML di jawaban model = teks |
| **D4** | **CSS Modules + CSS Custom Properties**; token §4.2 satu-satunya sumber warna (termasuk `--border-control`, `--text-muted` v2); tema via `html[data-theme]`; tanpa Tailwind/CSS-in-JS; font lokal dari `src/assets/fonts/` | **DECIDED** | Nol CDN; nol inline style (CSP) |
| **D5** | **Static mount same-origin dengan handler sendiri** (bukan `ServeDir` mentah): lima aturan S1–S5 §2.3 (pre-check path, canonicalize containment + `is_file()`, fallback hanya path navigasi, `immutable` hanya 200+`/app/assets/`+non-HTML, tanpa panic). CSP hanya `/app/**`; `ApiState::with_portal_static_dir()` default `None`. | **DECIDED** | Task 0 menyentuh `crates/triage-engine` (kode ditulis saat Task 0, bukan sekarang) |
| **D6** | **Error-code UX** memakai tabel §5.2 apa adanya; `request_id` selalu tampil; tidak ada pemetaan ulang kode; perbedaan **pre-turn (JSON)** vs **in-turn (SSE)** dihormati | **DECIDED** | Kode tak dikenal → tampilkan mentah + `request_id` |
| **D7** | **Bahasa UI Indonesia + istilah teknis baku**, dengan **nilai wire tidak diterjemahkan**: `triaged`, `approved`/`rejected`, `open`, `no_sop_match`, `grounded`, `EBIS`/`RETAIL`/`WIBS`/`GENERAL`, `sop`/`domain_pack`. Label tampilan: *Ditriage*, *Setujui*/*Tolak*, *Tanpa SOP*. | **DECIDED** | Wire ≠ label; tidak ada normalisasi di klien |
| **D8** | **Scope V1:** seluruh halaman §3 kecuali (a) formulir `/admin/ingest-results`, (b) unggah berkas, (c) PWA/offline cache, (d) multi-bahasa, (e) dark mode otomatis, (f) notifikasi push/email | **DECIDED** | Pengecualian tercatat di §8.2 |
| **D9** | **Satu jalur jaringan: `authFetch()`** untuk JSON, SSE, dan aset; satu refresh mutex; satu `cleanup-registry` untuk `AbortController` + `blob:` URL; logout/`REFRESH_REUSE_DETECTED` membersihkan semuanya | **DECIDED** | Tidak ada `fetch` langsung di komponen |

---

## 8. Success Criteria & Boundaries

### 8.1 Kriteria sukses (terukur)

1. **Nol request lintas origin** pada seluruh alur E2E — 0 pelanggaran.
2. **Nol token di storage persisten** + nol `?token=`.
3. **Nol tombol eksekusi**; setiap blok berpagar membawa banner advisory; inline code tanpa banner.
4. **Wire 100% sesuai §0.2:** `triaged`, `approved`/`rejected`, `no_sop_match`, `sop`/`domain_pack` terkunci di union literal dan diuji.
5. **RBAC:** `user_kantor` tidak dapat membuka `/app/admin/*`; redirect pasca-login seragam `/app/triage`.
6. **Aksesibilitas:** 0 pelanggaran axe serious/critical pada 5 halaman; keyboard-only menyelesaikan alur triage.
7. **Responsif:** 390 px & 320 px tanpa scroll horizontal.
8. **Static mount aman:** 10/10 uji `portal_static_test` lulus (termasuk symlink escape & stale chunk 404).
9. **Kualitas:** `tsc`, `eslint --max-warnings=0`, `test:cov` ≥ 80%, `vite build`, Playwright, `cargo fmt/clippy/test` + `cargo tree -i openssl-sys` + `zero_db_policy`, `gitleaks` 0, `init.sh` PASS.

### 8.2 Non-goals yang dikunci

Formulir ingest, unggah berkas, PWA, multi-bahasa, dark-mode otomatis, notifikasi, SSO/LDAP, dan segala bentuk eksekusi DB/CLI.

### 8.3 Batas kerja

**Always:** same-origin; bearer header; token di memori; `authFetch`; banner advisory; `request_id` pada error.
**Ask first:** dependensi runtime di luar §2.1; mengubah CSP; menambah host pada allowlist offline; menambah rute UI; mengubah `crates/triage-engine` di luar Task 0.
**Never:** menyentuh `C:/Users/Administrator/web`; token di storage; CDN; eksekusi SQL/CLI; menurunkan `CONSTRAINTS.md`; commit `tasks/worker-inbox.md`.

---

## 9. Out of Scope (Deferred) & Catatan untuk Auditor

### 9.1 Ditunda (bukan V1)

- Halaman unggah/registrasi dokumen.
- Sesi tahan-reload via cookie `HttpOnly` (amandemen kontrak auth — D1).
- Streaming token sejati & keepalive SSE (butuh `Body::from_stream`; K5).
- PWA/offline cache, notifikasi, SSO kantor, ekspor CSV/PDF audit.
- Evaluasi recall/faithfulness (Promptfoo) — milik Modul #3.

### 9.2 Catatan untuk auditor AGY (v2)

1. **Putaran ini hanya revisi dokumen.** Nol berkas `web/`, nol perubahan `crates/`, satu commit terpisah dari v1.
2. **K1–K8 seluruhnya diverifikasi ulang ke kode** pada `7181a79`; K6 dan K7 adalah **400 wire** yang sebelumnya akan menggagalkan fitur, bukan sekadar dokumentasi.
3. **Gate G2 ditutup** di `main` `da5c914` (Cargo.lock, AGENTS.md, init.ps1, verify/ ter-commit); `R3` kini ditandai selesai, bukan risiko terbuka.
4. **`AUDIT_CHAIN_BROKEN` adalah satu-satunya 500 yang mengekspos `details`** — desain UI mengandalkan itu; bila kebijakan redaksi backend berubah, spec ini harus ikut berubah.
5. **Allowlist `https://react.dev/errors/`** adalah string pesan React 19 yang tidak pernah di-fetch; otoritas bukti tetap runtime Playwright, bukan pemindaian string.
