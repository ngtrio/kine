//! Repository for `rss_torrents` (with FTS5 full-text index) and `search_cache`.

use std::collections::HashSet;

use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use sqlx::Row;
use sqlx::sqlite::SqliteRow;

use crate::domain::{MediaType, ParsedMedia, PromoType, TorrentItem};
use crate::error::{AppError, AppResult};
use crate::parser::parse_torrent;

use super::Database;

pub const DEFAULT_RSS_RETENTION_DAYS: i64 = 30;
pub const DEFAULT_SEARCH_CACHE_TTL_SECS: i64 = 15 * 60;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RssTorrentRow {
    pub id: i64,
    pub site_id: i64,
    pub site_code: String,
    pub site_torrent_id: String,
    pub info_hash: Option<String>,
    pub title: String,
    pub subtitle: String,
    pub imdb_id: Option<String>,
    pub tmdb_id: Option<i64>,
    pub media_type: Option<MediaType>,
    pub parsed: Option<ParsedMedia>,
    pub size_bytes: u64,
    pub seeders: u32,
    pub leechers: u32,
    pub promo: PromoType,
    pub has_hr: bool,
    pub download_url: String,
    pub details_url: Option<String>,
    pub published_at: Option<String>,
    pub fetched_at: String,
}

impl RssTorrentRow {
    pub fn to_torrent_item(&self) -> TorrentItem {
        let published_at = self
            .published_at
            .as_deref()
            .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
            .map(|dt| dt.with_timezone(&Utc));

        TorrentItem {
            site_id: self.site_id,
            site_code: self.site_code.clone(),
            site_torrent_id: self.site_torrent_id.clone(),
            info_hash: self.info_hash.clone(),
            title: self.title.clone(),
            subtitle: self.subtitle.clone(),
            imdb_id: self.imdb_id.clone(),
            size_bytes: self.size_bytes,
            seeders: self.seeders,
            leechers: self.leechers,
            promo: self.promo,
            has_hr: self.has_hr,
            download_url: self.download_url.clone(),
            details_url: self.details_url.clone(),
            published_at,
        }
    }
}

impl Database {
    /// Insert or update a single RSS torrent item (triggers keep `rss_torrents_fts` in sync).
    pub async fn upsert_rss_torrent(
        &self,
        item: &TorrentItem,
        parsed: Option<&ParsedMedia>,
        tmdb_id: Option<i64>,
    ) -> AppResult<i64> {
        let owned_parsed;
        let parsed_ref = match parsed {
            Some(p) => p,
            None => {
                owned_parsed = parse_torrent(&item.title, &item.subtitle);
                &owned_parsed
            }
        };

        let parsed_json = serde_json::to_string(parsed_ref)
            .map_err(|e| AppError::Internal(anyhow::anyhow!("serialize parsed_json: {e}")))?;
        let media_type_str = parsed_ref.media_type.map(media_type_to_str);
        let promo_str = promo_to_str(item.promo);
        let published_str = item
            .published_at
            .map(|dt| dt.format("%Y-%m-%dT%H:%M:%SZ").to_string());

        let row_id: i64 = sqlx::query_scalar(
            "INSERT INTO rss_torrents (
                site_id, site_torrent_id, info_hash, title, subtitle,
                imdb_id, tmdb_id, media_type, parsed_json,
                size_bytes, seeders, leechers, promo, has_hr,
                download_url, details_url, published_at, fetched_at
             ) VALUES (
                ?1, ?2, ?3, ?4, ?5,
                ?6, ?7, ?8, ?9,
                ?10, ?11, ?12, ?13, ?14,
                ?15, ?16, ?17, strftime('%Y-%m-%dT%H:%M:%SZ', 'now')
             )
             ON CONFLICT(site_id, site_torrent_id) DO UPDATE SET
                info_hash = COALESCE(excluded.info_hash, rss_torrents.info_hash),
                title = excluded.title,
                subtitle = excluded.subtitle,
                imdb_id = COALESCE(excluded.imdb_id, rss_torrents.imdb_id),
                tmdb_id = COALESCE(excluded.tmdb_id, rss_torrents.tmdb_id),
                media_type = COALESCE(excluded.media_type, rss_torrents.media_type),
                parsed_json = excluded.parsed_json,
                size_bytes = CASE WHEN excluded.size_bytes > 0 THEN excluded.size_bytes ELSE rss_torrents.size_bytes END,
                seeders = excluded.seeders,
                leechers = excluded.leechers,
                promo = excluded.promo,
                has_hr = excluded.has_hr,
                download_url = excluded.download_url,
                details_url = COALESCE(excluded.details_url, rss_torrents.details_url),
                published_at = COALESCE(excluded.published_at, rss_torrents.published_at),
                fetched_at = excluded.fetched_at
             RETURNING id",
        )
        .bind(item.site_id)
        .bind(&item.site_torrent_id)
        .bind(&item.info_hash)
        .bind(&item.title)
        .bind(&item.subtitle)
        .bind(&item.imdb_id)
        .bind(tmdb_id)
        .bind(media_type_str)
        .bind(parsed_json)
        .bind(item.size_bytes as i64)
        .bind(i64::from(item.seeders))
        .bind(i64::from(item.leechers))
        .bind(promo_str)
        .bind(if item.has_hr { 1_i64 } else { 0_i64 })
        .bind(&item.download_url)
        .bind(&item.details_url)
        .bind(published_str)
        .fetch_one(self.pool())
        .await?;

