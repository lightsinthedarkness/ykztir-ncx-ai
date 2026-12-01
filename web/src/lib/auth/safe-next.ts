/**
 * Validates the ?next= query parameter (spec §3.1). Only same-origin absolute paths pass:
 * control characters, whitespace, a backslash, a protocol-relative prefix or a foreign
 * origin always fall back to the default route. The /app prefix is stripped (including
 * /app?query and /app#hash) so the router basename can never produce /app/app/....
 * /login is refused as a destination to avoid a post-login bounce loop.
 */
export const DEFAULT_NEXT = "/triage";

/** Local sentinel used only to resolve a candidate path; already on the inert allowlist. */
const FALLBACK_ORIGIN = "http://localhost";

function hasControlCharacters(value: string): boolean {
  for (const char of value) {
    const code = char.codePointAt(0) ?? 0;
    if (code <= 0x1f || code === 0x7f) {
      return true;
    }
  }
  return false;
}

function hasWhitespace(value: string): boolean {
  for (const char of value) {
    if (char.trim().length === 0) {
      return true;
    }
  }
  return false;
}

/** Strips every leading /app segment, including the query-only and hash-only forms. */
function stripAppPrefix(value: string): string {
  let current = value;
  while (
    current === "/app" ||
    current.startsWith("/app/") ||
    current.startsWith("/app?") ||
    current.startsWith("/app#")
  ) {
    current = current.slice(4);
    if (current.length === 0) {
      current = "/";
    } else if (current.startsWith("?") || current.startsWith("#")) {
      current = "/" + current;
    }
  }
  return current;
}

export function safeNext(raw: string | null | undefined): string {
  if (raw === null || raw === undefined || hasControlCharacters(raw)) {
    return DEFAULT_NEXT;
  }
  const trimmed = raw.trim();
  if (trimmed.length === 0 || !trimmed.startsWith("/") || trimmed.startsWith("//")) {
    return DEFAULT_NEXT;
  }
  if (hasWhitespace(trimmed) || trimmed.includes("\\")) {
    return DEFAULT_NEXT;
  }
  const candidate = stripAppPrefix(trimmed);
  if (!candidate.startsWith("/") || candidate.startsWith("//")) {
    return DEFAULT_NEXT;
  }
  let decoded: string;
  try {
    decoded = decodeURIComponent(candidate);
  } catch {
    return DEFAULT_NEXT;
  }
  if (
    decoded.startsWith("//") ||
    decoded.includes("\\") ||
    hasControlCharacters(decoded)
  ) {
    return DEFAULT_NEXT;
  }
  let parsed: URL;
  try {
    parsed = new URL(candidate, FALLBACK_ORIGIN);
  } catch {
    return DEFAULT_NEXT;
  }
  if (parsed.origin !== FALLBACK_ORIGIN) {
    return DEFAULT_NEXT;
  }
  if (parsed.pathname === "/login" || parsed.pathname.startsWith("/login/")) {
    return DEFAULT_NEXT;
  }
  if (parsed.pathname === "/app" || parsed.pathname.startsWith("/app/")) {
    return DEFAULT_NEXT;
  }
  return candidate;
}
