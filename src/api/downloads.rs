use std::collections::{HashMap, HashSet};
use std::time::Duration;

use axum::Json;
use axum::Router;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::routing::{delete, get, patch, post};
use serde::{Deserialize, Serialize};

use crate::AppState;
use crate::auth::AuthUser;
use crate::db::transfers::{
    CreateDownloaderInput, DownloadTask, DownloaderView, MediaTransfer, UpdateDownloaderPatch,
    UpsertDownloadTaskInput,
};
use crate::domain::{
    AddTorrentRequest, Downloader, MediaType, PromoType, TorrentFileInfo, TorrentItem, TorrentState,
};
use crate::downloader::rebase_remote_download_dir;
use crate::error::{AppError, AppResult};
use crate::indexer::registry::build_indexer;
use crate::organizer::pipeline::{organize_download_task, resolve_manual_transfer};
use crate::parser::{is_season_pack, parse_title};
use crate::scheduler::jobs::run_transmission_poll_once;

const LIVE_POLL_TIMEOUT_SECS: u64 = 3;

pub fn downloads_router() -> Router<AppState> {
    Router::new()
        .route("/downloaders", get(list_downloaders).post(create_downloader))
        .route(
            "/downloaders/{id}",
            patch(update_downloader).delete(delete_downloader),
        )
        .route("/downloaders/{id}/test", post(test_downloader))
        .route("/downloads/push", post(push_download))
        .route("/downloads/sync", post(sync_downloads))
        .route("/downloads", get(list_downloads))
        .route("/downloads/{id}", delete(delete_download))
        .route("/downloads/{id}/pause", post(pause_download))
        .route("/downloads/{id}/resume", post(resume_download))
        .route("/downloads/{id}/retry", post(retry_download_organize))
        .route("/transfers", get(list_transfers))
        .route("/transfers/pending", get(list_pending_transfers))
        .route("/transfers/{id}/resolve", post(resolve_transfer))
}

#[derive(Debug, Deserialize)]
pub struct CreateDownloaderRequest {
    pub name: String,
    pub kind: Option<String>,
    pub rpc_url: String,
    pub username: Option<String>,
    pub password: Option<String>,
    pub default_download_dir: String,
    pub managed_label: Option<String>,
    pub is_default: Option<bool>,
    pub enabled: Option<bool>,
}

#[derive(Debug, Deserialize)]
pub struct UpdateDownloaderRequest {
    pub name: Option<String>,
    pub kind: Option<String>,
    pub rpc_url: Option<String>,
    #[serde(default, deserialize_with = "deserialize_nullable_string")]
    pub username: Option<String>,
    #[serde(default, deserialize_with = "deserialize_nullable_string")]
    pub password: Option<String>,
    pub default_download_dir: Option<String>,
    pub managed_label: Option<String>,
    pub is_default: Option<bool>,
    pub enabled: Option<bool>,
}

/// Distinguishes an omitted JSON field (`None` = keep existing) from explicit `null` or `""`
/// (`Some("")` = clear optional column in SQLite).
fn deserialize_nullable_string<'de, D>(deserializer: D) -> Result<Option<String>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let opt = Option::<String>::deserialize(deserializer)?;
    Ok(Some(opt.unwrap_or_default()))
}

