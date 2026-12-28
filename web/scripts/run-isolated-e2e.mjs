#!/usr/bin/env node
/**
 * Executable isolated E2E harness (SPEC-F7 §2.1 #4, D01, D03, C03).
 *
 * Independently resolves and validates every effective endpoint (browser origin,
 * PostgreSQL, Qdrant, optional Qdrant HTTP check, bind IP:port, JWT secret,
 * absolute assets root, and matching BGE model/tokenizer paths) BEFORE
 * probing ports, migrating, spawning `triage-api`, seeding, or sending any HTTP
 * request. Never touches live UAT or inherited live environment bindings.
 */
import { spawn, spawnSync } from "node:child_process";
import { createHash, randomBytes, randomUUID } from "node:crypto";
import dns from "node:dns/promises";
import {
  existsSync as fsExistsSync,
  mkdirSync,
  mkdtempSync,
  rmSync,
  statSync,
  writeFileSync,
} from "node:fs";
import net from "node:net";
import { tmpdir } from "node:os";
import { isAbsolute, join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const LOOPBACK_HOSTS = new Set(["127.0.0.1", "localhost", "::1"]);
const WILDCARD_IPS = new Set(["0.0.0.0", "::"]);
const BUILTIN_LIVE_HOST_PATTERNS = ["lightvela", "ykztir"];
const DISPOSABLE_DB_NAME_MARKER = /(?:^|[_-])(e2e|disposable)(?:[_-]|$)/i;
const DEFAULT_QDRANT_COLLECTION = "sop_chunks_v1";
const DEFAULT_QDRANT_DENSE_VECTOR_NAME = "dense";
const DEFAULT_QDRANT_DENSE_DIM = 1024;
const DEFAULT_QDRANT_MAX_PAGES = 100;
const STD_QDRANT_GRPC_PORT = "6334";
const STD_QDRANT_REST_PORT = "6333";
const E2E_OWNER_POINT_ID = "00000000-0000-4000-8000-00000000e2e0";
const MAX_STDIO_LINE_BUFFER_BYTES = 65_536;
const MIN_JWT_SECRET_BYTES = 32;

// Valid 1x1 transparent PNG bytes written for the run-owned pending asset fixture.
const SYNTHETIC_PNG_BYTES = Buffer.from(
  "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=",
  "base64",
);

const MINIMAL_OS_ENV_ALLOWLIST = new Set([
  "PATH",
  "SYSTEMROOT",
  "WINDIR",
  "COMSPEC",
  "PATHEXT",
  "TEMP",
  "TMP",
  "HOME",
  "USERPROFILE",
  "APPDATA",
  "LOCALAPPDATA",
  "HOMEDRIVE",
  "HOMEPATH",
  "SYSTEMDRIVE",
  "NUMBER_OF_PROCESSORS",
  "PROCESSOR_ARCHITECTURE",
  "OS",
  "LANG",
  "LC_ALL",
  "LC_CTYPE",
  "TERM",
  "TZ",
  "TMPDIR",
  "USER",
  "LOGNAME",
  "SHELL",
  "SSL_CERT_FILE",
  "SSL_CERT_DIR",
  "NODE_EXTRA_CA_CERTS",
]);
const EXPLICIT_CANDIDATE_ENV_KEYS = new Set([
  "TRIAGE_BIND_ADDR",
  "TRIAGE_DATABASE_URL",
  "TRIAGE_QDRANT_URL",
  "TRIAGE_BGE_MODEL_PATH",
  "TRIAGE_BGE_TOKENIZER_DIR",
  "TRIAGE_PORTAL_STATIC_DIR",
  "TRIAGE_JWT_SECRET",
  "TRIAGE_ASSETS_ROOT",
]);
const FORBIDDEN_CHILD_ENV_KEYS = new Set([
  "DATABASE_URL",
  "PGHOST",
  "PGPORT",
  "PGDATABASE",
  "PGUSER",
  "PGPASSWORD",
  "PGPASSFILE",
  "BASE_URL",
  "E2E_BASE_URL",
  "E2E_ISOLATED_DB_URL",
  "E2E_ISOLATED_QDRANT_URL",
  "E2E_ISOLATED_QDRANT_HTTP_URL",
  "E2E_JWT_SECRET",
  "E2E_PERF_USERS",
  "E2E_ADMIN_PASSWORD",
  "E2E_USER_PASSWORD",
  "E2E_ADMIN_USERNAME",
  "E2E_USER_USERNAME",
  "QDRANT_API_KEY",
  "QDRANT_HTTP_URL",
  "JWT_SECRET",
  "TRIAGE_QDRANT_API_KEY",
  "TRIAGE_GRAPHITI_BASE_URL",
]);
const SELF_SCRIPT_PATH = resolve(fileURLToPath(import.meta.url));

function isMinimalOsEnvKey(key) {
  const canonical = process.platform === "win32" ? key.toUpperCase() : key;
  return MINIMAL_OS_ENV_ALLOWLIST.has(canonical);
}

function buildMinimalOsEnv(env = process.env) {
  const clean = {};
  if (env && typeof env === "object") {
    for (const [key, value] of Object.entries(env)) {
      if (value === undefined) {
        continue;
      }
      if (isMinimalOsEnvKey(key)) {
        clean[key] = value;
      }
    }
  }
  return clean;
}

function normalizeHost(raw) {
  return String(raw).trim().toLowerCase().replace(/^\[|\]$/g, "");
}

function parseIpv6Hextets(raw) {
  const input = normalizeHost(raw);
  if (!net.isIPv6(input)) {
    return null;
  }
  const withoutZone = input.split("%")[0];
  let work = withoutZone;
  const lastColon = work.lastIndexOf(":");
  if (lastColon !== -1) {
    const tail = work.slice(lastColon + 1);
    if (net.isIPv4(tail)) {
      const octets = tail.split(".").map((n) => Number.parseInt(n, 10));
      const hi = ((octets[0] << 8) | octets[1]).toString(16);
      const lo = ((octets[2] << 8) | octets[3]).toString(16);
      work = `${work.slice(0, lastColon + 1)}${hi}:${lo}`;
    }
  }
  const halves = work.split("::");
  if (halves.length > 2) {
    return null;
  }
  let groups;
  if (halves.length === 2) {
    const left = halves[0].length > 0 ? halves[0].split(":") : [];
    const right = halves[1].length > 0 ? halves[1].split(":") : [];
    const missing = 8 - left.length - right.length;
    if (missing < 1) {
      return null;
    }
    groups = [...left, ...new Array(missing).fill("0"), ...right];
  } else {
    groups = work.split(":");
  }
  if (groups.length !== 8 || groups.some((g) => !/^[0-9a-f]{1,4}$/i.test(g))) {
    return null;
  }
  return groups.map((g) => Number.parseInt(g, 16));
}

export function normalizeIp(raw) {
  const normalized = normalizeHost(raw);
  const hextets = parseIpv6Hextets(normalized);
  if (hextets === null) {
    return normalized;
  }
  if (hextets.slice(0, 5).every((h) => h === 0) && hextets[5] === 0xffff) {
    return `${(hextets[6] >> 8) & 0xff}.${hextets[6] & 0xff}.${(hextets[7] >> 8) & 0xff}.${hextets[7] & 0xff}`;
  }
  const expanded = hextets.map((h) => h.toString(16)).join(":");
  return new URL(`http://[${expanded}]/`).hostname.slice(1, -1);
}

export function isLoopbackIp(raw) {
  const ip = normalizeIp(raw);
  if (ip === "::1") {
    return true;
  }
  if (net.isIPv4(ip)) {
    const firstOctet = Number.parseInt(ip.split(".")[0], 10);
    return firstOctet === 127;
  }
  const hextets = parseIpv6Hextets(ip);
  if (hextets !== null) {
    return hextets.slice(0, 7).every((h) => h === 0) && hextets[7] === 1;
  }
  return false;
}

function assertLoopbackAllowed(host, resolvedIps, label, allowLoopback) {
  if (allowLoopback) {
    return;
  }
  const normHost = normalizeHost(host);
  if (LOOPBACK_HOSTS.has(normHost) || isLoopbackIp(normHost)) {
    throw new Error(
      `Refusing unapproved loopback ${label} (${normHost}) without E2E_ALLOW_LOOPBACK=1`,
    );
  }
  for (const ip of resolvedIps) {
    if (isLoopbackIp(ip)) {
      throw new Error(
        `Refusing unapproved loopback ${label}: host ${normHost} resolves to loopback IP ${ip} without E2E_ALLOW_LOOPBACK=1`,
      );
    }
  }
}

function resolveEffectiveIps(host, label, lookupAliases) {
  const normalized = normalizeHost(host);
  if (normalized.length === 0) {
    throw new Error(`${label} hostname cannot be empty`);
  }
  if (net.isIP(normalized) !== 0) {
    return [normalizeIp(normalized)];
  }
  if (typeof lookupAliases !== "function") {
    throw new Error(`DNS resolver is required for non-IP ${label} host ${normalized}`);
  }
  let aliases;
  try {
    aliases = lookupAliases(normalized);
  } catch (err) {
    throw new Error(
      `DNS lookup failed closed for ${label} host ${normalized}: ${err instanceof Error ? err.message : String(err)}`,
    );
  }
  if (!Array.isArray(aliases) || aliases.length === 0) {
    if (LOOPBACK_HOSTS.has(normalized)) {
      return ["127.0.0.1", "::1"];
    }
    throw new Error(`DNS lookup returned no addresses for ${label} host ${normalized}`);
  }
  return [...new Set(aliases.map((alias) => normalizeIp(String(alias))))].filter(
    (ip) => ip.length > 0,
  );
}

function ipsOverlap(leftIps, rightIps) {
  const rightSet = new Set(rightIps);
  return leftIps.some((ip) => rightSet.has(ip));
}

function isIpv4TailscaleCgnat(ip) {
  const parts = ip.split(".");
  if (parts.length !== 4 || parts.some((p) => !/^\d+$/.test(p))) {
    return false;
  }
  const nums = parts.map((p) => Number.parseInt(p, 10));
  if (nums.some((n) => !Number.isInteger(n) || n < 0 || n > 255)) {
    return false;
  }
  return nums[0] === 100 && nums[1] >= 64 && nums[1] <= 127;
}

function isTailscaleCgnatIp(host) {
  return isIpv4TailscaleCgnat(normalizeIp(host));
}

function formatHostForSocket(host) {
  const normalized = normalizeHost(host);
  return net.isIPv6(normalized) ? `[${normalized}]` : normalized;
}

function parseList(raw) {
  if (typeof raw !== "string" || raw.trim().length === 0) {
    return [];
  }
  return raw
    .split(",")
    .map((item) => item.trim())
    .filter((item) => item.length > 0);
}

function parseUrlStrict(raw, label) {
  if (typeof raw !== "string" || raw.trim().length === 0) {
    throw new Error(`${label} is required and cannot be empty`);
  }
  let parsed;
  try {
    parsed = new URL(raw.trim());
  } catch {
    throw new Error(`${label} must be a valid URL`);
  }
  return parsed;
}

function defaultPortForProtocol(protocol) {
  if (protocol === "https:") return "443";
  if (protocol === "http:") return "80";
  if (protocol === "postgres:" || protocol === "postgresql:") return "5432";
  return "";
}

function parseApprovedHostAllowlist(raw, label) {
  const entries = parseList(raw);
  if (entries.length === 0) {
    throw new Error(`${label} is required and must list at least one approved isolated host`);
  }
  return entries.map((entry) => {
    if (entry.includes("://")) {
      const parsed = parseUrlStrict(entry, `${label} entry`);
      return {
        host: normalizeHost(parsed.hostname),
        port: parsed.port || defaultPortForProtocol(parsed.protocol),
      };
    }
    const ipv6WithPort = /^\[([^\]]+)\]:(\d+)$/.exec(entry);
    if (ipv6WithPort) {
      return {
        host: normalizeHost(ipv6WithPort[1]),
        port: ipv6WithPort[2],
      };
    }
    if (net.isIPv6(normalizeHost(entry))) {
      return { host: normalizeHost(entry), port: null };
    }
    const lastColon = entry.lastIndexOf(":");
    if (lastColon > 0 && /^\d+$/.test(entry.slice(lastColon + 1))) {
      return {
        host: normalizeHost(entry.slice(0, lastColon)),
        port: entry.slice(lastColon + 1),
      };
    }
    return { host: normalizeHost(entry), port: null };
  });
}

function isHostInAllowlist(host, port, allowlist) {
  const normalized = normalizeHost(host);
  return allowlist.some((entry) => {
    if (entry.host !== normalized) {
      return false;
    }
    return entry.port === null || entry.port === port;
  });
}

function buildLiveHostSet(env) {
  const set = new Set();
  for (const entry of parseList(env.E2E_LIVE_UAT_HOSTS)) {
    set.add(normalizeHost(entry));
  }
  for (const entry of parseList(env.E2E_LIVE_UAT_ALIASES)) {
    set.add(normalizeHost(entry));
  }
  if (typeof env.E2E_LIVE_UAT_URL === "string" && env.E2E_LIVE_UAT_URL.trim().length > 0) {
    const parsed = parseUrlStrict(env.E2E_LIVE_UAT_URL, "E2E_LIVE_UAT_URL");
    set.add(normalizeHost(parsed.hostname));
  }
  return set;
}

