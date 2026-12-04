//! Transport DTOs shared by the HTTP API, SSE stream and MCP tools.
//!
//! Requests use `deny_unknown_fields`: a client can never smuggle extra fields
//! (for example a `stage`) past serde into the state machine.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::error::TriageError;
use crate::error::TriageErrorCode;

/// `POST /api/v1/admin/ingest-results` body (spec §3.1 / §8.4).
///
/// `sop_core::IngestResult` does not implement `PartialEq`, so neither does this DTO;
/// tests compare the individual fields instead.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct IngestRegisterRequest {
    pub ingest: sop_core::IngestResult,
    #[serde(default)]
    pub allow_version_rollback: bool,
}

/// Error envelope returned for every non-2xx JSON response (spec §11).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ErrorEnvelope {
    pub error: ErrorBody,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ErrorBody {
    pub code: TriageErrorCode,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub request_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub details: Option<serde_json::Value>,
}

/// Wire message used for every 500-class code so internal details never leave the process.
pub const INTERNAL_ERROR_MESSAGE: &str = "internal server error";

impl From<&TriageError> for ErrorEnvelope {
    fn from(err: &TriageError) -> Self {
        // 500-class codes may carry DSNs, file paths or provider payloads in `message`/`details`.
        // Keep them in the struct for server-side logging, but never serialize them.
        let expose_verbatim = !matches!(
            err.code,
            TriageErrorCode::Internal
                | TriageErrorCode::ConfigInvalid
                | TriageErrorCode::SoulIntegrityMismatch
        );
        Self {
            error: ErrorBody {
                code: err.code,
                message: if expose_verbatim {
                    err.message.clone()
                } else {
                    INTERNAL_ERROR_MESSAGE.to_string()
                },
                request_id: err.request_id.clone(),
                details: if expose_verbatim {
                    err.details.clone()
                } else {
                    None
                },
            },
        }
    }
}

/// `GET /healthz` body.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct HealthResponse {
    pub status: String,
    pub version: String,
}

impl HealthResponse {
    pub fn ok() -> Self {
        Self {
            status: "ok".to_string(),
            version: env!("CARGO_PKG_VERSION").to_string(),
        }
    }
}
