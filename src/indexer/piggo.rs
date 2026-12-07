use std::sync::{Arc, OnceLock};
use std::time::Instant;

use async_trait::async_trait;
use chrono::{DateTime, FixedOffset, NaiveDateTime, TimeZone, Utc};
use regex::Regex;
use reqwest::header::{AUTHORIZATION, HeaderMap, HeaderValue};
use serde_json::{Value, json};

use crate::domain::{
    Indexer, MediaType, PromoType, SearchQuery, SiteHealth, SiteUserStats, TorrentItem,
};
use crate::error::{AppError, AppResult};
use crate::http::HttpClients;
use crate::indexer::nexusphp::{
    extract_imdb_id, normalize_base_url, parse_datetime, parse_rss_xml, parse_size_bytes,
};
use crate::indexer::rate_limit::SiteRateLimiter;
use crate::indexer::registry::SiteConfig;

/// Native PigGo Lab REST API v1 indexer (`Authorization: Bearer <token>`).
///
/// PigGo migrated its frontend to a Vue SPA where legacy NexusPHP `.php` pages return 404.
/// Its official third-party Lab API lives at `https://api.piggo.me/v1/api` and uses POST + JSON
/// for `/me`, `/torrents`, and `/torrents/{id}/download-link`.
pub struct PiggoEngine {
    site: SiteConfig,
    http_clients: Arc<HttpClients>,
    rate_limiter: Arc<SiteRateLimiter>,
}

impl PiggoEngine {
    pub fn new(
        site: SiteConfig,
        http_clients: Arc<HttpClients>,
        rate_limiter: Arc<SiteRateLimiter>,
    ) -> Self {
        Self {
            site,
            http_clients,
            rate_limiter,
        }
    }

    fn api_headers(&self) -> AppResult<HeaderMap> {
        let raw_token = self
            .site
            .api_key
            .as_deref()
            .map(str::trim)
            .unwrap_or("");
        let token = raw_token
            .strip_prefix("Bearer ")
            .or_else(|| raw_token.strip_prefix("bearer "))
            .unwrap_or(raw_token)
            .trim();

        if token.is_empty() {
            return Err(AppError::BadRequest(format!(
                "PigGo 站点 '{}' 缺少存取令牌（API Key），请在猪猪「个人中心 → 存取令牌」生成后填入",
                self.site.code
            )));
        }

        let mut headers = HeaderMap::new();
        let val = HeaderValue::from_str(&format!("Bearer {token}"))
            .map_err(|e| AppError::BadRequest(format!("PigGo 存取令牌格式无效: {e}")))?;
        headers.insert(AUTHORIZATION, val);
        Ok(headers)
    }

    fn endpoint(&self, path: &str) -> AppResult<String> {
        let mut base = normalize_base_url(&self.site.domain)?;
        // Auto-correct if user entered the frontend domain (`https://piggo.me`) instead of `https://api.piggo.me`.
        if base
            .host_str()
            .is_some_and(|h| h.eq_ignore_ascii_case("piggo.me") || h.eq_ignore_ascii_case("www.piggo.me"))
        {
            let _ = base.set_host(Some("api.piggo.me"));
        }

        let clean_path = path.trim_start_matches('/');
        let base_path = base.path().trim_end_matches('/');
        let target = if base_path.ends_with("/v1/api") {
            format!("{base_path}/{clean_path}")
        } else if base_path.is_empty() || base_path == "/" {
            format!("/v1/api/{clean_path}")
        } else {
            format!("{base_path}/v1/api/{clean_path}")
        };
        base.set_path(&target);
        Ok(base.to_string())
    }

