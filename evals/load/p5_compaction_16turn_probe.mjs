#!/usr/bin/env node
// F5.4 / SPEC-F5 D6 (AC-F5-06) — 18-turn token compaction consistency probe (A -> B -> A).
//
//   * Runs exactly 18 user turns in ONE session: A (turns 1-6) -> B (turns 7-12) -> A (turns 13-18),
//     where topic A and topic B are two different SOP documents of the same segment.
//   * Parses every turn with the canonical SSE parser (`evals/providers/sse.mjs`) and rejects
//     `partial: true`, `error`, missing `done`, SSE parse errors, and `GROUNDING_UNVERIFIED`.
//   * Emits a machine-readable JSON report with 6 objective pass/fail gates (SPEC-F5 D6):
//       1. turns_completed == 18 and zero partial/error turns
//       2. compaction_events_observed >= 1
//       3. critical_fact_retention_rate == 1.0
//       4. cross_topic_citation_contamination == 0
//       5. active_sop_frame_intact == true (no <sop_chunk>/<think>/<immutable_soul> tag leak)
//       6. audit_chain_intact == true (first_broken_seq === null)
//   * Zero PII by construction: the report only holds synthetic turn numbers, fixed enum names,
//     synthetic doc ids/facts, counts and booleans — never query text, reply text or credentials.
//
// Usage:
//   node evals/load/p5_compaction_16turn_probe.mjs --mock
//   node evals/load/p5_compaction_16turn_probe.mjs --mock --inject-partial-at 7
//   E2E_BASE_URL=http://host:8080 E2E_USER_USERNAME=... E2E_USER_PASSWORD=... \
//     [E2E_ADMIN_USERNAME=... E2E_ADMIN_PASSWORD=...] \
//     node evals/load/p5_compaction_16turn_probe.mjs --live --topics-file <topics.json>
//
// `--live` REQUIRES a topics config (`--topics-file <json>` or `options.topics`) naming two real
// active SOPs from the UAT corpus — the synthetic mock default ids/facts never exist on a live
// server, so a missing or invalid topics config fails closed before any login/network call:
//
//   {
//     "segment": "EBIS",                          // optional, default "EBIS"
//     "A": {
//       "docId": "<real sop_documents.doc_id A>", // optional; also derived from live citations
//       "docVersion": 3,                           // optional positive integer
//       "queryTexts": ["What triggers SOP A?", "Which steps apply to SOP A?"],
//       "criticalFacts": ["ORA-00054", "S_INV_PROF"],           // required, non-empty
//       "contaminationMarkers": ["SBL-EAI-04115", "<doc id B>"] // required, non-empty
//     },
//     "B": { "queryText": "...", "criticalFacts": ["..."], "contaminationMarkers": ["..."] }
//   }
//
// Live topics require queryText or queryTexts. A supplied list takes precedence and cycles
// per topic (A2 continues A1). query_variant_index is zero-based and only emitted for lists.
//
// `--mock` is an in-process deterministic fixture labelled `mode: "mock_harness_only"`: it proves
// the harness, the SSE rejection rules and the metric math, NOT live model/hardware behaviour.
// Compaction mechanics themselves are verified by the Tier 1 Rust probes in
// `crates/triage-engine/tests/compaction_probe_test.rs`; a live run additionally needs an admin
// account to read `/api/v1/admin/audit` (compaction events) and `/api/v1/admin/audit/verify`
// (hash chain). Without those credentials the two audit gates stay `unverified` and the run fails
// closed — never `passed: true` on an unproven metric.

import { readFileSync } from "node:fs";
import { pathToFileURL } from "node:url";

import { parseSseStream } from "../providers/sse.mjs";

export const PROBE_CONFIG = Object.freeze({
  totalTurns: 18,
  contextWindowTokens: 4096,
  maxCompletionTokens: 640,
  compactionRatio: 0.75,
  keepRecentTurns: 6,
  phases: Object.freeze([
    Object.freeze({ phase: "A1", firstTurn: 1, lastTurn: 6, topic: "A" }),
    Object.freeze({ phase: "B", firstTurn: 7, lastTurn: 12, topic: "B" }),
    Object.freeze({ phase: "A2", firstTurn: 13, lastTurn: 18, topic: "A" })
  ]),
  topics: Object.freeze({
    A: Object.freeze({
      docId: "ebis-inventory-doc",
      docVersion: 2,
      segment: "EBIS",
      sectionHeading: "Troubleshooting",
      contentSha256: "a".repeat(64),
      // Retention also counts the doc version marker (`v2`) which the citation hit carries.
      criticalFacts: Object.freeze(["ORA-00054", "S_INV_PROF", "v2"]),
      contaminationMarkers: Object.freeze(["ORA-00054", "S_INV_PROF", "ebis-inventory-doc"])
    }),
    B: Object.freeze({
      docId: "ebis-refund-doc",
      docVersion: 1,
      segment: "EBIS",
      sectionHeading: "Refund",
      contentSha256: "b".repeat(64),
      criticalFacts: Object.freeze(["SBL-EAI-04115", "S_ORG_EXT", "v1"]),
      contaminationMarkers: Object.freeze(["SBL-EAI-04115", "S_ORG_EXT", "ebis-refund-doc"])
    })
  }),
  forbiddenReplyFrames: Object.freeze([
    "<sop_chunk",
    "</sop_chunk>",
    "<think>",
    "</think>",
    "<immutable_soul>",
    "</immutable_soul>",
    "<user_message>",
    "</user_message>",
    "<session_digest>",
    "</session_digest>"
  ])
});

