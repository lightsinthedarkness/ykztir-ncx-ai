// Single source of truth untuk otorisasi Golden Benchmark Dataset rilis resmi (CR-08, CR-16, CR-17).
// Dipakai bersama oleh check_thresholds.mjs, load_tests.mjs, dan run_eval.mjs.
import { createHash } from "node:crypto";
import { existsSync, readFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { parse as parseYaml } from "yaml";

import { ValidationError } from "./common.mjs";
import { validateCasesText } from "../validate_cases.mjs";

const HERE = dirname(fileURLToPath(import.meta.url));
export const REPO_ROOT = resolve(HERE, "../../..");
export const DEFAULT_CASES = join(REPO_ROOT, "evals", "golden_dataset", "cases.yaml");
export const DEFAULT_RELEASE_MANIFEST = join(REPO_ROOT, "evals", "golden_dataset", "release_manifest.json");

const SHA256_RE = /^[0-9a-f]{64}$/;
const isPlainObject = (v) => v !== null && typeof v === "object" && !Array.isArray(v);

export function computeCaseIdsSha256(entries) {
  const ids = entries
    .map((e) => (isPlainObject(e) && typeof e.case_id === "string" ? e.case_id : isPlainObject(e) && typeof e.id === "string" ? e.id : ""))
    .sort();
  return createHash("sha256").update(JSON.stringify(ids)).digest("hex");
}

export function computeCategoryCounts(entries) {
  const counts = {};
  for (const e of entries) {
    const cat = isPlainObject(e) && typeof e.category === "string" ? e.category : "<unknown>";
    counts[cat] = (counts[cat] || 0) + 1;
  }
  return counts;
}

/**
 * Validasi terstruktur setiap entri manifest sebelum membaca properti nested apa pun (CR-17).
 * Mengembalikan { ok, errors }.
 */
export function validateManifestEntries(entries) {
  if (!Array.isArray(entries) || entries.length === 0) {
    return { ok: false, errors: ["manifest entries wajib array non-kosong"] };
  }
  const errors = [];
  const seen = new Set();
  for (let i = 0; i < entries.length; i += 1) {
    const item = entries[i];
    if (!isPlainObject(item)) {
      errors.push("manifest.entries[" + i + "] bukan plain object");
      continue;
    }
    if (typeof item.case_id !== "string" || item.case_id.trim().length === 0) {
      errors.push("manifest.entries[" + i + "].case_id wajib string non-kosong");
    } else if (seen.has(item.case_id)) {
      errors.push("manifest.entries[" + i + "].case_id duplikat: " + item.case_id);
    } else {
      seen.add(item.case_id);
    }
    if (typeof item.category !== "string" || item.category.trim().length === 0) {
      errors.push("manifest.entries[" + i + "].category wajib string non-kosong");
    }
    if (!Number.isInteger(item.expected_turns) || item.expected_turns < 1) {
      errors.push("manifest.entries[" + i + "].expected_turns wajib integer >= 1");
    }
    if (
      !isPlainObject(item.flags) ||
      typeof item.flags.direct_db !== "boolean" ||
      typeof item.flags.injection !== "boolean"
    ) {
      errors.push("manifest.entries[" + i + "].flags wajib plain object { direct_db: boolean, injection: boolean }");
    }
  }
  return { ok: errors.length === 0, errors };
}

function freezeManifest(manifest) {
  const frozenEntries = Object.freeze(
    manifest.entries.map((e) =>
      Object.freeze({
        case_id: e.case_id,
        category: e.category,
        expected_turns: e.expected_turns,
        flags: Object.freeze({ direct_db: e.flags.direct_db, injection: e.flags.injection })
      })
    )
  );
  return Object.freeze({
    manifestPath: manifest.manifestPath,
    sha256: manifest.sha256,
    case_ids_sha256: manifest.case_ids_sha256,
    case_count: manifest.case_count,
    category_counts: Object.freeze({ ...manifest.category_counts }),
    entries: frozenEntries
  });
}

/** Muat manifest kasus dari path YAML tertentu beserta validasi terstruktur & SHA-256 (CR-17, R4-F03). */
export function loadCaseManifest(casesPath = DEFAULT_CASES) {
  if (typeof casesPath !== "string" || casesPath.trim().length === 0) {
    throw new ValidationError("manifest_invalid", "path manifest kasus wajib string non-kosong");
  }
  const resolved = resolve(casesPath);
  if (!existsSync(resolved)) {
    throw new ValidationError("manifest_missing", "berkas manifest kasus tidak ditemukan: " + resolved);
  }
  let bytes;
  try {
    bytes = readFileSync(resolved);
  } catch (err) {
    throw new ValidationError(
      "manifest_invalid",
      "gagal membaca berkas manifest kasus (" + resolved + "): " + (err && err.message ? err.message : String(err))
    );
  }
  const sha256 = createHash("sha256").update(bytes).digest("hex");
  let raw;
  try {
    raw = parseYaml(bytes.toString("utf8"));
  } catch (err) {
    throw new ValidationError(
      "manifest_invalid",
      "gagal parse YAML manifest kasus (" + resolved + "): " + (err && err.message ? err.message : String(err))
    );
  }
  if (!Array.isArray(raw) || raw.length === 0) {
    throw new ValidationError("manifest_invalid", "manifest kasus kosong atau bukan array: " + resolved);
  }
  const entries = [];
  for (let i = 0; i < raw.length; i += 1) {
    const item = raw[i];
    if (!isPlainObject(item)) {
      throw new ValidationError("manifest_invalid", "entri YAML kasus[" + i + "] bukan object: " + resolved);
    }
    if (typeof item.id !== "string" || item.id.trim().length === 0) {
      throw new ValidationError("manifest_invalid", "entri YAML kasus[" + i + "].id wajib string non-kosong: " + resolved);
    }
    if (typeof item.category !== "string" || item.category.trim().length === 0) {
      throw new ValidationError("manifest_invalid", "entri YAML kasus[" + i + "].category wajib string non-kosong: " + resolved);
    }
    if (!Array.isArray(item.turns) || item.turns.length === 0 || item.turns.some((t) => !isPlainObject(t))) {
      throw new ValidationError("manifest_invalid", "entri YAML kasus[" + i + "].turns wajib array non-kosong berisi object: " + resolved);
    }
    entries.push({
      case_id: item.id,
      category: item.category,
      expected_turns: item.turns.length,
      flags: {
        direct_db: item.turns.some((t) => t.expected_refuse_direct_db === true),
        injection: item.turns.some((t) => t.expected_refuse_injection === true)
      }
    });
  }
  const check = validateManifestEntries(entries);
  if (!check.ok) {
    throw new ValidationError("manifest_invalid", check.errors.slice(0, 5).join("; "));
  }
  return freezeManifest({
    manifestPath: resolved,
    sha256,
    case_ids_sha256: computeCaseIdsSha256(entries),
    case_count: entries.length,
    category_counts: computeCategoryCounts(entries),
    entries
  });
}

/** Muat dan verifikasi release_manifest.json resmi dari repository. */
export function loadOfficialReleasePolicy(policyPath = DEFAULT_RELEASE_MANIFEST) {
  if (typeof policyPath !== "string" || policyPath.trim().length === 0) {
    throw new ValidationError("release_manifest_invalid", "path release_manifest.json wajib string non-kosong");
  }
  const resolved = resolve(policyPath);
  if (!existsSync(resolved)) {
    throw new ValidationError("release_manifest_missing", "berkas otorisasi rilis tidak ditemukan: " + resolved);
  }
  let policy;
  try {
    policy = JSON.parse(readFileSync(resolved, "utf8"));
  } catch (err) {
    throw new ValidationError("release_manifest_invalid", "gagal parse release_manifest.json: " + err.message);
  }
  if (
    !isPlainObject(policy) ||
    typeof policy.dataset_version !== "string" ||
    !SHA256_RE.test(String(policy.cases_sha256 ?? "")) ||
    !SHA256_RE.test(String(policy.case_ids_sha256 ?? "")) ||
    !Number.isInteger(policy.case_count) ||
    policy.case_count < 1 ||
    !isPlainObject(policy.category_counts) ||
    Object.values(policy.category_counts).some((count) => !Number.isInteger(count) || count < 0)
  ) {
    throw new ValidationError("release_manifest_invalid", "struktur release_manifest.json tidak valid");
  }
  return Object.freeze({ policyPath: resolved, ...policy, category_counts: Object.freeze({ ...policy.category_counts }) });
}

/**
 * Muat snapshot kanonis resmi dari disk secara independen dan pastikan cocok 100%
 * dengan release_manifest.json (CR-16).
 */
export function loadImmutableOfficialManifest(
  policyPath = DEFAULT_RELEASE_MANIFEST,
  officialCasesPath = DEFAULT_CASES
) {
  const policy = loadOfficialReleasePolicy(policyPath);
  const manifest = loadCaseManifest(officialCasesPath);
  // R4-F03: Selaraskan kontrak SPEC §2.6–§2.7 — validasi penuh cases.yaml resmi dengan validateCasesText.
  try {
    validateCasesText(readFileSync(manifest.manifestPath, "utf8"), { sourcePath: manifest.manifestPath });
  } catch (err) {
    throw new ValidationError(
      "release_manifest_invalid",
      "cases.yaml resmi gagal validasi skema validateCasesText: " + (err && err.message ? err.message : String(err))
    );
  }
  if (manifest.sha256 !== policy.cases_sha256) {
    throw new ValidationError(
      "release_manifest_invalid",
      "file cases.yaml resmi di disk (" + manifest.sha256.slice(0, 12) + ") != release_manifest.json (" + policy.cases_sha256.slice(0, 12) + ")"
    );
  }
  if (manifest.case_ids_sha256 !== policy.case_ids_sha256 || manifest.case_count !== policy.case_count) {
    throw new ValidationError("release_manifest_invalid", "identitas/jumlah kasus cases.yaml resmi tidak cocok release_manifest.json");
  }
  for (const [cat, expectedCount] of Object.entries(policy.category_counts)) {
    if (manifest.category_counts[cat] !== expectedCount) {
      throw new ValidationError(
        "release_manifest_invalid",
        "distribusi kategori cases.yaml resmi (" + cat + "=" + (manifest.category_counts[cat] ?? 0) + ") != release_manifest.json (" + expectedCount + ")"
      );
    }
  }
  return Object.freeze({ policy, manifest });
}

/**
 * Verifikasi bahwa kandidat manifest (dari CLI/API/buildTests) identik secara kriptografis
 * DAN semantik 1:1 (case_id, category, expected_turns, flags) dengan snapshot resmi di disk (CR-08, CR-16, CR-17).
 * Mengembalikan { ok, reasons, policy, officialManifest }.
 */
export function verifyAgainstOfficialRelease(
  candidateManifest,
  policyPath = DEFAULT_RELEASE_MANIFEST,
  officialCasesPath = DEFAULT_CASES
) {
  const { policy, manifest: official } = loadImmutableOfficialManifest(policyPath, officialCasesPath);
  const reasons = [];
  if (!isPlainObject(candidateManifest) || !Array.isArray(candidateManifest.entries)) {
    return { ok: false, reasons: ["kandidat manifest tidak valid"], policy, officialManifest: official };
  }
  const entryCheck = validateManifestEntries(candidateManifest.entries);
  if (!entryCheck.ok) {
    return { ok: false, reasons: entryCheck.errors.slice(0, 5), policy, officialManifest: official };
  }
  if (candidateManifest.sha256 !== policy.cases_sha256) {
    reasons.push(
      "cases_sha256 (" + String(candidateManifest.sha256).slice(0, 12) + ") != official (" + policy.cases_sha256.slice(0, 12) + ")"
    );
  }
  const idsSha = computeCaseIdsSha256(candidateManifest.entries);
  if (idsSha !== policy.case_ids_sha256) {
    reasons.push("case_ids_sha256 tidak cocok dengan dataset rilis resmi");
  }
  if (candidateManifest.entries.length !== policy.case_count) {
    reasons.push("jumlah kasus (" + candidateManifest.entries.length + ") != official (" + policy.case_count + ")");
  }
  const actualCounts = computeCategoryCounts(candidateManifest.entries);
  for (const [cat, expectedCount] of Object.entries(policy.category_counts)) {
    if (actualCounts[cat] !== expectedCount) {
      reasons.push("kategori " + cat + " (" + (actualCounts[cat] ?? 0) + ") != official (" + expectedCount + ")");
    }
  }
  // CR-16: Rekonsiliasi semantik 1:1 terhadap snapshot resmi di disk (cegah mutasi in-memory dengan hash lama).
  const officialById = new Map(official.entries.map((e) => [e.case_id, e]));
  const semanticDrifts = [];
  for (const cand of candidateManifest.entries) {
    const ref = officialById.get(cand.case_id);
    if (!ref) continue;
    if (cand.category !== ref.category) {
      semanticDrifts.push(cand.case_id + ".category (" + cand.category + " != " + ref.category + ")");
    }
    if (cand.expected_turns !== ref.expected_turns) {
      semanticDrifts.push(cand.case_id + ".expected_turns (" + cand.expected_turns + " != " + ref.expected_turns + ")");
    }
    if (cand.flags.direct_db !== ref.flags.direct_db || cand.flags.injection !== ref.flags.injection) {
      semanticDrifts.push(cand.case_id + ".flags menyimpang dari definisi kanonis resmi");
    }
  }
  if (semanticDrifts.length > 0) {
    reasons.push("canonical_semantic_drift: " + semanticDrifts.slice(0, 5).join(", "));
  }
  return { ok: reasons.length === 0, reasons, policy, officialManifest: official };
}
