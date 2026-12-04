//! URL classification and cleanup.
//!
//! Freecamp accepts release links, artist `/music` pages and bare band/album
//! URLs. This module normalises them (strips tracking parameters, fixes common
//! mistakes) and classifies what the user gave us.

use url::Url;

/// The kind of Bandcamp URL the user supplied.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UrlKind {
    /// A single track page (`/track/...`).
    Track,
    /// An album page (`/album/...`).
    Album,
    /// An artist/label `/music` page (full discography).
    Music,
    /// A band/artist root page (may be a single-album redirect).
    Band,
    /// A signed download page (`/download?...`).
    Download,
    /// Something else (not a recognised Bandcamp page).
    Unknown,
}

/// A cleaned, classified URL.
#[derive(Debug, Clone)]
pub struct NormalizedUrl {
    /// The cleaned absolute URL.
    pub url: Url,
    /// The classification.
    pub kind: UrlKind,
    /// Human-readable notes about any problems fixed (for the log).
    pub notes: Vec<String>,
}

/// Query parameters that are safe to drop (tracking / analytics).
const DROP_PARAMS: &[&str] = &[
    "utm_source",
    "utm_medium",
    "utm_campaign",
    "utm_term",
    "utm_content",
    "from",
    "fbclid",
    "gclid",
    "ref",
    "source",
];

/// Classify a raw Bandcamp URL string, cleaning it and recording any fixes.
pub fn classify_url(raw: &str) -> NormalizedUrl {
    let mut notes = Vec::new();
    let trimmed = raw.trim();

    // Fix a missing scheme (e.g. "artist.bandcamp.com/album/x").
    let with_scheme = if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        trimmed.to_string()
    } else if trimmed.starts_with("//") {
        format!("https:{trimmed}")
    } else {
        notes.push("added missing https:// scheme".to_string());
        format!("https://{trimmed}")
    };

    let mut url = match Url::parse(&with_scheme) {
        Ok(u) => u,
        Err(_) => {
            return NormalizedUrl {
                url: Url::parse("https://example.invalid/").unwrap(),
                kind: UrlKind::Unknown,
                notes: {
                    notes.push(format!("could not parse url: {with_scheme}"));
                    notes
                },
            }
        }
    };

    // Drop tracking parameters.
    let params: Vec<(String, String)> = url
        .query_pairs()
        .filter(|(k, _)| !DROP_PARAMS.contains(&k.as_ref()))
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect();
    if params.len() != url.query_pairs().count() {
        notes.push("removed tracking parameters".to_string());
    }
    if params.is_empty() {
        url.set_query(None);
    } else {
        let mut q = String::new();
        for (i, (k, v)) in params.iter().enumerate() {
            if i > 0 {
                q.push('&');
            }
            q.push_str(k);
            q.push('=');
            q.push_str(v);
        }
        url.set_query(Some(&q));
    }

    // Always strip the fragment.
    if url.fragment().is_some() {
        notes.push("removed fragment".to_string());
        url.set_fragment(None);
    }

    let path = url.path();
    let kind = if path.starts_with("/download") || path.contains("/download?") {
        UrlKind::Download
    } else if path.contains("/track/") {
        UrlKind::Track
    } else if path.contains("/album/") {
        UrlKind::Album
    } else if path.ends_with("/music") || path == "/music" {
        UrlKind::Music
    } else if path == "/" || path.is_empty() {
        UrlKind::Band
    } else {
        UrlKind::Unknown
    };

    NormalizedUrl { url, kind, notes }
}

/// Extract the 10-digit zero-padded art id string used in artwork URLs.
pub fn art_id_str(art_id: u64) -> String {
    format!("{art_id:010}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_album() {
        let n = classify_url("https://artist.bandcamp.com/album/foo?utm_source=x");
        assert_eq!(n.kind, UrlKind::Album);
        assert!(n.notes.iter().any(|s| s.contains("tracking")));
        assert!(!n.url.as_str().contains("utm_"));
    }

    #[test]
    fn classifies_track_and_music() {
        assert_eq!(
            classify_url("https://a.bandcamp.com/track/t").kind,
            UrlKind::Track
        );
        assert_eq!(
            classify_url("https://a.bandcamp.com/music").kind,
            UrlKind::Music
        );
    }

    #[test]
    fn adds_scheme() {
        let n = classify_url("a.bandcamp.com/album/x");
        assert!(n.url.as_str().starts_with("https://"));
    }

    #[test]
    fn pads_art_id() {
        assert_eq!(art_id_str(42), "0000000042");
    }
}
