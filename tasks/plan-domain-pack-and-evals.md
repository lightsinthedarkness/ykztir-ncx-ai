# Domain Context Pack, Golden Benchmark & Promptfoo CI Gate — Implementation Plan (F5)

> **For agentic workers:** REQUIRED SUB-SKILL: `incremental-implementation` + `test-driven-development` (RED → GREEN → REFACTOR) + `verification-before-completion`. Satu task = satu commit; jangan buka task berikutnya sebelum gate task saat ini lulus. Jangan menggabungkan dua task dalam satu commit.

- **Module ID:** `domain-pack-and-evals` (`F5-domain-pack-and-evals`)
- **Revision:** v2 — 2026-12-02, menutup 3 Critical + 5 Important + 4 Minor audit Gate G1 (049d569c)
- **Approved Spec:** [spec/SPEC-domain-pack-and-evals.md](../spec/SPEC-domain-pack-and-evals.md) — v2 (K1–K15, D1–D13)
- **Task Checklist:** [tasks/todo-domain-pack-and-evals.md](todo-domain-pack-and-evals.md)
- **Quality Contract:** [CONSTRAINTS.md](../CONSTRAINTS.md) — bagian 2 blocking gates & bagian 3 eval thresholds
- **Upstream (DONE, `main` `d1961ca`):** `crates/sop-ingestion` CLI + `CommandSafeChunker`; `crates/triage-engine` 25 endpoint + SSE aktual; `web/` F4 (265 test, Playwright 7/7, chunk 555.668 B)
- **Branch:** `feat/domain-pack-and-evals` (dari `main` `d1961ca`). Tanpa push, tanpa merge ke `main`.
- **Gate fase:** Phase 1–3 (SPEC/PLAN/TODO) selesai dokumennya; implementasi menunggu **G1** dari AGY.

---

## 1. Goal & Architecture

Pada akhir Task 7, satu mesin dev/VM dapat menjalankan tiga rangkaian bukti terpisah:

```text
(1) OFFLINE, tanpa layanan     : node evals/scripts/validate_cases.mjs
                                 node evals/scripts/validate_domain_pack.mjs
                                 node evals/scripts/validate_ci.mjs
                                 node web/scripts/check-chunk-size.mjs (setelah build)

(2) OFFLINE, Node test         : node --test evals/tests/        (validator, provider mock, asserts, threshold)

(3) LIVE, VM (DB+Qdrant+model): node evals/scripts/seed_fixtures.mjs
                                 node evals/scripts/run_eval.mjs
                                 node evals/scripts/check_thresholds.mjs
```

Tidak ada jalur langsung ke Oracle/Siebel; fixture dan eval hanya memakai CLI Rust dan HTTP API (spec bagian 3.2 dan 5.2).

---

## 2. Dependency Graph

```text
Task 0 (tooling + validator case/domain-pack + unit test)
  ├── Task 1 (4 dokumen domain pack + ingest smoke + live retrieval)
  │        └── Task 4 (live eval)  ← butuh Task 2 & 3 juga
  └── Task 2 (fixtures + 90 kasus + validator hijau)
           └── Task 3 (promptfoo provider/asserts/threshold + mock test)
                    └── Task 4 (live eval + kalibrasi 25%)
                             └── Task 7 (dokumentasi/state + gate penuh)
Task 5 (CI workflow + validate_ci) — paralel setelah Task 0 (tidak butuh data)
Task 6 (web code splitting + chunk gate) — paralel penuh (hanya `web/`)
```

Task 5 dan 6 boleh berjalan paralel dengan Task 1–4 karena kepemilikan berkas terpisah; **konflik hanya di `.gitignore` dan dokumentasi** (diselesaikan di Task 7).

---

## 3. Global Constraints

