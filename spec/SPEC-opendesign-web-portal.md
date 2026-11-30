# Spec: Standalone OpenDesign Intranet Web Portal (`web/`) — Module #4 V1

- **Module ID:** `opendesign-web-portal` (`F4-opendesign-web-portal`) — ref: [capability-map.md](capability-map.md)
- **Design Reference:** [DESIGN.md](../DESIGN.md) — Design 2.5 (prinsip 3 & 5, tabel [_OpenDesign Standalone Web Portal_](../DESIGN.md), pohon repo `web/`)
- **PRD Reference:** [PRD.md](../PRD.md) — FR-4 (*Standalone OpenDesign Web Portal*), NFR Autentikasi & Sesi, NFR Aksesibilitas & Responsive, tahap Fase 1 butir 4
- **Quality Contract:** [CONSTRAINTS.md](../CONSTRAINTS.md) — Floor §1, Blocking Gates §2 (baris *Frontend UI (`opendesign-web-portal`)*)
- **ADR:** [ADR-002](../docs/adr/ADR-002-internal-siebel16-oracle12c-zero-db-advisory-and-knowledge-automation.md) (Zero Direct DB / Zero Prod Execution), [ADR-003](../docs/adr/ADR-003-pure-rust-backend-workspace.md) (backend 100% Rust; UI bukan bagian workspace Cargo)
- **Upstream Contract (DONE & MERGED di `main` `6128286`):** [crates/triage-engine/src/api/router.rs](../crates/triage-engine/src/api/router.rs), [models.rs](../crates/triage-engine/src/api/models.rs), [sse.rs](../crates/triage-engine/src/api/sse.rs), [error.rs](../crates/triage-engine/src/error.rs), serta handler [sessions.rs](../crates/triage-engine/src/api/handlers/sessions.rs), [auth.rs](../crates/triage-engine/src/api/handlers/auth.rs), [assets.rs](../crates/triage-engine/src/api/handlers/assets.rs)
- **Sibling Spec:** [SPEC-triage-engine-api.md](SPEC-triage-engine-api.md) §3 (permukaan HTTP), §7 (RBAC 2-tier), §8.2 (asset gate), §11 (error codes)
- **Branch:** `feat/opendesign-web-portal` (dipotong dari `main` @ `6128286`)
- **Revision:** `v1 — 2026-11-30, Phase 1 (Spec) — kontrak dibaca ulang dari kode aktual, bukan dari ringkasan`
- **Status:** `Draft v1 (Phase 1–3 gate) — menunggu audit AGY; 0 baris kode web/, 0 perubahan Rust`

---

## 0. Kontrak Ringkas

- **TUJUAN:** Menyediakan **Standalone Web App intranet** di `web/` yang menjadi antarmuka resmi `triage-engine`: login kantor, workspace triage 4-tahap dengan Paste Log, sitasi SOP + pratinjau *screenshot* ber-gate, *Auto Handover Note*, dan Panel Admin SOP/SOP-Gap/Audit — **terpisah penuh** dari `ncxall.my.id/dashboard`.
- **DELIVERABLE:** Dokumen ini + [plan](../tasks/plan-opendesign-web-portal.md) + [todo](../tasks/todo-opendesign-web-portal.md). Implementasi (Task 0–8) **belum** dimulai pada putaran ini.
- **BATASAN:** Tidak menulis kode `web/` atau Rust dulu; tidak menyentuh `C:/Users/Administrator/web`; tidak menambah driver Oracle/SSH; tidak menurunkan `CONSTRAINTS.md`; UI **advisory-only** (tidak pernah ada tombol eksekusi ke Oracle/Siebel).
- **ASUMSI:** Seluruh keputusan desain **DECIDED** (§7, D1–D8); tidak ada pertanyaan terbuka yang memblokir Plan. Ketergantungan *build-time* pada registry npm dicatat sebagai risiko `R1` (§6.5), bukan asumsi tersembunyi.

**Konvensi sitasi kode di dokumen ini** (agar tidak ambigu): `router.rs`, `sse.rs`, `state.rs`, `models.rs` (DTO) berada di `crates/triage-engine/src/api/`; `sessions.rs`, `auth.rs`, `assets.rs`, `admin.rs`, `gaps.rs`, `audit.rs` berada di `crates/triage-engine/src/api/handlers/`; `error.rs`, `config.rs`, dan `models.rs` untuk `ErrorEnvelope`/`INTERNAL_ERROR_MESSAGE` berada di `crates/triage-engine/src/` (yang terakhir selalu ditulis dengan path penuh); `slots.rs`, `machine.rs` berada di `crates/triage-engine/src/state/`; `middleware.rs`, `ratelimit.rs`, `mod.rs` (auth) berada di `crates/triage-engine/src/auth/`.

### 0.1 Selisih kontrak: ringkasan `tasks/worker-inbox.md` vs kode aktual

Dokumen ini **mengikat kode**, bukan ringkasan. Lima selisih ditemukan saat membaca ulang `crates/triage-engine` di `6128286`; semuanya memengaruhi UI dan karena itu dikoreksi di sini.

| # | Klaim inbox | Kontrak aktual (bukti) | Dampak ke UI |
| :--- | :--- | :--- | :--- |
| **K1** | "21 rute aktual" | **25 rute**: 2 health + **23** di bawah `/api/v1` — `router.rs:21-72` | Matriks §5.1 memuat 25 baris; tidak ada rute yang "hilang" dari UI tanpa keputusan eksplisit (§3.6.5, `/admin/ingest-results` = out of UI scope) |
| **K2** | `423 ACCOUNT_LOCKED` → tampilkan `retry_after_secs` | `ACCOUNT_LOCKED` membawa `details.locked_until` (RFC3339) — `auth/mod.rs:449-456`. `retry_after_secs` hanya milik `429 RATE_LIMITED` — `auth/ratelimit.rs:67-76` | UI menghitung hitung-mundur dari `locked_until`; `retry_after_secs` dipakai khusus 429 |
| **K3** | `SESSION_LIMIT` = 409 | `SESSION_LIMIT` → **429** (`error.rs:155-157`); pemicunya `max_open_sessions` (default 3, `config.rs:149-152`) di `sessions.rs:86-93` | Dialog "tutup sesi lama" dipicu oleh **429** dengan `code=SESSION_LIMIT`, bukan 409 |
| **K4** | `AuditQuery` dengan `cursor` (+ filter lain) | Hanya `from_seq`, `to_seq`, `cursor`, `limit` — `models.rs:479-487`. Tidak ada `event_type`/`actor_id` di query | Filter audit di UI hanya `from_seq`/`to_seq` + paginasi kursor; kolom `event_type`/`actor_user_id` **ditampilkan**, tidak difilter di server |
| **K5** | "diperbarui live dari event SSE" | `sse_response()` membangun **satu body utuh** (`encode_events`) lalu mengembalikannya sekaligus — `sessions.rs:733-744`; `TokenEvent.delta` membawa **seluruh** `reply` dalam satu event (`sessions.rs:689-691`); `SSE_KEEPALIVE_SECS` dideklarasikan tetapi tidak dipakai (`sse.rs:17`) | Parser SSE tetap inkremental (siap flush bertahap), tetapi UI **tidak boleh** menjanjikan token-per-token: progress nyata = indikator proses sampai event pertama, lalu render event berurutan. Dicatat sebagai celah backend, bukan cacat UI |

**Dua rute yang ada di kode tetapi mudah terlewat:** `GET /api/v1/admin/documents/similar` (`router.rs:47-50`) dan `POST /api/v1/admin/ingest-results` (`router.rs:45`).

---

## 1. Tujuan, Batasan & Non-Goals

### 1.1 Tujuan

1. **Satu aplikasi intranet mandiri** yang memuat seluruh siklus kerja engineer NOC/MO NCX: masuk → pilih segmen → ceritakan gejala → baca analisa bersitasi → konfirmasi → terima vonis + langkah + referensi query → salin *handover note*.
2. **Kepatuhan struktural pada ADR-002:** UI hanya **menampilkan** teks SQL/CLI/XML sebagai referensi siap salin. Tidak ada tombol, *deep link*, atau *command* yang mengeksekusi apa pun ke Oracle/Siebel.
3. **Offline-first yang dapat dibuktikan:** nol permintaan ke host di luar origin aplikasi (font, ikon, CSS, JS semuanya ter-bundle). Dibuktikan otomatis (§6.3), bukan diklaim.
4. **Kesetaraan akses:** WCAG 2.2 AA, navigasi keyboard penuh, bebas *overflow* pada 390 px maupun desktop lebar.
5. **Kejujuran informasi:** `NoSopMatch` ditampilkan sebagai *SOP-Gap tercatat*, bukan solusi karangan; error server ditampilkan dengan `request_id` tanpa membocorkan detail internal.

