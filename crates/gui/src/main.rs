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
use egui::{Align, Color32, Context, Key, Layout, RichText, Sense};
use egui_extras::{Column, TableBuilder};
use lucide_static_svg::Icon;
use worker::{Command, Event, LogLevel, TrackRow, Worker};

use freecamp_core::bandcamp::url::{classify_url, UrlKind};
use freecamp_core::sanitize::sanitize_text;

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
        .with_min_inner_size([900.0, 620.0])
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
#[derive(Default)]
struct AlbumRow {
    id: u64,
    title: String,
    artist: String,
    url: String,
    is_free: bool,
    art_id: Option<u64>,
    release_date: String,
    source: String,
    tracks: Vec<TrackRow>,
    selected: bool,
    expanded: bool,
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

struct MetadataField {
    name: String,
    value: String,
    multiline: bool,
}

/// A purchased item in the user's collection.
struct CollectionRow {
    item_id: u64,
    item_type: String,
    title: String,
    download_url: Option<String>,
    selected: bool,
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
    focused_rows: Vec<usize>,
    focus_anchor: Option<usize>,
    sort_col: SortCol,
    sort_asc: bool,
    col_date_w: f32,
    col_artist_w: f32,
    col_album_w: f32,
    standalone_tracks: Vec<(TrackRow, String, bool)>,
    collection: Vec<CollectionRow>,
    identity_input: String,
    metadata: Vec<MetadataField>,
    editing_metadata: Option<usize>,
    edit_buffer: String,
    new_field_name: String,

    log: Vec<(LogLevel, String)>,
    selected_log_autoscroll: bool,
    link_ratio: f32,

    // download state
    downloading: bool,
    progress: std::collections::HashMap<String, f32>,
    done_files: HashSet<String>,

    cover_art_id: Option<u64>,
    cover_color: Option<egui::ColorImage>,
    cover_image: Option<egui::TextureHandle>,
    cover_loading: bool,
    cover_requested: Option<u64>,
    cover_enabled: bool,
    maximized_applied: bool,