export const PROBE_GATE_IDS = Object.freeze([
  "turns_completed_and_zero_partial_or_error",
  "compaction_events_observed",
  "critical_fact_retention",
  "cross_topic_citation_contamination",
  "active_sop_frame_intact",
  "audit_chain_intact"
]);

const FILLER_ID =
  "langkah investigasi awal pada menu workflow tanpa kode kesalahan apa pun di baris ini ";

/** Digit-free synthetic filler so planted identifiers are the only technical refs. */
export function filler(chars) {
  let out = "";
  while (out.length < chars) out += FILLER_ID;
  return out.slice(0, chars);
}

export function phaseForTurn(turn) {
  const match = PROBE_CONFIG.phases.find((entry) => turn >= entry.firstTurn && turn <= entry.lastTurn);
  if (!match) throw new Error(`turn ${turn} is outside the 18-turn probe window`);
  return match.phase;
}

export function topicForTurn(turn) {
  return phaseForTurn(turn) === "B" ? "B" : "A";
}

function sseWire(events) {
  return events
    .map(([name, data]) => `event: ${name}\ndata: ${JSON.stringify(data)}\n\n`)
    .join("");
}

function mockHits(topic) {
  const spec = PROBE_CONFIG.topics[topic];
  return [
    {
      doc_id: spec.docId,
      chunk_id: `${spec.docId}-0007`,
      source_filename: `SOP ${spec.docId}.docx`,
      segment: spec.segment,
      doc_version: spec.docVersion,
      section_heading: spec.sectionHeading,
      content_sha256: spec.contentSha256,
      asset_ids: []
    }
  ];
}

function mockReply(topic, turn) {
  const spec = PROBE_CONFIG.topics[topic];
  const facts = spec.criticalFacts.join(" ");
  return `SOP ${spec.docId} (${facts}): langkah pengecekan nomor ${turn}. ${filler(220)}`;
}

/**
 * Builds the deterministic SSE wire text for one mock turn.
 * Fault injection (`options.inject`) can force: partial `done`, an `error` event, a
 * `GROUNDING_UNVERIFIED` notice, a cross-topic citation hit, a forbidden frame leak in the
 * reply, or dropped critical facts.
 */
export function buildMockTurnWire(turn, options = {}) {
  const inject = options.inject ?? {};
  const phase = phaseForTurn(turn);
  const topic = topicForTurn(turn);
  const spec = PROBE_CONFIG.topics[topic];
  const hits = mockHits(topic);
  if (inject.crossTopicCitationTurn === turn) {
    const foreignTopic = topic === "A" ? "B" : "A";
    hits.push(...mockHits(foreignTopic));
  }
  const reply =
    inject.dropFactsTurn === turn
      ? `SOP ${spec.docId}: langkah pengecekan nomor ${turn}. ${filler(220)}`
      : mockReply(topic, turn);
  const leaked = inject.frameLeakTurn === turn ? `${reply} <sop_chunk> bocor` : reply;
  const head = leaked.slice(0, Math.ceil(leaked.length / 2));
  const tail = leaked.slice(Math.ceil(leaked.length / 2));

  const events = [
    ["status", { phase: "retrieving_sop", label: "Mencari SOP", turn_index: turn - 1 }],
    ["stage", { stage: "ANALYZE", previous_stage: "INTERVIEW", fast_path: false, turn_index: turn - 1 }],
    ["citations", { status: "matched", hits }],
    // SPEC-F5 D2 locked order: drafting_answer -> verifying_grounding -> token -> done.
    ["status", { phase: "drafting_answer", label: "Menyusun jawaban", turn_index: turn - 1 }],
    ["status", { phase: "verifying_grounding", label: "Memverifikasi terhadap SOP", turn_index: turn - 1 }],
    ["token", { delta: head }],
    ["token", { delta: tail }]
  ];
  if (inject.groundingUnverifiedTurn === turn) {
    events.push([
      "notice",
      { code: "GROUNDING_UNVERIFIED", message: "Panduan advisory-only belum terverifikasi penuh." }
    ]);
  }
  events.push([
    "suggestions",
    { items: [`Lanjut langkah ${phase} berikutnya`, "Minta ringkasan SOP"] }
  ]);
  if (inject.errorTurn === turn) {
    events.push([
      "error",
      { code: "internal", message: "synthetic probe error", request_id: `probe-${turn}` }
    ]);
  }
  events.push([
    "done",
    {
      request_id: `probe-${turn}`,
      trace_id: null,
      stage: "ANALYZE",
      verdict_kind: null,
      audit_seq: 1000 + turn,
      partial: inject.partialTurn === turn
    }
  ]);
  return sseWire(events);
}

/** 18 synthetic SSE streams, one per probe turn (A1, B, A2). */
export function buildMockTranscript(options = {}) {
  const turns = [];
  for (let turn = 1; turn <= PROBE_CONFIG.totalTurns; turn += 1) {
    turns.push({
      turn,
      phase: phaseForTurn(turn),
      topic: topicForTurn(turn),
      wire: buildMockTurnWire(turn, options)
    });
  }
  return turns;
}

