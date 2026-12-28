//! Full HTTP router (spec §3.1): health, auth, sessions, asset gate and admin surface.

use axum::extract::{DefaultBodyLimit, Request};
use axum::http::{header, HeaderValue, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, patch, post};
use axum::Router;
use uuid::Uuid;

use crate::error::{TriageError, TriageErrorCode};

use crate::api::handlers::{
    admin, assets, audit, auth, automation, feedback, gaps, health, hermes, jobs, kanban, memory,
    sessions, workflows,
};
use crate::api::state::ApiState;
use crate::api::static_portal;

/// Global JSON body cap; the session handler narrows `content`/`log_paste` further.
pub const MAX_JSON_BODY_BYTES: usize = 1024 * 1024;
/// Route-scoped body cap for `/api/v1/admin/ingest-results` (SOP chunk batches up to 16 MiB).
pub const MAX_INGEST_BODY_BYTES: usize = 16 * 1024 * 1024;
pub const REQUEST_ID_HEADER: &str = "x-request-id";
pub const MAX_REQUEST_ID_BYTES: usize = 128;

pub fn router(state: ApiState) -> Router {
    let mut routes = Router::new()
        .route("/healthz", get(health::healthz))
        .route("/readyz", get(health::readyz))
        .route("/api/v1/auth/login", post(auth::login))
        .route("/api/v1/auth/refresh", post(auth::refresh))
        .route("/api/v1/auth/logout", post(auth::logout))
        .route("/api/v1/auth/me", get(auth::me))
        .route(
            "/api/v1/sessions",
            get(sessions::list_sessions).post(sessions::create_session),
        )
        .route("/api/v1/sessions/{session_id}", get(sessions::get_session))
        .route(
            "/api/v1/sessions/{session_id}/messages",
            post(sessions::post_message),
        )
        .route(
            "/api/v1/sessions/{session_id}/close",
            post(sessions::close_session),
        )
        .route(
            "/api/v1/sessions/{session_id}/handover",
            post(sessions::handover),
        )
        .route(
            "/api/v1/sessions/{session_id}/feedback",
            get(feedback::list_session_feedback).post(feedback::submit_session_feedback),
        )
        // Task 5/6 admin surface (route-scoped 16 MiB body cap for SOP ingest payloads).
        .route(
            "/api/v1/admin/ingest-results",
            post(admin::register_ingest).layer(DefaultBodyLimit::max(MAX_INGEST_BODY_BYTES)),
        )
        .route("/api/v1/admin/documents", get(admin::list_documents))
        .route(
            "/api/v1/admin/documents/similar",
            get(admin::similar_documents),
        )
        .route(
            "/api/v1/admin/documents/{doc_id}/consistency",
            get(admin::document_consistency),
        )
        .route(
            "/api/v1/admin/documents/{doc_id}/archive",
            post(admin::archive_document),
        )
        .route("/api/v1/assets/{asset_id}", get(assets::user_asset))
        .route("/api/v1/admin/pending-counts", get(admin::pending_counts))
        .route("/api/v1/admin/assets", get(admin::list_assets))
        .route(
            "/api/v1/admin/assets/bulk-review",
            post(admin::bulk_review_assets),
        )
        .route(
            "/api/v1/admin/assets/{asset_id}/preview",
            get(assets::admin_preview),
        )
        .route(
            "/api/v1/admin/assets/{asset_id}/review",
            post(admin::review_asset),
        )
        .route("/api/v1/admin/gaps", get(gaps::list_gaps))
        .route("/api/v1/admin/gaps/{gap_id}", patch(gaps::update_gap))
        .route("/api/v1/admin/audit", get(audit::list_audit))
        .route("/api/v1/admin/audit/verify", get(audit::verify_audit))
        .route("/api/v1/admin/eval-runs", get(hermes::list_eval_runs))
        .route(
            "/api/v1/admin/skill-proposals",
            get(hermes::list_skill_proposals),
        )
        .route(
            "/api/v1/admin/skill-proposals/{proposal_id}/benchmark",
            post(hermes::record_proposal_benchmark),
        )
        .route(
            "/api/v1/admin/skill-proposals/{proposal_id}/review",
            post(hermes::review_skill_proposal),
        )
        // Phase 2c (F7) bi-temporal memory & provenance surface.
        .route("/api/v1/memory/provenance", get(memory::query_provenance))
        .route("/api/v1/admin/memory/episodes", get(memory::list_episodes))
        .route("/api/v1/admin/memory/health", get(memory::memory_health))
        // Phase 3 (F8) self-hosted non-DB automation & human approvals queue.
        .route(
            "/api/v1/admin/automation/runs",
            get(automation::list_runs).post(automation::trigger_run),
        )
        .route(
            "/api/v1/admin/automation/approvals",
            get(automation::list_approvals),
        )
        .route(
            "/api/v1/admin/automation/approvals/{approval_id}/review",
            post(automation::review_approval),
        )
        // Slice U2 (F10) user feedback admin feed.
        .route("/api/v1/admin/feedback", get(feedback::list_admin_feedback))
        // Slice U3 (F11) durable PostgreSQL job queue admin controls.
        .route("/api/v1/admin/jobs", get(jobs::list_admin_jobs))
        .route(
            "/api/v1/admin/jobs/{job_id}/requeue",
            post(jobs::requeue_dead_letter_job),
        )
        // F15 Visual Workflow Builder & Unified Operations Kanban Board.
        .route(
            "/api/v1/admin/workflows",
            get(workflows::list_workflows).post(workflows::create_workflow),
        )
        .route(
            "/api/v1/admin/workflows/{workflow_id}",
            get(workflows::get_workflow).put(workflows::update_workflow),
        )
        .route(
            "/api/v1/admin/workflows/{workflow_id}/archive",
            post(workflows::archive_workflow),
        )
        .route(
            "/api/v1/admin/workflows/{workflow_id}/runs",
            post(workflows::trigger_workflow_run),
        )
        .route(
            "/api/v1/admin/workflow-runs",
            get(workflows::list_workflow_runs),
        )
        .route(
            "/api/v1/admin/workflow-runs/{run_id}",
            get(workflows::get_workflow_run),
        )
        .route(
            "/api/v1/admin/workflow-runs/{run_id}/resume",
            post(workflows::resume_workflow_run),
        )
        .route(
            "/api/v1/admin/kanban/events",
            get(kanban::stream_kanban_events),
        )
        .route(
            "/api/v1/admin/kanban/draft-from-chat",
            post(kanban::draft_from_chat),
        )
        .route(
            "/api/v1/admin/kanban/cards",
            get(kanban::list_cards).post(kanban::create_card),
        )
        .route(
            "/api/v1/admin/kanban/cards/{card_id}",
            patch(kanban::update_card),
        )
        .route(
            "/api/v1/admin/kanban/cards/{card_id}/move",
            post(kanban::move_card),
        )
        .route(
            "/api/v1/admin/kanban/cards/{card_id}/investigate",
            post(kanban::investigate_card),
        )
        .route(
            "/api/v1/admin/kanban/cards/{card_id}/archive",
            post(kanban::archive_card),
        )
        .route(
            "/api/v1/admin/kanban/cards/{card_id}/comments",
            get(kanban::list_comments).post(kanban::create_comment),
        )
        .route(
            "/api/v1/admin/kanban/cards/{card_id}/checklist",
            get(kanban::list_checklist_items).post(kanban::create_checklist_item),
        )
        .route(
            "/api/v1/admin/kanban/cards/{card_id}/checklist/{item_id}",
            patch(kanban::update_checklist_item).delete(kanban::delete_checklist_item),
        );
    // Module #4 portal: mounted only when the operator points `TRIAGE_PORTAL_STATIC_DIR`
    // at an absolute `web/dist` (spec S1–S5). API routes above are untouched.
    if state.portal_static_dir.is_some() {
        routes = routes
            .route("/app", get(static_portal::serve_portal))
            .route("/app/", get(static_portal::serve_portal))
            .route("/app/{*path}", get(static_portal::serve_portal));
    }
    routes
        .layer(middleware::from_fn(security_headers_middleware))
        .layer(middleware::from_fn(request_id_middleware))
        .layer(DefaultBodyLimit::max(MAX_JSON_BODY_BYTES))
        .with_state(state)
}

