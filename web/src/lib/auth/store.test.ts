// @vitest-environment node
import { beforeEach, describe, expect, it, vi } from "vitest";
import {
  clearSession,
  ensureRefreshed,
  getAccessToken,
  getRefreshToken,
  getSession,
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

  it("clears the session without touching cleanup", () => {
    const controller = new AbortController();
    registerAbort(controller);
    setSession(tokens, 0);

    clearSession();

    expect(getAccessToken()).toBeNull();
    expect(controller.signal.aborted).toBe(false);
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
});
