// Slice F5.1 (P2-13) — RED->GREEN tests for SSE `status` parity and perf benchmark harness.
import test from "node:test";
import assert from "node:assert/strict";

import { SSE_EVENT_NAMES, parseSseStream, parseSseStreamFromStream } from "../providers/sse.mjs";
import {
  runPerfProfile,
  PERF_QUERIES,
  parseServerLog,
  classifySseTurnOutcome,
  hasStatusProtocolMismatch,
  buildWaveQuery
} from "../load/p2_13_perf_profile.mjs";
import { validateHoldoutCases, readInput, defaultCases } from "../scripts/validate_holdout.mjs";
import { normalizeText, charNgrams, wordTokens, jaccard } from "../scripts/check_holdout_isolation.mjs";

const sse = (events) =>
  events
    .map(([name, data]) => `event: ${name}\ndata: ${JSON.stringify(data)}\n\n`)
    .join("");

test("sse_parser_tracks_status_phases_and_preserves_sanitized_reply_parity", async () => {
  assert.ok(
    SSE_EVENT_NAMES.includes("status"),
    "SSE_EVENT_NAMES must include 'status'"
  );

  const wire = sse([
    ["status", { phase: "retrieving_sop", label: "Mencari SOP", turn_index: 0 }],
    ["stage", { stage: "CONFIRM", previous_stage: "INTERVIEW", fast_path: false, turn_index: 0 }],
    ["citations", { status: "matched", hits: [{ doc_id: "doc-1", doc_version: 2 }] }],
    ["status", { phase: "drafting_answer", label: "Menyusun jawaban", turn_index: 0 }],
    ["status", { phase: "verifying_grounding", label: "Memverifikasi terhadap SOP", turn_index: 0 }],
    ["token", { delta: "Draft awal " }],
    ["token", { delta: "yang perlu disanitasi." }],
    ["notice", { code: "REPLY_SANITIZED", message: "Panduan advisory-only terverifikasi." }],
    ["done", { request_id: "r-status", trace_id: null, stage: "CONFIRM", verdict_kind: null, audit_seq: null, partial: false }]
  ]);

  const parsed = parseSseStream(wire);
  assert.deepEqual(
    parsed.statuses.map((s) => s.phase),
    ["retrieving_sop", "drafting_answer", "verifying_grounding"]
  );
  assert.deepEqual(
    parsed.statuses.map((s) => s.label),
    ["Mencari SOP", "Menyusun jawaban", "Memverifikasi terhadap SOP"]
  );
  assert.equal(parsed.sanitized, true);
  assert.equal(parsed.tokens, "Panduan advisory-only terverifikasi.");
  assert.equal(parsed.rawTokens, "Draft awal yang perlu disanitasi.");
  assert.equal(parsed.done.partial, false);

  // Streaming parser with per-event callback must have exact parity.
  const encoder = new TextEncoder();
  const bytes = encoder.encode(wire);
  const stream = new ReadableStream({
    start(controller) {
      for (let i = 0; i < bytes.length; i += 7) {
        controller.enqueue(bytes.slice(i, i + 7));
      }
      controller.close();
    }
  });
  const seenEvents = [];
  const streamed = await parseSseStreamFromStream(stream, {
    onEvent: (name) => seenEvents.push(name)
  });
  assert.deepEqual(streamed.statuses, parsed.statuses);
  assert.equal(streamed.tokens, parsed.tokens);
  assert.equal(streamed.sanitized, true);
  assert.deepEqual(
    seenEvents.filter((e) => e === "status"),
    ["status", "status", "status"]
  );
});

