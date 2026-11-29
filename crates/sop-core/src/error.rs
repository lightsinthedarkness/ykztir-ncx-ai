use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::fmt;
use thiserror::Error;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum SopIngestionErrorCode {
    FileNotFound,
    InvalidPath,
    InvalidMetadata,
    UnsupportedFormat,
    EmptyFile,
    CorruptFile,
    AssetStoreFailed,
    VisionHostBlocked,
    VisionFailed,
    ResourceLimitExceeded,
}

impl fmt::Display for SopIngestionErrorCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let s = match self {
            Self::FileNotFound => "FILE_NOT_FOUND",
            Self::InvalidPath => "INVALID_PATH",
            Self::InvalidMetadata => "INVALID_METADATA",
            Self::UnsupportedFormat => "UNSUPPORTED_FORMAT",
            Self::EmptyFile => "EMPTY_FILE",
            Self::CorruptFile => "CORRUPT_FILE",
            Self::AssetStoreFailed => "ASSET_STORE_FAILED",
            Self::VisionHostBlocked => "VISION_HOST_BLOCKED",
            Self::VisionFailed => "VISION_FAILED",
            Self::ResourceLimitExceeded => "RESOURCE_LIMIT_EXCEEDED",
        };
        f.write_str(s)
    }
}

#[derive(Debug, Error)]
#[error("[{code}] {message}")]
pub struct SopIngestionError {
    pub code: SopIngestionErrorCode,
    pub message: String,
}

impl SopIngestionError {
    pub fn new(code: SopIngestionErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}
