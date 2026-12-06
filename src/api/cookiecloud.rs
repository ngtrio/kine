use std::collections::HashMap;
use std::io::Read;
use std::time::Duration;

use axum::Json;
use axum::Router;
use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, Path, State};
use axum::http::{HeaderMap, header};
use axum::routing::{get, post};
use flate2::read::GzDecoder;
use serde::Deserialize;
use serde_json::{Value, json};
use tower_http::cors::CorsLayer;

use crate::AppState;
use crate::crypto::{CookieCloudPayload, decrypt_cookiecloud};
use crate::error::{AppError, AppResult};
use crate::indexer::cookiecloud::{
    CookieCloudSyncResult, fetch_external_encrypted, match_cookies_for_sites,
};
use crate::indexer::registry::{SiteConfig, build_nexusphp_engine};

const MAX_COOKIECLOUD_BODY_BYTES: usize = 32 * 1024 * 1024;
const MAX_COOKIECLOUD_DECOMPRESSED_BYTES: u64 = 64 * 1024 * 1024;

#[derive(Debug, Deserialize)]
pub struct CookieCloudUpdateRequest {
    pub uuid: String,
    pub encrypted: String,
    #[serde(default)]
    pub crypto_type: Option<String>,
}

/// Unauthenticated CookieCloud server routes (mounted at root outside admin session auth).
/// Includes permissive CORS (for chrome-extension:// popup/background requests),
/// 32 MiB upload body limit, and transparent gzip request decompression.
pub fn cookiecloud_router() -> Router<AppState> {
    Router::new()
        .route("/cookiecloud", get(cookiecloud_root))
        .route("/cookiecloud/", get(cookiecloud_root))
        .route("/cookiecloud/update", post(update_cookiecloud))
        .route(
            "/cookiecloud/get/{uuid}",
            get(get_cookiecloud).post(get_cookiecloud),
        )
        .layer(DefaultBodyLimit::max(MAX_COOKIECLOUD_BODY_BYTES))
        .layer(CorsLayer::permissive())
}

async fn cookiecloud_root() -> Json<Value> {
    Json(json!({
        "action": "done",
        "message": "Kine CookieCloud server is running"
    }))
}

fn decode_cookiecloud_body(headers: &HeaderMap, body: &[u8]) -> AppResult<CookieCloudUpdateRequest> {
    let header_gzip = headers
        .get(header::CONTENT_ENCODING)
        .and_then(|v| v.to_str().ok())
        .map(|v| v.to_ascii_lowercase().contains("gzip"))
        .unwrap_or(false);
    let magic_gzip = body.len() >= 2 && body[0] == 0x1f && body[1] == 0x8b;

    let json_bytes = if header_gzip || magic_gzip {
        let decoder = GzDecoder::new(body);
        let mut out = Vec::new();
        let mut limited = decoder.take(MAX_COOKIECLOUD_DECOMPRESSED_BYTES + 1);
        limited.read_to_end(&mut out).map_err(|e| {
            tracing::warn!(error = %e, "Failed to gunzip CookieCloud request body");
            AppError::BadRequest(format!("failed to decompress gzip body: {e}"))
        })?;
        if (out.len() as u64) > MAX_COOKIECLOUD_DECOMPRESSED_BYTES {
            return Err(AppError::BadRequest(
                "CookieCloud decompressed payload exceeds 64 MiB limit".to_string(),
            ));
        }
        out
    } else {
        body.to_vec()
    };

    serde_json::from_slice::<CookieCloudUpdateRequest>(&json_bytes).map_err(|e| {
        tracing::warn!(error = %e, "Failed to parse CookieCloud update JSON body");
        AppError::BadRequest(format!("invalid CookieCloud JSON body: {e}"))
    })
}

