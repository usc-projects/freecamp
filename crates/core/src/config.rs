//! Portable-first configuration.
//!
//! Freecamp is portable by default: settings live in `config.json` next to the
//! executable. The user can opt into a per-user location (Roaming AppData on
//! Windows, the XDG config dir on Linux, `~/Library/Application Support` on
//! macOS) from within the settings UI. Registry storage was removed; legacy
//! `"Registry"` values in old files load as [`ConfigLocation::User`].
//!
//! The on-disk format is JSON (sorted keys, tab indent) for human readability
//! and easy agent editing; legacy TOML files named `config.json` are still
//! readable on load. Persistence uses a two-file protocol (primary +
//! last-known-good backup) with atomic temp-file-then-rename writes, and is
//! written only on normal application exit — Apply changes active settings
//! in memory only. Loading validates field-by-field against a fixed schema:
//! an invalid scalar falls back to that field's default, a structurally
//! invalid nested object falls back to its default object.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// Where settings are stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum ConfigLocation {
    /// Next to the executable (portable, default).
    #[default]
    Portable,
    /// Per-user config directory (Roaming AppData / XDG / Application Support).
    #[serde(alias = "Registry")]
    User,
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

/// Interface density preset (GUI acceptance corrections §6): one
/// persisted choice that scales spacing, padding and row heights
/// through the GUI token system. Typography sizes are unaffected.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum Density {
    /// Default rhythm: panel padding 12, album rows 28.
    #[default]
    Standard,
    /// Tighter spacing and rows for small screens.
    Compact,
    /// Minimum spacing for maximum content on small displays.
    UltraCompact,
}

/// A custom colour used by the user's skin.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ThemeColor {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Default for ThemeColor {
    fn default() -> Self {
        Self {
            r: 0,
            g: 0,
            b: 0,
            a: 255,
        }
    }
}

impl ThemeColor {
    /// Build an opaque colour.
    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b, a: 255 }
    }
}

/// Persisted main-window geometry.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WindowState {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub maximized: bool,
    /// Left pane fraction of the main window width (default 25%).
    pub left_ratio: f32,
    /// Right pane fraction of the main window width (default 30%).
    pub right_ratio: f32,
    /// Link/log split fraction of the left pane (default 25%).
    pub link_ratio: f32,
    /// Release-table column widths (date/artist/album), persistent.
    pub col_date_w: f32,
    pub col_artist_w: f32,
    pub col_album_w: f32,
    /// Title column width (track titles in Queue; track counts/titles
    /// in Collection), persistent.
    pub col_title_w: f32,
    /// Duration column width, persistent.
    pub col_duration_w: f32,
    /// Params (sample rate/bit depth) column width, persistent.
    pub col_params_w: f32,
    /// Download Format column width, persistent.
    pub col_format_w: f32,
}

impl Default for WindowState {
    fn default() -> Self {
        Self {
            x: 100.0,
            y: 100.0,
            width: 1280.0,
            height: 820.0,
            maximized: false,
            left_ratio: 0.25,
            right_ratio: 0.30,
            link_ratio: 0.25,
            col_date_w: 110.0,
            col_artist_w: 180.0,
            col_album_w: 320.0,
            col_title_w: 220.0,
            col_duration_w: 40.0,
            col_params_w: 50.0,
            col_format_w: 70.0,
        }
    }
}

/// User-editable palette. Missing entries fall back to the built-in skin.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Palette {
    pub background: Option<ThemeColor>,
    pub surface: Option<ThemeColor>,
    pub text: Option<ThemeColor>,
    pub accent: Option<ThemeColor>,
    pub progress: Option<ThemeColor>,
    pub progress_alt: Option<ThemeColor>,
}

/// Soft semantic colours for catalogue status icons (Stage 3E).
/// Each status category has its own colour; all are user-configurable.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct StatusColors {
    pub yellow: ThemeColor,
    pub red: ThemeColor,
    pub blue: ThemeColor,
    pub green: ThemeColor,
    pub orange: ThemeColor,
    pub purple: ThemeColor,
    pub pink: ThemeColor,
    pub neutral: ThemeColor,
}

impl Default for StatusColors {
    fn default() -> Self {
        Self {
            yellow: ThemeColor::rgb(232, 200, 106),
            red: ThemeColor::rgb(224, 122, 106),
            blue: ThemeColor::rgb(122, 168, 216),
            green: ThemeColor::rgb(134, 187, 122),
            orange: ThemeColor::rgb(232, 160, 92),
            purple: ThemeColor::rgb(180, 148, 199),
            pink: ThemeColor::rgb(232, 160, 180),
            neutral: ThemeColor::rgb(154, 160, 166),
        }
    }
}

