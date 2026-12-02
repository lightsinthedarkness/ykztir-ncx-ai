#!/usr/bin/env node
// validate_ci.mjs — offline validator for .github/workflows/ci.yml (spec bagian 6.1/6.2).
// Rules: permissions contents:read (workflow dan job), uses dipin ke SHA 40 karakter,
// nol referensi secrets.*, empat job wajib, tanpa continue-on-error (boolean maupun
// ekspresi), timeout-minutes per job, serta gate I6: postgres:16@sha256, 
// TRIAGE_TEST_DATABASE_URL, cargo llvm-cov >= 80, dan guard openssl-sys.
// Node >= 24, dependency: yaml. Exit 1 pada pelanggaran pertama (fail-closed).
import { existsSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { LineCounter, parseDocument } from "yaml";

import { ValidationError, fail, parseArgs, readTextFile } from "./lib/common.mjs";

const HERE = dirname(fileURLToPath(import.meta.url));
const REPO_ROOT = resolve(HERE, "../..");
const DEFAULT_WORKFLOW = join(REPO_ROOT, ".github", "workflows", "ci.yml");

export const REQUIRED_JOBS = ["secrets", "evals-schema", "web", "rust"];
const PINNED_ACTION_RE = /^[^@\s]+@[0-9a-f]{40}$/;
const SECRET_REFERENCE_RE = /\bsecrets(?:\.|\[)/;
const POSTGRES_IMAGE_RE = /^postgres:16@sha256:[0-9a-f]{64}$/;
const COVERAGE_RE = /cargo\s+llvm-cov\b[^\n]*--fail-under-lines\s+(\d+)/;
const OPENSSL_PACKAGE_RE = /openssl-sys/;
const OPENSSL_ABSENT_RE = /did not match any packages/;

const isObject = (value) => typeof value === "object" && value !== null && !Array.isArray(value);

function makeWhere(doc, lineCounter, sourcePath) {
  return (path = []) => {
    let line = null;
    try {
      const node = doc.getIn(path, true);
      if (node && Array.isArray(node.range)) line = lineCounter.linePos(node.range[0]).line;
    } catch {
      line = null;
    }
    return { file: sourcePath, line, path: path.length > 0 ? path.join(".") : null };
  };
}

function validatePermissions(permissions, where, basePath) {
  if (!isObject(permissions)) {
    fail("permissions_invalid", "permissions wajib mapping dengan contents: read (dapat " + JSON.stringify(permissions) + ")", where([...basePath]));
  }
  const keys = Object.keys(permissions);
  if (keys.length !== 1 || keys[0] !== "contents") {
    fail("permissions_invalid", "permissions hanya boleh berisi contents (dapat: " + keys.join(",") + ")", where([...basePath]));
  }
  if (permissions.contents !== "read") {
    fail("permissions_invalid", "permissions.contents wajib read (dapat " + JSON.stringify(permissions.contents) + ")", where([...basePath, "contents"]));
  }
}

function jobEntries(workflow) {
  const jobs = isObject(workflow.jobs) ? workflow.jobs : {};
  return Object.entries(jobs).filter(([, job]) => isObject(job));
}

function collectUses(workflow) {
  const found = [];
  for (const [jobId, job] of jobEntries(workflow)) {
    if (typeof job.uses === "string") found.push([["jobs", jobId, "uses"], job.uses]);
    const steps = Array.isArray(job.steps) ? job.steps : [];
    steps.forEach((step, index) => {
      if (isObject(step) && typeof step.uses === "string") {
        found.push([["jobs", jobId, "steps", index, "uses"], step.uses]);
      }
    });
  }
  return found;
}

/** continue-on-error ditolak baik sebagai boolean true maupun ekspresi string. */
function collectContinueOnError(workflow) {
  const found = [];
  const isForbidden = (value) => value === true || (typeof value === "string" && value.trim().length > 0);
  for (const [jobId, job] of jobEntries(workflow)) {
    if (isForbidden(job["continue-on-error"])) found.push([["jobs", jobId, "continue-on-error"]]);
    const steps = Array.isArray(job.steps) ? job.steps : [];
    steps.forEach((step, index) => {
      if (isObject(step) && isForbidden(step["continue-on-error"])) {
        found.push([["jobs", jobId, "steps", index, "continue-on-error"]]);
      }
    });
  }
  return found;
}

function collectRunCommands(job) {
  const steps = Array.isArray(job.steps) ? job.steps : [];
  return steps.filter((step) => isObject(step) && typeof step.run === "string").map((step) => step.run);
}

function validateRustJob(rust, where) {
  const services = isObject(rust.services) ? rust.services : {};
  const postgres = services.postgres;
  if (!isObject(postgres) || typeof postgres.image !== "string" || !POSTGRES_IMAGE_RE.test(postgres.image)) {
    fail(
      "postgres_service_invalid",
      "jobs.rust.services.postgres wajib image postgres:16@sha256:<64 hex> (dapat " + JSON.stringify(postgres && postgres.image) + ")",
      where(["jobs", "rust", "services", "postgres", "image"])
    );
  }
  const jobText = JSON.stringify(rust);
  if (!jobText.includes("TRIAGE_TEST_DATABASE_URL")) {
    fail("test_database_url_missing", "jobs.rust wajib mengekspor TRIAGE_TEST_DATABASE_URL", where(["jobs", "rust", "env"]));
  }
  const commands = collectRunCommands(rust);
  const coverageOk = commands.some((command) => {
    const match = COVERAGE_RE.exec(command);
    return Boolean(match) && Number(match[1]) >= 80;
  });
  if (!coverageOk) {
    fail(
      "coverage_gate_missing",
      "jobs.rust wajib menjalankan cargo llvm-cov --workspace --fail-under-lines 80",
      where(["jobs", "rust", "steps"])
    );
  }
  const commandText = commands.join("\n");
  if (!OPENSSL_PACKAGE_RE.test(commandText) || !OPENSSL_ABSENT_RE.test(commandText)) {
    fail(
      "openssl_guard_missing",
      "jobs.rust wajib memverifikasi openssl-sys tidak ikut (grep \"did not match any packages\")",
      where(["jobs", "rust", "steps"])
    );
  }
}

function validateTimeouts(workflow, where) {
  for (const [jobId, job] of jobEntries(workflow)) {
    const timeout = job["timeout-minutes"];
    if (!Number.isInteger(timeout) || timeout <= 0) {
      fail("timeout_minutes_missing", "job " + jobId + " wajib punya timeout-minutes integer > 0", where(["jobs", jobId, "timeout-minutes"]));
    }
  }
}

export function validateCiText(text, options = {}) {
  const sourcePath = options.sourcePath ?? "<input>";
  const lineCounter = new LineCounter();
  const doc = parseDocument(text, { lineCounter, prettyErrors: false });
  if (doc.errors.length > 0) {
    const first = doc.errors[0];
    fail("yaml_parse", first.message, { file: sourcePath, line: first.linePos?.[0]?.line ?? null });
  }
  const where = makeWhere(doc, lineCounter, sourcePath);
  const workflow = doc.toJS();
  if (!isObject(workflow)) fail("yaml_parse", "workflow wajib mapping", where([]));

  validatePermissions(workflow.permissions, where, ["permissions"]);

  if (SECRET_REFERENCE_RE.test(text)) {
    fail("secret_reference", "workflow tidak boleh mereferensikan secrets.* atau secrets[...]", where([]));
  }
  const continueOnError = collectContinueOnError(workflow);
  if (continueOnError.length > 0) {
    fail("continue_on_error", "continue-on-error dilarang, baik true maupun ekspresi (gate tidak boleh dilewati)", where(continueOnError[0][0]));
  }

  const jobs = isObject(workflow.jobs) ? Object.keys(workflow.jobs) : [];
  for (const required of REQUIRED_JOBS) {
    if (!jobs.includes(required)) {
      fail("job_missing", "job wajib tidak ada: " + required + " (ada: " + jobs.join(",") + ")", where(["jobs"]));
    }
  }

  const uses = collectUses(workflow);
  for (const [path, value] of uses) {
    if (!PINNED_ACTION_RE.test(value)) {
      fail("uses_unpinned", "uses wajib dipin ke SHA 40 karakter: " + value, where(path));
    }
  }

  for (const [jobId, job] of jobEntries(workflow)) {
    if (job.permissions !== undefined) validatePermissions(job.permissions, where, ["jobs", jobId, "permissions"]);
  }

  const rust = isObject(workflow.jobs) && isObject(workflow.jobs.rust) ? workflow.jobs.rust : null;
  if (rust) validateRustJob(rust, where);
  validateTimeouts(workflow, where);

  return { file: sourcePath, jobs, usesPinned: uses.length, secretRefs: 0 };
}

export function validateCiFile(filePath) {
  const resolved = resolve(filePath);
  if (!existsSync(resolved)) {
    fail("file_missing", "workflow tidak ditemukan: " + resolved, { file: resolved });
  }
  return validateCiText(readTextFile(resolved), { sourcePath: resolved });
}

/** Pisahkan argumen posisional (path workflow) dari flag --file/--x=y. */
function splitArgv(argv) {
  const positional = [];
  const flags = [];
  for (let i = 0; i < argv.length; i += 1) {
    const arg = argv[i];
    if (arg.startsWith("--")) {
      flags.push(arg);
      if (!arg.includes("=") && i + 1 < argv.length && !argv[i + 1].startsWith("--")) {
        flags.push(argv[i + 1]);
        i += 1;
      }
      continue;
    }
    positional.push(arg);
  }
  return { positional, flags };
}

export function main(argv, io = { out: console.log, err: console.error }) {
  let summary;
  try {
    const { positional, flags } = splitArgv(argv);
    if (positional.length > 1) {
      fail("argv_invalid", "hanya satu path workflow posisional yang diterima (dapat " + positional.length + ")");
    }
    const args = parseArgs(flags);
    summary = validateCiFile(args.file ?? positional[0] ?? DEFAULT_WORKFLOW);
  } catch (error) {
    if (error instanceof ValidationError) {
      io.err("FAIL " + error.toString());
      return 1;
    }
    throw error;
  }
  io.out("OK jobs=" + summary.jobs.length + " uses_pinned=" + summary.usesPinned + " secrets_refs=" + summary.secretRefs);
  return 0;
}

if (process.argv[1] && import.meta.url === pathToFileURL(resolve(process.argv[1])).href) {
  process.exitCode = main(process.argv.slice(2));
}
