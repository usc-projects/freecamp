//! Temporary crash-recovery snapshot (`session.tmp.json`).
//!
//! This file is **not** a metadata cache and **not** the download ledger
//! (see [`crate::ledger`]). It exists only so that an abnormal termination
//! can restore the previous session's representation — Free List entries
//! and UI state — without depending on a successful Bandcamp refetch.
//! Entries restored from it are marked as requiring update; a later Fetch
//! replaces them with fresh page data. On normal (acknowledged) exit the
//! file is deleted.
//!
//! Format v2 (Stage 5B.5) adds, on top of the v1 free-list/selection:
//! placeholder flags per track, focused rows + anchor (by stable
//! identity), group/album expansion, active view/tab, filters, sort
//! choices, Collection *view state only* (entries/tracklists always
//! come from SQLite — never copied here), and scroll offsets. All v2
//! fields are `#[serde(default)]`, so v1 documents load safely with
//! empty/default UI state (nothing is fabricated: unknown v1 aspects
//! simply stay unknown). Signed/stream/redownload URLs are never
//! written: entries carry only canonical source URLs and display
//! fields, and durable download state lives in the ledger/sidecars.
//!
//! Writes are atomic via [`crate::config::atomic_write`] (temp file,
//! full write, fsync, rename, directory sync), so a failed new write
//! never destroys the last good snapshot. A corrupt snapshot found
//! at load is preserved aside (`session.tmp.json.broken-<secs>`) and
//! reported, never silently ignored or deleted.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};

/// One track in the session representation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SessionTrack {
    pub number: u32,
    pub title: String,
    pub duration_secs: f64,
    pub is_available: bool,
    #[serde(default)]
    pub can_stream: bool,
    #[serde(default)]
    pub licence_kind: crate::model::LicenceKind,
    /// Hidden-track/gap placeholder (v2; v1 defaults to false).
    #[serde(default)]
    pub is_placeholder: bool,
}

/// One release (album or standalone track) in the session representation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SessionEntry {
    /// Canonical source URL used to refetch/identify the release.
    pub source_url: String,
    /// `album` or `track`.
    pub kind: String,
    /// Bandcamp tralbum id when known (0 = unknown).
    pub id: u64,
    pub title: String,
    pub artist: String,
    pub tracks: Vec<SessionTrack>,
    /// Restored entries have not been refreshed yet. For standalone
    /// tracks this is also the persisted stale/unverified marker.
    pub needs_update: bool,
}

/// A selection/focus reference restorable by stable identity
/// (source URL + track number), never by title or row index.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SessionSelection {
    pub source_url: String,
    /// Track number, or `None` for the whole release.
    pub track_number: Option<u32>,
}

/// A selected Collection row identity (view state only — the entry
/// itself and its tracklist are restored from SQLite, never copied).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CollectionSelectionKey {
    pub account: String,
    pub item_id: u64,
    pub item_type: String,
}

