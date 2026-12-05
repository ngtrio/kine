use std::collections::HashSet;
use std::path::Path;
use std::sync::Arc;

use async_trait::async_trait;
use reqwest::Client;
use serde::Deserialize;
use serde_json::json;
use tokio::sync::RwLock;

use crate::db::AppSettings;
use crate::domain::MediaServer;
use crate::error::{AppError, AppResult};
use crate::http::HttpClients;

/// Emby / Jellyfin HTTP API client implementing `MediaServer`.
#[derive(Clone)]
pub struct EmbyClient {
    base_url: String,
    api_key: String,
    client: Client,
    cached_user_id: Arc<RwLock<Option<String>>>,
}

impl EmbyClient {
    pub fn new(base_url: impl Into<String>, api_key: impl Into<String>, client: Client) -> Self {
        Self {
            base_url: base_url.into().trim().trim_end_matches('/').to_string(),
            api_key: api_key.into().trim().to_string(),
            client,
            cached_user_id: Arc::new(RwLock::new(None)),
        }
    }

    /// Build an `EmbyClient` if both `emby_url` and `emby_api_key` are configured in settings.
    pub fn from_settings(settings: &AppSettings, http_clients: &HttpClients) -> Option<Self> {
        let url = settings.emby_url.as_deref()?.trim();
        let key = settings.emby_api_key.as_deref()?.trim();
        if url.is_empty() || key.is_empty() {
            return None;
        }
        Some(Self::new(url, key, http_clients.client(false)))
    }

    async fn resolve_user_id(&self) -> AppResult<String> {
        if let Some(uid) = self.cached_user_id.read().await.clone() {
            return Ok(uid);
        }

        let url = format!("{}/Users", self.base_url);
        let resp = self
            .client
            .get(&url)
            .header("X-Emby-Token", &self.api_key)
            .send()
            .await
            .map_err(|e| {
                AppError::Internal(anyhow::anyhow!(
                    "Emby /Users request failed: {}",
                    e.without_url()
                ))
            })?;

        let status = resp.status();
        if !status.is_success() {
            return Err(AppError::Internal(anyhow::anyhow!(
                "Emby /Users returned HTTP {status}"
            )));
        }

        let users: Vec<EmbyUser> = resp.json().await.map_err(|e| {
            AppError::Internal(anyhow::anyhow!(
                "failed to parse Emby /Users response: {}",
                e.without_url()
            ))
        })?;

        let chosen = users
            .iter()
            .find(|u| u.policy.as_ref().is_some_and(|p| p.is_administrator))
            .or_else(|| users.first())
            .ok_or_else(|| {
                AppError::Internal(anyhow::anyhow!("Emby returned no users"))
            })?;

        *self.cached_user_id.write().await = Some(chosen.id.clone());
        Ok(chosen.id.clone())
    }

    async fn fetch_items(&self, user_id: &str, query: &[(&str, String)]) -> AppResult<Vec<EmbyItem>> {
        let url = format!("{}/Users/{user_id}/Items", self.base_url);
        let resp = self
            .client
            .get(&url)
            .header("X-Emby-Token", &self.api_key)
            .query(query)
            .send()
            .await
            .map_err(|e| {
                AppError::Internal(anyhow::anyhow!(
                    "Emby Items request failed: {}",
                    e.without_url()
                ))
            })?;

        let status = resp.status();
        if !status.is_success() {
            return Err(AppError::Internal(anyhow::anyhow!(
                "Emby Items returned HTTP {status}"
            )));
        }

        let body: EmbyItemsResponse = resp.json().await.map_err(|e| {
            AppError::Internal(anyhow::anyhow!(
                "failed to parse Emby Items response: {}",
                e.without_url()
            ))
        })?;

        Ok(body.items)
    }
}

#[async_trait]
impl MediaServer for EmbyClient {
    async fn has_movie(&self, tmdb_id: i64) -> AppResult<bool> {
        let user_id = self.resolve_user_id().await?;
        let items = self
            .fetch_items(
                &user_id,
                &[
                    ("Recursive", "true".to_string()),
                    ("IncludeItemTypes", "Movie".to_string()),
                    ("AnyProviderIdEquals", format!("tmdb.{tmdb_id}")),
                ],
            )
            .await?;

        Ok(!items.is_empty())
    }

    async fn existing_episodes(&self, tmdb_id: i64) -> AppResult<HashSet<(u32, u32)>> {
        let user_id = self.resolve_user_id().await?;
        let matches = self
            .fetch_items(
                &user_id,
                &[
                    ("Recursive", "true".to_string()),
                    ("IncludeItemTypes", "Series,Episode".to_string()),
                    ("AnyProviderIdEquals", format!("tmdb.{tmdb_id}")),
                ],
            )
            .await?;

        let mut episodes = HashSet::new();
        let mut series_ids = Vec::new();

        for item in matches {
            let item_type = item.item_type.as_deref().unwrap_or("");
            if item_type.eq_ignore_ascii_case("Episode")
                || (item.parent_index_number.is_some() && item.index_number.is_some())
            {
                if let (Some(s), Some(e)) = (item.parent_index_number, item.index_number) {
                    episodes.insert((s, e));
                }
            } else if !item.id.is_empty() {
                series_ids.push(item.id);
            }
        }

        for series_id in series_ids {
            let children = self
                .fetch_items(
                    &user_id,
                    &[
                        ("ParentId", series_id),
                        ("Recursive", "true".to_string()),
                        ("IncludeItemTypes", "Episode".to_string()),
                    ],
                )
                .await?;

            for ep in children {
                if let (Some(s), Some(e)) = (ep.parent_index_number, ep.index_number) {
                    episodes.insert((s, e));
                }
            }
        }

        Ok(episodes)
    }

