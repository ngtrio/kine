//! REST API router for TMDB discovery, local RSS FTS5 search, and multi-site scored torrent search.

use std::collections::{HashMap, HashSet};

use axum::extract::{Path, Query, State};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use tokio::task::JoinSet;

use crate::AppState;
use crate::auth::AuthUser;
use crate::db::rss::{DEFAULT_SEARCH_CACHE_TTL_SECS, RssTorrentRow};
use crate::domain::{MediaType, SearchQuery, TorrentItem};
use crate::error::{AppError, AppResult};
use crate::indexer::registry::build_indexer;
use crate::organizer::tmdb::{TmdbClient, TmdbDetail, TmdbSearchItem};
use crate::selector::{ScoredTorrent, SiteScoringMeta, select_and_rank};

pub fn search_router() -> Router<AppState> {
    Router::new()
        .route("/tmdb/search", get(tmdb_search))
        .route("/tmdb/detail/{media_type}/{tmdb_id}", get(tmdb_detail))
        .route("/search/torrents", post(search_torrents))
        .route("/rss/search", get(rss_search))
}

// ============================================================================
// TMDB discovery endpoints
// ============================================================================

#[derive(Debug, Deserialize)]
pub struct TmdbSearchParams {
    #[serde(default)]
    pub q: String,
    #[serde(default = "default_media_type_all")]
    pub media_type: String,
    #[serde(default)]
    pub year: Option<u16>,
}

fn default_media_type_all() -> String {
    "all".to_string()
}

async fn tmdb_search(
    _auth: AuthUser,
    State(state): State<AppState>,
    Query(params): Query<TmdbSearchParams>,
) -> AppResult<Json<Vec<TmdbSearchItem>>> {
    let query = params.q.trim();
    if query.is_empty() {
        return Ok(Json(Vec::new()));
    }

    let settings = state.db.load_settings(&state.cipher).await?;
    let client = TmdbClient::from_settings(&settings, &state.http_clients)?;

    let results = match params.media_type.trim().to_ascii_lowercase().as_str() {
        "" | "all" => client.search_multi(query).await?,
        "movie" => client.search_movie(query, params.year).await?,
        "tv" => client.search_tv(query, params.year).await?,
        other => {
            return Err(AppError::BadRequest(format!(
                "invalid media_type '{other}'; expected 'all', 'movie', or 'tv'"
            )));
        }
    };

    Ok(Json(results))
}

async fn tmdb_detail(
    _auth: AuthUser,
    State(state): State<AppState>,
    Path((media_type, tmdb_id)): Path<(String, i64)>,
) -> AppResult<Json<TmdbDetail>> {
    let settings = state.db.load_settings(&state.cipher).await?;
    let client = TmdbClient::from_settings(&settings, &state.http_clients)?;

    let detail = match media_type.trim().to_ascii_lowercase().as_str() {
        "movie" => client.get_movie_detail(tmdb_id).await?,
        "tv" => client.get_tv_detail(tmdb_id).await?,
        other => {
            return Err(AppError::BadRequest(format!(
                "invalid media_type '{other}'; expected 'movie' or 'tv'"
            )));
        }
    };

    Ok(Json(detail))
}

// ============================================================================
// Local RSS FTS5 search endpoint
// ============================================================================

#[derive(Debug, Deserialize)]
pub struct RssSearchParams {
    #[serde(default)]
    pub q: String,
    #[serde(default = "default_rss_limit")]
    pub limit: i64,
}

fn default_rss_limit() -> i64 {
    50
}

async fn rss_search(
    _auth: AuthUser,
    State(state): State<AppState>,
    Query(params): Query<RssSearchParams>,
) -> AppResult<Json<Vec<RssTorrentRow>>> {
    let limit = params.limit.clamp(1, 200);
    let rows = state.db.search_rss_fts(&params.q, limit).await?;
    Ok(Json(rows))
}

// ============================================================================
// Multi-site aggregated scored torrent search endpoint
// ============================================================================

#[derive(Debug, Clone, Deserialize)]
pub struct SearchTorrentsRequest {
    pub keyword: Option<String>,
    pub imdb_id: Option<String>,
    pub tmdb_id: Option<i64>,
    pub media_type: Option<MediaType>,
    pub site_ids: Option<Vec<i64>>,
    pub scoring_profile_id: Option<i64>,
    #[serde(default)]
    pub use_cache: Option<bool>,
}

