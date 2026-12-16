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
//!
//! Verified structure (Stage 5B.1, from the sanitized S12 fixture and
//! corroborating public markup references): items live under
//! `#collection-items` / `.collection-grid` as
//! `li.collection-item-container[data-itemid][data-itemtype][data-tralbumid][data-title]`;
//! the release link is an explicit `<a class="item-link" href="…/album/…|/track/…">`.
//! There is **no verified evidence** in the supplied material for artist
//! markup inside the `<li>`.
//!
//! Stage 5B.3 live verification (2026-12-15, public anonymous fan 82985,
//! `collection` of 550 items; see `docs/protocol/bandcamp-protocol.md` §10):
//! * `POST /api/fancollection/1/collection_items` with
//!   `{fan_id, older_than_token, count}` returns newest-first pages
//!   (`items`, `more_available`, `last_token`); pages are disjoint and
//!   the returned token continues the enumeration. This is the
//!   ingestion mechanism; the HTML parser above remains for page markup.
//! * `POST /api/fancollection/1/search_items` with an empty `search_key`
//!   returns at most **500** entries — a truncated sample, *not* the
//!   whole collection (51 of 550 were missing). A full-title search
//!   finds entries beyond that cap; a one-letter search is likewise
//!   capped. Title search is therefore used per item (resolver), never
//!   as the enumeration mechanism, and matching is always by stable ids.
//! * Anonymous responses carry populated `tracklists` but empty
//!   `redownload_urls` (owner-only). Signed/stream URLs from either
//!   endpoint are runtime-only: they are never returned by the
//!   ingestion parser, redacted in `Debug`, and never persisted or
//!   logged (error messages are sanitized by construction).

use std::collections::HashMap;

use reqwest::Client;

use crate::error::{Error, Result};

/// A purchased item in a collection. This is a *reference* to a Bandcamp
/// tralbum record plus, transiently, the owner's signed download page URL
/// when the page exposed one. The signed `download_url` is runtime-only
/// data: it must never be persisted (it expires and is credential-bearing).
#[derive(Debug, Clone, Default)]
pub struct CollectionItem {
    /// Owning account username. Stamped by the caller (the parser is
    /// account-agnostic; the username comes from the `/account` page).
    pub account: String,
    /// Numeric item id (the collection entry id).
    pub item_id: u64,
    /// `album`, `track`, `merch`, … exactly as exposed by the page.
    pub item_type: String,
    /// The tralbum id from `data-tralbumid`. `0` = the page did not
    /// expose one (never substituted from `item_id`).
    pub tralbum_id: u64,
    /// Canonical release URL, only when the item chunk explicitly
    /// contains an `a.item-link` href to an `/album/` or `/track/` path.
    pub canonical_url: Option<String>,
    /// Title (`data-title`, HTML-entity decoded).
    pub title: String,
    /// Artist name. `None` until a verified markup pattern exists:
    /// neither the S12 fixture nor the known sample markup exposes an
    /// artist field inside the item chunk, so none is guessed.
    pub artist: Option<String>,
    /// Signed download page URL (owner view only), transient runtime
    /// data — never persist. `None` = publicly listed reference only.
    pub download_url: Option<String>,
}

/// One parsed collection page response.
#[derive(Debug, Clone, Default)]
pub struct CollectionPage {
    /// Items in page (document) order, newest first as presented.
    pub items: Vec<CollectionItem>,
}

/// Whether the HTML plausibly is a collection page at all, based on
/// verified container markers (`#collection-items`, `.collection-grid`,
/// `li.collection-item-container`) or the presence of item data.
fn looks_like_collection_page(html: &str) -> bool {
    html.contains("id=\"collection-items\"")
        || html.contains("collection-grid")
        || html.contains("collection-item-container")
        || html.contains("data-itemid=\"")
}

/// Parse one collection page response.
///
/// * `Ok` with items — a collection page with entries.
/// * `Ok` with zero items — a **valid empty collection** (collection
///   container present, no entries).
/// * `Err` — not a collection page (login/error/other page), so callers
///   must not treat it as an empty collection.
pub fn parse_collection_page(html: &str) -> Result<CollectionPage> {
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
        // True value only: never substitute item_id (0 = not exposed).
        let tralbum_id = attr(chunk, "data-tralbumid")
            .and_then(|s| s.parse().ok())
            .unwrap_or(0);
        let title = attr(chunk, "data-title").unwrap_or_default();

        // The download link lives in <span class="redownload-item"><a href="...">.
        let download_url = chunk.find("redownload-item").and_then(|p| {
            let tail = &chunk[p..];
            let href = tail.find("href=\"")? + 6;
            let rest = &tail[href..];
            let end = rest.find('"')?;
            Some(html_escape::decode_html_entities(&rest[..end]).into_owned())
        });

        if let Some(item_id) = item_id {
            items.push(CollectionItem {
                account: String::new(),
                item_id,
                item_type,
                tralbum_id,
                canonical_url: canonical_release_url(chunk),
                title,
                artist: None,
                download_url,
            });
        }
        search_from = next;
    }

    if items.is_empty() && !looks_like_collection_page(html) {
        return Err(Error::parse(
            "not a collection page (no collection container or items)",
        ));
    }
    Ok(CollectionPage { items })
}

/// Compatibility wrapper returning just the items of
/// [`parse_collection_page`] (empty vec = valid empty collection).
pub fn parse_collection(html: &str) -> Result<Vec<CollectionItem>> {
    Ok(parse_collection_page(html)?.items)
}

