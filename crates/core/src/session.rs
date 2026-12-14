//! Temporary crash-recovery snapshot (`session.tmp.json`).
//!
//! This file is **not** a metadata cache and **not** the download ledger
//! (see [`crate::ledger`]). It exists only so that an abnormal termination
//! can restore the previous session's representation — Free List source
//! URLs/identifiers, minimal last-known display rows, selection, and queue
//! references — without depending on a successful Bandcamp refetch.
//! Entries restored from it are marked as requiring update; a later Fetch
//! replaces them with fresh page data. On normal exit the file is deleted.
//! Durable work (jobs, partials, overrides, collection membership) lives in
//! the ledger and sidecars and survives independently of this snapshot.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};

/// One track in the session representation.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionTrack {
    pub number: u32,
    pub title: String,
    pub duration_secs: f64,
    pub is_available: bool,
    #[serde(default)]
    pub can_stream: bool,
    #[serde(default)]
    pub licence_kind: crate::model::LicenceKind,
}

/// One release (album or standalone track) in the session representation.
#[derive(Debug, Clone, Serialize, Deserialize)]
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
    /// Restored entries have not been refreshed yet.
    pub needs_update: bool,
}

/// A selection reference restorable without fresh page data.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionSelection {
    pub source_url: String,
    /// Track number, or `None` for the whole release.
    pub track_number: Option<u32>,
}

/// The crash-recovery snapshot document.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionSnapshot {
    pub version: u32,
    pub saved_at: i64,
    pub free_list: Vec<SessionEntry>,
    pub selection: Vec<SessionSelection>,
    /// Ledger job ids in queue order (durable details live in the ledger).
    pub queue_job_ids: Vec<i64>,
}

impl SessionSnapshot {
    pub fn new(free_list: Vec<SessionEntry>, selection: Vec<SessionSelection>) -> Self {
        Self {
            version: 1,
            saved_at: now_secs(),
            free_list,
            selection,
            queue_job_ids: Vec::new(),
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

/// Write the snapshot atomically (debounced by the caller).
pub fn write_snapshot(config_path: &Path, snapshot: &SessionSnapshot) -> Result<()> {
    let path = snapshot_path(config_path);
    let text = serde_json::to_string_pretty(snapshot)?;
    crate::config::atomic_write(&path, text.as_bytes()).map_err(|e| Error::io(&path, e))?;
    Ok(())
}

/// Load the snapshot if present and parseable.
pub fn load_snapshot(config_path: &Path) -> Option<SessionSnapshot> {
    let path = snapshot_path(config_path);
    let text = std::fs::read_to_string(&path).ok()?;
    let snap: SessionSnapshot = serde_json::from_str(&text).ok()?;
    if snap.version != 1 {
        return None;
    }
    Some(snap)
}

/// Remove the snapshot (normal-exit path).
pub fn remove_snapshot(config_path: &Path) {
    let _ = std::fs::remove_file(snapshot_path(config_path));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshot_roundtrip_via_config_dir() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = dir.path().join("config.json");
        let snap = SessionSnapshot::new(
            vec![SessionEntry {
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
                }],
                needs_update: false,
            }],
            vec![SessionSelection {
                source_url: "https://x.bandcamp.com/album/y".into(),
                track_number: Some(1),
            }],
        );
        write_snapshot(&cfg, &snap).unwrap();
        let back = load_snapshot(&cfg).expect("snapshot loads");
        assert_eq!(back.free_list.len(), 1);
        assert_eq!(back.free_list[0].tracks[0].title, "One");
        assert_eq!(back.selection[0].track_number, Some(1));
        remove_snapshot(&cfg);
        assert!(load_snapshot(&cfg).is_none());
    }
}
