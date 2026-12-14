#!/usr/bin/env bash
# Portable Migration Bundle Restorer for ykztir-ncx-ai
#
# Verifies SHA256SUMS before touching any live state, stops active triage daemons,
# restores PostgreSQL (with automatic PG 18 -> PG 16 plain SQL fallback), restores
# assets/skills/soul.md (with TRIAGE_SOUL_SHA256 lock verification), restores Qdrant
# (HTTP snapshot upload or offline data-dir), verifies LLM backend readiness,
# starts ykztir-triage-api, waits for /readyz, and runs onprem-uat-smoke.sh.
#
# Security guarantees:
# - Zero hardcoded IPs, passwords, tokens, or OS usernames.
# - API keys (QDRANT_API_KEY, TRIAGE_MODEL_API_KEY) passed via curl --config - stdin only.
# - Fails closed on SHA256SUMS or TRIAGE_SOUL_SHA256 mismatch.

set -euo pipefail

usage() {
  cat <<'EOF'
Usage: restore-migration-bundle.sh --bundle <dir> [OPTIONS]

Required:
  --bundle <dir>               Directory containing exported migration bundle + SHA256SUMS

Options:
  --mode docker|native         Target PostgreSQL/Qdrant runtime mode (default: docker)
  --llm-backend vllm|mistralrs|llamacpp Target local LLM backend label for readiness check (default: vllm)
  --skip-smoke                 Skip running infra/scripts/onprem-uat-smoke.sh at the end
  -h, --help                   Show this help message

Environment variables (zero drift with triage.env):
  POSTGRES_USER                PostgreSQL owner user (default: triage)
  POSTGRES_DB                  PostgreSQL database (default: ykztir_triage)
  POSTGRES_CONTAINER           Docker container name for --mode docker (default: ykztir-postgres)
  QDRANT_HTTP_URL              Qdrant HTTP base URL (default: http://127.0.0.1:6333)
  QDRANT_COLLECTION            Qdrant collection name (default: sop_chunks_v1)
  QDRANT_API_KEY               Optional Qdrant API key (passed via curl stdin only)
  QDRANT_DATA_DIR              Qdrant storage dir for data-dir restore (default: /var/lib/qdrant/storage)
  TRIAGE_ASSETS_ROOT           SOP assets root (default: /var/lib/ykztir-ncx-ai/assets)
  TRIAGE_SKILLS_DIR            Segment skills dir (default: /opt/ykztir-ncx-ai/skills)
  TRIAGE_SOUL_PATH             Immutable soul.md path (default: /opt/ykztir-ncx-ai/soul.md)
  HERMES_REPO_ROOT             Hermes repo root if hermes_repo.tar.gz is in bundle
                               (default: /var/lib/ykztir-ncx-ai/repo; alias: HERMES_REPO_DIR)
  TRIAGE_ENV_FILE              Runtime env file for TRIAGE_SOUL_SHA256 verification
                               (default: /etc/ykztir-ncx-ai/triage.env)
  TRIAGE_MODEL_BASE_URL        Local LLM OpenAI-compatible base URL (default: http://127.0.0.1:8000)
  TRIAGE_MODEL_API_KEY         Optional bearer key for LLM readiness probe (stdin only)
  BASE_URL                     triage-api base URL for /readyz & smoke (default: http://127.0.0.1:8080)
EOF
}

BUNDLE_DIR=""
MODE="docker"
LLM_BACKEND="vllm"
SKIP_SMOKE=0

while [ $# -gt 0 ]; do
  case "$1" in
    --bundle)
      [ $# -ge 2 ] || { echo "[ERROR] --bundle requires a directory path" >&2; exit 2; }
      BUNDLE_DIR="$2"
      shift 2
      ;;
    --mode)
      [ $# -ge 2 ] || { echo "[ERROR] --mode requires docker|native" >&2; exit 2; }
      MODE="$2"
      shift 2
      ;;
    --llm-backend)
      [ $# -ge 2 ] || { echo "[ERROR] --llm-backend requires vllm|mistralrs|llamacpp" >&2; exit 2; }
      LLM_BACKEND="$2"
      shift 2
      ;;
    --skip-smoke)
      SKIP_SMOKE=1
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

if [ -z "${BUNDLE_DIR}" ] || [ ! -d "${BUNDLE_DIR}" ]; then
  echo "[ERROR] --bundle directory is required and must exist: '${BUNDLE_DIR}'" >&2
  exit 2
fi

case "${MODE}" in
  docker|native) ;;
  *) echo "[ERROR] --mode must be 'docker' or 'native'" >&2; exit 2 ;;
esac

case "${LLM_BACKEND}" in
  vllm|mistralrs|llamacpp) ;;
  *) echo "[ERROR] --llm-backend must be 'vllm', 'mistralrs', or 'llamacpp'" >&2; exit 2 ;;
