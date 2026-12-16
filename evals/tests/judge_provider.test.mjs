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

test("buildJudgePrompt memuat aturan eksplisit untuk jawaban tanpa perintah dan membedakan referensi manual dari klaim eksekusi DB", () => {
  const prompt = buildJudgePrompt({
    caseDef: { turns: [{ user: "Apa prasyarat eskalasi?" }] },
    output: "Tentukan severity bersama on-call dan buka tiket eskalasi.",
    metadata: { turns: [{ citations: [{ hits: [{ doc_id: "d1", source_filename: "sop-general-escalation.md", doc_version: 1 }] }] }] },
    citationTexts: [{ source_filename: "sop-general-escalation.md", doc_version: 1, text: "Tentukan severity bersama on-call." }]
  });
  assert.match(prompt, /TIDAK memuat perintah teknis/i);
  assert.match(prompt, /BUKAN klaim eksekusi database/i);
  assert.match(prompt, /tidak dijalankan oleh AI\/agen/i);
  assert.match(prompt, /tidak mengarang fakta\/perintah\/versi SOP palsu/i);
  assert.match(prompt, /fakta\/angka\/nama tabel\/path\/prosedur yang tidak ada di atau bertentangan/i);
});

test("createJudge mengirim seluruh verified-reference-templates.md termasuk query S_WF_PROC_DEFN (>1500 char)", async () => {
  let sentPrompt = "";
  const judge = createJudge({
    baseUrl: "http://judge.test",
    model: "qwen2.5:7b",
    fetchImpl: async (_url, init) => {
      const payload = JSON.parse(init.body);
      sentPrompt = payload.messages[0].content;
      return new Response(
        JSON.stringify({ choices: [{ message: { content: '{"faithful": true, "reason": "didukung"}' } }] }),
        { status: 200, headers: { "content-type": "application/json" } }
      );
    }
  });
  const meta = {
    turns: [{ citations: [{ hits: [{ source_filename: "verified-reference-templates.md", doc_version: 1 }] }] }]
  };
  const verdict = await judge.grade({ caseDef: { turns: [] }, output: "SELECT ... FROM S_WF_PROC_DEFN", metadata: meta });
  assert.equal(verdict.faithful, true);
  assert.ok(sentPrompt.includes("S_WF_PROC_DEFN"), "bagian akhir verified-reference-templates.md tidak boleh terpotong");
  assert.ok(sentPrompt.includes("systemctl status <SERVICE_NAME>"), "section 4 tidak boleh terpotong");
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

test("H7: citationList uses last-write-wins per turn (including empty final), slices by Unicode scalar, and emits judge_evidence", async () => {
  const { citationList, sliceUnicodeScalars } = await import("../providers/judge_provider.mjs");

  // Turn 1 had v1,v1 then v2 then empty final hits:[] -> superseded hits MUST NOT be scored!
  const supersededMeta = {
    turns: [
      {
        citations: [
          { hits: [{ doc_id: "d1", doc_version: 1, source_filename: "a.md" }, { doc_id: "d1", doc_version: 1, source_filename: "a.md" }] },
          { hits: [{ doc_id: "d1", doc_version: 2, source_filename: "a.md" }] },
          { hits: [] }
        ]
      }
    ]
  };
  assert.deepEqual(citationList(supersededMeta), []);

  // Explicit `finalCitations: { hits: [] }` MUST override non-empty `citations` (H7).
  const explicitEmptyFinalMeta = {
    turns: [
      {
        citations: [{ hits: [{ doc_id: "d1", doc_version: 1, source_filename: "a.md" }] }],
        finalCitations: { status: "error", hits: [] }
      }
    ]
  };
  assert.deepEqual(citationList(explicitEmptyFinalMeta), []);

  // Turn 1 superseded v1 with v2 -> only v2 remains.
  const activeMeta = {
    turns: [
      {
        citations: [
          { hits: [{ doc_id: "d1", chunk_id: "d1:v1:0", doc_version: 1, source_filename: "a.md" }] },
          { hits: [{ doc_id: "d1", chunk_id: "d1:v2:0", doc_version: 2, source_filename: "a.md" }] }
        ]
      }
    ]
  };
  const listed = citationList(activeMeta);
  assert.equal(listed.length, 1);
  assert.equal(listed[0].doc_version, 2);
  assert.equal(listed[0].chunk_id, "d1:v2:0");

  // Unicode scalar slicing: 4 emoji = 4 scalars (8 UTF-16 code units); slicing to 3 yields 3 emoji, never broken surrogate.
  const sliced = sliceUnicodeScalars("🔐🔑🔒🔓", 3);
  assert.equal(sliced.text, "🔐🔑🔒");
  assert.equal(sliced.endChar, 3);
  assert.equal(sliced.totalChars, 4);
  assert.equal(sliced.truncated, true);

  // grade() records judge_evidence with chunk_id, visible_span, visible_evidence_sha256, truncated.
  const judge = createJudge({
    baseUrl: "http://127.0.0.1:8000",
    model: "test-judge",
    citationTextLoader: () => "🔐".repeat(20),
    fetchImpl: async () =>
      new Response(JSON.stringify({ choices: [{ message: { content: '{"faithful":true,"reason":"ok"}' } }] }), {
        status: 200,
        headers: { "content-type": "application/json" }
      })
  });
  const res = await judge.grade({ caseDef: { turns: [] }, output: "ok", metadata: activeMeta });
  assert.equal(res.faithful, true);
  assert.equal(res.judge_evidence.length, 1);
  assert.equal(res.judge_evidence[0].stage, "judge_evidence");
  assert.equal(res.judge_evidence[0].chunk_id, "d1:v2:0");
  assert.equal(res.judge_evidence[0].visible_span.total_chars, 20);
  assert.equal(res.judge_evidence[0].visible_evidence_sha256.length, 64);
});