    dark: bool,
    show_settings: bool,
    settings_tab: SettingsTab,
    show_about: bool,
    icons: HashMap<String, egui::TextureHandle>,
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
        let (col_date_w, col_artist_w, col_album_w) = (
            settings.window.col_date_w,
            settings.window.col_artist_w,
            settings.window.col_album_w,
        );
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
            sort_asc: true,
            col_date_w,
            col_artist_w,
            col_album_w,
            standalone_tracks: Vec::new(),
            collection: Vec::new(),
            identity_input: freecamp_core::auth::load_identity(&exe_dir).unwrap_or_default(),
            metadata,
            editing_metadata: None,
            edit_buffer: String::new(),
            new_field_name: String::new(),
            log: vec![(LogLevel::Info, ready)],
            selected_log_autoscroll: true,
            link_ratio: 0.25,
            downloading: false,
            progress: Default::default(),
            done_files: Default::default(),
            cover_art_id: None,
            cover_color: None,
            cover_image: None,
            cover_loading: false,
            cover_requested: None,
            cover_enabled: true,
            maximized_applied: false,
            dark,
            show_settings: false,
            settings_tab: SettingsTab::Appearance,
            show_about: false,
            icons: HashMap::new(),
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
                    is_free,
                    tracks,
                    art_id,
                    release_date,
                } => {
                    self.push_log(
                        LogLevel::Info,
                        format!("album: {title} ({artist}, {} tracks)", tracks.len()),
                    );
                    self.albums.push(AlbumRow {
                        id,
                        title,
                        artist,
                        url: url.clone(),
                        is_free,
                        art_id,
                        tracks,
                        selected: false,
                        expanded: false,
                        release_date,
                        source: url,
                    });
                }
                Event::TrackDiscovered {
                    id: _id,
                    title,
                    artist,
                    url,
                    is_free,
                    art_id,
                } => {
                    self.push_log(LogLevel::Info, format!("track: {title} ({artist})"));
                    let tr = TrackRow {
                        number: 1,
                        title: title.clone(),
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
    fn request_cover(&mut self, art_id: u64, _ctx: &Context) {
        if self.cover_requested == Some(art_id) {
            return;
        }
        self.cover_requested = Some(art_id);
        self.cover_art_id = Some(art_id);
        self.cover_loading = true;
        self.cover_color = None;
        self.cover_image = None;
        self.worker.send(Command::Cover { art_id });
    }
}

impl FreecampApp {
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

    fn save_settings(&mut self) {
        if self.settings.download_path.trim().is_empty() {
            self.settings.download_path = default_download_dir();
        }
        if self.settings.free.mail_providers.is_empty() {
            self.settings
                .free
                .mail_providers
                .push("guerrillamail".to_string());
        }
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
        match freecamp_core::config::save(&path, &self.settings) {
            Ok(()) => {
                self.push_log(
                    LogLevel::Info,
                    self.translator
                        .t("status.settings_saved")
                        .replace("{}", &path.display().to_string()),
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
            Err(e) => self.push_log(LogLevel::Error, format!("save settings: {e}")),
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
                        egui::ScrollArea::vertical().show(ui, |ui| {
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
                                        let mut g = this.settings.progress_style.gradient.clone();
                                        egui::ComboBox::from_id_salt("gradient")
                                            .selected_text(if g.is_empty() { "none" } else { &g })
                                            .show_ui(ui, |ui| {
                                                for v in ["none", "horizontal", "vertical"] {
                                                    ui.selectable_value(&mut g, v.to_string(), v);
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
                                        if icon_button(ui, &mut this.icons, Icon::FolderOpen, 18.0)
                                            .clicked()
                                        {
                                            if let Some(p) = rfd::FileDialog::new().pick_folder() {
                                                this.settings.download_path =
                                                    p.display().to_string();
                                            }
                                        }
                                    });
                                    ui.horizontal(|ui| {
                                        ui.label(this.translator.t("label.pattern"));
                                        ui.add(
                                            egui::TextEdit::singleline(&mut this.settings.pattern)
                                                .desired_width(420.0),
                                        );
                                    });
                                    ui.horizontal(|ui| {
                                        ui.label("Concurrent files:");
                                        ui.add(
                                            egui::DragValue::new(
                                                &mut this.settings.download.max_concurrent_files,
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
                                        ui.checkbox(&mut this.settings.download.resume, "Resume");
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
                                        let mut rgb = egui::Color32::from_rgb(bg[0], bg[1], bg[2]);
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
                                                    ui.selectable_value(&mut fmt, v.to_string(), v);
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
                                            egui::TextEdit::singleline(&mut this.settings.language)
                                                .desired_width(100.0),
                                        );
                                    });
                                    ui.horizontal(|ui| {
                                        ui.label(this.translator.t("label.identity"));
                                        ui.add(
                                            egui::TextEdit::singleline(&mut this.identity_input)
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
                                            .color(Color32::GRAY),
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
                                        this.dark = false;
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
                        ui.label("Local TLS MITM interception concept: Gemini");
                        ui.add_space(8.0);
                        ui.label(
                            RichText::new(
                                "Logo: concept Ideogram; sketch-to-SVG conversion ChatGPT; \
                             final design and execution Peter Sølvert (Inkscape). CC BY 4.0.",
                            )
                            .small()
                            .color(Color32::GRAY),
                        );
                        ui.add_space(8.0);
                        ui.label(
                            RichText::new("Licensed under GNU GPL v3.0 or later.")
                                .small()
                                .color(Color32::GRAY),
                        );
                    });
                });
            },
        );
    }
}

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

impl eframe::App for FreecampApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.drain_events();
        if self.cover_requested.is_none() {
            if let Some(id) = self.albums.iter().find_map(|a| a.art_id) {
                self.cover_requested = Some(id);
                self.cover_art_id = Some(id);
                self.cover_loading = true;
                self.worker.send(Command::Cover { art_id: id });
            }
        }

        let viewport = ctx.input(|i| i.viewport().clone());
        let maximized = viewport.maximized.unwrap_or(false);
        if !maximized {
            if let Some(rect) = viewport.outer_rect {
                self.settings.window.x = rect.min.x;
                self.settings.window.y = rect.min.y;
                self.settings.window.width = rect.width();
                self.settings.window.height = rect.height();
            }
        }
        self.settings.window.maximized = maximized;
        if maximized && !self.maximized_applied {
            ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(true));
            self.maximized_applied = true;
        } else if !maximized {
            self.maximized_applied = false;
        }

        ctx.style_mut(|s| {
            s.spacing.item_spacing = egui::vec2(10.0, 10.0);
            s.spacing.button_padding = egui::vec2(10.0, 6.0);
            s.spacing.indent = 12.0;
            s.spacing.interact_size = egui::vec2(12.0, 12.0).max(s.spacing.interact_size);
        });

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

        // Theme + palette.
        let palette = self.settings.palette.clone();
        let mut visuals = match self.settings.theme {
            freecamp_core::config::Theme::DarkGray => egui::Visuals::dark(),
            freecamp_core::config::Theme::LightGray => egui::Visuals::light(),
            freecamp_core::config::Theme::Neutral => egui::Visuals::dark(),
            _ if self.dark => egui::Visuals::dark(),
            _ => egui::Visuals::light(),
        };
        match self.settings.theme {
            freecamp_core::config::Theme::DarkGray => {
                visuals.panel_fill = Color32::from_rgb(43, 43, 43);
                visuals.window_fill = Color32::from_rgb(43, 43, 43);
                visuals.extreme_bg_color = Color32::from_rgb(30, 30, 30);
                visuals.widgets.inactive.bg_fill = Color32::from_rgb(63, 63, 63);
                visuals.widgets.inactive.fg_stroke.color = Color32::from_rgb(220, 220, 220);
            }
            freecamp_core::config::Theme::LightGray => {
                visuals.panel_fill = Color32::from_rgb(224, 224, 224);
                visuals.window_fill = Color32::from_rgb(224, 224, 224);
                visuals.extreme_bg_color = Color32::from_rgb(200, 200, 200);
                visuals.widgets.inactive.bg_fill = Color32::from_rgb(245, 245, 245);
                visuals.widgets.inactive.fg_stroke.color = Color32::from_rgb(30, 30, 30);
            }
            freecamp_core::config::Theme::Neutral => {
                visuals.panel_fill = Color32::from_rgb(128, 128, 128);
                visuals.window_fill = Color32::from_rgb(128, 128, 128);
                visuals.extreme_bg_color = Color32::from_rgb(110, 110, 110);
                visuals.widgets.inactive.bg_fill = Color32::from_rgb(150, 150, 150);
                visuals.widgets.inactive.fg_stroke.color = Color32::from_rgb(20, 20, 20);
            }
            _ => {}
        }
        if let Some(c) = palette.background {
            let c = theme_color(c);
            visuals.panel_fill = c;
            visuals.window_fill = c;
            visuals.extreme_bg_color = c;
        }
        if let Some(c) = palette.surface {
            let c = theme_color(c);
            visuals.widgets.inactive.bg_fill = c;
            visuals.widgets.hovered.bg_fill = c;
            visuals.widgets.active.bg_fill = c;
        }
        if let Some(c) = palette.text {
            let c = theme_color(c);
            visuals.widgets.inactive.fg_stroke.color = c;
            visuals.widgets.hovered.fg_stroke.color = c;
            visuals.widgets.active.fg_stroke.color = c;
        }
        visuals.widgets.inactive.bg_stroke.width = 1.0;
        visuals.widgets.hovered.bg_stroke.width = 1.0;
        visuals.widgets.active.bg_stroke.width = 1.0;
        visuals.widgets.inactive.bg_stroke.color = Color32::from_rgb(110, 110, 110);
        visuals.widgets.hovered.bg_stroke.color = Color32::from_rgb(150, 150, 150);
        visuals.widgets.active.bg_stroke.color = Color32::from_rgb(190, 190, 190);
        if let Some(c) = palette.accent {
            let c = theme_color(c);
            visuals.hyperlink_color = c;
            visuals.selection.bg_fill = c;
        }
        ctx.set_visuals(visuals);

        let accent = palette
            .accent
            .map(theme_color)
            .unwrap_or(Color32::from_rgb(46, 160, 90));
        let progress_color = palette
            .progress
            .map(theme_color)
            .unwrap_or(Color32::from_rgb(46, 160, 90));
        let progress_alt = palette
            .progress_alt
            .map(theme_color)
            .unwrap_or(Color32::from_rgb(120, 220, 140));
        let danger = Color32::from_rgb(200, 60, 60);

        // Bottom bar.
        egui::TopBottomPanel::bottom("bottom").show(ctx, |ui| {
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.label(self.translator.t("label.path"));
                let path_response = ui.add(
                    egui::TextEdit::singleline(&mut self.settings.download_path)
                        .desired_width((ui.available_width() - 430.0).max(180.0)),
                );
                text_context_menu(ui, &path_response, &mut self.settings.download_path);
                if ui.button("Browse").clicked() {
                    if let Some(p) = rfd::FileDialog::new().pick_folder() {
                        self.settings.download_path = p.display().to_string();
                    }
                }
                ui.label(self.translator.t("label.pattern"));
                let pattern_response = ui.add(
                    egui::TextEdit::singleline(&mut self.settings.pattern).desired_width(260.0),
                );
                text_context_menu(ui, &pattern_response, &mut self.settings.pattern);
                pattern_response.on_hover_text(
                    "Tags: %artist%, %album artist%, %album%, %title%, %tracknumber%, %date%\nDate: %date-YYYYMMDD%, %date-YYMMDD%, %date-YMD%, %date-YYYY.MM.DD%",
                );
                ui.add_space(8.0);
                if self.downloading {
                    if ui
                        .add(
                            egui::Button::new(
                                RichText::new(format!("■ {}", self.translator.t("button.stop")))
                                    .strong(),
                            )
                            .fill(danger),
                        )
                        .clicked()
                    {
                        self.worker.send(Command::Stop);
                        self.push_log(LogLevel::Warn, "stop requested");
                    }
                } else if ui
                    .add(
                        egui::Button::new(
                            RichText::new(format!("⬇ {}", self.translator.t("button.download")))
                                .strong(),
                        )
                        .fill(accent),
                    )
                    .clicked()
                {
                    self.start_download();
                }
                if ui
                    .button(format!("⚙ {}", self.translator.t("button.settings")))
                    .clicked()
                {
                    self.show_settings = true;
                }
                if ui
                    .button(format!("? {}", self.translator.t("button.about")))
                    .clicked()
                {
                    self.show_about = true;
                }
            });
            ui.add_space(2.0);
        });

        // Main three-pane layout: links/log | releases | cover/metadata.
        let gradient = self.settings.progress_style.gradient.clone();
        egui::CentralPanel::default().show(ctx, |ui| {
            let total_w = ui.available_width();
            let total_h = ui.available_height();
            let left_w = (total_w * self.settings.window.left_ratio).max(180.0);
            let right_w = (total_w * self.settings.window.right_ratio).max(180.0);
            // The horizontal row inserts four item-spacing gaps between its five children.
            let horizontal_gap = ui.spacing().item_spacing.x * 4.0;
            ui.horizontal(|ui| {
                ui.allocate_ui_with_layout(
                    egui::vec2(left_w, total_h),
                    Layout::top_down(Align::Min),
                    |ui| {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new("").small());
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if ui
                                    .add_enabled(
                                        !self.downloading,
                                        egui::Button::new(self.translator.t("button.collection")),
                                    )
                                    .clicked()
                                {
                                    if self.identity_input.trim().is_empty() {
                                        self.push_log(
                                            LogLevel::Warn,
                                            "no identity: enter it in Settings",
                                        );
                                    } else {
                                        self.push_log(LogLevel::Info, "fetching collection");
                                        self.worker.send(Command::FetchCollection);
                                    }
                                }
                                if ui
                                    .add_enabled(
                                        !self.downloading,
                                        egui::Button::new(self.translator.t("button.fetch")),
                                    )
                                    .clicked()
                                {
                                    self.collect_urls();
                                    if !self.urls.is_empty() {
                                        self.push_log(
                                            LogLevel::Info,
                                            self.translator
                                                .t("status.fetching")
                                                .replace("{}", &self.urls.len().to_string()),
                                        );
                                        self.worker.send(Command::Fetch {
                                            urls: self.urls.clone(),
                                        });
                                    } else {
                                        self.push_log(
                                            LogLevel::Warn,
                                            "no valid Bandcamp links found",
                                        );
                                    }
                                }
                            });
                        });
                        let avail = ui.available_height();
                        let link_h = (avail * self.link_ratio).max(80.0);
                        ui.allocate_ui_with_layout(
                            egui::vec2(ui.available_width(), link_h),
                            Layout::top_down(Align::Center),
                            |ui| {
                                egui::ScrollArea::vertical().show(ui, |ui| {
                                    let link_response = ui.add(
                                        egui::TextEdit::multiline(&mut self.link_input)
                                            .desired_rows(6)
                                            .desired_width(f32::INFINITY)
                                            .clip_text(true)
                                            .hint_text("https://artist.bandcamp.com/album/..."),
                                    );
                                    text_context_menu(ui, &link_response, &mut self.link_input);
                                });
                                if !self.urls.is_empty() {
                                    ui.label(
                                        RichText::new(format!("{} link(s) ready", self.urls.len()))
                                            .small()
                                            .color(Color32::GRAY),
                                    );
                                }
                            },
                        );
                        let new_ratio = h_splitter(ui, "left_split", self.link_ratio, 0.15);
                        self.link_ratio = new_ratio;
                        let log_h = ui.available_height();
                        ui.allocate_ui_with_layout(
                            egui::vec2(ui.available_width(), log_h),
                            Layout::top_down(Align::Center),
                            |ui| {
                                egui::Frame::group(ui.style()).show(ui, |ui| {
                                    let log_response = ui.interact(
                                        ui.available_rect_before_wrap(),
                                        egui::Id::new("log_area"),
                                        Sense::click(),
                                    );
                                    log_response.context_menu(|ui| {
                                        ui.checkbox(
                                            &mut self.selected_log_autoscroll,
                                            "Auto-scroll",
                                        );
                                        if ui.button("Clear").clicked() {
                                            self.log.clear();
                                            ui.close_menu();
                                        }
                                    });
                                    egui::ScrollArea::vertical()
                                        .stick_to_bottom(self.selected_log_autoscroll)
                                        .show(ui, |ui| {
                                            for (lvl, msg) in &self.log {
                                                let c = match lvl {
                                                    LogLevel::Info => Color32::GRAY,
                                                    LogLevel::Warn => {
                                                        Color32::from_rgb(210, 160, 40)
                                                    }
                                                    LogLevel::Error => {
                                                        Color32::from_rgb(220, 80, 80)
                                                    }
                                                };
                                                ui.label(
                                                    RichText::new(msg)
                                                        .monospace()
                                                        .size(11.0)
                                                        .color(c),
                                                );
                                            }
                                        });
                                });
                            },
                        );
                    },
                );

                self.settings.window.left_ratio = v_splitter(
                    ui,
                    "main_left_split",
                    self.settings.window.left_ratio,
                    0.30,
                    total_w,
                );
                let center_w = (total_w - left_w - right_w - 12.0 - horizontal_gap).max(220.0);
                ui.allocate_ui_with_layout(
                    egui::vec2(center_w, total_h),
                    Layout::top_down(Align::Min),
                    |ui| {
                        egui::Frame::group(ui.style()).show(ui, |ui| {
                            self.release_list_ui(
                                ui,
                                accent,
                                progress_color,
                                progress_alt,
                                &gradient,
                            );
                        });
                    },
                );

                self.settings.window.right_ratio = v_splitter(
                    ui,
                    "main_right_split",
                    self.settings.window.right_ratio,
                    0.30,
                    total_w,
                );
                ui.allocate_ui_with_layout(
                    egui::vec2(right_w, total_h),
                    Layout::top_down(Align::Min),
                    |ui| {
                        self.cover_ui(ui);
                        ui.separator();
                        self.tag_ui(ui);
                    },
                );
            });
        });

        self.settings_ui(ctx);
        self.about_ui(ctx);
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.settings.window.col_date_w = self.col_date_w;
        self.settings.window.col_artist_w = self.col_artist_w;
        self.settings.window.col_album_w = self.col_album_w;
        let _ = freecamp_core::config::save(&self.config_path, &self.settings);
    }
}