### 1.2 Non-Goals (eksplisit)

- **Bukan** `ncxall.my.id/dashboard`; tidak ada impor aset, cookie, sesi, tema, atau auth dari portal itu. `C:/Users/Administrator/web` tidak disentuh sama sekali.
- **Bukan** alat eksekusi: tidak ada terminal, tidak ada runner query, tidak ada SSH/DB driver di klien.
- **Bukan** editor SOP: unggah/registrasi dokumen tetap jalur Modul #1 (CLI `sop-ingestion`) + `POST /api/v1/admin/ingest-results` (integrasi mesin, bukan browser). `web/` V1 tidak menyediakan formulir ingest.
- **Bukan** aplikasi mobile native, bukan PWA offline, bukan multi-bahasa.
- **Bukan** tempat menyimpan kredensial: tidak ada `localStorage`/`sessionStorage` untuk token (D1).

---

## 2. Arsitektur Frontend & Integrasi `triage-engine`

### 2.1 Stack & toolchain (DECIDED, D2)

Diverifikasi di mesin kerja pada 2026-11-30: `node v24.22.1`, `npm 12.0.1`, `pnpm 10.6.2` (`node --version`, `npm --version`, `pnpm --version`). Direktori `web/` **belum ada** (`Test-Path web` → `False`).

| Lapisan | Pilihan | Alasan |
| :--- | :--- | :--- |
| Runtime build | **Node 24.22.1** (tersedia) | Sudah ada; tidak menambah runtime baru |
| Package manager | **pnpm 10.6.2** + `pnpm-lock.yaml` ter-commit | Instalasi deterministik, satu lockfile, dipakai juga di CI |
| Framework | **React 19 + TypeScript 5 (strict)** | Ekosistem uji komponen paling matang (Testing Library), tanpa server runtime |
| Bundler | **Vite 7** | Dev server + proxy `/api`, output statis murni tanpa Node di produksi |
| Router | **react-router** (mode `createBrowserRouter`/`RouterProvider`) | Deep-link `/app/triage/:sessionId` + guard peran |
| Styling | **CSS Modules + CSS Custom Properties** (D4) | Nol runtime CSS-in-JS, token bisa di-override tema |
| Markdown | **react-markdown + remark-gfm, tanpa `rehype-raw`** (D3) | HTML mentah tidak pernah dirender |
| Uji | **Vitest + Testing Library + Playwright** (+ `@axe-core/playwright`) | Unit/komponen cepat; E2E & a11y nyata |
| Lint/type | **ESLint (flat config) + `tsc --noEmit`** | Gate §6.2 |

**Catatan versi:** angka mayor di atas adalah **target rentang**, bukan hasil resolusi registry. Versi eksak dikunci di `web/pnpm-lock.yaml` pada Task 1 dan dibuktikan dengan `pnpm install --frozen-lockfile` (lihat risiko `R1`).

### 2.2 Struktur direktori `web/`

```text
web/
├── index.html
├── package.json
├── pnpm-lock.yaml
├── tsconfig.json / tsconfig.node.json
├── vite.config.ts
├── eslint.config.js
├── playwright.config.ts
├── public/fonts/            # woff2 lokal + LICENSE (OFL)
├── scripts/check-offline-bundle.mjs
└── src/
    ├── main.tsx
    ├── app/                 # router, providers, error boundary, guard peran
    ├── lib/
    │   ├── api/             # client.ts, types.ts, auth.ts, sessions.ts, admin.ts, assets.ts
    │   ├── auth/            # store.ts (memory-only), token-lifecycle.ts
    │   ├── sse.ts           # parser ReadableStream + AbortController
    │   └── format/          # tanggal, byte-size, label stage/status
    ├── components/          # AuthenticatedImage, CodeBlock, Markdown, Lightbox, StateView
    ├── features/
    │   ├── auth/            # LoginPage
    │   ├── triage/          # SessionSidebar, StageProgress, SlotTracker, Composer, PasteLogDrawer, Citations, HandoverModal
    │   └── admin/           # documents, assets, gaps, audit
    └── styles/              # tokens.css, global.css, *.module.css
```

### 2.3 Kontrak mount same-origin `/app` (Task 0, DECIDED D5)

**Kondisi awal yang terbukti:** `router.rs:19-77` **tidak** memiliki rute `/app`; tidak ada `ServeDir`/`ServeFile` di crate; `tower-http` **belum** menjadi dependensi langsung (`crates/triage-engine/Cargo.toml:7-38`), meskipun versi **0.6.11** sudah ada di `Cargo.lock:4370-4386` sebagai dependensi transitif dan `DESIGN.md` sudah menyebut `tower-http`. Konfigurasi `portal_static_dir` **sudah ada** dan **sudah divalidasi wajib absolut** (`config.rs:209,467,527-530`), default `None` (`config.rs:209`, `tests/config_test.rs:59`).

Kontrak yang ditetapkan:

| Aspek | Ketetapan |
| :--- | :--- |
| Aktivasi | Hanya bila `TriageConfig.portal_static_dir = Some(dir)`. `None` → perilaku identik dengan hari ini (nol rute `/app`) |
| Rute | `GET /app` → `index.html`; `GET /app/{*path}` → file statis; path tak ditemukan → **fallback** `index.html` (SPA routing) |
| Path traversal | `ServeDir` menolak `..`/`%2e%2e` sebelum menyentuh disk; **ditambah** uji eksplisit: `/app/../Cargo.toml` dan `/app/%2e%2e/%2e%2e/windows/win.ini` → 404, isi file **tidak** keluar |
| Cache | `index.html` → `no-cache` (wajib revalidasi); aset ber-hash `/app/assets/*` → `public, max-age=31536000, immutable` |
| Header keamanan statis | `Content-Security-Policy` (lihat bawah) + `X-Content-Type-Options: nosniff` + `X-Frame-Options: DENY` + `Referrer-Policy: no-referrer` (tiga terakhir sudah dipasang global `router.rs:80-96`) |
| API tetap | Semua `/api/v1/*`, `/healthz`, `/readyz` **tidak** berubah; tidak ada CORS tambahan |

**CSP yang dipasang hanya pada `/app/**`** (API tidak butuh CSP):

```text
default-src 'self'; img-src 'self' blob:; style-src 'self'; script-src 'self';
connect-src 'self'; font-src 'self'; frame-ancestors 'none';
base-uri 'none'; form-action 'self'; object-src 'none'
```

**Konsekuensi keras yang harus dipatuhi UI:** dengan `style-src 'self'` (tanpa `'unsafe-inline'`), **atribut `style="..."` dan `<style>` inline diblokir**. Karena itu: (a) token tema di-set lewat kelas pada `<html data-theme="dark">`, bukan `element.style`; (b) ESLint `no-restricted-syntax` melarang `JSXAttribute[name.name='style']`; (c) lebar/posisi dinamis memakai CSS custom property yang di-set melalui kelas, atau `<dialog>`/`<progress>` native.

### 2.4 Dev proxy (tanpa CORS)

`vite.config.ts`: `server.proxy = { "/api": { target: "http://127.0.0.1:8080", changeOrigin: false } }`; `server.host = "127.0.0.1"`. Tidak ada header CORS yang ditambahkan di sisi Rust. Pengembangan **wajib** lewat proxy ini; membuka `vite` langsung tanpa proxy = *out of contract*.

### 2.5 Model penyajian

Produksi = **satu proses Rust** (`triage-api`) yang melayani API **dan** `web/dist` di origin yang sama. Tidak ada Nginx wajib, tidak ada server Node di produksi. `web/dist` adalah artefak build yang **tidak** di-commit (`.gitignore` sudah mengabaikan `dist/` secara rekursif).

---

## 3. Peta Halaman, Alur UX & RBAC

### 3.1 Peta rute klien

| Rute | Halaman | Peran | Guard |
| :--- | :--- | :--- | :--- |
| `/app/login` | Login Kantor | publik | Bila sudah punya sesi valid → redirect sesuai peran |
| `/app` | *Dispatcher* | semua | `user_kantor` → `/app/triage`; `admin_sop` → `/app/triage` |
| `/app/triage` | Workspace Triage (tanpa sesi aktif) | semua | Bearer wajib |
| `/app/triage/:sessionId` | Workspace Triage (sesi terpilih) | semua | 404 server → tampilan "sesi tidak ditemukan" |
| `/app/admin/documents` | Registry Dokumen SOP | `admin_sop` | `RequireRole` + nav disembunyikan untuk `user_kantor` |
| `/app/admin/assets` | Antrean Review Aset | `admin_sop` | idem |
| `/app/admin/gaps` | Backlog SOP-Gap | `admin_sop` | idem |
| `/app/admin/audit` | Audit Log & Verifikasi Rantai | `admin_sop` | idem |
| `*` | 404 | semua | — |

