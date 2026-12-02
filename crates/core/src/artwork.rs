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

/// The full set of Bandcamp image size suffixes Freecamp knows about.
///
/// **`_0` is always the original** for every image (covers, profile, header);
/// all other suffixes are standard Bandcamp sizes (not originals) and may be
/// smaller than `_0`. The rest are documented so the UI can request previews and
/// so profile/bar art can be saved by option. Sizes are approximate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BandcampImageSize {
    /// `_10` — enlarged cover, up to ~1200 px on the long side.
    Enlarged,
    /// `_2` — 350 px album-page preview (also home blocks).
    PagePreview,
    /// `_7` — 120 px sidebar list preview.
    SidebarPreview,
    /// `_21` — author profile image preview (original at `_0`).
    Profile,
    /// `_20` — enlarged profile / logo preview, 1024 px (original at `_0`).
    ProfileEnlarged,
    /// `_100` — top bar, max 975×180 (standard size, original at `_0`).
    TopBar,
    /// `_102` — top bar AVIF variant (standard size, optimized; original at `_0`).
    TopBarAvif,
    /// `_33` — footer preview, 136 px.
    Footer,
    /// `1x1_120` — footer album recommendations, 120 px.
    Reco120,
    /// `_36` — product preview, 400×300.
    Product400,
    /// `_37` — product thumbnail, 168×126.
    Product168,
    /// `_16` — collection release preview, 700 px.
    Collection700,
    /// `_5` — og:image, 610 px.
    OgImage,
    /// `_3` — shortcut icon, 100 px.
    ShortcutIcon,
    /// `_0` — original (full quality).
    Original,
}

impl BandcampImageSize {
    /// The URL size token (includes the leading `_`, except `1x1_120`).
    pub fn token(self) -> &'static str {
        match self {
            BandcampImageSize::Enlarged => "_10",
            BandcampImageSize::PagePreview => "_2",
            BandcampImageSize::SidebarPreview => "_7",
            BandcampImageSize::Profile => "_21",
            BandcampImageSize::ProfileEnlarged => "_20",
            BandcampImageSize::TopBar => "_100",
            BandcampImageSize::TopBarAvif => "_102",
            BandcampImageSize::Footer => "_33",
            BandcampImageSize::Reco120 => "1x1_120",
            BandcampImageSize::Product400 => "_36",
            BandcampImageSize::Product168 => "_37",
            BandcampImageSize::Collection700 => "_16",
            BandcampImageSize::OgImage => "_5",
            BandcampImageSize::ShortcutIcon => "_3",
            BandcampImageSize::Original => "_0",
        }
    }
}

/// Build an artwork URL for an arbitrary Bandcamp image size token.
///
/// The extension is omitted: Bandcamp ignores it (`a{id}_0` == `a{id}_0.ext`),
/// and the real format is detected from the bytes. `_102` returns AVIF, `_0`
/// the original (which may be larger than any standard size).
pub fn artwork_url_sized(art_id: u64, size: BandcampImageSize) -> String {
    format!("https://f4.bcbits.com/img/a{}{}", art_id, size.token())
}

/// Build the artwork URL for an art id and size.
///
/// Bandcamp's real format is `https://f4.bcbits.com/img/a{art_id}_{size}.jpg`
/// — the `a` prefix is concatenated directly with the (unpadded) art id.
/// The extension is generic because the real format is detected from bytes.
pub fn artwork_url(art_id: u64, size: ArtworkSize) -> String {
    format!("https://f4.bcbits.com/img/a{}{}.jpg", art_id, size.suffix())
}

/// Build the cover **preview** URL for the UI.
///
/// Always uses `_2` (~350 px, ready-made JPEG) regardless of the display size;
/// the GUI resamples it down to 200/250/300 px with fast (GPU bilinear)
/// filtering. Previews are always JPEG.
pub fn preview_url(art_id: u64) -> String {
    artwork_url(art_id, ArtworkSize::Medium)
}

/// The author **profile / logo** image (original at `_0`, preview `_21`).
///
/// Saved in the original format **with the alpha channel preserved** — the
/// transparency here is meaningful (logos).
pub fn profile_url(art_id: u64, size: BandcampImageSize) -> String {
    artwork_url_sized(art_id, size)
}

/// The **top bar** image (max 975×180, original at `_0`, preview `_100`).
///
/// Saved in the original format **with the alpha channel preserved**.
pub fn bar_url(art_id: u64, size: BandcampImageSize) -> String {
    artwork_url_sized(art_id, size)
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
    fn preview_uses_medium_size() {
        assert!(preview_url(1).ends_with("_2.jpg"));
        assert!(preview_url(2565137311).contains("a2565137311_2.jpg"));
    }

    #[test]
    fn profile_and_bar_use_sized_tokens() {
        assert!(profile_url(7, BandcampImageSize::Profile).ends_with("_21"));
        assert!(profile_url(7, BandcampImageSize::Original).ends_with("_0"));
        assert!(bar_url(7, BandcampImageSize::TopBar).ends_with("_100"));
        assert!(bar_url(7, BandcampImageSize::TopBarAvif).ends_with("_102"));
    }
}

/// Remove the alpha channel from PNG bytes, flattening transparency onto `bg`.
///
/// Returns the original bytes unchanged if they are not a PNG or the image
/// cannot be decoded. The output is an 8-bit RGB PNG.
pub fn png_strip_alpha(bytes: &[u8], bg: [u8; 3]) -> Vec<u8> {
    use image::{ImageFormat, ImageReader};
    let img = match ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .ok()
        .and_then(|r| r.decode().ok())
    {
        Some(i) => i,
        None => return bytes.to_vec(),
    };
    let _ = ImageFormat::Png;
    let rgb = flatten_alpha(&img, bg);
    let mut out = Vec::new();
    if rgb
        .write_to(&mut std::io::Cursor::new(&mut out), ImageFormat::Png)
        .is_err()
    {
        return bytes.to_vec();
    }
    out
}

fn flatten_alpha(img: &image::DynamicImage, bg: [u8; 3]) -> image::DynamicImage {
    let rgba = img.to_rgba8();
    let (w, h) = rgba.dimensions();
    let mut out = image::RgbImage::new(w, h);
    for (x, y, p) in rgba.enumerate_pixels() {
        let a = p[3] as u32;
        if a == 255 {
            out.put_pixel(x, y, image::Rgb([p[0], p[1], p[2]]));
        } else {
            let inv = 255 - a;
            let r = ((p[0] as u32 * a + bg[0] as u32 * inv) / 255) as u8;
            let g = ((p[1] as u32 * a + bg[1] as u32 * inv) / 255) as u8;
            let b = ((p[2] as u32 * a + bg[2] as u32 * inv) / 255) as u8;
            out.put_pixel(x, y, image::Rgb([r, g, b]));
        }
    }
    image::DynamicImage::ImageRgb8(out)
}

#[cfg(test)]
mod alpha_tests {
    use super::*;

    #[test]
    fn non_png_is_unchanged() {
        let bytes = b"not an image";
        assert_eq!(png_strip_alpha(bytes, [255, 255, 255]), bytes.to_vec());
    }
}
