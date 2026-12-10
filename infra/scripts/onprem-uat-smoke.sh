#!/usr/bin/env bash
# Non-destructive On-Premises UAT Preflight & Smoke Test (`F12-onprem-uat-and-admin-portal-u2-u3`)
#
# Usage:
#   BASE_URL=http://127.0.0.1:8080 ./infra/scripts/onprem-uat-smoke.sh
#   CHECK_QDRANT=1 UAT_ADMIN_USERNAME=admin_uat UAT_ADMIN_PASSWORD=... ./infra/scripts/onprem-uat-smoke.sh
#
# Security guarantees:
# - Credentials and JWT tokens are NEVER passed on curl CLI arguments (hidden from `/proc/<pid>/cmdline`).
# - Credentials and tokens are NEVER printed to stdout/stderr.
# - An EXIT trap always revokes the issued `refresh_token` via `POST /api/v1/auth/logout`.
# - Strictly read-only / non-destructive checks (zero production DB mutations).

set -euo pipefail

BASE_URL="${BASE_URL:-http://127.0.0.1:8080}"
BASE_URL="${BASE_URL%/}"
QDRANT_HTTP_URL="${QDRANT_HTTP_URL:-http://127.0.0.1:6333}"
QDRANT_HTTP_URL="${QDRANT_HTTP_URL%/}"
CHECK_QDRANT="${CHECK_QDRANT:-0}"

case "${BASE_URL}" in
  http://* | https://*) ;;
  *)
    echo "[ERROR] BASE_URL must start with http:// or https://" >&2
    exit 2
    ;;
esac

CURL_COMMON=(curl --fail --silent --show-error --max-time 15 --noproxy '*')

echo "[1/4] Checking /healthz and /readyz on ${BASE_URL}..."
"${CURL_COMMON[@]}" "${BASE_URL}/healthz" >/dev/null
"${CURL_COMMON[@]}" "${BASE_URL}/readyz" >/dev/null
echo "  OK: /healthz and /readyz returned 200"

echo "[2/4] Checking OpenDesign portal /app and Content-Security-Policy header..."
APP_HEADERS="$("${CURL_COMMON[@]}" --dump-header - --output /dev/null "${BASE_URL}/app")"
if ! printf '%s\n' "${APP_HEADERS}" | grep -iq '^content-security-policy:'; then
  echo "[ERROR] Missing Content-Security-Policy header on ${BASE_URL}/app" >&2
  exit 1
fi
echo "  OK: /app served with Content-Security-Policy header"

if [ "${CHECK_QDRANT}" = "1" ]; then
  case "${QDRANT_HTTP_URL}" in
    http://* | https://*) ;;
    *)
      echo "[ERROR] QDRANT_HTTP_URL must start with http:// or https://" >&2
      exit 2
      ;;
  esac
  echo "[3/4] Checking host-side Qdrant readiness on ${QDRANT_HTTP_URL}/readyz..."
  if [ -n "${QDRANT_API_KEY:-}" ]; then
    QDRANT_ESCAPED_HDR="$(
      if command -v python3 >/dev/null 2>&1; then
        QDRANT_API_KEY="${QDRANT_API_KEY}" python3 -c 'import json, os; print("header = " + json.dumps("api-key: " + os.environ["QDRANT_API_KEY"]))'
      elif command -v node >/dev/null 2>&1; then
        QDRANT_API_KEY="${QDRANT_API_KEY}" node -e 'console.log("header = " + JSON.stringify("api-key: " + process.env.QDRANT_API_KEY))'
      else
        esc="${QDRANT_API_KEY//\\/\\\\}"
        esc="${esc//\"/\\\"}"
        printf 'header = "api-key: %s"\n' "${esc}"
      fi
    )"
    printf '%s\n' "${QDRANT_ESCAPED_HDR}" | "${CURL_COMMON[@]}" --config - "${QDRANT_HTTP_URL}/readyz" >/dev/null
    printf '%s\n' "${QDRANT_ESCAPED_HDR}" | "${CURL_COMMON[@]}" --config - "${QDRANT_HTTP_URL}/collections" >/dev/null
    unset QDRANT_ESCAPED_HDR
    echo "  OK: Qdrant /readyz and authenticated /collections returned 200"
  else
    "${CURL_COMMON[@]}" "${QDRANT_HTTP_URL}/readyz" >/dev/null
    echo "  OK: Qdrant /readyz returned 200"
  fi
else
  echo "[3/4] Skipping Qdrant host-side check (set CHECK_QDRANT=1 to enable)"
fi

if [ -z "${UAT_ADMIN_USERNAME:-}" ] && [ -z "${UAT_ADMIN_PASSWORD:-}" ]; then
  echo "[4/4] Skipping authenticated admin smoke checks (set UAT_ADMIN_USERNAME and UAT_ADMIN_PASSWORD to enable)"
  echo "=== On-Prem UAT Preflight Smoke PASS (unauthenticated tier) ==="
  exit 0
