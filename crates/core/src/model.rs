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
    /// Whether the track is currently streamable/downloadable at all.
    pub is_available: bool,
    /// The album title this track belongs to, if known.
    pub album_title: Option<String>,
    /// The artist of the parent album, if known.
    pub artist: Option<String>,
    /// Custom/extra tags discovered on the page (key → value).
    pub extra: BTreeMap<String, String>,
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
}

impl Album {
    /// Derive the album's effective quality range from its tracks.
    pub fn quality_range(&self) -> QualityRange {
        QualityRange::from_qualities(&self.tracks.iter().map(|t| t.quality).collect::<Vec<_>>())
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
