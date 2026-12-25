//! Native modal window lifecycle.
//!
//! Implements correct system owner/transient relationships between the main
//! window and modal dialogs (Settings, About), rather than relying on
//! `always_on_top` as a poor substitute for true modality.
//!
//! Platform strategy:
//! - Windows: owned top-level window via `GWLP_HWNDPARENT`. The dialog's
//!   HWND is found with `FindWindowW` (dialogs have distinct titles), then
//!   `SetWindowLongPtrW` establishes ownership and `EnableWindow(FALSE)`
//!   blocks the owner while the modal is open.
//! - Linux/X11: `XSetTransientForHint` would be the correct mechanism, but
//!   eframe does not expose the dialog's X11 Window ID, so this falls back
//!   to `always_on_top` plus input blocking (documented limitation).
//! - Linux/Wayland, macOS: no supported transient mechanism available;
//!   falls back to `always_on_top` plus input blocking (documented limitation).

use std::collections::HashSet;
use std::sync::{Mutex, OnceLock};

use egui::ViewportId;
use tracing::{debug, warn};

static MODAL_STATE: OnceLock<ModalState> = OnceLock::new();

fn modal_state() -> &'static ModalState {
    MODAL_STATE.get_or_init(ModalState::new)
}

struct ModalState {
    inner: Mutex<Inner>,
}

struct Inner {
    open: HashSet<ViewportId>,
    owner: Option<usize>,
}

impl ModalState {
    fn new() -> Self {
        Self {
            inner: Mutex::new(Inner {
                open: HashSet::new(),
                owner: None,
            }),
        }
    }
}

/// Called when a modal dialog (Settings/About) opens.
pub(crate) fn modal_begin(viewport_id: ViewportId, dialog_title: &str) {
    let mut state = modal_state().inner.lock().unwrap();
    state.open.insert(viewport_id);

    if state.open.len() == 1 {
        // First modal opening: capture owner and establish relationship.
        drop(state);
        establish_owner(dialog_title);
    }
}

/// Called when a modal dialog closes.
pub(crate) fn modal_end(viewport_id: ViewportId) {
    let mut state = modal_state().inner.lock().unwrap();
    state.open.remove(&viewport_id);
    if state.open.is_empty() {
        let owner = state.owner.take();
        drop(state);
        if let Some(owner) = owner {
            restore_owner(owner);
        }
    }
}

/// Check whether any modal dialog is currently open.
pub(crate) fn is_modal_open() -> bool {
    modal_state().inner.lock().unwrap().open.len() > 0
}

// ---------------------------------------------------------------------------
// Windows: true owned top-level window model
// ---------------------------------------------------------------------------

#[cfg(windows)]
mod windows_impl {
    use super::*;

    type HWND = isize;

    const GWLP_HWNDPARENT: isize = -8;

    extern "system" {
        fn GetActiveWindow() -> HWND;
        fn EnableWindow(hwnd: HWND, enable: i32) -> i32;
        fn SetWindowLongPtrW(hwnd: HWND, index: isize, new_long: isize) -> isize;
        fn FindWindowW(class_name: *const u16, window_name: *const u16) -> HWND;
    }

    /// Encode a Rust string as a null-terminated wide string (UTF-16).
    fn to_wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    pub(crate) fn establish_owner(dialog_title: &str) {
        unsafe {
            let owner = GetActiveWindow();
            if owner == 0 {
                warn!("modal_begin: GetActiveWindow returned NULL; cannot establish owner relationship");
                return;
            }
            debug!("modal_begin: owner HWND={owner:?}");

            // Find the dialog window by its title.
            let dialog_title_wide = to_wide(dialog_title);
            let dialog = FindWindowW(std::ptr::null(), dialog_title_wide.as_ptr());
            if dialog == 0 {
                warn!("modal_begin: FindWindowW(\"{dialog_title}\") returned NULL; cannot set owner relationship");
            } else {
                debug!("modal_begin: dialog HWND={dialog:?}");
                // Establish the dialog as an owned top-level window of the owner.
                let _ = SetWindowLongPtrW(dialog, GWLP_HWNDPARENT, owner as isize);
            }

            let mut state = super::modal_state().inner.lock().unwrap();
            state.owner = Some(owner as usize);
            drop(state);

            // Disable the owner window so the user cannot interact with it
            // while the modal dialog is open.
            let _ = EnableWindow(owner, 0);
        }
    }

    pub(crate) fn restore_owner(owner: usize) {
        unsafe {
            debug!("modal_end: restoring owner HWND={owner:?}");
            let _ = EnableWindow(owner as HWND, 1);
        }
    }
}

#[cfg(windows)]
fn establish_owner(dialog_title: &str) {
    windows_impl::establish_owner(dialog_title);
}

#[cfg(windows)]
fn restore_owner(owner: usize) {
    windows_impl::restore_owner(owner);
}

// ---------------------------------------------------------------------------
// Linux / X11: documented limitation
// ---------------------------------------------------------------------------

#[cfg(target_os = "linux")]
mod linux_impl {
    use super::*;

    pub(crate) fn establish_owner(_dialog_title: &str) {
        warn!("modal_begin: X11 transient-for requires the dialog's X11 Window ID, which eframe does not expose; falling back to always_on_top + input blocking");
    }

    pub(crate) fn restore_owner(_owner: usize) {
        // No specific cleanup needed on X11.
    }
}

#[cfg(target_os = "linux")]
fn establish_owner(dialog_title: &str) {
    linux_impl::establish_owner(dialog_title);
}

#[cfg(target_os = "linux")]
fn restore_owner(_owner: usize) {
    linux_impl::restore_owner(0);
}

// ---------------------------------------------------------------------------
// Other platforms (Wayland, macOS, etc.)
// ---------------------------------------------------------------------------

#[cfg(not(any(windows, target_os = "linux")))]
fn establish_owner(_dialog_title: &str) {
    let mut state = super::modal_state().inner.lock().unwrap();
    state.owner = None;
    drop(state);
    warn!("modal_begin: platform does not support transient-for; falling back to always_on_top + input blocking");
}

#[cfg(not(any(windows, target_os = "linux")))]
fn restore_owner(_owner: usize) {
    // No-op on other platforms.
}
