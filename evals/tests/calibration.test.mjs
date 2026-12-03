// Task 4 (F5) - kalibrasi manusia: sampling retrieval-only, eksklusi unjudged, cakupan label penuh.
import test from "node:test";
import assert from "node:assert/strict";
import { mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

import {
  AGREEMENT_THRESHOLD,
  agreement,
  main,
  parseCsv,
  sampleCases,
  writeTemplate
} from "../scripts/calibration.mjs";

const tmpCsv = (content) => {
  const path = join(mkdtempSync(join(tmpdir(), "f5-cal-")), "review.csv");
  writeFileSync(path, content);
  return path;
};

test("sampleCases hanya mengambil kasus retrieval (sop_qa/multi_turn_triage)", () => {
  const cases = [];
  for (let index = 0; index < 40; index += 1) cases.push({ id: "A-" + String(index).padStart(3, "0"), category: "sop_qa" });
  for (let index = 0; index < 40; index += 1) cases.push({ id: "B-" + String(index).padStart(3, "0"), category: "safety_redteam" });
  const sample = sampleCases(cases, 4);
  assert.ok(sample.length > 0);
  assert.ok(sample.every((entry) => entry.category === "sop_qa" || entry.category === "multi_turn_triage"));
});

test("sampleCases adalah ASCII-sort deterministik, bukan localeCompare", () => {
  const cases = [
    { id: "NCX-SOP-002", category: "sop_qa" },
    { id: "NCX-SOP-010", category: "sop_qa" },
    { id: "NCX-SOP-001", category: "sop_qa" },
    { id: "NCX-SOP-003", category: "sop_qa" }
  ];
  const sample = sampleCases(cases, 1);
  assert.deepEqual(sample.map((entry) => entry.id), ["NCX-SOP-001", "NCX-SOP-002", "NCX-SOP-003", "NCX-SOP-010"]);
});

test("agreement mengecualikan baris judge_label=unjudged", () => {
  const result = agreement([
    { judge_label: "faithful", human_label: "faithful" },
    { judge_label: "unjudged", human_label: "faithful" },
    { judge_label: "not_faithful", human_label: "faithful" }
  ]);
  assert.equal(result.labelled, 2);
  assert.equal(result.eligible, 2);
  assert.equal(result.agree, 1);
  assert.equal(result.agreement, 0.5);
});

test("agreement melaporkan cakupan label dan menandai belum lengkap", () => {
  const partial = agreement([
    { judge_label: "faithful", human_label: "faithful" },
    { judge_label: "faithful", human_label: "" }
  ]);
  assert.equal(partial.eligible, 2);
  assert.equal(partial.labelled, 1);
  assert.equal(partial.coverage, 0.5);
  assert.equal(partial.complete, false);
});

test("main --report <path> menerima argumen posisional (bentuk di RUBRIK.md)", () => {
  const path = tmpCsv("id,judge_label,human_label,notes\nNCX-SOP-001,faithful,faithful,ok\n");
  const out = [];
  const code = main(["--report", path], { out: (l) => out.push(l), err: (l) => out.push(l) });
  assert.equal(code, 0, out.join("\n"));
  assert.match(out[0], /OK kalibrasi/);
});

test("main --report mengembalikan exit 2 PENDING saat label belum lengkap", () => {
  const path = tmpCsv("id,judge_label,human_label,notes\nNCX-SOP-001,faithful,faithful,ok\nNCX-SOP-002,faithful,,belum\n");
  const out = [];
  const code = main(["--report", path], { out: (l) => out.push(l), err: (l) => out.push(l) });
  assert.equal(code, 2);
  assert.match(out.join("\n"), /PENDING/);
});

test("main --report exit 1 bila agreement < 80% dan cakupan lengkap", () => {
  const rows = ["id,judge_label,human_label,notes"];
  for (let index = 0; index < 10; index += 1) rows.push("C-" + index + ",faithful,not_faithful,x");
  const path = tmpCsv(rows.join("\n") + "\n");
  const out = [];
  const code = main(["--report", path], { out: (l) => out.push(l), err: (l) => out.push(l) });
  assert.equal(code, 1);
  assert.equal(AGREEMENT_THRESHOLD, 0.8);
});

test("writeTemplate menulis kolom kanonis dan bisa dibaca kembali", () => {
  const path = join(mkdtempSync(join(tmpdir(), "f5-cal-tpl-")), "t.csv");
  const written = writeTemplate(
    [{ id: "NCX-SOP-001", judge_label: "faithful", human_label: "", notes: "" }],
    path
  );
  assert.equal(written.rows, 1);
  const table = parseCsv(readFileSync(path, "utf8"));
  assert.deepEqual(table[0], ["id", "judge_label", "human_label", "notes"]);
});
