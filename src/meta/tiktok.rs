//! Video and photo links: short links followed to the post, the rest canonicalised without the network.

use std::time::{Duration, Instant};

use reqwest::Url;
use reqwest::header::USER_AGENT;

use super::{MetaError, Normalized, web};
use crate::model::Platform;

/// The canonical form of a video or photo link.
pub(super) async fn normalize(
    http: &reqwest::Client,
    mut url: Url,
    timeout: Duration,
) -> Result<Normalized, MetaError> {
    let host = url.host_str().unwrap_or_default();
    let short_link = matches!(
        host.strip_prefix("www.").unwrap_or(host),
        "vm.tiktok.com" | "vt.tiktok.com"
    ) || url.path().starts_with("/t/");
    if short_link {
        url = web::tidy(&follow(http, url, timeout).await?);
    }

    let unsupported = || MetaError("Only TikTok video and photo links are supported".to_owned());
    let segments = web::segments(&url);
    let post = segments
        .iter()
        .position(|segment| matches!(*segment, "video" | "photo"))
        .ok_or_else(unsupported)?;
    let canonical_path = segments.get(..post + 2).ok_or_else(unsupported)?.join("/");
    let id = segments.get(post + 1).ok_or_else(unsupported)?;
    let host = url.host_str().ok_or_else(unsupported)?;

    let query: Vec<_> = url.query_pairs().collect();
    // `share_item_id` alone is not a story: every shared video carries it, next to the sharer's tracking ids
    let story = query
        .iter()
        .any(|(key, value)| key == "story_uid" || (key == "story_type" && value == "1"));
    let canonical = if story {
        // A story is addressed by its query, so that is kept, minus share tracking.
        let query: Vec<_> = query
            .iter()
            .filter(|(key, _)| key != "feature" && key != "si")
            .map(|(key, value)| format!("{}={}", encode_component(key), encode_component(value)))
            .collect();
        format!("https://{host}{}?{}", url.path(), query.join("&"))
    } else {
        format!("https://{host}/{canonical_path}")
    };
    Ok(Normalized {
        platform: Platform::Tiktok,
        url: canonical,
        media_id: Some((*id).to_owned()),
    })
}

/// JS `encodeURIComponent`.
fn encode_component(text: &str) -> String {
    use std::fmt::Write as _;

    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&byte) {
            out.push(char::from(byte));
        } else {
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}

/// Where a short link ends up: asked with HEAD, and with GET when the HEAD request itself fails.
async fn follow(http: &reqwest::Client, url: Url, timeout: Duration) -> Result<Url, MetaError> {
    let start = Instant::now();
    // Half the budget, so a host that hangs on HEAD still leaves time for the GET.
    let head = http
        .head(url.clone())
        .header(USER_AGENT, web::BROWSER_USER_AGENT)
        .timeout(timeout / 2)
        .send()
        .await;
    if let Ok(response) = head {
        web::on_platform(response.url(), Platform::Tiktok)?;
        return Ok(response.url().clone());
    }
    let page = web::get_page(
        http,
        url,
        Platform::Tiktok,
        timeout.saturating_sub(start.elapsed()),
    )
    .await?;
    Ok(page.url().clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encode_component_matches_js() {
        assert_eq!(encode_component("aZ09-_.!~*'()"), "aZ09-_.!~*'()");
        assert_eq!(encode_component("a b&c=d/é+"), "a%20b%26c%3Dd%2F%C3%A9%2B");
    }
}
