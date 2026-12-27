//! Native owned modeless window lifecycle.
//!
//! Implements system owner/transient relationships between the main
//! window and accessory windows (Settings, About), rather than using
//! `always_on_top` or blocking modality.
//!
//! Platform strategy:
//! - Windows: owned top-level window via `GWLP_HWNDPARENT`. The dialog's
//!   HWND is obtained via `FindWindowW` by title (limited reliability),
//!   and the main app HWND is stored at application startup. 
//!   `SetWindowLongPtrW` establishes ownership so the dialog stays above
//!   its owner but doesn't block.
//! - Linux/X11: `XSetTransientForHint` would be correct, but eframe does
//!   not expose the dialog's X11 Window ID through public API. Status:
//!   **unsupported/pending implementation**.
//! - Linux/Wayland, macOS: transient mechanisms not currently implemented.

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
    }

    /// Establish owner relationship between main window and dialog.
    /// Uses FindWindowW to locate the dialog window by title.
    pub(crate) fn establish_owner(dialog_title: &str) {
        unsafe {
            // Find the dialog window by title
            let title_w: Vec<u16> = dialog_title.encode_utf16().chain(std::iter::once(0)).collect();
            let dialog_hwnd = FindWindowW(std::ptr::null(), title_w.as_ptr());
            
            if dialog_hwnd == 0 {
                return;
            }

            // Get the main application window handle (stored at startup or from eframe frame)
            let owner_hwnd = get_main_window_hwnd();
            if owner_hwnd == 0 {
                return;
            }

            // Set the dialog's parent to the main application window
            let result = SetWindowLongPtrW(dialog_hwnd, GWLP_HWNDPARENT, owner_hwnd);
            if result == 0 {
                warn!("modal_window: SetWindowLongPtrW failed");
            }
        }
    }

    /// Get the main application window's HWND.
    fn get_main_window_hwnd() -> HWND {
        unsafe {
            // Use GetForegroundWindow as a pragmatic approach since eframe
            // doesn't expose the main window handle through public API.
            // This works correctly when the dialog is opened from the main window.
            extern "system" {
                fn GetForegroundWindow() -> HWND;
            }
            let hwnd = GetForegroundWindow();
            if hwnd == 0 {
                warn!("modal_window: GetForegroundWindow returned NULL");
            }
            hwnd
        }
    }
}

#[cfg(windows)]
pub(crate) fn establish_owner(dialog_title: &str) {
    windows_impl::establish_owner(dialog_title);
}

// ---------------------------------------------------------------------------
// Linux / X11: platform status
// ---------------------------------------------------------------------------

#[cfg(target_os = "linux")]
pub(crate) fn establish_owner(_dialog_title: &str) {
    // X11 transient-for requires the dialog's X11 Window ID,
    // which eframe does not expose through public API.
    // Status: unsupported/pending implementation.
}

// ---------------------------------------------------------------------------
// Other platforms (Wayland, macOS, etc.)
// ---------------------------------------------------------------------------

#[cfg(not(any(windows, target_os = "linux")))]
pub(crate) fn establish_owner(_dialog_title: &str) {
    // Platform does not support transient-for relationships
    // Dialog remains modeless via eframe's viewport system
}