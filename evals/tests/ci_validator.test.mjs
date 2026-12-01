// Task 0 (F5) — unit tests for the offline CI workflow validator.
import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import { validateCiFile, validateCiText } from "../scripts/validate_ci.mjs";

const HERE = dirname(fileURLToPath(import.meta.url));
const VALID = join(HERE, "fixtures", "ci", "valid-ci.yml");
const validText = () => readFileSync(VALID, "utf8");

const codeOf = (fn) => {
  try {
    fn();
  } catch (error) {
    return error.code;
  }
  return null;
};

test("workflow valid lolos dengan 4 job wajib dan semua uses dipin SHA", () => {
  const summary = validateCiFile(VALID);
  assert.deepEqual(summary.jobs.sort(), ["evals-schema", "rust", "secrets", "web"]);
  assert.ok(summary.usesPinned >= 4, "harus ada minimal 4 uses yang dipin");
  assert.equal(summary.secretRefs, 0);
});

test("menolak permissions yang lebih luas dari contents: read", () => {
  const text = validText().replace("permissions:\n  contents: read", "permissions: write-all");
  assert.equal(codeOf(() => validateCiText(text, { sourcePath: "ci.yml" })), "permissions_invalid");
});

test("menolak uses yang memakai tag bergerak", () => {
  const text = validText().replace(
    /actions\/checkout@[0-9a-f]{40}/,
    "actions/checkout@v4"
  );
  assert.equal(codeOf(() => validateCiText(text, { sourcePath: "ci.yml" })), "uses_unpinned");
});

test("menolak referensi secrets.*", () => {
  const text = validText().replace(
    "run: echo gate",
    "run: echo \${{ secrets.GITHUB_TOKEN }}"
  );
  assert.equal(codeOf(() => validateCiText(text, { sourcePath: "ci.yml" })), "secret_reference");
});

test("menolak job wajib yang hilang", () => {
  const text = validText().replace(/\n  evals-schema:\n[\s\S]*?(?=\n  web:)/, "\n");
  assert.equal(codeOf(() => validateCiText(text, { sourcePath: "ci.yml" })), "job_missing");
});

test("menolak continue-on-error", () => {
  const text = validText().replace("run: echo gate", "run: echo gate\n        continue-on-error: true");
  assert.equal(codeOf(() => validateCiText(text, { sourcePath: "ci.yml" })), "continue_on_error");
});
