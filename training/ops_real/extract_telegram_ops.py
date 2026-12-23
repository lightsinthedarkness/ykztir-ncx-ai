#!/usr/bin/env python3
"""
Deterministic Offline Telegram Export Extractor & Multi-Pass PII/Secret Anonymizer
for MO NCX Operations (`ncx ops`).

Hard Boundaries (`CONSTRAINTS.md` §1 & `ADR-002`):
- NEVER copies raw Telegram HTML into the git repository.
- NEVER calls any cloud LLM or external network endpoint.
- Fail-closed PII/secret/operational-ID/person-name leak auditor (`assert_zero_pii_and_secrets`).
"""
from __future__ import annotations

import argparse
import html
import json
import re
import sys
from collections import Counter
from pathlib import Path
from typing import Iterable

REPO_ROOT = Path(__file__).resolve().parents[2]
if str(REPO_ROOT) not in sys.path:
    sys.path.insert(0, str(REPO_ROOT))

from training.rewards.mo_ncx_rewards import assert_zero_leak, scrub_training_text  # noqa: E402

# ---------------------------------------------------------------------------
# Strict PII, Secret, Operational-ID, Customer & Person-Name Patterns
# ---------------------------------------------------------------------------
_URL_RE = re.compile(r"https?://[^\s<>'\"]+|www\.[^\s<>'\"]+", re.I)
_EMAIL_RE = re.compile(r"\b[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}\b")
_AT_HANDLE_RE = re.compile(r"(?<![A-Za-z0-9._%+-])@[A-Za-z0-9_]{3,}\b")
_IPV4_RE = re.compile(
    r"\b(?:(?:25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d)\.){3}(?:25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d)\b"
)
_IPV6_RE = re.compile(r"(?i)\b(?:[0-9a-f]{1,4}:){2,7}[0-9a-f]{1,4}\b")
_PHONE_ID_RE = re.compile(r"(?<!\w)(?:\+62|62|08)[\s-]?8?\d{2,4}[\s-]?\d{3,4}[\s-]?\d{2,5}\b")
_NIK_16_RE = re.compile(r"(?<![A-Za-z0-9])\d{16}(?![A-Za-z0-9])")
_LONG_NUMERIC_ID_RE = re.compile(r"(?<![A-Za-z0-9])\d{9,15}(?![A-Za-z0-9])")

# Siebel Row IDs (e.g., 1-ABCDE12, 2-98XY123), operational tickets/orders/accounts
_ROW_ID_RE = re.compile(r"\b[1-9]-[A-Z0-9]{5,14}\b")
_OP_ID_RE = re.compile(
    r"\b(?:SC|CA|BA|SA|WO|INC|PBI|MYIR|SID|ND|ACCNAS|AGREE)[-_]?\d{4,}[A-Z0-9_-]*\b",
    re.I,
)
_ORDER_QUOTE_CODE_RE = re.compile(r"\b(?:Q|ORD|AGR|SO|MO|AO|DO|RO)-\d{6,}\b", re.I)

# Indonesian customer/company entity prefixes followed by proper-cased entity name
_COMPANY_RE = re.compile(
    r"\b(?:PT|CV|UD|RSUD|RSU|RS|Pemda|Pemkot|Pemkab|Bank|Kantor|Yayasan|Universitas)\s+"
    r"(?:[A-Z][A-Za-z0-9.&-]{2,})(?:\s+[A-Z][A-Za-z0-9.&-]{1,}){0,3}\b"
)

# Indonesian honorific + personal name (fail-closed against person leaks)
_HONORIFIC_PERSON_RE = re.compile(
    r"\b(?:mas|mbak|mba|pak|bapak|bu|ibu|kak|ka|kakak|bang|kang|om|tante|bro|sis)\s+"
    r"[A-Za-z][a-z]{2,}\b",
    re.I,
)
# Allowlist of generic role nouns that are NOT personal names after honorifics
_ALLOWED_ROLE_NOUNS = frozenset(
    {
        "operator",
        "engineer",
        "admin",
        "user",
        "pelanggan",
        "tim",
        "rekan",
        "pic",
        "sm",
        "am",
        "l1",
        "l2",
        "l3",
    }
)
# Exact technical Siebel service/product phrases (case-sensitive) that are never person names
_ALLOWED_TECH_PHRASES = frozenset({"SIS OM", "OM PMT", "OM Suspend"})

