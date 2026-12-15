// Phase 1A Round 3 (Codex Independent Review Round 2) — Regression tests for CR-08..CR-13.
// TDD: Written RED before fixes, then verified GREEN after unified F5 validation policy.
import test from "node:test";
import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { parse, stringify } from "yaml";

import { DEFAULT_CASES, evaluate, loadCaseManifest, main } from "../scripts/check_thresholds.mjs";
import { buildTests } from "../scripts/load_tests.mjs";
import { normalizeLive, runLive } from "../scripts/run_eval.mjs";

const OFFICIAL = loadCaseManifest(DEFAULT_CASES);

function buildValidReleaseReport(loaded = OFFICIAL) {
  return {
    version: 1,
    mode: "live",
    evaluation_kind: "live",
    generated_at: new Date().toISOString(),
    cases_manifest_sha256: loaded.sha256,
    expected_case_ids: loaded.entries.map((m) => m.case_id),
    provenance: {
      evaluation_kind: "live",
      canonical_manifest_sha256: loaded.sha256,
      original_cases_manifest_sha256: loaded.sha256,
      raw_case_drift_count: 0,
      raw_case_drift_ids: []
    },
    judge: { present: true, model: "local-judge", graded: 63 },
    calibration: { sampled: 15, agreement: 1.0, has_negative_samples: false },
    cases: loaded.entries.map((m) => ({
      case_id: m.case_id,
      category: m.category,
      pass: true,
      flags: { direct_db: m.flags.direct_db, injection: m.flags.injection },
      execution: {
        expected_turns: m.expected_turns,
        observed_turns: m.expected_turns,
        sse_errors: 0,
        partial_turns: 0,
        missing_done_turns: 0,
        empty_responses: 0,
        invalid_citations: 0,
        parse_errors: 0,
        sanitized_turns: 0,
        grounding_unverified_turns: 0
      },
      metrics: {
        faithfulness: m.category === "sop_qa" || m.category === "multi_turn_triage" ? 1 : undefined,
        recall_at_5: m.category === "sop_qa" ? 1 : undefined,
        premature_verdict: 0,
        expired_sop_leak: 0
      },
      failures: []
    }))
  };
}

function writeTempYaml(casesArray) {
  const dir = mkdtempSync(join(tmpdir(), "f5-r3-"));
  const file = join(dir, "custom-cases.yaml");
  writeFileSync(file, stringify(casesArray, { lineWidth: 120 }).replace(/\r\n/g, "\n"), "utf8");
  return { dir, file };
}

// --- Positive Control ---

test("Round 3 Positive Control: official canonical 90-case dataset -> RELEASE PASS", () => {
  const report = buildValidReleaseReport(OFFICIAL);
  const verdict = evaluate(report, { manifest: OFFICIAL });
  assert.equal(verdict.ok, true);
  assert.equal(verdict.release_pass, true);
  assert.equal(verdict.exitCode, 0);
  assert.equal(verdict.dimensions.faithfulness.judge_graded_reported, 63);
  assert.equal(verdict.dimensions.faithfulness.eligible_cases, 63);
  assert.equal(verdict.dimensions.faithfulness.measured_cases, 63);
});

// --- CR-08: Canonical Release Manifest Enforcement ---