esac

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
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
HERMES_REPO_ROOT="${HERMES_REPO_ROOT:-${HERMES_REPO_DIR:-/var/lib/ykztir-ncx-ai/repo}}"
TRIAGE_ENV_FILE="${TRIAGE_ENV_FILE:-/etc/ykztir-ncx-ai/triage.env}"
TRIAGE_MODEL_BASE_URL="${TRIAGE_MODEL_BASE_URL:-http://127.0.0.1:8000}"
TRIAGE_MODEL_BASE_URL="${TRIAGE_MODEL_BASE_URL%/}"
BASE_URL="${BASE_URL:-http://127.0.0.1:8080}"
BASE_URL="${BASE_URL%/}"

CURL_COMMON=(curl --fail --silent --show-error --max-time 300 --noproxy '*')

emit_header_cfg() {
  local header_name="$1"
  local header_val="$2"
  if command -v python3 >/dev/null 2>&1; then
    HDR_NAME="${header_name}" HDR_VAL="${header_val}" \
      python3 -c 'import json, os; print("header = " + json.dumps(os.environ["HDR_NAME"] + ": " + os.environ["HDR_VAL"]))'
  elif command -v jq >/dev/null 2>&1; then
    HDR_NAME="${header_name}" HDR_VAL="${header_val}" \
      jq -Rn '"header = " + ((env.HDR_NAME + ": " + env.HDR_VAL) | tojson)'
  else
    local esc_n="${header_name//\\/\\\\}"
    esc_n="${esc_n//\"/\\\"}"
    local esc_v="${header_val//\\/\\\\}"
    esc_v="${esc_v//\"/\\\"}"
    printf 'header = "%s: %s"\n' "${esc_n}" "${esc_v}"
  fi
}

qdrant_curl() {
  if [ -n "${QDRANT_API_KEY:-}" ]; then
    emit_header_cfg "api-key" "${QDRANT_API_KEY}" | "${CURL_COMMON[@]}" --config - "$@"
  else
    "${CURL_COMMON[@]}" "$@"
  fi
}

run_psql() {
  if [ "${MODE}" = "docker" ]; then
    docker exec -i "${POSTGRES_CONTAINER}" psql -U "${POSTGRES_USER}" -d "${POSTGRES_DB}" "$@"
  else
    psql -U "${POSTGRES_USER}" -d "${POSTGRES_DB}" "$@"
  fi
}

run_pg_restore() {
  if [ "${MODE}" = "docker" ]; then
    docker exec -i "${POSTGRES_CONTAINER}" pg_restore -U "${POSTGRES_USER}" -d "${POSTGRES_DB}" "$@"
  else
    pg_restore -U "${POSTGRES_USER}" -d "${POSTGRES_DB}" "$@"
  fi
}

read_json_field() {
  local file="$1"
  local expr="$2"
  if command -v python3 >/dev/null 2>&1; then
    python3 -c '
import json, sys
data = json.load(open(sys.argv[1], "r", encoding="utf-8"))
cur = data
for part in sys.argv[2].split("."):
    if isinstance(cur, dict):
        cur = cur.get(part)
    else:
        cur = None
        break
print("" if cur is None else cur)
' "${file}" "${expr}"
  elif command -v jq >/dev/null 2>&1; then
    jq -r ".${expr} // empty" "${file}"
  else
    echo "[ERROR] python3 or jq is required to read JSON metadata" >&2
    exit 2
  fi
}

echo "[1/6] Verifying bundle integrity (SHA256SUMS) before touching live state..."
if [ ! -f "${BUNDLE_DIR}/SHA256SUMS" ] || [ ! -f "${BUNDLE_DIR}/bundle_meta.json" ]; then
  echo "[ERROR] Bundle missing SHA256SUMS or bundle_meta.json: ${BUNDLE_DIR}" >&2
  exit 1
fi
(cd "${BUNDLE_DIR}" && sha256sum --check --strict SHA256SUMS)
echo "  OK: SHA256SUMS verified"

