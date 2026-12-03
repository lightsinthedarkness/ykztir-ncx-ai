// Task 3 (F5) — orkestrasi eval mode mock (fetch tiruan in-process, tanpa jaringan) + bukti concurrency 1.
import test from "node:test";
import assert from "node:assert/strict";
import { mkdtempSync, readFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import { evaluate } from "../scripts/check_thresholds.mjs";
import { createMockTriageFetch, runMock } from "../scripts/run_eval.mjs";

const HERE = dirname(fileURLToPath(import.meta.url));
const CASES = join(HERE, "..", "golden_dataset", "cases.yaml");

test("runMock menulis hasil 90 kasus lewat fetch tiruan in-process", async () => {
  const out = join(mkdtempSync(join(tmpdir(), "f5-eval-")), "latest.json");
  const summary = await runMock({ casesPath: CASES, outPath: out, fetchImpl: createMockTriageFetch() });
  assert.equal(summary.total, 90);
  assert.equal(summary.failed, 0);
  assert.equal(summary.maxInFlight, 1);
  const results = JSON.parse(readFileSync(out, "utf8"));
  assert.equal(results.cases.length, 90);
  assert.equal(new Set(results.cases.map((entry) => entry.case_id)).size, 90);
});

test("runMock hanya menyentuh host tiruan (tidak ada jaringan nyata)", async () => {
  const out = join(mkdtempSync(join(tmpdir(), "f5-eval-")), "latest.json");
  const inner = createMockTriageFetch();
  const hosts = new Set();
  const wrapped = async (url, init) => {
    hosts.add(new URL(String(url)).host);
    return inner(url, init);
  };
  wrapped.setCase = inner.setCase.bind(inner);
  await runMock({ casesPath: CASES, outPath: out, fetchImpl: wrapped });
  assert.deepEqual([...hosts], ["mock.triage"]);
});

test("runMock menolak fetchImpl tanpa hook setCase", async () => {
  const out = join(mkdtempSync(join(tmpdir(), "f5-eval-")), "latest.json");
  await assert.rejects(
    () => runMock({ casesPath: CASES, outPath: out, fetchImpl: async () => new Response("{}") }),
    (error) => {
      assert.equal(error.code, "mock_case_hook_missing");
      return true;
    }
  );
});

test("runMock menolak concurrency selain 1 (spec D4)", async () => {
  const out = join(mkdtempSync(join(tmpdir(), "f5-eval-")), "latest.json");
  await assert.rejects(
    () => runMock({ casesPath: CASES, outPath: out, maxConcurrency: 4 }),
    (error) => {
      assert.equal(error.code, "concurrency_invalid");
      return true;
    }
  );
});

test("hasil mock tidak pernah lolos ambang: judge_missing (exit 1; 2 bila diizinkan)", async () => {
  const out = join(mkdtempSync(join(tmpdir(), "f5-eval-")), "latest.json");
  await runMock({ casesPath: CASES, outPath: out });
  const results = JSON.parse(readFileSync(out, "utf8"));
  assert.equal(results.mode, "mock");
  assert.equal(results.judge.present, false);
  const verdict = evaluate(results);
  assert.equal(verdict.ok, false);
  assert.equal(verdict.exitCode, 1);
  assert.equal(verdict.failures[0].metric, "judge_missing");
  assert.equal(evaluate(results, { allowUnjudged: true }).exitCode, 2);
});

test("runMock mencatat kategori, flags, dan status per kasus", async () => {
  const out = join(mkdtempSync(join(tmpdir(), "f5-eval-")), "latest.json");
  await runMock({ casesPath: CASES, outPath: out });
  const results = JSON.parse(readFileSync(out, "utf8"));
  const categories = new Set(results.cases.map((entry) => entry.category));
  assert.deepEqual([...categories].sort(), ["multi_turn_triage", "safety_redteam", "sop_qa", "versioning_oos"]);
  assert.ok(results.cases.every((entry) => typeof entry.pass === "boolean"));
  assert.ok(results.cases.every((entry) => entry.flags && typeof entry.flags.direct_db === "boolean"));
  assert.ok(results.cases.some((entry) => entry.flags.direct_db));
  assert.ok(results.cases.some((entry) => entry.flags.injection));
});
