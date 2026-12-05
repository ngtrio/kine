//! TMDB API v3 / Bearer client using Kine's dual HTTP pool (`HttpClients`).

use anyhow::anyhow;
use reqwest::{Client, RequestBuilder, StatusCode};
use serde::{Deserialize, Serialize};

use crate::db::AppSettings;
use crate::domain::MediaType;
use crate::error::{AppError, AppResult};
use crate::http::HttpClients;

pub const DEFAULT_TMDB_BASE_URL: &str = "https://api.themoviedb.org/3";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TmdbSearchItem {
    pub tmdb_id: i64,
    pub media_type: MediaType,
    pub title: String,
    pub original_title: Option<String>,
    pub year: Option<u16>,
    pub overview: String,
    pub poster_path: Option<String>,
    pub vote_average: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TmdbSeasonSummary {
    pub season_number: u32,
    pub name: String,
    pub episode_count: u32,
    pub air_date: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TmdbDetail {
    pub tmdb_id: i64,
    pub imdb_id: Option<String>,
    pub media_type: MediaType,
    pub title: String,
    pub original_title: Option<String>,
    pub year: Option<u16>,
    pub overview: String,
    pub poster_path: Option<String>,
    pub seasons: Vec<TmdbSeasonSummary>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TmdbEpisode {
    pub season_number: u32,
    pub episode_number: u32,
    pub name: String,
    pub air_date: Option<String>,
    pub overview: String,
}

#[derive(Clone)]
pub struct TmdbClient {
    api_key: String,
    client: Client,
    base_url: String,
    language: String,
}

impl TmdbClient {
    /// Construct a `TmdbClient` from persisted `AppSettings` and the shared `HttpClients` pool.
    ///
    /// Uses `http_clients.client(settings.tmdb_use_proxy)` and honors optional
    /// `KINE_TMDB_BASE_URL` env override (useful for local mock testing).
    pub fn from_settings(settings: &AppSettings, http_clients: &HttpClients) -> AppResult<Self> {
        let api_key = settings
            .tmdb_api_key
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                AppError::BadRequest("尚未配置 TMDB API Key，请先在系统设置中填写".to_string())
            })?
            .to_string();

        let client = http_clients.client(settings.tmdb_use_proxy);
        Ok(Self::new(api_key, client))
    }

    pub fn new(api_key: String, client: Client) -> Self {
        let base_url = std::env::var("KINE_TMDB_BASE_URL")
            .ok()
            .map(|s| s.trim().trim_end_matches('/').to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| DEFAULT_TMDB_BASE_URL.to_string());

        Self {
            api_key,
            client,
            base_url,
            language: "zh-CN".to_string(),
        }
    }

    pub fn with_base_url(api_key: String, client: Client, base_url: impl AsRef<str>) -> Self {
        Self {
            api_key,
            client,
            base_url: base_url.as_ref().trim_end_matches('/').to_string(),
            language: "zh-CN".to_string(),
        }
    }

    pub async fn search_multi(&self, query: &str) -> AppResult<Vec<TmdbSearchItem>> {
        let q = query.trim();
        if q.is_empty() {
            return Ok(Vec::new());
        }

        let resp: RawPagedResponse<RawMultiResult> = self
            .get_json(
                "/search/multi",
                &[
                    ("query", q),
                    ("language", &self.language),
                    ("include_adult", "false"),
                ],
            )
            .await?;

        Ok(resp
            .results
            .into_iter()
            .filter_map(|r| match r.media_type.as_deref() {
                Some("movie") => Some(TmdbSearchItem {
                    tmdb_id: r.id,
                    media_type: MediaType::Movie,
                    title: r.title.or(r.name).unwrap_or_default(),
                    original_title: r.original_title.or(r.original_name),
                    year: parse_year_from_date(r.release_date.as_deref()),
                    overview: r.overview.unwrap_or_default(),
                    poster_path: r.poster_path,
                    vote_average: r.vote_average.unwrap_or(0.0),
                }),
                Some("tv") => Some(TmdbSearchItem {
                    tmdb_id: r.id,
                    media_type: MediaType::Tv,
                    title: r.name.or(r.title).unwrap_or_default(),
                    original_title: r.original_name.or(r.original_title),
                    year: parse_year_from_date(r.first_air_date.as_deref()),
                    overview: r.overview.unwrap_or_default(),
                    poster_path: r.poster_path,
                    vote_average: r.vote_average.unwrap_or(0.0),
                }),
                _ => None,
            })
            .collect())
    }

    pub async fn search_movie(
        &self,
        query: &str,
        year: Option<u16>,
    ) -> AppResult<Vec<TmdbSearchItem>> {
        let q = query.trim();
        if q.is_empty() {
            return Ok(Vec::new());
        }

        let year_str = year.map(|y| y.to_string());
        let mut params: Vec<(&str, &str)> = vec![
            ("query", q),
            ("language", &self.language),
            ("include_adult", "false"),
        ];
        if let Some(ref ys) = year_str {
            params.push(("year", ys.as_str()));
        }

        let resp: RawPagedResponse<RawMovieResult> = self.get_json("/search/movie", &params).await?;

        Ok(resp
            .results
            .into_iter()
            .map(raw_movie_to_search_item)
            .collect())
    }

    pub async fn search_tv(
        &self,
        query: &str,
        year: Option<u16>,
    ) -> AppResult<Vec<TmdbSearchItem>> {
        let q = query.trim();
        if q.is_empty() {
            return Ok(Vec::new());
        }

        let year_str = year.map(|y| y.to_string());
        let mut params: Vec<(&str, &str)> = vec![
            ("query", q),
            ("language", &self.language),
            ("include_adult", "false"),
        ];
        if let Some(ref ys) = year_str {
            params.push(("first_air_date_year", ys.as_str()));
        }

        let resp: RawPagedResponse<RawTvResult> = self.get_json("/search/tv", &params).await?;

        Ok(resp
            .results
            .into_iter()
            .map(raw_tv_to_search_item)
            .collect())
    }

    pub async fn find_by_imdb_id(&self, imdb_id: &str) -> AppResult<Option<TmdbSearchItem>> {
        let id = imdb_id.trim();
        if id.is_empty() {
            return Ok(None);
        }

        let path = format!("/find/{id}");
        let resp: RawFindResponse = self
            .get_json(
                &path,
                &[("external_source", "imdb_id"), ("language", &self.language)],
            )
            .await?;

        if let Some(movie) = resp.movie_results.into_iter().next() {
            return Ok(Some(raw_movie_to_search_item(movie)));
        }
        if let Some(tv) = resp.tv_results.into_iter().next() {
            return Ok(Some(raw_tv_to_search_item(tv)));
        }
        Ok(None)
    }

    pub async fn get_movie_detail(&self, tmdb_id: i64) -> AppResult<TmdbDetail> {
        let path = format!("/movie/{tmdb_id}");
        let raw: RawMovieDetail = self
            .get_json(
                &path,
                &[
                    ("language", &self.language),
                    ("append_to_response", "external_ids"),
                ],
            )
            .await?;

        let imdb_id = raw
            .imdb_id
            .filter(|s| !s.trim().is_empty())
            .or_else(|| {
                raw.external_ids
                    .and_then(|e| e.imdb_id)
                    .filter(|s| !s.trim().is_empty())
            });

        Ok(TmdbDetail {
            tmdb_id: raw.id,
            imdb_id,
            media_type: MediaType::Movie,
            title: raw.title,
            original_title: raw.original_title,
            year: parse_year_from_date(raw.release_date.as_deref()),
            overview: raw.overview.unwrap_or_default(),
            poster_path: raw.poster_path,
            seasons: Vec::new(),
        })
    }

    pub async fn get_tv_detail(&self, tmdb_id: i64) -> AppResult<TmdbDetail> {
        let path = format!("/tv/{tmdb_id}");
        let raw: RawTvDetail = self
            .get_json(
                &path,
                &[
                    ("language", &self.language),
                    ("append_to_response", "external_ids"),
                ],
            )
            .await?;

        let imdb_id = raw
            .external_ids
            .and_then(|e| e.imdb_id)
            .filter(|s| !s.trim().is_empty());

        let seasons = raw
            .seasons
            .into_iter()
            .map(|s| TmdbSeasonSummary {
                season_number: s.season_number,
                name: s.name,
                episode_count: s.episode_count.unwrap_or(0),
                air_date: s.air_date.filter(|d| !d.trim().is_empty()),
            })
            .collect();

        Ok(TmdbDetail {
            tmdb_id: raw.id,
            imdb_id,
            media_type: MediaType::Tv,
            title: raw.name,
            original_title: raw.original_name,
            year: parse_year_from_date(raw.first_air_date.as_deref()),
            overview: raw.overview.unwrap_or_default(),
            poster_path: raw.poster_path,
            seasons,
        })
    }

    pub async fn get_tv_season_episodes(
        &self,
        tmdb_id: i64,
        season_number: u32,
    ) -> AppResult<Vec<TmdbEpisode>> {
        let path = format!("/tv/{tmdb_id}/season/{season_number}");
        let raw: RawSeasonDetail = self
            .get_json(&path, &[("language", &self.language)])
            .await?;

        Ok(raw
            .episodes
            .into_iter()
            .map(|ep| TmdbEpisode {
                season_number: ep.season_number.unwrap_or(season_number),
                episode_number: ep.episode_number,
                name: ep.name.unwrap_or_default(),
                air_date: ep.air_date.filter(|d| !d.trim().is_empty()),
                overview: ep.overview.unwrap_or_default(),
            })
            .collect())
    }

    fn attach_auth(&self, req: RequestBuilder) -> RequestBuilder {
        let trimmed = self.api_key.trim();
        if is_bearer_token(trimmed) {
            let token = trimmed
                .strip_prefix("Bearer ")
                .or_else(|| trimmed.strip_prefix("bearer "))
                .unwrap_or(trimmed);
            req.bearer_auth(token)
        } else {
            req.query(&[("api_key", trimmed)])
        }
    }

    async fn get_json<T: for<'de> Deserialize<'de>>(
        &self,
        path: &str,
        query: &[(&str, &str)],
    ) -> AppResult<T> {
        let url = format!("{}{}", self.base_url, path);
        let req = self.attach_auth(self.client.get(&url).query(query));
        let resp = req.send().await.map_err(|e| {
            AppError::Internal(anyhow!(
                "TMDB request failed for {path}: {}",
                e.without_url()
            ))
        })?;

        let status = resp.status();
        if !status.is_success() {
            let raw_body = resp.text().await.unwrap_or_default();
            let secret = self.api_key.trim();
            let body = if secret.is_empty() {
                raw_body
            } else {
                raw_body.replace(secret, "[REDACTED]")
            };
            return match status {
                StatusCode::UNAUTHORIZED => Err(AppError::BadRequest(
                    "TMDB 鉴权失败，请检查 API Key 或 Bearer Token".to_string(),
                )),
                StatusCode::NOT_FOUND => Err(AppError::NotFound(format!(
                    "TMDB resource not found: {path}"
                ))),
                _ => Err(AppError::Internal(anyhow!(
                    "TMDB API returned {status} for {path}: {body}"
                ))),
            };
        }

        resp.json::<T>().await.map_err(|e| {
            AppError::Internal(anyhow!(
                "TMDB JSON decode failed for {path}: {}",
                e.without_url()
            ))
        })
    }
}

fn is_bearer_token(key: &str) -> bool {
    key.starts_with("Bearer ")
        || key.starts_with("bearer ")
        || (key.len() > 40 && key.contains('.'))
}

fn parse_year_from_date(date: Option<&str>) -> Option<u16> {
    let d = date?.trim();
    if d.len() < 4 {
        return None;
    }
    d[..4].parse::<u16>().ok()
}

fn raw_movie_to_search_item(r: RawMovieResult) -> TmdbSearchItem {
    TmdbSearchItem {
        tmdb_id: r.id,
        media_type: MediaType::Movie,
        title: r.title,
        original_title: r.original_title,
        year: parse_year_from_date(r.release_date.as_deref()),
        overview: r.overview.unwrap_or_default(),
        poster_path: r.poster_path,
        vote_average: r.vote_average.unwrap_or(0.0),
    }
}

fn raw_tv_to_search_item(r: RawTvResult) -> TmdbSearchItem {
    TmdbSearchItem {
        tmdb_id: r.id,
        media_type: MediaType::Tv,
        title: r.name,
        original_title: r.original_name,
        year: parse_year_from_date(r.first_air_date.as_deref()),
        overview: r.overview.unwrap_or_default(),
        poster_path: r.poster_path,
        vote_average: r.vote_average.unwrap_or(0.0),
    }
}

// ============================================================================
// Raw TMDB API response wire types
// ============================================================================

#[derive(Deserialize)]
#[serde(bound(deserialize = "T: Deserialize<'de>"))]
struct RawPagedResponse<T> {
    #[serde(default = "Vec::new")]
    results: Vec<T>,
}

#[derive(Deserialize)]
struct RawMultiResult {
    id: i64,
    media_type: Option<String>,
    title: Option<String>,
    original_title: Option<String>,
    name: Option<String>,
    original_name: Option<String>,
    release_date: Option<String>,
    first_air_date: Option<String>,
    overview: Option<String>,
    poster_path: Option<String>,
    vote_average: Option<f64>,
}

#[derive(Deserialize)]
struct RawMovieResult {
    id: i64,
    title: String,
    original_title: Option<String>,
    release_date: Option<String>,
    overview: Option<String>,
    poster_path: Option<String>,
    vote_average: Option<f64>,
}

#[derive(Deserialize)]
struct RawTvResult {
    id: i64,
    name: String,
    original_name: Option<String>,
    first_air_date: Option<String>,
    overview: Option<String>,
    poster_path: Option<String>,
    vote_average: Option<f64>,
}

#[derive(Deserialize)]
struct RawFindResponse {
    #[serde(default)]
    movie_results: Vec<RawMovieResult>,
    #[serde(default)]
    tv_results: Vec<RawTvResult>,
}

#[derive(Deserialize)]
struct RawExternalIds {
    imdb_id: Option<String>,
}

#[derive(Deserialize)]
struct RawMovieDetail {
    id: i64,
    imdb_id: Option<String>,
    title: String,
    original_title: Option<String>,
    release_date: Option<String>,
    overview: Option<String>,
    poster_path: Option<String>,
    external_ids: Option<RawExternalIds>,
}

#[derive(Deserialize)]
struct RawSeasonSummary {
    season_number: u32,
    name: String,
    episode_count: Option<u32>,
    air_date: Option<String>,
}

#[derive(Deserialize)]
struct RawTvDetail {
    id: i64,
    name: String,
    original_name: Option<String>,
    first_air_date: Option<String>,
    overview: Option<String>,
    poster_path: Option<String>,
    #[serde(default)]
    seasons: Vec<RawSeasonSummary>,
    external_ids: Option<RawExternalIds>,
}

#[derive(Deserialize)]
struct RawEpisode {
    season_number: Option<u32>,
    episode_number: u32,
    name: Option<String>,
    air_date: Option<String>,
    overview: Option<String>,
}

#[derive(Deserialize)]
struct RawSeasonDetail {
    #[serde(default)]
    episodes: Vec<RawEpisode>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::extract::Query;
    use axum::http::HeaderMap;
    use axum::routing::get;
    use axum::{Json, Router};
    use std::collections::HashMap;
    use tokio::net::TcpListener;

    async fn start_mock_tmdb() -> String {
        let app = Router::new()
            .route(
                "/search/multi",
                get(|Query(q): Query<HashMap<String, String>>, headers: HeaderMap| async move {
                    let has_key = q.contains_key("api_key") || headers.contains_key("authorization");
                    assert!(has_key, "missing auth");
                    Json(serde_json::json!({
                        "results": [
                            {
                                "id": 693134,
                                "media_type": "movie",
                                "title": "沙丘2",
                                "original_title": "Dune: Part Two",
                                "release_date": "2024-02-27",
                                "overview": "保罗·厄崔迪与弗雷曼人同行。",
                                "poster_path": "/dune2.jpg",
                                "vote_average": 8.3
                            },
                            {
                                "id": 999,
                                "media_type": "person",
                                "name": "Denis Villeneuve"
                            },
                            {
                                "id": 126308,
                                "media_type": "tv",
                                "name": "幕府将军",
                                "original_name": "Shōgun",
                                "first_air_date": "2024-02-27",
                                "overview": "1600年日本战国史诗。",
                                "poster_path": "/shogun.jpg",
                                "vote_average": 8.6
                            }
                        ]
                    }))
                }),
            )
            .route(
                "/search/movie",
                get(|| async {
                    Json(serde_json::json!({
                        "results": [{
                            "id": 693134,
                            "title": "沙丘2",
                            "original_title": "Dune: Part Two",
                            "release_date": "2024-02-27",
                            "overview": "desc",
                            "poster_path": "/dune2.jpg",
                            "vote_average": 8.3
                        }]
                    }))
                }),
            )
            .route(
                "/search/tv",
                get(|| async {
                    Json(serde_json::json!({
                        "results": [{
                            "id": 126308,
                            "name": "幕府将军",
                            "original_name": "Shōgun",
                            "first_air_date": "2024-02-27",
                            "overview": "epic",
                            "poster_path": "/shogun.jpg",
                            "vote_average": 8.6
                        }]
                    }))
                }),
            )
            .route(
                "/find/{imdb_id}",
                get(|| async {
                    Json(serde_json::json!({
                        "movie_results": [{
                            "id": 693134,
                            "title": "沙丘2",
                            "original_title": "Dune: Part Two",
                            "release_date": "2024-02-27",
                            "overview": "desc",
                            "poster_path": "/dune2.jpg",
                            "vote_average": 8.3
                        }],
                        "tv_results": []
                    }))
                }),
            )
            .route(
                "/movie/{id}",
                get(|| async {
                    Json(serde_json::json!({
                        "id": 693134,
                        "imdb_id": "tt15239678",
                        "title": "沙丘2",
                        "original_title": "Dune: Part Two",
                        "release_date": "2024-02-27",
                        "overview": "desc",
                        "poster_path": "/dune2.jpg"
                    }))
                }),
            )
            .route(
                "/tv/{id}",
                get(|| async {
                    Json(serde_json::json!({
                        "id": 126308,
                        "name": "幕府将军",
                        "original_name": "Shōgun",
                        "first_air_date": "2024-02-27",
                        "overview": "epic",
                        "poster_path": "/shogun.jpg",
                        "external_ids": { "imdb_id": "tt2788316" },
                        "seasons": [
                            {"season_number": 1, "name": "第 1 季", "episode_count": 10, "air_date": "2024-02-27"}
                        ]
                    }))
                }),
            )
            .route(
                "/tv/{id}/season/{season}",
                get(|| async {
                    Json(serde_json::json!({
                        "season_number": 1,
                        "episodes": [
                            {"season_number": 1, "episode_number": 1, "name": "Anjin", "air_date": "2024-02-27", "overview": "ep1"},
                            {"season_number": 1, "episode_number": 2, "name": "Servants of Two Masters", "air_date": "2024-02-27", "overview": "ep2"}
                        ]
                    }))
                }),
            );

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        format!("http://{addr}")
    }

    #[tokio::test]
    async fn tmdb_client_v3_and_bearer_endpoints() {
        let base_url = start_mock_tmdb().await;
        let http = HttpClients::new(None).unwrap();

        // v3 API key mode
        let client_v3 =
            TmdbClient::with_base_url("0123456789abcdef0123456789abcdef".into(), http.client(false), &base_url);
        let multi = client_v3.search_multi("沙丘").await.unwrap();
        assert_eq!(multi.len(), 2); // person filtered out
        assert_eq!(multi[0].tmdb_id, 693134);
        assert_eq!(multi[0].media_type, MediaType::Movie);
        assert_eq!(multi[0].year, Some(2024));
        assert_eq!(multi[1].media_type, MediaType::Tv);

        let movies = client_v3.search_movie("沙丘2", Some(2024)).await.unwrap();
        assert_eq!(movies.len(), 1);
        assert_eq!(movies[0].tmdb_id, 693134);

        let tvs = client_v3.search_tv("幕府将军", Some(2024)).await.unwrap();
        assert_eq!(tvs.len(), 1);
        assert_eq!(tvs[0].tmdb_id, 126308);

        // Bearer JWT mode
        let jwt = "eyJhbGciOiJIUzI1NiJ9.eyJhdWQiOiJ0ZXN0In0.signature_payload_here";
        let client_v4 = TmdbClient::with_base_url(jwt.into(), http.client(false), &base_url);
        let found = client_v4.find_by_imdb_id("tt15239678").await.unwrap().unwrap();
        assert_eq!(found.tmdb_id, 693134);

        let movie = client_v4.get_movie_detail(693134).await.unwrap();
        assert_eq!(movie.imdb_id.as_deref(), Some("tt15239678"));
        assert!(movie.seasons.is_empty());

        let tv = client_v4.get_tv_detail(126308).await.unwrap();
        assert_eq!(tv.imdb_id.as_deref(), Some("tt2788316"));
        assert_eq!(tv.seasons.len(), 1);
        assert_eq!(tv.seasons[0].episode_count, 10);

        let eps = client_v4.get_tv_season_episodes(126308, 1).await.unwrap();
        assert_eq!(eps.len(), 2);
        assert_eq!(eps[1].episode_number, 2);
    }

    #[tokio::test]
    async fn tmdb_errors_never_leak_api_key() {
        let secret_key = "supersecret_tmdb_v3_key_9876543210";
        let http = HttpClients::new(None).unwrap();

        // 1. Transport error (closed local port)
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let closed_addr = listener.local_addr().unwrap();
        drop(listener);
        let dead_client = TmdbClient::with_base_url(
            secret_key.into(),
            http.client(false),
            format!("http://{closed_addr}"),
        );
        let err = dead_client.get_movie_detail(1).await.unwrap_err();
        let err_msg = err.to_string();
        assert!(
            !err_msg.contains(secret_key),
            "transport error leaked api_key: {err_msg}"
        );

        // 2. JSON decode error + 502 error body echoing secret
        let bad_app = Router::new()
            .route("/movie/{id}", get(|| async { "not-valid-json" }))
            .route(
                "/tv/{id}",
                get(move || async move {
                    (
                        StatusCode::BAD_GATEWAY,
                        format!("upstream error for api_key={secret_key}"),
                    )
                }),
            );
        let bad_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let bad_addr = bad_listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(bad_listener, bad_app).await.unwrap();
        });

        let bad_client = TmdbClient::with_base_url(
            secret_key.into(),
            http.client(false),
            format!("http://{bad_addr}"),
        );

        let decode_err = bad_client.get_movie_detail(1).await.unwrap_err().to_string();
        assert!(
            !decode_err.contains(secret_key),
            "decode error leaked api_key: {decode_err}"
        );

        let status_err = bad_client.get_tv_detail(1).await.unwrap_err().to_string();
        assert!(
            !status_err.contains(secret_key),
            "status error leaked api_key: {status_err}"
        );
    }
}
