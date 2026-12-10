//! Asset serving endpoints: the user review gate and the admin preview (spec §8.2).

use axum::body::Body;
use axum::extract::{Path as UrlPath, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::Response;
use serde_json::json;

use crate::api::handlers::request_id_from;

use crate::api::models::review_status_label;
use crate::api::state::ApiState;
use crate::assets::{AssetGate, AuthorizedAsset};
use crate::audit::{AuditEvent, AuditEventKind};
use crate::auth::middleware::{AuthUser, RequireAdmin};
use crate::db::repositories::assets::AssetRecord;
use crate::error::{TriageError, TriageErrorCode};

fn header_value(raw: &str) -> Result<HeaderValue, TriageError> {
    HeaderValue::from_str(raw)
        .map_err(|_| TriageError::new(TriageErrorCode::Internal, "invalid response header value"))
}

/// Filename used in Content-Disposition (spec §8.2): never a raw storage path, never a
/// path separator, quote or control byte, and bounded in length.
pub fn sanitized_filename(asset: &AssetRecord) -> String {
    let raw = asset
        .storage_uri
        .rsplit('/')
        .next()
        .filter(|name| !name.trim().is_empty())
        .unwrap_or("asset");
    let mut cleaned: String = raw
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || matches!(ch, '.' | '-' | '_') {
                ch
            } else {
                '_'
            }
        })
        .take(120)
        .collect();
    while cleaned.starts_with('.') {
        cleaned.remove(0);
    }
    if cleaned.is_empty() {
        return "asset".to_string();
    }
    cleaned
}

/// Builds the hardened binary response shared by both asset endpoints.
pub fn asset_response(
    authorized: AuthorizedAsset,
    extra_review_status: Option<&str>,
) -> Result<Response, TriageError> {
    let mime_type = authorized.asset.mime_type.clone();
    let etag = format!("\"{}\"", authorized.asset.content_sha256);
    let disposition = format!(
        "inline; filename=\"{}\"",
        sanitized_filename(&authorized.asset)
    );
    let mut response = Response::new(Body::from(authorized.bytes));
    let headers = response.headers_mut();
    headers.insert(header::CONTENT_TYPE, header_value(&mime_type)?);
    headers.insert(header::ETAG, header_value(&etag)?);
    headers.insert(header::CONTENT_DISPOSITION, header_value(&disposition)?);
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, no-store"),
    );
    headers.insert(
        "x-content-type-options",
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static("default-src 'none'; frame-ancestors 'none'; sandbox"),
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
    headers: HeaderMap,
    UrlPath(asset_id): UrlPath<String>,
) -> Result<Response, TriageError> {
    let request_id = request_id_from(&headers);
    let gate = state.asset_gate();
    let authorized = match gate.authorize_user(&principal, &asset_id).await {
        Ok(authorized) => authorized,
        Err(error) => {
            // Spec §7: an object-level denial is a 404 and is audited without changing the
            // status or revealing which precondition failed.
            if error.status() == StatusCode::NOT_FOUND {
                let event = AuditEvent::new(
                    AuditEventKind::AuthzDenied,
                    Some(principal.user_id),
                    json!({
                        "asset_id": asset_id,
                        "reason": "ASSET_ACCESS_DENIED",
                    }),
                )
                .with_request_id(request_id.clone());
                if let Err(audit_error) = state.auth.audit.append(event).await {
                    tracing::warn!(code = %audit_error.code, "asset denial audit append failed");
                }
            }
            return Err(error);
        }
    };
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
            .with_request_id(request_id),
        )
        .await?;
    asset_response(authorized, None)
}

/// `GET /api/v1/admin/assets/{asset_id}/preview` — any review status, admin only.
pub async fn admin_preview(
    State(state): State<ApiState>,
    RequireAdmin(principal): RequireAdmin,
    headers: HeaderMap,
    UrlPath(asset_id): UrlPath<String>,
) -> Result<Response, TriageError> {
    let request_id = request_id_from(&headers);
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
            .with_request_id(request_id),
        )
        .await?;
    asset_response(authorized, Some(status))
}

#[cfg(test)]
mod tests {
    use super::*;
    use sop_core::AssetReviewStatus;

    #[test]
    fn asset_response_sets_sandbox_csp_and_security_headers() {
        let authorized = AuthorizedAsset {
            asset: AssetRecord {
                asset_id: "asset-1".to_string(),
                doc_id: "doc-1".to_string(),
                doc_version: 1,
                storage_uri: "v1/diagram.png".to_string(),
                mime_type: "image/png".to_string(),
                content_sha256: "abc123".to_string(),
                caption: "Diagram".to_string(),
                section_heading: "Overview".to_string(),
                review_status: AssetReviewStatus::Approved,
                reviewed_by: None,
                reviewed_at: None,
            },
            bytes: vec![0x89, b'P', b'N', b'G'],
        };
        let resp = asset_response(authorized, None).expect("asset response");
        assert_eq!(
            resp.headers()
                .get(header::CONTENT_SECURITY_POLICY)
                .and_then(|v| v.to_str().ok()),
            Some("default-src 'none'; frame-ancestors 'none'; sandbox")
        );
        assert_eq!(
            resp.headers()
                .get("x-content-type-options")
                .and_then(|v| v.to_str().ok()),
            Some("nosniff")
        );
    }
}
