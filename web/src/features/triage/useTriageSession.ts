import { useCallback, useEffect, useReducer, useRef } from "react";
import { api } from "../../lib/api/client";
import { ApiError } from "../../lib/api/types";
import type {
  CitationsEvent,
  FeedbackDto,
  GroundingStatus,
  JsonValue,
  MessageDto,
  SessionDetailResponse,
  SopSegment,
  StatusEvent,
  SubmitFeedbackRequest,
  TriageStage,
  VerdictKind,
} from "../../lib/api/types";
import { streamMessage } from "../../lib/api/sse";
import { toNotice } from "./types";
import type { Notice, StreamFailure } from "./types";

interface TriageState {
  loadedSessionId: string | null;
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
  suggestions: string[];
  notices: Notice[];
  streaming: boolean;
  partial: boolean;
  activeTurnIndex: number | null;
  draftTurn: number | null;
  feedbackByTurn: Record<number, FeedbackDto>;
  /** Turns where a late GROUNDING_UNVERIFIED notice arrived during streaming. */
  unverifiedTurns: Record<number, boolean>;
  /** Server-owned grounding_status of the active/last live turn. */
  groundingStatus: GroundingStatus | null;
  /** Live `event: status` phase label; cleared on the first token or when the turn ends. */
  turnStatus: StatusEvent | null;
}

type Action =
  | { type: "reset" }
  | { type: "loading" }
  | { type: "loaded"; detail: SessionDetailResponse; feedbackItems?: FeedbackDto[] }
  | { type: "feedbackSaved"; item: FeedbackDto }
  | { type: "failed"; failure: StreamFailure }
  | { type: "sendStart"; content: string }
  | { type: "stage"; stage: TriageStage; fastPath: boolean; turnIndex: number }
  | { type: "status"; status: StatusEvent }
  | { type: "slots"; slots: JsonValue; missing: string[] }
  | { type: "token"; delta: string }
  | { type: "citations"; citations: CitationsEvent }
  | { type: "suggestions"; items: string[] }
  | { type: "notice"; notice: Notice }
  | { type: "error"; failure: StreamFailure }
  | {
      type: "done";
      stage: TriageStage;
      verdictKind: VerdictKind | null;
      partial: boolean;
      groundingStatus: GroundingStatus | undefined;
    }
  | { type: "partial" }
  | { type: "closed" }
  | { type: "finish" };

const initialState = (): TriageState => ({
  loadedSessionId: null,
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
  suggestions: [],
  notices: [],
  streaming: false,
  partial: false,
  activeTurnIndex: null,
  draftTurn: null,
  feedbackByTurn: {},
  unverifiedTurns: {},
  groundingStatus: null,
  turnStatus: null,
});

function nextTurn(messages: MessageDto[]): number {
  return messages.reduce((max, message) => Math.max(max, message.turn_index), 0) + 1;
}

/** Keeps the segment from the session detail when the slots payload does not carry it. */
function slotsWithSegment(slots: JsonValue, segment: SopSegment | null): JsonValue {
  const base =
    slots !== null && typeof slots === "object" && !Array.isArray(slots)
      ? { ...(slots as Record<string, JsonValue>) }
      : {};
  const current = base["segment"];
  if (segment !== null && (current === undefined || current === null || current === "")) {
    base["segment"] = segment;
  }
  return base;
}

