pub mod jobs;

use std::collections::HashMap;
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

use chrono::{DateTime, Utc};
use serde::Serialize;
use tokio::sync::{Mutex, Notify};

use crate::AppState;
use crate::db::Database;
use crate::db::jobs::ScheduledJobRecord;
use crate::error::{AppError, AppResult};

pub const JOB_TRANSMISSION_POLL: &str = "transmission_poll";
pub const JOB_RSS_SYNC: &str = "rss_sync";
pub const JOB_SUBSCRIPTION_SYNC: &str = "subscription_sync";
pub const JOB_SITE_STATS: &str = "site_stats";
pub const JOB_HOUSEKEEPING: &str = "housekeeping";
pub const JOB_COOKIECLOUD_SYNC: &str = "cookiecloud_sync";

#[derive(Debug, Clone, Copy)]
pub struct JobDefinition {
    pub key: &'static str,
    pub name: &'static str,
    pub description: &'static str,
    pub default_enabled: bool,
    pub default_interval_secs: u64,
    pub min_interval_secs: u64,
    pub max_interval_secs: u64,
    pub startup_delay_secs: u64,
}

pub const JOB_DEFINITIONS: &[JobDefinition] = &[
    JobDefinition {
        key: JOB_TRANSMISSION_POLL,
        name: "Transmission 下载轮询",
        description: "检查下载完成状态、接管带标签的手工任务、自动硬链入库并刷新 Emby，同时对账下载器中被外部移除的任务",
        default_enabled: true,
        default_interval_secs: 60,
        min_interval_secs: 15,
        max_interval_secs: 3600,
        startup_delay_secs: 10,
    },
    JobDefinition {
        key: JOB_RSS_SYNC,
        name: "RSS 增量同步",
        description: "拉取所有启用站点的 RSS（M-Team / PigGo 未配自定义 RSS 时自动调用 API 最新列表）写入本地缓存",
        default_enabled: true,
        default_interval_secs: 15 * 60,
        min_interval_secs: 5 * 60,
        max_interval_secs: 24 * 3600,
        startup_delay_secs: 20,
    },
    JobDefinition {
        key: JOB_SUBSCRIPTION_SYNC,
        name: "订阅追新巡检",
        description: "遍历所有追新中的电影/剧集订阅，仅匹配订阅后新同步到的本地 RSS 资源并按打分自动推送至下载器（不倒查历史老种）",
        default_enabled: true,
        default_interval_secs: 30 * 60,
        min_interval_secs: 5 * 60,
        max_interval_secs: 24 * 3600,
        startup_delay_secs: 45,
    },
    JobDefinition {
        key: JOB_SITE_STATS,
        name: "站点数据定时采集",
        description: "采集所有启用站点的上传、下载、分享率、魔力值、做种数与 H&R 状态，异常或活跃 H&R 触发告警",
        default_enabled: true,
        default_interval_secs: 24 * 3600,
        min_interval_secs: 3600,
        max_interval_secs: 7 * 24 * 3600,
        startup_delay_secs: 60,
    },
    JobDefinition {
        key: JOB_HOUSEKEEPING,
        name: "系统缓存与会话清理",
        description: "清理过期管理员登录会话、过期搜索缓存，以及保留超过 30 天的旧 RSS 缓存记录",
        default_enabled: true,
        default_interval_secs: 3600,
        min_interval_secs: 10 * 60,
        max_interval_secs: 24 * 3600,
        startup_delay_secs: 120,
    },
    JobDefinition {
        key: JOB_COOKIECLOUD_SYNC,
        name: "外部 CookieCloud 同步",
        description: "仅在 CookieCloud 为「外部服务端」模式时定时拉取解密 Cookie，自动更新匹配站点凭据与 Passkey",
        default_enabled: true,
        default_interval_secs: 6 * 3600,
        min_interval_secs: 15 * 60,
        max_interval_secs: 7 * 24 * 3600,
        startup_delay_secs: 90,
    },
];

pub fn find_job_definition(key: &str) -> Option<&'static JobDefinition> {
    JOB_DEFINITIONS.iter().find(|d| d.key == key)
}

#[derive(Debug, Clone, Serialize)]
pub struct ScheduledJobView {
    pub job_key: String,
    pub name: String,
    pub description: String,
    pub enabled: bool,
    pub interval_secs: u64,
    pub default_interval_secs: u64,
    pub min_interval_secs: u64,
    pub max_interval_secs: u64,
    pub running: bool,
    pub last_status: String,
    pub last_started_at: Option<String>,
    pub last_finished_at: Option<String>,
    pub last_duration_ms: Option<i64>,
    pub last_summary: Option<String>,
    pub last_error: Option<String>,
    pub next_run_at: Option<String>,
}

#[derive(Debug, Clone, Default)]
struct JobRuntime {
    running: bool,
    last_tick_at: Option<DateTime<Utc>>,
    next_run_at: Option<DateTime<Utc>>,
}

