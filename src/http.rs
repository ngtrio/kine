use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result};
use arc_swap::ArcSwap;
use reqwest::Client;

const DEFAULT_USER_AGENT: &str = "Kine/0.1 (+self-hosted-pt-automation)";
const DEFAULT_TIMEOUT_SECS: u64 = 30;

/// Manages reusable direct and HTTP/SOCKS5-proxied `reqwest::Client` instances.
/// The proxied client can be atomically reloaded at runtime without restarting Kine.
pub struct HttpClients {
    direct: Client,
    proxy: ArcSwap<Option<Client>>,
    proxy_url: ArcSwap<Option<String>>,
}

impl HttpClients {
    pub fn new(initial_proxy_url: Option<String>) -> Result<Self> {
        let direct = build_client(None)?;
        let (proxy_client, stored_url) = match initial_proxy_url {
            Some(ref url) if !url.trim().is_empty() => {
                let c = build_client(Some(url.trim()))?;
                (Some(c), Some(url.trim().to_string()))
            }
            _ => (None, None),
        };

        Ok(Self {
            direct,
            proxy: ArcSwap::from_pointee(proxy_client),
            proxy_url: ArcSwap::from_pointee(stored_url),
        })
    }

    /// Return the direct or proxied `reqwest::Client`.
    /// Falls back to direct if `use_proxy` is true while no proxy URL is configured.
    pub fn client(&self, use_proxy: bool) -> Client {
        if use_proxy {
            if let Some(ref proxied) = **self.proxy.load() {
                return proxied.clone();
            }
            tracing::warn!(
                "use_proxy=true requested, but no proxy URL configured; falling back to direct client"
            );
        }
        self.direct.clone()
    }

    pub fn has_proxy(&self) -> bool {
        self.proxy.load().is_some()
    }

    pub fn current_proxy_url(&self) -> Option<String> {
        (**self.proxy_url.load()).clone()
    }

    /// Atomically replace the proxied client when proxy settings change.
    pub fn update_proxy(&self, new_proxy_url: Option<String>) -> Result<()> {
        match new_proxy_url {
            Some(ref url) if !url.trim().is_empty() => {
                let trimmed = url.trim();
                let new_client = build_client(Some(trimmed))?;
                self.proxy.store(Arc::new(Some(new_client)));
                self.proxy_url.store(Arc::new(Some(trimmed.to_string())));
                tracing::info!("Updated HTTP/SOCKS5 proxy client");
            }
            _ => {
                self.proxy.store(Arc::new(None));
                self.proxy_url.store(Arc::new(None));
                tracing::info!("Cleared HTTP/SOCKS5 proxy client");
            }
        }
        Ok(())
    }
}

fn build_client(proxy_url: Option<&str>) -> Result<Client> {
    let mut builder = Client::builder()
        .user_agent(DEFAULT_USER_AGENT)
        .timeout(Duration::from_secs(DEFAULT_TIMEOUT_SECS))
        .connect_timeout(Duration::from_secs(15))
        .gzip(true);

    if let Some(url) = proxy_url {
        let proxy =
            reqwest::Proxy::all(url).with_context(|| format!("invalid proxy URL: {url}"))?;
        builder = builder.proxy(proxy);
    } else {
        builder = builder.no_proxy();
    }

    builder.build().context("failed to build reqwest client")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn http_clients_validates_and_reloads_proxy() {
        let clients = HttpClients::new(None).unwrap();
        assert!(!clients.has_proxy());
        assert_eq!(clients.current_proxy_url(), None);

        // Valid HTTP proxy
        clients
            .update_proxy(Some("http://127.0.0.1:7890".to_string()))
            .unwrap();
        assert!(clients.has_proxy());
        assert_eq!(
            clients.current_proxy_url().as_deref(),
            Some("http://127.0.0.1:7890")
        );

        // Valid SOCKS5h proxy
        clients
            .update_proxy(Some("socks5h://127.0.0.1:1080".to_string()))
            .unwrap();
        assert!(clients.has_proxy());

        // Invalid proxy URL must be rejected without clobbering existing proxy
        assert!(clients.update_proxy(Some("://bad-url".to_string())).is_err());
        assert_eq!(
            clients.current_proxy_url().as_deref(),
            Some("socks5h://127.0.0.1:1080")
        );

        // Clearing proxy works
        clients.update_proxy(None).unwrap();
        assert!(!clients.has_proxy());
    }
}
