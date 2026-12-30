//! Shared widgets: tri-state checkbox, framed empty states, context
//! menus, colour rows, buttons and Lucide icon rendering
//! (GUI foundation modernization §5).

use std::collections::HashMap;

use egui::{Color32, Context, Rect, RichText, Sense};
use lucide_static_svg::Icon;

use crate::theme::{color_to_hex, shade, theme_color};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum TriState {
    Unchecked,
    Partial,
    Checked,
}

/// Framed empty state for catalogue tables (redesign §4.3): explicit
/// panel with title + hint, no fake rows or stray scrollbars.
pub(crate) fn framed_empty_state(ui: &mut egui::Ui, title: &str, hint: &str, pad: f32) {
    let frame = egui::Frame::default()
        .fill(ui.visuals().faint_bg_color)
        .stroke(ui.visuals().widgets.noninteractive.bg_stroke)
        .corner_radius(egui::CornerRadius::same(6))
        .inner_margin(egui::Margin::same(pad as i8));
    frame.show(ui, |ui| {
        ui.vertical_centered(|ui| {
            ui.add_space(10.0);
            ui.label(RichText::new(title).strong());
            ui.label(hint);
            ui.add_space(10.0);
        });
    });
}

pub(crate) fn tri_checkbox(ui: &mut egui::Ui, state: TriState, enabled: bool) -> egui::Response {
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

pub(crate) fn text_context_menu(_ui: &mut egui::Ui, response: &egui::Response, field: &mut String) {
    text_context_menu_with_default(_ui, response, field, None);
}

pub(crate) fn text_context_menu_with_default(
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

pub(crate) fn buttons_reserve(ui: &egui::Ui, labels: &[&str]) -> f32 {
    let padding = ui.spacing().button_padding.x * 2.0;
    let gap = ui.spacing().item_spacing.x;
    labels
        .iter()
        .map(|label| button_text_width(ui, label) + padding)
        .sum::<f32>()
        + gap * labels.len() as f32
        + 10.0
}

pub(crate) fn button_text_width(ui: &egui::Ui, text: &str) -> f32 {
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

pub(crate) fn icon_texture(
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

pub(crate) fn icon_button(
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

pub(crate) fn icon_image(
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

pub(crate) fn icon_image_colored(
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

pub(crate) fn icon_button_colored(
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

pub(crate) fn render_svg_colored(
    svg: &str,
    max_size: f32,
    color: Color32,
) -> Option<egui::ColorImage> {
    let svg = svg.replace("currentColor", &color_to_hex(color));
    render_svg(&svg, max_size)
}

pub(crate) fn render_svg(svg: &str, max_size: f32) -> Option<egui::ColorImage> {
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

pub(crate) fn app_icon() -> Option<egui::IconData> {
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

pub(crate) fn freecamp_logo_texture(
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

pub(crate) fn color_row(
    ui: &mut egui::Ui,
    _label: &str,
    slot: &mut Option<freecamp_core::config::ThemeColor>,
    default: Color32,
) {
    // No label here: in the Settings data-sheet the label (with its
    // `(default: …)` annotation) is the left column, rendered by the
    // caller. Drawing it again would misalign the controls column.
    ui.horizontal(|ui| {
        let mut c = slot.map(theme_color).unwrap_or(default);
        // Only persist when the user actually picks a colour: writing
        // the displayed default unconditionally would bake dark-theme
        // defaults into the palette on first render and break light mode.
        if ui.color_edit_button_srgba(&mut c).changed() {
            *slot = Some(freecamp_core::config::ThemeColor {
                r: c.r(),
                g: c.g(),
                b: c.b(),
                a: c.a(),
            });
        }
    });
}

pub(crate) fn status_color_row(
    ui: &mut egui::Ui,
    _label: &str,
    slot: &mut freecamp_core::config::ThemeColor,
) {
    ui.horizontal(|ui| {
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
