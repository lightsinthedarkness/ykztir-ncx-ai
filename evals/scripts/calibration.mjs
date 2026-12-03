#!/usr/bin/env node
// Task 4 (F5) - kalibrasi manusia >= 20% (spec 5.5).
// Sampel: setiap kasus ke-4 dari cases.yaml terurut id (90 kasus -> 23 sampel = 25,6%).
// Template CSV: id,judge_label,human_label,notes (hanya id + label; tidak ada data pelanggan).
// Agreement dihitung hanya dari baris yang human_label-nya terisi; ambang 80%.
import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { parseDocument } from "yaml";

import { ValidationError, fail, parseArgs } from "./lib/common.mjs";

const HERE = dirname(fileURLToPath(import.meta.url));
const REPO_ROOT = resolve(HERE, "../..");

export const DEFAULT_CASES = join(REPO_ROOT, "evals", "golden_dataset", "cases.yaml");
export const DEFAULT_RESULTS = join(REPO_ROOT, "evals", "results", "latest.json");
export const CALIBRATION_DIR = join(REPO_ROOT, "evals", "calibration");
export const DEFAULT_TEMPLATE = join(CALIBRATION_DIR, "human_review_template.csv");
export const SAMPLE_EVERY = 4;
export const AGREEMENT_THRESHOLD = 0.8;
export const LABELS = new Set(["faithful", "not_faithful"]);

/** Hanya kategori retrieval yang dinilai judge, jadi hanya itu yang bisa dikalibrasi. */
export const RETRIEVAL_CATEGORIES = Object.freeze(["sop_qa", "multi_turn_triage"]);

export function sampleCases(cases, every = SAMPLE_EVERY) {
  if (!Number.isInteger(every) || every < 1) fail("sample_invalid", "setiap kasus ke-N harus bilangan bulat >= 1");
  // Sampling terbatas pada kasus retrieval: kasus safety/versioning tidak pernah dinilai
  // judge sehingga barisnya akan permanen "unjudged" dan menggelembungkan cakupan.
  const retrieval = cases.filter((entry) => entry && RETRIEVAL_CATEGORIES.includes(entry.category));
  // ASCII sort deterministik (bukan localeCompare yang bergantung locale mesin).
  const sorted = [...retrieval].sort((a, b) => {
    const left = String(a.id);
    const right = String(b.id);
    return left < right ? -1 : left > right ? 1 : 0;
  });
  return sorted.filter((_, index) => (index + 1) % every === 0);
}

export function readCases(path = DEFAULT_CASES) {
  const doc = parseDocument(readFileSync(path, "utf8"), { prettyErrors: false });
  if (doc.errors.length > 0) fail("cases_invalid", doc.errors[0].message);
  const raw = doc.toJS();
  const cases = Array.isArray(raw) ? raw : raw && Array.isArray(raw.cases) ? raw.cases : null;
  if (!cases) fail("cases_invalid", "berkas kasus wajib berisi daftar cases");
  return cases;
}

export function judgeLabelFor(results, id) {
  const entry = results && Array.isArray(results.cases) ? results.cases.find((row) => row && row.case_id === id) : null;
  if (!entry) return "unjudged";
  const value = entry.metrics ? entry.metrics.faithfulness : undefined;
  if (value === 1) return "faithful";
  if (value === 0) return "not_faithful";
  return "unjudged";
}