/// Applies baseline browser security headers across every API response and normalizes
/// framework-level plain-text `400`/`413` rejections into uniform JSON `TriageError` envelopes.
async fn security_headers_middleware(request: Request, next: Next) -> Response {
    let mut response = next.run(request).await;
    let is_json = response
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|ct| ct.starts_with("application/json"));
    if !is_json {
        if response.status() == StatusCode::PAYLOAD_TOO_LARGE {
            response = TriageError::new(
                TriageErrorCode::PayloadTooLarge,
                "request body exceeds maximum allowed size",
            )
            .into_response();
        } else if response.status() == StatusCode::BAD_REQUEST {
            response = TriageError::new(
                TriageErrorCode::InvalidArgument,
                "invalid request payload or query parameters",
            )
            .into_response();
        }
    }
    let headers = response.headers_mut();
    headers
        .entry("x-content-type-options")
        .or_insert_with(|| HeaderValue::from_static("nosniff"));
    headers
        .entry("x-frame-options")
        .or_insert_with(|| HeaderValue::from_static("DENY"));
    headers
        .entry("referrer-policy")
        .or_insert_with(|| HeaderValue::from_static("no-referrer"));
    headers
        .entry(header::CACHE_CONTROL)
        .or_insert_with(|| HeaderValue::from_static("no-store"));
    response
}

/// Echoes a caller-supplied request id or mints a UUIDv4, on both request and response.
async fn request_id_middleware(mut request: Request, next: Next) -> Response {
    let request_id = request
        .headers()
        .get(REQUEST_ID_HEADER)
        .and_then(|value| value.to_str().ok())
        .map(str::trim)
        .filter(|value| {
            !value.is_empty()
                && value.len() <= MAX_REQUEST_ID_BYTES
                && value
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
        })
        .map(str::to_string)
        .unwrap_or_else(|| Uuid::new_v4().to_string());
    if let Ok(value) = HeaderValue::from_str(&request_id) {
        request.headers_mut().insert(REQUEST_ID_HEADER, value);
    }
    let mut response = next.run(request).await;
    if let Ok(value) = HeaderValue::from_str(&request_id) {
        response.headers_mut().insert(REQUEST_ID_HEADER, value);
    }
    response
}
