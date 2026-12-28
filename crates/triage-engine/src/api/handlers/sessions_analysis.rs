//! Stored-analysis reconstruction, topic identity, and single-pass turn evidence selection
//! extracted from `handlers::sessions` (`P2-15` / SPEC-F5 `D4`).

use std::collections::HashMap;
use std::num::NonZeroU32;

use serde_json::{json, Value};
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
use crate::db::repositories::documents::DocumentRepository;
use crate::db::repositories::sessions::{SessionRecord, SessionRepository, StoredMessage};
use crate::error::{TriageError, TriageErrorCode};
use crate::state::{Citation, RecordedGap};

/// Analysis snapshot reconstructed from the latest persisted analysis message.
pub(crate) struct StoredAnalysis {
    pub(crate) citations: Vec<Citation>,
    pub(crate) gap: Option<RecordedGap>,
    pub(crate) status: String,
    pub(crate) content: String,
    pub(crate) grounding_unverified: bool,
    pub(crate) grounding_status: Option<String>,
    /// Tri-state verification flag: `Some(false)` when rejected/unverified, `Some(true)` only
    /// when affirmatively verified, `None` when skipped/`not_evaluated`/legacy-absent.
    pub(crate) analysis_verified: Option<bool>,
}

/// Qualified handover note built identically for HTTP and MCP entry points.
pub(crate) struct BuiltHandover {
    pub(crate) markdown: String,
    pub(crate) hits: Vec<CitationHit>,
    pub(crate) citations_json: Value,
}

pub(crate) fn format_segment_label(segment: Option<SopSegment>) -> &'static str {
    match segment {
        Some(SopSegment::Ebis) => "EBIS",
        Some(SopSegment::Retail) => "RETAIL",
        Some(SopSegment::Wibs) => "WIBS",
        Some(SopSegment::General) => "GENERAL",
        None => "-",
    }
}

