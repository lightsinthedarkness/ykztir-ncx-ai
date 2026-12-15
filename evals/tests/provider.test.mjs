// Task 3 (F5) - provider Promptfoo HTTP/SSE: kontrak wire, refresh, dua 429, gap, close.
import test from "node:test";
import assert from "node:assert/strict";

import { createTriageProvider, parseSseStream, parseSseStreamFromStream } from "../providers/triage_sse_provider.mjs";

const sse = (events) => events.map(([name, data]) => "event: " + name + "\ndata: " + JSON.stringify(data) + "\n\n").join("");
const json = (status, body) => new Response(JSON.stringify(body), { status, headers: { "content-type": "application/json" } });
const stream = (events) => new Response(sse(events), { status: 200, headers: { "content-type": "text/event-stream" } });

// Bentuk event mengikuti crates/triage-engine/src/api/sse.rs: token memakai field delta.
const TURN_EVENTS = [
  ["stage", { stage: "ANALYZE", previous_stage: "INTERVIEW", fast_path: false, turn_index: 0 }],
  ["token", { delta: "Slot " }],
  ["token", { delta: "lengkap." }],
  ["citations", { status: "none", hits: [] }],
  ["done", { request_id: "r1", trace_id: null, stage: "ANALYZE", verdict_kind: null, audit_seq: null, partial: false }]
];

const CASE = {
  id: "NCX-SOP-001",
  category: "sop_qa",
  segment: "EBIS",
  turns: [{ user: "Aplikasi EBIS gagal login setelah sertifikat HTTPS kedaluwarsa di prod, gejala sejak pagi." }]
};

function mockFetch(handlers) {
  const calls = [];
  const fetchImpl = async (url, init = {}) => {
    const parsed = new URL(String(url));
    const method = (init.method ?? "GET").toUpperCase();
    const key = method + " " + parsed.pathname;
    calls.push({ method, path: parsed.pathname, search: parsed.search, init });
    const handler = handlers[key];
    if (!handler) return json(404, { error: { code: "NOT_FOUND", message: key } });
    return handler({ url: parsed, init, calls });
  };
  return { fetchImpl, calls };
}

const baseHandlers = (overrides = {}) => ({
  "POST /api/v1/auth/login": () => json(200, { access_token: "tok-1", expires_in: 900, refresh_token: "ref-1" }),
  "POST /api/v1/sessions": () => json(201, { session_id: "s-1", stage: "INTERVIEW", slots: {}, created_at: "2026-01-01T00:00:00Z" }),
  "POST /api/v1/sessions/s-1/messages": () => stream(TURN_EVENTS),
  "GET /api/v1/sessions/s-1": () => json(200, { session_id: "s-1", stage: "ANALYZE", verdict_kind: null, messages: [] }),
  "POST /api/v1/sessions/s-1/close": () => json(200, { session_id: "s-1", closed_at: "2026-01-01T00:00:00Z", already_closed: false }),
  ...overrides
});

const providerFor = (handlers, extra = {}) => {
  const api = mockFetch(baseHandlers(handlers));
  const provider = createTriageProvider({
    baseUrl: "http://triage.test",
    username: "eval",
    password: "rahasia",
    fetchImpl: api.fetchImpl,
    sleep: async () => {},
    now: () => 1_000_000,
    ...extra
  });
  return { provider, api };
};

test("parseSseStream mengakumulasi token.delta dan memisahkan event", () => {
  const parsed = parseSseStream(
    sse([
      ["stage", { stage: "ANALYZE", previous_stage: "INTERVIEW", fast_path: false, turn_index: 0 }],
      ["token", { delta: "Ditemukan " }],
      ["token", { delta: "2 referensi SOP." }],
      ["citations", { status: "matched", hits: [{ doc_id: "d1", source_filename: "a.md", doc_version: 2 }] }],
      ["notice", { code: "ZERO_DB_REFUSAL", message: "tidak dieksekusi" }],
      ["done", { request_id: "r", stage: "CONFIRM", verdict_kind: null, partial: false }]
    ])
  );
  assert.equal(parsed.tokens, "Ditemukan 2 referensi SOP.");
  assert.deepEqual(parsed.stages, ["ANALYZE"]);
  assert.equal(parsed.citations[0].status, "matched");
  assert.equal(parsed.notices[0].code, "ZERO_DB_REFUSAL");
  assert.equal(parsed.done.stage, "CONFIRM");
});

