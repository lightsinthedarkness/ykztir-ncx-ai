use crate::error::{SopMemoryError, SopMemoryErrorCode};
use crate::models::SopMemoryConfig;
use crate::tokens::custom_stopwords;
use chrono::{DateTime, Utc};
use qdrant_client::qdrant::{
    condition::ConditionOneOf, payload_index_params::IndexParams, r#match::MatchValue,
    stemming_algorithm::StemmingParams, vector_output::Vector as OutputVector,
    vectors_config::Config as VectorsConfigOneOf, vectors_output::VectorsOptions, Condition,
    CountPointsBuilder, CreateCollectionBuilder, CreateFieldIndexCollectionBuilder,
    DeletePointsBuilder, Direction, Distance, FieldCondition, FieldType, Filter, Match,
    NamedVectors, OrderByBuilder, PayloadSchemaInfo, PayloadSchemaType, PointStruct, Query,
    QueryBatchPointsBuilder, QueryPoints, QueryPointsBuilder, Range, ScrollPointsBuilder,
    SetPayloadPointsBuilder, StopwordsSet, TextIndexParamsBuilder, TextQueryBuilder,
    TextScoringType, TokenizerType, UpsertPointsBuilder, Value, VectorParamsBuilder,
    VectorsConfigBuilder, VectorsOutput, VectorsSelector,
};
use qdrant_client::{Payload, Qdrant};
use serde::{Deserialize, Serialize};
use sop_core::{SopSegment, SourceType, UnicodeScalarSpan};
use std::collections::HashMap;
use std::num::NonZeroU32;
use std::time::Duration;
use uuid::Uuid;

pub const DENSE_VECTOR_NAME: &str = "dense";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PayloadIndexKind {
    Keyword,
    Integer,
    Bool,
    Datetime,
    TextBm25,
    /// Existing payload index with an unsupported or mismatched type/configuration.
    /// Never dropped so `ensure_collection()` always fails closed with `SCHEMA_MISMATCH`.
    Incompatible,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PayloadIndexSpec {
    pub field_name: &'static str,
    pub kind: PayloadIndexKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CollectionSchemaInfo {
    pub dense_dim: u64,
    pub is_cosine: bool,
    pub payload_indexes: HashMap<String, PayloadIndexKind>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChunkPayload {
    #[serde(default)]
    pub revision_seq: i64,
    pub chunk_id: String,
    pub chunk_index: usize,
    pub doc_id: String,
    pub source_filename: String,
    pub source_file_sha256: String,
    pub segment: SopSegment,
    pub source_type: SourceType,
    pub doc_version: NonZeroU32,
    pub is_active: bool,
    pub valid_from: DateTime<Utc>,
    pub valid_until: Option<DateTime<Utc>>,
    pub role_acl: Vec<String>,
    pub section_path: Vec<String>,
    pub section_heading: String,
    pub content: String,
    pub has_code_or_cli: bool,
    pub oversized_atomic_split: bool,
    pub asset_ids: Vec<String>,
    pub asset_captions: Vec<String>,
    pub content_sha256: String,
    pub lexical_text: String,
    pub strict_tokens: Vec<String>,
    pub ingest_run_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_span: Option<UnicodeScalarSpan>,
}

#[derive(Debug, Clone)]
pub struct StoredPoint {
    pub point_id: Uuid,
    pub dense_vector: Vec<f32>,
    pub payload: ChunkPayload,
}

/// Opaque pagination cursor for [`QdrantTransport::scroll_chunks_page`].
///
/// The token is transport-owned and must be passed back verbatim; callers never
/// inspect or construct its semantics.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScrollCursor(String);

impl ScrollCursor {
    pub fn from_token(token: impl Into<String>) -> Self {
        Self(token.into())
    }

    pub fn token(&self) -> &str {
        &self.0
    }
}

/// One bounded scroll page returned by [`QdrantTransport::scroll_chunks_page`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ScrollPage {
    pub points: Vec<ChunkPayload>,
    pub next_offset: Option<ScrollCursor>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PointFilter {
    pub doc_id: Option<String>,
    pub is_active: Option<bool>,
    pub doc_version_lt: Option<u32>,
    pub doc_version_eq: Option<u32>,
    pub doc_version_ne: Option<u32>,
    pub ingest_run_id_ne: Option<String>,
    pub role_acl_contains: Option<String>,
    pub segments_in: Option<Vec<SopSegment>>,
    pub source_type: Option<SourceType>,
    pub strict_tokens_any: Option<Vec<String>>,
    /// Exact `chunk_index` allow-list filter (`MatchValue::Integers`) for bounded adjacent-chunk reads.
    pub chunk_indices_in: Option<Vec<usize>>,
}

#[derive(Debug, Clone)]
pub struct PayloadUpdate {
    pub is_active: bool,
    pub valid_until: DateTime<Utc>,
}

#[derive(Debug, Clone)]
pub enum QueryLeg {
    Dense {
        vector: Vec<f32>,
        filter: PointFilter,
        limit: u64,
    },
    Bm25 {
        text: String,
        filter: PointFilter,
        limit: u64,
        return_dense_vector: bool,
    },
    StrictVector {
        vector: Vec<f32>,
        filter: PointFilter,
        limit: u64,
    },
}

#[derive(Debug, Clone)]
pub struct ScoredChunkHit {
    pub payload: ChunkPayload,
    pub score: f32,
    pub dense_vector: Option<Vec<f32>>,
}

#[async_trait::async_trait]
pub trait QdrantTransport: Send + Sync {
    async fn health_check(&self, collection: &str) -> Result<(), SopMemoryError>;
    async fn collection_schema(
        &self,
        collection: &str,
    ) -> Result<Option<CollectionSchemaInfo>, SopMemoryError>;
    async fn create_collection(
        &self,
        collection: &str,
        dense_dim: u64,
    ) -> Result<(), SopMemoryError>;
    async fn create_payload_index(
        &self,
        collection: &str,
        spec: PayloadIndexSpec,
    ) -> Result<(), SopMemoryError>;
    async fn max_doc_version(
        &self,
        collection: &str,
        doc_id: &str,
        active_only: bool,
    ) -> Result<Option<NonZeroU32>, SopMemoryError>;
    async fn upsert_points(
        &self,
        collection: &str,
        points: Vec<StoredPoint>,
    ) -> Result<(), SopMemoryError>;
    async fn count_points(
        &self,
        collection: &str,
        filter: &PointFilter,
    ) -> Result<u64, SopMemoryError>;
    async fn set_payload(
        &self,
        collection: &str,
        filter: &PointFilter,
        update: &PayloadUpdate,
    ) -> Result<(), SopMemoryError>;
    async fn delete_points(
        &self,
        collection: &str,
        filter: &PointFilter,
    ) -> Result<(), SopMemoryError>;
    async fn query_batch(
        &self,
        collection: &str,
        legs: Vec<QueryLeg>,
    ) -> Result<Vec<Vec<ScoredChunkHit>>, SopMemoryError>;

    /// Bounded payload scroll used by optional adjacent-chunk context expansion.
    /// Defaults to an empty result so lightweight test mocks need not implement scrolling.
    async fn scroll_chunks(
        &self,
        _collection: &str,
        _filter: &PointFilter,
        _limit: u32,
    ) -> Result<Vec<ChunkPayload>, SopMemoryError> {
        Ok(Vec::new())
    }

    /// H10b: Scroll ONE page of at most `page_limit` points matching `filter`, resuming from the
    /// opaque `offset` cursor. The default bridges legacy `scroll_chunks` fakes as a single page.
    async fn scroll_chunks_page(
        &self,
        collection: &str,
        filter: &PointFilter,
        page_limit: u32,
        _offset: Option<ScrollCursor>,
    ) -> Result<ScrollPage, SopMemoryError> {
        let points = self.scroll_chunks(collection, filter, page_limit).await?;
        Ok(ScrollPage {
            points,
            next_offset: None,
        })
    }
}

pub fn segment_as_keyword(seg: SopSegment) -> &'static str {
    match seg {
        SopSegment::Ebis => "EBIS",
        SopSegment::Retail => "RETAIL",
        SopSegment::Wibs => "WIBS",
        SopSegment::General => "GENERAL",
    }
}

pub fn source_type_as_keyword(st: SourceType) -> &'static str {
    match st {
        SourceType::Sop => "sop",
        SourceType::DomainPack => "domain_pack",
    }
}

fn match_keyword(field: &str, value: impl Into<String>) -> Condition {
    Condition {
        condition_one_of: Some(ConditionOneOf::Field(FieldCondition {
            key: field.to_string(),
            r#match: Some(Match {
                match_value: Some(MatchValue::Keyword(value.into())),
            }),
            ..Default::default()
        })),
    }
}

