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

use eframe::egui;
use egui::containers::scroll_area::ScrollBarVisibility;
use egui::{Align, Color32, Context, Key, Layout, Rect, RichText, Sense, Vec2};
use lucide_static_svg::Icon;
use worker::{Command, Event, LogLevel, TrackRow, Worker};

use freecamp_core::bandcamp::url::{classify_url, UrlKind};
use freecamp_core::config::RangeSelection;
use freecamp_core::sanitize::sanitize_text;

const SPLITTER: f32 = 7.0;
const CHECK_W: f32 = 24.0;
const TIME_W: f32 = 54.0;
const COL_GAP: f32 = 6.0;
const ICONS_W: f32 = 112.0;
const ALBUM_ROW_H: f32 = 28.0;
const TRACK_ROW_H: f32 = 24.0;
const BUTTON_ROW_H: f32 = 28.0;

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
    let (config_path, settings) = if portable.exists() {
        (portable.clone(), freecamp_core::config::load(&portable))
    } else if user.exists() {
        (user.clone(), freecamp_core::config::load(&user))
    } else {
        (portable, freecamp_core::config::Settings::default())
    };
    let win = settings.window;
    let mut viewport = egui::ViewportBuilder::default()
        .with_inner_size([win.width, win.height])
        .with_min_inner_size([1050.0, 640.0])
        .with_position([win.x, win.y]);
    if win.maximized {
        viewport = viewport.with_maximized(true);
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
        Box::new(move |_cc| Ok(Box::new(FreecampApp::new(config_path, settings)))),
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
}

