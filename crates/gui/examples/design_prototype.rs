//! Freecamp Design Prototype
//!
//! Isolated visual prototype demonstrating the Freecamp design system
//! across all required screens. Run with:
//!   cargo run --example design_prototype
//!
//! This prototype uses NO production backend, NO network, NO database,
//! and NO user settings. It demonstrates layout, typography, colors,
//! components, and interactions with realistic sample data.

use egui::{
    Align, Align2, Color32, Context, FontFamily, FontId, Frame, Id, Layout, RichText, Sense,
    Stroke, StrokeKind, TextStyle, Ui, Vec2, ViewportBuilder,
};
use egui_extras::{Column, TableBuilder};

// ═══════════════════════════════════════════════════════════════════════
// DESIGN SYSTEM TOKENS (Standard density — reference preset)
// ════════════════════════════════════════════════════════════════════════

#[derive(Debug, Clone, Copy, PartialEq)]
enum Theme {
    Light,
    Dark,
    System,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Density {
    Standard,
    Compact,
    UltraCompact,
}

#[derive(Debug, Clone, Copy)]
struct DesignTokens {
    // Window & Layout
    window_margin: f32,
    panel_pad: f32,
    pane_inset: f32,
    splitter_width: f32,
    sidebar_width: f32,
    right_panel_width: f32,
    bottom_panel_height: f32,
    toolbar_height: f32,

    // Controls
    button_height: f32,
    button_padding_x: f32,
    input_height: f32,
    input_padding_x: f32,
    checkbox_size: f32,
    tab_height: f32,
    tab_padding_x: f32,

    // Table
    header_height: f32,
    album_row_height: f32,
    track_row_height: f32,
    collection_row_height: f32,
    group_row_height: f32,

    // Borders & Radius
    radius_sm: f32,
    radius_md: f32,
    border_width: f32,
    focus_ring_width: f32,

    // Speed Ring
    speed_ring_size: f32,
    speed_ring_stroke: f32,

    // Colors (Light theme)
    bg_primary: Color32,
    bg_surface: Color32,
    bg_secondary: Color32,
    bg_tertiary: Color32,
    border_subtle: Color32,
    border_default: Color32,
    border_focus: Color32,
    text_primary: Color32,
    text_secondary: Color32,
    text_muted: Color32,
    text_on_accent: Color32,
    accent_primary: Color32,
    accent_hover: Color32,
    success: Color32,
    success_bg: Color32,
    warning: Color32,
    warning_bg: Color32,
    error: Color32,
    error_bg: Color32,
    speed_ring_color: Color32,
}

impl DesignTokens {
    fn light_standard() -> Self {
        Self {
            window_margin: 24.0,
            panel_pad: 16.0,
            pane_inset: 12.0,
            splitter_width: 12.0,
            sidebar_width: 280.0,
            right_panel_width: 320.0,
            bottom_panel_height: 96.0,
            toolbar_height: 44.0,
            button_height: 32.0,
            button_padding_x: 16.0,
            input_height: 32.0,
            input_padding_x: 12.0,
            checkbox_size: 16.0,
            tab_height: 36.0,
            tab_padding_x: 16.0,
            header_height: 32.0,
            album_row_height: 32.0,
            track_row_height: 26.0,
            collection_row_height: 32.0,
            group_row_height: 28.0,
            radius_sm: 4.0,
            radius_md: 6.0,
            border_width: 1.0,
            focus_ring_width: 2.0,
            speed_ring_size: 48.0,
            speed_ring_stroke: 4.0,
            bg_primary: Color32::from_rgb(250, 250, 250),
            bg_surface: Color32::WHITE,
            bg_secondary: Color32::from_rgb(245, 245, 245),
            bg_tertiary: Color32::from_rgb(238, 238, 238),
            border_subtle: Color32::from_rgb(224, 224, 224),
            border_default: Color32::from_rgb(208, 208, 208),
            border_focus: Color32::from_rgb(25, 118, 210),
            text_primary: Color32::from_rgb(28, 28, 28),
            text_secondary: Color32::from_rgb(95, 95, 95),
            text_muted: Color32::from_rgb(158, 158, 158),
            text_on_accent: Color32::WHITE,
            accent_primary: Color32::from_rgb(25, 118, 210),
            accent_hover: Color32::from_rgb(21, 101, 192),
            success: Color32::from_rgb(46, 125, 50),
            success_bg: Color32::from_rgb(232, 245, 233),
            warning: Color32::from_rgb(237, 108, 2),
            warning_bg: Color32::from_rgb(255, 243, 224),
            error: Color32::from_rgb(198, 40, 40),
            error_bg: Color32::from_rgb(252, 228, 236),
            speed_ring_color: Color32::from_rgb(25, 118, 210),
        }
    }

    fn dark_standard() -> Self {
        let mut t = Self::light_standard();
        t.bg_primary = Color32::from_rgb(30, 30, 30);
        t.bg_surface = Color32::from_rgb(37, 37, 37);
        t.bg_secondary = Color32::from_rgb(45, 45, 45);
        t.bg_tertiary = Color32::from_rgb(58, 58, 58);
        t.border_subtle = Color32::from_rgb(61, 61, 61);
        t.border_default = Color32::from_rgb(74, 74, 74);
        t.border_focus = Color32::from_rgb(100, 181, 246);
        t.text_primary = Color32::from_rgb(224, 224, 224);
        t.text_secondary = Color32::from_rgb(176, 176, 176);
        t.text_muted = Color32::from_rgb(117, 117, 117);
        t.accent_primary = Color32::from_rgb(100, 181, 246);
        t.accent_hover = Color32::from_rgb(144, 202, 249);
        t.success = Color32::from_rgb(129, 199, 132);
        t.success_bg = Color32::from_rgb(27, 94, 32);
        t.warning = Color32::from_rgb(255, 183, 77);
        t.warning_bg = Color32::from_rgb(230, 81, 0);
        t.error = Color32::from_rgb(229, 115, 115);
        t.error_bg = Color32::from_rgb(183, 28, 28);
        t.speed_ring_color = Color32::from_rgb(100, 181, 246);
        t
    }