/// Progress-bar rendering style.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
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
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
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
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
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
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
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
    /// Extra custom fields the user added. Each field carries an
    /// independent human-readable display name and a technical slug used
    /// as the `%slug%` pattern token.
    pub custom_fields: Vec<CustomField>,
}

/// A user-defined custom metadata field.
///
/// The display name is shown to the user; the slug is the technical
/// identifier used as a `%slug%` pattern token. They are independent
/// values: changing the display name never changes the slug.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CustomField {
    pub display_name: String,
    pub slug: String,
    pub multiline: bool,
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
    // Canonical standard metadata fields (Stage 4C). `Subtitle`,
    // `Subdate` and `Collection` are user fields, not standard Freecamp
    // metadata — they are kept readable from existing files via
    // `TagData` but are not presented as standard system fields; users
    // can add them through Custom Metadata Fields instead.
    [
        "Artist",
        "Title",
        "Album",
        "Date",
        "Genre",
        "Composer",
        "Performer",
        "Album Artist",
        "Track",
        "Tracks",
        "Disc",
        "Discs",
        "Label",
        "Catalog",
        "Comment",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect()
}

/// Normalize a display name into a stable slug: lowercase, runs of
/// non-alphanumeric characters collapsed to a single dash, no leading or
/// trailing dashes. Empty when the name has no alphanumeric characters.
pub fn normalize_slug(name: &str) -> String {
    let mut out = String::new();
    let mut prev_dash = true;
    for c in name.to_lowercase().chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c);
            prev_dash = false;
        } else if !prev_dash {
            out.push('-');
            prev_dash = true;
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    out
}

/// Slugs reserved for the standard metadata fields. Custom slugs must not
/// collide with these (comparison is case-insensitive).
pub fn reserved_slugs() -> Vec<String> {
    default_field_order()
        .iter()
        .map(|name| name.to_lowercase())
        .collect()
}

/// Validate a user-provided custom-field slug.
///
/// Returns an error with a user-facing message when the slug is empty,
/// uses disallowed characters, collides with a reserved standard-field
/// slug, or duplicates an existing custom slug (case-insensitively).
pub fn validate_slug(
    slug: &str,
    reserved: &[String],
    existing: &[String],
) -> Result<String, String> {
    let normalized = normalize_slug(slug);
    if normalized.is_empty() {
        return Err("Slug cannot be empty.".to_string());
    }
    if normalized != slug {
        return Err(
            "Slug may only contain lowercase letters, digits and dashes, with no leading \
                    or trailing dash (e.g. \"release-country\")."
                .to_string(),
        );
    }
    let lower = slug.to_lowercase();
    if reserved.contains(&lower) {
        return Err(format!(
            "Slug “{}” is reserved for a standard metadata field.",
            slug
        ));
    }
    if existing.iter().any(|e| e.to_lowercase() == lower) {
        return Err(format!(
            "Slug “{}” is already used by another custom field.",
            slug
        ));
    }
    Ok(normalized)
}

/// Free-download (name-your-price) behaviour.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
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
    /// Free List capacity in unique releases (standalone tracks count as
    /// one). Clamped to 1..=9999 on load/apply; default 1000.
    pub list_limit: usize,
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
            list_limit: 1000,
        }
    }
}

/// The full settings document.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Configuration schema version (migration marker; currently 2).
    pub schema: u32,
    /// Where this file is stored (informational; set on load/save).
    pub location: ConfigLocation,
    /// UI theme.
    pub theme: Theme,
    /// Custom palette overrides.
    pub palette: Palette,
    /// Status icon colours.
    pub status_colors: StatusColors,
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
    /// Interface density preset (spacing/row-height scale).
    pub density: Density,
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
            schema: 2,
            location: ConfigLocation::Portable,
            theme: Theme::System,
            palette: Palette::default(),
            status_colors: StatusColors::default(),
            progress_style: ProgressStyle::default(),
            download_path: String::new(),
            // Default separator follows the OS (`\` on Windows, `/`
            // elsewhere); parsing accepts both on every platform.
            pattern: format!(
                "%artist%{sep}%album%{sep}%tracknumber% - %title%",
                sep = std::path::MAIN_SEPARATOR_STR
            ),
            cover_size: 250,
            range_selection: RangeSelection::default(),
            density: Density::default(),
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

/// Resolve the directory that holds `config.json` for the given location.
///
/// * `Portable` → `data/` inside the executable's directory.
/// * `User` → Windows: Roaming AppData `freecamp`; Linux: XDG config dir
///   `freecamp`; macOS: `~/Library/Application Support/Freecamp`.
pub fn config_dir(location: ConfigLocation, exe_dir: &Path) -> PathBuf {
    match location {
        ConfigLocation::Portable => exe_dir.join("data"),
        ConfigLocation::User => {
            #[cfg(target_os = "macos")]
            {
                if let Some(base) = directories::BaseDirs::new() {
                    return base.home_dir().join("Library/Application Support/Freecamp");
                }
            }
            if let Some(base) = directories::BaseDirs::new() {
                base.config_dir().join("freecamp")
            } else {
                exe_dir.to_path_buf()
            }
        }
    }
}

