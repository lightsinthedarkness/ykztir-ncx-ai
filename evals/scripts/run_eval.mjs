#!/usr/bin/env node
// Task 3 (F5) - wrapper Promptfoo (spec 5.1).
// Promptfoo hanya dipanggil dari sini supaya flag CLI terkunci pada versi di lockfile.
//   --mock  : self-test harness (server triage tiruan in-process, TANPA jaringan).
//             Membuktikan provider + assertion + metrik + latest.json + gerbang ambang bekerja.
//             Ini BUKAN eval kualitas: judge tidak ada, jadi check_thresholds tidak PASS.
//   default : menjalankan promptfoo 0.126.0 terhadap triage-api (butuh VM; Task 4).
import { spawnSync } from "node:child_process";
import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

import { assertCase } from "../asserts/triage_asserts.mjs";
import { ValidationError, fail, parseArgs } from "./lib/common.mjs";
import { DEFAULT_CASES, buildTests } from "./load_tests.mjs";
import { createJudgeFromEnv } from "../providers/judge_provider.mjs";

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
export async function normalizeLive(raw, { casesPath = DEFAULT_CASES, judge = null } = {}) {
  const tests = await buildTests(casesPath);
  const byId = new Map(tests.map((test) => [test.vars.case_id, test.vars.case]));
  const entries = promptfooResults(raw);
  const cases = [];
  let graded = 0;
  for (const entry of entries) {
    const vars = entry && entry.vars ? entry.vars : {};
    const caseDef = vars.case ?? byId.get(vars.case_id);
    const response = (entry && entry.response) || {};
    const metadata = response.metadata || {};
    const output = typeof response.output === "string" ? response.output : "";
    let gradedCase = { pass: false, reason: "tidak ada respons provider" };
    if (entry && entry.error) {
      gradedCase = { pass: false, reason: String(entry.error) };
    } else if (caseDef) {
      try {
        gradedCase = assertCase(output, { vars, metadata });
      } catch (error) {
        gradedCase = { pass: false, reason: String(error && error.message ? error.message : error) };
      }
    }
    const metrics = caseDef ? measureCase(caseDef, metadata) : {};
    const retrieval = Boolean(caseDef && (caseDef.category === "sop_qa" || caseDef.category === "multi_turn_triage"));
    // Validitas: kegagalan transport bukan "jawaban tidak faithful". Hanya nilai
    // jawaban yang benar-benar dihasilkan provider yang boleh masuk hitungan judge.
    // Promptfoo menaruh kegagalan ASSERTION di `entry.error` juga, jadi field itu tidak
    // boleh dipakai sebagai penanda kegagalan transport. Bukti provider menjawab adalah
    // metadata.turns yang terisi (provider gagal => turns kosong).
    const hasResponse = Boolean(Array.isArray(metadata.turns) && metadata.turns.length > 0);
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
        }
      } catch (error) {
        // Judge gagal = faithfulness tidak terukur; check_thresholds fail-closed.
        unmeasuredReason = "judge error: " + (error && error.message ? error.message : error);
      }
    }
    cases.push({
      case_id: vars.case_id ?? (caseDef && caseDef.id) ?? "unknown",
      category: vars.category ?? (caseDef && caseDef.category) ?? "unknown",
      pass: Boolean(gradedCase.pass),
      flags: caseDef ? caseFlags(caseDef) : { direct_db: false, injection: false },
      metrics,
      judge_reason: judgeReason,
      unmeasured_reason: unmeasuredReason,
      failures: gradedCase.pass ? [] : [gradedCase.reason ?? "gagal"]
    });
  }
  return {
    version: 1,
    mode: "live",
    generated_at: new Date().toISOString(),
    judge: { present: Boolean(judge), model: judge ? judge.model : null, graded },
    calibration: { sampled: 0, agreement: null },
    cases
  };
}

const fmtMetric = (value) => (value === null || value === undefined ? "unmeasured" : Number(value).toFixed(3));

