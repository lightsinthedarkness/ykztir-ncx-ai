// Task 2 (F5) — unit test seed_fixtures.mjs: manifest, verifikasi sha256,
// dan penyemaian idempoten ke direktori kerja.
import test from "node:test";
import assert from "node:assert/strict";
import { appendFileSync, cpSync, existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import { DEFAULT_MANIFEST, loadManifest, main, seedFixtures, verifyFixtures } from "../scripts/seed_fixtures.mjs";

const HERE = dirname(fileURLToPath(import.meta.url));
const FIXTURE_ROOT = join(HERE, "..", "fixtures", "sop");

const tempDir = () => mkdtempSync(join(tmpdir(), "f5-seed-"));
const codeOf = (fn) => {
  try {
    fn();
  } catch (error) {
    return error.code;
  }
  return null;
};

/** Salin fixture ke direktori sementara agar bisa dirusak tanpa menyentuh repo. */
function copyFixtures() {
  const dir = tempDir();
  cpSync(FIXTURE_ROOT, join(dir, "sop"), { recursive: true });
  return { manifest: join(dir, "sop", "manifest.yaml"), root: join(dir, "sop") };
}

test("loadManifest membaca enam dokumen SOP sintetis", () => {
  const manifest = loadManifest(DEFAULT_MANIFEST);
  assert.equal(manifest.entries.length, 6);
  const versions = manifest.entries.map((entry) => entry.version).sort();
  assert.deepEqual(versions, [1, 1, 1, 1, 2, 2]);
});

test("verifyFixtures menerima seluruh berkas yang utuh", () => {
  const summary = verifyFixtures({ manifestPath: DEFAULT_MANIFEST });
  assert.equal(summary.files, 6);
  assert.ok(summary.bytes > 0);
});

test("verifyFixtures menolak berkas yang isinya berubah", () => {
  const { manifest } = copyFixtures();
  const target = join(dirname(manifest), "v1", "sop-ebis-https-handover.md");
  // Ubah isi tanpa mengubah ukuran, supaya yang diuji benar-benar sha256.
  writeFileSync(target, readFileSync(target, "utf8").replace("versi 1", "versi 9"));
  assert.equal(codeOf(() => verifyFixtures({ manifestPath: manifest })), "sha256_mismatch");
});

test("verifyFixtures menolak berkas yang ukurannya berubah", () => {
  const { manifest } = copyFixtures();
  appendFileSync(join(dirname(manifest), "v1", "sop-ebis-https-handover.md"), "\nbaris tambahan\n");
  assert.equal(codeOf(() => verifyFixtures({ manifestPath: manifest })), "size_mismatch");
});

test("verifyFixtures menolak berkas yang hilang", () => {
  const { manifest, root } = copyFixtures();
  rmSync(join(root, "v2", "sop-retail-order-attachment.md"));
  assert.equal(codeOf(() => verifyFixtures({ manifestPath: manifest })), "fixture_missing");
});

test("loadManifest menolak filename yang keluar dari direktori fixture", () => {
  const { manifest, root } = copyFixtures();
  writeFileSync(manifest, readFileSync(manifest, "utf8").replace('"v1/sop-ebis-https-handover.md"', '"../evil.md"'));
  assert.equal(codeOf(() => loadManifest(manifest)), "manifest_traversal");
  assert.ok(existsSync(root));
});

test("seedFixtures menyalin seluruh berkas pada pemanggilan pertama", () => {
  const target = tempDir();
  const summary = seedFixtures({ manifestPath: DEFAULT_MANIFEST, targetRoot: target });
  assert.equal(summary.files, 6);
  assert.equal(summary.copied, 6);
  assert.equal(summary.skipped, 0);
  assert.ok(existsSync(join(target, "v2", "sop-ebis-https-handover.md")));
});

test("seedFixtures idempoten: pemanggilan kedua tidak menyalin apa pun", () => {
  const target = tempDir();
  seedFixtures({ manifestPath: DEFAULT_MANIFEST, targetRoot: target });
  const second = seedFixtures({ manifestPath: DEFAULT_MANIFEST, targetRoot: target });
  assert.equal(second.copied, 0);
  assert.equal(second.skipped, 6);
});

test("seedFixtures memulihkan berkas target yang diubah", () => {
  const target = tempDir();
  seedFixtures({ manifestPath: DEFAULT_MANIFEST, targetRoot: target });
  writeFileSync(join(target, "v1", "sop-wibs-job-restart.md"), "dirusak\n");
  const third = seedFixtures({ manifestPath: DEFAULT_MANIFEST, targetRoot: target });
  assert.equal(third.copied, 1);
  assert.match(readFileSync(join(target, "v1", "sop-wibs-job-restart.md"), "utf8"), /SOP WIBS/);
});

test("main --check mencetak ringkasan OK", () => {
  const out = [];
  const code = main(["--check"], { out: (line) => out.push(line), err: (line) => out.push(line) });
  assert.equal(code, 0);
  assert.match(out[0], /^OK check files=6 bytes=\d+$/);
});

test("main menyemai ke target bersarang dan mencetak ringkasan", () => {
  const out = [];
  const target = join(tempDir(), "nested", "deeper");
  const code = main(["--target", target], { out: (line) => out.push(line), err: (line) => out.push(line) });
  assert.equal(code, 0);
  assert.match(out[0], /^OK seed files=6 copied=6 skipped=0$/);
  assert.ok(existsSync(join(target, "v1", "sop-general-escalation.md")));
});