_PASSWORD_LITERAL_RE = re.compile(
    r"(?i)\b(?:password|passwd|pwd|storepass|keypass|secret|api_?key|token)\s*[:=]\s*"
    r"(?!(?:<[^>]+>|\[REDACTED\]|\{\{[^}]+\}\}|kosong|null|none|empty)\b)\S+"
)

_MSG_BLOCK_RE = re.compile(r'<div class="text">\s*(.*?)\s*</div>', re.S)
_ERROR_CODE_RE = re.compile(r"\b(?:SBL-[A-Z]{3}-\d{5}|ORA-\d{4,5})\b")


def strip_html(fragment: str) -> str:
    text = re.sub(r"<br\s*/?>", "\n", fragment, flags=re.I)
    text = re.sub(r"<[^>]+>", " ", text)
    return html.unescape(text).strip()


def scrub_telegram_text(text: str) -> str:
    """Multi-pass deterministic anonymizer (fixpoint) for offline raw Telegram messages."""
    s = text.replace("\r\n", "\n")

    def _replace_person(match: re.Match[str]) -> str:
        raw = match.group(0)
        if raw in _ALLOWED_TECH_PHRASES:
            return raw
        parts = raw.split()
        if len(parts) == 2 and parts[1].lower() in _ALLOWED_ROLE_NOUNS:
            return raw
        return "<PERSON>"

    for _ in range(3):
        prev = s
        s = scrub_training_text(s)
        s = _URL_RE.sub("<URL>", s)
        s = _EMAIL_RE.sub("<EMAIL>", s)
        s = _AT_HANDLE_RE.sub("<USER>", s)
        s = _IPV4_RE.sub("<IP>", s)
        s = _IPV6_RE.sub("<IP>", s)
        s = _PASSWORD_LITERAL_RE.sub("<REDACTED_SECRET>", s)
        s = _ROW_ID_RE.sub("<ROW_ID>", s)
        s = _OP_ID_RE.sub("<OP_ID>", s)
        s = _ORDER_QUOTE_CODE_RE.sub("<OP_ID>", s)
        s = _NIK_16_RE.sub("<NIK>", s)
        s = _PHONE_ID_RE.sub("<PHONE>", s)
        s = _LONG_NUMERIC_ID_RE.sub("<NUM>", s)
        s = _COMPANY_RE.sub("<CUSTOMER>", s)
        s = _HONORIFIC_PERSON_RE.sub(_replace_person, s)
        s = re.sub(r"[ \t]+", " ", s).strip()
        if s == prev:
            break
    return s


def audit_zero_pii_and_secrets(text: str, context: str = "<input>") -> list[str]:
    """Return list of all detected PII/secret/ID/person-name leak descriptions (empty = clean)."""
    violations: list[str] = []
    try:
        assert_zero_leak(text, context)
    except Exception as exc:
        violations.append(f"{context}: assert_zero_leak failed: {exc}")

    checks: tuple[tuple[str, re.Pattern[str]], ...] = (
        ("url", _URL_RE),
        ("email", _EMAIL_RE),
        ("at_handle", _AT_HANDLE_RE),
        ("ipv4", _IPV4_RE),
        ("ipv6", _IPV6_RE),
        ("phone_id", _PHONE_ID_RE),
        ("nik_16", _NIK_16_RE),
        ("long_numeric_id", _LONG_NUMERIC_ID_RE),
        ("siebel_row_id", _ROW_ID_RE),
        ("operational_id", _OP_ID_RE),
        ("order_quote_code", _ORDER_QUOTE_CODE_RE),
        ("company_entity", _COMPANY_RE),
        ("password_literal", _PASSWORD_LITERAL_RE),
    )
    for label, pattern in checks:
        for m in pattern.finditer(text):
            violations.append(f"{context}: {label} leak detected")

    for m in _HONORIFIC_PERSON_RE.finditer(text):
        raw = m.group(0)
        if raw in _ALLOWED_TECH_PHRASES:
            continue
        parts = raw.split()
        if len(parts) == 2 and parts[1].lower() not in _ALLOWED_ROLE_NOUNS:
            violations.append(f"{context}: person_name leak detected")

    return violations