impl FreecampApp {
    fn release_list_ui(
        &mut self,
        ui: &mut egui::Ui,
        _accent: Color32,
        _progress_color: Color32,
        _progress_alt: Color32,
        _gradient: &str,
    ) {
        let mut request_art: Option<u64> = None;
        let mut sort_col = self.sort_col;
        let mut sort_asc = self.sort_asc;
        ui.horizontal(|ui| {
            let all_selected = self.albums.iter().all(|a| a.selected);
            let mut all_selected_box = all_selected;
            if ui
                .add_enabled(
                    !self.downloading,
                    egui::Checkbox::without_text(&mut all_selected_box),
                )
                .clicked()
            {
                for a in &mut self.albums {
                    a.selected = !all_selected;
                }
            }
            if ui.button(if sort_asc { "↑" } else { "↓" }).clicked() {
                sort_asc = !sort_asc;
            }
            ui.label("Date");
            if ui.button("Artist").clicked() {
                sort_col = SortCol::Artist;
            }
            if ui.button("Album").clicked() {
                sort_col = SortCol::Title;
            }
            let _filter_response = ui.add(
                egui::TextEdit::singleline(&mut self.filter)
                    .hint_text(self.translator.t("label.filter"))
                    .desired_width(220.0),
            );
            text_context_menu(ui, &_filter_response, &mut self.filter);
        });
        self.sort_col = sort_col;
        self.sort_asc = sort_asc;
        ui.separator();

        let filter = self.filter.to_lowercase();
        let matches = |s: &str| filter.is_empty() || s.to_lowercase().contains(&filter);
        let mut groups: Vec<(String, Vec<usize>)> = Vec::new();
        for (i, a) in self.albums.iter().enumerate() {
            if !matches(&a.title)
                && !matches(&a.artist)
                && !a.tracks.iter().any(|t| matches(&t.title))
            {
                continue;
            }
            if let Some((_, v)) = groups.iter_mut().find(|(s, _)| s == &a.source) {
                v.push(i);
            } else {
                groups.push((a.source.clone(), vec![i]));
            }
        }

        egui::ScrollArea::vertical().show(ui, |ui| {
            for (source, mut indices) in groups {
                indices.sort_by(|a, b| {
                    let av = &self.albums[*a];
                    let bv = &self.albums[*b];
                    let ord = match self.sort_col {
                        SortCol::Date => av.release_date.cmp(&bv.release_date),
                        SortCol::Artist => av.artist.cmp(&bv.artist),
                        SortCol::Title => av.title.cmp(&bv.title),
                    };
                    if self.sort_asc {
                        ord
                    } else {
                        ord.reverse()
                    }
                });
                egui::Frame::group(ui.style()).show(ui, |ui| {
                    ui.label(RichText::new(source).strong());
                    let downloading = self.downloading;
                    enum RelRow {
                        Album(usize),
                        Tracks(usize),
                    }
                    let mut rel_rows: Vec<RelRow> = Vec::new();
                    for &i in &indices {
                        rel_rows.push(RelRow::Album(i));
                        if self.albums[i].expanded {
                            rel_rows.push(RelRow::Tracks(i));
                        }
                    }
                    let row_heights: Vec<f32> = rel_rows
                        .iter()
                        .map(|r| match r {
                            RelRow::Album(_) => 24.0,
                            RelRow::Tracks(i) => {
                                (self.albums[*i].tracks.len() as f32 * 24.0).max(24.0)
                            }
                        })
                        .collect();
                    TableBuilder::new(ui)
                        .resizable(false)
                        .striped(true)
                        .column(Column::remainder())
                        .header(0.0, |_| {})
                        .body(|body| {
                            body.heterogeneous_rows(row_heights.into_iter(), |mut row| {
                                match rel_rows[row.index()] {
                                    RelRow::Album(i) => {
                                        row.col(|ui| {
                                            album_cell(
                                                ui,
                                                self,
                                                i,
                                                downloading,
                                                _accent,
                                                &mut request_art,
                                            );
                                        });
                                    }
                                    RelRow::Tracks(i) => {
                                        row.col(|ui| {
                                            let a = &mut self.albums[i];
                                            // Each child line is 24 px high; remove the default vertical gap.
                                            ui.spacing_mut().item_spacing.y = 0.0;
                                            for t in &mut a.tracks {
                                                ui.horizontal(|ui| {
                                                    ui.add_enabled(
                                                        !downloading && t.is_available,
                                                        egui::Checkbox::without_text(
                                                            &mut t.selected,
                                                        ),
                                                    );
                                                    ui.label(format!("{}. {}", t.number, t.title));
                                                    if t.has_free_download {
                                                        ui.colored_label(_accent, "FREE");
                                                    }
                                                    if !t.is_available {
                                                        ui.colored_label(Color32::RED, "N/A");
                                                    }
                                                });
                                            }
                                        });
                                    }
                                }
                            });
                        });
                });
                ui.add_space(4.0);
            }
        });
        if let Some(id) = request_art {
            self.request_cover(id, ui.ctx());
        }
    }