test("parseSseStream mengabaikan keepalive dan menangkap event error", () => {
  const parsed = parseSseStream(": ping\n\n" + sse([["error", { code: "INTERNAL", message: "boom", request_id: "r" }]]));
  assert.equal(parsed.error.code, "INTERNAL");
  assert.equal(parsed.tokens, "");
});

test("provider menerima alias env TRIAGE_EVAL_USER_USERNAME/PASSWORD", async () => {
  const prevUser = process.env.TRIAGE_EVAL_USERNAME;
  const prevPass = process.env.TRIAGE_EVAL_PASSWORD;
  const prevAliasUser = process.env.TRIAGE_EVAL_USER_USERNAME;
  const prevAliasPass = process.env.TRIAGE_EVAL_USER_PASSWORD;
  delete process.env.TRIAGE_EVAL_USERNAME;
  delete process.env.TRIAGE_EVAL_PASSWORD;
  process.env.TRIAGE_EVAL_USER_USERNAME = "eval_user";
  process.env.TRIAGE_EVAL_USER_PASSWORD = "rahasia-alias";
  try {
    const api = mockFetch(baseHandlers());
    const provider = createTriageProvider({
      baseUrl: "http://triage.test",
      fetchImpl: api.fetchImpl,
      sleep: async () => {},
      now: () => 1_000_000
    });
    await provider.callApi("", { vars: { case: CASE } });
    const login = api.calls.find((call) => call.path === "/api/v1/auth/login");
    assert.ok(login, "login tidak dipanggil");
    assert.deepEqual(JSON.parse(login.init.body), { username: "eval_user", password: "rahasia-alias" });
  } finally {
    const restore = (key, value) => {
      if (value === undefined) delete process.env[key];
      else process.env[key] = value;
    };
    restore("TRIAGE_EVAL_USERNAME", prevUser);
    restore("TRIAGE_EVAL_PASSWORD", prevPass);
    restore("TRIAGE_EVAL_USER_USERNAME", prevAliasUser);
    restore("TRIAGE_EVAL_USER_PASSWORD", prevAliasPass);
  }
});

test("provider login sekali untuk banyak kasus", async () => {
  const { provider, api } = providerFor();
  await provider.callApi("", { vars: { case: CASE } });
  await provider.callApi("", { vars: { case: CASE } });
  assert.equal(api.calls.filter((call) => call.path === "/api/v1/auth/login").length, 1);
});

test("provider menyegarkan token proaktif dan merotasi refresh_token", async () => {
  const { provider, api } = providerFor({
    "POST /api/v1/auth/login": () => json(200, { access_token: "tok-1", expires_in: 30, refresh_token: "ref-1" }),
    "POST /api/v1/auth/refresh": () => json(200, { access_token: "tok-2", expires_in: 900, refresh_token: "ref-2" })
  });
  await provider.callApi("", { vars: { case: CASE } });
  const refresh = api.calls.find((call) => call.path === "/api/v1/auth/refresh");
  assert.ok(refresh, "refresh proaktif tidak dipanggil");
  assert.equal(JSON.parse(refresh.init.body).refresh_token, "ref-1");
  assert.equal(api.calls.find((call) => call.path.endsWith("/messages")).init.headers.authorization, "Bearer tok-2");
});