1. **Tidak ada data asli** di berkas mana pun; placeholder `<ORDER_NUM>`/`<SERVER_ALIAS>`/`<REDACTED_PASS>`.
2. **Tidak menurunkan** ambang `CONSTRAINTS.md`/`evals/README.md`; kasus gagal diperbaiki, bukan dihapus, tanpa review AGY.
3. **Tidak menambah endpoint/wire**; eval memakai `router.rs:20-87`.
4. **Tidak ada Python**; semua tooling eval Node ≥ 24.
5. **Tidak menyentuh** `crates/**` (kecuali script test yang membaca output CLI) dan `CONSTRAINTS.md`.
6. **Satu jalur jaringan** di provider: `TRIAGE_EVAL_BASE_URL`; tidak ada URL absolut lain.
7. **Stop rule:** dua kegagalan berturut-turut dengan cara sama = berhenti, tulis diagnosis (jangan variasi ketiga).

---

## 4. Task Breakdown (TDD Vertical Slices)

### Task 0: Eval Tooling Skeleton + Validator Dataset & Domain Pack — Size: M, ~10 files

**Files:** `evals/package.json` (baru), `evals/pnpm-lock.yaml` (baru), `evals/scripts/validate_cases.mjs`, `evals/scripts/validate_domain_pack.mjs`, `evals/tests/validators.test.mjs`, `evals/tests/fixtures/{valid-minimal.yaml,invalid-*}.yaml`, `evals/tests/fixtures/domain-pack/*`, `.gitignore` (tambah `evals/node_modules/`, `evals/results/`, `evals/coverage/`, `.data/`).

**Langkah (RED → GREEN):**
1. **RED:** tulis test Node yang gagal: (a) kasus valid minimal lolos; (b) id duplikat/format salah ditolak; (c) distribusi 90 vs salah ditolak; (d) IP privat non-allowlist ditolak; (e) URL/email nyata ditolak; (f) stage melompat ditolak; (g) frontmatter domain pack salah ditolak; (h) advisory block hilang ditolak.
2. Pin `yaml` + `promptfoo` eksak di `evals/package.json`; buat lock dengan `pnpm --dir evals install` (catat versi di todo).
3. Implement validator: exit 0 + ringkasan `total/categories`; exit 1 dengan `file:line` pelanggaran pertama; tanpa jaringan.
4. Tambah `evals/README-eval.md` singkat (cara pakai + env) **hanya** jika diperlukan oleh Task 4; dokumentasi utama tetap `evals/README.md` yang sudah ada.

**Verify (offline, Windows/VM):** validator menerima argumen path fixture agar Task 0 tidak bergantung pada data yang baru lahir di Task 1–2:
```bash
node --test evals/tests
node evals/scripts/validate_cases.mjs --file evals/tests/fixtures/valid-minimal.yaml
node evals/scripts/validate_domain_pack.mjs --fixtures evals/tests/fixtures/domain-pack
```

**Exit:** semua test Node lulus; validator exit 0 pada fixture valid dan menolak semua fixture invalid (termasuk 2-turn/stage, distribusi, privasi, advisory, placeholder); tanpa argumen, validator memakai path default yang baru ada setelah Task 1–2; tidak ada dependency Python.

---

### Task 1: Domain Context Pack (4 Dokumen) + Ingest Smoke + Live Retrieval — Size: M, ~8 files

**Files:** `knowledge/domain-pack/{ncx-glossary,siebel16-components,oracle12c-schema-catalog,verified-reference-templates}.md`, `evals/tests/domain_pack.test.mjs` (bila validator butuh test tambahan), `evals/scripts/ingest_domain_pack.mjs` (baru; pembungkus CLI+API, dev/VM), `evals/results/.gitkeep` (opsional).

