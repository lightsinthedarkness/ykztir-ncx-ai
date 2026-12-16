use regex::Regex;
use sop_core::scrub_secrets;
use std::collections::HashSet;
use std::num::NonZeroU32;
use std::sync::OnceLock;
use uuid::Uuid;

pub const MAX_STRICT_TOKENS_PER_CHUNK: usize = 64;

/// Fixed UUIDv5 namespace for deterministic SOP chunk point IDs. Never change once deployed.
const CHUNK_POINT_NAMESPACE: Uuid = Uuid::from_bytes([
    0x79, 0x6b, 0x7a, 0x74, 0x69, 0x72, 0x4e, 0x43, 0x58, 0x53, 0x4f, 0x50, 0x4d, 0x45, 0x4d, 0x31,
]);

/// Curated Indonesian + English stopwords for Qdrant BM25 `lexical_text` index.
/// Deliberately preserves troubleshooting negations & failure terms:
/// (`tidak`, `belum`, `bukan`, `jangan`, `gagal`, `error`, `not`, `no`, `cannot`, `timeout`, `stop`, `down`, `off`).
const CUSTOM_STOPWORDS: &[&str] = &[
    // Indonesian
    "yang",
    "dan",
    "di",
    "ke",
    "dari",
    "untuk",
    "pada",
    "dengan",
    "cara",
    "bagaimana",
    "ini",
    "itu",
    "adalah",
    "atau",
    "bisa",
    "dapat",
    "apa",
    "kenapa",
    "mengapa",
    "siapa",
    "kapan",
    "dimana",
    "jika",
    "bila",
    "kalau",
    "agar",
    "supaya",
    "sebagai",
    "oleh",
    "dalam",
    "akan",
    "sudah",
    "telah",
    "harus",
    "perlu",
    "saat",
    "ketika",
    "tentang",
    "saya",
    "kami",
    "kita",
    "anda",
    "mereka",
    "ada",
    "juga",
    "hanya",
    "lebih",
    "sangat",
    "ya",
    "nya",
    // English
    "the",
    "a",
    "an",
    "is",
    "are",
    "was",
    "were",
    "be",
    "been",
    "to",
    "of",
    "in",
    "for",
    "on",
    "with",
    "at",
    "by",
    "from",
    "as",
    "it",
    "this",
    "that",
    "or",
    "and",
    "how",
    "what",
    "why",
    "when",
    "where",
    "can",
    "do",
    "does",
    "if",
];

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StrictTokens {
    /// Priority 1-2 domain identifiers (`ORA-*`, `SBL-*`, `S_*`/`CX_*`/`EIM_*`).
    /// Eligible for unconditional admission in the `NoSopMatch` gate.
    pub domain_ids: Vec<String>,
    /// Priority 3 anchored server paths (`/opt/...`, `/etc/...`, `/var/...`, `/usr/...`).
    /// Participates in Leg C & RRF, but requires `dense_cosine >= min_lexical_floor_cosine`.
    pub paths: Vec<String>,
}

impl StrictTokens {
    pub fn all_tokens(&self) -> Vec<String> {
        let mut out = Vec::with_capacity(self.domain_ids.len() + self.paths.len());
        out.extend(self.domain_ids.iter().cloned());
        out.extend(self.paths.iter().cloned());
        out
    }

    pub fn is_empty(&self) -> bool {
        self.domain_ids.is_empty() && self.paths.is_empty()
    }
}

struct StrictRegexes {
    error_codes: Option<Regex>,
    table_names: Option<Regex>,
    siebel_components: Option<Regex>,
    ncx_acronyms: Option<Regex>,
    server_paths: Option<Regex>,
}