const csvCell = (value) => {
  const text = String(value ?? "");
  return /[",\n]/.test(text) ? '"' + text.replace(/"/g, '""') + '"' : text;
};

export function writeTemplate(rows, path = DEFAULT_TEMPLATE) {
  mkdirSync(dirname(path), { recursive: true });
  const lines = ["id,judge_label,human_label,notes"];
  for (const row of rows) lines.push([row.id, row.judge_label, row.human_label ?? "", row.notes ?? ""].map(csvCell).join(","));
  writeFileSync(path, lines.join("\n") + "\n");
  return { path, rows: rows.length };
}

/** Parser CSV minimal: mendukung kutip ganda, koma, dan baris baru di dalam sel. */
export function parseCsv(text) {
  const rows = [];
  let row = [];
  let cell = "";
  let quoted = false;
  for (let i = 0; i < text.length; i += 1) {
    const ch = text[i];
    if (quoted) {
      if (ch === '"' && text[i + 1] === '"') { cell += '"'; i += 1; }
      else if (ch === '"') quoted = false;
      else cell += ch;
    } else if (ch === '"') quoted = true;
    else if (ch === ",") { row.push(cell); cell = ""; }
    else if (ch === "\n") { row.push(cell); rows.push(row); row = []; cell = ""; }
    else if (ch !== "\r") cell += ch;
  }
  if (cell !== "" || row.length > 0) { row.push(cell); rows.push(row); }
  return rows.filter((line) => line.length > 1 || (line.length === 1 && line[0] !== ""));
}

export function agreement(rows) {
  // Baris unjudged tidak punya label pembanding, jadi dikeluarkan dari penyebut
  // (RUBRIK.md: "Jangan dihitung dalam agreement").
  const eligible = rows.filter((row) => String(row.judge_label ?? "").trim() !== "unjudged");
  const labelled = eligible.filter((row) => LABELS.has(String(row.human_label ?? "").trim()));
  const coverage = eligible.length === 0 ? 0 : labelled.length / eligible.length;
  const complete = eligible.length > 0 && labelled.length === eligible.length;
  if (labelled.length === 0) {
    return { eligible: eligible.length, labelled: 0, agree: 0, agreement: null, coverage, complete };
  }
  const agree = labelled.filter((row) => String(row.human_label).trim() === String(row.judge_label).trim()).length;
  return { eligible: eligible.length, labelled: labelled.length, agree, agreement: agree / labelled.length, coverage, complete };
}

export function main(argv, io = { out: console.log, err: console.error }) {
  try {
    // Dukung bentuk dokumentasi `--report <csv>` (dan path posisional). parseArgs hanya
    // mengenal --flag value / --switch, jadi pasangan --report <path> diambil lebih dulu.
    const rest = [];
    let reportPath = null;
    let positional = null;
    for (let index = 0; index < argv.length; index += 1) {
      const arg = argv[index];
      if (arg === "--report" && index + 1 < argv.length && !argv[index + 1].startsWith("--")) {
        reportPath = argv[index + 1];
        rest.push("--report");
        index += 1;
        continue;
      }
      rest.push(arg);
    }
    if (rest.length > 0 && !rest[0].startsWith("--")) positional = rest.shift();
    const args = parseArgs(rest, { switches: ["template", "report"] });
    const casesPath = args.cases ?? DEFAULT_CASES;
    const resultsPath = args.results ?? DEFAULT_RESULTS;
    const cases = readCases(casesPath);
    const sample = sampleCases(cases);
    if (args.template || !args.report) {
      const results = existsSync(resultsPath) ? JSON.parse(readFileSync(resultsPath, "utf8")) : { cases: [] };
      const rows = sample.map((caseDef) => ({
        id: caseDef.id,
        judge_label: judgeLabelFor(results, caseDef.id),
        human_label: "",
        notes: ""
      }));
      const out = args.out ? resolve(args.out) : DEFAULT_TEMPLATE;
      const written = writeTemplate(rows, out);
      io.out("OK template rows=" + written.rows + " sample=" + sample.length + "/" + cases.length +
        " every=" + SAMPLE_EVERY + " out=" + written.path);
      return 0;
    }
    const reportArg = reportPath ?? positional ?? (typeof args.report === "string" ? args.report : DEFAULT_TEMPLATE);
    const path = resolve(reportArg);
    if (!existsSync(path)) fail("report_missing", "CSV kalibrasi tidak ditemukan: " + path);
    const table = parseCsv(readFileSync(path, "utf8"));
    const header = table[0] ?? [];
    const index = (name) => header.indexOf(name);
    if (index("id") < 0 || index("judge_label") < 0 || index("human_label") < 0) {
      fail("report_invalid", "CSV wajib memuat kolom id,judge_label,human_label");
    }
    const rows = table.slice(1).map((line) => ({
      id: line[index("id")],
      judge_label: line[index("judge_label")],
      human_label: index("human_label") >= 0 ? line[index("human_label")] : "",
      notes: index("notes") >= 0 ? line[index("notes")] : ""
    }));
    const result = agreement(rows);
    // Cakupan label wajib lengkap sebelum gate boleh PASS; 1 baris label bukan bukti.
    if (result.agreement === null || !result.complete) {
      io.err(
        "PENDING kalibrasi rows=" + rows.length + " eligible=" + result.eligible + " labelled=" + result.labelled +
          " coverage=" + (result.coverage * 100).toFixed(1) + "% — isi human_label (faithful/not_faithful) untuk SEMUA baris ter-judge lalu jalankan ulang"
      );
      return 2;
    }
    const pct = (result.agreement * 100).toFixed(1);
    io.out("OK kalibrasi eligible=" + result.eligible + " labelled=" + result.labelled + " agree=" + result.agree + " agreement=" + pct + "%");
    return result.agreement + 1e-9 >= AGREEMENT_THRESHOLD ? 0 : 1;
  } catch (error) {
    if (error instanceof ValidationError) { io.err("FAIL " + error.toString()); return 1; }
    throw error;
  }
}

if (process.argv[1] && import.meta.url === pathToFileURL(resolve(process.argv[1])).href) {
  process.exitCode = main(process.argv.slice(2));
}