    fn progress_for_album(&self, a: &AlbumRow) -> Option<f32> {
        // Average of track progress by matching names; simplified.
        let mut sum = 0.0;
        let mut n = 0;
        for (name, f) in &self.progress {
            if name.contains(&a.title) || a.tracks.iter().any(|t| name.contains(&t.title)) {
                sum += f;
                n += 1;
            }
        }
        if n > 0 {
            Some(sum / n as f32)
        } else {
            None
        }
    }

    fn cover_ui(&mut self, ui: &mut egui::Ui) {
        let size = self.settings.cover_size as f32;
        ui.add_space(4.0);
        let (rect, response) = ui.allocate_exact_size(egui::vec2(size, size), Sense::click());
        let centered = egui::Rect::from_min_size(
            egui::pos2(rect.min.x + (rect.width() - size) / 2.0, rect.min.y),
            egui::vec2(size, size),
        );
        ui.painter()
            .rect_filled(centered, 4.0, Color32::from_rgb(40, 40, 40));
        if self.cover_image.is_none() {
            if let Some(c) = self.cover_color.clone() {
                self.cover_image = Some(ui.ctx().load_texture(
                    "cover",
                    c,
                    egui::TextureOptions::LINEAR,
                ));
            }
        }
        if self.cover_enabled {
            if let Some(tex) = &self.cover_image {
                ui.painter().image(
                    tex.id(),
                    centered,
                    egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                    Color32::WHITE,
                );
            }
        } else {
            ui.painter().text(
                centered.center(),
                egui::Align2::CENTER_CENTER,
                "cover disabled",
                egui::FontId::proportional(13.0),
                Color32::GRAY,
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
        ui.horizontal(|ui| {
            ui.label(RichText::new("").small());
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.menu_button("Edit fields...", |ui| {
                    ui.horizontal(|ui| {
                        ui.label("Name:");
                        ui.add(
                            egui::TextEdit::singleline(&mut self.new_field_name)
                                .desired_width(120.0),
                        );
                        if ui.button("Add").clicked() && !self.new_field_name.trim().is_empty() {
                            let name =
                                freecamp_core::sanitize::sanitize_text(self.new_field_name.trim());
                            self.metadata.push(MetadataField {
                                name,
                                value: String::new(),
                                multiline: false,
                            });
                            self.new_field_name.clear();
                            ui.close_menu();
                        }
                    });
                    ui.separator();
                    if ui.button("Move selected up").clicked() {
                        if let Some(i) = self.editing_metadata {
                            if i > 0 {
                                self.metadata.swap(i, i - 1);
                                self.editing_metadata = Some(i - 1);
                            }
                        }
                        ui.close_menu();
                    }
                    if ui.button("Move selected down").clicked() {
                        if let Some(i) = self.editing_metadata {
                            if i + 1 < self.metadata.len() {
                                self.metadata.swap(i, i + 1);
                                self.editing_metadata = Some(i + 1);
                            }
                        }
                        ui.close_menu();
                    }
                    if ui.button("Remove selected").clicked() {
                        if let Some(i) = self.editing_metadata {
                            self.metadata.remove(i);
                            self.editing_metadata = None;
                        }
                        ui.close_menu();
                    }
                });
            });
        });
        ui.add_space(4.0);
        let multi = self.focused_rows.len() > 1;
        let mut commit: Option<usize> = None;
        let mut cancel = false;
        for i in 0..self.metadata.len() {
            let multiline = self.metadata[i].multiline;
            let name = self.metadata[i].name.clone();
            ui.horizontal(|ui| {
                ui.allocate_ui_with_layout(
                    egui::vec2(96.0, 0.0),
                    Layout::left_to_right(Align::Center),
                    |ui| {
                        ui.label(RichText::new(&name).small());
                    },
                );
                let value = if multi {
                    "<multiple values>".to_string()
                } else {
                    self.metadata[i].value.clone()
                };
                if self.editing_metadata == Some(i) {
                    let id = egui::Id::new(format!("metadata_edit_{i}"));
                    let mut buf = std::mem::take(&mut self.edit_buffer);
                    let response = if multiline {
                        egui::ScrollArea::vertical()
                            .max_height(90.0)
                            .show(ui, |ui| {
                                ui.add(
                                    egui::TextEdit::multiline(&mut buf)
                                        .id(id)
                                        .desired_rows(5)
                                        .clip_text(true)
                                        .frame(false),
                                )
                            })
                            .inner
                    } else {
                        ui.add(
                            egui::TextEdit::singleline(&mut buf)
                                .id(id)
                                .clip_text(true)
                                .frame(false),
                        )
                    };
                    if response.ctx.input(|i| i.key_pressed(Key::Escape)) {
                        cancel = true;
                    } else if response
                        .ctx
                        .input(|i| i.key_pressed(Key::Enter) && !i.modifiers.shift)
                        || response.lost_focus()
                    {
                        commit = Some(i);
                    }
                    self.edit_buffer = buf;
                } else {
                    let response = ui.interact(
                        ui.available_rect_before_wrap(),
                        egui::Id::new(format!("metadata_value_{i}")),
                        Sense::click(),
                    );
                    if response.clicked() {
                        self.editing_metadata = Some(i);
                        self.edit_buffer = if multi {
                            String::new()
                        } else {
                            self.metadata[i].value.clone()
                        };
                        ui.memory_mut(|m| {
                            m.request_focus(egui::Id::new(format!("metadata_edit_{i}")))
                        });
                    }
                    ui.label(
                        RichText::new(if value.is_empty() { "" } else { &value }).color(
                            if value.is_empty() {
                                Color32::GRAY
                            } else {
                                Color32::WHITE
                            },
                        ),
                    );
                }
            });
        }
        if let Some(i) = commit {
            let text = freecamp_core::sanitize::sanitize_text(&self.edit_buffer);
            self.metadata[i].value = text;
            self.editing_metadata = None;
            self.edit_buffer.clear();
        }
        if cancel {
            self.editing_metadata = None;
            self.edit_buffer.clear();
        }
    }
}