/// Canonical release URL from an explicit
/// `<a class="item-link" href="…/album/…|/track/…">` inside the item
/// chunk. Returns `None` when no such link is present — a URL is never
/// fabricated from numeric ids.
fn canonical_release_url(chunk: &str) -> Option<String> {
    let marker = chunk.find("item-link")?;
    let tag_start = chunk[..marker].rfind('<')?;
    let tag_end = chunk[marker..].find('>')? + marker;
    let tag = &chunk[tag_start..tag_end];
    if !tag.trim_start().starts_with("<a") {
        return None;
    }
    let href = attr(tag, "href")?;
    let href = href.trim();
    let absolute = if let Some(rest) = href.strip_prefix('/') {
        format!("https://bandcamp.com/{rest}")
    } else if href.starts_with("http://") || href.starts_with("https://") {
        href.to_string()
    } else {
        return None;
    };
    // Path must be a release path (.../album/<slug> or .../track/<slug>).
    let path = absolute
        .split_once("://")
        .map(|(_, rest)| rest)
        .and_then(|rest| rest.find('/').map(|i| &rest[i..]))
        .unwrap_or("");
    let path = path.split(['?', '#']).next().unwrap_or(path);
    if path.starts_with("/album/") || path.starts_with("/track/") {
        Some(absolute)
    } else {
        None
    }
}

/// Extract an attribute value `name="value"` from a chunk, with HTML
/// entities decoded.
fn attr(chunk: &str, name: &str) -> Option<String> {
    let needle = format!("{name}=\"");
    let start = chunk.find(&needle)? + needle.len();
    let rest = &chunk[start..];
    let end = rest.find('"')?;
    Some(html_escape::decode_html_entities(&rest[..end]).into_owned())
}

// ---- Stage 5B.3: FanCollection API (ingestion + fresh-link resolver) ----

/// Base URL of the Bandcamp web API used for collection operations.
pub const FAN_COLLECTION_API_BASE: &str = "https://bandcamp.com";

/// `older_than_token` that starts a `collection_items` enumeration at
/// the newest item (live-verified 2026-12-15).
pub const COLLECTION_FIRST_TOKEN: &str = "9999999999::a::";

/// Extract the profile owner's `fan_id` from fan-page HTML: the
/// `"fan_id"` inside the `fan_data` object of the page data blob.
/// Returns `None` when no `fan_data` fan_id is present (other fans'
/// ids elsewhere in the page are never guessed at).
pub fn extract_fan_id(html: &str) -> Option<u64> {
    let pos = html.find("\"fan_data\"")?;
    let window = html.get(pos..pos.saturating_add(4096).min(html.len()))?;
    fan_id_after(window)
}

fn fan_id_after(s: &str) -> Option<u64> {
    let rel = s.find("\"fan_id\"")?;
    let rest = &s[rel + "\"fan_id\"".len()..];
    let rest = rest.trim_start().strip_prefix(':')?.trim_start();
    let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
    if digits.is_empty() {
        None
    } else {
        digits.parse().ok()
    }
}

/// Stable identity of one owned collection entry, as stored in the
/// ledger. `tralbum_id == 0` means "not exposed by the source"
/// (5B.1 semantics: never substituted from `item_id`).
#[derive(Debug, Clone, PartialEq)]
pub struct CollectionIdentity {
    pub item_id: u64,
    pub item_type: String,
    pub tralbum_id: u64,
}

/// Bandcamp tralbum type for an item type (`album`/`package` → `a`,
/// `track` → `t`). Other item types have no tralbum record.
pub fn tralbum_type_for_item_type(item_type: &str) -> Option<&'static str> {
    match item_type {
        "album" | "package" => Some("a"),
        "track" => Some("t"),
        _ => None,
    }
}

/// One `tralbums[]` entry of a `search_items` response, reduced to the
/// stable fields needed for identity matching. No URLs are retained
/// except the public `item_url`.
#[derive(Debug, Clone, PartialEq)]
pub struct TralbumEntry {
    pub item_id: u64,
    pub item_type: String,
    pub tralbum_id: u64,
    pub tralbum_type: String,
    pub sale_item_id: u64,
    pub sale_item_type: String,
    /// Entry title (search context only — never used for matching).
    pub title: String,
    /// Public canonical item URL as exposed by the API (may be empty).
    pub item_url: String,
}

/// One track of a parsed tracklist. Stream file URLs are deliberately
/// discarded at parse time; only the available format names remain.
#[derive(Debug, Clone, PartialEq)]
pub struct TracklistTrack {
    pub id: u64,
    pub title: String,
    pub artist: String,
    /// Track number within the release (0 = not exposed).
    pub track_number: i64,
    /// Duration in seconds (0.0 = not exposed).
    pub duration_secs: f64,
    /// Format keys of the track's `file` map (e.g. `mp3-128`), in
    /// response order. URL values are never retained.
    pub formats: Vec<String>,
}

/// A parsed `search_items` response held in RAM only.
///
/// `redownload_urls` values are signed, expiring links: they exist
/// solely in this struct until handed to the downloader. The manual
/// `Debug` impl redacts them (keys only) so they cannot leak into
/// logs or diagnostics through formatting.
#[derive(Clone, PartialEq)]
pub struct ParsedSearch {
    pub entries: Vec<TralbumEntry>,
    pub redownload_urls: HashMap<String, String>,
    /// Tracklists keyed by `tralbum_type + tralbum_id` (`a…`/`t…`).
    pub tracklists: HashMap<String, Vec<TracklistTrack>>,
}

impl std::fmt::Debug for ParsedSearch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut keys: Vec<&str> = self.redownload_urls.keys().map(String::as_str).collect();
        keys.sort_unstable();
        f.debug_struct("ParsedSearch")
            .field("entries", &self.entries)
            .field("redownload_keys_redacted", &keys)
            .field("tracklists", &self.tracklists)
            .finish()
    }
}

/// Fresh links for one matched collection entry: the transient
/// redownload page URL (RAM only, redacted in `Debug`) plus the
/// matching tracklist, whose stream URLs are never substituted for
/// the redownload link — they have different purposes.
#[derive(Clone, PartialEq)]
pub struct FreshLinks {
    pub redownload_url: String,
    pub tracklist: Option<Vec<TracklistTrack>>,
}

