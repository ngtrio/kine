//! REST API router for `/api/v1/scoring-profiles`.

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::get;
use axum::{Json, Router};

use crate::AppState;
use crate::auth::AuthUser;
use crate::db::scoring::{
    CreateScoringProfileRequest, ScoringProfile, UpdateScoringProfileRequest,
};
use crate::error::{AppError, AppResult};

pub fn scoring_router() -> Router<AppState> {
    Router::new()
        .route("/scoring-profiles", get(list_profiles).post(create_profile))
        .route(
            "/scoring-profiles/{id}",
            get(get_profile)
                .patch(update_profile)
                .delete(delete_profile),
        )
}

async fn list_profiles(
    _auth: AuthUser,
    State(state): State<AppState>,
) -> AppResult<Json<Vec<ScoringProfile>>> {
    let profiles = state.db.list_scoring_profiles().await?;
    Ok(Json(profiles))
}

async fn get_profile(
    _auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> AppResult<Json<ScoringProfile>> {
    let profile = state
        .db
        .get_scoring_profile(id)
        .await?
        .ok_or_else(|| AppError::NotFound(format!("scoring profile {id} not found")))?;
    Ok(Json(profile))
}

async fn create_profile(
    _auth: AuthUser,
    State(state): State<AppState>,
    Json(req): Json<CreateScoringProfileRequest>,
) -> AppResult<(StatusCode, Json<ScoringProfile>)> {
    let created = state.db.create_scoring_profile(&req).await?;
    Ok((StatusCode::CREATED, Json(created)))
}

async fn update_profile(
    _auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Json(req): Json<UpdateScoringProfileRequest>,
) -> AppResult<Json<ScoringProfile>> {
    let updated = state.db.update_scoring_profile(id, &req).await?;
    Ok(Json(updated))
}

async fn delete_profile(
    _auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> AppResult<Json<serde_json::Value>> {
    let deleted = state.db.delete_scoring_profile(id).await?;
    if !deleted {
        return Err(AppError::NotFound(format!(
            "scoring profile {id} not found"
        )));
    }
    Ok(Json(serde_json::json!({ "ok": true })))
}
