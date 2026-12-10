#!/usr/bin/env bash
# Portable Migration Bundle Exporter for ykztir-ncx-ai
#
# Exports PostgreSQL (custom + PG16-compatible plain SQL), Qdrant (HTTP snapshot
# or stopped data-dir), SOP assets, segment skills, soul.md (+ SHA-256), optional
# Hermes git repo, bundle_meta.json (env key names only, zero values), and
# deterministic SHA256SUMS.
#
# Security guarantees:
# - Strict umask 077 (private backup artifacts).
# - Zero hardcoded IPs, passwords, tokens, or OS usernames.
# - QDRANT_API_KEY is passed strictly via curl --config - stdin (never CLI args).
# - Aborts if any *.env file is found inside --output-dir.

set -euo pipefail
umask 077

usage() {
  cat <<'EOF'
Usage: backup-migration-bundle.sh [OPTIONS]

Options:
  --output-dir <dir>       Destination directory for the migration bundle
                           (default: /var/backups/ykztir-ncx-ai/migration-<UTC_STAMP>)
  --pg-mode native|docker  PostgreSQL access mode (default: native)
  --qdrant-mode http|data-dir
                           Qdrant backup mode (default: http)
  --allow-live-data-dir    Allow archiving QDRANT_DATA_DIR even if Qdrant appears running
  --include-hermes-repo    Also archive HERMES_REPO_DIR into hermes_repo.tar.gz
  -h, --help               Show this help message

Environment variables (zero drift with triage.env):
  POSTGRES_USER            PostgreSQL user (default: triage)
  POSTGRES_DB              PostgreSQL database (default: ykztir_triage)
  POSTGRES_CONTAINER       Docker container name for --pg-mode docker (default: ykztir-postgres)
  QDRANT_HTTP_URL          Qdrant HTTP base URL (default: http://127.0.0.1:6333)
  QDRANT_COLLECTION        Qdrant collection name (default: sop_chunks_v1)
  QDRANT_API_KEY           Optional Qdrant API key (passed via curl stdin only)
  QDRANT_DATA_DIR          Qdrant storage dir for --qdrant-mode data-dir (default: /var/lib/qdrant/storage)
  TRIAGE_ASSETS_ROOT       SOP assets root (default: /var/lib/ykztir-ncx-ai/assets)
  TRIAGE_SKILLS_DIR        Segment skills dir (default: /opt/ykztir-ncx-ai/skills)
  TRIAGE_SOUL_PATH         Immutable soul.md path (default: /opt/ykztir-ncx-ai/soul.md)
  TRIAGE_ENV_FILE          Optional env file to list key names only (default: /etc/ykztir-ncx-ai/triage.env)
  HERMES_REPO_ROOT         Optional Hermes repo dir for --include-hermes-repo
                           (default: /var/lib/ykztir-ncx-ai/repo; alias: HERMES_REPO_DIR)
EOF
}

STAMP="$(date -u +%Y%m%dT%H%M%SZ)"
OUTPUT_DIR="/var/backups/ykztir-ncx-ai/migration-${STAMP}"
PG_MODE="native"
QDRANT_MODE="http"
ALLOW_LIVE_DATA_DIR=0
INCLUDE_HERMES_REPO=0

while [ $# -gt 0 ]; do
  case "$1" in
    --output-dir)
      [ $# -ge 2 ] || { echo "[ERROR] --output-dir requires a value" >&2; exit 2; }
      OUTPUT_DIR="$2"
      shift 2
      ;;
    --pg-mode)
      [ $# -ge 2 ] || { echo "[ERROR] --pg-mode requires native|docker" >&2; exit 2; }
      PG_MODE="$2"
      shift 2
      ;;
    --qdrant-mode)
      [ $# -ge 2 ] || { echo "[ERROR] --qdrant-mode requires http|data-dir" >&2; exit 2; }
      QDRANT_MODE="$2"
      shift 2
      ;;
    --allow-live-data-dir)
      ALLOW_LIVE_DATA_DIR=1
      shift
      ;;
    --include-hermes-repo)
      INCLUDE_HERMES_REPO=1
      shift
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    *)
      echo "[ERROR] Unknown argument: $1" >&2
      usage >&2
      exit 2
      ;;
  esac
done