    async fn refresh_path(&self, path: &Path) -> AppResult<()> {
        let url = format!("{}/Library/Media/Updated", self.base_url);
        let payload = json!({
            "Updates": [
                {
                    "Path": path.to_string_lossy(),
                    "UpdateType": "Created"
                }
            ]
        });

        let resp = self
            .client
            .post(&url)
            .header("X-Emby-Token", &self.api_key)
            .json(&payload)
            .send()
            .await
            .map_err(|e| {
                AppError::Internal(anyhow::anyhow!(
                    "Emby Library/Media/Updated failed: {}",
                    e.without_url()
                ))
            })?;

        let status = resp.status();
        if !status.is_success() {
            return Err(AppError::Internal(anyhow::anyhow!(
                "Emby Library/Media/Updated returned HTTP {status}"
            )));
        }

        Ok(())
    }
}

#[derive(Debug, Deserialize)]
struct EmbyUser {
    #[serde(rename = "Id")]
    id: String,
    #[serde(rename = "Policy")]
    policy: Option<EmbyUserPolicy>,
}

#[derive(Debug, Deserialize)]
struct EmbyUserPolicy {
    #[serde(rename = "IsAdministrator", default)]
    is_administrator: bool,
}

#[derive(Debug, Deserialize)]
struct EmbyItemsResponse {
    #[serde(rename = "Items", default)]
    items: Vec<EmbyItem>,
}

#[derive(Debug, Deserialize)]
struct EmbyItem {
    #[serde(rename = "Id", default)]
    id: String,
    #[serde(rename = "Type")]
    item_type: Option<String>,
    #[serde(rename = "ParentIndexNumber")]
    parent_index_number: Option<u32>,
    #[serde(rename = "IndexNumber")]
    index_number: Option<u32>,
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use axum::extract::{Path as AxumPath, Query, State};
    use axum::http::{HeaderMap, StatusCode};
    use axum::routing::{get, post};
    use axum::{Json, Router};
    use serde_json::Value;

    use super::*;

    #[derive(Clone, Default)]
    struct MockEmbyState {
        refreshed_paths: Arc<RwLock<Vec<String>>>,
    }

    async fn mock_users(headers: HeaderMap) -> Result<Json<Value>, StatusCode> {
        if headers.get("X-Emby-Token").and_then(|v| v.to_str().ok()) != Some("emby-secret") {
            return Err(StatusCode::UNAUTHORIZED);
        }
        Ok(Json(json!([
            { "Id": "user-1", "Policy": { "IsAdministrator": true } }
        ])))
    }

    async fn mock_items(
        AxumPath(user_id): AxumPath<String>,
        Query(params): Query<HashMap<String, String>>,
    ) -> Json<Value> {
        assert_eq!(user_id, "user-1");
        if params.get("IncludeItemTypes").map(String::as_str) == Some("Movie") {
            let has_it = params.get("AnyProviderIdEquals").map(String::as_str) == Some("tmdb.603");
            return Json(json!({
                "Items": if has_it { vec![json!({"Id": "m-1", "Type": "Movie"})] } else { vec![] }
            }));
        }

        if params.get("ParentId").map(String::as_str) == Some("series-1396") {
            return Json(json!({
                "Items": [
                    { "Id": "ep-1", "Type": "Episode", "ParentIndexNumber": 1, "IndexNumber": 1 },
                    { "Id": "ep-2", "Type": "Episode", "ParentIndexNumber": 1, "IndexNumber": 2 }
                ]
            }));
        }

        if params.get("AnyProviderIdEquals").map(String::as_str) == Some("tmdb.1396") {
            return Json(json!({
                "Items": [{ "Id": "series-1396", "Type": "Series" }]
            }));
        }

        Json(json!({ "Items": [] }))
    }

    async fn mock_refresh(
        State(state): State<MockEmbyState>,
        Json(body): Json<Value>,
    ) -> StatusCode {
        if let Some(path) = body.pointer("/Updates/0/Path").and_then(Value::as_str) {
            state.refreshed_paths.write().await.push(path.to_string());
        }
        StatusCode::NO_CONTENT
    }

    #[tokio::test]
    async fn emby_movie_episodes_and_refresh() {
        let state = MockEmbyState::default();
        let app = Router::new()
            .route("/Users", get(mock_users))
            .route("/Users/{user_id}/Items", get(mock_items))
            .route("/Library/Media/Updated", post(mock_refresh))
            .with_state(state.clone());

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let emby = EmbyClient::new(
            format!("http://{addr}"),
            "emby-secret",
            Client::builder().no_proxy().build().unwrap(),
        );

        assert!(emby.has_movie(603).await.unwrap());
        assert!(!emby.has_movie(999).await.unwrap());

        let eps = emby.existing_episodes(1396).await.unwrap();
        assert_eq!(eps.len(), 2);
        assert!(eps.contains(&(1, 1)));
        assert!(eps.contains(&(1, 2)));

        emby.refresh_path(Path::new("/data/media/TV/Breaking Bad (2008) [tmdbid=1396]"))
            .await
            .unwrap();
        let refreshed = state.refreshed_paths.read().await;
        assert_eq!(
            refreshed.as_slice(),
            &["/data/media/TV/Breaking Bad (2008) [tmdbid=1396]".to_string()]
        );
    }
}
