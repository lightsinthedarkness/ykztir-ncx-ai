#!/usr/bin/env node
/**
 * Offline bundle gate (spec §6.3).
 *
 * The portal must never fetch a third-party host. Two classes are checked:
 *   - `.html` / `.css`: only XML/SVG namespace identifiers from www.w3.org are tolerated.
 *   - `.js` / `.mjs`: the same namespaces plus React 19's inert error URLs
 *     (`https://react.dev/errors/...`), which are message text, never requests.
 *
 * This static scan is a guard rail. The authoritative proof is the Playwright runtime check
 * in Task 8 (`page.on("request")` + `page.route` aborting every non-origin host).
 */
import { readdir, readFile } from "node:fs/promises";
import { extname, join } from "node:path";
import { fileURLToPath } from "node:url";

const DIST = fileURLToPath(new URL("../dist/", import.meta.url));
const URL_PATTERN = /https?:\/\/[^\s"'\`)<>]+/g;

const NAMESPACE_HOST = "www.w3.org";
const REACT_ERROR_HOST = "react.dev";

const allowedFor = (extension) => {
  const allowed = new Map([[NAMESPACE_HOST, () => true]]);
  if (extension === ".js" || extension === ".mjs") {
    allowed.set(REACT_ERROR_HOST, (pathname) => pathname.startsWith("/errors/"));
  }
  return allowed;
};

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

function evaluate(url, allowed) {
  let parsed;
  try {
    parsed = new URL(url);
  } catch {
    return `not a parsable URL: ${url}`;
  }
  const policy = allowed.get(parsed.hostname);
  if (!policy) {
    return `external host: ${parsed.hostname}`;
  }
  if (!policy(parsed.pathname)) {
    return `disallowed path on ${parsed.hostname}: ${parsed.pathname}`;
  }
  return null;
}

let files;
try {
  files = await collectFiles(DIST);
} catch {
  console.error(`[check:offline] dist/ not found at ${DIST} — run \`pnpm run build\` first.`);
  process.exit(1);
}

const violations = [];
let scanned = 0;

for (const file of files) {
  const extension = extname(file);
  if (![".html", ".css", ".js", ".mjs"].includes(extension)) {
    continue;
  }
  scanned += 1;
  const text = await readFile(file, "utf8");
  const allowed = allowedFor(extension);
  for (const match of text.matchAll(URL_PATTERN)) {
    const reason = evaluate(match[0], allowed);
    if (reason) {
      violations.push(`${file.replace(DIST, "dist/")}: ${reason} (${match[0]})`);
    }
  }
}

if (violations.length > 0) {
  console.error(`[check:offline] FAIL — ${violations.length} external reference(s):`);
  for (const violation of violations) {
    console.error(`  ${violation}`);
  }
  process.exit(1);
}

console.log(
  `[check:offline] OK — scanned ${scanned} file(s), no external host outside the inert allowlist.`,
);
