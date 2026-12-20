#!/usr/bin/env node
// P2-13 (SPEC-F5 D3) — Non-destructive performance profiling harness for triage-engine.
//
//   * Fixed 4-query synthetic corpus (1 query per segment, 0 overlap with the 120 holdout F4 cases).
//   * Matrix { cold_cache, warm_cache } x { concurrency = 1, 2, 4 }.
//   * Client-side SSE timings (time_to_citations_ms, time_to_phase_drafting_ms,
//     time_to_phase_verifying_ms, first_visible_text_ms, e2e_ms) + 200/429/504/partial outcome counts.
//   * Optional server-side ingestion from `target=triage_perf` (`tracing_subscriber::fmt` or JSON) log lines.
//   * Zero PII by construction: the report only ever holds numbers, fixed enum names, and
//     synthetic counters — never query text, reply text, tokens, credentials, emails or IPs.
//
// Audit A2 (concurrency C=4): the engine enforces MAX_CONCURRENT_TURNS_PER_USER = 3,
// DEFAULT_MAX_CONCURRENT_TURNS_GLOBAL = 4 and one in-flight turn per session (StageConflict).
// Therefore every request opens its own session and the C=4 wave uses FOUR distinct synthetic
// authenticated users, so the per-user cap never throttles a C=4 measurement. A 429 is recorded
// as `rate_limited_429` (an outcome), never silently discarded.
//
// Usage:
//   node evals/load/p2_13_perf_profile.mjs --mock
//   node evals/load/p2_13_perf_profile.mjs --mock --server-log <path>
//   E2E_BASE_URL=http://host:8080 E2E_PERF_USERS="u1:p1,u2:p2,u3:p3,u4:p4" \
//     node evals/load/p2_13_perf_profile.mjs --live --server-log <path>
//
// The `--mock` mode is an in-process deterministic simulator labelled `mode: "mock_harness_only"`:
// it is NOT a measurement of real hardware and must never be reported as a live result.

import { readFileSync } from "node:fs";
import { pathToFileURL } from "node:url";

import { parseSseStream, parseSseStreamFromStream } from "../providers/sse.mjs";

export const PERFORMANCE_CONFIG = Object.freeze({
  max_concurrent_turns_per_user: 3,
  max_concurrent_turns_global: 4,
  distinct_users_configured: 4,
  one_session_per_request: true,
  prd_targets: Object.freeze({
    retrieval_p95_ms: 800,
    gpu_llm_ttft_p95_ms: 3000
  })
});

export const CONCURRENCY_LEVELS = Object.freeze([1, 2, 4]);
export const CACHE_MODES = Object.freeze(["cold_cache", "warm_cache"]);
export const LOCKED_TURN_PHASES = Object.freeze([
  "retrieving_sop",
  "drafting_answer",
  "verifying_grounding"
]);

/**
 * Produces a wave-specific normalization variant for `cold_cache` so consecutive waves
 * (C=1, C=2, C=4) do not hit process-wide `CachedDenseEmbedder` entries from earlier waves;
 * `warm_cache` repeats the exact same `(concurrency, slot)` variant (SPEC-F5 D3).
 */
export function buildWaveQuery(baseQuery, concurrency, slot) {
  return {
    id: `${baseQuery.id}-c${concurrency}-s${slot + 1}`,
    segment: baseQuery.segment,
    content: `${baseQuery.content} (gelombang c${concurrency} slot ${slot + 1})`
  };
}

/**
 * Classifies one parsed SSE turn stream into the D3 outcome buckets.
 * Checks `parsed.error` BEFORE `parsed.done?.partial !== false` because `triage-engine`'s
 * `emit_terminal()` sends `event: error` followed by `event: done` with `partial: true`.
 */
export function classifySseTurnOutcome(parsed) {
  if (!parsed || (parsed.parseErrors?.length ?? 0) > 0) {
    return "sse_error_or_partial";
  }
  if (parsed.error !== null && parsed.error !== undefined) {
    if (parsed.error.code === "TURN_TIMEOUT") {
      return "timeout_504_or_turn_timeout";
    }
    if (parsed.error.code === "RATE_LIMITED") {
      return "rate_limited_429";
    }
    return "sse_error_or_partial";
  }
  if (!parsed.sawDone || parsed.done?.partial !== false) {
    return "sse_error_or_partial";
  }
  return "ok_200_complete";
}

/**
 * Validates that observed `event: status` phases obey the locked D2 closed enum and monotonic
 * transition order (`retrieving_sop` -> `drafting_answer` -> `verifying_grounding`).
 */
