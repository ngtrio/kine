use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use arc_swap::ArcSwap;
use serde::{Deserialize, Serialize};

use crate::error::{AppError, AppResult};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SiteTemplate {
    pub meta: TemplateMeta,
    #[serde(default)]
    pub search: TemplateSearch,
    #[serde(default)]
    pub categories: TemplateCategories,
    #[serde(default)]
    pub selectors: Option<TemplateSelectors>,
    #[serde(default)]
    pub promo: TemplatePromo,
    #[serde(default)]
    pub rss: TemplateRss,
    #[serde(default)]
    pub user_stats: TemplateUserStats,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TemplateMeta {
    pub id: String,
    pub name: String,
    #[serde(default = "default_engine")]
    pub engine: String,
    pub default_domain: String,
}

fn default_engine() -> String {
    "nexusphp".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TemplateSearch {
    #[serde(default = "default_search_path")]
    pub path: String,
    #[serde(default = "default_keyword_param")]
    pub keyword_param: String,
    #[serde(default = "default_area_param")]
    pub area_param: String,
    #[serde(default = "default_imdb_area")]
    pub imdb_area: String,
    #[serde(default = "default_title_area")]
    pub title_area: String,
    #[serde(default = "default_include_dead_param")]
    pub include_dead_param: String,
    #[serde(default = "default_include_dead_value")]
    pub include_dead_value: String,
    #[serde(default = "default_category_prefix")]
    pub category_prefix: String,
    /// Optional prefix replacement for IMDb ID searches (e.g. `"imdb"` converts `tt1234567` to `imdb1234567`).
    #[serde(default)]
    pub imdb_prefix: Option<String>,
    /// Optional static query parameters always appended to search URLs (e.g. `{ c = "M" }` for TTG).
    #[serde(default)]
    pub extra_params: BTreeMap<String, String>,
}

impl Default for TemplateSearch {
    fn default() -> Self {
        Self {
            path: default_search_path(),
            keyword_param: default_keyword_param(),
            area_param: default_area_param(),
            imdb_area: default_imdb_area(),
            title_area: default_title_area(),
            include_dead_param: default_include_dead_param(),
            include_dead_value: default_include_dead_value(),
            category_prefix: default_category_prefix(),
            imdb_prefix: None,
            extra_params: BTreeMap::new(),
        }
    }
}

fn default_search_path() -> String {
    "torrents.php".to_string()
}
fn default_keyword_param() -> String {
    "search".to_string()
}
fn default_area_param() -> String {
    "search_area".to_string()
}
fn default_imdb_area() -> String {
    "4".to_string()
}
fn default_title_area() -> String {
    "0".to_string()
}
fn default_include_dead_param() -> String {
    "incldead".to_string()
}
fn default_include_dead_value() -> String {
    "0".to_string()
}
fn default_category_prefix() -> String {
    "cat".to_string()
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TemplateCategories {
    #[serde(default)]
    pub movie: Vec<String>,
    #[serde(default)]
    pub tv: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TemplateSelectors {
    pub row: String,
    pub title: String,
    #[serde(default)]
    pub subtitle: Option<String>,
    pub details_link: String,
    #[serde(default)]
    pub download_link: Option<String>,
    #[serde(default)]
    pub imdb_link: Option<String>,
    pub size: String,
    pub seeders: String,
    pub leechers: String,
    #[serde(default)]
    pub pubdate: Option<String>,
    /// When true (e.g. KeepFRDS), swap `title` and `subtitle` if `title` holds the Chinese display name
    /// and `subtitle` holds the English scene/P2P release name.
    #[serde(default)]
    pub swap_cjk_title: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TemplatePromo {
    #[serde(default)]
    pub free: Option<String>,
    #[serde(default)]
    pub two_x_free: Option<String>,
    #[serde(default)]
    pub half: Option<String>,
    #[serde(default)]
    pub two_x: Option<String>,
    #[serde(default)]
    pub hr: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TemplateRss {
    #[serde(default = "default_rss_path")]
    pub path: String,
    #[serde(default = "default_rss_query")]
    pub default_query: String,
}

impl Default for TemplateRss {
    fn default() -> Self {
        Self {
            path: default_rss_path(),
            default_query: default_rss_query(),
        }
    }
}

fn default_rss_path() -> String {
    "torrentrss.php".to_string()
}
fn default_rss_query() -> String {
    "rows=50&islink=1".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TemplateUserStats {
    #[serde(default = "default_usercp_path")]
    pub usercp_path: String,
    #[serde(default = "default_passkey_regex")]
    pub passkey_regex: String,
    #[serde(default = "default_userdetails_path")]
    pub userdetails_path: String,
    /// Additional site-specific bonus point labels (e.g. `["爆米花"]`, `["茉莉"]`, `["猫粮"]`).
    #[serde(default)]
    pub bonus_labels: Vec<String>,
    /// Optional CSS selectors for sites with icon-only or custom userbars.
    #[serde(default)]
    pub uploaded_selector: Option<String>,
    #[serde(default)]
    pub downloaded_selector: Option<String>,
    #[serde(default)]
    pub ratio_selector: Option<String>,
    #[serde(default)]
    pub bonus_selector: Option<String>,
    #[serde(default)]
    pub seeding_selector: Option<String>,
    #[serde(default)]
    pub seeding_bytes_selector: Option<String>,
    #[serde(default)]
    pub hr_selector: Option<String>,
}

impl Default for TemplateUserStats {
    fn default() -> Self {
        Self {
            usercp_path: default_usercp_path(),
            passkey_regex: default_passkey_regex(),
            userdetails_path: default_userdetails_path(),
            bonus_labels: Vec::new(),
            uploaded_selector: None,
            downloaded_selector: None,
            ratio_selector: None,
            bonus_selector: None,
            seeding_selector: None,
            seeding_bytes_selector: None,
            hr_selector: None,
        }
    }
}

fn default_usercp_path() -> String {
    "usercp.php".to_string()
}
fn default_passkey_regex() -> String {
    "passkey=([a-fA-F0-9]{32})".to_string()
}
fn default_userdetails_path() -> String {
    "userdetails.php".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TemplateSummary {
    pub id: String,
    pub name: String,
    pub engine: String,
    pub default_domain: String,
    pub source: String,
}

#[derive(Debug, Clone)]
struct LoadedTemplate {
    template: SiteTemplate,
    source: &'static str,
}

/// Hot-reloading store of built-in (`sites/*.toml`) and custom (`/data/sites/*.toml`) templates.
/// Custom templates override built-in templates when they share the same `meta.id`.
pub struct TemplateStore {
    builtin_dir: PathBuf,
    custom_dir: PathBuf,
    templates: ArcSwap<HashMap<String, LoadedTemplate>>,
}

impl TemplateStore {
    pub fn load(builtin_dir: PathBuf, custom_dir: PathBuf) -> AppResult<Self> {
        let map = load_from_dirs(&builtin_dir, &custom_dir)?;
        tracing::info!(
            count = map.len(),
            builtin_dir = %builtin_dir.display(),
            custom_dir = %custom_dir.display(),
            "Loaded site TOML templates"
        );
        Ok(Self {
            builtin_dir,
            custom_dir,
            templates: ArcSwap::from_pointee(map),
        })
    }

    pub fn reload(&self) -> AppResult<usize> {
        let map = load_from_dirs(&self.builtin_dir, &self.custom_dir)?;
        let count = map.len();
        self.templates.store(Arc::new(map));
        tracing::info!(count, "Hot-reloaded site TOML templates");
        Ok(count)
    }

    pub fn get(&self, id: &str) -> Option<SiteTemplate> {
        self.templates
            .load()
            .get(id)
            .map(|entry| entry.template.clone())
    }

    pub fn list_summaries(&self) -> Vec<TemplateSummary> {
        let guard = self.templates.load();
        let mut items: Vec<TemplateSummary> = guard
            .values()
            .map(|entry| TemplateSummary {
                id: entry.template.meta.id.clone(),
                name: entry.template.meta.name.clone(),
                engine: entry.template.meta.engine.clone(),
                default_domain: entry.template.meta.default_domain.clone(),
                source: entry.source.to_string(),
            })
            .collect();
        items.sort_by(|a, b| a.id.cmp(&b.id));
        items
    }

    pub fn len(&self) -> usize {
        self.templates.load().len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

fn load_from_dirs(
    builtin_dir: &Path,
    custom_dir: &Path,
) -> AppResult<HashMap<String, LoadedTemplate>> {
    let mut map = HashMap::new();
    load_dir_into(builtin_dir, "builtin", &mut map)?;
    load_dir_into(custom_dir, "custom", &mut map)?;
    Ok(map)
}

fn load_dir_into(
    dir: &Path,
    source: &'static str,
    target: &mut HashMap<String, LoadedTemplate>,
) -> AppResult<()> {
    if !dir.exists() {
        tracing::debug!(dir = %dir.display(), source, "Template directory does not exist; skipping");
        return Ok(());
    }

    let mut files: Vec<PathBuf> = fs::read_dir(dir)
        .map_err(|e| AppError::Internal(anyhow::anyhow!("failed to read {}: {e}", dir.display())))?
        .filter_map(|entry| entry.ok().map(|e| e.path()))
        .filter(|path| {
            path.is_file()
                && path
                    .extension()
                    .and_then(|ext| ext.to_str())
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("toml"))
        })
        .collect();
    files.sort();

    for path in files {
        let raw = fs::read_to_string(&path).map_err(|e| {
            AppError::Internal(anyhow::anyhow!("failed to read {}: {e}", path.display()))
        })?;
        let template: SiteTemplate = toml::from_str(&raw).map_err(|e| {
            AppError::BadRequest(format!("invalid site template {}: {e}", path.display()))
        })?;
        validate_template(&template, &path)?;
        let id = template.meta.id.trim().to_string();
        target.insert(id, LoadedTemplate { template, source });
    }

    Ok(())
}

fn validate_template(template: &SiteTemplate, path: &Path) -> AppResult<()> {
    if template.meta.id.trim().is_empty() {
        return Err(AppError::BadRequest(format!(
            "template {} has empty meta.id",
            path.display()
        )));
    }
    if template.meta.name.trim().is_empty() {
        return Err(AppError::BadRequest(format!(
            "template {} has empty meta.name",
            path.display()
        )));
    }

    let engine = template.meta.engine.trim().to_ascii_lowercase();
    match engine.as_str() {
        "nexusphp" | "mteam" | "piggo" => {}
        other => {
            return Err(AppError::BadRequest(format!(
                "template {} has unsupported meta.engine '{other}'",
                path.display()
            )));
        }
    }

    let mut selectors: Vec<(&str, Option<&str>)> = vec![
        ("promo.free", template.promo.free.as_deref()),
        ("promo.two_x_free", template.promo.two_x_free.as_deref()),
        ("promo.half", template.promo.half.as_deref()),
        ("promo.two_x", template.promo.two_x.as_deref()),
        ("promo.hr", template.promo.hr.as_deref()),
        (
            "user_stats.uploaded_selector",
            template.user_stats.uploaded_selector.as_deref(),
        ),
        (
            "user_stats.downloaded_selector",
            template.user_stats.downloaded_selector.as_deref(),
        ),
        (
            "user_stats.ratio_selector",
            template.user_stats.ratio_selector.as_deref(),
        ),
        (
            "user_stats.bonus_selector",
            template.user_stats.bonus_selector.as_deref(),
        ),
        (
            "user_stats.seeding_selector",
            template.user_stats.seeding_selector.as_deref(),
        ),
        (
            "user_stats.seeding_bytes_selector",
            template.user_stats.seeding_bytes_selector.as_deref(),
        ),
        (
            "user_stats.hr_selector",
            template.user_stats.hr_selector.as_deref(),
        ),
    ];

    if engine == "nexusphp" {
        let Some(ref sel) = template.selectors else {
            return Err(AppError::BadRequest(format!(
                "template {} (engine = nexusphp) is missing required [selectors] section",
                path.display()
            )));
        };
        selectors.extend([
            ("row", Some(sel.row.as_str())),
            ("title", Some(sel.title.as_str())),
            ("subtitle", sel.subtitle.as_deref()),
            ("details_link", Some(sel.details_link.as_str())),
            ("download_link", sel.download_link.as_deref()),
            ("imdb_link", sel.imdb_link.as_deref()),
            ("size", Some(sel.size.as_str())),
            ("seeders", Some(sel.seeders.as_str())),
            ("leechers", Some(sel.leechers.as_str())),
            ("pubdate", sel.pubdate.as_deref()),
        ]);
    } else if let Some(ref sel) = template.selectors {
        selectors.extend([
            ("row", Some(sel.row.as_str())),
            ("title", Some(sel.title.as_str())),
            ("subtitle", sel.subtitle.as_deref()),
            ("details_link", Some(sel.details_link.as_str())),
            ("download_link", sel.download_link.as_deref()),
            ("imdb_link", sel.imdb_link.as_deref()),
            ("size", Some(sel.size.as_str())),
            ("seeders", Some(sel.seeders.as_str())),
            ("leechers", Some(sel.leechers.as_str())),
            ("pubdate", sel.pubdate.as_deref()),
        ]);
    }

    for (field, sel_opt) in selectors {
        if let Some(sel) = sel_opt
            && !sel.trim().is_empty()
            && scraper::Selector::parse(sel).is_err()
        {
            return Err(AppError::BadRequest(format!(
                "template {} has invalid CSS selector for {field}: {sel}",
                path.display()
            )));
        }
    }

    if !template.user_stats.passkey_regex.trim().is_empty()
        && regex::Regex::new(&template.user_stats.passkey_regex).is_err()
    {
        return Err(AppError::BadRequest(format!(
            "template {} has invalid passkey_regex",
            path.display()
        )));
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn loads_all_builtin_templates_with_valid_selectors() {
        let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let builtin_dir = manifest_dir.join("sites");
        let tmp = TempDir::new().unwrap();
        let custom_dir = tmp.path().join("custom");

        let store = TemplateStore::load(builtin_dir, custom_dir).unwrap();
        assert_eq!(store.len(), 12);

        let expected = [
            "audiences",
            "chdbits",
            "frds",
            "hdchina",
            "hdhome",
            "hdsky",
            "mteam",
            "ourbits",
            "piggo",
            "pterclub",
            "springsunday",
            "ttg",
        ];
        let summaries = store.list_summaries();
        let ids: Vec<&str> = summaries.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids, expected);
        assert!(summaries.iter().all(|s| s.source == "builtin"));
        assert!(
            summaries
                .iter()
                .all(|s| !s.name.contains(['(', ')', '（', '）'])),
            "built-in template display names should not include parenthesized aliases"
        );
        assert!(summaries.iter().all(|s| match s.id.as_str() {
            "mteam" => s.engine == "mteam",
            "piggo" => s.engine == "piggo",
            _ => s.engine == "nexusphp",
        }));

        let mteam = store.get("mteam").unwrap();
        assert_eq!(mteam.meta.name, "M-Team");
        assert_eq!(mteam.meta.engine, "mteam");
        assert_eq!(mteam.meta.default_domain, "https://api.m-team.cc");
        assert!(mteam.selectors.is_none());

        let piggo = store.get("piggo").unwrap();
        assert_eq!(piggo.meta.name, "PigGo");
        assert_eq!(piggo.meta.engine, "piggo");
        assert_eq!(piggo.meta.default_domain, "https://api.piggo.me");
        assert!(piggo.selectors.is_none());

        let frds = store.get("frds").unwrap();
        assert_eq!(frds.meta.name, "KeepFRDS");
        assert_eq!(frds.meta.default_domain, "https://pt.keepfrds.com");
        assert!(frds.selectors.as_ref().unwrap().swap_cjk_title);

        let ttg = store.get("ttg").unwrap();
        assert_eq!(ttg.meta.name, "ToTheGlory");
        assert_eq!(ttg.meta.default_domain, "https://totheglory.im");
        assert_eq!(ttg.search.path, "browse.php");
        assert_eq!(ttg.search.imdb_prefix.as_deref(), Some("imdb"));
        assert_eq!(ttg.search.extra_params.get("c").map(String::as_str), Some("M"));

        let hdsky = store.get("hdsky").unwrap();
        assert_eq!(hdsky.meta.default_domain, "https://hdsky.me");
        assert_eq!(hdsky.search.imdb_area, "4");
        assert!(hdsky.selectors.is_some());
    }

    #[test]
    fn custom_directory_overrides_builtin_and_hot_reloads() {
        let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let builtin_dir = manifest_dir.join("sites");
        let tmp = TempDir::new().unwrap();
        let custom_dir = tmp.path().join("custom");
        fs::create_dir_all(&custom_dir).unwrap();

        let override_toml = r#"
[meta]
id = "hdsky"
name = "HDSky Mirror"
engine = "nexusphp"
default_domain = "https://mirror.hdsky.me"

[selectors]
row = "table.torrents > tbody > tr:not(:first-child)"
title = "a[href*='details.php']"
details_link = "a[href*='details.php']"
size = "td:nth-child(5)"
seeders = "td:nth-child(6)"
leechers = "td:nth-child(7)"
"#;
        fs::write(custom_dir.join("hdsky_override.toml"), override_toml).unwrap();

        let store = TemplateStore::load(builtin_dir, custom_dir.clone()).unwrap();
        assert_eq!(store.len(), 12);

        let hdsky = store.get("hdsky").unwrap();
        assert_eq!(hdsky.meta.name, "HDSky Mirror");
        assert_eq!(hdsky.meta.default_domain, "https://mirror.hdsky.me");

        let hdsky_summary = store
            .list_summaries()
            .into_iter()
            .find(|s| s.id == "hdsky")
            .unwrap();
        assert_eq!(hdsky_summary.source, "custom");

        // Add a brand new custom template and hot-reload
        let new_site_toml = r#"
[meta]
id = "mycustompt"
name = "MyCustomPT"
engine = "nexusphp"
default_domain = "https://mycustom.pt"

[selectors]
row = "table.torrents tr"
title = "a[href*='details.php']"
details_link = "a[href*='details.php']"
size = "td:nth-child(5)"
seeders = "td:nth-child(6)"
leechers = "td:nth-child(7)"
"#;
        fs::write(custom_dir.join("mycustompt.toml"), new_site_toml).unwrap();

        let count = store.reload().unwrap();
        assert_eq!(count, 13);
        assert!(store.get("mycustompt").is_some());
    }
}
