//! Link handling per platform: whitelist, canonical URL, (for X) the post text, and (for
//! Instagram) the post's files as its own page lists them.
//!
//! Other media is resolved by cobalt; this module never downloads media.

mod instagram;
mod tiktok;
mod web;
mod x;

use std::fmt;
use std::time::Duration;

pub use instagram::Found;
use reqwest::Url;

use crate::model::Platform;

/// Result of canonicalising a user-supplied link.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Normalized {
    pub platform: Platform,
    /// Canonical https URL of the post.
    pub url: String,
    /// Platform-side id of the post, when the URL carries one.
    pub media_id: Option<String>,
}

/// Post text, only fetched for platforms where `Platform::shows_caption()`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Details {
    pub title: Option<String>,
    pub caption: Option<String>,
}

/// Why a link could not be read. The text is for logs.
#[derive(Debug)]
#[must_use]
pub struct MetaError(pub String);

impl fmt::Display for MetaError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for MetaError {}

/// Which platform handles this URL. No network. `None` means the link is not supported.
#[must_use]
pub fn platform_of(url: &Url) -> Option<Platform> {
    // Ports and credentials never appear in real links; refusing them keeps the canonical URL a plain `https://host/...`.
    if !matches!(url.scheme(), "http" | "https")
        || url.port().is_some()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return None;
    }
    let host = url.host_str()?;
    // The domain itself or a subdomain; a bare suffix match would also accept `eviltiktok.com`.
    let is = |domain: &str| {
        host.strip_suffix(domain)
            .is_some_and(|sub| sub.is_empty() || sub.ends_with('.'))
    };
    if is("tiktok.com") {
        Some(Platform::Tiktok)
    } else if is("instagram.com") {
        Some(Platform::Instagram)
    } else if [
        "x.com",
        "twitter.com",
        "fxtwitter.com",
        "vxtwitter.com",
        "fixupx.com",
        "fixvx.com",
    ]
    .into_iter()
    .any(is)
    {
        // the last four are embed-fixing mirrors people paste instead of the real link
        Some(Platform::X)
    } else {
        None
    }
}

/// Canonicalise a supported link. May follow redirects for short links.
pub async fn normalize(
    http: &reqwest::Client,
    url: &Url,
    timeout: Duration,
) -> Result<Normalized, MetaError> {
    let platform =
        platform_of(url).ok_or_else(|| MetaError("The URL is not supported".to_owned()))?;
    let url = web::tidy(url);
    match platform {
        Platform::Tiktok => tiktok::normalize(http, url, timeout).await,
        Platform::Instagram => instagram::normalize(&url)
            .ok_or_else(|| MetaError("Only Instagram posts and Reels are supported".to_owned())),
        Platform::X => x::normalize(&url)
            .ok_or_else(|| MetaError("Only X status links are supported".to_owned())),
    }
}

/// Title and caption of a post. Only called when `post.platform.shows_caption()`.
pub async fn details(
    http: &reqwest::Client,
    post: &Normalized,
    timeout: Duration,
) -> Result<Details, MetaError> {
    match post.platform {
        Platform::X => x::details(http, post, timeout).await,
        Platform::Tiktok | Platform::Instagram => Ok(Details::default()),
    }
}

/// An Instagram post as its page shows a logged-out visitor. `None` when the page is no help.
pub async fn instagram_media(
    http: &reqwest::Client,
    post_url: &str,
    timeout: Duration,
) -> Option<Found> {
    instagram::media(http, post_url, timeout).await
}