fn progress_bar(ui: &mut egui::Ui, fraction: f32, accent: Color32, alt: Color32, gradient: &str) {
    let w = 120.0;
    let (rect, _) = ui.allocate_exact_size(egui::vec2(w, 14.0), Sense::hover());
    ui.painter()
        .rect_filled(rect, 3.0, Color32::from_rgb(50, 50, 50));
    let fill = rect.width() * fraction.clamp(0.0, 1.0);
    if fill > 0.0 {
        let fill_rect = egui::Rect::from_min_size(rect.min, egui::vec2(fill, rect.height()));
        ui.painter().rect_filled(fill_rect, 3.0, accent);
        if gradient != "none" && fill > 4.0 {
            let alt_w = (fill * 0.35).min(fill);
            let alt_rect = egui::Rect::from_min_size(
                egui::pos2(fill_rect.max.x - alt_w, fill_rect.min.y),
                egui::vec2(alt_w, fill_rect.height()),
            );
            ui.painter().rect_filled(alt_rect, 3.0, alt);
        }
    }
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

fn icon_texture(
    ctx: &Context,
    cache: &mut HashMap<String, egui::TextureHandle>,
    icon: Icon,
) -> egui::TextureHandle {
    let key = icon.to_string();
    if let Some(t) = cache.get(&key) {
        return t.clone();
    }
    let svg = std::str::from_utf8(icon.svg_bytes()).unwrap_or("");
    let image = render_svg(svg, 64.0)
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
    let tex = icon_texture(ui.ctx(), cache, icon);
    ui.add(
        egui::Image::new(&tex)
            .fit_to_exact_size(egui::vec2(size, size))
            .sense(Sense::click()),
    )
}

fn icon_image(
    ui: &mut egui::Ui,
    cache: &mut HashMap<String, egui::TextureHandle>,
    icon: Icon,
    size: f32,
) -> egui::Response {
    let tex = icon_texture(ui.ctx(), cache, icon);
    ui.add(
        egui::Image::new(&tex)
            .fit_to_exact_size(egui::vec2(size, size))
            .sense(Sense::hover()),
    )
}

fn text_context_menu(_ui: &mut egui::Ui, response: &egui::Response, field: &mut String) {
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
    });
}

