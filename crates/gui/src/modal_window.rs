//! Native accessory-window ownership and the native parameter-drag
//! cursor adapter.
//!
//! Settings and About are separate native top-level windows (egui
//! immediate viewports) owned by the main window:
//!
//! - Windows: `GWLP_HWNDPARENT` ownership via `SetWindowLongPtrW`.
//! - Linux/X11: `XSetTransientForHint` on an Xlib connection we open
//!   ourselves (libX11/libXcursor are loaded with `dlopen`, no link-time
//!   dependency beyond libc).
//! - Linux/Wayland: unsupported — the Wayland protocol gives clients no
//!   transient-for relationship. macOS: unsupported — winit exposes no
//!   child-window parenting. On unsupported platforms the viewport-level
//!   minimize sync in `dialogs` remains as a documented approximation
//!   and is never engaged once a native owner relationship exists.
//!
//! Handle identity:
//! - The main window's handle comes from `eframe::Frame` (root `winit`
//!   window via `HasWindowHandle`) at startup — never from the foreground
//!   window.
//! - eframe 0.38 does not expose child-viewport windows through any
//!   public API (`Frame::winit_window` is the root window only), so an
//!   accessory's handle is established by creation diff: the set of our
//!   own process's top-level windows is compared when an accessory first
//!   appears, and the single new window is mapped to its `ViewportId`.
//!   Windows are never identified by title. If the diff is ever
//!   ambiguous (≠1 candidate) nothing is guessed; the attempt repeats
//!   next frame and a warning is logged.
//! - Ownership is established once per mapped handle (`owner_ready`),
//!   not on every repaint.
//!
//! The parameter-drag cursor needs the same handles: eframe 0.38 hands
//! immediate viewports to `egui-winit` without an event-loop handle, so
//! `egui`'s `cursor_image` request is dropped there (verified in
//! egui-winit 0.38.1 `apply_cursor`). This module therefore applies the
//! generated bitmap as a strictly window-scoped cursor — a
//! `WM_SETCURSOR` subclass on Windows and `XDefineCursor` on X11.
//! `SetSystemCursor` is never used.

use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, OnceLock};

use egui::ViewportId;
use tracing::warn;

use crate::param_cursor::scale_bucket;

fn lock_state() -> std::sync::MutexGuard<'static, Inner> {
    state()
        .inner
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

static WINDOW_STATE: OnceLock<WindowState> = OnceLock::new();

fn state() -> &'static WindowState {
    WINDOW_STATE.get_or_init(WindowState::new)
}

struct WindowState {
    inner: Mutex<Inner>,
}

#[derive(Default)]
struct Inner {
    open: HashSet<ViewportId>,
    root: Option<platform::NativeHandle>,
    accessories: HashMap<ViewportId, Accessory>,
    param: HashMap<ViewportId, ParamCursorState>,
    /// Snapshot of the process's top-level windows taken at
    /// `accessory_begin`, before the immediate viewport is created.
    /// Used in `ensure_accessory` to diff against the post-creation
    /// window set and identify the accessory's native handle without
    /// guessing by title or foreground window.
    before_snapshots: HashMap<ViewportId, HashSet<platform::NativeHandle>>,
    /// Candidate count last warned about, to avoid per-frame log spam.
    last_candidate_warn: Option<usize>,
    unsupported_warned: bool,
}

struct Accessory {
    handle: platform::NativeHandle,
    owner_ready: bool,
}

#[derive(Clone, Copy)]
struct ParamCursorState {
    active: bool,
    bucket: u32,
    /// The native cursor is currently applied (so a clear is owed once
    /// when the desired state flips back to inactive).
    applied: bool,
}

/// Record the root window's native handle from the eframe frame.
/// Called once per root frame; only a changed handle has an effect.
pub(crate) fn register_root(frame: &eframe::Frame) {
    let Some(handle) = platform::root_handle(frame) else {
        return;
    };
    let old = {
        let mut inner = lock_state();
        if inner.root == Some(handle) {
            return;
        }
        let old = inner.root.replace(handle);
        for accessory in inner.accessories.values_mut() {
            accessory.owner_ready = false;
        }
        old
    };
    if let Some(old) = old {
        platform::on_window_gone(ViewportId::ROOT, old);
    }
    platform::on_window_ready(ViewportId::ROOT, handle);
}

/// Called when an accessory window (Settings/About) opens.
/// Captures a snapshot of the process's existing top-level windows so
/// that, after the immediate viewport is created, the new native handle
/// can be identified by diffing — never by title or foreground window.
pub(crate) fn accessory_begin(viewport_id: ViewportId) {
    let mut inner = lock_state();
    inner.open.insert(viewport_id);
    if platform::is_supported() && inner.root.is_some() {
        let before: HashSet<platform::NativeHandle> =
            platform::enumerate_our_windows().into_iter().collect();
        inner.before_snapshots.insert(viewport_id, before);
    }
}

/// Called when an accessory window closes: drop its handle mapping and
/// any native cursor state bound to it.
pub(crate) fn accessory_end(viewport_id: ViewportId) {
    let removed = {
        let mut inner = lock_state();
        inner.open.remove(&viewport_id);
        inner.param.remove(&viewport_id);
        inner.before_snapshots.remove(&viewport_id);
        inner.accessories.remove(&viewport_id)
    };
    if let Some(accessory) = removed {
        platform::on_window_gone(viewport_id, accessory.handle);
    }
}

/// Check whether any accessory window is currently open.
#[allow(dead_code)]
pub(crate) fn is_accessory_open() -> bool {
    !lock_state().open.is_empty()
}

/// True once a native owner relationship has been established for this
/// accessory (dialogs use this to skip the legacy manual sync).
pub(crate) fn native_owner_ready(viewport_id: ViewportId) -> bool {
    lock_state()
        .accessories
        .get(&viewport_id)
        .is_some_and(|a| a.owner_ready)
}

