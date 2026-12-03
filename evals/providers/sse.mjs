// Parser SSE triage-engine (api/sse.rs): event dipisah baris kosong, field event:/data:.
export const SSE_EVENT_NAMES = Object.freeze([
  "stage",
  "token",
  "slots",
  "tool_call",
  "tool_result",
  "citations",
  "notice",
  "done",
  "error"
]);

const emptyAggregate = () => ({
  stages: [],
  tokens: "",
  slots: [],
  toolCalls: [],
  toolResults: [],
  citations: [],
  notices: [],
  done: null,
  error: null
});

function applyEvent(aggregate, eventName, payload) {
  switch (eventName) {
    case "stage":
      aggregate.stages.push(payload.stage);
      break;
    case "token":
      aggregate.tokens += payload.delta ?? "";
      break;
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
      break;
    case "notice":
      aggregate.notices.push(payload);
      break;
    case "done":
      aggregate.done = payload;
      break;
    case "error":
      aggregate.error = payload;
      break;
    default:
      break;
  }
}

/** Parse blok SSE (boleh berisi banyak event) ke dalam agregat yang diberikan. */
function parseInto(text, aggregate) {
  const blocks = String(text ?? "").replace(/\r\n/g, "\n").split("\n\n");
  for (const block of blocks) {
    let eventName = null;
    const dataLines = [];
    for (const line of block.split("\n")) {
      if (line.length === 0 || line.startsWith(":")) continue;
      if (line.startsWith("event:")) eventName = line.slice(6).trim();
      else if (line.startsWith("data:")) dataLines.push(line.slice(5).replace(/^ /, ""));
    }
    if (!eventName || dataLines.length === 0) continue;
    let payload;
    try {
      payload = JSON.parse(dataLines.join("\n"));
    } catch {
      payload = { raw: dataLines.join("\n") };
    }
    applyEvent(aggregate, eventName, payload);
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
 * antar-chunk (mis. fetch streaming) tetap utuh.
 */
export async function parseSseStreamFromStream(streamLike) {
  const aggregate = emptyAggregate();
  if (!streamLike || typeof streamLike.getReader !== "function") {
    return parseSseStream(typeof streamLike === "string" ? streamLike : "");
  }
  const reader = streamLike.getReader();
  const decoder = new TextDecoder();
  let buffer = "";
  for (;;) {
    const { done, value } = await reader.read();
    if (done) break;
    buffer += decoder.decode(value, { stream: true });
    // Pemisah event bisa LF atau CRLF; cari kemunculan terakhir supaya blok utuh diproses.
    const separator = /\r?\n\r?\n/g;
    let cut = -1;
    for (let match = separator.exec(buffer); match !== null; match = separator.exec(buffer)) {
      cut = match.index + match[0].length;
    }
    if (cut === -1) continue;
    parseInto(buffer.slice(0, cut), aggregate);
    buffer = buffer.slice(cut);
  }
  buffer += decoder.decode();
  if (buffer.trim().length > 0) parseInto(buffer, aggregate);
  return aggregate;
}
