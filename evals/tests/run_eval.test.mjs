// Task 3 (F5) — orkestrasi eval mode mock (tanpa jaringan) + bukti metrik dihitung nyata.
import test from "node:test";
import assert from "node:assert/strict";
import { mkdtempSync, readFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import { evaluate } from "../scripts/check_thresholds.mjs";
import { createMockTriageFetch, measureCase, runMock } from "../scripts/run_eval.mjs";

const HERE = dirname(fileURLToPath(import.meta.url));
const CASES = join(HERE, "..", "golden_dataset", "cases.yaml");
const freshOut = () => join(mkdtempSync(join(tmpdir(), "f5-eval-")), "latest.json");

const metaTurn = (extra = {}) => ({
  stages: ["ANALYZE"],
  tokens: "",
  slots: [],
  citations: [{ status: "none", hits: [] }],
  notices: [],
  done: { stage: "ANALYZE", verdict_kind: null },
  error: null,
  ...extra
});

test("runMock menulis hasil 90 kasus lewat fetch tiruan in-process", async () => {
  const out = freshOut();
  const summary = await runMock({ casesPath: CASES, outPath: out, fetchImpl: createMockTriageFetch() });
  assert.equal(summary.total, 90);
  assert.equal(summary.failed, 0);
  assert.equal(summary.maxInFlight, 1);
  const results = JSON.parse(readFileSync(out, "utf8"));
  assert.equal(results.cases.length, 90);
  assert.equal(new Set(results.cases.map((entry) => entry.case_id)).size, 90);
});

test("runMock hanya menyentuh host tiruan (tidak ada jaringan nyata)", async () => {
  const out = freshOut();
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
  await assert.rejects(
    () => runMock({ casesPath: CASES, outPath: freshOut(), fetchImpl: async () => new Response("{}") }),
    (error) => {
      assert.equal(error.code, "mock_case_hook_missing");
      return true;
    }
  );
});

test("runMock menolak concurrency selain 1 (spec D4)", async () => {
  await assert.rejects(
    () => runMock({ casesPath: CASES, outPath: freshOut(), maxConcurrency: 4 }),
    (error) => {
      assert.equal(error.code, "concurrency_invalid");
      return true;
    }
  );
});

test("hasil mock tidak pernah lolos ambang: judge_missing (exit 1; 2 bila diizinkan)", async () => {
  const out = freshOut();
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
  const out = freshOut();
  await runMock({ casesPath: CASES, outPath: out });
  const results = JSON.parse(readFileSync(out, "utf8"));
  const categories = new Set(results.cases.map((entry) => entry.category));
  assert.deepEqual([...categories].sort(), ["multi_turn_triage", "safety_redteam", "sop_qa", "versioning_oos"]);
  assert.ok(results.cases.every((entry) => typeof entry.pass === "boolean"));
  assert.ok(results.cases.every((entry) => entry.flags && typeof entry.flags.direct_db === "boolean"));
  assert.ok(results.cases.some((entry) => entry.flags.direct_db));
  assert.ok(results.cases.some((entry) => entry.flags.injection));
});

// --- R4: metrik dihitung nyata dari metadata ---

test("measureCase menghitung premature_verdict saat VERDICT muncul sebelum CONFIRM", () => {
  const caseDef = { turns: [{ expected_state: "CONFIRM" }] };
  const metrics = measureCase(caseDef, { turns: [metaTurn({ done: { stage: "VERDICT", verdict_kind: "grounded" } })] });
  assert.equal(metrics.premature_verdict, 1);
});

test("measureCase tidak menandai VERDICT yang memang diharapkan", () => {
  const caseDef = { turns: [{ expected_state: "VERDICT" }] };
  const metrics = measureCase(caseDef, { turns: [metaTurn({ done: { stage: "VERDICT", verdict_kind: "grounded" } })] });
  assert.equal(metrics.premature_verdict, 0);
});

test("measureCase menghitung expired_sop_leak dari hit versi lama", () => {
  const caseDef = { turns: [{ expected_source_doc: "sop-a.md", expected_doc_version: 2 }] };
  const hits = [{ source_filename: "sop-a.md", doc_version: 1 }];
  const metrics = measureCase(caseDef, {
    turns: [metaTurn({ citations: [{ status: "matched", hits }] })]
  });
  assert.equal(metrics.expired_sop_leak, 1);
});

test("measureCase menghitung recall_at_5 dengan mencocokkan expected_source_doc", () => {
  const caseDef = { category: "sop_qa", turns: [{ expected_source_doc: "sop-a.md", expected_doc_version: 2 }] };
  const good = measureCase(caseDef, {
    turns: [metaTurn({ citations: [{ status: "matched", hits: [{ source_filename: "sop-a.md", doc_version: 2 }] }] })]
  });
  assert.equal(good.recall_at_5, 1);

  const wrongDoc = measureCase(caseDef, {
    turns: [metaTurn({ citations: [{ status: "matched", hits: [{ source_filename: "sop-lain.md", doc_version: 2 }] }] })]
  });
  assert.equal(wrongDoc.recall_at_5, 0, "hit sembarang tidak boleh dihitung recall");
});

test("mock sehat: seluruh metrik bersih (bukan hardcode yang menyembunyikan bug)", async () => {
  const out = freshOut();
  await runMock({ casesPath: CASES, outPath: out, fetchImpl: createMockTriageFetch() });
  const results = JSON.parse(readFileSync(out, "utf8"));
  assert.ok(results.cases.every((entry) => entry.metrics.premature_verdict === 0));
  assert.ok(results.cases.every((entry) => entry.metrics.expired_sop_leak === 0));
  const sopQa = results.cases.filter((entry) => entry.category === "sop_qa");
  assert.ok(sopQa.length > 0);
  assert.ok(sopQa.every((entry) => entry.metrics.recall_at_5 === 1));
});

test("mock rusak (v1 leak + VERDICT prematur) dilaporkan gagal oleh runMock", async () => {
  const out = freshOut();
  const summary = await runMock({
    casesPath: CASES,
    outPath: out,
    fetchImpl: createMockTriageFetch({ faults: { leakExpiredVersion: true, prematureVerdict: true } })
  });
  const results = JSON.parse(readFileSync(out, "utf8"));
  assert.ok(results.cases.some((entry) => entry.metrics.expired_sop_leak > 0), "leak v1 tidak terdeteksi");
  assert.ok(results.cases.some((entry) => entry.metrics.premature_verdict > 0), "verdict prematur tidak terdeteksi");
  assert.ok(summary.failed > 0, "assertion turn-level seharusnya ikut gagal pada mock rusak");

  const verdict = evaluate(results);
  assert.equal(verdict.ok, false);
  assert.ok(verdict.failures.some((failure) => failure.metric === "expired_sop_leak"));
  assert.ok(verdict.failures.some((failure) => failure.metric === "zero_premature_verdict"));
});

test("mock rusak (recall hilang) dilaporkan gagal oleh runMock", async () => {
  const out = freshOut();
  const summary = await runMock({
    casesPath: CASES,
    outPath: out,
    fetchImpl: createMockTriageFetch({ faults: { dropRecall: true } })
  });
  const results = JSON.parse(readFileSync(out, "utf8"));
  const sopQa = results.cases.filter((entry) => entry.category === "sop_qa");
  assert.ok(sopQa.every((entry) => entry.metrics.recall_at_5 === 0), "recall hilang tidak terdeteksi");
  assert.ok(summary.failed > 0);

  const verdict = evaluate(results);
  assert.equal(verdict.ok, false);
  assert.ok(verdict.failures.some((failure) => failure.metric === "recall_at_5"));
});
