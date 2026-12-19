//! Retrieval adaptor: Module #2 results -> validated citations + SOP-gap recording
//! (spec §8.2–§8.4, Task 5 binding notes).
//!
//! Invariants enforced here:
//! - `SearchRequest.caller_role` always comes from the authenticated principal.
//! - `include_inactive` is reserved for `admin_sop`.
//! - Only `approved` assets survive into a citation, so unreviewed screenshots never reach a
//!   chat answer, an MCP tool or a handover note.
//! - A `NoSopMatch` records exactly one SOP gap and returns the `RecordedGap` proof.

use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

use chrono::{DateTime, Utc};
use sop_core::{
    scrub_secrets, sha256_text, visible_slice_and_hash, EvidenceRecord, EvidenceStage,
    EvidenceTruncationReason, SopSegment, SourceType, TurnEvidenceTrail, UnicodeScalarSpan,
};
use sop_memory_rag::{
    MatchStatus, RetrievalTimings, RetrievedChunk, SearchRequest, SearchResponse,
    SimilarDocCandidate, SopMemoryError, SopMemoryErrorCode, SopRetriever,
};
use uuid::Uuid;

use crate::agent::PromptChunk;
use crate::auth::rbac::Principal;
use crate::db::repositories::assets::AssetRepository;
use crate::db::repositories::gaps::GapRepository;
use crate::error::{TriageError, TriageErrorCode};
use crate::state::machine::{Citation, RecordedGap};

pub const MIN_TOP_K: usize = 1;
pub const MAX_TOP_K: usize = 10;
pub const MAX_SIMILAR_LIMIT: usize = 20;
/// Longest SOP chunk text injected into one prompt; the rest of the chunk is clipped.
pub const MAX_PROMPT_CHUNK_CHARS: usize = 4_800;

/// One turn's retrieval request (a struct keeps the guard rails without a lint suppression).
pub struct TurnQuery<'a> {
    pub principal: &'a Principal,
    pub query: &'a str,
    pub segment: Option<SopSegment>,
    pub source_type: Option<SourceType>,
    pub include_inactive: bool,
    pub top_k: usize,
    pub session_id: Option<Uuid>,
    pub now: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TurnRetrieval {
    pub status: MatchStatus,
    pub citations: Vec<Citation>,
    /// Scrubbed chunk text ready for the model prompt (doc id, chunk id and hash kept).
    pub prompt_chunks: Vec<PromptChunk>,
    pub recorded_gap: Option<RecordedGap>,
    /// Phase 2B.1 metadata-only evidence trail (populated with `retrieved_chunks` and `selected_chunks`).
    pub evidence_trail: TurnEvidenceTrail,
    /// Phase 5 (`P2-13` / SPEC-F5 `D1`): pure-numeric per-phase timings forwarded from Module #2.
    pub timings: RetrievalTimings,
}

impl TurnRetrieval {
    pub fn is_match(&self) -> bool {
        self.status == MatchStatus::Matched
    }
}

/// Maps a Module #2 error onto the engine taxonomy without echoing provider payloads.
pub fn map_memory_error(err: &SopMemoryError) -> TriageError {
    match err.code {
        SopMemoryErrorCode::Unauthorized | SopMemoryErrorCode::UnauthorizedInactiveAccess => {
            TriageError::new(
                TriageErrorCode::Forbidden,
                "retrieval is not permitted for this role",
            )
        }
        SopMemoryErrorCode::EmptyQuery => {
            TriageError::new(TriageErrorCode::InvalidArgument, "query must not be empty")
        }
        SopMemoryErrorCode::InvalidArgument
        | SopMemoryErrorCode::InvalidRoleAcl
        | SopMemoryErrorCode::InvalidChunk => TriageError::new(
            TriageErrorCode::InvalidArgument,
            "retrieval request was rejected",
        ),
        SopMemoryErrorCode::QdrantUnavailable
        | SopMemoryErrorCode::EmbeddingFailed
        | SopMemoryErrorCode::RerankFailed
        | SopMemoryErrorCode::ModelLoadFailed => TriageError::new(
            TriageErrorCode::DependencyUnavailable,
            "the retrieval engine is unavailable",
        ),
        _ => TriageError::new(TriageErrorCode::Internal, "retrieval failed"),
    }
}

/// Scrubbed, bounded chunk text for the prompt. The frame is added by the agent loop.
fn prompt_content(raw: &str) -> String {
    scrub_secrets(raw)
        .chars()
        .take(MAX_PROMPT_CHUNK_CHARS)
        .collect()
}

