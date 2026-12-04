#!/usr/bin/env node
// check-chunk-size.mjs — gate ukuran chunk hasil build web (spec bagian 7.1).
//
// Kontrak: SETIAP berkas dist/assets/*.js wajib <= MAX_BYTES. Batas ini byte, bukan
// KiB: angka 500 kB milik Vite diperlakukan sebagai 500.000. Gate ini juga menolak
// dist yang tidak ada atau tanpa satu pun berkas .js, supaya build yang gagal tidak
// pernah terbaca sebagai "lulus tanpa pelanggaran".
import { readdirSync, statSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const HERE = dirname(fileURLToPath(import.meta.url));
export const DEFAULT_ASSET_DIR = resolve(HERE, "..", "dist", "assets");
export const MAX_BYTES = 500_000;

/** Daftar chunk .js di assetDir, terbesar lebih dulu (null bila direktori tidak ada). */
export function listChunks(assetDir) {
  let entries;
  try {
    entries = readdirSync(assetDir);
  } catch (error) {
    if (error.code === "ENOENT") return null;
    throw error;
  }
  return entries
    .filter((name) => name.endsWith(".js"))
    .map((name) => ({ file: name, bytes: statSync(join(assetDir, name)).size }))
    .sort((left, right) => (right.bytes - left.bytes) || (left.file < right.file ? -1 : left.file > right.file ? 1 : 0));
}

export function checkChunkSizes(options = {}) {
  const assetDir = options.assetDir ?? DEFAULT_ASSET_DIR;
  const maxBytes = options.maxBytes ?? MAX_BYTES;
  const chunks = listChunks(assetDir);
  if (chunks === null) {
    return { ok: false, reason: "dist_missing", assetDir, maxBytes, chunks: [], oversized: [], largest: 0 };
  }
  if (chunks.length === 0) {
    return { ok: false, reason: "no_js_asset", assetDir, maxBytes, chunks: [], oversized: [], largest: 0 };
  }
  const oversized = chunks.filter((chunk) => chunk.bytes > maxBytes);
  return {
    ok: oversized.length === 0,
    reason: oversized.length === 0 ? "ok" : "oversized",
    assetDir,
    maxBytes,
    chunks,
    oversized,
    largest: chunks[0].bytes,
  };
}

export function main(argv = process.argv.slice(2), io = { out: console.log, err: console.error }) {
  const assetDir = argv[0] ? resolve(argv[0]) : DEFAULT_ASSET_DIR;
  const result = checkChunkSizes({ assetDir });
  if (!result.ok) {
    if (result.reason === "dist_missing") {
      io.err("FAIL dist_missing: direktori aset tidak ada: " + assetDir);
    } else if (result.reason === "no_js_asset") {
      io.err("FAIL no_js_asset: tidak ada berkas .js di " + assetDir);
    } else {
      io.err("FAIL oversized: " + result.oversized.length + "/" + result.chunks.length + " chunk > " + result.maxBytes + " byte");
      for (const chunk of result.oversized) {
        io.err("  " + chunk.file + " " + chunk.bytes + " byte (+" + (chunk.bytes - result.maxBytes) + ")");
      }
    }
    return 1;
  }
  io.out("OK largest=" + result.largest + "B files=" + result.chunks.length);
  return 0;
}

if (process.argv[1] && import.meta.url === pathToFileURL(resolve(process.argv[1])).href) {
  process.exitCode = main(process.argv.slice(2));
}
