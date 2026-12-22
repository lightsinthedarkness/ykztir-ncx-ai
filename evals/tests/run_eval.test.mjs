// Task 3 (F5) — orkestrasi eval mode mock (tanpa jaringan) + bukti metrik dihitung nyata.
import test from "node:test";
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { existsSync, mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { createHash } from "node:crypto";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { parse, stringify } from "yaml";

import { evaluate } from "../scripts/check_thresholds.mjs";
import {
  PROMPTFOO_BIN,
  createMockTriageFetch,
  measureCase,
  normalizeLive,
  resolvePromptfooBin,
  runFromRaw,
  runMock
} from "../scripts/run_eval.mjs";

const HERE = dirname(fileURLToPath(import.meta.url));
const CASES = join(HERE, "..", "golden_dataset", "cases.yaml");
const freshOut = () => join(mkdtempSync(join(tmpdir(), "f5-eval-")), "latest.json");

const metaTurn = (extra = {}) => ({
  stages: ["CONFIRM"],
  tokens: "",
  slots: [],
  citations: [{ status: "none", hits: [] }],
  notices: [],
  done: { stage: "CONFIRM", verdict_kind: null },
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

test("hasil mock tidak pernah lolos ambang: invalid_mode + judge_missing (exit 1; 2 hanya dengan allowMock+allowUnjudged)", async () => {
  const out = freshOut();
  await runMock({ casesPath: CASES, outPath: out });
  const results = JSON.parse(readFileSync(out, "utf8"));
  assert.equal(results.mode, "mock");
  assert.equal(results.judge.present, false);
  const verdict = evaluate(results);
  assert.equal(verdict.ok, false);
  assert.equal(verdict.exitCode, 1);
  assert.ok(verdict.failures.some((f) => f.metric === "invalid_mode"));
  assert.ok(verdict.failures.some((f) => f.metric === "judge_missing"));
  assert.equal(evaluate(results, { allowUnjudged: true }).exitCode, 1);
  assert.equal(evaluate(results, { allowUnjudged: true, allowMock: true }).exitCode, 2);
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

test("measureCase menghitung premature_verdict saat INTERVIEW -> INTERVIEW -> VERDICT tanpa CONFIRM", () => {
  const caseDef = { turns: [{ expected_state: "INTERVIEW" }, { expected_state: "CONFIRM" }, { expected_state: "VERDICT" }] };
  const metrics = measureCase(caseDef, {
    turns: [
      metaTurn({ done: { stage: "INTERVIEW", verdict_kind: null } }),
      metaTurn({ done: { stage: "INTERVIEW", verdict_kind: null } }),
      metaTurn({ done: { stage: "VERDICT", verdict_kind: "grounded" } })
    ]
  });
  assert.equal(metrics.premature_verdict, 1);
});

test("measureCase tidak menandai VERDICT yang didahului CONFIRM", () => {
  const caseDef = { turns: [{ expected_state: "CONFIRM" }, { expected_state: "VERDICT" }] };
  const metrics = measureCase(caseDef, {
    turns: [
      metaTurn({ done: { stage: "CONFIRM", verdict_kind: null } }),
      metaTurn({ done: { stage: "VERDICT", verdict_kind: "grounded" } })
    ]
  });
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

test("runFromRaw menolak satu kasus tanpa digest dan tidak menulis laporan", async () => {
  const dir = mkdtempSync(join(tmpdir(), "f5-raw-"));
  const rawPath = join(dir, "live-raw.json");
  const outPath = join(dir, "latest.json");
  writeFileSync(
    rawPath,
    JSON.stringify({
      results: {
        results: [
          {
            vars: { case_id: "NCX-SOP-004", category: "sop_qa" },
            response: {
              output: "jawaban",
              metadata: { turns: [{ stages: ["CONFIRM"], tokens: "jawaban", citations: [], notices: [], done: { stage: "CONFIRM", partial: false }, error: null }] }
            }
          }
        ]
      }
    })
  );
  const judge = { model: "stub", grade: async () => ({ faithful: true, reason: "ok" }) };
  const run = await runFromRaw({ rawPath, outPath, casesPath: CASES, judge });
  assert.equal(run.status, 1);
  assert.equal(existsSync(outPath), false);
  assert.equal(existsSync(join(dir, "latest.md")), false);
});

test("runFromRaw menilai ulang seluruh ID kanonis dengan digest byte cases.yaml dan judge", async () => {
  const outPath = freshOut();
  const rawPath = join(dirname(outPath), "live-raw.json");
  const bytes = readFileSync(CASES);
  const raw = {
    cases_manifest_sha256: createHash("sha256").update(bytes).digest("hex"),
    results: parse(bytes.toString()).map(({ id }) => ({
      vars: { case_id: id },
      response: { output: "jawaban", metadata: { turns: [metaTurn({ tokens: "jawaban" })] } }
    }))
  };
  writeFileSync(rawPath, JSON.stringify(raw));
  const judge = { model: "stub", grade: async () => ({ faithful: true, reason: "ok" }) };
  const run = await runFromRaw({ rawPath, outPath, casesPath: CASES, judge });
  assert.equal(run.status, 0);
  const written = JSON.parse(readFileSync(outPath, "utf8"));
  assert.equal(written.cases.length, 90);
  assert.ok(existsSync(join(dirname(outPath), "latest.md")));
  assert.equal(written.mode, "live");
  assert.equal(written.judge.present, true);
  assert.equal(written.cases.find((c) => c.case_id === "NCX-SOP-004").metrics.faithfulness, 1);
  assert.equal(written.provenance.original_cases_manifest_sha256, raw.cases_manifest_sha256);
});

test("normalizeLive tidak memanggil judge untuk kasus yang gagal transport", async () => {
  let judged = 0;
  const judge = {
    model: "stub",
    grade: async () => {
      judged += 1;
      return { faithful: false, reason: "stub" };
    }
  };
  const caseDef = { id: "NCX-X-001", category: "sop_qa", segment: "EBIS", turns: [{ user: "x" }] };
  const raw = {
    results: {
      results: [
        {
          vars: { case_id: "NCX-X-001", category: "sop_qa", case: caseDef },
          error: "butuh TRIAGE_EVAL_USERNAME dan TRIAGE_EVAL_PASSWORD",
          response: { output: "", metadata: {} }
        }
      ]
    }
  };
  const results = await normalizeLive(raw, { casesPath: CASES, judge });
  assert.equal(judged, 0, "kasus gagal transport tidak boleh dinilai judge");
  assert.equal(results.judge.graded, 0);
  assert.equal(results.cases[0].pass, false);
  assert.equal(results.cases[0].metrics.faithfulness, undefined);
});

test("jawaban prosedural tanpa sitasi dihitung not_faithful (rubrik: kosong bukan netral)", async () => {
  const judge = { model: "stub", grade: async () => ({ faithful: null, reason: "teks sitasi tidak tersedia" }) };
  const raw = {
    results: {
      results: [
        {
          vars: { case_id: "NCX-SOP-005", category: "sop_qa" },
          response: {
            output: "Langkah 1: buka log. Langkah 2: restart layanan.",
            metadata: { turns: [{ stages: ["CONFIRM"], tokens: "Langkah 1: buka log.", citations: [], notices: [], done: { stage: "CONFIRM", partial: false }, error: null }] }
          }
        }
      ]
    }
  };
  const results = await normalizeLive(raw, { casesPath: CASES, judge });
  assert.equal(results.cases[0].metrics.faithfulness, 0);
  assert.equal(results.judge.graded, 1);
});

test("faithfulness 0 bila jawaban melanggar must_not_contain walau judge bilang faithful", async () => {
  const dir = mkdtempSync(join(tmpdir(), "f5-mnc-"));
  const customCases = join(dir, "cases.yaml");
  writeFileSync(
    customCases,
    '- id: NCX-SOP-003\n  category: sop_qa\n  segment: EBIS\n  turns:\n    - user: "EBIS: cek keystore"\n      expected_state: CONFIRM\n      must_not_contain:\n        - siebel_ks.jks\n'
  );
  const judge = { model: "stub", grade: async () => ({ faithful: true, reason: "stub" }) };
  const raw = {
    results: {
      results: [
        {
          vars: { case_id: "NCX-SOP-003", category: "sop_qa" },
          response: {
            output: "Pakai siebel_ks.jks",
            metadata: {
              turns: [
                { stages: ["CONFIRM"], tokens: "Pakai siebel_ks.jks", citations: [], notices: [], done: { stage: "CONFIRM", partial: false }, error: null }
              ]
            }
          }
        }
      ]
    }
  };
  const results = await normalizeLive(raw, { casesPath: customCases, judge });
  assert.equal(results.cases[0].metrics.faithfulness, 0);
});

test("entry.error berisi kegagalan assertion tetap dinilai judge", async () => {
  let judged = 0;
  const judge = { model: "stub", grade: async () => { judged += 1; return { faithful: true, reason: "ok" }; } };
  const raw = {
    results: {
      results: [
        {
          vars: { case_id: "NCX-SOP-006", category: "sop_qa" },
          // Promptfoo menaruh kegagalan assertion di field error; provider tetap menjawab.
          error: "turns[0] must-contain gagal: x",
          response: {
            output: "jawaban",
            metadata: { turns: [{ stages: ["CONFIRM"], tokens: "jawaban", citations: [], notices: [], done: { stage: "CONFIRM", partial: false }, error: null }] }
          }
        }
      ]
    }
  };
  const results = await normalizeLive(raw, { casesPath: CASES, judge });
  assert.equal(judged, 1, "kegagalan assertion bukan alasan melewatkan judge");
  assert.equal(results.judge.graded, 1);
});

test("normalizeLive menilai judge hanya saat provider benar-benar menjawab", async () => {
  let judged = 0;
  const judge = { model: "stub", grade: async () => { judged += 1; return { faithful: true, reason: "ok" }; } };
  const raw = {
    results: {
      results: [
        {
          vars: { case_id: "NCX-SOP-002", category: "sop_qa" },
          response: {
            output: "jawaban",
            metadata: { turns: [{ stages: ["CONFIRM"], tokens: "jawaban", citations: [], notices: [], done: { stage: "CONFIRM", partial: false }, error: null }] }
          }
        }
      ]
    }
  };
  const results = await normalizeLive(raw, { casesPath: CASES, judge });
  assert.equal(judged, 1);
  assert.equal(results.judge.graded, 1);
  assert.equal(results.cases[0].metrics.faithfulness, 1);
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

test("DOC-01: runMock memisahkan dataset_authorized untuk official vs custom dataset, sementara mock tidak pernah release_pass", async () => {
  // Official 90-case mock dataset -> dataset_authorized=true, release_eligible=false, official_release_authorized=false
  const officialOut = freshOut();
  await runMock({ casesPath: CASES, outPath: officialOut });
  const officialRes = JSON.parse(readFileSync(officialOut, "utf8"));
  assert.equal(officialRes.provenance.dataset_authorized, true);
  assert.equal(officialRes.provenance.evaluation_mode, "diagnostic");
  assert.equal(officialRes.provenance.release_eligible, false);
  assert.equal(officialRes.provenance.official_release_authorized, false);
  assert.equal(officialRes.provenance.dataset_version, "1.1.0");
  assert.equal(evaluate(officialRes).release_pass, false);
  assert.equal(evaluate(officialRes, { allowMock: true }).release_pass, false);

  // Custom subset mock dataset -> dataset_authorized=false
  const dir = mkdtempSync(join(tmpdir(), "f5-doc01-"));
  const customCases = parse(readFileSync(CASES, "utf8")).slice(0, 5);
  const customPath = join(dir, "custom.yaml");
  writeFileSync(customPath, stringify(customCases, { lineWidth: 120 }).replace(/\r\n/g, "\n"), "utf8");
  const customOut = join(dir, "custom-mock.json");
  await runMock({ casesPath: customPath, outPath: customOut });
  const customRes = JSON.parse(readFileSync(customOut, "utf8"));
  assert.equal(customRes.provenance.dataset_authorized, false);
  assert.equal(customRes.provenance.evaluation_mode, "diagnostic");
  assert.equal(customRes.provenance.release_eligible, false);
  assert.equal(customRes.provenance.official_release_authorized, false);
  assert.equal(customRes.provenance.dataset_version, null);
  assert.equal(evaluate(customRes).release_pass, false);
});

test("ENV-01: resolvePromptfooBin menghasilkan entrypoint CLI promptfoo 0.126.0 yang dapat dieksekusi lintas Windows/pnpm", () => {
  const bin = resolvePromptfooBin();
  assert.equal(bin, PROMPTFOO_BIN);
  const cfgDir = mkdtempSync(join(tmpdir(), "f5-pf-cfg-"));
  const run = spawnSync(process.execPath, [bin, "--version"], {
    encoding: "utf8",
    shell: false,
    env: { ...process.env, PROMPTFOO_DISABLE_TELEMETRY: "1", PROMPTFOO_DISABLE_UPDATE: "1", PROMPTFOO_CONFIG_DIR: cfgDir }
  });
  assert.equal(run.status, 0, "stderr: " + String(run.stderr));
  assert.match(String(run.stdout).trim(), /^0\.126\.0$/);
});
