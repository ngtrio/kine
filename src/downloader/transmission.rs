use std::path::Path;
use std::sync::Arc;

use async_trait::async_trait;
use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use reqwest::{Client, StatusCode};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::RwLock;

use crate::domain::{
    AddTorrentRequest, Downloader, DownloaderTorrent, TorrentFileInfo, TorrentState,
};
use crate::error::{AppError, AppResult};

const SESSION_HEADER: &str = "X-Transmission-Session-Id";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TransmissionSessionInfo {
    pub version: String,
    pub rpc_version: Option<i64>,
    pub download_dir: Option<String>,
}

/// Multi-instance Transmission JSON-RPC client with automatic HTTP 409 CSRF session handshake.
#[derive(Clone)]
pub struct TransmissionClient {
    id: i64,
    rpc_url: String,
    username: Option<String>,
    password: Option<String>,
    client: Client,
    session_id: Arc<RwLock<Option<String>>>,
}

impl TransmissionClient {
    pub fn new(
        id: i64,
        rpc_url: impl Into<String>,
        username: Option<String>,
        password: Option<String>,
        client: Client,
    ) -> Self {
        Self {
            id,
            rpc_url: rpc_url.into().trim().to_string(),
            username: username.filter(|s| !s.trim().is_empty()),
            password: password.filter(|s| !s.is_empty()),
            client,
            session_id: Arc::new(RwLock::new(None)),
        }
    }

    pub fn rpc_url(&self) -> &str {
        &self.rpc_url
    }

    async fn send_rpc_once(&self, body: &Value, session_id: Option<&str>) -> AppResult<reqwest::Response> {
        let mut req = self.client.post(&self.rpc_url).json(body);

        if let Some(ref user) = self.username {
            req = req.basic_auth(user, self.password.as_deref());
        } else if let Some(ref pass) = self.password {
            req = req.basic_auth("", Some(pass));
        }

        if let Some(sid) = session_id {
            req = req.header(SESSION_HEADER, sid);
        }

        req.send().await.map_err(|e| {
            AppError::Internal(anyhow::anyhow!(
                "Transmission RPC request failed: {}",
                e.without_url()
            ))
        })
    }

    /// Perform a Transmission JSON-RPC call, automatically handling the 409 Conflict
    /// `X-Transmission-Session-Id` handshake and retrying once.
    async fn call(&self, method: &str, arguments: Value) -> AppResult<Value> {
        let body = json!({
            "method": method,
            "arguments": arguments,
        });

        let cached_sid = self.session_id.read().await.clone();
        let mut resp = self.send_rpc_once(&body, cached_sid.as_deref()).await?;

        if resp.status() == StatusCode::CONFLICT {
            let new_sid = resp
                .headers()
                .get(SESSION_HEADER)
                .and_then(|v| v.to_str().ok())
                .map(str::to_string)
                .ok_or_else(|| {
                    AppError::Internal(anyhow::anyhow!(
                        "Transmission returned 409 Conflict without {SESSION_HEADER} header"
                    ))
                })?;

            *self.session_id.write().await = Some(new_sid.clone());
            resp = self.send_rpc_once(&body, Some(&new_sid)).await?;
        }

        let status = resp.status();
        if status == StatusCode::UNAUTHORIZED || status == StatusCode::FORBIDDEN {
            return Err(AppError::BadRequest(format!(
                "Transmission authentication failed (HTTP {status})"
            )));
        }
        if !status.is_success() {
            let text = resp.text().await.unwrap_or_default();
            return Err(AppError::Internal(anyhow::anyhow!(
                "Transmission RPC HTTP {status}: {}",
                truncate_for_log(&text, 240)
            )));
        }

        let parsed: RpcResponse = resp.json().await.map_err(|e| {
            AppError::Internal(anyhow::anyhow!(
                "failed to parse Transmission RPC JSON: {}",
                e.without_url()
            ))
        })?;

        if parsed.result != "success" {
            return Err(AppError::Internal(anyhow::anyhow!(
                "Transmission RPC '{method}' failed: {}",
                parsed.result
            )));
        }

        Ok(parsed.arguments.unwrap_or_else(|| json!({})))
    }

