// Offline D2 inventory and lexical disjointness checks. No corpus text or IDs in diagnostics.
import { readdirSync } from "node:fs";
import { join, resolve } from "node:path";
import { atRow, check, checkTurnFields, cli, closed, defaultCases, list, nonempty, parseInput, readInput,
  turnFields, validateHoldoutCases } from "./validate_holdout.mjs";

const inventory = new Map([
  ["mo_ncx_sft_train.jsonl", "sft"], ["mo_ncx_sft_val.jsonl", "sft"],
  ["mo_ncx_grpo_train.jsonl", "grpo"], ["mo_ncx_grpo_val.jsonl", "grpo"],
  ["mo_ncx_dspy_train.jsonl", "dspy"], ["mo_ncx_dspy_eval.jsonl", "dspy"],
  ["mo_ncx_raft_train.jsonl", "raft"], ["mo_ncx_raft_val.jsonl", "raft"],
  ["mo_ncx_bgem3_train.jsonl", "bgem3"], ["mo_ncx_bgem3_eval.jsonl", "bgem3"],
  ["mo_ncx_agent_lightning_rollouts.jsonl", "agent"]
]);

export function normalizeText(text) {
  return text.normalize("NFKC").toLowerCase().replace(/[^a-z0-9_-]+/g, " ").trim();
}

export function charNgrams(norm, n = 5) {
  if (norm.length < n) return new Set(norm ? [norm] : []);
  const grams = new Set();
  for (let i = 0; i <= norm.length - n; i++) grams.add(norm.slice(i, i + n));
  return grams;
}

export function wordTokens(norm) {
  return new Set(norm ? norm.split(" ") : []);
}

export function jaccard(a, b) {
  if (a.size > b.size) return jaccard(b, a);
  let common = 0;
  for (const item of a) if (b.has(item)) common++;
  const union = a.size + b.size - common;
  return union ? common / union : 0;
}

function features(norm) {
  return { norm, grams: charNgrams(norm), words: wordTokens(norm) };
}

function near(a, b) {
  // Even a perfect subset cannot pass when the size ratio is below the threshold.
  return Math.min(a.size, b.size) >= 0.8 * Math.max(a.size, b.size) && jaccard(a, b) >= 0.8;
}

function overlaps(a, b) {
  return a.norm === b.norm || near(a.grams, b.grams) || near(a.words, b.words);
}

const idKeys = ["id", "case_id", "group_id", "source_case_id", "rollout_id"];
const trainingId = /^(?:(?:agl-|RAFT-SFT-)?NCX-(?:SOP|MTT|VER|SAFE|AUG-ZDB|AUG-INJ)|(?:RAFT-)?GQA|RAFT-(?:AO|OOS|DP|INJ|ZDB))-\d{3}$/;
function checkIds(row, holdoutIds) {
  for (const k of idKeys) {
    if (!Object.hasOwn(row, k)) continue;
    const id = row[k];
    check(nonempty(id), "invalid_id");
    check(!holdoutIds.has(id.replace(/^(?:agl-|RAFT-SFT-|RAFT-)/, "")), "overlap_id overlap=1");
    check(trainingId.test(id), "invalid_id");
  }
}

function strings(values, allowEmpty = false) {
  check(Array.isArray(values) && (allowEmpty || values.length) && values.every(nonempty), "invalid_shape");
  return values;
}

function messages(values) {
  check(list(values), "invalid_shape");
  const result = [];
  for (const m of values) {
    closed(m, ["role", "content"]);
    check(["user", "system", "assistant"].includes(m.role) && nonempty(m.content), "invalid_shape");
    if (m.role === "user") result.push(m.content);
  }
  return strings(result);
}

function prompt(value) {
  return typeof value === "string" ? strings([value]) : messages(value);
}

function* unwrap(value) {
  yield value;
  let start = null;
  for (const tag of value.matchAll(/<\/?untrusted_log_paste>/gi)) {
    if (tag[0][1] === "/") {
      check(start !== null, "invalid_shape");
      yield value.slice(start, tag.index);
      start = null;
    } else {
      check(start === null, "invalid_shape");
      start = tag.index + tag[0].length;
    }
  }
  check(start === null, "invalid_shape");
  const question = /(?:Pertanyaan(?:\/Keluhan)?|Keluhan) Engineer:[ \t]*\r?\n/i;
  for (const part of value.split(question).slice(1)) {
    yield part.split(/<untrusted_log_paste>/i, 1)[0];
  }
}