function checkResolvedAddresses(normalizedHost, label, liveHosts, lookupAliases) {
  if (net.isIP(normalizedHost) !== 0) {
    return;
  }
  if (typeof lookupAliases !== "function") {
    throw new Error(`DNS resolver is required for non-IP ${label} host ${normalizedHost}`);
  }
  let aliases;
  try {
    aliases = lookupAliases(normalizedHost);
  } catch (err) {
    throw new Error(
      `DNS lookup failed closed for ${label} host ${normalizedHost}: ${err instanceof Error ? err.message : String(err)}`,
    );
  }
  if (!Array.isArray(aliases) || aliases.length === 0) {
    if (LOOPBACK_HOSTS.has(normalizedHost)) {
      return;
    }
    throw new Error(`DNS lookup returned no addresses for ${label} host ${normalizedHost}`);
  }
  for (const alias of aliases) {
    const normAlias = normalizeHost(String(alias));
    if (normAlias.length === 0) {
      throw new Error(`DNS lookup returned empty alias for ${label} host ${normalizedHost}`);
    }
    if (liveHosts.has(normAlias)) {
      throw new Error(
        `Forbidden ${label}: host ${normalizedHost} resolves to forbidden live UAT alias ${normAlias}`,
      );
    }
    for (const marker of BUILTIN_LIVE_HOST_PATTERNS) {
      if (normAlias.includes(marker)) {
        throw new Error(
          `Forbidden ${label}: host ${normalizedHost} resolves to built-in live UAT marker (${marker})`,
        );
      }
    }
    if (isTailscaleCgnatIp(normAlias)) {
      throw new Error(
        `Forbidden ${label}: host ${normalizedHost} resolves to Tailscale CGNAT alias ${normAlias}`,
      );
    }
  }
}

function assertHostNotForbidden(host, label, liveHosts, lookupAliases) {
  const normalized = normalizeHost(host);
  if (normalized.length === 0) {
    throw new Error(`${label} hostname cannot be empty`);
  }
  if (WILDCARD_IPS.has(normalized)) {
    throw new Error(`Forbidden ${label}: wildcard address ${normalized} is not allowed`);
  }
  if (liveHosts.has(normalized)) {
    throw new Error(`Forbidden ${label}: host ${normalized} matches forbidden live UAT host list`);
  }
  for (const marker of BUILTIN_LIVE_HOST_PATTERNS) {
    if (normalized.includes(marker)) {
      throw new Error(
        `Forbidden ${label}: host ${normalized} matches built-in live UAT marker (${marker})`,
      );
    }
  }
  if (isTailscaleCgnatIp(normalized)) {
    throw new Error(
      `Forbidden ${label}: host ${normalized} is a Tailscale CGNAT address (alias/live protection)`,
    );
  }
  checkResolvedAddresses(normalized, label, liveHosts, lookupAliases);
}

function normalizedDbIdentity(parsed) {
  const host = normalizeHost(parsed.hostname);
  const port = parsed.port || "5432";
  const dbName = parsed.pathname.replace(/^\/+/, "").toLowerCase();
  return `${host}:${port}/${dbName}`;
}

function normalizedHttpOrigin(parsed) {
  return `${parsed.protocol}//${formatHostForSocket(parsed.hostname)}:${parsed.port || defaultPortForProtocol(parsed.protocol)}`;
}

function parseBindAddr(raw, baseUrlParsed) {
  if (typeof raw === "string" && raw.trim().length > 0) {
    const trimmed = raw.trim();
    const ipv6Match = /^\[([^\]]+)\]:(\d+)$/.exec(trimmed);
    let ip;
    let portStr;
    if (ipv6Match) {
      ip = normalizeHost(ipv6Match[1]);
      portStr = ipv6Match[2];
    } else {
      const colonIdx = trimmed.lastIndexOf(":");
      if (colonIdx <= 0) {
        throw new Error("E2E_BIND_ADDR must be an IP:port literal (not a hostname)");
      }
      ip = normalizeHost(trimmed.slice(0, colonIdx));
      portStr = trimmed.slice(colonIdx + 1);
    }
    if (net.isIP(ip) === 0) {
      throw new Error(`E2E_BIND_ADDR host (${ip}) must be a literal IPv4/IPv6 address`);
    }
    const port = Number.parseInt(portStr, 10);
    if (!Number.isInteger(port) || port < 1 || port > 65535) {
      throw new Error(`E2E_BIND_ADDR port (${portStr}) must be between 1 and 65535`);
    }
    const basePort = Number.parseInt(
      baseUrlParsed.port || defaultPortForProtocol(baseUrlParsed.protocol),
      10,
    );
    if (port !== basePort) {
      throw new Error(`E2E_BIND_ADDR port (${port}) must match E2E_BASE_URL port (${basePort})`);
    }
    return { ip, port, formatted: `${formatHostForSocket(ip)}:${port}` };
  }

  const baseIp = normalizeHost(baseUrlParsed.hostname);
  if (net.isIP(baseIp) === 0) {
    throw new Error(
      `TRIAGE_BIND_ADDR requires a literal IP:port; E2E_BASE_URL uses hostname (${baseIp}) without E2E_BIND_ADDR`,
    );
  }
  const portStr = baseUrlParsed.port || defaultPortForProtocol(baseUrlParsed.protocol);
  const port = Number.parseInt(portStr, 10);
  if (!Number.isInteger(port) || port < 1 || port > 65535) {
    throw new Error(`Invalid bind port (${portStr})`);
  }
  return { ip: baseIp, port, formatted: `${formatHostForSocket(baseIp)}:${port}` };
}

/**
 * Builds the `triage-api` candidate child environment from the strict minimal OS
 * allowlist plus explicit candidate `TRIAGE_*` settings only.
 */
export function buildCandidateEnv(env = process.env, settings = {}) {
  const clean = buildMinimalOsEnv(env);
  for (const key of EXPLICIT_CANDIDATE_ENV_KEYS) {
    const val = settings[key];
    if (typeof val === "string" && val.length > 0) {
      clean[key] = val;
    }
  }
  return clean;
}

function assertCleanChildEnv(childEnv, expectedDbUrl, expectedQdrantUrl) {
  if (childEnv.TRIAGE_DATABASE_URL !== expectedDbUrl) {
    throw new Error("Effective childEnv TRIAGE_DATABASE_URL does not match validated isolated DB");
  }
  if (childEnv.TRIAGE_QDRANT_URL !== expectedQdrantUrl) {
    throw new Error("Effective childEnv TRIAGE_QDRANT_URL does not match validated isolated Qdrant");
  }
  for (const key of Object.keys(childEnv)) {
    const upper = key.toUpperCase();
    if (FORBIDDEN_CHILD_ENV_KEYS.has(upper) || upper.startsWith("LANGFUSE_") || upper.startsWith("OTEL_")) {
      throw new Error(`Inherited binding leaked into childEnv: ${key}`);
    }
    if (!isMinimalOsEnvKey(key) && !EXPLICIT_CANDIDATE_ENV_KEYS.has(key)) {
      throw new Error(`Unallowlisted binding leaked into childEnv: ${key}`);
    }
  }
}

/**
 * Pure pre-startup validation (fail-closed before port probe, migrate, spawn or HTTP request).
 */