export function hasStatusProtocolMismatch(statuses) {
  if (!Array.isArray(statuses)) return true;
  let prevIndex = -1;
  let sawDrafting = false;
  for (const entry of statuses) {
    const phase = entry?.phase;
    const idx = LOCKED_TURN_PHASES.indexOf(phase);
    if (idx < 0 || idx <= prevIndex) return true;
    if (phase === "drafting_answer") sawDrafting = true;
    if (phase === "verifying_grounding" && !sawDrafting) return true;
    prevIndex = idx;
  }
  return false;
}

/** Fixed, slot-complete synthetic queries: 1 per segment, 0 overlap with evals/holdout_dataset. */
export const PERF_QUERIES = Object.freeze([
  Object.freeze({
    id: "perf-ebis-01",
    segment: "EBIS",
    content:
      "Di environment Production segmen EBIS, order agreement gagal submit ketika validasi akun pelanggan ditolak."
  }),
  Object.freeze({
    id: "perf-retail-01",
    segment: "RETAIL",
    content:
      "Di environment Production segmen RETAIL, aktivasi paket bundling berhenti pada tahap konfirmasi pembayaran."
  }),
  Object.freeze({
    id: "perf-wibs-01",
    segment: "WIBS",
    content:
      "Di environment Production segmen WIBS, penjadwalan instalasi teknisi lapangan tidak tampil di papan kerja."
  }),
  Object.freeze({
    id: "perf-general-01",
    segment: "GENERAL",
    content:
      "Di environment Production segmen GENERAL, panduan eskalasi tiket lintas tim belum terdokumentasi."
  })
]);

const CLIENT_METRICS = Object.freeze([
  "time_to_citations_ms",
  "time_to_phase_drafting_ms",
  "time_to_phase_verifying_ms",
  "first_visible_text_ms",
  "e2e_ms"
]);

const SERVER_TIMING_KEYS = Object.freeze([
  "queue_wait_ms",
  "router_ms",
  "embed_ms",
  "qdrant_batch_ms",
  "rrf_admission_ms",
  "rerank_ms",
  "prompt_eval_ms",
  "llm_ttft_ms",
  "generation_ms",
  "verifier_ms"
]);

/** Nearest-rank percentile over an ascending array (single sample => p50 = p95 = max). */
export function percentile(sortedValues, p) {
  if (sortedValues.length === 0) return 0;
  const rank = Math.ceil((p / 100) * sortedValues.length);
  const index = Math.min(sortedValues.length - 1, Math.max(0, rank - 1));
  return sortedValues[index];
}

function round1(value) {
  return Math.round(value * 10) / 10;
}

function summarize(values) {
  const sorted = values.filter((v) => Number.isFinite(v)).sort((a, b) => a - b);
  if (sorted.length === 0) return { p50: 0, p95: 0, max: 0, samples: 0 };
  return {
    p50: round1(percentile(sorted, 50)),
    p95: round1(percentile(sorted, 95)),
    max: round1(sorted[sorted.length - 1]),
    samples: sorted.length
  };
}

/** Synthetic authenticated user identifiers (mock mode only; never sent anywhere). */
const SYNTHETIC_USERS = Object.freeze([
  "perf-synthetic-user-1",
  "perf-synthetic-user-2",
  "perf-synthetic-user-3",
  "perf-synthetic-user-4"
]);

/**
 * Mirrors the engine's turn gate (`ApiState::try_begin_turn`): one in-flight turn per session,
 * `maxPerUser` per user, `maxGlobal` globally. Returns 429 outcome reasons instead of throwing.
 */
export class MockTurnGate {
  constructor({ maxPerUser, maxGlobal }) {
    this.maxPerUser = maxPerUser;
    this.maxGlobal = maxGlobal;
    this.inFlight = new Map();
  }

  begin(sessionId, userId) {
    if (this.inFlight.has(sessionId)) {
      return { ok: false, status: 409, reason: "TURN_IN_FLIGHT" };
    }
    let perUser = 0;
    for (const entry of this.inFlight.values()) {
      if (entry.userId === userId) perUser += 1;
    }
    if (perUser >= this.maxPerUser) {
      return { ok: false, status: 429, reason: "USER_TURNS_IN_FLIGHT" };
    }
    if (this.inFlight.size >= this.maxGlobal) {
      return { ok: false, status: 429, reason: "GLOBAL_TURNS_IN_FLIGHT" };
    }
    this.inFlight.set(sessionId, { userId });
    return { ok: true, status: 200 };
  }

  end(sessionId) {
    this.inFlight.delete(sessionId);
  }
}

