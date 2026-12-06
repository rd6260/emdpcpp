//! Where the daemon is: command line, then `~/.config/emdpcpp/config.toml`,
//! then (for a daemon on this machine) the daemon's own config.

use std::path::PathBuf;

use anyhow::{Context, Result, bail};
use serde::Deserialize;

pub struct Config {
    pub host: String,
    pub port: u16,
    pub token: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct FileConfig {
    host: Option<String>,
    port: Option<u16>,
    token: Option<String>,
}

const USAGE: &str = "\
emdpcpp: a terminal client for Echo Music Daemon

usage: emdpcpp [-h HOST] [-p PORT] [-t TOKEN]

  -h, --host   daemon host (default 127.0.0.1)
  -p, --port   daemon port (default 6681)
  -t, --token  auth_token, if the daemon has one

Defaults can be set in ~/.config/emdpcpp/config.toml:

  host = \"192.168.1.10\"
  port = 6681
  token = \"…\"

For a daemon on this machine, the port and token are read from
~/.config/echo-music-daemon/config.json when not given.
";

fn config_dir() -> Option<PathBuf> {
    std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
}

/// Port and token from the daemon's config, when it runs here.
fn daemon_config() -> Option<(Option<u16>, Option<String>)> {
    let path = config_dir()?.join("echo-music-daemon/config.json");
    let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()?;
    let port = v["bind"].as_str().and_then(|b| b.rsplit(':').next()).and_then(|p| p.parse().ok());
    let token = v["auth_token"].as_str().filter(|t| !t.is_empty()).map(str::to_string);
    Some((port, token))
}

pub fn load() -> Result<Config> {
    let (mut host, mut port, mut token) = (None, None, None);
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        let mut value = |name: &str| args.next().with_context(|| format!("{name} needs a value"));
        match a.as_str() {
            "-h" | "--host" => host = Some(value("--host")?),
            "-p" | "--port" => port = Some(value("--port")?.parse::<u16>().context("--port must be a number")?),
            "-t" | "--token" => token = Some(value("--token")?),
            "--help" => {
                print!("{USAGE}");
                std::process::exit(0);
            }
            other => bail!("unknown option {other}\n\n{USAGE}"),
        }
    }

    let file: FileConfig = match config_dir().map(|d| d.join("emdpcpp/config.toml")) {
        Some(path) if path.exists() => {
            let text = std::fs::read_to_string(&path).with_context(|| format!("reading {}", path.display()))?;
            toml::from_str(&text).with_context(|| format!("reading {}", path.display()))?
        }
        _ => FileConfig::default(),
    };
    let host = host.or(file.host).unwrap_or_else(|| "127.0.0.1".into());
    let mut port = port.or(file.port);
    let mut token = token.or(file.token);
    if matches!(host.as_str(), "127.0.0.1" | "localhost" | "::1")
        && let Some((p, t)) = daemon_config()
    {
        port = port.or(p);
        token = token.or(t);
    }
    Ok(Config { host, port: port.unwrap_or(6681), token })
}