fn v_splitter(ui: &mut egui::Ui, _id: &str, ratio: f32, default_ratio: f32, total_w: f32) -> f32 {
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(6.0, ui.available_height()), Sense::drag());
    let mut new_ratio = ratio;
    if response.dragged() {
        let dx = ui.input(|i| i.pointer.delta().x);
        new_ratio = (ratio + dx / total_w.max(1.0)).clamp(0.12, 0.55);
    }
    if response.double_clicked() {
        new_ratio = default_ratio;
    }
    let color = if response.hovered() || response.dragged() {
        Color32::from_rgb(150, 150, 150)
    } else {
        Color32::from_rgb(90, 90, 90)
    };
    ui.painter().rect_filled(rect, 2.0, color);
    new_ratio
}

fn h_splitter(ui: &mut egui::Ui, _id: &str, ratio: f32, min: f32) -> f32 {
    let available_h = ui.available_height().max(1.0);
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 6.0), Sense::drag());
    let response = response;
    let mut new_ratio = ratio;
    if response.dragged() {
        let dy = ui.input(|i| i.pointer.delta().y);
        new_ratio = (ratio + dy / available_h).clamp(min, 1.0 - min);
    }
    if response.double_clicked() {
        new_ratio = 0.25;
    }
    let color = if response.hovered() || response.dragged() {
        Color32::from_rgb(150, 150, 150)
    } else {
        Color32::from_rgb(90, 90, 90)
    };
    ui.painter().rect_filled(rect, 2.0, color);
    new_ratio
}

