//! Artwork discovery, sizing and signature detection.
//!
//! Bandcamp serves covers at several pre-generated sizes via an `art_id`:
//!
//! ```text
//! https://f4.bcbits.com/img/a/{art_id:010d}_{size}.{ext}
//! ```
//!
//! The original is always `_0` (with whatever extension the original used).
//! Crucially, **the file type is detected from the magic bytes (signature),
//! not from the URL extension** — this fixes the "everything saved as .jpg" bug.
//!
//! Sizes confirmed across pages: `_10` (~120 px), `_2` (~350 px), `_7` (~700 px),
//! `_0` (original).

/// A detected image container format.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageFormat {
    Jpeg,
    Png,
    WebP,
    Gif,
    Bmp,
    Tiff,
    Unknown,
}

impl ImageFormat {
    /// The canonical file extension (lowercase, with leading dot).
    pub fn extension(self) -> &'static str {
        match self {
            ImageFormat::Jpeg => ".jpg",
            ImageFormat::Png => ".png",
            ImageFormat::WebP => ".webp",
            ImageFormat::Gif => ".gif",
            ImageFormat::Bmp => ".bmp",
            ImageFormat::Tiff => ".tiff",
            ImageFormat::Unknown => ".bin",
        }
    }

    /// A short MIME type.
    pub fn mime(self) -> &'static str {
        match self {
            ImageFormat::Jpeg => "image/jpeg",
            ImageFormat::Png => "image/png",
            ImageFormat::WebP => "image/webp",
            ImageFormat::Gif => "image/gif",
            ImageFormat::Bmp => "image/bmp",
            ImageFormat::Tiff => "image/tiff",
            ImageFormat::Unknown => "application/octet-stream",
        }
    }

    /// Detect the format from the leading bytes (magic signature).
    pub fn detect(bytes: &[u8]) -> Self {
        if bytes.len() >= 3 && &bytes[0..3] == b"\xFF\xD8\xFF" {
            return ImageFormat::Jpeg;
        }
        if bytes.len() >= 8 && &bytes[0..8] == b"\x89PNG\r\n\x1A\n" {
            return ImageFormat::Png;
        }
        if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
            return ImageFormat::WebP;
        }
        if bytes.len() >= 6 && (&bytes[0..6] == b"GIF87a" || &bytes[0..6] == b"GIF89a") {
            return ImageFormat::Gif;
        }
        if bytes.len() >= 2 && &bytes[0..2] == b"BM" {
            return ImageFormat::Bmp;
        }
        if bytes.len() >= 4 && (&bytes[0..4] == b"II*\0" || &bytes[0..4] == b"MM\0*") {
            return ImageFormat::Tiff;
        }
        ImageFormat::Unknown
    }
}

/// The artwork sizes Bandcamp exposes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArtworkSize {
    /// ~120 px thumbnail.
    Tiny,
    /// ~350 px medium.
    Medium,
    /// ~700 px large.
    Large,
    /// Original (`_0`).
    Original,
}

impl ArtworkSize {
    /// The URL size suffix.
    pub fn suffix(self) -> &'static str {
        match self {
            ArtworkSize::Tiny => "_10",
            ArtworkSize::Medium => "_2",
            ArtworkSize::Large => "_7",
            ArtworkSize::Original => "_0",
        }
    }
}

/// Build the artwork URL for an art id and size.
///
/// Bandcamp's real format is `https://f4.bcbits.com/img/a{art_id}_{size}.jpg`
/// — the `a` prefix is concatenated directly with the (unpadded) art id.
/// The extension is generic because the real format is detected from bytes.
pub fn artwork_url(art_id: u64, size: ArtworkSize) -> String {
    format!("https://f4.bcbits.com/img/a{}{}.jpg", art_id, size.suffix())
}

/// Build a thumbnail URL at roughly the given pixel size (for the UI preview).
///
/// Bandcamp only offers fixed sizes, so we pick the closest.
pub fn thumbnail_url(art_id: u64, target_px: u32) -> String {
    let size = if target_px <= 160 {
        ArtworkSize::Tiny
    } else if target_px <= 450 {
        ArtworkSize::Medium
    } else {
        ArtworkSize::Large
    };
    artwork_url(art_id, size)
}

/// The best file name for downloaded artwork, using the detected format.
pub fn artwork_filename(base: &str, format: ImageFormat) -> String {
    format!("{base}{}", format.extension())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn url_uses_art_id_and_size() {
        assert_eq!(
            artwork_url(42, ArtworkSize::Original),
            "https://f4.bcbits.com/img/a42_0.jpg"
        );
        assert_eq!(
            artwork_url(42, ArtworkSize::Large),
            "https://f4.bcbits.com/img/a42_7.jpg"
        );
        assert_eq!(
            artwork_url(2565137311, ArtworkSize::Medium),
            "https://f4.bcbits.com/img/a2565137311_2.jpg"
        );
    }

    #[test]
    fn detects_signatures() {
        assert_eq!(
            ImageFormat::detect(&[0xFF, 0xD8, 0xFF, 0xE0]),
            ImageFormat::Jpeg
        );
        assert_eq!(
            ImageFormat::detect(b"\x89PNG\r\n\x1A\n...."),
            ImageFormat::Png
        );
        assert_eq!(
            ImageFormat::detect(b"RIFF\x00\x00\x00\x00WEBP"),
            ImageFormat::WebP
        );
        assert_eq!(ImageFormat::detect(b"GIF89a..."), ImageFormat::Gif);
        assert_eq!(ImageFormat::detect(b"BM\x00\x00"), ImageFormat::Bmp);
        assert_eq!(ImageFormat::detect(b"II*\x00"), ImageFormat::Tiff);
        assert_eq!(ImageFormat::detect(b"not an image"), ImageFormat::Unknown);
    }

    #[test]
    fn extensions() {
        assert_eq!(ImageFormat::Png.extension(), ".png");
        assert_eq!(ImageFormat::WebP.extension(), ".webp");
        assert_eq!(ImageFormat::Jpeg.mime(), "image/jpeg");
    }

    #[test]
    fn thumbnail_picks_size() {
        assert!(thumbnail_url(1, 100).ends_with("_10.jpg"));
        assert!(thumbnail_url(1, 300).ends_with("_2.jpg"));
        assert!(thumbnail_url(1, 600).ends_with("_7.jpg"));
    }
}
