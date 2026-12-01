/**
 * Clipboard helper shared by CodeBlock and HandoverModal. The fallback uses a textarea with
 * the .sr-only class (never an inline style, so the CSP stays style-src 'self').
 */
export const ADVISORY_TEXT =
  "Referensi baca-saja — verifikasi manual sebelum menjalankan pada Siebel 16 / Oracle 12c. " +
  "Portal ini tidak pernah mengeksekusi perintah ke server produksi.";

export async function copyText(value: string): Promise<boolean> {
  if (
    typeof navigator !== "undefined" &&
    navigator.clipboard !== undefined &&
    typeof navigator.clipboard.writeText === "function"
  ) {
    try {
      await navigator.clipboard.writeText(value);
      return true;
    } catch {
      // Fall through to the legacy path.
    }
  }
  if (typeof document === "undefined") {
    return false;
  }
  const area = document.createElement("textarea");
  area.value = value;
  area.className = "sr-only";
  area.setAttribute("readonly", "");
  document.body.appendChild(area);
  try {
    area.select();
    return typeof document.execCommand === "function" && document.execCommand("copy");
  } catch {
    return false;
  } finally {
    document.body.removeChild(area);
  }
}