/// The path to `config.json` for the given location.
pub fn config_path(location: ConfigLocation, exe_dir: &Path) -> PathBuf {
    config_dir(location, exe_dir).join("config.json")
}

/// Resolve the shared data directory (config + ledger + session snapshot)
/// for a profile, deterministically:
///
/// 1. Portable directory, when a portable `config.json` exists there.
/// 2. Per-user directory, when a user `config.json` exists there (macOS:
///    the legacy `~/.config/freecamp/config.json` also counts).
/// 3. Portable directory (the default) when neither exists.
///
/// The ledger therefore lives beside the configuration actually in use,
/// and GUI and CLI agree on it for the same profile. Portable behaviour
/// stays explicit: a portable `data/config.json` next to the executable
/// always wins. Files from the pre-`data/` layout (in the executable
/// directory itself) are never consulted or migrated.
pub fn resolve_data_dir(exe_dir: &Path) -> PathBuf {
    let portable = config_dir(ConfigLocation::Portable, exe_dir);
    let user = config_dir(ConfigLocation::User, exe_dir);
    #[cfg(target_os = "macos")]
    let legacy_exists = legacy_macos_config_path()
        .map(|p| p.exists())
        .unwrap_or(false);
    #[cfg(not(target_os = "macos"))]
    let legacy_exists = false;
    resolve_data_dir_in(
        &portable,
        &user,
        portable.join("config.json").exists(),
        user.join("config.json").exists() || legacy_exists,
    )
}

fn resolve_data_dir_in(
    portable: &Path,
    user: &Path,
    portable_has_config: bool,
    user_has_config: bool,
) -> PathBuf {
    if portable_has_config {
        portable.to_path_buf()
    } else if user_has_config {
        user.to_path_buf()
    } else {
        portable.to_path_buf()
    }
}

/// The shared ledger path for a profile: `freecamp.db` in the resolved
/// data directory. GUI and CLI both use this.
pub fn ledger_path_for_exe(exe_dir: &Path) -> PathBuf {
    resolve_data_dir(exe_dir).join("freecamp.db")
}

/// The backup path paired with a primary config path (`config.json.bak`).
pub fn backup_path(path: &Path) -> PathBuf {
    PathBuf::from(format!("{}.bak", path.display()))
}

/// The legacy macOS location used before Application Support was adopted
/// (`~/.config/freecamp/config.json`), for copy-forward migration.
pub fn legacy_macos_config_path() -> Option<PathBuf> {
    directories::BaseDirs::new().map(|b| b.home_dir().join(".config/freecamp/config.json"))
}

/// Failure to acquire the exclusive profile lock.
#[derive(Debug)]
pub enum ProfileLockError {
    /// Another process already holds this profile's lock.
    Held(PathBuf),
    /// Underlying IO failure.
    Io(std::io::Error),
}

impl std::fmt::Display for ProfileLockError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ProfileLockError::Held(p) => write!(
                f,
                "another Freecamp process is already using this profile ({})",
                p.display()
            ),
            ProfileLockError::Io(e) => write!(f, "profile lock error: {e}"),
        }
    }
}

impl std::error::Error for ProfileLockError {}

/// An exclusive cross-process lock on one profile's data directory.
///
/// Exactly one GUI/CLI process may own a profile at a time. The owner
/// acquires the lock at startup **before** opening the ledger, so ledger
/// startup recovery (`recover_incomplete_jobs` on open) can never move
/// jobs that belong to a live peer process. The lock is an OS advisory
/// flock (via `fs2`) on `freecamp.lock` in the data directory: it is
/// released automatically when the holding process exits or the handle
/// is dropped, never blocks, and leaves the (unlocked) file behind.
pub struct ProfileLock {
    file: std::fs::File,
    path: PathBuf,
}

