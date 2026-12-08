use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use crate::AppState;
use crate::db::AppSettings;
use crate::db::subscriptions::UpdateSubscriptionPatch;
use crate::db::transfers::{CreateMediaTransferInput, DownloadTask, MediaTransfer};
use crate::domain::{MediaServer, MediaType, ParsedMedia, TorrentFileInfo};
use crate::error::{AppError, AppResult};
use crate::organizer::emby::EmbyClient;
use crate::organizer::hardlink::{hardlink_media_file, is_video_file, scan_video_files};
use crate::organizer::template::{TemplateContext, render_movie_path, render_tv_path};
use crate::organizer::tmdb::{TmdbClient, TmdbSearchItem};
use crate::parser::{extract_season_from_folder, parse_title, title_similarity};

const IGNORED_PATH_SEGMENTS: &[&str] = &[
    "sample",
    "samples",
    "extras",
    "featurettes",
    "bdmv",
    "certificate",
];

#[derive(Debug, Default)]
pub struct OrganizeSummary {
    pub linked: usize,
    pub manual_pending: usize,
    pub failed: usize,
    pub refreshed_dirs: Vec<PathBuf>,
}

#[derive(Debug, Clone)]
struct ResolvedMeta {
    tmdb_id: i64,
    media_type: MediaType,
    title: String,
    year: Option<u16>,
}

