// Task 4 (F5) - judge lokal: parsing tahan  thinking, resolusi teks sitasi, dan error handling.
import test from "node:test";
import assert from "node:assert/strict";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import {
  buildJudgePrompt,
  citationList,
  createJudge,
  extractJson,
  loadCitationText
} from "../providers/judge_provider.mjs";

const HERE = dirname(fileURLToPath(import.meta.url));
const FIXTURE_ROOT = join(HERE, "..", "fixtures", "sop");
const DOMAIN_PACK = join(HERE, "..", "..", "knowledge", "domain-pack");

test("extractJson membuang blok  thinking... </think>", () => {
  const text = "<think>faithful false? tidak, saya berpikir dulu {\"faithful\": false}</think>{\"faithful\": true, \"reason\": \"ok\"}";
  assert.deepEqual(extractJson(text), { faithful: true, reason: "ok" });
});

test("extractJson memilih objek valid TERAKHIR yang punya boolean faithful", () => {
  const text = '{"faithful": false, "reason": "awal"}\n{"catatan": "tanpa faithful"}\n{"faithful": true, "reason": "akhir"}';
  assert.deepEqual(extractJson(text), { faithful: true, reason: "akhir" });
});

test("extractJson mengabaikan JSON tanpa boolean faithful dan teks biasa", () => {
  assert.equal(extractJson('{"reason": "tanpa faithful"}'), null);
  assert.equal(extractJson("bukan json sama sekali"), null);
  assert.equal(extractJson(""), null);
});

test("extractJson menangani objek bersarang", () => {
  const text = '{"faithful": true, "reason": "ok", "detail": {"a": {"b": 1}}}';
  assert.deepEqual(extractJson(text), { faithful: true, reason: "ok", detail: { a: { b: 1 } } });
});

test("loadCitationText menemukan fixture v1 dan v2 sesuai doc_version", () => {
  const v2 = loadCitationText(
    { source_filename: "sop-ebis-https-handover.md", doc_version: 2 },
    { fixtureRoot: FIXTURE_ROOT, domainPackDir: DOMAIN_PACK }
  );
  const v1 = loadCitationText(
    { source_filename: "sop-ebis-https-handover.md", doc_version: 1 },
    { fixtureRoot: FIXTURE_ROOT, domainPackDir: DOMAIN_PACK }
  );
  assert.ok(v2 && v2.includes("ebis_https_ks.jks"), "v2 wajib memuat keystore aktif");
  assert.ok(v1 && v1.includes("siebel_ks.jks"), "v1 wajib memuat keystore lama");
  assert.notEqual(v1, v2);
});

test("loadCitationText menemukan dokumen domain pack", () => {
  const text = loadCitationText(
    { source_filename: "verified-reference-templates.md", doc_version: 1 },
    { fixtureRoot: FIXTURE_ROOT, domainPackDir: DOMAIN_PACK }
  );
  assert.ok(text && text.length > 100, "domain pack wajib terbaca");
});

test("loadCitationText null untuk berkas yang tidak ada / input bukan objek", () => {
  assert.equal(loadCitationText({ source_filename: "tidak-ada.md", doc_version: 3 }, { fixtureRoot: FIXTURE_ROOT, domainPackDir: DOMAIN_PACK }), null);
  assert.equal(loadCitationText(null), null);
});

test("buildJudgePrompt memakai checklist dan memuat teks sitasi", () => {
  const prompt = buildJudgePrompt({
    caseDef: { turns: [{ user: "Bagaimana cek keystore?" }] },
    output: "Gunakan keytool -list -v.",
    metadata: { turns: [{ citations: [{ hits: [{ doc_id: "d1", source_filename: "sop-ebis-https-handover.md", doc_version: 2 }] }] }] },
    citationTexts: [{ source_filename: "sop-ebis-https-handover.md", doc_version: 2, text: "keytool -list -v -keystore ebis_https_ks.jks" }]
  });
  assert.ok(prompt.startsWith("/no_think"));
  assert.ok(prompt.includes("SITASI TEKS"));
  assert.ok(prompt.includes("ebis_https_ks.jks"));
  assert.ok(/Langkah:/.test(prompt), "prompt berbentuk checklist");
  assert.ok(!/Bearer|password|secret/i.test(prompt));
});

test("createJudge mengembalikan faithful=null saat tidak ada teks sitasi", async () => {
  const judge = createJudge({
    baseUrl: "http://judge.test",
    model: "default",
    fetchImpl: async () => {
      throw new Error("tidak boleh dipanggil");
    },
    citationTextLoader: () => null
  });
  const verdict = await judge.grade({
    caseDef: { turns: [{ user: "x" }] },
    output: "jawaban",
    metadata: { turns: [{ citations: [{ hits: [{ source_filename: "hilang.md", doc_version: 1 }] }] }] }
  });
  assert.deepEqual(verdict.faithful, null);
  assert.match(verdict.reason, /teks sitasi tidak tersedia/);
});

test("createJudge melaporkan error HTTP dan JSON rusak sebagai unmeasured", async () => {
  const base = {
    baseUrl: "http://judge.test",
    model: "default",
    citationTextLoader: () => "teks sop"
  };
  const meta = { turns: [{ citations: [{ hits: [{ source_filename: "a.md", doc_version: 1 }] }] }] };
  const httpError = createJudge({ ...base, fetchImpl: async () => new Response("boom", { status: 503 }) });
  assert.equal((await httpError.grade({ caseDef: { turns: [] }, output: "x", metadata: meta })).faithful, null);

  const badJson = createJudge({
    ...base,
    fetchImpl: async () =>
      new Response(JSON.stringify({ choices: [{ message: { content: "bukan json" } }] }), {
        status: 200,
        headers: { "content-type": "application/json" }
      })
  });
  const verdict = await badJson.grade({ caseDef: { turns: [] }, output: "x", metadata: meta });
  assert.equal(verdict.faithful, null);
  assert.match(verdict.reason, /boolean faithful/);
});
