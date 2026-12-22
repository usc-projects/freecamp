//! Root layout primitives: splitters, outer padding and geometry
//! helpers (GUI foundation modernization §5).

use egui::{Rect, Sense, Vec2};

pub(crate) const SPLITTER: f32 = 9.0;

pub(crate) fn splitter_interaction(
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

pub(crate) fn paint_v_splitter(ui: &egui::Ui, rect: Rect, active: bool) {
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

pub(crate) fn paint_h_splitter(ui: &egui::Ui, rect: Rect, active: bool) {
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

/// Normal (non-maximized) window bounds may only be overwritten when
/// the viewport explicitly reports non-maximized state.
pub(crate) fn should_update_normal_bounds(maximized: Option<bool>) -> bool {
    maximized == Some(false)
}

/// Outer window margin: at least 25 logical px at standard widths,
/// tighter on small windows so the panes keep their minimum sizes.
pub(crate) fn outer_pad(total_w: f32) -> f32 {
    if total_w >= 1150.0 {
        25.0
    } else {
        12.0
    }
}

pub(crate) fn fit_aspect(width: f32, height: f32, max_w: f32, max_h: f32) -> Vec2 {
    if width <= 0.0 || height <= 0.0 {
        return egui::vec2(max_w, max_h);
    }
    let scale = (max_w / width).min(max_h / height);
    egui::vec2((width * scale).max(1.0), (height * scale).max(1.0))
}

pub(crate) fn clamp_window_position(
    pos: [f32; 2],
    size: [f32; 2],
    monitor: [f32; 2],
) -> (f32, f32) {
    let x = pos[0].clamp(0.0, (monitor[0] - size[0]).max(0.0));
    let y = pos[1].clamp(0.0, (monitor[1] - size[1]).max(0.0));
    (x, y)
}