        Ok(row_id)
    }

    /// Batch-upsert RSS torrent items in a single SQLite transaction, parsing each title/subtitle.
    pub async fn upsert_rss_batch(&self, items: &[TorrentItem]) -> AppResult<usize> {
        if items.is_empty() {
            return Ok(0);
        }

        let mut tx = self.pool().begin().await?;
        let mut count = 0usize;

        for item in items {
            let parsed = parse_torrent(&item.title, &item.subtitle);
            let parsed_json = serde_json::to_string(&parsed)
                .map_err(|e| AppError::Internal(anyhow::anyhow!("serialize parsed_json: {e}")))?;
            let media_type_str = parsed.media_type.map(media_type_to_str);
            let promo_str = promo_to_str(item.promo);
            let published_str = item
                .published_at
                .map(|dt| dt.format("%Y-%m-%dT%H:%M:%SZ").to_string());

            sqlx::query(
                "INSERT INTO rss_torrents (
                    site_id, site_torrent_id, info_hash, title, subtitle,
                    imdb_id, tmdb_id, media_type, parsed_json,
                    size_bytes, seeders, leechers, promo, has_hr,
                    download_url, details_url, published_at, fetched_at
                 ) VALUES (
                    ?1, ?2, ?3, ?4, ?5,
                    ?6, NULL, ?7, ?8,
                    ?9, ?10, ?11, ?12, ?13,
                    ?14, ?15, ?16, strftime('%Y-%m-%dT%H:%M:%SZ', 'now')
                 )
                 ON CONFLICT(site_id, site_torrent_id) DO UPDATE SET
                    info_hash = COALESCE(excluded.info_hash, rss_torrents.info_hash),
                    title = excluded.title,
                    subtitle = excluded.subtitle,
                    imdb_id = COALESCE(excluded.imdb_id, rss_torrents.imdb_id),
                    media_type = COALESCE(excluded.media_type, rss_torrents.media_type),
                    parsed_json = excluded.parsed_json,
                    size_bytes = CASE WHEN excluded.size_bytes > 0 THEN excluded.size_bytes ELSE rss_torrents.size_bytes END,
                    seeders = excluded.seeders,
                    leechers = excluded.leechers,
                    promo = excluded.promo,
                    has_hr = excluded.has_hr,
                    download_url = excluded.download_url,
                    details_url = COALESCE(excluded.details_url, rss_torrents.details_url),
                    published_at = COALESCE(excluded.published_at, rss_torrents.published_at),
                    fetched_at = excluded.fetched_at",
            )
            .bind(item.site_id)
            .bind(&item.site_torrent_id)
            .bind(&item.info_hash)
            .bind(&item.title)
            .bind(&item.subtitle)
            .bind(&item.imdb_id)
            .bind(media_type_str)
            .bind(parsed_json)
            .bind(item.size_bytes as i64)
            .bind(i64::from(item.seeders))
            .bind(i64::from(item.leechers))
            .bind(promo_str)
            .bind(if item.has_hr { 1_i64 } else { 0_i64 })
            .bind(&item.download_url)
            .bind(&item.details_url)
            .bind(published_str)
            .execute(&mut *tx)
            .await?;

            count += 1;
        }

        tx.commit().await?;
        Ok(count)
    }

    /// Full-text search over local `rss_torrents` via FTS5, with CJK/substring LIKE fallback
    /// so Chinese partial titles (e.g. `沙丘` matching `沙丘2`) and IMDb IDs always match.
    pub async fn search_rss_fts(&self, query: &str, limit: i64) -> AppResult<Vec<RssTorrentRow>> {
        let limit = limit.clamp(1, 200);
        let q = query.trim();

        if q.is_empty() {
            let rows = sqlx::query(
                "SELECT r.id, r.site_id, s.code AS site_code, r.site_torrent_id, r.info_hash,
                        r.title, r.subtitle, r.imdb_id, r.tmdb_id, r.media_type, r.parsed_json,
                        r.size_bytes, r.seeders, r.leechers, r.promo, r.has_hr,
                        r.download_url, r.details_url, r.published_at, r.fetched_at
                 FROM rss_torrents r
                 JOIN sites s ON s.id = r.site_id
                 ORDER BY r.fetched_at DESC, r.id DESC
                 LIMIT ?1",
            )
            .bind(limit)
            .fetch_all(self.pool())
            .await?;

            return Ok(rows.into_iter().map(row_to_rss_torrent).collect());
        }

        let mut results: Vec<RssTorrentRow> = Vec::new();
        let mut seen_ids: HashSet<i64> = HashSet::new();

        // 1. FTS5 MATCH query
        if let Some(fts_query) = build_fts5_query(q) {
            let fts_rows = sqlx::query(
                "SELECT r.id, r.site_id, s.code AS site_code, r.site_torrent_id, r.info_hash,
                        r.title, r.subtitle, r.imdb_id, r.tmdb_id, r.media_type, r.parsed_json,
                        r.size_bytes, r.seeders, r.leechers, r.promo, r.has_hr,
                        r.download_url, r.details_url, r.published_at, r.fetched_at
                 FROM rss_torrents_fts f
                 JOIN rss_torrents r ON r.id = f.rowid
                 JOIN sites s ON s.id = r.site_id
                 WHERE rss_torrents_fts MATCH ?1
                 ORDER BY bm25(rss_torrents_fts), r.fetched_at DESC
                 LIMIT ?2",
            )
            .bind(&fts_query)
            .bind(limit)
            .fetch_all(self.pool())
            .await;

            if let Ok(rows) = fts_rows {
                for row in rows {
                    let item = row_to_rss_torrent(row);
                    if seen_ids.insert(item.id) {
                        results.push(item);
                    }
                }
            }
        }

        // 2. Supplement with LIKE / exact IMDb match (handles CJK substrings without spaces)
        if (results.len() as i64) < limit {
            let remaining = limit - results.len() as i64;
            let like_pattern = format!("%{}%", escape_like(q));
            let like_rows = sqlx::query(
                "SELECT r.id, r.site_id, s.code AS site_code, r.site_torrent_id, r.info_hash,
                        r.title, r.subtitle, r.imdb_id, r.tmdb_id, r.media_type, r.parsed_json,
                        r.size_bytes, r.seeders, r.leechers, r.promo, r.has_hr,
                        r.download_url, r.details_url, r.published_at, r.fetched_at
                 FROM rss_torrents r
                 JOIN sites s ON s.id = r.site_id
                 WHERE r.title LIKE ?1 ESCAPE '\\'
                    OR r.subtitle LIKE ?1 ESCAPE '\\'
                    OR r.imdb_id = ?2
                 ORDER BY r.fetched_at DESC, r.id DESC
                 LIMIT ?3",
            )
            .bind(&like_pattern)
            .bind(q)
            .bind(remaining + results.len() as i64)
            .fetch_all(self.pool())
            .await?;

            for row in like_rows {
                if results.len() as i64 >= limit {
                    break;
                }
                let item = row_to_rss_torrent(row);
                if seen_ids.insert(item.id) {
                    results.push(item);
                }
            }
        }

        Ok(results)
    }

    pub async fn find_rss_by_imdb(
        &self,
        imdb_id: &str,
        site_ids: Option<&[i64]>,
        limit: i64,
    ) -> AppResult<Vec<RssTorrentRow>> {
        let id = imdb_id.trim();
        if id.is_empty() {
            return Ok(Vec::new());
        }
        let limit = limit.clamp(1, 200);
        let rows = sqlx::query(
            "SELECT r.id, r.site_id, s.code AS site_code, r.site_torrent_id, r.info_hash,
                    r.title, r.subtitle, r.imdb_id, r.tmdb_id, r.media_type, r.parsed_json,
                    r.size_bytes, r.seeders, r.leechers, r.promo, r.has_hr,
                    r.download_url, r.details_url, r.published_at, r.fetched_at
             FROM rss_torrents r
             JOIN sites s ON s.id = r.site_id
             WHERE r.imdb_id = ?1
             ORDER BY r.fetched_at DESC, r.id DESC
             LIMIT ?2",
        )
        .bind(id)
        .bind(limit * 2)
        .fetch_all(self.pool())
        .await?;

        Ok(filter_by_sites(rows.into_iter().map(row_to_rss_torrent), site_ids, limit))
    }

    pub async fn find_rss_by_tmdb(
        &self,
        tmdb_id: i64,
        site_ids: Option<&[i64]>,
        limit: i64,
    ) -> AppResult<Vec<RssTorrentRow>> {
        let limit = limit.clamp(1, 200);
        let rows = sqlx::query(
            "SELECT r.id, r.site_id, s.code AS site_code, r.site_torrent_id, r.info_hash,
                    r.title, r.subtitle, r.imdb_id, r.tmdb_id, r.media_type, r.parsed_json,
                    r.size_bytes, r.seeders, r.leechers, r.promo, r.has_hr,
                    r.download_url, r.details_url, r.published_at, r.fetched_at
             FROM rss_torrents r
             JOIN sites s ON s.id = r.site_id
             WHERE r.tmdb_id = ?1
             ORDER BY r.fetched_at DESC, r.id DESC
             LIMIT ?2",
        )
        .bind(tmdb_id)
        .bind(limit * 2)
        .fetch_all(self.pool())
        .await?;

        Ok(filter_by_sites(rows.into_iter().map(row_to_rss_torrent), site_ids, limit))
    }

    /// Combined local RSS lookup by IMDb ID, TMDB ID, and/or keyword with optional site filtering.
    pub async fn search_rss_for_media(
        &self,
        keyword: Option<&str>,
        imdb_id: Option<&str>,
        tmdb_id: Option<i64>,
        site_ids: Option<&[i64]>,
        limit: i64,
    ) -> AppResult<Vec<RssTorrentRow>> {
        let limit = limit.clamp(1, 200);
        let mut combined = Vec::new();
        let mut seen = HashSet::new();

        if let Some(imdb) = imdb_id.map(str::trim).filter(|s| !s.is_empty()) {
            for row in self.find_rss_by_imdb(imdb, site_ids, limit).await? {
                if seen.insert(row.id) {
                    combined.push(row);
                }
            }
        }

        if let Some(tid) = tmdb_id {
            for row in self.find_rss_by_tmdb(tid, site_ids, limit).await? {
                if seen.insert(row.id) {
                    combined.push(row);
                }
            }
        }

        if let Some(kw) = keyword.map(str::trim).filter(|s| !s.is_empty()) {
            let fts_hits = self.search_rss_fts(kw, limit * 2).await?;
            for row in filter_by_sites(fts_hits.into_iter(), site_ids, limit) {
                if seen.insert(row.id) {
                    combined.push(row);
                }
            }
        }

        combined.truncate(limit as usize);
        Ok(combined)
    }

    /// Prune RSS cache entries older than `retention_days` (default 30 days).
    /// FTS5 `AFTER DELETE` trigger automatically removes corresponding index rows.
    pub async fn prune_expired_rss(&self, retention_days: i64) -> AppResult<u64> {
        let days = retention_days.max(1);
        let cutoff = (Utc::now() - Duration::days(days))
            .format("%Y-%m-%dT%H:%M:%SZ")
            .to_string();
        let res = sqlx::query("DELETE FROM rss_torrents WHERE fetched_at < ?1")
            .bind(cutoff)
            .execute(self.pool())
            .await?;
        Ok(res.rows_affected())
    }

    // ---- Short-TTL Search Cache ----

    pub async fn get_search_cache(&self, cache_key: &str) -> AppResult<Option<Vec<TorrentItem>>> {
        let now = Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string();
        let raw: Option<String> = sqlx::query_scalar(
            "SELECT results_json FROM search_cache WHERE cache_key = ?1 AND expires_at > ?2",
        )
        .bind(cache_key)
        .bind(now)
        .fetch_optional(self.pool())
        .await?;

        match raw {
            None => Ok(None),
            Some(json) => {
                let items: Vec<TorrentItem> = serde_json::from_str(&json).map_err(|e| {
                    AppError::Internal(anyhow::anyhow!("corrupted search_cache JSON: {e}"))
                })?;
                Ok(Some(items))
            }
        }
    }

    pub async fn put_search_cache(
        &self,
        cache_key: &str,
        site_id: i64,
        items: &[TorrentItem],
        ttl_secs: i64,
    ) -> AppResult<()> {
        let json = serde_json::to_string(items)
            .map_err(|e| AppError::Internal(anyhow::anyhow!("serialize search_cache: {e}")))?;
        let expires_at = (Utc::now() + Duration::seconds(ttl_secs.max(1)))
            .format("%Y-%m-%dT%H:%M:%SZ")
            .to_string();

        sqlx::query(
            "INSERT INTO search_cache (cache_key, site_id, results_json, expires_at)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(cache_key) DO UPDATE SET
                site_id = excluded.site_id,
                results_json = excluded.results_json,
                expires_at = excluded.expires_at",
        )
        .bind(cache_key)
        .bind(site_id)
        .bind(json)
        .bind(expires_at)
        .execute(self.pool())
        .await?;

        Ok(())
    }

    pub async fn prune_expired_search_cache(&self) -> AppResult<u64> {
        let now = Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string();
        let res = sqlx::query("DELETE FROM search_cache WHERE expires_at <= ?1")
            .bind(now)
            .execute(self.pool())
            .await?;
        Ok(res.rows_affected())
    }
}

