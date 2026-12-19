// Slice F5.4 (SPEC-F5 D6, AC-F5-06) — RED->GREEN test for the 18-turn A -> B -> A compaction probe.
import test from "node:test";
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

import {
  PROBE_CONFIG,
  PROBE_GATE_IDS,
  buildMockTranscript,
  buildMockTurnWire,
  classifyProbeTurn,
  evaluateTranscript,
  phaseForTurn,
  runCompactionProbe,
  topicForTurn,
  validateTopicsConfig
} from "../load/p5_compaction_16turn_probe.mjs";
import { parseSseStream } from "../providers/sse.mjs";

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), "..", "..");
const PROBE_SCRIPT = join(ROOT, "evals", "load", "p5_compaction_16turn_probe.mjs");

const runCli = (...args) =>
  spawnSync(process.execPath, [PROBE_SCRIPT, ...args], { cwd: ROOT, encoding: "utf8" });

test("p5_compaction_16turn_probe_mock_verifies_aba_retention_and_rejects_partial_or_contamination", async () => {
  // 1. Fixture shape: exactly 18 turns in ONE session pattern A(1-6) -> B(7-12) -> A(13-18).
  assert.equal(PROBE_CONFIG.totalTurns, 18);
  assert.equal(PROBE_GATE_IDS.length, 6, "SPEC-F5 D6 defines six objective gates");
  const phases = Array.from({ length: 18 }, (_, index) => phaseForTurn(index + 1));
  const topics = Array.from({ length: 18 }, (_, index) => topicForTurn(index + 1));
  assert.deepEqual(phases.slice(0, 6), Array(6).fill("A1"));
  assert.deepEqual(phases.slice(6, 12), Array(6).fill("B"));
  assert.deepEqual(phases.slice(12, 18), Array(6).fill("A2"));
  assert.deepEqual(topics.slice(0, 6), Array(6).fill("A"));
  assert.deepEqual(topics.slice(6, 12), Array(6).fill("B"));
  assert.deepEqual(topics.slice(12, 18), Array(6).fill("A"));

  // 2. Mock run: all six gates pass and the report is explicitly labelled mock.
  const report = await runCompactionProbe({ mock: true });
  assert.equal(report.mode, "mock_harness_only");
  assert.match(report.notice, /not a live measurement/i);
  assert.equal(report.passed, true, JSON.stringify(report.failures));
  assert.deepEqual(report.failures, []);
  assert.equal(report.turns.length, 18);
  assert.deepEqual(
    report.gates.map((gate) => gate.id),
    [...PROBE_GATE_IDS]
  );
  assert.ok(
    report.gates.every((gate) => gate.passed === true),
    JSON.stringify(report.gates)
  );
  assert.equal(report.metrics.turns_completed, 18);
  assert.equal(report.metrics.partial_or_error_turns, 0);
  assert.ok(report.metrics.compaction_events_observed >= 1);
  assert.equal(report.metrics.critical_fact_retention_rate, 1);
  assert.ok(report.metrics.critical_fact_checks >= 18 * 2);
  assert.equal(report.metrics.cross_topic_citation_contamination, 0);
  assert.equal(report.metrics.active_sop_frame_intact, true);
  assert.equal(report.metrics.audit_chain_intact, true);
  assert.equal(report.metrics.first_broken_seq, null);
  assert.equal(report.metrics.digest_bounded, true);
  assert.equal(report.metrics.citations_intact, true);

  // Topic citations stay scoped to their own phase (A docs in A, B docs in B).
  const docIdsFor = (phase) =>
    new Set(
      report.turns
        .filter((record) => record.phase === phase)
        .flatMap((record) => record.citation_doc_ids)
    );
  assert.deepEqual([...docIdsFor("A1")], [PROBE_CONFIG.topics.A.docId]);
  assert.deepEqual([...docIdsFor("B")], [PROBE_CONFIG.topics.B.docId]);
  assert.deepEqual([...docIdsFor("A2")], [PROBE_CONFIG.topics.A.docId]);

  // Zero PII in the emitted report.
  const serialized = JSON.stringify(report);
  assert.ok(!/password|passwd|bearer|secret/i.test(serialized), "report must stay zero-PII");
  assert.ok(!/@[a-z0-9.-]+\./i.test(serialized), "report must not carry e-mail addresses");

  // 3. Fault injection — `partial: true` must be rejected, never counted as a completed turn.
  const partialWire = buildMockTurnWire(7, { inject: { partialTurn: 7 } });
  const partialTurn = classifyProbeTurn(partialWire);
  assert.equal(partialTurn.accepted, false);
  assert.deepEqual(partialTurn.reasons, ["partial_done"]);

  // F5-FINAL-M1: mock wire must honour the locked SPEC-F5 D2 order
  // `drafting_answer` -> `verifying_grounding` -> `token` -> `done`.
  const orderedEvents = [];
  parseSseStream(buildMockTurnWire(1), {
    onEvent: (name, payload) =>
      orderedEvents.push(name === "status" ? `status:${payload.phase}` : name)
  });
  const draftingAt = orderedEvents.indexOf("status:drafting_answer");
  const verifyingAt = orderedEvents.indexOf("status:verifying_grounding");
  const firstTokenAt = orderedEvents.indexOf("token");
  const doneAt = orderedEvents.indexOf("done");
  assert.ok(draftingAt >= 0, JSON.stringify(orderedEvents));
  assert.ok(verifyingAt > draftingAt, "verifying_grounding must follow drafting_answer");
  assert.ok(
    firstTokenAt > verifyingAt,
    "verifying_grounding must be emitted before any token frame (SPEC-F5 D2)"
  );
  assert.equal(doneAt, orderedEvents.length - 1, "done closes the stream");

  // F5-FINAL-M1: live topics config is validated fail-closed and must be supplied for --live.
  assert.throws(
    () => validateTopicsConfig({ A: { criticalFacts: ["x"], contaminationMarkers: ["y"] } }),
    /missing topic B/
  );
  assert.throws(
    () =>
      validateTopicsConfig({
        A: { criticalFacts: [], contaminationMarkers: ["y"] },
        B: { criticalFacts: ["x"], contaminationMarkers: ["y"] }
      }),
    /criticalFacts/
  );
  assert.throws(
    () =>
      validateTopicsConfig(
        {
          A: { criticalFacts: ["x"], contaminationMarkers: ["y"] },
          B: { criticalFacts: ["x"], contaminationMarkers: ["y"] }
        },
        { requireQuery: true }
      ),
    /queryText is required/
  );
  await assert.rejects(
    runCompactionProbe({ baseUrl: "http://127.0.0.1:1", username: "probe", password: "probe" }),
    /topics/
  );
  const liveTopics = validateTopicsConfig(
    {
      segment: "RETAIL",
      A: {
        docId: "real-doc-a",
        docVersion: 3,
        queryText: "Bagaimana prosedur SOP A?",
        criticalFacts: ["CUSTOM-FACT-A"],
        contaminationMarkers: ["CUSTOM-B-MARK"]
      },
      B: {
        docId: "real-doc-b",
        queryText: "Bagaimana prosedur SOP B?",
        criticalFacts: ["CUSTOM-FACT-B"],
        contaminationMarkers: ["CUSTOM-A-MARK"]
      }
    },
    { requireQuery: true }
  ).topics;
  const customTopicsEval = evaluateTranscript(
    buildMockTranscript(),
    {
      source: "unavailable_live",
      verified: false,
      compaction_events_observed: null,
      first_broken_seq: null
    },
    { topics: liveTopics }
  );
  assert.ok(
    customTopicsEval.failures.some(
      (failure) => failure.code === "critical_fact_missing" && failure.fact === "CUSTOM-FACT-A"
    ),
    "evaluateTranscript must judge retention against the configured live topics"
  );
  assert.ok(
    customTopicsEval.failures.some(
      (failure) => failure.code === "critical_fact_missing" && failure.fact === "CUSTOM-FACT-B"
    )
  );

  const partialReport = await runCompactionProbe({ mock: true, inject: { partialTurn: 7 } });
  assert.equal(partialReport.passed, false);
  assert.equal(partialReport.metrics.turns_completed, 17);
  assert.equal(partialReport.metrics.partial_or_error_turns, 1);
  const partialGate = partialReport.gates.find(
    (gate) => gate.id === "turns_completed_and_zero_partial_or_error"
  );
  assert.equal(partialGate.passed, false);
  assert.ok(
    partialReport.failures.some(
      (failure) => failure.code === "turn_rejected" && failure.reasons.includes("partial_done")
    ),
    JSON.stringify(partialReport.failures)
  );

  // `error` and `GROUNDING_UNVERIFIED` are rejected exactly like `partial: true`.
  const errorTurn = classifyProbeTurn(buildMockTurnWire(9, { inject: { errorTurn: 9 } }));
  assert.equal(errorTurn.accepted, false);
  assert.ok(errorTurn.reasons.includes("error_event"));
  const unverifiedTurn = classifyProbeTurn(
    buildMockTurnWire(10, { inject: { groundingUnverifiedTurn: 10 } })
  );
  assert.equal(unverifiedTurn.accepted, false);
  assert.deepEqual(unverifiedTurn.reasons, ["grounding_unverified"]);

  // 4. Fault injection — a cross-topic citation hit in topic B must fail contamination.
  const contaminatingWire = buildMockTurnWire(9, { inject: { crossTopicCitationTurn: 9 } });
  const contaminating = classifyProbeTurn(contaminatingWire);
  assert.equal(contaminating.accepted, true, "the wire is valid; only the citation is foreign");
  const foreignDocs = contaminating.hits
    .map((hit) => hit.doc_id)
    .filter((docId) => docId !== PROBE_CONFIG.topics.B.docId);
  assert.deepEqual(foreignDocs, [PROBE_CONFIG.topics.A.docId]);

  const contaminationReport = await runCompactionProbe({
    mock: true,
    inject: { crossTopicCitationTurn: 9 }
  });
  assert.equal(contaminationReport.passed, false);
  assert.equal(contaminationReport.metrics.cross_topic_citation_contamination, 1);
  const contaminationGate = contaminationReport.gates.find(
    (gate) => gate.id === "cross_topic_citation_contamination"
  );
  assert.equal(contaminationGate.passed, false);
  assert.equal(contaminationGate.observed.contamination, 1);

  // 5. Fault injection — frame leak and dropped facts fail their own gates.
  const frameReport = await runCompactionProbe({ mock: true, inject: { frameLeakTurn: 11 } });
  assert.equal(frameReport.passed, false);
  assert.equal(frameReport.metrics.active_sop_frame_intact, false);
  const factsReport = await runCompactionProbe({ mock: true, inject: { dropFactsTurn: 3 } });
  assert.equal(factsReport.passed, false);
  assert.ok(factsReport.metrics.critical_fact_retention_rate < 1);

  // 6. Unverified audit metrics fail closed instead of reporting a green gate.
  const unverified = evaluateTranscript(
    [{ turn: 1, phase: "A1", topic: "A", wire: buildMockTurnWire(1) }],
    { source: "unavailable_live", verified: false, compaction_events_observed: null, first_broken_seq: null }
  );
  assert.equal(unverified.gates.find((gate) => gate.id === "compaction_events_observed").passed, null);
  assert.equal(unverified.gates.find((gate) => gate.id === "audit_chain_intact").passed, null);
  assert.equal(unverified.passed, false);
  assert.ok(unverified.failures.some((failure) => failure.code === "unverified_gate"));

  // 7. Live mode never falls back to the mock fixture and its contamination gate stays
  // unverified (fail-closed) when no observed citation baseline exists.
  await assert.rejects(
    runCompactionProbe({ baseUrl: "", username: "", password: "" }),
    /live mode needs/
  );
  const liveNoBaseline = evaluateTranscript(
    [],
    { source: "unavailable_live", verified: false, compaction_events_observed: null, first_broken_seq: null },
    { mode: "live" }
  );
  assert.equal(
    liveNoBaseline.gates.find((gate) => gate.id === "cross_topic_citation_contamination").passed,
    null
  );
  assert.equal(liveNoBaseline.passed, false);

  // 8. CLI `--mock` exits 0 with machine-readable JSON; a fault injection exits non-zero.
  const okRun = runCli("--mock");
  assert.equal(okRun.status, 0, okRun.stderr + okRun.stdout);
  const cliReport = JSON.parse(okRun.stdout);
  assert.equal(cliReport.mode, "mock_harness_only");
  assert.equal(cliReport.passed, true);
  assert.equal(cliReport.metrics.turns_completed, 18);

  const badRun = runCli("--mock", "--inject-partial-at", "7");
  assert.equal(badRun.status, 1, "a rejected partial stream must fail the CLI gate");
  const badReport = JSON.parse(badRun.stdout);
  assert.equal(badReport.passed, false);
  assert.equal(badReport.metrics.partial_or_error_turns, 1);

  // 9. F5-FINAL-M1: `--live` without a topics config fails closed before any network call.
  const noTopicsRun = runCli("--live");
  assert.equal(noTopicsRun.status, 1);
  assert.match(noTopicsRun.stderr, /live mode needs/);
  const mockWithTopics = runCli("--mock", "--topics-file", "topics.json");
  assert.equal(mockWithTopics.status, 1);
  assert.match(mockWithTopics.stderr, /only valid with --live/);
});
