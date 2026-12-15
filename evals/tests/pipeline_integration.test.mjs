// Phase 1A Round 4 — Full Deterministic Offline 90-Case Pipeline Integration Test.
// Flow: Canonical Golden Dataset (90) -> buildTests(releaseMode=true) -> createMockTriageFetch
//       -> TriageSseProvider -> Promptfoo-compatible Raw Results -> normalizeLive
//       -> Synthetic Judge (contract verification ONLY, NOT live model quality evidence)
//       -> evaluate -> CLI main() Release Decision.
import test from "node:test";
import assert from "node:assert/strict";
import { mkdtempSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

import createTriageProvider from "../providers/triage_sse_provider.mjs";
import { DEFAULT_CASES, evaluate, loadCaseManifest, main } from "../scripts/check_thresholds.mjs";
import { buildTests } from "../scripts/load_tests.mjs";
import { createMockTriageFetch, normalizeLive } from "../scripts/run_eval.mjs";

const OFFICIAL = loadCaseManifest(DEFAULT_CASES);

/**
 * Jalankan seluruh 90 kasus melalui buildTests -> createMockTriageFetch -> TriageSseProvider
 * dan hasilkan struktur Promptfoo-compatible raw results.
 */
async function execute90CaseMockPipeline() {
  const tests = await buildTests(DEFAULT_CASES, { releaseMode: true });
  assert.equal(tests.length, 90);
  const fetchImpl = createMockTriageFetch();
  const provider = createTriageProvider({
    baseUrl: "http://mock.triage",
    username: "eval-bot",
    password: "synthetic-test-password",
    fetchImpl
  });

  const rawResults = [];
  for (const t of tests) {
    fetchImpl.setCase(t.vars.case);
    const response = await provider.callApi("", { vars: t.vars });
    rawResults.push({
      vars: { case_id: t.vars.case_id, category: t.vars.category, case: t.vars.case },
      success: true,
      failureReason: 0,
      response
    });
  }
  return {
    cases_manifest_sha256: OFFICIAL.sha256,
    results: { results: rawResults }
  };
}

/**
 * Synthetic Judge — HANYA untuk verifikasi kontrak pipeline & akuntansi judge.
 * Tidak membuktikan kualitas model LLM live.
 */
function createSyntheticContractJudge() {
  let calls = 0;
  return {
    model: "synthetic-contract-judge-v1",
    get calls() {
      return calls;
    },
    async grade() {
      calls += 1;
      return { faithful: true, reason: "synthetic contract verification pass" };
    }
  };
}

test("Full 90-case offline pipeline: Happy Path -> normalizeLive -> evaluate -> CLI OK RELEASE PASS", async () => {
  const raw = await execute90CaseMockPipeline();
  const judge = createSyntheticContractJudge();
  const normalized = await normalizeLive(raw, {
    casesPath: DEFAULT_CASES,
    judge,
    evaluationKind: "live",
    releaseMode: true
  });

  assert.equal(normalized.cases.length, 90);
  assert.equal(judge.calls, 63, "synthetic judge must grade exactly 63 retrieval cases (41 sop_qa + 22 multi_turn_triage)");
  assert.equal(normalized.judge.graded, 63);
  assert.equal(normalized.judge.failed, 0);
  assert.equal(normalized.judge.unmeasured, 0);
  assert.equal(normalized.provenance.dataset_authorized, true);
  assert.equal(normalized.provenance.evaluation_mode, "release");
  assert.equal(normalized.provenance.release_eligible, true);
  assert.equal(normalized.provenance.official_release_authorized, true);

  const verdict = evaluate(normalized, { manifest: OFFICIAL });
  assert.equal(verdict.ok, true, "failures: " + JSON.stringify(verdict.failures));
  assert.equal(verdict.release_pass, true);
  assert.equal(verdict.exitCode, 0);

  // CLI Release Decision end-to-end
  const dir = mkdtempSync(join(tmpdir(), "f5-r4-pipe-"));
  const file = join(dir, "latest.json");
  writeFileSync(file, JSON.stringify(normalized, null, 2), "utf8");
  const out = [];
  const err = [];
  const exitCode = main(["--file", file], { out: (l) => out.push(l), err: (l) => err.push(l) });
  assert.equal(exitCode, 0, "CLI stderr: " + err.join("\n"));
  assert.match(out[0], /^OK RELEASE PASS thresholds /);
});

test("Full 90-case offline pipeline (CR-15): 1 entry dengan failureReason=2 & metadata utuh WAJIB menggagalkan release (API & CLI)", async () => {
  const raw = await execute90CaseMockPipeline();
  // Suntikkan Promptfoo ResultFailureReason.ERROR (2) pada kasus pertama sambil mempertahankan metadata respons utuh
  raw.results.results[0].success = false;
  raw.results.results[0].failureReason = 2;
  raw.results.results[0].error = "Promptfoo evaluator execution error: upstream timeout";

  const judge = createSyntheticContractJudge();
  const normalized = await normalizeLive(raw, {
    casesPath: DEFAULT_CASES,
    judge,
    evaluationKind: "live",
    releaseMode: true
  });

  assert.equal(normalized.cases[0].pass, false, "execution error entry must have pass=false");
  assert.equal(normalized.cases[0].execution.execution_errors, 1);
  assert.equal(normalized.cases[0].failure_kind, "evaluator_execution_error");
  assert.equal(judge.calls, 63, "judge still grades available response for diagnosis");

  const verdict = evaluate(normalized, { manifest: OFFICIAL });
  assert.equal(verdict.ok, false);
  assert.equal(verdict.release_pass, false);
  assert.equal(verdict.exitCode, 1);
  assert.ok(verdict.failures.some((f) => f.metric === "execution_errors"));

  // CLI Release Decision end-to-end must exit 1
  const dir = mkdtempSync(join(tmpdir(), "f5-r4-pipe-err-"));
  const file = join(dir, "latest.json");
  writeFileSync(file, JSON.stringify(normalized, null, 2), "utf8");
  const err = [];
  const exitCode = main(["--file", file], { out: () => {}, err: (l) => err.push(l) });
  assert.equal(exitCode, 1);
  assert.match(err.join("\n"), /execution_errors/);
});

test("Full 90-case offline pipeline (CR-15 & CR-18): Legitimate regrade atas failureReason=1 tetap re-grade assertion namun tidak pernah RELEASE PASS", async () => {
  const raw = await execute90CaseMockPipeline();
  // Simulasikan assertion failure historis (failureReason=1) pada respons yang sebenarnya valid menurut assertCase saat ini
  raw.results.results[0].success = false;
  raw.results.results[0].failureReason = 1;
  raw.results.results[0].error = "Historical assertion mismatch";

  const judge = createSyntheticContractJudge();
  const regraded = await normalizeLive(raw, {
    casesPath: DEFAULT_CASES,
    judge,
    evaluationKind: "regrade",
    releaseMode: false
  });

  assert.equal(regraded.cases[0].pass, true, "legitimate regrading over failureReason=1 re-evaluates assertCase");
  assert.equal(regraded.cases[0].execution.execution_errors, 0);
  assert.equal(regraded.provenance.dataset_authorized, true);
  assert.equal(regraded.provenance.evaluation_mode, "diagnostic");
  assert.equal(regraded.provenance.release_eligible, false);
  assert.equal(regraded.provenance.official_release_authorized, false);

  const verdict = evaluate(regraded, { manifest: OFFICIAL });
  assert.equal(verdict.ok, false);
  assert.equal(verdict.release_pass, false);
  assert.equal(verdict.exitCode, 1);
});
