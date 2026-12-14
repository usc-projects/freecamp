//! `info.txt` generation.
//!
//! Freecamp can write a human-readable `info.txt` next to the downloaded audio,
//! containing the full release description, credits, per-track notes/lyrics and
//! licence information.

use std::fmt::Write;
use std::path::Path;

use crate::error::{Error, Result};
use crate::model::{Album, Release, Track};

/// Format a release date for display in `info.txt`.
///
/// Strips trailing timestamps/timezones such as `00:00:00 GMT` or `T00:00:00Z`,
/// and uses the placeholder `00 Mon 0000` when no release date is available.
pub fn display_release_date(release_date: Option<&str>) -> String {
    match release_date {
        Some(raw) if !raw.trim().is_empty() => {
            let trimmed = crate::pattern::clean_date(raw);
            if trimmed.is_empty() {
                "00 Mon 0000".to_string()
            } else {
                trimmed
            }
        }
        _ => "00 Mon 0000".to_string(),
    }
}

/// Render the `info.txt` body for an album.
pub fn album_info_text(album: &Album) -> String {
    let mut s = String::new();
    let _ = writeln!(s, "{}", album.title);
    let _ = writeln!(s, "{}", album.artist);
    let _ = writeln!(
        s,
        "Released: {}",
        display_release_date(album.release_date.as_deref())
    );
    if let Some(l) = &album.license {
        let _ = writeln!(s, "License: {} ({})", l.name, l.url);
    }
    if album.is_free {
        let _ = writeln!(s, "Free / name-your-price");
    }
    let _ = writeln!(s);
    if let Some(d) = &album.description {
        let _ = writeln!(s, "{d}");
        let _ = writeln!(s);
    }

    for t in &album.tracks {
        let _ = writeln!(s, "{}. {}", t.number, t.title);
        let _ = writeln!(s, "   Quality: {}", t.quality.display());
        if let Some(d) = &t.description {
            for line in d.lines() {
                let _ = writeln!(s, "   {line}");
            }
        }
        if let Some(l) = &t.license {
            let _ = writeln!(s, "   License: {} ({})", l.name, l.url);
        }
        if let Some(ly) = &t.lyrics {
            let _ = writeln!(s, "   Lyrics:");
            for line in ly.lines() {
                let _ = writeln!(s, "     {line}");
            }
        }
        let _ = writeln!(s);
    }
    s
}

/// Render the `info.txt` body for a standalone track.
pub fn track_info_text(track: &Track) -> String {
    let mut s = String::new();
    let _ = writeln!(s, "{}", track.title);
    if let Some(a) = &track.artist {
        let _ = writeln!(s, "{a}");
    }
    let release_date = track.extra.get("release_date").map(|s| s.as_str());
    let _ = writeln!(s, "Released: {}", display_release_date(release_date));
    let _ = writeln!(s, "Quality: {}", track.quality.display());
    if let Some(l) = &track.license {
        let _ = writeln!(s, "License: {} ({})", l.name, l.url);
    }
    let _ = writeln!(s);
    if let Some(d) = &track.description {
        let _ = writeln!(s, "{d}");
        let _ = writeln!(s);
    }
    if let Some(ly) = &track.lyrics {
        let _ = writeln!(s, "Lyrics:");
        for line in ly.lines() {
            let _ = writeln!(s, "  {line}");
        }
    }
    s
}

/// Write `info.txt` for a release into `dir`.
pub fn write_info(dir: &Path, release: &Release) -> Result<()> {
    let text = match release {
        Release::Album(a) => album_info_text(a),
        Release::Track(t) => track_info_text(t),
    };
    let path = dir.join("info.txt");
    std::fs::write(&path, text).map_err(|e| Error::io(&path, e))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Album, Quality, Track};

    fn sample_album() -> Album {
        Album {
            title: "Album".into(),
            artist: "Artist".into(),
            release_date: Some("2023-01-01".into()),
            artwork: None,
            description: Some("A great album.".into()),
            license: None,
            is_free: true,
            tracks: vec![Track {
                number: 1,
                title: "Song".into(),
                duration_secs: 100.0,
                stream_url: "x".into(),
                artwork: None,
                quality: Quality::new(44100, 16),
                description: Some("Track note.".into()),
                lyrics: Some("la la".into()),
                license: None,
                is_free: true,
                has_free_download: false,
                title_link: None,
                is_available: true,
                album_title: None,
                artist: None,
                extra: Default::default(),
                ..Default::default()
            }],
            url: "u".into(),
            ..Default::default()
        }
    }

    #[test]
    fn renders_album_info() {
        let t = album_info_text(&sample_album());
        assert!(t.contains("Album"));
        assert!(t.contains("Released: 2023-01-01"));
        assert!(t.contains("44.1 kHz / 16 bit"));
        assert!(t.contains("1. Song"));
        assert!(t.contains("la la"));
    }

    #[test]
    fn date_display_avoids_timestamps_and_uses_placeholder() {
        assert_eq!(
            display_release_date(Some("24 Jul 2023 00:00:00 GMT")),
            "2023-07-24"
        );
        assert_eq!(
            display_release_date(Some("2023-07-24T00:00:00Z")),
            "2023-07-24"
        );
        assert_eq!(display_release_date(None), "00 Mon 0000");
        assert_eq!(display_release_date(Some("")), "00 Mon 0000");

        let mut a = sample_album();
        a.release_date = None;
        let text = album_info_text(&a);
        assert!(text.contains("Released: 00 Mon 0000"));
        assert!(!text.contains("00:00:00 GMT"));
    }
}
