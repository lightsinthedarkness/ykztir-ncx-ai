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
  TokenEvent,
} from "./types";

export interface SseHandlers {
  onStage?: (event: StageEvent) => void;
  onSlots?: (event: SlotsEvent) => void;
  onToken?: (event: TokenEvent) => void;
  onCitations?: (event: CitationsEvent) => void;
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
 */
export async function streamMessage(
  sessionId: string,
  body: MessageRequest,
  handlers: SseHandlers,
  options: { signal?: AbortSignal } = {},
): Promise<StreamResult> {
  const controller = new AbortController();
  const unregister = registerAbort(controller);
  const forwardAbort = () => {
    controller.abort();
  };
  options.signal?.addEventListener("abort", forwardAbort, { once: true });
  try {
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
    const reader = stream.getReader();
    const decoder = new TextDecoder();
    let buffer = "";
    for (;;) {
      const chunk = await reader.read();
      if (chunk.done) {
        break;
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
          await reader.cancel();
          return { sawDone: true };
        }
        separator = buffer.indexOf("\n\n");
      }
    }
    return { sawDone: false };
  } finally {
    options.signal?.removeEventListener("abort", forwardAbort);
    unregister();
  }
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
    case "slots":
      handlers.onSlots?.(payload as SlotsEvent);
      return false;
    case "token":
      handlers.onToken?.(payload as TokenEvent);
      return false;
    case "citations":
      handlers.onCitations?.(payload as CitationsEvent);
      return false;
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
