use serde::{Deserialize, Serialize};
use sqlx::Row;

use crate::crypto::MasterCipher;
use crate::db::Database;
use crate::domain::TorrentFileInfo;
use crate::downloader::TransmissionClient;
use crate::error::{AppError, AppResult};
use crate::http::HttpClients;

#[derive(Debug, Clone)]
pub struct DownloaderRecord {
    pub id: i64,
    pub name: String,
    pub kind: String,
    pub rpc_url: String,
    pub username: Option<String>,
    pub password: Option<String>,
    pub default_download_dir: String,
    pub managed_label: String,
    pub is_default: bool,
    pub enabled: bool,
    pub created_at: String,
    pub updated_at: String,
}

impl DownloaderRecord {
    pub fn to_view(&self) -> DownloaderView {
        DownloaderView {
            id: self.id,
            name: self.name.clone(),
            kind: self.kind.clone(),
            rpc_url: self.rpc_url.clone(),
            username: self.username.clone(),
            has_password: self.password.is_some(),
            default_download_dir: self.default_download_dir.clone(),
            managed_label: self.managed_label.clone(),
            is_default: self.is_default,
            enabled: self.enabled,
            created_at: self.created_at.clone(),
            updated_at: self.updated_at.clone(),
        }
    }

    pub fn to_transmission_client(&self, http_clients: &HttpClients) -> TransmissionClient {
        TransmissionClient::new(
            self.id,
            self.rpc_url.clone(),
            self.username.clone(),
            self.password.clone(),
            http_clients.client(false),
        )
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DownloaderView {
    pub id: i64,
    pub name: String,
    pub kind: String,
    pub rpc_url: String,
    pub username: Option<String>,
    pub has_password: bool,
    pub default_download_dir: String,
    pub managed_label: String,
    pub is_default: bool,
    pub enabled: bool,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone)]
pub struct CreateDownloaderInput {
    pub name: String,
    pub kind: String,
    pub rpc_url: String,
    pub username: Option<String>,
    pub password: Option<String>,
    pub default_download_dir: String,
    pub managed_label: String,
    pub is_default: bool,
    pub enabled: bool,
}

#[derive(Debug, Clone, Default)]
pub struct UpdateDownloaderPatch {
    pub name: Option<String>,
    pub kind: Option<String>,
    pub rpc_url: Option<String>,
    pub username: Option<String>,
    pub password: Option<String>,
    pub default_download_dir: Option<String>,
    pub managed_label: Option<String>,
    pub is_default: Option<bool>,
    pub enabled: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DownloadTask {
    pub id: i64,
    pub downloader_id: i64,
    pub info_hash: String,
    pub site_id: Option<i64>,
    pub site_torrent_id: Option<String>,
    pub tmdb_id: Option<i64>,
    pub media_type: Option<String>,
    pub subscription_id: Option<i64>,
    pub title: String,
    pub save_path: String,
    pub total_size_bytes: i64,
    pub source: String,
    pub status: String,
    pub error_msg: Option<String>,
    pub created_at: String,
    pub completed_at: Option<String>,
}

#[derive(Debug, Clone)]
pub struct UpsertDownloadTaskInput {
    pub downloader_id: i64,
    pub info_hash: String,
    pub site_id: Option<i64>,
    pub site_torrent_id: Option<String>,
    pub tmdb_id: Option<i64>,
    pub media_type: Option<String>,
    pub subscription_id: Option<i64>,
    pub title: String,
    pub save_path: String,
    pub total_size_bytes: i64,
    pub source: String,
    pub status: String,
    pub error_msg: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TorrentFileFingerprint {
    pub id: i64,
    pub download_task_id: i64,
    pub info_hash: String,
    pub relative_path: String,
    pub file_size_bytes: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MediaTransfer {
    pub id: i64,
    pub download_task_id: Option<i64>,
    pub source_path: String,
    pub target_path: Option<String>,
    pub tmdb_id: Option<i64>,
    pub media_type: Option<String>,
    pub season: Option<i64>,
    pub episode: Option<i64>,
    pub status: String,
    pub error_msg: Option<String>,
    pub created_at: String,
}

#[derive(Debug, Clone)]
pub struct CreateMediaTransferInput {
    pub download_task_id: Option<i64>,
    pub source_path: String,
    pub target_path: Option<String>,
    pub tmdb_id: Option<i64>,
    pub media_type: Option<String>,
    pub season: Option<i64>,
    pub episode: Option<i64>,
    pub status: String,
    pub error_msg: Option<String>,
}

fn map_downloader_row(
    r: &sqlx::sqlite::SqliteRow,
    cipher: &MasterCipher,
) -> AppResult<DownloaderRecord> {
    let password_enc: Option<String> = r.get("password_enc");
    let password = match password_enc {
        Some(ref enc) if !enc.is_empty() => Some(cipher.decrypt_str(enc)?),
        _ => None,
    };

    Ok(DownloaderRecord {
        id: r.get("id"),
        name: r.get("name"),
        kind: r.get("kind"),
        rpc_url: r.get("rpc_url"),
        username: r.get("username"),
        password,
        default_download_dir: r.get("default_download_dir"),
        managed_label: r.get("managed_label"),
        is_default: r.get::<i64, _>("is_default") != 0,
        enabled: r.get::<i64, _>("enabled") != 0,
        created_at: r.get("created_at"),
        updated_at: r.get("updated_at"),
    })
}

fn map_download_task_row(r: &sqlx::sqlite::SqliteRow) -> DownloadTask {
    DownloadTask {
        id: r.get("id"),
        downloader_id: r.get("downloader_id"),
        info_hash: r.get("info_hash"),
        site_id: r.get("site_id"),
        site_torrent_id: r.get("site_torrent_id"),
        tmdb_id: r.get("tmdb_id"),
        media_type: r.get("media_type"),
        subscription_id: r.get("subscription_id"),
        title: r.get("title"),
        save_path: r.get("save_path"),
        total_size_bytes: r.get("total_size_bytes"),
        source: r.get("source"),
        status: r.get("status"),
        error_msg: r.get("error_msg"),
        created_at: r.get("created_at"),
        completed_at: r.get("completed_at"),
    }
}

fn map_media_transfer_row(r: &sqlx::sqlite::SqliteRow) -> MediaTransfer {
    MediaTransfer {
        id: r.get("id"),
        download_task_id: r.get("download_task_id"),
        source_path: r.get("source_path"),
        target_path: r.get("target_path"),
        tmdb_id: r.get("tmdb_id"),
        media_type: r.get("media_type"),
        season: r.get("season"),
        episode: r.get("episode"),
        status: r.get("status"),
        error_msg: r.get("error_msg"),
        created_at: r.get("created_at"),
    }
}

fn map_sqlite_unique_err(err: sqlx::Error, entity: &str) -> AppError {
    if let sqlx::Error::Database(ref db_err) = err
        && db_err.message().contains("UNIQUE")
    {
        return AppError::Conflict(format!("{entity} already exists"));
    }
    AppError::Database(err)
}

impl Database {
    // ---- Downloaders CRUD ----

    pub async fn list_downloaders(&self, cipher: &MasterCipher) -> AppResult<Vec<DownloaderRecord>> {
        let rows = sqlx::query(
            "SELECT id, name, kind, rpc_url, username, password_enc, default_download_dir,
                    managed_label, is_default, enabled, created_at, updated_at
             FROM downloaders
             ORDER BY is_default DESC, id ASC",
        )
        .fetch_all(self.pool())
        .await?;

        rows.iter().map(|r| map_downloader_row(r, cipher)).collect()
    }

    pub async fn list_enabled_downloaders(
        &self,
        cipher: &MasterCipher,
    ) -> AppResult<Vec<DownloaderRecord>> {
        let rows = sqlx::query(
            "SELECT id, name, kind, rpc_url, username, password_enc, default_download_dir,
                    managed_label, is_default, enabled, created_at, updated_at
             FROM downloaders
             WHERE enabled = 1
             ORDER BY is_default DESC, id ASC",
        )
        .fetch_all(self.pool())
        .await?;

        rows.iter().map(|r| map_downloader_row(r, cipher)).collect()
    }

    pub async fn get_downloader(
        &self,
        id: i64,
        cipher: &MasterCipher,
    ) -> AppResult<Option<DownloaderRecord>> {
        let row = sqlx::query(
            "SELECT id, name, kind, rpc_url, username, password_enc, default_download_dir,
                    managed_label, is_default, enabled, created_at, updated_at
             FROM downloaders
             WHERE id = ?1",
        )
        .bind(id)
        .fetch_optional(self.pool())
        .await?;

        row.as_ref().map(|r| map_downloader_row(r, cipher)).transpose()
    }

    pub async fn get_default_downloader(
        &self,
        cipher: &MasterCipher,
    ) -> AppResult<Option<DownloaderRecord>> {
        let row = sqlx::query(
            "SELECT id, name, kind, rpc_url, username, password_enc, default_download_dir,
                    managed_label, is_default, enabled, created_at, updated_at
             FROM downloaders
             WHERE enabled = 1
             ORDER BY is_default DESC, id ASC
             LIMIT 1",
        )
        .fetch_optional(self.pool())
        .await?;

        row.as_ref().map(|r| map_downloader_row(r, cipher)).transpose()
    }

    pub async fn create_downloader(
        &self,
        input: &CreateDownloaderInput,
        cipher: &MasterCipher,
    ) -> AppResult<DownloaderRecord> {
        let existing_count: i64 = sqlx::query_scalar("SELECT COUNT(1) FROM downloaders")
            .fetch_one(self.pool())
            .await?;

        let make_default = input.is_default || existing_count == 0;
        let password_enc = match input.password.as_deref() {
            Some(pw) if !pw.is_empty() => Some(cipher.encrypt_str(pw)?),
            _ => None,
        };

        let mut tx = self.pool().begin().await?;

        if make_default {
            sqlx::query("UPDATE downloaders SET is_default = 0 WHERE is_default != 0")
                .execute(&mut *tx)
                .await?;
        }

        let res = sqlx::query(
            "INSERT INTO downloaders (
                name, kind, rpc_url, username, password_enc, default_download_dir,
                managed_label, is_default, enabled
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        )
        .bind(input.name.trim())
        .bind(input.kind.trim())
        .bind(input.rpc_url.trim())
        .bind(input.username.as_deref().map(str::trim).filter(|s| !s.is_empty()))
        .bind(password_enc)
        .bind(input.default_download_dir.trim())
        .bind(input.managed_label.trim())
        .bind(if make_default { 1_i64 } else { 0_i64 })
        .bind(if input.enabled { 1_i64 } else { 0_i64 })
        .execute(&mut *tx)
        .await
        .map_err(|e| map_sqlite_unique_err(e, "downloader"))?;

        let id = res.last_insert_rowid();
        tx.commit().await?;

        self.get_downloader(id, cipher)
            .await?
            .ok_or_else(|| AppError::Internal(anyhow::anyhow!("inserted downloader missing")))
    }

    pub async fn update_downloader(
        &self,
        id: i64,
        patch: &UpdateDownloaderPatch,
        cipher: &MasterCipher,
    ) -> AppResult<Option<DownloaderRecord>> {
        let Some(existing) = self.get_downloader(id, cipher).await? else {
            return Ok(None);
        };

        let name = patch
            .name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(&existing.name)
            .to_string();
        let kind = patch
            .kind
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(&existing.kind)
            .to_string();
        let rpc_url = patch
            .rpc_url
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(&existing.rpc_url)
            .to_string();
        let username = match patch.username {
            Some(ref u) if u.trim().is_empty() => None,
            Some(ref u) => Some(u.trim().to_string()),
            None => existing.username.clone(),
        };
        let password_enc = match patch.password {
            Some(ref p) if p.is_empty() => None,
            Some(ref p) => Some(cipher.encrypt_str(p)?),
            None => match existing.password {
                Some(ref existing_pw) => Some(cipher.encrypt_str(existing_pw)?),
                None => None,
            },
        };
        let default_download_dir = patch
            .default_download_dir
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(&existing.default_download_dir)
            .to_string();
        let managed_label = patch
            .managed_label
            .as_deref()
            .map(str::trim)
            .unwrap_or(&existing.managed_label)
            .to_string();
        let is_default = patch.is_default.unwrap_or(existing.is_default);
        let enabled = patch.enabled.unwrap_or(existing.enabled);

        let mut tx = self.pool().begin().await?;
        if is_default {
            sqlx::query("UPDATE downloaders SET is_default = 0 WHERE id != ?1")
                .bind(id)
                .execute(&mut *tx)
                .await?;
        }

        sqlx::query(
            "UPDATE downloaders
             SET name = ?1,
                 kind = ?2,
                 rpc_url = ?3,
                 username = ?4,
                 password_enc = ?5,
                 default_download_dir = ?6,
                 managed_label = ?7,
                 is_default = ?8,
                 enabled = ?9,
                 updated_at = strftime('%Y-%m-%dT%H:%M:%SZ', 'now')
             WHERE id = ?10",
        )
        .bind(name)
        .bind(kind)
        .bind(rpc_url)
        .bind(username)
        .bind(password_enc)
        .bind(default_download_dir)
        .bind(managed_label)
        .bind(if is_default { 1_i64 } else { 0_i64 })
        .bind(if enabled { 1_i64 } else { 0_i64 })
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(|e| map_sqlite_unique_err(e, "downloader"))?;

        tx.commit().await?;
        self.get_downloader(id, cipher).await
    }

    pub async fn delete_downloader(&self, id: i64) -> AppResult<bool> {
        let res = sqlx::query("DELETE FROM downloaders WHERE id = ?1")
            .bind(id)
            .execute(self.pool())
            .await?;
        Ok(res.rows_affected() > 0)
    }

    // ---- Download Tasks CRUD ----

    pub async fn upsert_download_task(
        &self,
        input: &UpsertDownloadTaskInput,
    ) -> AppResult<DownloadTask> {
        let hash = input.info_hash.trim().to_ascii_lowercase();
        let completed_at = if matches!(input.status.as_str(), "completed" | "organized") {
            Some(chrono::Utc::now().to_rfc3339())
        } else {
            None
        };

        sqlx::query(
            "INSERT INTO download_tasks (
                downloader_id, info_hash, site_id, site_torrent_id, tmdb_id, media_type,
                subscription_id, title, save_path, total_size_bytes, source, status, error_msg, completed_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)
             ON CONFLICT(downloader_id, info_hash) DO UPDATE SET
                site_id = COALESCE(excluded.site_id, download_tasks.site_id),
                site_torrent_id = COALESCE(excluded.site_torrent_id, download_tasks.site_torrent_id),
                tmdb_id = COALESCE(excluded.tmdb_id, download_tasks.tmdb_id),
                media_type = COALESCE(excluded.media_type, download_tasks.media_type),
                subscription_id = COALESCE(excluded.subscription_id, download_tasks.subscription_id),
                title = CASE WHEN excluded.title != '' THEN excluded.title ELSE download_tasks.title END,
                save_path = CASE WHEN excluded.save_path != '' THEN excluded.save_path ELSE download_tasks.save_path END,
                total_size_bytes = CASE WHEN excluded.total_size_bytes > 0 THEN excluded.total_size_bytes ELSE download_tasks.total_size_bytes END,
                status = excluded.status,
                error_msg = excluded.error_msg,
                completed_at = COALESCE(download_tasks.completed_at, excluded.completed_at)",
        )
        .bind(input.downloader_id)
        .bind(&hash)
        .bind(input.site_id)
        .bind(input.site_torrent_id.as_deref())
        .bind(input.tmdb_id)
        .bind(input.media_type.as_deref())
        .bind(input.subscription_id)
        .bind(input.title.trim())
        .bind(input.save_path.trim())
        .bind(input.total_size_bytes)
        .bind(input.source.as_str())
        .bind(input.status.as_str())
        .bind(input.error_msg.as_deref())
        .bind(completed_at)
        .execute(self.pool())
        .await?;

        self.get_download_task_by_hash(input.downloader_id, &hash)
            .await?
            .ok_or_else(|| AppError::Internal(anyhow::anyhow!("upserted download_task missing")))
    }

    pub async fn list_download_tasks(&self, limit: i64) -> AppResult<Vec<DownloadTask>> {
        let rows = sqlx::query(
            "SELECT id, downloader_id, info_hash, site_id, site_torrent_id, tmdb_id, media_type,
                    subscription_id, title, save_path, total_size_bytes, source, status, error_msg,
                    created_at, completed_at
             FROM download_tasks
             ORDER BY id DESC
             LIMIT ?1",
        )
        .bind(limit)
        .fetch_all(self.pool())
        .await?;

        Ok(rows.iter().map(map_download_task_row).collect())
    }

    pub async fn get_download_task(&self, id: i64) -> AppResult<Option<DownloadTask>> {
        let row = sqlx::query(
            "SELECT id, downloader_id, info_hash, site_id, site_torrent_id, tmdb_id, media_type,
                    subscription_id, title, save_path, total_size_bytes, source, status, error_msg,
                    created_at, completed_at
             FROM download_tasks
             WHERE id = ?1",
        )
        .bind(id)
        .fetch_optional(self.pool())
        .await?;

        Ok(row.as_ref().map(map_download_task_row))
    }

    pub async fn get_download_task_by_hash(
        &self,
        downloader_id: i64,
        info_hash: &str,
    ) -> AppResult<Option<DownloadTask>> {
        let hash = info_hash.trim().to_ascii_lowercase();
        let row = sqlx::query(
            "SELECT id, downloader_id, info_hash, site_id, site_torrent_id, tmdb_id, media_type,
                    subscription_id, title, save_path, total_size_bytes, source, status, error_msg,
                    created_at, completed_at
             FROM download_tasks
             WHERE downloader_id = ?1 AND info_hash = ?2",
        )
        .bind(downloader_id)
        .bind(hash)
        .fetch_optional(self.pool())
        .await?;

        Ok(row.as_ref().map(map_download_task_row))
    }

    pub async fn update_download_task_status(
        &self,
        id: i64,
        status: &str,
        error_msg: Option<&str>,
        mark_completed: bool,
    ) -> AppResult<bool> {
        let res = if mark_completed {
            sqlx::query(
                "UPDATE download_tasks
                 SET status = ?1,
                     error_msg = ?2,
                     completed_at = COALESCE(completed_at, strftime('%Y-%m-%dT%H:%M:%SZ', 'now'))
                 WHERE id = ?3",
            )
            .bind(status)
            .bind(error_msg)
            .bind(id)
            .execute(self.pool())
            .await?
        } else {
            sqlx::query(
                "UPDATE download_tasks
                 SET status = ?1,
                     error_msg = ?2
                 WHERE id = ?3",
            )
            .bind(status)
            .bind(error_msg)
            .bind(id)
            .execute(self.pool())
            .await?
        };
        Ok(res.rows_affected() > 0)
    }

    pub async fn update_download_task_metadata(
        &self,
        id: i64,
        save_path: &str,
        total_size_bytes: i64,
    ) -> AppResult<()> {
        sqlx::query(
            "UPDATE download_tasks
             SET save_path = CASE WHEN ?1 != '' THEN ?1 ELSE save_path END,
                 total_size_bytes = CASE WHEN ?2 > 0 THEN ?2 ELSE total_size_bytes END
             WHERE id = ?3",
        )
        .bind(save_path)
        .bind(total_size_bytes)
        .bind(id)
        .execute(self.pool())
        .await?;
        Ok(())
    }

    /// List tasks currently awaiting download completion (`queued` or `downloading`)
    /// for a given downloader instance so the poller can detect torrents removed externally.
    pub async fn list_active_download_tasks_for_downloader(
        &self,
        downloader_id: i64,
    ) -> AppResult<Vec<DownloadTask>> {
        let rows = sqlx::query(
            "SELECT id, downloader_id, info_hash, site_id, site_torrent_id, tmdb_id, media_type,
                    subscription_id, title, save_path, total_size_bytes, source, status, error_msg,
                    created_at, completed_at
             FROM download_tasks
             WHERE downloader_id = ?1 AND status IN ('queued', 'downloading')
             ORDER BY id ASC",
        )
        .bind(downloader_id)
        .fetch_all(self.pool())
        .await?;

        Ok(rows.iter().map(map_download_task_row).collect())
    }

    /// Atomically mark a still-active (`queued`/`downloading`) task as `failed` when its torrent
    /// is no longer present in the downloader, and reset any linked downloading subscription
    /// episodes back to `missing` so subscriptions can re-match cleanly.
    pub async fn mark_download_task_removed_if_active(
        &self,
        id: i64,
        error_msg: &str,
    ) -> AppResult<bool> {
        let mut tx = self.pool().begin().await?;

        let res = sqlx::query(
            "UPDATE download_tasks
             SET status = 'failed',
                 error_msg = ?1
             WHERE id = ?2 AND status IN ('queued', 'downloading')",
        )
        .bind(error_msg)
        .bind(id)
        .execute(&mut *tx)
        .await?;

        let updated = res.rows_affected() > 0;
        if updated {
            sqlx::query(
                "UPDATE subscription_episodes
                 SET status = 'missing',
                     download_task_id = NULL
                 WHERE download_task_id = ?1 AND status = 'downloading'",
            )
            .bind(id)
            .execute(&mut *tx)
            .await?;
        }

        tx.commit().await?;
        Ok(updated)
    }

    /// Delete a download task record and detach any referencing subscription episodes
    /// (resetting `downloading` episodes back to `missing` while preserving `organized`/`in_emby`).
    pub async fn delete_download_task(&self, id: i64) -> AppResult<bool> {
        let mut tx = self.pool().begin().await?;

        sqlx::query(
            "UPDATE subscription_episodes
             SET status = CASE WHEN status = 'downloading' THEN 'missing' ELSE status END,
                 download_task_id = NULL
             WHERE download_task_id = ?1",
        )
        .bind(id)
        .execute(&mut *tx)
        .await?;

        let res = sqlx::query("DELETE FROM download_tasks WHERE id = ?1")
            .bind(id)
            .execute(&mut *tx)
            .await?;

        tx.commit().await?;
        Ok(res.rows_affected() > 0)
    }

    // ---- Torrent File Fingerprints (V1.5 cross-seeding hook) ----

    pub async fn replace_torrent_fingerprints(
        &self,
        download_task_id: i64,
        info_hash: &str,
        files: &[TorrentFileInfo],
    ) -> AppResult<usize> {
        let hash = info_hash.trim().to_ascii_lowercase();
        let mut tx = self.pool().begin().await?;

        sqlx::query("DELETE FROM torrent_file_fingerprints WHERE download_task_id = ?1")
            .bind(download_task_id)
            .execute(&mut *tx)
            .await?;

        for f in files {
            sqlx::query(
                "INSERT INTO torrent_file_fingerprints (
                    download_task_id, info_hash, relative_path, file_size_bytes
                 ) VALUES (?1, ?2, ?3, ?4)",
            )
            .bind(download_task_id)
            .bind(&hash)
            .bind(&f.relative_path)
            .bind(f.length as i64)
            .execute(&mut *tx)
            .await?;
        }

        tx.commit().await?;
        Ok(files.len())
    }

