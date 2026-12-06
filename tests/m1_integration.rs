use std::net::SocketAddr;

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tempfile::TempDir;
use tower::ServiceExt;

use kine::AppState;
use kine::api::build_router;
use kine::config::AppConfig;

fn test_config(tmp: &TempDir, with_ui: bool) -> AppConfig {
    let config_dir = tmp.path().join("config");
    let ui_dir = tmp.path().join("ui");
    std::fs::create_dir_all(&config_dir).unwrap();
    if with_ui {
        std::fs::create_dir_all(&ui_dir).unwrap();
        std::fs::write(
            ui_dir.join("index.html"),
            "<!doctype html><html><body>KINE_SPA_SHELL</body></html>",
        )
        .unwrap();
    }

    AppConfig {
        listen_addr: "127.0.0.1:0".parse::<SocketAddr>().unwrap(),
        config_dir,
        ui_dir,
        builtin_sites_dir: tmp.path().join("sites"),
        master_secret: "integration-test-master-secret".to_string(),
        initial_admin_user: "admin".to_string(),
        initial_admin_password: None,
        cookie_secure: false,
    }
}

async fn read_json(res: axum::response::Response) -> Value {
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    serde_json::from_slice(&bytes).unwrap()
}

#[tokio::test]
async fn m1_end_to_end_setup_auth_encrypted_settings_and_spa_fallback() {
    let tmp = TempDir::new().unwrap();
    let state = AppState::initialize(test_config(&tmp, true)).await.unwrap();
    let app = build_router(state.clone());

    // 1. Health endpoint is public
    let res = app
        .clone()
        .oneshot(Request::get("/api/v1/health").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let health = read_json(res).await;
    assert_eq!(health["status"], "ok");
    assert_eq!(health["proxy_configured"], false);

    // 2. Uninitialized status & protected endpoint returns 401
    let res = app
        .clone()
        .oneshot(
            Request::get("/api/v1/auth/status")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let status_json = read_json(res).await;
    assert_eq!(status_json["initialized"], false);
    assert_eq!(status_json["authenticated"], false);

    let res = app
        .clone()
        .oneshot(
            Request::get("/api/v1/settings")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);

    // 3. Setup initial admin account via API
    let res = app
        .clone()
        .oneshot(
            Request::post("/api/v1/auth/setup")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    json!({ "username": "owner", "password": "strong-password-123" }).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::CREATED);
    let set_cookie = res
        .headers()
        .get(header::SET_COOKIE)
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();
    let cookie_pair = set_cookie.split(';').next().unwrap().to_string();
    assert!(cookie_pair.starts_with("kine_session="));

    // Second setup attempt must fail with 409 Conflict
    let res = app
        .clone()
        .oneshot(
            Request::post("/api/v1/auth/setup")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    json!({ "username": "other", "password": "strong-password-123" }).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::CONFLICT);

    // 4. Save settings with secrets & proxy URL, verify hot reload + at-rest encryption
    let res = app
        .clone()
        .oneshot(
            Request::put("/api/v1/settings")
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::COOKIE, &cookie_pair)
                .body(Body::from(
                    json!({
                        "proxy_url": "socks5h://127.0.0.1:1080",
                        "tmdb_use_proxy": true,
                        "tmdb_api_key": "tmdb-secret-key-xyz",
                        "emby_url": "http://192.168.1.10:8096",
                        "emby_api_key": "emby-secret-key-abc",
                        "cookiecloud_password": "cc-secret-password"
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let saved = read_json(res).await;
    assert_eq!(saved["proxy_url"], "socks5h://127.0.0.1:1080");
    assert_eq!(saved["has_tmdb_api_key"], true);
    assert_eq!(saved["has_emby_api_key"], true);
    assert_eq!(saved["has_cookiecloud_password"], true);
    assert!(state.http_clients.has_proxy());

    // Confirm secrets are encrypted (v1:...) in raw SQLite table
    let raw_tmdb: String =
        sqlx::query_scalar("SELECT value_json FROM app_settings WHERE key = 'tmdb_api_key'")
            .fetch_one(state.db.pool())
            .await
            .unwrap();
    assert!(raw_tmdb.starts_with("v1:"));
    assert!(!raw_tmdb.contains("tmdb-secret-key-xyz"));
    assert_eq!(
        state.cipher.decrypt_str(&raw_tmdb).unwrap(),
        "tmdb-secret-key-xyz"
    );

    // Invalid proxy URL returns 400 Bad Request
    let res = app
        .clone()
        .oneshot(
            Request::put("/api/v1/settings")
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::COOKIE, &cookie_pair)
                .body(Body::from(json!({ "proxy_url": "://invalid" }).to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::BAD_REQUEST);

    // 5. Dashboard & events work when authenticated
    let res = app
        .clone()
        .oneshot(
            Request::get("/api/v1/dashboard")
                .header(header::COOKIE, &cookie_pair)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let dash = read_json(res).await;
    assert_eq!(dash["counts"]["scoring_profiles"], 2);
    assert_eq!(dash["proxy_configured"], true);
    assert!(dash["recent_events"].as_array().unwrap().len() >= 2);

    // 6. ServeDir SPA fallback returns index.html for client-side routes, while unknown API returns 404 JSON
    let res = app
        .clone()
        .oneshot(Request::get("/settings").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let html = String::from_utf8(res.into_body().collect().await.unwrap().to_bytes().to_vec())
        .unwrap();
    assert!(html.contains("KINE_SPA_SHELL"));

    let res = app
        .clone()
        .oneshot(
            Request::get("/api/v1/nonexistent")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::NOT_FOUND);

    // 7. Logout invalidates session
    let res = app
        .clone()
        .oneshot(
            Request::post("/api/v1/auth/logout")
                .header(header::COOKIE, &cookie_pair)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);

    let res = app
        .clone()
        .oneshot(
            Request::get("/api/v1/auth/me")
                .header(header::COOKIE, &cookie_pair)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
}