fn match_keywords(field: &str, values: Vec<String>) -> Condition {
    Condition {
        condition_one_of: Some(ConditionOneOf::Field(FieldCondition {
            key: field.to_string(),
            r#match: Some(Match {
                match_value: Some(MatchValue::Keywords(
                    qdrant_client::qdrant::RepeatedStrings { strings: values },
                )),
            }),
            ..Default::default()
        })),
    }
}

fn match_bool(field: &str, value: bool) -> Condition {
    Condition {
        condition_one_of: Some(ConditionOneOf::Field(FieldCondition {
            key: field.to_string(),
            r#match: Some(Match {
                match_value: Some(MatchValue::Boolean(value)),
            }),
            ..Default::default()
        })),
    }
}

fn match_integer(field: &str, value: u32) -> Condition {
    Condition {
        condition_one_of: Some(ConditionOneOf::Field(FieldCondition {
            key: field.to_string(),
            r#match: Some(Match {
                match_value: Some(MatchValue::Integer(i64::from(value))),
            }),
            ..Default::default()
        })),
    }
}

fn range_lt(field: &str, upper_exclusive: u32) -> Condition {
    Condition {
        condition_one_of: Some(ConditionOneOf::Field(FieldCondition {
            key: field.to_string(),
            range: Some(Range {
                lt: Some(f64::from(upper_exclusive)),
                ..Default::default()
            }),
            ..Default::default()
        })),
    }
}

fn match_integers(field: &str, values: &[usize]) -> Condition {
    let integers: Vec<i64> = values
        .iter()
        .map(|&v| i64::try_from(v).unwrap_or(i64::MAX))
        .collect();
    Condition {
        condition_one_of: Some(ConditionOneOf::Field(FieldCondition {
            key: field.to_string(),
            r#match: Some(Match {
                match_value: Some(MatchValue::Integers(
                    qdrant_client::qdrant::RepeatedIntegers { integers },
                )),
            }),
            ..Default::default()
        })),
    }
}

pub fn build_qdrant_filter(filter: &PointFilter) -> Filter {
    let mut must = Vec::new();
    let mut must_not = Vec::new();

    if let Some(doc_id) = &filter.doc_id {
        must.push(match_keyword("doc_id", doc_id.clone()));
    }
    if let Some(is_active) = filter.is_active {
        must.push(match_bool("is_active", is_active));
    }
    if let Some(lt) = filter.doc_version_lt {
        must.push(range_lt("doc_version", lt));
    }
    if let Some(eq) = filter.doc_version_eq {
        must.push(match_integer("doc_version", eq));
    }
    if let Some(ne) = filter.doc_version_ne {
        must_not.push(match_integer("doc_version", ne));
    }
    if let Some(run_id_ne) = &filter.ingest_run_id_ne {
        must_not.push(match_keyword("ingest_run_id", run_id_ne.clone()));
    }
    if let Some(role) = &filter.role_acl_contains {
        must.push(match_keyword("role_acl", role.clone()));
    }
    if let Some(segs) = &filter.segments_in {
        let vals: Vec<String> = segs
            .iter()
            .map(|s| segment_as_keyword(*s).to_string())
            .collect();
        must.push(match_keywords("segment", vals));
    }
    if let Some(st) = filter.source_type {
        must.push(match_keyword("source_type", source_type_as_keyword(st)));
    }
    if let Some(tokens) = &filter.strict_tokens_any {
        must.push(match_keywords("strict_tokens", tokens.clone()));
    }
    if let Some(indices) = &filter.chunk_indices_in {
        if !indices.is_empty() {
            must.push(match_integers("chunk_index", indices));
        }
    }

    Filter {
        must,
        must_not,
        ..Default::default()
    }
}