    pub async fn list_fingerprints_for_task(
        &self,
        download_task_id: i64,
    ) -> AppResult<Vec<TorrentFileFingerprint>> {
        let rows = sqlx::query(
            "SELECT id, download_task_id, info_hash, relative_path, file_size_bytes
             FROM torrent_file_fingerprints
             WHERE download_task_id = ?1
             ORDER BY id ASC",
        )
        .bind(download_task_id)
        .fetch_all(self.pool())
        .await?;

        Ok(rows
            .into_iter()
            .map(|r| TorrentFileFingerprint {
                id: r.get("id"),
                download_task_id: r.get("download_task_id"),
                info_hash: r.get("info_hash"),
                relative_path: r.get("relative_path"),
                file_size_bytes: r.get("file_size_bytes"),
            })
            .collect())
    }

    pub async fn find_fingerprints_by_size(
        &self,
        file_size_bytes: i64,
    ) -> AppResult<Vec<TorrentFileFingerprint>> {
        let rows = sqlx::query(
            "SELECT id, download_task_id, info_hash, relative_path, file_size_bytes
             FROM torrent_file_fingerprints
             WHERE file_size_bytes = ?1
             ORDER BY id DESC",
        )
        .bind(file_size_bytes)
        .fetch_all(self.pool())
        .await?;

        Ok(rows
            .into_iter()
            .map(|r| TorrentFileFingerprint {
                id: r.get("id"),
                download_task_id: r.get("download_task_id"),
                info_hash: r.get("info_hash"),
                relative_path: r.get("relative_path"),
                file_size_bytes: r.get("file_size_bytes"),
            })
            .collect())
    }

