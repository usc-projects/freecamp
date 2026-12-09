//! Portable-first configuration.
//!
//! Freecamp is portable by default: settings live in a `config.toml` next to the
//! executable. The user can opt into a per-user location (AppData on Windows,
//! `~/.config` on Linux, `~/Library` on macOS) or the registry (Windows only)
//! from within the settings UI.
//!
//! The on-disk format is TOML for human readability and easy agent editing. All
//! fields have sensible defaults via [`Settings::default`], and unknown fields are
//! tolerated on load so older/newer configs interoperate.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// Where settings are stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum ConfigLocation {
    /// Next to the executable (portable, default).
    #[default]
    Portable,
    /// Per-user config directory (AppData / `~/.config` / `~/Library`).
    User,
    /// Windows registry (falls back to `User` on other platforms).
    Registry,
}

/// Colour theme for the UI.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum Theme {
    /// Follow the operating system preference.
    #[default]
    System,
    /// Always light.
    Light,
    /// Always dark.
    Dark,
    /// Dark neutral gray (Photoshop-like).
    DarkGray,
    /// Light neutral gray.
    LightGray,
    /// Neutral mid-gray.
    Neutral,
}

/// How Shift-click range selection behaves in the release list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum RangeSelection {
    /// Add every row in the range to the current selection.
    Add,
    /// Toggle every row in the range (XOR / symmetric difference).
    #[default]
    Invert,
}

/// A custom colour used by the user's skin.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThemeColor {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl ThemeColor {
    /// Build an opaque colour.
    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b, a: 255 }
    }
}

/// Persisted main-window geometry.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(default)]
pub struct WindowState {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub maximized: bool,
    /// Left pane fraction of the main window width (default 30%).
    pub left_ratio: f32,
    /// Right pane fraction of the main window width (default 30%).
    pub right_ratio: f32,
    /// Link/log split fraction of the left pane (default 25%).
    pub link_ratio: f32,
    /// Release-table column widths (date/artist/album), persistent.
    pub col_date_w: f32,
    pub col_artist_w: f32,
    pub col_album_w: f32,
}

impl Default for WindowState {
    fn default() -> Self {
        Self {
            x: 100.0,
            y: 100.0,
            width: 1280.0,
            height: 820.0,
            maximized: false,
            left_ratio: 0.30,
            right_ratio: 0.30,
            link_ratio: 0.25,
            col_date_w: 110.0,
            col_artist_w: 180.0,
            col_album_w: 320.0,
        }
    }
}

/// User-editable palette. Missing entries fall back to the built-in skin.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Palette {
    pub background: Option<ThemeColor>,
    pub surface: Option<ThemeColor>,
    pub text: Option<ThemeColor>,
    pub accent: Option<ThemeColor>,
    pub progress: Option<ThemeColor>,
    pub progress_alt: Option<ThemeColor>,
}

/// Progress-bar rendering style.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ProgressStyle {
    /// Gradient mode: `none`, `horizontal`, `vertical`.
    pub gradient: String,
    /// Colour preset name (resolved against built-in presets or the palette).
    pub preset: String,
}

impl Default for ProgressStyle {
    fn default() -> Self {
        Self {
            gradient: "horizontal".to_string(),
            preset: "green".to_string(),
        }
    }
}

/// Download engine tuning.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct DownloadSettings {
    /// Maximum number of files downloaded concurrently.
    pub max_concurrent_files: usize,
    /// Maximum number of connections per file (multi-part).
    pub max_connections_per_file: usize,
    /// Maximum retry attempts per file.
    pub max_retries: usize,
    /// Cooldown between retries, in seconds.
    pub retry_cooldown_secs: u64,
    /// Resume partial files when possible.
    pub resume: bool,
    /// Delete incomplete files if resume fails.
    pub delete_incomplete_on_failure: bool,
}

impl Default for DownloadSettings {
    fn default() -> Self {
        Self {
            max_concurrent_files: 3,
            max_connections_per_file: 4,
            max_retries: 5,
            retry_cooldown_secs: 5,
            resume: true,
            delete_incomplete_on_failure: true,
        }
    }
}

