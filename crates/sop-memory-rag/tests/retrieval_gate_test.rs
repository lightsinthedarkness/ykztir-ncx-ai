#[path = "support/controlled_bm25.rs"]
mod controlled_bm25;

use chrono::Utc;
use controlled_bm25::{controlled_point, ControlledBm25Transport};
use sop_core::{SopSegment, SourceType};
use sop_memory_rag::{
    cosine_similarity, custom_stopwords, extract_strict_tokens, ChunkPayload, CollectionSchemaInfo,
    DenseEmbedder, HybridRetriever, MatchStatus, NoopReranker, PayloadIndexSpec, PayloadUpdate,
    PointFilter, QdrantTransport, QueryLeg, Reranker, ScoreKind, ScoredChunkHit, SearchRequest,
    SopMemoryConfig, SopMemoryError, SopMemoryErrorCode, SopRetriever, StoredPoint,
};
use std::collections::HashSet;
use std::num::NonZeroU32;
use std::sync::{Arc, Mutex};
use uuid::Uuid;

/// Deterministic bag-of-trigrams/words hashed unit-vector embedder for offline retrieval tests.
struct HashEmbedder {
    dim: usize,
    queries_seen: Mutex<Vec<String>>,
}

impl HashEmbedder {
    fn new(dim: usize) -> Self {
        Self {
            dim,
            queries_seen: Mutex::new(vec![]),
        }
    }

    fn encode(&self, text: &str) -> Vec<f32> {
        let sw: HashSet<&str> = custom_stopwords().iter().copied().collect();
        let mut v = vec![0.0f32; self.dim];
        for raw in text.split(|c: char| !c.is_alphanumeric() && c != '_' && c != '-' && c != '/') {
            let tok = raw.to_ascii_lowercase();
            if tok.len() < 2 || sw.contains(tok.as_str()) {
                continue;
            }
            let h = sop_core::sha256_text(&tok);
            let b0 = u32::from_str_radix(&h[0..4], 16).unwrap_or(0) as usize;
            let b1 = u32::from_str_radix(&h[4..8], 16).unwrap_or(1) as usize;
            v[b0 % self.dim] += 1.0;
            v[b1 % self.dim] += 0.5;
        }
        let norm = v.iter().map(|x| x * x).sum::<f32>().sqrt();
        if norm > 0.0 {
            for x in &mut v {
                *x /= norm;
            }
        }
        v
    }
}

#[async_trait::async_trait]
impl DenseEmbedder for HashEmbedder {
    fn dimension(&self) -> usize {
        self.dim
    }

    fn max_length(&self) -> usize {
        1024
    }

    async fn embed(&self, texts: &[String]) -> Result<Vec<Vec<f32>>, SopMemoryError> {
        self.queries_seen
            .lock()
            .expect("lock")
            .extend(texts.iter().cloned());
        Ok(texts.iter().map(|t| self.encode(t)).collect())
    }
}

struct MockReranker {
    enabled: bool,
    return_nan: bool,
    fixed_scores: Option<Vec<f32>>,
}

#[async_trait::async_trait]
impl Reranker for MockReranker {
    fn is_enabled(&self) -> bool {
        self.enabled
    }

    async fn score(&self, _query: &str, documents: &[String]) -> Result<Vec<f32>, SopMemoryError> {
        if self.return_nan {
            return Ok(vec![f32::NAN; documents.len()]);
        }
        if let Some(scores) = &self.fixed_scores {
            return Ok(scores.iter().take(documents.len()).copied().collect());
        }
        // Reverse preference score for testing rerank reordering
        Ok((0..documents.len())
            .map(|i| (documents.len() - i) as f32)
            .collect())
    }
}

#[derive(Default)]
struct QueryFakeTransport {
    points: Mutex<Vec<StoredPoint>>,
    recorded_legs: Mutex<Vec<QueryLeg>>,
    /// Optional forced Leg A dense limit override to simulate BM25-only hits outside Dense top-P.
    force_dense_empty: Mutex<bool>,
}

impl QueryFakeTransport {
    fn add_point(&self, pt: StoredPoint) {
        self.points.lock().expect("lock").push(pt);
    }

    fn matches(pt: &StoredPoint, f: &PointFilter) -> bool {
        let p = &pt.payload;
        if let Some(d) = &f.doc_id {
            if &p.doc_id != d {
                return false;
            }
        }
        if let Some(a) = f.is_active {
            if p.is_active != a {
                return false;
            }
        }
        if let Some(ver) = f.doc_version_eq {
            if p.doc_version.get() != ver {
                return false;
            }
        }
        if let Some(indices) = &f.chunk_indices_in {
            if !indices.contains(&p.chunk_index) {
                return false;
            }
        }
        if let Some(role) = &f.role_acl_contains {
            if !p.role_acl.contains(role) {
                return false;
            }
        }
        if let Some(segs) = &f.segments_in {
            if !segs.contains(&p.segment) {
                return false;
            }
        }
        if let Some(st) = f.source_type {
            if p.source_type != st {
                return false;
            }
        }
        if let Some(toks) = &f.strict_tokens_any {
            if !toks.iter().any(|t| p.strict_tokens.contains(t)) {
                return false;
            }
        }
        true
    }

    fn bm25_sim(query: &str, doc: &str) -> f32 {
        let sw: HashSet<&str> = custom_stopwords().iter().copied().collect();
        let doc_tokens: HashSet<String> = doc
            .split(|c: char| !c.is_alphanumeric())
            .map(|s| s.to_ascii_lowercase())
            .filter(|s| s.len() >= 2 && !sw.contains(s.as_str()))
            .collect();
        let mut score = 0.0f32;
        let mut seen = HashSet::new();
        for raw in query.split(|c: char| !c.is_alphanumeric()) {
            let t = raw.to_ascii_lowercase();
            if t.len() < 2 || sw.contains(t.as_str()) || !seen.insert(t.clone()) {
                continue;
            }
            if doc_tokens.contains(&t) {
                score += 3.5;
            }
        }
        score
    }
}

#[async_trait::async_trait]
impl QdrantTransport for QueryFakeTransport {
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
        points: Vec<StoredPoint>,
    ) -> Result<(), SopMemoryError> {
        let mut guard = self.points.lock().expect("lock");
        for pt in points {
            guard.retain(|existing| {
                !(existing.payload.doc_id == pt.payload.doc_id
                    && existing.payload.doc_version == pt.payload.doc_version
                    && existing.payload.chunk_id == pt.payload.chunk_id)
            });
            guard.push(pt);
        }
        Ok(())
    }

    async fn count_points(
        &self,
        _collection: &str,
        _filter: &PointFilter,
    ) -> Result<u64, SopMemoryError> {
        Ok(0)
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
        *self.recorded_legs.lock().expect("lock") = legs.clone();
        let pts = self.points.lock().expect("lock");
        let force_dense_empty = *self.force_dense_empty.lock().expect("lock");
        let mut results = Vec::with_capacity(legs.len());

        for leg in legs {
            let mut hits: Vec<ScoredChunkHit> = match leg {
                QueryLeg::Dense {
                    vector,
                    filter,
                    limit,
                } => {
                    if force_dense_empty {
                        vec![]
                    } else {
                        let mut v: Vec<ScoredChunkHit> = pts
                            .iter()
                            .filter(|pt| Self::matches(pt, &filter))
                            .map(|pt| ScoredChunkHit {
                                payload: pt.payload.clone(),
                                score: cosine_similarity(&vector, &pt.dense_vector),
                                dense_vector: None,
                            })
                            .collect();
                        v.sort_by(|a, b| b.score.total_cmp(&a.score));
                        v.truncate(limit as usize);
                        v
                    }
                }
                QueryLeg::Bm25 {
                    text,
                    filter,
                    limit,
                    return_dense_vector,
                } => {
                    let mut v: Vec<ScoredChunkHit> = pts
                        .iter()
                        .filter(|pt| Self::matches(pt, &filter))
                        .filter_map(|pt| {
                            let s = Self::bm25_sim(&text, &pt.payload.lexical_text);
                            if s > 0.0 {
                                Some(ScoredChunkHit {
                                    payload: pt.payload.clone(),
                                    score: s,
                                    dense_vector: if return_dense_vector {
                                        Some(pt.dense_vector.clone())
                                    } else {
                                        None
                                    },
                                })
                            } else {
                                None
                            }
                        })
                        .collect();
                    v.sort_by(|a, b| b.score.total_cmp(&a.score));
                    v.truncate(limit as usize);
                    v
                }
                QueryLeg::StrictVector {
                    vector,
                    filter,
                    limit,
                } => {
                    let mut v: Vec<ScoredChunkHit> = pts
                        .iter()
                        .filter(|pt| Self::matches(pt, &filter))
                        .map(|pt| ScoredChunkHit {
                            payload: pt.payload.clone(),
                            score: cosine_similarity(&vector, &pt.dense_vector),
                            dense_vector: None,
                        })
                        .collect();
                    v.sort_by(|a, b| b.score.total_cmp(&a.score));
                    v.truncate(limit as usize);
                    v
                }
            };
            results.push(std::mem::take(&mut hits));
        }
        Ok(results)
    }

    async fn scroll_chunks(
        &self,
        _collection: &str,
        filter: &PointFilter,
        limit: u32,
    ) -> Result<Vec<ChunkPayload>, SopMemoryError> {
        let pts = self.points.lock().expect("lock");
        let mut out: Vec<ChunkPayload> = pts
            .iter()
            .filter(|pt| Self::matches(pt, filter))
            .map(|pt| pt.payload.clone())
            .collect();
        out.sort_by_key(|p| p.chunk_index);
        out.truncate(limit as usize);
        Ok(out)
    }
}

fn make_stored_point(
    emb: &HashEmbedder,
    key: (&str, u32, &str),
    seg: SopSegment,
    is_active: bool,
    roles: &[&str],
    text: &str,
) -> StoredPoint {
    let (doc_id, ver, chunk_id) = key;
    let nz = NonZeroU32::new(ver).expect("nz");
    let vec = emb.encode(text);
    let strict = extract_strict_tokens(text).all_tokens();
    StoredPoint {
        point_id: Uuid::new_v4(),
        dense_vector: vec,
        payload: ChunkPayload {
            revision_seq: 0,
            chunk_id: chunk_id.to_string(),
            chunk_index: 0,
            doc_id: doc_id.to_string(),
            source_filename: format!("{doc_id}.docx"),
            source_file_sha256: "fhash".to_string(),
            segment: seg,
            source_type: SourceType::Sop,
            doc_version: nz,
            is_active,
            valid_from: Utc::now(),
            valid_until: None,
            role_acl: roles.iter().map(|s| (*s).to_string()).collect(),
            section_path: vec!["BAB 1".to_string()],
            section_heading: "BAB 1".to_string(),
            content: text.to_string(),
            has_code_or_cli: true,
            oversized_atomic_split: false,
            asset_ids: vec![],
            asset_captions: vec![],
            content_sha256: sop_core::sha256_text(text),
            lexical_text: text.to_string(),
            strict_tokens: strict,
            ingest_run_id: "run-1".to_string(),
            source_span: None,
        },
    }
}

