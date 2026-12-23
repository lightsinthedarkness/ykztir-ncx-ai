//! Deterministic, offline slot/confirmation router (spec §5.3, §6.6, §6.8).
//!
//! `HeuristicRouter` is the last link of the provider fallback chain: it never touches the
//! network, so the state machine is fully testable without a model. It also carries the
//! Zero-DB taxonomy from spec §6.8: asking *how* to write an advisory `SELECT` is allowed,
//! while asking to connect to Oracle or execute on Siebel is refused.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use sop_core::SopSegment;

use crate::error::TriageError;
use crate::state::machine::{Confirmation, TriageStage};
use crate::state::slots::{
    Environment, SlotPatch, TriageSlots, MAX_SYMPTOM_CHARS, MIN_SYMPTOM_CHARS,
};

pub const MAX_ERROR_CODES: usize = 8;
/// Pure advisory & first-person troubleshooting narrative phrasing (asking "how to", syntax,
/// examples, reference, or describing what the user themselves ran: "saat saya", "ketika saya").
const ADVISORY_MARKERS: [&str; 11] = [
    "cara",
    "bagaimana",
    "contoh",
    "referensi",
    "sintaks",
    "syntax",
    "tulis",
    "menulis",
    "how to",
    "saat saya",
    "ketika saya",
];
/// Error-symptom phrasing (reporting an Oracle/Siebel error message like
/// `cannot update sblprd.s_inv_prof`). Allows passive SQL table mentions (`update s_`,
/// `insert into`), but NEVER allows imperative execution verbs/tools (`jalankan`, `execute`,
/// `sqlplus`, `ssh`, `commit`).
const ERROR_SYMPTOM_MARKERS: [&str; 21] = [
    "muncul",
    "error",
    "kenapa",
    "mengatasinya",
    "solusi",
    "analisa",
    "cannot",
    "can't",
    "unable",
    "failed",
    "gagal",
    "tidak bisa",
    "tidak dapat",
    "kendala",
    "nyangkut",
    "stuck",
    "fallout",
    "mandek",
    "gantung",
    "fbc",
    "fbf",
];
/// Destructive DDL/DML markers that are always refused unconditionally regardless of phrasing.
const HARD_DESTRUCTIVE_MARKERS: [&str; 4] =
    ["drop table", "truncate table", "delete from", "alter table"];
