use axum::extract::FromRequestParts;
use axum::http::request::Parts;
use axum_extra::extract::CookieJar;
use axum_extra::extract::cookie::{Cookie, SameSite};
use chrono::{Duration, Utc};

use crate::AppState;
use crate::crypto::{generate_session_token, hash_password, hash_token};
use crate::db::SessionUser;
use crate::error::{AppError, AppResult};

pub const SESSION_COOKIE_NAME: &str = "kine_session";
pub const SESSION_TTL_DAYS: i64 = 30;

/// Axum extractor that guarantees an authenticated single-admin session.
#[derive(Debug, Clone)]
pub struct AuthUser(pub SessionUser);

impl FromRequestParts<AppState> for AuthUser {
    type Rejection = AppError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        let jar = CookieJar::from_request_parts(parts, state)
            .await
            .map_err(|_| AppError::Unauthorized)?;

        let raw_token = jar
            .get(SESSION_COOKIE_NAME)
            .map(|c| c.value().to_string())
            .ok_or(AppError::Unauthorized)?;

        let token_hash = hash_token(&raw_token);
        let user = state
            .db
            .get_session_user(&token_hash)
            .await?
            .ok_or(AppError::Unauthorized)?;

        Ok(AuthUser(user))
    }
}

/// Optional session lookup for endpoints like `/api/v1/auth/status`.
pub async fn current_session_user(jar: &CookieJar, state: &AppState) -> AppResult<Option<SessionUser>> {
    let Some(cookie) = jar.get(SESSION_COOKIE_NAME) else {
        return Ok(None);
    };
    let token_hash = hash_token(cookie.value());
    state.db.get_session_user(&token_hash).await
}

/// Create a persistent DB session and return the configured HttpOnly Cookie.
pub async fn issue_session_cookie(
    state: &AppState,
    user_id: i64,
) -> AppResult<Cookie<'static>> {
    let raw_token = generate_session_token();
    let token_hash = hash_token(&raw_token);
    let expires_at = Utc::now() + Duration::days(SESSION_TTL_DAYS);

    state
        .db
        .create_session(&token_hash, user_id, expires_at)
        .await?;

    let mut cookie = Cookie::new(SESSION_COOKIE_NAME, raw_token);
    cookie.set_path("/");
    cookie.set_http_only(true);
    cookie.set_same_site(SameSite::Lax);
    cookie.set_secure(state.config.cookie_secure);
    cookie.set_max_age(time::Duration::days(SESSION_TTL_DAYS));

    Ok(cookie)
}

/// Build a removal cookie to clear `kine_session` on logout.
pub fn clear_session_cookie(secure: bool) -> Cookie<'static> {
    let mut cookie = Cookie::new(SESSION_COOKIE_NAME, "");
    cookie.set_path("/");
    cookie.set_http_only(true);
    cookie.set_same_site(SameSite::Lax);
    cookie.set_secure(secure);
    cookie.set_max_age(time::Duration::ZERO);
    cookie
}

/// Bootstrap initial admin from `KINE_ADMIN_PASSWORD` env var on first start, if set.
pub async fn bootstrap_admin_from_env(state: &AppState) -> AppResult<()> {
    if state.db.has_admin().await? {
        return Ok(());
    }

    if let Some(ref password) = state.config.initial_admin_password {
        let username = &state.config.initial_admin_user;
        let hash = hash_password(password)?;
        state.db.create_admin(username, &hash).await?;
        state
            .db
            .record_event(
                "info",
                "system",
                "管理员账号已从环境变量初始化",
                &format!("已创建初始管理员账号 '{username}'"),
                None,
            )
            .await?;
        tracing::info!(username = %username, "Bootstrapped initial admin user from env");
    }

    Ok(())
}