fn segment_label(segment: Option<SopSegment>) -> &'static str {
    match segment {
        Some(SopSegment::Ebis) => "EBIS",
        Some(SopSegment::Retail) => "RETAIL",
        Some(SopSegment::Wibs) => "WIBS",
        _ => "GENERAL",
    }
}

/// Stable, scrubbed gap key: `sha256(segment || NUL || scrubbed_query)`.
pub fn gap_query_hash(segment: Option<SopSegment>, scrubbed_query: &str) -> String {
    sha256_text(&format!(
        "{}\u{0}{}",
        segment_label(segment),
        scrubbed_query
    ))
}

pub struct RetrievalService {
    retriever: Arc<dyn SopRetriever>,
    assets: Arc<dyn AssetRepository>,
    gaps: Arc<dyn GapRepository>,
    expand_adjacent_chunks: bool,
}

impl RetrievalService {
    pub fn new(
        retriever: Arc<dyn SopRetriever>,
        assets: Arc<dyn AssetRepository>,
        gaps: Arc<dyn GapRepository>,
    ) -> Self {
        let expand_adjacent_chunks = std::env::var("TRIAGE_EXPAND_ADJACENT_CHUNKS")
            .ok()
            .is_some_and(|v| v.eq_ignore_ascii_case("true") || v == "1");
        Self {
            retriever,
            assets,
            gaps,
            expand_adjacent_chunks,
        }
    }

    pub fn with_expand_adjacent_chunks(mut self, enabled: bool) -> Self {
        self.expand_adjacent_chunks = enabled;
        self
    }

    /// One triage turn: query with the caller's role, filter assets, and record a gap on a miss.
    pub async fn for_turn(&self, turn: TurnQuery<'_>) -> Result<TurnRetrieval, TriageError> {
        let TurnQuery {
            principal,
            query,
            segment,
            source_type,
            include_inactive,
            top_k,
            session_id,
            now,
        } = turn;
        let scrubbed = scrub_secrets(query).trim().to_string();
        if scrubbed.is_empty() {
            return Err(TriageError::new(
                TriageErrorCode::InvalidArgument,
                "query must not be empty",
            ));
        }
        if include_inactive && !principal.role.is_admin() {
            return Err(TriageError::new(
                TriageErrorCode::Forbidden,
                "include_inactive is reserved for admin_sop",
            ));
        }
        let role = principal.role.as_str().to_string();
        let mut request = SearchRequest::new(scrubbed.clone(), role.clone());
        request.segment = segment;
        request.source_type = source_type;
        request.include_general = true;
        request.include_inactive = include_inactive;
        request.top_k = top_k.clamp(MIN_TOP_K, MAX_TOP_K);

        let response = if self.expand_adjacent_chunks {
            self.retriever.search_expanded(request).await
        } else {
            self.retriever.search(request).await
        }
        .map_err(|err| map_memory_error(&err))?;

        let timings = response.timings;
        match response.status {
            MatchStatus::Matched => {
                let (citations, prompt_chunks, evidence_trail) =
                    self.citations_for(principal, response.hits).await?;
                if citations.is_empty() {
                    // Every hit lost its evidence (no approved assets / invalid payload):
                    // treat it as a miss so the caller cannot produce an ungrounded verdict.
                    let mut miss = self.record_gap(segment, &scrubbed, session_id, now).await?;
                    miss.timings = timings;
                    return Ok(miss);
                }
                Ok(TurnRetrieval {
                    status: MatchStatus::Matched,
                    citations,
                    prompt_chunks,
                    recorded_gap: None,
                    evidence_trail,
                    timings,
                })
            }
            MatchStatus::NoSopMatch => {
                let mut miss = self.record_gap(segment, &scrubbed, session_id, now).await?;
                miss.timings = timings;
                Ok(miss)
            }
        }
    }