    /// Test connectivity and fetch Transmission server version via `session-get`.
    pub async fn test_connection(&self) -> AppResult<TransmissionSessionInfo> {
        let args = self
            .call(
                "session-get",
                json!({
                    "fields": ["version", "rpc-version", "download-dir"]
                }),
            )
            .await?;

        let version = args
            .get("version")
            .and_then(Value::as_str)
            .unwrap_or("unknown")
            .to_string();
        let rpc_version = args.get("rpc-version").and_then(Value::as_i64);
        let download_dir = args
            .get("download-dir")
            .and_then(Value::as_str)
            .map(str::to_string);

        Ok(TransmissionSessionInfo {
            version,
            rpc_version,
            download_dir,
        })
    }

    /// Explicitly apply labels to a torrent via `torrent-set` (compatibility for Transmission 3.x).
    async fn set_labels_best_effort(&self, hash: &str, labels: &[String]) {
        if labels.is_empty() {
            return;
        }
        if let Err(err) = self
            .call(
                "torrent-set",
                json!({
                    "ids": [hash],
                    "labels": labels,
                }),
            )
            .await
        {
            tracing::debug!(
                error = %err,
                hash = %hash,
                "torrent-set labels failed (ignored; torrent-add already supplied labels)"
            );
        }
    }
}

#[async_trait]
impl Downloader for TransmissionClient {
    fn id(&self) -> i64 {
        self.id
    }

    async fn default_download_dir(&self) -> AppResult<String> {
        let args = self
            .call(
                "session-get",
                json!({
                    "fields": ["download-dir"]
                }),
            )
            .await?;

        args.get("download-dir")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .ok_or_else(|| {
                AppError::Internal(anyhow::anyhow!(
                    "Transmission session-get response missing download-dir"
                ))
            })
    }

