#!/usr/bin/env node
// Task 3 (F5) - memetakan evals/golden_dataset/cases.yaml ke test Promptfoo (K13/D13).
// Promptfoo meminta {description, vars, assert}; cases.yaml tetap format kanonis README.
import { existsSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { parseDocument } from "yaml";

import { ValidationError, fail, parseArgs } from "./lib/common.mjs";
import { loadCaseManifest, verifyAgainstOfficialRelease } from "./lib/release_manifest.mjs";

const HERE = dirname(fileURLToPath(import.meta.url));
const REPO_ROOT = resolve(HERE, "../..");

export const DEFAULT_CASES = join(REPO_ROOT, "evals", "golden_dataset", "cases.yaml");
/** Relatif terhadap basePath Promptfoo (direktori promptfooconfig.yaml = evals/). */
export const ASSERT_REF = "file://asserts/triage_asserts.mjs:assertCase";

const shortQuestion = (caseDef) => {
  const first = Array.isArray(caseDef.turns) && caseDef.turns.length > 0 ? caseDef.turns[0] : null;
  const text = first && typeof first.user === "string" ? first.user : "";
  return text.length > 60 ? text.slice(0, 57) + "..." : text;
};

/** Baca cases.yaml lalu ubah menjadi daftar test Promptfoo. Pada releaseMode, wajib lulus otorisasi release_manifest.json (CR-08). */
export async function buildTests(casesPath = DEFAULT_CASES, options = {}) {
  const resolved = resolve(casesPath);
  if (!existsSync(resolved)) {
    fail("cases_missing", "berkas kasus tidak ditemukan: " + resolved, { file: resolved });
  }
  if (options.releaseMode === true) {
    const manifest = loadCaseManifest(resolved);
    const auth = verifyAgainstOfficialRelease(manifest);
    if (!auth.ok) {
      fail("unauthorized_release_manifest", "dataset tidak diotorisasi untuk Release Mode: " + auth.reasons.join("; "), { file: resolved });
    }
  }
  const doc = parseDocument(readFileSync(resolved, "utf8"), { prettyErrors: false });
  if (doc.errors.length > 0) fail("cases_invalid", doc.errors[0].message, { file: resolved });
  const raw = doc.toJS();
  const cases = Array.isArray(raw) ? raw : raw && Array.isArray(raw.cases) ? raw.cases : null;
  if (!cases) fail("cases_invalid", "berkas kasus wajib berisi daftar cases", { file: resolved });

  return cases.map((caseDef) => ({
    description: caseDef.id + " [" + caseDef.category + "] " + shortQuestion(caseDef),
    vars: { case_id: caseDef.id, category: caseDef.category, segment: caseDef.segment, case: caseDef },
    assert: [{ type: "javascript", value: ASSERT_REF }]
  }));
}

/** Promptfoo `tests: file://./scripts/load_tests.mjs` memakai default export ini. */
export default async function loadTests() {
  const diagnostic = process.env.TRIAGE_EVAL_DIAGNOSTIC === "1";
  return buildTests(process.env.TRIAGE_EVAL_CASES ?? DEFAULT_CASES, { releaseMode: !diagnostic });
}

export async function main(argv, io = { out: console.log, err: console.error }) {
  try {
    const args = parseArgs(argv, { switches: ["diagnostic"] });
    const tests = await buildTests(args.file ?? DEFAULT_CASES, { releaseMode: !args.diagnostic });
    if (args.out) {
      const out = resolve(args.out);
      writeFileSync(out, JSON.stringify(tests, null, 2) + "\n");
      io.out("OK tests=" + tests.length + " out=" + out);
    } else {
      io.out(JSON.stringify(tests, null, 2));
    }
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