fi

if [ -z "${UAT_ADMIN_USERNAME:-}" ] || [ -z "${UAT_ADMIN_PASSWORD:-}" ]; then
  echo "[ERROR] Both UAT_ADMIN_USERNAME and UAT_ADMIN_PASSWORD must be set together." >&2
  exit 2
fi

if command -v python3 >/dev/null 2>&1; then
  JSON_TOOL="python3"
elif command -v node >/dev/null 2>&1; then
  JSON_TOOL="node"
else
  echo "[ERROR] Either python3 or node is required for authenticated JSON encoding/parsing." >&2
  exit 2
fi

ACCESS_TOKEN=""
REFRESH_TOKEN=""

build_login_payload() {
  if [ "${JSON_TOOL}" = "python3" ]; then
    python3 -c 'import json, os; print(json.dumps({"username": os.environ["UAT_ADMIN_USERNAME"], "password": os.environ["UAT_ADMIN_PASSWORD"]}))'
  else
    node -e 'console.log(JSON.stringify({username: process.env.UAT_ADMIN_USERNAME, password: process.env.UAT_ADMIN_PASSWORD}))'
  fi
}

extract_token_field() {
  local field="$1"
  if [ "${JSON_TOOL}" = "python3" ]; then
    python3 -c 'import json, sys; data = json.load(sys.stdin); print(data.get(sys.argv[1], ""))' "${field}"
  else
    node -e 'const fs = require("fs"); const data = JSON.parse(fs.readFileSync(0, "utf8")); console.log(data[process.argv[1]] || "");' "${field}"
  fi
}

emit_curl_auth_config() {
  local include_logout_body="${1:-0}"
  if [ "${JSON_TOOL}" = "python3" ]; then
    SMOKE_ACCESS="${ACCESS_TOKEN}" SMOKE_REFRESH="${REFRESH_TOKEN}" SMOKE_LOGOUT="${include_logout_body}" \
      python3 -c '
import json, os
tok = os.environ["SMOKE_ACCESS"]
print("header = " + json.dumps("Authorization: Bearer " + tok))
print("header = \"Accept: application/json\"")
if os.environ.get("SMOKE_LOGOUT") == "1":
    body = json.dumps({"refresh_token": os.environ["SMOKE_REFRESH"]})
    print("header = \"Content-Type: application/json\"")
    print("data = " + json.dumps(body))
'
  else
    SMOKE_ACCESS="${ACCESS_TOKEN}" SMOKE_REFRESH="${REFRESH_TOKEN}" SMOKE_LOGOUT="${include_logout_body}" \
      node -e '
const tok = process.env.SMOKE_ACCESS;
console.log("header = " + JSON.stringify("Authorization: Bearer " + tok));
console.log("header = \"Accept: application/json\"");
if (process.env.SMOKE_LOGOUT === "1") {
  const body = JSON.stringify({ refresh_token: process.env.SMOKE_REFRESH });
  console.log("header = \"Content-Type: application/json\"");
  console.log("data = " + JSON.stringify(body));
}
'
  fi
}

cleanup_session() {
  if [ -n "${ACCESS_TOKEN}" ] && [ -n "${REFRESH_TOKEN}" ]; then
    emit_curl_auth_config 1 | "${CURL_COMMON[@]}" --request POST --config - "${BASE_URL}/api/v1/auth/logout" >/dev/null || true
  fi
  ACCESS_TOKEN=""
  REFRESH_TOKEN=""
}
trap cleanup_session EXIT

echo "[4/4] Running authenticated admin smoke checks (stdin-only creds/tokens)..."
LOGIN_JSON="$(
  build_login_payload | "${CURL_COMMON[@]}" \
    --request POST \
    --header "Content-Type: application/json" \
    --header "Accept: application/json" \
    --data-binary @- \
    "${BASE_URL}/api/v1/auth/login"
)"

ACCESS_TOKEN="$(printf '%s' "${LOGIN_JSON}" | extract_token_field access_token)"
REFRESH_TOKEN="$(printf '%s' "${LOGIN_JSON}" | extract_token_field refresh_token)"
unset LOGIN_JSON

if [ -z "${ACCESS_TOKEN}" ] || [ -z "${REFRESH_TOKEN}" ]; then
  echo "[ERROR] Login response did not contain access_token and refresh_token" >&2
  exit 1
fi

for endpoint in \
  "/api/v1/admin/documents?limit=5" \
  "/api/v1/admin/feedback?limit=5" \
  "/api/v1/admin/jobs?limit=5" \
  "/api/v1/admin/audit/verify"; do
  emit_curl_auth_config 0 | "${CURL_COMMON[@]}" --config - "${BASE_URL}${endpoint}" >/dev/null
  echo "  OK: GET ${endpoint}"
done

echo "=== On-Prem UAT Preflight Smoke PASS (authenticated tier; session revoked on exit) ==="
