use std::collections::{BTreeSet, HashMap, HashSet};

use axum::Json;
use axum::Router;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{get, patch, post};
use chrono::Utc;
use serde::{Deserialize, Serialize};

use crate::AppState;
use crate::api::downloads::{PushDownloadRequest, push_torrent_to_downloader};
use crate::auth::AuthUser;
use crate::db::subscriptions::{
    CreateSubscriptionInput, SubscriptionWithEpisodes, UpdateSubscriptionPatch, UpsertEpisodeInput,
};
use crate::domain::{MediaServer, MediaType, SearchQuery, TorrentItem};
use crate::error::{AppError, AppResult};
use crate::indexer::registry::build_indexer;
use crate::organizer::emby::EmbyClient;
use crate::organizer::tmdb::TmdbClient;
use crate::parser::is_season_pack;
use crate::selector::{SiteScoringMeta, select_and_rank};

const SEARCH_CACHE_TTL_SECS: i64 = 15 * 60;

pub fn subscriptions_router() -> Router<AppState> {
    Router::new()
        .route(
            "/subscriptions",
            get(list_subscriptions).post(create_subscription),
        )
        .route(
            "/subscriptions/{id}",
            patch(update_subscription).delete(delete_subscription),
        )
        .route("/subscriptions/{id}/sync", post(sync_subscription))
}

