//! Design tokens: spacing/metric constants and theme colour helpers
//! (GUI foundation modernization §5, acceptance corrections §6).
//! Other GUI modules compute layout from these tokens instead of
//! local magic numbers. One density preset scales spacing, padding,
//! hit targets and row heights; typography roles are fixed sizes.

use egui::Color32;
use freecamp_core::config::Density;

/// Heading text size (window/section headings).
pub(crate) const FONT_HEADING: f32 = 19.0;
/// Body text size (default labels, buttons, table cells).
pub(crate) const FONT_BODY: f32 = 14.0;
/// Secondary/help text size.
pub(crate) const FONT_SECONDARY: f32 = 12.5;
/// Table header text size.
pub(crate) const FONT_TABLE_HEADER: f32 = 13.0;
/// Metadata field-name text size.
pub(crate) const FONT_METADATA_LABEL: f32 = 13.0;
/// Monospace log text size.
pub(crate) const FONT_LOG: f32 = 11.0;
/// Monospace editor text size (links field).
pub(crate) const FONT_MONO: f32 = 13.5;

/// Centralized geometry for one density preset. All layout code
/// reads spacing/padding/row heights from here; the spacing scale
/// is based on a 4px step (compact presets use half-steps).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct UiTokens {
    pub item_spacing: egui::Vec2,
    pub button_padding: egui::Vec2,
    pub interact_size: egui::Vec2,
    pub indent: f32,
    pub panel_pad: f32,
    pub pane_inset: f32,
    pub splitter: f32,
    pub header_h: f32,
    pub album_row_h: f32,
    pub track_row_h: f32,
    pub collection_row_h: f32,
    pub group_row_h: f32,
    pub scroll_bar_width: f32,
}

/// Geometry tokens for a density preset. Row heights shrink with
/// density; font sizes deliberately do not (see FONT_* constants).
pub(crate) fn tokens_for(density: Density) -> UiTokens {
    match density {
        Density::Standard => UiTokens {
            item_spacing: egui::vec2(8.0, 4.0),
            button_padding: egui::vec2(8.0, 4.0),
            interact_size: egui::vec2(16.0, 16.0),
            indent: 12.0,
            panel_pad: 12.0,
            pane_inset: 8.0,
            splitter: 12.0,
            header_h: 28.0,
            album_row_h: 28.0,
            track_row_h: 24.0,
            collection_row_h: 28.0,
            group_row_h: 25.0,
            scroll_bar_width: 8.0,
        },
        Density::Compact => UiTokens {
            item_spacing: egui::vec2(4.0, 2.0),
            button_padding: egui::vec2(6.0, 2.0),
            interact_size: egui::vec2(14.0, 14.0),
            indent: 8.0,
            panel_pad: 8.0,
            pane_inset: 4.0,
            splitter: 10.0,
            header_h: 24.0,
            album_row_h: 24.0,
            track_row_h: 20.0,
            collection_row_h: 24.0,
            group_row_h: 22.0,
            scroll_bar_width: 8.0,
        },
        Density::UltraCompact => UiTokens {
            item_spacing: egui::vec2(4.0, 2.0),
            button_padding: egui::vec2(4.0, 2.0),
            interact_size: egui::vec2(12.0, 12.0),
            indent: 4.0,
            panel_pad: 4.0,
            pane_inset: 4.0,
            splitter: 8.0,
            header_h: 22.0,
            album_row_h: 22.0,
            track_row_h: 19.0,
            collection_row_h: 22.0,
            group_row_h: 20.0,
            scroll_bar_width: 6.0,
        },
    }
}

/// Sort-direction triangle drawn in table headers (logical px).
pub(crate) const SORT_TRI_W: f32 = 8.0;

pub(crate) const SORT_TRI_H: f32 = 4.5;

pub(crate) fn shade(c: Color32, factor: f32) -> Color32 {
    let f = |v: u8| ((v as f32 * factor).clamp(0.0, 255.0)) as u8;
    Color32::from_rgba_unmultiplied(f(c.r()), f(c.g()), f(c.b()), c.a())
}

pub(crate) fn theme_color(c: freecamp_core::config::ThemeColor) -> Color32 {
    Color32::from_rgba_unmultiplied(c.r, c.g, c.b, c.a)
}

pub(crate) fn color_to_hex(c: Color32) -> String {
    format!("#{:02x}{:02x}{:02x}", c.r(), c.g(), c.b())
}

pub(crate) fn theme_is_dark(theme: freecamp_core::config::Theme) -> bool {
    matches!(
        theme,
        freecamp_core::config::Theme::Dark
            | freecamp_core::config::Theme::DarkGray
            | freecamp_core::config::Theme::Neutral
    ) || (matches!(theme, freecamp_core::config::Theme::System) && !is_system_light())
}

pub(crate) fn is_system_light() -> bool {
    // Default to dark on headless/unknown.
    false
}
