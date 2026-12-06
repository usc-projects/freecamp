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
use crate::model::{Artwork, License, Quality, ReleaseKind, Track};

/// The high-level kind of a parsed page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PageKind {
    Album,
    Track,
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
    /// Whether the track is downloadable at all.
    pub is_downloadable: bool,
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
    // 2) scan the visible text for a CC licence URL
    if let Some(pos) = text.find("creativecommons.org/licenses/") {
        let tail = &text[pos..];
        let end = tail
            .find(|c: char| c.is_whitespace() || c == '"' || c == '<')
            .unwrap_or(tail.len());
        let url = format!("https://{}", &tail[..end]);
        return Some(License {
            name: cc_name(&url),
            url,
        });
    }
    None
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

    let description = get_str(&ld, "description");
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
            let number = match raw_track_num {
                Some(n) if n >= 1 && (track_count <= 1 || n <= track_count) => n,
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
            let is_downloadable = stream_url.is_some()
                || has_free_download
                || parse_bool("is_downloadable").unwrap_or(false);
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
                is_downloadable,
            });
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
    })
}

impl AlbumPage {
    /// Convert the raw page into domain [`Track`]s (artwork attached when the
    /// track art id differs from the album art id).
    pub fn to_tracks(&self) -> Vec<Track> {
        let album_art = self.art_id;
        let is_standalone_track = self.release_kind == ReleaseKind::Track;
        let mut raws: Vec<&RawTrack> = self.tracks.iter().collect();
        raws.sort_by_key(|t| t.number);
        let mut out = Vec::new();
        let mut expected = 1u32;
        for rt in raws {
            while expected < rt.number {
                out.push(Track {
                    number: expected,
                    title: "Hidden Track".to_string(),
                    duration_secs: 0.0,
                    stream_url: String::new(),
                    artwork: None,
                    quality: crate::model::Quality::UNKNOWN,
                    description: None,
                    lyrics: None,
                    license: None,
                    is_free: false,
                    has_free_download: false,
                    title_link: None,
                    is_available: false,
                    album_title: Some(self.title.clone()),
                    artist: Some("Hidden Artist".to_string()),
                    extra: Default::default(),
                });
                expected += 1;
            }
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
            out.push(Track {
                number: rt.number,
                title: rt.title.clone(),
                duration_secs: rt.duration_secs,
                stream_url: rt.stream_url.clone().unwrap_or_default(),
                artwork,
                quality: rt.quality,
                description: None,
                lyrics: rt.lyrics.clone(),
                license: None,
                is_free: self.is_free,
                has_free_download: rt.has_free_download
                    || (is_standalone_track && (self.is_free || self.free_download_page.is_some())),
                title_link: rt.title_link.clone(),
                is_available: rt.is_downloadable,
                album_title: Some(self.title.clone()),
                artist: Some(self.artist.clone()),
                extra: Default::default(),
            });
            expected = rt.number.saturating_add(1);
        }
        out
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
        assert_eq!(tracks.len(), 3);
        assert_eq!(tracks[0].number, 1);
        assert!(tracks[0].is_available);
        assert_eq!(tracks[1].number, 2);
        assert!(tracks[1].is_available);
        assert_eq!(tracks[1].stream_url.as_str(), "https://f4.bcbits.com/7.mp3");
        assert_eq!(tracks[2].number, 3);
        assert_eq!(tracks[2].stream_url.as_str(), "");
        assert!(!tracks[2].is_available);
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
}