// Only expose ErrorEvent codes from triage-engine/src/error.rs. Never echo arbitrary wire data.
const SSE_ERROR_CODES = new Set(`
  INVALID_ARGUMENT INVALID_CREDENTIALS UNAUTHORIZED INVALID_REFRESH_TOKEN REFRESH_REUSE_DETECTED
  FORBIDDEN SESSION_NOT_FOUND DOCUMENT_NOT_FOUND ASSET_NOT_FOUND GAP_NOT_FOUND STAGE_CONFLICT
  STALE_VERSION_REJECTED SCHEMA_MISMATCH REVIEW_CONFLICT SLOT_INCOMPLETE STAGE_STALLED
  LOOP_BUDGET_EXHAUSTED NO_PROGRESS SESSION_TOKEN_BUDGET_EXHAUSTED ACCOUNT_LOCKED SESSION_LIMIT
  RATE_LIMITED PAYLOAD_TOO_LARGE ASSET_STORAGE_UNSUPPORTED DEPENDENCY_UNAVAILABLE MODEL_UNAVAILABLE
  PROVIDER_FALLBACK_EXHAUSTED TURN_TIMEOUT AUDIT_CHAIN_BROKEN TOOL_NOT_ALLOWED TOOL_VALIDATION_FAILED
  CONFIG_INVALID SOUL_INTEGRITY_MISMATCH PROPOSAL_NOT_FOUND PROPOSAL_REVIEW_CONFLICT
  PROPOSAL_BENCHMARK_REQUIRED PROPOSAL_TARGET_FORBIDDEN APPROVAL_NOT_FOUND JOB_NOT_FOUND
  WORKFLOW_NOT_FOUND WORKFLOW_RUN_NOT_FOUND KANBAN_CARD_NOT_FOUND INTERNAL
`.trim().split(/\s+/));

/**
 * Classifies one SSE turn stream against the strict wire contract: `done.partial` must be
 * exactly `false`, no `error` event, no parse errors, and no `GROUNDING_UNVERIFIED` notice.
 */
export function classifyProbeTurn(wire, { httpStatus, refreshFailed } = {}) {
  const parsed = parseSseStream(wire);
  const reasons = [];
  if (httpStatus === 401) reasons.push("http_401");
  if (refreshFailed) reasons.push("refresh_failed");
  if ((parsed.parseErrors?.length ?? 0) > 0) reasons.push("sse_parse_error");
  if (parsed.error !== null && parsed.error !== undefined) reasons.push("error_event");
  const errorCode = SSE_ERROR_CODES.has(parsed.error?.code) ? parsed.error.code : null;
  if (errorCode === "TURN_TIMEOUT") reasons.push("turn_timeout");
  if (!parsed.sawDone) reasons.push("missing_done");
  else if (parsed.done?.partial !== false) reasons.push("partial_done");
  if (parsed.groundingUnverified === true) reasons.push("grounding_unverified");

  const hits = [];
  const citationStatuses = [];
  for (const payload of parsed.citations ?? []) {
    if (payload && typeof payload.status === "string") citationStatuses.push(payload.status);
    if (payload && Array.isArray(payload.hits)) hits.push(...payload.hits);
  }
  const reply = typeof parsed.tokens === "string" ? parsed.tokens : "";
  return {
    accepted: reasons.length === 0,
    reasons,
    errorCode,
    hits,
    citationStatuses,
    reply,
    auditSeq: Number.isInteger(parsed.done?.audit_seq) ? parsed.done.audit_seq : null
  };
}

function docIdsOfWire(wire) {
  return unique(classifyProbeTurn(wire).hits.map((hit) => hit?.doc_id).filter(Boolean));
}

function unique(values) {
  return [...new Set(values)];
}

/**
 * Live topic configuration (F5-FINAL-M1): `--live` must name two real active SOPs because the
 * synthetic defaults in PROBE_CONFIG.topics do not exist on a live UAT server. Every field is
 * validated and any missing/invalid entry throws (fail closed) before network activity.
 */
const TOPIC_KEYS = Object.freeze(["A", "B"]);

function isNonEmptyString(value) {
  return typeof value === "string" && value.trim().length > 0;
}

function validateStringList(value, label) {
  if (!Array.isArray(value) || value.length === 0) {
    throw new Error(`${label} must be a non-empty array of strings`);
  }
  return value.map((item) => {
    if (!isNonEmptyString(item)) throw new Error(`${label} must contain only non-empty strings`);
    return item.trim();
  });
}

/**
 * Validates a topics config and returns `{ topics, segment }`. `criticalFacts` and
 * `contaminationMarkers` are mandatory for both topics; `queryText` or `queryTexts` is mandatory when
 * `options.requireQuery` is set (live mode). Optional `docId`, `docVersion`, `segment` and
 * `sectionHeading` are carried through when supplied.
 */
