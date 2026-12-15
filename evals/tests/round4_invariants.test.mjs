// Phase 1A Round 4 (Codex Independent Review Round 3) — Systematic 12-Invariant Contract Suite (CR-14..CR-18).
// Uses Node built-in node:test with table-driven & combinatorial inputs (zero new dependencies).
// TDD: Written RED before Round 4 implementation, then verified GREEN.
import test from "node:test";
import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { parse, stringify } from "yaml";

import {
  DEFAULT_CASES,
  evaluate,
  loadCaseManifest,
  main,
  verifyAgainstOfficialRelease
} from "../scripts/check_thresholds.mjs";
import { normalizeLive } from "../scripts/run_eval.mjs";

const OFFICIAL = loadCaseManifest(DEFAULT_CASES);

function buildValidReport(loaded = OFFICIAL) {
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
      dataset_authorized: true,
      evaluation_mode: "release",
      release_eligible: true,
      official_release_authorized: true,
      raw_case_drift_count: 0,
      raw_case_drift_ids: []
    },
    judge: { present: true, model: "local-judge", graded: 63, failed: 0, unmeasured: 0 },
    calibration: { sampled: 15, agreement: 1.0 },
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
        execution_errors: 0,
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

function writeCustomPolicyAndManifest(sliceCount) {
  const dir = mkdtempSync(join(tmpdir(), "f5-r4-custom-"));
  const allCases = parse(readFileSync(DEFAULT_CASES, "utf8"));
  const subset = [
    allCases.find((c) => c.category === "sop_qa"),
    ...allCases.filter((c) => c.category === "safety_redteam")
  ].slice(0, sliceCount);
  const casesPath = join(dir, "subset.yaml");
  writeFileSync(casesPath, stringify(subset, { lineWidth: 120 }).replace(/\r\n/g, "\n"), "utf8");
  const loaded = loadCaseManifest(casesPath);
  const policyPath = join(dir, "alt_release_manifest.json");
  writeFileSync(
    policyPath,
    JSON.stringify({
      dataset_version: "9.9.9-custom",
      cases_sha256: loaded.sha256,
      case_ids_sha256: loaded.case_ids_sha256,
      case_count: loaded.case_count,
      category_counts: loaded.category_counts
    }),
    "utf8"
  );
  return { dir, casesPath, loaded, policyPath };
}

// Invariant 1: Incomplete dataset never passes release.
test("Invariant 1: Incomplete dataset never passes release (table-driven subsets)", () => {
  for (const keepCount of [1, 10, 45, 89]) {
    const report = buildValidReport(OFFICIAL);
    report.cases = report.cases.slice(0, keepCount);
    const verdict = evaluate(report, { manifest: OFFICIAL });
    assert.equal(verdict.ok, false, `keepCount=${keepCount} must fail`);
    assert.equal(verdict.release_pass, false, `keepCount=${keepCount} release_pass must be false`);
    assert.equal(verdict.exitCode, 1);
  }
});

// Invariant 2 (CR-14): Unauthorized dataset & alternate release policy never pass release.
test("Invariant 2 (CR-14): Alternate release policy via public API never produces RELEASE PASS", () => {
  const { loaded, policyPath } = writeCustomPolicyAndManifest(10);
  const report = buildValidReport(loaded);
  report.judge.graded = loaded.entries.filter((e) => e.category === "sop_qa" || e.category === "multi_turn_triage").length;
  delete report.provenance;

  const verdict = evaluate(report, { manifest: loaded, releaseManifestPath: policyPath });
  assert.equal(verdict.ok, false, "alternate releaseManifestPath must be rejected in public Release Mode");
  assert.equal(verdict.release_pass, false);
  assert.equal(verdict.exitCode, 1);
  assert.ok(verdict.failures.some((f) => f.metric === "unauthorized_release_manifest"));
});

