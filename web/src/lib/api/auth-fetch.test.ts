// @vitest-environment node
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  authFetch,
  parseErrorEnvelope,
  refreshAccessToken,
  toApiError,
} from "./auth-fetch";
import {
  clearSession,
  getAccessToken,
  getRefreshToken,
  getTerminationReason,
  revokeSession,
  setSession,
} from "../auth/store";
import { cleanupAll, registerAbort } from "../cleanup-registry";
import { ApiError, type TokenResponse } from "./types";

const tokens: TokenResponse = {
  access_token: "access-new",
  refresh_token: "refresh-new",
  expires_in: 900,
  user: { user_id: "user-1", username: "engineer", role: "user_kantor" },
};

function jsonResponse(
  status: number,
  body: unknown,
  headers: Record<string, string> = {},
): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "Content-Type": "application/json", ...headers },
  });
}

function envelope(code: string, details?: Record<string, unknown>): unknown {
  return { error: { code, message: "boom", request_id: "req-1", ...(details === undefined ? {} : { details }) } };
}

describe("authFetch", () => {
  beforeEach(() => {
    cleanupAll();
    clearSession();
    vi.restoreAllMocks();
  });

  afterEach(() => {
    vi.unstubAllGlobals();
  });

  it("adds the bearer header and returns non-401 responses untouched", async () => {
    setSession(tokens, 0);
    const fetchMock = vi.fn<(url: string, init?: RequestInit) => Promise<Response>>(
      async () => jsonResponse(200, { ok: true }),
    );
    vi.stubGlobal("fetch", fetchMock);

    const response = await authFetch("/api/v1/auth/me");
    expect(response.status).toBe(200);
    const call = fetchMock.mock.calls[0];
    expect(call?.[0]).toBe("/api/v1/auth/me");
    expect(new Headers(call?.[1]?.headers).get("Authorization")).toBe("Bearer access-new");
    expect(fetchMock).toHaveBeenCalledTimes(1);
  });

  it("refreshes once and retries with the new token", async () => {
    setSession({ ...tokens, access_token: "access-old" }, 0);
    let call = 0;
    const fetchMock = vi.fn<(url: string, init?: RequestInit) => Promise<Response>>(async (url) => {
      call += 1;
      if (url === "/api/v1/auth/refresh") {
        return jsonResponse(200, tokens);
      }
      return call === 1 ? jsonResponse(401, envelope("UNAUTHORIZED")) : jsonResponse(200, {});
    });
    vi.stubGlobal("fetch", fetchMock);

    const response = await authFetch("/api/v1/sessions");
    expect(response.status).toBe(200);
    expect(getAccessToken()).toBe("access-new");
    const calls = fetchMock.mock.calls;
    expect(calls[0]?.[0]).toBe("/api/v1/sessions");
    expect(calls[1]?.[0]).toBe("/api/v1/auth/refresh");
    expect(calls[2]?.[0]).toBe("/api/v1/sessions");
    expect(new Headers(calls[2]?.[1]?.headers).get("Authorization")).toBe("Bearer access-new");
  });

  it("single-flights five parallel 401 responses into one refresh", async () => {
    setSession({ ...tokens, access_token: "access-old" }, 0);
    let refreshCalls = 0;
    let refreshed = false;
    const fetchMock = vi.fn(async (url: string) => {
      if (url === "/api/v1/auth/refresh") {
        refreshCalls += 1;
        await Promise.resolve();
        refreshed = true;
        return jsonResponse(200, tokens);
      }
      return refreshed ? jsonResponse(200, {}) : jsonResponse(401, envelope("UNAUTHORIZED"));
    });
    vi.stubGlobal("fetch", fetchMock);

    const responses = await Promise.all(
      Array.from({ length: 5 }, () => authFetch("/api/v1/sessions")),
    );

    expect(refreshCalls).toBe(1);
    expect(responses.every((response) => response.status === 200)).toBe(true);
  });

  it("does not refresh when the auth endpoints themselves return 401", async () => {
    const fetchMock = vi.fn(async () => jsonResponse(401, envelope("INVALID_CREDENTIALS")));
    vi.stubGlobal("fetch", fetchMock);

    const response = await authFetch("/api/v1/auth/login", { method: "POST" });
    expect(response.status).toBe(401);
    expect(fetchMock).toHaveBeenCalledTimes(1);
  });

  it("returns the original 401 when no refresh token is stored", async () => {
    const fetchMock = vi.fn(async () => jsonResponse(401, envelope("UNAUTHORIZED")));
    vi.stubGlobal("fetch", fetchMock);

    const response = await authFetch("/api/v1/sessions");
    expect(response.status).toBe(401);
    expect(fetchMock).toHaveBeenCalledTimes(1);
  });

  it("revokes the session when the refresh token was reused", async () => {
    setSession(tokens, 0);
    const controller = new AbortController();
    registerAbort(controller);
    const fetchMock = vi.fn(async (url: string) => {
      if (url === "/api/v1/auth/refresh") {
        return jsonResponse(401, envelope("REFRESH_REUSE_DETECTED"));
      }
      return jsonResponse(401, envelope("UNAUTHORIZED"));
    });
    vi.stubGlobal("fetch", fetchMock);

    const response = await authFetch("/api/v1/sessions");
    expect(response.status).toBe(401);
    expect(getAccessToken()).toBeNull();
    expect(controller.signal.aborted).toBe(true);
  });

  it("refreshAccessToken reports failure without a refresh token", async () => {
    const fetchMock = vi.fn(async () => jsonResponse(200, tokens));
    vi.stubGlobal("fetch", fetchMock);
    await expect(refreshAccessToken()).resolves.toBe(false);
    expect(fetchMock).not.toHaveBeenCalled();
  });

  it("refreshAccessToken stores the rotated pair on success", async () => {
    setSession(tokens, 0);
    vi.stubGlobal("fetch", vi.fn(async () => jsonResponse(200, tokens)));
    await expect(refreshAccessToken()).resolves.toBe(true);
    expect(getAccessToken()).toBe("access-new");
  });
});