/// Artwork handling.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ArtworkSettings {
    /// Save the album cover as a file in the album folder.
    pub save_in_folder: bool,
    /// Embed the cover in audio tags.
    pub save_in_tags: bool,
    /// Download per-track covers when distinct.
    pub save_track_covers: bool,
    /// Download all extra artwork found on the release page.
    pub save_extra_artwork: bool,
    /// Resize covers saved in the folder (0 = keep original).
    pub folder_max_size: u32,
    /// Resize covers embedded in tags (0 = keep original).
    pub tags_max_size: u32,
    /// Remove the alpha channel from PNG covers (flatten onto a background).
    pub png_strip_alpha: bool,
    /// Background colour used when flattening PNG alpha (RGB).
    pub png_alpha_background: [u8; 3],
    /// Save the profile image.
    pub save_profile_image: bool,
    /// Save the top-bar image.
    pub save_top_bar_image: bool,
    /// Strip alpha from covers.
    pub strip_alpha_covers: bool,
    /// Strip alpha from extra artwork.
    pub strip_alpha_extra: bool,
    /// Strip alpha from miscellaneous images (profile/bar).
    pub strip_alpha_misc: bool,
}

impl Default for ArtworkSettings {
    fn default() -> Self {
        Self {
            save_in_folder: true,
            save_in_tags: true,
            save_track_covers: true,
            save_extra_artwork: false,
            folder_max_size: 0,
            tags_max_size: 0,
            png_strip_alpha: false,
            png_alpha_background: [255, 255, 255],
            save_profile_image: true,
            save_top_bar_image: true,
            strip_alpha_covers: false,
            strip_alpha_extra: false,
            strip_alpha_misc: false,
        }
    }
}

/// Tagging behaviour.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct TagSettings {
    /// Write tags to downloaded files.
    pub modify_tags: bool,
    /// Write the album description to `info.txt`.
    pub write_info_txt: bool,
    /// Split `Artist - Title` track names for various-artists releases.
    pub split_various_artists: bool,
    /// Force the album artist onto every track.
    pub assign_album_artist: bool,
    /// Field order shown in the tag panel (foobar2000-style).
    pub field_order: Vec<String>,
    /// Extra custom fields the user added (name → pattern).
    pub custom_fields: Vec<(String, String)>,
}

impl Default for TagSettings {
    fn default() -> Self {
        Self {
            modify_tags: true,
            write_info_txt: true,
            split_various_artists: false,
            assign_album_artist: false,
            field_order: default_field_order(),
            custom_fields: Vec::new(),
        }
    }
}

/// The default tag-panel field order.
pub fn default_field_order() -> Vec<String> {
    [
        "Artist",
        "Album Artist",
        "Album",
        "Title",
        "Track",
        "Year",
        "Genre",
        "Comment",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect()
}

/// Free-download (name-your-price) behaviour.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct FreeSettings {
    /// Preferred download format for free downloads.
    pub format: String,
    /// Country reported to Bandcamp's email-download form.
    pub country: String,
    /// Postal code reported to Bandcamp's email-download form.
    pub postcode: String,
    /// Ordered list of disposable-mail providers to try.
    pub mail_providers: Vec<String>,
    /// Check provider availability before starting.
    pub check_providers: bool,
}

impl Default for FreeSettings {
    fn default() -> Self {
        Self {
            format: "FLAC".to_string(),
            country: "United States".to_string(),
            postcode: "00000".to_string(),
            mail_providers: vec![
                "guerrillamail".to_string(),
                "mail.tm".to_string(),
                "1secmail".to_string(),
            ],
            check_providers: true,
        }
    }
}

/// The full settings document.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Where this file is stored (informational; set on load/save).
    pub location: ConfigLocation,
    /// UI theme.
    pub theme: Theme,
    /// Custom palette overrides.
    pub palette: Palette,
    /// Progress-bar style.
    pub progress_style: ProgressStyle,
    /// Default download path (empty = ask each time / use cwd).
    pub download_path: String,
    /// Default save pattern (foobar2000 title formatting).
    pub pattern: String,
    /// Cover thumbnail size in the UI: one of 200/250/300.
    pub cover_size: u32,
    /// Shift-click behaviour in the release list.
    pub range_selection: RangeSelection,
    /// Download engine tuning.
    pub download: DownloadSettings,
    /// Artwork handling.
    pub artwork: ArtworkSettings,
    /// Tagging behaviour.
    pub tags: TagSettings,
    /// Free-download behaviour.
    pub free: FreeSettings,
    /// UI language tag (e.g. `en`, `ru`); empty = auto-detect.
    pub language: String,
    /// Path to a Netscape `cookies.txt` (for purchased releases).
    /// Empty = look for `cookies.txt` next to the executable (portable).
    pub cookies_file: String,
    /// Persisted main-window geometry.
    pub window: WindowState,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            location: ConfigLocation::Portable,
            theme: Theme::System,
            palette: Palette::default(),
            progress_style: ProgressStyle::default(),
            download_path: String::new(),
            pattern: "%artist%/%album%/%tracknumber% - %title%".to_string(),
            cover_size: 250,
            range_selection: RangeSelection::default(),
            download: DownloadSettings::default(),
            artwork: ArtworkSettings::default(),
            tags: TagSettings::default(),
            free: FreeSettings::default(),
            language: String::new(),
            cookies_file: String::new(),
            window: WindowState::default(),
        }
    }
}

