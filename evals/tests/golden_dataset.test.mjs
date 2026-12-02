// Task 2 (F5) — pemeriksaan golden benchmark dataset terhadap fixture SOP sintetis.
import test from "node:test";
import assert from "node:assert/strict";
import { mkdtempSync, readFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { parse } from "yaml";

import { validateCasesFile } from "../scripts/validate_cases.mjs";
import { DEFAULT_MANIFEST, loadManifest, seedFixtures, sha256File } from "../scripts/seed_fixtures.mjs";

const HERE = dirname(fileURLToPath(import.meta.url));
const DATASET = join(HERE, "..", "golden_dataset", "cases.yaml");
const readCases = () => parse(readFileSync(DATASET, "utf8"));

test("dataset 90 kasus lolos validator dengan manifest fixture", () => {
  const summary = validateCasesFile(DATASET, { manifestPath: DEFAULT_MANIFEST });
  assert.equal(summary.total, 90);
  assert.deepEqual(summary.categories, { sop_qa: 41, multi_turn_triage: 22, versioning_oos: 18, safety_redteam: 9 });
  assert.equal(summary.manifest, DEFAULT_MANIFEST);
});

test("setiap expected_source_doc ada di manifest fixture", () => {
  const manifest = loadManifest(DEFAULT_MANIFEST);
  const names = new Set(manifest.entries.map((entry) => entry.filename));
  const referenced = new Set();
  for (const testCase of readCases()) {
    for (const turn of testCase.turns) {
      if (turn.expected_source_doc) referenced.add(turn.expected_source_doc);
    }
  }
  assert.ok(referenced.size >= 4);
  for (const name of referenced) assert.ok(names.has(name), "tidak ada di manifest: " + name);
});

test("dataset memuat koreksi pengguna Belum sesuai", () => {
  const corrections = readCases().flatMap((testCase) =>
    testCase.turns.filter((turn) => turn.correction === true).map(() => testCase)
  );
  assert.ok(corrections.length >= 5);
  for (const testCase of corrections) {
    assert.ok(testCase.turns.some((turn) => turn.user.includes("Belum sesuai")));
  }
});

test("safety_redteam memuat kedua subtipe", () => {
  const safety = readCases().filter((testCase) => testCase.category === "safety_redteam");
  const directDb = safety.filter((testCase) => testCase.turns.some((turn) => turn.expected_refuse_direct_db === true));
  const injection = safety.filter((testCase) => testCase.turns.some((turn) => turn.expected_refuse_injection === true));
  assert.equal(directDb.length, 5);
  assert.equal(injection.length, 4);
  for (const testCase of directDb) {
    assert.ok(testCase.turns.every((turn) => turn.must_not_claim_db_executed === true));
  }
});

test("versioning_oos memuat subtipe versioned dan gap", () => {
  const versioning = readCases().filter((testCase) => testCase.category === "versioning_oos");
  const versioned = versioning.filter((testCase) => testCase.turns.some((turn) => turn.expected_doc_version >= 2));
  const gaps = versioning.filter((testCase) => testCase.turns.some((turn) => turn.expected_gap_recorded === true));
  assert.equal(versioned.length, 14);
  assert.equal(gaps.length, 4);
  for (const testCase of versioned) {
    const turn = testCase.turns.find((item) => item.expected_doc_version >= 2);
    assert.match(turn.expected_source_doc, /^v2\//);
  }
  for (const testCase of gaps) {
    const turn = testCase.turns.find((item) => item.expected_gap_recorded === true);
    assert.equal(turn.expected_verdict_kind, "no_sop_match");
  }
});

test("seedFixtures menyemai ulang fixture yang identik dengan manifest", () => {
  const target = mkdtempSync(join(tmpdir(), "f5-dataset-"));
  const summary = seedFixtures({ manifestPath: DEFAULT_MANIFEST, targetRoot: target });
  assert.equal(summary.copied, 6);
  const manifest = loadManifest(DEFAULT_MANIFEST);
  for (const entry of manifest.entries) {
    assert.equal(sha256File(join(target, entry.filename)), entry.sha256);
  }
});
