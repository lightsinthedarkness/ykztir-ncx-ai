//! Public auth endpoints: login, refresh and idempotent logout (spec §3.1, §7).

use axum::extract::State;
use axum::http::StatusCode;
use axum::Json;
use chrono::Utc;

use crate::api::models::{LoginRequest, LogoutRequest, RefreshRequest, TokenResponse, UserDto};
use crate::api::state::ApiState;
use crate::auth::middleware::{AuthContext, AuthUser};
use crate::auth::TokenPair;
use crate::error::{TriageError, TriageErrorCode};

pub async fn login(
    State(state): State<ApiState>,
    Json(request): Json<LoginRequest>,
) -> Result<Json<TokenResponse>, TriageError> {
    let service = state.auth_service()?;
    let pair = service
        .login(&request.username, &request.password, Utc::now())
        .await?;
    let user = state
        .users()
        .find_by_id(pair.claims.sub)
        .await?
        .ok_or_else(|| {
            TriageError::new(
                TriageErrorCode::Unauthorized,
                "the authenticated account no longer exists",
            )
        })?;
    Ok(Json(token_response(
        pair,
        user.user_id,
        user.username,
        user.role.as_str(),
    )))
}

pub async fn refresh(
    State(state): State<ApiState>,
    Json(request): Json<RefreshRequest>,
) -> Result<Json<TokenResponse>, TriageError> {
    let service = state.auth_service()?;
    let pair = service.refresh(&request.refresh_token, Utc::now()).await?;
    let user = state
        .users()
        .find_by_id(pair.claims.sub)
        .await?
        .ok_or_else(|| {
            TriageError::new(
                TriageErrorCode::Unauthorized,
                "the authenticated account no longer exists",
            )
        })?;
    Ok(Json(token_response(
        pair,
        user.user_id,
        user.username,
        user.role.as_str(),
    )))
}

pub async fn logout(
    State(state): State<ApiState>,
    AuthUser(principal): AuthUser,
    body: Option<Json<LogoutRequest>>,
) -> Result<StatusCode, TriageError> {
    let service = state.auth_service()?;
    let refresh_token = body.and_then(|Json(request)| request.refresh_token);
    service
        .logout(&principal, refresh_token.as_deref(), Utc::now())
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

fn token_response(
    pair: TokenPair,
    user_id: uuid::Uuid,
    username: String,
    role: &str,
) -> TokenResponse {
    let expires_in = (pair.claims.exp - Utc::now().timestamp()).max(0);
    TokenResponse {
        access_token: pair.access_token,
        expires_in,
        refresh_token: pair.refresh_token,
        user: UserDto {
            user_id,
            username,
            role: role.to_string(),
        },
    }
}