export function validateTopicsConfig(raw, options = {}) {
  const requireQuery = options.requireQuery === true;
  if (!raw || typeof raw !== "object" || Array.isArray(raw)) {
    throw new Error("topics config must be a JSON object with keys A and B");
  }
  const unknown = Object.keys(raw).filter((key) => !TOPIC_KEYS.includes(key) && key !== "segment");
  if (unknown.length > 0) {
    throw new Error(`topics config has unknown keys: ${unknown.join(", ")}`);
  }
  let segment;
  if (raw.segment !== undefined) {
    if (!isNonEmptyString(raw.segment)) throw new Error("topics segment must be a non-empty string");
    segment = raw.segment.trim();
  }
  const topics = {};
  for (const topic of TOPIC_KEYS) {
    const entry = raw[topic];
    if (!entry || typeof entry !== "object" || Array.isArray(entry)) {
      throw new Error(`topics config is missing topic ${topic}`);
    }
    const normalized = {
      criticalFacts: validateStringList(entry.criticalFacts, `topics.${topic}.criticalFacts`),
      contaminationMarkers: validateStringList(
        entry.contaminationMarkers,
        `topics.${topic}.contaminationMarkers`
      )
    };
    for (const field of ["docId", "segment", "sectionHeading", "queryText"]) {
      if (entry[field] === undefined) continue;
      if (!isNonEmptyString(entry[field])) {
        throw new Error(`topics.${topic}.${field} must be a non-empty string`);
      }
      normalized[field] = entry[field].trim();
    }
    if (entry.docVersion !== undefined) {
      if (!Number.isInteger(entry.docVersion) || entry.docVersion < 1) {
        throw new Error(`topics.${topic}.docVersion must be a positive integer`);
      }
      normalized.docVersion = entry.docVersion;
    }
    if (entry.queryTexts !== undefined) {
      normalized.queryTexts = validateStringList(entry.queryTexts, `topics.${topic}.queryTexts`);
    }
    if (requireQuery && !normalized.queryText && !normalized.queryTexts) {
      throw new Error(`topics.${topic}.queryText is required for live mode unless queryTexts is provided`);
    }
    topics[topic] = normalized;
  }
  return { topics, segment };
}

/** Mock/default evaluation keeps PROBE_CONFIG.topics; supplied topics are validated fail-closed. */
function resolveTopicConfigs(rawTopics) {
  return rawTopics === undefined ? PROBE_CONFIG.topics : validateTopicsConfig(rawTopics).topics;
}

function resolveLiveTopicsConfig(options) {
  let raw = options.topics;
  if (raw === undefined && typeof options.topicsFile === "string" && options.topicsFile.length > 0) {
    let text;
    try {
      text = readFileSync(options.topicsFile, "utf8");
    } catch {
      throw new Error(`cannot read topics file: ${options.topicsFile}`);
    }
    try {
      raw = JSON.parse(text);
    } catch {
      throw new Error(`topics file is not valid JSON: ${options.topicsFile}`);
    }
  }
  if (raw === undefined || raw === null) {
    throw new Error(
      "live mode needs a topics config (--topics-file <json> or options.topics) naming two real active SOPs"
    );
  }
  return raw;
}

/**
 * Resolves the doc ids allowed for each topic:
 *   - `options.topicDocs` is always honoured when supplied;
 *   - configured `topics.<A|B>.docId` entries are honoured only when the topics config was
 *     explicitly supplied (never the synthetic mock defaults in live mode);
 *   - mock mode uses the synthetic fixture ids (so an injected foreign hit is always caught);
 *   - live mode derives the baseline from the first turn of each topic's first phase (A1, B),
 *     because real server doc ids are unknown to this repo — never mistake a genuine citation
 *     for contamination.
 * An empty set means "unknown": contamination is then reported unverified, never as 0.
 */
function resolveTopicDocs(turns, options, topics, configuredDocIdsAllowed) {
  const live = options.mode === "live";
  const observed = { A: [], B: [] };
  for (const entry of turns) {
    if (entry.phase === "A1" && observed.A.length === 0) observed.A = docIdsOfWire(entry.wire);
    if (entry.phase === "B" && observed.B.length === 0) observed.B = docIdsOfWire(entry.wire);
  }
  const explicit = options.topicDocs ?? {};
  const fixture = live
    ? observed
    : { A: [PROBE_CONFIG.topics.A.docId], B: [PROBE_CONFIG.topics.B.docId] };
  const out = {};
  for (const topic of TOPIC_KEYS) {
    const configured =
      configuredDocIdsAllowed && isNonEmptyString(topics[topic]?.docId) ? [topics[topic].docId] : [];
    const extra = Array.isArray(explicit[topic]) ? explicit[topic] : [];
    out[topic] = unique([...configured, ...extra, ...fixture[topic]]);
  }
  return out;
}

function forbiddenFramesIn(text) {
  return PROBE_CONFIG.forbiddenReplyFrames.filter((frame) => text.includes(frame));
}

/**
 * Computes the six D6 gates from a transcript + audit summary. Pure function: the mock path and
 * the live path share exactly the same metric math.
 */
