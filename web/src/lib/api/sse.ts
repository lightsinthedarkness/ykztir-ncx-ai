import { registerAbort } from "../cleanup-registry";
import { authFetch, parseErrorEnvelope } from "./auth-fetch";
import { ApiError } from "./types";
import type {
  CitationsEvent,
  DoneEvent,
  ErrorEvent,
  MessageRequest,
  NoticeEvent,
  SlotsEvent,
  StageEvent,
  StatusEvent,
  TokenEvent,
} from "./types";

export interface SuggestionsEvent {
  items: string[];
}

export interface SseHandlers {
  onStage?: (event: StageEvent) => void;
  onStatus?: (event: StatusEvent) => void;
  onSlots?: (event: SlotsEvent) => void;
  onToken?: (event: TokenEvent) => void;
  onCitations?: (event: CitationsEvent) => void;
  onSuggestions?: (event: SuggestionsEvent) => void;
  onNotice?: (event: NoticeEvent) => void;
  onError?: (event: ErrorEvent) => void;
  onDone?: (event: DoneEvent) => void;
  onUnknown?: (name: string, data: unknown) => void;
}

export interface StreamResult {
  sawDone: boolean;
}

/**
 * POST + ReadableStream SSE client (spec §3.3.5). EventSource cannot send a bearer header,
 * so this reads the body manually and stops at the first done event. HTTP 200 with
 * event: error is a normal in-turn failure and is surfaced through onError; a pre-turn
 * failure arrives as non-2xx JSON and is thrown as ApiError.
 *
 * The stream is cancelled and its reader released on every exit path, including abort and
 * thrown errors, so the cleanup registry never keeps a dead controller.
 */
export async function streamMessage(
  sessionId: string,
  body: MessageRequest,
  handlers: SseHandlers,
  options: { signal?: AbortSignal } = {},
): Promise<StreamResult> {
  const controller = new AbortController();
  if (options.signal?.aborted === true) {
    controller.abort();
  }
  const unregister = registerAbort(controller);
  const forwardAbort = () => {
    controller.abort();
  };
  options.signal?.addEventListener("abort", forwardAbort, { once: true });
  let reader: ReadableStreamDefaultReader<Uint8Array> | null = null;
  try {
    if (controller.signal.aborted) {
      throw new DOMException("the stream was aborted before it started", "AbortError");
    }
    const response = await authFetch(
      "/api/v1/sessions/" + encodeURIComponent(sessionId) + "/messages",
      {
        method: "POST",
        headers: { "Content-Type": "application/json", Accept: "text/event-stream" },
        body: JSON.stringify(body),
        signal: controller.signal,
      },
    );
    if (!response.ok) {
      throw await parseErrorEnvelope(response);
    }
    const stream = response.body;
    if (stream === null) {
      throw new ApiError({
        status: 0,
        code: "INTERNAL",
        message: "this browser cannot stream responses",
      });
    }
    reader = stream.getReader();
    const decoder = new TextDecoder();
    let buffer = "";
    for (;;) {
      const chunk = await reader.read();
      if (controller.signal.aborted) {
        await reader.cancel().catch(() => undefined);
        return { sawDone: false };
      }
      if (chunk.done) {
        buffer = (buffer + decoder.decode()).replace(/\r\n/g, "\n");
        let eofSep = buffer.indexOf("\n\n");
        while (eofSep >= 0) {
          const rawEvent = buffer.slice(0, eofSep);
          buffer = buffer.slice(eofSep + 2);
          if (dispatchEvent(rawEvent, handlers)) {
            return { sawDone: true };
          }
          eofSep = buffer.indexOf("\n\n");
        }
        if (buffer.trim().length === 0) {
          return { sawDone: false };
        }
        return { sawDone: dispatchEvent(buffer, handlers) };
      }
      buffer = (buffer + decoder.decode(chunk.value, { stream: true })).replace(
        /\r\n/g,
        "\n",
      );
      let separator = buffer.indexOf("\n\n");
      while (separator >= 0) {
        const rawEvent = buffer.slice(0, separator);
        buffer = buffer.slice(separator + 2);
        if (dispatchEvent(rawEvent, handlers)) {
          await reader.cancel().catch(() => undefined);
          return { sawDone: true };
        }
        separator = buffer.indexOf("\n\n");
      }
    }
  } finally {
    options.signal?.removeEventListener("abort", forwardAbort);
    if (reader !== null) {
      try {
        reader.releaseLock();
      } catch {
        // The stream is already closed or cancelled; releasing is best-effort.
      }
    }
    unregister();
  }
}