/// The crash-recovery snapshot document (current written version: 2;
/// version 1 documents load with serde defaults for v2 fields).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SessionSnapshot {
    pub version: u32,
    pub saved_at: i64,
    pub free_list: Vec<SessionEntry>,
    pub selection: Vec<SessionSelection>,
    /// Ledger job ids in queue order (durable details live in the
    /// ledger). Kept for v1 shape compatibility; currently always
    /// empty because the ledger is the independent source of truth
    /// for jobs and must not be duplicated here.
    pub queue_job_ids: Vec<i64>,
    /// Focused Free List rows by stable identity (v2).
    #[serde(default)]
    pub focused: Vec<SessionSelection>,
    /// Focus anchor row by stable identity (v2).
    #[serde(default)]
    pub focus_anchor: Option<SessionSelection>,
    /// Collapsed Free List group domains (v2).
    #[serde(default)]
    pub collapsed_groups: Vec<String>,
    /// Source URLs of expanded albums (v2).
    #[serde(default)]
    pub expanded_albums: Vec<String>,
    /// Active catalogue view: `"free"` or `"collection"` (v2).
    #[serde(default)]
    pub view: String,
    /// Active settings tab name (v2).
    #[serde(default)]
    pub settings_tab: String,
    /// Free List text filter (v2).
    #[serde(default)]
    pub filter: String,
    /// Free List sort column: `"date"`/`"artist"`/`"title"` (v2).
    #[serde(default)]
    pub sort_col: String,
    /// Free List sort direction (v2).
    #[serde(default)]
    pub sort_asc: bool,
    /// Collection text filter (v2 view state only).
    #[serde(default)]
    pub collection_filter: String,
    /// Collection sort: `"bandcamp"`/`"title-asc"`/`"title-desc"`/`"artist-asc"` (v2).
    #[serde(default)]
    pub collection_sort: String,
    /// Selected Collection identities (v2 view state only).
    #[serde(default)]
    pub collection_selection: Vec<CollectionSelectionKey>,
    /// Free List scroll offsets in pixels (v2).
    #[serde(default)]
    pub scroll_free_x: f32,
    #[serde(default)]
    pub scroll_free_y: f32,
    /// Collection scroll offset in pixels (v2).
    #[serde(default)]
    pub scroll_collection_y: f32,
}

impl SessionSnapshot {
    pub fn new(free_list: Vec<SessionEntry>, selection: Vec<SessionSelection>) -> Self {
        Self {
            version: 2,
            saved_at: now_secs(),
            free_list,
            selection,
            queue_job_ids: Vec::new(),
            focused: Vec::new(),
            focus_anchor: None,
            collapsed_groups: Vec::new(),
            expanded_albums: Vec::new(),
            view: String::new(),
            settings_tab: String::new(),
            filter: String::new(),
            sort_col: String::new(),
            sort_asc: false,
            collection_filter: String::new(),
            collection_sort: String::new(),
            collection_selection: Vec::new(),
            scroll_free_x: 0.0,
            scroll_free_y: 0.0,
            scroll_collection_y: 0.0,
        }
    }
}

fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// The snapshot path next to the active config file.
pub fn snapshot_path(config_path: &Path) -> PathBuf {
    config_path.with_file_name("session.tmp.json")
}

/// Write the snapshot atomically (debounced by the caller): full
/// JSON to a temp file, fsync, atomic rename (see
/// [`crate::config::atomic_write`]). A failure leaves the previous
/// snapshot untouched.
pub fn write_snapshot(config_path: &Path, snapshot: &SessionSnapshot) -> Result<()> {
    let path = snapshot_path(config_path);
    let text = serde_json::to_string_pretty(snapshot)?;
    crate::config::atomic_write(&path, text.as_bytes()).map_err(|e| Error::io(&path, e))?;
    Ok(())
}

/// Detailed outcome of loading a snapshot, so callers can surface
/// corruption/unsupported-version diagnostics instead of silently
/// starting empty.
#[derive(Debug, Clone, PartialEq)]
pub enum SnapshotLoad {
    /// Parsed snapshot (v1 documents migrate via serde defaults).
    Loaded(Box<SessionSnapshot>),
    /// No snapshot file exists.
    Absent,
    /// The file exists but is not a valid snapshot. When
    /// `preserved` is `Some`, the original bytes were moved aside
    /// to that path (never deleted); when `None`, the original file
    /// is left untouched in place.
    Corrupt { preserved: Option<PathBuf> },
    /// A well-formed document from a newer/unknown format version.
    /// The file is left in place (a later write will replace it).
    Unsupported { version: u32 },
}

/// Move a corrupt snapshot aside without overwriting a previously
/// preserved diagnostic copy. Best-effort: returns the new path on
/// success, `None` when the move failed (original stays in place).
fn preserve_corrupt(path: &Path) -> Option<PathBuf> {
    let stamp = now_secs();
    let mut candidate = path.with_file_name(format!("session.tmp.json.broken-{stamp}"));
    let mut n = 1u32;
    while candidate.exists() {
        n += 1;
        candidate = path.with_file_name(format!("session.tmp.json.broken-{stamp}-{n}"));
    }
    std::fs::rename(path, &candidate).ok()?;
    Some(candidate)
}