impl ProfileLock {
    /// Acquire the lock for a concrete data directory.
    pub fn acquire(dir: &Path) -> Result<Self, ProfileLockError> {
        use fs2::FileExt;
        std::fs::create_dir_all(dir).map_err(ProfileLockError::Io)?;
        let path = dir.join("freecamp.lock");
        let file = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(&path)
            .map_err(ProfileLockError::Io)?;
        match file.try_lock_exclusive() {
            Ok(()) => Ok(Self { file, path }),
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                Err(ProfileLockError::Held(path))
            }
            Err(e) => Err(ProfileLockError::Io(e)),
        }
    }

    /// Acquire the lock for the profile resolved from `exe_dir`
    /// (the same resolution the ledger path uses).
    pub fn acquire_for_exe(exe_dir: &Path) -> Result<Self, ProfileLockError> {
        Self::acquire(&resolve_data_dir(exe_dir))
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for ProfileLock {
    fn drop(&mut self) {
        // Fully-qualified trait call: MSRV-safe (inherent File::unlock is 1.89+).
        let _ = fs2::FileExt::unlock(&self.file);
    }
}

/// Write `bytes` to `path` atomically: temp file in the same directory,
/// flush + sync, then rename over the destination.
pub fn atomic_write(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let file_name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "config.json".to_string());
    let tmp = path.with_file_name(format!(".{file_name}.tmp"));
    {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(bytes)?;
        f.flush()?;
        f.sync_all()?;
    }
    std::fs::rename(&tmp, path)?;
    #[cfg(unix)]
    if let Some(parent) = path.parent() {
        if let Ok(dir) = std::fs::File::open(parent) {
            let _ = dir.sync_all();
        }
    }
    Ok(())
}

/// Where a loaded configuration came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoadSource {
    Primary,
    Backup,
    DefaultsAbsent,
    DefaultsBothCorrupt,
}

/// Outcome of [`load2`]: the settings plus what happened during recovery.
#[derive(Debug, Clone)]
pub struct LoadOutcome {
    pub settings: Settings,
    pub source: LoadSource,
    /// A backup was created from a valid primary that had none.
    pub backup_created: bool,
    /// The primary was restored from the backup.
    pub primary_restored: bool,
    /// A corrupt file was preserved under this name for diagnostics.
    pub corrupt_preserved: Option<PathBuf>,
}

fn corrupt_sibling(path: &Path) -> PathBuf {
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    PathBuf::from(format!("{}.corrupt-{ts}.json", path.display()))
}

/// Load settings with the two-file recovery protocol:
///
/// 1. Try the primary; validate/normalize. If valid but the backup is
///    missing, create the backup from the primary.
/// 2. If the primary is absent/corrupt, try the backup; if valid, restore
///    the primary from it (preserving any corrupt primary for diagnostics).
/// 3. If both are absent, defaults. If both are corrupt, preserve the
///    originals and start from defaults.
pub fn load2(path: &Path) -> LoadOutcome {
    let backup = backup_path(path);
    let primary_text = std::fs::read_to_string(path).ok();
    if let Some(text) = &primary_text {
        if let Some(settings) = parse_settings_text(text) {
            let mut backup_created = false;
            if !backup.exists() {
                backup_created = atomic_write(&backup, text.as_bytes()).is_ok();
            }
            return LoadOutcome {
                settings,
                source: LoadSource::Primary,
                backup_created,
                primary_restored: false,
                corrupt_preserved: None,
            };
        }
    }
    let backup_text = std::fs::read_to_string(&backup).ok();
    if let Some(text) = &backup_text {
        if let Some(settings) = parse_settings_text(text) {
            let mut corrupt_preserved = None;
            if primary_text.is_some() {
                let aside = corrupt_sibling(path);
                if std::fs::rename(path, &aside).is_ok() {
                    corrupt_preserved = Some(aside);
                }
            }
            let restored = atomic_write(path, text.as_bytes()).is_ok();
            return LoadOutcome {
                settings,
                source: LoadSource::Backup,
                backup_created: false,
                primary_restored: restored,
                corrupt_preserved,
            };
        }
    }
    if primary_text.is_none() && backup_text.is_none() {
        return LoadOutcome {
            settings: Settings::default(),
            source: LoadSource::DefaultsAbsent,
            backup_created: false,
            primary_restored: false,
            corrupt_preserved: None,
        };
    }
    // Both present-but-corrupt (or only a corrupt backup): preserve, defaults.
    let mut preserved = None;
    for p in [path, &backup] {
        if p.exists() {
            let aside = corrupt_sibling(p);
            if std::fs::rename(p, &aside).is_ok() && preserved.is_none() {
                preserved = Some(aside);
            }
        }
    }
    LoadOutcome {
        settings: Settings::default(),
        source: LoadSource::DefaultsBothCorrupt,
        backup_created: false,
        primary_restored: false,
        corrupt_preserved: preserved,
    }
}

/// Load settings from `path`, returning defaults if the file is missing.
pub fn load(path: &Path) -> Settings {
    load2(path).settings
}

/// Parse settings from file text: JSON (validated/normalized) first, then
/// legacy TOML. Returns `None` when the text is not a usable configuration.
pub fn parse_settings_text(text: &str) -> Option<Settings> {
    if let Ok(mut v) = serde_json::from_str::<serde_json::Value>(text) {
        if let Some(s) = settings_from_value(&mut v) {
            return Some(s);
        }
    }
    let s: Settings = toml::from_str(text).ok()?;
    let mut v = serde_json::to_value(&s).ok()?;
    settings_from_value(&mut v).or(Some(s))
}