    fn for_theme_density(theme: Theme, density: Density) -> Self {
        let base = match theme {
            Theme::Light => Self::light_standard(),
            Theme::Dark => Self::dark_standard(),
            Theme::System => Self::light_standard(), // Default to light for prototype
        };

        match density {
            Density::Standard => base,
            Density::Compact => Self {
                window_margin: 16.0,
                panel_pad: 12.0,
                pane_inset: 8.0,
                splitter_width: 10.0,
                sidebar_width: 260.0,
                right_panel_width: 300.0,
                bottom_panel_height: 88.0,
                toolbar_height: 40.0,
                button_height: 28.0,
                button_padding_x: 12.0,
                input_height: 28.0,
                input_padding_x: 10.0,
                checkbox_size: 14.0,
                tab_height: 32.0,
                tab_padding_x: 12.0,
                header_height: 28.0,
                album_row_height: 28.0,
                track_row_height: 22.0,
                collection_row_height: 28.0,
                group_row_height: 24.0,
                speed_ring_size: 44.0,
                speed_ring_stroke: 3.0,
                ..base
            },
            Density::UltraCompact => Self {
                window_margin: 12.0,
                panel_pad: 8.0,
                pane_inset: 4.0,
                splitter_width: 8.0,
                sidebar_width: 240.0,
                right_panel_width: 280.0,
                bottom_panel_height: 80.0,
                toolbar_height: 36.0,
                button_height: 24.0,
                button_padding_x: 8.0,
                input_height: 24.0,
                input_padding_x: 8.0,
                checkbox_size: 12.0,
                tab_height: 28.0,
                tab_padding_x: 8.0,
                header_height: 24.0,
                album_row_height: 22.0,
                track_row_height: 19.0,
                collection_row_height: 22.0,
                group_row_height: 20.0,
                speed_ring_size: 40.0,
                speed_ring_stroke: 3.0,
                ..base
            },
        }
    }
}

// ═══════════════════════════════════════════════════════════════════════
// TYPOGRAPHY
// ═══════════════════════════════════════════════════════════════════════

#[derive(Debug, Clone, Copy)]
struct FontSizes {
    heading_xl: f32,
    heading_lg: f32,
    heading_md: f32,
    heading_sm: f32,
    body_lg: f32,
    body_md: f32,
    body_sm: f32,
    caption: f32,
    mono_md: f32,
    mono_sm: f32,
}

impl FontSizes {
    fn standard() -> Self {
        Self {
            heading_xl: 22.0,
            heading_lg: 18.0,
            heading_md: 15.0,
            heading_sm: 13.0,
            body_lg: 14.0,
            body_md: 13.0,
            body_sm: 12.0,
            caption: 11.0,
            mono_md: 13.5,
            mono_sm: 11.5,
        }
    }
}

// ═══════════════════════════════════════════════════════════════════════
// SAMPLE DATA
// ═══════════════════════════════════════════════════════════════════════

#[derive(Debug, Clone)]
struct SampleAlbum {
    id: usize,
    year: String,
    artist: String,
    album: String,
    tracks: Vec<SampleTrack>,
    expanded: bool,
    download_state: DownloadState,
    progress: f32,
    speed_bps: f64,
    format: String,
    audio: String,
    cover_color: Color32,
}

#[derive(Debug, Clone)]
struct SampleTrack {
    number: usize,
    title: String,
    duration: String,
    audio: String,
    format: String,
    selected: bool,
    download_state: DownloadState,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum DownloadState {
    Idle,
    Queued,
    Downloading,
    Completed,
    Failed,
    Paused,
}

#[derive(Debug, Clone)]
struct SampleCollectionAlbum {
    id: usize,
    artist: String,
    album: String,
    year: String,
    track_count: usize,
    format: String,
    cover_color: Color32,
}

fn generate_queue_data() -> Vec<SampleAlbum> {
    let albums = [
        (
            "2024",
            "Jenny Hval",
            "Iris Silver Mist",
            9,
            "FLAC",
            "44.1/16",
            Color32::from_rgb(90, 60, 120),
        ),
        (
            "2023",
            "FKA twigs",
            "Eusexua",
            11,
            "FLAC",
            "48/24",
            Color32::from_rgb(180, 40, 60),
        ),
        (
            "2024",
            "André 3000",
            "New Blue Sun",
            8,
            "MP3",
            "44.1/16",
            Color32::from_rgb(40, 120, 160),
        ),
        (
            "2023",
            "Caroline Polachek",
            "Desire, I Want to Turn Into You",
            12,
            "FLAC",
            "48/24",
            Color32::from_rgb(220, 180, 60),
        ),
        (
            "2024",
            "Jessica Pratt",
            "Here in the Pitch",
            10,
            "FLAC",
            "44.1/16",
            Color32::from_rgb(100, 160, 90),
        ),
        (
            "2023",
            "Kali Malone",
            "All Life Long",
            6,
            "FLAC",
            "96/24",
            Color32::from_rgb(60, 60, 60),
        ),
    ];

    albums
        .into_iter()
        .enumerate()
        .map(
            |(i, (year, artist, album, track_count, format, audio, cover_color))| {
                let tracks = (1..=track_count)
                    .map(|n| SampleTrack {
                        number: n,
                        title: format!("Track {n}"),
                        duration: format!("{}:{:02}", 3 + (n % 5), (n * 7) % 60),
                        audio: audio.to_string(),
                        format: format.to_string(),
                        selected: n <= 2,
                        download_state: if n <= 2 {
                            DownloadState::Completed
                        } else {
                            DownloadState::Idle
                        },
                    })
                    .collect();

                let (download_state, progress, speed) = match i % 4 {
                    0 => (DownloadState::Downloading, 0.45, 2400000.0),
                    1 => (DownloadState::Completed, 1.0, 0.0),
                    2 => (DownloadState::Failed, 0.0, 0.0),
                    _ => (DownloadState::Queued, 0.0, 0.0),
                };

                SampleAlbum {
                    id: i,
                    year: year.into(),
                    artist: artist.into(),
                    album: album.into(),
                    tracks,
                    expanded: i == 0,
                    download_state,
                    progress,
                    speed_bps: speed,
                    format: format.into(),
                    audio: audio.into(),
                    cover_color,
                }
            },
        )
        .collect()
}

fn generate_collection_data() -> Vec<SampleCollectionAlbum> {
    let albums = [
        (
            "Jenny Hval",
            "Iris Silver Mist",
            "2024",
            9,
            "FLAC",
            Color32::from_rgb(90, 60, 120),
        ),
        (
            "FKA twigs",
            "Eusexua",
            "2023",
            11,
            "FLAC",
            Color32::from_rgb(180, 40, 60),
        ),
        (
            "André 3000",
            "New Blue Sun",
            "2024",
            8,
            "MP3",
            Color32::from_rgb(40, 120, 160),
        ),
        (
            "Caroline Polachek",
            "Desire, I Want to Turn Into You",
            "2023",
            12,
            "FLAC",
            Color32::from_rgb(220, 180, 60),
        ),
        (
            "Jessica Pratt",
            "Here in the Pitch",
            "2024",
            10,
            "FLAC",
            Color32::from_rgb(100, 160, 90),
        ),
        (
            "Kali Malone",
            "All Life Long",
            "2023",
            6,
            "FLAC",
            Color32::from_rgb(60, 60, 60),
        ),
        (
            "Megan Thee Stallion",
            "Megan",
            "2024",
            18,
            "MP3",
            Color32::from_rgb(200, 80, 140),
        ),
        (
            "Beyoncé",
            "Cowboy Carter",
            "2024",
            27,
            "FLAC",
            Color32::from_rgb(210, 170, 80),
        ),
        (
            "Charli XCX",
            "Brat",
            "2024",
            15,
            "FLAC",
            Color32::from_rgb(120, 200, 60),
        ),
        (
            "Tyler, the Creator",
            "Chromakopia",
            "2024",
            14,
            "FLAC",
            Color32::from_rgb(80, 140, 200),
        ),
    ];

    albums
        .into_iter()
        .enumerate()
        .map(
            |(i, (artist, album, year, track_count, format, cover_color))| SampleCollectionAlbum {
                id: i,
                artist: artist.into(),
                album: album.into(),
                year: year.into(),
                track_count,
                format: format.into(),
                cover_color,
            },
        )
        .collect()
}

// ═══════════════════════════════════════════════════════════════════════
// UI HELPERS
// ═══════════════════════════════════════════════════════════════════════

fn paint_speed_ring(
    ui: &mut Ui,
    tokens: &DesignTokens,
    fonts: &FontSizes,
    progress: f32,
    speed_bps: f64,
    center_text: &str,
) {
    let size = tokens.speed_ring_size;
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    let center = rect.center();
    let radius = (size - tokens.speed_ring_stroke) / 2.0;

    // Track
    ui.painter().circle_stroke(
        center,
        radius,
        Stroke::new(tokens.speed_ring_stroke, tokens.border_subtle),
    );

    // Progress
    if progress > 0.0 {
        let angle = progress * std::f32::consts::TAU - std::f32::consts::FRAC_PI_2;
        ui.painter().add(egui::Shape::Path(egui::epaint::PathShape {
            points: (0..=32)
                .map(|i| {
                    let a = -std::f32::consts::FRAC_PI_2 + angle * (i as f32 / 32.0);
                    center + Vec2::new(radius * a.cos(), radius * a.sin())
                })
                .collect(),
            closed: false,
            fill: Color32::TRANSPARENT,
            stroke: Stroke::new(tokens.speed_ring_stroke, tokens.speed_ring_color).into(),
        }));
    }

    // Center text
    ui.painter().text(
        center,
        egui::Align2::CENTER_CENTER,
        center_text,
        FontId::proportional(fonts.mono_md.min(13.0)),
        tokens.text_primary,
    );
}

fn format_speed(bps: f64) -> String {
    if bps >= 1_048_576.0 {
        format!("{:.1} MiB/s", bps / 1_048_576.0)
    } else if bps >= 1024.0 {
        format!("{:.1} KiB/s", bps / 1024.0)
    } else {
        format!("{:.0} B/s", bps)
    }
}

fn state_color(tokens: &DesignTokens, state: DownloadState) -> Color32 {
    match state {
        DownloadState::Completed => tokens.success,
        DownloadState::Downloading => tokens.warning,
        DownloadState::Failed => tokens.error,
        DownloadState::Paused => tokens.warning,
        DownloadState::Queued => tokens.accent_primary,
        DownloadState::Idle => tokens.text_muted,
    }
}

fn state_bg_color(tokens: &DesignTokens, state: DownloadState) -> Color32 {
    match state {
        DownloadState::Completed => tokens.success_bg,
        DownloadState::Downloading => tokens.warning_bg,
        DownloadState::Failed => tokens.error_bg,
        _ => tokens.bg_surface,
    }
}

fn draw_button(
    ui: &mut Ui,
    tokens: &DesignTokens,
    fonts: &FontSizes,
    text: &str,
    primary: bool,
    enabled: bool,
) -> egui::Response {
    let height = tokens.button_height;
    let padding_x = tokens.button_padding_x;
    let radius = tokens.radius_sm;

    let (bg, text_color, hover_bg) = if primary {
        (
            tokens.accent_primary,
            tokens.text_on_accent,
            tokens.accent_hover,
        )
    } else {
        (tokens.bg_surface, tokens.text_primary, tokens.bg_secondary)
    };

    let disabled = !enabled;
    let visuals = if disabled {
        (bg.gamma_multiply(0.5), text_color.gamma_multiply(0.5))
    } else {
        (bg, text_color)
    };

    let (rect, response) = ui.allocate_exact_size(
        Vec2::new(ui.available_width().min(200.0), height),
        Sense::click(),
    );

    let is_hovered = response.hovered() && !disabled;
    let is_pressed = response.is_pointer_button_down_on() && !disabled;

    let final_bg = if disabled {
        visuals.0
    } else if is_pressed {
        hover_bg.gamma_multiply(0.9)
    } else if is_hovered {
        hover_bg
    } else {
        visuals.0
    };

    ui.painter().rect_filled(rect, radius, final_bg);
    if !primary {
        ui.painter().rect_stroke(
            rect.shrink(0.5),
            radius,
            Stroke::new(
                tokens.border_width,
                if is_hovered && !disabled {
                    tokens.border_default
                } else {
                    tokens.border_subtle
                },
            ),
            StrokeKind::Middle,
        );
    }

    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        text,
        FontId::proportional(fonts.body_lg),
        if disabled { visuals.1 } else { text_color },
    );