function sseFrame(name, data) {
  return `event: ${name}\ndata: ${JSON.stringify(data)}\n\n`;
}

/**
 * Deterministic in-process turn simulator. Produces an ordered schedule of SSE frames
 * (same wire shape as `api/sse.rs`) and the matching synthetic `triage_perf` log sample.
 */
function simulateTurn({ cacheMode, concurrency, sampleIndex, queryIndex, query }) {
  const scale = 1 + 0.07 * (concurrency - 1);
  const jitter = (n) => ((sampleIndex * 5 + queryIndex * 7 + n * 3) % 9) * 0.5;
  const warm = cacheMode === "warm_cache";
  const retrieveMs = (warm ? 16 : 148) * scale + jitter(1);
  const draftMs = (warm ? 210 : 520) * scale + jitter(2);
  const verifyMs = (warm ? 58 : 120) * scale + jitter(3);
  const tailMs = 9;

  const tRetrieving = 1;
  const tCitations = round1(tRetrieving + retrieveMs);
  const tDrafting = round1(tCitations + 1);
  const tVerifying = round1(tDrafting + draftMs);
  const tToken = round1(tVerifying + verifyMs);
  const tDone = round1(tToken + tailMs);

  const turnIndex = 0;
  const frames = [
    {
      at: tRetrieving,
      name: "status",
      data: { phase: "retrieving_sop", label: "Mencari SOP", turn_index: turnIndex }
    },
    {
      at: round1(tRetrieving + 0.4),
      name: "stage",
      data: { stage: "CONFIRM", previous_stage: "ANALYZE", fast_path: false, turn_index: turnIndex }
    },
    {
      at: round1(tCitations - 0.2),
      name: "citations",
      data: { status: "matched", hits: [{ doc_id: query.id, doc_version: 1 }] }
    },
    {
      at: tDrafting,
      name: "status",
      data: { phase: "drafting_answer", label: "Menyusun jawaban", turn_index: turnIndex }
    },
    {
      at: tVerifying,
      name: "status",
      data: { phase: "verifying_grounding", label: "Memverifikasi terhadap SOP", turn_index: turnIndex }
    },
    {
      at: tToken,
      name: "token",
      data: { delta: "Langkah simulasi terverifikasi sesuai SOP aktif." }
    },
    {
      at: round1(tToken + 1),
      name: "suggestions",
      data: { items: ["Lanjutkan verifikasi manual"] }
    },
    {
      at: tDone,
      name: "done",
      data: {
        request_id: `mock-${sampleIndex}`,
        trace_id: null,
        stage: "CONFIRM",
        verdict_kind: null,
        audit_seq: null,
        partial: false
      }
    }
  ];

  const wire = frames.map((frame) => sseFrame(frame.name, frame.data)).join("");
  const serverSample = {
    queue_wait_ms: warm ? 1 : 2,
    router_ms: 2 + (queryIndex % 3),
    embed_ms: warm ? 1 : Math.round(88 + queryIndex * 4 + jitter(4)),
    embed_cache_hit: warm,
    qdrant_batch_ms: Math.round((warm ? 21 : 27) * scale + queryIndex),
    rrf_admission_ms: 3 + (sampleIndex % 3),
    rerank_ms: 0,
    prompt_eval_ms: round1((warm ? 118 : 412) * scale),
    llm_ttft_ms: round1((warm ? 131 : 438) * scale),
    generation_ms: round1(draftMs),
    tokens_per_sec: round1(warm ? 37.4 : 21.6),
    verifier_ms: round1(verifyMs),
    prompt_cache_hit_ratio: warm ? 0.71 : null
  };

  return { frames, wire, serverSample, milestones: { tRetrieving, tCitations, tDrafting, tVerifying, tToken, tDone } };
}

/** Client-observed frame arrival times, keyed by the canonical parser's status phases. */
function deriveClientTimings(parsed, milestones) {
  const seen = new Set(parsed.statuses.map((status) => status.phase));
  return {
    time_to_citations_ms: milestones.tCitations,
    time_to_phase_drafting_ms: seen.has("drafting_answer") ? milestones.tDrafting : milestones.tDone,
    time_to_phase_verifying_ms: seen.has("verifying_grounding")
      ? milestones.tVerifying
      : milestones.tDone,
    first_visible_text_ms: milestones.tToken,
    e2e_ms: milestones.tDone
  };
}

