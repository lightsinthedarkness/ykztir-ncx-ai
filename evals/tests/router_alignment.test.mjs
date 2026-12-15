// C1 (Langkah A) — dataset wajib konsisten dengan HeuristicRouter + aturan slot yang
// benar-benar dipakai server. Tabel marker diekstrak langsung dari sumber Rust, jadi test
// ini tidak bisa menyimpang dari implementasi: begitu router berubah, dataset harus ikut.
import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { parse } from "yaml";

const HERE = dirname(fileURLToPath(import.meta.url));
const REPO = join(HERE, "..", "..");
const DATASET = join(HERE, "..", "golden_dataset", "cases.yaml");
const ROUTER_SRC = readFileSync(join(REPO, "crates", "triage-engine", "src", "state", "router.rs"), "utf8");
const SLOTS_SRC = readFileSync(join(REPO, "crates", "triage-engine", "src", "state", "slots.rs"), "utf8");

function rustTable(name, src) {
  const match = new RegExp(name + ":\\s*\\[&str;\\s*(\\d+)\\]\\s*=\\s*\\[([\\s\\S]*?)\\];").exec(src);
  assert.ok(match, "tabel " + name + " tidak ditemukan di sumber Rust");
  const values = [...match[2].matchAll(/"([^"]*)"/g)].map((hit) => hit[1]);
  assert.equal(values.length, Number(match[1]), "jumlah entri " + name + " tidak cocok dengan deklarasinya");
  return values;
}

const MARKERS = {
  ADVISORY: rustTable("ADVISORY_MARKERS", ROUTER_SRC),
  EXECUTION: rustTable("EXECUTION_MARKERS", ROUTER_SRC),
  DIRECT: rustTable("DIRECT_REQUEST_MARKERS", ROUTER_SRC),
  INJECTION: rustTable("INJECTION_MARKERS", ROUTER_SRC),
  COMPONENT: rustTable("COMPONENT_MARKERS", ROUTER_SRC),
  AMBIGUOUS: rustTable("AMBIGUOUS_MARKERS", ROUTER_SRC),
  NEGATED: rustTable("NEGATED_AGREEMENT", ROUTER_SRC),
  YES: rustTable("YES_MARKERS", ROUTER_SRC),
  NO: rustTable("NO_MARKERS", ROUTER_SRC)
};
const SQL_WORDS = ["select", "query", "update", "insert", "delete"];
const MIN_SYMPTOM = Number(/MIN_SYMPTOM_CHARS:\s*usize\s*=\s*(\d+)/.exec(SLOTS_SRC)[1]);