    async fn citations_for(
        &self,
        principal: &Principal,
        hits: Vec<RetrievedChunk>,
    ) -> Result<(Vec<Citation>, Vec<PromptChunk>, TurnEvidenceTrail), TriageError> {
        let role = principal.role.as_str().to_string();
        let mut citations = Vec::new();
        let mut prompt_chunks = Vec::new();
        let mut trail = TurnEvidenceTrail::default();
        // Several hits usually share one document version: its approved set is fetched once.
        let mut approved_cache: HashMap<(String, i32), BTreeSet<String>> = HashMap::new();
        for hit in hits {
            let raw_scrubbed = scrub_secrets(&hit.content);
            let raw_span = UnicodeScalarSpan::full_of(&raw_scrubbed);
            let raw_visible_sha = sha256_text(&raw_scrubbed);
            trail.retrieved_chunks.push(EvidenceRecord {
                stage: EvidenceStage::RetrievedChunks,
                doc_id: hit.doc_id.clone(),
                doc_version: hit.doc_version,
                chunk_id: hit.chunk_id.clone(),
                content_sha256: hit.content_sha256.clone(),
                source_filename: scrub_secrets(&hit.source_filename),
                section_heading: scrub_secrets(&hit.section_heading),
                source_span: hit.source_span,
                visible_span: Some(raw_span),
                visible_evidence_sha256: Some(raw_visible_sha),
                truncated: false,
                truncation_reason: None,
                exclusion_reason: None,
            });

            let version = i32::try_from(hit.doc_version.get()).map_err(|_| {
                TriageError::new(
                    TriageErrorCode::InvalidArgument,
                    "retrieved doc_version is out of range",
                )
            })?;
            let cache_key = (hit.doc_id.clone(), version);
            let approved = match approved_cache.get(&cache_key) {
                Some(cached) => cached.clone(),
                None => {
                    let fetched: BTreeSet<String> = self
                        .assets
                        .approved_ids(&hit.doc_id, version, std::slice::from_ref(&role))
                        .await?
                        .into_iter()
                        .collect();
                    approved_cache.insert(cache_key, fetched.clone());
                    fetched
                }
            };
            let chunk_id = hit.chunk_id.clone();
            let mut approved_captions = Vec::new();
            for (idx, asset_id) in hit.asset_ids.iter().enumerate() {
                if approved.contains(asset_id) {
                    if let Some(caption) = hit.asset_captions.get(idx) {
                        let clean = scrub_secrets(caption).trim().to_string();
                        if !clean.is_empty() {
                            approved_captions
                                .push(format!("[Approved Screenshot/OCR {asset_id}]: {clean}"));
                        }
                    }
                }
            }
            let is_placeholder_only = sop_core::is_image_only_placeholder(&hit.content);
            if is_placeholder_only && approved_captions.is_empty() && !hit.asset_ids.is_empty() {
                trail.selected_chunks.push(EvidenceRecord {
                    stage: EvidenceStage::SelectedChunks,
                    doc_id: hit.doc_id,
                    doc_version: hit.doc_version,
                    chunk_id,
                    content_sha256: hit.content_sha256,
                    source_filename: scrub_secrets(&hit.source_filename),
                    section_heading: scrub_secrets(&hit.section_heading),
                    source_span: hit.source_span,
                    visible_span: None,
                    visible_evidence_sha256: None,
                    truncated: false,
                    truncation_reason: None,
                    exclusion_reason: Some(
                        sop_core::EvidenceExclusionReason::UnapprovedAssetPlaceholder,
                    ),
                });
                continue;
            }
            let combined_content = if approved_captions.is_empty() {
                hit.content
            } else {
                format!("{}\n{}", hit.content, approved_captions.join("\n"))
            };
            let slice_audit = visible_slice_and_hash(&combined_content, MAX_PROMPT_CHUNK_CHARS);
            let chunk_text = prompt_content(&combined_content);
            let asset_ids = hit
                .asset_ids
                .into_iter()
                .filter(|id| approved.contains(id))
                .collect();
            let citation = Citation {
                doc_id: hit.doc_id,
                chunk_id: Some(chunk_id.clone()),
                source_filename: hit.source_filename,
                segment: hit.segment,
                doc_version: hit.doc_version,
                section_heading: hit.section_heading,
                content_sha256: hit.content_sha256,
                asset_ids,
                visible_evidence_sha256: Some(slice_audit.visible_evidence_sha256.clone()),
                truncated: Some(slice_audit.truncated),
            };
            citation.validate()?;
            trail.selected_chunks.push(EvidenceRecord {
                stage: EvidenceStage::SelectedChunks,
                doc_id: citation.doc_id.clone(),
                doc_version: citation.doc_version,
                chunk_id: chunk_id.clone(),
                content_sha256: citation.content_sha256.clone(),
                source_filename: scrub_secrets(&citation.source_filename),
                section_heading: scrub_secrets(&citation.section_heading),
                source_span: hit.source_span,
                visible_span: Some(slice_audit.visible_span),
                visible_evidence_sha256: Some(slice_audit.visible_evidence_sha256),
                truncated: slice_audit.truncated,
                truncation_reason: if slice_audit.truncated {
                    Some(EvidenceTruncationReason::RetrievalCap)
                } else {
                    None
                },
                exclusion_reason: None,
            });
            prompt_chunks.push(PromptChunk {
                doc_id: citation.doc_id.clone(),
                chunk_id,
                doc_version: citation.doc_version.get(),
                content_sha256: citation.content_sha256.clone(),
                content: chunk_text,
            });
            citations.push(citation);
        }
        Ok((citations, prompt_chunks, trail))
    }

