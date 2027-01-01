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

/// Regex-free extraction of the first `<a href="...">` (or `href='...'`) from an email body.
/// If multiple links are present, prefers a download link.
pub fn first_link(body: &str) -> Option<String> {
    let mut first_any: Option<String> = None;
    for key in ["href=\"", "href='"] {
        let mut search_from = 0;
        while let Some(rel) = body[search_from..].find(key) {
            let start = search_from + rel + key.len();
            let rest = &body[start..];
            let quote = key.chars().last().unwrap();
            let end = rest.find(quote)?;
            let link = rest[..end].to_string();
            if link.contains("download") {
                return Some(link);
            }
            if first_any.is_none() {
                first_any = Some(link);
            }
            search_from = start + end + 1;
        }
    }
    first_any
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
        let free_url = join_url(&page.url, free);
        let dl = fetch_download_url(client, &free_url, opts.format).await?;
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
        .await?;
    if !resp.status().is_success() {
        let detail = crate::http::response_error_body(resp).await;
        return Err(Error::other(format!("email_download failed: {detail}")));
    }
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
                    let resolved = fetch_download_url(client, &link, opts.format).await?;
                    return Ok(resolved);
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
    let resp = client.get(page_url).send().await?;
    if !resp.status().is_success() {
        let detail = crate::http::response_error_body(resp).await;
        return Err(Error::other(format!(
            "download page failed for {page_url}: {detail}"
        )));
    }
    let html = resp.text().await?;
    parse_pagedata_url(&html, page_url, format)
}

/// Parse a download page's HTML (already fetched) for a format's URL.
pub fn parse_pagedata_url(html: &str, page_url: &str, format: DownloadFormat) -> Result<String> {
    match parse_download_page(html) {
        Ok(item) => {
            if let Some(url) = item.url_for(format) {
                return Ok(url.to_string());
            }
            // Maybe a statdownload retry URL is present alongside pagedata.
            // We cannot verify the format from the retry URL alone.
            // Reject it to avoid silent format substitution.
            if parse_retry_url(html).is_some() {
                return Err(Error::NotAvailable(format!(
                    "retry URL present but requested format {} not found in pagedata",
                    format.key()
                )));
            }
            // Requested format not available in pagedata.
            if format == DownloadFormat::Flac {
                Err(Error::NotAvailable(
                    "FLAC format requested but not offered for this free download".to_string(),
                ))
            } else {
                Err(Error::NotAvailable(format!(
                    "format {} not offered for this free download",
                    format.key()
                )))
            }
        }
        Err(_) => {
            // Maybe a statdownload retry page.
            if parse_retry_url(html).is_some() {
                return Err(Error::NotAvailable(format!(
                    "retry URL present but pagedata missing; format {} not verified",
                    format.key()
                )));
            }
            Err(Error::NotAvailable(format!(
                "could not extract download URL from page {}",
                page_url
            )))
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
                    is_distinct: true,
                }),
                quality: crate::model::Quality::UNKNOWN,
                description: page.description.clone(),
                lyrics: None,
                license: page.license.clone(),
                is_free: page.is_free,
                has_free_download: page.is_free || page.free_download_page.is_some(),
                title_link: None,
                is_available: false, // fallback only; no track evidence
                album_title: None,
                artist: Some(page.artist.clone()),
                extra: page
                    .release_date
                    .map(|d| [("release_date".to_string(), d)].into())
                    .unwrap_or_default(),
                ..Default::default()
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
            price: page.price,
            price_currency: page.price_currency.clone(),
            min_price: page.min_price,
            minimum_price: page.minimum_price,
            minimum_price_nonzero: page.minimum_price_nonzero,
            acquisition: page.acquisition,
            buy_marker: page.buy_marker.clone(),
            is_preorder: page.is_preorder,
            subscriber_only: page.subscriber_only,
            copyright_notice: page.copyright_notice.clone(),
            licence_kind: page.licence_kind,
            license_delegates_to_tracks: page.license_delegates_to_tracks,
            packages: page.packages.clone(),
            hidden_track_hint: page.hidden_track_hint.clone(),
        }))
    }
}

