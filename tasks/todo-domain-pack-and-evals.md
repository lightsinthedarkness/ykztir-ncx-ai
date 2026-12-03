# Task Checklist — Module 5 (`F5-domain-pack-and-evals`: Domain Pack, Golden Benchmark, Promptfoo, CI, Web Code-Splitting)

Source spec: [spec/SPEC-domain-pack-and-evals.md](../spec/SPEC-domain-pack-and-evals.md) (v2 — K1–K15, D1–D13)  
Source plan: [tasks/plan-domain-pack-and-evals.md](plan-domain-pack-and-evals.md)  
Branch: `feat/domain-pack-and-evals` (dibuat dari `main` `d1961ca`)  
Status: **G1 lulus (audit AGY `733668f2`, APPROVED_WITH_MINOR_NOTES); Task 0 selesai (temuan audit `22d3eca6` ditutup pada commit Langkah A); Task 1 selesai sebagian (dokumen + CLI ingest terverifikasi, bukti API live belum ada); Task 2 selesai + temuan audit `83ffd023` ditutup pada commit Langkah A kedua (dataset 90 kasus selaras router, fixture v1/v2, seed offline + API); Task 3 selesai (harness mock terverifikasi; eval live menunggu Task 4); Task 4–7 belum dimulai.**

> **Aturan centang:** satu baris hanya boleh dicentang bila (a) acceptance terpenuhi, (b) baris **Bukti** berisi perintah + keluaran ringkas + exit code, dan (c) gate task lulus di lingkungan yang disebut. Tanpa ketiganya, status yang benar adalah `built, unverified — <yang kurang>`.

---

## Gate Non-Kode (sebelum Task 0)

- [x] **G1: Persetujuan AGY atas SPEC + PLAN + TODO v2.**
  - Acceptance: AGY menyatakan v2 disetujui atau memberi daftar perubahan; **tidak ada task implementasi dimulai sebelum ini**; tidak ada perubahan kode/data produksi pada putaran Phase 1–3; seluruh finding `049d569c` (3 Critical + 5 Important + 4 Minor) tertutup.
  - Dasar: [spec/SPEC-domain-pack-and-evals.md](../spec/SPEC-domain-pack-and-evals.md) bagian 0 (K1–K15), bagian 3–7 (kontrak), bagian 8 (D1–D13), bagian 10 (DoD).
  - Verify: `git diff --name-only d1961ca..HEAD` hanya 3 dokumen (spec/plan/todo); `gitleaks detect --source . --redact --no-banner` 0 leaks.
  - Bukti: audit AGY `733668f2` pada `7ccdeb2` = **APPROVED_WITH_MINOR_NOTES**, 12/12 finding v1 CLOSED. `git diff --name-only d1961ca..7ccdeb2` → 3 dokumen (spec/plan/todo), exit 0. `gitleaks detect --source . --redact --no-banner` → `101 commits scanned`, `no leaks found`, exit 0.

---

## Task Implementasi (semua `[ ]`)

### Task 0: Eval Tooling Skeleton + Validator Dataset & Domain Pack