/// Organize all video files belonging to a completed `DownloadTask`:
/// - App-originated tasks with known `tmdb_id` + `media_type` short-circuit title guessing.
/// - Manual takeover tasks parse filenames, query TMDB with similarity scoring, and fall back
///   to `manual_pending` with an in-app alert on low confidence.
/// - Performs same-filesystem hardlink + companion subtitle link, updates subscription episode
///   status, and triggers targeted Emby path refresh.
pub async fn organize_download_task(
    state: &AppState,
    task: &DownloadTask,
    files: &[TorrentFileInfo],
) -> AppResult<OrganizeSummary> {
    let settings = state.db.load_settings(&state.cipher).await?;
    let video_files = collect_task_video_files(task, files)?;

    if video_files.is_empty() {
        let msg = format!(
            "在下载路径 '{}' 中未找到可整理的视频文件",
            task.save_path
        );
        state
            .db
            .update_download_task_status(task.id, "failed", Some(&msg), true)
            .await?;
        let _ = state
            .db
            .record_event("warn", "transfer", "整理未找到视频文件", &msg, None)
            .await;
        return Ok(OrganizeSummary {
            failed: 1,
            ..Default::default()
        });
    }

    let tmdb_client = TmdbClient::from_settings(&settings, &state.http_clients).ok();
    let task_parsed = parse_title(&task.title);

    // Pre-resolve canonical metadata once if task already knows its tmdb_id + media_type
    let known_meta = if let (Some(tmdb_id), Some(mt_str)) = (task.tmdb_id, task.media_type.as_deref())
    {
        let media_type = parse_media_type(mt_str);
        if let Some(mt) = media_type {
            Some(
                resolve_known_metadata(state, tmdb_client.as_ref(), task, tmdb_id, mt, &task_parsed)
                    .await,
            )
        } else {
            None
        }
    } else {
        None
    };

    let sub_season_hint = if let Some(sub_id) = task.subscription_id {
        state
            .db
            .get_subscription(sub_id)
            .await
            .ok()
            .flatten()
            .and_then(|s| s.season_number.map(|n| n as u32))
    } else {
        None
    };

    let mut summary = OrganizeSummary::default();
    let mut dirs_to_refresh: BTreeSet<PathBuf> = BTreeSet::new();
    let is_single_video = video_files.len() == 1;

    for video_path in video_files {
        let source_str = video_path.to_string_lossy().to_string();

        // Idempotency: skip files already hardlinked successfully
        if let Some(existing) = state.db.find_transfer_by_source(&source_str).await?
            && existing.status == "linked"
        {
            summary.linked += 1;
            continue;
        }

        let file_name = video_path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or(&task.title);
        let file_parsed = parse_title(file_name);
        let folder_season = extract_parent_folder_season(&video_path, Path::new(&task.save_path));
        let merged = merge_parsed(&file_parsed, &task_parsed, is_single_video, folder_season);

        let resolved = match known_meta.clone() {
            Some(meta) => Ok(meta),
            None => {
                identify_via_tmdb(tmdb_client.as_ref(), &merged).await
            }
        };

        let meta = match resolved {
            Ok(m) => m,
            Err(reason) => {
                queue_manual_pending(
                    state,
                    Some(task.id),
                    &source_str,
                    None,
                    merged.media_type,
                    merged.season,
                    merged.episodes.first().copied(),
                    &reason,
                )
                .await?;
                summary.manual_pending += 1;
                continue;
            }
        };

        let (season, episode) = match meta.media_type {
            MediaType::Movie => (None, None),
            MediaType::Tv => {
                let s = merged.season.or(sub_season_hint);
                let e = merged.episodes.first().copied();
                match (s, e) {
                    (Some(s_num), Some(e_num)) => (Some(s_num), Some(e_num)),
                    _ => {
                        let reason = format!(
                            "剧集文件 '{}' 无法确定季/集编号（解析结果: S={:?}, E={:?}），请人工指定",
                            file_name, s, merged.episodes
                        );
                        queue_manual_pending(
                            state,
                            Some(task.id),
                            &source_str,
                            Some(meta.tmdb_id),
                            Some(MediaType::Tv),
                            s,
                            e,
                            &reason,
                        )
                        .await?;
                        summary.manual_pending += 1;
                        continue;
                    }
                }
            }
        };

        match execute_hardlink_for_file(
            &settings,
            &video_path,
            &meta,
            season,
            episode,
            &merged,
        ) {
            Ok(target_path) => {
                let target_str = target_path.to_string_lossy().to_string();
                state
                    .db
                    .create_media_transfer(&CreateMediaTransferInput {
                        download_task_id: Some(task.id),
                        source_path: source_str,
                        target_path: Some(target_str),
                        tmdb_id: Some(meta.tmdb_id),
                        media_type: Some(media_type_str(meta.media_type).to_string()),
                        season: season.map(i64::from),
                        episode: episode.map(i64::from),
                        status: "linked".to_string(),
                        error_msg: None,
                    })
                    .await?;

                if let Some(parent) = target_path.parent() {
                    dirs_to_refresh.insert(parent.to_path_buf());
                }

                // Mark subscription episode(s) as organized
                if let Some(sub_id) = task.subscription_id
                    && meta.media_type == MediaType::Tv
                    && let Some(s_num) = season
                {
                    let eps_to_mark = if merged.episodes.is_empty() {
                        episode.into_iter().collect::<Vec<_>>()
                    } else {
                        merged.episodes.clone()
                    };
                    for ep_num in eps_to_mark {
                        let _ = state
                            .db
                            .set_episode_status(
                                sub_id,
                                i64::from(s_num),
                                i64::from(ep_num),
                                "organized",
                                Some(task.id),
                            )
                            .await;
                    }
                }

                summary.linked += 1;
            }
            Err(err) => {
                let err_msg = err.to_string();
                state
                    .db
                    .create_media_transfer(&CreateMediaTransferInput {
                        download_task_id: Some(task.id),
                        source_path: source_str,
                        target_path: None,
                        tmdb_id: Some(meta.tmdb_id),
                        media_type: Some(media_type_str(meta.media_type).to_string()),
                        season: season.map(i64::from),
                        episode: episode.map(i64::from),
                        status: "failed".to_string(),
                        error_msg: Some(err_msg.clone()),
                    })
                    .await?;

                let _ = state
                    .db
                    .record_event(
                        "error",
                        "transfer",
                        "硬链接整理失败",
                        &format!("{}: {}", file_name, err_msg),
                        None,
                    )
                    .await;
                summary.failed += 1;
            }
        }
    }

    // Update parent DownloadTask status
    let final_status = if summary.manual_pending > 0 {
        "manual_pending"
    } else if summary.failed > 0 && summary.linked == 0 {
        "failed"
    } else if summary.linked > 0 {
        "organized"
    } else {
        "completed"
    };

    let task_err = if final_status == "failed" {
        Some("硬链接整理失败，请查看整理记录详情")
    } else if final_status == "manual_pending" {
        Some("部分文件需人工识别 TMDB/季集")
    } else {
        None
    };

    state
        .db
        .update_download_task_status(task.id, final_status, task_err, true)
        .await?;

    // If a movie or single-season TV subscription just finished organizing, mark it completed
    if let Some(sub_id) = task.subscription_id {
        if final_status == "organized" && task.media_type.as_deref() == Some("movie") {
            let _ = state
                .db
                .update_subscription(
                    sub_id,
                    &UpdateSubscriptionPatch {
                        status: Some("completed".to_string()),
                        ..Default::default()
                    },
                )
                .await;
        } else if summary.linked > 0 && task.media_type.as_deref() == Some("tv") {
            let _ = state.db.maybe_complete_season_subscription(sub_id).await;
        }
    }

    // Trigger targeted Emby partial library refresh for each newly populated folder
    if !dirs_to_refresh.is_empty() {
        refresh_emby_dirs(&settings, &state.http_clients, &dirs_to_refresh).await;
        summary.refreshed_dirs = dirs_to_refresh.into_iter().collect();
    }

    if summary.linked > 0 {
        let _ = state
            .db
            .record_event(
                "info",
                "transfer",
                "媒体硬链接整理完成",
                &format!(
                    "{}: 成功 {} 个，待人工 {} 个，失败 {} 个",
                    task.title, summary.linked, summary.manual_pending, summary.failed
                ),
                None,
            )
            .await;
    }

    Ok(summary)
}

