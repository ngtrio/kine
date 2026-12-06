use std::fmt;
use std::fs;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use rand::RngCore;
use rand::rngs::OsRng;
use serde::Deserialize;

const DEFAULT_LISTEN_ADDR: &str = "127.0.0.1:17620";
const DEFAULT_CONFIG_DIR: &str = "./config";
const DEFAULT_UI_DIR: &str = "./web/dist";
const DEFAULT_BUILTIN_SITES_DIR: &str = "./sites";
const DEFAULT_ADMIN_USER: &str = "admin";
const DEFAULT_CONFIG_FILENAME: &str = "kine.toml";

/// Structured startup configuration file schema (`kine.toml`).
#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct ConfigFile {
    server: ServerFileConfig,
    security: SecurityFileConfig,
    admin: AdminFileConfig,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct ServerFileConfig {
    listen_addr: Option<String>,
    config_dir: Option<String>,
    ui_dir: Option<String>,
    builtin_sites_dir: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct SecurityFileConfig {
    secret: Option<String>,
    cookie_secure: Option<bool>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct AdminFileConfig {
    username: Option<String>,
    password: Option<String>,
}

/// Result of loading `AppConfig`, including the resolved TOML config file path (if any).
#[derive(Debug, Clone)]
pub struct LoadedConfig {
    pub config: AppConfig,
    pub config_file: Option<PathBuf>,
}

/// Runtime configuration loaded from `kine.toml`, `KINE_*` environment variables, and built-in defaults.
/// Precedence: `KINE_*` env vars > `kine.toml` values > built-in defaults.
#[derive(Clone)]
pub struct AppConfig {
    pub listen_addr: SocketAddr,
    pub config_dir: PathBuf,
    pub ui_dir: PathBuf,
    pub builtin_sites_dir: PathBuf,
    pub master_secret: String,
    pub initial_admin_user: String,
    pub initial_admin_password: Option<String>,
    pub cookie_secure: bool,
}

impl fmt::Debug for AppConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AppConfig")
            .field("listen_addr", &self.listen_addr)
            .field("config_dir", &self.config_dir)
            .field("ui_dir", &self.ui_dir)
            .field("builtin_sites_dir", &self.builtin_sites_dir)
            .field("master_secret", &"[REDACTED]")
            .field("initial_admin_user", &self.initial_admin_user)
            .field(
                "initial_admin_password",
                &self.initial_admin_password.as_ref().map(|_| "[REDACTED]"),
            )
            .field("cookie_secure", &self.cookie_secure)
            .finish()
    }
}

impl AppConfig {
    /// Load configuration using auto-discovery / `KINE_CONFIG` plus `KINE_*` env overrides.
    pub fn from_env() -> Result<Self> {
        Self::load(None)
    }

    /// Load configuration with an optional explicit CLI config file path (`-c` / `--config`).
    pub fn load(cli_config_path: Option<PathBuf>) -> Result<Self> {
        Self::load_with_source(cli_config_path).map(|loaded| loaded.config)
    }

    /// Load configuration and return both the resolved `AppConfig` and the config file path used.
    pub fn load_with_source(cli_config_path: Option<PathBuf>) -> Result<LoadedConfig> {
        load_from_env_map(cli_config_path, Path::new("."), |key| std::env::var(key).ok())
    }

    pub fn db_path(&self) -> PathBuf {
        self.config_dir.join("kine.db")
    }

    pub fn custom_sites_dir(&self) -> PathBuf {
        self.config_dir.join("sites")
    }
}