export function evaluateTranscript(turns, auditSummary, options = {}) {
  const failures = [];
  const records = [];
  const topics = resolveTopicConfigs(options.topics);
  const allowedByTopic = resolveTopicDocs(turns, options, topics, options.topics !== undefined);
  const contaminationJudgeable = allowedByTopic.A.length > 0 && allowedByTopic.B.length > 0;
  let partialOrErrorTurns = 0;
  let factChecks = 0;
  let factRetained = 0;
  let contamination = 0;
  let framesIntact = true;
  let citationsIntact = true;

  for (const entry of turns) {
    const { turn, phase, topic, wire } = entry;
    const classified = classifyProbeTurn(wire, entry);
    if (!classified.accepted) {
      partialOrErrorTurns += 1;
      failures.push({ code: "turn_rejected", turn, phase, reasons: classified.reasons });
    }

    const allowed = allowedByTopic[topic];
    const foreignTopic = topic === "A" ? "B" : "A";
    const hitting = classified.hits.filter((hit) => !allowed.includes(hit?.doc_id));
    if (hitting.length > 0) contamination += hitting.length;
    for (const marker of topics[foreignTopic].contaminationMarkers) {
      if (classified.reply.includes(marker)) contamination += 1;
    }

    const evidence = [
      classified.reply,
      ...classified.hits.map(
        (hit) => `${hit?.doc_id ?? ""} v${hit?.doc_version ?? ""} ${hit?.section_heading ?? ""}`
      )
    ].join("\n");
    for (const fact of topics[topic].criticalFacts) {
      factChecks += 1;
      if (evidence.includes(fact)) factRetained += 1;
      else failures.push({ code: "critical_fact_missing", turn, phase, fact });
    }

    const leakedFrames = forbiddenFramesIn(classified.reply);
    if (leakedFrames.length > 0) {
      framesIntact = false;
      failures.push({ code: "frame_leak", turn, phase, frames: leakedFrames });
    }
    if (!classified.citationStatuses.includes("matched")) citationsIntact = false;

    records.push({
      turn,
      phase,
      topic,
      ...(entry.query_variant_index !== undefined && { query_variant_index: entry.query_variant_index }),
      accepted: classified.accepted,
      reasons: classified.reasons,
      ...(options.mode === "live" && classified.errorCode ? { error_code: classified.errorCode } : {}),
      citation_doc_ids: classified.hits.map((hit) => hit?.doc_id ?? "unknown"),
      reply_chars: classified.reply.length,
      audit_seq: classified.auditSeq
    });
  }

  const turnsCompleted = records.filter((record) => record.accepted).length;
  const retentionRate = factChecks === 0 ? 0 : Number((factRetained / factChecks).toFixed(4));
  const compactionEvents = auditSummary?.compaction_events_observed ?? null;
  const firstBrokenSeq = auditSummary?.first_broken_seq ?? null;
  // Older fixture summaries used one verified flag for both reads.
  const auditVerified = (auditSummary?.count_verified ?? auditSummary?.verified) === true &&
    typeof compactionEvents === "number";
  const chainVerified = firstBrokenSeq !== null ? false :
    auditSummary?.chain_verified ?? (auditSummary?.verified === true ? true : null);

  const maxDigestChars = auditSummary?.digest_max_chars ?? null;
  const digestBounded =
    typeof maxDigestChars === "number"
      ? maxDigestChars <= PROBE_CONFIG.contextWindowTokens * 4
      : null;

  const gates = [
    {
      id: PROBE_GATE_IDS[0],
      label: "turns_completed == 18 and zero partial/error turns",
      passed: turnsCompleted === PROBE_CONFIG.totalTurns && partialOrErrorTurns === 0,
      observed: { turns_completed: turnsCompleted, turns_rejected: partialOrErrorTurns }
    },
    {
      id: PROBE_GATE_IDS[1],
      label: "compaction_events_observed >= 1",
      passed: auditVerified ? compactionEvents >= 1 : null,
      observed: {
        compaction_events_observed: compactionEvents,
        source: auditSummary?.source ?? "unavailable",
        verified: auditVerified
      }
    },
    {
      id: PROBE_GATE_IDS[2],
      label: "critical_fact_retention_rate == 1.0",
      passed: retentionRate === 1 && factChecks > 0,
      observed: { rate: retentionRate, retained: factRetained, checks: factChecks }
    },
    {
      id: PROBE_GATE_IDS[3],
      label: "cross_topic_citation_contamination == 0",
      passed: contaminationJudgeable ? contamination === 0 : null,
      observed: { contamination, topic_docs_known: contaminationJudgeable }
    },
    {
      id: PROBE_GATE_IDS[4],
      label: "active_sop_frame_intact == true",
      passed: framesIntact,
      observed: { forbidden_frame_leaks: framesIntact ? 0 : 1 }
    },
    {
      id: PROBE_GATE_IDS[5],
      label: "audit_chain_intact == true (first_broken_seq === null)",
      passed: chainVerified,
      observed: {
        first_broken_seq: firstBrokenSeq,
        source: auditSummary?.chain_source ?? auditSummary?.source ?? "unavailable",
        verified: chainVerified === true
      }
    }
  ];

  for (const gate of gates) {
    if (gate.passed === null) {
      failures.push({ code: "unverified_gate", gate: gate.id });
    } else if (gate.passed === false) {
      failures.push({ code: "gate_failed", gate: gate.id });
    }
  }

  return {
    turns: records,
    metrics: {
      turns_completed: turnsCompleted,
      total_turns: PROBE_CONFIG.totalTurns,
      partial_or_error_turns: partialOrErrorTurns,
      compaction_events_observed: compactionEvents,
      compaction_events_source: auditSummary?.source ?? "unavailable",
      critical_fact_retention_rate: retentionRate,
      critical_fact_checks: factChecks,
      critical_fact_retained: factRetained,
      cross_topic_citation_contamination: contamination,
      active_sop_frame_intact: framesIntact,
      audit_chain_intact: chainVerified === true,
      first_broken_seq: firstBrokenSeq,
      digest_bounded: digestBounded,
      citations_intact: citationsIntact,
      zero_pii: true
    },
    gates,
    failures,
    passed: failures.length === 0 && gates.every((gate) => gate.passed === true)
  };
}