fn strict_regexes() -> &'static StrictRegexes {
    static RE: OnceLock<StrictRegexes> = OnceLock::new();
    RE.get_or_init(|| StrictRegexes {
        error_codes: Regex::new(
            r"(?i)\b(?:ORA[- \t]?\d{4,5}|TNS[- \t]?\d{5}|OSB[- \t]?\d{6}|SBL-[A-Z]{3}-\d{5})\b",
        )
        .ok(),
        table_names: Regex::new(r"(?i)\b(?:S|CX|EIM)_[A-Z0-9_]{2,}\b").ok(),
        siebel_components: Regex::new(
            r"(?i)\b(?:WfProcMgr|EAIObjMgr(?:_[A-Za-z0-9]+)?|SCCObjMgr(?:_[A-Za-z0-9]+)?|eCommunicationsObjMgr(?:_[A-Za-z0-9]+)?|srvrmgr|opmnctl|keytool)\b",
        )
        .ok(),
        ncx_acronyms: Regex::new(r"(?i)\b(?:SORO|MYIR|SC-ID)\b").ok(),
        server_paths: Regex::new(r#"(?i)(?:^|[\s"'(\[=`])(/(?:opt|etc|var|usr)/[a-zA-Z0-9_./-]+)"#)
            .ok(),
    })
}

/// Extract deterministic, lowercase, priority-ordered strict technical identifiers.
/// Priority order under the 64-token cap:
/// 1. Oracle / Siebel error codes (`ORA-*`, `SBL-*`)
/// 2. Siebel / NCX table identifiers (`S_*`, `CX_*`, `EIM_*`)
/// 3. Anchored server paths (`/opt/...`, `/etc/...`, `/var/...`, `/usr/...`)
pub fn extract_strict_tokens(text: &str) -> StrictTokens {
    let re = strict_regexes();
    let mut seen = HashSet::new();
    let mut domain_ids = Vec::new();
    let mut paths = Vec::new();
    let mut total = 0usize;

    // Priority 1: error codes (normalize "ORA 01017" / "ORA01017" -> "ora-01017")
    if let Some(rx) = &re.error_codes {
        for m in rx.find_iter(text) {
            if total >= MAX_STRICT_TOKENS_PER_CHUNK {
                break;
            }
            let raw = m.as_str().to_ascii_lowercase();
            let norm = if let Some(rest) = raw.strip_prefix("ora") {
                let digits = rest.trim_start_matches(['-', ' ', '\t', '\r', '\n']);
                format!("ora-{digits}")
            } else if let Some(rest) = raw.strip_prefix("tns") {
                let digits = rest.trim_start_matches(['-', ' ', '\t', '\r', '\n']);
                format!("tns-{digits}")
            } else if let Some(rest) = raw.strip_prefix("osb") {
                let digits = rest.trim_start_matches(['-', ' ', '\t', '\r', '\n']);
                format!("osb-{digits}")
            } else {
                raw
            };
            if seen.insert(norm.clone()) {
                domain_ids.push(norm);
                total += 1;
            }
        }
    }

    // Priority 2: Siebel / NCX table identifiers
    if let Some(rx) = &re.table_names {
        for m in rx.find_iter(text) {
            if total >= MAX_STRICT_TOKENS_PER_CHUNK {
                break;
            }
            let norm = m.as_str().to_ascii_lowercase();
            if seen.insert(norm.clone()) {
                domain_ids.push(norm);
                total += 1;
            }
        }
    }

    // Priority 2b: Siebel components & CLI tools (domain-unique technical IDs)
    if let Some(rx) = &re.siebel_components {
        for m in rx.find_iter(text) {
            if total >= MAX_STRICT_TOKENS_PER_CHUNK {
                break;
            }
            let norm = m.as_str().to_ascii_lowercase();
            if seen.insert(norm.clone()) {
                domain_ids.push(norm);
                total += 1;
            }
        }
    }

    // Priority 3a: anchored server paths (strip trailing punctuation)
    if let Some(rx) = &re.server_paths {
        for caps in rx.captures_iter(text) {
            if total >= MAX_STRICT_TOKENS_PER_CHUNK {
                break;
            }
            if let Some(m) = caps.get(1) {
                let trimmed = m.as_str().trim_end_matches(['.', ',', ';', ')', ']', '/']);
                if trimmed.len() <= 5 {
                    continue;
                }
                let norm = trimmed.to_ascii_lowercase();
                if seen.insert(norm.clone()) {
                    paths.push(norm);
                    total += 1;
                }
            }
        }
    }

    // Priority 3b: NCX acronyms (floor-gated via `paths` to preserve OOS safety)
    if let Some(rx) = &re.ncx_acronyms {
        for m in rx.find_iter(text) {
            if total >= MAX_STRICT_TOKENS_PER_CHUNK {
                break;
            }
            let norm = m.as_str().to_ascii_lowercase();
            if seen.insert(norm.clone()) {
                paths.push(norm);
                total += 1;
            }
        }
    }

    StrictTokens { domain_ids, paths }
}