**Prinsip RBAC:** server adalah otoritas (`AuthUser`/`RequireAdmin` di `crates/triage-engine/src/auth/middleware.rs`). Guard klien hanya mencegah kebingungan UX; `403 FORBIDDEN` dari server **selalu** ditangani sebagai kondisi normal (bukan crash), dan navigasi admin disembunyikan bagi `user_kantor`.

### 3.2 Login Kantor (`/app/login`)

- Form: `username`, `password`, tombol *Masuk*. Enter men-submit; fokus awal di `username`.
- Sukses `200`: simpan `access_token` + `refresh_token` **di memori** (D1), simpan `user.role`; redirect sesuai peran.
- `401 INVALID_CREDENTIALS`: pesan generik "Username atau password salah" (tidak membedakan mana yang salah).
- `423 ACCOUNT_LOCKED`: tampilkan banner + hitung-mundur dari `error.details.locked_until` (K2). Bila `locked_until` absen/terlewat, tampilkan pesan statis.
- `429 RATE_LIMITED`: tampilkan "Terlalu banyak percobaan, coba lagi dalam N detik" dari `error.details.retry_after_secs`; tombol submit nonaktif sampai hitung-mundur habis.
- `503 DEPENDENCY_UNAVAILABLE`: "Layanan belum siap" + `request_id`, tombol *Coba lagi*.
- Kata sandi tidak pernah di-log, tidak pernah masuk state global, dan field di-*clear* setelah gagal.

### 3.3 Workspace Triage (`/app/triage`, `/app/triage/:sessionId`)

#### 3.3.1 Sidebar Riwayat Sesi
- `GET /api/v1/sessions?limit=25&cursor=&include_closed=` → `{items: SessionSummaryDto[], next_cursor}`.
- Tiap baris: `session_id` (potong 8 karakter + tooltip penuh), `stage`, `segment`, `turn_count`, `updated_at`, badge *tertutup* bila `closed_at` ada.
- Filter: **Aktif** (`include_closed=false`) / **Semua** (`include_closed=true`). Tombol *Muat lagi* memakai `next_cursor` (keyset pagination; tidak ada nomor halaman).
- Tombol **Sesi baru**: `POST /api/v1/sessions {segment?}` → `201`; `429 {code:SESSION_LIMIT}` → dialog "Batas 3 sesi aktif tercapai" + daftar sesi terbuka + aksi *Tutup sesi lama* (K3).
- Aksi **Tutup sesi**: `POST /api/v1/sessions/{id}/close` → `{session_id, closed_at, already_closed}`. Idempoten: `already_closed=true` tetap dianggap sukses dan UI menandai sesi tertutup.
- Sesi tertutup: composer dinonaktifkan dengan alasan eksplisit (server menjawab `409 STAGE_CONFLICT "the session is closed"`, `sessions.rs:56`).

#### 3.3.2 Guided Empty State
- Tanpa sesi terpilih: empat chip segmen — **EBIS**, **RETAIL**, **WIBS**, **GENERAL** — masing-masing dengan 3 contoh gejala singkat per segmen (teks statis, bukan data server).
- Klik chip → `POST /api/v1/sessions {segment:"EBIS"}` → navigasi ke `/app/triage/{session_id}` dengan textarea sudah fokus.
- `GENERAL` boleh tanpa contoh spesifik; tidak ada janji SOP di luar korpus.

#### 3.3.3 4-Stage Progress Bar & Slot Tracker
- Empat tahap berlabel: **INTERVIEW → ANALYZE → CONFIRM → VERDICT**. Sumber kebenaran = field `stage` dari `SessionDetailResponse` dan event `stage` (bukan hitungan lokal).
- Badge **Fast Path** tampil bila `fast_path=true` pada detail atau event `stage`.
- Slot tracker merender `slots.missing[]` apa adanya; nilai yang dikenali: `segment`, `environment`, `symptom` (`state/slots.rs:139-156` hanya tiga ini). Label Indonesia: *Segmen*, *Environment (prod/cons/sit)*, *Gejala*. Nama slot tak dikenal dirender apa adanya (tidak crash).
- `slots` object ditampilkan ringkas (`segment`, `environment`, `symptom`, `component`, `has_log_paste`) dengan nilai kosong sebagai "—".

#### 3.3.4 Chat & Paste Log Drawer
- **Pesan**: `<textarea>` dengan penghitung sisa karakter terhadap **16 KiB** (`MAX_CONTENT_BYTES`, `sessions.rs:46`); tombol Kirim nonaktif saat kosong/melebihi.
- **Paste Log** (panel terpisah, drawer): `<textarea>` dengan batas **200 KiB** (`MAX_LOG_PASTE_BYTES`, `sessions.rs:47`). Badge wajib: *"Log akan otomatis di-scrub dari password/token sebelum diproses."* — pernyataan ini benar karena server menjalankan `scrub_secrets` pada `log_paste`.
- Kirim: `POST /api/v1/sessions/{id}/messages` dengan body `{content, log_paste?}`; default SSE (`stream` default `true`, `sessions.rs:827`). Tombol **Batalkan** memanggil `AbortController.abort()` dan mengembalikan UI ke keadaan siap, tanpa menghapus pesan yang sudah tampil.
- `409 STAGE_CONFLICT {details.reason:"TURN_IN_FLIGHT"}` → banner "Giliran sebelumnya masih diproses" + tombol *Coba lagi* (tidak auto-retry).
- `413 PAYLOAD_TOO_LARGE` → tandai field spesifik (pesan vs log) berdasarkan mana yang melebihi; bila tak jelas, tampilkan pesan server + `request_id`.
- `422 LOOP_BUDGET_EXHAUSTED` / `NO_PROGRESS` / `STAGE_STALLED` / `SLOT_INCOMPLETE` / `SESSION_TOKEN_BUDGET_EXHAUSTED` → banner non-fatal dengan saran tindakan (mulai sesi baru / perjelas gejala); sesi tetap terbuka.
- `notice` (`ZERO_DB_REFUSAL`, `INJECTION_REFUSED`, `PROVIDER_FALLBACK`, `CONTEXT_COMPACTED`) → kartu peringatan **di dalam alur**, teks `message` dirender sebagai teks biasa.
- Timeout: pada SSE, server mengirim `event: error {code:"TURN_TIMEOUT"}` lalu `done {partial:true}`; UI menampilkan "Jawaban terpotong — turn bisa diulang" dan mempertahankan teks yang sudah diterima.

#### 3.3.5 Render SSE (kontrak klien)
- Transport: `fetch` `POST` + `ReadableStream` (`getReader()`) + `TextDecoder`; **bukan** `EventSource` (tidak mendukung POST/header).
- Status non-2xx → body JSON `ErrorEnvelope` dibaca **sebelum** memulai parser stream.
- Urutan yang harus diterima: `stage → slots → token → [citations] → [notice] → done`; jalur gagal: `error → done {partial:true}` (`sessions.rs:678-716,746-762`; `sse.rs:186-215`).
- `done` = terminal. Setelah `done`, reader di-`cancel()`; event setelahnya diabaikan. Bila stream tertutup **tanpa** `done`, UI menandai *partial* sendiri dan menampilkan tombol *Muat ulang sesi* (`GET /sessions/{id}`).
- `tool_call`/`tool_result` **didefinisikan** di encoder (`sse.rs:90-107`) tetapi **tidak** dipancarkan jalur turn saat ini; parser mengenalinya (forward-compatible) dan merendernya sebagai baris log bila muncul. UI tidak boleh bergantung padanya.
- `aria-live="polite"` pada wadah jawaban; `role="log"` pada daftar pesan.

### 3.4 Sitasi SOP, Blok Referensi CLI/SQL & Screenshot

- Kartu sitasi dari `citations` (`{status, hits[]}`): `source_filename`, `section_heading`, `segment`, `doc_version`, dan `doc_id`/`content_sha256` dipotong + tooltip.
- **Setiap blok kode/CLI/SQL/XML** (dari jawaban asisten maupun handover) wajib dirender oleh satu komponen `CodeBlock` yang menampilkan:
  1. label bahasa (`sql`, `sh`, `xml`, `text`),
  2. tombol **Copy** (Clipboard API, fallback `<textarea>`+`execCommand`),
  3. banner tetap: **"Referensi advisory — verifikasi manual sebelum dijalankan."**
