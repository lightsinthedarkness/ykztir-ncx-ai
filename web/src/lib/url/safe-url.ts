/**
 * Allowlist for every Markdown link target: absolute http(s), an in-app /app/... path, or a
 * fragment. Schemes such as javascript:/data:/vbscript:, protocol-relative //host,
 * backslashes and control characters collapse to an empty string (rendered as plain text).
 */
export function safeUrlTransform(url: string): string {
  if (url.length === 0 || url.startsWith("//") || url.includes("\\")) {
    return "";
  }
  for (const char of url) {
    const code = char.codePointAt(0) ?? 0;
    if (code <= 0x1f || code === 0x7f) {
      return "";
    }
  }
  const lower = url.toLowerCase();
  if (lower.startsWith("https://") || lower.startsWith("http://")) {
    return url;
  }
  if (url.startsWith("/app/") || url.startsWith("#")) {
    return url;
  }
  return "";
}
