use std::path::PathBuf;

use anyhow::{Result, bail};
use tracing_subscriber::EnvFilter;

use kine::config::AppConfig;

#[derive(Debug, PartialEq, Eq)]
enum CliAction {
    Run { config_path: Option<PathBuf> },
    Help,
}

fn parse_cli_args<I>(args: I) -> Result<CliAction>
where
    I: IntoIterator<Item = String>,
{
    let mut iter = args.into_iter();
    let _bin = iter.next();
    let mut config_path: Option<PathBuf> = None;

    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "-h" | "--help" => return Ok(CliAction::Help),
            "-c" | "--config" => {
                let Some(val) = iter.next() else {
                    bail!("missing file path after '{arg}' (use --help for usage)");
                };
                if val.trim().is_empty() {
                    bail!("config path after '{arg}' cannot be empty");
                }
                config_path = Some(PathBuf::from(val));
            }
            _ if arg.starts_with("--config=") => {
                let val = &arg["--config=".len()..];
                if val.trim().is_empty() {
                    bail!("config path in '--config=' cannot be empty");
                }
                config_path = Some(PathBuf::from(val));
            }
            _ => {
                bail!("unrecognized argument '{arg}' (use --help for usage)");
            }
        }
    }

    Ok(CliAction::Run { config_path })
}

fn print_usage() {
    println!(
        "Kine {} — Lightweight self-hosted PT media automation server\n\n\
USAGE:\n    kine [OPTIONS]\n\n\
OPTIONS:\n    -c, --config <PATH>    Path to TOML startup config file (overrides KINE_CONFIG and auto-discovery)\n    -h, --help             Print help information\n\n\
CONFIG PRECEDENCE:\n    KINE_* env vars > kine.toml > built-in defaults (listen_addr: 127.0.0.1:17620)",
        env!("CARGO_PKG_VERSION")
    );
}

#[tokio::main]
async fn main() -> Result<()> {
    let config_path = match parse_cli_args(std::env::args())? {
        CliAction::Help => {
            print_usage();
            return Ok(());
        }
        CliAction::Run { config_path } => config_path,
    };

    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| EnvFilter::new("kine=info,tower_http=info")),
        )
        .init();

    let loaded = AppConfig::load_with_source(config_path)?;
    match loaded.config_file {
        Some(ref path) => {
            tracing::info!(
                path = %path.display(),
                listen_addr = %loaded.config.listen_addr,
                config_dir = %loaded.config.config_dir.display(),
                "Loaded Kine startup configuration from TOML file"
            );
        }
        None => {
            tracing::info!(
                listen_addr = %loaded.config.listen_addr,
                config_dir = %loaded.config.config_dir.display(),
                "No kine.toml found; using environment variables and built-in defaults"
            );
        }
    }

    kine::run(loaded.config).await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| (*s).to_string()).collect()
    }

    #[test]
    fn parses_config_flags_and_help() {
        assert_eq!(
            parse_cli_args(args(&["kine"])).unwrap(),
            CliAction::Run { config_path: None }
        );
        assert_eq!(
            parse_cli_args(args(&["kine", "-c", "/etc/kine/kine.toml"])).unwrap(),
            CliAction::Run {
                config_path: Some(PathBuf::from("/etc/kine/kine.toml"))
            }
        );
        assert_eq!(
            parse_cli_args(args(&["kine", "--config", "./kine.toml"])).unwrap(),
            CliAction::Run {
                config_path: Some(PathBuf::from("./kine.toml"))
            }
        );
        assert_eq!(
            parse_cli_args(args(&["kine", "--config=/data/kine.toml"])).unwrap(),
            CliAction::Run {
                config_path: Some(PathBuf::from("/data/kine.toml"))
            }
        );
        assert_eq!(parse_cli_args(args(&["kine", "-h"])).unwrap(), CliAction::Help);
        assert_eq!(parse_cli_args(args(&["kine", "--help"])).unwrap(), CliAction::Help);
    }

    #[test]
    fn rejects_invalid_cli_arguments() {
        assert!(parse_cli_args(args(&["kine", "-c"])).is_err());
        assert!(parse_cli_args(args(&["kine", "--config="])).is_err());
        assert!(parse_cli_args(args(&["kine", "--unknown"])).is_err());
    }
}