/// Identity of one visible row. Album indices are stable while the list is sorted.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
struct RowRef {
    album: usize,
    track: Option<usize>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SortCol {
    Date,
    Artist,
    Title,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SettingsTab {
    Appearance,
    Downloads,
    Artwork,
    Free,
    Config,
}

#[derive(Clone)]
struct MetadataField {
    name: String,
    value: String,
    multiline: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TriState {
    Unchecked,
    Partial,
    Checked,
}

/// A purchased item in the user's collection.
struct CollectionRow {
    item_id: u64,
    item_type: String,
    title: String,
    download_url: Option<String>,
    selected: bool,
}

#[derive(Default)]
struct AlbumRowAction {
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
}

#[derive(Default)]
struct MetaActions {
    add: bool,
    remove: Option<usize>,
    default: bool,
    start_edit: Option<usize>,
}

#[derive(Clone, Copy)]
struct Columns {
    date: f32,
    artist: f32,
    album: f32,
}

/// The application state.
struct FreecampApp {
    worker: Worker,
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
    identity_input: String,
    metadata: Vec<MetadataField>,
    metadata_focus_sig: Vec<RowRef>,
    editing_metadata: Option<usize>,
    edit_buffer: String,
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
    settings_tab: SettingsTab,
    show_about: bool,
    icons: HashMap<String, egui::TextureHandle>,
    position_checked: bool,
}

impl FreecampApp {
    fn new(config_path: PathBuf, mut settings: freecamp_core::config::Settings) -> Self {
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
        let metadata = settings
            .tags
            .field_order
            .iter()
            .map(|n| MetadataField {
                name: n.clone(),
                value: String::new(),
                multiline: n.eq_ignore_ascii_case("comment"),
            })
            .collect();
        let ready = translator.t("status.ready");
        let dark = theme_is_dark(settings.theme);
        let link_ratio = settings.window.link_ratio.clamp(0.10, 0.80);
        let (worker, events) = Worker::spawn(settings.clone());
        Self {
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
            identity_input: freecamp_core::auth::load_identity(&exe_dir).unwrap_or_default(),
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
            settings_tab: SettingsTab::Appearance,
            show_about: false,
            icons: HashMap::new(),
            position_checked: false,
        }
    }

    fn push_log(&mut self, level: LogLevel, msg: impl Into<String>) {
        self.log.push((level, msg.into()));
        if self.log.len() > 500 {
            let drop = self.log.len() - 500;
            self.log.drain(0..drop);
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
                } => {
                    self.push_log(
                        LogLevel::Info,
                        format!("album: {title} ({artist}, {} tracks)", tracks.len()),
                    );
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
                } => {
                    self.push_log(LogLevel::Info, format!("track: {title} ({artist})"));
                    if self.standalone_tracks.iter().any(|(_, u, _)| u == &url) {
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
                        selected: false,
                    };
                    self.standalone_tracks.push((tr, url, false));
                }
                Event::CollectionItem {
                    item_id,
                    item_type,
                    title,
                    download_url,
                } => {
                    self.push_log(LogLevel::Info, format!("collection: {title} ({item_type})"));
                    self.collection.push(CollectionRow {
                        item_id,
                        item_type,
                        title,
                        download_url,
                        selected: false,
                    });
                }
                Event::Log { level, message } => self.push_log(level, message),
                Event::Progress { name, fraction } => {
                    self.progress.insert(name, fraction);
                }
                Event::FileDone { name } => {
                    self.done_files.insert(name.clone());
                    self.progress.insert(name, 1.0);
                }
                Event::ReleaseDone { title, files } => {
                    self.push_log(LogLevel::Info, format!("done: {title} ({files} files)"));
                }
                Event::Finished { jobs, files } => {
                    self.push_log(
                        LogLevel::Info,
                        format!("finished: {jobs} job(s), {files} file(s)"),
                    );
                    self.downloading = false;
                }
                Event::Failed { title, message } => {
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
        let urls: Vec<String> = self
            .urls
            .iter()
            .filter(|u| !u.trim().is_empty())
            .cloned()
            .collect();
        if urls.is_empty() {
            self.push_log(LogLevel::Warn, self.translator.t("status.no_urls"));
            return;
        }
        self.downloading = true;
        self.progress.clear();
        self.done_files.clear();
        self.worker.send(Command::Download {
            urls,
            out_dir: self.settings.download_path.clone(),
            pattern: self.settings.pattern.clone(),
        });
    }

    fn start_collection_download(&mut self) {
        let items: Vec<freecamp_core::collection::CollectionItem> = self
            .collection
            .iter()
            .filter(|c| c.selected && c.download_url.is_some())
            .map(|c| freecamp_core::collection::CollectionItem {
                item_id: c.item_id,
                item_type: c.item_type.clone(),
                tralbum_id: c.item_id,
                title: c.title.clone(),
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

    fn persist_settings(&mut self) {
        if self.settings.download_path.trim().is_empty() {
            self.settings.download_path = default_download_dir();
        }
        if self.settings.free.mail_providers.is_empty() {
            self.settings
                .free
                .mail_providers
                .push("guerrillamail".to_string());
        }
        self.settings.tags.field_order = self
            .metadata
            .iter()
            .map(|f| f.name.clone())
            .collect::<Vec<_>>();
        self.settings.tags.custom_fields = self
            .metadata
            .iter()
            .map(|f| {
                (
                    f.name.clone(),
                    if f.multiline { "multiline" } else { "single" }.to_string(),
                )
            })
            .collect();
        let path = self.config_path();
        let _ = freecamp_core::config::save(&path, &self.settings);
    }

    fn save_settings(&mut self) {
        self.persist_settings();
        self.push_log(
            LogLevel::Info,
            self.translator
                .t("status.settings_saved")
                .replace("{}", &self.config_path().display().to_string()),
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

    fn set_album_checked(&mut self, album: usize, checked: bool) {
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

    fn apply_row_click(&mut self, row: RowRef, visible: &[RowRef], mods: egui::Modifiers) {
        if mods.shift {
            let anchor = self.focus_anchor.unwrap_or(row);
            let pa = visible.iter().position(|r| *r == anchor);
            let pc = visible.iter().position(|r| *r == row);
            if let (Some(pa), Some(pc)) = (pa, pc) {
                let (lo, hi) = if pa <= pc { (pa, pc) } else { (pc, pa) };
                apply_shift_range(
                    &mut self.focused_rows,
                    &visible[lo..=hi],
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

    fn metadata_value(&self, name: &str) -> String {
        if self.focused_rows.is_empty() {
            return String::new();
        }
        let key = name.to_lowercase();
        let mut values = Vec::new();
        for row in &self.focused_rows {
            let Some(a) = self.albums.get(row.album) else {
                continue;
            };
            let value = match key.as_str() {
                "artist" | "album artist" => a.artist.clone(),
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
                _ => String::new(),
            };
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
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.drain_events();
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
        visuals.widgets.hovered.bg_fill = shade(surface, if dark { 1.18 } else { 0.92 });
        visuals.widgets.active.bg_fill = shade(surface, if dark { 1.34 } else { 0.84 });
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

        ctx.style_mut(|s| {
            s.spacing.item_spacing = egui::vec2(8.0, 6.0);
            s.spacing.button_padding = egui::vec2(9.0, 5.0);
            s.spacing.indent = 12.0;
            s.spacing.interact_size = egui::vec2(14.0, 14.0).max(s.spacing.interact_size);
            s.spacing.scroll = egui::style::ScrollStyle::solid();
            s.spacing.scroll.bar_width = 9.0;
            s.spacing.scroll.bar_inner_margin = 3.0;
            s.spacing.scroll.bar_outer_margin = 2.0;
            s.spacing.scroll.handle_min_length = 24.0;
            s.interaction.tooltip_delay = 0.5;
            s.interaction.selectable_labels = true;
        });

        let accent = palette
            .accent
            .map(theme_color)
            .unwrap_or(Color32::from_rgb(46, 160, 90));
        let danger = Color32::from_rgb(200, 60, 60);

        if self.show_settings || self.show_about {
            egui::Area::new("modal_blocker".into())
                .fixed_pos(egui::pos2(0.0, 0.0))
                .order(egui::Order::Foreground)
                .show(ctx, |ui| {
                    let (rect, _) =
                        ui.allocate_exact_size(ctx.screen_rect().size(), Sense::click());
                    ui.painter()
                        .rect_filled(rect, 0.0, Color32::from_black_alpha(80));
                });
        }

        self.bottom_panel_ui(ctx, accent, danger);
        self.main_workspace_ui(ctx, accent);

        self.settings_ui(ctx);
        self.about_ui(ctx);
        self.add_field_window(ctx);
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.settings.window.link_ratio = self.link_ratio;
        self.persist_settings();
    }
}

impl FreecampApp {
    fn update_window_state(&mut self, ctx: &Context) {
        let viewport = ctx.input(|i| i.viewport().clone());
        let maximized = viewport.maximized.unwrap_or_else(|| {
            match (viewport.inner_rect, viewport.monitor_size) {
                (Some(inner), Some(monitor)) => {
                    inner.width() >= monitor.x - 2.0 && inner.height() >= monitor.y - 2.0
                }
                _ => self.settings.window.maximized,
            }
        });
        if maximized != self.settings.window.maximized {
            self.settings.window.maximized = maximized;
            self.persist_settings();
        }
        if !maximized {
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

    fn bottom_panel_ui(&mut self, ctx: &Context, accent: Color32, danger: Color32) {
        let default_path = default_download_dir();
        let default_pattern = freecamp_core::config::Settings::default().pattern;
        egui::TopBottomPanel::bottom("bottom").show(ctx, |ui| {
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.label(self.translator.t("label.path"));
                let reserve = buttons_reserve(ui, &["Browse"]);
                let width = (ui.available_width() - reserve).max(120.0);
                let path_response = ui.add(
                    egui::TextEdit::singleline(&mut self.settings.download_path)
                        .desired_width(width),
                );
                text_context_menu_with_default(
                    ui,
                    &path_response,
                    &mut self.settings.download_path,
                    Some(&default_path),
                );
                if ui.button("Browse").clicked() {
                    if let Some(p) = rfd::FileDialog::new().pick_folder() {
                        self.settings.download_path = p.display().to_string();
                    }
                }
            });
            ui.horizontal(|ui| {
                ui.label(self.translator.t("label.pattern"));
                let download_label = if self.downloading {
                    format!("■ {}", self.translator.t("button.stop"))
                } else {
                    format!("⬇ {}", self.translator.t("button.download"))
                };
                let settings_label = format!("⚙ {}", self.translator.t("button.settings"));
                let about_label = format!("? {}", self.translator.t("button.about"));
                let reserve =
                    buttons_reserve(ui, &[&download_label, &settings_label, &about_label]);
                let width = (ui.available_width() - reserve).max(100.0);
                let pattern_response = ui.add(
                    egui::TextEdit::singleline(&mut self.settings.pattern).desired_width(width),
                );
                text_context_menu_with_default(
                    ui,
                    &pattern_response,
                    &mut self.settings.pattern,
                    Some(&default_pattern),
                );
                pattern_response.on_hover_ui(pattern_help_ui);
                if self.downloading {
                    if ui
                        .add(egui::Button::new(RichText::new(download_label).strong()).fill(danger))
                        .clicked()
                    {
                        self.worker.send(Command::Stop);
                        self.push_log(LogLevel::Warn, "stop requested");
                    }
                } else if ui
                    .add(egui::Button::new(RichText::new(download_label).strong()).fill(accent))
                    .clicked()
                {
                    self.start_download();
                }
                if ui.button(settings_label).clicked() {
                    self.show_settings = true;
                }
                if ui.button(about_label).clicked() {
                    self.show_about = true;
                }
            });
            ui.add_space(4.0);
        });
    }

    fn main_workspace_ui(&mut self, ctx: &Context, accent: Color32) {
        egui::CentralPanel::default().show(ctx, |ui| {
            let rect = ui.available_rect_before_wrap();
            if rect.width().max(rect.height()) < 1.0 {
                return;
            }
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
                self.settings.window.left_ratio = 0.30;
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
                    self.release_list_ui(ui, center_rect, accent);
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
        });
    }

    fn right_panel_min_width(&self) -> f32 {
        ((self.settings.cover_size as f32) + 34.0).max(280.0)
    }

    fn left_panel_ui(&mut self, ui: &mut egui::Ui, rect: Rect) {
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
        let input_h = (link_h - BUTTON_ROW_H - 6.0).max(48.0);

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
                    .scroll_bar_visibility(ScrollBarVisibility::AlwaysVisible)
                    .drag_to_scroll(false)
                    .show(ui, |ui| {
                        let width = ui.available_width().max(80.0);
                        let mut layouter = |ui: &egui::Ui, text: &str, _wrap: f32| {
                            let job = egui::text::LayoutJob::simple(
                                text.to_owned(),
                                egui::FontId::monospace(13.0),
                                ui.visuals().text_color(),
                                f32::INFINITY,
                            );
                            ui.fonts(|f| f.layout_job(job))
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

        // Actions directly below the link field, right-aligned.
        let button_rect = Rect::from_min_size(
            egui::pos2(rect.left(), input_rect.bottom() + 2.0),
            egui::vec2(rect.width(), BUTTON_ROW_H),
        );
        let mut fetch = false;
        let mut collection = false;
        ui.scope_builder(
            egui::UiBuilder::new()
                .id_salt("link_actions")
                .max_rect(button_rect),
            |ui| {
                ui.set_clip_rect(button_rect.intersect(ui.clip_rect()));
                ui.set_min_size(button_rect.size());
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    fetch = ui
                        .add_enabled(
                            !self.downloading,
                            egui::Button::new(self.translator.t("button.fetch")),
                        )
                        .clicked();
                    collection = ui
                        .add_enabled(
                            !self.downloading,
                            egui::Button::new(self.translator.t("button.collection")),
                        )
                        .clicked();
                });
            },
        );
        if fetch {
            self.do_fetch();
        }
        if collection {
            if self.identity_input.trim().is_empty() {
                self.push_log(LogLevel::Warn, "no identity: enter it in Settings");
            } else {
                self.push_log(LogLevel::Info, "fetching collection");
                self.worker.send(Command::FetchCollection);
            }
        }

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
                    ui.interact(inner, egui::Id::new("log_context_area"), Sense::click());
                log_background.context_menu(|ui| {
                    ui.checkbox(&mut autoscroll, "Auto-scroll");
                    if ui.button("Clear").clicked() {
                        clear_log = true;
                        ui.close_menu();
                    }
                });
                egui::ScrollArea::vertical()
                    .id_salt("log_scroll")
                    .auto_shrink([false, false])
                    .scroll_bar_visibility(ScrollBarVisibility::AlwaysVisible)
                    .drag_to_scroll(false)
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
                                    ui.close_menu();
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
        paint_h_splitter(ui, split_rect, split_resp.hovered() || split_resp.dragged());
    }

    fn release_list_ui(&mut self, ui: &mut egui::Ui, rect: Rect, accent: Color32) {
        ui.set_clip_rect(rect.intersect(ui.clip_rect()));
        self.control_bar_ui(ui);
        let columns = self.columns_for((ui.available_width() - 16.0).max(120.0));
        self.header_ui(ui, columns);
        let groups = self.filtered_groups();
        let visible_rows = self.visible_rows(&groups);
        let mut actions = ReleaseActions::default();
        {
            let albums = &self.albums;
            let focused = &self.focused_rows;
            let collapsed = &self.collapsed_groups;
            let icons = &mut self.icons;
            let downloading = self.downloading;
            let selection_bg =
                ui.visuals()
                    .selection
                    .bg_fill
                    .gamma_multiply(if self.dark { 0.38 } else { 0.26 });
            let divider = ui.visuals().weak_text_color().gamma_multiply(0.45);
            let faint = ui.visuals().faint_bg_color;
            egui::ScrollArea::vertical()
                .id_salt("release_list_scroll")
                .auto_shrink([false, false])
                .scroll_bar_visibility(ScrollBarVisibility::AlwaysVisible)
                .drag_to_scroll(false)
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    for (source, indices) in &groups {
                        let is_collapsed = collapsed.contains(source);
                        if group_header_ui(ui, source, indices.len(), !is_collapsed, icons, faint) {
                            actions.toggle_group = Some(source.clone());
                        }
                        if is_collapsed {
                            continue;
                        }
                        for &i in indices {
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
                                icons,
                                selection_bg,
                                divider,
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
                            if albums[i].expanded {
                                for ti in 0..albums[i].tracks.len() {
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
                                        icons,
                                        selection_bg,
                                        divider,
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
                                }
                            }
                        }
                        ui.add_space(3.0);
                    }
                });
        }

        if let Some(source) = actions.toggle_group {
            if !self.collapsed_groups.remove(&source) {
                self.collapsed_groups.insert(source);
            }
        }
        if let Some((album, checked)) = actions.toggle_album {
            self.set_album_checked(album, checked);
        }
        if let Some((album, track, checked)) = actions.toggle_track {
            self.set_track_checked(album, track, checked);
        }
        if let Some(album) = actions.toggle_expanded {
            if let Some(a) = self.albums.get_mut(album) {
                a.expanded = !a.expanded;
            }
        }
        if let Some(row) = actions.clicked_row {
            let mods = ui.input(|i| i.modifiers);
            self.apply_row_click(row, &visible_rows, mods);
        }
        if let Some(url) = actions.open_url {
            ui.ctx().open_url(egui::OpenUrl::new_tab(url));
        }
        if let Some(id) = actions.request_art {
            self.request_cover(id);
        }
        let _ = accent;
    }

    fn control_bar_ui(&mut self, ui: &mut egui::Ui) {
        let frame = egui::Frame::none()
            .fill(ui.visuals().faint_bg_color)
            .stroke(ui.visuals().widgets.noninteractive.bg_stroke)
            .rounding(egui::Rounding::same(4.0))
            .inner_margin(egui::Margin::symmetric(8.0, 4.0));
        frame.show(ui, |ui| {
            let wide = ui.available_width() >= 470.0;
            if wide {
                ui.horizontal(|ui| {
                    self.select_all_ui(ui);
                    ui.add_space(10.0);
                    self.sort_controls_ui(ui);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        self.filter_ui(ui);
                    });
                });
            } else {
                ui.horizontal(|ui| {
                    self.select_all_ui(ui);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        self.filter_ui(ui);
                    });
                });
                ui.horizontal(|ui| self.sort_controls_ui(ui));
            }
        });
    }

    fn select_all_ui(&mut self, ui: &mut egui::Ui) {
        let all = !self.albums.is_empty() && self.albums.iter().all(|a| a.selected);
        let any = self
            .albums
            .iter()
            .any(|a| a.selected || a.tracks.iter().any(|t| t.selected));
        let state = if all {
            TriState::Checked
        } else if any {
            TriState::Partial
        } else {
            TriState::Unchecked
        };
        let response = tri_checkbox(ui, state, !self.downloading);
        let label = ui.add(egui::Label::new("Select all").sense(Sense::click()));
        if response.clicked() || label.clicked() {
            self.set_all_selected(!all);
        }
    }

    fn sort_controls_ui(&mut self, ui: &mut egui::Ui) {
        ui.label("Sort By:");
        for (col, text) in [
            (SortCol::Date, "Date"),
            (SortCol::Artist, "Artist"),
            (SortCol::Title, "Album"),
        ] {
            if ui.selectable_label(self.sort_col == col, text).clicked() {
                self.sort_col = col;
            }
        }
        let arrow = if self.sort_asc { "↑" } else { "↓" };
        if ui
            .add(egui::Button::new(arrow).frame(false))
            .on_hover_text(if self.sort_asc {
                "Ascending"
            } else {
                "Descending"
            })
            .clicked()
        {
            self.sort_asc = !self.sort_asc;
        }
    }

    fn filter_ui(&mut self, ui: &mut egui::Ui) {
        let width = (ui.available_width() - 4.0).clamp(90.0, 220.0);
        let response = ui.add(
            egui::TextEdit::singleline(&mut self.filter)
                .hint_text(self.translator.t("label.filter"))
                .desired_width(width),
        );
        text_context_menu(ui, &response, &mut self.filter);
    }

    fn header_ui(&mut self, ui: &mut egui::Ui, columns: Columns) {
        let h = 22.0;
        let row_rect = Rect::from_min_size(ui.cursor().min, egui::vec2(ui.available_width(), h));
        ui.scope_builder(
            egui::UiBuilder::new()
                .id_salt("release_header")
                .max_rect(row_rect),
            |ui| {
                ui.set_clip_rect(row_rect.intersect(ui.clip_rect()));
                ui.set_min_size(row_rect.size());
                ui.spacing_mut().item_spacing.x = 0.0;
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    ui.add_space(2.0);
                    ui.allocate_ui_with_layout(
                        egui::vec2(CHECK_W, h),
                        Layout::left_to_right(Align::Center),
                        |_ui| {},
                    );
                    table_label_cell(ui, columns.date, h, "Date");
                    column_resize_handle(
                        ui,
                        "col_date_handle",
                        &mut self.settings.window.col_date_w,
                        110.0,
                        h,
                    );
                    table_label_cell(ui, columns.artist, h, "Artist");
                    column_resize_handle(
                        ui,
                        "col_artist_handle",
                        &mut self.settings.window.col_artist_w,
                        180.0,
                        h,
                    );
                    table_label_cell(ui, columns.album, h, "Album");
                    column_resize_handle(
                        ui,
                        "col_album_handle",
                        &mut self.settings.window.col_album_w,
                        320.0,
                        h,
                    );
                    table_label_cell(ui, TIME_W, h, "Time");
                });
            },
        );
    }

    fn columns_for(&self, total: f32) -> Columns {
        compute_columns(
            total,
            self.settings.window.col_date_w,
            self.settings.window.col_artist_w,
            self.settings.window.col_album_w,
        )
    }

    fn filtered_groups(&self) -> Vec<(String, Vec<usize>)> {
        let filter = self.filter.to_lowercase();
        let matches = |s: &str| filter.is_empty() || s.to_lowercase().contains(&filter);
        let mut indices: Vec<usize> = self
            .albums
            .iter()
            .enumerate()
            .filter(|(_, a)| {
                matches(&a.title)
                    || matches(&a.artist)
                    || a.tracks.iter().any(|t| matches(&t.title))
            })
            .map(|(i, _)| i)
            .collect();
        indices.sort_by(|a, b| {
            compare_albums(
                &self.albums[*a],
                &self.albums[*b],
                self.sort_col,
                self.sort_asc,
            )
        });
        let mut groups: Vec<(String, Vec<usize>)> = Vec::new();
        for i in indices {
            let source = self.albums[i].source.clone();
            if let Some((_, rows)) = groups.iter_mut().find(|(s, _)| s == &source) {
                rows.push(i);
            } else {
                groups.push((source, vec![i]));
            }
        }
        groups
    }

    fn visible_rows(&self, groups: &[(String, Vec<usize>)]) -> Vec<RowRef> {
        let mut rows = Vec::new();
        for (source, indices) in groups {
            if self.collapsed_groups.contains(source) {
                continue;
            }
            for &i in indices {
                rows.push(RowRef {
                    album: i,
                    track: None,
                });
                if self.albums[i].expanded {
                    for t in 0..self.albums[i].tracks.len() {
                        rows.push(RowRef {
                            album: i,
                            track: Some(t),
                        });
                    }
                }
            }
        }
        rows
    }

    fn right_panel_ui(&mut self, ui: &mut egui::Ui) {
        let rect = ui.max_rect();
        ui.set_clip_rect(rect.intersect(ui.clip_rect()));
        self.cover_ui(ui);
        ui.add_space(4.0);
        self.tag_ui(ui);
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
            .map(|c| fit_aspect(c.size[0] as f32, c.size[1] as f32, max_w, max_h))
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
        ui.horizontal(|ui| {
            ui.label(RichText::new("Metadata").strong());
        });
        let frame = egui::Frame::none()
            .fill(ui.visuals().faint_bg_color)
            .stroke(ui.visuals().widgets.noninteractive.bg_stroke)
            .rounding(egui::Rounding::same(4.0))
            .inner_margin(egui::Margin::same(6.0));
        let mut meta = MetaActions::default();
        frame.show(ui, |ui| {
            egui::ScrollArea::vertical()
                .id_salt("metadata_scroll")
                .max_height((remaining - 56.0).max(60.0))
                .auto_shrink([false, false])
                .scroll_bar_visibility(ScrollBarVisibility::AlwaysVisible)
                .drag_to_scroll(false)
                .show(ui, |ui| {
                    egui::Grid::new("metadata_table")
                        .num_columns(2)
                        .striped(true)
                        .spacing([12.0, 4.0])
                        .show(ui, |ui| {
                            let multi = self.focused_rows.len() > 1;
                            for i in 0..self.metadata.len() {
                                let name = self.metadata[i].name.clone();
                                let label_response = ui
                                    .allocate_ui_with_layout(
                                        egui::vec2(112.0, 18.0),
                                        Layout::left_to_right(Align::Center),
                                        |ui| {
                                            ui.add(
                                                egui::Label::new(
                                                    RichText::new(&name)
                                                        .small()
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
                                    metadata_context_menu(ui, i, &mut meta);
                                });
                                let multiline = self.metadata[i].multiline;
                                if self.editing_metadata == Some(i) {
                                    let id = egui::Id::new(format!("metadata_edit_{i}"));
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
                                                        .frame(false),
                                                )
                                            })
                                            .inner
                                    } else {
                                        ui.add(
                                            egui::TextEdit::singleline(&mut buf)
                                                .id(id)
                                                .desired_width(edit_width)
                                                .clip_text(true)
                                                .frame(false),
                                        )
                                    };
                                    if response.ctx.input(|inp| inp.key_pressed(Key::Escape)) {
                                        self.editing_metadata = None;
                                        self.edit_buffer.clear();
                                    } else if response.ctx.input(|inp| {
                                        inp.key_pressed(Key::Enter) && !inp.modifiers.shift
                                    }) || response.lost_focus()
                                    {
                                        self.metadata[i].value = sanitize_text(&buf);
                                        self.editing_metadata = None;
                                        self.edit_buffer.clear();
                                    } else {
                                        self.edit_buffer = buf;
                                    }
                                } else {
                                    let value = if multi {
                                        "<multiple values>".to_string()
                                    } else {
                                        self.metadata[i].value.clone()
                                    };
                                    let mut job = egui::text::LayoutJob::simple(
                                        value,
                                        egui::FontId::proportional(13.0),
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
                                        metadata_context_menu(ui, i, &mut meta);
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
            self.persist_settings();
        }
        if let Some(i) = meta.remove {
            if i < self.metadata.len() {
                self.metadata.remove(i);
                self.metadata_focus_sig.clear();
                self.editing_metadata = None;
                self.edit_buffer.clear();
                self.persist_settings();
            }
        }
        if let Some(i) = meta.start_edit {
            if i < self.metadata.len() {
                self.editing_metadata = Some(i);
                self.edit_buffer = self.metadata[i].value.clone();
            }
        }
    }

    fn add_field_window(&mut self, ctx: &Context) {
        if !self.show_add_field {
            return;
        }
        let mut close = false;
        let mut add = false;
        egui::Window::new("Add field")
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                ui.label("Field name:");
                let resp = ui
                    .add(egui::TextEdit::singleline(&mut self.new_field_name).desired_width(220.0));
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
                self.persist_settings();
            }
            close = true;
        }
        if close {
            self.show_add_field = false;
            self.new_field_name.clear();
        }
    }

    fn settings_ui(&mut self, ctx: &egui::Context) {
        if !self.show_settings {
            return;
        }
        let this = self;
        ctx.show_viewport_immediate(
            egui::ViewportId::from_hash_of("freecamp_settings"),
            egui::ViewportBuilder::default()
                .with_title("Settings")
                .with_inner_size([760.0, 520.0])
                .with_min_inner_size([640.0, 420.0])
                .with_resizable(true),
            |child_ctx, _class| {
                if child_ctx.input(|i| i.viewport().close_requested()) {
                    this.show_settings = false;
                    return;
                }
                let this = &mut *this;
                egui::CentralPanel::default().show(child_ctx, |ui| {
                    ui.horizontal(|ui| {
                        egui::SidePanel::left("settings_tabs")
                            .exact_width(170.0)
                            .show_inside(ui, |ui| {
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
                            });
                        egui::ScrollArea::vertical()
                            .id_salt("settings_scroll")
                            .auto_shrink([false, false])
                            .scroll_bar_visibility(ScrollBarVisibility::AlwaysVisible)
                            .show(ui, |ui| {
                                ui.add_space(8.0);
                                match this.settings_tab {
                                    SettingsTab::Appearance => {
                                        ui.heading(this.translator.t("heading.appearance"));
                                        ui.horizontal(|ui| {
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
                                        color_row(
                                            ui,
                                            &bg_label,
                                            &mut this.settings.palette.background,
                                            Color32::from_rgb(30, 30, 30),
                                        );
                                        color_row(
                                            ui,
                                            &surface_label,
                                            &mut this.settings.palette.surface,
                                            Color32::from_rgb(45, 45, 45),
                                        );
                                        color_row(
                                            ui,
                                            &text_label,
                                            &mut this.settings.palette.text,
                                            Color32::from_rgb(230, 230, 230),
                                        );
                                        color_row(
                                            ui,
                                            &accent_label,
                                            &mut this.settings.palette.accent,
                                            Color32::from_rgb(46, 160, 90),
                                        );
                                        color_row(
                                            ui,
                                            &progress_label,
                                            &mut this.settings.palette.progress,
                                            Color32::from_rgb(46, 160, 90),
                                        );
                                        color_row(
                                            ui,
                                            &progress_alt_label,
                                            &mut this.settings.palette.progress_alt,
                                            Color32::from_rgb(120, 220, 140),
                                        );
                                        if ui.button("Reset palette").clicked() {
                                            this.settings.palette = Default::default();
                                        }
                                        ui.horizontal(|ui| {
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
                                            ui.add(
                                                egui::TextEdit::singleline(
                                                    &mut this.settings.pattern,
                                                )
                                                .desired_width(420.0),
                                            );
                                        });
                                        ui.horizontal(|ui| {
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
                                    }
                                    SettingsTab::Artwork => {
                                        ui.heading(this.translator.t("heading.artwork"));
                                        ui.checkbox(
                                            &mut this.settings.artwork.save_in_folder,
                                            "Save cover in folder",
                                        );
                                        ui.checkbox(
                                            &mut this.settings.artwork.save_in_tags,
                                            "Embed cover in tags",
                                        );
                                        ui.checkbox(
                                            &mut this.settings.artwork.save_track_covers,
                                            "Save per-track covers",
                                        );
                                        ui.checkbox(
                                            &mut this.settings.artwork.save_extra_artwork,
                                            "Save extra artwork",
                                        );
                                        ui.checkbox(
                                            &mut this.settings.artwork.save_profile_image,
                                            "Save profile image",
                                        );
                                        ui.checkbox(
                                            &mut this.settings.artwork.save_top_bar_image,
                                            "Save top bar image",
                                        );
                                        ui.add_space(6.0);
                                        ui.checkbox(
                                            &mut this.settings.artwork.strip_alpha_covers,
                                            "Strip alpha: covers",
                                        );
                                        ui.checkbox(
                                            &mut this.settings.artwork.strip_alpha_extra,
                                            "Strip alpha: extra",
                                        );
                                        ui.checkbox(
                                            &mut this.settings.artwork.strip_alpha_misc,
                                            "Strip alpha: misc (profile/bar)",
                                        );
                                        let bg = this.settings.artwork.png_alpha_background;
                                        ui.horizontal(|ui| {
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
                                            ui.label("Country:");
                                            let mut country = this.settings.free.country.clone();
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
                                            ui.add(
                                                egui::TextEdit::singleline(
                                                    &mut this.settings.free.postcode,
                                                )
                                                .desired_width(120.0),
                                            );
                                            ui.checkbox(
                                                &mut this.settings.free.check_providers,
                                                "Check mail providers",
                                            );
                                        });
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
                                            ui.add(
                                                egui::TextEdit::singleline(
                                                    &mut this.settings.language,
                                                )
                                                .desired_width(100.0),
                                            );
                                        });
                                        ui.horizontal(|ui| {
                                            ui.label(this.translator.t("label.identity"));
                                            ui.add(
                                                egui::TextEdit::singleline(
                                                    &mut this.identity_input,
                                                )
                                                .password(true)
                                                .desired_width(300.0),
                                            );
                                            if ui.button("Save identity").clicked() {
                                                match freecamp_core::auth::save_identity(
                                                    &exe_dir(),
                                                    this.identity_input.trim(),
                                                ) {
                                                    Ok(()) => this.push_log(
                                                        LogLevel::Info,
                                                        this.translator.t("status.identity_saved"),
                                                    ),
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
                                                    ui.selectable_value(
                                                        &mut loc,
                                                        ConfigLocation::Registry,
                                                        "Registry",
                                                    );
                                                });
                                            this.settings.location = loc;
                                        });
                                        ui.label(
                                            RichText::new(this.config_path().display().to_string())
                                                .small()
                                                .color(ui.visuals().weak_text_color()),
                                        );
                                    }
                                }
                                ui.add_space(10.0);
                                ui.horizontal(|ui| {
                                    if ui.button(this.translator.t("button.apply")).clicked() {
                                        this.save_settings();
                                    }
                                    ui.menu_button("Defaults", |ui| {
                                        if ui.button("Restore initial settings").clicked() {
                                            this.settings = Default::default();
                                            this.dark = theme_is_dark(this.settings.theme);
                                            this.link_ratio = this.settings.window.link_ratio;
                                            this.metadata = default_metadata();
                                            this.metadata_focus_sig.clear();
                                            this.save_settings();
                                            ui.close_menu();
                                        }
                                    });
                                });
                            });
                    });
                });
            },
        );
    }

    fn about_ui(&mut self, ctx: &egui::Context) {
        if !self.show_about {
            return;
        }
        let this = self;
        ctx.show_viewport_immediate(
            egui::ViewportId::from_hash_of("freecamp_about"),
            egui::ViewportBuilder::default()
                .with_title("About")
                .with_inner_size([360.0, 440.0])
                .with_min_inner_size([320.0, 360.0])
                .with_resizable(true),
            |child_ctx, _class| {
                if child_ctx.input(|i| i.viewport().close_requested()) {
                    this.show_about = false;
                    return;
                }
                let this = &mut *this;
                egui::CentralPanel::default().show(child_ctx, |ui| {
                    ui.add_space(12.0);
                    ui.vertical_centered(|ui| {
                        let logo = freecamp_logo_texture(ui.ctx(), &mut this.icons);
                        ui.add(egui::Image::new(&logo).fit_to_exact_size(egui::vec2(72.0, 96.0)));
                        ui.add_space(8.0);
                        ui.heading(format!("Freecamp v{}", freecamp_core::VERSION));
                        ui.add_space(8.0);
                        ui.label(
                            "A fast, compact, cross-platform Bandcamp downloader in pure Rust.",
                        );
                        ui.add_space(8.0);
                        ui.label("Concept: Peter Sølvert");
                        ui.label("Code: Baidu ERNIE-5.5-Flash");
                        ui.label("Comprehensive GUI overhaul: Particle-1 (Particle AI)");
                        ui.label("Local TLS MITM interception concept: Gemini");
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
            },
        );
    }
}

#[derive(Default)]
struct ReleaseActions {
    clicked_row: Option<RowRef>,
    toggle_album: Option<(usize, bool)>,
    toggle_track: Option<(usize, usize, bool)>,
    toggle_expanded: Option<usize>,
    toggle_group: Option<String>,
    open_url: Option<String>,
    request_art: Option<u64>,
}

fn album_row_ui(
    ui: &mut egui::Ui,
    album: &AlbumRow,
    _row: RowRef,
    columns: Columns,
    highlighted: bool,
    downloading: bool,
    icons: &mut HashMap<String, egui::TextureHandle>,
    selection_bg: Color32,
    divider: Color32,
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
            let date = if album.release_date.is_empty() {
                "—".to_string()
            } else {
                album.release_date.clone()
            };
            if clickable_table_cell(ui, columns.date, ALBUM_ROW_H, &date, false, true) {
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
                egui::vec2(TIME_W, ALBUM_ROW_H),
                Layout::right_to_left(Align::Center),
                |ui| {
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new("")
                            .small()
                            .color(ui.visuals().weak_text_color()),
                    );
                },
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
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
                if icon_button(ui, icons, Icon::Globe, 16.0)
                    .on_hover_text("Open on Bandcamp")
                    .clicked()
                {
                    action.open_url = Some(album.url.clone());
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
                if album.is_free {
                    let _ = icon_image(ui, icons, Icon::Star, 15.0);
                }
                if album.tracks.iter().any(|t| t.title == "Hidden Track") {
                    let _ = icon_image(ui, icons, Icon::EyeOff, 15.0);
                }
            });
        },
    );
    action
}

fn track_row_ui(
    ui: &mut egui::Ui,
    album: &AlbumRow,
    ti: usize,
    _row: RowRef,
    columns: Columns,
    highlighted: bool,
    downloading: bool,
    icons: &mut HashMap<String, egui::TextureHandle>,
    selection_bg: Color32,
    divider: Color32,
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
    let enabled = !downloading && track.is_available;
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
            ui.allocate_ui_with_layout(
                egui::vec2(columns.date, TRACK_ROW_H),
                Layout::left_to_right(Align::Center),
                |_ui| {},
            );
            data_gap(ui, TRACK_ROW_H, divider);
            ui.allocate_ui_with_layout(
                egui::vec2(columns.artist, TRACK_ROW_H),
                Layout::left_to_right(Align::Center),
                |_ui| {},
            );
            data_gap(ui, TRACK_ROW_H, divider);
            let color = if track.is_available {
                ui.visuals().text_color()
            } else {
                ui.visuals().weak_text_color()
            };
            if clickable_table_cell_colored(
                ui,
                columns.album,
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
                egui::vec2(TIME_W, TRACK_ROW_H),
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
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if track.has_free_download {
                    let _ = icon_image(ui, icons, Icon::Star, 14.0);
                }
                if !track.is_available {
                    ui.label(
                        RichText::new("N/A")
                            .small()
                            .color(ui.visuals().warn_fg_color),
                    );
                }
            });
        },
    );
    action
}

fn group_header_ui(
    ui: &mut egui::Ui,
    source: &str,
    count: usize,
    expanded: bool,
    icons: &mut HashMap<String, egui::TextureHandle>,
    faint: Color32,
) -> bool {
    let mut toggled = false;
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
        },
    );
    toggled
}

fn table_label_cell(ui: &mut egui::Ui, width: f32, height: f32, text: &str) {
    ui.allocate_ui_with_layout(
        egui::vec2(width, height),
        Layout::left_to_right(Align::Center),
        |ui| {
            ui.add_space(4.0);
            ui.label(
                RichText::new(text)
                    .small()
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
    default: f32,
    height: f32,
) {
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(COL_GAP, height), Sense::click_and_drag());
    if response.hovered() || response.dragged() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
    }
    if response.dragged() {
        let dx = ui.input(|i| i.pointer.delta().x);
        *width = (*width + dx).clamp(60.0, 700.0);
    }
    if response.double_clicked() {
        *width = default;
    }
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
    let response = ui.interact(rect, egui::Id::new(id), Sense::click_and_drag());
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
    let base = ui.visuals().weak_text_color().gamma_multiply(0.45);
    let color = if active {
        ui.visuals().selection.bg_fill
    } else {
        base
    };
    ui.painter()
        .vline(mid, y0..=y1, egui::Stroke::new(1.0_f32, color));
}

fn paint_h_splitter(ui: &egui::Ui, rect: Rect, active: bool) {
    let x0 = rect.left() + 4.0;
    let x1 = rect.right() - 4.0;
    let mid = rect.center().y;
    let base = ui.visuals().weak_text_color().gamma_multiply(0.45);
    let color = if active {
        ui.visuals().selection.bg_fill
    } else {
        base
    };
    ui.painter()
        .hline(x0..=x1, mid, egui::Stroke::new(1.0_f32, color));
}

fn log_color(level: LogLevel, visuals: &egui::Visuals) -> Color32 {
    match level {
        LogLevel::Info => visuals.text_color(),
        LogLevel::Warn => Color32::from_rgb(210, 160, 40),
        LogLevel::Error => Color32::from_rgb(220, 80, 80),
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

fn compute_columns(total: f32, date_w: f32, artist_w: f32, album_w: f32) -> Columns {
    let available = (total - CHECK_W - TIME_W - ICONS_W - COL_GAP * 3.0).max(90.0);
    let mut date = date_w.clamp(58.0, 240.0);
    let mut artist = artist_w.clamp(64.0, 420.0);
    let mut album = album_w.clamp(80.0, 640.0);
    let mut excess = (date + artist + album - available).max(0.0);
    for (value, min) in [
        (&mut artist, 64.0f32),
        (&mut date, 58.0),
        (&mut album, 80.0),
    ] {
        let take = (*value - min).min(excess);
        *value -= take;
        excess -= take;
    }
    Columns {
        date,
        artist,
        album,
    }
}

fn compare_albums(a: &AlbumRow, b: &AlbumRow, col: SortCol, asc: bool) -> std::cmp::Ordering {
    let ord = match col {
        SortCol::Date => match (a.release_date.is_empty(), b.release_date.is_empty()) {
            (true, false) => std::cmp::Ordering::Greater,
            (false, true) => std::cmp::Ordering::Less,
            _ => a.release_date.cmp(&b.release_date),
        },
        SortCol::Artist => match (a.artist.is_empty(), b.artist.is_empty()) {
            (true, false) => std::cmp::Ordering::Greater,
            (false, true) => std::cmp::Ordering::Less,
            _ => a.artist.to_lowercase().cmp(&b.artist.to_lowercase()),
        },
        SortCol::Title => match (a.title.is_empty(), b.title.is_empty()) {
            (true, false) => std::cmp::Ordering::Greater,
            (false, true) => std::cmp::Ordering::Less,
            _ => a.title.to_lowercase().cmp(&b.title.to_lowercase()),
        },
    };
    if asc {
        ord
    } else {
        ord.reverse()
    }
}

fn upsert_album(albums: &mut Vec<AlbumRow>, row: AlbumRow) {
    if let Some(existing) = albums
        .iter_mut()
        .find(|a| (a.id != 0 && a.id == row.id) || (!a.url.is_empty() && a.url == row.url))
    {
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
            ui.close_menu();
        }
        if ui.button("Paste").clicked() {
            if let Ok(mut clipboard) = arboard::Clipboard::new() {
                if let Ok(text) = clipboard.get_text() {
                    field.push_str(&text);
                }
            }
            ui.close_menu();
        }
        if ui.button("Cut").clicked() {
            ui.ctx().copy_text(field.clone());
            field.clear();
            ui.close_menu();
        }
        if ui.button("Clear").clicked() {
            field.clear();
            ui.close_menu();
        }
        if let Some(default) = default {
            ui.separator();
            if ui.button("Default").clicked() {
                *field = default.to_string();
                ui.close_menu();
            }
        }
    });
}

fn metadata_context_menu(ui: &mut egui::Ui, index: usize, actions: &mut MetaActions) {
    if ui.button("Add field").clicked() {
        actions.add = true;
        ui.close_menu();
    }
    if ui.button("Remove field").clicked() {
        actions.remove = Some(index);
        ui.close_menu();
    }
    if ui.button("Default").clicked() {
        actions.default = true;
        ui.close_menu();
    }
}

/// Compact reference shown from the Pattern field.
fn pattern_help_ui(ui: &mut egui::Ui) {
    ui.set_max_width(560.0);
    egui::ScrollArea::vertical()
        .id_salt("pattern_help_scroll")
        .max_height(430.0)
        .auto_shrink([false, false])
        .scroll_bar_visibility(ScrollBarVisibility::AlwaysVisible)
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
            ui.label(RichText::new("%artist%/%album%/%tracknumber% - %title%").monospace());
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
    ui.fonts(|fonts| {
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
        .unwrap_or_else(|| egui::ColorImage::new([1, 1], Color32::TRANSPARENT));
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

fn render_svg_colored(svg: &str, max_size: f32, color: Color32) -> Option<egui::ColorImage> {
    let svg = svg.replace("currentColor", &color_to_hex(color));
    render_svg(&svg, max_size)
}

fn render_svg(svg: &str, max_size: f32) -> Option<egui::ColorImage> {
    let tree = usvg::Tree::from_str(svg, &usvg::Options::default()).ok()?;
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
    for px in pixmap.data().chunks_exact(4) {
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
    .unwrap_or_else(|| egui::ColorImage::new([1, 1], Color32::TRANSPARENT));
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
        // 1020 px window -> about 430 px for the centre pane, minus the
        // reserved solid scrollbar (16 px) = ~414 px for the table.
        let columns = compute_columns(414.0, 110.0, 180.0, 320.0);
        let used = CHECK_W
            + TIME_W
            + ICONS_W
            + COL_GAP * 3.0
            + columns.date
            + columns.artist
            + columns.album;
        assert!(used <= 414.5, "columns use {used} px");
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
                selected: false,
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
            app.bottom_panel_ui(&ctx, Color32::from_rgb(46, 160, 90), Color32::RED);
            app.main_workspace_ui(&ctx, Color32::from_rgb(46, 160, 90));
            let _ = ctx.end_pass();
        }
    }
}
