#!/usr/bin/env node
// ingest_domain_pack.mjs — jalankan CLI sop-ingestion untuk 4 dokumen domain pack,
// verifikasi kontrak ingest_result.json, lalu daftarkan hasilnya ke API (opsional).
// Dipakai di VM (butuh cargo + API hidup); logika murni dapat diuji tanpa spawn.
import { spawnSync } from "node:child_process";
import { join, resolve } from "node:path";
import { pathToFileURL } from "node:url";

import { ValidationError, fail, parseArgs, readTextFile } from "./lib/common.mjs";

export const PACK_DIR = "knowledge/domain-pack";

/** Empat dokumen kanonik (spec bagian 3.1). */
export const PACK_DOCS = [
  { file: "ncx-glossary.md", docId: "dp-ncx-glossary" },
  { file: "siebel16-components.md", docId: "dp-siebel16-components" },
  { file: "oracle12c-schema-catalog.md", docId: "dp-oracle12c-schema-catalog" },
  { file: "verified-reference-templates.md", docId: "dp-verified-reference-templates" }
];

const SEGMENT = "GENERAL";
const VERSION = 1;
const CLI_KEYWORD_RE = /(?:^|\n)[ \t]*(?:srvrmgr|SELECT|keytool|systemctl)\b/;

const isObject = (value) => typeof value === "object" && value !== null && !Array.isArray(value);

/** Argumen CLI kanonis; --source-type memakai bentuk kebab dari clap ValueEnum. */
export function buildCliArgs({ file, docId, outDir, segment = SEGMENT, version = VERSION }) {
  return [
    "ingest",
    "--file",
    file,
    "--segment",
    segment,
    "--version",
    String(version),
    "--source-type",
    "domain-pack",
    "--doc-id",
    docId,
    "--output-dir",
    outDir
  ];
}

/** Validasi satu ingest_result.json terhadap kontrak Task 1; melempar ValidationError. */
export function assertIngestResult(result, { docId, segment = SEGMENT, version = VERSION, sourcePath = null } = {}) {
  const where = { file: sourcePath, path: "metadata" };
  if (!isObject(result)) fail("result_invalid", "ingest_result bukan objek", where);
  const metadata = result.metadata;
  if (!isObject(metadata)) fail("result_invalid", "metadata tidak ada", where);
  if (metadata.source_type !== "domain_pack") {
    fail("source_type_mismatch", "metadata.source_type wajib domain_pack (dapat " + JSON.stringify(metadata.source_type) + ")", where);
  }
  if (metadata.segment !== segment) {
    fail("segment_mismatch", "metadata.segment wajib " + segment + " (dapat " + JSON.stringify(metadata.segment) + ")", where);
  }
  if (metadata.doc_id !== docId) {
    fail("doc_id_mismatch", "metadata.doc_id wajib " + docId + " (dapat " + JSON.stringify(metadata.doc_id) + ")", where);
  }
  if (Number(metadata.doc_version) !== version) {
    fail("version_mismatch", "metadata.doc_version wajib " + version + " (dapat " + JSON.stringify(metadata.doc_version) + ")", where);
  }
  if (Array.isArray(result.assets) && result.assets.length > 0) {
    fail("assets_not_empty", "assets wajib kosong untuk domain pack (dapat " + result.assets.length + ")", { file: sourcePath, path: "assets" });
  }
  if (!Array.isArray(result.chunks) || result.chunks.length === 0) {
    fail("result_invalid", "chunks wajib array tidak kosong", { file: sourcePath, path: "chunks" });
  }
  let codeChunks = 0;
  result.chunks.forEach((chunk, index) => {
    const at = { file: sourcePath, path: "chunks[" + index + "]" };
    if (!isObject(chunk)) fail("result_invalid", "chunk bukan objek", at);
    if (chunk.oversized_atomic_split === true) {
      fail("atomic_split", "blok atomik terpecah (oversized_atomic_split=true) pada chunk " + (chunk.chunk_id ?? index), at);
    }
    if (chunk.source_type !== undefined && chunk.source_type !== "domain_pack") {
      fail("source_type_mismatch", "chunk.source_type wajib domain_pack", at);
    }
    const content = typeof chunk.content === "string" ? chunk.content : "";
    if (CLI_KEYWORD_RE.test(content)) {
      codeChunks += 1;
      if (chunk.has_code_or_cli !== true) {
        fail("code_block_not_cli", "blok kode/CLI tidak ditandai has_code_or_cli pada chunk " + (chunk.chunk_id ?? index), at);
      }
    }
  });
  return {
    docId,
    chunks: result.chunks.length,
    codeChunks,
    assets: Array.isArray(result.assets) ? result.assets.length : 0
  };
}