impl std::fmt::Debug for FreshLinks {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FreshLinks")
            .field("redownload_url", &"[redacted]")
            .field("tracklist", &self.tracklist)
            .finish()
    }
}

/// Outcome of resolving fresh download links for one collection entry.
/// Error strings are sanitized by construction (status/kind only —
/// never response bodies or signed URLs).
#[derive(Debug, Clone, PartialEq)]
pub enum FreshLinkOutcome {
    /// Exact stable-id match with a fresh redownload URL.
    Resolved(FreshLinks),
    /// No entry matches the stable identity.
    NotFound,
    /// Several entries match the full stable identity; refusing to
    /// guess by title.
    Ambiguous,
    /// Entry matched, but no (non-empty) redownload URL is exposed
    /// for its sale key (e.g. anonymous/non-owner session).
    FoundNoRedownloadUrl,
    /// HTTP or malformed-response failure (message contains no URLs).
    ApiError(String),
}

fn json_u64(v: &serde_json::Value, key: &str) -> u64 {
    v.get(key).and_then(|x| x.as_u64()).unwrap_or(0)
}

fn json_str(v: &serde_json::Value, key: &str) -> String {
    v.get(key)
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string()
}

fn parse_tracklists(v: Option<&serde_json::Value>) -> HashMap<String, Vec<TracklistTrack>> {
    let mut out = HashMap::new();
    let Some(obj) = v.and_then(|x| x.as_object()) else {
        return out;
    };
    for (key, tracks) in obj {
        let Some(arr) = tracks.as_array() else {
            continue;
        };
        let mut parsed = Vec::with_capacity(arr.len());
        for t in arr {
            let formats = t
                .get("file")
                .and_then(|f| f.as_object())
                .map(|f| f.keys().cloned().collect())
                .unwrap_or_default();
            parsed.push(TracklistTrack {
                id: json_u64(t, "id"),
                title: json_str(t, "title"),
                artist: json_str(t, "artist"),
                track_number: json_u64(t, "track_number") as i64,
                duration_secs: t.get("duration").and_then(|d| d.as_f64()).unwrap_or(0.0),
                formats,
            });
        }
        out.insert(key.clone(), parsed);
    }
    out
}

/// Parse a `search_items` response body. Fails (sanitized protocol
/// error, no body excerpt) when the JSON or `tralbums` array is absent.
pub fn parse_search_items(body: &str) -> Result<ParsedSearch> {
    let v: serde_json::Value = serde_json::from_str(body)
        .map_err(|_| Error::Protocol("search_items: invalid JSON".into()))?;
    let arr = v
        .get("tralbums")
        .and_then(|t| t.as_array())
        .ok_or_else(|| Error::Protocol("search_items: missing tralbums".into()))?;
    let mut entries = Vec::with_capacity(arr.len());
    for e in arr {
        let item_id = json_u64(e, "item_id");
        if item_id == 0 {
            continue;
        }
        entries.push(TralbumEntry {
            item_id,
            item_type: json_str(e, "item_type"),
            tralbum_id: json_u64(e, "tralbum_id"),
            tralbum_type: json_str(e, "tralbum_type"),
            sale_item_id: json_u64(e, "sale_item_id"),
            sale_item_type: json_str(e, "sale_item_type"),
            title: json_str(e, "item_title"),
            item_url: json_str(e, "item_url"),
        });
    }
    let mut redownload_urls = HashMap::new();
    if let Some(obj) = v.get("redownload_urls").and_then(|r| r.as_object()) {
        for (k, val) in obj {
            if let Some(s) = val.as_str() {
                redownload_urls.insert(k.clone(), s.to_string());
            }
        }
    }
    Ok(ParsedSearch {
        entries,
        redownload_urls,
        tracklists: parse_tracklists(v.get("tracklists")),
    })
}

/// Select the fresh links for `identity` inside an already-parsed
/// search response. Matching is by stable identifiers only
/// (`item_id`, `item_type`, `tralbum_type`, and `tralbum_id` unless
/// the stored id is unknown/0); `album_id` and titles are never used,
/// so an album and its standalone track cannot be confused. The
/// redownload key is `sale_item_type + sale_item_id` of the matched
/// entry; the tracklist key is `tralbum_type + tralbum_id`.
pub fn resolve_in_search(parsed: &ParsedSearch, identity: &CollectionIdentity) -> FreshLinkOutcome {
    let Some(want_type) = tralbum_type_for_item_type(&identity.item_type) else {
        return FreshLinkOutcome::NotFound;
    };
    let matches: Vec<&TralbumEntry> = parsed
        .entries
        .iter()
        .filter(|e| {
            e.item_id == identity.item_id
                && e.item_type == identity.item_type
                && e.tralbum_type == want_type
                && (identity.tralbum_id == 0 || e.tralbum_id == identity.tralbum_id)
        })
        .collect();
    match matches.as_slice() {
        [] => FreshLinkOutcome::NotFound,
        [entry] => {
            if entry.sale_item_type.is_empty() || entry.sale_item_id == 0 {
                return FreshLinkOutcome::FoundNoRedownloadUrl;
            }
            let key = format!("{}{}", entry.sale_item_type, entry.sale_item_id);
            match parsed.redownload_urls.get(&key) {
                Some(url) if !url.trim().is_empty() => {
                    let tracklist_key = format!("{}{}", entry.tralbum_type, entry.tralbum_id);
                    FreshLinkOutcome::Resolved(FreshLinks {
                        redownload_url: url.clone(),
                        tracklist: parsed.tracklists.get(&tracklist_key).cloned(),
                    })
                }
                _ => FreshLinkOutcome::FoundNoRedownloadUrl,
            }
        }
        _ => FreshLinkOutcome::Ambiguous,
    }
}

