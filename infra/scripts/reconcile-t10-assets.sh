#!/usr/bin/env bash
set -euo pipefail

fail() {
    printf 'T10: %s\n' "$1" >&2
    exit 1
}

expected=${EXPECTED_PGDATABASE:-}
case ${1:-} in
    --help)
        printf '%s\n' \
            'Usage: reconcile-t10-assets.sh [--expected-db NAME]' \
            'Require EXPECTED_PGDATABASE or --expected-db (takes precedence).' \
            'Set PGHOST, PGPORT, PGDATABASE, PGUSER and PGPASSWORD or PGPASSFILE.' \
            'DATABASE_URL alone is refused. Use a read-only role and a protected passfile.' \
            'EXPECTED_SQL_SHA256 overrides the pinned digest for reviewed SQL changes.' \
            'T10_SCHEMA selects one schema (default public) for isolated verification.'
        exit 0 ;;
    --expected-db)
        [[ $# == 2 ]] || fail 'expected database required'
        expected=$2 ;;
    *) [[ $# == 0 ]] || fail 'invalid arguments (see --help)' ;;
esac
[[ -n $expected ]] || fail 'expected database required'
[[ $expected =~ ^[a-zA-Z0-9_.-]+$ ]] || fail 'invalid expected database name'
unset DATABASE_URL PGSERVICE PGSERVICEFILE PGHOSTADDR
[[ -n ${PGHOST:-} && -n ${PGPORT:-} && -n ${PGDATABASE:-} && -n ${PGUSER:-} ]] ||
    fail 'explicit libpq connection required'
[[ -n ${PGPASSWORD:-} || ( -f ${PGPASSFILE:-} && -r ${PGPASSFILE:-} ) ]] ||
    fail 'PGPASSWORD or readable PGPASSFILE required'

readonly PINNED_SQL_SHA256=8f6a6745dd4d30ecb47427cb9ecb0aaf9996d2745969101af6cdb18a1adffe6e
SCRIPT_DIR=$(CDPATH= cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)
source_sql="$SCRIPT_DIR/reconcile-t10-assets.sql"
[[ -f $source_sql && -s $source_sql && -r $source_sql ]] || fail 'SQL file missing or unreadable'

# Read the staged path once. Only the private snapshot reaches the checks and psql.
umask 077
SQL_FILE=$(mktemp "${TMPDIR:-/tmp}/t10.XXXXXXXXXX") || fail 'cannot create SQL snapshot'
trap 'rm -f -- "$SQL_FILE"' EXIT
trap 'exit 1' HUP INT TERM
cat < "$source_sql" > "$SQL_FILE" || fail 'cannot snapshot SQL file'
[[ -s $SQL_FILE ]] || fail 'empty SQL file'
expected_digest=${EXPECTED_SQL_SHA256-$PINNED_SQL_SHA256}
digest=$(sha256sum < "$SQL_FILE") || fail 'cannot hash SQL file'
[[ ${digest%% *} == "${expected_digest,,}" ]] || fail 'SQL digest mismatch'

# Accept only the report dialect. Mark comments and line breaks so we can
# check words both with normal SQL boundaries and with split names rejoined.
LC_ALL=C awk '
    function check_words(sql,    words, n, i, w) {
        n = split(sql, words, /[^a-z0-9_]+/)
        for (i = 1; i <= n; i++) {
            w = words[i]
            if (w ~ /^(insert|update|delete|merge|truncate|copy|into|program)$/) exit 1
            if (w ~ /^(create|alter|drop|grant|revoke|comment|refresh|reindex|cluster|vacuum|analyze)$/) exit 1
            if (w ~ /^(do|call|execute|prepare|set|reset|discard|commit|end|notify|listen|unlisten|load)$/) exit 1
            if (w ~ /^(dblink[a-z0-9_]*|lo_import|lo_export|pg_read_file|pg_read_binary_file|pg_ls_dir|pg_stat_file)$/) exit 1
        }
    }
    {
        if (!depth && /^\\(gset|if :target_ok|else|endif)$/) {
            if ($0 == "\\gset") stream = stream ";"
            next
        }
        # The only procedural statement is the fixed target-check failure.
        if (!depth && $0 == "DO $$ BEGIN RAISE EXCEPTION \047T10 target validation failed\047; END; $$;") next
        code = ""
        while (length($0)) {
            if (depth) {
                if (sub(/^\/\*/, "")) depth++
                else if (sub(/^\*\//, "")) depth--
                else $0 = substr($0, 2)
            } else if (sub(/^--.*/, "")) break
            else if (sub(/^\/\*/, "")) { depth++; code = code "#" }
            else if (sub(/^:\047expected_db\047/, "")) code = code " 0 "
            else if (sub(/^::text/, "")) code = code " "
            else if (sub(/^\047[^\047\\]*\047/, "")) {
                if (code ~ /[Ee]$/) exit 1
                code = code " 0 "
            } else {
                if ($0 !~ /^[a-zA-Z0-9_.,;=*() \t]/) exit 1
                code = code substr($0, 1, 1)
                $0 = substr($0, 2)
            }
        }
        stream = stream tolower(code) "#"
    }
    END {
        if (depth) exit 1
        joined = stream
        gsub(/[ \t#]*#[ \t#]*/, "", joined)
        check_words(joined)
        gsub(/[ \t#]+/, " ", stream)
        check_words(stream)
        n = split(stream, statements, ";")
        for (i = 1; i <= n; i++) {
            stmt = statements[i]
            sub(/^ /, "", stmt)
            sub(/ $/, "", stmt)
            if (!length(stmt) || stmt == "rollback") continue
            if (stmt == "begin transaction isolation level repeatable read read only") continue
            if (stmt !~ /^(select|with)( |[(])/) exit 1
        }
        # Include SQL syntax and CTE/alias column lists that precede "(".
        while (match(stream, /[a-z_][a-z0-9_]* *\(/)) {
            name = substr(stream, RSTART, RLENGTH)
            stream = substr(stream, RSTART + RLENGTH)
            sub(/ *\($/, "", name)
            if (name ~ /^(current_database|current_setting|to_regclass|count|starts_with|coalesce)$/) continue
            if (name !~ /^(select|as|filter|using|from|values|candidates|sample)$/) exit 1
        }
    }
' "$SQL_FILE" || fail 'unsafe SQL'

schema=${T10_SCHEMA-public}
[[ $schema =~ ^[a-z_][a-z0-9_]{0,62}$ ]] || fail 'invalid schema'
export PGOPTIONS="-c default_transaction_read_only=on"
PGOPTIONS+=" -c search_path=$schema"
command -v psql >/dev/null || fail 'psql required'
# Buffer the report until rollback succeeds. Never relay connection diagnostics.
report=$(psql -X -v ON_ERROR_STOP=1 -v "expected_db=$expected" \
    -w -q -A -P footer=off -P pager=off -f "$SQL_FILE" 2>/dev/null) ||
    fail 'database check or report failed'
[[ -n $report ]] || fail 'empty report'
printf '%s\n' "$report"
