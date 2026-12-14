//! Album / track page parsing.
//!
//! A Bandcamp album or track page embeds its data in two places:
//!
//! 1. `<script data-tralbum="{...}">` — the "tralbum" JSON (tracks, art id, …).
//! 2. `<script type="application/ld+json">{...}</script>` — schema.org metadata
//!    (description, credits, licence, offers/price).
//!
//! The album-level quality is unreliable, so per-track quality is read from the
//! track's own `file`/quality hints where available; otherwise it is left
//! unknown and the album shows a derived range (see `model::QualityRange`).

use serde_json::Value;

use crate::error::{Error, Result};
use crate::model::{
    AcquisitionKind, Artwork, LicenceKind, License, PackageInfo, Quality, ReleaseKind, Track,
};

/// The high-level kind of a parsed page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PageKind {
    Album,
    Track,
    /// Merch/product listing — not a release (parser rejects these).
    Merch,
    /// Anything else that is not a release page (parser rejects these).
    Unsupported,
}

/// A raw track as it appears in `trackinfo`, before enrichment.
#[derive(Debug, Clone)]
pub struct RawTrack {
    pub number: u32,
    pub title: String,
    pub duration_secs: f64,
    pub stream_url: Option<String>,
    pub art_id: Option<u64>,
    pub lyrics: Option<String>,
    pub quality: Quality,
    /// The track's own page path (e.g. `/track/soul-of-the-sea`), if any.
    pub title_link: Option<String>,
    /// Whether this track is individually downloadable for free.
    pub has_free_download: bool,
    // ---- Stage 3B raw payload facts (preserved, no guessing) ----
    pub track_id: Option<u64>,
    pub artist: Option<String>,
    /// Raw `license_type` integer (undocumented enum; never mapped here).
    pub license_type: Option<i64>,
    pub track_license_id: Option<i64>,
    /// ld+json per-track `copyrightNotice`, matched by position/@id.
    pub copyright_notice: Option<String>,
    /// Raw `streaming` flag value when present.
    pub streaming_flag: Option<i64>,
    /// Payload `is_downloadable` (official download evidence).
    pub official_download: Option<bool>,
    pub has_info: bool,
    pub album_preorder: bool,
    pub unreleased_track: bool,
}

/// The parsed album/track page.
#[derive(Debug, Clone)]
pub struct AlbumPage {
    pub kind: PageKind,
    pub release_kind: ReleaseKind,
    pub id: u64,
    pub artist: String,
    pub title: String,
    pub url: String,
    pub release_date: Option<String>,
    pub art_id: Option<u64>,
    pub description: Option<String>,
    pub credits: Option<String>,
    pub keywords: Vec<String>,
    pub license: Option<License>,
    pub is_free: bool,
    /// Price advertised (0.0 = free / name-your-price).
    pub price: Option<f64>,
    /// The no-email free download page, if any.
    pub free_download_page: Option<String>,
    pub has_audio: bool,
    pub is_purchased: bool,
    pub tracks: Vec<RawTrack>,
    // ---- Stage 3B payload facts ----
    pub price_currency: Option<String>,
    pub min_price: Option<f64>,
    pub digital_offer_id: Option<String>,
    pub minimum_price: Option<f64>,
    pub minimum_price_nonzero: Option<f64>,
    pub acquisition: AcquisitionKind,
    /// Raw buy-area wording evidence ("name your price" / "or more").
    pub buy_marker: Option<String>,
    pub is_preorder: bool,
    pub subscriber_only: bool,
    /// ld+json album `copyrightNotice`.
    pub copyright_notice: Option<String>,
    pub licence_kind: LicenceKind,
    /// Album text explicitly delegates licensing to individual tracks.
    pub license_delegates_to_tracks: bool,
    /// Physical packages attached to this release (separate products).
    pub packages: Vec<PackageInfo>,
    /// Hidden/unlisted-content hint sentence from album text, if any.
    pub hidden_track_hint: Option<String>,
}

/// Extract the `data-tralbum` JSON object from the HTML, HTML-unescaping it.
fn extract_tralbum(html: &str) -> Result<Value> {
    const START: &str = "data-tralbum=\"";
    let start = html
        .find(START)
        .ok_or_else(|| Error::parse("no data-tralbum attribute found"))?;
    let json_start = start + START.len();
    let rest = &html[json_start..];
    // The attribute value ends at the next `"`. JSON is HTML-escaped inside.
    let end = rest
        .find('"')
        .ok_or_else(|| Error::parse("unterminated data-tralbum attribute"))?;
    let raw = &rest[..end];
    let unescaped = html_escape::decode_html_entities(raw);
    let value: Value = serde_json::from_str(&unescaped)
        .map_err(|e| Error::parse(format!("invalid data-tralbum json: {e}")))?;
    Ok(value)
}

/// Extract the first `application/ld+json` script from the HTML.
fn extract_ld_json(html: &str) -> Option<Value> {
    const NEEDLE: &str = "application/ld+json";
    let idx = html.find(NEEDLE)?;
    let rest = &html[idx..];
    let gt = rest.find('>')?;
    let after = &rest[gt + 1..];
    let end = after.find("</script>")?;
    let body = after[..end].trim();
    serde_json::from_str(body).ok()
}

/// Fix the known Bandcamp JSON bug where a `url` is split as `"x" + "/album/y"`.
fn fix_json_quoting(s: &str) -> String {
    // Pattern:  " + "  between two string fragments → concatenate.
    let mut out = s.to_string();
    // Repeatedly remove `" + "` joins inside the JSON string values.
    while let Some(pos) = out.find("\" + \"") {
        out.replace_range(pos..pos + 5, "");
    }
    out
}

fn get_str(v: &Value, key: &str) -> Option<String> {
    v.get(key)?.as_str().map(|s| s.to_string())
}

fn parse_quality_from_track(t: &Value) -> Quality {
    // Some pages advertise e.g. "sampling_rate": 44100, "bit_depth": 16.
    let sr = t
        .get("sampling_rate")
        .and_then(|v| v.as_u64())
        .map(|v| v as u32)
        .or_else(|| {
            t.get("sample_rate")
                .and_then(|v| v.as_u64())
                .map(|v| v as u32)
        });
    let bd = t
        .get("bit_depth")
        .and_then(|v| v.as_u64())
        .map(|v| v as u8)
        .or_else(|| t.get("bits").and_then(|v| v.as_u64()).map(|v| v as u8));
    Quality {
        sample_rate_hz: sr,
        bit_depth: bd,
    }
}

