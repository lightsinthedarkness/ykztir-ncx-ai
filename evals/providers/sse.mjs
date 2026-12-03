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

/** Parse satu aliran SSE utuh menjadi agregat yang siap di-assert. */
export function parseSseStream(text) {
  const aggregate = emptyAggregate();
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
  return aggregate;
}