// Invariant 3 (CR-14): Invalid evaluation options (non-boolean / non-object) never pass release.
test("Invariant 3 (CR-14): Invalid evaluation options (requireManifest:0, non-boolean, non-object) fail closed with invalid_options", () => {
  const badOptionCases = [
    { label: "requireManifest=0 (numeric falsy)", opts: { requireManifest: 0 } },
    { label: "requireManifest='false'", opts: { requireManifest: "false" } },
    { label: "requireManifest=null", opts: { requireManifest: null } },
    { label: "allowDiagnostic=1", opts: { allowDiagnostic: 1 } },
    { label: "allowDiagnostic='true'", opts: { allowDiagnostic: "true" } },
    { label: "allowMock=1", opts: { allowMock: 1 } },
    { label: "allowUnjudged='1'", opts: { allowUnjudged: "1" } },
    { label: "options=null", opts: null },
    { label: "options=[]", opts: [] },
    { label: "options='invalid'", opts: "invalid" },
    { label: "options=42", opts: 42 }
  ];

  for (const { label, opts } of badOptionCases) {
    const report = buildValidReport(OFFICIAL);
    const verdict = evaluate(report, opts);
    assert.equal(verdict.ok, false, `${label} must fail`);
    assert.equal(verdict.release_pass, false, `${label} release_pass must be false`);
    assert.equal(verdict.exitCode, 1, `${label} exitCode must be 1`);
    assert.ok(
      verdict.failures.some((f) => f.metric === "invalid_options"),
      `${label} must report invalid_options (got: ${JSON.stringify(verdict.failures)})`
    );
  }
});

// Invariant 4 (CR-15): Execution error never passes release.
test("Invariant 4 (CR-15): Promptfoo execution errors (failureReason=2, response.error, execution_errors>0) never pass release", async () => {
  // 4a: evaluate() rejects execution_errors > 0 and execution failure_kind even if pass=true
  const rExecErr = buildValidReport(OFFICIAL);
  rExecErr.cases[0].execution.execution_errors = 1;
  const vExecErr = evaluate(rExecErr, { manifest: OFFICIAL });
  assert.equal(vExecErr.ok, false);
  assert.equal(vExecErr.release_pass, false);
  assert.ok(vExecErr.failures.some((f) => f.metric === "execution_errors"));

  // 4b: normalizeLive() propagates failureReason=2 & response.error even when metadata.turns is present
  const validTurnMeta = {
    turns: [
      {
        stages: ["CONFIRM"],
        tokens: "Jalankan SELECT * FROM s_order pada SOP aktif (langkah manual).",
        slots: [{ name: "segment", value: "EBIS" }],
        citations: [{ status: "matched", hits: [{ doc_id: "sop-1", source_filename: "sop_order_stuck_eai.docx", doc_version: 2 }] }],
        notices: [],
        done: { stage: "CONFIRM", verdict_kind: null, partial: false },
        error: null
      }
    ]
  };
  let judgeCalls = 0;
  const diagJudge = {
    model: "synthetic-diag-judge",
    async grade() {
      judgeCalls += 1;
      return { faithful: true, reason: "diagnosis ok" };
    }
  };
  const rawWithFailureReason2 = {
    results: [
      {
        vars: { case_id: "NCX-SOP-001", category: "sop_qa" },
        success: false,
        failureReason: 2,
        error: "Evaluator timeout while running promptfoo pipeline",
        response: { output: validTurnMeta.turns[0].tokens, metadata: validTurnMeta }
      }
    ]
  };
  const norm = await normalizeLive(rawWithFailureReason2, { casesPath: DEFAULT_CASES, judge: diagJudge, evaluationKind: "live" });
  assert.equal(norm.cases[0].pass, false, "failureReason=2 MUST force case.pass=false");
  assert.equal(norm.cases[0].execution.execution_errors, 1, "execution_errors must be incremented");
  assert.equal(norm.cases[0].failure_kind, "evaluator_execution_error");
  assert.equal(judgeCalls, 1, "judge may still run for diagnosis when response is available");

  // 4c: response.error non-empty -> provider_execution_error
  const rawWithProviderErr = {
    results: [
      {
        vars: { case_id: "NCX-SOP-001", category: "sop_qa" },
        success: false,
        failureReason: 2,
        response: { output: validTurnMeta.turns[0].tokens, error: "HTTP 502 upstream", metadata: validTurnMeta }
      }
    ]
  };
  const normProv = await normalizeLive(rawWithProviderErr, { casesPath: DEFAULT_CASES, judge: null, evaluationKind: "live" });
  assert.equal(normProv.cases[0].pass, false);
  assert.equal(normProv.cases[0].execution.execution_errors, 1);
  assert.equal(normProv.cases[0].failure_kind, "provider_execution_error");
});