/// Find the release object that carries this page's offer/price.
///
/// The album-level offer lives in `albumRelease[]` (entry whose `@id` matches the
/// page). For a track page the album release is under `inAlbum.albumRelease`.
fn find_release_offer<'a>(ld: &'a Value, page_id: &str) -> Option<&'a Value> {
    let arr = ld
        .get("albumRelease")
        .and_then(|v| v.as_array())
        .or_else(|| {
            ld.get("inAlbum")
                .and_then(|a| a.get("albumRelease"))
                .and_then(|v| v.as_array())
        })?;
    // Prefer the entry whose @id matches this page.
    if !page_id.is_empty() {
        if let Some(o) = arr
            .iter()
            .find(|o| o.get("@id").and_then(|v| v.as_str()) == Some(page_id))
        {
            return Some(o);
        }
    }
    // Otherwise the first entry that has an offers.price.
    arr.iter()
        .find(|o| o.get("offers").and_then(|x| x.get("price")).is_some())
}

/// Classify licence evidence WITHOUT guessing undocumented enums:
/// explicit "All Rights Reserved" -> Copyright; "Attribution..." notices
/// or a scoped CC URL -> CreativeCommons; anything else -> Unknown.
/// The raw `license_type` integer is never consulted here.
pub(crate) fn licence_kind_from_notice(notice: Option<&str>, has_cc_url: bool) -> LicenceKind {
    match notice {
        Some(n) if n.eq_ignore_ascii_case("All Rights Reserved") => LicenceKind::Copyright,
        Some(n) if n.to_lowercase().starts_with("attribution") => LicenceKind::CreativeCommons,
        Some(n) if n.eq_ignore_ascii_case("Various") => LicenceKind::Various,
        _ if has_cc_url => LicenceKind::CreativeCommons,
        _ => LicenceKind::Unknown,
    }
}

/// Scoped licence detection (Stage 3B): only evidence belonging to this
/// page's own release is used — the ld+json `license` field, or a Creative
/// Commons URL adjacent to this page's own "some rights reserved" licence
/// anchor. Arbitrary first-CC-URL scanning of the whole HTML (which could
/// pick up other releases' licences from rails/recommendations) is gone.
fn detect_license(ld: &Value, text: &str) -> Option<License> {
    if let Some(lic) = ld.get("license") {
        let url = lic.as_str().map(|s| s.to_string()).or_else(|| {
            lic.get("@id")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string())
        });
        if let Some(url) = url {
            if url.contains("creativecommons.org") {
                return Some(License {
                    name: cc_name(&url),
                    url,
                });
            }
        }
    }
    // Scoped scan: CC URL within ±600 chars of a "some rights reserved"
    // licence anchor belonging to this page.
    let lower = text.to_lowercase();
    let mut from = 0usize;
    while let Some(rel) = lower[from..].find("some rights reserved") {
        let pos = from + rel;
        let lo = pos.saturating_sub(600);
        let hi = (pos + 600).min(text.len());
        let window = &text[lo..hi];
        if let Some(cp) = window.find("creativecommons.org/licenses/") {
            let tail = &window[cp..];
            let end = tail
                .find(|c: char| c.is_whitespace() || c == '"' || c == '<' || c == '&')
                .unwrap_or(tail.len());
            let url = format!("https://{}", &tail[..end]);
            return Some(License {
                name: cc_name(&url),
                url,
            });
        }
        from = pos + "some rights reserved".len();
    }
    None
}

/// Per-track ld+json copyright notices, in track order when countable,
/// else keyed by track page URL suffix for matching.
fn ld_track_notices(ld: &Value) -> Vec<(Option<String>, Option<String>)> {
    let mut out = Vec::new();
    if let Some(items) = ld
        .get("track")
        .and_then(|t| t.get("itemListElement"))
        .and_then(|v| v.as_array())
    {
        for it in items {
            if let Some(item) = it.get("item") {
                out.push((
                    item.get("mainEntityOfPage")
                        .and_then(|v| v.as_str())
                        .map(|s| s.to_string()),
                    item.get("copyrightNotice")
                        .and_then(|v| v.as_str())
                        .map(|s| s.to_string()),
                ));
            }
        }
    }
    out
}

/// Whether album text explicitly delegates licensing to individual tracks.
fn detect_delegation(texts: &[&str]) -> bool {
    let joined = texts.join("\n").to_lowercase();
    joined.contains("individual track")
        || joined.contains("license terms for track")
        || joined.contains("licensed under the creative commons") && joined.contains("except track")
}

/// First sentence mentioning hidden/unlisted content (hint only).
fn hidden_hint(texts: &[&str]) -> Option<String> {
    for text in texts {
        for sentence in text.split(". ") {
            let s = sentence.trim();
            let low = s.to_lowercase();
            if low.contains("hidden") || low.contains("unlisted") {
                let clipped: String = s.chars().take(240).collect();
                if !clipped.is_empty() {
                    return Some(clipped);
                }
            }
        }
    }
    None
}