async function runMockProfile(mockOptions = {}) {
  const maxPerUser = PERFORMANCE_CONFIG.max_concurrent_turns_per_user;
  const maxGlobal = mockOptions.maxGlobalConcurrency ?? PERFORMANCE_CONFIG.max_concurrent_turns_global;
  const matrix = [];
  const serverSamples = [];

  for (const cacheMode of CACHE_MODES) {
    for (const concurrency of CONCURRENCY_LEVELS) {
      const gate = new MockTurnGate({ maxPerUser, maxGlobal });
      const outcomes = {
        ok_200_complete: 0,
        rate_limited_429: 0,
        timeout_504_or_turn_timeout: 0,
        sse_error_or_partial: 0,
        http_401: 0,
        refresh_failed: 0
      };
      const metricSamples = Object.fromEntries(CLIENT_METRICS.map((metric) => [metric, []]));
      let preVerifyTokenLeaks = 0;
      let protocolMismatches = 0;
      const usersUsed = new Set();

      // Wave: distinct session + distinct synthetic user per request (Audit A2, 0 per-user throttling).
      const wave = [];
      for (let slot = 0; slot < concurrency; slot += 1) {
        const queryIndex = slot % PERF_QUERIES.length;
        const user = SYNTHETIC_USERS[slot % SYNTHETIC_USERS.length];
        const sessionId = `mock-session-${cacheMode}-${concurrency}-${slot}`;
        const gateResult = gate.begin(sessionId, user);
        if (!gateResult.ok) {
          if (gateResult.status === 429) outcomes.rate_limited_429 += 1;
          else outcomes.sse_error_or_partial += 1;
          continue;
        }
        usersUsed.add(user);
        wave.push({ slot, queryIndex, sessionId, user });
      }

      // Audit A2 overflow probe: a 5th turn while the C=4 wave is in flight must be RECORDED as a
      // 429 outcome (global cap = 4), never dropped from the report.
      let requestsAttempted = concurrency;
      if (mockOptions.injectOverflow429Probe && cacheMode === "warm_cache" && concurrency === 4) {
        requestsAttempted += 1;
        const probe = gate.begin(
          `mock-session-overflow-${cacheMode}-${concurrency}`,
          SYNTHETIC_USERS[1]
        );
        if (!probe.ok && probe.status === 429) {
          outcomes.rate_limited_429 += 1;
        } else if (probe.ok) {
          gate.end(`mock-session-overflow-${cacheMode}-${concurrency}`);
        }
      }

      for (const entry of wave) {
        const query = buildWaveQuery(PERF_QUERIES[entry.queryIndex], concurrency, entry.slot);
        const turn = simulateTurn({
          cacheMode,
          concurrency,
          sampleIndex: entry.slot,
          queryIndex: entry.queryIndex,
          query
        });
        const parsed = parseSseStream(turn.wire);
        // Parser parity: a well-formed mock turn must yield done + no parse errors + visible text.
        const outcome = classifySseTurnOutcome(parsed);
        if (outcome !== "ok_200_complete") {
          outcomes[outcome] += 1;
        } else if (parsed.tokens.length === 0) {
          outcomes.sse_error_or_partial += 1;
        } else {
          outcomes.ok_200_complete += 1;
        }
        // D2 security invariant: 0 token frames before `verifying_grounding`.
        const verifyingFrame = turn.frames.find(
          (frame) => frame.name === "status" && frame.data.phase === "verifying_grounding"
        );
        const firstTokenFrame = turn.frames.find((frame) => frame.name === "token");
        if (
          verifyingFrame !== undefined &&
          firstTokenFrame !== undefined &&
          firstTokenFrame.at < verifyingFrame.at
        ) {
          preVerifyTokenLeaks += 1;
        }
        if (
          hasStatusProtocolMismatch(parsed.statuses) ||
          parsed.statuses.map((status) => status.phase).join(",") !== LOCKED_TURN_PHASES.join(",")
        ) {
          protocolMismatches += 1;
        }
        const clientTimings = deriveClientTimings(parsed, turn.milestones);
        for (const metric of CLIENT_METRICS) {
          metricSamples[metric].push(clientTimings[metric]);
        }
        serverSamples.push({ cacheMode, concurrency, ...turn.serverSample });
        gate.end(entry.sessionId);
      }

      const clientTimings = Object.fromEntries(
        CLIENT_METRICS.map((metric) => [metric, summarize(metricSamples[metric])])
      );
      matrix.push({
        cache_mode: cacheMode,
        concurrency,
        distinct_users_used: usersUsed.size,
        requests_attempted: requestsAttempted,
        outcomes,
        client_timings_ms: clientTimings,
        security_invariants: {
          pre_verify_token_leaks: preVerifyTokenLeaks,
          status_protocol_mismatches: protocolMismatches
        }
      });
    }
  }

  return {
    matrix,
    serverSamples,
    distinctUsersConfigured: SYNTHETIC_USERS.length,
    warnings: []
  };
}

