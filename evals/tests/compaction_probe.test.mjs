// Slice F5.4 (SPEC-F5 D6, AC-F5-06) — RED->GREEN test for the 18-turn A -> B -> A compaction probe.
import test from "node:test";
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { once } from "node:events";
import { createServer } from "node:http";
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

// Script exceptional responses by endpoint and attempt. A gap uses the normal response.
async function runLiveStub(script = {}, topicA = {}) {
  const calls = {};
  let turn = 0;
  const server = createServer(async (req, res) => {
    const path = req.url.split("?")[0].replace(/^\/api\/v1\//, "");
    const requests = (calls[path] ??= []);
    let raw = "";
    for await (const chunk of req) raw += chunk;
    const body = raw ? JSON.parse(raw) : null;
    requests.push({ method: req.method, auth: req.headers.authorization, body });
    const override = script[path]?.[requests.length - 1];
    if (override === "disconnect") return res.destroy();
    const send = (status, data = {}) => {
      res.writeHead(status);
      res.end(typeof data === "string" ? data : JSON.stringify(data));
    };
    if (override) return send(...override);
    switch (path) {
      case "auth/login":
        return send(200, { access_token: body.username, refresh_token: body.username + "-r" });
      case "auth/refresh":
        return send(200, { access_token: body.refresh_token, refresh_token: body.refresh_token + "-r" });
      case "sessions":
        return send(201, { session_id: "probe" });
      case "sessions/probe/messages":
        return send(200, buildMockTurnWire(++turn));
      case "admin/audit/verify":
        return send(200, { checked: turn ? 11 : 10, first_broken_seq: null });
      case "admin/audit":
        return send(200, { items: [{ seq: 11, event_type: "CONTEXT_COMPACTED" }] });
      case "sessions/probe/close":
      case "auth/logout":
        return send(204);
      default:
        return send(404);
    }
  });
  server.listen(0, "127.0.0.1");
  try {
    await once(server, "listening");
    const report = await runCompactionProbe({
      baseUrl: `http://127.0.0.1:${server.address().port}`,
      username: "user", password: "fixture", adminUsername: "admin", adminPassword: "fixture",
      topics: {
        A: { ...PROBE_CONFIG.topics.A, queryText: "Topic A", ...topicA },
        B: { ...PROBE_CONFIG.topics.B, queryText: "Topic B" }
      }
    });
    return { report, calls };
  } finally {
    await new Promise((resolve) => server.close(resolve));
  }
}

test("live probe retries create, message, close and logout with the latest user pair", async () => {
  const { report, calls } = await runLiveStub({
    sessions: [[401]],
    "sessions/probe/messages": [[401]],
    "sessions/probe/close": [[401]],
    "auth/logout": [[401]]
  });
  assert.equal(report.passed, true);
  assert.equal(report.metrics.turns_completed, 18);
  assert.equal(calls["auth/login"].length, 2);
  assert.deepEqual(calls["auth/refresh"].map(({ method, body }) => [method, body.refresh_token]), [
    ["POST", "user-r"], ["POST", "user-r-r"], ["POST", "user-r-r-r"], ["POST", "user-r-r-r-r"]
  ]);
  assert.equal(calls.sessions[1].auth, "Bearer user-r");
  const messages = calls["sessions/probe/messages"];
  assert.equal(messages.length, 19);
  assert.deepEqual(messages[1].body, messages[0].body);
  assert.equal(messages[1].auth, "Bearer user-r-r");
  assert.equal(calls["sessions/probe/close"][1].auth, "Bearer user-r-r-r");
  assert.deepEqual(calls["auth/logout"][1], {
    method: "POST", auth: "Bearer user-r-r-r-r", body: { refresh_token: "user-r-r-r-r-r" }
  });
  assert.equal(calls["auth/logout"][2].auth, "Bearer admin");
  assert.doesNotMatch(JSON.stringify(report), /user-r|admin-r|fixture|bearer|access_token|refresh_token/i);
});

test("live probe refreshes from response expiry and retains an omitted refresh token", async () => {
  const { calls, report } = await runLiveStub({
    "auth/login": [[200, { access_token: "initial", refresh_token: "user-r", expires_in: 1 }]],
    "auth/refresh": [
      [200, { access_token: "short", expires_at: new Date(0).toISOString() }],
      [200, { access_token: "current" }]
    ]
  });
  assert.equal(report.passed, true);
  assert.equal(calls.sessions[0].auth, "Bearer short");
  assert.equal(calls["sessions/probe/messages"][0].auth, "Bearer current");
  assert.equal(calls["auth/refresh"].length, 2);
  assert.equal(calls["auth/logout"][0].body.refresh_token, "user-r");
});

test("failed refresh and a second 401 reject the turn without an SSE error or another retry", async () => {
  for (const failedRefresh of [true, false]) {
    const { report, calls } = await runLiveStub({
      "sessions/probe/messages": failedRefresh ? [[401]] : [[401], [401]],
      "auth/refresh": failedRefresh ? [[400]] : []
    });
    const first = report.turns[0];
    assert.equal(report.passed, false);
    assert.equal(first.accepted, false);
    assert.ok(first.reasons.includes("http_401"));
    assert.equal(first.reasons.includes("refresh_failed"), failedRefresh);
    assert.ok(!first.reasons.includes("error_event"));
    assert.equal(calls["auth/refresh"].length, 1);
    assert.equal(calls["sessions/probe/messages"].length, failedRefresh ? 18 : 19);
  }
});

test("live SSE timeout retains the upstream code and never copies arbitrary error data", async () => {
  const wire = (code) => `event: error\ndata: ${JSON.stringify({ code, message: "private" })}\n\n`;
  const { report, calls } = await runLiveStub({
    "sessions/probe/messages": [
      [200, wire("TURN_TIMEOUT")], [200, wire("MODEL_UNAVAILABLE")], [200, wire("private@example.org")]
    ]
  });
  const [timeout, other] = report.turns;
  assert.equal(report.passed, false);
  assert.equal(timeout.accepted, false);
  assert.deepEqual(timeout.reasons, ["error_event", "turn_timeout", "missing_done"]);
  assert.equal(timeout.error_code, "TURN_TIMEOUT");
  assert.deepEqual(other.reasons, ["error_event", "missing_done"]);
  assert.equal(other.error_code, "MODEL_UNAVAILABLE");
  assert.equal(calls["auth/refresh"], undefined);
  assert.doesNotMatch(JSON.stringify(report), /private/);
});

test("post-loop audit refresh recovers the chain and compaction count", async () => {
  const { report, calls } = await runLiveStub({ "admin/audit/verify": [null, [401]] });
  assert.equal(report.metrics.compaction_events_source, "live_admin_audit");
  assert.equal(report.gates.find((gate) => gate.id === "audit_chain_intact").passed, true);
  assert.equal(report.passed, true);
  assert.equal(calls["admin/audit/verify"][2].auth, "Bearer admin-r");
  assert.equal(calls["admin/audit"][0].auth, "Bearer admin-r");
  assert.equal(calls["auth/logout"][1].body.refresh_token, "admin-r-r");
});

test("pre-loop audit and event listing independently retry with admin credentials", async () => {
  const { report, calls } = await runLiveStub({
    "admin/audit/verify": [[401]], "admin/audit": [[401]]
  });
  assert.equal(report.passed, true);
  assert.equal(calls["admin/audit/verify"][1].auth, "Bearer admin-r");
  assert.equal(calls["admin/audit"][1].auth, "Bearer admin-r-r");
  assert.equal(calls["sessions/probe/close"][0].auth, "Bearer user");
});

test("unreadable audit after refresh leaves both gates unverified", async () => {
  for (const failure of [[401], "disconnect"]) {
    const { report, calls } = await runLiveStub({ "admin/audit/verify": [null, [401], failure] });
    assert.equal(calls["auth/refresh"].length, 1);
    assert.equal(calls["admin/audit/verify"].length, 3);
    assert.equal(report.passed, false);
    for (const id of ["compaction_events_observed", "audit_chain_intact"]) {
      assert.equal(report.gates.find((gate) => gate.id === id).passed, null);
    }
  }
});

test("incomplete event pages after admin refresh cannot verify a partial count", async () => {
  for (const lastPage of [[503], [200, { items: [], next_cursor: "12" }]]) {
    const { report } = await runLiveStub({
      "admin/audit/verify": [null, [200, { checked: 12, first_broken_seq: null }]],
      "admin/audit": [
        [200, { items: [{ seq: 11, event_type: "CONTEXT_COMPACTED" }], next_cursor: "12" }],
        [401],
        lastPage
      ]
    });
    assert.equal(report.gates.find((gate) => gate.id === "audit_chain_intact").passed, true);
    assert.equal(report.metrics.compaction_events_source, "live_admin_audit_unverified");
    assert.equal(report.metrics.compaction_events_observed, null);
    assert.equal(report.passed, false);
  }
});

test("an explicit broken chain after retry fails the audit gate", async () => {
  const { report } = await runLiveStub({
    "admin/audit/verify": [null, [401], [500, { error: { details: { first_broken_seq: 11 } } }]]
  });
  assert.equal(report.metrics.first_broken_seq, 11);
  assert.equal(report.gates.find((gate) => gate.id === "audit_chain_intact").passed, false);
  assert.equal(report.passed, false);
});

test("live topics accept trimmed query variants alone and reject invalid lists even with a fallback", () => {
  const validate = (queryTexts, queryText) => validateTopicsConfig({
    A: { ...PROBE_CONFIG.topics.A, queryTexts, queryText },
    B: { ...PROBE_CONFIG.topics.B, queryText: "Topic B" }
  }, { requireQuery: true });
  assert.deepEqual(validate([" first ", "second"]).topics.A.queryTexts, ["first", "second"]);
  for (const value of [null, "one", [], [" "], ["one", 2]]) {
    assert.throws(() => validate(value, "fallback"), /topics\.A\.queryTexts/);
  }
});

test("live query variants override queryText and resume the topic cycle in A2", async () => {
  const queryTexts = ["one", "two", "three", "four"];
  const { calls, report } = await runLiveStub({}, { queryTexts });
  const indices = [0, 1, 2, 3, 0, 1, ...Array(6).fill(undefined), 2, 3, 0, 1, 2, 3];
  assert.deepEqual(calls["sessions/probe/messages"].map(({ body }) => body.content),
    indices.map((i) => queryTexts[i] ?? "Topic B"));
  assert.deepEqual(report.turns.map((turn) => turn.query_variant_index), indices);
});

test("post-loop verification proves chain integrity without a starting count", async () => {
  const { report, calls } = await runLiveStub({ "admin/audit/verify": [[503]] });
  assert.equal(report.gates.find((gate) => gate.id === "audit_chain_intact").passed, true);
  assert.equal(report.gates.find((gate) => gate.id === "compaction_events_observed").passed, null);
  assert.equal(calls["admin/audit"], undefined);
  assert.equal(report.passed, false);
});

test("post-loop server errors and invalid verification responses fail the chain gate", async () => {
  for (const responses of [[null, [500]], [null, [401], [503]], [null, [401], [200, {}]]]) {
    const { report } = await runLiveStub({ "admin/audit/verify": responses });
    assert.equal(report.gates.find((gate) => gate.id === "audit_chain_intact").passed, false);
    assert.equal(report.passed, false);
  }
});

test("mock CLI output stays byte-identical to the a97d232 fixture", () => {
  const mock = runCli("--mock");
  assert.equal(mock.status, 0);
  assert.equal(createHash("sha256").update(mock.stdout).digest("hex"),
    "397677ac66349f4b883e1d8bf1a1283bd97eaf0ecd0bd3f0c3854078f11a0000");
});