async fn update_cookiecloud(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> AppResult<Json<Value>> {
    let req = decode_cookiecloud_body(&headers, &body)?;
    let uuid = req.uuid.trim();
    let encrypted = req.encrypted.trim();
    if uuid.is_empty() || uuid.len() > 128 {
        return Err(AppError::BadRequest("invalid CookieCloud uuid".to_string()));
    }
    if encrypted.is_empty() {
        return Err(AppError::BadRequest(
            "empty CookieCloud encrypted payload".to_string(),
        ));
    }

    let settings = state.db.load_settings(&state.cipher).await?;
    if uuid != settings.cookiecloud_uuid.as_str() {
        tracing::warn!(
            received_uuid = %uuid,
            "Rejected CookieCloud upload: UUID does not match Kine settings"
        );
        return Err(AppError::Forbidden(
            "CookieCloud UUID 与系统配置不匹配，请将 Kine 系统设置中的 UUID 填入浏览器插件"
                .to_string(),
        ));
    }

    tracing::debug!(
        uuid = %uuid,
        crypto_type = req.crypto_type.as_deref().unwrap_or("auto"),
        encrypted_len = encrypted.len(),
        "Received CookieCloud payload upload"
    );

    state.db.upsert_cookiecloud_blob(uuid, encrypted).await?;

    if let Some(ref password) = settings.cookiecloud_password {
        match decrypt_cookiecloud(uuid, password, encrypted) {
            Ok(payload) => {
                if let Err(err) = apply_cookiecloud_payload(&state, &payload).await {
                    tracing::warn!(error = %err, "CookieCloud site sync after upload failed");
                }
            }
            Err(err) => {
                tracing::warn!(error = %err, "Failed to decrypt uploaded CookieCloud payload");
                let _ = state
                    .db
                    .record_event(
                        "warn",
                        "cookiecloud",
                        "CookieCloud 解密失败",
                        &format!("已保存密文，但使用当前端到端密码解密失败：{err}"),
                        None,
                    )
                    .await;
            }
        }
    }

    Ok(Json(json!({ "action": "done" })))
}

async fn get_cookiecloud(
    State(state): State<AppState>,
    Path(uuid): Path<String>,
) -> AppResult<Json<Value>> {
    let Some(blob) = state.db.get_cookiecloud_blob(uuid.trim()).await? else {
        return Err(AppError::NotFound(format!(
            "CookieCloud blob '{uuid}' not found"
        )));
    };
    Ok(Json(json!({ "encrypted": blob.encrypted })))
}

/// Trigger a full CookieCloud sync using the configured mode (`builtin` or `external`).
pub async fn sync_from_cookiecloud(state: &AppState) -> AppResult<CookieCloudSyncResult> {
    let settings = state.db.load_settings(&state.cipher).await?;
    let password = settings
        .cookiecloud_password
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            AppError::BadRequest("请先在系统设置中配置 CookieCloud 端到端加密密码".to_string())
        })?;

    let encrypted = if settings.cookiecloud_mode == "external" {
        let external_url = settings
            .cookiecloud_external_url
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                AppError::BadRequest("外部拉取模式下必须配置外部 CookieCloud 地址".to_string())
            })?;
        let pulled =
            fetch_external_encrypted(&state.http_clients, external_url, &settings.cookiecloud_uuid)
                .await?;
        let _ = state
            .db
            .upsert_cookiecloud_blob(&settings.cookiecloud_uuid, &pulled)
            .await;
        pulled
    } else {
        let blob = state
            .db
            .get_cookiecloud_blob(&settings.cookiecloud_uuid)
            .await?
            .ok_or_else(|| {
                AppError::NotFound(
                    "尚未收到 CookieCloud 推送数据，请先在浏览器扩展中点击同步".to_string(),
                )
            })?;
        blob.encrypted
    };

    let payload = decrypt_cookiecloud(&settings.cookiecloud_uuid, password, &encrypted)?;
    apply_cookiecloud_payload(state, &payload).await
}

/// Match decrypted CookieCloud cookies to `sites`, update encrypted cookies, and attempt
/// `usercp.php` passkey extraction for NexusPHP sites that do not yet have a passkey.
pub async fn apply_cookiecloud_payload(
    state: &AppState,
    payload: &CookieCloudPayload,
) -> AppResult<CookieCloudSyncResult> {
    let sites = state.db.list_sites(&state.cipher).await?;
    let site_configs: Vec<SiteConfig> = sites.iter().map(SiteConfig::from).collect();
    let by_id: HashMap<i64, &SiteConfig> = site_configs.iter().map(|s| (s.id, s)).collect();

    let matches = match_cookies_for_sites(payload, &site_configs);
    let mut matched_sites = Vec::with_capacity(matches.len());
    let mut updated_count = 0usize;

    for matched in matches {
        state
            .db
            .update_site_credentials(
                matched.site_id,
                Some(&matched.cookie_header),
                None,
                &state.cipher,
            )
            .await?;
        updated_count += 1;
        matched_sites.push(matched.site_code.clone());

        if let Some(&site_cfg) = by_id.get(&matched.site_id) {
            let needs_passkey = site_cfg.engine == "nexusphp"
                && site_cfg
                    .passkey
                    .as_deref()
                    .map(str::trim)
                    .unwrap_or("")
                    .is_empty();

            if needs_passkey {
                let mut updated_cfg = site_cfg.clone();
                updated_cfg.cookie = Some(matched.cookie_header.clone());
                if let Ok(engine) = build_nexusphp_engine(
                    &updated_cfg,
                    state.http_clients.clone(),
                    state.rate_limiter.clone(),
                    &state.templates,
                ) {
                    match tokio::time::timeout(Duration::from_secs(15), engine.fetch_passkey())
                        .await
                    {
                        Ok(Ok(Some(passkey))) => {
                            if let Err(err) = state
                                .db
                                .update_site_credentials(
                                    matched.site_id,
                                    None,
                                    Some(&passkey),
                                    &state.cipher,
                                )
                                .await
                            {
                                tracing::warn!(
                                    site = %matched.site_code,
                                    error = %err,
                                    "Failed to store extracted passkey"
                                );
                            } else {
                                tracing::info!(
                                    site = %matched.site_code,
                                    "Automatically extracted NexusPHP passkey from usercp.php"
                                );
                            }
                        }
                        Ok(Ok(None)) => {
                            tracing::debug!(
                                site = %matched.site_code,
                                "No passkey matched in usercp.php"
                            );
                        }
                        Ok(Err(err)) => {
                            tracing::warn!(
                                site = %matched.site_code,
                                error = %err,
                                "Passkey extraction from usercp.php failed"
                            );
                        }
                        Err(_) => {
                            tracing::warn!(
                                site = %matched.site_code,
                                "Passkey extraction from usercp.php timed out"
                            );
                        }
                    }
                }
            }
        }
    }

    let summary = if matched_sites.is_empty() {
        "CookieCloud 同步完成，但未匹配到已配置的站点域名".to_string()
    } else {
        format!(
            "CookieCloud 同步成功，已更新 {} 个站点：{}",
            updated_count,
            matched_sites.join(", ")
        )
    };
    let _ = state
        .db
        .record_event("info", "cookiecloud", "CookieCloud 凭据同步", &summary, None)
        .await;

    Ok(CookieCloudSyncResult {
        matched_sites,
        updated_count,
    })
}