export function validateIsolatedConfig(env = process.env, deps = {}) {
  const existsSync = deps.existsSync ?? fsExistsSync;
  const lookupAliases = deps.lookupAliases ?? null;

  const liveHosts = buildLiveHostSet(env);
  const allowLoopback = env.E2E_ALLOW_LOOPBACK === "1";

  // 1. Browser origin validation.
  const baseUrlParsed = parseUrlStrict(env.E2E_BASE_URL, "E2E_BASE_URL");
  if (baseUrlParsed.protocol !== "http:" && baseUrlParsed.protocol !== "https:") {
    throw new Error("E2E_BASE_URL must use http:// or https://");
  }
  const baseOrigin = baseUrlParsed.origin;
  const baseHost = normalizeHost(baseUrlParsed.hostname);
  assertHostNotForbidden(baseHost, "E2E_BASE_URL", liveHosts, lookupAliases);

  const approvedOrigins = new Set(
    parseList(env.E2E_APPROVED_ORIGINS).map((item) => {
      try {
        return new URL(item).origin;
      } catch {
        throw new Error(`Invalid E2E_APPROVED_ORIGINS entry: ${item}`);
      }
    }),
  );
  const baseResolvedIps = resolveEffectiveIps(baseHost, "E2E_BASE_URL", lookupAliases);
  assertLoopbackAllowed(baseHost, baseResolvedIps, "E2E_BASE_URL", allowLoopback);
  if (!approvedOrigins.has(baseOrigin)) {
    throw new Error(`E2E_BASE_URL origin (${baseOrigin}) is not in E2E_APPROVED_ORIGINS`);
  }

  // Dedicated literal IP:port bind address (required by Rust SocketAddr parsing).
  const bind = parseBindAddr(env.E2E_BIND_ADDR, baseUrlParsed);
  assertHostNotForbidden(bind.ip, "TRIAGE_BIND_ADDR", liveHosts, lookupAliases);
  const bindIpNormalized = normalizeIp(bind.ip);
  assertLoopbackAllowed(bind.ip, [bindIpNormalized], "TRIAGE_BIND_ADDR", allowLoopback);
  if (baseResolvedIps.length === 0 || !baseResolvedIps.every((ip) => ip === bindIpNormalized)) {
    throw new Error(
      `E2E_BASE_URL resolved address(es) (${baseResolvedIps.join(", ")}) must match TRIAGE_BIND_ADDR IP (${bindIpNormalized})`,
    );
  }

  // 2. Explicit disposable run-owned store requirement (F76-01).
  if (env.E2E_DISPOSABLE_STORES !== "1") {
    throw new Error(
      "E2E_DISPOSABLE_STORES=1 is required: full E2E suite writes immutable audit_log and workflow/kanban actor FK rows and must run only against disposable run-owned stores",
    );
  }

  // Isolated PostgreSQL -> explicit child TRIAGE_DATABASE_URL (independent validation).
  const dbRaw = env.E2E_ISOLATED_DB_URL;
  const dbParsed = parseUrlStrict(dbRaw, "E2E_ISOLATED_DB_URL (mapped to TRIAGE_DATABASE_URL)");
  if (dbParsed.protocol !== "postgres:" && dbParsed.protocol !== "postgresql:") {
    throw new Error("E2E_ISOLATED_DB_URL must use postgres:// or postgresql://");
  }
  const dbName = decodeURIComponent(dbParsed.pathname.replace(/^\/+/, ""));
  const dbNameLower = dbName.toLowerCase();
  if (
    dbNameLower.length === 0 ||
    dbNameLower === "triage_uat" ||
    dbNameLower.includes("prod") ||
    dbNameLower.includes("live") ||
    !DISPOSABLE_DB_NAME_MARKER.test(dbNameLower)
  ) {
    throw new Error(
      `Refusing non-isolated database name (${dbName || "empty"}); disposable runs require an e2e/disposable marker`,
    );
  }
  const dbHost = normalizeHost(dbParsed.hostname);
  const dbPort = dbParsed.port || "5432";
  assertHostNotForbidden(dbHost, "E2E_ISOLATED_DB_URL", liveHosts, lookupAliases);
  const approvedDbHosts = parseApprovedHostAllowlist(
    env.E2E_APPROVED_DB_HOSTS,
    "E2E_APPROVED_DB_HOSTS",
  );
  const candidateDbIps = resolveEffectiveIps(dbHost, "E2E_ISOLATED_DB_URL", lookupAliases);
  assertLoopbackAllowed(dbHost, candidateDbIps, "E2E_ISOLATED_DB_URL", allowLoopback);
  if (!isHostInAllowlist(dbHost, dbPort, approvedDbHosts)) {
    throw new Error(
      `E2E_ISOLATED_DB_URL host (${dbHost}:${dbPort}) is not in E2E_APPROVED_DB_HOSTS`,
    );
  }
  const dbIdentity = normalizedDbIdentity(dbParsed);
  for (const inheritedKey of ["TRIAGE_DATABASE_URL", "DATABASE_URL"]) {
    const inherited = env[inheritedKey];
    if (typeof inherited === "string" && inherited.trim().length > 0) {
      let inheritedMatches = inherited.trim() === dbRaw.trim();
      if (!inheritedMatches) {
        let inheritedParsed = null;
        try {
          inheritedParsed = new URL(inherited.trim());
        } catch {
          inheritedParsed = null;
        }
        if (inheritedParsed !== null) {
          inheritedMatches = normalizedDbIdentity(inheritedParsed) === dbIdentity;
          if (!inheritedMatches) {
            const inheritedPort = inheritedParsed.port || "5432";
            const inheritedDbName = inheritedParsed.pathname.replace(/^\/+/, "").toLowerCase();
            if (inheritedPort === dbPort && inheritedDbName === dbNameLower) {
              const inheritedIps = resolveEffectiveIps(
                inheritedParsed.hostname,
                inheritedKey,
                lookupAliases,
              );
              inheritedMatches = ipsOverlap(candidateDbIps, inheritedIps);
            }
          }
        }
      }
      if (inheritedMatches) {
        throw new Error(
          `E2E_ISOLATED_DB_URL matches inherited ${inheritedKey}; refusing possible live binding`,
        );
      }
    }
  }

  // 3. Isolated Qdrant -> explicit child TRIAGE_QDRANT_URL (independent validation, D01).
  const qdrantRaw = env.E2E_ISOLATED_QDRANT_URL;
  const qdrantParsed = parseUrlStrict(
    qdrantRaw,
    "E2E_ISOLATED_QDRANT_URL (mapped to TRIAGE_QDRANT_URL)",
  );
  if (qdrantParsed.protocol !== "http:" && qdrantParsed.protocol !== "https:") {
    throw new Error("E2E_ISOLATED_QDRANT_URL must use http:// or https://");
  }
  const qdrantHost = normalizeHost(qdrantParsed.hostname);
  const qdrantPort = qdrantParsed.port || defaultPortForProtocol(qdrantParsed.protocol);
  assertHostNotForbidden(qdrantHost, "E2E_ISOLATED_QDRANT_URL", liveHosts, lookupAliases);
  const approvedQdrantHosts = parseApprovedHostAllowlist(
    env.E2E_APPROVED_QDRANT_HOSTS,
    "E2E_APPROVED_QDRANT_HOSTS",
  );
  const candidateQdrantIps = resolveEffectiveIps(
    qdrantHost,
    "E2E_ISOLATED_QDRANT_URL",
    lookupAliases,
  );
  assertLoopbackAllowed(qdrantHost, candidateQdrantIps, "E2E_ISOLATED_QDRANT_URL", allowLoopback);
  if (!isHostInAllowlist(qdrantHost, qdrantPort, approvedQdrantHosts)) {
    throw new Error(
      `E2E_ISOLATED_QDRANT_URL host (${qdrantHost}:${qdrantPort}) is not in E2E_APPROVED_QDRANT_HOSTS`,
    );
  }
  const qdrantIdentity = normalizedHttpOrigin(qdrantParsed);
  if (typeof env.TRIAGE_QDRANT_URL === "string" && env.TRIAGE_QDRANT_URL.trim().length > 0) {
    let inheritedMatches = env.TRIAGE_QDRANT_URL.trim() === qdrantRaw.trim();
    if (!inheritedMatches) {
      let inheritedParsed = null;
      try {
        inheritedParsed = new URL(env.TRIAGE_QDRANT_URL.trim());
      } catch {
        inheritedParsed = null;
      }
      if (inheritedParsed !== null) {
        inheritedMatches = normalizedHttpOrigin(inheritedParsed) === qdrantIdentity;
        if (!inheritedMatches) {
          const inheritedPort =
            inheritedParsed.port || defaultPortForProtocol(inheritedParsed.protocol);
          if (inheritedParsed.protocol === qdrantParsed.protocol && inheritedPort === qdrantPort) {
            const inheritedIps = resolveEffectiveIps(
              inheritedParsed.hostname,
              "TRIAGE_QDRANT_URL",
              lookupAliases,
            );
            inheritedMatches = ipsOverlap(candidateQdrantIps, inheritedIps);
          }
        }
      }
    }
    if (inheritedMatches) {
      throw new Error(
        "E2E_ISOLATED_QDRANT_URL matches inherited TRIAGE_QDRANT_URL; refusing possible live binding",
      );
    }
  }

  // Optional explicit Qdrant REST URL for collection state verification (must share the same IP/host instance as gRPC
  // AND match either the same port or the standard 6334 gRPC <-> 6333 REST pair).
  let qdrantHttpUrl = qdrantParsed.origin;
  if (
    typeof env.E2E_ISOLATED_QDRANT_HTTP_URL === "string" &&
    env.E2E_ISOLATED_QDRANT_HTTP_URL.trim().length > 0
  ) {
    const qHttpParsed = parseUrlStrict(
      env.E2E_ISOLATED_QDRANT_HTTP_URL,
      "E2E_ISOLATED_QDRANT_HTTP_URL",
    );
    if (qHttpParsed.protocol !== "http:" && qHttpParsed.protocol !== "https:") {
      throw new Error("E2E_ISOLATED_QDRANT_HTTP_URL must use http:// or https://");
    }
    const qHttpHost = normalizeHost(qHttpParsed.hostname);
    const qHttpPort = qHttpParsed.port || defaultPortForProtocol(qHttpParsed.protocol);
    assertHostNotForbidden(qHttpHost, "E2E_ISOLATED_QDRANT_HTTP_URL", liveHosts, lookupAliases);
    const candidateQdrantHttpIps = resolveEffectiveIps(
      qHttpHost,
      "E2E_ISOLATED_QDRANT_HTTP_URL",
      lookupAliases,
    );
    assertLoopbackAllowed(
      qHttpHost,
      candidateQdrantHttpIps,
      "E2E_ISOLATED_QDRANT_HTTP_URL",
      allowLoopback,
    );
    if (!isHostInAllowlist(qHttpHost, qHttpPort, approvedQdrantHosts)) {
      throw new Error(
        `E2E_ISOLATED_QDRANT_HTTP_URL host (${qHttpHost}:${qHttpPort}) is not in E2E_APPROVED_QDRANT_HOSTS`,
      );
    }
    const sameIpSet =
      candidateQdrantIps.length > 0 &&
      candidateQdrantIps.length === candidateQdrantHttpIps.length &&
      candidateQdrantIps.every((ip) => candidateQdrantHttpIps.includes(ip));
    if (!sameIpSet) {
      throw new Error(
        `E2E_ISOLATED_QDRANT_HTTP_URL (${qHttpHost} -> ${candidateQdrantHttpIps.join(", ")}) must resolve to the same IP/host instance as E2E_ISOLATED_QDRANT_URL (${qdrantHost} -> ${candidateQdrantIps.join(", ")})`,
      );
    }
    const sameProtocol = qHttpParsed.protocol === qdrantParsed.protocol;
    const isSamePort = sameProtocol && qHttpPort === qdrantPort;
    const isStandardPair =
      sameProtocol &&
      qdrantPort === STD_QDRANT_GRPC_PORT &&
      qHttpPort === STD_QDRANT_REST_PORT;
    if (!isSamePort && !isStandardPair) {
      throw new Error(
        `E2E_ISOLATED_QDRANT_HTTP_URL (${qHttpParsed.protocol}//${qHttpHost}:${qHttpPort}) and E2E_ISOLATED_QDRANT_URL (${qdrantParsed.protocol}//${qdrantHost}:${qdrantPort}) are not a verified same-instance pair; use identical port or standard ${STD_QDRANT_GRPC_PORT} gRPC / ${STD_QDRANT_REST_PORT} REST pair`,
      );
    }
    qdrantHttpUrl = qHttpParsed.origin;
  }

  // 4. Required JWT secret (config.rs requires >= 32 bytes and trimmed).
  const jwtSecret = typeof env.E2E_JWT_SECRET === "string" ? env.E2E_JWT_SECRET : "";
  if (
    jwtSecret.length === 0 ||
    jwtSecret.trim() !== jwtSecret ||
    Buffer.byteLength(jwtSecret, "utf8") < MIN_JWT_SECRET_BYTES
  ) {
    throw new Error(
      `E2E_JWT_SECRET (mapped to TRIAGE_JWT_SECRET) is required, trimmed, and must be at least ${MIN_JWT_SECRET_BYTES} bytes`,
    );
  }

  // 5. Required assets root (config.rs:651 requires TRIAGE_ASSETS_ROOT absolute path) or temp dir.
  const rawAssetsRoot = (env.E2E_ASSETS_ROOT ?? env.E2E_ASSETS_DIR ?? "").trim();
  let assetsRoot = null;
  let needsTempAssetsRoot = false;
  if (rawAssetsRoot.length > 0) {
    if (!isAbsolute(rawAssetsRoot)) {
      throw new Error("E2E_ASSETS_ROOT (mapped to TRIAGE_ASSETS_ROOT) must be an absolute path");
    }
    if (!existsSync(rawAssetsRoot)) {
      throw new Error(`Missing assets root directory: ${rawAssetsRoot}`);
    }
    assetsRoot = rawAssetsRoot;
  } else {
    needsTempAssetsRoot = true;
  }

  // 6. Matching BGE model/tokenizer paths required to avoid no-op retrieval stack.
  const bgeModelPath = (env.E2E_BGE_MODEL_PATH ?? "").trim();
  const bgeTokenizerDir = (env.E2E_BGE_TOKENIZER_DIR ?? "").trim();
  if (bgeModelPath.length === 0 || bgeTokenizerDir.length === 0) {
    throw new Error(
      "E2E_BGE_MODEL_PATH and E2E_BGE_TOKENIZER_DIR are required to prevent no-op retrieval stack",
    );
  }
  if (!existsSync(bgeModelPath)) {
    throw new Error(`Missing BGE model path: ${bgeModelPath}`);
  }
  if (!existsSync(bgeTokenizerDir)) {
    throw new Error(`Missing BGE tokenizer directory: ${bgeTokenizerDir}`);
  }

  const candidateBin = (env.E2E_CANDIDATE_BIN ?? "").trim();
  const distDir = (env.E2E_DIST_DIR ?? "").trim();
  if (candidateBin.length === 0 || !existsSync(candidateBin)) {
    throw new Error("E2E_CANDIDATE_BIN is required and must exist on disk");
  }
  if (distDir.length === 0 || !existsSync(distDir)) {
    throw new Error("E2E_DIST_DIR is required and must exist on disk");
  }

  const childEnv = buildCandidateEnv(env, {
    TRIAGE_BIND_ADDR: bind.formatted,
    TRIAGE_DATABASE_URL: dbRaw.trim(),
    TRIAGE_QDRANT_URL: qdrantRaw.trim(),
    TRIAGE_BGE_MODEL_PATH: resolve(bgeModelPath),
    TRIAGE_BGE_TOKENIZER_DIR: resolve(bgeTokenizerDir),
    TRIAGE_PORTAL_STATIC_DIR: resolve(distDir),
    TRIAGE_JWT_SECRET: jwtSecret,
    ...(assetsRoot !== null ? { TRIAGE_ASSETS_ROOT: assetsRoot } : {}),
  });

  assertCleanChildEnv(childEnv, dbRaw.trim(), qdrantRaw.trim());

  return {
    baseUrl: baseOrigin,
    bindIp: bind.ip,
    bindPort: bind.port,
    bindAddr: bind.formatted,
    dbUrl: dbRaw.trim(),
    dbName,
    disposableStores: true,
    allowMissingQdrantCollection: env.E2E_PROVISION_DISPOSABLE_QDRANT === "1",
    qdrantUrl: qdrantRaw.trim(),
    qdrantHttpUrl,
    qdrantCollection: DEFAULT_QDRANT_COLLECTION,
    assetsRoot,
    needsTempAssetsRoot,
    candidateBin: resolve(candidateBin),
    distDir: resolve(distDir),
    childEnv,
  };
}

async function resolveHostAddressesStrict(host, label, lookupFn = dns.lookup) {
  const normalized = normalizeHost(host);
  if (normalized.length === 0 || net.isIP(normalized) !== 0) {
    return [normalizeIp(normalized)];
  }
  let records;
  try {
    records = await lookupFn(normalized, { all: true });
  } catch (err) {
    throw new Error(
      `DNS lookup failed closed for ${label} host ${normalized}: ${err instanceof Error ? err.message : String(err)}`,
    );
  }
  if (!Array.isArray(records) || records.length === 0) {
    throw new Error(`DNS lookup returned no addresses for ${label} host ${normalized}`);
  }
  return records.map((record) => normalizeIp(record.address));
}

async function assertPortAvailable(ip, port) {
  await new Promise((resolvePromise, rejectPromise) => {
    const server = net.createServer();
    server.unref();
    server.once("error", (err) => {
      rejectPromise(
        new Error(
          `Target bind address ${formatHostForSocket(ip)}:${port} is already occupied or unavailable: ${err.message}`,
        ),
      );
    });
    server.listen({ host: ip, port, exclusive: true }, () => {
      server.close((closeErr) => {
        if (closeErr) {
          rejectPromise(closeErr);
          return;
        }
        resolvePromise();
      });
    });
  });
}

function createChildLifecycle(child) {
  let spawnError = null;
  let exited = child.exitCode !== null || child.signalCode !== null;
  let exitInfo = exited ? { code: child.exitCode, signal: child.signalCode } : null;

  const exitPromise = new Promise((resolvePromise) => {
    if (exited) {
      resolvePromise(exitInfo);
      return;
    }
    const done = (code, signal) => {
      if (!exited) {
        exited = true;
        exitInfo = { code, signal };
        resolvePromise(exitInfo);
      }
    };
    child.once("exit", done);
    child.once("error", (err) => {
      spawnError = err;
      done(null, null);
    });
  });

  return {
    getSpawnError: () => spawnError,
    hasExited: () => exited || child.exitCode !== null || child.signalCode !== null,
    getExitInfo: () => exitInfo ?? { code: child.exitCode, signal: child.signalCode },
    exitPromise,
  };
}

function assertChildStillAlive(lifecycle, context) {
  const spawnErr = lifecycle.getSpawnError();
  if (spawnErr !== null) {
    throw new Error(`Candidate server failed to spawn: ${spawnErr.message}`);
  }
  if (lifecycle.hasExited()) {
    const info = lifecycle.getExitInfo();
    throw new Error(
      `Candidate server exited ${context} (code=${String(info.code)}, signal=${String(info.signal)})`,
    );
  }
}

async function waitForReady(
  baseUrl,
  bindIp,
  bindPort,
  child,
  lifecycle,
  fetchFn,
  verifyListenerOwnerFn,
  spawnSyncFn,
  timeoutMs = 30_000,
  pollMs = 250,
) {
  const deadline = Date.now() + timeoutMs;
  const settleMs = Math.max(15, Math.min(pollMs, 100));
  while (Date.now() < deadline) {
    assertChildStillAlive(lifecycle, "before readiness");
    try {
      const outcome = await Promise.race([
        fetchFn(`${baseUrl}/readyz`).then((res) => ({ kind: "response", res })),
        lifecycle.exitPromise.then(() => ({ kind: "exited" })),
      ]);
      if (outcome.kind === "exited") {
        assertChildStillAlive(lifecycle, "before readiness");
      }
      const res = outcome.res;
      if (res.ok) {
        const payload = await res.json().catch(() => null);
        if (payload !== null && payload.status === "ready") {
          // Wait a short stability window so async spawn errors or immediate exits fail closed.
          let timer;
          await Promise.race([
            lifecycle.exitPromise,
            new Promise((resolvePromise) => {
              timer = setTimeout(resolvePromise, settleMs);
            }),
          ]);
          clearTimeout(timer);
          assertChildStillAlive(lifecycle, "immediately after /readyz");
          if (typeof child?.pid !== "number" || !Number.isInteger(child.pid) || child.pid <= 0) {
            throw new Error(
              `Listener ownership verification failed closed: candidate child has invalid PID (${String(child?.pid)})`,
            );
          }
          const ownsListener = await verifyListenerOwnerFn(bindIp, bindPort, child.pid, spawnSyncFn);
          if (!ownsListener) {
            throw new Error(
              `Listener ownership verification failed closed: ${formatHostForSocket(bindIp)}:${bindPort} is not confirmed owned by candidate PID ${child.pid}`,
            );
          }
          assertChildStillAlive(lifecycle, "after listener ownership verification");
          return;
        }
      }
    } catch (err) {
      if (
        lifecycle.getSpawnError() !== null ||
        lifecycle.hasExited() ||
        (err instanceof Error && /Listener ownership verification failed/i.test(err.message))
      ) {
        if (lifecycle.getSpawnError() !== null || lifecycle.hasExited()) {
          assertChildStillAlive(lifecycle, "before readiness");
        }
        throw err;
      }
      // Retry until ready or deadline expires.
    }
    let timer;
    await Promise.race([
      lifecycle.exitPromise,
      new Promise((resolvePromise) => {
        timer = setTimeout(resolvePromise, pollMs);
      }),
    ]);
    clearTimeout(timer);
  }
  throw new Error(
    `Candidate server did not become ready at ${baseUrl}/readyz within ${timeoutMs}ms`,
  );
}

