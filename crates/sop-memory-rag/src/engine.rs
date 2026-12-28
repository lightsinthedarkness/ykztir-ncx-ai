use crate::embedder::DenseEmbedder;
use crate::error::{SopMemoryError, SopMemoryErrorCode};
use crate::models::{
    MatchStatus, RetrievalTimings, RetrievedChunk, ScoreKind, SearchRequest, SearchResponse,
    SimilarDocCandidate, SopMemoryConfig,
};
use crate::reranker::Reranker;
use crate::tokens::{
    cosine_similarity, custom_stopwords, extract_strict_tokens, normalize_id_stem,
    within_edit_distance_one, StrictTokens,
};
use crate::transport::{ChunkPayload, PointFilter, QdrantTransport, QueryLeg};
use sop_core::{scrub_secrets, SopSegment, SourceType};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant};

const ADMIN_ROLE: &str = "admin_sop";
/// Strict upper bound on adjacent chunks appended for the top procedural SOP document.
pub const MAX_ADJACENT_EXPANSION_CHUNKS: usize = 2;
const MAX_ADJACENT_SCROLL_LIMIT: u32 = 16;

/// Deterministically selects up to `max_adjacent` missing neighbor `chunk_index` values
/// (`chunk_index ± 1`) for the top procedural document.
///
/// Priority order:
/// 1. Exact 1-chunk interior bridges (`a + 1` where both `a` and `a + 2` are already matched).
/// 2. Interior gap boundary neighbors (`a + 1`, `b - 1` where `b > a + 2`).
/// 3. Immediate `± 1` neighbors of the highest-ranked hit(s) (`idx + 1`, then `idx - 1` if `idx > 0`).
///
/// When at least 3 chunks of the document are already contiguous with zero interior gaps,
/// returns an empty vector to avoid unnecessary Qdrant round-trips.
pub(crate) fn select_adjacent_chunk_indices(
    top_doc_indices: &[usize],
    max_adjacent: usize,
) -> Vec<usize> {
    let cap = max_adjacent.min(MAX_ADJACENT_EXPANSION_CHUNKS);
    if top_doc_indices.is_empty() || cap == 0 {
        return Vec::new();
    }
    let existing: HashSet<usize> = top_doc_indices.iter().copied().collect();
    let mut sorted: Vec<usize> = existing.iter().copied().collect();
    sorted.sort_unstable();

    let has_interior_gap = sorted.windows(2).any(|w| w[1] > w[0].saturating_add(1));
    if !has_interior_gap && sorted.len() >= 3 {
        return Vec::new();
    }

    let mut wanted: Vec<usize> = Vec::with_capacity(cap);
    let mut push_candidate = |idx: usize| {
        if wanted.len() < cap && !existing.contains(&idx) && !wanted.contains(&idx) {
            wanted.push(idx);
        }
    };

    // Pass 1: bridge exact 1-chunk gaps first (highest procedural continuity value).
    for pair in sorted.windows(2) {
        if pair[1] == pair[0].saturating_add(2) {
            push_candidate(pair[0].saturating_add(1));
        }
    }

    // Pass 2: interior gap boundaries (e.g. hits at 0 and 3 -> fetch 1 and 2).
    for pair in sorted.windows(2) {
        if pair[1] > pair[0].saturating_add(2) {
            push_candidate(pair[0].saturating_add(1));
            push_candidate(pair[1].saturating_sub(1));
        }
    }

    // Pass 3: direct `chunk_index ± 1` around top-ranked hit(s) (continuing step first, then prior step).
    for &idx in top_doc_indices {
        if let Some(next) = idx.checked_add(1) {
            push_candidate(next);
        }
        if idx > 0 {
            push_candidate(idx - 1);
        }
    }

    wanted
}

fn elapsed_ms(started: Instant) -> u64 {
    u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX)
}

fn apply_per_doc_diversity_cap<T, F>(
    items: Vec<T>,
    top_k: usize,
    max_per_doc: usize,
    doc_id_of: F,
) -> Vec<T>
where
    F: Fn(&T) -> &str,
{
    if top_k < 4 || max_per_doc == 0 {
        return items.into_iter().take(top_k).collect();
    }
    let mut counts: HashMap<String, usize> = HashMap::new();
    let mut primary = Vec::with_capacity(top_k);
    let mut overflow = Vec::new();
    for item in items {
        if primary.len() >= top_k {
            break;
        }
        let count = counts.entry(doc_id_of(&item).to_string()).or_insert(0);
        if *count < max_per_doc {
            *count += 1;
            primary.push(item);
        } else {
            overflow.push(item);
        }
    }
    for item in overflow {
        if primary.len() >= top_k {
            break;
        }
        primary.push(item);
    }
    primary
}

fn extract_lexical_terms(text: &str, stopwords: &HashSet<&str>) -> HashSet<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .map(|s| s.to_ascii_lowercase())
        .filter(|s| s.len() >= 2 && !stopwords.contains(s.as_str()))
        .collect()
}

/// Mutually exclusive NCX order-lifecycle action families used to align document
/// titles/headings with user query intent (e.g. creating an Order AO vs Modify Agreement).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum LifecycleIntent {
    CreateAo,
    Modify,
    Disconnect,
    SuspendResume,
    Renewal,
}

fn extract_lifecycle_intents(terms: &HashSet<String>, is_query: bool) -> HashSet<LifecycleIntent> {
    let mut intents = HashSet::new();
    const CREATE_AO_COMMON: [&str; 6] = [
        "ao",
        "qao",
        "activation",
        "aktivasi",
        "onboarding",
        "create",
    ];
    const CREATE_AO_QUERY_ONLY: [&str; 4] = ["membuat", "buat", "baru", "pasang"];
    const MODIFY_TERMS: [&str; 8] = [
        "modify",
        "ubah",
        "perubahan",
        "upgrade",
        "downgrade",
        "migrasi",
        "migrate",
        "reconfig",
    ];
    const DISCONNECT_TERMS: [&str; 7] = [
        "disconnect",
        "putus",
        "cabut",
        "terminate",
        "termination",
        "deactivate",
        "deaktivasi",
    ];
    const SUSPEND_RESUME_TERMS: [&str; 5] =
        ["suspend", "isolir", "resume", "reaktivasi", "unsuspend"];
    const RENEWAL_TERMS: [&str; 4] = ["renew", "renewal", "perpanjangan", "extend"];

    if terms.iter().any(|t| MODIFY_TERMS.contains(&t.as_str())) {
        intents.insert(LifecycleIntent::Modify);
    }
    if terms.iter().any(|t| DISCONNECT_TERMS.contains(&t.as_str())) {
        intents.insert(LifecycleIntent::Disconnect);
    }
    if terms
        .iter()
        .any(|t| SUSPEND_RESUME_TERMS.contains(&t.as_str()))
    {
        intents.insert(LifecycleIntent::SuspendResume);
    }
    if terms.iter().any(|t| RENEWAL_TERMS.contains(&t.as_str())) {
        intents.insert(LifecycleIntent::Renewal);
    }
    if terms.iter().any(|t| CREATE_AO_COMMON.contains(&t.as_str()))
        || (is_query
            && intents.is_empty()
            && terms
                .iter()
                .any(|t| CREATE_AO_QUERY_ONLY.contains(&t.as_str())))
    {
        intents.insert(LifecycleIntent::CreateAo);
    }
    intents
}

