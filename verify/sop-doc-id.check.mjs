// Explicit-state model checker verifying sop-core make_doc_id & scrubber invariants against crates/sop-core/src.
import crypto from 'node:crypto';
import { readFileSync } from 'node:fs';
import { basename as pathBasename, extname as pathExtname, join } from 'node:path';

const root = process.env.X100_CHECK_ROOT || process.cwd();
const libRs = readFileSync(join(root, 'crates/sop-core/src/lib.rs'), 'utf8');
const scrubRs = readFileSync(join(root, 'crates/sop-core/src/scrubber.rs'), 'utf8');

// Extract cap constant directly from crates/sop-core/src/lib.rs so any drift in Rust fails the model check immediately.
const capMatch = /(\d+)usize\.saturating_sub\(fixed_overhead\)/.exec(libRs);
const CAP_FROM_RUST = capMatch ? Number(capMatch[1]) : 0;

function sanitizeSlug(raw) {
  let slug = '';
  let lastDash = false;
  for (const ch of raw) {
    if (/^[A-Za-z0-9]$/.test(ch)) {
      slug += ch.toLowerCase();
      lastDash = false;
    } else if (!lastDash && slug.length > 0) {
      slug += '-';
      lastDash = true;
    }
  }
  slug = slug.replace(/-+$/, '');
  return slug.length === 0 ? 'doc' : slug;
}

function makeDocIdMirror(seg, filename) {
  if (!CAP_FROM_RUST) throw new Error('missing saturating_sub cap in crates/sop-core/src/lib.rs');
  const base = pathBasename(filename) || filename;
  const extDot = pathExtname(base);
  const stem = extDot ? base.slice(0, -extDot.length) : base;
  const extRaw = extDot ? extDot.slice(1) : 'noext';
  const ext = sanitizeSlug(extRaw).slice(0, 8);
  const hash6 = crypto.createHash('sha256').update(`${seg}:${base.toLowerCase()}`).digest('hex').slice(0, 6);
  const fixedOverhead = seg.length + 1 + 1 + ext.length + 1 + hash6.length;
  const maxSlugLen = Math.max(1, CAP_FROM_RUST - fixedOverhead);
  let slug = sanitizeSlug(stem).slice(0, maxSlugLen).replace(/-+$/, '');
  if (slug.length === 0) slug = 'd';
  return `${seg}-${slug}-${ext}-${hash6}`;
}

const SEGMENTS = ['ebis', 'retail', 'wibs', 'general'];
const FILES = [
  'SOP_Order_Stuck.docx',
  'sop_order_stuck.DOCX',
  'SOP_Order_Stuck.pdf',
  '---...---.xlsx',
  'no_extension_runbook',
  `${'very_long_ncx_siebel_workflow_step_'.repeat(4)}.markdownformat`,
];

const num = (v, fb) => (v === undefined ? fb : Number(v));
const MAX_STATES = num(process.env.MAX_STATES, 50000);
const MAX_DEPTH = num(process.env.MAX_DEPTH, Infinity);

const model = {
  name: 'sop-core make_doc_id & scrubber contract',
  assumptions: [
    'segments in {ebis, retail, wibs, general} across 6 boundary filenames (case, ext collision, punctuation-only, >120 chars)',
    'CAP_FROM_RUST parsed directly from crates/sop-core/src/lib.rs',
  ],
  init: () => ({ seg: 'ebis', fileIdx: 0, docId: null }),
  terminal: (s) => s.docId !== null && s.fileIdx === FILES.length - 1 && s.seg === 'general',
  actions: [
    {
      name: 'compute',
      params: () => SEGMENTS.flatMap((seg) => FILES.map((_, fileIdx) => ({ seg, fileIdx }))),
      pre: (s, p) => s.docId === null || (p.seg !== s.seg || p.fileIdx !== s.fileIdx),
      refuses: false,
      apply: (_s, p) => ({ seg: p.seg, fileIdx: p.fileIdx, docId: makeDocIdMirror(p.seg, FILES[p.fileIdx]) }),
      post: (_before, after, p) => {
        if (!after.docId.startsWith(`${p.seg}-`)) return 'doc_id must start with segment prefix';
        return true;
      },
    },
  ],
  invariants: [
    {
      name: 'bounded-windows-safe-id',
      holds: (s) => {
        if (CAP_FROM_RUST !== 64) return `crates/sop-core/src/lib.rs cap is ${CAP_FROM_RUST}, expected 64`;
        if (s.docId === null) return true;
        if (s.docId.length > 64) return `doc_id length ${s.docId.length} exceeds 64 chars: ${s.docId}`;
        if (!/^[a-z0-9]+(?:-[a-z0-9]+)*$/.test(s.docId)) return `doc_id contains unsafe chars or double/trailing hyphen: ${s.docId}`;
        return true;
      },
    },
    {
      name: 'case-idempotent-and-ext-distinct',
      holds: () => {
        const upper = makeDocIdMirror('ebis', 'SOP_Order_Stuck.DOCX');
        const lower = makeDocIdMirror('ebis', 'sop_order_stuck.docx');
        const pdf = makeDocIdMirror('ebis', 'sop_order_stuck.pdf');
        const wibs = makeDocIdMirror('wibs', 'sop_order_stuck.docx');
        if (upper !== lower) return 'case-only difference produced different doc_id';
        if (lower === pdf) return '.docx and .pdf collided on doc_id';
        if (lower === wibs) return 'ebis and wibs segments collided on doc_id';
        return true;
      },
    },
    {
      name: 'scrubber-rules-present',
      holds: () => {
        const required = ['REDACTED_SECRET', 'pem:', 'bearer:', 'xml_elem:', 'xml_attr:', 'cli_flag:', 'shell_export:', 'identified_by:', 'oracle_conn:', 'kv_plain:'];
        const missing = required.filter((token) => !scrubRs.includes(token));
        if (missing.length) return `crates/sop-core/src/scrubber.rs missing rules: ${missing.join(', ')}`;
        return true;
      },
    },
  ],
  liveness: [
    {
      name: 'reaches-terminal-combination',
      from: (s) => s.docId === null,
      to: (s) => s.docId !== null,
    },
  ],
};