/// Ensure the accessory's native handle is mapped and owned. Cheap
/// no-op once established; call once per frame after the viewport has
/// been shown (the immediate viewport's window is created during the
/// show call, so the handle exists by the time this runs).
pub(crate) fn ensure_accessory(viewport_id: ViewportId) {
    if !platform::is_supported() {
        warn_unsupported_once();
        return;
    }
    // Fast path + stale-handle pruning.
    let stale = {
        let inner = lock_state();
        if inner.root.is_none() {
            return;
        }
        match inner.accessories.get(&viewport_id) {
            Some(accessory) if platform::handle_valid(accessory.handle) => {
                if accessory.owner_ready {
                    return;
                }
                None
            }
            Some(accessory) => Some(accessory.handle),
            None => None,
        }
    };
    if let Some(handle) = stale {
        lock_state().accessories.remove(&viewport_id);
        platform::on_window_gone(viewport_id, handle);
    }

    // Establish ownership for a mapped-but-unowned window, or discover
    // the handle of a newly created accessory window.
    let (root, mapped) = {
        let inner = lock_state();
        let Some(root) = inner.root else { return };
        let mapped = inner.accessories.get(&viewport_id).map(|a| a.handle);
        (root, mapped)
    };
    let handle = match mapped {
        Some(handle) => handle,
        None => {
            // Prefer the before/after snapshot diff: enumerate our
            // windows now (post-creation) and diff against the snapshot
            // taken at accessory_begin (pre-creation). The single new
            // window is the accessory's native handle.
            let snapshot_handle = {
                let before = {
                    let mut inner = lock_state();
                    inner.before_snapshots.remove(&viewport_id)
                };
                if let Some(before_set) = before {
                    let after: HashSet<platform::NativeHandle> =
                        platform::enumerate_our_windows().into_iter().collect();
                    let new_windows: Vec<platform::NativeHandle> =
                        after.difference(&before_set).copied().collect();
                    match new_windows.len() {
                        1 => Some(new_windows[0]),
                        0 => {
                            warn!(
                                "modal_window: no new window found for accessory {viewport_id:?} \
                                 via before/after snapshot"
                            );
                            None
                        }
                        count => {
                            warn!(
                                "modal_window: {count} new windows for accessory {viewport_id:?} \
                                 via snapshot; refusing to guess"
                            );
                            None
                        }
                    }
                } else {
                    None
                }
            };
            match snapshot_handle {
                Some(handle) => handle,
                None => {
                    // Fall back to the general discovery mechanism
                    // (excludes root and all known accessory handles).
                    let known: HashSet<platform::NativeHandle> = {
                        let inner = lock_state();
                        let mut known: HashSet<_> =
                            inner.accessories.values().map(|a| a.handle).collect();
                        if let Some(root) = inner.root {
                            known.insert(root);
                        }
                        known
                    };
                    let candidates = platform::discover(root, &known);
                    match candidates.len() {
                        0 => return,
                        1 => candidates[0],
                        count => {
                            let mut inner = lock_state();
                            if inner.last_candidate_warn != Some(count) {
                                inner.last_candidate_warn = Some(count);
                                warn!(
                                    "modal_window: {count} candidate windows for accessory {viewport_id:?}; \
                                     refusing to guess by title or foreground window"
                                );
                            }
                            return;
                        }
                    }
                }
            }
        }
    };

    platform::on_window_ready(viewport_id, handle);
    let ready = platform::establish_owner(handle, root);
    if ready {
        let mut inner = lock_state();
        inner
            .accessories
            .entry(viewport_id)
            .and_modify(|a| a.owner_ready = true)
            .or_insert(Accessory {
                handle,
                owner_ready: true,
            });
        inner.last_candidate_warn = None;
    } else {
        lock_state()
            .accessories
            .entry(viewport_id)
            .or_insert(Accessory {
                handle,
                owner_ready: false,
            });
    }
}

fn warn_unsupported_once() {
    let mut inner = lock_state();
    if !inner.unsupported_warned {
        inner.unsupported_warned = true;
        warn!(
            "modal_window: native owner relationship unsupported on this platform \
             (Wayland/macOS); using viewport minimize sync fallback"
        );
    }
}

/// Reset the desired parameter-cursor state for one viewport pass.
/// Called at the start of each pass that may contain drag controls.
pub(crate) fn param_cursor_begin_pass(viewport_id: ViewportId) {
    let mut inner = lock_state();
    if let Some(state) = inner.param.get_mut(&viewport_id) {
        state.active = false;
    }
}

/// Record that a drag-adjustable control in this viewport is hovered or
/// being dragged this pass.
pub(crate) fn set_param_cursor_active(viewport_id: ViewportId, active: bool, ppp: f32) {
    let mut inner = lock_state();
    let entry = inner.param.entry(viewport_id).or_insert(ParamCursorState {
        active: false,
        bucket: scale_bucket(ppp),
        applied: false,
    });
    if active {
        entry.active = true;
        entry.bucket = scale_bucket(ppp);
    }
}

/// Push desired parameter-cursor state to the native windows. Called
/// once per viewport pass after its UI (for immediate viewports this is
/// after eframe has processed the standard cursor icon, so the custom
/// cursor is the final word for the frame).
pub(crate) fn apply_param_cursors() {
    if !platform::is_supported() {
        return;
    }
    #[allow(clippy::type_complexity)]
    let (sets, clears): (
        Vec<(ViewportId, platform::NativeHandle, u32)>,
        Vec<(ViewportId, platform::NativeHandle)>,
    ) = {
        let mut inner = lock_state();
        let mut handles: HashMap<ViewportId, platform::NativeHandle> = inner
            .accessories
            .iter()
            .map(|(id, a)| (*id, a.handle))
            .collect();
        if let Some(root) = inner.root {
            handles.insert(ViewportId::ROOT, root);
        }
        let mut sets = Vec::new();
        let mut clears = Vec::new();
        for (id, state) in inner.param.iter_mut() {
            let handle = handles.get(id).copied();
            let Some(handle) = handle else { continue };
            if state.active {
                // Re-asserted every pass while active: the Windows
                // backend dedupes internally, and X11 needs the define
                // to land after winit's standard-icon application.
                state.applied = true;
                sets.push((*id, handle, state.bucket));
            } else if state.applied {
                state.applied = false;
                clears.push((*id, handle));
            }
        }
        (sets, clears)
    };
    for (id, handle, bucket) in sets {
        platform::set_window_param_cursor(id, handle, bucket, true);
    }
    for (id, handle) in clears {
        platform::set_window_param_cursor(id, handle, 0, false);
    }
}

