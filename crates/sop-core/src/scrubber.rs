use regex::{Captures, Regex};
use std::sync::OnceLock;

pub const REDACTED_SECRET: &str = "<REDACTED_SECRET>";
pub const REDACTED_NIK: &str = "<REDACTED_NIK>";
pub const REDACTED_PHONE: &str = "<REDACTED_PHONE>";
pub const REDACTED_EMAIL: &str = "<REDACTED_EMAIL>";

struct ScrubberRules {
    pem: Regex,
    bearer: Regex,
    auth_header: Regex,
    xml_elem: Regex,
    xml_attr: Regex,
    cli_flag: Regex,
    srvrmgr_pass: Regex,
    curl_user: Regex,
    uri_cred: Regex,
    shell_export: Regex,
    identified_by: Regex,
    oracle_conn: Regex,
    colon_secret: Regex,
    kv_plain: Regex,
    id_nik: Regex,
    id_phone: Regex,
    email: Regex,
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
                auth_header: Regex::new(
                    r"(?i)((?:Authorization\s*:\s*(?:Basic|Token|ApiKey)\s+)|(?:(?:x-api-key|api-key|x-auth-token)\s*:\s*))(\S+)",
                )
                .ok()?,
                // Disallow self-closing `<Password/>` and support optional XML namespace prefix (`<ns:Password>`).
                xml_elem: Regex::new(
                    r#"(?is)(<(?:[a-z0-9_-]+:)?Password(?:\s+(?:[^>"']|"[^"]*"|'[^']*')*[^/>])?>)(.*?)(</(?:[a-z0-9_-]+:)?Password>)"#,
                )
                .ok()?,
                // Supports `password="..."`, `db_password="..."`, `api_key="..."`, `client_secret="..."`, `access_token="..."`
                xml_attr: Regex::new(
                    r#"(?i)((?:[a-z0-9_.-]*)(?:password|passwd|pwd|secret|api_?key|access_?token|refresh_?token|auth_?token|private_?key|passphrase)\s*=\s*)(["'])([^"']*)(["'])"#,
                )
                .ok()?,
                // Supports `-storepass val`, `-srcstorepass val`, `-deststorepass val`, `-keypass val`, `--password 'val'`
                cli_flag: Regex::new(
                    r#"(?i)(-(?:(?:src|dest)?(?:storepass|keypass)|-?password)(?:\s+|=))(?:'([^']*)'|"([^"]*)"|(\S+))"#,
                )
                .ok()?,
                // Siebel 16 `srvrmgr /g gw /e ent /u SADMIN /p <PASS>` (or continuation line `/u SADMIN /p <PASS>`)
                srvrmgr_pass: Regex::new(
                    r#"(?i)((?:\bsrvrmgr\b[^\n]*?|/u\s+\S+[^\n]*?)\s/p\s+)(?:'([^']*)'|"([^"]*)"|(\S+))"#,
                )
                .ok()?,
                // `curl -u user:pass` / `curl --user "user:pass with spaces"` / `curl -u 'user:pass'`
                curl_user: Regex::new(
                    r#"(?i)(\bcurl\b[^\n]*?\s(?:-u|--user)(?:\s+|=))(?:"([^":\s]+):([^"]*)"|'([^':\s]+):([^']*)'|([^:\s"']+):([^\s"']+))"#,
                )
                .ok()?,
                // RFC 3986 URI embedded credentials (`postgres://user:pass@host`, `https://user:pass@host`)
                uri_cred: Regex::new(r"(?i)([a-z][a-z0-9+.-]*://[^/\s:@]+:)([^/\s@]+)(@)")
                    .ok()?,
                shell_export: Regex::new(
                    r#"(?i)(\bexport\s+[A-Z0-9_]*(?:PASS|PASSWORD|SECRET|TOKEN|KEY)[A-Z0-9_]*\s*=\s*)(?:"([^"]*)"|'([^']*)'|(\S+))"#,
                )
                .ok()?,
                identified_by: Regex::new(
                    r#"(?i)(\bIDENTIFIED\s+BY\s+(?:VALUES\s+)?)(?:"([^"]*)"|'([^']*)'|([^\s;]+))"#,
                )
                .ok()?,
                // Avoid matching HTTP/HTTPS URLs (`https://host/user@domain`) by requiring start/whitespace/delimiter before user/pass@tns.
                oracle_conn: Regex::new(
                    r#"(?i)(^|[\s"'(=;])((?:jdbc:[a-z0-9:]+:)?[a-z][a-z0-9_.$#-]*)/([^\s/@;'"()]+)(@[a-z0-9_./:()-]+)"#,
                )
                .ok()?,
                // JSON & YAML colon-delimited secrets (`"password": "..."`, `jwt_secret: ...`, `"secret": "..."`, `api_key: ...`)
                colon_secret: Regex::new(
                    r#"(?i)(["']?[a-z0-9_.-]*(?:password|passwd|pwd|secret|api_?key|access_?token|refresh_?token|private_?key|passphrase)["']?\s*:\s*)(?:"([^"]*)"|'([^']*)'|([^\s,"'{}\[\]]+))"#,
                )
                .ok()?,
                // Matches `password=`, `db_password=`, `API_KEY=`, `TRIAGE_JWT_SECRET=`, `access_token=`, `-Djavax.net.ssl.keyStorePassword=`
                kv_plain: Regex::new(
                    r#"(?i)((?:[a-z0-9_.-]*)(?:password|passwd|pwd|secret|api_?key|access_?token|refresh_?token|auth_?token|private_?key|passphrase)\s*=\s*)([^\s"';&]+)"#,
                )
                .ok()?,
                // Indonesian NIK (16 digits) strictly anchored to NIK/KTP context (including quoted JSON/YAML)
                // to avoid false positives on hashes/order IDs.
                id_nik: Regex::new(
                    r#"(?i)(["']?\b(?:no\.?\s*|nomor\s+)?(?:nik|ktp)["']?\s*(?:[:=]\s*["']?|\s+["']?))(\d{16})\b"#,
                )
                .ok()?,
                // Indonesian mobile phone numbers (+628..., 628..., 08..., with optional spaces/hyphens)
                // bounded so order numbers/timestamps are untouched.
                id_phone: Regex::new(r#"(^|[\s:=(,"'/])((?:\+62|62|0)[ -]?8\d{2,3}[ -]?\d{3,4}[ -]?\d{3,5})\b"#)
                    .ok()?,
                // Customer/personal email addresses (skips synthetic example.internal placeholder).
                email: Regex::new(r"\b[A-Za-z0-9._%+-]+@([A-Za-z0-9.-]+\.[A-Za-z]{2,})\b").ok()?,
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
        .auth_header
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
        .srvrmgr_pass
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
        .curl_user
        .replace_all(&s, |caps: &Captures<'_>| {
            let prefix = &caps[1];
            if let (Some(u), Some(p)) = (caps.get(2), caps.get(3)) {
                if p.as_str() == REDACTED_SECRET {
                    caps[0].to_string()
                } else {
                    format!("{prefix}\"{}:{REDACTED_SECRET}\"", u.as_str())
                }
            } else if let (Some(u), Some(p)) = (caps.get(4), caps.get(5)) {
                if p.as_str() == REDACTED_SECRET {
                    caps[0].to_string()
                } else {
                    format!("{prefix}'{}:{REDACTED_SECRET}'", u.as_str())
                }
            } else if let (Some(u), Some(p)) = (caps.get(6), caps.get(7)) {
                if p.as_str() == REDACTED_SECRET {
                    caps[0].to_string()
                } else {
                    format!("{prefix}{}:{REDACTED_SECRET}", u.as_str())
                }
            } else {
                caps[0].to_string()
            }
        })
        .into_owned();

