use std::collections::{BTreeSet, HashMap, HashSet};

use axum::Json;
use axum::Router;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{get, patch, post};
use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};

use crate::AppState;
use crate::api::downloads::{PushDownloadRequest, push_torrent_to_downloader};
use crate::auth::AuthUser;
use crate::db::rss::RssTorrentRow;
use crate::db::subscriptions::{
    CreateSubscriptionInput, SubscriptionWithEpisodes, UpdateSubscriptionPatch, UpsertEpisodeInput,
};
use crate::domain::{MediaServer, MediaType, TorrentItem};
use crate::error::{AppError, AppResult};
use crate::organizer::emby::EmbyClient;
use crate::organizer::tmdb::TmdbClient;
use crate::parser::is_season_pack;
use crate::selector::{SiteScoringMeta, select_and_rank};

const RSS_PUBLISH_CLOCK_GRACE_MINS: i64 = 60;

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

    let media_type_str = match req.media_type {
        MediaType::Movie => "movie",
        MediaType::Tv => "tv",
    };
    let normalized_season = match req.media_type {
        MediaType::Movie => None,
        MediaType::Tv => req.season_number.filter(|&s| s > 0),
    };

    // Prevent duplicate or conflicting subscriptions for the same TMDB entry
    let existing = state
        .db
        .find_subscriptions_by_tmdb(req.tmdb_id, media_type_str)
        .await?;
    validate_subscription_scope_conflict(
        &existing,
        None,
        req.media_type,
        normalized_season,
    )?;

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

                    let seasons_to_fetch: Vec<u32> = match normalized_season {
                        Some(s) => vec![s as u32],
                        None => detail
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
            season_number: normalized_season,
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
                    let _ = state
                        .db
                        .maybe_complete_season_subscription(created.id)
                        .await;
                }
            }
        }
    }

    let scope_note = match normalized_season {
        Some(s) => format!(" 第 {s} 季"),
        None => String::new(),
    };
    let _ = state
        .db
        .record_event(
            "info",
            "subscription",
            "新增影视订阅",
            &format!("已订阅 {title}{scope_note} (TMDB {})", req.tmdb_id),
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
    let existing = state
        .db
        .get_subscription(id)
        .await?
        .ok_or_else(|| AppError::NotFound(format!("subscription {id} not found")))?;

    let normalized_season_patch = match req.season_number {
        Some(raw) => {
            if existing.media_type == "tv" {
                Some(raw.filter(|&s| s > 0))
            } else {
                Some(None)
            }
        }
        None => None,
    };

    let season_changed = normalized_season_patch
        .is_some_and(|next_season| next_season != existing.season_number);

    if let Some(next_season) = normalized_season_patch
        && existing.media_type == "tv"
    {
        let siblings = state
            .db
            .find_subscriptions_by_tmdb(existing.tmdb_id, &existing.media_type)
            .await?;
        validate_subscription_scope_conflict(&siblings, Some(id), MediaType::Tv, next_season)?;
    }

    let updated = state
        .db
        .update_subscription(
            id,
            &UpdateSubscriptionPatch {
                status: req.status.clone(),
                scoring_profile_id: req.scoring_profile_id,
                site_ids: req.site_ids,
                season_number: normalized_season_patch,
                ..Default::default()
            },
        )
        .await?
        .ok_or_else(|| AppError::NotFound(format!("subscription {id} not found")))?;

    if season_changed && updated.media_type == "tv" {
        if let Some(target_season) = updated.season_number {
            state
                .db
                .delete_episodes_outside_season(id, target_season)
                .await?;
        }

        let settings = state.db.load_settings(&state.cipher).await?;
        if let Ok(client) = TmdbClient::from_settings(&settings, &state.http_clients)
            && let Ok(detail) = client.get_tv_detail(updated.tmdb_id).await
        {
            let seasons_to_fetch: Vec<u32> = match updated.season_number {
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
                if let Ok(eps) = client.get_tv_season_episodes(updated.tmdb_id, s_num).await {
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
                    .upsert_subscription_episodes(id, &fresh_eps)
                    .await?;
            }
        }

        if let Some(emby) = EmbyClient::from_settings(&settings, &state.http_clients)
            && let Ok(existing_eps) = emby.existing_episodes(updated.tmdb_id).await
        {
            let _ = state.db.mark_episodes_in_emby(id, &existing_eps).await;
        }

        if req.status.is_none() {
            if updated.season_number.is_some() {
                let completed = state.db.maybe_complete_season_subscription(id).await?;
                if !completed && updated.status == "completed" {
                    let _ = state
                        .db
                        .update_subscription(
                            id,
                            &UpdateSubscriptionPatch {
                                status: Some("active".to_string()),
                                ..Default::default()
                            },
                        )
                        .await;
                }
            } else if updated.status == "completed" {
                let _ = state
                    .db
                    .update_subscription(
                        id,
                        &UpdateSubscriptionPatch {
                            status: Some("active".to_string()),
                            ..Default::default()
                        },
                    )
                    .await;
            }
        }
    }

    let final_sub = state
        .db
        .get_subscription(id)
        .await?
        .ok_or_else(|| AppError::NotFound(format!("subscription {id} not found")))?;

    Ok(Json(final_sub))
}

fn validate_subscription_scope_conflict(
    existing: &[SubscriptionWithEpisodes],
    ignore_id: Option<i64>,
    media_type: MediaType,
    target_season: Option<i64>,
) -> AppResult<()> {
    let others: Vec<&SubscriptionWithEpisodes> = existing
        .iter()
        .filter(|s| ignore_id.is_none_or(|id| s.id != id))
        .collect();

    if others.is_empty() {
        return Ok(());
    }

    if media_type == MediaType::Movie {
        return Err(AppError::Conflict("该电影已在追更订阅中，无需重复订阅".to_string()));
    }

    for sub in &others {
        if sub.season_number == target_season {
            let label = match target_season {
                Some(s) => format!("第 {s} 季"),
                None => "整剧（全季）".to_string(),
            };
            return Err(AppError::Conflict(format!(
                "「{}」{label} 已在追更订阅中，无需重复订阅",
                sub.title
            )));
        }
        if sub.season_number.is_none() && target_season.is_some() {
            return Err(AppError::Conflict(format!(
                "「{}」已订阅整剧（全季），无需再单独订阅单季",
                sub.title
            )));
        }
        if sub.season_number.is_some() && target_season.is_none() {
            return Err(AppError::Conflict(format!(
                "「{}」已有单季订阅，请先取消单季订阅或直接将其切换为「整剧（全季）」",
                sub.title
            )));
        }
    }

    Ok(())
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
/// 3. Matches ONLY newly arrived local RSS torrents (`fetched_at >= sub.created_at`, zero live site search).
/// 4. Applies scoring profile hard filters & weighted ranking.
/// 5. Pushes best matching new torrent(s) to Transmission and updates episode status.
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
            if state.db.maybe_complete_season_subscription(sub.id).await? {
                return Ok(SubscriptionSyncResult {
                    matched: 0,
                    pushed: 0,
                    message: "该季所有剧集均已入库，订阅已标记完成".to_string(),
                });
            }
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

    // Step 3: Match ONLY new local RSS arrivals after subscription creation (zero live PT site search;
    // historical/backlog torrents are selected manually in the 选片 workspace).
    let sub_created_at = parse_utc_timestamp(&sub.created_at);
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
        if !is_new_rss_for_subscription(&row, sub_created_at) {
            continue;
        }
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
            if !is_new_rss_for_subscription(&row, sub_created_at) {
                continue;
            }
            let item = row.to_torrent_item();
            if seen_rss.insert((item.site_id, item.site_torrent_id.clone())) {
                candidates.push(item);
            }
        }
    }

    filter_conflicting_imdb(&mut candidates, sub.imdb_id.as_deref());

    let ranked = select_and_rank(candidates, &filters, &weights, &site_metas, true);

    let passing: Vec<_> = ranked.into_iter().filter(|c| c.passed).collect();
    if passing.is_empty() {
        return Ok(SubscriptionSyncResult {
            matched: 0,
            pushed: 0,
            message: "暂未在订阅后的新 RSS 中发现符合条件的资源（历史资源请在选片页手动选种）"
                .to_string(),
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
            if !missing_episodes.is_empty() {
                // Greedily pick best candidate for remaining missing episodes:
                // prefer season packs covering >= 2 missing episodes before individual episodes.
                let mut attempted: HashSet<(i64, String)> = HashSet::new();
                while !missing_episodes.is_empty() {
                    let next_pick = passing
                        .iter()
                        .filter(|c| {
                            !attempted.contains(&(c.item.site_id, c.item.site_torrent_id.clone()))
                        })
                        .filter_map(|c| {
                            let covered = episodes_covered_by_candidate(
                                c,
                                &missing_episodes,
                                sub.season_number,
                            );
                            if covered.is_empty() {
                                None
                            } else {
                                let prefer_pack = is_season_pack(&c.item.title, &c.parsed)
                                    && covered.len() >= 2;
                                Some((c, covered, prefer_pack))
                            }
                        })
                        .max_by(|(c1, _, p1), (c2, _, p2)| {
                            p1.cmp(p2).then_with(|| {
                                c1.total_score
                                    .partial_cmp(&c2.total_score)
                                    .unwrap_or(std::cmp::Ordering::Equal)
                            })
                        });

                    let Some((cand, covered, _)) = next_pick else {
                        break;
                    };
                    attempted.insert((cand.item.site_id, cand.item.site_torrent_id.clone()));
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
                }
            } else if let Some(cand) = passing.first() {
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

fn parse_utc_timestamp(raw: &str) -> Option<DateTime<Utc>> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Ok(dt) = DateTime::parse_from_rfc3339(trimmed) {
        return Some(dt.with_timezone(&Utc));
    }
    if let Ok(naive) = chrono::NaiveDateTime::parse_from_str(trimmed, "%Y-%m-%d %H:%M:%S") {
        return Some(naive.and_utc());
    }
    None
}

/// Subscriptions only track newly arrived RSS releases after subscription creation:
/// - `fetched_at` (first-seen timestamp) must be `>= sub.created_at`.
/// - If `published_at` is present, it must also be within `RSS_PUBLISH_CLOCK_GRACE_MINS`
///   of `sub.created_at` (preventing old torrents from an initial RSS seed from auto-triggering).
fn is_new_rss_for_subscription(row: &RssTorrentRow, sub_created_at: Option<DateTime<Utc>>) -> bool {
    let Some(created_at) = sub_created_at else {
        return true;
    };
    if let Some(fetched_at) = parse_utc_timestamp(&row.fetched_at)
        && fetched_at < created_at
    {
        return false;
    }
    if let Some(pub_raw) = row.published_at.as_deref()
        && let Some(published_at) = parse_utc_timestamp(pub_raw)
    {
        let floor = created_at - Duration::minutes(RSS_PUBLISH_CLOCK_GRACE_MINS);
        if published_at < floor {
            return false;
        }
    }
    true
}

fn episodes_covered_by_candidate(
    cand: &crate::selector::ScoredTorrent,
    missing: &BTreeSet<(u32, u32)>,
    sub_season: Option<i64>,
) -> Vec<(u32, u32)> {
    if is_season_pack(&cand.item.title, &cand.parsed) {
        let Some((s_start, s_end)) = cand.parsed.season_range() else {
            return Vec::new();
        };
        if let Some(target_s) = sub_season {
            let target_u32 = target_s as u32;
            // Single-season subscription must match that exact season only (avoid grabbing S01-S04 packs)
            if s_start != target_u32 || s_end != target_u32 {
                return Vec::new();
            }
        }
        return missing
            .iter()
            .copied()
            .filter(|&(s, _)| s >= s_start && s <= s_end)
            .collect();
    }

    if cand.parsed.episodes.is_empty() {
        return Vec::new();
    }

    // Require explicit season for multi-season subscriptions; only assume season 1 for
    // season-less episode releases (e.g. `EP08`) when all missing episodes are in season 1.
    let season = match cand.parsed.season {
        Some(s) => s,
        None if missing.iter().all(|&(s, _)| s == 1) => 1,
        None => return Vec::new(),
    };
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
    fn episodes_covered_handles_multi_season_packs_and_rejects_unmarked_seasons() {
        use crate::parser::parse_title;
        use crate::selector::ScoredTorrent;

        let make_cand = |title: &str, score: f64| -> ScoredTorrent {
            let mut item = dummy_item(title, None);
            item.title = title.to_string();
            ScoredTorrent {
                parsed: parse_title(title),
                item,
                passed: true,
                reject_reasons: Vec::new(),
                total_score: score,
                breakdown: Vec::new(),
            }
        };

        let mut missing: BTreeSet<(u32, u32)> = BTreeSet::new();
        for e in 1..=3 {
            missing.insert((1, e));
            missing.insert((2, e));
        }

        // Multi-season pack S01-S02: covers both S01 and S02 for whole-show sub, rejected for S02-only sub
        let multi_pack = make_cand("Severance.S01-S02.2160p.WEB-DL-OurTV", 130.0);
        assert_eq!(
            episodes_covered_by_candidate(&multi_pack, &missing, None).len(),
            6
        );
        assert!(episodes_covered_by_candidate(&multi_pack, &missing, Some(2)).is_empty());

        // Season-less complete pack MUST NOT falsely match S02 subscription
        let unmarked_pack = make_cand("Severance.Complete.2160p.WEB-DL-OurTV", 130.0);
        assert!(episodes_covered_by_candidate(&unmarked_pack, &missing, Some(2)).is_empty());

        // Single-season S02 pack covers only S02
        let s2_pack = make_cand("Severance.S02.2160p.WEB-DL-OurTV", 125.0);
        let s2_covered = episodes_covered_by_candidate(&s2_pack, &missing, Some(2));
        assert_eq!(s2_covered, vec![(2, 1), (2, 2), (2, 3)]);
        assert!(episodes_covered_by_candidate(&s2_pack, &missing, Some(1)).is_empty());

        // Unmarked EP02 must NOT match S02 when S02 is missing, only S01-only missing sets
        let unmarked_ep = make_cand("Show.EP02.1080p.WEB-DL-OurTV", 120.0);
        assert!(episodes_covered_by_candidate(&unmarked_ep, &missing, Some(2)).is_empty());
        let s1_only: BTreeSet<(u32, u32)> = [(1, 1), (1, 2)].into_iter().collect();
        assert_eq!(
            episodes_covered_by_candidate(&unmarked_ep, &s1_only, Some(1)),
            vec![(1, 2)]
        );
    }

    #[test]
    fn scope_conflict_blocks_duplicates_and_whole_vs_single_overlap() {
        let make_sub = |id: i64, media_type: &str, season_number: Option<i64>| SubscriptionWithEpisodes {
            id,
            tmdb_id: 95396,
            imdb_id: None,
            media_type: media_type.to_string(),
            title: "Severance".to_string(),
            original_title: None,
            year: Some(2022),
            poster_path: None,
            season_number,
            scoring_profile_id: None,
            site_ids: Vec::new(),
            status: "active".to_string(),
            created_at: String::new(),
            updated_at: String::new(),
            episodes: Vec::new(),
        };

        let s1 = vec![make_sub(1, "tv", Some(1))];
        // Same season conflicts; distinct season is allowed; whole-series conflicts with existing single season
        assert!(validate_subscription_scope_conflict(&s1, None, MediaType::Tv, Some(1)).is_err());
        assert!(validate_subscription_scope_conflict(&s1, None, MediaType::Tv, Some(2)).is_ok());
        assert!(validate_subscription_scope_conflict(&s1, None, MediaType::Tv, None).is_err());
        // Updating the sole single-season sub to whole-series (ignoring self) is allowed
        assert!(validate_subscription_scope_conflict(&s1, Some(1), MediaType::Tv, None).is_ok());

        let whole = vec![make_sub(2, "tv", None)];
        assert!(validate_subscription_scope_conflict(&whole, None, MediaType::Tv, Some(2)).is_err());
        assert!(validate_subscription_scope_conflict(&whole, None, MediaType::Tv, None).is_err());
        assert!(validate_subscription_scope_conflict(&whole, Some(2), MediaType::Tv, Some(2)).is_ok());

        let mov = vec![make_sub(3, "movie", None)];
        assert!(validate_subscription_scope_conflict(&mov, None, MediaType::Movie, None).is_err());
    }

    #[test]
    fn new_rss_filter_excludes_historical_and_accepts_post_subscription_arrivals() {
        let sub_time = parse_utc_timestamp("2026-12-08T01:00:00Z");
        let make_row = |fetched_at: &str, published_at: Option<&str>| RssTorrentRow {
            id: 1,
            site_id: 1,
            site_code: "hdsky".to_string(),
            site_torrent_id: "100".to_string(),
            info_hash: None,
            title: "Severance.S02E09.2160p.WEB-DL-ADWeb".to_string(),
            subtitle: String::new(),
            imdb_id: None,
            tmdb_id: None,
            media_type: Some(MediaType::Tv),
            parsed: None,
            size_bytes: 5_000_000_000,
            seeders: 50,
            leechers: 2,
            promo: PromoType::Free,
            has_hr: false,
            download_url: "https://example.test/dl".to_string(),
            details_url: None,
            published_at: published_at.map(str::to_string),
            fetched_at: fetched_at.to_string(),
        };

        // Fetched before subscription -> rejected
        assert!(!is_new_rss_for_subscription(
            &make_row("2026-12-08T00:45:00Z", Some("2026-12-08T00:40:00Z")),
            sub_time
        ));
        // Fetched after subscription, but published days earlier (initial RSS backfill) -> rejected
        assert!(!is_new_rss_for_subscription(
            &make_row("2026-12-08T01:15:00Z", Some("2026-12-01T12:00:00Z")),
            sub_time
        ));
        // Fetched after subscription & published within grace window / after -> accepted
        assert!(is_new_rss_for_subscription(
            &make_row("2026-12-08T01:15:00Z", Some("2026-12-08T01:05:00Z")),
            sub_time
        ));
        assert!(is_new_rss_for_subscription(
            &make_row("2026-12-08T01:02:00Z", Some("2026-12-08T00:50:00Z")),
            sub_time
        ));
        // No published_at but first-seen at/after subscription -> accepted
        assert!(is_new_rss_for_subscription(
            &make_row("2026-12-08T01:00:00Z", None),
            sub_time
        ));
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