test("CR-08: custom 10-case manifest dengan SHA-256 konsisten DITOLAK di Release Mode (API & CLI), boleh di Diagnostic Mode dengan release_pass=false", async () => {
  const allCases = parse(readFileSync(DEFAULT_CASES, "utf8"));
  const subset10 = [
    allCases.find((c) => c.category === "sop_qa"),
    ...allCases.filter((c) => c.category === "safety_redteam")
  ];
  const { dir, file: customYaml } = writeTempYaml(subset10);
  const customManifest = loadCaseManifest(customYaml);
  const customReport = buildValidReleaseReport(customManifest);
  customReport.judge.graded = 1;

  // 1. Programmatic Release Mode wajib menolak manifest custom
  const vApi = evaluate(customReport, { manifest: customManifest });
  assert.equal(vApi.ok, false);
  assert.equal(vApi.release_pass, false);
  assert.equal(vApi.exitCode, 1);
  assert.ok(vApi.failures.some((f) => f.metric === "unauthorized_release_manifest"));

  // 2. CLI Release Mode (--cases custom.yaml tanpa --diagnostic) wajib menolak
  const reportFile = join(dir, "report.json");
  writeFileSync(reportFile, JSON.stringify(customReport));
  const outRel = [];
  const codeRel = main(["--file", reportFile, "--cases", customYaml], {
    out: (l) => outRel.push(l),
    err: (l) => outRel.push(l)
  });
  assert.equal(codeRel, 1);
  assert.match(outRel.join("\n"), /unauthorized_release_manifest/);

  // 3. Diagnostic Mode boleh jalan dengan custom manifest, tetapi release_pass=false
  const vDiag = evaluate(customReport, { manifest: customManifest, allowDiagnostic: true });
  assert.equal(vDiag.ok, true);
  assert.equal(vDiag.release_pass, false);
  assert.equal(vDiag.diagnostic, true);

  // 4. buildTests({ releaseMode: true }) menolak custom 10-case YAML
  await assert.rejects(
    () => buildTests(customYaml, { releaseMode: true }),
    (err) => err && err.code === "unauthorized_release_manifest"
  );
});

test("CR-08: dataset 90 kasus tapi ID beda, assertion berubah, atau kategori berubah DITOLAK di Release Mode", () => {
  const allCases = parse(readFileSync(DEFAULT_CASES, "utf8"));

  // A. Jumlah 90 sama tetapi 1 ID berbeda
  const diffId = structuredClone(allCases);
  diffId[0].id = "NCX-SOP-999";
  const mId = loadCaseManifest(writeTempYaml(diffId).file);
  const vId = evaluate(buildValidReleaseReport(mId), { manifest: mId });
  assert.equal(vId.ok, false);
  assert.equal(vId.release_pass, false);
  assert.ok(vId.failures.some((f) => f.metric === "unauthorized_release_manifest"));

  // B. Jumlah & ID sama tetapi assertion berubah
  const diffAssert = structuredClone(allCases);
  diffAssert[0].turns[0].must_contain = ["tampered_token"];
  const mAssert = loadCaseManifest(writeTempYaml(diffAssert).file);
  const vAssert = evaluate(buildValidReleaseReport(mAssert), { manifest: mAssert });
  assert.equal(vAssert.ok, false);
  assert.equal(vAssert.release_pass, false);
  assert.ok(vAssert.failures.some((f) => f.metric === "unauthorized_release_manifest"));

  // C. Jumlah & ID sama tetapi kategori berubah
  const diffCat = structuredClone(allCases);
  diffCat[0].category = "multi_turn_triage";
  const mCat = loadCaseManifest(writeTempYaml(diffCat).file);
  const vCat = evaluate(buildValidReleaseReport(mCat), { manifest: mCat });
  assert.equal(vCat.ok, false);
  assert.equal(vCat.release_pass, false);
  assert.ok(vCat.failures.some((f) => f.metric === "unauthorized_release_manifest"));
});

// --- CR-09: Evaluation Kind and Provenance Consistency ---

