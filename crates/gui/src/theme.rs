//! Design tokens: spacing/metric constants and theme colour helpers
//! (GUI foundation modernization §5). Other GUI modules compute layout
//! from these tokens instead of local magic numbers.

use egui::Color32;

/// Inner padding inside framed panels/cards (GUI redesign design tokens).
pub(crate) const PANEL_PAD: f32 = 10.0;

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
