//! Canonical evidence identity and 6-stage traceability contract (Phase 2B.1).
//!
//! Offset unit: 0-based half-open **Unicode scalar value (`char`)** indices `[start_char, end_char)`
//! matching Rust `str::chars().enumerate()`, never UTF-8 byte offsets or UTF-16 code units.
//!
//! Security invariant: structs in this module NEVER store raw SOP chunk text or pasted logs.
//! Only scrubbed metadata, Unicode scalar spans, truncation/exclusion flags, and SHA-256 digests
//! are persisted or logged.

use std::collections::{BTreeMap, BTreeSet};
use std::num::NonZeroU32;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::{scrub_secrets, sha256_text};

/// Half-open `[start_char, end_char)` range measured in **Unicode scalar values (`char`)**.
/// Validates `start_char <= end_char <= total_chars` on deserialization as well as construction.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, JsonSchema)]
pub struct UnicodeScalarSpan {
    pub start_char: usize,
    pub end_char: usize,
    pub total_chars: usize,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawUnicodeScalarSpan {
    start_char: usize,
    end_char: usize,
    total_chars: usize,
}

impl<'de> Deserialize<'de> for UnicodeScalarSpan {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let raw = RawUnicodeScalarSpan::deserialize(deserializer)?;
        UnicodeScalarSpan::new(raw.start_char, raw.end_char, raw.total_chars).ok_or_else(|| {
            serde::de::Error::custom(format!(
                "invalid UnicodeScalarSpan [{}, {}) for total_chars {}",
                raw.start_char, raw.end_char, raw.total_chars
            ))
        })
    }
}

impl UnicodeScalarSpan {
    /// Builds a validated Unicode scalar span, returning `None` if invariants are violated.
    pub fn new(start_char: usize, end_char: usize, total_chars: usize) -> Option<Self> {
        if start_char <= end_char && end_char <= total_chars {
            Some(Self {
                start_char,
                end_char,
                total_chars,
            })
        } else {
            None
        }
    }

    /// Full span `[0, total_chars)` over `text` counted in Unicode scalar values.
    pub fn full_of(text: &str) -> Self {
        let total = text.chars().count();
        Self {
            start_char: 0,
            end_char: total,
            total_chars: total,
        }
    }

    pub fn visible_chars(&self) -> usize {
        self.end_char.saturating_sub(self.start_char)
    }

    pub fn is_valid(&self) -> bool {
        self.start_char <= self.end_char && self.end_char <= self.total_chars
    }

    pub fn is_truncated(&self) -> bool {
        self.start_char > 0 || self.end_char < self.total_chars
    }
}

/// Six explicit stages of the RAG evidence lifecycle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum EvidenceStage {
    RetrievedChunks,
    SelectedChunks,
    PromptIncludedChunks,
    VerifierEvidence,
    FinalCitations,
    JudgeEvidence,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum EvidenceTruncationReason {
    RetrievalCap,
    GeneratorChunkCap,
    GeneratorTotalBudget,
    VerifierChunkCap,
    VerifierTotalBudget,
    JudgePerDocCap,
    JudgeTotalBudget,
    HermesExcerptCap,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum EvidenceExclusionReason {
    BudgetExceeded,
    ChunkCapLimit,
    DuplicateChunk,
    SupersededVersion,
    UnapprovedAssetPlaceholder,
    ZeroVisibleText,
    CitationFiltered,
}

/// Metadata-only, hash-verified record for one chunk at one stage of the evidence pipeline.
/// Never carries raw SOP text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EvidenceRecord {
    pub stage: EvidenceStage,
    pub doc_id: String,
    pub doc_version: NonZeroU32,
    pub chunk_id: String,
    /// SHA-256 hex (64 chars) of the full scrubbed chunk content prior to stage truncation.
    pub content_sha256: String,
    pub source_filename: String,
    pub section_heading: String,
    /// Optional Unicode scalar span in the original source document (when captured at ingestion).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_span: Option<UnicodeScalarSpan>,
    /// Unicode scalar span of the chunk text actually visible at this stage.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub visible_span: Option<UnicodeScalarSpan>,
    /// SHA-256 hex (64 chars) of the exact scrubbed text visible at this stage.
    /// Kept strictly separate from `content_sha256`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub visible_evidence_sha256: Option<String>,
    pub truncated: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub truncation_reason: Option<EvidenceTruncationReason>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exclusion_reason: Option<EvidenceExclusionReason>,
}

