// Langkah A (F5) — unit test untuk ingest_domain_pack.mjs (I3):
// idempotensi GET /admin/documents, hanya 201 Created, login admin, dan
// penanganan 409 STALE_VERSION_REJECTED yang ketat.
import test from "node:test";
import assert from "node:assert/strict";

import {
  PACK_DOCS,
  assertIngestResult,
  buildCliArgs,
  describeApiError,
  ingestAll,
  listDomainPackDocuments,
  loginAdmin,
  registerResults
} from "../scripts/ingest_domain_pack.mjs";

const chunk = (over = {}) => ({
  chunk_id: "c-1",
  chunk_index: 0,
  doc_id: "dp-ncx-glossary",
  source_filename: "ncx-glossary.md",
  source_file_sha256: "a".repeat(64),
  segment: "GENERAL",
  source_type: "domain_pack",
  doc_version: 1,
  is_active: true,
  valid_from: "2026-12-02T00:00:00Z",
  valid_until: null,
  role_acl: ["ebis_agent"],
  section_path: ["Glosarium"],
  section_heading: "Glosarium",
  content: "istilah",
  has_code_or_cli: false,
  oversized_atomic_split: false,
  asset_ids: [],
  asset_captions: [],
  content_sha256: "b".repeat(64),
  ...over
});

const result = (over = {}) => ({
  metadata: {
    doc_id: "dp-ncx-glossary",
    source_filename: "ncx-glossary.md",
    source_file_sha256: "a".repeat(64),
    segment: "GENERAL",
    source_type: "domain_pack",
    doc_version: 1,
    is_active: true,
    valid_from: "2026-12-02T00:00:00Z",
    valid_until: null,
    role_acl: ["ebis_agent"]
  },
  chunks: [chunk(), chunk({ chunk_id: "c-2", chunk_index: 1, content: "srvrmgr /g <GATEWAY_ALIAS>\nlist comp", has_code_or_cli: true })],
  assets: [],
  ...over
});

const entry = () => ({ docId: "dp-ncx-glossary", result: result() });
const jsonResponse = (status, body) => ({ status, ok: status < 400, json: async () => body });
const codeOf = (fn) => {
  try {
    fn();
  } catch (error) {
    return error.code;
  }
  return null;
};
const rejectionCode = async (promise) => {
  try {
    await promise;
  } catch (error) {
    return error.code;
  }
  return null;
};

test("buildCliArgs memakai source-type domain-pack dan doc-id eksplisit", () => {
  const args = buildCliArgs({ file: "knowledge/domain-pack/ncx-glossary.md", docId: "dp-ncx-glossary", outDir: ".data/dp" });
  assert.deepEqual(args, [
    "ingest",
    "--file",
    "knowledge/domain-pack/ncx-glossary.md",
    "--segment",
    "GENERAL",
    "--version",
    "1",
    "--source-type",
    "domain-pack",
    "--doc-id",
    "dp-ncx-glossary",
    "--output-dir",
    ".data/dp"
  ]);
});

test("menerima ingest_result yang sesuai kontrak", () => {
  const summary = assertIngestResult(result(), { docId: "dp-ncx-glossary" });
  assert.equal(summary.docId, "dp-ncx-glossary");
  assert.equal(summary.chunks, 2);
  assert.equal(summary.codeChunks, 1);
  assert.equal(summary.assets, 0);
});

test("menolak source_type selain domain_pack", () => {
  const bad = result({ metadata: { ...result().metadata, source_type: "sop" } });
  assert.equal(codeOf(() => assertIngestResult(bad, { docId: "dp-ncx-glossary" })), "source_type_mismatch");
});

test("menolak segment selain GENERAL", () => {
  const bad = result({ metadata: { ...result().metadata, segment: "EBIS" } });
  assert.equal(codeOf(() => assertIngestResult(bad, { docId: "dp-ncx-glossary" })), "segment_mismatch");
});

test("menolak doc_id yang tidak cocok", () => {
  const bad = result({ metadata: { ...result().metadata, doc_id: "dp-lain" } });
  assert.equal(codeOf(() => assertIngestResult(bad, { docId: "dp-ncx-glossary" })), "doc_id_mismatch");
});

test("menolak assets yang tidak kosong", () => {
  const bad = result({ assets: [{ asset_id: "a-1" }] });
  assert.equal(codeOf(() => assertIngestResult(bad, { docId: "dp-ncx-glossary" })), "assets_not_empty");
});

test("menolak blok atomik yang dipecah", () => {
  const bad = result({ chunks: [chunk({ oversized_atomic_split: true })] });
  assert.equal(codeOf(() => assertIngestResult(bad, { docId: "dp-ncx-glossary" })), "atomic_split");
});

test("menolak blok kode yang tidak ditandai has_code_or_cli", () => {
  const bad = result({ chunks: [chunk({ content: "srvrmgr /g x", has_code_or_cli: false })] });
  assert.equal(codeOf(() => assertIngestResult(bad, { docId: "dp-ncx-glossary" })), "code_block_not_cli");
});