struct JobHandle {
    run_lock: Arc<Mutex<()>>,
    notify: Arc<Notify>,
    runtime: RwLock<JobRuntime>,
}

#[derive(Debug, Clone, Copy)]
pub struct EffectiveJobConfig {
    pub enabled: bool,
    pub interval_secs: u64,
}

/// Manages live schedule configuration, single-flight execution locks, wakeup signals,
/// and runtime telemetry for all background tasks.
pub struct SchedulerManager {
    handles: HashMap<&'static str, Arc<JobHandle>>,
}

impl Default for SchedulerManager {
    fn default() -> Self {
        Self::new()
    }
}

impl SchedulerManager {
    pub fn new() -> Self {
        let mut handles = HashMap::with_capacity(JOB_DEFINITIONS.len());
        for def in JOB_DEFINITIONS {
            handles.insert(
                def.key,
                Arc::new(JobHandle {
                    run_lock: Arc::new(Mutex::new(())),
                    notify: Arc::new(Notify::new()),
                    runtime: RwLock::new(JobRuntime::default()),
                }),
            );
        }
        Self { handles }
    }

    fn handle(&self, key: &str) -> Option<&Arc<JobHandle>> {
        self.handles.get(key)
    }

    pub(crate) fn notify_for(&self, key: &str) -> Arc<Notify> {
        self.handles
            .get(key)
            .expect("known scheduled job key")
            .notify
            .clone()
    }

    pub(crate) fn set_next_run(&self, key: &str, next: Option<DateTime<Utc>>) {
        if let Some(h) = self.handle(key)
            && let Ok(mut rt) = h.runtime.write()
        {
            rt.next_run_at = next;
        }
    }

    pub(crate) fn compute_wait_duration(
        &self,
        key: &str,
        interval_secs: u64,
        startup_delay_secs: u64,
    ) -> Duration {
        let last_tick = self
            .handle(key)
            .and_then(|h| h.runtime.read().ok().and_then(|rt| rt.last_tick_at));

        match last_tick {
            None => Duration::from_secs(startup_delay_secs),
            Some(last) => {
                let target = last + chrono::Duration::seconds(interval_secs as i64);
                let remaining = target - Utc::now();
                remaining.to_std().unwrap_or(Duration::ZERO)
            }
        }
    }

    pub async fn effective_config(&self, db: &Database, key: &str) -> EffectiveJobConfig {
        let def = find_job_definition(key).expect("known scheduled job key");
        match db.get_scheduled_job_record(key).await {
            Ok(Some(rec)) => EffectiveJobConfig {
                enabled: rec.enabled,
                interval_secs: rec
                    .interval_secs
                    .clamp(def.min_interval_secs, def.max_interval_secs),
            },
            _ => EffectiveJobConfig {
                enabled: def.default_enabled,
                interval_secs: def.default_interval_secs,
            },
        }
    }

    pub async fn list_views(&self, db: &Database) -> AppResult<Vec<ScheduledJobView>> {
        let records: HashMap<String, ScheduledJobRecord> = db
            .list_scheduled_job_records()
            .await?
            .into_iter()
            .map(|r| (r.job_key.clone(), r))
            .collect();

        Ok(JOB_DEFINITIONS
            .iter()
            .map(|def| self.build_view(def, records.get(def.key)))
            .collect())
    }

    pub async fn get_view(&self, db: &Database, key: &str) -> AppResult<ScheduledJobView> {
        let def = find_job_definition(key)
            .ok_or_else(|| AppError::NotFound(format!("未找到定时任务 '{key}'")))?;
        let record = db.get_scheduled_job_record(def.key).await?;
        Ok(self.build_view(def, record.as_ref()))
    }

    pub async fn update_config(
        &self,
        db: &Database,
        key: &str,
        enabled: Option<bool>,
        interval_secs: Option<u64>,
    ) -> AppResult<ScheduledJobView> {
        let def = find_job_definition(key)
            .ok_or_else(|| AppError::NotFound(format!("未找到定时任务 '{key}'")))?;

        let current = self.effective_config(db, def.key).await;
        let next_enabled = enabled.unwrap_or(current.enabled);
        let next_interval = match interval_secs {
            Some(secs) => {
                if secs < def.min_interval_secs || secs > def.max_interval_secs {
                    return Err(AppError::BadRequest(format!(
                        "任务「{}」的执行间隔必须在 {} ~ {} 之间",
                        def.name,
                        format_human_duration(def.min_interval_secs),
                        format_human_duration(def.max_interval_secs),
                    )));
                }
                secs
            }
            None => current.interval_secs,
        };

        db.upsert_scheduled_job_config(def.key, next_enabled, next_interval)
            .await?;

        if let Some(h) = self.handle(def.key) {
            if let Ok(mut rt) = h.runtime.write() {
                if !next_enabled {
                    rt.next_run_at = None;
                } else if let Some(last) = rt.last_tick_at {
                    let target = last + chrono::Duration::seconds(next_interval as i64);
                    rt.next_run_at = Some(target.max(Utc::now()));
                } else {
                    rt.next_run_at =
                        Some(Utc::now() + chrono::Duration::seconds(def.startup_delay_secs as i64));
                }
            }
            h.notify.notify_one();
        }

        self.get_view(db, def.key).await
    }