    async fn add_torrent(&self, req: AddTorrentRequest) -> AppResult<String> {
        if req.torrent_bytes.is_empty() {
            return Err(AppError::BadRequest(
                "torrent payload is empty".to_string(),
            ));
        }

        let mut arguments = serde_json::Map::new();
        arguments.insert(
            "metainfo".to_string(),
            Value::String(BASE64.encode(&req.torrent_bytes)),
        );
        arguments.insert("paused".to_string(), Value::Bool(req.paused));

        if let Some(ref dir) = req.download_dir {
            let trimmed = dir.trim();
            if !trimmed.is_empty() {
                arguments.insert("download-dir".to_string(), Value::String(trimmed.to_string()));
            }
        }
        if !req.labels.is_empty() {
            arguments.insert("labels".to_string(), json!(req.labels));
        }

        let args = self.call("torrent-add", Value::Object(arguments)).await?;

        let entry = args
            .get("torrent-added")
            .or_else(|| args.get("torrent-duplicate"))
            .ok_or_else(|| {
                AppError::Internal(anyhow::anyhow!(
                    "Transmission torrent-add response missing torrent-added/torrent-duplicate"
                ))
            })?;

        let hash = entry
            .get("hashString")
            .and_then(Value::as_str)
            .map(str::to_ascii_lowercase)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                AppError::Internal(anyhow::anyhow!(
                    "Transmission torrent-add response missing hashString"
                ))
            })?;

        // Ensure Transmission 3.x instances also receive labels (4.x handles them in torrent-add).
        if !req.labels.is_empty() {
            self.set_labels_best_effort(&hash, &req.labels).await;
        }

        Ok(hash)
    }

    async fn list_torrents(&self) -> AppResult<Vec<DownloaderTorrent>> {
        let args = self
            .call(
                "torrent-get",
                json!({
                    "fields": [
                        "id",
                        "hashString",
                        "name",
                        "downloadDir",
                        "labels",
                        "percentDone",
                        "totalSize",
                        "isFinished",
                        "leftUntilDone",
                        "error",
                        "errorString",
                        "status",
                        "rateDownload",
                        "rateUpload",
                        "eta",
                        "uploadRatio"
                    ]
                }),
            )
            .await?;

        let parsed: TorrentGetArgs = serde_json::from_value(args).map_err(|e| {
            AppError::Internal(anyhow::anyhow!(
                "failed to decode Transmission torrent-get response: {e}"
            ))
        })?;

        Ok(parsed
            .torrents
            .into_iter()
            .map(|t| {
                // Transmission RPC `error` enum:
                // 0 = OK, 1 = tracker warning, 2 = tracker error, 3 = local filesystem error.
                let local_error = if t.error == 3 {
                    let msg = t.error_string.trim();
                    Some(if msg.is_empty() {
                        "Transmission local filesystem error".to_string()
                    } else {
                        msg.to_string()
                    })
                } else {
                    None
                };
                let state = match t.status {
                    Some(0) => TorrentState::Stopped,
                    Some(1 | 2) => TorrentState::Checking,
                    Some(3) => TorrentState::Queued,
                    Some(4) => TorrentState::Downloading,
                    Some(5 | 6) => TorrentState::Seeding,
                    _ => TorrentState::Unknown,
                };
                let is_complete = local_error.is_none()
                    && ((t.percent_done >= 1.0 && t.left_until_done.unwrap_or(0) == 0)
                        || t.is_finished);
                let eta_secs = t.eta.filter(|&v| v >= 0);
                let upload_ratio = if t.upload_ratio.is_finite() && t.upload_ratio >= 0.0 {
                    t.upload_ratio
                } else {
                    0.0
                };
                DownloaderTorrent {
                    info_hash: t.hash_string.to_ascii_lowercase(),
                    name: t.name,
                    download_dir: t.download_dir,
                    labels: t.labels,
                    percent_done: t.percent_done.clamp(0.0, 1.0),
                    total_size: t.total_size,
                    is_finished: is_complete,
                    local_error,
                    state,
                    rate_download: t.rate_download,
                    rate_upload: t.rate_upload,
                    eta_secs,
                    upload_ratio,
                }
            })
            .collect())
    }

    async fn get_torrent_files(&self, hash: &str) -> AppResult<Vec<TorrentFileInfo>> {
        let target_hash = hash.trim().to_ascii_lowercase();
        let args = self
            .call(
                "torrent-get",
                json!({
                    "ids": [target_hash],
                    "fields": ["hashString", "files"]
                }),
            )
            .await?;

        let parsed: TorrentFilesArgs = serde_json::from_value(args).map_err(|e| {
            AppError::Internal(anyhow::anyhow!(
                "failed to decode Transmission torrent files response: {e}"
            ))
        })?;

        let Some(torrent) = parsed.torrents.into_iter().next() else {
            return Ok(Vec::new());
        };

        Ok(torrent
            .files
            .into_iter()
            .map(|f| TorrentFileInfo {
                relative_path: f.name,
                length: f.length,
            })
            .collect())
    }

    async fn pause_torrent(&self, hash: &str) -> AppResult<()> {
        let target_hash = hash.trim().to_ascii_lowercase();
        if target_hash.is_empty() {
            return Ok(());
        }
        self.call("torrent-stop", json!({ "ids": [target_hash] }))
            .await?;
        Ok(())
    }

    async fn resume_torrent(&self, hash: &str) -> AppResult<()> {
        let target_hash = hash.trim().to_ascii_lowercase();
        if target_hash.is_empty() {
            return Ok(());
        }
        self.call("torrent-start", json!({ "ids": [target_hash] }))
            .await?;
        Ok(())
    }

    async fn remove_torrent(&self, hash: &str, delete_local_data: bool) -> AppResult<()> {
        let target_hash = hash.trim().to_ascii_lowercase();
        if target_hash.is_empty() {
            return Ok(());
        }
        self.call(
            "torrent-remove",
            json!({
                "ids": [target_hash],
                "delete-local-data": delete_local_data,
            }),
        )
        .await?;
        Ok(())
    }
}