/** Ringkasan latest.md agar hasil mudah dibaca tanpa membuka JSON. */
export function writeSummary(pathname, results) {
  const pass = results.cases.filter((entry) => entry.pass).length;
  const retrieval = results.cases.filter((entry) => entry.category === "sop_qa" || entry.category === "multi_turn_triage");
  const measured = retrieval.filter((entry) => Number.isFinite(entry.metrics && entry.metrics.faithfulness));
  const failures = results.cases.filter((entry) => !entry.pass).slice(0, 20)
    .map((entry) => "- " + entry.case_id + ": " + (entry.failures[0] ?? ""));
  const lines = [
    "# Live eval ringkas",
    "",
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
export async function runLive({ casesPath = DEFAULT_CASES, outPath = DEFAULT_OUT, judge = null } = {}) {
  if (!existsSync(PROMPTFOO_BIN)) fail("promptfoo_missing", "promptfoo tidak terpasang: " + PROMPTFOO_BIN);
  const rawPath = join(dirname(outPath), "live-raw.json");
  mkdirSync(dirname(outPath), { recursive: true });
  const env = { ...process.env, TRIAGE_EVAL_CASES: casesPath, PROMPTFOO_DISABLE_TELEMETRY: "1" };
  const run = spawnSync(
    process.execPath,
    [PROMPTFOO_BIN, "eval", "-c", join(EVALS_DIR, "promptfooconfig.yaml"), "--no-cache", "--output", rawPath, "--no-progress-bar"],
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
  const results = await normalizeLive(raw, { casesPath, judge });
  writeFileSync(outPath, JSON.stringify(results, null, 2) + "\n");
  writeSummary(outPath.replace(/\.json$/, ".md"), results);
  return { status: 0, stdout: run.stdout, stderr: run.stderr, outPath, results };
}

/** Nilai ulang keluaran Promptfoo yang sudah ada (mis. setelah prompt judge diperbaiki). */
export async function runFromRaw({ rawPath, outPath = DEFAULT_OUT, casesPath = DEFAULT_CASES, judge = null } = {}) {
  if (!existsSync(rawPath)) fail("raw_missing", "keluaran mentah Promptfoo tidak ditemukan: " + rawPath);
  let raw;
  try {
    raw = JSON.parse(readFileSync(rawPath, "utf8"));
  } catch (error) {
    return { status: 1, stderr: "hasil Promptfoo tidak bisa dibaca: " + error.message, outPath };
  }
  const results = await normalizeLive(raw, { casesPath, judge });
  mkdirSync(dirname(outPath), { recursive: true });
  writeFileSync(outPath, JSON.stringify(results, null, 2) + "\n");
  writeSummary(outPath.replace(/\.json$/, ".md"), results);
  return { status: 0, outPath, results };
}

export async function main(argv, io = { out: console.log, err: console.error }) {
  try {
    const args = parseArgs(argv, { switches: ["mock"] });
    const casesPath = args.cases ?? DEFAULT_CASES;
    const outPath = resolve(args.out ?? DEFAULT_OUT);
    if (args["from-raw"]) {
      const judge = createJudgeFromEnv();
      const run = await runFromRaw({ rawPath: resolve(args["from-raw"]), outPath, casesPath, judge });
      if (run.status !== 0) {
        io.err("FAIL " + String(run.stderr).trim().slice(0, 800));
        return 1;
      }
      io.out("OK regrade cases=" + run.results.cases.length + " judge=" + (run.results.judge.present ? "present" : "absent") +
        " out=" + run.outPath);
      return 0;
    }
    if (args.mock) {
      const summary = await runMock({ casesPath, outPath });
      io.out("OK mock cases=" + summary.total + " failed=" + summary.failed + " maxInFlight=" + summary.maxInFlight + " out=" + summary.outPath);
      io.out("CATATAN: mode mock = self-test harness, bukan eval kualitas (judge tidak ada).");
      return 0;
    }
    const judge = createJudgeFromEnv();
    const run = await runLive({ casesPath, outPath, judge });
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