    async fn record_gap(
        &self,
        segment: Option<SopSegment>,
        scrubbed_query: &str,
        session_id: Option<Uuid>,
        now: DateTime<Utc>,
    ) -> Result<TurnRetrieval, TriageError> {
        let effective_segment = segment.unwrap_or(SopSegment::General);
        let query_hash = gap_query_hash(segment, scrubbed_query);
        let gap = self
            .gaps
            .upsert_gap(
                effective_segment,
                &query_hash,
                scrubbed_query,
                session_id,
                now,
            )
            .await?;
        Ok(TurnRetrieval {
            status: MatchStatus::NoSopMatch,
            citations: Vec::new(),
            prompt_chunks: Vec::new(),
            recorded_gap: Some(RecordedGap {
                gap_id: gap.gap_id,
                segment: gap.segment,
                occurrence_count: gap.occurrence_count,
            }),
            evidence_trail: TurnEvidenceTrail::default(),
            timings: RetrievalTimings::default(),
        })
    }

    /// Admin-only "possible revision" lookup delegated to Module #2.
    pub async fn similar_documents(
        &self,
        principal: &Principal,
        title: &str,
        segment: Option<SopSegment>,
        limit: i64,
    ) -> Result<Vec<SimilarDocCandidate>, TriageError> {
        principal.require_admin()?;
        let scrubbed = scrub_secrets(title).trim().to_string();
        if scrubbed.is_empty() {
            return Err(TriageError::new(
                TriageErrorCode::InvalidArgument,
                "title must not be empty",
            ));
        }
        let limit = limit.clamp(1, MAX_SIMILAR_LIMIT as i64) as usize;
        self.retriever
            .find_similar_active_documents(principal.role.as_str(), &scrubbed, segment, limit)
            .await
            .map_err(|err| map_memory_error(&err))
    }
}

/// Offline retriever used by the whole test suite (deterministic, no network).
#[derive(Debug, Default)]
pub struct StaticRetriever {
    hits: Vec<RetrievedChunk>,
    similar: Vec<SimilarDocCandidate>,
    fail_with: Option<SopMemoryErrorCode>,
}

impl StaticRetriever {
    pub fn with_hits(hits: Vec<RetrievedChunk>) -> Self {
        Self {
            hits,
            ..Self::default()
        }
    }

    pub fn with_similar(similar: Vec<SimilarDocCandidate>) -> Self {
        Self {
            similar,
            ..Self::default()
        }
    }

    pub fn failing(code: SopMemoryErrorCode) -> Self {
        Self {
            fail_with: Some(code),
            ..Self::default()
        }
    }
}

#[async_trait::async_trait]
impl SopRetriever for StaticRetriever {
    async fn search(&self, request: SearchRequest) -> Result<SearchResponse, SopMemoryError> {
        if let Some(code) = self.fail_with {
            return Err(SopMemoryError::new(code, "static retriever failure"));
        }
        if request.query.trim().is_empty() {
            return Err(SopMemoryError::new(
                SopMemoryErrorCode::EmptyQuery,
                "query must not be empty",
            ));
        }
        if self.hits.is_empty() {
            return Ok(SearchResponse {
                status: MatchStatus::NoSopMatch,
                hits: Vec::new(),
                timings: Default::default(),
            });
        }
        Ok(SearchResponse {
            status: MatchStatus::Matched,
            hits: self.hits.clone(),
            timings: Default::default(),
        })
    }

    async fn find_similar_active_documents(
        &self,
        caller_role: &str,
        title_text: &str,
        _segment: Option<SopSegment>,
        limit: usize,
    ) -> Result<Vec<SimilarDocCandidate>, SopMemoryError> {
        if caller_role != "admin_sop" {
            return Err(SopMemoryError::new(
                SopMemoryErrorCode::Unauthorized,
                "admin_sop required",
            ));
        }
        if title_text.trim().is_empty() {
            return Err(SopMemoryError::new(
                SopMemoryErrorCode::EmptyQuery,
                "title must not be empty",
            ));
        }
        Ok(self.similar.iter().take(limit).cloned().collect())
    }
}