async function shutdownChild(child, lifecycle, timeoutMs = 5_000) {
  if (child === null || lifecycle === null || lifecycle.hasExited()) {
    return;
  }
  try {
    child.kill("SIGTERM");
  } catch {
    // Process may have exited concurrently.
  }
  let timer;
  const timedOut = await Promise.race([
    lifecycle.exitPromise.then(() => false),
    new Promise((resolvePromise) => {
      timer = setTimeout(() => resolvePromise(true), timeoutMs);
    }),
  ]);
  clearTimeout(timer);
  if (timedOut && !lifecycle.hasExited()) {
    try {
      child.kill("SIGKILL");
    } catch {
      // Ignore if already dead.
    }
    await lifecycle.exitPromise;
  }
}

function parseLocalAddressEndpoint(endpoint) {
  const trimmed = String(endpoint ?? "").trim();
  const ipv6Bracket = /^\[([^\]]+)\]:(\d+)$/.exec(trimmed);
  if (ipv6Bracket) {
    return {
      ip: normalizeIp(ipv6Bracket[1]),
      port: Number.parseInt(ipv6Bracket[2], 10),
    };
  }
  const lastColon = trimmed.lastIndexOf(":");
  if (lastColon <= 0) {
    return null;
  }
  const ip = normalizeIp(trimmed.slice(0, lastColon));
  const port = Number.parseInt(trimmed.slice(lastColon + 1), 10);
  if (!Number.isInteger(port)) {
    return null;
  }
  return { ip, port };
}

function addressMatchesTarget(listenIp, targetIp) {
  const normListen = normalizeIp(listenIp);
  const normTarget = normalizeIp(targetIp);
  return normListen === normTarget || normListen === "*" || WILDCARD_IPS.has(normListen);
}

/**
 * Verifies that the process currently listening on bindIp:bindPort matches expectedPid.
 * Fails closed (returns false) when another PID owns the port or ownership cannot be confirmed.
 */
export function defaultVerifyListenerOwner(bindIp, bindPort, expectedPid, spawnSyncFn = spawnSync) {
  if (!Number.isInteger(expectedPid) || expectedPid <= 0) {
    return false;
  }
  const cleanEnv = withoutUrlVars(process.env);
  const targetIp = normalizeIp(bindIp);

  if (process.platform === "win32") {
    const psCmd = `Get-NetTCPConnection -State Listen -LocalPort ${bindPort} -ErrorAction SilentlyContinue | Select-Object LocalAddress,LocalPort,OwningProcess | ConvertTo-Json -Compress`;
    const psRes = spawnSyncFn(
      "powershell",
      ["-NoProfile", "-NonInteractive", "-Command", psCmd],
      { env: cleanEnv, encoding: "utf8", stdio: ["ignore", "pipe", "pipe"] },
    );
    if (psRes.status === 0 && String(psRes.stdout ?? "").trim().length > 0) {
      try {
        const parsed = JSON.parse(String(psRes.stdout).trim());
        const rows = Array.isArray(parsed) ? parsed : [parsed];
        const matchingPids = rows
          .filter(
            (row) =>
              row &&
              Number(row.LocalPort) === bindPort &&
              addressMatchesTarget(row.LocalAddress, targetIp),
          )
          .map((row) => Number(row.OwningProcess))
          .filter((pid) => Number.isInteger(pid) && pid > 0);
        if (matchingPids.length > 0) {
          return matchingPids.every((pid) => pid === expectedPid);
        }
      } catch {
        // Fall through to netstat fallback.
      }
    }

    const nsRes = spawnSyncFn("netstat", ["-ano", "-p", "tcp"], {
      env: cleanEnv,
      encoding: "utf8",
      stdio: ["ignore", "pipe", "pipe"],
    });
    if (nsRes.status !== 0) {
      return false;
    }
    const matchingPids = [];
    for (const line of String(nsRes.stdout ?? "").split(/\r?\n/)) {
      const parts = line.trim().split(/\s+/);
      if (parts.length < 5 || parts[0].toUpperCase() !== "TCP" || parts[3].toUpperCase() !== "LISTENING") {
        continue;
      }
      const parsedAddr = parseLocalAddressEndpoint(parts[1]);
      const pid = Number.parseInt(parts[4], 10);
      if (
        parsedAddr !== null &&
        parsedAddr.port === bindPort &&
        addressMatchesTarget(parsedAddr.ip, targetIp) &&
        Number.isInteger(pid) &&
        pid > 0
      ) {
        matchingPids.push(pid);
      }
    }
    return matchingPids.length > 0 && matchingPids.every((pid) => pid === expectedPid);
  }

  // Linux/Unix: try `ss -tlnpH` first, then fall back to `lsof -nP -iTCP:<port> -sTCP:LISTEN -Fpn`.
  const ssRes = spawnSyncFn("ss", ["-tlnpH", "sport", "=", `:${bindPort}`], {
    env: cleanEnv,
    encoding: "utf8",
    stdio: ["ignore", "pipe", "pipe"],
  });
  if (ssRes.status === 0) {
    const matchingPids = [];
    for (const line of String(ssRes.stdout ?? "").split(/\r?\n/)) {
      const trimmed = line.trim();
      if (trimmed.length === 0) {
        continue;
      }
      const cols = trimmed.split(/\s+/);
      const localCol = cols[3] ?? "";
      const parsedAddr = parseLocalAddressEndpoint(localCol);
      if (
        parsedAddr === null ||
        parsedAddr.port !== bindPort ||
        !addressMatchesTarget(parsedAddr.ip, targetIp)
      ) {
        continue;
      }
      const pidMatches = [...trimmed.matchAll(/pid=(\d+)/g)];
      if (pidMatches.length === 0) {
        return false; // Listener exists on target port but PID could not be confirmed.
      }
      for (const m of pidMatches) {
        matchingPids.push(Number.parseInt(m[1], 10));
      }
    }
    if (matchingPids.length > 0) {
      return matchingPids.every((pid) => pid === expectedPid);
    }
    return false;
  }

  const lsofRes = spawnSyncFn(
    "lsof",
    ["-nP", `-iTCP:${bindPort}`, "-sTCP:LISTEN", "-Fpn"],
    { env: cleanEnv, encoding: "utf8", stdio: ["ignore", "pipe", "pipe"] },
  );
  if (lsofRes.status !== 0) {
    return false;
  }
  const matchingPids = [];
  let currentPid = null;
  for (const line of String(lsofRes.stdout ?? "").split(/\r?\n/)) {
    if (line.startsWith("p")) {
      const parsedPid = Number.parseInt(line.slice(1), 10);
      currentPid = Number.isInteger(parsedPid) && parsedPid > 0 ? parsedPid : null;
    } else if (line.startsWith("n") && currentPid !== null) {
      const parsedAddr = parseLocalAddressEndpoint(line.slice(1));
      if (
        parsedAddr !== null &&
        parsedAddr.port === bindPort &&
        addressMatchesTarget(parsedAddr.ip, targetIp)
      ) {
        matchingPids.push(currentPid);
      }
    }
  }
  return matchingPids.length > 0 && matchingPids.every((pid) => pid === expectedPid);
}

function sqlDollarLiteral(value, forbiddenTags = []) {
  const text = String(value);
  const blocked = new Set(forbiddenTags);
  let tag = "e2e_lit";
  while (text.includes(`$${tag}$`) || blocked.has(tag)) {
    tag = `e2e_${randomBytes(4).toString("hex")}`;
  }
  return `$${tag}$${text}$${tag}$`;
}

function chooseSafeDoTag(...values) {
  let tag = "";
  const hasConflict = (candidate) => {
    const delim = `$${candidate}$`;
    return values.some((v) => String(v).includes(delim));
  };
  while (hasConflict(tag)) {
    tag = `e2e_guard_${randomBytes(4).toString("hex")}`;
  }
  return { tag, delim: `$${tag}$` };
}

function deriveSentinelPointId(runId) {
  if (typeof runId !== "string" || runId.length === 0) {
    return E2E_OWNER_POINT_ID;
  }
  const hex = createHash("sha256").update(`ncx-e2e-qdrant-owner:${runId}`).digest("hex");
  return `${hex.slice(0, 8)}-${hex.slice(8, 12)}-4${hex.slice(13, 16)}-8${hex.slice(17, 20)}-${hex.slice(20, 32)}`;
}

