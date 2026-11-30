import {
  ensureRefreshed,
  getAccessToken,
  getRefreshToken,
  revokeSession,
  setRefreshHandler,
  setSession,
} from "../auth/store";
import { ApiError, type ErrorEnvelope, type TokenResponse } from "./types";
import { isErrorCode } from "./wire";

const AUTH_ENDPOINTS = ["/api/v1/auth/login", "/api/v1/auth/refresh"] as const;

function isAuthEndpoint(path: string): boolean {
  return AUTH_ENDPOINTS.some((endpoint) => path.startsWith(endpoint));
}

function readDetails(value: unknown): Record<string, unknown> | undefined {
  if (value !== null && typeof value === "object" && !Array.isArray(value)) {
    return value as Record<string, unknown>;
  }
  return undefined;
}

/** Normalises any non-2xx body into the single error type the UI handles. */
export function toApiError(
  status: number,
  body: unknown,
  fallbackRequestId?: string,
): ApiError {
  const envelope = body as Partial<ErrorEnvelope> | null;
  const error = envelope?.error;
  const rawCode = typeof error?.code === "string" ? error.code : "INTERNAL";
  const message =
    typeof error?.message === "string" && error.message.length > 0
      ? error.message
      : "HTTP " + String(status);
  const requestId =
    typeof error?.request_id === "string" ? error.request_id : fallbackRequestId;
  return new ApiError({
    status,
    code: isErrorCode(rawCode) ? rawCode : "INTERNAL",
    message,
    details: readDetails(error?.details),
    requestId,
  });
}

export async function parseErrorEnvelope(response: Response): Promise<ApiError> {
  let body: unknown = null;
  try {
    body = await response.json();
  } catch {
    body = null;
  }
  const headerRequestId = response.headers.get("x-request-id") ?? undefined;
  return toApiError(response.status, body, headerRequestId);
}

async function send(
  path: string,
  init: RequestInit,
  token: string | null,
): Promise<Response> {
  const headers = new Headers(init.headers);
  if (token !== null) {
    headers.set("Authorization", "Bearer " + token);
  }
  return fetch(path, { ...init, headers });
}

/**
 * The single network entry point (spec D9): bearer header, one refresh-and-retry on 401,
 * never a retry loop, and no refresh attempt for the auth endpoints themselves.
 */
export async function authFetch(
  path: string,
  init: RequestInit = {},
): Promise<Response> {
  const first = await send(path, init, getAccessToken());
  if (first.status !== 401 || isAuthEndpoint(path)) {
    return first;
  }
  const refreshed = await ensureRefreshed();
  if (!refreshed) {
    return first;
  }
  return send(path, init, getAccessToken());
}

/**
 * Exchanges the refresh token for a new pair. A reused or invalid refresh token ends the
 * session immediately (state cleared, streams aborted, object URLs revoked).
 */
export async function refreshAccessToken(): Promise<boolean> {
  const refreshToken = getRefreshToken();
  if (refreshToken === null) {
    return false;
  }
  const response = await fetch("/api/v1/auth/refresh", {
    method: "POST",
    headers: { "Content-Type": "application/json", Accept: "application/json" },
    body: JSON.stringify({ refresh_token: refreshToken }),
  });
  if (!response.ok) {
    const error = await parseErrorEnvelope(response);
    if (
      error.code === "REFRESH_REUSE_DETECTED" ||
      error.code === "INVALID_REFRESH_TOKEN"
    ) {
      revokeSession();
    }
    return false;
  }
  setSession((await response.json()) as TokenResponse);
  return true;
}

setRefreshHandler(refreshAccessToken);