function summarizeServerSamples(samples, source) {
  const timings = {};
  for (const key of SERVER_TIMING_KEYS) {
    timings[key] = summarize(samples.map((sample) => sample[key]));
  }
  const hits = samples.filter((sample) => sample.embed_cache_hit === true).length;
  const ratios = samples
    .map((sample) => sample.prompt_cache_hit_ratio)
    .filter((value) => typeof value === "number" && Number.isFinite(value));
  return {
    source,
    samples: samples.length,
    embed_cache_hit_rate: samples.length === 0 ? 0 : round1((hits / samples.length) * 100) / 100,
    timings_ms: timings,
    tokens_per_sec: summarize(samples.map((sample) => sample.tokens_per_sec)),
    prompt_cache_hit_ratio: ratios.length === 0 ? null : summarize(ratios)
  };
}

/**
 * Parses `target=triage_perf` log lines into numeric-only server samples.
 * Supports both `tracing_subscriber::fmt()` plain-text `key=value` lines (including ANSI escapes
 * and Rust Debug `Some(...)`/`None` optional fields) and JSON-formatted log lines.
 * Unmeasured (`None`) fields stay `null` so `summarize()` excludes them instead of fabricating 0.
 */
export function parseServerLog(text) {
  const samples = [];
  const stripAnsi = (raw) => raw.replace(/\x1b\[[0-9;]*m/g, "");
  const numeric = (value) => {
    if (typeof value === "number") {
      return Number.isFinite(value) && value >= 0 ? value : null;
    }
    if (typeof value === "string") {
      let cleaned = value.trim();
      if (cleaned.startsWith('"') && cleaned.endsWith('"') && cleaned.length >= 2) {
        cleaned = cleaned.slice(1, -1).trim();
      }
      if (cleaned === "" || cleaned === "None" || cleaned === "null") {
        return null;
      }
      const someMatch = /^Some\((.+)\)$/.exec(cleaned);
      if (someMatch) {
        cleaned = someMatch[1].trim();
      }
      cleaned = cleaned.replace(/ms$/i, "").trim();
      if (!/^(?:\d+(?:\.\d+)?|\.\d+)(?:[eE][+-]?\d+)?$/.test(cleaned)) {
        return null;
      }
      const parsed = Number(cleaned);
      return Number.isFinite(parsed) && parsed >= 0 ? parsed : null;
    }
    return null;
  };
  const extractFields = (line) => {
    const start = line.indexOf("{");
    if (start >= 0) {
      try {
        const record = JSON.parse(line.slice(start));
        if (record && typeof record === "object") {
          return record.fields && typeof record.fields === "object" ? record.fields : record;
        }
      } catch {
        // Fall through to plain-text `key=value` parsing.
      }
    }
    const fields = {};
    const kvPattern = /\b([a-z][a-z0-9_]*)=("(?:\\.|[^"])*"|\S+)/g;
    for (const match of line.matchAll(kvPattern)) {
      fields[match[1]] = match[2];
    }
    return Object.keys(fields).length > 0 ? fields : null;
  };

  for (const rawLine of String(text ?? "").split(/\r?\n/)) {
    const line = stripAnsi(rawLine);
    if (!line.includes("triage_perf")) continue;
    const fields = extractFields(line);
    if (!fields) continue;
    const sample = {};
    let present = 0;
    for (const key of [
      "queue_wait_ms",
      "router_ms",
      "embed_ms",
      "qdrant_batch_ms",
      "rrf_admission_ms",
      "rerank_ms",
      "prompt_eval_ms",
      "llm_ttft_ms",
      "generation_ms",
      "verifier_ms",
      "tokens_per_sec",
      "prompt_cache_hit_ratio"
    ]) {
      const value = numeric(fields[key]);
      sample[key] = value;
      if (value !== null) present += 1;
    }
    if (present === 0) continue;
    const cacheHit = fields.embed_cache_hit;
    if (cacheHit === true || cacheHit === "true" || cacheHit === "Some(true)") {
      sample.embed_cache_hit = true;
    } else if (cacheHit === false || cacheHit === "false" || cacheHit === "Some(false)") {
      sample.embed_cache_hit = false;
    } else {
      sample.embed_cache_hit = null;
    }
    samples.push(sample);
  }
  return samples;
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

function isNonEmptyString(value) {
  return typeof value === "string" && value.trim().length > 0;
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

// Match the compaction probe's expiry margin. Slots sharing a user must never
// submit the same rotating refresh token concurrently.
const REFRESH_SKEW_MS = 60_000;
class AuthError extends Error {}

async function refreshAuth(baseUrl, auth) {
  if (!auth.refresh_token) throw new AuthError("refresh_failed");
  const response = await fetch(baseUrl + "/api/v1/auth/refresh", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ refresh_token: auth.refresh_token })
  }).catch(() => null);
  const body = await response?.json().catch(() => null);
  if (!response?.ok || !isNonEmptyString(body?.access_token)) {
    throw new AuthError("refresh_failed");
  }
  Object.assign(auth, tokenPair(body, auth.refresh_token));
}