    response
}

fn draw_input(
    ui: &mut Ui,
    tokens: &DesignTokens,
    fonts: &FontSizes,
    value: &mut String,
    hint: &str,
    width: f32,
) -> egui::Response {
    let height = tokens.input_height;
    let radius = tokens.radius_sm;
    let padding = tokens.input_padding_x;

    let response = ui.add_sized(
        [width, height],
        egui::TextEdit::singleline(value)
            .hint_text(hint)
            .font(FontId::proportional(fonts.body_lg))
            .margin(Vec2::new(padding, (height - fonts.body_lg) / 2.0)),
    );

    if response.has_focus() {
        ui.painter().rect_stroke(
            response.rect.shrink(0.5),
            radius,
            Stroke::new(tokens.focus_ring_width, tokens.border_focus),
            StrokeKind::Middle,
        );
    } else if response.hovered() {
        ui.painter().rect_stroke(
            response.rect.shrink(0.5),
            radius,
            Stroke::new(tokens.border_width, tokens.border_default),
            StrokeKind::Middle,
        );
    } else {
        ui.painter().rect_stroke(
            response.rect.shrink(0.5),
            radius,
            Stroke::new(tokens.border_width, tokens.border_subtle),
            StrokeKind::Middle,
        );
    }
    ui.painter()
        .rect_filled(response.rect, radius, tokens.bg_surface);

    response
}

fn draw_tab_bar(
    ui: &mut Ui,
    tokens: &DesignTokens,
    fonts: &FontSizes,
    tabs: &[(&str, bool)],
    mut on_click: impl FnMut(usize),
) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        for (i, (label, active)) in tabs.iter().enumerate() {
            let rect = ui
                .allocate_exact_size(Vec2::new(120.0, tokens.tab_height), Sense::click())
                .0;

            let is_hovered = ui.rect_contains_pointer(rect);

            if *active {
                ui.painter().rect_filled(rect, 0.0, tokens.bg_secondary);
                ui.painter().hline(
                    rect.left()..=rect.right(),
                    rect.bottom(),
                    Stroke::new(2.0, tokens.accent_primary),
                );
            } else if is_hovered {
                ui.painter().rect_filled(rect, 0.0, tokens.bg_tertiary);
            }

            ui.painter().text(
                rect.center(),
                Align2::CENTER_CENTER,
                *label,
                FontId::proportional(fonts.body_lg),
                if *active {
                    tokens.accent_primary
                } else {
                    tokens.text_secondary
                },
            );

            if ui
                .interact(rect, Id::unique(format!("tab_{i}")), Sense::click())
                .clicked()
            {
                on_click(i);
            }
        }
    });
}

fn draw_sidebar_nav(
    ui: &mut Ui,
    tokens: &DesignTokens,
    fonts: &FontSizes,
    items: &[(&str, bool)],
    mut on_click: impl FnMut(usize),
) {
    for (i, (label, active)) in items.iter().enumerate() {
        let height = 40.0;
        let rect = ui
            .allocate_exact_size(Vec2::new(ui.available_width(), height), Sense::click())
            .0;

        let is_hovered = ui.rect_contains_pointer(rect);

        if *active {
            ui.painter()
                .rect_filled(rect, 0.0, tokens.accent_primary.linear_multiply(0.12));
            ui.painter().vline(
                rect.left(),
                rect.top()..=rect.bottom(),
                Stroke::new(3.0, tokens.accent_primary),
            );
        } else if is_hovered {
            ui.painter().rect_filled(rect, 0.0, tokens.bg_tertiary);
        }

        ui.painter().text(
            rect.left_center() + Vec2::new(tokens.panel_pad, 0.0),
            Align2::LEFT_CENTER,
            *label,
            FontId::proportional(fonts.body_lg),
            if *active {
                tokens.accent_primary
            } else {
                tokens.text_primary
            },
        );

        if ui
            .interact(rect, Id::unique(format!("nav_{i}")), Sense::click())
            .clicked()
        {
            on_click(i);
        }
    }
}

// ═══════════════════════════════════════════════════════════════════════
// SCREEN COMPONENTS
// ═══════════════════════════════════════════════════════════════════════

#[derive(Debug, Clone, Copy, PartialEq)]
enum Screen {
    MainQueue,
    Collection,
    Settings,
    About,
}

struct PrototypeApp {
    // State
    current_screen: Screen,
    theme: Theme,
    density: Density,

    // Data
    queue_data: Vec<SampleAlbum>,
    collection_data: Vec<SampleCollectionAlbum>,

    // UI State
    selected_queue_idx: Option<usize>,
    selected_collection_idx: Option<usize>,
    queue_search: String,
    collection_search: String,
    settings_category: usize,
    settings_search: String,

    // Links panel
    links_text: String,

    // Settings draft
    download_path: String,
    pattern: String,
    theme_setting: Theme,
    density_setting: Density,
}

impl Default for PrototypeApp {
    fn default() -> Self {
        Self {
            current_screen: Screen::MainQueue,
            theme: Theme::Light,
            density: Density::Standard,
            queue_data: generate_queue_data(),
            collection_data: generate_collection_data(),
            selected_queue_idx: Some(0),
            selected_collection_idx: None,
            queue_search: String::new(),
            collection_search: String::new(),
            settings_category: 0,
            settings_search: String::new(),
            links_text: "https://jennyhval.bandcamp.com/album/iris-silver-mist\nhttps://fkatwigs.bandcamp.com/album/eusexua\nhttps://andre3000.bandcamp.com/album/new-blue-sun".into(),
            download_path: "/home/user/Music".into(),
            pattern: "%artist%/%album%/%track% - %title%".into(),
            theme_setting: Theme::System,
            density_setting: Density::Standard,
        }
    }
}

impl PrototypeApp {
    fn tokens(&self) -> DesignTokens {
        DesignTokens::for_theme_density(self.theme, self.density)
    }

    fn fonts(&self) -> FontSizes {
        FontSizes::standard()
    }

    fn setup_fonts(&self, ctx: &Context) {
        let fonts = FontSizes::standard();
        let mut style = (*ctx.style_of(egui::Theme::Light)).clone();

        style.text_styles = [
            (
                TextStyle::Heading,
                FontId::new(fonts.heading_xl, FontFamily::Proportional),
            ),
            (
                TextStyle::Body,
                FontId::new(fonts.body_lg, FontFamily::Proportional),
            ),
            (
                TextStyle::Monospace,
                FontId::new(fonts.mono_md, FontFamily::Monospace),
            ),
            (
                TextStyle::Button,
                FontId::new(fonts.body_lg, FontFamily::Proportional),
            ),
            (
                TextStyle::Small,
                FontId::new(fonts.body_sm, FontFamily::Proportional),
            ),
        ]
        .into();

        ctx.set_style_of(egui::Theme::Light, style);
    }