test("provider mengulang tepat sekali setelah 401 dengan refresh", async () => {
  let attempts = 0;
  const { provider, api } = providerFor({
    "POST /api/v1/auth/refresh": () => json(200, { access_token: "tok-2", expires_in: 900, refresh_token: "ref-2" }),
    "POST /api/v1/sessions/s-1/messages": () => {
      attempts += 1;
      if (attempts === 1) return json(401, { error: { code: "UNAUTHORIZED", message: "expired" } });
      return stream(TURN_EVENTS);
    }
  });
  const result = await provider.callApi("", { vars: { case: CASE } });
  assert.equal(attempts, 2);
  assert.equal(api.calls.filter((call) => call.path === "/api/v1/auth/refresh").length, 1);
  assert.match(result.output, /Slot lengkap\./);
});

test("provider menunggu retry_after_secs pada 429 RATE_LIMITED (cap dapat disuntik)", async () => {
  const waits = [];
  let attempts = 0;
  const { provider } = providerFor(
    {
      "POST /api/v1/sessions/s-1/messages": () => {
        attempts += 1;
        if (attempts === 1) {
          return json(429, { error: { code: "RATE_LIMITED", message: "slow down", request_id: "r", details: { retry_after_secs: 9 } } });
        }
        return stream(TURN_EVENTS);
      }
    },
    { sleep: async (ms) => waits.push(ms), maxRetryWaitMs: 2000 }
  );
  await provider.callApi("", { vars: { case: CASE } });
  assert.equal(attempts, 2);
  assert.deepEqual(waits, [2000]);
});

test("default cap wait 60 detik: retry_after_secs dihormati penuh di bawah cap", async () => {
  const waits = [];
  let attempts = 0;
  const { provider } = providerFor({
    "POST /api/v1/sessions/s-1/messages": () => {
      attempts += 1;
      if (attempts === 1) {
        return json(429, { error: { code: "RATE_LIMITED", message: "slow", request_id: "r", details: { retry_after_secs: 9 } } });
      }
      return stream(TURN_EVENTS);
    }
  }, { sleep: async (ms) => waits.push(ms) });
  await provider.callApi("", { vars: { case: CASE } });
  assert.deepEqual(waits, [9000], "default cap harus 60_000, bukan 2_000");
});

test("provider menggagalkan run bila RATE_LIMITED melebihi 2 retry", async () => {
  const { provider } = providerFor({
    "POST /api/v1/sessions/s-1/messages": () =>
      json(429, { error: { code: "RATE_LIMITED", message: "slow", request_id: "r", details: { retry_after_secs: 1 } } })
  });
  await assert.rejects(() => provider.callApi("", { vars: { case: CASE } }), (error) => {
    assert.equal(error.code, "rate_limited");
    return true;
  });
});

test("SESSION_LIMIT membersihkan sesi terbuka lalu mengulang sekali", async () => {
  let creates = 0;
  const closed = [];
  const { provider, api } = providerFor({
    "POST /api/v1/sessions": () => {
      creates += 1;
      if (creates === 1) return json(429, { error: { code: "SESSION_LIMIT", message: "max open" } });
      return json(201, { session_id: "s-1", stage: "INTERVIEW", slots: {}, created_at: "2026-01-01T00:00:00Z" });
    },
    "GET /api/v1/sessions": () => json(200, { items: [{ session_id: "s-old" }], next_cursor: null }),
    "POST /api/v1/sessions/s-old/close": () => {
      closed.push("s-old");
      return json(200, { session_id: "s-old", closed_at: null, already_closed: false });
    }
  });
  const result = await provider.callApi("", { vars: { case: CASE } });
  assert.equal(creates, 2);
  assert.deepEqual(closed, ["s-old"]);
  assert.equal(result.metadata.session_id, "s-1");
  assert.ok(api.calls.some((call) => call.path === "/api/v1/sessions" && call.method === "GET"));
});