fn load_from_env_map<F>(
    cli_config_path: Option<PathBuf>,
    cwd: &Path,
    get_env: F,
) -> Result<LoadedConfig>
where
    F: Fn(&str) -> Option<String>,
{
    let non_empty_env = |key: &str| -> Option<String> {
        get_env(key)
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
    };

    // 1. Resolve config file path according to precedence:
    //    (1) CLI --config/-c  (explicit: error if missing)
    //    (2) KINE_CONFIG env  (explicit: error if missing)
    //    (3) Auto-discover ./kine.toml, then {KINE_CONFIG_DIR or ./config}/kine.toml
    let (config_file, parsed_toml) = match cli_config_path {
        Some(path) => {
            if path.as_os_str().is_empty() {
                bail!("--config path cannot be empty");
            }
            let parsed = read_config_file(&path)?;
            (Some(path), parsed)
        }
        None => match non_empty_env("KINE_CONFIG") {
            Some(env_path) => {
                let path = PathBuf::from(env_path);
                let parsed = read_config_file(&path)?;
                (Some(path), parsed)
            }
            None => {
                let discovered =
                    discover_config_file(cwd, non_empty_env("KINE_CONFIG_DIR").as_deref());
                match discovered {
                    Some(path) => {
                        let parsed = read_config_file(&path)?;
                        (Some(path), parsed)
                    }
                    None => (None, ConfigFile::default()),
                }
            }
        },
    };

    // 2. Merge values with strict precedence: KINE_* env > kine.toml > built-in defaults
    let listen_raw = non_empty_env("KINE_LISTEN_ADDR")
        .or_else(|| non_empty_opt(&parsed_toml.server.listen_addr))
        .unwrap_or_else(|| DEFAULT_LISTEN_ADDR.to_string());
    let listen_addr: SocketAddr = listen_raw
        .parse()
        .with_context(|| format!("invalid listen_addr '{listen_raw}'"))?;

    let config_dir = PathBuf::from(
        non_empty_env("KINE_CONFIG_DIR")
            .or_else(|| non_empty_opt(&parsed_toml.server.config_dir))
            .unwrap_or_else(|| DEFAULT_CONFIG_DIR.to_string()),
    );

    let ui_dir = PathBuf::from(
        non_empty_env("KINE_UI_DIR")
            .or_else(|| non_empty_opt(&parsed_toml.server.ui_dir))
            .unwrap_or_else(|| DEFAULT_UI_DIR.to_string()),
    );

    let builtin_sites_dir = PathBuf::from(
        non_empty_env("KINE_BUILTIN_SITES_DIR")
            .or_else(|| non_empty_opt(&parsed_toml.server.builtin_sites_dir))
            .unwrap_or_else(|| DEFAULT_BUILTIN_SITES_DIR.to_string()),
    );

    fs::create_dir_all(&config_dir)
        .with_context(|| format!("failed to create config dir {}", config_dir.display()))?;

    let master_secret = match non_empty_env("KINE_SECRET")
        .or_else(|| non_empty_opt(&parsed_toml.security.secret))
    {
        Some(secret) => secret,
        None => load_or_generate_secret(&config_dir)?,
    };

    let initial_admin_user = non_empty_env("KINE_ADMIN_USER")
        .or_else(|| non_empty_opt(&parsed_toml.admin.username))
        .unwrap_or_else(|| DEFAULT_ADMIN_USER.to_string());

    let initial_admin_password = non_empty_env("KINE_ADMIN_PASSWORD")
        .or_else(|| non_empty_opt(&parsed_toml.admin.password));

    let cookie_secure = match non_empty_env("KINE_COOKIE_SECURE") {
        Some(raw) => parse_env_bool(&raw).with_context(|| {
            format!(
                "invalid KINE_COOKIE_SECURE value '{raw}' (expected true/false/1/0/yes/no)"
            )
        })?,
        None => parsed_toml.security.cookie_secure.unwrap_or(false),
    };

    Ok(LoadedConfig {
        config: AppConfig {
            listen_addr,
            config_dir,
            ui_dir,
            builtin_sites_dir,
            master_secret,
            initial_admin_user,
            initial_admin_password,
            cookie_secure,
        },
        config_file,
    })
}

fn discover_config_file(cwd: &Path, env_config_dir: Option<&str>) -> Option<PathBuf> {
    let cwd_candidate = cwd.join(DEFAULT_CONFIG_FILENAME);
    if cwd_candidate.is_file() {
        return Some(cwd_candidate);
    }

    let config_candidate = match env_config_dir {
        Some(dir) => PathBuf::from(dir).join(DEFAULT_CONFIG_FILENAME),
        None => cwd.join("config").join(DEFAULT_CONFIG_FILENAME),
    };
    if config_candidate.is_file() {
        return Some(config_candidate);
    }

    None
}

fn read_config_file(path: &Path) -> Result<ConfigFile> {
    if !path.exists() {
        bail!("config file not found: {}", path.display());
    }
    let content = fs::read_to_string(path)
        .with_context(|| format!("failed to read config file {}", path.display()))?;
    toml::from_str::<ConfigFile>(&content)
        .with_context(|| format!("failed to parse TOML config file {}", path.display()))
}

