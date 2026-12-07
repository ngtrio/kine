pub mod auth;
pub mod cookiecloud;
pub mod downloads;
pub mod events;
pub mod jobs;
pub mod scoring;
pub mod search;
pub mod settings;
pub mod sites;
pub mod subscriptions;

use axum::Json;
use axum::Router;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::Html;
use axum::routing::{get, post};
use serde::Serialize;
use tower_http::compression::CompressionLayer;
use tower_http::services::{ServeDir, ServeFile};
use tower_http::trace::TraceLayer;

use crate::AppState;
use crate::error::AppError;

#[derive(Serialize)]
struct HealthResponse {
    status: &'static str,
    version: &'static str,
    proxy_configured: bool,
}

async fn health(State(state): State<AppState>) -> Json<HealthResponse> {
    Json(HealthResponse {
        status: "ok",
        version: env!("CARGO_PKG_VERSION"),
        proxy_configured: state.http_clients.has_proxy(),
    })
}

async fn api_not_found() -> AppError {
    AppError::NotFound("API endpoint not found".to_string())
}

async fn ui_missing_fallback() -> (StatusCode, Html<&'static str>) {
    (
        StatusCode::OK,
        Html(
            r#"<!doctype html>
<html lang="zh-CN">
<head><meta charset="utf-8"><title>Kine</title></head>
<body style="font-family:system-ui,sans-serif;background:#0f172a;color:#e2e8f0;display:grid;place-items:center;min-height:100vh;margin:0">
  <div style="max-width:520px;padding:2rem;border:1px solid #334155;border-radius:12px;background:#1e293b">
    <h1 style="margin-top:0">Kine API is running</h1>
    <p>前端静态构建产物尚未就绪（<code>KINE_UI_DIR/index.html</code> 未找到）。</p>
    <p>开发期请在 <code>web/</code> 目录运行 <code>pnpm dev</code>，或执行 <code>pnpm build</code> 构建前端产物。</p>
  </div>
</body>
</html>"#,
        ),
    )
}

pub fn build_router(state: AppState) -> Router {
    let api_v1 = Router::new()
        .route("/health", get(health))
        .route("/auth/status", get(auth::status))
        .route("/auth/setup", post(auth::setup))
        .route("/auth/login", post(auth::login))
        .route("/auth/logout", post(auth::logout))
        .route("/auth/me", get(auth::me))
        .route("/auth/change-password", post(auth::change_password))
        .route("/dashboard", get(events::dashboard))
        .route(
            "/settings",
            get(settings::get_settings).put(settings::update_settings),
        )
        .route("/events", get(events::list_events))
        .route("/events/{id}/ack", post(events::ack_event))
        .merge(sites::sites_router())
        .merge(search::search_router())
        .merge(scoring::scoring_router())
        .merge(downloads::downloads_router())
        .merge(subscriptions::subscriptions_router())
        .merge(jobs::jobs_router())
        .fallback(api_not_found);

    let index_html = state.config.ui_dir.join("index.html");
    let app = Router::new()
        .nest("/api/v1", api_v1)
        .merge(cookiecloud::cookiecloud_router());

    let app = if index_html.exists() {
        let static_service =
            ServeDir::new(&state.config.ui_dir).fallback(ServeFile::new(index_html));
        app.fallback_service(static_service)
    } else {
        app.fallback(ui_missing_fallback)
    };

    app.with_state(state)
        .layer(CompressionLayer::new())
        .layer(TraceLayer::new_for_http())
}
