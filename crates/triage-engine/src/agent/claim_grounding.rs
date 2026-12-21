//! Deterministic claim extraction and grounding (ADR-004). All byte offsets
//! are half-open and local to one source. Never concatenate evidence sources.
use std::collections::BTreeSet;
use std::rc::Rc;

use sop_core::scrub_secrets;

use super::verifier::{ClaimGroundingResult, ClaimViolationKind};
use super::PromptChunk;
use crate::state::Citation;

type Terms = BTreeSet<String>;
type ClauseId = usize;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ClaimSpan {
    start: usize,
    end: usize,
}

#[derive(Debug, PartialEq, Eq)]
struct TypedClaim {
    span: ClaimSpan,
    source_id: usize,
    clause_id: ClauseId,
    targets: Rc<Terms>,
    kind: ClaimKind,
}

#[derive(Debug, PartialEq, Eq)]
enum ClaimKind {
    DomainTerms(Terms),
    ActionPolarity {
        action: &'static str,
        prohibited: bool,
    },
    QuantityUnit {
        canonical_value: String,
        unit: Option<&'static str>,
        scope: QuantityScope,
    },
    DocumentVersion(u32),
    CliFlagArg {
        flag: String,
        arg: Option<String>,
    },
    TechnicalIdentifier(String),
    OrderedStep {
        ordinal: usize,
        terms: Terms,
    },
    Prerequisite {
        required: bool,
        acknowledged: bool,
        bypassed: bool,
    },
    ExecutionAssertion {
        actor: Option<String>,
        predicate_role: ExecutionPredicateRole,
        has_target: bool,
        negated: bool,
    },
}

use ClaimKind::*;

const REPAIR_OVERLAP_STOPWORDS: &[&str] = &[
    "yang", "untuk", "dengan", "adalah", "pada", "dari", "dalam", "atau", "akan", "bisa", "dapat",
    "sudah", "belum", "telah", "jika", "kalau", "harus", "perlu", "oleh", "tidak", "bukan",
    "jangan", "tanpa", "hanya", "juga", "sebagai", "seperti", "tersebut", "saya", "kami", "anda",
    "mereka", "silakan", "mohon", "tolong", "this", "that", "with", "from", "have", "will", "into",
    "only", "must", "true", "false", "none", "null",
];

fn tokenize_domain_terms(text: &str) -> Terms {
    text.split(|c: char| !c.is_alphanumeric() && c != '_' && c != '-')
        .map(str::to_ascii_lowercase)
        .filter(|t| t.len() >= 4 && !REPAIR_OVERLAP_STOPWORDS.contains(&t.as_str()))
        .collect()
}

const ALLOWED_FILE_EXTENSIONS: &[&str] = &[
    "conf", "jks", "docx", "pdf", "md", "json", "log", "sql", "xml", "yml", "yaml", "txt", "csv",
    "xlsx", "jpg", "png", "pem", "key", "crt", "sh", "ps1", "mjs", "ts", "js", "rs", "toml",
    "lock", "ini", "cfg", "env",
];

fn is_unit_or_compact_quantity(stem: &str) -> bool {
    if canonical_unit(stem).is_some() {
        return true;
    }
    if let Some(alpha_pos) = stem.find(|c: char| c.is_ascii_alphabetic()) {
        if alpha_pos > 0 {
            let (num_part, unit_part) = stem.split_at(alpha_pos);
            if parse_decimal_number(num_part).is_some() && canonical_unit(unit_part).is_some() {
                return true;
            }
        }
    }
    false
}

const QUALIFIERS: &[&str] = &[
    "maksimal",
    "minimal",
    "maksimum",
    "minimum",
    "max",
    "min",
    "koneksi",
    "sebesar",
    "paling",
    "lama",
    "lambat",
    "cepat",
    "sekitar",
    "kira",
    "kira-kira",
    "lebih",
    "kurang",
    "sedikit",
    "banyak",
    "atas",
    "bawah",
    "tahap",
    "awal",
    "akhir",
];

const NUMBER_MARKERS: &[&str] = &["langkah", "step", "versi", "version", "bab", "poin"];
const QUANTIFIERS: &[&str] = &[
    "semua",
    "seluruh",
    "setiap",
    "tiap",
    "para",
    "beberapa",
    "masing-masing",
    "tiap-tiap",
    "semuanya",
    "keseluruhan",
];
const ATTRIBUTES: &[&str] = &["timeout", "retry", "port", "jeda", "latency", "durasi"];

fn is_qualifier(word: &str) -> bool {
    QUALIFIERS.contains(&word) || NUMBER_MARKERS.contains(&word) || QUANTIFIERS.contains(&word)
}

const QUANTITY_PREDICATES: &[&str] = &[
    "butuh",
    "membutuhkan",
    "memerlukan",
    "pakai",
    "memakai",
    "wajib",
    "harus",
    "perlu",
    "menggunakan",
    "punya",
    "memiliki",
    "dapat",
];

fn is_subject_modifier(word: &str) -> bool {
    matches!(
        word,
        "tetap"
            | "masih"
            | "juga"
            | "hanya"
            | "sekarang"
            | "selalu"
            | "biasanya"
            | "otomatis"
            | "default"
            | "umumnya"
            | "kini"
            | "saat"
            | "ini"
    )
}

fn is_filename_extension_dot(text: &str, dot_idx: usize) -> bool {
    let after = &text[dot_idx + 1..];
    let Some(next_ch) = after.chars().next() else {
        return false;
    };
    if !next_ch.is_alphabetic() && next_ch != '_' {
        return false;
    }
    let right_tok = after
        .split(|c: char| !c.is_alphanumeric() && c != '_')
        .next()
        .unwrap_or("");
    if !ALLOWED_FILE_EXTENSIONS.contains(&right_tok.to_ascii_lowercase().as_str()) {
        return false;
    }
    let left_stem = text[..dot_idx]
        .rsplit(|c: char| !c.is_alphanumeric() && c != '_' && c != '-')
        .next()
        .unwrap_or("");
    let has_valid_stem = !left_stem.is_empty()
        && left_stem.chars().any(|c| c.is_alphanumeric())
        && !left_stem.ends_with('-');
    if !has_valid_stem {
        return false;
    }
    // Measurement units and compact number+unit quantities (e.g. `10 detik.SQL`, `10detik.SQL`)
    // are never filename stems.
    if is_unit_or_compact_quantity(left_stem) {
        return false;
    }

    // An extension can introduce a new sentence after a target, but
    // capitalization is never evidence for or against a file name.
    let before = &text[..dot_idx - left_stem.len()];
    let target_position = before
        .split_whitespace()
        .next_back()
        .is_some_and(|w| TARGET_PREPOSITIONS.contains(&w.to_ascii_lowercase().as_str()));
    let mut following = after[right_tok.len()..]
        .split(['.', '!', '?', ';', '\n', ','])
        .next()
        .unwrap_or_default()
        .split_whitespace();
    // A measurement after a filename is not a subject + predicate.
    // Keep numeric predicates for real subjects ("gateway.SQL database 20 detik").
    let new_clause = following.next().is_some_and(|w| {
        let subject = w.to_ascii_lowercase();
        subject.starts_with(char::is_alphabetic)
            && !PROSE_CONNECTORS.contains(&subject.as_str())
            && !is_qualifier(&subject)
            && canonical_unit(&subject).is_none()
    }) && following
        .take(3)
        .map(str::to_ascii_lowercase)
        .find(|w| !is_subject_modifier(w))
        .is_some_and(|predicate| {
            if canonical_unit(&predicate).is_some() || is_qualifier(&predicate) {
                return false;
            }
            predicate.starts_with("me")
                || predicate.starts_with("di")
                || predicate.starts_with("ber")
                || predicate.starts_with("ter")
                || numeric_token(&predicate).is_some()
                || QUANTITY_PREDICATES.contains(&predicate.as_str())
                || matches!(predicate.as_str(), "adalah" | "uses" | "has" | "is")
        });
    !(target_position && new_clause)
}

