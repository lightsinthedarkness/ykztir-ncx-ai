#!/usr/bin/env node
// seed_fixtures.mjs — semai fixture SOP sintetis (v1/v2) ke direktori kerja.
// Idempoten: berkas yang isinya sudah sama dilewati, yang berbeda dipulihkan.
// Verifikasi sha256 + ukuran terhadap manifest sebelum menyalin apa pun.
import { spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { copyFileSync, existsSync, mkdirSync, readFileSync, statSync } from "node:fs";
import { dirname, isAbsolute, join, relative as relativePath, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { parseDocument } from "yaml";

import { describeApiError } from "./ingest_domain_pack.mjs";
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
      const hasCrlf = readFileSync(entry.path).includes(Buffer.from("\r\n"));
      const hint = hasCrlf ? " (terdeteksi CRLF; pastikan checkout LF via .gitattributes)" : "";
      fail("size_mismatch", "ukuran " + entry.filename + " " + size + " != manifest " + entry.bytes + hint, { file: entry.path });
    }
    const digest = sha256File(entry.path);
    if (digest !== entry.sha256) {
      const hasCrlf = readFileSync(entry.path).includes(Buffer.from("\r\n"));
      const hint = hasCrlf ? " (terdeteksi CRLF; pastikan checkout LF via .gitattributes)" : "";
      fail("sha256_mismatch", "sha256 " + entry.filename + " berubah: " + digest + hint, { file: entry.path });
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


// ---------------------------------------------------------------------------
// C2: semai fixture ke API (CLI sop-ingestion + Admin ingest-results)
// ---------------------------------------------------------------------------

/** Opsi proses kanonis: tanpa shell, agar argv tidak diinterpretasikan ulang. */
export const SPAWN_OPTIONS = Object.freeze({ shell: false });
export const INGEST_BIN = Object.freeze({ command: "cargo", args: ["run", "-q", "-p", "sop-ingestion", "--"] });
export const DEFAULT_API_OUT = join(REPO_ROOT, ".data", "eval-sop-api");
export const DEFAULT_TIMEOUT_MS = 30_000;

/** argv CLI sop-ingestion untuk satu berkas fixture (tanpa shell). */
export function buildIngestArgs({ file, docId, segment, version, outDir, sourceType = "sop" }) {
  return [
    "ingest",
    "--file",
    file,
    "--segment",
    segment,
    "--version",
    String(version),
    "--source-type",
    sourceType,
    "--doc-id",
    docId,
    "--output-dir",
    outDir
  ];
}

function defaultRunner(args, { cwd = process.cwd(), timeout } = {}) {
  return spawnSync(INGEST_BIN.command, [...INGEST_BIN.args, ...args], {
    cwd,
    encoding: "utf8",
    maxBuffer: 16 * 1024 * 1024,
    timeout,
    ...SPAWN_OPTIONS
  });
}

/** Jalankan CLI ingest; exit non-zero = cli_failed (tidak ada hasil yang didaftarkan). */
export function runIngestCli({ args, runner = defaultRunner, cwd, timeoutMs } = {}) {
  const run = runner(args, { ...SPAWN_OPTIONS, cwd, timeout: timeoutMs });
  if (!run || run.status !== 0) {
    const detail = String((run && (run.stderr || run.stdout)) || "").trim().slice(0, 400);
    fail("cli_failed", "sop-ingestion gagal (exit " + (run && run.status) + "): " + detail);
  }
  return run;
}

/** Baca dan validasi ingest_result.json terhadap entri manifest. */
export function readIngestResult(outDir, expected) {
  const path = join(outDir, "ingest_result.json");
  if (!existsSync(path)) {
    fail("cli_output_missing", "ingest_result.json tidak ditemukan: " + path, { file: path });
  }
  let result;
  try {
    result = JSON.parse(readTextFile(path));
  } catch (error) {
    fail("result_invalid", "ingest_result.json bukan JSON: " + error.message, { file: path });
  }
  const metadata = isObject(result) && isObject(result.metadata) ? result.metadata : null;
  if (!metadata) fail("result_invalid", "ingest_result tanpa metadata", { file: path });
  if (expected) {
    if (metadata.doc_id !== expected.docId) {
      fail("doc_id_mismatch", "doc_id " + metadata.doc_id + " != manifest " + expected.docId, { file: path });
    }
    if (Number(metadata.doc_version) !== Number(expected.version)) {
      fail("version_mismatch", "doc_version " + metadata.doc_version + " != manifest " + expected.version, { file: path });
    }
    if (metadata.source_type !== "sop") {
      fail("source_type_mismatch", "source_type " + metadata.source_type + " != sop", { file: path });
    }
  }
  if (!Array.isArray(result.chunks) || result.chunks.length === 0) {
    fail("result_invalid", "ingest_result tanpa chunk", { file: path });
  }
  return result;
}

const endpoint = (baseUrl, path) => String(baseUrl).replace(/\/+$/, "") + path;

async function readJson(response) {
  try {
    return await response.json();
  } catch {
    return null;
  }
}

/** Login admin; token tidak pernah lewat argv. */
export async function loginAdmin({ baseUrl, username, password, fetchImpl = fetch, timeoutMs = DEFAULT_TIMEOUT_MS }) {
  if (!username || !password) {
    fail("credentials_missing", "butuh TRIAGE_EVAL_ADMIN_USERNAME dan TRIAGE_EVAL_ADMIN_PASSWORD");
  }
  const response = await fetchImpl(endpoint(baseUrl, "/api/v1/auth/login"), {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ username, password }),
    signal: AbortSignal.timeout(timeoutMs)
  });
  const body = await readJson(response);
  if (response.status !== 200) {
    fail("login_failed", "login admin gagal: " + describeApiError(response.status, body));
  }
  const token = isObject(body) ? body.access_token : null;
  if (typeof token !== "string" || token.length === 0) {
    fail("login_failed", "login admin tidak mengembalikan access_token");
  }
  return token;
}

