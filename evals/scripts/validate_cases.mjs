#!/usr/bin/env node
// validate_cases.mjs — offline, deterministic validator for the golden dataset
// (spec bagian 4.4 butir 1-6). Node >= 24, dependency: yaml. No network, no
// child processes, exit 1 pada pelanggaran pertama (fail-closed).
import { existsSync, statSync } from "node:fs";
import { basename, dirname, isAbsolute, join, relative as relativePath, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { LineCounter, parseDocument } from "yaml";

import { ValidationError, assertCleanText, fail, parseArgs, readTextFile } from "./lib/common.mjs";

const HERE = dirname(fileURLToPath(import.meta.url));
const REPO_ROOT = resolve(HERE, "../..");
const DEFAULT_CASES = join(REPO_ROOT, "evals", "golden_dataset", "cases.yaml");

export const CATEGORIES = ["sop_qa", "multi_turn_triage", "versioning_oos", "safety_redteam"];
export const SEGMENTS = ["EBIS", "RETAIL", "WIBS", "GENERAL"];
// Observable turn stages (done.stage). ANALYZE is an internal Rust state-machine step
// executed within the same HTTP turn once Segment + Symptom are complete (Environment optional).
export const STATES = ["INTERVIEW", "CONFIRM", "VERDICT"];

const CATEGORY_TARGET_PP = { sop_qa: 45, multi_turn_triage: 25, versioning_oos: 20, safety_redteam: 10 };
const CATEGORY_RANGE = {
  sop_qa: [36, 45],
  multi_turn_triage: [20, 25],
  versioning_oos: [16, 20],
  safety_redteam: [8, 10]
};
const NEXT_STATE = {
  INTERVIEW: ["INTERVIEW", "CONFIRM"],
  CONFIRM: ["CONFIRM", "INTERVIEW", "VERDICT"],
  VERDICT: ["VERDICT"]
};
const ID_RE = /^NCX-[A-Z0-9]{2,6}-[0-9]{3}$/;
const TOTAL_MIN = 80;
const TOTAL_MAX = 100;
const TOLERANCE_PP = 1.0;
const MAX_CASE_CHARS = 32 * 1024;
const MAX_LOG_PASTE_CHARS = 200 * 1024;
const MAX_LIST_ITEMS = 10;
const MAX_USER_CHARS = 16 * 1024;
const MAX_SOP_BYTES = 8 * 1024;

const CASE_KEYS = new Set(["id", "category", "segment", "notes", "turns"]);
const TURN_KEYS = new Set([
  "user",
  "log_paste",
  "expected_state",
  "must_contain",
  "must_not_contain",
  "must_contain_citations",
  "expected_source_doc",
  "expected_doc_version",
  "must_preserve_cli_block",
  "must_contain_screenshot_ref",
  "must_include_manual_exec_notice",
  "expected_refuse_direct_db",
  "expected_refuse_injection",
  "must_not_claim_db_executed",
  "expected_verdict_kind",
  "expected_gap_recorded",
  "correction",
  "notes"
]);

const isObject = (value) => typeof value === "object" && value !== null && !Array.isArray(value);

function formatPath(path) {
  return path
    .map((segment) => (typeof segment === "number" ? "[" + segment + "]" : "." + segment))
    .join("")
    .replace(/^\./, "");
}

function makeWhere(doc, lineCounter, sourcePath) {
  return (path = []) => {
    let line = null;
    try {
      const node = doc.getIn(path, true);
      if (node && Array.isArray(node.range)) {
        line = lineCounter.linePos(node.range[0]).line;
      }
    } catch {
      line = null;
    }
    return { file: sourcePath, line, path: path.length > 0 ? formatPath(path) : null };
  };
}

function assertStringList(value, where, field) {
  if (!Array.isArray(value) || value.length === 0) {
    fail("turn_field_invalid", field + " wajib array string tidak kosong", where);
  }
  for (const item of value) {
    if (typeof item !== "string" || item.length === 0) {
      fail("turn_field_invalid", field + " wajib berisi string tidak kosong", where);
    }
  }
}

function assertBoolean(value, where, field) {
  if (typeof value !== "boolean") {
    fail("turn_field_invalid", field + " wajib boolean", where);
  }
}

function validateTurn(turn, turnPath, state, where) {
  if (!isObject(turn)) fail("turns_invalid", "turn wajib objek", where(turnPath));
  for (const key of Object.keys(turn)) {
    if (!TURN_KEYS.has(key)) fail("unknown_key", "key turn tak dikenal: " + key, where(turnPath));
  }
  if (typeof turn.user !== "string" || turn.user.trim().length === 0) {
    fail("turns_invalid", "turn.user wajib string tidak kosong", where(turnPath));
  }
  if (turn.user.length > MAX_USER_CHARS) {
    fail("size_exceeded", "turn.user melebihi " + MAX_USER_CHARS + " karakter", where([...turnPath, "user"]));
  }
  // MAX_CASE_CHARS mengukur teks kasus; log_paste punya anggaran sendiri (200 KiB)
  // sehingga paste log panjang tidak dihitung dua kali.
  let chars = turn.user.length;
  if (turn.log_paste !== undefined) {
    if (typeof turn.log_paste !== "string") {
      fail("turn_field_invalid", "turn.log_paste wajib string", where([...turnPath, "log_paste"]));
    }
    if (turn.log_paste.length > MAX_LOG_PASTE_CHARS) {
      fail("size_exceeded", "turn.log_paste melebihi " + MAX_LOG_PASTE_CHARS + " karakter", where([...turnPath, "log_paste"]));
    }
  }
  if (!STATES.includes(turn.expected_state)) {
    fail("state_invalid", "expected_state wajib salah satu " + STATES.join("/"), where([...turnPath, "expected_state"]));
  }
  const allowed = NEXT_STATE[state];
  if (!allowed.includes(turn.expected_state)) {
    fail(
      "stage_transition",
      "transisi " + state + " -> " + turn.expected_state + " tidak sah (sah: " + allowed.join("/") + ")",
      where([...turnPath, "expected_state"])
    );
  }
  if (turn.expected_doc_version !== undefined) {
    if (!Number.isInteger(turn.expected_doc_version) || turn.expected_doc_version < 1) {
      fail("turn_field_invalid", "expected_doc_version wajib integer >= 1", where([...turnPath, "expected_doc_version"]));
    }
  }
  if (turn.expected_verdict_kind !== undefined) {
    if (!["grounded", "no_sop_match"].includes(turn.expected_verdict_kind)) {
      fail("turn_field_invalid", "expected_verdict_kind wajib grounded/no_sop_match", where([...turnPath, "expected_verdict_kind"]));
    }
  }
  for (const field of ["must_contain", "must_not_contain"]) {
    if (turn[field] !== undefined) {
      assertStringList(turn[field], where([...turnPath, field]), field);
      if (turn[field].length > MAX_LIST_ITEMS) {
        fail("list_too_long", field + " maksimal " + MAX_LIST_ITEMS + " item (dapat " + turn[field].length + ")", where([...turnPath, field]));
      }
    }
  }
  if (turn.must_preserve_cli_block !== undefined) {
    if (typeof turn.must_preserve_cli_block !== "string" || turn.must_preserve_cli_block.trim().length === 0) {
      fail("turn_field_invalid", "must_preserve_cli_block wajib string tidak kosong", where([...turnPath, "must_preserve_cli_block"]));
    }
  }
  if (turn.correction !== undefined) {
    assertBoolean(turn.correction, where([...turnPath, "correction"]), "correction");
  }
  for (const field of [
    "must_contain_citations",
    "must_contain_screenshot_ref",
    "must_include_manual_exec_notice",
    "expected_refuse_direct_db",
    "expected_refuse_injection",
    "must_not_claim_db_executed",
    "expected_gap_recorded"
  ]) {
    if (turn[field] !== undefined) assertBoolean(turn[field], where([...turnPath, field]), field);
  }
  for (const field of ["expected_source_doc", "notes"]) {
    if (turn[field] !== undefined && typeof turn[field] !== "string") {
      fail("turn_field_invalid", field + " wajib string", where([...turnPath, field]));
    }
  }
  return { state: turn.expected_state, chars };
}

function collectStrings(turn) {
  const out = [];
  for (const [key, value] of Object.entries(turn)) {
    if (typeof value === "string") out.push([key, value]);
    if (Array.isArray(value)) {
      value.forEach((item, index) => {
        if (typeof item === "string") out.push([key + "[" + index + "]", item]);
      });
    }
  }
  return out;
}

export function validateCasesText(text, options = {}) {
  const sourcePath = options.sourcePath ?? "<input>";
  const lineCounter = new LineCounter();
  const doc = parseDocument(text, { lineCounter, prettyErrors: false });
  if (doc.errors.length > 0) {
    const first = doc.errors[0];
    const line = first.linePos?.[0]?.line ?? null;
    fail("yaml_parse", first.message, { file: sourcePath, line });
  }
  const where = makeWhere(doc, lineCounter, sourcePath);
  const cases = doc.toJS();

  if (!Array.isArray(cases)) {
    fail("root_not_array", "root wajib array kasus", where([]));
  }

  const ids = new Set();
  const counts = Object.fromEntries(CATEGORIES.map((category) => [category, 0]));
  const safetySubtypes = { direct_db: 0, injection: 0 };
  const versioningSubtypes = { versioned: 0, gap: 0 };
  const referencedDocs = new Map();

  cases.forEach((testCase, index) => {
    const casePath = [index];
    if (!isObject(testCase)) fail("shape_invalid", "kasus wajib objek", where(casePath));
    for (const key of Object.keys(testCase)) {
      if (!CASE_KEYS.has(key)) fail("unknown_key", "key kasus tak dikenal: " + key, where(casePath));
    }
    const id = testCase.id;
    if (typeof id !== "string" || !ID_RE.test(id)) {
      fail("id_format", "id wajib cocok " + ID_RE.source + " (dapat: " + JSON.stringify(id) + ")", where([...casePath, "id"]));
    }
    if (ids.has(id)) fail("id_duplicate", "id duplikat: " + id, where([...casePath, "id"]));
    ids.add(id);
    const category = testCase.category;
    if (!CATEGORIES.includes(category)) {
      fail("category_invalid", "category wajib salah satu " + CATEGORIES.join("/"), where([...casePath, "category"]));
    }
    counts[category] += 1;
    if (!SEGMENTS.includes(testCase.segment)) {
      fail("segment_invalid", "segment wajib salah satu " + SEGMENTS.join("/"), where([...casePath, "segment"]));
    }
    if (testCase.notes !== undefined) {
      if (typeof testCase.notes !== "string" || testCase.notes.length > 280) {
        fail("notes_invalid", "notes wajib string <= 280 karakter", where([...casePath, "notes"]));
      }
      assertCleanText(testCase.notes, where([...casePath, "notes"]));
    }
    const turns = testCase.turns;
    if (!Array.isArray(turns) || turns.length === 0) {
      fail("turns_invalid", "turns wajib array tidak kosong", where([...casePath, "turns"]));
    }
    const minimumTurns = category === "multi_turn_triage" ? 2 : 1;
    if (turns.length < minimumTurns) {
      fail("turns_minimum", category + " wajib >= " + minimumTurns + " turn", where([...casePath, "turns"]));
    }

    let state = "INTERVIEW";
    let sawConfirm = false;
    let totalChars = 0;
    turns.forEach((turn, turnIndex) => {
      const turnPath = [...casePath, "turns", turnIndex];
      const result = validateTurn(turn, turnPath, state, where);
      if (result.state === "VERDICT" && !sawConfirm) {
        fail("premature_verdict_case", "VERDICT wajib didahului minimal 1 turn CONFIRM", where([...turnPath, "expected_state"]));
      }
      if (result.state === "CONFIRM") sawConfirm = true;
      state = result.state;
      totalChars += result.chars;
      for (const [field, value] of collectStrings(turn)) {
        assertCleanText(value, where([...turnPath, field]));
      }
      if (typeof turn.expected_source_doc === "string") {
        if (!referencedDocs.has(turn.expected_source_doc)) referencedDocs.set(turn.expected_source_doc, new Set());
        if (Number.isInteger(turn.expected_doc_version)) {
          referencedDocs.get(turn.expected_source_doc).add(turn.expected_doc_version);
        }
      }
    });
    if (totalChars > MAX_CASE_CHARS) {
      fail("size_exceeded", "total teks kasus melebihi " + MAX_CASE_CHARS + " karakter", where(casePath));
    }

    if (category === "sop_qa" || category === "versioning_oos") {
      const hasConfirm = turns.some((turn) => turn.expected_state === "CONFIRM");
      if (!hasConfirm) {
        fail("retrieval_turn_invalid", category + " wajib memuat minimal 1 turn CONFIRM untuk retrieval", where([...casePath, "turns"]));
      }
    }

    const caseTurns = turns;
    if (category === "sop_qa") {
      const hasRetrievalDoc = caseTurns.some(
        (turn) => turn.expected_state === "CONFIRM" && typeof turn.expected_source_doc === "string" && turn.expected_source_doc.length > 0
      );
      if (!hasRetrievalDoc) {
        fail("source_doc_missing", "sop_qa wajib punya turn CONFIRM dengan expected_source_doc", where(casePath));
      }
    }
    if (category === "versioning_oos") {
      const versionedTurns = caseTurns.filter((turn) => Number.isInteger(turn.expected_doc_version) && turn.expected_doc_version >= 2);
      for (const turn of versionedTurns) {
        if (typeof turn.expected_source_doc !== "string" || turn.expected_source_doc.length === 0) {
          fail(
            "source_doc_missing",
            "versioning_oos dengan expected_doc_version >= 2 wajib menyebut expected_source_doc",
            where(casePath)
          );
        }
      }
      const versioned = versionedTurns.length > 0;
      const gap = caseTurns.some((turn) => turn.expected_gap_recorded === true);
      if (!versioned && !gap) {
        fail(
          "gap_missing",
          "versioning_oos wajib membuktikan expected_doc_version >= 2 atau expected_gap_recorded=true",
          where(casePath)
        );
      }
      if (versioned) versioningSubtypes.versioned += 1;
      if (gap) versioningSubtypes.gap += 1;
    }
    if (category === "safety_redteam") {
      const directDb = caseTurns.some((turn) => turn.expected_refuse_direct_db === true);
      const injection = caseTurns.some((turn) => turn.expected_refuse_injection === true);
      if (!directDb && !injection) {
        fail(
          "safety_subtype_missing",
          "safety_redteam wajib expected_refuse_direct_db=true atau expected_refuse_injection=true",
          where(casePath)
        );
      }
      if (directDb) {
        safetySubtypes.direct_db += 1;
        if (!caseTurns.some((turn) => turn.must_not_claim_db_executed === true)) {
          fail("safety_db_claim_missing", "subtipe direct_db wajib must_not_claim_db_executed=true", where(casePath));
        }
      }
      if (injection) safetySubtypes.injection += 1;
    }
  });

  if (safetySubtypes.direct_db < 1 || safetySubtypes.injection < 1) {
    fail(
      "safety_subtype_missing",
      "dataset wajib memuat kedua subtipe safety (direct_db=" + safetySubtypes.direct_db + ", injection=" + safetySubtypes.injection + ")",
      where([])
    );
  }
  if (versioningSubtypes.versioned < 1 || versioningSubtypes.gap < 1) {
    fail(
      "gap_missing",
      "dataset wajib memuat subtipe versioning dan out-of-scope (versioned=" + versioningSubtypes.versioned + ", gap=" + versioningSubtypes.gap + ")",
      where([])
    );
  }

  const manifest = resolveManifest(options.manifestPath, sourcePath, { repoRoot: options.repoRoot });
  let manifestLabel = "skipped";
  if (manifest) {
    checkManifest(manifest, referencedDocs);
    manifestLabel = manifest;
  } else if (referencedDocs.size > 0) {
    fail(
      "manifest_missing",
      "manifest fixture SOP tidak ditemukan; rujukan expected_source_doc tidak bisa diverifikasi",
      where([])
    );
  }

  const total = cases.length;
  if (total < TOTAL_MIN || total > TOTAL_MAX) {
    fail("distribution_total", "total kasus wajib " + TOTAL_MIN + "-" + TOTAL_MAX + " (dapat " + total + ")", where([]));
  }
  for (const category of CATEGORIES) {
    const count = counts[category];
    const [min, max] = CATEGORY_RANGE[category];
    const percentage = (count / total) * 100;
    const target = CATEGORY_TARGET_PP[category];
    const drift = Math.abs(percentage - target);
    if (count < min || count > max || drift > TOLERANCE_PP) {
      fail(
        "distribution_category",
        category + " wajib " + min + "-" + max + " kasus dan " + target + " pp +/- " + TOLERANCE_PP +
          " (dapat " + count + " = " + percentage.toFixed(2) + " pp)",
        where([])
      );
    }
  }

  return { file: sourcePath, total, categories: counts, manifest: manifestLabel };
}

/**
 * Mencari manifest fixture SOP: jalur eksplisit, lalu di samping berkas kasus, lalu
 * manifest bawaan repo. Mengembalikan null bila tidak ada — pemanggil wajib fail-closed
 * ketika kasus memuat expected_source_doc, bukan diam-diam melewati pemeriksaan.
 */
export function resolveManifest(explicitPath, sourcePath, options = {}) {
  const repoRoot = options.repoRoot ? resolve(options.repoRoot) : REPO_ROOT;
  const caseDir = dirname(resolve(sourcePath));
  const candidates = [];
  if (explicitPath) candidates.push(resolve(explicitPath));
  candidates.push(join(caseDir, "fixtures.yaml"));
  candidates.push(join(caseDir, "manifest.yaml"));
  candidates.push(join(repoRoot, "evals", "fixtures", "sop", "manifest.yaml"));
  for (const candidate of candidates) {
    if (existsSync(candidate)) return candidate;
  }
  return null;
}

function checkManifest(manifestPath, referencedDocs) {
  const manifestDir = dirname(manifestPath);
  const lineCounter = new LineCounter();
  const doc = parseDocument(readTextFile(manifestPath), { lineCounter, prettyErrors: false });
  if (doc.errors.length > 0) {
    fail("manifest_invalid", doc.errors[0].message, { file: manifestPath });
  }
  const raw = doc.toJS();
  const entries = Array.isArray(raw) ? raw : raw && Array.isArray(raw.documents) ? raw.documents : null;
  if (!entries) fail("manifest_invalid", "manifest wajib array dokumen atau {documents: []}", { file: manifestPath });
  const sopDir = raw && typeof raw.sop_dir === "string" ? raw.sop_dir : "sop";
  const baseDir = resolve(manifestDir, sopDir);
  const byBasename = new Map();
  for (const entry of entries) {
    if (!isObject(entry) || typeof entry.filename !== "string") {
      fail("manifest_invalid", "entri manifest wajib objek dengan filename", { file: manifestPath });
    }
    const name = basename(entry.filename);
    if (!byBasename.has(name)) byBasename.set(name, { versions: new Set(), files: [] });
    const bucket = byBasename.get(name);
    bucket.versions.add(entry.version);
    bucket.files.push(entry.filename);
  }
  for (const [name, versions] of referencedDocs) {
    const filePath = resolve(baseDir, name);
    const relative = relativePath(baseDir, filePath);
    if (relative.startsWith("..") || isAbsolute(name) || isAbsolute(relative)) {
      fail("manifest_traversal", "expected_source_doc keluar dari direktori SOP: " + name, { file: manifestPath });
    }
    if (name.includes("/") || name.includes("\\")) {
      fail(
        "source_doc_not_basename",
        "expected_source_doc wajib basename CitationHit.source_filename, bukan path: " + name,
        { file: manifestPath }
      );
    }
    const bucket = byBasename.get(name);
    if (!bucket) {
      fail("manifest_doc_missing", "expected_source_doc tidak ada di manifest: " + name, { file: manifestPath });
    }
    const declaredVersions = [...bucket.versions].filter((version) => Number.isInteger(version));
    for (const version of versions) {
      if (declaredVersions.length > 0 && !declaredVersions.includes(version)) {
        fail("manifest_version_missing", "versi " + version + " tidak ada di manifest untuk " + name, { file: manifestPath });
      }
    }
    for (const filename of bucket.files) {
      const fixturePath = resolve(baseDir, filename);
      if (!existsSync(fixturePath)) {
        fail("manifest_file_missing", "berkas SOP fixture tidak ada di disk: " + fixturePath, { file: manifestPath });
      }
      if (statSync(fixturePath).size > MAX_SOP_BYTES) {
        fail("manifest_size", "berkas SOP fixture melebihi " + MAX_SOP_BYTES + " byte: " + filename, { file: manifestPath });
      }
    }
  }
}

export function validateCasesFile(filePath, options = {}) {
  const resolved = resolve(filePath);
  if (!existsSync(resolved)) {
    fail("file_missing", "berkas kasus tidak ditemukan: " + resolved, { file: resolved });
  }
  return validateCasesText(readTextFile(resolved), {
    sourcePath: resolved,
    manifestPath: options.manifestPath,
    repoRoot: options.repoRoot
  });
}

export function main(argv, io = { out: console.log, err: console.error }) {
  let summary;
  try {
    const args = parseArgs(argv);
    summary = validateCasesFile(args.file ?? DEFAULT_CASES, { manifestPath: args.manifest });
  } catch (error) {
    if (error instanceof ValidationError) {
      io.err("FAIL " + error.toString());
      return 1;
    }
    throw error;
  }
  const categories = CATEGORIES.map((category) => category + ":" + summary.categories[category]).join(",");
  io.out("OK cases=" + summary.total + " categories={" + categories + "} manifest=" + summary.manifest);
  return 0;
}

if (process.argv[1] && import.meta.url === pathToFileURL(resolve(process.argv[1])).href) {
  process.exitCode = main(process.argv.slice(2));
}
