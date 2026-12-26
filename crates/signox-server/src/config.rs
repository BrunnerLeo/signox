use std::{net::SocketAddr, path::PathBuf, str::FromStr};

/// Settings read from `SIGNOX_*` environment variables at start-up.
#[derive(Debug, Clone)]
pub struct Config {
    pub listen: SocketAddr,
    pub data_dir: PathBuf,
    pub web_dir: PathBuf,
    pub tls: Option<(PathBuf, PathBuf)>,
    /// Loopback-only plain HTTP port for the container health check. Used only
    /// when TLS is on, because then the main port needs a certificate check.
    pub health_port: u16,
    pub secure_cookies: bool,
    /// Take the client address from the last `X-Forwarded-For` entry.
    pub trust_proxy: bool,
    pub max_upload_bytes: u64,
    pub min_free_bytes: u64,
    /// Converts videos that the players cannot show, if present.
    pub ffmpeg: Option<PathBuf>,
}

fn var(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.trim().is_empty())
}

fn parsed<T: FromStr>(name: &str, default: T) -> Result<T, String> {
    match var(name) {
        None => Ok(default),
        Some(v) => v
            .trim()
            .parse()
            .map_err(|_| format!("{name} has an invalid value: {v}")),
    }
}

impl Config {
    pub fn from_env() -> Result<Self, String> {
        let tls = match (var("SIGNOX_TLS_CERT"), var("SIGNOX_TLS_KEY")) {
            (Some(cert), Some(key)) => Some((cert.into(), key.into())),
            (None, None) => None,
            _ => return Err("set both SIGNOX_TLS_CERT and SIGNOX_TLS_KEY, or neither".into()),
        };
        let mib = |n: u64| n.saturating_mul(1024 * 1024);
        Ok(Self {
            listen: parsed("SIGNOX_LISTEN", SocketAddr::from(([0, 0, 0, 0], 8080)))?,
            data_dir: var("SIGNOX_DATA_DIR").unwrap_or("data".into()).into(),
            web_dir: var("SIGNOX_WEB_DIR").unwrap_or("web/dist".into()).into(),
            secure_cookies: parsed("SIGNOX_SECURE_COOKIES", tls.is_some())?,
            tls,
            health_port: parsed("SIGNOX_HEALTH_PORT", 8081)?,
            trust_proxy: parsed("SIGNOX_TRUST_PROXY", false)?,
            max_upload_bytes: mib(parsed("SIGNOX_MAX_UPLOAD_MB", 4096)?),
            min_free_bytes: mib(parsed("SIGNOX_MIN_FREE_MB", 512)?),
            ffmpeg: match var("SIGNOX_FFMPEG") {
                None => crate::convert::find(),
                Some(off) if off.trim() == "off" => None,
                Some(path) => Some(path.trim().into()),
            },
        })
    }
}

/// The administrator to create on first start, if configured.
pub fn initial_admin() -> Result<Option<(String, String)>, String> {
    let password = match (
        var("SIGNOX_ADMIN_PASSWORD"),
        var("SIGNOX_ADMIN_PASSWORD_FILE"),
    ) {
        (Some(p), None) => p,
        (None, Some(file)) => std::fs::read_to_string(&file)
            .map_err(|e| format!("cannot read SIGNOX_ADMIN_PASSWORD_FILE {file}: {e}"))?
            .trim_end_matches(['\r', '\n'])
            .to_owned(),
        (None, None) => return Ok(None),
        _ => {
            return Err(
                "set only one of SIGNOX_ADMIN_PASSWORD and SIGNOX_ADMIN_PASSWORD_FILE".into(),
            );
        }
    };
    let username = var("SIGNOX_ADMIN_USERNAME").unwrap_or("admin".into());
    Ok(Some((username, password)))
}