export function redactSecrets(text, secrets = []) {
  let out = String(text ?? "");
  for (const secret of secrets) {
    if (typeof secret !== "string" || secret.length === 0) {
      continue;
    }
    out = out.replaceAll(secret, "[REDACTED]");
    const encoded = encodeURIComponent(secret);
    if (encoded !== secret && encoded.length > 0) {
      out = out.replaceAll(encoded, "[REDACTED]");
    }
  }
  if (out.includes("://")) {
    out = out.replace(/(?<![a-zA-Z0-9+.-])([a-zA-Z][a-zA-Z0-9+.-]*:\/\/[^:\s/@]+:)([^@\s]+)(@)/g, "$1[REDACTED]$3");
  }
  out = out.replace(/(PGPASSWORD=)([^\s;'"]+)/gi, "$1[REDACTED]");
  return out;
}

export function parsePsqlConnection(dbUrl) {
  const parsed = parseUrlStrict(dbUrl, "PostgreSQL connection URL");
  if (parsed.protocol !== "postgres:" && parsed.protocol !== "postgresql:") {
    throw new Error("PostgreSQL connection URL must use postgres:// or postgresql://");
  }
  const host = normalizeHost(parsed.hostname);
  const dbName = decodeURIComponent(parsed.pathname.replace(/^\/+/, ""));
  if (host.length === 0 || dbName.length === 0) {
    throw new Error("PostgreSQL connection URL must include host and database name");
  }
  return {
    host,
    port: parsed.port || "5432",
    user: parsed.username ? decodeURIComponent(parsed.username) : "",
    password: parsed.password ? decodeURIComponent(parsed.password) : "",
    dbName,
    sslmode: parsed.searchParams.get("sslmode") ?? "",
    sslrootcert: parsed.searchParams.get("sslrootcert") ?? "",
    applicationName: parsed.searchParams.get("application_name") ?? "",
  };
}

/**
 * Builds the `psql` child environment from the strict minimal OS allowlist plus
 * explicit PostgreSQL connection variables only (never DB URLs or unrelated secrets).
 */
export function buildPsqlEnv(conn, env = process.env) {
  const psqlEnv = buildMinimalOsEnv(env);
  if (conn?.password && conn.password.length > 0) {
    psqlEnv.PGPASSWORD = conn.password;
  }
  if (conn?.sslmode && conn.sslmode.length > 0) {
    psqlEnv.PGSSLMODE = conn.sslmode;
  }
  if (conn?.sslrootcert && conn.sslrootcert.length > 0) {
    psqlEnv.PGSSLROOTCERT = conn.sslrootcert;
  }
  if (conn?.applicationName && conn.applicationName.length > 0) {
    psqlEnv.PGAPPNAME = conn.applicationName;
  }
  return psqlEnv;
}

function collectKnownSecrets(env, config, fixture) {
  const out = [];
  const push = (value) => {
    if (typeof value === "string" && value.length > 0) {
      out.push(value);
    }
  };
  push(config?.dbUrl);
  if (config?.dbUrl) {
    try {
      push(parsePsqlConnection(config.dbUrl).password);
    } catch {
      // Ignore parse fallback while gathering redaction list.
    }
  }
  push(config?.childEnv?.TRIAGE_JWT_SECRET);
  push(fixture?.userPassword);
  push(fixture?.adminPassword);
  push(env?.E2E_ISOLATED_DB_URL);
  if (env?.E2E_ISOLATED_DB_URL) {
    try {
      push(parsePsqlConnection(env.E2E_ISOLATED_DB_URL).password);
    } catch {
      // Ignore parse fallback while gathering redaction list.
    }
  }
  push(env?.E2E_JWT_SECRET);
  push(env?.QDRANT_API_KEY);
  push(env?.JWT_SECRET);
  push(env?.TRIAGE_QDRANT_API_KEY);
  push(env?.E2E_ADMIN_PASSWORD);
  push(env?.E2E_USER_PASSWORD);
  push(env?.PGPASSWORD);
  push(env?.TRIAGE_DATABASE_URL);
  push(env?.DATABASE_URL);
  return [...new Set(out)];
}

export function attachRedactedPipe(stream, sink, getSecrets) {
  if (!stream || typeof stream.on !== "function" || !sink || typeof sink.write !== "function") {
    const noop = () => {};
    noop.done = Promise.resolve();
    return noop;
  }
  let buffer = "";
  let droppingOversizedLine = false;
  let finalized = false;
  let resolveDone;
  const done = new Promise((resolvePromise) => {
    resolveDone = resolvePromise;
  });
  const markDone = () => {
    if (resolveDone) {
      const fn = resolveDone;
      resolveDone = null;
      fn();
    }
  };
  const detach = (eventName, listener) => {
    if (typeof stream.off === "function") {
      stream.off(eventName, listener);
    } else if (typeof stream.removeListener === "function") {
      stream.removeListener(eventName, listener);
    }
  };
  const emit = (text) => {
    if (text.length > 0) {
      sink.write(redactSecrets(text, getSecrets()));
    }
  };
  const drain = (force, discardPartial = false) => {
    if (force && discardPartial) {
      buffer = "";
      droppingOversizedLine = false;
      return;
    }
    while (buffer.length > 0) {
      const newlineIdx = buffer.indexOf("\n");
      if (droppingOversizedLine) {
        if (newlineIdx === -1) {
          buffer = "";
          return;
        }
        buffer = buffer.slice(newlineIdx + 1);
        droppingOversizedLine = false;
        continue;
      }
      if (newlineIdx !== -1) {
        const line = buffer.slice(0, newlineIdx + 1);
        buffer = buffer.slice(newlineIdx + 1);
        if (line.length > MAX_STDIO_LINE_BUFFER_BYTES) {
          emit("[TRUNCATED_OVERSIZED_LINE]\n");
        } else {
          emit(line);
        }
        continue;
      }
      if (buffer.length >= MAX_STDIO_LINE_BUFFER_BYTES) {
        buffer = "";
        droppingOversizedLine = true;
        emit("[TRUNCATED_OVERSIZED_LINE]\n");
        return;
      }
      if (force) {
        const rest = buffer;
        buffer = "";
        emit(rest);
      }
      return;
    }
    if (force) {
      droppingOversizedLine = false;
    }
  };
  const onData = (chunk) => {
    if (finalized) {
      return;
    }
    buffer += Buffer.isBuffer(chunk) ? chunk.toString("utf8") : String(chunk);
    drain(false);
  };
  const finalize = ({ discardPartial = false } = {}) => {
    if (finalized) {
      return;
    }
    finalized = true;
    drain(true, discardPartial);
    detach("data", onData);
    detach("end", onEnd);
    detach("close", onClose);
    markDone();
  };
  const onEnd = () => {
    finalize({ discardPartial: false });
  };
  const onClose = () => {
    finalize({ discardPartial: true });
  };
  stream.on("data", onData);
  stream.on("end", onEnd);
  stream.on("close", onClose);
  finalize.done = done;
  return finalize;
}

async function waitForRedactedStreams(flushers, timeoutMs) {
  const pending = flushers
    .map((fn) => fn?.done)
    .filter((p) => p && typeof p.then === "function");
  if (pending.length === 0) {
    return;
  }
  let timer;
  await Promise.race([
    Promise.all(pending),
    new Promise((resolvePromise) => {
      timer = setTimeout(resolvePromise, timeoutMs);
    }),
  ]);
  clearTimeout(timer);
}

function safeSpawnSyncFailureDetail(res, secrets = [], tag = "CHILD") {
  if (res?.error) {
    const code =
      typeof res.error.code === "string" && /^[A-Z0-9_]+$/i.test(res.error.code)
        ? res.error.code
        : "CAPTURE_ERROR";
    return `[${tag}_OUTPUT_DISCARDED: ${redactSecrets(code, secrets)}]`;
  }
  return redactSecrets(res?.stderr || res?.stdout, secrets);
}

function runPsqlScalar(dbUrl, sql, spawnSyncFn = spawnSync, extraSecrets = [], env = process.env) {
  const conn = parsePsqlConnection(dbUrl);
  const args = ["-XAt", "-v", "ON_ERROR_STOP=1", "-h", conn.host, "-p", conn.port];
  if (conn.user.length > 0) {
    args.push("-U", conn.user);
  }
  args.push("-d", conn.dbName);

  const psqlEnv = buildPsqlEnv(conn, env);
  const secretsToRedact = [dbUrl, conn.password, ...extraSecrets];
  let result;
  try {
    result = spawnSyncFn("psql", args, {
      env: psqlEnv,
      input: sql,
      encoding: "utf8",
      stdio: ["pipe", "pipe", "pipe"],
    });
  } catch (err) {
    throw new Error(
      `psql invocation failed: ${redactSecrets(err instanceof Error ? err.message : String(err), secretsToRedact)}`,
    );
  }
  if (result?.error || result?.status !== 0) {
    throw new Error(
      `psql failed (${String(result?.status ?? null)}): ${safeSpawnSyncFailureDetail(result, secretsToRedact, "PSQL")}`,
    );
  }
  return String(result.stdout ?? "").trim();
}

function hashPasswordWithCandidate(candidateBin, password, spawnSyncFn = spawnSync, env = process.env) {
  const cleanEnv = buildProbeEnv(env);
  const result = spawnSyncFn(candidateBin, ["--hash-password"], {
    env: cleanEnv,
    input: `${password}\n`,
    encoding: "utf8",
    stdio: ["pipe", "pipe", "pipe"],
  });
  if (result?.error || result?.status !== 0) {
    throw new Error(
      `triage-api --hash-password failed (${String(result?.status ?? null)}): ${safeSpawnSyncFailureDetail(result, [password], "HASH_PASSWORD")}`,
    );
  }
  const hash = String(result.stdout ?? "").trim();
  if (!hash.startsWith("$argon2id$")) {
    throw new Error("triage-api --hash-password did not return an argon2id PHC hash");
  }
  return hash;
}

function runMigrateWithCandidate(candidateBin, childEnv, spawnSyncFn = spawnSync) {
  const secrets = [
    childEnv.TRIAGE_DATABASE_URL,
    childEnv.TRIAGE_JWT_SECRET,
  ];
  try {
    const conn = parsePsqlConnection(childEnv.TRIAGE_DATABASE_URL);
    secrets.push(conn.password);
  } catch {
    // URL already validated; ignore parse fallback for redaction list.
  }
  const result = spawnSyncFn(candidateBin, ["--migrate-only"], {
    env: withoutUrlVars(childEnv),
    encoding: "utf8",
    stdio: ["ignore", "pipe", "pipe"],
  });
  if (result?.error || result?.status !== 0) {
    throw new Error(
      `triage-api --migrate-only failed (${String(result?.status ?? null)}): ${safeSpawnSyncFailureDetail(result, secrets, "MIGRATE_ONLY")}`,
    );
  }
}

function canonicalizeValue(value) {
  if (Array.isArray(value)) {
    return value.map((item) => canonicalizeValue(item));
  }
  if (value !== null && typeof value === "object") {
    const out = {};
    for (const key of Object.keys(value).sort()) {
      out[key] = canonicalizeValue(value[key]);
    }
    return out;
  }
  return value;
}

const EMPTY_COLLECTION_CONTENT_HASH = createHash("sha256").update("[]").digest("hex");

function unitVector(dim) {
  const vec = new Array(dim).fill(0);
  if (dim > 0) {
    vec[0] = 1;
  }
  return vec;
}

function sqlLiteral(value) {
  return `'${String(value).replaceAll("'", "''")}'`;
}

const PG_PUBLIC_OBJECTS_SUBQUERY = [
  "  SELECT 'rel(' || c.relkind::text || ')' AS obj_kind, c.relname::text AS obj_name",
  "  FROM pg_catalog.pg_class c",
  "  JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace",
  "  WHERE n.nspname = 'public' AND c.relkind IN ('r', 'p', 'v', 'm', 'S', 'f')",
  "  UNION ALL",
  "  SELECT 'proc(' || p.prokind::text || ')' AS obj_kind, p.proname::text AS obj_name",
  "  FROM pg_catalog.pg_proc p",
  "  JOIN pg_catalog.pg_namespace n ON n.oid = p.pronamespace",
  "  WHERE n.nspname = 'public'",
  "  UNION ALL",
  "  SELECT 'type(' || t.typtype::text || ')' AS obj_kind, t.typname::text AS obj_name",
  "  FROM pg_catalog.pg_type t",
  "  JOIN pg_catalog.pg_namespace n ON n.oid = t.typnamespace",
  "  WHERE n.nspname = 'public'",
  "    AND (t.typtype IN ('e', 'd', 'r', 'm', 'b', 'p') OR (t.typtype = 'c' AND t.typrelid = 0))",
  "  UNION ALL",
  "  SELECT 'collation'::text AS obj_kind, quote_ident(col.collname)::text AS obj_name",
  "  FROM pg_catalog.pg_collation col",
  "  JOIN pg_catalog.pg_namespace n ON n.oid = col.collnamespace",
  "  WHERE n.nspname = 'public'",
  "  UNION ALL",
  "  SELECT 'operator'::text AS obj_kind, op.oprname::text AS obj_name",
  "  FROM pg_catalog.pg_operator op",
  "  JOIN pg_catalog.pg_namespace n ON n.oid = op.oprnamespace",
  "  WHERE n.nspname = 'public'",
  "  UNION ALL",
  "  SELECT 'opclass'::text AS obj_kind, quote_ident(opc.opcname)::text AS obj_name",
  "  FROM pg_catalog.pg_opclass opc",
  "  JOIN pg_catalog.pg_namespace n ON n.oid = opc.opcnamespace",
  "  WHERE n.nspname = 'public'",
  "  UNION ALL",
  "  SELECT 'opfamily'::text AS obj_kind, quote_ident(opf.opfname)::text AS obj_name",
  "  FROM pg_catalog.pg_opfamily opf",
  "  JOIN pg_catalog.pg_namespace n ON n.oid = opf.opfnamespace",
  "  WHERE n.nspname = 'public'",
  "  UNION ALL",
  "  SELECT 'conversion'::text AS obj_kind, quote_ident(cv.conname)::text AS obj_name",
  "  FROM pg_catalog.pg_conversion cv",
  "  JOIN pg_catalog.pg_namespace n ON n.oid = cv.connamespace",
  "  WHERE n.nspname = 'public'",
  "  UNION ALL",
  "  SELECT 'ts_config'::text AS obj_kind, quote_ident(tc.cfgname)::text AS obj_name",
  "  FROM pg_catalog.pg_ts_config tc",
  "  JOIN pg_catalog.pg_namespace n ON n.oid = tc.cfgnamespace",
  "  WHERE n.nspname = 'public'",
  "  UNION ALL",
  "  SELECT 'ts_dict'::text AS obj_kind, quote_ident(td.dictname)::text AS obj_name",
  "  FROM pg_catalog.pg_ts_dict td",
  "  JOIN pg_catalog.pg_namespace n ON n.oid = td.dictnamespace",
  "  WHERE n.nspname = 'public'",
  "  UNION ALL",
  "  SELECT 'ts_parser'::text AS obj_kind, quote_ident(tp.prsname)::text AS obj_name",
  "  FROM pg_catalog.pg_ts_parser tp",
  "  JOIN pg_catalog.pg_namespace n ON n.oid = tp.prsnamespace",
  "  WHERE n.nspname = 'public'",
  "  UNION ALL",
  "  SELECT 'ts_template'::text AS obj_kind, quote_ident(tt.tmplname)::text AS obj_name",
  "  FROM pg_catalog.pg_ts_template tt",
  "  JOIN pg_catalog.pg_namespace n ON n.oid = tt.tmplnamespace",
  "  WHERE n.nspname = 'public'",
  "  UNION ALL",
  "  SELECT 'extension'::text AS obj_kind, quote_ident(ext.extname)::text AS obj_name",
  "  FROM pg_catalog.pg_extension ext",
  "  JOIN pg_catalog.pg_namespace n ON n.oid = ext.extnamespace",
  "  WHERE n.nspname = 'public'",
  "  UNION ALL",
  "  SELECT 'statistic_ext'::text AS obj_kind, quote_ident(stx.stxname)::text AS obj_name",
  "  FROM pg_catalog.pg_statistic_ext stx",
  "  JOIN pg_catalog.pg_namespace n ON n.oid = stx.stxnamespace",
  "  WHERE n.nspname = 'public'",
  "  UNION ALL",
  "  SELECT 'default_acl'::text AS obj_kind, quote_ident(dacl.defaclobjtype::text || ':' || dacl.defaclrole::regrole::text)::text AS obj_name",
  "  FROM pg_catalog.pg_default_acl dacl",
  "  JOIN pg_catalog.pg_namespace n ON n.oid = dacl.defaclnamespace",
  "  WHERE n.nspname = 'public'",
  "  UNION ALL",
  "  SELECT 'publication_namespace'::text AS obj_kind, quote_ident(pub.pubname)::text AS obj_name",
  "  FROM pg_catalog.pg_publication_namespace pn",
  "  JOIN pg_catalog.pg_publication pub ON pub.oid = pn.pnpubid",
  "  JOIN pg_catalog.pg_namespace n ON n.oid = pn.pnnspid",
  "  WHERE n.nspname = 'public'",
].join("\n");

const PG_PUBLIC_OBJECTS_SQL = [
  "SELECT obj_kind || ':' || obj_name FROM (",
  PG_PUBLIC_OBJECTS_SUBQUERY,
  ") objs",
  "ORDER BY obj_kind, obj_name;",
].join("\n");

function buildPgAtomicClaimSql(dbName, runId) {
  const { tag, delim } = chooseSafeDoTag(dbName, runId);
  const blocked = tag ? [tag] : [];
  const expectedDb = sqlDollarLiteral(dbName, blocked);
  const expectedRunId = sqlDollarLiteral(runId, blocked);
  const indentedSubquery = PG_PUBLIC_OBJECTS_SUBQUERY.split("\n")
    .map((line) => `  ${line}`)
    .join("\n");
  return [
    `DO ${delim}`,
    "DECLARE",
    "  v_db text := current_database();",
    "  v_objs text;",
    "  v_count bigint;",
    "  v_owner text;",
    "BEGIN",
    "  PERFORM pg_advisory_xact_lock(hashtext('ncx_e2e_public_claim'));",
    `  IF v_db IS DISTINCT FROM ${expectedDb} THEN`,
    `    RAISE EXCEPTION 'Disposable PG ownership claim failed: expected database %, got %', ${expectedDb}, v_db;`,
    "  END IF;",
    "  SELECT string_agg(obj_kind || ':' || obj_name, ', ' ORDER BY obj_kind, obj_name)",
    "  INTO v_objs",
    "  FROM (",
    indentedSubquery,
    "  ) objs;",
    "  IF v_objs IS NOT NULL THEN",
    "    IF v_objs = 'rel(r):_e2e_run_owner, type(b):__e2e_run_owner' THEN",
    "      SELECT count(*) INTO v_count FROM public._e2e_run_owner;",
    "      IF v_count = 1 THEN",
    "        SELECT run_id INTO v_owner FROM public._e2e_run_owner LIMIT 1;",
    `        IF v_owner = ${expectedRunId} AND octet_length(v_owner) = octet_length(${expectedRunId}) THEN`,
    "          RETURN;",
    "        END IF;",
    "      END IF;",
    "    END IF;",
    "    RAISE EXCEPTION 'Refusing to claim occupied PostgreSQL public schema (%)', v_objs;",
    "  END IF;",
    "  CREATE TABLE public._e2e_run_owner (run_id text PRIMARY KEY, created_at timestamptz NOT NULL DEFAULT now());",
    `  INSERT INTO public._e2e_run_owner (run_id) VALUES (${expectedRunId});`,
    `END ${delim};`,
  ].join("\n");
}

function buildPgAtomicDropSql(dbName, runId) {
  const { tag, delim } = chooseSafeDoTag(dbName, runId);
  const blocked = tag ? [tag] : [];
  const expectedDb = sqlDollarLiteral(dbName, blocked);
  const expectedRunId = sqlDollarLiteral(runId, blocked);
  return [
    `DO ${delim}`,
    "DECLARE",
    "  v_db text := current_database();",
    "  v_count bigint;",
    "  v_owner text;",
    "BEGIN",
    `  IF v_db IS DISTINCT FROM ${expectedDb} THEN`,
    `    RAISE EXCEPTION 'Disposable PG ownership check failed: expected database %, got %', ${expectedDb}, v_db;`,
    "  END IF;",
    "  IF to_regclass('public._e2e_run_owner') IS NULL THEN",
    "    RAISE EXCEPTION 'Disposable PG ownership check failed: public._e2e_run_owner is missing';",
    "  END IF;",
    "  SELECT count(*) INTO v_count FROM public._e2e_run_owner;",
    "  IF v_count <> 1 THEN",
    "    RAISE EXCEPTION 'Disposable PG runId ownership check failed: expected 1 owner row, got %', v_count;",
    "  END IF;",
    "  SELECT run_id INTO v_owner FROM public._e2e_run_owner LIMIT 1;",
    `  IF v_owner IS DISTINCT FROM ${expectedRunId} OR octet_length(v_owner) <> octet_length(${expectedRunId}) THEN`,
    "    RAISE EXCEPTION 'Disposable PG runId ownership check failed: exact run_id mismatch';",
    "  END IF;",
    "  DROP SCHEMA IF EXISTS public CASCADE;",
    "  CREATE SCHEMA public;",
    `END ${delim};`,
  ].join("\n");
}

function buildQdrantSentinelPoint(runId, vectorConfig) {
  let vector = { [DEFAULT_QDRANT_DENSE_VECTOR_NAME]: unitVector(DEFAULT_QDRANT_DENSE_DIM) };
  if (vectorConfig && typeof vectorConfig === "object") {
    if (typeof vectorConfig.size === "number" && Number.isInteger(vectorConfig.size) && vectorConfig.size > 0) {
      vector = unitVector(vectorConfig.size);
    } else if (
      vectorConfig[DEFAULT_QDRANT_DENSE_VECTOR_NAME] &&
      typeof vectorConfig[DEFAULT_QDRANT_DENSE_VECTOR_NAME].size === "number" &&
      vectorConfig[DEFAULT_QDRANT_DENSE_VECTOR_NAME].size > 0
    ) {
      vector = {
        [DEFAULT_QDRANT_DENSE_VECTOR_NAME]: unitVector(
          vectorConfig[DEFAULT_QDRANT_DENSE_VECTOR_NAME].size,
        ),
      };
    } else {
      const entries = Object.entries(vectorConfig).filter(
        ([, val]) => val && typeof val === "object" && typeof val.size === "number" && val.size > 0,
      );
      if (entries.length === 1) {
        vector = { [entries[0][0]]: unitVector(entries[0][1].size) };
      }
    }
  }
  return {
    id: deriveSentinelPointId(runId),
    vector,
    payload: {
      _e2e_owner_run_id: runId,
      _e2e_sentinel: true,
    },
  };
}

function parseSqlLines(output) {
  return String(output ?? "")
    .split(/\r?\n/)
    .map((line) => line.trim())
    .filter((line) => line.length > 0);
}

/**
 * Strictly read-only preflight verifying the target PostgreSQL database matches config
 * and the `public` schema contains zero schema-owned relations, routines, types, collations,
 * operators, operator classes/families, conversions, text search objects, or extensions.
 */
export function preflightDisposablePg({
  config,
  spawnSyncFn = spawnSync,
  env = process.env,
}) {
  if (!config || config.disposableStores !== true) {
    throw new Error("Refusing PG preflight without explicit disposableStores ownership");
  }
  const dbNameLower = String(config.dbName ?? "").toLowerCase();
  if (!DISPOSABLE_DB_NAME_MARKER.test(dbNameLower)) {
    throw new Error(
      `Refusing PG preflight on non-disposable database name (${String(config.dbName)})`,
    );
  }
  const extraSecrets = [config.childEnv?.TRIAGE_JWT_SECRET];
  const activeDb = runPsqlScalar(
    config.dbUrl,
    "SELECT current_database();",
    spawnSyncFn,
    extraSecrets,
    env,
  );
  if (activeDb !== config.dbName) {
    throw new Error(
      `Disposable PG preflight failed: expected database '${config.dbName}', got '${activeDb}'`,
    );
  }
  const publicObjects = parseSqlLines(
    runPsqlScalar(
      config.dbUrl,
      PG_PUBLIC_OBJECTS_SQL,
      spawnSyncFn,
      extraSecrets,
      env,
    ),
  );
  if (publicObjects.length > 0) {
    throw new Error(
      `Refusing to claim occupied PostgreSQL public schema (${publicObjects.join(", ")}); zero mutations performed`,
    );
  }
  return { empty: true, dbName: activeDb };
}

/**
 * Atomically verifies the PostgreSQL public schema is completely empty (or already holds
 * solely this exact un-trimmed `runId` in `public._e2e_run_owner`) and claims ownership
 * inside a single advisory-locked PostgreSQL `DO` transaction before any migration runs.
 */
export function claimDisposablePgOwnership({
  config,
  runId,
  spawnSyncFn = spawnSync,
  env = process.env,
}) {
  if (!config || config.disposableStores !== true) {
    throw new Error("Refusing PG ownership claim without explicit disposableStores ownership");
  }
  const dbNameLower = String(config.dbName ?? "").toLowerCase();
  if (!DISPOSABLE_DB_NAME_MARKER.test(dbNameLower)) {
    throw new Error(
      `Refusing PG ownership claim on non-disposable database name (${String(config.dbName)})`,
    );
  }
  if (typeof runId !== "string" || runId.length === 0 || runId.trim() !== runId) {
    throw new Error("Refusing PG ownership claim without a valid untrimmed runId");
  }
  const extraSecrets = [config.childEnv?.TRIAGE_JWT_SECRET];
  runPsqlScalar(
    config.dbUrl,
    buildPgAtomicClaimSql(config.dbName, runId),
    spawnSyncFn,
    extraSecrets,
    env,
  );
  return { owned: true, runId };
}

async function scrollQdrantProbe(collectionUrl, fetchFn, limit = 2) {
  const scrollUrl = `${collectionUrl}/points/scroll`;
  let scrollRes;
  try {
    scrollRes = await fetchFn(scrollUrl, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        limit,
        with_payload: true,
        with_vector: false,
      }),
    });
  } catch (err) {
    throw new Error(
      `Qdrant points/scroll unreachable at ${scrollUrl}: ${err instanceof Error ? err.message : String(err)}`,
    );
  }
  if (!scrollRes.ok) {
    throw new Error(`Qdrant points/scroll failed with HTTP ${scrollRes.status} at ${scrollUrl}`);
  }
  let scrollBody;
  try {
    scrollBody = await scrollRes.json();
  } catch {
    throw new Error(`Qdrant points/scroll returned non-JSON response at ${scrollUrl}`);
  }
  const points = scrollBody?.result?.points;
  if (!Array.isArray(points)) {
    throw new Error(`Qdrant points/scroll missing result.points array at ${scrollUrl}`);
  }
  const nextOffset = scrollBody?.result?.next_page_offset;
  return {
    points,
    hasMore: nextOffset !== null && nextOffset !== undefined,
  };
}

