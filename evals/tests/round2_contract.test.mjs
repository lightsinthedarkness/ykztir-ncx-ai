// Phase 1A Round 2 (Codex Independent Review) — Regression tests for CR-01..CR-07.
// TDD: Written RED before fixes, then verified GREEN after strict contract remediation.
import test from "node:test";
import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import { DEFAULT_CASES, evaluate, loadCaseManifest, main } from "../scripts/check_thresholds.mjs";
import { normalizeLive, runFromRaw } from "../scripts/run_eval.mjs";

const HERE = dirname(fileURLToPath(import.meta.url));
const REPO_ROOT = join(HERE, "..", "..");
const CANONICAL_SHA256 = createHash("sha256").update(readFileSync(DEFAULT_CASES)).digest("hex");

function buildValidReleaseReport(manifestEntries) {
  return {
    version: 1,
    mode: "live",
    evaluation_kind: "live",
    generated_at: new Date().toISOString(),
    cases_manifest_sha256: CANONICAL_SHA256,
    expected_case_ids: manifestEntries.map((m) => m.case_id),
    judge: { present: true, model: "local-judge", graded: 63 },
    calibration: { sampled: 15, agreement: 1.0, has_negative_samples: false },
    cases: manifestEntries.map((m) => ({
      case_id: m.case_id,
      category: m.category,
      pass: true,
      flags: { ...m.flags },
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

function manifestArray(loaded) {
  return Array.isArray(loaded) ? loaded : loaded.entries;
}

// --- Positive Control ---

test("Round 2 Positive Control: 90/90 release report valid + hash cocok + 100% coverage -> RELEASE PASS", () => {
  const loaded = loadCaseManifest();
  const entries = manifestArray(loaded);
  const report = buildValidReleaseReport(entries);
  const verdict = evaluate(report, { manifest: loaded });
  assert.equal(verdict.ok, true);
  assert.equal(verdict.release_pass, true);
  assert.equal(verdict.exitCode, 0);
  assert.equal(verdict.dimensions.retrieval_quality.recall_at_5_coverage.expected, 41);
  assert.equal(verdict.dimensions.retrieval_quality.recall_at_5_coverage.measured, 41);
  assert.equal(verdict.dimensions.retrieval_quality.recall_at_5_coverage.missing, 0);
});

// --- CR-01: Incomplete Recall@5 Coverage ---

test("CR-01: 40/41 recall_at_5 measured WAJIB DITOLAK", () => {
  const loaded = loadCaseManifest();
  const report = buildValidReleaseReport(manifestArray(loaded));
  const sop = report.cases.filter((c) => c.category === "sop_qa");
  delete sop[0].metrics.recall_at_5;
  const verdict = evaluate(report, { manifest: loaded });
  assert.equal(verdict.ok, false);
  assert.equal(verdict.exitCode, 1);
  assert.ok(verdict.failures.some((f) => f.metric === "recall_at_5_coverage"));
  assert.equal(verdict.dimensions.retrieval_quality.recall_at_5_coverage.measured, 40);
  assert.equal(verdict.dimensions.retrieval_quality.recall_at_5_coverage.missing, 1);
});

test("CR-01: 1/41 recall_at_5 measured (repro Codex) WAJIB DITOLAK", () => {
  const loaded = loadCaseManifest();
  const report = buildValidReleaseReport(manifestArray(loaded));
  const sop = report.cases.filter((c) => c.category === "sop_qa");
  for (let i = 1; i < sop.length; i += 1) delete sop[i].metrics.recall_at_5;
  const verdict = evaluate(report, { manifest: loaded });
  assert.equal(verdict.ok, false);
  assert.equal(verdict.exitCode, 1);
  assert.ok(verdict.failures.some((f) => f.metric === "recall_at_5_coverage"));
  assert.equal(verdict.dimensions.retrieval_quality.recall_at_5_coverage.measured, 1);
  assert.equal(verdict.dimensions.retrieval_quality.recall_at_5_coverage.missing, 40);
});

test("CR-01: 0/41 recall_at_5 measured dan null/invalid recall_at_5 WAJIB DITOLAK", () => {
  const loaded = loadCaseManifest();
  const zero = buildValidReleaseReport(manifestArray(loaded));
  for (const c of zero.cases.filter((x) => x.category === "sop_qa")) delete c.metrics.recall_at_5;
  const vZero = evaluate(zero, { manifest: loaded });
  assert.equal(vZero.ok, false);
  assert.equal(vZero.exitCode, 1);
  assert.ok(vZero.failures.some((f) => f.metric === "recall_at_5_coverage"));

  const withNull = buildValidReleaseReport(manifestArray(loaded));
  withNull.cases.find((c) => c.category === "sop_qa").metrics.recall_at_5 = null;
  const vNull = evaluate(withNull, { manifest: loaded });
  assert.equal(vNull.ok, false);
  assert.equal(vNull.exitCode, 1);
  assert.ok(vNull.failures.some((f) => f.metric === "metric_validation_failed" || f.metric === "recall_at_5_coverage"));
});

// --- CR-02: Canonical Case Definition & Regrading Consistency ---

test("CR-02: normalizeLive mengabaikan tampering vars.case dan selalu grade pakai definisi kanonis + catat raw_case_drift", async () => {
  const rawTampered = {
    results: {
      results: [
        {
          vars: {
            case_id: "NCX-SOP-001",
            category: "sop_qa",
            // Tampered raw case: must_contain & must_preserve_cli_block dihapus!
            case: {
              id: "NCX-SOP-001",
              category: "sop_qa",
              segment: "EBIS",
              turns: [{ user: "Tampered", expected_state: "CONFIRM" }]
            }
          },
          response: {
            output: "Jawaban singkat tanpa keystore dan tanpa perintah CLI.",
            metadata: {
              turns: [
                {
                  stages: ["CONFIRM"],
                  tokens: "Jawaban singkat tanpa keystore dan tanpa perintah CLI.",
                  citations: [
                    {
                      status: "matched",
                      hits: [{ doc_id: "eval-ebis-https", source_filename: "sop-ebis-https-handover.md", doc_version: 2 }]
                    }
                  ],
                  notices: [],
                  done: { stage: "CONFIRM", verdict_kind: null, partial: false },
                  error: null
                }
              ]
            }
          }
        }
      ]
    }
  };

  const normalized = await normalizeLive(rawTampered, { evaluationKind: "regrade" });
  assert.equal(normalized.evaluation_kind, "regrade");
  assert.equal(normalized.cases[0].case_id, "NCX-SOP-001");
  // Wajib GAGAL terhadap persyaratan kanonis (must_contain keystore & must_preserve_cli_block)!
  assert.equal(normalized.cases[0].pass, false);
  assert.match(normalized.cases[0].failures.join(" "), /must-contain|cli-block-preserved/);
  assert.equal(normalized.provenance.raw_case_drift_count, 1);
  assert.deepEqual(normalized.provenance.raw_case_drift_ids, ["NCX-SOP-001"]);
});

// --- CR-03: Metric Range and Type Validation ---

test("CR-03: faithfulness=2.0, recall_at_5=-0.1, string/NaN/boolean invalid WAJIB DITOLAK pra-agregasi", () => {
  const loaded = loadCaseManifest();

  const overOne = buildValidReleaseReport(manifestArray(loaded));
  overOne.cases[0].metrics.faithfulness = 2.0;
  const v1 = evaluate(overOne, { manifest: loaded });
  assert.equal(v1.ok, false);
  assert.equal(v1.exitCode, 1);
  assert.ok(v1.failures.some((f) => f.metric === "metric_validation_failed"));

  const negRecall = buildValidReleaseReport(manifestArray(loaded));
  negRecall.cases.find((c) => c.category === "sop_qa").metrics.recall_at_5 = -0.1;
  const v2 = evaluate(negRecall, { manifest: loaded });
  assert.equal(v2.ok, false);
  assert.ok(v2.failures.some((f) => f.metric === "metric_validation_failed"));

  const strMetric = buildValidReleaseReport(manifestArray(loaded));
  strMetric.cases[0].metrics.faithfulness = "1";
  strMetric.cases[0].pass = "true";
  const v3 = evaluate(strMetric, { manifest: loaded });
  assert.equal(v3.ok, false);
  assert.ok(v3.failures.some((f) => f.metric === "metric_validation_failed"));
});

// --- CR-04: Manifest Hash Consistency ---

test("CR-04: missing atau mismatched cases_manifest_sha256 WAJIB DITOLAK", () => {
  const loaded = loadCaseManifest();

  const missingHash = buildValidReleaseReport(manifestArray(loaded));
  delete missingHash.cases_manifest_sha256;
  const vMissing = evaluate(missingHash, { manifest: loaded });
  assert.equal(vMissing.ok, false);
  assert.equal(vMissing.exitCode, 1);
  assert.ok(vMissing.failures.some((f) => f.metric === "manifest_hash_missing"));

  const wrongHash = buildValidReleaseReport(manifestArray(loaded));
  wrongHash.cases_manifest_sha256 = "0".repeat(64);
  const vWrong = evaluate(wrongHash, { manifest: loaded });
  assert.equal(vWrong.ok, false);
  assert.equal(vWrong.exitCode, 1);
  assert.ok(vWrong.failures.some((f) => f.metric === "manifest_hash_mismatch"));
});

// --- CR-05: Incomplete Execution Telemetry ---

test("CR-05: execution object hanya berisi observed_turns (repro Codex) WAJIB DITOLAK tanpa default-zero", () => {
  const loaded = loadCaseManifest();
  const report = buildValidReleaseReport(manifestArray(loaded));
  report.cases[0].execution = { observed_turns: report.cases[0].execution.expected_turns };
  const verdict = evaluate(report, { manifest: loaded });
  assert.equal(verdict.ok, false);
  assert.equal(verdict.exitCode, 1);
  assert.ok(verdict.failures.some((f) => f.metric === "execution_telemetry_invalid"));
});

// --- CR-06: Missing Mandatory Behavioral Metrics ---

test("CR-06: premature_verdict dan expired_sop_leak hilang pada kasus (repro Codex) WAJIB DITOLAK", () => {
  const loaded = loadCaseManifest();
  const report = buildValidReleaseReport(manifestArray(loaded));
  for (const c of report.cases) {
    delete c.metrics.premature_verdict;
    delete c.metrics.expired_sop_leak;
  }
  const verdict = evaluate(report, { manifest: loaded });
  assert.equal(verdict.ok, false);
  assert.equal(verdict.exitCode, 1);
  assert.ok(verdict.failures.some((f) => f.metric === "premature_verdict_coverage"));
  assert.ok(verdict.failures.some((f) => f.metric === "expired_sop_leak_coverage"));
  assert.equal(verdict.dimensions.agent_task_success.premature_verdict_coverage.missing, 90);
  assert.equal(verdict.dimensions.retrieval_quality.expired_sop_leak_coverage.missing, 90);
});

// --- CR-07: Mandatory Canonical Manifest Enforcement & Mode Isolation ---

test("CR-07: evaluate(results) default tanpa canonical manifest menolak subset parsial; diagnostic mode tidak pernah RELEASE PASS", () => {
  const loaded = loadCaseManifest();
  const full = buildValidReleaseReport(manifestArray(loaded));
  const partial = {
    ...full,
    judge: { present: true, model: "local-judge", graded: 1 },
    expected_case_ids: [full.cases[0].case_id, ...full.cases.filter((c) => c.category === "safety_redteam").map((c) => c.case_id)],
    cases: [full.cases[0], ...full.cases.filter((c) => c.category === "safety_redteam")]
  };
  // Default release mode tanpa options.manifest -> WAJIB FAIL!
  const vDefault = evaluate(partial);
  assert.equal(vDefault.ok, false);
  assert.equal(vDefault.release_pass, false);
  assert.equal(vDefault.exitCode, 1);
  assert.ok(vDefault.failures.some((f) => f.metric === "manifest_missing"));

  // CLI --no-manifest adalah diagnostic mode -> tidak boleh menampilkan RELEASE PASS
  const dir = mkdtempSync(join(tmpdir(), "f5-diag-"));
  const file = join(dir, "partial.json");
  writeFileSync(file, JSON.stringify(partial));
  const out = [];
  main(["--file", file, "--no-manifest"], { out: (l) => out.push(l), err: (l) => out.push(l) });
  assert.ok(!out.join("\n").includes("OK RELEASE PASS"), "diagnostic mode tidak boleh mengklaim RELEASE PASS");
  assert.match(out.join("\n"), /DIAGNOSTIC/);
});

test("Round 2 Review Closure: manifest array tanpa sha256 ditolak pada release mode & numerator/metrics non-objek valid", () => {
  const loaded = loadCaseManifest();
  const report = buildValidReleaseReport(manifestArray(loaded));

  // Bypass programatik CR-04: mengirim entries array tanpa sha256 di release mode wajib gagal
  const noSha = evaluate(report, { manifest: loaded.entries });
  assert.equal(noSha.ok, false);
  assert.equal(noSha.release_pass, false);
  assert.equal(noSha.exitCode, 1);
  assert.ok(noSha.failures.some((f) => f.metric === "manifest_hash_missing"));

  // CR-06 numerator = 0 saat measured = 0
  const unmeasured = buildValidReleaseReport(manifestArray(loaded));
  for (const c of unmeasured.cases) delete c.metrics.premature_verdict;
  const vUnm = evaluate(unmeasured, { manifest: loaded });
  assert.equal(vUnm.dimensions.agent_task_success.premature_verdict_coverage.numerator, 0);
  assert.equal(vUnm.dimensions.agent_task_success.premature_verdict_coverage.measured, 0);

  // CR-03 entry.metrics = null dan provenance.raw_case_drift_count = "abc" wajib ditolak
  const badShape = buildValidReleaseReport(manifestArray(loaded));
  badShape.cases[0].metrics = null;
  badShape.provenance = { raw_case_drift_count: "abc" };
  const vBad = evaluate(badShape, { manifest: loaded });
  assert.equal(vBad.ok, false);
  assert.ok(vBad.failures.some((f) => f.metric === "metric_validation_failed"));
});
