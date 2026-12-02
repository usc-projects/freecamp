//! The free (name-your-price) download flow.
//!
//! This module orchestrates the full path for a free release:
//!
//! 1. Fetch the release page and parse it ([`bandcamp::page`]).
//! 2. If it has a no-email `freeDownloadPage`, use it directly.
//! 3. Otherwise, create a disposable mailbox, POST `/email_download`, then poll
//!    the mailbox for the Bandcamp download link.
//! 4. Fetch the `download_page`, pick the requested format, and download.
//!
//! Freecamp does this **per track** (each track gets its own mailbox/link) and
//! **concurrently**, because free releases are sometimes available only per
//! track. The actual byte transfer is delegated to [`download::download_file`].

use std::time::Duration;

use reqwest::Client;

use crate::bandcamp::download::{parse_download_page, parse_retry_url, DownloadFormat};
use crate::bandcamp::page::parse_album_page;
use crate::download::{download_file, CancelFlag, DownloadOptions, FileProgress};
use crate::error::{Error, Result};
use crate::mail::{MailProvider, Message};
use crate::model::Release;

/// Regex-free extraction of the first `<a href="...">` from an email body.
pub fn first_link(body: &str) -> Option<String> {
    const KEY: &str = "href=\"";
    let start = body.find(KEY)? + KEY.len();
    let rest = &body[start..];
    let end = rest.find('"')?;
    Some(rest[..end].to_string())
}

/// Options for the free download flow.
#[derive(Debug, Clone)]
pub struct FreeOptions {
    pub format: DownloadFormat,
    pub country: String,
    pub postcode: String,
    /// How long to wait for the Bandcamp email before giving up.
    pub email_timeout: Duration,
    pub poll_interval: Duration,
    pub download: DownloadOptions,
}

impl Default for FreeOptions {
    fn default() -> Self {
        Self {
            format: DownloadFormat::Flac,
            country: "United States".to_string(),
            postcode: "00000".to_string(),
            email_timeout: Duration::from_secs(120),
            poll_interval: Duration::from_secs(5),
            download: DownloadOptions::default(),
        }
    }
}

/// Resolve the download URL for a free release, requesting an email link if
/// necessary. Returns the URL to a ZIP/file download.
pub async fn resolve_free_download_url(
    client: &Client,
    page_html: &str,
    provider: Option<&dyn MailProvider>,
    opts: &FreeOptions,
) -> Result<String> {
    let page = parse_album_page(page_html)?;

    // Case 1: no-email free download page.
    if let Some(free) = &page.free_download_page {
        let dl = fetch_download_url(client, free, opts.format).await?;
        return Ok(dl);
    }

    // Case 2: email-required free download.
    if page.price != Some(0.0) && !page.is_free {
        return Err(Error::NotAvailable(format!(
            "{} is not a free release",
            page.url
        )));
    }

    let provider = provider.ok_or_else(|| {
        Error::NoMailProvider("email-required download but no mail provider available".into())
    })?;
    let address = provider.create_address().await?;
    let email_url = join_url(&page.url, "/email_download");
    let resp = client
        .post(&email_url)
        .form(&[
            ("encoding_name", "none"),
            ("item_id", page.id.to_string().as_str()),
            ("item_type", page.release_kind.as_str()),
            ("address", address.as_str()),
            ("country", opts.country.as_str()),
            ("postcode", opts.postcode.as_str()),
        ])
        .send()
        .await?
        .error_for_status()
        .map_err(|e| Error::other(format!("email_download failed: {e}")))?;
    let v: serde_json::Value = resp.json().await?;
    if v.get("ok").and_then(|b| b.as_bool()) != Some(true) {
        return Err(Error::protocol(format!("email_download not ok: {v}")));
    }

    // Poll the mailbox for the Bandcamp download link.
    let deadline = tokio::time::Instant::now() + opts.email_timeout;
    loop {
        if tokio::time::Instant::now() > deadline {
            return Err(Error::Mail {
                provider: provider.name().to_string(),
                message: "timed out waiting for Bandcamp email".to_string(),
            });
        }
        for m in provider.messages().await? {
            if is_bandcamp_download(&m) {
                let full = provider.fetch_message(&m.id).await.unwrap_or(m);
                if let Some(link) = first_link(&full.body) {
                    return fetch_download_url(client, &link, opts.format).await;
                }
            }
        }
        tokio::time::sleep(opts.poll_interval).await;
    }
}