    async fn post_json(&self, path: &str, payload: &Value) -> AppResult<Value> {
        let url = self.endpoint(path)?;
        let headers = self.api_headers()?;

        let _permit = self
            .rate_limiter
            .acquire(&self.site.code, self.site.rate_limit_ms)
            .await;
        let client = self.http_clients.client(self.site.use_proxy);

        let resp = client
            .post(&url)
            .headers(headers)
            .json(payload)
            .send()
            .await
            .map_err(|e| {
                let err = e.without_url();
                AppError::Internal(anyhow::anyhow!(
                    "PigGo '{}' 请求 {path} 失败: {err}",
                    self.site.code
                ))
            })?;

        let status = resp.status();
        let body: Value = resp.json().await.map_err(|e| {
            let err = e.without_url();
            AppError::BadRequest(format!(
                "PigGo '{}' 返回非 JSON 响应 (HTTP {status}): {err}",
                self.site.code
            ))
        })?;

        extract_piggo_envelope_data(status.as_u16(), &body, &self.site.code)
    }
}

#[async_trait]
impl Indexer for PiggoEngine {
    fn site_id(&self) -> i64 {
        self.site.id
    }

    fn site_code(&self) -> &str {
        &self.site.code
    }

    async fn search(&self, query: &SearchQuery) -> AppResult<Vec<TorrentItem>> {
        let mut payload = serde_json::Map::new();
        payload.insert("page".to_string(), json!(1));
        payload.insert("per_page".to_string(), json!(100));

        if let Some(imdb) = query
            .imdb_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            payload.insert("imdb_id".to_string(), json!(imdb));
        } else if let Some(kw) = query
            .keyword
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            payload.insert("q".to_string(), json!(kw));
        }

        match query.media_type {
            Some(MediaType::Movie) => {
                payload.insert("section_id".to_string(), json!(1));
            }
            Some(MediaType::Tv) => {
                payload.insert("section_id".to_string(), json!(2));
            }
            None => {}
        }

        let data = self.post_json("/torrents", &Value::Object(payload)).await?;
        parse_piggo_search_data(self.site.id, &self.site.code, &data)
    }

    async fn fetch_rss(&self) -> AppResult<Vec<TorrentItem>> {
        if let Some(ref rss_url) = self.site.rss_url
            && !rss_url.trim().is_empty()
        {
            let _permit = self
                .rate_limiter
                .acquire(&self.site.code, self.site.rate_limit_ms)
                .await;
            let client = self.http_clients.client(self.site.use_proxy);
            let resp = client.get(rss_url.trim()).send().await.map_err(|e| {
                let err = e.without_url();
                AppError::Internal(anyhow::anyhow!(
                    "PigGo '{}' RSS 拉取失败: {err}",
                    self.site.code
                ))
            })?;
            if !resp.status().is_success() {
                return Err(AppError::BadRequest(format!(
                    "PigGo '{}' RSS 返回 HTTP {}",
                    self.site.code,
                    resp.status()
                )));
            }
            let xml = resp.text().await.map_err(|e| {
                let err = e.without_url();
                AppError::Internal(anyhow::anyhow!(
                    "PigGo '{}' 读取 RSS 失败: {err}",
                    self.site.code
                ))
            })?;
            return parse_rss_xml(self.site.id, &self.site.code, &self.site.domain, &xml);
        }

        let data = self
            .post_json("/torrents", &json!({ "page": 1, "per_page": 50 }))
            .await?;
        parse_piggo_search_data(self.site.id, &self.site.code, &data)
    }

    async fn fetch_torrent_bytes(&self, item: &TorrentItem) -> AppResult<Vec<u8>> {
        let path = format!("/torrents/{}/download-link", item.site_torrent_id.trim());
        let data = self.post_json(&path, &json!({})).await?;

        let dl_url = data
            .get("url")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                AppError::BadRequest(format!(
                    "PigGo '{}' 未返回有效的下载链接 (torrent_id={})",
                    self.site.code, item.site_torrent_id
                ))
            })?;

        // Signed download URLs must NOT carry the Bearer token header.
        let _permit = self
            .rate_limiter
            .acquire(&self.site.code, self.site.rate_limit_ms)
            .await;
        let client = self.http_clients.client(self.site.use_proxy);
        let resp = client.get(dl_url).send().await.map_err(|e| {
            let err = e.without_url();
            AppError::Internal(anyhow::anyhow!(
                "PigGo '{}' 下载种子文件失败: {err}",
                self.site.code
            ))
        })?;

        if !resp.status().is_success() {
            return Err(AppError::BadRequest(format!(
                "PigGo '{}' 种子下载返回 HTTP {}",
                self.site.code,
                resp.status()
            )));
        }

        let bytes = resp.bytes().await.map_err(|e| {
            let err = e.without_url();
            AppError::Internal(anyhow::anyhow!(
                "PigGo '{}' 读取种子字节失败: {err}",
                self.site.code
            ))
        })?;

        if bytes.is_empty() {
            return Err(AppError::BadRequest(format!(
                "PigGo '{}' 返回空的 .torrent 文件",
                self.site.code
            )));
        }
        let prefix = String::from_utf8_lossy(&bytes[..bytes.len().min(64)])
            .trim_start()
            .to_ascii_lowercase();
        if prefix.starts_with("<!doctype html") || prefix.starts_with("<html") {
            return Err(AppError::BadRequest(format!(
                "PigGo '{}' 返回 HTML 而非 .torrent 文件，请检查存取令牌或必读公告",
                self.site.code
            )));
        }

        Ok(bytes.to_vec())
    }

    async fn fetch_user_stats(&self) -> AppResult<SiteUserStats> {
        let data = self.post_json("/me", &json!({})).await?;
        parse_piggo_me_data(&data)
    }

    async fn check_health(&self) -> AppResult<SiteHealth> {
        let started = Instant::now();
        match self.fetch_user_stats().await {
            Ok(stats) => Ok(SiteHealth {
                ok: true,
                message: format!(
                    "PigGo API 连接正常（分享率 {:.2}，饲料 {:.1}）",
                    stats.ratio, stats.bonus
                ),
                latency_ms: started.elapsed().as_millis() as u64,
            }),
            Err(err) => Ok(SiteHealth {
                ok: false,
                message: err.to_string(),
                latency_ms: started.elapsed().as_millis() as u64,
            }),
        }
    }
}

