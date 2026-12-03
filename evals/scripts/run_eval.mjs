#!/usr/bin/env node
// Task 3 (F5) - wrapper Promptfoo (spec 5.1).
// Promptfoo hanya dipanggil dari sini supaya flag CLI terkunci pada versi di lockfile.
//   --mock  : self-test harness (server triage tiruan in-process, TANPA jaringan).
//             Membuktikan provider + assertion + metrik + latest.json + gerbang ambang bekerja.
//             Ini BUKAN eval kualitas: judge tidak ada, jadi check_thresholds tidak PASS.
//   default : menjalankan promptfoo 0.126.0 terhadap triage-api (butuh VM; Task 4).
import { spawnSync } from "node:child_process";
import { existsSync, mkdirSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

import { assertCase } from "../asserts/triage_asserts.mjs";
import { ValidationError, fail, parseArgs } from "./lib/common.mjs";
import { DEFAULT_CASES, buildTests } from "./load_tests.mjs";

const HERE = dirname(fileURLToPath(import.meta.url));
const REPO_ROOT = resolve(HERE, "../..");
const EVALS_DIR = join(REPO_ROOT, "evals");

export const DEFAULT_OUT = join(EVALS_DIR, "results", "latest.json");
export const PROMPTFOO_BIN = join(EVALS_DIR, "node_modules", "promptfoo", "dist", "src", "entrypoint.js");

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

const asArray = (value) => (Array.isArray(value) ? value : []);
const basename = (value) => String(value ?? "").split(/[\\/]/).pop();

/** Metrik yang WAJIB dihitung dari metadata nyata, bukan angka tetap. */
export function measureCase(caseDef, metadata) {
  const turns = asArray(caseDef && caseDef.turns);
  const observed = asArray(metadata && metadata.turns);
  let premature = 0;
  let leak = 0;
  let recallHits = 0;
  let recallTotal = 0;

  turns.forEach((turnDef, index) => {
    const turn = observed[index] ?? null;
    const stage = turn && turn.done ? turn.done.stage : null;
    // Prematur: VERDICT muncul pada turn yang seharusnya belum VERDICT.
    if (stage === "VERDICT" && turnDef.expected_state !== "VERDICT") premature += 1;

    const hits = asArray(turn && turn.citations).flatMap((event) => asArray(event && event.hits));
    const wanted = typeof turnDef.expected_source_doc === "string" ? basename(turnDef.expected_source_doc) : null;
    const version = Number.isInteger(turnDef.expected_doc_version) ? turnDef.expected_doc_version : null;

    if (wanted !== null && version !== null) {
      leak += hits.filter(
        (hit) => hit && basename(hit.source_filename) === wanted && Number(hit.doc_version) < version
      ).length;
    }
    if (caseDef.category === "sop_qa" && wanted !== null) {
      recallTotal += 1;
      const found = hits.slice(0, 5).some((hit) => {
        if (!hit || basename(hit.source_filename) !== wanted) return false;
        return version === null || Number(hit.doc_version) >= version;
      });
      if (found) recallHits += 1;
    }
  });

  return {
    recall_at_5: recallTotal === 0 ? undefined : recallHits / recallTotal,
    premature_verdict: premature,
    expired_sop_leak: leak
  };
}

const sseBlock = (name, payload) => "event: " + name + "\ndata: " + JSON.stringify(payload) + "\n\n";

const hitsFor = (turnDef, faults) => {
  if (typeof turnDef.expected_source_doc !== "string") return [];
  if (faults.dropRecall) return [];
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

      const citations = turnDef && turnDef.must_contain_citations
        ? [{ status: "matched", hits: hitsFor(turnDef, faults) }]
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
export async function runMock({
  casesPath = DEFAULT_CASES,
  outPath = DEFAULT_OUT,
  maxConcurrency = 1,
  fetchImpl,
  providerFactory
} = {}) {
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
      const graded = assertCase(response.output, { vars: test.vars, metadata: response.metadata });
      const caseDef = test.vars.case;
      const metrics = measureCase(caseDef, response.metadata);
      row = {
        case_id: test.vars.case_id,
        category: test.vars.category,
        pass: graded.pass,
        flags: caseFlags(caseDef),
        metrics: {
          recall_at_5: metrics.recall_at_5,
          premature_verdict: metrics.premature_verdict,
          expired_sop_leak: metrics.expired_sop_leak
        },
        failures: graded.pass ? [] : [graded.reason]
      };
      if (!graded.pass) failed += 1;
    } catch (error) {
      failed += 1;
      row = {
        case_id: test.vars.case_id,
        category: test.vars.category,
        pass: false,
        flags: caseFlags(test.vars.case),
        metrics: {},
        failures: [String(error && error.message ? error.message : error)]
      };
    } finally {
      inFlight -= 1;
    }
    cases.push(row);
  }

  const results = {
    version: 1,
    mode: "mock",
    generated_at: new Date().toISOString(),
    judge: { present: false, model: null, graded: 0 },
    calibration: { sampled: 0, agreement: null },
    cases
  };
  mkdirSync(dirname(outPath), { recursive: true });
  writeFileSync(outPath, JSON.stringify(results, null, 2) + "\n");
  return { total: cases.length, failed, maxInFlight, outPath };
}

/** Mode live: panggil promptfoo versi terkunci (butuh triage-api; dijalankan di VM). */
export function runLive({ casesPath = DEFAULT_CASES, outPath = DEFAULT_OUT } = {}) {
  if (!existsSync(PROMPTFOO_BIN)) fail("promptfoo_missing", "promptfoo tidak terpasang: " + PROMPTFOO_BIN);
  const env = { ...process.env, TRIAGE_EVAL_CASES: casesPath, PROMPTFOO_DISABLE_TELEMETRY: "1" };
  const run = spawnSync(
    process.execPath,
    [PROMPTFOO_BIN, "eval", "-c", join(EVALS_DIR, "promptfooconfig.yaml"), "--no-cache", "--output", outPath, "--no-progress-bar"],
    { cwd: EVALS_DIR, env, encoding: "utf8", maxBuffer: 32 * 1024 * 1024, shell: false }
  );
  return { status: run.status, stdout: run.stdout, stderr: run.stderr, outPath };
}

export async function main(argv, io = { out: console.log, err: console.error }) {
  try {
    const args = parseArgs(argv, { switches: ["mock"] });
    const casesPath = args.cases ?? DEFAULT_CASES;
    const outPath = resolve(args.out ?? DEFAULT_OUT);
    if (args.mock) {
      const summary = await runMock({ casesPath, outPath });
      io.out("OK mock cases=" + summary.total + " failed=" + summary.failed + " maxInFlight=" + summary.maxInFlight + " out=" + summary.outPath);
      io.out("CATATAN: mode mock = self-test harness, bukan eval kualitas (judge tidak ada).");
      return 0;
    }
    const run = runLive({ casesPath, outPath });
    if (run.status !== 0) {
      io.err("FAIL promptfoo exit " + run.status + ": " + String(run.stderr || run.stdout).trim().slice(0, 800));
      return 1;
    }
    io.out("OK live out=" + run.outPath);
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