fn filter_by_sites<I: Iterator<Item = RssTorrentRow>>(
    iter: I,
    site_ids: Option<&[i64]>,
    limit: i64,
) -> Vec<RssTorrentRow> {
    let allowed: Option<HashSet<i64>> = site_ids
        .filter(|ids| !ids.is_empty())
        .map(|ids| ids.iter().copied().collect());

    iter.filter(|r| match &allowed {
        Some(set) => set.contains(&r.site_id),
        None => true,
    })
    .take(limit as usize)
    .collect()
}

fn row_to_rss_torrent(r: SqliteRow) -> RssTorrentRow {
    let media_type_raw: Option<String> = r.get("media_type");
    let media_type = media_type_raw.as_deref().and_then(media_type_from_str);

    let parsed_json: Option<String> = r.get("parsed_json");
    let parsed = parsed_json
        .as_deref()
        .and_then(|s| serde_json::from_str::<ParsedMedia>(s).ok());

    let promo_raw: String = r.get("promo");
    let promo = promo_from_str(&promo_raw);

    let size_i64: i64 = r.get("size_bytes");
    let seeders_i64: i64 = r.get("seeders");
    let leechers_i64: i64 = r.get("leechers");

    RssTorrentRow {
        id: r.get("id"),
        site_id: r.get("site_id"),
        site_code: r.get("site_code"),
        site_torrent_id: r.get("site_torrent_id"),
        info_hash: r.get("info_hash"),
        title: r.get("title"),
        subtitle: r.get("subtitle"),
        imdb_id: r.get("imdb_id"),
        tmdb_id: r.get("tmdb_id"),
        media_type,
        parsed,
        size_bytes: size_i64.max(0) as u64,
        seeders: seeders_i64.max(0) as u32,
        leechers: leechers_i64.max(0) as u32,
        promo,
        has_hr: r.get::<i64, _>("has_hr") != 0,
        download_url: r.get("download_url"),
        details_url: r.get("details_url"),
        published_at: r.get("published_at"),
        fetched_at: r.get("fetched_at"),
    }
}