    // ---- Media Transfers & Manual Pending Queue ----

    pub async fn create_media_transfer(
        &self,
        input: &CreateMediaTransferInput,
    ) -> AppResult<MediaTransfer> {
        let res = sqlx::query(
            "INSERT INTO media_transfers (
                download_task_id, source_path, target_path, tmdb_id, media_type,
                season, episode, status, error_msg
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        )
        .bind(input.download_task_id)
        .bind(input.source_path.as_str())
        .bind(input.target_path.as_deref())
        .bind(input.tmdb_id)
        .bind(input.media_type.as_deref())
        .bind(input.season)
        .bind(input.episode)
        .bind(input.status.as_str())
        .bind(input.error_msg.as_deref())
        .execute(self.pool())
        .await?;

        let id = res.last_insert_rowid();
        self.get_media_transfer(id)
            .await?
            .ok_or_else(|| AppError::Internal(anyhow::anyhow!("inserted media_transfer missing")))
    }

    pub async fn get_media_transfer(&self, id: i64) -> AppResult<Option<MediaTransfer>> {
        let row = sqlx::query(
            "SELECT id, download_task_id, source_path, target_path, tmdb_id, media_type,
                    season, episode, status, error_msg, created_at
             FROM media_transfers
             WHERE id = ?1",
        )
        .bind(id)
        .fetch_optional(self.pool())
        .await?;

        Ok(row.as_ref().map(map_media_transfer_row))
    }