/// Resolve a `manual_pending` (or `failed`) media transfer using user-supplied TMDB ID and
/// media type (plus optional season/episode for TV), execute hardlink + subtitles, and refresh Emby.
pub async fn resolve_manual_transfer(
    state: &AppState,
    transfer_id: i64,
    tmdb_id: i64,
    media_type: MediaType,
    season: Option<u32>,
    episode: Option<u32>,
) -> AppResult<MediaTransfer> {
    if tmdb_id <= 0 {
        return Err(AppError::BadRequest(
            "tmdb_id must be a positive integer".to_string(),
        ));
    }

    let transfer = state
        .db
        .get_media_transfer(transfer_id)
        .await?
        .ok_or_else(|| AppError::NotFound(format!("media transfer {transfer_id} not found")))?;

    let source_path = PathBuf::from(&transfer.source_path);
    if !source_path.is_file() {
        return Err(AppError::BadRequest(format!(
            "source media file does not exist: {}",
            source_path.display()
        )));
    }

    let settings = state.db.load_settings(&state.cipher).await?;
    let file_name = source_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("Unknown");
    let parsed = parse_title(file_name);

    let tmdb_client = TmdbClient::from_settings(&settings, &state.http_clients).ok();
    let meta = match tmdb_client {
        Some(client) => fetch_tmdb_meta(&client, tmdb_id, media_type).await?,
        None => ResolvedMeta {
            tmdb_id,
            media_type,
            title: if parsed.title.is_empty() {
                format!("TMDB {tmdb_id}")
            } else {
                parsed.title.clone()
            },
            year: parsed.year,
        },
    };

    let (final_season, final_episode) = match media_type {
        MediaType::Movie => (None, None),
        MediaType::Tv => {
            let s = season
                .or(transfer.season.map(|v| v as u32))
                .or(parsed.season);
            let e = episode
                .or(transfer.episode.map(|v| v as u32))
                .or_else(|| parsed.episodes.first().copied());
            match (s, e) {
                (Some(s_num), Some(e_num)) => (Some(s_num), Some(e_num)),
                _ => {
                    return Err(AppError::BadRequest(
                        "season and episode are required to resolve a TV transfer".to_string(),
                    ));
                }
            }
        }
    };

    let target_path = execute_hardlink_for_file(
        &settings,
        &source_path,
        &meta,
        final_season,
        final_episode,
        &parsed,
    )?;

    let target_str = target_path.to_string_lossy().to_string();
    let updated = state
        .db
        .update_media_transfer(
            transfer_id,
            Some(&target_str),
            Some(tmdb_id),
            Some(media_type_str(media_type)),
            final_season.map(i64::from),
            final_episode.map(i64::from),
            "linked",
            None,
        )
        .await?
        .ok_or_else(|| AppError::NotFound(format!("media transfer {transfer_id} not found")))?;

    // Check if parent task now has no unlinked transfers left
    if let Some(task_id) = updated.download_task_id {
        let remaining = state.db.count_pending_transfers_for_task(task_id).await?;
        if remaining == 0 {
            let _ = state
                .db
                .update_download_task_status(task_id, "organized", None, true)
                .await;
        }
        if let Some(task) = state.db.get_download_task(task_id).await?
            && let Some(sub_id) = task.subscription_id
        {
            if media_type == MediaType::Tv
                && let (Some(s), Some(e)) = (final_season, final_episode)
            {
                let _ = state
                    .db
                    .set_episode_status(sub_id, i64::from(s), i64::from(e), "organized", Some(task_id))
                    .await;
                let _ = state.db.maybe_complete_season_subscription(sub_id).await;
            } else if media_type == MediaType::Movie {
                let _ = state
                    .db
                    .update_subscription(
                        sub_id,
                        &UpdateSubscriptionPatch {
                            status: Some("completed".to_string()),
                            ..Default::default()
                        },
                    )
                    .await;
            }
        }
    }

    // Trigger Emby local refresh
    if let Some(parent) = target_path.parent() {
        let mut dirs = BTreeSet::new();
        dirs.insert(parent.to_path_buf());
        refresh_emby_dirs(&settings, &state.http_clients, &dirs).await;
    }

    let _ = state
        .db
        .record_event(
            "info",
            "transfer",
            "人工识别硬链接入库完成",
            &format!("{} -> {}", file_name, target_str),
            None,
        )
        .await;

    Ok(updated)
}