fn col_handle(ui: &mut egui::Ui, width: &mut f32, default: f32) {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(6.0, 18.0), Sense::drag());
    if resp.dragged() {
        let dx = ui.input(|i| i.pointer.delta().x);
        *width = (*width + dx).clamp(50.0, 700.0);
    }
    if resp.double_clicked() {
        *width = default;
    }
    let color = if resp.hovered() || resp.dragged() {
        Color32::from_rgb(150, 150, 150)
    } else {
        Color32::from_rgb(90, 90, 90)
    };
    ui.painter().rect_filled(rect, 2.0, color);
}

fn album_cell(
    ui: &mut egui::Ui,
    app: &mut FreecampApp,
    i: usize,
    downloading: bool,
    _accent: Color32,
    request_art: &mut Option<u64>,
) {
    let a = &mut app.albums[i];
    let partial = a.tracks.iter().any(|t| t.selected) && !a.tracks.iter().all(|t| t.selected);
    ui.horizontal(|ui| {
        if partial {
            if ui.button("−").clicked() {
                a.selected = true;
            }
        } else {
            ui.add_enabled(!downloading, egui::Checkbox::without_text(&mut a.selected));
        }
        let date = if a.release_date.is_empty() {
            "00 Mon 0000".to_string()
        } else {
            a.release_date.clone()
        };
        ui.allocate_ui_with_layout(
            egui::vec2(app.col_date_w, 18.0),
            Layout::left_to_right(Align::Center),
            |ui| {
                ui.add(egui::Label::new(date).truncate());
            },
        );
        col_handle(ui, &mut app.col_date_w, 110.0);
        let artist = a.artist.clone();
        ui.allocate_ui_with_layout(
            egui::vec2(app.col_artist_w, 18.0),
            Layout::left_to_right(Align::Center),
            |ui| {
                ui.add(egui::Label::new(artist).truncate());
            },
        );
        col_handle(ui, &mut app.col_artist_w, 180.0);
        let title = a.title.clone();
        let title_resp = ui.allocate_ui_with_layout(
            egui::vec2(app.col_album_w, 18.0),
            Layout::left_to_right(Align::Center),
            |ui| {
                ui.add(
                    egui::Label::new(RichText::new(title).strong())
                        .truncate()
                        .sense(Sense::click()),
                )
            },
        );
        let title_resp = title_resp.inner;
        if title_resp.clicked() {
            let mods = ui.input(|input| input.modifiers);
            if mods.shift {
                let anchor = app.focus_anchor.unwrap_or(i);
                let (lo, hi) = if anchor <= i {
                    (anchor, i)
                } else {
                    (i, anchor)
                };
                app.focused_rows = (lo..=hi).collect();
            } else if mods.ctrl {
                if let Some(p) = app.focused_rows.iter().position(|x| *x == i) {
                    app.focused_rows.remove(p);
                } else {
                    app.focused_rows.push(i);
                }
            } else {
                app.focused_rows = vec![i];
            }
            app.focus_anchor = Some(i);
        }
        if app.focused_rows.contains(&i) {
            title_resp.highlight();
        }
        col_handle(ui, &mut app.col_album_w, 320.0);
        if a.tracks.iter().any(|t| t.title == "Hidden Track") {
            icon_image(ui, &mut app.icons, Icon::EyeOff, 12.0);
        }
        if a.is_free {
            icon_image(ui, &mut app.icons, Icon::Star, 12.0);
        }
        let exp = if a.expanded {
            Icon::ChevronDown
        } else {
            Icon::ChevronRight
        };
        if icon_button(ui, &mut app.icons, exp, 14.0).clicked() {
            a.expanded = !a.expanded;
        }
        if icon_button(ui, &mut app.icons, Icon::Globe, 14.0).clicked() {
            ui.ctx().open_url(egui::OpenUrl::new_tab(a.url.clone()));
        }
        if let Some(id) = a.art_id {
            if icon_button(ui, &mut app.icons, Icon::Image, 14.0).clicked() {
                *request_art = Some(id);
            }
        }
        let _ = a;
    });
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

fn theme_color(c: freecamp_core::config::ThemeColor) -> Color32 {
    Color32::from_rgba_unmultiplied(c.r, c.g, c.b, c.a)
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