/// Result of slicing a scrubbed chunk to its visible Unicode scalar prefix and hashing both
/// the full scrubbed content and the visible slice separately.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VisibleSliceAudit {
    pub visible_text: String,
    pub content_sha256: String,
    pub visible_evidence_sha256: String,
    pub visible_span: UnicodeScalarSpan,
    pub truncated: bool,
}

/// Scrubs `raw_text`, slices up to `max_chars` Unicode scalar values (or keeps full text when
/// `max_chars >= total_chars`), and computes separate SHA-256 digests for the full scrubbed text
/// and the visible slice.
pub fn visible_slice_and_hash(raw_text: &str, max_chars: usize) -> VisibleSliceAudit {
    let scrubbed = scrub_secrets(raw_text);
    let content_sha256 = sha256_text(&scrubbed);
    let total_chars = scrubbed.chars().count();
    let (visible_text, end_char, truncated) = if total_chars > max_chars {
        let sliced: String = scrubbed.chars().take(max_chars).collect();
        (sliced, max_chars, true)
    } else {
        (scrubbed, total_chars, false)
    };
    let visible_evidence_sha256 = sha256_text(&visible_text);
    let visible_span = UnicodeScalarSpan {
        start_char: 0,
        end_char,
        total_chars,
    };
    VisibleSliceAudit {
        visible_text,
        content_sha256,
        visible_evidence_sha256,
        visible_span,
        truncated,
    }
}

/// Computes `visible_span` and `visible_evidence_sha256` for an already-computed visible slice
/// derived from `full_scrubbed_text` (for example after newline-snapped generator truncation).
pub fn visible_slice_audit_for_existing(
    full_scrubbed_text: &str,
    visible_text: &str,
) -> (UnicodeScalarSpan, String, bool) {
    let total_chars = full_scrubbed_text.chars().count();
    let vis_chars = visible_text.chars().count();
    let end_char = vis_chars.min(total_chars);
    let visible_span = UnicodeScalarSpan {
        start_char: 0,
        end_char,
        total_chars,
    };
    let visible_sha = sha256_text(visible_text);
    let truncated = vis_chars < total_chars || visible_text != full_scrubbed_text;
    (visible_span, visible_sha, truncated)
}

/// Complete 6-stage evidence trail for a single triage turn (metadata & hashes only).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TurnEvidenceTrail {
    #[serde(default)]
    pub retrieved_chunks: Vec<EvidenceRecord>,
    #[serde(default)]
    pub selected_chunks: Vec<EvidenceRecord>,
    #[serde(default)]
    pub prompt_included_chunks: Vec<EvidenceRecord>,
    #[serde(default)]
    pub verifier_evidence: Vec<EvidenceRecord>,
    #[serde(default)]
    pub final_citations: Vec<EvidenceRecord>,
    #[serde(default)]
    pub judge_evidence: Vec<EvidenceRecord>,
}

/// Redacted, numeric + hash-only summary safe for structured logging and OTel attributes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EvidenceTrailSummary {
    pub retrieved_count: usize,
    pub selected_count: usize,
    pub prompt_included_count: usize,
    pub prompt_excluded_count: usize,
    pub verifier_count: usize,
    pub final_citations_count: usize,
    pub judge_evidence_count: usize,
    pub generator_verifier_parity: bool,
    pub truncated_prompt_chunks: usize,
    pub truncated_verifier_chunks: usize,
    pub prompt_citation_discrepancy_count: usize,
}