fn collect_task_video_files(
    task: &DownloadTask,
    files: &[TorrentFileInfo],
) -> AppResult<Vec<PathBuf>> {
    let base = Path::new(&task.save_path);
    let mut from_list = Vec::new();

    for f in files {
        let rel = Path::new(&f.relative_path);
        if has_ignored_component(rel) {
            continue;
        }
        let full = base.join(rel);
        if full.is_file() && is_video_file(&full) && !looks_like_sample_name(&full) {
            from_list.push(full);
        }
    }

    if !from_list.is_empty() {
        from_list.sort();
        return Ok(from_list);
    }

    // Fallback: scan `<save_path>/<title>` when Transmission files list was empty or nested
    let title_path = base.join(&task.title);
    if title_path.exists() {
        return scan_video_files(&title_path);
    }

    if base.is_file() && is_video_file(base) {
        return Ok(vec![base.to_path_buf()]);
    }

    Ok(Vec::new())
}

fn has_ignored_component(path: &Path) -> bool {
    path.components().any(|c| {
        let s = c.as_os_str().to_string_lossy().to_ascii_lowercase();
        IGNORED_PATH_SEGMENTS.iter().any(|ignored| *ignored == s)
    })
}

fn looks_like_sample_name(path: &Path) -> bool {
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    stem == "sample"
        || stem.ends_with(".sample")
        || stem.ends_with("-sample")
        || stem.ends_with("_sample")
}

async fn resolve_known_metadata(
    state: &AppState,
    tmdb: Option<&TmdbClient>,
    task: &DownloadTask,
    tmdb_id: i64,
    media_type: MediaType,
    task_parsed: &ParsedMedia,
) -> ResolvedMeta {
    if let Some(client) = tmdb
        && let Ok(meta) = fetch_tmdb_meta(client, tmdb_id, media_type).await
    {
        return meta;
    }

    if let Some(sub_id) = task.subscription_id
        && let Ok(Some(sub)) = state.db.get_subscription(sub_id).await
    {
        return ResolvedMeta {
            tmdb_id,
            media_type,
            title: sub.title,
            year: sub.year.map(|y| y as u16),
        };
    }

    ResolvedMeta {
        tmdb_id,
        media_type,
        title: if task_parsed.title.is_empty() {
            task.title.clone()
        } else {
            task_parsed.title.clone()
        },
        year: task_parsed.year,
    }
}

