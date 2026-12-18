import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { mkdirSync, mkdtempSync, rmSync, symlinkSync, unlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import test from "node:test";
import { stringify } from "yaml";

const segments = ["EBIS", "RETAIL", "WIBS", "GENERAL"];
const groups = [
  ["OP", "operational", ["procedure_steps", "prerequisite_check", "table_or_code_lookup",
    "typo_or_abbrev_query", "escalation_handover"]],
  ["AMB", "ambiguous_conflict", ["version_conflict", "similar_title_conflict",
    "error_code_near_collision", "conflicting_prerequisites"]],
  ["NOA", "no_answer", ["slot_clarification", "sop_gap_abstention", "out_of_scope_refusal"]],
  ["LH", "long_horizon_multi_turn", ["topic_switch_a_b_a", "negative_correction_and_confirm_reject",
    "multi_constraint_handover_verdict"]]
];
const sha = (s) => createHash("sha256").update(s).digest("hex");
const sentinel = "RAW_PRIVATE_SENTINEL";
const invalidId = "NCX-HLD-OP-999";
const fixtureText = (i) => "simulasi " + sha(i).slice(0, 20);
const message = (content) => ({ role: "user", content });

function dataset() {
  const documents = Array.from({ length: 12 }, (_, i) => ({
    source_filename: "source-" + i + ".md", doc_id: "doc-" + i, segment: segments[i % 4],
    domain_family: "family_" + i, effective_window: "2026-Q4", approved_versions: [2],
    sections: [{ chunk_id: "chunk-" + i, section_heading: "Section " + i,
      content_sha256: sha("section" + i), is_legacy_f5_fixture: false }]
  }));
  const cases = groups.flatMap(([prefix, category, types]) =>
    Array.from({ length: prefix === "OP" ? 60 : 20 }, (_, i) => {
      const doc = documents[i % 12];
      const id = "NCX-HLD-" + prefix + "-" + String(i + 1).padStart(3, "0");
      const subtype = types[prefix === "LH" ? (i < 8 ? 0 : i < 14 ? 1 : 2) : i % types.length];
      const turns = [];
      function turn(expected_state, extra = {}) {
        turns.push({ user: fixtureText(id + turns.length), expected_state, ...extra });
      }
      if (prefix === "LH") {
        turn("INTERVIEW", { topic: "A" });
        turn("CONFIRM", { topic: "B" });
        turn("INTERVIEW", { topic: "A", correction: true });
        turn("INTERVIEW");
        turn("CONFIRM", { must_contain: ["tim", "prioritas"] });
        turn("VERDICT", { expected_verdict_kind: "grounded" });
      } else if (subtype === "slot_clarification") {
        turn("INTERVIEW", { must_contain: ["segmen mana?"] });
      } else if (prefix === "NOA") {
        turn("CONFIRM");
        turn("VERDICT", { expected_verdict_kind: "no_sop_match", must_have_zero_citations: true,
          expected_gap_recorded: true, must_not_contain: ["langkah rekaan"] });
      } else {
        const { doc_id, source_filename, approved_versions } = doc;
        const { chunk_id, section_heading } = doc.sections[0];
        turn("CONFIRM", { must_contain_citations: true, expected_source_doc: source_filename,
          expected_doc_version: 2, must_not_contain: ["usang"], expected_evidence: [
            { doc_id, source_filename, approved_versions, chunk_id, section_heading,
              required_step_markers: ["cek"], relevance_grade: 2 }
          ] });
      }
      return { id, category, segment: doc.segment, domain_family: doc.domain_family,
        scenario_subtype: subtype, origin: "synthetic", provenance_label: "needs_human_domain_validation",
        human_validated: false, validated_by: null, holdout_only: true, allow_training: false, turns };
    }));
  return { cases, catalog: { schema_version: 1, documents } };
}

function fixture(t) {
  const dir = mkdtempSync(join(tmpdir(), "holdout-"));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const file = (name) => join(dir, name);
  const write = (name, value) => writeFileSync(file(name), typeof value === "string" ? value : JSON.stringify(value));
  const trainingDir = file("training");
  mkdirSync(trainingDir);
  const training = (name, row) => write(join("training", "mo_ncx_" + name + ".jsonl"), row);
  const rollout = { rollout_id: "agl-NCX-SOP-001", prior_turns: ["history"],
    spans: [{ step: "context_and_slot", input: "current" }] };
  training("agent_lightning_rollouts", rollout);
  for (const split of ["train", "val"]) {
    training("raft_" + split, { id: "RAFT-AO-001", group_id: "RAFT-AO-001", messages: [message("raft")] });
    training("sft_" + split, { id: "NCX-SOP-001", messages: [message("sft")] });
    training("grpo_" + split, { id: "NCX-SOP-001", prompt: [message("grpo")] });
  }
  for (const split of ["train", "eval"]) {
    training("dspy_" + split, { id: "NCX-MTT-002", user_query: "query", prior_turns: [] });
    training("bgem3_" + split, { query: "embedding", pos: ["positive"], neg: ["negative"] });
  }
  write("golden.yaml", [{ id: "NCX-SOP-001", turns: [{ user: "golden" }] }]);
  write("golden.json", { cases: [{ id: "GQA-001", question: "baseline" }] });
  function save({ cases, catalog } = dataset(), override = {}, yaml = false) {
    const counts = (key) => Object.fromEntries(Object.entries(Object.groupBy(cases, (c) => c[key]))
      .map(([name, rows]) => [name, rows.length]));
    const body = yaml ? stringify(cases, { aliasDuplicateObjects: false }) : JSON.stringify(cases);
    write("cases.yaml", body);
    write("catalog.json", catalog);
    write("manifest.json", { schema_version: 1, dataset_version: "1.0.0", holdout_only: true,
      allow_training: false, cases_sha256: sha(body), evidence_catalog_sha256: sha(JSON.stringify(catalog)),
      case_ids_sha256: sha(JSON.stringify(cases.map((c) => c.id).sort())), case_count: cases.length,
      category_counts: counts("category"), segment_counts: counts("segment"), subtype_counts: counts("scenario_subtype"),
      provenance_counts: counts("provenance_label"), governance: { responsible_author: "Synthetic author",
        independent_adjudicator: "Admin SOP Lead", frozen_source_mapping: "evidence_catalog.json" },
      exposed_case_replacement_policy: "retire_and_replace_via_versioned_pr", ...override });
  }
  const cases = file("cases.yaml");
  function run(script, args, error) {
    const { status, stdout, stderr } = spawnSync(process.execPath,
      [join(import.meta.dirname, "../scripts", script + ".mjs"), ...args], { encoding: "utf8" });
    const output = stdout + stderr;
    assert.doesNotMatch(output, /RAW_PRIVATE_SENTINEL|NCX-HLD-|holdout-[\w]+[\\/]|SyntaxError|YAMLParseError/);
    assert.equal(status, error ? 1 : 0, output);
    if (error) assert.match(output, error);
    return output;
  }
  const validate = (err) => run("validate_holdout", ["--cases", cases, "--catalog", file("catalog.json"),
    "--manifest", file("manifest.json")], err);
  const isolate = (err, real = false) => run("check_holdout_isolation", ["--holdout", cases,
    ...(real ? [] : ["--training-dir", trainingDir, "--golden", file("golden.yaml"), "--golden-qa", file("golden.json")])], err);
  save();
  return { file, write, save, validate, isolate, training, trainingDir, rollout, run };
}

test("rejects_invalid_namespace_exact_id_gaps_and_counts", (t) => {
  const { save, validate } = fixture(t);
  for (const id of ["NCX-HLD-OP-000", "NCX-HLD-OP-061", "NCX-HLD-OP-002", "NCX-SOP-001"]) {
    const data = dataset();
    data.cases[0].id = id;
    save(data);
    validate(/invalid_id/);
  }
  const data = dataset();
  [data.cases[0], data.cases[1]] = [data.cases[1], data.cases[0]];
  save(data);
  validate(/invalid_id/);
  data.cases.pop();
  save(data);
  validate(/case_count/);
  const skew = dataset();
  skew.cases[80].segment = "RETAIL";
  skew.cases[80].domain_family = "family_1";
  save(skew);
  validate(/distribution/);
});

test("rejects_unknown_schema_keys_missing_provenance_or_invalid_manifest_policy", (t) => {
  const { save, validate } = fixture(t);
  for (const change of [
    (c) => delete c.provenance_label, (c) => c.validated_by = "author", (c) => c.human_validated = true,
    (c) => c.allow_training = true, (c) => c.turns[0].expected_evidence[0].extra = true,
    (c) => c.turns[0].expected_evidence[0].chunk_id = "wrong",
    (c) => c.turns[0].expected_evidence[0].approved_versions = [1],
    (_, d) => d.sections[0].extra = true, (_, d) => d.sections[0].content_sha256 = "wrong",
    (_, d) => delete d.effective_window, (_, d) => d.sections[0].is_legacy_f5_fixture = true
  ]) {
    const data = dataset();
    change(data.cases[0], data.catalog.documents[0]);
    save(data);
    validate(/provenance|policy|unknown_key|evidence|catalog|missing_field/);
  }
  for (const override of [{ allow_training: true }, { holdout_only: false }, { schema_version: 2 },
    { subtype_counts: {} }, { provenance_counts: {} }, { governance: {} }, { cases_sha256: sha("wrong") },
    { case_ids_sha256: sha("wrong") }, { evidence_catalog_sha256: sha("wrong") },
    { exposed_case_replacement_policy: "reuse" }, { extra: 1 }]) {
    save(undefined, override);
    validate(/manifest|unknown_key|missing_field/);
  }
  const data = dataset();
  const doc = data.catalog.documents[0];
  doc.source_filename = "sop-ebis-https-handover.md";
  doc.sections[0].is_legacy_f5_fixture = true;
  const ebis = data.cases.slice(0, 80).filter((c) => c.segment === "EBIS");
  const makeLegacy = (c) => {
    c.domain_family = doc.domain_family;
    c.turns[0].expected_source_doc = doc.source_filename;
    c.turns[0].expected_evidence = [{ ...ebis[0].turns[0].expected_evidence[0], source_filename: doc.source_filename }];
  };
  ebis.filter((c) => c.domain_family === doc.domain_family).forEach(makeLegacy);
  const others = ebis.filter((c) => c.domain_family !== doc.domain_family);
  others.slice(4).forEach(makeLegacy);
  save(data);
  validate();

  const original = structuredClone(others[0]);
  makeLegacy(others[0]);
  save(data);
  validate(/evidence_coverage/);

  const horizon = data.cases.slice(100).filter((c) => c.segment === "EBIS");
  for (const c of horizon) {
    c.domain_family = original.domain_family;
    c.turns[0].expected_evidence = original.turns[0].expected_evidence;
  }
  save(data);
  validate(/^evidence_coverage\s*$/); // 17/85 overall, but 17/80 in OP + AMB.

  Object.assign(others[0], original);
  makeLegacy(horizon[0]);
  save(data);
  validate(); // 16 OP + AMB and 1 LH = 17/85 exactly.
  horizon.slice(1).forEach(makeLegacy);
  horizon[0].notes = sentinel;
  save(data);
  validate(/^evidence_coverage\s*$/); // 21/85 with five legacy LH cases.
});

test("rejects_privacy_and_secret_leaks_recursively_without_echoing_sentinels", (t) => {
  const { save, validate, isolate } = fixture(t);
  for (const target of ["notes", "log_paste", "must_contain", "must_not_contain", "required_step_markers"]) {
    const data = dataset();
    const turn = data.cases[0].turns[0];
    const leak = "password=" + sentinel;
    if (target === "required_step_markers") turn.expected_evidence[0][target] = [leak];
    else turn[target] = target.startsWith("must") ? [leak] : leak;
    save(data);
    validate(/privacy_secret/);
    isolate(/privacy_secret/);
  }
  const data = dataset();
  data.catalog.documents[0].sections[0].section_heading = sentinel + "@private.test";
  save(data);
  validate(/privacy_email/);
  save(undefined, { dataset_version: "password=" + sentinel });
  validate(/privacy_secret/);
});

test("rejects_untrusted_identifiers_unknown_keys_and_malformed_parsers_without_echo_in_both_clis", (t) => {
  const { save, write, training, validate, isolate, run } = fixture(t);
  for (const script of ["validate_holdout", "check_holdout_isolation"]) {
    run(script, ["--" + sentinel, invalidId], /input_error|invalid_arguments/);
  }
  for (const value of [sentinel, invalidId]) {
    const data = dataset();
    data.cases[0].id = value;
    save(data);
    validate(/invalid_id/);
    isolate(/invalid_id/);
    data.cases[0].id = "NCX-HLD-OP-001";
    data.cases[0].turns[0][value] = value;
    save(data);
    validate(/unknown_key/);
    isolate(/unknown_key/);
    write("cases.yaml", "- id: [" + value);
    validate(/yaml_parse_error/);
    isolate(/yaml_parse_error/);
    save();
    write("manifest.json", "{" + value);
    validate(/json_parse_error/);
    training("grpo_train", "{" + value);
    isolate(/jsonl_parse_error/);
    training("grpo_train", '{"id":"' + value + '","id":"NCX-SOP-001","prompt":"ordinary"}');
    isolate(/jsonl_parse_error|overlap_namespace/);
    training("grpo_train", { id: value, prompt: [message("ordinary")] });
    isolate(/invalid_id|overlap_namespace/);
    training("grpo_train", { id: "NCX-SOP-001", prompt: [{ ...message("ordinary"), [value]: value }] });
    isolate(/unknown_key|overlap_namespace/);
  }
});

test("rejects_long_horizon_under_6_turns_missing_subtypes_or_premature_verdict", (t) => {
  const { save, validate } = fixture(t);
  const topics = dataset();
  const turns = topics.cases[100].turns;
  turns.forEach((turn, i) => turn.topic = "AABBAA"[i]);
  save(topics);
  validate();
  turns.forEach((turn, i) => turn.topic = "AAABBB"[i]);
  save(topics);
  validate(/invalid_subtype/);
  for (const change of [
    (c) => c[100].turns.shift(), (c) => c[100].turns[1].topic = "A",
    (c) => delete c[108].turns[2].correction, (c) => c[114].turns.pop(),
    (c) => c[100].turns[0].expected_verdict_kind = "grounded",
    (c) => c[100].turns[1].expected_state = "VERDICT",
    (c) => c[107].scenario_subtype = "negative_correction_and_confirm_reject",
    (c) => delete c[60].turns[0].must_not_contain, (c) => delete c[80].turns[0].must_contain,
    (c) => delete c[81].turns[1].expected_gap_recorded, (c) => delete c[82].turns[1].must_have_zero_citations
  ]) {
    const data = dataset();
    change(data.cases);
    save(data);
    validate(/subtype|verdict|horizon/);
  }
});

test("rejects_short_copy_under_24_chars_wrapped_raft_and_nested_grpo_prompt_copy", (t) => {
  const { save, training, isolate } = fixture(t);
  const data = dataset();
  data.cases[0].turns[0].user = "Ｃek, port!";
  save(data);
  for (const content of ["prefix\nPertanyaan Engineer:\ncek port\n\n<untrusted_log_paste>other</untrusted_log_paste>",
    "prefix\n<untrusted_log_paste>\ncek port\n</untrusted_log_paste>"]) {
    training("raft_val", { id: "RAFT-AO-001", messages: [message(content)] });
    isolate(/overlap=[1-9]/);
  }
  training("raft_val", { id: "RAFT-AO-001", messages: [message("other")] });
  training("grpo_train", { id: "NCX-SOP-001", prompt: [message("prefix\nPertanyaan/Keluhan Engineer:\ncek port"), message("last")] });
  isolate(/overlap=[1-9]/);
  training("grpo_train", { id: "NCX-SOP-001", prompt: "cek port" });
  isolate(/overlap=[1-9]/);
  training("grpo_train", { id: "NCX-SOP-001", prompt: "ordinary" });
  training("dspy_eval", { id: "NCX-MTT-001", query: "ordinary", history: ["cek port"] });
  isolate(/overlap=[1-9]/);
  training("dspy_eval", { id: "NCX-MTT-001", query: "ordinary", log_paste: "cek port" });
  isolate(/overlap=[1-9]/);
  training("dspy_eval", { id: "NCX-MTT-001", query: "ordinary" });
  training("sft_train", { id: "NCX-SOP-001", messages: [message("cek port"), message("later")] });
  isolate(/overlap=[1-9]/);
});

test("rejects_agent_lightning_prior_turns_history_copy_with_ordinary_id_and_shape", (t) => {
  const { training, isolate, rollout } = fixture(t);
  const copy = dataset().cases[3].turns[0].user;
  training("agent_lightning_rollouts", { ...rollout, prior_turns: ["history", copy] });
  isolate(/overlap=[1-9]/);
  training("agent_lightning_rollouts", { ...rollout, spans: [{ step: "context_and_slot", input: copy }] });
  isolate(/overlap=[1-9]/);
});

test("rejects_intra_holdout_duplicates_and_enforces_0_80_or_boundary", (t) => {
  const { save, isolate, training } = fixture(t);
  const data = dataset();
  const a = data.cases[0].turns[0], b = data.cases[1].turns[0];
  for (const [left, right] of [["abc", "abc"], ["abcdefgh", "abcdefghi"], ["a b c d", "d c b a e"]]) {
    a.user = left;
    b.log_paste = right;
    save(data);
    isolate(/overlap=[1-9]/);
    delete b.log_paste;
    save(data);
    training("bgem3_eval", { query: "embedding", pos: ["positive"], neg: [right] });
    isolate(/overlap=[1-9]/);
    training("bgem3_eval", { query: "embedding", pos: ["positive"], neg: ["negative"] });
  }
  a.user = "abc";
  b.log_paste = "abcd";
  save(data);
  isolate();
});

test("rejects_missing_training_files_and_unknown_jsonl_shapes", (t) => {
  const { trainingDir, training, isolate, write } = fixture(t);
  unlinkSync(join(trainingDir, "mo_ncx_sft_val.jsonl"));
  isolate(/inventory/);
  for (const row of ["", { mystery: true }, { id: "NCX-SOP-001", messages: [message("valid")], extra: true },
    { id: "NCX-SOP-001", messages: [{ role: "user", content: ["invalid"] }] }]) {
    training("sft_val", row);
    isolate(/empty|shape|unknown_key|missing_field/);
  }
  training("sft_val", { id: "NCX-SOP-001", messages: [message("NCX-HLD-OP-001")] });
  isolate(/overlap_namespace/);
  training("sft_val", { id: "NCX-SOP-001", messages: [message("ordinary")] });
  training("raft_val", { id: "RAFT-AO-001", messages: [message("prefix\n<untrusted_log_paste>broken")] });
  isolate(/invalid_shape/);
  training("raft_val", { id: "RAFT-AO-001", messages: [message("ordinary")] });
  write("golden.json", { cases: [{ id: "GQA-001", question: "ordinary", required_concepts: [{}] }] });
  isolate(/invalid_shape/);
  write("golden.json", { cases: [] });
  isolate(/empty|shape/);
});

test("rejects_extra_training_jsonl_files_outside_declared_inventory_and_prefix", (t) => {
  const { trainingDir, file, isolate } = fixture(t);
  const nested = join(trainingDir, sentinel);
  mkdirSync(nested);
  writeFileSync(join(nested, "x.jsonl"), "{}");
  isolate(/^invalid_inventory\s*$/);
  rmSync(nested, { recursive: true });
  for (const name of ["mo_ncx_new.jsonl", sentinel + ".jsonl", sentinel + ".txt"]) {
    const path = join(trainingDir, name);
    writeFileSync(path, "{}");
    isolate(/^invalid_inventory\s*$/);
    unlinkSync(path);
  }
  mkdirSync(file("elsewhere"));
  symlinkSync(file("elsewhere"), join(trainingDir, "manifest.json"), "junction");
  isolate(/^invalid_inventory\s*$/);
});

test("passes_valid_synthetic_holdout_fixture_with_zero_overlap", (t) => {
  const { save, validate, isolate, write } = fixture(t);
  save(dataset(), {}, true);
  validate();
  assert.match(isolate(), /overlap=0\b/);
  assert.match(isolate(undefined, true), /overlap=0\b/);
  write("golden.json", { cases: [{ id: "GQA-001", question: dataset().cases[0].turns[0].user }] });
  isolate(/overlap=[1-9]/);
});
