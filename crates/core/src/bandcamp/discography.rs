//! Artist `/music` page (discography) parsing.
//!
//! The full list of an artist's releases lives on `author.bandcamp.com/music`,
//! not on the root page. Releases are split between the static
//! `<ol id="music-grid">` HTML and a `data-client-items` JSON blob.

use serde_json::Value;

use crate::error::{Error, Result};

/// A release entry discovered on a `/music` page.
#[derive(Debug, Clone)]
pub struct LabelRelease {
    /// `album` or `track`.
    pub kind: String,
    /// Numeric release id.
    pub id: u64,
    /// Absolute release URL.
    pub url: String,
    /// Band/label id.
    pub band_id: u64,
    /// Optional title (from the client-items blob when present).
    pub title: Option<String>,
    /// Optional art id (from the client-items blob when present).
    pub art_id: Option<u64>,
}

/// Parse an artist `/music` page into a list of releases.
pub fn parse_discography(html: &str) -> Result<Vec<LabelRelease>> {
    // Determine the local URL base from the data-band blob, if present.
    let local_url = extract_band_local_url(html);

    let mut releases = Vec::new();

    // 1) Static grid items.
    if let Some(grid_start) = html.find("id=\"music-grid\"") {
        // Find the <ol ...> ... </ol> block.
        let after = &html[grid_start..];
        if let Some(ol_end) = after.find("</ol>") {
            let grid = &after[..ol_end];
            for chunk in grid.split("<li").skip(1) {
                // Skip hidden items.
                if chunk.contains("display:none") {
                    continue;
                }
                let item_id = extract_attr(chunk, "data-item-id");
                let band_id = extract_attr(chunk, "data-band-id");
                let href = extract_attr(chunk, "href");
                if let (Some(item_id), Some(href)) = (item_id, href) {
                    let (kind, id) = match item_id.split_once('-') {
                        Some((k, i)) => (k.to_string(), i.parse().unwrap_or(0)),
                        None => (item_id.clone(), 0),
                    };
                    let url = absolutize(&href, local_url.as_deref());
                    releases.push(LabelRelease {
                        kind,
                        id,
                        url,
                        band_id: band_id.and_then(|s| s.parse().ok()).unwrap_or(0),
                        title: None,
                        art_id: None,
                    });
                }
            }
        }
    }

    // 2) data-client-items JSON blob (additional releases).
    if let Some(items) = extract_client_items(html) {
        for obj in items {
            if obj
                .get("filtered")
                .and_then(|v| v.as_bool())
                .unwrap_or(false)
            {
                continue;
            }
            let url = obj
                .get("page_url")
                .or_else(|| obj.get("url"))
                .and_then(|v| v.as_str())
                .map(String::from);
            if let Some(url) = url {
                let kind = obj
                    .get("type")
                    .and_then(|v| v.as_str())
                    .unwrap_or("album")
                    .to_string();
                let id = obj.get("item_id").and_then(|v| v.as_u64()).unwrap_or(0);
                let band_id = obj.get("band_id").and_then(|v| v.as_u64()).unwrap_or(0);
                let title = obj.get("title").and_then(|v| v.as_str()).map(String::from);
                let art_id = obj.get("art_id").and_then(|v| v.as_u64());
                let url = absolutize(&url, local_url.as_deref());
                // De-duplicate against static entries by URL.
                if !releases.iter().any(|r| r.url == url) {
                    releases.push(LabelRelease {
                        kind,
                        id,
                        url,
                        band_id,
                        title,
                        art_id,
                    });
                }
            }
        }
    }

    if releases.is_empty() {
        return Err(Error::parse("no releases found on /music page"));
    }
    Ok(releases)
}

fn extract_attr(chunk: &str, attr: &str) -> Option<String> {
    let needle = format!("{attr}=\"");
    let start = chunk.find(&needle)? + needle.len();
    let rest = &chunk[start..];
    let end = rest.find('"')?;
    Some(rest[..end].to_string())
}

fn extract_band_local_url(html: &str) -> Option<String> {
    let start = html.find("data-band=\"")? + "data-band=\"".len();
    let rest = &html[start..];
    let end = rest.find('"')?;
    let unescaped = html_escape::decode_html_entities(&rest[..end]);
    let v: Value = serde_json::from_str(&unescaped).ok()?;
    v.get("local_url")
        .and_then(|u| u.as_str())
        .map(String::from)
}

fn extract_client_items(html: &str) -> Option<Vec<Value>> {
    let start = html.find("data-client-items=\"")? + "data-client-items=\"".len();
    let rest = &html[start..];
    let end = rest.find('"')?;
    let unescaped = html_escape::decode_html_entities(&rest[..end]);
    serde_json::from_str(&unescaped).ok()
}

fn absolutize(href: &str, local: Option<&str>) -> String {
    if href.starts_with("http://") || href.starts_with("https://") {
        return href.to_string();
    }
    match local {
        Some(base) if href.starts_with('/') => {
            // base like https://artist.bandcamp.com
            format!("{}{}", base.trim_end_matches('/'), href)
        }
        _ => href.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_static_grid() {
        let html = r#"
        <script data-band="{&quot;local_url&quot;:&quot;https://a.bandcamp.com&quot;}"></script>
        <ol id="music-grid">
          <li data-item-id="album-111" data-band-id="9"><a href="/album/one">One</a></li>
          <li data-item-id="track-222" data-band-id="9" style="display:none"><a href="/track/t">T</a></li>
        </ol>"#;
        let r = parse_discography(html).unwrap();
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].url, "https://a.bandcamp.com/album/one");
        assert_eq!(r[0].kind, "album");
    }
}