fn extract_piggo_envelope_data(status: u16, body: &Value, site_code: &str) -> AppResult<Value> {
    let envelope_code = body.get("code").and_then(Value::as_i64);
    let msg = body
        .get("msg")
        .and_then(Value::as_str)
        .or_else(|| body.get("message").and_then(Value::as_str))
        .unwrap_or("");

    if status == 401 || envelope_code == Some(401) {
        return Err(AppError::BadRequest(format!(
            "PigGo '{site_code}' 存取令牌无效或已过期，请重新生成并更新 API Key"
        )));
    }

    if body
        .pointer("/data/code")
        .and_then(Value::as_str)
        .is_some_and(|c| c == "notice_unread")
    {
        let title = body
            .pointer("/data/notice_gate/title")
            .and_then(Value::as_str)
            .unwrap_or("未命名公告");
        return Err(AppError::BadRequest(format!(
            "PigGo '{site_code}' 有未读必读公告《{title}》，请先到前台网站阅读完成后再试"
        )));
    }

    if status == 429 {
        return Err(AppError::BadRequest(format!(
            "PigGo '{site_code}' 触发 API 速率限制 (HTTP 429)，请稍后再试"
        )));
    }

    if status >= 400 {
        let detail = if msg.is_empty() {
            format!("HTTP {status}")
        } else {
            format!("HTTP {status}: {msg}")
        };
        return Err(AppError::BadRequest(format!(
            "PigGo '{site_code}' API 请求失败 ({detail})"
        )));
    }

    if let Some(code) = envelope_code
        && code != 0
    {
        let detail = if msg.is_empty() {
            format!("code={code}")
        } else {
            msg.to_string()
        };
        return Err(AppError::BadRequest(format!(
            "PigGo '{site_code}' API 返回错误: {detail}"
        )));
    }

    Ok(body.get("data").cloned().unwrap_or(Value::Null))
}

