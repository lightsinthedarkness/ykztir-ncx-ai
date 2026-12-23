import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { join, resolve } from "node:path";
import test from "node:test";
import { charNgrams, jaccard, normalizeText, wordTokens } from "../scripts/check_holdout_isolation.mjs";
import { defaultCases, readInput, validateHoldoutCases } from "../scripts/validate_holdout.mjs";

const evalsDir = resolve(import.meta.dirname, "..");
const opsDataDir = resolve(evalsDir, "../training/ops_real/data");

function features(norm) {
  return { norm, grams: charNgrams(norm), words: wordTokens(norm) };
}

function near(a, b) {
  return Math.min(a.size, b.size) >= 0.8 * Math.max(a.size, b.size) && jaccard(a, b) >= 0.8;
}

function overlaps(a, b) {
  return a.norm === b.norm || near(a.grams, b.grams) || near(a.words, b.words);
}

test("ops_real_datasets_have_zero_overlap_with_120_holdout_cases", () => {
  const holdoutCases = validateHoldoutCases(readInput(defaultCases));
  assert.equal(holdoutCases.length, 120);

  const holdoutIds = new Set(holdoutCases.map((c) => c.id));
  const holdoutFeatures = [];
  for (const c of holdoutCases) {
    for (const t of c.turns) {
      for (const txt of [t.user, t.log_paste]) {
        if (!txt) continue;
        const norm = normalizeText(txt);
        if (norm) holdoutFeatures.push(features(norm));
      }
    }
  }

  const candidateTexts = [];
  for (const fname of [
    "bgem3_ops_train.jsonl",
    "bgem3_ops_eval.jsonl",
    "raft_ops_train.jsonl",
    "raft_ops_val.jsonl",
    "sft_ops_train.jsonl",
    "sft_ops_val.jsonl",
  ]) {
    const raw = readFileSync(join(opsDataDir, fname), "utf8");
    assert.ok(!/NCX-HLD-/i.test(raw), `forbidden holdout namespace in ${fname}`);
    for (const line of raw.split(/\r?\n/).filter(Boolean)) {
      const row = JSON.parse(line);
      if (row.id) assert.ok(!holdoutIds.has(row.id), `overlapping id ${row.id}`);
      if (row.query) candidateTexts.push(row.query);
      if (Array.isArray(row.messages)) {
        for (const msg of row.messages) {
          if (msg.role === "user") candidateTexts.push(msg.content);
        }
      }
    }
  }

  const uat = JSON.parse(readFileSync(join(opsDataDir, "uat_ops_eval_cases.json"), "utf8"));
  for (const c of uat.cases) {
    assert.ok(!holdoutIds.has(c.id));
    candidateTexts.push(c.query);
  }

  let overlapCount = 0;
  for (const txt of candidateTexts) {
    const norm = normalizeText(txt);
    if (!norm) continue;
    const cand = features(norm);
    for (const held of holdoutFeatures) {
      if (overlaps(cand, held)) overlapCount++;
    }
  }
  assert.equal(overlapCount, 0, `expected 0 overlap between ops_real and holdout, got ${overlapCount}`);
});
