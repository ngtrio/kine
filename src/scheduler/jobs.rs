use std::collections::HashSet;

use chrono::{DateTime, Utc};

use crate::AppState;
use crate::api::cookiecloud::sync_from_cookiecloud;
use crate::api::subscriptions::sync_single_subscription;
use crate::db::transfers::UpsertDownloadTaskInput;
use crate::domain::Downloader;
use crate::downloader::{rebase_remote_download_dir, should_takeover};
use crate::error::{AppError, AppResult};
use crate::indexer::registry::build_indexer;
use crate::organizer::pipeline::organize_download_task;
use crate::scheduler::{
    JOB_COOKIECLOUD_SYNC, JOB_DEFINITIONS, JOB_HOUSEKEEPING, JOB_RSS_SYNC, JOB_SITE_STATS,
    JOB_SUBSCRIPTION_SYNC, JOB_TRANSMISSION_POLL, JobDefinition,
};

const SITE_STATS_DEFAULT_MIN_GAP_SECS: i64 = 23 * 3600;
const RSS_RETENTION_DAYS: i64 = 30;

/// Spawn all Kine background Tokio loops driven by `AppState::scheduler` live config.
pub fn spawn_all_loops(state: AppState) {
    for def in JOB_DEFINITIONS {
        spawn_job_loop(state.clone(), def);
    }
}

fn spawn_job_loop(state: AppState, def: &'static JobDefinition) {
    tokio::spawn(async move {
        let notify = state.scheduler.notify_for(def.key);

        loop {
            let cfg = state.scheduler.effective_config(&state.db, def.key).await;
            if !cfg.enabled {
                state.scheduler.set_next_run(def.key, None);
                notify.notified().await;
                continue;
            }

            let wait = state.scheduler.compute_wait_duration(
                def.key,
                cfg.interval_secs,
                def.startup_delay_secs,
            );
            if !wait.is_zero() {
                let next_at = Utc::now() + chrono::Duration::from_std(wait).unwrap_or_default();
                state.scheduler.set_next_run(def.key, Some(next_at));
                tokio::select! {
                    _ = tokio::time::sleep(wait) => {}
                    _ = notify.notified() => {
                        // Config changed or manual run shifted schedule; recompute wait cleanly.
                        continue;
                    }
                }
            }

            let cfg_now = state.scheduler.effective_config(&state.db, def.key).await;
            if !cfg_now.enabled {
                state.scheduler.set_next_run(def.key, None);
                continue;
            }

            let _ = state.scheduler.execute_job(&state, def.key, false).await;
        }
    });
}