#[tokio::test]
async fn f7_ncx_sop_009_synonym_retrieval_hits_top5_without_weakening_oos_gate() {
    let query = "EBIS di prod: tiket perubahan belum memuat bukti cadangan konfigurasi. Bukti apa yang wajib dilampirkan pada tiket setelah perubahan?";
    let cfg = SopMemoryConfig::default();
    assert_eq!(
        (
            cfg.min_dense_cosine,
            cfg.min_bm25_solo_score,
            cfg.min_lexical_floor_cosine
        ),
        (0.55, 3.0, 0.45)
    );
    // A synthetic vocabulary isolates the synonym signal. This cannot establish
    // live recall on the EBIS fixture, which still needs the D2 measurement.
    struct CorpusEmbedder {
        hash: HashEmbedder,
        vocabulary: HashSet<&'static str>,
    }

    #[async_trait::async_trait]
    impl DenseEmbedder for CorpusEmbedder {
        fn dimension(&self) -> usize {
            self.hash.dimension()
        }
        fn max_length(&self) -> usize {
            self.hash.max_length()
        }
        async fn embed(&self, texts: &[String]) -> Result<Vec<Vec<f32>>, SopMemoryError> {
            self.hash
                .queries_seen
                .lock()
                .unwrap()
                .extend_from_slice(texts);
            Ok(texts
                .iter()
                .map(|text| {
                    let lower = text.to_ascii_lowercase();
                    let terms = lower
                        .split(|c: char| !c.is_alphanumeric())
                        .filter(|w| self.vocabulary.contains(w))
                        .collect::<Vec<_>>();
                    self.hash.encode(&terms.join(" "))
                })
                .collect())
        }
    }

    let transport = Arc::new(QueryFakeTransport::default());
    let target = "sop-ebis-https-handover.md";
    let corpus = [
        (target, "backup arsip"),
        ("quote", "quote agreement"),
        ("activation", "activation order pelanggan layanan baru"),
        ("access", "akses layanan"),
        ("billing", "tagihan"),
        (
            "disconnect",
            "disconnect order terminasi sambungan pelanggan",
        ),
        ("serial", "serial number"),
    ];
    let emb = Arc::new(CorpusEmbedder {
        hash: HashEmbedder::new(4096),
        vocabulary: corpus
            .iter()
            .flat_map(|(_, text)| text.split_whitespace())
            .collect(),
    });
    assert_eq!(QueryFakeTransport::bm25_sim(query, corpus[0].1), 0.0);
    assert!(query
        .split_whitespace()
        .all(|word| !emb.vocabulary.contains(word)));
    for (id, text) in corpus {
        transport.add_point(make_stored_point(
            &emb.hash,
            (id, 2, "c0"),
            SopSegment::Ebis,
            true,
            &["user_kantor"],
            text,
        ));
    }
    let retriever =
        HybridRetriever::new(cfg, transport.clone(), emb.clone(), Arc::new(NoopReranker)).unwrap();
    let mut req = SearchRequest::new(query, "user_kantor");
    req.segment = Some(SopSegment::Ebis);
    req.top_k = 5;
    let response = retriever.search(req).await.unwrap();
    assert_eq!(response.status, MatchStatus::Matched);
    assert_eq!(response.hits.len(), 1);
    assert_eq!(response.hits[0].doc_id, target);
    assert_eq!(response.hits[0].doc_version.get(), 2);
    assert_eq!(
        emb.hash.queries_seen.lock().unwrap()[0],
        format!(
            "{query} backup arsip konfigurasi layanan terdampak untuk rollback catatan eksekusi"
        )
    );
    assert!(transport.recorded_legs.lock().unwrap().iter().any(|leg|
        matches!(leg, QueryLeg::Bm25 { text, .. } if text.contains("backup") && text.contains("cadangan"))));
    let serial_query = "EBIS cek SN";
    let serial = retriever
        .search(SearchRequest::new(serial_query, "user_kantor"))
        .await
        .unwrap();
    assert_eq!(
        emb.hash.queries_seen.lock().unwrap().last().unwrap(),
        "EBIS cek SN serial number"
    );
    assert_eq!(serial.status, MatchStatus::Matched);
    assert_eq!(serial.hits[0].doc_id, "serial");
    for q in [
        "EBIS cek SN recipe",
        "How do I map LDAP sn to last name in our school account provisioning workflow?",
        "Bagaimana membuat cadangan konfigurasi router rumah untuk SSID Venue sebelum perubahan sandi?",
        "Bagaimana membuat cadangan konfigurasi router rumah sebelum perubahan SSID? WMS di QGIS itu apa?",
        "Bagaimana membuat cadangan konfigurasi router rumah sebelum perubahan SSID?\nWMS di QGIS itu apa?",
        "Bagaimana membuat cadangan konfigurasi router rumah sebelum perubahan SSID\nWMS di QGIS itu apa?",
        "Bagaimana membuat cadangan konfigurasi QGIS sebelum perubahan peta OSM Bima?",
        "How do I list molybdenum (Mo) and tin (Sn) in the NCX file of my chemistry EPUB?",
        "Apakah file NCX perlu atribut untuk bab tentang timah (Sn) di EPUB?",
        "What is the retail price of tin (Sn) on an EPUB NCX page with a qoute from a book?",
        "How do I map LDAP sn to last name in our school account provisioning process?",
        "Bagaimana membuat cadangan konfigurasi router rumah sebelum perubahan SSID? Apakah WMS tersedia di QGIS?",
        "How do I list tin (Sn) in the NCX file of my chemistry EPUB?",
        "How do I list Mo and Sn in toc.ncx or .ncx or ncx-index?",
        "What is the retail price of a scone tray made of tin (Sn) in St Louis, MO?",
        "Can I tag tin (Sn) on an OSM retail map imported via WMS and EAI?",
        "NCX atribut",
        "NCX qoute",
        "NCX Mo",
        "MO NCX AO SN",
        "EBIS konfig SN",
        "EBIS agrement SN",
        "How does Terraform provisioning workflow handle a tin (Sn) asset tag?",
        "Azure AD provisioning workflow: bagaimana membuat cadangan konfigurasi sebelum perubahan?",
        "Cloud server provisioning workflow SN",
        "Edit /books/ncx/chapter1.xhtml for tin (Sn) check AO",
        "See https://example.com/ncx/docs for tin (Sn) AO",
        "Check file epub/ncx file for Sn in St Louis MO",
        "EPUB ncx:chapter1 for tin (Sn) MO",
        "https://github.com/org/ebis/issues/12 AO SN",
        "Hotel guest SSID venue Wi-Fi: bagaimana membuat cadangan konfigurasi sebelum perubahan?",
        "WMS provisioning untuk sekolah dengan tin (Sn)",
        "epub/ncx cek SN",
        "ncx/toc.xml cek SN",
        "/books/ncx/chapter1.xhtml cek SN",
        "https://example.com/ncx/docs cek SN",
        "ncx:chapter1 cek SN",
        "https://github.com/org/ebis/issues/12 cek SN",
        "EBIS cek? SN",
        "EBIS cek! SN",
        "EBIS cek; SN",
        "EBIS cek\nSN",
        "EBIS cek. SN",
        "What is the retail price of a tin (Sn) scone tray?",
        "Bagaimana membuat cadangan konfigurasi layer WMS di QGIS sebelum perubahan peta?",
        "How do I add an EPUB .ncx entry for the chapter on tin (Sn)?",
        "What is the retail price of a scone and tin (Sn) baking tray?",
        "I want to buy a scone at a retail bakery, is Sn metal safe?",
        "OpenStreetMap (OSM) retail store workflow: check Sn label",
        "Bagaimana membuat cadangan konfigurasi router Wi-Fi gudang WMS sebelum perubahan SSID?",
        "Bagaimana membuat cadangan konfigurasi server OSM sebelum perubahan jadwal?",
        "Bagaimana membuat cadangan konfigurasi situs recipe scone sebelum perubahan?",
        "retail scone SN",
        "wms konfigurasi SN",
        "ssid retail SN",
        "osm workflow SN",
        "ncx-config SN",
        "toc.ncx SN",
        "How do I create SSID on my home router for tin (Sn)?",
        "EBIS retail SN",
        "EBIS scone SN",
        "How do I check ncx for tin (Sn)?",
        "Is tin (Sn) safe for a scone baking tray?",
        "Bagaimana membuat cadangan konfigurasi router Wi-Fi rumah sebelum perubahan SSID?",
        "What is the retail price of tin (Sn)?",
        "Bagaimana membuat cadangan konfigurasi laptop pribadi sebelum perubahan OS?",
        "General chemistry: is Sn a metal?",
        "workflow SN",
        "provisioning SN",
        "konfigurasi SN",
        "resep baso",
        "recipe scone",
        "cuti tahunan AO",
        "parkir cadangan",
        "slip gaji karyawan",
        "cuaca hari ini",
        "How do I book a flight?",
        "ao mo do so ro sn",
        "tiket konser dan oli cadangan",
        "How do I reset the portal password?",
        "order baso di kantin",
    ] {
        let session = sop_memory_rag::normalizer::append_ncx_typo_phrases(q);
        assert_eq!(session.as_bytes(), q.as_bytes(), "{q}");
        let result = retriever
            .search(SearchRequest::new(&session, "user_kantor"))
            .await
            .unwrap();
        assert_eq!(
            emb.hash
                .queries_seen
                .lock()
                .unwrap()
                .last()
                .unwrap()
                .as_bytes(),
            q.as_bytes(),
            "{q}"
        );
        assert_eq!(result.status, MatchStatus::NoSopMatch, "{q}");
        assert!(result.hits.is_empty());
    }
    // Fixture-vocabulary raw-token controls: verify byte-equal non-expansion
    // only (the synthetic fixture contains `("quote", "quote agreement")` and
    // `(target, "backup arsip")`, so raw literal "agreement" and "backup" each
    // hit cosine 0.707 independently of normalization).
    for raw in [
        "How do I backup my EPUB ncx/toc.xml konfigurasi sebelum perubahan?",
        "NCX backup server untuk konfigurasi sebelum perubahan",
        "Can I get a quote new install for a tin (Sn) roof?",
        "How do I modify agreement terms for my apartment in St Louis, MO?",
        "How do I backup a scone recipe website konfigurasi sebelum perubahan?",
    ] {
        let session = sop_memory_rag::normalizer::append_ncx_typo_phrases(raw);
        assert_eq!(session.as_bytes(), raw.as_bytes(), "{raw}");
        assert_eq!(
            sop_memory_rag::normalize_ncx_query(&session).as_bytes(),
            raw.as_bytes(),
            "{raw}"
        );
    }
}

// Replay the BM25 leg using the normalized candidate scores in the F7.1
// cycle-2 report (before/after tables). Excerpts come from evals/fixtures/sop:
// v2/sop-ebis-https-handover.md and v1/sop-general-escalation.md.
// This exercises default lexical admission, not live embeddings or RRF ranks.
#[tokio::test]
async fn change_evidence_replay_admits_only_the_covered_v2_rollback_chunk_at_defaults() {
    let query = "EBIS di prod: tiket perubahan belum memuat bukti cadangan konfigurasi. Bukti apa yang wajib dilampirkan pada tiket setelah perubahan?";
    let rollback = "SOP EBIS 4. Rollback Kembalikan ssl.conf dan keystore per-layanan dari cadangan. Restart layanan terdampak, lalu catat rollback pada tiket beserta waktu eksekusi manual.";
    let prerequisites = "SOP EBIS 1. Prasyarat Akses baca ke direktori konfigurasi OHS pada server yang dituju. Jendela perubahan disetujui untuk lingkungan prod, cons, sit, atau uat.";
    let procedure = "SOP EBIS 2. Prosedur Restart hanya layanan yang terdampak (per-layanan), bukan seluruh server aplikasi. Catat waktu eksekusi manual dan hasil verifikasi pada tiket perubahan.";
    let escalation = "SOP GENERAL 3. Verifikasi Pastikan tiket memuat bukti dan severity akhir. Pastikan handover ditulis sebelum shift berakhir.";
    let candidate = |id, version, chunk: usize, text: &str, bm25, cosine| {
        let mut hit = controlled_point(id, version, &format!("c{chunk}"), bm25, cosine);
        hit.payload.chunk_index = chunk;
        hit.payload.lexical_text = text.to_owned();
        hit.payload.content = text.to_owned();
        hit
    };
    // Keep today's query fixed. The old scores alone cannot clear the floor,
    // even with the added vocabulary. The new rollback score needs coverage.
    let before = vec![
        candidate("escalation", 1, 3, escalation, 21.254616, 0.3291003),
        candidate("handover", 2, 1, prerequisites, 19.85231, 0.2826848),
        candidate("handover", 2, 4, rollback, 19.78733, 0.2839574),
    ];
    let after = vec![
        candidate("handover", 2, 4, rollback, 45.82754, 0.4659727),
        candidate("handover", 2, 2, procedure, 29.346952, 0.36929914),
        candidate("handover", 2, 1, prerequisites, 22.541382, 0.3418067),
    ];
    for (hits, expected) in [
        (before, MatchStatus::NoSopMatch),
        (after, MatchStatus::Matched),
    ] {
        let retriever = HybridRetriever::new(
            SopMemoryConfig::default(),
            Arc::new(ControlledBm25Transport { hits }),
            Arc::new(ControlledConstEmbedder {
                vec: vec![1.0, 0.0],
            }),
            Arc::new(NoopReranker),
        )
        .unwrap();
        let result = retriever
            .search(SearchRequest::new(query, "user_kantor"))
            .await
            .unwrap();
        assert_eq!(result.status, expected);
        if expected == MatchStatus::NoSopMatch {
            assert!(result.hits.is_empty());
        } else {
            assert_eq!(result.hits.len(), 1);
            let hit = &result.hits[0];
            assert_eq!(hit.doc_id, "handover");
            assert_eq!((hit.doc_version.get(), hit.chunk_index), (2, 4));
        }
    }
}