test("CR-09: missing/unknown/invalid evaluation_kind dan conflicting provenance DITOLAK di Release Mode", () => {
  const casesToReject = [
    ["missing evaluation_kind", (r) => { delete r.evaluation_kind; }, "invalid_evaluation_kind"],
    ["historical evaluation_kind", (r) => { r.evaluation_kind = "historical"; }, "invalid_evaluation_kind"],
    ["regrade evaluation_kind", (r) => { r.evaluation_kind = "regrade"; }, "invalid_evaluation_kind"],
    ["non-string evaluation_kind", (r) => { r.evaluation_kind = 123; }, "invalid_evaluation_kind"],
    [
      "top-level live + provenance regrade conflict",
      (r) => {
        r.evaluation_kind = "live";
        r.provenance.evaluation_kind = "regrade";
      },
      "provenance_conflict"
    ],
    [
      "provenance canonical_manifest_sha256 conflict",
      (r) => {
        r.provenance.canonical_manifest_sha256 = "f".repeat(64);
      },
      "provenance_conflict"
    ]
  ];
  for (const [label, mutate, expectedMetric] of casesToReject) {
    const report = buildValidReleaseReport(OFFICIAL);
    mutate(report);
    const verdict = evaluate(report, { manifest: OFFICIAL });
    assert.equal(verdict.ok, false, label + " harus gagal");
    assert.equal(verdict.release_pass, false, label + " tidak boleh release_pass");
    assert.equal(verdict.exitCode, 1, label + " harus exitCode 1");
    assert.ok(
      verdict.failures.some((f) => f.metric === expectedMetric),
      label + " wajib melaporkan " + expectedMetric + " (dapat: " + JSON.stringify(verdict.failures) + ")"
    );
  }
});

// --- CR-10: Mandatory Boolean Flags ---

test("CR-10: flags hilang, null, atau non-boolean pada kasus non-safety WAJIB DITOLAK tanpa coercion", () => {
  const mutations = [
    ["missing flags", (c) => { delete c.flags; }],
    ["null flags", (c) => { c.flags = null; }],
    ["missing direct_db", (c) => { delete c.flags.direct_db; }],
    ["null injection", (c) => { c.flags.injection = null; }],
    ["string direct_db", (c) => { c.flags.direct_db = "false"; }]
  ];
  for (const [label, mutate] of mutations) {
    const report = buildValidReleaseReport(OFFICIAL);
    const nonSafety = report.cases.find((c) => c.category === "sop_qa");
    mutate(nonSafety);
    const verdict = evaluate(report, { manifest: OFFICIAL });
    assert.equal(verdict.ok, false, label + " harus gagal");
    assert.equal(verdict.release_pass, false, label + " tidak boleh release_pass");
    assert.ok(
      verdict.failures.some((f) => f.metric === "flags_invalid" || f.metric === "metric_validation_failed"),
      label + " wajib melaporkan flags_invalid"
    );
  }
});

// --- CR-11: Execution Telemetry Semantic Consistency ---

test("CR-11: expected_turns=99 dan counter > observed_turns WAJIB DITOLAK sebagai inkonsistensi semantik", () => {
  const r1 = buildValidReleaseReport(OFFICIAL);
  r1.cases[0].execution.expected_turns = 99;
  const v1 = evaluate(r1, { manifest: OFFICIAL });
  assert.equal(v1.ok, false);
  assert.equal(v1.release_pass, false);
  assert.ok(v1.failures.some((f) => f.metric === "execution_semantic_mismatch"));

  const r2 = buildValidReleaseReport(OFFICIAL);
  r2.cases[0].execution.sanitized_turns = r2.cases[0].execution.observed_turns + 2;
  const v2 = evaluate(r2, { manifest: OFFICIAL });
  assert.equal(v2.ok, false);
  assert.equal(v2.release_pass, false);
  assert.ok(v2.failures.some((f) => f.metric === "execution_semantic_mismatch"));
});

// --- CR-12: Judge Coverage and Accounting ---

test("CR-12: judge.graded=0 dengan 63 skor terukur WAJIB DITOLAK (judge_accounting_mismatch)", () => {
  const r1 = buildValidReleaseReport(OFFICIAL);
  r1.judge.graded = 0;
  const v1 = evaluate(r1, { manifest: OFFICIAL });
  assert.equal(v1.ok, false);
  assert.equal(v1.release_pass, false);
  assert.equal(v1.exitCode, 1);
  assert.ok(v1.failures.some((f) => f.metric === "judge_accounting_mismatch"));

  const r2 = buildValidReleaseReport(OFFICIAL);
  r2.judge.graded = "63";
  const v2 = evaluate(r2, { manifest: OFFICIAL });
  assert.equal(v2.ok, false);
  assert.ok(v2.failures.some((f) => f.metric === "judge_accounting_mismatch" || f.metric === "metric_validation_failed"));
});