fn build_fts5_query(raw: &str) -> Option<String> {
    let tokens: Vec<String> = raw
        .split_whitespace()
        .map(|tok| tok.trim_matches(|c: char| !c.is_alphanumeric()))
        .filter(|tok| !tok.is_empty())
        .map(|tok| {
            let escaped = tok.replace('"', "\"\"");
            format!("\"{escaped}\"*")
        })
        .collect();
    if tokens.is_empty() {
        None
    } else {
        Some(tokens.join(" "))
    }
}

fn escape_like(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_")
}

fn media_type_to_str(mt: MediaType) -> &'static str {
    match mt {
        MediaType::Movie => "movie",
        MediaType::Tv => "tv",
    }
}

fn media_type_from_str(s: &str) -> Option<MediaType> {
    match s.to_ascii_lowercase().as_str() {
        "movie" => Some(MediaType::Movie),
        "tv" => Some(MediaType::Tv),
        _ => None,
    }
}

fn promo_to_str(p: PromoType) -> &'static str {
    match p {
        PromoType::None => "none",
        PromoType::Half => "half",
        PromoType::Free => "free",
        PromoType::TwoXFree => "two_x_free",
        PromoType::TwoX => "two_x",
    }
}

fn promo_from_str(s: &str) -> PromoType {
    match s.to_ascii_lowercase().as_str() {
        "half" | "50%" => PromoType::Half,
        "free" => PromoType::Free,
        "two_x_free" | "2xfree" => PromoType::TwoXFree,
        "two_x" | "2x" => PromoType::TwoX,
        _ => PromoType::None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    async fn setup_db_with_site() -> (tempfile::TempDir, Database, i64) {
        let dir = tempdir().unwrap();
        let db = Database::connect(&dir.path().join("test.db")).await.unwrap();
        let site_id: i64 = sqlx::query_scalar(
            "INSERT INTO sites (code, name, engine, domain) VALUES ('hdsky', 'HDSky', 'nexusphp', 'https://hdsky.me') RETURNING id",
        )
        .fetch_one(db.pool())
        .await
        .unwrap();
        (dir, db, site_id)
    }

    #[tokio::test]
    async fn rss_upsert_fts5_search_and_prune() {
        let (_dir, db, site_id) = setup_db_with_site().await;

        let items = vec![
            TorrentItem {
                site_id,
                site_code: "hdsky".into(),
                site_torrent_id: "1001".into(),
                info_hash: Some("hash1".into()),
                title: "Dune.Part.Two.2024.2160p.UHD.BluRay.REMUX.DoVi.Atmos-WiKi".into(),
                subtitle: "沙丘2 | 内封官方简繁中字".into(),
                imdb_id: Some("tt15239678".into()),
                size_bytes: 60 * 1024 * 1024 * 1024,
                seeders: 42,
                leechers: 5,
                promo: PromoType::TwoXFree,
                has_hr: false,
                download_url: "https://hdsky.me/download.php?id=1001".into(),
                details_url: Some("https://hdsky.me/details.php?id=1001".into()),
                published_at: Some(Utc::now()),
            },
            TorrentItem {
                site_id,
                site_code: "hdsky".into(),
                site_torrent_id: "1002".into(),
                info_hash: None,
                title: "Shogun.2024.S01E01.2160p.DSNP.WEB-DL.DDP5.1.Atmos.DV-OurTV".into(),
                subtitle: "幕府将军 第一季 第01集 中英字幕".into(),
                imdb_id: Some("tt2788316".into()),
                size_bytes: 8 * 1024 * 1024 * 1024,
                seeders: 18,
                leechers: 2,
                promo: PromoType::Free,
                has_hr: true,
                download_url: "https://hdsky.me/download.php?id=1002".into(),
                details_url: None,
                published_at: None,
            },
        ];

        assert_eq!(db.upsert_rss_batch(&items).await.unwrap(), 2);

        // English FTS5 search
        let hits = db.search_rss_fts("Dune WiKi", 20).await.unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].site_torrent_id, "1001");
        assert_eq!(hits[0].promo, PromoType::TwoXFree);
        assert_eq!(
            hits[0].parsed.as_ref().and_then(|p| p.release_group.as_deref()),
            Some("WiKi")
        );

        // Chinese substring search
        let cn_hits = db.search_rss_fts("沙丘", 20).await.unwrap();
        assert_eq!(cn_hits.len(), 1);
        assert_eq!(cn_hits[0].site_torrent_id, "1001");

        // IMDb exact lookup
        let imdb_hits = db
            .find_rss_by_imdb("tt2788316", Some(&[site_id]), 20)
            .await
            .unwrap();
        assert_eq!(imdb_hits.len(), 1);
        assert_eq!(imdb_hits[0].site_torrent_id, "1002");

        // Age one entry past 30 days and verify prune removes it + FTS entry
        sqlx::query("UPDATE rss_torrents SET fetched_at = '2020-01-01T00:00:00Z' WHERE site_torrent_id = '1002'")
            .execute(db.pool())
            .await
            .unwrap();
        let pruned = db.prune_expired_rss(30).await.unwrap();
        assert_eq!(pruned, 1);
        assert!(db.search_rss_fts("Shogun", 10).await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn search_cache_put_get_and_prune() {
        let (_dir, db, site_id) = setup_db_with_site().await;
        let item = TorrentItem {
            site_id,
            site_code: "hdsky".into(),
            site_torrent_id: "99".into(),
            info_hash: None,
            title: "Inception.2010.2160p.REMUX-PTer".into(),
            subtitle: String::new(),
            imdb_id: Some("tt1375666".into()),
            size_bytes: 55_000_000_000,
            seeders: 12,
            leechers: 1,
            promo: PromoType::Free,
            has_hr: false,
            download_url: "https://hdsky.me/download.php?id=99".into(),
            details_url: None,
            published_at: None,
        };

        db.put_search_cache("site:1:imdb:tt1375666", site_id, &[item], 900)
            .await
            .unwrap();
        let cached = db
            .get_search_cache("site:1:imdb:tt1375666")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(cached.len(), 1);
        assert_eq!(cached[0].site_torrent_id, "99");

        // Expire manually and verify cache miss + prune
        sqlx::query("UPDATE search_cache SET expires_at = '2020-01-01T00:00:00Z'")
            .execute(db.pool())
            .await
            .unwrap();
        assert!(
            db.get_search_cache("site:1:imdb:tt1375666")
                .await
                .unwrap()
                .is_none()
        );
        assert_eq!(db.prune_expired_search_cache().await.unwrap(), 1);
    }
}
