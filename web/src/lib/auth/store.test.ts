// @vitest-environment node
import { beforeEach, describe, expect, it, vi } from "vitest";
import {
  clearSession,
  commitRefreshedSession,
  ensureRefreshed,
  getAccessToken,
  getRefreshToken,
  getSession,
  getSessionEpoch,
  getTerminationReason,
  revokeSession,
  setRefreshHandler,
  setSession,
  subscribe,
} from "./store";
import { cleanupAll, registerAbort } from "../cleanup-registry";
import type { TokenResponse } from "../api/types";

const tokens: TokenResponse = {
  access_token: "access-1",
  refresh_token: "refresh-1",
  expires_in: 900,
  user: { user_id: "user-1", username: "engineer", role: "user_kantor" },
};

const tokensB: TokenResponse = {
  access_token: "access-b",
  refresh_token: "refresh-b",
  expires_in: 900,
  user: { user_id: "user-b", username: "admin", role: "admin_sop" },
};

describe("auth store", () => {
  beforeEach(() => {
    cleanupAll();
    clearSession();
    setRefreshHandler(null);
  });

  it("starts empty", () => {
    expect(getSession()).toEqual({
      accessToken: null,
      refreshToken: null,
      user: null,
      expiresAt: null,
    });
    expect(getAccessToken()).toBeNull();
    expect(getRefreshToken()).toBeNull();
  });

  it("stores the session in memory with an expiry", () => {
    setSession(tokens, 1_000);
    expect(getAccessToken()).toBe("access-1");
    expect(getRefreshToken()).toBe("refresh-1");
    expect(getSession().user).toEqual({
      userId: "user-1",
      username: "engineer",
      role: "user_kantor",
    });
    expect(getSession().expiresAt).toBe(1_000 + 900_000);
  });

  it("notifies subscribers and unsubscribes", () => {
    const listener = vi.fn();
    const unsubscribe = subscribe(listener);

    setSession(tokens, 0);
    expect(listener).toHaveBeenCalledTimes(1);

    unsubscribe();
    clearSession();
    expect(listener).toHaveBeenCalledTimes(1);
  });

  it("bumps the session epoch on every write", () => {
    const start = getSessionEpoch();
    setSession(tokens, 0);
    expect(getSessionEpoch()).toBe(start + 1);
    clearSession();
    expect(getSessionEpoch()).toBe(start + 2);
    setSession(tokensB, 0);
    expect(getSessionEpoch()).toBe(start + 3);
    revokeSession();
    expect(getSessionEpoch()).toBe(start + 4);
  });

  it("clears the session and releases every stream", () => {
    const controller = new AbortController();
    registerAbort(controller);
    setSession(tokens, 0);

    clearSession();

    expect(getAccessToken()).toBeNull();
    expect(controller.signal.aborted).toBe(true);
  });

  it("revokes a session by aborting streams and clearing state", () => {
    const controller = new AbortController();
    registerAbort(controller);
    setSession(tokens, 0);
    const listener = vi.fn();
    subscribe(listener);

    revokeSession();

    expect(controller.signal.aborted).toBe(true);
    expect(getSession().accessToken).toBeNull();
    expect(listener).toHaveBeenCalledTimes(1);
  });

  it("commits a refresh only for the epoch that started it", () => {
    setSession(tokens, 0);
    const expectedEpoch = getSessionEpoch();

    expect(commitRefreshedSession(expectedEpoch, tokensB, 0)).toBe(true);
    expect(getAccessToken()).toBe("access-b");

    const staleEpoch = getSessionEpoch();
    clearSession();
    expect(commitRefreshedSession(staleEpoch, tokensB, 0)).toBe(false);
    expect(getAccessToken()).toBeNull();
  });

  it("refuses a refresh commit once the session was cleared", () => {
    setSession(tokens, 0);
    const expectedEpoch = getSessionEpoch();
    clearSession();

    expect(commitRefreshedSession(expectedEpoch, tokensB, 0)).toBe(false);
    expect(getSession().user).toBeNull();
  });

  it("records a security termination and clears it on the next login", () => {
    revokeSession("security");
    expect(getTerminationReason()).toBe("security");

    setSession(tokens, 0);
    expect(getTerminationReason()).toBeNull();

    revokeSession("security");
    clearSession();
    expect(getTerminationReason()).toBeNull();
  });

  it("resolves false when no refresh handler is registered", async () => {
    await expect(ensureRefreshed()).resolves.toBe(false);
  });

  it("single-flights concurrent refreshes", async () => {
    let release: (value: boolean) => void = () => undefined;
    const handler = vi.fn(
      () =>
        new Promise<boolean>((resolve) => {
          release = resolve;
        }),
    );
    setRefreshHandler(handler);

    const first = ensureRefreshed();
    const second = ensureRefreshed();
    const third = ensureRefreshed();
    expect(handler).toHaveBeenCalledTimes(1);

    release(true);
    await expect(Promise.all([first, second, third])).resolves.toEqual([true, true, true]);
  });

  it("starts a new refresh after the previous one settled", async () => {
    const handler = vi.fn(async () => true);
    setRefreshHandler(handler);

    await ensureRefreshed();
    await ensureRefreshed();

    expect(handler).toHaveBeenCalledTimes(2);
  });

  it("forgets an in-flight refresh when the session is reset", async () => {
    let release: (value: boolean) => void = () => undefined;
    const handler = vi.fn(
      () =>
        new Promise<boolean>((resolve) => {
          release = resolve;
        }),
    );
    setRefreshHandler(handler);

    const pending = ensureRefreshed();
    clearSession();
    release(true);
    await pending;

    const next = ensureRefreshed();
    expect(handler).toHaveBeenCalledTimes(2);
    release(true);
    await next;
  });
});