/// Rebase a Transmission-reported `downloadDir` into Kine's local filesystem by stripping
/// Transmission's `session.download-dir` root and joining the relative subpath onto
/// Kine's configured `local_download_dir`.
///
/// Returns `None` when `remote_torrent_dir` is outside `remote_session_root`.
pub fn rebase_remote_download_dir(
    remote_torrent_dir: &str,
    remote_session_root: &str,
    local_download_dir: &str,
) -> Option<String> {
    let remote_dir = Path::new(remote_torrent_dir.trim());
    let remote_root = Path::new(remote_session_root.trim());
    let local_root = Path::new(local_download_dir.trim());

    if remote_dir.as_os_str().is_empty()
        || remote_root.as_os_str().is_empty()
        || local_root.as_os_str().is_empty()
    {
        return None;
    }

    let rel = remote_dir.strip_prefix(remote_root).ok()?;
    let mapped = if rel.as_os_str().is_empty() {
        local_root.to_path_buf()
    } else {
        local_root.join(rel)
    };
    Some(mapped.to_string_lossy().to_string())
}

/// Determine whether a torrent not originally pushed by Kine qualifies for automatic manual takeover.
/// Matches when the torrent is completed without local errors AND its labels contain
/// `managed_label` (case-insensitive).
pub fn should_takeover(torrent: &DownloaderTorrent, managed_label: &str) -> bool {
    if torrent.local_error.is_some() || (!torrent.is_finished && torrent.percent_done < 1.0) {
        return false;
    }

    let label = managed_label.trim();
    !label.is_empty()
        && torrent
            .labels
            .iter()
            .any(|l| l.trim().eq_ignore_ascii_case(label))
}

#[derive(Debug, Deserialize)]
struct RpcResponse {
    result: String,
    arguments: Option<Value>,
}

#[derive(Debug, Deserialize)]
struct TorrentGetArgs {
    #[serde(default)]
    torrents: Vec<RawTorrent>,
}

#[derive(Debug, Deserialize)]
struct RawTorrent {
    #[serde(rename = "hashString")]
    hash_string: String,
    #[serde(default)]
    name: String,
    #[serde(rename = "downloadDir", default)]
    download_dir: String,
    #[serde(default)]
    labels: Vec<String>,
    #[serde(rename = "percentDone", default)]
    percent_done: f64,
    #[serde(rename = "totalSize", default)]
    total_size: u64,
    #[serde(rename = "isFinished", default)]
    is_finished: bool,
    #[serde(rename = "leftUntilDone", default)]
    left_until_done: Option<u64>,
    #[serde(default)]
    error: i64,
    #[serde(rename = "errorString", default)]
    error_string: String,
    #[serde(default)]
    status: Option<i64>,
    #[serde(rename = "rateDownload", default)]
    rate_download: u64,
    #[serde(rename = "rateUpload", default)]
    rate_upload: u64,
    #[serde(default)]
    eta: Option<i64>,
    #[serde(rename = "uploadRatio", default)]
    upload_ratio: f64,
}

#[derive(Debug, Deserialize)]
struct TorrentFilesArgs {
    #[serde(default)]
    torrents: Vec<RawTorrentWithFiles>,
}

#[derive(Debug, Deserialize)]
struct RawTorrentWithFiles {
    #[serde(default)]
    files: Vec<RawTorrentFile>,
}

#[derive(Debug, Deserialize)]
struct RawTorrentFile {
    name: String,
    #[serde(default)]
    length: u64,
}