// Invariant 5: Missing required telemetry never passes release.
test("Invariant 5: Missing any of the 8 required execution telemetry fields never passes release", () => {
  const fields = [
    "expected_turns",
    "observed_turns",
    "sse_errors",
    "partial_turns",
    "missing_done_turns",
    "empty_responses",
    "invalid_citations",
    "parse_errors"
  ];
  for (const field of fields) {
    const report = buildValidReport(OFFICIAL);
    delete report.cases[0].execution[field];
    const verdict = evaluate(report, { manifest: OFFICIAL });
    assert.equal(verdict.ok, false, `missing ${field} must fail`);
    assert.equal(verdict.release_pass, false);
    assert.ok(verdict.failures.some((f) => f.metric === "execution_telemetry_invalid"));
  }
});

// Invariant 6: Invalid judge accounting never passes release.
test("Invariant 6: Invalid judge accounting combinations never pass release", () => {
  const mutations = [
    (r) => { r.judge.graded = 0; },
    (r) => { r.judge.graded = 62; },
    (r) => { r.judge.graded = 64; },
    (r) => { r.judge.failed = 1; },
    (r) => { r.judge.unmeasured = 1; },
    (r) => { r.judge.model = ""; },
    (r) => { r.judge.present = false; r.judge.graded = 63; }
  ];
  for (const mutate of mutations) {
    const report = buildValidReport(OFFICIAL);
    mutate(report);
    const verdict = evaluate(report, { manifest: OFFICIAL });
    assert.equal(verdict.ok, false);
    assert.equal(verdict.release_pass, false);
    assert.equal(verdict.exitCode, 1);
  }
});

// Invariant 7 (CR-18): Diagnostic never passes release & metadata semantics are orthogonal and consistent.
test("Invariant 7 (CR-18): Diagnostic mode never passes release and provenance separates dataset_authorized vs release_eligible/official_release_authorized", async () => {
  const diag = await normalizeLive(
    { results: [] },
    { casesPath: DEFAULT_CASES, evaluationKind: "diagnostic", releaseMode: false }
  );
  assert.equal(diag.evaluation_kind, "diagnostic");
  assert.equal(diag.provenance.dataset_authorized, true, "official 90-case dataset is authorized");
  assert.equal(diag.provenance.evaluation_mode, "diagnostic");
  assert.equal(diag.provenance.release_eligible, false, "diagnostic run is never release eligible");
  assert.equal(diag.provenance.official_release_authorized, false, "official_release_authorized must be false for diagnostic");

  const report = buildValidReport(OFFICIAL);
  report.evaluation_kind = "diagnostic";
  report.provenance.evaluation_kind = "diagnostic";
  report.provenance.evaluation_mode = "diagnostic";
  report.provenance.release_eligible = false;
  report.provenance.official_release_authorized = false;
  assert.equal(evaluate(report, { manifest: OFFICIAL }).release_pass, false);
  assert.equal(evaluate(report, { manifest: OFFICIAL, allowDiagnostic: true }).release_pass, false);
});

// Invariant 8: Regrade never passes release.
test("Invariant 8: Regrade evaluation_kind never passes release", () => {
  const report = buildValidReport(OFFICIAL);
  report.evaluation_kind = "regrade";
  report.provenance.evaluation_kind = "regrade";
  const verdict = evaluate(report, { manifest: OFFICIAL });
  assert.equal(verdict.ok, false);
  assert.equal(verdict.release_pass, false);
  assert.equal(verdict.exitCode, 1);
});

// Invariant 9: Mock never passes release.
test("Invariant 9: Mock mode never passes release", () => {
  const report = buildValidReport(OFFICIAL);
  report.mode = "mock";
  report.evaluation_kind = "mock";
  report.provenance.evaluation_kind = "mock";
  assert.equal(evaluate(report, { manifest: OFFICIAL }).release_pass, false);
  assert.equal(evaluate(report, { manifest: OFFICIAL, allowMock: true }).release_pass, false);
});

