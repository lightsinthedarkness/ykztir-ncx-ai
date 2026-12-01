import { useCallback, useEffect, useReducer, useRef } from "react";
import { api } from "../../lib/api/client";
import { ApiError } from "../../lib/api/types";
import type {
  CitationsEvent,
  JsonValue,
  MessageDto,
  SessionDetailResponse,
  TriageStage,
  VerdictKind,
} from "../../lib/api/types";
import { streamMessage } from "../../lib/api/sse";
import { toNotice } from "./types";
import type { Notice, StreamFailure } from "./types";

interface TriageState {
  loaded: boolean;
  loading: boolean;
  failure: StreamFailure | null;
  messages: MessageDto[];
  stage: TriageStage;
  slots: JsonValue;
  missing: string[];
  fastPath: boolean;
  verdictKind: VerdictKind | null;
  closedAt: string | null;
  citations: CitationsEvent | null;
  notices: Notice[];
  streaming: boolean;
  partial: boolean;
  draftTurn: number | null;
}

type Action =
  | { type: "reset" }
  | { type: "loading" }
  | { type: "loaded"; detail: SessionDetailResponse }
  | { type: "failed"; failure: StreamFailure }
  | { type: "sendStart"; content: string }
  | { type: "stage"; stage: TriageStage; fastPath: boolean }
  | { type: "slots"; slots: JsonValue; missing: string[] }
  | { type: "token"; delta: string }
  | { type: "citations"; citations: CitationsEvent }
  | { type: "notice"; notice: Notice }
  | { type: "error"; failure: StreamFailure }
  | { type: "done"; stage: TriageStage; verdictKind: VerdictKind | null; partial: boolean }
  | { type: "partial" }
  | { type: "closed" }
  | { type: "finish" };

const initialState = (): TriageState => ({
  loaded: false,
  loading: false,
  failure: null,
  messages: [],
  stage: "INTERVIEW",
  slots: {},
  missing: [],
  fastPath: false,
  verdictKind: null,
  closedAt: null,
  citations: null,
  notices: [],
  streaming: false,
  partial: false,
  draftTurn: null,
});

function nextTurn(messages: MessageDto[]): number {
  return messages.reduce((max, message) => Math.max(max, message.turn_index), 0) + 1;
}

function reducer(state: TriageState, action: Action): TriageState {
  switch (action.type) {
    case "reset":
      return initialState();
    case "loading":
      return { ...initialState(), loading: true };
    case "loaded":
      return {
        ...initialState(),
        loaded: true,
        messages: action.detail.messages,
        stage: action.detail.stage,
        slots: action.detail.slots,
        fastPath: action.detail.fast_path,
        verdictKind: action.detail.verdict_kind,
        closedAt: action.detail.closed_at,
      };
    case "failed":
      return { ...initialState(), loaded: true, failure: action.failure };
    case "sendStart":
      return {
        ...state,
        streaming: true,
        failure: null,
        notices: [],
        partial: false,
        draftTurn: null,
        messages: [
          ...state.messages,
          {
            turn_index: nextTurn(state.messages),
            role: "user",
            content: action.content,
            citations: null,
            created_at: new Date().toISOString(),
          },
        ],
      };
    case "stage":
      return { ...state, stage: action.stage, fastPath: action.fastPath };
    case "slots":
      return { ...state, slots: action.slots, missing: action.missing };
    case "token": {
      if (state.draftTurn === null) {
        const turn = nextTurn(state.messages);
        return {
          ...state,
          draftTurn: turn,
          messages: [
            ...state.messages,
            {
              turn_index: turn,
              role: "assistant",
              content: action.delta,
              citations: null,
              created_at: new Date().toISOString(),
            },
          ],
        };
      }
      return {
        ...state,
        messages: state.messages.map((message) =>
          message.turn_index === state.draftTurn
            ? { ...message, content: message.content + action.delta }
            : message,
        ),
      };
    }
    case "citations":
      return { ...state, citations: action.citations };
    case "notice":
      return { ...state, notices: [...state.notices, action.notice] };
    case "error":
      return { ...state, failure: action.failure };
    case "done":
      return {
        ...state,
        stage: action.stage,
        verdictKind: action.verdictKind,
        partial: action.partial,
      };
    case "partial":
      return { ...state, partial: true };
    case "closed":
      return { ...state, closedAt: new Date().toISOString() };
    case "finish":
      return { ...state, streaming: false };
  }
}

