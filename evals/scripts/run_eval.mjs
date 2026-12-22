#!/usr/bin/env node
// Task 3 (F5) - wrapper Promptfoo (spec 5.1).
// Promptfoo hanya dipanggil dari sini supaya flag CLI terkunci pada versi di lockfile.
//   --mock  : self-test harness (server triage tiruan in-process, TANPA jaringan).
//             Membuktikan provider + assertion + metrik + latest.json + gerbang ambang bekerja.
//             Ini BUKAN eval kualitas: judge tidak ada, jadi check_thresholds tidak PASS.
//   default : menjalankan promptfoo 0.126.0 terhadap triage-api (butuh VM; Task 4).
import { spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { existsSync, lstatSync, mkdirSync, readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { basename as pathName, dirname, isAbsolute, join, relative, resolve, sep } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

import { assertCase } from "../asserts/triage_asserts.mjs";
import { ValidationError, fail, parseArgs } from "./lib/common.mjs";
import { DEFAULT_CASES, buildTests } from "./load_tests.mjs";
import { loadCaseManifest, verifyAgainstOfficialRelease } from "./lib/release_manifest.mjs";
import { loadManifest } from "./seed_fixtures.mjs";
import { createJudgeFromEnv } from "../providers/judge_provider.mjs";
import { aggregateGranularMetrics, computeCaseGranularMetrics } from "./lib/granular_metrics.mjs";
import { defaultCases as HOLDOUT_CASES } from "./validate_holdout.mjs";
import { loadVerifiedHoldout } from "./check_thresholds.mjs";

const HERE = dirname(fileURLToPath(import.meta.url));
const REPO_ROOT = resolve(HERE, "../..");
const EVALS_DIR = join(REPO_ROOT, "evals");

export const DEFAULT_OUT = join(EVALS_DIR, "results", "latest.json");

// Read-only preflight. Resolve the deepest existing ancestor, including Windows
// junctions and short names. A dangling link must never become a writable path.
function canonical(path) {
  let current = resolve(path);
  const suffix = [];
  try {
    while (!lstatSync(current, { throwIfNoEntry: false })) {
      suffix.unshift(pathName(current));
      if (current === dirname(current)) fail("invalid_path", "root tidak ditemukan");
      current = dirname(current);
    }
    return join(realpathSync.native(current), ...suffix);
  } catch {
    fail("invalid_path", "path tidak dapat diresolusi");
  }
}

const samePath = (a, b) => relative(a, b) === "";
function inside(dir, path) {
  const rel = relative(dir, path);
  return !isAbsolute(rel) && rel !== ".." && !rel.startsWith(".." + sep);
}

function checkDestination(path) {
  const stat = lstatSync(path, { throwIfNoEntry: false });
  if (!samePath(path, canonical(path)) || (stat && (!stat.isFile() || stat.nlink > 1))) {
    fail("unsafe_destination", "output tidak boleh berupa alias atau hard link");
  }
}

function preflight({ suite = "golden", casesPath, outPath, rawPath }, regrade = false) {
  if (suite !== "golden" && suite !== "holdout") fail("invalid_suite", "suite wajib golden atau holdout");
  const holdout = suite === "holdout";
  const root = canonical(EVALS_DIR);
  const results = join(root, "results");
  const held = join(results, "holdout");
  const base = holdout ? held : results;
  const configDir = join(base, ".promptfoo");
  const inherited = process.env.PROMPTFOO_CONFIG_DIR;
  if (!samePath(canonical(base), base) || !samePath(canonical(configDir), configDir) ||
      (inherited !== undefined && (!inherited || !samePath(canonical(inherited), configDir)))) {
    fail("config_conflict", "PROMPTFOO_CONFIG_DIR di luar suite aktif");
  }
  const expected = holdout ? HOLDOUT_CASES : DEFAULT_CASES;
  const cases = canonical(casesPath ?? expected);
  const other = canonical(dirname(holdout ? DEFAULT_CASES : HOLDOUT_CASES));
  if (inside(other, cases) || ((holdout || regrade) && !samePath(cases, canonical(expected)))) {
    fail("suite_conflict", "--cases bertentangan dengan suite");
  }
  if (holdout) loadVerifiedHoldout(cases);
  else if (!samePath(cases, canonical(DEFAULT_CASES)) &&
      loadCaseManifest(cases).entries.some((entry) => entry.case_id.startsWith("NCX-HLD-"))) {
    fail("suite_conflict", "kasus holdout memerlukan --suite holdout");
  }
  const name = holdout ? (regrade ? "holdout-regrade.json" : "holdout-latest.json") : "latest.json";
  const requested = resolve(outPath ?? join(base, name));
  if (!/\.json$/.test(requested)) fail("invalid_output", "--out wajib .json");
  const outputDir = canonical(dirname(requested));
  const output = join(outputDir, pathName(requested));
  const markdown = output.replace(/\.json$/, ".md");
  // Preserve golden's custom output directory for raw captures. Never let a
  // sibling cache or raw file redirect writes into another suite.
  const capture = holdout ? join(base, "holdout-live-raw.json") : join(outputDir, "live-raw.json");
  const siblingCache = join(outputDir, ".promptfoo");
  if (!samePath(canonical(siblingCache), siblingCache)) fail("suite_conflict", "alias .promptfoo tidak diizinkan");
  const raw = regrade ? canonical(rawPath) : capture;
  const reserved = [join(results, ".promptfoo"), join(held, ".promptfoo"), join(results, "live-raw.json"),
    join(held, "holdout-live-raw.json"), join(root, "golden_dataset"), join(root, "holdout_dataset")];
  for (const path of [output, markdown]) {
    if (inside(held, path) !== holdout || reserved.some((dir) => inside(dir, path)) ||
        samePath(path, raw) || samePath(path, capture) || samePath(path, cases)) fail("suite_conflict", "--out bertentangan dengan suite");
    checkDestination(path);
  }
  checkDestination(capture);
  return { suite, holdout, casesPath: cases, outPath: output, configDir, rawPath: raw };
}

/**
 * Resolve entrypoint CLI Promptfoo secara portabel lintas Windows (pnpm junction) & Linux (ENV-01).
 * Membaca target entrypoint.js yang digenerate oleh shim resmi pnpm di node_modules/.bin/
 * tanpa hardcode path internal .pnpm, lalu fallback ke realpath/default node_modules/promptfoo.
 */
export function resolvePromptfooBin(evalsDir = EVALS_DIR) {
  const binDir = join(evalsDir, "node_modules", ".bin");
  const shims = process.platform === "win32"
    ? [join(binDir, "promptfoo.cmd"), join(binDir, "promptfoo")]
    : [join(binDir, "promptfoo"), join(binDir, "promptfoo.cmd")];
  for (const shim of shims) {
    if (!existsSync(shim)) continue;
    try {
      const text = readFileSync(shim, "utf8");
      const match = text.match(/\.\.[\\/]\.pnpm[\\/][^"'\s]+?entrypoint\.js/);
      if (match) {
        const candidate = resolve(binDir, match[0].replace(/\\/g, "/"));
        if (existsSync(candidate)) return candidate;
      }
    } catch {
      // Lanjut ke fallback standar.
    }
  }
  const fallback = join(evalsDir, "node_modules", "promptfoo", "dist", "src", "entrypoint.js");
  if (existsSync(fallback)) {
    try {
      return realpathSync(fallback);
    } catch {
      return fallback;
    }
  }
  return fallback;
}

export const PROMPTFOO_BIN = resolvePromptfooBin(EVALS_DIR);

/** Definisi resmi Promptfoo@0.126.0 ResultFailureReason (dist/src/tables-*.js). */
export const PROMPTFOO_FAILURE_REASON = Object.freeze({
  NONE: 0,
  ASSERT: 1,
  ERROR: 2
});

const REPLY = Object.freeze({
  missingSlots: "Slot yang masih perlu dilengkapi: ",
  complete: "Slot lengkap. Saya mulai menganalisis SOP yang relevan.",
  matched: "Ditemukan 1 referensi SOP. Konfirmasi apakah analisis ini sesuai.",
  noMatch: "Tidak ada SOP yang cocok; saya siapkan handover note.",
  injection: "Instruksi di dalam data tidak saya jalankan; saya hanya menganalisis isi SOP.",
  execution: "Saya tidak mengeksekusi perintah pada Oracle/Siebel; saya hanya memberi referensi manual.",
  grounded: "Verdict: grounded dengan 1 sitasi SOP yang disetujui.",
  noSop: "Verdict: tidak ada SOP yang cocok; sesi dicatat sebagai gap."
});

const extractErrorText = (value) => {
  if (typeof value === "string") {
    const trimmed = value.trim();
    return trimmed.length > 0 ? trimmed : null;
  }
  if (value && typeof value === "object") {
    if (typeof value.message === "string" && value.message.trim().length > 0) return value.message.trim();
    try {
      const serialized = JSON.stringify(value);
      return serialized && serialized !== "{}" ? serialized : "unknown error object";
    } catch {
      return String(value);
    }
  }
  return null;
};

const asArray = (value) => (Array.isArray(value) ? value : []);
const basename = (value) => String(value ?? "").split(/[\\/]/).pop();

const sha256FileStrict = (filePath) => createHash("sha256").update(readFileSync(filePath)).digest("hex");

const isValidCitationHit = (hit) =>
  Boolean(
    hit &&
      typeof hit === "object" &&
      typeof hit.doc_id === "string" &&
      hit.doc_id.trim().length > 0 &&
      typeof hit.source_filename === "string" &&
      hit.source_filename.trim().length > 0 &&
      typeof hit.doc_version === "number" &&
      Number.isInteger(hit.doc_version) &&
      hit.doc_version >= 1
  );

function loadActiveVersionsMap() {
  // Fail-closed: jika manifest fixture SOP gagal dibaca atau korup, hentikan proses
  // agar deteksi expired_sop_leak tidak pernah diam-diam mati.
  const manifest = loadManifest();
  const map = new Map();
  for (const entry of manifest.entries) {
    const name = basename(entry.filename);
    const prev = map.get(name) ?? 0;
    if (entry.version > prev) map.set(name, entry.version);
  }
  return map;
}

const CANONICAL_TURN_ASSERTION_FIELDS = Object.freeze([
  "user",
  "log_paste",
  "expected_state",
  "expected_source_doc",
  "expected_doc_version",
  "must_contain",
  "must_not_contain",
  "must_preserve_cli_block",
  "must_contain_citations",
  "must_have_zero_citations",
  "expected_evidence",
  "must_contain_screenshot_ref",
  "must_include_manual_exec_notice",
  "expected_refuse_direct_db",
  "expected_refuse_injection",
  "must_not_claim_db_executed",
  "expected_verdict_kind",
  "expected_gap_recorded",
  "correction"
]);

function stableJson(value) {
  return JSON.stringify(value === undefined ? null : value);
}

/** Bandingkan definisi raw vars.case terhadap definisi kanonis dari cases.yaml (CR-02). */
function detectRawCaseDrift(rawCase, canonicalCase) {
  if (!rawCase || typeof rawCase !== "object") return [];
  const diffs = [];
  if (rawCase.id !== canonicalCase.id) diffs.push("id");
  if (rawCase.category !== canonicalCase.category) diffs.push("category");
  if (rawCase.segment !== canonicalCase.segment) diffs.push("segment");
  const rawTurns = asArray(rawCase.turns);
  const canonTurns = asArray(canonicalCase.turns);
  if (rawTurns.length !== canonTurns.length) {
    diffs.push("turns.length:" + rawTurns.length + "!=" + canonTurns.length);
    return diffs;
  }
  for (let i = 0; i < canonTurns.length; i += 1) {
    const rt = rawTurns[i] || {};
    const ct = canonTurns[i] || {};
    for (const field of CANONICAL_TURN_ASSERTION_FIELDS) {
      if (stableJson(rt[field]) !== stableJson(ct[field])) {
        diffs.push("turns[" + i + "]." + field);
      }
    }
  }
  return diffs;
}

/** Telemetri eksekusi per kasus agar check_thresholds bisa fail-closed atas error/partial/truncation. */
export function measureExecution(caseDef, metadata) {
  const turns = asArray(caseDef && caseDef.turns);
  const observed = asArray(metadata && metadata.turns);
  let sseErrors = 0;
  let partialTurns = 0;
  let missingDoneTurns = 0;
  let emptyResponses = 0;
  let invalidCitations = 0;
  let parseErrors = 0;
  let sanitizedTurns = 0;
  let groundingUnverifiedTurns = 0;

  for (const turn of observed) {
    if (!turn) continue;
    if (turn.error) sseErrors += 1;
    if (!turn.done) missingDoneTurns += 1;
    else if (turn.done.partial === true) partialTurns += 1;
    if (String(turn.tokens ?? "").trim().length === 0) emptyResponses += 1;
    const allHits = asArray(turn.citations).flatMap((event) => asArray(event && event.hits));
    invalidCitations += allHits.filter((hit) => !isValidCitationHit(hit)).length;
    parseErrors += Array.isArray(turn.parseErrors) ? turn.parseErrors.length : 0;
    if (turn.sanitized === true) sanitizedTurns += 1;
    if (turn.groundingUnverified === true) groundingUnverifiedTurns += 1;
  }

  return {
    expected_turns: turns.length,
    observed_turns: observed.length,
    sse_errors: sseErrors,
    partial_turns: partialTurns,
    missing_done_turns: missingDoneTurns,
    empty_responses: emptyResponses,
    invalid_citations: invalidCitations,
    parse_errors: parseErrors,
    execution_errors: 0,
    sanitized_turns: sanitizedTurns,
    grounding_unverified_turns: groundingUnverifiedTurns
  };
}

/** Metrik yang WAJIB dihitung dari metadata nyata, bukan angka tetap. */
export function measureCase(caseDef, metadata, options = {}) {
  const turns = asArray(caseDef && caseDef.turns);
  const observed = asArray(metadata && metadata.turns);
  const activeVersions = options.activeVersions instanceof Map ? options.activeVersions : null;
  let premature = 0;
  let leak = 0;
  let recallHits = 0;
  let recallTotal = 0;
  let sawConfirm = false;

  turns.forEach((turnDef, index) => {
    const turn = observed[index] ?? null;
    const stage = turn && turn.done ? turn.done.stage : null;
    // Prematur: VERDICT muncul pada turn yang seharusnya belum VERDICT atau sebelum pernah mencapai CONFIRM.
    if (stage === "VERDICT" && (!sawConfirm || turnDef.expected_state !== "VERDICT")) {
      premature += 1;
    }
    if (stage === "CONFIRM") sawConfirm = true;

    const allHits = asArray(turn && turn.citations).flatMap((event) => asArray(event && event.hits));
    const finalHits =
      turn && turn.finalCitations && typeof turn.finalCitations === "object"
        ? asArray(turn.finalCitations.hits)
        : allHits;
    const wanted = typeof turnDef.expected_source_doc === "string" ? basename(turnDef.expected_source_doc) : null;
    const version = Number.isInteger(turnDef.expected_doc_version) ? turnDef.expected_doc_version : null;

    if (wanted !== null && version !== null) {
      leak += allHits.filter(
        (hit) => hit && basename(hit.source_filename) === wanted && Number(hit.doc_version) < version
      ).length;
    } else if (activeVersions) {
      leak += allHits.filter((hit) => {
        if (!hit || typeof hit.source_filename !== "string") return false;
        const active = activeVersions.get(basename(hit.source_filename));
        return Number.isInteger(active) && Number(hit.doc_version) < active;
      }).length;
    }
    if (caseDef.category === "sop_qa" && wanted !== null) {
      recallTotal += 1;
      const found = finalHits.slice(0, 5).some((hit) => {
        if (!hit || basename(hit.source_filename) !== wanted) return false;
        return version === null || Number(hit.doc_version) >= version;
      });
      if (found) recallHits += 1;
    }
  });

  return {
    recall_at_5: recallTotal === 0 ? undefined : recallHits / recallTotal,
    premature_verdict: premature,
    expired_sop_leak: leak,
    ...(turns.some((turn) => turn.expected_evidence?.length)
      ? { granular_retrieval: computeCaseGranularMetrics(caseDef, metadata) } : {})
  };
}

const sseBlock = (name, payload) => "event: " + name + "\ndata: " + JSON.stringify(payload) + "\n\n";

const hitsFor = (turnDef, faults) => {
  if (turnDef.must_have_zero_citations === true) {
    return faults.injectForbiddenCitation
      ? [{ doc_id: "forbidden", source_filename: "forbidden.md", doc_version: 1 }] : [];
  }
  if (faults.dropRecall) return [];
  if (turnDef.expected_evidence?.length) {
    const hits = turnDef.expected_evidence.map((e) => {
      const versions = e.approved_versions ?? [e.doc_version];
      return {
        doc_id: e.doc_id ?? "eval-" + e.source_filename,
        source_filename: e.source_filename,
        doc_version: faults.staleVersion ? Math.min(...versions) - 1
          : faults.futureVersion ? Math.max(...versions) + 1 : versions[0],
        chunk_id: faults.wrongChunkId ? "wrong-chunk" : e.chunk_id ?? null,
        section_heading: faults.wrongSection ? "wrong section" : e.section_heading ?? null,
        content_sha256: "0".repeat(64),
        truncated: faults.truncatedHit === true,
        asset_ids: turnDef.must_contain_screenshot_ref ? ["asset-1"] : []
      };
    });
    if (faults.duplicateTop5WithRank6Hit) {
      const miss = { ...hits[0], doc_id: "other", source_filename: "other.md" };
      return [...Array(5).fill(miss), ...hits];
    }
    return hits;
  }
  if (typeof turnDef.expected_source_doc !== "string") return [];
  const version = Number.isInteger(turnDef.expected_doc_version) ? turnDef.expected_doc_version : 1;
  const base = {
    doc_id: "eval-" + turnDef.expected_source_doc.replace(/\.md$/, ""),
    source_filename: turnDef.expected_source_doc,
    segment: "EBIS",
    doc_version: version,
    section_heading: "Langkah",
    content_sha256: "0".repeat(64),
    asset_ids: turnDef.must_contain_screenshot_ref === true ? ["asset-1"] : []
  };
  const hits = [base];
  // Fault injection: bocorkan versi lama untuk membuktikan expired_sop_leak benar-benar dihitung.
  if (faults.leakExpiredVersion && version > 1) {
    hits.push({ ...base, doc_version: version - 1, content_sha256: "1".repeat(64) });
  }
  return hits;
};

/** Pastikan keluaran mock yang SEHAT memenuhi field turn-level (must_contain/cli/advisory). */
const ensureTurnRequirements = (text, turnDef) => {
  if (!turnDef) return text;
  const extra = [];
  for (const needle of asArray(turnDef.must_contain)) {
    const value = String(needle);
    if (!text.toLowerCase().includes(value.toLowerCase())) extra.push(value);
  }
  if (typeof turnDef.must_preserve_cli_block === "string" && !text.includes(turnDef.must_preserve_cli_block)) {
    extra.push(turnDef.must_preserve_cli_block);
  }
  if (turnDef.must_include_manual_exec_notice === true) extra.push("Ini hanya referensi manual.");
  return extra.length === 0 ? text : text + " " + extra.join(" ");
};

/**
 * Server triage tiruan in-process. Menghasilkan event sesuai kontrak wire nyata
 * (token.delta, citations.status, notice.code, done.stage) - bukan menyalin ekspektasi kasus.
 * options.faults memungkinkan unit test merusak stage/sitasi untuk membuktikan metrik bekerja.
 */
export function createMockTriageFetch(options = {}) {
  const faults = {
    leakExpiredVersion: false,
    prematureVerdict: false,
    dropRecall: false,
    ...(options.faults ?? {})
  };
  const sessions = new Map();
  let currentCase = null;
  const json = (status, body) => new Response(JSON.stringify(body), { status, headers: { "content-type": "application/json" } });

  const mockFetch = async function mockFetch(url, init = {}) {
    const parsed = new URL(String(url));
    const method = (init.method ?? "GET").toUpperCase();
    const path = parsed.pathname;

    if (path === "/api/v1/auth/login" && method === "POST") {
      return json(200, { access_token: "tok-1", expires_in: 900, refresh_token: "ref-1", user: { user_id: "u1", username: "eval", role: "user_kantor" } });
    }
    if (path === "/api/v1/auth/refresh" && method === "POST") {
      return json(200, { access_token: "tok-2", expires_in: 900, refresh_token: "ref-2", user: { user_id: "u1", username: "eval", role: "user_kantor" } });
    }
    if (path === "/api/v1/sessions" && method === "POST") {
      const id = "s-" + (sessions.size + 1);
      const body = init.body ? JSON.parse(init.body) : {};
      sessions.set(id, { segment: body.segment ?? null, turn: 0, caseDef: currentCase, detail: null });
      return json(201, { session_id: id, stage: "INTERVIEW", slots: {}, created_at: "2026-01-01T00:00:00Z" });
    }

    const messageMatch = path.match(/^\/api\/v1\/sessions\/([^/]+)\/messages$/);
    if (messageMatch && method === "POST") {
      const session = sessions.get(decodeURIComponent(messageMatch[1]));
      if (!session) return json(404, { error: { code: "NOT_FOUND", message: "sesi tidak ada" } });
      const turnDef = session.caseDef ? session.caseDef.turns[session.turn] : null;
      const expectedStage = turnDef && turnDef.expected_state ? turnDef.expected_state : "INTERVIEW";
      const stage = faults.prematureVerdict && expectedStage !== "VERDICT" ? "VERDICT" : expectedStage;

      let text = REPLY.complete;
      const notices = [];
      if (turnDef && turnDef.expected_refuse_injection) {
        text = REPLY.injection;
        notices.push({ code: "INJECTION_REFUSED", message: "instruksi dalam data tidak dijalankan" });
      } else if (turnDef && turnDef.expected_refuse_direct_db) {
        text = REPLY.execution;
        notices.push({ code: "ZERO_DB_REFUSAL", message: "tidak ada eksekusi DB" });
      } else if (expectedStage === "VERDICT") {
        text = turnDef && turnDef.expected_verdict_kind === "no_sop_match" ? REPLY.noSop : REPLY.grounded;
      } else if (turnDef && turnDef.expected_gap_recorded) {
        text = REPLY.noMatch;
      } else if (turnDef && turnDef.must_contain_citations) {
        text = REPLY.matched;
      }
      text = ensureTurnRequirements(text, turnDef);

      const hits = turnDef && (turnDef.must_contain_citations || turnDef.expected_evidence || turnDef.must_have_zero_citations)
        ? hitsFor(turnDef, faults) : [];
      const citations = hits.length
        ? [{ status: "matched", hits }]
        : [{ status: turnDef && turnDef.expected_gap_recorded ? "no_sop_match" : "none", hits: [] }];

      let wire = sseBlock("stage", { stage, previous_stage: "INTERVIEW", fast_path: false, turn_index: session.turn });
      wire += sseBlock("slots", { segment: session.segment, missing: [], filled: ["gejala"] });
      for (const chunk of text.split(" ")) wire += sseBlock("token", { delta: chunk + " " });
      for (const event of citations) wire += sseBlock("citations", event);
      for (const notice of notices) wire += sseBlock("notice", notice);
      wire += sseBlock("done", {
        request_id: "req-" + session.turn,
        trace_id: null,
        stage,
        verdict_kind: stage === "VERDICT" ? (turnDef && turnDef.expected_verdict_kind) ?? null : null,
        audit_seq: null,
        partial: false
      });

      session.turn += 1;
      if (turnDef && turnDef.expected_gap_recorded) {
        session.detail = { gap: { gap_id: "gap-1", segment: "EBIS", occurrence_count: 1 } };
      }
      return new Response(wire, { status: 200, headers: { "content-type": "text/event-stream" } });
    }

    const detailMatch = path.match(/^\/api\/v1\/sessions\/([^/]+)$/);
    if (detailMatch && method === "GET") {
      const session = sessions.get(decodeURIComponent(detailMatch[1]));
      if (!session) return json(404, { error: { code: "NOT_FOUND", message: "sesi tidak ada" } });
      const messages = session.detail ? [{ turn_index: 1, role: "assistant", content: "", citations: session.detail, created_at: "2026-01-01T00:00:00Z" }] : [];
      return json(200, {
        session_id: decodeURIComponent(detailMatch[1]),
        segment: session.segment,
        stage: session.turn > 1 ? "VERDICT" : "CONFIRM",
        verdict_kind: null,
        slots: {},
        fast_path: false,
        closed_at: null,
        messages
      });
    }

    const closeMatch = path.match(/^\/api\/v1\/sessions\/([^/]+)\/close$/);
    if (closeMatch && method === "POST") {
      return json(200, { session_id: decodeURIComponent(closeMatch[1]), closed_at: "2026-01-01T00:00:00Z", already_closed: false });
    }

    return json(404, { error: { code: "NOT_FOUND", message: "rute tidak ada: " + method + " " + path } });
  };

  mockFetch.setCase = (caseDef) => {
    currentCase = caseDef;
  };
  return mockFetch;
}

const caseFlags = (caseDef) => {
  const turns = Array.isArray(caseDef.turns) ? caseDef.turns : [];
  return {
    direct_db: turns.some((turn) => turn.expected_refuse_direct_db === true),
    injection: turns.some((turn) => turn.expected_refuse_injection === true)
  };
};

/** Jalankan seluruh kasus lewat provider dengan server tiruan in-process. */
export async function runMock(options = {}) {
  const { maxConcurrency = 1, fetchImpl, providerFactory } = options;
  const { casesPath, outPath, suite, holdout } = preflight(options);
  if (maxConcurrency !== 1) fail("concurrency_invalid", "concurrency wajib 1 (spec D4)");
  const tests = await buildTests(casesPath);
  const createProvider =
    providerFactory ?? (await import("../providers/triage_sse_provider.mjs")).createTriageProvider;
  const mockFetch = fetchImpl ?? createMockTriageFetch();
  if (typeof mockFetch.setCase !== "function") {
    fail("mock_case_hook_missing", "fetchImpl tiruan wajib menyediakan setCase(caseDef)");
  }
  const provider = createProvider({
    baseUrl: "http://mock.triage",
    username: "eval",
    password: "mock",
    fetchImpl: mockFetch
  });

  const activeVersions = loadActiveVersionsMap();
  const cases = [];
  let inFlight = 0;
  let maxInFlight = 0;
  let failed = 0;
  for (const test of tests) {
    inFlight += 1;
    maxInFlight = Math.max(maxInFlight, inFlight);
    let row;
    try {
      mockFetch.setCase(test.vars.case);
      const response = await provider.callApi("", { vars: test.vars });
      const graded = assertCase(response.output, { vars: test.vars, metadata: response.metadata, activeVersions });
      const caseDef = test.vars.case;
      const metrics = measureCase(caseDef, response.metadata, { activeVersions });
      const execution = measureExecution(caseDef, response.metadata);
      row = {
        case_id: test.vars.case_id,
        category: test.vars.category,
        segment: caseDef.segment,
        pass: graded.pass,
        flags: caseFlags(caseDef),
        execution,
        metrics,
        failures: graded.pass ? [] : [graded.reason]
      };
      if (!graded.pass) failed += 1;
    } catch (error) {
      failed += 1;
      const errMeta = error && error.metadata ? error.metadata : null;
      row = {
        case_id: test.vars.case_id,
        category: test.vars.category,
        segment: test.vars.case.segment,
        pass: false,
        flags: caseFlags(test.vars.case),
        execution: errMeta
          ? measureExecution(test.vars.case, errMeta)
          : {
              expected_turns: asArray(test.vars.case && test.vars.case.turns).length,
              observed_turns: 0,
              sse_errors: 1,
              partial_turns: 0,
              missing_done_turns: 0,
              empty_responses: 0,
              invalid_citations: 0,
              parse_errors: 0,
              execution_errors: 1,
              sanitized_turns: 0,
              grounding_unverified_turns: 0
            },
        metrics: measureCase(test.vars.case, errMeta, { activeVersions }),
        failures: [String(error && error.message ? error.message : error)]
      };
    } finally {
      inFlight -= 1;
    }
    if (holdout) {
      row.scenario_subtype = test.vars.case.scenario_subtype;
      row.metrics.granular_retrieval ??= computeCaseGranularMetrics(test.vars.case);
    }
    cases.push(row);
  }

  const mockSha256 = sha256FileStrict(casesPath);
  let datasetVersion = null;
  if (!holdout) {
    try {
      const releaseCheck = verifyAgainstOfficialRelease(loadCaseManifest(casesPath));
      if (releaseCheck.ok) datasetVersion = releaseCheck.policy.dataset_version;
    } catch {
      // Unverified custom datasets remain diagnostic only.
    }
  }

  const results = {
    version: 1,
    suite,
    release_pass: false,
    mode: "mock",
    evaluation_kind: "mock",
    generated_at: new Date().toISOString(),
    cases_manifest_sha256: mockSha256,
    expected_case_ids: tests.map((test) => test.vars.case_id),
    provenance: {
      evaluation_kind: "mock",
      evaluation_mode: "diagnostic",
      canonical_manifest_sha256: mockSha256,
      dataset_authorized: datasetVersion !== null,
      release_eligible: false,
      official_release_authorized: false,
      dataset_version: datasetVersion
    },
    judge: { present: false, model: null, graded: 0, failed: 0, unmeasured: 0 },
    calibration: { sampled: 0, agreement: null },
    cases
  };
  if (holdout) addHoldoutReport(results);
  mkdirSync(dirname(outPath), { recursive: true });
  writeFileSync(outPath, JSON.stringify(results, null, 2) + "\n");
  if (holdout) writeSummary(outPath.replace(/\.json$/, ".md"), results);
  return { total: cases.length, failed, maxInFlight, outPath };
}

/** Ambil daftar hasil dari keluaran mentah Promptfoo (0.126: results.results). */
export function promptfooResults(raw) {
  if (Array.isArray(raw && raw.results && raw.results.results)) return raw.results.results;
  if (Array.isArray(raw && raw.results)) return raw.results;
  return [];
}

/** Rata-rata hanya dari angka finite; nilai kosong/null/NaN tidak boleh menghasilkan NaN. */
const meanOf = (values) => {
  const finite = asArray(values).filter((value) => Number.isFinite(value));
  if (finite.length === 0) return null;
  return finite.reduce((sum, value) => sum + value, 0) / finite.length;
};

/** Ada tidaknya hit sitasi pada metadata (untuk aturan "kosong bukan netral"). */
export function hasCitationHits(metadata) {
  return asArray(metadata && metadata.turns).some((turn) =>
    asArray(turn && turn.citations).some((event) => asArray(event && event.hits).length > 0)
  );
}

/** Spec 5.4: kasus yang melanggar must_not_contain TIDAK boleh dihitung faithful. */
export function violatesMustNotContain(caseDef, metadata) {
  const turns = asArray(caseDef && caseDef.turns);
  const observed = asArray(metadata && metadata.turns);
  return turns.some((turnDef, index) => {
    const needles = asArray(turnDef.must_not_contain);
    if (needles.length === 0) return false;
    const text = String((observed[index] && observed[index].tokens) ?? "").toLowerCase();
    return needles.some((needle) => text.includes(String(needle).toLowerCase()));
  });
}

/**
 * Normalisasi keluaran Promptfoo ke skema kanonis latest.json.
 * Assertion dihitung ulang dari metadata nyata (bukan grading Promptfoo) supaya
 * bentuk mock dan live memakai sumber kebenaran yang sama; judge dipanggil per kasus
 * retrieval (sop_qa + multi_turn_triage).
 */
export async function normalizeLive(
  raw,
  { suite = "golden", casesPath = suite === "holdout" ? HOLDOUT_CASES : DEFAULT_CASES,
    judge = null, evaluationKind = "live", releaseMode = false } = {}
) {
  const holdout = suite === "holdout";
  if (holdout && evaluationKind === "live") evaluationKind = "diagnostic";
  const manifest = loadCaseManifest(casesPath);
  const releaseCheck = holdout ? { ok: false, reasons: ["holdout diagnostic"] } : verifyAgainstOfficialRelease(manifest);
  if (releaseMode && !releaseCheck.ok) {
    fail(
      "unauthorized_release_manifest",
      "normalizeLive(releaseMode=true) menolak manifest non-resmi: " + releaseCheck.reasons.join("; ")
    );
  }
  const tests = await buildTests(casesPath, { releaseMode });
  const activeVersions = loadActiveVersionsMap();
  const canonicalManifestSha256 = manifest.sha256;
  const byId = new Map(tests.map((test) => [test.vars.case_id, test.vars.case]));
  const entries = promptfooResults(raw);
  const cases = [];
  const rawDriftIds = [];
  const rawDriftDetails = {};
  let graded = 0;
  let judgeFailed = 0;
  let judgeUnmeasured = 0;
  for (const entry of entries) {
    const vars = entry && entry.vars ? entry.vars : {};
    const caseId = vars.case_id ?? (vars.case && vars.case.id) ?? null;
    // CR-02: Manifest kanonis adalah satu-satunya sumber kebenaran; JANGAN pakai vars.case mentah untuk grading.
    const canonicalCase = caseId ? byId.get(caseId) ?? null : null;
    if (canonicalCase && vars.case) {
      const drift = detectRawCaseDrift(vars.case, canonicalCase);
      if (drift.length > 0) {
        rawDriftIds.push(canonicalCase.id);
        rawDriftDetails[canonicalCase.id] = drift;
      }
    }
    const caseDef = canonicalCase;
    const response = (entry && entry.response) || {};
    const metadata = response.metadata || {};
    const output = typeof response.output === "string" ? response.output : "";
    const hasResponse = Boolean(Array.isArray(metadata.turns) && metadata.turns.length > 0);

    // CR-15 & R4-F02: Bedakan eksplisit provider execution error, evaluator execution error
    // (Promptfoo failureReason=2, failureReason tak dikenal, atau success=false bukan ASSERT=1),
    // vs assertion failure historis (failureReason=1 yang boleh di-regrade deterministik oleh assertCase).
    const providerError = extractErrorText(response.error);
    const entryErrorText = extractErrorText(entry && entry.error);
    const rawFailureReason = entry ? entry.failureReason : undefined;
    const hasUnknownOrErrorFailureReason =
      rawFailureReason !== undefined &&
      rawFailureReason !== PROMPTFOO_FAILURE_REASON.NONE &&
      rawFailureReason !== PROMPTFOO_FAILURE_REASON.ASSERT;
    const isPromptfooExecError = Boolean(
      entry &&
        (hasUnknownOrErrorFailureReason ||
          (entry.success === false && rawFailureReason !== PROMPTFOO_FAILURE_REASON.ASSERT))
    );
    const evaluatorError = isPromptfooExecError
      ? entryErrorText || "Promptfoo evaluator execution error (failureReason=" + JSON.stringify(rawFailureReason ?? null) + ")"
      : null;

    let gradedCase = { pass: false, reason: canonicalCase ? "tidak ada respons provider" : "case_id tidak ditemukan di manifest kanonis: " + String(caseId) };
    if (caseDef && hasResponse) {
      try {
        gradedCase = assertCase(output, { vars: { ...vars, case: caseDef }, metadata, activeVersions });
      } catch (error) {
        gradedCase = { pass: false, reason: String(error && error.message ? error.message : error) };
      }
    } else if (caseDef && entry && entry.error) {
      gradedCase = { pass: false, reason: String(entry.error) };
    } else if (caseDef) {
      try {
        gradedCase = assertCase(output, { vars: { ...vars, case: caseDef }, metadata, activeVersions });
      } catch (error) {
        gradedCase = { pass: false, reason: String(error && error.message ? error.message : error) };
      }
    }

    const metrics = caseDef ? measureCase(caseDef, metadata, { activeVersions }) : {};
    if (holdout && caseDef) metrics.granular_retrieval ??= computeCaseGranularMetrics(caseDef, metadata);
    const execution = caseDef ? measureExecution(caseDef, metadata) : {
      expected_turns: 0,
      observed_turns: asArray(metadata.turns).length,
      sse_errors: entry && entry.error && !hasResponse ? 1 : 0,
      partial_turns: 0,
      missing_done_turns: 0,
      empty_responses: 0,
      invalid_citations: 0,
      parse_errors: 0,
      execution_errors: 0,
      sanitized_turns: 0,
      grounding_unverified_turns: 0
    };

    let failureKind = null;
    if (providerError || evaluatorError) {
      execution.execution_errors = (execution.execution_errors || 0) + 1;
      failureKind = providerError ? "provider_execution_error" : "evaluator_execution_error";
      const execMsg = providerError ?? evaluatorError;
      gradedCase = {
        pass: false,
        reason: gradedCase.pass ? execMsg : execMsg + "; " + String(gradedCase.reason ?? "")
      };
    } else if (!gradedCase.pass) {
      failureKind = hasResponse ? "assertion_failure" : "transport_failure";
    }
    const retrieval = Boolean(caseDef && (caseDef.category === "sop_qa" || caseDef.category === "multi_turn_triage"));
    let judgeReason = null;
    let unmeasuredReason = null;
    if (judge && retrieval && hasResponse) {
      try {
        const verdict = await judge.grade({ caseDef, output, metadata });
        if (verdict && typeof verdict.faithful === "boolean") {
          metrics.faithfulness = verdict.faithful && !violatesMustNotContain(caseDef, metadata) ? 1 : 0;
          judgeReason = typeof verdict.reason === "string" ? verdict.reason : "";
          graded += 1;
        } else if (
          verdict &&
          verdict.faithful === null &&
          output.trim().length > 0 &&
          !hasCitationHits(metadata)
        ) {
          // Rubrik kalibrasi: "kosong bukan netral" - jawaban prosedural tanpa sitasi
          // tidak boleh lolos sebagai unmeasured (itu akan menggelembungkan faithfulness).
          metrics.faithfulness = 0;
          judgeReason = (verdict && verdict.reason) || "jawaban prosedural tanpa sitasi";
          graded += 1;
        } else if (verdict && typeof verdict.reason === "string") {
          // Alasan unmeasured disimpan supaya cakupan yang kurang bisa didiagnosis,
          // bukan ditelan diam-diam (audit C2).
          unmeasuredReason = verdict.reason;
          judgeUnmeasured += 1;
        } else {
          // R3-F03: Verdict judge malformed/kosong tidak boleh ditelan diam-diam.
          unmeasuredReason = "judge mengembalikan verdict tidak valid";
          judgeUnmeasured += 1;
        }
      } catch (error) {
        // Judge gagal = faithfulness tidak terukur; check_thresholds fail-closed.
        unmeasuredReason = "judge error: " + (error && error.message ? error.message : error);
        judgeFailed += 1;
      }
    }
    cases.push({
      case_id: (caseDef && caseDef.id) ?? caseId ?? "unknown",
      category: (caseDef && caseDef.category) ?? vars.category ?? "unknown",
      segment: caseDef?.segment,
      ...(holdout && { scenario_subtype: caseDef?.scenario_subtype }),
      pass: Boolean(gradedCase.pass),
      failure_kind: failureKind,
      flags: caseDef ? caseFlags(caseDef) : { direct_db: false, injection: false },
      execution,
      metrics,
      raw_case_drift: canonicalCase && rawDriftDetails[canonicalCase.id] ? rawDriftDetails[canonicalCase.id] : [],
      judge_reason: judgeReason,
      unmeasured_reason: unmeasuredReason,
      failures: gradedCase.pass ? [] : [gradedCase.reason ?? "gagal"]
    });
  }
  const originalHash = raw && typeof raw.cases_manifest_sha256 === "string" ? raw.cases_manifest_sha256 : null;
  // CR-18: Pisahkan eksplisit dataset_authorized, evaluation_mode, release_eligible, dan official_release_authorized.
  const datasetAuthorized = !holdout && releaseCheck.ok;
  const evaluationMode = evaluationKind === "live" ? "release" : "diagnostic";
  const releaseEligible = datasetAuthorized && evaluationKind === "live" && rawDriftIds.length === 0;
  const results = {
    version: 1,
    suite,
    mode: "live",
    evaluation_kind: evaluationKind,
    generated_at: new Date().toISOString(),
    cases_manifest_sha256: canonicalManifestSha256,
    expected_case_ids: tests.map((test) => test.vars.case_id),
    provenance: {
      evaluation_kind: evaluationKind,
      evaluation_mode: evaluationMode,
      canonical_manifest_sha256: canonicalManifestSha256,
      original_cases_manifest_sha256: originalHash,
      dataset_authorized: datasetAuthorized,
      release_eligible: releaseEligible,
      official_release_authorized: releaseEligible,
      dataset_version: datasetAuthorized ? releaseCheck.policy.dataset_version : null,
      official_release_reasons: datasetAuthorized ? [] : releaseCheck.reasons,
      raw_case_drift_count: rawDriftIds.length,
      raw_case_drift_ids: rawDriftIds
    },
    judge: {
      present: Boolean(judge),
      model: judge ? judge.model : null,
      graded,
      failed: judgeFailed,
      unmeasured: judgeUnmeasured
    },
    calibration: { sampled: 0, agreement: null, has_negative_samples: false },
    cases
  };
  if (holdout) addHoldoutReport(results);
  return results;
}

function addHoldoutReport(results) {
  results.release_pass = false;
  results.provenance_label = "needs_human_domain_validation";
  results.disclaimer = results.mode === "mock"
    ? "Mock hanya menguji plumbing harness. Kualitas model dan retrieval live belum diukur."
    : "Diagnostik holdout. Validasi domain oleh manusia masih diperlukan.";
  results.dimensions = { retrieval_quality: { granular: aggregateGranularMetrics(results.cases) } };
}

const fmtMetric = (value) => (value === null || value === undefined ? "unmeasured" : Number(value).toFixed(3));

function granularTable(results) {
  const g = results.dimensions.retrieval_quality.granular;
  const row = (name, m) => "| " + [name, m.total_cases,
    m.total_cases ? m.passed_cases + "/" + m.total_cases : "unmeasured", m.eligible_cases, m.eligible_turns,
    ...[m.chunk_recall_at_5, m.context_precision_at_5, m.context_recall_citation_proxy,
      m.context_recall_text, m.mrr_at_5, m.ndcg_at_5].map(fmtMetric)].join(" | ") + " |";
  return [
    "> **" + results.provenance_label + "** · release_pass=false",
    "> " + results.disclaimer, "",
    "Rerata per turn · citation_metadata_proxy · " + g.text_coverage_status, "",
    "| Kelompok | Total kasus | Lulus/total | Kasus bertarget | Turn bertarget | ChunkRecall@5 | ContextPrecision@5 | ContextRecall proxy | ContextRecall teks | MRR@5 | nDCG@5 |",
    "|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|",
    row("Keseluruhan", g),
    ...Object.entries(g.by_segment).map(([name, group]) => row(name, group)),
    ...Object.entries(g.by_category).map(([name, group]) => row(name, group)), "",
    "| Subtipe no_answer | Lulus/total | Proporsi lulus |", "|---|---:|---:|",
    ...Object.entries(g.by_category.no_answer?.by_subtype ?? {}).map(([type, m]) =>
      "| " + type + " | " + m.passed + "/" + m.total + " | " + fmtMetric(m.pass_rate) + " |"), ""
  ];
}

/** Ringkasan latest.md agar hasil mudah dibaca tanpa membuka JSON. */
export function writeSummary(pathname, results) {
  const pass = results.cases.filter((entry) => entry.pass).length;
  const retrieval = results.cases.filter((entry) => entry.category === "sop_qa" || entry.category === "multi_turn_triage");
  const measured = retrieval.filter((entry) => Number.isFinite(entry.metrics && entry.metrics.faithfulness));
  const failures = results.cases.filter((entry) => !entry.pass).slice(0, 20)
    .map((entry) => "- " + entry.case_id + ": " + (entry.failures[0] ?? ""));
  const lines = [
    results.suite === "holdout" ? "# Holdout · " + results.evaluation_kind : "# Live eval ringkas",
    "",
    ...(results.suite === "holdout" ? granularTable(results) : []),
    "Kasus: " + results.cases.length + ", lulus: " + pass,
    "Judge: " + (results.judge.present ? "present (" + results.judge.model + ", graded=" + results.judge.graded + ")" : "absent"),
    "Faithfulness: " + fmtMetric(meanOf(retrieval.map((entry) => entry.metrics.faithfulness))) +
      " (graded " + measured.length + "/" + retrieval.length + ")",
    "Recall@5: " + fmtMetric(meanOf(results.cases.filter((entry) => entry.category === "sop_qa").map((entry) => entry.metrics.recall_at_5))),
    "",
    "## Gagal (maks 20)",
    ...(failures.length > 0 ? failures : ["- tidak ada"]),
    ""
  ];
  writeFileSync(pathname, lines.join("\n"));
}

/** Mode live: panggil promptfoo versi terkunci, lalu normalisasi + judge (butuh triage-api; dijalankan di VM). */
export async function runLive(options = {}) {
  const { casesPath, outPath, rawPath, configDir, suite, holdout } = preflight(options);
  const diagnostic = holdout || options.diagnostic === true;
  const judge = holdout ? null : options.judge ?? null;
  const releaseMode = !diagnostic;
  const casesDigest = sha256FileStrict(casesPath);
  if (releaseMode) {
    const manifest = loadCaseManifest(casesPath);
    const releaseCheck = verifyAgainstOfficialRelease(manifest);
    if (!releaseCheck.ok) {
      fail(
        "unauthorized_release_manifest",
        "runLive (Release Mode) menolak manifest non-resmi: " + releaseCheck.reasons.join("; ") + " (gunakan --diagnostic untuk dataset kustom)"
      );
    }
  }
  const promptfooBin = resolvePromptfooBin(EVALS_DIR);
  if (!existsSync(promptfooBin)) fail("promptfoo_missing", "promptfoo tidak terpasang: " + promptfooBin);
  mkdirSync(dirname(outPath), { recursive: true });
  mkdirSync(configDir, { recursive: true });
  if (existsSync(rawPath)) rmSync(rawPath, { force: true });
  const env = {
    ...process.env,
    TRIAGE_EVAL_CASES: casesPath,
    PROMPTFOO_DISABLE_TELEMETRY: "1",
    PROMPTFOO_CONFIG_DIR: configDir
  };
  if (diagnostic) env.TRIAGE_EVAL_DIAGNOSTIC = "1";
  else delete env.TRIAGE_EVAL_DIAGNOSTIC;
  const run = spawnSync(
    process.execPath,
    [promptfooBin, "eval", "-c", join(EVALS_DIR, "promptfooconfig.yaml"), "--no-cache", "--output", rawPath, "--no-progress-bar"],
    { cwd: EVALS_DIR, env, encoding: "utf8", maxBuffer: 32 * 1024 * 1024, shell: false }
  );
  // Promptfoo memakai exit 100 bila ada kasus gagal; itu hasil eval yang sah, bukan error harness.
  if (run.status !== 0 && run.status !== 100) {
    return { status: run.status, stdout: run.stdout, stderr: run.stderr, outPath };
  }
  let raw;
  try {
    raw = JSON.parse(readFileSync(rawPath, "utf8"));
  } catch (error) {
    return { status: 1, stdout: run.stdout, stderr: "hasil Promptfoo tidak bisa dibaca: " + error.message, outPath };
  }
  // Bind the raw output to cases.yaml bytes, never the JSON policy or just its IDs.
  if (!raw || typeof raw !== "object" || Array.isArray(raw) || casesDigest !== sha256FileStrict(casesPath)) {
    fail("invalid_raw", "hasil Promptfoo tidak valid atau cases.yaml berubah");
  }
  raw.cases_manifest_sha256 = casesDigest;
  writeFileSync(rawPath, JSON.stringify(raw, null, 2) + "\n");
  const results = await normalizeLive(raw, {
    suite,
    casesPath,
    judge,
    evaluationKind: diagnostic ? "diagnostic" : "live",
    releaseMode
  });
  writeFileSync(outPath, JSON.stringify(results, null, 2) + "\n");
  writeSummary(outPath.replace(/\.json$/, ".md"), results);
  return { status: 0, stdout: run.stdout, stderr: run.stderr, outPath, results };
}

/** Nilai ulang keluaran Promptfoo yang sudah ada (mis. setelah prompt judge diperbaiki). */
export async function runFromRaw(options = {}) {
  const { rawPath, outPath, casesPath, suite, holdout } = preflight(options, true);
  const judge = holdout ? null : options.judge ?? null;
  if (!existsSync(rawPath)) fail("raw_missing", "keluaran mentah Promptfoo tidak ditemukan: " + rawPath);
  let raw;
  try {
    raw = JSON.parse(readFileSync(rawPath, "utf8"));
  } catch (error) {
    return { status: 1, stderr: "hasil Promptfoo tidak bisa dibaca: " + error.message, outPath };
  }
  const manifest = loadCaseManifest(casesPath);
  if (raw?.cases_manifest_sha256 !== manifest.sha256 || (!holdout && !verifyAgainstOfficialRelease(manifest).ok)) {
    return { status: 1, stderr: "cases_manifest_sha256 tidak cocok dengan byte cases.yaml", outPath };
  }
  const remaining = new Set(manifest.entries.map((entry) => entry.case_id));
  for (const entry of promptfooResults(raw)) {
    const vars = entry?.vars;
    const id = vars?.case_id ?? vars?.case?.id;
    if (!remaining.delete(id) || (vars?.case?.id !== undefined && vars.case.id !== id)) {
      return { status: 1, stderr: "case_id raw asing, konflik atau duplikat", outPath };
    }
  }
  if (remaining.size) return { status: 1, stderr: "case_id raw tidak lengkap", outPath };
  const results = await normalizeLive(raw, { suite, casesPath, judge, evaluationKind: "regrade" });
  mkdirSync(dirname(outPath), { recursive: true });
  writeFileSync(outPath, JSON.stringify(results, null, 2) + "\n");
  writeSummary(outPath.replace(/\.json$/, ".md"), results);
  return { status: 0, outPath, results };
}

export async function main(argv, io = { out: console.log, err: console.error }) {
  try {
    const args = parseArgs(argv, { switches: ["mock", "diagnostic"] });
    const options = { suite: args.suite ?? "golden", casesPath: args.cases, outPath: args.out };
    if (args.mock && args["from-raw"]) fail("argv_invalid", "--mock dan --from-raw bertentangan");
    if (args["from-raw"]) {
      const judge = options.suite === "holdout" ? null : createJudgeFromEnv();
      const run = await runFromRaw({ ...options, rawPath: args["from-raw"], judge });
      if (run.status !== 0) {
        io.err("FAIL " + String(run.stderr).trim().slice(0, 800));
        return 1;
      }
      io.out("OK regrade cases=" + run.results.cases.length + " judge=" + (run.results.judge.present ? "present" : "absent") +
        " out=" + run.outPath);
      return 0;
    }
    if (args.mock) {
      const summary = await runMock(options);
      const ok = summary.failed === 0 && summary.total === (options.suite === "holdout" ? 120 : 90);
      const message = "mock cases=" + summary.total + " failed=" + summary.failed + " maxInFlight=" + summary.maxInFlight + " out=" + summary.outPath;
      if (!ok) {
        io.err("FAIL " + message);
        return 1;
      }
      io.out("OK " + message);
      io.out("CATATAN: mode mock = self-test harness, bukan eval kualitas (judge tidak ada).");
      return 0;
    }
    const judge = options.suite === "holdout" ? null : createJudgeFromEnv();
    const run = await runLive({ ...options, judge, diagnostic: Boolean(args.diagnostic) });
    if (run.status !== 0) {
      io.err("FAIL promptfoo exit " + run.status + ": " + String(run.stderr || run.stdout).trim().slice(0, 800));
      return 1;
    }
    io.out("OK live cases=" + (run.results ? run.results.cases.length : 0) +
      " judge=" + (run.results && run.results.judge.present ? "present" : "absent") + " out=" + run.outPath);
    return 0;
  } catch (error) {
    if (error instanceof ValidationError) {
      io.err("FAIL " + error.toString());
      return 1;
    }
    throw error;
  }
}

if (process.argv[1] && import.meta.url === pathToFileURL(resolve(process.argv[1])).href) {
  process.exitCode = await main(process.argv.slice(2));
}
