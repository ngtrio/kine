use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use axum_extra::extract::CookieJar;
use serde::{Deserialize, Serialize};

use crate::AppState;
use crate::auth::{
    AuthUser, SESSION_COOKIE_NAME, clear_session_cookie, current_session_user, issue_session_cookie,
};
use crate::crypto::{hash_password, hash_token, verify_password};
use crate::db::SessionUser;
use crate::error::{AppError, AppResult};

#[derive(Serialize)]
pub struct AuthStatusResponse {
    pub initialized: bool,
    pub authenticated: bool,
    pub username: Option<String>,
}

#[derive(Deserialize)]
pub struct CredentialsRequest {
    pub username: String,
    pub password: String,
}

#[derive(Serialize)]
pub struct AuthSuccessResponse {
    pub user_id: i64,
    pub username: String,
}

pub async fn status(
    State(state): State<AppState>,
    jar: CookieJar,
) -> AppResult<Json<AuthStatusResponse>> {
    let initialized = state.db.has_admin().await?;
    let user = if initialized {
        current_session_user(&jar, &state).await?
    } else {
        None
    };

    Ok(Json(AuthStatusResponse {
        initialized,
        authenticated: user.is_some(),
        username: user.map(|u| u.username),
    }))
}

pub async fn setup(
    State(state): State<AppState>,
    jar: CookieJar,
    Json(req): Json<CredentialsRequest>,
) -> AppResult<(StatusCode, CookieJar, Json<AuthSuccessResponse>)> {
    if state.db.has_admin().await? {
        return Err(AppError::Conflict(
            "admin account is already initialized".to_string(),
        ));
    }

    let username = req.username.trim();
    if username.len() < 2 || username.len() > 64 {
        return Err(AppError::BadRequest(
            "username must be between 2 and 64 characters".to_string(),
        ));
    }
    if req.password.len() < 8 {
        return Err(AppError::BadRequest(
            "password must be at least 8 characters".to_string(),
        ));
    }

    let password_hash = hash_password(&req.password)?;
    let user_id = state.db.create_admin(username, &password_hash).await?;
    let cookie = issue_session_cookie(&state, user_id).await?;

    state
        .db
        .record_event(
            "info",
            "system",
            "完成系统初始化",
            &format!("已通过 Web 向导创建管理员账号 '{username}'"),
            None,
        )
        .await?;

    Ok((
        StatusCode::CREATED,
        jar.add(cookie),
        Json(AuthSuccessResponse {
            user_id,
            username: username.to_string(),
        }),
    ))
}

pub async fn login(
    State(state): State<AppState>,
    jar: CookieJar,
    Json(req): Json<CredentialsRequest>,
) -> AppResult<(CookieJar, Json<AuthSuccessResponse>)> {
    let username = req.username.trim();
    let user = state
        .db
        .find_admin_by_username(username)
        .await?
        .ok_or(AppError::Unauthorized)?;

    if !verify_password(&req.password, &user.password_hash)? {
        return Err(AppError::Unauthorized);
    }

    let cookie = issue_session_cookie(&state, user.id).await?;
    Ok((
        jar.add(cookie),
        Json(AuthSuccessResponse {
            user_id: user.id,
            username: user.username,
        }),
    ))
}

pub async fn logout(State(state): State<AppState>, jar: CookieJar) -> AppResult<CookieJar> {
    if let Some(cookie) = jar.get(SESSION_COOKIE_NAME) {
        let token_hash = hash_token(cookie.value());
        state.db.delete_session(&token_hash).await?;
    }
    Ok(jar.add(clear_session_cookie(state.config.cookie_secure)))
}

pub async fn me(AuthUser(user): AuthUser) -> Json<SessionUser> {
    Json(user)
}
