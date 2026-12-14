//! Domain model for Freecamp.
//!
//! These types are the in-memory representation of what Freecamp discovers on
//! Bandcamp: a [`Release`] is either a single [`Track`] or an [`Album`] that
//! groups tracks. Artwork, audio quality, and licensing are first-class so the
//! UI can render indicators and the download engine can act on them.

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// The kind of a Bandcamp "tralbum" (track or album).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ReleaseKind {
    /// A single track.
    Track,
    /// An album (a collection of tracks).
    Album,
}

impl ReleaseKind {
    /// Parse the `album`/`track` strings Bandcamp uses.
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "track" => Some(ReleaseKind::Track),
            "album" => Some(ReleaseKind::Album),
            _ => None,
        }
    }

    /// The lowercase string form used by Bandcamp.
    pub fn as_str(self) -> &'static str {
        match self {
            ReleaseKind::Track => "track",
            ReleaseKind::Album => "album",
        }
    }
}

/// Audio stream quality, as advertised on a track page (e.g. `44.1 kHz / 16 bit`).
///
/// Bandcamp's album-level quality is frequently wrong; the per-track value is
/// authoritative. When nothing is advertised the quality is [`Quality::UNKNOWN`].
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Quality {
    /// Sample rate in Hz (e.g. `44_100`), if known.
    pub sample_rate_hz: Option<u32>,
    /// Bit depth in bits (e.g. `16`), if known.
    pub bit_depth: Option<u8>,
}

impl Quality {
    /// A quality with no advertised parameters.
    pub const UNKNOWN: Quality = Quality {
        sample_rate_hz: None,
        bit_depth: None,
    };

    /// Construct a known quality.
    pub const fn new(sample_rate_hz: u32, bit_depth: u8) -> Self {
        Quality {
            sample_rate_hz: Some(sample_rate_hz),
            bit_depth: Some(bit_depth),
        }
    }

    /// Whether any parameter is known.
    pub fn is_known(&self) -> bool {
        self.sample_rate_hz.is_some() || self.bit_depth.is_some()
    }

    /// Render as `44.1 kHz / 16 bit`, or `Unknown Parameters` when unknown.
    pub fn display(&self) -> String {
        match (self.sample_rate_hz, self.bit_depth) {
            (Some(sr), Some(bd)) => format!("{:.1} kHz / {} bit", sr as f64 / 1000.0, bd),
            (Some(sr), None) => format!("{:.1} kHz / ? bit", sr as f64 / 1000.0),
            (None, Some(bd)) => format!("? kHz / {} bit", bd),
            (None, None) => "Unknown Parameters".to_string(),
        }
    }
}

/// The span of qualities found across an album's tracks.
///
/// Album-level quality on Bandcamp is unreliable, so Freecamp derives the range
/// from the per-track values it actually discovered.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct QualityRange {
    /// The lowest sample rate seen, if any.
    pub min_sample_rate: Option<u32>,
    /// The highest sample rate seen, if any.
    pub max_sample_rate: Option<u32>,
    /// The lowest bit depth seen, if any.
    pub min_bit_depth: Option<u8>,
    /// The highest bit depth seen, if any.
    pub max_bit_depth: Option<u8>,
}

impl QualityRange {
    /// Compute the range covering a slice of per-track qualities.
    pub fn from_qualities(qs: &[Quality]) -> Self {
        let mut r = QualityRange {
            min_sample_rate: None,
            max_sample_rate: None,
            min_bit_depth: None,
            max_bit_depth: None,
        };
        for q in qs {
            if let Some(sr) = q.sample_rate_hz {
                r.min_sample_rate = Some(r.min_sample_rate.map_or(sr, |m| m.min(sr)));
                r.max_sample_rate = Some(r.max_sample_rate.map_or(sr, |m| m.max(sr)));
            }
            if let Some(bd) = q.bit_depth {
                r.min_bit_depth = Some(r.min_bit_depth.map_or(bd, |m| m.min(bd)));
                r.max_bit_depth = Some(r.max_bit_depth.map_or(bd, |m| m.max(bd)));
            }
        }
        r
    }

