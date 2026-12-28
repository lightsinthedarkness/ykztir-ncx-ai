pub mod embedder;
pub mod engine;
pub mod error;
pub mod models;
pub mod normalizer;
pub mod reranker;
pub mod store;
pub mod tokens;
pub mod transport;

pub use embedder::{
    Bgem3OnnxSchema, CachedDenseEmbedder, DenseEmbedder, EmbeddingCacheConfig, EmbeddingCacheStats,
    LocalBgem3Embedder, DEFAULT_EMBEDDING_CACHE_CAPACITY, DEFAULT_EMBEDDING_CACHE_TTL_SECS,
};
pub use engine::{HybridRetriever, SopRetriever, MAX_ADJACENT_EXPANSION_CHUNKS};
pub use error::{PartialUpsertReport, SopMemoryError, SopMemoryErrorCode};
pub use models::{
    LocalBgem3Config, LocalRerankerConfig, MatchStatus, RetrievalTimings, RetrievedChunk,
    ScoreKind, SearchRequest, SearchResponse, SimilarDocCandidate, SopMemoryConfig, UpsertOptions,
    UpsertReport, DEFAULT_BGE_M3_DIM, MAX_MODEL_CONTEXT_LENGTH,
};
pub use normalizer::normalize_ncx_query;
pub use reranker::{LocalOnnxReranker, NoopReranker, Reranker};
pub use store::{QdrantSopStore, SopVectorStore, REQUIRED_PAYLOAD_INDEXES};
pub use tokens::{
    build_lexical_text, chunk_point_id, cosine_similarity, custom_stopwords, extract_strict_tokens,
    StrictTokens, MAX_STRICT_TOKENS_PER_CHUNK,
};
pub use transport::{
    ChunkPayload, CollectionSchemaInfo, PayloadIndexKind, PayloadIndexSpec, PayloadUpdate,
    PointFilter, QdrantGrpcTransport, QdrantTransport, QueryLeg, ScoredChunkHit, ScrollCursor,
    ScrollPage, StoredPoint, DENSE_VECTOR_NAME,
};
