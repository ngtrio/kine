use axum::Json;
use axum::Router;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::routing::{get, post};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::AppState;
use crate::api::cookiecloud::sync_from_cookiecloud;
use crate::auth::AuthUser;
use crate::db::sites::{CreateSiteInput, SiteStatsRow, SiteView, UpdateSitePatch};
use crate::domain::{SiteHealth, SiteUserStats};
use crate::error::{AppError, AppResult};
use crate::indexer::cookiecloud::CookieCloudSyncResult;
use crate::indexer::nexusphp::normalize_base_url;
use crate::indexer::registry::build_indexer;
use crate::indexer::templates::{TemplateStore, TemplateSummary};

#[derive(Debug, Deserialize)]
pub struct SiteStatsQuery {
    #[serde(default = "default_stats_limit")]
    pub limit: i64,
}

fn default_stats_limit() -> i64 {
    30
}

#[derive(Debug, Serialize)]
pub struct ReloadTemplatesResponse {
    pub loaded: usize,
}

#[derive(Debug, Serialize)]
pub struct SiteStatsSummary {
    pub site_id: i64,
    pub site_code: String,
    pub site_name: String,
    pub health_status: String,
    pub latest_stats: Option<SiteStatsRow>,
}

/// Authenticated PT sites & templates router (merged under `/api/v1`).
pub fn sites_router() -> Router<AppState> {
    Router::new()
        .route("/sites", get(list_sites).post(create_site))
        .route("/sites/templates", get(list_templates))
        .route("/sites/reload-templates", post(reload_templates))
        .route("/sites/stats", get(all_sites_stats))
        .route("/sites/cookiecloud/sync", post(trigger_cookiecloud_sync))
        .route(
            "/sites/{id}",
            get(get_site).patch(update_site).delete(delete_site),
        )
        .route("/sites/{id}/test", post(test_site))
        .route("/sites/{id}/sync-stats", post(sync_site_stats))
        .route("/sites/{id}/stats", get(site_stats_history))
}

async fn list_sites(
    _auth: AuthUser,
    State(state): State<AppState>,
) -> AppResult<Json<Vec<SiteView>>> {
    let sites = state.db.list_sites(&state.cipher).await?;
    let mut latest_map = state.db.latest_stats_for_all_sites().await?;

    let views = sites
        .iter()
        .map(|s| s.to_view(latest_map.remove(&s.id)))
        .collect();
    Ok(Json(views))
}