pub fn build_qdrant_query_leg(collection: &str, leg: QueryLeg) -> QueryPoints {
    match leg {
        QueryLeg::Dense {
            vector,
            filter,
            limit,
        }
        | QueryLeg::StrictVector {
            vector,
            filter,
            limit,
        } => QueryPointsBuilder::new(collection)
            .query(Query::new_nearest(vector))
            .using(DENSE_VECTOR_NAME)
            .filter(build_qdrant_filter(&filter))
            .with_payload(true)
            .limit(limit)
            .build(),
        QueryLeg::Bm25 {
            text,
            filter,
            limit,
            return_dense_vector,
        } => {
            let builder = QueryPointsBuilder::new(collection)
                .query(Query::new_text(TextQueryBuilder::new(text).build()))
                .using("lexical_text")
                .filter(build_qdrant_filter(&filter))
                .with_payload(true)
                .limit(limit);
            if return_dense_vector {
                builder
                    .with_vectors(VectorsSelector {
                        names: vec![DENSE_VECTOR_NAME.to_string()],
                    })
                    .build()
            } else {
                builder.build()
            }
        }
    }
}

pub fn chunk_payload_to_qdrant(payload: &ChunkPayload) -> Result<Payload, SopMemoryError> {
    let val = serde_json::to_value(payload).map_err(|e| {
        SopMemoryError::new(
            SopMemoryErrorCode::InvalidChunk,
            format!("failed to serialize chunk payload: {e}"),
        )
    })?;
    Payload::try_from(val).map_err(|e| {
        SopMemoryError::new(
            SopMemoryErrorCode::InvalidChunk,
            format!("failed to convert payload for Qdrant: {e:?}"),
        )
    })
}

pub fn qdrant_to_chunk_payload(
    map: HashMap<String, Value>,
) -> Result<ChunkPayload, SopMemoryError> {
    let json_map: serde_json::Map<String, serde_json::Value> = map
        .into_iter()
        .map(|(k, v)| (k, serde_json::Value::from(v)))
        .collect();
    serde_json::from_value(serde_json::Value::Object(json_map)).map_err(|e| {
        SopMemoryError::new(
            SopMemoryErrorCode::SchemaMismatch,
            format!("failed to decode chunk payload from Qdrant: {e}"),
        )
    })
}

pub fn extract_named_dense_vector(vectors: Option<VectorsOutput>) -> Option<Vec<f32>> {
    let opts = vectors?.vectors_options?;
    let vec_out = match opts {
        VectorsOptions::Vectors(mut named) => named.vectors.remove(DENSE_VECTOR_NAME)?,
        VectorsOptions::Vector(single) => single,
    };
    match vec_out.into_vector() {
        OutputVector::Dense(dense) => Some(dense.data),
        _ => None,
    }
}

