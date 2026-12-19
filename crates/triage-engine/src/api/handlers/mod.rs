//! HTTP handlers. Task 5 shipped the admin SOP surface; Task 6 adds the asset gate.

pub mod admin;
pub mod assets;
pub mod audit;
pub mod auth;
pub mod automation;
pub mod feedback;
pub mod gaps;
pub mod health;
pub mod hermes;
pub mod jobs;
pub mod kanban;
pub mod memory;
pub mod sessions;
pub(crate) mod sessions_analysis;
pub(crate) mod sessions_retrieval;
pub mod workflows;

use axum::http::HeaderMap;

/// Reads the request id already validated by the router middleware, minting one only when
/// the handler is reached without it (for example in unit tests).
pub(crate) fn request_id_from(headers: &HeaderMap) -> String {
    headers
        .get("x-request-id")
        .and_then(|value| value.to_str().ok())
        .map(str::trim)
        .filter(|value| {
            !value.is_empty() && value.len() <= 128 && !value.chars().any(char::is_whitespace)
        })
        .map(str::to_string)
        .unwrap_or_else(|| uuid::Uuid::new_v4().to_string())
}