async function authenticatedPost(baseUrl, auth, path, body, stream = false) {
  const refresh = () => auth.pending ??= refreshAuth(baseUrl, auth).finally(() => {
    auth.pending = null;
  });
  if (auth.pending) await auth.pending;
  else if (auth.refresh_token && auth.expiresAtMs !== null && Date.now() >= auth.expiresAtMs - REFRESH_SKEW_MS) {
    await refresh();
  }
  for (let attempt = 0; ; attempt++) {
    const token = auth.access_token;
    const headers = { Authorization: "Bearer " + token };
    if (stream) headers.Accept = "text/event-stream";
    // Logout must rebuild its body after rotation.
    const payload = typeof body === "function" ? body() : body;
    if (payload) headers["Content-Type"] = "application/json";
    const response = await fetch(baseUrl + "/api/v1" + path, {
      method: "POST", headers, body: JSON.stringify(payload)
    });
    if (response.status !== 401) return response;
    await response.body?.cancel();
    if (attempt === 1) throw new AuthError("http_401");
    // A sibling slot may have refreshed while this request was in flight.
    if (auth.access_token === token) await refresh();
  }
}

async function runLiveProfile(options = {}) {
  const baseUrl = (process.env.E2E_BASE_URL || "").replace(/\/+$/, "");
  if (!baseUrl) {
    throw new Error("E2E_BASE_URL is required for --live mode");
  }
  const rawUsers = process.env.E2E_PERF_USERS || "";
  const pairs = rawUsers
    .split(",")
    .map((pair) => pair.trim())
    .filter((pair) => pair.includes(":"))
    .map((pair) => {
      const idx = pair.indexOf(":");
      return { username: pair.slice(0, idx), password: pair.slice(idx + 1) };
    });
  if (pairs.length === 0) {
    throw new Error("E2E_PERF_USERS (user:pass pairs) is required for --live mode");
  }
  const users = pairs.slice(0, PERF_QUERIES.length);
  const warnings = [];
  if (users.length < 2) {
    const warning =
      `E2E_PERF_USERS configured only ${users.length} distinct user(s); C=4 will hit MAX_CONCURRENT_TURNS_PER_USER=3 throttling`;
    warnings.push(warning);
    console.error(`[perf-profile WARN] ${warning}`);
  } else if (users.length < PERFORMANCE_CONFIG.distinct_users_configured) {
    warnings.push(
      `E2E_PERF_USERS configured ${users.length} distinct users (recommended ${PERFORMANCE_CONFIG.distinct_users_configured} for full 1-user-per-slot C=4 isolation)`
    );
  }
  const auths = [];
  for (const user of users) {
    const response = await fetch(`${baseUrl}/api/v1/auth/login`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ username: user.username, password: user.password })
    });
    const body = await response.json().catch(() => null);
    if (!response.ok || !body?.access_token) {
      throw new Error(`login failed with HTTP ${response.status}`);
    }
    auths.push(tokenPair(body));
  }

  const matrix = [];
  for (const cacheMode of CACHE_MODES) {
    for (const concurrency of CONCURRENCY_LEVELS) {
      const outcomes = {
        ok_200_complete: 0,
        rate_limited_429: 0,
        timeout_504_or_turn_timeout: 0,
        sse_error_or_partial: 0,
        http_401: 0,
        refresh_failed: 0
      };
      const metricSamples = Object.fromEntries(CLIENT_METRICS.map((metric) => [metric, []]));
      let preVerifyTokenLeaks = 0;
      let statusProtocolMismatches = 0;
      const usersUsed = new Set();

      const requests = [];
      const runOne = async (slot) => {
        const userIndex = slot % auths.length;
        const query = buildWaveQuery(PERF_QUERIES[slot % PERF_QUERIES.length], concurrency, slot);
        const auth = auths[userIndex];
        usersUsed.add(userIndex);
        const record = { slot, outcome: "sse_error_or_partial" };
        requests[slot] = record;
        let sessionId = null;
        try {
          const created = await authenticatedPost(baseUrl, auth, "/sessions", { segment: query.segment });
          if (created.status === 504) {
            record.outcome = "timeout_504_or_turn_timeout";
            return;
          }
          if (created.status === 429) {
            record.outcome = "rate_limited_429";
            return;
          }
          const createdBody = await created.json().catch(() => null);
          sessionId = createdBody?.session_id ?? null;
          if (created.status !== 201 || !sessionId) {
            return;
          }
          // `cold_cache` uses a per-(concurrency, slot) variant so earlier waves never pre-warm
          // later waves; `warm_cache` repeats the exact same variant immediately after.
          const started = performance.now();
          const response = await authenticatedPost(
            baseUrl, auth, `/sessions/${sessionId}/messages?stream=true`, { content: query.content }, true
          );
          if (response.status === 429) {
            record.outcome = "rate_limited_429";
            return;
          }
          if (response.status === 504) {
            record.outcome = "timeout_504_or_turn_timeout";
            return;
          }
          if (!response.ok || !response.body) {
            return;
          }
          let citationsAt = null;
          let draftingAt = null;
          let verifyingAt = null;
          let firstTokenAt = null;
          let doneAt = null;
          const parsed = await parseSseStreamFromStream(response.body, {
            onEvent: (eventName, payload) => {
              const at = round1(performance.now() - started);
              if (eventName === "citations" && citationsAt === null) {
                citationsAt = at;
              } else if (eventName === "status") {
                if (payload?.phase === "drafting_answer" && draftingAt === null) {
                  draftingAt = at;
                } else if (payload?.phase === "verifying_grounding" && verifyingAt === null) {
                  verifyingAt = at;
                }
              } else if (
                (eventName === "token" ||
                  (eventName === "notice" && payload?.code === "REPLY_SANITIZED")) &&
                firstTokenAt === null
              ) {
                firstTokenAt = at;
              } else if (eventName === "done" && doneAt === null) {
                doneAt = at;
              }
            }
          });
          if (SSE_ERROR_CODES.has(parsed.error?.code)) record.error_code = parsed.error.code;
          record.outcome = classifySseTurnOutcome(parsed);
          if (record.outcome !== "ok_200_complete") {
            return;
          }
          if (verifyingAt !== null && firstTokenAt !== null && firstTokenAt < verifyingAt) {
            preVerifyTokenLeaks += 1;
          }
          if (hasStatusProtocolMismatch(parsed.statuses)) {
            statusProtocolMismatches += 1;
          }
          const e2e = doneAt ?? round1(performance.now() - started);
          const pushIf = (metric, value) => {
            if (value !== null) metricSamples[metric].push(value);
          };
          pushIf("time_to_citations_ms", citationsAt);
          pushIf("time_to_phase_drafting_ms", draftingAt);
          pushIf("time_to_phase_verifying_ms", verifyingAt);
          pushIf("first_visible_text_ms", firstTokenAt);
          pushIf("e2e_ms", e2e);
        } catch (error) {
          if (error instanceof AuthError) record.outcome = error.message;
        } finally {
          outcomes[record.outcome] += 1;
          if (sessionId !== null) {
            try {
              await authenticatedPost(baseUrl, auth, `/sessions/${sessionId}/close`);
            } catch (error) {
              if (error instanceof AuthError) record.close_error = error.message;
            }
          }
        }
      };

      const slots = Array.from({ length: concurrency }, (_, slot) => slot);
      // `cold_cache` and `warm_cache` execute consecutive waves over per-(concurrency, slot) query
      // variants so `cold_cache` C=2/C=4 never reuse `cold_cache` C=1 embedder cache entries, while
      // `warm_cache` repeats the exact same wave query text.
      for (let offset = 0; offset < slots.length; offset += concurrency) {
        await Promise.all(slots.slice(offset, offset + concurrency).map(runOne));
      }
      matrix.push({
        cache_mode: cacheMode,
        concurrency,
        distinct_users_used: usersUsed.size,
        requests_attempted: concurrency,
        outcomes,
        requests,
        client_timings_ms: Object.fromEntries(
          CLIENT_METRICS.map((metric) => [metric, summarize(metricSamples[metric])])
        ),
        security_invariants: {
          pre_verify_token_leaks: preVerifyTokenLeaks,
          status_protocol_mismatches: statusProtocolMismatches
        }
      });
    }
  }

  for (const auth of auths) {
    try {
      await authenticatedPost(baseUrl, auth, "/auth/logout", () =>
        auth.refresh_token ? { refresh_token: auth.refresh_token } : undefined
      );
    } catch (error) {
      if (error instanceof AuthError) warnings.push("logout: " + error.message);
    }
  }

  return {
    matrix,
    serverSamples: [],
    distinctUsersConfigured: users.length,
    warnings
  };
}