    /// Whether any parameter is known.
    pub fn is_known(&self) -> bool {
        self.min_sample_rate.is_some() || self.min_bit_depth.is_some()
    }

    /// Render a human-friendly summary, e.g. `44.1–48 kHz / 16–24 bit`.
    pub fn display(&self) -> String {
        if !self.is_known() {
            return "Unknown Parameters".to_string();
        }
        let sr = match (self.min_sample_rate, self.max_sample_rate) {
            (Some(a), Some(b)) if a == b => format!("{:.1} kHz", a as f64 / 1000.0),
            (Some(a), Some(b)) => format!("{:.1}–{:.1} kHz", a as f64 / 1000.0, b as f64 / 1000.0),
            (Some(a), None) => format!("{:.1} kHz", a as f64 / 1000.0),
            _ => String::new(),
        };
        let bd = match (self.min_bit_depth, self.max_bit_depth) {
            (Some(a), Some(b)) if a == b => format!("{} bit", a),
            (Some(a), Some(b)) => format!("{}-{} bit", a, b),
            (Some(a), None) => format!("{} bit", a),
            _ => String::new(),
        };
        match (sr.is_empty(), bd.is_empty()) {
            (false, false) => format!("{} / {}", sr, bd),
            (false, true) => sr,
            (true, false) => bd,
            _ => "Unknown Parameters".to_string(),
        }
    }
}

/// A Creative Commons licence (or other public licence) attached to a release.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct License {
    /// Machine name, e.g. `CC BY-NC-ND 4.0`.
    pub name: String,
    /// Canonical URL, e.g. `https://creativecommons.org/licenses/by-nc-nd/4.0/`.
    pub url: String,
}

impl License {
    /// The short badge text, e.g. `CC`.
    pub fn badge(&self) -> &'static str {
        "CC"
    }
}

/// Artwork (cover) associated with a release or track.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Artwork {
    /// The Bandcamp art id (used to build sized image URLs).
    pub art_id: u64,
    /// Whether this artwork is distinct from the parent album artwork.
    pub is_distinct: bool,
}

/// Typed licence classification from scoped page evidence. Distinct from
/// unknown/missing: `Copyright` is the explicit All Rights Reserved
/// state. Raw evidence (`copyright_notice`, `license_type`) is preserved
/// alongside on Track/Album.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum LicenceKind {
    /// Explicit "All Rights Reserved" evidence.
    Copyright,
    /// A Creative Commons licence (detail in `License` when a URL was seen).
    CreativeCommons,
    /// Album text delegates licensing to individual tracks.
    SeeIndividualTracks,
    /// Album-level "Various" (compilation with mixed per-track licences).
    Various,
    /// No usable licence evidence.
    #[default]
    Unknown,
}

/// Whether a track-page description enrichment has been attempted and
/// with what outcome. Distinguishes "never fetched" from "fetched, none".
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum DescriptionState {
    #[default]
    NotFetched,
    FetchFailed,
    FetchedNoDescription,
    FetchedHasDescription,
}

/// Provenance of a track record's enriched facts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum TrackDataSource {
    /// Facts come from the album page payload only.
    #[default]
    AlbumPage,
    /// At least one fact was enriched from the individual track page.
    TrackPage,
}

/// Provenance of a track's [`Quality`] values.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum QualitySource {
    #[default]
    Unknown,
    /// From album/track page payload hints (rare; often absent).
    Page,
    /// Measured from the downloaded official file.
    DownloadedFile,
    /// Measured from a downloaded preview stream file (never presented
    /// as official-download quality).
    PreviewStream,
}

/// How a digital release can be acquired, from page evidence only.
/// `Unknown` preserves raw price/wording without claiming PWYW or fixed.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub enum AcquisitionKind {
    /// No digital offer exists on the page.
    None,
    /// Free (price 0 with no pay-what-you-want marker).
    Free,
    /// Pay-what-you-want; `min` is the minimum price evidence when known.
    PayWhatYouWant { min: Option<f64> },
    /// Fixed price (no PWYW buy-area marker).
    FixedPrice,
    /// Evidence exists but PWYW vs fixed cannot be established reliably.
    #[default]
    Unknown,
}