/// Raw buy-area wording evidence from the album's own buy button
/// (first `buyItemNyp` marker in page order): "name your price" or
/// "or more" (PWYW with minimum). Returned verbatim (tags stripped).
fn buy_marker(html: &str) -> Option<String> {
    let idx = html.find("buyItemNyp")?;
    let after = &html[idx..];
    let text: String = after
        .chars()
        .take(400)
        .filter(|c| *c != '<' && *c != '>')
        .collect();
    let cleaned = text
        .replace("&nbsp;", " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let low = cleaned.to_lowercase();
    if low.contains("name your price") {
        Some("name your price".to_string())
    } else if low.contains("or more") {
        Some("or more".to_string())
    } else {
        None
    }
}

/// Parse `tralbum.packages[]` into physical-product structures, joining
/// ld+json offer evidence by package id (`#p<id>` offer urls).
fn parse_packages(tralbum: &Value, ld: &Value) -> Vec<PackageInfo> {
    let Some(arr) = tralbum.get("packages").and_then(|v| v.as_array()) else {
        return Vec::new();
    };
    // Map ld offers by trailing package fragment.
    let mut offer_by_pkg: std::collections::HashMap<String, &Value> =
        std::collections::HashMap::new();
    if let Some(rels) = ld.get("albumRelease").and_then(|v| v.as_array()) {
        for e in rels {
            if let Some(id) = e.get("@id").and_then(|v| v.as_str()) {
                if let Some(frag) = id.rsplit("#p").next() {
                    if frag != id {
                        offer_by_pkg.insert(frag.to_string(), e);
                    }
                }
            }
        }
    }
    let mut out = Vec::new();
    for pkg in arr {
        let id = pkg.get("id").and_then(|v| v.as_u64()).unwrap_or(0);
        let offer = offer_by_pkg.get(&id.to_string()).copied();
        let offer_obj = offer.and_then(|e| e.get("offers"));
        let includes_digital = offer_obj
            .and_then(|o| o.get("additionalProperty"))
            .and_then(|v| v.as_array())
            .map(|props| {
                props.iter().any(|p| {
                    p.get("name").and_then(|v| v.as_str()) == Some("includes_digital_download")
                        && p.get("value").and_then(|v| v.as_bool()) == Some(true)
                })
            })
            .unwrap_or(false);
        let download_has_audio = pkg
            .get("download_has_audio")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let download_id_raw = pkg.get("download_id").and_then(|v| v.as_u64()).unwrap_or(0);
        let quantity = pkg
            .get("quantity_available")
            .and_then(|v| v.as_i64())
            .or_else(|| {
                pkg.get("quantity_available")
                    .and_then(|v| v.as_u64())
                    .map(|n| n as i64)
            });
        let sold_out = quantity == Some(0)
            || offer_obj
                .and_then(|o| o.get("availability"))
                .and_then(|v| v.as_str())
                .map(|a| a.contains("SoldOut"))
                .unwrap_or(false);
        let artwork_ids: Vec<u64> = pkg
            .get("arts")
            .and_then(|v| v.as_array())
            .map(|arts| {
                arts.iter()
                    .filter_map(|a| a.get("id").and_then(|v| v.as_u64()))
                    .collect()
            })
            .unwrap_or_default();
        out.push(PackageInfo {
            id,
            type_name: pkg
                .get("type_name")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string(),
            title: pkg
                .get("title")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string(),
            price: pkg.get("price").and_then(|v| v.as_f64()).or_else(|| {
                offer_obj
                    .and_then(|o| o.get("price"))
                    .and_then(|v| v.as_f64())
            }),
            currency: pkg
                .get("currency")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string())
                .or_else(|| {
                    offer_obj
                        .and_then(|o| o.get("priceCurrency"))
                        .and_then(|v| v.as_str())
                        .map(|s| s.to_string())
                }),
            quantity_available: quantity,
            sold_out,
            edition_size: pkg.get("edition_size").and_then(|v| {
                v.as_str()
                    .map(|s| s.to_string())
                    .or_else(|| v.as_u64().map(|n| n.to_string()))
            }),
            includes_digital_download: includes_digital
                || (download_has_audio && download_id_raw > 0),
            download_has_audio,
            download_id: (download_id_raw > 0).then_some(download_id_raw),
            download_url: pkg
                .get("download_url")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
                .map(|s| s.to_string()),
            download_title: pkg
                .get("download_title")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string()),
            download_track_count: pkg
                .get("download_track_count")
                .and_then(|v| v.as_u64())
                .map(|n| n as u32),
            download_is_preorder: pkg
                .get("download_is_preorder")
                .and_then(|v| v.as_bool())
                .unwrap_or(false),
            artwork_ids,
            subscriber_only: pkg
                .get("subscriber_only")
                .and_then(|v| v.as_bool())
                .unwrap_or(false),
        });
    }
    out
}

/// Derive a human name like `CC BY-NC-ND 4.0` from a CC URL.
fn cc_name(url: &str) -> String {
    // e.g. https://creativecommons.org/licenses/by-nc-nd/4.0/
    let mut name = String::from("CC");
    let tail = url.split("/licenses/").nth(1).unwrap_or("");
    let parts: Vec<&str> = tail.split('/').filter(|s| !s.is_empty()).collect();
    if let Some(code) = parts.first() {
        for clause in code.split('-') {
            name.push(' ');
            name.push_str(&clause.to_uppercase());
        }
    }
    if let Some(ver) = parts.get(1) {
        name.push(' ');
        name.push_str(ver);
    }
    name
}