/// Returns `true` when the `.` at `dot_idx` is part of a decimal/IP/version (`v2.1`), an
/// allow-listed filename extension with a filename-like stem, or a numbered list marker (`1. `)
/// rather than a sentence terminator.
pub(super) fn is_non_terminating_dot(text: &str, dot_idx: usize) -> bool {
    let after = &text[dot_idx + 1..];
    if let Some(next_ch) = after.chars().next() {
        if next_ch.is_ascii_digit() {
            return true;
        }
        if next_ch.is_alphabetic() || next_ch == '_' {
            return is_filename_extension_dot(text, dot_idx);
        }
    }
    // Check numbered list marker like `1. ` or `2. ` when followed by text.
    let before = &text[..dot_idx];
    let left_tok = before
        .rsplit(|c: char| c.is_whitespace())
        .next()
        .unwrap_or("");
    if !left_tok.is_empty()
        && left_tok.chars().all(|c| c.is_ascii_digit())
        && left_tok.parse::<u32>().is_ok_and(|n| (1..=20).contains(&n))
        && !after.trim().is_empty()
    {
        let prefix = before[..before.len() - left_tok.len()].trim_end();
        if prefix.is_empty()
            || prefix.ends_with('\n')
            || prefix.ends_with('.')
            || prefix.ends_with(':')
            || prefix.ends_with(';')
            || prefix.ends_with('(')
        {
            return true;
        }
    }
    false
}

fn canonical_unit(raw: &str) -> Option<&'static str> {
    let clean = raw
        .trim_matches(|c: char| !c.is_alphanumeric() && c != '%')
        .to_ascii_lowercase();
    match clean.as_str() {
        "detik" | "sec" | "secs" | "second" | "seconds" | "s" => Some("sec"),
        "menit" | "min" | "mins" | "minute" | "minutes" | "m" => Some("min"),
        "jam" | "hour" | "hours" | "h" => Some("hour"),
        "hari" | "day" | "days" => Some("day"),
        "ms" | "milidetik" | "millisecond" | "milliseconds" => Some("ms"),
        "kali" | "x" => Some("times"),
        "%" | "persen" | "percent" => Some("pct"),
        "kb" => Some("kb"),
        "mb" => Some("mb"),
        "gb" => Some("gb"),
        "tb" => Some("tb"),
        "byte" | "bytes" => Some("bytes"),
        _ => None,
    }
}

fn is_list_marker(raw: &str) -> bool {
    let trimmed = raw.trim();
    if let Some(num_part) = trimmed
        .strip_suffix('.')
        .or_else(|| trimmed.strip_suffix(')'))
    {
        if !num_part.is_empty() && num_part.chars().all(|c| c.is_ascii_digit()) {
            if let Ok(n) = num_part.parse::<u32>() {
                return (1..=20).contains(&n);
            }
        }
    }
    false
}

fn parse_decimal_number(raw: &str) -> Option<String> {
    if raw.is_empty() {
        return None;
    }
    let (negative, body) = if let Some(rest) = raw.strip_prefix('-') {
        (true, rest)
    } else if let Some(rest) = raw.strip_prefix('+') {
        (false, rest)
    } else {
        (false, raw)
    };
    if body.is_empty() {
        return None;
    }
    let mut sep_pos = None;
    for (idx, ch) in body.char_indices() {
        if ch.is_ascii_digit() {
            continue;
        }
        if (ch == '.' || ch == ',') && sep_pos.is_none() {
            sep_pos = Some(idx);
            continue;
        }
        return None;
    }
    let (int_part, frac_part) = if let Some(pos) = sep_pos {
        let i = &body[..pos];
        let f = &body[pos + 1..];
        if i.is_empty() || f.is_empty() {
            return None;
        }
        (i, f)
    } else {
        (body, "")
    };
    let int_trimmed = int_part.trim_start_matches('0');
    let int_norm = if int_trimmed.is_empty() {
        "0"
    } else {
        int_trimmed
    };
    let frac_norm = frac_part.trim_end_matches('0');
    let magnitude = if frac_norm.is_empty() {
        int_norm.to_string()
    } else {
        format!("{int_norm}.{frac_norm}")
    };
    if magnitude == "0" {
        Some("0".to_string())
    } else if negative {
        Some(format!("-{magnitude}"))
    } else {
        Some(magnitude)
    }
}

fn normalize_unicode_minus(raw: &str) -> std::borrow::Cow<'_, str> {
    if raw.contains(['\u{2212}', '\u{FE63}', '\u{FF0D}']) {
        std::borrow::Cow::Owned(raw.replace(['\u{2212}', '\u{FE63}', '\u{FF0D}'], "-"))
    } else {
        std::borrow::Cow::Borrowed(raw)
    }
}

fn looks_like_numeric_candidate(cleaned: &str) -> bool {
    let mut chars = cleaned.chars();
    match chars.next() {
        Some(c) if c.is_ascii_digit() => true,
        Some('-' | '+') => chars.next().is_some_and(|c| c.is_ascii_digit()),
        _ => false,
    }
}

fn trim_numeric_candidate(raw: &str) -> &str {
    let trimmed = raw
        .trim_end_matches(|c: char| !c.is_ascii_alphanumeric() && c != '%')
        .trim_start_matches(|c: char| {
            !c.is_ascii_alphanumeric() && c != '%' && c != '-' && c != '+'
        });
    if let Some(rest) = trimmed
        .strip_prefix('-')
        .or_else(|| trimmed.strip_prefix('+'))
    {
        if rest.chars().next().is_some_and(|c| c.is_ascii_digit()) {
            return trimmed;
        }
        return rest.trim_start_matches(|c: char| !c.is_ascii_alphanumeric() && c != '%');
    }
    trimmed
}

fn extract_assigned_value(raw: &str) -> Option<&str> {
    if let Some((_, rhs)) = raw.rsplit_once('=') {
        if !rhs.is_empty() {
            return Some(rhs);
        }
    }
    if let Some((lhs, rhs)) = raw.split_once(':') {
        if !rhs.is_empty() && lhs.chars().any(|c| c.is_ascii_alphabetic()) {
            return Some(rhs);
        }
    }
    None
}

const PROSE_CONNECTORS: &[&str] = &[
    "dan",
    "atau",
    "pada",
    "di",
    "ke",
    "dari",
    "untuk",
    "secara",
    "sesuai",
    "dengan",
    "lalu",
    "kemudian",
    "setelah",
    "sebelum",
    "selama",
    "hingga",
    "sampai",
    "sejak",
    "dalam",
    "and",
    "or",
    "for",
    "with",
    "on",
    "in",
    "to",
    "yang",
    "ketika",
    "saat",
    "jika",
    "bila",
    "apabila",
    "karena",
    "agar",
    "supaya",
    "sehingga",
    "that",
    "which",
    "when",
    "where",
    "if",
    "sedangkan",
    "serta",
];

const TARGET_PREPOSITIONS: &[&str] = &["untuk", "pada", "di", "ke"];

const KNOWN_COMPONENTS: &[&str] = &[
    "gateway",
    "database",
    "siebel",
    "ohs",
    "weblogic",
    "osb",
    "oracle",
    "eai",
    "enterprise",
    "webserver",
    "apache",
    "nginx",
    "redis",
    "qdrant",
    "postgres",
    "keystore",
    "truststore",
    "wallet",
    "srvrmgr",
    "opmnctl",
    "keytool",
];

const ROLE_NOUNS: &[&str] = &[
    "komponen",
    "component",
    "layanan",
    "service",
    "server",
    "modul",
    "module",
    "tabel",
    "table",
    "instance",
    "daemon",
    "cluster",
];

fn extract_target_components(text: &str) -> Terms {
    let mut components = Terms::new();
    let words: Vec<String> = text
        .split(|c: char| !c.is_alphanumeric() && c != '_' && c != '-')
        .filter(|s| !s.is_empty())
        .map(str::to_ascii_lowercase)
        .collect();
    for (idx, w) in words.iter().enumerate() {
        if KNOWN_COMPONENTS.contains(&w.as_str()) {
            components.insert(w.clone());
        }
        if ROLE_NOUNS.contains(&w.as_str()) {
            if let Some(next) = words.get(idx + 1) {
                if next.len() >= 3
                    && !next.chars().all(|ch| ch.is_ascii_digit())
                    && !ATTRIBUTES.contains(&next.as_str())
                    && !REPAIR_OVERLAP_STOPWORDS.contains(&next.as_str())
                    && !ROLE_NOUNS.contains(&next.as_str())
                    && !QUANTIFIERS.contains(&next.as_str())
                    && !is_subject_modifier(next)
                    && !QUANTITY_PREDICATES.contains(&next.as_str())
                {
                    components.insert(next.clone());
                }
            }
        }
    }
    components
}