/// A physical (or otherwise non-digital) package attached to a release.
/// Packages are separate products linked to a digital release — never
/// audio albums themselves. `download_has_audio` distinguishes audio
/// bundles from sheet music/apparel/merch.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PackageInfo {
    pub id: u64,
    pub type_name: String,
    pub title: String,
    pub price: Option<f64>,
    pub currency: Option<String>,
    /// `None` when the payload carries no quantity information.
    pub quantity_available: Option<i64>,
    pub sold_out: bool,
    pub edition_size: Option<String>,
    /// Whether this package grants access to a digital download
    /// (ld `includes_digital_download` evidence).
    pub includes_digital_download: bool,
    /// Whether the linked download actually contains audio
    /// (`download_has_audio` in the payload).
    pub download_has_audio: bool,
    /// Linked digital release identity (0/absent = no digital link).
    pub download_id: Option<u64>,
    pub download_url: Option<String>,
    pub download_title: Option<String>,
    pub download_track_count: Option<u32>,
    pub download_is_preorder: bool,
    /// Package artwork image ids (`arts[].id`), kept separate from
    /// album/track artwork.
    pub artwork_ids: Vec<u64>,
    pub subscriber_only: bool,
}

/// A single track within a release.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Track {
    /// 1-based track number within the album (1 for standalone tracks).
    pub number: u32,
    /// Track title.
    pub title: String,
    /// Duration in seconds.
    pub duration_secs: f64,
    /// The 128 kbps stream URL (`mp3-128`).
    pub stream_url: String,
    /// Per-track artwork, if the track has its own cover.
    pub artwork: Option<Artwork>,
    /// Per-track quality as advertised on the track page.
    pub quality: Quality,
    /// Per-track description / notes.
    pub description: Option<String>,
    /// Lyrics, if present on the page.
    pub lyrics: Option<String>,
    /// Per-track licence, if the track overrides the album licence.
    pub license: Option<License>,
    /// Whether the track is downloadable for free (name-your-price / free).
    pub is_free: bool,
    /// Whether this track is individually free-downloadable (per-track free).
    pub has_free_download: bool,
    /// The track's own page path (e.g. `/track/soul-of-the-sea`), if any.
    pub title_link: Option<String>,
    /// Legacy actionable-audio flag: a preview stream exists OR a free
    /// download path exists. It is **not** evidence of official download
    /// availability — use `can_stream`, `official_download` and
    /// `has_free_download` for eligibility decisions. GUI selection uses
    /// this only as "actionable" (selectable), never as "officially
    /// downloadable" (Stage 3B.1 contract).
    pub is_available: bool,
    /// Typed licence classification from scoped evidence.
    pub licence_kind: LicenceKind,
    /// The album title this track belongs to, if known.
    pub album_title: Option<String>,
    /// The artist of the parent album, if known.
    pub artist: Option<String>,
    /// Custom/extra tags discovered on the page (key → value).
    pub extra: BTreeMap<String, String>,
    // ---- Stage 3B payload facts (additive; defaults = unknown) ----
    /// Bandcamp track id (`track_id`/`id` in trackinfo), when present.
    pub track_id: Option<u64>,
    /// Raw `license_type` integer, preserved without enum guessing.
    pub license_type: Option<i64>,
    /// Raw `track_license_id` integer, preserved as-is.
    pub track_license_id: Option<i64>,
    /// ld+json per-track `copyrightNotice` string, when present.
    pub copyright_notice: Option<String>,
    /// Raw `streaming` flag value (1 = streamed in samples; absent = None).
    pub streaming_flag: Option<i64>,
    /// A preview stream URL is present (evidence of streamability only —
    /// never implies official download availability).
    pub can_stream: bool,
    /// Payload `is_downloadable` official-download evidence
    /// (None = unknown/not stated).
    pub official_download: Option<bool>,
    /// Whether the album listing marks this track as having an info page
    /// (a hint only; the description itself is Stage 3C enrichment).
    pub has_info: bool,
    /// Album is in pre-order for this track.
    pub album_preorder: bool,
    /// Track not yet released/published.
    pub unreleased: bool,
    /// Description enrichment outcome (Stage 3C). `description` is populated
    /// only on `FetchedHasDescription`.
    pub description_state: DescriptionState,
    /// Where enriched facts came from (album payload vs track page).
    pub source: TrackDataSource,
    /// Provenance of the sample-rate value (page vs measured file).
    pub sample_rate_source: QualitySource,
    /// Provenance of the bit-depth value (may differ from sample rate).
    pub bit_depth_source: QualitySource,
    /// A track-page acquisition probe has completed for this record
    /// (within this in-memory representation; fresh parses reset it).
    pub acquisition_checked: bool,
    /// Numbering-gap placeholder (display-only; see Stage 3B correction).
    /// Placeholders carry no title/artist/duration/audio/licence/artwork/ID
    /// beyond a generic label and the missing number.
    pub is_placeholder: bool,
}