echo "[2/6] Stopping active ykztir systemd services (if any)..."
AUTOMATION_WAS_ACTIVE=0
if command -v systemctl >/dev/null 2>&1; then
  for svc in ykztir-triage-api ykztir-triage-automation ykztir-hermes-eval; do
    if systemctl is-active --quiet "${svc}"; then
      if [ "${svc}" = "ykztir-triage-automation" ]; then
        AUTOMATION_WAS_ACTIVE=1
      fi
      echo "  Stopping ${svc}..."
      systemctl stop "${svc}"
    fi
  done
else
  echo "  systemctl not found; assuming services are managed externally"
fi

echo "[3/6] Restoring PostgreSQL (${MODE})..."
SRC_PG_VER_NUM="$(read_json_field "${BUNDLE_DIR}/bundle_meta.json" "pg_server_version_num")"
TGT_PG_VER_NUM="$(run_psql -Atc "SHOW server_version_num;" | tr -d '\r\n')"
if ! [[ "${SRC_PG_VER_NUM}" =~ ^[0-9]+$ ]] || ! [[ "${TGT_PG_VER_NUM}" =~ ^[0-9]+$ ]]; then
  echo "[ERROR] Invalid PostgreSQL server_version_num (src='${SRC_PG_VER_NUM}', tgt='${TGT_PG_VER_NUM}')" >&2
  exit 1
fi
SRC_MAJOR=$(( SRC_PG_VER_NUM / 10000 ))
TGT_MAJOR=$(( TGT_PG_VER_NUM / 10000 ))
echo "  Source PG major=${SRC_MAJOR} (${SRC_PG_VER_NUM}), Target PG major=${TGT_MAJOR} (${TGT_PG_VER_NUM})"

if [ "${TGT_MAJOR}" -ge "${SRC_MAJOR}" ]; then
  echo "  Using pg_restore (custom format) from postgres.dump..."
  run_pg_restore --clean --if-exists --no-owner --no-privileges --exit-on-error < "${BUNDLE_DIR}/postgres.dump"
else
  echo "  Target PG major < Source PG major (e.g., PG 18 -> PG 16): recreating public schema and restoring postgres.plain.sql.gz..."
  if [ ! -f "${BUNDLE_DIR}/postgres.plain.sql.gz" ]; then
    echo "[ERROR] postgres.plain.sql.gz not found in bundle for cross-major downgrade restore" >&2
    exit 1
  fi
  run_psql -v ON_ERROR_STOP=1 -c "DROP SCHEMA IF EXISTS public CASCADE; CREATE SCHEMA public; GRANT ALL ON SCHEMA public TO CURRENT_USER;"
  gzip -dc "${BUNDLE_DIR}/postgres.plain.sql.gz" | run_psql -v ON_ERROR_STOP=1
fi

HAS_TRIAGE_APP="$(run_psql -Atc "SELECT 1 FROM pg_roles WHERE rolname = 'triage_app';" | tr -d '\r\n')"
if [ "${HAS_TRIAGE_APP}" = "1" ]; then
  echo "  Re-applying triage_app GRANTs and least-privilege REVOKEs on audit_log and _sqlx_migrations..."
  run_psql -v ON_ERROR_STOP=1 <<'SQL'
DO $$
BEGIN
  EXECUTE format('GRANT CONNECT ON DATABASE %I TO triage_app', current_database());
END
$$;
GRANT USAGE ON SCHEMA public TO triage_app;
GRANT SELECT, INSERT, UPDATE, DELETE ON ALL TABLES IN SCHEMA public TO triage_app;
GRANT USAGE, SELECT ON ALL SEQUENCES IN SCHEMA public TO triage_app;
DO $$
BEGIN
  IF to_regclass('public.audit_log') IS NOT NULL THEN
    REVOKE UPDATE, DELETE, TRUNCATE ON TABLE public.audit_log FROM triage_app;
  END IF;
  IF to_regclass('public._sqlx_migrations') IS NOT NULL THEN
    REVOKE INSERT, UPDATE, DELETE, TRUNCATE ON TABLE public._sqlx_migrations FROM triage_app;
  END IF;
END
$$;
SQL
  echo "  OK: triage_app GRANTs + least-privilege REVOKEs enforced"
else
  echo "  [REMINDER] Role 'triage_app' does not exist yet on target PG. Create least-privilege role 'triage_app', GRANT schema/table/sequence access, and REVOKE write privileges on audit_log and _sqlx_migrations per ADR-002 §5."
fi

echo "[4/6] Restoring assets, skills, soul.md, and optional hermes_repo..."
for p in "${TRIAGE_ASSETS_ROOT}" "${TRIAGE_SKILLS_DIR}" "${HERMES_REPO_ROOT}"; do
  if [ -z "${p}" ] || [ "${p}" = "/" ]; then
    echo "[ERROR] Refusing unsafe target path: '${p}'" >&2
    exit 1
  fi