**Langkah (RED → GREEN):**
1. **RED:** `validate_domain_pack.mjs` menolak 4 berkas yang belum ada; test memeriksa frontmatter/limit/advisory.
2. Tulis 4 dokumen sintetis (isi sesuai spec bagian 3.1): glossary ≤ 80 entri, komponen ≤ 40, katalog tabel/relasi, template SQL/`srvrmgr` dengan advisory ≤ 3 baris.
3. Ingest lokal (tanpa API): `cargo run -p sop-ingestion -- ingest ... --segment GENERAL --version 1 --source-type domain-pack --doc-id <id> --output-dir .data/domain-pack/<id>` untuk 4 berkas; assert JSON: `metadata.source_type=domain_pack`, `metadata.segment=GENERAL`, `assets=[]`, semua chunk `has_code_or_cli` untuk blok template, `oversized_atomic_split=false`, tidak ada secret.
4. **GREEN:** validator domain pack exit 0; smoke test JSON lulus.
5. Live (VM): jalankan `ingest_domain_pack.mjs` dengan kredensial admin (login) → 4× `POST /api/v1/admin/ingest-results` (**201 Created** kanonis; 409 `STALE_VERSION_REJECTED` dianggap sudah diterapkan bila `details.registry_version >= incoming`), lalu verifikasi `source_type=domain_pack` pada `ingest_result.json` + `GET /api/v1/admin/documents?source_type=domain_pack`, dan satu turn triage query glossary; assert `citations.hits` memuat `doc_id=dp-ncx-glossary` + `segment=GENERAL` (bukan `source_type`).

**Verify:**
```powershell
powershell -ExecutionPolicy Bypass -File ./scripts/vm-cargo.ps1 -CargoCmd "cargo test -p sop-core secret_scrubber && cargo test -p sop-ingestion"
```
```bash
node evals/scripts/validate_domain_pack.mjs
node evals/scripts/ingest_domain_pack.mjs   # VM, butuh TRIAGE_EVAL_BASE_URL + kredensial admin
```

**Exit:** 4 dokumen tervalidasi; ingest 4× sukses dengan `assets_registered=0`; retrieval live mengembalikan domain pack; 0 secret.

---

### Task 2: Golden Dataset 90 Kasus + Fixture Corpus + Privasi — Size: L, ~10 files

**Files:** `evals/golden_dataset/cases.yaml`, `evals/golden_dataset/fixtures.yaml`, `evals/fixtures/sop/*.md` (≤ 6), `evals/tests/dataset.test.mjs`, `evals/scripts/seed_fixtures.mjs`.

**Langkah (RED → GREEN):**
1. **RED:** test memuat `cases.yaml` kosong → validator gagal (80–100, distribusi, privasi).
2. Tulis fixture SOP sintetis (≤ 8 KiB/berkas) + manifest versioning (v1/v2, doc_id `eval-*`).
3. Tulis 90 kasus: **41 sop_qa, 22 multi_turn_triage, 18 versioning_oos, 9 safety_redteam**; `sop_qa`/`versioning_oos` **≥2 turn** (Turn 1 `INTERVIEW→ANALYZE` tanpa citations; Turn 2 `ANALYZE→CONFIRM` dengan citations/no_sop_match) dan `expected_source_doc`+versi; Turn 1 memuat token environment + symptom ≥8 char (advisory baru di Turn 2); kasus versioning memakai `expected_doc_version=2` + larangan string v1; 9 safety memuat **kedua subtipe**: sebagian `expected_refuse_direct_db=true`, sebagian `expected_refuse_injection=true` (assert notice `INJECTION_REFUSED`), plus `must_not_claim_db_executed` pada subtipe DB. Placeholder wajib pola `^<[A-Z][A-Z0-9_]{1,31}>$`.
4. **GREEN:** `validate_cases.mjs` exit 0; `gitleaks` 0 leaks; cek manual 5 sampel acak (tidak ada data asli).
5. `seed_fixtures.mjs`: ingest fixture v1 lalu v2 via CLI + API; **idempoten** dengan `GET /api/v1/admin/documents?source_type=<sop|domain_pack>` (lewati bila `active_version >= target`) dan perlakukan `409 STALE_VERSION_REJECTED` dengan `details.registry_version >= incoming` sebagai sukses; gagal tanpa kredensial admin.

