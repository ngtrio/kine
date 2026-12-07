use std::sync::{Arc, OnceLock};
use std::time::Instant;

use async_trait::async_trait;
use chrono::{DateTime, NaiveDateTime, Utc};
use quick_xml::Reader as XmlReader;
use quick_xml::events::Event as XmlEvent;
use regex::Regex;
use reqwest::header::{COOKIE, HeaderMap, HeaderValue, REFERER};
use scraper::{ElementRef, Html, Selector};
use url::Url;

use crate::domain::{Indexer, MediaType, PromoType, SearchQuery, SiteHealth, SiteUserStats, TorrentItem};
use crate::error::{AppError, AppResult};
use crate::http::HttpClients;
use crate::indexer::rate_limit::SiteRateLimiter;
use crate::indexer::registry::SiteConfig;
use crate::indexer::templates::{SiteTemplate, TemplateUserStats};

/// Declarative TOML-driven NexusPHP PT site indexer.
pub struct NexusPhpEngine {
    site: SiteConfig,
    template: SiteTemplate,
    http_clients: Arc<HttpClients>,
    rate_limiter: Arc<SiteRateLimiter>,
}

impl NexusPhpEngine {
    pub fn new(
        site: SiteConfig,
        template: SiteTemplate,
        http_clients: Arc<HttpClients>,
        rate_limiter: Arc<SiteRateLimiter>,
    ) -> Self {
        Self {
            site,
            template,
            http_clients,
            rate_limiter,
        }
    }

    fn base_url(&self) -> AppResult<Url> {
        normalize_base_url(&self.site.domain)
    }

    fn auth_headers(&self) -> AppResult<HeaderMap> {
        let mut headers = HeaderMap::new();
        if let Some(ref cookie) = self.site.cookie
            && !cookie.trim().is_empty()
        {
            let val = HeaderValue::from_str(cookie.trim())
                .map_err(|e| AppError::BadRequest(format!("invalid site cookie header: {e}")))?;
            headers.insert(COOKIE, val);
        }
        if let Ok(referer) = HeaderValue::from_str(self.site.domain.trim()) {
            headers.insert(REFERER, referer);
        }
        Ok(headers)
    }

    async fn get_text(&self, url: &Url) -> AppResult<(Url, String)> {
        let _permit = self
            .rate_limiter
            .acquire(&self.site.code, self.site.rate_limit_ms)
            .await;
        let client = self.http_clients.client(self.site.use_proxy);
        let headers = self.auth_headers()?;

        let resp = client
            .get(url.clone())
            .headers(headers)
            .send()
            .await
            .map_err(|e| {
                let err = e.without_url();
                AppError::Internal(anyhow::anyhow!(
                    "site '{}' request failed: {err}",
                    self.site.code
                ))
            })?;

        let status = resp.status();
        let final_url = resp.url().clone();
        let body = resp.text().await.map_err(|e| {
            let err = e.without_url();
            AppError::Internal(anyhow::anyhow!(
                "site '{}' failed to read response body: {err}",
                self.site.code
            ))
        })?;

        if !status.is_success() {
            return Err(AppError::BadRequest(format!(
                "site '{}' returned HTTP {}",
                self.site.code, status
            )));
        }

        if looks_like_login_page(&final_url, &body) {
            return Err(AppError::BadRequest(format!(
                "site '{}' requires login (Cookie expired or missing)",
                self.site.code
            )));
        }

        Ok((final_url, body))
    }

    /// Fetch `usercp.php` and extract the user's passkey using the template's regex.
    pub async fn fetch_passkey(&self) -> AppResult<Option<String>> {
        let base = self.base_url()?;
        let usercp_url = base
            .join(self.template.user_stats.usercp_path.trim_start_matches('/'))
            .map_err(|e| AppError::BadRequest(format!("invalid usercp URL: {e}")))?;
        let (_, html) = self.get_text(&usercp_url).await?;
        Ok(extract_passkey_from_html(
            &html,
            &self.template.user_stats.passkey_regex,
        ))
    }

    fn build_search_url(&self, query: &SearchQuery) -> AppResult<Url> {
        let base = self.base_url()?;
        let mut url = base
            .join(self.template.search.path.trim_start_matches('/'))
            .map_err(|e| AppError::BadRequest(format!("invalid search path: {e}")))?;

        {
            let mut pairs = url.query_pairs_mut();
            for (k, v) in &self.template.search.extra_params {
                if !k.trim().is_empty() {
                    pairs.append_pair(k.trim(), v.trim());
                }
            }

            if let Some(ref imdb) = query.imdb_id
                && !imdb.trim().is_empty()
            {
                let imdb_val = if let Some(prefix) = self
                    .template
                    .search
                    .imdb_prefix
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    let trimmed = imdb.trim();
                    let digits = trimmed
                        .strip_prefix("tt")
                        .or_else(|| trimmed.strip_prefix("TT"))
                        .unwrap_or(trimmed);
                    format!("{prefix}{digits}")
                } else {
                    imdb.trim().to_string()
                };
                pairs.append_pair(&self.template.search.keyword_param, &imdb_val);
                if !self.template.search.area_param.is_empty() {
                    pairs.append_pair(
                        &self.template.search.area_param,
                        &self.template.search.imdb_area,
                    );
                }
            } else if let Some(ref kw) = query.keyword
                && !kw.trim().is_empty()
            {
                pairs.append_pair(&self.template.search.keyword_param, kw.trim());
                if !self.template.search.area_param.is_empty() {
                    pairs.append_pair(
                        &self.template.search.area_param,
                        &self.template.search.title_area,
                    );
                }
            }

            if !self.template.search.include_dead_param.is_empty() {
                pairs.append_pair(
                    &self.template.search.include_dead_param,
                    &self.template.search.include_dead_value,
                );
            }

            let cats: &[String] = match query.media_type {
                Some(MediaType::Movie) => &self.template.categories.movie,
                Some(MediaType::Tv) => &self.template.categories.tv,
                None => &[],
            };
            let prefix = &self.template.search.category_prefix;
            for cat in cats {
                pairs.append_pair(&format!("{prefix}{cat}"), "1");
            }
        }

        Ok(url)
    }

    fn build_rss_url(&self) -> AppResult<Url> {
        if let Some(ref custom_rss) = self.site.rss_url
            && !custom_rss.trim().is_empty()
        {
            let mut resolved = custom_rss.trim().to_string();
            if let Some(ref passkey) = self.site.passkey {
                resolved = resolved.replace("{passkey}", passkey.trim());
            }
            return Url::parse(&resolved)
                .map_err(|e| AppError::BadRequest(format!("invalid site rss_url: {e}")));
        }

        let base = self.base_url()?;
        let mut url = base
            .join(self.template.rss.path.trim_start_matches('/'))
            .map_err(|e| AppError::BadRequest(format!("invalid rss path: {e}")))?;

        if !self.template.rss.default_query.trim().is_empty() {
            url.set_query(Some(self.template.rss.default_query.trim()));
        }

        if let Some(ref passkey) = self.site.passkey
            && !passkey.trim().is_empty()
            && !url_has_query_key(&url, "passkey")
        {
            url.query_pairs_mut().append_pair("passkey", passkey.trim());
        }

        Ok(url)
    }
}

#[async_trait]
impl Indexer for NexusPhpEngine {
    fn site_id(&self) -> i64 {
        self.site.id
    }

    fn site_code(&self) -> &str {
        &self.site.code
    }

    async fn search(&self, query: &SearchQuery) -> AppResult<Vec<TorrentItem>> {
        let url = self.build_search_url(query)?;
        let (_, html) = self.get_text(&url).await?;
        parse_search_html(
            self.site.id,
            &self.site.code,
            &self.site.domain,
            &self.template,
            &html,
        )
    }

    async fn fetch_rss(&self) -> AppResult<Vec<TorrentItem>> {
        let url = self.build_rss_url()?;
        let _permit = self
            .rate_limiter
            .acquire(&self.site.code, self.site.rate_limit_ms)
            .await;
        let client = self.http_clients.client(self.site.use_proxy);
        let headers = self.auth_headers()?;

        let resp = client
            .get(url)
            .headers(headers)
            .send()
            .await
            .map_err(|e| {
                let err = e.without_url();
                AppError::Internal(anyhow::anyhow!(
                    "site '{}' RSS fetch failed: {err}",
                    self.site.code
                ))
            })?;

        if !resp.status().is_success() {
            return Err(AppError::BadRequest(format!(
                "site '{}' RSS returned HTTP {}",
                self.site.code,
                resp.status()
            )));
        }

        let xml = resp.text().await.map_err(|e| {
            let err = e.without_url();
            AppError::Internal(anyhow::anyhow!(
                "site '{}' RSS body read failed: {err}",
                self.site.code
            ))
        })?;

        parse_rss_xml(self.site.id, &self.site.code, &self.site.domain, &xml)
    }

    async fn fetch_torrent_bytes(&self, item: &TorrentItem) -> AppResult<Vec<u8>> {
        let base = self.base_url()?;
        let mut dl_url = if item.download_url.contains("://") {
            Url::parse(&item.download_url)
                .map_err(|e| AppError::BadRequest(format!("invalid download_url: {e}")))?
        } else {
            base.join(item.download_url.trim_start_matches('/'))
                .map_err(|e| AppError::BadRequest(format!("invalid relative download_url: {e}")))?
        };

        // Attach passkey only on the outbound download request; never persist passkey in TorrentItem.
        static DL_ID_PATH_RE: OnceLock<Regex> = OnceLock::new();
        let dl_id_re = DL_ID_PATH_RE.get_or_init(|| Regex::new(r"^/dl/(\d+)/?$").unwrap());
        let dl_path = dl_url.path().to_string();
        if let Some(caps) = dl_id_re.captures(&dl_path) {
            let passkey = match self
                .site
                .passkey
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                Some(pk) => Some(pk.to_string()),
                None => self.fetch_passkey().await.ok().flatten(),
            };
            if let Some(pk) = passkey {
                dl_url.set_path(&format!("/dl/{}/{pk}", &caps[1]));
            }
        } else if dl_path.starts_with("/dl/")
            || (dl_path.to_ascii_lowercase().ends_with("rssdd.php")
                && url_has_query_key(&dl_url, "par"))
        {
            // Path-token or TTG RSS `par` download link; do not append `?passkey=`.
        } else if let Some(ref passkey) = self.site.passkey
            && !passkey.trim().is_empty()
            && !url_has_query_key(&dl_url, "passkey")
        {
            dl_url
                .query_pairs_mut()
                .append_pair("passkey", passkey.trim());
        }

