#!/usr/bin/env node
// validate_ci.mjs — offline validator for .github/workflows/ci.yml (spec bagian 6.1/6.2).
// Rules enforced here: permissions contents:read, every uses: pinned to a 40-char
// SHA, zero secrets.* references, the four required jobs, and no continue-on-error.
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
const SECRET_REFERENCE_RE = /\bsecrets\./;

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

function validatePermissions(permissions, where) {
  if (!isObject(permissions)) {
    fail("permissions_invalid", "permissions wajib mapping dengan contents: read (dapat " + JSON.stringify(permissions) + ")", where(["permissions"]));
  }
  const keys = Object.keys(permissions);
  if (keys.length !== 1 || keys[0] !== "contents") {
    fail("permissions_invalid", "permissions hanya boleh berisi contents (dapat: " + keys.join(",") + ")", where(["permissions"]));
  }
  if (permissions.contents !== "read") {
    fail("permissions_invalid", "permissions.contents wajib read (dapat " + JSON.stringify(permissions.contents) + ")", where(["permissions", "contents"]));
  }
}

function collectUses(workflow) {
  const found = [];
  const jobs = isObject(workflow.jobs) ? workflow.jobs : {};
  for (const [jobId, job] of Object.entries(jobs)) {
    if (!isObject(job)) continue;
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

function collectContinueOnError(workflow) {
  const found = [];
  const jobs = isObject(workflow.jobs) ? workflow.jobs : {};
  for (const [jobId, job] of Object.entries(jobs)) {
    if (!isObject(job)) continue;
    if (job["continue-on-error"] === true) found.push([["jobs", jobId, "continue-on-error"]]);
    const steps = Array.isArray(job.steps) ? job.steps : [];
    steps.forEach((step, index) => {
      if (isObject(step) && step["continue-on-error"] === true) {
        found.push([["jobs", jobId, "steps", index, "continue-on-error"]]);
      }
    });
  }
  return found;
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

  validatePermissions(workflow.permissions, where);

  if (SECRET_REFERENCE_RE.test(text)) {
    fail("secret_reference", "workflow tidak boleh mereferensikan secrets.*", where([]));
  }
  const continueOnError = collectContinueOnError(workflow);
  if (continueOnError.length > 0) {
    fail("continue_on_error", "continue-on-error: true dilarang (gate tidak boleh dilewati)", where(continueOnError[0][0]));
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

  return { file: sourcePath, jobs, usesPinned: uses.length, secretRefs: 0 };
}

export function validateCiFile(filePath) {
  const resolved = resolve(filePath);
  if (!existsSync(resolved)) {
    fail("file_missing", "workflow tidak ditemukan: " + resolved, { file: resolved });
  }
  return validateCiText(readTextFile(resolved), { sourcePath: resolved });
}

export function main(argv, io = { out: console.log, err: console.error }) {
  let summary;
  try {
    const args = parseArgs(argv);
    summary = validateCiFile(args.file ?? DEFAULT_WORKFLOW);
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

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  process.exitCode = main(process.argv.slice(2));
}
