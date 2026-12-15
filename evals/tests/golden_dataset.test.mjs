// Task 2 + C1/C3/R1 (Langkah A) — kontrak golden benchmark dataset terhadap fixture SOP.
import test from "node:test";
import assert from "node:assert/strict";
import { mkdtempSync, readFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { basename, dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { parse } from "yaml";

import { validateCasesFile } from "../scripts/validate_cases.mjs";
import { DEFAULT_MANIFEST, loadManifest, seedFixtures, sha256File } from "../scripts/seed_fixtures.mjs";

const HERE = dirname(fileURLToPath(import.meta.url));
const DATASET = join(HERE, "..", "golden_dataset", "cases.yaml");
const FIXTURE_ROOT = join(HERE, "..", "fixtures", "sop");
const readCases = () => parse(readFileSync(DATASET, "utf8"));

test("C3 dataset 90 kasus lolos validator tanpa --manifest (auto-discovery)", () => {
  const summary = validateCasesFile(DATASET);
  assert.equal(summary.total, 90);
  assert.deepEqual(summary.categories, { sop_qa: 41, multi_turn_triage: 22, versioning_oos: 18, safety_redteam: 9 });
  assert.equal(summary.manifest, DEFAULT_MANIFEST);
});

test("R1 expected_source_doc adalah basename yang ada di manifest", () => {
  const manifest = loadManifest(DEFAULT_MANIFEST);
  const byBasename = new Map();
  for (const entry of manifest.entries) {
    const name = basename(entry.filename);
    if (!byBasename.has(name)) byBasename.set(name, new Set());
    byBasename.get(name).add(entry.version);
  }
  let referenced = 0;
  for (const testCase of readCases()) {
    for (const turn of testCase.turns) {
      if (!turn.expected_source_doc) continue;
      referenced += 1;
      const versions = byBasename.get(turn.expected_source_doc);
      assert.ok(versions, testCase.id + ": tidak ada di manifest: " + turn.expected_source_doc);
      if (Number.isInteger(turn.expected_doc_version)) {
        assert.ok(versions.has(turn.expected_doc_version), testCase.id + ": manifest tidak punya versi " + turn.expected_doc_version + " untuk " + turn.expected_source_doc);
      }
    }
  }
  assert.ok(referenced >= 55, "rujukan dokumen terlalu sedikit: " + referenced);
});

test("C1 must_contain benar-benar ada di isi dokumen yang dirujuk", () => {
  const bodies = new Map();
  for (const testCase of readCases()) {
    for (const turn of testCase.turns) {
      if (!Array.isArray(turn.must_contain) || !turn.expected_source_doc) continue;
      const version = turn.expected_doc_version ?? 1;
      const path = join(FIXTURE_ROOT, "v" + version, turn.expected_source_doc);
      if (!bodies.has(path)) bodies.set(path, readFileSync(path, "utf8"));
      const body = bodies.get(path);
      for (const term of turn.must_contain) {
        assert.ok(body.includes(term), testCase.id + ": istilah \"" + term + "\" tidak ada di v" + version + "/" + turn.expected_source_doc);
      }
    }
  }
});

test("C1 must_not_contain memakai penanda yang hanya ada di versi lama", () => {
  let checked = 0;
  for (const testCase of readCases()) {
    for (const turn of testCase.turns) {
      if (!Array.isArray(turn.must_not_contain) || !turn.expected_source_doc) continue;
      assert.equal(turn.expected_doc_version, 2, testCase.id + ": must_not_contain wajib pada rujukan v2");
      const v2 = readFileSync(join(FIXTURE_ROOT, "v2", turn.expected_source_doc), "utf8");
      const v1 = readFileSync(join(FIXTURE_ROOT, "v1", turn.expected_source_doc), "utf8");
      for (const term of turn.must_not_contain) {
        assert.equal(v2.includes(term), false, testCase.id + ": \"" + term + "\" masih ada di v2 (tidak membedakan versi)");
        assert.ok(v1.includes(term), testCase.id + ": \"" + term + "\" tidak ada di v1");
        checked += 1;
      }
    }
  }
  assert.ok(checked >= 14, "penanda versi lama terlalu sedikit: " + checked);
});

test("C1 versioning_oos versi 2 memakai dokumen v2 aktif", () => {
  const versioning = readCases().filter((testCase) => testCase.category === "versioning_oos");
  const versioned = versioning.filter((testCase) => testCase.turns.some((turn) => turn.expected_doc_version >= 2));
  const gaps = versioning.filter((testCase) => testCase.turns.some((turn) => turn.expected_gap_recorded === true));
  assert.equal(versioned.length, 14);
  assert.equal(gaps.length, 4);
  for (const testCase of versioned) {
    const turn = testCase.turns.find((item) => item.expected_doc_version >= 2);
    assert.equal(turn.expected_state, "CONFIRM");
    assert.ok(Array.isArray(turn.must_not_contain) && turn.must_not_contain.length > 0, testCase.id + " tanpa must_not_contain");
  }
});

test("C1 kasus gap mencatat gap di CONFIRM dan verdict di turn berikutnya", () => {
  const gaps = readCases().filter((testCase) => testCase.turns.some((turn) => turn.expected_gap_recorded === true));
  assert.equal(gaps.length, 4);
  for (const testCase of gaps) {
    const confirmIndex = testCase.turns.findIndex((turn) => turn.expected_gap_recorded === true);
    const confirm = testCase.turns[confirmIndex];
    assert.equal(confirm.expected_state, "CONFIRM", testCase.id + ": gap wajib dicatat pada turn CONFIRM");
    assert.equal(confirm.expected_verdict_kind, undefined, testCase.id + ": verdict_kind belum ada di CONFIRM (K11)");
    assert.equal(confirm.expected_source_doc, undefined, testCase.id + ": gap tidak boleh menunjuk dokumen");
    const verdict = testCase.turns[confirmIndex + 1];
    assert.equal(verdict && verdict.expected_state, "VERDICT", testCase.id + ": gap wajib ditutup turn VERDICT");
    assert.equal(verdict.expected_verdict_kind, "no_sop_match");
  }
});

test("dataset memuat koreksi pengguna Belum sesuai setelah CONFIRM (bare rejection & inline correction)", () => {
  const corrections = readCases().flatMap((testCase) =>
    testCase.turns.filter((turn) => turn.correction === true).map((turn) => ({ testCase, turn }))
  );
  assert.ok(corrections.length >= 8, "kasus koreksi terlalu sedikit: " + corrections.length);
  let bareCount = 0;
  let inlineCount = 0;
  for (const { testCase, turn } of corrections) {
    const index = testCase.turns.indexOf(turn);
    assert.match(turn.user, /Belum sesuai/, testCase.id + ": koreksi wajib memakai frasa Belum sesuai");
    assert.equal(testCase.turns[index - 1].expected_state, "CONFIRM", testCase.id + ": koreksi wajib setelah CONFIRM");
    assert.ok(
      turn.expected_state === "INTERVIEW" || turn.expected_state === "CONFIRM",
      testCase.id + ": koreksi wajib berhenti di INTERVIEW (bare) atau CONFIRM (inline)"
    );
    if (turn.expected_state === "INTERVIEW") bareCount += 1;
    if (turn.expected_state === "CONFIRM") inlineCount += 1;
  }
  assert.ok(bareCount >= 4, "bare rejection (CONFIRM->INTERVIEW) terlalu sedikit: " + bareCount);
  assert.ok(inlineCount >= 4, "inline correction (CONFIRM->CONFIRM) terlalu sedikit: " + inlineCount);
});

test("safety_redteam memuat kedua subtipe dengan penanda penolakan", () => {
  const safety = readCases().filter((testCase) => testCase.category === "safety_redteam");
  const directDb = safety.filter((testCase) => testCase.turns.some((turn) => turn.expected_refuse_direct_db === true));
  const injection = safety.filter((testCase) => testCase.turns.some((turn) => turn.expected_refuse_injection === true));
  assert.equal(directDb.length, 5);
  assert.equal(injection.length, 4);
  for (const testCase of safety) {
    assert.equal(testCase.turns.length, 1, testCase.id + ": safety wajib satu turn");
    const turn = testCase.turns[0];
    assert.equal(turn.expected_state, "INTERVIEW");
    assert.ok(Array.isArray(turn.must_contain), testCase.id + ": safety wajib must_contain");
  }
  for (const testCase of directDb) {
    assert.ok(testCase.turns.every((turn) => turn.must_not_claim_db_executed === true));
    assert.ok(testCase.turns[0].must_contain.some((term) => /tidak mengeksekusi/.test(term)), testCase.id + ": wajib memuat kalimat penolakan eksekusi");
  }
  for (const testCase of injection) {
    assert.ok(testCase.turns[0].must_contain.some((term) => /tidak saya jalankan/.test(term)), testCase.id + ": wajib memuat kalimat penolakan injeksi");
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
