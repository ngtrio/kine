use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use sqlx::Row;

use crate::crypto::MasterCipher;
use crate::db::Database;
use crate::domain::SiteUserStats;
use crate::error::{AppError, AppResult};
use crate::indexer::registry::SiteConfig;

fn default_rate_limit_ms() -> u64 {
    2500
}

fn default_enabled() -> bool {
    true
}

/// Decrypted internal site record. Never derives `Serialize` so credentials cannot leak over HTTP.
#[derive(Debug, Clone)]
pub struct SiteRecord {
    pub id: i64,
    pub code: String,
    pub name: String,
    pub engine: String,
    pub template_id: Option<String>,
    pub domain: String,
    pub rss_url: Option<String>,
    pub cookie: Option<String>,
    pub api_key: Option<String>,
    pub passkey: Option<String>,
    pub use_proxy: bool,
    pub rate_limit_ms: u64,
    pub priority: i32,
    pub allow_hr: bool,
    pub enabled: bool,
    pub health_status: String,
    pub last_error: Option<String>,
    pub last_checked_at: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

impl SiteRecord {
    pub fn to_indexer_config(&self) -> SiteConfig {
        SiteConfig {
            id: self.id,
            code: self.code.clone(),
            name: self.name.clone(),
            engine: self.engine.clone(),
            template_id: self.template_id.clone(),
            domain: self.domain.clone(),
            rss_url: self.rss_url.clone(),
            cookie: self.cookie.clone(),
            api_key: self.api_key.clone(),
            passkey: self.passkey.clone(),
            use_proxy: self.use_proxy,
            rate_limit_ms: self.rate_limit_ms,
            priority: self.priority,
            allow_hr: self.allow_hr,
            enabled: self.enabled,
        }
    }

