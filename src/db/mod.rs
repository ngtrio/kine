pub mod jobs;
pub mod rss;
pub mod scoring;
pub mod sites;
pub mod subscriptions;
pub mod transfers;

use std::path::Path;
use std::str::FromStr;
use std::time::Duration;

use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::Row;
use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePool, SqlitePoolOptions};
use uuid::Uuid;

use crate::crypto::MasterCipher;
use crate::domain::SystemEvent;
use crate::error::AppResult;

pub const DEFAULT_MOVIES_DIR: &str = "/data/media/Movies";
pub const DEFAULT_TV_DIR: &str = "/data/media/TV";
pub const DEFAULT_MOVIE_TEMPLATE: &str =
    "{title} ({year}) [tmdbid={tmdb_id}]/{title} ({year}) - {resolution}.{ext}";
pub const DEFAULT_TV_TEMPLATE: &str =
    "{title} ({year}) [tmdbid={tmdb_id}]/Season {season:02}/{title} - S{season:02}E{episode:02} - {resolution}.{ext}";

#[derive(Clone)]
pub struct Database {
    pool: SqlitePool,
}

impl Database {
    pub async fn connect(db_path: &Path) -> Result<Self> {
        if let Some(parent) = db_path.parent() {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("failed to create db dir {}", parent.display()))?;
        }

        let db_url = format!("sqlite://{}", db_path.display());

        // Run schema migrations on a dedicated connection with `foreign_keys = OFF` so SQLite
        // table-rebuild migrations (e.g. relaxing CHECK constraints) run atomically inside SQLx's
        // transaction without triggering `ON DELETE CASCADE` on child tables.
        let mig_opts = SqliteConnectOptions::from_str(&db_url)
            .with_context(|| format!("invalid sqlite url: {db_url}"))?
            .create_if_missing(true)
            .journal_mode(SqliteJournalMode::Wal)
            .foreign_keys(false)
            .busy_timeout(Duration::from_secs(5));
        let mig_pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(mig_opts)
            .await
            .context("failed to connect to SQLite database for migrations")?;
        sqlx::migrate!("./migrations")
            .run(&mig_pool)
            .await
            .context("failed to run SQLite migrations")?;
        let fk_violations = sqlx::query("PRAGMA foreign_key_check")
            .fetch_all(&mig_pool)
            .await
            .context("failed to run SQLite foreign_key_check")?;
        if !fk_violations.is_empty() {
            anyhow::bail!(
                "SQLite foreign_key_check failed after migrations ({} violation(s))",
                fk_violations.len()
            );
        }
        mig_pool.close().await;

        let opts = SqliteConnectOptions::from_str(&db_url)
            .with_context(|| format!("invalid sqlite url: {db_url}"))?
            .create_if_missing(true)
            .journal_mode(SqliteJournalMode::Wal)
            .foreign_keys(true)
            .busy_timeout(Duration::from_secs(5));

        let pool = SqlitePoolOptions::new()
            .max_connections(5)
            .connect_with(opts)
            .await
            .context("failed to connect to SQLite database")?;

