//! Custom numeric-drag cursor bitmap (reference
//! `docs/design/references/02-parameter-drag-cursor.webp`): a central
//! point flanked by two opposing diamond arrowheads. It is deliberately
//! distinct from the standard horizontal-resize cursor used for panel
//! splitters.
//!
//! The bitmap is generated procedurally (supersampled signed-distance
//! shapes) at the current pixels-per-point scale and cached by quantized
//! scale bucket, so the same `Arc` is reused every frame at a given DPI
//! (egui-winit dedupes custom-cursor uploads by `Arc` identity).
//!
//! Two application paths exist:
//! - egui's `Context::set_cursor_image`, which egui-winit turns into a
//!   `winit::window::CustomCursor` for the root/deferred viewports;
//! - the native adapter in `modal_window`, which applies the same bitmap
//!   as a window-scoped cursor for immediate viewports (eframe 0.38 drops
//!   `cursor_image` on the immediate-viewport path because it has no
//!   event-loop handle there). Neither path uses `SetSystemCursor`, so
//!   the user's system cursors are never modified.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

/// Logical (point) size of the cursor canvas.
const LOGICAL_W: f32 = 44.0;
const LOGICAL_H: f32 = 22.0;
const HOTSPOT_X: u16 = 22;
const HOTSPOT_Y: u16 = 11;
const SUPERSAMPLE: usize = 3;

/// A generated cursor bitmap in straight (non-premultiplied) RGBA.
pub(crate) struct ParamCursorBitmap {
    pub rgba: Arc<[u8]>,
    pub width: u16,
    pub height: u16,
    pub hotspot_x: u16,
    pub hotspot_y: u16,
}

/// Quantize a pixels-per-point scale to quarter steps so minor DPI
/// jitter does not thrash the cache, while real DPI changes (100% /
/// 125% / 150% / 200%) pick distinct bitmaps.
pub(crate) fn scale_bucket(pixels_per_point: f32) -> u32 {
    let ppp = if pixels_per_point.is_finite() && pixels_per_point > 0.0 {
        pixels_per_point
    } else {
        1.0
    };
    (ppp * 4.0).round().max(1.0) as u32
}

fn cache() -> &'static Mutex<HashMap<u32, Arc<ParamCursorBitmap>>> {
    static CACHE: OnceLock<Mutex<HashMap<u32, Arc<ParamCursorBitmap>>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Return the (cached) cursor bitmap for a pixels-per-point scale.
pub(crate) fn param_cursor_bitmap(pixels_per_point: f32) -> Arc<ParamCursorBitmap> {
    let bucket = scale_bucket(pixels_per_point);
    let mut cache = cache().lock().unwrap_or_else(|e| e.into_inner());
    if let Some(found) = cache.get(&bucket) {
        return Arc::clone(found);
    }
    let scale = bucket as f32 / 4.0;
    let bitmap = Arc::new(render(scale));
    cache.insert(bucket, Arc::clone(&bitmap));
    bitmap
}

/// The egui-facing form of the cursor for `Context::set_cursor_image`.
pub(crate) fn param_cursor_image(pixels_per_point: f32) -> egui::CustomCursorImage {
    let bitmap = param_cursor_bitmap(pixels_per_point);
    egui::CustomCursorImage {
        rgba: Arc::clone(&bitmap.rgba),
        size: [bitmap.width, bitmap.height],
        hotspot: [bitmap.hotspot_x, bitmap.hotspot_y],
    }
}

/// Show the parameter-drag cursor while `response` is hovered or dragged.
///
/// Combines both application paths: the egui cursor image (root and
/// deferred viewports) and the native window-scoped adapter for
/// immediate viewports. Callers must invoke
/// `modal_window::param_cursor_begin_pass` once per viewport pass before
/// rendering controls, so the native desired-state resets each frame.
pub(crate) fn apply_param_drag_cursor(ui: &egui::Ui, response: &egui::Response) {
    let ctx = ui.ctx();
    let viewport_id = ctx.viewport_id();
    if response.hovered() || response.dragged() {
        let ppp = ctx.pixels_per_point();
        ctx.set_cursor_image(Some(param_cursor_image(ppp)));
        crate::modal_window::set_param_cursor_active(viewport_id, true, ppp);
    }
}

/// Convenience wrapper: add a `DragValue` and apply the custom cursor.
pub(crate) fn drag_value(ui: &mut egui::Ui, value: egui::DragValue<'_>) -> egui::Response {
    let response = ui.add(value);
    apply_param_drag_cursor(ui, &response);
    response
}