def assert_zero_pii_and_secrets(text: str, context: str = "<input>") -> None:
    """Fail-closed PII, secret, operational-ID, and person-name gate."""
    violations = audit_zero_pii_and_secrets(text, context)
    if violations:
        raise ValueError("; ".join(violations[:5]))


def audit_paths(paths: Iterable[Path]) -> dict[str, list[str]]:
    """Audit a collection of text files and return any per-file violations."""
    failures: dict[str, list[str]] = {}
    for path in sorted(paths):
        content = path.read_text(encoding="utf-8")
        v = audit_zero_pii_and_secrets(content, str(path.name))
        if v:
            failures[str(path)] = v
    return failures


def extract_anonymized_stats(input_dir: Path) -> dict[str, object]:
    """Read local Telegram HTML export (outside git) and produce strictly scrubbed aggregate stats."""
    html_files = sorted(input_dir.glob("messages*.html"))
    if not html_files:
        raise FileNotFoundError(f"No messages*.html files found in {input_dir}")

    total_messages = 0
    error_codes: Counter[str] = Counter()
    component_hits: Counter[str] = Counter()
    components = (
        "ncx",
        "scone",
        "tibs",
        "eai",
        "osm",
        "bima",
        "uim",
        "wfm",
        "carent",
        "baso",
        "mycx",
        "nossf",
    )

    for html_file in html_files:
        raw = html_file.read_text(encoding="utf-8", errors="ignore")
        for match in _MSG_BLOCK_RE.finditer(raw):
            cleaned = scrub_telegram_text(strip_html(match.group(1)))
            if not cleaned:
                continue
            assert_zero_pii_and_secrets(cleaned, f"{html_file.name}:msg_{total_messages}")
            total_messages += 1
            for code in set(_ERROR_CODE_RE.findall(cleaned.upper())):
                error_codes[code] += 1
            lower = cleaned.lower()
            for comp in components:
                if re.search(rf"\b{re.escape(comp)}\b", lower):
                    component_hits[comp] += 1

    return {
        "files_scanned": len(html_files),
        "total_messages_scrubbed": total_messages,
        "top_error_codes": error_codes.most_common(25),
        "component_mentions": component_hits.most_common(),
        "privacy_leaks": 0,
    }


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        description="Offline Telegram ncx-ops extractor & fail-closed PII/secret auditor."
    )
    sub = parser.add_subparsers(dest="cmd", required=True)

    p_audit = sub.add_parser("audit", help="Audit files/directories for PII, secrets, or operational IDs.")
    p_audit.add_argument("targets", nargs="+", type=Path)

    p_stats = sub.add_parser("stats", help="Extract anonymized aggregate stats from local Telegram HTML export.")
    p_stats.add_argument("--input-dir", required=True, type=Path)
    p_stats.add_argument("--output-json", type=Path, default=None)

    args = parser.parse_args(argv)
    if args.cmd == "audit":
        files: list[Path] = []
        for t in args.targets:
            if t.is_dir():
                files.extend(p for p in sorted(t.rglob("*")) if p.is_file() and p.suffix.lower() in {".md", ".json", ".txt"})
            elif t.is_file():
                files.append(t)
        failures = audit_paths(files)
        if failures:
            print(json.dumps({"status": "FAIL", "files_checked": len(files), "failures": failures}, indent=2))
            return 1
        print(json.dumps({"status": "PASS", "files_checked": len(files), "privacy_leaks": 0}, indent=2))
        return 0

    if args.cmd == "stats":
        result = extract_anonymized_stats(args.input_dir)
        payload = json.dumps(result, indent=2, ensure_ascii=False)
        if args.output_json is not None:
            args.output_json.write_text(payload + "\n", encoding="utf-8")
        else:
            print(payload)
        return 0

    return 2


if __name__ == "__main__":
    raise SystemExit(main())
