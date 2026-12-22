import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { parse } from "yaml";
import { charNgrams, jaccard, normalizeText, wordTokens } from "../scripts/check_holdout_isolation.mjs";

const read = (file) => readFileSync(new URL(file, import.meta.url), "utf8");
function features(input) {
  const text = normalizeText(input);
  return { text, grams: charNgrams(text), words: wordTokens(text) };
}

// Keep evaluation data entirely outside the builder. Use the D2 lexical thresholds.
test("agentic splits have zero ID or prompt overlap with golden and holdout", () => {
  const cases = ["golden_dataset", "holdout_dataset"].flatMap(
    (suite) => parse(read("../" + suite + "/cases.yaml"))
  );
  const ids = new Set(cases.map((c) => c.id));
  const targets = cases.flatMap((c) => c.turns.flatMap((t) => [t.user, t.log_paste].filter(Boolean))).map(features);
  assert.ok(targets.length >= cases.length && cases.length > 0);
  for (const split of ["train", "val"]) {
    const lines = read("../../training/agentic/data/" + split + ".jsonl").trim().split("\n");
    for (const line of lines) {
      const row = JSON.parse(line);
      assert.ok(!ids.has(row.id));
      ids.add(row.id);
      for (const m of row.messages.filter((msg) => msg.role === "user")) {
        const source = features(m.content);
        assert.ok(!targets.some((t) => source.text === t.text ||
          jaccard(source.grams, t.grams) >= 0.8 || jaccard(source.words, t.words) >= 0.8), row.id);
      }
    }
  }
});