    fn render_toolbar(&mut self, ui: &mut Ui, tokens: &DesignTokens, fonts: &FontSizes) {
        let height = tokens.toolbar_height;
        Frame::new()
            .fill(tokens.bg_surface)
            .inner_margin(tokens.panel_pad)
            .show(ui, |ui| {
                ui.set_min_height(height);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 12.0;

                    // Fetch Links button (primary)
                    if draw_button(ui, tokens, fonts, "Fetch Links", true, true).clicked() {
                        // Prototype: add a new item
                        self.queue_data.insert(
                            0,
                            SampleAlbum {
                                id: self.queue_data.len(),
                                year: "2024".into(),
                                artist: "New Artist".into(),
                                album: "New Album".into(),
                                tracks: vec![SampleTrack {
                                    number: 1,
                                    title: "Track 1".into(),
                                    duration: "3:30".into(),
                                    audio: "44.1/16".into(),
                                    format: "FLAC".into(),
                                    selected: false,
                                    download_state: DownloadState::Idle,
                                }],
                                expanded: true,
                                download_state: DownloadState::Queued,
                                progress: 0.0,
                                speed_bps: 0.0,
                                format: "FLAC".into(),
                                audio: "44.1/16".into(),
                                cover_color: Color32::from_rgb(120, 120, 180),
                            },
                        );
                    }

                    // Queue / Collection tabs
                    let view_tabs = [
                        ("Queue", self.current_screen == Screen::MainQueue),
                        ("Collection", self.current_screen == Screen::Collection),
                    ];
                    draw_tab_bar(ui, tokens, fonts, &view_tabs, |i| {
                        self.current_screen = match i {
                            0 => Screen::MainQueue,
                            1 => Screen::Collection,
                            _ => self.current_screen,
                        };
                    });

                    ui.add_space(20.0);

                    // Search
                    let search_width = 280.0;
                    draw_input(
                        ui,
                        tokens,
                        fonts,
                        &mut self.queue_search,
                        "Search queue...",
                        search_width,
                    );
                    if self.current_screen == Screen::Collection {
                        draw_input(
                            ui,
                            tokens,
                            fonts,
                            &mut self.collection_search,
                            "Search collection...",
                            search_width,
                        );
                    }

                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        // Settings button
                        if draw_button(ui, tokens, fonts, "⚙", false, true).clicked() {
                            self.current_screen = Screen::Settings;
                        }
                        // About button
                        if draw_button(ui, tokens, fonts, "?", false, true).clicked() {
                            self.current_screen = Screen::About;
                        }
                        // Theme toggle
                        let theme_label = match self.theme {
                            Theme::Light => "☀",
                            Theme::Dark => "🌙",
                            Theme::System => "⚙",
                        };
                        if draw_button(ui, tokens, fonts, theme_label, false, true).clicked() {
                            self.theme = match self.theme {
                                Theme::Light => Theme::Dark,
                                Theme::Dark => Theme::System,
                                Theme::System => Theme::Light,
                            };
                        }
                    });
                });
            });
    }

    fn render_left_panel(&mut self, ui: &mut Ui, tokens: &DesignTokens, fonts: &FontSizes) {
        Frame::new()
            .fill(tokens.bg_surface)
            .inner_margin(tokens.panel_pad)
            .show(ui, |ui| {
                ui.vertical(|ui| {
                    // Links editor
                    ui.label(RichText::new("Links").size(fonts.heading_sm).color(tokens.text_primary).strong());
                    ui.add_space(8.0);

                    let available_height = ui.available_height() - 120.0;
                    Frame::new()
                        .fill(tokens.bg_primary)
                        .stroke(Stroke::new(tokens.border_width, tokens.border_subtle))
                        .corner_radius(tokens.radius_md)
                        .inner_margin(8.0)
                        .show(ui, |ui| {
                            ui.set_min_height(available_height.max(200.0));
                            egui::ScrollArea::vertical()
                                .id_salt("links_scroll")
                                .show(ui, |ui| {
                                    ui.add_sized(
                                        [ui.available_width(), available_height.max(200.0)],
                                        egui::TextEdit::multiline(&mut self.links_text)
                                            .font(FontId::monospace(fonts.mono_md))
                                            .hint_text("https://artist.bandcamp.com/album/...")
                                            .desired_width(f32::INFINITY),
                                    );
                                });
                        });

                    ui.add_space(12.0);

                    // Log
                    ui.label(RichText::new("Log").size(fonts.heading_sm).color(tokens.text_primary).strong());
                    ui.add_space(8.0);

                    Frame::new()
                        .fill(tokens.bg_primary)
                        .stroke(Stroke::new(tokens.border_width, tokens.border_subtle))
                        .corner_radius(tokens.radius_md)
                        .inner_margin(8.0)
                        .show(ui, |ui| {
                            ui.set_min_height(150.0);
                            egui::ScrollArea::vertical()
                                .id_salt("log_scroll")
                                .show(ui, |ui| {
                                    let logs = [
                                        "[INFO] Application started",
                                        "[INFO] Loading configuration from /home/user/.config/freecamp/config.json",
                                        "[INFO] Bandcamp session restored",
                                        "[INFO] Queue loaded: 6 items",
                                        "[DOWNLOAD] Starting: Jenny Hval - Iris Silver Mist",
                                        "[DOWNLOAD] Track 1/9: 2.4 MiB/s",
                                        "[DOWNLOAD] Track 2/9: 1.8 MiB/s",
                                        "[DOWNLOAD] Completed: Iris Silver Mist",
                                        "[INFO] Fetching collection...",
                                        "[INFO] Collection updated: 10 albums",
                                    ];
                                    for log in logs {
                                        ui.label(RichText::new(log).size(fonts.mono_sm).color(tokens.text_secondary).font(FontId::monospace(fonts.mono_sm)));
                                    }
                                });
                        });
                });
            });
    }

    fn render_queue_table(&mut self, ui: &mut Ui, tokens: &DesignTokens, fonts: &FontSizes) {
        let filtered: Vec<_> = self
            .queue_data
            .iter()
            .filter(|a| {
                if self.queue_search.is_empty() {
                    return true;
                }
                let q = self.queue_search.to_lowercase();
                a.artist.to_lowercase().contains(&q)
                    || a.album.to_lowercase().contains(&q)
                    || a.year.contains(&q)
                    || a.tracks.iter().any(|t| t.title.to_lowercase().contains(&q))
            })
            .collect();

        let row_height = tokens.album_row_height;
        let track_height = tokens.track_row_height;

        TableBuilder::new(ui)
            .id_salt("queue_table")
            .resizable(true)
            .striped(false)
            .cell_layout(Layout::left_to_right(Align::Center))
            .column(Column::exact(36.0).resizable(false)) // Checkbox
            .column(Column::initial(58.0).at_least(48.0)) // Year
            .column(Column::initial(180.0).at_least(100.0)) // Artist
            .column(Column::initial(320.0).at_least(150.0)) // Album
            .column(Column::initial(220.0).at_least(120.0)) // Title
            .column(Column::initial(76.0).at_least(60.0)) // Time
            .column(Column::initial(76.0).at_least(60.0)) // Audio
            .column(Column::initial(84.0).at_least(70.0)) // Format
            .header(tokens.header_height, |mut header| {
                let titles = [
                    "", "Year", "Artist", "Album", "Title", "Time", "Audio", "Format",
                ];
                for (i, title) in titles.iter().enumerate() {
                    header.col(|ui| {
                        let mut label = RichText::new(*title).size(fonts.heading_sm).strong();
                        if i == 0 {
                            label = label.color(tokens.text_muted);
                        } else {
                            label = label.color(tokens.text_secondary);
                        }
                        ui.add_space(tokens.panel_pad / 2.0);
                        ui.label(label);
                    });
                }
            })
            .body(|mut body| {
                let mut row_idx = 0;
                for (album_idx, album) in filtered.iter().enumerate() {
                    // Album row
                    let is_selected = self.selected_queue_idx == Some(album_idx);
                    let row_bg = if is_selected {
                        tokens.accent_primary.linear_multiply(0.12)
                    } else if album_idx % 2 == 1 {
                        tokens.bg_secondary
                    } else {
                        tokens.bg_surface
                    };
                    let state_bg = state_bg_color(tokens, album.download_state);
                    let final_bg = if album.download_state != DownloadState::Idle {
                        state_bg
                    } else {
                        row_bg
                    };

                    body.row(row_height, |mut row| {
                        row.set_selected(is_selected);
                        row.col(|ui| {
                            ui.painter().rect_filled(ui.max_rect(), 0.0, final_bg);
                            let checkbox_rect = ui
                                .allocate_exact_size(
                                    Vec2::splat(tokens.checkbox_size),
                                    Sense::click(),
                                )
                                .0;
                            let checked = album.tracks.iter().all(|t| t.selected);
                            let partial = album.tracks.iter().any(|t| t.selected) && !checked;
                            ui.painter().rect_stroke(
                                checkbox_rect.shrink(2.0),
                                2.0,
                                Stroke::new(
                                    1.5,
                                    if is_selected {
                                        tokens.accent_primary
                                    } else {
                                        tokens.border_default
                                    },
                                ),
                                StrokeKind::Middle,
                            );
                            if checked || partial {
                                ui.painter().text(
                                    checkbox_rect.center(),
                                    Align2::CENTER_CENTER,
                                    if checked { "✓" } else { "−" },
                                    FontId::proportional(fonts.body_lg),
                                    if checked {
                                        tokens.accent_primary
                                    } else {
                                        tokens.text_secondary
                                    },
                                );
                            }
                        });
                        for (i, text) in [
                            &album.year,
                            &album.artist,
                            &album.album,
                            "",
                            &album
                                .tracks
                                .first()
                                .map(|t| t.duration.as_str())
                                .unwrap_or(""),
                            &album.audio,
                            &album.format,
                        ]
                        .iter()
                        .enumerate()
                        {
                            row.col(|ui| {
                                ui.painter().rect_filled(ui.max_rect(), 0.0, final_bg);
                                let color = if i == 0 {
                                    tokens.text_muted
                                } else {
                                    tokens.text_primary
                                };
                                ui.add_space(tokens.panel_pad / 2.0);
                                ui.label(
                                    RichText::new(if text.is_empty() { "—" } else { text })
                                        .size(if i == 0 { fonts.caption } else { fonts.body_md })
                                        .color(color),
                                );
                            });
                        }
                    });
                    row_idx += 1;

                    // Track rows
                    if album.expanded {
                        for track in &album.tracks {
                            let track_selected = track.selected;
                            let track_bg = if track_selected {
                                tokens.accent_primary.linear_multiply(0.12)
                            } else if row_idx % 2 == 1 {
                                tokens.bg_secondary
                            } else {
                                tokens.bg_surface
                            };
                            let track_state_bg = state_bg_color(tokens, track.download_state);
                            let final_track_bg = if track.download_state != DownloadState::Idle {
                                track_state_bg
                            } else {
                                track_bg
                            };

                            body.row(track_height, |mut row| {
                                row.set_selected(track_selected);
                                row.col(|ui| {
                                    ui.painter().rect_filled(ui.max_rect(), 0.0, final_track_bg);
                                    let checkbox_rect = ui
                                        .allocate_exact_size(
                                            Vec2::splat(tokens.checkbox_size),
                                            Sense::click(),
                                        )
                                        .0;
                                    ui.painter().rect_stroke(
                                        checkbox_rect.shrink(2.0),
                                        2.0,
                                        Stroke::new(1.5, tokens.border_default),
                                        StrokeKind::Middle,
                                    );
                                    if track_selected {
                                        ui.painter().text(
                                            checkbox_rect.center(),
                                            Align2::CENTER_CENTER,
                                            "✓",
                                            FontId::proportional(fonts.body_lg),
                                            tokens.accent_primary,
                                        );
                                    }
                                });
                                row.col(|ui| {
                                    ui.painter().rect_filled(ui.max_rect(), 0.0, final_track_bg);
                                    ui.label(
                                        RichText::new("")
                                            .size(fonts.caption)
                                            .color(tokens.text_muted),
                                    );
                                });
                                row.col(|ui| {
                                    ui.painter().rect_filled(ui.max_rect(), 0.0, final_track_bg);
                                    ui.label(
                                        RichText::new("")
                                            .size(fonts.caption)
                                            .color(tokens.text_muted),
                                    );
                                });
                                row.col(|ui| {
                                    ui.painter().rect_filled(ui.max_rect(), 0.0, final_track_bg);
                                    ui.label(
                                        RichText::new("")
                                            .size(fonts.caption)
                                            .color(tokens.text_muted),
                                    );
                                });
                                row.col(|ui| {
                                    ui.painter().rect_filled(ui.max_rect(), 0.0, final_track_bg);
                                    ui.add_space(tokens.panel_pad / 2.0);
                                    ui.label(
                                        RichText::new(&track.title)
                                            .size(fonts.body_md)
                                            .color(tokens.text_primary),
                                    );
                                });
                                row.col(|ui| {
                                    ui.painter().rect_filled(ui.max_rect(), 0.0, final_track_bg);
                                    ui.label(
                                        RichText::new(&track.duration)
                                            .size(fonts.body_md)
                                            .color(tokens.text_secondary),
                                    );
                                });
                                row.col(|ui| {
                                    ui.painter().rect_filled(ui.max_rect(), 0.0, final_track_bg);
                                    ui.label(
                                        RichText::new(&track.audio)
                                            .size(fonts.caption)
                                            .color(tokens.text_secondary),
                                    );
                                });
                                row.col(|ui| {
                                    ui.painter().rect_filled(ui.max_rect(), 0.0, final_track_bg);
                                    ui.label(
                                        RichText::new(&track.format)
                                            .size(fonts.caption)
                                            .color(tokens.text_secondary),
                                    );
                                });
                            });
                            row_idx += 1;
                        }
                    }
                }

                if filtered.is_empty() {
                    body.row(tokens.album_row_height * 4.0, |mut row| {
                        row.col(|ui| {
                            ui.vertical_centered(|ui| {
                                ui.add_space(40.0);
                                ui.label(RichText::new("📥").size(48.0).color(tokens.text_muted));
                                ui.add_space(12.0);
                                ui.label(
                                    RichText::new("No downloads yet")
                                        .size(fonts.heading_lg)
                                        .color(tokens.text_primary)
                                        .strong(),
                                );
                                ui.add_space(8.0);
                                ui.label(
                                    RichText::new(
                                        "Add Bandcamp album or track URLs to start downloading",
                                    )
                                    .size(fonts.body_lg)
                                    .color(tokens.text_secondary),
                                );
                                ui.add_space(16.0);
                                draw_button(ui, tokens, fonts, "Fetch Links", true, true);
                            });
                        });
                        for _ in 1..8 {
                            row.col(|ui| {});
                        }
                    });
                }
            });
    }

    fn render_collection_table(&mut self, ui: &mut Ui, tokens: &DesignTokens, fonts: &FontSizes) {
        let filtered: Vec<_> = self
            .collection_data
            .iter()
            .filter(|a| {
                if self.collection_search.is_empty() {
                    return true;
                }
                let q = self.collection_search.to_lowercase();
                a.artist.to_lowercase().contains(&q)
                    || a.album.to_lowercase().contains(&q)
                    || a.year.contains(&q)
                    || a.format.to_lowercase().contains(&q)
            })
            .collect();

        TableBuilder::new(ui)
            .id_salt("collection_table")
            .resizable(true)
            .striped(false)
            .cell_layout(Layout::left_to_right(Align::Center))
            .column(Column::exact(36.0).resizable(false))
            .column(Column::initial(58.0).at_least(48.0))
            .column(Column::initial(200.0).at_least(120.0))
            .column(Column::initial(340.0).at_least(180.0))
            .column(Column::initial(76.0).at_least(60.0))
            .column(Column::initial(84.0).at_least(70.0))
            .column(Column::initial(100.0).at_least(80.0))
            .header(tokens.header_height, |mut header| {
                for title in ["", "Year", "Artist", "Album", "Tracks", "Format", "Audio"] {
                    header.col(|ui| {
                        ui.add_space(tokens.panel_pad / 2.0);
                        ui.label(RichText::new(title).size(fonts.heading_sm).strong().color(tokens.text_secondary));
                    });
                }
            })
            .body(|mut body| {
                for (idx, album) in filtered.iter().enumerate() {
                    let is_selected = self.selected_collection_idx == Some(idx);
                    let row_bg = if is_selected { tokens.accent_primary.linear_multiply(0.12) } else if idx % 2 == 1 { tokens.bg_secondary } else { tokens.bg_surface };

                    body.row(tokens.collection_row_height, |mut row| {
                        row.set_selected(is_selected);
                        row.col(|ui| { ui.painter().rect_filled(ui.max_rect(), 0.0, row_bg); });
                        row.col(|ui| { ui.painter().rect_filled(ui.max_rect(), 0.0, row_bg); ui.label(RichText::new(&album.year).size(fonts.body_md).color(tokens.text_muted)); });
                        row.col(|ui| { ui.painter().rect_filled(ui.max_rect(), 0.0, row_bg); ui.add_space(tokens.panel_pad / 2.0); ui.label(RichText::new(&album.artist).size(fonts.body_lg).color(tokens.text_primary).strong()); });
                        row.col(|ui| { ui.painter().rect_filled(ui.max_rect(), 0.0, row_bg); ui.add_space(tokens.panel_pad / 2.0); ui.label(RichText::new(&album.album).size(fonts.body_lg).color(tokens.text_secondary)); });
                        row.col(|ui| { ui.painter().rect_filled(ui.max_rect(), 0.0, row_bg); ui.label(RichText::new(format!("{} tracks", album.track_count)).size(fonts.body_md).color(tokens.text_secondary)); });
                        row.col(|ui| { ui.painter().rect_filled(ui.max_rect(), 0.0, row_bg); ui.label(RichText::new(&album.format).size(fonts.caption).color(tokens.text_secondary)); });
                        row.col(|ui| { ui.painter().rect_filled(ui.max_rect(), 0.0, row_bg); ui.label(RichText::new("—").size(fonts.caption).color(tokens.text_muted)); });
                    });
                }

                if filtered.is_empty() {
                    body.row(tokens.collection_row_height * 4.0, |mut row| {
                        row.col(|ui| {
                            ui.vertical_centered(|ui| {
                                ui.add_space(40.0);
                                ui.label(RichText::new("🎵").size(48.0).color(tokens.text_muted));
                                ui.add_space(12.0);
                                ui.label(RichText::new("Collection empty").size(fonts.heading_lg).color(tokens.text_primary).strong());
                                ui.add_space(8.0);
                                ui.label(RichText::new("Configure your Bandcamp credentials in Settings, then fetch your collection").size(fonts.body_lg).color(tokens.text_secondary));
                                ui.add_space(16.0);
                                draw_button(ui, tokens, fonts, "Open Settings", true, true);
                            });
                        });
                        for _ in 1..7 { row.col(|ui| {}); }
                    });
                }
            });
    }

    fn render_right_panel(&mut self, ui: &mut Ui, tokens: &DesignTokens, fonts: &FontSizes) {
        Frame::new()
            .fill(tokens.bg_surface)
            .inner_margin(tokens.panel_pad)
            .show(ui, |ui| {
                // Detail tabs
                let detail_tabs = [("Metadata", true), ("Tracks", false), ("Log", false)];
                draw_tab_bar(ui, tokens, fonts, &detail_tabs, |_| {});

                ui.add_space(12.0);

                if let Some(idx) = self.selected_queue_idx {
                    if let Some(album) = self.queue_data.get(idx) {
                        // Cover artwork placeholder
                        let cover_size = 200.0;
                        let (rect, _) =
                            ui.allocate_exact_size(Vec2::splat(cover_size), Sense::hover());
                        ui.painter()
                            .rect_filled(rect, tokens.radius_md, album.cover_color);
                        ui.painter().text(
                            rect.center(),
                            Align2::CENTER_CENTER,
                            "🎵",
                            FontId::proportional(64.0),
                            Color32::from_rgba_unmultiplied(255, 255, 255, 180),
                        );

                        ui.add_space(16.0);

                        // Metadata grid
                        egui::Grid::new("metadata_grid")
                            .num_columns(2)
                            .spacing([24.0, 12.0])
                            .show(ui, |ui| {
                                let fields = [
                                    ("Artist", &album.artist),
                                    ("Album", &album.album),
                                    ("Year", &album.year),
                                    ("Format", &album.format),
                                    ("Audio", &album.audio),
                                    ("Tracks", &album.tracks.len().to_string()),
                                    ("Status", &format!("{:?}", album.download_state)),
                                ];
                                for (label, value) in fields {
                                    ui.label(
                                        RichText::new(label)
                                            .size(fonts.caption)
                                            .color(tokens.text_muted)
                                            .strong(),
                                    );
                                    ui.label(
                                        RichText::new(value)
                                            .size(fonts.body_lg)
                                            .color(tokens.text_primary),
                                    );
                                    ui.end_row();
                                }
                            });

                        ui.add_space(16.0);

                        // Progress bar if downloading
                        if album.download_state == DownloadState::Downloading {
                            ui.label(
                                RichText::new("Download Progress")
                                    .size(fonts.heading_sm)
                                    .color(tokens.text_primary)
                                    .strong(),
                            );
                            ui.add_space(8.0);
                            let (rect, _) = ui.allocate_exact_size(
                                Vec2::new(ui.available_width(), 8.0),
                                Sense::hover(),
                            );
                            ui.painter().rect_filled(rect, 4.0, tokens.bg_tertiary);
                            ui.painter().rect_filled(
                                egui::Rect::from_min_max(
                                    rect.min,
                                    egui::pos2(
                                        rect.min.x + rect.width() * album.progress,
                                        rect.max.y,
                                    ),
                                ),
                                4.0,
                                tokens.accent_primary,
                            );
                            ui.add_space(4.0);
                            ui.label(
                                RichText::new(format!(
                                    "{:.0}% • {}",
                                    album.progress * 100.0,
                                    format_speed(album.speed_bps)
                                ))
                                .size(fonts.caption)
                                .color(tokens.text_secondary),
                            );
                        }
                    }
                } else if let Some(idx) = self.selected_collection_idx {
                    if let Some(album) = self.collection_data.get(idx) {
                        let cover_size = 200.0;
                        let (rect, _) =
                            ui.allocate_exact_size(Vec2::splat(cover_size), Sense::hover());
                        ui.painter()
                            .rect_filled(rect, tokens.radius_md, album.cover_color);
                        ui.painter().text(
                            rect.center(),
                            Align2::CENTER_CENTER,
                            "🎵",
                            FontId::proportional(64.0),
                            Color32::from_rgba_unmultiplied(255, 255, 255, 180),
                        );

                        ui.add_space(16.0);

                        egui::Grid::new("collection_metadata")
                            .num_columns(2)
                            .spacing([24.0, 12.0])
                            .show(ui, |ui| {
                                let fields = [
                                    ("Artist", &album.artist),
                                    ("Album", &album.album),
                                    ("Year", &album.year),
                                    ("Format", &album.format),
                                    ("Tracks", &album.track_count.to_string()),
                                ];
                                for (label, value) in fields {
                                    ui.label(
                                        RichText::new(label)
                                            .size(fonts.caption)
                                            .color(tokens.text_muted)
                                            .strong(),
                                    );
                                    ui.label(
                                        RichText::new(value)
                                            .size(fonts.body_lg)
                                            .color(tokens.text_primary),
                                    );
                                    ui.end_row();
                                }
                            });
                    }
                } else {
                    ui.vertical_centered(|ui| {
                        ui.add_space(80.0);
                        ui.label(RichText::new("👆").size(48.0).color(tokens.text_muted));
                        ui.add_space(12.0);
                        ui.label(
                            RichText::new("Select an item")
                                .size(fonts.heading_lg)
                                .color(tokens.text_primary)
                                .strong(),
                        );
                        ui.add_space(8.0);
                        ui.label(
                            RichText::new("Choose an album or track from the list to see details")
                                .size(fonts.body_lg)
                                .color(tokens.text_secondary),
                        );
                    });
                }
            });
    }

    fn render_bottom_panel(&mut self, ui: &mut Ui, tokens: &DesignTokens, fonts: &FontSizes) {
        let total_active = self
            .queue_data
            .iter()
            .filter(|a| a.download_state == DownloadState::Downloading)
            .count();
        let total_completed = self
            .queue_data
            .iter()
            .filter(|a| a.download_state == DownloadState::Completed)
            .count();
        let total_failed = self
            .queue_data
            .iter()
            .filter(|a| a.download_state == DownloadState::Failed)
            .count();
        let current_speed = self
            .queue_data
            .iter()
            .find(|a| a.download_state == DownloadState::Downloading)
            .map(|a| a.speed_bps)
            .unwrap_or(0.0);

        Frame::new()
            .fill(tokens.bg_surface)
            .stroke(Stroke::new(tokens.border_width, tokens.border_subtle))
            .inner_margin(egui::Margin::symmetric(tokens.panel_pad as i8, 12))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    let total_w = ui.available_width();
                    let left_w = (total_w * 0.45).clamp(300.0, 600.0);

                    // Left: Path + Pattern
                    ui.vertical(|ui| {
                        ui.set_width(left_w);
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new("Path")
                                    .size(fonts.caption)
                                    .color(tokens.text_muted)
                                    .strong(),
                            );
                            draw_input(
                                ui,
                                tokens,
                                fonts,
                                &mut self.download_path,
                                "Download path",
                                (left_w - 80.0).max(200.0),
                            );
                            if draw_button(ui, tokens, fonts, "Browse", false, true).clicked() {
                                // Prototype: no-op
                            }
                        });
                        ui.add_space(8.0);
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new("Pattern")
                                    .size(fonts.caption)
                                    .color(tokens.text_muted)
                                    .strong(),
                            );
                            draw_input(
                                ui,
                                tokens,
                                fonts,
                                &mut self.pattern,
                                "Naming pattern",
                                (left_w - 80.0).max(200.0),
                            );
                        });
                    });

                    ui.add_space(24.0);

                    // Center: Speed Ring
                    ui.vertical(|ui| {
                        ui.set_width(tokens.speed_ring_size + 40.0);
                        ui.vertical_centered(|ui| {
                            paint_speed_ring(
                                ui,
                                tokens,
                                fonts,
                                if current_speed > 0.0 { 0.45 } else { 0.0 },
                                current_speed,
                                &format_speed(current_speed),
                            );
                            ui.add_space(8.0);
                            ui.label(
                                RichText::new(if current_speed > 0.0 {
                                    "Downloading"
                                } else {
                                    "Idle"
                                })
                                .size(fonts.caption)
                                .color(tokens.text_secondary),
                            );
                        });
                    });

                    ui.add_space(24.0);

                    // Right: Stats
                    ui.vertical(|ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 24.0;
                            let stat = |ui: &mut Ui, label: &str, value: &str, color: Color32| {
                                ui.vertical(|ui| {
                                    ui.label(
                                        RichText::new(value)
                                            .size(fonts.heading_md)
                                            .color(color)
                                            .strong(),
                                    );
                                    ui.label(
                                        RichText::new(label)
                                            .size(fonts.caption)
                                            .color(tokens.text_muted),
                                    );
                                });
                            };
                            stat(ui, "Active", &total_active.to_string(), tokens.warning);
                            stat(
                                ui,
                                "Completed",
                                &total_completed.to_string(),
                                tokens.success,
                            );
                            stat(ui, "Failed", &total_failed.to_string(), tokens.error);
                        });
                    });
                });
            });
    }

    fn render_settings(&mut self, ui: &mut Ui, tokens: &DesignTokens, fonts: &FontSizes) {
        let categories = [
            "Appearance",
            "Downloads",
            "Artwork",
            "Free downloads",
            "Configuration",
        ];

        ui.horizontal(|ui| {
            // Sidebar
            Frame::new()
                .fill(tokens.bg_surface)
                .inner_margin(Vec2::new(0.0, tokens.panel_pad))
                .show(ui, |ui| {
                    ui.set_width(tokens.sidebar_width);
                    ui.vertical(|ui| {
                        ui.add_space(tokens.panel_pad);
                        ui.label(
                            RichText::new("Settings")
                                .size(fonts.heading_lg)
                                .color(tokens.text_primary)
                                .strong(),
                        );
                        ui.add_space(20.0);
                        draw_sidebar_nav(
                            ui,
                            tokens,
                            fonts,
                            &categories
                                .iter()
                                .enumerate()
                                .map(|(i, c)| (*c, i == self.settings_category))
                                .collect::<Vec<_>>(),
                            |i| {
                                self.settings_category = i;
                            },
                        );
                        ui.add_space(20.0);
                        ui.separator();
                        ui.add_space(12.0);
                        draw_input(
                            ui,
                            tokens,
                            fonts,
                            &mut self.settings_search,
                            "Search settings...",
                            ui.available_width(),
                        );
                    });
                });

            ui.add_space(0.0);

            // Content
            Frame::new()
                .fill(tokens.bg_primary)
                .inner_margin(tokens.panel_pad)
                .show(ui, |ui| {
                    egui::ScrollArea::vertical().show(ui, |ui| match self.settings_category {
                        0 => self.render_appearance_settings(ui, tokens, fonts),
                        1 => self.render_downloads_settings(ui, tokens, fonts),
                        2 => self.render_artwork_settings(ui, tokens, fonts),
                        3 => self.render_free_downloads_settings(ui, tokens, fonts),
                        4 => self.render_configuration_settings(ui, tokens, fonts),
                        _ => {}
                    });
                });
        });
    }

    fn render_appearance_settings(
        &mut self,
        ui: &mut Ui,
        tokens: &DesignTokens,
        fonts: &FontSizes,
    ) {
        ui.label(
            RichText::new("Appearance")
                .size(fonts.heading_lg)
                .color(tokens.text_primary)
                .strong(),
        );
        ui.add_space(16.0);

        // Theme
        ui.label(
            RichText::new("Theme")
                .size(fonts.heading_md)
                .color(tokens.text_secondary)
                .strong(),
        );
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            for (i, (label, theme)) in [
                ("Light", Theme::Light),
                ("Dark", Theme::Dark),
                ("System", Theme::System),
            ]
            .iter()
            .enumerate()
            {
                let active = self.theme_setting == *theme;
                let resp = ui.selectable_label(active, *label);
                if resp.clicked() {
                    self.theme_setting = *theme;
                }
            }
        });
        ui.add_space(16.0);

        // Density
        ui.label(
            RichText::new("Interface Density")
                .size(fonts.heading_md)
                .color(tokens.text_secondary)
                .strong(),
        );
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            for (i, (label, density)) in [
                ("Standard", Density::Standard),
                ("Compact", Density::Compact),
                ("Ultra Compact", Density::UltraCompact),
            ]
            .iter()
            .enumerate()
            {
                let active = self.density_setting == *density;
                let resp = ui.selectable_label(active, *label);
                if resp.clicked() {
                    self.density_setting = *density;
                }
            }
        });
        ui.add_space(8.0);
        ui.label(
            RichText::new(
                "Controls spacing, row heights, and padding. Text sizes remain readable.",
            )
            .size(fonts.caption)
            .color(tokens.text_muted),
        );
        ui.add_space(16.0);

        // Language
        ui.label(
            RichText::new("Language")
                .size(fonts.heading_md)
                .color(tokens.text_secondary)
                .strong(),
        );
        ui.add_space(8.0);
        egui::ComboBox::from_id_salt("language")
            .selected_text("English")
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut 0, 0, "English");
                ui.selectable_value(&mut 0, 1, "Deutsch");
                ui.selectable_value(&mut 0, 2, "Español");
                ui.selectable_value(&mut 0, 3, "Français");
            });
    }

    fn render_downloads_settings(&mut self, ui: &mut Ui, tokens: &DesignTokens, fonts: &FontSizes) {
        ui.label(
            RichText::new("Downloads")
                .size(fonts.heading_lg)
                .color(tokens.text_primary)
                .strong(),
        );
        ui.add_space(16.0);

        ui.label(
            RichText::new("Download Location")
                .size(fonts.heading_md)
                .color(tokens.text_secondary)
                .strong(),
        );
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            draw_input(
                ui,
                tokens,
                fonts,
                &mut self.download_path,
                "Download path",
                400.0,
            );
            if draw_button(ui, tokens, fonts, "Browse", false, true).clicked() {}
        });
        ui.add_space(8.0);
        ui.label(
            RichText::new(
                "Where downloaded files are saved. Use the pattern below for subfolders.",
            )
            .size(fonts.caption)
            .color(tokens.text_muted),
        );
        ui.add_space(16.0);

        ui.label(
            RichText::new("Naming Pattern")
                .size(fonts.heading_md)
                .color(tokens.text_secondary)
                .strong(),
        );
        ui.add_space(8.0);
        draw_input(
            ui,
            tokens,
            fonts,
            &mut self.pattern,
            "%artist%/%album%/%track% - %title%",
            500.0,
        );
        ui.add_space(8.0);
        ui.label(
            RichText::new(
                "Variables: %artist%, %album%, %year%, %track%, %title%, %format%, %audio%",
            )
            .size(fonts.caption)
            .color(tokens.text_muted),
        );
        ui.add_space(16.0);

        ui.label(
            RichText::new("Concurrent Downloads")
                .size(fonts.heading_md)
                .color(tokens.text_secondary)
                .strong(),
        );
        ui.add_space(8.0);
        ui.add(egui::Slider::new(&mut 3, 1..=10).text("Simultaneous downloads"));
        ui.add_space(16.0);

        ui.label(
            RichText::new("Speed Limit")
                .size(fonts.heading_md)
                .color(tokens.text_secondary)
                .strong(),
        );
        ui.add_space(8.0);
        ui.add(egui::Slider::new(&mut 0, 0..=100).text("0 = unlimited (MiB/s)"));
    }

    fn render_artwork_settings(&mut self, ui: &mut Ui, tokens: &DesignTokens, fonts: &FontSizes) {
        ui.label(
            RichText::new("Artwork")
                .size(fonts.heading_lg)
                .color(tokens.text_primary)
                .strong(),
        );
        ui.add_space(16.0);

        ui.label(
            RichText::new("Embed Artwork")
                .size(fonts.heading_md)
                .color(tokens.text_secondary)
                .strong(),
        );
        ui.add_space(8.0);
        ui.checkbox(&mut true, "Embed cover art into downloaded files");
        ui.add_space(8.0);
        ui.label(
            RichText::new("When enabled, the album cover is embedded as ID3/FLAC metadata.")
                .size(fonts.caption)
                .color(tokens.text_muted),
        );
        ui.add_space(16.0);

        ui.label(
            RichText::new("Artwork Size")
                .size(fonts.heading_md)
                .color(tokens.text_secondary)
                .strong(),
        );
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            for (label, val) in [
                ("Small (300px)", 300),
                ("Medium (600px)", 600),
                ("Large (1200px)", 1200),
                ("Original", 0),
            ] {
                ui.radio_value(&mut 600, val, label);
            }
        });
        ui.add_space(16.0);

        ui.label(
            RichText::new("Save Artwork Files")
                .size(fonts.heading_md)
                .color(tokens.text_secondary)
                .strong(),
        );
        ui.add_space(8.0);
        ui.checkbox(&mut true, "Save cover.jpg/folder.jpg alongside audio files");
    }

    fn render_free_downloads_settings(
        &mut self,
        ui: &mut Ui,
        tokens: &DesignTokens,
        fonts: &FontSizes,
    ) {
        ui.label(
            RichText::new("Free Downloads")
                .size(fonts.heading_lg)
                .color(tokens.text_primary)
                .strong(),
        );
        ui.add_space(16.0);

        ui.label(
            RichText::new("Bandcamp Free Downloads")
                .size(fonts.heading_md)
                .color(tokens.text_secondary)
                .strong(),
        );
        ui.add_space(8.0);
        ui.checkbox(
            &mut true,
            "Allow downloading free (name-your-price $0) items",
        );
        ui.add_space(8.0);
        ui.label(RichText::new("When enabled, Freecamp will download items marked as free on Bandcamp without requiring payment.").size(fonts.caption).color(tokens.text_muted));
        ui.add_space(16.0);

        ui.label(
            RichText::new("Download Quality for Free Items")
                .size(fonts.heading_md)
                .color(tokens.text_secondary)
                .strong(),
        );
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            for (label, val) in [("Best available", 0), ("MP3 V0", 1), ("FLAC", 2)] {
                ui.radio_value(&mut 0, val, label);
            }
        });
    }

    fn render_configuration_settings(
        &mut self,
        ui: &mut Ui,
        tokens: &DesignTokens,
        fonts: &FontSizes,
    ) {
        ui.label(
            RichText::new("Configuration")
                .size(fonts.heading_lg)
                .color(tokens.text_primary)
                .strong(),
        );
        ui.add_space(16.0);

        ui.label(
            RichText::new("Portable Mode")
                .size(fonts.heading_md)
                .color(tokens.text_secondary)
                .strong(),
        );
        ui.add_space(8.0);
        ui.checkbox(
            &mut false,
            "Use portable data directory (data/ next to executable)",
        );
        ui.add_space(8.0);
        ui.label(RichText::new("When enabled, all data is stored in a 'data' folder next to the executable. No migration from existing locations.").size(fonts.caption).color(tokens.text_muted));
        ui.add_space(16.0);

        ui.label(
            RichText::new("Log Level")
                .size(fonts.heading_md)
                .color(tokens.text_secondary)
                .strong(),
        );
        ui.add_space(8.0);
        egui::ComboBox::from_id_salt("log_level")
            .selected_text("Info")
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut 0, 0, "Debug");
                ui.selectable_value(&mut 0, 1, "Info");
                ui.selectable_value(&mut 0, 2, "Warn");
                ui.selectable_value(&mut 0, 3, "Error");
            });
        ui.add_space(16.0);

        ui.label(
            RichText::new("Advanced")
                .size(fonts.heading_md)
                .color(tokens.text_secondary)
                .strong(),
        );
        ui.add_space(8.0);
        ui.checkbox(&mut false, "Enable experimental features");
        ui.checkbox(&mut false, "Send anonymous usage statistics");
    }

    fn render_about(&mut self, ui: &mut Ui, tokens: &DesignTokens, fonts: &FontSizes) {
        let width = 480.0;
        let height = 400.0;

        ui.vertical_centered(|ui| {
            ui.set_width(width);
            ui.add_space(24.0);

            // Logo
            let (rect, _) = ui.allocate_exact_size(Vec2::splat(120.0), Sense::hover());
            ui.painter()
                .rect_filled(rect, tokens.radius_md, tokens.accent_primary);
            ui.painter().text(
                rect.center(),
                Align2::CENTER_CENTER,
                "🎵",
                FontId::proportional(64.0),
                tokens.text_on_accent,
            );

            ui.add_space(24.0);

            // Title
            ui.label(
                RichText::new("Freecamp")
                    .size(fonts.heading_xl)
                    .color(tokens.text_primary)
                    .strong(),
            );
            ui.add_space(4.0);
            ui.label(
                RichText::new("v0.3.1")
                    .size(fonts.body_lg)
                    .color(tokens.text_secondary),
            );
            ui.add_space(4.0);
            ui.label(
                RichText::new("Bandcamp Collection Downloader")
                    .size(fonts.body_md)
                    .color(tokens.text_muted),
            );

            ui.add_space(24.0);
            ui.separator();
            ui.add_space(16.0);

            // Credits
            ui.horizontal(|ui| {
                ui.set_width(width - 48.0);
                ui.vertical(|ui| {
                    let credits = [
                        ("Concept & Management", "Peter Sølvert"),
                        ("GUI Redesign", "Muse Ember 1.1 (Meta)"),
                        ("Original CAPTCHA Idea", "Gemini (Google)"),
                        ("Architecture & Core", "ERNIE-5.5-Flash (Baidu)"),
                        ("CI & Release Pipeline", "GPT-6 (OpenAI)"),
                    ];
                    for (role, name) in credits {
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(role)
                                    .size(fonts.caption)
                                    .color(tokens.text_muted)
                                    .strong(),
                            );
                            ui.add_space(12.0);
                            ui.label(
                                RichText::new(name)
                                    .size(fonts.body_md)
                                    .color(tokens.text_primary),
                            );
                        });
                        ui.add_space(4.0);
                    }
                });
            });

            ui.add_space(16.0);
            ui.separator();
            ui.add_space(12.0);

            ui.label(
                RichText::new("MIT License")
                    .size(fonts.caption)
                    .color(tokens.text_muted)
                    .strong(),
            );
            ui.add_space(4.0);
            ui.label(
                RichText::new("github.com/usc-projects/freecamp")
                    .size(fonts.caption)
                    .color(tokens.text_muted),
            );

            ui.add_space(16.0);
            if draw_button(ui, tokens, fonts, "Close", false, true).clicked() {
                self.current_screen = Screen::MainQueue;
            }
        });
    }

    fn render_main_content(&mut self, ui: &mut Ui, tokens: &DesignTokens, fonts: &FontSizes) {
        match self.current_screen {
            Screen::MainQueue | Screen::Collection => {
                // Three-pane layout
                ui.horizontal(|ui| {
                    // Left panel
                    let left_width = tokens.sidebar_width;
                    Frame::new()
                        .fill(tokens.bg_surface)
                        .inner_margin(0.0)
                        .show(ui, |ui| {
                            ui.set_width(left_width);
                            self.render_left_panel(ui, tokens, fonts);
                        });

                    // Center panel
                    Frame::new()
                        .fill(tokens.bg_primary)
                        .inner_margin(egui::Margin::symmetric(
                            tokens.pane_inset as i8,
                            tokens.window_margin as i8,
                        ))
                        .show(ui, |ui| {
                            ui.vertical(|ui| {
                                if self.current_screen == Screen::MainQueue {
                                    self.render_queue_table(ui, tokens, fonts);
                                } else {
                                    self.render_collection_table(ui, tokens, fonts);
                                }
                            });
                        });

                    // Right panel
                    let right_width = tokens.right_panel_width;
                    Frame::new()
                        .fill(tokens.bg_surface)
                        .inner_margin(0.0)
                        .show(ui, |ui| {
                            ui.set_width(right_width);
                            self.render_right_panel(ui, tokens, fonts);
                        });
                });

                // Bottom panel
                ui.add_space(0.0);
                Frame::new()
                    .fill(tokens.bg_surface)
                    .inner_margin(0.0)
                    .show(ui, |ui| {
                        ui.set_height(tokens.bottom_panel_height);
                        self.render_bottom_panel(ui, tokens, fonts);
                    });
            }
            Screen::Settings => {
                self.render_settings(ui, tokens, fonts);
            }
            Screen::About => {
                self.render_about(ui, tokens, fonts);
            }
        }
    }
}