/** Telusuri seluruh halaman GET /api/v1/admin/documents -> Map doc_id => active_version. */
export async function listDocuments({ baseUrl, token, sourceType = "sop", fetchImpl = fetch, timeoutMs = DEFAULT_TIMEOUT_MS }) {
  const versions = new Map();
  let cursor = null;
  for (let page = 0; page < 50; page += 1) {
    const url = new URL(endpoint(baseUrl, "/api/v1/admin/documents"));
    url.searchParams.set("source_type", sourceType);
    url.searchParams.set("limit", "100");
    if (cursor) url.searchParams.set("cursor", cursor);
    const response = await fetchImpl(url.toString(), {
      method: "GET",
      headers: { authorization: "Bearer " + token },
      signal: AbortSignal.timeout(timeoutMs)
    });
    const body = await readJson(response);
    if (response.status !== 200) {
      fail("api_failed", "daftar dokumen gagal: " + describeApiError(response.status, body));
    }
    const items = isObject(body) && Array.isArray(body.items) ? body.items : [];
    for (const item of items) {
      if (isObject(item) && typeof item.doc_id === "string") {
        versions.set(item.doc_id, Number(item.active_version));
      }
    }
    cursor = isObject(body) && typeof body.next_cursor === "string" && body.next_cursor.length > 0 ? body.next_cursor : null;
    if (!cursor) break;
  }
  return versions;
}

/** POST ingest-results: hanya 201 diterima; 409 dengan angka = sudah diterapkan. */
export async function registerIngest({ baseUrl, token, ingest, docId, fetchImpl = fetch, timeoutMs = DEFAULT_TIMEOUT_MS }) {
  const response = await fetchImpl(endpoint(baseUrl, "/api/v1/admin/ingest-results"), {
    method: "POST",
    headers: { "content-type": "application/json", authorization: "Bearer " + token },
    body: JSON.stringify({ ingest, allow_version_rollback: false }),
    signal: AbortSignal.timeout(timeoutMs)
  });
  if (response.status === 201) return { status: 201 };
  const body = await readJson(response);
  if (response.status === 401 || response.status === 403) {
    fail("api_unauthorized", "API menolak kredensial admin untuk " + docId + ": " + describeApiError(response.status, body));
  }
  if (response.status === 409) {
    const error = isObject(body) && isObject(body.error) ? body.error : {};
    const details = isObject(error.details) ? error.details : {};
    const registry = details.registry_version;
    const incoming = details.incoming_version;
    if (
      error.code === "STALE_VERSION_REJECTED" &&
      typeof registry === "number" &&
      typeof incoming === "number" &&
      registry >= incoming
    ) {
      return { status: 409 };
    }
    fail("stale_version_invalid", "409 bukan bukti versi sudah diterapkan untuk " + docId + ": " + describeApiError(response.status, body));
  }
  fail("api_failed", "registrasi " + docId + " gagal: " + describeApiError(response.status, body));
}