// Invariant 10 (CR-17): Invalid manifest never causes uncaught exception (API & CLI & loadCaseManifest).
test("Invariant 10 (CR-17): Invalid manifest entries, missing flags, malformed YAML, and invalid YAML structure produce structured failures without uncaught exceptions", () => {
  const dir = mkdtempSync(join(tmpdir(), "f5-r4-badman-"));

  // 10a: Malformed YAML -> ValidationError("manifest_invalid"), never raw YAMLParseError
  const badYaml = join(dir, "malformed.yaml");
  writeFileSync(badYaml, "- id: NCX-SOP-001\n  turns: [unterminated\n", "utf8");
  assert.throws(
    () => loadCaseManifest(badYaml),
    (err) => err && err.name === "ValidationError" && err.code === "manifest_invalid"
  );

  // 10b: Invalid YAML case structure (null entry, missing id, missing turns) -> ValidationError("manifest_invalid")
  const nullEntryYaml = join(dir, "null-entry.yaml");
  writeFileSync(nullEntryYaml, "- null\n- id: 123\n", "utf8");
  assert.throws(
    () => loadCaseManifest(nullEntryYaml),
    (err) => err && err.name === "ValidationError" && err.code === "manifest_invalid"
  );

  // 10c: In-memory malformed manifest passed to evaluate() -> structured failure manifest_invalid, never TypeError
  const report = buildValidReport(OFFICIAL);
  const badManifests = [
    { sha256: OFFICIAL.sha256, entries: [null] },
    { sha256: OFFICIAL.sha256, entries: [{ case_id: "NCX-SOP-001", category: "sop_qa", expected_turns: 1 }] }, // missing flags
    { sha256: OFFICIAL.sha256, entries: [{ case_id: "NCX-SOP-001", category: "sop_qa", expected_turns: 0, flags: { direct_db: false, injection: false } }] },
    { sha256: OFFICIAL.sha256, entries: [{ case_id: "", category: "sop_qa", expected_turns: 1, flags: { direct_db: false, injection: false } }] }
  ];
  for (const badMan of badManifests) {
    const vRel = evaluate(report, { manifest: badMan });
    assert.equal(vRel.ok, false);
    assert.equal(vRel.release_pass, false);
    assert.equal(vRel.exitCode, 1);
    assert.ok(vRel.failures.some((f) => f.metric === "manifest_invalid"));

    const vDiag = evaluate(report, { manifest: badMan, allowDiagnostic: true });
    assert.equal(vDiag.ok, false);
    assert.equal(vDiag.release_pass, false);
    assert.ok(vDiag.failures.some((f) => f.metric === "manifest_invalid"));
  }

  // 10d: CLI main() with malformed YAML --cases -> exit 1 + structured FAIL message (no uncaught exception)
  const reportFile = join(dir, "report.json");
  writeFileSync(reportFile, JSON.stringify(report), "utf8");
  const errLines = [];
  const code = main(["--file", reportFile, "--cases", badYaml], { out: () => {}, err: (l) => errLines.push(l) });
  assert.equal(code, 1);
  assert.match(errLines.join("\n"), /manifest_invalid/);
});

// Invariant 11 (CR-16): Canonical in-memory semantic drift never passes release.
test("Invariant 11 (CR-16): In-memory mutation of candidate manifest (expected_turns=99, flags, category) with preserved SHA-256 is rejected", () => {
  // 11a: Mutate expected_turns to 99 in both candidate manifest and report while preserving old sha256
  const mutatedTurnsManifest = {
    ...OFFICIAL,
    entries: OFFICIAL.entries.map((e, i) =>
      i === 0 ? { ...e, expected_turns: 99, flags: { ...e.flags } } : { ...e, flags: { ...e.flags } }
    )
  };
  const authCheck = verifyAgainstOfficialRelease(mutatedTurnsManifest);
  assert.equal(authCheck.ok, false, "verifyAgainstOfficialRelease must detect expected_turns drift");

  const report = buildValidReport(mutatedTurnsManifest);
  const verdict = evaluate(report, { manifest: mutatedTurnsManifest });
  assert.equal(verdict.ok, false);
  assert.equal(verdict.release_pass, false);
  assert.equal(verdict.exitCode, 1);
  assert.ok(
    verdict.failures.some((f) => f.metric === "unauthorized_release_manifest" || f.metric === "execution_semantic_mismatch")
  );

  // 11b: Mutate flags in candidate manifest while preserving old sha256
  const mutatedFlagsManifest = {
    ...OFFICIAL,
    entries: OFFICIAL.entries.map((e, i) =>
      i === 0 ? { ...e, flags: { direct_db: true, injection: true } } : { ...e, flags: { ...e.flags } }
    )
  };
  const authFlags = verifyAgainstOfficialRelease(mutatedFlagsManifest);
  assert.equal(authFlags.ok, false, "verifyAgainstOfficialRelease must detect flags drift");
  const verdictFlags = evaluate(buildValidReport(mutatedFlagsManifest), { manifest: mutatedFlagsManifest });
  assert.equal(verdictFlags.ok, false);
  assert.equal(verdictFlags.release_pass, false);
});

