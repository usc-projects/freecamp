//! `download_page` / `digital_items` parsing.
//!
//! After a free (email) download is authorised, Bandcamp serves a page with a
//! `<div id="pagedata" data-blob="{...}">` blob whose `digital_items[0]`
//! contains the per-format download URLs (FLAC, MP3, …).

use serde_json::Value;

use crate::error::{Error, Result};

/// A selectable download format.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DownloadFormat {
    Flac,
    Mp3V0,
    Mp3_320,
    Aac,
    Ogg,
    Alac,
    Wav,
    Aiff,
}

impl DownloadFormat {
    /// The key used in `digital_items[].downloads`.
    pub fn key(self) -> &'static str {
        match self {
            DownloadFormat::Flac => "flac",
            DownloadFormat::Mp3V0 => "mp3-v0",
            DownloadFormat::Mp3_320 => "mp3-320",
            DownloadFormat::Aac => "aac-hi",
            DownloadFormat::Ogg => "vorbis",
            DownloadFormat::Alac => "alac",
            DownloadFormat::Wav => "wav",
            DownloadFormat::Aiff => "aiff-lossless",
        }
    }

    /// Parse a format from its human name (e.g. `FLAC`, `MP3 320`).
    pub fn from_name(s: &str) -> Option<Self> {
        match s.trim().to_uppercase().as_str() {
            "FLAC" => Some(DownloadFormat::Flac),
            "MP3 V0" | "V0MP3" | "MP3-V0" => Some(DownloadFormat::Mp3V0),
            "MP3 320" | "320MP3" | "MP3-320" => Some(DownloadFormat::Mp3_320),
            "AAC" => Some(DownloadFormat::Aac),
            "OGG" | "VORBIS" => Some(DownloadFormat::Ogg),
            "ALAC" => Some(DownloadFormat::Alac),
            "WAV" => Some(DownloadFormat::Wav),
            "AIFF" => Some(DownloadFormat::Aiff),
            _ => None,
        }
    }
}

/// A parsed digital item (one downloadable release).
#[derive(Debug, Clone)]
pub struct DigitalItem {
    pub kind: String,
    pub item_id: u64,
    /// Map of format key → download URL.
    pub downloads: Vec<(String, String)>,
}

impl DigitalItem {
    /// Get the download URL for a format.
    pub fn url_for(&self, f: DownloadFormat) -> Option<&str> {
        self.downloads
            .iter()
            .find(|(k, _)| k == f.key())
            .map(|(_, v)| v.as_str())
    }
}

/// Extract and parse the `pagedata` blob from a download page.
pub fn parse_download_page(html: &str) -> Result<DigitalItem> {
    let unescaped = if let Some(start) = html.find("data-blob=\"") {
        let json_start = start + "data-blob=\"".len();
        let rest = &html[json_start..];
        let end = rest
            .find('"')
            .ok_or_else(|| Error::parse("unterminated data-blob"))?;
        html_escape::decode_html_entities(&rest[..end]).into_owned()
    } else if let Some(start) = html.find("data-blob='") {
        let json_start = start + "data-blob='".len();
        let rest = &html[json_start..];
        let end = rest
            .find('\'')
            .ok_or_else(|| Error::parse("unterminated data-blob"))?;
        html_escape::decode_html_entities(&rest[..end]).into_owned()
    } else if let Some(start) = html.find("id=\"pagedata\"") {
        let rest = &html[start..];
        let gt = rest
            .find('>')
            .ok_or_else(|| Error::parse("unterminated pagedata tag"))?;
        let after = &rest[gt + 1..];
        let end = after
            .find("</script>")
            .ok_or_else(|| Error::parse("unterminated pagedata script"))?;
        after[..end].trim().to_string()
    } else {
        return Err(Error::parse("no data-blob (pagedata) found"));
    };

    let v: Value = serde_json::from_str(&unescaped)
        .map_err(|e| Error::parse(format!("invalid pagedata json: {e}")))?;

    let item = v
        .get("digital_items")
        .and_then(|d| d.get(0))
        .ok_or_else(|| Error::parse("no digital_items in pagedata"))?;

    let kind = item
        .get("type")
        .and_then(|v| v.as_str())
        .unwrap_or("album")
        .to_string();
    let item_id = item.get("item_id").and_then(|v| v.as_u64()).unwrap_or(0);

    let mut downloads = Vec::new();
    if let Some(map) = item.get("downloads").and_then(|d| d.as_object()) {
        for (k, val) in map {
            if let Some(url) = val.get("url").and_then(|u| u.as_str()) {
                downloads.push((k.clone(), url.to_string()));
            }
        }
    }

    Ok(DigitalItem {
        kind,
        item_id,
        downloads,
    })
}

/// Extract a `retry_url` from a `/statdownload/` response body.
pub fn parse_retry_url(body: &str) -> Option<String> {
    const NEEDLE: &str = "\"retry_url\":\"";
    let start = body.find(NEEDLE)? + NEEDLE.len();
    let rest = &body[start..];
    let end = rest.find('"')?;
    Some(rest[..end].to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_keys() {
        assert_eq!(DownloadFormat::Flac.key(), "flac");
        assert_eq!(
            DownloadFormat::from_name("FLAC"),
            Some(DownloadFormat::Flac)
        );
        assert_eq!(
            DownloadFormat::from_name("MP3 320"),
            Some(DownloadFormat::Mp3_320)
        );
    }

    #[test]
    fn parses_download_page() {
        let html = r#"<div id="pagedata" data-blob="{&quot;digital_items&quot;:[{&quot;type&quot;:&quot;album&quot;,&quot;item_id&quot;:5,&quot;downloads&quot;:{&quot;flac&quot;:{&quot;url&quot;:&quot;https://x/download/a.zip&quot;}}}]}"></div>"#;
        let item = parse_download_page(html).unwrap();
        assert_eq!(
            item.url_for(DownloadFormat::Flac),
            Some("https://x/download/a.zip")
        );
    }

    #[test]
    fn retry_url() {
        assert_eq!(
            parse_retry_url(r#"{"retry_url":"https://x/statdownload/a"}"#),
            Some("https://x/statdownload/a".to_string())
        );
    }
}
