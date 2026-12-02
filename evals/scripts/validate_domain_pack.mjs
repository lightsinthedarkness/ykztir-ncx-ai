#!/usr/bin/env node
// validate_domain_pack.mjs — offline, deterministic validator for the anonymized
// domain pack (spec bagian 4.4 butir domain pack). Exit 1 pada pelanggaran
// pertama (fail-closed). Node >= 24, dependency: yaml.
import { existsSync, readdirSync, statSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { LineCounter, parseDocument } from "yaml";

import {
  PLACEHOLDER_RE,
  ValidationError,
  assertCleanText,
  fail,
  parseArgs,
  readTextFile
} from "./lib/common.mjs";

const HERE = dirname(fileURLToPath(import.meta.url));
const REPO_ROOT = resolve(HERE, "../..");
const DEFAULT_DIR = join(REPO_ROOT, "knowledge", "domain-pack");

export const PACK_FILES = {
  "ncx-glossary.md": "dp-ncx-glossary",
  "siebel16-components.md": "dp-siebel16-components",
  "oracle12c-schema-catalog.md": "dp-oracle12c-schema-catalog",
  "verified-reference-templates.md": "dp-verified-reference-templates"
};
export const ALLOWED_DOC_IDS = Object.values(PACK_FILES);
export const FRONTMATTER_KEYS = ["doc_id", "title", "segment", "source_type", "version", "review_status"];
export const FENCE_LANGUAGES = ["sql", "bash", "text"];
export const ADVISORY_PREFIX = "> ADVISORY (non-eksekusi)";
export const MAX_FENCE_CHARS = 4800;
export const MAX_ADVISORY_DISTANCE = 3;

const REQUIRED_FENCE_KEYWORDS = /\b(?:srvrmgr|SELECT|keytool|systemctl)\b/;
const DML_RE = /\b(?:UPDATE|DELETE|INSERT)\b/i;
const LIMITS = {
  "ncx-glossary.md": { tableRows: 80 },
  "siebel16-components.md": { tableRows: 40 },
  "verified-reference-templates.md": { fences: 30 }
};
const PLACEHOLDER_CANDIDATE_RE = /<[^<>\s]{1,64}>/g;

function splitFrontmatter(filename, text) {
  const lines = text.split(/\r?\n/);
  if (lines[0] !== "---") {
    fail("frontmatter_missing", "berkas wajib dimulai dengan frontmatter --- pada baris 1", { file: filename, line: 1 });
  }
  const close = lines.indexOf("---", 1);
  if (close < 0) {
    fail("frontmatter_missing", "frontmatter tidak ditutup dengan ---", { file: filename, line: 1 });
  }
  const lineCounter = new LineCounter();
  const doc = parseDocument(lines.slice(1, close).join("\n"), { lineCounter, prettyErrors: false });
  if (doc.errors.length > 0) {
    fail("frontmatter_invalid", doc.errors[0].message, { file: filename, line: 2 });
  }
  return { frontmatter: doc.toJS(), body: lines.slice(close + 1), bodyOffset: close + 1 };
}

function validateFrontmatter(filename, frontmatter) {
  if (typeof frontmatter !== "object" || frontmatter === null || Array.isArray(frontmatter)) {
    fail("frontmatter_invalid", "frontmatter wajib mapping", { file: filename });
  }
  for (const key of Object.keys(frontmatter)) {
    if (!FRONTMATTER_KEYS.includes(key)) {
      fail("frontmatter_key", "key frontmatter tak dikenal: " + key, { file: filename });
    }
  }
  for (const key of FRONTMATTER_KEYS) {
    if (!(key in frontmatter)) fail("frontmatter_key", "key frontmatter wajib hilang: " + key, { file: filename });
  }
  const expectedDocId = PACK_FILES[filename];
  if (frontmatter.doc_id !== expectedDocId) {
    fail(
      "doc_id_mismatch",
      "doc_id wajib " + expectedDocId + " untuk berkas " + filename + " (dapat " + JSON.stringify(frontmatter.doc_id) + ")",
      { file: filename }
    );
  }
  if (frontmatter.segment !== "GENERAL") {
    fail("segment_invalid", "segment wajib GENERAL (dapat " + JSON.stringify(frontmatter.segment) + ")", { file: filename });
  }
  if (frontmatter.source_type !== "domain_pack") {
    fail("source_type_invalid", "source_type wajib domain_pack (dapat " + JSON.stringify(frontmatter.source_type) + ")", { file: filename });
  }
  if (frontmatter.version !== 1) {
    fail("version_invalid", "version wajib 1 (dapat " + JSON.stringify(frontmatter.version) + ")", { file: filename });
  }
  if (frontmatter.review_status !== "synthetic") {
    fail("review_status_invalid", "review_status wajib synthetic (dapat " + JSON.stringify(frontmatter.review_status) + ")", { file: filename });
  }
  if (typeof frontmatter.title !== "string" || frontmatter.title.trim().length === 0) {
    fail("frontmatter_invalid", "title wajib string tidak kosong", { file: filename });
  }
}

function scanBody(filename, body, bodyOffset) {
  let advisories = 0;
  let codeBlocks = 0;
  let tableRows = 0;
  const inFence = new Array(body.length).fill(false);
  let openIndex = -1;
  let language = null;
  const fences = [];

  for (let index = 0; index < body.length; index += 1) {
    const line = body[index];
    if (line.startsWith("```")) {
      if (openIndex < 0) {
        openIndex = index;
        language = line.slice(3).trim();
      } else {
        fences.push({ open: openIndex, close: index, language });
        openIndex = -1;
        language = null;
      }
      continue;
    }
    if (openIndex >= 0) inFence[index] = true;
  }
  if (openIndex >= 0) {
    fail("fence_unclosed", "fenced block tidak ditutup", { file: filename, line: bodyOffset + openIndex + 1 });
  }

  for (const fence of fences) {
    codeBlocks += 1;
    const lineNumber = bodyOffset + fence.open + 1;
    if (!FENCE_LANGUAGES.includes(fence.language)) {
      fail(
        "fence_language_invalid",
        "bahasa fence wajib " + FENCE_LANGUAGES.join("/") + " (dapat " + JSON.stringify(fence.language) + ")",
        { file: filename, line: lineNumber }
      );
    }
    const content = body.slice(fence.open + 1, fence.close).join("\n");
    if (!REQUIRED_FENCE_KEYWORDS.test(content)) {
      fail(
        "fence_content_invalid",
        "fence wajib memuat salah satu srvrmgr/SELECT/keytool/systemctl",
        { file: filename, line: lineNumber }
      );
    }
    if (content.length > MAX_FENCE_CHARS) {
      fail("fence_too_large", "fence " + content.length + " karakter melebihi " + MAX_FENCE_CHARS, {
        file: filename,
        line: lineNumber
      });
    }
    let advisoryFound = false;
    for (let distance = 1; distance <= MAX_ADVISORY_DISTANCE; distance += 1) {
      const probe = fence.open - distance;
      if (probe < 0) break;
      if (body[probe].startsWith(ADVISORY_PREFIX)) {
        advisoryFound = true;
        advisories += 1;
        break;
      }
    }
    if (!advisoryFound) {
      fail(
        "fence_advisory_missing",
        "fence wajib didahului baris advisory <= " + MAX_ADVISORY_DISTANCE + " baris sebelumnya (" + ADVISORY_PREFIX + ")",
        { file: filename, line: lineNumber }
      );
    }
  }

  for (let index = 0; index < body.length; index += 1) {
    const line = body[index];
    if (inFence[index]) continue;
    if (/^\|/.test(line) && !/^\|[\s:|-]+\|?\s*$/.test(line)) {
      if (!/^\|\s*(?:-{2,}|:?-{2,}:?)\s*\|/.test(line)) tableRows += 1;
    }
    if (DML_RE.test(line)) {
      fail("dml_outside_fence", "DML/DDL eksekusi di luar fence dilarang: " + line.trim(), {
        file: filename,
        line: bodyOffset + index + 1
      });
    }
  }

  return { advisories, codeBlocks, tableRows, fences };
}

export function validateDomainPackDoc(filename, text) {
  if (!(filename in PACK_FILES)) {
    fail("pack_file_unexpected", "berkas tidak termasuk domain pack kanonis: " + filename, { file: filename });
  }
  const { frontmatter, body, bodyOffset } = splitFrontmatter(filename, text);
  validateFrontmatter(filename, frontmatter);
  const stats = scanBody(filename, body, bodyOffset);
  assertCleanText(text, { file: filename });

  const limits = LIMITS[filename] ?? {};
  if (limits.tableRows !== undefined && stats.tableRows > limits.tableRows) {
    fail("limit_exceeded", "baris tabel " + stats.tableRows + " melebihi batas " + limits.tableRows, { file: filename });
  }
  if (limits.fences !== undefined && stats.codeBlocks > limits.fences) {
    fail("limit_exceeded", "jumlah fenced block " + stats.codeBlocks + " melebihi batas " + limits.fences, { file: filename });
  }

  const placeholders = new Set();
  for (const match of text.matchAll(PLACEHOLDER_CANDIDATE_RE)) {
    if (PLACEHOLDER_RE.test(match[0])) placeholders.add(match[0]);
  }

  return {
    file: filename,
    docId: frontmatter.doc_id,
    advisories: stats.advisories,
    codeBlocks: stats.codeBlocks,
    tableRows: stats.tableRows,
    placeholders: placeholders.size,
    placeholderNames: [...placeholders]
  };
}

export function validateDomainPackDir(dirPath) {
  const resolved = resolve(dirPath);
  if (!existsSync(resolved) || !statSync(resolved).isDirectory()) {
    fail("pack_dir_missing", "direktori domain pack tidak ditemukan: " + resolved, { file: resolved });
  }
  const entries = readdirSync(resolved);
  for (const required of Object.keys(PACK_FILES)) {
    if (!entries.includes(required)) {
      fail("pack_file_missing", "berkas wajib tidak ada: " + required, { file: resolved });
    }
  }
  for (const entry of entries) {
    if (!entry.endsWith(".md") || entry === "README.md") continue;
    if (!(entry in PACK_FILES)) {
      fail("pack_file_unexpected", "berkas .md tak terduga di domain pack: " + entry, { file: resolved });
    }
  }

  const docs = [];
  const uniquePlaceholders = new Set();
  for (const filename of Object.keys(PACK_FILES)) {
    const summary = validateDomainPackDoc(filename, readTextFile(join(resolved, filename)));
    docs.push(summary);
    for (const name of summary.placeholderNames) uniquePlaceholders.add(name);
  }
  const placeholders = uniquePlaceholders.size;
  return {
    dir: resolved,
    files: docs.length,
    codeBlocks: docs.reduce((total, doc) => total + doc.codeBlocks, 0),
    advisories: docs.reduce((total, doc) => total + doc.advisories, 0),
    tableRows: docs.reduce((total, doc) => total + doc.tableRows, 0),
    placeholders,
    docIds: docs.map((doc) => doc.docId).sort(),
    docs
  };
}

export function main(argv, io = { out: console.log, err: console.error }) {
  let summary;
  try {
    const args = parseArgs(argv);
    summary = validateDomainPackDir(args.fixtures ?? DEFAULT_DIR);
  } catch (error) {
    if (error instanceof ValidationError) {
      io.err("FAIL " + error.toString());
      return 1;
    }
    throw error;
  }
  io.out(
    "OK files=" + summary.files +
      " advisories=" + summary.advisories +
      " code_blocks=" + summary.codeBlocks +
      " placeholders=" + summary.placeholders +
      " doc_ids=" + summary.docIds.join(",")
  );
  return 0;
}

if (process.argv[1] && import.meta.url === pathToFileURL(resolve(process.argv[1])).href) {
  process.exitCode = main(process.argv.slice(2));
}
