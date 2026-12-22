#![allow(dead_code)]
#![cfg_attr(windows, windows_subsystem = "windows")]
//! Freecamp egui desktop interface.
//!
//! Architecture: the GUI thread only renders and handles input. All networking,
//! parsing and downloading runs on the worker thread (see [`worker`]); results
//! arrive as [`worker::Event`]s, drained each frame. This keeps the UI responsive
//! and gives the user full control (Fetch / Download / Stop).

mod worker;

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;

use eframe::egui;
use egui::containers::scroll_area::ScrollBarVisibility;
use egui::{Align, Color32, Context, Key, Layout, Rect, RichText, Sense, Vec2};
use lucide_static_svg::Icon;
use worker::{Command, DownloadItem, Event, LogLevel, RowDlState, TrackRow, Worker};

use freecamp_core::bandcamp::url::{classify_url, UrlKind};
use freecamp_core::config::RangeSelection;
use freecamp_core::sanitize::sanitize_text;

const SPLITTER: f32 = 9.0;
const CHECK_W: f32 = 24.0;
const COL_GAP: f32 = 6.0;
const ICONS_W: f32 = 132.0;
/// Minimum readable content width of the catalogue table:
/// checkbox 24 + year 58 + artist 64 + album 80 + title 90 + time 54
/// + audio 58 + format 84 + status 132 + gaps 36
///   Sum of minimums is 680; rounded up for breathing room.
const MIN_CONTENT_W: f32 = 720.0;
const ALBUM_ROW_H: f32 = 28.0;
const TRACK_ROW_H: f32 = 24.0;
const BUTTON_ROW_H: f32 = 28.0;
/// Inner padding inside framed panels/cards (GUI redesign design tokens).
const PANEL_PAD: f32 = 10.0;
/// Sort-direction triangle drawn in table headers (logical px).
const SORT_TRI_W: f32 = 8.0;
const SORT_TRI_H: f32 = 4.5;
const COLLECTION_ROW_H: f32 = 28.0;

/// About-dialog credits: single source mirrored from README `## Authors`.
/// A test asserts every entry matches README.md verbatim, so the two
/// lists cannot silently drift apart.
const ABOUT_CREDITS: &[(&str, &str)] = &[
    ("Concept and management", "Peter Sølvert"),
    ("Initial architecture coding", "ERNIE-5.5-Flash (Baidu)"),
    (
        "Comprehensive GUI overhaul",
        "Tinsel Alpha (Stealth), Particle-1 (Particle AI)",
    ),
    ("Total conceptual rework", "Muse Ember 1.1 (Meta)"),
    (
        "CI and release pipeline restoration, lockfile and contribution-policy fixes",
        "GPT-6 (OpenAI)",
    ),
    (
        "Original idea of MITM-proxy CAPTCHA-session",
        "Gemini (Google)",
    ),
    (
        "GUI redesign implementation",
        "Muse Ember 1.1 Free (OpenCode)",
    ),
];

const COUNTRIES: &[&str] = &[
    "United States",
    "United Kingdom",
    "Canada",
    "Australia",
    "Germany",
    "France",
    "Spain",
    "Italy",
    "Netherlands",
    "Sweden",
    "Norway",
    "Denmark",
    "Finland",
    "Poland",
    "Czech Republic",
    "Austria",
    "Switzerland",
    "Belgium",
    "Ireland",
    "Portugal",
    "Greece",
    "Turkey",
    "Russia",
    "Ukraine",
    "Japan",
    "China",
    "South Korea",
    "India",
    "Indonesia",
    "Malaysia",
    "Singapore",
    "Thailand",
    "Vietnam",
    "Philippines",
    "New Zealand",
    "Brazil",
    "Argentina",
    "Chile",
    "Colombia",
    "Mexico",
    "South Africa",
    "Israel",
    "Saudi Arabia",
    "UAE",
];

fn main() -> eframe::Result<()> {
    tracing_subscriber::fmt::init();
    let exe_dir = exe_dir();
    let portable = freecamp_core::config::config_path(
        freecamp_core::config::ConfigLocation::Portable,
        &exe_dir,
    );
    let user =
        freecamp_core::config::config_path(freecamp_core::config::ConfigLocation::User, &exe_dir);
    // macOS: copy-forward migration from the legacy ~/.config location
    // (source left in place; verified before it is ever retired).
    #[cfg(target_os = "macos")]
    if !user.exists() {
        if let Some(legacy) = freecamp_core::config::legacy_macos_config_path() {
            if legacy.exists() {
                let _ = freecamp_core::config::migrate_copy_forward(&legacy, &user);
            }
        }
    }
    let (config_path, settings) = if portable.exists() {
        let out = freecamp_core::config::load2(&portable);
        (portable.clone(), out.settings)
    } else if user.exists() {
        let out = freecamp_core::config::load2(&user);
        (user.clone(), out.settings)
    } else {
        (portable, freecamp_core::config::Settings::default())
    };
    // Exclusive profile lock: a second GUI/CLI process for this profile
    // must never run ledger startup recovery against live jobs.
    let lock_dir = config_path
        .parent()
        .map(|p| p.to_path_buf())
        .unwrap_or_else(|| exe_dir.clone());
    let profile_lock = match freecamp_core::config::ProfileLock::acquire(&lock_dir) {
        Ok(l) => l,
        Err(e) => {
            eprintln!("Freecamp: {e}");
            let _ = rfd::MessageDialog::new()
                .set_level(rfd::MessageLevel::Error)
                .set_title("Freecamp — profile in use")
                .set_description(format!(
                    "{e}\n\nClose the other Freecamp window and try again."
                ))
                .show();
            std::process::exit(2);
        }
    };
    let win = settings.window;
    let mut viewport = egui::ViewportBuilder::default().with_min_inner_size([1050.0, 640.0]);
    if win.maximized {
        // NOTE: do not combine with with_inner_size() (eframe 0.29.1 issue).
        viewport = viewport.with_maximized(true);
    } else {
        viewport = viewport
            .with_inner_size([win.width, win.height])
            .with_position([win.x, win.y]);
    }
    if let Some(icon) = app_icon() {
        viewport = viewport.with_icon(icon);
    }
    let opts = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };
    eframe::run_native(
        &format!("Freecamp v{}", freecamp_core::VERSION),
        opts,
        Box::new(move |_cc| {
            Ok(Box::new(FreecampApp::new(
                config_path,
                settings,
                Some(profile_lock),
            )))
        }),
    )
}

/// A discovered album in the smart list.
#[derive(Default, Clone)]
struct AlbumRow {
    id: u64,
    title: String,
    artist: String,
    url: String,
    is_free: bool,
    art_id: Option<u64>,
    release_date: String,
    /// The Bandcamp page that led to this album (album page or artist page).
    source: String,
    tracks: Vec<TrackRow>,
    selected: bool,
    expanded: bool,
    /// Restored from a crash snapshot; not yet refreshed from Bandcamp.
    needs_update: bool,
    dl_state: RowDlState,
    dl_received: u64,
    dl_total: u64,
    // ---- Stage 3E status inputs ----
    licence_kind: freecamp_core::model::LicenceKind,
    license_name: Option<String>,
    copyright_notice: Option<String>,
    acquisition: freecamp_core::model::AcquisitionKind,
    price: Option<f64>,
    currency: Option<String>,
    is_preorder: bool,
    subscriber_only: bool,
    has_package_artwork: bool,
    has_packages: bool,
}

/// Identity of one visible row. Album indices are stable while the list is sorted.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
struct RowRef {
    album: usize,
    track: Option<usize>,
}

/// Which catalogue is shown in the centre pane. Free List state is
/// preserved while Collection is viewed (separate fields, untouched here).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum CatalogueView {
    #[default]
    FreeList,
    Collection,
}

/// One row in the flattened virtualization index.
#[derive(Debug, Clone, PartialEq)]
enum FlatRow {
    Group {
        domain: String,
        count: usize,
    },
    Album {
        idx: usize,
    },
    Track {
        album: usize,
        track: usize,
    },
    /// 3px spacer after each group (matches the previous layout).
    Gap,
}

/// A pending confirmation-dialog request.
struct PendingConfirm {
    slug: String,
    title: String,
    message: String,
    action: ConfirmAction,
}

#[derive(Clone)]
enum ConfirmAction {
    RemoveAlbum { url: String },
    RemoveGroup { domain: String },
    ClearFreeList,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SortCol {
    Date,
    Artist,
    Title,
    Duration,
}

/// Unified table columns for Queue and Collection (GUI redesign §4.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TableCol {
    Year,
    Artist,
    Album,
    Title,
    Duration,
    Audio,
    Format,
}

impl TableCol {
    fn from_sort_col(c: SortCol) -> Self {
        match c {
            SortCol::Date => TableCol::Year,
            SortCol::Artist => TableCol::Artist,
            SortCol::Title => TableCol::Album,
            SortCol::Duration => TableCol::Duration,
        }
    }
}

/// Persisted width bounds per catalogue column.
fn col_bounds(col: TableCol) -> (f32, f32) {
    match col {
        TableCol::Year => (58.0, 240.0),
        TableCol::Artist => (64.0, 420.0),
        TableCol::Album => (80.0, 640.0),
        TableCol::Title => (90.0, 700.0),
        TableCol::Duration => (54.0, 170.0),
        TableCol::Audio => (58.0, 160.0),
        TableCol::Format => (84.0, 240.0),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SettingsTab {
    Appearance,
    Downloads,
    Artwork,
    Free,
    Config,
}

fn settings_tab_label(tab: SettingsTab) -> &'static str {
    match tab {
        SettingsTab::Appearance => "Appearance",
        SettingsTab::Downloads => "Downloads",
        SettingsTab::Artwork => "Artwork",
        SettingsTab::Free => "Free downloads",
        SettingsTab::Config => "Configuration",
    }
}

/// One searchable Settings parameter (redesign §7.3). `field` is the
/// stable id used by jump-to-field scrolling in the tab contents.
struct SettingsIndexEntry {
    tab: SettingsTab,
    field: &'static str,
    title: &'static str,
    description: &'static str,
    keywords: &'static str,
}

const SETTINGS_INDEX: &[SettingsIndexEntry] = &[
    SettingsIndexEntry {
        tab: SettingsTab::Appearance,
        field: "theme",
        title: "Theme",
        description: "Interface theme: system, light or dark variants.",
        keywords: "dark light system appearance color тема тёмная светлая",
    },
    SettingsIndexEntry {
        tab: SettingsTab::Appearance,
        field: "cover_size",
        title: "Cover size",
        description: "Artwork thumbnail size in the release list.",
        keywords: "cover thumbnail artwork image cover_size размер обложка",
    },
    SettingsIndexEntry {
        tab: SettingsTab::Appearance,
        field: "range_selection",
        title: "Range selection",
        description: "Shift-click behaviour in the release list: add or invert.",
        keywords: "shift click selection range range_selection invert add выделение",
    },
    SettingsIndexEntry {
        tab: SettingsTab::Appearance,
        field: "palette_background",
        title: "Palette background",
        description: "Custom background colour of the interface.",
        keywords: "palette background colour color фон палитра",
    },
    SettingsIndexEntry {
        tab: SettingsTab::Appearance,
        field: "palette_surface",
        title: "Palette surface",
        description: "Custom surface colour of panels and buttons.",
        keywords: "palette surface colour color панель фон",
    },
    SettingsIndexEntry {
        tab: SettingsTab::Appearance,
        field: "palette_text",
        title: "Palette text",
        description: "Custom text colour of the interface.",
        keywords: "palette text colour color текст",
    },
    SettingsIndexEntry {
        tab: SettingsTab::Appearance,
        field: "palette_accent",
        title: "Palette accent",
        description: "Custom accent colour (selection, links, progress).",
        keywords: "palette accent highlight colour color акцент",
    },
    SettingsIndexEntry {
        tab: SettingsTab::Appearance,
        field: "palette_progress",
        title: "Palette progress",
        description: "Primary progress-bar colour.",
        keywords: "palette progress bar colour color прогресс полоса",
    },
    SettingsIndexEntry {
        tab: SettingsTab::Appearance,
        field: "palette_progress_alt",
        title: "Palette progress alt",
        description: "Secondary progress-bar colour.",
        keywords: "palette progress alt bar colour color прогресс",
    },
    SettingsIndexEntry {
        tab: SettingsTab::Appearance,
        field: "status_yellow",
        title: "Status colour: yellow",
        description: "Colour for link/paid status icons.",
        keywords: "status icon yellow link paid цвет статус",
    },
    SettingsIndexEntry {
        tab: SettingsTab::Appearance,
        field: "status_red",
        title: "Status colour: red",
        description: "Colour for copyright/unavailable status icons.",
        keywords: "status icon red copyright unavailable цвет статус",
    },
    SettingsIndexEntry {
        tab: SettingsTab::Appearance,
        field: "status_blue",
        title: "Status colour: blue",
        description: "Colour for Creative Commons status icons.",
        keywords: "status icon blue creative commons cc цвет статус",
    },
    SettingsIndexEntry {
        tab: SettingsTab::Appearance,
        field: "status_green",
        title: "Status colour: green",
        description: "Colour for available/free status icons.",
        keywords: "status icon green available free colour цвет статус",
    },
    SettingsIndexEntry {
        tab: SettingsTab::Appearance,
        field: "status_orange",
        title: "Status colour: orange",
        description: "Colour for partial status icons.",
        keywords: "status icon orange partial colour цвет статус",
    },
    SettingsIndexEntry {
        tab: SettingsTab::Appearance,
        field: "status_purple",
        title: "Status colour: purple",
        description: "Colour for delegated/packages status icons.",
        keywords: "status icon purple delegated packages colour цвет статус",
    },
    SettingsIndexEntry {
        tab: SettingsTab::Appearance,
        field: "status_pink",
        title: "Status colour: pink",
        description: "Colour for track-artwork status icons.",
        keywords: "status icon pink track artwork colour цвет статус",
    },
    SettingsIndexEntry {
        tab: SettingsTab::Appearance,
        field: "status_neutral",
        title: "Status colour: neutral",
        description: "Colour for neutral/info status icons.",
        keywords: "status icon neutral info colour цвет статус",
    },
    SettingsIndexEntry {
        tab: SettingsTab::Appearance,
        field: "progress_gradient",
        title: "Progress gradient",
        description: "Progress-bar fill style: none, horizontal or vertical.",
        keywords: "progress gradient style fill полоса прогресс градиент",
    },
    SettingsIndexEntry {
        tab: SettingsTab::Appearance,
        field: "progress_preset",
        title: "Progress preset",
        description: "Named progress-bar preset selection.",
        keywords: "progress preset style полоса прогресс",
    },
    SettingsIndexEntry {
        tab: SettingsTab::Downloads,
        field: "download_path",
        title: "Download path",
        description: "Folder where downloads are saved.",
        keywords: "path folder directory save downloads download_path папка путь загрузки",
    },
    SettingsIndexEntry {
        tab: SettingsTab::Downloads,
        field: "pattern",
        title: "Pattern",
        description: "foobar2000 title formatting pattern for output paths.",
        keywords: "pattern format path title formatting шаблон путь",
    },
    SettingsIndexEntry {
        tab: SettingsTab::Downloads,
        field: "concurrent_files",
        title: "Concurrent files",
        description: "How many files download at the same time.",
        keywords: "concurrent parallel files threads max_concurrent_files одновременно файлов",
    },
    SettingsIndexEntry {
        tab: SettingsTab::Downloads,
        field: "connections_per_file",
        title: "Connections per file",
        description: "Parallel connections used for a single file.",
        keywords: "connections segments parallel file max_connections_per_file файл соединений",
    },
    SettingsIndexEntry {
        tab: SettingsTab::Downloads,
        field: "retries",
        title: "Retries",
        description: "Retry count for failed transfers.",
        keywords: "retry attempts fail max_retries повтор попытки",
    },
    SettingsIndexEntry {
        tab: SettingsTab::Downloads,
        field: "retry_cooldown",
        title: "Retry cooldown",
        description: "Delay between retries, in seconds.",
        keywords: "cooldown delay seconds retry retry_cooldown_secs пауза задержка",
    },
    SettingsIndexEntry {
        tab: SettingsTab::Downloads,
        field: "resume_downloads",
        title: "Resume downloads",
        description: "Automatically resume interrupted downloads.",
        keywords: "resume continue interrupted downloads продолжить",
    },
    SettingsIndexEntry {
        tab: SettingsTab::Downloads,
        field: "delete_incomplete",
        title: "Delete incomplete on failure",
        description: "Delete partial files when a download ultimately fails.",
        keywords: "delete incomplete partial failure cleanup delete_incomplete_on_failure удалять незавершённые",
    },
    SettingsIndexEntry {
        tab: SettingsTab::Downloads,
        field: "tags_modify",
        title: "Modify tags",
        description: "Write metadata tags into downloaded audio files.",
        keywords: "tags modify write metadata тег изменить писать",
    },
    SettingsIndexEntry {
        tab: SettingsTab::Downloads,
        field: "tags_info_txt",
        title: "Write info.txt",
        description: "Write the release description file info.txt next to downloads.",
        keywords: "info txt description file write_info_txt описание файл",
    },
    SettingsIndexEntry {
        tab: SettingsTab::Artwork,
        field: "save_in_folder",
        title: "Save cover in folder",
        description: "Write cover art files next to the tracks.",
        keywords: "cover folder artwork save обложка папка",
    },
    SettingsIndexEntry {
        tab: SettingsTab::Artwork,
        field: "save_in_tags",
        title: "Embed cover in tags",
        description: "Embed artwork into audio file tags.",
        keywords: "cover tags embed artwork тег обложка встроить",
    },
    SettingsIndexEntry {
        tab: SettingsTab::Artwork,
        field: "save_track_covers",
        title: "Save per-track covers",
        description: "Save individual artwork for every track.",
        keywords: "track covers artwork per-track обложки треков",
    },
    SettingsIndexEntry {
        tab: SettingsTab::Artwork,
        field: "save_extra_artwork",
        title: "Save extra artwork",
        description: "Download additional album artwork images.",
        keywords: "extra artwork bonus images дополнительное",
    },
    SettingsIndexEntry {
        tab: SettingsTab::Artwork,
        field: "save_profile_image",
        title: "Save profile image",
        description: "Download artist profile pictures.",
        keywords: "profile image avatar picture профиль",
    },
    SettingsIndexEntry {
        tab: SettingsTab::Artwork,
        field: "save_top_bar_image",
        title: "Save top bar image",
        description: "Download artist top-bar artwork.",
        keywords: "top bar banner image баннер",
    },
    SettingsIndexEntry {
        tab: SettingsTab::Artwork,
        field: "strip_alpha_covers",
        title: "Strip alpha: covers",
        description: "Remove transparency from cover images.",
        keywords: "alpha transparent strip png covers прозрачность",
    },
    SettingsIndexEntry {
        tab: SettingsTab::Artwork,
        field: "strip_alpha_extra",
        title: "Strip alpha: extra",
        description: "Remove transparency from extra artwork.",
        keywords: "alpha transparent strip png extra прозрачность",
    },
    SettingsIndexEntry {
        tab: SettingsTab::Artwork,
        field: "strip_alpha_misc",
        title: "Strip alpha: misc",
        description: "Remove transparency from profile/top-bar images.",
        keywords: "alpha transparent strip png misc profile bar прозрачность",
    },
    SettingsIndexEntry {
        tab: SettingsTab::Artwork,
        field: "alpha_background",
        title: "Alpha background",
        description: "Background colour behind transparent PNG artwork.",
        keywords: "alpha background png colour transparent png_alpha_background прозрачность фон",
    },
    SettingsIndexEntry {
        tab: SettingsTab::Free,
        field: "free_format",
        title: "Free format",
        description: "Audio format used for free downloads.",
        keywords: "format flac mp3 free download формат бесплатные",
    },
    SettingsIndexEntry {
        tab: SettingsTab::Free,
        field: "free_limit",
        title: "Free List limit",
        description: "Maximum number of unique releases in the Free List.",
        keywords: "limit maximum releases queue list_limit лимит очередь",
    },
    SettingsIndexEntry {
        tab: SettingsTab::Free,
        field: "free_country",
        title: "Country",
        description: "Store country for free-download availability checks.",
        keywords: "country store region check страна магазин",
    },
    SettingsIndexEntry {
        tab: SettingsTab::Free,
        field: "free_postcode",
        title: "Postcode",
        description: "Postcode used for availability checks.",
        keywords: "postcode zip postal индекс",
    },
    SettingsIndexEntry {
        tab: SettingsTab::Free,
        field: "check_providers",
        title: "Check mail providers",
        description: "Check disposable mailbox availability before use.",
        keywords: "mail check providers availability почта провайдер",
    },
    SettingsIndexEntry {
        tab: SettingsTab::Free,
        field: "mail_providers",
        title: "Mail providers",
        description: "Disposable mailbox providers for free downloads.",
        keywords: "mail provider mailbox disposable guerrilla mail.tm 1secmail почта",
    },
    SettingsIndexEntry {
        tab: SettingsTab::Config,
        field: "language",
        title: "Language",
        description: "Interface language tag (en, ru, ...).",
        keywords: "language locale translation язык локализация",
    },
    SettingsIndexEntry {
        tab: SettingsTab::Config,
        field: "bandcamp_login",
        title: "Bandcamp login",
        description:
            "Log in with username/email and password; CAPTCHA and email confirmation are supported.",
        keywords: "bandcamp account login sign in password username email вход аккаунт пароль",
    },
    SettingsIndexEntry {
        tab: SettingsTab::Config,
        field: "bandcamp_identity",
        title: "Identity cookie",
        description: "Manual Bandcamp identity cookie value (alternative to login).",
        keywords: "identity cookie manual session кука вход",
    },
    SettingsIndexEntry {
        tab: SettingsTab::Config,
        field: "config_location",
        title: "Data location",
        description: "Portable (next to the executable) or per-user storage.",
        keywords: "location portable user profile storage данные расположение профиль",
    },
    SettingsIndexEntry {
        tab: SettingsTab::Config,
        field: "remembered_confirmations",
        title: "Remembered confirmations",
        description: "Stored answers to removal confirmations; reset them here.",
        keywords: "confirmations remembered reset forget подтверждение сброс",
    },
];

/// Settings search (redesign §7.3): case-insensitive, partial matches;
/// every whitespace-separated query token must appear somewhere in the
/// entry text, so word order does not matter.
fn settings_search_matches(query: &str, entry: &SettingsIndexEntry) -> bool {
    let tokens: Vec<String> = query
        .to_lowercase()
        .split_whitespace()
        .map(str::to_owned)
        .collect();
    if tokens.is_empty() {
        return false;
    }
    let hay = format!(
        "{} {} {} {}",
        entry.title,
        entry.description,
        entry.keywords,
        settings_tab_label(entry.tab)
    )
    .to_lowercase();
    tokens.iter().all(|t| hay.contains(t.as_str()))
}

/// Canonical standard metadata fields (Stage 4C inventory).
const STANDARD_FIELDS: [&str; 18] = [
    "Artist",
    "Title",
    "Album",
    "Subtitle",
    "Collection",
    "Date",
    "Subdate",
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
];

#[derive(Clone)]
struct MetadataField {
    name: String,
    value: String,
    multiline: bool,
}

/// Build sidebar fields from settings (Stage 4C S1): the user's stored
/// field_order is preserved verbatim (order and custom fields first);
/// any missing canonical standard fields append in canonical order.
/// Multiline flags come from settings.tags.custom_fields when recorded.
fn merged_metadata_fields(settings: &freecamp_core::config::Settings) -> Vec<MetadataField> {
    let mut names: Vec<String> = settings.tags.field_order.clone();
    for std in STANDARD_FIELDS {
        if !names.iter().any(|n| n.eq_ignore_ascii_case(std)) {
            names.push(std.to_string());
        }
    }
    let multi_flags: std::collections::HashMap<String, bool> = settings
        .tags
        .custom_fields
        .iter()
        .map(|(n, v)| (n.to_lowercase(), v == "multiline"))
        .collect();
    names
        .into_iter()
        .map(|n| MetadataField {
            multiline: multi_flags
                .get(&n.to_lowercase())
                .copied()
                .unwrap_or_else(|| n.eq_ignore_ascii_case("comment")),
            name: n,
            value: String::new(),
        })
        .collect()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TriState {
    Unchecked,
    Partial,
    Checked,
}

/// One persisted tracklist entry of a collection item (stable data
/// restored from SQLite; never carries URLs).
#[derive(Debug, Clone, PartialEq)]
struct CollectionTrackRow {
    track_id: u64,
    number: i64,
    title: String,
    artist: String,
    duration_secs: f64,
    formats: Vec<String>,
}

/// Local display ordering for the Collection view. `Bandcamp` keeps
/// the persisted ledger order (newest fetch epoch, then position).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum CollectionSort {
    #[default]
    Bandcamp,
    TitleAsc,
    TitleDesc,
    ArtistAsc,
    ArtistDesc,
    DurationAsc,
    DurationDesc,
}

/// A purchased item in the user's collection.
/// Stable identity: (account, item_id, item_type) — never title.
struct CollectionRow {
    account: String,
    item_id: u64,
    item_type: String,
    tralbum_id: u64,
    canonical_url: Option<String>,
    title: String,
    artist: Option<String>,
    download_url: Option<String>,
    /// Stable tracklist restored from SQLite (may be empty when the
    /// source never exposed one).
    tracks: Vec<CollectionTrackRow>,
    selected: bool,
}

/// Insert or update a collection row by stable identity
/// (account + item_id + item_type). Updates preserve the existing
/// row's position and selection; repeated fetch events never duplicate.
fn upsert_collection_row(rows: &mut Vec<CollectionRow>, row: CollectionRow) {
    if let Some(existing) = rows.iter_mut().find(|c| {
        c.account == row.account && c.item_id == row.item_id && c.item_type == row.item_type
    }) {
        let selected = existing.selected;
        *existing = row;
        existing.selected = selected;
    } else {
        rows.push(row);
    }
}

/// Indices of `rows` visible under a local filter + sort, computed
/// over the FULL collection (never just the rendered window).
/// Filter matches title/artist/item_type case-insensitively;
/// `Bandcamp` order is the rows' persisted order. Sorting is stable
/// and deterministic (ties keep persisted order), so the result is
/// always a permutation of the matching set — no loss, no duplicates.
/// Total known duration of a collection item (sum of its persisted
/// tracklist; 0.0 when no tracklist/durations are known).
fn collection_item_duration(row: &CollectionRow) -> f64 {
    row.tracks.iter().map(|t| t.duration_secs.max(0.0)).sum()
}

fn collection_view_indices(
    rows: &[CollectionRow],
    filter: &str,
    sort: CollectionSort,
) -> Vec<usize> {
    let q = filter.trim().to_lowercase();
    let mut idx: Vec<usize> = rows
        .iter()
        .enumerate()
        .filter(|(_, r)| {
            q.is_empty()
                || r.title.to_lowercase().contains(&q)
                || r.artist
                    .as_deref()
                    .map(|a| a.to_lowercase().contains(&q))
                    .unwrap_or(false)
                || r.item_type.to_lowercase().contains(&q)
        })
        .map(|(i, _)| i)
        .collect();
    match sort {
        CollectionSort::Bandcamp => {}
        CollectionSort::TitleAsc => {
            idx.sort_by(|&a, &b| {
                rows[a]
                    .title
                    .to_lowercase()
                    .cmp(&rows[b].title.to_lowercase())
                    .then(a.cmp(&b))
            });
        }
        CollectionSort::TitleDesc => {
            idx.sort_by(|&a, &b| {
                rows[b]
                    .title
                    .to_lowercase()
                    .cmp(&rows[a].title.to_lowercase())
                    .then(a.cmp(&b))
            });
        }
        CollectionSort::ArtistAsc => {
            idx.sort_by(|&a, &b| {
                let ka = (
                    rows[a].artist.as_deref().unwrap_or("").to_lowercase(),
                    rows[a].title.to_lowercase(),
                    a,
                );
                let kb = (
                    rows[b].artist.as_deref().unwrap_or("").to_lowercase(),
                    rows[b].title.to_lowercase(),
                    b,
                );
                ka.cmp(&kb)
            });
        }
        CollectionSort::ArtistDesc => {
            idx.sort_by(|&a, &b| {
                let ka = (
                    rows[a].artist.as_deref().unwrap_or("").to_lowercase(),
                    rows[a].title.to_lowercase(),
                    a,
                );
                let kb = (
                    rows[b].artist.as_deref().unwrap_or("").to_lowercase(),
                    rows[b].title.to_lowercase(),
                    b,
                );
                kb.cmp(&ka)
            });
        }
        CollectionSort::DurationAsc => {
            idx.sort_by(|&a, &b| {
                collection_item_duration(&rows[a])
                    .partial_cmp(&collection_item_duration(&rows[b]))
                    .unwrap_or(std::cmp::Ordering::Equal)
                    .then(a.cmp(&b))
            });
        }
        CollectionSort::DurationDesc => {
            idx.sort_by(|&a, &b| {
                collection_item_duration(&rows[b])
                    .partial_cmp(&collection_item_duration(&rows[a]))
                    .unwrap_or(std::cmp::Ordering::Equal)
                    .then(a.cmp(&b))
            });
        }
    }
    idx
}

#[derive(Default)]
struct AlbumRowAction {
    remove: bool,
    clicked_row: bool,
    toggle_album: Option<bool>,
    toggle_expanded: bool,
    open_url: Option<String>,
    request_art: Option<u64>,
}

#[derive(Default)]
struct TrackRowAction {
    clicked_row: bool,
    toggle_track: Option<bool>,
    request_art: Option<u64>,
    show_info: Option<(String, String)>,
    open_url: Option<String>,
}

#[derive(Default)]
struct MetaActions {
    add: bool,
    remove: Option<usize>,
    default: bool,
    start_edit: Option<usize>,
    clear_value: Option<usize>,
    keep_mine: Option<usize>,
    revert: Option<usize>,
}

#[derive(Clone, Copy)]
struct Columns {
    year: f32,
    artist: f32,
    album: f32,
    title: f32,
    duration: f32,
    audio: f32,
    format: f32,
}

/// The application state.
struct FreecampApp {
    worker: Worker,
    /// Held for the process lifetime (released on drop/exit).
    profile_lock: Option<freecamp_core::config::ProfileLock>,
    events: tokio::sync::mpsc::UnboundedReceiver<Event>,
    settings: freecamp_core::config::Settings,
    config_path: PathBuf,
    translator: freecamp_core::i18n::Translator,

    urls: Vec<String>,
    link_input: String,
    filter: String,

    albums: Vec<AlbumRow>,
    focused_rows: Vec<RowRef>,
    focus_anchor: Option<RowRef>,
    sort_col: SortCol,
    sort_asc: bool,
    collapsed_groups: HashSet<String>,
    standalone_tracks: Vec<(TrackRow, String, bool)>,
    collection: Vec<CollectionRow>,
    collection_filter: String,
    collection_sort: CollectionSort,
    /// True when any persisted account's last enumeration did not
    /// complete (interrupted) — shown instead of presenting partial
    /// membership as the full library.
    collection_incomplete: bool,
    /// Last rendered scroll offsets (persisted in snapshot v2).
    scroll_free_x: f32,
    scroll_free_y: f32,
    scroll_collection_y: f32,
    /// Scroll offsets restored from snapshot, applied (once) via
    /// ScrollArea builders when the respective list first renders.
    pending_scroll_free: Option<(f32, f32)>,
    pending_scroll_collection: Option<f32>,
    /// Collection selection restored from snapshot, applied after
    /// the ledger-based restore in `restore_collection_from_ledger`.
    pending_collection_selection: Vec<(String, u64, String)>,
    identity_input: String,
    /// Bandcamp Account block (Settings): credential login fields and
    /// the worker-driven session state. The password lives only in
    /// this field (cleared on successful login) and the worker task.
    login_username: String,
    login_password: String,
    /// Pasted `login_confirmed` link while awaiting email confirmation.
    confirm_link_input: String,
    auth_state: worker::AuthState,
    auth_username: Option<String>,
    auth_message: Option<String>,
    metadata: Vec<MetadataField>,
    metadata_focus_sig: Vec<RowRef>,
    editing_metadata: Option<usize>,
    edit_buffer: String,
    editing_from_sentinel: bool,
    file_tag_cache: std::cell::RefCell<
        std::collections::HashMap<(String, String), Option<freecamp_core::tags::TagData>>,
    >,
    new_field_name: String,
    show_add_field: bool,

    log: Vec<(LogLevel, String)>,
    log_autoscroll: bool,
    link_ratio: f32,

    // download state
    downloading: bool,
    progress: HashMap<String, f32>,
    done_files: HashSet<String>,

    cover_art_id: Option<u64>,
    cover_color: Option<egui::ColorImage>,
    cover_image: Option<egui::TextureHandle>,
    cover_loading: bool,
    cover_requested: Option<u64>,
    cover_enabled: bool,

    dark: bool,
    show_settings: bool,
    /// Staged settings draft (Settings dialog + sidebar layout edits).
    /// Applied explicitly; discarded on Cancel/close-without-Apply.
    settings_draft: Option<freecamp_core::config::Settings>,
    draft_swapped: bool,
    settings_decision: Option<bool>,
    paused: bool,
    ledger: Option<Arc<freecamp_core::ledger::Ledger>>,
    bytes_progress: HashMap<String, (u64, u64)>,
    speed_samples: Vec<(std::time::Instant, u64)>,
    dl_files_done: usize,
    dl_files_total: usize,
    dl_albums_done: usize,
    dl_albums_total: usize,
    dl_failed: usize,
    shutting_down: bool,
    snapshot_dirty: bool,
    last_snapshot_write: std::time::Instant,
    view: CatalogueView,
    row_cache: Vec<FlatRow>,
    row_prefix: Vec<f32>,
    cache_key: Option<(String, SortCol, bool, u64)>,
    list_version: u64,
    limit_warned: bool,
    pending_confirm: Option<PendingConfirm>,
    viewing_info: Option<(String, String)>,
    confirm_remember: bool,
    settings_tab: SettingsTab,
    /// Settings search query (empty = normal tab navigation).
    settings_search: String,
    /// Pending jump-to-field target after a search-result click.
    settings_jump: Option<&'static str>,
    show_about: bool,
    icons: HashMap<String, egui::TextureHandle>,
    position_checked: bool,
    /// A collection enumeration is running on the worker (auto-fetch
    /// after sign-in must never spawn parallel duplicates).
    collection_fetch_in_flight: bool,
    /// Smoothed download speed for the bottom-panel ring indicator.
    display_speed_bps: f64,
    /// Last on-screen rect of the Pattern help popup, kept so the
    /// popup stays open while the pointer is inside it (scroll/drag).
    pattern_tip_rect: Option<Rect>,
}

impl FreecampApp {
    fn new(
        config_path: PathBuf,
        mut settings: freecamp_core::config::Settings,
        profile_lock: Option<freecamp_core::config::ProfileLock>,
    ) -> Self {
        let exe_dir = exe_dir();
        if settings.download_path.trim().is_empty() {
            settings.download_path = default_download_dir();
        }
        let lang = if settings.language.trim().is_empty() {
            "en"
        } else {
            settings.language.as_str()
        };
        let translator = freecamp_core::i18n::Translator::load(lang, &exe_dir);
        let metadata = merged_metadata_fields(&settings);
        let ready = translator.t("status.ready");
        let dark = theme_is_dark(settings.theme);
        let link_ratio = settings.window.link_ratio.clamp(0.10, 0.80);
        let ledger = freecamp_core::ledger::Ledger::open(
            &freecamp_core::config::ledger_path_for_exe(&exe_dir),
        )
        .ok()
        .map(Arc::new);
        let (worker, events) = Worker::spawn(settings.clone());
        let storage_dir = freecamp_core::config::config_dir(settings.location, &exe_dir);
        // No migration from the pre-`data/` executable-directory
        // location: portable profiles start fresh in `data/`.
        let stored_identity = freecamp_core::auth::load_identity(&storage_dir).unwrap_or_default();
        let initial_auth_state = if stored_identity.trim().is_empty() {
            worker::AuthState::NotLoggedIn
        } else {
            worker::AuthState::LoggedIn
        };
        let app = Self {
            profile_lock,
            worker,
            events,
            settings,
            config_path,
            translator,
            urls: Vec::new(),
            link_input: String::new(),
            filter: String::new(),
            albums: Vec::new(),
            focused_rows: Vec::new(),
            focus_anchor: None,
            sort_col: SortCol::Date,
            sort_asc: false,
            collapsed_groups: HashSet::new(),
            standalone_tracks: Vec::new(),
            collection: Vec::new(),
            collection_filter: String::new(),
            collection_sort: CollectionSort::default(),
            collection_incomplete: false,
            scroll_free_x: 0.0,
            scroll_free_y: 0.0,
            scroll_collection_y: 0.0,
            pending_scroll_free: None,
            pending_scroll_collection: None,
            pending_collection_selection: Vec::new(),
            identity_input: stored_identity,
            login_username: String::new(),
            login_password: String::new(),
            confirm_link_input: String::new(),
            auth_state: initial_auth_state,
            auth_username: None,
            auth_message: None,
            metadata,
            metadata_focus_sig: Vec::new(),
            editing_metadata: None,
            edit_buffer: String::new(),
            new_field_name: String::new(),
            show_add_field: false,
            log: vec![(LogLevel::Info, ready)],
            log_autoscroll: true,
            link_ratio,
            downloading: false,
            progress: Default::default(),
            done_files: Default::default(),
            cover_art_id: None,
            cover_color: None,
            cover_image: None,
            cover_loading: false,
            cover_requested: None,
            cover_enabled: true,
            dark,
            show_settings: false,
            settings_draft: None,
            draft_swapped: false,
            settings_decision: None,
            paused: false,
            ledger,
            bytes_progress: HashMap::new(),
            speed_samples: Vec::new(),
            dl_files_done: 0,
            dl_files_total: 0,
            dl_albums_done: 0,
            dl_albums_total: 0,
            dl_failed: 0,
            shutting_down: false,
            snapshot_dirty: false,
            last_snapshot_write: std::time::Instant::now(),
            view: CatalogueView::FreeList,
            row_cache: Vec::new(),
            row_prefix: vec![0.0],
            cache_key: None,
            list_version: 0,
            limit_warned: false,
            pending_confirm: None,
            viewing_info: None,
            editing_from_sentinel: false,
            file_tag_cache: std::cell::RefCell::new(std::collections::HashMap::new()),
            confirm_remember: false,
            settings_tab: SettingsTab::Appearance,
            settings_search: String::new(),
            settings_jump: None,
            show_about: false,
            icons: HashMap::new(),
            position_checked: false,
            collection_fetch_in_flight: false,
            display_speed_bps: 0.0,
            pattern_tip_rect: None,
        };
        let mut app = app;
        // Pending Windows replacement recovery for ledger-known files
        // (no directory scanning): resolve markers for completed jobs'
        // destinations before the session representation is restored.
        if let Some(ledger) = app.ledger.clone() {
            if let Ok(jobs) = ledger.completed_jobs() {
                for job in &jobs {
                    if let Err(e) = freecamp_core::tags::recover_replacement(&job.dest_final) {
                        app.push_log(
                            LogLevel::Warn,
                            format!(
                                "pending replacement recovery for {}: {e}",
                                job.dest_final.display()
                            ),
                        );
                    }
                }
            }
        }
        app.restore_snapshot();
        // Persistent Collection: restore from SQLite at startup.
        // Local-only (no Bandcamp request, no enumeration).
        app.restore_collection_from_ledger();
        app.restore_collection_view_state();
        app
    }

    fn push_log(&mut self, level: LogLevel, msg: impl Into<String>) {
        self.log.push((level, msg.into()));
        if self.log.len() > 500 {
            let drop = self.log.len() - 500;
            self.log.drain(0..drop);
        }
    }

    /// (auth storage dir, legacy exe dir). The storage dir is the
    /// directory holding the active `config.json` (Portable or User).
    fn auth_dirs(&self) -> (PathBuf, PathBuf) {
        let exe = exe_dir();
        let storage = self
            .config_path
            .parent()
            .map(|p| p.to_path_buf())
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| freecamp_core::config::config_dir(self.settings.location, &exe));
        (storage, exe)
    }

    /// Load any saved identity from the active storage directory
    /// and derive the initial auth state from it.
    fn init_auth_state(&mut self) {
        let (storage, _exe) = self.auth_dirs();
        let id = freecamp_core::auth::load_identity(&storage).unwrap_or_default();
        self.identity_input = id.clone();
        self.auth_state = if id.trim().is_empty() {
            worker::AuthState::NotLoggedIn
        } else {
            worker::AuthState::LoggedIn
        };
        self.auth_username = None;
        self.auth_message = None;
    }

    fn auth_busy(&self) -> bool {
        matches!(
            self.auth_state,
            worker::AuthState::LoggingIn
                | worker::AuthState::CaptchaRequired
                | worker::AuthState::VerifyingSession
        )
    }

    fn auth_state_label(&self) -> String {
        let key = match self.auth_state {
            worker::AuthState::NotLoggedIn => "auth.state_not_logged_in",
            worker::AuthState::LoggingIn => "auth.state_logging_in",
            worker::AuthState::CaptchaRequired => "auth.state_captcha_required",
            worker::AuthState::WaitingEmailConfirmation => "auth.state_waiting_email",
            worker::AuthState::VerifyingSession => "auth.state_verifying",
            worker::AuthState::LoggedIn => "auth.state_logged_in",
            worker::AuthState::LoginFailed => "auth.state_login_failed",
        };
        self.translator.t(key)
    }

    /// Start a credential login on the worker. Returns false (and
    /// sends nothing) while another attempt is running.
    fn try_start_login(&mut self) -> bool {
        if self.auth_busy() {
            return false;
        }
        let username = self.login_username.trim().to_string();
        let password = self.login_password.clone();
        if username.is_empty() || password.is_empty() {
            self.push_log(
                LogLevel::Warn,
                "enter username and password to log in".to_string(),
            );
            return false;
        }
        self.auth_state = worker::AuthState::LoggingIn;
        self.auth_message = None;
        self.worker.send(Command::Login { username, password });
        true
    }

    /// Submit a pasted email-confirmation link to the worker session.
    fn try_confirm_login_link(&mut self) -> bool {
        if self.auth_state != worker::AuthState::WaitingEmailConfirmation || self.auth_busy() {
            return false;
        }
        let url = self.confirm_link_input.trim().to_string();
        if url.is_empty() {
            return false;
        }
        self.auth_state = worker::AuthState::VerifyingSession;
        self.worker.send(Command::ConfirmLoginLink { url });
        true
    }

    /// Log out: clear the stored identity and local auth state. The
    /// already-loaded local collection is NOT deleted.
    fn logout(&mut self) {
        let (storage, _exe) = self.auth_dirs();
        freecamp_core::auth::clear_identity(&storage);
        self.identity_input.clear();
        self.login_password.clear();
        self.confirm_link_input.clear();
        self.auth_username = None;
        self.auth_message = None;
        self.auth_state = worker::AuthState::NotLoggedIn;
        self.worker.send(Command::Logout);
        self.push_log(LogLevel::Info, "logged out of Bandcamp".to_string());
    }

    /// Start collection enumeration after sign-in data was saved
    /// (credential login or manual identity). Event-driven only:
    /// guarded against parallel duplicates and missing identity.
    /// Returns true when a fetch was actually started.
    fn maybe_auto_fetch_collection(&mut self) -> bool {
        if self.collection_fetch_in_flight || self.downloading || self.shutting_down {
            return false;
        }
        if self.identity_input.trim().is_empty() {
            return false;
        }
        self.collection_fetch_in_flight = true;
        self.push_log(LogLevel::Info, "fetching collection".to_string());
        self.worker.send(Command::FetchCollection);
        true
    }

    /// Apply a worker auth-state event. On success the password and
    /// confirmation fields are cleared.
    fn apply_auth_state(
        &mut self,
        state: worker::AuthState,
        username: Option<String>,
        message: Option<String>,
    ) {
        self.auth_state = state;
        match state {
            worker::AuthState::LoggedIn => {
                self.login_password.clear();
                self.confirm_link_input.clear();
                if let Some(u) = username {
                    self.auth_username = Some(u);
                }
                let (storage, _exe) = self.auth_dirs();
                if let Some(id) = freecamp_core::auth::load_identity(&storage) {
                    self.identity_input = id;
                }
                // Saved sign-in data now refreshes the collection
                // automatically (no manual Fetch step).
                self.maybe_auto_fetch_collection();
            }
            worker::AuthState::NotLoggedIn => {
                self.auth_username = None;
            }
            _ => {}
        }
        match &message {
            Some(m) => {
                let level = if matches!(
                    state,
                    worker::AuthState::LoginFailed | worker::AuthState::NotLoggedIn
                ) {
                    LogLevel::Warn
                } else {
                    LogLevel::Info
                };
                self.push_log(level, m.clone());
                self.auth_message = Some(m.clone());
            }
            None => {
                if matches!(
                    state,
                    worker::AuthState::LoggingIn | worker::AuthState::LoggedIn
                ) {
                    self.auth_message = None;
                }
            }
        }
    }

    /// Restore the previous session representation from the crash snapshot
    /// (if any). Entries are marked needs-update and refreshed by a
    /// background Fetch; if that fails, the restored representation stays.
    /// This never depends on a permanent Bandcamp metadata cache.
    /// Wait (bounded) for the worker's shutdown acknowledgement,
    /// draining log lines meanwhile.
    fn wait_for_shutdown_ack(&mut self, timeout: std::time::Duration) -> bool {
        let deadline = std::time::Instant::now() + timeout;
        loop {
            match self.events.try_recv() {
                Ok(Event::ShutdownAck) => return true,
                Ok(Event::Log { level, message }) => self.push_log(level, message),
                Ok(_) => {}
                Err(tokio::sync::mpsc::error::TryRecvError::Empty) => {
                    if std::time::Instant::now() >= deadline {
                        return false;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
                Err(tokio::sync::mpsc::error::TryRecvError::Disconnected) => return false,
            }
        }
    }

    fn rowref_for_key(&self, sel: &freecamp_core::session::SessionSelection) -> Option<RowRef> {
        let ai = self.albums.iter().position(|a| a.url == sel.source_url)?;
        match sel.track_number {
            None => Some(RowRef {
                album: ai,
                track: None,
            }),
            Some(n) => {
                let ti = self.albums[ai]
                    .tracks
                    .iter()
                    .position(|t| t.number == n && !t.is_placeholder)?;
                Some(RowRef {
                    album: ai,
                    track: Some(ti),
                })
            }
        }
    }

    fn focus_key(&self, row: RowRef) -> Option<freecamp_core::session::SessionSelection> {
        let album = self.albums.get(row.album)?;
        let track_number = match row.track {
            None => None,
            Some(ti) => Some(album.tracks.get(ti)?.number),
        };
        Some(freecamp_core::session::SessionSelection {
            source_url: album.url.clone(),
            track_number,
        })
    }

    fn restore_snapshot(&mut self) {
        use freecamp_core::session::{load_snapshot_detailed, SnapshotLoad};
        let snap = match load_snapshot_detailed(&self.config_path) {
            SnapshotLoad::Loaded(s) => s,
            SnapshotLoad::Absent => return,
            SnapshotLoad::Corrupt { preserved } => {
                self.push_log(
                    LogLevel::Warn,
                    format!(
                        "session snapshot corrupt ({}); starting with an empty Free List",
                        match &preserved {
                            Some(p) => format!("original preserved at {}", p.display()),
                            None => "original left in place".to_string(),
                        }
                    ),
                );
                return;
            }
            SnapshotLoad::Unsupported { version } => {
                self.push_log(
                    LogLevel::Warn,
                    format!(
                        "session snapshot version {version} is not supported by this build; starting empty"
                    ),
                );
                return;
            }
        };
        let v2 = snap.version >= 2;
        let mut urls = Vec::new();
        let mut skipped: usize = 0;
        for e in &snap.free_list {
            urls.push(e.source_url.clone());
            let entry_needs_update = if v2 { e.needs_update } else { true };
            let tracks: Vec<TrackRow> = e
                .tracks
                .iter()
                .map(|t| TrackRow {
                    number: t.number,
                    title: t.title.clone(),
                    duration_secs: t.duration_secs,
                    is_free: false,
                    has_free_download: false,
                    is_available: t.is_available,
                    has_own_cover: false,
                    art_id: None,
                    title_link: None,
                    selected: false,
                    dl_state: RowDlState::Idle,
                    dl_received: 0,
                    dl_total: 0,
                    is_placeholder: t.is_placeholder,
                    needs_update: e.kind == "track" && entry_needs_update,
                    description: None,
                    description_state: freecamp_core::model::DescriptionState::NotFetched,
                    licence_kind: t.licence_kind,
                    license_name: None,
                    sample_rate_hz: None,
                    artist: None,
                    can_stream: t.can_stream,
                    official_download: None,
                    unreleased: false,
                    copyright_notice: None,
                    bit_depth: None,
                    sample_rate_source: freecamp_core::model::QualitySource::Unknown,
                    bit_depth_source: freecamp_core::model::QualitySource::Unknown,
                })
                .collect();
            if e.kind == "track" {
                if let Some(t) = tracks.into_iter().next() {
                    self.standalone_tracks
                        .push((t, e.source_url.clone(), false));
                } else {
                    skipped += 1;
                }
            } else {
                self.albums.push(AlbumRow {
                    id: e.id,
                    title: e.title.clone(),
                    artist: e.artist.clone(),
                    url: e.source_url.clone(),
                    is_free: false,
                    art_id: None,
                    release_date: String::new(),
                    source: e.source_url.clone(),
                    tracks,
                    selected: false,
                    expanded: snap.expanded_albums.contains(&e.source_url),
                    needs_update: entry_needs_update,
                    dl_state: RowDlState::Idle,
                    dl_received: 0,
                    dl_total: 0,
                    licence_kind: freecamp_core::model::LicenceKind::Unknown,
                    license_name: None,
                    copyright_notice: None,
                    acquisition: freecamp_core::model::AcquisitionKind::Unknown,
                    price: None,
                    currency: None,
                    is_preorder: false,
                    subscriber_only: false,
                    has_package_artwork: false,
                    has_packages: false,
                });
            }
        }
        // Selection by stable identity (source URL + track number);
        // entries that no longer exist are skipped with a diagnostic.
        for sel in &snap.selection {
            let mut matched = false;
            match sel.track_number {
                None => {
                    if let Some(a) = self.albums.iter_mut().find(|a| a.url == sel.source_url) {
                        a.selected = true;
                        for t in &mut a.tracks {
                            t.selected = t.is_available && !t.is_placeholder;
                        }
                        matched = true;
                    }
                    for st in self.standalone_tracks.iter_mut() {
                        if st.1 == sel.source_url {
                            st.2 = true;
                            st.0.selected = true;
                            matched = true;
                        }
                    }
                }
                Some(n) => {
                    if let Some(a) = self.albums.iter_mut().find(|a| a.url == sel.source_url) {
                        for t in &mut a.tracks {
                            if t.number == n && !t.is_placeholder {
                                t.selected = true;
                                matched = true;
                            }
                        }
                    }
                    for st in self.standalone_tracks.iter_mut() {
                        if st.1 == sel.source_url && st.0.number == n {
                            st.0.selected = true;
                            st.2 = true;
                            matched = true;
                        }
                    }
                }
            }
            if !matched {
                skipped += 1;
            }
        }
        // Focus actually restored (by identity), not just rebuilt.
        let mut focus_skipped: usize = 0;
        if !snap.focused.is_empty() {
            let mut rows = Vec::new();
            for sel in &snap.focused {
                match self.rowref_for_key(sel) {
                    Some(r) => rows.push(r),
                    None => focus_skipped += 1,
                }
            }
            self.focused_rows = rows;
        }
        if let Some(anchor) = &snap.focus_anchor {
            match self.rowref_for_key(anchor) {
                Some(r) => self.focus_anchor = Some(r),
                None => focus_skipped += 1,
            }
        }
        // Expansion, view/tab, filters, sorts (v1 defaults are the
        // same values a fresh app starts with).
        self.collapsed_groups = snap.collapsed_groups.iter().cloned().collect();
        self.view = match snap.view.as_str() {
            "collection" => CatalogueView::Collection,
            _ => CatalogueView::FreeList,
        };
        self.settings_tab = match snap.settings_tab.as_str() {
            "downloads" => SettingsTab::Downloads,
            "artwork" => SettingsTab::Artwork,
            "free" => SettingsTab::Free,
            "config" => SettingsTab::Config,
            _ => SettingsTab::Appearance,
        };
        self.filter = snap.filter.clone();
        self.sort_col = match snap.sort_col.as_str() {
            "artist" => SortCol::Artist,
            "title" => SortCol::Title,
            "duration" => SortCol::Duration,
            _ => SortCol::Date,
        };
        self.sort_asc = snap.sort_asc;
        self.collection_filter = snap.collection_filter.clone();
        self.collection_sort = match snap.collection_sort.as_str() {
            "title-asc" => CollectionSort::TitleAsc,
            "title-desc" => CollectionSort::TitleDesc,
            "artist-asc" => CollectionSort::ArtistAsc,
            "artist-desc" => CollectionSort::ArtistDesc,
            "duration-asc" => CollectionSort::DurationAsc,
            "duration-desc" => CollectionSort::DurationDesc,
            _ => CollectionSort::Bandcamp,
        };
        // Collection view state only: entries/tracklists come from
        // SQLite in `restore_collection_from_ledger` (called after
        // this in `new`); selection is applied there by identity.
        self.pending_collection_selection = snap
            .collection_selection
            .iter()
            .map(|k| (k.account.clone(), k.item_id, k.item_type.clone()))
            .collect();
        self.pending_scroll_free = Some((snap.scroll_free_x.max(0.0), snap.scroll_free_y.max(0.0)));
        self.pending_scroll_collection = Some(snap.scroll_collection_y.max(0.0));
        self.list_version += 1;
        if !urls.is_empty() {
            self.push_log(
                LogLevel::Warn,
                format!(
                    "restored previous session ({} entries, unverified — refreshing)",
                    urls.len()
                ),
            );
        }
        let skipped_total = skipped + focus_skipped;
        if skipped_total > 0 {
            self.push_log(
                LogLevel::Warn,
                format!("session restore skipped {skipped_total} stale selection/focus entries"),
            );
        }
        if !urls.is_empty() {
            self.worker.send(Command::Fetch { urls });
        }
    }

    /// Persist the current session representation to the crash snapshot.
    /// An empty Free List removes any previous snapshot file so a
    /// later launch can never resurrect an old list. Downloaded-job
    /// state is NOT recorded here — the ledger owns it independently.
    fn write_snapshot(&mut self) {
        use freecamp_core::session::{
            CollectionSelectionKey, SessionEntry, SessionSelection, SessionTrack,
        };
        let mut entries: Vec<SessionEntry> = Vec::new();
        let mut selection: Vec<SessionSelection> = Vec::new();
        for a in &self.albums {
            entries.push(SessionEntry {
                source_url: a.url.clone(),
                kind: "album".into(),
                id: a.id,
                title: a.title.clone(),
                artist: a.artist.clone(),
                tracks: a
                    .tracks
                    .iter()
                    .map(|t| SessionTrack {
                        number: t.number,
                        title: t.title.clone(),
                        duration_secs: t.duration_secs,
                        is_available: t.is_available,
                        can_stream: t.can_stream,
                        licence_kind: t.licence_kind,
                        is_placeholder: t.is_placeholder,
                    })
                    .collect(),
                needs_update: a.needs_update,
            });
            if a.selected {
                selection.push(SessionSelection {
                    source_url: a.url.clone(),
                    track_number: None,
                });
            }
            for t in a.tracks.iter().filter(|t| t.selected) {
                selection.push(SessionSelection {
                    source_url: a.url.clone(),
                    track_number: Some(t.number),
                });
            }
        }
        for (t, url, sel) in &self.standalone_tracks {
            entries.push(SessionEntry {
                source_url: url.clone(),
                kind: "track".into(),
                id: 0,
                title: t.title.clone(),
                artist: String::new(),
                tracks: vec![SessionTrack {
                    number: t.number,
                    title: t.title.clone(),
                    duration_secs: t.duration_secs,
                    is_available: t.is_available,
                    can_stream: t.can_stream,
                    licence_kind: t.licence_kind,
                    is_placeholder: t.is_placeholder,
                }],
                // Persisted stale/unverified marker for standalone tracks.
                needs_update: t.needs_update,
            });
            if *sel {
                selection.push(SessionSelection {
                    source_url: url.clone(),
                    track_number: None,
                });
            }
        }
        // Collection view state is independent persistent UI state:
        // it is written even when the Free List is empty (below),
        // so it never depends on snapshot survival.
        self.write_collection_view_state();
        if entries.is_empty() {
            // No Free List: the old snapshot must not survive to
            // resurrect a superseded list on the next launch.
            freecamp_core::session::remove_snapshot(&self.config_path);
            return;
        }
        let mut snap = freecamp_core::session::SessionSnapshot::new(entries, selection);
        snap.focused = self
            .focused_rows
            .iter()
            .filter_map(|&r| self.focus_key(r))
            .collect();
        snap.focus_anchor = self.focus_anchor.and_then(|r| self.focus_key(r));
        let mut collapsed: Vec<String> = self.collapsed_groups.iter().cloned().collect();
        collapsed.sort();
        snap.collapsed_groups = collapsed;
        snap.expanded_albums = self
            .albums
            .iter()
            .filter(|a| a.expanded)
            .map(|a| a.url.clone())
            .collect();
        snap.view = match self.view {
            CatalogueView::FreeList => "free".into(),
            CatalogueView::Collection => "collection".into(),
        };
        snap.settings_tab = match self.settings_tab {
            SettingsTab::Appearance => "appearance".into(),
            SettingsTab::Downloads => "downloads".into(),
            SettingsTab::Artwork => "artwork".into(),
            SettingsTab::Free => "free".into(),
            SettingsTab::Config => "config".into(),
        };
        snap.filter = self.filter.clone();
        snap.sort_col = match self.sort_col {
            SortCol::Date => "date".into(),
            SortCol::Artist => "artist".into(),
            SortCol::Title => "title".into(),
            SortCol::Duration => "duration".into(),
        };
        snap.sort_asc = self.sort_asc;
        snap.collection_filter = self.collection_filter.clone();
        snap.collection_sort = match self.collection_sort {
            CollectionSort::Bandcamp => "bandcamp".into(),
            CollectionSort::TitleAsc => "title-asc".into(),
            CollectionSort::TitleDesc => "title-desc".into(),
            CollectionSort::ArtistAsc => "artist-asc".into(),
            CollectionSort::ArtistDesc => "artist-desc".into(),
            CollectionSort::DurationAsc => "duration-asc".into(),
            CollectionSort::DurationDesc => "duration-desc".into(),
        };
        snap.collection_selection = self
            .collection
            .iter()
            .filter(|r| r.selected)
            .map(|r| CollectionSelectionKey {
                account: r.account.clone(),
                item_id: r.item_id,
                item_type: r.item_type.clone(),
            })
            .collect();
        snap.scroll_free_x = self.scroll_free_x;
        snap.scroll_free_y = self.scroll_free_y;
        snap.scroll_collection_y = self.scroll_collection_y;
        if let Err(e) = freecamp_core::session::write_snapshot(&self.config_path, &snap) {
            self.push_log(LogLevel::Warn, format!("session snapshot: {e}"));
        }
    }

    /// Staged settings draft accessor (created lazily from active settings).
    fn draft_mut(&mut self) -> &mut freecamp_core::config::Settings {
        self.settings_draft
            .get_or_insert_with(|| self.settings.clone())
    }

    /// The settings object GUI edits should bind to: the draft view while
    /// the Settings dialog holds the swap, otherwise the staged draft.
    fn edit_settings(&mut self) -> &mut freecamp_core::config::Settings {
        if self.draft_swapped {
            &mut self.settings
        } else {
            self.draft_mut()
        }
    }

    fn rebuild_metadata_from_settings(&mut self) {
        self.metadata = merged_metadata_fields(&self.settings);
        self.metadata_focus_sig.clear();
    }

    /// Stage sidebar layout changes into the draft (Apply required; the
    /// config file is only written on normal exit).
    fn stage_metadata_layout(&mut self) {
        let names: Vec<String> = self.metadata.iter().map(|f| f.name.clone()).collect();
        let customs: Vec<(String, String)> = self
            .metadata
            .iter()
            .map(|f| {
                (
                    f.name.clone(),
                    if f.multiline { "multiline" } else { "single" }.to_string(),
                )
            })
            .collect();
        let target = self.edit_settings();
        target.tags.field_order = names;
        target.tags.custom_fields = customs;
        self.push_log(
            LogLevel::Info,
            "metadata layout staged — open Settings and Apply to save".to_string(),
        );
    }

    fn free_release_count(&self) -> usize {
        self.albums.len() + self.standalone_tracks.len()
    }

    /// Admit one new unique release within the configured limit.
    /// Logs a warning once when the limit is reached.
    fn admit_new_release(&mut self) -> bool {
        let limit = self.settings.free.list_limit.clamp(1, 9999);
        if self.free_release_count() < limit {
            self.limit_warned = false;
            return true;
        }
        if !self.limit_warned {
            self.limit_warned = true;
            self.push_log(
                LogLevel::Warn,
                format!(
                    "Free List limit ({limit}) reached — new releases not added. Remove entries or raise the limit in Settings."
                ),
            );
        }
        false
    }

    // ---- confirmations (slug-based, remembered in the ledger) ----

    fn request_confirm(&mut self, slug: &str, title: &str, message: String, action: ConfirmAction) {
        if let Some(ledger) = &self.ledger {
            match ledger.get_confirm(slug) {
                Ok(Some(true)) => {
                    self.execute_confirm(action);
                    return;
                }
                Ok(Some(false)) => {
                    self.push_log(
                        LogLevel::Info,
                        format!("{slug}: remembered No — nothing removed"),
                    );
                    return;
                }
                _ => {}
            }
        }
        self.confirm_remember = false;
        self.pending_confirm = Some(PendingConfirm {
            slug: slug.to_string(),
            title: title.to_string(),
            message,
            action,
        });
    }

    fn request_remove_album(&mut self, url: &str) {
        let label = self
            .albums
            .iter()
            .find(|a| a.url == url)
            .map(|a| format!("{} — {}", a.artist, a.title))
            .unwrap_or_else(|| url.to_string());
        self.request_confirm(
            "free.remove-release",
            "Remove release",
            format!("Remove “{label}” from the Free List?\nDownloaded files and download history are kept."),
            ConfirmAction::RemoveAlbum { url: url.to_string() },
        );
    }

    fn request_remove_group(&mut self, domain: &str) {
        self.request_confirm(
            "free.remove-group",
            "Remove group",
            format!("Remove all releases from “{domain}” from the Free List?\nDownloaded files and download history are kept."),
            ConfirmAction::RemoveGroup {
                domain: domain.to_string(),
            },
        );
    }

    fn request_clear_free_list(&mut self) {
        self.request_confirm(
            "free.clear-list",
            "Clear Free List",
            "Clear the entire Free List?\nDownloaded files, partial downloads and download history are kept.".to_string(),
            ConfirmAction::ClearFreeList,
        );
    }

    fn execute_confirm(&mut self, action: ConfirmAction) {
        match action {
            ConfirmAction::RemoveAlbum { url } => {
                self.albums.retain(|a| a.url != url);
                self.standalone_tracks.retain(|(_, u, _)| u != &url);
            }
            ConfirmAction::RemoveGroup { domain } => {
                self.albums
                    .retain(|a| source_domain(&a.source, &a.url) != domain);
                self.standalone_tracks
                    .retain(|(_, u, _)| source_domain(u, u) != domain);
                self.collapsed_groups.remove(&domain);
            }
            ConfirmAction::ClearFreeList => {
                self.albums.clear();
                self.standalone_tracks.clear();
                self.collapsed_groups.clear();
            }
        }
        // Catalogue removal only: ledger rows, downloaded files and
        // partial downloads are deliberately untouched.
        self.focused_rows.clear();
        self.metadata_focus_sig.clear();
        self.editing_metadata = None;
        self.list_version += 1;
        self.snapshot_dirty = true;
        self.limit_warned = false;
    }

    /// Resolve the pending confirmation: persist the remembered choice
    /// (when requested) and execute the action on Yes. Shared by the Yes /
    /// No buttons, Escape, and the window close control (all No paths).
    fn resolve_confirm(&mut self, yes: bool, remember: bool) {
        let Some(pending) = self.pending_confirm.take() else {
            return;
        };
        if remember {
            if let Some(ledger) = &self.ledger {
                let _ = ledger.set_confirm(&pending.slug, yes);
            }
        }
        if yes {
            self.execute_confirm(pending.action);
            self.push_log(LogLevel::Info, format!("{}: confirmed", pending.slug));
        } else {
            self.push_log(LogLevel::Info, format!("{}: cancelled", pending.slug));
        }
    }

    /// Track-description viewer (Stage 3E): shows the fetched individual
    /// track description only; never the album description.
    // Deliberately a non-modal Window: reading track info must not
    // block the main UI (the Modal rule applies to Settings/About and
    // confirmation dialogs).
    fn info_viewer_ui(&mut self, ctx: &Context) {
        let Some((title, text)) = self.viewing_info.clone() else {
            return;
        };
        let mut open = true;
        let mut close_clicked = false;
        egui::Window::new(format!("Track info — {title}"))
            .open(&mut open)
            .collapsible(false)
            .resizable(true)
            .default_width(420.0)
            .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                egui::ScrollArea::vertical()
                    .id_salt("track_info_scroll")
                    .max_height(320.0)
                    .show(ui, |ui| {
                        ui.label(&text);
                    });
                if ui.button("Close").clicked() {
                    close_clicked = true;
                }
            });
        if close_clicked {
            open = false;
        }
        if !open {
            self.viewing_info = None;
        }
    }

    fn confirm_ui(&mut self, ctx: &Context) {
        let Some(pending) = &self.pending_confirm else {
            return;
        };
        let mut decision: Option<bool> = None;
        let mut remember = self.confirm_remember;
        let title = pending.title.clone();
        let message = pending.message.clone();
        // Backdrop click is exactly No (including when Remember is
        // checked): the modal backdrop is the close affordance.
        let resp = egui::Modal::new(egui::Id::unique("confirm_dialog")).show(ctx, |ui| {
            ui.set_width(380.0);
            ui.heading(&title);
            ui.add_space(4.0);
            ui.label(&message);
            ui.add_space(6.0);
            ui.checkbox(&mut remember, "Remember my choice for this action");
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if ui.button("Yes").clicked() {
                    decision = Some(true);
                }
                if ui.button("No").clicked() {
                    decision = Some(false);
                }
            });
        });
        self.confirm_remember = remember;
        if resp.backdrop_response.clicked() && decision.is_none() {
            decision = Some(false);
        }
        // Escape means No.
        if decision.is_none() && ctx.input(|i| i.key_pressed(Key::Escape)) {
            decision = Some(false);
        }
        if let Some(yes) = decision {
            self.resolve_confirm(yes, remember);
        }
    }

    /// Mark a finished release by stable identity (URL), never by title.
    /// Returns true when a catalogue row matched.
    fn apply_release_done(&mut self, release_key: &str) -> bool {
        if release_key.is_empty() {
            return false;
        }
        if let Some(a) = self.albums.iter_mut().find(|a| a.url == release_key) {
            a.dl_state = RowDlState::Completed;
            return true;
        }
        let mut matched = false;
        for (t, url, sel) in &mut self.standalone_tracks {
            if url == release_key {
                t.dl_state = RowDlState::Completed;
                *sel = t.selected;
                matched = true;
            }
        }
        matched
    }

    /// Mark a failed release by stable identity. Returns match status.
    fn apply_failed_key(&mut self, release_key: &str) -> bool {
        if release_key.is_empty() {
            return false;
        }
        if let Some(a) = self.albums.iter_mut().find(|a| a.url == release_key) {
            a.dl_state = RowDlState::Failed;
            return true;
        }
        let mut matched = false;
        for (t, url, _) in &mut self.standalone_tracks {
            if url == release_key {
                t.dl_state = RowDlState::Failed;
                matched = true;
            }
        }
        matched
    }

    /// Count a finished transfer toward track completion. Artwork and
    /// release-level transfers (empty track key) never count.
    fn note_file_done(&mut self, artwork: bool, track_key: &str) {
        if !artwork && track_key.starts_with('#') {
            self.dl_files_done += 1;
        }
    }

    fn refresh_album_dl(a: &mut AlbumRow) {
        a.dl_received = a.tracks.iter().map(|t| t.dl_received).sum();
        a.dl_total = a.tracks.iter().map(|t| t.dl_total).sum();
        if !a.tracks.is_empty() && a.tracks.iter().all(|t| t.dl_state == RowDlState::Completed) {
            a.dl_state = RowDlState::Completed;
        }
    }

    fn track_key_is_placeholder(&self, release: &str, track: &str) -> bool {
        let Some(n) = track.strip_prefix('#').and_then(|x| x.parse::<u32>().ok()) else {
            return false;
        };
        if let Some(a) = self.albums.iter().find(|a| a.url == release) {
            return a
                .tracks
                .iter()
                .find(|t| t.number == n)
                .map(|t| t.is_placeholder)
                .unwrap_or(false);
        }
        self.standalone_tracks
            .iter()
            .find(|(t, url, _)| url == release && t.number == n)
            .map(|(t, _, _)| t.is_placeholder)
            .unwrap_or(false)
    }

    /// Apply measured file properties by stable identity (Stage 3D).
    /// Placeholders are never modified. No layout change: values are
    /// carried on the row for later UI use.
    fn apply_track_quality(
        &mut self,
        release: &str,
        track: &str,
        sample_rate_hz: Option<u32>,
        bit_depth: Option<u8>,
        sample_rate_source: freecamp_core::model::QualitySource,
        bit_depth_source: freecamp_core::model::QualitySource,
    ) {
        if self.track_key_is_placeholder(release, track) {
            return;
        }
        let n = track.strip_prefix('#').and_then(|x| x.parse::<u32>().ok());
        let Some(n) = n else { return };
        if let Some(a) = self.albums.iter_mut().find(|a| a.url == release) {
            if let Some(t) = a.tracks.iter_mut().find(|t| t.number == n) {
                if sample_rate_hz.is_some() {
                    t.sample_rate_hz = sample_rate_hz;
                }
                if bit_depth.is_some() {
                    t.bit_depth = bit_depth;
                }
                t.sample_rate_source = sample_rate_source;
                t.bit_depth_source = bit_depth_source;
            }
            return;
        }
        for (t, url, _) in &mut self.standalone_tracks {
            if url == release && t.number == n {
                if sample_rate_hz.is_some() {
                    t.sample_rate_hz = sample_rate_hz;
                }
                if bit_depth.is_some() {
                    t.bit_depth = bit_depth;
                }
                t.sample_rate_source = sample_rate_source;
                t.bit_depth_source = bit_depth_source;
            }
        }
    }

    /// Apply real byte progress by stable release/track identity.
    fn apply_bytes(&mut self, release: &str, track: &str, received: u64, total: u64) {
        let state = if self.paused {
            RowDlState::Paused
        } else {
            RowDlState::Downloading
        };
        if !track.is_empty() {
            let n = track.strip_prefix('#').and_then(|x| x.parse::<u32>().ok());
            if let Some(n) = n {
                if let Some(a) = self.albums.iter_mut().find(|a| a.url == release) {
                    if let Some(t) = a.tracks.iter_mut().find(|t| t.number == n) {
                        if t.is_placeholder {
                            return;
                        }
                        t.dl_received = received;
                        if total > 0 {
                            t.dl_total = total;
                        }
                        if t.dl_state != RowDlState::Completed {
                            t.dl_state = state;
                        }
                    }
                    Self::refresh_album_dl(a);
                    return;
                }
                for (t, url, _) in &mut self.standalone_tracks {
                    if url == release && t.number == n && !t.is_placeholder {
                        t.dl_received = received;
                        if total > 0 {
                            t.dl_total = total;
                        }
                        if t.dl_state != RowDlState::Completed {
                            t.dl_state = state;
                        }
                    }
                }
            }
        } else if let Some(a) = self.albums.iter_mut().find(|a| a.url == release) {
            a.dl_received = received;
            if total > 0 {
                a.dl_total = total;
            }
            if a.dl_state != RowDlState::Completed {
                a.dl_state = state;
            }
        }
    }

    /// Apply a finished transfer by stable identity + counters.
    fn apply_file_done(&mut self, release: &str, track: &str, artwork: bool) {
        if artwork {
            return;
        }
        // Placeholders never count or complete (Stage 3B.1).
        if self.track_key_is_placeholder(release, track) {
            return;
        }
        self.note_file_done(artwork, track);
        if !track.is_empty() {
            let n = track.strip_prefix('#').and_then(|x| x.parse::<u32>().ok());
            if let Some(n) = n {
                if let Some(a) = self.albums.iter_mut().find(|a| a.url == release) {
                    if let Some(t) = a.tracks.iter_mut().find(|t| t.number == n) {
                        t.dl_state = RowDlState::Completed;
                        if t.dl_total > 0 {
                            t.dl_received = t.dl_total;
                        }
                    }
                    Self::refresh_album_dl(a);
                    return;
                }
                for (t, url, _) in &mut self.standalone_tracks {
                    if url == release && t.number == n {
                        t.dl_state = RowDlState::Completed;
                        if t.dl_total > 0 {
                            t.dl_received = t.dl_total;
                        }
                    }
                }
            }
        } else if let Some(a) = self.albums.iter_mut().find(|a| a.url == release) {
            if a.dl_state != RowDlState::Completed {
                a.dl_state = RowDlState::Downloading;
            }
        }
    }

    fn mark_finished_row_states(&mut self) {
        let fallback = if self.paused {
            RowDlState::Paused
        } else {
            RowDlState::Failed
        };
        for a in &mut self.albums {
            for t in &mut a.tracks {
                if t.dl_state == RowDlState::Downloading {
                    t.dl_state = fallback;
                }
            }
            if a.dl_state == RowDlState::Downloading {
                if !a.tracks.is_empty()
                    && a.tracks.iter().all(|t| t.dl_state == RowDlState::Completed)
                {
                    a.dl_state = RowDlState::Completed;
                } else {
                    a.dl_state = fallback;
                }
            }
        }
        for (t, _, _) in &mut self.standalone_tracks {
            if t.dl_state == RowDlState::Downloading {
                t.dl_state = fallback;
            }
        }
    }

    fn drain_events(&mut self) {
        while let Ok(ev) = self.events.try_recv() {
            match ev {
                Event::Url { input, kind, notes } => {
                    self.push_log(LogLevel::Info, format!("{input} -> {kind}"));
                    for n in notes {
                        self.push_log(LogLevel::Warn, n);
                    }
                }
                Event::AlbumDiscovered {
                    id,
                    title,
                    artist,
                    url,
                    source,
                    is_free,
                    tracks,
                    art_id,
                    release_date,
                    licence_kind,
                    license_name,
                    copyright_notice,
                    acquisition,
                    price,
                    currency,
                    is_preorder,
                    subscriber_only,
                    has_package_artwork,
                    has_packages,
                } => {
                    self.push_log(
                        LogLevel::Info,
                        format!("album: {title} ({artist}, {} tracks)", tracks.len()),
                    );
                    let is_new = !self
                        .albums
                        .iter()
                        .any(|a| (a.id != 0 && a.id == id) || a.url == url);
                    if is_new && !self.admit_new_release() {
                        continue;
                    }
                    self.snapshot_dirty = true;
                    self.list_version += 1;
                    upsert_album(
                        &mut self.albums,
                        AlbumRow {
                            id,
                            title,
                            artist,
                            url,
                            is_free,
                            art_id,
                            tracks,
                            selected: false,
                            expanded: false,
                            needs_update: false,
                            dl_state: RowDlState::Idle,
                            dl_received: 0,
                            dl_total: 0,
                            licence_kind,
                            license_name,
                            copyright_notice,
                            acquisition,
                            price,
                            currency,
                            is_preorder,
                            subscriber_only,
                            has_package_artwork,
                            has_packages,
                            release_date,
                            source,
                        },
                    );
                }
                Event::TrackDiscovered {
                    id: _id,
                    title,
                    artist,
                    url,
                    is_free,
                    art_id,
                    duration_secs,
                    licence_kind,
                    license_name,
                } => {
                    self.push_log(LogLevel::Info, format!("track: {title} ({artist})"));
                    if self.standalone_tracks.iter().any(|(_, u, _)| u == &url) {
                        continue;
                    }
                    if !self.admit_new_release() {
                        continue;
                    }
                    let tr = TrackRow {
                        number: 1,
                        title: title.clone(),
                        duration_secs,
                        is_free,
                        has_free_download: is_free,
                        is_available: true,
                        has_own_cover: false,
                        art_id,
                        title_link: None,
                        selected: false,
                        dl_state: RowDlState::Idle,
                        dl_received: 0,
                        dl_total: 0,
                        is_placeholder: false,
                        needs_update: false,
                        description: None,
                        description_state: freecamp_core::model::DescriptionState::NotFetched,
                        licence_kind,
                        license_name,
                        sample_rate_hz: None,
                        artist: Some(artist.clone()),
                        can_stream: duration_secs > 0.0,
                        official_download: None,
                        unreleased: false,
                        copyright_notice: None,
                        bit_depth: None,
                        sample_rate_source: freecamp_core::model::QualitySource::Unknown,
                        bit_depth_source: freecamp_core::model::QualitySource::Unknown,
                    };
                    self.snapshot_dirty = true;
                    self.standalone_tracks.push((tr, url, false));
                }
                Event::CollectionItem {
                    account,
                    item_id,
                    item_type,
                    tralbum_id,
                    canonical_url,
                    title,
                    artist,
                    download_url,
                } => {
                    self.push_log(LogLevel::Info, format!("collection: {title} ({item_type})"));
                    upsert_collection_row(
                        &mut self.collection,
                        CollectionRow {
                            account,
                            item_id,
                            item_type,
                            tralbum_id,
                            canonical_url,
                            title,
                            artist,
                            download_url,
                            tracks: Vec::new(),
                            selected: false,
                        },
                    );
                }
                Event::CollectionFetchDone {
                    account,
                    known_total,
                } => {
                    self.collection_fetch_in_flight = false;
                    self.push_log(LogLevel::Info, format!("collection: {known_total} item(s)"));
                    self.reload_collection_rows(&account);
                }
                Event::CollectionFetchFinished => {
                    self.collection_fetch_in_flight = false;
                }
                Event::AuthState {
                    state,
                    username,
                    message,
                } => self.apply_auth_state(state, username, message),
                Event::Log { level, message } => self.push_log(level, message),
                Event::Progress { name, fraction } => {
                    self.progress.insert(name, fraction);
                }
                Event::Bytes {
                    release_key,
                    track_key,
                    artwork: _artwork,
                    name,
                    received,
                    total,
                } => {
                    self.bytes_progress.insert(name.clone(), (received, total));
                    if total > 0 {
                        self.progress.insert(name, received as f32 / total as f32);
                    }
                    self.apply_bytes(&release_key, &track_key, received, total);
                }
                Event::FileDone {
                    release_key,
                    track_key,
                    artwork,
                    name,
                } => {
                    self.done_files.insert(name.clone());
                    self.progress.insert(name, 1.0);
                    self.apply_file_done(&release_key, &track_key, artwork);
                }
                Event::ShutdownAck => {
                    self.push_log(LogLevel::Info, "worker shutdown acknowledged");
                }
                Event::TrackQuality {
                    release_key,
                    track_key,
                    sample_rate_hz,
                    bit_depth,
                    sample_rate_source,
                    bit_depth_source,
                } => {
                    self.apply_track_quality(
                        &release_key,
                        &track_key,
                        sample_rate_hz,
                        bit_depth,
                        sample_rate_source,
                        bit_depth_source,
                    );
                }
                Event::ReleaseDone {
                    release_key,
                    title,
                    files,
                } => {
                    if self.apply_release_done(&release_key) {
                        self.dl_albums_done += 1;
                    }
                    self.push_log(LogLevel::Info, format!("done: {title} ({files} files)"));
                }
                Event::Finished { jobs, files } => {
                    self.push_log(
                        LogLevel::Info,
                        format!("finished: {jobs} job(s), {files} file(s)"),
                    );
                    self.downloading = false;
                    self.mark_finished_row_states();
                    self.paused = false;
                }
                Event::Failed {
                    release_key,
                    title,
                    message,
                } => {
                    if self.apply_failed_key(&release_key) {
                        self.dl_failed += 1;
                    }
                    self.push_log(LogLevel::Error, format!("failed: {title}: {message}"));
                }
                Event::CoverBytes { art_id, bytes } => {
                    self.cover_loading = false;
                    if self.cover_art_id == Some(art_id) {
                        self.cover_color = bytes.as_deref().and_then(decode_cover);
                        self.cover_image = None;
                    }
                }
                Event::FetchDone => {
                    self.push_log(
                        LogLevel::Info,
                        format!(
                            "fetch complete: {} album(s), {} track(s)",
                            self.albums.len(),
                            self.standalone_tracks.len()
                        ),
                    );
                }
            }
        }
    }

    fn start_download(&mut self) {
        if self.shutting_down {
            return;
        }
        // Download exactly the selection (completed work is skipped by the
        // pipeline's ledger check, never re-downloaded blindly).
        let mut items: Vec<DownloadItem> = Vec::new();
        let mut expected: usize = 0;
        for a in &self.albums {
            let available: Vec<&TrackRow> = a.tracks.iter().filter(|t| t.is_available).collect();
            let selected: Vec<&TrackRow> =
                available.iter().filter(|t| t.selected).cloned().collect();
            if selected.is_empty() {
                continue;
            }
            expected += selected.len();
            if selected.len() == available.len() {
                items.push(DownloadItem {
                    url: a.url.clone(),
                    only_tracks: None,
                });
            } else {
                items.push(DownloadItem {
                    url: a.url.clone(),
                    only_tracks: Some(selected.iter().map(|t| t.number).collect()),
                });
            }
        }
        for (t, url, sel) in &self.standalone_tracks {
            if *sel {
                expected += 1;
                let _ = t;
                items.push(DownloadItem {
                    url: url.clone(),
                    only_tracks: None,
                });
            }
        }
        if items.is_empty() {
            self.push_log(LogLevel::Warn, "nothing selected to download");
            return;
        }
        self.downloading = true;
        self.paused = false;
        self.progress.clear();
        self.done_files.clear();
        self.bytes_progress.clear();
        self.speed_samples.clear();
        self.dl_files_done = 0;
        self.dl_files_total = expected;
        self.dl_albums_done = 0;
        self.dl_albums_total = items.len();
        self.dl_failed = 0;
        for a in &mut self.albums {
            for t in &mut a.tracks {
                if t.selected && t.is_available {
                    t.dl_state = RowDlState::Downloading;
                    t.dl_received = 0;
                    t.dl_total = 0;
                }
            }
            if a.tracks.iter().any(|t| t.selected) {
                a.dl_state = RowDlState::Downloading;
                a.dl_received = 0;
                a.dl_total = 0;
            }
        }
        for (t, _, sel) in &mut self.standalone_tracks {
            if *sel {
                t.dl_state = RowDlState::Downloading;
                t.dl_received = 0;
                t.dl_total = 0;
            }
        }
        self.worker.send(Command::Download {
            items,
            out_dir: self.settings.download_path.clone(),
            pattern: self.settings.pattern.clone(),
        });
    }

    /// Rebuild this account's collection rows from the durable
    /// ledger after a persisted fetch (order = ledger order:
    /// newest epoch, then position). Selection is preserved by
    /// stable identity; other accounts' rows are untouched. Rows
    /// never carry signed download URLs — fresh links are resolved
    /// at download time via `search_items`.
    /// Whether any persisted account is mid-enumeration.
    fn refresh_collection_incomplete(&mut self) {
        let Some(ledger) = self.ledger.clone() else {
            self.collection_incomplete = false;
            return;
        };
        let incomplete = ledger
            .collection_accounts()
            .map(|accs| {
                accs.iter().any(
                    |a| matches!(ledger.read_collection_state(a), Ok(Some(st)) if !st.complete),
                )
            })
            .unwrap_or(false);
        self.collection_incomplete = incomplete;
    }

    /// Restore the entire Collection view from SQLite (startup).
    /// Local-only: performs no network access and starts no
    /// enumeration; an empty/absent ledger yields an empty view.
    /// Incomplete enumerations are flagged, never presented as a
    /// confirmed-complete library.
    /// Persist Collection view state (filter/sort/scroll/selection/
    /// active view) to `collection-view.json` — independent of the
    /// crash snapshot and of Free List contents.
    fn write_collection_view_state(&mut self) {
        let state = freecamp_core::session::CollectionViewState {
            version: 1,
            filter: self.collection_filter.clone(),
            sort: match self.collection_sort {
                CollectionSort::Bandcamp => "bandcamp".into(),
                CollectionSort::TitleAsc => "title-asc".into(),
                CollectionSort::TitleDesc => "title-desc".into(),
                CollectionSort::ArtistAsc => "artist-asc".into(),
                CollectionSort::ArtistDesc => "artist-desc".into(),
                CollectionSort::DurationAsc => "duration-asc".into(),
                CollectionSort::DurationDesc => "duration-desc".into(),
            },
            scroll_y: self.scroll_collection_y,
            selection: self
                .collection
                .iter()
                .filter(|r| r.selected)
                .map(|r| freecamp_core::session::CollectionSelectionKey {
                    account: r.account.clone(),
                    item_id: r.item_id,
                    item_type: r.item_type.clone(),
                })
                .collect(),
            active_view_collection: self.view == CatalogueView::Collection,
        };
        if let Err(e) =
            freecamp_core::session::write_collection_view_state(&self.config_path, &state)
        {
            self.push_log(LogLevel::Warn, format!("collection view state: {e}"));
        }
    }

    /// Restore Collection view state from `collection-view.json`
    /// (authoritative over the snapshot's view-state fields when
    /// present). Runs after the ledger restore, so rows exist.
    /// Selection is applied exactly, by stable identity.
    fn restore_collection_view_state(&mut self) {
        use freecamp_core::session::{load_collection_view_state, CollectionViewLoad};
        let state = match load_collection_view_state(&self.config_path) {
            CollectionViewLoad::Loaded(s) => s,
            CollectionViewLoad::Absent => return,
            CollectionViewLoad::Corrupt { preserved } => {
                self.push_log(
                    LogLevel::Warn,
                    format!(
                        "collection view state corrupt ({}); defaults used",
                        match &preserved {
                            Some(p) => format!("original preserved at {}", p.display()),
                            None => "original left in place".to_string(),
                        }
                    ),
                );
                return;
            }
        };
        self.collection_filter = state.filter.clone();
        self.collection_sort = match state.sort.as_str() {
            "title-asc" => CollectionSort::TitleAsc,
            "title-desc" => CollectionSort::TitleDesc,
            "artist-asc" => CollectionSort::ArtistAsc,
            "artist-desc" => CollectionSort::ArtistDesc,
            "duration-asc" => CollectionSort::DurationAsc,
            "duration-desc" => CollectionSort::DurationDesc,
            _ => CollectionSort::Bandcamp,
        };
        self.pending_scroll_collection = Some(state.scroll_y.max(0.0));
        self.view = if state.active_view_collection {
            CatalogueView::Collection
        } else {
            CatalogueView::FreeList
        };
        let keys: HashSet<(String, u64, String)> = state
            .selection
            .iter()
            .map(|k| (k.account.clone(), k.item_id, k.item_type.clone()))
            .collect();
        for row in &mut self.collection {
            row.selected =
                keys.contains(&(row.account.clone(), row.item_id, row.item_type.clone()));
        }
        self.pending_collection_selection.clear();
    }

    fn restore_collection_from_ledger(&mut self) {
        let Some(ledger) = self.ledger.clone() else {
            return;
        };
        let Ok(accounts) = ledger.collection_accounts() else {
            return;
        };
        for acc in &accounts {
            self.reload_collection_rows(acc);
        }
        self.refresh_collection_incomplete();
        if !self.collection.is_empty() {
            self.push_log(
                LogLevel::Info,
                format!(
                    "collection restored from ledger: {} item(s){}",
                    self.collection.len(),
                    if self.collection_incomplete {
                        " (incomplete enumeration — fetch to finish)"
                    } else {
                        ""
                    }
                ),
            );
        }
        if !self.pending_collection_selection.is_empty() {
            let pending = std::mem::take(&mut self.pending_collection_selection);
            let keys: HashSet<(String, u64, String)> = pending.into_iter().collect();
            for row in &mut self.collection {
                if keys.contains(&(row.account.clone(), row.item_id, row.item_type.clone())) {
                    row.selected = true;
                }
            }
        }
        self.snapshot_dirty = false;
    }

    fn collection_indices(&self) -> Vec<usize> {
        collection_view_indices(
            &self.collection,
            &self.collection_filter,
            self.collection_sort,
        )
    }

    fn reload_collection_rows(&mut self, account: &str) {
        let Some(ledger) = &self.ledger else {
            return;
        };
        let Ok(items) = ledger.read_collection_items(account) else {
            return;
        };
        let selected: HashSet<(u64, String)> = self
            .collection
            .iter()
            .filter(|r| r.selected && r.account == account)
            .map(|r| (r.item_id, r.item_type.clone()))
            .collect();
        self.collection.retain(|r| r.account != account);
        for it in items {
            let key = (it.item_id as u64, it.item_type.clone());
            let tracks = ledger
                .read_collection_tracks(&it.account, it.item_id, &it.item_type)
                .unwrap_or_default()
                .into_iter()
                .map(|t| CollectionTrackRow {
                    track_id: t.track_id as u64,
                    number: t.track_number,
                    title: t.title,
                    artist: t.artist,
                    duration_secs: t.duration_secs,
                    formats: if t.formats.is_empty() {
                        Vec::new()
                    } else {
                        t.formats.split(',').map(str::to_string).collect()
                    },
                })
                .collect();
            self.collection.push(CollectionRow {
                account: it.account.clone(),
                item_id: it.item_id as u64,
                item_type: it.item_type.clone(),
                tralbum_id: it.tralbum_id as u64,
                canonical_url: if it.canonical_url.is_empty() {
                    None
                } else {
                    Some(it.canonical_url.clone())
                },
                title: it.title.clone(),
                artist: if it.artist.is_empty() {
                    None
                } else {
                    Some(it.artist.clone())
                },
                download_url: None,
                tracks,
                selected: selected.contains(&key),
            });
        }
        self.collection_incomplete = ledger
            .collection_accounts()
            .map(|accs| {
                accs.iter().any(
                    |a| matches!(ledger.read_collection_state(a), Ok(Some(st)) if !st.complete),
                )
            })
            .unwrap_or(false);
        self.snapshot_dirty = true;
    }

    fn start_collection_download(&mut self) {
        let items: Vec<freecamp_core::collection::CollectionItem> = self
            .collection
            .iter()
            // Fresh signed links are resolved at download time via
            // search_items; rows intentionally carry no download_url.
            .filter(|c| c.selected)
            .map(|c| freecamp_core::collection::CollectionItem {
                account: c.account.clone(),
                item_id: c.item_id,
                item_type: c.item_type.clone(),
                tralbum_id: c.tralbum_id,
                canonical_url: c.canonical_url.clone(),
                title: c.title.clone(),
                artist: c.artist.clone(),
                download_url: c.download_url.clone(),
            })
            .collect();
        if items.is_empty() {
            self.push_log(
                LogLevel::Warn,
                self.translator.t("status.no_collection_selected"),
            );
            return;
        }
        self.downloading = true;
        self.progress.clear();
        self.done_files.clear();
        self.worker.send(Command::DownloadCollection(items));
    }

    /// Request a cover preview for an art id (loaded by the worker).
    fn request_cover(&mut self, art_id: u64) {
        if self.cover_requested == Some(art_id) && self.cover_art_id == Some(art_id) {
            return;
        }
        self.cover_requested = Some(art_id);
        self.cover_art_id = Some(art_id);
        self.cover_loading = true;
        self.cover_color = None;
        self.cover_image = None;
        self.worker.send(Command::Cover { art_id });
    }

    fn config_path(&self) -> PathBuf {
        self.config_path.clone()
    }

    fn collect_urls(&mut self) {
        let text = sanitize_text(&self.link_input);
        let mut out = Vec::new();
        for token in text.split_whitespace() {
            let t = token.trim_matches(|c: char| c == '"' || c == '\'' || c == '<' || c == '>');
            if !t.to_lowercase().contains("bandcamp.com") {
                continue;
            }
            let with_scheme = if t.starts_with("http://") || t.starts_with("https://") {
                t.to_string()
            } else if let Some(rest) = t.strip_prefix("//") {
                format!("https://{rest}")
            } else {
                format!("https://{t}")
            };
            let norm = classify_url(&with_scheme);
            if norm.kind != UrlKind::Unknown {
                out.push(norm.url.to_string());
            }
        }
        out.sort();
        out.dedup();
        self.urls = out;
    }

    fn do_fetch(&mut self) {
        if self.shutting_down {
            return;
        }
        self.collect_urls();
        if self.urls.is_empty() {
            self.push_log(LogLevel::Warn, "no valid Bandcamp links found");
            return;
        }
        self.push_log(
            LogLevel::Info,
            self.translator
                .t("status.fetching")
                .replace("{}", &self.urls.len().to_string()),
        );
        self.worker.send(Command::Fetch {
            urls: self.urls.clone(),
        });
    }

    /// Activate the applied draft in memory and push it to the worker.
    /// Deliberately does NOT write the config file (exit-only persistence).
    fn apply_settings_draft(&mut self) {
        if self.settings.download_path.trim().is_empty() {
            self.settings.download_path = default_download_dir();
        }
        if self.settings.free.mail_providers.is_empty() {
            self.settings
                .free
                .mail_providers
                .push("guerrillamail".to_string());
        }
        self.push_log(
            LogLevel::Info,
            format!(
                "settings applied (saved on exit): {}",
                self.config_path().display()
            ),
        );
        let lang = if self.settings.language.trim().is_empty() {
            "en"
        } else {
            self.settings.language.as_str()
        };
        self.translator = freecamp_core::i18n::Translator::load(lang, &exe_dir());
        self.worker
            .send(Command::UpdateSettings(Box::new(self.settings.clone())));
    }

    /// Persist configuration to disk. Called ONLY on normal exit.
    /// Handles location migration: write + verify the new location first,
    /// only then retire the old primary (renamed aside, never destroyed
    /// before verification).
    fn save_config_to_disk(&mut self) {
        let exe = exe_dir();
        let target = freecamp_core::config::config_path(self.settings.location, &exe);
        if target != self.config_path {
            match freecamp_core::config::save(&target, &self.settings) {
                Ok(_) => {
                    let verified = freecamp_core::config::serialize_settings(&self.settings)
                        .ok()
                        .zip(std::fs::read_to_string(&target).ok())
                        .map(|(a, b)| a == b)
                        .unwrap_or(false);
                    if verified {
                        if self.config_path.exists() {
                            let ts = std::time::SystemTime::now()
                                .duration_since(std::time::UNIX_EPOCH)
                                .map(|d| d.as_secs())
                                .unwrap_or(0);
                            let aside = PathBuf::from(format!(
                                "{}.migrated-{ts}",
                                self.config_path.display()
                            ));
                            let _ = std::fs::rename(&self.config_path, &aside);
                            let old_bak = freecamp_core::config::backup_path(&self.config_path);
                            if old_bak.exists() {
                                let _ = std::fs::rename(
                                    &old_bak,
                                    PathBuf::from(format!("{}.migrated-{ts}", old_bak.display())),
                                );
                            }
                            // Carry the saved session to the new
                            // storage directory with the verified config.
                            let old_dir = self.config_path.parent().map(|p| p.to_path_buf());
                            let new_dir = target.parent().map(|p| p.to_path_buf());
                            if let (Some(old_dir), Some(new_dir)) = (old_dir, new_dir) {
                                if old_dir != new_dir {
                                    let _ = freecamp_core::auth::migrate_legacy_identity(
                                        &new_dir, &old_dir,
                                    );
                                }
                            }
                        }
                    } else {
                        self.push_log(
                            LogLevel::Error,
                            "config location migration FAILED verification; kept old location"
                                .to_string(),
                        );
                    }
                }
                Err(e) => {
                    self.push_log(
                        LogLevel::Error,
                        format!("config save to {} failed: {e}", target.display()),
                    );
                }
            }
        } else if let Err(e) = freecamp_core::config::save(&self.config_path, &self.settings) {
            self.push_log(LogLevel::Error, format!("config save failed: {e}"));
        }
    }

    fn set_album_checked(&mut self, album: usize, checked: bool) {
        self.snapshot_dirty = true;
        if let Some(a) = self.albums.get_mut(album) {
            a.selected = checked;
            for t in &mut a.tracks {
                if t.is_available {
                    t.selected = checked;
                }
            }
        }
    }

    fn set_track_checked(&mut self, album: usize, track: usize, checked: bool) {
        self.snapshot_dirty = true;
        if let Some(a) = self.albums.get_mut(album) {
            if let Some(t) = a.tracks.get_mut(track) {
                if t.is_available {
                    t.selected = checked;
                }
            }
            let available: Vec<bool> = a
                .tracks
                .iter()
                .filter(|t| t.is_available)
                .map(|t| t.selected)
                .collect();
            if !available.is_empty() {
                a.selected = available.iter().all(|s| *s);
            }
        }
    }

    /// Tri-state for the Queue table header checkbox.
    fn queue_select_all_state(&self) -> TriState {
        let all = !self.albums.is_empty() && self.albums.iter().all(|a| a.selected);
        let any = self
            .albums
            .iter()
            .any(|a| a.selected || a.tracks.iter().any(|t| t.selected));
        if all {
            TriState::Checked
        } else if any {
            TriState::Partial
        } else {
            TriState::Unchecked
        }
    }

    fn set_all_selected(&mut self, selected: bool) {
        for a in &mut self.albums {
            a.selected = selected;
            for t in &mut a.tracks {
                if t.is_available {
                    t.selected = selected;
                }
            }
        }
    }

    fn is_placeholder_row(&self, row: RowRef) -> bool {
        row.track
            .and_then(|t| self.albums.get(row.album).and_then(|a| a.tracks.get(t)))
            .map(|t| t.is_placeholder)
            .unwrap_or(false)
    }

    fn apply_row_click(&mut self, row: RowRef, visible: &[RowRef], mods: egui::Modifiers) {
        if self.is_placeholder_row(row) {
            return;
        }
        if mods.shift {
            let anchor = self.focus_anchor.unwrap_or(row);
            let pa = visible.iter().position(|r| *r == anchor);
            let pc = visible.iter().position(|r| *r == row);
            if let (Some(pa), Some(pc)) = (pa, pc) {
                let (lo, hi) = if pa <= pc { (pa, pc) } else { (pc, pa) };
                let range: Vec<RowRef> = visible[lo..=hi]
                    .iter()
                    .cloned()
                    .filter(|r| !self.is_placeholder_row(*r))
                    .collect();
                apply_shift_range(
                    &mut self.focused_rows,
                    &range,
                    self.settings.range_selection,
                );
            } else {
                self.focused_rows = vec![row];
                self.focus_anchor = Some(row);
            }
        } else if mods.ctrl || mods.command {
            if let Some(pos) = self.focused_rows.iter().position(|r| *r == row) {
                self.focused_rows.remove(pos);
            } else {
                self.focused_rows.push(row);
            }
            self.focus_anchor = Some(row);
        } else {
            self.focused_rows = vec![row];
            self.focus_anchor = Some(row);
        }
        self.snapshot_dirty = true;
    }

    /// The cover that all selected rows agree on, if any.
    fn selected_cover_art(&self) -> Option<u64> {
        let mut found: Option<u64> = None;
        for row in &self.focused_rows {
            let Some(a) = self.albums.get(row.album) else {
                continue;
            };
            let id = a.art_id.or_else(|| {
                row.track
                    .and_then(|t| a.tracks.get(t))
                    .and_then(|t| t.art_id)
            });
            if let Some(id) = id {
                match found {
                    None => found = Some(id),
                    Some(prev) if prev != id => return None,
                    _ => {}
                }
            }
        }
        found
    }

    fn update_cover_for_selection(&mut self) {
        if let Some(id) = self.selected_cover_art() {
            if self.cover_art_id != Some(id) {
                self.request_cover(id);
            }
        }
    }

    fn refresh_metadata_values(&mut self) {
        let sig = self.focused_rows.clone();
        if sig == self.metadata_focus_sig {
            return;
        }
        let values: Vec<String> = self
            .metadata
            .iter()
            .map(|f| self.metadata_value(&f.name))
            .collect();
        for (field, value) in self.metadata.iter_mut().zip(values) {
            field.value = value;
        }
        self.metadata_focus_sig = sig;
        self.editing_metadata = None;
        self.edit_buffer.clear();
    }

    /// Source value for one row from Bandcamp data only (no overrides).
    fn source_value_for(&self, a: &AlbumRow, row: &RowRef, name: &str) -> String {
        let key = name.to_lowercase();
        match key.as_str() {
            "artist" => row
                .track
                .and_then(|t| a.tracks.get(t))
                .and_then(|t| t.artist.clone())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| a.artist.clone()),
            "album artist" => a.artist.clone(),
            // Comment is an independent audio-tag field (Stage 4C.1 S1):
            // Bandcamp album/track descriptions have NO Bandcamp source
            // value here and are never mapped into Comment. Descriptions
            // remain available in the existing description viewer. The
            // displayed Comment comes from an override or the resolved
            // local file's actual tag (see file_value_for).
            "comment" => String::new(),
            "album" => a.title.clone(),
            "title" => row
                .track
                .and_then(|t| a.tracks.get(t))
                .map(|t| t.title.clone())
                .unwrap_or_default(),
            "track" | "tracknumber" => row
                .track
                .and_then(|t| a.tracks.get(t))
                .map(|t| format_track_number(t.number, a.tracks.len()))
                .unwrap_or_default(),
            "date" => a.release_date.clone(),
            "year" => a
                .release_date
                .get(0..4)
                .filter(|y| y.chars().all(|c| c.is_ascii_digit()))
                .unwrap_or("")
                .to_string(),
            // Tracks precedence: override (handled in metadata_value) >
            // explicit downloaded-file tag total > derived real count.
            // Derived values are display-only and never auto-written.
            "tracks" | "totaltracks" => {
                if let Some(total) = self.file_track_total(a, row) {
                    total.to_string()
                } else {
                    a.tracks
                        .iter()
                        .filter(|t| !t.is_placeholder)
                        .count()
                        .to_string()
                }
            }
            _ => String::new(),
        }
    }

    fn track_key_for(a: &AlbumRow, row: &RowRef) -> String {
        row.track
            .and_then(|t| a.tracks.get(t))
            .map(|t| {
                t.title_link
                    .clone()
                    .unwrap_or_else(|| format!("#{}", t.number))
            })
            .unwrap_or_default()
    }

    /// Full override record for a row+field: track-scope first, then
    /// album-scope (`track_key=""`), mirroring pipeline precedence.
    fn override_record_for(
        &self,
        a: &AlbumRow,
        row: &RowRef,
        name: &str,
    ) -> Option<freecamp_core::ledger::OverrideRow> {
        let ledger = self.ledger.as_ref()?;
        let field = name.to_lowercase();
        let track_key = Self::track_key_for(a, row);
        if let Ok(Some(rec)) = ledger.get_override_record(&a.url, &track_key, &field) {
            return Some(rec);
        }
        if track_key.is_empty() {
            return None;
        }
        ledger
            .get_override_record(&a.url, "", &field)
            .ok()
            .flatten()
    }

    /// Conflict = recorded original differs from the current Bandcamp
    /// source value for this row+field.
    fn field_conflict(
        &self,
        a: &AlbumRow,
        row: &RowRef,
        name: &str,
    ) -> Option<(String, String, String)> {
        let rec = self.override_record_for(a, row, name)?;
        let current = self.source_value_for(a, row, name);
        if rec.original_value != current {
            Some((rec.original_value, current, rec.user_value))
        } else {
            None
        }
    }

    fn focused_conflict(&self, name: &str) -> Option<(String, String, String)> {
        for row in &self.focused_rows {
            if let Some(a) = self.albums.get(row.album) {
                if let Some(c) = self.field_conflict(a, row, name) {
                    return Some(c);
                }
            }
        }
        None
    }

    /// Keep mine (rebase original to current source) or Revert (delete
    /// override) for every conflicting focused row, independently.
    fn resolve_field_conflict(&mut self, name: &str, keep_mine: bool) {
        let Some(ledger) = self.ledger.clone() else {
            return;
        };
        for row in self.focused_rows.clone() {
            let Some(a) = self.albums.get(row.album) else {
                continue;
            };
            if self.is_placeholder_row(row) {
                continue;
            }
            let Some(rec) = self.override_record_for(a, &row, name) else {
                continue;
            };
            let current = self.source_value_for(a, &row, name);
            if rec.original_value == current {
                continue;
            }
            if keep_mine {
                let _ = ledger.set_override(
                    &a.url,
                    &rec.track_key,
                    &name.to_lowercase(),
                    &current,
                    &rec.user_value,
                );
            } else {
                let _ = ledger.delete_override(&a.url, &rec.track_key, &name.to_lowercase());
            }
        }
        self.metadata_focus_sig.clear();
    }

    /// Reliably identified downloaded file for a row, from ledger
    /// completed jobs only (never guessed from titles/filenames):
    /// per-track jobs whose destination still exists at recorded size.
    /// Album-ZIP jobs (destination consumed by unpacking) never match.
    fn resolved_downloaded_file(&self, a: &AlbumRow, row: &RowRef) -> Option<PathBuf> {
        self.resolved_downloaded_job(a, row).map(|(_, p)| p)
    }

    /// Ledger job behind `resolved_downloaded_file` (id + path), so a
    /// successful tag rewrite can refresh the recorded file size.
    fn resolved_downloaded_job(&self, a: &AlbumRow, row: &RowRef) -> Option<(i64, PathBuf)> {
        let ledger = self.ledger.as_ref()?;
        let track = row.track.and_then(|t| a.tracks.get(t))?;
        if track.is_placeholder {
            return None;
        }
        // Per-track jobs key on the track page URL; standalone tracks
        // key on the release URL itself. Album-ZIP jobs never match a
        // per-track file (their destination was consumed by unpacking).
        let track_url = track
            .title_link
            .as_deref()
            .and_then(|link| absolutize_link(&a.url, link));
        let wanted_key = track_url.unwrap_or_else(|| a.url.clone());
        let mut best: Option<(i64, i64, PathBuf)> = None;
        {
            for job in ledger.find_completed_for_source(&wanted_key).ok()? {
                if job.source_key != wanted_key {
                    continue;
                }
                let dest = &job.dest_final;
                if !dest.exists() {
                    continue;
                }
                if let Some(total) = job.total_size {
                    let len = std::fs::metadata(dest).map(|m| m.len()).unwrap_or(u64::MAX);
                    if len != total {
                        continue;
                    }
                }
                match &best {
                    None => best = Some((job.updated_at, job.id, dest.clone())),
                    Some((u, _, _)) if job.updated_at > *u => {
                        best = Some((job.updated_at, job.id, dest.clone()))
                    }
                    _ => {}
                }
            }
        }
        best.map(|(_, id, p)| (id, p))
    }

    /// Explicit total-tracks value from the row's downloaded file tags,
    /// cached per (release, track). `None` = no file / no explicit total.
    /// Tags of the reliably resolved downloaded file for a row, cached
    /// per (release, track) for the session. The cache is invalidated
    /// after every successful existing-file rewrite. `None` = no
    /// resolved file or unreadable tags. External changes to a file
    /// during the session are picked up on the next application start.
    fn file_tags_for(&self, a: &AlbumRow, row: &RowRef) -> Option<freecamp_core::tags::TagData> {
        let track_key = Self::track_key_for(a, row);
        let cache_key = (a.url.clone(), track_key.clone());
        if let Some(v) = self.file_tag_cache.borrow().get(&cache_key) {
            return v.clone();
        }
        let v = self
            .resolved_downloaded_file(a, row)
            .and_then(|p| freecamp_core::tags::read_tags(&p).ok());
        self.file_tag_cache
            .borrow_mut()
            .insert(cache_key, v.clone());
        v
    }

    fn file_track_total(&self, a: &AlbumRow, row: &RowRef) -> Option<u32> {
        self.file_tags_for(a, row).and_then(|d| d.track_total)
    }

    /// Non-empty local-file tag value for a field, if the row has a
    /// reliably resolved downloaded file. Missing/empty tags fall
    /// through to the Bandcamp source (see metadata_value precedence).
    fn file_value_for(&self, a: &AlbumRow, row: &RowRef, name: &str) -> Option<String> {
        let data = self.file_tags_for(a, row)?;
        let s = |v: &Option<String>| v.clone().filter(|x| !x.is_empty());
        match name.to_lowercase().as_str() {
            "artist" => s(&data.artist),
            "album artist" | "albumartist" => s(&data.album_artist),
            "album" => s(&data.album),
            "title" => s(&data.title),
            "subtitle" => s(&data.subtitle),
            "collection" => s(&data.collection),
            "date" => s(&data.date).or_else(|| data.year.map(|y| y.to_string())),
            "year" => data.year.map(|y| y.to_string()),
            "subdate" => s(&data.subdate),
            "genre" => s(&data.genre),
            "composer" => s(&data.composer),
            "performer" => s(&data.performer),
            "label" => s(&data.label),
            "catalog" | "catalogue" => s(&data.catalog),
            "comment" => s(&data.comment),
            "track" | "tracknumber" => data.track.map(|n| format_track_number(n, a.tracks.len())),
            "tracks" | "totaltracks" => data.track_total.map(|n| n.to_string()),
            "disc" | "discnumber" => data.disc.map(|n| n.to_string()),
            "discs" | "disctotal" => data.disc_total.map(|n| n.to_string()),
            _ => data
                .custom
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(name))
                .map(|(_, v)| v.clone())
                .filter(|v| !v.is_empty()),
        }
    }

    fn override_value(&self, a: &AlbumRow, row: &RowRef, name: &str) -> Option<String> {
        let ledger = self.ledger.as_ref()?;
        let field = name.to_lowercase();
        let track_key = Self::track_key_for(a, row);
        if let Ok(Some(v)) = ledger.get_override(&a.url, &track_key, &field) {
            return Some(v);
        }
        if track_key.is_empty() {
            return None;
        }
        ledger.get_override(&a.url, "", &field).ok().flatten()
    }

    /// Initial edit buffer for a field: the sentinel is display-only and
    /// never becomes editable text (Stage 4C §2).
    fn edit_buffer_for(&self, idx: usize) -> String {
        let v = &self.metadata[idx].value;
        if v == "<multiple values>" {
            String::new()
        } else {
            v.clone()
        }
    }

    /// Commit the current edit buffer (reached identically from Enter
    /// and from lost-focus in the editor branch). Returns true when an
    /// override was persisted. An empty buffer is NEVER a clear
    /// instruction (Stage 4C.2): it performs no change whatever the
    /// origin — sentinel multi-edit keeps every individual value, and
    /// single/equal-value edits keep the current value. Only the
    /// explicit Clear action (`clear_metadata_field`) may create an
    /// empty-value override.
    fn commit_metadata_edit(&mut self, idx: usize) -> bool {
        let committed = sanitize_text(&self.edit_buffer);
        let field_name = self.metadata[idx].name.clone();
        if committed.trim().is_empty() {
            self.editing_metadata = None;
            self.edit_buffer.clear();
            self.editing_from_sentinel = false;
            return false;
        }
        self.persist_metadata_override(&field_name, &committed);
        self.apply_override_to_existing_files(&field_name, &committed);
        if idx < self.metadata.len() {
            self.metadata[idx].value = committed;
        }
        self.editing_metadata = None;
        self.edit_buffer.clear();
        self.editing_from_sentinel = false;
        true
    }

    /// Explicit Clear action (distinct from an empty edit buffer):
    /// stores an empty override per focused row and clears the field
    /// in existing files through the atomic writer.
    fn clear_metadata_field(&mut self, field_name: &str) {
        self.persist_metadata_override(field_name, "");
        self.apply_override_to_existing_files(field_name, "");
        self.metadata_focus_sig.clear();
    }

    /// Apply one just-persisted override value to reliably identified
    /// existing downloaded files via the atomic writer. Overrides stay
    /// saved even when a file write fails; download state is untouched.
    fn apply_override_to_existing_files(&mut self, field_name: &str, new_value: &str) {
        for row in self.focused_rows.clone() {
            let Some(a) = self.albums.get(row.album) else {
                continue;
            };
            if self.is_placeholder_row(row) {
                continue;
            }
            let Some(path) = self.resolved_downloaded_file(a, &row) else {
                continue;
            };
            // Pending-replacement gate (Stage 4C §7): resolve first; a
            // recoverable state blocks editing this file (override stays
            // saved for retry; nothing is guessed or forced).
            match freecamp_core::tags::recover_replacement(&path) {
                Ok(_) => {}
                Err(e) => {
                    self.push_log(
                        LogLevel::Warn,
                        format!("replacement recovery pending for {}: {e}", path.display()),
                    );
                    continue;
                }
            }
            let Some((job_id, path)) = self.resolved_downloaded_job(a, &row) else {
                continue;
            };
            let mut data = freecamp_core::tags::TagData::default();
            if !freecamp_core::tags::apply_field_change(&mut data, field_name, new_value) {
                continue;
            }
            match freecamp_core::tags::write_tags_atomic(&path, &data) {
                Ok(_) => {
                    // Refresh the recorded size so later edits keep
                    // resolving this file, and drop cached file tags.
                    if let Some(ledger) = self.ledger.clone() {
                        if let Ok(meta) = std::fs::metadata(&path) {
                            let _ = ledger.set_total_size(job_id, meta.len());
                        }
                    }
                    self.file_tag_cache.borrow_mut().clear();
                }
                Err(e) => {
                    self.push_log(LogLevel::Warn, format!("tag edit {}: {e}", path.display()));
                }
            }
        }
    }

    /// Persist a confirmed metadata-value edit as field-level overrides
    /// (original Bandcamp value recorded for later conflict detection).
    /// Editing back to the source value removes the override.
    fn persist_metadata_override(&mut self, field_name: &str, new_value: &str) {
        // Sentinel protection (Stage 4B §9): the display-only
        // "<multiple values>" text must never be persisted as a value.
        if new_value.trim() == "<multiple values>" {
            self.push_log(
                LogLevel::Warn,
                "refusing to save display sentinel as a metadata value".to_string(),
            );
            return;
        }
        let Some(ledger) = self.ledger.clone() else {
            self.push_log(
                LogLevel::Warn,
                "metadata override not saved: ledger unavailable".to_string(),
            );
            return;
        };
        let field = field_name.to_lowercase();
        for row in self.focused_rows.clone() {
            let Some(a) = self.albums.get(row.album) else {
                continue;
            };
            let original = self.source_value_for(a, &row, field_name);
            let track_key = Self::track_key_for(a, &row);
            // Editing back to a non-empty source value removes the
            // override. An empty value reaching this function comes
            // only from the explicit Clear action (empty editor commits
            // are no-ops in commit_metadata_edit) and is stored as an
            // explicit-clear override even when the source is empty
            // (e.g. Comment since Stage 4C.1), so the clear also
            // applies at the next download.
            if new_value == original && !new_value.is_empty() {
                let _ = ledger.delete_override(&a.url, &track_key, &field);
            } else if let Err(e) =
                ledger.set_override(&a.url, &track_key, &field, &original, new_value)
            {
                self.push_log(LogLevel::Warn, format!("metadata override: {e}"));
            }
        }
    }

    fn metadata_value(&self, name: &str) -> String {
        if self.focused_rows.is_empty() {
            return String::new();
        }
        let mut values = Vec::new();
        for row in &self.focused_rows {
            let Some(a) = self.albums.get(row.album) else {
                continue;
            };
            // Display precedence (Stage 4C.1 S2): user override >
            // actual tag of the reliably resolved local file >
            // Bandcamp source value (which for Tracks may itself be the
            // explicit file total or the derived real-track count).
            // Conflict detection still compares overrides against the
            // Bandcamp source only (unchanged semantics).
            let value = self
                .override_value(a, row, name)
                .or_else(|| self.file_value_for(a, row, name))
                .unwrap_or_else(|| self.source_value_for(a, row, name));
            values.push(value);
        }
        if values.is_empty() {
            return String::new();
        }
        let first = values[0].clone();
        if values.iter().all(|v| *v == first) {
            first
        } else {
            "<multiple values>".to_string()
        }
    }

    fn reset_metadata_to_default(&mut self) {
        self.metadata = default_metadata();
        self.metadata_focus_sig.clear();
        self.editing_metadata = None;
        self.edit_buffer.clear();
        self.refresh_metadata_values();
    }
}

impl eframe::App for FreecampApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx();
        self.drain_events();
        if self.snapshot_dirty
            && self.last_snapshot_write.elapsed() > std::time::Duration::from_secs(1)
        {
            self.write_snapshot();
            self.snapshot_dirty = false;
            self.last_snapshot_write = std::time::Instant::now();
        }
        if self.downloading {
            let total_received: u64 = self.bytes_progress.values().map(|(r, _)| *r).sum();
            let now = std::time::Instant::now();
            let due = self
                .speed_samples
                .last()
                .map(|(t, _)| now.duration_since(*t) >= std::time::Duration::from_millis(250))
                .unwrap_or(true);
            if due {
                self.speed_samples.push((now, total_received));
            }
            let cutoff = now - std::time::Duration::from_millis(2500);
            self.speed_samples.retain(|(t, _)| *t >= cutoff);
            let raw = self.current_speed_bps();
            self.display_speed_bps = smooth_speed_bps(self.display_speed_bps, raw);
            ctx.request_repaint_after(std::time::Duration::from_millis(120));
        }
        if !self.downloading {
            self.display_speed_bps = smooth_speed_bps(self.display_speed_bps, 0.0);
        }
        self.update_window_state(ctx);

        // Theme + palette.
        let palette = self.settings.palette.clone();
        let dark = self.dark;
        let mut visuals = match self.settings.theme {
            freecamp_core::config::Theme::DarkGray => egui::Visuals::dark(),
            freecamp_core::config::Theme::LightGray => egui::Visuals::light(),
            freecamp_core::config::Theme::Neutral => egui::Visuals::dark(),
            _ if dark => egui::Visuals::dark(),
            _ => egui::Visuals::light(),
        };
        match self.settings.theme {
            freecamp_core::config::Theme::DarkGray => {
                visuals.panel_fill = Color32::from_rgb(43, 43, 43);
                visuals.window_fill = Color32::from_rgb(43, 43, 43);
                visuals.extreme_bg_color = Color32::from_rgb(30, 30, 30);
                visuals.widgets.inactive.bg_fill = Color32::from_rgb(68, 68, 68);
                visuals.widgets.inactive.fg_stroke.color = Color32::from_rgb(220, 220, 220);
            }
            freecamp_core::config::Theme::LightGray => {
                visuals.panel_fill = Color32::from_rgb(224, 224, 224);
                visuals.window_fill = Color32::from_rgb(224, 224, 224);
                visuals.extreme_bg_color = Color32::from_rgb(200, 200, 200);
                visuals.widgets.inactive.bg_fill = Color32::from_rgb(196, 196, 196);
                visuals.widgets.inactive.fg_stroke.color = Color32::from_rgb(30, 30, 30);
            }
            freecamp_core::config::Theme::Neutral => {
                visuals.panel_fill = Color32::from_rgb(128, 128, 128);
                visuals.window_fill = Color32::from_rgb(128, 128, 128);
                visuals.extreme_bg_color = Color32::from_rgb(110, 110, 110);
                visuals.widgets.inactive.bg_fill = Color32::from_rgb(150, 150, 150);
                visuals.widgets.inactive.fg_stroke.color = Color32::from_rgb(20, 20, 20);
            }
            _ => {
                // Restrained theme-aware scrollbar/button surfaces.
                visuals.widgets.inactive.bg_fill = if dark {
                    Color32::from_rgb(72, 72, 72)
                } else {
                    Color32::from_rgb(196, 196, 196)
                };
            }
        }
        if let Some(c) = palette.background {
            let c = theme_color(c);
            visuals.panel_fill = c;
            visuals.window_fill = c;
            visuals.extreme_bg_color = shade(c, if dark { 0.78 } else { 1.04 });
        }
        let surface = palette
            .surface
            .map(theme_color)
            .unwrap_or(visuals.widgets.inactive.bg_fill);
        visuals.widgets.inactive.bg_fill = surface;
        // Hover lightens slightly; pressed darkens slightly. Neither
        // changes widget geometry.
        visuals.widgets.hovered.bg_fill = shade(surface, if dark { 1.16 } else { 1.08 });
        visuals.widgets.active.bg_fill = shade(surface, if dark { 0.86 } else { 0.88 });
        if let Some(c) = palette.text {
            let c = theme_color(c);
            visuals.widgets.inactive.fg_stroke.color = c;
            visuals.widgets.hovered.fg_stroke.color = c;
            visuals.widgets.active.fg_stroke.color = c;
        }
        let border = visuals
            .widgets
            .noninteractive
            .fg_stroke
            .color
            .gamma_multiply(0.38);
        visuals.widgets.noninteractive.bg_stroke =
            egui::Stroke::new(1.0_f32, border.gamma_multiply(1.25));
        visuals.widgets.inactive.bg_stroke = egui::Stroke::new(1.0_f32, border);
        visuals.widgets.hovered.bg_stroke = egui::Stroke::new(1.0_f32, border.gamma_multiply(1.5));
        visuals.widgets.active.bg_stroke = egui::Stroke::new(1.0_f32, border.gamma_multiply(1.8));
        if let Some(c) = palette.accent {
            let c = theme_color(c);
            visuals.hyperlink_color = c;
            visuals.selection.bg_fill = c;
        }
        ctx.set_visuals(visuals);

        ctx.style_mut_of(ctx.theme(), |s| {
            s.spacing.item_spacing = egui::vec2(8.0, 6.0);
            s.spacing.button_padding = egui::vec2(9.0, 5.0);
            s.spacing.indent = 12.0;
            s.spacing.interact_size = egui::vec2(14.0, 14.0).max(s.spacing.interact_size);
            s.spacing.scroll = egui::style::ScrollStyle::solid();
            s.spacing.scroll.bar_width = 8.0;
            s.spacing.scroll.bar_inner_margin = 3.0;
            s.spacing.scroll.bar_outer_margin = 2.0;
            s.spacing.scroll.handle_min_length = 28.0;
            s.text_styles
                .insert(egui::TextStyle::Body, egui::FontId::proportional(14.0));
            s.text_styles
                .insert(egui::TextStyle::Button, egui::FontId::proportional(14.0));
            s.text_styles
                .insert(egui::TextStyle::Heading, egui::FontId::proportional(19.0));
            s.text_styles
                .insert(egui::TextStyle::Monospace, egui::FontId::monospace(13.5));
            s.text_styles
                .insert(egui::TextStyle::Small, egui::FontId::proportional(12.5));
            s.interaction.tooltip_delay = 0.5;
            s.interaction.selectable_labels = true;
        });

        let accent = palette
            .accent
            .map(theme_color)
            .unwrap_or(Color32::from_rgb(46, 160, 90));
        let danger = Color32::from_rgb(200, 60, 60);

        self.bottom_panel_ui(ui, accent, danger);
        self.main_workspace_ui(ui, accent);

        self.settings_ui(ui.ctx());
        self.about_ui(ui.ctx());
        self.add_field_window(ui.ctx());
        self.confirm_ui(ui.ctx());
        self.info_viewer_ui(ui.ctx());
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        // If the Settings dialog is mid-swap at exit, discard the draft:
        // only applied (active) settings may reach disk.
        if self.draft_swapped {
            if let Some(draft) = self.settings_draft.as_mut() {
                std::mem::swap(&mut self.settings, draft);
            }
            self.draft_swapped = false;
            self.settings_draft = None;
        }
        self.settings.window.link_ratio = self.link_ratio;

        // Acknowledged shutdown protocol:
        // 1) stop accepting new jobs, 2) worker pauses transfers (sidecars
        //    persisted) and checkpoints the ledger, 3) wait for the
        //    worker's ack AND thread termination, 4) save configuration,
        // 5) only then remove the crash snapshot.
        self.shutting_down = true;
        self.worker.send(Command::Shutdown);
        let acked = self.wait_for_shutdown_ack(std::time::Duration::from_secs(15));
        let stopped = acked && self.worker.wait_finished(std::time::Duration::from_secs(5));

        // Configuration is saved and the snapshot removed ONLY on a
        // confirmed stop (see `finish_shutdown`); otherwise both are
        // retained untouched for the next launch.
        self.finish_shutdown(stopped);
        self.worker.send(Command::Quit);
    }
}

impl FreecampApp {
    /// Final shutdown step, taken ONLY after the worker stop is
    /// confirmed (ack + thread termination): save configuration,
    /// then remove the crash snapshot. When unconfirmed, neither
    /// happens — snapshot, `.part` files and sidecars are retained
    /// untouched and the failure is recorded as a diagnostic.
    fn finish_shutdown(&mut self, stopped: bool) {
        if stopped {
            self.write_collection_view_state();
            self.save_config_to_disk();
            freecamp_core::session::remove_snapshot(&self.config_path);
        } else {
            let msg =
                "worker did not confirm shutdown; session snapshot retained, config not saved";
            self.push_log(LogLevel::Error, msg.to_string());
            eprintln!("Freecamp: {msg}");
        }
    }

    fn update_window_state(&mut self, ctx: &Context) {
        let viewport = ctx.input(|i| i.viewport().clone());
        // None = unknown: keep the stored value, never infer from geometry.
        let maximized = viewport.maximized.unwrap_or(self.settings.window.maximized);
        if maximized != self.settings.window.maximized {
            // In-memory only; persisted on normal exit (never per-frame).
            self.settings.window.maximized = maximized;
        }
        // Only an explicit non-maximized report may overwrite the
        // stored normal bounds; `None` at startup (before the first
        // viewport report) must not clobber them with maximized
        // geometry.
        if should_update_normal_bounds(viewport.maximized) {
            if let Some(rect) = viewport.outer_rect {
                self.settings.window.x = rect.min.x;
                self.settings.window.y = rect.min.y;
                self.settings.window.width = rect.width();
                self.settings.window.height = rect.height();
            }
        }
        if !self.position_checked {
            if let Some(monitor) = viewport.monitor_size {
                let (x, y) = clamp_window_position(
                    [self.settings.window.x, self.settings.window.y],
                    [self.settings.window.width, self.settings.window.height],
                    [monitor.x, monitor.y],
                );
                if (x - self.settings.window.x).abs() > 0.5
                    || (y - self.settings.window.y).abs() > 0.5
                {
                    ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(egui::pos2(x, y)));
                }
                self.position_checked = true;
            }
        }
    }

    fn current_speed_bps(&self) -> f64 {
        let (Some(first), Some(last)) = (self.speed_samples.first(), self.speed_samples.last())
        else {
            return 0.0;
        };
        let dt = last.0.duration_since(first.0).as_secs_f64();
        if dt < 0.2 || last.1 <= first.1 {
            return 0.0;
        }
        (last.1 - first.1) as f64 / dt
    }

    fn download_status_text(&self) -> String {
        if self.downloading || self.dl_files_total > 0 {
            format!(
                "Albums {}/{} · tracks {}/{} · failed {}",
                self.dl_albums_done,
                self.dl_albums_total,
                self.dl_files_done,
                self.dl_files_total,
                self.dl_failed
            )
        } else {
            "Idle".to_string()
        }
    }

    fn bottom_panel_ui(&mut self, ui: &mut egui::Ui, accent: Color32, danger: Color32) {
        let default_path = default_download_dir();
        let default_pattern = freecamp_core::config::Settings::default().pattern;
        let mut pattern_rect: Option<Rect> = None;
        let mut pattern_hovered = false;
        let mut pattern_dragged = false;
        egui::Panel::bottom("bottom")
            .frame(
                egui::Frame::default()
                    .fill(ui.visuals().panel_fill)
                    .inner_margin(egui::Margin::symmetric(16, 8)),
            )
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    let total_w = ui.available_width();
                    let left_w = (total_w * 0.44).clamp(300.0, 620.0);
                    ui.vertical(|ui| {
                        ui.set_width(left_w);
                        ui.horizontal(|ui| {
                            ui.label(self.translator.t("label.path"));
                            let width = (left_w - 150.0).max(120.0);
                            let path_response = ui.add(
                                egui::TextEdit::singleline(&mut self.edit_settings().download_path)
                                    .desired_width(width),
                            );
                            text_context_menu_with_default(
                                ui,
                                &path_response,
                                &mut self.edit_settings().download_path,
                                Some(&default_path),
                            );
                            if ui.button("Browse").clicked() {
                                if let Some(p) = rfd::FileDialog::new().pick_folder() {
                                    self.edit_settings().download_path = p.display().to_string();
                                }
                            }
                        });
                        ui.horizontal(|ui| {
                            ui.label(self.translator.t("label.pattern"));
                            let width = (left_w - 72.0).max(120.0);
                            let pattern_response = ui.add(
                                egui::TextEdit::singleline(&mut self.edit_settings().pattern)
                                    .desired_width(width),
                            );
                            text_context_menu_with_default(
                                ui,
                                &pattern_response,
                                &mut self.edit_settings().pattern,
                                Some(&default_pattern),
                            );
                            pattern_rect = Some(pattern_response.rect);
                            pattern_hovered = pattern_response.hovered();
                            pattern_dragged = pattern_response.dragged();
                        });
                    });
                    ui.add_space(12.0);
                    Self::speed_ring_ui(ui, self.display_speed_bps, accent);
                    ui.add_space(10.0);
                    ui.vertical(|ui| {
                        ui.add_space(6.0);
                        ui.label(self.download_status_text());
                        ui.label(
                            RichText::new(format_speed(self.display_speed_bps))
                                .weak()
                                .size(12.0),
                        );
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.button(self.translator.t("button.about")).clicked() {
                            self.show_about = true;
                        }
                        if ui.button(self.translator.t("button.settings")).clicked() {
                            self.show_settings = true;
                        }
                        if self.downloading {
                            let (label, fill) = if self.paused {
                                (self.translator.t("button.resume"), accent)
                            } else {
                                (self.translator.t("button.pause"), danger)
                            };
                            if ui
                                .add(egui::Button::new(RichText::new(label).strong()).fill(fill))
                                .clicked()
                            {
                                if self.paused {
                                    self.worker.send(Command::Resume);
                                    self.paused = false;
                                    self.push_log(LogLevel::Info, "resumed");
                                } else {
                                    self.worker.send(Command::Pause);
                                    self.paused = true;
                                    self.push_log(LogLevel::Warn, "paused");
                                }
                            }
                        } else if ui
                            .add(
                                egui::Button::new(
                                    RichText::new(self.translator.t("button.download")).strong(),
                                )
                                .fill(accent),
                            )
                            .clicked()
                        {
                            match self.view {
                                CatalogueView::FreeList => self.start_download(),
                                CatalogueView::Collection => self.start_collection_download(),
                            }
                        }
                    });
                });
            });
        let ctx = ui.ctx().clone();
        // Pattern help popup (redesign §5.2): stays open while the field
        // is hovered/dragged or the pointer is inside the popup itself
        // (scrolling wheel / scrollbar drag never dismisses it).
        let pointer_pos = ctx.input(|i| i.pointer.hover_pos());
        let pointer_in_tip = self
            .pattern_tip_rect
            .is_some_and(|r| pointer_pos.is_some_and(|p| r.contains(p)));
        if pattern_tip_should_show(pattern_hovered, pattern_dragged, pointer_in_tip) {
            if let Some(rect) = pattern_rect {
                let tip_y = (rect.top() - 458.0).max(8.0);
                let resp = egui::Area::new(egui::Id::unique("pattern_help_area"))
                    .order(egui::Order::Foreground)
                    .fixed_pos(egui::pos2(rect.left(), tip_y))
                    .show(&ctx, |ui| {
                        egui::Frame::popup(ui.style()).show(ui, |ui| {
                            pattern_help_ui(ui);
                        })
                    });
                self.pattern_tip_rect = Some(resp.response.rect);
            }
        } else {
            self.pattern_tip_rect = None;
        }
    }

    /// Circular download-speed indicator: arc fraction is relative to
    /// 8 MiB/s (clamped); the numeric value in the centre is the real,
    /// smoothed speed. Idle shows an explicit zero.
    fn speed_ring_ui(ui: &mut egui::Ui, bps: f64, accent: Color32) {
        let size = 56.0;
        let (rect, _) = ui.allocate_exact_size(egui::vec2(size, size), Sense::hover());
        let center = rect.center();
        let r = size / 2.0 - 4.0;
        let painter = ui.painter();
        let track = ui.visuals().weak_text_color().gamma_multiply(0.35);
        painter.circle_stroke(center, r, egui::Stroke::new(5.0_f32, track));
        let frac = if bps > 0.5 {
            (bps / (8.0 * 1024.0 * 1024.0)).clamp(0.03, 1.0)
        } else {
            0.0
        };
        if frac > 0.0 {
            let steps = 48usize;
            let mut pts = Vec::with_capacity(steps + 1);
            for i in 0..=steps {
                let a = -std::f32::consts::PI / 2.0
                    + (std::f32::consts::TAU * frac as f32) * (i as f32 / steps as f32);
                pts.push(center + egui::vec2(a.cos() * r, a.sin() * r));
            }
            painter.add(egui::Shape::line(pts, egui::Stroke::new(5.0_f32, accent)));
        }
        let (value, unit) = format_speed_parts(bps);
        painter.text(
            center + egui::vec2(0.0, -6.0),
            egui::Align2::CENTER_CENTER,
            value,
            egui::FontId::proportional(13.0),
            ui.visuals().strong_text_color(),
        );
        painter.text(
            center + egui::vec2(0.0, 8.0),
            egui::Align2::CENTER_CENTER,
            unit,
            egui::FontId::proportional(8.5),
            ui.visuals().weak_text_color(),
        );
    }

    fn main_workspace_ui(&mut self, ui: &mut egui::Ui, accent: Color32) {
        {
            let rect = ui.available_rect_before_wrap();
            if rect.width().max(rect.height()) < 1.0 {
                return;
            }
            // Outer window margin (redesign §2.1): at least 25 logical
            // px at standard widths, tighter on small windows.
            let pad = outer_pad(rect.width());
            let rect = Rect::from_min_max(
                egui::pos2(rect.left() + pad, rect.top() + pad),
                egui::pos2(rect.right() - pad, rect.bottom() - 8.0),
            );
            let total_w = rect.width();
            let total_h = rect.height();
            let avail_w = (total_w - 2.0 * SPLITTER).max(1.0);
            let left_min = 240.0;
            let center_min = 430.0;
            let right_min = self.right_panel_min_width();

            let mut left_w = (total_w * self.settings.window.left_ratio)
                .clamp(left_min, (avail_w - center_min - right_min).max(left_min));
            let mut right_w = (total_w * self.settings.window.right_ratio)
                .clamp(right_min, (avail_w - center_min - left_w).max(right_min));

            // Splitter hit rectangles are based on the current layout. Both
            // splitters follow the pointer directly, so there is no accumulated
            // drag error or direction inversion.
            let s1 = Rect::from_min_size(
                egui::pos2(rect.left() + left_w, rect.top()),
                egui::vec2(SPLITTER, total_h),
            );
            let s2 = Rect::from_min_size(
                egui::pos2(rect.left() + avail_w - right_w, rect.top()),
                egui::vec2(SPLITTER, total_h),
            );
            let r1 = splitter_interaction(ui, "main_left_split", s1, true);
            let r2 = splitter_interaction(ui, "main_right_split", s2, true);
            if r1.double_clicked() {
                self.settings.window.left_ratio = 0.25;
            } else if r1.dragged() {
                if let Some(p) = ui.input(|i| i.pointer.interact_pos()) {
                    let new = (p.x - rect.left()).clamp(left_min, avail_w - center_min - right_w);
                    self.settings.window.left_ratio = (new / total_w).clamp(0.05, 0.85);
                }
            }
            if r2.double_clicked() {
                self.settings.window.right_ratio = 0.30;
            } else if r2.dragged() {
                if let Some(p) = ui.input(|i| i.pointer.interact_pos()) {
                    let new = (rect.right() - p.x).clamp(right_min, avail_w - center_min - left_w);
                    self.settings.window.right_ratio = (new / total_w).clamp(0.05, 0.85);
                }
            }

            // Recompute from the possibly updated ratios so panes and splitter
            // lines move together in the same frame.
            left_w = (total_w * self.settings.window.left_ratio)
                .clamp(left_min, (avail_w - center_min - right_min).max(left_min));
            right_w = (total_w * self.settings.window.right_ratio)
                .clamp(right_min, (avail_w - center_min - left_w).max(right_min));
            let center_w = (avail_w - left_w - right_w).max(1.0);
            let s1 = Rect::from_min_size(
                egui::pos2(rect.left() + left_w, rect.top()),
                egui::vec2(SPLITTER, total_h),
            );
            let s2 = Rect::from_min_size(
                egui::pos2(s1.right() + center_w, rect.top()),
                egui::vec2(SPLITTER, total_h),
            );
            let left_rect = Rect::from_min_size(rect.min, egui::vec2(left_w, total_h));
            let center_rect = Rect::from_min_size(
                egui::pos2(s1.right(), rect.top()),
                egui::vec2(center_w, total_h),
            );
            let right_rect = Rect::from_min_size(
                egui::pos2(s2.right(), rect.top()),
                egui::vec2(right_w, total_h),
            );

            ui.scope_builder(
                egui::UiBuilder::new()
                    .id_salt("left_pane")
                    .max_rect(left_rect),
                |ui| {
                    ui.set_clip_rect(left_rect.intersect(ui.clip_rect()));
                    ui.set_min_size(left_rect.size());
                    self.left_panel_ui(ui, left_rect);
                },
            );
            ui.scope_builder(
                egui::UiBuilder::new()
                    .id_salt("center_pane")
                    .max_rect(center_rect),
                |ui| {
                    ui.set_clip_rect(center_rect.intersect(ui.clip_rect()));
                    ui.set_min_size(center_rect.size());
                    self.center_top_bar_ui(ui);
                    match self.view {
                        CatalogueView::FreeList => self.release_list_ui(ui, center_rect, accent),
                        CatalogueView::Collection => {
                            self.collection_list_ui(ui, center_rect, accent)
                        }
                    }
                },
            );
            // Keep the cover consistent with the selection made in the list
            // before the right pane is painted in this frame.
            self.update_cover_for_selection();
            ui.scope_builder(
                egui::UiBuilder::new()
                    .id_salt("right_pane")
                    .max_rect(right_rect),
                |ui| {
                    ui.set_clip_rect(right_rect.intersect(ui.clip_rect()));
                    ui.set_min_size(right_rect.size());
                    self.right_panel_ui(ui);
                },
            );

            paint_v_splitter(ui, s1, r1.hovered() || r1.dragged());
            paint_v_splitter(ui, s2, r2.hovered() || r2.dragged());
        }
    }

    fn right_panel_min_width(&self) -> f32 {
        ((self.settings.cover_size as f32) + 34.0).max(280.0)
    }

    fn left_panel_ui(&mut self, ui: &mut egui::Ui, rect: Rect) {
        let rect = rect.shrink(PANEL_PAD);
        let avail_h = rect.height();
        let min_link = 108.0;
        let min_log = 78.0;
        let mut link_h = (avail_h * self.link_ratio)
            .clamp(min_link, (avail_h - min_log - SPLITTER).max(min_link));
        let mut split_rect = Rect::from_min_size(
            egui::pos2(rect.left(), rect.top() + link_h),
            egui::vec2(rect.width(), SPLITTER),
        );
        let split_resp = splitter_interaction(ui, "left_split", split_rect, false);
        if split_resp.double_clicked() {
            self.link_ratio = 0.25;
        } else if split_resp.dragged() {
            if let Some(p) = ui.input(|i| i.pointer.interact_pos()) {
                let new = (p.y - rect.top())
                    .clamp(min_link, (avail_h - min_log - SPLITTER).max(min_link));
                self.link_ratio = (new / avail_h.max(1.0)).clamp(0.08, 0.92);
            }
        }
        link_h = (avail_h * self.link_ratio)
            .clamp(min_link, (avail_h - min_log - SPLITTER).max(min_link));
        split_rect = Rect::from_min_size(
            egui::pos2(rect.left(), rect.top() + link_h),
            egui::vec2(rect.width(), SPLITTER),
        );
        let input_h = link_h.max(48.0);

        // Link editor: fixed height, no wrapping, own scroll state.
        let input_rect =
            Rect::from_min_size(rect.min, egui::vec2(rect.width(), input_h.min(link_h)));
        ui.scope_builder(
            egui::UiBuilder::new()
                .id_salt("link_input_area")
                .max_rect(input_rect),
            |ui| {
                ui.set_clip_rect(input_rect.intersect(ui.clip_rect()));
                ui.set_min_size(input_rect.size());
                egui::ScrollArea::both()
                    .id_salt("links_scroll")
                    .max_width(input_rect.width())
                    .max_height(input_rect.height())
                    .auto_shrink([false, false])
                    .scroll_bar_visibility(ScrollBarVisibility::VisibleWhenNeeded)
                    .scroll_source(egui::scroll_area::ScrollSource {
                        scroll_bar: true,
                        drag: egui::scroll_area::DragScroll::Never,
                        mouse_wheel: true,
                    })
                    .show(ui, |ui| {
                        let width = ui.available_width().max(80.0);
                        let mut layouter =
                            |ui: &egui::Ui, text: &dyn egui::TextBuffer, _wrap: f32| {
                                let job = egui::text::LayoutJob::simple(
                                    text.as_str().to_owned(),
                                    egui::FontId::monospace(13.0),
                                    ui.visuals().text_color(),
                                    f32::INFINITY,
                                );
                                ui.fonts_mut(|f| f.layout_job(job))
                            };
                        let response = ui.add(
                            egui::TextEdit::multiline(&mut self.link_input)
                                .id_salt("links_input")
                                .desired_rows(5)
                                .desired_width(width)
                                .clip_text(false)
                                .layouter(&mut layouter)
                                .hint_text("https://artist.bandcamp.com/album/..."),
                        );
                        text_context_menu(ui, &response, &mut self.link_input);
                    });
            },
        );

        // Full frame around the link editor (redesign §2.2).
        ui.painter().rect_stroke(
            input_rect.shrink(0.5),
            6.0,
            egui::Stroke::new(1.0_f32, ui.visuals().widgets.noninteractive.bg_stroke.color),
            egui::StrokeKind::Middle,
        );

        // Log.
        let log_rect = Rect::from_min_max(
            egui::pos2(rect.left(), split_rect.bottom()),
            egui::pos2(rect.right(), rect.bottom()),
        );
        ui.painter()
            .rect_filled(log_rect, 0.0, ui.visuals().extreme_bg_color);
        let inner = log_rect.shrink(4.0);
        let messages = self.log.clone();
        let mut autoscroll = self.log_autoscroll;
        let mut clear_log = false;
        ui.scope_builder(
            egui::UiBuilder::new()
                .id_salt("log_area_scope")
                .max_rect(inner),
            |ui| {
                ui.set_clip_rect(inner.intersect(ui.clip_rect()));
                ui.set_min_size(inner.size());
                ui.spacing_mut().item_spacing.y = 2.0;
                let log_background =
                    ui.interact(inner, egui::Id::unique("log_context_area"), Sense::click());
                log_background.context_menu(|ui| {
                    ui.checkbox(&mut autoscroll, "Auto-scroll");
                    if ui.button("Clear").clicked() {
                        clear_log = true;
                        ui.close();
                    }
                });
                egui::ScrollArea::vertical()
                    .id_salt("log_scroll")
                    .auto_shrink([false, false])
                    .scroll_bar_visibility(ScrollBarVisibility::VisibleWhenNeeded)
                    .scroll_source(egui::scroll_area::ScrollSource {
                        scroll_bar: true,
                        drag: egui::scroll_area::DragScroll::Never,
                        mouse_wheel: true,
                    })
                    .stick_to_bottom(autoscroll)
                    .show(ui, |ui| {
                        for (lvl, msg) in &messages {
                            let color = log_color(*lvl, ui.visuals());
                            let mut job = egui::text::LayoutJob::simple(
                                msg.clone(),
                                egui::FontId::monospace(11.0),
                                color,
                                f32::INFINITY,
                            );
                            job.wrap.break_anywhere = true;
                            job.justify = false;
                            let response = ui.add(
                                egui::Label::new(job)
                                    .wrap()
                                    .selectable(true)
                                    .sense(Sense::click()),
                            );
                            response.context_menu(|ui| {
                                ui.checkbox(&mut autoscroll, "Auto-scroll");
                                if ui.button("Clear").clicked() {
                                    clear_log = true;
                                    ui.close();
                                }
                            });
                        }
                    });
            },
        );
        self.log_autoscroll = autoscroll;
        if clear_log {
            self.log.clear();
        }
        // Full frame around the log, including its bottom edge.
        ui.painter().rect_stroke(
            log_rect.shrink(0.5),
            6.0,
            egui::Stroke::new(1.0_f32, ui.visuals().widgets.noninteractive.bg_stroke.color),
            egui::StrokeKind::Middle,
        );
        paint_h_splitter(ui, split_rect, split_resp.hovered() || split_resp.dragged());
    }

    /// Centre-pane top bar (redesign §4.2): Fetch Links on the left,
    /// Queue/Collection tabs on the right. One shared bar for both
    /// catalogues; per-table filters live above their own tables.
    fn center_top_bar_ui(&mut self, ui: &mut egui::Ui) {
        let mut fetch = false;
        let mut switch: Option<CatalogueView> = None;
        let mut clear_queue = false;
        let frame = egui::Frame::default()
            .fill(ui.visuals().faint_bg_color)
            .stroke(ui.visuals().widgets.noninteractive.bg_stroke)
            .corner_radius(egui::CornerRadius::same(6))
            .inner_margin(egui::Margin::symmetric(PANEL_PAD as i8, 6));
        frame.show(ui, |ui| {
            ui.horizontal(|ui| {
                fetch = ui
                    .add_enabled(
                        !self.downloading,
                        egui::Button::new(self.translator.t("button.fetch_links")),
                    )
                    .clicked();
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let coll_fill = if self.view == CatalogueView::Collection {
                        ui.visuals().selection.bg_fill.gamma_multiply(0.45)
                    } else {
                        Color32::TRANSPARENT
                    };
                    if ui
                        .add(egui::Button::new(self.translator.t("tab.collection")).fill(coll_fill))
                        .clicked()
                    {
                        switch = Some(CatalogueView::Collection);
                    }
                    let queue_fill = if self.view == CatalogueView::FreeList {
                        ui.visuals().selection.bg_fill.gamma_multiply(0.45)
                    } else {
                        Color32::TRANSPARENT
                    };
                    let queue_label = self
                        .translator
                        .t("tab.queue")
                        .replace("{}", &self.albums.len().to_string());
                    let qresp = ui.add(egui::Button::new(queue_label).fill(queue_fill));
                    if qresp.clicked() {
                        switch = Some(CatalogueView::FreeList);
                    }
                    qresp.context_menu(|ui| {
                        if ui.button("Clear list").clicked() {
                            clear_queue = true;
                            ui.close();
                        }
                    });
                });
            });
        });
        ui.add_space(6.0);
        if fetch {
            self.do_fetch();
        }
        if clear_queue {
            self.request_clear_free_list();
        }
        if let Some(v) = switch {
            if self.view != v {
                self.view = v;
                self.snapshot_dirty = true;
            }
        }
    }

    fn collection_list_ui(&mut self, ui: &mut egui::Ui, rect: Rect, _accent: Color32) {
        ui.set_clip_rect(rect.intersect(ui.clip_rect()));
        let indices = self.collection_indices();
        let mut retry = false;
        ui.horizontal(|ui| {
            ui.label("Filter:");
            let filter_resp = ui
                .add(egui::TextEdit::singleline(&mut self.collection_filter).desired_width(180.0));
            if filter_resp.changed() {
                self.snapshot_dirty = true;
            }
            if (self.collection_incomplete || self.collection.is_empty())
                && !self.identity_input.trim().is_empty()
            {
                retry = ui
                    .add_enabled(
                        !self.collection_fetch_in_flight && !self.downloading,
                        egui::Button::new("Retry"),
                    )
                    .clicked();
            }
            if self.collection_fetch_in_flight {
                ui.label("Updating collection…");
            }
        });
        if retry {
            self.maybe_auto_fetch_collection();
        }
        if self.collection_incomplete {
            ui.label(
                RichText::new(
                    "Incomplete collection — enumeration did not finish. Retry to complete it.",
                )
                .weak()
                .size(12.5),
            );
        }
        ui.add_space(4.0);
        if self.collection.is_empty() {
            if self.collection_incomplete {
                framed_empty_state(
                    ui,
                    "Collection is incomplete",
                    "Enumeration was interrupted before completion. Use Retry above to finish it.",
                );
            } else if self.identity_input.trim().is_empty() {
                framed_empty_state(
                    ui,
                    "Collection",
                    "Sign in with Bandcamp in Settings → Configuration; the collection then refreshes automatically.",
                );
            } else {
                framed_empty_state(
                    ui,
                    "Collection",
                    "No purchased items yet. The collection refreshes automatically after sign-in; use Retry to fetch now.",
                );
            }
            return;
        }
        if indices.is_empty() {
            framed_empty_state(ui, "Collection", "No collection items match the filter.");
            return;
        }
        // Same shared table component as Queue (redesign §4.3): same
        // column widths, header checkbox, header sorting and column
        // dividers. Metadata the collection never exposed (Year,
        // Sample Rate, Bit Depth, Download Format) shows an explicit
        // placeholder; Duration is summed from the persisted tracklist.
        let pane_w = (ui.available_width() - 16.0).max(120.0);
        let content_w = pane_w.max(MIN_CONTENT_W);
        let columns = self.columns_for(content_w);
        let header_state = {
            let all = indices.iter().all(|&i| self.collection[i].selected);
            let any = indices.iter().any(|&i| self.collection[i].selected);
            if all {
                TriState::Checked
            } else if any {
                TriState::Partial
            } else {
                TriState::Unchecked
            }
        };
        let header_active = match self.collection_sort {
            CollectionSort::Bandcamp => None,
            CollectionSort::TitleAsc => Some((TableCol::Album, true)),
            CollectionSort::TitleDesc => Some((TableCol::Album, false)),
            CollectionSort::ArtistAsc => Some((TableCol::Artist, true)),
            CollectionSort::ArtistDesc => Some((TableCol::Artist, false)),
            CollectionSort::DurationAsc => Some((TableCol::Duration, true)),
            CollectionSort::DurationDesc => Some((TableCol::Duration, false)),
        };
        let header_sortable: &[TableCol] = &[TableCol::Artist, TableCol::Album, TableCol::Duration];
        let mut header_toggle_all = false;
        let mut header_sort_click: Option<TableCol> = None;
        let mut header_autosize: Option<TableCol> = None;
        let pending_coll = self.pending_scroll_collection.take();
        let mut cap_coll_y = self.scroll_collection_y;
        let divider = ui.visuals().weak_text_color().gamma_multiply(0.45);
        let weak = ui.visuals().weak_text_color();
        let h_area = egui::ScrollArea::horizontal()
            .id_salt("collection_hscroll")
            .auto_shrink([false, false])
            .scroll_bar_visibility(ScrollBarVisibility::VisibleWhenNeeded);
        h_area.show(ui, |ui| {
            ui.set_min_width(content_w);
            let (toggle_all, sort_click, autosize_click) = Self::table_header_ui(
                ui,
                columns,
                &mut self.settings.window,
                header_state,
                !self.downloading,
                header_active,
                header_sortable,
            );
            if toggle_all {
                header_toggle_all = true;
            }
            if let Some(c) = sort_click {
                header_sort_click = Some(c);
            }
            if let Some(c) = autosize_click {
                header_autosize = Some(c);
            }
            let mut v_area = egui::ScrollArea::vertical()
                .id_salt("collection_scroll")
                .auto_shrink([false, false])
                .scroll_bar_visibility(ScrollBarVisibility::VisibleWhenNeeded)
                .scroll_source(egui::scroll_area::ScrollSource {
                    scroll_bar: true,
                    drag: egui::scroll_area::DragScroll::Never,
                    mouse_wheel: true,
                });
            if let Some(y) = pending_coll {
                v_area = v_area.vertical_scroll_offset(y);
            }
            v_area.show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                let content_top = ui.cursor().min.y;
                let clip = ui.clip_rect();
                let offset = (clip.min.y - content_top).max(0.0);
                cap_coll_y = offset;
                let total = indices.len();
                let (start, end) =
                    visible_range_uniform(total, COLLECTION_ROW_H, offset, clip.height());
                let top_h = start as f32 * COLLECTION_ROW_H;
                if top_h > 0.0 {
                    ui.allocate_space(egui::vec2(1.0, top_h));
                }
                let mut toggled_any = false;
                for &idx in &indices[start..end] {
                    let c = &mut self.collection[idx];
                    let mut toggled = false;
                    ui.allocate_ui_with_layout(
                        egui::vec2(ui.available_width(), COLLECTION_ROW_H),
                        Layout::left_to_right(Align::Center),
                        |ui| {
                            ui.spacing_mut().item_spacing.y = 0.0;
                            ui.spacing_mut().item_spacing.x = 0.0;
                            ui.allocate_ui_with_layout(
                                egui::vec2(CHECK_W, COLLECTION_ROW_H),
                                Layout::left_to_right(Align::Center),
                                |ui| {
                                    ui.add_space(3.0);
                                    if ui.checkbox(&mut c.selected, "").changed() {
                                        toggled = true;
                                    }
                                },
                            );
                            clickable_table_cell_colored(
                                ui,
                                columns.year,
                                COLLECTION_ROW_H,
                                "—",
                                false,
                                false,
                                weak,
                            );
                            data_gap(ui, COLLECTION_ROW_H, divider);
                            let artist = c.artist.as_deref().unwrap_or("—");
                            clickable_table_cell(
                                ui,
                                columns.artist,
                                COLLECTION_ROW_H,
                                artist,
                                false,
                                false,
                            );
                            data_gap(ui, COLLECTION_ROW_H, divider);
                            let is_album = c.item_type == "album";
                            if is_album {
                                clickable_table_cell(
                                    ui,
                                    columns.album,
                                    COLLECTION_ROW_H,
                                    &c.title,
                                    true,
                                    false,
                                );
                            } else {
                                clickable_table_cell_colored(
                                    ui,
                                    columns.album,
                                    COLLECTION_ROW_H,
                                    "—",
                                    false,
                                    false,
                                    weak,
                                );
                            }
                            data_gap(ui, COLLECTION_ROW_H, divider);
                            let title_text = if is_album {
                                if c.tracks.is_empty() {
                                    "—".to_string()
                                } else {
                                    format!("{} tracks", c.tracks.len())
                                }
                            } else {
                                c.title.clone()
                            };
                            clickable_table_cell(
                                ui,
                                columns.title,
                                COLLECTION_ROW_H,
                                &title_text,
                                false,
                                false,
                            );
                            data_gap(ui, COLLECTION_ROW_H, divider);
                            let dur = collection_item_duration(c);
                            if dur > 0.0 {
                                clickable_table_cell(
                                    ui,
                                    columns.duration,
                                    COLLECTION_ROW_H,
                                    &format_duration(dur),
                                    false,
                                    false,
                                );
                            } else {
                                clickable_table_cell_colored(
                                    ui,
                                    columns.duration,
                                    COLLECTION_ROW_H,
                                    "—",
                                    false,
                                    false,
                                    weak,
                                );
                            }
                            data_gap(ui, COLLECTION_ROW_H, divider);
                            clickable_table_cell_colored(
                                ui,
                                columns.audio,
                                COLLECTION_ROW_H,
                                "—",
                                false,
                                false,
                                weak,
                            );
                            data_gap(ui, COLLECTION_ROW_H, divider);
                            clickable_table_cell_colored(
                                ui,
                                columns.format,
                                COLLECTION_ROW_H,
                                "—",
                                false,
                                false,
                                weak,
                            );
                        },
                    );
                    if toggled {
                        toggled_any = true;
                    }
                }
                let bottom_h = (total - end) as f32 * COLLECTION_ROW_H;
                if bottom_h > 0.0 {
                    ui.allocate_space(egui::vec2(1.0, bottom_h));
                }
                if toggled_any {
                    self.snapshot_dirty = true;
                }
            });
        });
        if (cap_coll_y - self.scroll_collection_y).abs() > 0.5 {
            self.scroll_collection_y = cap_coll_y;
            self.snapshot_dirty = true;
        }
        if header_toggle_all {
            let target = header_state != TriState::Checked;
            for &i in &indices {
                self.collection[i].selected = target;
            }
            self.snapshot_dirty = true;
        }
        if let Some(col) = header_autosize {
            self.apply_collection_column_autosize(ui, col);
        }
        if let Some(col) = header_sort_click {
            self.collection_sort = match col {
                TableCol::Artist => {
                    if self.collection_sort == CollectionSort::ArtistAsc {
                        CollectionSort::ArtistDesc
                    } else {
                        CollectionSort::ArtistAsc
                    }
                }
                TableCol::Album => {
                    if self.collection_sort == CollectionSort::TitleAsc {
                        CollectionSort::TitleDesc
                    } else {
                        CollectionSort::TitleAsc
                    }
                }
                TableCol::Duration => {
                    if self.collection_sort == CollectionSort::DurationAsc {
                        CollectionSort::DurationDesc
                    } else {
                        CollectionSort::DurationAsc
                    }
                }
                _ => self.collection_sort,
            };
            self.snapshot_dirty = true;
        }
    }

    fn release_list_ui(&mut self, ui: &mut egui::Ui, rect: Rect, accent: Color32) {
        ui.set_clip_rect(rect.intersect(ui.clip_rect()));
        self.queue_filter_row_ui(ui);
        let pane_w = (ui.available_width() - 16.0).max(120.0);
        let content_w = pane_w.max(MIN_CONTENT_W);
        let columns = self.columns_for(content_w);
        self.ensure_row_cache();
        let mut actions = ReleaseActions::default();
        let pending_free = self.pending_scroll_free.take();
        let mut cap_free_x = self.scroll_free_x;
        let mut cap_free_y = self.scroll_free_y;
        let header_state = self.queue_select_all_state();
        let mut header_toggle_all = false;
        let mut header_sort_click: Option<SortCol> = None;
        let mut header_autosize: Option<TableCol> = None;
        {
            let header_enabled = !self.downloading;
            let header_active = Some((TableCol::from_sort_col(self.sort_col), self.sort_asc));
            let header_sortable: &[TableCol] = &[
                TableCol::Year,
                TableCol::Artist,
                TableCol::Album,
                TableCol::Duration,
            ];
            let queue_empty_message = if self.albums.is_empty() {
                "Queue is empty. Paste Bandcamp links on the left and choose Fetch Links."
            } else {
                "No albums match the filter."
            };
            let albums = &self.albums;
            let focused = &self.focused_rows;
            let collapsed = &self.collapsed_groups;
            let icons = &mut self.icons;
            let downloading = self.downloading;
            let paused = self.paused;
            let status_colors = self.settings.status_colors.clone();
            let configured_format = configured_format_label(&self.settings.free.format);
            let row_cache = &self.row_cache;
            let row_prefix = &self.row_prefix;
            let selection_bg =
                ui.visuals()
                    .selection
                    .bg_fill
                    .gamma_multiply(if self.dark { 0.38 } else { 0.26 });
            let divider = ui.visuals().weak_text_color().gamma_multiply(0.45);
            let faint = ui.visuals().faint_bg_color;
            let mut h_area = egui::ScrollArea::horizontal()
                .id_salt("release_hscroll")
                .auto_shrink([false, false])
                .scroll_bar_visibility(ScrollBarVisibility::VisibleWhenNeeded);
            if let Some((px, _)) = pending_free {
                h_area = h_area.horizontal_scroll_offset(px);
            }
            h_area.show(ui, |ui| {
                cap_free_x = (ui.clip_rect().min.x - ui.cursor().min.x).max(0.0);
                ui.set_min_width(content_w);
                let (toggle_all, sort_click, autosize_click) = Self::table_header_ui(
                    ui,
                    columns,
                    &mut self.settings.window,
                    header_state,
                    header_enabled,
                    header_active,
                    header_sortable,
                );
                if let Some(c) = autosize_click {
                    header_autosize = Some(c);
                }
                if toggle_all {
                    header_toggle_all = true;
                }
                if let Some(c) = sort_click {
                    header_sort_click = Some(match c {
                        TableCol::Year => SortCol::Date,
                        TableCol::Artist => SortCol::Artist,
                        TableCol::Album => SortCol::Title,
                        _ => SortCol::Duration,
                    });
                }
                let mut v_area = egui::ScrollArea::vertical()
                    .id_salt("release_list_scroll")
                    .auto_shrink([false, false])
                    .scroll_bar_visibility(ScrollBarVisibility::VisibleWhenNeeded)
                    .scroll_source(egui::scroll_area::ScrollSource {
                        scroll_bar: true,
                        drag: egui::scroll_area::DragScroll::Never,
                        mouse_wheel: true,
                    });
                if let Some((_, py)) = pending_free {
                    v_area = v_area.vertical_scroll_offset(py);
                }
                v_area.show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    let content_top = ui.cursor().min.y;
                    let clip = ui.clip_rect();
                    let offset = (clip.min.y - content_top).max(0.0);
                    cap_free_y = offset;
                    let (start, end) = visible_range_in(row_prefix, offset, clip.height());
                    let top_h = row_prefix[start];
                    if top_h > 0.0 {
                        ui.allocate_space(egui::vec2(1.0, top_h));
                    }
                    if row_cache.is_empty() {
                        framed_empty_state(ui, "Queue", queue_empty_message);
                    }
                    for flat in &row_cache[start..end] {
                        match flat {
                            FlatRow::Gap => {
                                ui.add_space(3.0);
                            }
                            FlatRow::Group { domain, count } => {
                                let is_collapsed = collapsed.contains(domain);
                                let (toggled, remove) = group_header_ui(
                                    ui,
                                    domain,
                                    *count,
                                    !is_collapsed,
                                    icons,
                                    faint,
                                );
                                if toggled {
                                    actions.toggle_group = Some(domain.clone());
                                }
                                if remove {
                                    actions.remove_group = Some(domain.clone());
                                }
                            }
                            FlatRow::Album { idx } => {
                                let i = *idx;
                                let row = RowRef {
                                    album: i,
                                    track: None,
                                };
                                let action = album_row_ui(
                                    ui,
                                    &albums[i],
                                    row,
                                    columns,
                                    focused.contains(&row),
                                    downloading,
                                    paused,
                                    icons,
                                    selection_bg,
                                    divider,
                                    &status_colors,
                                    &configured_format,
                                );
                                if action.clicked_row {
                                    actions.clicked_row = Some(row);
                                }
                                if let Some(checked) = action.toggle_album {
                                    actions.toggle_album = Some((i, checked));
                                }
                                if action.toggle_expanded {
                                    actions.toggle_expanded = Some(i);
                                }
                                if let Some(url) = action.open_url {
                                    actions.open_url = Some(url);
                                }
                                if let Some(id) = action.request_art {
                                    actions.request_art = Some(id);
                                }
                                if action.remove {
                                    actions.remove_album = Some(albums[i].url.clone());
                                }
                            }
                            FlatRow::Track {
                                album: ai,
                                track: ti,
                            } => {
                                let i = *ai;
                                let ti = *ti;
                                let row = RowRef {
                                    album: i,
                                    track: Some(ti),
                                };
                                let taction = track_row_ui(
                                    ui,
                                    &albums[i],
                                    ti,
                                    row,
                                    columns,
                                    focused.contains(&row),
                                    downloading,
                                    paused,
                                    icons,
                                    selection_bg,
                                    divider,
                                    &status_colors,
                                    &configured_format,
                                );
                                if taction.clicked_row {
                                    actions.clicked_row = Some(row);
                                }
                                if let Some(checked) = taction.toggle_track {
                                    actions.toggle_track = Some((i, ti, checked));
                                }
                                if let Some(id) = taction.request_art {
                                    actions.request_art = Some(id);
                                }
                                if let Some(info) = taction.show_info {
                                    actions.show_info = Some(info);
                                }
                                if let Some(url) = taction.open_url {
                                    actions.open_url = Some(url);
                                }
                            }
                        }
                    }
                    let total_h = row_prefix.last().copied().unwrap_or(0.0);
                    let bottom_h = total_h - row_prefix[end];
                    if bottom_h > 0.0 {
                        ui.allocate_space(egui::vec2(1.0, bottom_h));
                    }
                });
            });
        }

        if let Some(col) = header_autosize {
            self.apply_release_column_autosize(ui, col);
        }
        if header_toggle_all {
            self.set_all_selected(header_state != TriState::Checked);
            self.snapshot_dirty = true;
        }
        if let Some(clicked) = header_sort_click {
            let (col, asc) = next_sort(self.sort_col, self.sort_asc, clicked);
            self.sort_col = col;
            self.sort_asc = asc;
            self.snapshot_dirty = true;
        }
        if (cap_free_x - self.scroll_free_x).abs() > 0.5
            || (cap_free_y - self.scroll_free_y).abs() > 0.5
        {
            self.scroll_free_x = cap_free_x;
            self.scroll_free_y = cap_free_y;
            self.snapshot_dirty = true;
        }
        if let Some(source) = actions.toggle_group {
            self.snapshot_dirty = true;
            self.list_version += 1;
            if !self.collapsed_groups.remove(&source) {
                self.collapsed_groups.insert(source);
            }
        }
        if let Some(url) = actions.remove_album {
            self.request_remove_album(&url);
        }
        if let Some(domain) = actions.remove_group {
            self.request_remove_group(&domain);
        }
        if let Some((album, checked)) = actions.toggle_album {
            self.set_album_checked(album, checked);
            self.snapshot_dirty = true;
        }
        if let Some((album, track, checked)) = actions.toggle_track {
            self.set_track_checked(album, track, checked);
            self.snapshot_dirty = true;
        }
        if let Some(album) = actions.toggle_expanded {
            self.snapshot_dirty = true;
            self.list_version += 1;
            if let Some(a) = self.albums.get_mut(album) {
                a.expanded = !a.expanded;
            }
        }
        if let Some(row) = actions.clicked_row {
            let mods = ui.input(|i| i.modifiers);
            let visible_rows = self.visible_rows_cached();
            self.apply_row_click(row, &visible_rows, mods);
        }
        if let Some(url) = actions.open_url {
            ui.ctx().open_url(egui::OpenUrl::new_tab(url));
        }
        if let Some(info) = actions.show_info {
            self.viewing_info = Some(info);
        }
        if let Some(id) = actions.request_art {
            self.request_cover(id);
        }
        let _ = accent;
    }

    /// Filter row above the Queue table (redesign §4.2): only the
    /// filter and list clearing remain here; selection and sorting
    /// live in the table header itself.
    fn queue_filter_row_ui(&mut self, ui: &mut egui::Ui) {
        let mut clear = false;
        ui.horizontal(|ui| {
            ui.label("Filter:");
            self.filter_ui(ui);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.button("Clear list").clicked() {
                    clear = true;
                }
            });
        });
        if clear {
            self.request_clear_free_list();
        }
        ui.add_space(4.0);
    }

    fn filter_ui(&mut self, ui: &mut egui::Ui) {
        let width = (ui.available_width() - 4.0).clamp(90.0, 220.0);
        let response = ui.add(
            egui::TextEdit::singleline(&mut self.filter)
                .hint_text(self.translator.t("label.filter"))
                .desired_width(width),
        );
        if response.changed() {
            self.snapshot_dirty = true;
        }
        text_context_menu(ui, &response, &mut self.filter);
    }

    /// Shared catalogue table header (redesign §4.3): tri-state
    /// select-all checkbox in the first column, clickable sortable
    /// column titles with a drawn direction triangle, and draggable
    /// resizers for the Year/Artist/Album columns. Returns
    /// `(toggle_select_all, clicked_sort_column)`.
    fn table_header_ui(
        ui: &mut egui::Ui,
        columns: Columns,
        window: &mut freecamp_core::config::WindowState,
        select_state: TriState,
        select_enabled: bool,
        active: Option<(TableCol, bool)>,
        sortable: &[TableCol],
    ) -> (bool, Option<TableCol>, Option<TableCol>) {
        let h = 26.0;
        let mut toggle_all = false;
        let mut clicked_sort: Option<TableCol> = None;
        let mut autosize_click: Option<TableCol> = None;
        let row_rect = Rect::from_min_size(ui.cursor().min, egui::vec2(ui.available_width(), h));
        ui.scope_builder(
            egui::UiBuilder::new()
                .id_salt("catalogue_header")
                .max_rect(row_rect),
            |ui| {
                ui.set_clip_rect(row_rect.intersect(ui.clip_rect()));
                ui.set_min_size(row_rect.size());
                ui.spacing_mut().item_spacing.x = 0.0;
                let dir_for = |col: TableCol| {
                    active.and_then(|(c, asc)| if c == col { Some(asc) } else { None })
                };
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    ui.allocate_ui_with_layout(
                        egui::vec2(CHECK_W, h),
                        Layout::left_to_right(Align::Center),
                        |ui| {
                            ui.add_space(2.0);
                            if tri_checkbox(ui, select_state, select_enabled).clicked() {
                                toggle_all = true;
                            }
                        },
                    );
                    if Self::sortable_header_cell(
                        ui,
                        columns.year,
                        h,
                        "Year",
                        dir_for(TableCol::Year),
                        sortable.contains(&TableCol::Year),
                    ) {
                        clicked_sort = Some(TableCol::Year);
                    }
                    {
                        let (mn, mx) = col_bounds(TableCol::Year);
                        if column_resize_handle(
                            ui,
                            "col_date_handle",
                            &mut window.col_date_w,
                            mn,
                            mx,
                            h,
                        ) {
                            autosize_click = Some(TableCol::Year);
                        }
                    }
                    if Self::sortable_header_cell(
                        ui,
                        columns.artist,
                        h,
                        "Artist",
                        dir_for(TableCol::Artist),
                        sortable.contains(&TableCol::Artist),
                    ) {
                        clicked_sort = Some(TableCol::Artist);
                    }
                    {
                        let (mn, mx) = col_bounds(TableCol::Artist);
                        if column_resize_handle(
                            ui,
                            "col_artist_handle",
                            &mut window.col_artist_w,
                            mn,
                            mx,
                            h,
                        ) {
                            autosize_click = Some(TableCol::Artist);
                        }
                    }
                    if Self::sortable_header_cell(
                        ui,
                        columns.album,
                        h,
                        "Album",
                        dir_for(TableCol::Album),
                        sortable.contains(&TableCol::Album),
                    ) {
                        clicked_sort = Some(TableCol::Album);
                    }
                    {
                        let (mn, mx) = col_bounds(TableCol::Album);
                        if column_resize_handle(
                            ui,
                            "col_album_handle",
                            &mut window.col_album_w,
                            mn,
                            mx,
                            h,
                        ) {
                            autosize_click = Some(TableCol::Album);
                        }
                    }
                    table_label_cell(ui, columns.title, h, "Title");
                    {
                        let (mn, mx) = col_bounds(TableCol::Title);
                        if column_resize_handle(
                            ui,
                            "col_title_handle",
                            &mut window.col_title_w,
                            mn,
                            mx,
                            h,
                        ) {
                            autosize_click = Some(TableCol::Title);
                        }
                    }
                    if Self::sortable_header_cell(
                        ui,
                        columns.duration,
                        h,
                        "Time",
                        dir_for(TableCol::Duration),
                        sortable.contains(&TableCol::Duration),
                    ) {
                        clicked_sort = Some(TableCol::Duration);
                    }
                    {
                        let (mn, mx) = col_bounds(TableCol::Duration);
                        if column_resize_handle(
                            ui,
                            "col_duration_handle",
                            &mut window.col_duration_w,
                            mn,
                            mx,
                            h,
                        ) {
                            autosize_click = Some(TableCol::Duration);
                        }
                    }
                    table_label_cell(ui, columns.audio, h, "Audio");
                    {
                        let (mn, mx) = col_bounds(TableCol::Audio);
                        if column_resize_handle(
                            ui,
                            "col_audio_handle",
                            &mut window.col_audio_w,
                            mn,
                            mx,
                            h,
                        ) {
                            autosize_click = Some(TableCol::Audio);
                        }
                    }
                    table_label_cell(ui, columns.format, h, "Format");
                    {
                        let (mn, mx) = col_bounds(TableCol::Format);
                        if column_resize_handle(
                            ui,
                            "col_format_handle",
                            &mut window.col_format_w,
                            mn,
                            mx,
                            h,
                        ) {
                            autosize_click = Some(TableCol::Format);
                        }
                    }
                });
            },
        );
        (toggle_all, clicked_sort, autosize_click)
    }

    /// One sortable header cell: title text plus, for the active
    /// column, a small filled triangle drawn with egui shapes
    /// (8 x 4.5 logical px, never a Unicode glyph).
    fn sortable_header_cell(
        ui: &mut egui::Ui,
        width: f32,
        height: f32,
        text: &str,
        dir: Option<bool>,
        sortable: bool,
    ) -> bool {
        let sense = if sortable {
            Sense::click()
        } else {
            Sense::hover()
        };
        let (rect, response) = ui.allocate_exact_size(egui::vec2(width, height), sense);
        let font = egui::FontId::proportional(13.0);
        let color = ui.visuals().weak_text_color();
        let text_w = if dir.is_some() {
            ui.fonts_mut(|f| {
                f.layout_no_wrap(text.to_owned(), font.clone(), color)
                    .size()
                    .x
            })
        } else {
            0.0
        };
        let painter = ui.painter();
        painter.text(
            egui::pos2(rect.left() + 4.0, rect.center().y),
            egui::Align2::LEFT_CENTER,
            text,
            font,
            color,
        );
        if let Some(asc) = dir {
            let cx = rect.left() + 4.0 + text_w + 4.0 + SORT_TRI_W / 2.0;
            let cy = rect.center().y;
            let left = cx - SORT_TRI_W / 2.0;
            let right = cx + SORT_TRI_W / 2.0;
            let top = cy - SORT_TRI_H / 2.0;
            let bottom = cy + SORT_TRI_H / 2.0;
            let pts = if asc {
                vec![
                    egui::pos2(cx, top),
                    egui::pos2(right, bottom),
                    egui::pos2(left, bottom),
                ]
            } else {
                vec![
                    egui::pos2(left, top),
                    egui::pos2(right, top),
                    egui::pos2(cx, bottom),
                ]
            };
            painter.add(egui::Shape::convex_polygon(
                pts,
                ui.visuals().strong_text_color(),
                egui::Stroke::NONE,
            ));
        }
        sortable && response.clicked()
    }

    fn columns_for(&self, total: f32) -> Columns {
        compute_columns(total, &self.settings.window)
    }

    fn set_column_width(&mut self, col: TableCol, w: f32) {
        let win = &mut self.settings.window;
        match col {
            TableCol::Year => win.col_date_w = w,
            TableCol::Artist => win.col_artist_w = w,
            TableCol::Album => win.col_album_w = w,
            TableCol::Title => win.col_title_w = w,
            TableCol::Duration => win.col_duration_w = w,
            TableCol::Audio => win.col_audio_w = w,
            TableCol::Format => win.col_format_w = w,
        }
        self.snapshot_dirty = true;
    }

    /// Autosize (header double-click): width fitting the widest Queue
    /// cell or the header text, clamped to the column bounds.
    fn apply_release_column_autosize(&mut self, ui: &mut egui::Ui, col: TableCol) {
        let (min_w, max_w) = col_bounds(col);
        let header = match col {
            TableCol::Year => "Year",
            TableCol::Artist => "Artist",
            TableCol::Album => "Album",
            TableCol::Title => "Title",
            TableCol::Duration => "Time",
            TableCol::Audio => "Audio",
            TableCol::Format => "Download Format",
        };
        let mut maxw = measured_text_width(ui, header, 13.0);
        let configured = configured_format_label(&self.settings.free.format);
        for a in &self.albums {
            let texts: Vec<String> = match col {
                TableCol::Year => vec![album_year(a)],
                TableCol::Artist => {
                    let mut v = vec![a.artist.clone()];
                    v.extend(a.tracks.iter().filter_map(|t| t.artist.clone()));
                    v
                }
                TableCol::Album => vec![a.title.clone()],
                TableCol::Title => a.tracks.iter().map(|t| t.title.clone()).collect(),
                TableCol::Duration => {
                    let mut v: Vec<String> = a
                        .tracks
                        .iter()
                        .filter(|t| !t.is_placeholder)
                        .map(|t| format_duration(t.duration_secs))
                        .collect();
                    v.push(format_duration(album_duration_secs(a)));
                    v
                }
                TableCol::Audio => {
                    let mut v = vec![audio_compact(
                        &album_quality_cells(a).0 .0,
                        &album_quality_cells(a).1 .0,
                    )];
                    v.extend(a.tracks.iter().map(|t| {
                        let q = track_quality_cells(t);
                        audio_compact(&q.0 .0, &q.1 .0)
                    }));
                    v
                }
                TableCol::Format => {
                    let mut v = vec![album_format_label(a, &configured)];
                    v.extend(
                        a.tracks
                            .iter()
                            .map(|t| track_format_label(t, &configured, a.acquisition)),
                    );
                    v
                }
            };
            for t in texts {
                if !t.is_empty() {
                    maxw = maxw.max(measured_text_width(ui, &t, 14.0));
                }
            }
        }
        let w = (maxw + 16.0).clamp(min_w, max_w);
        self.set_column_width(col, w);
    }

    /// Autosize for Collection: widest persisted cell or header text;
    /// columns without collection data fit the header alone.
    fn apply_collection_column_autosize(&mut self, ui: &mut egui::Ui, col: TableCol) {
        let (min_w, max_w) = col_bounds(col);
        let header = match col {
            TableCol::Year => "Year",
            TableCol::Artist => "Artist",
            TableCol::Album => "Album",
            TableCol::Title => "Title",
            TableCol::Duration => "Time",
            TableCol::Audio => "Audio",
            TableCol::Format => "Download Format",
        };
        let mut maxw = measured_text_width(ui, header, 13.0);
        for c in &self.collection {
            let texts: Vec<String> = match col {
                TableCol::Year | TableCol::Audio | TableCol::Format => Vec::new(),
                TableCol::Artist => {
                    vec![c.artist.as_deref().unwrap_or("—").to_string()]
                }
                TableCol::Album => {
                    if c.item_type == "album" {
                        vec![c.title.clone()]
                    } else {
                        Vec::new()
                    }
                }
                TableCol::Title => {
                    if c.item_type == "album" {
                        if c.tracks.is_empty() {
                            Vec::new()
                        } else {
                            vec![format!("{} tracks", c.tracks.len())]
                        }
                    } else {
                        vec![c.title.clone()]
                    }
                }
                TableCol::Duration => {
                    let dur = collection_item_duration(c);
                    if dur > 0.0 {
                        vec![format_duration(dur)]
                    } else {
                        Vec::new()
                    }
                }
            };
            for t in texts {
                if !t.is_empty() {
                    maxw = maxw.max(measured_text_width(ui, &t, 14.0));
                }
            }
        }
        let w = (maxw + 16.0).clamp(min_w, max_w);
        self.set_column_width(col, w);
    }

    /// Filtered albums grouped by exact source domain. Group order is
    /// first-appearance (discovery) order — new groups append at the end;
    /// sorting applies within each group only, never across groups.
    fn filtered_groups(&self) -> Vec<(String, Vec<usize>)> {
        let filter = self.filter.to_lowercase();
        let matches = |s: &str| filter.is_empty() || s.to_lowercase().contains(&filter);
        let mut groups: Vec<(String, Vec<usize>)> = Vec::new();
        for (i, a) in self.albums.iter().enumerate() {
            if !(matches(&a.title)
                || matches(&a.artist)
                || a.tracks.iter().any(|t| matches(&t.title)))
            {
                continue;
            }
            let domain = source_domain(&a.source, &a.url);
            match groups.iter_mut().find(|(g, _)| *g == domain) {
                Some((_, rows)) => rows.push(i),
                None => groups.push((domain, vec![i])),
            }
        }
        for (_, rows) in &mut groups {
            rows.sort_by(|&x, &y| {
                compare_albums(
                    &self.albums[x],
                    &self.albums[y],
                    self.sort_col,
                    self.sort_asc,
                )
            });
        }
        groups
    }

    /// Rebuild the flat virtualization index when inputs changed.
    fn ensure_row_cache(&mut self) {
        let key = (
            self.filter.clone(),
            self.sort_col,
            self.sort_asc,
            self.list_version,
        );
        if self.cache_key.as_ref() == Some(&key) {
            return;
        }
        let groups = self.filtered_groups();
        let mut rows: Vec<FlatRow> = Vec::new();
        for (domain, indices) in &groups {
            let collapsed = self.collapsed_groups.contains(domain);
            rows.push(FlatRow::Group {
                domain: domain.clone(),
                count: indices.len(),
            });
            if !collapsed {
                for &i in indices {
                    rows.push(FlatRow::Album { idx: i });
                    if self.albums[i].expanded {
                        for t in 0..self.albums[i].tracks.len() {
                            rows.push(FlatRow::Track { album: i, track: t });
                        }
                    }
                }
            }
            rows.push(FlatRow::Gap);
        }
        let mut prefix: Vec<f32> = Vec::with_capacity(rows.len() + 1);
        prefix.push(0.0);
        for r in &rows {
            let h = match r {
                FlatRow::Group { .. } => 25.0,
                FlatRow::Album { .. } => ALBUM_ROW_H,
                FlatRow::Track { .. } => TRACK_ROW_H,
                FlatRow::Gap => 3.0,
            };
            prefix.push(prefix.last().copied().unwrap_or(0.0) + h);
        }
        self.row_cache = rows;
        self.row_prefix = prefix;
        self.cache_key = Some(key);
    }

    /// Selectable rows (album/track) in current display order, for
    /// Shift-range selection. Derived from the cached flat index.
    fn visible_rows_cached(&self) -> Vec<RowRef> {
        self.row_cache
            .iter()
            .filter_map(|r| match r {
                FlatRow::Album { idx } => Some(RowRef {
                    album: *idx,
                    track: None,
                }),
                FlatRow::Track { album, track } => Some(RowRef {
                    album: *album,
                    track: Some(*track),
                }),
                _ => None,
            })
            .collect()
    }

    fn right_panel_ui(&mut self, ui: &mut egui::Ui) {
        let rect = ui.max_rect();
        ui.set_clip_rect(rect.intersect(ui.clip_rect()));
        let frame = egui::Frame::default()
            .fill(ui.visuals().panel_fill)
            .stroke(ui.visuals().widgets.noninteractive.bg_stroke)
            .corner_radius(egui::CornerRadius::same(6))
            .inner_margin(egui::Margin::same(PANEL_PAD as i8));
        frame.show(ui, |ui| {
            self.cover_ui(ui);
            ui.add_space(6.0);
            self.tag_ui(ui);
        });
    }

    fn cover_ui(&mut self, ui: &mut egui::Ui) {
        let max_w = (ui.available_width() - 8.0)
            .max(40.0)
            .min(self.settings.cover_size as f32);
        let max_h = (ui.available_height() * 0.55)
            .max(80.0)
            .min(self.settings.cover_size as f32);
        let target = self
            .cover_color
            .as_ref()
            .map(|c| {
                fit_aspect(
                    c.resolution()[0] as f32,
                    c.resolution()[1] as f32,
                    max_w,
                    max_h,
                )
            })
            .unwrap_or_else(|| egui::vec2(max_w, max_w.min(max_h)));
        if self.cover_image.is_none() {
            if let Some(c) = self.cover_color.clone() {
                self.cover_image = Some(ui.ctx().load_texture(
                    "freecamp_cover",
                    c,
                    egui::TextureOptions::LINEAR,
                ));
            }
        }
        let area_h = target.y.max(40.0);
        let (rect, response) =
            ui.allocate_exact_size(egui::vec2(ui.available_width(), area_h), Sense::click());
        let image_rect = Rect::from_center_size(rect.center(), target);
        ui.painter()
            .rect_filled(image_rect, 3.0, ui.visuals().faint_bg_color);
        if self.cover_enabled {
            if let Some(tex) = &self.cover_image {
                ui.painter().image(
                    tex.id(),
                    image_rect,
                    Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                    Color32::WHITE,
                );
            } else {
                let text = if self.cover_loading {
                    "Loading cover…"
                } else {
                    "No cover"
                };
                ui.painter().text(
                    image_rect.center(),
                    egui::Align2::CENTER_CENTER,
                    text,
                    egui::FontId::proportional(13.0),
                    ui.visuals().weak_text_color(),
                );
            }
        } else {
            ui.painter().text(
                image_rect.center(),
                egui::Align2::CENTER_CENTER,
                "cover disabled",
                egui::FontId::proportional(13.0),
                ui.visuals().weak_text_color(),
            );
        }
        response.context_menu(|ui| {
            ui.label("Size");
            for s in [200u32, 250, 300] {
                ui.radio_value(&mut self.settings.cover_size, s, format!("{s} px"));
            }
            ui.separator();
            ui.checkbox(&mut self.cover_enabled, "Enable cover");
        });
    }

    fn tag_ui(&mut self, ui: &mut egui::Ui) {
        self.refresh_metadata_values();
        let remaining = ui.available_height();
        let frame = egui::Frame::default()
            .fill(ui.visuals().faint_bg_color)
            .stroke(ui.visuals().widgets.noninteractive.bg_stroke)
            .corner_radius(egui::CornerRadius::same(4))
            .inner_margin(egui::Margin::same(6));
        let mut meta = MetaActions::default();
        frame.show(ui, |ui| {
            egui::ScrollArea::vertical()
                .id_salt("metadata_scroll")
                .max_height((remaining - 12.0).max(60.0))
                .auto_shrink([false, false])
                .scroll_bar_visibility(ScrollBarVisibility::VisibleWhenNeeded)
                .scroll_source(egui::scroll_area::ScrollSource {
                        scroll_bar: true,
                        drag: egui::scroll_area::DragScroll::Never,
                        mouse_wheel: true,
                    })
                .show(ui, |ui| {
                    egui::Grid::new("metadata_table")
                        .num_columns(2)
                        .striped(true)
                        .spacing([12.0, 4.0])
                        .show(ui, |ui| {
                            for i in 0..self.metadata.len() {
                                let name = self.metadata[i].name.clone();
                                let conflict = self.focused_conflict(&name);
                                let label_response = ui
                                    .allocate_ui_with_layout(
                                        egui::vec2(112.0, 18.0),
                                        Layout::left_to_right(Align::Center),
                                        |ui| {
                                            ui.add(
                                                egui::Label::new(
                                                    RichText::new(if conflict.is_some() {
                                                        format!("{name} ⚠")
                                                    } else {
                                                        name.clone()
                                                    })
                                                    .size(13.0)
                                                        .strong()
                                                        .color(ui.visuals().weak_text_color()),
                                                )
                                                .truncate()
                                                .sense(Sense::click()),
                                            )
                                        },
                                    )
                                    .inner;
                                label_response.context_menu(|ui| {
                                    metadata_context_menu(ui, i, &mut meta, conflict.is_some());
                                });
                                if let Some((was, now, yours)) = &conflict {
                                    label_response.on_hover_text(format!(
                                        "Bandcamp value changed:\nwas: {was}\nnow: {now}\nyours: {yours}"
                                    ));
                                }
                                let multiline = self.metadata[i].multiline;
                                if self.editing_metadata == Some(i) {
                                    let id = egui::Id::unique(format!("metadata_edit_{i}"));
                                    let mut buf = std::mem::take(&mut self.edit_buffer);
                                    let edit_width = (ui.available_width() - 4.0).max(80.0);
                                    let response = if multiline {
                                        egui::ScrollArea::vertical()
                                            .id_salt(format!("metadata_edit_scroll_{i}"))
                                            .max_height(84.0)
                                            .show(ui, |ui| {
                                                ui.add(
                                                    egui::TextEdit::multiline(&mut buf)
                                                        .id(id)
                                                        .desired_rows(4)
                                                        .desired_width(edit_width)
                                                        .clip_text(true)
                                                        .frame(egui::Frame::default()),
                                                )
                                            })
                                            .inner
                                    } else {
                                        ui.add(
                                            egui::TextEdit::singleline(&mut buf)
                                                .id(id)
                                                .desired_width(edit_width)
                                                .clip_text(true)
                                                .frame(egui::Frame::default()),
                                        )
                                    };
                                    if self.editing_from_sentinel {
                                        ui.label(
                                            RichText::new(
                                                "Values differ — enter a value to apply to all selected, or leave empty to keep them",
                                            )
                                            .small()
                                            .color(ui.visuals().weak_text_color()),
                                        );
                                    }
                                    if response.ctx.input(|inp| inp.key_pressed(Key::Escape)) {
                                        self.editing_metadata = None;
                                        self.edit_buffer.clear();
                                        self.editing_from_sentinel = false;
                                    } else if response.ctx.input(|inp| {
                                        inp.key_pressed(Key::Enter) && !inp.modifiers.shift
                                    }) || response.lost_focus()
                                    {
                                        self.edit_buffer = buf;
                                        self.commit_metadata_edit(i);
                                    } else {
                                        self.edit_buffer = buf;
                                    }
                                } else {
                                    // metadata_value() already encodes
                                    // equal / differing / empty correctly.
                                    let value = self.metadata[i].value.clone();
                                    let mut job = egui::text::LayoutJob::simple(
                                        value,
                                        egui::FontId::proportional(14.0),
                                        ui.visuals().text_color(),
                                        f32::INFINITY,
                                    );
                                    job.wrap.break_anywhere = true;
                                    let response = ui.add(
                                        egui::Label::new(job)
                                            .wrap()
                                            .selectable(false)
                                            .sense(Sense::click()),
                                    );
                                    if response.clicked() {
                                        meta.start_edit = Some(i);
                                    }
                                    response.context_menu(|ui| {
                                        metadata_context_menu(ui, i, &mut meta, conflict.is_some());
                                    });
                                }
                                ui.end_row();
                            }
                        });
                });
        });

        if meta.add {
            self.new_field_name.clear();
            self.show_add_field = true;
        }
        if meta.default {
            self.reset_metadata_to_default();
            self.stage_metadata_layout();
        }
        if let Some(i) = meta.remove {
            if i < self.metadata.len() {
                self.metadata.remove(i);
                self.metadata_focus_sig.clear();
                self.editing_metadata = None;
                self.edit_buffer.clear();
                self.stage_metadata_layout();
            }
        }
        if let Some(i) = meta.start_edit {
            if i < self.metadata.len() {
                self.editing_from_sentinel = self.metadata[i].value == "<multiple values>";
                self.editing_metadata = Some(i);
                self.edit_buffer = self.edit_buffer_for(i);
            }
        }
        if let Some(i) = meta.clear_value {
            if i < self.metadata.len() {
                let name = self.metadata[i].name.clone();
                self.clear_metadata_field(&name);
            }
        }
        if let Some(i) = meta.keep_mine {
            if i < self.metadata.len() {
                let name = self.metadata[i].name.clone();
                self.resolve_field_conflict(&name, true);
            }
        }
        if let Some(i) = meta.revert {
            if i < self.metadata.len() {
                let name = self.metadata[i].name.clone();
                self.resolve_field_conflict(&name, false);
            }
        }
    }

    fn add_field_window(&mut self, ctx: &Context) {
        if !self.show_add_field {
            return;
        }
        let mut close = false;
        let mut add = false;
        egui::Modal::new(egui::Id::unique("add_field_dialog")).show(ctx, |ui| {
            ui.set_width(280.0);
            ui.heading("Add field");
            ui.add_space(4.0);
            ui.label("Field name:");
            let resp =
                ui.add(egui::TextEdit::singleline(&mut self.new_field_name).desired_width(220.0));
            if resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                add = true;
            }
            ui.horizontal(|ui| {
                if ui.button("Add").clicked() {
                    add = true;
                }
                if ui.button("Cancel").clicked() {
                    close = true;
                }
            });
            if ui.input(|i| i.key_pressed(Key::Escape)) {
                close = true;
            }
        });
        if add {
            let name = sanitize_text(self.new_field_name.trim());
            if !name.is_empty()
                && !self
                    .metadata
                    .iter()
                    .any(|f| f.name.eq_ignore_ascii_case(&name))
            {
                self.metadata.push(MetadataField {
                    name,
                    value: String::new(),
                    multiline: false,
                });
                self.metadata_focus_sig.clear();
                self.stage_metadata_layout();
            }
            close = true;
        }
        if close {
            self.show_add_field = false;
            self.new_field_name.clear();
        }
    }

    /// Scroll the Settings content to a field after a search jump.
    /// `top_left` is the cursor position captured just before the
    /// field's row is rendered.
    fn jump_to(&mut self, ui: &mut egui::Ui, field: &'static str, top_left: egui::Pos2) {
        if self.settings_jump == Some(field) {
            self.settings_jump = None;
            let rect = Rect::from_min_size(top_left, egui::vec2(360.0, 28.0));
            ui.scroll_to_rect(rect, Some(Align::Center));
        }
    }

    /// Search-results pane shown instead of tab contents while the
    /// query is non-empty (redesign §7.3). Each result names its
    /// category; activating one jumps to that tab and field.
    fn settings_search_results_ui(&mut self, ui: &mut egui::Ui) {
        ui.heading("Search results");
        ui.label(
            RichText::new(format!("for \"{}\"", self.settings_search.trim()))
                .weak()
                .size(12.5),
        );
        ui.add_space(4.0);
        let results: Vec<&SettingsIndexEntry> = SETTINGS_INDEX
            .iter()
            .filter(|e| settings_search_matches(&self.settings_search, e))
            .collect();
        if results.is_empty() {
            framed_empty_state(
                ui,
                "No settings match",
                "Try different words, or clear the search to browse by category.",
            );
            return;
        }
        let mut jump: Option<(&'static str, SettingsTab)> = None;
        for e in results {
            ui.horizontal(|ui| {
                ui.allocate_ui_with_layout(
                    egui::vec2(105.0, 20.0),
                    Layout::left_to_right(Align::Center),
                    |ui| {
                        ui.label(RichText::new(settings_tab_label(e.tab)).weak().size(12.0));
                    },
                );
                if ui.button(e.title).clicked() {
                    jump = Some((e.field, e.tab));
                }
            });
            ui.label(RichText::new(e.description).weak().size(12.5));
            ui.separator();
        }
        if let Some((field, tab)) = jump {
            self.settings_tab = tab;
            self.settings_jump = Some(field);
            self.settings_search.clear();
        }
    }

    fn settings_ui(&mut self, ctx: &egui::Context) {
        if !self.show_settings {
            return;
        }
        // Draft model: ensure a staged copy exists and swap it into the
        // live `settings` slot for the dialog's bindings. Swapped back at
        // the end of this call; Apply commits, Cancel/close discards.
        if self.settings_draft.is_none() {
            self.settings_draft = Some(self.settings.clone());
        }
        if !self.draft_swapped {
            let draft = self.settings_draft.as_mut().expect("draft exists");
            std::mem::swap(&mut self.settings, draft);
            self.draft_swapped = true;
        }
        self.settings_decision = None;
        let this = self;
        egui::Modal::new(egui::Id::unique("freecamp_settings")).show(ctx, |ui| {
            let this = &mut *this;
            if ui.input(|i| i.key_pressed(Key::Escape)) {
                this.show_settings = false;
                this.settings_decision = Some(false);
                return;
            }
            ui.set_width(720.0);
                    ui.horizontal(|ui| {
                        egui::Panel::left("settings_tabs")
                            .exact_size(170.0)
                            .show(ui, |ui| {
                              ui.allocate_ui_with_layout(
                                egui::vec2(170.0, 440.0),
                                Layout::top_down(Align::Min),
                                |ui| {
                                ui.add_space(8.0);
                                ui.vertical(|ui| {
                                    for (tab, label) in [
                                        (SettingsTab::Appearance, "Appearance"),
                                        (SettingsTab::Downloads, "Downloads"),
                                        (SettingsTab::Artwork, "Artwork"),
                                        (SettingsTab::Free, "Free downloads"),
                                        (SettingsTab::Config, "Configuration"),
                                    ] {
                                        if ui
                                            .selectable_label(this.settings_tab == tab, label)
                                            .clicked()
                                        {
                                            this.settings_tab = tab;
                                        }
                                    }
                                });
                                ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
                                    let resp = ui.add(
                                        egui::TextEdit::singleline(&mut this.settings_search)
                                            .desired_width(150.0)
                                            .hint_text("Search settings..."),
                                    );
                                    resp.on_hover_text(
                                        "Filters settings by title, description and keywords. Word order does not matter.",
                                    );
                                    ui.label("Search settings:");
                                });
                                });
                            });
                        egui::ScrollArea::vertical()
                            .id_salt("settings_scroll")
                            .auto_shrink([false, false])
                            .max_height(440.0)
                            .scroll_bar_visibility(ScrollBarVisibility::VisibleWhenNeeded)
                            .show(ui, |ui| {
                                ui.add_space(8.0);
                                if !this.settings_search.trim().is_empty() {
                                    this.settings_search_results_ui(ui);
                                } else {
                                match this.settings_tab {
                                    SettingsTab::Appearance => {
                                        ui.heading(this.translator.t("heading.appearance"));
                                        ui.horizontal(|ui| {
                                            this.jump_to(ui, "theme", ui.cursor().min);
                                            ui.label(this.translator.t("label.theme"));
                                            let mut theme = this.settings.theme;
                                            egui::ComboBox::from_id_salt("theme")
                                                .selected_text(format!("{theme:?}"))
                                                .show_ui(ui, |ui| {
                                                    use freecamp_core::config::Theme;
                                                    ui.selectable_value(
                                                        &mut theme,
                                                        Theme::System,
                                                        "System",
                                                    );
                                                    ui.selectable_value(
                                                        &mut theme,
                                                        Theme::Light,
                                                        "Light",
                                                    );
                                                    ui.selectable_value(
                                                        &mut theme,
                                                        Theme::Dark,
                                                        "Dark",
                                                    );
                                                    ui.selectable_value(
                                                        &mut theme,
                                                        Theme::DarkGray,
                                                        "Dark gray",
                                                    );
                                                    ui.selectable_value(
                                                        &mut theme,
                                                        Theme::LightGray,
                                                        "Light gray",
                                                    );
                                                    ui.selectable_value(
                                                        &mut theme,
                                                        Theme::Neutral,
                                                        "Neutral",
                                                    );
                                                });
                                            this.settings.theme = theme;
                                            this.dark = theme_is_dark(theme);
                                        });
                                        ui.horizontal(|ui| {
                                            this.jump_to(ui, "cover_size", ui.cursor().min);
                                            ui.label(this.translator.t("label.cover_size"));
                                            let mut size = this.settings.cover_size;
                                            egui::ComboBox::from_id_salt("cover_size")
                                                .selected_text(format!("{size} px"))
                                                .show_ui(ui, |ui| {
                                                    for s in [200u32, 250, 300] {
                                                        ui.selectable_value(
                                                            &mut size,
                                                            s,
                                                            format!("{s} px"),
                                                        );
                                                    }
                                                });
                                            this.settings.cover_size = size;
                                        });
                                        ui.add_space(6.0);
                                        this.jump_to(ui, "range_selection", ui.cursor().min);
                                        ui.label("Range selection in release list:");
                                        ui.horizontal(|ui| {
                                            ui.selectable_value(
                                                &mut this.settings.range_selection,
                                                RangeSelection::Add,
                                                "Add",
                                            );
                                            ui.selectable_value(
                                                &mut this.settings.range_selection,
                                                RangeSelection::Invert,
                                                "Invert",
                                            );
                                        });
                                        ui.add_space(6.0);
                                        ui.label(this.translator.t("label.palette"));
                                        let bg_label = this.translator.t("label.background");
                                        let surface_label = this.translator.t("label.surface");
                                        let text_label = this.translator.t("label.text");
                                        let accent_label = this.translator.t("label.accent");
                                        let progress_label = this.translator.t("label.progress");
                                        let progress_alt_label =
                                            this.translator.t("label.progress_alt");
                                        this.jump_to(ui, "palette_background", ui.cursor().min);
                                        color_row(
                                            ui,
                                            &bg_label,
                                            &mut this.settings.palette.background,
                                            Color32::from_rgb(30, 30, 30),
                                        );
                                        this.jump_to(ui, "palette_surface", ui.cursor().min);
                                        color_row(
                                            ui,
                                            &surface_label,
                                            &mut this.settings.palette.surface,
                                            Color32::from_rgb(45, 45, 45),
                                        );
                                        this.jump_to(ui, "palette_text", ui.cursor().min);
                                        color_row(
                                            ui,
                                            &text_label,
                                            &mut this.settings.palette.text,
                                            Color32::from_rgb(230, 230, 230),
                                        );
                                        this.jump_to(ui, "palette_accent", ui.cursor().min);
                                        color_row(
                                            ui,
                                            &accent_label,
                                            &mut this.settings.palette.accent,
                                            Color32::from_rgb(46, 160, 90),
                                        );
                                        this.jump_to(ui, "palette_progress", ui.cursor().min);
                                        color_row(
                                            ui,
                                            &progress_label,
                                            &mut this.settings.palette.progress,
                                            Color32::from_rgb(46, 160, 90),
                                        );
                                        this.jump_to(ui, "palette_progress_alt", ui.cursor().min);
                                        color_row(
                                            ui,
                                            &progress_alt_label,
                                            &mut this.settings.palette.progress_alt,
                                            Color32::from_rgb(120, 220, 140),
                                        );
                                        if ui.button("Reset palette").clicked() {
                                            this.settings.palette = Default::default();
                                        }
                                        ui.add_space(6.0);
                                        ui.label("Status icon colours");
                                        this.jump_to(ui, "status_yellow", ui.cursor().min);
                                        status_color_row(
                                            ui,
                                            "Yellow (link / paid)",
                                            &mut this.settings.status_colors.yellow,
                                        );
                                        this.jump_to(ui, "status_red", ui.cursor().min);
                                        status_color_row(
                                            ui,
                                            "Red (copyright / unavailable)",
                                            &mut this.settings.status_colors.red,
                                        );
                                        this.jump_to(ui, "status_blue", ui.cursor().min);
                                        status_color_row(
                                            ui,
                                            "Blue (Creative Commons)",
                                            &mut this.settings.status_colors.blue,
                                        );
                                        this.jump_to(ui, "status_green", ui.cursor().min);
                                        status_color_row(
                                            ui,
                                            "Green (available / free)",
                                            &mut this.settings.status_colors.green,
                                        );
                                        this.jump_to(ui, "status_orange", ui.cursor().min);
                                        status_color_row(
                                            ui,
                                            "Orange (partial)",
                                            &mut this.settings.status_colors.orange,
                                        );
                                        this.jump_to(ui, "status_purple", ui.cursor().min);
                                        status_color_row(
                                            ui,
                                            "Purple (delegated / packages)",
                                            &mut this.settings.status_colors.purple,
                                        );
                                        this.jump_to(ui, "status_pink", ui.cursor().min);
                                        status_color_row(
                                            ui,
                                            "Pink (track artwork)",
                                            &mut this.settings.status_colors.pink,
                                        );
                                        this.jump_to(ui, "status_neutral", ui.cursor().min);
                                        status_color_row(
                                            ui,
                                            "Neutral (info)",
                                            &mut this.settings.status_colors.neutral,
                                        );
                                        if ui.button("Reset status colours").clicked() {
                                            this.settings.status_colors = Default::default();
                                        }
                                        ui.horizontal(|ui| {
                                            this.jump_to(ui, "progress_gradient", ui.cursor().min);
                                            ui.label(this.translator.t("label.gradient"));
                                            let mut g =
                                                this.settings.progress_style.gradient.clone();
                                            egui::ComboBox::from_id_salt("gradient")
                                                .selected_text(if g.is_empty() {
                                                    "none"
                                                } else {
                                                    &g
                                                })
                                                .show_ui(ui, |ui| {
                                                    for v in ["none", "horizontal", "vertical"] {
                                                        ui.selectable_value(
                                                            &mut g,
                                                            v.to_string(),
                                                            v,
                                                        );
                                                    }
                                                });
                                            this.settings.progress_style.gradient = g;
                                        });
                                        ui.horizontal(|ui| {
                                            this.jump_to(ui, "progress_preset", ui.cursor().min);
                                            ui.label(this.translator.t("label.preset"));
                                            ui.add(
                                                egui::TextEdit::singleline(
                                                    &mut this.settings.progress_style.preset,
                                                )
                                                .desired_width(160.0),
                                            );
                                        });
                                    }
                                    SettingsTab::Downloads => {
                                        ui.heading(this.translator.t("heading.downloads"));
                                        ui.horizontal(|ui| {
                                            ui.label(this.translator.t("label.path"));
                                            this.jump_to(ui, "download_path", ui.cursor().min);
                                            ui.add(
                                                egui::TextEdit::singleline(
                                                    &mut this.settings.download_path,
                                                )
                                                .desired_width(360.0),
                                            );
                                            if icon_button(
                                                ui,
                                                &mut this.icons,
                                                Icon::FolderOpen,
                                                18.0,
                                            )
                                            .clicked()
                                            {
                                                if let Some(p) =
                                                    rfd::FileDialog::new().pick_folder()
                                                {
                                                    this.settings.download_path =
                                                        p.display().to_string();
                                                }
                                            }
                                        });
                                        ui.horizontal(|ui| {
                                            ui.label(this.translator.t("label.pattern"));
                                            this.jump_to(ui, "pattern", ui.cursor().min);
                                            ui.add(
                                                egui::TextEdit::singleline(
                                                    &mut this.settings.pattern,
                                                )
                                                .desired_width(420.0),
                                            );
                                        });
                                        ui.horizontal(|ui| {
                                            this.jump_to(ui, "concurrent_files", ui.cursor().min);
                                            this.jump_to(ui, "connections_per_file", ui.cursor().min);
                                            ui.label("Concurrent files:");
                                            ui.add(
                                                egui::DragValue::new(
                                                    &mut this
                                                        .settings
                                                        .download
                                                        .max_concurrent_files,
                                                )
                                                .range(1..=16),
                                            );
                                            ui.label("Connections/file:");
                                            ui.add(
                                                egui::DragValue::new(
                                                    &mut this
                                                        .settings
                                                        .download
                                                        .max_connections_per_file,
                                                )
                                                .range(1..=16),
                                            );
                                        });
                                        ui.horizontal(|ui| {
                                            this.jump_to(ui, "retries", ui.cursor().min);
                                            this.jump_to(ui, "retry_cooldown", ui.cursor().min);
                                            this.jump_to(ui, "resume_downloads", ui.cursor().min);
                                            ui.label("Retries:");
                                            ui.add(
                                                egui::DragValue::new(
                                                    &mut this.settings.download.max_retries,
                                                )
                                                .range(0..=20),
                                            );
                                            ui.label("Cooldown (s):");
                                            ui.add(
                                                egui::DragValue::new(
                                                    &mut this.settings.download.retry_cooldown_secs,
                                                )
                                                .range(0..=120),
                                            );
                                            ui.checkbox(
                                                &mut this.settings.download.resume,
                                                "Resume",
                                            );
                                        });
                                        this.jump_to(ui, "delete_incomplete", ui.cursor().min);
                                        ui.checkbox(
                                            &mut this.settings.download.delete_incomplete_on_failure,
                                            "Delete incomplete on failure",
                                        );
                                        ui.add_space(6.0);
                                        ui.label("Tags:");
                                        this.jump_to(ui, "tags_modify", ui.cursor().min);
                                        ui.checkbox(
                                            &mut this.settings.tags.modify_tags,
                                            "Modify tags",
                                        );
                                        this.jump_to(ui, "tags_info_txt", ui.cursor().min);
                                        ui.checkbox(
                                            &mut this.settings.tags.write_info_txt,
                                            "Write info.txt",
                                        );
                                    }
                                    SettingsTab::Artwork => {
                                        ui.heading(this.translator.t("heading.artwork"));
                                        this.jump_to(ui, "save_in_folder", ui.cursor().min);
                                        ui.checkbox(
                                            &mut this.settings.artwork.save_in_folder,
                                            "Save cover in folder",
                                        );
                                        this.jump_to(ui, "save_in_tags", ui.cursor().min);
                                        ui.checkbox(
                                            &mut this.settings.artwork.save_in_tags,
                                            "Embed cover in tags",
                                        );
                                        this.jump_to(ui, "save_track_covers", ui.cursor().min);
                                        ui.checkbox(
                                            &mut this.settings.artwork.save_track_covers,
                                            "Save per-track covers",
                                        );
                                        this.jump_to(ui, "save_extra_artwork", ui.cursor().min);
                                        ui.checkbox(
                                            &mut this.settings.artwork.save_extra_artwork,
                                            "Save extra artwork",
                                        );
                                        this.jump_to(ui, "save_profile_image", ui.cursor().min);
                                        ui.checkbox(
                                            &mut this.settings.artwork.save_profile_image,
                                            "Save profile image",
                                        );
                                        this.jump_to(ui, "save_top_bar_image", ui.cursor().min);
                                        ui.checkbox(
                                            &mut this.settings.artwork.save_top_bar_image,
                                            "Save top bar image",
                                        );
                                        ui.add_space(6.0);
                                        this.jump_to(ui, "strip_alpha_covers", ui.cursor().min);
                                        ui.checkbox(
                                            &mut this.settings.artwork.strip_alpha_covers,
                                            "Strip alpha: covers",
                                        );
                                        this.jump_to(ui, "strip_alpha_extra", ui.cursor().min);
                                        ui.checkbox(
                                            &mut this.settings.artwork.strip_alpha_extra,
                                            "Strip alpha: extra",
                                        );
                                        this.jump_to(ui, "strip_alpha_misc", ui.cursor().min);
                                        ui.checkbox(
                                            &mut this.settings.artwork.strip_alpha_misc,
                                            "Strip alpha: misc (profile/bar)",
                                        );
                                        let bg = this.settings.artwork.png_alpha_background;
                                        ui.horizontal(|ui| {
                                            this.jump_to(ui, "alpha_background", ui.cursor().min);
                                            ui.label("Alpha background:");
                                            let mut rgb =
                                                egui::Color32::from_rgb(bg[0], bg[1], bg[2]);
                                            ui.color_edit_button_srgba(&mut rgb);
                                            this.settings.artwork.png_alpha_background =
                                                [rgb.r(), rgb.g(), rgb.b()];
                                        });
                                    }
                                    SettingsTab::Free => {
                                        ui.heading(this.translator.t("heading.free"));
                                        ui.horizontal(|ui| {
                                            ui.label("Format:");
                                            let mut fmt = this.settings.free.format.clone();
                                            this.jump_to(ui, "free_format", ui.cursor().min);
                                            egui::ComboBox::from_id_salt("free_format")
                                                .selected_text(if fmt.is_empty() {
                                                    "FLAC"
                                                } else {
                                                    &fmt
                                                })
                                                .show_ui(ui, |ui| {
                                                    for v in [
                                                        "FLAC", "MP3 V0", "MP3 320", "AAC", "OGG",
                                                        "ALAC", "WAV", "AIFF",
                                                    ] {
                                                        ui.selectable_value(
                                                            &mut fmt,
                                                            v.to_string(),
                                                            v,
                                                        );
                                                    }
                                                });
                                            this.settings.free.format = fmt;
                                        });
                                        ui.horizontal(|ui| {
                                            this.jump_to(ui, "free_limit", ui.cursor().min);
                                            ui.label("Free List limit:");
                                            let mut limit = this.settings.free.list_limit;
                                            ui.add(
                                                egui::DragValue::new(&mut limit)
                                                    .range(1..=9999)
                                                    .speed(10),
                                            );
                                            this.settings.free.list_limit = limit;
                                            ui.label("(unique releases, default 1000)");
                                        });
                                        ui.horizontal(|ui| {
                                            ui.label("Country:");
                                            let mut country = this.settings.free.country.clone();
                                            this.jump_to(ui, "free_country", ui.cursor().min);
                                            egui::ComboBox::from_id_salt("free_country")
                                                .selected_text(if country.is_empty() {
                                                    "United States"
                                                } else {
                                                    &country
                                                })
                                                .show_ui(ui, |ui| {
                                                    for v in COUNTRIES {
                                                        ui.selectable_value(
                                                            &mut country,
                                                            v.to_string(),
                                                            *v,
                                                        );
                                                    }
                                                });
                                            this.settings.free.country = country;
                                        });
                                        ui.horizontal(|ui| {
                                            ui.label("Postcode:");
                                            this.jump_to(ui, "free_postcode", ui.cursor().min);
                                            ui.add(
                                                egui::TextEdit::singleline(
                                                    &mut this.settings.free.postcode,
                                                )
                                                .desired_width(120.0),
                                            );
                                            this.jump_to(ui, "check_providers", ui.cursor().min);
                                            ui.checkbox(
                                                &mut this.settings.free.check_providers,
                                                "Check mail providers",
                                            );
                                        });
                                        this.jump_to(ui, "mail_providers", ui.cursor().min);
                                        ui.label("Mail providers:");
                                        let mut provider_changed = false;
                                        for (key, label) in [
                                            ("guerrillamail", "Guerrilla Mail"),
                                            ("mail.tm", "Mail.tm"),
                                            ("1secmail", "1SecMail"),
                                        ] {
                                            let mut checked = this
                                                .settings
                                                .free
                                                .mail_providers
                                                .iter()
                                                .any(|p| p == key);
                                            if ui.checkbox(&mut checked, label).changed() {
                                                provider_changed = true;
                                                if checked {
                                                    if !this
                                                        .settings
                                                        .free
                                                        .mail_providers
                                                        .iter()
                                                        .any(|p| p == key)
                                                    {
                                                        this.settings
                                                            .free
                                                            .mail_providers
                                                            .push(key.to_string());
                                                    }
                                                } else {
                                                    this.settings
                                                        .free
                                                        .mail_providers
                                                        .retain(|p| p != key);
                                                }
                                            }
                                        }
                                        if provider_changed
                                            && this.settings.free.mail_providers.is_empty()
                                        {
                                            this.settings
                                                .free
                                                .mail_providers
                                                .push("guerrillamail".to_string());
                                        }
                                    }
                                    SettingsTab::Config => {
                                        ui.heading(this.translator.t("heading.configuration"));
                                        ui.horizontal(|ui| {
                                            ui.label("Language:");
                                            this.jump_to(ui, "language", ui.cursor().min);
                                            ui.add(
                                                egui::TextEdit::singleline(
                                                    &mut this.settings.language,
                                                )
                                                .desired_width(100.0),
                                            );
                                        });
                                        ui.heading(this.translator.t("heading.bandcamp_account"));
                                        ui.horizontal(|ui| {
                                            ui.label(this.translator.t("label.status"));
                                            ui.label(this.auth_state_label());
                                            if let Some(u) = this.auth_username.clone() {
                                                ui.label(format!("({u})"));
                                            }
                                        });
                                        ui.horizontal(|ui| {
                                            this.jump_to(ui, "bandcamp_login", ui.cursor().min);
                                            ui.add_enabled(
                                                !this.auth_busy(),
                                                egui::TextEdit::singleline(
                                                    &mut this.login_username,
                                                )
                                                .hint_text(this.translator.t("label.username"))
                                                .desired_width(220.0),
                                            );
                                            ui.add_enabled(
                                                !this.auth_busy(),
                                                egui::TextEdit::singleline(
                                                    &mut this.login_password,
                                                )
                                                .password(true)
                                                .hint_text(this.translator.t("label.password"))
                                                .desired_width(220.0),
                                            );
                                            if ui
                                                .add_enabled(
                                                    !this.auth_busy(),
                                                    egui::Button::new("Log in"),
                                                )
                                                .clicked()
                                            {
                                                this.try_start_login();
                                            }
                                            let can_logout =
                                                this.auth_state != worker::AuthState::NotLoggedIn;
                                            if ui
                                                .add_enabled(
                                                    can_logout,
                                                    egui::Button::new("Log out"),
                                                )
                                                .clicked()
                                            {
                                                this.logout();
                                            }
                                        });
                                        if let Some(m) = this.auth_message.clone() {
                                            ui.label(
                                                RichText::new(m)
                                                    .color(Color32::from_rgb(220, 120, 80)),
                                            );
                                        }
                                        if this.auth_state
                                            == worker::AuthState::WaitingEmailConfirmation
                                        {
                                            ui.label(
                                                this.translator.t("auth.confirm_instructions"),
                                            );
                                            ui.horizontal(|ui| {
                                                ui.add_enabled(
                                                    !this.auth_busy(),
                                                    egui::TextEdit::singleline(
                                                        &mut this.confirm_link_input,
                                                    )
                                                    .desired_width(520.0),
                                                );
                                                if ui
                                                    .add_enabled(
                                                        !this.auth_busy(),
                                                        egui::Button::new(
                                                            this.translator
                                                                .t("auth.confirm_button"),
                                                        ),
                                                    )
                                                    .clicked()
                                                {
                                                    this.try_confirm_login_link();
                                                }
                                            });
                                        }
                                        ui.label(
                                            RichText::new(
                                                this.translator.t("auth.manual_identity"),
                                            )
                                            .weak(),
                                        );
                                        ui.horizontal(|ui| {
                                            ui.label(this.translator.t("label.identity"));
                                            this.jump_to(ui, "bandcamp_identity", ui.cursor().min);
                                            ui.add(
                                                egui::TextEdit::singleline(
                                                    &mut this.identity_input,
                                                )
                                                .password(true)
                                                .desired_width(300.0),
                                            );
                                            if ui.button("Save identity").clicked() {
                                                let (storage, _exe) = this.auth_dirs();
                                                let value = this.identity_input.trim().to_string();
                                                let result = if value.is_empty() {
                                                    freecamp_core::auth::clear_identity(&storage);
                                                    Ok(())
                                                } else {
                                                    freecamp_core::auth::save_identity(
                                                        &storage, &value,
                                                    )
                                                };
                                                match result {
                                                    Ok(()) => {
                                                        this.auth_state = if value.is_empty() {
                                                            worker::AuthState::NotLoggedIn
                                                        } else {
                                                            worker::AuthState::LoggedIn
                                                        };
                                                        this.auth_username = None;
                                                        this.push_log(
                                                            LogLevel::Info,
                                                            this.translator
                                                                .t("status.identity_saved"),
                                                        );
                                                        if !value.is_empty() {
                                                            this.maybe_auto_fetch_collection();
                                                        }
                                                    }
                                                    Err(e) => this.push_log(
                                                        LogLevel::Error,
                                                        format!("save identity: {e}"),
                                                    ),
                                                }
                                            }
                                        });
                                        ui.horizontal(|ui| {
                                            ui.label(this.translator.t("label.location"));
                                            let mut loc = this.settings.location;
                                            this.jump_to(ui, "config_location", ui.cursor().min);
                                            egui::ComboBox::from_id_salt("config_location")
                                                .selected_text(format!("{loc:?}"))
                                                .show_ui(ui, |ui| {
                                                    use freecamp_core::config::ConfigLocation;
                                                    ui.selectable_value(
                                                        &mut loc,
                                                        ConfigLocation::Portable,
                                                        "Portable",
                                                    );
                                                    ui.selectable_value(
                                                        &mut loc,
                                                        ConfigLocation::User,
                                                        "User",
                                                    );
                                                });
                                            this.settings.location = loc;
                                        });
                                        ui.label(
                                            RichText::new(this.config_path().display().to_string())
                                                .small()
                                                .color(ui.visuals().weak_text_color()),
                                        );
                                        ui.add_space(10.0);
                                        this.jump_to(ui, "remembered_confirmations", ui.cursor().min);
                                        ui.heading("Remembered confirmations");
                                        let confirms = this
                                            .ledger
                                            .as_ref()
                                            .and_then(|l| l.all_confirms().ok())
                                            .unwrap_or_default();
                                        if confirms.is_empty() {
                                            ui.label("None remembered.");
                                        } else {
                                            let mut reset_slug: Option<String> = None;
                                            for (slug, choice) in &confirms {
                                                ui.horizontal(|ui| {
                                                    ui.label(format!(
                                                        "{slug}: {}",
                                                        if *choice { "Yes" } else { "No" }
                                                    ));
                                                    if ui.button("Reset").clicked() {
                                                        reset_slug = Some(slug.clone());
                                                    }
                                                });
                                            }
                                            if let Some(slug) = reset_slug {
                                                if let Some(l) = &this.ledger {
                                                    let _ = l.clear_confirm(&slug);
                                                }
                                            }
                                            if ui.button("Reset all").clicked() {
                                                if let Some(l) = &this.ledger {
                                                    for (slug, _) in &confirms {
                                                        let _ = l.clear_confirm(slug);
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                                }
                                ui.add_space(10.0);
                                ui.horizontal(|ui| {
                                    if ui.button(this.translator.t("button.apply")).clicked() {
                                        this.settings_decision = Some(true);
                                        this.show_settings = false;
                                    }
                                    if ui.button("Cancel").clicked() {
                                        this.settings_decision = Some(false);
                                        this.show_settings = false;
                                    }
                                    ui.menu_button("Defaults", |ui| {
                                        if ui.button("Restore initial settings").clicked() {
                                            this.settings = Default::default();
                                            this.dark = theme_is_dark(this.settings.theme);
                                            this.link_ratio = this.settings.window.link_ratio;
                                            this.metadata = default_metadata();
                                            this.metadata_focus_sig.clear();
                                            ui.close();
                                        }
                                    });
                                });
                            });
                    });
            });
        if this.draft_swapped {
            let draft = this.settings_draft.as_mut().expect("draft exists");
            std::mem::swap(&mut this.settings, draft);
            this.draft_swapped = false;
        }
        match this.settings_decision.take() {
            Some(true) => {
                if let Some(active) = this.settings_draft.take() {
                    this.settings = active;
                }
                this.apply_settings_draft();
            }
            Some(false) => {
                this.settings_draft = None;
                this.rebuild_metadata_from_settings();
                this.refresh_metadata_values();
            }
            None => {
                if !this.show_settings {
                    this.settings_draft = None;
                    this.rebuild_metadata_from_settings();
                    this.refresh_metadata_values();
                }
            }
        }
    }

    fn about_ui(&mut self, ctx: &egui::Context) {
        if !self.show_about {
            return;
        }
        let this = self;
        egui::Modal::new(egui::Id::unique("freecamp_about")).show(ctx, |ui| {
            let this = &mut *this;
            if ui.input(|i| i.key_pressed(Key::Escape)) {
                this.show_about = false;
                return;
            }
            ui.set_width(360.0);
            ui.add_space(12.0);
            ui.vertical_centered(|ui| {
                let logo = freecamp_logo_texture(ui.ctx(), &mut this.icons);
                let logo_size = logo.resolution();
                let target = fit_aspect(logo_size[0] as f32, logo_size[1] as f32, 200.0, 150.0);
                ui.add(egui::Image::new(&logo).fit_to_exact_size(target));
                ui.add_space(8.0);
                ui.heading(format!("Freecamp v{}", freecamp_core::VERSION));
                ui.add_space(8.0);
                ui.label("A fast, compact, cross-platform Bandcamp downloader in pure Rust.");
                ui.add_space(10.0);
                // Credits mirror README `## Authors` (ABOUT_CREDITS
                // is verified against it by a test).
                for (role, name) in ABOUT_CREDITS {
                    ui.label(format!("{role}: {name}"));
                }
                ui.add_space(8.0);
                ui.label(
                    RichText::new(
                        "Logo: concept Ideogram; sketch-to-SVG conversion ChatGPT; \
                                 final design and execution Peter Sølvert (Inkscape). CC BY 4.0.",
                    )
                    .small()
                    .color(ui.visuals().weak_text_color()),
                );
                ui.add_space(8.0);
                ui.label(
                    RichText::new("Licensed under GNU GPL v3.0 or later.")
                        .small()
                        .color(ui.visuals().weak_text_color()),
                );
            });
        });
    }
}

#[derive(Default)]
struct ReleaseActions {
    show_info: Option<(String, String)>,
    remove_album: Option<String>,
    remove_group: Option<String>,
    clicked_row: Option<RowRef>,
    toggle_album: Option<(usize, bool)>,
    toggle_track: Option<(usize, usize, bool)>,
    toggle_expanded: Option<usize>,
    toggle_group: Option<String>,
    open_url: Option<String>,
    request_art: Option<u64>,
}

// ---- Stage 3E status derivation (pure functions over row data) ----

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StreamingState {
    Available,
    Partial,
    Off,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AcquisitionState {
    Paid,
    Free,
    Unavailable,
    PartialUnavailable,
    PartialFree,
}

fn licence_icon(kind: freecamp_core::model::LicenceKind) -> Option<Icon> {
    use freecamp_core::model::LicenceKind as LK;
    match kind {
        LK::Copyright => Some(Icon::CircleLetterC),
        LK::CreativeCommons => Some(Icon::CreativeCommons),
        LK::SeeIndividualTracks | LK::Various => Some(Icon::CircleEllipsis),
        LK::Unknown => None,
    }
}

fn track_streaming_state(t: &TrackRow) -> StreamingState {
    if !t.is_placeholder && t.can_stream {
        StreamingState::Available
    } else {
        StreamingState::Off
    }
}

fn album_streaming_state(a: &AlbumRow) -> StreamingState {
    let real: Vec<&TrackRow> = a.tracks.iter().filter(|t| !t.is_placeholder).collect();
    let streamable = real.iter().filter(|t| t.can_stream).count();
    if streamable == 0 || real.is_empty() {
        StreamingState::Off
    } else if streamable == real.len() {
        StreamingState::Available
    } else {
        StreamingState::Partial
    }
}

fn track_acquisition_state(t: &TrackRow) -> Option<AcquisitionState> {
    if t.is_placeholder {
        return None;
    }
    if t.has_free_download || t.is_free {
        Some(AcquisitionState::Free)
    } else if t.official_download == Some(true) || t.can_stream {
        // Officially purchasable, or preview of a paid release.
        Some(AcquisitionState::Paid)
    } else {
        Some(AcquisitionState::Unavailable)
    }
}

fn album_acquisition_state(a: &AlbumRow) -> Option<AcquisitionState> {
    use freecamp_core::model::AcquisitionKind as AK;
    let real: Vec<&TrackRow> = a.tracks.iter().filter(|t| !t.is_placeholder).collect();
    if real.is_empty() {
        return None;
    }
    match a.acquisition {
        AK::Free | AK::PayWhatYouWant { .. } => {
            if real
                .iter()
                .all(|t| t.has_free_download || t.is_free || t.can_stream)
            {
                Some(AcquisitionState::Free)
            } else {
                Some(AcquisitionState::PartialFree)
            }
        }
        AK::FixedPrice => {
            if real
                .iter()
                .all(|t| !t.can_stream && !t.has_free_download && t.official_download != Some(true))
            {
                Some(AcquisitionState::Unavailable)
            } else {
                Some(AcquisitionState::Paid)
            }
        }
        AK::None => {
            if real.iter().any(|t| t.has_free_download || t.is_free) {
                Some(AcquisitionState::PartialUnavailable)
            } else {
                Some(AcquisitionState::Unavailable)
            }
        }
        AK::Unknown => {
            if a.subscriber_only {
                Some(AcquisitionState::Unavailable)
            } else {
                None
            }
        }
    }
}

fn album_year(a: &AlbumRow) -> String {
    let y = &a.release_date;
    if y.len() >= 4 && y[..4].chars().all(|c| c.is_ascii_digit()) {
        y[..4].to_string()
    } else if y.is_empty() {
        "—".to_string()
    } else {
        y.clone()
    }
}

fn fmt_sr(v: u32) -> String {
    if v.is_multiple_of(1000) {
        format!("{} kHz", v / 1000)
    } else {
        let s = format!("{:.1}", v as f64 / 1000.0);
        format!("{} kHz", s.trim_end_matches(".0"))
    }
}

fn fmt_bd(v: u8) -> String {
    format!("{v}-bit")
}

fn source_label(s: freecamp_core::model::QualitySource) -> &'static str {
    use freecamp_core::model::QualitySource as QS;
    match s {
        QS::DownloadedFile => "downloaded file",
        QS::PreviewStream => "preview stream",
        QS::Page => "page data",
        QS::Unknown => "unknown source",
    }
}

fn track_quality_cells(t: &TrackRow) -> ((String, String), (String, String)) {
    let sr = match t.sample_rate_hz {
        Some(v) => (
            fmt_sr(v),
            format!(
                "Sample rate {} — {}",
                fmt_sr(v),
                source_label(t.sample_rate_source)
            ),
        ),
        None => (String::new(), "Sample rate unknown".to_string()),
    };
    let bd = match t.bit_depth {
        Some(v) => (
            fmt_bd(v),
            format!(
                "Bit depth {} — {}",
                fmt_bd(v),
                source_label(t.bit_depth_source)
            ),
        ),
        None => (String::new(), "Bit depth unknown".to_string()),
    };
    (sr, bd)
}

/// Album aggregate cells with the Stage 3D.1 semantics applied to GUI
/// rows: value only when every real track's value is known and agrees;
/// Mixed when >=2 known values differ; blank otherwise. Tooltip always
/// names provenance (mixed sources are called out, never homogenised).
/// Compact Audio column value: sample rate in kHz (`44.1`) and bit
/// depth (`16`) joined by `/`, e.g. `44.1/16`. Unknown parts show the
/// shared placeholder; `Mixed` aggregates pass through. Full values
/// stay available in the cell tooltip.
fn audio_compact(sr_text: &str, bd_text: &str) -> String {
    fn part_sr(s: &str) -> String {
        if s.is_empty() {
            return "—".to_string();
        }
        if s == "Mixed" {
            return "Mixed".to_string();
        }
        let num = s.trim_end_matches(" kHz").trim();
        match num.parse::<f32>() {
            Ok(v) if v.fract() == 0.0 => format!("{}", v as i32),
            Ok(v) => format!("{v}"),
            Err(_) => num.to_string(),
        }
    }
    fn part_bd(s: &str) -> String {
        if s.is_empty() {
            "—".to_string()
        } else if s == "Mixed" {
            "Mixed".to_string()
        } else {
            s.trim_end_matches(" bit").trim().to_string()
        }
    }
    format!("{}/{}", part_sr(sr_text), part_bd(bd_text))
}

fn album_quality_cells(a: &AlbumRow) -> ((String, String), (String, String)) {
    use freecamp_core::model::QualitySource as QS;
    let real: Vec<&TrackRow> = a.tracks.iter().filter(|t| !t.is_placeholder).collect();
    let agg = |get: fn(&TrackRow) -> Option<u32>,
               get_src: fn(&TrackRow) -> QS,
               what: &str,
               fmt: fn(u32) -> String|
     -> (String, String) {
        let mut distinct: Vec<u32> = Vec::new();
        let mut sources: Vec<QS> = Vec::new();
        let mut any_unknown = false;
        for t in &real {
            match get(t) {
                Some(v) => {
                    if !distinct.contains(&v) {
                        distinct.push(v);
                    }
                    let s = get_src(t);
                    if !sources.contains(&s) {
                        sources.push(s);
                    }
                }
                None => any_unknown = true,
            }
        }
        if distinct.len() > 1 {
            return ("Mixed".to_string(), format!("Mixed {what} across tracks"));
        }
        if any_unknown || distinct.is_empty() {
            return (String::new(), format!("{what} unknown"));
        }
        let v = distinct[0];
        let labels: Vec<&str> = sources.iter().map(|s| source_label(*s)).collect();
        let tooltip = if labels.len() > 1 {
            format!("{} — mixed sources ({})", fmt(v), labels.join(", "))
        } else {
            format!(
                "{} — {}",
                fmt(v),
                labels.first().copied().unwrap_or("unknown source")
            )
        };
        (fmt(v), tooltip)
    };
    let sr = agg(
        |t| t.sample_rate_hz,
        |t| t.sample_rate_source,
        "sample rates",
        fmt_sr,
    );
    let bd = agg(
        |t| t.bit_depth.map(u32::from),
        |t| t.bit_depth_source,
        "bit depths",
        |v| fmt_bd(v as u8),
    );
    (sr, bd)
}

fn configured_format_label(raw: &str) -> String {
    let s = raw.trim();
    if s.is_empty() {
        "FLAC".to_string()
    } else {
        s.to_uppercase()
    }
}

fn album_format_label(a: &AlbumRow, configured: &str) -> String {
    use freecamp_core::model::AcquisitionKind as AK;
    let real: Vec<&TrackRow> = a.tracks.iter().filter(|t| !t.is_placeholder).collect();
    if real.is_empty() {
        return String::new();
    }
    let any_actionable = real
        .iter()
        .any(|t| t.has_free_download || t.is_free || t.can_stream);
    let any_stream = real.iter().any(|t| t.can_stream);
    match a.acquisition {
        // Whole-album official path exists (free album download).
        AK::Free | AK::PayWhatYouWant { min: Some(0.0) } => {
            if any_actionable {
                configured.to_string()
            } else {
                String::new()
            }
        }
        // Paid/PWYW-min albums: the established path is preview streams.
        AK::PayWhatYouWant { .. } | AK::FixedPrice | AK::Unknown => {
            if any_stream {
                "MP3-128".to_string()
            } else {
                String::new()
            }
        }
        // No whole-album digital offer: the album cell must never imply a
        // whole-album download (per-track paths are shown on track rows).
        AK::None => String::new(),
    }
}

fn track_format_label(
    t: &TrackRow,
    configured: &str,
    album_acquisition: freecamp_core::model::AcquisitionKind,
) -> String {
    use freecamp_core::model::AcquisitionKind as AK;
    if t.is_placeholder {
        return String::new();
    }
    if t.has_free_download || t.is_free {
        return configured.to_string();
    }
    // Streamable tracks on a free/PWYW-0 album arrive via the whole-album
    // official download, so their actual format is the configured one.
    let album_freeish = matches!(
        album_acquisition,
        AK::Free | AK::PayWhatYouWant { min: Some(0.0) }
    );
    if album_freeish && t.can_stream {
        return configured.to_string();
    }
    if t.can_stream {
        return "MP3-128".to_string();
    }
    String::new()
}

fn absolutize_link(album_url: &str, link: &str) -> Option<String> {
    if link.starts_with("http://") || link.starts_with("https://") {
        return Some(link.to_string());
    }
    let host = host_of(album_url)?;
    let scheme = album_url.split("://").next().unwrap_or("https");
    Some(format!(
        "{scheme}://{host}{}",
        if link.starts_with('/') {
            link.to_string()
        } else {
            format!("/{link}")
        }
    ))
}

fn status_color(colors: &freecamp_core::config::StatusColors, role: &str) -> Color32 {
    let c = match role {
        "yellow" => colors.yellow,
        "red" => colors.red,
        "blue" => colors.blue,
        "green" => colors.green,
        "orange" => colors.orange,
        "purple" => colors.purple,
        "pink" => colors.pink,
        _ => colors.neutral,
    };
    theme_color(c)
}

/// Text badge for a row's download state (icons/colours are Stage 3).
fn dl_badge(state: RowDlState, received: u64, total: u64, paused: bool) -> Option<String> {
    match state {
        RowDlState::Idle => None,
        RowDlState::Completed => Some("✓".to_string()),
        RowDlState::Failed => Some("✕".to_string()),
        RowDlState::Paused => Some("❚❚".to_string()),
        RowDlState::Downloading => {
            if paused {
                Some("❚❚".to_string())
            } else if let Some(pct) = received.checked_mul(100).and_then(|n| n.checked_div(total)) {
                Some(format!("{pct}%"))
            } else {
                Some("↓".to_string())
            }
        }
    }
}

fn album_row_ui(
    ui: &mut egui::Ui,
    album: &AlbumRow,
    _row: RowRef,
    columns: Columns,
    highlighted: bool,
    downloading: bool,
    paused: bool,
    icons: &mut HashMap<String, egui::TextureHandle>,
    selection_bg: Color32,
    divider: Color32,
    colors: &freecamp_core::config::StatusColors,
    configured_format: &str,
) -> AlbumRowAction {
    let mut action = AlbumRowAction::default();
    let row_rect = Rect::from_min_size(
        ui.cursor().min,
        egui::vec2(ui.available_width(), ALBUM_ROW_H),
    );
    if highlighted {
        ui.painter().rect_filled(row_rect, 2.0, selection_bg);
    }
    let all = album_checked_state(album);
    ui.allocate_ui_with_layout(
        egui::vec2(ui.available_width(), ALBUM_ROW_H),
        Layout::left_to_right(Align::Center),
        |ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            ui.allocate_ui_with_layout(
                egui::vec2(CHECK_W, ALBUM_ROW_H),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.add_space(2.0);
                    let resp = tri_checkbox(ui, all, !downloading);
                    if resp.clicked() {
                        action.toggle_album = Some(all != TriState::Checked);
                    }
                },
            );
            if clickable_table_cell(
                ui,
                columns.year,
                ALBUM_ROW_H,
                &album_year(album),
                false,
                true,
            ) {
                action.clicked_row = true;
            }
            data_gap(ui, ALBUM_ROW_H, divider);
            if clickable_table_cell(ui, columns.artist, ALBUM_ROW_H, &album.artist, false, true) {
                action.clicked_row = true;
            }
            data_gap(ui, ALBUM_ROW_H, divider);
            if clickable_table_cell(ui, columns.album, ALBUM_ROW_H, &album.title, true, true) {
                action.clicked_row = true;
            }
            data_gap(ui, ALBUM_ROW_H, divider);
            ui.allocate_ui_with_layout(
                egui::vec2(columns.title, ALBUM_ROW_H),
                Layout::left_to_right(Align::Center),
                |_ui| {},
            );
            data_gap(ui, ALBUM_ROW_H, divider);
            // Duration: sum over real tracks.
            let total_dur: f64 = album_duration_secs(album);
            let dur_text = if total_dur > 0.0 {
                format_duration(total_dur)
            } else {
                String::new()
            };
            ui.allocate_ui_with_layout(
                egui::vec2(columns.duration, ALBUM_ROW_H),
                Layout::right_to_left(Align::Center),
                |ui| {
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(dur_text)
                            .small()
                            .color(ui.visuals().weak_text_color()),
                    );
                },
            );
            data_gap(ui, ALBUM_ROW_H, divider);
            let ((sr_text, sr_tip), (bd_text, bd_tip)) = album_quality_cells(album);
            let audio_resp = ui.allocate_ui_with_layout(
                egui::vec2(columns.audio, ALBUM_ROW_H),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(audio_compact(&sr_text, &bd_text))
                            .small()
                            .color(ui.visuals().weak_text_color()),
                    );
                },
            );
            audio_resp
                .response
                .on_hover_text(format!("{sr_tip}\n{bd_tip}"));
            data_gap(ui, ALBUM_ROW_H, divider);
            let fmt_text = album_format_label(album, configured_format);
            let fmt_resp = ui.allocate_ui_with_layout(
                egui::vec2(columns.format, ALBUM_ROW_H),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(fmt_text.clone())
                            .small()
                            .color(ui.visuals().weak_text_color()),
                    );
                },
            );
            if !fmt_text.is_empty() {
                let tip = if fmt_text == "MP3-128" {
                    "Preview stream download (128 kbps MP3)"
                } else {
                    "Official download format (Settings)"
                };
                fmt_resp.response.on_hover_text(tip);
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui
                    .button("✕")
                    .on_hover_text("Remove from Free List")
                    .clicked()
                {
                    action.remove = true;
                }
                let expand = if album.expanded {
                    Icon::ChevronDown
                } else {
                    Icon::ChevronRight
                };
                if icon_button(ui, icons, expand, 16.0)
                    .on_hover_text(if album.expanded {
                        "Collapse album"
                    } else {
                        "Expand album"
                    })
                    .clicked()
                {
                    action.toggle_expanded = true;
                }
                // ---- status icons (Stage 3E) ----
                if icon_button_colored(ui, icons, Icon::Link, 15.0, status_color(colors, "yellow"))
                    .on_hover_text(album.url.clone())
                    .clicked()
                {
                    action.open_url = Some(album.url.clone());
                }
                if let Some(icon) = licence_icon(album.licence_kind) {
                    use freecamp_core::model::LicenceKind as LK;
                    let (role, tip) = match album.licence_kind {
                        LK::Copyright => ("red", album_licence_tooltip(album)),
                        LK::CreativeCommons => ("blue", album_licence_tooltip(album)),
                        LK::SeeIndividualTracks | LK::Various => {
                            ("purple", album_licence_tooltip(album))
                        }
                        LK::Unknown => ("neutral", album_licence_tooltip(album)),
                    };
                    let _ = icon_image_colored(ui, icons, icon, 15.0, status_color(colors, role))
                        .on_hover_text(tip);
                }
                let (s_icon, s_role, s_tip) = match album_streaming_state(album) {
                    StreamingState::Available => {
                        (Icon::AudioLines, "green", "Preview streaming available")
                    }
                    StreamingState::Partial => (
                        Icon::AudioLinesX,
                        "orange",
                        "Partial streaming — some tracks unavailable",
                    ),
                    StreamingState::Off => (Icon::AudioLinesOff, "red", "No preview streaming"),
                };
                let _ = icon_image_colored(ui, icons, s_icon, 15.0, status_color(colors, s_role))
                    .on_hover_text(s_tip);
                if let Some(state) = album_acquisition_state(album) {
                    let (icon, role) = acquisition_visual(state);
                    let _ = icon_image_colored(ui, icons, icon, 15.0, status_color(colors, role))
                        .on_hover_text(album_acquisition_tooltip(album, state));
                }
                if album.has_package_artwork {
                    let _ = icon_image_colored(
                        ui,
                        icons,
                        Icon::ImagePlus,
                        15.0,
                        status_color(colors, "purple"),
                    )
                    .on_hover_text("Additional artwork with physical packages");
                }
                if let Some(id) = album.art_id {
                    if icon_button(ui, icons, Icon::Image, 16.0)
                        .on_hover_text("Show cover")
                        .clicked()
                    {
                        action.request_art = Some(id);
                        action.clicked_row = true;
                    }
                }
                if album.tracks.iter().any(|t| t.is_placeholder) {
                    let _ = icon_image(ui, icons, Icon::EyeOff, 15.0)
                        .on_hover_text("Numbering gaps in track listing");
                }
                if album.needs_update {
                    ui.label(RichText::new("↻").small().color(ui.visuals().warn_fg_color));
                }
                if let Some(badge) =
                    dl_badge(album.dl_state, album.dl_received, album.dl_total, paused)
                {
                    let color = match album.dl_state {
                        RowDlState::Failed => ui.visuals().warn_fg_color,
                        RowDlState::Completed => ui.visuals().text_color(),
                        _ => ui.visuals().weak_text_color(),
                    };
                    ui.label(RichText::new(badge).small().color(color));
                }
            });
        },
    );
    action
}

fn acquisition_visual(state: AcquisitionState) -> (Icon, &'static str) {
    match state {
        AcquisitionState::Paid => (Icon::CircleDollarSign, "yellow"),
        AcquisitionState::Free => (Icon::CircleArrowDown, "green"),
        AcquisitionState::Unavailable => (Icon::CircleX, "red"),
        AcquisitionState::PartialUnavailable => (Icon::CircleX, "orange"),
        AcquisitionState::PartialFree => (Icon::CircleArrowDown, "orange"),
    }
}

fn album_licence_tooltip(album: &AlbumRow) -> String {
    use freecamp_core::model::LicenceKind as LK;
    match album.licence_kind {
        LK::Copyright => "Copyright — All Rights Reserved".to_string(),
        LK::CreativeCommons => album
            .license_name
            .clone()
            .map(|n| format!("Creative Commons — {n}"))
            .unwrap_or_else(|| "Creative Commons licence".to_string()),
        LK::SeeIndividualTracks => {
            "Licence differs per track — see individual track licences".to_string()
        }
        LK::Various => "Various licences — see individual track pages".to_string(),
        LK::Unknown => "Licence unknown".to_string(),
    }
}

fn album_acquisition_tooltip(album: &AlbumRow, state: AcquisitionState) -> String {
    let mut tip = match state {
        AcquisitionState::Paid => match (album.price, &album.currency) {
            (Some(p), Some(c)) => format!("Paid download — {p} {c}"),
            (Some(p), None) => format!("Paid download — {p}"),
            _ => "Paid download".to_string(),
        },
        AcquisitionState::Free => "Free / pay-what-you-want download".to_string(),
        AcquisitionState::PartialFree => "Partially available for free download".to_string(),
        AcquisitionState::PartialUnavailable => {
            "Album unavailable as a whole — individual tracks available".to_string()
        }
        AcquisitionState::Unavailable => {
            if album.subscriber_only {
                "Subscriber-only release".to_string()
            } else if album.has_packages {
                "No standalone digital release — physical packages only".to_string()
            } else {
                "Not available for download".to_string()
            }
        }
    };
    if album.is_preorder {
        tip.push_str(" (pre-order)");
    }
    tip
}

fn track_row_ui(
    ui: &mut egui::Ui,
    album: &AlbumRow,
    ti: usize,
    _row: RowRef,
    columns: Columns,
    highlighted: bool,
    downloading: bool,
    paused: bool,
    icons: &mut HashMap<String, egui::TextureHandle>,
    selection_bg: Color32,
    divider: Color32,
    colors: &freecamp_core::config::StatusColors,
    configured_format: &str,
) -> TrackRowAction {
    let mut action = TrackRowAction::default();
    let track = &album.tracks[ti];
    let row_rect = Rect::from_min_size(
        ui.cursor().min,
        egui::vec2(ui.available_width(), TRACK_ROW_H),
    );
    if highlighted {
        ui.painter().rect_filled(row_rect, 2.0, selection_bg);
    }
    let number = format_track_number(track.number, album.tracks.len());
    let title = format!("{number}   {}", track.title);
    let duration = format_duration(track.duration_secs);
    let enabled = !downloading && track.is_available && !track.is_placeholder;
    ui.allocate_ui_with_layout(
        egui::vec2(ui.available_width(), TRACK_ROW_H),
        Layout::left_to_right(Align::Center),
        |ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            ui.allocate_ui_with_layout(
                egui::vec2(CHECK_W, TRACK_ROW_H),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.add_space(6.0);
                    let resp = tri_checkbox(
                        ui,
                        if track.selected {
                            TriState::Checked
                        } else {
                            TriState::Unchecked
                        },
                        enabled,
                    );
                    if resp.clicked() {
                        action.toggle_track = Some(!track.selected);
                    }
                },
            );
            // Year is an album-level fact: blank on track rows.
            ui.allocate_ui_with_layout(
                egui::vec2(columns.year, TRACK_ROW_H),
                Layout::left_to_right(Align::Center),
                |_ui| {},
            );
            data_gap(ui, TRACK_ROW_H, divider);
            // Artist: per-track artist when the payload carries one.
            let artist_text = track
                .artist
                .as_deref()
                .filter(|s| !s.is_empty())
                .unwrap_or(&album.artist);
            if clickable_table_cell(
                ui,
                columns.artist,
                TRACK_ROW_H,
                artist_text,
                false,
                track.is_available,
            ) {
                action.clicked_row = true;
            }
            data_gap(ui, TRACK_ROW_H, divider);
            if clickable_table_cell_colored(
                ui,
                columns.album,
                TRACK_ROW_H,
                &album.title,
                false,
                track.is_available,
                ui.visuals().weak_text_color(),
            ) {
                action.clicked_row = true;
            }
            data_gap(ui, TRACK_ROW_H, divider);
            let color = if track.is_available {
                ui.visuals().text_color()
            } else {
                ui.visuals().weak_text_color()
            };
            if clickable_table_cell_colored(
                ui,
                columns.title,
                TRACK_ROW_H,
                &title,
                false,
                track.is_available,
                color,
            ) {
                action.clicked_row = true;
            }
            data_gap(ui, TRACK_ROW_H, divider);
            ui.allocate_ui_with_layout(
                egui::vec2(columns.duration, TRACK_ROW_H),
                Layout::right_to_left(Align::Center),
                |ui| {
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(duration)
                            .small()
                            .color(ui.visuals().weak_text_color()),
                    );
                },
            );
            data_gap(ui, TRACK_ROW_H, divider);
            let ((sr_text, sr_tip), (bd_text, bd_tip)) = track_quality_cells(track);
            let audio_resp = ui.allocate_ui_with_layout(
                egui::vec2(columns.audio, TRACK_ROW_H),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(audio_compact(&sr_text, &bd_text))
                            .small()
                            .color(ui.visuals().weak_text_color()),
                    );
                },
            );
            audio_resp
                .response
                .on_hover_text(format!("{sr_tip}\n{bd_tip}"));
            data_gap(ui, TRACK_ROW_H, divider);
            let fmt_text = track_format_label(track, configured_format, album.acquisition);
            let fmt_resp = ui.allocate_ui_with_layout(
                egui::vec2(columns.format, TRACK_ROW_H),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(fmt_text.clone())
                            .small()
                            .color(ui.visuals().weak_text_color()),
                    );
                },
            );
            if !fmt_text.is_empty() {
                let tip = if fmt_text == "MP3-128" {
                    "Preview stream download (128 kbps MP3)"
                } else {
                    "Official download format (Settings)"
                };
                fmt_resp.response.on_hover_text(tip);
            }
            // Trailing status icons (placeholders: none, non-interactive).
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if !track.is_placeholder {
                    if let Some(badge) =
                        dl_badge(track.dl_state, track.dl_received, track.dl_total, paused)
                    {
                        let color = match track.dl_state {
                            RowDlState::Failed => ui.visuals().warn_fg_color,
                            RowDlState::Completed => ui.visuals().text_color(),
                            _ => ui.visuals().weak_text_color(),
                        };
                        ui.label(RichText::new(badge).small().color(color));
                    }
                    // Info: only when a separate description actually exists.
                    if track.description_state
                        == freecamp_core::model::DescriptionState::FetchedHasDescription
                    {
                        if let Some(desc) = &track.description {
                            if icon_button_colored(
                                ui,
                                icons,
                                Icon::Info,
                                15.0,
                                status_color(colors, "neutral"),
                            )
                            .on_hover_text("View track description")
                            .clicked()
                            {
                                action.show_info = Some((track.title.clone(), desc.clone()));
                            }
                        }
                    }
                    if track.has_own_cover {
                        let _ = icon_image_colored(
                            ui,
                            icons,
                            Icon::ImageSparkles,
                            15.0,
                            status_color(colors, "pink"),
                        )
                        .on_hover_text("Distinct track artwork");
                    }
                    let (s_icon, s_role, s_tip) = match track_streaming_state(track) {
                        StreamingState::Available => {
                            (Icon::AudioLines, "green", "Preview streaming available")
                        }
                        StreamingState::Partial => (
                            Icon::AudioLinesX,
                            "orange",
                            "Partial streaming availability",
                        ),
                        StreamingState::Off => (Icon::AudioLinesOff, "red", "No preview streaming"),
                    };
                    let _ =
                        icon_image_colored(ui, icons, s_icon, 15.0, status_color(colors, s_role))
                            .on_hover_text(s_tip);
                    if let Some(state) = track_acquisition_state(track) {
                        let (icon, role) = acquisition_visual(state);
                        let tip = match state {
                            AcquisitionState::Free => {
                                "Free / pay-what-you-want download".to_string()
                            }
                            AcquisitionState::Paid
                                if track.can_stream
                                    && !track.official_download.unwrap_or(false) =>
                            {
                                "Preview only — no official track download".to_string()
                            }
                            AcquisitionState::Paid => "Paid download".to_string(),
                            AcquisitionState::Unavailable => {
                                "Not available for download".to_string()
                            }
                            _ => String::new(),
                        };
                        let _ =
                            icon_image_colored(ui, icons, icon, 15.0, status_color(colors, role))
                                .on_hover_text(tip);
                    }
                    if let Some(icon) = licence_icon(track.licence_kind) {
                        use freecamp_core::model::LicenceKind as LK;
                        let role = match track.licence_kind {
                            LK::Copyright => "red",
                            LK::CreativeCommons => "blue",
                            LK::SeeIndividualTracks | LK::Various => "purple",
                            LK::Unknown => "neutral",
                        };
                        let tip = track_licence_tooltip(track);
                        let _ =
                            icon_image_colored(ui, icons, icon, 15.0, status_color(colors, role))
                                .on_hover_text(tip);
                    }
                    if let Some(link) = track
                        .title_link
                        .as_deref()
                        .and_then(|l| absolutize_link(&album.url, l))
                    {
                        if icon_button_colored(
                            ui,
                            icons,
                            Icon::Link,
                            15.0,
                            status_color(colors, "yellow"),
                        )
                        .on_hover_text(link.clone())
                        .clicked()
                        {
                            action.open_url = Some(link);
                        }
                    }
                }
            });
        },
    );
    action
}

fn track_licence_tooltip(t: &TrackRow) -> String {
    use freecamp_core::model::LicenceKind as LK;
    match t.licence_kind {
        LK::Copyright => t
            .copyright_notice
            .clone()
            .map(|n| format!("Copyright — {n}"))
            .unwrap_or_else(|| "Copyright — All Rights Reserved".to_string()),
        LK::CreativeCommons => t
            .license_name
            .clone()
            .map(|n| format!("Creative Commons — {n}"))
            .or_else(|| t.copyright_notice.clone())
            .unwrap_or_else(|| "Creative Commons licence".to_string()),
        LK::SeeIndividualTracks | LK::Various => {
            "Licence differs per track — see this track's page".to_string()
        }
        LK::Unknown => "Licence unknown".to_string(),
    }
}

fn group_header_ui(
    ui: &mut egui::Ui,
    source: &str,
    count: usize,
    expanded: bool,
    icons: &mut HashMap<String, egui::TextureHandle>,
    faint: Color32,
) -> (bool, bool) {
    let mut toggled = false;
    let mut remove = false;
    let rect = Rect::from_min_size(ui.cursor().min, egui::vec2(ui.available_width(), 25.0));
    ui.painter().rect_filled(rect, 2.0, faint);
    ui.allocate_ui_with_layout(
        egui::vec2(ui.available_width(), 25.0),
        Layout::left_to_right(Align::Center),
        |ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            let icon = if expanded {
                Icon::ChevronDown
            } else {
                Icon::ChevronRight
            };
            if icon_button(ui, icons, icon, 15.0)
                .on_hover_text(if expanded {
                    "Collapse source"
                } else {
                    "Expand source"
                })
                .clicked()
            {
                toggled = true;
            }
            let label = ui.add(
                egui::Label::new(RichText::new(source).strong().small())
                    .truncate()
                    .sense(Sense::click()),
            );
            if label.clicked() {
                toggled = true;
            }
            label.on_hover_text(source);
            ui.label(
                RichText::new(format!("{count} release(s)"))
                    .small()
                    .color(ui.visuals().weak_text_color()),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui
                    .button("✕")
                    .on_hover_text("Remove group from Free List")
                    .clicked()
                {
                    remove = true;
                }
            });
        },
    );
    (toggled, remove)
}

/// Framed empty state for catalogue tables (redesign §4.3): explicit
/// panel with title + hint, no fake rows or stray scrollbars.
fn framed_empty_state(ui: &mut egui::Ui, title: &str, hint: &str) {
    let frame = egui::Frame::default()
        .fill(ui.visuals().faint_bg_color)
        .stroke(ui.visuals().widgets.noninteractive.bg_stroke)
        .corner_radius(egui::CornerRadius::same(6))
        .inner_margin(egui::Margin::same(16));
    frame.show(ui, |ui| {
        ui.vertical_centered(|ui| {
            ui.add_space(10.0);
            ui.label(RichText::new(title).strong());
            ui.label(hint);
            ui.add_space(10.0);
        });
    });
}

fn table_label_cell(ui: &mut egui::Ui, width: f32, height: f32, text: &str) {
    ui.allocate_ui_with_layout(
        egui::vec2(width, height),
        Layout::left_to_right(Align::Center),
        |ui| {
            ui.add_space(4.0);
            ui.label(
                RichText::new(text)
                    .size(13.0)
                    .strong()
                    .color(ui.visuals().weak_text_color()),
            );
        },
    );
}

fn clickable_table_cell(
    ui: &mut egui::Ui,
    width: f32,
    height: f32,
    text: &str,
    strong: bool,
    clickable: bool,
) -> bool {
    let color = ui.visuals().text_color();
    clickable_table_cell_colored(ui, width, height, text, strong, clickable, color)
}

fn clickable_table_cell_colored(
    ui: &mut egui::Ui,
    width: f32,
    height: f32,
    text: &str,
    strong: bool,
    clickable: bool,
    color: Color32,
) -> bool {
    let mut rich = RichText::new(text).color(color);
    if strong {
        rich = rich.strong();
    }
    let response = ui
        .allocate_ui_with_layout(
            egui::vec2(width, height),
            Layout::left_to_right(Align::Center),
            |ui| {
                ui.add_space(4.0);
                let mut label = egui::Label::new(rich).truncate();
                if clickable {
                    label = label.sense(Sense::click());
                }
                ui.add(label)
            },
        )
        .inner;
    clickable && response.clicked()
}

fn data_gap(ui: &mut egui::Ui, height: f32, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(COL_GAP, height), Sense::hover());
    ui.painter().vline(
        rect.center().x,
        rect.y_range(),
        egui::Stroke::new(1.0_f32, color),
    );
}

fn column_resize_handle(
    ui: &mut egui::Ui,
    id: &'static str,
    width: &mut f32,
    min_w: f32,
    max_w: f32,
    height: f32,
) -> bool {
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(COL_GAP, height), Sense::click_and_drag());
    if response.hovered() || response.dragged() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
    }
    if response.dragged() {
        let dx = ui.input(|i| i.pointer.delta().x);
        *width = (*width + dx).clamp(min_w, max_w);
    }
    let double_clicked = response.double_clicked();
    let active = response.hovered() || response.dragged();
    let color = if active {
        ui.visuals().selection.bg_fill
    } else {
        ui.visuals().weak_text_color().gamma_multiply(0.45)
    };
    ui.painter().vline(
        rect.center().x,
        rect.y_range(),
        egui::Stroke::new(1.0_f32, color),
    );
    let _ = id;
    double_clicked
}

fn tri_checkbox(ui: &mut egui::Ui, state: TriState, enabled: bool) -> egui::Response {
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, response) = ui.allocate_exact_size(egui::vec2(18.0, 18.0), sense);
    let visuals = ui.style().interact(&response);
    let fill = match state {
        TriState::Checked | TriState::Partial => ui.visuals().selection.bg_fill,
        TriState::Unchecked => visuals.bg_fill,
    };
    let fill = if response.hovered() && enabled {
        shade(fill, 1.12)
    } else {
        fill
    };
    let box_rect = Rect::from_center_size(rect.center(), egui::vec2(16.0, 16.0));
    let painter = ui.painter();
    painter.rect_filled(box_rect, 3.0, fill);
    painter.rect_stroke(
        box_rect,
        3.0,
        egui::Stroke::new(1.0_f32, visuals.bg_stroke.color),
        egui::StrokeKind::Middle,
    );
    let mark_color = if enabled {
        ui.visuals().selection.stroke.color
    } else {
        ui.visuals().weak_text_color()
    };
    match state {
        TriState::Checked => {
            let p = [
                box_rect.left_center() + egui::vec2(3.0, 0.5),
                box_rect.center() + egui::vec2(-1.0, 3.0),
                box_rect.right_center() + egui::vec2(-3.0, -3.0),
            ];
            painter.add(egui::Shape::line(
                p.to_vec(),
                egui::Stroke::new(2.0_f32, mark_color),
            ));
        }
        TriState::Partial => {
            painter.rect_filled(
                Rect::from_center_size(box_rect.center(), egui::vec2(7.0, 7.0)),
                1.0,
                mark_color,
            );
        }
        TriState::Unchecked => {}
    }
    response
}

fn album_checked_state(album: &AlbumRow) -> TriState {
    let available: Vec<bool> = album
        .tracks
        .iter()
        .filter(|t| t.is_available)
        .map(|t| t.selected)
        .collect();
    if available.is_empty() {
        if album.selected {
            TriState::Checked
        } else if album.tracks.iter().any(|t| t.selected) {
            TriState::Partial
        } else {
            TriState::Unchecked
        }
    } else if available.iter().all(|s| *s) {
        TriState::Checked
    } else if available.iter().any(|s| *s) {
        TriState::Partial
    } else {
        TriState::Unchecked
    }
}

fn splitter_interaction(
    ui: &mut egui::Ui,
    id: &'static str,
    rect: Rect,
    horizontal: bool,
) -> egui::Response {
    let response = ui.interact(rect, egui::Id::unique(id), Sense::click_and_drag());
    if response.hovered() || response.dragged() {
        ui.ctx().set_cursor_icon(if horizontal {
            egui::CursorIcon::ResizeHorizontal
        } else {
            egui::CursorIcon::ResizeVertical
        });
    }
    response
}

fn paint_v_splitter(ui: &egui::Ui, rect: Rect, active: bool) {
    let y0 = rect.top() + 4.0;
    let y1 = rect.bottom() - 4.0;
    let mid = rect.center().x;
    let base = ui.visuals().weak_text_color().gamma_multiply(0.6);
    let color = if active {
        ui.visuals().selection.bg_fill
    } else {
        base
    };
    if active {
        ui.painter().rect_filled(
            rect,
            2.0,
            ui.visuals().selection.bg_fill.gamma_multiply(0.22),
        );
    }
    ui.painter()
        .vline(mid, y0..=y1, egui::Stroke::new(1.5_f32, color));
}

fn paint_h_splitter(ui: &egui::Ui, rect: Rect, active: bool) {
    let x0 = rect.left() + 4.0;
    let x1 = rect.right() - 4.0;
    let mid = rect.center().y;
    let base = ui.visuals().weak_text_color().gamma_multiply(0.6);
    let color = if active {
        ui.visuals().selection.bg_fill
    } else {
        base
    };
    if active {
        ui.painter().rect_filled(
            rect,
            2.0,
            ui.visuals().selection.bg_fill.gamma_multiply(0.22),
        );
    }
    ui.painter()
        .hline(x0..=x1, mid, egui::Stroke::new(1.5_f32, color));
}

fn log_color(level: LogLevel, visuals: &egui::Visuals) -> Color32 {
    match level {
        LogLevel::Info => visuals.text_color(),
        LogLevel::Warn => Color32::from_rgb(210, 160, 40),
        LogLevel::Error => Color32::from_rgb(220, 80, 80),
    }
}

/// Exponential smoothing for the displayed download speed. Snaps to
/// exactly zero instead of decaying asymptotically forever.
fn smooth_speed_bps(current: f64, raw: f64) -> f64 {
    let raw = raw.max(0.0);
    let v = current + (raw - current) * 0.18;
    if v < 0.5 {
        0.0
    } else {
        v
    }
}

/// `(value, unit)` for a speed in bytes/sec, e.g. `("1.2", "MiB/s")`.
fn format_speed_parts(bps: f64) -> (String, String) {
    if bps >= 1024.0 * 1024.0 {
        (format!("{:.1}", bps / 1048576.0), "MiB/s".to_string())
    } else if bps >= 1024.0 * 100.0 {
        (format!("{:.0}", bps / 1024.0), "KiB/s".to_string())
    } else if bps >= 1024.0 {
        (format!("{:.1}", bps / 1024.0), "KiB/s".to_string())
    } else if bps > 0.5 {
        (format!("{bps:.0}"), "B/s".to_string())
    } else {
        ("0".to_string(), "B/s".to_string())
    }
}

fn format_speed(bps: f64) -> String {
    let (v, u) = format_speed_parts(bps);
    format!("{v} {u}")
}

/// Normal (non-maximized) window bounds may only be overwritten when
/// the viewport explicitly reports non-maximized state.
fn should_update_normal_bounds(maximized: Option<bool>) -> bool {
    maximized == Some(false)
}

/// Outer window margin: at least 25 logical px at standard widths,
/// tighter on small windows so the panes keep their minimum sizes.
fn outer_pad(total_w: f32) -> f32 {
    if total_w >= 1150.0 {
        25.0
    } else {
        12.0
    }
}

/// Pattern-help visibility across hover / drag / inside-popup states.
/// Scrolling or dragging never dismisses the popup by itself.
fn pattern_tip_should_show(field_hovered: bool, field_dragged: bool, pointer_in_tip: bool) -> bool {
    field_hovered || field_dragged || pointer_in_tip
}

/// Header-click sort transition (foobar2000 style): clicking the
/// active column flips direction; a new column starts ascending,
/// except Year which starts descending (newest first).
fn next_sort(current: SortCol, asc: bool, clicked: SortCol) -> (SortCol, bool) {
    if clicked == current {
        (clicked, !asc)
    } else {
        (clicked, clicked != SortCol::Date)
    }
}

fn format_track_number(number: u32, total: usize) -> String {
    let width = total.max(1).to_string().len();
    format!("{number:0width$}")
}

fn format_duration(secs: f64) -> String {
    if !secs.is_finite() || secs <= 0.0 {
        return String::new();
    }
    let total = secs.round() as u64;
    let h = total / 3600;
    let m = (total % 3600) / 60;
    let s = total % 60;
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

fn fit_aspect(width: f32, height: f32, max_w: f32, max_h: f32) -> Vec2 {
    if width <= 0.0 || height <= 0.0 {
        return egui::vec2(max_w, max_h);
    }
    let scale = (max_w / width).min(max_h / height);
    egui::vec2((width * scale).max(1.0), (height * scale).max(1.0))
}

fn measured_text_width(ui: &mut egui::Ui, text: &str, size: f32) -> f32 {
    ui.fonts_mut(|f| {
        f.layout_no_wrap(
            text.to_owned(),
            egui::FontId::proportional(size),
            Color32::BLACK,
        )
        .size()
        .x
    })
}

fn compute_columns(total: f32, window: &freecamp_core::config::WindowState) -> Columns {
    // Budget: checkbox + Year + Artist + Album + Title + Time +
    // Audio + Format + status icons.
    // All eight data columns keep persisted preferences (shrunk toward
    // minimums under pressure, in a fixed order); leftover slack goes
    // to Title (up to its maximum) so the table fills the pane.
    let fixed = CHECK_W + ICONS_W + COL_GAP * 6.0;
    let available = (total - fixed).max(120.0);
    let mut year = window.col_date_w.clamp(58.0, 240.0);
    let mut artist = window.col_artist_w.clamp(64.0, 420.0);
    let mut album = window.col_album_w.clamp(80.0, 640.0);
    let mut title = window.col_title_w.clamp(90.0, 700.0);
    let mut duration = window.col_duration_w.clamp(54.0, 170.0);
    let mut audio = window.col_audio_w.clamp(58.0, 160.0);
    let mut format = window.col_format_w.clamp(84.0, 240.0);
    let mut excess =
        (year + artist + album + title + duration + audio + format - available).max(0.0);
    for (value, min) in [
        (&mut artist, 64.0f32),
        (&mut year, 58.0),
        (&mut album, 80.0),
        (&mut title, 90.0),
        (&mut audio, 58.0),
        (&mut format, 84.0),
        (&mut duration, 54.0),
    ] {
        let take = (*value - min).min(excess);
        *value -= take;
        excess -= take;
    }
    let used = year + artist + album + title + duration + audio + format;
    let slack = (available - used).max(0.0);
    title += slack.min(700.0 - title);
    Columns {
        year,
        artist,
        album,
        title,
        duration,
        audio,
        format,
    }
}

/// Total duration over real (non-placeholder) tracks.
fn album_duration_secs(a: &AlbumRow) -> f64 {
    a.tracks
        .iter()
        .filter(|t| !t.is_placeholder)
        .map(|t| t.duration_secs.max(0.0))
        .sum()
}

fn compare_albums(a: &AlbumRow, b: &AlbumRow, col: SortCol, asc: bool) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    let ord = match col {
        SortCol::Date => match (a.release_date.is_empty(), b.release_date.is_empty()) {
            (true, false) => Ordering::Greater,
            (false, true) => Ordering::Less,
            _ => a.release_date.cmp(&b.release_date),
        },
        SortCol::Artist => match (a.artist.is_empty(), b.artist.is_empty()) {
            (true, false) => Ordering::Greater,
            (false, true) => Ordering::Less,
            _ => a.artist.to_lowercase().cmp(&b.artist.to_lowercase()),
        },
        SortCol::Title => match (a.title.is_empty(), b.title.is_empty()) {
            (true, false) => Ordering::Greater,
            (false, true) => Ordering::Less,
            _ => a.title.to_lowercase().cmp(&b.title.to_lowercase()),
        },
        SortCol::Duration => {
            let da = album_duration_secs(a);
            let db = album_duration_secs(b);
            match (da > 0.0, db > 0.0) {
                (false, true) => Ordering::Greater,
                (true, false) => Ordering::Less,
                _ => da.partial_cmp(&db).unwrap_or(Ordering::Equal),
            }
        }
    };
    if asc {
        ord
    } else {
        ord.reverse()
    }
}

/// Exact Bandcamp source domain for grouping (host of the source page,
/// falling back to the release URL host).
fn source_domain(source: &str, fallback_url: &str) -> String {
    for cand in [source, fallback_url] {
        if let Some(h) = host_of(cand) {
            return h.to_lowercase();
        }
    }
    "unknown".to_string()
}

fn host_of(u: &str) -> Option<String> {
    let rest = u.split("://").nth(1).unwrap_or(u);
    let host = rest.split(['/', ':', '?', '#']).next()?;
    if host.is_empty() {
        None
    } else {
        Some(host.to_string())
    }
}

/// Visible row window (start, end) for a scroll offset/viewport height,
/// widened by a 30-row buffer on each side (spec: ~20-50 neighbours).
/// Operates on prefix sums so cost is O(log n) regardless of catalogue size.
fn visible_range_in(prefix: &[f32], offset: f32, viewport_h: f32) -> (usize, usize) {
    let rows = prefix.len().saturating_sub(1);
    if rows == 0 {
        return (0, 0);
    }
    let start0 = prefix
        .partition_point(|p| *p <= offset)
        .saturating_sub(1)
        .min(rows - 1);
    let end0 = prefix
        .partition_point(|p| *p < offset + viewport_h)
        .min(rows);
    (start0.saturating_sub(30), (end0 + 30).min(rows))
}

/// Visible window for a uniform-row-height list (Collection view):
/// same 30-row buffer policy as the Free List prefix-sum version.
fn visible_range_uniform(rows: usize, row_h: f32, offset: f32, viewport_h: f32) -> (usize, usize) {
    if rows == 0 || row_h <= 0.0 {
        return (0, 0);
    }
    let start0 = ((offset / row_h).floor() as usize).min(rows - 1);
    let end0 = (((offset + viewport_h) / row_h).ceil() as usize).min(rows);
    (start0.saturating_sub(30), (end0 + 30).min(rows))
}

fn upsert_album(albums: &mut Vec<AlbumRow>, row: AlbumRow) {
    if let Some(existing) = albums
        .iter_mut()
        .find(|a| (a.id != 0 && a.id == row.id) || (!a.url.is_empty() && a.url == row.url))
    {
        if existing.needs_update {
            // Fresh page data replaces the restored representation wholesale
            // (selection/expansion user state is preserved).
            let (expanded, selected) = (existing.expanded, existing.selected);
            *existing = row;
            existing.expanded = expanded;
            existing.selected = selected;
            return;
        }
        if source_rank(&row.source) > source_rank(&existing.source) {
            existing.source = row.source.clone();
        }
        if existing.tracks.is_empty() && !row.tracks.is_empty() {
            existing.tracks = row.tracks;
        }
        return;
    }
    albums.push(row);
}

fn source_rank(source: &str) -> u8 {
    match classify_url(source).kind {
        UrlKind::Music | UrlKind::Band => 3,
        UrlKind::Album => 2,
        UrlKind::Track => 1,
        _ => 0,
    }
}

fn apply_shift_range(selection: &mut Vec<RowRef>, range: &[RowRef], mode: RangeSelection) {
    if mode == RangeSelection::Add {
        for row in range {
            if !selection.contains(row) {
                selection.push(*row);
            }
        }
    } else {
        for row in range {
            if let Some(pos) = selection.iter().position(|r| r == row) {
                selection.remove(pos);
            } else {
                selection.push(*row);
            }
        }
    }
}

fn clamp_window_position(pos: [f32; 2], size: [f32; 2], monitor: [f32; 2]) -> (f32, f32) {
    let x = pos[0].clamp(0.0, (monitor[0] - size[0]).max(0.0));
    let y = pos[1].clamp(0.0, (monitor[1] - size[1]).max(0.0));
    (x, y)
}

fn default_metadata() -> Vec<MetadataField> {
    freecamp_core::config::default_field_order()
        .into_iter()
        .map(|name| MetadataField {
            multiline: name.eq_ignore_ascii_case("comment"),
            name,
            value: String::new(),
        })
        .collect()
}

fn shade(c: Color32, factor: f32) -> Color32 {
    let f = |v: u8| ((v as f32 * factor).clamp(0.0, 255.0)) as u8;
    Color32::from_rgba_unmultiplied(f(c.r()), f(c.g()), f(c.b()), c.a())
}

fn theme_color(c: freecamp_core::config::ThemeColor) -> Color32 {
    Color32::from_rgba_unmultiplied(c.r, c.g, c.b, c.a)
}

fn color_to_hex(c: Color32) -> String {
    format!("#{:02x}{:02x}{:02x}", c.r(), c.g(), c.b())
}

fn log_text(messages: &[(LogLevel, String)]) -> String {
    messages
        .iter()
        .map(|(_, m)| m.as_str())
        .collect::<Vec<_>>()
        .join("\n")
}

fn text_context_menu(_ui: &mut egui::Ui, response: &egui::Response, field: &mut String) {
    text_context_menu_with_default(_ui, response, field, None);
}

fn text_context_menu_with_default(
    _ui: &mut egui::Ui,
    response: &egui::Response,
    field: &mut String,
    default: Option<&str>,
) {
    response.context_menu(|ui| {
        if ui.button("Copy").clicked() {
            ui.ctx().copy_text(field.clone());
            ui.close();
        }
        if ui.button("Paste").clicked() {
            if let Ok(mut clipboard) = arboard::Clipboard::new() {
                if let Ok(text) = clipboard.get_text() {
                    field.push_str(&text);
                }
            }
            ui.close();
        }
        if ui.button("Cut").clicked() {
            ui.ctx().copy_text(field.clone());
            field.clear();
            ui.close();
        }
        if ui.button("Clear").clicked() {
            field.clear();
            ui.close();
        }
        if let Some(default) = default {
            ui.separator();
            if ui.button("Default").clicked() {
                *field = default.to_string();
                ui.close();
            }
        }
    });
}

fn metadata_context_menu(
    ui: &mut egui::Ui,
    index: usize,
    actions: &mut MetaActions,
    has_conflict: bool,
) {
    if ui.button("Add field").clicked() {
        actions.add = true;
        ui.close();
    }
    if ui.button("Remove field").clicked() {
        actions.remove = Some(index);
        ui.close();
    }
    if ui.button("Default").clicked() {
        actions.default = true;
        ui.close();
    }
    if ui.button("Clear value").clicked() {
        actions.clear_value = Some(index);
        ui.close();
    }
    if has_conflict {
        if ui.button("Keep my value").clicked() {
            actions.keep_mine = Some(index);
            ui.close();
        }
        if ui.button("Revert to Bandcamp value").clicked() {
            actions.revert = Some(index);
            ui.close();
        }
    }
}

/// Compact reference shown from the Pattern field.
fn pattern_help_ui(ui: &mut egui::Ui) {
    ui.set_max_width(560.0);
    egui::ScrollArea::vertical()
        .id_salt("pattern_help_scroll")
        .max_height(430.0)
        .auto_shrink([false, false])
        .scroll_bar_visibility(ScrollBarVisibility::VisibleWhenNeeded)
        .show(ui, |ui| {
            ui.heading("Pattern reference");
            ui.label(
                "Freecamp uses foobar2000-style title formatting for the output path. \
                 Text is literal; %field% inserts a tag and $function(...) transforms it.",
            );
            ui.add_space(4.0);
            egui::Grid::new("pattern_tag_help")
                .num_columns(2)
                .striped(true)
                .spacing([10.0, 3.0])
                .show(ui, |ui| {
                    for (tag, text) in [
                        ("%artist%", "Track artist."),
                        (
                            "%album artist%",
                            "Album artist (falls back to track artist).",
                        ),
                        ("%album%", "Album title."),
                        ("%title%", "Track title."),
                        ("%tracknumber%", "Track number; %track% is an alias."),
                        ("%date%", "Release date in the cleaned YYYY-MM-DD form."),
                        ("%year%", "Four-digit release year (empty when unknown)."),
                        ("$upper(...)", "Convert text to upper case."),
                        ("$lower(...)", "Convert text to lower case."),
                        ("$caps(...)", "Capitalise the first letter of each word."),
                        (
                            "$num(n,width)",
                            "Zero-pad an integer to the requested width.",
                        ),
                        ("$pad(text,width)", "Pad text with spaces to a width."),
                        ("$cut(text,length)", "Keep the first characters of text."),
                        ("$left(text,n)", "First n characters."),
                        ("$right(text,n)", "Last n characters."),
                        ("$substr(text,start,len)", "Substring slice."),
                        ("$len(text)", "Character count."),
                        ("$replace(text,a,b,...)", "Replace occurrences."),
                        ("$trim(text)", "Remove surrounding whitespace."),
                        ("$strchr(text,a)", "Find a character."),
                        ("$strcmp(a,b)", "Compare two strings."),
                        ("$add/$sub/$mul/$div/$mod", "Integer arithmetic."),
                        ("$min/$max", "Minimum/maximum of two numbers."),
                        ("$if(cond,then,else)", "Conditional text."),
                        (
                            "$ifgreater(a,b,then,else)",
                            "Numeric comparison conditional.",
                        ),
                        ("$ifequal(a,b,then,else)", "Equality conditional."),
                        ("$and/$or/$not/$xor", "Boolean operations."),
                        ("$meta(field)", "Read an arbitrary tag value."),
                        ("$directory(path,n)", "Directory component of a path."),
                        ("$ext(path)", "File extension."),
                        ("$filename(path)", "File name without extension."),
                        ("$crlf()", "Line break."),
                        ("$tab()", "Tab character."),
                    ] {
                        ui.label(RichText::new(tag).monospace());
                        ui.label(text);
                        ui.end_row();
                    }
                });
            ui.add_space(6.0);
            ui.heading("Usage examples");
            ui.label(RichText::new(freecamp_core::config::Settings::default().pattern).monospace());
            ui.label(RichText::new("$num(%tracknumber%,2) - $caps(%title%)").monospace());
            ui.label(RichText::new("%album artist%/%date-YYYY%/%album%").monospace());
            ui.add_space(6.0);
            ui.heading("Date formatting");
            ui.label(
                "Date tokens start with %date- and end with %. Y means year, M month \
                 and D day. Repeating a letter sets its width: YY is a two-digit year, \
                 YYYY a four-digit year; MM and DD are always two-digit, zero-padded \
                 fields. Examples for 24 October 2023:",
            );
            egui::Grid::new("pattern_date_help")
                .num_columns(2)
                .striped(true)
                .spacing([10.0, 3.0])
                .show(ui, |ui| {
                    for (token, result) in [
                        ("%date-YYYYMMDD%", "20231024"),
                        ("%date-YYMMDD%", "231024"),
                        ("%date-YMD%", "2023-10-24"),
                        ("%date-YYYY-MM-DD%", "2023-10-24"),
                        ("%date-YYYY.MM.DD%", "2023.10.24"),
                    ] {
                        ui.label(RichText::new(token).monospace());
                        ui.label(result);
                        ui.end_row();
                    }
                });
            ui.add_space(6.0);
            ui.heading("Missing values");
            ui.label(
                "Unknown fields and a missing release date resolve to an empty string. \
                 Unknown functions remain as literal text, so a pattern degrades without \
                 breaking the download. Unsupported %date-...% formats are rejected when \
                 saving.",
            );
            ui.add_space(8.0);
            ui.separator();
            ui.label(RichText::new("Refer to foobar2000 formatting syntax").strong());
        });
}

fn buttons_reserve(ui: &egui::Ui, labels: &[&str]) -> f32 {
    let padding = ui.spacing().button_padding.x * 2.0;
    let gap = ui.spacing().item_spacing.x;
    labels
        .iter()
        .map(|label| button_text_width(ui, label) + padding)
        .sum::<f32>()
        + gap * labels.len() as f32
        + 10.0
}

fn button_text_width(ui: &egui::Ui, text: &str) -> f32 {
    ui.fonts_mut(|fonts| {
        fonts
            .layout_no_wrap(
                text.to_owned(),
                egui::FontId::proportional(14.0),
                ui.visuals().text_color(),
            )
            .size()
            .x
    })
}

fn icon_texture(
    ctx: &Context,
    cache: &mut HashMap<String, egui::TextureHandle>,
    icon: Icon,
    color: Color32,
) -> egui::TextureHandle {
    let key = format!("{}|{}", icon, color_to_hex(color));
    if let Some(t) = cache.get(&key) {
        return t.clone();
    }
    let svg = std::str::from_utf8(icon.svg_bytes()).unwrap_or("");
    let image = render_svg_colored(svg, 48.0, color)
        .unwrap_or_else(|| egui::ColorImage::new([1, 1], vec![Color32::TRANSPARENT]));
    let tex = ctx.load_texture(key.clone(), image, egui::TextureOptions::LINEAR);
    cache.insert(key, tex.clone());
    tex
}

fn icon_button(
    ui: &mut egui::Ui,
    cache: &mut HashMap<String, egui::TextureHandle>,
    icon: Icon,
    size: f32,
) -> egui::Response {
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(size + 6.0, size + 6.0), Sense::click());
    if ui.is_rect_visible(rect) {
        let visuals = ui.style().interact(&response);
        if response.hovered() && ui.is_enabled() {
            ui.painter().rect_filled(rect, 4.0, visuals.weak_bg_fill);
        }
        let color = if !ui.is_enabled() {
            ui.visuals().weak_text_color()
        } else {
            visuals.fg_stroke.color
        };
        let tex = icon_texture(ui.ctx(), cache, icon, color);
        let image_rect = Rect::from_center_size(rect.center(), egui::vec2(size, size));
        ui.painter().image(
            tex.id(),
            image_rect,
            Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
            Color32::WHITE,
        );
    }
    response
}

fn icon_image(
    ui: &mut egui::Ui,
    cache: &mut HashMap<String, egui::TextureHandle>,
    icon: Icon,
    size: f32,
) -> egui::Response {
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(size + 6.0, size + 6.0), Sense::hover());
    if ui.is_rect_visible(rect) {
        let color = ui.visuals().weak_text_color();
        let tex = icon_texture(ui.ctx(), cache, icon, color);
        let image_rect = Rect::from_center_size(rect.center(), egui::vec2(size, size));
        ui.painter().image(
            tex.id(),
            image_rect,
            Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
            Color32::WHITE,
        );
    }
    response
}

fn icon_image_colored(
    ui: &mut egui::Ui,
    cache: &mut HashMap<String, egui::TextureHandle>,
    icon: Icon,
    size: f32,
    color: Color32,
) -> egui::Response {
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(size + 6.0, size + 6.0), Sense::hover());
    if ui.is_rect_visible(rect) {
        let tex = icon_texture(ui.ctx(), cache, icon, color);
        let image_rect = Rect::from_center_size(rect.center(), egui::vec2(size, size));
        ui.painter().image(
            tex.id(),
            image_rect,
            Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
            Color32::WHITE,
        );
    }
    response
}

fn icon_button_colored(
    ui: &mut egui::Ui,
    cache: &mut HashMap<String, egui::TextureHandle>,
    icon: Icon,
    size: f32,
    color: Color32,
) -> egui::Response {
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(size + 6.0, size + 6.0), Sense::click());
    if ui.is_rect_visible(rect) {
        if response.hovered() && ui.is_enabled() {
            ui.painter()
                .rect_filled(rect, 4.0, ui.style().interact(&response).weak_bg_fill);
        }
        let tex = icon_texture(ui.ctx(), cache, icon, color);
        let image_rect = Rect::from_center_size(rect.center(), egui::vec2(size, size));
        ui.painter().image(
            tex.id(),
            image_rect,
            Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
            Color32::WHITE,
        );
    }
    response
}

fn render_svg_colored(svg: &str, max_size: f32, color: Color32) -> Option<egui::ColorImage> {
    let svg = svg.replace("currentColor", &color_to_hex(color));
    render_svg(&svg, max_size)
}

fn render_svg(svg: &str, max_size: f32) -> Option<egui::ColorImage> {
    let tree =
        usvg::Tree::from_str(svg, &usvg::Options::default(), &usvg::Resolvers::default()).ok()?;
    let size = tree.size();
    let scale = max_size / size.width().max(size.height()).max(1.0);
    let w = ((size.width() * scale).ceil() as u32).max(1);
    let h = ((size.height() * scale).ceil() as u32).max(1);
    let mut pixmap = resvg::tiny_skia::Pixmap::new(w, h)?;
    resvg::render(
        &tree,
        resvg::tiny_skia::Transform::default(),
        &mut pixmap.as_mut(),
    );
    let mut rgba = Vec::with_capacity((w * h * 4) as usize);
    for px in pixmap.data().as_chunks::<4>().0 {
        rgba.extend_from_slice(px);
    }
    Some(egui::ColorImage::from_rgba_unmultiplied(
        [w as usize, h as usize],
        &rgba,
    ))
}

fn app_icon() -> Option<egui::IconData> {
    let icon = ico::IconDir::read(std::io::Cursor::new(include_bytes!(
        "../../../assets/icons/freecamp_logo.ico"
    )))
    .ok()?;
    let entry = icon
        .entries()
        .iter()
        .max_by_key(|e| (e.width()) * (e.height()))?;
    let image = entry.decode().ok()?;
    let rgba = image.rgba_data().to_vec();
    Some(egui::IconData {
        rgba,
        width: image.width(),
        height: image.height(),
    })
}

fn freecamp_logo_texture(
    ctx: &Context,
    cache: &mut HashMap<String, egui::TextureHandle>,
) -> egui::TextureHandle {
    let key = "freecamp_logo".to_string();
    if let Some(t) = cache.get(&key) {
        return t.clone();
    }
    let image = render_svg(
        include_str!("../../../assets/icons/freecamp_logo.svg"),
        256.0,
    )
    .unwrap_or_else(|| egui::ColorImage::new([1, 1], vec![Color32::TRANSPARENT]));
    let tex = ctx.load_texture(key.clone(), image, egui::TextureOptions::LINEAR);
    cache.insert(key, tex.clone());
    tex
}

fn theme_is_dark(theme: freecamp_core::config::Theme) -> bool {
    matches!(
        theme,
        freecamp_core::config::Theme::Dark
            | freecamp_core::config::Theme::DarkGray
            | freecamp_core::config::Theme::Neutral
    ) || (matches!(theme, freecamp_core::config::Theme::System) && !is_system_light())
}

fn default_download_dir() -> String {
    if cfg!(windows) {
        let profile = std::env::var("USERPROFILE").unwrap_or_else(|_| ".".to_string());
        format!("{profile}\\Downloads")
    } else {
        let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
        format!("{home}/Downloads")
    }
}

fn exe_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|p| p.to_path_buf()))
        .unwrap_or_else(|| PathBuf::from("."))
}

fn is_system_light() -> bool {
    // Default to dark on headless/unknown.
    false
}

fn color_row(
    ui: &mut egui::Ui,
    label: &str,
    slot: &mut Option<freecamp_core::config::ThemeColor>,
    default: Color32,
) {
    ui.horizontal(|ui| {
        ui.label(label);
        let mut c = slot.map(theme_color).unwrap_or(default);
        ui.color_edit_button_srgba(&mut c);
        *slot = Some(freecamp_core::config::ThemeColor {
            r: c.r(),
            g: c.g(),
            b: c.b(),
            a: c.a(),
        });
    });
}

fn status_color_row(ui: &mut egui::Ui, label: &str, slot: &mut freecamp_core::config::ThemeColor) {
    ui.horizontal(|ui| {
        ui.label(label);
        let mut c = theme_color(*slot);
        ui.color_edit_button_srgba(&mut c);
        *slot = freecamp_core::config::ThemeColor {
            r: c.r(),
            g: c.g(),
            b: c.b(),
            a: c.a(),
        };
    });
}

/// Decode downloaded cover bytes into an egui ColorImage (UI thread).
fn decode_cover(bytes: &[u8]) -> Option<egui::ColorImage> {
    let img = image::load_from_memory(bytes).ok()?;
    let rgba = img.to_rgba8();
    let (w, h) = rgba.dimensions();
    Some(egui::ColorImage::from_rgba_unmultiplied(
        [w as usize, h as usize],
        &rgba,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn album(id: u64, date: &str, artist: &str, title: &str) -> AlbumRow {
        AlbumRow {
            id,
            release_date: date.to_string(),
            artist: artist.to_string(),
            title: title.to_string(),
            url: format!("https://example.bandcamp.com/album/{id}"),
            source: format!("https://example.bandcamp.com/album/{id}"),
            ..Default::default()
        }
    }

    #[test]
    fn track_number_width_follows_total_tracks() {
        assert_eq!(format_track_number(1, 8), "1");
        assert_eq!(format_track_number(8, 8), "8");
        assert_eq!(format_track_number(1, 12), "01");
        assert_eq!(format_track_number(12, 12), "12");
        assert_eq!(format_track_number(1, 105), "001");
        assert_eq!(format_track_number(105, 105), "105");
    }

    #[test]
    fn duration_formatting_is_consistent() {
        assert_eq!(format_duration(0.0), "");
        assert_eq!(format_duration(65.0), "1:05");
        assert_eq!(format_duration(3661.0), "1:01:01");
    }

    #[test]
    fn shift_add_keeps_existing_selection() {
        let a = RowRef {
            album: 0,
            track: None,
        };
        let b = RowRef {
            album: 1,
            track: None,
        };
        let c = RowRef {
            album: 2,
            track: None,
        };
        let mut selected = vec![a, c];
        apply_shift_range(&mut selected, &[a, b, c], RangeSelection::Add);
        assert_eq!(selected, vec![a, c, b]);
    }

    #[test]
    fn shift_invert_toggles_range_only() {
        let a = RowRef {
            album: 0,
            track: None,
        };
        let b = RowRef {
            album: 1,
            track: None,
        };
        let c = RowRef {
            album: 2,
            track: None,
        };
        let mut selected = vec![a, c];
        apply_shift_range(&mut selected, &[a, b], RangeSelection::Invert);
        assert_eq!(selected, vec![c, b]);
    }

    #[test]
    fn dedupes_same_release_id_or_url() {
        let mut albums = Vec::new();
        upsert_album(&mut albums, album(1, "2024-01-01", "A", "One"));
        let mut duplicate = album(1, "2024-01-01", "A", "One");
        duplicate.url = "https://other.bandcamp.com/album/one".to_string();
        duplicate.source = "https://example.bandcamp.com/music".to_string();
        upsert_album(&mut albums, duplicate);
        assert_eq!(albums.len(), 1);
        assert_eq!(albums[0].source, "https://example.bandcamp.com/music");
    }

    #[test]
    fn date_sort_puts_newest_first() {
        let a = album(1, "2020-01-01", "A", "Old");
        let b = album(2, "2024-01-01", "B", "New");
        assert_eq!(
            compare_albums(&a, &b, SortCol::Date, false),
            std::cmp::Ordering::Greater
        );
        assert_eq!(
            compare_albums(&a, &b, SortCol::Date, true),
            std::cmp::Ordering::Less
        );
    }

    #[test]
    fn columns_fit_the_minimum_release_pane() {
        // At the 720 px minimum content width every column bottoms out
        // at its minimum (Title absorbs the last slack) and the whole
        // set fits exactly.
        let win = freecamp_core::config::WindowState::default();
        let columns = compute_columns(720.0, &win);
        let used = CHECK_W
            + ICONS_W
            + COL_GAP * 6.0
            + columns.year
            + columns.artist
            + columns.album
            + columns.title
            + columns.duration
            + columns.audio
            + columns.format;
        assert!((used - 720.0).abs() < 0.5, "columns use {used} px");
        assert!(columns.title >= 90.0);
        assert!(columns.duration >= 54.0);
    }

    #[test]
    fn window_position_is_clamped_to_monitor() {
        assert_eq!(
            clamp_window_position([-20.0, 5000.0], [800.0, 600.0], [1920.0, 1080.0]),
            (0.0, 480.0)
        );
    }

    #[test]
    fn metadata_defaults_are_present() {
        let fields = default_metadata();
        assert!(fields.iter().any(|f| f.name == "Artist"));
        assert!(fields.iter().any(|f| f.name == "Comment" && f.multiline));
    }

    #[test]
    fn ui_composes_at_minimum_and_large_sizes() {
        let mut app = FreecampApp::new(
            PathBuf::from("/tmp/freecamp-ui-test.toml"),
            freecamp_core::config::Settings::default(),
            None,
        );
        app.albums.push(AlbumRow {
            id: 1,
            title: "Test album with a fairly long title".into(),
            artist: "Test artist".into(),
            url: "https://example.bandcamp.com/album/test".into(),
            source: "https://example.bandcamp.com/music".into(),
            release_date: "2024-01-01".into(),
            tracks: vec![TrackRow {
                number: 1,
                title: "A track".into(),
                duration_secs: 125.0,
                is_free: false,
                has_free_download: false,
                is_available: true,
                has_own_cover: false,
                art_id: None,
                title_link: None,
                selected: false,
                dl_state: RowDlState::Idle,
                dl_received: 0,
                dl_total: 0,
                is_placeholder: false,
                needs_update: false,
                description: None,
                description_state: freecamp_core::model::DescriptionState::NotFetched,
                licence_kind: freecamp_core::model::LicenceKind::Unknown,
                license_name: None,
                sample_rate_hz: None,
                bit_depth: None,
                sample_rate_source: freecamp_core::model::QualitySource::Unknown,
                bit_depth_source: freecamp_core::model::QualitySource::Unknown,
                artist: None,
                can_stream: true,
                official_download: None,
                unreleased: false,
                copyright_notice: None,
            }],
            expanded: true,
            ..Default::default()
        });
        app.focused_rows.push(RowRef {
            album: 0,
            track: Some(0),
        });
        let ctx = egui::Context::default();
        for size in [egui::vec2(1020.0, 640.0), egui::vec2(1600.0, 900.0)] {
            let raw = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, size)),
                ..Default::default()
            };
            ctx.begin_pass(raw);
            ctx.root_ui(|ui| {
                app.bottom_panel_ui(ui, Color32::from_rgb(46, 160, 90), Color32::RED);
                app.main_workspace_ui(ui, Color32::from_rgb(46, 160, 90));
            });
            let mut output = ctx.end_pass();
            output.textures_delta.clear();
        }
    }
    #[test]
    fn sidebar_layout_edits_stage_into_draft_only() {
        let mut app = FreecampApp::new(
            PathBuf::from("/tmp/freecamp-draft-test.toml"),
            freecamp_core::config::Settings::default(),
            None,
        );
        let active_before = app.settings.tags.field_order.clone();
        app.metadata.push(MetadataField {
            name: "CustomField".into(),
            value: String::new(),
            multiline: false,
        });
        app.stage_metadata_layout();
        // Active settings untouched until Apply; draft carries the change.
        assert_eq!(app.settings.tags.field_order, active_before);
        let draft = app.settings_draft.as_ref().expect("draft staged");
        assert!(draft.tags.field_order.iter().any(|f| f == "CustomField"));
        // Footer-style edits also land in the draft, not active settings.
        app.edit_settings().pattern = "%album%".to_string();
        assert_ne!(app.settings.pattern, "%album%");
        assert_eq!(app.settings_draft.as_ref().unwrap().pattern, "%album%");
    }
    fn test_album(
        title: &str,
        artist: &str,
        url: &str,
        source: &str,
        date: &str,
        tracks: Vec<TrackRow>,
    ) -> AlbumRow {
        AlbumRow {
            id: 0,
            title: title.into(),
            artist: artist.into(),
            url: url.into(),
            source: source.into(),
            release_date: date.into(),
            tracks,
            ..Default::default()
        }
    }

    fn test_track(number: u32, title: &str) -> TrackRow {
        TrackRow {
            number,
            title: title.into(),
            duration_secs: 60.0,
            is_free: false,
            has_free_download: false,
            is_available: true,
            has_own_cover: false,
            art_id: None,
            title_link: None,
            selected: false,
            dl_state: RowDlState::Idle,
            dl_received: 0,
            dl_total: 0,
            is_placeholder: false,
            needs_update: false,
            description: None,
            description_state: freecamp_core::model::DescriptionState::NotFetched,
            licence_kind: freecamp_core::model::LicenceKind::Unknown,
            license_name: None,
            sample_rate_hz: None,
            artist: None,
            can_stream: true,
            official_download: None,
            unreleased: false,
            copyright_notice: None,
            bit_depth: None,
            sample_rate_source: freecamp_core::model::QualitySource::Unknown,
            bit_depth_source: freecamp_core::model::QualitySource::Unknown,
        }
    }

    fn test_app() -> FreecampApp {
        FreecampApp::new(
            PathBuf::from("/tmp/freecamp-stage2-test.toml"),
            freecamp_core::config::Settings::default(),
            None,
        )
    }

    #[test]
    fn domain_extraction_cases() {
        assert_eq!(
            source_domain("https://Author.Bandcamp.com/music", "https://x/album/y"),
            "author.bandcamp.com"
        );
        assert_eq!(
            source_domain("", "https://label.bandcamp.com:8443/album/z?x=1"),
            "label.bandcamp.com"
        );
        assert_eq!(source_domain("not-a-url", ""), "not-a-url");
    }

    #[test]
    fn grouping_by_domain_insertion_order_within_group_sort() {
        let mut app = test_app();
        // Interleaved discovery: b, a, b. Default sort = Date desc.
        app.albums.push(test_album(
            "B-old",
            "B",
            "https://b.example.com/album/old",
            "https://b.example.com/music",
            "2020-01-01",
            vec![],
        ));
        app.albums.push(test_album(
            "A-mid",
            "A",
            "https://a.example.com/album/mid",
            "https://a.example.com/album/mid",
            "2021-01-01",
            vec![],
        ));
        app.albums.push(test_album(
            "B-new",
            "B",
            "https://b.example.com/album/new",
            "https://b.example.com/music",
            "2024-01-01",
            vec![],
        ));
        let groups = app.filtered_groups();
        assert_eq!(groups.len(), 2, "grouped by domain, not source URL");
        assert_eq!(
            groups[0].0, "b.example.com",
            "first-seen group first (append order)"
        );
        assert_eq!(groups[1].0, "a.example.com");
        // Within b group: newest first despite discovery order.
        let titles: Vec<&str> = groups[0]
            .1
            .iter()
            .map(|&i| app.albums[i].title.as_str())
            .collect();
        assert_eq!(titles, vec!["B-new", "B-old"]);
    }

    #[test]
    fn free_limit_admission_counts_standalone_and_warns_once() {
        let mut app = test_app();
        app.settings.free.list_limit = 2;
        app.albums.push(test_album(
            "A",
            "A",
            "https://a.example.com/album/a",
            "https://a.example.com/music",
            "2024-01-01",
            vec![],
        ));
        app.standalone_tracks.push((
            test_track(1, "Solo"),
            "https://a.example.com/track/solo".into(),
            false,
        ));
        // Standalone counts as one release: already at the limit.
        assert!(!app.admit_new_release());
        assert!(!app.admit_new_release());
        let warnings = app
            .log
            .iter()
            .filter(|(_, m)| m.contains("Free List limit"))
            .count();
        assert_eq!(warnings, 1, "warned exactly once");
        // Removal frees a slot.
        app.execute_confirm(ConfirmAction::RemoveAlbum {
            url: "https://a.example.com/album/a".into(),
        });
        assert!(app.admit_new_release());
    }

    #[test]
    fn removal_preserves_ledger_and_files() {
        let mut app = test_app();
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("song.flac");
        std::fs::write(&file, b"fLaCdata").unwrap();
        let url = "https://a.example.com/album/gone";
        app.albums.push(test_album(
            "Gone",
            "A",
            url,
            "https://a.example.com/music",
            "2024-01-01",
            vec![test_track(1, "One")],
        ));
        let ledger = app.ledger.clone().expect("ledger open");
        let id = ledger
            .upsert_job(&freecamp_core::ledger::JobSeed {
                kind: "album".into(),
                source_key: url.into(),
                source_url: url.into(),
                format_label: "FLAC".into(),
                dest_final: file.clone(),
                dest_part: freecamp_core::download::part_path(&file),
                etag: None,
                last_modified: None,
                total_size: Some(8),
                state: freecamp_core::ledger::JobState::Downloading,
            })
            .unwrap();
        ledger
            .mark_completed(id, Some("deadbeef"), Some(8))
            .unwrap();
        app.execute_confirm(ConfirmAction::RemoveAlbum { url: url.into() });
        assert!(app.albums.is_empty(), "album removed from catalogue");
        assert!(file.exists(), "downloaded file untouched");
        let row = ledger
            .find_job(url, "FLAC", &file)
            .unwrap()
            .expect("ledger row kept");
        assert_eq!(row.state, freecamp_core::ledger::JobState::Completed);
    }

    #[test]
    fn virtualization_window_is_bounded() {
        let mut app = test_app();
        for n in 0..100 {
            let mut a = test_album(
                &format!("Album {n:03}"),
                "Artist",
                &format!("https://x.example.com/album/{n}"),
                "https://x.example.com/music",
                "2024-01-01",
                vec![test_track(1, "One"), test_track(2, "Two")],
            );
            a.expanded = true;
            app.albums.push(a);
        }
        app.list_version += 1;
        app.ensure_row_cache();
        // 1 group + 100 albums + 200 tracks + gaps: >300 rows.
        assert!(
            app.row_cache.len() > 300,
            "cache rows: {}",
            app.row_cache.len()
        );
        let total_h = *app.row_prefix.last().unwrap();
        let (s0, e0) = visible_range_in(&app.row_prefix, 0.0, 600.0);
        assert_eq!(s0, 0);
        let (s1, e1) = visible_range_in(&app.row_prefix, total_h / 2.0, 600.0);
        assert!(s1 > 0 && e1 <= app.row_cache.len());
        // Window covers viewport (~22 rows) + 30-row buffers, far less than all.
        assert!(e1 - s1 <= 90, "window bounded: {} rows", e1 - s1);
        assert!(e0 - s0 <= 90);
    }

    #[test]
    fn identity_progress_and_artwork_exclusion() {
        let mut app = test_app();
        let url = "https://a.example.com/album/idtest";
        app.albums.push(test_album(
            "ID",
            "A",
            url,
            "https://a.example.com/music",
            "2024-01-01",
            vec![test_track(1, "One"), test_track(2, "Two")],
        ));
        // Artwork completion never increments the track counter.
        app.apply_file_done(url, "#1", true);
        app.apply_file_done(url, "", false);
        assert_eq!(app.dl_files_done, 0);
        // Bytes by stable identity land on track #2 only.
        app.apply_bytes(url, "#2", 500, 1000);
        assert_eq!(app.albums[0].tracks[1].dl_received, 500);
        assert_eq!(app.albums[0].tracks[1].dl_total, 1000);
        assert_eq!(app.albums[0].tracks[1].dl_state, RowDlState::Downloading);
        assert_eq!(app.albums[0].tracks[0].dl_state, RowDlState::Idle);
        // Track completion by identity counts exactly once.
        app.apply_file_done(url, "#2", false);
        assert_eq!(app.dl_files_done, 1);
        assert_eq!(app.albums[0].tracks[1].dl_state, RowDlState::Completed);
        assert_eq!(app.albums[0].tracks[1].dl_received, 1000);
        assert_ne!(app.albums[0].dl_state, RowDlState::Completed);
    }
    #[test]
    fn release_done_matches_by_identity_not_title() {
        let mut app = test_app();
        // Two releases with the SAME title, different identities.
        app.albums.push(test_album(
            "Same Title",
            "A",
            "https://a.example.com/album/one",
            "https://a.example.com/music",
            "2024-01-01",
            vec![test_track(1, "One")],
        ));
        app.albums.push(test_album(
            "Same Title",
            "A",
            "https://a.example.com/album/two",
            "https://a.example.com/music",
            "2024-01-01",
            vec![test_track(1, "One")],
        ));
        assert!(app.apply_release_done("https://a.example.com/album/two"));
        assert_eq!(app.albums[0].dl_state, RowDlState::Idle, "first untouched");
        assert_eq!(
            app.albums[1].dl_state,
            RowDlState::Completed,
            "second completed by identity"
        );
        assert!(!app.apply_release_done("https://a.example.com/album/missing"));
        assert!(!app.apply_release_done(""));
    }

    #[test]
    fn confirm_close_and_escape_semantics_via_resolve() {
        let mut app = test_app();
        let url = "https://a.example.com/album/confirmtest";
        app.albums.push(test_album(
            "CT",
            "A",
            url,
            "https://a.example.com/music",
            "2024-01-01",
            vec![],
        ));
        // No (close/Esc path) with Remember: stores No, removes nothing.
        app.pending_confirm = Some(PendingConfirm {
            slug: "free.remove-release".into(),
            title: "Remove release".into(),
            message: "sure?".into(),
            action: ConfirmAction::RemoveAlbum { url: url.into() },
        });
        app.resolve_confirm(false, true);
        assert_eq!(app.albums.len(), 1, "No must not execute");
        assert!(app.pending_confirm.is_none());
        let ledger = app.ledger.clone().expect("ledger");
        assert_eq!(
            ledger.get_confirm("free.remove-release").unwrap(),
            Some(false)
        );
        // Remembered No: request_confirm stays silent (no dialog, no action).
        app.request_remove_album(url);
        assert!(
            app.pending_confirm.is_none(),
            "remembered No shows no dialog"
        );
        assert_eq!(app.albums.len(), 1);
        // Yes with Remember: stores Yes and executes exactly once.
        app.pending_confirm = Some(PendingConfirm {
            slug: "free.remove-release".into(),
            title: "Remove release".into(),
            message: "sure?".into(),
            action: ConfirmAction::RemoveAlbum { url: url.into() },
        });
        app.resolve_confirm(true, true);
        assert_eq!(app.albums.len(), 0, "Yes executes");
        assert_eq!(
            ledger.get_confirm("free.remove-release").unwrap(),
            Some(true)
        );
        // Remembered Yes: request executes immediately without a dialog.
        app.albums.push(test_album(
            "CT2",
            "A",
            url,
            "https://a.example.com/music",
            "2024-01-01",
            vec![],
        ));
        app.request_remove_album(url);
        assert!(
            app.pending_confirm.is_none(),
            "remembered Yes shows no dialog"
        );
        assert_eq!(app.albums.len(), 0, "remembered Yes executes immediately");
    }

    #[test]
    fn collection_window_is_bounded_for_large_dataset() {
        let (s0, e0) = visible_range_uniform(5000, 24.0, 0.0, 600.0);
        assert_eq!(s0, 0);
        assert!(e0 - s0 <= 90, "top window bounded: {e0}-{s0}");
        let mid = 2500.0 * 24.0;
        let (s1, e1) = visible_range_uniform(5000, 24.0, mid, 600.0);
        assert!(s1 > 0 && e1 <= 5000);
        assert!(e1 - s1 <= 90, "mid window bounded: {e1}-{s1}");
        // Window always covers the viewport rows at that offset.
        assert!(s1 <= 2500 && e1 >= 2525);
        let (s2, e2) = visible_range_uniform(5000, 24.0, 4999.0 * 24.0, 600.0);
        assert_eq!(e2, 5000);
        assert!(s2 < 5000);
        assert_eq!(visible_range_uniform(0, 24.0, 0.0, 600.0), (0, 0));
    }

    #[test]
    fn title_column_widths_sum_to_available() {
        let win = freecamp_core::config::WindowState::default();
        let c = compute_columns(1200.0, &win);
        assert!(c.title > 50.0, "title column has usable width: {}", c.title);
        assert!(c.album > 50.0);
        let total = c.year + c.artist + c.album + c.title + c.duration + c.audio + c.format;
        let available = 1200.0 - CHECK_W - ICONS_W - COL_GAP * 6.0;
        assert!(
            (total - available).abs() < 1.0,
            "columns sum {total} vs {available}"
        );
    }
    #[test]
    fn tri_state_ignores_placeholders() {
        let mut app = test_app();
        let mut album = test_album(
            "T",
            "A",
            "https://a.example.com/album/tri",
            "https://a.example.com/music",
            "2024-01-01",
            vec![
                test_track(1, "One"),
                test_track(2, "Hidden track"),
                test_track(3, "Three"),
            ],
        );
        album.tracks[0].selected = true;
        album.tracks[1].is_placeholder = true;
        album.tracks[1].is_available = false;
        app.albums.push(album);
        assert!(album_checked_state(&app.albums[0]) == TriState::Partial);
        app.set_track_checked(0, 2, true);
        assert!(album_checked_state(&app.albums[0]) == TriState::Checked);
        app.set_track_checked(0, 1, true);
        assert!(!app.albums[0].tracks[1].selected);
    }

    #[test]
    fn click_and_shift_cannot_select_placeholders() {
        let mut app = test_app();
        let mut album = test_album(
            "T",
            "A",
            "https://a.example.com/album/click",
            "https://a.example.com/music",
            "2024-01-01",
            vec![
                test_track(1, "One"),
                test_track(2, "Hidden track"),
                test_track(3, "Three"),
            ],
        );
        album.tracks[1].is_placeholder = true;
        album.tracks[1].is_available = false;
        app.albums.push(album);
        let visible = vec![
            RowRef {
                album: 0,
                track: Some(0),
            },
            RowRef {
                album: 0,
                track: Some(1),
            },
            RowRef {
                album: 0,
                track: Some(2),
            },
        ];
        app.apply_row_click(visible[1], &visible, egui::Modifiers::default());
        assert!(app.focused_rows.is_empty());
        app.settings.range_selection = freecamp_core::config::RangeSelection::Add;
        app.apply_row_click(visible[0], &visible, egui::Modifiers::default());
        let shift = egui::Modifiers {
            shift: true,
            ..Default::default()
        };
        app.apply_row_click(visible[2], &visible, shift);
        assert_eq!(app.focused_rows.len(), 2);
        assert!(app.focused_rows.iter().all(|r| r.track != Some(1)));
    }

    #[test]
    fn placeholder_progress_events_are_ignored() {
        let mut app = test_app();
        let url = "https://a.example.com/album/phprog";
        let mut album = test_album(
            "T",
            "A",
            url,
            "https://a.example.com/music",
            "2024-01-01",
            vec![test_track(1, "One"), test_track(2, "Hidden track")],
        );
        album.tracks[1].is_placeholder = true;
        album.tracks[1].is_available = false;
        app.albums.push(album);
        app.apply_bytes(url, "#2", 500, 1000);
        assert_eq!(app.albums[0].tracks[1].dl_received, 0);
        assert_eq!(app.albums[0].tracks[1].dl_state, RowDlState::Idle);
        app.apply_file_done(url, "#2", false);
        assert_eq!(app.dl_files_done, 0, "placeholder completion never counts");
        assert_eq!(app.albums[0].tracks[1].dl_state, RowDlState::Idle);
    }
    #[test]
    fn track_quality_applies_by_identity_and_skips_placeholders() {
        let mut app = test_app();
        let url = "https://a.example.com/album/q";
        let mut album = test_album(
            "T",
            "A",
            url,
            "https://a.example.com/music",
            "2024-01-01",
            vec![test_track(1, "One"), test_track(2, "Hidden track")],
        );
        album.tracks[1].is_placeholder = true;
        album.tracks[1].is_available = false;
        app.albums.push(album);
        app.apply_track_quality(
            url,
            "#1",
            Some(48000),
            Some(24),
            freecamp_core::model::QualitySource::DownloadedFile,
            freecamp_core::model::QualitySource::DownloadedFile,
        );
        assert_eq!(app.albums[0].tracks[0].sample_rate_hz, Some(48000));
        assert_eq!(app.albums[0].tracks[0].bit_depth, Some(24));
        assert_eq!(
            app.albums[0].tracks[0].sample_rate_source,
            freecamp_core::model::QualitySource::DownloadedFile
        );
        assert_eq!(
            app.albums[0].tracks[0].bit_depth_source,
            freecamp_core::model::QualitySource::DownloadedFile
        );
        // Placeholder identity: untouched.
        app.apply_track_quality(
            url,
            "#2",
            Some(192000),
            Some(24),
            freecamp_core::model::QualitySource::DownloadedFile,
            freecamp_core::model::QualitySource::DownloadedFile,
        );
        assert_eq!(app.albums[0].tracks[1].sample_rate_hz, None);
    }
    fn status_track(mutate: impl Fn(&mut TrackRow)) -> TrackRow {
        let mut t = test_track(1, "One");
        mutate(&mut t);
        t
    }

    #[test]
    fn licence_icon_mapping_all_kinds() {
        use freecamp_core::model::LicenceKind as LK;
        assert_eq!(licence_icon(LK::Copyright), Some(Icon::CircleLetterC));
        assert_eq!(
            licence_icon(LK::CreativeCommons),
            Some(Icon::CreativeCommons)
        );
        assert_eq!(
            licence_icon(LK::SeeIndividualTracks),
            Some(Icon::CircleEllipsis)
        );
        assert_eq!(licence_icon(LK::Various), Some(Icon::CircleEllipsis));
        assert_eq!(
            licence_icon(LK::Unknown),
            None,
            "unknown is never shown as Copyright"
        );
    }

    #[test]
    fn streaming_and_acquisition_are_independent() {
        // Stream-only: streaming available, acquisition NOT free.
        let t = status_track(|t| {
            t.can_stream = true;
            t.official_download = Some(false);
        });
        assert_eq!(track_streaming_state(&t), StreamingState::Available);
        assert_eq!(track_acquisition_state(&t), Some(AcquisitionState::Paid));
        // Official paid, no stream: streaming off, acquisition paid.
        let t2 = status_track(|t| {
            t.can_stream = false;
            t.official_download = Some(true);
        });
        assert_eq!(track_streaming_state(&t2), StreamingState::Off);
        assert_eq!(track_acquisition_state(&t2), Some(AcquisitionState::Paid));
        // Free track: acquisition free regardless of stream.
        let t3 = status_track(|t| {
            t.has_free_download = true;
            t.can_stream = false;
        });
        assert_eq!(track_acquisition_state(&t3), Some(AcquisitionState::Free));
        assert_eq!(track_streaming_state(&t3), StreamingState::Off);
    }

    #[test]
    fn partial_acquisition_states() {
        use freecamp_core::model::AcquisitionKind as AK;
        // Album unavailable as whole, one free track exists.
        let mut a = test_album(
            "T",
            "A",
            "https://a.example.com/album/x",
            "https://a.example.com/music",
            "2024-01-01",
            vec![status_track(|t| t.has_free_download = true)],
        );
        a.acquisition = AK::None;
        assert_eq!(
            album_acquisition_state(&a),
            Some(AcquisitionState::PartialUnavailable)
        );
        // Free album, one track with no audio at all -> partially free.
        let mut b = test_album(
            "T",
            "A",
            "https://a.example.com/album/y",
            "https://a.example.com/music",
            "2024-01-01",
            vec![
                status_track(|t| t.can_stream = true),
                status_track(|t| {
                    t.number = 2;
                    t.can_stream = false;
                }),
            ],
        );
        b.acquisition = AK::Free;
        assert_eq!(
            album_acquisition_state(&b),
            Some(AcquisitionState::PartialFree)
        );
        // Free album, everything streamable -> Free.
        b.tracks[1].can_stream = true;
        assert_eq!(album_acquisition_state(&b), Some(AcquisitionState::Free));
        // Fixed-price album with a streamable track -> Paid (never Free).
        b.acquisition = AK::FixedPrice;
        assert_eq!(album_acquisition_state(&b), Some(AcquisitionState::Paid));
    }

    #[test]
    fn info_indicator_only_when_description_actually_exists() {
        use freecamp_core::model::DescriptionState as DS;
        // Derivation used by the row renderer: show info iff fetched text.
        let shown = |state: DS, desc: Option<&str>| {
            state == DS::FetchedHasDescription && desc.map(|d| !d.is_empty()).unwrap_or(false)
        };
        assert!(shown(DS::FetchedHasDescription, Some("liner notes")));
        assert!(!shown(DS::NotFetched, None));
        assert!(!shown(DS::FetchFailed, None));
        assert!(!shown(DS::FetchedNoDescription, None));
        assert!(!shown(DS::FetchedHasDescription, None));
    }

    #[test]
    fn artwork_indicators_require_real_evidence() {
        let mut a = test_album(
            "T",
            "A",
            "https://a.example.com/album/art",
            "https://a.example.com/music",
            "2024-01-01",
            vec![
                status_track(|t| t.has_own_cover = true),
                status_track(|t| t.number = 2),
            ],
        );
        // image-plus is album-level from package artwork evidence.
        assert!(!a.has_package_artwork);
        a.has_package_artwork = true;
        assert!(a.has_package_artwork);
        // Distinct track artwork flag drives sparkles; absence shows nothing.
        assert!(a.tracks[0].has_own_cover);
        assert!(!a.tracks[1].has_own_cover);
    }

    #[test]
    fn quality_cells_provenance_and_aggregation() {
        use freecamp_core::model::QualitySource as QS;
        // Track-level: preview provenance is labelled as preview.
        let t = status_track(|t| {
            t.sample_rate_hz = Some(44100);
            t.sample_rate_source = QS::PreviewStream;
            t.bit_depth = Some(16);
            t.bit_depth_source = QS::DownloadedFile;
        });
        let ((sr_text, sr_tip), (bd_text, bd_tip)) = track_quality_cells(&t);
        assert_eq!(sr_text, "44.1 kHz");
        assert!(sr_tip.contains("preview stream"), "tip: {sr_tip}");
        assert_eq!(bd_text, "16-bit");
        assert!(bd_tip.contains("downloaded file"), "tip: {bd_tip}");
        // Album: incomplete evidence -> blank (not the known value);
        // differing known -> Mixed; differing sources -> called out.
        let mut a = test_album(
            "T",
            "A",
            "https://a.example.com/album/q",
            "https://a.example.com/music",
            "2024-01-01",
            vec![
                status_track(|t| {
                    t.sample_rate_hz = Some(48000);
                    t.sample_rate_source = QS::DownloadedFile;
                    t.bit_depth = Some(24);
                    t.bit_depth_source = QS::DownloadedFile;
                }),
                status_track(|t| {
                    t.number = 2;
                    t.sample_rate_hz = Some(48000);
                    t.sample_rate_source = QS::PreviewStream;
                    // bit depth unknown on track 2
                }),
            ],
        );
        let ((sr_text, sr_tip), (bd_text, bd_tip)) = album_quality_cells(&a);
        assert_eq!(sr_text, "48 kHz");
        assert!(
            sr_tip.contains("downloaded file") && sr_tip.contains("preview stream"),
            "mixed provenance called out: {sr_tip}"
        );
        assert_eq!(bd_text, "", "incomplete bit-depth evidence stays blank");
        assert!(bd_tip.contains("unknown"));
        // Differing sample rates -> Mixed.
        a.tracks[1].sample_rate_hz = Some(44100);
        let ((sr_text, _), _) = album_quality_cells(&a);
        assert_eq!(sr_text, "Mixed");
    }

    #[test]
    fn download_format_display_rules() {
        use freecamp_core::model::AcquisitionKind as AK;
        let configured = configured_format_label("FLAC");
        // Free album -> configured official format.
        let mut a = test_album(
            "T",
            "A",
            "https://a.example.com/album/f",
            "https://a.example.com/music",
            "2024-01-01",
            vec![status_track(|t| t.has_free_download = true)],
        );
        a.acquisition = AK::Free;
        assert_eq!(album_format_label(&a, &configured), "FLAC");
        // Paid album with streams -> preview MP3-128.
        a.acquisition = AK::FixedPrice;
        a.tracks[0].has_free_download = false;
        a.tracks[0].can_stream = true;
        assert_eq!(album_format_label(&a, &configured), "MP3-128");
        // No acquisition path -> blank.
        a.acquisition = AK::None;
        a.tracks[0].has_free_download = false;
        a.tracks[0].can_stream = false;
        a.tracks[0].is_available = false;
        assert_eq!(album_format_label(&a, &configured), "");
        // Track-level: free -> configured; stream-only -> MP3-128; else blank.
        let free_t = status_track(|t| t.has_free_download = true);
        assert_eq!(
            track_format_label(
                &free_t,
                &configured,
                freecamp_core::model::AcquisitionKind::FixedPrice
            ),
            "FLAC"
        );
        let prev_t = status_track(|t| t.can_stream = true);
        assert_eq!(
            track_format_label(
                &prev_t,
                &configured,
                freecamp_core::model::AcquisitionKind::FixedPrice
            ),
            "MP3-128"
        );
        let dead_t = status_track(|t| {
            t.can_stream = false;
            t.is_available = false;
        });
        assert_eq!(
            track_format_label(
                &dead_t,
                &configured,
                freecamp_core::model::AcquisitionKind::FixedPrice
            ),
            ""
        );
    }

    #[test]
    fn placeholder_rows_have_no_status_or_format() {
        let p = status_track(|t| {
            t.is_placeholder = true;
            t.is_available = false;
            t.can_stream = true; // even bogus evidence must be ignored
            t.official_download = Some(true);
            t.has_free_download = true;
        });
        assert_eq!(track_acquisition_state(&p), None);
        assert_eq!(
            track_format_label(&p, "FLAC", freecamp_core::model::AcquisitionKind::Free),
            ""
        );
        assert_eq!(track_streaming_state(&p), StreamingState::Off);
    }
    #[test]
    fn download_format_fixture_semantics() {
        use freecamp_core::model::AcquisitionKind as AK;
        let configured = "FLAC";
        // S14: no album digital offer, every track individually free.
        // Album cell must be blank (no whole-album path implied).
        let a14 = test_album(
            "S14",
            "VA",
            "https://x/album/s14",
            "https://x/music",
            "2010-01-01",
            vec![status_track(|t| {
                t.has_free_download = true;
                t.can_stream = true;
                t.official_download = Some(true);
            })],
        );
        let mut a14 = a14;
        a14.acquisition = AK::None;
        assert_eq!(album_format_label(&a14, configured), "");
        assert_eq!(
            track_format_label(&a14.tracks[0], configured, a14.acquisition),
            "FLAC"
        );
        // S4+: free (PWYW-0) album, individually paid tracks. Album path is
        // the official free album download (configured format); track rows
        // arrive via that album path but keep Paid acquisition state.
        let mut a4p = test_album(
            "Alter",
            "Lustmord",
            "https://lustmord.bandcamp.com/album/alter",
            "https://lustmord.bandcamp.com/music",
            "2021-01-01",
            vec![status_track(|t| {
                t.can_stream = true;
                t.official_download = Some(true);
            })],
        );
        a4p.acquisition = AK::PayWhatYouWant { min: Some(0.0) };
        assert_eq!(album_format_label(&a4p, configured), "FLAC");
        assert_eq!(
            track_format_label(&a4p.tracks[0], configured, a4p.acquisition),
            "FLAC"
        );
        assert_eq!(
            track_acquisition_state(&a4p.tracks[0]),
            Some(AcquisitionState::Paid),
            "per-track paid state stays independent of the album format"
        );
        // S4++: PWYW-min-13 album; only tracks 12/13 free.
        let mut a4pp = test_album(
            "Slow Walk",
            "MB",
            "https://x/album/s4pp",
            "https://x/music",
            "2013-01-01",
            vec![
                status_track(|t| {
                    t.number = 12;
                    t.has_free_download = true;
                    t.can_stream = true;
                    t.official_download = Some(true);
                }),
                status_track(|t| {
                    t.number = 1;
                    t.can_stream = true;
                    t.official_download = Some(true);
                }),
            ],
        );
        a4pp.acquisition = AK::PayWhatYouWant { min: Some(13.0) };
        assert_eq!(album_format_label(&a4pp, configured), "MP3-128");
        assert_eq!(
            track_format_label(&a4pp.tracks[0], configured, a4pp.acquisition),
            "FLAC"
        );
        assert_eq!(
            track_format_label(&a4pp.tracks[1], configured, a4pp.acquisition),
            "MP3-128"
        );
        // S6: fixed-price album; streamed tracks preview, unstreamed blank.
        let mut a6 = test_album(
            "Sky",
            "TiRa",
            "https://x/album/s6",
            "https://x/music",
            "2015-01-01",
            vec![
                status_track(|t| {
                    t.can_stream = true;
                    t.official_download = Some(false);
                }),
                status_track(|t| {
                    t.number = 2;
                    t.duration_secs = 511.0;
                    t.can_stream = false;
                    t.official_download = Some(false);
                }),
            ],
        );
        a6.acquisition = AK::FixedPrice;
        assert_eq!(album_format_label(&a6, configured), "MP3-128");
        assert_eq!(
            track_format_label(&a6.tracks[0], configured, a6.acquisition),
            "MP3-128"
        );
        assert_eq!(
            track_format_label(&a6.tracks[1], configured, a6.acquisition),
            "",
            "duration present but no stream/official path -> blank"
        );
        // S1: PWYW-0 album; streamed tracks arrive via the album download.
        let mut a1 = test_album(
            "Free CC",
            "K",
            "https://x/album/s1",
            "https://x/music",
            "2014-01-01",
            vec![
                status_track(|t| t.can_stream = true),
                status_track(|t| {
                    t.number = 14;
                    t.can_stream = false;
                    t.duration_secs = 0.0;
                }),
            ],
        );
        a1.acquisition = AK::PayWhatYouWant { min: Some(0.0) };
        assert_eq!(album_format_label(&a1, configured), "FLAC");
        assert_eq!(
            track_format_label(&a1.tracks[0], configured, a1.acquisition),
            "FLAC"
        );
        assert_eq!(
            track_format_label(&a1.tracks[1], configured, a1.acquisition),
            ""
        );
    }
    #[test]
    fn tracks_field_derives_real_count_with_override_precedence() {
        let mut app = test_app();
        let url = "https://a.example.com/album/tracks-3b1-isolated";
        let mut album = test_album(
            "T",
            "A",
            url,
            "https://a.example.com/music",
            "2024-01-01",
            vec![
                test_track(1, "One"),
                test_track(2, "Hidden track"),
                test_track(12, "Twelve"),
            ],
        );
        album.tracks[1].is_placeholder = true;
        album.tracks[1].is_available = false;
        app.albums.push(album);
        app.focused_rows = vec![RowRef {
            album: 0,
            track: Some(0),
        }];
        // Shared on-disk test ledger: establish a clean slate first.
        let ledger = app.ledger.clone().expect("ledger");
        for key in ["", "#1", "/track/one"] {
            let _ = ledger.delete_override(url, key, "tracks");
        }
        // Derived: 2 real tracks (placeholder excluded, explicit #12 kept).
        assert_eq!(app.metadata_value("Tracks"), "2");
        // Explicit user override wins over the derivation.
        // track_key_for uses title_link (None here) -> "#1":
        ledger.set_override(url, "#1", "tracks", "2", "99").unwrap();
        assert_eq!(app.metadata_value("Tracks"), "99");
        // Disc/Discs remain empty without explicit evidence.
        assert_eq!(app.metadata_value("Disc"), "");
        assert_eq!(app.metadata_value("Discs"), "");
    }
    fn field_idx(app: &FreecampApp, name: &str) -> usize {
        app.metadata
            .iter()
            .position(|f| f.name.eq_ignore_ascii_case(name))
            .expect("field present")
    }

    /// Seed a real WAV file carrying `tags` plus a completed ledger job
    /// for `src_key`, so GUI file resolution finds it for the track
    /// whose absolutized title_link equals `src_key`.
    fn seed_downloaded_file(
        app: &FreecampApp,
        src_key: &str,
        stem: &str,
        tags: &freecamp_core::tags::TagData,
    ) -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join(format!("{stem}.wav"));
        let mut bytes = Vec::new();
        bytes.extend_from_slice(b"RIFF");
        bytes.extend_from_slice(&44u32.to_le_bytes());
        bytes.extend_from_slice(b"WAVEfmt ");
        bytes.extend_from_slice(&16u32.to_le_bytes());
        bytes.extend_from_slice(&1u16.to_le_bytes());
        bytes.extend_from_slice(&2u16.to_le_bytes());
        bytes.extend_from_slice(&44100u32.to_le_bytes());
        bytes.extend_from_slice(&176400u32.to_le_bytes());
        bytes.extend_from_slice(&4u16.to_le_bytes());
        bytes.extend_from_slice(&16u16.to_le_bytes());
        bytes.extend_from_slice(b"data");
        bytes.extend_from_slice(&8u32.to_le_bytes());
        bytes.extend_from_slice(&[0u8; 8]);
        std::fs::write(&dest, &bytes).unwrap();
        freecamp_core::tags::write_tags(&dest, tags).unwrap();
        let size = std::fs::metadata(&dest).unwrap().len();
        let ledger = app.ledger.clone().expect("ledger");
        let job_id = ledger
            .upsert_job(&freecamp_core::ledger::JobSeed {
                kind: "track".into(),
                source_key: src_key.into(),
                source_url: src_key.into(),
                format_label: "FLAC".into(),
                dest_final: dest.clone(),
                dest_part: freecamp_core::download::part_path(&dest),
                etag: None,
                last_modified: None,
                total_size: Some(size),
                state: freecamp_core::ledger::JobState::Downloading,
            })
            .unwrap();
        ledger.mark_completed(job_id, None, Some(size)).unwrap();
        (dir, dest)
    }

    fn seed_album(app: &mut FreecampApp, url: &str, titles: &[&str]) -> usize {
        let tracks: Vec<TrackRow> = titles
            .iter()
            .enumerate()
            .map(|(i, t)| {
                let mut tr = test_track((i + 1) as u32, t);
                tr.title_link = Some(format!("/track/{}", t.to_lowercase()));
                tr
            })
            .collect();
        app.albums.push(test_album(
            "Alb",
            "The Artist",
            url,
            "https://a.example.com/music",
            "2024-01-01",
            tracks,
        ));
        let idx = app.albums.len() - 1;
        for key in ["", "/track/one", "/track/two", "#1", "#2"] {
            if let Some(l) = &app.ledger {
                for f in ["title", "artist", "genre", "tracks"] {
                    let _ = l.delete_override(url, key, f);
                }
            }
        }
        idx
    }

    #[test]
    fn multidisplay_equal_differing_and_empty_values() {
        let mut app = test_app();
        let ai = seed_album(
            &mut app,
            "https://a.example.com/album/multi1",
            &["Same", "Same"],
        );
        app.focused_rows = vec![
            RowRef {
                album: ai,
                track: Some(0),
            },
            RowRef {
                album: ai,
                track: Some(1),
            },
        ];
        app.refresh_metadata_values();
        let ti = field_idx(&app, "Title");
        assert_eq!(
            app.metadata[ti].value, "Same",
            "equal values show common value"
        );
        app.albums[ai].tracks[1].title = "Different".into();
        app.metadata_focus_sig.clear();
        app.refresh_metadata_values();
        assert_eq!(app.metadata[ti].value, "<multiple values>");
        // Edit buffer never contains the sentinel literally.
        assert_eq!(app.edit_buffer_for(ti), "");
        // All-empty source (Genre) displays empty, not sentinel.
        let gi = field_idx(&app, "Genre");
        assert_eq!(app.metadata[gi].value, "");
        assert_eq!(app.metadata_value("Genre"), "");
    }

    #[test]
    fn sentinel_empty_commit_is_noop_but_value_applies_per_track() {
        let mut app = test_app();
        let url = "https://a.example.com/album/multi2";
        let ai = seed_album(&mut app, url, &["One", "Two"]);
        app.focused_rows = vec![
            RowRef {
                album: ai,
                track: Some(0),
            },
            RowRef {
                album: ai,
                track: Some(1),
            },
        ];
        let ti = field_idx(&app, "Title");
        app.metadata[ti].value = "<multiple values>".into();
        app.editing_metadata = Some(ti);
        app.editing_from_sentinel = true;
        app.edit_buffer = String::new();
        assert!(
            !app.commit_metadata_edit(ti),
            "empty sentinel commit is a no-op"
        );
        let ledger = app.ledger.clone().unwrap();
        assert!(ledger
            .overrides_for_release(url)
            .unwrap()
            .iter()
            .all(|r| r.field != "title"));
        // Non-empty commit applies independently with per-track originals.
        app.metadata[ti].value = "<multiple values>".into();
        app.editing_metadata = Some(ti);
        app.editing_from_sentinel = true;
        app.edit_buffer = "Unified".into();
        assert!(app.commit_metadata_edit(ti));
        let rows = ledger.overrides_for_release(url).unwrap();
        let titles: Vec<_> = rows.iter().filter(|r| r.field == "title").collect();
        assert_eq!(titles.len(), 2);
        assert!(titles.iter().all(|r| r.user_value == "Unified"));
        let originals: Vec<&str> = titles.iter().map(|r| r.original_value.as_str()).collect();
        assert!(
            originals.contains(&"One") && originals.contains(&"Two"),
            "per-track originals: {originals:?}"
        );
    }

    #[test]
    fn explicit_clear_creates_empty_overrides() {
        let mut app = test_app();
        let url = "https://a.example.com/album/clear1";
        let ai = seed_album(&mut app, url, &["One", "Two"]);
        app.focused_rows = vec![
            RowRef {
                album: ai,
                track: Some(0),
            },
            RowRef {
                album: ai,
                track: Some(1),
            },
        ];
        app.clear_metadata_field("Title");
        let ledger = app.ledger.clone().unwrap();
        let rows = ledger.overrides_for_release(url).unwrap();
        let titles: Vec<_> = rows.iter().filter(|r| r.field == "title").collect();
        assert_eq!(titles.len(), 2);
        assert!(titles.iter().all(|r| r.user_value.is_empty()));
        assert_eq!(app.metadata_value("Title"), "", "cleared display");
    }

    #[test]
    fn conflict_keep_mine_and_revert() {
        let mut app = test_app();
        let url = "https://a.example.com/album/conflict1";
        let ai = seed_album(&mut app, url, &["One"]);
        app.focused_rows = vec![RowRef {
            album: ai,
            track: Some(0),
        }];
        let ledger = app.ledger.clone().unwrap();
        // Override recorded when Bandcamp artist was "Old Artist".
        ledger
            .set_override(url, "/track/one", "artist", "Old Artist", "My Artist")
            .unwrap();
        // Bandcamp has since changed the artist.
        app.albums[ai].artist = "New Artist".into();
        let row = RowRef {
            album: ai,
            track: Some(0),
        };
        let conflict = app
            .field_conflict(&app.albums[ai].clone(), &row, "Artist")
            .expect("conflict detected");
        assert_eq!(conflict.0, "Old Artist");
        assert_eq!(conflict.1, "New Artist");
        assert_eq!(conflict.2, "My Artist");
        // Display still shows the user's value (never silently replaced).
        assert_eq!(app.metadata_value("Artist"), "My Artist");
        // Keep mine: original rebased, user value retained, conflict gone.
        app.resolve_field_conflict("Artist", true);
        let rec = ledger
            .get_override_record(url, "/track/one", "artist")
            .unwrap()
            .unwrap();
        assert_eq!(rec.original_value, "New Artist");
        assert_eq!(rec.user_value, "My Artist");
        assert!(app
            .field_conflict(&app.albums[ai].clone(), &row, "Artist")
            .is_none());
        // Re-seed a conflict, then Revert: override deleted, source shown.
        ledger
            .set_override(url, "/track/one", "artist", "Stale", "My Artist")
            .unwrap();
        app.resolve_field_conflict("Artist", false);
        assert!(ledger
            .get_override_record(url, "/track/one", "artist")
            .unwrap()
            .is_none());
        app.metadata_focus_sig.clear();
        assert_eq!(app.metadata_value("Artist"), "New Artist");
    }

    #[test]
    fn album_scope_vs_track_scope_precedence() {
        let mut app = test_app();
        let url = "https://a.example.com/album/scope1";
        let ai = seed_album(&mut app, url, &["One", "Two"]);
        let ledger = app.ledger.clone().unwrap();
        ledger
            .set_override(url, "", "genre", "", "AlbumGenre")
            .unwrap();
        ledger
            .set_override(url, "/track/one", "genre", "", "TrackGenre")
            .unwrap();
        app.focused_rows = vec![RowRef {
            album: ai,
            track: Some(0),
        }];
        assert_eq!(
            app.metadata_value("Genre"),
            "TrackGenre",
            "track scope wins"
        );
        app.focused_rows = vec![RowRef {
            album: ai,
            track: Some(1),
        }];
        assert_eq!(
            app.metadata_value("Genre"),
            "AlbumGenre",
            "album scope applies"
        );
    }

    #[test]
    fn existing_file_edit_uses_atomic_writer_and_failure_keeps_override() {
        let mut app = test_app();
        let url = "https://a.example.com/album/fileedit1";
        let ai = seed_album(&mut app, url, &["One"]);
        app.focused_rows = vec![RowRef {
            album: ai,
            track: Some(0),
        }];
        // Download a real WAV file and seed completed ledger job for it.
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("one.wav");
        {
            let mut bytes = Vec::new();
            bytes.extend_from_slice(b"RIFF");
            bytes.extend_from_slice(&44u32.to_le_bytes());
            bytes.extend_from_slice(b"WAVEfmt ");
            bytes.extend_from_slice(&16u32.to_le_bytes());
            bytes.extend_from_slice(&1u16.to_le_bytes());
            bytes.extend_from_slice(&2u16.to_le_bytes());
            bytes.extend_from_slice(&44100u32.to_le_bytes());
            bytes.extend_from_slice(&176400u32.to_le_bytes());
            bytes.extend_from_slice(&4u16.to_le_bytes());
            bytes.extend_from_slice(&16u16.to_le_bytes());
            bytes.extend_from_slice(b"data");
            bytes.extend_from_slice(&8u32.to_le_bytes());
            bytes.extend_from_slice(&[0u8; 8]);
            std::fs::write(&dest, &bytes).unwrap();
        }
        let seed = freecamp_core::tags::TagData {
            artist: Some("File Artist".into()),
            genre: Some("Jazz".into()),
            ..Default::default()
        };
        freecamp_core::tags::write_tags(&dest, &seed).unwrap();
        let ledger = app.ledger.clone().unwrap();
        let src_key = "https://a.example.com/track/one";
        let job_id = ledger
            .upsert_job(&freecamp_core::ledger::JobSeed {
                kind: "track".into(),
                source_key: src_key.into(),
                source_url: src_key.into(),
                format_label: "FLAC".into(),
                dest_final: dest.clone(),
                dest_part: freecamp_core::download::part_path(&dest),
                etag: None,
                last_modified: None,
                total_size: Some(std::fs::metadata(&dest).unwrap().len()),
                state: freecamp_core::ledger::JobState::Downloading,
            })
            .unwrap();
        ledger
            .mark_completed(job_id, None, Some(std::fs::metadata(&dest).unwrap().len()))
            .unwrap();

        // Edit Artist through the same commit path as the sidebar.
        let ai_idx = field_idx(&app, "Artist");
        app.editing_metadata = Some(ai_idx);
        app.editing_from_sentinel = false;
        app.edit_buffer = "Edited Artist".into();
        assert!(app.commit_metadata_edit(ai_idx));
        let after = freecamp_core::tags::read_tags(&dest).unwrap();
        assert_eq!(after.artist.as_deref(), Some("Edited Artist"));
        assert_eq!(
            after.genre.as_deref(),
            Some("Jazz"),
            "unrelated field preserved"
        );
        // Override persisted independently.
        assert_eq!(
            ledger
                .get_override(url, "/track/one", "artist")
                .unwrap()
                .as_deref(),
            Some("Edited Artist")
        );
        // Second edit: the first rewrite changed the file size; the
        // refreshed ledger size must let the file resolve again.
        app.editing_metadata = Some(ai_idx);
        app.editing_from_sentinel = false;
        app.edit_buffer = "Second Edit With Longer Name".into();
        assert!(app.commit_metadata_edit(ai_idx));
        let after2 = freecamp_core::tags::read_tags(&dest).unwrap();
        assert_eq!(
            after2.artist.as_deref(),
            Some("Second Edit With Longer Name"),
            "repeat existing-file edit resolves after size change"
        );
        let job2 = ledger
            .find_job(src_key, "FLAC", &dest)
            .unwrap()
            .expect("job intact");
        assert_eq!(
            job2.total_size,
            Some(std::fs::metadata(&dest).unwrap().len()),
            "recorded size refreshed after rewrite"
        );
        // Failure path: read-only directory -> atomic write fails, but
        // the override stays saved and the file/job remain intact.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o555)).unwrap();
            app.editing_metadata = Some(ai_idx);
            app.edit_buffer = "Third Edit".into();
            let committed = app.commit_metadata_edit(ai_idx);
            std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o755)).unwrap();
            assert!(committed, "override commit itself succeeds");
            assert_eq!(
                ledger
                    .get_override(url, "/track/one", "artist")
                    .unwrap()
                    .as_deref(),
                Some("Third Edit"),
                "override retained despite file-write failure"
            );
            let still = freecamp_core::tags::read_tags(&dest).unwrap();
            assert_eq!(
                still.artist.as_deref(),
                Some("Second Edit With Longer Name"),
                "file unchanged on failure"
            );
            let job = ledger
                .find_job(src_key, "FLAC", &dest)
                .unwrap()
                .expect("job intact");
            assert_eq!(job.state, freecamp_core::ledger::JobState::Completed);
        }
    }

    #[test]
    fn recovery_gate_blocks_editing_when_backup_corrupt() {
        let mut app = test_app();
        let url = "https://a.example.com/album/recgate1";
        let ai = seed_album(&mut app, url, &["One"]);
        app.focused_rows = vec![RowRef {
            album: ai,
            track: Some(0),
        }];
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("one.wav");
        {
            let mut bytes = Vec::new();
            bytes.extend_from_slice(b"RIFF");
            bytes.extend_from_slice(&44u32.to_le_bytes());
            bytes.extend_from_slice(b"WAVEfmt ");
            bytes.extend_from_slice(&16u32.to_le_bytes());
            bytes.extend_from_slice(&1u16.to_le_bytes());
            bytes.extend_from_slice(&2u16.to_le_bytes());
            bytes.extend_from_slice(&44100u32.to_le_bytes());
            bytes.extend_from_slice(&176400u32.to_le_bytes());
            bytes.extend_from_slice(&4u16.to_le_bytes());
            bytes.extend_from_slice(&16u16.to_le_bytes());
            bytes.extend_from_slice(b"data");
            bytes.extend_from_slice(&8u32.to_le_bytes());
            bytes.extend_from_slice(&[0u8; 8]);
            std::fs::write(&dest, &bytes).unwrap();
        }
        let seed = freecamp_core::tags::TagData {
            artist: Some("File Artist".into()),
            ..Default::default()
        };
        freecamp_core::tags::write_tags(&dest, &seed).unwrap();
        let ledger = app.ledger.clone().unwrap();
        let src_key = "https://a.example.com/track/one";
        let job_id = ledger
            .upsert_job(&freecamp_core::ledger::JobSeed {
                kind: "track".into(),
                source_key: src_key.into(),
                source_url: src_key.into(),
                format_label: "FLAC".into(),
                dest_final: dest.clone(),
                dest_part: freecamp_core::download::part_path(&dest),
                etag: None,
                last_modified: None,
                total_size: Some(std::fs::metadata(&dest).unwrap().len()),
                state: freecamp_core::ledger::JobState::Downloading,
            })
            .unwrap();
        ledger
            .mark_completed(job_id, None, Some(std::fs::metadata(&dest).unwrap().len()))
            .unwrap();
        // Simulate a pending 1177 replacement: dest missing, backup
        // corrupt (hash mismatch), marker present.
        let backup = dir.path().join(".one.wav.freecamp-bak-1");
        std::fs::write(&backup, b"corrupt-not-original").unwrap();
        let orig_hash = freecamp_core::tags::sha256_file(&dest).unwrap();
        let marker = freecamp_core::tags::ReplacementMarker {
            target: dest.clone(),
            replacement: dir.path().join("one.wav.tmp"),
            backup: backup.clone(),
            original_sha256: orig_hash,
            replacement_sha256: "0".repeat(64),
        };
        std::fs::write(
            freecamp_core::tags::replacement_marker_path(&dest),
            format!(
                "{{\"target\":{:?},\"replacement\":{:?},\"backup\":{:?},\"original_sha256\":{:?},\"replacement_sha256\":{:?}}}",
                marker.target.to_string_lossy(),
                marker.replacement.to_string_lossy(),
                marker.backup.to_string_lossy(),
                marker.original_sha256,
                marker.replacement_sha256,
            ),
        )
        .unwrap();
        std::fs::remove_file(&dest).unwrap();
        // Commit an edit: override saved, but file write must be blocked.
        let ai_idx = field_idx(&app, "Artist");
        app.editing_metadata = Some(ai_idx);
        app.edit_buffer = "Should Not Land".into();
        assert!(app.commit_metadata_edit(ai_idx), "override commit succeeds");
        assert_eq!(
            ledger
                .get_override(url, "/track/one", "artist")
                .unwrap()
                .as_deref(),
            Some("Should Not Land"),
            "override retained for retry"
        );
        assert!(!dest.exists(), "unsafe edit blocked; dest not recreated");
        assert_eq!(std::fs::read(&backup).unwrap(), b"corrupt-not-original");
        assert!(freecamp_core::tags::replacement_marker_path(&dest).exists());
    }
    #[test]
    fn custom_field_multi_edit_and_unrelated_track_unchanged() {
        let mut app = test_app();
        let url = "https://a.example.com/album/customtc1";
        let ai = seed_album(&mut app, url, &["One", "Two", "Three"]);
        let ledger = app.ledger.clone().unwrap();
        for key in ["/track/one", "/track/two", "/track/three"] {
            let _ = ledger.delete_override(url, key, "mood");
        }
        app.metadata.push(MetadataField {
            name: "Mood".into(),
            value: "<multiple values>".into(),
            multiline: false,
        });
        let idx = app.metadata.len() - 1;
        app.focused_rows = vec![
            RowRef {
                album: ai,
                track: Some(0),
            },
            RowRef {
                album: ai,
                track: Some(1),
            },
        ];
        app.editing_metadata = Some(idx);
        app.editing_from_sentinel = true;
        app.edit_buffer = "Calm".into();
        assert!(app.commit_metadata_edit(idx));
        assert_eq!(
            ledger
                .get_override(url, "/track/one", "mood")
                .unwrap()
                .as_deref(),
            Some("Calm")
        );
        assert_eq!(
            ledger
                .get_override(url, "/track/two", "mood")
                .unwrap()
                .as_deref(),
            Some("Calm")
        );
        assert!(
            ledger
                .get_override(url, "/track/three", "mood")
                .unwrap()
                .is_none(),
            "unselected track receives no custom override"
        );
    }

    #[test]
    fn unchanged_source_is_clean_override_no_conflict() {
        let mut app = test_app();
        let url = "https://a.example.com/album/cleanov1";
        let ai = seed_album(&mut app, url, &["One"]);
        let ledger = app.ledger.clone().unwrap();
        let _ = ledger.delete_override(url, "/track/one", "artist");
        ledger
            .set_override(url, "/track/one", "artist", "The Artist", "Mine")
            .unwrap();
        let row = RowRef {
            album: ai,
            track: Some(0),
        };
        assert!(
            app.field_conflict(&app.albums[ai].clone(), &row, "Artist")
                .is_none(),
            "source unchanged since recording -> clean override"
        );
        // metadata_value needs focused rows; focus the seeded track.
        app.focused_rows = vec![row];
        assert_eq!(app.metadata_value("Artist"), "Mine");
    }

    #[test]
    fn disc_discs_unknown_and_track_uses_actual_number() {
        let mut app = test_app();
        let url = "https://a.example.com/album/discs1";
        let ai = seed_album(&mut app, url, &["One", "Two"]);
        app.focused_rows = vec![RowRef {
            album: ai,
            track: Some(1),
        }];
        assert_eq!(app.metadata_value("Disc"), "", "no disc evidence -> empty");
        assert_eq!(
            app.metadata_value("Discs"),
            "",
            "no disc-total evidence -> empty"
        );
        assert_eq!(app.metadata_value("Track"), "2", "actual track number");
    }

    #[test]
    fn field_order_merge_preserves_custom_and_rebuild_keeps_standards() {
        let mut settings = freecamp_core::config::Settings::default();
        settings.tags.field_order = vec!["MyCustom".into(), "Year".into()];
        let mut app = FreecampApp::new(
            PathBuf::from("/tmp/freecamp-4c-merge-test.toml"),
            settings,
            None,
        );
        assert_eq!(
            app.metadata[0].name, "MyCustom",
            "user order preserved first"
        );
        assert_eq!(app.metadata[1].name, "Year", "legacy field preserved");
        for std in STANDARD_FIELDS {
            assert!(
                app.metadata
                    .iter()
                    .any(|f| f.name.eq_ignore_ascii_case(std)),
                "standard field appended: {std}"
            );
        }
        // Rebuild after Settings Apply uses the same merge: standards
        // re-appended, never dropped, even from a minimal stored order.
        app.settings.tags.field_order = vec!["OnlyCustom".into()];
        app.rebuild_metadata_from_settings();
        assert!(app.metadata.iter().any(|f| f.name == "OnlyCustom"));
        for std in STANDARD_FIELDS {
            assert!(
                app.metadata
                    .iter()
                    .any(|f| f.name.eq_ignore_ascii_case(std)),
                "standard field survives rebuild: {std}"
            );
        }
    }
    #[test]
    fn comment_field_not_populated_by_track_description() {
        let mut app = test_app();
        let url = "https://commentsep.example.com/album/x";
        let ai = seed_album(&mut app, url, &["One"]);
        let ledger = app.ledger.clone().unwrap();
        let _ = ledger.delete_override(url, "/track/one", "comment");
        let _ = ledger.delete_override(url, "", "comment");
        app.albums[ai].tracks[0].description = Some("Fetched track notes".into());
        app.albums[ai].tracks[0].description_state =
            freecamp_core::model::DescriptionState::FetchedHasDescription;
        app.focused_rows = vec![RowRef {
            album: ai,
            track: Some(0),
        }];
        assert_eq!(app.metadata_value("Comment"), "");
        let row = RowRef {
            album: ai,
            track: Some(0),
        };
        assert_eq!(
            app.source_value_for(&app.albums[ai].clone(), &row, "Comment"),
            ""
        );
        // The description itself stays available for the description viewer.
        assert_eq!(
            app.albums[ai].tracks[0].description.as_deref(),
            Some("Fetched track notes")
        );
    }

    #[test]
    fn local_file_tags_display_over_bandcamp_with_override_highest() {
        let mut app = test_app();
        let url = "https://filesrc.example.com/album/x";
        let ai = seed_album(&mut app, url, &["One", "Two"]);
        let ledger = app.ledger.clone().unwrap();
        for f in ["artist", "title", "genre", "track", "tracks", "disc"] {
            let _ = ledger.delete_override(url, "/track/one", f);
            let _ = ledger.delete_override(url, "/track/two", f);
            let _ = ledger.delete_override(url, "", f);
        }
        let tags = freecamp_core::tags::TagData {
            artist: Some("File Artist".into()),
            title: Some("File Title".into()),
            genre: Some("Jazz".into()),
            track: Some(7),
            track_total: Some(9),
            ..Default::default()
        };
        let (_dir, _dest) = seed_downloaded_file(
            &app,
            "https://filesrc.example.com/track/one",
            "filesrc-one",
            &tags,
        );
        app.focused_rows = vec![RowRef {
            album: ai,
            track: Some(0),
        }];
        assert_eq!(app.metadata_value("Artist"), "File Artist");
        assert_eq!(app.metadata_value("Title"), "File Title");
        assert_eq!(app.metadata_value("Genre"), "Jazz");
        assert_eq!(app.metadata_value("Track"), "7");
        assert_eq!(app.metadata_value("Tracks"), "9");
        // WAV cannot carry Disc (Stage 4B structured UnsupportedField),
        // so no file disc evidence exists here.
        assert_eq!(app.metadata_value("Disc"), "");
        // Override still outranks the local file tag.
        ledger
            .set_override(url, "/track/one", "artist", "The Artist", "Override Artist")
            .unwrap();
        assert_eq!(app.metadata_value("Artist"), "Override Artist");
        // The sibling track has no resolved file: Bandcamp source shows.
        app.focused_rows = vec![RowRef {
            album: ai,
            track: Some(1),
        }];
        assert_eq!(app.metadata_value("Artist"), "The Artist");
        assert_eq!(app.metadata_value("Title"), "Two");
        let _ = ledger.delete_override(url, "/track/one", "artist");
    }

    #[test]
    fn local_file_comment_preserved_replaced_and_cleared() {
        let mut app = test_app();
        let url = "https://commentfile.example.com/album/x";
        let ai = seed_album(&mut app, url, &["One"]);
        let ledger = app.ledger.clone().unwrap();
        let _ = ledger.delete_override(url, "/track/one", "comment");
        let _ = ledger.delete_override(url, "", "comment");
        let _ = ledger.delete_override(url, "/track/one", "artist");
        let tags = freecamp_core::tags::TagData {
            artist: Some("File Artist".into()),
            comment: Some("Original Comment".into()),
            ..Default::default()
        };
        let (_dir, dest) = seed_downloaded_file(
            &app,
            "https://commentfile.example.com/track/one",
            "commentfile-one",
            &tags,
        );
        app.focused_rows = vec![RowRef {
            album: ai,
            track: Some(0),
        }];
        // Displayed Comment is the file's actual tag.
        assert_eq!(app.metadata_value("Comment"), "Original Comment");
        // Editing another field leaves the file Comment untouched.
        let artist_idx = field_idx(&app, "Artist");
        app.editing_metadata = Some(artist_idx);
        app.editing_from_sentinel = false;
        app.edit_buffer = "Someone Else".into();
        assert!(app.commit_metadata_edit(artist_idx));
        let after = freecamp_core::tags::read_tags(&dest).unwrap();
        assert_eq!(after.comment.as_deref(), Some("Original Comment"));
        // Explicit Comment edit replaces it.
        let comment_idx = field_idx(&app, "Comment");
        app.editing_metadata = Some(comment_idx);
        app.editing_from_sentinel = false;
        app.edit_buffer = "Explicit Comment".into();
        assert!(app.commit_metadata_edit(comment_idx));
        let after = freecamp_core::tags::read_tags(&dest).unwrap();
        assert_eq!(after.comment.as_deref(), Some("Explicit Comment"));
        // Explicit Clear removes it from the file and stores an empty
        // override (source is empty since 4C.1, so this also proves the
        // clear is persisted rather than treated as revert-to-source).
        app.clear_metadata_field("Comment");
        let after = freecamp_core::tags::read_tags(&dest).unwrap();
        assert_eq!(after.comment, None);
        assert_eq!(
            ledger
                .get_override(url, "/track/one", "comment")
                .unwrap()
                .as_deref(),
            Some("")
        );
        assert_eq!(app.metadata_value("Comment"), "");
    }
    #[test]
    fn empty_commit_is_noop_single_whitespace_and_sentinel() {
        // Enter and lost-focus both funnel into commit_metadata_edit
        // (single editor branch); an empty buffer there must never
        // persist or apply anything (Stage 4C.2 cases 1-3).
        let mut app = test_app();
        let url = "https://emptycommit.example.com/album/x";
        let ai = seed_album(&mut app, url, &["One", "Two"]);
        let ledger = app.ledger.clone().unwrap();
        for key in ["/track/one", "/track/two"] {
            let _ = ledger.delete_override(url, key, "title");
        }
        let ti = field_idx(&app, "Title");
        // Single selection, empty buffer.
        app.focused_rows = vec![RowRef {
            album: ai,
            track: Some(0),
        }];
        app.metadata[ti].value = "One".into();
        app.editing_metadata = Some(ti);
        app.editing_from_sentinel = false;
        app.edit_buffer = String::new();
        assert!(!app.commit_metadata_edit(ti), "empty commit is a no-op");
        assert!(
            ledger
                .get_override(url, "/track/one", "title")
                .unwrap()
                .is_none(),
            "no override created by empty buffer"
        );
        assert_eq!(app.metadata_value("Title"), "One");
        assert_eq!(app.metadata[ti].value, "One", "display value untouched");
        // Whitespace-only buffer is likewise no change.
        app.editing_metadata = Some(ti);
        app.edit_buffer = "   ".into();
        assert!(!app.commit_metadata_edit(ti));
        assert!(ledger
            .get_override(url, "/track/one", "title")
            .unwrap()
            .is_none());
        // Sentinel-origin multi-edit: individual values preserved.
        app.focused_rows = vec![
            RowRef {
                album: ai,
                track: Some(0),
            },
            RowRef {
                album: ai,
                track: Some(1),
            },
        ];
        app.metadata[ti].value = "<multiple values>".into();
        app.editing_metadata = Some(ti);
        app.editing_from_sentinel = true;
        app.edit_buffer = String::new();
        assert!(!app.commit_metadata_edit(ti));
        assert!(ledger
            .get_override(url, "/track/one", "title")
            .unwrap()
            .is_none());
        assert!(ledger
            .get_override(url, "/track/two", "title")
            .unwrap()
            .is_none());
        assert_eq!(app.albums[ai].tracks[0].title, "One");
        assert_eq!(app.albums[ai].tracks[1].title, "Two");
        assert_eq!(app.metadata_value("Title"), "<multiple values>");
    }

    #[test]
    fn explicit_clear_stores_empty_override_when_source_empty() {
        // Stage 4C.2 case 4: Clear stores an empty override even when
        // the Bandcamp source is already empty (here Genre: no source,
        // no file). Case 5's download application is proven by the
        // core pipeline test overrides_sentinel_skipped_and_empty_
        // becomes_clear (ledger empty override -> TagData clear).
        let mut app = test_app();
        let url = "https://clearsrc.example.com/album/x";
        let ai = seed_album(&mut app, url, &["One"]);
        let ledger = app.ledger.clone().unwrap();
        for key in ["/track/one", ""] {
            let _ = ledger.delete_override(url, key, "genre");
        }
        app.focused_rows = vec![RowRef {
            album: ai,
            track: Some(0),
        }];
        assert_eq!(app.metadata_value("Genre"), "");
        app.clear_metadata_field("Genre");
        assert_eq!(
            ledger
                .get_override(url, "/track/one", "genre")
                .unwrap()
                .as_deref(),
            Some(""),
            "explicit clear override persisted despite empty source"
        );
        let rec = ledger
            .get_override_record(url, "/track/one", "genre")
            .unwrap()
            .expect("clear override record");
        assert_eq!(rec.original_value, "");
        assert_eq!(rec.user_value, "");
        // A later empty editor commit neither deletes nor alters it.
        let gi = field_idx(&app, "Genre");
        app.editing_metadata = Some(gi);
        app.editing_from_sentinel = false;
        app.edit_buffer = String::new();
        assert!(!app.commit_metadata_edit(gi));
        assert_eq!(
            ledger
                .get_override(url, "/track/one", "genre")
                .unwrap()
                .as_deref(),
            Some("")
        );
    }

    #[test]
    fn revert_removes_clear_override_restoring_file_precedence() {
        // Stage 4C.2 case 6: a clear override that conflicts with a
        // changed Bandcamp source is removed by Revert, after which
        // the normal precedence (override > file tag > source) shows
        // the file tag again.
        let mut app = test_app();
        let url = "https://revertclear.example.com/album/x";
        let ai = seed_album(&mut app, url, &["One"]);
        let ledger = app.ledger.clone().unwrap();
        for key in ["/track/one", ""] {
            let _ = ledger.delete_override(url, key, "title");
        }
        let tags = freecamp_core::tags::TagData {
            title: Some("File Title".into()),
            ..Default::default()
        };
        let (_dir, dest) = seed_downloaded_file(
            &app,
            "https://revertclear.example.com/track/one",
            "revertclear-one",
            &tags,
        );
        app.focused_rows = vec![RowRef {
            album: ai,
            track: Some(0),
        }];
        assert_eq!(app.metadata_value("Title"), "File Title");
        app.clear_metadata_field("Title");
        assert_eq!(
            ledger
                .get_override(url, "/track/one", "title")
                .unwrap()
                .as_deref(),
            Some("")
        );
        assert_eq!(
            freecamp_core::tags::read_tags(&dest).unwrap().title,
            None,
            "clear applied to the existing file"
        );
        assert_eq!(app.metadata_value("Title"), "", "empty override wins");
        // External re-tag of the file, then a Bandcamp title change
        // turns the clear into a conflict (original "One" vs now "Two").
        freecamp_core::tags::write_tags(
            &dest,
            &freecamp_core::tags::TagData {
                title: Some("File Title".into()),
                ..Default::default()
            },
        )
        .unwrap();
        app.file_tag_cache.borrow_mut().clear();
        // The external rewrite changed the size; refresh the recorded
        // size (the strict resolver otherwise rightly refuses it).
        let job = ledger
            .find_job("https://revertclear.example.com/track/one", "FLAC", &dest)
            .unwrap()
            .expect("seeded job");
        ledger
            .set_total_size(job.id, std::fs::metadata(&dest).unwrap().len())
            .unwrap();
        app.albums[ai].tracks[0].title = "Two".into();
        let row = RowRef {
            album: ai,
            track: Some(0),
        };
        let conflict = app
            .field_conflict(&app.albums[ai].clone(), &row, "Title")
            .expect("clear override conflicts after source change");
        assert_eq!(conflict, ("One".into(), "Two".into(), "".into()));
        app.resolve_field_conflict("Title", false);
        assert!(
            ledger
                .get_override(url, "/track/one", "title")
                .unwrap()
                .is_none(),
            "Revert removed the clear override"
        );
        app.metadata_focus_sig.clear();
        assert_eq!(
            app.metadata_value("Title"),
            "File Title",
            "file-tag precedence restored after Revert"
        );
    }
    fn collection_row(account: &str, item_id: u64, title: &str) -> CollectionRow {
        CollectionRow {
            account: account.into(),
            item_id,
            item_type: "album".into(),
            tralbum_id: item_id * 10,
            canonical_url: None,
            title: title.into(),
            artist: None,
            download_url: None,
            tracks: Vec::new(),
            selected: false,
        }
    }

    #[test]
    fn collection_upsert_dedupes_by_stable_identity() {
        let mut rows: Vec<CollectionRow> = Vec::new();
        upsert_collection_row(&mut rows, collection_row("alice", 1, "First"));
        upsert_collection_row(&mut rows, collection_row("alice", 2, "Second"));
        rows[0].selected = true;
        // Repeated fetch event for the same identity: updated in place,
        // position and selection preserved, no duplicate row.
        upsert_collection_row(&mut rows, collection_row("alice", 1, "First (relisted)"));
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].title, "First (relisted)");
        assert!(rows[0].selected, "selection preserved on update");
        assert_eq!(rows[1].title, "Second");
        // Identical titles with different ids stay distinct.
        upsert_collection_row(&mut rows, collection_row("alice", 3, "Second"));
        assert_eq!(rows.len(), 3);
        // Same item id under a different account stays distinct.
        upsert_collection_row(&mut rows, collection_row("bob", 1, "First"));
        assert_eq!(rows.len(), 4);
        assert_eq!(rows[3].account, "bob");
        assert_eq!(rows[0].account, "alice");
    }

    #[test]
    fn collection_view_filter_searches_full_set_not_window() {
        let mut rows: Vec<CollectionRow> = (0..40)
            .map(|i| collection_row("a", 1000 + i, &format!("Title {i}")))
            .collect();
        rows[35].title = "Needle Live".into();
        // The match sits far beyond any first rendered window; the
        // local filter must still find it (full-set search).
        assert_eq!(
            collection_view_indices(&rows, "needle", CollectionSort::Bandcamp),
            vec![35]
        );
        // Artist matches count too, case-insensitively.
        rows[3].artist = Some("Needle Band".into());
        assert_eq!(
            collection_view_indices(&rows, "NEEDLE", CollectionSort::Bandcamp),
            vec![3, 35]
        );
        // Empty filter result: empty index list (UI shows its label).
        assert!(
            collection_view_indices(&rows, "zzzz-no-match", CollectionSort::Bandcamp).is_empty()
        );
        // Local paging window over the full filtered set is pure:
        // scrolling to the match's row lands it in the window range.
        let all = collection_view_indices(&rows, "", CollectionSort::Bandcamp);
        assert_eq!(all.len(), 40);
        let (start, end) = visible_range_uniform(all.len(), 24.0, 35.0 * 24.0, 240.0);
        assert!(
            start <= 35 && 35 < end,
            "row 35 inside window {start}..{end}"
        );
        assert_eq!(all[35], 35);
    }

    #[test]
    fn collection_view_sort_is_permutation_and_bandcamp_is_default_order() {
        let mut rows = vec![
            collection_row("a", 1, "Gamma"),
            collection_row("a", 2, "Alpha"),
            collection_row("a", 3, "Beta"),
        ];
        rows[0].artist = Some("Zed".into());
        rows[1].artist = Some("Amy".into());
        // No user sort: persisted Bandcamp order preserved exactly.
        assert_eq!(
            collection_view_indices(&rows, "", CollectionSort::Bandcamp),
            vec![0, 1, 2]
        );
        assert_eq!(
            collection_view_indices(&rows, "", CollectionSort::TitleAsc),
            vec![1, 2, 0]
        );
        assert_eq!(
            collection_view_indices(&rows, "", CollectionSort::TitleDesc),
            vec![0, 2, 1]
        );
        // Missing artist sorts as empty (first), then title, then index.
        assert_eq!(
            collection_view_indices(&rows, "", CollectionSort::ArtistAsc),
            vec![2, 1, 0]
        );
        // Every ordering is a permutation: nothing lost, nothing duplicated.
        for sort in [
            CollectionSort::Bandcamp,
            CollectionSort::TitleAsc,
            CollectionSort::TitleDesc,
            CollectionSort::ArtistAsc,
        ] {
            let idx = collection_view_indices(&rows, "", sort);
            let set: HashSet<usize> = idx.iter().copied().collect();
            assert_eq!(idx.len(), 3, "{sort:?}");
            assert_eq!(set, HashSet::from([0, 1, 2]), "{sort:?}");
        }
    }

    fn seed_collection_account(
        ledger: &std::sync::Arc<freecamp_core::ledger::Ledger>,
        account: &str,
        items: &[(u64, &str, &str)],
        complete: bool,
    ) {
        use freecamp_core::ledger::{CollectionRef, CollectionTrackRef};
        let epoch = ledger.begin_collection_fetch(account).unwrap();
        let refs: Vec<CollectionRef> = items
            .iter()
            .enumerate()
            .map(|(i, (id, title, artist))| CollectionRef {
                account: account.into(),
                item_id: *id as i64,
                item_type: "album".into(),
                tralbum_id: *id as i64,
                canonical_url: format!("https://x.bandcamp.com/album/rel-{id}"),
                sort_index: i as i64,
                title: (*title).into(),
                artist: (*artist).into(),
                download_exposed: true,
                last_seen_epoch: epoch,
            })
            .collect();
        ledger
            .upsert_collection_batch(account, epoch, &refs)
            .unwrap();
        if let Some((id, _, _)) = items.first() {
            ledger
                .replace_collection_tracks(
                    account,
                    *id as i64,
                    "album",
                    &[CollectionTrackRef {
                        track_id: (*id * 10 + 1) as i64,
                        track_number: 1,
                        title: "Restored Song".into(),
                        artist: "Restored Band".into(),
                        duration_secs: 61.0,
                        formats: "mp3-128".into(),
                        sort_index: 0,
                    }],
                )
                .unwrap();
        }
        if complete {
            ledger.complete_collection_fetch(account, epoch).unwrap();
        }
    }

    #[test]
    fn collection_restores_from_sqlite_in_new_app_instance() {
        // Seed the shared test ledger, then build a NEW app instance:
        // startup restore is local-only (no worker command, no
        // network, no CollectionFetchDone event involved).
        let app = test_app();
        let ledger = app.ledger.clone().expect("ledger open");
        let acct = "restore-5b4-acct";
        seed_collection_account(
            &ledger,
            acct,
            &[(920000001, "Restored Album", "Restored Band")],
            true,
        );
        drop(ledger);
        let app2 = test_app();
        let row = app2
            .collection
            .iter()
            .find(|r| r.account == acct && r.item_id == 920000001)
            .expect("row restored at startup from SQLite");
        assert_eq!(row.title, "Restored Album");
        assert_eq!(row.artist.as_deref(), Some("Restored Band"));
        assert_eq!(row.tracks.len(), 1, "tracklist restored after restart");
        assert_eq!(row.tracks[0].title, "Restored Song");
        assert_eq!(row.tracks[0].number, 1);
        assert_eq!(row.tracks[0].duration_secs, 61.0);
        assert_eq!(row.tracks[0].formats, vec!["mp3-128".to_string()]);
        assert!(
            row.download_url.is_none(),
            "library restores without any signed URL"
        );
    }

    #[test]
    fn collection_reload_preserves_selection_by_identity_not_title() {
        let mut app = test_app();
        let ledger = app.ledger.clone().expect("ledger open");
        let acct = "sel-5b4-acct";
        seed_collection_account(
            &ledger,
            acct,
            &[
                (920000101, "Same Title", "Band A"),
                (920000102, "Same Title", "Band B"),
            ],
            true,
        );
        drop(ledger);
        // Pre-existing GUI rows (same titles): only 102 selected.
        let mut r1 = collection_row(acct, 920000101, "Same Title");
        r1.artist = Some("Band A".into());
        let mut r2 = collection_row(acct, 920000102, "Same Title");
        r2.artist = Some("Band B".into());
        r2.selected = true;
        app.collection = vec![r1, r2];
        // Ledger update renames 101; reload must keep selection on
        // 102 (identity), refresh 101's data, and not duplicate.
        let ledger = app.ledger.clone().expect("ledger open");
        seed_collection_account(
            &ledger,
            acct,
            &[
                (920000101, "Same Title (Updated)", "Band A"),
                (920000102, "Same Title", "Band B"),
            ],
            true,
        );
        drop(ledger);
        app.reload_collection_rows(acct);
        let rows: Vec<&CollectionRow> = app
            .collection
            .iter()
            .filter(|r| r.account == acct)
            .collect();
        assert_eq!(rows.len(), 2, "no duplicates after reload");
        let updated = rows.iter().find(|r| r.item_id == 920000101).unwrap();
        assert_eq!(updated.title, "Same Title (Updated)");
        assert!(!updated.selected, "selection not moved by title match");
        let kept = rows.iter().find(|r| r.item_id == 920000102).unwrap();
        assert!(kept.selected, "selection preserved by stable identity");
    }

    #[test]
    fn collection_incomplete_state_surfaces_and_empty_account_is_clean() {
        let mut app = test_app();
        let ledger = app.ledger.clone().expect("ledger open");
        let acct = "incomplete-5b4-acct";
        seed_collection_account(
            &ledger,
            acct,
            &[(920000201, "Partial Album", "Band P")],
            false,
        );
        drop(ledger);
        app.restore_collection_from_ledger();
        assert!(
            app.collection_incomplete,
            "interrupted enumeration flagged, not presented as complete library"
        );
        assert!(app
            .collection
            .iter()
            .any(|r| r.account == acct && r.item_id == 920000201));
        // Never-seen account: reload is a clean no-op.
        app.reload_collection_rows("never-seen-5b4");
        assert_eq!(
            app.collection
                .iter()
                .filter(|r| r.account == "never-seen-5b4")
                .count(),
            0
        );
    }

    // ---- Stage 5B.5: session snapshot v2 ----

    fn snap_temp_dir() -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let cfg = dir.path().join("config.json");
        (dir, cfg)
    }

    #[test]
    fn snapshot_v2_roundtrip_placeholders_selection_focus_expansion() {
        let (_dir, cfg) = snap_temp_dir();
        let mut app = test_app();
        app.config_path = cfg.clone();
        let ai = seed_album(
            &mut app,
            "https://a.example.com/album/snap1",
            &["One", "Two", "Three"],
        );
        app.albums[ai].tracks[1].is_placeholder = true;
        app.albums[ai].expanded = true;
        app.collapsed_groups.insert("a.example.com".into());
        app.albums[ai].selected = true;
        app.albums[ai].tracks[2].selected = true;
        app.focused_rows = vec![RowRef {
            album: ai,
            track: Some(2),
        }];
        app.focus_anchor = Some(RowRef {
            album: ai,
            track: Some(2),
        });
        let mut solo = test_track(1, "Solo");
        solo.needs_update = true;
        solo.selected = true;
        app.standalone_tracks
            .push((solo, "https://a.example.com/track/solo".into(), true));
        app.write_snapshot();
        assert!(freecamp_core::session::snapshot_path(&cfg).exists());

        // New instance over the same snapshot (simulated crash:
        // no on_exit/shutdown was performed on the first app).
        let mut app2 = test_app();
        app2.config_path = cfg.clone();
        app2.restore_snapshot();
        assert_eq!(app2.albums.len(), 1);
        let restored = &app2.albums[0];
        assert!(restored.tracks[1].is_placeholder, "placeholder restored");
        assert!(restored.expanded, "album expansion restored");
        assert!(
            app2.collapsed_groups.contains("a.example.com"),
            "group collapse restored"
        );
        assert!(restored.selected, "album selection by URL restored");
        assert!(
            restored.tracks[2].selected,
            "track selection by number restored"
        );
        assert_eq!(
            app2.focused_rows,
            vec![RowRef {
                album: 0,
                track: Some(2)
            }],
            "focused_rows actually restored by identity"
        );
        assert_eq!(
            app2.focus_anchor,
            Some(RowRef {
                album: 0,
                track: Some(2)
            })
        );
        assert_eq!(app2.standalone_tracks.len(), 1);
        let (st, _url, st_sel) = &app2.standalone_tracks[0];
        assert!(st.needs_update, "standalone stale marker preserved");
        assert!(st.selected && *st_sel, "standalone selection preserved");
    }

    #[test]
    fn snapshot_v2_restores_view_tab_filter_sort_and_scroll() {
        let (_dir, cfg) = snap_temp_dir();
        let mut app = test_app();
        app.config_path = cfg.clone();
        seed_album(&mut app, "https://a.example.com/album/snap2", &["One"]);
        app.view = CatalogueView::Collection;
        app.settings_tab = SettingsTab::Downloads;
        app.filter = "rock".into();
        app.sort_col = SortCol::Title;
        app.sort_asc = true;
        app.collection_filter = "jazz".into();
        app.collection_sort = CollectionSort::ArtistAsc;
        app.scroll_free_x = 120.0;
        app.scroll_free_y = 340.0;
        app.scroll_collection_y = 56.0;
        app.write_snapshot();

        let mut app2 = test_app();
        app2.config_path = cfg.clone();
        app2.restore_snapshot();
        assert_eq!(app2.view, CatalogueView::Collection);
        assert_eq!(app2.settings_tab, SettingsTab::Downloads);
        assert_eq!(app2.filter, "rock");
        assert_eq!(app2.sort_col, SortCol::Title);
        assert!(app2.sort_asc);
        assert_eq!(app2.collection_filter, "jazz");
        assert_eq!(app2.collection_sort, CollectionSort::ArtistAsc);
        assert_eq!(app2.pending_scroll_free, Some((120.0, 340.0)));
        assert_eq!(app2.pending_scroll_collection, Some(56.0));
    }

    #[test]
    fn empty_free_list_removes_stale_snapshot() {
        let (_dir, cfg) = snap_temp_dir();
        let mut app = test_app();
        app.config_path = cfg.clone();
        seed_album(&mut app, "https://a.example.com/album/snap3", &["One"]);
        app.write_snapshot();
        let snap_path = freecamp_core::session::snapshot_path(&cfg);
        assert!(snap_path.exists());
        app.albums.clear();
        app.standalone_tracks.clear();
        app.write_snapshot();
        assert!(
            !snap_path.exists(),
            "empty Free List deletes the old snapshot"
        );
        let mut app2 = test_app();
        app2.config_path = cfg.clone();
        app2.restore_snapshot();
        assert!(app2.albums.is_empty() && app2.standalone_tracks.is_empty());
    }

    #[test]
    fn snapshot_file_contains_no_signed_url_parameters() {
        let (_dir, cfg) = snap_temp_dir();
        let mut app = test_app();
        app.config_path = cfg.clone();
        seed_album(&mut app, "https://a.example.com/album/snap4", &["One"]);
        app.write_snapshot();
        let text = std::fs::read_to_string(freecamp_core::session::snapshot_path(&cfg)).unwrap();
        for needle in [
            "sig=",
            "payment_id",
            "fsig",
            "bcbits",
            "redownload",
            "token=",
        ] {
            assert!(!text.contains(needle), "snapshot must not contain {needle}");
        }
    }

    #[test]
    fn corrupt_snapshot_preserved_and_app_starts_empty() {
        let (_dir, cfg) = snap_temp_dir();
        let mut app = test_app();
        app.config_path = cfg.clone();
        let snap_path = freecamp_core::session::snapshot_path(&cfg);
        std::fs::write(&snap_path, "garbage {{{").unwrap();
        app.restore_snapshot();
        assert!(
            app.albums.is_empty(),
            "corrupt snapshot: no crash, empty start"
        );
        assert!(!snap_path.exists(), "corrupt file moved aside");
        let preserved: Vec<_> = std::fs::read_dir(cfg.parent().unwrap())
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().to_string())
            .filter(|n| n.contains("broken"))
            .collect();
        assert_eq!(
            preserved.len(),
            1,
            "diagnostic copy preserved: {preserved:?}"
        );
    }

    #[test]
    fn v1_snapshot_file_restores_safely() {
        let (_dir, cfg) = snap_temp_dir();
        let mut app = test_app();
        app.config_path = cfg.clone();
        let v1 = r#"{"version":1,"saved_at":123,"free_list":[{"source_url":"https://a.example.com/album/old1","kind":"album","id":7,"title":"Old","artist":"Old Artist","tracks":[{"number":1,"title":"One","duration_secs":10.0,"is_available":true}],"needs_update":false}],"selection":[{"source_url":"https://a.example.com/album/old1","track_number":null}],"queue_job_ids":[]}"#;
        std::fs::write(freecamp_core::session::snapshot_path(&cfg), v1).unwrap();
        app.restore_snapshot();
        assert_eq!(app.albums.len(), 1);
        assert_eq!(app.albums[0].title, "Old");
        assert!(
            !app.albums[0].tracks[0].is_placeholder,
            "v1 placeholder defaults false"
        );
        assert!(
            app.albums[0].needs_update,
            "v1 albums restore as unverified (legacy behaviour)"
        );
        assert!(app.albums[0].selected);
    }

    #[test]
    fn shutdown_protocol_order_unconfirmed_then_confirmed_then_on_exit() {
        // One sequential scenario (the config target is the shared
        // exe-dir profile path, so mtime assertions must not race
        // parallel shutdown tests — there are none besides this one).
        let (dir, cfg) = snap_temp_dir();
        let mut app = test_app();
        app.config_path = cfg.clone();
        seed_album(&mut app, "https://a.example.com/album/snap5", &["One"]);
        app.write_snapshot();
        let snap_path = freecamp_core::session::snapshot_path(&cfg);
        assert!(snap_path.exists());
        let part = dir.path().join("one.flac.part");
        let side = dir.path().join("one.flac.part.json");
        std::fs::write(&part, b"partial").unwrap();
        std::fs::write(&side, b"{}").unwrap();
        let target = freecamp_core::config::config_path(app.settings.location, &exe_dir());
        // Distinct settings content: `config::save` skips rewriting
        // identical content, so the save must be observable via this
        // marker appearing in the target file only after confirmation.
        app.settings.download_path = "shutdown-marker-5b5".into();
        let target_before = std::fs::read_to_string(&target).ok();

        // Unconfirmed stop: snapshot/.part/sidecar retained, config
        // target untouched (not saved before a confirmed stop).
        app.finish_shutdown(false);
        assert!(
            snap_path.exists(),
            "snapshot retained on unconfirmed shutdown"
        );
        assert!(part.exists() && side.exists(), ".part/sidecar retained");
        match &target_before {
            Some(before) => assert_eq!(
                std::fs::read_to_string(&target).ok().as_deref(),
                Some(before.as_str()),
                "config NOT saved before confirmed stop"
            ),
            None => assert!(!target.exists(), "config NOT created before confirmed stop"),
        }

        // Confirmed stop: config saved first, then snapshot removed.
        app.finish_shutdown(true);
        assert!(
            !snap_path.exists(),
            "snapshot removed only after confirmed stop"
        );
        let saved = std::fs::read_to_string(&target).expect("config target written");
        assert!(
            saved.contains("shutdown-marker-5b5"),
            "config saved on confirmed stop"
        );

        // Full on_exit protocol with the real worker (ack + thread
        // stop): snapshot removed, next launch starts empty.
        app.write_snapshot();
        assert!(snap_path.exists());
        eframe::App::on_exit(&mut app, None);
        assert!(!snap_path.exists(), "normal exit removes snapshot");
        let mut app2 = test_app();
        app2.config_path = cfg.clone();
        app2.restore_snapshot();
        assert!(
            app2.albums.is_empty(),
            "next launch starts with empty Free List"
        );
    }

    #[test]
    fn ledger_jobs_and_part_files_survive_free_list_lifecycle() {
        use freecamp_core::ledger::{JobSeed, JobState};
        let (dir, cfg) = snap_temp_dir();
        let mut app = test_app();
        app.config_path = cfg.clone();
        seed_album(&mut app, "https://a.example.com/album/snap8", &["One"]);
        app.write_snapshot();
        let ledger = app.ledger.clone().expect("ledger open");
        let dest = dir.path().join("one.flac");
        let part = freecamp_core::download::part_path(&dest);
        std::fs::write(&part, b"partial-bytes").unwrap();
        let job_id = ledger
            .upsert_job(&JobSeed {
                kind: "track".into(),
                source_key: "https://a.example.com/track/one".into(),
                source_url: "https://a.example.com/track/one".into(),
                format_label: "FLAC".into(),
                dest_final: dest.clone(),
                dest_part: part.clone(),
                etag: None,
                last_modified: None,
                total_size: Some(10),
                state: JobState::Paused,
            })
            .unwrap();
        // Free List emptied (snapshot removed): ledger job and the
        // .part file are independent of the Free List lifecycle.
        app.albums.clear();
        app.write_snapshot();
        assert!(!freecamp_core::session::snapshot_path(&cfg).exists());
        let row = ledger
            .find_job(
                "https://a.example.com/track/one",
                "FLAC",
                std::path::Path::new(&dest),
            )
            .unwrap()
            .expect("job still in ledger");
        assert_eq!(row.id, job_id);
        assert_eq!(row.state, JobState::Paused);
        assert_eq!(std::fs::read(&part).unwrap(), b"partial-bytes");
    }

    #[test]
    fn collection_view_state_survives_empty_free_list_and_normal_exit() {
        let (_dir, cfg) = snap_temp_dir();
        let mut app = test_app();
        app.config_path = cfg.clone();
        seed_album(&mut app, "https://a.example.com/album/snap9", &["One"]);
        app.write_snapshot();
        assert!(freecamp_core::session::snapshot_path(&cfg).exists());
        // Seed Collection in the ledger and load its rows.
        let ledger = app.ledger.clone().expect("ledger open");
        let acct = "view-5b6-acct";
        seed_collection_account(
            &ledger,
            acct,
            &[(920000301, "View Album", "View Band")],
            true,
        );
        drop(ledger);
        app.reload_collection_rows(acct);
        app.view = CatalogueView::Collection;
        app.collection_filter = "view".into();
        app.collection_sort = CollectionSort::TitleDesc;
        app.scroll_collection_y = 88.0;
        for r in &mut app.collection {
            if r.item_id == 920000301 {
                r.selected = true;
            }
        }
        // Empty the Free List: snapshot file must go, Collection UI
        // state must survive in its own persistent file.
        app.albums.clear();
        app.standalone_tracks.clear();
        app.write_snapshot();
        assert!(
            !freecamp_core::session::snapshot_path(&cfg).exists(),
            "empty Free List removes crash snapshot"
        );
        let view_path = freecamp_core::session::collection_view_path(&cfg);
        assert!(
            view_path.exists(),
            "collection UI state persists independently"
        );
        // Normal (confirmed) exit also retains it.
        app.finish_shutdown(true);
        assert!(
            view_path.exists(),
            "collection UI state survives normal exit"
        );

        // New instance: no snapshot to resurrect a Free List from,
        // Collection restored from SQLite + its own view state.
        let mut app2 = test_app();
        app2.config_path = cfg.clone();
        app2.restore_snapshot();
        app2.restore_collection_from_ledger();
        app2.restore_collection_view_state();
        assert!(app2.albums.is_empty(), "no stale Free List resurrected");
        assert_eq!(app2.view, CatalogueView::Collection);
        assert_eq!(app2.collection_filter, "view");
        assert_eq!(app2.collection_sort, CollectionSort::TitleDesc);
        assert_eq!(app2.pending_scroll_collection, Some(88.0));
        let row = app2
            .collection
            .iter()
            .find(|r| r.account == acct && r.item_id == 920000301)
            .expect("collection row restored from SQLite");
        assert!(row.selected, "collection selection restored by identity");
        assert_eq!(row.tracks.len(), 1, "tracklist restored from SQLite");
    }

    #[test]
    fn restore_free_list_creates_no_jobs_and_leaves_collection_untouched() {
        use freecamp_core::ledger::{JobSeed, JobState};
        let (dir, cfg) = snap_temp_dir();
        let mut app = test_app();
        app.config_path = cfg.clone();
        let url = "https://a.example.com/album/snap10";
        seed_album(&mut app, url, &["One"]);
        app.write_snapshot();
        let ledger = app.ledger.clone().expect("ledger open");
        let dest = dir.path().join("snap10-one.flac");
        let job_id = ledger
            .upsert_job(&JobSeed {
                kind: "track".into(),
                source_key: format!("{url}/track/one"),
                source_url: format!("{url}/track/one"),
                format_label: "FLAC".into(),
                dest_final: dest.clone(),
                dest_part: freecamp_core::download::part_path(&dest),
                etag: None,
                last_modified: None,
                total_size: Some(10),
                state: JobState::Retryable,
            })
            .unwrap();
        let acct = "restore-5b6-acct";
        seed_collection_account(&ledger, acct, &[(920000401, "Keep Album", "Band K")], true);
        let coll_before = ledger.read_collection_items(acct).unwrap().len();
        drop(ledger);

        let mut app2 = test_app();
        app2.config_path = cfg.clone();
        app2.restore_snapshot();
        assert_eq!(app2.albums.len(), 1);
        let ledger = app2.ledger.clone().expect("ledger open");
        let row = ledger
            .find_job(
                &format!("{url}/track/one"),
                "FLAC",
                std::path::Path::new(&dest),
            )
            .unwrap()
            .expect("pre-existing job still there, no duplicate created");
        assert_eq!(row.id, job_id);
        assert_eq!(row.state, JobState::Retryable, "retryable state preserved");
        assert_eq!(
            ledger.read_collection_items(acct).unwrap().len(),
            coll_before,
            "collection membership untouched by Free List restore"
        );
    }

    // ---- Bandcamp account login state (Stage: full auth) ----

    #[test]
    fn startup_with_saved_identity_is_logged_in() {
        let (dir, cfg) = snap_temp_dir();
        freecamp_core::auth::save_identity(dir.path(), "SAVEDID").unwrap();
        let mut app = test_app();
        app.config_path = cfg;
        app.init_auth_state();
        assert_eq!(app.auth_state, worker::AuthState::LoggedIn);
        assert_eq!(app.identity_input, "SAVEDID");
    }

    #[test]
    fn startup_without_identity_is_not_logged_in() {
        let (_dir, cfg) = snap_temp_dir();
        let mut app = test_app();
        app.config_path = cfg;
        app.init_auth_state();
        assert_eq!(app.auth_state, worker::AuthState::NotLoggedIn);
        assert!(app.identity_input.is_empty());
    }

    #[test]
    fn logout_clears_saved_identity_and_fields() {
        let (dir, cfg) = snap_temp_dir();
        freecamp_core::auth::save_identity(dir.path(), "SAVEDID").unwrap();
        let mut app = test_app();
        app.config_path = cfg.clone();
        app.init_auth_state();
        app.login_password = "pw".into();
        app.logout();
        assert_eq!(app.auth_state, worker::AuthState::NotLoggedIn);
        assert!(app.identity_input.is_empty());
        assert!(app.login_password.is_empty());
        assert_eq!(
            freecamp_core::auth::load_identity(dir.path()),
            None,
            "auth.dat removed on logout"
        );
    }

    #[test]
    fn second_login_while_busy_is_rejected() {
        let mut app = test_app();
        app.login_username = "fan".into();
        app.login_password = "pw".into();
        app.auth_state = worker::AuthState::LoggingIn;
        assert!(!app.try_start_login(), "no parallel login attempt");
        app.auth_state = worker::AuthState::CaptchaRequired;
        assert!(!app.try_start_login());
        app.auth_state = worker::AuthState::VerifyingSession;
        assert!(!app.try_start_login());
    }

    #[test]
    fn login_requires_credentials() {
        let mut app = test_app();
        app.auth_state = worker::AuthState::NotLoggedIn;
        assert!(!app.try_start_login());
        app.login_username = "fan".into();
        assert!(!app.try_start_login(), "password required");
    }

    #[test]
    fn successful_login_event_clears_password_and_sets_username() {
        let mut app = test_app();
        app.login_password = "pw".into();
        app.confirm_link_input = "https://bandcamp.com/login_confirmed?id=1".into();
        app.apply_auth_state(worker::AuthState::LoggedIn, Some("testfan".into()), None);
        assert!(app.login_password.is_empty(), "password cleared on success");
        assert!(app.confirm_link_input.is_empty());
        assert_eq!(app.auth_username.as_deref(), Some("testfan"));
        assert_eq!(app.auth_state_label(), "Logged in");
    }

    #[test]
    fn auth_storage_dir_is_config_dir() {
        let mut app = test_app();
        app.config_path = PathBuf::from("/some/profile/config.json");
        let (storage, _exe) = app.auth_dirs();
        assert_eq!(storage, PathBuf::from("/some/profile"));
        // Portable location: config dir IS the exe dir.
        app.config_path = exe_dir().join("config.json");
        let (storage, exe) = app.auth_dirs();
        assert_eq!(storage, exe);
    }

    #[test]
    fn confirm_link_only_from_waiting_state() {
        let mut app = test_app();
        app.confirm_link_input = "https://bandcamp.com/login_confirmed?id=1&sig=x".into();
        app.auth_state = worker::AuthState::NotLoggedIn;
        assert!(!app.try_confirm_login_link());
        app.auth_state = worker::AuthState::WaitingEmailConfirmation;
        assert!(app.try_confirm_login_link());
        assert_eq!(app.auth_state, worker::AuthState::VerifyingSession);
    }

    // ---- GUI redesign tranche 1 (design tokens, top bar, windows) ----

    #[test]
    fn outer_pad_is_at_least_25_at_standard_width() {
        assert_eq!(outer_pad(1280.0), 25.0);
        assert_eq!(outer_pad(1150.0), 25.0);
        assert_eq!(outer_pad(1050.0), 12.0);
    }

    #[test]
    fn speed_smoothing_tracks_and_snaps_to_zero() {
        assert_eq!(smooth_speed_bps(0.0, 1000.0), 180.0);
        let mut v = 1000.0f64;
        for _ in 0..500 {
            v = smooth_speed_bps(v, 0.0);
        }
        assert_eq!(v, 0.0, "idle decay snaps to exact zero");
    }

    #[test]
    fn speed_formatting_units() {
        assert_eq!(format_speed(0.0), "0 B/s");
        assert_eq!(format_speed(512.0), "512 B/s");
        assert_eq!(format_speed(2048.0), "2.0 KiB/s");
        assert_eq!(format_speed(200.0 * 1024.0), "200 KiB/s");
        assert_eq!(format_speed(1.5 * 1024.0 * 1024.0), "1.5 MiB/s");
    }

    #[test]
    fn header_sort_transitions_are_predictable() {
        // New column: ascending, except Year which is newest-first.
        assert_eq!(
            next_sort(SortCol::Date, false, SortCol::Artist),
            (SortCol::Artist, true)
        );
        assert_eq!(
            next_sort(SortCol::Artist, true, SortCol::Date),
            (SortCol::Date, false)
        );
        // Same column flips.
        assert_eq!(
            next_sort(SortCol::Artist, true, SortCol::Artist),
            (SortCol::Artist, false)
        );
    }

    #[test]
    fn normal_bounds_only_update_when_explicitly_not_maximized() {
        assert!(should_update_normal_bounds(Some(false)));
        assert!(!should_update_normal_bounds(Some(true)));
        assert!(!should_update_normal_bounds(None));
    }

    #[test]
    fn pattern_tip_survives_hover_drag_and_inside_pointer() {
        assert!(pattern_tip_should_show(true, false, false));
        assert!(pattern_tip_should_show(false, true, false));
        assert!(pattern_tip_should_show(false, false, true));
        assert!(!pattern_tip_should_show(false, false, false));
    }

    #[test]
    fn collection_duration_sort_uses_tracklist_sums() {
        let mut a = collection_row("acct", 1, "Long");
        a.tracks = vec![
            CollectionTrackRow {
                track_id: 1,
                number: 1,
                title: "one".into(),
                artist: String::new(),
                duration_secs: 200.0,
                formats: vec![],
            },
            CollectionTrackRow {
                track_id: 2,
                number: 2,
                title: "two".into(),
                artist: String::new(),
                duration_secs: 100.0,
                formats: vec![],
            },
        ];
        let mut b = collection_row("acct", 2, "Short");
        b.tracks = vec![CollectionTrackRow {
            track_id: 3,
            number: 1,
            title: "one".into(),
            artist: String::new(),
            duration_secs: 60.0,
            formats: vec![],
        }];
        let c = collection_row("acct", 3, "Unknown");
        let rows = vec![a, b, c];
        assert_eq!(
            collection_view_indices(&rows, "", CollectionSort::DurationAsc),
            vec![2, 1, 0]
        );
        assert_eq!(
            collection_view_indices(&rows, "", CollectionSort::DurationDesc),
            vec![0, 1, 2]
        );
    }

    #[test]
    fn about_credits_match_readme_authors() {
        let readme_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../README.md");
        let readme = std::fs::read_to_string(&readme_path)
            .unwrap_or_else(|e| panic!("read {}: {e}", readme_path.display()));
        for (role, name) in ABOUT_CREDITS {
            assert!(
                readme.contains(&format!("**{role}** — {name}")),
                "README Authors must contain About credit: {role} — {name}"
            );
        }
    }

    #[test]
    fn auto_collection_fetch_is_guarded() {
        let mut app = test_app();
        assert!(!app.maybe_auto_fetch_collection(), "no identity, no fetch");
        app.identity_input = "saved".into();
        app.collection_fetch_in_flight = true;
        assert!(!app.maybe_auto_fetch_collection(), "no parallel fetch");
        app.collection_fetch_in_flight = false;
        app.downloading = true;
        assert!(
            !app.maybe_auto_fetch_collection(),
            "no fetch while downloading"
        );
    }

    #[test]
    fn numeric_column_sorts_are_numeric_not_lexicographic() {
        use std::cmp::Ordering;
        let mut t1 = test_track(1, "Long");
        t1.duration_secs = 300.0;
        let mut t2 = test_track(2, "Second");
        t2.duration_secs = 300.0;
        let a = test_album(
            "A",
            "Artist",
            "https://a.example.com/album/a",
            "https://a.example.com/music",
            "2024-01-01",
            vec![t1, t2],
        );
        let mut t3 = test_track(1, "Alpha");
        t3.duration_secs = 60.0;
        let b = test_album(
            "B",
            "Artist",
            "https://b.example.com/album/b",
            "https://b.example.com/music",
            "2024-01-01",
            vec![t3],
        );
        // Time totals: 600 vs 60 seconds (not mm:ss strings).
        assert_eq!(
            compare_albums(&a, &b, SortCol::Duration, true),
            Ordering::Greater
        );
        assert_eq!(
            compare_albums(&a, &b, SortCol::Duration, false),
            Ordering::Less
        );
        // Unknown duration sorts last ascending.
        let mut t4 = test_track(1, "NoTime");
        t4.duration_secs = 0.0;
        let c = test_album(
            "C",
            "Artist",
            "https://c.example.com/album/c",
            "https://c.example.com/music",
            "2024-01-01",
            vec![t4],
        );
        assert_eq!(
            compare_albums(&c, &b, SortCol::Duration, true),
            Ordering::Greater
        );
    }

    #[test]
    fn audio_compact_formats_sample_rate_and_bit_depth() {
        assert_eq!(audio_compact("44.1 kHz", "16 bit"), "44.1/16");
        assert_eq!(audio_compact("48 kHz", "24 bit"), "48/24");
        assert_eq!(audio_compact("44.1 kHz", ""), "44.1/—");
        assert_eq!(audio_compact("", "16 bit"), "—/16");
        assert_eq!(audio_compact("", ""), "—/—");
        assert_eq!(audio_compact("Mixed", "Mixed"), "Mixed/Mixed");
    }

    #[test]
    fn settings_search_is_order_independent_partial_and_case_insensitive() {
        let entry = SETTINGS_INDEX.iter().find(|e| e.field == "theme").unwrap();
        assert!(settings_search_matches("dark theme", entry));
        assert!(settings_search_matches("THEME Dark", entry));
        assert!(settings_search_matches("them", entry), "partial match");
        assert!(!settings_search_matches("theme nonexistentword", entry));
        assert!(!settings_search_matches("", entry));
        assert!(!settings_search_matches("   ", entry));
        let mail = SETTINGS_INDEX
            .iter()
            .find(|e| e.field == "mail_providers")
            .unwrap();
        assert!(settings_search_matches("guerrilla mail", mail));
        let concurrent = SETTINGS_INDEX
            .iter()
            .find(|e| e.field == "concurrent_files")
            .unwrap();
        assert!(
            settings_search_matches("max_concurrent_files", concurrent),
            "search by real config key"
        );
        let limit = SETTINGS_INDEX
            .iter()
            .find(|e| e.field == "free_limit")
            .unwrap();
        assert!(settings_search_matches("list_limit", limit));
        let path = SETTINGS_INDEX
            .iter()
            .find(|e| e.field == "download_path")
            .unwrap();
        assert!(
            settings_search_matches("папка загрузки", path),
            "russian keywords"
        );
    }

    #[test]
    fn settings_index_is_unique_and_covers_every_tab() {
        let mut seen = std::collections::HashSet::new();
        for e in SETTINGS_INDEX {
            assert!(
                seen.insert(e.field),
                "duplicate settings field id: {}",
                e.field
            );
        }
        for tab in [
            SettingsTab::Appearance,
            SettingsTab::Downloads,
            SettingsTab::Artwork,
            SettingsTab::Free,
            SettingsTab::Config,
        ] {
            assert!(
                SETTINGS_INDEX.iter().any(|e| e.tab == tab),
                "tab {tab:?} has searchable settings"
            );
        }
        assert!(
            SETTINGS_INDEX.len() >= 40,
            "index covers the full settings inventory"
        );
    }

    #[test]
    fn tablebuilder_prototype_measures_large_list() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let total_rows = 5500usize;
        let rendered = AtomicUsize::new(0);
        let ctx = egui::Context::default();
        let raw = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1050.0, 640.0),
            )),
            ..Default::default()
        };
        let start = std::time::Instant::now();
        ctx.begin_pass(raw);
        ctx.root_ui(|ui| {
            egui_extras::TableBuilder::new(ui)
                .id_salt("proto_measure")
                .resizable(true)
                .column(egui_extras::Column::exact(28.0))
                .column(egui_extras::Column::initial(58.0))
                .column(egui_extras::Column::initial(180.0))
                .column(egui_extras::Column::initial(320.0))
                .column(egui_extras::Column::initial(220.0))
                .column(egui_extras::Column::initial(54.0))
                .column(egui_extras::Column::initial(76.0))
                .column(egui_extras::Column::initial(84.0))
                .header(26.0, |mut header| {
                    for _ in 0..8 {
                        header.col(|ui| {
                            ui.label("x");
                        });
                    }
                })
                .body(|body| {
                    body.rows(24.0, total_rows, |mut row| {
                        rendered.fetch_add(1, Ordering::Relaxed);
                        for _ in 0..8 {
                            row.col(|ui| {
                                ui.label("x");
                            });
                        }
                    });
                });
        });
        let mut output = ctx.end_pass();
        output.textures_delta.clear();
        let elapsed = start.elapsed();
        let rendered = rendered.load(Ordering::Relaxed);
        eprintln!(
            "TableBuilder prototype: {total_rows} rows, {rendered} row closures rendered, {elapsed:?}"
        );
        assert!(rendered > 0, "prototype rendered at least one row");
    }

    #[test]
    fn dock_prototype_tree_renders_headless() {
        #[derive(Clone, Debug, PartialEq, Eq, Hash)]
        enum ProtoTab {
            Links,
            Log,
            Queue,
            Metadata,
        }
        struct Viewer;
        impl egui_dock::TabViewer for Viewer {
            type Tab = ProtoTab;
            fn id(&mut self, tab: &mut ProtoTab) -> egui::Id {
                egui::Id::unique(match tab {
                    ProtoTab::Links => "proto-links",
                    ProtoTab::Log => "proto-log",
                    ProtoTab::Queue => "proto-queue",
                    ProtoTab::Metadata => "proto-metadata",
                })
            }
            fn title(&mut self, tab: &mut ProtoTab) -> egui::WidgetText {
                match tab {
                    ProtoTab::Links => "Links",
                    ProtoTab::Log => "Log",
                    ProtoTab::Queue => "Queue",
                    ProtoTab::Metadata => "Metadata",
                }
                .into()
            }
            fn ui(&mut self, ui: &mut egui::Ui, tab: &mut ProtoTab) {
                ui.label(format!("{tab:?} pane"));
            }
            fn is_closeable(&self, _tab: &ProtoTab) -> bool {
                false
            }
            fn allowed_in_windows(&self, _tab: &mut ProtoTab) -> bool {
                false
            }
        }
        let mut state = egui_dock::DockState::new(vec![ProtoTab::Queue]);
        {
            let surface = state.main_surface_mut();
            let [center, left] =
                surface.split_left(egui_dock::NodeIndex::root(), 0.75, vec![ProtoTab::Links]);
            surface.split_below(left, 0.25, vec![ProtoTab::Log]);
            surface.split_right(center, 0.70, vec![ProtoTab::Metadata]);
        }
        let mut viewer = Viewer;
        let ctx = egui::Context::default();
        let raw = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1050.0, 640.0),
            )),
            ..Default::default()
        };
        ctx.begin_pass(raw);
        ctx.root_ui(|ui| {
            egui_dock::DockArea::new(&mut state)
                .show_close_buttons(false)
                .show_inside(ui, &mut viewer);
        });
        let mut output = ctx.end_pass();
        output.textures_delta.clear();
    }
}