impl WindowState {
    fn new() -> Self {
        Self {
            inner: Mutex::new(Inner::default()),
        }
    }
}

// ---------------------------------------------------------------------------
// Platform backends
// ---------------------------------------------------------------------------

/// Windows backend: GWLP_HWNDPARENT ownership, WM_SETCURSOR subclass
/// with a window-scoped HCURSOR for the parameter-drag cursor.
#[cfg(windows)]
mod platform {
    use super::*;
    use std::collections::HashMap;
    use std::ffi::c_void;

    pub(super) type NativeHandle = isize;
    type Hwnd = isize;
    type Hcursor = isize;
    type Lresult = isize;
    type Wparam = usize;
    type Lparam = isize;

    const GWLP_HWNDPARENT: isize = -8;
    const WM_SETCURSOR: u32 = 0x0020;
    const HTCLIENT: isize = 1;
    const SWP_NOSIZE: u32 = 0x0001;
    const SWP_NOMOVE: u32 = 0x0002;
    const SWP_NOZORDER: u32 = 0x0004;
    const SWP_FRAMECHANGED: u32 = 0x0020;

    #[link(name = "user32")]
    extern "system" {
        fn EnumWindows(
            lp_enum_func: Option<unsafe extern "system" fn(Hwnd, Lparam) -> i32>,
            l_param: Lparam,
        ) -> i32;
        fn IsWindow(hwnd: Hwnd) -> i32;
        fn IsWindowVisible(hwnd: Hwnd) -> i32;
        fn GetWindowThreadProcessId(hwnd: Hwnd, process_id: *mut u32) -> u32;
        fn GetCurrentProcessId() -> u32;
        fn GetClassNameW(hwnd: Hwnd, lp_class_name: *mut u16, n_max_count: i32) -> i32;
        fn SetWindowLongPtrW(hwnd: Hwnd, n_index: isize, dw_new_long: isize) -> isize;
        fn SetWindowPos(
            hwnd: Hwnd,
            hwnd_insert_after: Hwnd,
            x: i32,
            y: i32,
            cx: i32,
            cy: i32,
            flags: u32,
        ) -> i32;
        fn SetLastError(error: u32);
        fn GetLastError() -> u32;
        fn SetCursor(h_cursor: Hcursor) -> Hcursor;
        fn SendMessageW(hwnd: Hwnd, msg: u32, w_param: Wparam, l_param: Lparam) -> Lresult;
        fn CreateIconIndirect(icon_info: *const IconInfo) -> Hcursor;
        fn DestroyCursor(h_cursor: Hcursor) -> i32;
    }

    #[link(name = "gdi32")]
    extern "system" {
        fn CreateDIBSection(
            h_dc: isize,
            bitmap_info: *const BitmapInfoHeader,
            usage: u32,
            bits: *mut *mut c_void,
            section: isize,
            offset: u32,
        ) -> isize;
        fn DeleteObject(obj: isize) -> i32;
    }

    #[link(name = "comctl32")]
    extern "system" {
        fn SetWindowSubclass(hwnd: Hwnd, proc: SubclassProc, id: usize, ref_data: usize) -> i32;
        fn RemoveWindowSubclass(hwnd: Hwnd, proc: SubclassProc, id: usize) -> i32;
        fn DefSubclassProc(hwnd: Hwnd, msg: u32, w_param: Wparam, l_param: Lparam) -> Lresult;
    }

    type SubclassProc = unsafe extern "system" fn(
        hwnd: Hwnd,
        msg: u32,
        w_param: Wparam,
        l_param: Lparam,
        sub_id: usize,
        ref_data: usize,
    ) -> Lresult;

    #[repr(C)]
    struct IconInfo {
        f_icon: i32,
        x_hotspot: u32,
        y_hotspot: u32,
        mask: isize,
        color: isize,
    }

    #[repr(C)]
    struct BitmapInfoHeader {
        size: u32,
        width: i32,
        height: i32,
        planes: u16,
        bit_count: u16,
        compression: u32,
        size_image: u32,
        x_pels_per_meter: i32,
        y_pels_per_meter: i32,
        colors_used: u32,
        colors_important: u32,
    }

    /// Viewport id -> cursor currently forced by the subclass proc.
    static ACTIVE: OnceLock<Mutex<HashMap<ViewportId, Hcursor>>> = OnceLock::new();
    /// (Viewport, scale bucket) -> created HCURSORs.
    static CURSOR_CACHE: OnceLock<Mutex<HashMap<(ViewportId, u32), Hcursor>>> = OnceLock::new();
    /// (Viewport, HWND) -> leaked refdata pointer for installed subclasses.
    static INSTALLED: OnceLock<Mutex<HashMap<(ViewportId, Hwnd), usize>>> = OnceLock::new();