- **Dilarang** membuat tombol/menu "Jalankan", "Eksekusi", "Kirim ke server", atau tautan yang membuka `sqlplus`/`ssh`. Ini diuji negatif (§6.1).
- Thumbnail **hanya** untuk `asset_ids` pada `citations.hits[]` — server sudah memfilter `approved` (`SPEC-triage-engine-api.md` §8.2). Klien **tidak** memanggil aset di luar daftar itu.
- `AuthenticatedImage`: `fetch("/api/v1/assets/{id}", { headers: { Authorization: "Bearer …" } })` → `res.blob()` → `URL.createObjectURL` → `<img src={objectUrl}>`; `URL.revokeObjectURL` **wajib** pada cleanup `useEffect`, pada pergantian `asset_id`, dan pada logout. Tanpa `?token=` dalam bentuk apa pun.
- Lightbox: `<dialog>` native, `Esc` menutup, fokus kembali ke pemicu, `aria-label` berisi `caption` + `section_heading`.
- **`NoSopMatch`:** tampilkan panel jujur — "Tidak ada SOP yang cocok. Pertanyaan ini dicatat sebagai **SOP-Gap** untuk ditinjau Admin." tanpa langkah rekaan, tanpa sitasi palsu.

### 3.5 Auto Handover Note

- Tombol aktif **hanya** saat `stage === "VERDICT"`; selain itu nonaktif dengan tooltip "Tersedia setelah VERDICT".
- `POST /api/v1/sessions/{id}/handover` → `201 {handover_id, markdown, citations}`; `409 STAGE_CONFLICT "a handover note is only available at VERDICT"` (`sessions.rs:918-921`) → nonaktifkan tombol + segarkan detail sesi.
- Markdown dirender lewat renderer aman (D3); tombol **Copy Markdown** menyalin **teks mentah** `markdown` (bukan hasil render) agar siap ditempel ke tiket.
- Modal `<dialog>`, dapat ditutup `Esc`, fokus terperangkap selama terbuka.

### 3.6 Panel Admin (`admin_sop` only)

#### 3.6.1 Dokumen SOP — `/app/admin/documents`
- Tabel dari `GET /api/v1/admin/documents?segment=&source_type=&q=&include_archived=&limit=&cursor=` → `{items: DocumentSummaryDto[], next_cursor}`. Kolom: `source_filename`, `segment`, `source_type`, `active_version`, `latest_ingested_version`, `chunk_count`, `valid_from`, status arsip.
- Pencarian `q` (di-trim server, kosong = tanpa filter), filter segmen & tipe sumber, toggle *termasuk arsip*.
- **Cek duplikat judul:** `GET /api/v1/admin/documents/similar?title=&segment=&limit=` (default `limit=5`, `models.rs:57-63`) → daftar `{doc_id, source_filename, segment, doc_version, valid_from, score}`. Dipicu dari baris dokumen (judul terisi otomatis) atau form manual.
- **Cek konsistensi:** `GET /api/v1/admin/documents/{doc_id}/consistency` → `{doc_id, consistent, registry_version, vector_version}`. `consistent=false` → badge merah + saran "jalankan re-ingest lewat Modul #1" (bukan aksi UI).
- **Arsipkan:** `POST /api/v1/admin/documents/{doc_id}/archive` dengan dialog konfirmasi yang menyebut `source_filename` + `active_version`; respons `{doc_id, archived, points_deactivated}` ditampilkan sebagai ringkasan hasil.

