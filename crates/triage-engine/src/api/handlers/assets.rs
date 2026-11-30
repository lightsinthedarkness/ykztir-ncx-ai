//! Asset serving endpoints: the user review gate and the admin preview (spec §8.2).

use axum::body::Body;
use axum::extract::{Path as UrlPath, State};
use axum::http::{header, HeaderValue};
use axum::response::Response;
use serde_json::json;

use crate::api::models::review_status_label;
use crate::api::state::ApiState;
use crate::assets::{AssetGate, AuthorizedAsset};
use crate::audit::{AuditEvent, AuditEventKind};
use crate::auth::middleware::{AuthUser, RequireAdmin};
use crate::error::{TriageError, TriageErrorCode};

fn header_value(raw: &str) -> Result<HeaderValue, TriageError> {
    HeaderValue::from_str(raw)
        .map_err(|_| TriageError::new(TriageErrorCode::Internal, "invalid response header value"))
}

/// Builds the hardened binary response shared by both asset endpoints.
pub fn asset_response(
    authorized: AuthorizedAsset,
    extra_review_status: Option<&str>,
) -> Result<Response, TriageError> {
    let mime_type = authorized.asset.mime_type.clone();
    let etag = format!("\"{}\"", authorized.asset.content_sha256);
    let mut response = Response::new(Body::from(authorized.bytes));
    let headers = response.headers_mut();
    headers.insert(header::CONTENT_TYPE, header_value(&mime_type)?);
    headers.insert(header::ETAG, header_value(&etag)?);
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, no-store"),
    );
    headers.insert(
        "x-content-type-options",
        HeaderValue::from_static("nosniff"),
    );
    if let Some(status) = extra_review_status {
        headers.insert("x-review-status", header_value(status)?);
    }
    Ok(response)
}

/// `GET /api/v1/assets/{asset_id}` — approved, active, ACL-matching assets only.
pub async fn user_asset(
    State(state): State<ApiState>,
    AuthUser(principal): AuthUser,
    UrlPath(asset_id): UrlPath<String>,
) -> Result<Response, TriageError> {
    let gate = state.asset_gate();
    let authorized = gate.authorize_user(&principal, &asset_id).await?;
    state
        .auth
        .audit
        .append(
            AuditEvent::new(
                AuditEventKind::AssetServed,
                Some(principal.user_id),
                json!({
                    "asset_id": authorized.asset.asset_id,
                    "doc_id": authorized.asset.doc_id,
                    "doc_version": authorized.asset.doc_version,
                }),
            )
            .with_request_id(format!("asset-{}", authorized.asset.asset_id)),
        )
        .await?;
    asset_response(authorized, None)
}

/// `GET /api/v1/admin/assets/{asset_id}/preview` — any review status, admin only.
pub async fn admin_preview(
    State(state): State<ApiState>,
    RequireAdmin(principal): RequireAdmin,
    UrlPath(asset_id): UrlPath<String>,
) -> Result<Response, TriageError> {
    let gate = state.asset_gate();
    let authorized = gate.preview_admin(&asset_id).await?;
    let status = review_status_label(authorized.asset.review_status);
    state
        .auth
        .audit
        .append(
            AuditEvent::new(
                AuditEventKind::AdminAssetPreviewed,
                Some(principal.user_id),
                json!({
                    "asset_id": authorized.asset.asset_id,
                    "doc_id": authorized.asset.doc_id,
                    "review_status": status,
                }),
            )
            .with_request_id(format!("preview-{}", authorized.asset.asset_id)),
        )
        .await?;
    asset_response(authorized, Some(status))
}