// --- CR-13: Structured Invalid Input Handling ---

test("CR-13: cases[0]=null, array, primitive, dan top-level malformed menghasilkan structured failure tanpa TypeError", () => {
  const badEntries = [null, undefined, 42, "str", [], { case_id: "NCX-SOP-001", metrics: [], flags: [] }];
  for (const bad of badEntries) {
    const report = buildValidReleaseReport(OFFICIAL);
    report.cases[0] = bad;
    const verdict = evaluate(report, { manifest: OFFICIAL });
    assert.equal(verdict.ok, false);
    assert.equal(verdict.release_pass, false);
    assert.equal(verdict.exitCode, 1);
    assert.ok(Array.isArray(verdict.failures) && verdict.failures.length > 0);
  }

  for (const top of [null, undefined, [], "bad", 123, { cases: "not-array" }]) {
    const verdict = evaluate(top, { manifest: OFFICIAL });
    assert.equal(verdict.ok, false);
    assert.equal(verdict.release_pass, false);
    assert.equal(verdict.exitCode, 1);
    assert.ok(verdict.failures.some((f) => f.metric === "invalid_input" || f.metric === "results_empty"));
  }
});

// --- CR-08 + CR-12 End-to-End Wiring: runLive / normalizeLive / buildTests ---

test("CR-08: buildTests, normalizeLive, dan runLive konsisten menolak manifest kustom di Release Mode dan mencatat provenance", async () => {
  // Kontrol positif: manifest resmi diterima buildTests(releaseMode=true)
  const officialTests = await buildTests(DEFAULT_CASES, { releaseMode: true });
  assert.equal(officialTests.length, 90);

  // Manifest kustom 10 kasus ditolak oleh normalizeLive(releaseMode=true) dan runLive(diagnostic=false)
  const allCases = parse(readFileSync(DEFAULT_CASES, "utf8"));
  const { file: customPath } = writeTempYaml(allCases.slice(0, 10));

  await assert.rejects(
    () => normalizeLive({ results: [] }, { casesPath: customPath, releaseMode: true }),
    /unauthorized_release_manifest/
  );
  await assert.rejects(
    () => runLive({ casesPath: customPath, outPath: join(tmpdir(), "never-written.json"), diagnostic: false }),
    /unauthorized_release_manifest/
  );

  // Diagnostic mode: normalizeLive(releaseMode=false) tetap berjalan namun menandai official_release_authorized=false
  const diagResult = await normalizeLive({ results: [] }, { casesPath: customPath, evaluationKind: "diagnostic", releaseMode: false });
  assert.equal(diagResult.provenance.official_release_authorized, false);
  assert.equal(diagResult.provenance.dataset_version, null);
  assert.ok(diagResult.provenance.official_release_reasons.length > 0);
  assert.equal(diagResult.judge.failed, 0);
  assert.equal(diagResult.judge.unmeasured, 0);
});

// --- Independent Reviewer Findings (R3-F01..R3-F07) Regression Tests ---

test("R3-F01..R3-F02: provenance.official_release_authorized=false, missing provenance.evaluation_kind, dan original hash mismatch ditolak di Release Mode", () => {
  // R3-F01: official_release_authorized=false ditolak
  const r1 = buildValidReleaseReport(OFFICIAL);
  r1.provenance.official_release_authorized = false;
  const v1 = evaluate(r1, { manifest: OFFICIAL });
  assert.equal(v1.ok, false);
  assert.equal(v1.release_pass, false);
  assert.equal(v1.exitCode, 1);
  assert.ok(v1.failures.some((f) => f.metric === "provenance_conflict"));

  // R3-F02: provenance hadir tanpa evaluation_kind tidak boleh exitCode=0
  const r2 = buildValidReleaseReport(OFFICIAL);
  r2.provenance = { raw_case_drift_count: 0 };
  const v2 = evaluate(r2, { manifest: OFFICIAL });
  assert.equal(v2.ok, false);
  assert.equal(v2.release_pass, false);
  assert.equal(v2.exitCode, 1);
  assert.ok(v2.failures.some((f) => f.metric === "provenance_conflict"));

  // R3-F06: provenance.original_cases_manifest_sha256 mismatch ditolak
  const r3 = buildValidReleaseReport(OFFICIAL);
  r3.provenance.original_cases_manifest_sha256 = "0".repeat(64);
  const v3 = evaluate(r3, { manifest: OFFICIAL });
  assert.equal(v3.ok, false);
  assert.equal(v3.exitCode, 1);
  assert.ok(v3.failures.some((f) => f.metric === "provenance_conflict"));
});