#[tokio::test]
async fn change_control_vocabulary_retrieves_rollback_and_execution_records() {
    let transport = Arc::new(QueryFakeTransport::default());
    let emb = Arc::new(HashEmbedder::new(4096));
    for (id, text) in [
        (
            "recovery",
            "rollback layanan terdampak dari arsip konfigurasi",
        ),
        ("record", "catatan eksekusi tiket"),
    ] {
        transport.add_point(make_stored_point(
            &emb,
            (id, 1, "c0"),
            SopSegment::Wibs,
            true,
            &["user_kantor"],
            text,
        ));
    }
    let retriever = HybridRetriever::new(
        SopMemoryConfig::default(),
        transport,
        emb,
        Arc::new(NoopReranker),
    )
    .unwrap();
    for (query, expected) in [
        ("WIBS cadangan konfigurasi sebelum perubahan", "recovery"),
        ("NCX tiket perubahan", "record"),
    ] {
        let mut req = SearchRequest::new(query, "user_kantor");
        req.segment = Some(SopSegment::Wibs);
        let response = retriever.search(req).await.unwrap();
        assert_eq!(response.status, MatchStatus::Matched, "{query}");
        assert_eq!(response.hits[0].doc_id, expected);
    }
}

#[tokio::test]
async fn constructor_and_search_enforce_fail_closed_reranker_acl_segment_and_scrub() {
    let transport = Arc::new(QueryFakeTransport::default());
    let emb = Arc::new(HashEmbedder::new(64));

    // Active reranker with min_rerank_score: None MUST fail at construction
    let active_rr = Arc::new(MockReranker {
        enabled: true,
        return_nan: false,
        fixed_scores: None,
    });
    let err = HybridRetriever::new(
        SopMemoryConfig::default(),
        transport.clone(),
        emb.clone(),
        active_rr,
    )
    .err()
    .expect("active reranker without min_rerank_score must fail");
    assert_eq!(err.code, SopMemoryErrorCode::InvalidArgument);

    let retriever = HybridRetriever::new(
        SopMemoryConfig::default(),
        transport.clone(),
        emb.clone(),
        Arc::new(NoopReranker),
    )
    .expect("retriever");

    // Empty query
    assert_eq!(
        retriever
            .search(SearchRequest::new("   ", "user_kantor"))
            .await
            .expect_err("empty query")
            .code,
        SopMemoryErrorCode::EmptyQuery
    );
    // Untrimmed role
    assert_eq!(
        retriever
            .search(SearchRequest::new("ORA-01017", " user_kantor "))
            .await
            .expect_err("untrimmed role")
            .code,
        SopMemoryErrorCode::InvalidRoleAcl
    );
    // Non-admin include_inactive
    let mut bad_inactive = SearchRequest::new("ORA-01017", "user_kantor");
    bad_inactive.include_inactive = true;
    assert_eq!(
        retriever
            .search(bad_inactive)
            .await
            .expect_err("non-admin inactive")
            .code,
        SopMemoryErrorCode::UnauthorizedInactiveAccess
    );

    // Query with secret is scrubbed before embedding & filter applied to every leg
    let mut req = SearchRequest::new("error ORA-01017 -storepass TopSecret99", "user_kantor");
    req.segment = Some(SopSegment::Ebis);
    let _ = retriever.search(req).await.expect("search ok");
    assert!(emb
        .queries_seen
        .lock()
        .expect("lock")
        .iter()
        .all(|q| !q.contains("TopSecret99")));
    let legs = transport.recorded_legs.lock().expect("lock").clone();
    assert_eq!(
        legs.len(),
        3,
        "Dense + BM25 + StrictVector legs expected for ORA-01017"
    );
    for leg in &legs {
        let f = match leg {
            QueryLeg::Dense { filter, .. }
            | QueryLeg::Bm25 { filter, .. }
            | QueryLeg::StrictVector { filter, .. } => filter,
        };
        assert_eq!(f.is_active, Some(true));
        assert_eq!(f.role_acl_contains.as_deref(), Some("user_kantor"));
        assert_eq!(
            f.segments_in.as_deref(),
            Some(&[SopSegment::Ebis, SopSegment::General][..])
        );
    }
}

#[tokio::test]
async fn bm25_only_vector_cosine_strict_domain_vs_path_and_ood_nosopmatch_work() {
    let transport = Arc::new(QueryFakeTransport::default());
    let emb = Arc::new(HashEmbedder::new(64));

    transport.add_point(make_stored_point(
        &emb,
        ("doc_ora01017", 1, "doc_ora01017:v1:0"),
        SopSegment::Ebis,
        true,
        &["user_kantor", "admin_sop"],
        "Error ORA-01017 invalid username password logon denied Siebel Oracle 12c",
    ));
    transport.add_point(make_stored_point(
        &emb,
        ("doc_chmod", 1, "doc_chmod:v1:0"),
        SopSegment::General,
        true,
        &["user_kantor", "admin_sop"],
        "Atur permission skrip backup chmod 750 /opt/Siebel16/scripts/backup.sh dan cek /etc/hosts server produksi",
    ));

    let retriever = HybridRetriever::new(
        SopMemoryConfig::default(),
        transport.clone(),
        emb.clone(),
        Arc::new(NoopReranker),
    )
    .expect("retriever");

    // 1. OOD Indonesian with stopwords -> NoSopMatch
    let ood1 = retriever
        .search(SearchRequest::new(
            "bagaimana cara memasak nasi goreng di rumah untuk keluarga yang enak",
            "user_kantor",
        ))
        .await
        .expect("ood1");
    assert_eq!(ood1.status, MatchStatus::NoSopMatch);
    assert!(ood1.hits.is_empty());

    // 2. OOD generic CLI ("chmod") -> NOT in strict_tokens & low cosine -> NoSopMatch
    let ood2 = retriever
        .search(SearchRequest::new(
            "cara chmod file musik mp3 favorit di laptop pribadi rumah",
            "user_kantor",
        ))
        .await
        .expect("ood2");
    assert_eq!(ood2.status, MatchStatus::NoSopMatch);

    // 3. OOD generic OS path ("/etc/hosts") -> Priority 3 path requires dense_cosine >= 0.45 -> NoSopMatch
    let ood3 = retriever
        .search(SearchRequest::new(
            "edit /etc/hosts untuk blokir iklan game online rumah tangga",
            "user_kantor",
        ))
        .await
        .expect("ood3");
    assert_eq!(ood3.status, MatchStatus::NoSopMatch);

    // 4. Bare lowercase Priority 1 domain ID ("ora-01017") -> unconditional strict_domain_id_hit -> Matched!
    let bare = retriever
        .search(SearchRequest::new("ora-01017", "user_kantor"))
        .await
        .expect("bare");
    assert_eq!(bare.status, MatchStatus::Matched);
    assert_eq!(bare.hits[0].doc_id, "doc_ora01017");
    assert_eq!(bare.hits[0].score_kind, ScoreKind::Rrf);

    // 5. Simulate BM25-only hit (Leg A Dense empty, Leg B returns dense vector via VectorsSelector)
    *transport.force_dense_empty.lock().expect("lock") = true;
    let bm25_only = retriever
        .search(SearchRequest::new(
            "invalid username password logon denied Siebel Oracle 12c",
            "user_kantor",
        ))
        .await
        .expect("bm25_only");
    assert_eq!(
        bm25_only.status,
        MatchStatus::Matched,
        "BM25-only hit must survive via Leg B dense vector cosine!"
    );
    assert_eq!(bm25_only.hits[0].doc_id, "doc_ora01017");
}

#[tokio::test]
async fn composite_key_dedup_preserves_multiversion_for_admin_and_collapses_for_active_queries() {
    let transport = Arc::new(QueryFakeTransport::default());
    let emb = Arc::new(HashEmbedder::new(64));

    // Deliberately use NON-versioned chunk_id "c0" across v1 and v2 to verify composite key (doc_id, doc_version, chunk_id)
    transport.add_point(make_stored_point(
        &emb,
        ("doc_same", 1, "c0"),
        SopSegment::Ebis,
        false,
        &["user_kantor", "admin_sop"],
        "Error ORA-01017 prosedur lama v1",
    ));
    transport.add_point(make_stored_point(
        &emb,
        ("doc_same", 2, "c0"),
        SopSegment::Ebis,
        true,
        &["user_kantor", "admin_sop"],
        "Error ORA-01017 prosedur baru v2",
    ));
    transport.add_point(make_stored_point(
        &emb,
        ("doc_same", 2, "c1"),
        SopSegment::Ebis,
        true,
        &["user_kantor", "admin_sop"],
        "Error ORA-01017 verifikasi lanjutan v2",
    ));

    let retriever = HybridRetriever::new(
        SopMemoryConfig::default(),
        transport.clone(),
        emb.clone(),
        Arc::new(NoopReranker),
    )
    .expect("retriever");

    // Admin with include_inactive = true gets BOTH v1 and v2 (no collision on "c0"!)
    let mut admin_req = SearchRequest::new("ORA-01017", "admin_sop");
    admin_req.include_inactive = true;
    admin_req.top_k = 10;
    let admin_res = retriever.search(admin_req).await.expect("admin res");
    assert_eq!(admin_res.status, MatchStatus::Matched);
    assert_eq!(admin_res.hits.len(), 3);
    assert!(admin_res.hits.iter().any(|h| h.doc_version.get() == 1));
    assert!(admin_res.hits.iter().any(|h| h.doc_version.get() == 2));

    // If v1 is transiently active during step 5-6 window, include_inactive=false collapses to ALL chunks of v2 only
    transport.points.lock().expect("lock")[0].payload.is_active = true;
    let user_res = retriever
        .search(SearchRequest::new("ORA-01017", "user_kantor"))
        .await
        .expect("user res");
    assert_eq!(user_res.status, MatchStatus::Matched);
    assert_eq!(
        user_res.hits.len(),
        2,
        "must retain ALL chunks of max_doc_version (v2)"
    );
    assert!(user_res.hits.iter().all(|h| h.doc_version.get() == 2));
}

#[tokio::test]
async fn active_reranker_reorders_filters_nan_and_similar_docs_groups_by_doc_id() {
    let transport = Arc::new(QueryFakeTransport::default());
    let emb = Arc::new(HashEmbedder::new(64));

    // Add 3 chunks for doc_a and 1 chunk for doc_b
    for i in 0..3 {
        let cid = format!("doc_a:v1:{i}");
        transport.add_point(make_stored_point(
            &emb,
            ("doc_a", 1, &cid),
            SopSegment::Ebis,
            true,
            &["admin_sop"],
            "SOP Restart WfProcMgr Siebel 16 srvrmgr",
        ));
    }
    transport.add_point(make_stored_point(
        &emb,
        ("doc_b", 2, "doc_b:v2:0"),
        SopSegment::General,
        true,
        &["admin_sop"],
        "Panduan Restart WfProcMgr Enterprise Server",
    ));

    // NaN reranker rejected
    let nan_rr = Arc::new(MockReranker {
        enabled: true,
        return_nan: true,
        fixed_scores: None,
    });
    let cfg = SopMemoryConfig {
        min_rerank_score: Some(0.5),
        ..SopMemoryConfig::default()
    };
    let r_nan =
        HybridRetriever::new(cfg.clone(), transport.clone(), emb.clone(), nan_rr).expect("r_nan");
    assert_eq!(
        r_nan
            .search(SearchRequest::new("Restart WfProcMgr", "admin_sop"))
            .await
            .expect_err("nan rerank")
            .code,
        SopMemoryErrorCode::RerankFailed
    );

    // Valid reranker filters below min_rerank_score & emits ScoreKind::Reranker
    let good_rr = Arc::new(MockReranker {
        enabled: true,
        return_nan: false,
        fixed_scores: Some(vec![-0.2, 2.5, 0.1, 1.0]),
    });
    let r_good =
        HybridRetriever::new(cfg, transport.clone(), emb.clone(), good_rr).expect("r_good");
    let res = r_good
        .search(SearchRequest::new("Restart WfProcMgr", "admin_sop"))
        .await
        .expect("reranked");
    assert_eq!(res.status, MatchStatus::Matched);
    assert_eq!(res.hits.len(), 2);
    assert_eq!(res.hits[0].score_kind, ScoreKind::Reranker);
    assert!((res.hits[0].score - 2.5).abs() < 1e-6);

    // find_similar_active_documents: non-admin rejected, limit=0 empty, grouped by doc_id with segment
    let r_noop = HybridRetriever::new(
        SopMemoryConfig::default(),
        transport,
        emb,
        Arc::new(NoopReranker),
    )
    .expect("r_noop");
    assert_eq!(
        r_noop
            .find_similar_active_documents("user_kantor", "Restart WfProcMgr", None, 5)
            .await
            .expect_err("non-admin")
            .code,
        SopMemoryErrorCode::Unauthorized
    );
    assert!(r_noop
        .find_similar_active_documents("admin_sop", "Restart WfProcMgr", None, 0)
        .await
        .expect("limit 0")
        .is_empty());
    let sims = r_noop
        .find_similar_active_documents("admin_sop", "Restart WfProcMgr", Some(SopSegment::Ebis), 5)
        .await
        .expect("similar");
    assert_eq!(
        sims.len(),
        2,
        "must group 3 chunks of doc_a into 1 doc + doc_b"
    );
    assert!(sims
        .iter()
        .any(|s| s.doc_id == "doc_a" && s.segment == SopSegment::Ebis));
    assert!(sims
        .iter()
        .any(|s| s.doc_id == "doc_b" && s.segment == SopSegment::General));
}