/// Dispatch one execution of a scheduled job and return a human-readable summary string.
pub(crate) async fn dispatch_job(
    state: &AppState,
    key: &str,
    manual: bool,
    interval_secs: u64,
) -> AppResult<String> {
    match key {
        JOB_TRANSMISSION_POLL => {
            let processed = run_transmission_poll_once(state).await?;
            Ok(if processed == 0 {
                "轮询完成，无待处理任务变更".to_string()
            } else {
                format!("已处理 {processed} 个下载任务变更（入库/接管/对账）")
            })
        }
        JOB_RSS_SYNC => {
            let stats = run_rss_sync_detailed(state).await?;
            if stats.total_sites == 0 {
                Ok("暂无启用的 PT 站点".to_string())
            } else if stats.failed_sites == stats.total_sites {
                Err(AppError::BadRequest(format!(
                    "全部 {} 个启用站点 RSS 同步失败",
                    stats.total_sites
                )))
            } else if stats.failed_sites > 0 {
                Ok(format!(
                    "同步写入 {} 条 RSS（{}/{} 个站点成功，{} 个失败）",
                    stats.upserted, stats.ok_sites, stats.total_sites, stats.failed_sites
                ))
            } else {
                Ok(format!(
                    "已从 {} 个站点同步写入 {} 条 RSS 资源",
                    stats.ok_sites, stats.upserted
                ))
            }
        }
        JOB_SUBSCRIPTION_SYNC => {
            let (checked, pushed) = run_subscription_sync_detailed(state).await?;
            if checked == 0 {
                Ok("当前无活跃订阅".to_string())
            } else if pushed == 0 {
                Ok(format!("已检查 {checked} 个活跃订阅，暂无新匹配资源"))
            } else {
                Ok(format!("已检查 {checked} 个活跃订阅，自动推送 {pushed} 个下载"))
            }
        }
        JOB_SITE_STATS => {
            let min_gap_secs = if manual {
                0
            } else {
                ((interval_secs as i64) * 9 / 10).max(60)
            };
            let stats = run_site_stats_detailed(state, min_gap_secs).await?;
            if stats.total_sites == 0 {
                Ok("暂无启用的 PT 站点".to_string())
            } else if stats.collected == 0 && stats.failed > 0 && stats.skipped == 0 {
                Err(AppError::BadRequest(format!(
                    "全部 {} 个站点数据采集失败，请检查 Cookie / API Key",
                    stats.failed
                )))
            } else {
                let mut parts = vec![format!("采集 {} 个站点", stats.collected)];
                if stats.skipped > 0 {
                    parts.push(format!("跳过近期已采 {} 个", stats.skipped));
                }
                if stats.failed > 0 {
                    parts.push(format!("失败 {} 个", stats.failed));
                }
                Ok(parts.join("，"))
            }
        }
        JOB_HOUSEKEEPING => {
            let (sessions, cache, rss) = run_housekeeping_detailed(state).await;
            Ok(format!(
                "清理过期会话 {sessions} 条、搜索缓存 {cache} 条、超 {RSS_RETENTION_DAYS} 天旧 RSS {rss} 条"
            ))
        }
        JOB_COOKIECLOUD_SYNC => run_external_cookiecloud_sync_detailed(state, manual).await,
        other => Err(AppError::NotFound(format!("未知定时任务: {other}"))),
    }
}

