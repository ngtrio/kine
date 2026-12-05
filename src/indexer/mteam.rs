use std::sync::Arc;
use std::time::Instant;

use async_trait::async_trait;
use reqwest::header::{HeaderMap, HeaderValue};
use serde_json::{Value, json};

use crate::domain::{
    Indexer, MediaType, PromoType, SearchQuery, SiteHealth, SiteUserStats, TorrentItem,
};
use crate::error::{AppError, AppResult};
use crate::http::HttpClients;
use crate::indexer::nexusphp::{
    extract_imdb_id, normalize_base_url, parse_datetime, parse_rss_xml,
};
use crate::indexer::rate_limit::SiteRateLimiter;
use crate::indexer::registry::SiteConfig;

/// Native M-Team API v2 indexer (`x-api-key` authentication).
pub struct MTeamEngine {
    site: SiteConfig,
    http_clients: Arc<HttpClients>,
    rate_limiter: Arc<SiteRateLimiter>,
}

impl MTeamEngine {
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
        let api_key = self
            .site
            .api_key
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                AppError::BadRequest(format!(
                    "M-Team site '{}' is missing x-api-key",
                    self.site.code
                ))
            })?;

        let mut headers = HeaderMap::new();
        let val = HeaderValue::from_str(api_key)
            .map_err(|e| AppError::BadRequest(format!("invalid M-Team x-api-key: {e}")))?;
        headers.insert("x-api-key", val);
        Ok(headers)
    }

    fn endpoint(&self, path: &str) -> AppResult<String> {
        let base = normalize_base_url(&self.site.domain)?;
        let url = base
            .join(path.trim_start_matches('/'))
            .map_err(|e| AppError::BadRequest(format!("invalid M-Team endpoint '{path}': {e}")))?;
        Ok(url.to_string())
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
                    "M-Team '{}' request to {path} failed: {err}",
                    self.site.code
                ))
            })?;

        let status = resp.status();
        let body: Value = resp.json().await.map_err(|e| {
            let err = e.without_url();
            AppError::BadRequest(format!(
                "M-Team '{}' returned invalid JSON (HTTP {status}): {err}",
                self.site.code
            ))
        })?;

        if !status.is_success() {
            let msg = body
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("request failed");
            return Err(AppError::BadRequest(format!(
                "M-Team '{}' HTTP {status}: {msg}",
                self.site.code
            )));
        }

        ensure_mteam_ok(&body, &self.site.code)?;
        Ok(body)
    }
}

#[async_trait]
impl Indexer for MTeamEngine {
    fn site_id(&self) -> i64 {
        self.site.id
    }

    fn site_code(&self) -> &str {
        &self.site.code
    }