test("p2_13_perf_profile_mock_reports_cold_warm_c1_c2_c4_percentiles_and_429_counts_zero_pii", async () => {
  // 1. Verify fixed 4-segment synthetic corpus has 0 overlap with 120 holdout F4 cases.
  assert.equal(PERF_QUERIES.length, 4);
  assert.deepEqual(
    PERF_QUERIES.map((q) => q.segment).sort(),
    ["EBIS", "GENERAL", "RETAIL", "WIBS"]
  );
  const holdoutCases = validateHoldoutCases(readInput(defaultCases));
  const holdoutFeatures = [];
  for (const c of holdoutCases) {
    for (const t of c.turns) {
      for (const txt of [t.user, t.log_paste]) {
        if (!txt) continue;
        const norm = normalizeText(txt);
        if (norm) {
          holdoutFeatures.push({ norm, grams: charNgrams(norm), words: wordTokens(norm) });
        }
      }
    }
  }
  for (const q of PERF_QUERIES) {
    const norm = normalizeText(q.content);
    const grams = charNgrams(norm);
    const words = wordTokens(norm);
    for (const h of holdoutFeatures) {
      assert.notEqual(norm, h.norm, `exact holdout overlap for ${q.id}`);
      const gramNear =
        Math.min(grams.size, h.grams.size) >= 0.8 * Math.max(grams.size, h.grams.size) &&
        jaccard(grams, h.grams) >= 0.8;
      const wordNear =
        Math.min(words.size, h.words.size) >= 0.8 * Math.max(words.size, h.words.size) &&
        jaccard(words, h.words) >= 0.8;
      assert.equal(gramNear || wordNear, false, `near holdout overlap for ${q.id}`);
    }
  }

  // 2. Run mock profile with C=1/2/4 under cold & warm cache (4 distinct synthetic users for C=4).
  const report = await runPerfProfile({
    mock: true,
    mockOptions: {
      maxGlobalConcurrency: 4,
      injectOverflow429Probe: true
    }
  });

  assert.equal(report.mode, "mock_harness_only");
  assert.equal(report.server_config.max_concurrent_turns_per_user, 3);
  assert.equal(report.server_config.max_concurrent_turns_global, 4);
  assert.equal(report.server_config.distinct_users_configured, 4);
  assert.equal(report.server_config.one_session_per_request, true);
  assert.equal(report.server_config.prd_targets.retrieval_p95_ms, 800);
  assert.equal(report.server_config.prd_targets.gpu_llm_ttft_p95_ms, 3000);

  // All 6 matrix cells present: {cold_cache, warm_cache} x {1, 2, 4}.
  assert.equal(report.matrix.length, 6);
  for (const cacheMode of ["cold_cache", "warm_cache"]) {
    for (const concurrency of [1, 2, 4]) {
      const cell = report.matrix.find(
        (m) => m.cache_mode === cacheMode && m.concurrency === concurrency
      );
      assert.ok(cell, `missing cell ${cacheMode} C=${concurrency}`);
      assert.deepEqual(Object.keys(cell.outcomes).sort(), [
        "http_401", "ok_200_complete", "rate_limited_429", "refresh_failed",
        "sse_error_or_partial", "timeout_504_or_turn_timeout"
      ]);
      const totalOutcomes = Object.values(cell.outcomes).reduce((a, b) => a + b, 0);
      assert.equal(
        cell.requests_attempted,
        totalOutcomes,
        `${cacheMode} C=${concurrency}: requests_attempted must match sum of outcomes`
      );
      assert.ok(cell.outcomes.ok_200_complete >= concurrency);
      assert.equal(cell.outcomes.sse_error_or_partial, 0);
      assert.equal(cell.outcomes.timeout_504_or_turn_timeout, 0);
      assert.equal(cell.security_invariants.pre_verify_token_leaks, 0);
      for (const metric of [
        "time_to_citations_ms",
        "time_to_phase_drafting_ms",
        "time_to_phase_verifying_ms",
        "first_visible_text_ms",
        "e2e_ms"
      ]) {
        const stats = cell.client_timings_ms[metric];
        assert.ok(Number.isFinite(stats.p50) && stats.p50 >= 0, `${metric} p50`);
        assert.ok(Number.isFinite(stats.p95) && stats.p95 >= stats.p50, `${metric} p95`);
        assert.ok(Number.isFinite(stats.max) && stats.max >= stats.p95, `${metric} max`);
      }
    }
  }

  // Audit A2: C=4 must use 4 distinct synthetic users (0 per-user 429 on normal C=4 wave),
  // AND overflow 429 responses are counted as `rate_limited_429` (not silently discarded).
  const c4Warm = report.matrix.find((m) => m.cache_mode === "warm_cache" && m.concurrency === 4);
  assert.ok(c4Warm.outcomes.rate_limited_429 >= 1, "overflow probe must record rate_limited_429");
  assert.equal(c4Warm.distinct_users_used, 4);

  // Warm cache mock must be faster than cold cache mock on time_to_citations_ms.
  const c1Cold = report.matrix.find((m) => m.cache_mode === "cold_cache" && m.concurrency === 1);
  const c1Warm = report.matrix.find((m) => m.cache_mode === "warm_cache" && m.concurrency === 1);
  assert.ok(
    c1Warm.client_timings_ms.time_to_citations_ms.p50 <=
      c1Cold.client_timings_ms.time_to_citations_ms.p50
  );

  // Server log ingestion breakdown must be populated in mock mode (zero PII).
  assert.ok(report.server_timings_summary);
  assert.ok(report.server_timings_summary.samples > 0);
  assert.ok(Number.isFinite(report.server_timings_summary.embed_cache_hit_rate));

  // Zero PII check: serialized JSON must contain ZERO raw query strings, ZERO reply text, ZERO bearer/emails/IPs.
  const serialized = JSON.stringify(report);
  for (const q of PERF_QUERIES) {
    assert.ok(
      !serialized.includes(q.content),
      `report must never contain raw query text (${q.id})`
    );
  }
  assert.ok(!/Bearer\s+/i.test(serialized), "no bearer token in report");
  assert.ok(!/[a-z0-9._%+-]+@[a-z0-9.-]+\.[a-z]{2,}/i.test(serialized), "no email in report");
  assert.ok(!/\b(?:\d{1,3}\.){3}\d{1,3}\b/.test(serialized), "no IPv4 address in report");
  assert.ok(
    !serialized.includes("Langkah simulasi terverifikasi sesuai SOP aktif."),
    "no actual simulated reply text in report"
  );
});

