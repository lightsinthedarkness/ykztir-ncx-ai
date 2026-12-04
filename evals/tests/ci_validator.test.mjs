// Task 0 (F5) — unit tests for the offline CI workflow validator.
import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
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

// --- Task 5: workflow NYATA (.github/workflows/ci.yml) harus lolos validator yang sama ---
const REPO_ROOT = resolve(HERE, "..", "..");
const WORKFLOW = join(REPO_ROOT, ".github", "workflows", "ci.yml");

test("workflow nyata .github/workflows/ci.yml lolos validator (4 job, uses dipin)", () => {
  const summary = validateCiFile(WORKFLOW);
  assert.deepEqual(summary.jobs.sort(), ["evals-schema", "rust", "secrets", "web"]);
  assert.equal(summary.secretRefs, 0);
  assert.ok(summary.usesPinned >= 5, "minimal 5 uses dipin SHA 40 hex");
});

test("workflow nyata memuat pin versi wajib dan gate keras (Task 5)", () => {
  const text = readFileSync(WORKFLOW, "utf8");
  assert.match(text, /name:\s*ci/);
  assert.match(text, /version=8\.30\.1/);
  assert.match(text, /linux_x64\.tar\.gz/);
  assert.match(text, /551f6fc83ea457d62a0d98237cbad105af8d557003051f41f3e7ca7b3f2470eb/);
  assert.match(text, /sha256sum --check/);
  assert.match(text, /toolchain:\s*1\.100\.1/);
  assert.match(text, /cargo-llvm-cov@0\.9\.2/);
  assert.match(text, /node-version:\s*"24"/);
  assert.match(text, /pnpm@10\.6\.2/);
  assert.match(text, /postgres:16@sha256:[0-9a-f]{64}/);
  assert.match(text, /TRIAGE_TEST_DATABASE_URL:/);
  assert.match(text, /cargo llvm-cov --workspace --fail-under-lines 80 -- --test-threads=1/);
  assert.match(text, /did not match any packages/);
  assert.match(text, /check-chunk-size\.mjs/);
  assert.match(text, /pnpm --dir web run check:offline/);
});
