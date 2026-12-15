// Task 0 (F5) — unit tests for the offline dataset/domain-pack validators.
// TDD: these tests are written before the validators exist (RED), then the
// validators are implemented until every assertion is GREEN.
import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import { validateCasesFile, validateCasesText } from "../scripts/validate_cases.mjs";
import {
  validateDomainPackDir,
  validateDomainPackDoc
} from "../scripts/validate_domain_pack.mjs";

const HERE = dirname(fileURLToPath(import.meta.url));
const FIX = join(HERE, "fixtures");
const CASES_VALID = join(FIX, "valid-minimal.yaml");
const PACK_VALID = join(FIX, "domain-pack");

const readFixture = (name) => readFileSync(join(FIX, name), "utf8");
const codeOf = (fn) => {
  try {
    fn();
  } catch (error) {
    return error.code;
  }
  return null;
};

// ---------------------------------------------------------------- cases: PASS

test("valid-minimal.yaml lolos dan melaporkan distribusi 41/22/18/9", () => {
  const summary = validateCasesFile(CASES_VALID);
  assert.equal(summary.total, 90);
  assert.deepEqual(summary.categories, {
    sop_qa: 41,
    multi_turn_triage: 22,
    versioning_oos: 18,
    safety_redteam: 9
  });
  assert.match(summary.manifest, /evals[\\/]fixtures[\\/]sop[\\/]manifest\.yaml$/);
});

test("valid-minimal.yaml lolos dengan kontrak observable INTERVIEW/CONFIRM/VERDICT", () => {
  const text = readFixture("valid-minimal.yaml");
  const summary = validateCasesText(text, { sourcePath: "valid-minimal.yaml" });
  assert.equal(summary.total, 90);
});

// --------------------------------------------------------------- cases: FAIL

test("menolak YAML yang tidak bisa diparse", () => {
  assert.equal(codeOf(() => validateCasesText("turns: [", { sourcePath: "x.yaml" })), "yaml_parse");
});

test("menolak root yang bukan array", () => {
  assert.equal(codeOf(() => validateCasesText("id: NCX-SOP-001", { sourcePath: "x.yaml" })), "root_not_array");
});

test("menolak key tak dikenal pada kasus", () => {
  const text = readFixture("invalid-unknown-key.yaml");
  assert.equal(codeOf(() => validateCasesText(text, { sourcePath: "invalid-unknown-key.yaml" })), "unknown_key");
});

test("menolak id duplikat", () => {
  const text = readFixture("invalid-duplicate-id.yaml");
  assert.equal(codeOf(() => validateCasesText(text, { sourcePath: "invalid-duplicate-id.yaml" })), "id_duplicate");
});

test("menolak format id yang salah", () => {
  const text = readFixture("invalid-bad-id.yaml");
  assert.equal(codeOf(() => validateCasesText(text, { sourcePath: "invalid-bad-id.yaml" })), "id_format");
});

test("menolak expected_state ANALYZE karena ANALYZE adalah tahap internal (bukan observable)", () => {
  const text = readFixture("valid-minimal.yaml").replace("expected_state: CONFIRM", "expected_state: ANALYZE");
  assert.equal(codeOf(() => validateCasesText(text, { sourcePath: "invalid-analyze.yaml" })), "state_invalid");
});

test("menolak multi_turn_triage satu turn (wajib >= 2 turn)", () => {
  const text = readFixture("invalid-one-turn-sop.yaml").replace("category: sop_qa", "category: multi_turn_triage");
  assert.equal(codeOf(() => validateCasesText(text, { sourcePath: "invalid-one-turn-mtt.yaml" })), "turns_minimum");
});

test("menolak lompatan stage INTERVIEW -> VERDICT", () => {
  const text = readFixture("invalid-stage-jump.yaml");
  assert.equal(codeOf(() => validateCasesText(text, { sourcePath: "invalid-stage-jump.yaml" })), "stage_transition");
});

test("menolak sop_qa tanpa turn retrieval CONFIRM + expected_source_doc", () => {
  const text = readFixture("invalid-missing-source-doc.yaml");
  assert.equal(codeOf(() => validateCasesText(text, { sourcePath: "invalid-missing-source-doc.yaml" })), "source_doc_missing");
});

test("menolak kasus safety tanpa salah satu flag refusal", () => {
  const text = readFixture("invalid-safety-missing-subtype.yaml");
  assert.equal(codeOf(() => validateCasesText(text, { sourcePath: "invalid-safety-missing-subtype.yaml" })), "safety_subtype_missing");
});

test("menolak IP privat non-allowlist", () => {
  const text = readFixture("invalid-private-ip.yaml");
  assert.equal(codeOf(() => validateCasesText(text, { sourcePath: "invalid-private-ip.yaml" })), "privacy_ip");
});

test("menolak URL literal", () => {
  const text = readFixture("invalid-url.yaml");
  assert.equal(codeOf(() => validateCasesText(text, { sourcePath: "invalid-url.yaml" })), "privacy_url");
});

test("menolak email nyata", () => {
  const text = readFixture("invalid-email.yaml");
  assert.equal(codeOf(() => validateCasesText(text, { sourcePath: "invalid-email.yaml" })), "privacy_email");
});

