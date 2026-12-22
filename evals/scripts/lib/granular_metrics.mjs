// SPEC-F4 D4. Only citation metadata is normally observable, even for live runs.
const array = (value) => Array.isArray(value) ? value : [];
const basename = (s) => typeof s === "string" ? s.split(/[\\/]/).pop().trim().toLowerCase() : "";
const heading = (s) => typeof s === "string" ? s.trim().replace(/^#+\s*/, "").replace(/\s+/g, " ").toLowerCase() : "";
const grade = (target) => target.relevance_grade ?? 2;
const sum = (items, fn) => items.reduce((total, item) => total + fn(item), 0);
const discount = (g, index) => (2 ** g - 1) / Math.log2(index + 2);
const keys = ["chunk_recall_at_5", "context_precision_at_5", "context_recall_citation_proxy",
  "context_recall_text", "mrr_at_5", "ndcg_at_5"];
const counters = ["eligible_turns", "missing_observation_turns", "duplicate_hits_in_top5", "partial_doc_only_hits_at_5"];

function sameVersion(hit, target) {
  const sameDoc = target.doc_id
    ? hit.doc_id === target.doc_id
    : basename(target.source_filename) && basename(hit.source_filename) === basename(target.source_filename);
  return sameDoc && Number.isInteger(hit.doc_version)
    && (target.approved_versions ?? [target.doc_version]).includes(hit.doc_version);
}

function matches(hit, target) {
  return sameVersion(hit, target) && (target.chunk_id
    ? hit.chunk_id === target.chunk_id
    : heading(target.section_heading) && heading(target.section_heading) === heading(hit.section_heading));
}

function unique(hits) {
  const seen = new Set();
  return hits.filter((hit) => {
    const key = JSON.stringify([hit.doc_id || basename(hit.source_filename), hit.doc_version,
      (typeof hit.chunk_id === "string" && hit.chunk_id.trim()) || heading(hit.section_heading)]);
    if (seen.has(key)) return false;
    seen.add(key);
    return true;
  });
}

function measureTurn(targets, turn) {
  const hits = (turn?.finalCitations ? array(turn.finalCitations.hits)
    : array(turn?.citations).flatMap((event) => array(event?.hits))).map((hit) => hit ?? {});
  const raw = hits.slice(0, 5);
  const top = unique(raw);
  const all = unique(hits);
  // Stable grade order breaks ties by the original target index. Each hit consumes
  // at most one target, so DCG and IDCG draw from exactly the same gain budget.
  const ordered = targets.toSorted((a, b) => grade(b) - grade(a));
  const remaining = [...ordered];
  const assignments = [];
  const ideal = ordered.slice(0, 5).reduce((total, e, i) => total + discount(grade(e), i), 0);
  let matched = 0, precision = 0, rr = 0, dcg = 0, partial = 0;
  // The first top.length unique hits are exactly the unique hits of the raw
  // five slots. Later assignments only participate in full-context recall.
  for (const [i, hit] of all.entries()) {
    const index = remaining.findIndex((e) => matches(hit, e));
    if (index < 0) {
      if (i < top.length && targets.some((e) => sameVersion(hit, e))) partial++;
      continue;
    }
    const [target] = remaining.splice(index, 1);
    assignments.push({ target, hit });
    if (i >= top.length) continue;
    matched++;
    precision += matched / (i + 1);
    if (matched === 1) rr = 1 / (i + 1);
    dcg += discount(grade(target), i);
  }
  const verified = hits.length > 0 && hits.every((h) => h.truncated === false
    && typeof h.verified_visible_text === "string" && h.verified_visible_text.trim())
    && targets.every((e) => array(e.required_step_markers).length > 0);
  const covered = verified && assignments.filter(({ target, hit }) =>
    target.required_step_markers.every((marker) => hit.verified_visible_text.toLowerCase().includes(marker.toLowerCase())));
  return {
    eligible_turns: 1,
    missing_observation_turns: hits.length === 0 ? 1 : 0,
    duplicate_hits_in_top5: raw.length - top.length,
    partial_doc_only_hits_at_5: partial,
    chunk_recall_at_5: matched / targets.length,
    context_precision_at_5: matched ? precision / matched : 0,
    context_recall_citation_proxy: assignments.length / targets.length,
    context_recall_text: verified ? covered.length / targets.length : null,
    mrr_at_5: rr,
    ndcg_at_5: ideal ? dcg / ideal : 0
  };
}

function summarize(items, macros = false) {
  const eligible = items.filter((item) => item?.eligible_turns > 0);
  const result = Object.fromEntries(counters.map((key) => [key, sum(eligible, (item) => item[key])]));
  result.measured_turns = result.eligible_turns - result.missing_observation_turns;
  result.attribution_basis = "citation_metadata_proxy";
  if (macros) {
    result.eligible_cases = eligible.length;
    result.macro_turn_means = {};
    result.macro_case_means = {};
  }
  for (const key of keys) {
    const measured = eligible.length > 0 && eligible.every((item) => Number.isFinite(item[key]));
    const numerator = measured ? sum(eligible, (item) => item[key] * item.eligible_turns) : 0;
    const denominator = measured ? result.eligible_turns : 0;
    result[key] = measured ? numerator / denominator : null;
    if (macros) {
      result.macro_turn_means[key] = { numerator, denominator, mean: result[key] };
      const total = measured ? sum(eligible, (item) => item[key]) : 0;
      result.macro_case_means[key] = {
        numerator: total, denominator: measured ? eligible.length : 0, mean: measured ? total / eligible.length : null
      };
    }
  }
  result.text_coverage_status = result.context_recall_text === null
    ? "unmeasured_no_verified_visible_text" : "verified_evidence_text";
  result.text_attribution_basis = result.context_recall_text === null ? null : "verified_evidence_text";
  return result;
}

export function computeCaseGranularMetrics(caseDef, metadata) {
  const turns = [];
  for (const [i, turn] of array(caseDef?.turns).entries()) {
    const expected = array(turn?.expected_evidence);
    if (expected.length) turns.push(measureTurn(expected, metadata?.turns?.[i]));
  }
  return summarize(turns);
}

export function validGranularMetrics(value, expectedTurns) {
  if (!value || value.eligible_turns !== expectedTurns || value.attribution_basis !== "citation_metadata_proxy"
    || !counters.every((k) => Number.isSafeInteger(value[k]) && value[k] >= 0)
    || value.missing_observation_turns > expectedTurns
    || value.measured_turns !== expectedTurns - value.missing_observation_turns
    || value.duplicate_hits_in_top5 + value.partial_doc_only_hits_at_5 > 5 * value.measured_turns) return false;
  const unmeasured = value.context_recall_text === null;
  return value.text_coverage_status === (unmeasured ? "unmeasured_no_verified_visible_text" : "verified_evidence_text")
    && value.text_attribution_basis === (unmeasured ? null : "verified_evidence_text")
    && keys.every((k) => !expectedTurns || (k === "context_recall_text" && unmeasured)
      ? value[k] === null : Number.isFinite(value[k]) && value[k] >= 0 && value[k] <= 1);
}

export function aggregateGranularMetrics(cases) {
  // Case outcomes include failures without observations. Citation metrics keep
  // their own denominator of turns with expected evidence.
  const passed = (rows) => rows.filter((c) => c.pass === true).length;
  const group = (rows) => ({
    total_cases: rows.length,
    passed_cases: passed(rows),
    ...summarize(rows.map((c) => c.metrics?.granular_retrieval)
      .filter((g) => validGranularMetrics(g, g?.eligible_turns)), true)
  });
  const breakdown = (key) => Object.fromEntries(Object.entries(Object.groupBy(
    cases.filter((c) => typeof c[key] === "string"), (c) => c[key]
  )).map(([name, rows]) => [name, group(rows)]));
  const byCategory = breakdown("category");
  if (byCategory.no_answer) {
    const rows = cases.filter((c) => c.category === "no_answer");
    const subtypes = Object.groupBy(rows, (c) => c.scenario_subtype ?? "unknown");
    byCategory.no_answer.by_subtype = Object.fromEntries(Object.entries(subtypes).map(([type, items]) => {
      const count = passed(items);
      return [type, { passed: count, total: items.length, pass_rate: count / items.length }];
    }));
  }
  return {
    calibrated_status: "baseline_tracking_non_blocking",
    ...group(cases),
    by_segment: breakdown("segment"),
    by_category: byCategory
  };
}