/// Poll all enabled Transmission instances once:
/// - Detect completion of app-managed tasks
/// - Detect completed manual torrents matching `managed_label`
/// - Persist exact file byte fingerprints into `torrent_file_fingerprints`
/// - Trigger same-filesystem hardlink organizer & Emby refresh
pub async fn run_transmission_poll_once(state: &AppState) -> AppResult<usize> {
    let _poll_guard = state.transmission_poll_lock.lock().await;
    let downloaders = state.db.list_enabled_downloaders(&state.cipher).await?;
    let mut processed = 0usize;

    for dl in downloaders {
        if dl.kind != "transmission" {
            continue;
        }
        // Snapshot active tasks BEFORE listing torrents from Transmission so a task pushed
        // concurrently while `list_torrents` is in flight cannot be misclassified as missing.
        let active_tasks = state
            .db
            .list_active_download_tasks_for_downloader(dl.id)
            .await?;

        let client = dl.to_transmission_client(&state.http_clients);
        let remote_session_root = match client.default_download_dir().await {
            Ok(dir) => dir,
            Err(err) => {
                tracing::warn!(
                    downloader = %dl.name,
                    error = %err,
                    "Failed to fetch Transmission default download-dir via session-get"
                );
                continue;
            }
        };

        let torrents = match client.list_torrents().await {
            Ok(list) => list,
            Err(err) => {
                tracing::warn!(
                    downloader = %dl.name,
                    error = %err,
                    "Failed to poll Transmission instance"
                );
                continue;
            }
        };

        let present_hashes: HashSet<String> = torrents
            .iter()
            .map(|t| t.info_hash.trim().to_ascii_lowercase())
            .collect();

        for torrent in torrents {
            let mapped_local_dir = rebase_remote_download_dir(
                &torrent.download_dir,
                &remote_session_root,
                &dl.default_download_dir,
            );
            let existing = state
                .db
                .get_download_task_by_hash(dl.id, &torrent.info_hash)
                .await?;

            if let Some(mut task) = existing {
                if let Some(ref local_dir) = mapped_local_dir {
                    let _ = state
                        .db
                        .update_download_task_metadata(
                            task.id,
                            local_dir,
                            torrent.total_size as i64,
                        )
                        .await;
                    task.save_path = local_dir.clone();
                } else {
                    let _ = state
                        .db
                        .update_download_task_metadata(task.id, "", torrent.total_size as i64)
                        .await;
                }
                task.total_size_bytes = torrent.total_size as i64;

                let awaiting_completion =
                    matches!(task.status.as_str(), "queued" | "downloading" | "completed");
                if awaiting_completion && let Some(ref local_err) = torrent.local_error {
                    let msg = format!("Transmission 本地错误: {local_err}");
                    state
                        .db
                        .update_download_task_status(task.id, "failed", Some(&msg), false)
                        .await?;
                    let _ = state
                        .db
                        .record_event(
                            "error",
                            "transfer",
                            "Transmission 下载异常",
                            &format!("{} ({}): {}", task.title, dl.name, local_err),
                            None,
                        )
                        .await;
                    processed += 1;
                } else if awaiting_completion && torrent.is_finished {
                    if mapped_local_dir.is_none() {
                        let msg = format!(
                            "种子保存路径 '{}' 不在 Transmission 默认下载目录 '{}' 下，无法映射到 Kine 本地目录 '{}'",
                            torrent.download_dir, remote_session_root, dl.default_download_dir
                        );
                        state
                            .db
                            .update_download_task_status(task.id, "failed", Some(&msg), true)
                            .await?;
                        let _ = state
                            .db
                            .record_event(
                                "warn",
                                "transfer",
                                "下载目录超出默认根路径",
                                &msg,
                                None,
                            )
                            .await;
                        processed += 1;
                        continue;
                    }

                    state
                        .db
                        .update_download_task_status(task.id, "completed", None, true)
                        .await?;

                    let files = match client.get_torrent_files(&torrent.info_hash).await {
                        Ok(f) => {
                            let _ = state
                                .db
                                .replace_torrent_fingerprints(task.id, &torrent.info_hash, &f)
                                .await;
                            f
                        }
                        Err(err) => {
                            tracing::warn!(
                                hash = %torrent.info_hash,
                                error = %err,
                                "Failed to fetch torrent file list for fingerprints"
                            );
                            Vec::new()
                        }
                    };

                    if let Err(err) = organize_download_task(state, &task, &files).await {
                        tracing::error!(
                            task_id = task.id,
                            error = %err,
                            "Organize pipeline failed for completed task"
                        );
                    }
                    processed += 1;
                }
            } else if let Some(local_dir) = mapped_local_dir
                && should_takeover(&torrent, &dl.managed_label)
            {
                let task = state
                    .db
                    .upsert_download_task(&UpsertDownloadTaskInput {
                        downloader_id: dl.id,
                        info_hash: torrent.info_hash.clone(),
                        site_id: None,
                        site_torrent_id: None,
                        tmdb_id: None,
                        media_type: None,
                        subscription_id: None,
                        title: torrent.name.clone(),
                        save_path: local_dir,
                        total_size_bytes: torrent.total_size as i64,
                        source: "manual_takeover".to_string(),
                        status: "completed".to_string(),
                        error_msg: None,
                    })
                    .await?;

                let files = match client.get_torrent_files(&torrent.info_hash).await {
                    Ok(f) => {
                        let _ = state
                            .db
                            .replace_torrent_fingerprints(task.id, &torrent.info_hash, &f)
                            .await;
                        f
                    }
                    Err(err) => {
                        tracing::warn!(
                            hash = %torrent.info_hash,
                            error = %err,
                            "Failed to fetch torrent files for manual takeover"
                        );
                        Vec::new()
                    }
                };

                if let Err(err) = organize_download_task(state, &task, &files).await {
                    tracing::error!(
                        task_id = task.id,
                        error = %err,
                        "Organize pipeline failed for manual takeover task"
                    );
                }
                processed += 1;
            }
        }

        // Reconcile active tasks whose torrents were deleted directly inside Transmission.
        for task in active_tasks {
            let hash = task.info_hash.trim().to_ascii_lowercase();
            if present_hashes.contains(&hash) {
                continue;
            }
            if state
                .db
                .mark_download_task_removed_if_active(task.id, "种子已从下载器中移除")
                .await?
            {
                tracing::info!(
                    task_id = task.id,
                    hash = %hash,
                    downloader = %dl.name,
                    "Marked active download task as failed because torrent was removed from Transmission"
                );
                let _ = state
                    .db
                    .record_event(
                        "warn",
                        "transfer",
                        "下载任务已从下载器移除",
                        &format!("{} 已不在 {} 中，已自动结束下载状态", task.title, dl.name),
                        None,
                    )
                    .await;
                processed += 1;
            }
        }
    }

    Ok(processed)
}