/**
 * Claims exclusive Qdrant ownership strictly via atomic collection creation (`404 -> PUT 200`
 * under `E2E_PROVISION_DISPOSABLE_QDRANT=1`), never overwriting a pre-existing collection's
 * sentinel point, and verifies emptiness & uniqueness via `limit=2` no-vector scroll.
 */
export async function claimDisposableQdrantOwnership({
  config,
  runId,
  initialQdrant,
  fetchFn = fetch,
}) {
  if (!config || config.disposableStores !== true) {
    throw new Error("Refusing Qdrant ownership claim without explicit disposableStores ownership");
  }
  if (typeof runId !== "string" || runId.length === 0 || runId.trim() !== runId) {
    throw new Error("Refusing Qdrant ownership claim without a valid untrimmed runId");
  }
  if (!initialQdrant || typeof initialQdrant.exists !== "boolean") {
    throw new Error("Refusing Qdrant ownership claim without baseline collection inspection");
  }
  if (initialQdrant.exists === true && initialQdrant.pointsCount > 0) {
    throw new Error(
      `Refusing to claim occupied Qdrant collection '${config.qdrantCollection}' (points_count=${initialQdrant.pointsCount}); existing data does not match runId ${runId}`,
    );
  }
  if (initialQdrant.exists === true) {
    throw new Error(
      `Refusing to claim pre-existing Qdrant collection '${config.qdrantCollection}' (points_count=${String(initialQdrant.pointsCount)}); exclusive disposable ownership requires creating a missing collection (HTTP 404) with E2E_PROVISION_DISPOSABLE_QDRANT=1`,
    );
  }
  if (config.allowMissingQdrantCollection !== true) {
    throw new Error(
      `Refusing to create missing Qdrant collection '${config.qdrantCollection}' without E2E_PROVISION_DISPOSABLE_QDRANT=1`,
    );
  }

  const collectionUrl = `${config.qdrantHttpUrl}/collections/${encodeURIComponent(config.qdrantCollection)}`;
  const createRes = await fetchFn(collectionUrl, {
    method: "PUT",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({
      vectors: {
        [DEFAULT_QDRANT_DENSE_VECTOR_NAME]: {
          size: DEFAULT_QDRANT_DENSE_DIM,
          distance: "Cosine",
        },
      },
    }),
  });
  if (!createRes.ok) {
    throw new Error(
      `Disposable Qdrant collection creation failed with HTTP ${createRes.status} at ${collectionUrl}`,
    );
  }

  // Verify newly created collection is genuinely empty (never trust approximate counts or non-atomic PUT mocks).
  const preSentinelScroll = await scrollQdrantProbe(collectionUrl, fetchFn, 2);
  if (preSentinelScroll.points.length > 0 || preSentinelScroll.hasMore) {
    throw new Error(
      `Refusing Qdrant ownership claim: newly created collection '${config.qdrantCollection}' already contains points`,
    );
  }

  const sentinelPoint = buildQdrantSentinelPoint(runId, null);
  const putPointRes = await fetchFn(`${collectionUrl}/points?wait=true`, {
    method: "PUT",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ points: [sentinelPoint] }),
  });
  if (!putPointRes.ok) {
    throw new Error(
      `Disposable Qdrant ownership sentinel write failed with HTTP ${putPointRes.status} at ${collectionUrl}/points`,
    );
  }

  const sentinelRes = await fetchFn(
    `${collectionUrl}/points/${encodeURIComponent(sentinelPoint.id)}`,
  );
  if (!sentinelRes.ok) {
    throw new Error(
      `Disposable Qdrant ownership sentinel read-back failed with HTTP ${sentinelRes.status} at ${collectionUrl}`,
    );
  }
  const sentinelBody = await sentinelRes.json().catch(() => null);
  if (
    sentinelBody?.result?.payload?._e2e_owner_run_id !== runId ||
    sentinelBody?.result?.payload?._e2e_sentinel !== true
  ) {
    throw new Error(
      `Disposable Qdrant ownership sentinel mismatch for runId ${runId} at ${collectionUrl}`,
    );
  }

  const postClaimScroll = await scrollQdrantProbe(collectionUrl, fetchFn, 2);
  if (
    postClaimScroll.points.length !== 1 ||
    postClaimScroll.hasMore ||
    String(postClaimScroll.points[0]?.id) !== sentinelPoint.id ||
    postClaimScroll.points[0]?.payload?._e2e_owner_run_id !== runId ||
    postClaimScroll.points[0]?.payload?._e2e_sentinel !== true
  ) {
    throw new Error(
      `Refusing Qdrant ownership claim: expected exclusive sentinel point for runId ${runId} via scroll(limit=2), got ${postClaimScroll.points.length} point(s) (hasMore=${String(postClaimScroll.hasMore)})`,
    );
  }

  return { owned: true, runId, created: true, sentinelPointId: sentinelPoint.id };
}

