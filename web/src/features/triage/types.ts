import type { ErrorCode, NoticeEvent } from "../../lib/api/types";

/** A failed turn, whether it arrived as pre-turn JSON or as an SSE error event. */
export interface StreamFailure {
  code: ErrorCode;
  message: string;
  requestId?: string;
  /** Server-side reason for STAGE_CONFLICT (TURN_IN_FLIGHT / SESSION_CLOSED). */
  reason?: string;
  /** AUDIT_CHAIN_BROKEN details. */
  firstBrokenSeq?: number;
  checked?: number;
}

export interface Notice {
  code: string;
  message: string;
}

export function toNotice(event: NoticeEvent): Notice {
  return { code: event.code, message: event.message };
}