/// Replace values of signed/credential query parameters (`sig`,
/// `fsig`, `token`, `t`, `ts`, `expires`, `payment_id`, …) with
/// `REDACTED`, keeping the URL structure and stable parameters
/// (e.g. `sitem_id`, `from`). Applied before any URL is persisted
/// (ledger job keys/URLs, download sidecars) so expiring signed
/// links never reach disk, while the same purchase still derives
/// the same stable stored form across re-issued signatures.
pub fn redact_signed_url_params(url: &str) -> String {
    let Some((base, query)) = url.split_once('?') else {
        return url.to_string();
    };
    let parts: Vec<String> = query
        .split('&')
        .map(|pair| {
            let key = pair.split('=').next().unwrap_or(pair);
            let signed = matches!(
                key.to_ascii_lowercase().as_str(),
                "sig"
                    | "fsig"
                    | "token"
                    | "t"
                    | "ts"
                    | "expires"
                    | "expiry"
                    | "payment_id"
                    | "hmac"
                    | "signature"
                    | "key"
            );
            if signed && pair.contains('=') {
                format!("{key}=REDACTED")
            } else {
                pair.to_string()
            }
        })
        .collect();
    format!("{base}?{}", parts.join("&"))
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
    if !resp.status().is_success() {
        let status = resp.status();
        let _ = crate::http::response_error_body(resp).await;
        // The page URL is signed/credential-bearing: never embed it
        // (or the response body) in errors that may reach logs.
        return Err(Error::other(format!(
            "collection download page failed (http {})",
            status.as_u16()
        )));
    }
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
    fn redact_signed_url_params_drops_credentials_keeps_stable_params() {
        let url = "https://bandcamp.com/download?from=collection&payment_id=487552478&sig=SECRET&sitem_id=411393594&token=TOK&expires=999&t=abc";
        let out = redact_signed_url_params(url);
        assert!(!out.contains("SECRET"), "{out}");
        assert!(!out.contains("487552478"), "{out}");
        assert!(!out.contains("TOK"), "{out}");
        assert!(out.contains("sitem_id=411393594"), "{out}");
        assert!(out.contains("from=collection"), "{out}");
        // Stable identity across re-issued signatures (same stored form).
        let again = redact_signed_url_params(
            "https://bandcamp.com/download?from=collection&payment_id=999&sig=OTHER&sitem_id=411393594&token=X&expires=1&t=z",
        );
        assert_eq!(out, again);
        // No query string: unchanged.
        assert_eq!(
            redact_signed_url_params("https://x.bandcamp.com/album/y"),
            "https://x.bandcamp.com/album/y"
        );
    }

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

    #[test]
    fn first_link_prefers_download_link() {
        let body = r#"<a href='https://unsub.com'>unsub</a><a href="https://bandcamp.com/download/abc">dl</a>"#;
        assert_eq!(
            first_link(body).as_deref(),
            Some("https://bandcamp.com/download/abc")
        );
    }

    #[test]
    fn parse_pagedata_url_rejects_missing_flac() {
        let html = r#"<div id="pagedata" data-blob="{&quot;digital_items&quot;:[{&quot;type&quot;:&quot;track&quot;,&quot;item_id&quot;:1,&quot;downloads&quot;:{&quot;mp3-320&quot;:{&quot;url&quot;:&quot;https://x/t.mp3&quot;}}}]}"></div>"#;
        let err = parse_pagedata_url(html, "https://x/page", DownloadFormat::Flac).unwrap_err();
        assert!(err
            .to_string()
            .contains("FLAC format requested but not offered"));
    }

    #[test]
    fn parse_pagedata_url_allows_flac_fallback_for_non_flac() {
        let html = r#"<div id="pagedata" data-blob="{&quot;digital_items&quot;:[{&quot;type&quot;:&quot;track&quot;,&quot;item_id&quot;:1,&quot;downloads&quot;:{&quot;mp3-320&quot;:{&quot;url&quot;:&quot;https://x/t.mp3&quot;}}}]}"></div>"#;
        let url = parse_pagedata_url(html, "https://x/page", DownloadFormat::Mp3_320).unwrap();
        assert_eq!(url, "https://x/t.mp3");
    }

    #[test]
    fn parse_pagedata_url_returns_flac_when_available() {
        let html = r#"<div id="pagedata" data-blob="{&quot;digital_items&quot;:[{&quot;type&quot;:&quot;track&quot;,&quot;item_id&quot;:1,&quot;downloads&quot;:{&quot;flac&quot;:{&quot;url&quot;:&quot;https://x/t.flac&quot;}}}]}"></div>"#;
        let url = parse_pagedata_url(html, "https://x/page", DownloadFormat::Flac).unwrap();
        assert_eq!(url, "https://x/t.flac");
    }

    #[test]
    fn parse_pagedata_url_allows_retry_url_when_format_present() {
        // pagedata has the requested format AND a retry URL - should succeed
        let html = r#"<div id="pagedata" data-blob="{&quot;digital_items&quot;:[{&quot;type&quot;:&quot;track&quot;,&quot;item_id&quot;:1,&quot;downloads&quot;:{&quot;flac&quot;:{&quot;url&quot;:&quot;https://x/t.flac&quot;}}}]}"></div><script>{"retry_url":"https://x/statdownload/a"}</script>"#;
        let url = parse_pagedata_url(html, "https://x/page", DownloadFormat::Flac).unwrap();
        assert_eq!(url, "https://x/t.flac");
    }

    #[test]
    fn parse_pagedata_url_rejects_retry_url_when_format_missing() {
        // pagedata has MP3 but not FLAC, and a retry URL is present - should reject
        let html = r#"<div id="pagedata" data-blob="{&quot;digital_items&quot;:[{&quot;type&quot;:&quot;track&quot;,&quot;item_id&quot;:1,&quot;downloads&quot;:{&quot;mp3-320&quot;:{&quot;url&quot;:&quot;https://x/t.mp3&quot;}}}]}"></div><script>{"retry_url":"https://x/statdownload/a"}</script>"#;
        let err = parse_pagedata_url(html, "https://x/page", DownloadFormat::Flac).unwrap_err();
        assert!(err
            .to_string()
            .contains("retry URL present but requested format flac not found in pagedata"));
    }

    #[test]
    fn parse_pagedata_url_rejects_retry_url_when_pagedata_missing() {
        // No pagedata, but retry URL present - should reject
        let html = r#"<script>{"retry_url":"https://x/statdownload/a"}</script>"#;
        let err = parse_pagedata_url(html, "https://x/page", DownloadFormat::Flac).unwrap_err();
        assert!(err
            .to_string()
            .contains("retry URL present but pagedata missing; format flac not verified"));
    }

    #[test]
    fn page_to_release_standalone_track_is_free_and_distinct() {
        let tralbum = r#"{
            "current": {
                "title": "Solo",
                "type": "track",
                "id": 1,
                "hasAudio": true,
                "freeDownloadPage": "/track/solo?download=1"
            },
            "art_id": 42,
            "artist": "Artist",
            "url": "https://a.bandcamp.com/track/solo",
            "trackinfo": [{"title": "Solo", "file": {"mp3-128": "//f4.bcbits.com/s.mp3"}}]
        }"#;
        let html = format!(
            r#"<script data-tralbum="{}"></script>"#,
            tralbum.replace('"', "&quot;")
        );
        let rel = page_to_release(&html).unwrap();
        let crate::model::Release::Track(t) = rel else {
            panic!("expected track");
        };
        assert!(t.has_free_download);
        assert!(t.is_free);
        assert!(t.artwork.as_ref().unwrap().is_distinct);
    }
}
