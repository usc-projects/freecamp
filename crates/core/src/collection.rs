//! Collection (purchased items) parsing.
//!
//! A user's collection lives at `bandcamp.com/<name>` (public view) and
//! `bandcamp.com/account` (owner view). Each purchased unit (album or track) is
//! an `<li data-itemid="…">` carrying `data-itemtype`, `data-tralbumid`,
//! `data-title` and, for the **owner**, a download link:
//!
//! ```html
//! <span class="redownload-item">
//!   <a href="https://bandcamp.com/download?from=collection&payment_id=…&sig=…&sitem_id=…">download</a>
//! </span>
//! ```
//!
//! The `href` is the full download page URL (all fields present) — fetching it
//! yields a `pagedata` blob with a direct URL for every format (see
//! [`crate::free::resolve_collection_download_url`]). Requires the `identity`
//! cookie (owner auth) for the `redownload-item` to render.

use crate::error::{Error, Result};

/// A purchased item in a collection.
#[derive(Debug, Clone)]
pub struct CollectionItem {
    /// Numeric item id.
    pub item_id: u64,
    /// `album` or `track`.
    pub item_type: String,
    /// The tralbum id.
    pub tralbum_id: u64,
    /// Title.
    pub title: String,
    /// The download page URL (with payment_id/sig/sitem_id), if the owner.
    pub download_url: Option<String>,
}

/// Parse a collection page's HTML into purchased items.
///
/// Items without a `redownload-item` link (non-owner view, or not purchased)
/// have `download_url: None`.
pub fn parse_collection(html: &str) -> Result<Vec<CollectionItem>> {
    let mut items = Vec::new();
    let mut search_from = 0;
    while let Some(rel) = html[search_from..].find("data-itemid=\"") {
        let start = search_from + rel;
        // Item chunk: from this <li> to the next data-itemid (or end).
        let next = html[start + 12..]
            .find("data-itemid=\"")
            .map(|p| start + 12 + p)
            .unwrap_or(html.len());
        let chunk = &html[start..next];

        let item_id = attr(chunk, "data-itemid").and_then(|s| s.parse().ok());
        let item_type = attr(chunk, "data-itemtype").unwrap_or_default();
        let tralbum_id = attr(chunk, "data-tralbumid")
            .and_then(|s| s.parse().ok())
            .or(item_id)
            .unwrap_or(0);
        let title = attr(chunk, "data-title").unwrap_or_default();

        // The download link lives in <span class="redownload-item"><a href="...">.
        let download_url = chunk.find("redownload-item").and_then(|p| {
            let tail = &chunk[p..];
            let href = tail.find("href=\"")? + 6;
            let rest = &tail[href..];
            let end = rest.find('"')?;
            Some(rest[..end].replace("&amp;", "&"))
        });

        if let Some(item_id) = item_id {
            items.push(CollectionItem {
                item_id,
                item_type,
                tralbum_id,
                title,
                download_url,
            });
        }
        search_from = next;
    }

    if items.is_empty() {
        return Err(Error::parse("no collection items found"));
    }
    Ok(items)
}

/// Extract an attribute value `name="value"` from a chunk.
fn attr(chunk: &str, name: &str) -> Option<String> {
    let needle = format!("{name}=\"");
    let start = chunk.find(&needle)? + needle.len();
    let rest = &chunk[start..];
    let end = rest.find('"')?;
    Some(rest[..end].to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"
<li id="collection-item-container_1750676668" class="collection-item-container" data-trackid="1810811775" data-itemid="1750676668" data-itemtype="album" data-tralbumid="1750676668" data-tralbumtype="a" data-bandid="402104832" data-title="Oblivion" data-ispurchasable="true" data-token="1795114968:1750676668:a::">
  <div class="bottom-owner-controls">
    <span class="redownload-item">
      <a href="https://bandcamp.com/download?from=collection&amp;payment_id=487552478&amp;sig=8d3797d834a7f827afcd361bed8832c7&amp;sitem_id=411393594">download</a>
    </span>
  </div>
</li>"#;

    #[test]
    fn parses_item_with_download_url() {
        let items = parse_collection(SAMPLE).unwrap();
        assert_eq!(items.len(), 1);
        let it = &items[0];
        assert_eq!(it.item_id, 1750676668);
        assert_eq!(it.item_type, "album");
        assert_eq!(it.title, "Oblivion");
        let url = it.download_url.clone().unwrap();
        assert!(url.contains("payment_id=487552478"));
        assert!(url.contains("sig=8d3797d834a7f827afcd361bed8832c7"));
        assert!(url.contains("sitem_id=411393594"));
    }

    #[test]
    fn item_without_download_has_none() {
        let html =
            r#"<li data-itemid="5" data-itemtype="track" data-tralbumid="5" data-title="X"></li>"#;
        let items = parse_collection(html).unwrap();
        assert_eq!(items[0].download_url, None);
    }
}