fn is_bandcamp_download(m: &Message) -> bool {
    m.sender.contains("bandcamp.com") && m.subject.to_lowercase().contains("download")
}

/// Fetch a `download_page` (or a direct download URL) and return the URL for the
/// requested format.
async fn fetch_download_url(
    client: &Client,
    page_url: &str,
    format: DownloadFormat,
) -> Result<String> {
    let html = client
        .get(page_url)
        .send()
        .await?
        .error_for_status()
        .map_err(|e| Error::other(format!("download page failed: {e}")))?
        .text()
        .await?;
    parse_pagedata_url(&html, page_url, format)
}

/// Parse a download page's HTML (already fetched) for a format's URL.
fn parse_pagedata_url(html: &str, page_url: &str, format: DownloadFormat) -> Result<String> {
    // If the page is itself the file (no pagedata), return it as-is.
    match parse_download_page(html) {
        Ok(item) => item
            .url_for(format)
            .map(|s| s.to_string())
            .ok_or_else(|| Error::NotAvailable(format!("format {} not offered", format.key()))),
        Err(_) => {
            // Maybe a statdownload retry page.
            if let Some(url) = parse_retry_url(html) {
                Ok(url)
            } else {
                Ok(page_url.to_string())
            }
        }
    }
}

pub fn join_url(base: &str, path: &str) -> String {
    if path.starts_with("http") {
        return path.to_string();
    }
    // Absolute path: resolve against the origin (scheme://host).
    if path.starts_with('/') {
        if let Ok(u) = url::Url::parse(base) {
            let origin = u.origin().ascii_serialization();
            let origin = origin.strip_suffix('/').unwrap_or(&origin);
            return format!("{origin}{path}");
        }
    }
    let b = base.trim_end_matches('/');
    format!("{b}/{path}")
}

/// Download a free release (album or track) to `dest`, returning progress.
///
/// For an album the server returns a ZIP; the caller is responsible for
/// unpacking (see [`crate::download`] / CLI).
pub async fn download_free(
    client: &Client,
    page_html: &str,
    provider: &dyn MailProvider,
    dest: &std::path::Path,
    opts: &FreeOptions,
    cancel: &CancelFlag,
) -> Result<ArcProgress> {
    let url = resolve_free_download_url(client, page_html, Some(provider), opts).await?;
    let p = download_file(client, &url, dest, &opts.download, cancel).await?;
    Ok(ArcProgress(p))
}

/// A newtype so callers don't need to import `Arc` directly.
pub struct ArcProgress(pub std::sync::Arc<FileProgress>);

/// Convenience: parse a page and report whether it is a free release.
pub fn is_free_page(page_html: &str) -> Result<bool> {
    Ok(parse_album_page(page_html)?.is_free)
}

/// Convert a parsed page into a domain release (album or track).
pub fn page_to_release(page_html: &str) -> Result<Release> {
    let page = parse_album_page(page_html)?;
    if page.release_kind == crate::model::ReleaseKind::Track {
        let t = page
            .to_tracks()
            .into_iter()
            .next()
            .unwrap_or_else(|| crate::model::Track {
                number: 1,
                title: page.title.clone(),
                duration_secs: 0.0,
                stream_url: String::new(),
                artwork: page.art_id.map(|id| crate::model::Artwork {
                    art_id: id,
                    is_distinct: false,
                }),
                quality: crate::model::Quality::UNKNOWN,
                description: page.description.clone(),
                lyrics: None,
                license: page.license.clone(),
                is_free: page.is_free,
                has_free_download: page.free_download_page.is_some(),
                title_link: None,
                is_available: page.has_audio,
                album_title: None,
                artist: Some(page.artist.clone()),
                extra: Default::default(),
            });
        Ok(Release::Track(t))
    } else {
        Ok(Release::Album(crate::model::Album {
            title: page.title.clone(),
            artist: page.artist.clone(),
            release_date: page.release_date.clone(),
            artwork: page.art_id.map(|id| crate::model::Artwork {
                art_id: id,
                is_distinct: false,
            }),
            description: page.description.clone(),
            license: page.license.clone(),
            is_free: page.is_free,
            tracks: page.to_tracks(),
            url: page.url.clone(),
        }))
    }
}

