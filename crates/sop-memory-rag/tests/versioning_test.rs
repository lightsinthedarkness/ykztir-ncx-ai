use chrono::{DateTime, Duration, Utc};
use sop_core::{IngestResult, SopChunk, SopMetadata, SopSegment, SourceType};
use sop_memory_rag::{
    CollectionSchemaInfo, DenseEmbedder, PayloadIndexKind, PayloadIndexSpec, PayloadUpdate,
    PointFilter, QdrantSopStore, QdrantTransport, QueryLeg, ScoredChunkHit, ScrollCursor,
    ScrollPage, SopMemoryConfig, SopMemoryError, SopMemoryErrorCode, SopVectorStore, StoredPoint,
    UpsertOptions, REQUIRED_PAYLOAD_INDEXES,
};
use std::collections::HashMap;
use std::num::NonZeroU32;
use std::sync::{Arc, Mutex};
use uuid::Uuid;

#[derive(Default)]
struct FakeState {
    schema: Option<CollectionSchemaInfo>,
    points: HashMap<Uuid, StoredPoint>,
    ops: Vec<String>,
    fail_on_upsert_after: Option<usize>,
    upsert_calls: usize,
    fail_on_set_payload: bool,
    fail_on_delete_points: bool,
    upsert_delay_ms: u64,
    scroll_pages: Vec<(u32, Option<String>)>,
}

#[derive(Default)]
struct FakeTransport {
    state: Mutex<FakeState>,
}