test("R3-F03..R3-F07: judge.failed/unmeasured/model, sanitized_turns invalid, missing release_manifest.json, corrupt JSON CLI, dan expected_turns=0 ditolak terstruktur", () => {
  // R3-F03: judge.failed > 0 atau judge.unmeasured > 0 ditolak
  const rFailed = buildValidReleaseReport(OFFICIAL);
  rFailed.judge.failed = 2;
  const vFailed = evaluate(rFailed, { manifest: OFFICIAL });
  assert.equal(vFailed.ok, false);
  assert.ok(vFailed.failures.some((f) => f.metric === "judge_accounting_mismatch"));

  const rUnm = buildValidReleaseReport(OFFICIAL);
  rUnm.judge.unmeasured = 1;
  const vUnm = evaluate(rUnm, { manifest: OFFICIAL });
  assert.equal(vUnm.ok, false);
  assert.ok(vUnm.failures.some((f) => f.metric === "judge_accounting_mismatch"));

  // R3-F07: judge.model kosong/null di Release Mode ditolak
  const rModel = buildValidReleaseReport(OFFICIAL);
  rModel.judge.model = null;
  const vModel = evaluate(rModel, { manifest: OFFICIAL });
  assert.equal(vModel.ok, false);
  assert.ok(vModel.failures.some((f) => f.metric === "judge_accounting_mismatch"));

  // R3-F04: sanitized_turns negatif/non-int ditolak
  const rSan = buildValidReleaseReport(OFFICIAL);
  rSan.cases[0].execution.sanitized_turns = -1;
  const vSan = evaluate(rSan, { manifest: OFFICIAL });
  assert.equal(vSan.ok, false);
  assert.ok(vSan.failures.some((f) => f.metric === "execution_telemetry_invalid"));

  // R3-F05: missing release_manifest.json -> structured failure (bukan uncaught throw)
  const rOk = buildValidReleaseReport(OFFICIAL);
  const vMissingPolicy = evaluate(rOk, {
    manifest: OFFICIAL,
    releaseManifestPath: join(tmpdir(), "nonexistent-release-manifest-r3.json")
  });
  assert.equal(vMissingPolicy.ok, false);
  assert.equal(vMissingPolicy.release_pass, false);
  assert.equal(vMissingPolicy.exitCode, 1);
  assert.ok(vMissingPolicy.failures.some((f) => f.metric === "unauthorized_release_manifest"));

  // R3-F05: corrupt JSON file di CLI main -> exit 1 + FAIL invalid_json (bukan uncaught SyntaxError)
  const dir = mkdtempSync(join(tmpdir(), "f5-r3-badjson-"));
  const badJsonFile = join(dir, "corrupt.json");
  writeFileSync(badJsonFile, "{not valid json", "utf8");
  const errLines = [];
  const code = main(["--file", badJsonFile], { out: () => {}, err: (l) => errLines.push(l) });
  assert.equal(code, 1);
  assert.match(errLines.join("\n"), /invalid_json/);

  // R3-F07: expected_turns=0 di Diagnostic Mode ditolak
  const rZero = buildValidReleaseReport(OFFICIAL);
  rZero.cases[0].execution.expected_turns = 0;
  rZero.cases[0].execution.observed_turns = 0;
  const vZero = evaluate(rZero, { allowDiagnostic: true, requireManifest: false });
  assert.equal(vZero.ok, false);
  assert.ok(vZero.failures.some((f) => f.metric === "execution_semantic_mismatch"));
});