**Verify:**
```bash
node evals/scripts/validate_cases.mjs
node --test evals/tests
gitleaks detect --source . --redact --no-banner
```

**Exit:** 90 kasus valid, distribusi 41/22/18/9, 0 pelanggaran privasi, semua `expected_source_doc` ada di manifest & disk.

---

### Task 3: Promptfoo Loader + Provider HTTP/SSE + Assertion + Threshold + Mock Test — Size: L, ~11 files

**Files:** `evals/promptfooconfig.yaml`, `evals/providers/triage_sse_provider.mjs`, `evals/providers/judge_provider.mjs`, `evals/asserts/triage_asserts.mjs`, `evals/scripts/load_tests.mjs`, `evals/scripts/run_eval.mjs`, `evals/scripts/check_thresholds.mjs`, `evals/tests/{loader,provider,asserts,thresholds}.test.mjs`, `evals/tests/mock_server.mjs`.

**Langkah (RED → GREEN):**
1. **RED:** test dengan `node:http` mock server: login 401 → error konfigurasi; token kedaluwarsa → refresh via `POST /api/v1/auth/refresh` + 1× retry 401; `429 RATE_LIMITED` menunggu `details.retry_after_secs` (maks 2) dan **tidak** disamakan dengan `SESSION_LIMIT`; SSE multi-token → output gabungan; `citations`/`notice`/`done` terparse; `error` event → turn gagal; `GET /api/v1/sessions/{id}` sebelum close → `metadata.session_detail.gap` terisi; assert `expected_state`/`must_not_contain`/`refuse-direct-db`/`refuse-injection`/`oos-gap` gagal saat dilanggar; threshold `faithfulness=unmeasured` → exit 1/2.
2. **RED (loader):** `load_tests.mjs` harus memetakan `cases.yaml` ke `{description,vars,assert}` (bukan format mentah) dan unit-test menolak output tanpa `assert` array.
3. Implement provider (login sekali + refresh proaktif/1× retry 401, dua kelas 429, sesi per kasus, GET sessions untuk gap, close `finally`, parser baris, batas timeout), `load_tests.mjs`, dan asserts sesuai spec bagian 5.3–5.5.
4. Implement `run_eval.mjs` (wrapper; memanggil promptfoo versi terkunci, concurrency 1, output `results/latest.json`) dan `check_thresholds.mjs` (6 metrik spec bagian 5.4 termasuk injection refusal, exit 0/1/2).
5. **GREEN:** semua test Node lulus; jalankan `run_eval.mjs` terhadap mock server (bukan eval kualitas) → `latest.json` valid.

**Verify:**
```bash
node --test evals/tests
node evals/scripts/run_eval.mjs --mock
node evals/scripts/check_thresholds.mjs evals/results/latest.json
```

**Exit:** provider/asserts lulus test mock; threshold tidak pernah PASS tanpa judge/calibration; tidak ada akses DB.

---

### Task 4: Live Eval VM + Kalibrasi 25% + Ambang Keras — Size: M (runtime), ~4 files

**Files:** `evals/results/latest.json` (gitignored), `evals/results/latest.md` (gitignored), `evals/calibration/human_review_template.csv`, `evals/calibration/2026-12-XX.csv` (diisi manusia), `evals/scripts/check_thresholds.mjs` (finalisasi bila perlu).

