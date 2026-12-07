use std::sync::Arc;

use crate::domain::Indexer;
use crate::error::{AppError, AppResult};
use crate::http::HttpClients;
use crate::indexer::mteam::MTeamEngine;
use crate::indexer::nexusphp::NexusPhpEngine;
use crate::indexer::piggo::PiggoEngine;
use crate::indexer::rate_limit::SiteRateLimiter;
use crate::indexer::templates::TemplateStore;

/// Decrypted in-memory configuration required to build a site `Indexer`.
/// Intentionally does not derive `Serialize` so credentials cannot be leaked in API JSON.
#[derive(Debug, Clone)]
pub struct SiteConfig {
    pub id: i64,
    pub code: String,
    pub name: String,
    pub engine: String,
    pub template_id: Option<String>,
    pub domain: String,
    pub rss_url: Option<String>,
    pub cookie: Option<String>,
    pub api_key: Option<String>,
    pub passkey: Option<String>,
    pub use_proxy: bool,
    pub rate_limit_ms: u64,
    pub priority: i32,
    pub allow_hr: bool,
    pub enabled: bool,
}

/// Construct a concrete `Indexer` (`MTeamEngine` or `NexusPhpEngine`) for a configured site.
pub fn build_indexer(
    site: &SiteConfig,
    http_clients: Arc<HttpClients>,
    rate_limiter: Arc<SiteRateLimiter>,
    templates: &TemplateStore,
) -> AppResult<Arc<dyn Indexer>> {
    match site.engine.as_str() {
        "mteam" => Ok(Arc::new(MTeamEngine::new(
            site.clone(),
            http_clients,
            rate_limiter,
        ))),
        "piggo" => Ok(Arc::new(PiggoEngine::new(
            site.clone(),
            http_clients,
            rate_limiter,
        ))),
        "nexusphp" => {
            let tpl_id = site
                .template_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(site.code.as_str());
            let template = templates.get(tpl_id).ok_or_else(|| {
                AppError::BadRequest(format!(
                    "未找到 NexusPHP 站点模板 '{tpl_id}'，请检查 sites/*.toml 或执行热重载"
                ))
            })?;
            if !template.meta.engine.eq_ignore_ascii_case("nexusphp") || template.selectors.is_none()
            {
                return Err(AppError::BadRequest(format!(
                    "站点模板 '{tpl_id}' 属于 '{}' 引擎，不能用于 NexusPHP 站点",
                    template.meta.engine
                )));
            }
            Ok(Arc::new(NexusPhpEngine::new(
                site.clone(),
                template,
                http_clients,
                rate_limiter,
            )))
        }
        other => Err(AppError::BadRequest(format!(
            "不支持的站点引擎类型: '{other}'"
        ))),
    }
}

/// Build a `NexusPhpEngine` directly (e.g. for `usercp.php` passkey extraction during CookieCloud sync).
pub fn build_nexusphp_engine(
    site: &SiteConfig,
    http_clients: Arc<HttpClients>,
    rate_limiter: Arc<SiteRateLimiter>,
    templates: &TemplateStore,
) -> AppResult<NexusPhpEngine> {
    let tpl_id = site
        .template_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(site.code.as_str());
    let template = templates.get(tpl_id).ok_or_else(|| {
        AppError::BadRequest(format!("未找到 NexusPHP 站点模板 '{tpl_id}'"))
    })?;
    if !template.meta.engine.eq_ignore_ascii_case("nexusphp") || template.selectors.is_none() {
        return Err(AppError::BadRequest(format!(
            "站点模板 '{tpl_id}' 属于 '{}' 引擎，不能用于 NexusPHP 站点",
            template.meta.engine
        )));
    }
    Ok(NexusPhpEngine::new(
        site.clone(),
        template,
        http_clients,
        rate_limiter,
    ))
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    fn test_site(engine: &str, code: &str, template_id: Option<&str>) -> SiteConfig {
        SiteConfig {
            id: 1,
            code: code.to_string(),
            name: code.to_string(),
            engine: engine.to_string(),
            template_id: template_id.map(ToOwned::to_owned),
            domain: "https://example.pt".to_string(),
            rss_url: None,
            cookie: None,
            api_key: Some("key".to_string()),
            passkey: None,
            use_proxy: false,
            rate_limit_ms: 2500,
            priority: 0,
            allow_hr: false,
            enabled: true,
        }
    }

    #[test]
    fn build_indexer_constructs_mteam_and_nexusphp_and_rejects_unknown() {
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("sites");
        let store = TemplateStore::load(dir, PathBuf::from("/nonexistent/custom")).unwrap();
        let http = Arc::new(HttpClients::new(None).unwrap());
        let rl = Arc::new(SiteRateLimiter::new());

        let mteam = build_indexer(
            &test_site("mteam", "mteam", None),
            http.clone(),
            rl.clone(),
            &store,
        )
        .unwrap();
        assert_eq!(mteam.site_code(), "mteam");

        let piggo = build_indexer(
            &test_site("piggo", "piggo", Some("piggo")),
            http.clone(),
            rl.clone(),
            &store,
        )
        .unwrap();
        assert_eq!(piggo.site_code(), "piggo");

        let hdsky = build_indexer(
            &test_site("nexusphp", "hdsky", Some("hdsky")),
            http.clone(),
            rl.clone(),
            &store,
        )
        .unwrap();
        assert_eq!(hdsky.site_code(), "hdsky");

        assert!(
            build_indexer(
                &test_site("nexusphp", "unknown", Some("nonexistent")),
                http.clone(),
                rl.clone(),
                &store,
            )
            .is_err()
        );
        assert!(
            build_indexer(
                &test_site("nexusphp", "mteam", Some("mteam")),
                http.clone(),
                rl.clone(),
                &store,
            )
            .is_err()
        );
        assert!(build_indexer(&test_site("gazelle", "gpw", None), http, rl, &store).is_err());
    }
}