case "${PG_MODE}" in
  native|docker) ;;
  *) echo "[ERROR] --pg-mode must be 'native' or 'docker'" >&2; exit 2 ;;
esac

case "${QDRANT_MODE}" in
  http|data-dir) ;;
  *) echo "[ERROR] --qdrant-mode must be 'http' or 'data-dir'" >&2; exit 2 ;;
esac

POSTGRES_USER="${POSTGRES_USER:-triage}"
POSTGRES_DB="${POSTGRES_DB:-ykztir_triage}"
POSTGRES_CONTAINER="${POSTGRES_CONTAINER:-ykztir-postgres}"
QDRANT_HTTP_URL="${QDRANT_HTTP_URL:-http://127.0.0.1:6333}"
QDRANT_HTTP_URL="${QDRANT_HTTP_URL%/}"
QDRANT_COLLECTION="${QDRANT_COLLECTION:-sop_chunks_v1}"
QDRANT_DATA_DIR="${QDRANT_DATA_DIR:-/var/lib/qdrant/storage}"
TRIAGE_ASSETS_ROOT="${TRIAGE_ASSETS_ROOT:-/var/lib/ykztir-ncx-ai/assets}"
TRIAGE_SKILLS_DIR="${TRIAGE_SKILLS_DIR:-/opt/ykztir-ncx-ai/skills}"
TRIAGE_SOUL_PATH="${TRIAGE_SOUL_PATH:-/opt/ykztir-ncx-ai/soul.md}"
TRIAGE_ENV_FILE="${TRIAGE_ENV_FILE:-/etc/ykztir-ncx-ai/triage.env}"
HERMES_REPO_ROOT="${HERMES_REPO_ROOT:-${HERMES_REPO_DIR:-/var/lib/ykztir-ncx-ai/repo}}"

if [ -z "${OUTPUT_DIR}" ] || [ "${OUTPUT_DIR}" = "/" ]; then
  echo "[ERROR] Refusing unsafe --output-dir: '${OUTPUT_DIR}'" >&2
  exit 2
fi

mkdir -p "${OUTPUT_DIR}"
chmod 0700 "${OUTPUT_DIR}"

CURL_COMMON=(curl --fail --silent --show-error --max-time 300 --noproxy '*')
REMOTE_SNAP_TO_DELETE=""

emit_qdrant_curl_header() {
  if [ -z "${QDRANT_API_KEY:-}" ]; then
    return 0
  fi
  if command -v python3 >/dev/null 2>&1; then
    QDRANT_API_KEY="${QDRANT_API_KEY}" python3 -c 'import json, os; print("header = " + json.dumps("api-key: " + os.environ["QDRANT_API_KEY"]))'
  elif command -v jq >/dev/null 2>&1; then
    QDRANT_API_KEY="${QDRANT_API_KEY}" jq -Rn '"header = " + ("api-key: " + env.QDRANT_API_KEY | tojson)'
  else
    local esc="${QDRANT_API_KEY//\\/\\\\}"
    esc="${esc//\"/\\\"}"
    printf 'header = "api-key: %s"\n' "${esc}"
  fi
}

qdrant_curl() {
  if [ -n "${QDRANT_API_KEY:-}" ]; then
    emit_qdrant_curl_header | "${CURL_COMMON[@]}" --config - "$@"
  else
    "${CURL_COMMON[@]}" "$@"
  fi
}

cleanup_remote_snapshot() {
  if [ -n "${REMOTE_SNAP_TO_DELETE}" ]; then
    qdrant_curl -X DELETE \
      "${QDRANT_HTTP_URL}/collections/${QDRANT_COLLECTION}/snapshots/${REMOTE_SNAP_TO_DELETE}" \
      >/dev/null 2>&1 || echo "[WARN] Failed to delete remote Qdrant snapshot ${REMOTE_SNAP_TO_DELETE}" >&2
    REMOTE_SNAP_TO_DELETE=""
  fi
}
trap cleanup_remote_snapshot EXIT

run_psql_scalar() {
  local sql="$1"
  if [ "${PG_MODE}" = "docker" ]; then
    docker exec "${POSTGRES_CONTAINER}" psql -U "${POSTGRES_USER}" -d "${POSTGRES_DB}" -Atc "${sql}"
  else
    psql -U "${POSTGRES_USER}" -d "${POSTGRES_DB}" -Atc "${sql}"
  fi
}