/**
 * Semai fixture ke API: lewati dokumen yang versinya sudah aktif, jalankan CLI untuk
 * sisanya, daftarkan hasilnya, lalu verifikasi ulang lewat daftar dokumen.
 */
export async function seedToApi({
  baseUrl,
  docs,
  token,
  username,
  password,
  fixtureRoot = FIXTURE_ROOT,
  outDir = DEFAULT_API_OUT,
  fetchImpl = fetch,
  runner = defaultRunner,
  timeoutMs = DEFAULT_TIMEOUT_MS
} = {}) {
  if (!baseUrl) fail("credentials_missing", "butuh --base-url atau TRIAGE_EVAL_BASE_URL");
  if (!Array.isArray(docs) || docs.length === 0) fail("manifest_invalid", "butuh daftar dokumen fixture");
  let accessToken = token;
  if (!accessToken) accessToken = await loginAdmin({ baseUrl, username, password, fetchImpl, timeoutMs });
  const target = resolve(outDir);
  const before = await listDocuments({ baseUrl, token: accessToken, fetchImpl, timeoutMs });
  let created = 0;
  let skipped = 0;
  for (const doc of docs) {
    const version = Number(doc.version);
    const current = before.get(doc.docId);
    if (Number.isFinite(current) && current >= version) {
      skipped += 1;
      continue;
    }
    const docOut = join(target, doc.docId + "-v" + version);
    mkdirSync(docOut, { recursive: true });
    const args = buildIngestArgs({
      file: join(resolve(fixtureRoot), doc.filename),
      docId: doc.docId,
      segment: String(doc.segment).toLowerCase(),
      version,
      outDir: docOut
    });
    runIngestCli({ args, runner, timeoutMs });
    const result = readIngestResult(docOut, doc);
    const registered = await registerIngest({ baseUrl, token: accessToken, ingest: result, docId: doc.docId, fetchImpl, timeoutMs });
    // 409 STALE_VERSION_REJECTED yang sah berarti versi sudah diterapkan: hitung skipped, bukan created.
    if (registered.status === 409) skipped += 1;
    else created += 1;
  }
  const after = await listDocuments({ baseUrl, token: accessToken, fetchImpl, timeoutMs });
  let verified = 0;
  for (const doc of docs) {
    const current = after.get(doc.docId);
    if (Number.isFinite(current) && current >= Number(doc.version)) verified += 1;
  }
  if (verified !== docs.length) {
    fail(
      "verify_failed",
      "hanya " + verified + "/" + docs.length + " dokumen aktif sesuai manifest setelah registrasi",
      { file: target }
    );
  }
  return { created, skipped, verified, total: docs.length };
}

/** Entry point mode --api (async; dipisah agar main tetap sinkron). */
export async function mainApi(argv, io = { out: console.log, err: console.error }) {
  try {
    const args = parseArgs(argv, { switches: ["api"] });
    const baseUrl = args["base-url"] ?? process.env.TRIAGE_EVAL_BASE_URL;
    const manifest = loadManifest(args.manifest ?? DEFAULT_MANIFEST);
    const docs = manifest.entries.map((entry) => ({
      docId: entry.docId,
      segment: entry.segment,
      version: entry.version,
      filename: entry.filename
    }));
    const summary = await seedToApi({
      baseUrl,
      docs,
      token: process.env.TRIAGE_EVAL_ADMIN_TOKEN,
      username: process.env.TRIAGE_EVAL_ADMIN_USERNAME,
      password: process.env.TRIAGE_EVAL_ADMIN_PASSWORD,
      fixtureRoot: manifest.root,
      outDir: args.out ?? DEFAULT_API_OUT
    });
    io.out("OK api created=" + summary.created + " skipped=" + summary.skipped + " verified=" + summary.verified);
    return 0;
  } catch (error) {
    if (error instanceof ValidationError) {
      io.err("FAIL " + error.toString());
      return 1;
    }
    throw error;
  }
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
  const argv = process.argv.slice(2);
  if (argv.includes("--api")) {
    process.exitCode = await mainApi(argv);
  } else {
    process.exitCode = main(argv);
  }
}