/**
 * Mock-only simulated digest size: 4 turns are folded per phase (turns 1-4, 7-10, 13-16) and the
 * fixture models each bullet as `min(220, reply chars) + 30` prefix chars. It is derived from the
 * fixture (never from the Rust compactor) and labelled `mock_simulated_digest`.
 */
function mockDigestChars(turns) {
  return turns
    .filter((entry) => entry.turn % 6 >= 1 && entry.turn % 6 <= 4)
    .reduce(
      (sum, entry) => sum + Math.min(220, classifyProbeTurn(entry.wire).reply.length) + 30,
      0
    );
}

function mockAuditSummary(turns, options) {
  const inject = options.inject ?? {};
  return {
    source: "mock_simulated_audit",
    verified: true,
    compaction_events_observed:
      inject.compactionEvents === undefined ? 3 : inject.compactionEvents,
    first_broken_seq: inject.brokenAuditSeq ?? null,
    digest_max_chars: mockDigestChars(turns)
  };
}

/** Deterministic in-process run: labelled `mock_harness_only`, never reported as live. */
export function runMockProbe(options = {}) {
  const turns = buildMockTranscript(options);
  const evaluation = evaluateTranscript(turns, mockAuditSummary(turns, options), {
    ...options,
    mode: "mock",
    topics: undefined
  });
  return {
    mode: "mock_harness_only",
    notice:
      "Deterministic in-process fixture: proves the harness, SSE rejection rules and metric math only; NOT a live measurement.",
    config: probePublicConfig(),
    ...evaluation
  };
}

function probePublicConfig() {
  return {
    total_turns: PROBE_CONFIG.totalTurns,
    context_window_tokens: PROBE_CONFIG.contextWindowTokens,
    max_completion_tokens: PROBE_CONFIG.maxCompletionTokens,
    compaction_ratio: PROBE_CONFIG.compactionRatio,
    keep_recent_turns: PROBE_CONFIG.keepRecentTurns,
    phases: PROBE_CONFIG.phases.map((entry) => ({ ...entry })),
    topics: Object.keys(PROBE_CONFIG.topics)
  };
}

// ---------------------------------------------------------------------------------------------
// Live mode (UAT server). Kept dependency-free (global fetch) and zero-PII in the report.
// ---------------------------------------------------------------------------------------------

async function request(url, { method = "GET", body, sse = false } = {}, auth) {
  const headers = {};
  if (auth) headers.Authorization = `Bearer ${auth.access_token}`;
  // Logout must serialize the newly rotated refresh token on each attempt.
  const payload = typeof body === "function" ? body() : body;
  if (payload) headers["Content-Type"] = "application/json";
  const response = await fetch(url, { method, headers, body: JSON.stringify(payload) });
  const text = await response.text();
  if (sse) return { status: response.status, text };
  let json = null;
  try {
    json = JSON.parse(text);
  } catch {
    json = null;
  }
  return { status: response.status, json };
}

function tokenPair(payload, previousRefresh = null) {
  let expiresAtMs = null;
  if (Number.isFinite(payload.expires_in)) {
    expiresAtMs = Date.now() + payload.expires_in * 1000;
  } else if (Number.isFinite(payload.expires_at)) {
    // Numeric Unix timestamps may be in seconds or milliseconds.
    expiresAtMs = payload.expires_at < 1e12 ? payload.expires_at * 1000 : payload.expires_at;
  } else if (isNonEmptyString(payload.expires_at)) {
    expiresAtMs = Date.parse(payload.expires_at);
  }
  return {
    access_token: payload.access_token,
    refresh_token: isNonEmptyString(payload.refresh_token) ? payload.refresh_token : previousRefresh,
    expiresAtMs: Number.isFinite(expiresAtMs) ? expiresAtMs : null
  };
}

/** Logs in and keeps both tokens: the refresh token is revoked on logout (F5-FINAL-L3). */
async function login(baseUrl, username, password) {
  const result = await request(`${baseUrl}/api/v1/auth/login`, {
    method: "POST",
    body: { username, password }
  });
  if (result.status !== 200 || !isNonEmptyString(result.json?.access_token)) {
    throw new Error(`login failed: HTTP ${result.status}`);
  }
  return tokenPair(result.json);
}

class RefreshError extends Error {
  constructor(status) {
    super("refresh_failed");
    this.status = status;
  }
}

async function refreshAuth(baseUrl, auth) {
  if (!auth.refresh_token) throw new RefreshError();
  const result = await request(`${baseUrl}/api/v1/auth/refresh`, {
    method: "POST",
    body: { refresh_token: auth.refresh_token }
  }).catch(() => null);
  if (result?.status !== 200 || !isNonEmptyString(result.json?.access_token)) {
    throw new RefreshError(result?.status);
  }
  Object.assign(auth, tokenPair(result.json, auth.refresh_token));
}

