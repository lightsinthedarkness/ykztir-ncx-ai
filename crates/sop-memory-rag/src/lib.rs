pub mod error;
pub mod models;

pub use error::{PartialUpsertReport, SopMemoryError, SopMemoryErrorCode};
pub use models::{
    LocalBgem3Config, LocalRerankerConfig, MatchStatus, RetrievedChunk, ScoreKind, SearchRequest,
    SearchResponse, SimilarDocCandidate, SopMemoryConfig, UpsertOptions, UpsertReport,
};