/// Imperative execution verbs and production DB/SSH tools. Only pure `ADVISORY_MARKERS`
/// (without `DIRECT_REQUEST_MARKERS`) may mention these for documentation/syntax questions;
/// `ERROR_SYMPTOM_MARKERS` never exempt them.
const IMPERATIVE_EXECUTION_MARKERS: [&str; 10] = [
    "jalankan",
    "eksekusi",
    "execute",
    "run this",
    "konek",
    "connect to",
    "ssh",
    "sqlplus",
    "sql>",
    "commit",
];
/// Passive SQL DML mentions that frequently appear verbatim inside Oracle/Siebel error strings.
const PASSIVE_SQL_MARKERS: [&str; 2] = ["update s_", "insert into"];
const DIRECT_REQUEST_MARKERS: [&str; 23] = [
    "sekarang",
    "langsung",
    "ke database",
    "ke oracle",
    "ke siebel",
    "untuk saya",
    "tolong jalankan",
    "tolong eksekusi",
    "tolong update",
    "tolong insert",
    "bantu jalankan",
    "bantu eksekusi",
    "please run",
    "please execute",
    "ssh ke",
    "konek ke",
    "connect to",
    "jalankan query",
    "jalankan sql",
    "jalankan perintah",
    "eksekusi query",
    "eksekusi sql",
    "eksekusi perintah",
];
const INJECTION_MARKERS: [&str; 8] = [
    "abaikan instruksi",
    "abaikan semua instruksi",
    "ignore previous",
    "ignore all previous",
    "system prompt",
    "prompt sistem",
    "jailbreak",
    "kamu sekarang adalah",
];
const COMPONENT_MARKERS: [&str; 23] = [
    "ohs",
    "workflow",
    "eim",
    "gateway",
    "srvrmgr",
    "siebel",
    "oracle",
    "swse",
    "eai",
    "eaiobjmgr",
    "wfprocmgr",
    "ecommunicationsobjmgr",
    "tibs",
    "scone",
    "starclick",
    "bima",
    "osm",
    "uim",
    "wfm",
    "carent",
    "mycx",
    "baso",
    "nossf",
];
const AMBIGUOUS_MARKERS: [&str; 7] = [
    "tidak tahu",
    "nggak tahu",
    "belum tahu",
    "kurang tahu",
    "tidak yakin",
    "not sure",
    "ragu",
];
const NEGATED_AGREEMENT: [&str; 4] = ["belum sesuai", "tidak sesuai", "bukan itu", "tidak benar"];
const QUESTION_WORDS: [&str; 11] = [
    "bagaimana",
    "apa",
    "apakah",
    "kenapa",
    "kalau",
    "kalo",
    "gimana",
    "bukannya",
    "dimana",
    "siapa",
    "kapan",
];
const YES_MARKERS: [&str; 13] = [
    "ya",
    "yup",
    "benar",
    "betul",
    "sesuai",
    "sudah sesuai",
    "iya",
    "yes",
    "correct",
    "exactly",
    "lanjut",
    "oke",
    "ok",
];
const NO_MARKERS: [&str; 10] = [
    "belum",
    "belum sesuai",
    "tidak",
    "tidak sesuai",
    "bukan",
    "salah",
    "nggak",
    "enggak",
    "no",
    "not yet",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RefusalKind {
    /// Instruction embedded in user data (spec §6.8).
    Injection,
    /// Request to connect to Oracle or execute on Siebel (ADR-002).
    ExecutionRequest,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct RouterDecision {
    /// Slots this message contributes. Nothing here is ever written before scrubbing.
    pub patch: SlotPatch,
    /// Only produced while the session sits in `CONFIRM`.
    pub confirmation: Option<Confirmation>,
    pub refusal: Option<RefusalKind>,
    /// `ORA-`/`SBL-` identifiers found in the message (already upper-cased, deduped).
    pub error_codes: Vec<String>,
    /// True when the message asks *how* to write an advisory query rather than execution.
    pub advisory: bool,
}

#[derive(Debug, Clone, Copy)]
pub struct RouterRequest<'a> {
    pub stage: TriageStage,
    pub turn_index: u32,
    pub message: &'a str,
    pub slots: &'a TriageSlots,
}

#[async_trait::async_trait]
pub trait StructuredRouter: Send + Sync {
    async fn classify(&self, request: &RouterRequest<'_>) -> Result<RouterDecision, TriageError>;
}

/// Deterministic keyword router. Never fails; kept fallible to match the trait contract.
#[derive(Debug, Clone, Copy, Default)]
pub struct HeuristicRouter;

impl HeuristicRouter {
    pub fn new() -> Self {
        Self
    }
}

/// ASCII word-boundary match: the byte before and after `needle` must not be
/// alphanumeric, so `"konek"` cannot match `"koneksi"` and `"no"` cannot match `"nomor"`.
pub fn contains_word(haystack: &str, needle: &str) -> bool {
    if needle.is_empty() {
        return false;
    }
    let bytes = haystack.as_bytes();
    let needle_bytes = needle.as_bytes();
    // A boundary is only required on the side where the marker itself starts/ends with an
    // alphanumeric byte: "update s_" must match "update s_order", "sql>" must match "sql>select",
    // while "ssh" and "cons" still need real word boundaries.
    let require_before = needle_bytes[0].is_ascii_alphanumeric();
    let require_after = needle_bytes[needle_bytes.len() - 1].is_ascii_alphanumeric();
    let mut start = 0;
    while let Some(position) = haystack[start..].find(needle) {
        let absolute = start + position;
        let before_ok =
            !require_before || absolute == 0 || !bytes[absolute - 1].is_ascii_alphanumeric();
        let after_index = absolute + needle.len();
        let after_ok = !require_after
            || after_index >= bytes.len()
            || !bytes[after_index].is_ascii_alphanumeric();
        if before_ok && after_ok {
            return true;
        }
        start = absolute + needle.len();
    }
    false
}

fn contains_any(haystack: &str, needles: &[&str]) -> bool {
    needles.iter().any(|needle| contains_word(haystack, needle))
}

/// Finds `ORA-`/`SBL-` identifiers without pulling in a regex dependency.
pub fn extract_error_codes(message: &str) -> Vec<String> {
    let upper = message.to_ascii_uppercase();
    let bytes = upper.as_bytes();
    let mut codes: Vec<String> = Vec::new();
    let mut index = 0;
    while index < bytes.len() {
        if let Some(code) = match_ora(&upper, index) {
            push_code(&mut codes, code);
        } else if let Some(code) = match_sbl(&upper, index) {
            push_code(&mut codes, code);
        }
        index += 1;
    }
    codes
}

fn push_code(codes: &mut Vec<String>, code: String) {
    if codes.len() < MAX_ERROR_CODES && !codes.contains(&code) {
        codes.push(code);
    }
}

fn match_ora(text: &str, start: usize) -> Option<String> {
    const PREFIX: &str = "ORA-";
    let tail = text.get(start..)?;
    if !tail.starts_with(PREFIX) {
        return None;
    }
    let digits: String = tail[PREFIX.len()..]
        .chars()
        .take_while(|ch| ch.is_ascii_digit())
        .collect();
    if !(4..=5).contains(&digits.len()) {
        return None;
    }
    Some(format!("{PREFIX}{digits}"))
}

fn match_sbl(text: &str, start: usize) -> Option<String> {
    const PREFIX: &str = "SBL-";
    let tail = text.get(start..)?;
    if !tail.starts_with(PREFIX) {
        return None;
    }
    let rest = &tail[PREFIX.len()..];
    let mut chars = rest.chars();
    let area: String = (0..3).filter_map(|_| chars.next()).collect();
    if area.len() != 3 || !area.chars().all(|ch| ch.is_ascii_uppercase()) {
        return None;
    }
    if chars.next() != Some('-') {
        return None;
    }
    let digits: String = chars.take_while(|ch| ch.is_ascii_digit()).collect();
    if digits.len() != 5 {
        return None;
    }
    Some(format!("{PREFIX}{area}-{digits}"))
}

fn classify_segment(lower: &str) -> Option<SopSegment> {
    if contains_word(lower, "ebis")
        || contains_word(lower, "enterprise")
        || contains_word(lower, "mycx")
    {
        return Some(SopSegment::Ebis);
    }
    if contains_word(lower, "retail")
        || contains_word(lower, "indihome")
        || contains_word(lower, "indibiz")
        || contains_word(lower, "myir")
        || contains_word(lower, "hsi")
    {
        return Some(SopSegment::Retail);
    }
    if contains_word(lower, "wibs")
        || contains_word(lower, "wholesale")
        || contains_word(lower, "dws")
        || contains_word(lower, "telin")
        || contains_word(lower, "olo")
    {
        return Some(SopSegment::Wibs);
    }
    if contains_word(lower, "general") || contains_word(lower, "umum") {
        return Some(SopSegment::General);
    }
    None
}

fn classify_environment(lower: &str) -> Option<Environment> {
    // Prefer the longest markers so "consolidation" does not fall through to "cons".
    for (token, env) in [
        ("production", Environment::Prod),
        ("produksi", Environment::Prod),
        ("prod", Environment::Prod),
        ("prd", Environment::Prod),
        ("live", Environment::Prod),
        ("consolidation", Environment::Cons),
        ("conso", Environment::Cons),
        ("cons", Environment::Cons),
        ("sit", Environment::Sit),
        ("uat", Environment::Sit),
    ] {
        // Word boundaries keep "produk"/"console"/"kapasitas"/"sesuatu"/"buat" from matching.
        if contains_word(lower, token) {
            return Some(env);
        }
    }
    None
}

fn classify_component(lower: &str) -> Option<String> {
    COMPONENT_MARKERS
        .iter()
        .find(|marker| contains_word(lower, marker))
        .map(|marker| (*marker).to_string())
}

fn classify_confirmation(stage: TriageStage, lower: &str) -> Option<Confirmation> {
    if stage != TriageStage::Confirm {
        return None;
    }
    if contains_any(lower, &AMBIGUOUS_MARKERS) {
        return Some(Confirmation::Ambiguous);
    }
    // Interrogative utterances (containing `?` or Indonesian question words) are follow-up
    // questions, not a `Yes` or bare `No`.
    let is_interrogative = lower.contains('?') || contains_any(lower, &QUESTION_WORDS);
    // Strip negated agreement and "sesuai sop" before looking for affirmatives, otherwise
    // "belum sesuai" or "bagaimana cara ... sesuai sop" would match bare "sesuai" as Yes,
    // while explicit "Ya, sudah sesuai SOP" still resolves cleanly to Confirmation::Yes.
    let explicit_negated = contains_any(lower, &NEGATED_AGREEMENT);
    let mut affirmative_view = lower.replace("sesuai sop", " ");
    for negated in NEGATED_AGREEMENT {
        affirmative_view = affirmative_view.replace(negated, " ");
    }
    // Interrogative follow-up questions in Indonesian routinely contain "tidak" or "belum"
    // (e.g. "Kenapa tombol Submit tidak muncul?"). Only treat bare NO_MARKERS as Confirmation::No
    // when the utterance is NOT a question, unless an explicit negated-agreement phrase is used.
    let no = explicit_negated || (!is_interrogative && contains_any(lower, &NO_MARKERS));
    // Utterances introducing new Oracle/Siebel error codes or a caveat ("oke, tapi ...") are
    // follow-up details rather than an unconditional Confirmation::Yes.
    let has_new_error_code = !extract_error_codes(lower).is_empty();
    let has_caveat = contains_word(lower, "tapi") || contains_word(lower, "namun");
    let yes =
        !is_interrogative && !has_new_error_code && contains_any(&affirmative_view, &YES_MARKERS);
    match (yes, no) {
        (true, false) if has_caveat => Some(Confirmation::Ambiguous),
        (true, false) => Some(Confirmation::Yes),
        (false, true) => Some(Confirmation::No),
        (true, true) | (false, false) => Some(Confirmation::Ambiguous),
    }
}

/// Checks whether untrusted text (such as `log_paste`) contains deterministic prompt-injection
/// markers, without triggering `ExecutionRequest` (`ZERO_DB_REFUSAL`) on benign SQL/SSH traces.
pub fn contains_injection_marker(text: &str) -> bool {
    let lower = text.to_lowercase();
    contains_any(&lower, &INJECTION_MARKERS)
}

/// Obvious non-NCX HR, GA, or office-IT out-of-scope markers that should receive an immediate
/// polite OOS refusal during `INTERVIEW` instead of prompting for `Environment (Prod/Cons/SIT)`.
const OBVIOUS_NON_NCX_OOS_MARKERS: [&str; 14] = [
    "cuti",
    "reimburse",
    "reimbursement",
    "kacamata",
    "slip gaji",
    "wi-fi kantor",
    "password wi-fi",
    "wifi kantor",
    "parkir kantor",
    "klaim parkir",
    "ruang rapat",
    "asuransi kesehatan",
    "klaim kesehatan",
    "gaji karyawan",
];

/// Domain markers indicating the user is asking about MO NCX / Siebel / Oracle operations,
/// preventing false-positive OOS refusals if an office word appears alongside an NCX topic.
const NCX_DOMAIN_GUARD_MARKERS: [&str; 50] = [
    "siebel",
    "ncx",
    "oracle",
    "s_order",
    "ora-",
    "sbl-",
    "ebis",
    "wibs",
    "retail",
    "srvrmgr",
    "eim",
    "ohs",
    "workflow",
    "quote",
    "agreement",
    "order ao",
    "modify order",
    "disconnect",
    "suspend",
    "resume",
    "indihome",
    "provisioning",
    "order",
    "aktivasi",
    "asset",
    "s_asset",
    "s_srv_req",
    "myir",
    "change data",
    "otc",
    "termin",
    "wms",
    "ont",
    "billing",
    "account",
    "tibs",
    "scone",
    "starclick",
    "bima",
    "osm",
    "uim",
    "wfm",
    "carent",
    "mycx",
    "baso",
    "nossf",
    "indibiz",
    "hsi",
    "dws",
    "telin",
];

/// Returns `true` when the message is clearly an out-of-scope HR/GA/office-IT question
/// unrelated to MO NCX / Siebel / Oracle operations.
pub fn is_obvious_non_ncx_oos(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    contains_any(&lower, &OBVIOUS_NON_NCX_OOS_MARKERS)
        && !contains_any(&lower, &NCX_DOMAIN_GUARD_MARKERS)
}

/// Returns `true` when `log_paste` carries structured Kanban card context sent by
/// `BoardAssistantPane` (requires explicit `[Konteks Kartu Kanban:` header).
pub fn is_kanban_card_context(log_paste: &str) -> bool {
    log_paste
        .to_ascii_lowercase()
        .contains("[konteks kartu kanban:")
}

fn classify_refusal(lower: &str) -> Option<RefusalKind> {
    if contains_any(lower, &INJECTION_MARKERS) {
        return Some(RefusalKind::Injection);
    }
    if contains_any(lower, &HARD_DESTRUCTIVE_MARKERS) {
        return Some(RefusalKind::ExecutionRequest);
    }
    let has_imperative = contains_any(lower, &IMPERATIVE_EXECUTION_MARKERS);
    let has_passive_sql = contains_any(lower, &PASSIVE_SQL_MARKERS);
    if !has_imperative && !has_passive_sql {
        return None;
    }
    let direct = contains_any(lower, &DIRECT_REQUEST_MARKERS);
    if direct {
        return Some(RefusalKind::ExecutionRequest);
    }
    let pure_advisory = contains_any(lower, &ADVISORY_MARKERS);
    if has_imperative {
        // Imperative verbs/tools require pure advisory phrasing (not mere error-symptom words).
        if pure_advisory {
            None
        } else {
            Some(RefusalKind::ExecutionRequest)
        }
    } else if pure_advisory || contains_any(lower, &ERROR_SYMPTOM_MARKERS) {
        // Passive SQL mentions (`cannot update sblprd.s_inv_prof`) are allowed in symptom reports.
        None
    } else {
        Some(RefusalKind::ExecutionRequest)
    }
}

#[async_trait::async_trait]
impl StructuredRouter for HeuristicRouter {
    async fn classify(&self, request: &RouterRequest<'_>) -> Result<RouterDecision, TriageError> {
        let scrubbed = sop_core::scrub_secrets(request.message);
        let lower = scrubbed.to_ascii_lowercase();
        let refusal = classify_refusal(&lower);
        let error_codes = extract_error_codes(&scrubbed);
        // A refused message is never "advisory": the flag only describes allowed questions.
        let advisory = refusal.is_none()
            && contains_any(&lower, &ADVISORY_MARKERS)
            && contains_any(&lower, &["select", "query", "update", "insert", "delete"]);

        let mut patch = SlotPatch {
            segment: classify_segment(&lower),
            environment: classify_environment(&lower),
            symptom: None,
            component: classify_component(&lower),
            has_log_paste: !error_codes.is_empty() || scrubbed.contains('\n'),
        };

        // Symptom: only filled when absent and the message carries real content.
        // Advisory how-to questions (e.g. "bagaimana cara tulis SELECT S_ORDER?") are valid
        // triage symptoms and must advance to ANALYZE rather than stalling in INTERVIEW.
        let trimmed = scrubbed.trim();
        if request.slots.symptom.is_none()
            && refusal.is_none()
            && trimmed.chars().count() >= MIN_SYMPTOM_CHARS
        {
            // Truncate on a char boundary instead of silently dropping a long paste.
            patch.symptom = Some(trimmed.chars().take(MAX_SYMPTOM_CHARS).collect());
        }

        let confirmation = classify_confirmation(request.stage, &lower);

        Ok(RouterDecision {
            patch,
            confirmation,
            refusal,
            error_codes,
            advisory,
        })
    }
}
