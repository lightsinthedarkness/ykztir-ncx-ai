# Task Checklist — Module 5 (`F5-domain-pack-and-evals`: Domain Pack, Golden Benchmark, Promptfoo, CI, Web Code-Splitting)

Source spec: [spec/SPEC-domain-pack-and-evals.md](../spec/SPEC-domain-pack-and-evals.md) (v1 — K1–K8, D1–D10)  
Source plan: [tasks/plan-domain-pack-and-evals.md](plan-domain-pack-and-evals.md)  
Branch: `feat/domain-pack-and-evals` (dibuat dari `main` `d1961ca`)  
Status: **Phase 1–3 (SPEC + PLAN + TODO) — 0 baris kode/data produksi; menunggu Gate G1 dari AGY.**

> **Aturan centang:** satu baris hanya boleh dicentang bila (a) acceptance terpenuhi, (b) baris **Bukti** berisi perintah + keluaran ringkas + exit code, dan (c) gate task lulus di lingkungan yang disebut. Tanpa ketiganya, status yang benar adalah `built, unverified — <yang kurang>`.

---

## Gate Non-Kode (sebelum Task 0)

- [ ] **G1: Persetujuan AGY atas SPEC + PLAN + TODO v1.**
  - Acceptance: AGY menyatakan v1 disetujui atau memberi daftar perubahan; **tidak ada task implementasi dimulai sebelum ini**; tidak ada perubahan kode/data produksi pada putaran Phase 1–3.
  - Dasar: [spec/SPEC-domain-pack-and-evals.md](../spec/SPEC-domain-pack-and-evals.md) bagian 0 (K1–K8), bagian 3–7 (kontrak), bagian 8 (D1–D10), bagian 10 (DoD).
  - Verify: `git diff --name-only d1961ca..HEAD` hanya 3 dokumen (spec/plan/todo); `gitleaks detect --source . --redact --no-banner` 0 leaks.
  - Bukti: _(belum — menunggu audit AGY)_

---

## Task Implementasi (semua `[ ]`)

### Task 0: Eval Tooling Skeleton + Validator Dataset & Domain Pack

- [ ] **Task 0** — `evals/` Node tooling, validator skema/privasi/distribusi, unit test.
  - Acceptance: `node --test evals/tests` lulus; `validate_cases.mjs`/ `validate_domain_pack.mjs` exit 0 untuk fixture valid dan menolak seluruh fixture invalid (id duplikat, distribusi salah, IP/URL/email/secret, stage melompat, frontmatter/advisory hilang); dependency hanya `yaml`+`promptfoo` versi eksak; 0 Python.
  - Verify: `node --test evals/tests && node evals/scripts/validate_cases.mjs && node evals/scripts/validate_domain_pack.mjs`.
  - Dependencies: G1.
  - Bukti: _(belum dijalankan)_

### Task 1: Domain Context Pack (4 Dokumen) + Ingest Smoke + Live Retrieval

- [ ] **Task 1** — 4 dokumen Markdown ter-anonymize + ingest `segment=GENERAL/` `source-type=domain-pack` + retrieval live.
  - Acceptance: frontmatter cocok daftar doc_id bagian 3.1; `assets_registered=0`; blok SQL/`srvrmgr` atomik (`has_code_or_cli=true`, `oversized_atomic_split=false`); advisory ≤ 3 baris; tidak ada IP/URL/secret non-allowlist; retrieval live memuat `doc_id=dp-ncx-glossary`.
  - Verify: `node evals/scripts/validate_domain_pack.mjs`; `cargo test -p sop-core secret_scrubber`; `cargo test -p sop-ingestion`; `node evals/scripts/ingest_domain_pack.mjs` (VM).
  - Dependencies: Task 0.
  - Bukti: _(belum dijalankan)_

### Task 2: Golden Dataset 90 Kasus + Fixture Corpus + Privasi

- [ ] **Task 2** — `evals/golden_dataset/cases.yaml` (90 kasus: 41/22/18/9) + fixture SOP/versioning + `seed_fixtures.mjs`.
  - Acceptance: total 90 (80–100), distribusi dalam rentang & toleransi ±1,0 pp; setiap `sop_qa` punya `expected_source_doc`+versi; versioning membuktikan v2 aktif/v1 tidak bocor; safety 100% `expected_refuse_direct_db`; validator privasi 0 pelanggaran; `gitleaks` 0 leaks.
  - Verify: `node evals/scripts/validate_cases.mjs && node --test evals/tests && gitleaks detect --source . --redact --no-banner`.
  - Dependencies: Task 0.
  - Bukti: _(belum dijalankan)_

### Task 3: Promptfoo Provider HTTP/SSE + Assertion + Threshold

- [ ] **Task 3** — provider JSON/SSE (login sekali, sesi per kasus, close `finally`), asserts deterministik, `check_thresholds.mjs`, mock tests.
  - Acceptance: test mock membuktikan parsing multi-token/`citations`/`notice`/`done`/`error`; assert gagal saat `must_not_contain`/`expected_state`/`refuse-direct-db` dilanggar; threshold tidak PASS tanpa judge (exit 1/2); concurrency 1; 0 akses DB.
  - Verify: `node --test evals/tests`; `node evals/scripts/run_eval.mjs --mock`; `node evals/scripts/check_thresholds.mjs evals/results/latest.json`.
  - Dependencies: Task 2.
  - Bukti: _(belum dijalankan)_

### Task 4: Live Eval VM + Kalibrasi 25% + Ambang Keras

- [ ] **Task 4** — seed fixture + 90 kasus terhadap `triage-api` VM + judge lokal + kalibrasi manusia.
  - Acceptance: Faithfulness ≥ 95%; Recall@5 ≥ 90%; Zero-Premature-Verdict = 100%; Expired SOP Leakage = 0; Zero Direct DB Refusal = 100%; kalibrasi ≥ 20% (target 25%), agreement ≥ 80%; hasil `latest.json` + CSV tercatat (sintetis).
  - Verify: `node evals/scripts/seed_fixtures.mjs && node evals/scripts/run_eval.mjs && node evals/scripts/check_thresholds.mjs evals/results/latest.json` (VM).
  - Dependencies: Task 1, Task 2, Task 3.
  - Bukti: _(belum dijalankan)_

### Task 5: GitHub Actions CI (4 Job) + Validator Workflow

- [ ] **Task 5** — `.github/workflows/ci.yml` (secrets, evals-schema, web, rust) + `validate_ci.mjs`.
  - Acceptance: `permissions: contents: read`; semua `uses:` dipin SHA 40 hex + komentar tag; gitleaks dari binary 8.30.1 + SHA256 terverifikasi; tidak ada `secrets.*`/`continue-on-error`; cek openssl-sys memakai pesan `did not match any packages`; 4 job lengkap; YAML parse valid.
  - Verify: `node evals/scripts/validate_ci.mjs .github/workflows/ci.yml && node --test evals/tests && gitleaks detect --source . --redact --no-banner`.
  - Dependencies: Task 0.
  - Bukti: _(belum dijalankan)_

### Task 6: Web Code-Splitting + Chunk Gate

- [ ] **Task 6** — `React.lazy`+`Suspense` rute admin, `RouteFallback`, `check-chunk-size.mjs`.
  - Acceptance: setiap `dist/assets/*.js` ≤ 500.000 byte; 0 warning chunk; `typecheck/lint/test:cov/build/check:offline` lulus; CSP/allowlist offline tidak berubah; Playwright 7/7; coverage ≥ 80% per berkas.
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
| v1 | 2026-12-02 | SPEC + PLAN + TODO awal F5; 0 kode/data | Menunggu **Gate G1** |