/// Copy a config (primary + backup) forward to a new location, verifying the
/// copy parses before reporting success. The source is left untouched.
/// Returns `true` when a migration copy was made.
pub fn migrate_copy_forward(src: &Path, dst: &Path) -> std::io::Result<bool> {
    if dst.exists() || !src.exists() {
        return Ok(false);
    }
    let bytes = std::fs::read(src)?;
    atomic_write(dst, &bytes)?;
    let verify = std::fs::read_to_string(dst)
        .ok()
        .and_then(|t| parse_settings_text(&t));
    if verify.is_none() {
        let _ = std::fs::remove_file(dst);
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "migrated config failed verification",
        ));
    }
    let src_bak = backup_path(src);
    let dst_bak = backup_path(dst);
    if src_bak.exists() && !dst_bak.exists() {
        if let Ok(b) = std::fs::read(&src_bak) {
            let _ = atomic_write(&dst_bak, &b);
        }
    }
    Ok(true)
}

type JMap = serde_json::Map<String, serde_json::Value>;

fn keep_string(map: &mut JMap, key: &str) {
    if let Some(v) = map.get(key) {
        if !v.is_string() {
            map.remove(key);
        }
    }
}

fn keep_bool(map: &mut JMap, key: &str) {
    if let Some(v) = map.get(key) {
        if !v.is_boolean() {
            map.remove(key);
        }
    }
}

fn keep_uint(map: &mut JMap, key: &str) {
    match map.get(key) {
        Some(v) if v.as_u64().is_some() => {}
        Some(_) => {
            map.remove(key);
        }
        None => {}
    }
}

fn keep_finite(map: &mut JMap, key: &str) {
    match map.get(key) {
        Some(v) if v.as_f64().map(|f| f.is_finite()).unwrap_or(false) => {}
        Some(_) => {
            map.remove(key);
        }
        None => {}
    }
}

fn keep_string_vec(map: &mut JMap, key: &str) {
    match map.get(key) {
        Some(serde_json::Value::Array(items)) if items.iter().all(|i| i.is_string()) => {}
        Some(_) => {
            map.remove(key);
        }
        None => {}
    }
}

fn keep_enum(map: &mut JMap, key: &str, allowed: &[&str]) {
    match map.get(key).and_then(|v| v.as_str()) {
        Some(s) if allowed.contains(&s) => {}
        _ => {
            map.remove(key);
        }
    }
}

fn nested<'a>(map: &'a mut JMap, key: &str) -> Option<&'a mut JMap> {
    if !matches!(map.get(key), Some(serde_json::Value::Object(_)) | None) {
        map.remove(key);
        return None;
    }
    match map.get_mut(key) {
        Some(serde_json::Value::Object(inner)) => Some(inner),
        _ => None,
    }
}

