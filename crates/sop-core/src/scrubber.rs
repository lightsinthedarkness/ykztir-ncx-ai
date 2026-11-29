use regex::Regex;
use std::sync::OnceLock;

pub const REDACTED_SECRET: &str = "<REDACTED_SECRET>";

struct ScrubberRules {
    pem: Regex,
    bearer: Regex,
    xml_elem: Regex,
    xml_attr: Regex,
    cli_flag: Regex,
    shell_export: Regex,
    identified_by: Regex,
    oracle_conn: Regex,
    kv_plain: Regex,
}

fn rules() -> Option<&'static ScrubberRules> {
    static RULES: OnceLock<Option<ScrubberRules>> = OnceLock::new();
    RULES
        .get_or_init(|| {
            Some(ScrubberRules {
                pem: Regex::new(
                    r"(?s)-----BEGIN [A-Z0-9 ]*PRIVATE KEY-----.*?-----END [A-Z0-9 ]*PRIVATE KEY-----",
                )
                .ok()?,
                bearer: Regex::new(r"(?i)(Authorization\s*:\s*Bearer\s+)([^\s<>]+)").ok()?,
                xml_elem: Regex::new(r"(?is)(<Password\b[^>]*>)(.*?)(</Password>)").ok()?,
                xml_attr: Regex::new(
                    r#"(?i)(\b(?:password|passwd|pwd)\s*=\s*)(["'])([^"']*)(["'])"#,
                )
                .ok()?,
                cli_flag: Regex::new(
                    r#"(?i)(-(?:storepass|keypass|-?password)\s+)(?:'[^']*'|"[^"]*"|[^\s<>]+)"#,
                )
                .ok()?,
                shell_export: Regex::new(
                    r#"(?i)(\bexport\s+[A-Z0-9_]*(?:PASS|PASSWORD|SECRET|TOKEN|KEY)[A-Z0-9_]*\s*=\s*)(?:"[^"]*"|'[^']*'|[^\s<>]+)"#,
                )
                .ok()?,
                identified_by: Regex::new(
                    r#"(?i)(\bIDENTIFIED\s+BY\s+)(?:"[^"]*"|'[^']*'|[^\s;<>]+)"#,
                )
                .ok()?,
                oracle_conn: Regex::new(
                    r#"(?i)(\b(?:jdbc:[a-z0-9:]+:)?[a-z][a-z0-9_.$#-]*)/([^\s/@;'"()<>]+)(@[a-z0-9_./:-]+)"#,
                )
                .ok()?,
                kv_plain: Regex::new(r#"(?i)(\b(?:password|passwd|pwd)\s*=\s*)([^\s"';&<>]+)"#)
                    .ok()?,
            })
        })
        .as_ref()
}

/// Deterministic best-effort secret scrubber shared across `sop-ingestion` and `triage-engine`.
/// Preserves CLI flag structure (e.g. `-storepass <REDACTED_SECRET>`) and is idempotent.
pub fn scrub_secrets(input: &str) -> String {
    let Some(r) = rules() else {
        return REDACTED_SECRET.to_string();
    };

    let s = r.pem.replace_all(input, REDACTED_SECRET);
    let s = r
        .bearer
        .replace_all(&s, format!("${{1}}{REDACTED_SECRET}").as_str())
        .into_owned();
    let s = r
        .xml_elem
        .replace_all(&s, format!("${{1}}{REDACTED_SECRET}${{3}}").as_str())
        .into_owned();
    let s = r
        .xml_attr
        .replace_all(&s, format!("${{1}}${{2}}{REDACTED_SECRET}${{4}}").as_str())
        .into_owned();
    let s = r
        .cli_flag
        .replace_all(&s, format!("${{1}}{REDACTED_SECRET}").as_str())
        .into_owned();
    let s = r
        .shell_export
        .replace_all(&s, format!("${{1}}{REDACTED_SECRET}").as_str())
        .into_owned();
    let s = r
        .identified_by
        .replace_all(&s, format!("${{1}}{REDACTED_SECRET}").as_str())
        .into_owned();
    let s = r
        .oracle_conn
        .replace_all(&s, format!("${{1}}/{REDACTED_SECRET}${{3}}").as_str())
        .into_owned();
    r.kv_plain
        .replace_all(&s, format!("${{1}}{REDACTED_SECRET}").as_str())
        .into_owned()
}