        let _permit = self
            .rate_limiter
            .acquire(&self.site.code, self.site.rate_limit_ms)
            .await;
        let client = self.http_clients.client(self.site.use_proxy);
        let headers = self.auth_headers()?;

        let resp = client
            .get(dl_url)
            .headers(headers)
            .send()
            .await
            .map_err(|e| {
                let err = e.without_url();
                AppError::Internal(anyhow::anyhow!(
                    "site '{}' torrent download failed: {err}",
                    self.site.code
                ))
            })?;

        if !resp.status().is_success() {
            return Err(AppError::BadRequest(format!(
                "site '{}' torrent download returned HTTP {}",
                self.site.code,
                resp.status()
            )));
        }

        let content_type = resp
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_ascii_lowercase();

        let bytes = resp.bytes().await.map_err(|e| {
            let err = e.without_url();
            AppError::Internal(anyhow::anyhow!(
                "site '{}' failed to read torrent bytes: {err}",
                self.site.code
            ))
        })?;

        if bytes.is_empty() {
            return Err(AppError::BadRequest(format!(
                "site '{}' returned empty torrent payload",
                self.site.code
            )));
        }

        if content_type.contains("text/html") || looks_like_html_bytes(&bytes) {
            return Err(AppError::BadRequest(format!(
                "site '{}' returned HTML instead of a .torrent file (Cookie/Passkey may be invalid)",
                self.site.code
            )));
        }