    let s = r
        .uri_cred
        .replace_all(&s, |caps: &Captures<'_>| {
            let val = caps.get(2).map(|m| m.as_str()).unwrap_or("");
            if val == REDACTED_SECRET {
                caps[0].to_string()
            } else {
                format!("{}{REDACTED_SECRET}{}", &caps[1], &caps[3])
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

    let s = r
        .colon_secret
        .replace_all(&s, |caps: &Captures<'_>| {
            let val = captured_value(caps, &[2, 3, 4]);
            if val == REDACTED_SECRET || val.is_empty() {
                caps[0].to_string()
            } else if caps.get(2).is_some() {
                format!("{}\"{REDACTED_SECRET}\"", &caps[1])
            } else if caps.get(3).is_some() {
                format!("{}'{REDACTED_SECRET}'", &caps[1])
            } else {
                format!("{}{REDACTED_SECRET}", &caps[1])
            }
        })
        .into_owned();

    let s = r
        .kv_plain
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
        .id_nik
        .replace_all(&s, |caps: &Captures<'_>| {
            format!("{}{REDACTED_NIK}", &caps[1])
        })
        .into_owned();

    let s = r
        .id_phone
        .replace_all(&s, |caps: &Captures<'_>| {
            format!("{}{REDACTED_PHONE}", &caps[1])
        })
        .into_owned();

    r.email
        .replace_all(&s, |caps: &Captures<'_>| {
            let domain = caps.get(1).map(|m| m.as_str()).unwrap_or("");
            if domain.eq_ignore_ascii_case("example.internal") {
                caps[0].to_string()
            } else {
                REDACTED_EMAIL.to_string()
            }
        })
        .into_owned()
}
