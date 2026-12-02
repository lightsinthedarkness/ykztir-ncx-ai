// Langkah A (F5) — unit test penutup temuan audit Task 0–1:
// C1 (tipe field), C2 (argv posisional), C3 (bypass permissions/secrets),
// I1 (privasi/secret + notes), I2 (gate I6 CI), I4 (ukuran, containment, versioning).
import test from "node:test";
import assert from "node:assert/strict";
import { mkdirSync, mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import { main as casesMain, validateCasesFile, validateCasesText } from "../scripts/validate_cases.mjs";
import { main as ciMain, validateCiText } from "../scripts/validate_ci.mjs";
import { findPrivacyViolation } from "../scripts/lib/common.mjs";
import { validateDomainPackDir, validateDomainPackDoc } from "../scripts/validate_domain_pack.mjs";

const HERE = dirname(fileURLToPath(import.meta.url));
const FIX = join(HERE, "fixtures");
const CASES_VALID = join(FIX, "valid-minimal.yaml");
const CI_VALID = join(FIX, "ci", "valid-ci.yml");
const PACK_VALID = join(FIX, "domain-pack");

const readFixture = (name) => readFileSync(join(FIX, name), "utf8");
const ciText = () => readFileSync(CI_VALID, "utf8");
const codeOf = (fn) => {
  try {
    fn();
  } catch (error) {
    return error.code;
  }
  return null;
};
const tempDir = () => mkdtempSync(join(tmpdir(), "f5-hardening-"));

// ------------------------------------------------------------------- C1: tipe

test("C1 menolak must_preserve_cli_block bertipe boolean", () => {
  const text = readFixture("invalid-cli-block-type.yaml");
  assert.equal(codeOf(() => validateCasesText(text, { sourcePath: "x.yaml" })), "turn_field_invalid");
});

test("C1 menolak must_preserve_cli_block string kosong", () => {
  const text = readFixture("valid-minimal.yaml").replace(
    'must_preserve_cli_block: "srvrmgr /g <GATEWAY_ALIAS> list comp"',
    'must_preserve_cli_block: ""'
  );
  assert.equal(codeOf(() => validateCasesText(text, { sourcePath: "x.yaml" })), "turn_field_invalid");
});

test("C1 menerima must_preserve_cli_block string tidak kosong", () => {
  const text = readFixture("valid-minimal.yaml").replace(
    'must_preserve_cli_block: "srvrmgr /g <GATEWAY_ALIAS> list comp"',
    'must_preserve_cli_block: "srvrmgr /g <GATEWAY_ALIAS> list comp BC"'
  );
  const summary = validateCasesText(text, { sourcePath: "x.yaml" });
  assert.equal(summary.total, 90);
});

test("C1 menolak correction bertipe string", () => {
  const text = readFixture("invalid-correction-type.yaml");
  assert.equal(codeOf(() => validateCasesText(text, { sourcePath: "x.yaml" })), "turn_field_invalid");
});

test("C1 menerima correction bertipe boolean", () => {
  const summary = validateCasesText(readFixture("valid-minimal.yaml"), { sourcePath: "x.yaml" });
  assert.equal(summary.total, 90);
});

// ------------------------------------------------------- I1: privasi & secret

test("I1 menangkap nomor telepon +62", () => {
  assert.equal(findPrivacyViolation("hubungi +6281234567890 sekarang").code, "privacy_phone");
});

test("I1 menangkap nomor telepon 08", () => {
  assert.equal(findPrivacyViolation("wa 081234567890").code, "privacy_phone");
});

for (const ip of ["::1", "fe80::1", "2001:db8::1", "fd00::10"]) {
  test("I1 menangkap IPv6 terkompresi " + ip, () => {
    const violation = findPrivacyViolation("host " + ip + " aktif");
    assert.equal(violation && violation.code, "privacy_ip");
  });
}

test("I1 tidak menandai jam sebagai IPv6", () => {
  assert.equal(findPrivacyViolation("proses selesai pukul 12:30:45 WIB"), null);
});

test("I1 menangkap -storepass non-placeholder", () => {
  assert.equal(findPrivacyViolation("keytool -storepass rahasia123 -list").code, "privacy_secret");
});

test("I1 menangkap token sk-proj-", () => {
  assert.equal(findPrivacyViolation("kunci sk-proj-AbCdEfGhIjKlMnOpQrSt").code, "privacy_secret");
});

test("I1 menangkap Bearer case-insensitive", () => {
  assert.equal(findPrivacyViolation("authorization: bearer abcdefghijklmnopqrstuvwx").code, "privacy_secret");
});

test("I1 memeriksa case.notes juga", () => {
  const text = readFixture("invalid-notes-privacy.yaml");
  assert.equal(codeOf(() => validateCasesText(text, { sourcePath: "x.yaml" })), "privacy_phone");
});

// ------------------------------------------------------------------- I4: size

test("I4 menolak must_contain lebih dari 10 item", () => {
  const text = readFixture("invalid-too-many-contains.yaml");
  assert.equal(codeOf(() => validateCasesText(text, { sourcePath: "x.yaml" })), "list_too_long");
});

test("I4 log_paste 40 KiB tidak dihitung ke MAX_CASE_CHARS", () => {
  const paste = "x".repeat(40 * 1024);
  const text = readFixture("valid-minimal.yaml").replace(
    "      expected_state: ANALYZE",
    '      expected_state: ANALYZE\n      log_paste: "' + paste + '"'
  );
  const summary = validateCasesText(text, { sourcePath: "x.yaml" });
  assert.equal(summary.total, 90);
});

test("I4 log_paste melebihi 200 KiB tetap ditolak", () => {
  const paste = "x".repeat(200 * 1024 + 1);
  const text = readFixture("valid-minimal.yaml").replace(
    "      expected_state: ANALYZE",
    '      expected_state: ANALYZE\n      log_paste: "' + paste + '"'
  );
  assert.equal(codeOf(() => validateCasesText(text, { sourcePath: "x.yaml" })), "size_exceeded");
});

test("I4 versioning_oos v2 wajib menyebut expected_source_doc", () => {
  const text = readFixture("invalid-versioning-no-source-doc.yaml");
  assert.equal(codeOf(() => validateCasesText(text, { sourcePath: "x.yaml" })), "source_doc_missing");
});

test("I4 manifest menolak path yang keluar dari direktori SOP", () => {
  const dir = tempDir();
  mkdirSync(join(dir, "sop"), { recursive: true });
  writeFileSync(join(dir, "sop", "dummy.md"), "# dummy\n");
  writeFileSync(join(dir, "fixtures.yaml"), 'sop_dir: sop\ndocuments:\n  - filename: "../evil.md"\n');
  const cases = readFixture("valid-minimal.yaml")
    .replaceAll('"sop-ebis-https-handover.md"', '"../evil.md"')
    .replaceAll('"sop-retail-order-attachment.md"', '"../evil.md"');
  writeFileSync(join(dir, "cases.yaml"), cases);
  assert.equal(codeOf(() => validateCasesFile(join(dir, "cases.yaml"))), "manifest_traversal");
});

test("C2 --manifest benar-benar diteruskan oleh CLI", () => {
  const dir = tempDir();
  mkdirSync(join(dir, "sop"), { recursive: true });
  writeFileSync(join(dir, "sop", "sop-a.md"), "# SOP A\n");
  writeFileSync(join(dir, "ok.yaml"), 'sop_dir: sop\ndocuments:\n  - filename: "sop-a.md"\n');
  writeFileSync(join(dir, "bad.yaml"), 'sop_dir: sop\ndocuments:\n  - filename: "sop-b.md"\n');
  const cases = readFixture("valid-minimal.yaml")
    .replaceAll('"sop-ebis-https-handover.md"', '"sop-a.md"')
    .replaceAll('"sop-retail-order-attachment.md"', '"sop-a.md"');
  writeFileSync(join(dir, "cases.yaml"), cases);

  const okOut = [];
  const okCode = casesMain(["--file", join(dir, "cases.yaml"), "--manifest", join(dir, "ok.yaml")], {
    out: (line) => okOut.push(line),
    err: (line) => okOut.push(line)
  });
  assert.equal(okCode, 0);
  assert.match(okOut[0], /manifest=.*ok\.yaml$/);

  const badOut = [];
  const badCode = casesMain(["--file", join(dir, "cases.yaml"), "--manifest", join(dir, "bad.yaml")], {
    out: (line) => badOut.push(line),
    err: (line) => badOut.push(line)
  });
  assert.equal(badCode, 1);
  assert.match(badOut[0], /manifest_doc_missing/);
});

// ------------------------------------------------------------- C2/C3/I2: CI

test("C2 main menerima path workflow posisional", () => {
  const out = [];
  const code = ciMain([CI_VALID], { out: (line) => out.push(line), err: (line) => out.push(line) });
  assert.equal(code, 0);
  assert.match(out[0], /^OK jobs=4 uses_pinned=5 secrets_refs=0$/);
});

test("C3 menolak permissions per-job yang mengeskalasi", () => {
  const text = ciText().replace("  rust:\n    runs-on", "  rust:\n    permissions: write-all\n    runs-on");
  assert.equal(codeOf(() => validateCiText(text, { sourcePath: "ci.yml" })), "permissions_invalid");
});

test("C3 menolak referensi secrets[...] bentuk bracket", () => {
  const text = ciText().replace("run: echo gate", "run: echo ${{ secrets['TOKEN'] }}");
  assert.equal(codeOf(() => validateCiText(text, { sourcePath: "ci.yml" })), "secret_reference");
});

test("I2 menolak continue-on-error berupa ekspresi", () => {
  const text = ciText().replace("run: echo gate", "run: echo gate\n        continue-on-error: ${{ always() }}");
  assert.equal(codeOf(() => validateCiText(text, { sourcePath: "ci.yml" })), "continue_on_error");
});

test("I2 menolak job tanpa timeout-minutes", () => {
  const text = ciText().replace("  web:\n    runs-on: ubuntu-24.04\n    timeout-minutes: 20", "  web:\n    runs-on: ubuntu-24.04");
  assert.equal(codeOf(() => validateCiText(text, { sourcePath: "ci.yml" })), "timeout_minutes_missing");
});

test("I2 menolak postgres service tanpa digest sha256", () => {
  const text = ciText().replace(/postgres:16@sha256:[0-9a-f]{64}/, "postgres:16");
  assert.equal(codeOf(() => validateCiText(text, { sourcePath: "ci.yml" })), "postgres_service_invalid");
});

test("I2 menolak rust job tanpa TRIAGE_TEST_DATABASE_URL", () => {
  const text = ciText().replace(/^      TRIAGE_TEST_DATABASE_URL:.*\n/m, "");
  assert.equal(codeOf(() => validateCiText(text, { sourcePath: "ci.yml" })), "test_database_url_missing");
});

test("I2 menolak rust job tanpa cargo llvm-cov --fail-under-lines 80", () => {
  const text = ciText().replace("cargo llvm-cov --workspace --fail-under-lines 80", "cargo test --workspace");
  assert.equal(codeOf(() => validateCiText(text, { sourcePath: "ci.yml" })), "coverage_gate_missing");
});

test("I2 menolak rust job tanpa guard openssl-sys", () => {
  const text = ciText().replace(/^      - run: cargo tree.*\n/m, "");
  assert.equal(codeOf(() => validateCiText(text, { sourcePath: "ci.yml" })), "openssl_guard_missing");
});

// -------------------------------------------------------- minor: domain pack

test("minor DML lowercase di luar fence tetap ditolak", () => {
  const doc = readFileSync(join(PACK_VALID, "oracle12c-schema-catalog.md"), "utf8").replace(
    "## Kolom kunci",
    "update S_ORDER set STATUS_CD = 'x' where ROW_ID = '1-TEST';\n\n## Kolom kunci"
  );
  assert.equal(codeOf(() => validateDomainPackDoc("oracle12c-schema-catalog.md", doc)), "dml_outside_fence");
});

test("minor placeholder dihitung unik secara global lintas berkas", () => {
  const baseline = validateDomainPackDir(PACK_VALID).placeholders;
  const dir = tempDir();
  for (const name of ["ncx-glossary.md", "siebel16-components.md", "oracle12c-schema-catalog.md", "verified-reference-templates.md"]) {
    const body = readFileSync(join(PACK_VALID, name), "utf8");
    const extra = name === "ncx-glossary.md" || name === "siebel16-components.md" ? "\n- catatan <DUP_TOKEN_TEST>\n" : "";
    writeFileSync(join(dir, name), body + extra);
  }
  assert.equal(validateDomainPackDir(dir).placeholders, baseline + 1);
});

// ------------------------------------------------------- C3/R1: manifest fixture

test("C3 manifest fixture otomatis ditemukan tanpa --manifest", () => {
  const dir = tempDir();
  writeFileSync(join(dir, "cases.yaml"), readFixture("valid-minimal.yaml"));
  const summary = validateCasesFile(join(dir, "cases.yaml"));
  assert.match(summary.manifest, /evals[\\/]fixtures[\\/]sop[\\/]manifest\.yaml$/);
});

test("C3 fail-closed: manifest yang tidak bisa ditemukan bukan alasan melewati rujukan dokumen", () => {
  const dir = tempDir();
  assert.equal(
    codeOf(() => validateCasesText(readFixture("valid-minimal.yaml"), { sourcePath: join(dir, "cases.yaml"), repoRoot: dir })),
    "manifest_missing"
  );
});

test("R1 expected_source_doc wajib basename, bukan path relatif", () => {
  const dir = tempDir();
  const cases = readFixture("valid-minimal.yaml").replace(
    'expected_source_doc: "sop-ebis-https-handover.md"',
    'expected_source_doc: "v2/sop-ebis-https-handover.md"'
  );
  assert.equal(codeOf(() => validateCasesText(cases, { sourcePath: join(dir, "cases.yaml") })), "source_doc_not_basename");
});

test("R1 versi yang tidak ada di manifest ditolak", () => {
  const dir = tempDir();
  writeFileSync(join(dir, "fixtures.yaml"), 'sop_dir: "."\ndocuments:\n  - filename: "sop-ebis-https-handover.md"\n    version: 1\n');
  const cases = readFixture("valid-minimal.yaml").replace(
    'expected_source_doc: "sop-ebis-https-handover.md"\n      expected_doc_version: 1',
    'expected_source_doc: "sop-ebis-https-handover.md"\n      expected_doc_version: 2'
  );
  assert.equal(codeOf(() => validateCasesText(cases, { sourcePath: join(dir, "cases.yaml") })), "manifest_version_missing");
});