async fn fetch_tmdb_meta(
    client: &TmdbClient,
    tmdb_id: i64,
    media_type: MediaType,
) -> AppResult<ResolvedMeta> {
    let detail = match media_type {
        MediaType::Movie => client.get_movie_detail(tmdb_id).await?,
        MediaType::Tv => client.get_tv_detail(tmdb_id).await?,
    };
    Ok(ResolvedMeta {
        tmdb_id: detail.tmdb_id,
        media_type,
        title: detail.title,
        year: detail.year,
    })
}

async fn identify_via_tmdb(
    tmdb: Option<&TmdbClient>,
    parsed: &ParsedMedia,
) -> Result<ResolvedMeta, String> {
    let Some(client) = tmdb else {
        return Err("TMDB API Key 未配置，无法自动识别手动接管任务".to_string());
    };

    let query_title = if !parsed.title.trim().is_empty() {
        parsed.title.trim()
    } else if let Some(ref orig) = parsed.original_title
        && !orig.trim().is_empty()
    {
        orig.trim()
    } else {
        return Err("无法从文件名解析有效片名，请人工识别".to_string());
    };

    let mut candidates = search_tmdb_by_type(client, query_title, parsed.year, parsed.media_type)
        .await
        .map_err(|e| format!("TMDB 检索失败: {e}"))?;

    if candidates.is_empty()
        && let Some(ref orig) = parsed.original_title
        && orig.trim() != query_title
    {
        candidates = search_tmdb_by_type(client, orig.trim(), parsed.year, parsed.media_type)
            .await
            .map_err(|e| format!("TMDB 别名检索失败: {e}"))?;
    }

    if candidates.is_empty() {
        return Err(format!("TMDB 未找到匹配 '{query_title}' 的结果，请人工识别"));
    }

    let mut scored: Vec<(f64, f64, &TmdbSearchItem)> = candidates
        .iter()
        .map(|cand| {
            let (score, raw_sim) = score_tmdb_candidate(parsed, cand);
            (score, raw_sim, cand)
        })
        .collect();

    scored.sort_by(|a, b| b.0.total_cmp(&a.0));

    let (best_score, best_sim, best) = scored[0];
    let second_score = scored
        .iter()
        .skip(1)
        .find(|(_, _, c)| c.tmdb_id != best.tmdb_id)
        .map(|(s, _, _)| *s)
        .unwrap_or(0.0);

    let confident = best_score >= 0.78 && (best_score - second_score >= 0.08 || best_sim >= 0.95);
    if !confident {
        return Err(format!(
            "TMDB 自动匹配置信度不足（最佳候选 '{}' 得分 {:.2}），已转入人工识别队列",
            best.title, best_score
        ));
    }

    match fetch_tmdb_meta(client, best.tmdb_id, best.media_type).await {
        Ok(detail) => Ok(detail),
        Err(_) => Ok(ResolvedMeta {
            tmdb_id: best.tmdb_id,
            media_type: best.media_type,
            title: best.title.clone(),
            year: best.year,
        }),
    }
}

fn score_tmdb_candidate(parsed: &ParsedMedia, cand: &TmdbSearchItem) -> (f64, f64) {
    let mut sim = title_similarity(&parsed.title, &cand.title);
    if let Some(ref orig) = cand.original_title {
        sim = sim.max(title_similarity(&parsed.title, orig));
    }
    if let Some(ref p_orig) = parsed.original_title {
        sim = sim.max(title_similarity(p_orig, &cand.title));
        if let Some(ref c_orig) = cand.original_title {
            sim = sim.max(title_similarity(p_orig, c_orig));
        }
    }

    let mut score = sim;
    if let (Some(py), Some(cy)) = (parsed.year, cand.year) {
        let diff = py.abs_diff(cy);
        if diff <= 1 {
            score += 0.12;
        } else {
            score -= 0.25;
        }
    }
    if let Some(pmt) = parsed.media_type
        && pmt == cand.media_type
    {
        score += 0.05;
    }

    (score, sim)
}