    fn active_map() -> &'static Mutex<HashMap<ViewportId, Hcursor>> {
        ACTIVE.get_or_init(|| Mutex::new(HashMap::new()))
    }
    fn cursor_cache() -> &'static Mutex<HashMap<(ViewportId, u32), Hcursor>> {
        CURSOR_CACHE.get_or_init(|| Mutex::new(HashMap::new()))
    }
    fn installed() -> &'static Mutex<HashMap<(ViewportId, Hwnd), usize>> {
        INSTALLED.get_or_init(|| Mutex::new(HashMap::new()))
    }
    pub(super) fn is_supported() -> bool {
        true
    }

    pub(super) fn root_handle(frame: &eframe::Frame) -> Option<NativeHandle> {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        match frame.window_handle().ok()?.as_raw() {
            RawWindowHandle::Win32(handle) => Some(handle.hwnd.get()),
            _ => None,
        }
    }

    pub(super) fn handle_valid(handle: NativeHandle) -> bool {
        handle != 0 && unsafe { IsWindow(handle) } != 0
    }

    pub(super) fn discover(root: NativeHandle, known: &HashSet<NativeHandle>) -> Vec<NativeHandle> {
        unsafe extern "system" fn collect(hwnd: Hwnd, param: Lparam) -> i32 {
            let candidates = &mut *(param as *mut Vec<Hwnd>);
            let mut pid = 0u32;
            GetWindowThreadProcessId(hwnd, &mut pid);
            if pid != GetCurrentProcessId() || IsWindowVisible(hwnd) == 0 {
                return 1;
            }
            let mut class_buf = [0u16; 64];
            let len = GetClassNameW(hwnd, class_buf.as_mut_ptr(), class_buf.len() as i32);
            if len > 0 {
                let class = String::from_utf16_lossy(&class_buf[..len as usize]);
                // IME helper windows belong to the process but are not
                // application windows.
                if class == "IME" {
                    return 1;
                }
            }
            candidates.push(hwnd);
            1
        }

        let mut all = Vec::new();
        unsafe {
            EnumWindows(Some(collect), (&mut all as *mut Vec<Hwnd>) as Lparam);
        }
        all.into_iter()
            .filter(|h| *h != root && !known.contains(h))
            .collect()
    }

    /// Enumerate all visible top-level windows belonging to this process.
    /// Used for the before/after snapshot diff when discovering a newly
    /// created accessory window's native handle.
    pub(super) fn enumerate_our_windows() -> Vec<NativeHandle> {
        unsafe extern "system" fn collect(hwnd: Hwnd, param: Lparam) -> i32 {
            let windows = &mut *(param as *mut Vec<Hwnd>);
            let mut pid = 0u32;
            GetWindowThreadProcessId(hwnd, &mut pid);
            if pid != GetCurrentProcessId() || IsWindowVisible(hwnd) == 0 {
                return 1;
            }
            let mut class_buf = [0u16; 64];
            let len = GetClassNameW(hwnd, class_buf.as_mut_ptr(), class_buf.len() as i32);
            if len > 0 {
                let class = String::from_utf16_lossy(&class_buf[..len as usize]);
                if class == "IME" {
                    return 1;
                }
            }
            windows.push(hwnd);
            1
        }

        let mut all = Vec::new();
        unsafe {
            EnumWindows(Some(collect), (&mut all as *mut Vec<Hwnd>) as Lparam);
        }
        all
    }

    pub(super) fn establish_owner(child: NativeHandle, owner: NativeHandle) -> bool {
        if child == 0 || owner == 0 || child == owner {
            return false;
        }
        unsafe {
            SetLastError(0);
            // GWLP_HWNDPARENT turns a top-level window into an owned
            // window: it stays above its owner, follows minimize/
            // restore, and gets no separate taskbar button. The return
            // value is the previous owner (usually NULL), so an error
            // is only detectable via GetLastError.
            let _previous = SetWindowLongPtrW(child, GWLP_HWNDPARENT, owner);
            let error = GetLastError();
            if error != 0 {
                warn!("modal_window: SetWindowLongPtrW(GWLP_HWNDPARENT) failed: error {error}");
                return false;
            }
            // Refresh the frame so the new owner relationship applies.
            SetWindowPos(
                child,
                0,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_FRAMECHANGED,
            );
            true
        }
    }

    unsafe extern "system" fn subclass_proc(
        hwnd: Hwnd,
        msg: u32,
        w_param: Wparam,
        l_param: Lparam,
        _sub_id: usize,
        ref_data: usize,
    ) -> Lresult {
        if msg == WM_SETCURSOR && ref_data != 0 {
            let viewport_id = &*(ref_data as *const ViewportId);
            let cursor = active_map()
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .get(viewport_id)
                .copied();
            if let Some(cursor) = cursor {
                SetCursor(cursor);
                return 1;
            }
        }
        DefSubclassProc(hwnd, msg, w_param, l_param)
    }

    pub(super) fn on_window_ready(viewport_id: ViewportId, handle: NativeHandle) {
        let key = (viewport_id, handle);
        {
            let installed = installed().lock().unwrap_or_else(|e| e.into_inner());
            if installed.contains_key(&key) {
                return;
            }
        }
        let ref_data = Box::into_raw(Box::new(viewport_id)) as usize;
        let ok = unsafe { SetWindowSubclass(handle, subclass_proc, 1, ref_data) };
        if ok == 0 {
            // Reclaim the box; the window keeps winit's own cursor handling.
            drop(unsafe { Box::from_raw(ref_data as *mut ViewportId) });
            warn!(
                "modal_window: SetWindowSubclass failed for {viewport_id:?} (error {})",
                unsafe { GetLastError() }
            );
            return;
        }
        installed()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(key, ref_data);
    }

    pub(super) fn on_window_gone(viewport_id: ViewportId, handle: NativeHandle) {
        active_map()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&viewport_id);
        let ref_data = installed()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&(viewport_id, handle));
        if let Some(ref_data) = ref_data {
            if handle_valid(handle) {
                unsafe { RemoveWindowSubclass(handle, subclass_proc, 1) };
            }
            drop(unsafe { Box::from_raw(ref_data as *mut ViewportId) });
        }
        let mut cache = cursor_cache().lock().unwrap_or_else(|e| e.into_inner());
        let keys: Vec<_> = cache
            .keys()
            .filter(|(id, _)| *id == viewport_id)
            .copied()
            .collect();
        for key in keys {
            if let Some(cursor) = cache.remove(&key) {
                unsafe { DestroyCursor(cursor) };
            }
        }
    }

    pub(super) fn set_window_param_cursor(
        viewport_id: ViewportId,
        handle: NativeHandle,
        bucket: u32,
        active: bool,
    ) {
        if active {
            let Some(cursor) = get_or_create_cursor(viewport_id, bucket) else {
                return;
            };
            let mut map = active_map().lock().unwrap_or_else(|e| e.into_inner());
            if map.get(&viewport_id) == Some(&cursor) {
                return; // subclass already forcing this cursor
            }
            map.insert(viewport_id, cursor);
            drop(map);
        } else {
            let mut map = active_map().lock().unwrap_or_else(|e| e.into_inner());
            if map.remove(&viewport_id).is_none() {
                return;
            }
            drop(map);
        }
        // Re-run the window's cursor logic now so the change is visible
        // without waiting for the next mouse move. When active, our
        // subclass answers WM_SETCURSOR with the custom cursor (and
        // returns TRUE, so winit's own cursor is not applied); when
        // inactive it delegates and winit applies its current cursor.
        unsafe {
            SendMessageW(handle, WM_SETCURSOR, handle as Wparam, HTCLIENT as Lparam);
        }
    }

    fn get_or_create_cursor(viewport_id: ViewportId, bucket: u32) -> Option<Hcursor> {
        {
            let cache = cursor_cache().lock().unwrap_or_else(|e| e.into_inner());
            if let Some(cursor) = cache.get(&(viewport_id, bucket)) {
                return Some(*cursor);
            }
        }
        let scale = bucket as f32 / 4.0;
        let bitmap = crate::param_cursor::param_cursor_bitmap(scale);
        let cursor = create_hcursor(&bitmap)?;
        cursor_cache()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert((viewport_id, bucket), cursor);
        Some(cursor)
    }

    /// Build a window-scoped HCURSOR from the straight-alpha bitmap:
    /// a top-down 32bpp color DIB section (premultiplied) plus a 1bpp
    /// AND mask, via `CreateIconIndirect`. Never `SetSystemCursor`.
    fn create_hcursor(bitmap: &crate::param_cursor::ParamCursorBitmap) -> Option<Hcursor> {
        let width = bitmap.width as i32;
        let height = bitmap.height as i32;
        unsafe {
            // Color bitmap (top-down).
            let color_header = BitmapInfoHeader {
                size: std::mem::size_of::<BitmapInfoHeader>() as u32,
                width,
                height: -height,
                planes: 1,
                bit_count: 32,
                compression: 0,
                size_image: 0,
                x_pels_per_meter: 0,
                y_pels_per_meter: 0,
                colors_used: 0,
                colors_important: 0,
            };
            let mut color_bits: *mut c_void = std::ptr::null_mut();
            let color = CreateDIBSection(0, &color_header, 0, &mut color_bits, 0, 0);
            if color == 0 || color_bits.is_null() {
                warn!(
                    "modal_window: CreateDIBSection (color) failed: error {}",
                    GetLastError()
                );
                return None;
            }
            let dst = std::slice::from_raw_parts_mut(color_bits as *mut u8, bitmap.rgba.len());
            for (px, src) in bitmap.rgba.chunks_exact(4).enumerate() {
                let a = src[3] as u32;
                dst[px * 4] = ((src[2] as u32 * a) / 255) as u8;
                dst[px * 4 + 1] = ((src[1] as u32 * a) / 255) as u8;
                dst[px * 4 + 2] = ((src[0] as u32 * a) / 255) as u8;
                dst[px * 4 + 3] = src[3];
            }

            // AND mask (top-down, 1bpp, rows padded to 32 bits):
            // 1 = transparent (only where the bitmap alpha is 0).
            let mask_header = BitmapInfoHeader {
                size: std::mem::size_of::<BitmapInfoHeader>() as u32,
                width,
                height: -height,
                planes: 1,
                bit_count: 1,
                compression: 0,
                size_image: 0,
                x_pels_per_meter: 0,
                y_pels_per_meter: 0,
                colors_used: 0,
                colors_important: 0,
            };
            let mut mask_bits: *mut c_void = std::ptr::null_mut();
            let mask = CreateDIBSection(0, &mask_header, 0, &mut mask_bits, 0, 0);
            if mask == 0 || mask_bits.is_null() {
                warn!(
                    "modal_window: CreateDIBSection (mask) failed: error {}",
                    GetLastError()
                );
                DeleteObject(color);
                return None;
            }
            let row_pitch = (((width as usize) + 31) / 32) * 4;
            let mask_dst =
                std::slice::from_raw_parts_mut(mask_bits as *mut u8, row_pitch * height as usize);
            mask_dst.fill(0);
            for y in 0..bitmap.height as usize {
                for x in 0..bitmap.width as usize {
                    let alpha = bitmap.rgba[(y * bitmap.width as usize + x) * 4 + 3];
                    if alpha == 0 {
                        mask_dst[y * row_pitch + x / 8] |= 0x80 >> (x % 8);
                    }
                }
            }

            let info = IconInfo {
                f_icon: 0,
                x_hotspot: bitmap.hotspot_x as u32,
                y_hotspot: bitmap.hotspot_y as u32,
                mask,
                color,
            };
            let cursor = CreateIconIndirect(&info);
            DeleteObject(color);
            DeleteObject(mask);
            if cursor == 0 {
                warn!(
                    "modal_window: CreateIconIndirect failed: error {}",
                    GetLastError()
                );
                return None;
            }
            Some(cursor)
        }
    }
}

