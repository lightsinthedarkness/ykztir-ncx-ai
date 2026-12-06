#!/usr/bin/env node
/**
 * Offline bundle gate (spec §6.3, audit finding #5).
 *
 * The portal must never fetch a third-party host. Checks are case-insensitive and cover
 * WebSocket endpoints as well as http(s):
 *   - .html / .css: no absolute URL at all except the four W3C namespace identifiers,
 *     and no protocol-relative reference (src="//", href="//", url(//)).
 *   - .js / .mjs: the same five W3C namespace identifiers plus the four audited
 *     INERT_SCRIPT_URLS entries (react.dev/errors, github.com/ungap, reactrouter.com/en/main,
 *     and the http://localhost base origin react-router uses to parse relative URLs)
 *     strings (message text, never requested).
 *   - .svg / .webmanifest / .json are scanned too, so a stray reference cannot hide.
 *
 * This static scan is a guard rail; the authoritative proof is the Playwright runtime check
 * in Task 8 (page.on("request") + page.route aborting every non-origin host).
 */
import { readdir, readFile } from "node:fs/promises";
import { extname, join } from "node:path";
import { fileURLToPath } from "node:url";

const DIST = fileURLToPath(new URL("../dist/", import.meta.url));

const URL_PATTERN = /(?:https?|wss?):\/\/[^\s"'<>]+/gi;
const PROTOCOL_RELATIVE = /(?:src|href)\s*=\s*["']\s*\/\/|url\(\s*["']?\/\//i;

/**
 * Namespace identifiers only; any other w3.org path is a violation. Spec §6.3 lists four;
 * React DOM additionally embeds the MathML namespace, which is equally inert (audit note).
 */
const NAMESPACE_PATHS = new Set([
  "/2000/svg",
  "/2000/xmlns/",
  "/1999/xhtml",
  "/1999/xlink",
  "/XML/1998/namespace",
  "/1998/Math/MathML",
]);

/**
 * Inert URLs that third-party runtime code embeds as documentation text or as a base for
 * URL parsing: exactly four entries, each pinned by scheme, host, empty port and path.
 * None of them is ever fetched; the runtime Playwright check is authoritative.
 */
/** Exact github.com paths that third-party code embeds as documentation text. */
const GITHUB_INERT_PATHS = new Set([
  "/ungap/url-search-params",
  "/ungap/url-search-params.",
  "/syntax-tree/hast-util-to-jsx-runtime",
  "/remarkjs/react-markdown/blob/main/changelog.md",
]);

const INERT_SCRIPT_URLS = [
  // React 19 error-decoder links inside messages.
  {
    protocol: "https:",
    host: "react.dev",
    matches: (url) => url.port === "" && url.pathname.startsWith("/errors/"),
  },
  // Exact documentation/notice paths only (never a wildcard). The react-router warning
  // ends with a period, which becomes part of the pathname, so both forms are listed.
  {
    protocol: "https:",
    host: "github.com",
    matches: (url) =>
      url.port === "" && url.search === "" && GITHUB_INERT_PATHS.has(url.pathname),
  },
  // react-router v7 documentation links inside console warnings.
  {
    protocol: "https:",
    host: "reactrouter.com",
    matches: (url) => url.port === "" && url.pathname.startsWith("/en/main/"),
  },
  // Base origin react-router uses to parse relative URLs.
  {
    protocol: "http:",
    host: "localhost",
    matches: (url) =>
      url.port === "" && url.pathname === "/" && url.search === "" && url.hash === "",
  },
  // @xyflow/react attribution href (inert; component disabled via proOptions.hideAttribution).
  {
    protocol: "https:",
    host: "reactflow.dev",
    matches: (url) =>
      url.port === "" && url.pathname === "/" && url.search === "?utm_source=attribution",
  },
  // @xyflow/system console error documentation template string (inert; never fetched).
  {
    protocol: "https:",
    host: "${t}flow.dev",
    matches: (url) => url.port === "" && url.pathname === "/error",
  },
];

function isInertScriptUrl(parsed) {
  return INERT_SCRIPT_URLS.some(
    (rule) =>
      parsed.protocol === rule.protocol &&
      parsed.hostname === rule.host &&
      rule.matches(parsed),
  );
}

const TEXT_EXTENSIONS = new Set([".html", ".css"]);
const SCRIPT_EXTENSIONS = new Set([".js", ".mjs"]);
const SCANNED_EXTENSIONS = new Set([
  ".html",
  ".css",
  ".js",
  ".mjs",
  ".svg",
  ".webmanifest",
  ".json",
]);

function describeViolation(url, extension) {
  let parsed;
  try {
    parsed = new URL(url);
  } catch {
    return "not a parsable URL: " + url;
  }
  if (parsed.hostname === "www.w3.org") {
    return NAMESPACE_PATHS.has(parsed.pathname)
      ? null
      : "w3.org path is not a namespace identifier: " + parsed.pathname;
  }
  if (SCRIPT_EXTENSIONS.has(extension) && isInertScriptUrl(parsed)) {
    return null;
  }
  return "external host: " + parsed.hostname;
}

async function collectFiles(dir) {
  const entries = await readdir(dir, { withFileTypes: true });
  const files = [];
  for (const entry of entries) {
    const full = join(dir, entry.name);
    if (entry.isDirectory()) {
      files.push(...(await collectFiles(full)));
    } else if (entry.isFile()) {
      files.push(full);
    }
  }
  return files;
}

let files;
try {
  files = await collectFiles(DIST);
} catch {
  console.error("[check:offline] dist/ not found at " + DIST + " - run pnpm run build first.");
  process.exit(1);
}

const violations = [];
let scanned = 0;
let htmlScanned = 0;

for (const file of files) {
  const extension = extname(file).toLowerCase();
  if (!SCANNED_EXTENSIONS.has(extension)) {
    continue;
  }
  scanned += 1;
  if (extension === ".html") {
    htmlScanned += 1;
  }
  const text = await readFile(file, "utf8");
  const label = file.replace(DIST, "dist/");

  for (const match of text.matchAll(URL_PATTERN)) {
    const reason = describeViolation(match[0], extension);
    if (reason) {
      violations.push(label + ": " + reason + " (" + match[0] + ")");
    }
  }

  if (TEXT_EXTENSIONS.has(extension) && PROTOCOL_RELATIVE.test(text)) {
    violations.push(label + ": protocol-relative reference (//host)");
  }
}

if (scanned === 0) {
  console.error("[check:offline] FAIL - no scannable asset found in dist/.");
  process.exit(1);
}
if (htmlScanned === 0) {
  console.error("[check:offline] FAIL - dist/ has no .html entry point.");
  process.exit(1);
}
if (violations.length > 0) {
  console.error("[check:offline] FAIL - " + violations.length + " external reference(s):");
  for (const violation of violations) {
    console.error("  " + violation);
  }
  process.exit(1);
}

console.log(
  "[check:offline] OK - scanned " + scanned + " file(s) (" + htmlScanned +
    " html), no external host outside the inert allowlist.",
);