struct RssSyncReport {
    total_sites: usize,
    ok_sites: usize,
    failed_sites: usize,
    upserted: usize,
}

/// Fetch incremental RSS feeds for all enabled sites and persist into `rss_torrents`.
pub async fn run_rss_sync_once(state: &AppState) -> AppResult<usize> {
    Ok(run_rss_sync_detailed(state).await?.upserted)
}

async fn run_rss_sync_detailed(state: &AppState) -> AppResult<RssSyncReport> {
    let sites = state.db.list_enabled_sites(&state.cipher).await?;
    let total_sites = sites.len();
    let mut ok_sites = 0usize;
    let mut failed_sites = 0usize;
    let mut total_upserted = 0usize;

    for site in sites {
        let cfg = site.to_indexer_config();
        let indexer = match build_indexer(
            &cfg,
            state.http_clients.clone(),
            state.rate_limiter.clone(),
            &state.templates,
        ) {
            Ok(idx) => idx,
            Err(err) => {
                tracing::warn!(site = %site.code, error = %err, "Skipping RSS sync: indexer build failed");
                failed_sites += 1;
                continue;
            }
        };

        match indexer.fetch_rss().await {
            Ok(items) => {
                if !items.is_empty() {
                    let count = state.db.upsert_rss_batch(&items).await?;
                    total_upserted += count;
                }
                ok_sites += 1;
                let _ = state.db.update_site_health(site.id, "healthy", None).await;
            }
            Err(err) => {
                let err_msg = err.to_string();
                tracing::warn!(site = %site.code, error = %err_msg, "RSS sync failed for site");
                failed_sites += 1;
                let _ = state
                    .db
                    .update_site_health(site.id, "error", Some(&err_msg))
                    .await;
            }
        }
    }

    Ok(RssSyncReport {
        total_sites,
        ok_sites,
        failed_sites,
        upserted: total_upserted,
    })
}

/// Run subscription matching across all active subscriptions once.
pub async fn run_subscription_sync_once(state: &AppState) -> AppResult<usize> {
    Ok(run_subscription_sync_detailed(state).await?.1)
}

async fn run_subscription_sync_detailed(state: &AppState) -> AppResult<(usize, usize)> {
    let subs = state.db.list_active_subscriptions().await?;
    let checked = subs.len();
    let mut total_pushed = 0usize;

    for sub in subs {
        match sync_single_subscription(state, sub.id).await {
            Ok(res) => {
                total_pushed += res.pushed;
            }
            Err(err) => {
                tracing::warn!(
                    subscription_id = sub.id,
                    title = %sub.title,
                    error = %err,
                    "Subscription sync failed"
                );
            }
        }
    }

    Ok((checked, total_pushed))
}

struct SiteStatsReport {
    total_sites: usize,
    collected: usize,
    skipped: usize,
    failed: usize,
}

/// Collect daily site user stats (upload, download, ratio, bonus, seeding, HR) for sites whose
/// last snapshot is older than 23 hours, and emit health / HR alerts.
pub async fn run_daily_site_stats_once(state: &AppState) -> AppResult<usize> {
    Ok(run_site_stats_detailed(state, SITE_STATS_DEFAULT_MIN_GAP_SECS)
        .await?
        .collected)
}