describe("toApiError", () => {
  it("maps a full envelope", () => {
    const error = toApiError(500, envelope("AUDIT_CHAIN_BROKEN", { first_broken_seq: 7, checked: 9 }));
    expect(error).toBeInstanceOf(ApiError);
    expect(error.code).toBe("AUDIT_CHAIN_BROKEN");
    expect(error.status).toBe(500);
    expect(error.message).toBe("boom");
    expect(error.requestId).toBe("req-1");
    expect(error.details).toEqual({ first_broken_seq: 7, checked: 9 });
  });

  it("keeps lockout and rate-limit details", () => {
    const locked = toApiError(423, envelope("ACCOUNT_LOCKED", { locked_until: "2026-12-01T00:00:00Z" }));
    expect(locked.code).toBe("ACCOUNT_LOCKED");
    expect(locked.details?.locked_until).toBe("2026-12-01T00:00:00Z");

    const limited = toApiError(429, envelope("RATE_LIMITED", { retry_after_secs: 30 }));
    expect(limited.code).toBe("RATE_LIMITED");
    expect(limited.details?.retry_after_secs).toBe(30);
  });

  it("falls back for unknown codes and malformed bodies", () => {
    const unknown = toApiError(502, envelope("SOMETHING_NEW"));
    expect(unknown.code).toBe("INTERNAL");
    expect(unknown.message).toBe("boom");

    const empty = toApiError(500, null);
    expect(empty.code).toBe("INTERNAL");
    expect(empty.message).toBe("HTTP 500");
    expect(empty.details).toBeUndefined();

    const notAnObject = toApiError(400, { error: { code: "INVALID_ARGUMENT", message: "x", details: ["nope"] } });
    expect(notAnObject.details).toBeUndefined();
  });

  it("prefers the body request id and falls back to the header", () => {
    expect(toApiError(400, envelope("INVALID_ARGUMENT"), "header-id").requestId).toBe("req-1");
    expect(toApiError(400, { error: { code: "INVALID_ARGUMENT", message: "x" } }, "header-id").requestId).toBe("header-id");
  });
});

describe("parseErrorEnvelope", () => {
  it("reads a JSON envelope", async () => {
    const response = jsonResponse(409, envelope("REVIEW_CONFLICT"));
    const error = await parseErrorEnvelope(response);
    expect(error.code).toBe("REVIEW_CONFLICT");
  });

  it("survives a non-JSON body and uses the request-id header", async () => {
    const response = new Response("gateway", {
      status: 502,
      headers: { "x-request-id": "gw-1" },
    });
    const error = await parseErrorEnvelope(response);
    expect(error.code).toBe("INTERNAL");
    expect(error.message).toBe("HTTP 502");
    expect(error.requestId).toBe("gw-1");
  });
});