function validateSpec(spec) {
  closed(spec, [], ["expected_state", "expected_source_doc", "expected_doc_version", "must_contain_citations",
    "must_contain", "must_not_contain", "must_preserve_cli_block", "expected_refuse_direct_db",
    "expected_refuse_injection", "must_not_claim_db_executed", "expected_verdict_kind"]);
  for (const [k, v] of Object.entries(spec)) {
    if (k === "must_contain" || k === "must_not_contain") strings(v, true);
    else if (k === "expected_doc_version") check(v === null || Number.isInteger(v), "invalid_shape");
    else if (["expected_source_doc", "expected_state", "expected_verdict_kind", "must_preserve_cli_block"].includes(k)) {
      check(v === null || nonempty(v), "invalid_shape");
    } else check(typeof v === "boolean", "invalid_shape");
  }
}

function agentTexts(row) {
  const out = [...strings(row.prior_turns, true)];
  check(list(row.spans), "invalid_shape");
  let hasInput = false;
  for (const s of row.spans) {
    closed(s, [], ["step", "input", "observation", "output", "user_query", "prompt", "messages"]);
    check(["input", "observation", "output", "user_query", "prompt", "messages"].some((k) => k in s), "invalid_shape");
    for (const key of ["step", "observation", "output"]) {
      if (key in s) check(typeof s[key] === "string", "invalid_shape");
    }
    if ("input" in s) {
      out.push(...strings([s.input]));
      hasInput = true;
    }
  }
  for (const obj of [row, ...row.spans]) {
    if ("prompt" in obj) out.push(...prompt(obj.prompt));
    if ("user_query" in obj) out.push(...strings([obj.user_query]));
    if ("messages" in obj) out.push(...messages(obj.messages));
  }
  check(hasInput, "invalid_shape");
  if ("reward_breakdown" in row) {
    closed(row.reward_breakdown, [], ["cognitive_structure", "citation_grounding", "cli_verbatim",
      "zero_db_advisory", "stage_discipline", "privacy_penalty"]);
    check(Object.values(row.reward_breakdown).every(Number.isFinite), "invalid_shape");
  }
  return out;
}

const schemas = {
  sft: [["id", "messages"], ["teacher_score"]],
  raft: [["id", "messages"], ["source", "raft_type", "oracle_doc_id", "distractor_doc_ids", "num_chunks"]],
  grpo: [["id", "prompt"], ["spec"]],
  dspy: [["id"], ["user_query", "query", "prior_turns", "history", "log_paste", "sop_context", "spec", "reference_completion"]],
  agent: [["rollout_id", "prior_turns", "spans"], ["prompt", "user_query", "messages", "agent_harness", "reward",
    "normalized_reward", "reward_breakdown", "colab_safe"]],
  bgem3: [["query", "pos", "neg"], []]
};

function trainingTexts(row, kind, ids) {
  const [required, optional] = schemas[kind];
  closed(row, required, [...idKeys, "category", "segment", ...optional]);
  checkIds(row, ids);
  for (const k of ["category", "segment", "source", "raft_type", "agent_harness", "sop_context", "reference_completion"]) {
    if (k in row) check(typeof row[k] === "string", "invalid_shape");
  }
  for (const k of ["teacher_score", "num_chunks", "reward", "normalized_reward"]) {
    if (k in row) check(Number.isFinite(row[k]), "invalid_shape");
  }
  if ("spec" in row) validateSpec(row.spec);
  if ("colab_safe" in row) check(typeof row.colab_safe === "boolean", "invalid_shape");
  if ("oracle_doc_id" in row) check(row.oracle_doc_id === null || nonempty(row.oracle_doc_id), "invalid_shape");
  if ("distractor_doc_ids" in row) strings(row.distractor_doc_ids, true);
  switch (kind) {
    case "sft":
    case "raft": return messages(row.messages);
    case "grpo": return prompt(row.prompt);
    case "agent": return agentTexts(row);
    case "bgem3": return [...strings([row.query]), ...strings(row.pos), ...strings(row.neg)];
    case "dspy": {
      check("user_query" in row || "query" in row, "invalid_shape");
      const values = ["user_query", "query", "log_paste"].filter((k) => k in row).map((k) => row[k]);
      for (const key of ["prior_turns", "history"]) {
        if (key in row) values.push(...strings(row[key], true));
      }
      return strings(values);
    }
  }
}