pub fn parse_piggo_search_data(
    site_id: i64,
    site_code: &str,
    data: &Value,
) -> AppResult<Vec<TorrentItem>> {
    let rows = data
        .get("items")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();

    let mut items = Vec::with_capacity(rows.len());
    for row in rows {
        let id = value_to_string(row.get("id"));
        let title = value_to_string(row.get("name"));
        if id.is_empty() || title.is_empty() {
            continue;
        }

        let subtitle = value_to_string(row.get("small_descr"));
        let page_url = value_to_string(row.get("page_url"));
        let details_url = if page_url.is_empty() {
            Some(format!("https://piggo.me/detail/{id}"))
        } else if page_url.contains("://") {
            Some(page_url)
        } else {
            Some(format!(
                "https://piggo.me/{}",
                page_url.trim_start_matches('/')
            ))
        };

        let imdb_id = row
            .pointer("/media/imdb")
            .and_then(Value::as_str)
            .and_then(extract_imdb_id)
            .or_else(|| {
                row.get("imdb_id")
                    .and_then(Value::as_str)
                    .and_then(extract_imdb_id)
            });

        let size_bytes = value_to_size_bytes(row.get("size"));
        let seeders = value_to_u32(row.get("seeders"));
        let leechers = value_to_u32(row.get("leechers"));
        let published_at = row
            .get("added_at")
            .and_then(Value::as_str)
            .and_then(parse_piggo_cst_datetime);

        items.push(TorrentItem {
            site_id,
            site_code: site_code.to_string(),
            site_torrent_id: id.clone(),
            info_hash: None,
            title,
            subtitle,
            imdb_id,
            size_bytes,
            seeders,
            leechers,
            promo: PromoType::None,
            has_hr: false,
            // Actual signed URL is fetched on demand via `/torrents/{id}/download-link`.
            download_url: format!("piggo://torrent/{id}"),
            details_url,
            published_at,
        });
    }

    Ok(items)
}

pub fn parse_piggo_me_data(data: &Value) -> AppResult<SiteUserStats> {
    let stats = data
        .pointer("/user/stats")
        .or_else(|| data.get("stats"))
        .unwrap_or(data);

    let uploaded_bytes = value_to_size_bytes(stats.get("uploaded"));
    let downloaded_bytes = value_to_size_bytes(stats.get("downloaded"));

    let ratio = parse_piggo_ratio(stats.get("ratio")).unwrap_or_else(|| {
        if downloaded_bytes > 0 {
            uploaded_bytes as f64 / downloaded_bytes as f64
        } else {
            0.0
        }
    });
    let bonus = value_to_f64(stats.get("bonus")).unwrap_or(0.0);
    let seeding_count = value_to_u32(stats.get("seeding"));

    Ok(SiteUserStats {
        uploaded_bytes,
        downloaded_bytes,
        ratio,
        bonus,
        seeding_count,
        seeding_bytes: 0,
        hr_active_count: 0,
    })
}

fn parse_piggo_cst_datetime(raw: &str) -> Option<DateTime<Utc>> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Ok(dt) = DateTime::parse_from_rfc3339(trimmed) {
        return Some(dt.with_timezone(&Utc));
    }
    let cst = FixedOffset::east_opt(8 * 3600)?;
    for fmt in ["%Y-%m-%d %H:%M:%S", "%Y-%m-%d %H:%M"] {
        if let Ok(naive) = NaiveDateTime::parse_from_str(trimmed, fmt)
            && let Some(local) = cst.from_local_datetime(&naive).single()
        {
            return Some(local.with_timezone(&Utc));
        }
    }
    parse_datetime(trimmed)
}

fn value_to_string(v: Option<&Value>) -> String {
    match v {
        Some(Value::String(s)) => s.trim().to_string(),
        Some(Value::Number(n)) => n.to_string(),
        _ => String::new(),
    }
}