/// Linux/X11 backend. Loaded lazily with `dlopen` so the binary only
/// needs the runtime libraries; failures degrade to "unsupported".
/// Wayland sessions report unsupported without touching XWayland.
#[cfg(target_os = "linux")]
mod platform {
    use super::*;
    use std::collections::HashMap;
    use std::ffi::{c_char, c_int, c_long, c_uchar, c_uint, c_ulong, c_void};

    pub(super) type NativeHandle = u64;
    type Display = c_void;

    const RTLD_LAZY: c_int = 1;
    const XA_CARDINAL: u64 = 6;

    #[link(name = "dl")]
    extern "C" {
        fn dlopen(filename: *const c_char, flag: c_int) -> *mut c_void;
        fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
    }

    type XOpenDisplayFn = unsafe extern "C" fn(*const c_char) -> *mut Display;
    type XDefaultScreenFn = unsafe extern "C" fn(*mut Display) -> c_int;
    type XRootWindowFn = unsafe extern "C" fn(*mut Display, c_int) -> u64;
    type XQueryTreeFn = unsafe extern "C" fn(
        *mut Display,
        u64,
        *mut u64,
        *mut u64,
        *mut *mut u64,
        *mut c_uint,
    ) -> c_int;
    type XGetWindowPropertyFn = unsafe extern "C" fn(
        *mut Display,
        u64,
        u64,
        c_long,
        c_long,
        c_int,
        u64,
        *mut u64,
        *mut c_int,
        *mut c_ulong,
        *mut c_ulong,
        *mut *mut c_uchar,
    ) -> c_int;
    type XInternAtomFn = unsafe extern "C" fn(*mut Display, *const c_char, c_int) -> u64;
    type XSetTransientForHintFn = unsafe extern "C" fn(*mut Display, u64, u64);
    type XGetTransientForHintFn = unsafe extern "C" fn(*mut Display, u64, *mut u64) -> c_int;
    type XGetWindowAttributesFn = unsafe extern "C" fn(*mut Display, u64, *mut u8) -> c_int;
    type XDefineCursorFn = unsafe extern "C" fn(*mut Display, u64, u64) -> c_int;
    type XUndefineCursorFn = unsafe extern "C" fn(*mut Display, u64) -> c_int;
    type XFreeCursorFn = unsafe extern "C" fn(*mut Display, u64) -> c_int;
    type XFreeFn = unsafe extern "C" fn(*mut c_void) -> c_int;
    type XSyncFn = unsafe extern "C" fn(*mut Display, c_int) -> c_int;
    type XErrorHandlerFn = unsafe extern "C" fn(*mut Display, *mut c_void) -> c_int;
    type XSetErrorHandlerFn =
        unsafe extern "C" fn(Option<XErrorHandlerFn>) -> Option<XErrorHandlerFn>;
    type XcursorImageCreateFn = unsafe extern "C" fn(c_int, c_int) -> *mut c_void;
    type XcursorImageDestroyFn = unsafe extern "C" fn(*mut c_void);
    type XcursorImageLoadCursorFn = unsafe extern "C" fn(*mut Display, *const c_void) -> u64;

