use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::fmt;
use thiserror::Error;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum SopMemoryErrorCode {
    InvalidArgument,
    InvalidChunk,
    InvalidRoleAcl,
    EmptyQuery,
    Unauthorized,
    UnauthorizedInactiveAccess,
    StaleVersionRejected,
    PartialUpsert,
    SchemaMismatch,
    EmbeddingFailed,
    RerankFailed,
    QdrantUnavailable,
    ModelLoadFailed,
}

impl fmt::Display for SopMemoryErrorCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let s = match self {
            Self::InvalidArgument => "INVALID_ARGUMENT",
            Self::InvalidChunk => "INVALID_CHUNK",
            Self::InvalidRoleAcl => "INVALID_ROLE_ACL",
            Self::EmptyQuery => "EMPTY_QUERY",
            Self::Unauthorized => "UNAUTHORIZED",
            Self::UnauthorizedInactiveAccess => "UNAUTHORIZED_INACTIVE_ACCESS",
            Self::StaleVersionRejected => "STALE_VERSION_REJECTED",
            Self::PartialUpsert => "PARTIAL_UPSERT",
            Self::SchemaMismatch => "SCHEMA_MISMATCH",
            Self::EmbeddingFailed => "EMBEDDING_FAILED",
            Self::RerankFailed => "RERANK_FAILED",
            Self::QdrantUnavailable => "QDRANT_UNAVAILABLE",
            Self::ModelLoadFailed => "MODEL_LOAD_FAILED",
        };
        f.write_str(s)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PartialUpsertReport {
    pub failed_step: String,
    pub points_upserted: usize,
    pub points_deactivated: u64,
    pub points_pruned: u64,
}

#[derive(Debug, Error)]
#[error("[{code}] {message}")]
pub struct SopMemoryError {
    pub code: SopMemoryErrorCode,
    pub message: String,
    pub partial_report: Option<PartialUpsertReport>,
}

impl SopMemoryError {
    pub fn new(code: SopMemoryErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            partial_report: None,
        }
    }

    pub fn partial_upsert(message: impl Into<String>, report: PartialUpsertReport) -> Self {
        Self {
            code: SopMemoryErrorCode::PartialUpsert,
            message: message.into(),
            partial_report: Some(report),
        }
    }
}
