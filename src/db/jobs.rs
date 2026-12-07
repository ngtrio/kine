use chrono::Utc;
use sqlx::Row;

use crate::db::Database;
use crate::error::AppResult;

#[derive(Debug, Clone)]
pub struct ScheduledJobRecord {
    pub job_key: String,
    pub enabled: bool,
    pub interval_secs: u64,
    pub last_started_at: Option<String>,
    pub last_finished_at: Option<String>,
    pub last_duration_ms: Option<i64>,
    pub last_status: String,
    pub last_summary: Option<String>,
    pub last_error: Option<String>,
    pub updated_at: String,
}

impl Database {
    pub async fn list_scheduled_job_records(&self) -> AppResult<Vec<ScheduledJobRecord>> {
        let rows = sqlx::query(
            "SELECT job_key, enabled, interval_secs, last_started_at, last_finished_at, \
                    last_duration_ms, last_status, last_summary, last_error, updated_at \
             FROM scheduled_jobs ORDER BY job_key ASC",
        )
        .fetch_all(&self.pool)
        .await?;

        Ok(rows
            .into_iter()
            .map(|r| ScheduledJobRecord {
                job_key: r.get("job_key"),
                enabled: r.get::<i64, _>("enabled") != 0,
                interval_secs: r.get::<i64, _>("interval_secs").max(1) as u64,
                last_started_at: r.get("last_started_at"),
                last_finished_at: r.get("last_finished_at"),
                last_duration_ms: r.get("last_duration_ms"),
                last_status: r.get("last_status"),
                last_summary: r.get("last_summary"),
                last_error: r.get("last_error"),
                updated_at: r.get("updated_at"),
            })
            .collect())
    }

    pub async fn get_scheduled_job_record(
        &self,
        job_key: &str,
    ) -> AppResult<Option<ScheduledJobRecord>> {
        let row = sqlx::query(
            "SELECT job_key, enabled, interval_secs, last_started_at, last_finished_at, \
                    last_duration_ms, last_status, last_summary, last_error, updated_at \
             FROM scheduled_jobs WHERE job_key = ?1",
        )
        .bind(job_key)
        .fetch_optional(&self.pool)
        .await?;

        Ok(row.map(|r| ScheduledJobRecord {
            job_key: r.get("job_key"),
            enabled: r.get::<i64, _>("enabled") != 0,
            interval_secs: r.get::<i64, _>("interval_secs").max(1) as u64,
            last_started_at: r.get("last_started_at"),
            last_finished_at: r.get("last_finished_at"),
            last_duration_ms: r.get("last_duration_ms"),
            last_status: r.get("last_status"),
            last_summary: r.get("last_summary"),
            last_error: r.get("last_error"),
            updated_at: r.get("updated_at"),
        }))
    }

    pub async fn upsert_scheduled_job_config(
        &self,
        job_key: &str,
        enabled: bool,
        interval_secs: u64,
    ) -> AppResult<()> {
        let now = Utc::now().to_rfc3339();
        sqlx::query(
            "INSERT INTO scheduled_jobs (job_key, enabled, interval_secs, last_status, updated_at) \
             VALUES (?1, ?2, ?3, 'idle', ?4) \
             ON CONFLICT(job_key) DO UPDATE SET \
               enabled = excluded.enabled, \
               interval_secs = excluded.interval_secs, \
               updated_at = excluded.updated_at",
        )
        .bind(job_key)
        .bind(if enabled { 1_i64 } else { 0_i64 })
        .bind(interval_secs as i64)
        .bind(&now)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn record_scheduled_job_run(
        &self,
        job_key: &str,
        default_enabled: bool,
        default_interval_secs: u64,
        started_at: &str,
        finished_at: &str,
        duration_ms: i64,
        status: &str,
        summary: Option<&str>,
        error: Option<&str>,
    ) -> AppResult<()> {
        let now = Utc::now().to_rfc3339();
        sqlx::query(
            "INSERT INTO scheduled_jobs \
               (job_key, enabled, interval_secs, last_started_at, last_finished_at, \
                last_duration_ms, last_status, last_summary, last_error, updated_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10) \
             ON CONFLICT(job_key) DO UPDATE SET \
               last_started_at = excluded.last_started_at, \
               last_finished_at = excluded.last_finished_at, \
               last_duration_ms = excluded.last_duration_ms, \
               last_status = excluded.last_status, \
               last_summary = excluded.last_summary, \
               last_error = excluded.last_error, \
               updated_at = excluded.updated_at",
        )
        .bind(job_key)
        .bind(if default_enabled { 1_i64 } else { 0_i64 })
        .bind(default_interval_secs as i64)
        .bind(started_at)
        .bind(finished_at)
        .bind(duration_ms)
        .bind(status)
        .bind(summary)
        .bind(error)
        .bind(&now)
        .execute(&self.pool)
        .await?;
        Ok(())
    }
}