test("ingestAll menjalankan CLI satu kali per dokumen", async () => {
  const calls = [];
  const runner = (args) => {
    calls.push(args);
    return { status: 0, stdout: "OK", stderr: "" };
  };
  const readResult = (outDir) => {
    const docId = String(outDir).split(/[\\/]/).pop();
    return result({ metadata: { ...result().metadata, doc_id: docId } });
  };
  const summaries = await ingestAll({ runner, outRoot: ".data/dp", readResult });
  assert.equal(summaries.length, 4);
  assert.equal(calls.length, 4);
  assert.deepEqual(summaries.map((s) => s.docId).sort(), PACK_DOCS.map((d) => d.docId).sort());
});

test("ingestAll menggagalkan CLI non-zero sebagai cli_failed", async () => {
  const runner = () => ({ status: 101, stdout: "", stderr: "boom" });
  assert.equal(
    await rejectionCode(ingestAll({ runner, outRoot: ".data/dp", readResult: () => result() })),
    "cli_failed"
  );
});

test("registerResults menerima 201 Created", async () => {
  const fetchImpl = async () => jsonResponse(201, { doc_id: "dp-ncx-glossary" });
  const out = await registerResults({ baseUrl: "http://127.0.0.1:9", token: "t", results: [entry()], fetchImpl });
  assert.equal(out.created, 1);
  assert.equal(out.skipped, 0);
});

test("registerResults menolak 200 (kontrak wajib 201)", async () => {
  const fetchImpl = async () => jsonResponse(200, { doc_id: "dp-ncx-glossary" });
  assert.equal(
    await rejectionCode(registerResults({ baseUrl: "http://127.0.0.1:9", token: "t", results: [entry()], fetchImpl })),
    "api_failed"
  );
});

test("registerResults melewati POST bila active_version >= incoming", async () => {
  let called = 0;
  const fetchImpl = async () => {
    called += 1;
    return jsonResponse(201, {});
  };
  const out = await registerResults({
    baseUrl: "http://127.0.0.1:9",
    token: "t",
    results: [entry()],
    activeVersions: new Map([["dp-ncx-glossary", 1]]),
    fetchImpl
  });
  assert.equal(called, 0);
  assert.equal(out.skipped, 1);
});

test("registerResults memperlakukan 409 dengan registry >= incoming sebagai sudah diterapkan", async () => {
  const fetchImpl = async () =>
    jsonResponse(409, { error: { code: "STALE_VERSION_REJECTED", details: { registry_version: 1, incoming_version: 1 } } });
  const out = await registerResults({ baseUrl: "http://127.0.0.1:9", token: "t", results: [entry()], fetchImpl });
  assert.equal(out.created, 0);
  assert.equal(out.skipped, 1);
});

test("registerResults menolak registry_version bertipe string", async () => {
  const fetchImpl = async () =>
    jsonResponse(409, { error: { code: "STALE_VERSION_REJECTED", details: { registry_version: "1", incoming_version: 1 } } });
  assert.equal(
    await rejectionCode(registerResults({ baseUrl: "http://127.0.0.1:9", token: "t", results: [entry()], fetchImpl })),
    "stale_version"
  );
});

test("registerResults menolak 409 dengan registry < incoming", async () => {
  const fetchImpl = async () =>
    jsonResponse(409, { error: { code: "STALE_VERSION_REJECTED", details: { registry_version: 0, incoming_version: 2 } } });
  assert.equal(
    await rejectionCode(registerResults({ baseUrl: "http://127.0.0.1:9", token: "t", results: [entry()], fetchImpl })),
    "stale_version"
  );
});

test("registerResults memetakan 401 ke api_unauthorized", async () => {
  const fetchImpl = async () => jsonResponse(401, { error: { code: "UNAUTHORIZED" } });
  assert.equal(
    await rejectionCode(registerResults({ baseUrl: "http://127.0.0.1:9", token: "t", results: [entry()], fetchImpl })),
    "api_unauthorized"
  );
});

test("listDomainPackDocuments mengikuti next_cursor sampai habis", async () => {
  const pages = [
    jsonResponse(200, { items: [{ doc_id: "dp-a", active_version: 1 }], next_cursor: "c1" }),
    jsonResponse(200, { items: [{ doc_id: "dp-b", active_version: 2 }], next_cursor: null })
  ];
  const seen = [];
  const fetchImpl = async (url) => {
    seen.push(url);
    return pages.shift();
  };
  const versions = await listDomainPackDocuments({ baseUrl: "http://127.0.0.1:9", token: "t", fetchImpl });
  assert.equal(versions.get("dp-a"), 1);
  assert.equal(versions.get("dp-b"), 2);
  assert.equal(seen.length, 2);
  assert.match(seen[1], /cursor=c1/);
});

test("loginAdmin mengembalikan access_token", async () => {
  const fetchImpl = async (url) => {
    assert.match(url, /\/api\/v1\/auth\/login$/);
    return jsonResponse(200, { access_token: "jwt-abc" });
  };
  const token = await loginAdmin({ baseUrl: "http://127.0.0.1:9", username: "admin", password: "s3cret", fetchImpl });
  assert.equal(token, "jwt-abc");
});

test("loginAdmin gagal tanpa kredensial", async () => {
  assert.equal(await rejectionCode(loginAdmin({ baseUrl: "http://127.0.0.1:9", fetchImpl: async () => jsonResponse(200, {}) })), "credentials_missing");
});

test("describeApiError menampilkan request_id", () => {
  const message = describeApiError(500, { error: { code: "INTERNAL", request_id: "req-9", message: "boom" } });
  assert.match(message, /HTTP 500 INTERNAL request_id=req-9 boom/);
});