#[tokio::test]
async fn retrieval_recall_offline_meets_90_percent_at_5() {
    let transport = Arc::new(QueryFakeTransport::default());
    let emb = Arc::new(HashEmbedder::new(128));

    let corpus = [
        ("ORA-01017", "Error ORA-01017 invalid username password logon denied Oracle 12c tnsnames"),
        ("ORA-12154", "Error ORA-12154 TNS could not resolve connect identifier tnsnames sqlnet"),
        ("ORA-12541", "Error ORA-12541 TNS no listener lsnrctl status firewall port 1521"),
        ("S_ORDER_X", "Tabel S_ORDER_X menyimpan extension column ATTRIB_03 order kustom EBIS"),
        ("S_ORDER", "Tabel S_ORDER header utama order NCX kolom ORDER_NUM STATUS_CD"),
        ("CX_NCX_ORD", "Tabel CX_NCX_ORD staging provisioning WIBS indeks ROW_ID"),
        ("SBL-EAI-04307", "Error SBL-EAI-04307 HTTP inbound transport gagal endpoint NCX EAIObjMgr"),
        ("SBL-DAT-00225", "Error SBL-DAT-00225 object manager query BC compile SRF ulang"),
        ("srvrmgr", "Restart komponen Workflow Process Manager srvrmgr restart comp WfProcMgr Running"),
        ("keytool", "Import sertifikat TLS SSL keystore Tomcat keytool importcert /opt/Siebel16/certs/gw.crt"),
        ("login_gagal", "User tidak bisa login Siebel Web Client akun belum aktif cek SCCObjMgr LDAP eapps.cfg"),
        ("handover", "Format Handover Note shift MO NCX ringkasan insiden status tiket eskalasi PIC"),
        ("ebis_onboard", "Prosedur onboarding pelanggan EBIS validasi NPWP buat Account Provisioning"),
        ("retail_upgrade", "Prosedur upgrade paket RETAIL cek eligibility asset Modify order Completed"),
        ("wibs_aktivasi", "Prosedur aktivasi layanan WIBS ketersediaan port workflow Activation sinyal"),
    ];

    for (id, text) in corpus {
        let cid = format!("{id}:v1:0");
        transport.add_point(make_stored_point(
            &emb,
            (id, 1, &cid),
            SopSegment::General,
            true,
            &["user_kantor", "admin_sop"],
            text,
        ));
    }

    let retriever = HybridRetriever::new(
        SopMemoryConfig::default(),
        transport,
        emb,
        Arc::new(NoopReranker),
    )
    .expect("retriever");

    let queries = [
        ("ora-01017 logon denied", "ORA-01017"),
        ("ORA-12154 tnsnames", "ORA-12154"),
        ("ORA-12541 lsnrctl listener port 1521", "ORA-12541"),
        ("tabel s_order_x kolom ATTRIB_03", "S_ORDER_X"),
        ("header S_ORDER ORDER_NUM STATUS_CD", "S_ORDER"),
        ("staging WIBS CX_NCX_ORD", "CX_NCX_ORD"),
        ("SBL-EAI-04307 inbound HTTP EAIObjMgr", "SBL-EAI-04307"),
        ("SBL-DAT-00225 compile SRF object manager", "SBL-DAT-00225"),
        ("restart WfProcMgr pakai srvrmgr", "srvrmgr"),
        (
            "import sertifikat TLS keystore keytool /opt/Siebel16/certs/gw.crt",
            "keytool",
        ),
        (
            "tidak bisa login Siebel Web Client belum aktif",
            "login_gagal",
        ),
        ("format Handover Note shift insiden eskalasi", "handover"),
        ("onboarding pelanggan EBIS validasi NPWP", "ebis_onboard"),
        (
            "upgrade paket RETAIL eligibility asset Modify",
            "retail_upgrade",
        ),
        ("aktivasi layanan WIBS ketersediaan port", "wibs_aktivasi"),
    ];

    let mut hits_at_5 = 0usize;
    for (q, expected) in queries {
        let res = retriever
            .search(SearchRequest::new(q, "user_kantor"))
            .await
            .expect("search");
        assert_eq!(res.status, MatchStatus::Matched, "expected match for '{q}'");
        if res.hits.iter().take(5).any(|h| h.doc_id == expected) {
            hits_at_5 += 1;
        }
    }
    let recall = hits_at_5 as f64 / queries.len() as f64;
    assert!(
        recall >= 0.90,
        "offline Recall@5 was {recall:.2} ({hits_at_5}/{}) < 0.90",
        queries.len()
    );
}

#[tokio::test]
async fn edge_cases_bad_embedder_bad_reranker_and_similar_doc_guards() {
    let transport = Arc::new(QueryFakeTransport::default());
    let emb = Arc::new(HashEmbedder::new(64));
    transport.add_point(make_stored_point(
        &emb,
        ("doc_ora", 1, "doc_ora:v1:0"),
        SopSegment::Ebis,
        true,
        &["user_kantor", "admin_sop"],
        "ORA-01017 invalid username password logon denied",
    ));

    // Zero-dimension embedder rejected
    let zero_emb = Arc::new(HashEmbedder::new(0));
    assert_eq!(
        HybridRetriever::new(
            SopMemoryConfig::default(),
            transport.clone(),
            zero_emb,
            Arc::new(NoopReranker),
        )
        .err()
        .expect("zero dim")
        .code,
        SopMemoryErrorCode::InvalidArgument
    );

    // Reranker returning mismatched length fails closed with RerankFailed
    let cfg_rr = SopMemoryConfig {
        min_rerank_score: Some(0.0),
        ..SopMemoryConfig::default()
    };
    let ret_len = HybridRetriever::new(
        cfg_rr.clone(),
        transport.clone(),
        emb.clone(),
        Arc::new(MockReranker {
            enabled: true,
            return_nan: false,
            fixed_scores: Some(vec![]),
        }),
    )
    .expect("ret len");
    assert_eq!(
        ret_len
            .search(SearchRequest::new("ORA-01017 logon denied", "user_kantor"))
            .await
            .expect_err("len rerank")
            .code,
        SopMemoryErrorCode::RerankFailed
    );

    // Reranker filtering all candidates below min_rerank_score yields NoSopMatch
    let ret_low = HybridRetriever::new(
        cfg_rr,
        transport.clone(),
        emb.clone(),
        Arc::new(MockReranker {
            enabled: true,
            return_nan: false,
            fixed_scores: Some(vec![-5.0]),
        }),
    )
    .expect("ret low");
    let low_res = ret_low
        .search(SearchRequest::new("ORA-01017 logon denied", "user_kantor"))
        .await
        .expect("low rerank ok");
    assert_eq!(low_res.status, MatchStatus::NoSopMatch);
    assert!(low_res.hits.is_empty());

    // include_general = false excludes SopSegment::General when specific segment selected,
    // and source_type filters strictly
    transport.add_point(make_stored_point(
        &emb,
        ("doc_gen", 1, "doc_gen:v1:0"),
        SopSegment::General,
        true,
        &["user_kantor", "admin_sop"],
        "ORA-01017 catatan general untuk portal",
    ));
    let ret = HybridRetriever::new(
        SopMemoryConfig::default(),
        transport.clone(),
        emb.clone(),
        Arc::new(NoopReranker),
    )
    .expect("ret");

    let mut strict_seg = SearchRequest::new("ORA-01017", "user_kantor");
    strict_seg.segment = Some(SopSegment::Ebis);
    strict_seg.include_general = false;
    let seg_res = ret.search(strict_seg).await.expect("seg strict");
    assert!(seg_res.hits.iter().all(|h| h.segment == SopSegment::Ebis));

    let mut dp_only = SearchRequest::new("ORA-01017", "user_kantor");
    dp_only.source_type = Some(SourceType::DomainPack);
    let dp_res = ret.search(dp_only).await.expect("domain_pack filter");
    assert_eq!(dp_res.status, MatchStatus::NoSopMatch);

    // find_similar_active_documents validation, edge guards & secret scrubbing
    assert_eq!(
        ret.find_similar_active_documents(" admin_sop ", "ORA-01017", None, 5)
            .await
            .expect_err("untrimmed role")
            .code,
        SopMemoryErrorCode::InvalidRoleAcl
    );
    assert_eq!(
        ret.find_similar_active_documents("user_kantor", "ORA-01017", None, 5)
            .await
            .expect_err("non-admin")
            .code,
        SopMemoryErrorCode::Unauthorized
    );
    assert_eq!(
        ret.find_similar_active_documents("admin_sop", "   ", None, 5)
            .await
            .expect_err("empty title")
            .code,
        SopMemoryErrorCode::EmptyQuery
    );
    assert!(ret
        .find_similar_active_documents("admin_sop", "ORA-01017", None, 0)
        .await
        .expect("limit 0")
        .is_empty());

    let prev_q = emb.queries_seen.lock().expect("lock").len();
    let _ = ret
        .find_similar_active_documents(
            "admin_sop",
            "SOP ORA-01017 password=HiddenSecret88",
            None,
            5,
        )
        .await
        .expect("scrubbed title ok");
    let seen = emb.queries_seen.lock().expect("lock");
    assert!(seen[prev_q..].iter().all(|q| !q.contains("HiddenSecret88")));
}

struct ControlledConstEmbedder {
    vec: Vec<f32>,
}

#[async_trait::async_trait]
impl DenseEmbedder for ControlledConstEmbedder {
    fn dimension(&self) -> usize {
        self.vec.len()
    }
    fn max_length(&self) -> usize {
        1024
    }
    async fn embed(&self, texts: &[String]) -> Result<Vec<Vec<f32>>, SopMemoryError> {
        Ok(vec![self.vec.clone(); texts.len()])
    }
}

async fn assert_bm25_fallback(query: &str, doc: &str, expected: MatchStatus) {
    // Only the BM25 leg returns a point. Keep its cosine strictly between each
    // source's lexical floor and dense threshold, and leave strict_tokens empty.
    let cfg = SopMemoryConfig::default();
    let emb = Arc::new(ControlledConstEmbedder {
        vec: vec![1.0, 0.0],
    });
    for (source, floor, dense) in [
        (
            SourceType::Sop,
            cfg.min_lexical_floor_cosine,
            cfg.min_dense_cosine,
        ),
        (
            SourceType::DomainPack,
            cfg.min_domain_pack_lexical_floor_cosine,
            cfg.min_domain_pack_dense_cosine,
        ),
    ] {
        let mut hit = controlled_point(
            "doc",
            1,
            "c0",
            cfg.min_bm25_solo_score,
            (floor + dense) / 2.0,
        );
        hit.payload.source_type = source;
        hit.payload.lexical_text = doc.to_owned();
        hit.payload.content = doc.to_owned();
        let retriever = HybridRetriever::new(
            cfg.clone(),
            Arc::new(ControlledBm25Transport { hits: vec![hit] }),
            emb.clone(),
            Arc::new(NoopReranker),
        )
        .expect("BM25 fallback retriever");
        let result = retriever
            .search(SearchRequest::new(query, "user_kantor"))
            .await
            .expect("BM25 fallback search");
        assert_eq!(result.status, expected, "{source:?}: {query:?} vs {doc:?}");
        assert_eq!(result.hits.is_empty(), expected == MatchStatus::NoSopMatch);
    }
}