    /// libXcursor's `XcursorImage` ABI (offsets verified against the
    /// x11-dl bindings): version, size, width, height, xhot, yhot,
    /// delay, then the pixels pointer.
    #[repr(C)]
    struct XcursorImage {
        version: c_uint,
        size: c_uint,
        width: c_uint,
        height: c_uint,
        xhot: c_uint,
        yhot: c_uint,
        delay: c_uint,
        pixels: *mut c_uint,
    }

    struct X11 {
        display: *mut Display,
        root: u64,
        pid_atom: u64,
        query_tree: XQueryTreeFn,
        get_window_property: XGetWindowPropertyFn,
        set_transient_for_hint: XSetTransientForHintFn,
        get_transient_for_hint: XGetTransientForHintFn,
        get_window_attributes: XGetWindowAttributesFn,
        define_cursor: XDefineCursorFn,
        undefine_cursor: XUndefineCursorFn,
        free_cursor: XFreeCursorFn,
        free: XFreeFn,
        sync: XSyncFn,
        xcursor_create: Option<XcursorImageCreateFn>,
        xcursor_destroy: Option<XcursorImageDestroyFn>,
        xcursor_load_cursor: Option<XcursorImageLoadCursorFn>,
    }

    // The connection is only ever used from the UI thread.
    unsafe impl Send for X11 {}
    unsafe impl Sync for X11 {}

    static X11_CONN: OnceLock<Option<X11>> = OnceLock::new();
    static XCURSOR_CACHE: OnceLock<Mutex<HashMap<(ViewportId, u32), u64>>> = OnceLock::new();