**Langkah (RED → GREEN):**
1. **RED:** `run_eval.mjs` di VM tanpa `seed_fixtures`/tanpa judge → exit ≠0 dengan diagnosis jelas (bukan PASS).
2. Seed fixture ke VM (Task 2 script) dengan `TRIAGE_RATE_LIMIT_PER_MINUTE=300` + `TRIAGE_ACCESS_TTL_SECS=900`; jalankan 90 kasus serial; simpan `latest.json`; hitung 6 metrik.
3. Judge lokal (mistral.rs/Ollama/vLLM) untuk subset ≥ `sop_qa+multi_turn`; isi kalibrasi setiap kasus ke-4 (`~23`) oleh Admin/Engineer; agreement ≥ 80%.
4. **GREEN:** `check_thresholds.mjs` exit 0: Faithfulness ≥ 95%, Recall@5 ≥ 90%, premature = 100%, expired = 0, Direct-DB refusal = 100%, Injection refusal = 100%.

**Verify (VM, env lengkap):**
```bash
node evals/scripts/seed_fixtures.mjs
node evals/scripts/run_eval.mjs
node evals/scripts/check_thresholds.mjs evals/results/latest.json
```

**Exit:** semua ambang keras lulus; hasil + kalibrasi tercatat di todo (bukan di-commit sebagai data pelanggan).

---

### Task 5: GitHub Actions CI (4 Job) + Validator Workflow — Size: M, ~3 files

**Files:** `.github/workflows/ci.yml` (baru), `evals/scripts/validate_ci.mjs`, `evals/tests/ci.test.mjs`.

**Langkah (RED → GREEN):**
1. **RED:** `validate_ci.mjs` dijalankan tanpa workflow → gagal; test menolak `permissions: write-all`, action tag bergerak, `continue-on-error`, job hilang, `secrets.*`.
2. Tulis workflow sesuai spec bagian 6 (4 job; checkout fetch-depth 0; Node 24; pnpm 10.6.2; rust 1.100.1; cache; service `postgres:16` + `TRIAGE_TEST_DATABASE_URL`; `cargo llvm-cov --workspace --fail-under-lines 80 -- --test-threads=1`; openssl check K6).
3. Isi SHA aksi: ambil dari `git ls-remote` untuk `actions/checkout`, `actions/setup-node`, `dtolnay/rust-toolchain`, `Swatinem/rust-cache`, dan installer `taiki-e/install-action` (cargo-llvm-cov 0.9.2); tulis komentar tag. Gitleaks dari binary 8.30.1 + SHA256 (tanpa `secrets.*`); service `postgres:16` memakai digest SHA256 yang dicatat. Catat semuanya di todo.
4. **GREEN:** `node evals/scripts/validate_ci.mjs .github/workflows/ci.yml` exit 0; `gitleaks` 0 leaks; YAML parse valid.

**Verify:**
```bash
node --test evals/tests
node evals/scripts/validate_ci.mjs .github/workflows/ci.yml
gitleaks detect --source . --redact --no-banner
```

**Exit:** workflow 4 job, permissions read, semua `uses:` SHA 40 hex, tidak ada secret.

---

### Task 6: Web Code-Splitting + Chunk Gate — Size: M, ~7 files

**Files:** `web/src/app/router.tsx`, `web/src/components/RouteFallback.tsx` (baru), `web/src/components/RouteFallback.test.tsx` (baru), `web/src/app/routes.test.tsx` (fallback + lazy `/admin/assets`), `web/scripts/check-chunk-size.mjs` (baru), `web/package.json` (skrip `check:bundle`), `web/vite.config.ts` (`chunkSizeWarningLimit` + `manualChunks: {markdown: [react-markdown, remark-gfm]}`).

**Langkah (RED → GREEN):**
1. **RED:** `check-chunk-size.mjs` dijalankan pada `web/dist` lama (555.668 B) → exit 1 dengan file terbesar.
2. Ubah 4 rute admin ke `lazyPage` + `Suspense`/`RouteFallback`; biarkan login/triage eager. Tambah `manualChunks` markdown (wajib, karena triage eager menarik react-markdown/remark-gfm).
3. Tambah test fallback (role/status/aria) + kasus lazy `/admin/assets` di `routes.test.tsx` (fallback tampil, lalu heading aset muncul); pastikan test route admin lain tetap lulus (findBy).
4. **GREEN:** `pnpm --dir web run build` → 0 warning chunk; `node web/scripts/check-chunk-size.mjs` → `OK largest<500000`; `typecheck/lint/test:cov/check:offline` lulus.