fn truncate_for_log(input: &str, max_len: usize) -> String {
    if input.len() <= max_len {
        input.to_string()
    } else {
        let mut end = max_len;
        while !input.is_char_boundary(end) && end > 0 {
            end -= 1;
        }
        format!("{}...", &input[..end])
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use axum::extract::State;
    use axum::http::{HeaderMap, HeaderValue, StatusCode};
    use axum::response::{IntoResponse, Response};
    use axum::routing::post;
    use axum::{Json, Router};

    use super::*;

    #[derive(Clone)]
    struct MockTrState {
        expected_sid: String,
        handshake_count: Arc<AtomicUsize>,
        seen_labels: Arc<RwLock<Vec<String>>>,
        paused: Arc<RwLock<Vec<String>>>,
        resumed: Arc<RwLock<Vec<String>>>,
        removed: Arc<RwLock<Vec<(String, bool)>>>,
    }

    async fn mock_rpc(
        State(state): State<MockTrState>,
        headers: HeaderMap,
        Json(body): Json<Value>,
    ) -> Response {
        let sid = headers
            .get(SESSION_HEADER)
            .and_then(|v| v.to_str().ok());

        if sid != Some(state.expected_sid.as_str()) {
            state.handshake_count.fetch_add(1, Ordering::SeqCst);
            let mut resp = StatusCode::CONFLICT.into_response();
            resp.headers_mut().insert(
                SESSION_HEADER,
                HeaderValue::from_str(&state.expected_sid).unwrap(),
            );
            return resp;
        }

        let method = body.get("method").and_then(Value::as_str).unwrap_or("");
        match method {
            "session-get" => Json(json!({
                "result": "success",
                "arguments": {
                    "version": "4.0.5 (a6fe2a64aa)",
                    "rpc-version": 17,
                    "download-dir": "/data/downloads"
                }
            }))
            .into_response(),
            "torrent-add" => {
                if let Some(labels) = body
                    .pointer("/arguments/labels")
                    .and_then(Value::as_array)
                {
                    let parsed: Vec<String> = labels
                        .iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect();
                    *state.seen_labels.write().await = parsed;
                }
                Json(json!({
                    "result": "success",
                    "arguments": {
                        "torrent-added": {
                            "id": 7,
                            "name": "Inception.2010.2160p.mkv",
                            "hashString": "ABCDEF0123456789ABCDEF0123456789ABCDEF01"
                        }
                    }
                }))
                .into_response()
            }
            "torrent-set" => Json(json!({
                "result": "success",
                "arguments": {}
            }))
            .into_response(),
            "torrent-stop" => {
                if let Some(ids) = body.pointer("/arguments/ids").and_then(Value::as_array) {
                    let mut guard = state.paused.write().await;
                    for id in ids.iter().filter_map(Value::as_str) {
                        guard.push(id.to_string());
                    }
                }
                Json(json!({
                    "result": "success",
                    "arguments": {}
                }))
                .into_response()
            }
            "torrent-start" => {
                if let Some(ids) = body.pointer("/arguments/ids").and_then(Value::as_array) {
                    let mut guard = state.resumed.write().await;
                    for id in ids.iter().filter_map(Value::as_str) {
                        guard.push(id.to_string());
                    }
                }
                Json(json!({
                    "result": "success",
                    "arguments": {}
                }))
                .into_response()
            }
            "torrent-remove" => {
                let delete_local = body
                    .pointer("/arguments/delete-local-data")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                if let Some(ids) = body.pointer("/arguments/ids").and_then(Value::as_array) {
                    let mut guard = state.removed.write().await;
                    for id in ids.iter().filter_map(Value::as_str) {
                        guard.push((id.to_string(), delete_local));
                    }
                }
                Json(json!({
                    "result": "success",
                    "arguments": {}
                }))
                .into_response()
            }
            "torrent-get" => {
                if body.pointer("/arguments/ids").is_some() {
                    Json(json!({
                        "result": "success",
                        "arguments": {
                            "torrents": [{
                                "hashString": "abcdef0123456789abcdef0123456789abcdef01",
                                "files": [
                                    { "name": "Inception.2010/Inception.2010.2160p.mkv", "length": 15000000000_u64 },
                                    { "name": "Inception.2010/Inception.2010.2160p.chs.srt", "length": 82410_u64 }
                                ]
                            }]
                        }
                    }))
                    .into_response()
                } else {
                    Json(json!({
                        "result": "success",
                        "arguments": {
                            "torrents": [
                                {
                                    "id": 7,
                                    "hashString": "ABCDEF0123456789ABCDEF0123456789ABCDEF01",
                                    "name": "Inception.2010",
                                    "downloadDir": "/data/downloads/movies",
                                    "labels": ["kine"],
                                    "percentDone": 1.0,
                                    "totalSize": 15000082410_u64,
                                    "isFinished": false,
                                    "leftUntilDone": 0,
                                    "status": 6,
                                    "rateDownload": 0,
                                    "rateUpload": 512000,
                                    "eta": -1,
                                    "uploadRatio": 1.25
                                },
                                {
                                    "id": 8,
                                    "hashString": "1111111111111111111111111111111111111111",
                                    "name": "InProgress.2024",
                                    "downloadDir": "/data/downloads/movies",
                                    "labels": ["kine"],
                                    "percentDone": 0.42,
                                    "totalSize": 5000000000_u64,
                                    "isFinished": false,
                                    "leftUntilDone": 2900000000_u64,
                                    "status": 4,
                                    "rateDownload": 12500000,
                                    "rateUpload": 0,
                                    "eta": 232,
                                    "uploadRatio": 0.05
                                }
                            ]
                        }
                    }))
                    .into_response()
                }
            }
            _ => Json(json!({ "result": "unrecognized method" })).into_response(),
        }
    }

    #[tokio::test]
    async fn transmission_409_handshake_and_rpc_methods() {
        let state = MockTrState {
            expected_sid: "test-session-token-123".to_string(),
            handshake_count: Arc::new(AtomicUsize::new(0)),
            seen_labels: Arc::new(RwLock::new(Vec::new())),
            paused: Arc::new(RwLock::new(Vec::new())),
            resumed: Arc::new(RwLock::new(Vec::new())),
            removed: Arc::new(RwLock::new(Vec::new())),
        };
        let app = Router::new()
            .route("/transmission/rpc", post(mock_rpc))
            .with_state(state.clone());

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let client = TransmissionClient::new(
            1,
            format!("http://{addr}/transmission/rpc"),
            Some("admin".to_string()),
            Some("secret".to_string()),
            Client::builder().no_proxy().build().unwrap(),
        );

        let info = client.test_connection().await.unwrap();
        assert_eq!(info.version, "4.0.5 (a6fe2a64aa)");
        assert_eq!(info.rpc_version, Some(17));
        assert_eq!(state.handshake_count.load(Ordering::SeqCst), 1);

        let default_dir = client.default_download_dir().await.unwrap();
        assert_eq!(default_dir, "/data/downloads");
        assert_eq!(state.handshake_count.load(Ordering::SeqCst), 1);

        // Subsequent calls reuse cached session id (no extra 409)
        let hash = client
            .add_torrent(AddTorrentRequest {
                torrent_bytes: b"d8:announce10:http://a.be".to_vec(),
                download_dir: Some("/data/downloads/movies".to_string()),
                labels: vec!["kine".to_string()],
                paused: false,
            })
            .await
            .unwrap();
        assert_eq!(hash, "abcdef0123456789abcdef0123456789abcdef01");
        assert_eq!(state.handshake_count.load(Ordering::SeqCst), 1);
        assert_eq!(*state.seen_labels.read().await, vec!["kine".to_string()]);

        let list = client.list_torrents().await.unwrap();
        assert_eq!(list.len(), 2);
        assert!(list[0].is_finished);
        assert_eq!(list[0].state, TorrentState::Seeding);
        assert_eq!(list[0].rate_upload, 512_000);
        assert_eq!(list[0].eta_secs, None);
        assert!((list[0].upload_ratio - 1.25).abs() < f64::EPSILON);

        assert!(!list[1].is_finished);
        assert_eq!(list[1].state, TorrentState::Downloading);
        assert_eq!(list[1].rate_download, 12_500_000);
        assert_eq!(list[1].eta_secs, Some(232));

        let files = client.get_torrent_files(&hash).await.unwrap();
        assert_eq!(files.len(), 2);
        assert_eq!(files[0].length, 15_000_000_000);
        assert_eq!(files[1].relative_path, "Inception.2010/Inception.2010.2160p.chs.srt");

        client.pause_torrent(&hash).await.unwrap();
        assert_eq!(*state.paused.read().await, vec![hash.clone()]);

        client.resume_torrent(&hash).await.unwrap();
        assert_eq!(*state.resumed.read().await, vec![hash.clone()]);

        client.remove_torrent(&hash, true).await.unwrap();
        assert_eq!(
            *state.removed.read().await,
            vec![(hash, true)]
        );
    }

    #[test]
    fn rebases_remote_download_dir_strictly_from_session_root() {
        assert_eq!(
            rebase_remote_download_dir("/download1", "/download1", "/data/download").as_deref(),
            Some("/data/download")
        );
        assert_eq!(
            rebase_remote_download_dir("/download1/", "/download1", "/data/download").as_deref(),
            Some("/data/download")
        );
        assert_eq!(
            rebase_remote_download_dir("/download1/movies/4k", "/download1/", "/data/download")
                .as_deref(),
            Some("/data/download/movies/4k")
        );
        assert_eq!(
            rebase_remote_download_dir(
                "/data/download/movies",
                "/data/download",
                "/data/download"
            )
            .as_deref(),
            Some("/data/download/movies")
        );
        // Segment-aware: `/download10` must NOT match `/download1`
        assert_eq!(
            rebase_remote_download_dir("/download10/movies", "/download1", "/data/download"),
            None
        );
        // Outside session root: strictly rejected (no same-path compat fallback)
        assert_eq!(
            rebase_remote_download_dir("/data/download", "/download1", "/data/download"),
            None
        );
        assert_eq!(
            rebase_remote_download_dir("", "/download1", "/data/download"),
            None
        );
    }

    #[test]
    fn manual_takeover_detection_by_managed_label() {
        let base = DownloaderTorrent {
            info_hash: "abc".to_string(),
            name: "Movie".to_string(),
            download_dir: "/download1/manual".to_string(),
            labels: vec![],
            percent_done: 1.0,
            total_size: 1000,
            is_finished: true,
            local_error: None,
            state: TorrentState::Seeding,
            rate_download: 0,
            rate_upload: 0,
            eta_secs: None,
            upload_ratio: 0.0,
        };

        // Unlabeled completed torrents are ignored
        assert!(!should_takeover(&base, "kine"));

        // Label matches (case-insensitive)
        let mut with_label = base.clone();
        with_label.labels = vec!["Kine".to_string()];
        assert!(should_takeover(&with_label, "kine"));
        assert!(!should_takeover(&with_label, "other"));
        assert!(!should_takeover(&with_label, ""));

        // Local error blocks takeover even at 100%
        let mut with_local_err = with_label.clone();
        with_local_err.local_error = Some("Permission denied (13)".to_string());
        assert!(!should_takeover(&with_local_err, "kine"));

        // Incomplete torrent is never taken over
        let mut incomplete = with_label;
        incomplete.percent_done = 0.8;
        incomplete.is_finished = false;
        assert!(!should_takeover(&incomplete, "kine"));
    }

    #[tokio::test]
    async fn transmission_handles_duplicate_and_auth_error() {
        async fn dup_or_auth(headers: HeaderMap, Json(body): Json<Value>) -> Response {
            if headers.get("authorization").is_none() {
                return StatusCode::UNAUTHORIZED.into_response();
            }
            if headers
                .get(SESSION_HEADER)
                .and_then(|v| v.to_str().ok())
                != Some("sid-dup")
            {
                let mut resp = StatusCode::CONFLICT.into_response();
                resp.headers_mut()
                    .insert(SESSION_HEADER, HeaderValue::from_static("sid-dup"));
                return resp;
            }
            if body.get("method").and_then(Value::as_str) == Some("torrent-add") {
                return Json(json!({
                    "result": "success",
                    "arguments": {
                        "torrent-duplicate": {
                            "id": 9,
                            "name": "Dup",
                            "hashString": "DEADBEEF00000000000000000000000000000000"
                        }
                    }
                }))
                .into_response();
            }
            Json(json!({ "result": "success", "arguments": {} })).into_response()
        }

        let app = Router::new().route("/transmission/rpc", post(dup_or_auth));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        // No credentials -> auth error
        let unauth = TransmissionClient::new(
            1,
            format!("http://{addr}/transmission/rpc"),
            None,
            None,
            Client::builder().no_proxy().build().unwrap(),
        );
        assert!(unauth.test_connection().await.is_err());

        // With credentials -> torrent-duplicate returns normalized lowercase hash
        let authed = TransmissionClient::new(
            1,
            format!("http://{addr}/transmission/rpc"),
            Some("user".to_string()),
            Some("pass".to_string()),
            Client::builder().no_proxy().build().unwrap(),
        );
        let hash = authed
            .add_torrent(AddTorrentRequest {
                torrent_bytes: b"dummy-torrent".to_vec(),
                download_dir: None,
                labels: vec![],
                paused: false,
            })
            .await
            .unwrap();
        assert_eq!(hash, "deadbeef00000000000000000000000000000000");
    }
}
