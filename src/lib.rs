pub mod api;
pub mod auth;
pub mod config;
pub mod crypto;
pub mod db;
pub mod domain;
pub mod downloader;
pub mod error;
pub mod http;
pub mod indexer;
pub mod organizer;
pub mod parser;
pub mod scheduler;
pub mod selector;

use std::sync::Arc;

use anyhow::{Context, Result};

use crate::auth::bootstrap_admin_from_env;
use crate::config::AppConfig;
use crate::crypto::MasterCipher;
use crate::db::Database;
use crate::http::HttpClients;
use crate::indexer::rate_limit::SiteRateLimiter;
use crate::indexer::templates::TemplateStore;
use crate::scheduler::SchedulerManager;

#[derive(Clone)]
pub struct AppState {
    pub config: Arc<AppConfig>,
    pub db: Database,
    pub cipher: MasterCipher,
    pub http_clients: Arc<HttpClients>,
    pub rate_limiter: Arc<SiteRateLimiter>,
    pub templates: Arc<TemplateStore>,
    pub transmission_poll_lock: Arc<tokio::sync::Mutex<()>>,
    pub scheduler: Arc<SchedulerManager>,
}

impl AppState {
    pub async fn initialize(config: AppConfig) -> Result<Self> {
        let db = Database::connect(&config.db_path()).await?;
        let cipher = MasterCipher::from_secret(&config.master_secret);

        let initial_settings = db
            .load_settings(&cipher)
            .await
            .context("failed to load initial settings")?;
        let http_clients = match HttpClients::new(initial_settings.proxy_url.clone()) {
            Ok(clients) => clients,
            Err(err) => {
                tracing::warn!(
                    error = %err,
                    "Stored proxy URL is invalid; starting with direct HTTP client only"
                );
                HttpClients::new(None)?
            }
        };

        let templates = Arc::new(
            TemplateStore::load(config.builtin_sites_dir.clone(), config.custom_sites_dir())
                .context("failed to load NexusPHP TOML site templates")?,
        );

        let state = Self {
            config: Arc::new(config),
            db,
            cipher,
            http_clients: Arc::new(http_clients),
            rate_limiter: Arc::new(SiteRateLimiter::new()),
            templates,
            transmission_poll_lock: Arc::new(tokio::sync::Mutex::new(())),
            scheduler: Arc::new(SchedulerManager::new()),
        };

        bootstrap_admin_from_env(&state)
            .await
            .context("failed to bootstrap initial admin account")?;

        Ok(state)
    }
}

pub async fn run(config: AppConfig) -> Result<()> {
    let listen_addr = config.listen_addr;
    let state = AppState::initialize(config).await?;
    scheduler::spawn_background_tasks(state.clone());

    let router = api::build_router(state);
    let listener = tokio::net::TcpListener::bind(listen_addr)
        .await
        .with_context(|| format!("failed to bind {listen_addr}"))?;

    tracing::info!(addr = %listen_addr, "Kine server listening");

    axum::serve(listener, router)
        .with_graceful_shutdown(shutdown_signal())
        .await
        .context("server exited with error")?;

    Ok(())
}

async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };

    #[cfg(unix)]
    let terminate = async {
        use tokio::signal::unix::{SignalKind, signal};
        if let Ok(mut sigterm) = signal(SignalKind::terminate()) {
            sigterm.recv().await;
        }
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => {},
        _ = terminate => {},
    }
    tracing::info!("Shutdown signal received, stopping Kine gracefully");
}