    pub async fn find_transfer_by_source(
        &self,
        source_path: &str,
    ) -> AppResult<Option<MediaTransfer>> {
        let row = sqlx::query(
            "SELECT id, download_task_id, source_path, target_path, tmdb_id, media_type,
                    season, episode, status, error_msg, created_at
             FROM media_transfers
             WHERE source_path = ?1
             ORDER BY id DESC
             LIMIT 1",
        )
        .bind(source_path)
        .fetch_optional(self.pool())
        .await?;

        Ok(row.as_ref().map(map_media_transfer_row))
    }

    pub async fn list_media_transfers(
        &self,
        status: Option<&str>,
        limit: i64,
    ) -> AppResult<Vec<MediaTransfer>> {
        let rows = if let Some(st) = status {
            sqlx::query(
                "SELECT id, download_task_id, source_path, target_path, tmdb_id, media_type,
                        season, episode, status, error_msg, created_at
                 FROM media_transfers
                 WHERE status = ?1
                 ORDER BY id DESC
                 LIMIT ?2",
            )
            .bind(st)
            .bind(limit)
            .fetch_all(self.pool())
            .await?
        } else {
            sqlx::query(
                "SELECT id, download_task_id, source_path, target_path, tmdb_id, media_type,
                        season, episode, status, error_msg, created_at
                 FROM media_transfers
                 ORDER BY id DESC
                 LIMIT ?1",
            )
            .bind(limit)
            .fetch_all(self.pool())
            .await?
        };

        Ok(rows.iter().map(map_media_transfer_row).collect())
    }