/// Computes a scale-invariant post-admission ranking multiplier combining:
/// 1. Title/heading lexical overlap (`source_filename` stem + `section_heading` + `section_path`)
/// 2. NCX order-lifecycle action-intent alignment (boosting matching lifecycle SOPs and
///    gently demoting conflicting lifecycle SOPs such as `Modify Agreement` on `Order AO` queries).
///
/// Always runs strictly AFTER the admission gate, so out-of-scope (`NoSopMatch`) decisions
/// are never weakened.
fn title_and_intent_multiplier(
    query_terms: &HashSet<String>,
    query_intents: &HashSet<LifecycleIntent>,
    payload: &ChunkPayload,
    stopwords: &HashSet<&str>,
) -> f32 {
    if query_terms.is_empty() {
        return 1.0;
    }
    let stem = payload
        .source_filename
        .rsplit_once('.')
        .map(|(s, _)| s)
        .unwrap_or(&payload.source_filename);
    let mut title_terms = extract_lexical_terms(stem, stopwords);
    title_terms.extend(extract_lexical_terms(&payload.section_heading, stopwords));
    for seg in &payload.section_path {
        title_terms.extend(extract_lexical_terms(seg, stopwords));
    }

    let title_stems: HashSet<String> = title_terms.iter().map(|t| normalize_id_stem(t)).collect();
    let matched_title_terms = query_terms
        .iter()
        .filter(|q| {
            let q_stem = normalize_id_stem(q);
            title_terms.contains(*q)
                || title_stems.contains(&q_stem)
                || (q.as_str() == "ao" && title_terms.contains("qao"))
                || (q.as_str() == "qao" && title_terms.contains("ao"))
                || (!is_exact_numeric_or_code_token(q)
                    && title_terms.iter().any(|t| {
                        !is_exact_numeric_or_code_token(t)
                            && within_edit_distance_one(q.as_str(), t.as_str())
                    }))
        })
        .count();
    let title_coverage = matched_title_terms as f32 / query_terms.len() as f32;
    let mut multiplier = 1.0 + 0.08 * title_coverage;

    if !query_intents.is_empty() {
        let title_intents = extract_lifecycle_intents(&title_terms, false);
        if !title_intents.is_empty() {
            if query_intents.iter().any(|qi| title_intents.contains(qi)) {
                multiplier += 0.06;
            } else {
                multiplier -= 0.08;
            }
        }
    }
    multiplier
}

fn extract_explicit_versions_for_gate(text: &str) -> HashSet<u32> {
    let mut versions = HashSet::new();
    let tokens: Vec<String> = text
        .split(|c: char| !c.is_alphanumeric())
        .filter(|s| !s.is_empty())
        .map(str::to_ascii_lowercase)
        .collect();
    for (idx, tok) in tokens.iter().enumerate() {
        if (tok == "versi" || tok == "version") && idx + 1 < tokens.len() {
            if let Ok(num) = tokens[idx + 1].parse::<u32>() {
                versions.insert(num);
            }
        } else if let Some(rest) = tok.strip_prefix('v') {
            if !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit()) {
                if let Ok(num) = rest.parse::<u32>() {
                    versions.insert(num);
                }
            }
        }
    }
    versions
}

fn is_version_token(term: &str) -> bool {
    term.len() >= 2 && term.starts_with('v') && term[1..].chars().all(|c| c.is_ascii_digit())
}

fn is_exact_numeric_or_code_token(term: &str) -> bool {
    term.chars().any(|c| c.is_ascii_digit())
}

fn error_code_family(term: &str) -> Option<&'static str> {
    if term.starts_with("ora-") {
        Some("ora")
    } else if term.starts_with("tns-") {
        Some("tns")
    } else if term.starts_with("osb-") {
        Some("osb")
    } else if term.starts_with("sbl-") {
        Some("sbl")
    } else {
        None
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Dimension {
    Time,
    Ratio,
    Size,
    Count,
    Degrees,
}

fn quantity_unit(unit: &str) -> Option<(Dimension, &'static str, i128)> {
    // Prefer exact units (especially "ms"), then allow just one known ending.
    let unit = unit.trim_end_matches(|c: char| !c.is_alphanumeric() && c != '%');
    exact_quantity_unit(unit).or_else(|| {
        let stem = unit
            .strip_suffix("nya")
            .or_else(|| unit.strip_suffix('s'))?;
        exact_quantity_unit(stem)
    })
}

// Time has an exact millisecond base. Keep size prefixes distinct rather
// than guessing whether a document uses decimal or binary multiples.
fn exact_quantity_unit(unit: &str) -> Option<(Dimension, &'static str, i128)> {
    use Dimension::*;
    // D7 treats m as minutes, b as bytes, d as days and s as seconds.
    Some(match unit {
        "ms" | "milidetik" | "millisecond" | "milliseconds" => (Time, "ms", 1),
        "s" | "sec" | "secs" | "detik" | "second" | "seconds" => (Time, "ms", 1_000),
        "m" | "mnt" | "min" | "mins" | "menit" | "minute" | "minutes" => (Time, "ms", 60_000),
        "h" | "hr" | "jam" | "hour" | "hours" => (Time, "ms", 3_600_000),
        "d" | "hari" | "day" | "days" => (Time, "ms", 86_400_000),
        "%" | "pct" | "persen" | "percent" => (Ratio, "%", 1),
        "b" | "byte" | "bytes" => (Size, "byte", 1),
        "kb" => (Size, "kb", 1),
        "mb" => (Size, "mb", 1),
        "gb" => (Size, "gb", 1),
        "tb" => (Size, "tb", 1),
        "x" | "kali" | "times" => (Count, "x", 1),
        "derajat" | "degree" | "degrees" => (Degrees, "derajat", 1),
        _ => return None,
    })
}

// Exact decimal (coefficient, scale), including fractions of a millisecond.
fn scaled_decimal(raw: &str, negative: bool, factor: i128) -> Option<(i128, usize)> {
    let (whole, fraction) = raw.split_once(['.', ',']).unwrap_or((raw, ""));
    let whole = if whole.is_empty() { "0" } else { whole };
    let fraction = fraction.trim_end_matches('0');
    let mut scale = fraction.len();
    let mut value = format!("{whole}{fraction}")
        .parse::<i128>()
        .ok()?
        .checked_mul(factor)?;
    while scale > 0 && value % 10 == 0 {
        value /= 10;
        scale -= 1;
    }
    Some((if negative { -value } else { value }, scale))
}

struct Quantity<'a> {
    raw: &'a str,
    number: (i128, usize),
    grouped: Option<(i128, usize)>,
    unit: &'static str,
    dimension: Dimension,
    attribute: Option<String>,
}

impl Quantity<'_> {
    fn equivalent(&self, other: &Self) -> bool {
        self.unit == other.unit
            && (self.number == other.number
                || self.grouped == Some(other.number)
                || other.grouped == Some(self.number)
                || (self.grouped.is_some() && self.grouped == other.grouped))
    }
}