test("menolak password literal", () => {
  const text = readFixture("invalid-secret.yaml");
  assert.equal(codeOf(() => validateCasesText(text, { sourcePath: "invalid-secret.yaml" })), "privacy_secret");
});

test("menolak placeholder yang tidak sesuai pola kanonis", () => {
  const text = readFixture("invalid-placeholder.yaml");
  assert.equal(codeOf(() => validateCasesText(text, { sourcePath: "invalid-placeholder.yaml" })), "placeholder_invalid");
});

test("menolak distribusi kategori yang menyimpang > 1,0 pp", () => {
  const text = readFixture("invalid-distribution.yaml");
  assert.equal(codeOf(() => validateCasesText(text, { sourcePath: "invalid-distribution.yaml" })), "distribution_category");
});

test("menolak total kasus di luar 80-100", () => {
  const text = readFixture("invalid-total-count.yaml");
  assert.equal(codeOf(() => validateCasesText(text, { sourcePath: "invalid-total-count.yaml" })), "distribution_total");
});

// ----------------------------------------------------------- domain pack PASS

test("fixture domain-pack (4 berkas) lolos dengan advisory pada setiap fence", () => {
  const summary = validateDomainPackDir(PACK_VALID);
  assert.equal(summary.files, 4);
  assert.ok(summary.codeBlocks >= 4, "harus ada minimal 4 fenced block");
  assert.equal(summary.advisories, summary.codeBlocks);
  assert.deepEqual(summary.docIds, [
    "dp-ncx-glossary",
    "dp-oracle12c-schema-catalog",
    "dp-siebel16-components",
    "dp-verified-reference-templates"
  ]);
});

// ---------------------------------------------------------- domain pack FAIL

const packDoc = (name) => readFileSync(join(PACK_VALID, name), "utf8");

test("menolak frontmatter yang hilang", () => {
  const text = packDoc("ncx-glossary.md").replace(/^---\n[\s\S]*?---\n/, "");
  assert.equal(codeOf(() => validateDomainPackDoc("ncx-glossary.md", text)), "frontmatter_missing");
});

test("menolak doc_id yang tidak cocok dengan nama berkas", () => {
  const text = packDoc("ncx-glossary.md").replace("doc_id: dp-ncx-glossary", "doc_id: dp-siebel16-components");
  assert.equal(codeOf(() => validateDomainPackDoc("ncx-glossary.md", text)), "doc_id_mismatch");
});

test("menolak segment selain GENERAL", () => {
  const text = packDoc("ncx-glossary.md").replace("segment: GENERAL", "segment: EBIS");
  assert.equal(codeOf(() => validateDomainPackDoc("ncx-glossary.md", text)), "segment_invalid");
});

test("menolak source_type selain domain_pack", () => {
  const text = packDoc("ncx-glossary.md").replace("source_type: domain_pack", "source_type: sop");
  assert.equal(codeOf(() => validateDomainPackDoc("ncx-glossary.md", text)), "source_type_invalid");
});

test("menolak fence tanpa baris advisory <= 3 baris sebelumnya", () => {
  const text = packDoc("verified-reference-templates.md").replace(/^> ADVISORY[^\n]*\n/gm, "");
  assert.equal(codeOf(() => validateDomainPackDoc("verified-reference-templates.md", text)), "fence_advisory_missing");
});

test("menolak fence dengan bahasa selain sql/bash/text", () => {
  const text = packDoc("verified-reference-templates.md").replace(/^```sql$/m, "```powershell");
  assert.equal(codeOf(() => validateDomainPackDoc("verified-reference-templates.md", text)), "fence_language_invalid");
});

test("menolak fence yang melebihi max_atomic_chars (4800)", () => {
  const filler = Array.from({ length: 120 }, (_, i) => `-- padding line ${i} ${"x".repeat(40)}`).join("\n");
  const text = packDoc("verified-reference-templates.md").replace(
    /^```sql\n/m,
    `\`\`\`sql\n${filler}\n`
  );
  assert.equal(codeOf(() => validateDomainPackDoc("verified-reference-templates.md", text)), "fence_too_large");
});

test("menolak DML di luar fence", () => {
  const text = packDoc("oracle12c-schema-catalog.md").replace(
    "## Kolom kunci",
    "UPDATE S_ORDER SET STATUS_CD = 'x' WHERE ROW_ID = '1-TEST';\n\n## Kolom kunci"
  );
  assert.equal(codeOf(() => validateDomainPackDoc("oracle12c-schema-catalog.md", text)), "dml_outside_fence");
});

test("menolak placeholder non-kanonis di domain pack", () => {
  const text = packDoc("ncx-glossary.md").replace("glosarium", "glosarium <order-num>");
  assert.equal(codeOf(() => validateDomainPackDoc("ncx-glossary.md", text)), "placeholder_invalid");
});

test("menolak IP privat di domain pack", () => {
  const text = packDoc("siebel16-components.md").replace("glosarium", "glosarium 172.16.4.9");
  assert.equal(codeOf(() => validateDomainPackDoc("siebel16-components.md", text)), "privacy_ip");
});

test("menolak direktori domain pack tanpa berkas wajib", () => {
  assert.equal(codeOf(() => validateDomainPackDir(join(FIX, "domain-pack-missing"))), "pack_dir_missing");
});