/// Resolves the verdict-issuing message, re-validates active document versions fail-closed,
/// and renders deterministic secret-scrubbed handover markdown shared by HTTP and MCP.
pub(crate) async fn build_verified_handover(
    session: &SessionRecord,
    sessions: &dyn SessionRepository,
    documents: &dyn DocumentRepository,
) -> Result<BuiltHandover, TriageError> {
    let verdict_message = sessions.latest_verdict_message(session.session_id).await?;
    let stored = verdict_message
        .as_ref()
        .map(parse_stored_analysis)
        .transpose()?
        .flatten();
    let (stored_citations, analysis_verified, grounding_label) = match stored {
        Some(analysis) => {
            let label = match analysis.analysis_verified {
                Some(false) => "unverified".to_string(),
                Some(true) => "verified".to_string(),
                None => analysis
                    .grounding_status
                    .unwrap_or_else(|| "not_evaluated".to_string()),
            };
            (analysis.citations, analysis.analysis_verified, label)
        }
        None => (Vec::new(), None, "not_evaluated".to_string()),
    };
    for cit in &stored_citations {
        let cited_ver = i32::try_from(cit.doc_version.get()).unwrap_or(0);
        match documents.get(&cit.doc_id).await? {
            Some(doc) if !doc.is_archived && doc.active_version == cited_ver => {}
            _ => {
                return Err(TriageError::new(
                    TriageErrorCode::StageConflict,
                    "cited SOP version changed or is unavailable; re-verify session before generating handover",
                ));
            }
        }
    }
    let hits: Vec<CitationHit> = stored_citations.iter().map(CitationHit::from).collect();
    let verdict_line = match session.verdict_kind.as_deref() {
        Some("grounded") if analysis_verified == Some(false) => {
            "grounded (unverified analysis)".to_string()
        }
        Some(kind) => kind.to_string(),
        None => "unknown".to_string(),
    };
    let citations_section = if hits.is_empty() {
        "- none".to_string()
    } else {
        hits.iter()
            .map(|hit| {
                format!(
                    "- {} v{} ({})",
                    hit.doc_id, hit.doc_version, hit.content_sha256
                )
            })
            .collect::<Vec<_>>()
            .join("\n")
    };
    let markdown = scrub_secrets(&format!(
        "# Handover Note - MO NCX Triage\n\n- Session: {}\n- Stage: {}\n- Verdict: {}\n- Grounding: {}\n- Segment: {}\n\n## Citations\n\n{}\n",
        session.session_id,
        session.stage,
        verdict_line,
        grounding_label,
        format_segment_label(session.segment),
        citations_section,
    ));
    let citations_json = json!(hits);
    Ok(BuiltHandover {
        markdown,
        hits,
        citations_json,
    })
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
            grounding_unverified: true,
            grounding_status: Some("unverified".to_string()),
            analysis_verified: Some(false),
        }));
    }
    if citations.is_empty() && gap.is_none() {
        return Ok(None);
    }
    let grounding_unverified = value
        .get("grounding_status")
        .and_then(Value::as_str)
        .is_some_and(|s| s == "unverified")
        || value
            .get("unverified_fallback")
            .and_then(Value::as_bool)
            .unwrap_or(false)
        || value
            .get("zero_db_blocked")
            .and_then(Value::as_bool)
            .unwrap_or(false)
        || value.get("analysis_verified").and_then(Value::as_bool) == Some(false)
        || value
            .get("analysis_unverified")
            .and_then(Value::as_bool)
            .unwrap_or(false)
        || crate::agent::verifier::is_advisory_fallback_text(&message.content);
    let grounding_status = if grounding_unverified {
        Some("unverified".to_string())
    } else {
        value
            .get("grounding_status")
            .and_then(Value::as_str)
            .map(str::to_string)
    };
    let analysis_verified = if grounding_unverified {
        Some(false)
    } else if value.get("analysis_verified").and_then(Value::as_bool) == Some(true)
        || grounding_status.as_deref() == Some("verified")
    {
        Some(true)
    } else {
        None
    };
    Ok(Some(StoredAnalysis {
        citations,
        gap,
        status,
        content: message.content.clone(),
        grounding_unverified,
        grounding_status,
        analysis_verified,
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

    #[test]
    fn parse_stored_analysis_fails_closed_on_individual_and_conflicting_rejection_flags() {
        use chrono::Utc;
        use serde_json::json;

        let make_msg = |citations: Value| StoredMessage {
            message_id: Uuid::new_v4(),
            session_id: Uuid::new_v4(),
            turn_index: 0,
            role: "assistant".to_string(),
            content: "Catatan analisis netral tanpa prefiks fallback.".to_string(),
            citations: Some(citations),
            created_at: Utc::now(),
        };
        let hit = || {
            json!({
                "doc_id": "ebis-sop-1",
                "source_filename": "sop.docx",
                "segment": "EBIS",
                "doc_version": 1,
                "section_heading": "Ringkasan",
                "content_sha256": "a".repeat(64),
                "asset_ids": []
            })
        };

        for (label, extra) in [
            ("zero_db_blocked only", json!({ "zero_db_blocked": true })),
            (
                "unverified_fallback only",
                json!({ "unverified_fallback": true }),
            ),
            (
                "grounding_status unverified only",
                json!({ "grounding_status": "unverified" }),
            ),
            (
                "conflicting verified + zero_db_blocked",
                json!({ "grounding_status": "verified", "zero_db_blocked": true }),
            ),
            (
                "analysis_verified false only",
                json!({ "analysis_verified": false }),
            ),
            (
                "analysis_unverified true only",
                json!({ "analysis_unverified": true }),
            ),
        ] {
            let mut payload = json!({ "status": "matched", "hits": [hit()], "gap": null });
            if let (Some(dst), Some(src)) = (payload.as_object_mut(), extra.as_object()) {
                for (k, v) in src {
                    dst.insert(k.clone(), v.clone());
                }
            }
            let parsed = parse_stored_analysis(&make_msg(payload))
                .expect("parse succeeds")
                .expect("stored analysis present");
            assert!(
                parsed.grounding_unverified,
                "expected grounding_unverified=true for {label}"
            );
            assert_eq!(
                parsed.grounding_status.as_deref(),
                Some("unverified"),
                "expected normalized grounding_status=unverified for {label}"
            );
            assert_eq!(
                parsed.analysis_verified,
                Some(false),
                "expected analysis_verified=Some(false) for {label}"
            );
        }

        let clean = parse_stored_analysis(&make_msg(json!({
            "status": "matched",
            "hits": [hit()],
            "gap": null,
            "grounding_status": "verified",
            "zero_db_blocked": false,
            "unverified_fallback": false
        })))
        .expect("parse clean")
        .expect("clean analysis present");
        assert!(!clean.grounding_unverified);
        assert_eq!(clean.grounding_status.as_deref(), Some("verified"));
        assert_eq!(clean.analysis_verified, Some(true));

        let not_evaluated = parse_stored_analysis(&make_msg(json!({
            "status": "matched",
            "hits": [hit()],
            "gap": null,
            "grounding_status": "not_evaluated"
        })))
        .expect("parse not_evaluated")
        .expect("not_evaluated present");
        assert!(!not_evaluated.grounding_unverified);
        assert_eq!(
            not_evaluated.grounding_status.as_deref(),
            Some("not_evaluated")
        );
        assert_eq!(not_evaluated.analysis_verified, None);

        let legacy_neutral = parse_stored_analysis(&make_msg(json!({
            "status": "matched",
            "hits": [hit()],
            "gap": null
        })))
        .expect("parse legacy neutral")
        .expect("legacy neutral present");
        assert!(!legacy_neutral.grounding_unverified);
        assert_eq!(legacy_neutral.grounding_status, None);
        assert_eq!(legacy_neutral.analysis_verified, None);
    }
}