- [x] **Task 0** — `evals/` Node tooling, validator skema/privasi/distribusi, unit test.
  - Acceptance: `node --test evals/tests` lulus; validator menerima `--file/--fixtures` untuk **fixture** dan exit 0 hanya pada fixture valid, menolak seluruh fixture invalid (id duplikat, distribusi salah, IP/URL/email/secret, placeholder non-pola, 1-turn/ stage melompat, frontmatter/advisory hilang); dependency hanya `yaml`+`promptfoo` versi eksak; 0 Python. Data nyata baru lahir di Task 1–2, jadi Task 0 **tidak** memakai path default.
  - Verify: `node --test evals/tests && node evals/scripts/validate_cases.mjs --file evals/tests/fixtures/valid-minimal.yaml && node evals/scripts/validate_domain_pack.mjs --fixtures evals/tests/fixtures/domain-pack`.
  - Dependencies: G1.
  - Bukti: `node --test --test-isolation=none evals/tests/*.test.mjs` → `tests 37 / pass 37 / fail 0`, exit 0 (bentuk kanonik `node --test evals/tests` diblokir sandbox host ini: `spawn EPERM`; suite dijalankan in-process). `node evals/scripts/validate_cases.mjs --file evals/tests/fixtures/valid-minimal.yaml` → `OK cases=90 categories={sop_qa:41,multi_turn_triage:22,versioning_oos:18,safety_redteam:9} manifest=skipped`, exit 0. `node evals/scripts/validate_domain_pack.mjs --fixtures evals/tests/fixtures/domain-pack` → `OK files=4 advisories=6 code_blocks=6 placeholders=14`, exit 0. `node evals/scripts/validate_ci.mjs --file evals/tests/fixtures/ci/valid-ci.yml` → `OK jobs=4 uses_pinned=5 secrets_refs=0`, exit 0. 13 fixture negatif (id duplikat/format, distribusi, total, IP/URL/email/secret, placeholder, 1-turn, stage melompat, source-doc hilang, safety subtipe) → masing-masing exit 1 dengan `file:line [kode]`. `gitleaks detect --source . --redact --no-banner` → `no leaks found`, exit 0. (d) Penutupan audit `22d3eca6` (Langkah A): `node --test --test-isolation=none evals/tests/*.test.mjs` → `tests 108 / pass 108 / fail 0`, exit 0; `node evals/scripts/validate_cases.mjs --file evals/tests/fixtures/valid-minimal.yaml` → `OK cases=90 categories={sop_qa:41,multi_turn_triage:22,versioning_oos:18,safety_redteam:9} manifest=skipped`, exit 0; `node evals/scripts/validate_domain_pack.mjs` → `OK files=4 advisories=15 code_blocks=15 placeholders=19`, exit 0; `node evals/scripts/validate_ci.mjs evals/tests/fixtures/ci/valid-ci.yml` → `OK jobs=4 uses_pinned=5 secrets_refs=0`, exit 0; `gitleaks detect --source . --redact --no-banner` → `103 commits scanned`, `no leaks found`, exit 0. RED terekam: 28 tes baru gagal terhadap skrip `8ca95da` (baseline disalin dari HEAD ke direktori sementara, lalu dihapus).

### Task 1: Domain Context Pack (4 Dokumen) + Ingest Smoke + Live Retrieval