fn quantity_attribute(prefix: &str, stopwords: &HashSet<&str>) -> Option<String> {
    // Only look back within this clause, stopping at the previous measurement.
    // ':' and '=' introduce values, so keep the label on their left.
    let clause = prefix
        .rsplit([';', '.', ',', '!', '?', '|', '\n', '\r'])
        .next()?;
    let label = clause
        .rsplit(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .take(4)
        .map(str::to_ascii_lowercase)
        .find(|word| {
            !stopwords.contains(word.as_str())
                && !is_exact_numeric_or_code_token(word)
                && quantity_unit(word).is_none()
                && !matches!(word.as_str(), "selama" | "sebesar" | "sebanyak")
        })?;
    Some(match label.as_str() {
        "maksimal" | "maksimum" | "maximum" => "max".into(),
        "batas" => "limit".into(),
        "ukuran" => "size".into(),
        "kuota" => "quota".into(),
        _ => label,
    })
}

fn extract_quantities<'a>(text: &'a str, stopwords: &HashSet<&str>) -> Option<Vec<Quantity<'a>>> {
    let mut quantities = Vec::new();
    if !text.bytes().any(|b| b.is_ascii_digit()) {
        return Some(quantities);
    }
    // Consume markers and H9 identifiers whole so their numeric suffixes
    // cannot borrow a following unit. Multi-dot addresses are one token too.
    static NUMBERS: LazyLock<Option<regex::Regex>> = LazyLock::new(|| {
        regex::Regex::new(
            r"(?ix)
                \b(?:langkah|step|tahap|versi|version|v)[\x20\t:=]*[0-9]+(?:\.[0-9]+)*
              | \b(?:ora|tns|osb)[-\x20\t]?[0-9]+
              | \bsbl-(?:[a-z0-9]+-)*[0-9]+
              | \b[0-9]+(?:[.,][0-9]+)*
              | \B[.,][0-9]+",
        )
        .ok()
    });
    const SPACING: [char; 3] = [' ', '\t', '\u{a0}'];
    let mut label_start = 0;
    let mut range_endpoint = None;
    for token in NUMBERS.as_ref()?.find_iter(text) {
        let raw = token.as_str();
        if raw.starts_with(char::is_alphabetic) || raw.matches(['.', ',']).count() > 1 {
            label_start = token.end();
            range_endpoint = None;
            continue;
        }
        let tail = text[token.end()..].trim_start_matches(SPACING);
        let tail = tail
            .strip_prefix('-')
            .unwrap_or(tail)
            .trim_start_matches(SPACING);
        let suffix = if tail.starts_with('%') {
            "%"
        } else {
            tail.split(|c: char| !c.is_alphanumeric() && c != '_')
                .next()?
        };
        let Some((dimension, unit, factor)) = quantity_unit(&suffix.to_ascii_lowercase()) else {
            range_endpoint = Some(token.end());
            continue;
        };
        // Only a number or measurement on the same line can start a range
        // (5-10, 5s - 10s). A sign after a version or code is still a sign.
        let negative = text[..token.start()]
            .trim_end_matches(SPACING)
            .strip_suffix(['-', '−', '﹣', '－'])
            .is_some_and(|left| Some(left.trim_end_matches(SPACING).len()) != range_endpoint);
        let end = text.len() - tail.len() + suffix.len();
        if let Some(number) = scaled_decimal(raw, negative, factor) {
            // A single three-digit group can be decimal or a thousands separator.
            let grouped = raw
                .split_once(['.', ','])
                .filter(|(whole, fraction)| !whole.is_empty() && fraction.len() == 3)
                .and_then(|(whole, fraction)| {
                    scaled_decimal(&format!("{whole}{fraction}"), negative, factor)
                });
            quantities.push(Quantity {
                raw: &text[token.start()..end],
                number,
                grouped,
                unit,
                dimension,
                attribute: quantity_attribute(&text[label_start..token.start()], stopwords),
            });
        }
        label_start = end;
        range_endpoint = Some(end);
    }
    Some(quantities)
}