fn value_to_size_bytes(v: Option<&Value>) -> u64 {
    match v {
        Some(Value::Number(n)) => n.as_u64().or_else(|| n.as_f64().map(|f| f.max(0.0) as u64)).unwrap_or(0),
        Some(Value::String(s)) => {
            let cleaned = s.trim().replace(',', "");
            if let Ok(n) = cleaned.parse::<u64>() {
                n
            } else {
                parse_size_bytes(s)
            }
        }
        _ => 0,
    }
}

fn value_to_u32(v: Option<&Value>) -> u32 {
    match v {
        Some(Value::Number(n)) => n.as_u64().unwrap_or(0) as u32,
        Some(Value::String(s)) => s.trim().replace(',', "").parse::<u32>().unwrap_or(0),
        _ => 0,
    }
}

fn value_to_f64(v: Option<&Value>) -> Option<f64> {
    match v {
        Some(Value::Number(n)) => n.as_f64(),
        Some(Value::String(s)) => s.trim().replace(',', "").parse::<f64>().ok(),
        _ => None,
    }
}

fn parse_piggo_ratio(v: Option<&Value>) -> Option<f64> {
    match v {
        Some(Value::Number(n)) => n.as_f64(),
        Some(Value::String(s)) => {
            let trimmed = s.trim();
            if trimmed.eq_ignore_ascii_case("inf")
                || trimmed.eq_ignore_ascii_case("inf.")
                || trimmed == "无限"
                || trimmed == "無限"
                || trimmed == "∞"
            {
                return Some(999.99);
            }
            static NUM_RE: OnceLock<Regex> = OnceLock::new();
            let re = NUM_RE.get_or_init(|| Regex::new(r"[\d,]+(?:\.\d+)?").unwrap());
            re.find(trimmed)
                .and_then(|m| m.as_str().replace(',', "").parse::<f64>().ok())
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_piggo_me_and_search_fixtures() {
        let me_data = json!({
            "user": {
                "id": 1234,
                "username": "piguser",
                "class": { "name": "猪王" },
                "stats": {
                    "uploaded": "12.50 TB",
                    "downloaded": "500.00 GB",
                    "ratio": "25.60",
                    "bonus": 182940.5,
                    "seeding": 48,
                    "leeching": 1
                }
            }
        });

        let stats = parse_piggo_me_data(&me_data).unwrap();
        assert_eq!(
            stats.uploaded_bytes,
            (12.50_f64 * 1024.0 * 1024.0 * 1024.0 * 1024.0).round() as u64
        );
        assert_eq!(
            stats.downloaded_bytes,
            (500.0_f64 * 1024.0 * 1024.0 * 1024.0).round() as u64
        );
        assert!((stats.ratio - 25.60).abs() < 0.01);
        assert!((stats.bonus - 182_940.5).abs() < 0.1);
        assert_eq!(stats.seeding_count, 48);

        let search_data = json!({
            "items": [
                {
                    "id": 57233,
                    "name": "Dune.Part.Two.2024.2160p.WEB-DL.H265-PigoWeb",
                    "small_descr": "沙丘2 / 简繁中字",
                    "page_url": "/detail/57233",
                    "added_at": "2026-11-10 15:35:58",
                    "size": 18253611008_u64,
                    "seeders": 95,
                    "leechers": 4,
                    "media": {
                        "imdb": "https://www.imdb.com/title/tt15239678/"
                    }
                }
            ]
        });

        let items = parse_piggo_search_data(5, "piggo", &search_data).unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].site_torrent_id, "57233");
        assert_eq!(items[0].imdb_id.as_deref(), Some("tt15239678"));
        assert_eq!(items[0].size_bytes, 18253611008);
        assert_eq!(items[0].seeders, 95);
        assert_eq!(items[0].leechers, 4);
        assert_eq!(items[0].download_url, "piggo://torrent/57233");
        assert_eq!(
            items[0].details_url.as_deref(),
            Some("https://piggo.me/detail/57233")
        );
        assert!(items[0].published_at.is_some());
    }

    #[tokio::test]
    async fn piggo_engine_end_to_end_against_local_mock() {
        use axum::Json;
        use axum::Router;
        use axum::http::HeaderMap as AxumHeaders;
        use axum::routing::{get, post};

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let base_url = format!("http://{addr}");
        let dl_base = base_url.clone();

        let app = Router::new()
            .route(
                "/v1/api/me",
                post(|headers: AxumHeaders| async move {
                    assert_eq!(
                        headers
                            .get(axum::http::header::AUTHORIZATION)
                            .and_then(|v| v.to_str().ok()),
                        Some("Bearer 0123456789abcdef0123456789abcdef")
                    );
                    Json(json!({
                        "code": 0,
                        "msg": "ok",
                        "data": {
                            "user": {
                                "stats": {
                                    "uploaded": 1099511627776_u64,
                                    "downloaded": 107374182400_u64,
                                    "ratio": 10.24,
                                    "bonus": 9988.5,
                                    "seeding": 12
                                }
                            }
                        }
                    }))
                }),
            )
            .route(
                "/v1/api/torrents",
                post(|Json(body): Json<Value>| async move {
                    assert_eq!(body["imdb_id"], "tt15239678");
                    assert_eq!(body["section_id"], 1);
                    assert!(body.get("q").is_none());
                    Json(json!({
                        "code": 0,
                        "msg": "ok",
                        "data": {
                            "items": [{
                                "id": 8899,
                                "name": "Dune.2024.2160p-PigoHD",
                                "small_descr": "沙丘2",
                                "size": 1073741824_u64,
                                "seeders": 33,
                                "leechers": 2,
                                "media": { "imdb": "tt15239678" }
                            }]
                        }
                    }))
                }),
            )
            .route(
                "/v1/api/torrents/8899/download-link",
                post(move |headers: AxumHeaders| {
                    let dl_base = dl_base.clone();
                    async move {
                        assert!(headers.contains_key(axum::http::header::AUTHORIZATION));
                        Json(json!({
                            "code": 0,
                            "msg": "ok",
                            "data": { "url": format!("{dl_base}/signed/8899.torrent") }
                        }))
                    }
                }),
            )
            .route(
                "/signed/8899.torrent",
                get(|headers: AxumHeaders| async move {
                    // Signed download URL must NOT carry Authorization header.
                    assert!(!headers.contains_key(axum::http::header::AUTHORIZATION));
                    b"d8:announce10:https://pg4:infod4:name5:piggoee".to_vec()
                }),
            );

        let server = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let site = SiteConfig {
            id: 11,
            code: "piggo".to_string(),
            name: "PigGo (猪猪)".to_string(),
            engine: "piggo".to_string(),
            template_id: Some("piggo".to_string()),
            domain: base_url,
            rss_url: None,
            cookie: None,
            // Verify leading `Bearer ` prefix is stripped cleanly
            api_key: Some("Bearer 0123456789abcdef0123456789abcdef".to_string()),
            passkey: None,
            use_proxy: false,
            rate_limit_ms: 500,
            priority: 6,
            allow_hr: false,
            enabled: true,
        };

        let engine = PiggoEngine::new(
            site,
            Arc::new(HttpClients::new(None).unwrap()),
            Arc::new(SiteRateLimiter::new()),
        );

        let health = engine.check_health().await.unwrap();
        assert!(health.ok);

        let items = engine
            .search(&SearchQuery {
                keyword: None,
                imdb_id: Some("tt15239678".to_string()),
                media_type: Some(MediaType::Movie),
            })
            .await
            .unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].site_torrent_id, "8899");

        let bytes = engine.fetch_torrent_bytes(&items[0]).await.unwrap();
        assert!(bytes.starts_with(b"d8:announce"));

        server.abort();
    }
}