fn non_empty_opt(opt: &Option<String>) -> Option<String> {
    opt.as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn parse_env_bool(raw: &str) -> Result<bool> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "1" | "true" | "yes" => Ok(true),
        "0" | "false" | "no" => Ok(false),
        _ => bail!("unrecognized boolean string"),
    }
}

fn load_or_generate_secret(config_dir: &Path) -> Result<String> {
    let secret_path = config_dir.join(".secret");
    if secret_path.exists() {
        let content = fs::read_to_string(&secret_path)
            .with_context(|| format!("failed to read {}", secret_path.display()))?;
        let trimmed = content.trim();
        if !trimmed.is_empty() {
            return Ok(trimmed.to_string());
        }
    }

    let mut bytes = [0u8; 32];
    OsRng.fill_bytes(&mut bytes);
    let generated = hex::encode(bytes);

    fs::write(&secret_path, format!("{generated}\n"))
        .with_context(|| format!("failed to write {}", secret_path.display()))?;

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&secret_path, fs::Permissions::from_mode(0o600))
            .with_context(|| format!("failed to chmod 0600 {}", secret_path.display()))?;
    }

    tracing::info!(
        path = %secret_path.display(),
        "Generated new KINE master secret file"
    );

    Ok(generated)
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;

    fn env_from<'a>(pairs: &[(&'a str, &'a str)]) -> impl Fn(&str) -> Option<String> + 'a {
        let map: HashMap<&str, &str> = pairs.iter().copied().collect();
        move |key| map.get(key).map(|v| (*v).to_string())
    }

    #[test]
    fn loads_full_toml_file_via_explicit_cli_path() {
        let tmp = tempfile::tempdir().unwrap();
        let config_dir = tmp.path().join("custom-config");
        let cfg_path = tmp.path().join("kine.toml");

        fs::write(
            &cfg_path,
            format!(
                r#"
[server]
listen_addr = "127.0.0.1:9090"
config_dir = "{}"
ui_dir = "/opt/kine/ui"
builtin_sites_dir = "/opt/kine/sites"

[security]
secret = "toml-secret-value-0123456789"
cookie_secure = true

[admin]
username = "owner"
password = "toml-admin-password"
"#,
                config_dir.display()
            ),
        )
        .unwrap();

        let loaded = load_from_env_map(Some(cfg_path.clone()), tmp.path(), env_from(&[])).unwrap();
        assert_eq!(loaded.config_file.as_deref(), Some(cfg_path.as_path()));
        assert_eq!(loaded.config.listen_addr, "127.0.0.1:9090".parse().unwrap());
        assert_eq!(loaded.config.config_dir, config_dir);
        assert_eq!(loaded.config.ui_dir, PathBuf::from("/opt/kine/ui"));
        assert_eq!(
            loaded.config.builtin_sites_dir,
            PathBuf::from("/opt/kine/sites")
        );
        assert_eq!(loaded.config.master_secret, "toml-secret-value-0123456789");
        assert!(loaded.config.cookie_secure);
        assert_eq!(loaded.config.initial_admin_user, "owner");
        assert_eq!(
            loaded.config.initial_admin_password.as_deref(),
            Some("toml-admin-password")
        );

        // Debug representation must redact secrets
        let debug_str = format!("{:?}", loaded.config);
        assert!(!debug_str.contains("toml-secret-value-0123456789"));
        assert!(!debug_str.contains("toml-admin-password"));
    }

    #[test]
    fn loads_partial_toml_and_auto_generates_secret() {
        let tmp = tempfile::tempdir().unwrap();
        let config_dir = tmp.path().join("state");
        let cfg_path = tmp.path().join("partial.toml");

        fs::write(
            &cfg_path,
            format!(
                r#"
[server]
config_dir = "{}"
listen_addr = "127.0.0.1:8088"
"#,
                config_dir.display()
            ),
        )
        .unwrap();

        let loaded = load_from_env_map(Some(cfg_path), tmp.path(), env_from(&[])).unwrap();
        assert_eq!(loaded.config.listen_addr, "127.0.0.1:8088".parse().unwrap());
        assert_eq!(loaded.config.config_dir, config_dir);
        assert_eq!(loaded.config.ui_dir, PathBuf::from(DEFAULT_UI_DIR));
        assert_eq!(
            loaded.config.builtin_sites_dir,
            PathBuf::from(DEFAULT_BUILTIN_SITES_DIR)
        );
        assert_eq!(loaded.config.initial_admin_user, "admin");
        assert_eq!(loaded.config.initial_admin_password, None);
        assert!(!loaded.config.cookie_secure);
        assert_eq!(loaded.config.master_secret.len(), 64);
        assert!(config_dir.join(".secret").is_file());

        // Subsequent load reuses the persisted `.secret`
        let loaded2 = load_from_env_map(
            Some(tmp.path().join("partial.toml")),
            tmp.path(),
            env_from(&[]),
        )
        .unwrap();
        assert_eq!(loaded.config.master_secret, loaded2.config.master_secret);
    }

    #[test]
    fn env_vars_override_toml_values_including_bool_and_secrets() {
        let tmp = tempfile::tempdir().unwrap();
        let toml_config = tmp.path().join("toml-config");
        let env_config = tmp.path().join("env-config");
        let cfg_path = tmp.path().join("kine.toml");

        fs::write(
            &cfg_path,
            format!(
                r#"
[server]
listen_addr = "127.0.0.1:8081"
config_dir = "{}"
ui_dir = "/toml/ui"
builtin_sites_dir = "/toml/sites"

[security]
secret = "toml-secret"
cookie_secure = true

[admin]
username = "toml-user"
password = "toml-password"
"#,
                toml_config.display()
            ),
        )
        .unwrap();

        let env_config_str = env_config.to_string_lossy().to_string();
        let cfg_str = cfg_path.to_string_lossy().to_string();
        let loaded = load_from_env_map(
            None,
            tmp.path(),
            env_from(&[
                ("KINE_CONFIG", cfg_str.as_str()),
                ("KINE_LISTEN_ADDR", "0.0.0.0:18080"),
                ("KINE_CONFIG_DIR", env_config_str.as_str()),
                ("KINE_UI_DIR", "/env/ui"),
                ("KINE_BUILTIN_SITES_DIR", "/env/sites"),
                ("KINE_SECRET", "env-secret"),
                ("KINE_COOKIE_SECURE", "false"),
                ("KINE_ADMIN_USER", "env-admin"),
                ("KINE_ADMIN_PASSWORD", "env-pass"),
            ]),
        )
        .unwrap();

        assert_eq!(loaded.config_file.as_deref(), Some(cfg_path.as_path()));
        assert_eq!(loaded.config.listen_addr, "0.0.0.0:18080".parse().unwrap());
        assert_eq!(loaded.config.config_dir, env_config);
        assert_eq!(loaded.config.ui_dir, PathBuf::from("/env/ui"));
        assert_eq!(loaded.config.builtin_sites_dir, PathBuf::from("/env/sites"));
        assert_eq!(loaded.config.master_secret, "env-secret");
        assert!(!loaded.config.cookie_secure);
        assert_eq!(loaded.config.initial_admin_user, "env-admin");
        assert_eq!(
            loaded.config.initial_admin_password.as_deref(),
            Some("env-pass")
        );
    }

    #[test]
    fn auto_discovers_cwd_then_config_dir_kine_toml() {
        let tmp = tempfile::tempdir().unwrap();
        let config_dir = tmp.path().join("custom-config");
        fs::create_dir_all(&config_dir).unwrap();

        let dir_cfg = config_dir.join("kine.toml");
        fs::write(
            &dir_cfg,
            format!(
                "[server]\nlisten_addr = \"127.0.0.1:7001\"\nconfig_dir = \"{}\"\n",
                config_dir.display()
            ),
        )
        .unwrap();

        // Only {KINE_CONFIG_DIR}/kine.toml exists -> auto-discovered
        let config_dir_str = config_dir.to_string_lossy().to_string();
        let loaded = load_from_env_map(
            None,
            tmp.path(),
            env_from(&[("KINE_CONFIG_DIR", config_dir_str.as_str())]),
        )
        .unwrap();
        assert_eq!(loaded.config_file.as_deref(), Some(dir_cfg.as_path()));
        assert_eq!(loaded.config.listen_addr, "127.0.0.1:7001".parse().unwrap());

        // Add ./kine.toml -> takes precedence over {KINE_CONFIG_DIR}/kine.toml
        let cwd_cfg = tmp.path().join("kine.toml");
        fs::write(&cwd_cfg, "[server]\nlisten_addr = \"127.0.0.1:7002\"\n").unwrap();

        let loaded2 = load_from_env_map(
            None,
            tmp.path(),
            env_from(&[("KINE_CONFIG_DIR", config_dir_str.as_str())]),
        )
        .unwrap();
        assert_eq!(loaded2.config_file.as_deref(), Some(cwd_cfg.as_path()));
        assert_eq!(loaded2.config.listen_addr, "127.0.0.1:7002".parse().unwrap());
    }

    #[test]
    fn proceeds_cleanly_when_no_config_file_exists() {
        let tmp = tempfile::tempdir().unwrap();
        let config_dir = tmp.path().join("fresh-config");
        let config_dir_str = config_dir.to_string_lossy().to_string();

        let loaded = load_from_env_map(
            None,
            tmp.path(),
            env_from(&[("KINE_CONFIG_DIR", config_dir_str.as_str())]),
        )
        .unwrap();
        assert!(loaded.config_file.is_none());
        assert_eq!(
            loaded.config.listen_addr,
            "127.0.0.1:17620".parse().unwrap()
        );
        assert_eq!(loaded.config.config_dir, config_dir);
    }

    #[test]
    fn errors_on_missing_explicit_paths_invalid_toml_and_invalid_listen_addr() {
        let tmp = tempfile::tempdir().unwrap();
        let missing = tmp.path().join("does-not-exist.toml");

        // Explicit CLI path missing -> clear error
        let err = load_from_env_map(Some(missing.clone()), tmp.path(), env_from(&[])).unwrap_err();
        assert!(err.to_string().contains("config file not found"));

        // Explicit KINE_CONFIG missing -> clear error
        let missing_str = missing.to_string_lossy().to_string();
        let err = load_from_env_map(
            None,
            tmp.path(),
            env_from(&[("KINE_CONFIG", missing_str.as_str())]),
        )
        .unwrap_err();
        assert!(err.to_string().contains("config file not found"));

        // Invalid TOML syntax -> clear error
        let bad_toml = tmp.path().join("bad.toml");
        fs::write(&bad_toml, "[server\nlisten_addr = 123").unwrap();
        let err = load_from_env_map(Some(bad_toml), tmp.path(), env_from(&[])).unwrap_err();
        assert!(err.to_string().contains("failed to parse TOML config file"));

        // Unknown TOML key -> clear error
        let typo_toml = tmp.path().join("typo.toml");
        fs::write(&typo_toml, "[server]\nlisten_address = \"127.0.0.1:17620\"\n").unwrap();
        let err = load_from_env_map(Some(typo_toml), tmp.path(), env_from(&[])).unwrap_err();
        assert!(err.to_string().contains("failed to parse TOML config file"));

        // Invalid listen_addr -> clear error
        let bad_addr = tmp.path().join("bad_addr.toml");
        fs::write(&bad_addr, "[server]\nlisten_addr = \"not-a-socket-addr\"\n").unwrap();
        let err = load_from_env_map(Some(bad_addr), tmp.path(), env_from(&[])).unwrap_err();
        assert!(err.to_string().contains("invalid listen_addr"));
    }

    #[test]
    fn auto_discovers_default_config_subdir_kine_toml_and_validates_example_file() {
        let tmp = tempfile::tempdir().unwrap();
        let default_config = tmp.path().join("config");
        fs::create_dir_all(&default_config).unwrap();
        let dir_cfg = default_config.join("kine.toml");
        fs::write(
            &dir_cfg,
            format!(
                "[server]\nlisten_addr = \"127.0.0.1:17621\"\nconfig_dir = \"{}\"\n",
                default_config.display()
            ),
        )
        .unwrap();

        let loaded = load_from_env_map(None, tmp.path(), env_from(&[])).unwrap();
        assert_eq!(loaded.config_file.as_deref(), Some(dir_cfg.as_path()));
        assert_eq!(
            loaded.config.listen_addr,
            "127.0.0.1:17621".parse().unwrap()
        );

        // Verify shipped kine.toml.example parses cleanly and uses 127.0.0.1:17620
        let example_path = Path::new(env!("CARGO_MANIFEST_DIR")).join("kine.toml.example");
        let isolated_config = tmp.path().join("example-config");
        let isolated_str = isolated_config.to_string_lossy().to_string();
        let ex_loaded = load_from_env_map(
            Some(example_path),
            tmp.path(),
            env_from(&[("KINE_CONFIG_DIR", isolated_str.as_str())]),
        )
        .unwrap();
        assert_eq!(
            ex_loaded.config.listen_addr,
            "127.0.0.1:17620".parse().unwrap()
        );
        assert!(!ex_loaded.config.cookie_secure);
        assert_eq!(ex_loaded.config.initial_admin_user, "admin");
    }
}