impl Default for Track {
    fn default() -> Self {
        Track {
            number: 0,
            title: String::new(),
            duration_secs: 0.0,
            stream_url: String::new(),
            artwork: None,
            quality: Quality::UNKNOWN,
            description: None,
            lyrics: None,
            license: None,
            is_free: false,
            has_free_download: false,
            title_link: None,
            is_available: false,
            licence_kind: LicenceKind::Unknown,
            album_title: None,
            artist: None,
            extra: BTreeMap::new(),
            track_id: None,
            license_type: None,
            track_license_id: None,
            copyright_notice: None,
            streaming_flag: None,
            can_stream: false,
            official_download: None,
            has_info: false,
            album_preorder: false,
            unreleased: false,
            is_placeholder: false,
            description_state: DescriptionState::NotFetched,
            source: TrackDataSource::AlbumPage,
            acquisition_checked: false,
            sample_rate_source: QualitySource::Unknown,
            bit_depth_source: QualitySource::Unknown,
        }
    }
}

/// An album: a group of tracks plus album-level metadata.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Album {
    /// Album title.
    pub title: String,
    /// Artist / band name.
    pub artist: String,
    /// Release date (ISO `YYYY-MM-DD` when known).
    pub release_date: Option<String>,
    /// Album artwork.
    pub artwork: Option<Artwork>,
    /// Album-level description.
    pub description: Option<String>,
    /// Album-level licence.
    pub license: Option<License>,
    /// Whether the album is free / name-your-price.
    pub is_free: bool,
    /// Tracks, ordered.
    pub tracks: Vec<Track>,
    /// Canonical Bandcamp URL.
    pub url: String,
    // ---- Stage 3B payload facts (additive) ----
    /// Digital offer price (None = no digital offer / unknown; never 0).
    pub price: Option<f64>,
    pub price_currency: Option<String>,
    /// Offer minimum price evidence (`priceSpecification.minPrice`).
    pub min_price: Option<f64>,
    /// `current.minimum_price` from the payload.
    pub minimum_price: Option<f64>,
    /// `current.minimum_price_nonzero` from the payload (evidence used
    /// only as an unresolved-acquisition trigger on free-priced albums).
    pub minimum_price_nonzero: Option<f64>,
    pub acquisition: AcquisitionKind,
    /// Raw buy-area wording evidence ("name your price" / "or more").
    pub buy_marker: Option<String>,
    pub is_preorder: bool,
    pub subscriber_only: bool,
    /// ld+json album `copyrightNotice` (e.g. "All Rights Reserved").
    pub copyright_notice: Option<String>,
    /// Typed licence classification (see `LicenceKind`).
    pub licence_kind: LicenceKind,
    /// Album text explicitly delegates licensing to individual tracks.
    pub license_delegates_to_tracks: bool,
    /// Physical packages attached to this release (separate products).
    pub packages: Vec<PackageInfo>,
    /// Textual hint of hidden/unlisted content in the download
    /// (from album about text), never a fabricated track.
    pub hidden_track_hint: Option<String>,
}