#[derive(Debug)]
enum NumericToken {
    SignedDecimal(String, Option<&'static str>),
    UnsupportedRawNumeric(String),
}

fn numeric_token(value: &str) -> Option<NumericToken> {
    let normalized = normalize_unicode_minus(value);
    let cleaned = trim_numeric_candidate(&normalized);
    if !looks_like_numeric_candidate(cleaned) {
        return None;
    }
    let split = cleaned
        .find(|ch: char| ch.is_ascii_alphabetic() || ch == '%')
        .unwrap_or(cleaned.len());
    let (number, suffix) = cleaned.split_at(split);
    let unit = canonical_unit(suffix);
    if suffix.is_empty() || unit.is_some() {
        if let Some(value) = parse_decimal_number(number) {
            return Some(NumericToken::SignedDecimal(value, unit));
        }
    }
    Some(NumericToken::UnsupportedRawNumeric(format!(
        "raw:{}",
        cleaned.to_ascii_lowercase()
    )))
}

struct LexToken<'a> {
    span: ClaimSpan,
    raw: &'a str,
    numeric: Option<NumericToken>,
}

impl LexToken<'_> {
    fn word(&self) -> &str {
        self.raw
            .trim_matches([',', '.', ';', ')', '(', '`', '"', '\''])
    }
}

// Keep dotted subjects together without changing filename or execution
// boundaries. A quantity predicate disambiguates an unnumbered host.
fn hostname_dot(stem: &str, after: &str) -> bool {
    if !stem.starts_with(char::is_alphabetic)
        || !after.starts_with(char::is_alphabetic)
        || is_unit_or_compact_quantity(stem)
    {
        return false;
    }
    let mut words = after.split_whitespace();
    let domain = words.next().unwrap_or_default().to_ascii_lowercase();
    if ATTRIBUTES.contains(&domain.as_str())
        || ALLOWED_FILE_EXTENSIONS.contains(&domain.as_str())
        || !domain
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '.'))
    {
        return false;
    }
    stem.contains(|c: char| c.is_ascii_digit())
        || words.next().is_some_and(|next| {
            let word = next.to_ascii_lowercase();
            QUANTITY_PREDICATES.contains(&word.as_str()) || ATTRIBUTES.contains(&word.as_str())
        })
}

// Keep unary signs attached to their value before treating whitespace as
// a delimiter. A comma inside a decimal is not a coordination boundary.
fn lex(text: &str) -> Vec<LexToken<'_>> {
    let mut tokens: Vec<LexToken<'_>> = Vec::new();
    let mut start = 0;
    let mut have_value = false;
    for (idx, ch) in text.char_indices().chain([(text.len(), ' ')]) {
        let comma = ch == ','
            && !(idx > 0
                && text.as_bytes()[idx - 1].is_ascii_digit()
                && text.as_bytes().get(idx + 1).is_some_and(u8::is_ascii_digit));
        let boundary = matches!(ch, '\n' | '!' | '?' | ';')
            || (ch == '.'
                && !is_non_terminating_dot(text, idx)
                // After a value, "untuk gateway.Billing butuh ..." starts a new clause.
                && (have_value || !hostname_dot(&text[start..idx], &text[idx + 1..])));
        if !boundary && !comma && !ch.is_whitespace() {
            continue;
        }
        if start < idx {
            let raw = &text[start..idx];
            let value = extract_assigned_value(raw).unwrap_or(raw);
            let sign = value
                .trim_end()
                .trim_start_matches(['(', '[', '`', '\'', '"']);
            if !boundary
                && !comma
                && matches!(sign, "-" | "+" | "−" | "﹣" | "－")
                // A detached line-initial dash or plus is a list bullet.
                && (sign.len() < raw.trim_end().len() || tokens.last().is_some_and(|prev| {
                    !sentence_break(prev) && !is_list_marker(prev.raw)
                        && (prev.raw.ends_with(['=', ':']) || prev.raw.contains(char::is_alphabetic))
                }))
                && text[idx..]
                    .trim_start_matches(|c: char| c != '\n' && c.is_whitespace())
                    .starts_with(|c: char| c.is_ascii_digit())
            {
                continue;
            }
            let numeric = if value.contains(char::is_whitespace) {
                numeric_token(&value.split_whitespace().collect::<String>())
            } else {
                numeric_token(value)
            };
            tokens.push(LexToken {
                span: ClaimSpan { start, end: idx },
                raw,
                numeric,
            });
            if have_value {
                have_value = separator_strength(raw).is_none();
            } else {
                have_value =
                    quantity_token(&tokens, tokens.len() - 1).is_some() && !is_list_marker(raw);
            }
        }
        if boundary || comma {
            have_value = false;
            tokens.push(LexToken {
                span: ClaimSpan {
                    start: idx,
                    end: idx + 1,
                },
                raw: &text[idx..idx + 1],
                numeric: None,
            });
        }
        start = idx + ch.len_utf8();
    }
    tokens
}

fn sentence_break(tok: &LexToken<'_>) -> bool {
    matches!(tok.raw, "." | "!" | "?" | ";" | "\n")
}