pub fn custom_stopwords() -> &'static [&'static str] {
    CUSTOM_STOPWORDS
}

/// Join pre-scrubbed `section_path`, `content`, and `asset_captions` into `lexical_text`.
pub(crate) fn join_lexical_text(
    section_path: &[String],
    content: &str,
    asset_captions: &[String],
) -> String {
    let mut parts = Vec::with_capacity(3);
    let non_empty_path: Vec<&str> = section_path
        .iter()
        .map(String::as_str)
        .filter(|s| !s.trim().is_empty())
        .collect();
    if !non_empty_path.is_empty() {
        parts.push(non_empty_path.join(" > "));
    }
    if !content.trim().is_empty() {
        parts.push(content.to_string());
    }
    let non_empty_captions: Vec<&str> = asset_captions
        .iter()
        .map(String::as_str)
        .filter(|s| {
            let trimmed = s.trim();
            !trimmed.is_empty() && !trimmed.starts_with("[NOOP_VISION]")
        })
        .collect();
    if !non_empty_captions.is_empty() {
        parts.push(non_empty_captions.join("\n"));
    }
    parts.join("\n")
}

/// Build scrubbed `lexical_text` combining `section_path.join(" > ")`, `content`, and `asset_captions`.
pub fn build_lexical_text(
    section_path: &[String],
    content: &str,
    asset_captions: &[String],
) -> String {
    let scrubbed_path: Vec<String> = section_path.iter().map(|s| scrub_secrets(s)).collect();
    let scrubbed_content = scrub_secrets(content);
    let scrubbed_captions: Vec<String> = asset_captions.iter().map(|s| scrub_secrets(s)).collect();
    join_lexical_text(&scrubbed_path, &scrubbed_content, &scrubbed_captions)
}

/// Deterministic UUIDv5 scoped by `(doc_id, doc_version, chunk_id)` so points never collide across
/// documents or versions even when a caller supplies non-versioned `chunk_id` values.
pub fn chunk_point_id(doc_id: &str, doc_version: NonZeroU32, chunk_id: &str) -> Uuid {
    let key = format!("{doc_id}\0{doc_version}\0{chunk_id}");
    Uuid::new_v5(&CHUNK_POINT_NAMESPACE, key.as_bytes())
}

/// Safe cosine similarity returning `0.0` on mismatched length, empty, zero-norm, or non-finite inputs.
pub fn cosine_similarity(a: &[f32], b: &[f32]) -> f32 {
    if a.is_empty() || a.len() != b.len() {
        return 0.0;
    }
    let mut dot = 0.0f64;
    let mut na = 0.0f64;
    let mut nb = 0.0f64;
    for (&x, &y) in a.iter().zip(b.iter()) {
        if !x.is_finite() || !y.is_finite() {
            return 0.0;
        }
        let xf = f64::from(x);
        let yf = f64::from(y);
        dot += xf * yf;
        na += xf * xf;
        nb += yf * yf;
    }
    let denom = na.sqrt() * nb.sqrt();
    if denom == 0.0 || !denom.is_finite() {
        0.0
    } else {
        (dot / denom) as f32
    }
}

