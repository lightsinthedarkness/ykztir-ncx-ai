//! Liveness and readiness probes (spec §3.1).

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::json;

use crate::api::state::ApiState;
use crate::error::{TriageError, TriageErrorCode};
use crate::models::HealthResponse;

pub async fn healthz() -> Json<HealthResponse> {
    Json(HealthResponse::ok())
}

pub async fn readyz(State(state): State<ApiState>) -> Response {
    let result = readiness(&state).await;
    match result {
        Ok(()) => (StatusCode::OK, Json(json!({ "status": "ready" }))).into_response(),
        Err(error) => (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({
                "error": {
                    "code": error.code.as_str(),
                    "message": error.message,
                }
            })),
        )
            .into_response(),
    }
}

async fn readiness(state: &ApiState) -> Result<(), TriageError> {
    if let Some(database) = &state.database {
        database.health_check().await.map_err(|_| {
            TriageError::new(
                TriageErrorCode::DependencyUnavailable,
                "PostgreSQL is not ready",
            )
        })?;
    }
    state.vector_store.health_check().await.map_err(|_| {
        TriageError::new(
            TriageErrorCode::DependencyUnavailable,
            "the vector index is not ready",
        )
    })?;
    Ok(())
}