    pub async fn execute_job(
        &self,
        state: &AppState,
        key: &str,
        manual: bool,
    ) -> AppResult<ScheduledJobView> {
        let def = find_job_definition(key)
            .ok_or_else(|| AppError::NotFound(format!("未找到定时任务 '{key}'")))?;
        let handle = self
            .handle(def.key)
            .ok_or_else(|| AppError::NotFound(format!("未找到定时任务 '{key}'")))?;

        let _guard = match handle.run_lock.clone().try_lock_owned() {
            Ok(g) => g,
            Err(_) => {
                if manual {
                    return Err(AppError::Conflict(format!(
                        "定时任务「{}」正在运行中，请稍候再试",
                        def.name
                    )));
                }
                return self.get_view(&state.db, def.key).await;
            }
        };

        let cfg = self.effective_config(&state.db, def.key).await;
        let started_at = Utc::now();
        let timer = Instant::now();

        if let Ok(mut rt) = handle.runtime.write() {
            rt.running = true;
            rt.next_run_at = None;
        }

        let result = jobs::dispatch_job(state, def.key, manual, cfg.interval_secs).await;

        let finished_at = Utc::now();
        let duration_ms = timer.elapsed().as_millis() as i64;
        let (status, summary, error_msg) = match result {
            Ok(msg) => ("ok", Some(msg), None),
            Err(err) => {
                let err_str = err.to_string();
                tracing::warn!(job = def.key, manual, error = %err_str, "Scheduled job execution failed");
                ("error", None, Some(err_str))
            }
        };

        if let Err(db_err) = state
            .db
            .record_scheduled_job_run(
                def.key,
                def.default_enabled,
                def.default_interval_secs,
                &started_at.to_rfc3339(),
                &finished_at.to_rfc3339(),
                duration_ms,
                status,
                summary.as_deref(),
                error_msg.as_deref(),
            )
            .await
        {
            tracing::warn!(job = def.key, error = %db_err, "Failed to persist scheduled job run result");
        }

        let post_cfg = self.effective_config(&state.db, def.key).await;
        if let Ok(mut rt) = handle.runtime.write() {
            rt.running = false;
            rt.last_tick_at = Some(finished_at);
            rt.next_run_at = if post_cfg.enabled {
                Some(finished_at + chrono::Duration::seconds(post_cfg.interval_secs as i64))
            } else {
                None
            };
        }

        if manual {
            // Reset the sleeping background loop's timer to count from this manual run.
            handle.notify.notify_one();
        }

        self.get_view(&state.db, def.key).await
    }

    fn build_view(
        &self,
        def: &JobDefinition,
        record: Option<&ScheduledJobRecord>,
    ) -> ScheduledJobView {
        let rt = self
            .handle(def.key)
            .and_then(|h| h.runtime.read().ok().map(|r| r.clone()))
            .unwrap_or_default();

        let (enabled, interval_secs, last_status, last_started_at, last_finished_at, last_duration_ms, last_summary, last_error) =
            match record {
                Some(r) => (
                    r.enabled,
                    r.interval_secs
                        .clamp(def.min_interval_secs, def.max_interval_secs),
                    r.last_status.clone(),
                    r.last_started_at.clone(),
                    r.last_finished_at.clone(),
                    r.last_duration_ms,
                    r.last_summary.clone(),
                    r.last_error.clone(),
                ),
                None => (
                    def.default_enabled,
                    def.default_interval_secs,
                    "idle".to_string(),
                    None,
                    None,
                    None,
                    None,
                    None,
                ),
            };

        ScheduledJobView {
            job_key: def.key.to_string(),
            name: def.name.to_string(),
            description: def.description.to_string(),
            enabled,
            interval_secs,
            default_interval_secs: def.default_interval_secs,
            min_interval_secs: def.min_interval_secs,
            max_interval_secs: def.max_interval_secs,
            running: rt.running,
            last_status,
            last_started_at,
            last_finished_at,
            last_duration_ms,
            last_summary,
            last_error,
            next_run_at: if enabled {
                rt.next_run_at.map(|dt| dt.to_rfc3339())
            } else {
                None
            },
        }
    }
}

fn format_human_duration(secs: u64) -> String {
    if secs >= 86_400 && secs % 86_400 == 0 {
        format!("{} 天", secs / 86_400)
    } else if secs >= 3600 && secs % 3600 == 0 {
        format!("{} 小时", secs / 3600)
    } else if secs >= 60 && secs % 60 == 0 {
        format!("{} 分钟", secs / 60)
    } else {
        format!("{secs} 秒")
    }
}

/// Spawn all Kine background scheduler loops driven by live `SchedulerManager` config.
pub fn spawn_background_tasks(state: AppState) {
    jobs::spawn_all_loops(state);
}
