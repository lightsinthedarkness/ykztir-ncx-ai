//! Stored-analysis reconstruction, topic identity, and single-pass turn evidence selection
//! extracted from `handlers::sessions` (`P2-15` / SPEC-F5 `D4`).

use std::collections::HashMap;
use std::num::NonZeroU32;

use serde_json::Value;
use sop_core::{
    scrub_secrets, EvidenceExclusionReason, EvidenceRecord, EvidenceStage,
    EvidenceTruncationReason, SopSegment, TurnEvidenceTrail,
};
use uuid::Uuid;

use crate::agent::agent_loop::{
    resolve_citation_metadata, select_shared_evidence_slices, PromptChunk,
};
use crate::api::sse::CitationHit;
use crate::config::AgentLoopConfig;
use crate::db::repositories::sessions::StoredMessage;
use crate::error::{TriageError, TriageErrorCode};
use crate::state::{Citation, RecordedGap};

/// Analysis snapshot reconstructed from the latest persisted analysis message.
pub(crate) struct StoredAnalysis {
    pub(crate) citations: Vec<Citation>,
    pub(crate) gap: Option<RecordedGap>,
    pub(crate) status: String,
    pub(crate) content: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TopicIdentity {
    doc_id: String,
    doc_version: u32,
    chunk_id: Option<String>,
    section_heading: String,
}

impl TopicIdentity {
    pub(crate) fn from_citation(citation: &Citation) -> Self {
        Self {
            doc_id: citation.doc_id.clone(),
            doc_version: citation.doc_version.get(),
            chunk_id: citation.chunk_id.clone(),
            section_heading: citation.section_heading.clone(),
        }
    }