    async fn search(&self, query: &SearchQuery) -> AppResult<Vec<TorrentItem>> {
        let mode = match query.media_type {
            Some(MediaType::Movie) => "movie",
            Some(MediaType::Tv) => "tvshow",
            None => "normal",
        };
        let keyword = query
            .imdb_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or_else(|| query.keyword.as_deref().map(str::trim).filter(|s| !s.is_empty()))
            .unwrap_or("");

        let payload = json!({
            "mode": mode,
            "keyword": keyword,
            "pageNumber": 1,
            "pageSize": 50,
            "visible": 1
        });

        let body = self.post_json("/api/torrent/search", &payload).await?;
        parse_mteam_search_response(self.site.id, &self.site.code, &self.site.domain, &body)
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
                    "M-Team '{}' RSS fetch failed: {err}",
                    self.site.code
                ))
            })?;
            if !resp.status().is_success() {
                return Err(AppError::BadRequest(format!(
                    "M-Team '{}' RSS returned HTTP {}",
                    self.site.code,
                    resp.status()
                )));
            }
            let xml = resp.text().await.map_err(|e| {
                let err = e.without_url();
                AppError::Internal(anyhow::anyhow!(
                    "M-Team '{}' RSS read failed: {err}",
                    self.site.code
                ))
            })?;
            return parse_rss_xml(self.site.id, &self.site.code, &self.site.domain, &xml);
        }

        // Fall back to latest search results when no dedicated RSS URL is set.
        self.search(&SearchQuery {
            keyword: None,
            imdb_id: None,
            media_type: None,
        })
        .await
    }

    async fn fetch_torrent_bytes(&self, item: &TorrentItem) -> AppResult<Vec<u8>> {
        let token_url = self.endpoint("/api/torrent/genDlToken")?;
        let headers = self.api_headers()?;

        let dl_url = {
            let _permit = self
                .rate_limiter
                .acquire(&self.site.code, self.site.rate_limit_ms)
                .await;
            let client = self.http_clients.client(self.site.use_proxy);

            let resp = client
                .post(&token_url)
                .headers(headers)
                .query(&[("id", item.site_torrent_id.as_str())])
                .form(&[("id", item.site_torrent_id.as_str())])
                .send()
                .await
                .map_err(|e| {
                    let err = e.without_url();
                    AppError::Internal(anyhow::anyhow!(
                        "M-Team '{}' genDlToken failed: {err}",
                        self.site.code
                    ))
                })?;

            let status = resp.status();
            let body: Value = resp.json().await.map_err(|e| {
                let err = e.without_url();
                AppError::BadRequest(format!(
                    "M-Team '{}' genDlToken invalid JSON (HTTP {status}): {err}",
                    self.site.code
                ))
            })?;

            if !status.is_success() {
                return Err(AppError::BadRequest(format!(
                    "M-Team '{}' genDlToken returned HTTP {status}",
                    self.site.code
                )));
            }

            ensure_mteam_ok(&body, &self.site.code)?;
            parse_mteam_dl_token_response(&self.site.domain, &body)?
        };

        let _permit = self
            .rate_limiter
            .acquire(&self.site.code, self.site.rate_limit_ms)
            .await;
        let client = self.http_clients.client(self.site.use_proxy);
        let resp = client.get(&dl_url).send().await.map_err(|e| {
            let err = e.without_url();
            AppError::Internal(anyhow::anyhow!(
                "M-Team '{}' torrent download failed: {err}",
                self.site.code
            ))
        })?;

        if !resp.status().is_success() {
            return Err(AppError::BadRequest(format!(
                "M-Team '{}' torrent download returned HTTP {}",
                self.site.code,
                resp.status()
            )));
        }

        let bytes = resp.bytes().await.map_err(|e| {
            let err = e.without_url();
            AppError::Internal(anyhow::anyhow!(
                "M-Team '{}' failed reading torrent bytes: {err}",
                self.site.code
            ))
        })?;
        if bytes.is_empty() {
            return Err(AppError::BadRequest(format!(
                "M-Team '{}' returned empty torrent payload",
                self.site.code
            )));
        }

        Ok(bytes.to_vec())
    }

    async fn fetch_user_stats(&self) -> AppResult<SiteUserStats> {
        let body = self.post_json("/api/member/profile", &json!({})).await?;
        parse_mteam_profile_response(&body)
    }

    async fn check_health(&self) -> AppResult<SiteHealth> {
        let started = Instant::now();
        match self.fetch_user_stats().await {
            Ok(stats) => Ok(SiteHealth {
                ok: true,
                message: format!(
                    "M-Team API v2 连接正常（分享率 {:.2}，魔力 {:.1}）",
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

fn ensure_mteam_ok(body: &Value, site_code: &str) -> AppResult<()> {
    if let Some(code_val) = body.get("code") {
        let is_ok = match code_val {
            Value::String(s) => s == "0" || s.eq_ignore_ascii_case("success"),
            Value::Number(n) => n.as_i64() == Some(0),
            _ => false,
        };
        if !is_ok {
            let msg = body
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("unknown M-Team API error");
            return Err(AppError::BadRequest(format!(
                "M-Team '{site_code}' API error (code={code_val}): {msg}"
            )));
        }
    }
    Ok(())
}

/// Parse M-Team API v2 `/api/torrent/search` JSON response into `Vec<TorrentItem>`.
pub fn parse_mteam_search_response(
    site_id: i64,
    site_code: &str,
    domain: &str,
    body: &Value,
) -> AppResult<Vec<TorrentItem>> {
    ensure_mteam_ok(body, site_code)?;
    let base = domain.trim().trim_end_matches('/');

    let list_opt = body
        .get("data")
        .and_then(|d| {
            if d.is_array() {
                d.as_array()
            } else {
                d.get("data").and_then(Value::as_array)
            }
        });

    let Some(rows) = list_opt else {
        return Ok(Vec::new());
    };

    let mut items = Vec::with_capacity(rows.len());
    for row in rows {
        let Some(torrent_id) = value_as_string(row.get("id")) else {
            continue;
        };
        let title = row
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        if title.is_empty() {
            continue;
        }
        let subtitle = row
            .get("smallDescr")
            .or_else(|| row.get("subtitle"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();

        let status = row.get("status");
        let size_bytes = value_as_u64(row.get("size")).unwrap_or(0);
        let seeders = status
            .and_then(|s| value_as_u32(s.get("seeders")))
            .or_else(|| value_as_u32(row.get("seeders")))
            .unwrap_or(0);
        let leechers = status
            .and_then(|s| value_as_u32(s.get("leechers")))
            .or_else(|| value_as_u32(row.get("leechers")))
            .unwrap_or(0);

        let discount_str = status
            .and_then(|s| s.get("discount"))
            .or_else(|| row.get("discount"))
            .and_then(Value::as_str)
            .unwrap_or("NORMAL");
        let promo = parse_mteam_promo(discount_str);

        let has_hr = parse_mteam_hr(row, status);
        let imdb_id = row
            .get("imdb")
            .or_else(|| row.get("imdbUrl"))
            .or_else(|| row.get("imdbId"))
            .and_then(Value::as_str)
            .and_then(extract_imdb_id);

        let info_hash = row
            .get("infoHash")
            .or_else(|| row.get("info_hash"))
            .and_then(Value::as_str)
            .map(|s| s.trim().to_ascii_lowercase())
            .filter(|s| !s.is_empty());

        let published_at = row
            .get("createdDate")
            .or_else(|| row.get("created_at"))
            .and_then(Value::as_str)
            .and_then(parse_datetime);

        items.push(TorrentItem {
            site_id,
            site_code: site_code.to_string(),
            site_torrent_id: torrent_id.clone(),
            info_hash,
            title,
            subtitle,
            imdb_id,
            size_bytes,
            seeders,
            leechers,
            promo,
            has_hr,
            download_url: format!("{base}/api/torrent/genDlToken?id={torrent_id}"),
            details_url: Some(format!("{base}/detail/{torrent_id}")),
            published_at,
        });
    }

    Ok(items)
}

/// Parse M-Team API v2 `/api/torrent/genDlToken` response into a downloadable URL.
pub fn parse_mteam_dl_token_response(domain: &str, body: &Value) -> AppResult<String> {
    let raw = body.get("data").and_then(|d| {
        d.as_str()
            .or_else(|| d.get("url").and_then(Value::as_str))
            .or_else(|| d.get("downloadUrl").and_then(Value::as_str))
    });

    let Some(raw_url) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return Err(AppError::BadRequest(
            "M-Team genDlToken response missing download URL".to_string(),
        ));
    };

    if raw_url.contains("://") {
        Ok(raw_url.to_string())
    } else {
        let base = normalize_base_url(domain)?;
        base.join(raw_url.trim_start_matches('/'))
            .map(|u| u.to_string())
            .map_err(|e| AppError::BadRequest(format!("invalid M-Team download URL: {e}")))
    }
}

/// Parse M-Team API v2 `/api/member/profile` response into `SiteUserStats`.
pub fn parse_mteam_profile_response(body: &Value) -> AppResult<SiteUserStats> {
    ensure_mteam_ok(body, "mteam")?;
    let data = body.get("data").ok_or_else(|| {
        AppError::BadRequest("M-Team profile response missing data field".to_string())
    })?;
    let counts = data.get("memberCount").unwrap_or(data);

    let uploaded_bytes = value_as_u64(counts.get("uploaded"))
        .or_else(|| value_as_u64(counts.get("uploaded_bytes")))
        .unwrap_or(0);
    let downloaded_bytes = value_as_u64(counts.get("downloaded"))
        .or_else(|| value_as_u64(counts.get("downloaded_bytes")))
        .unwrap_or(0);

    let ratio = value_as_f64(counts.get("shareRate"))
        .or_else(|| value_as_f64(counts.get("ratio")))
        .unwrap_or_else(|| {
            if downloaded_bytes > 0 {
                uploaded_bytes as f64 / downloaded_bytes as f64
            } else {
                0.0
            }
        });

    let bonus = value_as_f64(counts.get("bonus"))
        .or_else(|| value_as_f64(data.get("bonus")))
        .unwrap_or(0.0);

    let seeding_count = value_as_u32(counts.get("seeding"))
        .or_else(|| value_as_u32(counts.get("seedingCount")))
        .or_else(|| value_as_u32(counts.get("seeding_count")))
        .unwrap_or(0);

    let seeding_bytes = value_as_u64(counts.get("seedingSize"))
        .or_else(|| value_as_u64(counts.get("seeding_bytes")))
        .unwrap_or(0);

    let hr_active_count = value_as_u32(counts.get("hrCount"))
        .or_else(|| value_as_u32(counts.get("hr_active_count")))
        .or_else(|| value_as_u32(counts.get("unreached")))
        .unwrap_or(0);

    Ok(SiteUserStats {
        uploaded_bytes,
        downloaded_bytes,
        ratio,
        bonus,
        seeding_count,
        seeding_bytes,
        hr_active_count,
    })
}

fn parse_mteam_promo(raw: &str) -> PromoType {
    match raw.trim().to_ascii_uppercase().as_str() {
        "_2X_FREE" | "2X_FREE" | "2XFREE" | "TWO_X_FREE" => PromoType::TwoXFree,
        "FREE" => PromoType::Free,
        "PERCENT_50" | "_2X_PERCENT_50" | "HALF" | "50%" => PromoType::Half,
        "_2X" | "2X" | "TWO_X" => PromoType::TwoX,
        _ => PromoType::None,
    }
}

fn parse_mteam_hr(row: &Value, status: Option<&Value>) -> bool {
    let bool_flag = |v: Option<&Value>| -> bool {
        match v {
            Some(Value::Bool(b)) => *b,
            Some(Value::String(s)) => s == "1" || s.eq_ignore_ascii_case("true"),
            Some(Value::Number(n)) => n.as_i64().unwrap_or(0) > 0,
            _ => false,
        }
    };

    if bool_flag(status.and_then(|s| s.get("hr")))
        || bool_flag(row.get("hr"))
        || bool_flag(row.get("has_hr"))
        || bool_flag(row.get("hitAndRun"))
    {
        return true;
    }

    if let Some(labels) = row.get("labelsNew").or_else(|| row.get("labels")).and_then(Value::as_array) {
        return labels.iter().any(|l| {
            l.as_str()
                .is_some_and(|s| s.eq_ignore_ascii_case("hr") || s.eq_ignore_ascii_case("h&r"))
        });
    }

    false
}

fn value_as_string(v: Option<&Value>) -> Option<String> {
    match v? {
        Value::String(s) if !s.trim().is_empty() => Some(s.trim().to_string()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

fn value_as_u64(v: Option<&Value>) -> Option<u64> {
    match v? {
        Value::Number(n) => n.as_u64().or_else(|| n.as_f64().map(|f| f.max(0.0) as u64)),
        Value::String(s) => s.trim().replace(',', "").parse::<u64>().ok(),
        _ => None,
    }
}

fn value_as_u32(v: Option<&Value>) -> Option<u32> {
    value_as_u64(v).map(|n| n.min(u32::MAX as u64) as u32)
}

fn value_as_f64(v: Option<&Value>) -> Option<f64> {
    match v? {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().replace(',', "").parse::<f64>().ok(),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_mteam_search_json_fixture() {
        let fixture = json!({
            "code": "0",
            "message": "SUCCESS",
            "data": {
                "pageNumber": "1",
                "pageSize": "50",
                "total": "2",
                "data": [
                    {
                        "id": "812345",
                        "name": "Dune.Part.Two.2024.2160p.UHD.BluRay.REMUX.HEVC.Atmos-MTeam",
                        "smallDescr": "沙丘2 / 2024 / 简繁中字 / 杜比全景声",
                        "size": "78563921920",
                        "createdDate": "2024-05-01 12:30:00",
                        "imdb": "https://www.imdb.com/title/tt15239678/",
                        "status": {
                            "seeders": "128",
                            "leechers": "14",
                            "discount": "_2X_FREE",
                            "hr": false
                        }
                    },
                    {
                        "id": "812346",
                        "name": "Shogun.2024.S01.2160p.WEB-DL.DDP5.1.Atmos.H.265-ADWeb",
                        "smallDescr": "幕府将军 第一季全 / 简繁中字",
                        "size": 42949672960_u64,
                        "createdDate": "2024-04-28 09:00:00",
                        "imdb": "tt2788316",
                        "labelsNew": ["H&R", "4K"],
                        "status": {
                            "seeders": 42,
                            "leechers": 7,
                            "discount": "FREE"
                        }
                    }
                ]
            }
        });

        let items =
            parse_mteam_search_response(7, "mteam", "https://api.m-team.cc", &fixture).unwrap();
        assert_eq!(items.len(), 2);

        assert_eq!(items[0].site_id, 7);
        assert_eq!(items[0].site_code, "mteam");
        assert_eq!(items[0].site_torrent_id, "812345");
        assert_eq!(items[0].size_bytes, 78_563_921_920);
        assert_eq!(items[0].seeders, 128);
        assert_eq!(items[0].leechers, 14);
        assert_eq!(items[0].promo, PromoType::TwoXFree);
        assert!(!items[0].has_hr);
        assert_eq!(items[0].imdb_id.as_deref(), Some("tt15239678"));
        assert!(items[0].published_at.is_some());

        assert_eq!(items[1].site_torrent_id, "812346");
        assert_eq!(items[1].promo, PromoType::Free);
        assert!(items[1].has_hr);
        assert_eq!(items[1].imdb_id.as_deref(), Some("tt2788316"));
    }

    #[test]
    fn parses_mteam_profile_and_dl_token_fixtures() {
        let profile = json!({
            "code": "0",
            "message": "SUCCESS",
            "data": {
                "id": "10001",
                "username": "cinephile",
                "memberCount": {
                    "uploaded": "10995116277760",
                    "downloaded": "1099511627776",
                    "shareRate": "10.00",
                    "bonus": "543210.5",
                    "seeding": "64",
                    "seedingSize": "2199023255552",
                    "hrCount": "0"
                }
            }
        });

        let stats = parse_mteam_profile_response(&profile).unwrap();
        assert_eq!(stats.uploaded_bytes, 10_995_116_277_760);
        assert_eq!(stats.downloaded_bytes, 1_099_511_627_776);
        assert!((stats.ratio - 10.0).abs() < 0.001);
        assert!((stats.bonus - 543_210.5).abs() < 0.01);
        assert_eq!(stats.seeding_count, 64);
        assert_eq!(stats.seeding_bytes, 2_199_023_255_552);
        assert_eq!(stats.hr_active_count, 0);

        let dl_token = json!({
            "code": "0",
            "message": "SUCCESS",
            "data": "https://dl.m-team.cc/api/torrent/dl?token=abc123"
        });
        let dl_url = parse_mteam_dl_token_response("https://api.m-team.cc", &dl_token).unwrap();
        assert_eq!(dl_url, "https://dl.m-team.cc/api/torrent/dl?token=abc123");

        let error_resp = json!({
            "code": "401",
            "message": "Invalid API key"
        });
        assert!(parse_mteam_profile_response(&error_resp).is_err());
    }

    #[tokio::test]
    async fn mteam_engine_end_to_end_against_local_mock() {
        use axum::http::HeaderMap as AxumHeaders;
        use axum::routing::{get, post};
        use axum::{Json, Router};

        let app = Router::new()
            .route(
                "/api/torrent/search",
                post(|headers: AxumHeaders, Json(body): Json<Value>| async move {
                    assert_eq!(
                        headers.get("x-api-key").and_then(|v| v.to_str().ok()),
                        Some("test-mteam-key")
                    );
                    assert_eq!(body["mode"], "movie");
                    assert_eq!(body["keyword"], "tt15239678");
                    Json(json!({
                        "code": "0",
                        "message": "SUCCESS",
                        "data": {
                            "data": [{
                                "id": "9001",
                                "name": "Dune.Part.Two.2024.2160p.REMUX-MTeam",
                                "smallDescr": "沙丘2 / 简繁中字",
                                "size": "50000000000",
                                "imdb": "tt15239678",
                                "status": {
                                    "seeders": "88",
                                    "leechers": "3",
                                    "discount": "FREE"
                                }
                            }]
                        }
                    }))
                }),
            )
            .route(
                "/api/torrent/genDlToken",
                post(|headers: AxumHeaders| async move {
                    assert_eq!(
                        headers.get("x-api-key").and_then(|v| v.to_str().ok()),
                        Some("test-mteam-key")
                    );
                    Json(json!({
                        "code": "0",
                        "message": "SUCCESS",
                        "data": "/dl/9001.torrent"
                    }))
                }),
            )
            .route("/dl/9001.torrent", get(|| async { b"d8:announce4:test4:infod4:name4:duneee".to_vec() }))
            .route(
                "/api/member/profile",
                post(|headers: AxumHeaders| async move {
                    assert_eq!(
                        headers.get("x-api-key").and_then(|v| v.to_str().ok()),
                        Some("test-mteam-key")
                    );
                    Json(json!({
                        "code": "0",
                        "message": "SUCCESS",
                        "data": {
                            "memberCount": {
                                "uploaded": "5000",
                                "downloaded": "1000",
                                "shareRate": "5.0",
                                "bonus": "1234.5",
                                "seeding": "12",
                                "seedingSize": "9999"
                            }
                        }
                    }))
                }),
            );

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let site = SiteConfig {
            id: 10,
            code: "mteam_mock".to_string(),
            name: "M-Team Mock".to_string(),
            engine: "mteam".to_string(),
            template_id: None,
            domain: format!("http://{addr}"),
            rss_url: None,
            cookie: None,
            api_key: Some("test-mteam-key".to_string()),
            passkey: None,
            use_proxy: false,
            rate_limit_ms: 500,
            priority: 10,
            allow_hr: false,
            enabled: true,
        };
        let http = Arc::new(HttpClients::new(None).unwrap());
        let rl = Arc::new(SiteRateLimiter::new());
        let engine = MTeamEngine::new(site, http, rl);

        let results = engine
            .search(&SearchQuery {
                keyword: Some("Dune".to_string()),
                imdb_id: Some("tt15239678".to_string()),
                media_type: Some(MediaType::Movie),
            })
            .await
            .unwrap();
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].site_torrent_id, "9001");
        assert_eq!(results[0].promo, PromoType::Free);

        let bytes = engine.fetch_torrent_bytes(&results[0]).await.unwrap();
        assert!(bytes.starts_with(b"d8:announce"));

        let health = engine.check_health().await.unwrap();
        assert!(health.ok);

        server.abort();
    }
}