/// Load the snapshot with explicit version/corruption handling.
pub fn load_snapshot_detailed(config_path: &Path) -> SnapshotLoad {
    let path = snapshot_path(config_path);
    let text = match std::fs::read_to_string(&path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return SnapshotLoad::Absent,
        Err(_) => return SnapshotLoad::Corrupt { preserved: None },
    };
    let value: serde_json::Value = match serde_json::from_str(&text) {
        Ok(v) => v,
        Err(_) => {
            return SnapshotLoad::Corrupt {
                preserved: preserve_corrupt(&path),
            }
        }
    };
    let version = value.get("version").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
    if version != 1 && version != 2 {
        return SnapshotLoad::Unsupported { version };
    }
    match serde_json::from_value::<SessionSnapshot>(value) {
        Ok(snap) => SnapshotLoad::Loaded(Box::new(snap)),
        Err(_) => SnapshotLoad::Corrupt {
            preserved: preserve_corrupt(&path),
        },
    }
}

/// Load the snapshot if present and parseable (compatibility
/// wrapper; GUI restore uses [`load_snapshot_detailed`] for
/// diagnostics).
pub fn load_snapshot(config_path: &Path) -> Option<SessionSnapshot> {
    match load_snapshot_detailed(config_path) {
        SnapshotLoad::Loaded(snap) => Some(*snap),
        _ => None,
    }
}

/// Remove the snapshot (normal-exit path / empty Free List).
pub fn remove_snapshot(config_path: &Path) {
    let _ = std::fs::remove_file(snapshot_path(config_path));
}

// ---- Collection UI view state (Stage 5B.6) ----
//
// Deliberately separate from the crash snapshot above: the
// Collection is a permanent SQLite library, and its *view state*
// (active view, filter, sort, scroll, selection by stable identity)
// is ordinary UI preference state that must survive independently
// of the Free List — including when the Free List is empty or the
// snapshot is removed on normal exit. Entries/tracklists are never
// copied here; they are restored from SQLite. This file is a
// persistent preference (written on confirmed shutdown and on
// debounced UI changes), not a crash-recovery artifact.

/// Persistent Collection view state (`collection-view.json`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CollectionViewState {
    pub version: u32,
    /// Text filter over the whole collection.
    #[serde(default)]
    pub filter: String,
    /// Sort: `"bandcamp"`/`"title-asc"`/`"title-desc"`/`"artist-asc"`.
    #[serde(default)]
    pub sort: String,
    /// Vertical scroll offset in pixels.
    #[serde(default)]
    pub scroll_y: f32,
    /// Selected rows by stable identity.
    #[serde(default)]
    pub selection: Vec<CollectionSelectionKey>,
    /// Whether the Collection view was the active catalogue view.
    #[serde(default)]
    pub active_view_collection: bool,
}

impl Default for CollectionViewState {
    fn default() -> Self {
        Self {
            version: 1,
            filter: String::new(),
            sort: String::new(),
            scroll_y: 0.0,
            selection: Vec::new(),
            active_view_collection: false,
        }
    }
}

/// Path of the persistent Collection view-state file (next to config).
pub fn collection_view_path(config_path: &Path) -> PathBuf {
    config_path.with_file_name("collection-view.json")
}

/// Write Collection view state atomically (same protocol as the
/// crash snapshot: temp + fsync + rename via `atomic_write`).
pub fn write_collection_view_state(config_path: &Path, state: &CollectionViewState) -> Result<()> {
    let path = collection_view_path(config_path);
    let text = serde_json::to_string_pretty(state)?;
    crate::config::atomic_write(&path, text.as_bytes()).map_err(|e| Error::io(&path, e))?;
    Ok(())
}

/// Outcome of loading Collection view state (mirrors snapshot
/// handling: corruption is preserved aside, never silent).
#[derive(Debug, Clone, PartialEq)]
pub enum CollectionViewLoad {
    Loaded(Box<CollectionViewState>),
    Absent,
    Corrupt { preserved: Option<PathBuf> },
}