async fn post_json_at(
    client: &Client,
    base: &str,
    path: &str,
    body: serde_json::Value,
    what: &str,
) -> std::result::Result<serde_json::Value, FreshLinkOutcome> {
    let resp = match client
        .post(format!("{base}{path}"))
        .json(&body)
        .send()
        .await
    {
        Ok(r) => r,
        Err(_) => {
            return Err(FreshLinkOutcome::ApiError(format!(
                "{what}: request failed"
            )));
        }
    };
    if !resp.status().is_success() {
        return Err(FreshLinkOutcome::ApiError(format!(
            "{what}: http {}",
            resp.status().as_u16()
        )));
    }
    match resp.json::<serde_json::Value>().await {
        Ok(v) => Ok(v),
        Err(_) => Err(FreshLinkOutcome::ApiError(format!(
            "{what}: invalid response"
        ))),
    }
}

/// Resolve a fresh redownload link for one collection entry via
/// `POST /api/fancollection/1/search_items`, searching by the stored
/// title and matching by stable identifiers. Stateless: every call
/// performs a new search, so an expired link is naturally replaced
/// by re-calling. The result is RAM-only and must be handed straight
/// to the downloader; resolving never mutates stored collection data.
pub async fn resolve_fresh_collection_links(
    client: &Client,
    fan_id: u64,
    identity: &CollectionIdentity,
    title: &str,
) -> FreshLinkOutcome {
    resolve_fresh_collection_links_at(client, FAN_COLLECTION_API_BASE, fan_id, identity, title)
        .await
}

async fn resolve_fresh_collection_links_at(
    client: &Client,
    base: &str,
    fan_id: u64,
    identity: &CollectionIdentity,
    title: &str,
) -> FreshLinkOutcome {
    let body = serde_json::json!({
        "fan_id": fan_id,
        "search_key": title,
        "search_type": "collection",
    });
    let v = match post_json_at(
        client,
        base,
        "/api/fancollection/1/search_items",
        body,
        "search_items",
    )
    .await
    {
        Ok(v) => v,
        Err(e) => return e,
    };
    let text = v.to_string();
    match parse_search_items(&text) {
        Ok(parsed) => resolve_in_search(&parsed, identity),
        Err(_) => FreshLinkOutcome::ApiError("search_items: invalid response".into()),
    }
}

/// One `collection_items` page entry reduced to persistable fields.
/// Signed redownload values and tracklist stream URLs from the
/// response are discarded during parsing (only the exposure boolean
/// derived from redownload-key presence is kept).
#[derive(Debug, Clone, PartialEq)]
pub struct CollectionPageItem {
    pub item_id: u64,
    pub item_type: String,
    pub tralbum_id: u64,
    pub tralbum_type: String,
    pub title: String,
    /// Artist/band name (`band_name`) as exposed by the API
    /// ('' = not exposed). Stable display data, safe to persist.
    pub artist: String,
    /// Stable tracklist fields when the response exposed a
    /// tracklist for this item (`None` = not exposed, keep any
    /// previously stored tracklist). Never contains URLs.
    pub tracks: Option<Vec<TracklistTrack>>,
    /// Explicit public item URL when it is an album/track release
    /// path; empty otherwise (never fabricated from ids).
    pub canonical_url: String,
    /// The owner redownload link was exposed for this entry in the
    /// response (the signed URL itself is never retained).
    pub download_exposed: bool,
}

/// One page of a `collection_items` enumeration.
#[derive(Debug, Clone, PartialEq)]
pub struct CollectionItemsPage {
    pub items: Vec<CollectionPageItem>,
    pub more_available: bool,
    /// Token for the next older page (empty when none was given).
    pub last_token: String,
}

fn release_item_url(url: &str) -> String {
    let path = url
        .split_once("://")
        .map(|(_, rest)| rest)
        .and_then(|rest| rest.find('/').map(|i| &rest[i..]))
        .unwrap_or("");
    let path = path.split(['?', '#']).next().unwrap_or(path);
    if path.starts_with("/album/") || path.starts_with("/track/") {
        url.to_string()
    } else {
        String::new()
    }
}

/// Parse one `collection_items` response body into persistable
/// fields. Signed URL values are dropped here and never reach the
/// returned structs (see [`CollectionPageItem`]).
pub fn parse_collection_items_page(body: &str) -> Result<CollectionItemsPage> {
    let v: serde_json::Value = serde_json::from_str(body)
        .map_err(|_| Error::Protocol("collection_items: invalid JSON".into()))?;
    let arr = v
        .get("items")
        .and_then(|t| t.as_array())
        .ok_or_else(|| Error::Protocol("collection_items: missing items".into()))?;
    let redownload_keys: std::collections::HashSet<String> = v
        .get("redownload_urls")
        .and_then(|r| r.as_object())
        .map(|o| o.keys().cloned().collect())
        .unwrap_or_default();
    let tracklists = parse_tracklists(v.get("tracklists"));
    let mut items = Vec::with_capacity(arr.len());
    for e in arr {
        let item_id = json_u64(e, "item_id");
        if item_id == 0 {
            continue;
        }
        let title = {
            let t = json_str(e, "item_title");
            if t.is_empty() {
                json_str(e, "album_title")
            } else {
                t
            }
        };
        let sale_item_type = json_str(e, "sale_item_type");
        let sale_item_id = json_u64(e, "sale_item_id");
        let download_exposed = !sale_item_type.is_empty()
            && sale_item_id != 0
            && redownload_keys.contains(&format!("{sale_item_type}{sale_item_id}"));
        let tralbum_id = json_u64(e, "tralbum_id");
        let tralbum_type = json_str(e, "tralbum_type");
        let tracks = if tralbum_id != 0 {
            tracklists
                .get(&format!("{tralbum_type}{tralbum_id}"))
                .cloned()
        } else {
            None
        };
        items.push(CollectionPageItem {
            item_id,
            item_type: json_str(e, "item_type"),
            tralbum_id,
            tralbum_type,
            title,
            artist: json_str(e, "band_name"),
            tracks,
            canonical_url: release_item_url(&json_str(e, "item_url")),
            download_exposed,
        });
    }
    Ok(CollectionItemsPage {
        items,
        more_available: v
            .get("more_available")
            .and_then(|m| m.as_bool())
            .unwrap_or(false),
        last_token: json_str(&v, "last_token"),
    })
}