#[derive(Debug, Deserialize)]
pub struct CreateSubscriptionRequest {
    pub tmdb_id: i64,
    pub media_type: MediaType,
    pub season_number: Option<i64>,
    pub scoring_profile_id: Option<i64>,
    pub site_ids: Option<Vec<i64>>,
    // Optional metadata hints used if TMDB is not configured
    pub title: Option<String>,
    pub original_title: Option<String>,
    pub year: Option<i64>,
    pub poster_path: Option<String>,
    pub imdb_id: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct UpdateSubscriptionRequest {
    pub status: Option<String>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub scoring_profile_id: Option<Option<i64>>,
    pub site_ids: Option<Vec<i64>>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub season_number: Option<Option<i64>>,
}

/// Distinguishes omitted JSON field (`None` = keep existing) from explicit `null` (`Some(None)` = clear)
/// and explicit value (`Some(Some(v))` = update).
fn deserialize_double_option<'de, T, D>(deserializer: D) -> Result<Option<Option<T>>, D::Error>
where
    T: Deserialize<'de>,
    D: serde::Deserializer<'de>,
{
    Deserialize::deserialize(deserializer).map(Some)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SubscriptionSyncResult {
    pub matched: usize,
    pub pushed: usize,
    pub message: String,
}

async fn list_subscriptions(
    _auth: AuthUser,
    State(state): State<AppState>,
) -> AppResult<Json<Vec<SubscriptionWithEpisodes>>> {
    let subs = state.db.list_subscriptions().await?;
    Ok(Json(subs))
}

async fn create_subscription(
    _auth: AuthUser,
    State(state): State<AppState>,
    Json(req): Json<CreateSubscriptionRequest>,
) -> AppResult<(StatusCode, Json<SubscriptionWithEpisodes>)> {
    if req.tmdb_id <= 0 {
        return Err(AppError::BadRequest(
            "tmdb_id must be a positive integer".to_string(),
        ));
    }

    let settings = state.db.load_settings(&state.cipher).await?;
    let tmdb = TmdbClient::from_settings(&settings, &state.http_clients).ok();

    let mut title = req
        .title
        .clone()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| format!("TMDB #{}", req.tmdb_id));
    let mut original_title = req.original_title.clone();
    let mut year = req.year;
    let mut poster_path = req.poster_path.clone();
    let mut imdb_id = req.imdb_id.clone();
    let mut initial_episodes: Vec<UpsertEpisodeInput> = Vec::new();

    if let Some(ref client) = tmdb {
        match req.media_type {
            MediaType::Movie => {
                if let Ok(detail) = client.get_movie_detail(req.tmdb_id).await {
                    title = detail.title;
                    original_title = detail.original_title;
                    year = detail.year.map(i64::from);
                    poster_path = detail.poster_path;
                    imdb_id = detail.imdb_id.or(imdb_id);
                }
            }
            MediaType::Tv => {
                if let Ok(detail) = client.get_tv_detail(req.tmdb_id).await {
                    title = detail.title;
                    original_title = detail.original_title;
                    year = detail.year.map(i64::from);
                    poster_path = detail.poster_path;
                    imdb_id = detail.imdb_id.or(imdb_id);

                    let seasons_to_fetch: Vec<u32> = match req.season_number {
                        Some(s) if s > 0 => vec![s as u32],
                        _ => detail
                            .seasons
                            .iter()
                            .filter(|s| s.season_number > 0)
                            .map(|s| s.season_number)
                            .collect(),
                    };

                    for s_num in seasons_to_fetch {
                        if let Ok(eps) = client.get_tv_season_episodes(req.tmdb_id, s_num).await {
                            for ep in eps {
                                initial_episodes.push(UpsertEpisodeInput {
                                    season: i64::from(ep.season_number),
                                    episode: i64::from(ep.episode_number),
                                    air_date: ep.air_date,
                                    status: "missing".to_string(),
                                });
                            }
                        }
                    }
                }
            }
        }
    }

    let scoring_profile_id = match req.scoring_profile_id {
        Some(id) => Some(id),
        None => {
            let def = state.db.get_default_scoring_profile().await?;
            if def.id > 0 { Some(def.id) } else { None }
        }
    };

    let media_type_str = match req.media_type {
        MediaType::Movie => "movie",
        MediaType::Tv => "tv",
    };

    let created = state
        .db
        .create_subscription(&CreateSubscriptionInput {
            tmdb_id: req.tmdb_id,
            imdb_id,
            media_type: media_type_str.to_string(),
            title: title.clone(),
            original_title,
            year,
            poster_path,
            season_number: req.season_number,
            scoring_profile_id,
            site_ids: req.site_ids.unwrap_or_default(),
            status: "active".to_string(),
        })
        .await?;

    if !initial_episodes.is_empty() {
        state
            .db
            .upsert_subscription_episodes(created.id, &initial_episodes)
            .await?;
    }

    // Immediate Emby deduplication check if configured
    if let Some(emby) = EmbyClient::from_settings(&settings, &state.http_clients) {
        match req.media_type {
            MediaType::Movie => {
                if let Ok(true) = emby.has_movie(req.tmdb_id).await {
                    let _ = state
                        .db
                        .update_subscription(
                            created.id,
                            &UpdateSubscriptionPatch {
                                status: Some("completed".to_string()),
                                ..Default::default()
                            },
                        )
                        .await;
                }
            }
            MediaType::Tv => {
                if let Ok(existing_eps) = emby.existing_episodes(req.tmdb_id).await {
                    let _ = state
                        .db
                        .mark_episodes_in_emby(created.id, &existing_eps)
                        .await;
                }
            }
        }
    }

    let _ = state
        .db
        .record_event(
            "info",
            "subscription",
            "新增影视订阅",
            &format!("已订阅 {title} (TMDB {})", req.tmdb_id),
            None,
        )
        .await;

    let full = state
        .db
        .get_subscription(created.id)
        .await?
        .unwrap_or(created);

    Ok((StatusCode::CREATED, Json(full)))
}

async fn update_subscription(
    _auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Json(req): Json<UpdateSubscriptionRequest>,
) -> AppResult<Json<SubscriptionWithEpisodes>> {
    let updated = state
        .db
        .update_subscription(
            id,
            &UpdateSubscriptionPatch {
                status: req.status,
                scoring_profile_id: req.scoring_profile_id,
                site_ids: req.site_ids,
                season_number: req.season_number,
                ..Default::default()
            },
        )
        .await?
        .ok_or_else(|| AppError::NotFound(format!("subscription {id} not found")))?;

    Ok(Json(updated))
}

async fn delete_subscription(
    _auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> AppResult<Json<serde_json::Value>> {
    let deleted = state.db.delete_subscription(id).await?;
    if !deleted {
        return Err(AppError::NotFound(format!("subscription {id} not found")));
    }
    Ok(Json(serde_json::json!({ "ok": true })))
}

async fn sync_subscription(
    _auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> AppResult<Json<SubscriptionSyncResult>> {
    let result = sync_single_subscription(&state, id).await?;
    Ok(Json(result))
}

/// Core subscription matcher shared between `POST /api/v1/subscriptions/{id}/sync` and the
/// periodic background scheduler:
/// 1. Refreshes TV episode list from TMDB (if configured).
/// 2. Deduplicates against Emby library (`in_emby`).
/// 3. Queries local RSS cache first, falling back to cached on-demand PT site search.
/// 4. Applies scoring profile hard filters & weighted ranking.
/// 5. Pushes best matching torrent(s) to Transmission and updates episode status.
pub async fn sync_single_subscription(
    state: &AppState,
    subscription_id: i64,
) -> AppResult<SubscriptionSyncResult> {
    let Some(mut sub) = state.db.get_subscription(subscription_id).await? else {
        return Err(AppError::NotFound(format!(
            "subscription {subscription_id} not found"
        )));
    };

    if sub.status != "active" {
        return Ok(SubscriptionSyncResult {
            matched: 0,
            pushed: 0,
            message: format!("订阅当前状态为 '{}'，已跳过巡检", sub.status),
        });
    }

    let media_type = match sub.media_type.as_str() {
        "movie" => MediaType::Movie,
        "tv" => MediaType::Tv,
        other => {
            return Err(AppError::BadRequest(format!(
                "invalid media_type in subscription: {other}"
            )));
        }
    };

    let settings = state.db.load_settings(&state.cipher).await?;
    let tmdb = TmdbClient::from_settings(&settings, &state.http_clients).ok();
    let emby = EmbyClient::from_settings(&settings, &state.http_clients);

    // Step 1: Refresh TV episodes from TMDB so newly announced/aired episodes are tracked
    if media_type == MediaType::Tv
        && let Some(ref client) = tmdb
        && let Ok(detail) = client.get_tv_detail(sub.tmdb_id).await
    {
        if sub.imdb_id.is_none() && detail.imdb_id.is_some() {
            let _ = state
                .db
                .update_subscription(
                    sub.id,
                    &UpdateSubscriptionPatch {
                        imdb_id: detail.imdb_id.clone(),
                        ..Default::default()
                    },
                )
                .await;
            sub.imdb_id = detail.imdb_id;
        }

        let seasons_to_fetch: Vec<u32> = match sub.season_number {
            Some(s) if s > 0 => vec![s as u32],
            _ => detail
                .seasons
                .iter()
                .filter(|s| s.season_number > 0)
                .map(|s| s.season_number)
                .collect(),
        };

        let mut fresh_eps = Vec::new();
        for s_num in seasons_to_fetch {
            if let Ok(eps) = client.get_tv_season_episodes(sub.tmdb_id, s_num).await {
                for ep in eps {
                    fresh_eps.push(UpsertEpisodeInput {
                        season: i64::from(ep.season_number),
                        episode: i64::from(ep.episode_number),
                        air_date: ep.air_date,
                        status: "missing".to_string(),
                    });
                }
            }
        }
        if !fresh_eps.is_empty() {
            state
                .db
                .upsert_subscription_episodes(sub.id, &fresh_eps)
                .await?;
        }
    }

    // Step 2: Emby library deduplication
    if let Some(ref emby_client) = emby {
        match media_type {
            MediaType::Movie => {
                if let Ok(true) = emby_client.has_movie(sub.tmdb_id).await {
                    state
                        .db
                        .update_subscription(
                            sub.id,
                            &UpdateSubscriptionPatch {
                                status: Some("completed".to_string()),
                                ..Default::default()
                            },
                        )
                        .await?;
                    return Ok(SubscriptionSyncResult {
                        matched: 0,
                        pushed: 0,
                        message: "Emby 媒体库已存在该电影，订阅已标记完成".to_string(),
                    });
                }
            }
            MediaType::Tv => {
                if let Ok(existing) = emby_client.existing_episodes(sub.tmdb_id).await {
                    let _ = state.db.mark_episodes_in_emby(sub.id, &existing).await;
                }
            }
        }
    }

    // Reload subscription with updated episode states
    sub = state
        .db
        .get_subscription(sub.id)
        .await?
        .ok_or_else(|| AppError::NotFound(format!("subscription {} disappeared", sub.id)))?;

    // Check if anything is actually needed before hitting RSS/sites
    let today = Utc::now().format("%Y-%m-%d").to_string();
    let mut missing_episodes: BTreeSet<(u32, u32)> = BTreeSet::new();
    if media_type == MediaType::Movie {
        if state.db.has_active_task_for_subscription(sub.id).await? {
            return Ok(SubscriptionSyncResult {
                matched: 0,
                pushed: 0,
                message: "电影已在下载或整理队列中，跳过重复推送".to_string(),
            });
        }
    } else {
        for ep in &sub.episodes {
            if ep.status != "missing" {
                continue;
            }
            if let Some(ref air) = ep.air_date
                && !air.is_empty()
                && air.as_str() > today.as_str()
            {
                continue;
            }
            missing_episodes.insert((ep.season as u32, ep.episode as u32));
        }

        if missing_episodes.is_empty() && !sub.episodes.is_empty() {
            return Ok(SubscriptionSyncResult {
                matched: 0,
                pushed: 0,
                message: "所有已播剧集均在 Emby 中或正在下载，无需搜种".to_string(),
            });
        }
    }

    // Load scoring profile
    let profile = match sub.scoring_profile_id {
        Some(pid) => match state.db.get_scoring_profile(pid).await? {
            Some(p) => p,
            None => state.db.get_default_scoring_profile().await?,
        },
        None => state.db.get_default_scoring_profile().await?,
    };
    let (filters, weights) = (profile.hard_filters, profile.weights);

    // Determine eligible enabled sites
    let all_sites = state.db.list_enabled_sites(&state.cipher).await?;
    let allowed_set: Option<HashSet<i64>> = if sub.site_ids.is_empty() {
        None
    } else {
        Some(sub.site_ids.iter().copied().collect())
    };
    let sites: Vec<_> = all_sites
        .into_iter()
        .filter(|s| allowed_set.as_ref().is_none_or(|set| set.contains(&s.id)))
        .collect();

    if sites.is_empty() {
        return Ok(SubscriptionSyncResult {
            matched: 0,
            pushed: 0,
            message: "没有可用的已启用站点".to_string(),
        });
    }

    let site_metas: HashMap<i64, SiteScoringMeta> = sites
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
    let allowed_site_ids: Vec<i64> = sites.iter().map(|s| s.id).collect();

    // Step 3A: Query local RSS cache first (zero risk to PT sites), checking both localized
    // title and original_title (e.g. English PT torrent titles when TMDB returns zh-CN title).
    let mut candidates: Vec<TorrentItem> = Vec::new();
    let mut seen_rss: HashSet<(i64, String)> = HashSet::new();

    let rss_rows = state
        .db
        .search_rss_for_media(
            Some(sub.title.as_str()),
            sub.imdb_id.as_deref(),
            Some(sub.tmdb_id),
            Some(&allowed_site_ids),
            100,
        )
        .await
        .unwrap_or_default();

    for row in rss_rows {
        let item = row.to_torrent_item();
        if seen_rss.insert((item.site_id, item.site_torrent_id.clone())) {
            candidates.push(item);
        }
    }

    if let Some(orig) = sub
        .original_title
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case(sub.title.trim()))
    {
        let orig_rows = state
            .db
            .search_rss_for_media(Some(orig), None, None, Some(&allowed_site_ids), 100)
            .await
            .unwrap_or_default();
        for row in orig_rows {
            let item = row.to_torrent_item();
            if seen_rss.insert((item.site_id, item.site_torrent_id.clone())) {
                candidates.push(item);
            }
        }
    }

    filter_conflicting_imdb(&mut candidates, sub.imdb_id.as_deref());

    let mut ranked = select_and_rank(candidates.clone(), &filters, &weights, &site_metas, true);
    let need_live_search = match media_type {
        MediaType::Movie => !ranked.iter().any(|c| c.passed),
        MediaType::Tv => !covers_any_missing(&ranked, &missing_episodes, sub.season_number),
    };

    // Step 3B: On-demand rate-limited site search with 15-min search_cache fallback
    if need_live_search {
        let query = SearchQuery {
            keyword: Some(
                sub.original_title
                    .as_deref()
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or(&sub.title)
                    .to_string(),
            ),
            imdb_id: sub.imdb_id.clone(),
            media_type: Some(media_type),
        };

        for site in &sites {
            let cache_key = build_sub_search_cache_key(site.id, &query);
            if let Ok(Some(cached)) = state.db.get_search_cache(&cache_key).await {
                candidates.extend(cached);
                continue;
            }

            let cfg = site.to_indexer_config();
            let Ok(indexer) = build_indexer(
                &cfg,
                state.http_clients.clone(),
                state.rate_limiter.clone(),
                &state.templates,
            ) else {
                continue;
            };

            match indexer.search(&query).await {
                Ok(items) => {
                    let _ = state
                        .db
                        .put_search_cache(&cache_key, site.id, &items, SEARCH_CACHE_TTL_SECS)
                        .await;
                    candidates.extend(items);
                }
                Err(err) => {
                    tracing::warn!(
                        site = %site.code,
                        subscription_id = sub.id,
                        error = %err,
                        "Subscription on-demand site search failed"
                    );
                }
            }
        }

        filter_conflicting_imdb(&mut candidates, sub.imdb_id.as_deref());
        ranked = select_and_rank(candidates, &filters, &weights, &site_metas, true);
    }

    let passing: Vec<_> = ranked.into_iter().filter(|c| c.passed).collect();
    if passing.is_empty() {
        return Ok(SubscriptionSyncResult {
            matched: 0,
            pushed: 0,
            message: "已检索 RSS 缓存与站点，未找到通过选种过滤条件的候选种子".to_string(),
        });
    }

    // Step 4: Match & push to Transmission
    let mut matched = 0usize;
    let mut pushed = 0usize;

    match media_type {
        MediaType::Movie => {
            matched = passing.len();
            let best = &passing[0];
            let push_req = PushDownloadRequest {
                site_id: best.item.site_id,
                site_torrent_id: best.item.site_torrent_id.clone(),
                download_url: best.item.download_url.clone(),
                title: best.item.title.clone(),
                tmdb_id: Some(sub.tmdb_id),
                media_type: Some("movie".to_string()),
                subscription_id: Some(sub.id),
                downloader_id: None,
                size_bytes: Some(best.item.size_bytes),
                info_hash: best.item.info_hash.clone(),
            };
            push_torrent_to_downloader(state, &push_req).await?;
            pushed = 1;
        }
        MediaType::Tv => {
            // Track remaining missing episodes so each episode is pushed at most once
            for cand in &passing {
                if !missing_episodes.is_empty() {
                    let covered =
                        episodes_covered_by_candidate(cand, &missing_episodes, sub.season_number);
                    if covered.is_empty() {
                        continue;
                    }
                    matched += 1;

                    let push_req = PushDownloadRequest {
                        site_id: cand.item.site_id,
                        site_torrent_id: cand.item.site_torrent_id.clone(),
                        download_url: cand.item.download_url.clone(),
                        title: cand.item.title.clone(),
                        tmdb_id: Some(sub.tmdb_id),
                        media_type: Some("tv".to_string()),
                        subscription_id: Some(sub.id),
                        downloader_id: None,
                        size_bytes: Some(cand.item.size_bytes),
                        info_hash: cand.item.info_hash.clone(),
                    };

                    match push_torrent_to_downloader(state, &push_req).await {
                        Ok(task) => {
                            pushed += 1;
                            for &(s, e) in &covered {
                                let _ = state
                                    .db
                                    .set_episode_status(
                                        sub.id,
                                        i64::from(s),
                                        i64::from(e),
                                        "downloading",
                                        Some(task.id),
                                    )
                                    .await;
                                missing_episodes.remove(&(s, e));
                            }
                            if missing_episodes.is_empty() {
                                break;
                            }
                        }
                        Err(err) => {
                            tracing::warn!(
                                subscription_id = sub.id,
                                torrent = %cand.item.title,
                                error = %err,
                                "Failed to push matched subscription torrent"
                            );
                        }
                    }
                } else {
                    // Subscription has no TMDB episode rows yet; push best matching candidate once
                    matched = 1;
                    let push_req = PushDownloadRequest {
                        site_id: cand.item.site_id,
                        site_torrent_id: cand.item.site_torrent_id.clone(),
                        download_url: cand.item.download_url.clone(),
                        title: cand.item.title.clone(),
                        tmdb_id: Some(sub.tmdb_id),
                        media_type: Some("tv".to_string()),
                        subscription_id: Some(sub.id),
                        downloader_id: None,
                        size_bytes: Some(cand.item.size_bytes),
                        info_hash: cand.item.info_hash.clone(),
                    };
                    push_torrent_to_downloader(state, &push_req).await?;
                    pushed = 1;
                    break;
                }
            }
        }
    }

    let message = if pushed > 0 {
        let _ = state
            .db
            .record_event(
                "info",
                "subscription",
                "订阅自动命中并推送下载",
                &format!("{} 命中 {} 个候选，已推送 {} 个种子", sub.title, matched, pushed),
                None,
            )
            .await;
        format!("匹配到 {matched} 个候选种子，成功推送 {pushed} 个至下载器")
    } else {
        "未匹配到对应缺失集数的合格种子".to_string()
    };

    Ok(SubscriptionSyncResult {
        matched,
        pushed,
        message,
    })
}

fn covers_any_missing(
    ranked: &[crate::selector::ScoredTorrent],
    missing: &BTreeSet<(u32, u32)>,
    sub_season: Option<i64>,
) -> bool {
    if missing.is_empty() {
        return ranked.iter().any(|c| c.passed);
    }
    ranked
        .iter()
        .filter(|c| c.passed)
        .any(|c| !episodes_covered_by_candidate(c, missing, sub_season).is_empty())
}

fn episodes_covered_by_candidate(
    cand: &crate::selector::ScoredTorrent,
    missing: &BTreeSet<(u32, u32)>,
    sub_season: Option<i64>,
) -> Vec<(u32, u32)> {
    let parsed_season = cand.parsed.season.or(sub_season.map(|s| s as u32));

    if is_season_pack(&cand.item.title, &cand.parsed) {
        let Some(season) = parsed_season else {
            return Vec::new();
        };
        if let Some(target_s) = sub_season
            && i64::from(season) != target_s
        {
            return Vec::new();
        }
        return missing
            .iter()
            .copied()
            .filter(|&(s, _)| s == season)
            .collect();
    }

    if cand.parsed.episodes.is_empty() {
        return Vec::new();
    }

    let season = parsed_season.unwrap_or(1);
    if let Some(target_s) = sub_season
        && i64::from(season) != target_s
    {
        return Vec::new();
    }

    cand.parsed
        .episodes
        .iter()
        .copied()
        .map(|ep| (season, ep))
        .filter(|pair| missing.contains(pair))
        .collect()
}

fn build_sub_search_cache_key(site_id: i64, query: &SearchQuery) -> String {
    let mt = match query.media_type {
        Some(MediaType::Movie) => "movie",
        Some(MediaType::Tv) => "tv",
        None => "all",
    };
    let imdb = query.imdb_id.as_deref().unwrap_or("");
    let kw = query
        .keyword
        .as_deref()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    format!("sub:{site_id}:{mt}:{imdb}:{kw}")
}

/// Remove candidates that carry an explicit IMDb ID conflicting with the subscription's IMDb ID
/// (case-insensitive), preventing false keyword FTS matches from downloading the wrong movie/show.
fn filter_conflicting_imdb(candidates: &mut Vec<TorrentItem>, expected_imdb: Option<&str>) {
    let Some(expected) = expected_imdb.map(str::trim).filter(|s| !s.is_empty()) else {
        return;
    };
    candidates.retain(|item| {
        item.imdb_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .is_none_or(|cand_imdb| cand_imdb.eq_ignore_ascii_case(expected))
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::PromoType;

    fn dummy_item(id: &str, imdb_id: Option<&str>) -> TorrentItem {
        TorrentItem {
            site_id: 1,
            site_code: "hdsky".to_string(),
            site_torrent_id: id.to_string(),
            info_hash: None,
            title: format!("Item {id}"),
            subtitle: String::new(),
            imdb_id: imdb_id.map(str::to_string),
            size_bytes: 1_000_000,
            seeders: 10,
            leechers: 1,
            promo: PromoType::Free,
            has_hr: false,
            download_url: "https://example.test/dl".to_string(),
            details_url: None,
            published_at: None,
        }
    }

    #[test]
    fn filter_conflicting_imdb_excludes_mismatched_and_keeps_matching_or_none() {
        let mut items = vec![
            dummy_item("1", Some("tt15239678")),
            dummy_item("2", Some("TT15239678")),
            dummy_item("3", Some("tt1160419")), // Dune Part One vs Part Two conflict
            dummy_item("4", None),              // No IMDb tag on RSS item -> keep
        ];

        filter_conflicting_imdb(&mut items, Some("tt15239678"));
        let kept: Vec<&str> = items.iter().map(|i| i.site_torrent_id.as_str()).collect();
        assert_eq!(kept, vec!["1", "2", "4"]);
    }
}