impl TurnEvidenceTrail {
    pub fn is_empty(&self) -> bool {
        self.retrieved_chunks.is_empty()
            && self.selected_chunks.is_empty()
            && self.prompt_included_chunks.is_empty()
            && self.verifier_evidence.is_empty()
            && self.final_citations.is_empty()
            && self.judge_evidence.is_empty()
    }

    /// Verifies that every non-excluded chunk included in the generator prompt is seen by the
    /// verifier with an **identical `visible_evidence_sha256`** (never relying on length equality).
    /// Returns `true` when there are no verifier records yet or when every prompt chunk matches.
    pub fn has_generator_verifier_parity(&self) -> bool {
        let prompt_active: Vec<&EvidenceRecord> = self
            .prompt_included_chunks
            .iter()
            .filter(|r| r.exclusion_reason.is_none())
            .collect();
        let verifier_active: Vec<&EvidenceRecord> = self
            .verifier_evidence
            .iter()
            .filter(|r| r.exclusion_reason.is_none())
            .collect();
        if prompt_active.is_empty() && verifier_active.is_empty() {
            return true;
        }
        if prompt_active.len() != verifier_active.len() {
            return false;
        }
        let mut prompt_multiset: BTreeMap<(&str, &str), usize> = BTreeMap::new();
        for rec in prompt_active {
            let Some(sha) = rec.visible_evidence_sha256.as_deref() else {
                return false;
            };
            *prompt_multiset
                .entry((rec.chunk_id.as_str(), sha))
                .or_insert(0) += 1;
        }
        let mut verifier_multiset: BTreeMap<(&str, &str), usize> = BTreeMap::new();
        for rec in verifier_active {
            let Some(sha) = rec.visible_evidence_sha256.as_deref() else {
                return false;
            };
            *verifier_multiset
                .entry((rec.chunk_id.as_str(), sha))
                .or_insert(0) += 1;
        }
        prompt_multiset == verifier_multiset
    }

    /// Returns `chunk_id` discrepancies between non-excluded `prompt_included_chunks` and
    /// `final_citations` (chunks cited but never included in the prompt, or included but uncited).
    pub fn prompt_citation_discrepancies(&self) -> Vec<String> {
        let prompt_ids: BTreeSet<&str> = self
            .prompt_included_chunks
            .iter()
            .filter(|r| r.exclusion_reason.is_none())
            .map(|r| r.chunk_id.as_str())
            .collect();
        let citation_ids: BTreeSet<&str> = self
            .final_citations
            .iter()
            .filter(|r| r.exclusion_reason.is_none() && !r.chunk_id.is_empty())
            .map(|r| r.chunk_id.as_str())
            .collect();
        prompt_ids
            .symmetric_difference(&citation_ids)
            .map(|id| (*id).to_string())
            .collect()
    }