#[tokio::test]
async fn f6_bm25_quantity_conflict_rejects_mismatched_number_or_unit_across_3_of_4_overlap() {
    for (query, doc) in [
        (
            "timeout 30 menit retry 3 kali",
            "timeout 99 menit retry 3 kali",
        ),
        (
            "prosedur restart timeout 30 menit",
            "prosedur restart timeout 45 detik",
        ),
        ("timeout koneksi 30 menit", "timeout koneksi 99 menit"),
        ("timeout 30 menit", "timeout 45 detik"),
        ("timeout 30 menit", "timeout 30 detik"),
        ("ukuran 30 mb", "ukuran 30 gb"),
        ("suhu -5 derajat", "suhu +5 derajat"),
        ("timeout - 5 detik", "timeout 5 detik"),
        ("timeout = − 5 detik", "timeout = + 5 detik"),
        ("timeout: ﹣5 detik", "timeout: 5 detik"),
        ("timeout －5 detik", "timeout 5 detik"),
        ("restart v2 -5 detik", "restart v2 +5 detik"),
        ("timeout = − 1.5 detik", "timeout = 1,50 detik"),
        ("timeout .5 detik", "timeout 5 detik"),
        (
            "timeout 5.000000000000000001s",
            "timeout 5.000000000000000002s",
        ),
        ("timeout 30m", "timeout 99m"),
        ("retry 3x", "retry 5x"),
        ("prosedur retry 3x", "prosedur retry 5x"),
        ("beban maksimum 95%", "beban maksimum 99%"),
        ("timeout 1,50 menit", "timeout 1.51 menit"),
        // A08: the multiset of values is identical, but both bindings are wrong.
        (
            "timeout 30 menit jeda 5 menit",
            "timeout 5 menit jeda 30 menit",
        ),
        (
            "timeout 5 menit jeda 30 menit",
            "timeout 30 menit jeda 5 menit",
        ),
        ("timeout 30m; jeda 5m", "jeda 1800s; timeout 300s"),
        // In reverse, both requested timeouts must be satisfied.
        ("timeout 30 menit; timeout 5 menit", "timeout 30 menit"),
        ("timeout 5 menit; timeout 30 menit", "timeout 30 menit"),
        ("30 menit prosedur restart", "prosedur restart 45 detik"),
        ("prosedur restart timeout 30m", "prosedur restart jeda 99m"),
        // Quantity overlap alone is never context, even for one compact term.
        ("30 menit", "30m"),
        ("30m", "30 menit"),
        ("30 menit", "30 menit"),
        ("30 menit", "30 kali"),
        ("timeout 30 menit", "timeout 30 kali"),
        ("timeout 30 menit", "jeda 30 menit"),
        ("jeda 30 menit", "timeout 30 menit"),
        // One document word must not satisfy both timeout and its synonym.
        ("batas waktu timeout 30m reset koneksi", "timeout 30m"),
        ("30 menit 3 kali", "30m 3x"),
        (
            "timeout 30m reset koneksi gateway server",
            "timeout 30 menit",
        ),
        // Canonical credit must never override H9.
        ("restart v2 timeout 30m", "restart v1 timeout 30 menit"),
        (
            "restart versi 2 timeout 30m",
            "restart version 3 timeout 30m",
        ),
        ("error ORA-01017 timeout 30m", "error ORA-01018 timeout 30m"),
    ] {
        assert_bm25_fallback(query, doc, MatchStatus::NoSopMatch).await;
    }
    for (left, right) in [
        ("timeout koneksi 30 menit", "timeout koneksi 99-menit"),
        ("timeout koneksi 30 menit", "timeout koneksi 99 menitnya"),
        ("timeout koneksi 30 menit", "timeout koneksi 99 menits"),
        ("timeout koneksi 30 detik", "timeout koneksi 99 DETIKNYA."),
        ("jumlah retry 3 kali", "jumlah retry 4 kalinya"),
        ("ukuran file 30 mb", "ukuran file 99 mbs"),
        ("timeout 30 menit", "timeout 1.900 detik"),
        ("timeout koneksi 30 menit", "timeout koneksi 1,900 detik"),
        ("timeout 30 menit", "waktu 30 menit"),
        ("timeout 30 menit", "batas 30 menit"),
        // Different labels allow literal overlap only, even with shared context.
        ("atur timeout 30 menit", "atur jeda 1800s"),
        ("timeout 30 menit", "batas waktu 1800s"),
    ] {
        assert_bm25_fallback(left, right, MatchStatus::NoSopMatch).await;
        assert_bm25_fallback(right, left, MatchStatus::NoSopMatch).await;
    }
}

#[tokio::test]
async fn f6_bm25_quantity_accepts_exact_and_synonym_unit_matches_without_regressing_non_numeric_queries(
) {
    for (left, right) in [
        ("timeout 30 menit", "timeout 30m"),
        ("timeout 30 menit", "timeout 30 mnt"),
        ("timeout 30 menit", "timeout 1.800 detik"),
        ("timeout 30 menit", "timeout 1,800 detik"),
        ("timeout 3.000 detik", "timeout 50 menit"),
        ("timeout 1.800 detik", "timeout 1800ms"),
        ("timeout 1,50 menit", "timeout 1.5 menit"),
        ("timeout 30 menit", "timeout 30-MENITNYA!"),
        ("timeout 10 detik", "timeout 10s"),
        ("retry 3 kali", "retry 3x"),
        ("timeout 60 detik", "timeout 1 menit"),
        ("timeout 30 menit", "timeout 1800 detik"),
        ("timeout 1 jam", "timeout 60 minutes"),
        ("timeout 1 day", "timeout 24hr"),
        ("timeout 1,50 min", "timeout 1.5 menit"),
        ("timeout 500ms", "timeout 0,5 detik"),
        ("timeout = - ,5 detik", "timeout -500ms"),
        ("timeout 5 s", "timeout 5s"),
        ("timeout 0.00025 sec", "timeout 0,25ms"),
        ("timeout: − 0.50 detik", "timeout = -500 milidetik"),
        ("timeout + 1.500 seconds", "timeout 1500 milliseconds"),
        ("timeout 10detik", "timeout 10 sec"),
        ("beban 95%", "beban 95 persen"),
        ("beban 5%", "beban 5 pct"),
        ("kapasitas 100MB", "kapasitas 100 mb"),
        ("ukuran 50 bytes", "ukuran 50b"),
        ("ukuran 1 byte", "ukuran 1 b"),
        ("retry 3 times", "retry 3x"),
        (
            "timeout 30 menit jeda 5 menit",
            "jeda 5 menit timeout 30 menit",
        ),
        ("timeout 30 menit jeda 5 menit", "jeda 300s; timeout 1800s"),
    ] {
        assert_bm25_fallback(left, right, MatchStatus::Matched).await;
        assert_bm25_fallback(right, left, MatchStatus::Matched).await;
    }
    for (query, doc) in [
        // A matching timeout takes precedence over another mention, in either order.
        ("timeout 30 menit", "timeout 30 menit; timeout 5 menit"),
        ("timeout 30 menit", "timeout 5 menit; timeout 30 menit"),
        // A08: equal numbers in unrelated dimensions neither conflict nor
        // earn canonical credit. The shared prose can still meet the ratio.
        (
            "timeout 30 menit prosedur restart",
            "prosedur restart timeout 30 menit retry 30 kali",
        ),
        (
            "prosedur restart 30 menit",
            "prosedur restart retry 30 kali",
        ),
        (
            "prosedur restart 30 menit",
            "prosedur restart retry 9999999999999999999999999999999999999999 kali",
        ),
        (
            "prosedur restart retry 9999999999999999999999999999999999999999 kali",
            "prosedur restart 30 menit",
        ),
        ("timeout 30m reset koneksi gateway", "timeout 30 menit"),
        ("langkah 1 restart gateway", "langkah 2 restart gateway"),
        ("step 2 restart gateway", "step 3 restart gateway"),
        (
            "prosedur restart tahap 3 hari ini",
            "prosedur restart timeout 1 hari",
        ),
        ("restart v2 timeout 30m", "restart versi 2 timeout 30 menit"),
        ("restart v1.2 hari ini", "restart v1.2 timeout 3 hari"),
        ("restart version 3 hari ini", "restart v3 timeout 5 hari"),
        ("error ORA-01017 hari ini", "error ORA 01017 timeout 3 hari"),
        (
            "error SBL-UIF-12345 hari ini",
            "error SBL-UIF-12345 timeout 3 hari",
        ),
        (
            "prosedur restart 192.0.2.1 hari ini",
            "prosedur restart 192.0.2.1 timeout 3 hari",
        ),
        ("panduan ukuran 30mb", "panduan ukuran 5 blok"),
        ("timeout 10 detik", "timeout 5-10 detik"),
        ("timeout 10 detik", "timeout 5 - 10 detik"),
        ("restart", "prosedur restart gateway"),
        ("mengaktifkan layanan", "aktivasi layanan"),
        ("restart gatway", "restart gateway"),
    ] {
        assert_bm25_fallback(query, doc, MatchStatus::Matched).await;
    }
}

#[tokio::test]
async fn f6_bm25_quantity_preserves_literal_overlap_across_label_variations() {
    for (left, right) in [
        ("timeout 30 menit", "timeout koneksi 30 menit"),
        ("retry 3 kali", "retry maksimal 3 kali"),
        ("ukuran 30 mb", "ukuran file 30 mb"),
        ("timeout 30 menit", "batas waktu 30 menit"),
        (
            "timeout 30 menit",
            "restart gateway. batas waktu tunggu 30 menit",
        ),
        // Skip overflow during unit scaling on either side.
        (
            "prosedur restart 30 menit",
            "prosedur restart 999999999999999999999999999999999999 menit",
        ),
        ("prosedur restart 30 menit", "prosedur restart 99 menitku"),
    ] {
        assert_bm25_fallback(left, right, MatchStatus::Matched).await;
        assert_bm25_fallback(right, left, MatchStatus::Matched).await;
    }
}

#[tokio::test]
async fn isolated_bm25_floor_clause_and_deterministic_tie_breaking_work() {
    // Query vector [1.0, 0.0]: cosine = target_cosine exactly, Leg A empty, no strict_tokens.
    let emb = Arc::new(ControlledConstEmbedder {
        vec: vec![1.0, 0.0],
    });

    // 1. Positive 3rd clause: bm25 = 4.0 >= 3.0 AND dense_cosine = 0.47 (in [0.45, 0.52)) -> Matched!
    let t_pass = Arc::new(ControlledBm25Transport {
        hits: vec![controlled_point("doc_pass", 1, "c0", 4.0, 0.47)],
    });
    let r_pass = HybridRetriever::new(
        SopMemoryConfig::default(),
        t_pass,
        emb.clone(),
        Arc::new(NoopReranker),
    )
    .expect("r_pass");
    let ok = r_pass
        .search(SearchRequest::new(
            "prosedur restart komponen",
            "user_kantor",
        ))
        .await
        .expect("pass search");
    assert_eq!(ok.status, MatchStatus::Matched);
    assert_eq!(ok.hits[0].doc_id, "doc_pass");

    // 2. Negative 3rd clause: bm25 = 4.0 >= 3.0 BUT dense_cosine = 0.42 < 0.45 -> NoSopMatch!
    let t_fail = Arc::new(ControlledBm25Transport {
        hits: vec![controlled_point("doc_low_cos", 1, "c0", 4.0, 0.42)],
    });
    let r_fail = HybridRetriever::new(
        SopMemoryConfig::default(),
        t_fail,
        emb.clone(),
        Arc::new(NoopReranker),
    )
    .expect("r_fail");
    let blocked = r_fail
        .search(SearchRequest::new(
            "prosedur restart komponen",
            "user_kantor",
        ))
        .await
        .expect("blocked search");
    assert_eq!(blocked.status, MatchStatus::NoSopMatch);
    assert!(blocked.hits.is_empty());

    // 3. Deterministic tie-breaking with shared chunk_id="c0" and equal rerank score:
    //    must sort strictly by doc_version DESC, doc_id ASC, chunk_id ASC regardless of HashMap order
    let t_ties = Arc::new(ControlledBm25Transport {
        hits: vec![
            controlled_point("doc_b", 1, "c0", 4.0, 0.80),
            controlled_point("doc_a", 1, "c0", 4.0, 0.80),
            controlled_point("doc_b", 2, "c0", 4.0, 0.80),
        ],
    });
    let mut cfg_tie = SopMemoryConfig {
        min_rerank_score: Some(0.0),
        ..SopMemoryConfig::default()
    };
    cfg_tie.rerank_candidates = 10;
    let r_tie = HybridRetriever::new(
        cfg_tie,
        t_ties,
        emb,
        Arc::new(MockReranker {
            enabled: true,
            return_nan: false,
            fixed_scores: Some(vec![1.0, 1.0, 1.0]),
        }),
    )
    .expect("r_tie");
    let mut req_tie = SearchRequest::new("prosedur restart komponen", "admin_sop");
    req_tie.include_inactive = true;
    req_tie.top_k = 10;
    let tie_res = r_tie.search(req_tie).await.expect("tie search");
    let ordered: Vec<(String, u32, String)> = tie_res
        .hits
        .into_iter()
        .map(|h| (h.doc_id, h.doc_version.get(), h.chunk_id))
        .collect();
    assert_eq!(
        ordered,
        vec![
            ("doc_b".to_string(), 2, "c0".to_string()),
            ("doc_a".to_string(), 1, "c0".to_string()),
            ("doc_b".to_string(), 1, "c0".to_string()),
        ]
    );
}