        Ok(bytes.to_vec())
    }

    async fn fetch_user_stats(&self) -> AppResult<SiteUserStats> {
        let base = self.base_url()?;
        let usercp_url = base
            .join(self.template.user_stats.usercp_path.trim_start_matches('/'))
            .map_err(|e| AppError::BadRequest(format!("invalid usercp URL: {e}")))?;

        let (_, html) = self.get_text(&usercp_url).await?;
        parse_user_stats_html_with_config(&html, &self.template.user_stats)
    }

    async fn check_health(&self) -> AppResult<SiteHealth> {
        let started = Instant::now();
        match self.fetch_user_stats().await {
            Ok(stats) => Ok(SiteHealth {
                ok: true,
                message: format!(
                    "连接正常（分享率 {:.2}，魔力 {:.1}）",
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

/// Parse NexusPHP search HTML into `TorrentItem`s using the site's declarative TOML selectors.
pub fn parse_search_html(
    site_id: i64,
    site_code: &str,
    domain: &str,
    template: &SiteTemplate,
    html: &str,
) -> AppResult<Vec<TorrentItem>> {
    let base_url = normalize_base_url(domain)?;
    let doc = Html::parse_document(html);

    let selectors = template.selectors.as_ref().ok_or_else(|| {
        AppError::BadRequest(format!(
            "站点模板 '{}' 缺少 [selectors] 配置，无法按 NexusPHP 解析",
            template.meta.id
        ))
    })?;

    let row_sel = parse_selector(&selectors.row, "selectors.row")?;
    let title_sel = parse_selector(&selectors.title, "selectors.title")?;
    let subtitle_sel = parse_opt_selector(selectors.subtitle.as_deref(), "selectors.subtitle")?;
    let details_sel = parse_selector(&selectors.details_link, "selectors.details_link")?;
    let download_sel =
        parse_opt_selector(selectors.download_link.as_deref(), "selectors.download_link")?;
    let imdb_sel = parse_opt_selector(selectors.imdb_link.as_deref(), "selectors.imdb_link")?;
    let size_sel = parse_selector(&selectors.size, "selectors.size")?;
    let seeders_sel = parse_selector(&selectors.seeders, "selectors.seeders")?;
    let leechers_sel = parse_selector(&selectors.leechers, "selectors.leechers")?;
    let pubdate_sel = parse_opt_selector(selectors.pubdate.as_deref(), "selectors.pubdate")?;

    let free_sel = parse_opt_selector(template.promo.free.as_deref(), "promo.free")?;
    let two_x_free_sel =
        parse_opt_selector(template.promo.two_x_free.as_deref(), "promo.two_x_free")?;
    let half_sel = parse_opt_selector(template.promo.half.as_deref(), "promo.half")?;
    let two_x_sel = parse_opt_selector(template.promo.two_x.as_deref(), "promo.two_x")?;
    let hr_sel = parse_opt_selector(template.promo.hr.as_deref(), "promo.hr")?;

    let mut items = Vec::new();

    for row in doc.select(&row_sel) {
        let Some(details_el) = row.select(&details_sel).next() else {
            continue;
        };
        let Some(details_href) = details_el.value().attr("href") else {
            continue;
        };
        let details_url = resolve_url(&base_url, details_href);

        let dl_href = download_sel
            .as_ref()
            .and_then(|sel| row.select(sel).next())
            .and_then(|el| el.value().attr("href"));

        let site_torrent_id = extract_torrent_id_from_url(details_href)
            .or_else(|| dl_href.and_then(extract_torrent_id_from_url))
            .or_else(|| {
                row.value()
                    .attr("id")
                    .map(str::trim)
                    .filter(|id| !id.is_empty() && id.chars().all(|c| c.is_ascii_digit()))
                    .map(ToOwned::to_owned)
            });
        let Some(site_torrent_id) = site_torrent_id else {
            continue;
        };

        let mut title = extract_title(&row, &title_sel, &details_el);
        if title.is_empty() {
            continue;
        }

        let mut subtitle = subtitle_sel
            .as_ref()
            .and_then(|sel| row.select(sel).next())
            .map(|el| extract_subtitle(&el, &details_sel, &title))
            .unwrap_or_default();

        if selectors.swap_cjk_title
            && !subtitle.is_empty()
            && looks_like_release_name_vs_cjk(&title, &subtitle)
        {
            std::mem::swap(&mut title, &mut subtitle);
        }

        let raw_download_url = match dl_href {
            Some(href) => resolve_url(&base_url, href),
            None => resolve_url(&base_url, &format!("download.php?id={site_torrent_id}")),
        };
        let download_url = strip_passkey_from_url(&raw_download_url);

        let imdb_id = imdb_sel
            .as_ref()
            .and_then(|sel| row.select(sel).next())
            .and_then(|el| {
                el.value()
                    .attr("href")
                    .and_then(extract_imdb_id)
                    .or_else(|| el.value().attr("class").and_then(extract_imdb_id_from_class))
                    .or_else(|| extract_imdb_id(&collect_text(&el)))
            })
            .or_else(|| extract_imdb_id(&row.html()));

        let size_bytes = row
            .select(&size_sel)
            .next()
            .map(|el| parse_size_bytes(&collect_text(&el)))
            .unwrap_or(0);

        let (seeders, leechers) = if selectors.seeders.trim() == selectors.leechers.trim() {
            row.select(&seeders_sel)
                .next()
                .map(|el| parse_seeders_leechers_pair(&collect_text(&el)))
                .unwrap_or((0, 0))
        } else {
            let s = row
                .select(&seeders_sel)
                .next()
                .map(|el| parse_u32_count(&collect_text(&el)))
                .unwrap_or(0);
            let l = row
                .select(&leechers_sel)
                .next()
                .map(|el| parse_u32_count(&collect_text(&el)))
                .unwrap_or(0);
            (s, l)
        };

        let published_at = pubdate_sel
            .as_ref()
            .and_then(|sel| row.select(sel).next())
            .and_then(|el| {
                el.value()
                    .attr("title")
                    .and_then(parse_datetime)
                    .or_else(|| parse_datetime(&collect_text(&el)))
            });

        let is_free = matches_opt(&row, &free_sel);
        let is_two_x = matches_opt(&row, &two_x_sel);
        let promo = if matches_opt(&row, &two_x_free_sel) || (is_free && is_two_x) {
            PromoType::TwoXFree
        } else if is_free {
            PromoType::Free
        } else if matches_opt(&row, &half_sel) {
            PromoType::Half
        } else if is_two_x {
            PromoType::TwoX
        } else {
            PromoType::None
        };

        let has_hr = matches_opt(&row, &hr_sel);

        items.push(TorrentItem {
            site_id,
            site_code: site_code.to_string(),
            site_torrent_id,
            info_hash: None,
            title,
            subtitle,
            imdb_id,
            size_bytes,
            seeders,
            leechers,
            promo,
            has_hr,
            download_url,
            details_url: Some(details_url),
            published_at,
        });
    }

    Ok(items)
}

/// Parse standard NexusPHP / PT RSS 2.0 XML feed using `quick-xml`.
pub fn parse_rss_xml(
    site_id: i64,
    site_code: &str,
    domain: &str,
    xml: &str,
) -> AppResult<Vec<TorrentItem>> {
    let base_url = normalize_base_url(domain)?;
    let mut reader = XmlReader::from_str(xml);
    reader.config_mut().trim_text(true);

    let mut items = Vec::new();
    let mut buf = Vec::new();
    let mut in_item = false;
    let mut current_tag = String::new();

    let mut title = String::new();
    let mut link = String::new();
    let mut guid = String::new();
    let mut description = String::new();
    let mut pub_date = String::new();
    let mut enclosure_url = String::new();
    let mut enclosure_length: u64 = 0;
    let mut seeders: Option<u32> = None;
    let mut leechers: Option<u32> = None;

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(XmlEvent::Start(e)) => {
                let name = String::from_utf8_lossy(e.local_name().as_ref()).to_ascii_lowercase();
                if name == "item" {
                    in_item = true;
                    title.clear();
                    link.clear();
                    guid.clear();
                    description.clear();
                    pub_date.clear();
                    enclosure_url.clear();
                    enclosure_length = 0;
                    seeders = None;
                    leechers = None;
                    current_tag.clear();
                } else if in_item {
                    if name == "enclosure" {
                        extract_enclosure_attrs(&e, &mut enclosure_url, &mut enclosure_length);
                    } else if name == "attr" {
                        extract_torznab_peer_attrs(&e, &mut seeders, &mut leechers);
                    }
                    current_tag = name;
                }
            }
            Ok(XmlEvent::Empty(e)) => {
                if in_item {
                    let name =
                        String::from_utf8_lossy(e.local_name().as_ref()).to_ascii_lowercase();
                    if name == "enclosure" {
                        extract_enclosure_attrs(&e, &mut enclosure_url, &mut enclosure_length);
                    } else if name == "attr" {
                        extract_torznab_peer_attrs(&e, &mut seeders, &mut leechers);
                    }
                }
            }
            Ok(XmlEvent::Text(e)) => {
                if in_item && !current_tag.is_empty() {
                    let decoded = e
                        .decode()
                        .map(|s| {
                            quick_xml::escape::unescape(&s)
                                .map(|u| u.into_owned())
                                .unwrap_or_else(|_| s.into_owned())
                        })
                        .unwrap_or_default();
                    append_rss_field(
                        &current_tag,
                        &decoded,
                        &mut title,
                        &mut link,
                        &mut guid,
                        &mut description,
                        &mut pub_date,
                        &mut seeders,
                        &mut leechers,
                    );
                }
            }
            Ok(XmlEvent::CData(e)) => {
                if in_item && !current_tag.is_empty() {
                    let text = String::from_utf8_lossy(e.as_ref());
                    append_rss_field(
                        &current_tag,
                        &text,
                        &mut title,
                        &mut link,
                        &mut guid,
                        &mut description,
                        &mut pub_date,
                        &mut seeders,
                        &mut leechers,
                    );
                }
            }
            Ok(XmlEvent::End(e)) => {
                let name = String::from_utf8_lossy(e.local_name().as_ref()).to_ascii_lowercase();
                if name == "item" && in_item {
                    in_item = false;
                    current_tag.clear();

                    if let Some(item) = build_rss_torrent_item(
                        site_id,
                        site_code,
                        &base_url,
                        &title,
                        &link,
                        &guid,
                        &description,
                        &pub_date,
                        &enclosure_url,
                        enclosure_length,
                        seeders,
                        leechers,
                    ) {
                        items.push(item);
                    }
                } else if in_item && current_tag == name {
                    current_tag.clear();
                }
            }
            Ok(XmlEvent::Eof) => break,
            Err(e) => {
                return Err(AppError::BadRequest(format!(
                    "failed to parse RSS XML for '{site_code}': {e}"
                )));
            }
            _ => {}
        }
        buf.clear();
    }

    Ok(items)
}

fn extract_enclosure_attrs(
    e: &quick_xml::events::BytesStart<'_>,
    enclosure_url: &mut String,
    enclosure_length: &mut u64,
) {
    for attr in e.attributes().flatten() {
        let key = String::from_utf8_lossy(attr.key.local_name().as_ref()).to_ascii_lowercase();
        let val = attr
            .unescape_value()
            .map(|v| v.into_owned())
            .unwrap_or_else(|_| String::from_utf8_lossy(&attr.value).into_owned());
        match key.as_str() {
            "url" => *enclosure_url = val,
            "length" => {
                if let Ok(len) = val.trim().parse::<u64>() {
                    *enclosure_length = len;
                }
            }
            _ => {}
        }
    }
}

fn extract_torznab_peer_attrs(
    e: &quick_xml::events::BytesStart<'_>,
    seeders: &mut Option<u32>,
    leechers: &mut Option<u32>,
) {
    let mut attr_name = None;
    let mut attr_val = None;
    for attr in e.attributes().flatten() {
        let key = String::from_utf8_lossy(attr.key.local_name().as_ref()).to_ascii_lowercase();
        let val = attr
            .unescape_value()
            .map(|v| v.into_owned())
            .unwrap_or_else(|_| String::from_utf8_lossy(&attr.value).into_owned());
        match key.as_str() {
            "name" => attr_name = Some(val.to_ascii_lowercase()),
            "value" => attr_val = Some(val),
            _ => {}
        }
    }
    if let (Some(name), Some(val)) = (attr_name, attr_val) {
        match name.as_str() {
            "seeders" => {
                if let Ok(n) = val.trim().replace(',', "").parse::<u32>() {
                    *seeders = Some(n);
                }
            }
            "leechers" | "peers" => {
                if let Ok(n) = val.trim().replace(',', "").parse::<u32>() {
                    *leechers = Some(n);
                }
            }
            _ => {}
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn append_rss_field(
    tag: &str,
    text: &str,
    title: &mut String,
    link: &mut String,
    guid: &mut String,
    description: &mut String,
    pub_date: &mut String,
    seeders: &mut Option<u32>,
    leechers: &mut Option<u32>,
) {
    match tag {
        "title" => title.push_str(text),
        "link" => link.push_str(text),
        "guid" => guid.push_str(text),
        "description" => description.push_str(text),
        "pubdate" => pub_date.push_str(text),
        "seeders" => {
            if let Ok(n) = text.trim().replace(',', "").parse::<u32>() {
                *seeders = Some(n);
            }
        }
        "leechers" => {
            if let Ok(n) = text.trim().replace(',', "").parse::<u32>() {
                *leechers = Some(n);
            }
        }
        _ => {}
    }
}

#[allow(clippy::too_many_arguments)]
fn build_rss_torrent_item(
    site_id: i64,
    site_code: &str,
    base_url: &Url,
    raw_title: &str,
    link: &str,
    guid: &str,
    description: &str,
    pub_date: &str,
    enclosure_url: &str,
    enclosure_length: u64,
    seeders: Option<u32>,
    leechers: Option<u32>,
) -> Option<TorrentItem> {
    let trimmed_title = raw_title.trim();
    if trimmed_title.is_empty() {
        return None;
    }

    let (clean_title, extracted_sub, title_size) = split_rss_title(trimmed_title);
    let details_url = if link.trim().is_empty() {
        None
    } else {
        Some(resolve_url(base_url, link.trim()))
    };

    let raw_dl = if !enclosure_url.trim().is_empty() {
        resolve_url(base_url, enclosure_url.trim())
    } else if !link.trim().is_empty() {
        resolve_url(base_url, link.trim())
    } else {
        return None;
    };
    let download_url = strip_passkey_from_url(&raw_dl);

    let site_torrent_id = extract_torrent_id_from_url(link)
        .or_else(|| extract_torrent_id_from_url(enclosure_url))
        .or_else(|| {
            let g = guid.trim();
            if !g.is_empty() {
                Some(g.to_string())
            } else {
                None
            }
        })?;

    let info_hash = extract_info_hash(guid);
    let imdb_id = extract_imdb_id(description).or_else(|| extract_imdb_id(trimmed_title));
    let size_bytes = if enclosure_length > 0 {
        enclosure_length
    } else {
        title_size.unwrap_or(0)
    };

    let subtitle = if !extracted_sub.is_empty() {
        extracted_sub
    } else {
        extract_plain_text_snippet(description)
    };

    let combined_lower = format!("{} {}", trimmed_title, description).to_ascii_lowercase();
    let promo = if combined_lower.contains("2xfree") || combined_lower.contains("2x free") {
        PromoType::TwoXFree
    } else if combined_lower.contains("[free]") || combined_lower.contains("pro_free") {
        PromoType::Free
    } else if combined_lower.contains("50%") || combined_lower.contains("pro_50pctdown") {
        PromoType::Half
    } else if combined_lower.contains("[2x]") || combined_lower.contains("pro_2up") {
        PromoType::TwoX
    } else {
        PromoType::None
    };

    let has_hr = combined_lower.contains("hitandrun")
        || combined_lower.contains("h&r")
        || combined_lower.contains("[hr]");

    Some(TorrentItem {
        site_id,
        site_code: site_code.to_string(),
        site_torrent_id,
        info_hash,
        title: clean_title,
        subtitle,
        imdb_id,
        size_bytes,
        // Fresh RSS releases have at least the uploader seeding when XML omits peer counts.
        seeders: seeders.unwrap_or(1),
        leechers: leechers.unwrap_or(0),
        promo,
        has_hr,
        download_url,
        details_url,
        published_at: parse_datetime(pub_date.trim()),
    })
}

/// Extract a 32-char (or template-defined) NexusPHP passkey from `usercp.php` HTML.
pub fn extract_passkey_from_html(html: &str, passkey_regex: &str) -> Option<String> {
    if !passkey_regex.trim().is_empty()
        && let Ok(re) = Regex::new(passkey_regex)
        && let Some(caps) = re.captures(html)
        && let Some(m) = caps.get(1)
    {
        let pk = m.as_str().trim();
        if !pk.is_empty() {
            return Some(pk.to_string());
        }
    }

    static FALLBACK_RE: OnceLock<Regex> = OnceLock::new();
    let fallback = FALLBACK_RE.get_or_init(|| {
        Regex::new(r"(?is)(?:passkey|密钥|密鑰)(?:<[^>]+>|[^a-f0-9]){0,40}([a-f0-9]{32})\b")
            .unwrap()
    });
    fallback
        .captures(html)
        .and_then(|c| c.get(1))
        .map(|m| m.as_str().to_string())
}

/// Parse user statistics (upload, download, ratio, bonus, seeding, H&R) from NexusPHP HTML
/// using default label matching.
pub fn parse_user_stats_html(html: &str) -> AppResult<SiteUserStats> {
    parse_user_stats_html_with_config(html, &TemplateUserStats::default())
}

/// Parse user statistics from NexusPHP HTML using optional template CSS selectors and bonus aliases,
/// falling back to generic text label matching.
pub fn parse_user_stats_html_with_config(
    html: &str,
    cfg: &TemplateUserStats,
) -> AppResult<SiteUserStats> {
    let lower = html.to_ascii_lowercase();
    if (lower.contains("takelogin.php") || lower.contains("name=\"password\""))
        && !lower.contains("info_block")
        && !lower.contains("usercp.php")
        && !lower.contains("logout.php")
    {
        return Err(AppError::BadRequest(
            "NexusPHP Cookie 已失效或需要重新登录".to_string(),
        ));
    }

    let doc = Html::parse_document(html);
    let full_text = normalize_whitespace(&doc.root_element().text().collect::<Vec<_>>().join(" "));

    let parsed_uploaded = extract_selector_size(&doc, cfg.uploaded_selector.as_deref())
        .or_else(|| extract_labeled_size(&full_text, &["上传量", "上傳量", "Uploaded", "上传"]));
    let uploaded_bytes = parsed_uploaded.unwrap_or(0);

    let parsed_downloaded = extract_selector_size(&doc, cfg.downloaded_selector.as_deref())
        .or_else(|| extract_labeled_size(&full_text, &["下载量", "下載量", "Downloaded", "下载"]));
    let downloaded_bytes = parsed_downloaded.unwrap_or(0);

    let parsed_ratio = extract_selector_ratio(&doc, cfg.ratio_selector.as_deref())
        .or_else(|| extract_labeled_ratio(&full_text, &["分享率", "Ratio"]));
    let ratio = match parsed_ratio {
        Some(r) => r,
        None if downloaded_bytes > 0 => uploaded_bytes as f64 / downloaded_bytes as f64,
        None => 0.0,
    };

    let mut bonus_labels: Vec<&str> = cfg
        .bonus_labels
        .iter()
        .map(String::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    bonus_labels.extend(["魔力值", "魔力", "Bonus", "Karma"]);

    let parsed_bonus = extract_selector_float(&doc, cfg.bonus_selector.as_deref())
        .or_else(|| extract_labeled_float(&full_text, &bonus_labels));
    let bonus = parsed_bonus.unwrap_or(0.0);

    let seeding_count = extract_selector_seeding(&doc, cfg.seeding_selector.as_deref())
        .or_else(|| extract_labeled_u32(&full_text, &["当前做种", "做种数", "做种中", "Seeding"]))
        .or_else(|| extract_arrowup_seeding_count(html))
        .unwrap_or(0);

    let seeding_bytes = extract_selector_size(&doc, cfg.seeding_bytes_selector.as_deref())
        .or_else(|| extract_labeled_size(&full_text, &["做种体积", "当前做种体积", "Seeding Size"]))
        .unwrap_or(0);

    let hr_active_count = extract_selector_u32(&doc, cfg.hr_selector.as_deref())
        .or_else(|| extract_labeled_u32(&full_text, &["活跃H&R", "当前H&R", "H&R", "HR"]))
        .unwrap_or(0);

    if parsed_uploaded.is_none()
        && parsed_downloaded.is_none()
        && parsed_bonus.is_none()
        && parsed_ratio.is_none()
        && !lower.contains("info_block")
        && !lower.contains("logout.php")
    {
        return Err(AppError::BadRequest(
            "未能从站点页面解析到用户统计信息，请检查 Cookie 或模板配置".to_string(),
        ));
    }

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

/// Parse human-readable PT size strings (`45.23 GB`, `1.2 TiB`, `850 MB`, `1,024 KB`) to bytes.
pub fn parse_size_bytes(raw: &str) -> u64 {
    parse_size_bytes_opt(raw).unwrap_or(0)
}

fn parse_size_bytes_opt(raw: &str) -> Option<u64> {
    static SIZE_RE: OnceLock<Regex> = OnceLock::new();
    let re = SIZE_RE.get_or_init(|| {
        Regex::new(r"(?i)([\d,]+(?:\.\d+)?)\s*(Ti?B|Gi?B|Mi?B|Ki?B|TB|GB|MB|KB|B)\b").unwrap()
    });

    let caps = re.captures(raw)?;
    let num_str = caps[1].replace(',', "");
    let val = num_str.parse::<f64>().ok()?;
    let unit = caps[2].to_ascii_uppercase();
    let mult: f64 = match unit.as_str() {
        "TB" | "TIB" => 1024.0 * 1024.0 * 1024.0 * 1024.0,
        "GB" | "GIB" => 1024.0 * 1024.0 * 1024.0,
        "MB" | "MIB" => 1024.0 * 1024.0,
        "KB" | "KIB" => 1024.0,
        _ => 1.0,
    };
    Some((val * mult).round().max(0.0) as u64)
}

pub fn strip_passkey_from_url(raw_url: &str) -> String {
    let Ok(mut parsed) = Url::parse(raw_url) else {
        return raw_url.to_string();
    };
    static DL_PASSKEY_PATH_RE: OnceLock<Regex> = OnceLock::new();
    let dl_re = DL_PASSKEY_PATH_RE
        .get_or_init(|| Regex::new(r"(?i)^(/dl/\d+)/[a-f0-9]{32}/?$").unwrap());
    let path = parsed.path().to_string();
    if let Some(caps) = dl_re.captures(&path) {
        parsed.set_path(&caps[1]);
    }
    let mut removed_any = false;
    let kept: Vec<(String, String)> = parsed
        .query_pairs()
        .filter(|(k, _)| {
            let kl = k.to_ascii_lowercase();
            let is_secret = kl == "passkey" || kl == "authkey" || kl == "downhash";
            if is_secret {
                removed_any = true;
            }
            !is_secret
        })
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect();

    if removed_any {
        if kept.is_empty() {
            parsed.set_query(None);
        } else {
            let mut pairs = parsed.query_pairs_mut();
            pairs.clear();
            for (k, v) in kept {
                pairs.append_pair(&k, &v);
            }
        }
    }
    parsed.to_string()
}

pub fn normalize_base_url(domain: &str) -> AppResult<Url> {
    let trimmed = domain.trim().trim_end_matches('/');
    let with_scheme = if trimmed.contains("://") {
        format!("{trimmed}/")
    } else {
        format!("https://{trimmed}/")
    };
    Url::parse(&with_scheme)
        .map_err(|e| AppError::BadRequest(format!("invalid site domain '{domain}': {e}")))
}

pub fn extract_imdb_id(raw: &str) -> Option<String> {
    static IMDB_RE: OnceLock<Regex> = OnceLock::new();
    let re = IMDB_RE.get_or_init(|| Regex::new(r"\b(tt\d{6,9})\b").unwrap());
    re.captures(raw).and_then(|c| c.get(1)).map(|m| m.as_str().to_string())
}

fn extract_imdb_id_from_class(class_attr: &str) -> Option<String> {
    static IMDB_CLASS_RE: OnceLock<Regex> = OnceLock::new();
    let re = IMDB_CLASS_RE.get_or_init(|| Regex::new(r"(?i)\bimdb_(\d{6,9})\b").unwrap());
    re.captures(class_attr)
        .and_then(|c| c.get(1))
        .map(|m| format!("tt{}", m.as_str()))
}

fn looks_like_release_name_vs_cjk(title: &str, subtitle: &str) -> bool {
    let cjk_count = |s: &str| {
        s.chars()
            .filter(|c| ('\u{4E00}'..='\u{9FFF}').contains(c))
            .count()
    };
    let ascii_alnum = |s: &str| s.chars().filter(|c| c.is_ascii_alphanumeric()).count();
    let title_cjk = cjk_count(title);
    let sub_cjk = cjk_count(subtitle);
    let sub_ascii = ascii_alnum(subtitle);
    title_cjk > 0 && sub_ascii >= 8 && sub_ascii > sub_cjk * 3
}

pub fn parse_datetime(raw: &str) -> Option<DateTime<Utc>> {
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }
    if let Ok(dt) = DateTime::parse_from_rfc3339(s) {
        return Some(dt.with_timezone(&Utc));
    }
    if let Ok(dt) = DateTime::parse_from_rfc2822(s) {
        return Some(dt.with_timezone(&Utc));
    }
    for fmt in [
        "%Y-%m-%d %H:%M:%S",
        "%Y-%m-%d%H:%M:%S",
        "%Y-%m-%d %H:%M",
        "%Y/%m/%d %H:%M:%S",
    ] {
        if let Ok(naive) = NaiveDateTime::parse_from_str(s, fmt) {
            return Some(DateTime::from_naive_utc_and_offset(naive, Utc));
        }
    }
    None
}

fn parse_selector(raw: &str, field: &str) -> AppResult<Selector> {
    Selector::parse(raw)
        .map_err(|_| AppError::BadRequest(format!("invalid CSS selector for {field}: {raw}")))
}

fn parse_opt_selector(raw: Option<&str>, field: &str) -> AppResult<Option<Selector>> {
    match raw {
        Some(s) if !s.trim().is_empty() => Ok(Some(parse_selector(s.trim(), field)?)),
        _ => Ok(None),
    }
}

fn matches_opt(el: &ElementRef<'_>, sel: &Option<Selector>) -> bool {
    sel.as_ref().is_some_and(|s| el.select(s).next().is_some())
}

fn collect_text(el: &ElementRef<'_>) -> String {
    normalize_whitespace(&el.text().collect::<Vec<_>>().join(" "))
}

fn normalize_whitespace(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn split_element_on_br(el: &ElementRef<'_>) -> Option<(String, String)> {
    fn walk(
        node: ElementRef<'_>,
        saw_br: &mut bool,
        before: &mut Vec<String>,
        after: &mut Vec<String>,
        skip_links_after_br: bool,
    ) {
        for child in node.children() {
            if let Some(elem) = child.value().as_element() {
                let tag = elem.name().to_ascii_lowercase();
                if tag == "br" {
                    *saw_br = true;
                    continue;
                }
                if let Some(child_ref) = ElementRef::wrap(child) {
                    if *saw_br && skip_links_after_br && (tag == "a" || tag == "img") {
                        continue;
                    }
                    walk(child_ref, saw_br, before, after, skip_links_after_br);
                }
            } else if let Some(txt) = child.value().as_text() {
                let cleaned = normalize_whitespace(txt);
                if !cleaned.is_empty() {
                    if *saw_br {
                        after.push(cleaned);
                    } else {
                        before.push(cleaned);
                    }
                }
            }
        }
    }

    let mut saw_br = false;
    let mut before = Vec::new();
    let mut after = Vec::new();
    walk(*el, &mut saw_br, &mut before, &mut after, true);
    if saw_br {
        Some((
            normalize_whitespace(&before.join(" ")),
            normalize_whitespace(&after.join(" ")),
        ))
    } else {
        None
    }
}

fn collect_text_before_br(el: &ElementRef<'_>) -> Option<String> {
    split_element_on_br(el).map(|(before, _)| before)
}

fn collect_text_after_br(el: &ElementRef<'_>) -> Option<String> {
    split_element_on_br(el).map(|(_, after)| after)
}

fn extract_title(row: &ElementRef<'_>, title_sel: &Selector, details_el: &ElementRef<'_>) -> String {
    let selected_text = row
        .select(title_sel)
        .next()
        .map(|el| {
            let attr_title = el.value().attr("title").map(str::trim).unwrap_or("");
            let text = collect_text_before_br(&el).unwrap_or_else(|| collect_text(&el));
            if !attr_title.is_empty() && (text.is_empty() || text.ends_with("...") || attr_title.len() > text.len()) {
                attr_title.to_string()
            } else {
                text
            }
        })
        .unwrap_or_default();

    let details_title = details_el
        .value()
        .attr("title")
        .map(str::trim)
        .unwrap_or("");
    if !details_title.is_empty()
        && (selected_text.is_empty()
            || selected_text.ends_with("...")
            || details_title.len() > selected_text.len())
    {
        return normalize_whitespace(details_title);
    }

    normalize_whitespace(&selected_text)
}

fn extract_subtitle(
    sub_el: &ElementRef<'_>,
    details_sel: &Selector,
    title: &str,
) -> String {
    // Dedicated subtitle element (e.g. div.torrent-smalldescr, h4, or TTG's `<b>Title<br/><span>Sub</span></b>`)
    if sub_el.select(details_sel).next().is_none() {
        if let Some(after) = collect_text_after_br(sub_el) {
            return after;
        }
        let text = collect_text(sub_el);
        return if text == title { String::new() } else { text };
    }

    // Standard NexusPHP `td.embedded` wraps `<a href="details.php"><b>Title</b></a><br/>Subtitle`.
    if let Some(after) = collect_text_after_br(sub_el)
        && !after.is_empty()
    {
        return after;
    }

    let full = collect_text(sub_el);
    let stripped = full.strip_prefix(title).unwrap_or(&full).trim();
    normalize_whitespace(stripped)
}

fn resolve_url(base: &Url, href: &str) -> String {
    let trimmed = href.trim();
    if trimmed.contains("://") {
        trimmed.to_string()
    } else {
        base.join(trimmed)
            .map(|u| u.to_string())
            .unwrap_or_else(|_| trimmed.to_string())
    }
}

fn extract_torrent_id_from_url(raw: &str) -> Option<String> {
    static QUERY_ID_RE: OnceLock<Regex> = OnceLock::new();
    let query_re = QUERY_ID_RE.get_or_init(|| Regex::new(r"(?i)[?&]id=(\d+)").unwrap());
    if let Some(m) = query_re.captures(raw).and_then(|c| c.get(1)) {
        return Some(m.as_str().to_string());
    }

    // TTG / TBSource path-style URLs: `/t/556677/`, `/dl/556677/<passkey>`
    static PATH_ID_RE: OnceLock<Regex> = OnceLock::new();
    let path_re = PATH_ID_RE.get_or_init(|| Regex::new(r"(?i)/(?:t|dl)/(\d+)(?:/|\?|$)").unwrap());
    path_re
        .captures(raw)
        .and_then(|c| c.get(1))
        .map(|m| m.as_str().to_string())
}

fn extract_info_hash(raw: &str) -> Option<String> {
    static HASH_RE: OnceLock<Regex> = OnceLock::new();
    let re = HASH_RE.get_or_init(|| Regex::new(r"\b([a-fA-F0-9]{40})\b").unwrap());
    re.captures(raw)
        .and_then(|c| c.get(1))
        .map(|m| m.as_str().to_ascii_lowercase())
}

fn parse_u32_count(raw: &str) -> u32 {
    static INT_RE: OnceLock<Regex> = OnceLock::new();
    let re = INT_RE.get_or_init(|| Regex::new(r"[\d,]+").unwrap());
    re.find(raw)
        .and_then(|m| m.as_str().replace(',', "").parse::<u32>().ok())
        .unwrap_or(0)
}

fn parse_seeders_leechers_pair(raw: &str) -> (u32, u32) {
    if let Some((left, right)) = raw.split_once('/') {
        (parse_u32_count(left), parse_u32_count(right))
    } else {
        (parse_u32_count(raw), 0)
    }
}

fn url_has_query_key(url: &Url, key: &str) -> bool {
    url.query_pairs()
        .any(|(k, _)| k.eq_ignore_ascii_case(key))
}

fn looks_like_login_page(final_url: &Url, body: &str) -> bool {
    if final_url.path().to_ascii_lowercase().contains("login.php") {
        return true;
    }
    let lower = body.to_ascii_lowercase();
    (lower.contains("action=\"takelogin.php\"") || lower.contains("action='takelogin.php'"))
        && !lower.contains("table class=\"torrents\"")
        && !lower.contains("info_block")
        && !lower.contains("logout.php")
}

fn looks_like_html_bytes(bytes: &[u8]) -> bool {
    let prefix_len = bytes.len().min(64);
    let prefix = String::from_utf8_lossy(&bytes[..prefix_len])
        .trim_start()
        .to_ascii_lowercase();
    prefix.starts_with("<!doctype html") || prefix.starts_with("<html")
}

fn split_rss_title(raw: &str) -> (String, String, Option<u64>) {
    static SIZE_BRACKET_RE: OnceLock<Regex> = OnceLock::new();
    let size_re = SIZE_BRACKET_RE.get_or_init(|| {
        Regex::new(r"(?i)\s*\[(\d+(?:\.\d+)?\s*(?:Ti?B|Gi?B|Mi?B|Ki?B|TB|GB|MB|KB))\]\s*$")
            .unwrap()
    });

    let mut working = raw.trim().to_string();
    let mut size_opt = None;
    if let Some(caps) = size_re.captures(&working) {
        size_opt = Some(parse_size_bytes(&caps[1]));
        if let Some(m) = caps.get(0) {
            working.truncate(m.start());
            working = working.trim().to_string();
        }
    }

    // Many NexusPHP RSS feeds append Chinese subtitle in trailing `[...]`
    static SUB_BRACKET_RE: OnceLock<Regex> = OnceLock::new();
    let sub_re = SUB_BRACKET_RE.get_or_init(|| Regex::new(r"^(.*?)\s*\[([^\[\]]+)\]\s*$").unwrap());
    if let Some(caps) = sub_re.captures(&working) {
        let candidate_title = caps[1].trim();
        let candidate_sub = caps[2].trim();
        let has_cjk = candidate_sub
            .chars()
            .any(|c| ('\u{4E00}'..='\u{9FFF}').contains(&c));
        if !candidate_title.is_empty() && has_cjk {
            return (
                candidate_title.to_string(),
                candidate_sub.to_string(),
                size_opt,
            );
        }
    }

    (working, String::new(), size_opt)
}

fn extract_plain_text_snippet(html_or_text: &str) -> String {
    let doc = Html::parse_fragment(html_or_text);
    let text = normalize_whitespace(&doc.root_element().text().collect::<Vec<_>>().join(" "));
    text.chars().take(240).collect()
}

fn select_candidate_strings(doc: &Html, selector: Option<&str>) -> Vec<String> {
    let Some(raw_sel) = selector.map(str::trim).filter(|s| !s.is_empty()) else {
        return Vec::new();
    };
    let Ok(sel) = Selector::parse(raw_sel) else {
        return Vec::new();
    };
    let Some(el) = doc.select(&sel).next() else {
        return Vec::new();
    };

    let mut candidates = Vec::new();
    let text = collect_text(&el);
    if !text.is_empty() {
        candidates.push(text);
    }
    for attr in ["title", "aria-label", "data-value"] {
        if let Some(val) = el.value().attr(attr) {
            let cleaned = normalize_whitespace(val);
            if !cleaned.is_empty() {
                candidates.push(cleaned);
            }
        }
    }
    candidates
}

fn extract_selector_size(doc: &Html, selector: Option<&str>) -> Option<u64> {
    select_candidate_strings(doc, selector)
        .into_iter()
        .find_map(|s| parse_size_bytes_opt(&s))
}

fn extract_selector_ratio(doc: &Html, selector: Option<&str>) -> Option<f64> {
    select_candidate_strings(doc, selector)
        .into_iter()
        .find_map(|s| parse_ratio_value(&s))
}

fn extract_selector_float(doc: &Html, selector: Option<&str>) -> Option<f64> {
    select_candidate_strings(doc, selector)
        .into_iter()
        .find_map(|s| parse_compact_float(&s))
}

fn extract_selector_seeding(doc: &Html, selector: Option<&str>) -> Option<u32> {
    static UP_ARROW_RE: OnceLock<Regex> = OnceLock::new();
    let up_re = UP_ARROW_RE.get_or_init(|| Regex::new(r"↑\s*([\d,]+)").unwrap());

    let candidates = select_candidate_strings(doc, selector);
    for s in &candidates {
        if let Some(caps) = up_re.captures(s)
            && let Ok(n) = caps[1].replace(',', "").parse::<u32>()
        {
            return Some(n);
        }
    }
    candidates.into_iter().find_map(|s| parse_u32_opt(&s))
}

fn extract_selector_u32(doc: &Html, selector: Option<&str>) -> Option<u32> {
    select_candidate_strings(doc, selector)
        .into_iter()
        .find_map(|s| parse_u32_opt(&s))
}

fn parse_u32_opt(raw: &str) -> Option<u32> {
    static INT_RE: OnceLock<Regex> = OnceLock::new();
    let re = INT_RE.get_or_init(|| Regex::new(r"[\d,]+").unwrap());
    re.find(raw)
        .and_then(|m| m.as_str().replace(',', "").parse::<u32>().ok())
}

fn parse_ratio_value(raw: &str) -> Option<f64> {
    static RATIO_RE: OnceLock<Regex> = OnceLock::new();
    let re = RATIO_RE.get_or_init(|| {
        Regex::new(r"(?i)(无限|無限|∞|\binf\.?(?:[^a-zA-Z]|$)|[\d,]+(?:\.\d+)?)").unwrap()
    });
    let matched = re.captures(raw)?.get(1)?.as_str().trim();
    let token = matched
        .trim_end_matches(|c: char| !c.is_alphanumeric() && c != '.' && c != '∞' && c != '限');
    if token.eq_ignore_ascii_case("inf")
        || token.eq_ignore_ascii_case("inf.")
        || token == "无限"
        || token == "無限"
        || token == "∞"
    {
        return Some(999.99);
    }
    token.replace(',', "").parse::<f64>().ok()
}

fn parse_compact_float(raw: &str) -> Option<f64> {
    static COMPACT_RE: OnceLock<Regex> = OnceLock::new();
    let re = COMPACT_RE.get_or_init(|| {
        Regex::new(r"(?i)([\d,]+(?:\.\d+)?)(?:([KMB])(?:[^a-zA-Z-]|$))?").unwrap()
    });
    let caps = re.captures(raw)?;
    let base = caps[1].replace(',', "").parse::<f64>().ok()?;
    let mult = match caps
        .get(2)
        .map(|m| m.as_str().to_ascii_uppercase())
        .as_deref()
    {
        Some("K") => 1_000.0,
        Some("M") => 1_000_000.0,
        Some("B") => 1_000_000_000.0,
        _ => 1.0,
    };
    Some(base * mult)
}

/// Optional bracketed/parenthesized action links between a stat label and its value,
/// e.g. `猫粮 [ 使用 | 站免池 ]: 1,121,098.6` or `魔力值 [使用]: 12,345.6`.
const LABEL_ACTION_LINKS_PATTERN: &str = r"(?:\s*\[[^\]]{1,40}\]|\s*\([^)]{1,40}\)){0,2}";

fn extract_labeled_size(text: &str, labels: &[&str]) -> Option<u64> {
    for label in labels {
        let pattern = format!(
            r"(?i){}{}\s*[:：]?\s*([\d,]+(?:\.\d+)?\s*(?:Ti?B|Gi?B|Mi?B|Ki?B|TB|GB|MB|KB|B))\b",
            regex::escape(label),
            LABEL_ACTION_LINKS_PATTERN
        );
        if let Ok(re) = Regex::new(&pattern)
            && let Some(caps) = re.captures(text)
        {
            return parse_size_bytes_opt(&caps[1]);
        }
    }
    None
}

fn extract_labeled_ratio(text: &str, labels: &[&str]) -> Option<f64> {
    for label in labels {
        let pattern = format!(
            r"(?i){}{}\s*[:：]?\s*(无限|無限|∞|\binf\.?(?:[^a-zA-Z]|$)|[\d,]+(?:\.\d+)?)",
            regex::escape(label),
            LABEL_ACTION_LINKS_PATTERN
        );
        if let Ok(re) = Regex::new(&pattern)
            && let Some(caps) = re.captures(text)
            && let Some(parsed) = parse_ratio_value(&caps[1])
        {
            return Some(parsed);
        }
    }
    None
}

fn extract_labeled_float(text: &str, labels: &[&str]) -> Option<f64> {
    for label in labels {
        let pattern = format!(
            r"(?i){}{}\s*[:：]?\s*([\d,]+(?:\.\d+)?(?:[KMB](?:[^a-zA-Z-]|$))?)",
            regex::escape(label),
            LABEL_ACTION_LINKS_PATTERN
        );
        if let Ok(re) = Regex::new(&pattern)
            && let Some(caps) = re.captures(text)
            && let Some(parsed) = parse_compact_float(&caps[1])
        {
            return Some(parsed);
        }
    }
    None
}

fn extract_labeled_u32(text: &str, labels: &[&str]) -> Option<u32> {
    for label in labels {
        let pattern = format!(
            r"(?i){}{}\s*[:：]?\s*([\d,]+)",
            regex::escape(label),
            LABEL_ACTION_LINKS_PATTERN
        );
        if let Ok(re) = Regex::new(&pattern)
            && let Some(caps) = re.captures(text)
            && let Ok(parsed) = caps[1].replace(',', "").parse::<u32>()
        {
            return Some(parsed);
        }
    }
    None
}

fn extract_arrowup_seeding_count(html: &str) -> Option<u32> {
    static ARROW_RE: OnceLock<Regex> = OnceLock::new();
    let re = ARROW_RE.get_or_init(|| {
        Regex::new(r#"(?i)class=["'][^"']*arrowup[^"']*["'][^>]*>\s*(?:</a>)?\s*([\d,]+)"#).unwrap()
    });
    re.captures(html)
        .and_then(|c| c.get(1))
        .and_then(|m| m.as_str().replace(',', "").parse::<u32>().ok())
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::indexer::templates::TemplateStore;

    fn load_hdsky_template() -> SiteTemplate {
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("sites");
        let store = TemplateStore::load(dir, PathBuf::from("/nonexistent/custom")).unwrap();
        store.get("hdsky").unwrap()
    }

    #[test]
    fn parses_nexusphp_search_html_fixture() {
        let template = load_hdsky_template();
        let html = r#"
<!doctype html>
<html>
<body>
<table class="torrents">
  <tbody>
    <tr>
      <td class="colhead">类型</td>
      <td class="colhead">标题</td>
      <td class="colhead">评论</td>
      <td class="colhead">时间</td>
      <td class="colhead">大小</td>
      <td class="colhead">做种</td>
      <td class="colhead">下载</td>
    </tr>
    <tr>
      <td class="rowfollow">Movies</td>
      <td class="rowfollow">
        <table class="torrentname">
          <tr>
            <td class="embedded">
              <a title="Dune.Part.Two.2024.2160p.UHD.BluRay.REMUX.HEVC.Atmos-HDS" href="details.php?id=556677&amp;hit=1">
                <b>Dune.Part.Two.2024.2160p.UHD.BluRay...</b>
              </a>
              <img class="pro_free2up" src="pic/trans.gif" alt="2X Free" />
              <img class="hitandrun" src="pic/trans.gif" alt="H&amp;R" />
              <br />
              沙丘2 / 2024 / 简繁特效中字 / 杜比全景声
            </td>
            <td class="embedded">
              <a href="download.php?id=556677&amp;passkey=0123456789abcdef0123456789abcdef">DL</a>
              <a href="https://www.imdb.com/title/tt15239678/">IMDb</a>
            </td>
          </tr>
        </table>
      </td>
      <td class="rowfollow">12</td>
      <td class="rowfollow"><span title="2024-05-15 20:30:00">3天前</span></td>
      <td class="rowfollow">78.50<br />GB</td>
      <td class="rowfollow"><b>1,234</b></td>
      <td class="rowfollow">56</td>
    </tr>
    <tr>
      <td class="rowfollow">Movies</td>
      <td class="rowfollow">
        <table class="torrentname">
          <tr>
            <td class="embedded">
              <a href="details.php?id=556678&amp;hit=1"><b>Oppenheimer.2023.1080p.BluRay.x264-WiKi</b></a>
              <img class="pro_50pctdown" src="pic/trans.gif" alt="50%" />
              <br />
              奥本海默 / 简繁中字
            </td>
            <td class="embedded">
              <a href="download.php?id=556678">DL</a>
            </td>
          </tr>
        </table>
      </td>
      <td class="rowfollow">3</td>
      <td class="rowfollow"><span title="2024-05-14 08:15:00">4天前</span></td>
      <td class="rowfollow">14.20 GB</td>
      <td class="rowfollow">89</td>
      <td class="rowfollow">4</td>
    </tr>
  </tbody>
</table>
</body>
</html>
"#;

        let items = parse_search_html(1, "hdsky", "https://hdsky.me", &template, html).unwrap();
        assert_eq!(items.len(), 2);

        let first = &items[0];
        assert_eq!(first.site_id, 1);
        assert_eq!(first.site_code, "hdsky");
        assert_eq!(first.site_torrent_id, "556677");
        assert_eq!(
            first.title,
            "Dune.Part.Two.2024.2160p.UHD.BluRay.REMUX.HEVC.Atmos-HDS"
        );
        assert_eq!(first.subtitle, "沙丘2 / 2024 / 简繁特效中字 / 杜比全景声");
        assert_eq!(first.imdb_id.as_deref(), Some("tt15239678"));
        assert_eq!(first.promo, PromoType::TwoXFree);
        assert!(first.has_hr);
        assert_eq!(first.seeders, 1234);
        assert_eq!(first.leechers, 56);
        assert_eq!(first.size_bytes, (78.5 * 1024.0 * 1024.0 * 1024.0) as u64);
        // Passkey must be stripped from download_url before storing/returning
        assert_eq!(first.download_url, "https://hdsky.me/download.php?id=556677");
        assert!(!first.download_url.contains("passkey"));
        assert_eq!(
            first.details_url.as_deref(),
            Some("https://hdsky.me/details.php?id=556677&hit=1")
        );
        assert!(first.published_at.is_some());

        let second = &items[1];
        assert_eq!(second.site_torrent_id, "556678");
        assert_eq!(second.title, "Oppenheimer.2023.1080p.BluRay.x264-WiKi");
        assert_eq!(second.subtitle, "奥本海默 / 简繁中字");
        assert_eq!(second.promo, PromoType::Half);
        assert!(!second.has_hr);
        assert_eq!(second.seeders, 89);
        assert_eq!(second.leechers, 4);
    }

    #[test]
    fn parses_nexusphp_rss_xml_and_strips_passkey() {
        let xml = r#"<?xml version="1.0" encoding="utf-8"?>
<rss version="2.0">
  <channel>
    <title>HDSky Torrents</title>
    <item>
      <title><![CDATA[Severance.S02E01.2160p.WEB-DL.DDP5.1.Atmos.H.265-HDS [人生切割术 第二季第01集][4.50 GB]]]></title>
      <link>https://hdsky.me/details.php?id=990011</link>
      <guid isPermaLink="false">0123456789abcdef0123456789abcdef01234567</guid>
      <description><![CDATA[IMDb: https://www.imdb.com/title/tt11280740/ [2xFree]]]></description>
      <enclosure url="https://hdsky.me/download.php?id=990011&amp;passkey=deadbeefdeadbeefdeadbeefdeadbeef" length="4831838208" type="application/x-bittorrent" />
      <pubDate>Fri, 17 Jan 2025 10:00:00 +0000</pubDate>
    </item>
    <item>
      <title><![CDATA[Dune.2021.2160p.WEB-DL-HDS [沙丘][12.00 GB]]]></title>
      <link>https://hdsky.me/details.php?id=990012</link>
      <enclosure url="https://hdsky.me/download.php?id=990012" length="12884901888" type="application/x-bittorrent" />
      <seeders>42</seeders>
      <leechers>7</leechers>
    </item>
  </channel>
</rss>"#;

        let items = parse_rss_xml(2, "hdsky", "https://hdsky.me", xml).unwrap();
        assert_eq!(items.len(), 2);
        let item = &items[0];
        assert_eq!(item.site_torrent_id, "990011");
        assert_eq!(
            item.title,
            "Severance.S02E01.2160p.WEB-DL.DDP5.1.Atmos.H.265-HDS"
        );
        assert_eq!(item.subtitle, "人生切割术 第二季第01集");
        assert_eq!(
            item.info_hash.as_deref(),
            Some("0123456789abcdef0123456789abcdef01234567")
        );
        assert_eq!(item.imdb_id.as_deref(), Some("tt11280740"));
        assert_eq!(item.size_bytes, 4831838208);
        // Omitted peer counts in NexusPHP RSS default to 1 seeder so min_seeders=1 passes
        assert_eq!(item.seeders, 1);
        assert_eq!(item.leechers, 0);
        assert_eq!(item.promo, PromoType::TwoXFree);
        assert_eq!(item.download_url, "https://hdsky.me/download.php?id=990011");
        assert!(!item.download_url.contains("deadbeef"));
        assert!(item.published_at.is_some());

        // Explicit RSS seeders/leechers are preserved
        assert_eq!(items[1].site_torrent_id, "990012");
        assert_eq!(items[1].seeders, 42);
        assert_eq!(items[1].leechers, 7);
    }

    #[test]
    fn parses_user_stats_and_passkey_from_usercp_html() {
        let html = r#"
<html>
<body>
  <table id="info_block">
    <tr>
      <td>
        欢迎回来, admin |
        魔力值: 256,789.5 |
        分享率: 12.50 |
        上传量: 25.00 TB |
        下载量: 2.00 TB |
        当前活动: <img class="arrowup" src="pic/trans.gif" /> 142
        H&amp;R: 1
        <a href="logout.php">退出</a>
      </td>
    </tr>
  </table>
  <table>
    <tr><td>RSS链接</td><td>https://hdsky.me/torrentrss.php?passkey=a1b2c3d4e5f60718293a4b5c6d7e8f90</td></tr>
  </table>
</body>
</html>"#;

        let stats = parse_user_stats_html(html).unwrap();
        assert_eq!(
            stats.uploaded_bytes,
            (25.0 * 1024.0 * 1024.0 * 1024.0 * 1024.0) as u64
        );
        assert_eq!(
            stats.downloaded_bytes,
            (2.0 * 1024.0 * 1024.0 * 1024.0 * 1024.0) as u64
        );
        assert!((stats.ratio - 12.5).abs() < 0.01);
        assert!((stats.bonus - 256_789.5).abs() < 0.01);
        assert_eq!(stats.seeding_count, 142);
        assert_eq!(stats.hr_active_count, 1);

        let pk = extract_passkey_from_html(html, "passkey=([a-fA-F0-9]{32})");
        assert_eq!(pk.as_deref(), Some("a1b2c3d4e5f60718293a4b5c6d7e8f90"));
    }

    #[test]
    fn parses_audiences_springsunday_and_pterclub_user_stats_via_templates() {
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("sites");
        let store = TemplateStore::load(dir, PathBuf::from("/nonexistent/custom")).unwrap();

        // 1. Audiences redesigned icon-only compact userbar (no Chinese text labels)
        let audiences_tpl = store.get("audiences").unwrap();
        let audiences_html = r#"
<html><body>
<div id="info_block" class="site-userbar">
  <span class="site-userbar__compact-metric site-userbar__compact-metric--ratio" title="分享率 23.517"><span>23.517</span></span>
  <span class="site-userbar__compact-metric site-userbar__compact-metric--uploaded" title="上传量 1.505 TB"><span>1.505 TB</span></span>
  <span class="site-userbar__compact-metric site-userbar__compact-metric--downloaded" title="下载量 65.52 GB"><span>65.52 GB</span></span>
  <span class="site-userbar__compact-metric site-userbar__compact-metric--bonus" title="爆米花 2,188,650.0"><span>2,188,650.0</span></span>
  <span class="site-userbar__compact-metric site-userbar__compact-metric--active" title="活跃 ↑ 3 / ↓ 0"><span>↑ 3 / ↓ 0</span></span>
  <a href="myhr.php" title="H&amp;R 2/0/0"><svg></svg></a>
  <a href="logout.php">退出</a>
</div>
</body></html>"#;
        let aud =
            parse_user_stats_html_with_config(audiences_html, &audiences_tpl.user_stats).unwrap();
        assert_eq!(
            aud.uploaded_bytes,
            (1.505_f64 * 1024.0 * 1024.0 * 1024.0 * 1024.0).round() as u64
        );
        assert_eq!(
            aud.downloaded_bytes,
            (65.52_f64 * 1024.0 * 1024.0 * 1024.0).round() as u64
        );
        assert!((aud.ratio - 23.517).abs() < 0.001);
        assert!((aud.bonus - 2_188_650.0).abs() < 0.1);
        assert_eq!(aud.seeding_count, 3);
        assert_eq!(aud.hr_active_count, 2);

        // 2. SpringSunday compact bonus notation (`茉莉: 1.61M`)
        let ssd_tpl = store.get("springsunday").unwrap();
        let ssd_html = r#"
<html><body>
<table id="info_block"><tr><td>
  [ 茉莉: 1.61M ] 分享率: 42.10 上传量: 12.50 TB 下载量: 300.00 GB
  <img class="arrowup" /> 28 <a href="logout.php">退出</a>
</td></tr></table>
</body></html>"#;
        let ssd = parse_user_stats_html_with_config(ssd_html, &ssd_tpl.user_stats).unwrap();
        assert!((ssd.bonus - 1_610_000.0).abs() < 1.0);
        assert!((ssd.ratio - 42.10).abs() < 0.01);
        assert_eq!(ssd.seeding_count, 28);

        // 3. PTerClub bracketed action links between bonus label and colon (`猫粮 [ 使用 | 站免池 ]: ...`)
        let pter_tpl = store.get("pterclub").unwrap();
        let pter_html = r#"
<html><body>
<table id="info_block"><tr><td>
  猫粮 [ <a href="mybonus.php">使用</a> | <a href="freepool.php">站免池</a> ]: 1,121,098.6 |
  分享率: Inf. | 上传量: 8.20 TB | 下载量: 0.00 KB |
  <img class="arrowup" /> 15 <a href="logout.php">退出</a>
</td></tr></table>
</body></html>"#;
        let pter = parse_user_stats_html_with_config(pter_html, &pter_tpl.user_stats).unwrap();
        assert!((pter.bonus - 1_121_098.6).abs() < 0.1);
        assert!((pter.ratio - 999.99).abs() < 0.01);
        assert_eq!(pter.seeding_count, 15);
    }

    #[tokio::test]
    async fn ttg_template_parses_search_stats_rss_and_downloads_via_dl_path_passkey() {
        use std::collections::HashMap;

        use axum::Router;
        use axum::extract::Query;
        use axum::routing::get;

        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("sites");
        let store = TemplateStore::load(dir, PathBuf::from("/nonexistent/custom")).unwrap();
        let template = store.get("ttg").unwrap();
        let secret_pk = "fedcba9876543210fedcba9876543210";

        let app = Router::new()
            .route(
                "/browse.php",
                get(move |Query(params): Query<HashMap<String, String>>| async move {
                    assert_eq!(params.get("c").map(String::as_str), Some("M"));
                    assert_eq!(
                        params.get("search_field").map(String::as_str),
                        Some("imdb15239678")
                    );
                    assert!(!params.contains_key("search_area"));
                    assert!(!params.contains_key("incldead"));
                    format!(
                        r#"
<table id="torrent_table">
  <tbody>
    <tr><td>类型</td><td>标题</td><td>文件</td><td>评论</td><td>时间</td><td>置顶</td><td>大小</td><td>完成</td><td>做种/下载</td><td>发布者</td></tr>
    <tr id="612345">
      <td><a href="browse.php?search_field=category:影视2160p"><img alt="影视2160p" /></a></td>
      <td>
        <div class="name_left">
          <a href="/t/612345/">
            <b><font color="blue">Dune.Part.Two.2024.2160p.UHD.BluRay.x265-WiKi<br/><span style="font-weight:normal">沙丘2 / 简繁特效字幕</span></font></b>
          </a>
          <img alt="free" src="/pic/ico_free.gif" />
          <img alt="200%" src="/pic/ico_2up.gif" />
          <img title="Hit and Run" src="/pic/hit_run.gif" />
          <span class="imdb_rate"><a href="https://www.imdb.com/title/tt15239678/">8.6</a></span>
        </div>
        <div class="name_right"><a class="dl_a" href="/dl/612345/{secret_pk}">DL</a></div>
      </td>
      <td>5</td>
      <td>18</td>
      <td>2024-05-15<br/>20:30:00</td>
      <td>-</td>
      <td>42.50<br/>GB</td>
      <td>310</td>
      <td><b>128</b>/<b>9</b></td>
      <td>WiKi</td>
    </tr>
  </tbody>
</table>"#
                    )
                }),
            )
            .route(
                "/my.php",
                get(move || async move {
                    format!(
                        r#"
<html><body>
<table><tr><td>
  欢迎回来, <a href="/userdetails.php?id=999">tester</a> |
  分享率 : 18.50 | 上传量 : 32.10 TB | 下载量 : 1.73 TB | 积分 : 456,789.25 |
  <img class="arrowup" /> 37 | <a href="logout.php">退出</a>
</td></tr></table>
<form action="takeprofedit.php">
  <input type="password" name="password" />
  <table><tr><td>Passkey</td><td>{secret_pk}</td></tr></table>
</form>
</body></html>"#
                    )
                }),
            )
            .route(
                &format!("/dl/612345/{secret_pk}"),
                get(|| async { b"d8:announce10:https://tt4:infod4:name3:ttgee".to_vec() }),
            );

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        // Omit passkey on SiteConfig to verify lazy passkey extraction from `my.php` for `/dl/{id}/{passkey}`
        let site = SiteConfig {
            id: 10,
            code: "ttg".to_string(),
            name: "ToTheGlory (TTG)".to_string(),
            engine: "nexusphp".to_string(),
            template_id: Some("ttg".to_string()),
            domain: format!("http://{addr}"),
            rss_url: None,
            cookie: Some("uid=999; pass=abc".to_string()),
            api_key: None,
            passkey: None,
            use_proxy: false,
            rate_limit_ms: 500,
            priority: 8,
            allow_hr: false,
            enabled: true,
        };

        let engine = NexusPhpEngine::new(
            site,
            template,
            Arc::new(HttpClients::new(None).unwrap()),
            Arc::new(SiteRateLimiter::new()),
        );

        let items = engine
            .search(&SearchQuery {
                keyword: None,
                imdb_id: Some("tt15239678".to_string()),
                media_type: Some(MediaType::Movie),
            })
            .await
            .unwrap();
        assert_eq!(items.len(), 1);
        let item = &items[0];
        assert_eq!(item.site_torrent_id, "612345");
        assert_eq!(item.title, "Dune.Part.Two.2024.2160p.UHD.BluRay.x265-WiKi");
        assert_eq!(item.subtitle, "沙丘2 / 简繁特效字幕");
        assert_eq!(item.imdb_id.as_deref(), Some("tt15239678"));
        assert_eq!(item.seeders, 128);
        assert_eq!(item.leechers, 9);
        assert_eq!(item.promo, PromoType::TwoXFree);
        assert!(item.has_hr);
        assert!(item.published_at.is_some());
        // Passkey must be stripped from `/dl/{id}/{passkey}` in TorrentItem
        assert_eq!(item.download_url, format!("http://{addr}/dl/612345"));
        assert!(!item.download_url.contains(secret_pk));

        // Download re-attaches `/dl/{id}/{passkey}` automatically via `my.php` fallback
        let bytes = engine.fetch_torrent_bytes(item).await.unwrap();
        assert!(bytes.starts_with(b"d8:announce"));

        // `my.php` with password input + logout.php must NOT false-trigger login expired
        let stats = engine.fetch_user_stats().await.unwrap();
        assert_eq!(
            stats.uploaded_bytes,
            (32.10_f64 * 1024.0 * 1024.0 * 1024.0 * 1024.0).round() as u64
        );
        assert!((stats.ratio - 18.50).abs() < 0.01);
        assert!((stats.bonus - 456_789.25).abs() < 0.1);
        assert_eq!(stats.seeding_count, 37);

        let pk = engine.fetch_passkey().await.unwrap();
        assert_eq!(pk.as_deref(), Some(secret_pk));

        // TTG RSS XML `/t/{id}/` parsing
        let rss_xml = r#"<?xml version="1.0" encoding="utf-8"?>
<rss version="2.0"><channel><title>TTG</title>
  <item>
    <title><![CDATA[Severance.S02E01.2160p.WEB-DL-TTG [人生切割术][4.20 GB]]]></title>
    <link>https://totheglory.im/t/612346/</link>
    <enclosure url="https://totheglory.im/rssdd.php?par=dGVzdA==&amp;ssl=yes" length="4509715660" type="application/x-bittorrent" />
  </item>
</channel></rss>"#;
        let rss_items = parse_rss_xml(10, "ttg", "https://totheglory.im", rss_xml).unwrap();
        assert_eq!(rss_items.len(), 1);
        assert_eq!(rss_items[0].site_torrent_id, "612346");
        assert_eq!(
            rss_items[0].download_url,
            "https://totheglory.im/rssdd.php?par=dGVzdA==&ssl=yes"
        );

        server.abort();
    }

    #[test]
    fn frds_template_swaps_cjk_title_with_release_subtitle_and_extracts_imdb_class() {
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("sites");
        let store = TemplateStore::load(dir, PathBuf::from("/nonexistent/custom")).unwrap();
        let template = store.get("frds").unwrap();

        let html = r#"
<table class="torrents"><tbody>
  <tr><td>head</td></tr>
  <tr>
    <td class="rowfollow">Movie</td>
    <td class="rowfollow">
      <table class="torrentname"><tr>
        <td class="embedded">
          <a href="details.php?id=80412&amp;hit=1"><b>隐形人 / 隐身人 / The Invisible Man</b></a>
          <img class="pro_free" src="pic/trans.gif" />
          <img class="imdb_1051906" src="pic/imdb.png" />
          <br />
          The Invisible Man 2020 Bluray 1080p x265 10bit 2Audios DDP 7.1 MNHD-FRDS [限时禁转]
        </td>
        <td class="embedded"><a href="download.php?id=80412">DL</a></td>
      </tr></table>
    </td>
    <td class="rowfollow">2</td>
    <td class="rowfollow"><span title="2024-06-01 12:00:00">2d</span></td>
    <td class="rowfollow">9.80 GB</td>
    <td class="rowfollow">75</td>
    <td class="rowfollow">3</td>
  </tr>
</tbody></table>"#;

        let items = parse_search_html(12, "frds", "https://pt.keepfrds.com", &template, html).unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].site_torrent_id, "80412");
        assert_eq!(
            items[0].title,
            "The Invisible Man 2020 Bluray 1080p x265 10bit 2Audios DDP 7.1 MNHD-FRDS [限时禁转]"
        );
        assert_eq!(items[0].subtitle, "隐形人 / 隐身人 / The Invisible Man");
        assert_eq!(items[0].imdb_id.as_deref(), Some("tt1051906"));
        assert_eq!(items[0].promo, PromoType::Free);
        assert_eq!(items[0].seeders, 75);
        assert_eq!(items[0].leechers, 3);
    }

    #[tokio::test]
    async fn nexusphp_engine_end_to_end_against_local_mock() {
        use std::collections::HashMap;

        use axum::Router;
        use axum::extract::Query;
        use axum::http::HeaderMap as AxumHeaders;
        use axum::routing::get;

        let app = Router::new()
            .route(
                "/torrents.php",
                get(|headers: AxumHeaders, Query(params): Query<HashMap<String, String>>| async move {
                    assert_eq!(
                        headers.get(axum::http::header::COOKIE).and_then(|v| v.to_str().ok()),
                        Some("c_secure_uid=42")
                    );
                    assert_eq!(params.get("search").map(String::as_str), Some("tt15239678"));
                    assert_eq!(params.get("search_area").map(String::as_str), Some("4"));
                    assert_eq!(params.get("cat401").map(String::as_str), Some("1"));
                    r#"<table class="torrents"><tbody>
                        <tr><td>head</td></tr>
                        <tr>
                          <td class="rowfollow">Movie</td>
                          <td class="rowfollow">
                            <table class="torrentname"><tr>
                              <td class="embedded">
                                <a href="details.php?id=777"><b>Dune.2024.2160p.REMUX-HDS</b></a>
                                <img class="pro_free" />
                                <br/>沙丘2 简繁中字
                              </td>
                              <td class="embedded"><a href="download.php?id=777">DL</a></td>
                            </tr></table>
                          </td>
                          <td class="rowfollow">0</td>
                          <td class="rowfollow"><span title="2024-05-01 12:00:00">1d</span></td>
                          <td class="rowfollow">50.00 GB</td>
                          <td class="rowfollow">200</td>
                          <td class="rowfollow">5</td>
                        </tr>
                    </tbody></table>"#
                }),
            )
            .route(
                "/download.php",
                get(|Query(params): Query<HashMap<String, String>>| async move {
                    assert_eq!(params.get("id").map(String::as_str), Some("777"));
                    assert_eq!(
                        params.get("passkey").map(String::as_str),
                        Some("a1b2c3d4e5f60718293a4b5c6d7e8f90")
                    );
                    b"d8:announce4:test4:infod4:name4:hdskeee".to_vec()
                }),
            )
            .route(
                "/usercp.php",
                get(|| async {
                    r#"<table id="info_block"><tr><td>
                        上传量: 10.00 TB | 下载量: 1.00 TB | 分享率: 10.00 | 魔力值: 8888.5 | <a href="logout.php">退出</a>
                        https://hdsky.me/torrentrss.php?passkey=a1b2c3d4e5f60718293a4b5c6d7e8f90
                    </td></tr></table>"#
                }),
            );

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let template = load_hdsky_template();
        let site = SiteConfig {
            id: 1,
            code: "hdsky_mock".to_string(),
            name: "HDSky Mock".to_string(),
            engine: "nexusphp".to_string(),
            template_id: Some("hdsky".to_string()),
            domain: format!("http://{addr}"),
            rss_url: None,
            cookie: Some("c_secure_uid=42".to_string()),
            api_key: None,
            passkey: Some("a1b2c3d4e5f60718293a4b5c6d7e8f90".to_string()),
            use_proxy: false,
            rate_limit_ms: 500,
            priority: 5,
            allow_hr: false,
            enabled: true,
        };

        let http = Arc::new(HttpClients::new(None).unwrap());
        let rl = Arc::new(SiteRateLimiter::new());
        let engine = NexusPhpEngine::new(site, template, http, rl);

        let items = engine
            .search(&SearchQuery {
                keyword: None,
                imdb_id: Some("tt15239678".to_string()),
                media_type: Some(MediaType::Movie),
            })
            .await
            .unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].site_torrent_id, "777");
        assert!(!items[0].download_url.contains("passkey"));

        let torrent_bytes = engine.fetch_torrent_bytes(&items[0]).await.unwrap();
        assert!(torrent_bytes.starts_with(b"d8:announce"));

        let passkey = engine.fetch_passkey().await.unwrap();
        assert_eq!(passkey.as_deref(), Some("a1b2c3d4e5f60718293a4b5c6d7e8f90"));

        let health = engine.check_health().await.unwrap();
        assert!(health.ok);

        server.abort();
    }

    #[tokio::test]
    async fn nexusphp_errors_never_leak_passkey_from_url() {
        // Bind then drop immediately to get a guaranteed-refused local port.
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        drop(listener);

        let secret_passkey = "supersecretpasskey0123456789abcd";
        let template = load_hdsky_template();
        let site = SiteConfig {
            id: 99,
            code: "leak_check".to_string(),
            name: "Leak Check".to_string(),
            engine: "nexusphp".to_string(),
            template_id: Some("hdsky".to_string()),
            domain: format!("http://{addr}"),
            rss_url: None,
            cookie: None,
            api_key: None,
            passkey: Some(secret_passkey.to_string()),
            use_proxy: false,
            rate_limit_ms: 500,
            priority: 0,
            allow_hr: false,
            enabled: true,
        };
        let engine = NexusPhpEngine::new(
            site,
            template,
            Arc::new(HttpClients::new(None).unwrap()),
            Arc::new(SiteRateLimiter::new()),
        );

        let rss_err = engine.fetch_rss().await.unwrap_err().to_string();
        assert!(
            !rss_err.contains(secret_passkey),
            "RSS error leaked passkey: {rss_err}"
        );

        let dummy_item = TorrentItem {
            site_id: 99,
            site_code: "leak_check".to_string(),
            site_torrent_id: "1".to_string(),
            info_hash: None,
            title: "Test".to_string(),
            subtitle: String::new(),
            imdb_id: None,
            size_bytes: 1,
            seeders: 1,
            leechers: 0,
            promo: PromoType::None,
            has_hr: false,
            download_url: format!("http://{addr}/download.php?id=1"),
            details_url: None,
            published_at: None,
        };
        let dl_err = engine
            .fetch_torrent_bytes(&dummy_item)
            .await
            .unwrap_err()
            .to_string();
        assert!(
            !dl_err.contains(secret_passkey),
            "Download error leaked passkey: {dl_err}"
        );
    }
}