/// Fetch one `collection_items` page (`older_than_token` +
/// `count`). Errors are sanitized (no signed URLs, no body excerpts).
pub async fn fetch_collection_items_page(
    client: &Client,
    fan_id: u64,
    older_than_token: &str,
    count: u32,
) -> Result<CollectionItemsPage> {
    fetch_collection_items_page_at(
        client,
        FAN_COLLECTION_API_BASE,
        fan_id,
        older_than_token,
        count,
    )
    .await
}

async fn fetch_collection_items_page_at(
    client: &Client,
    base: &str,
    fan_id: u64,
    older_than_token: &str,
    count: u32,
) -> Result<CollectionItemsPage> {
    let body = serde_json::json!({
        "fan_id": fan_id,
        "older_than_token": older_than_token,
        "count": count,
    });
    let v = match post_json_at(
        client,
        base,
        "/api/fancollection/1/collection_items",
        body,
        "collection_items",
    )
    .await
    {
        Ok(v) => v,
        Err(FreshLinkOutcome::ApiError(m)) => return Err(Error::Protocol(m)),
        Err(_) => return Err(Error::Protocol("collection_items: request failed".into())),
    };
    parse_collection_items_page(&v.to_string())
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
        // No item-link in this markup: no canonical URL is fabricated.
        assert_eq!(it.canonical_url, None);
    }

    #[test]
    fn item_without_download_has_none() {
        let html =
            r#"<li data-itemid="5" data-itemtype="track" data-tralbumid="5" data-title="X"></li>"#;
        let items = parse_collection(html).unwrap();
        assert_eq!(items[0].download_url, None);
    }

    #[test]
    fn html_entities_decoded_in_attributes() {
        let html = r#"<li data-itemid="7" data-itemtype="album" data-tralbumid="7" data-title="Tom &amp; Jerry &#8212; Live &quot;95&quot;"></li>"#;
        let items = parse_collection(html).unwrap();
        assert_eq!(items[0].title, "Tom & Jerry \u{2014} Live \"95\"");
    }

    #[test]
    fn distinct_item_and_tralbum_ids_preserved() {
        let html = r#"<li data-itemid="111" data-itemtype="album" data-tralbumid="222" data-title="T"></li>"#;
        let items = parse_collection(html).unwrap();
        assert_eq!(items[0].item_id, 111);
        assert_eq!(items[0].tralbum_id, 222);
    }

    #[test]
    fn missing_tralbum_id_is_zero_not_item_id() {
        let html = r#"<li data-itemid="111" data-itemtype="album" data-title="T"></li>"#;
        let items = parse_collection(html).unwrap();
        assert_eq!(items[0].tralbum_id, 0, "unknown, never substituted");
    }

    #[test]
    fn canonical_url_only_from_item_link() {
        let html = r#"<li class="collection-item-container" data-itemid="9" data-itemtype="album" data-tralbumid="99" data-title="Rel">
          <a href="https://someartist.bandcamp.com/album/rel" class="item-link"><div>Rel</div></a>
        </li>"#;
        let items = parse_collection(html).unwrap();
        assert_eq!(
            items[0].canonical_url.as_deref(),
            Some("https://someartist.bandcamp.com/album/rel")
        );
        // A bare artist link or text does not become a canonical URL.
        let html2 = r#"<li data-itemid="9" data-itemtype="album" data-tralbumid="99" data-title="Rel">
          <a href="https://someartist.bandcamp.com/">someartist</a> by Some Artist
        </li>"#;
        let items2 = parse_collection(html2).unwrap();
        assert_eq!(items2[0].canonical_url, None);
        // Artist names are never guessed from unverified markup.
        assert_eq!(items2[0].artist, None);
    }

    #[test]
    fn merch_item_type_preserved_not_misclassified() {
        let html = r#"<li data-itemid="31" data-itemtype="merch" data-title="T-Shirt"></li>"#;
        let items = parse_collection(html).unwrap();
        assert_eq!(items[0].item_type, "merch");
        assert_ne!(items[0].item_type, "album");
        assert_eq!(items[0].canonical_url, None);
        assert_eq!(items[0].download_url, None);
    }

    #[test]
    fn valid_empty_collection_is_explicit_ok() {
        let html = r#"<html><body><div id="collection-items" class="collection-items"><ol class="collection-grid editable"></ol></div></body></html>"#;
        let page = parse_collection_page(html).unwrap();
        assert!(
            page.items.is_empty(),
            "valid empty collection, not an error"
        );
        assert!(parse_collection(html).unwrap().is_empty());
    }

    #[test]
    fn non_collection_page_is_error_not_empty() {
        for html in [
            "<html><body>Please log in</body></html>",
            "<html><body><ol class=\"featured-grid\"></ol></body></html>",
            "",
        ] {
            assert!(
                parse_collection_page(html).is_err(),
                "must not read as empty collection: {html:.40}"
            );
        }
    }

    #[test]
    fn s12_fixture_parses_identity_and_order() {
        let html = include_str!("../tests/fixtures/bandcamp/S12-collection.html");
        let page = parse_collection_page(html).unwrap();
        assert_eq!(page.items.len(), 20);
        assert!(page.items.iter().all(|i| i.item_type == "album"));
        // Fixture property: tralbum ids equal item ids in S12.
        assert!(page.items.iter().all(|i| i.tralbum_id == i.item_id));
        // Public fixture: no owner links, no canonical links, no artists.
        assert!(page.items.iter().all(|i| i.download_url.is_none()));
        assert!(page.items.iter().all(|i| i.canonical_url.is_none()));
        assert!(page.items.iter().all(|i| i.artist.is_none()));
        // Document order preserved (newest first as presented).
        assert_eq!(page.items[0].item_id, 2556591270);
        assert_eq!(page.items[19].item_id, 4032724829);
        // Single entity decode: the sanitized fixture's double-escaped
        // "&amp;amp;" becomes "&amp;" (real pages carry a single "&amp;").
        assert_eq!(page.items[0].title, "Excerpts &amp; Mix");
    }

    // ---- Stage 5B.3: search_items / collection_items ----

    const S16: &str = include_str!("../tests/fixtures/bandcamp/S16-search-items.json");

    fn identity(item_id: u64, item_type: &str, tralbum_id: u64) -> CollectionIdentity {
        CollectionIdentity {
            item_id,
            item_type: item_type.into(),
            tralbum_id,
        }
    }

    #[test]
    fn search_fixture_parses_and_debug_redacts_signed_urls() {
        let parsed = parse_search_items(S16).unwrap();
        assert_eq!(parsed.entries.len(), 4);
        let dios = &parsed.entries[0];
        assert_eq!(dios.item_id, 15047877);
        assert_eq!(dios.item_type, "album");
        assert_eq!(dios.tralbum_id, 15047877);
        assert_eq!(dios.tralbum_type, "a");
        assert_eq!(dios.sale_item_type, "p");
        assert_eq!(dios.sale_item_id, 331298714);
        assert!(parsed.redownload_urls.contains_key("p331298714"));
        assert!(parsed.tracklists.contains_key("a15047877"));
        assert!(parsed.tracklists.contains_key("t2123397625"));
        // Stream formats retained, stream URLs discarded.
        let tl = &parsed.tracklists["a15047877"];
        assert_eq!(tl.len(), 1);
        assert_eq!(tl[0].id, 2123397625);
        assert_eq!(tl[0].formats, vec!["mp3-128".to_string()]);
        // Neither signed redownload URLs nor stream URLs may leak
        // through Debug formatting (logs/diagnostics).
        let dbg = format!("{parsed:?}");
        assert!(!dbg.contains("TESTSECRETVALUE"), "redacted in Debug: {dbg}");
    }

    #[test]
    fn resolve_album_by_stable_identity_and_sale_key() {
        let parsed = parse_search_items(S16).unwrap();
        let out = resolve_in_search(&parsed, &identity(15047877, "album", 15047877));
        let FreshLinkOutcome::Resolved(links) = out else {
            panic!("expected Resolved, got {out:?}");
        };
        // Key built as sale_item_type + sale_item_id = "p331298714".
        assert!(links.redownload_url.contains("sitem_id=331298714"));
        assert!(
            !format!("{links:?}").contains("TESTSECRETVALUE"),
            "FreshLinks Debug redacts the signed URL"
        );
        let tl = links.tracklist.expect("album tracklist selected");
        assert_eq!(tl.len(), 1);
        assert_eq!(tl[0].formats, vec!["mp3-128".to_string()]);
    }

    #[test]
    fn resolve_track_not_confused_with_album_sharing_album_id() {
        let mut parsed = parse_search_items(S16).unwrap();
        // Make the two tracklists distinguishable so the chosen KEY is
        // proven, not just the content: "t…" for the track entry,
        // "a…" for the album entry.
        parsed.tracklists.get_mut("t2123397625").unwrap()[0].title = "TRACKLIST_T".into();
        // Track identity resolves via the track entry + "t…" tracklist…
        let out = resolve_in_search(&parsed, &identity(2123397625, "track", 2123397625));
        let FreshLinkOutcome::Resolved(links) = out else {
            panic!("expected Resolved, got {out:?}");
        };
        assert!(links.redownload_url.contains("sitem_id=2123397625"));
        assert_eq!(links.tracklist.unwrap()[0].title, "TRACKLIST_T");
        // …while the album identity (same album_id family) resolves
        // the album entry and its "a…" tracklist.
        let out = resolve_in_search(&parsed, &identity(15047877, "album", 15047877));
        let FreshLinkOutcome::Resolved(links) = out else {
            panic!("expected Resolved, got {out:?}");
        };
        assert!(links.redownload_url.contains("sitem_id=331298714"));
        assert_eq!(links.tracklist.unwrap()[0].title, "Dios Injusto");
        // Cross traps: numeric ids shared via album_id never match.
        assert_eq!(
            resolve_in_search(&parsed, &identity(15047877, "track", 15047877)),
            FreshLinkOutcome::NotFound,
            "album numeric id must not match as a track"
        );
        assert_eq!(
            resolve_in_search(&parsed, &identity(2123397625, "album", 2123397625)),
            FreshLinkOutcome::NotFound,
            "track numeric id must not match as the album"
        );
    }

    #[test]
    fn duplicate_titles_resolve_by_id_not_title() {
        let parsed = parse_search_items(S16).unwrap();
        // Two different albums both titled "1983": identity picks each
        // one's own sale key; title alone would be ambiguous.
        let a = resolve_in_search(&parsed, &identity(1080021082, "album", 1080021082));
        let b = resolve_in_search(&parsed, &identity(1369877242, "album", 1369877242));
        let (FreshLinkOutcome::Resolved(la), FreshLinkOutcome::Resolved(lb)) = (a, b) else {
            panic!("both duplicates must resolve by identity");
        };
        assert!(la.redownload_url.contains("sitem_id=180948649"));
        assert!(lb.redownload_url.contains("sitem_id=132124417"));
        assert_ne!(la.redownload_url, lb.redownload_url);
        // Two entries with the FULL same stable identity: ambiguous,
        // never guess (and never download from the wrong entry).
        let mut dup = parse_search_items(S16).unwrap();
        let first = dup.entries[0].clone();
        dup.entries.push(first);
        assert_eq!(
            resolve_in_search(&dup, &identity(15047877, "album", 15047877)),
            FreshLinkOutcome::Ambiguous
        );
    }

    #[test]
    fn not_found_and_found_without_redownload_are_distinct() {
        let mut parsed = parse_search_items(S16).unwrap();
        assert_eq!(
            resolve_in_search(&parsed, &identity(424242, "album", 424242)),
            FreshLinkOutcome::NotFound
        );
        // Entry present, sale key absent from redownload_urls
        // (e.g. anonymous session): a distinct outcome, no URL use.
        parsed.redownload_urls.remove("p331298714");
        assert_eq!(
            resolve_in_search(&parsed, &identity(15047877, "album", 15047877)),
            FreshLinkOutcome::FoundNoRedownloadUrl
        );
        // Empty-string URL is likewise "no fresh link", never used.
        let mut parsed = parse_search_items(S16).unwrap();
        parsed
            .redownload_urls
            .insert("p331298714".into(), "  ".into());
        assert_eq!(
            resolve_in_search(&parsed, &identity(15047877, "album", 15047877)),
            FreshLinkOutcome::FoundNoRedownloadUrl
        );
    }

    #[test]
    fn unknown_stored_tralbum_id_wildcards_but_type_stays_strict() {
        let parsed = parse_search_items(S16).unwrap();
        // Stored tralbum_id 0 (source never exposed it): item_id +
        // item_type + tralbum_type still pin the entry uniquely.
        let out = resolve_in_search(&parsed, &identity(15047877, "album", 0));
        assert!(matches!(out, FreshLinkOutcome::Resolved(_)));
        // Same numeric id with the WRONG type must not wildcard-match.
        assert_eq!(
            resolve_in_search(&parsed, &identity(15047877, "track", 0)),
            FreshLinkOutcome::NotFound
        );
        // Merch/other types have no tralbum record to match.
        assert_eq!(
            resolve_in_search(&parsed, &identity(15047877, "merch", 0)),
            FreshLinkOutcome::NotFound
        );
    }

    #[test]
    fn collection_items_page_parse_drops_signed_urls() {
        let body = r#"{
          "items": [
            {"item_id": 111, "item_type": "album", "tralbum_id": 111, "tralbum_type": "a",
             "sale_item_id": 222, "sale_item_type": "p", "item_title": "Alb", "band_name": "Band A",
             "item_url": "https://x.bandcamp.com/album/alb"},
            {"item_id": 333, "item_type": "track", "tralbum_id": 333, "tralbum_type": "t",
             "sale_item_id": 444, "sale_item_type": "t", "album_title": "Alb",
             "item_url": "https://x.bandcamp.com/track/alb-1"}
          ],
          "more_available": true,
          "last_token": "999:111:a::",
          "tracklists": {"a111": [{"id": 333, "title": "Song One", "artist": "Band A", "track_number": 1, "duration": 201.5, "file": {"mp3-128": ["https://t/stream/PAGESECRET"]}}]},
          "redownload_urls": {"p222": "https://bandcamp.com/download?sig=PAGESECRET"}
        }"#;
        let page = parse_collection_items_page(body).unwrap();
        assert!(page.more_available);
        assert_eq!(page.last_token, "999:111:a::");
        assert_eq!(page.items.len(), 2);
        assert_eq!(page.items[0].title, "Alb");
        assert_eq!(page.items[0].artist, "Band A");
        let tracks = page.items[0].tracks.as_ref().expect("tracklist exposed");
        assert_eq!(tracks.len(), 1);
        assert_eq!(tracks[0].id, 333);
        assert_eq!(tracks[0].title, "Song One");
        assert_eq!(tracks[0].artist, "Band A");
        assert_eq!(tracks[0].track_number, 1);
        assert_eq!(tracks[0].duration_secs, 201.5);
        assert_eq!(tracks[0].formats, vec!["mp3-128".to_string()]);
        assert!(page.items[1].tracks.is_none(), "no t333 tracklist exposed");
        assert_eq!(
            page.items[0].canonical_url,
            "https://x.bandcamp.com/album/alb"
        );
        assert!(page.items[0].download_exposed);
        assert_eq!(page.items[1].title, "Alb", "album_title fallback");
        assert_eq!(
            page.items[1].canonical_url,
            "https://x.bandcamp.com/track/alb-1"
        );
        assert!(
            !page.items[1].download_exposed,
            "no redownload key for t444"
        );
        let dbg = format!("{page:?}");
        assert!(
            !dbg.contains("PAGESECRET"),
            "signed URLs never retained: {dbg}"
        );
        // Malformed bodies are sanitized protocol errors.
        let err = parse_collection_items_page("{\"items\":").unwrap_err();
        assert!(!err.to_string().contains("PAGESECRET"));
        assert!(parse_collection_items_page("{}").is_err());
    }

    #[test]
    fn extract_fan_id_prefers_fan_data_owner() {
        let html = r#"{"fan_id":111,"x":1} <div data-blob="{&quot;fan_data&quot;:{&quot;fan_id&quot;:82985,&quot;username&quot;:&quot;greg&quot;}}">"#;
        // The blob is entity-escaped in real pages; extraction runs on
        // the decoded text the worker sees after its &quot; replace,
        // so test both shapes.
        assert_eq!(extract_fan_id(&html.replace("&quot;", "\"")), Some(82985));
        assert_eq!(extract_fan_id(r#"{"fan_data":{"fan_id": 42}}"#), Some(42));
        assert_eq!(extract_fan_id("<html>no fan here</html>"), None);
        // A bare fan_id without fan_data context is never guessed.
        assert_eq!(extract_fan_id(r#"{"fan_id":111}"#), None);
    }

    /// Minimal one-shot HTTP server for FanCollection API tests:
    /// records request bodies, replies via `handler(count, body)`.
    async fn start_api_server<F>(
        handler: F,
    ) -> (String, std::sync::Arc<std::sync::Mutex<Vec<String>>>)
    where
        F: Fn(usize, &str) -> (u16, String) + Send + Sync + 'static,
    {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let bodies = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let recorded = bodies.clone();
        let handler = std::sync::Arc::new(handler);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            loop {
                let Ok((mut sock, _)) = listener.accept().await else {
                    break;
                };
                let recorded = recorded.clone();
                let handler = handler.clone();
                tokio::spawn(async move {
                    let mut buf = Vec::new();
                    let mut chunk = [0u8; 4096];
                    // Read headers, then exactly Content-Length body.
                    let header_end = loop {
                        match sock.read(&mut chunk).await {
                            Ok(0) | Err(_) => return,
                            Ok(n) => {
                                buf.extend_from_slice(&chunk[..n]);
                                if let Some(p) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                                    break p + 4;
                                }
                            }
                        }
                    };
                    let head = String::from_utf8_lossy(&buf[..header_end]).to_string();
                    let len: usize = head
                        .lines()
                        .find_map(|l| {
                            l.to_ascii_lowercase()
                                .strip_prefix("content-length:")
                                .and_then(|v| v.trim().parse().ok())
                        })
                        .unwrap_or(0);
                    while buf.len() < header_end + len {
                        match sock.read(&mut chunk).await {
                            Ok(0) | Err(_) => break,
                            Ok(n) => buf.extend_from_slice(&chunk[..n]),
                        }
                    }
                    let body = String::from_utf8_lossy(&buf[header_end..]).to_string();
                    let (status, text) = {
                        let mut b = recorded.lock().unwrap();
                        b.push(body.clone());
                        let i = b.len() - 1;
                        handler(i, &body)
                    };
                    let resp = format!(
                        "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}",
                        text.len()
                    );
                    let _ = sock.write_all(resp.as_bytes()).await;
                });
            }
        });
        (format!("http://{addr}"), bodies)
    }

    #[tokio::test]
    async fn resolver_re_searches_for_a_fresh_link_each_call() {
        let (base, bodies) = start_api_server(|n, _| {
            // Each response carries a DIFFERENT signed URL, mimicking
            // expiry + re-issuance between calls.
            (
                200,
                S16.replace("sig=TESTSECRETVALUE", &format!("sig=FRESH{n}")),
            )
        })
        .await;
        let client = reqwest::Client::new();
        let id = identity(15047877, "album", 15047877);
        let o1 =
            resolve_fresh_collection_links_at(&client, &base, 82985, &id, "Dios Injusto").await;
        let o2 =
            resolve_fresh_collection_links_at(&client, &base, 82985, &id, "Dios Injusto").await;
        let (FreshLinkOutcome::Resolved(l1), FreshLinkOutcome::Resolved(l2)) = (o1, o2) else {
            panic!("both calls must resolve");
        };
        assert!(l1.redownload_url.contains("sig=FRESH0"));
        assert!(
            l2.redownload_url.contains("sig=FRESH1"),
            "second call re-searched"
        );
        assert_ne!(l1.redownload_url, l2.redownload_url);
        assert!(!format!("{l1:?}").contains("FRESH"));
        let bodies = bodies.lock().unwrap();
        assert_eq!(bodies.len(), 2);
        for b in bodies.iter() {
            assert!(b.contains("\"fan_id\":82985"), "account fan_id used: {b}");
            assert!(
                b.contains("\"search_key\":\"Dios Injusto\""),
                "stored title used: {b}"
            );
            assert!(b.contains("\"search_type\":\"collection\""), "{b}");
        }
    }

    #[tokio::test]
    async fn resolver_api_errors_are_sanitized() {
        let (base, _) = start_api_server(|_, _| {
            (
                500,
                "{\"error\":\"https://bandcamp.com/download?sig=ERRORSECRET\"}".into(),
            )
        })
        .await;
        let client = reqwest::Client::new();
        let out = resolve_fresh_collection_links_at(
            &client,
            &base,
            82985,
            &identity(15047877, "album", 15047877),
            "Dios Injusto",
        )
        .await;
        let FreshLinkOutcome::ApiError(msg) = out else {
            panic!("expected ApiError, got {out:?}");
        };
        assert!(msg.contains("500"), "{msg}");
        assert!(
            !msg.contains("ERRORSECRET"),
            "no signed URL in errors: {msg}"
        );
    }

    #[tokio::test]
    async fn collection_items_http_page_posts_token_and_count() {
        let (base, bodies) = start_api_server(|_, _| {
            (
                200,
                r#"{"items":[{"item_id":111,"item_type":"album","tralbum_id":111,"tralbum_type":"a","sale_item_id":222,"sale_item_type":"p","item_title":"Alb","item_url":"https://x.bandcamp.com/album/alb"}],
                   "more_available":true,"last_token":"999:111:a::",
                   "redownload_urls":{"p222":"https://bandcamp.com/download?sig=PAGESECRET"}}"#
                    .to_string(),
            )
        })
        .await;
        let client = reqwest::Client::new();
        let page =
            fetch_collection_items_page_at(&client, &base, 82985, COLLECTION_FIRST_TOKEN, 100)
                .await
                .unwrap();
        assert_eq!(page.items.len(), 1);
        assert!(page.items[0].download_exposed);
        assert!(page.more_available);
        assert_eq!(page.last_token, "999:111:a::");
        assert!(!format!("{page:?}").contains("PAGESECRET"));
        let bodies = bodies.lock().unwrap();
        assert_eq!(bodies.len(), 1);
        assert!(bodies[0].contains("\"fan_id\":82985"), "{}", bodies[0]);
        assert!(bodies[0].contains("9999999999::a::"), "{}", bodies[0]);
        assert!(bodies[0].contains("\"count\":100"), "{}", bodies[0]);
    }
}