export async function readQdrantCollectionState(
  qdrantHttpUrl,
  collection,
  fetchFn,
  options = {},
) {
  const allowMissing = options.allowMissing === true;
  const verifyEmptyOnly = options.verifyEmptyOnly === true;
  const maxPages = options.maxPages ?? DEFAULT_QDRANT_MAX_PAGES;
  const collectionUrl = `${qdrantHttpUrl}/collections/${encodeURIComponent(collection)}`;
  let res;
  try {
    res = await fetchFn(collectionUrl);
  } catch (err) {
    throw new Error(
      `Isolated Qdrant baseline/state unreachable at ${collectionUrl}: ${err instanceof Error ? err.message : String(err)}`,
    );
  }
  if (!res.ok) {
    if (res.status === 404) {
      if (!allowMissing) {
        throw new Error(
          `Qdrant collection '${collection}' is missing (HTTP 404) at ${collectionUrl}; fail closed when verifying an existing store`,
        );
      }
      return {
        exists: false,
        status: "missing",
        pointsCount: null,
        contentHash: null,
        vectorConfig: null,
      };
    }
    throw new Error(`Qdrant collection check failed with HTTP ${res.status} at ${collectionUrl}`);
  }
  let body;
  try {
    body = await res.json();
  } catch {
    throw new Error(
      `Qdrant collection check returned non-JSON response at ${collectionUrl} (fail closed)`,
    );
  }
  const count = body?.result?.points_count;
  if (typeof count !== "number" || !Number.isFinite(count) || count < 0) {
    throw new Error(`Qdrant collection response missing numeric points_count for ${collection}`);
  }
  const status = typeof body?.result?.status === "string" ? body.result.status : "unknown";
  const vectorConfig = body?.result?.config?.params?.vectors ?? null;
  if (verifyEmptyOnly) {
    if (count > 0) {
      throw new Error(
        `Refusing to claim occupied Qdrant collection '${collection}' (points_count=${count}) at ${collectionUrl}; zero scroll performed`,
      );
    }
    const probe = await scrollQdrantProbe(collectionUrl, fetchFn, 2);
    if (probe.points.length > 0 || probe.hasMore) {
      throw new Error(
        `Refusing to claim occupied Qdrant collection '${collection}' (scroll detected ${probe.points.length} point(s), hasMore=${String(probe.hasMore)} despite points_count=0)`,
      );
    }
    return {
      exists: true,
      status,
      pointsCount: 0,
      contentHash: EMPTY_COLLECTION_CONTENT_HASH,
      vectorConfig,
    };
  }
  if (count === 0) {
    return {
      exists: true,
      status,
      pointsCount: 0,
      contentHash: EMPTY_COLLECTION_CONTENT_HASH,
      vectorConfig,
    };
  }

  const scrollUrl = `${collectionUrl}/points/scroll`;
  const collected = [];
  let offset = null;
  let scrollComplete = false;
  for (let page = 0; page < maxPages; page += 1) {
    const requestBody = {
      limit: 1000,
      with_payload: true,
      with_vector: true,
      ...(offset !== null ? { offset } : {}),
    };
    let scrollRes;
    try {
      scrollRes = await fetchFn(scrollUrl, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify(requestBody),
      });
    } catch (err) {
      throw new Error(
        `Qdrant points/scroll unreachable at ${scrollUrl}: ${err instanceof Error ? err.message : String(err)}`,
      );
    }
    if (!scrollRes.ok) {
      throw new Error(
        `Qdrant points/scroll failed with HTTP ${scrollRes.status} at ${scrollUrl}`,
      );
    }
    let scrollBody;
    try {
      scrollBody = await scrollRes.json();
    } catch {
      throw new Error(`Qdrant points/scroll returned non-JSON response at ${scrollUrl}`);
    }
    const points = scrollBody?.result?.points;
    if (!Array.isArray(points)) {
      throw new Error(`Qdrant points/scroll missing result.points array for ${collection}`);
    }
    for (const point of points) {
      collected.push({
        id: point?.id ?? null,
        payload: canonicalizeValue(point?.payload ?? null),
        vector: canonicalizeValue(point?.vector ?? null),
      });
    }
    const nextOffset = scrollBody?.result?.next_page_offset;
    if (nextOffset === null || nextOffset === undefined) {
      scrollComplete = true;
      break;
    }
    offset = nextOffset;
  }
  if (!scrollComplete) {
    throw new Error(
      `Qdrant points/scroll truncated at page limit (${maxPages}) with non-null next_page_offset for ${collection}; fail closed`,
    );
  }

  collected.sort((a, b) => String(a.id).localeCompare(String(b.id)));
  const contentHash = createHash("sha256").update(JSON.stringify(collected)).digest("hex");
  return {
    exists: true,
    status,
    pointsCount: count,
    contentHash,
    vectorConfig,
  };
}

/**
 * Destroys run-owned disposable PG schema (all 17 migrations, preserving immutable audit triggers
 * during execution) and Qdrant collection ONLY when each resource is separately proven owned by
 * this exact `runId`, then verifies each destroyed resource is gone.
 */
export async function defaultDestroyDisposableStores({
  config,
  runId,
  pgOwnedByRun = false,
  qdrantOwnedByRun = false,
  spawnSyncFn = spawnSync,
  fetchFn = fetch,
  env = process.env,
}) {
  if (!config || config.disposableStores !== true) {
    throw new Error("Refusing destructive teardown without explicit disposableStores ownership");
  }
  const dbNameLower = String(config.dbName ?? "").toLowerCase();
  if (!DISPOSABLE_DB_NAME_MARKER.test(dbNameLower)) {
    throw new Error(
      `Refusing destructive teardown on non-disposable database name (${String(config.dbName)})`,
    );
  }
  if (!pgOwnedByRun && !qdrantOwnedByRun) {
    return {
      pgDisposed: false,
      qdrantDisposed: false,
      pgTablesRemaining: null,
      qdrantCollectionExists: null,
    };
  }
  if (typeof runId !== "string" || runId.length === 0 || runId.trim() !== runId) {
    throw new Error("Refusing destructive teardown without an explicit runId ownership proof");
  }

  const errors = [];
  let pgDisposed = false;
  let qdrantDisposed = false;

  if (pgOwnedByRun) {
    const extraSecrets = [config.childEnv?.TRIAGE_JWT_SECRET];
    try {
      runPsqlScalar(
        config.dbUrl,
        buildPgAtomicDropSql(config.dbName, runId),
        spawnSyncFn,
        extraSecrets,
        env,
      );
      const remainingObjects = parseSqlLines(
        runPsqlScalar(
          config.dbUrl,
          PG_PUBLIC_OBJECTS_SQL,
          spawnSyncFn,
          extraSecrets,
          env,
        ),
      );
      if (remainingObjects.length > 0) {
        throw new Error(
          `Disposable PG teardown verification failed: objects remaining in public schema=${remainingObjects.join(", ")}`,
        );
      }
      pgDisposed = true;
    } catch (err) {
      errors.push(
        `PG disposal error: ${err instanceof Error ? err.message : String(err)}`,
      );
    }
  }

  if (qdrantOwnedByRun) {
    const collectionUrl = `${config.qdrantHttpUrl}/collections/${encodeURIComponent(config.qdrantCollection)}`;
    const sentinelPointId = deriveSentinelPointId(runId);
    try {
      const sentinelRes = await fetchFn(
        `${collectionUrl}/points/${encodeURIComponent(sentinelPointId)}`,
      );
      if (!sentinelRes.ok) {
        throw new Error(
          `Disposable Qdrant runId ownership check failed: sentinel returned HTTP ${sentinelRes.status} at ${collectionUrl}`,
        );
      }
      const sentinelBody = await sentinelRes.json().catch(() => null);
      if (sentinelBody?.result?.payload?._e2e_owner_run_id !== runId) {
        throw new Error(
          `Disposable Qdrant runId ownership check failed: sentinel mismatch for runId ${runId}`,
        );
      }
      const delRes = await fetchFn(collectionUrl, { method: "DELETE" });
      if (!delRes.ok && delRes.status !== 404) {
        throw new Error(`Qdrant collection DELETE failed with HTTP ${delRes.status} at ${collectionUrl}`);
      }
      const verifyRes = await fetchFn(collectionUrl);
      if (verifyRes.status !== 404) {
        throw new Error(
          `Disposable Qdrant teardown verification failed: expected HTTP 404 at ${collectionUrl}, got HTTP ${verifyRes.status}`,
        );
      }
      qdrantDisposed = true;
    } catch (err) {
      errors.push(
        `Qdrant disposal error: ${err instanceof Error ? err.message : String(err)}`,
      );
    }
  }

  if (errors.length > 0) {
    throw new Error(errors.join(" | "));
  }
  return {
    pgDisposed,
    qdrantDisposed,
    pgTablesRemaining: pgOwnedByRun ? 0 : null,
    qdrantCollectionExists: qdrantOwnedByRun ? false : null,
  };
}

/**
 * Returns a shallow copy of `env` with `E2E_BASE_URL` and `BASE_URL` removed.
 * Note: A child Node CLI process can never mutate its parent shell's environment variables.
 * Use this helper or `runIsolatedAndProbe` so isolated URLs never leak into sibling probes.
 */
export function withoutUrlVars(env = process.env) {
  const clean = {};
  if (env && typeof env === "object") {
    for (const [key, value] of Object.entries(env)) {
      if (value === undefined || key === "E2E_BASE_URL" || key === "BASE_URL") {
        continue;
      }
      clean[key] = value;
    }
  }
  return clean;
}

/**
 * Builds a sanitized environment for non-isolated sibling probes (P2/P5/health checks)
 * using a strict minimal OS runtime allowlist plus explicit `envOverrides` only.
 */
export function buildProbeEnv(env = process.env, envOverrides = {}) {
  const clean = buildMinimalOsEnv(env);
  for (const [key, value] of Object.entries(envOverrides ?? {})) {
    if (value !== undefined) {
      clean[key] = value;
    }
  }
  return clean;
}

export function buildPlaywrightEnv(env, config, fixture) {
  const clean = buildProbeEnv(env);
  clean.E2E_BASE_URL = config.baseUrl;
  clean.E2E_USER_USERNAME = fixture.userUsername;
  clean.E2E_USER_PASSWORD = fixture.userPassword;
  clean.E2E_ADMIN_USERNAME = fixture.adminUsername;
  clean.E2E_ADMIN_PASSWORD = fixture.adminPassword;
  clean.E2E_SEEDED_ASSET_ID = fixture.assetId;
  clean.E2E_SEEDED_DOC_ID = fixture.docId;
  const seededPrompt = typeof env?.E2E_SEEDED_PROMPT === "string" ? env.E2E_SEEDED_PROMPT.trim() : "";
  if (seededPrompt.length > 0) {
    clean.E2E_SEEDED_PROMPT = seededPrompt;
  }
  return clean;
}

function clearCallerUrlVars(env) {
  if (env && typeof env === "object") {
    delete env.E2E_BASE_URL;
    delete env.BASE_URL;
  }
  delete process.env.E2E_BASE_URL;
  delete process.env.BASE_URL;
}

/**
 * Always generates isolated synthetic role usernames and fresh ephemeral random passwords
 * so ambient P5 credentials are never inherited into the Playwright child environment.
 */
export function buildFixtureIds(runId = randomUUID()) {
  const shortId = runId.replaceAll("-", "").slice(0, 12);
  const userUsername = `e2e_user_${shortId}`;
  const adminUsername = `e2e_admin_${shortId}`;
  const userPassword = randomBytes(24).toString("base64url");
  const adminPassword = randomBytes(24).toString("base64url");
  const docId = `e2e-doc-${runId}`;
  const assetId = `e2e-asset-1-${runId}`;
  const assetId2 = `e2e-asset-2-${runId}`;
  const gapId = randomUUID();
  const userId = randomUUID();
  const adminId = randomUUID();
  const relativeAssetPath = `e2e/${runId}/pending.png`;
  const storageUri = `local://${relativeAssetPath}`;
  const contentSha256 = createHash("sha256").update(SYNTHETIC_PNG_BYTES).digest("hex");
  const gapQueryText = `Synthetic E2E SOP gap ${runId}`;
  const gapQueryHash = createHash("sha256").update(gapQueryText).digest("hex");

  return {
    runId,
    userId,
    adminId,
    userUsername,
    adminUsername,
    userPassword,
    adminPassword,
    docId,
    assetId,
    assetId2,
    gapId,
    relativeAssetPath,
    storageUri,
    contentSha256,
    gapQueryText,
    gapQueryHash,
  };
}

function buildSeedSql(fixture, userHash, adminHash) {
  return [
    "BEGIN;",
    `INSERT INTO users (user_id, username, password_hash, role, is_active) VALUES (${sqlLiteral(fixture.userId)}::uuid, ${sqlLiteral(fixture.userUsername)}, ${sqlLiteral(userHash)}, 'user_kantor', true);`,
    `INSERT INTO users (user_id, username, password_hash, role, is_active) VALUES (${sqlLiteral(fixture.adminId)}::uuid, ${sqlLiteral(fixture.adminUsername)}, ${sqlLiteral(adminHash)}, 'admin_sop', true);`,
    `INSERT INTO sop_documents (doc_id, source_filename, segment, source_type, role_acl, active_version, latest_ingested_version, valid_from, is_archived, chunk_count) VALUES (${sqlLiteral(fixture.docId)}, 'SOP-E2E-Isolated.pdf', 'EBIS', 'sop', '["user_kantor","admin_sop"]'::jsonb, 1, 1, now(), false, 1);`,
    `INSERT INTO sop_assets (asset_id, doc_id, doc_version, storage_uri, mime_type, content_sha256, caption, section_heading, section_path, review_status) VALUES (${sqlLiteral(fixture.assetId)}, ${sqlLiteral(fixture.docId)}, 1, ${sqlLiteral(fixture.storageUri)}, 'image/png', ${sqlLiteral(fixture.contentSha256)}, 'Synthetic E2E asset 1', 'E2E', '["E2E"]'::jsonb, 'pending_review');`,
    `INSERT INTO sop_assets (asset_id, doc_id, doc_version, storage_uri, mime_type, content_sha256, caption, section_heading, section_path, review_status) VALUES (${sqlLiteral(fixture.assetId2)}, ${sqlLiteral(fixture.docId)}, 1, ${sqlLiteral(fixture.storageUri)}, 'image/png', ${sqlLiteral(fixture.contentSha256)}, 'Synthetic E2E asset 2', 'E2E', '["E2E"]'::jsonb, 'pending_review');`,
    `INSERT INTO sop_gaps (gap_id, session_id, segment, query_hash, query_text, status, occurrence_count) VALUES (${sqlLiteral(fixture.gapId)}::uuid, NULL, 'EBIS', ${sqlLiteral(fixture.gapQueryHash)}, ${sqlLiteral(fixture.gapQueryText)}, 'open', 1);`,
    "COMMIT;",
  ].join("\n");
}