    fn cursor_cache() -> &'static Mutex<HashMap<(ViewportId, u32), u64>> {
        XCURSOR_CACHE.get_or_init(|| Mutex::new(HashMap::new()))
    }

    unsafe extern "C" fn ignore_x_error(_display: *mut Display, _event: *mut c_void) -> c_int {
        0
    }

    fn wayland_active() -> bool {
        let forced_x11 =
            std::env::var("WINIT_UNIX_BACKEND").is_ok_and(|v| v.eq_ignore_ascii_case("x11"));
        !forced_x11 && std::env::var_os("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty())
    }

    fn x11() -> Option<&'static X11> {
        X11_CONN.get_or_init(init_x11).as_ref()
    }

    fn init_x11() -> Option<X11> {
        unsafe {
            let x11_name = std::ffi::CString::new("libX11.so.6").ok()?;
            let x11_lib = dlopen(x11_name.as_ptr(), RTLD_LAZY);
            if x11_lib.is_null() {
                return None;
            }
            macro_rules! sym {
                ($name:literal, $ty:ty) => {{
                    let name = std::ffi::CString::new($name).ok()?;
                    let ptr = dlsym(x11_lib, name.as_ptr());
                    if ptr.is_null() {
                        return None;
                    }
                    std::mem::transmute::<*mut c_void, $ty>(ptr)
                }};
            }
            let open: XOpenDisplayFn = sym!("XOpenDisplay", XOpenDisplayFn);
            let display = open(std::ptr::null());
            if display.is_null() {
                return None;
            }
            let set_error_handler: XSetErrorHandlerFn =
                sym!("XSetErrorHandler", XSetErrorHandlerFn);
            let _previous = set_error_handler(Some(ignore_x_error));
            let default_screen: XDefaultScreenFn = sym!("XDefaultScreen", XDefaultScreenFn);
            let root_window: XRootWindowFn = sym!("XRootWindow", XRootWindowFn);
            let root = root_window(display, default_screen(display));
            let intern: XInternAtomFn = sym!("XInternAtom", XInternAtomFn);
            let pid_name = std::ffi::CString::new("_NET_WM_PID").ok()?;
            let pid_atom = intern(display, pid_name.as_ptr(), 0);
            let xcursor_name = std::ffi::CString::new("libXcursor.so.1").ok()?;
            let xcursor_lib = dlopen(xcursor_name.as_ptr(), RTLD_LAZY);
            let osym = |lib: *mut c_void, name: &str| -> Option<*mut c_void> {
                if lib.is_null() {
                    return None;
                }
                let cname = std::ffi::CString::new(name).ok()?;
                let ptr = dlsym(lib, cname.as_ptr());
                (!ptr.is_null()).then_some(ptr)
            };
            Some(X11 {
                display,
                root,
                pid_atom,
                query_tree: sym!("XQueryTree", XQueryTreeFn),
                get_window_property: sym!("XGetWindowProperty", XGetWindowPropertyFn),
                set_transient_for_hint: sym!("XSetTransientForHint", XSetTransientForHintFn),
                get_transient_for_hint: sym!("XGetTransientForHint", XGetTransientForHintFn),
                get_window_attributes: sym!("XGetWindowAttributes", XGetWindowAttributesFn),
                define_cursor: sym!("XDefineCursor", XDefineCursorFn),
                undefine_cursor: sym!("XUndefineCursor", XUndefineCursorFn),
                free_cursor: sym!("XFreeCursor", XFreeCursorFn),
                free: sym!("XFree", XFreeFn),
                sync: sym!("XSync", XSyncFn),
                xcursor_create: osym(xcursor_lib, "XcursorImageCreate")
                    .map(|p| std::mem::transmute(p)),
                xcursor_destroy: osym(xcursor_lib, "XcursorImageDestroy")
                    .map(|p| std::mem::transmute(p)),
                xcursor_load_cursor: osym(xcursor_lib, "XcursorImageLoadCursor")
                    .map(|p| std::mem::transmute(p)),
            })
        }
    }

    pub(super) fn is_supported() -> bool {
        !wayland_active()
    }

    pub(super) fn root_handle(frame: &eframe::Frame) -> Option<NativeHandle> {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        match frame.window_handle().ok()?.as_raw() {
            RawWindowHandle::Xlib(handle) => Some(handle.window),
            _ => None,
        }
    }

    pub(super) fn handle_valid(handle: NativeHandle) -> bool {
        let Some(conn) = x11() else { return false };
        if handle == 0 {
            return false;
        }
        // Opaque buffer comfortably larger than XWindowAttributes.
        let mut attrs = [0u8; 256];
        unsafe { (conn.get_window_attributes)(conn.display, handle, attrs.as_mut_ptr()) != 0 }
    }

    pub(super) fn discover(root: NativeHandle, known: &HashSet<NativeHandle>) -> Vec<NativeHandle> {
        let Some(conn) = x11() else { return Vec::new() };
        let our_pid = std::process::id();
        let mut candidates = Vec::new();
        // Window managers reparent client windows into frame windows,
        // so our windows are descendants of the root, not direct
        // children. Walk a few levels down looking for _NET_WM_PID.
        let mut stack: Vec<(u64, u32)> = vec![(conn.root, 0)];
        let mut visited: HashSet<u64> = HashSet::new();
        while let Some((parent, depth)) = stack.pop() {
            if depth > 4 || !visited.insert(parent) {
                continue;
            }
            unsafe {
                let mut root_return = 0u64;
                let mut parent_return = 0u64;
                let mut children: *mut u64 = std::ptr::null_mut();
                let mut count: c_uint = 0;
                if (conn.query_tree)(
                    conn.display,
                    parent,
                    &mut root_return,
                    &mut parent_return,
                    &mut children,
                    &mut count,
                ) == 0
                {
                    continue;
                }
                if count == 0 || children.is_null() {
                    continue;
                }
                let windows = std::slice::from_raw_parts(children, count as usize);
                let mut deeper = Vec::new();
                for window in windows {
                    let window = *window;
                    deeper.push(window);
                    if window == root || known.contains(&window) {
                        continue;
                    }
                    let mut actual_type = 0u64;
                    let mut actual_format: c_int = 0;
                    let mut nitems: c_ulong = 0;
                    let mut bytes_after: c_ulong = 0;
                    let mut prop: *mut c_uchar = std::ptr::null_mut();
                    let status = (conn.get_window_property)(
                        conn.display,
                        window,
                        conn.pid_atom,
                        0,
                        1,
                        0,
                        XA_CARDINAL,
                        &mut actual_type,
                        &mut actual_format,
                        &mut nitems,
                        &mut bytes_after,
                        &mut prop,
                    );
                    // XGetWindowProperty returns 0 (Success) on success.
                    if status != 0 || prop.is_null() {
                        continue;
                    }
                    let pid = if actual_format == 32 && nitems > 0 {
                        *(prop as *const c_ulong) as u32
                    } else {
                        0
                    };
                    (conn.free)(prop as *mut c_void);
                    if pid == our_pid {
                        candidates.push(window);
                    }
                }
                if !children.is_null() {
                    (conn.free)(children as *mut c_void);
                }
                for window in deeper {
                    stack.push((window, depth + 1));
                }
            }
        }
        candidates
    }

    /// Enumerate all top-level windows belonging to this process,
    /// walking the window tree from `root`. Used for the before/after
    /// snapshot diff when discovering a newly created accessory
    /// window's native handle.
    pub(super) fn enumerate_our_windows() -> Vec<NativeHandle> {
        let Some(conn) = x11() else { return Vec::new() };
        let our_pid = std::process::id();
        let mut windows = Vec::new();
        let mut stack: Vec<(u64, u32)> = vec![(conn.root, 0)];
        let mut visited: HashSet<u64> = HashSet::new();
        while let Some((parent, depth)) = stack.pop() {
            if depth > 4 || !visited.insert(parent) {
                continue;
            }
            unsafe {
                let mut root_return = 0u64;
                let mut parent_return = 0u64;
                let mut children: *mut u64 = std::ptr::null_mut();
                let mut count: c_uint = 0;
                if (conn.query_tree)(
                    conn.display,
                    parent,
                    &mut root_return,
                    &mut parent_return,
                    &mut children,
                    &mut count,
                ) == 0
                {
                    continue;
                }
                if count == 0 || children.is_null() {
                    continue;
                }
                let child_windows = std::slice::from_raw_parts(children, count as usize);
                for window in child_windows {
                    let window = *window;
                    stack.push((window, depth + 1));
                    let mut actual_type = 0u64;
                    let mut actual_format: c_int = 0;
                    let mut nitems: c_ulong = 0;
                    let mut bytes_after: c_ulong = 0;
                    let mut prop: *mut c_uchar = std::ptr::null_mut();
                    let status = (conn.get_window_property)(
                        conn.display,
                        window,
                        conn.pid_atom,
                        0,
                        1,
                        0,
                        XA_CARDINAL,
                        &mut actual_type,
                        &mut actual_format,
                        &mut nitems,
                        &mut bytes_after,
                        &mut prop,
                    );
                    if status != 0 || prop.is_null() {
                        continue;
                    }
                    let pid = if actual_format == 32 && nitems > 0 {
                        *(prop as *const c_ulong) as u32
                    } else {
                        0
                    };
                    (conn.free)(prop as *mut c_void);
                    if pid == our_pid {
                        windows.push(window);
                    }
                }
                if !children.is_null() {
                    (conn.free)(children as *mut c_void);
                }
            }
        }
        windows
    }

    pub(super) fn establish_owner(child: NativeHandle, owner: NativeHandle) -> bool {
        let Some(conn) = x11() else { return false };
        if child == 0 || owner == 0 || child == owner {
            return false;
        }
        unsafe {
            (conn.set_transient_for_hint)(conn.display, child, owner);
            (conn.sync)(conn.display, 0);
            let mut actual_owner = 0u64;
            // Read back: only report success when the WM hint is really set.
            (conn.get_transient_for_hint)(conn.display, child, &mut actual_owner) != 0
                && actual_owner == owner
        }
    }

    pub(super) fn on_window_ready(_viewport_id: ViewportId, _handle: NativeHandle) {}

    pub(super) fn on_window_gone(viewport_id: ViewportId, _handle: NativeHandle) {
        let Some(conn) = x11() else { return };
        let mut cache = cursor_cache().lock().unwrap_or_else(|e| e.into_inner());
        let keys: Vec<_> = cache
            .keys()
            .filter(|(id, _)| *id == viewport_id)
            .copied()
            .collect();
        for key in keys {
            if let Some(cursor) = cache.remove(&key) {
                unsafe { (conn.free_cursor)(conn.display, cursor) };
            }
        }
    }

    pub(super) fn set_window_param_cursor(
        viewport_id: ViewportId,
        handle: NativeHandle,
        bucket: u32,
        active: bool,
    ) {
        let Some(conn) = x11() else { return };
        unsafe {
            if active {
                let Some(cursor) = get_or_create_cursor(conn, viewport_id, bucket) else {
                    return;
                };
                // Defined every frame while active: for immediate
                // viewports this runs after eframe applied winit's
                // standard icon; for the root viewport winit dedupes
                // icon changes, so re-defining here is what makes the
                // custom cursor stick from the second frame on.
                (conn.define_cursor)(conn.display, handle, cursor);
            } else {
                (conn.undefine_cursor)(conn.display, handle);
            }
            (conn.sync)(conn.display, 0);
        }
    }

    fn get_or_create_cursor(conn: &X11, viewport_id: ViewportId, bucket: u32) -> Option<u64> {
        {
            let cache = cursor_cache().lock().unwrap_or_else(|e| e.into_inner());
            if let Some(cursor) = cache.get(&(viewport_id, bucket)) {
                return Some(*cursor);
            }
        }
        let (create, destroy, load) = (
            conn.xcursor_create?,
            conn.xcursor_destroy?,
            conn.xcursor_load_cursor?,
        );
        let scale = bucket as f32 / 4.0;
        let bitmap = crate::param_cursor::param_cursor_bitmap(scale);
        let cursor = unsafe {
            let image = create(bitmap.width as c_int, bitmap.height as c_int);
            if image.is_null() {
                return None;
            }
            let image = &mut *(image as *mut XcursorImage);
            image.xhot = bitmap.hotspot_x as c_uint;
            image.yhot = bitmap.hotspot_y as c_uint;
            image.delay = 0;
            if image.pixels.is_null() {
                destroy(image as *mut XcursorImage as *mut c_void);
                return None;
            }
            let pixels = std::slice::from_raw_parts_mut(
                image.pixels,
                bitmap.width as usize * bitmap.height as usize,
            );
            // Xcursor pixels are premultiplied ARGB.
            let (chunks, remainder) = bitmap.rgba.as_chunks::<4>();
            debug_assert!(remainder.is_empty());
            for (px, src) in pixels.iter_mut().zip(chunks) {
                let a = src[3] as u32;
                let r = src[0] as u32 * a / 255;
                let g = src[1] as u32 * a / 255;
                let b = src[2] as u32 * a / 255;
                *px = (a << 24) | (r << 16) | (g << 8) | b;
            }
            let cursor = load(conn.display, image as *const XcursorImage as *const c_void);
            destroy(image as *mut XcursorImage as *mut c_void);
            cursor
        };
        if cursor == 0 {
            warn!("modal_window: XcursorImageLoadCursor failed");
            return None;
        }
        cursor_cache()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert((viewport_id, bucket), cursor);
        Some(cursor)
    }
}

