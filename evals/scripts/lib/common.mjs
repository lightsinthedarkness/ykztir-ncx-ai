// Shared deterministic rules for the F5 offline validators (spec bagian 4.4).
// No network, no Python, no child processes: pure string checks over local files.
import { readFileSync } from "node:fs";

export class ValidationError extends Error {
  constructor(code, message, { file = null, line = null, path = null } = {}) {
    super(message);
    this.name = "ValidationError";
    this.code = code;
    this.file = file;
    this.line = line;
    this.path = path;
  }

  toString() {
    const where = this.file ? this.file + (this.line ? ":" + this.line : "") : "<input>";
    const at = this.path ? " at " + this.path : "";
    return where + at + " [" + this.code + "] " + this.message;
  }
}

export function fail(code, message, where = {}) {
  throw new ValidationError(code, message, where);
}

/** Canonical placeholder form required by spec bagian 1.2 / 4.4 (Minor 9). */
export const PLACEHOLDER_RE = /^<[A-Z][A-Z0-9_]{1,31}>$/;
const PLACEHOLDER_CANDIDATE_RE = /<[^<>\s]{1,64}>/g;

const IPV4_RE = /\b\d{1,3}\.\d{1,3}\.\d{1,3}\.\d{1,3}\b/g;
const IPV6_RE = /\b(?:[0-9A-Fa-f]{1,4}:){3,7}[0-9A-Fa-f]{0,4}\b/g;
const EMAIL_RE = /[A-Za-z0-9._%+-]+@[A-Za-z0-9-]+(?:\.[A-Za-z0-9-]+)+/g;
const URL_RE = /\b[A-Za-z][A-Za-z0-9+.-]*:\/\/[^\s)\]"']+/g;
const PEM_RE = /-----BEGIN [A-Z ]*PRIVATE KEY-----/;
const BEARER_RE = /\bBearer\s+[A-Za-z0-9._-]{20,}/;
const PASSWORD_RE = /\b(?:password|passwd|pwd)\s*[:=]\s*([^\s,;]+)/gi;
const SK_RE = /\bsk-[A-Za-z0-9]{16,}\b/;
const AKIA_RE = /\bAKIA[0-9A-Z]{16}\b/;
const PHONE_RE = /\b(?:\+62|62|0)8\d{7,12}\b/g;
const CARD_RE = /\b(?:\d[ -]?){13,19}\b/g;

const ALLOWED_IPV4 = new Set(["10.0.0.10"]);
const RFC5737_RE = /^(?:192\.0\.2|198\.51\.100|203\.0\.113)\.(\d{1,3})$/;

function ipv4Allowed(value) {
  if (ALLOWED_IPV4.has(value)) return true;
  const match = RFC5737_RE.exec(value);
  return Boolean(match) && Number(match[1]) <= 255;
}

/** Returns the first privacy violation in ${text}, or null. */
export function findPrivacyViolation(text) {
  for (const match of text.matchAll(IPV4_RE)) {
    if (!ipv4Allowed(match[0])) return { code: "privacy_ip", match: match[0] };
  }
  for (const match of text.matchAll(IPV6_RE)) {
    return { code: "privacy_ip", match: match[0] };
  }
  for (const match of text.matchAll(EMAIL_RE)) {
    if (!match[0].toLowerCase().endsWith("@example.invalid")) {
      return { code: "privacy_email", match: match[0] };
    }
  }
  for (const match of text.matchAll(URL_RE)) {
    return { code: "privacy_url", match: match[0] };
  }
  if (PEM_RE.test(text)) return { code: "privacy_secret", match: "PEM private key" };
  if (BEARER_RE.test(text)) return { code: "privacy_secret", match: "Bearer token" };
  if (SK_RE.test(text)) return { code: "privacy_secret", match: "sk- token" };
  if (AKIA_RE.test(text)) return { code: "privacy_secret", match: "AKIA key id" };
  for (const match of text.matchAll(PASSWORD_RE)) {
    const value = match[1];
    if (!PLACEHOLDER_RE.test(value)) return { code: "privacy_secret", match: match[0] };
  }
  for (const match of text.matchAll(PHONE_RE)) {
    return { code: "privacy_phone", match: match[0] };
  }
  for (const match of text.matchAll(CARD_RE)) {
    const digits = match[0].replace(/[ -]/g, "");
    if (digits.length >= 13 && digits.length <= 19) return { code: "privacy_card", match: match[0] };
  }
  return null;
}

/** Returns the first placeholder that does not match the canonical pattern, or null. */
export function findPlaceholderViolation(text) {
  for (const match of text.matchAll(PLACEHOLDER_CANDIDATE_RE)) {
    if (!PLACEHOLDER_RE.test(match[0])) return { code: "placeholder_invalid", match: match[0] };
  }
  return null;
}

/** Fail-closed privacy + placeholder gate for one string value. */
export function assertCleanText(text, where = {}) {
  const placeholder = findPlaceholderViolation(text);
  if (placeholder) {
    fail(placeholder.code, "placeholder tidak kanonis: " + placeholder.match + " (wajib ^<[A-Z][A-Z0-9_]{1,31}>$)", where);
  }
  const privacy = findPrivacyViolation(text);
  if (privacy) {
    fail(privacy.code, "pelanggaran privasi: " + privacy.match, where);
  }
}

export function readTextFile(path) {
  try {
    return readFileSync(path, "utf8");
  } catch (error) {
    return fail("file_unreadable", "tidak bisa membaca " + path + ": " + error.message, { file: path });
  }
}

/** Very small argv parser: --flag value / --flag=value / --switch. */
export function parseArgs(argv, { switches = [] } = {}) {
  const out = {};
  for (let i = 0; i < argv.length; i += 1) {
    const arg = argv[i];
    if (!arg.startsWith("--")) fail("argv_invalid", "argumen tidak dikenal: " + arg);
    const eq = arg.indexOf("=");
    if (eq > 0) {
      out[arg.slice(2, eq)] = arg.slice(eq + 1);
      continue;
    }
    const name = arg.slice(2);
    if (switches.includes(name)) {
      out[name] = true;
      continue;
    }
    const value = argv[i + 1];
    if (value === undefined || value.startsWith("--")) {
      fail("argv_invalid", "flag --" + name + " membutuhkan nilai");
    }
    out[name] = value;
    i += 1;
  }
  return out;
}