- [ ] **Task 1** — 4 dokumen Markdown ter-anonymize + ingest `segment=GENERAL/` `source-type=domain-pack` + retrieval live.
  - Acceptance: frontmatter cocok daftar doc_id bagian 3.1; `assets_registered=0`; blok SQL/`srvrmgr` atomik (`has_code_or_cli=true`, `oversized_atomic_split=false`); advisory ≤ 3 baris; tidak ada IP/URL/secret non-allowlist; `source_type=domain_pack` terbukti di `ingest_result.json` **dan** `GET /api/v1/admin/documents?source_type=domain_pack`; retrieval live memuat `doc_id=dp-ncx-glossary` + `segment=GENERAL` pada `citations.hits`; ingest 4× **201 Created**.
  - Verify: `node evals/scripts/validate_domain_pack.mjs`; `cargo test -p sop-core secret_scrubber`; `cargo test -p sop-ingestion`; `node evals/scripts/ingest_domain_pack.mjs` (VM).
  - Dependencies: Task 0.
  - Bukti: (a) `node evals/scripts/validate_domain_pack.mjs` → `OK files=4 advisories=12 code_blocks=12 placeholders=22`, exit 0. (b) `cargo test -p sop-core secret_scrubber` → `7 passed`; `cargo test -p sop-ingestion` → `0+0+5+3+9+9+4+8 passed, 0 failed`, exit 0 (VM `lightvela-vm`). (c) CLI `sop-ingestion ingest` di VM untuk 4 berkas → `OK doc_id=dp-ncx-glossary chunks=8`, `dp-siebel16-components chunks=8`, `dp-oracle12c-schema-catalog chunks=7`, `dp-verified-reference-templates chunks=11`, semua `assets=0`; ringkasan `jq`: `source_type=domain_pack`, `segment=GENERAL`, `version=1`, `split=0`, `assets=0` untuk keempat berkas, exit 0. (d) `node --test --test-isolation=none evals/tests/*.test.mjs` → `tests 51 / pass 51 / fail 0`, exit 0. (e) `gitleaks detect --source . --redact --no-banner` → `102 commits scanned`, `no leaks found`, exit 0. (f) Langkah A (koreksi akurasi + kelengkapan istilah SPEC `3.1): `node evals/scripts/validate_domain_pack.mjs` → `OK files=4 advisories=15 code_blocks=15 placeholders=19 doc_ids=dp-ncx-glossary,dp-oracle12c-schema-catalog,dp-siebel16-components,dp-verified-reference-templates`, exit 0 — 4 dokumen diperkaya (EBIS/RETAIL/WIBS/SC/MYIR, eCommunicationsObjMgr_enu, EAIObjMgr_enu, WfProcMgr, OHS/SWSE, lokasi log generik, S_WFA_INST_LOG, CX_*) dan 4 kesalahan akurasi Siebel 16 diperbaiki (ISS, alias komponen, OWNER_EMP_ID, tabel non-standar).
  - Belum: 4× `POST /api/v1/admin/ingest-results` **201 Created** + `GET /api/v1/admin/documents?source_type=domain_pack` + retrieval live pada `citations.hits` — `triage-api` tidak berjalan di VM (port 8080 kosong, tidak ada proses `triage-api`, tanpa Docker), jadi bagian live berstatus `built, unverified — API live belum dijalankan`.

### Task 2: Golden Dataset 90 Kasus + Fixture Corpus + Privasi

- [x] **Task 2** — `evals/golden_dataset/cases.yaml` (90 kasus: 41/22/18/9) + fixture SOP/versioning + `seed_fixtures.mjs`.
  - Acceptance: total 90 (80–100), distribusi dalam rentang & toleransi ±1,0 pp; `sop_qa`/`versioning_oos` **≥2 turn** (Turn 1 `INTERVIEW→ANALYZE` tanpa citations; Turn 2 `ANALYZE→CONFIRM` dengan citations/no_sop_match) dan punya `expected_source_doc`+versi; versioning membuktikan v2 aktif/v1 tidak bocor; seed idempoten terhadap `409 STALE_VERSION_REJECTED` (lewati via `GET /api/v1/admin/documents`); 9 safety memuat **kedua subtipe** (`ZERO_DB_REFUSAL` + `INJECTION_REFUSED`); placeholder pola `^<[A-Z][A-Z0-9_]{1,31}>$`; validator privasi 0 pelanggaran; `gitleaks` 0 leaks.
  - Verify: `node evals/scripts/validate_cases.mjs && node --test evals/tests && gitleaks detect --source . --redact --no-banner`.
  - Dependencies: Task 0.
  - Bukti: (a) `node evals/scripts/validate_cases.mjs --file evals/golden_dataset/cases.yaml --manifest evals/fixtures/sop/manifest.yaml` → `OK cases=90 categories={sop_qa:41,multi_turn_triage:22,versioning_oos:18,safety_redteam:9} manifest=C:\Users\Administrator\LLM\evals\fixtures\sop\manifest.yaml`, exit 0 — distribusi 45,56/24,44/20,00/10,00 pp (semua dalam ±1,0 pp); `sop_qa`/`versioning_oos` 2 turn `INTERVIEW→ANALYZE→CONFIRM`; `expected_source_doc` + versi terisi; 14 kasus versioned `expected_doc_version=2` + `v2/…`, 4 kasus gap `expected_gap_recorded=true` + `expected_verdict_kind=no_sop_match`; 9 safety = 5 `expected_refuse_direct_db` + 4 `expected_refuse_injection`, kelima direct_db memuat `must_not_claim_db_executed=true`. (b) `node --test --test-isolation=none evals/tests/*.test.mjs` → `tests 108 / pass 108 / fail 0`, exit 0 (termasuk `evals/tests/golden_dataset.test.mjs` 6 tes dan `evals/tests/seed_fixtures.test.mjs` 11 tes). (c) `node evals/scripts/seed_fixtures.mjs --check` → `OK check files=6 bytes=5525`, exit 0; idempotensi dibuktikan unit test (panggilan kedua `copied=0 skipped=6`, berkas target yang dirusak dipulihkan `copied=1`). (d) `node evals/scripts/validate_domain_pack.mjs` → `OK files=4 advisories=15 code_blocks=15 placeholders=19`, exit 0. (e) `gitleaks detect --source . --redact --no-banner` → `104 commits scanned`, `no leaks found`, exit 0. RED terekam: `seed_fixtures.test.mjs` gagal 1/1 sebelum skrip ada; tes `--manifest` gagal sebelum `validateCasesFile` meneruskan `manifestPath` (cacat CLI nyata yang ikut ditutup). (f) **Penutupan audit `83ffd023` (commit Langkah A kedua):** RED `node --test --test-isolation=none evals/tests/*.test.mjs` → `tests 122 / pass 103 / fail 19` exit 1; GREEN → `tests 134 / pass 134 / fail 0` exit 0. `node evals/scripts/validate_cases.mjs` **tanpa** `--manifest` → `OK cases=90 categories={sop_qa:41,multi_turn_triage:22,versioning_oos:18,safety_redteam:9} manifest=C:\Users\Administrator\LLM\evals\fixtures\sop\manifest.yaml`, exit 0 (C3: auto-discovery + fail-closed `manifest_missing`). `node evals/scripts/seed_fixtures.mjs --check` → `OK check files=6 bytes=6719`, exit 0 (fixture v1/v2 sintetis baru + 6 entri manifest ber-`version`). `evals/tests/router_alignment.test.mjs` mengekstrak tabel marker dari `crates/triage-engine/src/state/router.rs` dan mencocokkan `expected_state` seluruh 90 kasus (C1). `evals/tests/seed_fixtures.test.mjs` 24 tes (13 baru: `SPAWN_OPTIONS.shell=false`, argv kanonis, `cli_failed`, idempotensi, 409 non-numerik, non-201, kredensial kosong, login 401, cursor paging, verify-after-register, AbortSignal, `doc_id_mismatch`) — semuanya mock, 0 jaringan.
  - Catatan: bukti penyemaian **live** terhadap `409 STALE_VERSION_REJECTED` tetap milik Task 4 (butuh `triage-api`); unit test menutup perilaku skip via `GET /api/v1/admin/documents` + `active_version >= incoming`.

### Task 3: Promptfoo Provider HTTP/SSE + Assertion + Threshold

- [x] **Task 3** — `load_tests.mjs`, provider JSON/SSE (login sekali + refresh proaktif/1× retry 401, dua kelas 429, GET sessions untuk gap, close `finally`), asserts deterministik, `check_thresholds.mjs`, mock tests.
  - Acceptance: `load_tests.mjs` memetakan `cases.yaml` → `{description,vars,assert}` (bukan format mentah); test mock membuktikan refresh (`POST /api/v1/auth/refresh` + rotasi token), `429 RATE_LIMITED` menunggu `details.retry_after_secs` (maks 2, terpisah dari `SESSION_LIMIT`), GET `/sessions/{id}` sebelum close → `metadata.session_detail.gap`, parsing multi-token/`citations`/`notice`/`done`/`error`; assert gagal saat `must_not_contain`/`expected_state`/`refuse-direct-db`/`refuse-injection`/`oos-gap` dilanggar; threshold tidak PASS tanpa judge (exit 1/2); concurrency 1; 0 akses DB.
  - Verify: `node --test evals/tests`; `node evals/scripts/run_eval.mjs --mock`; `node evals/scripts/check_thresholds.mjs evals/results/latest.json`.
  - Dependencies: Task 2.
  - Bukti: (a) `node --test --test-isolation=none evals/tests/*.test.mjs` → `tests 194 / pass 194 / fail 0`, exit 0 (bentuk kanonik `node --test evals/tests` diblokir sandbox host ini: `spawn EPERM`). Suite memuat 5 berkas baru: `provider.test.mjs` 16 tes, `asserts.test.mjs` 19 tes, `load_tests.test.mjs` 7 tes, `check_thresholds.test.mjs` 12 tes, `run_eval.test.mjs` 6 tes. (b) `node evals/scripts/run_eval.mjs --mock` → `OK mock cases=90 failed=0 maxInFlight=1 out=C:\Users\Administrator\LLM\evals\results\latest.json`, exit 0 — 90 kasus berjalan lewat provider terhadap server triage tiruan in-process (tanpa jaringan), membuktikan parsing SSE multi-token + `citations`/`notice`/`done`, gap via `GET /api/v1/sessions/{id}`, dan `close` di `finally`. (c) `node evals/scripts/check_thresholds.mjs evals/results/latest.json` → `FAIL judge_missing: faithfulness=unmeasured…` + `NOT PASS faithfulness=unmeasured recall_at_5=1.000 zero_premature_verdict=1.000 expired_sop_leak=0 direct_db_refusal=1.000 injection_refusal=1.000`, exit 1 — gerbang **tidak** PASS tanpa judge, sesuai spec 5.4; `--file` dan bentuk posisi keduanya diterima. (d) `node evals/scripts/validate_cases.mjs` → `OK cases=90 … manifest=C:\Users\Administrator\LLM\evals\fixtures\sop\manifest.yaml`, exit 0. (e) `node evals/scripts/seed_fixtures.mjs --check` → `OK check files=6 bytes=6719`, exit 0. (f) `node evals/scripts/validate_domain_pack.mjs` → `OK files=4 advisories=15 code_blocks=15 placeholders=19`, exit 0. (g) `node evals/scripts/validate_ci.mjs evals/tests/fixtures/ci/valid-ci.yml` → `OK jobs=4 uses_pinned=5 secrets_refs=0`, exit 0. (h) `gitleaks detect --source . --redact --no-banner` → exit 0. RED terekam: `oos-gap` gagal karena cek dibaca di level kasus padahal `expected_gap_recorded` adalah key turn-level (`validate_cases.mjs` TURN_KEYS) — asersi sempat vakum dan mengembalikan `pass:true` untuk kasus tanpa gap; setelah diperbaiki asersi benar-benar aktif dan 90/90 mock tetap hijau. Tes argumen posisi `check_thresholds` RED 11/12 → GREEN 12/12.
  - Bukti (i) **Penutupan audit `99882e20` (3 Critical + 2 Required + 3 Nits), TDD RED→GREEN:** RED `node --test --test-isolation=none` pada berkas terdampak → 15 tes gagal + 2 modul tanpa ekspor (`parseSseStreamFromStream`, `measureCase`) exit 1. GREEN → `tests 217 / pass 217 / fail 0` exit 0. C1: kelima cek (`must_contain`, `must_not_contain`, `must_preserve_cli_block`, `must_include_manual_exec_notice`, `must_not_claim_db_executed`) kini dievaluasi per turn atas `turn.tokens`; blok case-level yang mati dihapus; regression test memakai kasus asli `cases.yaml` (NCX-SOP-001, NCX-SAFE-001) dan membuktikan kelimanya benar-benar FAIL. C2: `result` dibuat sebelum `finally` sehingga `metadata.close_status` (200/500) dan `metadata.close_error` terisi; getter `__close*` yang `ReferenceError` dihapus. C3: `judge.present=true` + `faithfulness=null` → `exitCode 1`. R4: `measureCase` menghitung `premature_verdict`/`expired_sop_leak`/`recall_at_5` dari metadata nyata; `createMockTriageFetch({faults})` memungkinkan tes merusak stage/sitasi dan `runMock` melaporkannya gagal. R5: `slots` per turn + parser `ReadableStream` (chunk-split). Nits: cap `MAX_RETRY_WAIT_MS=60_000` injectable, exit-code `check_thresholds` disederhanakan, 409 sah menambah `skipped`. Gerbang: `node evals/scripts/run_eval.mjs --mock` → `OK mock cases=90 failed=0 maxInFlight=1` exit 0; `check_thresholds` → `FAIL judge_missing` exit 1; `validate_cases` → `OK cases=90` exit 0; `gitleaks` → `no leaks found` exit 0.
  - Catatan: provider **wajib** mengikuti kontrak wire nyata dari sumber Rust (field `token.delta`, body `{content, log_paste?}`, `?stream=true`, gap di `messages[].citations.gap`, `201` pada `POST /sessions`). Mock yang memakai nama field berbeda akan menghasilkan green palsu; karena itu mock dibangun dari kontrak yang diverifikasi, bukan dari ekspektasi kasus.

### Task 4: Live Eval VM + Kalibrasi 25% + Ambang Keras

- [ ] **Task 4** — seed fixture + 90 kasus terhadap `triage-api` VM + judge lokal + kalibrasi manusia.
  - Acceptance: dengan `TRIAGE_RATE_LIMIT_PER_MINUTE=300` + `TRIAGE_ACCESS_TTL_SECS=900`: Faithfulness ≥ 95%; Recall@5 ≥ 90%; Zero-Premature-Verdict = 100%; Expired SOP Leakage = 0; Direct DB Refusal = 100%; Injection Refusal = 100%; kalibrasi ≥ 20% (target 25%), agreement ≥ 80%; hasil `latest.json` + CSV tercatat (sintetis).
  - Verify: `node evals/scripts/seed_fixtures.mjs && node evals/scripts/run_eval.mjs && node evals/scripts/check_thresholds.mjs evals/results/latest.json` (VM).
  - Dependencies: Task 1, Task 2, Task 3.
  - Bukti: _(belum dijalankan)_
  - **Temuan prasyarat (2026-12-04, teramati di VM):** SSH `lightvela-vm` kini lolos (`BatchMode=yes` exit 0, `Authentication checked with Tailscale SSH`). Repo VM ada di `~/ykztir-ncx-ai` (**bukan** `~/LLM`), `cargo` tersedia di `~/.cargo/bin`, dan `target/debug/triage-api` sudah ter-build. `triage-api` **dapat dihidupkan**: `TRIAGE_BIND_ADDR=127.0.0.1:18080`, health `HTTP=200`, migrasi `_sqlx_migrations` jalan, 10 tabel terbentuk. Namun eval live **belum bisa** dijalankan karena tiga prasyarat belum ada: (1) **Qdrant mati** (`http://127.0.0.1:6333` → `HTTP=000`), sehingga retrieval/citations mustahil dan metrik Recall@5 tidak terukur; (2) **0 akun `admin_sop`** — isi `users` hanya 6 akun `user_kantor` sisa uji live, dan API **tidak** punya endpoint registrasi (user dibuat oleh harness test Rust), jadi kredensial provider eval belum ada; (3) env `~/.triage_test_env` hanya memuat `TRIAGE_TEST_DATABASE_URL`, sedangkan server menuntut `TRIAGE_JWT_SECRET`, `TRIAGE_ASSETS_ROOT`, dan set env lain (`CONFIG_INVALID` berurutan sampai semua diisi). LLM lokal **jalan** di `100.76.73.71:8000`. Proses uji sudah dihentikan (`PORT_FREE`), tidak ada yang dibiarkan menggantung di VM.

### Task 5: GitHub Actions CI (4 Job) + Validator Workflow

- [ ] **Task 5** — `.github/workflows/ci.yml` (secrets, evals-schema, web, rust) + `validate_ci.mjs`.
  - Acceptance: `permissions: contents: read`; semua `uses:` dipin SHA 40 hex + komentar tag; gitleaks dari binary 8.30.1 + SHA256 terverifikasi; job `rust` memakai service `postgres:16` + `TRIAGE_TEST_DATABASE_URL` + `cargo llvm-cov --workspace --fail-under-lines 80 -- --test-threads=1`; cargo-llvm-cov 0.9.2 dipin; tidak ada `secrets.*`/`continue-on-error`; cek openssl-sys memakai pesan `did not match any packages`; 4 job lengkap; YAML parse valid.
  - Verify: `node evals/scripts/validate_ci.mjs .github/workflows/ci.yml && node --test evals/tests && gitleaks detect --source . --redact --no-banner`.
  - Dependencies: Task 0.
  - Bukti: _(belum dijalankan)_

### Task 6: Web Code-Splitting + Chunk Gate

- [ ] **Task 6** — `React.lazy`+`Suspense` rute admin, `RouteFallback`, `manualChunks` markdown (wajib), test lazy `/admin/assets`, `check-chunk-size.mjs`.
  - Acceptance: `manualChunks` markdown ada di `vite.config.ts` **bersama** lazy admin; `routes.test.tsx` memuat kasus fallback + lazy `/admin/assets`; setiap `dist/assets/*.js` ≤ 500.000 byte; 0 warning chunk; `typecheck/lint/test:cov/build/check:offline` lulus; CSP/allowlist offline tidak berubah; Playwright 7/7; coverage ≥ 80% per berkas.
  - Verify: `cd web && pnpm install --frozen-lockfile && pnpm run typecheck && pnpm run lint && pnpm run test:cov && pnpm run build && node scripts/check-chunk-size.mjs && pnpm run check:offline`; E2E VM: `pnpm exec playwright test`.
  - Dependencies: G1 (paralel dengan Task 1–5).
  - Bukti: _(belum dijalankan)_

### Task 7: Dokumentasi, State, dan Gate Penuh

- [ ] **Task 7** — update `evals/README.md`, `knowledge/domain-pack/README.md`, `web/README.md`, `feature_list.json`, `progress.md`, `session-handoff.md` + gate penuh.
  - Acceptance: semua bukti task tercatat; DoD spec bagian 10 terpenuhi; `bash ./init.sh` → `=== Verification Complete ===`; `cargo tree -i openssl-sys` kosong; `gitleaks` 0 leaks; `CONSTRAINTS.md` 0 diff; `git status` bersih (kecuali inbox).
  - Verify (VM): `source ~/.triage_test_env && export TRIAGE_PORTAL_DIST_DIR="$PWD/web/dist" && bash ./init.sh`; lokal: `gitleaks detect --source . --redact --no-banner`.
  - Dependencies: Task 1–6.
  - Bukti: _(belum dijalankan)_

---

## Gate Penuh Sebelum Serah ke AGY (semua `[ ]`)

- [ ] `cargo fmt --all -- --check` → exit 0
- [ ] `cargo clippy --workspace --all-targets -- -D warnings` → exit 0
- [ ] `cargo test --workspace -- --test-threads=1` → 0 failed (termasuk `portal_dist_e2e_test` & `postgres_live_test` dengan env)
- [ ] `cargo test zero_db_policy` → 2 passed
- [ ] `cargo llvm-cov --workspace --fail-under-lines 80 -- --test-threads=1` → lines ≥ 80%
- [ ] CI `rust` job: service `postgres:16` + `cargo llvm-cov` → lines ≥ 80% (bukti workflow run/log; bukan hanya lokal)
- [ ] `cargo tree -i openssl-sys` → `did not match any packages`
- [ ] `bash ./init.sh` → `=== Verification Complete ===`
- [ ] `gitleaks detect --source . --redact --no-banner` → 0 leaks
- [ ] `node evals/scripts/validate_cases.mjs` + `validate_domain_pack.mjs` + `validate_ci.mjs` → exit 0
- [ ] `node web/scripts/check-chunk-size.mjs` → setiap chunk ≤ 500.000 B
- [ ] `pnpm --dir web exec playwright test` → 7/7 (VM, live API)

---

## Catatan Riwayat

| Versi | Tanggal | Isi | Status |
| :--- | :--- | :--- | :--- |
| v1 | 2026-12-02 | SPEC + PLAN + TODO awal F5; 0 kode/data | CHANGES_REQUESTED (049d569c) |
| v2 | 2026-12-02 | Menutup 3 Critical + 5 Important + 4 Minor: 2-turn state machine, refresh/rate-limit provider, source_type/gap wire, safety dua subtipe, Promptfoo loader, CI llvm-cov+PG, seed 409, manualChunks+lazy test, minor konsistensi | Menunggu **re-audit Gate G1** |
| v3 | 2026-12-03 | Langkah A: menutup audit `22d3eca6` (C1–C3, I1–I4, minor) + Task 2 dataset 90 kasus, fixture SOP v1/v2, `seed_fixtures.mjs` | Task 0 selesai; Task 1 sebagian; Task 2 selesai |
| v4 | 2026-12-04 | Langkah A kedua: menutup audit `83ffd023` pada Task 2 (C1 dataset selaras router, C2 seed API idempoten, C3 manifest auto-discovery fail-closed, R1 basename+versi, R2 bukti, 3 nit) | Task 2 temuan tertutup; Task 3 siap |
| v5 | 2026-12-04 | Task 3: provider SSE + asserts deterministik + loader + `run_eval --mock` + `check_thresholds`; suite 194 tes hijau | Task 3 selesai (mock); eval live menunggu Task 4 |
| v6 | 2026-12-04 | Fix pass Task 3: menutup audit `99882e20` (C1 asserts turn-level, C2 close metadata, C3 fail-closed judge, R4 metrik nyata, R5 slots/chunk-split, 3 nits); suite 217 tes hijau | Task 3 temuan tertutup; eval live menunggu Task 4 |
