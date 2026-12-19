// @vitest-environment node
import { beforeEach, describe, expect, it, vi } from "vitest";
import { streamMessage } from "./sse";
import type { SseHandlers } from "./sse";
import { clearSession, setSession } from "../auth/store";
import { activeCounts, cleanupAll } from "../cleanup-registry";
import { ApiError, type TokenResponse } from "./types";

const tokens: TokenResponse = {
  access_token: "access-1",
  refresh_token: "refresh-1",
  expires_in: 900,
  user: { user_id: "user-1", username: "engineer", role: "user_kantor" },
};

const encoder = new TextEncoder();

function streamOf(chunks: Uint8Array[], status = 200): Response {
  const stream = new ReadableStream<Uint8Array>({
    start(controller) {
      for (const chunk of chunks) {
        controller.enqueue(chunk);
      }
      controller.close();
    },
  });
  return new Response(stream, {
    status,
    headers: { "Content-Type": "text/event-stream" },
  });
}

function textStream(text: string, status = 200): Response {
  return streamOf([encoder.encode(text)], status);
}

function jsonResponseLike(status: number, body: unknown): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "Content-Type": "application/json" },
  });
}

function recorder() {
  const events: string[] = [];
  const handlers: SseHandlers = {
    onStage: (event) => events.push("stage:" + event.stage),
    onStatus: (event) => events.push("status:" + event.phase + ":" + event.label),
    onSlots: () => events.push("slots"),
    onToken: (event) => events.push("token:" + event.delta),
    onCitations: (event) => events.push("citations:" + event.status),
    onSuggestions: (event) => events.push("suggestions:" + event.items.join("|")),
    onNotice: (event) => events.push("notice:" + event.code),
    onError: (event) => events.push("error:" + event.code),
    onDone: (event) => events.push("done:partial=" + String(event.partial)),
    onUnknown: (name) => events.push("unknown:" + name),
  };
  return { events, handlers };
}

const FULL_STREAM = [
  'event: stage\ndata: {"stage":"ANALYZE","previous_stage":"INTERVIEW","fast_path":false,"turn_index":1}\n\n',
  'event: slots\ndata: {"slots":{},"missing":["symptom"]}\n\n',
  'event: token\ndata: {"delta":"Halo"}\n\n',
  'event: citations\ndata: {"status":"matched","hits":[]}\n\n',
  'event: suggestions\ndata: {"items":["Cek status OHS?","Periksa log Siebel?"]}\n\n',
  'event: notice\ndata: {"code":"ZERO_DB_REFUSAL","message":"no execution"}\n\n',
  'event: done\ndata: {"request_id":"r-1","trace_id":null,"stage":"VERDICT","verdict_kind":"grounded","audit_seq":null,"partial":false}\n\n',
].join("");