/// Resolve the directory that holds `config.toml` for the given location.
///
/// * `Portable` → the executable's directory.
/// * `User` → the platform config directory joined with `freecamp`.
/// * `Registry` → same as `User` on non-Windows platforms.
pub fn config_dir(location: ConfigLocation, exe_dir: &Path) -> PathBuf {
    match location {
        ConfigLocation::Portable => exe_dir.to_path_buf(),
        ConfigLocation::User | ConfigLocation::Registry => {
            if let Some(base) = directories::BaseDirs::new() {
                let base = if cfg!(windows) {
                    base.config_dir().to_path_buf()
                } else {
                    base.home_dir().join(".config")
                };
                base.join("freecamp")
            } else {
                exe_dir.to_path_buf()
            }
        }
    }
}

/// The path to `config.toml` for the given location.
pub fn config_path(location: ConfigLocation, exe_dir: &Path) -> PathBuf {
    config_dir(location, exe_dir).join("config.json")
}

/// Load settings from `path`, returning defaults if the file is missing.
pub fn load(path: &Path) -> Settings {
    if let Ok(text) = std::fs::read_to_string(path) {
        if let Ok(s) = serde_json::from_str(&text) {
            return s;
        }
        if let Ok(s) = toml::from_str(&text) {
            return s;
        }
    }
    Settings::default()
}

fn sort_json(v: &mut serde_json::Value) {
    match v {
        serde_json::Value::Object(map) => {
            let old = std::mem::take(map);
            let mut sorted: Vec<(String, serde_json::Value)> = old.into_iter().collect();
            sorted.sort_by(|a, b| a.0.cmp(&b.0));
            for (k, mut val) in sorted {
                sort_json(&mut val);
                map.insert(k, val);
            }
        }
        serde_json::Value::Array(items) => {
            for item in items {
                sort_json(item);
            }
        }
        _ => {}
    }
}

/// Save settings to `path` as readable, sorted JSON with tab indentation.
pub fn save(path: &Path, settings: &Settings) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut value = serde_json::to_value(settings).map_err(std::io::Error::other)?;
    sort_json(&mut value);
    let pretty = serde_json::to_string_pretty(&value).map_err(std::io::Error::other)?;
    let text = pretty
        .lines()
        .map(|line| {
            let indent = line.len() - line.trim_start().len();
            format!("{}{}", "\t".repeat(indent / 2), line.trim_start())
        })
        .collect::<Vec<_>>()
        .join("\n");
    std::fs::write(path, text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_roundtrip() {
        let s = Settings::default();
        let text = toml::to_string_pretty(&s).unwrap();
        let back: Settings = toml::from_str(&text).unwrap();
        assert_eq!(back.cover_size, 250);
        assert_eq!(back.download.max_connections_per_file, 4);
        assert_eq!(back.free.format, "FLAC");
    }

    #[test]
    fn unknown_fields_are_tolerated() {
        let text = "cover_size = 300\nunknown_field = 42\n";
        let s: Settings = toml::from_str(text).unwrap();
        assert_eq!(s.cover_size, 300);
    }

    #[test]
    fn range_selection_defaults_to_invert_and_roundtrips() {
        let s = Settings::default();
        assert_eq!(s.range_selection, RangeSelection::Invert);
        let text = toml::to_string_pretty(&s).unwrap();
        let back: Settings = toml::from_str(&text).unwrap();
        assert_eq!(back.range_selection, RangeSelection::Invert);
    }

    #[test]
    fn old_configs_get_default_window_split_ratios() {
        let s: Settings = toml::from_str("[window]\nwidth = 1200.0\n").unwrap();
        assert!((s.window.link_ratio - 0.25).abs() < f32::EPSILON);
        assert!((s.window.left_ratio - 0.30).abs() < f32::EPSILON);
    }
}