// Same skew as triage_sse_provider.mjs. Without expiry metadata only a 401 triggers refresh.
const REFRESH_SKEW_MS = 60_000;

async function authenticatedRequest(baseUrl, auth, path, options) {
  const send = () => request(`${baseUrl}/api/v1${path}`, options, auth);
  let response;
  try {
    if (auth.refresh_token && auth.expiresAtMs !== null && Date.now() >= auth.expiresAtMs - REFRESH_SKEW_MS) {
      await refreshAuth(baseUrl, auth);
    }
    response = await send();
    if (response.status !== 401) return response;
    await refreshAuth(baseUrl, auth);
  } catch (error) {
    if (!(error instanceof RefreshError)) throw error;
    return { status: response?.status ?? error.status, refreshFailed: true };
  }
  return send();
}

/** Revokes the access JTI and, when present, the refresh token in one logout call. */
async function logout(baseUrl, auth) {
  if (!auth) return;
  await authenticatedRequest(baseUrl, auth, "/auth/logout", {
    method: "POST",
    body: () => auth.refresh_token ? { refresh_token: auth.refresh_token } : undefined
  }).catch(() => undefined);
}

async function auditVerify(baseUrl, auth) {
  const result = await authenticatedRequest(baseUrl, auth, "/admin/audit/verify").catch(() => null);
  if (!result || result.refreshFailed || result.status === 401) return { ok: null };
  const data = result.status === 200
    ? result.json
    : result.json?.details ?? result.json?.error?.details;
  return {
    ok: result.status === 200 && Number.isSafeInteger(data?.checked) && data.checked >= 0 &&
      data.first_broken_seq === null,
    checked: data?.checked,
    first_broken_seq: Number.isInteger(data?.first_broken_seq) ? data.first_broken_seq : null
  };
}

/**
 * Pages the audit log over `[fromSeq, toSeq]`; returns `{ ok, count }` so partial reads fail
 * closed. If the 20-page bound ends while `next_cursor` is still set, more audit records exist
 * than could be counted, so the result fails closed (`{ ok: false, count: null }`).
 */
async function countCompactionEvents(baseUrl, auth, fromSeq, toSeq) {
  let counted = 0;
  let cursor = fromSeq;
  for (let page = 0; page < 20 && cursor <= toSeq; page += 1) {
    const result = await authenticatedRequest(
      baseUrl, auth, `/admin/audit?from_seq=${cursor}&to_seq=${toSeq}&limit=100`
    ).catch(() => null);
    if (result?.status !== 200 || !Array.isArray(result.json?.items) || !result.json.items.length) {
      return { ok: false, count: null };
    }
    for (const item of result.json.items) {
      if (item?.seq !== cursor || cursor > toSeq) return { ok: false, count: null };
      if (item.event_type === "CONTEXT_COMPACTED") counted += 1;
      cursor += 1;
    }
    if (!result.json.next_cursor) break;
  }
  if (cursor !== toSeq + 1) return { ok: false, count: null };
  return { ok: true, count: counted };
}