function reducer(state: TriageState, action: Action): TriageState {
  switch (action.type) {
    case "reset":
      return initialState();
    case "loading":
      return { ...initialState(), loading: true };
    case "loaded": {
      const feedbackByTurn: Record<number, FeedbackDto> = {};
      for (const item of action.feedbackItems ?? []) {
        feedbackByTurn[item.turn_index] = item;
      }
      return {
        ...initialState(),
        loadedSessionId: action.detail.session_id,
        messages: action.detail.messages.map((message) => ({ ...message, persisted: true })),
        stage: action.detail.stage,
        slots: slotsWithSegment(action.detail.slots, action.detail.segment),
        fastPath: action.detail.fast_path,
        verdictKind: action.detail.verdict_kind,
        closedAt: action.detail.closed_at,
        feedbackByTurn,
      };
    }
    case "feedbackSaved":
      return {
        ...state,
        feedbackByTurn: {
          ...state.feedbackByTurn,
          [action.item.turn_index]: action.item,
        },
      };
    case "failed":
      return { ...initialState(), failure: action.failure };
    case "sendStart": {
      // Prune stale unpersisted messages from a prior failed/partial/aborted turn so a retry
      // never collides with duplicate turn_index values or duplicate React/DOM keys.
      const committed = state.messages.filter((message) => message.persisted !== false);
      const optimisticTurn = nextTurn(committed);
      return {
        ...state,
        streaming: true,
        failure: null,
        notices: [],
        partial: false,
        citations: null,
        suggestions: [],
        activeTurnIndex: null,
        draftTurn: null,
        groundingStatus: null,
        turnStatus: null,
        messages: [
          ...committed,
          {
            turn_index: optimisticTurn,
            role: "user",
            content: action.content,
            citations: null,
            created_at: new Date().toISOString(),
            persisted: false,
          },
        ],
      };
    }
    case "stage": {
      const lastIdx = state.messages.length - 1;
      const reconciled =
        lastIdx >= 0 &&
        state.messages[lastIdx]?.role === "user" &&
        state.messages[lastIdx]?.persisted === false
          ? state.messages.map((message, idx) =>
              idx === lastIdx ? { ...message, turn_index: action.turnIndex } : message,
            )
          : state.messages;
      return {
        ...state,
        stage: action.stage,
        fastPath: action.fastPath,
        activeTurnIndex: action.turnIndex,
        messages: reconciled,
      };
    }
    case "status":
      return { ...state, turnStatus: action.status };
    case "slots":
      return { ...state, slots: action.slots, missing: action.missing };
    case "token": {
      if (state.draftTurn === null) {
        const turn = state.activeTurnIndex ?? nextTurn(state.messages);
        return {
          ...state,
          turnStatus: null,
          draftTurn: turn,
          messages: [
            ...state.messages,
            {
              turn_index: turn,
              role: "assistant",
              content: action.delta,
              citations: null,
              created_at: new Date().toISOString(),
              persisted: false,
            },
          ],
        };
      }
      return {
        ...state,
        turnStatus: null,
        messages: state.messages.map((message) =>
          message.turn_index === state.draftTurn &&
          message.role === "assistant" &&
          message.persisted === false
            ? { ...message, content: message.content + action.delta }
            : message,
        ),
      };
    }
    case "citations":
      return { ...state, citations: action.citations };
    case "suggestions":
      return { ...state, suggestions: action.items };
    case "notice": {
      if (action.notice.code === "REPLY_SANITIZED") {
        const sanitizedNotice: Notice = {
          code: "REPLY_SANITIZED",
          message: "Jawaban disesuaikan agar sesuai kebijakan keamanan & advisory-only.",
        };
        if (state.draftTurn === null) {
          const turn = state.activeTurnIndex ?? nextTurn(state.messages);
          return {
            ...state,
            turnStatus: null,
            draftTurn: turn,
            notices: [...state.notices, sanitizedNotice],
            messages: [
              ...state.messages,
              {
                turn_index: turn,
                role: "assistant",
                content: action.notice.message,
                citations: null,
                created_at: new Date().toISOString(),
                persisted: false,
              },
            ],
          };
        }
        return {
          ...state,
          turnStatus: null,
          notices: [...state.notices, sanitizedNotice],
          messages: state.messages.map((message) =>
            message.turn_index === state.draftTurn &&
            message.role === "assistant" &&
            message.persisted === false
              ? { ...message, content: action.notice.message }
              : message,
          ),
        };
      }
      if (action.notice.code === "GROUNDING_UNVERIFIED") {
        const turnKey = state.draftTurn ?? state.activeTurnIndex;
        return {
          ...state,
          notices: [...state.notices, action.notice],
          groundingStatus: "unverified",
          unverifiedTurns:
            turnKey === null
              ? state.unverifiedTurns
              : { ...state.unverifiedTurns, [turnKey]: true },
        };
      }
      return { ...state, notices: [...state.notices, action.notice] };
    }
    case "error":
      return { ...state, failure: action.failure, suggestions: [], turnStatus: null };
    case "done": {
      const hasLateUnverified = state.notices.some(
        (notice) => notice.code === "GROUNDING_UNVERIFIED",
      );
      const effectiveStatus: GroundingStatus | undefined = action.partial
        ? undefined
        : hasLateUnverified
          ? "unverified"
          : action.groundingStatus;
      let attachedCitations = false;
      const messages =
        !action.partial && state.draftTurn !== null
          ? state.messages.map((message) => {
              if (message.turn_index === state.draftTurn && message.persisted === false) {
                if (message.role === "assistant" && state.citations !== null) {
                  attachedCitations = true;
                  return {
                    ...message,
                    persisted: true,
                    citations: {
                      status: state.citations.status,
                      hits: state.citations.hits,
                      gap: null,
                      ...(effectiveStatus !== undefined
                        ? { grounding_status: effectiveStatus }
                        : {}),
                    },
                  };
                }
                return { ...message, persisted: true };
              }
              return message;
            })
          : state.messages;
      return {
        ...state,
        stage: action.stage,
        verdictKind: action.verdictKind,
        partial: action.partial,
        turnStatus: null,
        groundingStatus: effectiveStatus ?? null,
        citations: attachedCitations ? null : state.citations,
        messages,
      };
    }
    case "partial":
      return { ...state, partial: true };
    case "closed":
      return { ...state, closedAt: new Date().toISOString(), suggestions: [] };
    case "finish":
      return { ...state, streaming: false, turnStatus: null };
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
    const firstBrokenSeq = caught.details?.first_broken_seq;
    if (typeof firstBrokenSeq === "number") {
      failure.firstBrokenSeq = firstBrokenSeq;
    }
    const checked = caught.details?.checked;
    if (typeof checked === "number") {
      failure.checked = checked;
    }
    return failure;
  }
  return { code: "INTERNAL", message: "Tidak dapat menghubungi server." };
}