impl Default for Album {
    fn default() -> Self {
        Album {
            title: String::new(),
            artist: String::new(),
            release_date: None,
            artwork: None,
            description: None,
            license: None,
            is_free: false,
            tracks: Vec::new(),
            url: String::new(),
            price: None,
            price_currency: None,
            min_price: None,
            minimum_price: None,
            minimum_price_nonzero: None,
            acquisition: AcquisitionKind::Unknown,
            buy_marker: None,
            is_preorder: false,
            subscriber_only: false,
            copyright_notice: None,
            licence_kind: LicenceKind::Unknown,
            license_delegates_to_tracks: false,
            packages: Vec::new(),
            hidden_track_hint: None,
        }
    }
}

impl Album {
    /// Derive the album's effective quality range from its tracks.
    pub fn quality_range(&self) -> QualityRange {
        QualityRange::from_qualities(&self.tracks.iter().map(|t| t.quality).collect::<Vec<_>>())
    }
}

/// Per-property album quality aggregate (Stage 3D).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct QualitySummary {
    pub sample_rate_hz: Option<u32>,
    pub sample_rate_mixed: bool,
    pub bit_depth: Option<u8>,
    pub bit_depth_mixed: bool,
}

impl QualitySummary {
    pub fn is_unknown(&self) -> bool {
        self.sample_rate_hz.is_none()
            && !self.sample_rate_mixed
            && self.bit_depth.is_none()
            && !self.bit_depth_mixed
    }
}

impl Album {
    /// Number of real tracks (numbering-gap placeholders excluded).
    /// This is the derived `Tracks` total (Stage 4B.1): used for display
    /// only — never written into files automatically.
    pub fn real_track_count(&self) -> usize {
        self.tracks.iter().filter(|t| !t.is_placeholder).count()
    }

    /// Aggregate per-track file properties, independently per property
    /// (Stage 3D.1 semantics):
    /// * all real tracks known and agreeing -> that value;
    /// * >=2 differing known values -> Mixed;
    /// * known values agree but any real track unknown -> Unknown;
    /// * no known values -> Unknown.
    ///
    /// Placeholders never contribute.
    pub fn quality_summary(&self) -> QualitySummary {
        fn aggregate<T: Copy + PartialEq>(vals: Vec<Option<T>>) -> (Option<T>, bool) {
            if vals.is_empty() {
                return (None, false);
            }
            let mut distinct: Vec<T> = Vec::new();
            let mut any_unknown = false;
            for v in &vals {
                match v {
                    Some(x) => {
                        if !distinct.contains(x) {
                            distinct.push(*x);
                        }
                    }
                    None => any_unknown = true,
                }
            }
            if distinct.len() > 1 {
                (None, true)
            } else if any_unknown || distinct.is_empty() {
                (None, false)
            } else {
                (Some(distinct[0]), false)
            }
        }
        let real: Vec<&Track> = self.tracks.iter().filter(|t| !t.is_placeholder).collect();
        let (sr, sr_mixed) = aggregate(real.iter().map(|t| t.quality.sample_rate_hz).collect());
        let (bd, bd_mixed) = aggregate(real.iter().map(|t| t.quality.bit_depth).collect());
        QualitySummary {
            sample_rate_hz: sr,
            sample_rate_mixed: sr_mixed,
            bit_depth: bd,
            bit_depth_mixed: bd_mixed,
        }
    }
}

/// A discovered release, either standalone track or album.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum Release {
    /// A standalone track.
    Track(Track),
    /// An album with its tracks.
    Album(Album),
}