    pub(crate) fn from_message_citations(raw: &Value) -> Option<Self> {
        let first = raw.get("hits").and_then(Value::as_array)?.first()?;
        let doc_id = first.get("doc_id")?.as_str()?.to_string();
        let doc_version = first
            .get("doc_version")
            .and_then(Value::as_u64)
            .and_then(|v| u32::try_from(v).ok())
            .unwrap_or(1);
        let chunk_id = first
            .get("chunk_id")
            .and_then(Value::as_str)
            .map(str::to_string);
        let section_heading = first
            .get("section_heading")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        Some(Self {
            doc_id,
            doc_version,
            chunk_id,
            section_heading,
        })
    }
}

fn segment_from_label(raw: &str) -> Option<SopSegment> {
    match raw {
        "EBIS" => Some(SopSegment::Ebis),
        "RETAIL" => Some(SopSegment::Retail),
        "WIBS" => Some(SopSegment::Wibs),
        "GENERAL" => Some(SopSegment::General),
        _ => None,
    }
}

/// Parses one persisted assistant message into a [`StoredAnalysis`] snapshot.
///
/// Fails closed with `TriageErrorCode::Internal` when non-empty `hits` contain malformed
/// citation payloads, unknown segments, or `doc_version == 0`, preserving exact parity with
/// the legacy backward scan.
pub(crate) fn parse_stored_analysis(
    message: &StoredMessage,
) -> Result<Option<StoredAnalysis>, TriageError> {
    if message.role != "assistant" {
        return Ok(None);
    }
    let Some(value) = message.citations.as_ref() else {
        return Ok(None);
    };
    let status = value
        .get("status")
        .and_then(Value::as_str)
        .unwrap_or("matched")
        .to_string();
    let mut citations = Vec::new();
    if let Some(hits) = value.get("hits").and_then(Value::as_array) {
        for hit in hits {
            let parsed: CitationHit = serde_json::from_value(hit.clone()).map_err(|_| {
                TriageError::new(
                    TriageErrorCode::Internal,
                    "stored citation payload is malformed",
                )
            })?;
            let segment = segment_from_label(&parsed.segment).ok_or_else(|| {
                TriageError::new(
                    TriageErrorCode::Internal,
                    "stored citation segment is unknown",
                )
            })?;
            let doc_version = NonZeroU32::new(parsed.doc_version).ok_or_else(|| {
                TriageError::new(
                    TriageErrorCode::Internal,
                    "stored citation version is invalid",
                )
            })?;
            citations.push(Citation {
                doc_id: parsed.doc_id,
                chunk_id: parsed.chunk_id,
                source_filename: parsed.source_filename,
                segment,
                doc_version,
                section_heading: parsed.section_heading,
                content_sha256: parsed.content_sha256,
                asset_ids: parsed.asset_ids,
                visible_evidence_sha256: parsed.visible_evidence_sha256,
                truncated: parsed.truncated,
            });
        }
    }
    let gap = value.get("gap").and_then(Value::as_object).and_then(|gap| {
        let gap_id = gap
            .get("gap_id")
            .and_then(Value::as_str)
            .and_then(|raw| Uuid::parse_str(raw).ok())?;
        let segment = gap
            .get("segment")
            .and_then(Value::as_str)
            .and_then(segment_from_label)?;
        let occurrence_count = gap
            .get("occurrence_count")
            .and_then(Value::as_i64)
            .and_then(|value| i32::try_from(value).ok())?;
        Some(RecordedGap {
            gap_id,
            segment,
            occurrence_count,
        })
    });
    if status == "error" || status == "stale_version" {
        return Ok(Some(StoredAnalysis {
            citations: Vec::new(),
            gap: None,
            status,
            content: message.content.clone(),
        }));
    }
    if citations.is_empty() && gap.is_none() {
        return Ok(None);
    }
    Ok(Some(StoredAnalysis {
        citations,
        gap,
        status,
        content: message.content.clone(),
    }))
}

/// Output of single-pass prompt/verifier/citation evidence selection for one turn.
pub(crate) struct SelectedTurnEvidence {
    pub(crate) hits: Vec<CitationHit>,
    pub(crate) prompt_chunks: Vec<PromptChunk>,
    pub(crate) citations: Vec<Citation>,
    pub(crate) evidence_trail: TurnEvidenceTrail,
    pub(crate) had_prompt_chunks: bool,
}

/// H2: Selects evidence ONCE under the configured prompt budget before emitting SSE
/// citations, running the generator, running the verifier, or persisting JSONB so all
/// layers agree on the exact included chunks, hashes, and truncation flags.
pub(crate) fn select_turn_evidence(
    prompt_chunks: Vec<PromptChunk>,
    citations: Vec<Citation>,
    mut evidence_trail: TurnEvidenceTrail,
    cfg: &AgentLoopConfig,
) -> SelectedTurnEvidence {
    if prompt_chunks.is_empty() {
        let hits = citations.iter().map(CitationHit::from).collect::<Vec<_>>();
        evidence_trail.final_citations = citations
            .iter()
            .map(|c| EvidenceRecord {
                stage: EvidenceStage::FinalCitations,
                doc_id: c.doc_id.clone(),
                doc_version: c.doc_version,
                chunk_id: c.chunk_id.clone().unwrap_or_default(),
                content_sha256: c.content_sha256.clone(),
                source_filename: scrub_secrets(&c.source_filename),
                section_heading: scrub_secrets(&c.section_heading),
                source_span: None,
                visible_span: None,
                visible_evidence_sha256: c.visible_evidence_sha256.clone(),
                truncated: c.truncated.unwrap_or(false),
                truncation_reason: None,
                exclusion_reason: None,
            })
            .collect();
        return SelectedTurnEvidence {
            hits,
            prompt_chunks,
            citations,
            evidence_trail,
            had_prompt_chunks: false,
        };
    }

    // Remove ambiguous bindings before slicing. Otherwise a discarded source
    // can consume the budget and change the visible span on the next pass.
    let mut counts = HashMap::new();
    for chunk in &prompt_chunks {
        *counts.entry(chunk.chunk_id.clone()).or_insert(0usize) += 1;
    }
    let mut rejected = Vec::new();
    let (prompt_chunks, matched): (Vec<_>, Vec<_>) = prompt_chunks
        .into_iter()
        .filter_map(|chunk| {
            if counts.get(&chunk.chunk_id) != Some(&1) {
                rejected.push((chunk, EvidenceExclusionReason::DuplicateChunk));
                return None;
            }
            let mut candidates = citations.iter().filter(|c| chunk.matches_citation(c));
            match (candidates.next(), candidates.next()) {
                (Some(citation), None) => Some((chunk, citation)),
                _ => {
                    rejected.push((chunk, EvidenceExclusionReason::CitationFiltered));
                    None
                }
            }
        })
        .unzip();
    let (included_slices, excluded_indices) = select_shared_evidence_slices(
        &prompt_chunks,
        cfg.max_sop_chunk_prompt_chars,
        cfg.max_sop_total_prompt_chars,
        crate::agent::verifier::MAX_VERIFIER_CHUNKS,
        EvidenceTruncationReason::GeneratorChunkCap,
        EvidenceTruncationReason::GeneratorTotalBudget,
    );
    let mut hits = Vec::with_capacity(included_slices.len());
    let mut selected_prompt_chunks = Vec::with_capacity(included_slices.len());
    let mut selected_citations = Vec::with_capacity(included_slices.len());
    let mut prompt_records = Vec::with_capacity(prompt_chunks.len() + rejected.len());
    let mut final_citation_records = Vec::with_capacity(included_slices.len());

    for slice in &included_slices {
        let chunk = &prompt_chunks[slice.chunk_index];
        let cit = matched[slice.chunk_index];
        selected_prompt_chunks.push(chunk.clone());
        let (doc_version, source_filename, section_heading) =
            resolve_citation_metadata(chunk, std::slice::from_ref(cit));
        let scrubbed_full = scrub_secrets(&chunk.content);
        let (visible_span, _core_sha, span_truncated) =
            sop_core::visible_slice_audit_for_existing(&scrubbed_full, &slice.visible_core);
        let truncated = slice.truncated || span_truncated;
        prompt_records.push(EvidenceRecord {
            stage: EvidenceStage::PromptIncludedChunks,
            doc_id: chunk.doc_id.clone(),
            doc_version,
            chunk_id: chunk.chunk_id.clone(),
            content_sha256: chunk.content_sha256.clone(),
            source_filename: source_filename.clone(),
            section_heading: section_heading.clone(),
            source_span: None,
            visible_span: Some(visible_span),
            visible_evidence_sha256: Some(slice.visible_evidence_sha256.clone()),
            truncated,
            truncation_reason: slice.truncation_reason,
            exclusion_reason: None,
        });
        final_citation_records.push(EvidenceRecord {
            stage: EvidenceStage::FinalCitations,
            doc_id: chunk.doc_id.clone(),
            doc_version,
            chunk_id: chunk.chunk_id.clone(),
            content_sha256: chunk.content_sha256.clone(),
            source_filename,
            section_heading,
            source_span: None,
            visible_span: Some(visible_span),
            visible_evidence_sha256: Some(slice.visible_evidence_sha256.clone()),
            truncated,
            truncation_reason: slice.truncation_reason,
            exclusion_reason: None,
        });
        let mut selected = cit.clone();
        selected.visible_evidence_sha256 = Some(slice.visible_evidence_sha256.clone());
        selected.truncated = Some(truncated);
        hits.push(CitationHit::from(&selected));
        selected_citations.push(selected);
    }
    let mut exclude = |chunk: &PromptChunk, reason, metadata: &[Citation]| {
        let (doc_version, source_filename, section_heading) =
            resolve_citation_metadata(chunk, metadata);
        prompt_records.push(EvidenceRecord {
            stage: EvidenceStage::PromptIncludedChunks,
            doc_id: chunk.doc_id.clone(),
            doc_version,
            chunk_id: chunk.chunk_id.clone(),
            content_sha256: chunk.content_sha256.clone(),
            source_filename,
            section_heading,
            source_span: None,
            visible_span: None,
            visible_evidence_sha256: None,
            truncated: false,
            truncation_reason: None,
            exclusion_reason: Some(reason),
        });
    };
    for (idx, reason) in excluded_indices {
        exclude(
            &prompt_chunks[idx],
            reason,
            std::slice::from_ref(matched[idx]),
        );
    }
    for (chunk, reason) in &rejected {
        exclude(chunk, *reason, &[]);
    }
    evidence_trail.prompt_included_chunks = prompt_records;
    evidence_trail.final_citations = final_citation_records;

    SelectedTurnEvidence {
        hits,
        prompt_chunks: selected_prompt_chunks,
        citations: selected_citations,
        evidence_trail,
        had_prompt_chunks: true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unmatched_or_ambiguous_sources_are_excluded_before_budgeting() {
        let source = PromptChunk {
            doc_id: "gateway".into(),
            chunk_id: "valid".into(),
            doc_version: 1,
            content_sha256: "a".repeat(64),
            content: "Atur timeout gateway 10 detik.".into(),
        };
        let citation = Citation {
            doc_id: source.doc_id.clone(),
            chunk_id: Some(source.chunk_id.clone()),
            doc_version: NonZeroU32::MIN,
            content_sha256: source.content_sha256.clone(),
            source_filename: "gateway.pdf".into(),
            section_heading: "Timeout".into(),
            segment: SopSegment::Ebis,
            asset_ids: vec![],
            visible_evidence_sha256: None,
            truncated: None,
        };
        let unmatched = PromptChunk {
            chunk_id: "invalid".into(),
            content: "x".repeat(3000),
            ..source.clone()
        };
        let cfg = AgentLoopConfig {
            max_sop_total_prompt_chars: 500,
            ..Default::default()
        };
        let selected = select_turn_evidence(
            vec![unmatched, source.clone()],
            vec![citation.clone()],
            TurnEvidenceTrail::default(),
            &cfg,
        );
        assert_eq!(selected.prompt_chunks.len(), 1);
        assert_eq!(selected.prompt_chunks[0].chunk_id, "valid");
        assert_eq!(selected.hits.len(), 1);
        assert_eq!(selected.citations.len(), 1);
        assert_eq!(selected.evidence_trail.final_citations.len(), 1);
        assert!(selected
            .evidence_trail
            .prompt_included_chunks
            .iter()
            .any(|record| record.chunk_id == "invalid"
                && record.visible_span.is_none()
                && record.exclusion_reason == Some(EvidenceExclusionReason::CitationFiltered)));

        let mut wrong_hash = citation.clone();
        wrong_hash.content_sha256 = "b".repeat(64);
        for (chunks, citations, reason) in [
            (
                vec![source.clone()],
                vec![wrong_hash],
                EvidenceExclusionReason::CitationFiltered,
            ),
            (
                vec![source.clone()],
                vec![citation.clone(), citation.clone()],
                EvidenceExclusionReason::CitationFiltered,
            ),
            (
                vec![source.clone(), source],
                vec![citation],
                EvidenceExclusionReason::DuplicateChunk,
            ),
        ] {
            let count = chunks.len();
            let selected =
                select_turn_evidence(chunks, citations, TurnEvidenceTrail::default(), &cfg);
            assert!(selected.had_prompt_chunks);
            assert!(
                selected.hits.is_empty()
                    && selected.prompt_chunks.is_empty()
                    && selected.citations.is_empty()
            );
            assert!(selected.evidence_trail.final_citations.is_empty());
            let records = selected.evidence_trail.prompt_included_chunks;
            assert_eq!(records.len(), count);
            assert!(records
                .iter()
                .all(|record| record.exclusion_reason == Some(reason)));
        }
    }
}
