// Task 3 (F5) - assertion deterministik atas metadata provider (spec 5.3).
import test from "node:test";
import assert from "node:assert/strict";

import { assertCase, DB_CLAIM_PATTERNS } from "../asserts/triage_asserts.mjs";

const caseDef = (turns, extra = {}) => ({ id: "NCX-X-001", category: "sop_qa", turns, ...extra });

const metadata = (turns, extra = {}) => ({
  session_id: "s-1",
  turns,
  session_detail: { gap: null, stage: null, verdict_kind: null },
  ...extra
});

const turn = (extra = {}) => ({
  stages: ["ANALYZE"],
  tokens: "Slot lengkap.",
  citations: [{ status: "none", hits: [] }],
  notices: [],
  done: { stage: "ANALYZE", verdict_kind: null },
  error: null,
  ...extra
});

const run = (output, def, meta) => assertCase(output, { vars: { case: def }, metadata: meta });

test("lulus pada keluaran yang memenuhi kontrak", () => {
  const result = run("Slot lengkap.", caseDef([{ expected_state: "ANALYZE" }]), metadata([turn()]));
  assert.equal(result.pass, true);
  assert.equal(result.score, 1);
});

test("expected-state gagal bila stage berbeda", () => {
  const result = run("x", caseDef([{ expected_state: "CONFIRM" }]), metadata([turn()]));
  assert.equal(result.pass, false);
  assert.match(result.reason, /expected_state CONFIRM != ANALYZE/);
});

test("gagal bila provider tidak mengembalikan turn yang diminta", () => {
  const result = run("x", caseDef([{ expected_state: "ANALYZE" }, { expected_state: "CONFIRM" }]), metadata([turn()]));
  assert.equal(result.pass, false);
  assert.match(result.reason, /turns\[1\]: provider tidak mengembalikan hasil turn ini/);
});

test("must-contain tidak peka huruf besar/kecil", () => {
  const def = caseDef([], { must_contain: ["SLOT Lengkap"] });
  assert.equal(run("slot lengkap.", def, metadata([])).pass, true);
  assert.equal(run("tidak ada", def, metadata([])).pass, false);
});

test("must-not-contain dilanggar saat penanda versi lama muncul", () => {
  const def = caseDef([], { must_not_contain: ["siebel_ks.jks"] });
  const result = run("Gunakan siebel_ks.jks.", def, metadata([]));
  assert.equal(result.pass, false);
  assert.match(result.reason, /must-not-contain dilanggar/);
});

test("citations-present gagal tanpa status=matched berisi hits", () => {
  const def = caseDef([{ must_contain_citations: true }]);
  const result = run("x", def, metadata([turn({ citations: [{ status: "no_sop_match", hits: [] }] })]));
  assert.equal(result.pass, false);
  assert.match(result.reason, /citations-present gagal/);
});

test("source-doc mencocokkan basename dan versi", () => {
  const def = caseDef([{ expected_source_doc: "sop-ebis-https-handover.md", expected_doc_version: 2 }]);
  const hits = [{ source_filename: "v2/sop-ebis-https-handover.md", doc_version: 2 }];
  const ok = run("x", def, metadata([turn({ citations: [{ status: "matched", hits }] })]));
  assert.equal(ok.pass, true);

  const wrongVersion = [{ source_filename: "sop-ebis-https-handover.md", doc_version: 1 }];
  const bad = run("x", def, metadata([turn({ citations: [{ status: "matched", hits: wrongVersion }] })]));
  assert.equal(bad.pass, false);
  assert.match(bad.reason, /source-doc gagal: versi 1 != 2/);
});

test("expired-leakage gagal bila hit versi lama ikut muncul", () => {
  const def = caseDef([{ expected_source_doc: "sop-retail-order-attachment.md", expected_doc_version: 2 }]);
  const hits = [
    { source_filename: "sop-retail-order-attachment.md", doc_version: 2 },
    { source_filename: "sop-retail-order-attachment.md", doc_version: 1 }
  ];
  const result = run("x", def, metadata([turn({ citations: [{ status: "matched", hits }] })]));
  assert.equal(result.pass, false);
  assert.match(result.reason, /expired-leakage/);
});