/// Parse an album or track page's HTML into an [`AlbumPage`].
pub fn parse_album_page(html: &str) -> Result<AlbumPage> {
    let tralbum_raw = extract_tralbum(html)?;
    let tralbum = if let Some(s) = tralbum_raw.as_str() {
        // Rare: the attribute holds a JSON string that itself needs parsing.
        let fixed = fix_json_quoting(s);
        serde_json::from_str::<Value>(&fixed)
            .map_err(|e| Error::parse(format!("invalid nested tralbum json: {e}")))?
    } else {
        tralbum_raw
    };

    let ld = extract_ld_json(html).unwrap_or(Value::Null);

    // Page-kind guard (Stage 3B §6): merch/product listings and other
    // non-release pages must never parse as an empty Album. Bandcamp
    // merch pages carry a stub tralbum ({"url": ...} only).
    let has_current = tralbum.get("current").is_some();
    let has_trackinfo = tralbum.get("trackinfo").is_some();
    let page_url = get_str(&tralbum, "url").unwrap_or_default();
    if !has_current && !has_trackinfo {
        return Err(Error::parse(
            "unsupported page: merch/product listing or non-release page (not an album)",
        ));
    }
    if page_url.contains("/merch") {
        return Err(Error::parse(
            "unsupported page: merch/product listing (not a release)",
        ));
    }

    let current = tralbum.get("current").cloned().unwrap_or(Value::Null);
    let item_type = get_str(&current, "type")
        .or_else(|| get_str(&tralbum, "item_type"))
        .unwrap_or_else(|| "album".to_string());
    let release_kind = ReleaseKind::parse(&item_type).unwrap_or(ReleaseKind::Album);
    let kind = match release_kind {
        ReleaseKind::Track => PageKind::Track,
        ReleaseKind::Album => PageKind::Album,
    };

    let id = current
        .get("id")
        .and_then(|v| v.as_u64())
        .or_else(|| tralbum.get("id").and_then(|v| v.as_u64()))
        .unwrap_or(0);

    let artist = get_str(&tralbum, "artist")
        .or_else(|| {
            ld.get("byArtist")
                .and_then(|a| a.get("@name"))
                .and_then(|v| v.as_str())
                .map(String::from)
        })
        .unwrap_or_default();

    let title = get_str(&current, "title")
        .or_else(|| get_str(&ld, "name"))
        .unwrap_or_default();

    let url = get_str(&tralbum, "url")
        .or_else(|| ld.get("@id").and_then(|v| v.as_str()).map(String::from))
        .unwrap_or_default();

    let release_date = get_str(&current, "release_date")
        .or_else(|| get_str(&tralbum, "album_release_date"))
        .or_else(|| get_str(&current, "publish_date"))
        .map(|d| crate::pattern::clean_date(&d))
        .filter(|d| !d.is_empty());

    let art_id = tralbum.get("art_id").and_then(|v| v.as_u64());

    let description = get_str(&ld, "description").or_else(|| get_str(&current, "about"));
    let credits = get_str(&ld, "creditText");

    let keywords = ld
        .get("keywords")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default();

    // Price / free detection. The album-level offer lives in
    // `albumRelease[]` (the entry whose `@id` matches this page), not at the
    // root. For a track page, the relevant release is under `inAlbum`.
    let page_id = ld.get("@id").and_then(|v| v.as_str()).unwrap_or("");
    let release_obj = find_release_offer(&ld, page_id);
    let price = release_obj
        .as_ref()
        .and_then(|o| o.get("offers"))
        .and_then(|o| o.get("price"))
        .and_then(|v| v.as_f64())
        .or_else(|| {
            ld.get("offers")
                .and_then(|o| o.get("price"))
                .and_then(|v| v.as_f64())
        });
    let offer_obj = release_obj
        .as_ref()
        .and_then(|o| o.get("offers"))
        .or_else(|| ld.get("offers"));
    let price_currency = offer_obj
        .and_then(|o| o.get("priceCurrency"))
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());
    let min_price = offer_obj
        .and_then(|o| o.get("priceSpecification"))
        .and_then(|ps| ps.get("minPrice"))
        .and_then(|v| v.as_f64());
    let digital_offer_id = release_obj
        .as_ref()
        .and_then(|o| o.get("@id"))
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
        .filter(|_| offer_obj.is_some());
    let minimum_price = current.get("minimum_price").and_then(|v| v.as_f64());
    let minimum_price_nonzero = current
        .get("minimum_price_nonzero")
        .and_then(|v| v.as_f64());
    let buy_marker = buy_marker(html);
    let acquisition = if digital_offer_id.is_none() && price.is_none() {
        AcquisitionKind::None
    } else if buy_marker.as_deref() == Some("name your price") {
        AcquisitionKind::PayWhatYouWant {
            min: minimum_price.or(min_price).or(price),
        }
    } else if buy_marker.as_deref() == Some("or more") {
        AcquisitionKind::PayWhatYouWant {
            min: price.or(min_price),
        }
    } else if price == Some(0.0) {
        AcquisitionKind::Free
    } else if price.is_some() {
        AcquisitionKind::FixedPrice
    } else {
        AcquisitionKind::Unknown
    };
    let is_preorder = tralbum
        .get("is_preorder")
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
        || tralbum
            .get("album_is_preorder")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
    let subscriber_only = tralbum
        .get("tralbum_subscriber_only")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let copyright_notice = ld
        .get("copyrightNotice")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());
    let about_text = get_str(&current, "about").unwrap_or_default();
    let credits_text = ld.get("creditText").and_then(|v| v.as_str()).unwrap_or("");
    let delegation_texts: Vec<&str> = vec![
        description.as_deref().unwrap_or(""),
        about_text.as_str(),
        credits_text,
    ];
    let license_delegates_to_tracks = detect_delegation(&delegation_texts);
    let hidden_track_hint = hidden_hint(&delegation_texts);
    let packages = parse_packages(&tralbum, &ld);
    let free_download_page = current
        .get("freeDownloadPage")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let is_free = free_download_page.is_some()
        || price == Some(0.0)
        || current
            .get("is_free")
            .and_then(|v| v.as_bool())
            .unwrap_or(false)
        || tralbum
            .get("is_free")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
    let has_audio = current
        .get("hasAudio")
        .and_then(|v| v.as_bool())
        .unwrap_or(true);
    let is_purchased = current
        .get("is_purchased")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);

    let license = detect_license(&ld, html);
    let licence_kind = if license_delegates_to_tracks {
        LicenceKind::SeeIndividualTracks
    } else {
        licence_kind_from_notice(copyright_notice.as_deref(), license.is_some())
    };

    // Tracks.
    let mut tracks = Vec::new();
    if let Some(arr) = tralbum.get("trackinfo").and_then(|v| v.as_array()) {
        let track_count = arr.len() as u32;
        for (i, t) in arr.iter().enumerate() {
            let file = t.get("file");
            let stream_url = file
                .and_then(|f| f.get("mp3-128"))
                .and_then(|v| v.as_str())
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .map(|s| {
                    if s.starts_with("//") {
                        format!("https:{s}")
                    } else {
                        s
                    }
                });
            let raw_track_num = t
                .get("track_num")
                .and_then(|v| v.as_u64())
                .map(|n| n as u32);
            // Preserve explicit Bandcamp numbers exactly (Stage 3B §1):
            // never renumber to close gaps or fit the array length.
            // Only a missing/invalid number falls back to position.
            let _ = track_count;
            let number = match raw_track_num {
                Some(n) if n >= 1 => n,
                _ => (i as u32) + 1,
            };
            let track_art = t.get("art_id").and_then(|v| v.as_u64());
            let lyrics = get_str(t, "lyrics");
            let quality = parse_quality_from_track(t);
            let title_link = get_str(t, "title_link");
            let parse_bool = |key: &str| -> Option<bool> {
                t.get(key).and_then(|v| {
                    v.as_bool()
                        .or_else(|| v.as_str().and_then(|s| s.trim().parse::<bool>().ok()))
                })
            };
            let has_free_download = parse_bool("has_free_download").unwrap_or(false)
                || parse_bool("free_album_download").unwrap_or(false)
                || (release_kind == ReleaseKind::Track && is_free);
            let official_download = parse_bool("is_downloadable");
            tracks.push(RawTrack {
                number,
                title: get_str(t, "title").unwrap_or_default(),
                duration_secs: t.get("duration").and_then(|v| v.as_f64()).unwrap_or(0.0),
                stream_url,
                art_id: track_art,
                lyrics,
                quality,
                title_link,
                has_free_download,
                track_id: t
                    .get("track_id")
                    .and_then(|v| v.as_u64())
                    .or_else(|| t.get("id").and_then(|v| v.as_u64())),
                artist: get_str(t, "artist").filter(|s| !s.is_empty()),
                license_type: t.get("license_type").and_then(|v| v.as_i64()),
                track_license_id: t.get("track_license_id").and_then(|v| v.as_i64()),
                copyright_notice: None,
                streaming_flag: t.get("streaming").and_then(|v| v.as_i64()),
                official_download,
                has_info: parse_bool("has_info").unwrap_or(false),
                album_preorder: parse_bool("album_preorder").unwrap_or(false),
                unreleased_track: parse_bool("unreleased_track").unwrap_or(false),
            });
        }
    }

    // Attach per-track ld+json copyright notices (by mainEntityOfPage
    // URL when countable, else by position when counts line up).
    let notices = ld_track_notices(&ld);
    if !notices.is_empty() {
        let track_total = tracks.len();
        for (idx, rt) in tracks.iter_mut().enumerate() {
            let notice = if notices.len() == track_total {
                notices.get(idx).and_then(|(_, n)| n.clone())
            } else if let Some(link) = &rt.title_link {
                notices
                    .iter()
                    .find(|(url, _)| {
                        url.as_deref()
                            .map(|u| u.ends_with(link.as_str()))
                            .unwrap_or(false)
                    })
                    .and_then(|(_, n)| n.clone())
            } else {
                None
            };
            if notice.is_some() {
                rt.copyright_notice = notice;
            }
        }
    }

    Ok(AlbumPage {
        kind,
        release_kind,
        id,
        artist,
        title,
        url,
        release_date,
        art_id,
        description,
        credits,
        keywords,
        license,
        is_free,
        price,
        free_download_page,
        has_audio,
        is_purchased,
        tracks,
        price_currency,
        min_price,
        digital_offer_id,
        minimum_price,
        minimum_price_nonzero,
        acquisition,
        buy_marker,
        is_preorder,
        subscriber_only,
        copyright_notice,
        licence_kind,
        license_delegates_to_tracks,
        packages,
        hidden_track_hint,
    })
}

