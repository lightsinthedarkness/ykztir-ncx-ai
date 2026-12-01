/**
 * Allowlist for every Markdown link target: absolute http(s) (normalised, no userinfo),
 * an in-app /app path (normalised, no traversal), or a fragment. Whitespace, control
 * characters, backslashes, other schemes and protocol-relative URLs are rejected.
 */
const INTERNAL_ORIGIN = "http://localhost";

function hasUnsafeCharacters(url: string): boolean {
  for (const char of url) {
    const code = char.codePointAt(0) ?? 0;
    if (code <= 0x1f || code === 0x7f) {
      return true;
    }
    if (char.trim().length === 0 || char === "\\") {
      return true;
    }
  }
  return false;
}

function externalUrl(url: string): string | null {
  const lower = url.toLowerCase();
  if (!lower.startsWith("http://") && !lower.startsWith("https://")) {
    return null;
  }
  try {
    const parsed = new URL(url);
    if (
      (parsed.protocol === "https:" || parsed.protocol === "http:") &&
      parsed.hostname.length > 0 &&
      parsed.username === "" &&
      parsed.password === ""
    ) {
      return parsed.href;
    }
  } catch {
    return null;
  }
  return null;
}

function internalUrl(url: string): string | null {
  if (url !== "/app" && !url.startsWith("/app/")) {
    return null;
  }
  try {
    const parsed = new URL(url, INTERNAL_ORIGIN);
    if (parsed.origin !== INTERNAL_ORIGIN) {
      return null;
    }
    if (parsed.pathname !== "/app" && !parsed.pathname.startsWith("/app/")) {
      return null;
    }
    return parsed.pathname + parsed.search + parsed.hash;
  } catch {
    return null;
  }
}

export function safeUrlTransform(url: string): string {
  if (url.length === 0 || hasUnsafeCharacters(url)) {
    return "";
  }
  const external = externalUrl(url);
  if (external !== null) {
    return external;
  }
  const internal = internalUrl(url);
  if (internal !== null) {
    return internal;
  }
  if (url.startsWith("#")) {
    return url;
  }
  return "";
}