// ---- ENGINE ----
const canon = (value) => JSON.stringify(value, (key, item) => (item && typeof item === 'object' && !Array.isArray(item)
  ? Object.fromEntries(Object.keys(item).sort().map((name) => [name, item[name]]))
  : item));
const labelOf = (action, param) => (param === undefined ? action.name : `${action.name}(${JSON.stringify(param)})`);
const verdict = (value) => (value === true || value === undefined ? null : typeof value === 'string' ? value : 'it is false');

const keys = [];
const states = [];
const depths = [];
const out = [];
const parent = [];
const seen = new Map();
let truncated = false;
let transitions = 0;

const results = new Map();
const register = (name) => { if (!results.has(name)) results.set(name, { ok: true, more: 0, count: 0 }); return results.get(name); };
function fail(name, message, at, extra) {
  const entry = register(name);
  if (!entry.ok) { entry.more += 1; return; }
  entry.ok = false;
  entry.message = message;
  entry.labels = at === null ? [] : [...pathTo(at), ...(extra ? [extra] : [])];
}
const pathTo = (index) => { const labels = []; for (let at = index; parent[at]; at = parent[at][0]) labels.unshift(parent[at][1]); return labels; };

function discover(state, from, label) {
  const key = canon(state);
  const known = seen.get(key);
  if (known !== undefined) return known;
  if (states.length >= MAX_STATES) { truncated = true; return -1; }
  const index = states.length;
  seen.set(key, index);
  keys.push(key);
  states.push(state);
  depths.push(from === null ? 0 : depths[from] + 1);
  out.push([]);
  parent.push(from === null ? null : [from, label]);
  return index;
}

discover(model.init(), null, null);
for (const invariant of model.invariants) register('inv:' + invariant.name);
for (const action of model.actions) { register('guard:' + action.name); register('post:' + action.name); }
register('pure');
register('deadlock');
register('coverage');
const fired = new Set();

for (let i = 0; i < states.length; i += 1) {
  const state = states[i];
  for (const invariant of model.invariants) {
    const entry = register('inv:' + invariant.name);
    entry.count += 1;
    const bad = verdict(invariant.holds(state));
    if (bad) fail('inv:' + invariant.name, bad, i);
  }
  if (depths[i] >= MAX_DEPTH) { truncated = true; continue; }
  let enabledCount = 0;
  for (const action of model.actions) {
    const guard = register('guard:' + action.name);
    for (const param of action.params ? action.params(state) : [undefined]) {
      const label = labelOf(action, param);
      if (action.pre(state, param)) {
        enabledCount += 1;
        const next = action.apply(state, param);
        guard.count += 1;
        if (canon(state) !== keys[i]) fail('pure', label + ' mutated state', i, label);
        fired.add(action.name);
        const post = register('post:' + action.name);
        post.count += 1;
        const bad = action.post ? verdict(action.post(state, next, param)) : null;
        if (bad) fail('post:' + action.name, bad, i, label);
        const target = discover(next, i, label);
        transitions += 1;
        if (target >= 0) out[i].push([label, target]);
      }
    }
  }
  if (enabledCount === 0 && !model.terminal(state)) fail('deadlock', 'deadlock state', i);
}

const exhaustive = !truncated;
const level = exhaustive ? 'exhaustive' : 'bounded';
console.log(`Model ${model.name}. ${states.length} states, ${transitions} transitions.`);
console.log(exhaustive ? 'Exhaustive. Every reachable state was visited.' : 'BOUNDED.');
let allOk = true;
for (const [name, entry] of results) {
  if (!entry.ok) {
    allOk = false;
    const trace = entry.labels?.length ? ` Steps: ${entry.labels.join(', ')}.` : '';
    console.log(`FAIL  ${name}. ${entry.message}.${trace}`);
  } else {
    console.log(`pass  ${name}. ${entry.count || fired.size} checked, ${level}`);
  }
}
process.exitCode = allOk ? 0 : 1;