/// Unsupported platforms (macOS and others): no native owner/cursor
/// API is used and nothing is claimed to be implemented.
#[cfg(not(any(windows, target_os = "linux")))]
mod platform {
    use super::*;

    pub(super) type NativeHandle = u64;

    pub(super) fn is_supported() -> bool {
        false
    }

    pub(super) fn root_handle(_frame: &eframe::Frame) -> Option<NativeHandle> {
        None
    }

    pub(super) fn handle_valid(_handle: NativeHandle) -> bool {
        false
    }

    pub(super) fn discover(
        _root: NativeHandle,
        _known: &HashSet<NativeHandle>,
    ) -> Vec<NativeHandle> {
        Vec::new()
    }

    pub(super) fn enumerate_our_windows() -> Vec<NativeHandle> {
        Vec::new()
    }

    pub(super) fn establish_owner(_child: NativeHandle, _owner: NativeHandle) -> bool {
        false
    }

    pub(super) fn on_window_ready(_viewport_id: ViewportId, _handle: NativeHandle) {}

    pub(super) fn on_window_gone(_viewport_id: ViewportId, _handle: NativeHandle) {}

    pub(super) fn set_window_param_cursor(
        _viewport_id: ViewportId,
        _handle: NativeHandle,
        _bucket: u32,
        _active: bool,
    ) {
    }
}
