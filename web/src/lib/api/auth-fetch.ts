import {
  commitRefreshedSession,
  ensureRefreshed,
  getAccessToken,
  getRefreshToken,
  getSessionEpoch,
  revokeSession,
  setRefreshHandler,
} from "../auth/store";
import { registerAbort } from "../cleanup-registry";
import { ApiError, type ErrorEnvelope, type TokenResponse } from "./types";
import { isErrorCode } from "./wire";

/** Endpoints that exchange credentials/tokens: never send an old bearer to them. */
const TOKEN_ENDPOINTS = ["/api/v1/auth/login", "/api/v1/auth/refresh"] as const;
/** A 401 here must not trigger a refresh (logout would rotate the token it is sending). */
const NO_REFRESH_RETRY = [
  "/api/v1/auth/login",
  "/api/v1/auth/refresh",
  "/api/v1/auth/logout",
] as const;

function startsWithAny(path: string, prefixes: readonly string[]): boolean {
  return prefixes.some((prefix) => path.startsWith(prefix));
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

/**
 * The bearer may only ever go to this origin. A WHATWG URL normalises a backslash to a
 * slash, so "/\\evil.com" would otherwise become "//evil.com" off-origin; control
 * characters are rejected for the same reason.
 */
function assertSameOrigin(path: string): void {
  const unsafeCharacter = path.includes("\\")
    ? true
    : Array.from(path).some((char) => {
        const code = char.codePointAt(0) ?? 0;
        return code <= 0x1f || code === 0x7f;
      });
  if (!path.startsWith("/") || path.startsWith("//") || unsafeCharacter) {
    throw new ApiError({
      status: 0,
      code: "INVALID_ARGUMENT",
      message: "authFetch only accepts same-origin absolute paths",
    });
  }
}

async function send(
  path: string,
  init: RequestInit,
  token: string | null,
): Promise<Response> {
  const headers = new Headers(init.headers);
  if (token !== null && !startsWithAny(path, TOKEN_ENDPOINTS)) {
    headers.set("Authorization", "Bearer " + token);
  }
  return fetch(path, { ...init, headers });
}

/**
 * The single network entry point (spec D9): same-origin only, bearer header, one
 * refresh-and-retry on 401, never a retry loop, and no refresh for the auth endpoints.
 * The 401 body is cancelled before the retry so the socket is not held open.
 */
export async function authFetch(
  path: string,
  init: RequestInit = {},
): Promise<Response> {
  assertSameOrigin(path);
  const first = await send(path, init, getAccessToken());
  if (
    first.status !== 401 ||
    startsWithAny(path, NO_REFRESH_RETRY) ||
    init.body instanceof ReadableStream
  ) {
    return first;
  }
  const refreshed = await ensureRefreshed();
  if (!refreshed) {
    return first;
  }
  await first.body?.cancel().catch(() => undefined);
  return send(path, init, getAccessToken());
}

/**
 * Exchanges the refresh token for a new pair. The refresh request is cancellable, and its
 * result is committed only when the session epoch captured at the start is still current:
 * a logout, revoke or re-login that happens mid-flight wins. Any 401 from this endpoint
 * ends the session immediately.
 */
export async function refreshAccessToken(): Promise<boolean> {
  const refreshToken = getRefreshToken();
  if (refreshToken === null) {
    return false;
  }
  const expectedEpoch = getSessionEpoch();
  const controller = new AbortController();
  const unregister = registerAbort(controller);
  try {
    const response = await fetch("/api/v1/auth/refresh", {
      method: "POST",
      headers: { "Content-Type": "application/json", Accept: "application/json" },
      body: JSON.stringify({ refresh_token: refreshToken }),
      signal: controller.signal,
    });
    if (!response.ok) {
      if (response.status === 401 && getSessionEpoch() === expectedEpoch) {
        let reused = false;
        try {
          const error = await parseErrorEnvelope(response);
          reused = error.code === "REFRESH_REUSE_DETECTED";
        } catch {
          reused = false;
        }
        revokeSession(reused ? "security" : undefined);
      }
      return false;
    }
    const tokens = (await response.json()) as TokenResponse;
    return commitRefreshedSession(expectedEpoch, tokens);
  } catch {
    return false;
  } finally {
    unregister();
  }
}

setRefreshHandler(refreshAccessToken);