export async function runIsolatedE2e(env = process.env, deps = {}) {
  const spawnFn = deps.spawn ?? spawn;
  const spawnSyncFn = deps.spawnSync ?? spawnSync;
  const fetchFn = deps.fetch ?? fetch;
  const dnsLookupFn = deps.dnsLookup ?? dns.lookup;
  const existsSyncFn = deps.existsSync ?? fsExistsSync;
  const checkPortFn = deps.assertPortAvailable ?? assertPortAvailable;
  const verifyListenerOwnerFn = deps.verifyListenerOwnerFn ?? defaultVerifyListenerOwner;
  const destroyDisposableStoresFn =
    deps.destroyDisposableStoresFn ?? defaultDestroyDisposableStores;
  const stdoutSink = deps.stdout ?? process.stdout;
  const stderrSink = deps.stderr ?? process.stderr;
  const qdrantMaxPages = deps.qdrantMaxPages ?? DEFAULT_QDRANT_MAX_PAGES;
  const readyTimeoutMs = deps.readyTimeoutMs ?? 30_000;
  const readyPollMs = deps.readyPollMs ?? 250;
  const shutdownTimeoutMs = deps.shutdownTimeoutMs ?? 5_000;
  const streamCloseTimeoutMs = deps.streamCloseTimeoutMs ?? 2_000;

  const runId = randomUUID();
  let config = null;
  let fixture = null;
  let child = null;
  let lifecycle = null;
  let flushChildStdout = () => {};
  let flushChildStderr = () => {};
  let tempAssetsRoot = null;
  let assetFilePath = null;
  let seeded = false;
  let pgOwnedByRun = false;
  let qdrantOwnedByRun = false;
  let initialQdrant = null;
  let exitCode = 1;
  const cleanupErrors = [];
  let runError = null;
  const getSecrets = () => collectKnownSecrets(env, config, fixture);

  try {
    // Independently resolve each endpoint hostname (never reuse browser DNS for PG/Qdrant).
    const resolvedByHost = new Map();
    const resolveFor = async (rawUrl, label) => {
      if (typeof rawUrl !== "string" || rawUrl.trim().length === 0) {
        return;
      }
      let parsed;
      try {
        parsed = new URL(rawUrl.trim());
      } catch {
        return; // Caught synchronously inside validateIsolatedConfig.
      }
      const host = normalizeHost(parsed.hostname);
      if (host.length === 0 || net.isIP(host) !== 0 || resolvedByHost.has(host)) {
        return;
      }
      const addresses = await resolveHostAddressesStrict(host, label, dnsLookupFn);
      resolvedByHost.set(host, addresses);
    };

    await resolveFor(env.E2E_BASE_URL, "E2E_BASE_URL");
    await resolveFor(env.E2E_ISOLATED_DB_URL, "E2E_ISOLATED_DB_URL");
    await resolveFor(env.E2E_ISOLATED_QDRANT_URL, "E2E_ISOLATED_QDRANT_URL");
    await resolveFor(env.E2E_ISOLATED_QDRANT_HTTP_URL, "E2E_ISOLATED_QDRANT_HTTP_URL");
    await resolveFor(env.TRIAGE_DATABASE_URL, "TRIAGE_DATABASE_URL");
    await resolveFor(env.DATABASE_URL, "DATABASE_URL");
    await resolveFor(env.TRIAGE_QDRANT_URL, "TRIAGE_QDRANT_URL");

    config = validateIsolatedConfig(env, {
      existsSync: existsSyncFn,
      lookupAliases: (host) => {
        const key = normalizeHost(host);
        if (!resolvedByHost.has(key)) {
          throw new Error(`Host ${key} was not independently resolved`);
        }
        return resolvedByHost.get(key);
      },
    });

    // Ensure dedicated bind IP:port is free BEFORE spawning.
    await checkPortFn(config.bindIp, config.bindPort);

    // Prepare run-owned assets root if caller did not supply one.
    let activeAssetsRoot = config.assetsRoot;
    if (config.needsTempAssetsRoot) {
      tempAssetsRoot = mkdtempSync(join(tmpdir(), "ncx-e2e-assets-"));
      activeAssetsRoot = tempAssetsRoot;
    } else if (!statSync(activeAssetsRoot).isDirectory()) {
      throw new Error(`E2E_ASSETS_ROOT is not a directory: ${activeAssetsRoot}`);
    }
    config.childEnv.TRIAGE_ASSETS_ROOT = activeAssetsRoot;

    // Dual read-only preflight on BOTH stores BEFORE mutating or claiming EITHER store.
    // Fails closed on 404 (unless E2E_PROVISION_DISPOSABLE_QDRANT=1), unreachable, non-JSON,
    // or occupied Qdrant metadata (zero scroll when points_count > 0; limit=2 no-vector probe when 0).
    initialQdrant = await readQdrantCollectionState(
      config.qdrantHttpUrl,
      config.qdrantCollection,
      fetchFn,
      {
        allowMissing: config.allowMissingQdrantCollection,
        verifyEmptyOnly: true,
        maxPages: qdrantMaxPages,
      },
    );
    preflightDisposablePg({
      config,
      spawnSyncFn,
      env,
    });

    // Claim exclusive creation-based Qdrant ownership and atomic PG ownership separately.
    await claimDisposableQdrantOwnership({
      config,
      runId,
      initialQdrant,
      fetchFn,
    });
    qdrantOwnedByRun = true;

    claimDisposablePgOwnership({
      config,
      runId,
      spawnSyncFn,
      env,
    });
    pgOwnedByRun = true;

    runMigrateWithCandidate(config.candidateBin, config.childEnv, spawnSyncFn);

    // Spawn candidate server with piped redacted stdio and attach lifecycle listeners immediately.
    child = spawnFn(config.candidateBin, [], {
      env: withoutUrlVars(config.childEnv),
      stdio: ["ignore", "pipe", "pipe"],
    });
    flushChildStdout = attachRedactedPipe(child.stdout, stdoutSink, getSecrets);
    flushChildStderr = attachRedactedPipe(child.stderr, stderrSink, getSecrets);
    lifecycle = createChildLifecycle(child);

    await waitForReady(
      config.baseUrl,
      config.bindIp,
      config.bindPort,
      child,
      lifecycle,
      fetchFn,
      verifyListenerOwnerFn,
      spawnSyncFn,
      readyTimeoutMs,
      readyPollMs,
    );

    // Seed run-owned synthetic fixture (both roles with ephemeral passwords, active doc, pending asset + bytes, open gap).
    fixture = buildFixtureIds(runId);
    const runAssetDir = join(activeAssetsRoot, "e2e", fixture.runId);
    mkdirSync(runAssetDir, { recursive: true });
    assetFilePath = join(runAssetDir, "pending.png");
    writeFileSync(assetFilePath, SYNTHETIC_PNG_BYTES);

    const userHash = hashPasswordWithCandidate(
      config.candidateBin,
      fixture.userPassword,
      spawnSyncFn,
      env,
    );
    const adminHash = hashPasswordWithCandidate(
      config.candidateBin,
      fixture.adminPassword,
      spawnSyncFn,
      env,
    );

    runPsqlScalar(
      config.dbUrl,
      buildSeedSql(fixture, userHash, adminHash),
      spawnSyncFn,
      [config.childEnv.TRIAGE_JWT_SECRET],
      env,
    );
    seeded = true;

    const playwrightEnv = buildPlaywrightEnv(env, config, fixture);

    const pw = spawnSyncFn("pnpm", ["exec", "playwright", "test"], {
      env: playwrightEnv,
      encoding: "utf8",
      stdio: ["ignore", "pipe", "pipe"],
    });
    if (pw?.error) {
      if (typeof stderrSink?.write === "function") {
        stderrSink.write(`${safeSpawnSyncFailureDetail(pw, getSecrets(), "PLAYWRIGHT")}\n`);
      }
      exitCode = 1;
    } else {
      if (typeof pw?.stdout === "string" && pw.stdout.length > 0 && typeof stdoutSink?.write === "function") {
        stdoutSink.write(redactSecrets(pw.stdout, getSecrets()));
      }
      if (typeof pw?.stderr === "string" && pw.stderr.length > 0 && typeof stderrSink?.write === "function") {
        stderrSink.write(redactSecrets(pw.stderr, getSecrets()));
      }
      exitCode = pw?.status ?? 1;
    }
  } catch (err) {
    runError = err;
  } finally {
    try {
      // Await spawned child shutdown and stream end (bounded) before finalizing pipes;
      // discard unfinished partial lines on timeout so late chunks never leak half-secrets.
      try {
        await shutdownChild(child, lifecycle, shutdownTimeoutMs);
      } catch (err) {
        cleanupErrors.push(`Shutdown error: ${err instanceof Error ? err.message : String(err)}`);
      } finally {
        await waitForRedactedStreams(
          [flushChildStdout, flushChildStderr],
          streamCloseTimeoutMs,
        );
        flushChildStdout({ discardPartial: true });
        flushChildStderr({ discardPartial: true });
      }

      if (config !== null && (pgOwnedByRun || qdrantOwnedByRun)) {
        try {
          const disposal = await destroyDisposableStoresFn({
            config,
            runId,
            pgOwnedByRun,
            qdrantOwnedByRun,
            fixture,
            initialQdrant,
            seeded,
            runError,
            spawnSyncFn,
            fetchFn,
            env,
          });
          const pgOk = !pgOwnedByRun || disposal?.pgDisposed === true;
          const qdrantOk = !qdrantOwnedByRun || disposal?.qdrantDisposed === true;
          if (!disposal || !pgOk || !qdrantOk) {
            cleanupErrors.push(
              `Disposable store teardown was not proven (pgOwned=${String(pgOwnedByRun)} pgDisposed=${String(disposal?.pgDisposed)} qdrantOwned=${String(qdrantOwnedByRun)} qdrantDisposed=${String(disposal?.qdrantDisposed)})`,
            );
          }
        } catch (err) {
          cleanupErrors.push(err instanceof Error ? err.message : String(err));
        }
      }

      try {
        if (assetFilePath !== null && fixture !== null) {
          const activeRoot = config?.childEnv?.TRIAGE_ASSETS_ROOT ?? tempAssetsRoot;
          if (activeRoot) {
            rmSync(join(activeRoot, "e2e", fixture.runId), { recursive: true, force: true });
          }
        }
        if (tempAssetsRoot !== null) {
          rmSync(tempAssetsRoot, { recursive: true, force: true });
        }
      } catch (err) {
        cleanupErrors.push(
          `Asset cleanup error: ${err instanceof Error ? err.message : String(err)}`,
        );
      }
    } finally {
      clearCallerUrlVars(env);
    }
  }

  const secretsToRedact = getSecrets();
  if (runError !== null && cleanupErrors.length > 0) {
    throw new Error(
      redactSecrets(
        `${runError instanceof Error ? runError.message : String(runError)} | Cleanup error: ${cleanupErrors.join(" | ")}`,
        secretsToRedact,
      ),
    );
  }
  if (runError !== null) {
    throw new Error(
      redactSecrets(runError instanceof Error ? runError.message : String(runError), secretsToRedact),
    );
  }
  if (cleanupErrors.length > 0) {
    throw new Error(redactSecrets(cleanupErrors.join(" | "), secretsToRedact));
  }
  return exitCode;
}

/**
 * Launcher that owns the isolated E2E child process AND any subsequent sibling probe process.
 * Isolated URLs/bindings are passed strictly to the isolated child; the sibling probe always
 * starts from a sanitized `buildProbeEnv(env, probeSpec.envOverrides)` environment.
 */
export function runIsolatedAndProbe(env = process.env, probeSpec = null, deps = {}) {
  const spawnSyncFn = deps.spawnSync ?? spawnSync;
  const isolatedCmd = deps.isolatedCommand ?? process.execPath;
  const isolatedArgs = deps.isolatedArgs ?? [SELF_SCRIPT_PATH];
  const isolatedEnv = { ...env };

  let isolatedStatus = 1;
  let isolatedError = null;
  let probeStatus = null;
  let probeError = null;

  try {
    const isolatedRes = spawnSyncFn(isolatedCmd, isolatedArgs, {
      env: isolatedEnv,
      stdio: deps.isolatedStdio ?? "inherit",
    });
    if (isolatedRes.error) {
      isolatedError = isolatedRes.error;
      isolatedStatus = 1;
    } else {
      isolatedStatus = isolatedRes.status ?? 1;
    }
  } finally {
    if (probeSpec && typeof probeSpec.command === "string" && probeSpec.command.length > 0) {
      const probeEnv = buildProbeEnv(env, probeSpec.envOverrides ?? {});
      const probeRes = spawnSyncFn(probeSpec.command, probeSpec.args ?? [], {
        env: probeEnv,
        stdio: probeSpec.stdio ?? "inherit",
      });
      if (probeRes.error) {
        probeError = probeRes.error;
        probeStatus = 1;
      } else {
        probeStatus = probeRes.status ?? 1;
      }
    }
  }

  return {
    isolatedStatus,
    probeStatus,
    isolatedError,
    probeError,
    exitCode: isolatedStatus !== 0 ? isolatedStatus : (probeStatus ?? 0),
  };
}

if (process.argv[1] && import.meta.url === pathToFileURL(resolve(process.argv[1])).href) {
  const cliArgs = process.argv.slice(2);
  const probeFlagIndex = cliArgs.indexOf("--with-probe");
  if (probeFlagIndex !== -1) {
    const probeArgv = cliArgs.slice(probeFlagIndex + 1);
    if (probeArgv.length === 0) {
      console.error("[e2e:isolated] BLOCKED: --with-probe requires a probe command and optional args");
      process.exitCode = 1;
    } else {
      const outcome = runIsolatedAndProbe(process.env, {
        command: probeArgv[0],
        args: probeArgv.slice(1),
      });
      if (outcome.isolatedError) {
        console.error(
          `[e2e:isolated] BLOCKED: ${redactSecrets(outcome.isolatedError.message, [process.env.E2E_ISOLATED_DB_URL, process.env.E2E_JWT_SECRET])}`,
        );
      }
      if (outcome.probeError) {
        console.error(`[e2e:isolated] Probe failed to spawn: ${outcome.probeError.message}`);
      }
      process.exitCode = outcome.exitCode;
    }
  } else {
    runIsolatedE2e(process.env)
      .then((code) => {
        process.exitCode = code;
      })
      .catch((err) => {
        console.error(
          `[e2e:isolated] BLOCKED: ${redactSecrets(err instanceof Error ? err.message : String(err), [process.env.E2E_ISOLATED_DB_URL, process.env.E2E_JWT_SECRET])}`,
        );
        process.exitCode = 1;
      });
  }
}
