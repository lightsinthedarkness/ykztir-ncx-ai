//! Axum wiring for the Module #3 HTTP API.

pub mod handlers;
pub mod models;
pub mod state;

use axum::routing::{get, post};
use axum::Router;

pub use state::ApiState;

/// Admin SOP routes (Task 5). Session, asset and audit routes are added by later tasks.
pub fn router(state: ApiState) -> Router {
    Router::new()
        .route(
            "/api/v1/admin/ingest-results",
            post(handlers::admin::register_ingest),
        )
        .route(
            "/api/v1/admin/documents",
            get(handlers::admin::list_documents),
        )
        .route(
            "/api/v1/admin/documents/similar",
            get(handlers::admin::similar_documents),
        )
        .route(
            "/api/v1/admin/documents/{doc_id}/consistency",
            get(handlers::admin::document_consistency),
        )
        .route(
            "/api/v1/admin/documents/{doc_id}/archive",
            post(handlers::admin::archive_document),
        )
        // Task 6: asset review gate, admin preview and review queue.
        .route(
            "/api/v1/assets/{asset_id}",
            get(handlers::assets::user_asset),
        )
        .route("/api/v1/admin/assets", get(handlers::admin::list_assets))
        .route(
            "/api/v1/admin/assets/{asset_id}/preview",
            get(handlers::assets::admin_preview),
        )
        .route(
            "/api/v1/admin/assets/{asset_id}/review",
            post(handlers::admin::review_asset),
        )
        .with_state(state)
}
