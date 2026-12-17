//! Fetching pages of the supported platforms, and the URL helpers the platforms share.

use std::time::Duration;

use reqwest::header::{ACCEPT, USER_AGENT};
use reqwest::{Response, Url};

use super::MetaError;
use crate::model::Platform;

pub(super) const BROWSER_USER_AGENT: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/134.0.0.0 Safari/537.36";
pub(super) const HTML_ACCEPT: &str =
    "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8";
const MAX_BODY: usize = 2 * 1024 * 1024;

/// Force https, drop the fragment and trailing slashes.
pub(super) fn tidy(url: &Url) -> Url {
    let mut url = url.clone();
    // Cannot fail: `platform_of` only lets http(s) through.
    let _ = url.set_scheme("https");
    url.set_fragment(None);
    let path = url.path().trim_end_matches('/').to_owned();
    url.set_path(&path);
    url
}

/// The non-empty segments of the URL's path.
pub(super) fn segments(url: &Url) -> Vec<&str> {
    url.path()
        .split('/')
        .filter(|segment| !segment.is_empty())
        .collect()
}

/// GET with browser headers. Only a 2xx that is still on `platform` after redirects is returned.
pub(super) async fn get_page(
    http: &reqwest::Client,
    url: Url,
    platform: Platform,
    timeout: Duration,
) -> Result<Response, MetaError> {
    let response = http
        .get(url)
        .header(USER_AGENT, BROWSER_USER_AGENT)
        .header(ACCEPT, HTML_ACCEPT)
        .timeout(timeout)
        .send()
        .await
        .map_err(|error| MetaError(error.to_string()))?;
    on_platform(response.url(), platform)?;
    if !response.status().is_success() {
        return Err(MetaError(format!(
            "The page responded with status {}",
            response.status().as_u16()
        )));
    }
    Ok(response)
}

/// Links and redirects are attacker-controlled: nothing off-platform or non-https is trusted.
pub(super) fn on_platform(url: &Url, platform: Platform) -> Result<(), MetaError> {
    if url.scheme() == "https" && super::platform_of(url) == Some(platform) {
        Ok(())
    } else {
        Err(MetaError("The link leads outside the platform".to_owned()))
    }
}

/// The response body, cut off at `MAX_BODY`.
pub(super) async fn read_capped(mut response: Response) -> Result<Vec<u8>, MetaError> {
    let mut body = Vec::new();
    while body.len() < MAX_BODY
        && let Some(chunk) = response
            .chunk()
            .await
            .map_err(|error| MetaError(error.to_string()))?
    {
        body.extend_from_slice(&chunk);
    }
    body.truncate(MAX_BODY);
    Ok(body)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redirect_target_must_be_https_on_the_same_platform() {
        let check = |url: &str| on_platform(&Url::parse(url).unwrap(), Platform::Tiktok).is_ok();
        assert!(check("https://www.tiktok.com/@user/video/73"));
        assert!(!check("http://www.tiktok.com/@user/video/73"));
        assert!(!check("https://www.instagram.com/p/a"));
        assert!(!check("https://tiktok.com.evil.example/@user/video/73"));
        assert!(!check("https://127.0.0.1/@user/video/73"));
    }
}