/// Lightweight deterministic Indonesian morphological normalizer for lexical/title matching.
/// Strips common prefixes/suffixes on tokens >= 6 ASCII chars while preserving short domain codes.
pub fn normalize_id_stem(token: &str) -> String {
    let lower = token.to_ascii_lowercase();
    if lower.len() < 6 || !lower.is_ascii() || lower.chars().any(|c| c.is_ascii_digit()) {
        return lower;
    }
    let mut s = lower.as_str();
    let mut stripped_asi = false;
    for suffix in ["kannya", "annya", "isasi", "asi", "nya", "kan", "an"] {
        if let Some(stripped) = s.strip_suffix(suffix) {
            if stripped.len() >= 4 {
                s = stripped;
                stripped_asi = suffix == "asi" || suffix == "isasi";
                break;
            }
        }
    }
    for prefix in [
        "meng", "meny", "mem", "men", "pem", "pen", "per", "ber", "ter", "di", "me", "pe",
    ] {
        if let Some(stripped) = s.strip_prefix(prefix) {
            if stripped.len() >= 4 {
                s = stripped;
                break;
            }
        }
    }
    if stripped_asi && s.ends_with('v') {
        let mut out = s[..s.len() - 1].to_string();
        out.push('f');
        return out;
    }
    s.to_string()
}

/// Returns true if two ASCII tokens (>= 5 chars) are within Damerau-Levenshtein distance 1
/// (covers single insertion, deletion, substitution, or adjacent transposition like `qoute` <-> `quote`).
pub fn within_edit_distance_one(a: &str, b: &str) -> bool {
    let ab = a.as_bytes();
    let bb = b.as_bytes();
    if ab.len() < 5 || bb.len() < 5 {
        return ab == bb;
    }
    if ab == bb {
        return true;
    }
    let len_diff = ab.len().abs_diff(bb.len());
    if len_diff > 1 {
        return false;
    }
    if ab.len() == bb.len() {
        let mut diffs = Vec::with_capacity(2);
        for i in 0..ab.len() {
            if ab[i] != bb[i] {
                diffs.push(i);
                if diffs.len() > 2 {
                    return false;
                }
            }
        }
        return match diffs.as_slice() {
            [_] => true,
            [i, j] if *j == *i + 1 => ab[*i] == bb[*j] && ab[*j] == bb[*i],
            _ => false,
        };
    }
    let (shorter, longer) = if ab.len() < bb.len() {
        (ab, bb)
    } else {
        (bb, ab)
    };
    let (mut i, mut j, mut skipped) = (0usize, 0usize, false);
    while i < shorter.len() && j < longer.len() {
        if shorter[i] == longer[j] {
            i += 1;
            j += 1;
        } else if skipped {
            return false;
        } else {
            skipped = true;
            j += 1;
        }
    }
    true
}

#[cfg(test)]
mod slice2_token_tests {
    use super::*;

    #[test]
    fn extract_strict_tokens_captures_siebel_components_and_ncx_acronyms() {
        let tok = extract_strict_tokens(
            "Restart WfProcMgr dan EAIObjMgr_enu via srvrmgr untuk kendala SORO dan MYIR",
        );
        assert!(tok.domain_ids.contains(&"wfprocmgr".to_string()));
        assert!(tok.domain_ids.contains(&"eaiobjmgr_enu".to_string()));
        assert!(tok.domain_ids.contains(&"srvrmgr".to_string()));
        assert!(tok.paths.contains(&"soro".to_string()));
        assert!(tok.paths.contains(&"myir".to_string()));
    }

    #[test]
    fn normalize_id_stem_and_edit_distance_one_work() {
        assert_eq!(normalize_id_stem("mengaktifkan"), "aktif");
        assert_eq!(normalize_id_stem("perubahan"), "ubah");
        assert!(within_edit_distance_one("qoute", "quote"));
        assert!(within_edit_distance_one("instal", "install"));
        assert!(!within_edit_distance_one("cuti", "quote"));
    }
}