        Ok(Self { pool })
    }

    pub fn pool(&self) -> &SqlitePool {
        &self.pool
    }

    // ---- Admin Users & Sessions ----

    pub async fn has_admin(&self) -> AppResult<bool> {
        let count: i64 = sqlx::query_scalar("SELECT COUNT(1) FROM admin_users")
            .fetch_one(&self.pool)
            .await?;
        Ok(count > 0)
    }

    pub async fn create_admin(&self, username: &str, password_hash: &str) -> AppResult<i64> {
        let res = sqlx::query(
            "INSERT INTO admin_users (username, password_hash) VALUES (?1, ?2)",
        )
        .bind(username)
        .bind(password_hash)
        .execute(&self.pool)
        .await?;
        Ok(res.last_insert_rowid())
    }

    pub async fn find_admin_by_username(&self, username: &str) -> AppResult<Option<AdminUserRow>> {
        let row = sqlx::query(
            "SELECT id, username, password_hash FROM admin_users WHERE username = ?1",
        )
        .bind(username)
        .fetch_optional(&self.pool)
        .await?;

        Ok(row.map(|r| AdminUserRow {
            id: r.get("id"),
            username: r.get("username"),
            password_hash: r.get("password_hash"),
        }))
    }

    pub async fn find_admin_by_id(&self, user_id: i64) -> AppResult<Option<AdminUserRow>> {
        let row = sqlx::query("SELECT id, username, password_hash FROM admin_users WHERE id = ?1")
            .bind(user_id)
            .fetch_optional(&self.pool)
            .await?;

        Ok(row.map(|r| AdminUserRow {
            id: r.get("id"),
            username: r.get("username"),
            password_hash: r.get("password_hash"),
        }))
    }

    /// Update an admin user's Argon2id password hash and revoke all other active sessions
    /// (preserving `keep_token_hash` so the caller stays signed in).
    pub async fn update_admin_password(
        &self,
        user_id: i64,
        password_hash: &str,
        keep_token_hash: Option<&str>,
    ) -> AppResult<u64> {
        let mut tx = self.pool.begin().await?;

        sqlx::query("UPDATE admin_users SET password_hash = ?1 WHERE id = ?2")
            .bind(password_hash)
            .bind(user_id)
            .execute(&mut *tx)
            .await?;

        let revoked = match keep_token_hash {
            Some(current) => {
                sqlx::query(
                    "DELETE FROM admin_sessions WHERE user_id = ?1 AND token_hash != ?2",
                )
                .bind(user_id)
                .bind(current)
                .execute(&mut *tx)
                .await?
                .rows_affected()
            }
            None => {
                sqlx::query("DELETE FROM admin_sessions WHERE user_id = ?1")
                    .bind(user_id)
                    .execute(&mut *tx)
                    .await?
                    .rows_affected()
            }
        };

        tx.commit().await?;
        Ok(revoked)
    }

    pub async fn create_session(
        &self,
        token_hash: &str,
        user_id: i64,
        expires_at: DateTime<Utc>,
    ) -> AppResult<()> {
        sqlx::query(
            "INSERT INTO admin_sessions (token_hash, user_id, expires_at) VALUES (?1, ?2, ?3)",
        )
        .bind(token_hash)
        .bind(user_id)
        .bind(expires_at.to_rfc3339())
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn get_session_user(&self, token_hash: &str) -> AppResult<Option<SessionUser>> {
        let now = Utc::now().to_rfc3339();
        let row = sqlx::query(
            "SELECT u.id, u.username
             FROM admin_sessions s
             JOIN admin_users u ON u.id = s.user_id
             WHERE s.token_hash = ?1 AND s.expires_at > ?2",
        )
        .bind(token_hash)
        .bind(now)
        .fetch_optional(&self.pool)
        .await?;

        Ok(row.map(|r| SessionUser {
            user_id: r.get("id"),
            username: r.get("username"),
        }))
    }

    pub async fn delete_session(&self, token_hash: &str) -> AppResult<()> {
        sqlx::query("DELETE FROM admin_sessions WHERE token_hash = ?1")
            .bind(token_hash)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub async fn purge_expired_sessions(&self) -> AppResult<u64> {
        let now = Utc::now().to_rfc3339();
        let res = sqlx::query("DELETE FROM admin_sessions WHERE expires_at <= ?1")
            .bind(now)
            .execute(&self.pool)
            .await?;
        Ok(res.rows_affected())
    }

    // ---- App Settings (with AES-256-GCM at-rest encryption for secrets) ----

    async fn get_raw_setting(
        &self,
        key: &str,
        cipher: &MasterCipher,
    ) -> AppResult<Option<String>> {
        let row = sqlx::query(
            "SELECT value_json, is_encrypted FROM app_settings WHERE key = ?1",
        )
        .bind(key)
        .fetch_optional(&self.pool)
        .await?;

        match row {
            None => Ok(None),
            Some(r) => {
                let raw: String = r.get("value_json");
                let is_encrypted: i64 = r.get("is_encrypted");
                if is_encrypted != 0 {
                    Ok(Some(cipher.decrypt_str(&raw)?))
                } else {
                    Ok(Some(raw))
                }
            }
        }
    }

    async fn set_raw_setting(
        &self,
        key: &str,
        value: &str,
        encrypt: bool,
        cipher: &MasterCipher,
    ) -> AppResult<()> {
        let stored = if encrypt {
            cipher.encrypt_str(value)?
        } else {
            value.to_string()
        };

        sqlx::query(
            "INSERT INTO app_settings (key, value_json, is_encrypted, updated_at)
             VALUES (?1, ?2, ?3, strftime('%Y-%m-%dT%H:%M:%SZ', 'now'))
             ON CONFLICT(key) DO UPDATE SET
               value_json = excluded.value_json,
               is_encrypted = excluded.is_encrypted,
               updated_at = excluded.updated_at",
        )
        .bind(key)
        .bind(stored)
        .bind(if encrypt { 1_i64 } else { 0_i64 })
        .execute(&self.pool)
        .await?;

        Ok(())
    }

    async fn delete_setting(&self, key: &str) -> AppResult<()> {
        sqlx::query("DELETE FROM app_settings WHERE key = ?1")
            .bind(key)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub async fn load_settings(&self, cipher: &MasterCipher) -> AppResult<AppSettings> {
        let proxy_url = self
            .get_raw_setting("proxy_url", cipher)
            .await?
            .filter(|s| !s.is_empty());

        let tmdb_use_proxy = self
            .get_raw_setting("tmdb_use_proxy", cipher)
            .await?
            .and_then(|s| s.parse::<bool>().ok())
            .unwrap_or(true);

        let tmdb_api_key = self
            .get_raw_setting("tmdb_api_key", cipher)
            .await?
            .filter(|s| !s.is_empty());

        let emby_url = self
            .get_raw_setting("emby_url", cipher)
            .await?
            .filter(|s| !s.is_empty());

        let emby_api_key = self
            .get_raw_setting("emby_api_key", cipher)
            .await?
            .filter(|s| !s.is_empty());

        let movies_dir = self
            .get_raw_setting("movies_dir", cipher)
            .await?
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| DEFAULT_MOVIES_DIR.to_string());

        let tv_dir = self
            .get_raw_setting("tv_dir", cipher)
            .await?
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| DEFAULT_TV_DIR.to_string());

        let movie_template = self
            .get_raw_setting("movie_template", cipher)
            .await?
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| DEFAULT_MOVIE_TEMPLATE.to_string());

        let tv_template = self
            .get_raw_setting("tv_template", cipher)
            .await?
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| DEFAULT_TV_TEMPLATE.to_string());

        let cookiecloud_mode = self
            .get_raw_setting("cookiecloud_mode", cipher)
            .await?
            .filter(|s| s == "builtin" || s == "external")
            .unwrap_or_else(|| "builtin".to_string());

        let cookiecloud_external_url = self
            .get_raw_setting("cookiecloud_external_url", cipher)
            .await?
            .filter(|s| !s.is_empty());

        let cookiecloud_uuid = match self
            .get_raw_setting("cookiecloud_uuid", cipher)
            .await?
            .filter(|s| !s.is_empty())
        {
            Some(existing) => existing,
            None => {
                let generated = Uuid::new_v4().to_string();
                self.set_raw_setting("cookiecloud_uuid", &generated, false, cipher)
                    .await?;
                generated
            }
        };

        let cookiecloud_password = self
            .get_raw_setting("cookiecloud_password", cipher)
            .await?
            .filter(|s| !s.is_empty());

        Ok(AppSettings {
            proxy_url,
            tmdb_use_proxy,
            tmdb_api_key,
            emby_url,
            emby_api_key,
            movies_dir,
            tv_dir,
            movie_template,
            tv_template,
            cookiecloud_mode,
            cookiecloud_external_url,
            cookiecloud_uuid,
            cookiecloud_password,
        })
    }

    pub async fn update_settings(
        &self,
        patch: &UpdateSettingsPatch,
        cipher: &MasterCipher,
    ) -> AppResult<AppSettings> {
        if let Some(ref val) = patch.proxy_url {
            let trimmed = val.trim();
            if trimmed.is_empty() {
                self.delete_setting("proxy_url").await?;
            } else {
                self.set_raw_setting("proxy_url", trimmed, true, cipher)
                    .await?;
            }
        }
        if let Some(val) = patch.tmdb_use_proxy {
            self.set_raw_setting("tmdb_use_proxy", &val.to_string(), false, cipher)
                .await?;
        }
        if let Some(ref val) = patch.tmdb_api_key {
            let trimmed = val.trim();
            if trimmed.is_empty() {
                self.delete_setting("tmdb_api_key").await?;
            } else {
                self.set_raw_setting("tmdb_api_key", trimmed, true, cipher)
                    .await?;
            }
        }
        if let Some(ref val) = patch.emby_url {
            let trimmed = val.trim();
            if trimmed.is_empty() {
                self.delete_setting("emby_url").await?;
            } else {
                self.set_raw_setting("emby_url", trimmed, false, cipher)
                    .await?;
            }
        }
        if let Some(ref val) = patch.emby_api_key {
            let trimmed = val.trim();
            if trimmed.is_empty() {
                self.delete_setting("emby_api_key").await?;
            } else {
                self.set_raw_setting("emby_api_key", trimmed, true, cipher)
                    .await?;
            }
        }
        if let Some(ref val) = patch.movies_dir {
            let trimmed = val.trim();
            if !trimmed.is_empty() {
                self.set_raw_setting("movies_dir", trimmed, false, cipher)
                    .await?;
            }
        }
        if let Some(ref val) = patch.tv_dir {
            let trimmed = val.trim();
            if !trimmed.is_empty() {
                self.set_raw_setting("tv_dir", trimmed, false, cipher)
                    .await?;
            }
        }
        if let Some(ref val) = patch.movie_template {
            let trimmed = val.trim();
            if !trimmed.is_empty() {
                self.set_raw_setting("movie_template", trimmed, false, cipher)
                    .await?;
            }
        }
        if let Some(ref val) = patch.tv_template {
            let trimmed = val.trim();
            if !trimmed.is_empty() {
                self.set_raw_setting("tv_template", trimmed, false, cipher)
                    .await?;
            }
        }
        if let Some(ref val) = patch.cookiecloud_mode
            && (val == "builtin" || val == "external")
        {
            self.set_raw_setting("cookiecloud_mode", val, false, cipher)
                .await?;
        }
        if let Some(ref val) = patch.cookiecloud_external_url {
            let trimmed = val.trim();
            if trimmed.is_empty() {
                self.delete_setting("cookiecloud_external_url").await?;
            } else {
                self.set_raw_setting("cookiecloud_external_url", trimmed, false, cipher)
                    .await?;
            }
        }
        if let Some(ref val) = patch.cookiecloud_uuid {
            let trimmed = val.trim();
            if !trimmed.is_empty() {
                self.set_raw_setting("cookiecloud_uuid", trimmed, false, cipher)
                    .await?;
            }
        }
        if let Some(ref val) = patch.cookiecloud_password {
            let trimmed = val.trim();
            if trimmed.is_empty() {
                self.delete_setting("cookiecloud_password").await?;
            } else {
                self.set_raw_setting("cookiecloud_password", trimmed, true, cipher)
                    .await?;
            }
        }

        self.load_settings(cipher).await
    }

    // ---- System Events & Alerts ----

    pub async fn record_event(
        &self,
        level: &str,
        category: &str,
        title: &str,
        message: &str,
        payload_json: Option<&str>,
    ) -> AppResult<i64> {
        let res = sqlx::query(
            "INSERT INTO system_events (level, category, title, message, payload_json)
             VALUES (?1, ?2, ?3, ?4, ?5)",
        )
        .bind(level)
        .bind(category)
        .bind(title)
        .bind(message)
        .bind(payload_json)
        .execute(&self.pool)
        .await?;
        Ok(res.last_insert_rowid())
    }

    pub async fn list_events(&self, limit: i64, unacked_only: bool) -> AppResult<Vec<SystemEvent>> {
        let sql = if unacked_only {
            "SELECT id, level, category, title, message, payload_json, acknowledged, created_at
             FROM system_events
             WHERE acknowledged = 0
             ORDER BY id DESC
             LIMIT ?1"
        } else {
            "SELECT id, level, category, title, message, payload_json, acknowledged, created_at
             FROM system_events
             ORDER BY id DESC
             LIMIT ?1"
        };

        let rows = sqlx::query(sql).bind(limit).fetch_all(&self.pool).await?;
        Ok(rows
            .into_iter()
            .map(|r| SystemEvent {
                id: r.get("id"),
                level: r.get("level"),
                category: r.get("category"),
                title: r.get("title"),
                message: r.get("message"),
                payload_json: r.get("payload_json"),
                acknowledged: r.get::<i64, _>("acknowledged") != 0,
                created_at: r.get("created_at"),
            })
            .collect())
    }

    pub async fn ack_event(&self, event_id: i64) -> AppResult<bool> {
        let res = sqlx::query("UPDATE system_events SET acknowledged = 1 WHERE id = ?1")
            .bind(event_id)
            .execute(&self.pool)
            .await?;
        Ok(res.rows_affected() > 0)
    }

    pub async fn dashboard_counts(&self) -> AppResult<DashboardCounts> {
        let sites_total: i64 = sqlx::query_scalar("SELECT COUNT(1) FROM sites")
            .fetch_one(&self.pool)
            .await?;
        let sites_enabled: i64 =
            sqlx::query_scalar("SELECT COUNT(1) FROM sites WHERE enabled = 1")
                .fetch_one(&self.pool)
                .await?;
        let subscriptions_active: i64 =
            sqlx::query_scalar("SELECT COUNT(1) FROM subscriptions WHERE status = 'active'")
                .fetch_one(&self.pool)
                .await?;
        let manual_pending: i64 = sqlx::query_scalar(
            "SELECT COUNT(1) FROM media_transfers WHERE status = 'manual_pending'",
        )
        .fetch_one(&self.pool)
        .await?;
        let unacked_alerts: i64 = sqlx::query_scalar(
            "SELECT COUNT(1) FROM system_events WHERE acknowledged = 0 AND level IN ('warn', 'error')",
        )
        .fetch_one(&self.pool)
        .await?;
        let scoring_profiles: i64 = sqlx::query_scalar("SELECT COUNT(1) FROM scoring_profiles")
            .fetch_one(&self.pool)
            .await?;

        Ok(DashboardCounts {
            sites_total,
            sites_enabled,
            subscriptions_active,
            manual_pending,
            unacked_alerts,
            scoring_profiles,
        })
    }
}

