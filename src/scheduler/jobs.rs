use std::collections::HashSet;
use std::time::Duration;

use chrono::{DateTime, Utc};

use crate::AppState;
use crate::api::cookiecloud::sync_from_cookiecloud;
use crate::api::subscriptions::sync_single_subscription;
use crate::db::transfers::UpsertDownloadTaskInput;
use crate::domain::Downloader;
use crate::downloader::{rebase_remote_download_dir, should_takeover};
use crate::error::AppResult;
use crate::indexer::registry::build_indexer;
use crate::organizer::pipeline::organize_download_task;

const RSS_SYNC_INTERVAL_SECS: u64 = 15 * 60;
const SUBSCRIPTION_SYNC_INTERVAL_SECS: u64 = 30 * 60;
const TRANSMISSION_POLL_INTERVAL_SECS: u64 = 60;
const SITE_STATS_CHECK_INTERVAL_SECS: u64 = 60 * 60;
const SITE_STATS_MIN_GAP_HOURS: i64 = 23;
const HOUSEKEEPING_INTERVAL_SECS: u64 = 60 * 60;
const COOKIECLOUD_EXTERNAL_INTERVAL_SECS: u64 = 6 * 60 * 60;
const RSS_RETENTION_DAYS: i64 = 30;

/// Spawn all Kine V1 Tokio background loops:
/// 1. Transmission completion & manual-takeover poller (60s)
/// 2. RSS periodic incremental sync across enabled sites (15m)
/// 3. Subscription episode matcher & auto-downloader (30m)
/// 4. Daily site user stats collector & health/HR alert emitter (checked hourly, 23h min gap)
/// 5. Expired sessions, search_cache, and old RSS retention cleanup (1h)
pub fn spawn_all_loops(state: AppState) {
    // 1. Transmission completion & manual takeover poller
    {
        let st = state.clone();
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(Duration::from_secs(TRANSMISSION_POLL_INTERVAL_SECS));
            interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            // Delay first tick briefly so startup finishes smoothly
            tokio::time::sleep(Duration::from_secs(10)).await;
            loop {
                interval.tick().await;
                if let Err(err) = run_transmission_poll_once(&st).await {
                    tracing::warn!(error = %err, "Transmission poller iteration failed");
                }
            }
        });
    }

    // 2. RSS periodic sync -> rss_torrents
    {
        let st = state.clone();
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(Duration::from_secs(RSS_SYNC_INTERVAL_SECS));
            interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            tokio::time::sleep(Duration::from_secs(20)).await;
            loop {
                interval.tick().await;
                if let Err(err) = run_rss_sync_once(&st).await {
                    tracing::warn!(error = %err, "RSS periodic sync iteration failed");
                }
            }
        });
    }

    // 3. Subscription matcher loop
    {
        let st = state.clone();
        tokio::spawn(async move {
            let mut interval =
                tokio::time::interval(Duration::from_secs(SUBSCRIPTION_SYNC_INTERVAL_SECS));
            interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            tokio::time::sleep(Duration::from_secs(45)).await;
            loop {
                interval.tick().await;
                if let Err(err) = run_subscription_sync_once(&st).await {
                    tracing::warn!(error = %err, "Subscription matcher iteration failed");
                }
            }
        });
    }

    // 4. Daily site user stats & health collector
    {
        let st = state.clone();
        tokio::spawn(async move {
            let mut interval =
                tokio::time::interval(Duration::from_secs(SITE_STATS_CHECK_INTERVAL_SECS));
            interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            tokio::time::sleep(Duration::from_secs(60)).await;
            loop {
                interval.tick().await;
                if let Err(err) = run_daily_site_stats_once(&st).await {
                    tracing::warn!(error = %err, "Daily site stats collector iteration failed");
                }
            }
        });
    }

    // 5. Expired sessions & cache cleanup
    {
        let st = state.clone();
        tokio::spawn(async move {
            let mut interval =
                tokio::time::interval(Duration::from_secs(HOUSEKEEPING_INTERVAL_SECS));
            interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                interval.tick().await;
                run_housekeeping_once(&st).await;
            }
        });
    }

    // 6. Periodic external CookieCloud pull (only active when cookiecloud_mode == "external")
    {
        let st = state;
        tokio::spawn(async move {
            let mut interval =
                tokio::time::interval(Duration::from_secs(COOKIECLOUD_EXTERNAL_INTERVAL_SECS));
            interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            tokio::time::sleep(Duration::from_secs(90)).await;
            loop {
                interval.tick().await;
                run_external_cookiecloud_sync_if_enabled(&st).await;
            }
        });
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

/// Fetch incremental RSS feeds for all enabled sites and persist into `rss_torrents`.
pub async fn run_rss_sync_once(state: &AppState) -> AppResult<usize> {
    let sites = state.db.list_enabled_sites(&state.cipher).await?;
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
                continue;
            }
        };

        match indexer.fetch_rss().await {
            Ok(items) => {
                if !items.is_empty() {
                    let count = state.db.upsert_rss_batch(&items).await?;
                    total_upserted += count;
                }
                let _ = state.db.update_site_health(site.id, "healthy", None).await;
            }
            Err(err) => {
                let err_msg = err.to_string();
                tracing::warn!(site = %site.code, error = %err_msg, "RSS sync failed for site");
                let _ = state
                    .db
                    .update_site_health(site.id, "error", Some(&err_msg))
                    .await;
            }
        }
    }

    Ok(total_upserted)
}