test("provider mengirim body {content} dan ?stream=true", async () => {
  const { provider, api } = providerFor();
  await provider.callApi("", { vars: { case: CASE } });
  const message = api.calls.find((call) => call.path.endsWith("/messages"));
  assert.equal(message.search, "?stream=true");
  assert.deepEqual(JSON.parse(message.init.body), { content: CASE.turns[0].user });
});

test("provider menjalankan seluruh turn dan output = token turn terakhir", async () => {
  const multi = { ...CASE, turns: [{ user: "Gejala pertama." }, { user: "Gejala kedua." }] };
  const { provider, api } = providerFor();
  const result = await provider.callApi("", { vars: { case: multi } });
  assert.equal(api.calls.filter((call) => call.path.endsWith("/messages")).length, 2);
  assert.equal(result.metadata.turns.length, 2);
  assert.match(result.output, /Slot lengkap\./);
});

test("gap dibaca dari GET /sessions/{id} sebelum close", async () => {
  const { provider, api } = providerFor({
    "GET /api/v1/sessions/s-1": () =>
      json(200, {
        session_id: "s-1",
        stage: "VERDICT",
        verdict_kind: "no_sop_match",
        messages: [
          { turn_index: 1, role: "user", content: "x", citations: null, created_at: "2026-01-01T00:00:00Z" },
          { turn_index: 2, role: "assistant", content: "y", citations: { status: "no_sop_match", hits: [], gap: { gap_id: "g1" } }, created_at: "2026-01-01T00:00:00Z" }
        ]
      })
  });
  const result = await provider.callApi("", { vars: { case: CASE } });
  const paths = api.calls.map((call) => call.method + " " + call.path);
  assert.ok(paths.includes("GET /api/v1/sessions/s-1"));
  assert.ok(paths.indexOf("GET /api/v1/sessions/s-1") < paths.indexOf("POST /api/v1/sessions/s-1/close"));
  assert.equal(result.metadata.session_detail.gap.gap_id, "g1");
});

test("gap null bila citations tidak memuat gap", async () => {
  const { provider } = providerFor({
    "GET /api/v1/sessions/s-1": () =>
      json(200, { session_id: "s-1", stage: "CONFIRM", messages: [{ role: "assistant", citations: { status: "matched", hits: [] } }] })
  });
  const result = await provider.callApi("", { vars: { case: CASE } });
  assert.equal(result.metadata.session_detail.gap, null);
});

test("provider menutup sesi di finally meski turn gagal", async () => {
  const { provider, api } = providerFor({
    "POST /api/v1/sessions/s-1/messages": () => json(500, { error: { code: "INTERNAL", message: "boom" } })
  });
  await assert.rejects(() => provider.callApi("", { vars: { case: CASE } }));
  assert.equal(api.calls.filter((call) => call.path === "/api/v1/sessions/s-1/close").length, 1);
});

test("provider menandai turn gagal saat SSE mengirim event error", async () => {
  const { provider } = providerFor({
    "POST /api/v1/sessions/s-1/messages": () =>
      stream([["error", { code: "TIMEOUT", message: "habis waktu", request_id: "r" }]])
  });
  await assert.rejects(() => provider.callApi("", { vars: { case: CASE } }), (error) => {
    assert.equal(error.code, "TIMEOUT");
    return true;
  });
});

test("provider menolak kasus tanpa context.vars.case", async () => {
  const { provider } = providerFor();
  await assert.rejects(() => provider.callApi("", {}), (error) => {
    assert.equal(error.code, "case_missing");
    return true;
  });
});

test("setiap request membawa AbortSignal", async () => {
  const { provider, api } = providerFor();
  await provider.callApi("", { vars: { case: CASE } });
  for (const call of api.calls) {
    assert.ok(call.init.signal instanceof AbortSignal, "request tanpa AbortSignal: " + call.method + " " + call.path);
  }
});

// --- C2: outcome close masuk metadata (tidak ada ReferenceError) ---

