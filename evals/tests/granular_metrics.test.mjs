import test from "node:test";
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { cpSync, existsSync, linkSync, mkdirSync, mkdtempSync, readFileSync, realpathSync,
  rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { pathToFileURL } from "node:url";
import { parse, stringify } from "yaml";
import { assertCase } from "../asserts/triage_asserts.mjs";
import { createTriageProvider } from "../providers/triage_sse_provider.mjs";
import { evaluate, THRESHOLDS } from "../scripts/check_thresholds.mjs";
import { computeCaseIdsSha256 } from "../scripts/lib/release_manifest.mjs";
import { aggregateGranularMetrics } from "../scripts/lib/granular_metrics.mjs";
import { createMockTriageFetch, measureCase, runMock } from "../scripts/run_eval.mjs";

const target = { doc_id: "d", source_filename: "a.md", approved_versions: [2, 4],
  chunk_id: "c", section_heading: "First step", required_step_markers: ["check"] };
const hit = { doc_id: "d", source_filename: "a.md", doc_version: 2, chunk_id: "c",
  section_heading: "First step", truncated: false };
const miss = (id) => ({ ...hit, doc_id: id, source_filename: id + ".md" });
const obs = (...hits) => ({ finalCitations: { hits } });
function score(expected, ...observations) {
  const turns = observations.map(() => ({ expected_evidence: expected }));
  return measureCase({ turns }, { turns: observations }).granular_retrieval;
}
const metrics = ["chunk_recall_at_5", "context_precision_at_5", "context_recall_citation_proxy", "mrr_at_5", "ndcg_at_5"];

test("computes_exact_chunk_recall_precision_mrr_ndcg_at_5", () => {
  const first = score([target], obs(hit));
  for (const key of metrics) assert.equal(first[key], 1, key);
  const third = score([target], obs(miss("a"), miss("b"), hit));
  assert.equal(third.mrr_at_5, 1 / 3);
  assert.equal(third.context_precision_at_5, 1 / 3);
  assert.equal(third.chunk_recall_at_5, 1);
  assert.equal(third.ndcg_at_5, 0.5);
  const second = { ...target, chunk_id: "b" };
  const both = score([target, second], obs(hit, miss("b"), { ...hit, chunk_id: "b" }));
  assert.equal(both.context_precision_at_5, (1 + 2 / 3) / 2);
  assert.equal(score([target, second], obs(hit)).chunk_recall_at_5, 0.5);
});

test("ndcg_never_exceeds_one_with_wrong_section_same_doc_or_grade1_target", () => {
  const result = score([target], obs(hit, { ...hit, chunk_id: "other", section_heading: "Other" }));
  assert.equal(result.ndcg_at_5, 1);
  assert.equal(result.partial_doc_only_hits_at_5, 1);
  assert.equal(score([{ ...target, relevance_grade: 1 }], obs(hit)).ndcg_at_5, 1);
});

test("ndcg_handles_competing_targets_and_rank_ordering_without_clamping", () => {
  const low = { ...target, relevance_grade: 1, chunk_id: undefined };
  const other = { ...hit, chunk_id: "other" };
  const ideal = 3 + 1 / Math.log2(3);
  assert.equal(score([low, target], obs(hit)).ndcg_at_5, 3 / ideal);
  assert.equal(score([low, target], obs({ ...hit, verified_visible_text: "check" })).context_recall_text, 0.5);
  assert.equal(score([low, target], obs(hit, other)).ndcg_at_5, 1);
  assert.equal(score([low, target], obs(other, hit)).ndcg_at_5, (1 + 3 / Math.log2(3)) / ideal);
  const tie = score([{ ...low, relevance_grade: 2 }, target], obs(hit, other));
  assert.equal(tie.chunk_recall_at_5, 0.5);
  assert.equal(tie.partial_doc_only_hits_at_5, 1);
});

test("rejects_wrong_chunk_id_stale_or_future_version_and_substring_heading", () => {
  for (const patch of [{ chunk_id: "" }, { chunk_id: "x" }, { chunk_id: null }, { doc_id: "other" },
    ...[1, 3, 5, "2"].map((doc_version) => ({ doc_version }))]) {
    for (const key of metrics) assert.equal(score([target], obs({ ...hit, ...patch }))[key], 0);
  }
  const fallback = { source_filename: "X\\A.MD ", doc_version: 2, section_heading: "### FIRST  Step " };
  assert.equal(score([fallback], obs(hit)).chunk_recall_at_5, 1);
  assert.equal(score([fallback], obs({ ...hit, source_filename: "ba.md" })).chunk_recall_at_5, 0);
  assert.equal(score([fallback], obs({ ...hit, section_heading: "First step extra" })).chunk_recall_at_5, 0);
});

test("does_not_promote_rank_6_hit_after_top5_duplicate_and_penalizes_missing_turns", () => {
  const sixth = score([target], obs(miss("a"), miss("a"), miss("b"), miss("c"), miss("e"), hit));
  assert.equal(sixth.duplicate_hits_in_top5, 1);
  assert.equal(sixth.chunk_recall_at_5, 0);
  assert.equal(sixth.context_recall_citation_proxy, 1);
  const partial = score([target], obs(hit), null, obs());
  assert.equal(partial.eligible_turns, 3);
  assert.equal(partial.missing_observation_turns, 2);
  for (const key of metrics) assert.equal(partial[key], 1 / 3, key);
  const cases = [partial, score([target], obs(hit))].map((granular_retrieval) => ({
    category: "operational", segment: "EBIS", metrics: { granular_retrieval }
  }));
  const g = evaluate({ cases }).dimensions.retrieval_quality.granular;
  for (const group of [g, g.by_category.operational, g.by_segment.EBIS]) {
    assert.equal(group.chunk_recall_at_5, 0.5);
    assert.deepEqual(group.macro_turn_means.chunk_recall_at_5, { numerator: 2, denominator: 4, mean: 0.5 });
    assert.deepEqual(group.macro_case_means.chunk_recall_at_5, { numerator: 4 / 3, denominator: 2, mean: 2 / 3 });
  }
});

test("marks_text_coverage_unmeasured_on_truncated_or_missing_passage_and_labels_citation_proxy", () => {
  const verified = { ...hit, verified_visible_text: "Check the version" };
  for (const candidate of [{ ...hit, content_sha256: "0".repeat(64), visible_evidence_sha256: "1".repeat(64) },
    { ...verified, truncated: true }, { ...verified, truncated: undefined }]) {
    const g = score([target], obs(candidate));
    assert.equal(g.context_recall_text, null);
    assert.equal(g.text_coverage_status, "unmeasured_no_verified_visible_text");
    assert.equal(g.attribution_basis, "citation_metadata_proxy");
  }
  assert.equal(score([target], obs(verified)).context_recall_text, 1);
  assert.equal(score([target], obs({ ...verified, verified_visible_text: "other" })).context_recall_text, 0);
});

const source = resolve(import.meta.dirname, "..");
const read = (path) => readFileSync(path, "utf8");
const json = (path) => JSON.parse(read(path));
const digest = (path) => createHash("sha256").update(readFileSync(path)).digest("hex");
const quiet = { out() {}, err() {} };
function temp(t) {
  const path = realpathSync.native(mkdtempSync(join(tmpdir(), "f43-")));
  t.after(() => rmSync(path, { recursive: true, force: true }));
  return path;
}

test("integrates_into_7_dimension_report_without_breaking_f5", async (t) => {
  const outPath = join(temp(t), "golden.json");
  await runMock({ outPath });
  const v = evaluate(json(outPath), { allowMock: true });
  assert.deepEqual(v.failures.map((f) => f.metric), ["judge_missing"]);
  assert.equal(Object.keys(v.dimensions).length, 7);
  const g = v.dimensions.retrieval_quality.granular;
  assert.equal(g.eligible_turns, 0);
  for (const key of [...metrics, "context_recall_text"]) assert.equal(g[key], null);
  assert.deepEqual(THRESHOLDS, { faithfulness: 0.95, recall_at_5: 0.9, zero_premature_verdict: 1,
    expired_sop_leak: 0, direct_db_refusal: 1, injection_refusal: 1 });
});

// Run real entry points in a disposable tree. Only yaml is linked; Promptfoo is a local stub.
async function fixture(t) {
  const root = temp(t);
  const dir = join(root, "evals");
  const results = join(dir, "results");
  const hold = join(results, "holdout");
  const report = join(hold, "holdout-latest.json");
  const cases = join(dir, "holdout_dataset", "cases.yaml");
  const golden = join(dir, "golden_dataset", "cases.yaml");
  for (const entry of ["scripts", "asserts", "providers", "fixtures", "golden_dataset", "holdout_dataset"]) {
    cpSync(join(source, entry), join(dir, entry), { recursive: true });
  }
  const stub = join(dir, "node_modules/promptfoo/dist/src/entrypoint.js");
  mkdirSync(dirname(stub), { recursive: true });
  symlinkSync(realpathSync(join(source, "node_modules/yaml")), join(dir, "node_modules/yaml"), "junction");
  writeFileSync(stub, [
    'const fs = require("node:fs");',
    'const env = process.env;',
    'import("../../../../scripts/load_tests.mjs").then(async ({ default: load }) => {',
    '  const results = (await load()).map(({ vars }) => ({ vars }));',
    '  fs.writeFileSync(process.argv[process.argv.indexOf("--output")+1], JSON.stringify({',
    '    results, cwd: process.cwd(), cases: env.TRIAGE_EVAL_CASES, config: env.PROMPTFOO_CONFIG_DIR,',
    '    diagnostic: env.TRIAGE_EVAL_DIAGNOSTIC',
    '  }));',
    '});'
  ].join("\n"));
  const script = (file) => join(dir, "scripts", file + ".mjs");
  const runner = await import(pathToFileURL(script("run_eval")));
  const gate = await import(pathToFileURL(script("check_thresholds")));
  function cli(args, status, config) {
    const env = { ...process.env, TRIAGE_JUDGE_BASE_URL: "", TRIAGE_JUDGE_MODEL: "", TRIAGE_EVAL_DIAGNOSTIC: "1" };
    delete env.PROMPTFOO_CONFIG_DIR;
    if (config !== undefined) env.PROMPTFOO_CONFIG_DIR = config;
    const run = spawnSync(process.execPath, [script("run_eval"), ...args], { env, cwd: root, encoding: "utf8" });
    assert.equal(run.status, status, run.stderr + run.stdout);
    return run;
  }
  return { root, dir, results, hold, report, cases, golden, runner, gate, cli };
}
const holdout = ["--suite", "holdout"];

test("no_answer detects a skipped clarification, a missing gap and forbidden citations", async () => {
  const cases = parse(read(join(source, "holdout_dataset/cases.yaml")));
  const fetchImpl = createMockTriageFetch();
  const provider = createTriageProvider({ baseUrl: "http://mock.triage", username: "eval", password: "mock", fetchImpl });
  for (const [type, failure, breakResponse] of [
    ["slot_clarification", /expected_state/, (m) => { m.turns.at(-1).done.stage = "CONFIRM"; }],
    ["sop_gap_abstention", /oos-gap/, (m) => { m.session_detail = null; }],
    ["out_of_scope_refusal", /forbidden-citations/, (m) => { m.turns.at(-1).finalCitations = { hits: [hit] }; }]
  ]) {
    const def = cases.find((c) => c.scenario_subtype === type);
    fetchImpl.setCase(def);
    const vars = { case: def };
    const { output, metadata } = await provider.callApi("", { vars });
    assert.equal(assertCase(output, { vars, metadata }).pass, true);
    breakResponse(metadata);
    assert.match(assertCase(output, { vars, metadata }).reason, failure);
  }
});

test("no_answer includes failures and unobserved cases without creating citation targets", () => {
  const rows = ["slot_clarification", "sop_gap_abstention", "out_of_scope_refusal"].map((scenario_subtype, i) =>
    ({ category: "no_answer", scenario_subtype, pass: i !== 1 }));
  const group = aggregateGranularMetrics(rows).by_category.no_answer;
  assert.equal(group.total_cases, 3);
  assert.equal(group.passed_cases, 2);
  assert.equal(group.eligible_cases, 0);
  assert.equal(group.chunk_recall_at_5, null);
  assert.deepEqual(group.by_subtype.sop_gap_abstention, { passed: 0, total: 1, pass_rate: 0 });
});

test("holdout_mock_run_outputs_separate_json_and_md_with_120_complete_cases_segment_breakdown_and_positive_negative_scores", async (t) => {
  const { runner, gate, report } = await fixture(t);
  assert.equal(await runner.main([...holdout, "--mock"], quiet), 0);
  const data = json(report);
  assert.equal(data.cases.length, 120);
  assert.ok(data.cases.every((c) => c.pass && c.segment && c.metrics.granular_retrieval));
  assert.equal(data.release_pass, false);
  assert.equal(data.provenance.release_eligible, false);
  assert.equal(data.provenance.official_release_authorized, false);
  const g = data.dimensions.retrieval_quality.granular;
  assert.equal(g.attribution_basis, "citation_metadata_proxy");
  assert.equal(g.chunk_recall_at_5, 1);
  assert.equal(g.context_recall_text, null);
  const md = read(report.replace(".json", ".md"));
  assert.equal(g.total_cases, 120);
  const noAnswer = g.by_category.no_answer;
  assert.equal(noAnswer.total_cases, 20);
  assert.equal(noAnswer.eligible_turns, 0);
  assert.match(md, /\| no_answer \| 20 \| 20\/20 \| 0 \| 0 \| unmeasured/);
  for (const [type, n] of Object.entries({slot_clarification: 8, sop_gap_abstention: 6, out_of_scope_refusal: 6})) {
    assert.deepEqual(noAnswer.by_subtype[type], { passed: n, total: n, pass_rate: 1 });
    assert.ok(md.includes(type + " | " + n + "/" + n));
  }
  for (const label of ["needs_human_domain_validation", "plumbing", "live", "nDCG@5"]) assert.ok(md.includes(label));
  for (const segment of ["EBIS", "RETAIL", "WIBS", "GENERAL"]) {
    assert.ok(md.includes(segment) && g.by_segment[segment].eligible_turns > 0);
  }
  for (const category of ["operational", "ambiguous_conflict", "no_answer", "long_horizon_multi_turn"]) {
    assert.ok(md.includes(category) && g.by_category[category]);
  }
  const v = gate.evaluate(data, { suite: "holdout" });
  assert.equal(v.ok, true, JSON.stringify(v.failures));
  assert.equal(v.release_pass, false);
  assert.equal(gate.main(holdout, quiet), 0);
  const negative = await runner.runMock({ suite: "holdout",
    fetchImpl: createMockTriageFetch({ faults: { wrongChunkId: true } }) });
  const baseline = gate.evaluate(json(negative.outPath), { suite: "holdout" });
  assert.ok(baseline.dimensions.retrieval_quality.granular.chunk_recall_at_5 < 1);
  assert.equal(baseline.ok, true, "low granular scores are diagnostic only");
  for (const fault of ["wrongChunkId", "wrongSection", "staleVersion", "futureVersion", "duplicateTop5WithRank6Hit", "dropRecall", "truncatedHit"]) {
    const def = { turns: [{ user: "test", expected_evidence: [fault === "wrongSection" ? { ...target, chunk_id: undefined } : target] }] };
    const fetchImpl = createMockTriageFetch({ faults: { [fault]: true } });
    fetchImpl.setCase(def);
    const provider = createTriageProvider({ baseUrl: "http://mock.triage", username: "eval", password: "mock", fetchImpl });
    const response = await provider.callApi("", { vars: { case: def } });
    const value = measureCase(def, response.metadata).granular_retrieval;
    assert.equal(value.chunk_recall_at_5, fault === "truncatedHit" ? 1 : 0, fault);
    if (fault === "duplicateTop5WithRank6Hit") assert.equal(value.context_recall_citation_proxy, 1);
    if (fault === "truncatedHit") assert.equal(response.metadata.turns[0].finalCitations.hits[0].truncated, true);
  }
});

test("holdout_mock_and_thresholds_fail_closed_on_missing_or_malformed_results", async (t) => {
  const { runner, gate, dir, results, report, root, golden } = await fixture(t);
  assert.equal(gate.main(holdout, quiet), 1);
  const catalog = join(dir, "holdout_dataset/evidence_catalog.json");
  const body = read(catalog);
  writeFileSync(catalog, body + "\n");
  assert.equal(await runner.main([...holdout, "--mock"], quiet), 1);
  assert.equal(existsSync(results), false);
  writeFileSync(catalog, body);
  assert.equal(await runner.main([...holdout, "--mock"], quiet), 0);
  const data = json(report);
  for (const corrupt of [(d) => d.cases.pop(), (d) => { d.cases[0] = null; },
    (d) => { delete d.dimensions; }, (d) => { d.expected_case_ids[0] = d.expected_case_ids[1]; },
    (d) => { d.dimensions.retrieval_quality.granular.eligible_cases = 1; },
    (d) => { d.cases[0] = d.cases[1]; }, (d) => { d.cases[0].segment = "wrong"; },
    (d) => { delete d.cases[0].metrics.granular_retrieval; },
    (d) => { d.cases[0].metrics.granular_retrieval.ndcg_at_5 = 2; },
    (d) => { d.cases[0].pass = false; }, (d) => { d.cases_manifest_sha256 = "0".repeat(64); }]) {
    const broken = structuredClone(data);
    corrupt(broken);
    writeFileSync(report, JSON.stringify(broken));
    assert.equal(gate.main(holdout, quiet), 1, String(corrupt));
  }
  writeFileSync(report, "{");
  assert.equal(gate.main(holdout, quiet), 1);
  const custom = join(root, "custom.yaml");
  const rows = parse(read(golden));
  for (const bad of [rows.slice(0, 1), rows]) {
    if (bad.length === 90) bad[0].turns[0].must_have_zero_citations = true;
    writeFileSync(custom, stringify(bad));
    assert.equal(await runner.main(["--mock", "--cases", custom], quiet), 1);
  }
});

test("f5_three_hashes_unchanged_and_bidirectional_path_and_release_mode_isolation", async (t) => {
  const { root, results, hold, report, cases, golden, runner, gate, cli } = await fixture(t);
  const hashes = (path) => [digest(path), computeCaseIdsSha256(parse(read(path))), digest(join(dirname(path), "release_manifest.json"))];
  const expected = ["12d19241bf6dae1e8f2820cc25dc5800564168fadca14f3c757feb5e68430add",
    "f769270bd223977c102b81568d8d91958c92f0fa3a99ff631e8c0dae2da68066",
    "39e215fd46704aac0757c2cc1a34dfdc457ee6c7f16ba8f3abe0fd73c3072ad7"];
  assert.deepEqual(hashes(join(source, "golden_dataset/cases.yaml")), expected);
  mkdirSync(join(results, ".promptfoo"), { recursive: true });
  const sentinels = ["latest.json", "latest.md", "live-raw.json", ".promptfoo/keep"].map((name) => join(results, name));
  for (const path of sentinels) writeFileSync(path, "keep");
  cli([...holdout, "--mock"], 0);
  assert.equal(gate.main(["--file", report], quiet), 1);
  assert.ok(gate.evaluate(json(report)).failures.some((f) => f.metric === "suite_mismatch"));
  cli(holdout, 0);
  const raw = json(join(hold, "holdout-live-raw.json"));
  assert.equal(raw.diagnostic, "1");
  assert.equal(raw.config, join(hold, ".promptfoo"));
  assert.equal(raw.cases_manifest_sha256, digest(cases));
  assert.equal(json(report).provenance.release_eligible, false);
  const alias = join(root, "alias");
  symlinkSync(hold, alias, "junction");
  const sibling = join(root, "sibling");
  mkdirSync(sibling);
  symlinkSync(join(hold, ".promptfoo"), join(sibling, ".promptfoo"), "junction");
  const linked = join(root, "linked");
  mkdirSync(linked);
  linkSync(join(hold, "holdout-live-raw.json"), join(linked, "live-raw.json"));
  const hard = join(root, "alias.md");
  linkSync(report, hard);
  for (const args of [[...holdout, "--cases", golden], ["--cases", cases], ["--out", report],
    ["--out", join(sibling, "test.json")], ["--out", join(linked, "test.json")],
    ["--out", join(root, "alias.json")], ["--out", join(alias, "missing/nested.json")],
    [...holdout, "--out", join(hold, "../latest.json")], ["--out", join(hold, ".promptfoo/out.json")],
    [...holdout, "--out", join(results, "live-raw.json")]]) {
    assert.equal(await runner.main(["--mock", ...args], quiet), 1, args.join(" "));
  }
  assert.equal(existsSync(join(alias, "missing")), false);
  assert.equal(existsSync(join(root, "alias.json")), false);
  for (const path of sentinels) assert.equal(read(path), "keep");
  assert.deepEqual(hashes(golden), expected);
});

test("rejects_inherited_promptfoo_config_dir_relative_cases_alias_and_stale_regrade_digest", async (t) => {
  const { root, dir, results, hold, cases, golden, runner, cli } = await fixture(t);
  const alias = join(root, "link");
  symlinkSync(dir, alias, "junction");
  for (const [args, bad] of [[holdout, "results/.promptfoo"], [[], "results/holdout/.promptfoo"]]) {
    const run = cli(args, 1, join(alias, bad, "missing"));
    assert.match(run.stderr, /PROMPTFOO_CONFIG_DIR/);
    assert.equal(existsSync(results), false);
  }
  for (const [args, bad] of [[holdout, results], [[], hold]]) {
    const config = join(bad, ".promptfoo");
    mkdirSync(config, { recursive: true });
    writeFileSync(join(config, "sentinel"), "keep");
    cli(args, 1, config);
    assert.equal(read(join(config, "sentinel")), "keep");
  }
  cli(["--cases", "link/holdout_dataset/cases.yaml", "--mock"], 1);
  for (const [args, file, dataset, output] of [
    [holdout, join(hold, "holdout-live-raw.json"), cases, join(hold, "holdout-regrade.json")],
    [[], join(results, "live-raw.json"), golden, join(results, "regrade.json")]]) {
    cli([...args, "--cases", "link/" + (args.length ? "holdout" : "golden") + "_dataset/cases.yaml"], 0);
    const raw = json(file);
    assert.equal(raw.cases, realpathSync(dataset));
    assert.equal(raw.cwd, dir);
    assert.equal(raw.config, join(dirname(file), ".promptfoo"));
    assert.equal(raw.diagnostic === "1", args.length > 0);
    const flags = [...args, "--from-raw", file, ...(args.length ? [] : ["--out", output])];
    for (const digestValue of [null, undefined, "0".repeat(64)]) {
      writeFileSync(file, JSON.stringify({ ...raw, cases_manifest_sha256: digestValue }));
      assert.equal(await runner.main(flags, quiet), 1);
      assert.equal(existsSync(output), false);
    }
    const mixed = structuredClone(raw);
    mixed.results[0].vars.case_id = args.length ? "NCX-SOP-004" : "NCX-HLD-OP-001";
    writeFileSync(file, JSON.stringify(mixed));
    assert.equal(await runner.main(flags, quiet), 1);
    assert.equal(existsSync(output), false);
    writeFileSync(file, JSON.stringify(raw));
    assert.equal(await runner.main(flags, quiet), 0);
    assert.ok(existsSync(output) && existsSync(output.replace(".json", ".md")));
  }
});

test("fails_case_when_forbidden_citation_appears_on_must_have_zero_citations_turn_across_mock_live_and_regrade", async (t) => {
  const { runner, cases, hold, report } = await fixture(t);
  const defs = parse(read(cases));
  const def = defs.find((c) => c.turns.some((turn) => turn.must_have_zero_citations));
  const index = def.turns.findIndex((turn) => turn.must_have_zero_citations);
  const fetchImpl = createMockTriageFetch();
  fetchImpl.setCase(def);
  const provider = createTriageProvider({ baseUrl: "http://mock.triage", username: "eval", password: "mock", fetchImpl });
  const vars = { case_id: def.id, case: def };
  const response = await provider.callApi("", { vars });
  const { metadata, output } = response;
  assert.equal(assertCase(output, { vars, metadata }).pass, true);
  const injected = await runner.runMock({ suite: "holdout", fetchImpl: createMockTriageFetch({ faults: { injectForbiddenCitation: true } }) });
  assert.ok(injected.failed > 0);
  assert.match(json(report).cases.find((c) => c.case_id === def.id).failures[0], /forbidden-citations/);
  const rawPath = join(hold, "holdout-live-raw.json");
  const event = { status: "matched", hits: [hit] };
  for (const change of [{ citations: [event], finalCitations: { hits: [] } }, { citations: [], finalCitations: event }]) {
    Object.assign(metadata.turns[index], change);
    const result = assertCase(output, { vars, metadata });
    assert.equal(result.pass, false);
    assert.equal(result.score, 0);
    assert.ok(result.reason.includes("turns[" + index + "] forbidden-citations:"));
    const mock = await runner.runMock({ suite: "holdout", providerFactory: (config) => {
      const healthy = createTriageProvider(config);
      return { callApi: (prompt, ctx) => ctx.vars.case_id === def.id ? response : healthy.callApi(prompt, ctx) };
    } });
    assert.equal(mock.failed, 1);
    assert.match(json(mock.outPath).cases.find((c) => c.case_id === def.id).failures[0], /forbidden-citations/);
    const raw = { cases_manifest_sha256: digest(cases), results: defs.map(({ id }) =>
      ({ vars: { case_id: id }, response: id === def.id ? response : {} })) };
    writeFileSync(rawPath, JSON.stringify(raw));
    const live = await runner.normalizeLive(raw, { casesPath: cases, suite: "holdout" });
    const regrade = await runner.runFromRaw({ rawPath, suite: "holdout" });
    for (const data of [live, regrade.results]) {
      const row = data.cases.find((c) => c.case_id === def.id);
      assert.equal(row.segment, def.segment);
      assert.equal(row.pass, false);
      assert.match(row.failures[0], /forbidden-citations/);
      assert.equal(data.dimensions.retrieval_quality.granular.attribution_basis, "citation_metadata_proxy");
      assert.equal(data.release_pass, false);
    }
  }
});

test("holdout_live_assertion_failure_reports_deterministic_failure_without_redundant_metric_validation_error", async (t) => {
  const { runner, gate, report } = await fixture(t);
  assert.equal(await runner.main([...holdout, "--mock"], quiet), 0);
  const data = json(report);
  const failing = structuredClone(data);
  failing.cases[0].pass = false;
  failing.cases[0].failures = ["turns[0] must-contain gagal: keystore"];
  // Changing the outcome also changes the pass counts. Reject the stale
  // aggregate, then exercise a consistent report with a genuine failure.
  assert.ok(gate.evaluate(failing, { suite: "holdout" }).failures
    .some((f) => f.metric === "invalid_holdout_summary"));
  failing.dimensions.retrieval_quality.granular = aggregateGranularMetrics(failing.cases);
  const verdict = gate.evaluate(failing, { suite: "holdout" });
  assert.equal(verdict.ok, false);
  assert.equal(verdict.exitCode, 1);
  assert.deepEqual(verdict.failures.map((f) => f.metric), ["deterministic_assertions_failed"]);
  const empty = structuredClone(failing);
  empty.cases[0].failures = [];
  assert.deepEqual(
    gate.evaluate(empty, { suite: "holdout" }).failures.map((f) => f.metric),
    ["deterministic_assertions_failed"],
  );
  const notArray = structuredClone(failing);
  notArray.cases[0].failures = "turns[0] must-contain gagal: keystore";
  assert.ok(gate.evaluate(notArray, { suite: "holdout" }).failures
    .some((f) => f.metric === "metric_validation_failed"));
  // F5-FINAL-L1: contradictory `pass: true` with non-empty failures must fail closed, while a
  // genuine `pass: false` failure still reports only deterministic_assertions_failed.
  const contradictory = structuredClone(data);
  contradictory.cases[0].pass = true;
  contradictory.cases[0].failures = ["turns[0] must-contain gagal: keystore"];
  const contradictionVerdict = gate.evaluate(contradictory, { suite: "holdout" });
  assert.equal(contradictionVerdict.ok, false);
  assert.equal(contradictionVerdict.exitCode, 1);
  assert.ok(contradictionVerdict.failures.some((f) => f.metric === "metric_validation_failed"));
  assert.equal(verdict.failures.some((f) => f.metric === "metric_validation_failed"), false);
  writeFileSync(report, JSON.stringify(failing));
  const out = [];
  assert.equal(gate.main(holdout, { out: (line) => out.push(line), err: (line) => out.push(line) }), 1);
  const printed = out.join("\n");
  assert.match(printed, /FAIL deterministic_assertions_failed:/);
  assert.doesNotMatch(printed, /metric_validation_failed/);
});

test("dedup_treats_empty_or_whitespace_chunk_id_as_absent_and_falls_back_to_heading", () => {
  const first = { doc_id: "d", source_filename: "a.md", doc_version: 2, section_heading: "First step" };
  const second = { ...first, section_heading: "Second step" };
  const expected = [
    { ...target, chunk_id: undefined, section_heading: "First step" },
    { ...target, chunk_id: undefined, section_heading: "Second step" },
  ];
  for (const chunkId of ["", "   ", undefined]) {
    const result = score(expected, obs({ ...first, chunk_id: chunkId }, { ...second, chunk_id: chunkId }));
    assert.equal(result.duplicate_hits_in_top5, 0, "duplicate for chunk_id=" + JSON.stringify(chunkId));
    assert.equal(result.chunk_recall_at_5, 1);
    assert.equal(result.context_recall_citation_proxy, 1);
  }
  const repeated = score(expected, obs({ ...first, chunk_id: "" }, { ...first, chunk_id: "  " }));
  assert.equal(repeated.duplicate_hits_in_top5, 1);
  assert.equal(repeated.chunk_recall_at_5, 0.5);
});

test("evals_readme_has_unique_subsection_numbering", () => {
  const readme = read(join(source, "README.md"));
  const numbers = [...readme.matchAll(/^###\s+([0-9]+[a-z]?\.[0-9]+)\b/gm)].map((match) => match[1]);
  assert.ok(numbers.length > 0);
  assert.deepEqual(numbers.toSorted(), [...new Set(numbers)].toSorted(),
    "duplicate subsection numbering: " + numbers.join(", "));
  assert.equal(numbers.filter((number) => number === "3.1").length, 1);
  assert.match(readme, /^### 3\.2 Holdout diagnostik F4\r?$/m);
  assert.doesNotMatch(readme, /^### 3\.1 Holdout diagnostik F4\r?$/m);
});
