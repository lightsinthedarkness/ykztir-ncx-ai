use regex::{Captures, Regex};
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
                bearer: Regex::new(r"(?i)(Authorization\s*:\s*Bearer\s+)(\S+)").ok()?,
                // Disallow self-closing `<Password/>` and support optional XML namespace prefix (`<ns:Password>`).
                xml_elem: Regex::new(
                    r#"(?is)(<(?:[a-z0-9_-]+:)?Password(?:\s+(?:[^>"']|"[^"]*"|'[^']*')*[^/>])?>)(.*?)(</(?:[a-z0-9_-]+:)?Password>)"#,
                )
                .ok()?,
                // Supports `password="..."`, `db_password="..."`, `keyStorePassword="..."`
                xml_attr: Regex::new(
                    r#"(?i)((?:[a-z0-9_.-]*)(?:password|passwd|pwd)\s*=\s*)(["'])([^"']*)(["'])"#,
                )
                .ok()?,
                // Supports `-storepass val`, `-storepass=val`, `-keypass val`, `--password 'val'`
                cli_flag: Regex::new(
                    r#"(?i)(-(?:storepass|keypass|-?password)(?:\s+|=))(?:'([^']*)'|"([^"]*)"|(\S+))"#,
                )
                .ok()?,
                shell_export: Regex::new(
                    r#"(?i)(\bexport\s+[A-Z0-9_]*(?:PASS|PASSWORD|SECRET|TOKEN|KEY)[A-Z0-9_]*\s*=\s*)(?:"([^"]*)"|'([^']*)'|(\S+))"#,
                )
                .ok()?,
                identified_by: Regex::new(
                    r#"(?i)(\bIDENTIFIED\s+BY\s+)(?:"([^"]*)"|'([^']*)'|([^\s;]+))"#,
                )
                .ok()?,
                // Avoid matching HTTP/HTTPS URLs (`https://host/user@domain`) by requiring start/whitespace/delimiter before user/pass@tns.
                oracle_conn: Regex::new(
                    r#"(?i)(^|[\s"'(=;])((?:jdbc:[a-z0-9:]+:)?[a-z][a-z0-9_.$#-]*)/([^\s/@;'"()]+)(@[a-z0-9_./:()-]+)"#,
                )
                .ok()?,
                // Matches `password=`, `db_password=`, `-Djavax.net.ssl.keyStorePassword=`
                kv_plain: Regex::new(
                    r#"(?i)((?:[a-z0-9_.-]*)(?:password|passwd|pwd)\s*=\s*)([^\s"';&]+)"#,
                )
                .ok()?,
            })
        })
        .as_ref()
}

fn captured_value<'a>(caps: &'a Captures<'a>, indices: &[usize]) -> &'a str {
    for &idx in indices {
        if let Some(m) = caps.get(idx) {
            return m.as_str();
        }
    }
    ""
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
        .replace_all(&s, |caps: &Captures<'_>| {
            let val = caps.get(2).map(|m| m.as_str()).unwrap_or("");
            if val == REDACTED_SECRET {
                caps[0].to_string()
            } else {
                format!("{}{REDACTED_SECRET}", &caps[1])
            }
        })
        .into_owned();

    let s = r
        .xml_elem
        .replace_all(&s, |caps: &Captures<'_>| {
            let inner = caps.get(2).map(|m| m.as_str()).unwrap_or("");
            if inner == REDACTED_SECRET {
                caps[0].to_string()
            } else {
                format!("{}{REDACTED_SECRET}{}", &caps[1], &caps[3])
            }
        })
        .into_owned();

    let s = r
        .xml_attr
        .replace_all(&s, |caps: &Captures<'_>| {
            let val = caps.get(3).map(|m| m.as_str()).unwrap_or("");
            if val == REDACTED_SECRET {
                caps[0].to_string()
            } else {
                format!("{}{}{REDACTED_SECRET}{}", &caps[1], &caps[2], &caps[4])
            }
        })
        .into_owned();

    let s = r
        .cli_flag
        .replace_all(&s, |caps: &Captures<'_>| {
            let val = captured_value(caps, &[2, 3, 4]);
            if val == REDACTED_SECRET {
                caps[0].to_string()
            } else {
                format!("{}{REDACTED_SECRET}", &caps[1])
            }
        })
        .into_owned();

    let s = r
        .shell_export
        .replace_all(&s, |caps: &Captures<'_>| {
            let val = captured_value(caps, &[2, 3, 4]);
            if val == REDACTED_SECRET {
                caps[0].to_string()
            } else {
                format!("{}{REDACTED_SECRET}", &caps[1])
            }
        })
        .into_owned();

    let s = r
        .identified_by
        .replace_all(&s, |caps: &Captures<'_>| {
            let val = captured_value(caps, &[2, 3, 4]);
            if val == REDACTED_SECRET {
                caps[0].to_string()
            } else {
                format!("{}{REDACTED_SECRET}", &caps[1])
            }
        })
        .into_owned();

    let s = r
        .oracle_conn
        .replace_all(&s, |caps: &Captures<'_>| {
            let lead = &caps[1];
            let user = &caps[2];
            let pass = &caps[3];
            let tns = &caps[4];
            if pass == REDACTED_SECRET
                || user.eq_ignore_ascii_case("http")
                || user.eq_ignore_ascii_case("https")
            {
                caps[0].to_string()
            } else {
                format!("{lead}{user}/{REDACTED_SECRET}{tns}")
            }
        })
        .into_owned();

    r.kv_plain
        .replace_all(&s, |caps: &Captures<'_>| {
            let val = caps.get(2).map(|m| m.as_str()).unwrap_or("");
            if val == REDACTED_SECRET {
                caps[0].to_string()
            } else {
                format!("{}{REDACTED_SECRET}", &caps[1])
            }
        })
        .into_owned()
}