#[tokio::test]
async fn domain_pack_oos_admission_guard_blocks_weak_glossary_hits_without_hurting_sop_or_strict_ids(
) {
    let emb = Arc::new(ControlledConstEmbedder {
        vec: vec![1.0, 0.0],
    });

    let make_hit = |doc_id: &str,
                    source_type: SourceType,
                    bm25: f32,
                    cos: f32,
                    strict_tokens: Vec<&str>|
     -> ScoredChunkHit {
        let mut hit = controlled_point(doc_id, 1, "c0", bm25, cos);
        hit.payload.source_type = source_type;
        hit.payload.segment = match source_type {
            SourceType::DomainPack => SopSegment::General,
            SourceType::Sop => SopSegment::Ebis,
        };
        hit.payload.strict_tokens = strict_tokens.into_iter().map(String::from).collect();
        hit
    };

    // 1. OOS query against DomainPack: cosine 0.58 (< 0.68) & BM25 3.5 with cosine 0.58 (< 0.60) -> NoSopMatch!
    let dp_oos = HybridRetriever::new(
        SopMemoryConfig::default(),
        Arc::new(ControlledBm25Transport {
            hits: vec![make_hit(
                "dp_glossary",
                SourceType::DomainPack,
                3.5,
                0.58,
                vec![],
            )],
        }),
        emb.clone(),
        Arc::new(NoopReranker),
    )
    .expect("dp_oos");
    let oos_res = dp_oos
        .search(SearchRequest::new(
            "EBIS di sit permintaan prosedur migrasi lisensi pihak ketiga",
            "user_kantor",
        ))
        .await
        .expect("oos search");
    assert_eq!(oos_res.status, MatchStatus::NoSopMatch);
    assert!(oos_res.hits.is_empty());

    // 2. Identical score (0.55) on a real SourceType::Sop chunk stays admitted (Recall@5 preserved!).
    let sop_ok = HybridRetriever::new(
        SopMemoryConfig::default(),
        Arc::new(ControlledBm25Transport {
            hits: vec![make_hit(
                "ebis_sop_real",
                SourceType::Sop,
                0.0,
                0.55,
                vec![],
            )],
        }),
        emb.clone(),
        Arc::new(NoopReranker),
    )
    .expect("sop_ok");
    let sop_res = sop_ok
        .search(SearchRequest::new(
            "prosedur restart komponen",
            "user_kantor",
        ))
        .await
        .expect("sop search");
    assert_eq!(sop_res.status, MatchStatus::Matched);
    assert_eq!(sop_res.hits[0].doc_id, "ebis_sop_real");

    // 3. High-confidence DomainPack hit (cosine 0.72 >= 0.68) IS admitted.
    let dp_strong = HybridRetriever::new(
        SopMemoryConfig::default(),
        Arc::new(ControlledBm25Transport {
            hits: vec![make_hit(
                "dp_glossary",
                SourceType::DomainPack,
                0.0,
                0.72,
                vec![],
            )],
        }),
        emb.clone(),
        Arc::new(NoopReranker),
    )
    .expect("dp_strong");
    let strong_res = dp_strong
        .search(SearchRequest::new(
            "apa definisi segmen EBIS dan WIBS",
            "user_kantor",
        ))
        .await
        .expect("dp strong search");
    assert_eq!(strong_res.status, MatchStatus::Matched);
    assert_eq!(strong_res.hits[0].doc_id, "dp_glossary");

    // 4. DomainPack hit with strict domain ID match (S_ORDER) IS admitted even below 0.68.
    let dp_strict = HybridRetriever::new(
        SopMemoryConfig::default(),
        Arc::new(ControlledBm25Transport {
            hits: vec![make_hit(
                "dp_schema",
                SourceType::DomainPack,
                0.0,
                0.40,
                vec!["s_order"],
            )],
        }),
        emb,
        Arc::new(NoopReranker),
    )
    .expect("dp_strict");
    let strict_res = dp_strict
        .search(SearchRequest::new(
            "jelaskan relasi tabel S_ORDER",
            "user_kantor",
        ))
        .await
        .expect("dp strict search");
    assert_eq!(strict_res.status, MatchStatus::Matched);
    assert_eq!(strict_res.hits[0].doc_id, "dp_schema");

    // 5. DomainPack positive BM25-floor boundary (bm25 = 3.5 >= 3.0 AND cos = 0.62 >= 0.60) IS admitted.
    let dp_bm25_ok = HybridRetriever::new(
        SopMemoryConfig::default(),
        Arc::new(ControlledBm25Transport {
            hits: vec![make_hit(
                "dp_glossary_bm25",
                SourceType::DomainPack,
                3.5,
                0.62,
                vec![],
            )],
        }),
        Arc::new(ControlledConstEmbedder {
            vec: vec![1.0, 0.0],
        }),
        Arc::new(NoopReranker),
    )
    .expect("dp_bm25_ok");
    let bm25_res = dp_bm25_ok
        .search(SearchRequest::new(
            "prosedur restart komponen",
            "user_kantor",
        ))
        .await
        .expect("dp bm25 search");
    assert_eq!(bm25_res.status, MatchStatus::Matched);
    assert_eq!(bm25_res.hits[0].doc_id, "dp_glossary_bm25");
}

/// Regression (P1 #2 / T8b): out-of-scope HR/cuti & reimbursement queries must abstain
/// (`NoSopMatch`) even when a single high-IDF word like `"karyawan"` hits BM25 >= 10.0 on a
/// `GENERAL` CRM role-glossary slide with moderate cosine (~0.48-0.53), while genuine
/// in-domain NCX SOP chunks at cosine >= 0.55 or multi-term lexical overlap remain admitted.
#[tokio::test]
async fn hr_cuti_oos_query_abstains_while_in_domain_ncx_sop_matches() {
    let emb = Arc::new(ControlledConstEmbedder {
        vec: vec![1.0, 0.0],
    });

    // Simulate live T8b failure mode: Slide 3 of SOP USER (3) contains "Karyawan Telkom..."
    // -> high BM25 (10.09) from single word "karyawan" + cosine 0.50 (< 0.55).
    let mut crm_role_slide = controlled_point("sop_new_crm_general", 1, "c0", 10.09, 0.50);
    crm_role_slide.payload.source_type = SourceType::Sop;
    crm_role_slide.payload.segment = SopSegment::General;
    crm_role_slide.payload.lexical_text =
        "Sales Engineer Karyawan Telkom bertanggung jawab membuat kutipan di CRM".to_string();

    let oos_retriever = HybridRetriever::new(
        SopMemoryConfig::default(),
        Arc::new(ControlledBm25Transport {
            hits: vec![crm_role_slide],
        }),
        emb.clone(),
        Arc::new(NoopReranker),
    )
    .expect("oos_retriever");

    for oos_query in [
        "Bagaimana cara mengajukan cuti tahunan karyawan di HR?",
        "jadwal cuti tahunan karyawan dan approval HR",
        "Cara klaim reimburse kesehatan karyawan",
    ] {
        let mut oos_req = SearchRequest::new(oos_query, "user_kantor");
        oos_req.segment = Some(SopSegment::General);
        let oos_res = oos_retriever.search(oos_req).await.expect("oos search");
        assert_eq!(
            oos_res.status,
            MatchStatus::NoSopMatch,
            "single-term incidental BM25 overlap must abstain for OOS query: {oos_query}"
        );
        assert!(oos_res.hits.is_empty());
    }

    // In-domain NCX SOP chunk at cosine 0.55 still matches.
    let mut in_domain_sop = controlled_point("ebis_order_ao", 1, "c0", 0.0, 0.55);
    in_domain_sop.payload.source_type = SourceType::Sop;
    in_domain_sop.payload.segment = SopSegment::Ebis;

    let ncx_retriever = HybridRetriever::new(
        SopMemoryConfig::default(),
        Arc::new(ControlledBm25Transport {
            hits: vec![in_domain_sop],
        }),
        emb,
        Arc::new(NoopReranker),
    )
    .expect("ncx_retriever");
    let mut ncx_req = SearchRequest::new("prosedur Order AO di Siebel EBIS", "user_kantor");
    ncx_req.segment = Some(SopSegment::Ebis);
    let ncx_res = ncx_retriever.search(ncx_req).await.expect("ncx search");
    assert_eq!(ncx_res.status, MatchStatus::Matched);
    assert_eq!(ncx_res.hits[0].doc_id, "ebis_order_ao");
}

/// Regression (Priority #1 RAG ranking): when querying how to create an Order AO in EBIS,
/// SOPs titled with Order Management (AO), Activation Agreement, and Account & QAO must
/// outrank `02 Modify Agreement.pdf` even when Modify Agreement has slightly higher raw BM25,
/// while Modify queries still rank Modify Agreement #1 and OOS queries still abstain.
#[tokio::test]
async fn order_ao_query_ranks_ao_activation_qao_ahead_of_modify_agreement_without_oos_regression() {
    let emb = Arc::new(ControlledConstEmbedder {
        vec: vec![1.0, 0.0],
    });

    let make_ebis_hit = |doc_id: &str,
                         filename: &str,
                         heading: &str,
                         bm25: f32,
                         cos: f32,
                         text: &str|
     -> ScoredChunkHit {
        let mut hit = controlled_point(doc_id, 1, "c0", bm25, cos);
        hit.payload.segment = SopSegment::Ebis;
        hit.payload.source_filename = filename.to_string();
        hit.payload.section_heading = heading.to_string();
        hit.payload.section_path = vec![heading.to_string()];
        hit.payload.content = text.to_string();
        hit.payload.lexical_text = text.to_string();
        hit
    };

    // Modify Agreement is placed first in raw BM25 hits (rank 1) ahead of AO/Activation/QAO.
    let hits = vec![
        make_ebis_hit(
            "doc_modify_agreement",
            "02 Modify Agreement.pdf",
            "Modify Agreement Procedure",
            9.2,
            0.72,
            "Setelah Order AO selesai, proses modify agreement dilakukan pada menu Agreement.",
        ),
        make_ebis_hit(
            "doc_order_ao",
            "SOP USER (4) - Order Management (AO).pptx",
            "Langkah Membuat Order AO",
            8.1,
            0.71,
            "Langkah membuat Order AO pada NCX EBIS dimulai dari pembuatan Quote lalu Submit Order.",
        ),
        make_ebis_hit(
            "doc_activation_agreement",
            "01 Activation Agreement.pdf",
            "Activation Agreement",
            7.6,
            0.70,
            "Prosedur Activation Agreement untuk order layanan baru pelanggan EBIS.",
        ),
        make_ebis_hit(
            "doc_account_qao",
            "SOP Account & QAO.pdf",
            "Pembuatan Account dan QAO",
            7.1,
            0.69,
            "Pembuatan Account dan Quote AO (QAO) sebelum aktivasi layanan EBIS.",
        ),
    ];

    let retriever = HybridRetriever::new(
        SopMemoryConfig::default(),
        Arc::new(ControlledBm25Transport { hits }),
        emb,
        Arc::new(NoopReranker),
    )
    .expect("retriever");

    // 1. Order AO creation query -> AO / Activation / QAO all outrank Modify Agreement.
    let mut ao_req = SearchRequest::new(
        "bagaimana cara membuat order ao pada production ebis?",
        "user_kantor",
    );
    ao_req.segment = Some(SopSegment::Ebis);
    ao_req.top_k = 5;
    let ao_res = retriever.search(ao_req).await.expect("ao search");
    assert_eq!(ao_res.status, MatchStatus::Matched);
    assert_eq!(ao_res.hits.len(), 4);
    assert_eq!(
        ao_res.hits[0].doc_id, "doc_order_ao",
        "SOP USER (4) - Order Management (AO) must rank #1 for Order AO query"
    );
    assert_eq!(
        ao_res.hits[3].doc_id, "doc_modify_agreement",
        "02 Modify Agreement must rank below AO, Activation Agreement, and Account & QAO"
    );

    // 2. Modify Agreement query -> Modify Agreement ranks #1.
    let mut mod_req = SearchRequest::new(
        "bagaimana cara modify agreement pada production ebis?",
        "user_kantor",
    );
    mod_req.segment = Some(SopSegment::Ebis);
    mod_req.top_k = 5;
    let mod_res = retriever.search(mod_req).await.expect("modify search");
    assert_eq!(mod_res.status, MatchStatus::Matched);
    assert_eq!(mod_res.hits[0].doc_id, "doc_modify_agreement");
}

struct FailingScrollTransport {
    inner: Arc<QueryFakeTransport>,
}