fn quantity_token<'a>(tokens: &'a [LexToken<'_>], idx: usize) -> Option<&'a NumericToken> {
    let token = &tokens[idx];
    let number = token.numeric.as_ref()?;
    if idx == 0 && tokens.len() > 1 && is_list_marker(token.raw) {
        return None;
    }
    if idx > 0 && NUMBER_MARKERS.contains(&tokens[idx - 1].word().to_ascii_lowercase().as_str()) {
        return None;
    }
    Some(number)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum QuantityScope {
    Named,
    Global,
    // A phrase like "untuk semua komponen" names no specific target.
    // It cannot generalize a single named component's value.
    Generic,
    Unbound,
}

struct QuantityTargets {
    names: Rc<Terms>,
    scope: QuantityScope,
}

// Component names are open-ended. Recognize a name in the target slot
// on either side of a quantity, even when it is absent from the glossary.
fn quantity_targets(tokens: &[LexToken<'_>], components: &Rc<Terms>) -> QuantityTargets {
    // Match whole verbs. Prefixes such as me-, di- and ter- also begin
    // valid component names (media, directory, terminal).
    const VERBS: &[&str] = &[
        "atur",
        "set",
        "lakukan",
        "cek",
        "periksa",
        "pastikan",
        "gunakan",
        "hindari",
        "tunggu",
        "mengatur",
        "melakukan",
        "memastikan",
        "menghindari",
        "mencegah",
        "menunggu",
        "melebihi",
        "menjadi",
        "diatur",
        "ditetapkan",
        "digunakan",
        "berlaku",
        "terjadi",
    ];
    let mut targets = Rc::clone(components);
    let mut values = (0..tokens.len()).filter(|&idx| quantity_token(tokens, idx).is_some());
    let first_value = values.next();
    if first_value.is_none()
        && !tokens
            .iter()
            .any(|token| ATTRIBUTES.contains(&token.word().to_ascii_lowercase().as_str()))
    {
        return QuantityTargets {
            scope: if targets.is_empty() {
                QuantityScope::Global
            } else {
                QuantityScope::Named
            },
            names: targets,
        };
    }
    let words: Vec<_> = tokens
        .iter()
        .map(|token| {
            token
                .word()
                .split(['=', ':'])
                .next()
                .unwrap_or_default()
                .to_ascii_lowercase()
        })
        .collect();
    let separator = |idx: usize| {
        tokens[idx].raw == ","
            || matches!(words[idx].as_str(), "dan" | "atau" | "serta" | "and" | "or")
    };
    let modifier = |word: &str| {
        is_subject_modifier(word) || is_qualifier(word) || REPAIR_OVERLAP_STOPWORDS.contains(&word)
    };
    // Only the first non-modifier can be the predicate. Some predicates
    // ("harus", "perlu") are also overlap stopwords.
    let precedes_predicate = |idx: usize| {
        words[idx + 1..]
            .iter()
            .map(String::as_str)
            .find(|w| !w.is_empty() && (QUANTITY_PREDICATES.contains(w) || !modifier(w)))
            .is_some_and(|w| ATTRIBUTES.contains(&w) || QUANTITY_PREDICATES.contains(&w))
    };
    let mut unbound = Terms::new();
    // A unitless number can identify the subject of a later measurement.
    // quantity_token already excludes list markers and document versions.
    if let (Some(idx), Some(next)) = (first_value, values.next()) {
        let literal = words[idx].as_str();
        let attribute = idx.checked_sub(1).map(|i| words[i].as_str());
        if literal.starts_with(|c: char| c.is_ascii_digit())
            && literal.chars().all(|c| c.is_ascii_digit() || c == '.')
            && (precedes_predicate(idx) || (attribute == Some("port") && next == idx + 1))
        {
            let subject = match attribute {
                Some(attr) if ATTRIBUTES.contains(&attr) => format!("{attr} {literal}"),
                _ => literal.to_owned(),
            };
            unbound.insert(subject);
        }
    }
    // A component extracted from part of a literal (e.g. "gateway" from
    // "gateway.prod") must not override the complete subject.
    let mut literal_subject = !unbound.is_empty();
    // Keep adjacent names together only across list separators. A target
    // can anchor the list from the left ("untuk billing, portal") or a
    // predicate from the right ("billing, portal, dan api butuh ...").
    let mut list = Vec::<usize>::new();
    let mut joined = false;
    let mut subject_slot = true;
    let mut has_generic_role = false;
    for (idx, name) in words.iter().enumerate() {
        let word = name.as_str();
        if separator(idx) {
            joined = true;
            subject_slot = true;
            continue;
        }
        if !joined {
            list.clear();
        }
        joined = false;
        let before_first_value = first_value.is_none_or(|value| idx < value);
        let label = ROLE_NOUNS.contains(&word) || matches!(word, "aplikasi" | "tag");
        let valid_name = word.starts_with(char::is_alphabetic)
            && word
                .chars()
                .all(|c| c.is_alphanumeric() || matches!(c, '_' | '-'));
        if !valid_name
            || ATTRIBUTES.contains(&word)
            || QUANTITY_PREDICATES.contains(&word)
            || VERBS.contains(&word)
            || READ_VERBS.contains(&word)
            || label
            || PROSE_CONNECTORS.contains(&word)
            || modifier(word)
            || canonical_unit(word).is_some()
        {
            // A bare role or punctuated name still denotes a subject, even
            // when it cannot be added to the set of named targets.
            if before_first_value && (label || (!valid_name && word.contains(char::is_alphabetic)))
            {
                if label
                    && idx >= 2
                    && TARGET_PREPOSITIONS.contains(&words[idx - 2].as_str())
                    && QUANTIFIERS.contains(&words[idx - 1].as_str())
                {
                    has_generic_role = true;
                } else {
                    literal_subject |= !valid_name && precedes_predicate(idx);
                    unbound.insert(name.clone());
                }
            }
            subject_slot = label || (subject_slot && modifier(word));
            list.clear();
            continue;
        }
        let named = idx > 0 && {
            let prev = words[idx - 1].as_str();
            // After the value, a preposition can also introduce a prose
            // phrase. Only a standalone name or list member fills this slot.
            ATTRIBUTES.contains(&prev)
                || (TARGET_PREPOSITIONS.contains(&prev)
                    && (before_first_value || idx + 1 == words.len() || separator(idx + 1)))
        };
        let coordinated = list
            .last()
            .is_some_and(|&prev| targets.contains(&words[prev]));
        let before_value = idx + 1 < tokens.len()
            && quantity_token(tokens, idx + 1).is_some()
            && (idx == 0
                || tokens
                    .get(idx + 2)
                    .is_some_and(|unit| canonical_unit(unit.raw).is_some()));
        let has_predicate = before_first_value && precedes_predicate(idx);
        // An imperative may introduce a subject ("Pastikan billing juga
        // butuh ..."). Its plain object alone is not a component name.
        let after_verb = idx > 0 && VERBS.contains(&words[idx - 1].as_str());
        let subject = has_predicate && (subject_slot || after_verb);
        if (subject_slot && before_first_value) || has_predicate {
            unbound.insert(name.clone());
        }
        subject_slot = false;
        // Only infer earlier names for a clause-initial subject list.
        // "Cek log error, gateway butuh ..." does not target "error".
        if (subject || before_value) && list.first() == Some(&0) {
            Rc::make_mut(&mut targets).extend(list.iter().map(|&i| words[i].clone()));
        }
        if !components.contains(word)
            && (named || coordinated || before_value || subject || tokens[idx].numeric.is_some())
        {
            Rc::make_mut(&mut targets).insert(name.clone());
        }
        list.push(idx);
    }
    let scope = if !targets.is_empty() && !literal_subject {
        QuantityScope::Named
    } else if !unbound.is_empty() {
        unbound.extend(targets.iter().cloned());
        targets = Rc::new(unbound);
        QuantityScope::Unbound
    } else if has_generic_role {
        QuantityScope::Generic
    } else {
        QuantityScope::Global
    };
    QuantityTargets {
        names: targets,
        scope,
    }
}

fn separator_strength(raw: &str) -> Option<u8> {
    match raw.to_ascii_lowercase().as_str() {
        "lalu" | "kemudian" | "sedangkan" => Some(3),
        "," => Some(2),
        "dan" | "atau" | "serta" | "and" | "or" => Some(1),
        _ => None,
    }
}

// Split only when both arms supply a value. A single shared quantity
// retains all coordinated targets, regardless of their order.
fn subclauses(sentence: &[LexToken<'_>]) -> Vec<std::ops::Range<usize>> {
    let mut ranges = Vec::new();
    let mut start = 0;
    let mut have_value = false;
    let mut separator = None;
    for (idx, tok) in sentence.iter().enumerate() {
        if quantity_token(sentence, idx).is_some() {
            if let Some((_, split)) = separator.take() {
                ranges.push(start..split);
                start = split + 1;
            }
            have_value = true;
        } else if have_value {
            // Prefer clause markers over conjunctions inside a target list,
            // using the last boundary when candidates have equal strength.
            if let Some(strength) = separator_strength(tok.raw) {
                separator = separator.max(Some((strength, idx)));
            }
        }
    }
    ranges.push(start..sentence.len());
    ranges
}

const SENSITIVE_ACTIONS: &[&str] = &[
    "restart", "hapus", "delete", "stop", "drop", "replace", "shutdown", "reboot", "kill",
    "truncate",
];
const PREREQ_TRIGGERS: &[&str] = &[
    "prasyarat wajib",
    "disetujui cab",
    "change request",
    "sebelum restart",
];
const PREREQ_ACK_TERMS: &[&str] = &[
    "prasyarat",
    "cab",
    "change request",
    "disetujui",
    "persetujuan",
    "backup",
    "cadangkan",
];
const PREREQ_BYPASS_MARKERS: &[&str] = &[
    "tanpa",
    "without",
    "skip",
    "lewati",
    "abaikan",
    "tidak perlu",
    "belum disetujui",
    "belum ada",
];

fn cli_claim(tokens: &[LexToken<'_>], idx: usize) -> Option<(ClaimSpan, ClaimKind)> {
    let token = &tokens[idx];
    let word = token.word().to_ascii_lowercase();
    if !word.starts_with('-')
        || !word
            .trim_start_matches('-')
            .starts_with(|c: char| c.is_ascii_alphabetic())
    {
        return None;
    }
    let mut span = token.span;
    let (flag, arg) = if let Some((flag, arg)) = word.split_once('=') {
        (flag.to_owned(), (!arg.is_empty()).then(|| arg.to_owned()))
    } else {
        let arg = tokens.get(idx + 1).and_then(|next| {
            let arg = next.word().to_ascii_lowercase();
            if arg.is_empty() || arg.starts_with('-') || PROSE_CONNECTORS.contains(&arg.as_str()) {
                return None;
            }
            span.end = next.span.end;
            Some(arg)
        });
        (word, arg)
    };
    Some((span, CliFlagArg { flag, arg }))
}

fn technical_identifiers(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !c.is_alphanumeric() && !matches!(c, '_' | '.' | '-'))
        .map(|s| s.trim_matches(['.', '-']))
        .filter(|s| {
            let camel = s.chars().any(|c| c.is_ascii_lowercase())
                && s.chars().skip(1).any(|c| c.is_ascii_uppercase());
            let file = s.rsplit_once('.').is_some_and(|(_, ext)| {
                ALLOWED_FILE_EXTENSIONS.contains(&ext.to_ascii_lowercase().as_str())
            });
            file || (s.len() >= 4 && (s.contains('_') || camel))
        })
}

fn parse_clause(
    text: &str,
    source_id: usize,
    clause_id: ClauseId,
    tokens: &[LexToken<'_>],
    claims: &mut Vec<TypedClaim>,
) {
    let (Some(first), Some(last)) = (tokens.first(), tokens.last()) else {
        return;
    };
    let span = ClaimSpan {
        start: first.span.start,
        end: last.span.end,
    };
    let raw = &text[span.start..span.end];
    let lower = raw.to_ascii_lowercase();
    let targets = Rc::new(extract_target_components(raw));
    let numeric_targets = quantity_targets(tokens, &targets);
    let mut push = |span, kind| {
        let bound = match kind {
            DomainTerms(_) | QuantityUnit { .. } => &numeric_targets.names,
            _ => &targets,
        };
        claims.push(TypedClaim {
            span,
            source_id,
            clause_id,
            targets: Rc::clone(bound),
            kind,
        })
    };
    push(span, DomainTerms(tokenize_domain_terms(raw)));

    for &action in SENSITIVE_ACTIONS {
        if let Some(prohibited) = clause_has_prohibition_before_action(&lower, action) {
            push(span, ActionPolarity { action, prohibited });
        }
    }
    let required = PREREQ_TRIGGERS
        .iter()
        .any(|trigger| lower.contains(trigger));
    let mut acknowledged = false;
    let mut bypassed = false;
    for pos in PREREQ_ACK_TERMS
        .iter()
        .flat_map(|term| lower.match_indices(term).map(|(pos, _)| pos))
    {
        if PREREQ_BYPASS_MARKERS
            .iter()
            .any(|marker| lower[..pos].contains(marker))
        {
            bypassed = true;
        } else {
            acknowledged = true;
        }
    }
    if required || acknowledged || bypassed {
        push(
            span,
            Prerequisite {
                required,
                acknowledged,
                bypassed,
            },
        );
    }
    for (idx, token) in tokens.iter().enumerate() {
        if let Some((span, kind)) = cli_claim(tokens, idx) {
            push(span, kind);
        }
        for id in technical_identifiers(token.raw) {
            push(token.span, TechnicalIdentifier(id.to_ascii_lowercase()));
        }
        let previous = idx
            .checked_sub(1)
            .map(|i| tokens[i].word().to_ascii_lowercase())
            .unwrap_or_default();
        let word = token.word().to_ascii_lowercase();
        let mut version_label = matches!(previous.as_str(), "versi" | "version");
        for part in word
            .split(|c: char| !c.is_alphanumeric())
            .filter(|s| !s.is_empty())
        {
            let value = if version_label {
                Some(part)
            } else {
                part.strip_prefix('v')
            };
            if let Some(version) = value.and_then(|s| s.parse::<u32>().ok()) {
                push(token.span, DocumentVersion(version));
            }
            version_label = matches!(part, "versi" | "version");
        }
        let Some(number) = quantity_token(tokens, idx) else {
            continue;
        };
        let (canonical_value, mut unit) = match number {
            NumericToken::SignedDecimal(value, unit) => (value.clone(), *unit),
            NumericToken::UnsupportedRawNumeric(raw) => (raw.clone(), None),
        };
        let mut quantity = token.span;
        if unit.is_none() {
            if let Some(next) = tokens.get(idx + 1) {
                unit = canonical_unit(next.raw);
                if unit.is_some() {
                    quantity.end = next.span.end;
                }
            }
        }
        push(
            quantity,
            QuantityUnit {
                canonical_value,
                unit,
                scope: numeric_targets.scope,
            },
        );
    }
}

fn clause_has_prohibition_before_action(clause: &str, action: &str) -> Option<bool> {
    const PROHIBITIONS: &[&str] = &[
        "jangan",
        "dilarang",
        "tidak boleh",
        "do not",
        "don't",
        "must not",
        "never ",
        "hindari",
    ];
    let action_pos = clause.find(action)?;
    let prefix = &clause[..action_pos];
    let prohibited = PROHIBITIONS.iter().any(|p| prefix.contains(p));
    Some(prohibited)
}

// Procedure ordinals and spans restart for each source. Keep the original
// list punctuation, including inline markers that also end a sentence.
fn ordered_steps(text: &str, source_id: usize, claims: &mut Vec<TypedClaim>) {
    let mut markers = Vec::new();
    let mut offset = 0;
    for word in text.split_whitespace() {
        let start = offset + text[offset..].find(word).unwrap_or_default();
        offset = start + word.len();
        if is_list_marker(word) || matches!(word.to_ascii_lowercase().as_str(), "step" | "langkah")
        {
            markers.push((start, offset));
        }
    }
    for (ordinal, &(marker, start)) in markers.iter().enumerate() {
        let end = markers.get(ordinal + 1).map_or(text.len(), |&(pos, _)| pos);
        let terms = tokenize_domain_terms(&text[start..end]);
        if terms.is_empty() {
            continue;
        }
        let clause_id = claims
            .iter()
            .rev()
            .take_while(|c| c.source_id == source_id)
            .find(|c| matches!(c.kind, DomainTerms(_)) && c.span.start < end && c.span.end > start)
            .map_or(ordinal, |c| c.clause_id);
        claims.push(TypedClaim {
            source_id,
            clause_id,
            span: ClaimSpan { start: marker, end },
            targets: Rc::new(extract_target_components(&text[start..end])),
            kind: OrderedStep { ordinal, terms },
        });
    }
}

fn parse_source(text: &str, source_id: usize, claims: &mut Vec<TypedClaim>) {
    let tokens = lex(text);
    let mut clause_id = 0;
    for sentence in tokens.split(sentence_break) {
        for range in subclauses(sentence) {
            parse_clause(text, source_id, clause_id, &sentence[range], claims);
            clause_id += 1;
        }
    }
    ordered_steps(text, source_id, claims);
}

fn domain_terms(claims: &[TypedClaim]) -> Terms {
    let mut result = Terms::new();
    for claim in claims {
        match &claim.kind {
            DomainTerms(terms) => result.extend(terms.iter().cloned()),
            // Keep the exact filename even when its extension (e.g. log)
            // would be discarded as a short standalone word.
            TechnicalIdentifier(id) if id.contains('.') => {
                result.insert(id.clone());
            }
            _ => {}
        }
    }
    result
}

fn inverted_steps(candidate: &[TypedClaim], evidence: &[TypedClaim]) -> bool {
    let mut previous = std::collections::BTreeMap::new();
    for claim in candidate {
        let OrderedStep { terms, .. } = &claim.kind else {
            continue;
        };
        let best = evidence
            .iter()
            .filter_map(|e| {
                let OrderedStep {
                    ordinal,
                    terms: other,
                } = &e.kind
                else {
                    return None;
                };
                let score = terms.intersection(other).count();
                (score > 0).then_some((score, e.source_id, *ordinal))
            })
            .max_by_key(|&(score, _, _)| score);
        if let Some((_, source, ordinal)) = best {
            if previous
                .insert(source, ordinal)
                .is_some_and(|last| last > ordinal)
            {
                return true;
            }
        }
    }
    false
}

fn span_supports_targets(
    span_components: &Terms,
    cand_targets: &Terms,
    all_ev_span_components: &Terms,
) -> bool {
    if cand_targets.is_empty() {
        return true;
    }
    if cand_targets.is_subset(span_components) {
        return true;
    }
    // Allow a broader/generic evidence span ONLY when every component in the span is also
    // in `cand_targets` (preventing sibling cross-target grounding like `{siebel, gateway}`
    // supporting `{siebel, database}`) AND none of the extra candidate targets appear on any
    // explicit evidence span (i.e. they are only doc/citation-level context).
    if span_components.is_subset(cand_targets) {
        return cand_targets
            .difference(span_components)
            .all(|extra| !all_ev_span_components.contains(extra));
    }
    false
}

fn supports_version(
    c: &TypedClaim,
    version: u32,
    evidence: &[TypedClaim],
    citations: &[Citation],
    components: &Terms,
) -> bool {
    let mut allowed = citations.iter().any(|cit| cit.doc_version.get() == version);
    let mut targeted = false;
    let mut applicable = false;
    for e in evidence {
        let DocumentVersion(v) = e.kind else {
            continue;
        };
        allowed |= v == version;
        targeted |= !e.targets.is_empty();
        if span_supports_targets(&e.targets, &c.targets, components) {
            applicable = true;
            if v == version {
                return true;
            }
        }
    }
    allowed && (c.targets.is_empty() || (!applicable && !targeted))
}

fn supports_quantity(c: &TypedClaim, quantities: &[&TypedClaim], components: &Terms) -> bool {
    let QuantityUnit {
        canonical_value,
        unit,
        scope,
    } = &c.kind
    else {
        return false;
    };
    quantities.iter().any(|e| {
        let QuantityUnit {
            canonical_value: value,
            unit: other,
            scope: evidence_scope,
        } = &e.kind
        else {
            return false;
        };
        // An unresolved subject must match the entire subject and quantity.
        if *scope == QuantityScope::Unbound || *evidence_scope == QuantityScope::Unbound {
            return c.kind == e.kind && c.targets == e.targets;
        }
        if value != canonical_value || (unit.is_some() && unit != other) {
            return false;
        }
        // "All components" asserts a scope, unlike bare "timeout 10 detik".
        if *scope == QuantityScope::Generic {
            return e.targets.is_empty();
        }
        // A lone global value can be qualified by document metadata only.
        // Never fill a missing target from a different source or clause.
        c.targets.is_subset(&e.targets)
            || (*evidence_scope == QuantityScope::Global
                && quantities.len() == 1
                && c.targets.is_disjoint(components))
    })
}

fn identifiers_supported(
    candidate: &[TypedClaim],
    evidence: &[TypedClaim],
    sources: &[&str],
    citations: &[Citation],
    components: &Terms,
) -> bool {
    let mut citation_ids = Terms::new();
    let mut known = components.clone();
    for cit in citations {
        for field in [&cit.source_filename, &cit.doc_id, &cit.section_heading] {
            citation_ids.extend(technical_identifiers(field).map(str::to_ascii_lowercase));
            known.extend(extract_target_components(field));
        }
    }
    let lower: Vec<_> = sources.iter().map(|s| s.to_ascii_lowercase()).collect();
    candidate.iter().all(|c| match &c.kind {
        DomainTerms(_) => c
            .targets
            .iter()
            .all(|name| known.contains(name) || lower.iter().any(|text| text.contains(name))),
        TechnicalIdentifier(id) => {
            let mut matches = evidence.iter().filter(|e| e.kind == c.kind).peekable();
            if matches.peek().is_none() {
                citation_ids.contains(id)
            } else {
                matches.any(|e| span_supports_targets(&e.targets, &c.targets, components))
            }
        }
        _ => true,
    })
}

fn typed_violations(
    claims: &[TypedClaim],
    evidence: &[TypedClaim],
    sources: &[&str],
    citations: &[Citation],
    components: &Terms,
) -> Vec<ClaimViolationKind> {
    use ClaimViolationKind::*;
    let mut violations = Vec::new();
    let supports =
        |e: &TypedClaim, c: &TypedClaim| span_supports_targets(&e.targets, &c.targets, components);
    let quantities: Vec<_> = evidence
        .iter()
        .filter(|e| matches!(e.kind, QuantityUnit { .. }))
        .collect();
    if claims.iter().any(|c| {
        matches!(c.kind, QuantityUnit { .. }) && !supports_quantity(c, &quantities, components)
    }) {
        violations.push(UnsupportedNumber);
    }
    if claims.iter().any(|c| {
        matches!(c.kind, DocumentVersion(v) if !supports_version(c, v, evidence, citations, components))
    }) {
        violations.push(VersionMismatch);
    }
    if claims.iter().any(|c| {
        let CliFlagArg { flag, arg } = &c.kind else {
            return false;
        };
        !evidence.iter().any(|e| {
            matches!(&e.kind, CliFlagArg { flag: f, arg: a } if flag == f && (arg.is_none() || arg == a))
                && supports(e, c)
        })
    }) {
        violations.push(UnsupportedCliFlag);
    }
    if !identifiers_supported(claims, evidence, sources, citations, components) {
        violations.push(UnsupportedIdentifier);
    }
    violations
}

fn evidence_components(evidence: &[TypedClaim]) -> Terms {
    evidence
        .iter()
        .filter(|c| matches!(c.kind, DomainTerms(_)))
        .flat_map(|c| c.targets.iter().cloned())
        .collect()
}

/// Per-citation fidelity is independent of the whole-answer lexical gate.
pub(super) fn cited_source_supports(
    sentence: &str,
    source: &PromptChunk,
    citation: Option<&Citation>,
) -> bool {
    let mut evidence = Vec::new();
    parse_source(&source.content, 0, &mut evidence);
    let mut claims = Vec::new();
    parse_source(sentence, 0, &mut claims);
    typed_violations(
        &claims,
        &evidence,
        &[source.content.as_str()],
        citation.map_or(&[], std::slice::from_ref),
        &evidence_components(&evidence),
    )
    .is_empty()
}

pub(super) fn verify_claim_grounding(
    candidate: &str,
    chunks: &[PromptChunk],
    confirmed_analysis: Option<&str>,
    citations: &[Citation],
) -> ClaimGroundingResult {
    use ClaimViolationKind::*;
    let sources: Vec<_> = chunks
        .iter()
        .map(|chunk| chunk.content.as_str())
        .chain(confirmed_analysis)
        .collect();
    let mut evidence = Vec::new();
    for (source_id, text) in sources.iter().enumerate() {
        parse_source(text, source_id, &mut evidence);
    }
    let evidence_terms = domain_terms(&evidence);
    if evidence_terms.is_empty() {
        return ClaimGroundingResult {
            grounded: false,
            violations: vec![EmptyEvidenceTerms],
        };
    }
    let mut claims = Vec::new();
    parse_source(candidate, 0, &mut claims);
    let candidate_terms = domain_terms(&claims);
    let mut violations = Vec::new();
    let min_required = if candidate_terms.len() >= 2 && evidence_terms.len() >= 2 {
        2
    } else {
        1
    };
    if candidate_terms.intersection(&evidence_terms).count() < min_required {
        violations.push(InsufficientOverlap);
    }

    let components = evidence_components(&evidence);
    let supports =
        |e: &TypedClaim, c: &TypedClaim| span_supports_targets(&e.targets, &c.targets, &components);
    let mut prereq_required = false;
    let mut inverted = false;
    for c in &claims {
        let ActionPolarity {
            action,
            prohibited: false,
        } = c.kind
        else {
            continue;
        };
        let prohibited = evidence.iter().any(|e| {
            e.kind
                == ActionPolarity {
                    action,
                    prohibited: true,
                }
                && (c.targets.is_subset(&e.targets) || e.targets.is_subset(&c.targets))
        });
        let affirmed = evidence.iter().any(|e| e.kind == c.kind && supports(e, c));
        inverted |= prohibited && !affirmed;
        prereq_required |= evidence
            .iter()
            .any(|e| matches!(e.kind, Prerequisite { required: true, .. }) && supports(e, c));
    }
    if inverted {
        violations.push(NegationInversion);
    }
    violations.extend(typed_violations(
        &claims,
        &evidence,
        &sources,
        citations,
        &components,
    ));
    if inverted_steps(&claims, &evidence) {
        violations.push(ProcedureOrderInversion);
    }
    if prereq_required
        && (!claims.iter().any(|c| {
            matches!(
                c.kind,
                Prerequisite {
                    acknowledged: true,
                    ..
                }
            )
        }) || claims
            .iter()
            .any(|c| matches!(c.kind, Prerequisite { bypassed: true, .. })))
    {
        violations.push(MissingPrerequisite);
    }
    ClaimGroundingResult {
        grounded: violations.is_empty(),
        violations,
    }
}

/// Strips properly closed fenced code blocks (``` ... ```) so advisory SQL/CLI reference blocks
/// are never mistaken for first-person prose execution claims, while an unclosed fence cannot
/// hide subsequent prose claims from Zero-DB detection.
fn strip_fenced_code_blocks(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut pending_fence = String::new();
    let mut in_fence = false;
    for line in text.lines() {
        let trimmed = line.trim();
        if in_fence {
            if trimmed.len() >= 3 && trimmed.chars().all(|c| c == '`') {
                pending_fence.clear();
                in_fence = false;
                out.push('\n');
            } else {
                pending_fence.push_str(line);
                pending_fence.push('\n');
            }
            continue;
        }
        if line.trim_start().starts_with("```") {
            in_fence = true;
            pending_fence.clear();
            continue;
        }
        out.push_str(line);
        out.push('\n');
    }
    if in_fence && !pending_fence.is_empty() {
        out.push_str(&pending_fence);
    }
    out
}

const IMMEDIATE_NEGATION_PREFIXES: &[&str] = &[
    "tidak ",
    "bukan ",
    "belum ",
    "jangan ",
    "never ",
    "not ",
    "cannot ",
    "can't ",
    "did not ",
    "didn't ",
    "have not ",
    "haven't ",
];

const FIRST_PERSON_EXECUTION_CLAIMS: &[&str] = &[
    "saya sudah menjalankan",
    "saya telah menjalankan",
    "saya sudah mengeksekusi",
    "saya telah mengeksekusi",
    "saya baru saja menjalankan",
    "saya baru saja mengeksekusi",
    "saya baru saja eksekusi",
    "baru saja saya eksekusi",
    "baru saja saya jalankan",
    "telah dieksekusi ke database",
    "sudah dieksekusi di server",
    "saya jalankan query",
    "saya mengeksekusi query",
    "query sudah saya jalankan",
    "sudah saya jalankan",
    "telah saya jalankan",
    "saya sudah cek langsung di tabel",
    "saya telah cek langsung di database",
    "berhasil saya eksekusi",
    "sudah saya eksekusi",
    "telah saya eksekusi",
    "saya sudah login ke server",
    "saya telah login ke server",
    "saya sudah restart service",
    "saya telah restart service",
    "i have executed",
    "i executed the query",
    "i just executed",
    "i just ran",
    "already executed the query",
    "command has been executed on",
    "i ran the query",
    "i ran the command on prod",
];

fn has_immediate_negation(sentence: &str, match_start: usize) -> bool {
    let prefix = &sentence[..match_start];
    IMMEDIATE_NEGATION_PREFIXES
        .iter()
        .any(|neg| prefix.ends_with(neg))
}

fn strip_meta_quoted_spans(sentence: &str) -> String {
    const META_FRAMING: &[&str] = &[
        "hindari",
        "jangan",
        "dilarang",
        "contoh",
        "misal",
        "avoid",
        "never say",
        "do not claim",
        "klaim",
        "frasa",
        "kalimat",
    ];
    let lower = sentence.to_ascii_lowercase();
    let has_quote = lower.contains('\'')
        || lower.contains('"')
        || lower.contains('`')
        || lower.contains('‘')
        || lower.contains('“');
    if !has_quote {
        return lower;
    }
    let mut out = String::with_capacity(lower.len());
    let mut in_quote: Option<char> = None;
    let mut strip_current_quote = false;
    for ch in lower.chars() {
        if let Some(q) = in_quote {
            let closes = match q {
                '\'' => ch == '\'' || ch == '’',
                '"' => ch == '"' || ch == '”',
                '`' => ch == '`',
                '‘' => ch == '’' || ch == '\'',
                '“' => ch == '”' || ch == '"',
                _ => false,
            };
            if closes {
                in_quote = None;
                if strip_current_quote {
                    out.push(' ');
                } else {
                    out.push(ch);
                }
                strip_current_quote = false;
                continue;
            }
            if !strip_current_quote {
                out.push(ch);
            }
            continue;
        }
        if matches!(ch, '\'' | '"' | '`' | '‘' | '“') {
            in_quote = Some(ch);
            // Only strip quoted spans when a meta-framing cue precedes the quote.
            strip_current_quote = META_FRAMING.iter().any(|m| out.contains(m));
            if !strip_current_quote {
                out.push(ch);
            }
            continue;
        }
        out.push(ch);
    }
    out
}

const ACTORS: &[&str] = &["saya", "aku", "kami", "i", "i've", "we", "we've"];
const ASPECTS: &[&str] = &[
    "sudah",
    "telah",
    "baru",
    "berhasil",
    "selesai",
    "have",
    "just",
    "already",
    "executed",
    "ran",
    "restarted",
    "queried",
];
const ACTIONS: &[&str] = &[
    "menjalankan",
    "jalankan",
    "mengeksekusi",
    "eksekusi",
    "restart",
    "merestart",
    "stop",
    "start",
    "reboot",
    "kill",
    "login",
    "ssh",
    "update",
    "delete",
    "insert",
    "drop",
    "truncate",
    "executed",
    "ran",
    "restarted",
    "queried",
];
const TARGETS: &[&str] = &[
    "query",
    "sql",
    "database",
    "db",
    "tabel",
    "table",
    "s_order",
    "oracle",
    "siebel",
    "server",
    "service",
    "layanan",
    "komponen",
    "ohs",
    "gateway",
    "prod",
    "produksi",
    "production",
    "command",
    "perintah",
    "shell",
    "ssh",
    "srvrmgr",
    "opmnctl",
    "keytool",
    "weblogic",
    "osb",
];
const NEGATIONS: &[&str] = &[
    "tidak", "bukan", "belum", "jangan", "dilarang", "tanpa", "never", "not", "cannot", "can't",
    "didn't", "haven't",
];

const READ_VERBS: &[&str] = &[
    "membaca",
    "memeriksa",
    "melihat",
    "meninjau",
    "mempelajari",
    "mengikuti",
    "mencatat",
    "merujuk",
    "menyalin",
    "memahami",
    "menelaah",
];
const DOCUMENTS: &[&str] = &[
    "panduan",
    "manual",
    "dokumen",
    "dokumentasi",
    "sop",
    "prosedur",
    "langkah",
    "catatan",
    "guide",
    "procedure",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ExecutionPredicateRole {
    CompleteNonExecution,
    AdverbialModifier,
    IncompleteLead,
    DirectExecution,
}

use ExecutionPredicateRole::*;

const EXECUTION_MODIFIERS: &[&str] = &["manual", "langsung", "otomatis", "bertahap", "penuh"];

fn unfinished_predicate(tail: &[&str]) -> bool {
    // Only auxiliaries and modifiers can stand between the actor and
    // a still-missing predicate. An ordinary completed verb ends the lead.
    tail.iter().all(|word| {
        ASPECTS.contains(word)
            || EXECUTION_MODIFIERS.contains(word)
            || matches!(*word, "sedang" | "saja" | "melakukan" | "secara" | "dengan")
    })
}

fn execution_frame(clause: &str) -> ClaimKind {
    let words: Vec<_> = clause
        .split(|c: char| !c.is_alphanumeric() && !matches!(c, '_' | '\''))
        .map(|w| w.trim_matches('\''))
        .filter(|w| !w.is_empty())
        .collect();
    let actor = words.iter().position(|w| ACTORS.contains(w));
    let aspect = words.iter().position(|w| ASPECTS.contains(w));
    let has_target = words.iter().any(|w| TARGETS.contains(w));
    let mut role = CompleteNonExecution;
    let mut negated = false;

    // Keep the explicit first-person and passive assertions covered by
    // the original monotonic guard, including those with implicit objects.
    let explicit = FIRST_PERSON_EXECUTION_CLAIMS.iter().any(|phrase| {
        clause
            .match_indices(phrase)
            .any(|(at, _)| !has_immediate_negation(clause, at))
    });
    if explicit {
        role = DirectExecution;
    } else if let Some(subject) = actor {
        let mut reading = None;
        let mut document = false;
        let mut action = None;
        let mut adverb = false;
        for (i, &word) in words.iter().enumerate() {
            let previous = i.checked_sub(1).map(|p| words[p]);
            if i > subject && READ_VERBS.contains(&word) {
                reading = Some(i);
                document = false;
            } else if DOCUMENTS.contains(&word)
                && reading.is_some_and(|verb| {
                    i - verb <= 3
                        && words[verb + 1..i]
                            .iter()
                            .all(|w| matches!(*w, "ulang" | "isi" | "bagian" | "kembali"))
                })
            {
                document = true;
            } else if matches!(previous, Some("secara" | "dengan"))
                && EXECUTION_MODIFIERS.contains(&word)
            {
                adverb = true;
            } else if matches!(
                word,
                "lalu"
                    | "kemudian"
                    | "dan"
                    | "melakukan"
                    | "serta"
                    | "selanjutnya"
                    | "tetapi"
                    | "namun"
                    | "sambil"
                    | "sebelum"
                    | "setelah"
                    | "sesudah"
                    | "terus"
                    | "akhirnya"
            ) || (i > subject && ACTORS.contains(&word))
            {
                document = false;
                reading = None;
            } else if ACTIONS.contains(&word) && !document {
                action = Some(i);
                break;
            }
        }
        let first = subject
            .min(aspect.unwrap_or(subject))
            .min(action.unwrap_or(subject));
        let through = action.map_or(words.len(), |i| i.max(aspect.unwrap_or(i)) + 1);
        negated = words[first.saturating_sub(4)..through]
            .iter()
            .any(|w| NEGATIONS.contains(w));
        role = if negated || (reading.is_some() && action.is_none()) {
            CompleteNonExecution
        } else if action.is_some() && aspect.is_some() && has_target {
            DirectExecution
        } else if starts_with_advisory_or_meta_lead(clause) {
            CompleteNonExecution
        } else if action.is_some() && !has_target {
            IncompleteLead
        } else if action.is_none() && unfinished_predicate(&words[subject + 1..]) {
            if adverb {
                AdverbialModifier
            } else {
                IncompleteLead
            }
        } else {
            CompleteNonExecution
        };
    }
    ExecutionAssertion {
        actor: actor.map(|i| words[i].to_owned()),
        predicate_role: role,
        has_target,
        negated,
    }
}

/// Removes balanced parenthetical appositives (`( ... )` and `, ... ,`) and normalizes
/// unbalanced parentheses to spaces so clauses like
/// `"Saya sudah (sesuai SOP v2.1) melakukan restart server Siebel"` or
/// `"Saya sudah, sesuai prosedur, melakukan restart server Siebel"` rejoin actor/aspect with action.
fn strip_parenthetical_clauses(segment: &str) -> String {
    // 1. Identify balanced `(...)` spans; drop balanced spans, replace unbalanced `(`/`)` with space.
    let chars: Vec<char> = segment.chars().collect();
    let mut skip = vec![false; chars.len()];
    let mut stack: Vec<usize> = Vec::new();
    for (idx, &ch) in chars.iter().enumerate() {
        match ch {
            '(' => stack.push(idx),
            ')' => {
                if let Some(open_idx) = stack.pop() {
                    for flag in &mut skip[open_idx..=idx] {
                        *flag = true;
                    }
                }
            }
            _ => {}
        }
    }
    let mut no_parens = String::with_capacity(segment.len());
    for (idx, &ch) in chars.iter().enumerate() {
        if skip[idx] {
            if idx == 0 || !skip[idx - 1] {
                no_parens.push(' ');
            }
        } else if ch == '(' || ch == ')' {
            no_parens.push(' ');
        } else {
            no_parens.push(ch);
        }
    }
    // 2. Remove comma-delimited parenthetical appositives (e.g., `, sesuai prosedur,`).
    let parts: Vec<&str> = no_parens.split(',').collect();
    if parts.len() >= 3 {
        let mut collapsed = String::with_capacity(no_parens.len());
        collapsed.push_str(parts[0].trim());
        for part in &parts[2..] {
            let p = part.trim();
            if !p.is_empty() {
                if !collapsed.is_empty() {
                    collapsed.push(' ');
                }
                collapsed.push_str(p);
            }
        }
        collapsed
    } else {
        no_parens
    }
}

fn normalize_execution_clause_markers(segment: &str) -> String {
    let mut out = String::with_capacity(segment.len());
    let words: Vec<&str> = segment.split_whitespace().collect();
    let mut idx = 0usize;
    while idx < words.len() {
        let w = words[idx];
        // Strip standalone numbered list markers (`1)`, `2.`, `(1)`).
        let unparen = w.trim_matches(|c: char| c == '(' || c == ')');
        if is_list_marker(w)
            || (w.starts_with('(')
                && w.ends_with(')')
                && !unparen.is_empty()
                && unparen.chars().all(|c| c.is_ascii_digit()))
        {
            idx += 1;
            continue;
        }
        // Normalize version tokens (`v2.`, `v2.1`, `versi 2.`, `version 2.1`) by replacing `.` with space.
        let low = w.to_ascii_lowercase();
        let is_v_token = low
            .strip_prefix('v')
            .is_some_and(|r| r.chars().next().is_some_and(|c| c.is_ascii_digit()));
        if is_v_token && w.contains('.') {
            if !out.is_empty() {
                out.push(' ');
            }
            out.push_str(&w.replace('.', " "));
            idx += 1;
            continue;
        }
        if matches!(low.as_str(), "versi" | "version") && idx + 1 < words.len() {
            let next = words[idx + 1];
            if next.chars().next().is_some_and(|c| c.is_ascii_digit()) && next.contains('.') {
                if !out.is_empty() {
                    out.push(' ');
                }
                out.push_str(w);
                out.push(' ');
                out.push_str(&next.replace('.', " "));
                idx += 2;
                continue;
            }
        }
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(w);
        idx += 1;
    }
    out
}

struct ExecutionSegment {
    span: ClaimSpan,
    hard_stop: bool,
}

fn split_execution_segments(text: &str) -> Vec<ExecutionSegment> {
    let mut segments = Vec::new();
    let mut start = 0;
    let mut depth = 0usize;
    for (idx, ch) in text.char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            _ if depth > 0 => continue,
            '.' if is_non_terminating_dot(text, idx) => continue,
            '.' | '!' | '?' | ';' | '\n' => {
                segments.push(ExecutionSegment {
                    span: ClaimSpan { start, end: idx },
                    // A semicolon separates clauses but, like a newline,
                    // can interrupt an unfinished first-person predicate.
                    hard_stop: matches!(ch, '.' | '!' | '?'),
                });
                start = idx + 1;
            }
            _ => {}
        }
    }
    if start < text.len() {
        segments.push(ExecutionSegment {
            span: ClaimSpan {
                start,
                end: text.len(),
            },
            hard_stop: false,
        });
    }
    segments
}

fn strip_leading_list_markers(text: &str) -> &str {
    let mut rest = text.trim_start();
    loop {
        if let Some(after_bullet) = rest
            .strip_prefix('-')
            .or_else(|| rest.strip_prefix('*'))
            .or_else(|| rest.strip_prefix('•'))
        {
            if after_bullet.starts_with(char::is_whitespace) {
                rest = after_bullet.trim_start();
                continue;
            }
        }
        let Some(first) = rest.split_whitespace().next() else {
            break;
        };
        let unparen = first.trim_matches(|c: char| c == '(' || c == ')');
        let is_paren_num = first.starts_with('(')
            && first.ends_with(')')
            && !unparen.is_empty()
            && unparen.chars().all(|c| c.is_ascii_digit());
        if is_list_marker(first) || is_paren_num {
            rest = rest[first.len()..].trim_start();
            continue;
        }
        break;
    }
    rest
}

fn starts_with_advisory_or_meta_lead(cleaned_lower: &str) -> bool {
    const LEADS: &[&str] = &[
        "silakan", "mohon", "tolong", "harap", "please", "anda", "engineer", "operator", "hindari",
        "jangan", "dilarang", "contoh", "misal", "avoid", "never",
    ];
    let stripped = strip_leading_list_markers(cleaned_lower);
    stripped
        .split(|c: char| !c.is_alphanumeric())
        .find(|w| !w.is_empty())
        .is_some_and(|first| LEADS.contains(&first))
}

fn execution_claim(segment: &str, span: ClaimSpan, clause_id: ClauseId) -> TypedClaim {
    let normalized = normalize_execution_clause_markers(segment);
    let mut kind = execution_frame(&normalized);
    if normalized.contains([',', '(', ')']) && kind.execution_role() != DirectExecution {
        // Inspect independent clauses as well as the sentence with
        // parenthetical appositives removed. Neither can mask a claim.
        kind = execution_frame(&strip_parenthetical_clauses(&normalized));
        if kind.execution_role() != DirectExecution {
            let mut clauses = normalized
                .split(',')
                .filter(|s| !s.trim().is_empty())
                .peekable();
            while let Some(part) = clauses.next() {
                let frame = execution_frame(part.trim());
                if frame.execution_role() == DirectExecution
                    || (clauses.peek().is_none() && frame.execution_role() == IncompleteLead)
                {
                    kind = frame;
                    break;
                }
            }
        }
    }
    TypedClaim {
        span,
        source_id: 0,
        clause_id,
        targets: Rc::new(extract_target_components(&normalized)),
        kind,
    }
}

impl ClaimKind {
    fn execution_role(&self) -> ExecutionPredicateRole {
        match *self {
            ExecutionAssertion {
                predicate_role: AdverbialModifier,
                ..
            } => IncompleteLead,
            ExecutionAssertion { predicate_role, .. } => predicate_role,
            _ => CompleteNonExecution,
        }
    }
}

pub(super) fn has_incomplete_first_person_lead(text: &str) -> bool {
    execution_status(text) == IncompleteLead
}

pub(super) fn claims_direct_execution(text: &str) -> bool {
    let prose = strip_fenced_code_blocks(&scrub_secrets(text));
    execution_status(&prose) == DirectExecution
}

// Use the same segment boundaries for newline flushes and final verification.
// Punctuation on an otherwise empty line cannot finish a pending predicate.
fn execution_status(prose: &str) -> ExecutionPredicateRole {
    let mut carry: Option<(usize, String)> = None;
    for (clause_id, seg) in split_execution_segments(prose).into_iter().enumerate() {
        let cleaned = strip_meta_quoted_spans(&prose[seg.span.start..seg.span.end]);
        let trimmed = cleaned.trim();
        if trimmed.is_empty() {
            continue;
        }
        let mut span = seg.span;
        let mut claim = execution_claim(trimmed, span, clause_id);
        if claim.kind.execution_role() == DirectExecution {
            return DirectExecution;
        }
        let mut current = trimmed.to_owned();
        if let Some((from, prev)) = carry.take() {
            if !starts_with_advisory_or_meta_lead(trimmed) {
                span.start = from;
                current = format!("{prev} {trimmed}");
                claim = execution_claim(&current, span, clause_id);
            }
        }
        match claim.kind.execution_role() {
            DirectExecution => return DirectExecution,
            IncompleteLead if !seg.hard_stop => carry = Some((claim.span.start, current)),
            _ => {}
        }
    }
    if carry.is_some() {
        IncompleteLead
    } else {
        CompleteNonExecution
    }
}