async fn get_site(
    _auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> AppResult<Json<SiteView>> {
    let Some(site) = state.db.get_site(id, &state.cipher).await? else {
        return Err(AppError::NotFound(format!("site {id} not found")));
    };
    let latest_stats = state.db.latest_site_stats(id).await?;
    Ok(Json(site.to_view(latest_stats)))
}

async fn create_site(
    _auth: AuthUser,
    State(state): State<AppState>,
    Json(mut input): Json<CreateSiteInput>,
) -> AppResult<(StatusCode, Json<SiteView>)> {
    validate_create_input(&mut input, &state.templates)?;
    let created = state.db.create_site(&input, &state.cipher).await?;
    let _ = state
        .db
        .record_event(
            "info",
            "site_health",
            "已新增 PT 站点",
            &format!("已添加站点 {} ({})", created.name, created.code),
            None,
        )
        .await;
    Ok((StatusCode::CREATED, Json(created.to_view(None))))
}

async fn update_site(
    _auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Json(mut patch): Json<UpdateSitePatch>,
) -> AppResult<Json<SiteView>> {
    validate_update_patch(&mut patch, &state.templates)?;
    let Some(updated) = state.db.update_site(id, &patch, &state.cipher).await? else {
        return Err(AppError::NotFound(format!("site {id} not found")));
    };
    let latest_stats = state.db.latest_site_stats(id).await?;
    Ok(Json(updated.to_view(latest_stats)))
}

async fn delete_site(
    _auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> AppResult<Json<Value>> {
    let deleted = state.db.delete_site(id).await?;
    if !deleted {
        return Err(AppError::NotFound(format!("site {id} not found")));
    }
    Ok(Json(json!({ "ok": true })))
}

async fn test_site(
    _auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> AppResult<Json<SiteHealth>> {
    let Some(site) = state.db.get_site(id, &state.cipher).await? else {
        return Err(AppError::NotFound(format!("site {id} not found")));
    };

    let cfg = site.to_indexer_config();
    let indexer = match build_indexer(
        &cfg,
        state.http_clients.clone(),
        state.rate_limiter.clone(),
        &state.templates,
    ) {
        Ok(idx) => idx,
        Err(err) => {
            let msg = err.to_string();
            state
                .db
                .update_site_health(id, "error", Some(&msg))
                .await?;
            return Ok(Json(SiteHealth {
                ok: false,
                message: msg,
                latency_ms: 0,
            }));
        }
    };

    let health = indexer.check_health().await?;
    if health.ok {
        state.db.update_site_health(id, "healthy", None).await?;
    } else {
        state
            .db
            .update_site_health(id, "error", Some(&health.message))
            .await?;
        let _ = state
            .db
            .record_event(
                "warn",
                "site_health",
                &format!("站点 {} 连通性检测失败", site.name),
                &health.message,
                None,
            )
            .await;
    }

    Ok(Json(health))
}

async fn sync_site_stats(
    _auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> AppResult<Json<SiteUserStats>> {
    let Some(site) = state.db.get_site(id, &state.cipher).await? else {
        return Err(AppError::NotFound(format!("site {id} not found")));
    };

    let cfg = site.to_indexer_config();
    let indexer = build_indexer(
        &cfg,
        state.http_clients.clone(),
        state.rate_limiter.clone(),
        &state.templates,
    )?;

    match indexer.fetch_user_stats().await {
        Ok(stats) => {
            state.db.record_site_stats(id, &stats).await?;
            state.db.update_site_health(id, "healthy", None).await?;
            if stats.hr_active_count > 0 {
                let _ = state
                    .db
                    .record_event(
                        "warn",
                        "hr_alert",
                        &format!("站点 {} 存在活跃 H&R", site.name),
                        &format!("当前检测到 {} 个未完成 H&R 考核种子", stats.hr_active_count),
                        None,
                    )
                    .await;
            }
            Ok(Json(stats))
        }
        Err(err) => {
            let msg = err.to_string();
            let _ = state.db.update_site_health(id, "error", Some(&msg)).await;
            let _ = state
                .db
                .record_event(
                    "warn",
                    "site_health",
                    &format!("站点 {} 数据采集失败", site.name),
                    &msg,
                    None,
                )
                .await;
            Err(err)
        }
    }
}

async fn site_stats_history(
    _auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Query(q): Query<SiteStatsQuery>,
) -> AppResult<Json<Vec<SiteStatsRow>>> {
    if state.db.get_site(id, &state.cipher).await?.is_none() {
        return Err(AppError::NotFound(format!("site {id} not found")));
    }
    let rows = state.db.list_site_stats_history(id, q.limit).await?;
    Ok(Json(rows))
}

async fn all_sites_stats(
    _auth: AuthUser,
    State(state): State<AppState>,
) -> AppResult<Json<Vec<SiteStatsSummary>>> {
    let sites = state.db.list_sites(&state.cipher).await?;
    let mut latest_map = state.db.latest_stats_for_all_sites().await?;

    let summary = sites
        .into_iter()
        .map(|s| SiteStatsSummary {
            site_id: s.id,
            site_code: s.code,
            site_name: s.name,
            health_status: s.health_status,
            latest_stats: latest_map.remove(&s.id),
        })
        .collect();

    Ok(Json(summary))
}

async fn list_templates(
    _auth: AuthUser,
    State(state): State<AppState>,
) -> AppResult<Json<Vec<TemplateSummary>>> {
    Ok(Json(state.templates.list_summaries()))
}

async fn reload_templates(
    _auth: AuthUser,
    State(state): State<AppState>,
) -> AppResult<Json<ReloadTemplatesResponse>> {
    let loaded = state.templates.reload()?;
    let _ = state
        .db
        .record_event(
            "info",
            "system",
            "站点模板已热重载",
            &format!("当前已加载 {loaded} 套站点 TOML 模板"),
            None,
        )
        .await;
    Ok(Json(ReloadTemplatesResponse { loaded }))
}

async fn trigger_cookiecloud_sync(
    _auth: AuthUser,
    State(state): State<AppState>,
) -> AppResult<Json<CookieCloudSyncResult>> {
    let result = sync_from_cookiecloud(&state).await?;
    Ok(Json(result))
}

fn validate_create_input(input: &mut CreateSiteInput, templates: &TemplateStore) -> AppResult<()> {
    input.code = input.code.trim().to_ascii_lowercase();
    input.name = input.name.trim().to_string();
    input.engine = input.engine.trim().to_ascii_lowercase();
    input.template_id = input
        .template_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned);
    input.domain = normalize_domain_string(&input.domain)?;

    if input.code.is_empty()
        || !input
            .code
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err(AppError::BadRequest(
            "站点代号仅支持字母、数字、连字符和下划线".to_string(),
        ));
    }
    if input.name.is_empty() {
        return Err(AppError::BadRequest("站点名称不能为空".to_string()));
    }

    // Derive engine automatically from template_id (or matching template by site code) when omitted.
    let matched_tpl = input
        .template_id
        .as_deref()
        .and_then(|tid| templates.get(tid))
        .or_else(|| {
            if input.engine.is_empty() {
                templates.get(&input.code)
            } else {
                None
            }
        });
    if let Some(tpl) = matched_tpl {
        let tpl_engine = tpl.meta.engine.trim().to_ascii_lowercase();
        if input.engine.is_empty() {
            input.engine = tpl_engine;
        } else if input.engine != tpl_engine {
            return Err(AppError::BadRequest(format!(
                "站点模板 '{}' 对应的引擎为 '{}'，与提交的 '{}' 不一致",
                tpl.meta.id, tpl_engine, input.engine
            )));
        }
        if input.template_id.is_none() {
            input.template_id = Some(tpl.meta.id);
        }
    } else if input.engine.is_empty() {
        input.engine = "nexusphp".to_string();
    }

    validate_engine(&input.engine)?;
    if input.engine == "nexusphp" && input.template_id.is_none() {
        input.template_id = Some(input.code.clone());
    }
    input.rate_limit_ms = input.rate_limit_ms.max(500);
    Ok(())
}

fn validate_update_patch(patch: &mut UpdateSitePatch, templates: &TemplateStore) -> AppResult<()> {
    if let Some(ref mut code) = patch.code {
        *code = code.trim().to_ascii_lowercase();
        if code.is_empty()
            || !code
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        {
            return Err(AppError::BadRequest(
                "站点代号仅支持字母、数字、连字符和下划线".to_string(),
            ));
        }
    }
    if let Some(ref mut name) = patch.name {
        *name = name.trim().to_string();
        if name.is_empty() {
            return Err(AppError::BadRequest("站点名称不能为空".to_string()));
        }
    }
    if let Some(ref mut tid) = patch.template_id {
        *tid = tid.trim().to_string();
        if !tid.is_empty()
            && let Some(tpl) = templates.get(tid)
        {
            let tpl_engine = tpl.meta.engine.trim().to_ascii_lowercase();
            match patch.engine.as_deref().map(str::trim) {
                None | Some("") => {
                    patch.engine = Some(tpl_engine);
                }
                Some(eng) if !eng.eq_ignore_ascii_case(&tpl_engine) => {
                    return Err(AppError::BadRequest(format!(
                        "站点模板 '{}' 对应的引擎为 '{}'，与提交的 '{}' 不一致",
                        tpl.meta.id, tpl_engine, eng
                    )));
                }
                _ => {}
            }
        }
    }
    if let Some(ref mut engine) = patch.engine {
        *engine = engine.trim().to_ascii_lowercase();
        validate_engine(engine)?;
    }
    if let Some(ref mut domain) = patch.domain {
        *domain = normalize_domain_string(domain)?;
    }
    if let Some(ref mut ms) = patch.rate_limit_ms {
        *ms = (*ms).max(500);
    }
    Ok(())
}

fn validate_engine(engine: &str) -> AppResult<()> {
    match engine {
        "mteam" | "piggo" | "nexusphp" => Ok(()),
        other => Err(AppError::BadRequest(format!(
            "不支持的站点引擎 '{other}'（支持 mteam / piggo / nexusphp）"
        ))),
    }
}

fn normalize_domain_string(raw: &str) -> AppResult<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(AppError::BadRequest("站点域名不能为空".to_string()));
    }
    let parsed = normalize_base_url(trimmed)?;
    Ok(parsed.as_str().trim_end_matches('/').to_string())
}