describe("authFetch hardening", () => {
  const tokensB: TokenResponse = {
    access_token: "access-b",
    refresh_token: "refresh-b",
    expires_in: 900,
    user: { user_id: "user-b", username: "admin", role: "admin_sop" },
  };

  beforeEach(() => {
    cleanupAll();
    clearSession();
    vi.restoreAllMocks();
  });

  afterEach(() => {
    vi.unstubAllGlobals();
  });

  const flush = () => new Promise((resolve) => setTimeout(resolve, 0));

  it("rejects non-same-origin paths before touching fetch", async () => {
    const fetchMock = vi.fn();
    vi.stubGlobal("fetch", fetchMock);
    await expect(authFetch("https://evil.test/api")).rejects.toMatchObject({
      code: "INVALID_ARGUMENT",
      status: 0,
    });
    await expect(authFetch("//evil.test/api")).rejects.toBeInstanceOf(ApiError);
    await expect(authFetch("api/v1/sessions")).rejects.toBeInstanceOf(ApiError);
    expect(fetchMock).not.toHaveBeenCalled();
  });

  it("never sends a bearer to the token endpoints", async () => {
    setSession(tokens, 0);
    const fetchMock = vi.fn<(url: string, init?: RequestInit) => Promise<Response>>(
      async () => jsonResponse(200, tokens),
    );
    vi.stubGlobal("fetch", fetchMock);

    await authFetch("/api/v1/auth/login", { method: "POST" });
    await authFetch("/api/v1/auth/refresh", { method: "POST" });

    expect(new Headers(fetchMock.mock.calls[0]?.[1]?.headers).get("Authorization")).toBeNull();
    expect(new Headers(fetchMock.mock.calls[1]?.[1]?.headers).get("Authorization")).toBeNull();
  });

  it("does not refresh after a 401 from logout but still sends the bearer", async () => {
    setSession(tokens, 0);
    const fetchMock = vi.fn<(url: string, init?: RequestInit) => Promise<Response>>(
      async () => jsonResponse(401, envelope("UNAUTHORIZED")),
    );
    vi.stubGlobal("fetch", fetchMock);

    const response = await authFetch("/api/v1/auth/logout", {
      method: "POST",
      body: JSON.stringify({ refresh_token: "refresh-new" }),
    });

    expect(response.status).toBe(401);
    expect(fetchMock).toHaveBeenCalledTimes(1);
    expect(new Headers(fetchMock.mock.calls[0]?.[1]?.headers).get("Authorization")).toBe(
      "Bearer access-new",
    );
  });

  it("cancels the 401 body and replays the original JSON body on retry", async () => {
    setSession(tokens, 0);
    let dataCalls = 0;
    const bodies: string[] = [];
    const fetchMock = vi.fn(async (url: string, init: RequestInit = {}) => {
      if (url === "/api/v1/auth/refresh") {
        return jsonResponse(200, tokens);
      }
      dataCalls += 1;
      bodies.push(String(init.body));
      return dataCalls === 1 ? jsonResponse(401, envelope("UNAUTHORIZED")) : jsonResponse(200, {});
    });
    vi.stubGlobal("fetch", fetchMock);

    const response = await authFetch("/api/v1/sessions", {
      method: "POST",
      body: JSON.stringify({ content: "halo" }),
    });

    expect(response.status).toBe(200);
    expect(bodies).toEqual([JSON.stringify({ content: "halo" }), JSON.stringify({ content: "halo" })]);
  });

  it("never retries a streamed upload", async () => {
    setSession(tokens, 0);
    const fetchMock = vi.fn(async () => jsonResponse(401, envelope("UNAUTHORIZED")));
    vi.stubGlobal("fetch", fetchMock);
    const body = new ReadableStream<Uint8Array>({
      start(controller) {
        controller.enqueue(new Uint8Array([1]));
        controller.close();
      },
    });

    const response = await authFetch("/api/v1/sessions", { method: "POST", body });

    expect(response.status).toBe(401);
    expect(fetchMock).toHaveBeenCalledTimes(1);
  });

  it("does not resurrect a session logged out during the refresh", async () => {
    setSession(tokens, 0);
    let resolveRefresh: (response: Response) => void = () => undefined;
    let dataCalls = 0;
    const fetchMock = vi.fn((url: string) => {
      if (url === "/api/v1/auth/refresh") {
        return new Promise<Response>((resolve) => {
          resolveRefresh = resolve;
        });
      }
      dataCalls += 1;
      return Promise.resolve(jsonResponse(401, envelope("UNAUTHORIZED")));
    });
    vi.stubGlobal("fetch", fetchMock);

    const pending = authFetch("/api/v1/sessions");
    await flush();
    revokeSession();
    resolveRefresh(jsonResponse(200, { ...tokens, access_token: "stale-access" }));

    const response = await pending;
    expect(response.status).toBe(401);
    expect(getAccessToken()).toBeNull();
    expect(dataCalls).toBe(1);
  });

  it("keeps user B when user A refresh resolves late", async () => {
    setSession(tokens, 0);
    let resolveRefresh: (response: Response) => void = () => undefined;
    const fetchMock = vi.fn((url: string) => {
      if (url === "/api/v1/auth/refresh") {
        return new Promise<Response>((resolve) => {
          resolveRefresh = resolve;
        });
      }
      return Promise.resolve(jsonResponse(401, envelope("UNAUTHORIZED")));
    });
    vi.stubGlobal("fetch", fetchMock);

    const pending = authFetch("/api/v1/sessions");
    await flush();
    setSession(tokensB, 0);
    resolveRefresh(jsonResponse(200, { ...tokens, access_token: "stale-access" }));

    await pending;
    expect(getAccessToken()).toBe("access-b");
    expect(getRefreshToken()).toBe("refresh-b");
  });

  it("cancels an in-flight refresh when the session is revoked", async () => {
    setSession(tokens, 0);
    let refreshSignal: AbortSignal | undefined;
    const fetchMock = vi.fn((url: string, init: RequestInit = {}) => {
      if (url === "/api/v1/auth/refresh") {
        refreshSignal = init.signal ?? undefined;
        return new Promise<Response>((_resolve, reject) => {
          init.signal?.addEventListener("abort", () => {
            reject(new DOMException("aborted", "AbortError"));
          });
        });
      }
      return Promise.resolve(jsonResponse(401, envelope("UNAUTHORIZED")));
    });
    vi.stubGlobal("fetch", fetchMock);

    const pending = authFetch("/api/v1/sessions");
    await flush();
    revokeSession();

    const response = await pending;
    expect(response.status).toBe(401);
    expect(refreshSignal?.aborted).toBe(true);
    expect(getAccessToken()).toBeNull();
  });

  it("revokes on any 401 from the refresh endpoint, not only reuse", async () => {
    setSession(tokens, 0);
    const controller = new AbortController();
    registerAbort(controller);
    const fetchMock = vi.fn(async (url: string) =>
      url === "/api/v1/auth/refresh"
        ? jsonResponse(401, envelope("UNAUTHORIZED"))
        : jsonResponse(401, envelope("UNAUTHORIZED")),
    );
    vi.stubGlobal("fetch", fetchMock);

    const response = await authFetch("/api/v1/sessions");

    expect(response.status).toBe(401);
    expect(getAccessToken()).toBeNull();
    expect(controller.signal.aborted).toBe(true);
  });

  it("rejects a backslash-smuggled origin", async () => {
    const fetchMock = vi.fn();
    vi.stubGlobal("fetch", fetchMock);
    await expect(authFetch("/\\evil.com")).rejects.toMatchObject({
      code: "INVALID_ARGUMENT",
      status: 0,
    });
    expect(fetchMock).not.toHaveBeenCalled();
  });

  it("marks a reused refresh token as a security termination", async () => {
    setSession(tokens, 0);
    const fetchMock = vi.fn(async (url: string) =>
      url === "/api/v1/auth/refresh"
        ? jsonResponse(401, envelope("REFRESH_REUSE_DETECTED"))
        : jsonResponse(401, envelope("UNAUTHORIZED")),
    );
    vi.stubGlobal("fetch", fetchMock);

    await authFetch("/api/v1/sessions");

    expect(getTerminationReason()).toBe("security");
    expect(getAccessToken()).toBeNull();
  });

  it("does not mark a plain 401 refresh failure as security", async () => {
    setSession(tokens, 0);
    vi.stubGlobal(
      "fetch",
      vi.fn(async (url: string) =>
        url === "/api/v1/auth/refresh"
          ? jsonResponse(401, envelope("UNAUTHORIZED"))
          : jsonResponse(401, envelope("UNAUTHORIZED")),
      ),
    );

    await authFetch("/api/v1/sessions");

    expect(getTerminationReason()).toBeNull();
  });
});