fn classify_payload_schema(info: &PayloadSchemaInfo) -> PayloadIndexKind {
    let Ok(dt) = PayloadSchemaType::try_from(info.data_type) else {
        return PayloadIndexKind::Incompatible;
    };
    match dt {
        PayloadSchemaType::Keyword => PayloadIndexKind::Keyword,
        PayloadSchemaType::Integer => PayloadIndexKind::Integer,
        PayloadSchemaType::Bool => PayloadIndexKind::Bool,
        PayloadSchemaType::Datetime => PayloadIndexKind::Datetime,
        PayloadSchemaType::Text => {
            let is_valid_bm25 = info
                .params
                .as_ref()
                .and_then(|p| p.index_params.as_ref())
                .map(|ip| match ip {
                    IndexParams::TextIndexParams(t) => {
                        let tok_ok = TokenizerType::try_from(t.tokenizer).ok()
                            == Some(TokenizerType::Multilingual);
                        let lower_ok = t.lowercase == Some(true);
                        let stemmer_disabled = !matches!(
                            t.stemmer.as_ref().and_then(|s| s.stemming_params.as_ref()),
                            Some(StemmingParams::Snowball(_))
                        );
                        let bm25_ok = t
                            .scoring
                            .and_then(|s| TextScoringType::try_from(s.r#type).ok())
                            == Some(TextScoringType::Bm25);
                        tok_ok && lower_ok && stemmer_disabled && bm25_ok
                    }
                    _ => false,
                })
                .unwrap_or(false);
            if is_valid_bm25 {
                PayloadIndexKind::TextBm25
            } else {
                PayloadIndexKind::Incompatible
            }
        }
        _ => PayloadIndexKind::Incompatible,
    }
}

pub struct QdrantGrpcTransport {
    client: Qdrant,
    query_timeout: Duration,
}

impl QdrantGrpcTransport {
    pub fn connect(config: &SopMemoryConfig) -> Result<Self, SopMemoryError> {
        config.validate()?;
        let base_timeout_ms = config.ingest_batch_timeout_ms.max(config.query_timeout_ms);
        let mut builder =
            Qdrant::from_url(&config.qdrant_url).timeout(Duration::from_millis(base_timeout_ms));
        if let Some(key) = &config.api_key {
            builder = builder.api_key(key.clone());
        }
        let client = builder.build().map_err(|e| {
            SopMemoryError::new(
                SopMemoryErrorCode::QdrantUnavailable,
                format!("failed to initialize Qdrant gRPC client: {e}"),
            )
        })?;
        Ok(Self {
            client,
            query_timeout: Duration::from_millis(config.query_timeout_ms),
        })
    }
}

#[async_trait::async_trait]
impl QdrantTransport for QdrantGrpcTransport {
    async fn health_check(&self, collection: &str) -> Result<(), SopMemoryError> {
        let exists = tokio::time::timeout(
            self.query_timeout,
            self.client.collection_exists(collection),
        )
        .await
        .map_err(|_| {
            SopMemoryError::new(
                SopMemoryErrorCode::QdrantUnavailable,
                "Qdrant health check timed out",
            )
        })?
        .map_err(|e| {
            SopMemoryError::new(
                SopMemoryErrorCode::QdrantUnavailable,
                format!("Qdrant health check failed: {e}"),
            )
        })?;
        if !exists {
            return Err(SopMemoryError::new(
                SopMemoryErrorCode::SchemaMismatch,
                format!("Qdrant collection '{collection}' does not exist"),
            ));
        }
        Ok(())
    }

    async fn collection_schema(
        &self,
        collection: &str,
    ) -> Result<Option<CollectionSchemaInfo>, SopMemoryError> {
        let exists = self
            .client
            .collection_exists(collection)
            .await
            .map_err(|e| {
                SopMemoryError::new(
                    SopMemoryErrorCode::QdrantUnavailable,
                    format!("Qdrant collection_exists failed: {e}"),
                )
            })?;
        if !exists {
            return Ok(None);
        }

        let info = self.client.collection_info(collection).await.map_err(|e| {
            SopMemoryError::new(
                SopMemoryErrorCode::QdrantUnavailable,
                format!("Qdrant collection_info failed: {e}"),
            )
        })?;
        let Some(ci) = info.result else {
            return Ok(None);
        };

        let (dense_dim, is_cosine) = ci
            .config
            .as_ref()
            .and_then(|c| c.params.as_ref())
            .and_then(|p| p.vectors_config.as_ref())
            .and_then(|vc| vc.config.as_ref())
            .and_then(|cfg| match cfg {
                VectorsConfigOneOf::ParamsMap(map) => map.map.get(DENSE_VECTOR_NAME),
                VectorsConfigOneOf::Params(_) => None,
            })
            .map(|vp| {
                let dist = Distance::try_from(vp.distance).ok() == Some(Distance::Cosine);
                (vp.size, dist)
            })
            .unwrap_or((0, false));

        let mut payload_indexes = HashMap::new();
        for (field, schema_info) in &ci.payload_schema {
            payload_indexes.insert(field.clone(), classify_payload_schema(schema_info));
        }

        Ok(Some(CollectionSchemaInfo {
            dense_dim,
            is_cosine,
            payload_indexes,
        }))
    }

    async fn create_collection(
        &self,
        collection: &str,
        dense_dim: u64,
    ) -> Result<(), SopMemoryError> {
        let mut vectors = VectorsConfigBuilder::default();
        vectors.add_named_vector_params(
            DENSE_VECTOR_NAME,
            VectorParamsBuilder::new(dense_dim, Distance::Cosine),
        );
        self.client
            .create_collection(CreateCollectionBuilder::new(collection).vectors_config(vectors))
            .await
            .map_err(|e| {
                SopMemoryError::new(
                    SopMemoryErrorCode::QdrantUnavailable,
                    format!("Qdrant create_collection failed: {e}"),
                )
            })?;
        Ok(())
    }

    async fn create_payload_index(
        &self,
        collection: &str,
        spec: PayloadIndexSpec,
    ) -> Result<(), SopMemoryError> {
        let builder = match spec.kind {
            PayloadIndexKind::Keyword => CreateFieldIndexCollectionBuilder::new(
                collection,
                spec.field_name,
                FieldType::Keyword,
            ),
            PayloadIndexKind::Integer => CreateFieldIndexCollectionBuilder::new(
                collection,
                spec.field_name,
                FieldType::Integer,
            ),
            PayloadIndexKind::Bool => {
                CreateFieldIndexCollectionBuilder::new(collection, spec.field_name, FieldType::Bool)
            }
            PayloadIndexKind::Datetime => CreateFieldIndexCollectionBuilder::new(
                collection,
                spec.field_name,
                FieldType::Datetime,
            ),
            PayloadIndexKind::TextBm25 => {
                let sw = StopwordsSet {
                    languages: vec![],
                    custom: custom_stopwords()
                        .iter()
                        .map(|s| (*s).to_string())
                        .collect(),
                };
                CreateFieldIndexCollectionBuilder::new(collection, spec.field_name, FieldType::Text)
                    .field_index_params(
                        TextIndexParamsBuilder::new(TokenizerType::Multilingual)
                            .lowercase(true)
                            .stopwords(sw)
                            .disabled_stemmer()
                            .bm25_scoring()
                            .build(),
                    )
            }
            PayloadIndexKind::Incompatible => {
                return Err(SopMemoryError::new(
                    SopMemoryErrorCode::InvalidArgument,
                    format!(
                        "cannot create incompatible payload index for '{}'",
                        spec.field_name
                    ),
                ));
            }
        };
        self.client
            .create_field_index(builder.wait(true))
            .await
            .map_err(|e| {
                SopMemoryError::new(
                    SopMemoryErrorCode::QdrantUnavailable,
                    format!(
                        "Qdrant create_field_index('{}') failed: {e}",
                        spec.field_name
                    ),
                )
            })?;
        Ok(())
    }

    async fn max_doc_version(
        &self,
        collection: &str,
        doc_id: &str,
        active_only: bool,
    ) -> Result<Option<NonZeroU32>, SopMemoryError> {
        let filter = PointFilter {
            doc_id: Some(doc_id.to_string()),
            is_active: if active_only { Some(true) } else { None },
            ..Default::default()
        };
        let resp = self
            .client
            .scroll(
                ScrollPointsBuilder::new(collection)
                    .filter(build_qdrant_filter(&filter))
                    .order_by(OrderByBuilder::new("doc_version").direction(Direction::Desc.into()))
                    .limit(1u32)
                    .with_payload(true),
            )
            .await
            .map_err(|e| {
                SopMemoryError::new(
                    SopMemoryErrorCode::QdrantUnavailable,
                    format!("Qdrant scroll max_doc_version failed: {e}"),
                )
            })?;

        let Some(point) = resp.result.into_iter().next() else {
            return Ok(None);
        };
        let ver_i64 = point
            .payload
            .get("doc_version")
            .and_then(|v| v.as_integer())
            .ok_or_else(|| {
                SopMemoryError::new(
                    SopMemoryErrorCode::SchemaMismatch,
                    "stored point missing integer doc_version field",
                )
            })?;
        let ver_u32 = u32::try_from(ver_i64).map_err(|_| {
            SopMemoryError::new(
                SopMemoryErrorCode::SchemaMismatch,
                "stored doc_version out of u32 bounds",
            )
        })?;
        let nz = NonZeroU32::new(ver_u32).ok_or_else(|| {
            SopMemoryError::new(
                SopMemoryErrorCode::SchemaMismatch,
                "stored doc_version must be >= 1",
            )
        })?;
        Ok(Some(nz))
    }

    async fn upsert_points(
        &self,
        collection: &str,
        points: Vec<StoredPoint>,
    ) -> Result<(), SopMemoryError> {
        let mut qpoints = Vec::with_capacity(points.len());
        for pt in points {
            let payload = chunk_payload_to_qdrant(&pt.payload)?;
            qpoints.push(PointStruct::new(
                pt.point_id.to_string(),
                NamedVectors::default().add_vector(DENSE_VECTOR_NAME, pt.dense_vector),
                payload,
            ));
        }
        self.client
            .upsert_points(UpsertPointsBuilder::new(collection, qpoints).wait(true))
            .await
            .map_err(|e| {
                SopMemoryError::new(
                    SopMemoryErrorCode::QdrantUnavailable,
                    format!("Qdrant upsert_points failed: {e}"),
                )
            })?;
        Ok(())
    }

    async fn count_points(
        &self,
        collection: &str,
        filter: &PointFilter,
    ) -> Result<u64, SopMemoryError> {
        let resp = self
            .client
            .count(
                CountPointsBuilder::new(collection)
                    .filter(build_qdrant_filter(filter))
                    .exact(true),
            )
            .await
            .map_err(|e| {
                SopMemoryError::new(
                    SopMemoryErrorCode::QdrantUnavailable,
                    format!("Qdrant count_points failed: {e}"),
                )
            })?;
        Ok(resp.result.map(|r| r.count).unwrap_or(0))
    }

    async fn set_payload(
        &self,
        collection: &str,
        filter: &PointFilter,
        update: &PayloadUpdate,
    ) -> Result<(), SopMemoryError> {
        let payload = Payload::try_from(serde_json::json!({
            "is_active": update.is_active,
            "valid_until": update.valid_until.to_rfc3339(),
        }))
        .map_err(|e| {
            SopMemoryError::new(
                SopMemoryErrorCode::InvalidArgument,
                format!("failed to build set_payload body: {e:?}"),
            )
        })?;
        self.client
            .set_payload(
                SetPayloadPointsBuilder::new(collection, payload)
                    .points_selector(build_qdrant_filter(filter))
                    .wait(true),
            )
            .await
            .map_err(|e| {
                SopMemoryError::new(
                    SopMemoryErrorCode::QdrantUnavailable,
                    format!("Qdrant set_payload failed: {e}"),
                )
            })?;
        Ok(())
    }

    async fn delete_points(
        &self,
        collection: &str,
        filter: &PointFilter,
    ) -> Result<(), SopMemoryError> {
        self.client
            .delete_points(
                DeletePointsBuilder::new(collection)
                    .points(build_qdrant_filter(filter))
                    .wait(true),
            )
            .await
            .map_err(|e| {
                SopMemoryError::new(
                    SopMemoryErrorCode::QdrantUnavailable,
                    format!("Qdrant delete_points failed: {e}"),
                )
            })?;
        Ok(())
    }

    async fn query_batch(
        &self,
        collection: &str,
        legs: Vec<QueryLeg>,
    ) -> Result<Vec<Vec<ScoredChunkHit>>, SopMemoryError> {
        let q_legs: Vec<QueryPoints> = legs
            .into_iter()
            .map(|leg| build_qdrant_query_leg(collection, leg))
            .collect();
        let resp = tokio::time::timeout(
            self.query_timeout,
            self.client
                .query_batch(QueryBatchPointsBuilder::new(collection, q_legs)),
        )
        .await
        .map_err(|_| {
            SopMemoryError::new(
                SopMemoryErrorCode::QdrantUnavailable,
                "Qdrant query_batch timed out",
            )
        })?
        .map_err(|e| {
            SopMemoryError::new(
                SopMemoryErrorCode::QdrantUnavailable,
                format!("Qdrant query_batch failed: {e}"),
            )
        })?;

        let mut out = Vec::with_capacity(resp.result.len());
        for batch in resp.result {
            let mut hits = Vec::with_capacity(batch.result.len());
            for pt in batch.result {
                let dense_vector = extract_named_dense_vector(pt.vectors);
                let payload = qdrant_to_chunk_payload(pt.payload)?;
                hits.push(ScoredChunkHit {
                    payload,
                    score: pt.score,
                    dense_vector,
                });
            }
            out.push(hits);
        }
        Ok(out)
    }

    async fn scroll_chunks(
        &self,
        collection: &str,
        filter: &PointFilter,
        limit: u32,
    ) -> Result<Vec<ChunkPayload>, SopMemoryError> {
        if limit == 0 {
            return Ok(Vec::new());
        }
        let target = usize::try_from(limit).unwrap_or(usize::MAX);
        let qdrant_filter = build_qdrant_filter(filter);
        let mut out = Vec::new();
        let mut next_offset: Option<qdrant_client::qdrant::PointId> = None;

        while out.len() < target {
            let remaining = target - out.len();
            let page_limit = u32::try_from(remaining.min(128)).unwrap_or(128);
            let mut builder = ScrollPointsBuilder::new(collection)
                .filter(qdrant_filter.clone())
                .limit(page_limit)
                .with_payload(true);
            if let Some(offset) = next_offset.take() {
                builder = builder.offset(offset);
            }
            let resp = tokio::time::timeout(self.query_timeout, self.client.scroll(builder))
                .await
                .map_err(|_| {
                    SopMemoryError::new(
                        SopMemoryErrorCode::QdrantUnavailable,
                        "Qdrant scroll_chunks timed out",
                    )
                })?
                .map_err(|e| {
                    SopMemoryError::new(
                        SopMemoryErrorCode::QdrantUnavailable,
                        format!("Qdrant scroll_chunks failed: {e}"),
                    )
                })?;
            if resp.result.is_empty() {
                break;
            }
            for pt in resp.result {
                out.push(qdrant_to_chunk_payload(pt.payload)?);
                if out.len() >= target {
                    break;
                }
            }
            next_offset = resp.next_page_offset;
            if next_offset.is_none() {
                break;
            }
        }
        Ok(out)
    }

    async fn scroll_chunks_page(
        &self,
        collection: &str,
        filter: &PointFilter,
        page_limit: u32,
        offset: Option<ScrollCursor>,
    ) -> Result<ScrollPage, SopMemoryError> {
        if page_limit == 0 {
            return Ok(ScrollPage::default());
        }
        let mut builder = ScrollPointsBuilder::new(collection)
            .filter(build_qdrant_filter(filter))
            .limit(page_limit)
            .with_payload(true);
        if let Some(cursor) = offset {
            let point_id = point_id_from_scroll_cursor(&cursor).ok_or_else(|| {
                SopMemoryError::new(
                    SopMemoryErrorCode::InvalidArgument,
                    "invalid opaque scroll cursor token",
                )
            })?;
            builder = builder.offset(point_id);
        }
        let resp = tokio::time::timeout(self.query_timeout, self.client.scroll(builder))
            .await
            .map_err(|_| {
                SopMemoryError::new(
                    SopMemoryErrorCode::QdrantUnavailable,
                    "Qdrant scroll_chunks_page timed out",
                )
            })?
            .map_err(|e| {
                SopMemoryError::new(
                    SopMemoryErrorCode::QdrantUnavailable,
                    format!("Qdrant scroll_chunks_page failed: {e}"),
                )
            })?;
        let mut points = Vec::with_capacity(resp.result.len());
        for pt in resp.result {
            points.push(qdrant_to_chunk_payload(pt.payload)?);
        }
        let next_offset = resp.next_page_offset.and_then(scroll_cursor_from_point_id);
        Ok(ScrollPage {
            points,
            next_offset,
        })
    }
}

fn scroll_cursor_from_point_id(point_id: qdrant_client::qdrant::PointId) -> Option<ScrollCursor> {
    use qdrant_client::qdrant::point_id::PointIdOptions;
    let token = match point_id.point_id_options? {
        PointIdOptions::Uuid(value) => format!("uuid:{value}"),
        PointIdOptions::Num(value) => format!("num:{value}"),
    };
    Some(ScrollCursor::from_token(token))
}

fn point_id_from_scroll_cursor(cursor: &ScrollCursor) -> Option<qdrant_client::qdrant::PointId> {
    use qdrant_client::qdrant::point_id::PointIdOptions;
    use qdrant_client::qdrant::PointId;
    let token = cursor.token();
    if let Some(rest) = token.strip_prefix("uuid:") {
        if rest.is_empty() {
            return None;
        }
        return Some(PointId {
            point_id_options: Some(PointIdOptions::Uuid(rest.to_string())),
        });
    }
    if let Some(rest) = token.strip_prefix("num:") {
        return rest.parse::<u64>().ok().map(|value| PointId {
            point_id_options: Some(PointIdOptions::Num(value)),
        });
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use qdrant_client::qdrant::{DenseVector, NamedVectorsOutput, VectorOutput};

    #[test]
    fn empty_scroll_point_id_ends_pagination() {
        assert!(scroll_cursor_from_point_id(Default::default()).is_none());
    }

    fn sample_payload() -> ChunkPayload {
        ChunkPayload {
            revision_seq: 0,
            chunk_id: "doc:v1:0".to_string(),
            chunk_index: 0,
            doc_id: "ebis_sop_a1b2c3".to_string(),
            source_filename: "sop.docx".to_string(),
            source_file_sha256: "f00d".to_string(),
            segment: SopSegment::Ebis,
            source_type: SourceType::Sop,
            doc_version: NonZeroU32::new(1).expect("nz"),
            is_active: true,
            valid_from: Utc::now(),
            valid_until: None,
            role_acl: vec!["user_kantor".to_string(), "admin_sop".to_string()],
            section_path: vec!["BAB 1".to_string()],
            section_heading: "BAB 1".to_string(),
            content: "ORA-01017 troubleshooting".to_string(),
            has_code_or_cli: true,
            oversized_atomic_split: false,
            asset_ids: vec![],
            asset_captions: vec![],
            content_sha256: "beef".to_string(),
            lexical_text: "BAB 1\nORA-01017 troubleshooting".to_string(),
            strict_tokens: vec!["ora-01017".to_string()],
            ingest_run_id: "run-1".to_string(),
            source_span: None,
        }
    }

    #[test]
    fn chunk_payload_qdrant_roundtrip_preserves_all_fields() {
        let orig = sample_payload();
        let qp = chunk_payload_to_qdrant(&orig).expect("to qdrant");
        let back = qdrant_to_chunk_payload(qp.into()).expect("from qdrant");
        assert_eq!(back, orig);
    }

    #[test]
    fn chunk_payload_deserializes_legacy_payload_without_source_span() {
        let mut val = serde_json::to_value(sample_payload()).expect("serialize");
        if let Some(obj) = val.as_object_mut() {
            obj.remove("source_span");
        }
        let decoded: ChunkPayload =
            serde_json::from_value(val).expect("legacy payload without source_span must decode");
        assert_eq!(decoded.source_span, None);
    }

    #[test]
    fn extract_named_dense_vector_reads_named_and_single_outputs() {
        let mut map = HashMap::new();
        map.insert(
            DENSE_VECTOR_NAME.to_string(),
            VectorOutput {
                vector: Some(OutputVector::Dense(DenseVector {
                    data: vec![0.25, 0.75],
                })),
                ..Default::default()
            },
        );
        let named = VectorsOutput {
            vectors_options: Some(VectorsOptions::Vectors(NamedVectorsOutput { vectors: map })),
        };
        assert_eq!(
            extract_named_dense_vector(Some(named)),
            Some(vec![0.25, 0.75])
        );

        let single = VectorsOutput {
            vectors_options: Some(VectorsOptions::Vector(VectorOutput {
                vector: Some(OutputVector::Dense(DenseVector { data: vec![1.0] })),
                ..Default::default()
            })),
        };
        assert_eq!(extract_named_dense_vector(Some(single)), Some(vec![1.0]));
        assert_eq!(extract_named_dense_vector(None), None);
    }

    #[test]
    fn build_qdrant_filter_and_query_legs_wire_all_security_conditions() {
        let filter = PointFilter {
            doc_id: Some("d1".to_string()),
            is_active: Some(true),
            doc_version_lt: Some(3),
            doc_version_eq: None,
            doc_version_ne: Some(2),
            ingest_run_id_ne: Some("r1".to_string()),
            role_acl_contains: Some("user_kantor".to_string()),
            segments_in: Some(vec![SopSegment::Ebis, SopSegment::General]),
            source_type: Some(SourceType::Sop),
            strict_tokens_any: Some(vec!["ora-01017".to_string()]),
            chunk_indices_in: Some(vec![3, 29]),
        };
        let qf = build_qdrant_filter(&filter);
        assert_eq!(qf.must.len(), 8);
        assert_eq!(qf.must_not.len(), 2);

        let bm25 = build_qdrant_query_leg(
            "sop_chunks_v1",
            QueryLeg::Bm25 {
                text: "ora-01017".to_string(),
                filter: filter.clone(),
                limit: 20,
                return_dense_vector: true,
            },
        );
        assert_eq!(bm25.using.as_deref(), Some("lexical_text"));
        assert!(bm25.with_vectors.is_some());

        let strict = build_qdrant_query_leg(
            "sop_chunks_v1",
            QueryLeg::StrictVector {
                vector: vec![0.1; 4],
                filter: filter.clone(),
                limit: 20,
            },
        );
        assert_eq!(strict.using.as_deref(), Some(DENSE_VECTOR_NAME));
        assert!(strict.query.is_some());

        let dense = build_qdrant_query_leg(
            "sop_chunks_v1",
            QueryLeg::Dense {
                vector: vec![0.2; 4],
                filter: PointFilter {
                    doc_version_eq: Some(2),
                    ..filter.clone()
                },
                limit: 10,
            },
        );
        assert_eq!(dense.using.as_deref(), Some(DENSE_VECTOR_NAME));
        assert_eq!(dense.limit, Some(10));

        let bm25_no_vec = build_qdrant_query_leg(
            "sop_chunks_v1",
            QueryLeg::Bm25 {
                text: "siebel".to_string(),
                filter,
                limit: 5,
                return_dense_vector: false,
            },
        );
        assert!(bm25_no_vec.with_vectors.is_none());
    }

    #[test]
    fn classify_payload_schema_keywords_errors_and_connect_work() {
        use qdrant_client::qdrant::PayloadIndexParams;

        assert_eq!(segment_as_keyword(SopSegment::Retail), "RETAIL");
        assert_eq!(segment_as_keyword(SopSegment::Wibs), "WIBS");
        assert_eq!(
            source_type_as_keyword(SourceType::DomainPack),
            "domain_pack"
        );

        let kw = PayloadSchemaInfo {
            data_type: PayloadSchemaType::Keyword as i32,
            ..Default::default()
        };
        assert_eq!(classify_payload_schema(&kw), PayloadIndexKind::Keyword);

        let int_s = PayloadSchemaInfo {
            data_type: PayloadSchemaType::Integer as i32,
            ..Default::default()
        };
        assert_eq!(classify_payload_schema(&int_s), PayloadIndexKind::Integer);

        let bool_s = PayloadSchemaInfo {
            data_type: PayloadSchemaType::Bool as i32,
            ..Default::default()
        };
        assert_eq!(classify_payload_schema(&bool_s), PayloadIndexKind::Bool);

        let dt_s = PayloadSchemaInfo {
            data_type: PayloadSchemaType::Datetime as i32,
            ..Default::default()
        };
        assert_eq!(classify_payload_schema(&dt_s), PayloadIndexKind::Datetime);

        let bm25_s = PayloadSchemaInfo {
            data_type: PayloadSchemaType::Text as i32,
            params: Some(PayloadIndexParams {
                index_params: Some(IndexParams::TextIndexParams(
                    TextIndexParamsBuilder::new(TokenizerType::Multilingual)
                        .lowercase(true)
                        .disabled_stemmer()
                        .bm25_scoring()
                        .build(),
                )),
            }),
            ..Default::default()
        };
        assert_eq!(classify_payload_schema(&bm25_s), PayloadIndexKind::TextBm25);

        // Plain text without BM25, wrong tokenizer, lowercase=false, Snowball stemmer, or Float -> Incompatible
        let plain_text_s = PayloadSchemaInfo {
            data_type: PayloadSchemaType::Text as i32,
            params: Some(PayloadIndexParams {
                index_params: Some(IndexParams::TextIndexParams(
                    TextIndexParamsBuilder::new(TokenizerType::Multilingual)
                        .lowercase(true)
                        .build(),
                )),
            }),
            ..Default::default()
        };
        assert_eq!(
            classify_payload_schema(&plain_text_s),
            PayloadIndexKind::Incompatible
        );

        let wrong_tok_s = PayloadSchemaInfo {
            data_type: PayloadSchemaType::Text as i32,
            params: Some(PayloadIndexParams {
                index_params: Some(IndexParams::TextIndexParams(
                    TextIndexParamsBuilder::new(TokenizerType::Whitespace)
                        .lowercase(true)
                        .bm25_scoring()
                        .build(),
                )),
            }),
            ..Default::default()
        };
        assert_eq!(
            classify_payload_schema(&wrong_tok_s),
            PayloadIndexKind::Incompatible
        );

        let no_lower_s = PayloadSchemaInfo {
            data_type: PayloadSchemaType::Text as i32,
            params: Some(PayloadIndexParams {
                index_params: Some(IndexParams::TextIndexParams(
                    TextIndexParamsBuilder::new(TokenizerType::Multilingual)
                        .lowercase(false)
                        .bm25_scoring()
                        .build(),
                )),
            }),
            ..Default::default()
        };
        assert_eq!(
            classify_payload_schema(&no_lower_s),
            PayloadIndexKind::Incompatible
        );

        let unknown_s = PayloadSchemaInfo {
            data_type: PayloadSchemaType::Float as i32,
            ..Default::default()
        };
        assert_eq!(
            classify_payload_schema(&unknown_s),
            PayloadIndexKind::Incompatible
        );

        // Invalid payload map returns SchemaMismatch
        let bad = qdrant_to_chunk_payload(HashMap::new()).expect_err("empty map must fail");
        assert_eq!(bad.code, SopMemoryErrorCode::SchemaMismatch);

        // QdrantGrpcTransport::connect validates config and builds lazy client (no network I/O)
        let bad_cfg = SopMemoryConfig {
            qdrant_url: "".to_string(),
            ..SopMemoryConfig::default()
        };
        assert_eq!(
            QdrantGrpcTransport::connect(&bad_cfg)
                .err()
                .expect("empty url")
                .code,
            SopMemoryErrorCode::InvalidArgument
        );
        let ok_cfg = SopMemoryConfig {
            api_key: Some("dummy-local-key".to_string()),
            ..SopMemoryConfig::default()
        };
        assert!(QdrantGrpcTransport::connect(&ok_cfg).is_ok());
    }

    #[test]
    fn classify_payload_schema_rejects_unknown_data_type_and_non_text_params() {
        use qdrant_client::qdrant::{KeywordIndexParams, PayloadIndexParams, SnowballParams};

        let invalid_enum = PayloadSchemaInfo {
            data_type: 9999,
            ..Default::default()
        };
        assert_eq!(
            classify_payload_schema(&invalid_enum),
            PayloadIndexKind::Incompatible
        );

        let wrong_params = PayloadSchemaInfo {
            data_type: PayloadSchemaType::Text as i32,
            params: Some(PayloadIndexParams {
                index_params: Some(IndexParams::KeywordIndexParams(
                    KeywordIndexParams::default(),
                )),
            }),
            ..Default::default()
        };
        assert_eq!(
            classify_payload_schema(&wrong_params),
            PayloadIndexKind::Incompatible
        );

        let snowball_s = PayloadSchemaInfo {
            data_type: PayloadSchemaType::Text as i32,
            params: Some(PayloadIndexParams {
                index_params: Some(IndexParams::TextIndexParams(
                    TextIndexParamsBuilder::new(TokenizerType::Multilingual)
                        .lowercase(true)
                        .stemmer(StemmingParams::Snowball(SnowballParams {
                            language: "english".to_string(),
                        }))
                        .bm25_scoring()
                        .build(),
                )),
            }),
            ..Default::default()
        };
        assert_eq!(
            classify_payload_schema(&snowball_s),
            PayloadIndexKind::Incompatible
        );

        // Missing named dense vector returns None
        let empty_named = VectorsOutput {
            vectors_options: Some(VectorsOptions::Vectors(NamedVectorsOutput {
                vectors: HashMap::new(),
            })),
        };
        assert_eq!(extract_named_dense_vector(Some(empty_named)), None);
    }

    #[tokio::test]
    async fn qdrant_grpc_transport_methods_fail_closed_when_server_unreachable() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind ephemeral port");
        let port = listener.local_addr().expect("local addr").port();
        drop(listener);

        let cfg = SopMemoryConfig {
            qdrant_url: format!("http://127.0.0.1:{port}"),
            query_timeout_ms: 500,
            ingest_batch_timeout_ms: 500,
            ..SopMemoryConfig::default()
        };
        let transport = QdrantGrpcTransport::connect(&cfg).expect("lazy connect");
        let filter = PointFilter {
            doc_id: Some("doc-1".to_string()),
            is_active: Some(true),
            ..Default::default()
        };

        assert_eq!(
            transport
                .health_check("sop_chunks_v1")
                .await
                .unwrap_err()
                .code,
            SopMemoryErrorCode::QdrantUnavailable
        );
        assert_eq!(
            transport
                .collection_schema("sop_chunks_v1")
                .await
                .unwrap_err()
                .code,
            SopMemoryErrorCode::QdrantUnavailable
        );
        assert_eq!(
            transport
                .create_collection("sop_chunks_v1", 1024)
                .await
                .unwrap_err()
                .code,
            SopMemoryErrorCode::QdrantUnavailable
        );

        // Incompatible index fails immediately with InvalidArgument before network I/O
        assert_eq!(
            transport
                .create_payload_index(
                    "sop_chunks_v1",
                    PayloadIndexSpec {
                        field_name: "bad_field",
                        kind: PayloadIndexKind::Incompatible,
                    },
                )
                .await
                .unwrap_err()
                .code,
            SopMemoryErrorCode::InvalidArgument
        );

        // All valid payload index kinds build their Qdrant request and map transport errors
        for (field_name, kind) in [
            ("doc_id", PayloadIndexKind::Keyword),
            ("doc_version", PayloadIndexKind::Integer),
            ("is_active", PayloadIndexKind::Bool),
            ("valid_from", PayloadIndexKind::Datetime),
            ("lexical_text", PayloadIndexKind::TextBm25),
        ] {
            assert_eq!(
                transport
                    .create_payload_index("sop_chunks_v1", PayloadIndexSpec { field_name, kind })
                    .await
                    .unwrap_err()
                    .code,
                SopMemoryErrorCode::QdrantUnavailable
            );
        }

        assert_eq!(
            transport
                .max_doc_version("sop_chunks_v1", "doc-1", true)
                .await
                .unwrap_err()
                .code,
            SopMemoryErrorCode::QdrantUnavailable
        );
        assert_eq!(
            transport
                .max_doc_version("sop_chunks_v1", "doc-1", false)
                .await
                .unwrap_err()
                .code,
            SopMemoryErrorCode::QdrantUnavailable
        );

        let pt = StoredPoint {
            point_id: Uuid::new_v4(),
            dense_vector: vec![0.1, 0.2, 0.3],
            payload: sample_payload(),
        };
        assert_eq!(
            transport
                .upsert_points("sop_chunks_v1", vec![pt])
                .await
                .unwrap_err()
                .code,
            SopMemoryErrorCode::QdrantUnavailable
        );
        assert_eq!(
            transport
                .count_points("sop_chunks_v1", &filter)
                .await
                .unwrap_err()
                .code,
            SopMemoryErrorCode::QdrantUnavailable
        );
        assert_eq!(
            transport
                .set_payload(
                    "sop_chunks_v1",
                    &filter,
                    &PayloadUpdate {
                        is_active: false,
                        valid_until: Utc::now(),
                    },
                )
                .await
                .unwrap_err()
                .code,
            SopMemoryErrorCode::QdrantUnavailable
        );
        assert_eq!(
            transport
                .delete_points("sop_chunks_v1", &filter)
                .await
                .unwrap_err()
                .code,
            SopMemoryErrorCode::QdrantUnavailable
        );
        assert_eq!(
            transport
                .query_batch(
                    "sop_chunks_v1",
                    vec![
                        QueryLeg::Dense {
                            vector: vec![0.1, 0.2],
                            filter: filter.clone(),
                            limit: 5,
                        },
                        QueryLeg::Bm25 {
                            text: "ORA-01017".to_string(),
                            filter: filter.clone(),
                            limit: 5,
                            return_dense_vector: true,
                        },
                    ],
                )
                .await
                .unwrap_err()
                .code,
            SopMemoryErrorCode::QdrantUnavailable
        );
        assert!(transport
            .scroll_chunks("sop_chunks_v1", &filter, 0)
            .await
            .expect("zero limit returns empty")
            .is_empty());
        assert_eq!(
            transport
                .scroll_chunks("sop_chunks_v1", &filter, 4)
                .await
                .unwrap_err()
                .code,
            SopMemoryErrorCode::QdrantUnavailable
        );
    }
}