/// For each query quantity, only compare measurements in its own dimension.
/// A08: "30 kali" neither contradicts nor credits "30 menit". A matching
/// binding wins over repeated values, but a swapped binding still conflicts.
fn quantity_credits(
    query: &[Quantity<'_>],
    lexical_text: &str,
    doc_terms: &HashSet<String>,
    stopwords: &HashSet<&str>,
) -> Option<HashMap<String, bool>> {
    let mut credits = HashMap::new();
    if query.is_empty() {
        return Some(credits);
    }
    let document = extract_quantities(lexical_text, stopwords)?;
    for q in query {
        let mut same_dimension = false;
        let mut label_conflict = false;
        let mut equal_elsewhere = false;
        let mut matched = false;
        for d in document.iter().filter(|d| d.dimension == q.dimension) {
            same_dimension = true;
            if q.equivalent(d) {
                if q.attribute.is_none() || d.attribute.is_none() || q.attribute == d.attribute {
                    matched = true;
                    break;
                }
                equal_elsewhere = true;
            } else if q.attribute.is_some() && q.attribute == d.attribute {
                label_conflict = true;
            }
        }
        if !matched && (label_conflict || (same_dimension && !equal_elsewhere)) {
            return None;
        }
        // Use precisely the original query spelling and deduplication. A
        // shared term (e.g. "menit" in two measurements) earns credit once.
        let mut terms = extract_lexical_terms(q.raw, stopwords);
        if terms.is_empty() {
            // Both parts of "5 s" or "5%" are shorter than the lexical floor.
            terms.insert(q.raw.to_ascii_lowercase());
        }
        for term in terms {
            // A different label allows literal overlap only, never context.
            let overlap = matched || (equal_elsewhere && doc_terms.contains(&term));
            *credits.entry(term).or_insert(false) |= overlap;
        }
    }
    Some(credits)
}

/// Guards the BM25-only fallback clause (`dense_cos < min_dense_cosine`) against single-term
/// high-IDF incidental overlap on out-of-scope queries while admitting Indonesian morphological
/// stems (`normalize_id_stem`, >=5 chars) and 1-char typos (`within_edit_distance_one`, >=5 chars)
/// ONLY for non-numeric prose words, while enforcing exact matching and explicit conflict
/// rejection on versions (`v2` vs `v1`) and error codes (`ORA-01017` vs `ORA-01018`) (H9).
fn has_sufficient_bm25_lexical_coverage(
    clean_query: &str,
    query_terms: &HashSet<String>,
    query_quantities: &[Quantity<'_>],
    lexical_text: &str,
    stopwords: &HashSet<&str>,
) -> bool {
    let doc_terms = extract_lexical_terms(lexical_text, stopwords);

    // H9: Compare canonical strict error codes BEFORE hyphen-splitting so `ORA-01017` vs
    // `ORA-01018` (and space/tab variants `ORA 01017`, `TNS-12541`, `OSB-380001`, `SBL-*`)
    // are rejected immediately as explicit same-family conflicts.
    let q_strict = crate::tokens::extract_strict_tokens(clean_query);
    if !q_strict.domain_ids.is_empty() {
        let d_strict = crate::tokens::extract_strict_tokens(lexical_text);
        for q_code in &q_strict.domain_ids {
            let q_low = q_code.to_ascii_lowercase();
            if let Some(fam) = error_code_family(&q_low) {
                let doc_has_same_family = d_strict
                    .domain_ids
                    .iter()
                    .any(|d| error_code_family(&d.to_ascii_lowercase()) == Some(fam));
                if doc_has_same_family && !d_strict.domain_ids.contains(q_code) {
                    return false;
                }
            }
        }
    }

    // Explicit version conflict rejection: if query specifies `v2`/`versi 2` and doc specifies
    // `v1`/`versi 1` (with zero version overlap), reject immediately.
    let q_versions = extract_explicit_versions_for_gate(clean_query);
    let d_versions = extract_explicit_versions_for_gate(lexical_text);
    if !q_versions.is_empty() && !d_versions.is_empty() && q_versions.is_disjoint(&d_versions) {
        return false;
    }

    // Explicit error-code conflict rejection on lexical terms (defense-in-depth).
    for q in query_terms {
        if let Some(fam) = error_code_family(q) {
            let doc_has_same_family = doc_terms.iter().any(|d| error_code_family(d) == Some(fam));
            if doc_has_same_family && !doc_terms.contains(q.as_str()) {
                return false;
            }
        }
    }

    let Some(credits) = quantity_credits(query_quantities, lexical_text, &doc_terms, stopwords)
    else {
        return false;
    };
    let effective_terms: Vec<&str> = query_terms
        .iter()
        .chain(credits.keys().filter(|term| !query_terms.contains(*term)))
        .map(String::as_str)
        .filter(|t| !is_version_token(t))
        .collect();
    if effective_terms.is_empty() {
        return false;
    }
    let doc_stems: HashSet<String> = doc_terms
        .iter()
        .filter(|d| !is_exact_numeric_or_code_token(d))
        .map(|d| normalize_id_stem(d))
        .collect();
    // "Batas waktu" supplies one context word for a timeout, without
    // changing the quantity's label or granting canonical overlap.
    static BATAS_WAKTU: LazyLock<Option<regex::Regex>> =
        LazyLock::new(|| regex::Regex::new(r"(?i)\bbatas[ \t]+waktu\b").ok());
    let has_time = query_quantities
        .iter()
        .any(|q| q.dimension == Dimension::Time);
    let has_batas_waktu =
        |text: &str| has_time && BATAS_WAKTU.as_ref().is_some_and(|re| re.is_match(text));
    let timeout_alias = match (
        query_terms.contains("timeout"),
        doc_terms.contains("timeout"),
    ) {
        (true, false) if has_batas_waktu(lexical_text) => Some("timeout"),
        (false, true) if has_batas_waktu(clean_query) => Some("waktu"),
        _ => None,
    };
    let non_quantity_matched = effective_terms
        .iter()
        .filter(|t| !credits.contains_key(**t))
        .filter(|t| {
            if doc_terms.contains(**t) || timeout_alias == Some(**t) {
                return true;
            }
            // Never apply stemming or 1-char fuzzy edit distance to numbers, versions, or codes!
            if is_exact_numeric_or_code_token(t) {
                return false;
            }
            if t.len() >= 5 {
                let q_stem = normalize_id_stem(t);
                if q_stem.len() >= 4 && doc_stems.contains(&q_stem) {
                    return true;
                }
                if doc_terms.iter().any(|d| {
                    d.len() >= 5
                        && !is_exact_numeric_or_code_token(d)
                        && within_edit_distance_one(t, d)
                }) {
                    return true;
                }
            }
            false
        })
        .count();
    if non_quantity_matched == 0 {
        return false;
    }
    let matched = non_quantity_matched + credits.values().filter(|&&matched| matched).count();
    if effective_terms.len() == 1 {
        matched == 1
    } else {
        matched >= 2 && (matched.saturating_mul(5) >= effective_terms.len().saturating_mul(2))
    }
}

#[async_trait::async_trait]
pub trait SopRetriever: Send + Sync {
    async fn search(&self, req: SearchRequest) -> Result<SearchResponse, SopMemoryError>;
    /// Searches and, when `MatchStatus::Matched`, optionally expands bounded adjacent chunks
    /// (`chunk_index ± 1`, up to `MAX_ADJACENT_EXPANSION_CHUNKS`) for the top procedural SOP doc.
    async fn search_expanded(&self, req: SearchRequest) -> Result<SearchResponse, SopMemoryError> {
        self.search(req).await
    }
    async fn find_similar_active_documents(
        &self,
        caller_role: &str,
        title_text: &str,
        segment: Option<SopSegment>,
        limit: usize,
    ) -> Result<Vec<SimilarDocCandidate>, SopMemoryError>;
}

pub struct HybridRetriever<T: QdrantTransport, E: DenseEmbedder, R: Reranker> {
    config: SopMemoryConfig,
    transport: Arc<T>,
    embedder: Arc<E>,
    reranker: Arc<R>,
    expand_adjacent_chunks: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct CompositePointKey {
    doc_id: String,
    doc_version: u32,
    chunk_id: String,
}

impl CompositePointKey {
    fn from_payload(p: &ChunkPayload) -> Self {
        Self {
            doc_id: p.doc_id.clone(),
            doc_version: p.doc_version.get(),
            chunk_id: p.chunk_id.clone(),
        }
    }
}

struct FusedCandidate {
    payload: ChunkPayload,
    rrf_score: f32,
    dense_cosine: Option<f32>,
    bm25_score: f32,
    strict_domain_id_hit: bool,
}

impl<T: QdrantTransport, E: DenseEmbedder, R: Reranker> HybridRetriever<T, E, R> {
    pub fn new(
        config: SopMemoryConfig,
        transport: Arc<T>,
        embedder: Arc<E>,
        reranker: Arc<R>,
    ) -> Result<Self, SopMemoryError> {
        config.validate_for_reranker(reranker.is_enabled())?;
        if embedder.dimension() == 0 || embedder.max_length() == 0 {
            return Err(SopMemoryError::new(
                SopMemoryErrorCode::InvalidArgument,
                "embedder dimension and max_length must be > 0",
            ));
        }
        Ok(Self {
            config,
            transport,
            embedder,
            reranker,
            expand_adjacent_chunks: false,
        })
    }

    /// Enables or disables bounded adjacent-chunk expansion (`chunk_index ± 1`, max 2 chunks)
    /// for the top procedural SOP document on matched searches. Defaults to `false`.
    pub fn with_expand_adjacent_chunks(mut self, enabled: bool) -> Self {
        self.expand_adjacent_chunks = enabled;
        self
    }

    pub fn expand_adjacent_chunks_enabled(&self) -> bool {
        self.expand_adjacent_chunks
    }

    /// Bounded, post-admission context-window expansion: given an already-admitted non-empty
    /// hit list, fetches up to `MAX_ADJACENT_EXPANSION_CHUNKS` missing `chunk_index ± 1`
    /// neighbor chunks for the top-ranked `SourceType::Sop` document under identical RBAC,
    /// active-version, and segment constraints.
    ///
    /// Never weakens `NoSopMatch` gates (returns empty unchanged) and degrades gracefully to
    /// the original `hits` if the neighbor scroll fails or times out.
    pub async fn expand_adjacent_chunks(
        &self,
        req: &SearchRequest,
        hits: Vec<RetrievedChunk>,
    ) -> Result<Vec<RetrievedChunk>, SopMemoryError> {
        if hits.is_empty() {
            return Ok(hits);
        }
        let Some(top_sop) = hits.iter().find(|h| h.source_type == SourceType::Sop) else {
            return Ok(hits);
        };
        let top_doc_id = top_sop.doc_id.clone();
        let top_doc_version = top_sop.doc_version;
        let top_score_kind = top_sop.score_kind;

        let mut top_doc_indices: Vec<usize> = Vec::new();
        let mut existing_indices: HashSet<usize> = HashSet::new();
        let mut existing_chunk_ids: HashSet<String> = HashSet::new();
        let mut min_top_doc_score = f32::INFINITY;
        let mut last_top_doc_pos = 0usize;

        for (pos, hit) in hits.iter().enumerate() {
            if hit.doc_id == top_doc_id && hit.doc_version == top_doc_version {
                top_doc_indices.push(hit.chunk_index);
                existing_indices.insert(hit.chunk_index);
                existing_chunk_ids.insert(hit.chunk_id.clone());
                if hit.score.is_finite() {
                    min_top_doc_score = min_top_doc_score.min(hit.score);
                }
                last_top_doc_pos = pos;
            }
        }

        let wanted = select_adjacent_chunk_indices(&top_doc_indices, MAX_ADJACENT_EXPANSION_CHUNKS);
        if wanted.is_empty() {
            return Ok(hits);
        }

        let neighbor_filter = PointFilter {
            doc_id: Some(top_doc_id.clone()),
            doc_version_eq: Some(top_doc_version.get()),
            is_active: if req.include_inactive {
                None
            } else {
                Some(true)
            },
            role_acl_contains: Some(req.caller_role.clone()),
            segments_in: Self::build_segments(req.segment, req.include_general),
            source_type: Some(SourceType::Sop),
            chunk_indices_in: Some(wanted.clone()),
            ..Default::default()
        };
        let scroll_limit = u32::try_from(wanted.len())
            .unwrap_or(1)
            .clamp(1, MAX_ADJACENT_SCROLL_LIMIT);

        let timeout = Duration::from_millis(self.config.query_timeout_ms);
        let fetched = match tokio::time::timeout(
            timeout,
            self.transport
                .scroll_chunks(&self.config.collection, &neighbor_filter, scroll_limit),
        )
        .await
        {
            Ok(Ok(payloads)) => payloads,
            Ok(Err(err)) => {
                tracing::warn!(
                    doc_id = %top_doc_id,
                    error_code = ?err.code,
                    "adjacent chunk scroll failed; returning primary hits unchanged"
                );
                return Ok(hits);
            }
            Err(_) => {
                tracing::warn!(
                    doc_id = %top_doc_id,
                    "adjacent chunk scroll timed out; returning primary hits unchanged"
                );
                return Ok(hits);
            }
        };

        let priority_by_idx: HashMap<usize, usize> = wanted
            .iter()
            .enumerate()
            .map(|(prio, &idx)| (idx, prio))
            .collect();
        let allowed_segments = Self::build_segments(req.segment, req.include_general);
        let mut neighbors: Vec<ChunkPayload> = fetched
            .into_iter()
            .filter(|p| {
                p.doc_id == top_doc_id
                    && p.doc_version == top_doc_version
                    && p.source_type == SourceType::Sop
                    && (req.include_inactive || p.is_active)
                    && p.role_acl.iter().any(|r| r == &req.caller_role)
                    && allowed_segments
                        .as_ref()
                        .is_none_or(|segs| segs.contains(&p.segment))
                    && priority_by_idx.contains_key(&p.chunk_index)
                    && !existing_indices.contains(&p.chunk_index)
                    && !existing_chunk_ids.contains(&p.chunk_id)
            })
            .collect();

        neighbors.sort_by_key(|p| {
            (
                priority_by_idx
                    .get(&p.chunk_index)
                    .copied()
                    .unwrap_or(usize::MAX),
                p.chunk_index,
                p.chunk_id.clone(),
            )
        });
        let mut seen_new_indices: HashSet<usize> = HashSet::new();
        neighbors.retain(|p| seen_new_indices.insert(p.chunk_index));
        neighbors.truncate(MAX_ADJACENT_EXPANSION_CHUNKS);

        if neighbors.is_empty() {
            return Ok(hits);
        }

        let base_score = if min_top_doc_score.is_finite() {
            if min_top_doc_score > 0.0 {
                min_top_doc_score * 0.99
            } else {
                min_top_doc_score - 0.01
            }
        } else {
            0.0
        };
        let expanded_chunks: Vec<RetrievedChunk> = neighbors
            .into_iter()
            .enumerate()
            .map(|(offset, payload)| {
                let score = base_score - (offset as f32) * 0.0001;
                Self::to_retrieved_chunk(payload, score, top_score_kind)
            })
            .collect();

        let insert_at = last_top_doc_pos.saturating_add(1).min(hits.len());
        let mut merged = Vec::with_capacity(hits.len().saturating_add(expanded_chunks.len()));
        let mut iter = hits.into_iter();
        merged.extend(iter.by_ref().take(insert_at));
        merged.extend(expanded_chunks);
        merged.extend(iter);
        Ok(merged)
    }

    async fn embed_query_checked(
        &self,
        clean_query: &str,
    ) -> Result<(Vec<f32>, Option<bool>), SopMemoryError> {
        let timeout = Duration::from_millis(self.config.query_timeout_ms);
        let inputs = vec![clean_query.to_string()];
        let (mut vecs, cache_hit) =
            tokio::time::timeout(timeout, self.embedder.embed_with_cache_info(&inputs))
                .await
                .map_err(|_| {
                    SopMemoryError::new(
                        SopMemoryErrorCode::EmbeddingFailed,
                        "query embedding timed out",
                    )
                })??;
        let expected_dim = self.embedder.dimension();
        if vecs.len() != 1 {
            return Err(SopMemoryError::new(
                SopMemoryErrorCode::EmbeddingFailed,
                "query embedder did not return exactly 1 vector",
            ));
        }
        let q_vec = vecs.remove(0);
        if q_vec.len() != expected_dim || q_vec.iter().any(|x| !x.is_finite()) {
            return Err(SopMemoryError::new(
                SopMemoryErrorCode::EmbeddingFailed,
                "query embedder returned wrong dimension or non-finite values",
            ));
        }
        Ok((q_vec, cache_hit))
    }

    fn build_segments(
        segment: Option<SopSegment>,
        include_general: bool,
    ) -> Option<Vec<SopSegment>> {
        segment.map(|s| {
            if include_general && s != SopSegment::General {
                vec![s, SopSegment::General]
            } else {
                vec![s]
            }
        })
    }

    async fn execute_hybrid_pipeline(
        &self,
        clean_query: &str,
        base_filter: PointFilter,
        prefetch_limit: u64,
        include_inactive: bool,
    ) -> Result<(Vec<FusedCandidate>, RetrievalTimings), SopMemoryError> {
        let strict: StrictTokens = extract_strict_tokens(clean_query);
        let embed_started = Instant::now();
        let (q_vec, embed_cache_hit) = self.embed_query_checked(clean_query).await?;
        let embed_ms = elapsed_ms(embed_started);
        let mut timings = RetrievalTimings {
            embed_ms,
            embed_cache_hit,
            ..Default::default()
        };

        let mut legs = Vec::with_capacity(3);
        // Leg A: Dense semantic search
        legs.push(QueryLeg::Dense {
            vector: q_vec.clone(),
            filter: base_filter.clone(),
            limit: prefetch_limit,
        });
        // Leg B: BM25 full-text search returning named "dense" vector for exact Rust cosine on BM25-only hits
        legs.push(QueryLeg::Bm25 {
            text: clean_query.to_string(),
            filter: base_filter.clone(),
            limit: prefetch_limit,
            return_dense_vector: true,
        });
        // Leg C: Vector-ranked strict_tokens search (NEVER unranked UUID order!)
        if !strict.is_empty() {
            let mut strict_filter = base_filter;
            strict_filter.strict_tokens_any = Some(strict.all_tokens());
            legs.push(QueryLeg::StrictVector {
                vector: q_vec.clone(),
                filter: strict_filter,
                limit: prefetch_limit,
            });
        }

        let expected_legs = legs.len();
        let timeout = Duration::from_millis(self.config.query_timeout_ms);
        let qdrant_started = Instant::now();
        let batch = tokio::time::timeout(
            timeout,
            self.transport.query_batch(&self.config.collection, legs),
        )
        .await
        .map_err(|_| {
            SopMemoryError::new(
                SopMemoryErrorCode::QdrantUnavailable,
                "Qdrant query_batch timed out",
            )
        })??;
        let qdrant_batch_ms = elapsed_ms(qdrant_started);

        if batch.len() != expected_legs {
            return Err(SopMemoryError::new(
                SopMemoryErrorCode::QdrantUnavailable,
                "Qdrant query_batch returned unexpected leg count",
            ));
        }
        let leg_counts: Vec<usize> = batch.iter().map(Vec::len).collect();
        let leg_hits = |idx: usize| -> u16 {
            leg_counts
                .get(idx)
                .copied()
                .map(|n| u16::try_from(n).unwrap_or(u16::MAX))
                .unwrap_or(0)
        };
        timings.qdrant_batch_ms = qdrant_batch_ms;
        timings.qdrant_legs_count = u8::try_from(expected_legs).unwrap_or(u8::MAX);
        timings.dense_hits = leg_hits(0);
        timings.bm25_hits = leg_hits(1);
        timings.strict_hits = leg_hits(2);

        let rrf_started = Instant::now();
        let domain_set: HashSet<&str> = strict.domain_ids.iter().map(String::as_str).collect();
        let rrf_k = self.config.rrf_k;

        let mut acc: HashMap<CompositePointKey, FusedCandidate> = HashMap::new();

        for (leg_idx, leg_hits) in batch.into_iter().enumerate() {
            for (rank, hit) in leg_hits.into_iter().enumerate() {
                if !hit.score.is_finite() {
                    continue;
                }
                let rrf_contrib = 1.0 / (rrf_k + (rank + 1) as f32);
                let key = CompositePointKey::from_payload(&hit.payload);

                let domain_hit = !domain_set.is_empty()
                    && hit
                        .payload
                        .strict_tokens
                        .iter()
                        .any(|t| domain_set.contains(t.as_str()));

                let entry = acc.entry(key).or_insert_with(|| FusedCandidate {
                    payload: hit.payload,
                    rrf_score: 0.0,
                    dense_cosine: None,
                    bm25_score: 0.0,
                    strict_domain_id_hit: false,
                });
                entry.rrf_score += rrf_contrib;
                entry.strict_domain_id_hit |= domain_hit;

                match leg_idx {
                    0 | 2 => {
                        entry.dense_cosine = Some(match entry.dense_cosine {
                            Some(prev) => prev.max(hit.score),
                            None => hit.score,
                        });
                    }
                    1 => {
                        entry.bm25_score = entry.bm25_score.max(hit.score);
                        if entry.dense_cosine.is_none() {
                            if let Some(ref vec) = hit.dense_vector {
                                let cos = cosine_similarity(&q_vec, vec);
                                entry.dense_cosine = Some(cos);
                            }
                        }
                    }
                    _ => {}
                }
            }
        }

        // Admission gate §4.3 + U2 OOS DomainPack guard + BM25 lexical-coverage guard
        // (ALWAYS runs before optional reranker!).
        let stopwords: HashSet<&str> = custom_stopwords().iter().copied().collect();
        let query_terms = extract_lexical_terms(clean_query, &stopwords);
        let query_quantities = extract_quantities(clean_query, &stopwords);
        let mut admitted: Vec<FusedCandidate> = acc
            .into_values()
            .filter(|c| {
                let dense_cos = c.dense_cosine.unwrap_or(f32::NEG_INFINITY);
                let bm25_covered = || {
                    let Some(quantities) = &query_quantities else {
                        return false;
                    };
                    has_sufficient_bm25_lexical_coverage(
                        clean_query,
                        &query_terms,
                        quantities,
                        &c.payload.lexical_text,
                        &stopwords,
                    )
                };
                match c.payload.source_type {
                    SourceType::Sop => {
                        dense_cos >= self.config.min_dense_cosine
                            || c.strict_domain_id_hit
                            || (c.bm25_score >= self.config.min_bm25_solo_score
                                && dense_cos >= self.config.min_lexical_floor_cosine
                                && bm25_covered())
                    }
                    SourceType::DomainPack => {
                        dense_cos >= self.config.min_domain_pack_dense_cosine
                            || c.strict_domain_id_hit
                            || (c.bm25_score >= self.config.min_bm25_solo_score
                                && dense_cos >= self.config.min_domain_pack_lexical_floor_cosine
                                && bm25_covered())
                    }
                }
            })
            .collect();

        let query_intents = extract_lifecycle_intents(&query_terms, true);
        for candidate in &mut admitted {
            let mult = title_and_intent_multiplier(
                &query_terms,
                &query_intents,
                &candidate.payload,
                &stopwords,
            );
            candidate.rrf_score *= mult;
        }

        admitted.sort_by(|a, b| {
            b.rrf_score
                .total_cmp(&a.rrf_score)
                .then_with(|| b.payload.doc_version.cmp(&a.payload.doc_version))
                .then_with(|| a.payload.doc_id.cmp(&b.payload.doc_id))
                .then_with(|| a.payload.chunk_id.cmp(&b.payload.chunk_id))
        });

        // Highest-version collapse ONLY when include_inactive == false (retaining ALL chunks of max version)
        if !include_inactive {
            let mut max_ver_by_doc: HashMap<String, u32> = HashMap::new();
            for c in &admitted {
                let ver = c.payload.doc_version.get();
                max_ver_by_doc
                    .entry(c.payload.doc_id.clone())
                    .and_modify(|m| {
                        if ver > *m {
                            *m = ver;
                        }
                    })
                    .or_insert(ver);
            }
            admitted.retain(|c| {
                max_ver_by_doc
                    .get(&c.payload.doc_id)
                    .map(|&m| c.payload.doc_version.get() == m)
                    .unwrap_or(false)
            });
        }

        timings.rrf_admission_ms = elapsed_ms(rrf_started);
        Ok((admitted, timings))
    }

    fn to_retrieved_chunk(p: ChunkPayload, score: f32, score_kind: ScoreKind) -> RetrievedChunk {
        RetrievedChunk {
            chunk_id: p.chunk_id,
            chunk_index: p.chunk_index,
            doc_id: p.doc_id,
            source_filename: p.source_filename,
            segment: p.segment,
            source_type: p.source_type,
            doc_version: p.doc_version,
            is_active: p.is_active,
            valid_from: p.valid_from,
            valid_until: p.valid_until,
            section_path: p.section_path,
            section_heading: p.section_heading,
            content: p.content,
            content_sha256: p.content_sha256,
            has_code_or_cli: p.has_code_or_cli,
            asset_ids: p.asset_ids,
            asset_captions: p.asset_captions,
            score,
            score_kind,
            source_span: p.source_span,
        }
    }
}

#[async_trait::async_trait]
impl<T: QdrantTransport, E: DenseEmbedder, R: Reranker> SopRetriever for HybridRetriever<T, E, R> {
    async fn search(&self, req: SearchRequest) -> Result<SearchResponse, SopMemoryError> {
        // Fail-closed runtime reranker guard
        if self.reranker.is_enabled() && self.config.min_rerank_score.is_none() {
            return Err(SopMemoryError::new(
                SopMemoryErrorCode::InvalidArgument,
                "min_rerank_score must be Some(finite) when reranker is enabled",
            ));
        }

        if req.query.trim().is_empty() {
            return Err(SopMemoryError::new(
                SopMemoryErrorCode::EmptyQuery,
                "search query must not be empty",
            ));
        }
        if req.caller_role.is_empty() || req.caller_role != req.caller_role.trim() {
            return Err(SopMemoryError::new(
                SopMemoryErrorCode::InvalidRoleAcl,
                "caller_role must be non-empty and trimmed",
            ));
        }
        if req.include_inactive && req.caller_role != ADMIN_ROLE {
            return Err(SopMemoryError::new(
                SopMemoryErrorCode::UnauthorizedInactiveAccess,
                "only admin_sop may search inactive SOP versions",
            ));
        }

        let started = Instant::now();
        let clean_query = crate::normalize_ncx_query(&scrub_secrets(req.query.trim()));
        let strict_token_count = extract_strict_tokens(&clean_query).all_tokens().len();
        let top_k = req.top_k.clamp(1, 20);
        let prefetch_limit = (top_k * 10).max(50) as u64;

        let base_filter = PointFilter {
            is_active: if req.include_inactive {
                None
            } else {
                Some(true)
            },
            role_acl_contains: Some(req.caller_role.clone()),
            segments_in: Self::build_segments(req.segment, req.include_general),
            source_type: req.source_type,
            ..Default::default()
        };

        let (mut admitted, mut timings) = self
            .execute_hybrid_pipeline(
                &clean_query,
                base_filter,
                prefetch_limit,
                req.include_inactive,
            )
            .await?;

        let admitted_count = admitted.len();
        if admitted.is_empty() {
            timings.total_ms = elapsed_ms(started);
            tracing::info!(
                elapsed_ms = started.elapsed().as_millis() as u64,
                status = "no_sop_match",
                admitted_count = 0usize,
                hit_count = 0usize,
                strict_token_count,
                reranker_enabled = self.reranker.is_enabled(),
                embed_ms = timings.embed_ms,
                qdrant_batch_ms = timings.qdrant_batch_ms,
                rrf_admission_ms = timings.rrf_admission_ms,
                "hybrid_retrieval_completed"
            );
            return Ok(SearchResponse {
                status: MatchStatus::NoSopMatch,
                hits: vec![],
                timings,
            });
        }

        let rerank_started = Instant::now();
        let hits: Vec<RetrievedChunk> = if self.reranker.is_enabled() {
            let min_rerank = self.config.min_rerank_score.ok_or_else(|| {
                SopMemoryError::new(
                    SopMemoryErrorCode::InvalidArgument,
                    "min_rerank_score missing for enabled reranker",
                )
            })?;
            let max_cands = self.config.rerank_candidates.clamp(1, 20);
            admitted.truncate(max_cands);
            let docs: Vec<String> = admitted
                .iter()
                .map(|c| c.payload.lexical_text.clone())
                .collect();
            let timeout = Duration::from_millis(self.config.query_timeout_ms);
            let scores = tokio::time::timeout(timeout, self.reranker.score(&clean_query, &docs))
                .await
                .map_err(|_| {
                    SopMemoryError::new(SopMemoryErrorCode::RerankFailed, "reranker timed out")
                })??;
            if scores.len() != docs.len() || scores.iter().any(|s| !s.is_finite()) {
                return Err(SopMemoryError::new(
                    SopMemoryErrorCode::RerankFailed,
                    "reranker returned mismatched length or non-finite scores",
                ));
            }
            let stopwords_rerank: HashSet<&str> = custom_stopwords().iter().copied().collect();
            let query_terms_rerank = extract_lexical_terms(&clean_query, &stopwords_rerank);
            let query_intents_rerank = extract_lifecycle_intents(&query_terms_rerank, true);
            let mut reranked: Vec<(ChunkPayload, f32, f32)> = admitted
                .into_iter()
                .zip(scores)
                .filter(|(_, s)| *s >= min_rerank)
                .map(|(c, s)| {
                    let mult = title_and_intent_multiplier(
                        &query_terms_rerank,
                        &query_intents_rerank,
                        &c.payload,
                        &stopwords_rerank,
                    );
                    (c.payload, s, mult)
                })
                .collect();
            reranked.sort_by(|a, b| {
                // Pure tie-break (M3): order strictly by primary calibrated reranker score first;
                // only use lifecycle-intent multiplier to break exact score ties.
                b.1.total_cmp(&a.1)
                    .then_with(|| b.2.total_cmp(&a.2))
                    .then_with(|| b.0.doc_version.cmp(&a.0.doc_version))
                    .then_with(|| a.0.doc_id.cmp(&b.0.doc_id))
                    .then_with(|| a.0.chunk_id.cmp(&b.0.chunk_id))
            });
            let selected = apply_per_doc_diversity_cap(reranked, top_k, 3, |(p, _, _)| &p.doc_id);
            selected
                .into_iter()
                .map(|(p, s, _)| Self::to_retrieved_chunk(p, s, ScoreKind::Reranker))
                .collect()
        } else {
            // Apply a soft per-document diversity cap (max 3 chunks per doc_id when top_k >= 4)
            // so multi-slide PPTX/DOCX procedures retain enough consecutive steps for small LLMs
            // while still reserving slots for companion SOPs and Domain Pack context.
            let selected = apply_per_doc_diversity_cap(admitted, top_k, 3, |c| &c.payload.doc_id);
            selected
                .into_iter()
                .map(|c| Self::to_retrieved_chunk(c.payload, c.rrf_score, ScoreKind::Rrf))
                .collect()
        };
        if self.reranker.is_enabled() {
            timings.rerank_ms = elapsed_ms(rerank_started);
        }

        let status = if hits.is_empty() {
            MatchStatus::NoSopMatch
        } else {
            MatchStatus::Matched
        };
        let expand_started = Instant::now();
        let hits = if self.expand_adjacent_chunks && matches!(status, MatchStatus::Matched) {
            self.expand_adjacent_chunks(&req, hits).await?
        } else {
            hits
        };
        if self.expand_adjacent_chunks {
            timings.adjacent_expand_ms = elapsed_ms(expand_started);
        }
        timings.total_ms = elapsed_ms(started);
        let top_score = hits.first().map(|h| h.score).unwrap_or(0.0);
        tracing::info!(
            elapsed_ms = started.elapsed().as_millis() as u64,
            status = if matches!(status, MatchStatus::Matched) {
                "matched"
            } else {
                "no_sop_match"
            },
            admitted_count,
            hit_count = hits.len(),
            strict_token_count,
            reranker_enabled = self.reranker.is_enabled(),
            top_score,
            embed_ms = timings.embed_ms,
            embed_cache_hit = ?timings.embed_cache_hit,
            qdrant_batch_ms = timings.qdrant_batch_ms,
            rrf_admission_ms = timings.rrf_admission_ms,
            rerank_ms = timings.rerank_ms,
            adjacent_expand_ms = timings.adjacent_expand_ms,
            "hybrid_retrieval_completed"
        );
        Ok(SearchResponse {
            status,
            hits,
            timings,
        })
    }

    async fn search_expanded(&self, req: SearchRequest) -> Result<SearchResponse, SopMemoryError> {
        let mut resp = self.search(req.clone()).await?;
        if !self.expand_adjacent_chunks && matches!(resp.status, MatchStatus::Matched) {
            let expand_started = Instant::now();
            resp.hits = self.expand_adjacent_chunks(&req, resp.hits).await?;
            resp.timings.adjacent_expand_ms = elapsed_ms(expand_started);
            resp.timings.total_ms = resp
                .timings
                .total_ms
                .saturating_add(resp.timings.adjacent_expand_ms);
        }
        Ok(resp)
    }

    async fn find_similar_active_documents(
        &self,
        caller_role: &str,
        title_text: &str,
        segment: Option<SopSegment>,
        limit: usize,
    ) -> Result<Vec<SimilarDocCandidate>, SopMemoryError> {
        if caller_role.is_empty() || caller_role != caller_role.trim() {
            return Err(SopMemoryError::new(
                SopMemoryErrorCode::InvalidRoleAcl,
                "caller_role must be non-empty and trimmed",
            ));
        }
        if caller_role != ADMIN_ROLE {
            return Err(SopMemoryError::new(
                SopMemoryErrorCode::Unauthorized,
                "only admin_sop may query similar active documents",
            ));
        }
        if title_text.trim().is_empty() {
            return Err(SopMemoryError::new(
                SopMemoryErrorCode::EmptyQuery,
                "title_text must not be empty",
            ));
        }
        if limit == 0 {
            return Ok(vec![]);
        }

        let clamped_limit = limit.min(20);
        let prefetch_limit = (clamped_limit * 8).max(40) as u64;
        let clean_title = scrub_secrets(title_text.trim());

        let base_filter = PointFilter {
            is_active: Some(true),
            role_acl_contains: Some(ADMIN_ROLE.to_string()),
            segments_in: Self::build_segments(segment, true),
            source_type: Some(SourceType::Sop),
            ..Default::default()
        };

        let (admitted, _timings) = self
            .execute_hybrid_pipeline(&clean_title, base_filter, prefetch_limit, false)
            .await?;

        let mut best_by_doc: HashMap<String, SimilarDocCandidate> = HashMap::new();
        for c in admitted {
            let p = c.payload;
            let cand = SimilarDocCandidate {
                doc_id: p.doc_id.clone(),
                source_filename: p.source_filename,
                segment: p.segment,
                doc_version: p.doc_version,
                valid_from: p.valid_from,
                score: c.rrf_score,
            };
            best_by_doc
                .entry(p.doc_id)
                .and_modify(|existing| {
                    if cand.score > existing.score {
                        *existing = cand.clone();
                    }
                })
                .or_insert(cand);
        }

        let mut out: Vec<SimilarDocCandidate> = best_by_doc.into_values().collect();
        out.sort_by(|a, b| {
            b.score
                .total_cmp(&a.score)
                .then_with(|| a.doc_id.cmp(&b.doc_id))
        });
        out.truncate(clamped_limit);
        Ok(out)
    }
}

#[cfg(test)]
mod adjacent_window_tests {
    use super::*;

    #[test]
    fn select_adjacent_chunk_indices_bridges_gaps_bounds_results_and_skips_contiguous() {
        assert!(select_adjacent_chunk_indices(&[], 2).is_empty());
        assert!(select_adjacent_chunk_indices(&[2], 0).is_empty());

        // Single chunk at index 2 -> fetches 3 and 1 (capped at 2).
        assert_eq!(select_adjacent_chunk_indices(&[2], 2), vec![3, 1]);

        // Single chunk at index 0 -> no underflow, only fetches 1.
        assert_eq!(select_adjacent_chunk_indices(&[0], 2), vec![1]);

        // Exact 1-chunk gap [1, 3] -> bridges 2 first, then next neighbor.
        let bridged = select_adjacent_chunk_indices(&[1, 3], 2);
        assert_eq!(bridged.len(), 2);
        assert_eq!(bridged[0], 2);

        // 2-chunk gap [0, 3] -> bridges 1 and 2.
        assert_eq!(select_adjacent_chunk_indices(&[0, 3], 2), vec![1, 2]);

        // Multi-gap [0, 2, 4] -> bridges both 1 and 3, strictly capped at 2.
        assert_eq!(select_adjacent_chunk_indices(&[0, 2, 4], 10), vec![1, 3]);

        // Already contiguous 3-chunk window [0, 1, 2] -> zero extra fetches.
        assert!(select_adjacent_chunk_indices(&[0, 1, 2], 2).is_empty());
    }

    #[tokio::test]
    async fn hybrid_search_populates_phase_timings_and_embed_cache_hit_flag() {
        use crate::embedder::{CachedDenseEmbedder, EmbeddingCacheConfig};
        use crate::reranker::NoopReranker;
        use crate::transport::{
            CollectionSchemaInfo, PayloadIndexSpec, PayloadUpdate, ScoredChunkHit, StoredPoint,
        };
        use chrono::Utc;
        use std::num::NonZeroU32;
        use std::sync::atomic::{AtomicUsize, Ordering};

        struct StubEmbedder {
            calls: AtomicUsize,
        }

        #[async_trait::async_trait]
        impl DenseEmbedder for StubEmbedder {
            fn dimension(&self) -> usize {
                4
            }
            fn max_length(&self) -> usize {
                128
            }
            async fn embed(&self, texts: &[String]) -> Result<Vec<Vec<f32>>, SopMemoryError> {
                self.calls.fetch_add(1, Ordering::SeqCst);
                tokio::time::sleep(Duration::from_millis(5)).await;
                Ok(texts.iter().map(|_| vec![0.5, 0.5, 0.5, 0.5]).collect())
            }
        }

        struct StubTransport {
            payload: ChunkPayload,
        }

        #[async_trait::async_trait]
        impl QdrantTransport for StubTransport {
            async fn health_check(&self, _collection: &str) -> Result<(), SopMemoryError> {
                Ok(())
            }
            async fn collection_schema(
                &self,
                _collection: &str,
            ) -> Result<Option<CollectionSchemaInfo>, SopMemoryError> {
                Ok(None)
            }
            async fn create_collection(
                &self,
                _collection: &str,
                _dense_dim: u64,
            ) -> Result<(), SopMemoryError> {
                Ok(())
            }
            async fn create_payload_index(
                &self,
                _collection: &str,
                _spec: PayloadIndexSpec,
            ) -> Result<(), SopMemoryError> {
                Ok(())
            }
            async fn max_doc_version(
                &self,
                _collection: &str,
                _doc_id: &str,
                _active_only: bool,
            ) -> Result<Option<NonZeroU32>, SopMemoryError> {
                Ok(None)
            }
            async fn upsert_points(
                &self,
                _collection: &str,
                _points: Vec<StoredPoint>,
            ) -> Result<(), SopMemoryError> {
                Ok(())
            }
            async fn count_points(
                &self,
                _collection: &str,
                _filter: &PointFilter,
            ) -> Result<u64, SopMemoryError> {
                Ok(1)
            }
            async fn set_payload(
                &self,
                _collection: &str,
                _filter: &PointFilter,
                _update: &PayloadUpdate,
            ) -> Result<(), SopMemoryError> {
                Ok(())
            }
            async fn delete_points(
                &self,
                _collection: &str,
                _filter: &PointFilter,
            ) -> Result<(), SopMemoryError> {
                Ok(())
            }
            async fn query_batch(
                &self,
                _collection: &str,
                legs: Vec<QueryLeg>,
            ) -> Result<Vec<Vec<ScoredChunkHit>>, SopMemoryError> {
                tokio::time::sleep(Duration::from_millis(5)).await;
                Ok(legs
                    .into_iter()
                    .map(|leg| match leg {
                        QueryLeg::Dense { .. } => vec![ScoredChunkHit {
                            payload: self.payload.clone(),
                            score: 0.92,
                            dense_vector: None,
                        }],
                        QueryLeg::Bm25 { .. } => vec![ScoredChunkHit {
                            payload: self.payload.clone(),
                            score: 5.2,
                            dense_vector: Some(vec![0.5, 0.5, 0.5, 0.5]),
                        }],
                        QueryLeg::StrictVector { .. } => vec![ScoredChunkHit {
                            payload: self.payload.clone(),
                            score: 0.91,
                            dense_vector: None,
                        }],
                    })
                    .collect())
            }
        }

        let payload = ChunkPayload {
            revision_seq: 1,
            chunk_id: "doc-perf:v1:0".to_string(),
            chunk_index: 0,
            doc_id: "doc-perf".to_string(),
            source_filename: "sop_ebis_perf.docx".to_string(),
            source_file_sha256: "a".repeat(64),
            segment: SopSegment::Ebis,
            source_type: SourceType::Sop,
            doc_version: NonZeroU32::new(1).expect("nz"),
            is_active: true,
            valid_from: Utc::now(),
            valid_until: None,
            role_acl: vec!["user_kantor".to_string()],
            section_path: vec!["Troubleshooting".to_string()],
            section_heading: "Error ORA-00942".to_string(),
            content: "Periksa tabel S_INV_PROF saat ORA-00942 muncul.".to_string(),
            has_code_or_cli: false,
            oversized_atomic_split: false,
            asset_ids: Vec::new(),
            asset_captions: Vec::new(),
            content_sha256: "b".repeat(64),
            lexical_text: "Error ORA-00942 Periksa tabel S_INV_PROF".to_string(),
            strict_tokens: vec!["ORA-00942".to_string()],
            ingest_run_id: "run-1".to_string(),
            source_span: None,
        };

        let cached = Arc::new(
            CachedDenseEmbedder::new(
                StubEmbedder {
                    calls: AtomicUsize::new(0),
                },
                EmbeddingCacheConfig::default(),
            )
            .expect("cached embedder"),
        );
        let retriever = HybridRetriever::new(
            SopMemoryConfig::default(),
            Arc::new(StubTransport { payload }),
            Arc::clone(&cached),
            Arc::new(NoopReranker),
        )
        .expect("retriever");

        let mut req = SearchRequest::new("Error ORA-00942 pada tabel S_INV_PROF", "user_kantor");
        req.segment = Some(SopSegment::Ebis);

        let cold = retriever.search(req.clone()).await.expect("cold search");
        assert_eq!(cold.status, MatchStatus::Matched);
        assert_eq!(cold.timings.embed_cache_hit, Some(false));
        assert_eq!(cold.timings.qdrant_legs_count, 3);
        assert_eq!(cold.timings.dense_hits, 1);
        assert_eq!(cold.timings.bm25_hits, 1);
        assert_eq!(cold.timings.strict_hits, 1);
        assert!(
            cold.timings.embed_ms >= 1,
            "cold embed_ms={}",
            cold.timings.embed_ms
        );
        assert!(
            cold.timings.qdrant_batch_ms >= 1,
            "qdrant_batch_ms={}",
            cold.timings.qdrant_batch_ms
        );
        assert_eq!(cold.timings.rerank_ms, 0);
        assert_eq!(cold.timings.adjacent_expand_ms, 0);
        assert!(cold.timings.total_ms >= cold.timings.qdrant_batch_ms);

        let warm = retriever.search(req).await.expect("warm search");
        assert_eq!(warm.status, MatchStatus::Matched);
        assert_eq!(warm.timings.embed_cache_hit, Some(true));
        assert_eq!(warm.timings.qdrant_legs_count, 3);
        assert_eq!(warm.timings.dense_hits, 1);
        assert_eq!(warm.timings.bm25_hits, 1);
        assert_eq!(warm.timings.strict_hits, 1);
    }
}