/**
 * Runs the profiling matrix. `mock: true` runs the deterministic simulator and labels the
 * report `mode: "mock_harness_only"`; otherwise the live server at `E2E_BASE_URL` is used.
 */
export async function runPerfProfile(options = {}) {
  const mock = options.mock === true;
  const mockOptions = options.mockOptions ?? {};
  const { matrix, serverSamples, distinctUsersConfigured, warnings } = mock
    ? await runMockProfile(mockOptions)
    : await runLiveProfile(options);

  let serverSummary;
  if (typeof options.serverLogText === "string") {
    serverSummary = summarizeServerSamples(parseServerLog(options.serverLogText), "server_log_triage_perf");
  } else if (typeof options.serverLogPath === "string") {
    const text = readFileSync(options.serverLogPath, "utf8");
    serverSummary = summarizeServerSamples(parseServerLog(text), "server_log_triage_perf");
  } else if (mock) {
    serverSummary = summarizeServerSamples(serverSamples, "mock_simulated_triage_perf_log");
  } else {
    serverSummary = {
      source: "unavailable",
      samples: 0,
      embed_cache_hit_rate: 0,
      timings_ms: Object.fromEntries(SERVER_TIMING_KEYS.map((key) => [key, summarize([])])),
      tokens_per_sec: summarize([]),
      prompt_cache_hit_ratio: null
    };
  }

  return {
    mode: mock ? "mock_harness_only" : "live",
    notice: mock
      ? "Deterministic in-process simulator: NOT a measurement of live hardware."
      : "Live measurement against E2E_BASE_URL; hardware profile must be recorded with the run.",
    server_config: {
      max_concurrent_turns_per_user: PERFORMANCE_CONFIG.max_concurrent_turns_per_user,
      max_concurrent_turns_global: PERFORMANCE_CONFIG.max_concurrent_turns_global,
      distinct_users_configured: distinctUsersConfigured,
      one_session_per_request: PERFORMANCE_CONFIG.one_session_per_request,
      warnings,
      prd_targets: {
        retrieval_p95_ms: PERFORMANCE_CONFIG.prd_targets.retrieval_p95_ms,
        gpu_llm_ttft_p95_ms: PERFORMANCE_CONFIG.prd_targets.gpu_llm_ttft_p95_ms
      },
      concurrency_levels: [...CONCURRENCY_LEVELS],
      cache_modes: [...CACHE_MODES],
      notes: [
        "C=4 uses 4 distinct synthetic authenticated users so MAX_CONCURRENT_TURNS_PER_USER=3 never throttles the wave",
        "every request opens its own session (one in-flight turn per session)",
        "429 responses are counted as rate_limited_429 outcomes, never discarded",
        "CPU/UAT observations are reported separately and never lower the PRD GPU targets"
      ]
    },
    query_corpus: {
      count: PERF_QUERIES.length,
      ids: PERF_QUERIES.map((query) => query.id),
      segments: PERF_QUERIES.map((query) => query.segment)
    },
    matrix,
    server_timings_summary: serverSummary
  };
}

function parseCliArgs(argv) {
  const options = { mock: false, live: false, serverLog: undefined };
  for (let index = 0; index < argv.length; index += 1) {
    const arg = argv[index];
    if (arg === "--mock") options.mock = true;
    else if (arg === "--live") options.live = true;
    else if (arg === "--server-log") {
      options.serverLog = argv[index + 1];
      index += 1;
    }
  }
  return options;
}

async function main() {
  const args = parseCliArgs(process.argv.slice(2));
  if (!args.mock && !args.live) {
    console.error("usage: node evals/load/p2_13_perf_profile.mjs --mock [--server-log path] | --live");
    process.exitCode = 2;
    return;
  }
  const report = await runPerfProfile({
    mock: args.mock,
    mockOptions: { maxGlobalConcurrency: PERFORMANCE_CONFIG.max_concurrent_turns_global, injectOverflow429Probe: true },
    serverLogPath: args.serverLog
  });
  console.log(JSON.stringify(report, null, 2));
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  main().catch((error) => {
    console.error(error instanceof Error ? error.message : "perf_profile_failed");
    process.exitCode = 1;
  });
}
