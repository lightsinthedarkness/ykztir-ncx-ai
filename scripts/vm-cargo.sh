#!/usr/bin/env bash
set -euo pipefail

PULL_LOCK=0
if [[ "${1:-}" == "--pull-lock" ]]; then
  PULL_LOCK=1
  shift
fi
if [[ $# -lt 1 ]]; then
  echo "Usage: $0 [--pull-lock] \"<cargo command>\"" >&2
  exit 2
fi

CARGO_CMD="$1"
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
TMP_TAR="$(mktemp /tmp/ykztir_sync.XXXXXX.tar.gz)"
trap 'rm -f "$TMP_TAR"' EXIT

(cd "$ROOT" && tar -czf "$TMP_TAR" Cargo.toml Cargo.lock crates init.sh CONSTRAINTS.md knowledge)

REMOTE_SCRIPT="$(cat <<EOF
set -eo pipefail
cd ~/ykztir-ncx-ai
rm -rf crates Cargo.toml
tar -xzf -
sed -i 's/\r$//' init.sh 2>/dev/null || true
[ -f "\$HOME/.cargo/env" ] && source "\$HOME/.cargo/env"
export PATH="\$HOME/.local/bin:\$PATH"
$CARGO_CMD
EOF
)"

B64="$(printf '%s' "$REMOTE_SCRIPT" | base64 | tr -d '\r\n')"
ssh -o BatchMode=yes -o ConnectTimeout=20 lightvela-vm \
  "echo $B64 | base64 -d > /tmp/_cargo.sh && bash /tmp/_cargo.sh" < "$TMP_TAR"

if [[ "$PULL_LOCK" -eq 1 ]]; then
  ssh -o BatchMode=yes lightvela-vm "base64 -w0 ~/ykztir-ncx-ai/Cargo.lock" \
    | base64 -d > "$ROOT/Cargo.lock"
  echo "[OK] Pulled UTF-8 Cargo.lock"
fi