impl eframe::App for PrototypeApp {
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx();
        let tokens = self.tokens();
        let fonts = self.fonts();

        self.setup_fonts(ctx);

        // Apply theme colors
        let mut style = (*ctx.style_of(egui::Theme::Light)).clone();
        style.visuals.override_text_color = Some(tokens.text_primary);
        style.visuals.panel_fill = tokens.bg_primary;
        style.visuals.window_fill = tokens.bg_primary;
        style.visuals.extreme_bg_color = tokens.bg_surface;
        style.visuals.faint_bg_color = tokens.bg_secondary;
        style.visuals.widgets.noninteractive.bg_fill = tokens.bg_surface;
        style.visuals.widgets.noninteractive.bg_stroke =
            Stroke::new(tokens.border_width, tokens.border_subtle);
        style.visuals.widgets.inactive.bg_fill = tokens.bg_surface;
        style.visuals.widgets.inactive.bg_stroke =
            Stroke::new(tokens.border_width, tokens.border_subtle);
        style.visuals.widgets.hovered.bg_fill = tokens.bg_secondary;
        style.visuals.widgets.hovered.bg_stroke =
            Stroke::new(tokens.border_width, tokens.border_default);
        style.visuals.widgets.active.bg_fill = tokens.bg_tertiary;
        style.visuals.widgets.active.bg_stroke =
            Stroke::new(tokens.border_width, tokens.border_default);
        style.visuals.selection.bg_fill = tokens.accent_primary.linear_multiply(0.2);
        style.visuals.selection.stroke = Stroke::new(tokens.border_width, tokens.accent_primary);
        style.visuals.hyperlink_color = tokens.accent_primary;
        style.visuals.warn_fg_color = tokens.warning;
        style.visuals.error_fg_color = tokens.error;
        style.spacing.item_spacing = Vec2::new(tokens.panel_pad / 2.0, tokens.panel_pad / 4.0);
        style.spacing.button_padding = Vec2::new(
            tokens.button_padding_x,
            (tokens.button_height - fonts.body_lg) / 2.0,
        );
        style.spacing.indent = tokens.panel_pad;
        style.spacing.scroll = egui::style::ScrollStyle {
            bar_width: 8.0,
            bar_inner_margin: 4.0,
            bar_outer_margin: 0.0,
            handle_min_length: 32.0,
            ..Default::default()
        };
        ctx.set_style_of(egui::Theme::Light, style);

