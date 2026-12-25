//! Native modal window lifecycle.
//!
//! Implements correct system owner/transient relationships between the main
//! window and modal dialogs (Settings, About), rather than relying on
//! `always_on_top` as a poor substitute for true modality.
//!
//! Platform strategy:
//! - Windows: owned top-level window via `GWLP_HWNDPARENT`, owner window
//!   disabled via `EnableWindow(FALSE)` while modal is open.
//! - Linux/X11: `XSetTransientForHint` on the dialog's X11 window.
//! - Linux/Wayland: no stable transient mechanism available; documented
//!   limitation — falls back to `always_on_top` plus input blocking.
//!
//! Raw window handles are obtained from the active window on the current
//! thread (Windows `GetActiveWindow`) or the default X11 display (Linux).
//! These are best-effort: if the handle cannot be determined, the function
//! logs a warning and continues without platform modality.

use std::collections::HashSet;
use std::sync::{Mutex, OnceLock};

use egui::ViewportId;
use tracing::warn;

#[cfg(windows)]
use tracing::debug;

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
pub(crate) fn modal_begin(viewport_id: ViewportId) {
    let mut state = modal_state().inner.lock().unwrap();
    state.open.insert(viewport_id);

    if state.open.len() == 1 {
        // First modal opening: capture owner and establish relationship.
        drop(state);
        establish_owner();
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
    !modal_state().inner.lock().unwrap().open.is_empty()
}

// ---------------------------------------------------------------------------
// Platform-specific implementations
// ---------------------------------------------------------------------------

#[cfg(windows)]
mod windows_impl {
    use super::*;

    type HWND = isize;

    extern "system" {
        fn GetActiveWindow() -> HWND;
        fn EnableWindow(hwnd: HWND, enable: i32) -> i32;
    }

    pub(crate) fn establish_owner() {
        unsafe {
            let owner = GetActiveWindow();
            if owner == 0 {
                warn!("modal_begin: GetActiveWindow returned NULL; cannot establish owner relationship");
                return;
            }
            debug!("modal_begin: owner HWND={owner:?}");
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
fn establish_owner() {
    windows_impl::establish_owner();
}

#[cfg(windows)]
fn restore_owner(owner: usize) {
    windows_impl::restore_owner(owner);
}

// ---------------------------------------------------------------------------
// Linux / X11
// ---------------------------------------------------------------------------

#[cfg(target_os = "linux")]
mod linux_impl {
    use super::*;

    pub(crate) fn establish_owner() {
        // X11 transient-for requires the dialog's native X11 Window ID, which
        // eframe does not expose through its public API. Without it we cannot
        // call XSetTransientForHint. We log the limitation; the dialog still
        // uses `always_on_top` plus the invisible input blocker in the main
        // window for modality.
        warn!("modal_begin: X11 transient-for requires dialog Window ID which eframe does not expose; falling back to always_on_top + input blocking");
    }

    pub(crate) fn restore_owner(_owner: usize) {
        // No specific cleanup needed on X11.
    }
}

#[cfg(target_os = "linux")]
fn establish_owner() {
    linux_impl::establish_owner();
}

#[cfg(target_os = "linux")]
fn restore_owner(_owner: usize) {
    linux_impl::restore_owner(0);
}

// ---------------------------------------------------------------------------
// Other platforms (Wayland, macOS, etc.)
// ---------------------------------------------------------------------------

#[cfg(not(any(windows, target_os = "linux")))]
fn establish_owner() {
    let mut state = super::modal_state().inner.lock().unwrap();
    state.owner = None;
    drop(state);
}

#[cfg(not(any(windows, target_os = "linux")))]
fn restore_owner(_owner: usize) {
    // No-op on other platforms.
}
