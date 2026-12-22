//! Root layout primitives: splitters, outer padding and geometry
//! helpers (GUI foundation modernization §5).

use egui::{Rect, Sense, Vec2};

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

/// Normal-window geometry to persist, as `(x, y, width, height)`.
///
/// The size comes from `inner_rect` because startup passes the stored
/// size to `with_inner_size` (inner size excludes system decorations);
/// the position comes from `outer_rect.min` because
/// `ViewportBuilder::with_position` expects the outer (frame) position.
/// Mixing the two (storing the outer size, restoring it as an inner
/// size) grows the window by the decoration thickness on every
/// launch. Returns `None` when the inner size is unknown or invalid,
/// so callers keep the previously stored geometry untouched.
pub(crate) fn normal_window_bounds(
    inner: Option<Rect>,
    outer: Option<Rect>,
) -> Option<(f32, f32, f32, f32)> {
    let inner = inner?;
    let w = inner.width();
    let h = inner.height();
    if !w.is_finite() || !h.is_finite() || w <= 0.0 || h <= 0.0 {
        return None;
    }
    let pos = outer.map_or(inner.min, |r| r.min);
    if !pos.x.is_finite() || !pos.y.is_finite() {
        return None;
    }
    Some((pos.x, pos.y, w, h))
}

/// Outer window margin (token scale): 24 logical px at standard
/// widths, 12 on small windows so the panes keep minimum sizes.
/// The same value insets all four sides of the workspace.
pub(crate) fn outer_pad(total_w: f32) -> f32 {
    if total_w >= 1150.0 {
        24.0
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

/// Dialog size clamped to the monitor work area (with a margin), so a
/// dialog never starts larger than the screen it opens on. Unknown
/// monitor size keeps the desired size.
pub(crate) fn dialog_size(monitor: Option<Vec2>, desired: Vec2, margin: f32) -> Vec2 {
    let mut size = desired;
    if let Some(m) = monitor {
        if m.x > 0.0 && m.y > 0.0 && m.x.is_finite() && m.y.is_finite() {
            size.x = size.x.min((m.x - 2.0 * margin).max(1.0));
            size.y = size.y.min((m.y - 2.0 * margin).max(1.0));
        }
    }
    size
}

/// Dialog position centred on the parent window's outer rect; falls
/// back to a fixed offset when the parent rect is unknown (Wayland).
pub(crate) fn dialog_position(parent_outer: Option<Rect>, size: Vec2) -> egui::Pos2 {
    match parent_outer {
        Some(r) => r.center() - size / 2.0,
        None => egui::pos2(100.0, 100.0),
    }
}