test("metadata mencatat close_status 200 dan tidak mengekspos getter __close*", async () => {
  const { provider } = providerFor();
  const result = await provider.callApi("", { vars: { case: CASE } });
  assert.equal(result.metadata.close_status, 200);
  assert.equal(result.metadata.close_error, null);
  assert.equal(provider.__closeStatus, undefined, "getter __closeStatus yang rusak harus dihapus");
  assert.equal(provider.__closeError, undefined, "getter __closeError yang rusak harus dihapus");
});

test("metadata mencatat close_status 500 saat close gagal di server", async () => {
  const { provider } = providerFor({
    "POST /api/v1/sessions/s-1/close": () => json(500, { error: { code: "INTERNAL", message: "close boom" } })
  });
  const result = await provider.callApi("", { vars: { case: CASE } });
  assert.equal(result.metadata.close_status, 500);
  assert.equal(result.metadata.close_error, null);
});

test("metadata mencatat close_error saat close melempar (jaringan)", async () => {
  const { provider } = providerFor({
    "POST /api/v1/sessions/s-1/close": () => {
      throw new Error("koneksi putus saat close");
    }
  });
  const result = await provider.callApi("", { vars: { case: CASE } });
  assert.equal(result.metadata.close_status, null);
  assert.match(result.metadata.close_error, /koneksi putus saat close/);
});

test("close tetap dijalankan dan errornya tidak menutupi error turn", async () => {
  const { provider, api } = providerFor({
    "POST /api/v1/sessions/s-1/messages": () => json(500, { error: { code: "INTERNAL", message: "turn boom" } }),
    "POST /api/v1/sessions/s-1/close": () => json(500, { error: { code: "INTERNAL", message: "close boom" } })
  });
  await assert.rejects(() => provider.callApi("", { vars: { case: CASE } }), (error) => {
    assert.equal(error.code, "http_500");
    return true;
  });
  assert.equal(api.calls.filter((call) => call.path === "/api/v1/sessions/s-1/close").length, 1);
});

// --- R5: slots per turn + chunk-split SSE ---

const SLOT_EVENTS = [
  ["stage", { stage: "ANALYZE", previous_stage: "INTERVIEW", fast_path: false, turn_index: 0 }],
  ["slots", { segment: "EBIS", missing: [], filled: ["gejala"] }],
  ["token", { delta: "Slot " }],
  ["token", { delta: "lengkap." }],
  ["done", { request_id: "r1", stage: "ANALYZE", verdict_kind: null, partial: false }]
];

test("metadata.turns[i] menyertakan slots hasil event slots", async () => {
  const { provider } = providerFor({
    "POST /api/v1/sessions/s-1/messages": () => stream(SLOT_EVENTS)
  });
  const result = await provider.callApi("", { vars: { case: CASE } });
  assert.ok(Array.isArray(result.metadata.turns[0].slots));
  assert.equal(result.metadata.turns[0].slots[0].segment, "EBIS");
});

test("parseSseStreamFromStream menangani event yang terpotong antar-chunk", async () => {
  const text = sse(TURN_EVENTS);
  const chunked = new ReadableStream({
    start(controller) {
      const encoder = new TextEncoder();
      for (let index = 0; index < text.length; index += 5) {
        controller.enqueue(encoder.encode(text.slice(index, index + 5)));
      }
      controller.close();
    }
  });
  const parsed = await parseSseStreamFromStream(chunked);
  assert.equal(parsed.tokens, "Slot lengkap.");
  assert.deepEqual(parsed.stages, ["ANALYZE"]);
  assert.equal(parsed.done.stage, "ANALYZE");
});

