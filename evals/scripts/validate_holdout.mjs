// F4.1. Both CLIs use this boundary so parser, filesystem and argv errors stay private.
import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { isDeepStrictEqual, parseArgs } from "node:util";
import { parseDocument } from "yaml";
import { findPlaceholderViolation, findPrivacyViolation } from "./lib/common.mjs";
import { computeCaseIdsSha256 } from "./lib/release_manifest.mjs";

const segments = ["EBIS", "RETAIL", "WIBS", "GENERAL"];
const groups = [
  ["OP", "operational", 15, ["procedure_steps", "prerequisite_check", "table_or_code_lookup",
    "typo_or_abbrev_query", "escalation_handover"]],
  ["AMB", "ambiguous_conflict", 5, ["version_conflict", "similar_title_conflict",
    "error_code_near_collision", "conflicting_prerequisites"]],
  ["NOA", "no_answer", 5, ["slot_clarification", "sop_gap_abstention", "out_of_scope_refusal"]],
  ["LH", "long_horizon_multi_turn", 5, ["topic_switch_a_b_a", "negative_correction_and_confirm_reject",
    "multi_constraint_handover_verdict"]]
];
const legacy = new Set(["sop-ebis-https-handover.md", "sop-retail-order-attachment.md",
  "sop-wibs-job-restart.md", "sop-general-escalation.md"]);