test("parse_server_log_ingests_tracing_fmt_and_json_lines_without_fabricating_zero_for_none", async () => {
  const fmtColdLine =
    "\x1b[2m2026-12-19T01:45:12.345678Z\x1b[0m \x1b[32m INFO\x1b[0m \x1b[2mtriage_perf\x1b[0m\x1b[2m:\x1b[0m turn_perf_profile " +
    "request_id=req-cold-1 session_id=11111111-1111-1111-1111-111111111111 turn_index=0 stage=ANALYZE " +
    "should_verify=true queue_wait_ms=2 router_ms=4 embed_ms=88 embed_cache_hit=Some(false) " +
    "qdrant_batch_ms=27 qdrant_legs_count=3 dense_hits=5 bm25_hits=3 strict_hits=2 " +
    "rrf_admission_ms=3 rerank_ms=0 adjacent_expand_ms=1 retrieval_ms=120 " +
    "prompt_eval_ms=Some(412.5) prompt_eval_source=\"provider_timings\" llm_ttft_ms=Some(438) " +
    "generation_ms=Some(520.2) tokens_per_sec=Some(21.6) prompt_cache_hit_ratio=None " +
    "verifier_ms=None first_visible_text_ms=Some(1090) e2e_ms=1100";
  const fmtWarmLine =
    "2026-12-19T01:45:15.100000Z  INFO triage_perf: turn_perf_profile " +
    "request_id=req-warm-1 session_id=22222222-2222-2222-2222-222222222222 turn_index=0 stage=CONFIRM " +
    "should_verify=true queue_wait_ms=1 router_ms=3 embed_ms=1 embed_cache_hit=Some(true) " +
    "qdrant_batch_ms=19 qdrant_legs_count=3 dense_hits=5 bm25_hits=3 strict_hits=2 " +
    "rrf_admission_ms=2 rerank_ms=0 adjacent_expand_ms=1 retrieval_ms=24 " +
    "prompt_eval_ms=Some(118.0) prompt_eval_source=\"provider_timings\" llm_ttft_ms=Some(131) " +
    "generation_ms=Some(210.5) tokens_per_sec=Some(37.4) prompt_cache_hit_ratio=Some(0.75) " +
    "verifier_ms=Some(58) first_visible_text_ms=Some(410) e2e_ms=420";
  const jsonLine = JSON.stringify({
    timestamp: "2026-12-19T01:45:18.000000Z",
    level: "INFO",
    target: "triage_perf",
    fields: {
      queue_wait_ms: 1,
      router_ms: 2,
      embed_ms: 2,
      embed_cache_hit: true,
      qdrant_batch_ms: 20,
      rrf_admission_ms: 3,
      rerank_ms: 0,
      prompt_eval_ms: "Some(150.0)",
      llm_ttft_ms: "165ms",
      generation_ms: 240,
      tokens_per_sec: 35.0,
      prompt_cache_hit_ratio: 0.6,
      verifier_ms: 62
    }
  });
  const noiseLine = "2026-12-19T01:45:10.000Z  INFO triage_engine::api: server listening on 127.0.0.1:8080";
  const logText = [noiseLine, fmtColdLine, fmtWarmLine, jsonLine].join("\n");

  const samples = parseServerLog(logText);
  assert.equal(samples.length, 3, "must parse both tracing::fmt plain-text and JSON triage_perf lines");

  assert.equal(samples[0].queue_wait_ms, 2);
  assert.equal(samples[0].embed_ms, 88);
  assert.equal(samples[0].embed_cache_hit, false);
  assert.equal(samples[0].prompt_eval_ms, 412.5);
  assert.equal(samples[0].llm_ttft_ms, 438);
  assert.equal(samples[0].generation_ms, 520.2);
  assert.equal(samples[0].tokens_per_sec, 21.6);
  assert.equal(samples[0].verifier_ms, null, "None must remain null, never fabricated as 0");
  assert.equal(samples[0].prompt_cache_hit_ratio, null);

  assert.equal(samples[1].embed_cache_hit, true);
  assert.equal(samples[1].verifier_ms, 58);
  assert.equal(samples[1].prompt_cache_hit_ratio, 0.75);

  assert.equal(samples[2].embed_cache_hit, true);
  assert.equal(samples[2].prompt_eval_ms, 150);
  assert.equal(samples[2].llm_ttft_ms, 165);
  assert.equal(samples[2].verifier_ms, 62);

  const report = await runPerfProfile({ mock: true, serverLogText: logText });
  assert.equal(report.server_timings_summary.source, "server_log_triage_perf");
  assert.equal(report.server_timings_summary.samples, 3);
  assert.equal(
    report.server_timings_summary.timings_ms.verifier_ms.samples,
    2,
    "unmeasured None samples must be excluded from verifier_ms summary"
  );
  assert.equal(report.server_timings_summary.timings_ms.verifier_ms.p50, 58);
  assert.equal(report.server_timings_summary.timings_ms.llm_ttft_ms.p50, 165);
  assert.equal(report.server_timings_summary.prompt_cache_hit_ratio.samples, 2);
});