run_pg_dump() {
  if [ "${PG_MODE}" = "docker" ]; then
    docker exec "${POSTGRES_CONTAINER}" pg_dump -U "${POSTGRES_USER}" -d "${POSTGRES_DB}" "$@"
  else
    pg_dump -U "${POSTGRES_USER}" -d "${POSTGRES_DB}" "$@"
  fi
}

if [ "${QDRANT_MODE}" = "http" ]; then
  case "${QDRANT_HTTP_URL}" in
    http://* | https://*) ;;
    *) echo "[ERROR] QDRANT_HTTP_URL must start with http:// or https://" >&2; exit 2 ;;
  esac
  echo "[0/6] Preflight Qdrant HTTP auth probe (${QDRANT_HTTP_URL}/collections)..."
  if ! qdrant_curl "${QDRANT_HTTP_URL}/collections" >/dev/null; then
    echo "[ERROR] Qdrant auth/connectivity preflight failed on ${QDRANT_HTTP_URL}/collections (check QDRANT_API_KEY and QDRANT_HTTP_URL)." >&2
    exit 1
  fi
  echo "  OK: Qdrant /collections reachable and authenticated"
fi

echo "[1/6] Querying PostgreSQL version (${PG_MODE}) and dumping database..."
PG_SERVER_VERSION="$(run_psql_scalar "SHOW server_version;" | tr -d '\r\n')"
PG_SERVER_VERSION_NUM="$(run_psql_scalar "SHOW server_version_num;" | tr -d '\r\n')"
echo "  PostgreSQL server_version=${PG_SERVER_VERSION} (num=${PG_SERVER_VERSION_NUM})"

run_pg_dump --format=custom --no-owner --no-privileges > "${OUTPUT_DIR}/postgres.dump"

# Plain SQL dump stripped of PG 18-only `SET transaction_timeout = ...;` (case-insensitive)
# and PG 18 CVE-2025-8714 `\restrict` / `\unrestrict` meta-commands so PG 18 -> PG 16 Docker
# restores cleanly without syntax/GUC errors.
run_pg_dump --format=plain --no-owner --no-privileges \
  | awk 'BEGIN{IGNORECASE=1} !/^[[:space:]]*SET[[:space:]]+transaction_timeout[[:space:]]*=/ && !/^\\(un)?restrict([[:space:]]|$)/' \
  | gzip -c > "${OUTPUT_DIR}/postgres.plain.sql.gz"
echo "  OK: postgres.dump and postgres.plain.sql.gz written"