#[derive(Debug, Serialize)]
pub struct DownloaderTestResponse {
    pub ok: bool,
    pub version: Option<String>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct PushDownloadRequest {
    pub site_id: i64,
    pub site_torrent_id: String,
    pub download_url: String,
    pub title: String,
    pub tmdb_id: Option<i64>,
    pub media_type: Option<String>,
    pub subscription_id: Option<i64>,
    pub downloader_id: Option<i64>,
    pub size_bytes: Option<u64>,
    pub info_hash: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct ListLimitQuery {
    #[serde(default = "default_list_limit")]
    pub limit: i64,
}

#[derive(Debug, Deserialize)]
pub struct ListTransfersQuery {
    pub status: Option<String>,
    #[serde(default = "default_list_limit")]
    pub limit: i64,
}

fn default_list_limit() -> i64 {
    100
}

#[derive(Debug, Deserialize)]
pub struct ResolveTransferRequest {
    pub tmdb_id: i64,
    pub media_type: MediaType,
    pub season: Option<u32>,
    pub episode: Option<u32>,
}

#[derive(Debug, Default, Deserialize)]
pub struct DeleteDownloadQuery {
    #[serde(default)]
    pub delete_torrent: bool,
    #[serde(default)]
    pub delete_data: bool,
}

#[derive(Debug, Serialize)]
pub struct DeleteDownloadResponse {
    pub ok: bool,
    pub removed_from_downloader: bool,
}

#[derive(Debug, Serialize)]
pub struct SyncDownloadsResponse {
    pub ok: bool,
    pub processed: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct DownloadTaskLive {
    pub percent_done: f64,
    pub state: TorrentState,
    pub rate_download: u64,
    pub rate_upload: u64,
    pub eta_secs: Option<i64>,
    pub upload_ratio: f64,
    pub is_finished: bool,
    pub local_error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct DownloadTaskView {
    #[serde(flatten)]
    pub task: DownloadTask,
    pub live: Option<DownloadTaskLive>,
}

#[derive(Debug, Serialize)]
pub struct RetryOrganizeResponse {
    pub task: DownloadTask,
    pub linked: usize,
    pub manual_pending: usize,
    pub failed: usize,
}

async fn list_downloaders(
    _auth: AuthUser,
    State(state): State<AppState>,
) -> AppResult<Json<Vec<DownloaderView>>> {
    let rows = state.db.list_downloaders(&state.cipher).await?;
    Ok(Json(rows.iter().map(|r| r.to_view()).collect()))
}

async fn create_downloader(
    _auth: AuthUser,
    State(state): State<AppState>,
    Json(req): Json<CreateDownloaderRequest>,
) -> AppResult<(StatusCode, Json<DownloaderView>)> {
    if req.name.trim().is_empty() {
        return Err(AppError::BadRequest("downloader name is required".to_string()));
    }
    if req.rpc_url.trim().is_empty() {
        return Err(AppError::BadRequest("rpc_url is required".to_string()));
    }
    if req.default_download_dir.trim().is_empty() {
        return Err(AppError::BadRequest(
            "default_download_dir is required".to_string(),
        ));
    }

    let kind = req
        .kind
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("transmission")
        .to_ascii_lowercase();
    if kind != "transmission" && kind != "qbittorrent" {
        return Err(AppError::BadRequest(format!(
            "unsupported downloader kind: {kind}"
        )));
    }

    let managed_label = req
        .managed_label
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("kine")
        .to_string();

    let created = state
        .db
        .create_downloader(
            &CreateDownloaderInput {
                name: req.name,
                kind,
                rpc_url: req.rpc_url,
                username: req.username,
                password: req.password,
                default_download_dir: req.default_download_dir,
                managed_label,
                is_default: req.is_default.unwrap_or(false),
                enabled: req.enabled.unwrap_or(true),
            },
            &state.cipher,
        )
        .await?;

    Ok((StatusCode::CREATED, Json(created.to_view())))
}

async fn update_downloader(
    _auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Json(req): Json<UpdateDownloaderRequest>,
) -> AppResult<Json<DownloaderView>> {
    if let Some(ref kind) = req.kind {
        let lower = kind.trim().to_ascii_lowercase();
        if !lower.is_empty() && lower != "transmission" && lower != "qbittorrent" {
            return Err(AppError::BadRequest(format!(
                "unsupported downloader kind: {kind}"
            )));
        }
    }

    let updated = state
        .db
        .update_downloader(
            id,
            &UpdateDownloaderPatch {
                name: req.name,
                kind: req.kind.map(|k| k.trim().to_ascii_lowercase()),
                rpc_url: req.rpc_url,
                username: req.username,
                password: req.password,
                default_download_dir: req.default_download_dir,
                managed_label: req.managed_label,
                is_default: req.is_default,
                enabled: req.enabled,
            },
            &state.cipher,
        )
        .await?
        .ok_or_else(|| AppError::NotFound(format!("downloader {id} not found")))?;

    Ok(Json(updated.to_view()))
}

async fn delete_downloader(
    _auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> AppResult<Json<serde_json::Value>> {
    let deleted = state.db.delete_downloader(id).await?;
    if !deleted {
        return Err(AppError::NotFound(format!("downloader {id} not found")));
    }
    Ok(Json(serde_json::json!({ "ok": true })))
}

async fn test_downloader(
    _auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> AppResult<Json<DownloaderTestResponse>> {
    let dl = state
        .db
        .get_downloader(id, &state.cipher)
        .await?
        .ok_or_else(|| AppError::NotFound(format!("downloader {id} not found")))?;

    if dl.kind != "transmission" {
        return Ok(Json(DownloaderTestResponse {
            ok: false,
            version: None,
            error: Some(format!("downloader kind '{}' is not supported in V1", dl.kind)),
        }));
    }

    let client = dl.to_transmission_client(&state.http_clients);
    match client.test_connection().await {
        Ok(info) => Ok(Json(DownloaderTestResponse {
            ok: true,
            version: Some(info.version),
            error: None,
        })),
        Err(err) => Ok(Json(DownloaderTestResponse {
            ok: false,
            version: None,
            error: Some(err.to_string()),
        })),
    }
}

/// Shared helper used by both `POST /api/v1/downloads/push` and the subscription matcher
/// to fetch `.torrent` bytes from a PT site and submit them to Transmission.
pub async fn push_torrent_to_downloader(
    state: &AppState,
    req: &PushDownloadRequest,
) -> AppResult<DownloadTask> {
    if req.title.trim().is_empty() {
        return Err(AppError::BadRequest("title is required".to_string()));
    }
    if req.site_torrent_id.trim().is_empty() && req.download_url.trim().is_empty() {
        return Err(AppError::BadRequest(
            "site_torrent_id or download_url is required".to_string(),
        ));
    }

    let normalized_media_type = match req.media_type.as_deref().map(str::trim) {
        None | Some("") => None,
        Some("movie") => Some("movie".to_string()),
        Some("tv") => Some("tv".to_string()),
        Some(other) => {
            return Err(AppError::BadRequest(format!(
                "invalid media_type '{other}': expected 'movie' or 'tv'"
            )));
        }
    };

    let site = state
        .db
        .get_site(req.site_id, &state.cipher)
        .await?
        .ok_or_else(|| AppError::NotFound(format!("site {} not found", req.site_id)))?;

    let downloader = match req.downloader_id {
        Some(dl_id) => state
            .db
            .get_downloader(dl_id, &state.cipher)
            .await?
            .ok_or_else(|| AppError::NotFound(format!("downloader {dl_id} not found")))?,
        None => state
            .db
            .get_default_downloader(&state.cipher)
            .await?
            .ok_or_else(|| {
                AppError::BadRequest(
                    "no enabled Transmission downloader configured".to_string(),
                )
            })?,
    };

    if downloader.kind != "transmission" {
        return Err(AppError::BadRequest(format!(
            "downloader kind '{}' is not supported in V1",
            downloader.kind
        )));
    }

    let site_cfg = site.to_indexer_config();
    let indexer = build_indexer(
        &site_cfg,
        state.http_clients.clone(),
        state.rate_limiter.clone(),
        &state.templates,
    )?;

    let torrent_item = TorrentItem {
        site_id: site.id,
        site_code: site.code.clone(),
        site_torrent_id: req.site_torrent_id.clone(),
        info_hash: req.info_hash.clone(),
        title: req.title.clone(),
        subtitle: String::new(),
        imdb_id: None,
        size_bytes: req.size_bytes.unwrap_or(0),
        seeders: 0,
        leechers: 0,
        promo: PromoType::None,
        has_hr: false,
        download_url: req.download_url.clone(),
        details_url: None,
        published_at: None,
    };

    let torrent_bytes = indexer.fetch_torrent_bytes(&torrent_item).await?;
    let tr_client = downloader.to_transmission_client(&state.http_clients);

    let labels = if downloader.managed_label.trim().is_empty() {
        Vec::new()
    } else {
        vec![downloader.managed_label.trim().to_string()]
    };

    let info_hash = tr_client
        .add_torrent(AddTorrentRequest {
            torrent_bytes,
            download_dir: None,
            labels,
            paused: false,
        })
        .await?;

    // Auto-associate manual pushes with an existing active subscription when possible
    let parsed_push = parse_title(&req.title);
    let mut auto_linked_sub = None;
    let resolved_subscription_id = if req.subscription_id.is_some() {
        req.subscription_id
    } else if let (Some(tmdb_id), Some(mt)) = (req.tmdb_id, normalized_media_type.as_deref()) {
        let candidates = state
            .db
            .find_subscriptions_by_tmdb(tmdb_id, mt)
            .await
            .unwrap_or_default();
        let active: Vec<_> = candidates
            .into_iter()
            .filter(|s| s.status == "active")
            .collect();
        let matched = if mt == "movie" {
            active.into_iter().next()
        } else {
            match parsed_push.season_range() {
                Some((s_start, s_end)) if s_start == s_end => active
                    .iter()
                    .find(|s| s.season_number == Some(i64::from(s_start)))
                    .or_else(|| active.iter().find(|s| s.season_number.is_none()))
                    .cloned(),
                _ => active.into_iter().find(|s| s.season_number.is_none()),
            }
        };
        let matched_id = matched.as_ref().map(|s| s.id);
        auto_linked_sub = matched;
        matched_id
    } else {
        None
    };

    let task = state
        .db
        .upsert_download_task(&UpsertDownloadTaskInput {
            downloader_id: downloader.id,
            info_hash,
            site_id: Some(site.id),
            site_torrent_id: Some(req.site_torrent_id.clone()),
            tmdb_id: req.tmdb_id,
            media_type: normalized_media_type.clone(),
            subscription_id: resolved_subscription_id,
            title: req.title.clone(),
            save_path: downloader.default_download_dir.clone(),
            total_size_bytes: req.size_bytes.unwrap_or(0) as i64,
            source: "app".to_string(),
            status: "downloading".to_string(),
            error_msg: None,
        })
        .await?;

    // Reflect manually pushed TV episodes in the auto-linked subscription's episode matrix
    if let Some(sub) = auto_linked_sub
        && normalized_media_type.as_deref() == Some("tv")
    {
        if is_season_pack(&req.title, &parsed_push)
            && let Some((s_start, s_end)) = parsed_push.season_range()
        {
            for ep in &sub.episodes {
                if ep.status == "missing"
                    && ep.season >= i64::from(s_start)
                    && ep.season <= i64::from(s_end)
                {
                    let _ = state
                        .db
                        .set_episode_status(
                            sub.id,
                            ep.season,
                            ep.episode,
                            "downloading",
                            Some(task.id),
                        )
                        .await;
                }
            }
        } else if let Some(s) = parsed_push.season
            && !parsed_push.episodes.is_empty()
        {
            for &ep_num in &parsed_push.episodes {
                if sub.episodes.iter().any(|e| {
                    e.season == i64::from(s)
                        && e.episode == i64::from(ep_num)
                        && e.status == "missing"
                }) {
                    let _ = state
                        .db
                        .set_episode_status(
                            sub.id,
                            i64::from(s),
                            i64::from(ep_num),
                            "downloading",
                            Some(task.id),
                        )
                        .await;
                }
            }
        }
    }

    let _ = state
        .db
        .record_event(
            "info",
            "transfer",
            "已推送种子至 Transmission",
            &format!("{} -> {}", task.title, downloader.name),
            None,
        )
        .await;

    Ok(task)
}

async fn push_download(
    _auth: AuthUser,
    State(state): State<AppState>,
    Json(req): Json<PushDownloadRequest>,
) -> AppResult<(StatusCode, Json<DownloadTask>)> {
    let task = push_torrent_to_downloader(&state, &req).await?;
    Ok((StatusCode::CREATED, Json(task)))
}

async fn list_downloads(
    _auth: AuthUser,
    State(state): State<AppState>,
    Query(q): Query<ListLimitQuery>,
) -> AppResult<Json<Vec<DownloadTaskView>>> {
    let limit = q.limit.clamp(1, 500);
    let tasks = state.db.list_download_tasks(limit).await?;
    if tasks.is_empty() {
        return Ok(Json(Vec::new()));
    }

    let dl_ids: HashSet<i64> = tasks.iter().map(|t| t.downloader_id).collect();
    let downloaders = state.db.list_downloaders(&state.cipher).await?;

    let mut join_set = tokio::task::JoinSet::new();
    for dl in downloaders {
        if !dl_ids.contains(&dl.id) || dl.kind != "transmission" {
            continue;
        }
        let client = dl.to_transmission_client(&state.http_clients);
        let dl_id = dl.id;
        join_set.spawn(async move {
            let res = tokio::time::timeout(
                Duration::from_secs(LIVE_POLL_TIMEOUT_SECS),
                client.list_torrents(),
            )
            .await;
            (dl_id, res)
        });
    }

    let mut live_map: HashMap<(i64, String), DownloadTaskLive> = HashMap::new();
    while let Some(joined) = join_set.join_next().await {
        match joined {
            Ok((dl_id, Ok(Ok(torrents)))) => {
                for t in torrents {
                    live_map.insert(
                        (dl_id, t.info_hash.to_ascii_lowercase()),
                        DownloadTaskLive {
                            percent_done: t.percent_done,
                            state: t.state,
                            rate_download: t.rate_download,
                            rate_upload: t.rate_upload,
                            eta_secs: t.eta_secs,
                            upload_ratio: t.upload_ratio,
                            is_finished: t.is_finished,
                            local_error: t.local_error,
                        },
                    );
                }
            }
            Ok((dl_id, Ok(Err(err)))) => {
                tracing::debug!(downloader_id = dl_id, error = %err, "Live Transmission stats unavailable");
            }
            Ok((dl_id, Err(_))) => {
                tracing::debug!(downloader_id = dl_id, "Live Transmission stats timed out");
            }
            Err(err) => {
                tracing::debug!(error = %err, "Live Transmission stats task panicked");
            }
        }
    }

    let views = tasks
        .into_iter()
        .map(|task| {
            let live = live_map.remove(&(task.downloader_id, task.info_hash.to_ascii_lowercase()));
            DownloadTaskView { task, live }
        })
        .collect();

    Ok(Json(views))
}

async fn sync_downloads(
    _auth: AuthUser,
    State(state): State<AppState>,
) -> AppResult<Json<SyncDownloadsResponse>> {
    let processed = run_transmission_poll_once(&state).await?;
    Ok(Json(SyncDownloadsResponse {
        ok: true,
        processed,
    }))
}

async fn pause_download(
    _auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> AppResult<Json<serde_json::Value>> {
    let Some(task) = state.db.get_download_task(id).await? else {
        return Err(AppError::NotFound(format!("download task {id} not found")));
    };
    let Some(dl) = state
        .db
        .get_downloader(task.downloader_id, &state.cipher)
        .await?
    else {
        return Err(AppError::NotFound(format!(
            "downloader {} not found",
            task.downloader_id
        )));
    };
    if dl.kind != "transmission" {
        return Err(AppError::BadRequest(format!(
            "downloader kind '{}' is not supported in V1",
            dl.kind
        )));
    }

    let tr_client = dl.to_transmission_client(&state.http_clients);
    tr_client.pause_torrent(&task.info_hash).await?;
    Ok(Json(serde_json::json!({ "ok": true })))
}

async fn resume_download(
    _auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> AppResult<Json<serde_json::Value>> {
    let Some(task) = state.db.get_download_task(id).await? else {
        return Err(AppError::NotFound(format!("download task {id} not found")));
    };
    let Some(dl) = state
        .db
        .get_downloader(task.downloader_id, &state.cipher)
        .await?
    else {
        return Err(AppError::NotFound(format!(
            "downloader {} not found",
            task.downloader_id
        )));
    };
    if dl.kind != "transmission" {
        return Err(AppError::BadRequest(format!(
            "downloader kind '{}' is not supported in V1",
            dl.kind
        )));
    }

    let tr_client = dl.to_transmission_client(&state.http_clients);
    tr_client.resume_torrent(&task.info_hash).await?;
    Ok(Json(serde_json::json!({ "ok": true })))
}

async fn retry_download_organize(
    _auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> AppResult<Json<RetryOrganizeResponse>> {
    let _poll_guard = state.transmission_poll_lock.lock().await;
    let Some(mut task) = state.db.get_download_task(id).await? else {
        return Err(AppError::NotFound(format!("download task {id} not found")));
    };

    let mut files: Option<Vec<TorrentFileInfo>> = None;

    if let Some(dl) = state
        .db
        .get_downloader(task.downloader_id, &state.cipher)
        .await?
        && dl.kind == "transmission"
    {
        let tr_client = dl.to_transmission_client(&state.http_clients);
        if let Ok(remote_root) = tr_client.default_download_dir().await
            && let Ok(torrents) = tr_client.list_torrents().await
            && let Some(tr) = torrents
                .into_iter()
                .find(|t| t.info_hash.eq_ignore_ascii_case(&task.info_hash))
        {
            if let Some(ref local_err) = tr.local_error {
                let msg = format!("Transmission 本地错误: {local_err}");
                let _ = state
                    .db
                    .update_download_task_status(task.id, "failed", Some(&msg), false)
                    .await;
                return Err(AppError::BadRequest(msg));
            }
            if !tr.is_finished {
                return Err(AppError::BadRequest(format!(
                    "种子尚未下载完成（当前进度 {:.1}%），请等待完成后再整理",
                    tr.percent_done * 100.0
                )));
            }
            let Some(local_dir) =
                rebase_remote_download_dir(&tr.download_dir, &remote_root, &dl.default_download_dir)
            else {
                let msg = format!(
                    "种子保存路径 '{}' 不在 Transmission 默认下载目录 '{}' 下，无法映射到 Kine 本地目录 '{}'",
                    tr.download_dir, remote_root, dl.default_download_dir
                );
                let _ = state
                    .db
                    .update_download_task_status(task.id, "failed", Some(&msg), true)
                    .await;
                return Err(AppError::BadRequest(msg));
            };

            let _ = state
                .db
                .update_download_task_metadata(task.id, &local_dir, tr.total_size as i64)
                .await;
            task.save_path = local_dir;
            task.total_size_bytes = tr.total_size as i64;

            if let Ok(fetched) = tr_client.get_torrent_files(&task.info_hash).await {
                let _ = state
                    .db
                    .replace_torrent_fingerprints(task.id, &task.info_hash, &fetched)
                    .await;
                files = Some(fetched);
            }
        }
    }

    let file_list = match files {
        Some(f) => f,
        None => state
            .db
            .list_fingerprints_for_task(task.id)
            .await?
            .into_iter()
            .map(|fp| TorrentFileInfo {
                relative_path: fp.relative_path,
                length: fp.file_size_bytes.max(0) as u64,
            })
            .collect(),
    };

    state
        .db
        .update_download_task_status(task.id, "completed", None, true)
        .await?;
    task.status = "completed".to_string();
    task.error_msg = None;

    let summary = organize_download_task(&state, &task, &file_list).await?;
    let refreshed = state
        .db
        .get_download_task(task.id)
        .await?
        .unwrap_or(task);

    Ok(Json(RetryOrganizeResponse {
        task: refreshed,
        linked: summary.linked,
        manual_pending: summary.manual_pending,
        failed: summary.failed,
    }))
}

async fn delete_download(
    _auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Query(q): Query<DeleteDownloadQuery>,
) -> AppResult<Json<DeleteDownloadResponse>> {
    let Some(task) = state.db.get_download_task(id).await? else {
        return Err(AppError::NotFound(format!("download task {id} not found")));
    };

    let mut removed_from_downloader = false;
    if (q.delete_torrent || q.delete_data)
        && let Some(dl) = state
            .db
            .get_downloader(task.downloader_id, &state.cipher)
            .await?
        && dl.kind == "transmission"
    {
        let tr_client = dl.to_transmission_client(&state.http_clients);
        tr_client
            .remove_torrent(&task.info_hash, q.delete_data)
            .await?;
        removed_from_downloader = true;
    }

    state.db.delete_download_task(id).await?;

    let detail = if q.delete_data {
        format!("{}（已同步从下载器移除种子及本地文件）", task.title)
    } else if removed_from_downloader {
        format!("{}（已同步从下载器移除种子）", task.title)
    } else {
        format!("{}（仅清理 Kine 任务记录）", task.title)
    };
    let _ = state
        .db
        .record_event("info", "transfer", "已删除下载任务", &detail, None)
        .await;

    Ok(Json(DeleteDownloadResponse {
        ok: true,
        removed_from_downloader,
    }))
}

async fn list_transfers(
    _auth: AuthUser,
    State(state): State<AppState>,
    Query(q): Query<ListTransfersQuery>,
) -> AppResult<Json<Vec<MediaTransfer>>> {
    let limit = q.limit.clamp(1, 500);
    let status = q
        .status
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let transfers = state.db.list_media_transfers(status, limit).await?;
    Ok(Json(transfers))
}

async fn list_pending_transfers(
    _auth: AuthUser,
    State(state): State<AppState>,
    Query(q): Query<ListLimitQuery>,
) -> AppResult<Json<Vec<MediaTransfer>>> {
    let limit = q.limit.clamp(1, 500);
    let transfers = state.db.list_pending_transfers(limit).await?;
    Ok(Json(transfers))
}

async fn resolve_transfer(
    _auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Json(req): Json<ResolveTransferRequest>,
) -> AppResult<Json<MediaTransfer>> {
    if req.tmdb_id <= 0 {
        return Err(AppError::BadRequest(
            "tmdb_id must be a positive integer".to_string(),
        ));
    }
    let updated = resolve_manual_transfer(
        &state,
        id,
        req.tmdb_id,
        req.media_type,
        req.season,
        req.episode,
    )
    .await?;
    Ok(Json(updated))
}