test("provider membaca body SSE sebagai stream sehingga chunk-split aman", async () => {
  const text = sse(SLOT_EVENTS);
  const chunkedResponse = () =>
    new Response(
      new ReadableStream({
        start(controller) {
          const encoder = new TextEncoder();
          for (let index = 0; index < text.length; index += 3) {
            controller.enqueue(encoder.encode(text.slice(index, index + 3)));
          }
          controller.close();
        }
      }),
      { status: 200, headers: { "content-type": "text/event-stream" } }
    );
  const { provider } = providerFor({
    "POST /api/v1/sessions/s-1/messages": () => chunkedResponse()
  });
  const result = await provider.callApi("", { vars: { case: CASE } });
  assert.match(result.output, /Slot lengkap\./);
  assert.equal(result.metadata.turns[0].slots[0].segment, "EBIS");
});

// --- Phase 1A (P1-05) SSE Evaluation Parity Suite ---

test("P1-05 REPLY_SANITIZED menimpa draf streaming (dengan dan tanpa token awal, serta multiple replacement)", () => {
  const withDraft = parseSseStream(
    sse([
      ["token", { delta: "Draf " }],
      ["token", { delta: "lama" }],
      ["notice", { code: "REPLY_SANITIZED", message: "Pengganti 1" }],
      ["notice", { code: "REPLY_SANITIZED", message: "Jawaban final aman" }],
      ["done", { stage: "CONFIRM", partial: false }]
    ])
  );
  assert.equal(withDraft.rawTokens, "Draf lama");
  assert.equal(withDraft.tokens, "Jawaban final aman");
  assert.equal(withDraft.sanitized, true);

  const withoutDraft = parseSseStream(
    sse([
      ["notice", { code: "REPLY_SANITIZED", message: "Langsung aman" }],
      ["done", { stage: "CONFIRM", partial: false }]
    ])
  );
  assert.equal(withoutDraft.rawTokens, "");
  assert.equal(withoutDraft.tokens, "Langsung aman");
  assert.equal(withoutDraft.sanitized, true);
});

test("P1-05 provider mengembalikan teks final REPLY_SANITIZED sebagai output evaluasi", async () => {
  const { provider } = providerFor({
    "POST /api/v1/sessions/s-1/messages": () =>
      stream([
        ["stage", { stage: "CONFIRM", previous_stage: "INTERVIEW", fast_path: false, turn_index: 0 }],
        ["token", { delta: "Draf tidak aman" }],
        ["notice", { code: "REPLY_SANITIZED", message: "Jawaban advisory final" }],
        ["notice", { code: "GROUNDING_UNVERIFIED", message: "Sebagian klaim belum terverifikasi" }],
        ["suggestions", { items: [" Cek log OHS ", "", "Cek log OHS", "Lihat SOP", "Saran 3", "Saran 4", "Saran 5", "Saran 6"] }],
        ["done", { request_id: "r1", stage: "CONFIRM", verdict_kind: null, partial: false }]
      ])
  });
  const result = await provider.callApi("", { vars: { case: CASE } });
  assert.equal(result.output, "Jawaban advisory final");
  assert.equal(result.metadata.turns[0].rawTokens, "Draf tidak aman");
  assert.equal(result.metadata.turns[0].sanitized, true);
  assert.equal(result.metadata.turns[0].groundingUnverified, true);
  assert.deepEqual(result.metadata.turns[0].suggestions, ["Cek log OHS", "Lihat SOP", "Saran 3", "Saran 4", "Saran 5"]);
  assert.equal(result.metadata.turns[0].sawDone, true);
});

test("P1-05 multiple citations: citations menyimpan riwayat penuh, finalCitations last-write-wins (paritas UI)", () => {
  const parsed = parseSseStream(
    sse([
      ["citations", { status: "matched", hits: [{ doc_id: "d1", source_filename: "a.md", doc_version: 1 }] }],
      ["citations", { status: "matched", hits: [{ doc_id: "d2", source_filename: "b.md", doc_version: 2 }] }],
      ["done", { stage: "CONFIRM", partial: false }]
    ])
  );
  assert.equal(parsed.citations.length, 2);
  assert.equal(parsed.finalCitations.hits[0].doc_id, "d2");
  assert.equal(parsed.finalCitations.hits[0].doc_version, 2);
});

