//! A hardened HTTP client tuned for Bandcamp's edge.
//!
//! Bandcamp sits behind Cloudflare and is sensitive to the TLS fingerprint and
//! to request pacing. This module builds a shared [`reqwest::Client`] with:
//!
//! * a modern browser `User-Agent`,
//! * gzip/brotli decompression,
//! * a cookie jar (for purchased releases / identity),
//! * sane timeouts and connection pooling,
//! * optional proxy (SOCKS/HTTP) support.
//!
//! The client is cheap to clone (`Arc` inside) and is meant to be shared across
//! worker tasks.

use std::time::Duration;

use reqwest::header::{
    HeaderMap, HeaderValue, ACCEPT, ACCEPT_ENCODING, ACCEPT_LANGUAGE, USER_AGENT,
};
use reqwest::Client;

use crate::error::Result;

/// A modern desktop Chrome/Windows user agent.
pub const DEFAULT_USER_AGENT: &str =
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/124.0.0.0 Safari/537.36";

/// Options for building the shared client.
#[derive(Debug, Clone)]
pub struct ClientOptions {
    /// Override the user agent.
    pub user_agent: String,
    /// Overall request timeout.
    pub timeout: Duration,
    /// Connect timeout.
    pub connect_timeout: Duration,
    /// Optional proxy URL (e.g. `socks5://host:1080` or `http://host:8080`).
    pub proxy: Option<String>,
    /// Load a Netscape cookie file (for purchased releases).
    pub cookie_file: Option<std::path::PathBuf>,
    /// Set an `identity` cookie value (Bandcamp fan identity).
    pub identity: Option<String>,
}

impl Default for ClientOptions {
    fn default() -> Self {
        Self {
            user_agent: DEFAULT_USER_AGENT.to_string(),
            timeout: Duration::from_secs(60),
            connect_timeout: Duration::from_secs(20),
            proxy: None,
            cookie_file: None,
            identity: None,
        }
    }
}

/// Build the default headers every request should carry.
fn default_headers(ua: &str) -> HeaderMap {
    let mut h = HeaderMap::new();
    h.insert(
        USER_AGENT,
        HeaderValue::from_str(ua).unwrap_or_else(|_| HeaderValue::from_static(DEFAULT_USER_AGENT)),
    );
    h.insert(
        ACCEPT,
        HeaderValue::from_static(
            "text/html,application/xhtml+xml,application/xml;q=0.9,image/avif,image/webp,*/*;q=0.8",
        ),
    );
    h.insert(ACCEPT_LANGUAGE, HeaderValue::from_static("en-US,en;q=0.9"));
    h.insert(
        ACCEPT_ENCODING,
        HeaderValue::from_static("gzip, deflate, br"),
    );
    h
}

/// Load a Netscape cookie file into the given `reqwest` cookie jar.
fn add_cookie_file(jar: &reqwest::cookie::Jar, path: &std::path::Path) -> Result<()> {
    let text = std::fs::read_to_string(path).map_err(|e| crate::error::Error::io(path, e))?;
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        // Netscape format: domain \t flag \t path \t secure \t expiry \t name \t value
        let fields: Vec<&str> = line.split('\t').collect();
        if fields.len() < 7 {
            continue;
        }
        let domain = fields[0];
        let path = fields[2];
        let name = fields[5];
        let value = fields[6];
        let cookie = format!("{name}={value}; Domain={domain}; Path={path}");
        let url = format!("https://{domain}/");
        if let Ok(url) = url.parse() {
            jar.add_cookie_str(&cookie, &url);
        }
    }
    Ok(())
}

/// Install the ring crypto provider once (reqwest 0.13 with the
/// `rustls-no-provider` feature requires an explicit provider before
/// building any client).
pub(crate) fn ring_crypto_provider() -> rustls::crypto::CryptoProvider {
    // Deliberate ring choice (no aws-lc C build on any target); rustls
    // deprecates this helper only for lacking post-quantum groups,
    // which Bandcamp endpoints do not require.
    #[allow(deprecated)]
    rustls::crypto::ring::default_provider()
}

pub(crate) fn ensure_rustls_provider() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let _ = ring_crypto_provider().install_default();
    });
}

/// Build a shared HTTP client from the given options.
pub fn build_client(opts: &ClientOptions) -> Result<Client> {
    ensure_rustls_provider();
    let mut builder = Client::builder()
        .user_agent(opts.user_agent.clone())
        .default_headers(default_headers(&opts.user_agent))
        .timeout(opts.timeout)
        .connect_timeout(opts.connect_timeout)
        .gzip(true)
        .brotli(true);

    if let Some(proxy) = &opts.proxy {
        let p = reqwest::Proxy::all(proxy)
            .map_err(|e| crate::error::Error::other(format!("invalid proxy: {e}")))?;
        builder = builder.proxy(p);
    }

    // Cookie support: a cookie file, an identity cookie, or both. The identity
    // cookie is the only one Bandcamp needs for collection access.
    let jar = reqwest::cookie::Jar::default();
    let mut has_cookies = false;
    if let Some(path) = &opts.cookie_file {
        add_cookie_file(&jar, path)?;
        has_cookies = true;
    }
    if let Some(identity) = &opts.identity {
        if !identity.is_empty() {
            let cookie = format!("identity={identity}; Domain=.bandcamp.com; Path=/");
            if let Ok(url) = "https://bandcamp.com/".parse() {
                jar.add_cookie_str(&cookie, &url);
            }
            has_cookies = true;
        }
    }
    if has_cookies {
        builder = builder.cookie_provider(std::sync::Arc::new(jar));
    }

    let client = builder
        .build()
        .map_err(|e| crate::error::Error::other(format!("http client build failed: {e}")))?;
    Ok(client)
}

/// Convenience: build a client with default options.
pub fn default_client() -> Result<Client> {
    build_client(&ClientOptions::default())
}

/// Consume an error response and format its status and decoded body snippet.
///
/// Bandcamp and Cloudflare often return JSON or HTML error pages with HTTP 4xx/5xx
/// statuses; including a short snippet in the error message makes diagnosis much easier.
pub async fn response_error_body(resp: reqwest::Response) -> String {
    let status = resp.status();
    match resp.text().await {
        Ok(body) => {
            let snippet: String = body.trim().chars().take(500).collect();
            if snippet.is_empty() {
                format!("HTTP {status}")
            } else {
                format!("HTTP {status}: {snippet}")
            }
        }
        Err(e) => format!("HTTP {status} (body read error: {e})"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_default_client() {
        let c = default_client().expect("client builds");
        let _ = c;
    }

    #[test]
    fn default_headers_contain_ua() {
        let h = default_headers(DEFAULT_USER_AGENT);
        assert!(h.contains_key(USER_AGENT));
    }
}