    pub async fn list_pending_transfers(&self, limit: i64) -> AppResult<Vec<MediaTransfer>> {
        self.list_media_transfers(Some("manual_pending"), limit)
            .await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn update_media_transfer(
        &self,
        id: i64,
        target_path: Option<&str>,
        tmdb_id: Option<i64>,
        media_type: Option<&str>,
        season: Option<i64>,
        episode: Option<i64>,
        status: &str,
        error_msg: Option<&str>,
    ) -> AppResult<Option<MediaTransfer>> {
        let res = sqlx::query(
            "UPDATE media_transfers
             SET target_path = ?1,
                 tmdb_id = ?2,
                 media_type = ?3,
                 season = ?4,
                 episode = ?5,
                 status = ?6,
                 error_msg = ?7
             WHERE id = ?8",
        )
        .bind(target_path)
        .bind(tmdb_id)
        .bind(media_type)
        .bind(season)
        .bind(episode)
        .bind(status)
        .bind(error_msg)
        .bind(id)
        .execute(self.pool())
        .await?;

        if res.rows_affected() == 0 {
            return Ok(None);
        }
        self.get_media_transfer(id).await
    }

    pub async fn count_pending_transfers_for_task(&self, download_task_id: i64) -> AppResult<i64> {
        let count: i64 = sqlx::query_scalar(
            "SELECT COUNT(1) FROM media_transfers WHERE download_task_id = ?1 AND status != 'linked'",
        )
        .bind(download_task_id)
        .fetch_one(self.pool())
        .await?;
        Ok(count)
    }

    pub async fn has_active_task_for_subscription(&self, subscription_id: i64) -> AppResult<bool> {
        let count: i64 = sqlx::query_scalar(
            "SELECT COUNT(1) FROM download_tasks
             WHERE subscription_id = ?1
               AND status IN ('queued', 'downloading', 'completed', 'organized')",
        )
        .bind(subscription_id)
        .fetch_one(self.pool())
        .await?;
        Ok(count > 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn downloaders_tasks_fingerprints_and_transfers_roundtrip() {
        let tmp = tempfile::tempdir().unwrap();
        let db = Database::connect(&tmp.path().join("test.db")).await.unwrap();
        let cipher = MasterCipher::from_secret("test-secret");

        // Verify drop migration removed obsolete `watch_dir_prefix` column
        let dl_cols: Vec<String> = sqlx::query_scalar("SELECT name FROM pragma_table_info('downloaders')")
            .fetch_all(db.pool())
            .await
            .unwrap();
        assert!(
            !dl_cols.iter().any(|c| c == "watch_dir_prefix"),
            "expected watch_dir_prefix column to be dropped, found: {dl_cols:?}"
        );

        let dl = db
            .create_downloader(
                &CreateDownloaderInput {
                    name: "Primary TR".to_string(),
                    kind: "transmission".to_string(),
                    rpc_url: "http://127.0.0.1:9091/transmission/rpc".to_string(),
                    username: Some("tr".to_string()),
                    password: Some("super-secret-pw".to_string()),
                    default_download_dir: "/data/downloads".to_string(),
                    managed_label: "kine".to_string(),
                    is_default: false, // auto-defaulted since first
                    enabled: true,
                },
                &cipher,
            )
            .await
            .unwrap();
        assert!(dl.is_default);
        assert_eq!(dl.password.as_deref(), Some("super-secret-pw"));
        assert!(dl.to_view().has_password);

        // Verify password is encrypted at rest in SQLite
        let raw_enc: String = sqlx::query_scalar("SELECT password_enc FROM downloaders WHERE id = ?1")
            .bind(dl.id)
            .fetch_one(db.pool())
            .await
            .unwrap();
        assert!(raw_enc.starts_with("v1:"));
        assert!(!raw_enc.contains("super-secret-pw"));

        let task = db
            .upsert_download_task(&UpsertDownloadTaskInput {
                downloader_id: dl.id,
                info_hash: "AABBCCDD".to_string(),
                site_id: None,
                site_torrent_id: Some("99".to_string()),
                tmdb_id: Some(27205),
                media_type: Some("movie".to_string()),
                subscription_id: None,
                title: "Inception.2010".to_string(),
                save_path: "/data/downloads".to_string(),
                total_size_bytes: 12_345,
                source: "app".to_string(),
                status: "downloading".to_string(),
                error_msg: None,
            })
            .await
            .unwrap();
        assert_eq!(task.info_hash, "aabbccdd");

        let fp_count = db
            .replace_torrent_fingerprints(
                task.id,
                &task.info_hash,
                &[TorrentFileInfo {
                    relative_path: "Inception.2010.mkv".to_string(),
                    length: 12_345,
                }],
            )
            .await
            .unwrap();
        assert_eq!(fp_count, 1);
        assert_eq!(db.find_fingerprints_by_size(12_345).await.unwrap().len(), 1);

        let transfer = db
            .create_media_transfer(&CreateMediaTransferInput {
                download_task_id: Some(task.id),
                source_path: "/data/downloads/Inception.2010.mkv".to_string(),
                target_path: None,
                tmdb_id: None,
                media_type: None,
                season: None,
                episode: None,
                status: "manual_pending".to_string(),
                error_msg: Some("low confidence".to_string()),
            })
            .await
            .unwrap();
        assert_eq!(db.list_pending_transfers(20).await.unwrap().len(), 1);

        let resolved = db
            .update_media_transfer(
                transfer.id,
                Some("/data/media/Movies/Inception (2010) [tmdbid=27205]/Inception (2010).mkv"),
                Some(27205),
                Some("movie"),
                None,
                None,
                "linked",
                None,
            )
            .await
            .unwrap()
            .unwrap();
        assert_eq!(resolved.status, "linked");
        assert!(db.list_pending_transfers(20).await.unwrap().is_empty());
    }
}