    pub fn redacted_summary(&self) -> EvidenceTrailSummary {
        let prompt_included_count = self
            .prompt_included_chunks
            .iter()
            .filter(|r| r.exclusion_reason.is_none())
            .count();
        let prompt_excluded_count = self
            .prompt_included_chunks
            .iter()
            .filter(|r| r.exclusion_reason.is_some())
            .count();
        let truncated_prompt_chunks = self
            .prompt_included_chunks
            .iter()
            .filter(|r| r.exclusion_reason.is_none() && r.truncated)
            .count();
        let truncated_verifier_chunks = self
            .verifier_evidence
            .iter()
            .filter(|r| r.exclusion_reason.is_none() && r.truncated)
            .count();
        EvidenceTrailSummary {
            retrieved_count: self.retrieved_chunks.len(),
            selected_count: self.selected_chunks.len(),
            prompt_included_count,
            prompt_excluded_count,
            verifier_count: self.verifier_evidence.len(),
            final_citations_count: self.final_citations.len(),
            judge_evidence_count: self.judge_evidence.len(),
            generator_verifier_parity: self.has_generator_verifier_parity(),
            truncated_prompt_chunks,
            truncated_verifier_chunks,
            prompt_citation_discrepancy_count: self.prompt_citation_discrepancies().len(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn nz(v: u32) -> NonZeroU32 {
        NonZeroU32::new(v).unwrap_or(NonZeroU32::MIN)
    }

    #[test]
    fn unicode_scalar_span_validates_multibyte_and_rejects_invalid_bounds() {
        let text = "SOP EBIS — Handover 🔐 v2";
        let span = UnicodeScalarSpan::full_of(text);
        assert_eq!(span.total_chars, text.chars().count());
        assert_ne!(span.total_chars, text.len()); // UTF-8 bytes > Unicode scalar count
        assert!(span.is_valid());
        assert!(!span.is_truncated());
        assert_eq!(span.visible_chars(), span.total_chars);

        assert!(UnicodeScalarSpan::new(5, 4, 10).is_none());
        assert!(UnicodeScalarSpan::new(0, 11, 10).is_none());
        let sub = UnicodeScalarSpan::new(0, 8, span.total_chars);
        assert!(sub.is_some_and(|s| s.is_truncated() && s.visible_chars() == 8));
    }

    #[test]
    fn visible_slice_separates_original_and_visible_hash_and_detects_same_length_diff() {
        let a = visible_slice_and_hash("keytool -list -keystore /opt/siebel/ks.jks", 13);
        let b = visible_slice_and_hash("keytool -dele -keystore /opt/siebel/ks.jks", 13);

        assert!(a.truncated);
        assert_ne!(a.content_sha256, a.visible_evidence_sha256);
        assert_eq!(
            a.visible_span.visible_chars(),
            b.visible_span.visible_chars()
        );
        // Same visible length (13) MUST NOT be treated as identical content!
        assert_ne!(a.visible_evidence_sha256, b.visible_evidence_sha256);

        let full = visible_slice_and_hash("short text", 100);
        assert!(!full.truncated);
        assert_eq!(full.content_sha256, full.visible_evidence_sha256);
    }

    #[test]
    fn generator_verifier_parity_requires_matching_visible_sha256_not_just_length() {
        let mut trail = TurnEvidenceTrail::default();
        let a = visible_slice_and_hash("keytool -list -v", 13);
        let b = visible_slice_and_hash("keytool -dele -v", 13);

        trail.prompt_included_chunks.push(EvidenceRecord {
            stage: EvidenceStage::PromptIncludedChunks,
            doc_id: "ebis-doc".into(),
            doc_version: nz(2),
            chunk_id: "ebis-doc:v2:0".into(),
            content_sha256: a.content_sha256.clone(),
            source_filename: "sop.md".into(),
            section_heading: "Prosedur".into(),
            source_span: None,
            visible_span: Some(a.visible_span),
            visible_evidence_sha256: Some(a.visible_evidence_sha256.clone()),
            truncated: true,
            truncation_reason: Some(EvidenceTruncationReason::GeneratorChunkCap),
            exclusion_reason: None,
        });
        trail.verifier_evidence.push(EvidenceRecord {
            stage: EvidenceStage::VerifierEvidence,
            doc_id: "ebis-doc".into(),
            doc_version: nz(2),
            chunk_id: "ebis-doc:v2:0".into(),
            content_sha256: a.content_sha256.clone(),
            source_filename: "sop.md".into(),
            section_heading: "Prosedur".into(),
            source_span: None,
            visible_span: Some(b.visible_span), // same length 13
            visible_evidence_sha256: Some(b.visible_evidence_sha256),
            truncated: true,
            truncation_reason: Some(EvidenceTruncationReason::VerifierChunkCap),
            exclusion_reason: None,
        });
        assert!(!trail.has_generator_verifier_parity());

        trail.verifier_evidence[0].visible_evidence_sha256 = Some(a.visible_evidence_sha256);
        assert!(trail.has_generator_verifier_parity());
    }

    #[test]
    fn trail_and_redacted_summary_never_leak_raw_evidence_text() {
        let secret_marker = "CONFIDENTIAL_SOP_BODY_SENTINEL_9981";
        let audit = visible_slice_and_hash(secret_marker, 100);
        let mut trail = TurnEvidenceTrail::default();
        trail.prompt_included_chunks.push(EvidenceRecord {
            stage: EvidenceStage::PromptIncludedChunks,
            doc_id: "ebis-doc".into(),
            doc_version: nz(1),
            chunk_id: "ebis-doc:v1:0".into(),
            content_sha256: audit.content_sha256,
            source_filename: "sop.md".into(),
            section_heading: "Sec 1".into(),
            source_span: None,
            visible_span: Some(audit.visible_span),
            visible_evidence_sha256: Some(audit.visible_evidence_sha256),
            truncated: false,
            truncation_reason: None,
            exclusion_reason: None,
        });
        let trail_dbg = format!("{trail:?}");
        let summary_dbg = format!("{:?}", trail.redacted_summary());
        assert!(!trail_dbg.contains(secret_marker));
        assert!(!summary_dbg.contains(secret_marker));
        assert_eq!(
            trail.prompt_citation_discrepancies(),
            vec!["ebis-doc:v1:0".to_string()]
        );
    }

    #[test]
    fn unicode_scalar_span_rejects_invalid_bounds_and_unknown_fields_on_deserialize() {
        let bad_order = r#"{"start_char":5,"end_char":4,"total_chars":10}"#;
        assert!(serde_json::from_str::<UnicodeScalarSpan>(bad_order).is_err());

        let bad_overflow = r#"{"start_char":0,"end_char":11,"total_chars":10}"#;
        assert!(serde_json::from_str::<UnicodeScalarSpan>(bad_overflow).is_err());

        let unknown_field = r#"{"start_char":0,"end_char":4,"total_chars":10,"extra":1}"#;
        assert!(serde_json::from_str::<UnicodeScalarSpan>(unknown_field).is_err());

        let ok = r#"{"start_char":0,"end_char":4,"total_chars":10}"#;
        let parsed: UnicodeScalarSpan = serde_json::from_str(ok).expect("valid span");
        assert_eq!(parsed.visible_chars(), 4);
    }

    #[test]
    fn evidence_trail_uses_multiset_parity_and_rejects_unknown_fields() {
        let a = visible_slice_and_hash("chunk A content", 100);
        let b = visible_slice_and_hash("chunk B content", 100);
        let make_rec = |stage, id: &str, audit: &VisibleSliceAudit| EvidenceRecord {
            stage,
            doc_id: "doc-1".into(),
            doc_version: nz(1),
            chunk_id: id.into(),
            content_sha256: audit.content_sha256.clone(),
            source_filename: "sop.md".into(),
            section_heading: "Sec".into(),
            source_span: None,
            visible_span: Some(audit.visible_span),
            visible_evidence_sha256: Some(audit.visible_evidence_sha256.clone()),
            truncated: false,
            truncation_reason: None,
            exclusion_reason: None,
        };

        // M2: Prompt [A, A] vs Verifier [A, B] MUST NOT report parity!
        let trail = TurnEvidenceTrail {
            prompt_included_chunks: vec![
                make_rec(EvidenceStage::PromptIncludedChunks, "cA", &a),
                make_rec(EvidenceStage::PromptIncludedChunks, "cA", &a),
            ],
            verifier_evidence: vec![
                make_rec(EvidenceStage::VerifierEvidence, "cA", &a),
                make_rec(EvidenceStage::VerifierEvidence, "cB", &b),
            ],
            ..Default::default()
        };
        assert!(
            !trail.has_generator_verifier_parity(),
            "multiset parity must reject [A,A] vs [A,B]"
        );

        // Unknown fields rejected by #[serde(deny_unknown_fields)]
        let bad_trail = r#"{"retrieved_chunks":[],"unknown_stage":[]}"#;
        assert!(serde_json::from_str::<TurnEvidenceTrail>(bad_trail).is_err());
    }
}