done

mkdir -p "${TRIAGE_ASSETS_ROOT}"
find "${TRIAGE_ASSETS_ROOT}" -mindepth 1 -maxdepth 1 -exec rm -rf {} +
tar --no-same-owner -xzf "${BUNDLE_DIR}/assets.tar.gz" -C "${TRIAGE_ASSETS_ROOT}"
if [ "$(id -u)" -eq 0 ]; then
  if getent group ykztir >/dev/null 2>&1; then
    chown -R root:ykztir "${TRIAGE_ASSETS_ROOT}"
  fi
  chmod -R u=rwX,g=rX,o= "${TRIAGE_ASSETS_ROOT}"
fi

mkdir -p "${TRIAGE_SKILLS_DIR}"
find "${TRIAGE_SKILLS_DIR}" -mindepth 1 -maxdepth 1 -exec rm -rf {} +
tar --no-same-owner -xzf "${BUNDLE_DIR}/skills.tar.gz" -C "${TRIAGE_SKILLS_DIR}"
if [ "$(id -u)" -eq 0 ]; then
  chown -R root:root "${TRIAGE_SKILLS_DIR}"
fi
chmod -R a+rX,go-w "${TRIAGE_SKILLS_DIR}"

mkdir -p "$(dirname "${TRIAGE_SOUL_PATH}")"
cp "${BUNDLE_DIR}/soul.md" "${TRIAGE_SOUL_PATH}"
chmod 0644 "${TRIAGE_SOUL_PATH}"

if [ -f "${BUNDLE_DIR}/hermes_repo.tar.gz" ]; then
  mkdir -p "${HERMES_REPO_ROOT}"
  find "${HERMES_REPO_ROOT}" -mindepth 1 -maxdepth 1 -exec rm -rf {} +
  tar --no-same-owner -xzf "${BUNDLE_DIR}/hermes_repo.tar.gz" -C "${HERMES_REPO_ROOT}"
  if [ "$(id -u)" -eq 0 ] && id -u ykztir >/dev/null 2>&1; then
    chown -R ykztir:ykztir "${HERMES_REPO_ROOT}"
  fi
  echo "  OK: hermes_repo.tar.gz restored to ${HERMES_REPO_ROOT}"
fi

if [ -r "${TRIAGE_ENV_FILE}" ]; then
  EXPECTED_SOUL_SHA="$(
    awk '
      /^[[:space:]]*TRIAGE_SOUL_SHA256[[:space:]]*=/ {
        sub(/^[[:space:]]*TRIAGE_SOUL_SHA256[[:space:]]*=[[:space:]]*/, "")
        sub(/[[:space:]]*#.*$/, "")
        sub(/[[:space:]]+$/, "")
        if ((substr($0, 1, 1) == "\"" && substr($0, length($0), 1) == "\"") ||
            (substr($0, 1, 1) == "\x27" && substr($0, length($0), 1) == "\x27")) {
          $0 = substr($0, 2, length($0) - 2)
        }
        print
        exit
      }
    ' "${TRIAGE_ENV_FILE}"
  )"
  if [ -n "${EXPECTED_SOUL_SHA}" ]; then
    ACTUAL_SOUL_SHA="$(sha256sum "${TRIAGE_SOUL_PATH}" | awk '{print $1}')"
    if [ "${ACTUAL_SOUL_SHA}" != "${EXPECTED_SOUL_SHA}" ]; then
      echo "[ERROR] TRIAGE_SOUL_SHA256 mismatch between ${TRIAGE_ENV_FILE} and restored ${TRIAGE_SOUL_PATH}!" >&2
      echo "  expected: ${EXPECTED_SOUL_SHA}" >&2
      echo "  actual:   ${ACTUAL_SOUL_SHA}" >&2
      exit 1
    fi
    echo "  OK: TRIAGE_SOUL_SHA256 matches restored soul.md"
  else
    echo "  [WARN] TRIAGE_SOUL_SHA256 is unset in ${TRIAGE_ENV_FILE}; skipping soul.md checksum lock comparison" >&2
  fi
else
  echo "  [WARN] ${TRIAGE_ENV_FILE} is not readable; skipping TRIAGE_SOUL_SHA256 lock verification" >&2
fi

