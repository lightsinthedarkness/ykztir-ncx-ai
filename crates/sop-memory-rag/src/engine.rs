use crate::embedder::DenseEmbedder;
use crate::error::{SopMemoryError, SopMemoryErrorCode};
use crate::models::{
    MatchStatus, RetrievedChunk, ScoreKind, SearchRequest, SearchResponse, SimilarDocCandidate,
    SopMemoryConfig,
};
use crate::reranker::Reranker;
use crate::tokens::{
    cosine_similarity, custom_stopwords, extract_strict_tokens, normalize_id_stem,
    within_edit_distance_one, StrictTokens,
};
use crate::transport::{ChunkPayload, PointFilter, QdrantTransport, QueryLeg};
use sop_core::{scrub_secrets, SopSegment, SourceType};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

const ADMIN_ROLE: &str = "admin_sop";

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
                || title_terms
                    .iter()
                    .any(|t| within_edit_distance_one(q.as_str(), t.as_str()))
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

/// Guards the BM25-only fallback clause (`dense_cos < min_dense_cosine`) against single-term
/// high-IDF incidental overlap on out-of-scope queries (e.g. `"karyawan"` matching a CRM role
/// glossary slide in an HR leave/reimbursement query).
fn has_sufficient_bm25_lexical_coverage(
    query_terms: &HashSet<String>,
    lexical_text: &str,
    stopwords: &HashSet<&str>,
) -> bool {
    if query_terms.is_empty() {
        return false;
    }
    let doc_terms = extract_lexical_terms(lexical_text, stopwords);
    let matched = query_terms
        .iter()
        .filter(|t| doc_terms.contains(*t))
        .count();
    if query_terms.len() == 1 {
        matched == 1
    } else {
        matched >= 2 && (matched.saturating_mul(5) >= query_terms.len().saturating_mul(2))
    }
}

#[async_trait::async_trait]
pub trait SopRetriever: Send + Sync {
    async fn search(&self, req: SearchRequest) -> Result<SearchResponse, SopMemoryError>;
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
        })
    }

    async fn embed_query_checked(&self, clean_query: &str) -> Result<Vec<f32>, SopMemoryError> {
        let timeout = Duration::from_millis(self.config.query_timeout_ms);
        let inputs = vec![clean_query.to_string()];
        let mut vecs = tokio::time::timeout(timeout, self.embedder.embed(&inputs))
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
        Ok(q_vec)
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
    ) -> Result<Vec<FusedCandidate>, SopMemoryError> {
        let strict: StrictTokens = extract_strict_tokens(clean_query);
        let q_vec = self.embed_query_checked(clean_query).await?;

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

        if batch.len() != expected_legs {
            return Err(SopMemoryError::new(
                SopMemoryErrorCode::QdrantUnavailable,
                "Qdrant query_batch returned unexpected leg count",
            ));
        }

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
        let mut admitted: Vec<FusedCandidate> = acc
            .into_values()
            .filter(|c| {
                let dense_cos = c.dense_cosine.unwrap_or(f32::NEG_INFINITY);
                let bm25_covered = || {
                    has_sufficient_bm25_lexical_coverage(
                        &query_terms,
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

        Ok(admitted)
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
        let clean_query = scrub_secrets(req.query.trim());
        let strict_token_count = extract_strict_tokens(&clean_query).all_tokens().len();
        let top_k = req.top_k.clamp(1, 20);
        let prefetch_limit = (top_k * 10).max(50) as u64;

        let base_filter = PointFilter {
            is_active: if req.include_inactive {
                None
            } else {
                Some(true)
            },
            role_acl_contains: Some(req.caller_role),
            segments_in: Self::build_segments(req.segment, req.include_general),
            source_type: req.source_type,
            ..Default::default()
        };

        let mut admitted = self
            .execute_hybrid_pipeline(
                &clean_query,
                base_filter,
                prefetch_limit,
                req.include_inactive,
            )
            .await?;

        let admitted_count = admitted.len();
        if admitted.is_empty() {
            tracing::info!(
                elapsed_ms = started.elapsed().as_millis() as u64,
                status = "no_sop_match",
                admitted_count = 0usize,
                hit_count = 0usize,
                strict_token_count,
                reranker_enabled = self.reranker.is_enabled(),
                "hybrid_retrieval_completed"
            );
            return Ok(SearchResponse {
                status: MatchStatus::NoSopMatch,
                hits: vec![],
            });
        }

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
            let mut reranked: Vec<(ChunkPayload, f32)> = admitted
                .into_iter()
                .zip(scores)
                .filter(|(_, s)| *s >= min_rerank)
                .map(|(c, s)| (c.payload, s))
                .collect();
            reranked.sort_by(|a, b| {
                b.1.total_cmp(&a.1)
                    .then_with(|| b.0.doc_version.cmp(&a.0.doc_version))
                    .then_with(|| a.0.doc_id.cmp(&b.0.doc_id))
                    .then_with(|| a.0.chunk_id.cmp(&b.0.chunk_id))
            });
            let selected = apply_per_doc_diversity_cap(reranked, top_k, 3, |(p, _)| &p.doc_id);
            selected
                .into_iter()
                .map(|(p, s)| Self::to_retrieved_chunk(p, s, ScoreKind::Reranker))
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

        let status = if hits.is_empty() {
            MatchStatus::NoSopMatch
        } else {
            MatchStatus::Matched
        };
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
            "hybrid_retrieval_completed"
        );
        Ok(SearchResponse { status, hits })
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

        let admitted = self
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