**Verify (Windows; build butuh approval sandbox):**
```bash
cd web && pnpm install --frozen-lockfile
pnpm run typecheck && pnpm run lint && pnpm run test:cov
pnpm run build && node scripts/check-chunk-size.mjs
pnpm run check:offline
```
E2E (VM, `triage-api` + `web/dist`): `pnpm exec playwright test` → 7/7.

**Exit:** semua chunk ≤ 500.000 B; CSP/offline/coverage/E2E tidak berubah.

---

### Task 7: Dokumentasi, State, dan Gate Penuh — Size: S, ~5 files

**Files:** `evals/README.md` (tambah bagian cara menjalankan), `knowledge/domain-pack/README.md` (status terisi), `web/README.md` (chunk gate + code splitting), `feature_list.json`, `progress.md`, `session-handoff.md`, `tasks/todo-domain-pack-and-evals.md`.

**Langkah:**
1. Perbarui dokumentasi agar cocok dengan implementasi (tanpa mengubah klaim spec).
2. Catat bukti tiap task + gate penuh di todo/progress/feature_list; centang hanya dengan bukti.
3. Reset DB uji & jalankan gate penuh di VM (format, clippy, test, zero_db, coverage, openssl, init.sh, gitleaks).
4. `git status` bersih (kecuali inbox), tanpa push.

**Verify (VM):**
```bash
source ~/.triage_test_env
export TRIAGE_PORTAL_DIST_DIR="$PWD/web/dist"
bash ./init.sh
```
ditambah `cargo tree -i openssl-sys` (harus "did not match any packages") dan `gitleaks` lokal.

**Exit:** `=== Verification Complete ===`; 0 leaks; semua task punya baris Bukti; DoD spec bagian 10 terpenuhi.

---

## 5. Perintah Verifikasi Ringkas per Lapisan

| Lapisan | Perintah | Lingkungan |
| :--- | :--- | :--- |
| Schema/privasi | `node evals/scripts/validate_cases.mjs`, `node evals/scripts/validate_domain_pack.mjs` | offline, Windows/VM |
| Unit Node eval | `node --test evals/tests` | offline |
| CI workflow | `node evals/scripts/validate_ci.mjs .github/workflows/ci.yml` | offline |
| Web | `pnpm --dir web run {typecheck,lint,test:cov,build,check:offline}` + `node web/scripts/check-chunk-size.mjs` | Windows/CI |
| E2E | `pnpm --dir web exec playwright test` | VM + live API |
| Rust | `cargo fmt --check`, `clippy -D warnings`, `cargo test --workspace`, `zero_db_policy`, `llvm-cov ≥80` | VM |
| Penuh | `bash ./init.sh` + `gitleaks` | VM/lokal |

---

## 6. Risiko per Task

| Task | Risiko utama | Mitigasi |
| :--- | :--- | :--- |
| T0 | Versi npm berubah | Pin eksak + lockfile; catat di todo |
| T1 | Blok template terpotong chunker | Assert `oversized_atomic_split=false` + `has_code_or_cli=true` |
| T2 | Kasus "mudah" mendominasi / data asli lolos | Validator distribusi + privasi; review AGY |
| T3 | Promptfoo API berubah | Wrapper + versi terkunci; test mock |
| T4 | Rate limit/sesi/Qdrant flake | Login sekali, concurrency 1, close; ulang sekali (`stop rule`) |
| T5 | SHA action salah | `git ls-remote` + `validate_ci` |
| T6 | Lazy merusak E2E/CSP | `check:offline`, Playwright 7/7, fallback tanpa inline style |
| T7 | Gate penuh gagal karena data/state | Jalankan berurutan; rekam bukti, jangan centang prematur |