fn execute_hardlink_for_file(
    settings: &AppSettings,
    source_path: &Path,
    meta: &ResolvedMeta,
    season: Option<u32>,
    episode: Option<u32>,
    parsed: &ParsedMedia,
) -> AppResult<PathBuf> {
    let ext = source_path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("mkv")
        .to_string();

    let ctx = TemplateContext {
        title: meta.title.clone(),
        year: meta.year,
        tmdb_id: meta.tmdb_id,
        season,
        episode,
        resolution: parsed.resolution.clone(),
        group: parsed.release_group.clone(),
        ext,
    };

    let desired_target = match meta.media_type {
        MediaType::Movie => {
            render_movie_path(Path::new(&settings.movies_dir), &settings.movie_template, &ctx)?
        }
        MediaType::Tv => {
            render_tv_path(Path::new(&settings.tv_dir), &settings.tv_template, &ctx)?
        }
    };

    let outcome = hardlink_media_file(
        source_path,
        &desired_target,
        parsed.release_group.as_deref(),
    )?;
    Ok(outcome.target_path)
}

#[allow(clippy::too_many_arguments)]
async fn queue_manual_pending(
    state: &AppState,
    download_task_id: Option<i64>,
    source_path: &str,
    tmdb_id: Option<i64>,
    media_type: Option<MediaType>,
    season: Option<u32>,
    episode: Option<u32>,
    reason: &str,
) -> AppResult<MediaTransfer> {
    let transfer = state
        .db
        .create_media_transfer(&CreateMediaTransferInput {
            download_task_id,
            source_path: source_path.to_string(),
            target_path: None,
            tmdb_id,
            media_type: media_type.map(|m| media_type_str(m).to_string()),
            season: season.map(i64::from),
            episode: episode.map(i64::from),
            status: "manual_pending".to_string(),
            error_msg: Some(reason.to_string()),
        })
        .await?;

    let _ = state
        .db
        .record_event(
            "warn",
            "manual_needed",
            "媒体整理需人工识别",
            &format!("{}: {}", source_path, reason),
            None,
        )
        .await;

    Ok(transfer)
}

async fn refresh_emby_dirs(
    settings: &AppSettings,
    http_clients: &crate::http::HttpClients,
    dirs: &BTreeSet<PathBuf>,
) {
    let Some(emby) = EmbyClient::from_settings(settings, http_clients) else {
        return;
    };

    for dir in dirs {
        if let Err(err) = emby.refresh_path(dir).await {
            tracing::warn!(
                path = %dir.display(),
                error = %err,
                "Emby targeted path refresh failed"
            );
        }
    }
}

/// Inspect up to 2 ancestor folder names below `stop_dir` for an unambiguous single season
/// directory like `Season 02`, `S02`, or `第2季`.
fn extract_parent_folder_season(video_path: &Path, stop_dir: &Path) -> Option<u32> {
    let mut cur = video_path.parent()?;
    for _ in 0..2 {
        if cur == stop_dir {
            break;
        }
        if let Some(name) = cur.file_name().and_then(|n| n.to_str())
            && let Some(season) = extract_season_from_folder(name)
        {
            return Some(season);
        }
        cur = match cur.parent() {
            Some(p) => p,
            None => break,
        };
    }
    None
}

fn merge_parsed(
    file: &ParsedMedia,
    task: &ParsedMedia,
    allow_task_episodes: bool,
    folder_season: Option<u32>,
) -> ParsedMedia {
    let title = if file.title.trim().is_empty() {
        task.title.clone()
    } else {
        file.title.clone()
    };
    let original_title = file
        .original_title
        .clone()
        .or_else(|| task.original_title.clone());
    let single_task_season = if task.is_multi_season() {
        None
    } else {
        task.season
    };
    let season = file.season.or(folder_season).or(single_task_season);
    let episodes = if !file.episodes.is_empty() {
        file.episodes.clone()
    } else if allow_task_episodes {
        task.episodes.clone()
    } else {
        Vec::new()
    };
    let media_type = if season.is_some() || !episodes.is_empty() {
        Some(MediaType::Tv)
    } else {
        file.media_type.or(task.media_type)
    };

    ParsedMedia {
        title,
        original_title,
        year: file.year.or(task.year),
        media_type,
        season,
        season_end: None,
        episodes,
        resolution: file.resolution.clone().or_else(|| task.resolution.clone()),
        source: file.source.clone().or_else(|| task.source.clone()),
        video_codec: file.video_codec.clone().or_else(|| task.video_codec.clone()),
        hdr: file.hdr.clone().or_else(|| task.hdr.clone()),
        audio: file.audio.clone().or_else(|| task.audio.clone()),
        release_group: file
            .release_group
            .clone()
            .or_else(|| task.release_group.clone()),
        has_chinese_sub: file.has_chinese_sub || task.has_chinese_sub,
    }
}

