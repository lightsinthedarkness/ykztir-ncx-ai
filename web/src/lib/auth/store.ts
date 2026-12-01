import { cleanupAll } from "../cleanup-registry";
import type { SessionUser, TokenResponse } from "../api/types";

/**
 * Memory-only session (spec D1): tokens are never written to localStorage, sessionStorage,
 * IndexedDB or a cookie, so a reload intentionally requires a fresh login.
 *
 * Every write bumps a monotonic epoch. A refresh response is only committed when the epoch
 * it captured is still current, so a logout, revoke or re-login that happened while the
 * refresh was in flight can never resurrect the old user.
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
let sessionEpoch = 0;
const listeners = new Set<Listener>();
let refreshHandler: RefreshHandler | null = null;
let refreshInFlight: Promise<boolean> | null = null;

export function getSession(): Session {
  return session;
}

export function getSessionEpoch(): number {
  return sessionEpoch;
}

export function getAccessToken(): string | null {
  return session.accessToken;
}

export function getRefreshToken(): string | null {
  return session.refreshToken;
}

function applySession(tokens: TokenResponse, now: number): void {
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
  sessionEpoch += 1;
  refreshInFlight = null;
  notify();
}

function resetSession(): void {
  session = emptySession();
  sessionEpoch += 1;
  refreshInFlight = null;
  notify();
}

export function setSession(tokens: TokenResponse, now: number = Date.now()): void {
  applySession(tokens, now);
}

/** Clears state and releases every stream and blob URL owned by the session. */
export function clearSession(): void {
  cleanupAll();
  resetSession();
}

/**
 * Ends the session for a security reason: state is cleared, every stream is aborted and
 * every object URL is revoked before subscribers hear about it.
 */
export function revokeSession(): void {
  cleanupAll();
  resetSession();
}

/**
 * Commits a refresh result only when the session is still the one that started the
 * refresh. Returns false for a stale epoch or a session that was cleared meanwhile.
 */
export function commitRefreshedSession(
  expectedEpoch: number,
  tokens: TokenResponse,
  now: number = Date.now(),
): boolean {
  if (sessionEpoch !== expectedEpoch || session.refreshToken === null) {
    return false;
  }
  applySession(tokens, now);
  return true;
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
  if (refreshHandler === null) {
    return Promise.resolve(false);
  }
  if (refreshInFlight === null) {
    const handler = refreshHandler;
    const pending = handler().finally(() => {
      if (refreshInFlight === pending) {
        refreshInFlight = null;
      }
    });
    refreshInFlight = pending;
  }
  return refreshInFlight;
}

function notify(): void {
  for (const listener of [...listeners]) {
    listener();
  }
}
