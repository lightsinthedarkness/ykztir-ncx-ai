/**
 * Validates the ?next= query parameter (spec §3.1). Only same-origin absolute paths pass:
 * a scheme, a protocol-relative prefix, a backslash, whitespace or a control character
 * always falls back to the default route. The /app prefix is stripped so the router
 * basename can never produce /app/app/....
 */
export const DEFAULT_NEXT = "/triage";

const SCHEME_PATTERN = /^[a-zA-Z][a-zA-Z0-9+.-]*:/;

function hasUnsafeCharacters(value: string): boolean {
  for (const char of value) {
    const code = char.codePointAt(0) ?? 0;
    if (code <= 0x1f || code === 0x7f) {
      return true;
    }
    if (char === "\\") {
      return true;
    }
    if (char.trim().length === 0) {
      return true;
    }
  }
  return false;
}

/** Strips every leading /app segment, so /app/app/triage becomes /triage. */
function stripAppPrefix(value: string): string {
  let current = value;
  while (current === "/app" || current.startsWith("/app/")) {
    current = current === "/app" ? "/" : current.slice(4);
  }
  return current;
}

export function safeNext(raw: string | null | undefined): string {
  if (raw === null || raw === undefined) {
    return DEFAULT_NEXT;
  }
  const trimmed = raw.trim();
  if (trimmed.length === 0 || !trimmed.startsWith("/") || trimmed.startsWith("//")) {
    return DEFAULT_NEXT;
  }
  if (hasUnsafeCharacters(trimmed) || SCHEME_PATTERN.test(trimmed)) {
    return DEFAULT_NEXT;
  }
  const stripped = stripAppPrefix(trimmed);
  if (!stripped.startsWith("/") || stripped.startsWith("//")) {
    return DEFAULT_NEXT;
  }
  return stripped;
}