/// Load Collection view state with explicit corruption handling.
pub fn load_collection_view_state(config_path: &Path) -> CollectionViewLoad {
    let path = collection_view_path(config_path);
    let text = match std::fs::read_to_string(&path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return CollectionViewLoad::Absent,
        Err(_) => return CollectionViewLoad::Corrupt { preserved: None },
    };
    match serde_json::from_str::<CollectionViewState>(&text) {
        Ok(state) if state.version == 1 => CollectionViewLoad::Loaded(Box::new(state)),
        _ => CollectionViewLoad::Corrupt {
            preserved: preserve_aside(&path, "collection-view.json.broken"),
        },
    }
}

fn preserve_aside(path: &Path, prefix: &str) -> Option<PathBuf> {
    let stamp = now_secs();
    let mut candidate = path.with_file_name(format!("{prefix}-{stamp}"));
    let mut n = 1u32;
    while candidate.exists() {
        n += 1;
        candidate = path.with_file_name(format!("{prefix}-{stamp}-{n}"));
    }
    std::fs::rename(path, &candidate).ok()?;
    Some(candidate)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_entry() -> SessionEntry {
        SessionEntry {
            source_url: "https://x.bandcamp.com/album/y".into(),
            kind: "album".into(),
            id: 42,
            title: "Y".into(),
            artist: "X".into(),
            tracks: vec![SessionTrack {
                number: 1,
                title: "One".into(),
                duration_secs: 12.0,
                is_available: true,
                can_stream: true,
                licence_kind: crate::model::LicenceKind::Unknown,
                is_placeholder: true,
            }],
            needs_update: false,
        }
    }

    #[test]
    fn snapshot_roundtrip_via_config_dir() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = dir.path().join("config.json");
        let snap = SessionSnapshot::new(
            vec![sample_entry()],
            vec![SessionSelection {
                source_url: "https://x.bandcamp.com/album/y".into(),
                track_number: Some(1),
            }],
        );
        write_snapshot(&cfg, &snap).unwrap();
        let back = load_snapshot(&cfg).expect("snapshot loads");
        assert_eq!(back.version, 2, "new writes are v2");
        assert_eq!(back.free_list.len(), 1);
        assert_eq!(back.free_list[0].tracks[0].title, "One");
        assert!(back.free_list[0].tracks[0].is_placeholder);
        assert_eq!(back.selection[0].track_number, Some(1));
        remove_snapshot(&cfg);
        assert!(load_snapshot(&cfg).is_none());
        assert_eq!(load_snapshot_detailed(&cfg), SnapshotLoad::Absent);
    }

    #[test]
    fn v1_document_loads_with_safe_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = dir.path().join("config.json");
        let v1 = r#"{"version":1,"saved_at":123,"free_list":[{"source_url":"https://x.bandcamp.com/album/y","kind":"album","id":42,"title":"Y","artist":"X","tracks":[{"number":1,"title":"One","duration_secs":12.0,"is_available":true}],"needs_update":false}],"selection":[{"source_url":"https://x.bandcamp.com/album/y","track_number":1}],"queue_job_ids":[7]}"#;
        std::fs::write(snapshot_path(&cfg), v1).unwrap();
        match load_snapshot_detailed(&cfg) {
            SnapshotLoad::Loaded(snap) => {
                assert_eq!(snap.version, 1);
                assert_eq!(snap.free_list.len(), 1);
                assert!(
                    !snap.free_list[0].tracks[0].is_placeholder,
                    "v1 default false, not fabricated true"
                );
                assert!(snap.focused.is_empty());
                assert!(snap.collapsed_groups.is_empty());
                assert_eq!(snap.view, "");
                assert_eq!(snap.scroll_free_y, 0.0);
                assert_eq!(
                    snap.queue_job_ids,
                    vec![7],
                    "v1 fields carried over verbatim"
                );
            }
            other => panic!("v1 must load safely, got {other:?}"),
        }
    }

    #[test]
    fn corrupt_snapshot_is_preserved_aside_never_deleted() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = dir.path().join("config.json");
        std::fs::write(snapshot_path(&cfg), "not json {{{").unwrap();
        let outcome = load_snapshot_detailed(&cfg);
        let SnapshotLoad::Corrupt { preserved } = outcome else {
            panic!("expected Corrupt, got {outcome:?}");
        };
        let preserved = preserved.expect("corrupt bytes preserved aside");
        assert!(
            !snapshot_path(&cfg).exists(),
            "moved aside, not left as live snapshot"
        );
        assert_eq!(std::fs::read_to_string(&preserved).unwrap(), "not json {{{");
        assert_eq!(load_snapshot_detailed(&cfg), SnapshotLoad::Absent);
        // A second corruption preserves a second, distinct copy.
        std::fs::write(snapshot_path(&cfg), "also bad").unwrap();
        let SnapshotLoad::Corrupt { preserved: p2 } = load_snapshot_detailed(&cfg) else {
            panic!("expected second Corrupt");
        };
        let p2 = p2.expect("second copy preserved");
        assert_ne!(p2, preserved);
        assert!(std::fs::read_to_string(&preserved).unwrap() == "not json {{{");
        assert_eq!(std::fs::read_to_string(&p2).unwrap(), "also bad");
    }

    #[test]
    fn unsupported_version_is_reported_and_file_left_in_place() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = dir.path().join("config.json");
        std::fs::write(snapshot_path(&cfg), r#"{"version":99,"free_list":[]}"#).unwrap();
        assert_eq!(
            load_snapshot_detailed(&cfg),
            SnapshotLoad::Unsupported { version: 99 }
        );
        assert!(snapshot_path(&cfg).exists(), "unsupported file untouched");
        assert!(load_snapshot(&cfg).is_none());
    }

    #[test]
    fn snapshot_text_contains_no_signed_url_parameters() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = dir.path().join("config.json");
        let mut snap = SessionSnapshot::new(
            vec![sample_entry()],
            vec![SessionSelection {
                source_url: "https://x.bandcamp.com/album/y".into(),
                track_number: None,
            }],
        );
        snap.focused = vec![SessionSelection {
            source_url: "https://x.bandcamp.com/album/y".into(),
            track_number: Some(1),
        }];
        snap.collection_selection = vec![CollectionSelectionKey {
            account: "acct".into(),
            item_id: 5,
            item_type: "album".into(),
        }];
        write_snapshot(&cfg, &snap).unwrap();
        let text = std::fs::read_to_string(snapshot_path(&cfg)).unwrap();
        for needle in [
            "sig=",
            "fsig",
            "payment_id",
            "token=",
            "bcbits",
            "redownload",
        ] {
            assert!(!text.contains(needle), "snapshot must not contain {needle}");
        }
    }

    #[test]
    fn collection_view_state_roundtrip_and_corrupt_preservation() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = dir.path().join("config.json");
        assert_eq!(load_collection_view_state(&cfg), CollectionViewLoad::Absent);
        let state = CollectionViewState {
            version: 1,
            filter: "live".into(),
            sort: "title-asc".into(),
            scroll_y: 240.0,
            selection: vec![CollectionSelectionKey {
                account: "acct".into(),
                item_id: 42,
                item_type: "track".into(),
            }],
            active_view_collection: true,
        };
        write_collection_view_state(&cfg, &state).unwrap();
        match load_collection_view_state(&cfg) {
            CollectionViewLoad::Loaded(back) => assert_eq!(*back, state),
            other => panic!("expected Loaded, got {other:?}"),
        }
        // Corrupt content is preserved aside, never silently dropped.
        std::fs::write(collection_view_path(&cfg), "junk{{").unwrap();
        let CollectionViewLoad::Corrupt { preserved } = load_collection_view_state(&cfg) else {
            panic!("expected Corrupt");
        };
        let preserved = preserved.expect("corrupt view state preserved");
        assert_eq!(std::fs::read_to_string(&preserved).unwrap(), "junk{{");
        assert_eq!(load_collection_view_state(&cfg), CollectionViewLoad::Absent);
    }
}
