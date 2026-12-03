import test from "node:test";
import assert from "node:assert/strict";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const HERE = dirname(fileURLToPath(import.meta.url));

import { buildJudgePrompt, citationList, extractJson, loadCitationText } from "../providers/judge_provider.mjs";
import { agreement, parseCsv, sampleCases } from "../scripts/calibration.mjs";

test("extractJson menerima JSON polos dan berpagar markdown", () => {
  assert.deepEqual(extractJson('{"faithful":true,"reason":"ok"}'), { faithful: true, reason: "ok" });
  const fenced = "```json\n{\"faithful\": false, \"reason\": \"tidak ada sitasi\"}\n```";
  assert.deepEqual(extractJson(fenced), { faithful: false, reason: "tidak ada sitasi" });
  assert.equal(extractJson("bukan json"), null);
  assert.equal(extractJson(""), null);
});

test("citationList mendeduplikasi hit dari seluruh turn", () => {
  const metadata = {
    turns: [
      { citations: [{ hits: [{ doc_id: "dp-ncx-glossary", source_filename: "ncx-glossary.md", doc_version: 1 }] }] },
      { citations: [{ hits: [{ doc_id: "dp-ncx-glossary", source_filename: "ncx-glossary.md", doc_version: 1 },
        { doc_id: "sop-ebis", source_filename: "sop-ebis-https-handover.md", doc_version: 2 }] }] }
    ]
  };
  const list = citationList(metadata);
  assert.equal(list.length, 2);
  assert.equal(list[1].doc_version, 2);
});

test("prompt judge memakai /no_think dan hanya memuat data kasus", () => {
  const prompt = buildJudgePrompt({
    caseDef: { turns: [{ user: "Bagaimana cek keystore?" }] },
    output: "Gunakan keytool -list.",
    metadata: { turns: [{ citations: [{ hits: [{ doc_id: "sop-ebis", source_filename: "sop-ebis-https-handover.md" }] }] }] }
  });
  assert.ok(prompt.startsWith("/no_think"));
  assert.ok(prompt.includes("keytool"));
  assert.ok(prompt.includes("sop-ebis"));
  assert.ok(!/Bearer|password|secret/i.test(prompt));
});

test("loadCitationText membaca teks SOP fixture sesuai versi", () => {
  const fixtureRoot = join(HERE, "..", "fixtures", "sop");
  const text = loadCitationText(
    { source_filename: "sop-ebis-https-handover.md", doc_version: 2 },
    { fixtureRoot, domainPackDir: join(HERE, "..", "..", "knowledge", "domain-pack") }
  );
  assert.ok(typeof text === "string" && text.length > 100, "teks sitasi wajib terbaca");
  assert.ok(/keystore|keytool/i.test(text));

  const missing = loadCitationText(
    { source_filename: "tidak-ada.md", doc_version: 9 },
    { fixtureRoot, domainPackDir: join(HERE, "..", "..", "knowledge", "domain-pack") }
  );
  assert.equal(missing, null);
});

test("prompt judge memuat teks sitasi bila tersedia", () => {
  const prompt = buildJudgePrompt({
    caseDef: { turns: [{ user: "Bagaimana cek keystore?" }] },
    output: "Gunakan keytool -list -v.",
    metadata: { turns: [{ citations: [{ hits: [{ doc_id: "eval-sop-ebis-https-handover", source_filename: "sop-ebis-https-handover.md", doc_version: 2 }] }] }] },
    citationTexts: [{ source_filename: "sop-ebis-https-handover.md", doc_version: 2, text: "keytool -list -v -keystore ebis_https_ks.jks" }]
  });
  assert.ok(prompt.includes("SITASI TEKS"));
  assert.ok(prompt.includes("keytool -list -v -keystore ebis_https_ks.jks"));
});

test("sampleCases mengambil setiap kasus retrieval ke-4 dari 90 kasus terurut id", () => {
  const cases = Array.from({ length: 90 }, (_, index) => ({
    id: "NCX-" + String(index + 1).padStart(3, "0"),
    category: "sop_qa"
  }));
  const sample = sampleCases(cases);
  assert.equal(sample.length, 22);
  assert.equal(sample[0].id, "NCX-004");
  assert.equal(sample.at(-1).id, "NCX-088");
});

test("parseCsv mendukung sel berkutip dan agreement hanya menghitung label terisi", () => {
  const table = parseCsv("id,judge_label,human_label,notes\nA1,faithful,faithful,\"ok, sesuai\"\nA2,not_faithful,,\n");
  assert.equal(table.length, 3);
  assert.equal(table[1][3], "ok, sesuai");
  const result = agreement([
    { judge_label: "faithful", human_label: "faithful" },
    { judge_label: "not_faithful", human_label: "" },
    { judge_label: "faithful", human_label: "not_faithful" }
  ]);
  assert.equal(result.labelled, 2);
  assert.equal(result.agreement, 0.5);
});
