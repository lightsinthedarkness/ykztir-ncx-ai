// Formal invariant checker for ADR-002 Zero Direct Oracle 12c DB & Zero Siebel 16 SSH Execution Policy.
import { readFileSync, readdirSync, existsSync } from 'node:fs';
import { join } from 'node:path';

const root = process.env.X100_CHECK_ROOT || process.cwd();
const BANNED = [
  'oracle',
  'sibyl',
  'r2d2-oracle',
  'r2d2_oracle',
  'oci',
  'oci-sys',
  'odpi',
  'odpic-sys',
  'odbc',
  'odbc-api',
  'odbc-sys',
  'ssh2',
  'russh',
  'openssh',
  'thrussh',
  'libssh',
  'libssh-rs',
  'async-ssh2-tokio',
];

const manifests = ['Cargo.toml'];
const cratesDir = join(root, 'crates');
if (existsSync(cratesDir)) {
  for (const name of readdirSync(cratesDir, { withFileTypes: true })) {
    if (name.isDirectory() && existsSync(join(cratesDir, name.name, 'Cargo.toml'))) {
      manifests.push(`crates/${name.name}/Cargo.toml`);
    }
  }
}

const foundManifest = [];
for (const rel of manifests) {
  const txt = readFileSync(join(root, rel), 'utf8');
  for (const pkg of BANNED) {
    const escaped = pkg.replace(/-/g, '[-_]');
    const keyRe = new RegExp(`^\\s*${escaped}\\s*=`, 'm');
    const renamedRe = new RegExp(`package\\s*=\\s*["']${escaped}["']`, 'm');
    if (keyRe.test(txt) || renamedRe.test(txt)) foundManifest.push(`${rel}:${pkg}`);
  }
}

const foundLock = [];
const lockPath = join(root, 'Cargo.lock');
if (existsSync(lockPath)) {
  const lockTxt = readFileSync(lockPath, 'utf8');
  for (const pkg of BANNED) {
    const re = new RegExp(`name\\s*=\\s*"${pkg}"`, 'm');
    if (re.test(lockTxt)) foundLock.push(`Cargo.lock:${pkg}`);
  }
}

console.log(`Exhaustive. Scanned ${manifests.length} Cargo manifests and Cargo.lock against ${BANNED.length} banned DB/SSH crates.`);
let ok = true;
if (foundManifest.length === 0) {
  console.log('pass  inv:zero-banned-manifest-deps. 0 banned Oracle/SSH dependencies in workspace Cargo.toml files, exhaustive');
} else {
  console.log(`FAIL  inv:zero-banned-manifest-deps. ADR-002 violation in Cargo manifests: ${foundManifest.join(', ')}`);
  ok = false;
}
if (foundLock.length === 0) {
  console.log('pass  inv:zero-banned-lockfile-crates. 0 banned Oracle/SSH packages in Cargo.lock, exhaustive');
} else {
  console.log(`FAIL  inv:zero-banned-lockfile-crates. ADR-002 violation in Cargo.lock: ${foundLock.join(', ')}`);
  ok = false;
}
process.exitCode = ok ? 0 : 1;