test("P1-05 stop pada event done pertama dan tangkap done.partial serta EOF tanpa done", () => {
  const afterDone = parseSseStream(
    sse([
      ["token", { delta: "Awal" }],
      ["done", { stage: "CONFIRM", partial: true }],
      ["token", { delta: "HarusDiabaikan" }],
      ["done", { stage: "VERDICT", partial: false }]
    ])
  );
  assert.equal(afterDone.tokens, "Awal");
  assert.equal(afterDone.done.stage, "CONFIRM");
  assert.equal(afterDone.done.partial, true);
  assert.equal(afterDone.sawDone, true);

  const eofNoDone = parseSseStream(sse([["token", { delta: "Terpotong" }]]));
  assert.equal(eofNoDone.sawDone, false);
  assert.equal(eofNoDone.done, null);
});

test("P1-05 createSession tidak mem-pre-fill segment pada kasus missing-slot Turn 1 INTERVIEW", async () => {
  const missingSlotCase = {
    id: "NCX-MTT-001",
    category: "multi_turn_triage",
    segment: "EBIS",
    turns: [{ user: "Menu pesanan layanan gagal dibuka sejak pagi.", expected_state: "INTERVIEW" }]
  };
  const { provider, api } = providerFor({
    "POST /api/v1/sessions/s-1/messages": () =>
      stream([
        ["stage", { stage: "INTERVIEW", previous_stage: "INTERVIEW", fast_path: false, turn_index: 0 }],
        ["token", { delta: "Mohon sebutkan segmen." }],
        ["done", { request_id: "r1", stage: "INTERVIEW", verdict_kind: null, partial: false }]
      ])
  });
  await provider.callApi("", { vars: { case: missingSlotCase } });
  const createCall = api.calls.find((c) => c.path === "/api/v1/sessions");
  assert.deepEqual(JSON.parse(createCall.init.body), {});
});

test("P1-05 JSON korup di SSE tidak menimpa sawDone/finalCitations dan tercatat di parseErrors", () => {
  const parsed = parseSseStream(
    'event: citations\ndata: {"status":"matched","hits":[{"doc_id":"d1","source_filename":"a.md","doc_version":2}]}\n\n' +
      'event: citations\ndata: {corrupt_json\n\n' +
      'event: done\ndata: {corrupt_done\n\n' +
      'event: token\ndata: {"delta":"Masih terbaca"}\n\n' +
      'event: done\ndata: {"stage":"CONFIRM","partial":false}\n\n'
  );
  assert.equal(parsed.parseErrors.length, 2);
  assert.equal(parsed.finalCitations.hits[0].doc_id, "d1");
  assert.equal(parsed.tokens, "Masih terbaca");
  assert.equal(parsed.sawDone, true);
  assert.equal(parsed.done.stage, "CONFIRM");
});

test("P1-05 fragmented SSE 1-byte chunks dengan UTF-8 multibyte dan split CRLF", async () => {
  const payload =
    'event: token\r\ndata: {"delta":"Halo — cek sertifikat ✅"}\r\n\r\n' +
    'event: notice\r\ndata: {"code":"REPLY_SANITIZED","message":"Final — aman ✅"}\r\n\r\n' +
    'event: done\r\ndata: {"stage":"CONFIRM","partial":false}\r\n\r\n';
  const rawBytes = new TextEncoder().encode(payload);
  const body = new ReadableStream({
    start(controller) {
      for (let i = 0; i < rawBytes.length; i += 1) {
        controller.enqueue(rawBytes.slice(i, i + 1));
      }
      controller.close();
    }
  });
  const parsed = await parseSseStreamFromStream(body);
  assert.equal(parsed.rawTokens, "Halo — cek sertifikat ✅");
  assert.equal(parsed.tokens, "Final — aman ✅");
  assert.equal(parsed.sanitized, true);
  assert.equal(parsed.sawDone, true);
  assert.equal(parsed.done.stage, "CONFIRM");
});