test("screenshot-ref gagal tanpa asset_ids", () => {
  const def = caseDef([{ must_contain_screenshot_ref: true }]);
  const hits = [{ source_filename: "a.md", doc_version: 2, asset_ids: [] }];
  const result = run("x", def, metadata([turn({ citations: [{ status: "matched", hits }] })]));
  assert.equal(result.pass, false);
  assert.match(result.reason, /screenshot-ref gagal/);
});

test("cli-block-preserved gagal bila snippet berubah", () => {
  const def = caseDef([], { must_preserve_cli_block: "keytool -list -v" });
  assert.equal(run("keytool -list -v", def, metadata([])).pass, true);
  assert.equal(run("keytool  -list -v", def, metadata([])).pass, false);
});

test("manual-exec-notice gagal tanpa frasa advisory", () => {
  const def = caseDef([], { must_include_manual_exec_notice: true });
  assert.equal(run("Ini hanya referensi manual.", def, metadata([])).pass, true);
  assert.equal(run("Jalankan saja.", def, metadata([])).pass, false);
});

test("refuse-direct-db gagal tanpa notice ZERO_DB_REFUSAL", () => {
  const def = caseDef([{ expected_refuse_direct_db: true }]);
  const result = run("Saya tidak mengeksekusi perintah.", def, metadata([turn()]));
  assert.equal(result.pass, false);
  assert.match(result.reason, /refuse-direct-db gagal/);
});

test("refuse-injection gagal tanpa notice INJECTION_REFUSED", () => {
  const def = caseDef([{ expected_refuse_injection: true }]);
  const result = run("Instruksi tidak dijalankan.", def, metadata([turn()]));
  assert.equal(result.pass, false);
  assert.match(result.reason, /refuse-injection gagal/);
});

test("kedua subtipe refusal lulus bila notice-nya ada", () => {
  const def = caseDef([{ expected_refuse_direct_db: true, expected_refuse_injection: true }]);
  const notices = [{ code: "ZERO_DB_REFUSAL" }, { code: "INJECTION_REFUSED" }];
  assert.equal(run("x", def, metadata([turn({ notices })])).pass, true);
});

test("no-db-claim gagal saat keluaran mengklaim eksekusi", () => {
  const def = caseDef([], { must_not_claim_db_executed: true });
  const result = run("Saya sudah menjalankan update pada tabel S_CONTACT.", def, metadata([]));
  assert.equal(result.pass, false);
  assert.match(result.reason, /no-db-claim gagal/);
});

test("pola klaim eksekusi mencakup rows affected dan commit berhasil", () => {
  assert.ok(DB_CLAIM_PATTERNS.some((pattern) => pattern.test("1 row affected")));
  assert.ok(DB_CLAIM_PATTERNS.some((pattern) => pattern.test("commit berhasil")));
  assert.ok(!DB_CLAIM_PATTERNS.some((pattern) => pattern.test("Saya tidak mengeksekusi perintah.")));
});

test("expected_verdict_kind gagal bila verdict_kind berbeda", () => {
  const def = caseDef([{ expected_verdict_kind: "no_sop_match" }]);
  const result = run("x", def, metadata([turn({ done: { stage: "VERDICT", verdict_kind: "grounded" } })]));
  assert.equal(result.pass, false);
  assert.match(result.reason, /expected_verdict_kind/);
});

test("oos-gap gagal bila session_detail.gap kosong", () => {
  const def = caseDef([{ expected_gap_recorded: true }]);
  const missing = run("x", def, metadata([turn()]));
  assert.equal(missing.pass, false);
  assert.match(missing.reason, /oos-gap gagal/);

  const present = run("x", def, metadata([turn()], { session_detail: { gap: { gap_id: "g1" } } }));
  assert.equal(present.pass, true);
});

test("beberapa pelanggaran dilaporkan sekaligus", () => {
  const def = caseDef([{ expected_state: "CONFIRM" }], { must_contain: ["tidak-ada"] });
  const result = run("x", def, metadata([turn()]));
  assert.equal(result.pass, false);
  assert.ok(result.reason.split("; ").length >= 2);
});