function defaultRunner(args, { cwd = process.cwd() } = {}) {
  return spawnSync("cargo", ["run", "-q", "-p", "sop-ingestion", "--", ...args], {
    cwd,
    encoding: "utf8",
    maxBuffer: 16 * 1024 * 1024
  });
}

function defaultReadResult(outDir) {
  return JSON.parse(readTextFile(join(outDir, "ingest_result.json")));
}

/** Jalankan CLI untuk setiap dokumen lalu verifikasi hasilnya. */
export async function ingestAll({
  docs = PACK_DOCS,
  packDir = PACK_DIR,
  outRoot = ".data/domain-pack",
  runner = defaultRunner,
  readResult = defaultReadResult
} = {}) {
  const summaries = [];
  for (const doc of docs) {
    const file = join(packDir, doc.file);
    const outDir = join(outRoot, doc.docId);
    const args = buildCliArgs({ file, docId: doc.docId, outDir });
    const run = await runner(args, { cwd: process.cwd() });
    if (!run || run.status !== 0) {
      const stderr = (run && (run.stderr || run.stdout)) || "";
      fail("cli_failed", "sop-ingestion gagal untuk " + doc.file + " (exit " + (run && run.status) + "): " + String(stderr).trim().slice(0, 400));
    }
    const result = await readResult(outDir);
    const summary = assertIngestResult(result, { docId: doc.docId, sourcePath: join(outDir, "ingest_result.json") });
    summaries.push({ ...summary, outDir, result });
  }
  return summaries;
}

/** Daftarkan hasil ingest ke API; 201 = dibuat, 409 dengan registry >= incoming = sudah diterapkan. */
export async function registerResults({ baseUrl, token, results, fetchImpl = fetch }) {
  const created = [];
  const skipped = [];
  for (const entry of results) {
    const url = String(baseUrl).replace(/\/+$/, "") + "/api/v1/admin/ingest-results";
    const response = await fetchImpl(url, {
      method: "POST",
      headers: { "content-type": "application/json", authorization: "Bearer " + token },
      body: JSON.stringify({ ingest: entry.result, allow_version_rollback: false })
    });
    const status = response.status;
    if (status === 201 || status === 200) {
      created.push(entry.docId);
      continue;
    }
    if (status === 401 || status === 403) {
      fail("api_unauthorized", "API menolak kredensial admin (HTTP " + status + ") untuk " + entry.docId);
    }
    if (status === 409) {
      let body = {};
      try {
        body = await response.json();
      } catch {
        body = {};
      }
      const error = body && body.error ? body.error : {};
      const details = error.details || {};
      const registry = Number(details.registry_version);
      const incoming = Number(details.incoming_version);
      if (error.code === "STALE_VERSION_REJECTED" && Number.isFinite(registry) && Number.isFinite(incoming) && registry >= incoming) {
        skipped.push(entry.docId);
        continue;
      }
      fail("stale_version", "409 tanpa registry >= incoming untuk " + entry.docId + ": " + JSON.stringify(error));
    }
    fail("api_failed", "registrasi " + entry.docId + " gagal (HTTP " + status + ")");
  }
  return { created: created.length, skipped: skipped.length, entries: created.concat(skipped) };
}

export async function main(argv, io = { out: console.log, err: console.error }) {
  try {
    const args = parseArgs(argv, { switches: ["skip-api"] });
    const summaries = await ingestAll({
      packDir: args.dir ?? PACK_DIR,
      outRoot: args["out-root"] ?? ".data/domain-pack"
    });
    for (const summary of summaries) {
      io.out(
        "OK ingest doc_id=" + summary.docId + " chunks=" + summary.chunks + " code_chunks=" + summary.codeChunks + " assets=" + summary.assets
      );
    }
    if (args["skip-api"]) {
      io.out("SKIP api (--skip-api)");
      return 0;
    }
    const baseUrl = args["base-url"] ?? process.env.TRIAGE_EVAL_BASE_URL;
    const token = args.token ?? process.env.TRIAGE_EVAL_ADMIN_TOKEN;
    if (!baseUrl || !token) {
      fail("credentials_missing", "butuh --base-url/--token atau TRIAGE_EVAL_BASE_URL/TRIAGE_EVAL_ADMIN_TOKEN");
    }
    const registered = await registerResults({ baseUrl, token, results: summaries });
    io.out("OK register created=" + registered.created + " skipped=" + registered.skipped);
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
  main(process.argv.slice(2)).then((code) => {
    process.exitCode = code;
  });
}
