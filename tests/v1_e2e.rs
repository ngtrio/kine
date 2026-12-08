use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

use axum::body::Body;
use axum::extract::{Path as AxumPath, Query, State};
use axum::http::{HeaderMap, HeaderValue, Method, Request, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tempfile::TempDir;
use tokio::sync::{Mutex, RwLock};
use tower::ServiceExt;

use kine::AppState;
use kine::api::build_router;
use kine::config::AppConfig;
use kine::crypto::encrypt_cookiecloud;
use kine::db::transfers::UpsertDownloadTaskInput;
use kine::domain::{MediaType, SearchQuery, TorrentFileInfo};
use kine::http::HttpClients;
use kine::indexer::registry::build_indexer;
use kine::organizer::pipeline::organize_download_task;
use kine::organizer::tmdb::TmdbClient;
use kine::scheduler::jobs::{run_rss_sync_once, run_transmission_poll_once};

/// Serialize tests that override the process-wide `KINE_TMDB_BASE_URL` environment variable.
static TMDB_ENV_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn builtin_sites_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("sites")
}

fn test_config(tmp: &TempDir) -> AppConfig {
    let config_dir = tmp.path().join("config");
    let ui_dir = tmp.path().join("ui");
    std::fs::create_dir_all(&config_dir).unwrap();
    std::fs::create_dir_all(&ui_dir).unwrap();
    std::fs::write(ui_dir.join("index.html"), "<html><body>KINE_V1</body></html>").unwrap();

    AppConfig {
        listen_addr: "127.0.0.1:0".parse::<SocketAddr>().unwrap(),
        config_dir,
        ui_dir,
        builtin_sites_dir: builtin_sites_dir(),
        master_secret: "v1-e2e-master-secret-key-32-bytes".to_string(),
        initial_admin_user: "admin".to_string(),
        initial_admin_password: None,
        cookie_secure: false,
    }
}

async fn req_raw(
    app: &Router,
    method: Method,
    uri: &str,
    cookie: Option<&str>,
    body: Option<Value>,
) -> Response {
    let mut builder = Request::builder().method(method).uri(uri);
    if let Some(c) = cookie {
        builder = builder.header(header::COOKIE, c);
    }
    let body = match body {
        Some(v) => {
            builder = builder.header(header::CONTENT_TYPE, "application/json");
            Body::from(v.to_string())
        }
        None => Body::empty(),
    };
    app.clone()
        .oneshot(builder.body(body).unwrap())
        .await
        .unwrap()
}

async fn read_body_text(res: Response) -> String {
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    String::from_utf8(bytes.to_vec()).unwrap()
}

async fn read_json(res: Response) -> Value {
    let text = read_body_text(res).await;
    serde_json::from_str(&text)
        .unwrap_or_else(|e| panic!("failed to parse JSON ({e}): body={text}"))
}

async fn setup_admin_cookie(app: &Router) -> String {
    let res = req_raw(
        app,
        Method::POST,
        "/api/v1/auth/setup",
        None,
        Some(json!({ "username": "verifier", "password": "strong-v1-password" })),
    )
    .await;
    assert_eq!(res.status(), StatusCode::CREATED);
    let set_cookie = res
        .headers()
        .get(header::SET_COOKIE)
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();
    set_cookie.split(';').next().unwrap().to_string()
}

async fn spawn_mock_server(router: Router) -> (String, tokio::task::JoinHandle<()>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let handle = tokio::spawn(async move {
        let _ = axum::serve(listener, router).await;
    });
    (format!("http://{addr}"), handle)
}

#[cfg(unix)]
fn same_inode(a: &Path, b: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    let ma = std::fs::metadata(a).unwrap();
    let mb = std::fs::metadata(b).unwrap();
    ma.dev() == mb.dev() && ma.ino() == mb.ino()
}

// ============================================================================
// Test 1: Security — Auth gate on all /api/v1/*, unauthenticated CookieCloud,
//         AES-256-GCM at-rest encryption, and zero plaintext secret leaks.
// ============================================================================

#[tokio::test]
async fn v1_security_auth_gate_encryption_and_no_secret_leaks() {
    let tmp = TempDir::new().unwrap();
    let state = AppState::initialize(test_config(&tmp)).await.unwrap();
    let app = build_router(state.clone());

    // 1. Every protected /api/v1/* endpoint MUST reject unauthenticated requests with 401
    let protected_routes: &[(Method, &str, Option<Value>)] = &[
        (Method::GET, "/api/v1/auth/me", None),
        (Method::POST, "/api/v1/auth/change-password", Some(json!({}))),
        (Method::GET, "/api/v1/dashboard", None),
        (Method::GET, "/api/v1/settings", None),
        (Method::PUT, "/api/v1/settings", Some(json!({}))),
        (Method::GET, "/api/v1/events", None),
        (Method::POST, "/api/v1/events/1/ack", None),
        (Method::GET, "/api/v1/sites", None),
        (Method::POST, "/api/v1/sites", Some(json!({}))),
        (Method::GET, "/api/v1/sites/1", None),
        (Method::PATCH, "/api/v1/sites/1", Some(json!({}))),
        (Method::DELETE, "/api/v1/sites/1", None),
        (Method::POST, "/api/v1/sites/1/test", None),
        (Method::POST, "/api/v1/sites/1/sync-stats", None),
        (Method::GET, "/api/v1/sites/1/stats", None),
        (Method::GET, "/api/v1/sites/stats", None),
        (Method::GET, "/api/v1/sites/templates", None),
        (Method::POST, "/api/v1/sites/reload-templates", None),
        (Method::POST, "/api/v1/sites/cookiecloud/sync", None),
        (Method::GET, "/api/v1/tmdb/search?q=dune", None),
        (Method::GET, "/api/v1/tmdb/detail/movie/693134", None),
        (Method::POST, "/api/v1/search/torrents", Some(json!({ "keyword": "dune" }))),
        (Method::GET, "/api/v1/rss/search?q=dune", None),
        (Method::GET, "/api/v1/scoring-profiles", None),
        (Method::POST, "/api/v1/scoring-profiles", Some(json!({ "name": "x" }))),
        (Method::GET, "/api/v1/scoring-profiles/1", None),
        (Method::PATCH, "/api/v1/scoring-profiles/1", Some(json!({}))),
        (Method::DELETE, "/api/v1/scoring-profiles/1", None),
        (Method::GET, "/api/v1/downloaders", None),
        (Method::POST, "/api/v1/downloaders", Some(json!({}))),
        (Method::PATCH, "/api/v1/downloaders/1", Some(json!({}))),
        (Method::DELETE, "/api/v1/downloaders/1", None),
        (Method::POST, "/api/v1/downloaders/1/test", None),
        (Method::POST, "/api/v1/downloads/push", Some(json!({}))),
        (Method::POST, "/api/v1/downloads/sync", None),
        (Method::GET, "/api/v1/downloads", None),
        (Method::DELETE, "/api/v1/downloads/1", None),
        (Method::POST, "/api/v1/downloads/1/pause", None),
        (Method::POST, "/api/v1/downloads/1/resume", None),
        (Method::POST, "/api/v1/downloads/1/retry", None),
        (Method::GET, "/api/v1/transfers", None),
        (Method::GET, "/api/v1/transfers/pending", None),
        (Method::POST, "/api/v1/transfers/1/resolve", Some(json!({}))),
        (Method::GET, "/api/v1/jobs", None),
        (Method::PATCH, "/api/v1/jobs/rss_sync", Some(json!({ "enabled": false }))),
        (Method::POST, "/api/v1/jobs/rss_sync/run", None),
        (Method::GET, "/api/v1/subscriptions", None),
        (Method::POST, "/api/v1/subscriptions", Some(json!({}))),
        (Method::PATCH, "/api/v1/subscriptions/1", Some(json!({}))),
        (Method::DELETE, "/api/v1/subscriptions/1", None),
        (Method::POST, "/api/v1/subscriptions/1/sync", None),
    ];

    for (method, path, body) in protected_routes {
        let res = req_raw(&app, method.clone(), path, None, body.clone()).await;
        assert_eq!(
            res.status(),
            StatusCode::UNAUTHORIZED,
            "expected 401 for unauthenticated {method} {path}, got {}",
            res.status()
        );
    }

    let cookie = setup_admin_cookie(&app).await;

    // 2. Configure secrets in settings
    let tmdb_secret = "TMDB_SECRET_V3_KEY_9988776655";
    let emby_secret = "EMBY_SECRET_TOKEN_44332211";
    let cc_uuid = "kine-e2e-cc-uuid-0001";
    let cc_pass = "COOKIECLOUD_SECRET_PASS_77";
    let res = req_raw(
        &app,
        Method::PUT,
        "/api/v1/settings",
        Some(&cookie),
        Some(json!({
            "tmdb_api_key": tmdb_secret,
            "tmdb_use_proxy": false,
            "emby_url": "http://127.0.0.1:8096",
            "emby_api_key": emby_secret,
            "cookiecloud_mode": "builtin",
            "cookiecloud_uuid": cc_uuid,
            "cookiecloud_password": cc_pass
        })),
    )
    .await;
    assert_eq!(res.status(), StatusCode::OK);
    let settings_body = read_body_text(res).await;
    assert!(!settings_body.contains(tmdb_secret));
    assert!(!settings_body.contains(emby_secret));
    assert!(!settings_body.contains(cc_pass));

    // 3. CookieCloud routes MUST work WITHOUT admin session cookie
    let wrong_uuid_res = req_raw(
        &app,
        Method::POST,
        "/cookiecloud/update",
        None,
        Some(json!({ "uuid": "wrong-uuid", "encrypted": "abc" })),
    )
    .await;
    assert_eq!(wrong_uuid_res.status(), StatusCode::FORBIDDEN);

    let payload_json = json!({
        "cookie_data": {},
        "local_storage_data": {},
        "update_time": "2026-12-05T09:00:00Z"
    })
    .to_string();
    let encrypted_blob = encrypt_cookiecloud(cc_uuid, cc_pass, &payload_json).unwrap();

    let cc_up = req_raw(
        &app,
        Method::POST,
        "/cookiecloud/update",
        None,
        Some(json!({ "uuid": cc_uuid, "encrypted": encrypted_blob })),
    )
    .await;
    assert_eq!(cc_up.status(), StatusCode::OK);
    assert_eq!(read_json(cc_up).await["action"], "done");

    let cc_get = req_raw(&app, Method::GET, &format!("/cookiecloud/get/{cc_uuid}"), None, None).await;
    assert_eq!(cc_get.status(), StatusCode::OK);
    assert_eq!(read_json(cc_get).await["encrypted"], encrypted_blob);

    let cc_post = req_raw(
        &app,
        Method::POST,
        &format!("/cookiecloud/get/{cc_uuid}"),
        None,
        None,
    )
    .await;
    assert_eq!(cc_post.status(), StatusCode::OK);
    assert_eq!(read_json(cc_post).await["encrypted"], encrypted_blob);

    // 4. Create sites & downloader with secrets, verify AES-GCM encryption at rest & zero leaks
    let site_cookie = "c_secure_uid=9001; c_secure_pass=SECRET_COOKIE_XYZ";
    let site_passkey = "abcdef0123456789abcdef0123456789";
    let mteam_key = "MTEAM_SUPER_SECRET_API_KEY_12345";
    let tr_password = "TR_SUPER_SECRET_PASSWORD_99";

    // Bind & drop a local TCP port to guarantee immediate connection refused (for leak regression check)
    let closed_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let closed_addr = closed_listener.local_addr().unwrap();
    drop(closed_listener);

    let s1 = req_raw(
        &app,
        Method::POST,
        "/api/v1/sites",
        Some(&cookie),
        Some(json!({
            "code": "hdsky_sec",
            "name": "HDSky Sec",
            "engine": "nexusphp",
            "template_id": "hdsky",
            "domain": format!("http://{closed_addr}"),
            "cookie": site_cookie,
            "passkey": site_passkey
        })),
    )
    .await;
    assert_eq!(s1.status(), StatusCode::CREATED);
    let s1_text = read_body_text(s1).await;
    assert!(!s1_text.contains(site_cookie));
    assert!(!s1_text.contains(site_passkey));
    let s1_json: Value = serde_json::from_str(&s1_text).unwrap();
    assert_eq!(s1_json["has_cookie"], true);
    assert_eq!(s1_json["has_passkey"], true);
    let s1_id = s1_json["id"].as_i64().unwrap();

    let s2 = req_raw(
        &app,
        Method::POST,
        "/api/v1/sites",
        Some(&cookie),
        Some(json!({
            "code": "mteam_sec",
            "name": "M-Team Sec",
            "engine": "mteam",
            "domain": format!("http://{closed_addr}"),
            "api_key": mteam_key
        })),
    )
    .await;
    assert_eq!(s2.status(), StatusCode::CREATED);
    let s2_text = read_body_text(s2).await;
    assert!(!s2_text.contains(mteam_key));
    let s2_json: Value = serde_json::from_str(&s2_text).unwrap();
    assert_eq!(s2_json["has_api_key"], true);
    let s2_id = s2_json["id"].as_i64().unwrap();

    let dl = req_raw(
        &app,
        Method::POST,
        "/api/v1/downloaders",
        Some(&cookie),
        Some(json!({
            "name": "TR Sec",
            "rpc_url": format!("http://{closed_addr}/transmission/rpc"),
            "username": "truser",
            "password": tr_password,
            "default_download_dir": "/data/downloads"
        })),
    )
    .await;
    assert_eq!(dl.status(), StatusCode::CREATED);
    let dl_text = read_body_text(dl).await;
    assert!(!dl_text.contains(tr_password));
    let dl_json: Value = serde_json::from_str(&dl_text).unwrap();
    assert_eq!(dl_json["has_password"], true);
    let dl_id = dl_json["id"].as_i64().unwrap();

    // Verify raw SQLite storage is encrypted (v1:...) and holds zero plaintext
    let (raw_cookie, raw_passkey): (String, String) =
        sqlx::query_as("SELECT cookie_enc, passkey_enc FROM sites WHERE id = ?1")
            .bind(s1_id)
            .fetch_one(state.db.pool())
            .await
            .unwrap();
    assert!(raw_cookie.starts_with("v1:"));
    assert!(!raw_cookie.contains("SECRET_COOKIE_XYZ"));
    assert!(raw_passkey.starts_with("v1:"));
    assert!(!raw_passkey.contains(site_passkey));

    let raw_api_key: String =
        sqlx::query_scalar("SELECT api_key_enc FROM sites WHERE id = ?1")
            .bind(s2_id)
            .fetch_one(state.db.pool())
            .await
            .unwrap();
    assert!(raw_api_key.starts_with("v1:"));
    assert!(!raw_api_key.contains(mteam_key));

    let raw_dl_pw: String =
        sqlx::query_scalar("SELECT password_enc FROM downloaders WHERE id = ?1")
            .bind(dl_id)
            .fetch_one(state.db.pool())
            .await
            .unwrap();
    assert!(raw_dl_pw.starts_with("v1:"));
    assert!(!raw_dl_pw.contains(tr_password));

    // 5. Regression checks: failed RSS fetch & failed TMDB v3 call MUST NOT leak passkey or api_key!
    let _ = run_rss_sync_once(&state).await;
    let sites_get = req_raw(&app, Method::GET, "/api/v1/sites", Some(&cookie), None).await;
    assert_eq!(sites_get.status(), StatusCode::OK);
    let sites_body = read_body_text(sites_get).await;
    assert!(
        !sites_body.contains(site_passkey),
        "passkey leaked into GET /api/v1/sites (e.g. last_error): {sites_body}"
    );
    assert!(!sites_body.contains(site_cookie));
    assert!(!sites_body.contains(mteam_key));

    let dl_get = req_raw(&app, Method::GET, "/api/v1/downloaders", Some(&cookie), None).await;
    assert_eq!(dl_get.status(), StatusCode::OK);
    assert!(!read_body_text(dl_get).await.contains(tr_password));

    let http = HttpClients::new(None).unwrap();
    let tmdb_broken = TmdbClient::with_base_url(
        tmdb_secret.to_string(),
        http.client(false),
        format!("http://{closed_addr}"),
    );
    let tmdb_err = tmdb_broken.search_movie("Dune", Some(2024)).await.unwrap_err();
    assert!(
        !tmdb_err.to_string().contains(tmdb_secret),
        "TMDB v3 API key leaked in error message: {tmdb_err}"
    );
}