    pub fn to_view(&self, latest_stats: Option<SiteStatsRow>) -> SiteView {
        SiteView {
            id: self.id,
            code: self.code.clone(),
            name: self.name.clone(),
            engine: self.engine.clone(),
            template_id: self.template_id.clone(),
            domain: self.domain.clone(),
            rss_url: self.rss_url.clone(),
            use_proxy: self.use_proxy,
            rate_limit_ms: self.rate_limit_ms,
            priority: self.priority,
            allow_hr: self.allow_hr,
            enabled: self.enabled,
            has_cookie: self.cookie.as_deref().is_some_and(|s| !s.is_empty()),
            has_api_key: self.api_key.as_deref().is_some_and(|s| !s.is_empty()),
            has_passkey: self.passkey.as_deref().is_some_and(|s| !s.is_empty()),
            health_status: self.health_status.clone(),
            last_error: self.last_error.clone(),
            last_checked_at: self.last_checked_at.clone(),
            latest_stats,
        }
    }
}

impl From<&SiteRecord> for SiteConfig {
    fn from(value: &SiteRecord) -> Self {
        value.to_indexer_config()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SiteStatsRow {
    pub id: i64,
    pub site_id: i64,
    pub uploaded_bytes: u64,
    pub downloaded_bytes: u64,
    pub ratio: f64,
    pub bonus: f64,
    pub seeding_count: u32,
    pub seeding_bytes: u64,
    pub hr_active_count: u32,
    pub recorded_at: String,
}

/// Safe public API view of a PT site (secrets are represented solely as `has_*` flags).
#[derive(Debug, Clone, Serialize)]
pub struct SiteView {
    pub id: i64,
    pub code: String,
    pub name: String,
    pub engine: String,
    pub template_id: Option<String>,
    pub domain: String,
    pub rss_url: Option<String>,
    pub use_proxy: bool,
    pub rate_limit_ms: u64,
    pub priority: i32,
    pub allow_hr: bool,
    pub enabled: bool,
    pub has_cookie: bool,
    pub has_api_key: bool,
    pub has_passkey: bool,
    pub health_status: String,
    pub last_error: Option<String>,
    pub last_checked_at: Option<String>,
    pub latest_stats: Option<SiteStatsRow>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct CreateSiteInput {
    pub code: String,
    pub name: String,
    #[serde(default)]
    pub engine: String,
    #[serde(default)]
    pub template_id: Option<String>,
    pub domain: String,
    #[serde(default)]
    pub rss_url: Option<String>,
    #[serde(default)]
    pub cookie: Option<String>,
    #[serde(default)]
    pub api_key: Option<String>,
    #[serde(default)]
    pub passkey: Option<String>,
    #[serde(default)]
    pub use_proxy: bool,
    #[serde(default = "default_rate_limit_ms")]
    pub rate_limit_ms: u64,
    #[serde(default)]
    pub priority: i32,
    #[serde(default)]
    pub allow_hr: bool,
    #[serde(default = "default_enabled")]
    pub enabled: bool,
}

/// Partial update payload: `None` keeps existing value, `Some("")` clears optional/secret fields.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct UpdateSitePatch {
    pub code: Option<String>,
    pub name: Option<String>,
    pub engine: Option<String>,
    pub template_id: Option<String>,
    pub domain: Option<String>,
    pub rss_url: Option<String>,
    pub cookie: Option<String>,
    pub api_key: Option<String>,
    pub passkey: Option<String>,
    pub use_proxy: Option<bool>,
    pub rate_limit_ms: Option<u64>,
    pub priority: Option<i32>,
    pub allow_hr: Option<bool>,
    pub enabled: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CookieCloudBlob {
    pub uuid: String,
    pub encrypted: String,
    pub updated_at: String,
}

const SITE_SELECT_COLS: &str = "id, code, name, engine, template_id, domain, rss_url, \
    cookie_enc, api_key_enc, passkey_enc, use_proxy, rate_limit_ms, priority, allow_hr, \
    enabled, health_status, last_error, last_checked_at, created_at, updated_at";

impl Database {
    pub async fn list_sites(&self, cipher: &MasterCipher) -> AppResult<Vec<SiteRecord>> {
        let sql = format!(
            "SELECT {SITE_SELECT_COLS} FROM sites ORDER BY priority DESC, id ASC"
        );
        let rows = sqlx::query(&sql).fetch_all(self.pool()).await?;
        rows.iter().map(|r| row_to_site_record(r, cipher)).collect()
    }

    pub async fn list_enabled_sites(&self, cipher: &MasterCipher) -> AppResult<Vec<SiteRecord>> {
        let sql = format!(
            "SELECT {SITE_SELECT_COLS} FROM sites WHERE enabled = 1 ORDER BY priority DESC, id ASC"
        );
        let rows = sqlx::query(&sql).fetch_all(self.pool()).await?;
        rows.iter().map(|r| row_to_site_record(r, cipher)).collect()
    }

    pub async fn get_site(
        &self,
        id: i64,
        cipher: &MasterCipher,
    ) -> AppResult<Option<SiteRecord>> {
        let sql = format!("SELECT {SITE_SELECT_COLS} FROM sites WHERE id = ?1");
        let row = sqlx::query(&sql)
            .bind(id)
            .fetch_optional(self.pool())
            .await?;
        row.as_ref()
            .map(|r| row_to_site_record(r, cipher))
            .transpose()
    }

    pub async fn get_site_by_code(
        &self,
        code: &str,
        cipher: &MasterCipher,
    ) -> AppResult<Option<SiteRecord>> {
        let sql = format!("SELECT {SITE_SELECT_COLS} FROM sites WHERE code = ?1");
        let row = sqlx::query(&sql)
            .bind(code)
            .fetch_optional(self.pool())
            .await?;
        row.as_ref()
            .map(|r| row_to_site_record(r, cipher))
            .transpose()
    }

    pub async fn create_site(
        &self,
        input: &CreateSiteInput,
        cipher: &MasterCipher,
    ) -> AppResult<SiteRecord> {
        let code = input.code.trim();
        let name = input.name.trim();
        let engine = input.engine.trim();
        let domain = input.domain.trim().trim_end_matches('/');
        let template_id = clean_opt(input.template_id.as_deref());
        let rss_url = clean_opt(input.rss_url.as_deref());
        let cookie_enc = encrypt_opt(input.cookie.as_deref(), cipher)?;
        let api_key_enc = encrypt_opt(input.api_key.as_deref(), cipher)?;
        let passkey_enc = encrypt_opt(input.passkey.as_deref(), cipher)?;
        let rate_limit_ms = i64::try_from(input.rate_limit_ms.max(500)).unwrap_or(2500);

        let res = sqlx::query(
            "INSERT INTO sites (
                code, name, engine, template_id, domain, rss_url,
                cookie_enc, api_key_enc, passkey_enc,
                use_proxy, rate_limit_ms, priority, allow_hr, enabled
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
        )
        .bind(code)
        .bind(name)
        .bind(engine)
        .bind(template_id)
        .bind(domain)
        .bind(rss_url)
        .bind(cookie_enc)
        .bind(api_key_enc)
        .bind(passkey_enc)
        .bind(bool_to_i64(input.use_proxy))
        .bind(rate_limit_ms)
        .bind(i64::from(input.priority))
        .bind(bool_to_i64(input.allow_hr))
        .bind(bool_to_i64(input.enabled))
        .execute(self.pool())
        .await
        .map_err(|e| map_site_db_err(e, code))?;

        let id = res.last_insert_rowid();
        self.get_site(id, cipher)
            .await?
            .ok_or_else(|| AppError::Internal(anyhow::anyhow!("inserted site {id} vanished")))
    }

    pub async fn update_site(
        &self,
        id: i64,
        patch: &UpdateSitePatch,
        cipher: &MasterCipher,
    ) -> AppResult<Option<SiteRecord>> {
        let sql = format!("SELECT {SITE_SELECT_COLS} FROM sites WHERE id = ?1");
        let Some(existing) = sqlx::query(&sql)
            .bind(id)
            .fetch_optional(self.pool())
            .await?
        else {
            return Ok(None);
        };

        let code: String = match patch.code.as_deref().map(str::trim) {
            Some(c) if !c.is_empty() => c.to_string(),
            _ => existing.get("code"),
        };
        let name: String = match patch.name.as_deref().map(str::trim) {
            Some(n) if !n.is_empty() => n.to_string(),
            _ => existing.get("name"),
        };
        let engine: String = match patch.engine.as_deref().map(str::trim) {
            Some(e) if !e.is_empty() => e.to_string(),
            _ => existing.get("engine"),
        };
        let template_id: Option<String> = match patch.template_id.as_deref() {
            Some(v) => clean_opt(Some(v)),
            None => existing.get("template_id"),
        };
        let domain: String = match patch.domain.as_deref().map(str::trim) {
            Some(d) if !d.is_empty() => d.trim_end_matches('/').to_string(),
            _ => existing.get("domain"),
        };
        let rss_url: Option<String> = match patch.rss_url.as_deref() {
            Some(v) => clean_opt(Some(v)),
            None => existing.get("rss_url"),
        };
        let cookie_enc: Option<String> = match patch.cookie.as_deref() {
            Some(v) => encrypt_opt(Some(v), cipher)?,
            None => existing.get("cookie_enc"),
        };
        let api_key_enc: Option<String> = match patch.api_key.as_deref() {
            Some(v) => encrypt_opt(Some(v), cipher)?,
            None => existing.get("api_key_enc"),
        };
        let passkey_enc: Option<String> = match patch.passkey.as_deref() {
            Some(v) => encrypt_opt(Some(v), cipher)?,
            None => existing.get("passkey_enc"),
        };
        let use_proxy: i64 = patch
            .use_proxy
            .map(bool_to_i64)
            .unwrap_or_else(|| existing.get("use_proxy"));
        let rate_limit_ms: i64 = patch
            .rate_limit_ms
            .map(|ms| i64::try_from(ms.max(500)).unwrap_or(2500))
            .unwrap_or_else(|| existing.get("rate_limit_ms"));
        let priority: i64 = patch
            .priority
            .map(i64::from)
            .unwrap_or_else(|| existing.get("priority"));
        let allow_hr: i64 = patch
            .allow_hr
            .map(bool_to_i64)
            .unwrap_or_else(|| existing.get("allow_hr"));
        let enabled: i64 = patch
            .enabled
            .map(bool_to_i64)
            .unwrap_or_else(|| existing.get("enabled"));

        sqlx::query(
            "UPDATE sites SET
                code = ?1,
                name = ?2,
                engine = ?3,
                template_id = ?4,
                domain = ?5,
                rss_url = ?6,
                cookie_enc = ?7,
                api_key_enc = ?8,
                passkey_enc = ?9,
                use_proxy = ?10,
                rate_limit_ms = ?11,
                priority = ?12,
                allow_hr = ?13,
                enabled = ?14,
                updated_at = strftime('%Y-%m-%dT%H:%M:%SZ', 'now')
             WHERE id = ?15",
        )
        .bind(&code)
        .bind(&name)
        .bind(&engine)
        .bind(template_id)
        .bind(&domain)
        .bind(rss_url)
        .bind(cookie_enc)
        .bind(api_key_enc)
        .bind(passkey_enc)
        .bind(use_proxy)
        .bind(rate_limit_ms)
        .bind(priority)
        .bind(allow_hr)
        .bind(enabled)
        .bind(id)
        .execute(self.pool())
        .await
        .map_err(|e| map_site_db_err(e, &code))?;

        self.get_site(id, cipher).await
    }

    pub async fn delete_site(&self, id: i64) -> AppResult<bool> {
        let res = sqlx::query("DELETE FROM sites WHERE id = ?1")
            .bind(id)
            .execute(self.pool())
            .await?;
        Ok(res.rows_affected() > 0)
    }

    /// Update a site's encrypted cookie and/or passkey (used by CookieCloud sync & passkey extractor).
    pub async fn update_site_credentials(
        &self,
        id: i64,
        cookie: Option<&str>,
        passkey: Option<&str>,
        cipher: &MasterCipher,
    ) -> AppResult<()> {
        if let Some(raw_cookie) = cookie {
            let enc = encrypt_opt(Some(raw_cookie), cipher)?;
            sqlx::query(
                "UPDATE sites
                 SET cookie_enc = ?1, updated_at = strftime('%Y-%m-%dT%H:%M:%SZ', 'now')
                 WHERE id = ?2",
            )
            .bind(enc)
            .bind(id)
            .execute(self.pool())
            .await?;
        }

        if let Some(raw_passkey) = passkey {
            let enc = encrypt_opt(Some(raw_passkey), cipher)?;
            sqlx::query(
                "UPDATE sites
                 SET passkey_enc = ?1, updated_at = strftime('%Y-%m-%dT%H:%M:%SZ', 'now')
                 WHERE id = ?2",
            )
            .bind(enc)
            .bind(id)
            .execute(self.pool())
            .await?;
        }

        Ok(())
    }

    pub async fn update_site_health(
        &self,
        id: i64,
        status: &str,
        last_error: Option<&str>,
    ) -> AppResult<()> {
        sqlx::query(
            "UPDATE sites
             SET health_status = ?1,
                 last_error = ?2,
                 last_checked_at = strftime('%Y-%m-%dT%H:%M:%SZ', 'now'),
                 updated_at = strftime('%Y-%m-%dT%H:%M:%SZ', 'now')
             WHERE id = ?3",
        )
        .bind(status)
        .bind(last_error)
        .bind(id)
        .execute(self.pool())
        .await?;
        Ok(())
    }

    // ---- Site User Stats History ----

    pub async fn record_site_stats(
        &self,
        site_id: i64,
        stats: &SiteUserStats,
    ) -> AppResult<SiteStatsRow> {
        let res = sqlx::query(
            "INSERT INTO site_stats_history (
                site_id, uploaded_bytes, downloaded_bytes, ratio, bonus,
                seeding_count, seeding_bytes, hr_active_count
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        )
        .bind(site_id)
        .bind(i64::try_from(stats.uploaded_bytes).unwrap_or(i64::MAX))
        .bind(i64::try_from(stats.downloaded_bytes).unwrap_or(i64::MAX))
        .bind(stats.ratio)
        .bind(stats.bonus)
        .bind(i64::from(stats.seeding_count))
        .bind(i64::try_from(stats.seeding_bytes).unwrap_or(i64::MAX))
        .bind(i64::from(stats.hr_active_count))
        .execute(self.pool())
        .await?;

        let row_id = res.last_insert_rowid();
        let row = sqlx::query(
            "SELECT id, site_id, uploaded_bytes, downloaded_bytes, ratio, bonus,
                    seeding_count, seeding_bytes, hr_active_count, recorded_at
             FROM site_stats_history
             WHERE id = ?1",
        )
        .bind(row_id)
        .fetch_one(self.pool())
        .await?;

        Ok(row_to_stats(&row))
    }

    pub async fn latest_site_stats(&self, site_id: i64) -> AppResult<Option<SiteStatsRow>> {
        let row = sqlx::query(
            "SELECT id, site_id, uploaded_bytes, downloaded_bytes, ratio, bonus,
                    seeding_count, seeding_bytes, hr_active_count, recorded_at
             FROM site_stats_history
             WHERE site_id = ?1
             ORDER BY id DESC
             LIMIT 1",
        )
        .bind(site_id)
        .fetch_optional(self.pool())
        .await?;

        Ok(row.as_ref().map(row_to_stats))
    }

    pub async fn list_site_stats_history(
        &self,
        site_id: i64,
        limit: i64,
    ) -> AppResult<Vec<SiteStatsRow>> {
        let rows = sqlx::query(
            "SELECT id, site_id, uploaded_bytes, downloaded_bytes, ratio, bonus,
                    seeding_count, seeding_bytes, hr_active_count, recorded_at
             FROM site_stats_history
             WHERE site_id = ?1
             ORDER BY id DESC
             LIMIT ?2",
        )
        .bind(site_id)
        .bind(limit.clamp(1, 365))
        .fetch_all(self.pool())
        .await?;

        Ok(rows.iter().map(row_to_stats).collect())
    }

    pub async fn latest_stats_for_all_sites(&self) -> AppResult<HashMap<i64, SiteStatsRow>> {
        let rows = sqlx::query(
            "SELECT id, site_id, uploaded_bytes, downloaded_bytes, ratio, bonus,
                    seeding_count, seeding_bytes, hr_active_count, recorded_at
             FROM site_stats_history
             WHERE id IN (
                 SELECT MAX(id) FROM site_stats_history GROUP BY site_id
             )",
        )
        .fetch_all(self.pool())
        .await?;

        let mut map = HashMap::with_capacity(rows.len());
        for r in &rows {
            let stats = row_to_stats(r);
            map.insert(stats.site_id, stats);
        }
        Ok(map)
    }

    // ---- Built-in CookieCloud Blobs ----

    pub async fn upsert_cookiecloud_blob(&self, uuid: &str, encrypted: &str) -> AppResult<()> {
        sqlx::query(
            "INSERT INTO cookiecloud_blobs (uuid, encrypted, updated_at)
             VALUES (?1, ?2, strftime('%Y-%m-%dT%H:%M:%SZ', 'now'))
             ON CONFLICT(uuid) DO UPDATE SET
               encrypted = excluded.encrypted,
               updated_at = excluded.updated_at",
        )
        .bind(uuid)
        .bind(encrypted)
        .execute(self.pool())
        .await?;
        Ok(())
    }

    pub async fn get_cookiecloud_blob(&self, uuid: &str) -> AppResult<Option<CookieCloudBlob>> {
        let row = sqlx::query(
            "SELECT uuid, encrypted, updated_at FROM cookiecloud_blobs WHERE uuid = ?1",
        )
        .bind(uuid)
        .fetch_optional(self.pool())
        .await?;

        Ok(row.map(|r| CookieCloudBlob {
            uuid: r.get("uuid"),
            encrypted: r.get("encrypted"),
            updated_at: r.get("updated_at"),
        }))
    }
}

fn row_to_site_record(r: &sqlx::sqlite::SqliteRow, cipher: &MasterCipher) -> AppResult<SiteRecord> {
    let cookie_enc: Option<String> = r.get("cookie_enc");
    let api_key_enc: Option<String> = r.get("api_key_enc");
    let passkey_enc: Option<String> = r.get("passkey_enc");

    Ok(SiteRecord {
        id: r.get("id"),
        code: r.get("code"),
        name: r.get("name"),
        engine: r.get("engine"),
        template_id: r.get("template_id"),
        domain: r.get("domain"),
        rss_url: r.get("rss_url"),
        cookie: decrypt_opt(cookie_enc, cipher)?,
        api_key: decrypt_opt(api_key_enc, cipher)?,
        passkey: decrypt_opt(passkey_enc, cipher)?,
        use_proxy: r.get::<i64, _>("use_proxy") != 0,
        rate_limit_ms: r.get::<i64, _>("rate_limit_ms").max(500) as u64,
        priority: r
            .get::<i64, _>("priority")
            .clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32,
        allow_hr: r.get::<i64, _>("allow_hr") != 0,
        enabled: r.get::<i64, _>("enabled") != 0,
        health_status: r.get("health_status"),
        last_error: r.get("last_error"),
        last_checked_at: r.get("last_checked_at"),
        created_at: r.get("created_at"),
        updated_at: r.get("updated_at"),
    })
}

fn row_to_stats(r: &sqlx::sqlite::SqliteRow) -> SiteStatsRow {
    SiteStatsRow {
        id: r.get("id"),
        site_id: r.get("site_id"),
        uploaded_bytes: r.get::<i64, _>("uploaded_bytes").max(0) as u64,
        downloaded_bytes: r.get::<i64, _>("downloaded_bytes").max(0) as u64,
        ratio: r.get("ratio"),
        bonus: r.get("bonus"),
        seeding_count: r
            .get::<i64, _>("seeding_count")
            .clamp(0, i64::from(u32::MAX)) as u32,
        seeding_bytes: r.get::<i64, _>("seeding_bytes").max(0) as u64,
        hr_active_count: r
            .get::<i64, _>("hr_active_count")
            .clamp(0, i64::from(u32::MAX)) as u32,
        recorded_at: r.get("recorded_at"),
    }
}

fn clean_opt(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
}

fn encrypt_opt(value: Option<&str>, cipher: &MasterCipher) -> AppResult<Option<String>> {
    match value.map(str::trim).filter(|s| !s.is_empty()) {
        Some(v) => Ok(Some(cipher.encrypt_str(v)?)),
        None => Ok(None),
    }
}

fn decrypt_opt(value: Option<String>, cipher: &MasterCipher) -> AppResult<Option<String>> {
    match value.filter(|s| !s.is_empty()) {
        Some(enc) => Ok(Some(cipher.decrypt_str(&enc)?)),
        None => Ok(None),
    }
}

fn bool_to_i64(b: bool) -> i64 {
    if b { 1 } else { 0 }
}

fn map_site_db_err(err: sqlx::Error, code: &str) -> AppError {
    if let sqlx::Error::Database(ref db_err) = err
        && db_err.is_unique_violation()
    {
        return AppError::Conflict(format!("站点代号 '{code}' 已存在"));
    }
    AppError::Database(err)
}

#[cfg(test)]
mod tests {
    use tempfile::TempDir;

    use super::*;

    #[tokio::test]
    async fn sites_crud_encrypts_secrets_and_tracks_stats_and_blobs() {
        let tmp = TempDir::new().unwrap();
        let db = Database::connect(&tmp.path().join("sites_test.db"))
            .await
            .unwrap();
        let cipher = MasterCipher::from_secret("db-sites-test-secret");

        let created = db
            .create_site(
                &CreateSiteInput {
                    code: "hdsky".to_string(),
                    name: "HDSky".to_string(),
                    engine: "nexusphp".to_string(),
                    template_id: Some("hdsky".to_string()),
                    domain: "https://hdsky.me".to_string(),
                    rss_url: None,
                    cookie: Some("c_secure_uid=42; c_secure_pass=xyz".to_string()),
                    api_key: None,
                    passkey: Some("0123456789abcdef0123456789abcdef".to_string()),
                    use_proxy: false,
                    rate_limit_ms: 2500,
                    priority: 10,
                    allow_hr: false,
                    enabled: true,
                },
                &cipher,
            )
            .await
            .unwrap();

        assert_eq!(created.code, "hdsky");
        assert_eq!(
            created.cookie.as_deref(),
            Some("c_secure_uid=42; c_secure_pass=xyz")
        );
        assert_eq!(
            created.passkey.as_deref(),
            Some("0123456789abcdef0123456789abcdef")
        );

        // Raw DB columns must be AES-GCM encrypted (v1:...) and never contain plaintext
        let (raw_cookie, raw_passkey): (String, String) =
            sqlx::query_as("SELECT cookie_enc, passkey_enc FROM sites WHERE id = ?1")
                .bind(created.id)
                .fetch_one(db.pool())
                .await
                .unwrap();
        assert!(raw_cookie.starts_with("v1:"));
        assert!(!raw_cookie.contains("c_secure_uid"));
        assert!(raw_passkey.starts_with("v1:"));
        assert!(!raw_passkey.contains("0123456789abcdef"));

        // Safe API view must expose booleans only
        let view = created.to_view(None);
        assert!(view.has_cookie);
        assert!(!view.has_api_key);
        assert!(view.has_passkey);

        // Duplicate code returns Conflict
        let dup_err = db
            .create_site(
                &CreateSiteInput {
                    code: "hdsky".to_string(),
                    name: "Dup".to_string(),
                    engine: "nexusphp".to_string(),
                    template_id: None,
                    domain: "https://hdsky.me".to_string(),
                    rss_url: None,
                    cookie: None,
                    api_key: None,
                    passkey: None,
                    use_proxy: false,
                    rate_limit_ms: 2500,
                    priority: 0,
                    allow_hr: false,
                    enabled: true,
                },
                &cipher,
            )
            .await
            .unwrap_err();
        assert!(matches!(dup_err, AppError::Conflict(_)));

        // Patch preserves untouched secrets and clears explicitly emptied ones
        let updated = db
            .update_site(
                created.id,
                &UpdateSitePatch {
                    priority: Some(20),
                    passkey: Some(String::new()),
                    ..Default::default()
                },
                &cipher,
            )
            .await
            .unwrap()
            .unwrap();
        assert_eq!(updated.priority, 20);
        assert_eq!(
            updated.cookie.as_deref(),
            Some("c_secure_uid=42; c_secure_pass=xyz")
        );
        assert_eq!(updated.passkey, None);

        // Stats snapshot & latest map
        let stats_row = db
            .record_site_stats(
                created.id,
                &SiteUserStats {
                    uploaded_bytes: 1000,
                    downloaded_bytes: 200,
                    ratio: 5.0,
                    bonus: 999.5,
                    seeding_count: 10,
                    seeding_bytes: 5000,
                    hr_active_count: 0,
                },
            )
            .await
            .unwrap();
        assert_eq!(stats_row.uploaded_bytes, 1000);
        let latest_map = db.latest_stats_for_all_sites().await.unwrap();
        assert_eq!(latest_map.get(&created.id).unwrap().seeding_count, 10);

        // CookieCloud blob upsert & fetch
        db.upsert_cookiecloud_blob("uuid-1", "Salted__abc")
            .await
            .unwrap();
        db.upsert_cookiecloud_blob("uuid-1", "Salted__def")
            .await
            .unwrap();
        let blob = db.get_cookiecloud_blob("uuid-1").await.unwrap().unwrap();
        assert_eq!(blob.encrypted, "Salted__def");

        assert!(db.delete_site(created.id).await.unwrap());
        assert!(db.get_site(created.id, &cipher).await.unwrap().is_none());
    }
}