#[derive(Debug, Clone)]
pub struct AdminUserRow {
    pub id: i64,
    pub username: String,
    pub password_hash: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct SessionUser {
    pub user_id: i64,
    pub username: String,
}

#[derive(Debug, Clone)]
pub struct AppSettings {
    pub proxy_url: Option<String>,
    pub tmdb_use_proxy: bool,
    pub tmdb_api_key: Option<String>,
    pub emby_url: Option<String>,
    pub emby_api_key: Option<String>,
    pub movies_dir: String,
    pub tv_dir: String,
    pub movie_template: String,
    pub tv_template: String,
    pub cookiecloud_mode: String,
    pub cookiecloud_external_url: Option<String>,
    pub cookiecloud_uuid: String,
    pub cookiecloud_password: Option<String>,
}

/// Safe API response view for settings (API keys/passwords are never echoed back in plaintext).
#[derive(Debug, Clone, Serialize)]
pub struct SettingsView {
    pub proxy_url: Option<String>,
    pub tmdb_use_proxy: bool,
    pub has_tmdb_api_key: bool,
    pub emby_url: Option<String>,
    pub has_emby_api_key: bool,
    pub movies_dir: String,
    pub tv_dir: String,
    pub movie_template: String,
    pub tv_template: String,
    pub cookiecloud_mode: String,
    pub cookiecloud_external_url: Option<String>,
    pub cookiecloud_uuid: String,
    pub has_cookiecloud_password: bool,
}

impl From<&AppSettings> for SettingsView {
    fn from(s: &AppSettings) -> Self {
        Self {
            proxy_url: s.proxy_url.clone(),
            tmdb_use_proxy: s.tmdb_use_proxy,
            has_tmdb_api_key: s.tmdb_api_key.is_some(),
            emby_url: s.emby_url.clone(),
            has_emby_api_key: s.emby_api_key.is_some(),
            movies_dir: s.movies_dir.clone(),
            tv_dir: s.tv_dir.clone(),
            movie_template: s.movie_template.clone(),
            tv_template: s.tv_template.clone(),
            cookiecloud_mode: s.cookiecloud_mode.clone(),
            cookiecloud_external_url: s.cookiecloud_external_url.clone(),
            cookiecloud_uuid: s.cookiecloud_uuid.clone(),
            has_cookiecloud_password: s.cookiecloud_password.is_some(),
        }
    }
}

/// Partial update payload: `None` leaves existing value untouched, `Some("")` clears optional fields.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct UpdateSettingsPatch {
    pub proxy_url: Option<String>,
    pub tmdb_use_proxy: Option<bool>,
    pub tmdb_api_key: Option<String>,
    pub emby_url: Option<String>,
    pub emby_api_key: Option<String>,
    pub movies_dir: Option<String>,
    pub tv_dir: Option<String>,
    pub movie_template: Option<String>,
    pub tv_template: Option<String>,
    pub cookiecloud_mode: Option<String>,
    pub cookiecloud_external_url: Option<String>,
    pub cookiecloud_uuid: Option<String>,
    pub cookiecloud_password: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct DashboardCounts {
    pub sites_total: i64,
    pub sites_enabled: i64,
    pub subscriptions_active: i64,
    pub manual_pending: i64,
    pub unacked_alerts: i64,
    pub scoring_profiles: i64,
}
