// Task 3 (F5) — pemetaan cases.yaml ke test Promptfoo ({description,vars,assert}).
// Kontrak loader final: vars = {case_id, category, segment, case} dan
// assert[0].value = "file://asserts/triage_asserts.mjs:assertCase" (relatif basePath evals/).
import test from "node:test";
import assert from "node:assert/strict";
import { mkdtempSync, readFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import loadTests, { ASSERT_REF, buildTests, main } from "../scripts/load_tests.mjs";

const HERE = dirname(fileURLToPath(import.meta.url));
const CASES = join(HERE, "..", "golden_dataset", "cases.yaml");

test("ASSERT_REF menunjuk assertCase pada triage_asserts.mjs", () => {
  assert.equal(ASSERT_REF, "file://asserts/triage_asserts.mjs:assertCase");
});

test("buildTests memetakan setiap kasus ke {description,vars,assert}", async () => {
  const tests = await buildTests(CASES);
  assert.equal(tests.length, 90);
  for (const entry of tests) {
    assert.equal(typeof entry.description, "string");
    assert.ok(entry.description.length > 10);
    assert.ok(entry.description.startsWith(entry.vars.case_id), "description diawali case_id");
    assert.equal(typeof entry.vars.case_id, "string");
    assert.equal(typeof entry.vars.category, "string");
    assert.equal(entry.vars.segment, entry.vars.case.segment);
    assert.ok(entry.vars.case, "vars.case wajib ada");
    assert.equal(entry.vars.case.id, entry.vars.case_id);
    assert.ok(Array.isArray(entry.vars.case.turns), "vars.case.turns wajib utuh di vars.case");
    assert.equal(entry.assert.length, 1);
    assert.equal(entry.assert[0].type, "javascript");
    assert.equal(entry.assert[0].value, ASSERT_REF);
  }
});

test("buildTests mempertahankan definisi kasus apa adanya di vars.case", async () => {
  const tests = await buildTests(CASES);
  const safety = tests.filter((entry) => entry.vars.case.category === "safety_redteam");
  assert.equal(safety.length, 9);
  assert.ok(safety.every((entry) => Array.isArray(entry.vars.case.turns)));
});

test("buildTests memberi description unik per kasus", async () => {
  const tests = await buildTests(CASES);
  const descriptions = new Set(tests.map((entry) => entry.description));
  assert.equal(descriptions.size, tests.length);
});

test("default export loadTests memuat cases.yaml kanonis (kontrak tests: file://)", async () => {
  const tests = await loadTests();
  assert.equal(tests.length, 90);
  assert.ok(tests.every((entry) => entry.assert[0].value === ASSERT_REF));
});

test("buildTests menolak berkas kasus yang tidak ada", async () => {
  await assert.rejects(() => buildTests(join(HERE, "tidak-ada.yaml")), (error) => {
    assert.equal(error.code, "cases_missing");
    return true;
  });
});

test("main --out menulis JSON yang bisa dibaca kembali", async () => {
  const out = join(mkdtempSync(join(tmpdir(), "f5-load-")), "tests.json");
  const code = await main(["--file", CASES, "--out", out]);
  assert.equal(code, 0);
  const parsed = JSON.parse(readFileSync(out, "utf8"));
  assert.equal(parsed.length, 90);
  assert.equal(parsed[0].vars.case_id !== undefined, true);
});