echo "[2/6] Backing up Qdrant (mode=${QDRANT_MODE})..."
QDRANT_SNAPSHOT_NAME=""
if [ "${QDRANT_MODE}" = "http" ]; then
  qdrant_curl -X POST "${QDRANT_HTTP_URL}/collections/${QDRANT_COLLECTION}/snapshots" \
    > "${OUTPUT_DIR}/qdrant_snapshot_meta.json"

  if command -v python3 >/dev/null 2>&1; then
    QDRANT_SNAPSHOT_NAME="$(python3 -c 'import json, sys; d = json.load(open(sys.argv[1], "r", encoding="utf-8")); print((d.get("result") or {}).get("name") or "")' "${OUTPUT_DIR}/qdrant_snapshot_meta.json")"
  elif command -v jq >/dev/null 2>&1; then
    QDRANT_SNAPSHOT_NAME="$(jq -r '.result.name // empty' "${OUTPUT_DIR}/qdrant_snapshot_meta.json")"
  else
    echo "[ERROR] python3 or jq is required to parse qdrant_snapshot_meta.json" >&2
    exit 2
  fi

  if [ -z "${QDRANT_SNAPSHOT_NAME}" ] || [[ "${QDRANT_SNAPSHOT_NAME}" == */* ]] || [[ "${QDRANT_SNAPSHOT_NAME}" == *..* ]]; then
    echo "[ERROR] Invalid Qdrant snapshot name returned: '${QDRANT_SNAPSHOT_NAME}'" >&2
    exit 1
  fi

  REMOTE_SNAP_TO_DELETE="${QDRANT_SNAPSHOT_NAME}"
  qdrant_curl "${QDRANT_HTTP_URL}/collections/${QDRANT_COLLECTION}/snapshots/${QDRANT_SNAPSHOT_NAME}" \
    -o "${OUTPUT_DIR}/${QDRANT_SNAPSHOT_NAME}"

  cleanup_remote_snapshot
  echo "  OK: Qdrant snapshot ${QDRANT_SNAPSHOT_NAME} downloaded and cleaned from remote host"
else
  QDRANT_RUNNING=0
  if command -v pgrep >/dev/null 2>&1 && pgrep -x qdrant >/dev/null 2>&1; then
    QDRANT_RUNNING=1
  elif command -v docker >/dev/null 2>&1 && docker ps --format '{{.Names}}' 2>/dev/null | grep -qx 'ykztir-qdrant'; then
    QDRANT_RUNNING=1
  elif curl --silent --max-time 2 --noproxy '*' "${QDRANT_HTTP_URL}/readyz" >/dev/null 2>&1; then
    QDRANT_RUNNING=1
  fi

  if [ "${QDRANT_RUNNING}" -eq 1 ] && [ "${ALLOW_LIVE_DATA_DIR}" -ne 1 ]; then
    echo "[ERROR] Qdrant appears to be running. Stop Qdrant before data-dir backup or pass --allow-live-data-dir." >&2
    exit 1
  fi
  if [ ! -d "${QDRANT_DATA_DIR}" ]; then
    echo "[ERROR] QDRANT_DATA_DIR not found: ${QDRANT_DATA_DIR}" >&2
    exit 1
  fi
  tar -czf "${OUTPUT_DIR}/qdrant_data.tar.gz" -C "${QDRANT_DATA_DIR}" .
  echo "  OK: qdrant_data.tar.gz written"
fi

echo "[3/6] Archiving assets, skills, and immutable soul.md..."
if [ ! -d "${TRIAGE_ASSETS_ROOT}" ]; then
  echo "[ERROR] TRIAGE_ASSETS_ROOT not found: ${TRIAGE_ASSETS_ROOT}" >&2
  exit 1
fi
tar -czf "${OUTPUT_DIR}/assets.tar.gz" -C "${TRIAGE_ASSETS_ROOT}" .

if [ ! -d "${TRIAGE_SKILLS_DIR}" ]; then
  echo "[ERROR] TRIAGE_SKILLS_DIR not found: ${TRIAGE_SKILLS_DIR}" >&2
  exit 1
fi
tar -czf "${OUTPUT_DIR}/skills.tar.gz" -C "${TRIAGE_SKILLS_DIR}" .

if [ ! -f "${TRIAGE_SOUL_PATH}" ]; then
  echo "[ERROR] TRIAGE_SOUL_PATH not found: ${TRIAGE_SOUL_PATH}" >&2
  exit 1
fi
cp "${TRIAGE_SOUL_PATH}" "${OUTPUT_DIR}/soul.md"
(cd "${OUTPUT_DIR}" && sha256sum soul.md > soul.md.sha256)

if [ "${INCLUDE_HERMES_REPO}" -eq 1 ]; then
  if [ ! -d "${HERMES_REPO_ROOT}" ]; then
    echo "[ERROR] HERMES_REPO_ROOT not found: ${HERMES_REPO_ROOT}" >&2
    exit 1
  fi
  tar -czf "${OUTPUT_DIR}/hermes_repo.tar.gz" -C "${HERMES_REPO_ROOT}" .
  echo "  OK: hermes_repo.tar.gz written"
fi
echo "  OK: assets.tar.gz, skills.tar.gz, soul.md, soul.md.sha256 written"

echo "[4/6] Writing bundle_meta.json (redacted env key names only)..."
CREATED_AT_UTC="$(date -u +%Y-%m-%dT%H:%M:%SZ)"
if command -v python3 >/dev/null 2>&1; then
  CREATED_AT_UTC="${CREATED_AT_UTC}" \
  PG_SERVER_VERSION="${PG_SERVER_VERSION}" \
  PG_SERVER_VERSION_NUM="${PG_SERVER_VERSION_NUM}" \
  PG_MODE="${PG_MODE}" \
  QDRANT_MODE="${QDRANT_MODE}" \
  QDRANT_COLLECTION="${QDRANT_COLLECTION}" \
  QDRANT_SNAPSHOT_NAME="${QDRANT_SNAPSHOT_NAME}" \
  INCLUDE_HERMES_REPO="${INCLUDE_HERMES_REPO}" \
  TRIAGE_ENV_FILE="${TRIAGE_ENV_FILE}" \
  python3 - "${OUTPUT_DIR}/bundle_meta.json" <<'PY'
import json
import os
import re
import sys

env_path = os.environ.get("TRIAGE_ENV_FILE", "")
keys = []
if env_path and os.path.isfile(env_path) and os.access(env_path, os.R_OK):
    with open(env_path, "r", encoding="utf-8", errors="replace") as fh:
        for line in fh:
            stripped = line.strip()
            if not stripped or stripped.startswith("#"):
                continue
            m = re.match(r"^([A-Za-z_][A-Za-z0-9_]*)=", stripped)
            if m:
                keys.append(m.group(1))

meta = {
    "created_at_utc": os.environ["CREATED_AT_UTC"],
    "pg_server_version": os.environ["PG_SERVER_VERSION"],
    "pg_server_version_num": int(os.environ["PG_SERVER_VERSION_NUM"]),
    "pg_mode": os.environ["PG_MODE"],
    "qdrant_mode": os.environ["QDRANT_MODE"],
    "qdrant_collection": os.environ["QDRANT_COLLECTION"],
    "qdrant_snapshot_name": os.environ.get("QDRANT_SNAPSHOT_NAME") or None,
    "include_hermes_repo": os.environ.get("INCLUDE_HERMES_REPO") == "1",
    "redacted_env_keys": sorted(set(keys)),
}
with open(sys.argv[1], "w", encoding="utf-8") as out:
    json.dump(meta, out, indent=2, sort_keys=True)
    out.write("\n")
PY
else
  # Fallback without python3: extract key names safely via awk
  ENV_KEYS_JSON="[]"
  if [ -r "${TRIAGE_ENV_FILE}" ]; then
    ENV_KEYS_JSON="$(awk -F= '/^[[:space:]]*[A-Za-z_][A-Za-z0-9_]*=/{gsub(/^[[:space:]]*/, "", $1); print $1}' "${TRIAGE_ENV_FILE}" | sort -u | jq -R . | jq -s .)"
  fi
  jq -n \
    --arg created "${CREATED_AT_UTC}" \
    --arg pgv "${PG_SERVER_VERSION}" \
    --argjson pgnum "${PG_SERVER_VERSION_NUM}" \
    --arg pgmode "${PG_MODE}" \
    --arg qmode "${QDRANT_MODE}" \
    --arg qcol "${QDRANT_COLLECTION}" \
    --arg qsnap "${QDRANT_SNAPSHOT_NAME}" \
    --argjson hermes "$([ "${INCLUDE_HERMES_REPO}" -eq 1 ] && echo true || echo false)" \
    --argjson envkeys "${ENV_KEYS_JSON}" \
    '{
      created_at_utc: $created,
      pg_server_version: $pgv,
      pg_server_version_num: $pgnum,
      pg_mode: $pgmode,
      qdrant_mode: $qmode,
      qdrant_collection: $qcol,
      qdrant_snapshot_name: (if $qsnap == "" then null else $qsnap end),
      include_hermes_repo: $hermes,
      redacted_env_keys: $envkeys
    }' > "${OUTPUT_DIR}/bundle_meta.json"
fi
echo "  OK: bundle_meta.json written"

echo "[5/6] Running zero-secret self-check (*.env guard)..."
LEAKED_ENVS="$(find "${OUTPUT_DIR}" -maxdepth 3 \( -name '*.env' -o -name '.env' \) -print)"
if [ -n "${LEAKED_ENVS}" ]; then
  echo "[ERROR] Refusing to finalize bundle: found *.env file(s) inside ${OUTPUT_DIR}:" >&2
  printf '%s\n' "${LEAKED_ENVS}" >&2
  exit 1
fi
echo "  OK: zero *.env files inside bundle"

echo "[6/6] Generating SHA256SUMS..."
(
  cd "${OUTPUT_DIR}"
  rm -f SHA256SUMS
  LC_ALL=C find . -maxdepth 1 -type f ! -name 'SHA256SUMS' -printf '%f\n' \
    | LC_ALL=C sort \
    | xargs -r sha256sum > SHA256SUMS
)
chmod 0600 "${OUTPUT_DIR}"/*

echo "=== Migration Bundle Export COMPLETE: ${OUTPUT_DIR} ==="