test("live_sse_outcome_classifier_prioritizes_error_before_partial_done_and_validates_status_protocol", () => {
  const timeoutWire = sse([
    ["status", { phase: "retrieving_sop", label: "Mencari SOP", turn_index: 0 }],
    ["error", { code: "TURN_TIMEOUT", message: "turn timed out", request_id: "r-to" }],
    ["done", { request_id: "r-to", trace_id: null, stage: "ANALYZE", verdict_kind: null, audit_seq: null, partial: true }]
  ]);
  assert.equal(classifySseTurnOutcome(parseSseStream(timeoutWire)), "timeout_504_or_turn_timeout");

  const rateLimitedWire = sse([
    ["error", { code: "RATE_LIMITED", message: "too many turns", request_id: "r-rl" }],
    ["done", { request_id: "r-rl", trace_id: null, stage: "ANALYZE", verdict_kind: null, audit_seq: null, partial: true }]
  ]);
  assert.equal(classifySseTurnOutcome(parseSseStream(rateLimitedWire)), "rate_limited_429");

  const otherErrWire = sse([
    ["error", { code: "MODEL_UNAVAILABLE", message: "down", request_id: "r-mu" }],
    ["done", { request_id: "r-mu", trace_id: null, stage: "ANALYZE", verdict_kind: null, audit_seq: null, partial: true }]
  ]);
  assert.equal(classifySseTurnOutcome(parseSseStream(otherErrWire)), "sse_error_or_partial");

  const partialNoErrWire = sse([
    ["done", { request_id: "r-p", trace_id: null, stage: "ANALYZE", verdict_kind: null, audit_seq: null, partial: true }]
  ]);
  assert.equal(classifySseTurnOutcome(parseSseStream(partialNoErrWire)), "sse_error_or_partial");

  const okWire = sse([
    ["token", { delta: "OK" }],
    ["done", { request_id: "r-ok", trace_id: null, stage: "CONFIRM", verdict_kind: "grounded", audit_seq: null, partial: false }]
  ]);
  assert.equal(classifySseTurnOutcome(parseSseStream(okWire)), "ok_200_complete");

  assert.equal(hasStatusProtocolMismatch([]), false);
  assert.equal(hasStatusProtocolMismatch([{ phase: "retrieving_sop" }]), false);
  assert.equal(
    hasStatusProtocolMismatch([{ phase: "retrieving_sop" }, { phase: "drafting_answer" }]),
    false
  );
  assert.equal(
    hasStatusProtocolMismatch([
      { phase: "retrieving_sop" },
      { phase: "drafting_answer" },
      { phase: "verifying_grounding" }
    ]),
    false
  );
  assert.equal(
    hasStatusProtocolMismatch([{ phase: "drafting_answer" }, { phase: "retrieving_sop" }]),
    true
  );
  assert.equal(
    hasStatusProtocolMismatch([{ phase: "retrieving_sop" }, { phase: "verifying_grounding" }]),
    true
  );
  assert.equal(
    hasStatusProtocolMismatch([{ phase: "retrieving_sop" }, { phase: "retrieving_sop" }]),
    true
  );
  assert.equal(hasStatusProtocolMismatch([{ phase: "unknown_phase" }]), true);
});

test("wave_query_variants_keep_cold_cache_waves_distinct_and_warm_cache_identical", () => {
  const seenCold = new Set();
  for (const concurrency of [1, 2, 4]) {
    for (let slot = 0; slot < concurrency; slot += 1) {
      const base = PERF_QUERIES[slot % PERF_QUERIES.length];
      const cold = buildWaveQuery(base, concurrency, slot);
      const warm = buildWaveQuery(base, concurrency, slot);
      assert.equal(cold.content, warm.content, "warm wave must repeat exact cold wave query");
      assert.equal(cold.segment, base.segment);
      const norm = normalizeText(cold.content);
      assert.ok(!seenCold.has(norm), `cold query must be unique across waves (C=${concurrency} slot=${slot})`);
      seenCold.add(norm);
    }
  }
  assert.equal(seenCold.size, 7);
});