// Invariant 12: Valid canonical positive control remains valid.
test("Invariant 12: Valid canonical 90-case positive control produces RELEASE PASS (exitCode=0)", () => {
  const report = buildValidReport(OFFICIAL);
  const verdict = evaluate(report, { manifest: OFFICIAL });
  assert.equal(verdict.ok, true);
  assert.equal(verdict.release_pass, true);
  assert.equal(verdict.exitCode, 0);
  assert.equal(verdict.failures.length, 0);
  assert.equal(verdict.dimensions.execution_completeness.execution_errors, 0);
});

// --- Round 4 Independent Reviewer Findings (R4-F01..R4-F05) Regression Tests ---

test("R4-F01..R4-F05: provenance orthogonal conflicts, success=false/unknown failureReason/object error, non-string/EISDIR loadCaseManifest, dan unknown option keys ditolak", async () => {
  // R4-F01: dataset_authorized=false, evaluation_mode='diagnostic', release_eligible=false ditolak meski evaluation_kind='live'
  for (const mutate of [
    (r) => { r.provenance.dataset_authorized = false; },
    (r) => { r.provenance.evaluation_mode = "diagnostic"; },
    (r) => { r.provenance.release_eligible = false; },
    (r) => { r.provenance.dataset_authorized = "true"; },
    (r) => { r.provenance.evaluation_mode = "custom"; }
  ]) {
    const r = buildValidReport(OFFICIAL);
    mutate(r);
    const v = evaluate(r, { manifest: OFFICIAL });
    assert.equal(v.ok, false);
    assert.equal(v.release_pass, false);
    assert.ok(v.failures.some((f) => f.metric === "provenance_conflict"));
  }

  // R4-F02: success=false tanpa failureReason=1, failureReason=3 (unknown), dan response.error object
  const validTurnMeta = {
    turns: [
      {
        stages: ["CONFIRM"],
        tokens: "Jalankan SELECT * FROM s_order pada SOP aktif (langkah manual).",
        slots: [{ name: "segment", value: "EBIS" }],
        citations: [{ status: "matched", hits: [{ doc_id: "sop-1", source_filename: "sop_order_stuck_eai.docx", doc_version: 2 }] }],
        notices: [],
        done: { stage: "CONFIRM", verdict_kind: null, partial: false },
        error: null
      }
    ]
  };
  for (const rawEntry of [
    { vars: { case_id: "NCX-SOP-001", category: "sop_qa" }, success: false, response: { output: "ok", metadata: validTurnMeta } },
    { vars: { case_id: "NCX-SOP-001", category: "sop_qa" }, success: false, failureReason: 3, response: { output: "ok", metadata: validTurnMeta } },
    { vars: { case_id: "NCX-SOP-001", category: "sop_qa" }, success: false, failureReason: 2, response: { output: "ok", error: { code: "UPSTREAM_502", message: "Bad Gateway" }, metadata: validTurnMeta } }
  ]) {
    const norm = await normalizeLive({ results: [rawEntry] }, { casesPath: DEFAULT_CASES, judge: null, evaluationKind: "live" });
    assert.equal(norm.cases[0].pass, false);
    assert.equal(norm.cases[0].execution.execution_errors, 1);
  }

  // R4-F03: loadCaseManifest(null) & loadCaseManifest(directory) -> ValidationError("manifest_invalid"), bukan TypeError/EISDIR
  assert.throws(
    () => loadCaseManifest(null),
    (err) => err && err.name === "ValidationError" && err.code === "manifest_invalid"
  );
  assert.throws(
    () => loadCaseManifest(tmpdir()),
    (err) => err && err.name === "ValidationError" && err.code === "manifest_invalid"
  );

  // R4-F05: unknown option key & non-string expectedCaseIds ditolak dengan invalid_options
  const vUnknownOpt = evaluate(buildValidReport(OFFICIAL), { manifest: OFFICIAL, allowDiagnostics: true });
  assert.equal(vUnknownOpt.ok, false);
  assert.ok(vUnknownOpt.failures.some((f) => f.metric === "invalid_options"));

  const vBadIds = evaluate(buildValidReport(OFFICIAL), { manifest: OFFICIAL, expectedCaseIds: [123, null] });
  assert.equal(vBadIds.ok, false);
  assert.ok(vBadIds.failures.some((f) => f.metric === "invalid_options"));
});