function readTraining(dir, ids, add) {
  const entries = readdirSync(dir, { withFileTypes: true });
  check(entries.every((entry) => entry.isFile() && (inventory.has(entry.name) || entry.name === "manifest.json"))
    && entries.filter((entry) => inventory.has(entry.name)).length === inventory.size, "invalid_inventory");
  for (const [file, kind] of inventory) {
    const body = readInput(join(dir, file));
    check(nonempty(body), "empty_input");
    const lines = body.replace(/\r?\n$/, "").split(/\r?\n/);
    lines.forEach((line, i) => atRow(i + 1, () => {
      const row = parseInput(line, "jsonl");
      // Also inspect decoded JSON to catch escaped namespace characters, including in keys.
      check(!/NCX-HLD-/i.test(line) && !/NCX-HLD-/i.test(JSON.stringify(row)), "overlap_namespace overlap=1");
      for (const text of trainingTexts(row, kind, ids)) {
        for (const part of unwrap(text)) add(part);
      }
    }));
  }
}

function readGolden(path, format, ids, add) {
  const root = parseInput(readInput(path), format);
  if (!Array.isArray(root)) {
    closed(root, ["cases"], ["schema_version", "description"]);
    for (const k of ["schema_version", "description"]) if (k in root) check(nonempty(root[k]), "invalid_shape");
  }
  const cases = Array.isArray(root) ? root : root.cases;
  check(list(cases), "empty_input");
  cases.forEach((c, i) => atRow(i + 1, () => {
    closed(c, ["id"], [...idKeys, "category", "segment", "notes", "turns", "query", "question", "expected_stage",
      "expected_doc_keywords", "required_concepts", "forbidden_substrings", "expect_handover", "feedback_scenarios"]);
    checkIds(c, ids);
    check("turns" in c || "query" in c || "question" in c, "invalid_shape");
    for (const k of ["category", "segment", "notes", "expected_stage"]) {
      if (k in c) check(typeof c[k] === "string", "invalid_shape");
    }
    for (const k of ["expected_doc_keywords", "required_concepts", "forbidden_substrings", "feedback_scenarios"]) {
      if (k in c) strings(c[k], true);
    }
    if ("expect_handover" in c) check(typeof c.expect_handover === "boolean", "invalid_shape");
    for (const key of ["query", "question"]) if (key in c) add(c[key]);
    if ("turns" in c) {
      check(list(c.turns), "invalid_shape");
      for (const t of c.turns) {
        closed(t, ["user"], turnFields);
        checkTurnFields(t);
        add(t.user);
        if ("log_paste" in t) add(t.log_paste);
      }
    }
  }));
}

export function checkIsolation({ holdout, "training-dir": dir, golden, "golden-qa": qa }) {
  const cases = validateHoldoutCases(readInput(holdout));
  const ids = new Set(cases.map((c) => c.id));
  const corpus = new Set();
  function add(text) {
    check(nonempty(text), "invalid_shape");
    const norm = normalizeText(text);
    if (norm) corpus.add(norm);
  }
  readTraining(dir, ids, add);
  readGolden(golden, "yaml", ids, add);
  readGolden(qa, "json", ids, add);
  const held = [];
  let count = 0;
  for (const c of cases) {
    for (const t of c.turns) {
      for (const text of [t.user, t.log_paste]) {
        if (!text) continue;
        const norm = normalizeText(text);
        if (!norm) continue;
        const current = features(norm);
        for (const prev of held) if (overlaps(prev, current)) count++;
        held.push(current);
      }
    }
  }
  for (const norm of corpus) {
    const candidate = features(norm);
    for (const item of held) if (overlaps(item, candidate)) count++;
  }
  return count;
}

if (import.meta.main) {
  cli({ holdout: defaultCases, "training-dir": resolve(import.meta.dirname, "../../training/data"),
    golden: resolve(import.meta.dirname, "../golden_dataset/cases.yaml"),
    "golden-qa": resolve(import.meta.dirname, "../golden-sop-qa.json") }, (paths) => {
    const count = checkIsolation(paths);
    console.log("overlap=" + count);
    if (count) process.exitCode = 1;
  });
}