async fn run_site_stats_detailed(
    state: &AppState,
    min_gap_secs: i64,
) -> AppResult<SiteStatsReport> {
    let sites = state.db.list_enabled_sites(&state.cipher).await?;
    let total_sites = sites.len();
    let now = Utc::now();
    let mut collected = 0usize;
    let mut skipped = 0usize;
    let mut failed = 0usize;

    for site in sites {
        if min_gap_secs > 0
            && let Ok(Some(latest)) = state.db.latest_site_stats(site.id).await
            && let Ok(last_ts) = DateTime::parse_from_rfc3339(&latest.recorded_at)
        {
            let elapsed_secs = (now - last_ts.with_timezone(&Utc)).num_seconds();
            if elapsed_secs < min_gap_secs {
                skipped += 1;
                continue;
            }
        }

        let cfg = site.to_indexer_config();
        let indexer = match build_indexer(
            &cfg,
            state.http_clients.clone(),
            state.rate_limiter.clone(),
            &state.templates,
        ) {
            Ok(idx) => idx,
            Err(err) => {
                tracing::warn!(site = %site.code, error = %err, "Skipping daily stats: indexer build failed");
                failed += 1;
                continue;
            }
        };

        match indexer.fetch_user_stats().await {
            Ok(stats) => {
                let _ = state.db.record_site_stats(site.id, &stats).await;
                let _ = state.db.update_site_health(site.id, "healthy", None).await;
                if stats.hr_active_count > 0 {
                    let _ = state
                        .db
                        .record_event(
                            "warn",
                            "hr_alert",
                            &format!("{} 存在活跃 H&R 考核", site.name),
                            &format!(
                                "站点 {} 当前有 {} 个活跃 H&R 种子，请注意保种",
                                site.name, stats.hr_active_count
                            ),
                            None,
                        )
                        .await;
                }
                collected += 1;
            }
            Err(err) => {
                let err_msg = err.to_string();
                failed += 1;
                let _ = state
                    .db
                    .update_site_health(site.id, "error", Some(&err_msg))
                    .await;
                let _ = state
                    .db
                    .record_event(
                        "error",
                        "site_health",
                        &format!("{} 每日数据采集失败", site.name),
                        &format!("请检查 Cookie / API Key 是否失效：{}", err_msg),
                        None,
                    )
                    .await;
            }
        }
    }

    Ok(SiteStatsReport {
        total_sites,
        collected,
        skipped,
        failed,
    })
}

/// Purge expired admin sessions, expired search_cache entries, and aged RSS rows.
pub async fn run_housekeeping_once(state: &AppState) {
    let _ = run_housekeeping_detailed(state).await;
}

async fn run_housekeeping_detailed(state: &AppState) -> (u64, u64, u64) {
    let sessions = match state.db.purge_expired_sessions().await {
        Ok(deleted) => {
            if deleted > 0 {
                tracing::debug!(deleted, "Purged expired admin sessions");
            }
            deleted
        }
        Err(err) => {
            tracing::warn!(error = %err, "Failed to purge expired sessions");
            0
        }
    };

    let cache = match state.db.prune_expired_search_cache().await {
        Ok(deleted) => {
            if deleted > 0 {
                tracing::debug!(deleted, "Pruned expired search_cache entries");
            }
            deleted
        }
        Err(err) => {
            tracing::warn!(error = %err, "Failed to prune search_cache");
            0
        }
    };

    let rss = match state.db.prune_expired_rss(RSS_RETENTION_DAYS).await {
        Ok(deleted) => {
            if deleted > 0 {
                tracing::debug!(deleted, "Pruned aged rss_torrents rows");
            }
            deleted
        }
        Err(err) => {
            tracing::warn!(error = %err, "Failed to prune rss_torrents");
            0
        }
    };

    (sessions, cache, rss)
}

async fn run_external_cookiecloud_sync_detailed(
    state: &AppState,
    manual: bool,
) -> AppResult<String> {
    let settings = state.db.load_settings(&state.cipher).await?;
    if settings.cookiecloud_mode != "external" || settings.cookiecloud_external_url.is_none() {
        if manual {
            // In builtin mode, manual trigger still runs sync_from_cookiecloud against the latest pushed blob!
            let res = sync_from_cookiecloud(state).await?;
            let matched = if res.matched_sites.is_empty() {
                "无匹配站点".to_string()
            } else {
                res.matched_sites.join(", ")
            };
            return Ok(format!(
                "已按内置 CookieCloud 快照同步 {} 个站点（{matched}）",
                res.updated_count
            ));
        }
        return Ok("当前为内置接收模式，跳过外部定时拉取".to_string());
    }

    let res = sync_from_cookiecloud(state).await?;
    let matched = if res.matched_sites.is_empty() {
        "无匹配站点".to_string()
    } else {
        res.matched_sites.join(", ")
    };
    Ok(format!(
        "已从外部 CookieCloud 同步 {} 个站点（{matched}）",
        res.updated_count
    ))
}