function isAbort(caught: unknown): boolean {
  return caught instanceof DOMException && caught.name === "AbortError";
}

export interface TriageSession {
  loadedSessionId: string | null;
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
  suggestions: string[];
  notices: Notice[];
  streaming: boolean;
  partial: boolean;
  feedbackByTurn: Record<number, FeedbackDto>;
  unverifiedTurns: Record<number, boolean>;
  groundingStatus: GroundingStatus | null;
  turnStatus: StatusEvent | null;
  sendTurn: (content: string, logPaste?: string) => Promise<void>;
  submitFeedback: (payload: SubmitFeedbackRequest) => Promise<FeedbackDto>;
  stop: () => void;
  reload: () => void;
}

/**
 * Owns one loaded session plus its live turn. A generation counter invalidates everything
 * that belongs to a previous session or a previous reload: stale SSE callbacks, a late
 * getSession response, and a finally block from an aborted stream can never mutate the
 * session the user is looking at now.
 */
export function useTriageSession(sessionId: string | undefined): TriageSession {
  const [state, dispatch] = useReducer(reducer, undefined, initialState);
  const abortRef = useRef<AbortController | null>(null);
  const generationRef = useRef(0);
  const loadRef = useRef<() => void>(() => undefined);

  useEffect(() => {
    generationRef.current += 1;
    abortRef.current?.abort();
    abortRef.current = null;
    if (sessionId === undefined) {
      dispatch({ type: "reset" });
      return;
    }
    let cancelled = false;
    const load = () => {
      abortRef.current?.abort();
      abortRef.current = null;
      const generation = ++generationRef.current;
      dispatch({ type: "loading" });
      void (async () => {
        try {
          const [detail, fb] = await Promise.all([
            api.getSession(sessionId),
            api.listSessionFeedback(sessionId).catch(() => null),
          ]);
          if (!cancelled && generationRef.current === generation) {
            dispatch({ type: "loaded", detail, feedbackItems: fb?.items ?? [] });
          }
        } catch (caught) {
          if (!cancelled && generationRef.current === generation) {
            dispatch({ type: "failed", failure: toFailure(caught) });
          }
        }
      })();
    };
    loadRef.current = load;
    load();
    return () => {
      cancelled = true;
      generationRef.current += 1;
      abortRef.current?.abort();
      abortRef.current = null;
    };
  }, [sessionId]);

  const reload = useCallback(() => {
    loadRef.current();
  }, []);

  const sendTurn = useCallback(
    async (content: string, logPaste?: string) => {
      if (sessionId === undefined || abortRef.current !== null) {
        return;
      }
      const controller = new AbortController();
      const generation = generationRef.current;
      abortRef.current = controller;
      const guarded = (action: Action) => {
        if (generationRef.current === generation) {
          dispatch(action);
        }
      };
      dispatch({ type: "sendStart", content });
      const body =
        logPaste === undefined || logPaste.length === 0
          ? { content }
          : { content, log_paste: logPaste };
      let sawToken = false;
      try {
        const result = await streamMessage(
          sessionId,
          body,
          {
            onStage: (event) => {
              guarded({
                type: "stage",
                stage: event.stage,
                fastPath: event.fast_path,
                turnIndex: event.turn_index,
              });
            },
            onStatus: (event) => {
              guarded({ type: "status", status: event });
            },
            onSlots: (event) => {
              guarded({ type: "slots", slots: event.slots, missing: event.missing });
            },
            onToken: (event) => {
              sawToken = true;
              guarded({ type: "token", delta: event.delta });
            },
            onCitations: (event) => {
              guarded({ type: "citations", citations: event });
            },
            onSuggestions: (event) => {
              guarded({ type: "suggestions", items: event.items });
            },
            onNotice: (event) => {
              guarded({ type: "notice", notice: toNotice(event) });
            },
            onError: (event) => {
              guarded({
                type: "error",
                failure: {
                  code: event.code,
                  message: event.message,
                  requestId: event.request_id,
                },
              });
            },
            onDone: (event) => {
              guarded({
                type: "done",
                stage: event.stage,
                verdictKind: event.verdict_kind,
                partial: event.partial,
                groundingStatus: event.grounding_status,
              });
            },
          },
          { signal: controller.signal },
        );
        if (!result.sawDone) {
          guarded({ type: "partial" });
        }
      } catch (caught) {
        if (isAbort(caught)) {
          if (sawToken) {
            guarded({ type: "partial" });
          }
        } else {
          const failure = toFailure(caught);
          guarded({ type: "error", failure });
          if (failure.code === "STAGE_CONFLICT" && failure.reason === "SESSION_CLOSED") {
            guarded({ type: "closed" });
          }
        }
      } finally {
        if (abortRef.current === controller) {
          abortRef.current = null;
        }
        guarded({ type: "finish" });
      }
    },
    [sessionId],
  );

  const submitFeedback = useCallback(
    async (payload: SubmitFeedbackRequest): Promise<FeedbackDto> => {
      if (sessionId === undefined) {
        throw new Error("no active session");
      }
      const generation = generationRef.current;
      const saved = await api.submitSessionFeedback(sessionId, payload);
      if (generationRef.current === generation) {
        dispatch({ type: "feedbackSaved", item: saved });
      }
      return saved;
    },
    [sessionId],
  );

  const stop = useCallback(() => {
    abortRef.current?.abort();
  }, []);

  return { ...state, sendTurn, submitFeedback, stop, reload };
}