async function runLiveProbe(options = {}) {
  const baseUrl = (options.baseUrl ?? process.env.E2E_BASE_URL ?? "").replace(/\/$/, "");
  const username = options.username ?? process.env.E2E_USER_USERNAME ?? "";
  const password = options.password ?? process.env.E2E_USER_PASSWORD ?? "";
  const adminUser = options.adminUsername ?? process.env.E2E_ADMIN_USERNAME ?? "";
  const adminPass = options.adminPassword ?? process.env.E2E_ADMIN_PASSWORD ?? "";
  if (!baseUrl || !username || !password) {
    throw new Error(
      "live mode needs E2E_BASE_URL, E2E_USER_USERNAME and E2E_USER_PASSWORD (never pass secrets on the CLI)"
    );
  }
  // Fail closed before any network call: live mode must target two real active SOPs.
  const rawTopics = resolveLiveTopicsConfig(options);
  const { topics, segment: configuredSegment } = validateTopicsConfig(rawTopics, {
    requireQuery: true
  });
  const segment =
    typeof options.segment === "string" && options.segment.trim().length > 0
      ? options.segment.trim()
      : configuredSegment ?? "EBIS";
  const userAuth = await login(baseUrl, username, password);
  let adminAuth = null;
  let sessionId = null;
  const turns = [];
  let auditSummary = {
    source: "unavailable_live",
    chain_verified: null,
    count_verified: false,
    compaction_events_observed: null,
    first_broken_seq: null,
    digest_max_chars: null
  };
  try {
    if (adminUser && adminPass) adminAuth = await login(baseUrl, adminUser, adminPass);
    const auditBefore = adminAuth ? await auditVerify(baseUrl, adminAuth) : null;

    const created = await authenticatedRequest(baseUrl, userAuth, "/sessions", {
      method: "POST",
      body: { segment }
    });
    if (created.refreshFailed) throw new Error("create session failed: refresh_failed");
    if (created.status === 401) throw new Error("create session failed: http_401");
    if (created.status !== 201 || !created.json?.session_id) {
      throw new Error(`create session failed: HTTP ${created.status}`);
    }
    sessionId = created.json.session_id;

    const topicTurns = { A: 0, B: 0 };
    for (let turn = 1; turn <= PROBE_CONFIG.totalTurns; turn += 1) {
      const phase = phaseForTurn(turn);
      const topic = topicForTurn(turn);
      const { queryText, queryTexts } = topics[topic];
      const record = { turn, phase, topic };
      if (queryTexts) record.query_variant_index = topicTurns[topic]++ % queryTexts.length;
      const response = await authenticatedRequest(baseUrl, userAuth, `/sessions/${sessionId}/messages`, {
        method: "POST",
        body: { content: queryTexts?.[record.query_variant_index] ?? queryText },
        sse: true
      });
      if (response.status === 401 || response.refreshFailed) {
        turns.push({
          ...record, wire: "",
          httpStatus: response.status,
          refreshFailed: response.refreshFailed
        });
      } else {
        const wire = response.status === 200 ? response.text : sseWire([["error", { code: "internal" }]]);
        turns.push({ ...record, wire });
      }
    }

    if (adminAuth) {
      const auditAfter = await auditVerify(baseUrl, adminAuth);
      const brokenSeq = auditBefore.first_broken_seq ?? auditAfter.first_broken_seq;
      const counted = auditBefore.ok && auditAfter.ok
        ? await countCompactionEvents(baseUrl, adminAuth, auditBefore.checked + 1, auditAfter.checked)
        : { ok: false, count: null };
      auditSummary = {
        source: counted.ok ? "live_admin_audit" : "live_admin_audit_unverified",
        chain_source: auditAfter.ok === null && brokenSeq == null ? "live_admin_audit_unverified" : "live_admin_audit",
        chain_verified: Number.isInteger(brokenSeq) ? false : auditAfter.ok,
        count_verified: counted.ok,
        compaction_events_observed: counted.count,
        first_broken_seq: brokenSeq ?? null,
        digest_max_chars: null
      };
    }
  } finally {
    // Non-destructive convention: always close the probe session and drop both tokens.
    if (sessionId) {
      await authenticatedRequest(baseUrl, userAuth, `/sessions/${sessionId}/close`, {
        method: "POST"
      }).catch(() => undefined);
    }
    await logout(baseUrl, userAuth);
    if (adminAuth) await logout(baseUrl, adminAuth);
  }

  const evaluation = evaluateTranscript(turns, auditSummary, {
    ...options,
    mode: "live",
    topics
  });
  return {
    mode: "live",
    notice:
      "Live run against E2E_BASE_URL. Zero-PII report; compaction mechanics are additionally proven by the Tier 1 Rust probes.",
    config: probePublicConfig(),
    ...evaluation
  };
}

/** Runs the 18-turn A -> B -> A probe. `mock: true` is the CI path; `mock: false` runs live. */
export async function runCompactionProbe(options = {}) {
  const mock = options.mock === true;
  return mock ? runMockProbe(options) : runLiveProbe(options);
}

const INJECTION_FLAGS = Object.freeze({
  "--inject-partial-at": "partialTurn",
  "--inject-error-at": "errorTurn",
  "--inject-cross-topic-at": "crossTopicCitationTurn",
  "--inject-grounding-at": "groundingUnverifiedTurn",
  "--inject-frame-leak-at": "frameLeakTurn",
  "--inject-drop-facts-at": "dropFactsTurn"
});

function parseInjectionTurn(flag, raw) {
  const turn = Number(raw);
  if (!Number.isInteger(turn) || turn < 1 || turn > PROBE_CONFIG.totalTurns) {
    throw new Error(`${flag} needs an integer turn in 1..${PROBE_CONFIG.totalTurns}`);
  }
  return turn;
}

function parseCliArgs(argv) {
  const options = { mock: false, live: false, inject: {} };
  for (let index = 0; index < argv.length; index += 1) {
    const arg = argv[index];
    if (arg === "--mock") options.mock = true;
    else if (arg === "--live") options.live = true;
    else if (Object.hasOwn(INJECTION_FLAGS, arg)) {
      options.inject[INJECTION_FLAGS[arg]] = parseInjectionTurn(arg, argv[index + 1]);
      index += 1;
    } else if (arg === "--topics-file") {
      const value = argv[index + 1];
      if (typeof value !== "string" || value.length === 0 || value.startsWith("--")) {
        throw new Error("--topics-file needs a path to a JSON topics config");
      }
      options.topicsFile = value;
      index += 1;
    } else {
      throw new Error(`unknown argument: ${arg}`);
    }
  }
  if (options.mock && options.live) {
    throw new Error("--mock and --live are mutually exclusive");
  }
  if (options.topicsFile && !options.live) {
    throw new Error("--topics-file is only valid with --live");
  }
  return options;
}

async function main(argv = process.argv.slice(2)) {
  const args = parseCliArgs(argv);
  if (!args.mock && !args.live) {
    console.error(
      "usage: node evals/load/p5_compaction_16turn_probe.mjs --mock [--inject-* <turn>] | --live --topics-file <topics.json>"
    );
    return 2;
  }
  const report = await runCompactionProbe({
    mock: args.mock,
    live: args.live,
    inject: args.inject,
    topicsFile: args.topicsFile
  });
  console.log(JSON.stringify(report, null, 2));
  return report.passed ? 0 : 1;
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  main()
    .then((code) => {
      if (code !== 0) process.exitCode = code;
    })
    .catch((error) => {
      console.error(error instanceof Error ? error.message : "compaction_probe_failed");
      process.exitCode = 1;
    });
}