echo "[5/6] Restoring Qdrant..."
if [ -f "${BUNDLE_DIR}/qdrant_snapshot_meta.json" ]; then
  QDRANT_SNAP_NAME="$(read_json_field "${BUNDLE_DIR}/qdrant_snapshot_meta.json" "result.name")"
  if [ -z "${QDRANT_SNAP_NAME}" ] || [[ "${QDRANT_SNAP_NAME}" == */* ]] || [[ "${QDRANT_SNAP_NAME}" == *..* ]] || [ ! -f "${BUNDLE_DIR}/${QDRANT_SNAP_NAME}" ]; then
    echo "[ERROR] Invalid or missing Qdrant snapshot file in bundle: '${QDRANT_SNAP_NAME}'" >&2
    exit 1
  fi
  qdrant_curl -X POST \
    "${QDRANT_HTTP_URL}/collections/${QDRANT_COLLECTION}/snapshots/upload?priority=snapshot" \
    -F "snapshot=@${BUNDLE_DIR}/${QDRANT_SNAP_NAME}" >/dev/null
  echo "  OK: Qdrant snapshot ${QDRANT_SNAP_NAME} uploaded to ${QDRANT_COLLECTION}"
elif [ -f "${BUNDLE_DIR}/qdrant_data.tar.gz" ]; then
  if (command -v pgrep >/dev/null 2>&1 && pgrep -x qdrant >/dev/null 2>&1) \
    || curl --silent --max-time 2 --noproxy '*' "${QDRANT_HTTP_URL}/readyz" >/dev/null 2>&1; then
    echo "[ERROR] Qdrant must be stopped before extracting qdrant_data.tar.gz" >&2
    exit 1
  fi
  if [ -z "${QDRANT_DATA_DIR}" ] || [ "${QDRANT_DATA_DIR}" = "/" ]; then
    echo "[ERROR] Refusing unsafe QDRANT_DATA_DIR: '${QDRANT_DATA_DIR}'" >&2
    exit 1
  fi
  mkdir -p "${QDRANT_DATA_DIR}"
  find "${QDRANT_DATA_DIR}" -mindepth 1 -maxdepth 1 -exec rm -rf {} +
  tar -xzf "${BUNDLE_DIR}/qdrant_data.tar.gz" -C "${QDRANT_DATA_DIR}"
  echo "  OK: qdrant_data.tar.gz extracted to ${QDRANT_DATA_DIR}"
else
  echo "[ERROR] Bundle contains neither qdrant_snapshot_meta.json nor qdrant_data.tar.gz" >&2
  exit 1
fi

echo "[6/6] Checking LLM backend (${LLM_BACKEND}), starting triage-api, and verifying readiness..."
if [ -n "${TRIAGE_MODEL_API_KEY:-}" ]; then
  emit_header_cfg "Authorization" "Bearer ${TRIAGE_MODEL_API_KEY}" \
    | "${CURL_COMMON[@]}" --max-time 15 --config - "${TRIAGE_MODEL_BASE_URL}/v1/models" >/dev/null
else
  "${CURL_COMMON[@]}" --max-time 15 "${TRIAGE_MODEL_BASE_URL}/v1/models" >/dev/null
fi
echo "  OK: LLM backend (${LLM_BACKEND}) responded on ${TRIAGE_MODEL_BASE_URL}/v1/models"

if command -v systemctl >/dev/null 2>&1; then
  systemctl start ykztir-triage-api
fi

READY_OK=0
for _ in $(seq 1 30); do
  if curl --fail --silent --max-time 5 --noproxy '*' "${BASE_URL}/readyz" >/dev/null 2>&1; then
    READY_OK=1
    break
  fi
  sleep 2
done
if [ "${READY_OK}" -ne 1 ]; then
  echo "[ERROR] Timed out waiting for ${BASE_URL}/readyz after 60s" >&2
  exit 1
fi
echo "  OK: ${BASE_URL}/readyz returned 200"

if [ "${AUTOMATION_WAS_ACTIVE}" -eq 1 ] && command -v systemctl >/dev/null 2>&1; then
  echo "  Restarting ykztir-triage-automation (was active before restore)..."
  systemctl start ykztir-triage-automation
fi

if [ "${SKIP_SMOKE}" -eq 0 ]; then
  echo "  Running onprem-uat-smoke.sh..."
  BASE_URL="${BASE_URL}" QDRANT_HTTP_URL="${QDRANT_HTTP_URL}" CHECK_QDRANT=1 \
    "${SCRIPT_DIR}/onprem-uat-smoke.sh"
else
  echo "  Skipping onprem-uat-smoke.sh (--skip-smoke)"
fi

echo "=== Migration Bundle Restore COMPLETE ==="