/// Resolve a **purchased/collection** download URL from a download page.
///
/// The page (e.g. `https://bandcamp.com/download?from=collection&payment_id=...&sig=...&sitem_id=...`)
/// embeds a `pagedata` blob whose `digital_items[0].downloads` already contains
/// a direct URL for every format (FLAC, MP3, …) — no "preparing" step needed.
/// Requires the `identity` cookie for auth.
pub async fn resolve_collection_download_url(
    client: &Client,
    page_url: &str,
    format: DownloadFormat,
) -> Result<String> {
    let resp = client.get(page_url).send().await?;
    let resp = resp.error_for_status()?;
    let html = resp.text().await?;
    parse_pagedata_url(&html, page_url, format)
}

/// Wait until a download URL is actually ready to serve.
//
// The collection download page shows "Preparing" (`downloadReady=false`) until
// the server has prepared the file; only then does it reveal the download link.
// A human cannot click the link before it appears, so Freecamp waits too: it
// polls the URL with a 1-byte range request until the server answers 200/206
// (or 416), with an optional initial "human-like" delay so we never rush.
pub async fn wait_ready(
    client: &Client,
    url: &str,
    initial_delay: Duration,
    timeout: Duration,
    poll: Duration,
) -> Result<()> {
    if !initial_delay.is_zero() {
        tokio::time::sleep(initial_delay).await;
    }
    let deadline = tokio::time::Instant::now() + timeout;
    loop {
        if let Ok(r) = client
            .get(url)
            .header(reqwest::header::RANGE, "bytes=0-0")
            .send()
            .await
        {
            let st = r.status();
            if st == reqwest::StatusCode::OK
                || st == reqwest::StatusCode::PARTIAL_CONTENT
                || st == reqwest::StatusCode::RANGE_NOT_SATISFIABLE
            {
                return Ok(());
            }
        }
        if tokio::time::Instant::now() > deadline {
            return Err(Error::other(
                "download not ready (timeout waiting for Preparing)",
            ));
        }
        tokio::time::sleep(poll).await;
    }
}

/// Resolve a collection download URL **and** wait until it is ready.
///
/// Combines [`resolve_collection_download_url`] with [`wait_ready`]: a short
/// human-like delay, then poll until the server serves the file.
pub async fn prepare_collection_download(
    client: &Client,
    page_url: &str,
    format: DownloadFormat,
) -> Result<String> {
    let url = resolve_collection_download_url(client, page_url, format).await?;
    wait_ready(
        client,
        &url,
        Duration::from_millis(1500),
        Duration::from_secs(120),
        Duration::from_millis(1000),
    )
    .await?;
    Ok(url)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_link_extracts() {
        let body = r#"<a href="https://bandcamp.com/download/x">click</a>"#;
        assert_eq!(
            first_link(body).as_deref(),
            Some("https://bandcamp.com/download/x")
        );
    }

    #[test]
    fn join_url_works() {
        assert_eq!(
            join_url("https://a.bandcamp.com/album/x", "/email_download"),
            "https://a.bandcamp.com/email_download"
        );
        assert_eq!(
            join_url("https://a.bandcamp.com/album/x", "email_download"),
            "https://a.bandcamp.com/album/x/email_download"
        );
    }
}
