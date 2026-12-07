use axum::Json;
use axum::Router;
use axum::extract::{Path, State};
use axum::routing::{get, patch, post};
use serde::Deserialize;

use crate::AppState;
use crate::auth::AuthUser;
use crate::error::AppResult;
use crate::scheduler::ScheduledJobView;

#[derive(Debug, Deserialize)]
pub struct UpdateScheduledJobInput {
    pub enabled: Option<bool>,
    pub interval_secs: Option<u64>,
}

/// Authenticated scheduled jobs router (merged under `/api/v1`).
pub fn jobs_router() -> Router<AppState> {
    Router::new()
        .route("/jobs", get(list_jobs))
        .route("/jobs/{key}", patch(update_job))
        .route("/jobs/{key}/run", post(run_job_now))
}

async fn list_jobs(
    _auth: AuthUser,
    State(state): State<AppState>,
) -> AppResult<Json<Vec<ScheduledJobView>>> {
    let views = state.scheduler.list_views(&state.db).await?;
    Ok(Json(views))
}

async fn update_job(
    _auth: AuthUser,
    State(state): State<AppState>,
    Path(key): Path<String>,
    Json(input): Json<UpdateScheduledJobInput>,
) -> AppResult<Json<ScheduledJobView>> {
    let updated = state
        .scheduler
        .update_config(&state.db, &key, input.enabled, input.interval_secs)
        .await?;
    Ok(Json(updated))
}

async fn run_job_now(
    _auth: AuthUser,
    State(state): State<AppState>,
    Path(key): Path<String>,
) -> AppResult<Json<ScheduledJobView>> {
    let result = state.scheduler.execute_job(&state, &key, true).await?;
    Ok(Json(result))
}