export function toFailure(caught: unknown): StreamFailure {
  if (caught instanceof ApiError) {
    const failure: StreamFailure = { code: caught.code, message: caught.message };
    if (caught.requestId !== undefined) {
      failure.requestId = caught.requestId;
    }
    const reason = caught.details?.reason;
    if (typeof reason === "string") {
      failure.reason = reason;
    }
    return failure;
  }
  return { code: "INTERNAL", message: "Tidak dapat menghubungi server." };
}

function isAbort(caught: unknown): boolean {
  return caught instanceof DOMException && caught.name === "AbortError";
}

export interface TriageSession {
  loaded: boolean;
  loading: boolean;
  failure: StreamFailure | null;
  messages: MessageDto[];
  stage: TriageStage;
  slots: JsonValue;
  missing: string[];
  fastPath: boolean;
  verdictKind: VerdictKind | null;
  closedAt: string | null;
  citations: CitationsEvent | null;
  notices: Notice[];
  streaming: boolean;
  partial: boolean;
  sendTurn: (content: string, logPaste?: string) => Promise<void>;
  stop: () => void;
  reload: () => void;
}

export function useTriageSession(sessionId: string | undefined): TriageSession {
  const [state, dispatch] = useReducer(reducer, undefined, initialState);
  const abortRef = useRef<AbortController | null>(null);
  const loadRef = useRef<() => void>(() => undefined);

  useEffect(() => {
    abortRef.current?.abort();
    abortRef.current = null;
    if (sessionId === undefined) {
      dispatch({ type: "reset" });
      return;
    }
    let cancelled = false;
    const load = () => {
      dispatch({ type: "loading" });
      void (async () => {
        try {
          const detail = await api.getSession(sessionId);
          if (!cancelled) {
            dispatch({ type: "loaded", detail });
          }
        } catch (caught) {
          if (!cancelled) {
            dispatch({ type: "failed", failure: toFailure(caught) });
          }
        }
      })();
    };
    loadRef.current = load;
    load();
    return () => {
      cancelled = true;
      abortRef.current?.abort();
    };
  }, [sessionId]);

  const reload = useCallback(() => {
    loadRef.current();
  }, []);

  const sendTurn = useCallback(
    async (content: string, logPaste?: string) => {
      if (sessionId === undefined) {
        return;
      }
      const controller = new AbortController();
      abortRef.current = controller;
      dispatch({ type: "sendStart", content });
      const body =
        logPaste === undefined || logPaste.length === 0
          ? { content }
          : { content, log_paste: logPaste };
      try {
        const result = await streamMessage(
          sessionId,
          body,
          {
            onStage: (event) => {
              dispatch({ type: "stage", stage: event.stage, fastPath: event.fast_path });
            },
            onSlots: (event) => {
              dispatch({ type: "slots", slots: event.slots, missing: event.missing });
            },
            onToken: (event) => {
              dispatch({ type: "token", delta: event.delta });
            },
            onCitations: (event) => {
              dispatch({ type: "citations", citations: event });
            },
            onNotice: (event) => {
              dispatch({ type: "notice", notice: toNotice(event) });
            },
            onError: (event) => {
              dispatch({
                type: "error",
                failure: {
                  code: event.code,
                  message: event.message,
                  requestId: event.request_id,
                },
              });
            },
            onDone: (event) => {
              dispatch({
                type: "done",
                stage: event.stage,
                verdictKind: event.verdict_kind,
                partial: event.partial,
              });
            },
          },
          { signal: controller.signal },
        );
        if (!result.sawDone) {
          dispatch({ type: "partial" });
        }
      } catch (caught) {
        if (!isAbort(caught)) {
          const failure = toFailure(caught);
          dispatch({ type: "error", failure });
          if (failure.code === "STAGE_CONFLICT" && failure.reason === "SESSION_CLOSED") {
            dispatch({ type: "closed" });
          }
        }
      } finally {
        abortRef.current = null;
        dispatch({ type: "finish" });
      }
    },
    [sessionId],
  );

  const stop = useCallback(() => {
    abortRef.current?.abort();
  }, []);

  return { ...state, sendTurn, stop, reload };
}