describe("streamMessage", () => {
  beforeEach(() => {
    cleanupAll();
    clearSession();
    vi.unstubAllGlobals();
  });

  it("posts an SSE request with the bearer header", async () => {
    setSession(tokens, 0);
    const fetchMock = vi.fn(async () => textStream("event: done\ndata: {}\n\n"));
    vi.stubGlobal("fetch", fetchMock);
    const { handlers } = recorder();

    await streamMessage("s-1", { content: "halo" }, handlers);

    const [url, init] = fetchMock.mock.calls[0] as unknown as [string, RequestInit];
    expect(url).toBe("/api/v1/sessions/s-1/messages");
    expect(init.method).toBe("POST");
    expect(new Headers(init.headers).get("Accept")).toBe("text/event-stream");
    expect(new Headers(init.headers).get("Authorization")).toBe("Bearer access-1");
    expect(JSON.parse(String(init.body))).toEqual({ content: "halo" });
  });

  it("dispatches events in wire order and stops at done", async () => {
    vi.stubGlobal("fetch", vi.fn(async () => textStream(FULL_STREAM)));
    const { events, handlers } = recorder();

    const result = await streamMessage("s-1", { content: "halo" }, handlers);

    expect(result.sawDone).toBe(true);
    expect(events).toEqual([
      "stage:ANALYZE",
      "slots",
      "token:Halo",
      "citations:matched",
      "suggestions:Cek status OHS?|Periksa log Siebel?",
      "notice:ZERO_DB_REFUSAL",
      "done:partial=false",
    ]);
  });

  it("survives chunks split in the middle of a UTF-8 character", async () => {
    const text = 'event: token\ndata: {"delta":"tool 🔧 siap"}\n\n';
    const bytes = encoder.encode(text);
    const cut = bytes.indexOf(0xf0) + 1;
    const chunks = [bytes.slice(0, cut), bytes.slice(cut, cut + 2), bytes.slice(cut + 2)];
    vi.stubGlobal("fetch", vi.fn(async () => streamOf(chunks)));
    const { events, handlers } = recorder();

    const result = await streamMessage("s-1", { content: "halo" }, handlers);

    expect(result.sawDone).toBe(false);
    expect(events).toEqual(["token:tool 🔧 siap"]);
  });

  it("accepts CRLF separators", async () => {
    const text = 'event: token\r\ndata: {"delta":"a"}\r\n\r\nevent: done\r\ndata: {"partial":true}\r\n\r\n';
    vi.stubGlobal("fetch", vi.fn(async () => textStream(text)));
    const { events, handlers } = recorder();

    await streamMessage("s-1", { content: "halo" }, handlers);
    expect(events).toEqual(["token:a", "done:partial=true"]);
  });

  it("reports in-turn errors followed by done {partial:true}", async () => {
    const text =
      'event: error\ndata: {"code":"TURN_TIMEOUT","message":"slow","request_id":"r-2"}\n\n' +
      'event: done\ndata: {"partial":true}\n\n';
    vi.stubGlobal("fetch", vi.fn(async () => textStream(text)));
    const { events, handlers } = recorder();

    const result = await streamMessage("s-1", { content: "halo" }, handlers);
    expect(result.sawDone).toBe(true);
    expect(events).toEqual(["error:TURN_TIMEOUT", "done:partial=true"]);
  });

  it("throws a structured ApiError for pre-turn failures", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn(
        async () =>
          new Response(
            JSON.stringify({ error: { code: "STAGE_CONFLICT", message: "turn in flight", request_id: "r-3" } }),
            { status: 409, headers: { "Content-Type": "application/json" } },
          ),
      ),
    );
    const { handlers } = recorder();

    await expect(streamMessage("s-1", { content: "halo" }, handlers)).rejects.toMatchObject({
      code: "STAGE_CONFLICT",
      status: 409,
    });
    await expect(streamMessage("s-1", { content: "halo" }, handlers)).rejects.toBeInstanceOf(ApiError);
  });

  it("ignores comments, empty frames, malformed JSON and routes unknown events", async () => {
    const text =
      ": keep-alive\n\n" +
      "event: token\n\n" +
      'event: token\ndata: not-json\n\n' +
      'event: tool_call\ndata: {"tool_name":"search"}\n\n';
    vi.stubGlobal("fetch", vi.fn(async () => textStream(text)));
    const { events, handlers } = recorder();

    const result = await streamMessage("s-1", { content: "halo" }, handlers);

    expect(result.sawDone).toBe(false);
    expect(events).toEqual(["unknown:tool_call"]);
  });

  it("fails when the runtime cannot stream", async () => {
    vi.stubGlobal("fetch", vi.fn(async () => new Response(null, { status: 200 })));
    const { handlers } = recorder();

    await expect(streamMessage("s-1", { content: "halo" }, handlers)).rejects.toMatchObject({
      code: "INTERNAL",
      status: 0,
    });
  });

  it("rejects when cleanupAll aborts the stream", async () => {
    const fetchMock = vi.fn(
      (_url: string, init: RequestInit = {}) =>
        new Promise<Response>((_resolve, reject) => {
          init.signal?.addEventListener("abort", () => {
            reject(new DOMException("aborted", "AbortError"));
          });
        }),
    );
    vi.stubGlobal("fetch", fetchMock);
    const { handlers } = recorder();

    const pending = streamMessage("s-1", { content: "halo" }, handlers);
    cleanupAll();

    await expect(pending).rejects.toThrow(/aborted/i);
  });

  it("rejects when an external signal aborts mid-stream", async () => {
    const external = new AbortController();
    vi.stubGlobal(
      "fetch",
      vi.fn(
        async () =>
          new Response(
            new ReadableStream<Uint8Array>({
              start(controller) {
                controller.enqueue(encoder.encode('event: stage\ndata: {"stage":"ANALYZE"}\n\n'));
                external.signal.addEventListener("abort", () => {
                  controller.error(new DOMException("aborted", "AbortError"));
                });
              },
            }),
            { status: 200 },
          ),
      ),
    );
    const { handlers } = recorder();

    const pending = streamMessage("s-1", { content: "halo" }, handlers, {
      signal: external.signal,
    });
    external.abort();

    await expect(pending).rejects.toThrow(/aborted/i);
  });
});

