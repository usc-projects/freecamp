//! Native owned modeless window lifecycle.
//!
//! Implements system owner/transient relationships between the main
//! window and accessory windows (Settings, About), rather than using
//! `always_on_top` or blocking modality.
//!
//! Platform strategy:
//! - Windows: owned top-level window via `GWLP_HWNDPARENT`. The dialog's
//!   HWND is found by title using `FindWindowW`, and the main app HWND
//!   is obtained via `GetForegroundWindow` (the main window should be
//!   active when the dialog is opened). `SetWindowLongPtrW` establishes
//!   ownership so the dialog stays above its owner but doesn't block.
//! - Linux/X11: `XSetTransientForHint` would be correct, but eframe does
//!   not expose the dialog's X11 Window ID, so this falls back to
//!   `always_on_top` + input blocker (documented limitation).
//! - Linux/Wayland, macOS: no supported transient mechanism available;
//!   falls back to `always_on_top` plus input blocker (documented limitation).

use std::collections::HashSet;
use std::sync::{Mutex, OnceLock};

use egui::ViewportId;
use tracing::warn;

static WINDOW_STATE: OnceLock<WindowState> = OnceLock::new();

fn window_state() -> &'static WindowState {
    WINDOW_STATE.get_or_init(WindowState::new)
}

struct WindowState {
    inner: Mutex<Inner>,
}

struct Inner {
    /// Open accessory viewport IDs
    open: HashSet<ViewportId>,
}

impl WindowState {
    fn new() -> Self {
        Self {
            inner: Mutex::new(Inner {
                open: HashSet::new(),
            }),
        }
    }
}

/// Called when an accessory window (Settings/About) opens.
pub(crate) fn accessory_begin(viewport_id: ViewportId) {
    let mut state = window_state().inner.lock().unwrap();
    state.open.insert(viewport_id);
}

/// Called when an accessory window closes.
pub(crate) fn accessory_end(viewport_id: ViewportId) {
    let mut state = window_state().inner.lock().unwrap();
    state.open.remove(&viewport_id);
}

/// Check whether any accessory window is currently open.
pub(crate) fn is_accessory_open() -> bool {
    window_state().inner.lock().unwrap().open.len() > 0
}

// ---------------------------------------------------------------------------
// Windows: owned top-level window model
// ---------------------------------------------------------------------------

#[cfg(windows)]
mod windows_impl {
    use super::*;

    type HWND = isize;

    const GWLP_HWNDPARENT: isize = -8;

    extern "system" {
        fn FindWindowW(lp_class_name: *const u16, lp_window_name: *const u16) -> HWND;
        fn SetWindowLongPtrW(hwnd: HWND, index: isize, new_long: isize) -> isize;
        fn GetForegroundWindow() -> HWND;
    }

    /// Called when an accessory window opens to establish owner relationship.
    /// Uses FindWindowW to locate the dialog by title, then sets its parent.
    pub(crate) fn establish_owner(_viewport_id: ViewportId, dialog_title: &str) {
        unsafe {
            // Find the dialog window by title
            let title_w: Vec<u16> = dialog_title.encode_utf16().chain(std::iter::once(0)).collect();
            let dialog_hwnd = FindWindowW(std::ptr::null(), title_w.as_ptr());
            
            if dialog_hwnd == 0 {
                return;
            }

            // Get the main application window (should be the foreground window)
            let owner = GetForegroundWindow();
            if owner == 0 {
                return;
            }

            // Set the dialog's parent to the main application window
            let result = SetWindowLongPtrW(dialog_hwnd, GWLP_HWNDPARENT, owner);
            if result == 0 {
                warn!("accessory_begin: SetWindowLongPtrW failed");
            }
        }
    }
}

#[cfg(windows)]
pub(crate) fn establish_owner(viewport_id: ViewportId, dialog_title: &'static str) {
    windows_impl::establish_owner(viewport_id, dialog_title);
}

// ---------------------------------------------------------------------------
// Linux / X11: documented limitation
// ---------------------------------------------------------------------------

#[cfg(target_os = "linux")]
mod linux_impl {
    use super::*;

    pub(crate) fn establish_owner(_viewport_id: ViewportId, _dialog_title: &str) {
        warn!("accessory_begin: X11 transient-for requires the dialog's X11 Window ID, which eframe does not expose; falling back to always_on_top");
    }
}

#[cfg(target_os = "linux")]
pub(crate) fn establish_owner(viewport_id: ViewportId, dialog_title: &str) {
    linux_impl::establish_owner(viewport_id, dialog_title);
}

// ---------------------------------------------------------------------------
// Other platforms (Wayland, macOS, etc.)
// ---------------------------------------------------------------------------

#[cfg(not(any(windows, target_os = "linux")))]
pub(crate) fn establish_owner(_viewport_id: ViewportId, _dialog_title: &str) {
    // Platform does not support transient-for relationships
    // Dialog remains modeless via eframe's viewport system
}