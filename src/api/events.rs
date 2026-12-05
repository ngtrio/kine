use axum::Json;
use axum::extract::{Path, Query, State};
use serde::{Deserialize, Serialize};

use crate::AppState;
use crate::auth::AuthUser;
use crate::db::DashboardCounts;
use crate::domain::SystemEvent;
use crate::error::{AppError, AppResult};

#[derive(Deserialize)]
pub struct EventsQuery {
    #[serde(default = "default_limit")]
    pub limit: i64,
    #[serde(default)]
    pub unacked_only: bool,
}

fn default_limit() -> i64 {
    50
}

#[derive(Serialize)]
pub struct DashboardResponse {
    pub counts: DashboardCounts,
    pub proxy_configured: bool,
    pub recent_events: Vec<SystemEvent>,
}

pub async fn dashboard(
    _auth: AuthUser,
    State(state): State<AppState>,
) -> AppResult<Json<DashboardResponse>> {
    let counts = state.db.dashboard_counts().await?;
    let recent_events = state.db.list_events(20, false).await?;

    Ok(Json(DashboardResponse {
        counts,
        proxy_configured: state.http_clients.has_proxy(),
        recent_events,
    }))
}

pub async fn list_events(
    _auth: AuthUser,
    State(state): State<AppState>,
    Query(q): Query<EventsQuery>,
) -> AppResult<Json<Vec<SystemEvent>>> {
    let limit = q.limit.clamp(1, 200);
    let events = state.db.list_events(limit, q.unacked_only).await?;
    Ok(Json(events))
}

pub async fn ack_event(
    _auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> AppResult<Json<serde_json::Value>> {
    let updated = state.db.ack_event(id).await?;
    if !updated {
        return Err(AppError::NotFound(format!("event {id} not found")));
    }
    Ok(Json(serde_json::json!({ "ok": true })))
}
