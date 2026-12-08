use std::collections::HashSet;
use std::path::Path;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::error::AppResult;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MediaType {
    Movie,
    Tv,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum PromoType {
    #[default]
    None,
    Half,
    Free,
    TwoXFree,
    TwoX,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SearchQuery {
    pub keyword: Option<String>,
    pub imdb_id: Option<String>,
    pub media_type: Option<MediaType>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TorrentItem {
    pub site_id: i64,
    pub site_code: String,
    pub site_torrent_id: String,
    pub info_hash: Option<String>,
    pub title: String,
    pub subtitle: String,
    pub imdb_id: Option<String>,
    pub size_bytes: u64,
    pub seeders: u32,
    pub leechers: u32,
    pub promo: PromoType,
    pub has_hr: bool,
    pub download_url: String,
    pub details_url: Option<String>,
    pub published_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ParsedMedia {
    pub title: String,
    pub original_title: Option<String>,
    pub year: Option<u16>,
    pub media_type: Option<MediaType>,
    pub season: Option<u32>,
    /// Optional inclusive end season for multi-season packs (e.g. `S01-S03` -> `season=1, season_end=Some(3)`).
    #[serde(default)]
    pub season_end: Option<u32>,
    pub episodes: Vec<u32>,
    pub resolution: Option<String>,
    pub source: Option<String>,
    pub video_codec: Option<String>,
    pub hdr: Option<String>,
    pub audio: Option<String>,
    pub release_group: Option<String>,
    pub has_chinese_sub: bool,
}

impl ParsedMedia {
    /// Returns the inclusive season range `(start, end)` when `season` is known.
    pub fn season_range(&self) -> Option<(u32, u32)> {
        let start = self.season?;
        let end = self.season_end.unwrap_or(start).max(start);
        Some((start, end))
    }

    /// Returns true if this torrent spans multiple seasons (e.g. `S01-S03`).
    pub fn is_multi_season(&self) -> bool {
        self.season_range().is_some_and(|(start, end)| end > start)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SiteUserStats {
    pub uploaded_bytes: u64,
    pub downloaded_bytes: u64,
    pub ratio: f64,
    pub bonus: f64,
    pub seeding_count: u32,
    pub seeding_bytes: u64,
    pub hr_active_count: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SiteHealth {
    pub ok: bool,
    pub message: String,
    pub latency_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AddTorrentRequest {
    pub torrent_bytes: Vec<u8>,
    pub download_dir: Option<String>,
    pub labels: Vec<String>,
    pub paused: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum TorrentState {
    Stopped,
    Checking,
    Queued,
    Downloading,
    Seeding,
    #[default]
    Unknown,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DownloaderTorrent {
    pub info_hash: String,
    pub name: String,
    pub download_dir: String,
    pub labels: Vec<String>,
    pub percent_done: f64,
    pub total_size: u64,
    pub is_finished: bool,
    #[serde(default)]
    pub local_error: Option<String>,
    #[serde(default)]
    pub state: TorrentState,
    #[serde(default)]
    pub rate_download: u64,
    #[serde(default)]
    pub rate_upload: u64,
    #[serde(default)]
    pub eta_secs: Option<i64>,
    #[serde(default)]
    pub upload_ratio: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TorrentFileInfo {
    pub relative_path: String,
    pub length: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SystemEvent {
    pub id: i64,
    pub level: String,
    pub category: String,
    pub title: String,
    pub message: String,
    pub payload_json: Option<String>,
    pub acknowledged: bool,
    pub created_at: String,
}

#[async_trait]
pub trait Indexer: Send + Sync {
    fn site_id(&self) -> i64;
    fn site_code(&self) -> &str;
    async fn search(&self, query: &SearchQuery) -> AppResult<Vec<TorrentItem>>;
    async fn fetch_rss(&self) -> AppResult<Vec<TorrentItem>>;
    async fn fetch_torrent_bytes(&self, item: &TorrentItem) -> AppResult<Vec<u8>>;
    async fn fetch_user_stats(&self) -> AppResult<SiteUserStats>;
    async fn check_health(&self) -> AppResult<SiteHealth>;
}

#[async_trait]
pub trait Downloader: Send + Sync {
    fn id(&self) -> i64;
    async fn default_download_dir(&self) -> AppResult<String>;
    async fn add_torrent(&self, req: AddTorrentRequest) -> AppResult<String>;
    async fn list_torrents(&self) -> AppResult<Vec<DownloaderTorrent>>;
    async fn get_torrent_files(&self, hash: &str) -> AppResult<Vec<TorrentFileInfo>>;
    async fn pause_torrent(&self, hash: &str) -> AppResult<()>;
    async fn resume_torrent(&self, hash: &str) -> AppResult<()>;
    async fn remove_torrent(&self, hash: &str, delete_local_data: bool) -> AppResult<()>;
}

#[async_trait]
pub trait MediaServer: Send + Sync {
    async fn has_movie(&self, tmdb_id: i64) -> AppResult<bool>;
    async fn existing_episodes(&self, tmdb_id: i64) -> AppResult<HashSet<(u32, u32)>>;
    async fn refresh_path(&self, path: &Path) -> AppResult<()>;
}

#[async_trait]
pub trait Notifier: Send + Sync {
    async fn notify(&self, event: &SystemEvent) -> AppResult<()>;
}

#[async_trait]
pub trait LlmFallbackParser: Send + Sync {
    async fn parse(&self, raw_title: &str) -> AppResult<ParsedMedia>;
}