#[async_trait::async_trait]
impl QdrantTransport for FailingScrollTransport {
    async fn health_check(&self, c: &str) -> Result<(), SopMemoryError> {
        self.inner.health_check(c).await
    }
    async fn collection_schema(
        &self,
        c: &str,
    ) -> Result<Option<CollectionSchemaInfo>, SopMemoryError> {
        self.inner.collection_schema(c).await
    }
    async fn create_collection(&self, c: &str, d: u64) -> Result<(), SopMemoryError> {
        self.inner.create_collection(c, d).await
    }
    async fn create_payload_index(
        &self,
        c: &str,
        s: PayloadIndexSpec,
    ) -> Result<(), SopMemoryError> {
        self.inner.create_payload_index(c, s).await
    }
    async fn max_doc_version(
        &self,
        c: &str,
        d: &str,
        a: bool,
    ) -> Result<Option<NonZeroU32>, SopMemoryError> {
        self.inner.max_doc_version(c, d, a).await
    }
    async fn upsert_points(&self, c: &str, pts: Vec<StoredPoint>) -> Result<(), SopMemoryError> {
        self.inner.upsert_points(c, pts).await
    }
    async fn count_points(&self, c: &str, f: &PointFilter) -> Result<u64, SopMemoryError> {
        self.inner.count_points(c, f).await
    }
    async fn set_payload(
        &self,
        c: &str,
        f: &PointFilter,
        u: &PayloadUpdate,
    ) -> Result<(), SopMemoryError> {
        self.inner.set_payload(c, f, u).await
    }
    async fn delete_points(&self, c: &str, f: &PointFilter) -> Result<(), SopMemoryError> {
        self.inner.delete_points(c, f).await
    }
    async fn query_batch(
        &self,
        c: &str,
        legs: Vec<QueryLeg>,
    ) -> Result<Vec<Vec<ScoredChunkHit>>, SopMemoryError> {
        self.inner.query_batch(c, legs).await
    }
    async fn scroll_chunks(
        &self,
        _collection: &str,
        _filter: &PointFilter,
        _limit: u32,
    ) -> Result<Vec<ChunkPayload>, SopMemoryError> {
        Err(SopMemoryError::new(
            SopMemoryErrorCode::QdrantUnavailable,
            "simulated scroll outage",
        ))
    }
}

/// Wave 4 Deliverable 3: Bounded optional `expand_adjacent_chunks` fills procedural gaps
/// (`chunk_index ± 1`, max 2 chunks) for the top `SourceType::Sop` doc without breaking ACL,
/// active-version isolation, `NoSopMatch` gates, or degrading on scroll failure.
#[tokio::test]
async fn adjacent_chunk_expansion_fills_procedural_gap_within_bounds_and_preserves_acl_and_no_sop_match(
) {
    let transport = Arc::new(QueryFakeTransport::default());
    let emb = Arc::new(HashEmbedder::new(64));

    let add_chunk = |doc_id: &str,
                     ver: u32,
                     chunk_index: usize,
                     is_active: bool,
                     roles: &[&str],
                     text: &str| {
        let mut pt = make_stored_point(
            &emb,
            (doc_id, ver, &format!("{doc_id}:v{ver}:{chunk_index}")),
            SopSegment::Ebis,
            is_active,
            roles,
            text,
        );
        pt.payload.chunk_index = chunk_index;
        transport.add_point(pt);
    };

    // Procedural SOP v2 with 5 chunks (0..=4):
    // - chunk 1 & chunk 3 directly match the query ("SBL-EAI-04117 gateway restart")
    // - chunk 2 is the missing middle step (no strict token, low cosine on its own)
    // - chunk 0 is prerequisite step, chunk 4 is admin-only
    add_chunk(
        "sop_proc",
        2,
        0,
        true,
        &["user_kantor", "admin_sop"],
        "Prasyarat persiapan sebelum eksekusi manual.",
    );
    add_chunk(
        "sop_proc",
        2,
        1,
        true,
        &["user_kantor", "admin_sop"],
        "Langkah 1: cek error SBL-EAI-04117 pada gateway restart EBIS.",
    );
    add_chunk(
        "sop_proc",
        2,
        2,
        true,
        &["user_kantor", "admin_sop"],
        "Langkah 2: jalankan validasi manual alias service sebelum lanjut.",
    );
    add_chunk(
        "sop_proc",
        2,
        3,
        true,
        &["user_kantor", "admin_sop"],
        "Langkah 3: konfirmasi SBL-EAI-04117 hilang setelah gateway restart.",
    );
    add_chunk(
        "sop_proc",
        2,
        4,
        true,
        &["admin_sop"],
        "Langkah 4 rahasia khusus admin_sop saja.",
    );
    // Archived v1 chunk 2 must NEVER be fetched during v2 expansion.
    add_chunk(
        "sop_proc",
        1,
        2,
        false,
        &["user_kantor", "admin_sop"],
        "Langkah usang versi 1 yang sudah diarsipkan.",
    );

    let default_retriever = HybridRetriever::new(
        SopMemoryConfig::default(),
        transport.clone(),
        emb.clone(),
        Arc::new(NoopReranker),
    )
    .expect("default retriever");
    assert!(!default_retriever.expand_adjacent_chunks_enabled());

    let mut req = SearchRequest::new("SBL-EAI-04117 gateway restart", "user_kantor");
    req.segment = Some(SopSegment::Ebis);
    req.top_k = 5;

    // 1. Default search leaves behavior unchanged (only directly matched chunks 1 & 3).
    let base_res = default_retriever.search(req.clone()).await.expect("base");
    assert_eq!(base_res.status, MatchStatus::Matched);
    let base_indices: Vec<usize> = base_res.hits.iter().map(|h| h.chunk_index).collect();
    assert!(base_indices.contains(&1) && base_indices.contains(&3));
    assert!(!base_indices.contains(&2), "{base_indices:?}");

    // 2. Opt-in `with_expand_adjacent_chunks(true)` bridges the gap (chunk 2) within max 2 extra,
    //    preserves rank #1, never pulls v1 archived chunk, and never leaks admin-only chunk 4.
    let expanded_retriever = HybridRetriever::new(
        SopMemoryConfig::default(),
        transport.clone(),
        emb.clone(),
        Arc::new(NoopReranker),
    )
    .expect("expanded retriever")
    .with_expand_adjacent_chunks(true);
    assert!(expanded_retriever.expand_adjacent_chunks_enabled());

    let exp_res = expanded_retriever
        .search(req.clone())
        .await
        .expect("expanded");
    assert_eq!(exp_res.status, MatchStatus::Matched);
    assert_eq!(
        exp_res.hits[0].chunk_id, base_res.hits[0].chunk_id,
        "top-ranked hit must remain rank #1"
    );
    assert!(
        exp_res.hits.len() <= base_res.hits.len() + sop_memory_rag::MAX_ADJACENT_EXPANSION_CHUNKS
    );
    assert!(
        exp_res
            .hits
            .iter()
            .any(|h| h.chunk_index == 2 && h.doc_version.get() == 2 && h.is_active),
        "missing middle step chunk_index=2 (v2) must be bridged: {:?}",
        exp_res.hits
    );
    assert!(
        !exp_res.hits.iter().any(|h| h.chunk_index == 4),
        "admin_sop-only chunk 4 must never leak to user_kantor"
    );
    assert!(
        exp_res
            .hits
            .iter()
            .all(|h| h.doc_version.get() == 2 && h.is_active),
        "archived v1 chunk must never be mixed into v2 expansion"
    );

    // 3. `SopRetriever::search_expanded` produces identical expansion on default retriever.
    let trait_res = default_retriever
        .search_expanded(req.clone())
        .await
        .expect("search_expanded");
    assert!(trait_res.hits.iter().any(|h| h.chunk_index == 2));

    // 4. NoSopMatch gate is NEVER weakened by `expand_adjacent_chunks = true`.
    let mut oos_req = SearchRequest::new("jadwal cuti tahunan karyawan dan parkir", "user_kantor");
    oos_req.segment = Some(SopSegment::Ebis);
    let oos_res = expanded_retriever.search(oos_req).await.expect("oos");
    assert_eq!(oos_res.status, MatchStatus::NoSopMatch);
    assert!(oos_res.hits.is_empty());

    // 5. Scroll outage degrades gracefully to primary hits rather than failing search.
    let resilient = HybridRetriever::new(
        SopMemoryConfig::default(),
        Arc::new(FailingScrollTransport {
            inner: transport.clone(),
        }),
        emb,
        Arc::new(NoopReranker),
    )
    .expect("resilient")
    .with_expand_adjacent_chunks(true);
    let fallback_res = resilient.search(req).await.expect("graceful fallback");
    assert_eq!(fallback_res.status, MatchStatus::Matched);
    assert_eq!(fallback_res.hits.len(), base_res.hits.len());
}

/// Regression (Wave 4 wide-gap review): when a long SOP has hits separated by a wide gap
/// (e.g. chunk_index 2 and 30, span 27 > 16), exact `chunk_indices_in` filtering fetches
/// both target neighbors (`3` and `29`) with `limit == wanted.len()` without losing them to
/// arbitrary point-ID ordering inside a broad range scroll.
#[tokio::test]
async fn adjacent_chunk_expansion_handles_wide_gap_with_exact_chunk_indices_filter() {
    let transport = Arc::new(QueryFakeTransport::default());
    let emb = Arc::new(HashEmbedder::new(64));

    for idx in 0..32usize {
        let text = match idx {
            2 => "Langkah awal error SBL-EAI-09876 widegap prosedur EBIS.".to_string(),
            3 => "Langkah lanjutan tepat setelah chunk 2 wide-gap neighbor.".to_string(),
            29 => "Langkah persiapan tepat sebelum chunk 30 wide-gap neighbor.".to_string(),
            30 => "Langkah penutup error SBL-EAI-09876 widegap prosedur EBIS.".to_string(),
            _ => format!("Bagian isi dokumen panjang urutan ke-{idx} tanpa kode khusus."),
        };
        let mut pt = make_stored_point(
            &emb,
            ("sop_long", 1, &format!("sop_long:v1:{idx}")),
            SopSegment::Ebis,
            true,
            &["user_kantor", "admin_sop"],
            &text,
        );
        pt.payload.chunk_index = idx;
        transport.add_point(pt);
    }

    let retriever = HybridRetriever::new(
        SopMemoryConfig::default(),
        transport,
        emb,
        Arc::new(NoopReranker),
    )
    .expect("retriever")
    .with_expand_adjacent_chunks(true);

    let mut req = SearchRequest::new("SBL-EAI-09876 widegap", "user_kantor");
    req.segment = Some(SopSegment::Ebis);
    req.top_k = 5;

    let res = retriever.search(req).await.expect("wide-gap search");
    assert_eq!(res.status, MatchStatus::Matched);
    let indices: Vec<usize> = res.hits.iter().map(|h| h.chunk_index).collect();
    assert!(indices.contains(&2) && indices.contains(&30), "{indices:?}");
    assert!(
        indices.contains(&3) && indices.contains(&29),
        "exact chunk_indices_in must fetch both 3 and 29 across a 28-chunk gap: {indices:?}"
    );
}

