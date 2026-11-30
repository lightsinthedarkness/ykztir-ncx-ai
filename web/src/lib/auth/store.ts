import { cleanupAll } from "../cleanup-registry";
import type { SessionUser, TokenResponse } from "../api/types";

/**
 * Memory-only session (spec D1): tokens are never written to localStorage, sessionStorage,
 * IndexedDB or a cookie, so a reload intentionally requires a fresh login.
 */
export interface Session {
  accessToken: string | null;
  refreshToken: string | null;
  user: SessionUser | null;
  expiresAt: number | null;
}

type Listener = () => void;
type RefreshHandler = () => Promise<boolean>;

const emptySession = (): Session => ({
  accessToken: null,
  refreshToken: null,
  user: null,
  expiresAt: null,
});

let session: Session = emptySession();
const listeners = new Set<Listener>();
let refreshHandler: RefreshHandler | null = null;
let refreshInFlight: Promise<boolean> | null = null;

export function getSession(): Session {
  return session;
}

export function getAccessToken(): string | null {
  return session.accessToken;
}

export function getRefreshToken(): string | null {
  return session.refreshToken;
}

export function setSession(tokens: TokenResponse, now: number = Date.now()): void {
  session = {
    accessToken: tokens.access_token,
    refreshToken: tokens.refresh_token,
    user: {
      userId: tokens.user.user_id,
      username: tokens.user.username,
      role: tokens.user.role,
    },
    expiresAt: now + tokens.expires_in * 1000,
  };
  notify();
}

export function clearSession(): void {
  session = emptySession();
  notify();
}

/**
 * Ends the session for a security reason: state is cleared, every stream is aborted and
 * every object URL is revoked before subscribers hear about it.
 */
export function revokeSession(): void {
  session = emptySession();
  cleanupAll();
  notify();
}

export function subscribe(listener: Listener): () => void {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

export function setRefreshHandler(handler: RefreshHandler | null): void {
  refreshHandler = handler;
  refreshInFlight = null;
}

/**
 * Single-flight refresh: N parallel 401 responses trigger exactly one POST /auth/refresh.
 * Resolves false when no handler is registered or the refresh did not succeed.
 */
export function ensureRefreshed(): Promise<boolean> {
  if (!refreshHandler) {
    return Promise.resolve(false);
  }
  if (!refreshInFlight) {
    const handler = refreshHandler;
    refreshInFlight = handler().finally(() => {
      refreshInFlight = null;
    });
  }
  return refreshInFlight;
}

function notify(): void {
  for (const listener of [...listeners]) {
    listener();
  }
}