// ============================================================================
// Test 2: M2 + M3 End-to-End — M-Team API v2, NexusPHP TOML + hot reload,
//         CookieCloud push & external pull + auto passkey extraction,
//         per-site Semaphore(1) + rate limiting, RSS FTS5, TMDB & scored search.
// ============================================================================

#[tokio::test]
async fn v1_m2_m3_sites_cookiecloud_rss_tmdb_and_scored_search() {
    let _env_guard = TMDB_ENV_LOCK.lock().await;
    let tmp = TempDir::new().unwrap();
    let cfg = test_config(&tmp);
    let custom_sites_dir = cfg.custom_sites_dir();
    let state = AppState::initialize(cfg).await.unwrap();
    let app = build_router(state.clone());
    let cookie = setup_admin_cookie(&app).await;

    // -- Mock M-Team API v2 (with concurrency & call counter assertions) --
    let mteam_in_flight = Arc::new(AtomicUsize::new(0));
    let mteam_max_in_flight = Arc::new(AtomicUsize::new(0));
    let mteam_search_hits = Arc::new(AtomicUsize::new(0));

    let mt_in = mteam_in_flight.clone();
    let mt_max = mteam_max_in_flight.clone();
    let mt_hits = mteam_search_hits.clone();

    let mteam_router = Router::new()
        .route(
            "/api/torrent/search",
            post(move |headers: HeaderMap, Json(body): Json<Value>| {
                let mt_in = mt_in.clone();
                let mt_max = mt_max.clone();
                let mt_hits = mt_hits.clone();
                async move {
                    assert_eq!(
                        headers.get("x-api-key").and_then(|v| v.to_str().ok()),
                        Some("mteam-e2e-key")
                    );
                    let cur = mt_in.fetch_add(1, Ordering::SeqCst) + 1;
                    mt_max.fetch_max(cur, Ordering::SeqCst);
                    mt_hits.fetch_add(1, Ordering::SeqCst);
                    tokio::time::sleep(std::time::Duration::from_millis(60)).await;
                    mt_in.fetch_sub(1, Ordering::SeqCst);

                    let kw = body["keyword"].as_str().unwrap_or("");
                    assert!(kw == "tt15239678" || kw.contains("Dune") || kw.is_empty());
                    Json(json!({
                        "code": "0",
                        "message": "SUCCESS",
                        "data": {
                            "data": [
                                {
                                    "id": "88001",
                                    "name": "Dune.Part.Two.2024.2160p.UHD.BluRay.REMUX.DoVi.TrueHD.7.1.Atmos-MTeam",
                                    "smallDescr": "沙丘2 / 2024 / 简繁特效中字 / 杜比视界",
                                    "size": "78563921920",
                                    "imdb": "https://www.imdb.com/title/tt15239678/",
                                    "status": {
                                        "seeders": "150",
                                        "leechers": "12",
                                        "discount": "_2X_FREE",
                                        "hr": false
                                    }
                                },
                                {
                                    "id": "88002",
                                    "name": "Dune.Part.Two.2024.1080p.CAM.x264-BadRip",
                                    "smallDescr": "枪版",
                                    "size": "2147483648",
                                    "imdb": "tt15239678",
                                    "status": {
                                        "seeders": "5",
                                        "leechers": "1",
                                        "discount": "FREE",
                                        "hr": false
                                    }
                                }
                            ]
                        }
                    }))
                }
            }),
        )
        .route(
            "/api/member/profile",
            post(|headers: HeaderMap| async move {
                assert_eq!(
                    headers.get("x-api-key").and_then(|v| v.to_str().ok()),
                    Some("mteam-e2e-key")
                );
                Json(json!({
                    "code": "0",
                    "message": "SUCCESS",
                    "data": {
                        "memberCount": {
                            "uploaded": "5497558138880",
                            "downloaded": "549755813888",
                            "shareRate": "10.0",
                            "bonus": "123456.7",
                            "seeding": "45",
                            "seedingSize": "1099511627776",
                            "hrCount": "0"
                        }
                    }
                }))
            }),
        );
    let (mteam_url, mteam_srv) = spawn_mock_server(mteam_router).await;

    // -- Mock NexusPHP site (torrents.php, torrentrss.php, usercp.php, download.php) --
    let nexus_passkey = "11223344556677889900aabbccddeeff";
    let nexus_router = Router::new()
        .route(
            "/torrents.php",
            get(|headers: HeaderMap, Query(params): Query<HashMap<String, String>>| async move {
                let c = headers
                    .get(header::COOKIE)
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or("");
                assert!(c.contains("c_secure_uid=777"), "missing synced cookie: {c}");
                assert_eq!(params.get("search").map(String::as_str), Some("tt15239678"));
                r#"<table class="torrents"><tbody>
                    <tr><td>head</td></tr>
                    <tr>
                      <td class="rowfollow">Movie</td>
                      <td class="rowfollow">
                        <table class="torrentname"><tr>
                          <td class="embedded">
                            <a href="details.php?id=501"><b>Dune.Part.Two.2024.1080p.BluRay.x265-HDS</b></a>
                            <img class="pro_free" />
                            <img class="hitandrun" />
                            <br/>沙丘2 / 简繁中字
                          </td>
                          <td class="embedded">
                            <a href="download.php?id=501&amp;passkey=11223344556677889900aabbccddeeff">DL</a>
                            <a href="https://www.imdb.com/title/tt15239678/">IMDb</a>
                          </td>
                        </tr></table>
                      </td>
                      <td class="rowfollow">2</td>
                      <td class="rowfollow"><span title="2024-05-01 10:00:00">1d</span></td>
                      <td class="rowfollow">18.50 GB</td>
                      <td class="rowfollow">40</td>
                      <td class="rowfollow">3</td>
                    </tr>
                </tbody></table>"#
            }),
        )
        .route(
            "/torrentrss.php",
            get(move |Query(params): Query<HashMap<String, String>>| async move {
                assert_eq!(
                    params.get("passkey").map(String::as_str),
                    Some(nexus_passkey)
                );
                format!(
                    r#"<?xml version="1.0" encoding="utf-8"?>
<rss version="2.0"><channel><title>HDSky</title>
  <item>
    <title><![CDATA[Dune.Part.Two.2024.2160p.WEB-DL.DDP5.1.Atmos.H.265-HDS [沙丘2 中英双字][22.40 GB]]]></title>
    <link>https://hdsky.me/details.php?id=502</link>
    <guid isPermaLink="false">aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa</guid>
    <description><![CDATA[IMDb: https://www.imdb.com/title/tt15239678/ [Free]]]></description>
    <enclosure url="/download.php?id=502&amp;passkey={nexus_passkey}" length="24051816857" type="application/x-bittorrent" />
    <pubDate>Wed, 15 May 2024 12:00:00 +0000</pubDate>
  </item>
</channel></rss>"#
                )
            }),
        )
        .route(
            "/usercp.php",
            get(move |headers: HeaderMap| async move {
                let c = headers
                    .get(header::COOKIE)
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or("");
                assert!(c.contains("c_secure_uid=777"), "missing cookie on usercp: {c}");
                format!(
                    r#"<html><body>
                    <table id="info_block"><tr><td>
                        上传量: 12.00 TB | 下载量: 1.50 TB | 分享率: 8.00 | 魔力值: 98,765.4 |
                        <img class="arrowup" /> 32 | H&amp;R: 2 | <a href="logout.php">退出</a>
                    </td></tr></table>
                    <div>RSS: https://hdsky.me/torrentrss.php?passkey={nexus_passkey}</div>
                    </body></html>"#
                )
            }),
        );
    let (nexus_url, nexus_srv) = spawn_mock_server(nexus_router).await;

    // -- Mock TMDB server --
    let tmdb_router = Router::new()
        .route(
            "/search/multi",
            get(|| async {
                Json(json!({
                    "results": [{
                        "id": 693134,
                        "media_type": "movie",
                        "title": "沙丘2",
                        "original_title": "Dune: Part Two",
                        "release_date": "2024-02-27",
                        "overview": "保罗·厄崔迪复仇之旅",
                        "poster_path": "/dune2.jpg",
                        "vote_average": 8.4
                    }]
                }))
            }),
        )
        .route(
            "/movie/693134",
            get(|| async {
                Json(json!({
                    "id": 693134,
                    "imdb_id": "tt15239678",
                    "title": "沙丘2",
                    "original_title": "Dune: Part Two",
                    "release_date": "2024-02-27",
                    "overview": "保罗·厄崔迪复仇之旅",
                    "poster_path": "/dune2.jpg"
                }))
            }),
        );
    let (tmdb_url, tmdb_srv) = spawn_mock_server(tmdb_router).await;

    // SAFETY: serialized under TMDB_ENV_LOCK
    unsafe {
        std::env::set_var("KINE_TMDB_BASE_URL", &tmdb_url);
    }

    // -- Configure TMDB & CookieCloud in settings --
    let cc_uuid = "e2e-m2-cc-uuid";
    let cc_pass = "e2e-m2-cc-password";
    let res = req_raw(
        &app,
        Method::PUT,
        "/api/v1/settings",
        Some(&cookie),
        Some(json!({
            "tmdb_api_key": "tmdb-e2e-key",
            "tmdb_use_proxy": false,
            "cookiecloud_mode": "builtin",
            "cookiecloud_uuid": cc_uuid,
            "cookiecloud_password": cc_pass
        })),
    )
    .await;
    assert_eq!(res.status(), StatusCode::OK);

    // 1. Built-in templates + custom TOML override hot-reload
    let tpl_res = req_raw(&app, Method::GET, "/api/v1/sites/templates", Some(&cookie), None).await;
    assert_eq!(tpl_res.status(), StatusCode::OK);
    let tpls = read_json(tpl_res).await;
    assert_eq!(tpls.as_array().unwrap().len(), 12);
    assert!(
        tpls.as_array()
            .unwrap()
            .iter()
            .any(|t| t["id"] == "mteam" && t["engine"] == "mteam")
    );
    assert!(
        tpls.as_array()
            .unwrap()
            .iter()
            .any(|t| t["id"] == "piggo" && t["engine"] == "piggo")
    );
    assert!(
        tpls.as_array()
            .unwrap()
            .iter()
            .any(|t| t["id"] == "frds" && t["engine"] == "nexusphp")
    );
    assert!(
        tpls.as_array()
            .unwrap()
            .iter()
            .any(|t| t["id"] == "ttg" && t["engine"] == "nexusphp")
    );

    std::fs::create_dir_all(&custom_sites_dir).unwrap();
    std::fs::write(
        custom_sites_dir.join("custom_e2e.toml"),
        r#"
[meta]
id = "custom_e2e"
name = "Custom E2E"
engine = "nexusphp"
default_domain = "https://custom.e2e"

[selectors]
row = "table.torrents > tbody > tr:not(:first-child)"
title = "a[href*='details.php']"
details_link = "a[href*='details.php']"
size = "td:nth-child(5)"
seeders = "td:nth-child(6)"
leechers = "td:nth-child(7)"
"#,
    )
    .unwrap();
    let reload_res = req_raw(
        &app,
        Method::POST,
        "/api/v1/sites/reload-templates",
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(reload_res.status(), StatusCode::OK);
    assert_eq!(read_json(reload_res).await["loaded"], 13);

    // 2. Create M-Team (engine auto-derived from template_id) & NexusPHP sites
    let mt_res = req_raw(
        &app,
        Method::POST,
        "/api/v1/sites",
        Some(&cookie),
        Some(json!({
            "code": "mteam",
            "name": "M-Team",
            "template_id": "mteam",
            "domain": mteam_url,
            "api_key": "mteam-e2e-key",
            "rate_limit_ms": 500,
            "priority": 10,
            "allow_hr": false
        })),
    )
    .await;
    assert_eq!(mt_res.status(), StatusCode::CREATED);
    let mt_json = read_json(mt_res).await;
    assert_eq!(mt_json["engine"], "mteam");
    assert_eq!(mt_json["template_id"], "mteam");
    let mt_id = mt_json["id"].as_i64().unwrap();

    // Note: NexusPHP uses localhost IP (`127.0.0.1`), which contains dots and matches CookieCloud domain `127.0.0.1`!
    let np_res = req_raw(
        &app,
        Method::POST,
        "/api/v1/sites",
        Some(&cookie),
        Some(json!({
            "code": "hdsky",
            "name": "HDSky",
            "engine": "nexusphp",
            "template_id": "hdsky",
            "domain": nexus_url,
            "rate_limit_ms": 500,
            "priority": 5,
            "allow_hr": false
        })),
    )
    .await;
    assert_eq!(np_res.status(), StatusCode::CREATED);
    let np_json = read_json(np_res).await;
    let np_id = np_json["id"].as_i64().unwrap();
    assert_eq!(np_json["has_cookie"], false);
    assert_eq!(np_json["has_passkey"], false);

    // 3. Built-in CookieCloud unauthenticated push -> auto-matches NexusPHP domain + auto-extracts passkey from usercp.php!
    let cc_payload = json!({
        "cookie_data": {
            "127.0.0.1": [
                {
                    "domain": "127.0.0.1",
                    "name": "c_secure_uid",
                    "value": "777",
                    "path": "/",
                    "secure": false,
                    "httpOnly": true
                }
            ]
        },
        "local_storage_data": {}
    })
    .to_string();
    let cc_enc = encrypt_cookiecloud(cc_uuid, cc_pass, &cc_payload).unwrap();
    let up_res = req_raw(
        &app,
        Method::POST,
        "/cookiecloud/update",
        None,
        Some(json!({ "uuid": cc_uuid, "encrypted": cc_enc })),
    )
    .await;
    assert_eq!(up_res.status(), StatusCode::OK);

    let np_after_cc = req_raw(&app, Method::GET, &format!("/api/v1/sites/{np_id}"), Some(&cookie), None).await;
    assert_eq!(np_after_cc.status(), StatusCode::OK);
    let np_view = read_json(np_after_cc).await;
    assert_eq!(np_view["has_cookie"], true, "CookieCloud should have synced cookie");
    assert_eq!(
        np_view["has_passkey"], true,
        "CookieCloud sync should have auto-extracted NexusPHP passkey from usercp.php"
    );

    // Also test external CookieCloud pull mode via POST /api/v1/sites/cookiecloud/sync
    let ext_enc = cc_enc.clone();
    let ext_cc_router = Router::new().route(
        "/get/{uuid}",
        get(move || {
            let enc = ext_enc.clone();
            async move { Json(json!({ "encrypted": enc })) }
        }),
    );
    let (ext_cc_url, ext_cc_srv) = spawn_mock_server(ext_cc_router).await;
    let _ = req_raw(
        &app,
        Method::PUT,
        "/api/v1/settings",
        Some(&cookie),
        Some(json!({
            "cookiecloud_mode": "external",
            "cookiecloud_external_url": ext_cc_url
        })),
    )
    .await;
    let ext_sync = req_raw(
        &app,
        Method::POST,
        "/api/v1/sites/cookiecloud/sync",
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(ext_sync.status(), StatusCode::OK);
    let ext_sync_json = read_json(ext_sync).await;
    assert!(ext_sync_json["updated_count"].as_u64().unwrap() >= 1);

    // 4. Site connectivity tests & user stats collection (including HR alert event!)
    for sid in [mt_id, np_id] {
        let test_res = req_raw(
            &app,
            Method::POST,
            &format!("/api/v1/sites/{sid}/test"),
            Some(&cookie),
            None,
        )
        .await;
        assert_eq!(test_res.status(), StatusCode::OK);
        assert_eq!(read_json(test_res).await["ok"], true);

        let stats_res = req_raw(
            &app,
            Method::POST,
            &format!("/api/v1/sites/{sid}/sync-stats"),
            Some(&cookie),
            None,
        )
        .await;
        assert_eq!(stats_res.status(), StatusCode::OK);
    }

    let overview_res = req_raw(&app, Method::GET, "/api/v1/sites/stats", Some(&cookie), None).await;
    assert_eq!(overview_res.status(), StatusCode::OK);
    let overview = read_json(overview_res).await;
    assert_eq!(overview.as_array().unwrap().len(), 2);

    // HR=2 on HDSky must have created an hr_alert event
    let events_res = req_raw(&app, Method::GET, "/api/v1/events?limit=50", Some(&cookie), None).await;
    let events = read_json(events_res).await;
    assert!(
        events
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["category"] == "hr_alert"),
        "expected hr_alert event when hr_active_count > 0"
    );

    // 5. RSS incremental sync -> FTS5 Chinese & English search + Defect #2 check (seeders >= 1)
    let upserted = run_rss_sync_once(&state).await.unwrap();
    assert!(upserted >= 1);

    let rss_cn = req_raw(&app, Method::GET, "/api/v1/rss/search?q=%E6%B2%99%E4%B8%98", Some(&cookie), None).await;
    assert_eq!(rss_cn.status(), StatusCode::OK);
    let rss_rows = read_json(rss_cn).await;
    let rss_arr = rss_rows.as_array().unwrap();
    assert!(!rss_arr.is_empty());
    let hdsky_rss = rss_arr
        .iter()
        .find(|r| r["site_code"] == "hdsky" && r["site_torrent_id"] == "502")
        .expect("expected NexusPHP RSS row 502");
    assert!(!hdsky_rss["download_url"].as_str().unwrap().contains(nexus_passkey));
    assert!(
        hdsky_rss["seeders"].as_u64().unwrap() >= 1,
        "NexusPHP RSS item must default seeders >= 1 so it passes default min_seeders=1 filter"
    );

    // 6. TMDB search & detail endpoints
    let tmdb_s = req_raw(
        &app,
        Method::GET,
        "/api/v1/tmdb/search?q=%E6%B2%99%E4%B8%98&media_type=all",
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(tmdb_s.status(), StatusCode::OK);
    assert_eq!(read_json(tmdb_s).await[0]["tmdb_id"], 693134);

    let tmdb_d = req_raw(
        &app,
        Method::GET,
        "/api/v1/tmdb/detail/movie/693134",
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(tmdb_d.status(), StatusCode::OK);
    assert_eq!(read_json(tmdb_d).await["imdb_id"], "tt15239678");

    // 7. Multi-site scored search: hard filter (CAM + HR rejected), weighted ranking, search_cache hit
    let search_req = json!({
        "keyword": "沙丘2",
        "imdb_id": "tt15239678",
        "tmdb_id": 693134,
        "media_type": "movie",
        "use_cache": true
    });
    let search_res = req_raw(
        &app,
        Method::POST,
        "/api/v1/search/torrents",
        Some(&cookie),
        Some(search_req.clone()),
    )
    .await;
    assert_eq!(search_res.status(), StatusCode::OK);
    let search_json = read_json(search_res).await;
    assert_eq!(search_json["site_errors"].as_array().unwrap().len(), 0);
    let results = search_json["results"].as_array().unwrap();
    // Expect 4 distinct torrents: M-Team 88001 (2160p REMUX 2xFree), HDSky RSS 502 (2160p WEB-DL Free),
    // HDSky HTML 501 (1080p HR -> rejected), M-Team 88002 (CAM -> rejected)
    assert_eq!(results.len(), 4);
    assert_eq!(results[0]["item"]["site_torrent_id"], "88001");
    assert_eq!(results[0]["passed"], true);
    assert!(!results[0]["breakdown"].as_array().unwrap().is_empty());

    let rss_cand = results
        .iter()
        .find(|r| r["item"]["site_torrent_id"] == "502")
        .unwrap();
    assert_eq!(rss_cand["passed"], true, "NexusPHP RSS candidate should pass default profile");

    let hr_cand = results
        .iter()
        .find(|r| r["item"]["site_torrent_id"] == "501")
        .unwrap();
    assert_eq!(hr_cand["passed"], false, "HR candidate should be rejected when allow_hr=false");

    let cam_cand = results
        .iter()
        .find(|r| r["item"]["site_torrent_id"] == "88002")
        .unwrap();
    assert_eq!(cam_cand["passed"], false, "CAM candidate should be rejected by blocked_keywords");

    // Second search with use_cache=true MUST hit search_cache without hitting M-Team again!
    let hits_before_cache = mteam_search_hits.load(Ordering::SeqCst);
    let cached_res = req_raw(
        &app,
        Method::POST,
        "/api/v1/search/torrents",
        Some(&cookie),
        Some(search_req.clone()),
    )
    .await;
    assert_eq!(cached_res.status(), StatusCode::OK);
    assert_eq!(
        mteam_search_hits.load(Ordering::SeqCst),
        hits_before_cache,
        "search_cache should prevent redundant live M-Team request"
    );

    // Enable allow_hr on HDSky via PATCH -> HR candidate 501 now passes!
    let patch_hr = req_raw(
        &app,
        Method::PATCH,
        &format!("/api/v1/sites/{np_id}"),
        Some(&cookie),
        Some(json!({ "allow_hr": true })),
    )
    .await;
    assert_eq!(patch_hr.status(), StatusCode::OK);
    let after_hr_res = req_raw(
        &app,
        Method::POST,
        "/api/v1/search/torrents",
        Some(&cookie),
        Some(search_req),
    )
    .await;
    let after_hr_json = read_json(after_hr_res).await;
    let hr_cand_after = after_hr_json["results"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["item"]["site_torrent_id"] == "501")
        .unwrap();
    assert_eq!(hr_cand_after["passed"], true, "site allow_hr=true must exempt HR filter");

    // 8. Verify per-site Semaphore(1) + Governor rate limiter under concurrent load
    let mt_record = state
        .db
        .get_site(mt_id, &state.cipher)
        .await
        .unwrap()
        .unwrap();
    let idx = build_indexer(
        &mt_record.to_indexer_config(),
        state.http_clients.clone(),
        state.rate_limiter.clone(),
        &state.templates,
    )
    .unwrap();
    mteam_max_in_flight.store(0, Ordering::SeqCst);
    let q = SearchQuery {
        keyword: Some("Dune".to_string()),
        imdb_id: Some("tt15239678".to_string()),
        media_type: Some(MediaType::Movie),
    };
    let t0 = Instant::now();
    let (r1, r2) = tokio::join!(idx.search(&q), idx.search(&q));
    r1.unwrap();
    r2.unwrap();
    let elapsed_ms = t0.elapsed().as_millis();
    assert_eq!(
        mteam_max_in_flight.load(Ordering::SeqCst),
        1,
        "per-site Semaphore(1) must strictly serialize requests"
    );
    assert!(
        elapsed_ms >= 450,
        "rate limiter should enforce >= 500ms spacing between requests (elapsed={elapsed_ms}ms)"
    );

    // Cleanup env & mock servers
    unsafe {
        std::env::remove_var("KINE_TMDB_BASE_URL");
    }
    mteam_srv.abort();
    nexus_srv.abort();
    tmdb_srv.abort();
    ext_cc_srv.abort();
}

// ============================================================================
// Test 3: M4 + M5 End-to-End — Transmission 409 RPC + manual takeover,
//         same-fs hardlink + companion subtitles + multi-version collision,
//         manual resolution queue, multi-file TV pack safety, Emby dedup +
//         partial refresh, and movie/TV subscription sync.
// ============================================================================

#[derive(Clone, Default)]
struct MockTrTorrent {
    hash: String,
    name: String,
    download_dir: String,
    labels: Vec<String>,
    percent_done: f64,
    is_finished: bool,
    total_size: u64,
    files: Vec<(String, u64)>,
}

#[derive(Clone)]
struct MockTrState {
    sid: String,
    torrents: Arc<RwLock<Vec<MockTrTorrent>>>,
    added_labels: Arc<Mutex<Vec<Vec<String>>>>,
    added_download_dirs: Arc<Mutex<Vec<Option<String>>>>,
    handshake_hits: Arc<AtomicUsize>,
}

#[tokio::test]
async fn v1_m4_m5_transmission_hardlink_subtitles_emby_manual_queue_and_subscriptions() {
    let _env_guard = TMDB_ENV_LOCK.lock().await;
    let tmp = TempDir::new().unwrap();
    let state = AppState::initialize(test_config(&tmp)).await.unwrap();
    let app = build_router(state.clone());
    let cookie = setup_admin_cookie(&app).await;

    // Directories all on the same temp filesystem (same st_dev)
    let dl_dir = tmp.path().join("downloads");
    let watch_dir = dl_dir.join("manual_watch");
    let movies_dir = tmp.path().join("media").join("Movies");
    let tv_dir = tmp.path().join("media").join("TV");
    std::fs::create_dir_all(&watch_dir).unwrap();
    std::fs::create_dir_all(&movies_dir).unwrap();
    std::fs::create_dir_all(&tv_dir).unwrap();

    // -- Mock Transmission JSON-RPC server (requires 409 session handshake) --
    let tr_state = MockTrState {
        sid: "kine-tr-session-409".to_string(),
        torrents: Arc::new(RwLock::new(Vec::new())),
        added_labels: Arc::new(Mutex::new(Vec::new())),
        added_download_dirs: Arc::new(Mutex::new(Vec::new())),
        handshake_hits: Arc::new(AtomicUsize::new(0)),
    };
    let next_hash_counter = Arc::new(AtomicUsize::new(1));

    let tr_router = Router::new()
        .route(
            "/transmission/rpc",
            post({
                let hash_ctr = next_hash_counter.clone();
                move |State(st): State<MockTrState>, headers: HeaderMap, Json(body): Json<Value>| {
                    let hash_ctr = hash_ctr.clone();
                    async move {
                        let got_sid = headers
                            .get("X-Transmission-Session-Id")
                            .and_then(|v| v.to_str().ok());
                        if got_sid != Some(st.sid.as_str()) {
                            st.handshake_hits.fetch_add(1, Ordering::SeqCst);
                            let mut resp = StatusCode::CONFLICT.into_response();
                            resp.headers_mut().insert(
                                "X-Transmission-Session-Id",
                                HeaderValue::from_str(&st.sid).unwrap(),
                            );
                            return resp;
                        }

                        let method = body["method"].as_str().unwrap_or("");
                        match method {
                            "session-get" => Json(json!({
                                "result": "success",
                                "arguments": {
                                    "version": "4.0.6 (mock)",
                                    "rpc-version": 17,
                                    "download-dir": "/downloads"
                                }
                            }))
                            .into_response(),
                            "torrent-add" => {
                                let labels: Vec<String> = body
                                    .pointer("/arguments/labels")
                                    .and_then(Value::as_array)
                                    .map(|arr| {
                                        arr.iter()
                                            .filter_map(Value::as_str)
                                            .map(str::to_string)
                                            .collect()
                                    })
                                    .unwrap_or_default();
                                st.added_labels.lock().await.push(labels);
                                let req_dir = body
                                    .pointer("/arguments/download-dir")
                                    .and_then(Value::as_str)
                                    .map(str::to_string);
                                st.added_download_dirs.lock().await.push(req_dir);
                                let idx = hash_ctr.fetch_add(1, Ordering::SeqCst);
                                let hash = format!("{idx:040x}");
                                Json(json!({
                                    "result": "success",
                                    "arguments": {
                                        "torrent-added": {
                                            "id": idx,
                                            "name": "pushed",
                                            "hashString": hash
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
                            "torrent-get" => {
                                let guard = st.torrents.read().await;
                                if let Some(ids) = body.pointer("/arguments/ids").and_then(Value::as_array) {
                                    let wanted: Vec<String> = ids
                                        .iter()
                                        .filter_map(Value::as_str)
                                        .map(str::to_ascii_lowercase)
                                        .collect();
                                    let matching: Vec<Value> = guard
                                        .iter()
                                        .filter(|t| wanted.contains(&t.hash.to_ascii_lowercase()))
                                        .map(|t| {
                                            let files: Vec<Value> = t
                                                .files
                                                .iter()
                                                .map(|(n, l)| json!({ "name": n, "length": l }))
                                                .collect();
                                            json!({
                                                "hashString": t.hash,
                                                "files": files
                                            })
                                        })
                                        .collect();
                                    Json(json!({
                                        "result": "success",
                                        "arguments": { "torrents": matching }
                                    }))
                                    .into_response()
                                } else {
                                    let list: Vec<Value> = guard
                                        .iter()
                                        .enumerate()
                                        .map(|(i, t)| {
                                            json!({
                                                "id": i + 1,
                                                "hashString": t.hash,
                                                "name": t.name,
                                                "downloadDir": t.download_dir,
                                                "labels": t.labels,
                                                "percentDone": t.percent_done,
                                                "totalSize": t.total_size,
                                                "isFinished": t.is_finished,
                                                "leftUntilDone": if t.is_finished { 0 } else { 100 }
                                            })
                                        })
                                        .collect();
                                    Json(json!({
                                        "result": "success",
                                        "arguments": { "torrents": list }
                                    }))
                                    .into_response()
                                }
                            }
                            _ => Json(json!({ "result": "unknown method" })).into_response(),
                        }
                    }
                }
            }),
        )
        .with_state(tr_state.clone());
    let (tr_url, tr_srv) = spawn_mock_server(tr_router).await;

    // -- Mock Emby server --
    let emby_refreshed = Arc::new(Mutex::new(Vec::<String>::new()));
    let emby_ref_clone = emby_refreshed.clone();
    let emby_router = Router::new()
        .route(
            "/Users",
            get(|headers: HeaderMap| async move {
                assert_eq!(
                    headers.get("X-Emby-Token").and_then(|v| v.to_str().ok()),
                    Some("emby-e2e-token")
                );
                Json(json!([{ "Id": "emby-admin", "Policy": { "IsAdministrator": true } }]))
            }),
        )
        .route(
            "/Users/{user_id}/Items",
            get(|AxumPath(_uid): AxumPath<String>, Query(q): Query<HashMap<String, String>>| async move {
                if q.get("ParentId").map(String::as_str) == Some("series-126308") {
                    // Emby already has Shogun S01E01, missing S01E02
                    return Json(json!({
                        "Items": [
                            { "Id": "ep-1", "Type": "Episode", "ParentIndexNumber": 1, "IndexNumber": 1 }
                        ]
                    }));
                }
                if q.get("AnyProviderIdEquals").map(String::as_str) == Some("tmdb.126308") {
                    return Json(json!({
                        "Items": [{ "Id": "series-126308", "Type": "Series" }]
                    }));
                }
                // Movie 693134 is NOT in Emby yet
                Json(json!({ "Items": [] }))
            }),
        )
        .route(
            "/Library/Media/Updated",
            post(move |Json(body): Json<Value>| {
                let emby_ref_clone = emby_ref_clone.clone();
                async move {
                    if let Some(p) = body.pointer("/Updates/0/Path").and_then(Value::as_str) {
                        emby_ref_clone.lock().await.push(p.to_string());
                    }
                    StatusCode::NO_CONTENT
                }
            }),
        );
    let (emby_url, emby_srv) = spawn_mock_server(emby_router).await;

    // -- Mock TMDB server --
    let tmdb_router = Router::new()
        .route(
            "/movie/693134",
            get(|| async {
                Json(json!({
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
            "/tv/126308",
            get(|| async {
                Json(json!({
                    "id": 126308,
                    "name": "幕府将军",
                    "original_name": "Shogun",
                    "first_air_date": "2024-02-27",
                    "overview": "epic",
                    "poster_path": "/shogun.jpg",
                    "external_ids": { "imdb_id": "tt2788316" },
                    "seasons": [
                        { "season_number": 1, "name": "第 1 季", "episode_count": 2, "air_date": "2024-02-27" }
                    ]
                }))
            }),
        )
        .route(
            "/tv/126308/season/1",
            get(|| async {
                Json(json!({
                    "season_number": 1,
                    "episodes": [
                        { "season_number": 1, "episode_number": 1, "name": "Anjin", "air_date": "2024-02-27", "overview": "e1" },
                        { "season_number": 1, "episode_number": 2, "name": "Servants", "air_date": "2024-02-27", "overview": "e2" }
                    ]
                }))
            }),
        )
        .route("/search/movie", get(|| async { Json(json!({ "results": [] })) }))
        .route("/search/tv", get(|| async { Json(json!({ "results": [] })) }))
        .route("/search/multi", get(|| async { Json(json!({ "results": [] })) }));
    let (tmdb_url, tmdb_srv) = spawn_mock_server(tmdb_router).await;

    // -- Mock NexusPHP site for torrent downloads & empty live search (so RSS Layer 1 is tested!) --
    let pt_live_search_hits = Arc::new(AtomicUsize::new(0));
    let pt_hits_clone = pt_live_search_hits.clone();
    let pt_router = Router::new()
        .route(
            "/download.php",
            get(|| async { b"d8:announce4:test4:infod4:name4:mockee".to_vec() }),
        )
        .route(
            "/torrents.php",
            get(move || {
                let pt_hits_clone = pt_hits_clone.clone();
                async move {
                    pt_hits_clone.fetch_add(1, Ordering::SeqCst);
                    r#"<table class="torrents"><tbody><tr><td>head</td></tr></tbody></table>"#
                }
            }),
        )
        .route(
            "/torrentrss.php",
            get(|| async {
                let pub_now = chrono::Utc::now().to_rfc2822();
                format!(
                    r#"<?xml version="1.0" encoding="utf-8"?>
<rss version="2.0"><channel><title>HDSky</title>
  <item>
    <title><![CDATA[Shogun.2024.S01E02.2160p.WEB-DL.DDP5.1.Atmos.H.265-ADWeb [8.20 GB]]]></title>
    <link>https://hdsky.me/details.php?id=9002</link>
    <guid isPermaLink="false">bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb</guid>
    <description><![CDATA[[Free]]]></description>
    <enclosure url="/download.php?id=9002&amp;passkey=0123456789abcdef0123456789abcdef" length="8804682956" type="application/x-bittorrent" />
    <pubDate>{pub_now}</pubDate>
  </item>
  <item>
    <title><![CDATA[Dune.2021.2160p.UHD.BluRay.REMUX.DoVi.Atmos-WiKi [沙丘 2021 简繁中字][65.00 GB]]]></title>
    <link>https://hdsky.me/details.php?id=9003</link>
    <guid isPermaLink="false">cccccccccccccccccccccccccccccccccccccccc</guid>
    <description><![CDATA[IMDb: https://www.imdb.com/title/tt1160419/ [2xFree]]]></description>
    <enclosure url="/download.php?id=9003&amp;passkey=0123456789abcdef0123456789abcdef" length="69793218560" type="application/x-bittorrent" />
    <pubDate>{pub_now}</pubDate>
  </item>
</channel></rss>"#
                )
            }),
        );
    let (pt_url, pt_srv) = spawn_mock_server(pt_router).await;

    // SAFETY: serialized under TMDB_ENV_LOCK
    unsafe {
        std::env::set_var("KINE_TMDB_BASE_URL", &tmdb_url);
    }

    // Configure settings (TMDB, Emby, Movies/TV dirs on same temp fs)
    let set_res = req_raw(
        &app,
        Method::PUT,
        "/api/v1/settings",
        Some(&cookie),
        Some(json!({
            "tmdb_api_key": "tmdb-e2e-m45",
            "tmdb_use_proxy": false,
            "emby_url": emby_url,
            "emby_api_key": "emby-e2e-token",
            "movies_dir": movies_dir.to_string_lossy(),
            "tv_dir": tv_dir.to_string_lossy()
        })),
    )
    .await;
    assert_eq!(set_res.status(), StatusCode::OK);

    // Create PT site & Transmission downloader
    let site_res = req_raw(
        &app,
        Method::POST,
        "/api/v1/sites",
        Some(&cookie),
        Some(json!({
            "code": "hdsky",
            "name": "HDSky",
            "engine": "nexusphp",
            "template_id": "hdsky",
            "domain": pt_url,
            "cookie": "c_secure_uid=1",
            "passkey": "0123456789abcdef0123456789abcdef",
            "rate_limit_ms": 500
        })),
    )
    .await;
    assert_eq!(site_res.status(), StatusCode::CREATED);
    let site_id = read_json(site_res).await["id"].as_i64().unwrap();

    let dl_res = req_raw(
        &app,
        Method::POST,
        "/api/v1/downloaders",
        Some(&cookie),
        Some(json!({
            "name": "Mock TR",
            "rpc_url": format!("{tr_url}/transmission/rpc"),
            "username": "admin",
            "password": "tr-password",
            "default_download_dir": dl_dir.to_string_lossy(),
            "managed_label": "kine",
            "is_default": true
        })),
    )
    .await;
    assert_eq!(dl_res.status(), StatusCode::CREATED);
    let dl_id = read_json(dl_res).await["id"].as_i64().unwrap();

    // Test Transmission connection (triggers 409 handshake)
    let tr_test = req_raw(
        &app,
        Method::POST,
        &format!("/api/v1/downloaders/{dl_id}/test"),
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(tr_test.status(), StatusCode::OK);
    let tr_test_json = read_json(tr_test).await;
    assert_eq!(tr_test_json["ok"], true);
    assert_eq!(tr_test_json["version"], "4.0.6 (mock)");
    assert!(tr_state.handshake_hits.load(Ordering::SeqCst) >= 1);

    // ------------------------------------------------------------------------
    // M4A: App-pushed movie -> Transmission complete -> fingerprints + hardlink
    //      + companion subtitles + Emby targeted refresh
    // ------------------------------------------------------------------------
    let push_res = req_raw(
        &app,
        Method::POST,
        "/api/v1/downloads/push",
        Some(&cookie),
        Some(json!({
            "site_id": site_id,
            "site_torrent_id": "7001",
            "download_url": format!("{pt_url}/download.php?id=7001"),
            "title": "Dune.Part.Two.2024.2160p.UHD.BluRay.REMUX-WiKi",
            "tmdb_id": 693134,
            "media_type": "movie",
            "size_bytes": 50000000_u64
        })),
    )
    .await;
    assert_eq!(push_res.status(), StatusCode::CREATED);
    let task_json = read_json(push_res).await;
    let movie_task_id = task_json["id"].as_i64().unwrap();
    let movie_hash = task_json["info_hash"].as_str().unwrap().to_string();
    assert_eq!(task_json["status"], "downloading");
    assert_eq!(
        tr_state.added_labels.lock().await[0],
        vec!["kine".to_string()]
    );
    assert_eq!(
        tr_state.added_download_dirs.lock().await[0],
        None,
        "Kine must not pass its local container path as Transmission download-dir"
    );

    // Materialize downloaded movie + companion subtitles on disk
    let movie_src_dir = dl_dir.join("Dune.Part.Two.2024.2160p.UHD.BluRay.REMUX-WiKi");
    std::fs::create_dir_all(&movie_src_dir).unwrap();
    let movie_mkv = movie_src_dir.join("Dune.Part.Two.2024.2160p.UHD.BluRay.REMUX-WiKi.mkv");
    let movie_chs = movie_src_dir.join("Dune.Part.Two.2024.2160p.UHD.BluRay.REMUX-WiKi.chs.ass");
    let movie_eng = movie_src_dir.join("Dune.Part.Two.2024.2160p.UHD.BluRay.REMUX-WiKi.eng.srt");
    std::fs::write(&movie_mkv, b"fake-4k-remux-video-stream").unwrap();
    std::fs::write(&movie_chs, b"chinese-subtitles").unwrap();
    std::fs::write(&movie_eng, b"english-subtitles").unwrap();

    // Also add an unidentifiable torrent in watch_dir for M4B manual takeover + pending queue
    let mystery_mkv = watch_dir.join("unrecognizable_xyz_999.mkv");
    let mystery_sub = watch_dir.join("unrecognizable_xyz_999.chs.srt");
    std::fs::write(&mystery_mkv, b"mystery-movie-stream").unwrap();
    std::fs::write(&mystery_sub, b"mystery-chs-sub").unwrap();

    {
        let mut guard = tr_state.torrents.write().await;
        // Simulate decoupled Docker mounts: Transmission reports `/downloads` and
        // `/downloads/manual_watch`, while Kine maps them into `dl_dir` and `watch_dir`.
        guard.push(MockTrTorrent {
            hash: movie_hash.clone(),
            name: "Dune.Part.Two.2024.2160p.UHD.BluRay.REMUX-WiKi".to_string(),
            download_dir: "/downloads".to_string(),
            labels: vec!["kine".to_string()],
            percent_done: 1.0,
            is_finished: true,
            total_size: 26 + 17 + 17,
            files: vec![
                (
                    "Dune.Part.Two.2024.2160p.UHD.BluRay.REMUX-WiKi/Dune.Part.Two.2024.2160p.UHD.BluRay.REMUX-WiKi.mkv".to_string(),
                    26,
                ),
                (
                    "Dune.Part.Two.2024.2160p.UHD.BluRay.REMUX-WiKi/Dune.Part.Two.2024.2160p.UHD.BluRay.REMUX-WiKi.chs.ass".to_string(),
                    17,
                ),
            ],
        });
        guard.push(MockTrTorrent {
            hash: "ffffffffffffffffffffffffffffffffffffffff".to_string(),
            name: "unrecognizable_xyz_999.mkv".to_string(),
            download_dir: "/downloads/manual_watch".to_string(),
            labels: vec!["Kine".to_string()], // case-insensitive managed_label takeover + subdir rebase!
            percent_done: 1.0,
            is_finished: true,
            total_size: 20,
            files: vec![("unrecognizable_xyz_999.mkv".to_string(), 20)],
        });
    }

    let polled = run_transmission_poll_once(&state).await.unwrap();
    assert_eq!(polled, 2);

    // Check fingerprints persisted for cross-seeding
    let fps = state.db.list_fingerprints_for_task(movie_task_id).await.unwrap();
    assert_eq!(fps.len(), 2);
    assert_eq!(fps[0].file_size_bytes, 26);

    // Check hardlink + same inode + companion subtitles
    let expected_movie_target = movies_dir
        .join("沙丘2 (2024) [tmdbid=693134]")
        .join("沙丘2 (2024) - 2160p.mkv");
    assert!(expected_movie_target.exists(), "movie hardlink missing");
    #[cfg(unix)]
    assert!(same_inode(&movie_mkv, &expected_movie_target));

    let expected_chs = expected_movie_target.with_file_name("沙丘2 (2024) - 2160p.chs.ass");
    let expected_eng = expected_movie_target.with_file_name("沙丘2 (2024) - 2160p.eng.srt");
    assert!(expected_chs.exists(), "companion .chs.ass missing");
    assert!(expected_eng.exists(), "companion .eng.srt missing");
    #[cfg(unix)]
    assert!(same_inode(&movie_chs, &expected_chs));

    // Check Emby received targeted partial refresh
    assert!(
        emby_refreshed
            .lock()
            .await
            .iter()
            .any(|p| p.contains("沙丘2 (2024) [tmdbid=693134]")),
        "expected Emby Library/Media/Updated call for movie folder"
    );

    // ------------------------------------------------------------------------
    // M4B: Manual pending queue -> validation + resolve with collision suffix
    // ------------------------------------------------------------------------
    let pending_res = req_raw(&app, Method::GET, "/api/v1/transfers/pending", Some(&cookie), None).await;
    assert_eq!(pending_res.status(), StatusCode::OK);
    let pending_json = read_json(pending_res).await;
    let pending_arr = pending_json.as_array().unwrap();
    assert_eq!(pending_arr.len(), 1);
    let pending_id = pending_arr[0]["id"].as_i64().unwrap();

    // Regression check (Defect #4): invalid tmdb_id <= 0 rejected with 400
    let bad_resolve = req_raw(
        &app,
        Method::POST,
        &format!("/api/v1/transfers/{pending_id}/resolve"),
        Some(&cookie),
        Some(json!({ "tmdb_id": 0, "media_type": "movie" })),
    )
    .await;
    assert_eq!(bad_resolve.status(), StatusCode::BAD_REQUEST);

    // Resolve manually to Movie 693134 (will collide cleanly if same name or create separate target)
    let resolve_res = req_raw(
        &app,
        Method::POST,
        &format!("/api/v1/transfers/{pending_id}/resolve"),
        Some(&cookie),
        Some(json!({ "tmdb_id": 693134, "media_type": "movie" })),
    )
    .await;
    assert_eq!(resolve_res.status(), StatusCode::OK);
    let resolved_json = read_json(resolve_res).await;
    assert_eq!(resolved_json["status"], "linked");
    let resolved_target = PathBuf::from(resolved_json["target_path"].as_str().unwrap());
    assert!(resolved_target.exists());
    #[cfg(unix)]
    assert!(same_inode(&mystery_mkv, &resolved_target));
    // Companion subtitle for mystery file also linked
    assert!(
        resolved_target
            .with_file_name(format!(
                "{}.chs.srt",
                resolved_target.file_stem().unwrap().to_str().unwrap()
            ))
            .exists()
    );

    // Pending queue is now empty
    let pending_after = req_raw(&app, Method::GET, "/api/v1/transfers/pending", Some(&cookie), None).await;
    assert_eq!(read_json(pending_after).await.as_array().unwrap().len(), 0);

    // ------------------------------------------------------------------------
    // M5: Subscriptions — TV Emby dedup + English RSS Layer 1 + Movie conflicting IMDb guard
    // ------------------------------------------------------------------------
    // Create TV subscription for Shogun S01 (TMDB title = "幕府将军", original_title = "Shogun")
    // before new RSS arrives so the new-RSS-only subscription matcher accepts it.
    let sub_tv_res = req_raw(
        &app,
        Method::POST,
        "/api/v1/subscriptions",
        Some(&cookie),
        Some(json!({
            "tmdb_id": 126308,
            "media_type": "tv",
            "season_number": 1
        })),
    )
    .await;
    assert_eq!(sub_tv_res.status(), StatusCode::CREATED);
    let sub_tv = read_json(sub_tv_res).await;
    let sub_tv_id = sub_tv["id"].as_i64().unwrap();
    let eps = sub_tv["episodes"].as_array().unwrap();
    assert_eq!(eps.len(), 2);
    assert_eq!(eps[0]["episode"], 1);
    assert_eq!(eps[0]["status"], "in_emby", "Emby dedup must mark S01E01 in_emby");
    assert_eq!(eps[1]["episode"], 2);
    assert_eq!(eps[1]["status"], "missing");

    // Populate fresh RSS cache from mock NexusPHP RSS feed after subscription creation
    let rss_count = run_rss_sync_once(&state).await.unwrap();
    assert_eq!(rss_count, 2);

    // Sync TV subscription: MUST match Shogun S01E02 from local RSS cache via original_title (0 live site hits!)
    pt_live_search_hits.store(0, Ordering::SeqCst);
    let sync_tv_res = req_raw(
        &app,
        Method::POST,
        &format!("/api/v1/subscriptions/{sub_tv_id}/sync"),
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(sync_tv_res.status(), StatusCode::OK);
    let sync_tv = read_json(sync_tv_res).await;
    assert_eq!(sync_tv["pushed"], 1, "expected S01E02 pushed from RSS cache: {sync_tv}");
    assert_eq!(
        pt_live_search_hits.load(Ordering::SeqCst),
        0,
        "RSS Layer 1 hit via original_title should avoid live PT site search"
    );

    // Verify S01E02 is now `downloading` while S01E01 remained `in_emby`
    let subs_list = req_raw(&app, Method::GET, "/api/v1/subscriptions", Some(&cookie), None).await;
    let subs_arr = read_json(subs_list).await;
    let reloaded_tv = subs_arr
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["id"] == sub_tv_id)
        .unwrap();
    assert_eq!(reloaded_tv["episodes"][0]["status"], "in_emby");
    assert_eq!(reloaded_tv["episodes"][1]["status"], "downloading");

    // Regression check (Defect #4): Multi-file TV pack with 1 parseable ep + 1 unparseable ep
    // MUST route the unparseable file to manual_pending and NOT mark ep 2 as organized!
    let pack_dir = dl_dir.join("Shogun.2024.S01E01-E02.2160p.WEB-DL-ADWeb");
    std::fs::create_dir_all(&pack_dir).unwrap();
    let ep1_file = pack_dir.join("Shogun.2024.S01E01.2160p.WEB-DL-ADWeb.mkv");
    let weird_file = pack_dir.join("bonus_mystery_track.mkv");
    std::fs::write(&ep1_file, b"shogun-ep1").unwrap();
    std::fs::write(&weird_file, b"shogun-mystery").unwrap();

    let pack_task = state
        .db
        .upsert_download_task(&UpsertDownloadTaskInput {
            downloader_id: dl_id,
            info_hash: "eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee".to_string(),
            site_id: Some(site_id),
            site_torrent_id: Some("9100".to_string()),
            tmdb_id: Some(126308),
            media_type: Some("tv".to_string()),
            subscription_id: Some(sub_tv_id),
            title: "Shogun.2024.S01E01-E02.2160p.WEB-DL-ADWeb".to_string(),
            save_path: dl_dir.to_string_lossy().to_string(),
            total_size_bytes: 24,
            source: "app".to_string(),
            status: "completed".to_string(),
            error_msg: None,
        })
        .await
        .unwrap();
    let pack_summary = organize_download_task(
        &state,
        &pack_task,
        &[
            TorrentFileInfo {
                relative_path: "Shogun.2024.S01E01-E02.2160p.WEB-DL-ADWeb/Shogun.2024.S01E01.2160p.WEB-DL-ADWeb.mkv".to_string(),
                length: 10,
            },
            TorrentFileInfo {
                relative_path: "Shogun.2024.S01E01-E02.2160p.WEB-DL-ADWeb/bonus_mystery_track.mkv".to_string(),
                length: 14,
            },
        ],
    )
    .await
    .unwrap();
    assert_eq!(pack_summary.linked, 1);
    assert_eq!(
        pack_summary.manual_pending, 1,
        "unparseable file inside multi-file TV pack must enter manual_pending"
    );
    // Episode 2 MUST NOT have been falsely marked organized!
    let tv_after_pack = state.db.get_subscription(sub_tv_id).await.unwrap().unwrap();
    let ep2 = tv_after_pack.episodes.iter().find(|e| e.episode == 2).unwrap();
    assert_ne!(
        ep2.status, "organized",
        "episode 2 must not be marked organized when only ep 1 was linked"
    );

    // Regression check (Defect #5): Conflicting IMDb ID in RSS (`tt1160419` Dune 2021) MUST NOT
    // be auto-pushed for Movie subscription Dune: Part Two (`tt15239678`)!
    let sub_mov_res = req_raw(
        &app,
        Method::POST,
        "/api/v1/subscriptions",
        Some(&cookie),
        Some(json!({
            "tmdb_id": 693134,
            "media_type": "movie"
        })),
    )
    .await;
    assert_eq!(sub_mov_res.status(), StatusCode::CREATED);
    let sub_mov_id = read_json(sub_mov_res).await["id"].as_i64().unwrap();

    let sync_mov_res = req_raw(
        &app,
        Method::POST,
        &format!("/api/v1/subscriptions/{sub_mov_id}/sync"),
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(sync_mov_res.status(), StatusCode::OK);
    let sync_mov = read_json(sync_mov_res).await;
    assert_eq!(
        sync_mov["pushed"], 0,
        "conflicting IMDb tt1160419 must not be auto-pushed for subscription tt15239678: {sync_mov}"
    );

    // Test PATCH (nullable scoring_profile_id: null clears profile) & DELETE subscription
    let patch_sub = req_raw(
        &app,
        Method::PATCH,
        &format!("/api/v1/subscriptions/{sub_mov_id}"),
        Some(&cookie),
        Some(json!({ "status": "paused", "scoring_profile_id": null })),
    )
    .await;
    assert_eq!(patch_sub.status(), StatusCode::OK);
    let patched_sub = read_json(patch_sub).await;
    assert_eq!(patched_sub["status"], "paused");
    assert!(patched_sub["scoring_profile_id"].is_null());

    let del_sub = req_raw(
        &app,
        Method::DELETE,
        &format!("/api/v1/subscriptions/{sub_mov_id}"),
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(del_sub.status(), StatusCode::OK);
    assert_eq!(read_json(del_sub).await["ok"], true);

    // Cleanup env & mock servers
    unsafe {
        std::env::remove_var("KINE_TMDB_BASE_URL");
    }
    tr_srv.abort();
    emby_srv.abort();
    tmdb_srv.abort();
    pt_srv.abort();
}

#[tokio::test]
async fn cookiecloud_extension_gzip_cors_and_root_compat() {
    use flate2::Compression;
    use flate2::write::GzEncoder;
    use std::io::Write;

    let tmp = TempDir::new().unwrap();
    let state = AppState::initialize(test_config(&tmp)).await.unwrap();
    let app = build_router(state.clone());
    let admin_cookie = setup_admin_cookie(&app).await;

    let settings_res = req_raw(&app, Method::GET, "/api/v1/settings", Some(&admin_cookie), None).await;
    let cc_uuid = read_json(settings_res).await["cookiecloud_uuid"]
        .as_str()
        .unwrap()
        .to_string();
    let cc_password = "ext-password-123";

    let save_res = req_raw(
        &app,
        Method::PUT,
        "/api/v1/settings",
        Some(&admin_cookie),
        Some(json!({ "cookiecloud_password": cc_password })),
    )
    .await;
    assert_eq!(save_res.status(), StatusCode::OK);

    // 1. CORS preflight OPTIONS /cookiecloud/update from chrome-extension:// origin
    let preflight = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::OPTIONS)
                .uri("/cookiecloud/update")
                .header(header::ORIGIN, "chrome-extension://test-extension-id")
                .header(header::ACCESS_CONTROL_REQUEST_METHOD, "POST")
                .header(
                    header::ACCESS_CONTROL_REQUEST_HEADERS,
                    "content-type, content-encoding",
                )
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert!(
        preflight.status().is_success(),
        "CORS preflight failed with status {}",
        preflight.status()
    );
    assert!(
        preflight
            .headers()
            .contains_key(header::ACCESS_CONTROL_ALLOW_ORIGIN),
        "CORS preflight missing Access-Control-Allow-Origin"
    );

    // 2. Gzip-compressed POST /cookiecloud/update (official CookieCloud pako.gzip behavior)
    let raw_payload = json!({
        "cookie_data": {
            "hdsky.me": [{
                "domain": ".hdsky.me",
                "name": "c_secure_uid",
                "value": "999",
                "path": "/",
                "secure": true,
                "httpOnly": true
            }]
        },
        "local_storage_data": {}
    })
    .to_string();
    let encrypted = encrypt_cookiecloud(&cc_uuid, cc_password, &raw_payload).unwrap();
    let body_json = json!({ "uuid": cc_uuid, "encrypted": encrypted }).to_string();

    let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(body_json.as_bytes()).unwrap();
    let gz_bytes = encoder.finish().unwrap();

    let update_res = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/cookiecloud/update")
                .header(header::ORIGIN, "chrome-extension://test-extension-id")
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::CONTENT_ENCODING, "gzip")
                .body(Body::from(gz_bytes))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(
        update_res.status(),
        StatusCode::OK,
        "gzip POST /cookiecloud/update failed: {}",
        read_body_text(update_res).await
    );
    assert!(
        update_res
            .headers()
            .contains_key(header::ACCESS_CONTROL_ALLOW_ORIGIN),
        "POST /cookiecloud/update missing Access-Control-Allow-Origin"
    );
    let update_json = read_json(update_res).await;
    assert_eq!(update_json["action"], "done");

    // 3. GET /cookiecloud root probe returns JSON instead of SPA HTML
    let root_res = req_raw(&app, Method::GET, "/cookiecloud", None, None).await;
    assert_eq!(root_res.status(), StatusCode::OK);
    let root_json = read_json(root_res).await;
    assert_eq!(root_json["action"], "done");

    // 4. Newer `aes-128-cbc-fixed` mode + gzip upload decrypts and syncs site cookie cleanly
    let add_site = req_raw(
        &app,
        Method::POST,
        "/api/v1/sites",
        Some(&admin_cookie),
        Some(json!({
            "code": "hdsky-cc",
            "name": "HDSky CC Test",
            "engine": "nexusphp",
            "template_id": "hdsky",
            "domain": "https://hdsky.me",
            "passkey": "alreadyhaspasskey0123456789abcdef"
        })),
    )
    .await;
    assert_eq!(add_site.status(), StatusCode::CREATED);

    let enc_fixed = encrypt_cookiecloud(&cc_uuid, cc_password, &raw_payload).unwrap();
    let fixed_json = json!({
        "uuid": cc_uuid,
        "encrypted": enc_fixed,
        "crypto_type": "aes-128-cbc-fixed"
    })
    .to_string();
    let mut enc2 = GzEncoder::new(Vec::new(), Compression::default());
    enc2.write_all(fixed_json.as_bytes()).unwrap();
    let gz_fixed = enc2.finish().unwrap();

    let fixed_res = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/cookiecloud/update")
                .header(header::ORIGIN, "chrome-extension://test-extension-id")
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::CONTENT_ENCODING, "gzip")
                .body(Body::from(gz_fixed))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(fixed_res.status(), StatusCode::OK);
    assert_eq!(read_json(fixed_res).await["action"], "done");

    let sites_res = req_raw(&app, Method::GET, "/api/v1/sites", Some(&admin_cookie), None).await;
    let sites = read_json(sites_res).await;
    let site = sites
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["code"] == "hdsky-cc")
        .unwrap();
    assert_eq!(
        site["has_cookie"], true,
        "aes-128-cbc-fixed upload should decrypt and update site cookie"
    );
}

#[tokio::test]
async fn transmission_removed_torrent_reconciliation_and_delete_download_api() {
    use kine::db::subscriptions::{CreateSubscriptionInput, UpsertEpisodeInput};

    #[derive(Clone, Default)]
    struct MockRemoveTrState {
        torrents: Arc<RwLock<Vec<Value>>>,
        removed_calls: Arc<Mutex<Vec<(Vec<String>, bool)>>>,
    }

    let tr_state = MockRemoveTrState::default();
    let tr_router = Router::new()
        .route(
            "/transmission/rpc",
            post(
                |axum::extract::State(st): axum::extract::State<MockRemoveTrState>,
                 headers: HeaderMap,
                 Json(body): Json<Value>| async move {
                    if headers
                        .get("X-Transmission-Session-Id")
                        .and_then(|v| v.to_str().ok())
                        != Some("tr-reconcile-sid")
                    {
                        let mut resp = StatusCode::CONFLICT.into_response();
                        resp.headers_mut().insert(
                            "X-Transmission-Session-Id",
                            HeaderValue::from_static("tr-reconcile-sid"),
                        );
                        return resp;
                    }
                    match body.get("method").and_then(Value::as_str).unwrap_or("") {
                        "session-get" => Json(json!({
                            "result": "success",
                            "arguments": {
                                "version": "4.0.6 (mock)",
                                "rpc-version": 17,
                                "download-dir": "/download1"
                            }
                        }))
                        .into_response(),
                        "torrent-get" => {
                            let list = st.torrents.read().await.clone();
                            Json(json!({
                                "result": "success",
                                "arguments": { "torrents": list }
                            }))
                            .into_response()
                        }
                        "torrent-remove" => {
                            let ids: Vec<String> = body
                                .pointer("/arguments/ids")
                                .and_then(Value::as_array)
                                .map(|arr| {
                                    arr.iter()
                                        .filter_map(Value::as_str)
                                        .map(str::to_string)
                                        .collect()
                                })
                                .unwrap_or_default();
                            let delete_local = body
                                .pointer("/arguments/delete-local-data")
                                .and_then(Value::as_bool)
                                .unwrap_or(false);
                            st.removed_calls.lock().await.push((ids.clone(), delete_local));
                            let mut guard = st.torrents.write().await;
                            guard.retain(|t| {
                                let h = t
                                    .get("hashString")
                                    .and_then(Value::as_str)
                                    .unwrap_or("")
                                    .to_ascii_lowercase();
                                !ids.iter().any(|rm| rm.eq_ignore_ascii_case(&h))
                            });
                            Json(json!({ "result": "success", "arguments": {} })).into_response()
                        }
                        _ => Json(json!({ "result": "success", "arguments": {} })).into_response(),
                    }
                },
            ),
        )
        .with_state(tr_state.clone());
    let (tr_url, tr_srv) = spawn_mock_server(tr_router).await;

    let tmp = TempDir::new().unwrap();
    let state = AppState::initialize(test_config(&tmp)).await.unwrap();
    let app = build_router(state.clone());
    let cookie = setup_admin_cookie(&app).await;

    // 1. Register mock Transmission downloader
    let dl_res = req_raw(
        &app,
        Method::POST,
        "/api/v1/downloaders",
        Some(&cookie),
        Some(json!({
            "name": "TR Reconcile",
            "kind": "transmission",
            "rpc_url": format!("{tr_url}/transmission/rpc"),
            "default_download_dir": "/data/download",
            "managed_label": "kine",
            "is_default": true
        })),
    )
    .await;
    assert_eq!(dl_res.status(), StatusCode::CREATED);
    let dl_id = read_json(dl_res).await["id"].as_i64().unwrap();

    // 2. Seed a subscription with 2 episodes and 2 downloading tasks:
    //    - hash_gone: already removed from Transmission externally
    //    - hash_present: still actively downloading in Transmission
    let sub = state
        .db
        .create_subscription(&CreateSubscriptionInput {
            tmdb_id: 9001,
            imdb_id: None,
            media_type: "tv".to_string(),
            title: "Test Show".to_string(),
            original_title: None,
            year: Some(2025),
            poster_path: None,
            season_number: Some(1),
            scoring_profile_id: None,
            site_ids: vec![],
            status: "active".to_string(),
        })
        .await
        .unwrap();
    state
        .db
        .upsert_subscription_episodes(
            sub.id,
            &[
                UpsertEpisodeInput {
                    season: 1,
                    episode: 1,
                    air_date: None,
                    status: "missing".to_string(),
                },
                UpsertEpisodeInput {
                    season: 1,
                    episode: 2,
                    air_date: None,
                    status: "missing".to_string(),
                },
            ],
        )
        .await
        .unwrap();

    let hash_gone = "1111111111111111111111111111111111111111";
    let hash_present = "2222222222222222222222222222222222222222";

    let task_gone = state
        .db
        .upsert_download_task(&UpsertDownloadTaskInput {
            downloader_id: dl_id,
            info_hash: hash_gone.to_string(),
            site_id: None,
            site_torrent_id: None,
            tmdb_id: Some(9001),
            media_type: Some("tv".to_string()),
            subscription_id: Some(sub.id),
            title: "Test.Show.S01E01.2160p".to_string(),
            save_path: "/data/download".to_string(),
            total_size_bytes: 1_000_000,
            source: "app".to_string(),
            status: "downloading".to_string(),
            error_msg: None,
        })
        .await
        .unwrap();
    let task_present = state
        .db
        .upsert_download_task(&UpsertDownloadTaskInput {
            downloader_id: dl_id,
            info_hash: hash_present.to_string(),
            site_id: None,
            site_torrent_id: None,
            tmdb_id: Some(9001),
            media_type: Some("tv".to_string()),
            subscription_id: Some(sub.id),
            title: "Test.Show.S01E02.2160p".to_string(),
            save_path: "/data/download".to_string(),
            total_size_bytes: 2_000_000,
            source: "app".to_string(),
            status: "downloading".to_string(),
            error_msg: None,
        })
        .await
        .unwrap();

    state
        .db
        .set_episode_status(sub.id, 1, 1, "downloading", Some(task_gone.id))
        .await
        .unwrap();
    state
        .db
        .set_episode_status(sub.id, 1, 2, "downloading", Some(task_present.id))
        .await
        .unwrap();

    // Only `hash_present` exists in Transmission (simulating user deleted `hash_gone` in TR)
    tr_state.torrents.write().await.push(json!({
        "id": 1,
        "hashString": hash_present,
        "name": "Test.Show.S01E02.2160p",
        "downloadDir": "/download1",
        "labels": ["kine"],
        "percentDone": 0.35,
        "totalSize": 2_000_000_u64,
        "isFinished": false,
        "leftUntilDone": 1_300_000_u64
    }));

    // 3. Trigger sync via API -> `task_gone` transitions to failed + S01E01 resets to missing
    let sync_res = req_raw(
        &app,
        Method::POST,
        "/api/v1/downloads/sync",
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(sync_res.status(), StatusCode::OK);
    let sync_json = read_json(sync_res).await;
    assert_eq!(sync_json["processed"], 1);

    let updated_gone = state.db.get_download_task(task_gone.id).await.unwrap().unwrap();
    assert_eq!(updated_gone.status, "failed");
    assert_eq!(
        updated_gone.error_msg.as_deref(),
        Some("种子已从下载器中移除")
    );

    let updated_present = state
        .db
        .get_download_task(task_present.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(updated_present.status, "downloading");

    let sub_after_sync = state.db.get_subscription(sub.id).await.unwrap().unwrap();
    assert_eq!(sub_after_sync.episodes[0].status, "missing");
    assert_eq!(sub_after_sync.episodes[0].download_task_id, None);
    assert_eq!(sub_after_sync.episodes[1].status, "downloading");

    // Re-running sync is idempotent (0 newly reconciled)
    let sync_again = req_raw(
        &app,
        Method::POST,
        "/api/v1/downloads/sync",
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(sync_again.status(), StatusCode::OK);
    assert_eq!(read_json(sync_again).await["processed"], 0);

    // 4. DELETE record-only on `task_gone` -> removes DB row without calling Transmission
    let del_record_only = req_raw(
        &app,
        Method::DELETE,
        &format!("/api/v1/downloads/{}", task_gone.id),
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(del_record_only.status(), StatusCode::OK);
    let del_record_json = read_json(del_record_only).await;
    assert_eq!(del_record_json["ok"], true);
    assert_eq!(del_record_json["removed_from_downloader"], false);
    assert!(state.db.get_download_task(task_gone.id).await.unwrap().is_none());
    assert!(tr_state.removed_calls.lock().await.is_empty());

    // 5. DELETE with `delete_torrent=true&delete_data=true` on `task_present`
    //    -> calls Transmission `torrent-remove` with delete-local-data=true, removes DB row,
    //       and resets S01E02 back to `missing`.
    let del_with_tr = req_raw(
        &app,
        Method::DELETE,
        &format!(
            "/api/v1/downloads/{}?delete_torrent=true&delete_data=true",
            task_present.id
        ),
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(del_with_tr.status(), StatusCode::OK);
    let del_tr_json = read_json(del_with_tr).await;
    assert_eq!(del_tr_json["ok"], true);
    assert_eq!(del_tr_json["removed_from_downloader"], true);
    assert!(state.db.get_download_task(task_present.id).await.unwrap().is_none());
    assert!(tr_state.torrents.read().await.is_empty());
    let calls = tr_state.removed_calls.lock().await;
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].0, vec![hash_present.to_string()]);
    assert!(calls[0].1);

    let sub_after_del = state.db.get_subscription(sub.id).await.unwrap().unwrap();
    assert_eq!(sub_after_del.episodes[1].status, "missing");
    assert_eq!(sub_after_del.episodes[1].download_task_id, None);

    // 6. Deleting nonexistent task returns 404
    let del_404 = req_raw(
        &app,
        Method::DELETE,
        &format!("/api/v1/downloads/{}", task_present.id),
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(del_404.status(), StatusCode::NOT_FOUND);

    // 7. Transmission local filesystem error (error=3) at 100% surfaces real TR error
    //    instead of falsely scanning disk and reporting "未找到可整理的视频文件";
    //    and a torrent saved outside Transmission's session download-dir fails explicitly
    //    without same-path compatibility fallback.
    let hash_local_err = "3333333333333333333333333333333333333333";
    let hash_outside_root = "4444444444444444444444444444444444444444";

    let task_local_err = state
        .db
        .upsert_download_task(&UpsertDownloadTaskInput {
            downloader_id: dl_id,
            info_hash: hash_local_err.to_string(),
            site_id: None,
            site_torrent_id: None,
            tmdb_id: None,
            media_type: Some("movie".to_string()),
            subscription_id: None,
            title: "Deep.In.The.Heart.2014".to_string(),
            save_path: "/data/download".to_string(),
            total_size_bytes: 2_930_000_000,
            source: "app".to_string(),
            status: "downloading".to_string(),
            error_msg: None,
        })
        .await
        .unwrap();

    let task_outside = state
        .db
        .upsert_download_task(&UpsertDownloadTaskInput {
            downloader_id: dl_id,
            info_hash: hash_outside_root.to_string(),
            site_id: None,
            site_torrent_id: None,
            tmdb_id: None,
            media_type: Some("movie".to_string()),
            subscription_id: None,
            title: "Outside.Root.2025".to_string(),
            save_path: "/data/download".to_string(),
            total_size_bytes: 1_500_000_000,
            source: "app".to_string(),
            status: "downloading".to_string(),
            error_msg: None,
        })
        .await
        .unwrap();

    {
        let mut guard = tr_state.torrents.write().await;
        guard.push(json!({
            "id": 2,
            "hashString": hash_local_err,
            "name": "Deep.In.The.Heart.2014",
            "downloadDir": "/download1",
            "labels": ["kine"],
            "percentDone": 1.0,
            "totalSize": 2_930_000_000_u64,
            "isFinished": false,
            "leftUntilDone": 0,
            "error": 3,
            "errorString": "Couldn't move '/download1/incomplete' to '/data/download': Permission denied (13)"
        }));
        guard.push(json!({
            "id": 3,
            "hashString": hash_outside_root,
            "name": "Outside.Root.2025",
            "downloadDir": "/data/download",
            "labels": ["kine"],
            "percentDone": 1.0,
            "totalSize": 1_500_000_000_u64,
            "isFinished": true,
            "leftUntilDone": 0,
            "error": 0,
            "errorString": ""
        }));
    }

    let sync_err_res = req_raw(
        &app,
        Method::POST,
        "/api/v1/downloads/sync",
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(sync_err_res.status(), StatusCode::OK);
    assert_eq!(read_json(sync_err_res).await["processed"], 2);

    let got_local_err = state
        .db
        .get_download_task(task_local_err.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(got_local_err.status, "failed");
    assert!(
        got_local_err
            .error_msg
            .as_deref()
            .unwrap_or("")
            .contains("Permission denied (13)"),
        "expected Transmission local error to be surfaced, got: {:?}",
        got_local_err.error_msg
    );

    let got_outside = state
        .db
        .get_download_task(task_outside.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(got_outside.status, "failed");
    assert!(
        got_outside
            .error_msg
            .as_deref()
            .unwrap_or("")
            .contains("不在 Transmission 默认下载目录 '/download1' 下"),
        "expected strict rebase rejection without same-path fallback, got: {:?}",
        got_outside.error_msg
    );

    tr_srv.abort();
}

#[tokio::test]
async fn download_live_stats_pause_resume_and_retry_organize() {
    #[derive(Clone)]
    struct MockLiveTr {
        status: Arc<RwLock<i64>>,
        percent_done: Arc<RwLock<f64>>,
        rate_download: Arc<RwLock<u64>>,
        eta: Arc<RwLock<i64>>,
        is_finished: Arc<RwLock<bool>>,
    }

    let tmp = TempDir::new().unwrap();
    let dl_dir = tmp.path().join("downloads");
    let movies_dir = tmp.path().join("media").join("movie");
    let tv_dir = tmp.path().join("media").join("series");
    std::fs::create_dir_all(&dl_dir).unwrap();
    std::fs::create_dir_all(&movies_dir).unwrap();
    std::fs::create_dir_all(&tv_dir).unwrap();

    let movie_rel = "Interstellar.2014.2160p.BluRay/Interstellar.2014.2160p.BluRay.mkv";
    let movie_src = dl_dir.join(movie_rel);
    std::fs::create_dir_all(movie_src.parent().unwrap()).unwrap();
    std::fs::write(&movie_src, b"interstellar-4k-stream").unwrap();

    let hash = "5555555555555555555555555555555555555555";
    let tr_state = MockLiveTr {
        status: Arc::new(RwLock::new(4)), // downloading
        percent_done: Arc::new(RwLock::new(0.45)),
        rate_download: Arc::new(RwLock::new(24_000_000)),
        eta: Arc::new(RwLock::new(185)),
        is_finished: Arc::new(RwLock::new(false)),
    };

    let tr_router = Router::new()
        .route(
            "/transmission/rpc",
            post(
                move |State(st): State<MockLiveTr>, headers: HeaderMap, Json(body): Json<Value>| async move {
                    if headers
                        .get("X-Transmission-Session-Id")
                        .and_then(|v| v.to_str().ok())
                        != Some("tr-live-sid")
                    {
                        let mut resp = StatusCode::CONFLICT.into_response();
                        resp.headers_mut().insert(
                            "X-Transmission-Session-Id",
                            HeaderValue::from_static("tr-live-sid"),
                        );
                        return resp;
                    }
                    match body.get("method").and_then(Value::as_str).unwrap_or("") {
                        "session-get" => Json(json!({
                            "result": "success",
                            "arguments": {
                                "version": "4.0.6 (mock)",
                                "rpc-version": 17,
                                "download-dir": "/download1"
                            }
                        }))
                        .into_response(),
                        "torrent-stop" => {
                            *st.status.write().await = 0;
                            *st.rate_download.write().await = 0;
                            Json(json!({ "result": "success", "arguments": {} })).into_response()
                        }
                        "torrent-start" => {
                            *st.status.write().await = 4;
                            *st.rate_download.write().await = 24_000_000;
                            Json(json!({ "result": "success", "arguments": {} })).into_response()
                        }
                        "torrent-get" => {
                            if body.pointer("/arguments/ids").is_some() {
                                return Json(json!({
                                    "result": "success",
                                    "arguments": {
                                        "torrents": [{
                                            "hashString": hash,
                                            "files": [{ "name": movie_rel, "length": 22_u64 }]
                                        }]
                                    }
                                }))
                                .into_response();
                            }
                            let is_done = *st.is_finished.read().await;
                            Json(json!({
                                "result": "success",
                                "arguments": {
                                    "torrents": [{
                                        "id": 1,
                                        "hashString": hash,
                                        "name": "Interstellar.2014.2160p.BluRay",
                                        "downloadDir": "/download1",
                                        "labels": ["kine"],
                                        "percentDone": *st.percent_done.read().await,
                                        "totalSize": 22_u64,
                                        "isFinished": is_done,
                                        "leftUntilDone": if is_done { 0 } else { 12 },
                                        "status": *st.status.read().await,
                                        "rateDownload": *st.rate_download.read().await,
                                        "rateUpload": if is_done { 128_000_u64 } else { 0_u64 },
                                        "eta": *st.eta.read().await,
                                        "uploadRatio": if is_done { 0.8 } else { 0.0 }
                                    }]
                                }
                            }))
                            .into_response()
                        }
                        _ => Json(json!({ "result": "success", "arguments": {} })).into_response(),
                    }
                },
            ),
        )
        .with_state(tr_state.clone());
    let (tr_url, tr_srv) = spawn_mock_server(tr_router).await;

    let state = AppState::initialize(test_config(&tmp)).await.unwrap();
    let app = build_router(state.clone());
    let cookie = setup_admin_cookie(&app).await;

    // Configure local media dirs (no TMDB key needed since task has known metadata)
    let set_res = req_raw(
        &app,
        Method::PUT,
        "/api/v1/settings",
        Some(&cookie),
        Some(json!({
            "movies_dir": movies_dir.to_string_lossy(),
            "tv_dir": tv_dir.to_string_lossy(),
            "movie_template": "{title} ({year})/{title} ({year}) - {resolution}.{ext}"
        })),
    )
    .await;
    assert_eq!(set_res.status(), StatusCode::OK);

    let dl_res = req_raw(
        &app,
        Method::POST,
        "/api/v1/downloaders",
        Some(&cookie),
        Some(json!({
            "name": "Live TR",
            "kind": "transmission",
            "rpc_url": format!("{tr_url}/transmission/rpc"),
            "default_download_dir": dl_dir.to_string_lossy(),
            "managed_label": "kine",
            "is_default": true
        })),
    )
    .await;
    assert_eq!(dl_res.status(), StatusCode::CREATED);
    let dl_id = read_json(dl_res).await["id"].as_i64().unwrap();

    let task = state
        .db
        .upsert_download_task(&UpsertDownloadTaskInput {
            downloader_id: dl_id,
            info_hash: hash.to_string(),
            site_id: None,
            site_torrent_id: None,
            tmdb_id: Some(157336),
            media_type: Some("movie".to_string()),
            subscription_id: None,
            title: "Interstellar.2014.2160p.BluRay".to_string(),
            save_path: dl_dir.to_string_lossy().to_string(),
            total_size_bytes: 22,
            source: "app".to_string(),
            status: "downloading".to_string(),
            error_msg: None,
        })
        .await
        .unwrap();

    // 1. Live telemetry attached on GET /api/v1/downloads
    let list_res = req_raw(&app, Method::GET, "/api/v1/downloads", Some(&cookie), None).await;
    assert_eq!(list_res.status(), StatusCode::OK);
    let list_json = read_json(list_res).await;
    let item = &list_json.as_array().unwrap()[0];
    assert_eq!(item["live"]["state"], "downloading");
    assert_eq!(item["live"]["rate_download"], 24_000_000);
    assert_eq!(item["live"]["eta_secs"], 185);

    // 2. Pause -> live state transitions to `stopped`
    let pause_res = req_raw(
        &app,
        Method::POST,
        &format!("/api/v1/downloads/{}/pause", task.id),
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(pause_res.status(), StatusCode::OK);
    let after_pause = read_json(
        req_raw(&app, Method::GET, "/api/v1/downloads", Some(&cookie), None).await,
    )
    .await;
    assert_eq!(after_pause[0]["live"]["state"], "stopped");
    assert_eq!(after_pause[0]["live"]["rate_download"], 0);

    // 3. Resume -> live state transitions back to `downloading`
    let resume_res = req_raw(
        &app,
        Method::POST,
        &format!("/api/v1/downloads/{}/resume", task.id),
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(resume_res.status(), StatusCode::OK);
    let after_resume = read_json(
        req_raw(&app, Method::GET, "/api/v1/downloads", Some(&cookie), None).await,
    )
    .await;
    assert_eq!(after_resume[0]["live"]["state"], "downloading");

    // 4. Retry organize while still incomplete returns 400
    let early_retry = req_raw(
        &app,
        Method::POST,
        &format!("/api/v1/downloads/{}/retry", task.id),
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(early_retry.status(), StatusCode::BAD_REQUEST);

    // 5. Mark torrent finished & simulate previously failed task -> retry organizes cleanly
    *tr_state.status.write().await = 6;
    *tr_state.percent_done.write().await = 1.0;
    *tr_state.rate_download.write().await = 0;
    *tr_state.eta.write().await = -1;
    *tr_state.is_finished.write().await = true;
    state
        .db
        .update_download_task_status(task.id, "failed", Some("temporary error"), false)
        .await
        .unwrap();

    let retry_res = req_raw(
        &app,
        Method::POST,
        &format!("/api/v1/downloads/{}/retry", task.id),
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(retry_res.status(), StatusCode::OK);
    let retry_json = read_json(retry_res).await;
    assert_eq!(retry_json["linked"], 1);
    assert_eq!(retry_json["failed"], 0);
    assert_eq!(retry_json["task"]["status"], "organized");

    let expected_target = movies_dir
        .join("Interstellar (2014)")
        .join("Interstellar (2014) - 2160p.mkv");
    assert!(expected_target.exists(), "retried hardlink missing");
    #[cfg(unix)]
    assert!(same_inode(&movie_src, &expected_target));

    tr_srv.abort();
}

#[tokio::test]
async fn admin_change_password_verifies_current_and_revokes_other_sessions() {
    let tmp = TempDir::new().unwrap();
    let state = AppState::initialize(test_config(&tmp)).await.unwrap();
    let app = build_router(state.clone());

    let cookie_primary = setup_admin_cookie(&app).await;

    // Sign in from a second device
    let second_login = req_raw(
        &app,
        Method::POST,
        "/api/v1/auth/login",
        None,
        Some(json!({ "username": "verifier", "password": "strong-v1-password" })),
    )
    .await;
    assert_eq!(second_login.status(), StatusCode::OK);
    let cookie_secondary = second_login
        .headers()
        .get(header::SET_COOKIE)
        .unwrap()
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string();

    // 1. Wrong current password -> 400 (not 401 so active session isn't logged out)
    let bad_current = req_raw(
        &app,
        Method::POST,
        "/api/v1/auth/change-password",
        Some(&cookie_primary),
        Some(json!({
            "current_password": "wrong-password",
            "new_password": "new-strong-password-99"
        })),
    )
    .await;
    assert_eq!(bad_current.status(), StatusCode::BAD_REQUEST);

    // 2. Too-short new password -> 400
    let short_new = req_raw(
        &app,
        Method::POST,
        "/api/v1/auth/change-password",
        Some(&cookie_primary),
        Some(json!({
            "current_password": "strong-v1-password",
            "new_password": "short"
        })),
    )
    .await;
    assert_eq!(short_new.status(), StatusCode::BAD_REQUEST);

    // 3. Valid change -> 200, revokes secondary session while keeping primary session active
    let ok_res = req_raw(
        &app,
        Method::POST,
        "/api/v1/auth/change-password",
        Some(&cookie_primary),
        Some(json!({
            "current_password": "strong-v1-password",
            "new_password": "new-strong-password-99"
        })),
    )
    .await;
    assert_eq!(ok_res.status(), StatusCode::OK);
    let ok_json = read_json(ok_res).await;
    assert_eq!(ok_json["ok"], true);
    assert_eq!(ok_json["revoked_sessions"], 1);

    let me_primary = req_raw(&app, Method::GET, "/api/v1/auth/me", Some(&cookie_primary), None).await;
    assert_eq!(me_primary.status(), StatusCode::OK);

    let me_secondary = req_raw(
        &app,
        Method::GET,
        "/api/v1/auth/me",
        Some(&cookie_secondary),
        None,
    )
    .await;
    assert_eq!(me_secondary.status(), StatusCode::UNAUTHORIZED);

    // 4. Old password fails login; new password succeeds
    let old_login = req_raw(
        &app,
        Method::POST,
        "/api/v1/auth/login",
        None,
        Some(json!({ "username": "verifier", "password": "strong-v1-password" })),
    )
    .await;
    assert_eq!(old_login.status(), StatusCode::UNAUTHORIZED);

    let new_login = req_raw(
        &app,
        Method::POST,
        "/api/v1/auth/login",
        None,
        Some(json!({ "username": "verifier", "password": "new-strong-password-99" })),
    )
    .await;
    assert_eq!(new_login.status(), StatusCode::OK);
}

#[tokio::test]
async fn scheduled_jobs_list_configure_and_manual_run() {
    let tmp = TempDir::new().unwrap();
    let state = AppState::initialize(test_config(&tmp)).await.unwrap();
    let app = build_router(state);
    let cookie = setup_admin_cookie(&app).await;

    // 1. List all 6 scheduled jobs with default metadata & intervals
    let list_res = req_raw(&app, Method::GET, "/api/v1/jobs", Some(&cookie), None).await;
    assert_eq!(list_res.status(), StatusCode::OK);
    let jobs = read_json(list_res).await;
    let arr = jobs.as_array().unwrap();
    assert_eq!(arr.len(), 6);
    let rss_job = arr.iter().find(|j| j["job_key"] == "rss_sync").unwrap();
    assert_eq!(rss_job["enabled"], true);
    assert_eq!(rss_job["interval_secs"], 900);
    assert_eq!(rss_job["min_interval_secs"], 300);

    // 2. Reject out-of-range interval (< min_interval_secs) and unknown job key
    let too_fast = req_raw(
        &app,
        Method::PATCH,
        "/api/v1/jobs/rss_sync",
        Some(&cookie),
        Some(json!({ "interval_secs": 10 })),
    )
    .await;
    assert_eq!(too_fast.status(), StatusCode::BAD_REQUEST);

    let unknown = req_raw(
        &app,
        Method::PATCH,
        "/api/v1/jobs/nonexistent_job",
        Some(&cookie),
        Some(json!({ "enabled": false })),
    )
    .await;
    assert_eq!(unknown.status(), StatusCode::NOT_FOUND);

    // 3. Valid PATCH updates interval_secs and enabled, persisted across subsequent GET
    let patched = req_raw(
        &app,
        Method::PATCH,
        "/api/v1/jobs/rss_sync",
        Some(&cookie),
        Some(json!({ "enabled": false, "interval_secs": 1800 })),
    )
    .await;
    assert_eq!(patched.status(), StatusCode::OK);
    let patched_json = read_json(patched).await;
    assert_eq!(patched_json["enabled"], false);
    assert_eq!(patched_json["interval_secs"], 1800);
    assert!(patched_json["next_run_at"].is_null());

    // 4. Manual trigger (`POST /api/v1/jobs/housekeeping/run`) executes & records telemetry
    let run_res = req_raw(
        &app,
        Method::POST,
        "/api/v1/jobs/housekeeping/run",
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(run_res.status(), StatusCode::OK);
    let run_json = read_json(run_res).await;
    assert_eq!(run_json["job_key"], "housekeeping");
    assert_eq!(run_json["running"], false);
    assert_eq!(run_json["last_status"], "ok");
    assert!(run_json["last_finished_at"].as_str().is_some());
    assert!(run_json["last_duration_ms"].as_i64().is_some());
    assert!(
        run_json["last_summary"]
            .as_str()
            .unwrap()
            .contains("清理过期会话")
    );
    assert!(run_json["next_run_at"].as_str().is_some());
}

#[tokio::test]
async fn piggo_site_creation_and_sites_engine_migration_preserve_child_rows() {
    use sqlx::Row;
    use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
    use std::str::FromStr;

    let tmp = TempDir::new().unwrap();
    let cfg = test_config(&tmp);
    let db_path = cfg.db_path();
    std::fs::create_dir_all(db_path.parent().unwrap()).unwrap();

    // 1. Seed a legacy DB using only migrations 1 & 2, populated with a site + child rows.
    {
        let opts = SqliteConnectOptions::from_str(&format!("sqlite://{}", db_path.display()))
            .unwrap()
            .create_if_missing(true)
            .foreign_keys(true);
        let pool = SqlitePoolOptions::new().max_connections(1).connect_with(opts).await.unwrap();

        sqlx::query(
            "CREATE TABLE _sqlx_migrations (
                version BIGINT PRIMARY KEY,
                description TEXT NOT NULL,
                installed_on TIMESTAMP NOT NULL DEFAULT CURRENT_TIMESTAMP,
                success BOOLEAN NOT NULL,
                checksum BLOB NOT NULL,
                execution_time BIGINT NOT NULL
            )",
        )
        .execute(&pool)
        .await
        .unwrap();

        let m1 = include_str!("../migrations/20261205000001_initial_schema.sql");
        let m2 = include_str!("../migrations/20261207000001_drop_downloader_watch_dir_prefix.sql");
        let m3 = include_str!("../migrations/20261207000002_scheduled_jobs.sql");
        sqlx::raw_sql(m1).execute(&pool).await.unwrap();
        sqlx::raw_sql(m2).execute(&pool).await.unwrap();
        sqlx::raw_sql(m3).execute(&pool).await.unwrap();

        // Compute SHA-384 checksums matching sqlx::migrate! so migrations 1..3 are recorded as applied.
        use sha2::{Digest, Sha384};
        for (ver, desc, sql) in [
            (20261205000001_i64, "initial schema", m1),
            (20261207000001_i64, "drop downloader watch dir prefix", m2),
            (20261207000002_i64, "scheduled jobs", m3),
        ] {
            let checksum = Sha384::digest(sql.as_bytes()).to_vec();
            sqlx::query(
                "INSERT INTO _sqlx_migrations (version, description, success, checksum, execution_time) VALUES (?1, ?2, 1, ?3, 1)",
            )
            .bind(ver)
            .bind(desc)
            .bind(checksum)
            .execute(&pool)
            .await
            .unwrap();
        }

        sqlx::query(
            "INSERT INTO sites (id, code, name, engine, template_id, domain) VALUES (1, 'hdsky', 'HDSky', 'nexusphp', 'hdsky', 'https://hdsky.me')",
        )
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO site_stats_history (site_id, uploaded_bytes, downloaded_bytes, ratio, bonus) VALUES (1, 1000, 100, 10.0, 500.0)",
        )
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO rss_torrents (site_id, site_torrent_id, title, download_url) VALUES (1, '123', 'Test.Movie.2024', 'https://hdsky.me/download.php?id=123')",
        )
        .execute(&pool)
        .await
        .unwrap();

        // Confirm legacy CHECK constraint rejects `piggo` before migration
        let legacy_err = sqlx::query(
            "INSERT INTO sites (code, name, engine, template_id, domain) VALUES ('piggo', 'PigGo', 'piggo', 'piggo', 'https://api.piggo.me')",
        )
        .execute(&pool)
        .await;
        assert!(legacy_err.is_err());
        pool.close().await;
    }

    // 2. Boot AppState -> applies migration 20261207000003 automatically
    let state = AppState::initialize(cfg).await.unwrap();

    // Verify child rows were NOT cascade-deleted during table rebuild!
    let stats_count: i64 = sqlx::query("SELECT COUNT(1) AS c FROM site_stats_history WHERE site_id = 1")
        .fetch_one(state.db.pool())
        .await
        .unwrap()
        .get("c");
    let rss_count: i64 = sqlx::query("SELECT COUNT(1) AS c FROM rss_torrents WHERE site_id = 1")
        .fetch_one(state.db.pool())
        .await
        .unwrap()
        .get("c");
    assert_eq!(stats_count, 1);
    assert_eq!(rss_count, 1);

    // 3. Create PigGo site via HTTP API (engine auto-derived from template_id = "piggo")
    let app = build_router(state);
    let cookie = setup_admin_cookie(&app).await;
    let create_res = req_raw(
        &app,
        Method::POST,
        "/api/v1/sites",
        Some(&cookie),
        Some(json!({
            "code": "piggo",
            "name": "PigGo",
            "template_id": "piggo",
            "domain": "https://api.piggo.me",
            "api_key": "0123456789abcdef0123456789abcdef",
            "rate_limit_ms": 2500,
            "priority": 0,
            "allow_hr": false
        })),
    )
    .await;
    assert_eq!(create_res.status(), StatusCode::CREATED);
    let created = read_json(create_res).await;
    assert_eq!(created["code"], "piggo");
    assert_eq!(created["engine"], "piggo");
    assert_eq!(created["template_id"], "piggo");
    assert_eq!(created["has_api_key"], true);
}
