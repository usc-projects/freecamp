//! `info.txt` generation.
//!
//! Freecamp can write a human-readable `info.txt` next to the downloaded audio,
//! containing the full release description, credits, per-track notes/lyrics and
//! licence information.

use std::fmt::Write;
use std::path::Path;

use crate::error::{Error, Result};
use crate::model::{Album, Release, Track};

/// Render the `info.txt` body for an album.
pub fn album_info_text(album: &Album) -> String {
    let mut s = String::new();
    let _ = writeln!(s, "{}", album.title);
    let _ = writeln!(s, "{}", album.artist);
    if let Some(d) = &album.release_date {
        let _ = writeln!(s, "Released: {d}");
    }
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
            }],
            url: "u".into(),
        }
    }

    #[test]
    fn renders_album_info() {
        let t = album_info_text(&sample_album());
        assert!(t.contains("Album"));
        assert!(t.contains("44.1 kHz / 16 bit"));
        assert!(t.contains("1. Song"));
        assert!(t.contains("la la"));
    }
}
