// Task 2 (F5) — unit test seed_fixtures.mjs: manifest, verifikasi sha256,
// dan penyemaian idempoten ke direktori kerja.
import test from "node:test";
import assert from "node:assert/strict";
import { appendFileSync, cpSync, existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import {
  DEFAULT_MANIFEST,
  SPAWN_OPTIONS,
  buildIngestArgs,
  loadManifest,
  main,
  runIngestCli,
  seedFixtures,
  seedToApi,
  verifyFixtures
} from "../scripts/seed_fixtures.mjs";

const HERE = dirname(fileURLToPath(import.meta.url));
const FIXTURE_ROOT = join(HERE, "..", "fixtures", "sop");

const tempDir = () => mkdtempSync(join(tmpdir(), "f5-seed-"));
const codeOf = (fn) => {
  try {
    fn();
  } catch (error) {
    return error.code;
  }
  return null;
};

/** Salin fixture ke direktori sementara agar bisa dirusak tanpa menyentuh repo. */
function copyFixtures() {
  const dir = tempDir();
  cpSync(FIXTURE_ROOT, join(dir, "sop"), { recursive: true });
  return { manifest: join(dir, "sop", "manifest.yaml"), root: join(dir, "sop") };
}

test("loadManifest membaca enam dokumen SOP sintetis", () => {
  const manifest = loadManifest(DEFAULT_MANIFEST);
  assert.equal(manifest.entries.length, 6);
  const versions = manifest.entries.map((entry) => entry.version).sort();
  assert.deepEqual(versions, [1, 1, 1, 1, 2, 2]);
});

test("verifyFixtures menerima seluruh berkas yang utuh", () => {
  const summary = verifyFixtures({ manifestPath: DEFAULT_MANIFEST });
  assert.equal(summary.files, 6);
  assert.ok(summary.bytes > 0);
});

test("verifyFixtures menolak berkas yang isinya berubah", () => {
  const { manifest } = copyFixtures();
  const target = join(dirname(manifest), "v1", "sop-ebis-https-handover.md");
  // Ubah isi tanpa mengubah ukuran, supaya yang diuji benar-benar sha256.
  writeFileSync(target, readFileSync(target, "utf8").replace("versi 1", "versi 9"));
  assert.equal(codeOf(() => verifyFixtures({ manifestPath: manifest })), "sha256_mismatch");
});

test("verifyFixtures menolak berkas yang ukurannya berubah", () => {
  const { manifest } = copyFixtures();
  appendFileSync(join(dirname(manifest), "v1", "sop-ebis-https-handover.md"), "\nbaris tambahan\n");
  assert.equal(codeOf(() => verifyFixtures({ manifestPath: manifest })), "size_mismatch");
});

test("verifyFixtures menolak berkas yang hilang", () => {
  const { manifest, root } = copyFixtures();
  rmSync(join(root, "v2", "sop-retail-order-attachment.md"));
  assert.equal(codeOf(() => verifyFixtures({ manifestPath: manifest })), "fixture_missing");
});

test("loadManifest menolak filename yang keluar dari direktori fixture", () => {
  const { manifest, root } = copyFixtures();
  writeFileSync(manifest, readFileSync(manifest, "utf8").replace("v1/sop-ebis-https-handover.md", "../evil.md"));
  assert.equal(codeOf(() => loadManifest(manifest)), "manifest_traversal");
  assert.ok(existsSync(root));
});

test("seedFixtures menyalin seluruh berkas pada pemanggilan pertama", () => {
  const target = tempDir();
  const summary = seedFixtures({ manifestPath: DEFAULT_MANIFEST, targetRoot: target });
  assert.equal(summary.files, 6);
  assert.equal(summary.copied, 6);
  assert.equal(summary.skipped, 0);
  assert.ok(existsSync(join(target, "v2", "sop-ebis-https-handover.md")));
});

test("seedFixtures idempoten: pemanggilan kedua tidak menyalin apa pun", () => {
  const target = tempDir();
  seedFixtures({ manifestPath: DEFAULT_MANIFEST, targetRoot: target });
  const second = seedFixtures({ manifestPath: DEFAULT_MANIFEST, targetRoot: target });
  assert.equal(second.copied, 0);
  assert.equal(second.skipped, 6);
});

test("seedFixtures memulihkan berkas target yang diubah", () => {
  const target = tempDir();
  seedFixtures({ manifestPath: DEFAULT_MANIFEST, targetRoot: target });
  writeFileSync(join(target, "v1", "sop-wibs-job-restart.md"), "dirusak\n");
  const third = seedFixtures({ manifestPath: DEFAULT_MANIFEST, targetRoot: target });
  assert.equal(third.copied, 1);
  assert.match(readFileSync(join(target, "v1", "sop-wibs-job-restart.md"), "utf8"), /SOP WIBS/);
});

test("main --check mencetak ringkasan OK", () => {
  const out = [];
  const code = main(["--check"], { out: (line) => out.push(line), err: (line) => out.push(line) });
  assert.equal(code, 0);
  assert.match(out[0], /^OK check files=6 bytes=\d+$/);
});

test("main menyemai ke target bersarang dan mencetak ringkasan", () => {
  const out = [];
  const target = join(tempDir(), "nested", "deeper");
  const code = main(["--target", target], { out: (line) => out.push(line), err: (line) => out.push(line) });
  assert.equal(code, 0);
  assert.match(out[0], /^OK seed files=6 copied=6 skipped=0$/);
  assert.ok(existsSync(join(target, "v1", "sop-general-escalation.md")));
});

// ---------------------------------------------------------------------------
// C2 — seeding ke API: CLI sop-ingestion + Admin ingest-results (mock penuh)
// ---------------------------------------------------------------------------

const codeOfAsync = async (fn) => {
  try {
    await fn();
  } catch (error) {
    return error.code;
  }
  return null;
};

const json = (status, body) =>
  new Response(JSON.stringify(body), { status, headers: { "content-type": "application/json" } });

const DOCS = [
  { docId: "eval-sop-ebis-https-handover", segment: "EBIS", version: 2, filename: "v2/sop-ebis-https-handover.md" },
  { docId: "eval-sop-wibs-job-restart", segment: "WIBS", version: 1, filename: "v1/sop-wibs-job-restart.md" }
];

function ingestResultFor(doc) {
  return {
    metadata: {
      doc_id: doc.docId,
      doc_version: doc.version,
      segment: doc.segment,
      source_type: "sop",
      source_filename: doc.filename.split("/")[1],
      role_acl: ["admin"]
    },
    chunks: [{ chunk_id: doc.docId + "-c1", doc_id: doc.docId, doc_version: doc.version, segment: doc.segment, content: "isi" }],
    assets: []
  };
}

/** Runner CLI palsu: menulis ingest_result.json sesuai --doc-id lalu sukses. */
function fakeRunner(_doc, { status = 0, writeResult = true } = {}) {
  return (args, options) => {
    assert.equal(options.shell, false, "runner wajib dipanggil dengan shell:false");
    const docId = args[args.indexOf("--doc-id") + 1];
    const doc = DOCS.find((item) => item.docId === docId);
    assert.ok(doc, "doc-id tidak dikenal: " + docId);
    const outDir = args[args.indexOf("--output-dir") + 1];
    if (writeResult) {
      writeFileSync(join(outDir, "ingest_result.json"), JSON.stringify(ingestResultFor(doc)));
    }
    return { status, stdout: "OK doc_id=" + docId, stderr: "" };
  };
}

function docSummary(docId, version, segment = "EBIS") {
  return {
    doc_id: docId,
    source_filename: docId + ".md",
    segment,
    source_type: "sop",
    active_version: version,
    latest_ingested_version: version,
    valid_from: "2026-01-01T00:00:00Z",
    is_archived: false,
    chunk_count: 1,
    updated_at: "2026-01-01T00:00:00Z"
  };
}

function mockApi({ active = new Map(), pages = null, registerStatus = 201, loginStatus = 200, afterRegister = null, staleNumeric = false } = {}) {
  const calls = [];
  const state = new Map(active);
  const fetchImpl = async (url, init = {}) => {
    const parsed = new URL(String(url));
    const method = (init.method ?? "GET").toUpperCase();
    calls.push({ method, path: parsed.pathname, search: parsed.search, init });
    if (parsed.pathname === "/api/v1/auth/login" && method === "POST") {
      if (loginStatus !== 200) return json(loginStatus, { error: { code: "INVALID_CREDENTIALS", message: "bad" } });
      return json(200, {
        access_token: "tok-1",
        expires_in: 900,
        refresh_token: "ref-1",
        user: { user_id: "u1", username: "admin", role: "admin" }
      });
    }
    if (parsed.pathname === "/api/v1/admin/documents" && method === "GET") {
      if (pages) {
        const page = pages[parsed.searchParams.get("cursor") ?? "0"];
        const items = page.items.map((item) =>
          state.has(item.doc_id) ? { ...item, active_version: state.get(item.doc_id) } : item
        );
        return json(200, { items, next_cursor: page.next_cursor });
      }
      return json(200, { items: [...state.entries()].map(([docId, version]) => docSummary(docId, version)), next_cursor: null });
    }
    if (parsed.pathname === "/api/v1/admin/ingest-results" && method === "POST") {
      const body = JSON.parse(init.body);
      if (registerStatus === 201) {
        state.set(body.ingest.metadata.doc_id, body.ingest.metadata.doc_version);
        if (afterRegister) afterRegister(state, body);
        return json(201, { doc_id: body.ingest.metadata.doc_id, active_version: body.ingest.metadata.doc_version });
      }
      if (staleNumeric) {
        // Simulasi balapan: dokumen sudah diterapkan di registry tetapi belum terlihat di GET documents.
        const docId = body.ingest.metadata.doc_id;
        const version = body.ingest.metadata.doc_version;
        state.set(docId, version);
        return json(409, {
          error: {
            code: "STALE_VERSION_REJECTED",
            message: "stale",
            details: { registry_version: version, incoming_version: version }
          }
        });
      }
      return json(registerStatus, {
        error: { code: "STALE_VERSION_REJECTED", message: "stale", details: { registry_version: "dua", incoming_version: 1 } }
      });
    }
    return json(404, { error: { code: "NOT_FOUND", message: "tidak ada" } });
  };
  return { fetchImpl, calls, state };
}

test("C2 SPAWN_OPTIONS mematikan shell", () => {
  assert.equal(SPAWN_OPTIONS.shell, false);
});

test("C2 buildIngestArgs menyusun argv kanonis sop-ingestion", () => {
  assert.deepEqual(
    buildIngestArgs({
      file: "v2/sop-ebis-https-handover.md",
      docId: "eval-sop-ebis-https-handover",
      segment: "EBIS",
      version: 2,
      outDir: "out"
    }),
    [
      "ingest",
      "--file",
      "v2/sop-ebis-https-handover.md",
      "--segment",
      "EBIS",
      "--version",
      "2",
      "--source-type",
      "sop",
      "--doc-id",
      "eval-sop-ebis-https-handover",
      "--output-dir",
      "out"
    ]
  );
});

test("C2 runIngestCli meneruskan shell:false dan menolak exit non-zero", () => {
  const outDir = tempDir();
  const args = buildIngestArgs({ file: "a.md", docId: "a", segment: "EBIS", version: 1, outDir });
  let seen = null;
  runIngestCli({ args, runner: (argv, options) => { seen = options; return { status: 0, stdout: "OK" }; } });
  assert.equal(seen.shell, false);
  assert.equal(
    (() => {
      try {
        runIngestCli({ args, runner: () => ({ status: 2, stdout: "", stderr: "boom" }) });
      } catch (error) {
        return error.code;
      }
    })(),
    "cli_failed"
  );
});

test("C2 seedToApi mendaftarkan dokumen baru dan melewati yang sudah aktif", async () => {
  const api = mockApi({ active: new Map([["eval-sop-wibs-job-restart", 1]]) });
  const summary = await seedToApi({
    baseUrl: "http://triage.test",
    docs: DOCS,
    username: "admin",
    password: "rahasia",
    fixtureRoot: ".",
    outDir: tempDir(),
    fetchImpl: api.fetchImpl,
    runner: fakeRunner()
  });
  assert.equal(summary.created, 1);
  assert.equal(summary.skipped, 1);
  assert.equal(summary.verified, 2);
  const posts = api.calls.filter((call) => call.method === "POST" && call.path === "/api/v1/admin/ingest-results");
  assert.equal(posts.length, 1);
  assert.match(posts[0].init.body, /"source_type":"sop"/);
  assert.equal(posts[0].init.headers.authorization, "Bearer tok-1");
});

test("C2 seedToApi idempoten: pemanggilan kedua tidak mendaftar ulang", async () => {
  const api = mockApi();
  const base = {
    baseUrl: "http://triage.test",
    docs: DOCS,
    token: "tok-1",
    outDir: tempDir(),
    fetchImpl: api.fetchImpl,
    runner: fakeRunner()
  };
  const first = await seedToApi(base);
  assert.equal(first.created, 2);
  const second = await seedToApi(base);
  assert.equal(second.created, 0);
  assert.equal(second.skipped, 2);
  assert.equal(api.calls.filter((call) => call.method === "POST" && call.path === "/api/v1/admin/ingest-results").length, 2);
});

test("nit seedToApi: 409 yang sah menambah skipped, bukan created", async () => {
  const api = mockApi({ registerStatus: 409, staleNumeric: true });
  const summary = await seedToApi({
    baseUrl: "http://triage.test",
    docs: DOCS,
    token: "tok-1",
    outDir: tempDir(),
    fetchImpl: api.fetchImpl,
    runner: fakeRunner()
  });
  assert.equal(summary.created, 0, "409 bukan created");
  assert.equal(summary.skipped, DOCS.length, "setiap 409 sah wajib menambah skipped");
  assert.equal(summary.verified, DOCS.length);
});

test("C2 seedToApi menolak 409 dengan registry_version non-numerik", async () => {
  const api = mockApi({ registerStatus: 409 });
  const code = await codeOfAsync(() =>
    seedToApi({ baseUrl: "http://triage.test", docs: [DOCS[0]], token: "tok-1", outDir: tempDir(), fetchImpl: api.fetchImpl, runner: fakeRunner() })
  );
  assert.equal(code, "stale_version_invalid");
});

test("C2 seedToApi menolak respons registrasi selain 201", async () => {
  const api = mockApi({ registerStatus: 200 });
  const code = await codeOfAsync(() =>
    seedToApi({ baseUrl: "http://triage.test", docs: [DOCS[0]], token: "tok-1", outDir: tempDir(), fetchImpl: api.fetchImpl, runner: fakeRunner() })
  );
  assert.equal(code, "api_failed");
});

test("C2 seedToApi menolak kredensial kosong", async () => {
  const code = await codeOfAsync(() =>
    seedToApi({ baseUrl: "http://triage.test", docs: [DOCS[0]], outDir: tempDir(), fetchImpl: mockApi().fetchImpl })
  );
  assert.equal(code, "credentials_missing");
});

test("C2 seedToApi melaporkan login gagal", async () => {
  const api = mockApi({ loginStatus: 401 });
  const code = await codeOfAsync(() =>
    seedToApi({ baseUrl: "http://triage.test", docs: [DOCS[0]], username: "admin", password: "salah", outDir: tempDir(), fetchImpl: api.fetchImpl })
  );
  assert.equal(code, "login_failed");
});

test("C2 seedToApi menelusuri seluruh halaman next_cursor", async () => {
  const api = mockApi({
    pages: {
      "0": { items: [docSummary("eval-sop-ebis-https-handover", 1)], next_cursor: "p2" },
      p2: { items: [docSummary("eval-sop-wibs-job-restart", 1, "WIBS")], next_cursor: null }
    }
  });
  const summary = await seedToApi({
    baseUrl: "http://triage.test",
    docs: DOCS,
    token: "tok-1",
    outDir: tempDir(),
    fetchImpl: api.fetchImpl,
    runner: fakeRunner()
  });
  assert.equal(summary.created, 1);
  assert.equal(summary.skipped, 1);
  assert.ok(api.calls.filter((call) => call.path === "/api/v1/admin/documents").length >= 3);
});

test("C2 seedToApi gagal bila dokumen tidak aktif setelah registrasi", async () => {
  const api = mockApi({ afterRegister: (state) => state.delete("eval-sop-ebis-https-handover") });
  const code = await codeOfAsync(() =>
    seedToApi({ baseUrl: "http://triage.test", docs: [DOCS[0]], token: "tok-1", outDir: tempDir(), fetchImpl: api.fetchImpl, runner: fakeRunner() })
  );
  assert.equal(code, "verify_failed");
});

test("C2 seedToApi meneruskan AbortSignal pada setiap request", async () => {
  const api = mockApi();
  await seedToApi({
    baseUrl: "http://triage.test",
    docs: [DOCS[1]],
    token: "tok-1",
    outDir: tempDir(),
    fetchImpl: api.fetchImpl,
    runner: fakeRunner(),
    timeoutMs: 5000
  });
  for (const call of api.calls) {
    assert.ok(call.init.signal instanceof AbortSignal, "request tanpa AbortSignal: " + call.method + " " + call.path);
  }
});

test("C2 seedToApi menolak ingest_result yang doc_id-nya menyimpang", async () => {
  const api = mockApi();
  const runner = (args) => {
    const outDir = args[args.indexOf("--output-dir") + 1];
    const result = ingestResultFor(DOCS[0]);
    writeFileSync(join(outDir, "ingest_result.json"), JSON.stringify({ ...result, metadata: { ...result.metadata, doc_id: "lain" } }));
    return { status: 0, stdout: "OK" };
  };
  const code = await codeOfAsync(() =>
    seedToApi({ baseUrl: "http://triage.test", docs: [DOCS[0]], token: "tok-1", outDir: tempDir(), fetchImpl: api.fetchImpl, runner })
  );
  assert.equal(code, "doc_id_mismatch");
});