/// The on-disk download state of a single file, used for resume.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileState {
    /// Destination path.
    pub path: PathBuf,
    /// Expected total size in bytes (if known).
    pub total_size: Option<u64>,
    /// Bytes already downloaded.
    pub received: u64,
    /// Whether the file is fully downloaded.
    pub completed: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track_q(number: u32, sr: Option<u32>, bd: Option<u8>, ph: bool) -> Track {
        Track {
            number,
            title: format!("T{number}"),
            quality: Quality {
                sample_rate_hz: sr,
                bit_depth: bd,
            },
            is_placeholder: ph,
            ..Default::default()
        }
    }

    #[test]
    fn quality_summary_uniform_mixed_unknown() {
        // Uniform: all agree.
        let a = Album {
            tracks: vec![
                track_q(1, Some(44100), Some(16), false),
                track_q(2, Some(44100), Some(16), false),
            ],
            ..Default::default()
        };
        let s = a.quality_summary();
        assert_eq!(s.sample_rate_hz, Some(44100));
        assert!(!s.sample_rate_mixed);
        assert_eq!(s.bit_depth, Some(16));
        assert!(!s.bit_depth_mixed);
        assert!(!s.is_unknown());
        // Mixed sample rates.
        let b = Album {
            tracks: vec![
                track_q(1, Some(44100), Some(16), false),
                track_q(2, Some(48000), Some(16), false),
            ],
            ..Default::default()
        };
        let s = b.quality_summary();
        assert!(s.sample_rate_mixed && s.sample_rate_hz.is_none());
        assert_eq!(s.bit_depth, Some(16));
        // Mixed bit depths only.
        let c = Album {
            tracks: vec![
                track_q(1, Some(96000), Some(24), false),
                track_q(2, Some(96000), Some(16), false),
            ],
            ..Default::default()
        };
        let s = c.quality_summary();
        assert_eq!(s.sample_rate_hz, Some(96000));
        assert!(s.bit_depth_mixed && s.bit_depth.is_none());
        // Unknown: no evidence anywhere.
        let d = Album {
            tracks: vec![track_q(1, None, None, false)],
            ..Default::default()
        };
        assert!(d.quality_summary().is_unknown());
        // Partial evidence (3D.1): known values agree but a real track is
        // unknown -> Unknown/blank for that property (not the known value).
        let e = Album {
            tracks: vec![
                track_q(1, Some(44100), None, false),
                track_q(2, None, None, false),
            ],
            ..Default::default()
        };
        let s = e.quality_summary();
        assert_eq!(s.sample_rate_hz, None);
        assert!(!s.sample_rate_mixed);
        assert!(s.is_unknown());
        // Differing known values stay Mixed even with an unknown track,
        // while the agreeing-but-incomplete property stays Unknown.
        let f = Album {
            tracks: vec![
                track_q(1, Some(44100), Some(16), false),
                track_q(2, Some(48000), Some(16), false),
                track_q(3, None, None, false),
            ],
            ..Default::default()
        };
        let s = f.quality_summary();
        assert!(s.sample_rate_mixed && s.sample_rate_hz.is_none());
        assert_eq!(s.bit_depth, None, "bit depth incomplete -> unknown");
        assert!(!s.bit_depth_mixed);
    }

    #[test]
    fn quality_summary_ignores_placeholders() {
        let a = Album {
            tracks: vec![
                track_q(1, Some(44100), Some(16), false),
                // Placeholder with (hypothetical) differing values must not
                // turn the aggregate Mixed.
                track_q(2, Some(192000), Some(24), true),
            ],
            ..Default::default()
        };
        let s = a.quality_summary();
        assert_eq!(s.sample_rate_hz, Some(44100));
        assert!(!s.sample_rate_mixed);
        assert_eq!(s.bit_depth, Some(16));
        assert!(!s.bit_depth_mixed);
    }
    #[test]
    fn real_track_count_excludes_placeholders_and_hints() {
        // Sequential album.
        let a = Album {
            tracks: vec![track_q(1, None, None, false), track_q(2, None, None, false)],
            ..Default::default()
        };
        assert_eq!(a.real_track_count(), 2);
        // Numbering gaps: placeholders excluded.
        let b = Album {
            tracks: vec![
                track_q(1, None, None, false),
                track_q(2, None, None, true),
                track_q(3, None, None, false),
            ],
            ..Default::default()
        };
        assert_eq!(b.real_track_count(), 2);
        // Hidden bonus hint without a real track: count unchanged.
        let c = Album {
            tracks: vec![track_q(1, None, None, false)],
            hidden_track_hint: Some("hidden BONUS TRACK in download".into()),
            ..Default::default()
        };
        assert_eq!(c.real_track_count(), 1);
        // Empty album.
        assert_eq!(Album::default().real_track_count(), 0);
    }
}