impl FakeTransport {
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
        if let Some(lt) = f.doc_version_lt {
            if p.doc_version.get() >= lt {
                return false;
            }
        }
        if let Some(eq) = f.doc_version_eq {
            if p.doc_version.get() != eq {
                return false;
            }
        }
        if let Some(ne) = f.doc_version_ne {
            if p.doc_version.get() == ne {
                return false;
            }
        }
        if let Some(run_ne) = &f.ingest_run_id_ne {
            if &p.ingest_run_id == run_ne {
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
}

#[async_trait::async_trait]
impl QdrantTransport for FakeTransport {
    async fn health_check(&self, _collection: &str) -> Result<(), SopMemoryError> {
        let st = self.state.lock().expect("lock");
        if st.schema.is_some() {
            Ok(())
        } else {
            Err(SopMemoryError::new(
                SopMemoryErrorCode::SchemaMismatch,
                "missing collection",
            ))
        }
    }

    async fn collection_schema(
        &self,
        _collection: &str,
    ) -> Result<Option<CollectionSchemaInfo>, SopMemoryError> {
        Ok(self.state.lock().expect("lock").schema.clone())
    }

    async fn create_collection(
        &self,
        _collection: &str,
        dense_dim: u64,
    ) -> Result<(), SopMemoryError> {
        let mut st = self.state.lock().expect("lock");
        st.ops.push("create_collection".to_string());
        st.schema = Some(CollectionSchemaInfo {
            dense_dim,
            is_cosine: true,
            payload_indexes: HashMap::new(),
        });
        Ok(())
    }

    async fn create_payload_index(
        &self,
        _collection: &str,
        spec: PayloadIndexSpec,
    ) -> Result<(), SopMemoryError> {
        let mut st = self.state.lock().expect("lock");
        st.ops.push(format!("create_index:{}", spec.field_name));
        if let Some(schema) = st.schema.as_mut() {
            schema
                .payload_indexes
                .insert(spec.field_name.to_string(), spec.kind);
        }
        Ok(())
    }

    async fn max_doc_version(
        &self,
        _collection: &str,
        doc_id: &str,
        active_only: bool,
    ) -> Result<Option<NonZeroU32>, SopMemoryError> {
        let st = self.state.lock().expect("lock");
        let max = st
            .points
            .values()
            .filter(|pt| pt.payload.doc_id == doc_id && (!active_only || pt.payload.is_active))
            .map(|pt| pt.payload.doc_version)
            .max();
        Ok(max)
    }

    async fn upsert_points(
        &self,
        _collection: &str,
        points: Vec<StoredPoint>,
    ) -> Result<(), SopMemoryError> {
        let delay = self.state.lock().expect("lock").upsert_delay_ms;
        if delay > 0 {
            tokio::time::sleep(std::time::Duration::from_millis(delay)).await;
        }
        let mut st = self.state.lock().expect("lock");
        st.upsert_calls += 1;
        if let Some(limit) = st.fail_on_upsert_after {
            if st.upsert_calls > limit {
                return Err(SopMemoryError::new(
                    SopMemoryErrorCode::QdrantUnavailable,
                    "injected upsert_points failure",
                ));
            }
        }
        st.ops.push(format!("upsert:{}", points.len()));
        for pt in points {
            st.points.insert(pt.point_id, pt);
        }
        Ok(())
    }

    async fn count_points(
        &self,
        _collection: &str,
        filter: &PointFilter,
    ) -> Result<u64, SopMemoryError> {
        let st = self.state.lock().expect("lock");
        let n = st
            .points
            .values()
            .filter(|pt| Self::matches(pt, filter))
            .count() as u64;
        Ok(n)
    }

    async fn set_payload(
        &self,
        _collection: &str,
        filter: &PointFilter,
        update: &PayloadUpdate,
    ) -> Result<(), SopMemoryError> {
        let mut st = self.state.lock().expect("lock");
        if st.fail_on_set_payload {
            return Err(SopMemoryError::new(
                SopMemoryErrorCode::QdrantUnavailable,
                "injected set_payload failure",
            ));
        }
        st.ops.push("set_payload".to_string());
        for pt in st.points.values_mut() {
            if Self::matches(pt, filter) {
                pt.payload.is_active = update.is_active;
                pt.payload.valid_until = Some(update.valid_until);
            }
        }
        Ok(())
    }

    async fn delete_points(
        &self,
        _collection: &str,
        filter: &PointFilter,
    ) -> Result<(), SopMemoryError> {
        let mut st = self.state.lock().expect("lock");
        if st.fail_on_delete_points {
            return Err(SopMemoryError::new(
                SopMemoryErrorCode::QdrantUnavailable,
                "injected delete_points failure",
            ));
        }
        st.ops.push("delete_points".to_string());
        st.points.retain(|_, pt| !Self::matches(pt, filter));
        Ok(())
    }

    async fn query_batch(
        &self,
        _collection: &str,
        _legs: Vec<QueryLeg>,
    ) -> Result<Vec<Vec<ScoredChunkHit>>, SopMemoryError> {
        Ok(vec![])
    }

    async fn scroll_chunks_page(
        &self,
        _collection: &str,
        filter: &PointFilter,
        page_limit: u32,
        offset: Option<ScrollCursor>,
    ) -> Result<ScrollPage, SopMemoryError> {
        if page_limit == 0 {
            return Ok(ScrollPage::default());
        }
        let mut st = self.state.lock().expect("lock");
        let offset_token = offset.as_ref().map(|cursor| cursor.token().to_string());
        st.scroll_pages.push((page_limit, offset_token.clone()));
        let mut matching: Vec<(String, Uuid)> = st
            .points
            .values()
            .filter(|pt| Self::matches(pt, filter))
            .map(|pt| (pt.point_id.to_string(), pt.point_id))
            .collect();
        matching.sort_by(|a, b| a.0.cmp(&b.0));
        if let Some(after) = offset_token.as_deref() {
            matching.retain(|(token, _)| token.as_str() > after);
        }
        let limit = page_limit as usize;
        let more = matching.len() > limit;
        let page_items: Vec<(String, Uuid)> = matching.into_iter().take(limit).collect();
        let next_offset = if more {
            page_items
                .last()
                .map(|(token, _)| ScrollCursor::from_token(token.clone()))
        } else {
            None
        };
        let points = page_items
            .iter()
            .filter_map(|(_, id)| st.points.get(id).map(|pt| pt.payload.clone()))
            .collect();
        Ok(ScrollPage {
            points,
            next_offset,
        })
    }
}

struct MockEmbedder {
    dim: usize,
    batch_sizes_seen: Mutex<Vec<usize>>,
    texts_seen: Mutex<Vec<String>>,
    return_nan: bool,
}

impl MockEmbedder {
    fn new(dim: usize) -> Self {
        Self {
            dim,
            batch_sizes_seen: Mutex::new(vec![]),
            texts_seen: Mutex::new(vec![]),
            return_nan: false,
        }
    }
}

#[async_trait::async_trait]
impl DenseEmbedder for MockEmbedder {
    fn dimension(&self) -> usize {
        self.dim
    }

    fn max_length(&self) -> usize {
        1024
    }

    async fn embed(&self, texts: &[String]) -> Result<Vec<Vec<f32>>, SopMemoryError> {
        self.batch_sizes_seen
            .lock()
            .expect("lock")
            .push(texts.len());
        self.texts_seen
            .lock()
            .expect("lock")
            .extend(texts.iter().cloned());
        if self.return_nan {
            return Ok(vec![vec![f32::NAN; self.dim]; texts.len()]);
        }
        Ok(texts
            .iter()
            .map(|t| {
                let mut v = vec![0.0f32; self.dim];
                v[0] = 1.0;
                if self.dim > 1 {
                    v[1] = (t.len() % 100) as f32 / 100.0;
                }
                v
            })
            .collect())
    }
}

fn make_ingest(
    doc_id: &str,
    ver: u32,
    valid_from: DateTime<Utc>,
    contents: &[&str],
) -> IngestResult {
    let nz = NonZeroU32::new(ver).expect("nonzero");
    let chunks = contents
        .iter()
        .enumerate()
        .map(|(i, text)| SopChunk {
            chunk_id: format!("{doc_id}:v{ver}:{i}"),
            chunk_index: i,
            doc_id: doc_id.to_string(),
            source_filename: "sop_ebis.docx".to_string(),
            source_file_sha256: "filehash".to_string(),
            segment: SopSegment::Ebis,
            source_type: SourceType::Sop,
            doc_version: nz,
            is_active: true,
            valid_from,
            valid_until: None,
            role_acl: vec!["user_kantor".to_string(), "admin_sop".to_string()],
            section_path: vec!["BAB 1".to_string(), format!("Step {i}")],
            section_heading: format!("Step {i}"),
            content: (*text).to_string(),
            has_code_or_cli: true,
            oversized_atomic_split: false,
            asset_ids: vec![],
            asset_captions: vec![],
            content_sha256: sop_core::sha256_text(text),
            source_span: None,
        })
        .collect();
    IngestResult {
        metadata: SopMetadata {
            doc_id: doc_id.to_string(),
            source_filename: "sop_ebis.docx".to_string(),
            source_file_sha256: "filehash".to_string(),
            segment: SopSegment::Ebis,
            source_type: SourceType::Sop,
            doc_version: nz,
            is_active: true,
            valid_from,
            valid_until: None,
            role_acl: vec!["user_kantor".to_string(), "admin_sop".to_string()],
        },
        chunks,
        assets: vec![],
    }
}

#[tokio::test]
async fn new_validates_config_and_ensure_collection_is_idempotent_with_schema_mismatch() {
    let transport = Arc::new(FakeTransport::default());
    let emb = Arc::new(MockEmbedder::new(1024));

    let bad_cfg = SopMemoryConfig {
        min_dense_cosine: f32::NAN,
        ..SopMemoryConfig::default()
    };
    let err = QdrantSopStore::new(bad_cfg, transport.clone(), emb.clone())
        .err()
        .expect("invalid config must fail");
    assert_eq!(err.code, SopMemoryErrorCode::InvalidArgument);

    let store = QdrantSopStore::new(SopMemoryConfig::default(), transport.clone(), emb.clone())
        .expect("valid store");
    // Health fails before collection exists
    assert_eq!(
        store.health_check().await.expect_err("no collection").code,
        SopMemoryErrorCode::SchemaMismatch
    );

    // First ensure creates collection + all 10 indexes
    store.ensure_collection().await.expect("ensure 1");
    assert!(store.health_check().await.is_ok());
    let idx_count = transport
        .state
        .lock()
        .expect("lock")
        .schema
        .as_ref()
        .expect("schema")
        .payload_indexes
        .len();
    assert_eq!(idx_count, REQUIRED_PAYLOAD_INDEXES.len());

    // Simulate partial-init recovery: drop 2 indexes, re-run ensure_collection
    transport
        .state
        .lock()
        .expect("lock")
        .schema
        .as_mut()
        .expect("schema")
        .payload_indexes
        .remove("strict_tokens");
    store
        .ensure_collection()
        .await
        .expect("idempotent recovery");
    assert!(transport
        .state
        .lock()
        .expect("lock")
        .schema
        .as_ref()
        .expect("schema")
        .payload_indexes
        .contains_key("strict_tokens"));

    // Incompatible index kind (including PayloadIndexKind::Incompatible from plain Text/Float) triggers SchemaMismatch
    transport
        .state
        .lock()
        .expect("lock")
        .schema
        .as_mut()
        .expect("schema")
        .payload_indexes
        .insert("lexical_text".to_string(), PayloadIndexKind::Incompatible);
    let plain_text_mismatch = store
        .ensure_collection()
        .await
        .expect_err("incompatible plain text must fail closed");
    assert_eq!(plain_text_mismatch.code, SopMemoryErrorCode::SchemaMismatch);

    transport
        .state
        .lock()
        .expect("lock")
        .schema
        .as_mut()
        .expect("schema")
        .payload_indexes
        .insert("lexical_text".to_string(), PayloadIndexKind::TextBm25);
    transport
        .state
        .lock()
        .expect("lock")
        .schema
        .as_mut()
        .expect("schema")
        .payload_indexes
        .insert("doc_version".to_string(), PayloadIndexKind::Keyword);
    let mismatch = store.ensure_collection().await.expect_err("index mismatch");
    assert_eq!(mismatch.code, SopMemoryErrorCode::SchemaMismatch);

    // Wrong vector dim triggers SchemaMismatch
    transport
        .state
        .lock()
        .expect("lock")
        .schema
        .as_mut()
        .expect("schema")
        .dense_dim = 768;
    let dim_mismatch = store.ensure_collection().await.expect_err("dim mismatch");
    assert_eq!(dim_mismatch.code, SopMemoryErrorCode::SchemaMismatch);
}

#[tokio::test]
async fn step1_validation_rejects_untrimmed_inactive_mismatched_and_acl_less_inputs() {
    let transport = Arc::new(FakeTransport::default());
    let emb = Arc::new(MockEmbedder::new(1024));
    let store =
        QdrantSopStore::new(SopMemoryConfig::default(), transport.clone(), emb).expect("store");
    store.ensure_collection().await.expect("ensure");

    let now = Utc::now();
    let valid = make_ingest("doc_1", 1, now, &["ORA-01017"]);

    // batch_size == 0
    let e = store
        .upsert_ingest_result(
            &valid,
            UpsertOptions {
                batch_size: 0,
                allow_version_rollback: false,
            },
        )
        .await
        .expect_err("batch 0");
    assert_eq!(e.code, SopMemoryErrorCode::InvalidArgument);

    // untrimmed doc_id
    let untrimmed_doc = make_ingest(" doc_1 ", 1, now, &["ORA-01017"]);
    assert_eq!(
        store
            .upsert_ingest_result(&untrimmed_doc, UpsertOptions::default())
            .await
            .expect_err("untrimmed doc_id")
            .code,
        SopMemoryErrorCode::InvalidChunk
    );

    // empty chunks
    let mut empty_chunks = valid.clone();
    empty_chunks.chunks.clear();
    assert_eq!(
        store
            .upsert_ingest_result(&empty_chunks, UpsertOptions::default())
            .await
            .expect_err("empty chunks")
            .code,
        SopMemoryErrorCode::InvalidChunk
    );

    // metadata inactive or valid_until present
    let mut inactive_meta = valid.clone();
    inactive_meta.metadata.is_active = false;
    assert_eq!(
        store
            .upsert_ingest_result(&inactive_meta, UpsertOptions::default())
            .await
            .expect_err("inactive meta")
            .code,
        SopMemoryErrorCode::InvalidChunk
    );
    let mut expired_chunk = valid.clone();
    expired_chunk.chunks[0].valid_until = Some(now);
    assert_eq!(
        store
            .upsert_ingest_result(&expired_chunk, UpsertOptions::default())
            .await
            .expect_err("valid_until")
            .code,
        SopMemoryErrorCode::InvalidChunk
    );

    // untrimmed role_acl
    let mut bad_acl = valid.clone();
    bad_acl.chunks[0].role_acl = vec![" user_kantor ".to_string()];
    assert_eq!(
        store
            .upsert_ingest_result(&bad_acl, UpsertOptions::default())
            .await
            .expect_err("untrimmed acl")
            .code,
        SopMemoryErrorCode::InvalidRoleAcl
    );

    // archive / active_version untrimmed doc_id
    assert_eq!(
        store
            .archive_document(" doc_1", now)
            .await
            .expect_err("untrimmed archive")
            .code,
        SopMemoryErrorCode::InvalidArgument
    );
    assert_eq!(
        store
            .active_version("doc_1 ")
            .await
            .expect_err("untrimmed active")
            .code,
        SopMemoryErrorCode::InvalidArgument
    );
}

#[tokio::test]
async fn upsert_scrubs_secrets_orders_v1_to_v2_prunes_orphans_and_guards_rollback() {
    let transport = Arc::new(FakeTransport::default());
    let emb = Arc::new(MockEmbedder::new(1024));
    let store = QdrantSopStore::new(SopMemoryConfig::default(), transport.clone(), emb.clone())
        .expect("store");
    store.ensure_collection().await.expect("ensure");

    let t1 = Utc::now() - Duration::hours(2);
    let v1 = make_ingest(
        "ebis_tls_a1b2c3",
        1,
        t1,
        &[
            "keytool -importcert -storepass SecretProdPass99 -keystore /opt/Siebel16/ks.jks",
            "Restart Tomcat",
            "Verify ORA-01017 gone",
        ],
    );
    let r1 = store
        .upsert_ingest_result(&v1, UpsertOptions::default())
        .await
        .expect("upsert v1");
    assert_eq!(r1.points_upserted, 3);
    assert_eq!(r1.points_deactivated, 0);
    assert_eq!(r1.points_pruned, 0);
    assert_eq!(
        store.active_version("ebis_tls_a1b2c3").await.expect("ver"),
        NonZeroU32::new(1)
    );

    // Defense-in-depth secret scrub verified in embedder inputs & Qdrant payload + recomputed sha256
    assert!(emb
        .texts_seen
        .lock()
        .expect("lock")
        .iter()
        .all(|t| !t.contains("SecretProdPass99")));
    {
        let st = transport.state.lock().expect("lock");
        for pt in st.points.values() {
            assert!(!pt.payload.content.contains("SecretProdPass99"));
            assert_eq!(
                pt.payload.content_sha256,
                sop_core::sha256_text(&pt.payload.content)
            );
        }
    }

    // Re-ingest same v1 with only 2 chunks -> 1 trailing orphan pruned O(1) via ingest_run_id
    let v1_smaller = make_ingest(
        "ebis_tls_a1b2c3",
        1,
        t1,
        &["Updated step 0", "Updated step 1"],
    );
    let r1_re = store
        .upsert_ingest_result(&v1_smaller, UpsertOptions::default())
        .await
        .expect("reingest v1");
    assert_eq!(r1_re.points_upserted, 2);
    assert_eq!(r1_re.points_pruned, 1);

    // Upgrade v1 -> v2: upsert happens BEFORE set_payload deactivation
    transport.state.lock().expect("lock").ops.clear();
    let t2 = Utc::now() - Duration::hours(1);
    let v2 = make_ingest("ebis_tls_a1b2c3", 2, t2, &["New v2 procedure ORA-01017"]);
    let r2 = store
        .upsert_ingest_result(&v2, UpsertOptions::default())
        .await
        .expect("upsert v2");
    assert_eq!(r2.points_upserted, 1);
    assert_eq!(r2.points_deactivated, 2);
    assert_eq!(
        store.active_version("ebis_tls_a1b2c3").await.expect("ver"),
        NonZeroU32::new(2)
    );
    {
        let ops = &transport.state.lock().expect("lock").ops;
        let up_idx = ops
            .iter()
            .position(|o| o.starts_with("upsert:"))
            .expect("upsert op");
        let de_idx = ops
            .iter()
            .position(|o| o == "set_payload")
            .expect("deactivate op");
        assert!(up_idx < de_idx, "upsert must precede deactivation: {ops:?}");
    }

    // Archive v2, then try uploading v1 WITHOUT rollback flag -> STALE_VERSION_REJECTED!
    let archived = store
        .archive_document("ebis_tls_a1b2c3", Utc::now())
        .await
        .expect("archive");
    assert_eq!(archived, 1);
    assert_eq!(
        store.active_version("ebis_tls_a1b2c3").await.expect("ver"),
        None
    );

    let stale = store
        .upsert_ingest_result(&v1_smaller, UpsertOptions::default())
        .await
        .expect_err("stale v1 after archived v2 must fail");
    assert_eq!(stale.code, SopMemoryErrorCode::StaleVersionRejected);

    // Explicit rollback allowed -> valid_until never < valid_from
    let r_rb = store
        .upsert_ingest_result(
            &v1_smaller,
            UpsertOptions {
                batch_size: 8,
                allow_version_rollback: true,
            },
        )
        .await
        .expect("explicit rollback");
    assert_eq!(r_rb.points_upserted, 2);
}

#[tokio::test]
async fn partial_upsert_returns_err_with_partial_report_and_concurrent_upserts_serialize() {
    let transport = Arc::new(FakeTransport::default());
    let emb = Arc::new(MockEmbedder::new(1024));
    let store = Arc::new(
        QdrantSopStore::new(SopMemoryConfig::default(), transport.clone(), emb.clone())
            .expect("store"),
    );
    store.ensure_collection().await.expect("ensure");

    let now = Utc::now();
    let v1 = make_ingest("doc_race", 1, now, &["v1 body"]);
    store
        .upsert_ingest_result(&v1, UpsertOptions::default())
        .await
        .expect("v1");

    // Inject step 6 failure -> Err(PartialUpsert) with partial_report
    transport.state.lock().expect("lock").fail_on_set_payload = true;
    let v2 = make_ingest("doc_race", 2, now, &["v2 body"]);
    let err = store
        .upsert_ingest_result(&v2, UpsertOptions::default())
        .await
        .expect_err("step 6 fail");
    assert_eq!(err.code, SopMemoryErrorCode::PartialUpsert);
    let pr = err.partial_report.expect("partial_report");
    assert_eq!(pr.failed_step, "deactivate_old_versions");
    assert_eq!(pr.points_upserted, 1);

    // Recover & test concurrent v3 + v4 upserts on same doc_id
    {
        let mut st = transport.state.lock().expect("lock");
        st.fail_on_set_payload = false;
        st.upsert_delay_ms = 25;
    }
    let v3 = make_ingest("doc_race", 3, now, &["v3 body"]);
    let v4 = make_ingest("doc_race", 4, now, &["v4 body"]);
    let s1 = store.clone();
    let s2 = store.clone();
    let (res3, res4) = tokio::join!(
        s1.upsert_ingest_result(&v3, UpsertOptions::default()),
        s2.upsert_ingest_result(&v4, UpsertOptions::default()),
    );
    // Concurrent execution guarantees zero partial/unexpected errors AND zero stale active versions
    assert!(res4.is_ok(), "res4 failed: {res4:?}");
    match &res3 {
        Ok(_) => {}
        Err(e) => assert_eq!(
            e.code,
            SopMemoryErrorCode::StaleVersionRejected,
            "res3 unexpected error: {e:?}"
        ),
    }
    let active_v = store
        .active_version("doc_race")
        .await
        .expect("active")
        .expect("must have active version");
    assert_eq!(active_v.get(), 4);
    let st = transport.state.lock().expect("lock");
    let active_versions: Vec<u32> = st
        .points
        .values()
        .filter(|pt| pt.payload.doc_id == "doc_race" && pt.payload.is_active)
        .map(|pt| pt.payload.doc_version.get())
        .collect();
    assert_eq!(active_versions, vec![4]);
}

#[tokio::test]
async fn long_chunks_force_batch_size_one_and_nan_embedding_fails() {
    let transport = Arc::new(FakeTransport::default());
    let emb = Arc::new(MockEmbedder::new(1024));
    let store = QdrantSopStore::new(SopMemoryConfig::default(), transport.clone(), emb.clone())
        .expect("store");
    store.ensure_collection().await.expect("ensure");

    let long_a = "x".repeat(2000);
    let long_b = "y".repeat(2000);
    let doc = make_ingest(
        "doc_long",
        1,
        Utc::now(),
        &["short 1", "short 2", long_a.as_str(), long_b.as_str()],
    );
    store
        .upsert_ingest_result(
            &doc,
            UpsertOptions {
                batch_size: 8,
                allow_version_rollback: false,
            },
        )
        .await
        .expect("upsert long");
    let batches = emb.batch_sizes_seen.lock().expect("lock").clone();
    assert_eq!(
        batches,
        vec![2, 1, 1],
        "short chunks batched together, >1500 char chunks batch=1"
    );

    // NaN embedding rejected
    let mut nan_emb = MockEmbedder::new(1024);
    nan_emb.return_nan = true;
    let store_nan = QdrantSopStore::new(
        SopMemoryConfig::default(),
        transport.clone(),
        Arc::new(nan_emb),
    )
    .expect("store nan");
    let err = store_nan
        .upsert_ingest_result(&doc, UpsertOptions::default())
        .await
        .expect_err("nan embedding must fail");
    assert_eq!(err.code, SopMemoryErrorCode::EmbeddingFailed);

    // Zero-dimension embedder rejected by constructor
    let zero_emb = MockEmbedder::new(0);
    let err_zero = QdrantSopStore::new(
        SopMemoryConfig::default(),
        transport.clone(),
        Arc::new(zero_emb),
    )
    .err()
    .expect("zero dim embedder must fail");
    assert_eq!(err_zero.code, SopMemoryErrorCode::InvalidArgument);

    // Invalid doc_id rejected by active_version & archive_document
    assert_eq!(
        store
            .active_version(" doc_long ")
            .await
            .expect_err("untrimmed active_version")
            .code,
        SopMemoryErrorCode::InvalidArgument
    );
    assert_eq!(
        store
            .archive_document("", Utc::now())
            .await
            .expect_err("empty archive_document")
            .code,
        SopMemoryErrorCode::InvalidArgument
    );

    // Trigger conservative char-heuristic warn (> 3 * max_length) and Step 7 delete failure -> PartialUpsert
    let huge = "z".repeat(4000);
    let doc_huge = make_ingest("doc_long", 1, Utc::now(), &[huge.as_str()]);
    transport.state.lock().expect("lock").fail_on_delete_points = true;
    let err_prune = store
        .upsert_ingest_result(&doc_huge, UpsertOptions::default())
        .await
        .expect_err("prune delete failure must yield PartialUpsert");
    assert_eq!(err_prune.code, SopMemoryErrorCode::PartialUpsert);
    let report = err_prune.partial_report.expect("partial report");
    assert_eq!(report.failed_step, "prune_stale_chunks");
    assert_eq!(report.points_upserted, 1);
}

#[tokio::test]
async fn step5_upsert_batches_at_64_points_and_mid_upsert_failure_returns_partial_upsert() {
    let transport = Arc::new(FakeTransport::default());
    let emb = Arc::new(MockEmbedder::new(1024));
    let store =
        QdrantSopStore::new(SopMemoryConfig::default(), transport.clone(), emb).expect("store");
    store.ensure_collection().await.expect("ensure");

    let texts: Vec<String> = (0..130).map(|i| format!("chunk body {i}")).collect();
    let refs: Vec<&str> = texts.iter().map(String::as_str).collect();
    let doc = make_ingest("doc_big", 1, Utc::now(), &refs);

    let rep = store
        .upsert_ingest_result(&doc, UpsertOptions::default())
        .await
        .expect("batched upsert ok");
    assert_eq!(rep.points_upserted, 130);
    let upsert_ops: Vec<String> = transport
        .state
        .lock()
        .expect("lock")
        .ops
        .iter()
        .filter(|o| o.starts_with("upsert:"))
        .cloned()
        .collect();
    assert_eq!(upsert_ops, vec!["upsert:64", "upsert:64", "upsert:2"]);

    // Inject failure on 2nd upsert batch -> Err(PartialUpsert) reporting 64 upserted
    {
        let mut st = transport.state.lock().expect("lock");
        st.upsert_calls = 0;
        st.fail_on_upsert_after = Some(1);
    }
    let doc_v2 = make_ingest("doc_big", 2, Utc::now(), &refs);
    let err = store
        .upsert_ingest_result(&doc_v2, UpsertOptions::default())
        .await
        .expect_err("mid-batch upsert failure must yield PartialUpsert");
    assert_eq!(err.code, SopMemoryErrorCode::PartialUpsert);
    let pr = err.partial_report.expect("partial_report");
    assert_eq!(pr.failed_step, "upsert_points");
    assert_eq!(pr.points_upserted, 64);

    // Clear failure & retry idempotently -> succeeds cleanly
    {
        let mut st = transport.state.lock().expect("lock");
        st.fail_on_upsert_after = None;
    }
    let retry_rep = store
        .upsert_ingest_result(&doc_v2, UpsertOptions::default())
        .await
        .expect("idempotent retry ok");
    assert_eq!(retry_rep.points_upserted, 130);
    assert_eq!(retry_rep.points_deactivated, 130);
}

// ---------------------------------------------------------------------------
// Phase 6 F6.3 / H10a + H10b (D6)
// ---------------------------------------------------------------------------

fn f6_approved_asset(
    doc_id: &str,
    version: NonZeroU32,
    asset_id: &str,
    caption: &str,
) -> sop_core::ExtractedAsset {
    sop_core::ExtractedAsset {
        asset_id: asset_id.to_string(),
        doc_id: doc_id.to_string(),
        doc_version: version,
        filename: "diagram.png".to_string(),
        mime_type: "image/png".to_string(),
        storage_uri: format!("local://{doc_id}/v{}/{}.png", version.get(), asset_id),
        caption: caption.to_string(),
        caption_status: sop_core::CaptionStatus::Ok,
        review_status: sop_core::AssetReviewStatus::Approved,
        section_path: vec!["BAB 1".to_string()],
        section_heading: "Step 0".to_string(),
        block_index: 0,
        order_index: 0,
    }
}

#[tokio::test]
async fn f6_h10_upsert_blocks_unapproved_captions_even_when_assets_vec_is_empty() {
    let transport = Arc::new(FakeTransport::default());
    let emb = Arc::new(MockEmbedder::new(16));
    let store =
        QdrantSopStore::new(SopMemoryConfig::default(), transport.clone(), emb).expect("store");
    store.ensure_collection().await.expect("ensure");

    let mut ingest = make_ingest(
        "doc_h10a",
        1,
        Utc::now(),
        &["Langkah reset gateway operasional"],
    );
    ingest.chunks[0].asset_ids = vec!["asset-unapproved".to_string()];
    ingest.chunks[0].asset_captions = vec!["caption pending rahasia".to_string()];
    // Legacy bug path: an empty `assets` vec must NOT bypass the asset review gate.
    ingest.assets = Vec::new();
    store
        .upsert_ingest_result(&ingest, UpsertOptions::default())
        .await
        .expect("upsert blocked captions");
    let payload = transport
        .state
        .lock()
        .expect("lock")
        .points
        .values()
        .next()
        .expect("point")
        .payload
        .clone();
    assert_eq!(
        payload.asset_captions,
        vec![String::new()],
        "unapproved caption must be blanked even when result.assets is empty"
    );
    assert!(!payload.lexical_text.contains("caption pending rahasia"));
    assert!(!payload.lexical_text.contains("rahasia"));
    assert!(!payload.strict_tokens.iter().any(|t| t.contains("rahasia")));

    // The same caption is indexed once an Approved ExtractedAsset is present.
    let version = NonZeroU32::new(1).expect("v1");
    ingest.assets = vec![f6_approved_asset(
        "doc_h10a",
        version,
        "asset-unapproved",
        "caption pending rahasia",
    )];
    store
        .upsert_ingest_result(&ingest, UpsertOptions::default())
        .await
        .expect("upsert approved caption");
    let payloads: Vec<_> = transport
        .state
        .lock()
        .expect("lock")
        .points
        .values()
        .map(|pt| pt.payload.clone())
        .collect();
    let indexed = payloads
        .iter()
        .find(|payload| payload.chunk_id == "doc_h10a:v1:0")
        .expect("chunk");
    assert_eq!(
        indexed.asset_captions,
        vec!["caption pending rahasia".to_string()]
    );
    assert!(indexed.lexical_text.contains("caption pending rahasia"));
}

#[tokio::test]
async fn f6_h10_reindex_approved_asset_caption_paginates_beyond_2048_chunks() {
    let transport = Arc::new(FakeTransport::default());
    let emb = Arc::new(MockEmbedder::new(16));
    let store =
        QdrantSopStore::new(SopMemoryConfig::default(), transport.clone(), emb).expect("store");
    store.ensure_collection().await.expect("ensure");

    let texts: Vec<String> = (0..2100)
        .map(|idx| format!("langkah operasional gateway nomor {idx}"))
        .collect();
    let refs: Vec<&str> = texts.iter().map(String::as_str).collect();
    let mut ingest = make_ingest("doc_paged_h10", 1, Utc::now(), &refs);
    let target = 2050usize;
    ingest.chunks[target].asset_ids = vec!["asset-deep-2050".to_string()];
    ingest.chunks[target].asset_captions = vec![String::new()];
    store
        .upsert_ingest_result(&ingest, UpsertOptions::default())
        .await
        .expect("upsert 2100 chunks");
    {
        let mut st = transport.state.lock().expect("lock");
        st.ops.clear();
        st.scroll_pages.clear();
        st.upsert_calls = 0;
    }

    let updated = sop_memory_rag::SopVectorStore::reindex_approved_asset_caption(
        &store,
        "doc_paged_h10",
        NonZeroU32::new(1).expect("v1"),
        "asset-deep-2050",
        "Tangkapan layar error TNS-12541 pada gateway",
    )
    .await
    .expect("paged reindex");
    assert_eq!(updated, 1, "chunk #2050 (>2048) must be repaired");

    {
        let st = transport.state.lock().expect("lock");
        assert!(
            st.scroll_pages.len() >= 17,
            "2100 chunks must be scrolled in pages of 128 by the paged reindex sweep"
        );
        assert!(st.scroll_pages.iter().all(|(limit, _)| *limit == 128));
        let fresh_scans = st
            .scroll_pages
            .iter()
            .filter(|(_, offset)| offset.is_none())
            .count();
        assert_eq!(
            fresh_scans, 1,
            "reindex is a single paged sweep; the read-only publication inspection is the separate is_asset_caption_published pass"
        );
        assert!(
            st.scroll_pages
                .iter()
                .filter(|(_, offset)| offset.is_some())
                .count()
                >= 16,
            "the reindex sweep must paginate beyond 2048 chunks"
        );
        assert_eq!(st.ops, vec!["upsert:1".to_string()]);
    }
    let payloads: Vec<_> = transport
        .state
        .lock()
        .expect("lock")
        .points
        .values()
        .map(|pt| pt.payload.clone())
        .collect();
    let repaired = payloads
        .iter()
        .find(|payload| payload.chunk_id == format!("doc_paged_h10:v1:{target}"))
        .expect("target chunk");
    assert_eq!(
        repaired.asset_captions,
        vec!["Tangkapan layar error TNS-12541 pada gateway".to_string()]
    );
    assert!(repaired.lexical_text.contains("TNS-12541"));
    assert!(repaired.strict_tokens.contains(&"tns-12541".to_string()));
    let untouched = payloads
        .iter()
        .find(|payload| payload.chunk_id == "doc_paged_h10:v1:0")
        .expect("chunk 0");
    assert!(untouched.asset_captions.is_empty());

    // Replay on an already-published caption performs zero writes (check-before-write).
    {
        let mut st = transport.state.lock().expect("lock");
        st.ops.clear();
    }
    let replay = sop_memory_rag::SopVectorStore::reindex_approved_asset_caption(
        &store,
        "doc_paged_h10",
        NonZeroU32::new(1).expect("v1"),
        "asset-deep-2050",
        "Tangkapan layar error TNS-12541 pada gateway",
    )
    .await
    .expect("replay reindex");
    assert_eq!(
        replay, 0,
        "already-published caption must not rewrite chunks"
    );
    assert!(transport.state.lock().expect("lock").ops.is_empty());
    let found = sop_memory_rag::SopVectorStore::is_asset_caption_published(
        &store,
        "doc_paged_h10",
        NonZeroU32::new(1).expect("v1"),
        "asset-deep-2050",
        "Tangkapan layar error TNS-12541 pada gateway",
    )
    .await
    .expect("inspection");
    assert!(found);
}

#[tokio::test]
async fn f6_h10_reindex_approved_asset_caption_resumes_after_midway_failure() {
    let transport = Arc::new(FakeTransport::default());
    let emb = Arc::new(MockEmbedder::new(16));
    let store =
        QdrantSopStore::new(SopMemoryConfig::default(), transport.clone(), emb).expect("store");
    store.ensure_collection().await.expect("ensure");

    let texts: Vec<String> = (0..300)
        .map(|idx| format!("langkah operasional gateway nomor {idx}"))
        .collect();
    let refs: Vec<&str> = texts.iter().map(String::as_str).collect();
    let mut ingest = make_ingest("doc_resume_h10", 1, Utc::now(), &refs);
    for chunk in &mut ingest.chunks {
        chunk.asset_ids = vec!["asset-all-300".to_string()];
        chunk.asset_captions = vec![String::new()];
    }
    store
        .upsert_ingest_result(&ingest, UpsertOptions::default())
        .await
        .expect("upsert 300 chunks");
    {
        let mut st = transport.state.lock().expect("lock");
        st.ops.clear();
        st.upsert_calls = 0;
        st.fail_on_upsert_after = Some(1);
    }
    let err = sop_memory_rag::SopVectorStore::reindex_approved_asset_caption(
        &store,
        "doc_resume_h10",
        NonZeroU32::new(1).expect("v1"),
        "asset-all-300",
        "Caption gateway TNS-12541",
    )
    .await
    .expect_err("midway upsert failure must surface");
    assert_eq!(err.code, SopMemoryErrorCode::QdrantUnavailable);
    let repaired_after_failure = transport
        .state
        .lock()
        .expect("lock")
        .points
        .values()
        .filter(|pt| {
            pt.payload
                .asset_captions
                .first()
                .is_some_and(|caption| caption == "Caption gateway TNS-12541")
        })
        .count();
    assert_eq!(
        repaired_after_failure, 64,
        "one bounded 64-point upsert batch must have been committed before failure"
    );

    transport.state.lock().expect("lock").fail_on_upsert_after = None;
    let retried = sop_memory_rag::SopVectorStore::reindex_approved_asset_caption(
        &store,
        "doc_resume_h10",
        NonZeroU32::new(1).expect("v1"),
        "asset-all-300",
        "Caption gateway TNS-12541",
    )
    .await
    .expect("retry reindex");
    assert_eq!(retried, 300 - 64);
    let repaired_total = transport
        .state
        .lock()
        .expect("lock")
        .points
        .values()
        .filter(|pt| {
            pt.payload
                .asset_captions
                .first()
                .is_some_and(|caption| caption == "Caption gateway TNS-12541")
        })
        .count();
    assert_eq!(repaired_total, 300);
}