/// Why Instagram hides a post from logged-out visitors, if it does.
pub async fn instagram_gate(
    http: &reqwest::Client,
    post_url: &str,
    timeout: Duration,
) -> Option<Found> {
    instagram::gate(http, post_url, timeout).await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn platform(url: &str) -> Option<Platform> {
        platform_of(&Url::parse(url).unwrap())
    }

    /// `expected` is the canonical URL and media id. Only for links that need no network.
    async fn check(url: &str, expected: Option<(&str, &str)>) {
        let http = reqwest::Client::new();
        let got = normalize(&http, &Url::parse(url).unwrap(), Duration::from_secs(1))
            .await
            .ok();
        if let Some(normalized) = &got {
            assert_eq!(Some(normalized.platform), platform(url), "{url}");
            // The caller re-normalizes stored canonical URLs and expects them back unchanged.
            let again = normalize(
                &http,
                &Url::parse(&normalized.url).unwrap(),
                Duration::from_secs(1),
            )
            .await
            .ok();
            assert_eq!(again.as_ref(), Some(normalized), "{url}");
        }
        let got = got.as_ref().map(|normalized| {
            (
                normalized.url.as_str(),
                normalized.media_id.as_deref().unwrap(),
            )
        });
        assert_eq!(got, expected, "{url}");
    }

    #[test]
    fn platform_of_accepts_each_platform_host() {
        for url in [
            "https://tiktok.com/@u/video/1",
            "https://www.tiktok.com/@u/video/1",
            "https://m.tiktok.com/v/1.html",
            "https://vm.tiktok.com/ZMabc/",
            "https://vt.tiktok.com/ZSabc/",
            "https://www.tiktok.com/t/ZTabc/",
            "http://WWW.TikTok.com/",
            "https://tiktok.com:443/",
        ] {
            assert_eq!(platform(url), Some(Platform::Tiktok), "{url}");
        }
        for url in [
            "https://instagram.com/p/a",
            "https://www.instagram.com/reel/a/",
            "http://m.instagram.com/",
        ] {
            assert_eq!(platform(url), Some(Platform::Instagram), "{url}");
        }
        for url in [
            "https://x.com/u/status/1",
            "https://www.x.com/",
            "https://twitter.com/u/status/1",
            "https://mobile.twitter.com/u/status/1",
            "http://www.twitter.com/",
            "https://fxtwitter.com/u/status/1",
            "https://vxtwitter.com/u/status/1",
            "https://fixupx.com/u/status/1",
        ] {
            assert_eq!(platform(url), Some(Platform::X), "{url}");
        }
    }

    #[test]
    fn platform_of_rejects_everything_else() {
        for url in [
            "https://example.com/@u/video/1",
            "https://threads.net/@u/post/a",
            "https://tiktok.com.evil.example/@u/video/1",
            "https://eviltiktok.com/@u/video/1",
            "https://tiktok.com.",
            "https://notinstagram.com/p/a",
            "https://instagram.com.evil.example/p/a",
            "https://netflix.com/u/status/1",
            "https://notfxtwitter.com/u/status/1",
            "https://x.com.evil.example/u/status/1",
            "https://evil.example/x.com/u/status/1",
            "https://evil.example/?u=https://x.com/u/status/1",
            "https://x.com@evil.example/u/status/1",
            "https://user@x.com/u/status/1",
            "https://user:pw@tiktok.com/@u/video/1",
            "https://tiktok.com:8443/@u/video/1",
            "ftp://tiktok.com/@u/video/1",
            "mailto:u@x.com",
        ] {
            assert_eq!(platform(url), None, "{url}");
        }
    }

    #[tokio::test]
    async fn normalize_x() {
        let jack = Some(("https://x.com/jack/status/20", "20"));
        check("https://x.com/jack/status/20", jack).await;
        check("https://twitter.com/jack/status/20?s=20&t=abc#frag", jack).await;
        check("http://mobile.twitter.com/jack/status/20/", jack).await;
        check("https://www.x.com/jack/status/20/photo/1", jack).await;
        check(
            "https://x.com/i/web/status/20",
            Some(("https://x.com/web/status/20", "20")),
        )
        .await;
        // Path segments are compared and copied as written: still percent-encoded, case-sensitive.
        check(
            "https://x.com/J%C3%A4ck/status/20%2F1?x=1",
            Some(("https://x.com/J%C3%A4ck/status/20%2F1", "20%2F1")),
        )
        .await;
        check("https://X.COM/Jack/Status/20", None).await;
        check("https://x.com/jack", None).await;
        check("https://x.com/jack/status", None).await;
        check("https://x.com/status/20", None).await;
    }

    #[tokio::test]
    async fn normalize_instagram() {
        check(
            "https://www.instagram.com/p/Cx_-1/?igshid=abc#frag",
            Some(("https://www.instagram.com/p/Cx_-1", "Cx_-1")),
        )
        .await;
        check(
            "http://instagram.com/reel/Cx1",
            Some(("https://instagram.com/reel/Cx1", "Cx1")),
        )
        .await;
        check(
            "https://www.instagram.com/reels/Cx1/",
            Some(("https://www.instagram.com/reel/Cx1", "Cx1")),
        )
        .await;
        check(
            "https://www.instagram.com/p/Cx1/extra",
            Some(("https://www.instagram.com/p/Cx1", "Cx1")),
        )
        .await;
        check("https://www.instagram.com/p/", None).await;
        check("https://www.instagram.com/someone/", None).await;
        check("https://www.instagram.com/stories/someone/1", None).await;
        check("https://www.instagram.com/someone/p/Cx1", None).await;
    }

    #[tokio::test]
    async fn normalize_tiktok_full_links() {
        check(
            "https://www.tiktok.com/@user/video/7300000000000000000?is_from_webapp=1&sender_device=pc#frag",
            Some(("https://www.tiktok.com/@user/video/7300000000000000000", "7300000000000000000")),
        )
        .await;
        check(
            "http://m.tiktok.com/@user/photo/73/",
            Some(("https://m.tiktok.com/@user/photo/73", "73")),
        )
        .await;
        check(
            "https://tiktok.com//@user//video/73/extra",
            Some(("https://tiktok.com/@user/video/73", "73")),
        )
        .await;
        check(
            "https://www.tiktok.com/@us%20er/video/73?a=1",
            Some(("https://www.tiktok.com/@us%20er/video/73", "73")),
        )
        .await;
        check("https://www.tiktok.com/@user", None).await;
        check("https://www.tiktok.com/@user/video/", None).await;
        check("https://m.tiktok.com/v/73.html", None).await;
    }

    #[tokio::test]
    async fn normalize_tiktok_story_keeps_its_query() {
        check(
            "https://www.tiktok.com/@user/video/73/?story_type=1&feature=share&u=a+b%26c&si=x&e=%C3%A9!#frag",
            Some(("https://www.tiktok.com/@user/video/73?story_type=1&u=a%20b%26c&e=%C3%A9!", "73")),
        )
        .await;
        check(
            "https://www.tiktok.com/@user/photo/73?share_item_id=9&u_code=abc&_d=xyz",
            Some(("https://www.tiktok.com/@user/photo/73", "73")),
        )
        .await;
        check(
            "https://www.tiktok.com/@user/video/73/more?story_uid=5&si=x",
            Some((
                "https://www.tiktok.com/@user/video/73/more?story_uid=5",
                "73",
            )),
        )
        .await;
        check(
            "https://www.tiktok.com/@user/video/73?story_type=2",
            Some(("https://www.tiktok.com/@user/video/73", "73")),
        )
        .await;
    }

    #[tokio::test]
    async fn normalize_rejects_other_sites() {
        check("https://eviltiktok.com/@user/video/73", None).await;
        check("https://example.com/jack/status/20", None).await;
    }

    #[tokio::test]
    async fn details_of_other_platforms_are_empty() {
        let post = Normalized {
            platform: Platform::Tiktok,
            url: "https://www.tiktok.com/@user/video/73".to_owned(),
            media_id: Some("73".to_owned()),
        };
        assert_eq!(
            details(&reqwest::Client::new(), &post, Duration::from_secs(1))
                .await
                .unwrap(),
            Details::default()
        );
    }
}