#### 3.6.2 Antrean Review Aset — `/app/admin/assets`
- Tabel dari `GET /api/v1/admin/assets?review_status=&doc_id=&limit=&cursor=` → `{items: AssetSummaryDto[], next_cursor}`; filter `pending_review` (default tampilan), `approved`, `rejected`.
- Pratinjau **wajib** `GET /api/v1/admin/assets/{asset_id}/preview` via `AuthenticatedImage`; header respons `X-Review-Status` dibaca (melalui `fetch` eksplisit, bukan `<img src>`) dan ditampilkan sebagai badge di samping pratinjau (`assets.rs:77-79,143`).
- Aksi **Setujui**/**Tolak**: `POST /api/v1/admin/assets/{asset_id}/review` body `{decision, note?}` → `{asset_id, review_status, reviewed_at}`; wajib catatan saat menolak (validasi klien; server menerima `note` opsional).
- `409 REVIEW_CONFLICT` → tampilkan "Aset sudah ditinjau pengguna lain", segarkan baris, jangan ulangi otomatis.
- Rasio aspek gambar dipertahankan (`object-fit: contain`), tanpa memuat ulang seluruh tabel.

#### 3.6.3 Backlog SOP-Gap — `/app/admin/gaps`
- Tabel dari `GET /api/v1/admin/gaps?status=&segment=&limit=&cursor=` → `{items: GapSummaryDto[], next_cursor}`; kolom `query_text` (di-clamp 2 baris + tooltip), `segment`, `status`, `occurrence_count`, `created_at`, `updated_at`, `session_id` (bila ada).
- Ubah status: `PATCH /api/v1/admin/gaps/{gap_id}` body `{status}` → `{gap_id, status, updated_at}`. Transisi ditampilkan sebagai pilihan eksplisit `open → in_progress → resolved`/`dismissed`.

#### 3.6.4 Audit Log & Verifikasi Rantai — `/app/admin/audit`
- Tabel dari `GET /api/v1/admin/audit?from_seq=&to_seq=&limit=&cursor=` (K4: hanya empat parameter ini) → `{items: AuditRecordDto[], next_cursor}`. Kolom: `seq`, `event_type`, `actor_user_id`, `session_id`, `request_id`, `recorded_at`, `record_hash` (potong), `prev_hash` (potong).
- Detail baris: `payload` dirender sebagai JSON terformat **read-only** (bukan editor); hash penuh di tooltip.
- Tombol **Verifikasi Integritas Rantai**: `GET /api/v1/admin/audit/verify?from_seq=&to_seq=` → `{checked, first_broken_seq, head_hash}`.
  - `first_broken_seq = null` → banner hijau "Rantai utuh (N record diperiksa)" + `head_hash`.
  - `500 AUDIT_CHAIN_BROKEN` **atau** `first_broken_seq` terisi → banner merah dengan `seq` pertama yang rusak; tampilkan `request_id`; **dilarang** menawarkan "perbaiki" dari UI.

#### 3.6.5 Rute yang sengaja tidak dipakai UI V1
- `POST /api/v1/admin/ingest-results` — registrasi `IngestResult` dari Modul #1; memerlukan payload mesin (bukan manusia) dan menulis registry. UI V1 **tidak** menyediakan formulir ini. Keputusan tercatat di D8; bukan kelalaian.

### 3.7 Matriks peran

| Kemampuan | `user_kantor` | `admin_sop` |
| :--- | :---: | :---: |
| Login, `/me`, logout, refresh | ya | ya |
| Sesi milik sendiri (list/detail/messages/close/handover) | ya | ya |
| Aset `approved` via `/api/v1/assets/{id}` | ya | ya |
| Panel Dokumen / Aset / Gap / Audit | tidak (nav tersembunyi, `403` ditangani) | ya |
| Pratinjau aset non-`approved` | tidak | ya |

---

## 4. Arah Visual OpenDesign, Aksesibilitas (WCAG 2.2 AA) & Responsivitas

### 4.1 Arah estetika — *clinical operations console*

Tenang, padat-informasi, tanpa dekorasi. Tiga prinsip yang mengikat setiap halaman:

1. **Hierarki lewat kepadatan, bukan warna.** Satu aksen biru kantor; warna semantik hanya untuk status (stage, review, gap, audit).
2. **Kode adalah warga kelas satu.** Blok SQL/CLI/XML memakai tipografi monospace, latar gelap terpisah, dan selalu membawa banner advisory.
3. **Keadaan sistem selalu terlihat.** Setiap panggilan jaringan punya empat keadaan eksplisit: *idle*, *memuat* (skeleton), *kosong* (dengan alasan), *gagal* (dengan `request_id`). Tidak ada indikator proses tanpa teks.

### 4.2 Design Tokens (DECIDED, D4)

Didefinisikan di `web/src/styles/tokens.css` sebagai CSS custom properties pada `:root`; tema gelap menimpa lewat `html[data-theme="dark"]`. **Tidak ada warna hard-coded di komponen.**

| Grup | Token | Nilai (terang) | Gelap |
| :--- | :--- | :--- | :--- |
| Permukaan | `--surface-canvas` | `#F7F8FA` | `#0B1220` |
| | `--surface-raised` | `#FFFFFF` | `#131C2B` |
| | `--surface-sunken` | `#EEF1F5` | `#0F172A` |
| Garis | `--border-subtle` | `#DCE1E8` | `#243247` |
| | `--border-strong` | `#B9C2CE` | `#3A4A62` |
| Teks | `--text-primary` | `#101828` | `#E6EDF6` |
| | `--text-secondary` | `#475467` | `#A8B4C6` |
| | `--text-muted` | `#667085` | `#7D8AA0` |
| Aksen | `--accent` | `#1F4E79` | `#5A9BD8` |
| | `--accent-hover` | `#17405F` | `#7CB2E4` |
| | `--focus-ring` | `#2563EB` | `#93C5FD` |
| Semantik | `--ok-fg` / `--ok-bg` | `#1E7B4D` / `#E6F4EC` | `#7BD3A6` / `#0F2A1D` |
| | `--warn-fg` / `--warn-bg` | `#8A5A00` / `#FFF4D6` | `#F2C766` / `#2B2109` |
| | `--danger-fg` / `--danger-bg` | `#B42318` / `#FDECEA` | `#FCA5A5` / `#2C1213` |
| | `--info-fg` / `--info-bg` | `#1F4E79` / `#E8F0F7` | `#9EC5E8` / `#12233A` |
| Stage | `--stage-interview` | `#6B7280` | `#94A3B8` |
| | `--stage-analyze` | `#1F4E79` | `#5A9BD8` |
| | `--stage-confirm` | `#8A5A00` | `#F2C766` |
| | `--stage-verdict` | `#1E7B4D` | `#7BD3A6` |
| Kode | `--code-bg` / `--code-fg` | `#0F172A` / `#E2E8F0` | `#060B14` / `#DCE6F2` |
| Spasi | `--space-1..8` | `4, 8, 12, 16, 24, 32, 48, 64 px` | sama |
| Radius | `--radius-sm/md/lg` | `4 / 8 / 12 px` | sama |
| Tipografi | `--font-sans` | `"Inter", system-ui, sans-serif` | sama |
| | `--font-mono` | `"JetBrains Mono", ui-monospace, monospace` | sama |
| | `--text-xs..2xl` | `12 / 13 / 14 / 16 / 18 / 22 px`, tinggi baris 1.5 | sama |
| Bayangan | `--shadow-1`/`--shadow-2` | `0 1px 2px rgba(16,24,40,.06)` / `0 8px 24px rgba(16,24,40,.12)` | lebih pekat |

**Font:** `Inter` dan `JetBrains Mono` **di-bundle lokal** sebagai `.woff2` di `web/public/fonts/` beserta berkas lisensi OFL. `font-display: swap`. **Nol** `fonts.googleapis.com`/`fonts.gstatic.com`/`cdn.*`.

**Huruf monospace wajib** untuk: kode error `ORA-*`/`SBL-*`/`PLS-*`, blok CLI, SQL, XML, hash (`content_sha256`, `record_hash`), `request_id`, `session_id`, `gap_id`.

### 4.3 Aksesibilitas — WCAG 2.2 AA (mengikat)

| Butir | Kewajiban |
| :--- | :--- |
| Kontras (1.4.3/1.4.11) | Teks normal ≥ 4.5:1; teks besar & batas komponen/fokus ≥ 3:1. **Diverifikasi `@axe-core/playwright`**, bukan diklaim manual |
| Fokus (2.4.7/2.4.11) | `outline: 2px solid var(--focus-ring)` + `outline-offset: 2px`; tidak pernah `outline: none` tanpa pengganti; tidak terpotong elemen `overflow` |
| Keyboard (2.1.1) | Seluruh alur dapat diselesaikan tanpa mouse: login → pilih segmen → kirim → konfirmasi → handover; `Esc` menutup drawer/modal; `Enter` mengirim; `Tab` urut sesuai visual |
| Tidak bergantung warna (1.4.1) | Status punya ikon/teks selain warna (badge bulatan + label) |
| Nama & peran (4.1.2) | Semua kontrol punya `aria-label`/label nyata; ikon dekoratif `aria-hidden="true"` |
| Streaming (4.1.3) | Wadah jawaban `aria-live="polite"` `aria-atomic="false"`; **tidak** `assertive`; daftar pesan `role="log"` |
| Target sentuh (2.5.8) | Minimal 24×24 px, tanpa kontrol bertumpuk |
| Zoom/reflow (1.4.10) | 320 px tanpa scroll horizontal; 200% zoom tetap terbaca |
| Gerak (2.3.3) | Animasi hanya transisi ≤ 150 ms pada `opacity`/`transform`, hormati `prefers-reduced-motion` |
| Bahasa | `<html lang="id">`; istilah teknis Siebel/Oracle tidak diterjemahkan (D7) |

### 4.4 Responsivitas

Breakpoint: `< 640` (mobile), `640–1023` (tablet), `≥ 1024` (desktop), `≥ 1440` (wide).

- **390 px** (acuan PRD): satu kolom. Sidebar sesi = drawer dari kiri (`<dialog>` atau `<details>` terkontrol), stage bar = 4 titik + label aktif saja, tabel admin = kartu bertumpuk dengan label field, blok kode `overflow-x: auto` (bukan memaksa halaman melebar).
- **Desktop:** sidebar tetap 280 px, area percakapan maksimal `72ch`, panel sitasi di kolom kanan (≥ 1280 px) atau di bawah jawaban (< 1280 px).
- Tidak ada `overflow` horizontal pada `body` di lebar mana pun — diuji Playwright (§6.3).

---

## 5. Keamanan Frontend, Error Handling & Kontrak API

### 5.1 Matriks 25 rute (kontrak aktual `6128286`)

Sumber: `router.rs:21-72`. Auth: `public` = tanpa bearer; `bearer` = `AuthUser`; `admin` = `RequireAdmin`. Semua error non-2xx memakai `ErrorEnvelope` (§5.2).

| # | Method | Path | Auth | Request | Sukses | Error utama |
| :---: | :--- | :--- | :--- | :--- | :--- | :--- |
| 1 | GET | `/healthz` | public | — | 200 `{status, version}` | — |
| 2 | GET | `/readyz` | public | — | 200 `{status:"ready"}` | 503 `DEPENDENCY_UNAVAILABLE` |
| 3 | POST | `/api/v1/auth/login` | public | `{username, password}` | 200 `TokenResponse` | 401 `INVALID_CREDENTIALS`, 423 `ACCOUNT_LOCKED`, 429 `RATE_LIMITED` |
| 4 | POST | `/api/v1/auth/refresh` | public | `{refresh_token}` | 200 `TokenResponse` (rotasi) | 401 `INVALID_REFRESH_TOKEN`, 401 `REFRESH_REUSE_DETECTED` |
| 5 | POST | `/api/v1/auth/logout` | bearer | `{refresh_token?}` opsional | **204** | 401 |
| 6 | GET | `/api/v1/auth/me` | bearer | — | 200 `MeResponse` | 401 |
| 7 | GET | `/api/v1/sessions` | bearer | `?limit=&cursor=&include_closed=` | 200 `{items, next_cursor}` | 401, 400 |
| 8 | POST | `/api/v1/sessions` | bearer | `{segment?}` | **201** `SessionCreatedResponse` | 429 `SESSION_LIMIT` |
| 9 | GET | `/api/v1/sessions/{session_id}` | bearer | `?after_turn=` | 200 `SessionDetailResponse` | 404 `SESSION_NOT_FOUND` |
| 10 | POST | `/api/v1/sessions/{session_id}/messages` | bearer | `{content, log_paste?}` + `?stream=` | 200 SSE (default) / 200 `TurnResponse` (`stream=false`) | 409 `STAGE_CONFLICT`, 413 `PAYLOAD_TOO_LARGE`, 422, 503, 504 (non-SSE) |
| 11 | POST | `/api/v1/sessions/{session_id}/close` | bearer | — | 200 `CloseSessionResponse` | 404 |
| 12 | POST | `/api/v1/sessions/{session_id}/handover` | bearer | — | **201** `HandoverResponse` | 409 `STAGE_CONFLICT` (belum VERDICT) |
| 13 | POST | `/api/v1/admin/ingest-results` | admin | `IngestRegisterRequest` | 201 `RegisterIngestResponse` | 409 `STALE_VERSION_REJECTED`, 409 `SCHEMA_MISMATCH`, 413 — **tidak dipakai UI V1** (§3.6.5) |
| 14 | GET | `/api/v1/admin/documents` | admin | `?segment=&source_type=&q=&include_archived=&limit=&cursor=` | 200 `DocumentListResponse` | 400, 403 |
| 15 | GET | `/api/v1/admin/documents/similar` | admin | `?title=&segment=&limit=` | 200 `SimilarDocumentResponse` | 400 (judul kosong), 403 |
| 16 | GET | `/api/v1/admin/documents/{doc_id}/consistency` | admin | — | 200 `ConsistencyResponse` | 404 `DOCUMENT_NOT_FOUND` |
| 17 | POST | `/api/v1/admin/documents/{doc_id}/archive` | admin | — | 200 `ArchiveDocumentResponse` | 404 |
| 18 | GET | `/api/v1/assets/{asset_id}` | bearer | — | 200 byte + `ETag` (hanya `approved`) | 404 `ASSET_NOT_FOUND` (termasuk pending/rejected) |
| 19 | GET | `/api/v1/admin/assets` | admin | `?review_status=&doc_id=&limit=&cursor=` | 200 `AssetListResponse` | 400 (status tak sah), 403 |
| 20 | GET | `/api/v1/admin/assets/{asset_id}/preview` | admin | — | 200 byte + `X-Review-Status` | 404 |
| 21 | POST | `/api/v1/admin/assets/{asset_id}/review` | admin | `{decision, note?}` | 200 `ReviewAssetResponse` | 404, 409 `REVIEW_CONFLICT` |
| 22 | GET | `/api/v1/admin/gaps` | admin | `?status=&segment=&limit=&cursor=` | 200 `GapListResponse` | 400, 403 |
| 23 | PATCH | `/api/v1/admin/gaps/{gap_id}` | admin | `{status}` | 200 `GapPatchResponse` | 404 `GAP_NOT_FOUND`, 400 |
| 24 | GET | `/api/v1/admin/audit` | admin | `?from_seq=&to_seq=&limit=&cursor=` | 200 `AuditListResponse` | 400, 403 |
| 25 | GET | `/api/v1/admin/audit/verify` | admin | `?from_seq=&to_seq=` | 200 `AuditVerifyResponse` | 500 `AUDIT_CHAIN_BROKEN` |

**DTO yang mengikat UI** (nama field persis, `models.rs`):

| DTO | Field | Baris |
| :--- | :--- | :--- |
| `TokenResponse` | `access_token, expires_in, refresh_token, user{user_id, username, role}` | 265-271 |
| `MeResponse` | `user_id, username, role, expires_at` | 421-427 |
| `CreateSessionRequest` | `segment?` | 286-291 |
| `SessionCreatedResponse` | `session_id, stage, slots, created_at` | 293-299 |
| `SessionSummaryDto` | `session_id, stage, segment, turn_count, created_at, updated_at, closed_at` | 320-329 |
| `SessionDetailResponse` | `session_id, segment, stage, verdict_kind, slots, fast_path, closed_at, messages[]` | 360-370 |
| `MessageDto` | `turn_index, role, content, citations?, created_at` | 351-358 |
| `MessageRequest` | `content, log_paste?` | 379-385 |
| `TurnResponse` | `stage, previous_stage, fast_path, reply, citations, verdict_kind, done` | 394-403 |
| `CloseSessionResponse` | `session_id, closed_at, already_closed` | 405-410 |
| `HandoverResponse` | `handover_id, markdown, citations` | 412-417 |
| `DocumentSummaryDto` | `doc_id, source_filename, segment, source_type, active_version, latest_ingested_version, valid_from, is_archived, chunk_count, updated_at` | 65-77 |
| `SimilarDocumentDto` | `doc_id, source_filename, segment, doc_version, valid_from, score` | 102-110 |
| `ConsistencyResponse` | `doc_id, consistent, registry_version, vector_version` | 117-123 |
| `ArchiveDocumentResponse` | `doc_id, archived, points_deactivated` | 136-141 |
| `AssetSummaryDto` | `asset_id, doc_id, doc_version, mime_type, content_sha256, caption, section_heading, review_status` | 143-153 |
| `ReviewAssetResponse` | `asset_id, review_status, reviewed_at` | 237-242 |
| `GapSummaryDto` | `gap_id, session_id, segment, query_text, status, occurrence_count, created_at, updated_at` | 448-458 |
| `GapPatchResponse` | `gap_id, status, updated_at` | 472-477 |
| `AuditRecordDto` | `seq, event_type, actor_user_id, session_id, request_id, payload, recorded_at, prev_hash, record_hash` | 489-500 |
| `AuditVerifyResponse` | `checked, first_broken_seq, head_hash` | 515-520 |
| `RegisterIngestResponse` | `doc_id, doc_version, active_version, points_upserted, points_deactivated, points_pruned, assets_registered` | 125-134 |

**Event SSE** (`sse.rs:19-126`): `stage {stage, previous_stage, fast_path, turn_index}`; `slots {slots, missing[]}`; `token {delta}`; `citations {status, hits[{doc_id, source_filename, segment, doc_version, section_heading, content_sha256, asset_ids[]}]}`; `notice {code, message}`; `tool_call {tool_name, step, args_sha256, receipt_seq}`; `tool_result {tool_name, is_error, duration_ms, receipt_seq, summary}`; `done {request_id, trace_id, stage, verdict_kind, audit_seq, partial}`; `error {code, message, request_id}`. Semua payload memakai `deny_unknown_fields` — klien **tidak** mengirim balik objek ini ke server.

### 5.2 Format error & matriks UX

`ErrorEnvelope` = `{ "error": { "code": "SCREAMING_SNAKE_CASE", "message": string, "request_id"?: string, "details"?: object } }` (`crates/triage-engine/src/models.rs:24-38`). Untuk seluruh kode 500, `message` selalu `"internal server error"` (konstanta `INTERNAL_ERROR_MESSAGE`, `models.rs:41`) — UI **tidak** boleh berusaha menggali detail internal.

| Kode | HTTP | Perlakuan UI |
| :--- | :---: | :--- |
| `INVALID_ARGUMENT` | 400 | Tandai field terkait; bila tak jelas, banner + `request_id` |
| `INVALID_CREDENTIALS` | 401 | Pesan generik di form login |
| `UNAUTHORIZED` | 401 | Coba refresh **sekali**; gagal → bersihkan state → `/app/login` |
| `INVALID_REFRESH_TOKEN` | 401 | Sama seperti di atas, tanpa retry |
| `REFRESH_REUSE_DETECTED` | 401 | Logout paksa + pesan "Sesi diakhiri karena alasan keamanan" |
| `FORBIDDEN` | 403 | Halaman "Akses ditolak" + tombol kembali; nav admin disembunyikan |
| `SESSION_NOT_FOUND`, `DOCUMENT_NOT_FOUND`, `ASSET_NOT_FOUND`, `GAP_NOT_FOUND`, `ASSET_STORAGE_UNSUPPORTED` | 404 | Empty state objek ("tidak ditemukan") — **bukan** crash; 404 aset **tidak** membedakan pending/rejected |
| `STAGE_CONFLICT` | 409 | Bila `details.reason === "TURN_IN_FLIGHT"` → banner giliran berjalan; bila `"NO_PENDING_ANALYSIS"` → minta ulang ANALYZE; bila pesan "session is closed" → kunci composer |
| `STALE_VERSION_REJECTED`, `SCHEMA_MISMATCH` | 409 | Hanya relevan ingest (bukan UI V1); bila muncul → banner + `request_id` |
| `REVIEW_CONFLICT` | 409 | "Sudah ditinjau pengguna lain" + segarkan baris |
| `SLOT_INCOMPLETE`, `STAGE_STALLED`, `LOOP_BUDGET_EXHAUSTED`, `NO_PROGRESS`, `SESSION_TOKEN_BUDGET_EXHAUSTED` | 422 | Banner non-fatal + saran (mulai sesi baru / perjelas gejala); sesi tetap terbuka |
| `PAYLOAD_TOO_LARGE` | 413 | Tandai field (16 KiB pesan / 200 KiB log) sebelum kirim bila mungkin |
| `ACCOUNT_LOCKED` | 423 | Hitung-mundur dari `details.locked_until` (K2) |
| `SESSION_LIMIT` | 429 | Dialog tutup sesi lama (K3) |
| `RATE_LIMITED` | 429 | Hitung-mundur `details.retry_after_secs`; nonaktifkan aksi |
| `DEPENDENCY_UNAVAILABLE` | 503 | "Layanan belum siap" + tombol coba lagi |
| `MODEL_UNAVAILABLE`, `PROVIDER_FALLBACK_EXHAUSTED` | 503 | Banner + saran ulangi; jangan auto-retry lebih dari sekali |
| `TURN_TIMEOUT` | 504 (non-SSE) / event `error` (SSE) | Tandai jawaban terpotong + tombol ulangi |
| `AUDIT_CHAIN_BROKEN` | 500 | Banner merah + `first_broken_seq`; tanpa aksi perbaikan |
| `TOOL_NOT_ALLOWED`, `TOOL_VALIDATION_FAILED` | 502 | Banner "tool internal menolak permintaan" + `request_id` |
| `CONFIG_INVALID`, `INTERNAL` | 500 | Banner generik + `request_id` untuk dilaporkan ke operator |

**Setiap tampilan error menyertakan `request_id`** (dari body; bila absen, dari header `x-request-id` — `router.rs:98-121`) dengan tombol *Salin*. Tidak ada stack trace, path server, SQL, atau nama tabel yang pernah tampil.

### 5.3 Matriks keamanan frontend

| Kontrol | Ketetapan | Cara dibuktikan |
| :--- | :--- | :--- |
| **Token storage** (D1) | `access_token` + `refresh_token` **hanya** di memori modul (`src/lib/auth/store.ts`). Nol `localStorage`/`sessionStorage`/`IndexedDB`/`document.cookie` | ESLint `no-restricted-globals` + test unit; grep gate §6.2 |
| **`?token=` diblokir** | Tidak pernah dibentuk klien. Server **sudah** menolak token di query (`auth/middleware.rs:119-127` → `401`) — lapisan kedua | Uji unit pembangun URL: hasil tidak memuat `token=`; uji E2E memastikan `<img src>` tidak pernah memuat token |
| **`AuthenticatedImage`** | `fetch` + `Authorization` → `blob()` → `createObjectURL`; `revokeObjectURL` pada cleanup/ganti/logout | Test komponen menghitung `revokeObjectURL` = `createObjectURL` setelah unmount |
| **CSP** | String §2.3, dipasang server hanya untuk `/app/**` | Uji Rust header + Playwright tanpa pelanggaran CSP (konsol bersih) |
| **Tanpa inline style** | Konsekuensi `style-src 'self'` | ESLint `no-restricted-syntax` pada atribut `style` |
| **XSS/Markdown** (D3) | `react-markdown` **tanpa** `rehype-raw`; `urlTransform` hanya `http`/`https`/`mailto` + relatif; nol `dangerouslySetInnerHTML` | Uji unit: payload `<img src=x onerror=alert(1)>` dan `javascript:` dirender sebagai teks/URL netral |
| **Blok kode** | Selalu teks (`<pre><code>`), tombol Copy memakai Clipboard API | Uji komponen: tidak ada elemen yang dapat dieksekusi |
| **AbortController** | Setiap `fetch`/`read` dibatalkan pada unmount, ganti sesi, logout, dan tombol Batalkan | Uji: abort saat streaming → tidak ada `setState` setelah unmount |
| **Refresh mutex** | Satu `refresh` in-flight; 401 beruntun menunggu promise yang sama; maksimal **satu** percobaan ulang per request | Uji unit: 3 request 401 serentak → **1** panggilan `/auth/refresh` |
| **CSRF** | Tidak relevan: tidak ada cookie; semua mutasi memakai `Authorization` header | Pernyataan desain + tidak ada CORS di server |
| **Clickjacking** | `X-Frame-Options: DENY` + `frame-ancestors 'none'` | Uji header Rust |
| **Rahasia** | Tidak ada token/kredensial di log, URL, atau pesan error UI | `gitleaks` + review diff |
| **Advisory-only** | Nol tombol eksekusi; banner pada setiap blok kode | Uji negatif: kueri DOM untuk tombol berlabel eksekusi = 0 |

### 5.4 Kontrak `fetch` klien

- Base URL relatif: `/api/v1/...` (same-origin). **Tidak ada** `VITE_API_BASE_URL` absolut; konfigurasi absolut akan melanggar CSP `connect-src 'self'` dan tidak diizinkan.
- Header wajib: `Authorization: Bearer <access>`, `Accept: application/json` (`text/event-stream` untuk SSE), `Content-Type: application/json` hanya bila ada body.
- `x-request-id` **tidak** dikirim klien (server membuat); klien hanya **membaca** untuk ditampilkan.
- `401` → satu refresh → ulangi permintaan asli **sekali**; gagal → logout bersih.
- Respons non-JSON (mis. 502 proxy) → tampilkan banner generik; jangan `JSON.parse` tanpa guard.

---

## 6. Strategi Pengujian & Quality Gates

### 6.1 Piramida uji

| Lapis | Alat | Cakupan minimum |
| :--- | :--- | :--- |
| Unit (`src/lib/`) | Vitest | `api/client` (retry 401, parsing `ErrorEnvelope`, abort), `sse.ts` (pecah event, multi-`data:`, chunk terpotong di tengah baris, `done` terminal, EOF tanpa `done`), `auth/store` (mutex refresh), formatter |
| Komponen | Vitest + Testing Library | `AuthenticatedImage` (revoke lifecycle), `CodeBlock` (copy + banner), `Markdown` (XSS), `StageProgress`, `SlotTracker`, `Composer` (batas byte, `AbortController`), `LoginPage` (401/423/429) |
| Integrasi fitur | Vitest + MSW | Alur triage dengan server tiruan: `stage→slots→token→citations→done`, jalur `error→done{partial}`, `409 TURN_IN_FLIGHT`, `429 SESSION_LIMIT`, `422` |
| E2E | Playwright + `@axe-core/playwright` | Login → triage → konfirmasi → handover; admin review aset; audit verify; 390 px tanpa overflow; **nol** request lintas origin; nol pelanggaran CSP/axe |
| Rust | `cargo test -p triage-engine --test portal_static_test` | Montase `/app` (aktif/nonaktif), fallback SPA, traversal 404, header CSP, cache `index.html` |

**Ambang coverage:** `lines/functions/branches/statements ≥ 80%` **untuk `src/lib/` dan `src/features/`** (dikonfigurasi di `vite.config.ts` `test.coverage.thresholds`, dengan `perFile: true`). Halaman presentasional murni boleh < 80%, tetapi tidak boleh 0.

### 6.2 Gate per task (wajib hijau sebelum lanjut)

```bash
# di web/
pnpm install --frozen-lockfile
pnpm run typecheck          # tsc --noEmit
pnpm run lint               # eslint . --max-warnings=0
pnpm run test               # vitest run --coverage (ambang 80%)
pnpm run build              # vite build
node scripts/check-offline-bundle.mjs
pnpm exec playwright test   # smoke + a11y + zero-external-request
```
```powershell
# Rust (di lightvela-vm; mesin kerja ini tanpa MSVC)
powershell -ExecutionPolicy Bypass -File ./scripts/vm-cargo.ps1 -CargoCmd "cargo fmt --all -- --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test -p triage-engine --test portal_static_test"
# Repo
gitleaks detect --source . --redact --no-banner
./init.sh            # atau: powershell -ExecutionPolicy Bypass -File ./init.ps1
```

### 6.3 Bukti "offline" yang tidak bisa dibodohi

1. **Runtime (utama):** Playwright memasang `page.on("request")`; setiap URL yang **bukan** same-origin (dan bukan `blob:`/`data:`) menggagalkan tes. Ini membuktikan perilaku nyata, bukan string di bundle.
2. **Statis (sekunder):** `check-offline-bundle.mjs` memindai `dist/**` untuk `https?://` dengan *allowlist* namespace yang **tidak pernah di-fetch**: `http://www.w3.org/2000/svg`, `http://www.w3.org/1999/xhtml`, `http://www.w3.org/1999/xlink`, `http://www.w3.org/XML/1998/namespace`. Selain itu → gagal. (Tanpa allowlist ini, setiap ikon SVG menjadi positif palsu.)
3. **Jaringan:** E2E memakai `page.route("**/*")` yang hanya mengizinkan origin aplikasi dan `abort()` host lain, sehingga kegagalan CDN terlihat sebagai kegagalan tes.