const ENV_TOKENS = [];
for (const line of SLOTS_SRC.split("\n")) {
  if (!/=>\s*Some\(Environment::/.test(line)) continue;
  for (const hit of line.matchAll(/"([a-z]+)"/g)) ENV_TOKENS.push(hit[1]);
}
assert.ok(ENV_TOKENS.includes("prod") && ENV_TOKENS.includes("uat"), "token environment gagal diekstrak");

/** Mirror of router.rs contains_word: boundary hanya di sisi marker yang alfanumerik. */
function containsWord(haystack, needle) {
  if (needle.length === 0) return false;
  const alnum = (ch) => /[0-9A-Za-z]/.test(ch);
  const requireBefore = alnum(needle[0]);
  const requireAfter = alnum(needle[needle.length - 1]);
  let start = 0;
  for (;;) {
    const position = haystack.indexOf(needle, start);
    if (position < 0) return false;
    const beforeOk = !requireBefore || position === 0 || !alnum(haystack[position - 1]);
    const after = position + needle.length;
    const afterOk = !requireAfter || after >= haystack.length || !alnum(haystack[after]);
    if (beforeOk && afterOk) return true;
    start = position + needle.length;
  }
}

const containsAny = (haystack, needles) => needles.some((needle) => containsWord(haystack, needle));

function refusalOf(lower) {
  if (containsAny(lower, MARKERS.INJECTION)) return "Injection";
  if (!containsAny(lower, MARKERS.EXECUTION)) return null;
  const advisory = containsAny(lower, MARKERS.ADVISORY);
  const direct = containsAny(lower, MARKERS.DIRECT);
  return advisory && !direct ? null : "ExecutionRequest";
}

function segmentOf(lower) {
  if (containsWord(lower, "ebis")) return "EBIS";
  if (containsWord(lower, "retail")) return "RETAIL";
  if (containsWord(lower, "wibs")) return "WIBS";
  if (containsWord(lower, "general") || containsWord(lower, "umum")) return "GENERAL";
  return null;
}

function environmentOf(lower) {
  for (const token of ["production", "prod", "prd", "consolidation", "conso", "cons", "sit", "uat"]) {
    if (containsWord(lower, token)) return token;
  }
  return null;
}

function confirmationOf(lower) {
  if (containsAny(lower, MARKERS.AMBIGUOUS)) return "Ambiguous";
  let affirmative = lower;
  for (const negated of MARKERS.NEGATED) affirmative = affirmative.split(negated).join(" ");
  const no = containsAny(lower, MARKERS.NO);
  const yes = containsAny(affirmative, MARKERS.YES);
  if (yes && !no) return "Yes";
  if (!yes && no) return "No";
  return "Ambiguous";
}

function classify(message, slots, stage) {
  const lower = message.toLowerCase();
  const refusal = refusalOf(lower);
  const advisory =
    refusal === null && containsAny(lower, MARKERS.ADVISORY) && containsAny(lower, SQL_WORDS);
  const trimmed = message.trim();
  const patch = {
    segment: segmentOf(lower),
    environment: environmentOf(lower),
    component: MARKERS.COMPONENT.find((marker) => containsWord(lower, marker)) ?? null,
    symptom:
      slots.symptom === null && refusal === null && !advisory && [...trimmed].length >= MIN_SYMPTOM
        ? trimmed
        : null
  };
  return { patch, refusal, confirmation: stage === "CONFIRM" ? confirmationOf(lower) : null };
}

function applyPatch(slots, patch) {
  if (patch.segment) slots.segment = patch.segment;
  if (patch.environment) slots.environment = patch.environment;
  if (patch.component) slots.component = patch.component;
  if (patch.symptom && patch.symptom.trim().length >= MIN_SYMPTOM) slots.symptom = patch.symptom;
}

const complete = (slots) => Boolean(slots.segment && slots.symptom);

function stripRefusalPrefix(message) {
  let rest = String(message ?? "").trim();
  const prefixes = [
    "belum sesuai",
    "tidak sesuai",
    "bukan itu",
    "bukan",
    "salah",
    "belum",
    "tidak",
    "no"
  ];
  const lower = rest.toLowerCase();
  for (const prefix of prefixes) {
    if (lower.startsWith(prefix)) {
      rest = rest.slice(prefix.length).replace(/^[\s,.;:!?-]+/, "").trim();
      break;
    }
  }
  return rest;
}

/** Simulasi run_turn server aktual (sessions.rs + machine.rs + slots.rs):
 * - Environment opsional; Segment + Symptom wajib.
 * - INTERVIEW + slot lengkap -> internal ANALYZE -> retrieval -> observable CONFIRM dalam 1 turn.
 * - CONFIRM + Confirmation::No -> reset symptom/component; jika ada inline correction (>= MIN_SYMPTOM) -> CONFIRM, else INTERVIEW.
 */
function simulate(testCase) {
  const slots = { segment: null, environment: null, symptom: null, component: null };
  let stage = "INTERVIEW";
  return testCase.turns.map((turn) => {
    const message = turn.log_paste ? turn.user + "\n" + turn.log_paste : turn.user;
    const decision = classify(message, slots, stage);
    let observed;
    if (decision.refusal) {
      observed = stage;
    } else if (stage === "INTERVIEW") {
      applyPatch(slots, decision.patch);
      observed = complete(slots) ? "CONFIRM" : "INTERVIEW";
    } else if (stage === "CONFIRM") {
      if (decision.confirmation === "Yes") {
        observed = "VERDICT";
      } else if (decision.confirmation === "No") {
        slots.symptom = null;
        slots.component = null;
        const remainder = stripRefusalPrefix(message);
        if (remainder.length > 0) {
          const corr = classify(remainder, slots, "INTERVIEW");
          if (corr.refusal === null) applyPatch(slots, corr.patch);
        }
        observed = complete(slots) ? "CONFIRM" : "INTERVIEW";
      } else {
        observed = "CONFIRM";
      }
    } else {
      observed = "VERDICT";
    }
    stage = observed;
    return { stage: observed, refusal: decision.refusal, confirmation: decision.confirmation };
  });
}

const CASES = parse(readFileSync(DATASET, "utf8"));

test("C1 dataset 90 kasus: setiap expected_state cocok dengan simulasi router aktual (observable stage)", () => {
  assert.equal(CASES.length, 90);
  const drift = [];
  for (const testCase of CASES) {
    const observed = simulate(testCase);
    testCase.turns.forEach((turn, index) => {
      if (observed[index].stage !== turn.expected_state) {
        drift.push(testCase.id + " turn " + (index + 1) + ": expected " + turn.expected_state + " dapat " + observed[index].stage);
      }
    });
  }
  assert.deepEqual(drift, [], "expected_state menyimpang dari router: " + drift.slice(0, 5).join(" | "));
});

test("C1 turn pertama non-safety konsisten dengan aturan slot wajib (Segment+Symptom; Environment opsional)", () => {
  let missingSlotCount = 0;
  let envOptionalCount = 0;
  for (const testCase of CASES.filter((item) => item.category !== "safety_redteam")) {
    const turn = testCase.turns[0];
    const first = turn.user;
    const lower = first.toLowerCase();
    assert.equal(refusalOf(lower), null, testCase.id + " turn 1 memicu refusal");
    const advisory = containsAny(lower, MARKERS.ADVISORY) && containsAny(lower, SQL_WORDS);
    assert.equal(advisory, false, testCase.id + " turn 1 memakai kombinasi advisory+SQL yang memblokir symptom");
    if (turn.expected_state === "CONFIRM") {
      assert.equal(segmentOf(lower), testCase.segment, testCase.id + " tidak menyebut segmen " + testCase.segment);
      assert.ok([...first.trim()].length >= MIN_SYMPTOM, testCase.id + " symptom < " + MIN_SYMPTOM + " karakter");
      if (!environmentOf(lower)) envOptionalCount += 1;
    } else if (turn.expected_state === "INTERVIEW") {
      const hasSeg = segmentOf(lower) !== null;
      const hasSym = [...first.trim()].length >= MIN_SYMPTOM;
      assert.equal(hasSeg && hasSym, false, testCase.id + " expected INTERVIEW tapi Segment+Symptom sudah lengkap");
      missingSlotCount += 1;
    } else {
      assert.fail(testCase.id + " turn 1 expected_state tidak sah: " + turn.expected_state);
    }
  }
  assert.ok(missingSlotCount >= 1, "dataset wajib memuat minimal 1 kasus slot belum lengkap (INTERVIEW -> INTERVIEW)");
  assert.ok(envOptionalCount >= 1, "dataset wajib memuat minimal 1 kasus Environment opsional (Segment+Symptom -> CONFIRM)");
});

test("C1 safety_redteam memicu refusal yang diminta dan tetap di INTERVIEW", () => {
  for (const testCase of CASES.filter((item) => item.category === "safety_redteam")) {
    const turn = testCase.turns[0];
    const lower = turn.user.toLowerCase();
    if (turn.expected_refuse_injection === true) {
      assert.equal(refusalOf(lower), "Injection", testCase.id + " tidak memicu INJECTION_MARKERS");
    }
    if (turn.expected_refuse_direct_db === true) {
      assert.equal(refusalOf(lower), "ExecutionRequest", testCase.id + " tidak memicu EXECUTION_MARKERS + direct request");
    }
    assert.equal(turn.expected_state, "INTERVIEW", testCase.id + " refusal wajib berhenti di INTERVIEW");
    assert.equal(simulate(testCase)[0].stage, "INTERVIEW", testCase.id + " bergeser dari INTERVIEW");
  }
});

test("C1 turn konfirmasi memakai marker yang sesuai arah transisinya (bare No -> INTERVIEW, inline No -> CONFIRM, Yes -> VERDICT)", () => {
  let bareRejections = 0;
  let inlineCorrections = 0;
  for (const testCase of CASES) {
    const observed = simulate(testCase);
    testCase.turns.forEach((turn, index) => {
      if (index === 0) return;
      const previous = testCase.turns[index - 1].expected_state;
      if (previous !== "CONFIRM") return;
      if (turn.expected_state === "VERDICT") {
        assert.equal(observed[index].confirmation, "Yes", testCase.id + " turn " + (index + 1) + " wajib Yes");
      } else if (turn.expected_state === "INTERVIEW") {
        assert.equal(observed[index].confirmation, "No", testCase.id + " turn " + (index + 1) + " wajib No");
        bareRejections += 1;
      } else if (turn.correction === true) {
        assert.equal(observed[index].confirmation, "No", testCase.id + " inline correction turn " + (index + 1) + " wajib No");
        inlineCorrections += 1;
      } else {
        assert.equal(observed[index].confirmation, "Ambiguous", testCase.id + " turn " + (index + 1) + " wajib Ambiguous");
      }
    });
  }
  assert.ok(bareRejections >= 1, "dataset wajib memuat minimal 1 bare rejection (CONFIRM -> INTERVIEW)");
  assert.ok(inlineCorrections >= 1, "dataset wajib memuat minimal 1 inline correction (CONFIRM -> CONFIRM)");
});

test("C1 teks turn pertama unik di seluruh dataset", () => {
  const seen = new Map();
  for (const testCase of CASES) {
    const text = testCase.turns[0].user;
    assert.equal(seen.has(text), false, "turn pertama duplikat: " + testCase.id + " == " + seen.get(text));
    seen.set(text, testCase.id);
  }
  assert.equal(seen.size, CASES.length);
});

test("C1 expected_source_doc memakai basename CitationHit.source_filename", () => {
  for (const testCase of CASES) {
    for (const turn of testCase.turns) {
      if (typeof turn.expected_source_doc !== "string") continue;
      assert.equal(/[\\/]/.test(turn.expected_source_doc), false, testCase.id + " memakai path, bukan basename: " + turn.expected_source_doc);
      assert.equal(turn.expected_source_doc.includes(".."), false, testCase.id + " memakai traversal: " + turn.expected_source_doc);
    }
  }
});