describe("streamMessage hardening", () => {
  beforeEach(() => {
    cleanupAll();
    clearSession();
    vi.unstubAllGlobals();
  });

  it("joins multi-line data fields", async () => {
    const text = 'event: token\ndata: {"delta":\ndata: "dua baris"}\n\n';
    vi.stubGlobal("fetch", vi.fn(async () => textStream(text)));
    const { events, handlers } = recorder();

    await streamMessage("s-1", { content: "halo" }, handlers);

    expect(events).toEqual(['token:dua baris']);
  });

  it("dispatches a trailing event at EOF without a blank line", async () => {
    const text = 'event: done\ndata: {"partial":true}';
    vi.stubGlobal("fetch", vi.fn(async () => textStream(text)));
    const { events, handlers } = recorder();

    const result = await streamMessage("s-1", { content: "halo" }, handlers);

    expect(result.sawDone).toBe(true);
    expect(events).toEqual(["done:partial=true"]);
  });

  it("never posts when the signal is already aborted", async () => {
    const fetchMock = vi.fn();
    vi.stubGlobal("fetch", fetchMock);
    const controller = new AbortController();
    controller.abort();
    const { handlers } = recorder();

    await expect(
      streamMessage("s-1", { content: "halo" }, handlers, { signal: controller.signal }),
    ).rejects.toThrow(/aborted/i);
    expect(fetchMock).not.toHaveBeenCalled();
    expect(activeCounts().controllers).toBe(0);
  });

  it("releases the controller after a clean stream", async () => {
    vi.stubGlobal("fetch", vi.fn(async () => textStream(FULL_STREAM)));
    const { handlers } = recorder();

    await streamMessage("s-1", { content: "halo" }, handlers);

    expect(activeCounts()).toEqual({ controllers: 0, blobUrls: 0 });
  });

  it("releases the controller after a pre-turn failure", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn(async () => jsonResponseLike(409, { error: { code: "STAGE_CONFLICT", message: "x" } })),
    );
    const { handlers } = recorder();

    await expect(streamMessage("s-1", { content: "halo" }, handlers)).rejects.toBeInstanceOf(ApiError);
    expect(activeCounts().controllers).toBe(0);
  });

  it("trims, deduplicates, caps suggestions and safely ignores malformed or empty payloads", async () => {
    const text =
      'event: suggestions\ndata: null\n\n' +
      'event: suggestions\ndata: []\n\n' +
      'event: suggestions\ndata: {}\n\n' +
      'event: suggestions\ndata: {"items":"not-an-array"}\n\n' +
      'event: suggestions\ndata: {"items":[]}\n\n' +
      'event: suggestions\ndata: {"items":[123,null,"   ",""]}\n\n' +
      'event: suggestions\ndata: {"items":[" Cek A ","Cek A",42,"Cek B","Cek C","Cek D","Cek E","Cek F"]}\n\n' +
      'event: done\ndata: {"partial":false}\n\n';
    vi.stubGlobal("fetch", vi.fn(async () => textStream(text)));
    const { events, handlers } = recorder();

    const result = await streamMessage("s-1", { content: "halo" }, handlers);

    expect(result.sawDone).toBe(true);
    expect(events).toEqual([
      "suggestions:Cek A|Cek B|Cek C|Cek D|Cek E",
      "done:partial=false",
    ]);
  });

  it("drains multiple frames at EOF, handles split CRLF/UTF-8 chunks, and stops at first done (H8)", async () => {
    // Multi-frame payload delivered with split CRLF (`\r` / `\n`) and split 4-byte UTF-8 emoji (`🔐`)
    // plus a trailing frame after the first `done` that MUST be ignored.
    const enc = new TextEncoder();
    const emojiBytes = enc.encode("🔐");
    const chunks: Uint8Array[] = [
      enc.encode('event: token\r\ndata: {"delta":"Halo '),
      emojiBytes.slice(0, 2),
      emojiBytes.slice(2),
      enc.encode('"}\r'),
      enc.encode('\n\r\nevent: token\r\ndata: {"delta":" dunia"}\r\n\r\nevent: done\r\ndata: {"partial":false}\r\n\r\nevent: token\r\ndata: {"delta":"IGNORED_AFTER_DONE"}'),
    ];
    const body = new ReadableStream<Uint8Array>({
      start(controller) {
        for (const c of chunks) controller.enqueue(c);
        controller.close();
      },
    });
    vi.stubGlobal(
      "fetch",
      vi.fn(async () => new Response(body, { status: 200, headers: { "content-type": "text/event-stream" } })),
    );
    const { events, handlers } = recorder();

    const result = await streamMessage("s-1", { content: "halo" }, handlers);

    expect(result.sawDone).toBe(true);
    expect(events).toEqual(["token:Halo 🔐", "token: dunia", "done:partial=false"]);
  });

  it("drains multiple frames buffered together at EOF when the final frame has no trailing delimiter (H8)", async () => {
    // Isolate the EOF flush loop: send split chunks where the final frame lacks `\n\n` at EOF
    // and is only flushed when `reader.read()` returns `done: true`.
    const enc = new TextEncoder();
    const chunks: Uint8Array[] = [
      enc.encode('event: token\r\ndata: {"delta":"A"}\r\n'),
      enc.encode('\r\nevent: token\r\ndata: {"delta":"B"}'),
    ];
    const body = new ReadableStream<Uint8Array>({
      start(controller) {
        for (const c of chunks) controller.enqueue(c);
        controller.close();
      },
    });
    vi.stubGlobal(
      "fetch",
      vi.fn(async () => new Response(body, { status: 200, headers: { "content-type": "text/event-stream" } })),
    );
    const { events, handlers } = recorder();

    const result = await streamMessage("s-1", { content: "halo" }, handlers);

    expect(result.sawDone).toBe(false);
    expect(events).toEqual(["token:A", "token:B"]);
  });

  it("dispatches valid status events in order and safely ignores unknown phases or malformed payloads", async () => {
    const text =
      'event: status\ndata: {"phase":"retrieving_sop","label":"Mencari SOP","turn_index":0}\n\n' +
      'event: status\ndata: {"phase":"unknown_future_phase","label":"Abai","turn_index":0}\n\n' +
      'event: status\ndata: {"phase":"drafting_answer","label":"   ","turn_index":0}\n\n' +
      'event: status\ndata: null\n\n' +
      'event: status\ndata: {"phase":"drafting_answer","label":"Menyusun jawaban","turn_index":0}\n\n' +
      'event: status\ndata: {"phase":"verifying_grounding","label":"Memverifikasi terhadap SOP","turn_index":0}\n\n' +
      'event: done\ndata: {"partial":false}\n\n';
    vi.stubGlobal("fetch", vi.fn(async () => textStream(text)));
    const { events, handlers } = recorder();

    const result = await streamMessage("s-1", { content: "halo" }, handlers);

    expect(result.sawDone).toBe(true);
    expect(events).toEqual([
      "status:retrieving_sop:Mencari SOP",
      "status:drafting_answer:Menyusun jawaban",
      "status:verifying_grounding:Memverifikasi terhadap SOP",
      "done:partial=false",
    ]);
  });
});