const MAX_SUGGESTIONS = 5;

const VALID_TURN_PHASES: ReadonlySet<string> = new Set([
  "retrieving_sop",
  "drafting_answer",
  "verifying_grounding",
]);

function parseStatusEvent(payload: unknown): StatusEvent | null {
  if (payload === null || typeof payload !== "object" || Array.isArray(payload)) {
    return null;
  }
  const candidate = payload as { phase?: unknown; label?: unknown; turn_index?: unknown };
  if (
    typeof candidate.phase !== "string" ||
    !VALID_TURN_PHASES.has(candidate.phase) ||
    typeof candidate.label !== "string" ||
    candidate.label.trim().length === 0 ||
    typeof candidate.turn_index !== "number" ||
    !Number.isInteger(candidate.turn_index)
  ) {
    return null;
  }
  return {
    phase: candidate.phase as StatusEvent["phase"],
    label: candidate.label,
    turn_index: candidate.turn_index,
  };
}

function parseSuggestionsEvent(payload: unknown): SuggestionsEvent | null {
  if (payload === null || typeof payload !== "object" || Array.isArray(payload)) {
    return null;
  }
  const rawItems = (payload as { items?: unknown }).items;
  if (!Array.isArray(rawItems)) {
    return null;
  }
  const seen = new Set<string>();
  const items: string[] = [];
  for (const entry of rawItems) {
    if (typeof entry !== "string") {
      continue;
    }
    const trimmed = entry.trim();
    if (trimmed.length === 0 || seen.has(trimmed)) {
      continue;
    }
    seen.add(trimmed);
    items.push(trimmed);
    if (items.length >= MAX_SUGGESTIONS) {
      break;
    }
  }
  return items.length === 0 ? null : { items };
}

/** Returns true when the event was the terminal done. */
function dispatchEvent(rawEvent: string, handlers: SseHandlers): boolean {
  let name = "message";
  const data: string[] = [];
  for (const line of rawEvent.split("\n")) {
    if (line.startsWith(":")) {
      continue;
    }
    if (line.startsWith("event:")) {
      name = line.slice(6).trim();
    } else if (line.startsWith("data:")) {
      data.push(line.slice(5).replace(/^ /, ""));
    }
  }
  if (data.length === 0) {
    return false;
  }
  let payload: unknown;
  try {
    payload = JSON.parse(data.join("\n"));
  } catch {
    return false;
  }
  switch (name) {
    case "stage":
      handlers.onStage?.(payload as StageEvent);
      return false;
    case "status": {
      const parsed = parseStatusEvent(payload);
      if (parsed !== null) {
        handlers.onStatus?.(parsed);
      }
      return false;
    }
    case "slots":
      handlers.onSlots?.(payload as SlotsEvent);
      return false;
    case "token":
      handlers.onToken?.(payload as TokenEvent);
      return false;
    case "citations":
      handlers.onCitations?.(payload as CitationsEvent);
      return false;
    case "suggestions": {
      const parsed = parseSuggestionsEvent(payload);
      if (parsed !== null) {
        handlers.onSuggestions?.(parsed);
      }
      return false;
    }
    case "notice":
      handlers.onNotice?.(payload as NoticeEvent);
      return false;
    case "error":
      handlers.onError?.(payload as ErrorEvent);
      return false;
    case "done":
      handlers.onDone?.(payload as DoneEvent);
      return true;
    default:
      handlers.onUnknown?.(name, payload);
      return false;
  }
}
