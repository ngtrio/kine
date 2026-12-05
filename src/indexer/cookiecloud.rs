use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use url::Url;

use crate::crypto::{CookieCloudCookie, CookieCloudPayload};
use crate::error::{AppError, AppResult};
use crate::http::HttpClients;
use crate::indexer::registry::SiteConfig;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CookieCloudSyncResult {
    pub matched_sites: Vec<String>,
    pub updated_count: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MatchedSiteCookies {
    pub site_id: i64,
    pub site_code: String,
    pub cookie_header: String,
}

#[derive(Debug, Deserialize)]
struct ExternalCookieCloudResponse {
    encrypted: String,
}

/// Extract normalized lowercase hostname from a site domain (with or without URL scheme).
pub fn extract_site_host(domain: &str) -> Option<String> {
    let trimmed = domain.trim();
    if trimmed.is_empty() {
        return None;
    }
    let normalized = if trimmed.contains("://") {
        trimmed.to_string()
    } else {
        format!("https://{trimmed}")
    };
    Url::parse(&normalized)
        .ok()
        .and_then(|u| u.host_str().map(|h| h.trim_start_matches('.').to_ascii_lowercase()))
}

/// RFC 6265-style domain matching between a site host and a cookie domain.
/// Leading dots are stripped and matching is case-insensitive.
pub fn cookie_domain_matches_host(site_host: &str, cookie_domain: &str) -> bool {
    let host = site_host.trim().trim_start_matches('.').to_ascii_lowercase();
    let dom = cookie_domain
        .trim()
        .trim_start_matches('.')
        .to_ascii_lowercase();

    if host.is_empty() || dom.is_empty() || !dom.contains('.') {
        return false;
    }

    if host == dom {
        return true;
    }

    // Cookie for parent domain (e.g. ".hdsky.me" or ".m-team.cc") applies to subdomains
    // (e.g. "www.hdsky.me" or "kp.m-team.cc").
    host.ends_with(&format!(".{dom}"))
}

/// Match decrypted CookieCloud cookies to configured sites and render clean `Cookie` headers.
pub fn match_cookies_for_sites(
    payload: &CookieCloudPayload,
    sites: &[SiteConfig],
) -> Vec<MatchedSiteCookies> {
    // Flatten all cookies along with their map key fallback domain
    let all_cookies: Vec<(&str, &CookieCloudCookie)> = payload
        .cookie_data
        .iter()
        .flat_map(|(key_domain, list)| {
            list.iter()
                .map(move |cookie| (key_domain.as_str(), cookie))
        })
        .collect();

    let mut matched = Vec::new();

    for site in sites {
        let Some(site_host) = extract_site_host(&site.domain) else {
            continue;
        };

        // BTreeMap keeps cookie output deterministic and deduplicates by cookie name.
        // More specific domain matches override broader parent-domain cookies.
        let mut by_name: BTreeMap<String, (usize, String)> = BTreeMap::new();

        for (key_domain, cookie) in &all_cookies {
            let name = cookie.name.trim();
            if name.is_empty() {
                continue;
            }
            let effective_domain = if !cookie.domain.trim().is_empty() {
                cookie.domain.as_str()
            } else {
                key_domain
            };

            if cookie_domain_matches_host(&site_host, effective_domain) {
                let specificity = effective_domain.trim_start_matches('.').len();
                match by_name.get(name) {
                    Some((prev_spec, _)) if *prev_spec > specificity => {}
                    _ => {
                        by_name.insert(name.to_string(), (specificity, cookie.value.clone()));
                    }
                }
            }
        }

        if !by_name.is_empty() {
            let cookie_header = by_name
                .into_iter()
                .map(|(k, (_, v))| format!("{k}={v}"))
                .collect::<Vec<_>>()
                .join("; ");

            matched.push(MatchedSiteCookies {
                site_id: site.id,
                site_code: site.code.clone(),
                cookie_header,
            });
        }
    }

    matched
}

/// Pull an encrypted CookieCloud payload from an external CookieCloud server (`GET {base}/get/{uuid}`).
pub async fn fetch_external_encrypted(
    http_clients: &HttpClients,
    external_url: &str,
    uuid: &str,
) -> AppResult<String> {
    let base = external_url.trim().trim_end_matches('/');
    if base.is_empty() {
        return Err(AppError::BadRequest(
            "外部 CookieCloud 地址未配置".to_string(),
        ));
    }

    let endpoint = format!("{base}/get/{uuid}");
    let client = http_clients.client(false);
    let resp = client
        .get(&endpoint)
        .send()
        .await
        .map_err(|e| {
            let err = e.without_url();
            AppError::Internal(anyhow::anyhow!("CookieCloud 请求失败: {err}"))
        })?;

    if !resp.status().is_success() {
        return Err(AppError::BadRequest(format!(
            "外部 CookieCloud 返回错误状态码 {}",
            resp.status()
        )));
    }

    let body: ExternalCookieCloudResponse = resp.json().await.map_err(|e| {
        let err = e.without_url();
        AppError::BadRequest(format!("无法解析外部 CookieCloud 响应 JSON: {err}"))
    })?;

    if body.encrypted.trim().is_empty() {
        return Err(AppError::BadRequest(
            "外部 CookieCloud 返回空的加密数据".to_string(),
        ));
    }

    Ok(body.encrypted)
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;

    fn sample_site(id: i64, code: &str, domain: &str) -> SiteConfig {
        SiteConfig {
            id,
            code: code.to_string(),
            name: code.to_string(),
            engine: "nexusphp".to_string(),
            template_id: Some(code.to_string()),
            domain: domain.to_string(),
            rss_url: None,
            cookie: None,
            api_key: None,
            passkey: None,
            use_proxy: false,
            rate_limit_ms: 2500,
            priority: 0,
            allow_hr: false,
            enabled: true,
        }
    }

    #[test]
    fn domain_matching_handles_subdomains_and_leading_dots() {
        assert!(cookie_domain_matches_host("hdsky.me", ".hdsky.me"));
        assert!(cookie_domain_matches_host("www.hdsky.me", ".hdsky.me"));
        assert!(cookie_domain_matches_host("kp.m-team.cc", "m-team.cc"));
        assert!(!cookie_domain_matches_host("evilhdsky.me", "hdsky.me"));
        assert!(!cookie_domain_matches_host("hdsky.me", ".me"));
        assert!(!cookie_domain_matches_host("hdsky.me", "chdbits.co"));
    }

    #[test]
    fn matches_cookies_and_prefers_most_specific_domain() {
        let mut cookie_data = HashMap::new();
        cookie_data.insert(
            "hdsky.me".to_string(),
            vec![
                CookieCloudCookie {
                    domain: ".hdsky.me".to_string(),
                    name: "c_secure_uid".to_string(),
                    value: "12345".to_string(),
                    path: "/".to_string(),
                    secure: true,
                    http_only: true,
                    expiration_date: None,
                },
                CookieCloudCookie {
                    domain: ".hdsky.me".to_string(),
                    name: "c_secure_pass".to_string(),
                    value: "abcdef".to_string(),
                    path: "/".to_string(),
                    secure: true,
                    http_only: true,
                    expiration_date: None,
                },
            ],
        );
        cookie_data.insert(
            "kp.m-team.cc".to_string(),
            vec![
                CookieCloudCookie {
                    domain: ".m-team.cc".to_string(),
                    name: "tp".to_string(),
                    value: "broad".to_string(),
                    path: "/".to_string(),
                    secure: true,
                    http_only: false,
                    expiration_date: None,
                },
                CookieCloudCookie {
                    domain: "kp.m-team.cc".to_string(),
                    name: "tp".to_string(),
                    value: "specific".to_string(),
                    path: "/".to_string(),
                    secure: true,
                    http_only: false,
                    expiration_date: None,
                },
            ],
        );

        let payload = CookieCloudPayload {
            cookie_data,
            local_storage_data: HashMap::new(),
            update_time: Some("2026-12-05T09:00:00Z".to_string()),
        };

        let sites = vec![
            sample_site(1, "hdsky", "https://hdsky.me"),
            sample_site(2, "chdbits", "https://ptchdbits.co"),
            sample_site(3, "mteam", "https://kp.m-team.cc"),
        ];

        let matched = match_cookies_for_sites(&payload, &sites);
        assert_eq!(matched.len(), 2);

        assert_eq!(matched[0].site_id, 1);
        assert_eq!(matched[0].site_code, "hdsky");
        assert_eq!(
            matched[0].cookie_header,
            "c_secure_pass=abcdef; c_secure_uid=12345"
        );

        assert_eq!(matched[1].site_id, 3);
        assert_eq!(matched[1].site_code, "mteam");
        assert_eq!(matched[1].cookie_header, "tp=specific");
    }

    #[tokio::test]
    async fn pulls_and_decrypts_from_external_cookiecloud_mock() {
        use axum::routing::get;
        use axum::{Json, Router};
        use serde_json::json;

        use crate::crypto::{decrypt_cookiecloud, encrypt_cookiecloud_cryptojs};

        let uuid = "kine-ext-uuid";
        let password = "ext-e2e-password";
        let raw_payload = json!({
            "cookie_data": {
                "hdsky.me": [{
                    "domain": ".hdsky.me",
                    "name": "c_secure_uid",
                    "value": "777",
                    "path": "/",
                    "secure": true,
                    "httpOnly": true
                }]
            },
            "local_storage_data": {}
        })
        .to_string();
        let encrypted = encrypt_cookiecloud_cryptojs(uuid, password, &raw_payload).unwrap();
        let enc_clone = encrypted.clone();

        let app = Router::new().route(
            "/get/{uuid}",
            get(move |axum::extract::Path(got_uuid): axum::extract::Path<String>| {
                let body = enc_clone.clone();
                async move {
                    assert_eq!(got_uuid, "kine-ext-uuid");
                    Json(json!({ "encrypted": body }))
                }
            }),
        );

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let clients = HttpClients::new(None).unwrap();
        let pulled = fetch_external_encrypted(&clients, &format!("http://{addr}"), uuid)
            .await
            .unwrap();
        assert_eq!(pulled, encrypted);

        let decoded = decrypt_cookiecloud(uuid, password, &pulled).unwrap();
        let sites = vec![sample_site(1, "hdsky", "https://hdsky.me")];
        let matched = match_cookies_for_sites(&decoded, &sites);
        assert_eq!(matched.len(), 1);
        assert_eq!(matched[0].cookie_header, "c_secure_uid=777");

        server.abort();
    }
}