#[derive(Debug, Clone, Serialize)]
pub struct SiteSearchError {
    pub site_code: String,
    pub error: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct SearchTorrentsResponse {
    pub results: Vec<ScoredTorrent>,
    pub site_errors: Vec<SiteSearchError>,
}

async fn search_torrents(
    _auth: AuthUser,
    State(state): State<AppState>,
    Json(req): Json<SearchTorrentsRequest>,
) -> AppResult<Json<SearchTorrentsResponse>> {
    let mut keyword = clean_opt(req.keyword.as_deref());
    let mut imdb_id = clean_opt(req.imdb_id.as_deref());
    let media_type = req.media_type;

    // Best-effort TMDB enrichment when caller supplies `tmdb_id` without `imdb_id` or `keyword`
    if let Some(tmdb_id) = req.tmdb_id
        && (imdb_id.is_none() || keyword.is_none())
        && let Ok(settings) = state.db.load_settings(&state.cipher).await
        && let Ok(client) = TmdbClient::from_settings(&settings, &state.http_clients)
    {
        let detail_res = match media_type.unwrap_or(MediaType::Movie) {
            MediaType::Movie => client.get_movie_detail(tmdb_id).await,
            MediaType::Tv => client.get_tv_detail(tmdb_id).await,
        };
        if let Ok(detail) = detail_res {
            if imdb_id.is_none() {
                imdb_id = detail.imdb_id;
            }
            if keyword.is_none() {
                keyword = detail
                    .original_title
                    .filter(|s| !s.trim().is_empty())
                    .or_else(|| (!detail.title.trim().is_empty()).then_some(detail.title));
            }
        }
    }

    if keyword.is_none() && imdb_id.is_none() && req.tmdb_id.is_none() {
        return Err(AppError::BadRequest(
            "请至少提供 keyword、imdb_id 或 tmdb_id 之一进行检索".to_string(),
        ));
    }

    // Load scoring profile
    let profile = match req.scoring_profile_id {
        Some(pid) => state
            .db
            .get_scoring_profile(pid)
            .await?
            .ok_or_else(|| AppError::NotFound(format!("scoring profile {pid} not found")))?,
        None => state.db.get_default_scoring_profile().await?,
    };

    // Resolve target enabled sites
    let enabled_sites = state.db.list_enabled_sites(&state.cipher).await?;
    let site_filter: Option<HashSet<i64>> = req
        .site_ids
        .as_ref()
        .filter(|ids| !ids.is_empty())
        .map(|ids| ids.iter().copied().collect());

    let target_sites: Vec<_> = enabled_sites
        .into_iter()
        .filter(|s| match &site_filter {
            Some(allowed) => allowed.contains(&s.id),
            None => true,
        })
        .collect();

    let site_metas: HashMap<i64, SiteScoringMeta> = target_sites
        .iter()
        .map(|s| {
            (
                s.id,
                SiteScoringMeta {
                    allow_hr: s.allow_hr,
                    priority: s.priority,
                },
            )
        })
        .collect();
    let target_site_ids: Vec<i64> = target_sites.iter().map(|s| s.id).collect();

    let mut candidates: Vec<TorrentItem> = Vec::new();
    let mut site_errors: Vec<SiteSearchError> = Vec::new();

    // Layer 1: Local RSS cache (zero network cost, zero PT rate-limit impact)
    if !target_site_ids.is_empty() {
        let rss_hits = state
            .db
            .search_rss_for_media(
                keyword.as_deref(),
                imdb_id.as_deref(),
                req.tmdb_id,
                Some(&target_site_ids),
                100,
            )
            .await?;
        for row in rss_hits {
            candidates.push(row.to_torrent_item());
        }
    }

    // Layer 2: Multi-site on-demand search with short-TTL `search_cache`
    let search_query = SearchQuery {
        keyword: keyword.clone(),
        imdb_id: imdb_id.clone(),
        media_type,
    };

    let mut tasks = JoinSet::new();
    for site in target_sites {
        let state_cloned = state.clone();
        let query_cloned = search_query.clone();
        let use_cache = req.use_cache.unwrap_or(true);

        tasks.spawn(async move {
            let site_code = site.code.clone();
            let cache_key = build_search_cache_key(site.id, &query_cloned);

            if use_cache {
                match state_cloned.db.get_search_cache(&cache_key).await {
                    Ok(Some(cached)) => return Ok(cached),
                    Ok(None) => {}
                    Err(err) => {
                        tracing::warn!(site = %site_code, error = %err, "Failed reading search_cache");
                    }
                }
            }

            let indexer = match build_indexer(
                &site.to_indexer_config(),
                state_cloned.http_clients.clone(),
                state_cloned.rate_limiter.clone(),
                state_cloned.templates.as_ref(),
            ) {
                Ok(idx) => idx,
                Err(err) => {
                    return Err(SiteSearchError {
                        site_code,
                        error: err.to_string(),
                    });
                }
            };

            match indexer.search(&query_cloned).await {
                Ok(items) => {
                    if let Err(err) = state_cloned
                        .db
                        .put_search_cache(&cache_key, site.id, &items, DEFAULT_SEARCH_CACHE_TTL_SECS)
                        .await
                    {
                        tracing::warn!(site = %site_code, error = %err, "Failed writing search_cache");
                    }
                    Ok(items)
                }
                Err(err) => Err(SiteSearchError {
                    site_code,
                    error: err.to_string(),
                }),
            }
        });
    }

    while let Some(joined) = tasks.join_next().await {
        match joined {
            Ok(Ok(items)) => candidates.extend(items),
            Ok(Err(site_err)) => site_errors.push(site_err),
            Err(join_err) => {
                tracing::error!(error = %join_err, "Site search task panicked");
            }
        }
    }

    // Sort site_errors deterministically by site_code
    site_errors.sort_by(|a, b| a.site_code.cmp(&b.site_code));

    // Stage 3: Hard-filter, score, deduplicate across sites, and rank
    let results = select_and_rank(
        candidates,
        &profile.hard_filters,
        &profile.weights,
        &site_metas,
        true,
    );

    Ok(Json(SearchTorrentsResponse {
        results,
        site_errors,
    }))
}

fn build_search_cache_key(site_id: i64, query: &SearchQuery) -> String {
    let mt = match query.media_type {
        Some(MediaType::Movie) => "movie",
        Some(MediaType::Tv) => "tv",
        None => "any",
    };
    let imdb = query
        .imdb_id
        .as_deref()
        .map(|s| s.trim().to_ascii_lowercase())
        .unwrap_or_default();
    let kw = query
        .keyword
        .as_deref()
        .map(|s| s.trim().to_lowercase())
        .unwrap_or_default();
    format!("site:{site_id}:mt:{mt}:imdb:{imdb}:kw:{kw}")
}

fn clean_opt(val: Option<&str>) -> Option<String> {
    val.map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
}
