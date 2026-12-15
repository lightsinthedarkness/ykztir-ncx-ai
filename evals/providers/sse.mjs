// Parser SSE triage-engine (api/sse.rs) dengan paritas penuh terhadap frontend (web/src/lib/api/sse.ts & useTriageSession.ts).
export const SSE_EVENT_NAMES = Object.freeze([
  "stage",
  "token",
  "slots",
  "tool_call",
  "tool_result",
  "citations",
  "suggestions",
  "notice",
  "done",
  "error"
]);

const MAX_SUGGESTIONS = 5;

const normalizeSuggestions = (payload) => {
  const items = Array.isArray(payload && payload.items) ? payload.items : [];
  const seen = new Set();
  const out = [];
  for (const item of items) {
    if (typeof item !== "string") continue;
    const trimmed = item.trim();
    if (trimmed.length === 0 || seen.has(trimmed)) continue;
    seen.add(trimmed);
    out.push(trimmed);
    if (out.length >= MAX_SUGGESTIONS) break;
  }
  return out;
};

const emptyAggregate = () => ({
  stages: [],
  tokens: "",
  rawTokens: "",
  sanitized: false,
  groundingUnverified: false,
  slots: [],
  toolCalls: [],
  toolResults: [],
  citations: [],
  finalCitations: null,
  suggestions: [],
  notices: [],
  done: null,
  sawDone: false,
  error: null,
  parseErrors: []
});

function applyEvent(aggregate, eventName, payload) {
  if (aggregate.sawDone) return;
  switch (eventName) {
    case "stage":
      if (payload && typeof payload.stage === "string") aggregate.stages.push(payload.stage);
      break;
    case "token": {
      const delta = payload && typeof payload.delta === "string" ? payload.delta : "";
      aggregate.rawTokens += delta;
      aggregate.tokens += delta;
      break;
    }
    case "slots":
      aggregate.slots.push(payload);
      break;
    case "tool_call":
      aggregate.toolCalls.push(payload);
      break;
    case "tool_result":
      aggregate.toolResults.push(payload);
      break;
    case "citations":
      aggregate.citations.push(payload);
      aggregate.finalCitations = payload;
      break;
    case "suggestions": {
      const normalized = normalizeSuggestions(payload);
      if (normalized.length > 0) aggregate.suggestions = normalized;
      break;
    }
    case "notice":
      aggregate.notices.push(payload);
      if (payload && payload.code === "REPLY_SANITIZED" && typeof payload.message === "string") {
        // Paritas useTriageSession.ts: REPLY_SANITIZED menimpa draf streaming (last-write-wins,
        // termasuk jika belum ada event token sebelumnya).
        aggregate.tokens = payload.message;
        aggregate.sanitized = true;
      } else if (payload && payload.code === "GROUNDING_UNVERIFIED") {
        aggregate.groundingUnverified = true;
      }
      break;
    case "done":
      aggregate.done = payload;
      aggregate.sawDone = true;
      break;
    case "error":
      aggregate.error = payload;
      aggregate.suggestions = [];
      break;
    default:
      break;
  }
}

/** Parse satu blok event SSE (sudah dinormalisasi ke LF). */
function dispatchBlock(block, aggregate) {
  if (aggregate.sawDone) return;
  let eventName = null;
  const dataLines = [];
  for (const line of block.split("\n")) {
    if (line.length === 0 || line.startsWith(":")) continue;
    if (line.startsWith("event:")) eventName = line.slice(6).trim();
    else if (line.startsWith("data:")) dataLines.push(line.slice(5).replace(/^ /, ""));
  }
  if (!eventName || dataLines.length === 0) return;
  const joined = dataLines.join("\n");
  let payload;
  try {
    payload = JSON.parse(joined);
  } catch (err) {
    aggregate.parseErrors.push({ event: eventName, raw: joined, message: err.message });
    return;
  }
  applyEvent(aggregate, eventName, payload);
}

/** Parse blok SSE (boleh berisi banyak event) ke dalam agregat yang diberikan. */
function parseInto(text, aggregate) {
  const blocks = String(text ?? "").replace(/\r\n/g, "\n").split("\n\n");
  for (const block of blocks) {
    if (aggregate.sawDone) break;
    dispatchBlock(block, aggregate);
  }
}

/** Parse satu aliran SSE utuh menjadi agregat yang siap di-assert. */
export function parseSseStream(text) {
  const aggregate = emptyAggregate();
  parseInto(text, aggregate);
  return aggregate;
}

/**
 * Parse SSE langsung dari ReadableStream sehingga event yang terpotong
 * antar-chunk (termasuk 1-byte / UTF-8 multibyte / split CRLF) tetap utuh.
 * Berhenti pada event done pertama (paritas web/src/lib/api/sse.ts).
 */
export async function parseSseStreamFromStream(streamLike) {
  const aggregate = emptyAggregate();
  if (!streamLike || typeof streamLike.getReader !== "function") {
    return parseSseStream(typeof streamLike === "string" ? streamLike : "");
  }
  const reader = streamLike.getReader();
  const decoder = new TextDecoder();
  let buffer = "";
  let trailingCr = false;

  const appendNormalized = (chunkStr) => {
    let s = chunkStr;
    if (trailingCr) {
      s = "\r" + s;
      trailingCr = false;
    }
    if (s.endsWith("\r")) {
      trailingCr = true;
      s = s.slice(0, -1);
    }
    buffer += s.replace(/\r\n/g, "\n");
  };

  try {
    for (;;) {
      const { done, value } = await reader.read();
      if (done) break;
      appendNormalized(decoder.decode(value, { stream: true }));
      let separator = buffer.indexOf("\n\n");
      while (separator >= 0) {
        const rawEvent = buffer.slice(0, separator);
        buffer = buffer.slice(separator + 2);
        dispatchBlock(rawEvent, aggregate);
        if (aggregate.sawDone) {
          await reader.cancel().catch(() => undefined);
          return aggregate;
        }
        separator = buffer.indexOf("\n\n");
      }
    }
    appendNormalized(decoder.decode());
    if (trailingCr) {
      buffer += "\r";
      trailingCr = false;
    }
    if (!aggregate.sawDone && buffer.trim().length > 0) {
      parseInto(buffer, aggregate);
    }
    return aggregate;
  } finally {
    try {
      reader.releaseLock();
    } catch {
      // Sudah dilepas saat cancel/eof.
    }
  }
}