### 6.4 Uji Rust untuk `/app` (Task 0)

Berkas baru `crates/triage-engine/tests/portal_static_test.rs`, memakai fixture in-memory yang sudah ada (`InMemory*` repository + `ApiState::new` + `with_portal_static_dir`). Kasus wajib:

1. `portal_static_dir = None` → `GET /app` = **404** (perilaku hari ini dipertahankan).
2. `portal_static_dir = Some(tmp)` dengan `index.html` → `GET /app` = 200 + `text/html` + CSP persis §2.3.
3. `GET /app/triage/abc` → 200 + isi `index.html` (fallback SPA).
4. `GET /app/assets/app-abc123.js` → 200 + `Cache-Control` immutable.
5. `GET /app/../Cargo.toml`, `/app/%2e%2e/etc/passwd`, `/app/..%5cwindows%5cwin.ini` → 404; tidak ada byte di luar direktori.
6. `GET /api/v1/auth/me` tanpa bearer → tetap `401` (nest statis tidak membajak API).
7. CSP **tidak** dipasang pada respons `/api/v1/*` (agar tidak menyimpang dari kontrak Modul #3).

### 6.5 Risiko & mitigasi

| ID | Risiko | Dampak | Mitigasi |
| :--- | :--- | :--- | :--- |
| `R1` | Build butuh registry npm (internet/mirror) sekali saat Task 1 | Build gagal di intranet ketat | `pnpm-lock.yaml` di-commit; `pnpm install --frozen-lockfile`; kebutuhan mirror/Verdaccio dicatat sebagai prasyarat, **bukan** asumsi |
| `R2` | `tower-http` fitur `fs` menambah `http-range-header` ke `Cargo.lock` | `Cargo.lock` berubah; VM perlu `--PullLock` | Task 0 memakai `-PullLock` dan men-commit lockfile yang dihasilkan VM |
| `R3` | `Cargo.lock` saat ini **kotor** (perubahan belum commit milik user) | Bentrok saat Task 0 | Task 0 tidak dimulai sebelum Owner/AGY memutuskan status perubahan itu (§9.2 butir 4) |
| `R4` | SSE ter-buffer (K5) membuat UI tampak "diam" | Persepsi lambat | Skeleton + label tahap + `aria-busy`; tidak mengklaim streaming per-token |
| `R5` | `style-src 'self'` memblokir inline style | Layout rusak senyap | Larangan ESLint + uji CSP di Playwright (konsol tanpa pelanggaran) |
| `R6` | Tidak ada endpoint/CLI pembuatan user | E2E login tidak bisa disiapkan dari UI | User uji disisipkan via SQL fixture di DB uji (`TRIAGE_TEST_DATABASE_URL`), pola yang sudah dipakai `tests/triage_live_test.rs:195-205`; **tidak** menyentuh produksi |

---

## 7. Keputusan Arsitektur Terkunci (DECIDED)

| ID | Keputusan | Status | Konsekuensi / batas |
| :--- | :--- | :--- | :--- |
| **D1** | **Token di memori saja.** `access_token` dan `refresh_token` disimpan pada modul `src/lib/auth/store.ts` (closure), tidak pernah dipersistenkan. `refresh` otomatis saat `401` (satu kali). **Reload halaman = sesi hilang → login ulang bersih.** Opsi cookie `HttpOnly; SameSite=Strict` **ditolak untuk V1** karena `POST /auth/login` saat ini mengembalikan token di body JSON (`models.rs:265-271`, `handlers/auth.rs:34-39`) dan tidak men-set cookie apa pun; menambah jalur cookie = perubahan Rust di luar gate Phase 1–3 → diusulkan sebagai amandemen backend terpisah bila Owner menghendaki sesi tahan-reload. | **DECIDED** | Reload = re-login (diterima untuk intranet V1). Nol `localStorage`/`sessionStorage`/`cookie` untuk token. |
| **D2** | **pnpm 10.6.2 + React 19 + TypeScript 5 strict + Vite 7**, lockfile ter-commit, Node 24.22.1 (terverifikasi di mesin). Tidak ada `npm`/`yarn` campuran. | **DECIDED** | Satu package manager; CI memakai `--frozen-lockfile` |
| **D3** | **Markdown aman tanpa HTML mentah:** `react-markdown` + `remark-gfm`, **tanpa** `rehype-raw`/`dangerouslySetInnerHTML`; `urlTransform` hanya `http`/`https`/`mailto`/relatif; blok kode selalu lewat `CodeBlock` | **DECIDED** | HTML di jawaban model dirender sebagai teks; ini disengaja |
| **D4** | **CSS Modules + CSS Custom Properties**; token §4.2 sebagai satu-satunya sumber warna; tema gelap via `html[data-theme]`; **tanpa** Tailwind/CSS-in-JS runtime; font lokal OFL | **DECIDED** | Nol permintaan CDN font; nol inline style (CSP) |
| **D5** | **Static mount same-origin di `triage-engine`:** `tower-http 0.6.11` fitur `fs` + `ServeDir` dengan fallback `ServeFile(index.html)`, dipasang hanya bila `portal_static_dir` di-set; CSP hanya untuk `/app/**`; `ApiState::with_portal_static_dir()` (builder, default `None`) | **DECIDED** | Task 0 menyentuh `crates/triage-engine` (dokumentasi saja pada putaran ini; kode saat Task 0) |
| **D6** | **Error-code UX** memakai tabel §5.2 apa adanya; `request_id` selalu ditampilkan; **tidak ada** pemetaan ulang kode di klien (kode server = kontrak) | **DECIDED** | Kode tak dikenal → tampilkan kode mentah + `request_id` |
| **D7** | **Bahasa UI: Indonesia operasional**, istilah teknis baku Siebel/Oracle tetap Inggris (`segment`, `environment`, `VERDICT`, `SOP-Gap`; `approve/reject` ditampilkan sebagai *Setujui/Tolak* dengan label Inggris dalam tanda kurung) | **DECIDED** | Label konsisten; `<html lang="id">` |
| **D8** | **Scope V1:** seluruh halaman §3 kecuali (a) formulir `/admin/ingest-results`, (b) unggah berkas, (c) PWA/offline cache, (d) multi-bahasa, (e) dark mode otomatis (hanya toggle manual), (f) notifikasi push/email | **DECIDED** | Semua pengecualian tercatat di §8.2; tidak ada yang "hilang diam-diam" |

---

## 8. Success Criteria & Boundaries

### 8.1 Kriteria sukses (terukur)

1. **Nol request lintas origin** pada seluruh alur E2E (§6.3 butir 1) — 0 pelanggaran.
2. **Nol token di storage persisten:** nol `localStorage`/`sessionStorage`/`document.cookie` yang memuat token; grep gate + ESLint.
3. **Nol tombol eksekusi:** 0 elemen yang memicu eksekusi SQL/CLI/SSH; setiap blok kode membawa banner advisory.
4. **RBAC terlihat & ditegakkan:** `user_kantor` tidak dapat membuka `/app/admin/*` (guard + `403` ditangani), nav admin tidak dirender.
5. **Kontrak API 100% terpetakan:** 25 rute §5.1 punya penanganan eksplisit (dipakai atau dinyatakan out-of-scope dengan alasan).
6. **Aksesibilitas:** 0 pelanggaran `axe-core` level serious/critical pada 5 halaman utama; navigasi keyboard menyelesaikan alur triage penuh.
7. **Responsif:** 390 px & 320 px tanpa scroll horizontal pada semua halaman.
8. **Kualitas:** `tsc`, `eslint --max-warnings=0`, Vitest (ambang 80%), `vite build`, Playwright, `cargo fmt/clippy/test` (VM), `gitleaks` 0, `init.sh` PASS.

### 8.2 Non-goals yang dikunci

Formulir ingest, unggah berkas, PWA, multi-bahasa, dark-mode otomatis, notifikasi, integrasi SSO/LDAP kantor (di luar V1), dan segala bentuk eksekusi DB/CLI.

### 8.3 Batas kerja

**Always:** same-origin; bearer header; token di memori; banner advisory; `request_id` pada error; mengandalkan scrub server-side (tidak mengulang scrub di klien sebagai pengganti).
**Ask first:** menambah dependensi runtime di luar §2.1; mengubah CSP; menambah rute UI baru; mengubah `crates/triage-engine` di luar Task 0.
**Never:** menyentuh `C:/Users/Administrator/web`; menyimpan token di storage; memakai CDN; mengeksekusi SQL/CLI; menurunkan `CONSTRAINTS.md`; commit `tasks/worker-inbox.md`.

---

## 9. Out of Scope (Deferred) & Catatan Terbuka untuk Audit

### 9.1 Ditunda (bukan V1)

- Halaman unggah/registrasi dokumen (butuh Modul #1 di sisi klien + keputusan kebijakan).
- Sesi tahan-reload via cookie `HttpOnly` (butuh amandemen kontrak auth backend — D1).
- Streaming token sejati & keepalive SSE (butuh perubahan handler menjadi `Body::from_stream`; K5).
- PWA/offline cache, notifikasi, SSO kantor, ekspor CSV/PDF audit.
- Evaluasi recall/faithfulness (Promptfoo) — milik Modul #3 (`CONSTRAINTS.md` §3).

### 9.2 Catatan untuk auditor AGY

1. **Putaran ini hanya Phase 1–3.** Nol berkas `web/`, nol perubahan `crates/`. Commit tunggal memuat 3 dokumen.
2. **Selisih K1–K5** (§0.1) adalah temuan dari membaca kode, bukan usulan mengubah kode. Bila AGY memutuskan backend yang harus berubah (mis. `locked_until` → `retry_after_secs`, atau SSE flush bertahap), itu menjadi amandemen Modul #3, **bukan** perubahan yang diselundupkan ke Modul #4.
3. **Belum ada satu baris pun kode yang dijalankan**, sehingga tidak ada klaim "lokal-ok" di dokumen ini; seluruh artefak berstatus **dibuat** dan **statis-ok** (struktur/link), bukan terverifikasi runtime.
4. **`Cargo.lock` kotor** di worktree saat dokumen ini disusun (perubahan belum commit, bukan milik putaran ini). Task 0 tidak boleh dimulai sebelum status itu diputuskan.
