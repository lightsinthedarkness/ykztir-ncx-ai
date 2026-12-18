import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import test from "node:test";
import { checkIsolation } from "../scripts/check_holdout_isolation.mjs";
import { loadManifest } from "../scripts/seed_fixtures.mjs";
import { defaultCases, validateHoldout } from "../scripts/validate_holdout.mjs";

const evals = resolve(import.meta.dirname, "..");
const training = resolve(evals, "../training");
// checkIsolation independently verifies this exact inventory against its fixed allowlist.
const trainingFiles = new Set(readdirSync(join(training, "data")).filter((name) => name.endsWith(".jsonl")));

function checkDataFile(path) {
  const prefix = "training/data/";
  if (!path.startsWith(prefix) || !trainingFiles.has(path.slice(prefix.length))) {
    throw new Error("forbidden loader input");
  }
}

function checkLoaderPaths(source, file) {
  // The BGE notebook and its generator write a derived FlagEmbedding file in Colab.
  if (file === join("colab", "finetune_bgem3_flagembedding_onnx.ipynb")
    || file === join("colab", "build_bgem3_colab.py")) {
    source = source.replace('FLAG_TRAIN_JSONL = Path("/content/flag_train_bge_m3.jsonl")', "");
  }
  const calls = /\b(?:os\.path\.join|(?:pathlib\.)?(?:Pure)?Path)\s*\(([^()]*)\)/g;
  for (const [, args] of source.matchAll(calls)) {
    const parts = [];
    for (const arg of args.split(",")) {
      const part = arg.trim();
      const literal = part.match(/^[rRuU]?(['"])(.*?)\1$/s);
      if (!literal) {
        if (!parts.length && /^(repo_root|REPO_ROOT)$/.test(part)) continue;
        parts.push(/^(DATA_DIR|data_dir|out_dir|out)$/.test(part) ? "training/data" : "<dynamic>");
        continue;
      }
      parts.push(literal[2].replaceAll("\\", "/"));
      if (/\.jsonl$/i.test(literal[2])) checkDataFile(parts.join("/"));
    }
  }
  if (/\.ipynb$/i.test(file)) {
    const inputs = /(?:\b(?:open|load_jsonl|read_jsonl)\s*\(\s*|\bdata_dir\s*\/\s*|\b\w*path\s*=\s*)['"]([^'"]+\.jsonl)['"]/gi;
    for (const [, path] of source.matchAll(inputs)) {
      if (!trainingFiles.has(path)) checkDataFile(path.replaceAll("\\", "/"));
    }
    for (const [, path] of source.matchAll(/['"]([^'"\s]*[\\/][^'"\s]+\.jsonl)['"]/gi)) {
      checkDataFile(path.replaceAll("\\", "/"));
    }
  }
}

function scanTraining(root) {
  const guard = join("tests", "test_holdout_isolation.py");
  for (const file of readdirSync(root, { recursive: true })) {
    if (file === guard || !/\.(py|toml|ya?ml|json|sh|ipynb|[cm]?js|ts)$/i.test(file)) continue;
    const raw = readFileSync(join(root, file), "utf8");
    // Inspect decoded notebook/config strings too. Fold split path components and concatenations.
    const decode = (s) => s.replace(/\\(?:u([0-9a-f]{4})|x([0-9a-f]{2}))/gi,
      (_, unicode, hex) => String.fromCharCode(parseInt(unicode ?? hex, 16)));
    const text = decode(raw);
    const compact = text.normalize("NFKC").toLowerCase().replace(/[^a-z0-9]/g, "");
    if (/holdout|ncxhld|evidencecatalog/.test(compact)
      || /casesya?ml/.test(compact.replaceAll("evalsgoldendatasetcasesyaml", ""))) {
      throw new Error("forbidden training reference");
    }
    if (/\.ipynb$/i.test(file)) {
      for (const cell of JSON.parse(raw).cells) {
        if (cell.cell_type && cell.cell_type !== "code") continue;
        const source = Array.isArray(cell.source) ? cell.source.join("") : cell.source;
        checkLoaderPaths(decode(source), file);
      }
    } else if (/\.py$/i.test(file)) {
      checkLoaderPaths(text, file);
    }
  }
}

test("holdout_120_cases_pass_schema_catalog_subtypes_and_manifest", () => {
  const catalog = join(evals, "holdout_dataset/evidence_catalog.json");
  const rows = validateHoldout({
    cases: defaultCases,
    catalog,
    manifest: join(evals, "holdout_dataset/holdout_manifest.json")
  });
  assert.equal(rows.length, 120);

  // The synthetic section body consists of its ordered step markers joined by LF.
  // For F5, hash the trimmed Markdown section body without its heading.
  const { documents } = JSON.parse(readFileSync(catalog, "utf8"));
  const { entries } = loadManifest();
  const targets = rows.flatMap((row) => row.turns.flatMap((turn) => turn.expected_evidence ?? []));
  const legacy = new Set();
  for (const doc of documents) {
    for (const section of doc.sections) {
      const matches = targets.filter((e) => e.doc_id === doc.doc_id && e.section_heading === section.section_heading);
      assert.ok(matches.length, "unreferenced catalog section");
      let body = matches[0].required_step_markers.join("\n");
      if (section.is_legacy_f5_fixture) {
        legacy.add(doc.source_filename);
        const fixture = entries.find((f) => f.docId === doc.doc_id && f.segment === doc.segment
          && f.version === doc.approved_versions[0] && f.filename === "v" + f.version + "/" + doc.source_filename);
        assert.ok(fixture, "missing F5 source");
        body = readFileSync(fixture.path, "utf8").split("## " + section.section_heading + "\n")[1]
          .split("\n## ")[0].trim();
      }
      assert.ok(matches.every((e) => e.required_step_markers.every((marker) => body.includes(marker))));
      assert.equal(createHash("sha256").update(body).digest("hex"), section.content_sha256);
    }
  }
  assert.equal(legacy.size, 4);
});

test("holdout_has_zero_overlap_with_all_11_training_files_and_golden", () => {
  assert.equal(checkIsolation({
    holdout: defaultCases,
    "training-dir": join(training, "data"),
    golden: join(evals, "golden_dataset/cases.yaml"),
    "golden-qa": join(evals, "golden-sop-qa.json")
  }), 0);
});

test("training_pipeline_never_references_holdout_dataset_and_catches_injected_builder_ref", (t) => {
  scanTraining(training);
  const root = mkdtempSync(join(tmpdir(), "builder-"));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  const builder = join(root, "builder.py");
  writeFileSync(builder, 'cases = "evals/golden_dataset/cases.yaml"\n'
    + 'data = Path("training", "data", "mo_ncx_sft_train.jsonl")\n'
    + 'val = os.path.join(DATA_DIR, "mo_ncx_grpo_val.jsonl")\n');
  scanTraining(root);
  for (const ref of ['"evals/holdout_dataset/cases.yaml"', '"hold" + "out_manifest.json"',
    '"NCX-HLD-OP-001"', '"h\\u006fldout_dataset"', 'root / split / "cases.yaml"', '"cas\\x65s.yaml"']) {
    writeFileSync(builder, "cases = " + ref + "\n");
    assert.throws(() => scanTraining(root), /forbidden training reference/);
  }
  writeFileSync(builder, "");
  const notebook = join(root, "extra.ipynb");
  writeFileSync(notebook, JSON.stringify({ cells: [{ source: ['path = "h\\u006fldout_dataset"'] }] }));
  assert.throws(() => scanTraining(root), /forbidden training reference/);
  writeFileSync(notebook, JSON.stringify({ cells: [] }));
  for (const expr of ['os.path.join("other", "mo_ncx_sft_train.jsonl")',
    'Path("other", "mo_ncx_sft_train.jsonl")', 'pathlib.Path("other/bad.jsonl")',
    'PurePath(DATA_DIR, "bad.jsonl")', 'Path("data_dir", "mo_ncx_sft_train.jsonl")']) {
    writeFileSync(builder, "path = " + expr);
    assert.throws(() => scanTraining(root), /forbidden loader input/);
  }
  writeFileSync(builder, "");
  for (const expr of ['"other/bad.jsonl"', 'Path("other", "mo_ncx_sft_train.jsonl")',
    'load_jsonl("bad.jsonl")', 'data_dir / "other.jsonl"']) {
    writeFileSync(notebook, JSON.stringify({ cells: [{ source: ["path = " + expr] }] }));
    assert.throws(() => scanTraining(root), /forbidden loader input/);
  }
});