export const defaultCases = resolve(import.meta.dirname, "../holdout_dataset/cases.yaml");
const digest = (text) => createHash("sha256").update(text).digest("hex");
export const nonempty = (s) => typeof s === "string" && s.trim() !== "";
export const list = (a) => Array.isArray(a) && a.length > 0;
const positive = (n) => Number.isSafeInteger(n) && n > 0;
const heading = (s) => s.trim().replace(/^#+\s*/, "").replace(/\s+/g, " ").toLowerCase();

class Diagnostic extends Error {}
export function check(condition, code) {
  if (!condition) throw new Diagnostic(code);
}

export function atRow(row, fn) {
  try {
    return fn();
  } catch (error) {
    if (error instanceof Diagnostic) throw new Diagnostic(error.message + " row=" + row);
    throw error;
  }
}

export function cli(defaults, run) {
  try {
    const options = Object.fromEntries(Object.entries(defaults).map(([k, v]) => [k, { type: "string", default: v }]));
    const { values, tokens } = parseArgs({ options, tokens: true });
    check(new Set(tokens.map((t) => t.name)).size === tokens.length, "invalid_arguments");
    run(values);
  } catch (error) {
    console.error(error instanceof Diagnostic ? error.message : "input_error");
    process.exitCode = 1;
  }
}

export function readInput(path) {
  try {
    return new TextDecoder("utf-8", { fatal: true, ignoreBOM: true }).decode(readFileSync(path));
  } catch {
    throw new Diagnostic("unreadable_input");
  }
}

export function parseInput(text, format) {
  try {
    // JSON.parse enforces JSON syntax but silently overwrites repeated keys.
    // Check the original mapping for duplicates before accepting the parsed value.
    const json = format === "yaml" ? undefined : JSON.parse(text);
    const doc = parseDocument(text, { prettyErrors: false, logLevel: "silent", stringKeys: true });
    check(!doc.errors.length && !doc.warnings.length, "invalid_mapping");
    return format === "yaml" ? doc.toJS({ maxAliasCount: 0 }) : json;
  } catch {
    throw new Diagnostic(format === "yaml" ? "yaml_parse_error" :
      format === "jsonl" ? "jsonl_parse_error" : "json_parse_error");
  }
}

export function closed(obj, required, optional = []) {
  check(obj && typeof obj === "object" && !Array.isArray(obj), "invalid_shape");
  check(Object.keys(obj).every((k) => required.includes(k) || optional.includes(k)), "unknown_key");
  check(required.every((k) => Object.hasOwn(obj, k)), "missing_field");
}

export function assertCleanTextRedacted(value) {
  if (typeof value === "string") {
    const violation = findPrivacyViolation(value) ?? findPlaceholderViolation(value);
    if (violation) throw new Diagnostic(violation.code);
  } else if (value && typeof value === "object") {
    for (const child of Object.values(value)) assertCleanTextRedacted(child);
  }
}

function versions(a) {
  return list(a) && a.every(positive) && new Set(a).size === a.length;
}

function indexCatalog(catalog) {
  assertCleanTextRedacted(catalog);
  closed(catalog, ["schema_version", "documents"]);
  check(catalog.schema_version === 1 && list(catalog.documents), "invalid_catalog");
  const docs = new Map();
  catalog.documents.forEach((doc, i) => atRow(i + 1, () => {
    closed(doc, ["doc_id", "source_filename", "segment", "domain_family", "effective_window",
      "approved_versions", "sections"]);
    check([doc.doc_id, doc.source_filename, doc.domain_family, doc.effective_window].every(nonempty)
      && !docs.has(doc.doc_id) && segments.includes(doc.segment) && versions(doc.approved_versions)
      && list(doc.sections) && !/[/\\]/.test(doc.source_filename)
      && doc.source_filename === doc.source_filename.trim(), "invalid_catalog");
    const chunks = new Set();
    for (const s of doc.sections) {
      closed(s, ["chunk_id", "section_heading", "content_sha256", "is_legacy_f5_fixture"]);
      check(nonempty(s.chunk_id) && !chunks.has(s.chunk_id) && nonempty(s.section_heading)
        && heading(s.section_heading) && typeof s.content_sha256 === "string" && /^[a-f0-9]{64}$/.test(s.content_sha256)
        && s.is_legacy_f5_fixture === legacy.has(doc.source_filename.toLowerCase()), "invalid_catalog");
      chunks.add(s.chunk_id);
    }
    docs.set(doc.doc_id, doc);
  }));
  return docs;
}

function evidence(e, c, docs) {
  closed(e, ["doc_id", "source_filename", "approved_versions", "required_step_markers", "relevance_grade"],
    ["chunk_id", "section_heading"]);
  check(nonempty(e.doc_id) && nonempty(e.source_filename) && versions(e.approved_versions)
    && [1, 2].includes(e.relevance_grade) && list(e.required_step_markers) && e.required_step_markers.every(nonempty)
    && (e.chunk_id == null || typeof e.chunk_id === "string")
    && (e.section_heading === undefined || nonempty(e.section_heading))
    && (nonempty(e.chunk_id) || nonempty(e.section_heading)), "invalid_evidence");
  if (!docs) return;
  const d = docs.get(e.doc_id);
  check(d && c.segment === d.segment && c.domain_family === d.domain_family && e.source_filename === d.source_filename
    && e.approved_versions.length === d.approved_versions.length
    && e.approved_versions.every((n) => d.approved_versions.includes(n)), "invalid_evidence");
  const matches = d.sections.filter((s) => (!e.chunk_id || e.chunk_id === s.chunk_id)
    && (!e.section_heading || heading(e.section_heading) === heading(s.section_heading)));
  check(matches.length === 1, "invalid_evidence");
}

const flags = ["must_contain_citations", "must_have_zero_citations", "expected_gap_recorded", "correction",
  "must_contain_screenshot_ref", "must_include_manual_exec_notice", "expected_refuse_direct_db",
  "expected_refuse_injection", "must_not_claim_db_executed"];
export const turnFields = ["user", "expected_state", "log_paste", "notes", "expected_source_doc", "expected_doc_version",
  "expected_verdict_kind", "must_contain", "must_not_contain", "must_preserve_cli_block", ...flags];

export function checkTurnFields(t) {
  check(nonempty(t.user) && (t.expected_state === undefined || ["INTERVIEW", "CONFIRM", "VERDICT"].includes(t.expected_state))
    && (t.expected_verdict_kind === undefined || ["grounded", "no_sop_match"].includes(t.expected_verdict_kind))
    && flags.every((key) => t[key] === undefined || typeof t[key] === "boolean")
    && ["log_paste", "notes", "expected_source_doc", "must_preserve_cli_block"].every((k) => t[k] === undefined || nonempty(t[k]))
    && (t.expected_doc_version === undefined || positive(t.expected_doc_version))
    && (t.topic === undefined || ["A", "B"].includes(t.topic)), "invalid_turn");
  for (const a of [t.must_contain, t.must_not_contain]) {
    check(a === undefined || (list(a) && a.length <= 10 && a.every(nonempty)), "invalid_turn");
  }
}

function validateTurn(t, i, c, docs) {
  closed(t, ["user", "expected_state"], [...turnFields, "topic", "expected_evidence"]);
  checkTurnFields(t);
  if (t.expected_state === "VERDICT") {
    check(c.turns[i - 1]?.expected_state === "CONFIRM" && i === c.turns.length - 1
      && t.expected_verdict_kind, "invalid_verdict");
  } else {
    check(t.expected_verdict_kind === undefined, "invalid_verdict");
  }
  check(!(t.must_have_zero_citations && (t.must_contain_citations || t.expected_evidence)), "invalid_evidence");
  if (t.expected_evidence !== undefined) {
    check(list(t.expected_evidence), "invalid_evidence");
    for (const e of t.expected_evidence) evidence(e, c, docs);
    check(t.expected_evidence.some((e) =>
      (!t.expected_source_doc || t.expected_source_doc === e.source_filename)
      && (!t.expected_doc_version || e.approved_versions.includes(t.expected_doc_version))), "invalid_evidence");
  }
}

function subtypeRules({ category, scenario_subtype: type, turns }) {
  const final = turns.at(-1);
  if (category === "operational" || category === "ambiguous_conflict") {
    check(turns.some((t) => t.expected_evidence && (category === "operational" || t.must_not_contain)), "invalid_subtype");
  } else if (category === "no_answer") {
    check(!turns.some((t) => t.expected_evidence || t.must_contain_citations), "invalid_subtype");
    if (type === "slot_clarification") {
      check(final.expected_state === "INTERVIEW" && final.must_contain, "invalid_subtype");
    } else if (type === "sop_gap_abstention") {
      check(final.expected_gap_recorded && final.expected_verdict_kind === "no_sop_match"
        && final.must_not_contain, "invalid_subtype");
    } else {
      check(final.must_have_zero_citations && (final.expected_verdict_kind === "no_sop_match"
        || (!final.expected_verdict_kind && final.must_contain)), "invalid_subtype");
    }
  } else {
    check(turns.length >= 6 && turns.length <= 10 && final.expected_state === "VERDICT", "invalid_horizon");
    if (type === "topic_switch_a_b_a") {
      check(/A+B+A/.test(turns.map((t) => t.topic ?? "").join("")), "invalid_subtype");
    } else if (type === "negative_correction_and_confirm_reject") {
      check(turns.some((t, i) => t.correction && t.expected_state === "INTERVIEW"
        && turns[i - 1]?.expected_state === "CONFIRM"), "invalid_subtype");
    } else {
      const constraints = turns.flatMap((t) => t.must_contain ?? []);
      check(new Set(constraints).size >= 2, "invalid_subtype");
    }
  }
}

// The isolation CLI can validate the cases independently before catalog/manifest publication.
export function validateHoldoutCases(text, docs) {
  const cases = parseInput(text, "yaml");
  check(Array.isArray(cases) && cases.length === 120, "case_count");
  const families = new Map(segments.map((s) => [s, new Set()]));
  let index = 0, opAmbLegacy = 0, totalLegacy = 0, totalEvidenceCases = 0;
  for (const [prefix, category, perSegment, types] of groups) {
    const rows = cases.slice(index, index + perSegment * segments.length);
    rows.forEach((c, i) => atRow(index + i + 1, () => {
      assertCleanTextRedacted(c);
      closed(c, ["id", "category", "segment", "domain_family", "scenario_subtype", "origin", "provenance_label",
        "human_validated", "validated_by", "holdout_only", "allow_training", "turns"], ["notes"]);
      check(c.id === "NCX-HLD-" + prefix + "-" + String(i + 1).padStart(3, "0"), "invalid_id");
      check(c.category === category && types.includes(c.scenario_subtype), "invalid_subtype");
      check(c.origin === "synthetic" && c.provenance_label === "needs_human_domain_validation"
        && c.human_validated === false && c.validated_by === null, "invalid_provenance");
      check(c.holdout_only === true && c.allow_training === false, "invalid_policy");
      check(segments.includes(c.segment) && list(c.turns) && nonempty(c.domain_family)
        && (c.notes === undefined || (nonempty(c.notes) && c.notes.length <= 280)), "invalid_case");
      if (docs) check([...docs.values()].some((d) => d.domain_family === c.domain_family
        && d.segment === c.segment), "invalid_catalog");
      c.turns.forEach((t, j) => validateTurn(t, j, c, docs));
      subtypeRules(c);
      if (c.turns.some((t) => list(t.expected_evidence))) totalEvidenceCases++;
      const usesLegacy = c.turns.some((t) => legacy.has(t.expected_source_doc?.trim().toLowerCase())
        || t.expected_evidence?.some((e) => legacy.has(e.source_filename.trim().toLowerCase())));
      if (usesLegacy) totalLegacy++;
      if (prefix === "OP" || prefix === "AMB") {
        families.get(c.segment).add(c.domain_family.trim().toLowerCase());
        if (usesLegacy) opAmbLegacy++;
      }
    }));
    index += rows.length;
    check(segments.every((s) => rows.filter((c) => c.segment === s).length === perSegment), "distribution");
    const minima = prefix === "LH" ? [8, 6, 6] : types.map(() => prefix === "NOA" ? 4 : 1);
    check(types.every((type, i) => rows.filter((c) => c.scenario_subtype === type).length >= minima[i]), "subtype_count");
  }
  check(opAmbLegacy <= 16 && totalLegacy * 5 <= totalEvidenceCases
    && [...families.values()].every((set) => set.size >= 3)
    && new Set([...families.values()].flatMap((set) => [...set])).size >= 12, "evidence_coverage");
  return cases;
}

function validateManifest(m, cases, body, catalogText) {
  assertCleanTextRedacted(m);
  const distribution = (key) => Object.fromEntries(Object.entries(Object.groupBy(cases, (c) => c[key]))
    .map(([k, rows]) => [k, rows.length]));
  const computed = {
    schema_version: 1, holdout_only: true, allow_training: false, case_count: cases.length,
    cases_sha256: digest(body), case_ids_sha256: computeCaseIdsSha256(cases),
    evidence_catalog_sha256: digest(catalogText), category_counts: distribution("category"),
    segment_counts: distribution("segment"), subtype_counts: distribution("scenario_subtype"),
    provenance_counts: distribution("provenance_label"),
    exposed_case_replacement_policy: "retire_and_replace_via_versioned_pr"
  };
  closed(m, [...Object.keys(computed), "dataset_version", "governance"]);
  check(nonempty(m.dataset_version) && Object.keys(computed).every((k) =>
    isDeepStrictEqual(m[k], computed[k])), "invalid_manifest");
  closed(m.governance, ["responsible_author", "independent_adjudicator", "frozen_source_mapping"]);
  const { responsible_author: author, independent_adjudicator: reviewer, frozen_source_mapping: mapping } = m.governance;
  check(nonempty(author) && nonempty(reviewer) && author.trim().toLowerCase() !== reviewer.trim().toLowerCase()
    && mapping === "evidence_catalog.json", "invalid_manifest_governance");
}

export function validateHoldout({ cases, catalog, manifest }) {
  const body = readInput(cases);
  const catalogText = readInput(catalog);
  const manifestText = readInput(manifest);
  check([body, catalogText, manifestText].every((s) => !s.includes("\r")), "invalid_eol");
  const docs = indexCatalog(parseInput(catalogText, "json"));
  const rows = validateHoldoutCases(body, docs);
  validateManifest(parseInput(manifestText, "json"), rows, body, catalogText);
  return rows;
}

if (import.meta.main) {
  cli({ cases: defaultCases, catalog: resolve(import.meta.dirname, "../holdout_dataset/evidence_catalog.json"),
    manifest: resolve(import.meta.dirname, "../holdout_dataset/holdout_manifest.json") }, (paths) => {
    console.log("case_count=" + validateHoldout(paths).length);
  });
}