fn render(scale: f32) -> ParamCursorBitmap {
    let width = (LOGICAL_W * scale).round().max(1.0) as u16;
    let height = (LOGICAL_H * scale).round().max(1.0) as u16;
    let hotspot_x = (HOTSPOT_X as f32 * scale).round() as u16;
    let hotspot_y = (HOTSPOT_Y as f32 * scale).round() as u16;
    let hotspot_x = hotspot_x.min(width.saturating_sub(1));
    let hotspot_y = hotspot_y.min(height.saturating_sub(1));

    let mut rgba = vec![0u8; width as usize * height as usize * 4];
    for py in 0..height as usize {
        for px in 0..width as usize {
            let mut acc = [0.0f32; 4];
            for sy in 0..SUPERSAMPLE {
                for sx in 0..SUPERSAMPLE {
                    // Sample position in logical coordinates, origin at
                    // the hotspot (canvas centre).
                    let lx = (px as f32 + (sx as f32 + 0.5) / SUPERSAMPLE as f32) / scale
                        - HOTSPOT_X as f32;
                    let ly = (py as f32 + (sy as f32 + 0.5) / SUPERSAMPLE as f32) / scale
                        - HOTSPOT_Y as f32;
                    let c = shade(lx, ly);
                    for i in 0..4 {
                        acc[i] += c[i] as f32;
                    }
                }
            }
            let n = (SUPERSAMPLE * SUPERSAMPLE) as f32;
            let idx = (py * width as usize + px) * 4;
            for i in 0..4 {
                rgba[idx + i] = (acc[i] / n).round().clamp(0.0, 255.0) as u8;
            }
        }
    }
    ParamCursorBitmap {
        rgba: Arc::from(rgba.into_boxed_slice()),
        width,
        height,
        hotspot_x,
        hotspot_y,
    }
}

/// Straight RGBA color of one logical sample point, origin at centre.
///
/// Layering (back to front): the two diamond arrowheads, then the
/// central point. Every shape carries a near-black outer ring so it
/// stays legible on both light and dark surfaces; the diamond interior
/// is transparent, matching the reference family.
fn shade(x: f32, y: f32) -> [u8; 4] {
    let mut color = [0u8; 4];

    for cx in [-13.0f32, 13.0f32] {
        let sdf = diamond_sdf(x - cx, y, 7.0, 9.0);
        if (0.0..1.7).contains(&sdf) {
            color = [16, 16, 16, 255];
        } else if (-1.9..0.0).contains(&sdf) {
            color = [245, 245, 245, 255];
        }
    }

    let r = (x * x + y * y).sqrt();
    if r < 3.4 {
        color = [74, 144, 217, 255];
    } else if r < 4.6 {
        color = [245, 245, 245, 255];
    } else if r < 5.6 {
        color = [16, 16, 16, 255];
    }
    color
}

/// Signed distance to a diamond (rhombus) boundary; negative inside.
fn diamond_sdf(x: f32, y: f32, half_w: f32, half_h: f32) -> f32 {
    let ax = x.abs() / half_w;
    let ay = y.abs() / half_h;
    // Exact-ish distance for a convex diamond: scale by the smaller
    // axis so the zero level-set matches the polygon at the tips and
    // is close elsewhere (plenty at cursor size).
    let scale = half_w.min(half_h);
    (ax + ay - 1.0) * scale * std::f32::consts::FRAC_1_SQRT_2
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pixel(bitmap: &ParamCursorBitmap, x: u16, y: u16) -> [u8; 4] {
        let idx = (y as usize * bitmap.width as usize + x as usize) * 4;
        bitmap.rgba[idx..idx + 4].try_into().unwrap()
    }

    #[test]
    fn bitmap_dimensions_and_hotspot() {
        let bitmap = param_cursor_bitmap(2.0);
        assert_eq!(bitmap.width, 88);
        assert_eq!(bitmap.height, 44);
        assert_eq!(bitmap.hotspot_x, 44);
        assert_eq!(bitmap.hotspot_y, 22);
        assert_eq!(bitmap.rgba.len(), 88 * 44 * 4);
    }

    #[test]
    fn centre_pixel_is_the_blue_point() {
        let bitmap = param_cursor_bitmap(2.0);
        let center = pixel(&bitmap, bitmap.hotspot_x, bitmap.hotspot_y);
        assert!(center[2] > center[0] && center[2] > 150, "{center:?}");
        assert_eq!(center[3], 255);
    }

    #[test]
    fn corners_are_transparent() {
        let bitmap = param_cursor_bitmap(1.5);
        for (x, y) in [(0, 0), (bitmap.width - 1, 0), (0, bitmap.height - 1)] {
            assert_eq!(pixel(&bitmap, x, y)[3], 0, "corner ({x},{y})");
        }
    }

    #[test]
    fn diamond_tips_are_opaque_and_symmetric() {
        let bitmap = param_cursor_bitmap(2.0);
        let cy = bitmap.hotspot_y;
        // Left diamond's left tip and right diamond's right tip sit at
        // ±20 logical px from the centre.
        let left = pixel(&bitmap, bitmap.hotspot_x - 40, cy);
        let right = pixel(&bitmap, bitmap.hotspot_x + 40, cy);
        assert_eq!(left[3], 255, "left tip {left:?}");
        assert_eq!(right[3], 255, "right tip {right:?}");
        // Both tips are outlined (dark/white ring, not transparent fill).
        assert!(left[0] < 250 && right[0] < 250, "{left:?} {right:?}");
        // Above the centre point (past the black ring) is transparent.
        let gap = pixel(&bitmap, bitmap.hotspot_x, bitmap.hotspot_y - 18);
        assert_eq!(gap[3], 0, "gap {gap:?}");
    }

    #[test]
    fn cache_identity_and_scale_buckets() {
        let a = param_cursor_bitmap(1.0);
        let b = param_cursor_bitmap(1.02); // same quarter bucket
        assert!(Arc::ptr_eq(&a, &b), "same bucket must reuse the Arc");
        let c = param_cursor_bitmap(2.0);
        assert!(!Arc::ptr_eq(&a, &c), "different DPI must re-render");
        assert_eq!(scale_bucket(1.25), 5);
        assert_eq!(scale_bucket(0.0), 4);
    }
}