        // Top toolbar
        let toolbar_height = tokens.toolbar_height;
        let toolbar_rect = ui
            .allocate_exact_size(
                Vec2::new(ui.available_width(), toolbar_height),
                Sense::hover(),
            )
            .0;

        ui.put(toolbar_rect, |ui: &mut Ui| {
            Frame::new()
                .fill(tokens.bg_surface)
                .inner_margin(tokens.panel_pad)
                .show(ui, |ui| {
                    ui.set_min_height(toolbar_height);
                    self.render_toolbar(ui, &tokens, &fonts);
                })
                .response
        });

        // Bottom panel (for MainQueue and Collection)
        let bottom_height = if matches!(self.current_screen, Screen::MainQueue | Screen::Collection)
        {
            tokens.bottom_panel_height
        } else {
            0.0
        };

        let content_height = ui.available_height() - bottom_height;
        if content_height > 0.0 {
            let content_rect = ui
                .allocate_exact_size(
                    Vec2::new(ui.available_width(), content_height),
                    Sense::hover(),
                )
                .0;

            ui.put(content_rect, |ui: &mut Ui| {
                self.render_main_content(ui, &tokens, &fonts);
                ui.response()
            });
        }

        // Bottom panel
        if bottom_height > 0.0 {
            let bottom_rect = ui
                .allocate_exact_size(
                    Vec2::new(ui.available_width(), bottom_height),
                    Sense::hover(),
                )
                .0;

            ui.put(bottom_rect, |ui: &mut Ui| {
                self.render_bottom_panel(ui, &tokens, &fonts);
                ui.response()
            });
        }
    }
}

fn main() -> eframe::Result<()> {
    let viewport = ViewportBuilder::default()
        .with_min_inner_size([1050.0, 640.0])
        .with_title("Freecamp Design Prototype");

    eframe::run_native(
        "Freecamp Design Prototype",
        eframe::NativeOptions {
            viewport,
            centered: true,
            ..Default::default()
        },
        Box::new(|_cc| Ok(Box::new(PrototypeApp::default()))),
    )
}