/// Normalise a decoded JSON value against the fixed settings schema:
/// unknown keys are dropped, wrongly-typed fields are removed (serde then
/// supplies their defaults), enum/range violations fall back per-field.
/// Returns `false` when the root is not an object (structurally invalid).
pub fn normalize_value(root: &mut serde_json::Value) -> bool {
    use serde_json::Value;
    let Value::Object(map) = root else {
        return false;
    };
    let known = [
        "schema",
        "location",
        "theme",
        "palette",
        "status_colors",
        "progress_style",
        "download_path",
        "pattern",
        "cover_size",
        "range_selection",
        "download",
        "artwork",
        "tags",
        "free",
        "language",
        "cookies_file",
        "window",
    ];
    map.retain(|k, _| known.contains(&k.as_str()));
    keep_uint(map, "schema");
    keep_enum(map, "location", &["Portable", "User", "Registry"]);
    if let Some(Value::String(s)) = map.get("location") {
        if s == "Registry" {
            map.insert("location".to_string(), Value::String("User".to_string()));
        }
    }
    keep_enum(
        map,
        "theme",
        &[
            "System",
            "Light",
            "Dark",
            "DarkGray",
            "LightGray",
            "Neutral",
        ],
    );
    keep_string(map, "download_path");
    keep_string(map, "pattern");
    keep_string(map, "language");
    keep_string(map, "cookies_file");
    match map.get("cover_size") {
        Some(v) if matches!(v.as_u64(), Some(200 | 250 | 300)) => {}
        Some(_) => {
            map.remove("cover_size");
        }
        None => {}
    }
    keep_enum(map, "range_selection", &["Add", "Invert"]);
    if let Some(p) = nested(map, "palette") {
        for key in [
            "background",
            "surface",
            "text",
            "accent",
            "progress",
            "progress_alt",
        ] {
            match p.get(key) {
                None | Some(Value::Null) => {}
                Some(Value::Object(_)) => {
                    if let Some(Value::Object(c)) = p.get_mut(key) {
                        for ch in ["r", "g", "b", "a"] {
                            if let Some(v) = c.get(ch) {
                                if v.as_u64().map(|n| n > 255).unwrap_or(true) {
                                    c.remove(ch);
                                }
                            }
                        }
                    }
                }
                Some(_) => {
                    p.remove(key);
                }
            }
        }
    }
    if let Some(p) = nested(map, "status_colors") {
        for key in [
            "yellow", "red", "blue", "green", "orange", "purple", "pink", "neutral",
        ] {
            match p.get(key) {
                None | Some(serde_json::Value::Null) => {}
                Some(serde_json::Value::Object(_)) => {
                    if let Some(serde_json::Value::Object(c)) = p.get_mut(key) {
                        for ch in ["r", "g", "b", "a"] {
                            if let Some(v) = c.get(ch) {
                                if v.as_u64().map(|n| n > 255).unwrap_or(true) {
                                    c.remove(ch);
                                }
                            }
                        }
                    }
                }
                Some(_) => {
                    p.remove(key);
                }
            }
        }
    }
    if let Some(p) = nested(map, "progress_style") {
        keep_enum(p, "gradient", &["none", "horizontal", "vertical"]);
        keep_string(p, "preset");
    }
    if let Some(d) = nested(map, "download") {
        for k in [
            "max_concurrent_files",
            "max_connections_per_file",
            "max_retries",
            "retry_cooldown_secs",
        ] {
            keep_uint(d, k);
        }
        keep_bool(d, "resume");
        keep_bool(d, "delete_incomplete_on_failure");
    }
    if let Some(a) = nested(map, "artwork") {
        for k in [
            "save_in_folder",
            "save_in_tags",
            "save_track_covers",
            "save_extra_artwork",
            "save_profile_image",
            "save_top_bar_image",
            "png_strip_alpha",
            "strip_alpha_covers",
            "strip_alpha_extra",
            "strip_alpha_misc",
        ] {
            keep_bool(a, k);
        }
        keep_uint(a, "folder_max_size");
        keep_uint(a, "tags_max_size");
        match a.get("png_alpha_background") {
            Some(Value::Array(items))
                if items.len() == 3
                    && items
                        .iter()
                        .all(|i| i.as_u64().map(|n| n <= 255).unwrap_or(false)) => {}
            Some(_) => {
                a.remove("png_alpha_background");
            }
            None => {}
        }
    }
    if let Some(t) = nested(map, "tags") {
        for k in [
            "modify_tags",
            "write_info_txt",
            "split_various_artists",
            "assign_album_artist",
        ] {
            keep_bool(t, k);
        }
        keep_string_vec(t, "field_order");
        match t.get_mut("custom_fields") {
            Some(Value::Array(items)) => {
                let mut migrated: Vec<Value> = Vec::new();
                for item in items.drain(..) {
                    let field = match item {
                        // Legacy format: [display_name, multiline_flag] — the slug
                        // is derived from the display name.
                        Value::Array(pair)
                            if pair.len() == 2 && pair.iter().all(|x| x.is_string()) =>
                        {
                            let name = pair[0].as_str().unwrap_or("").to_string();
                            if name.is_empty() {
                                continue;
                            }
                            let multiline = pair[1].as_str() == Some("multiline");
                            let slug = normalize_slug(&name);
                            serde_json::to_value(CustomField {
                                display_name: name,
                                slug,
                                multiline,
                            })
                            .unwrap_or(Value::Null)
                        }
                        // Current format: { display_name, slug, multiline }.
                        Value::Object(_) => item,
                        other => other,
                    };
                    if !field.is_null() {
                        migrated.push(field);
                    }
                }
                *items = migrated;
            }
            Some(_) => {
                t.remove("custom_fields");
            }
            None => {}
        }
    }
    if let Some(f) = nested(map, "free") {
        keep_string(f, "format");
        keep_string(f, "country");
        keep_string(f, "postcode");
        keep_string_vec(f, "mail_providers");
        keep_bool(f, "check_providers");
        keep_uint(f, "list_limit");
        if let Some(v) = f.get_mut("list_limit") {
            if let Some(n) = v.as_u64() {
                *v = serde_json::Value::from(n.clamp(1, 9999));
            }
        }
    }
    if let Some(w) = nested(map, "window") {
        for k in [
            "x",
            "y",
            "width",
            "height",
            "left_ratio",
            "right_ratio",
            "link_ratio",
        ] {
            keep_finite(w, k);
        }
        for dim in ["width", "height"] {
            if let Some(v) = w.get(dim).and_then(|v| v.as_f64()) {
                if v <= 0.0 {
                    w.remove(dim);
                }
            }
        }
        keep_bool(w, "maximized");
        for k in ["col_date_w", "col_artist_w", "col_album_w"] {
            keep_finite(w, k);
        }
        for r in ["left_ratio", "right_ratio", "link_ratio"] {
            if let Some(v) = w.get_mut(r) {
                if let Some(f) = v.as_f64() {
                    *v = serde_json::Value::from(f.clamp(0.05, 0.95));
                }
            }
        }
    }
    true
}