#[tokio::test]
async fn h9_lexical_gate_rejects_near_miss_codes_and_versions_and_normalizes_ora_tns_osb() {
    use sop_memory_rag::tokens::{extract_strict_tokens, normalize_id_stem};

    // Strict token extraction: ORA tight/space/tab, TNS, OSB; newline MUST NOT bridge ORA+digits.
    let toks =
        extract_strict_tokens("ORA01017 ORA 01018 ORA\t01019 TNS 12154 OSB 380001 ORA\n01020");
    assert!(toks.domain_ids.contains(&"ora-01017".to_string()));
    assert!(toks.domain_ids.contains(&"ora-01018".to_string()));
    assert!(toks.domain_ids.contains(&"ora-01019".to_string()));
    assert!(toks.domain_ids.contains(&"tns-12154".to_string()));
    assert!(toks.domain_ids.contains(&"osb-380001".to_string()));
    assert!(
        !toks.domain_ids.contains(&"ora-01020".to_string()),
        "newline inside ORA must not match: {:?}",
        toks.domain_ids
    );

    // Indonesian morphology: `mengaktifkan` <-> `aktivasi` share stem `aktif`.
    assert_eq!(normalize_id_stem("mengaktifkan"), "aktif");
    assert_eq!(normalize_id_stem("aktivasi"), "aktif");

    // Near-miss BM25 admission tests with low dense cosine (forcing BM25 lexical coverage leg):
    let run_bm25_leg = |query: &str, doc_text: &str| {
        let q = query.to_string();
        let d = doc_text.to_string();
        async move {
            let emb = Arc::new(ControlledConstEmbedder {
                vec: vec![1.0, 0.0],
            });
            let payload = ChunkPayload {
                revision_seq: 0,
                chunk_id: "doc:v1:0".to_string(),
                chunk_index: 0,
                doc_id: "doc".to_string(),
                source_filename: "sop.md".to_string(),
                source_file_sha256: "a".repeat(64),
                segment: SopSegment::Ebis,
                source_type: SourceType::Sop,
                doc_version: NonZeroU32::new(1).expect("nz"),
                is_active: true,
                valid_from: Utc::now(),
                valid_until: None,
                role_acl: vec!["user_kantor".to_string()],
                section_path: vec!["Prosedur".to_string()],
                section_heading: "Prosedur".to_string(),
                content: d.clone(),
                content_sha256: "b".repeat(64),
                lexical_text: d,
                strict_tokens: vec![],
                oversized_atomic_split: false,
                ingest_run_id: "ingest-run-1".to_string(),
                has_code_or_cli: false,
                asset_ids: vec![],
                asset_captions: vec![],
                source_span: None,
            };
            let transport = Arc::new(ControlledBm25Transport {
                hits: vec![ScoredChunkHit {
                    score: 15.0,
                    // Cosine with [1.0, 0.0] is 0.30: below min_dense_cosine (0.99) but >=
                    // min_lexical_floor_cosine (0.25), so lexical coverage actually runs!
                    dense_vector: Some(vec![0.30, 0.953_939_2]),
                    payload,
                }],
            });
            let cfg = SopMemoryConfig {
                min_dense_cosine: 0.99,             // force BM25-only leg
                min_domain_pack_dense_cosine: 0.99, // must be >= min_dense_cosine (validator)
                min_bm25_solo_score: 5.0,
                min_lexical_floor_cosine: 0.25,
                min_domain_pack_lexical_floor_cosine: 0.25,
                ..SopMemoryConfig::default()
            };
            let retriever =
                HybridRetriever::new(cfg, transport, emb, Arc::new(NoopReranker)).expect("ret");
            retriever
                .search(SearchRequest::new(q, "user_kantor"))
                .await
                .expect("search")
                .status
        }
    };

    // ORA-01017 vs ORA-01018 (tight, space, tab) MUST be rejected, exact match MUST pass!
    assert_eq!(
        run_bm25_leg("error ORA-01017 logon", "panduan error ORA-01018 logon").await,
        MatchStatus::NoSopMatch
    );
    assert_eq!(
        run_bm25_leg("error ORA 01017 logon", "panduan error ORA-01018 logon").await,
        MatchStatus::NoSopMatch
    );
    assert_eq!(
        run_bm25_leg("error ORA\t01017 logon", "panduan error ORA-01018 logon").await,
        MatchStatus::NoSopMatch
    );
    assert_eq!(
        run_bm25_leg("error ORA-01017 logon", "panduan error ORA-01017 logon").await,
        MatchStatus::Matched
    );
    // TNS and OSB near-miss rejection + positive controls:
    assert_eq!(
        run_bm25_leg(
            "error TNS-12541 listener",
            "panduan error TNS-12542 listener"
        )
        .await,
        MatchStatus::NoSopMatch
    );
    assert_eq!(
        run_bm25_leg(
            "error TNS-12541 listener",
            "panduan error TNS-12541 listener"
        )
        .await,
        MatchStatus::Matched
    );
    assert_eq!(
        run_bm25_leg("error OSB-380001 proxy", "panduan error OSB-380002 proxy").await,
        MatchStatus::NoSopMatch
    );
    assert_eq!(
        run_bm25_leg("error OSB-380001 proxy", "panduan error OSB-380001 proxy").await,
        MatchStatus::Matched
    );
    // restart v2 vs restart v1 MUST be rejected; v2 vs v2 MUST pass; OOD MUST be rejected!
    assert_eq!(
        run_bm25_leg("restart v2 siebel", "prosedur restart v1 siebel").await,
        MatchStatus::NoSopMatch
    );
    assert_eq!(
        run_bm25_leg("restart v2 siebel", "prosedur restart v2 siebel").await,
        MatchStatus::Matched
    );
    assert_eq!(
        run_bm25_leg("resep nasi goreng spesial", "panduan error ORA-01018 logon").await,
        MatchStatus::NoSopMatch
    );
}

#[tokio::test]
async fn m3_pure_tie_break_sigmoid_calibration_and_order_independent_embedder_cache() {
    use sop_memory_rag::embedder::{CachedDenseEmbedder, EmbeddingCacheConfig};
    use sop_memory_rag::reranker::calibrate_rerank_score;

    // 1. Sigmoid calibration maps raw logits into (0.0, 1.0) monotonically.
    let low = calibrate_rerank_score(-2.0);
    let mid = calibrate_rerank_score(0.0);
    let high = calibrate_rerank_score(2.0);
    assert!(low > 0.0 && low < 0.5, "low={low}");
    assert!((mid - 0.5).abs() < 1e-5, "mid={mid}");
    assert!(high > 0.5 && high < 1.0, "high={high}");
    assert_eq!(calibrate_rerank_score(f32::NAN), 0.0);

    // 2a. Near-tie: 0.700 with intent match MUST NOT beat neutral 0.703 (winning ID = doc_higher_neutral)!
    let emb = Arc::new(HashEmbedder::new(16));
    let transport = Arc::new(QueryFakeTransport::default());
    let mut pt_intent = make_stored_point(
        &emb,
        ("doc_lower_intent", 1, "doc_lower_intent:v1:0"),
        SopSegment::Ebis,
        true,
        &["user_kantor"],
        "prosedur suspend ORA-01017 gateway",
    );
    pt_intent.payload.source_filename = "SOP Suspend Gateway.docx".to_string();
    pt_intent.payload.section_heading = "Prosedur Suspend Gateway".to_string();
    transport.add_point(pt_intent);
    let mut pt_neutral = make_stored_point(
        &emb,
        ("doc_higher_neutral", 1, "doc_higher_neutral:v1:0"),
        SopSegment::Ebis,
        true,
        &["user_kantor"],
        "prosedur umum ORA-01017 gateway",
    );
    pt_neutral.payload.source_filename = "SOP Umum Gateway.docx".to_string();
    pt_neutral.payload.section_heading = "Prosedur Umum".to_string();
    transport.add_point(pt_neutral);
    let cfg = SopMemoryConfig {
        min_rerank_score: Some(0.5),
        ..SopMemoryConfig::default()
    };
    struct DocKeyedReranker {
        intent_score: f32,
        neutral_score: f32,
    }
    #[async_trait::async_trait]
    impl Reranker for DocKeyedReranker {
        fn is_enabled(&self) -> bool {
            true
        }
        async fn score(&self, _query: &str, docs: &[String]) -> Result<Vec<f32>, SopMemoryError> {
            Ok(docs
                .iter()
                .map(|d| {
                    if d.contains("suspend") {
                        self.intent_score
                    } else {
                        self.neutral_score
                    }
                })
                .collect())
        }
    }
    let ret = HybridRetriever::new(
        cfg.clone(),
        transport.clone(),
        emb.clone(),
        Arc::new(DocKeyedReranker {
            intent_score: 0.700,
            neutral_score: 0.703,
        }),
    )
    .expect("ret");
    let res = ret
        .search(SearchRequest::new(
            "suspend ORA-01017 gateway",
            "user_kantor",
        ))
        .await
        .expect("search");
    assert_eq!(res.status, MatchStatus::Matched);
    assert!(res.hits.len() >= 2);
    assert_eq!(
        res.hits[0].doc_id,
        "doc_higher_neutral",
        "pure tie-break must keep higher primary score first: {:?}",
        res.hits
            .iter()
            .map(|h| (&h.doc_id, h.score))
            .collect::<Vec<_>>()
    );

    // 2b. Equal primary scores: intent tie-break wins cleanly even though
    //     `"doc_higher_neutral" < "doc_lower_intent"` alphabetically!
    let ret_tie = HybridRetriever::new(
        cfg,
        transport,
        emb,
        Arc::new(DocKeyedReranker {
            intent_score: 0.700,
            neutral_score: 0.700,
        }),
    )
    .expect("ret tie");
    let res_tie = ret_tie
        .search(SearchRequest::new(
            "suspend ORA-01017 gateway",
            "user_kantor",
        ))
        .await
        .expect("search tie");
    assert_eq!(res_tie.status, MatchStatus::Matched);
    assert_eq!(
        res_tie.hits[0].doc_id, "doc_lower_intent",
        "equal primary scores should break ties in favor of intent match"
    );

    // 3. Whitespace-sensitive inner embedder behind CachedDenseEmbedder returns identical vector
    //    regardless of call order (`"a  b"` then `"a b"` vs `"a b"` then `"a  b"`).
    struct WhitespaceSensitiveEmbedder;
    #[async_trait::async_trait]
    impl DenseEmbedder for WhitespaceSensitiveEmbedder {
        fn dimension(&self) -> usize {
            2
        }
        fn max_length(&self) -> usize {
            128
        }
        async fn embed(&self, texts: &[String]) -> Result<Vec<Vec<f32>>, SopMemoryError> {
            Ok(texts.iter().map(|t| vec![t.len() as f32, 1.0]).collect())
        }
    }
    let cache_cfg = EmbeddingCacheConfig::default();
    let cache_a =
        CachedDenseEmbedder::new(WhitespaceSensitiveEmbedder, cache_cfg).expect("cache a");
    let v_a1 = cache_a.embed(&["a  b".to_string()]).await.expect("a1");
    let v_a2 = cache_a.embed(&["a b".to_string()]).await.expect("a2");
    assert_eq!(v_a1, v_a2);

    let cache_b =
        CachedDenseEmbedder::new(WhitespaceSensitiveEmbedder, cache_cfg).expect("cache b");
    let v_b1 = cache_b.embed(&["a b".to_string()]).await.expect("b1");
    let v_b2 = cache_b.embed(&["a  b".to_string()]).await.expect("b2");
    assert_eq!(v_b1, v_b2);
    assert_eq!(v_a1, v_b1, "cached vector must not depend on fill order");
}

#[tokio::test]
async fn h10_reindex_approved_asset_caption_exceeds_32_chunk_document_limit() {
    let emb = Arc::new(HashEmbedder::new(16));
    let transport = Arc::new(QueryFakeTransport::default());
    // Seed 40 chunks for one SOP document, placing the pending image asset on chunk #38 (>32).
    for idx in 0..40usize {
        let mut pt = make_stored_point(
            &emb,
            ("doc_large_h10", 1, &format!("doc_large_h10:v1:{idx}")),
            SopSegment::Ebis,
            true,
            &["user_kantor"],
            &format!("langkah operasional gateway nomor {idx}"),
        );
        pt.payload.chunk_index = idx;
        if idx == 38 {
            pt.payload.asset_ids = vec!["asset-deep-38".to_string()];
            pt.payload.asset_captions = vec![String::new()];
        }
        transport.add_point(pt);
    }

    let store = sop_memory_rag::QdrantSopStore::new(
        SopMemoryConfig::default(),
        transport.clone(),
        emb.clone(),
    )
    .expect("store");
    let updated = sop_memory_rag::SopVectorStore::reindex_approved_asset_caption(
        &store,
        "doc_large_h10",
        NonZeroU32::new(1).expect("v1"),
        "asset-deep-38",
        "Tangkapan layar error TNS-12541 pada chunk 38",
    )
    .await
    .expect("reindex");
    assert_eq!(
        updated, 1,
        "chunk #38 (>32) must be scrolled and reindexed on asset approval"
    );

    let scrolled = transport
        .scroll_chunks(
            &SopMemoryConfig::default().collection,
            &PointFilter {
                doc_id: Some("doc_large_h10".to_string()),
                doc_version_eq: Some(1),
                ..Default::default()
            },
            100,
        )
        .await
        .expect("scroll");
    let chunk38 = scrolled
        .iter()
        .find(|c| c.chunk_id == "doc_large_h10:v1:38")
        .expect("chunk 38 present");
    assert!(chunk38.strict_tokens.contains(&"tns-12541".to_string()));
    assert!(chunk38.lexical_text.contains("TNS-12541"));
}

#[tokio::test]
async fn h9_bm25_lexical_gate_rejects_spelled_out_version_conflict() {
    let emb = Arc::new(HashEmbedder::new(16));
    let transport = Arc::new(QueryFakeTransport::default());
    transport.add_point(make_stored_point(
        &emb,
        ("doc_ver_h9", 1, "doc_ver_h9:v1:0"),
        SopSegment::Ebis,
        true,
        &["user_kantor"],
        "prosedur restart siebel gateway versi 1",
    ));
    let cfg = SopMemoryConfig {
        min_dense_cosine: 0.99,
        min_domain_pack_dense_cosine: 0.99,
        min_bm25_solo_score: 0.1,
        min_lexical_floor_cosine: -1.0,
        ..SopMemoryConfig::default()
    };
    let ret = HybridRetriever::new(cfg, transport, emb, Arc::new(NoopReranker)).expect("ret");
    let matched = ret
        .search(SearchRequest::new(
            "restart siebel gateway versi 1",
            "user_kantor",
        ))
        .await
        .expect("search matched");
    assert_eq!(matched.status, MatchStatus::Matched);
    let conflict = ret
        .search(SearchRequest::new(
            "restart siebel gateway versi 2",
            "user_kantor",
        ))
        .await
        .expect("search conflict");
    assert_eq!(conflict.status, MatchStatus::NoSopMatch);
}
