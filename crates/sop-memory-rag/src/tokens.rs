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
    server_paths: Option<Regex>,
}

fn strict_regexes() -> &'static StrictRegexes {
    static RE: OnceLock<StrictRegexes> = OnceLock::new();
    RE.get_or_init(|| StrictRegexes {
        error_codes: Regex::new(r"(?i)\b(?:ORA-\d{4,5}|SBL-[A-Z]{3}-\d{5})\b").ok(),
        table_names: Regex::new(r"(?i)\b(?:S|CX|EIM)_[A-Z0-9_]{2,}\b").ok(),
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

    // Priority 1: error codes
    if let Some(rx) = &re.error_codes {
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

    // Priority 3: anchored server paths (strip trailing punctuation)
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
