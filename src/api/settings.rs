use axum::Json;
use axum::extract::State;

use crate::AppState;
use crate::auth::AuthUser;
use crate::db::{SettingsView, UpdateSettingsPatch};
use crate::error::{AppError, AppResult};

pub async fn get_settings(
    _auth: AuthUser,
    State(state): State<AppState>,
) -> AppResult<Json<SettingsView>> {
    let settings = state.db.load_settings(&state.cipher).await?;
    Ok(Json(SettingsView::from(&settings)))
}

pub async fn update_settings(
    _auth: AuthUser,
    State(state): State<AppState>,
    Json(patch): Json<UpdateSettingsPatch>,
) -> AppResult<Json<SettingsView>> {
    // Validate and hot-reload proxy pool before persisting so bad proxy URLs fail cleanly.
    if let Some(ref raw_proxy) = patch.proxy_url {
        let trimmed = raw_proxy.trim();
        let next_proxy = if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.to_string())
        };
        state
            .http_clients
            .update_proxy(next_proxy)
            .map_err(|e| AppError::BadRequest(format!("invalid proxy URL: {e}")))?;
    }

    let updated = state.db.update_settings(&patch, &state.cipher).await?;
    state
        .db
        .record_event(
            "info",
            "system",
            "系统设置已更新",
            "已保存最新配置并热生效代理设置",
            None,
        )
        .await?;

    Ok(Json(SettingsView::from(&updated)))
}
