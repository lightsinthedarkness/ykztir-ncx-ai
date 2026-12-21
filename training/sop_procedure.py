"""Shared boundaries for extracting prose steps from synthetic SOP fixtures."""

import re

# Match command syntax, leaving prose such as "Update status tiket" eligible.
RAW_CLI_RE = re.compile(
    r"^`?(?:(?:keytool|srvrmgr|sqlplus|curl|ssh|scp)\s+(?:[-/]|https?://|\S+[@:])|"
    r"(?:SELECT\s+.+\s+FROM|INSERT\s+INTO|UPDATE\s+\S+\s+SET|DELETE\s+FROM|"
    r"DROP\s+(?:TABLE|INDEX|VIEW)|ALTER\s+(?:TABLE|USER)|GRANT\s+.+\s+TO|REVOKE\s+.+\s+FROM)\b)",
    re.I,
)
ROLLBACK_HEADING_RE = re.compile(r"^#{1,6}\s*(?:rollback|pemulihan|backout)\b", re.I)