/// Run subscription matching across all active subscriptions once.
pub async fn run_subscription_sync_once(state: &AppState) -> AppResult<usize> {
    let subs = state.db.list_active_subscriptions().await?;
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

    Ok(total_pushed)
}

/// Collect daily site user stats (upload, download, ratio, bonus, seeding, HR) for sites whose
/// last snapshot is older than 23 hours, and emit health / HR alerts.
pub async fn run_daily_site_stats_once(state: &AppState) -> AppResult<usize> {
    let sites = state.db.list_enabled_sites(&state.cipher).await?;
    let now = Utc::now();
    let mut collected = 0usize;

    for site in sites {
        if let Ok(Some(latest)) = state.db.latest_site_stats(site.id).await
            && let Ok(last_ts) = DateTime::parse_from_rfc3339(&latest.recorded_at)
        {
            let elapsed_hours = (now - last_ts.with_timezone(&Utc)).num_hours();
            if elapsed_hours < SITE_STATS_MIN_GAP_HOURS {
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
                        &format!(
                            "请检查 Cookie / API Key 是否失效：{}",
                            err_msg
                        ),
                        None,
                    )
                    .await;
            }
        }
    }

    Ok(collected)
}

/// Purge expired admin sessions, expired search_cache entries, and aged RSS rows.
pub async fn run_housekeeping_once(state: &AppState) {
    match state.db.purge_expired_sessions().await {
        Ok(deleted) if deleted > 0 => {
            tracing::debug!(deleted, "Purged expired admin sessions");
        }
        Ok(_) => {}
        Err(err) => tracing::warn!(error = %err, "Failed to purge expired sessions"),
    }

    match state.db.prune_expired_search_cache().await {
        Ok(deleted) if deleted > 0 => {
            tracing::debug!(deleted, "Pruned expired search_cache entries");
        }
        Ok(_) => {}
        Err(err) => tracing::warn!(error = %err, "Failed to prune search_cache"),
    }

    match state.db.prune_expired_rss(RSS_RETENTION_DAYS).await {
        Ok(deleted) if deleted > 0 => {
            tracing::debug!(deleted, "Pruned aged rss_torrents rows");
        }
        Ok(_) => {}
        Err(err) => tracing::warn!(error = %err, "Failed to prune rss_torrents"),
    }
}

/// Pull cookies from configured external CookieCloud server when external mode is active.
pub async fn run_external_cookiecloud_sync_if_enabled(state: &AppState) {
    let Ok(settings) = state.db.load_settings(&state.cipher).await else {
        return;
    };
    if settings.cookiecloud_mode != "external" || settings.cookiecloud_external_url.is_none() {
        return;
    }
    if let Err(err) = sync_from_cookiecloud(state).await {
        tracing::warn!(error = %err, "Periodic external CookieCloud sync failed");
    }
}
