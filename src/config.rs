use std::env;
use std::path::PathBuf;
use std::str::FromStr;
use std::time::Duration;

use reqwest::Url;
use tracing::Level;

use crate::net;

/// A cobalt instance we may ask to resolve links.
pub struct Endpoint {
    pub base: Url,
    /// Full `Authorization` header value, e.g. `Api-Key <uuid>`.
    pub auth: Option<String>,
}

impl Endpoint {
    /// The instance's host, for logs.
    #[must_use]
    pub fn name(&self) -> &str {
        self.base.host_str().unwrap_or("?")
    }
}

/// Settings, read from the environment at start.
// No `Debug`: this holds the bot token and API keys.
pub struct Config {
    pub bot_token: String,
    pub api_id: i32,
    pub api_hash: String,
    pub db_path: PathBuf,
    /// Tried in order; the first one is our own instance.
    pub endpoints: Vec<Endpoint>,
    /// Where the list of proxies for Instagram is read from, if there is one.
    pub proxy_list: Option<Url>,
    pub cobalt_timeout: Duration,
    pub resolve_timeout: Duration,
    pub post_ttl: Duration,
    pub max_jobs: usize,
    pub budget_bytes: u64,
    pub max_item_bytes: u64,
    pub log_level: Level,
}

impl Config {
    /// The error names the variable that is missing or wrong.
    pub fn from_env() -> Result<Self, String> {
        let mut endpoints = vec![endpoint(
            &required("COBALT_BASE_URL")?,
            var("COBALT_AUTHORIZATION"),
        )?];
        // extra instances: `url` or `url|Api-Key <uuid>`, comma separated
        let extra = var("COBALT_EXTRA_ENDPOINTS").unwrap_or_default();
        for entry in extra.split(',') {
            let (url, auth) = entry.split_once('|').unwrap_or((entry, ""));
            if !url.trim().is_empty() {
                endpoints.push(endpoint(
                    url.trim(),
                    Some(auth.trim().to_owned()).filter(|a| !a.is_empty()),
                )?);
            }
        }

        Ok(Self {
            bot_token: required("BOT_TOKEN")?,
            api_id: required("TG_API_ID")?
                .parse()
                .map_err(|_| "TG_API_ID must be a number")?,
            api_hash: required("TG_API_HASH")?,
            db_path: var("DB_PATH")
                .unwrap_or_else(|| "data/spiw.sqlite".into())
                .into(),
            endpoints,
            proxy_list: var("PROXY_LIST_URL")
                .map(|url| proxy_list(&url))
                .transpose()?,
            cobalt_timeout: Duration::from_millis(positive("COBALT_REQUEST_TIMEOUT_MS", 8000)?),
            resolve_timeout: Duration::from_millis(positive("INLINE_RESOLVE_TIMEOUT_MS", 5000)?),
            post_ttl: Duration::from_secs(positive("REHYDRATE_TTL_SECONDS", 432_000)?),
            max_jobs: positive("MAX_CONCURRENT_JOBS", 32)?,
            budget_bytes: positive("MEDIA_BUFFER_BUDGET_BYTES", 2 << 30)?,
            max_item_bytes: positive("MAX_MEDIA_ITEM_BYTES", 2 << 30)?,
            log_level: parsed("LOG_LEVEL", Level::INFO)?,
        })
    }
}

fn var(name: &str) -> Option<String> {
    env::var(name)
        .ok()
        .map(|v| v.trim().to_owned())
        .filter(|v| !v.is_empty())
}

fn required(name: &str) -> Result<String, String> {
    var(name).ok_or_else(|| format!("{name} is not set"))
}

fn parsed<T: FromStr>(name: &str, default: T) -> Result<T, String> {
    var(name).map_or(Ok(default), |v| {
        v.parse()
            .map_err(|_| format!("{name} has an invalid value"))
    })
}

fn positive<T: FromStr + PartialOrd + Default>(name: &str, default: T) -> Result<T, String> {
    let value = parsed(name, default)?;
    if value > T::default() {
        Ok(value)
    } else {
        Err(format!("{name} must be positive"))
    }
}

fn proxy_list(url: &str) -> Result<Url, String> {
    // the value is not echoed: the address of the list is a secret of its own
    Url::parse(url)
        .ok()
        .filter(|url| matches!(url.scheme(), "http" | "https"))
        .ok_or_else(|| "PROXY_LIST_URL must be an http(s) URL".into())
}

fn endpoint(url: &str, auth: Option<String>) -> Result<Endpoint, String> {
    match Url::parse(url) {
        // plain http would send the API key in the clear; fine only for an instance on our own network
        Ok(base)
            if base.scheme() == "https" || (base.scheme() == "http" && net::is_internal(&base)) =>
        {
            Ok(Endpoint { base, auth })
        }
        Ok(_) => Err(format!("cobalt endpoint must use https: {url}")),
        Err(_) => Err(format!("invalid cobalt endpoint URL: {url}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remote_instances_must_use_https() {
        assert!(endpoint("https://cobalt.example.org/", None).is_ok());
        assert!(endpoint("http://127.0.0.1:9000", None).is_ok());
        assert!(endpoint("http://cobalt:9000/", None).is_ok());
        assert!(endpoint("http://cobalt.example.org/", None).is_err());
        assert!(endpoint("ftp://cobalt.example.org/", None).is_err());
        assert!(endpoint("not a url", None).is_err());
    }

    #[test]
    fn the_proxy_list_is_an_http_url() {
        assert!(proxy_list("http://203.0.113.5/list.txt").is_ok());
        assert!(proxy_list("https://example.org/list.txt").is_ok());
        assert!(proxy_list("file:///etc/passwd").is_err());
        assert!(proxy_list("list.txt").is_err());
    }
}