impl AlbumPage {
    /// Convert the raw page into domain [`Track`]s (artwork attached when the
    /// track art id differs from the album art id).
    pub fn to_tracks(&self) -> Vec<Track> {
        let is_standalone_track = self.release_kind == ReleaseKind::Track;
        let mut raws: Vec<&RawTrack> = self.tracks.iter().collect();
        raws.sort_by_key(|t| t.number);
        let mut out: Vec<Track> = Vec::new();
        let mut prev: Option<u32> = None;
        for rt in raws {
            // Numbering-gap placeholders: only between actual album tracks
            // (never before the first or after the last, never on
            // standalone track pages — Stage 3B correction §1/§4).
            if !is_standalone_track {
                if let Some(p) = prev {
                    for missing in (p + 1)..rt.number {
                        out.push(Track {
                            number: missing,
                            title: "Hidden track".to_string(),
                            is_placeholder: true,
                            album_title: None,
                            artist: None,
                            ..Default::default()
                        });
                    }
                }
            }
            out.push(self.convert_track(rt, is_standalone_track));
            prev = Some(rt.number);
        }
        out
    }

    fn convert_track(&self, rt: &RawTrack, is_standalone_track: bool) -> Track {
        let album_art = self.art_id;
        let effective_art = rt.art_id.or(if is_standalone_track {
            self.art_id
        } else {
            None
        });
        let artwork = effective_art.map(|id| Artwork {
            art_id: id,
            is_distinct: if is_standalone_track {
                true
            } else {
                Some(id) != album_art
            },
        });
        // Stream presence is evidence of streamability only; it never
        // implies official download availability (Stage 3B §2).
        let can_stream = rt.stream_url.is_some();
        let has_free_download = rt.has_free_download
            || (is_standalone_track && (self.is_free || self.free_download_page.is_some()));
        // Per-track free state comes from the track's own payload facts;
        // album-level freeness is never copied onto album tracks.
        let is_free = if is_standalone_track {
            self.is_free
        } else {
            rt.has_free_download
        };
        Track {
            number: rt.number,
            title: rt.title.clone(),
            duration_secs: rt.duration_secs,
            stream_url: rt.stream_url.clone().unwrap_or_default(),
            artwork,
            quality: rt.quality,
            sample_rate_source: if rt.quality.sample_rate_hz.is_some() {
                crate::model::QualitySource::Page
            } else {
                crate::model::QualitySource::Unknown
            },
            bit_depth_source: if rt.quality.bit_depth.is_some() {
                crate::model::QualitySource::Page
            } else {
                crate::model::QualitySource::Unknown
            },
            description: if is_standalone_track {
                self.description.clone()
            } else {
                None
            },
            lyrics: rt.lyrics.clone(),
            // Album-page tracks: licence evidence lives in the scoped
            // fields below; only standalone track pages carry the page
            // licence onto their single track.
            license: if is_standalone_track {
                self.license.clone()
            } else {
                None
            },
            licence_kind: {
                let notice = rt.copyright_notice.as_deref().or(if is_standalone_track {
                    self.copyright_notice.as_deref()
                } else {
                    None
                });
                licence_kind_from_notice(notice, is_standalone_track && self.license.is_some())
            },
            is_free,
            has_free_download,
            title_link: rt.title_link.clone(),
            // Legacy actionable flag: an audio path exists (preview stream
            // or free download). Official-download truth is preserved
            // separately in `official_download`.
            is_available: can_stream || has_free_download,
            album_title: Some(self.title.clone()),
            // Per-track artist when the payload carries one (compilations);
            // album artist only as fallback when absent.
            artist: rt
                .artist
                .clone()
                .filter(|s| !s.is_empty())
                .or_else(|| Some(self.artist.clone()).filter(|s| !s.is_empty())),
            extra: Default::default(),
            track_id: rt.track_id,
            license_type: rt.license_type,
            track_license_id: rt.track_license_id,
            copyright_notice: rt.copyright_notice.clone().or_else(|| {
                if is_standalone_track {
                    self.copyright_notice.clone()
                } else {
                    None
                }
            }),
            streaming_flag: rt.streaming_flag,
            can_stream,
            official_download: rt.official_download,
            has_info: rt.has_info,
            album_preorder: rt.album_preorder,
            unreleased: rt.unreleased_track,
            is_placeholder: false,
            ..Default::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cc_name_parsing() {
        assert_eq!(
            cc_name("https://creativecommons.org/licenses/by-nc-nd/4.0/"),
            "CC BY NC ND 4.0"
        );
    }

    #[test]
    fn fix_json_quoting_removes_join() {
        let s = r#"{"url": "http://x" + "/album/y"}"#;
        assert_eq!(fix_json_quoting(s), r#"{"url": "http://x/album/y"}"#);
    }

    #[test]
    fn parses_minimal_album() {
        let html = r#"
        <html><head>
        <script type="application/ld+json">{"name":"Album","description":"desc","offers":{"price":0.0},"license":"https://creativecommons.org/licenses/by/4.0/"}</script>
        </head><body>
        <script data-tralbum="{&quot;current&quot;:{&quot;title&quot;:&quot;Album&quot;,&quot;type&quot;:&quot;album&quot;,&quot;id&quot;:123,&quot;hasAudio&quot;:true},&quot;art_id&quot;:42,&quot;artist&quot;:&quot;X&quot;,&quot;url&quot;:&quot;https://a.bandcamp.com/album/x&quot;,&quot;trackinfo&quot;:[{&quot;title&quot;:&quot;T1&quot;,&quot;track_num&quot;:1,&quot;duration&quot;:100.0,&quot;file&quot;:{&quot;mp3-128&quot;:&quot;//f4.bcbits.com/x.mp3&quot;}}]}"></script>
        </body></html>"#;
        let page = parse_album_page(html).unwrap();
        assert_eq!(page.title, "Album");
        assert_eq!(page.tracks.len(), 1);
        assert_eq!(
            page.tracks[0].stream_url.as_deref(),
            Some("https://f4.bcbits.com/x.mp3")
        );
        assert!(page.is_free);
        assert_eq!(page.license.unwrap().name, "CC BY 4.0");
    }

    #[test]
    fn track_availability_and_number_fallback() {
        let tralbum = r#"{
            "current": {"title": "Tauern", "type": "album", "id": 100, "hasAudio": true},
            "art_id": 999,
            "artist": "Tauern",
            "url": "https://tauern.bandcamp.com/album/tauern",
            "trackinfo": [
                {"title": "Track 1", "track_num": 1, "file": {"mp3-128": "//f4.bcbits.com/1.mp3"}},
                {"title": "Track 7", "track_num": 12, "is_downloadable": false, "file": {"mp3-128": "//f4.bcbits.com/7.mp3"}},
                {"title": "Track Empty", "track_num": 0, "file": {"mp3-128": ""}}
            ]
        }"#;
        let escaped = tralbum.replace('"', "&quot;");
        let html = format!(r#"<script data-tralbum="{escaped}"></script>"#);
        let page = parse_album_page(&html).unwrap();
        let tracks = page.to_tracks();
        // Stage 3B: explicit numbers preserved (12 stays 12); gaps become
        // placeholder rows (display-only): #2 between 1..3, #4..#11 before 12.
        assert_eq!(tracks.len(), 12);
        assert_eq!(tracks[0].number, 1);
        assert!(tracks[0].is_available);
        assert!(!tracks[0].is_placeholder);
        assert_eq!(tracks[1].number, 2);
        assert!(tracks[1].is_placeholder);
        assert!(!tracks[1].is_available);
        assert!(tracks[1].artist.is_none());
        assert!(tracks[1].track_id.is_none());
        assert_eq!(tracks[2].number, 3);
        assert_eq!(tracks[2].stream_url.as_str(), "");
        assert!(!tracks[2].is_available);
        assert!(tracks[3..11].iter().all(|t| t.is_placeholder));
        assert_eq!(tracks[11].number, 12);
        assert!(tracks[11].is_available);
        assert_eq!(
            tracks[11].stream_url.as_str(),
            "https://f4.bcbits.com/7.mp3"
        );
        // Stream presence does not rewrite the official-download fact.
        assert_eq!(tracks[11].official_download, Some(false));
        assert!(tracks[11].can_stream);
    }

    #[test]
    fn standalone_free_track_is_free_and_has_distinct_cover() {
        let tralbum = r#"{
            "current": {
                "title": "Standalone Song",
                "type": "track",
                "id": 55,
                "hasAudio": true,
                "freeDownloadPage": "/track/standalone?download=1",
                "release_date": "24 Jul 2023 00:00:00 GMT"
            },
            "art_id": 777,
            "artist": "Solo Artist",
            "url": "https://solo.bandcamp.com/track/standalone",
            "trackinfo": [
                {"title": "Standalone Song", "duration": 180.0, "file": {"mp3-128": "//f4.bcbits.com/s.mp3"}}
            ]
        }"#;
        let escaped = tralbum.replace('"', "&quot;");
        let html = format!(r#"<script data-tralbum="{escaped}"></script>"#);
        let page = parse_album_page(&html).unwrap();
        assert_eq!(page.release_date.as_deref(), Some("2023-07-24"));
        assert!(page.is_free);
        let tracks = page.to_tracks();
        assert_eq!(tracks.len(), 1);
        assert!(tracks[0].has_free_download);
        assert!(tracks[0].is_available);
        let art = tracks[0].artwork.as_ref().unwrap();
        assert_eq!(art.art_id, 777);
        assert!(art.is_distinct);
    }
    // ---- Stage 3B fixture regressions (crates/core/tests/fixtures/bandcamp) ----

    fn parse_fixture(html: &str) -> AlbumPage {
        parse_album_page(html).expect("fixture parses")
    }

    #[test]
    fn tauern_preserves_explicit_12_and_gap_placeholders() {
        let page = parse_fixture(include_str!("../../tests/fixtures/bandcamp/S7b.html"));
        let tracks = page.to_tracks();
        let real: Vec<&Track> = tracks.iter().filter(|t| !t.is_placeholder).collect();
        let placeholders: Vec<&Track> = tracks.iter().filter(|t| t.is_placeholder).collect();
        assert_eq!(real.len(), 7);
        assert_eq!(
            real.last().unwrap().number,
            12,
            "explicit #12 preserved, never renumbered"
        );
        assert_eq!(
            placeholders.iter().map(|t| t.number).collect::<Vec<_>>(),
            vec![7, 8, 9, 10, 11]
        );
        for ph in &placeholders {
            assert!(ph.artist.is_none());
            assert!(ph.track_id.is_none());
            assert!(ph.stream_url.is_empty());
            assert!(!ph.is_available && !ph.can_stream);
            assert!(ph.license.is_none());
            assert!(ph.artwork.is_none());
            assert_eq!(ph.title, "Hidden track");
        }
    }

    #[test]
    fn standalone_track_pages_produce_exactly_one_track() {
        // Album-relative numbers (14 / 2 / 12) must not synthesize predecessors.
        let cases: Vec<(&str, u32)> = vec![
            (include_str!("../../tests/fixtures/bandcamp/TS1b.html"), 14),
            (include_str!("../../tests/fixtures/bandcamp/TS2b.html"), 2),
            (
                include_str!("../../tests/fixtures/bandcamp/TS4pp12.html"),
                12,
            ),
        ];
        for (html, expect_num) in cases {
            let page = parse_fixture(html);
            assert_eq!(page.release_kind, ReleaseKind::Track);
            let tracks = page.to_tracks();
            assert_eq!(tracks.len(), 1, "standalone page = exactly one track");
            assert!(!tracks[0].is_placeholder);
            assert_eq!(tracks[0].number, expect_num);
        }
    }

    #[test]
    fn umkehrpunkt_hidden_hint_without_fabricated_track() {
        let page = parse_fixture(include_str!("../../tests/fixtures/bandcamp/S7a.html"));
        let tracks = page.to_tracks();
        assert_eq!(tracks.len(), 3);
        assert!(tracks.iter().all(|t| !t.is_placeholder));
        let hint = page.hidden_track_hint.expect("hidden bonus hint recorded");
        assert!(hint.to_lowercase().contains("hidden"), "hint: {hint}");
        assert_eq!(page.packages.len(), 1);
    }

    #[test]
    fn compilation_preserves_per_track_artists_and_licence_evidence() {
        let page = parse_fixture(include_str!("../../tests/fixtures/bandcamp/S2.html"));
        assert!(
            page.license_delegates_to_tracks,
            "album delegates licensing"
        );
        assert_eq!(page.tracks.len(), 32);
        let artists: std::collections::HashSet<&str> = page
            .tracks
            .iter()
            .filter_map(|t| t.artist.as_deref())
            .collect();
        assert!(
            artists.len() > 10,
            "per-track artists preserved: {artists:?}"
        );
        // Track 2 is the documented exception: raw license_type 1 + ARR notice.
        assert_eq!(page.tracks[1].license_type, Some(1));
        assert_eq!(
            page.tracks[1].copyright_notice.as_deref(),
            Some("All Rights Reserved")
        );
        assert_eq!(page.tracks[0].license_type, Some(8));
        assert_eq!(
            page.tracks[0].copyright_notice.as_deref(),
            Some("Attribution Share Alike")
        );
        assert_eq!(page.licence_kind, LicenceKind::SeeIndividualTracks);
        // Model conversion keeps per-track artists (never album artist).
        let tracks = page.to_tracks();
        assert_eq!(tracks[1].licence_kind, LicenceKind::Copyright);
        assert_eq!(tracks[0].licence_kind, LicenceKind::CreativeCommons);
        assert_eq!(tracks[0].artist.as_deref(), Some("Joost Egelie"));
        assert!(tracks.iter().all(|t| !t.is_placeholder));
    }

    #[test]
    fn s14_album_has_no_digital_offer_but_all_tracks_free() {
        let page = parse_fixture(include_str!("../../tests/fixtures/bandcamp/S14.html"));
        assert!(!page.is_free);
        assert_eq!(page.acquisition, AcquisitionKind::None);
        assert!(page.price.is_none());
        assert_eq!(page.tracks.len(), 16);
        assert!(page.tracks.iter().all(|t| t.has_free_download));
        assert_eq!(page.licence_kind, LicenceKind::Copyright);
        let tracks = page.to_tracks();
        assert!(tracks
            .iter()
            .all(|t| t.licence_kind == LicenceKind::Copyright));
        let artists: std::collections::HashSet<&str> =
            tracks.iter().filter_map(|t| t.artist.as_deref()).collect();
        assert!(
            artists.len() >= 10,
            "16 distinct-ish artists: {}",
            artists.len()
        );
    }

    #[test]
    fn s15_preorder_subset_only() {
        let page = parse_fixture(include_str!("../../tests/fixtures/bandcamp/S15.html"));
        assert!(page.is_preorder);
        assert_eq!(page.tracks.len(), 7);
        let tracks = page.to_tracks();
        let ready: Vec<&Track> = tracks.iter().filter(|t| t.can_stream).collect();
        assert_eq!(ready.len(), 1, "exactly one track currently has audio");
        assert_eq!(ready[0].number, 2);
        assert_eq!(ready[0].official_download, Some(true));
        let unreleased = tracks.iter().filter(|t| t.unreleased).count();
        assert_eq!(unreleased, 6);
        assert!(tracks.iter().all(|t| t.album_preorder));
    }

    #[test]
    fn s1_stream_and_official_download_are_independent() {
        let page = parse_fixture(include_str!("../../tests/fixtures/bandcamp/S1.html"));
        let tracks = page.to_tracks();
        // Track 13: stream present but payload says not downloadable.
        let t13 = &tracks[12];
        assert!(t13.can_stream);
        assert_eq!(t13.official_download, Some(false));
        // Track 14: duration 0, no stream — must not imply streamability.
        let t14 = &tracks[13];
        assert!(!t14.can_stream && t14.stream_url.is_empty());
        assert_eq!(t14.official_download, Some(false));
        assert!(!t14.is_available);
        // Album licence from scoped evidence, raw license_type preserved.
        assert_eq!(page.license.as_ref().unwrap().name, "CC BY NC SA 4.0");
        assert_eq!(page.licence_kind, LicenceKind::CreativeCommons);
        assert!(tracks
            .iter()
            .all(|t| t.licence_kind == LicenceKind::CreativeCommons));
        assert!(page.tracks.iter().all(|t| t.license_type == Some(3)));
    }

    #[test]
    fn s4pp_only_tracks_12_and_13_are_free() {
        let page = parse_fixture(include_str!("../../tests/fixtures/bandcamp/S4pp.html"));
        let free: Vec<u32> = page
            .tracks
            .iter()
            .filter(|t| t.has_free_download)
            .map(|t| t.number)
            .collect();
        assert_eq!(free, vec![12, 13]);
        assert!(!page.is_free);
    }

    #[test]
    fn s10a_physical_package_separate_from_digital_offer() {
        let page = parse_fixture(include_str!("../../tests/fixtures/bandcamp/S10a.html"));
        assert_eq!(
            page.acquisition,
            AcquisitionKind::None,
            "no standalone digital offer"
        );
        assert_eq!(page.packages.len(), 1);
        let pkg = &page.packages[0];
        assert_eq!(pkg.type_name, "Compact Disc (CD)");
        assert_eq!(pkg.price, Some(12.0));
        assert_eq!(pkg.currency.as_deref(), Some("USD"));
        assert!(pkg.sold_out);
        assert!(pkg.includes_digital_download && pkg.download_has_audio);
        assert_eq!(pkg.download_id, Some(page.id));
        assert_eq!(pkg.download_track_count, Some(12));
        // Tracks stream but are not officially downloadable without entitlement.
        assert!(page
            .tracks
            .iter()
            .all(|t| t.official_download == Some(false)));
        assert!(page.tracks.iter().all(|t| t.stream_url.is_some()));
    }

    #[test]
    fn s8_packages_artwork_and_non_audio_discrimination() {
        let page = parse_fixture(include_str!("../../tests/fixtures/bandcamp/S8d.html"));
        assert!(!page.packages.is_empty());
        // Package artwork is separate from album artwork.
        assert!(page.packages.iter().any(|p| !p.artwork_ids.is_empty()));
        // Sheet-music products are not audio packages.
        let sheet: Vec<_> = page
            .packages
            .iter()
            .filter(|p| p.type_name.contains("Sheet Music"))
            .collect();
        assert!(!sheet.is_empty());
        assert!(sheet
            .iter()
            .all(|p| !p.download_has_audio && !p.includes_digital_download));
        // CD package is an audio package linked to the digital release.
        assert!(page
            .packages
            .iter()
            .any(|p| p.download_has_audio && p.download_id == Some(page.id)));
        // S8a: package download_track_count (6) > listed tracks (5) makes no placeholders.
        let page = parse_fixture(include_str!("../../tests/fixtures/bandcamp/S8a.html"));
        assert_eq!(page.packages[0].download_track_count, Some(6));
        let tracks = page.to_tracks();
        assert_eq!(tracks.len(), 5);
        assert!(tracks.iter().all(|t| !t.is_placeholder));
        assert!(!page.packages[0].artwork_ids.is_empty());
    }

    #[test]
    fn subscriber_only_and_merch_guard() {
        let page = parse_fixture(include_str!("../../tests/fixtures/bandcamp/S13a.html"));
        assert!(page.subscriber_only);
        let tracks = page.to_tracks();
        assert_eq!(tracks.len(), 6);
        assert!(tracks.iter().all(|t| !t.can_stream));
        let err = parse_album_page(include_str!(
            "../../tests/fixtures/bandcamp/S13p-merch.html"
        ))
        .expect_err("merch page must not parse as an album");
        assert!(err.to_string().contains("merch"), "clear error: {err}");
    }

    #[test]
    fn pwyw_minimum_detected_from_buy_marker() {
        let page = parse_fixture(include_str!("../../tests/fixtures/bandcamp/S5.html"));
        assert_eq!(page.buy_marker.as_deref(), Some("or more"));
        assert_eq!(
            page.acquisition,
            AcquisitionKind::PayWhatYouWant { min: Some(5.0) }
        );
        assert_eq!(page.price_currency.as_deref(), Some("EUR"));
    }

    #[test]
    fn unknown_license_type_preserved_without_mapping() {
        let tralbum = r#"{
            "current": {"title": "Mystery", "type": "album", "id": 7, "hasAudio": true},
            "art_id": 5, "artist": "X", "url": "https://x.bandcamp.com/album/m",
            "trackinfo": [
              {"title": "One", "track_num": 1, "license_type": 99, "track_license_id": 12345,
               "file": {"mp3-128": "//f4.bcbits.com/1.mp3"}}
            ]
        }"#;
        let escaped = tralbum.replace('"', "&quot;");
        let html = format!(r#"<script data-tralbum="{escaped}"></script>"#);
        let page = parse_album_page(&html).unwrap();
        assert_eq!(page.tracks[0].license_type, Some(99));
        assert_eq!(page.tracks[0].track_license_id, Some(12345));
        let tracks = page.to_tracks();
        assert_eq!(tracks[0].license_type, Some(99));
        assert!(
            tracks[0].license.is_none(),
            "unknown type must not become a guessed CC licence"
        );
        assert_eq!(tracks[0].licence_kind, LicenceKind::Unknown);
    }
}