/// Validate/normalize a decoded JSON value into [`Settings`], or `None`
/// when the document is structurally unusable.
pub fn settings_from_value(v: &mut serde_json::Value) -> Option<Settings> {
    if !normalize_value(v) {
        return None;
    }
    serde_json::from_value(v.clone()).ok()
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

/// What a [`save`] call did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SaveOutcome {
    /// Serialised content identical to the primary; nothing was rewritten.
    Unchanged,
    /// New content written (previous known-good primary backed up first).
    Changed { backup_updated: bool },
}

/// Serialise settings deterministically (sorted keys, tab indentation).
pub fn serialize_settings(settings: &Settings) -> std::io::Result<String> {
    let mut value = serde_json::to_value(settings).map_err(std::io::Error::other)?;
    normalize_value(&mut value);
    sort_json(&mut value);
    let pretty = serde_json::to_string_pretty(&value).map_err(std::io::Error::other)?;
    Ok(pretty
        .lines()
        .map(|line| {
            let indent = line.len() - line.trim_start().len();
            format!("{}{}", "\t".repeat(indent / 2), line.trim_start())
        })
        .collect::<Vec<_>>()
        .join("\n"))
}

/// Save settings via the two-file protocol: deterministic serialisation,
/// byte-compare against the primary (unchanged ⇒ no rewrite), back up the
/// old known-good primary, then atomically replace the primary.
pub fn save(path: &Path, settings: &Settings) -> std::io::Result<SaveOutcome> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let text = serialize_settings(settings)?;
    let existing = std::fs::read(path).ok();
    if let Some(bytes) = &existing {
        if bytes == text.as_bytes() {
            return Ok(SaveOutcome::Unchanged);
        }
    }
    let mut backup_updated = false;
    if let Some(bytes) = &existing {
        let valid = std::str::from_utf8(bytes)
            .ok()
            .and_then(parse_settings_text)
            .is_some();
        if valid {
            backup_updated = atomic_write(&backup_path(path), bytes).is_ok();
        }
    }
    atomic_write(path, text.as_bytes())?;
    Ok(SaveOutcome::Changed { backup_updated })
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
    fn old_configs_get_default_density() {
        // Configs written before the density setting existed fall
        // back to Standard and round-trip explicitly afterwards.
        let s: Settings = toml::from_str("theme = \"Dark\"\n").unwrap();
        assert_eq!(s.density, Density::Standard);
        let text = toml::to_string_pretty(&s).unwrap();
        let back: Settings = toml::from_str(&text).unwrap();
        assert_eq!(back.density, Density::Standard);
    }

    #[test]
    fn old_configs_get_default_window_split_ratios() {
        let s: Settings = toml::from_str("[window]\nwidth = 1200.0\n").unwrap();
        assert!((s.window.link_ratio - 0.25).abs() < f32::EPSILON);
        assert!((s.window.left_ratio - 0.25).abs() < f32::EPSILON);
        // Newer persisted column widths default for old config files.
        assert!((s.window.col_title_w - 220.0).abs() < f32::EPSILON);
        assert!((s.window.col_duration_w - 40.0).abs() < f32::EPSILON);
        assert!((s.window.col_params_w - 50.0).abs() < f32::EPSILON);
        assert!((s.window.col_format_w - 70.0).abs() < f32::EPSILON);
    }

    #[test]
    fn default_pattern_uses_os_separator() {
        let sep = std::path::MAIN_SEPARATOR_STR;
        assert_eq!(
            Settings::default().pattern,
            format!("%artist%{sep}%album%{sep}%tracknumber% - %title%")
        );
        if cfg!(windows) {
            assert!(Settings::default().pattern.contains('\\'));
        } else {
            assert!(Settings::default().pattern.contains('/'));
        }
    }

    #[test]
    fn registry_value_loads_as_user() {
        let loc: ConfigLocation = serde_json::from_str("\"Registry\"").unwrap();
        assert_eq!(loc, ConfigLocation::User);
        let s = parse_settings_text("{\"location\":\"Registry\",\"cover_size\":300}")
            .expect("legacy registry config parses");
        assert_eq!(s.location, ConfigLocation::User);
        assert_eq!(s.cover_size, 300);
    }

    #[test]
    fn invalid_fields_fall_back_individually() {
        let s = parse_settings_text(
            "{\"theme\":\"Bogus\",\"cover_size\":999,\"pattern\":\"%artist%\",\"download\":{\"max_retries\":\"lots\"}}",
        )
        .expect("partially invalid config still loads");
        assert_eq!(s.theme, Theme::System);
        assert_eq!(s.cover_size, 250);
        assert_eq!(s.pattern, "%artist%");
        assert_eq!(s.download.max_retries, 5);
    }

    #[test]
    fn two_file_backup_restores_corrupt_primary() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");
        let mut s = Settings {
            pattern: "%title%".to_string(),
            ..Default::default()
        };
        assert_eq!(
            save(&path, &s).unwrap(),
            SaveOutcome::Changed {
                backup_updated: false
            }
        );
        // Second save backs up the first content.
        s.pattern = "%album%".to_string();
        assert!(matches!(
            save(&path, &s).unwrap(),
            SaveOutcome::Changed {
                backup_updated: true
            }
        ));
        let bak = backup_path(&path);
        assert!(bak.exists());
        // Corrupt the primary; load2 must restore from backup (pattern %title%).
        std::fs::write(&path, "{not json").unwrap();
        let out = load2(&path);
        assert_eq!(out.source, LoadSource::Backup);
        assert!(out.primary_restored);
        assert_eq!(out.settings.pattern, "%title%");
        assert!(path.exists());
    }

    #[test]
    fn both_corrupt_preserves_files_and_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");
        std::fs::write(&path, "{broken").unwrap();
        std::fs::write(backup_path(&path), "{also broken").unwrap();
        let out = load2(&path);
        assert_eq!(out.source, LoadSource::DefaultsBothCorrupt);
        assert_eq!(out.settings.cover_size, 250);
        let preserved = out.corrupt_preserved.expect("corrupt file preserved");
        assert!(preserved.exists());
        assert!(!path.exists());
    }

    #[test]
    fn unchanged_save_does_not_rewrite_and_backup_created_on_load() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");
        let s = Settings::default();
        save(&path, &s).unwrap();
        let before = std::fs::read(&path).unwrap();
        assert_eq!(save(&path, &s).unwrap(), SaveOutcome::Unchanged);
        assert_eq!(std::fs::read(&path).unwrap(), before);
        // Valid primary without backup -> load2 creates the initial backup.
        assert!(!backup_path(&path).exists());
        let out = load2(&path);
        assert_eq!(out.source, LoadSource::Primary);
        assert!(out.backup_created);
        assert!(backup_path(&path).exists());
    }

    #[test]
    fn portable_paths_live_in_data_dir() {
        let exe = Path::new("/opt/freecamp");
        assert_eq!(
            config_dir(ConfigLocation::Portable, exe),
            Path::new("/opt/freecamp/data")
        );
        assert_eq!(
            config_path(ConfigLocation::Portable, exe),
            Path::new("/opt/freecamp/data/config.json")
        );
    }

    #[test]
    fn data_dir_resolution_precedence() {
        let portable = Path::new("/exe");
        let user = Path::new("/home/u/.config/freecamp");
        // Portable config present -> portable wins (explicit/deterministic).
        assert_eq!(resolve_data_dir_in(portable, user, true, true), portable);
        // Only user config -> user.
        assert_eq!(resolve_data_dir_in(portable, user, false, true), user);
        // Neither -> portable default.
        assert_eq!(resolve_data_dir_in(portable, user, false, false), portable);
    }

    #[test]
    fn profile_lock_is_exclusive_until_dropped() {
        let dir = tempfile::tempdir().unwrap();
        let lock_dir = dir.path().join("profile");
        let first = ProfileLock::acquire(&lock_dir).expect("first acquire");
        assert!(first.path().ends_with("freecamp.lock"));
        // Second acquisition (another process/session) must fail Held.
        match ProfileLock::acquire(&lock_dir) {
            Err(ProfileLockError::Held(_)) => {}
            Err(e) => panic!("expected Held, got {e}"),
            Ok(_) => panic!("second acquire must fail while first is held"),
        }
        drop(first);
        ProfileLock::acquire(&lock_dir).expect("acquire after release");
    }

    #[test]
    fn migrate_copy_forward_verifies_and_keeps_source() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("old/config.json");
        let dst = dir.path().join("new/config.json");
        save(&src, &Settings::default()).unwrap();
        assert!(migrate_copy_forward(&src, &dst).unwrap());
        assert!(dst.exists());
        assert!(src.exists(), "source left in place");
        assert!(parse_settings_text(&std::fs::read_to_string(&dst).unwrap()).is_some());
        // Second call is a no-op (destination exists).
        assert!(!migrate_copy_forward(&src, &dst).unwrap());
    }
}
