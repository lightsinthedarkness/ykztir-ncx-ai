#!/usr/bin/env node
// seed_fixtures.mjs — semai fixture SOP sintetis (v1/v2) ke direktori kerja.
// Idempoten: berkas yang isinya sudah sama dilewati, yang berbeda dipulihkan.
// Verifikasi sha256 + ukuran terhadap manifest sebelum menyalin apa pun.
import { createHash } from "node:crypto";
import { copyFileSync, existsSync, mkdirSync, readFileSync, statSync } from "node:fs";
import { dirname, isAbsolute, join, relative as relativePath, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { parseDocument } from "yaml";

import { ValidationError, fail, parseArgs, readTextFile } from "./lib/common.mjs";

const HERE = dirname(fileURLToPath(import.meta.url));
const REPO_ROOT = resolve(HERE, "../..");

export const FIXTURE_ROOT = join(REPO_ROOT, "evals", "fixtures", "sop");
export const DEFAULT_MANIFEST = join(FIXTURE_ROOT, "manifest.yaml");
export const DEFAULT_TARGET = join(REPO_ROOT, ".data", "eval-sop");

const SHA256_RE = /^[0-9a-f]{64}$/;

const isObject = (value) => typeof value === "object" && value !== null && !Array.isArray(value);

export function sha256File(filePath) {
  return createHash("sha256").update(readFileSync(filePath)).digest("hex");
}

/** Baca manifest fixture dan pastikan setiap entri menunjuk ke dalam direktori fixture. */
export function loadManifest(manifestPath = DEFAULT_MANIFEST) {
  const resolved = resolve(manifestPath);
  if (!existsSync(resolved)) {
    fail("manifest_missing", "manifest fixture tidak ditemukan: " + resolved, { file: resolved });
  }
  const doc = parseDocument(readTextFile(resolved), { prettyErrors: false });
  if (doc.errors.length > 0) {
    fail("manifest_invalid", doc.errors[0].message, { file: resolved });
  }
  const raw = doc.toJS();
  const entries = Array.isArray(raw) ? raw : isObject(raw) && Array.isArray(raw.documents) ? raw.documents : null;
  if (!entries) {
    fail("manifest_invalid", "manifest wajib array dokumen atau {documents: []}", { file: resolved });
  }
  const sopDir = isObject(raw) && typeof raw.sop_dir === "string" ? raw.sop_dir : ".";
  const root = resolve(dirname(resolved), sopDir);
  const seen = new Set();
  const normalized = entries.map((entry, index) => {
    const where = { file: resolved, path: "documents[" + index + "]" };
    if (!isObject(entry)) fail("manifest_invalid", "entri manifest wajib objek", where);
    if (typeof entry.filename !== "string" || entry.filename.length === 0) {
      fail("manifest_invalid", "entri manifest wajib punya filename", where);
    }
    const filePath = resolve(root, entry.filename);
    const relative = relativePath(root, filePath);
    if (relative.startsWith("..") || isAbsolute(entry.filename) || isAbsolute(relative)) {
      fail("manifest_traversal", "filename keluar dari direktori fixture: " + entry.filename, where);
    }
    if (seen.has(entry.filename)) {
      fail("manifest_invalid", "filename duplikat: " + entry.filename, where);
    }
    seen.add(entry.filename);
    if (typeof entry.sha256 !== "string" || !SHA256_RE.test(entry.sha256)) {
      fail("manifest_invalid", "sha256 wajib 64 hex: " + entry.filename, where);
    }
    if (!Number.isInteger(entry.bytes) || entry.bytes < 0) {
      fail("manifest_invalid", "bytes wajib integer >= 0: " + entry.filename, where);
    }
    if (!Number.isInteger(entry.version) || entry.version < 1) {
      fail("manifest_invalid", "version wajib integer >= 1: " + entry.filename, where);
    }
    return {
      filename: entry.filename,
      docId: entry.doc_id,
      segment: entry.segment,
      version: entry.version,
      sha256: entry.sha256,
      bytes: entry.bytes,
      path: filePath
    };
  });
  return { manifestPath: resolved, root, entries: normalized };
}

/** Verifikasi isi fixture terhadap manifest; melempar pada ketidakcocokan pertama. */
export function verifyFixtures({ manifestPath = DEFAULT_MANIFEST } = {}) {
  const manifest = loadManifest(manifestPath);
  let bytes = 0;
  for (const entry of manifest.entries) {
    if (!existsSync(entry.path)) {
      fail("fixture_missing", "berkas fixture tidak ada: " + entry.filename, { file: entry.path });
    }
    const size = statSync(entry.path).size;
    if (size !== entry.bytes) {
      fail("size_mismatch", "ukuran " + entry.filename + " " + size + " != manifest " + entry.bytes, { file: entry.path });
    }
    const digest = sha256File(entry.path);
    if (digest !== entry.sha256) {
      fail("sha256_mismatch", "sha256 " + entry.filename + " berubah: " + digest, { file: entry.path });
    }
    bytes += size;
  }
  return { files: manifest.entries.length, bytes, manifest };
}

/** Semai fixture ke targetRoot; berkas yang sudah identik dilewati. */
export function seedFixtures({ manifestPath = DEFAULT_MANIFEST, targetRoot = DEFAULT_TARGET } = {}) {
  const verified = verifyFixtures({ manifestPath });
  const target = resolve(targetRoot);
  let copied = 0;
  let skipped = 0;
  for (const entry of verified.manifest.entries) {
    const destination = join(target, entry.filename);
    if (existsSync(destination)) {
      const size = statSync(destination).size;
      if (size === entry.bytes && sha256File(destination) === entry.sha256) {
        skipped += 1;
        continue;
      }
    }
    mkdirSync(dirname(destination), { recursive: true });
    copyFileSync(entry.path, destination);
    copied += 1;
  }
  return { files: verified.files, bytes: verified.bytes, copied, skipped, target };
}

export function main(argv, io = { out: console.log, err: console.error }) {
  try {
    const args = parseArgs(argv, { switches: ["check"] });
    if (args.check) {
      const summary = verifyFixtures({ manifestPath: args.manifest ?? DEFAULT_MANIFEST });
      io.out("OK check files=" + summary.files + " bytes=" + summary.bytes);
      return 0;
    }
    const summary = seedFixtures({ manifestPath: args.manifest ?? DEFAULT_MANIFEST, targetRoot: args.target ?? DEFAULT_TARGET });
    io.out("OK seed files=" + summary.files + " copied=" + summary.copied + " skipped=" + summary.skipped);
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
  process.exitCode = main(process.argv.slice(2));
}