fn parse_media_type(s: &str) -> Option<MediaType> {
    match s.trim().to_ascii_lowercase().as_str() {
        "movie" => Some(MediaType::Movie),
        "tv" => Some(MediaType::Tv),
        _ => None,
    }
}

fn media_type_str(mt: MediaType) -> &'static str {
    match mt {
        MediaType::Movie => "movie",
        MediaType::Tv => "tv",
    }
}

async fn search_tmdb_by_type(
    client: &TmdbClient,
    query: &str,
    year: Option<u16>,
    media_type: Option<MediaType>,
) -> AppResult<Vec<TmdbSearchItem>> {
    let mut results = match media_type {
        Some(MediaType::Movie) => client.search_movie(query, year).await?,
        Some(MediaType::Tv) => client.search_tv(query, year).await?,
        None => client.search_multi(query).await?,
    };
    if results.is_empty() && year.is_some() {
        results = match media_type {
            Some(MediaType::Movie) => client.search_movie(query, None).await?,
            Some(MediaType::Tv) => client.search_tv(query, None).await?,
            None => Vec::new(),
        };
    }
    Ok(results)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn multi_file_pack_does_not_inherit_task_episode_range() {
        let task_parsed = parse_title("Breaking.Bad.S01E01-E06.2160p.WEB-DL-OurTV");
        assert_eq!(task_parsed.episodes, vec![1, 2, 3, 4, 5, 6]);

        let unnumbered_file = parse_title("BonusClip.2160p.mkv");
        assert!(unnumbered_file.episodes.is_empty());

        // Multi-file pack: must NOT inherit [1..=6] so unnumbered file goes to manual_pending
        let merged_multi = merge_parsed(&unnumbered_file, &task_parsed, false, None);
        assert!(merged_multi.episodes.is_empty());
        assert_eq!(merged_multi.season, Some(1));
        assert_eq!(merged_multi.resolution.as_deref(), Some("2160p"));

        // Single-file torrent: may inherit task episodes cleanly
        let single_task = parse_title("Breaking.Bad.S01E03.2160p.WEB-DL-OurTV");
        let generic_file = parse_title("video.mkv");
        let merged_single = merge_parsed(&generic_file, &single_task, true, None);
        assert_eq!(merged_single.episodes, vec![3]);
        assert_eq!(merged_single.season, Some(1));

        // Multi-season pack (`S01-S02`) with `Season 02/EP05.mkv`: must take S02 from folder,
        // and must NOT wrongly fall back to S01 when folder has no season marker.
        let multi_season_task = parse_title("Severance.S01-S02.2160p.WEB-DL-OurTV");
        assert!(multi_season_task.is_multi_season());
        let ep_only_file = parse_title("EP05.2160p.mkv");
        let stop = Path::new("/data/downloads");
        let nested_path =
            Path::new("/data/downloads/Severance.S01-S02.2160p.WEB-DL-OurTV/Season 02/EP05.2160p.mkv");
        let folder_s = extract_parent_folder_season(nested_path, stop);
        assert_eq!(folder_s, Some(2));
        let merged_nested = merge_parsed(&ep_only_file, &multi_season_task, false, folder_s);
        assert_eq!(merged_nested.season, Some(2));
        assert_eq!(merged_nested.episodes, vec![5]);

        let flat_path =
            Path::new("/data/downloads/Severance.S01-S02.2160p.WEB-DL-OurTV/EP05.2160p.mkv");
        assert_eq!(extract_parent_folder_season(flat_path, stop), None);
        let merged_flat = merge_parsed(&ep_only_file, &multi_season_task, false, None);
        assert_eq!(merged_flat.season, None);
    }
}
