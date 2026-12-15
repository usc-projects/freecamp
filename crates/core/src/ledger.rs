//! Durable SQLite ledger: download jobs, metadata overrides, collection
//! membership references, and remembered confirmation choices.
//!
//! This is the persistent work database. It is deliberately independent of
//! any visible list (Free List / Collection views come and go) and of the
//! temporary crash-recovery snapshot (`session.tmp.json`): removing an entry
//! from a view never deletes ledger history, and normal exit never deletes
//! queued or partial work recorded here.
//!
//! A job is completed only after successful verification of the resulting
//! file; if the file is missing or invalid the record stays eligible for
//! retry. Deduplication keys on (source, format, destination).
//!
//! # Durability
//!
//! The database runs in WAL mode with `synchronous=FULL`: every commit is
//! fsynced before it is acknowledged, so committed job transitions survive
//! process crashes, OS crashes, and power loss (subject to the storage
//! device honouring fsync). Ledger transactions are few and small (state
//! transitions, not per-chunk progress), so FULL costs negligibly here —
//! safety wins over insignificant throughput. WAL readers never block the
//! single writer. Checkpoint policy: SQLite auto-checkpoints at 1000 WAL
//! pages (~4 MiB); the worker also checkpoints (TRUNCATE) during graceful
//! shutdown after transfers have paused and persisted their sidecars.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{params, Connection, OptionalExtension};

use crate::error::{Error, Result};

fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn db_err(e: rusqlite::Error) -> Error {
    Error::other(format!("ledger: {e}"))
}

/// Lifecycle state of a download job.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JobState {
    Queued,
    Resolving,
    Downloading,
    Paused,
    Completed,
    Failed,
    /// Temporary failure (network/429/5xx): partial data preserved, job
    /// stays eligible for retry on the next run.
    Retryable,
}

impl JobState {
    pub fn as_str(self) -> &'static str {
        match self {
            JobState::Queued => "queued",
            JobState::Resolving => "resolving",
            JobState::Downloading => "downloading",
            JobState::Paused => "paused",
            JobState::Completed => "completed",
            JobState::Failed => "failed",
            JobState::Retryable => "retryable",
        }
    }
    pub fn parse(s: &str) -> Self {
        match s {
            "resolving" => JobState::Resolving,
            "downloading" => JobState::Downloading,
            "paused" => JobState::Paused,
            "completed" => JobState::Completed,
            "failed" => JobState::Failed,
            "retryable" => JobState::Retryable,
            _ => JobState::Queued,
        }
    }
}

/// A download job record.
#[derive(Debug, Clone)]
pub struct JobRow {
    pub id: i64,
    pub kind: String,
    pub source_key: String,
    pub source_url: String,
    pub format_label: String,
    pub dest_final: PathBuf,
    pub dest_part: PathBuf,
    pub etag: Option<String>,
    pub last_modified: Option<String>,
    pub total_size: Option<u64>,
    pub received: u64,
    pub state: JobState,
    /// SHA-256 of the verified completed file, when recorded.
    pub sha256: Option<String>,
    pub attempts: u64,
    pub created_at: i64,
    pub updated_at: i64,
    pub completed_at: Option<i64>,
}

/// Seed data for creating/updating a job.
#[derive(Debug, Clone)]
pub struct JobSeed {
    pub kind: String,
    pub source_key: String,
    pub source_url: String,
    pub format_label: String,
    pub dest_final: PathBuf,
    pub dest_part: PathBuf,
    pub etag: Option<String>,
    pub last_modified: Option<String>,
    pub total_size: Option<u64>,
    pub state: JobState,
}

/// One user metadata override (field-level difference from Bandcamp source).
#[derive(Debug, Clone)]
pub struct OverrideRow {
    pub release_key: String,
    pub track_key: String,
    pub field: String,
    pub original_value: String,
    pub user_value: String,
    pub updated_at: i64,
}

/// One persisted collection membership reference (not metadata).
#[derive(Debug, Clone)]
pub struct CollectionRef {
    pub account: String,
    pub item_id: i64,
    pub item_type: String,
    pub tralbum_id: i64,
    pub canonical_url: String,
    pub sort_index: i64,
}

/// Enumeration state for a collection account.
#[derive(Debug, Clone)]
pub struct CollectionStateRow {
    /// True only when enumeration ran to completion (not interrupted).
    pub complete: bool,
    pub last_fetch_at: i64,
    pub known_total: i64,
}

/// The durable ledger database (one SQLite file, WAL mode).
pub struct Ledger {
    conn: Mutex<Connection>,
}

impl std::fmt::Debug for Ledger {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Ledger").finish_non_exhaustive()
    }
}

const SCHEMA_V1: &str = "
CREATE TABLE IF NOT EXISTS meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS download_ledger (
    id INTEGER PRIMARY KEY,
    kind TEXT NOT NULL,
    source_key TEXT NOT NULL,
    source_url TEXT NOT NULL,
    format_label TEXT NOT NULL,
    dest_final TEXT NOT NULL,
    dest_part TEXT NOT NULL,
    etag TEXT,
    last_modified TEXT,
    total_size INTEGER,
    received INTEGER NOT NULL DEFAULT 0,
    state TEXT NOT NULL DEFAULT 'queued',
    sha256 TEXT,
    attempts INTEGER NOT NULL DEFAULT 0,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    completed_at INTEGER,
    UNIQUE(source_key, format_label, dest_final)
);
CREATE TABLE IF NOT EXISTS metadata_overrides (
    release_key TEXT NOT NULL,
    track_key TEXT NOT NULL DEFAULT '',
    field TEXT NOT NULL,
    original_value TEXT NOT NULL,
    user_value TEXT NOT NULL,
    updated_at INTEGER NOT NULL,
    PRIMARY KEY(release_key, track_key, field)
);
CREATE TABLE IF NOT EXISTS collection_items (
    account TEXT NOT NULL,
    item_id INTEGER NOT NULL,
    item_type TEXT NOT NULL,
    tralbum_id INTEGER NOT NULL DEFAULT 0,
    canonical_url TEXT NOT NULL DEFAULT '',
    sort_index INTEGER NOT NULL DEFAULT 0,
    first_seen_at INTEGER NOT NULL,
    last_seen_at INTEGER NOT NULL,
    PRIMARY KEY(account, item_id, item_type)
);
CREATE TABLE IF NOT EXISTS collection_state (
    account TEXT PRIMARY KEY,
    enumeration_complete INTEGER NOT NULL DEFAULT 0,
    last_fetch_at INTEGER NOT NULL DEFAULT 0,
    known_total INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS confirm_choices (
    slug TEXT PRIMARY KEY,
    choice INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);
INSERT OR IGNORE INTO meta(key, value) VALUES ('schema_version', '1');
";

impl Ledger {
    /// Open (creating if needed) the ledger at `path` and migrate to the
    /// current schema version.
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| Error::io(parent, e))?;
        }
        let conn = Connection::open(path).map_err(db_err)?;
        let ledger = Self {
            conn: Mutex::new(conn),
        };
        ledger.migrate()?;
        Ok(ledger)
    }

    /// In-memory ledger (tests).
    pub fn open_memory() -> Result<Self> {
        let conn = Connection::open_in_memory().map_err(db_err)?;
        let ledger = Self {
            conn: Mutex::new(conn),
        };
        ledger.migrate()?;
        Ok(ledger)
    }

    fn migrate(&self) -> Result<()> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| Error::other("ledger lock poisoned"))?;
        conn.pragma_update(None, "journal_mode", "WAL")
            .map_err(db_err)?;
        // FULL: every commit fsynced (see module durability notes).
        conn.pragma_update(None, "synchronous", "FULL")
            .map_err(db_err)?;
        conn.pragma_update(None, "wal_autocheckpoint", 1000i64)
            .map_err(db_err)?;
        conn.pragma_update(None, "busy_timeout", 5000i64)
            .map_err(db_err)?;
        conn.execute_batch(SCHEMA_V1).map_err(db_err)?;
        // Fold any pre-existing WAL into the main database on open.
        let _ = conn.pragma_update(None, "wal_checkpoint", "PASSIVE");
        drop(conn);
        // Startup recovery: jobs left in Resolving/Downloading belong to a
        // previous owner that did not shut down gracefully (graceful
        // shutdown pauses transfers and marks them Paused). Recover them
        // to Paused so they are actionable; valid .part files/sidecars are
        // untouched and revalidated by the engine on resume.
        let recovered = self.recover_incomplete_jobs()?;
        let _ = recovered;
        Ok(())
    }

    /// Mark jobs stuck in Resolving/Downloading (previous process ended
    /// without the graceful-shutdown protocol) as Paused. Returns how
    /// many jobs were recovered. Completed/paused/failed/retryable rows
    /// and all partial files are left untouched.
    pub fn recover_incomplete_jobs(&self) -> Result<usize> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| Error::other("ledger lock poisoned"))?;
        let n = conn
            .execute(
                "UPDATE download_ledger SET state='paused', updated_at=?1
                 WHERE state IN ('resolving', 'downloading')",
                rusqlite::params![now_secs()],
            )
            .map_err(db_err)?;
        Ok(n)
    }

    /// Checkpoint the WAL into the main database file (TRUNCATE mode).
    /// Called on graceful shutdown after all transfers have stopped.
    /// Returns the checkpoint busy flag (true = could not checkpoint fully).
    pub fn checkpoint(&self) -> Result<bool> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| Error::other("ledger lock poisoned"))?;
        let busy: i64 = conn
            .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |r| r.get(0))
            .map_err(db_err)?;
        Ok(busy != 0)
    }

    /// Insert or update a job keyed by (source_key, format_label, dest_final).
    /// Returns the row id.
    pub fn upsert_job(&self, seed: &JobSeed) -> Result<i64> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| Error::other("ledger lock poisoned"))?;
        let now = now_secs();
        conn.execute(
            "INSERT INTO download_ledger
             (kind, source_key, source_url, format_label, dest_final, dest_part,
              etag, last_modified, total_size, state, attempts, created_at, updated_at)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,1,?11,?11)
             ON CONFLICT(source_key, format_label, dest_final) DO UPDATE SET
               kind=excluded.kind, source_url=excluded.source_url,
               dest_part=excluded.dest_part,
               etag=COALESCE(excluded.etag, download_ledger.etag),
               last_modified=COALESCE(excluded.last_modified, download_ledger.last_modified),
               total_size=COALESCE(excluded.total_size, download_ledger.total_size),
               state=excluded.state,
               attempts=download_ledger.attempts+1,
               updated_at=excluded.updated_at",
            params![
                seed.kind,
                seed.source_key,
                seed.source_url,
                seed.format_label,
                seed.dest_final.display().to_string(),
                seed.dest_part.display().to_string(),
                seed.etag,
                seed.last_modified,
                seed.total_size.map(|v| v as i64),
                seed.state.as_str(),
                now,
            ],
        )
        .map_err(db_err)?;
        let id: i64 = conn
            .query_row(
                "SELECT id FROM download_ledger WHERE source_key=?1 AND format_label=?2 AND dest_final=?3",
                params![
                    seed.source_key,
                    seed.format_label,
                    seed.dest_final.display().to_string()
                ],
                |r| r.get(0),
            )
            .map_err(db_err)?;
        Ok(id)
    }

    fn row_from(stmt_row: &rusqlite::Row<'_>) -> rusqlite::Result<JobRow> {
        Ok(JobRow {
            id: stmt_row.get("id")?,
            kind: stmt_row.get("kind")?,
            source_key: stmt_row.get("source_key")?,
            source_url: stmt_row.get("source_url")?,
            format_label: stmt_row.get("format_label")?,
            dest_final: PathBuf::from(stmt_row.get::<_, String>("dest_final")?),
            dest_part: PathBuf::from(stmt_row.get::<_, String>("dest_part")?),
            etag: stmt_row.get("etag")?,
            last_modified: stmt_row.get("last_modified")?,
            total_size: stmt_row
                .get::<_, Option<i64>>("total_size")?
                .map(|v| v as u64),
            received: stmt_row.get::<_, i64>("received")? as u64,
            state: JobState::parse(&stmt_row.get::<_, String>("state")?),
            sha256: stmt_row.get("sha256")?,
            attempts: stmt_row.get::<_, i64>("attempts")? as u64,
            created_at: stmt_row.get("created_at")?,
            updated_at: stmt_row.get("updated_at")?,
            completed_at: stmt_row.get("completed_at")?,
        })
    }

    /// Find a job by its deduplication key.
    pub fn find_job(
        &self,
        source_key: &str,
        format_label: &str,
        dest_final: &Path,
    ) -> Result<Option<JobRow>> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| Error::other("ledger lock poisoned"))?;
        let row = conn
            .query_row(
                "SELECT * FROM download_ledger WHERE source_key=?1 AND format_label=?2 AND dest_final=?3",
                params![source_key, format_label, dest_final.display().to_string()],
                Self::row_from,
            )
            .optional()
            .map_err(db_err)?;
        Ok(row)
    }

    /// A job counts as completed only when its record says completed **and**
    /// the caller verified the resulting file (existence + content hash
    /// match). Missing or invalid files stay eligible for retry.
    pub fn is_completed_verified(
        &self,
        source_key: &str,
        format_label: &str,
        dest_final: &Path,
        verified_sha256: Option<&str>,
        file_exists: bool,
    ) -> Result<bool> {
        let Some(row) = self.find_job(source_key, format_label, dest_final)? else {
            return Ok(false);
        };
        if row.state != JobState::Completed || !file_exists {
            return Ok(false);
        }
        match (&row.sha256, verified_sha256) {
            (Some(recorded), Some(actual)) => Ok(recorded == actual),
            (Some(_), None) => Ok(false),
            (None, _) => Ok(true),
        }
    }

    /// Any completed record for (source, format), regardless of destination.
    pub fn find_completed_by_source(
        &self,
        source_key: &str,
        format_label: &str,
    ) -> Result<Vec<JobRow>> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| Error::other("ledger lock poisoned"))?;
        let mut stmt = conn
            .prepare(
                "SELECT * FROM download_ledger WHERE source_key=?1 AND format_label=?2 AND state='completed'",
            )
            .map_err(db_err)?;
        let rows = stmt
            .query_map(params![source_key, format_label], Self::row_from)
            .map_err(db_err)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r.map_err(db_err)?);
        }
        Ok(out)
    }

    /// All completed jobs for one source key (any format/destination).
    pub fn find_completed_for_source(&self, source_key: &str) -> Result<Vec<JobRow>> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| Error::other("ledger lock poisoned"))?;
        let mut stmt = conn
            .prepare(
                "SELECT * FROM download_ledger WHERE source_key=?1 AND state='completed' ORDER BY updated_at DESC",
            )
            .map_err(db_err)?;
        let rows = stmt
            .query_map(params![source_key], Self::row_from)
            .map_err(db_err)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r.map_err(db_err)?);
        }
        Ok(out)
    }

    /// All completed jobs (used for startup replacement-recovery sweep).
    pub fn completed_jobs(&self) -> Result<Vec<JobRow>> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| Error::other("ledger lock poisoned"))?;
        let mut stmt = conn
            .prepare("SELECT * FROM download_ledger WHERE state='completed' ORDER BY updated_at")
            .map_err(db_err)?;
        let rows = stmt.query_map([], Self::row_from).map_err(db_err)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r.map_err(db_err)?);
        }
        Ok(out)
    }

    pub fn set_state(&self, id: i64, state: JobState) -> Result<()> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| Error::other("ledger lock poisoned"))?;
        conn.execute(
            "UPDATE download_ledger SET state=?1, updated_at=?2 WHERE id=?3",
            params![state.as_str(), now_secs(), id],
        )
        .map_err(db_err)?;
        Ok(())
    }

    pub fn set_progress(
        &self,
        id: i64,
        received: u64,
        total: Option<u64>,
        etag: Option<&str>,
        last_modified: Option<&str>,
    ) -> Result<()> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| Error::other("ledger lock poisoned"))?;
        conn.execute(
            "UPDATE download_ledger SET received=?1,
               total_size=COALESCE(?2, total_size),
               etag=COALESCE(?3, etag),
               last_modified=COALESCE(?4, last_modified),
               updated_at=?5 WHERE id=?6",
            params![
                received as i64,
                total.map(|v| v as i64),
                etag,
                last_modified,
                now_secs(),
                id
            ],
        )
        .map_err(db_err)?;
        Ok(())
    }

    /// Mark a job completed after content verification (hash recorded).
    /// Update the recorded size of a completed job after an
    /// existing-file tag rewrite (Stage 4C), so the file keeps
    /// resolving reliably for later metadata edits.
    pub fn set_total_size(&self, id: i64, total: u64) -> Result<()> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| Error::other("ledger lock poisoned"))?;
        conn.execute(
            "UPDATE download_ledger SET total_size=?1, updated_at=?2 WHERE id=?3",
            params![total as i64, now_secs(), id],
        )
        .map_err(db_err)?;
        Ok(())
    }

    pub fn mark_completed(&self, id: i64, sha256: Option<&str>, total: Option<u64>) -> Result<()> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| Error::other("ledger lock poisoned"))?;
        conn.execute(
            "UPDATE download_ledger SET state='completed', sha256=?1,
               total_size=COALESCE(?2, total_size), completed_at=?3, updated_at=?3
             WHERE id=?4",
            params![sha256, total.map(|v| v as i64), now_secs(), id],
        )
        .map_err(db_err)?;
        Ok(())
    }

    pub fn unfinished_jobs(&self) -> Result<Vec<JobRow>> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| Error::other("ledger lock poisoned"))?;
        let mut stmt = conn
            .prepare(
                "SELECT * FROM download_ledger WHERE state != 'completed' ORDER BY created_at, id",
            )
            .map_err(db_err)?;
        let rows = stmt.query_map([], Self::row_from).map_err(db_err)?;
        #[allow(clippy::redundant_clone)]
        let mut out = Vec::new();
        for r in rows {
            out.push(r.map_err(db_err)?);
        }
        Ok(out)
    }

    // ---- metadata overrides ----

    pub fn set_override(
        &self,
        release_key: &str,
        track_key: &str,
        field: &str,
        original_value: &str,
        user_value: &str,
    ) -> Result<()> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| Error::other("ledger lock poisoned"))?;
        conn.execute(
            "INSERT INTO metadata_overrides(release_key, track_key, field, original_value, user_value, updated_at)
             VALUES (?1,?2,?3,?4,?5,?6)
             ON CONFLICT(release_key, track_key, field) DO UPDATE SET
               original_value=excluded.original_value, user_value=excluded.user_value,
               updated_at=excluded.updated_at",
            params![release_key, track_key, field, original_value, user_value, now_secs()],
        )
        .map_err(db_err)?;
        Ok(())
    }

    pub fn get_override(
        &self,
        release_key: &str,
        track_key: &str,
        field: &str,
    ) -> Result<Option<String>> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| Error::other("ledger lock poisoned"))?;
        let v = conn
            .query_row(
                "SELECT user_value FROM metadata_overrides WHERE release_key=?1 AND track_key=?2 AND field=?3",
                params![release_key, track_key, field],
                |r| r.get::<_, String>(0),
            )
            .optional()
            .map_err(db_err)?;
        Ok(v)
    }

    /// Full override record including the recorded original value
    /// (used for conflict detection in Stage 4C).
    pub fn get_override_record(
        &self,
        release_key: &str,
        track_key: &str,
        field: &str,
    ) -> Result<Option<OverrideRow>> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| Error::other("ledger lock poisoned"))?;
        let row = conn
            .query_row(
                "SELECT release_key, track_key, field, original_value, user_value, updated_at
                 FROM metadata_overrides WHERE release_key=?1 AND track_key=?2 AND field=?3",
                params![release_key, track_key, field],
                |r| {
                    Ok(OverrideRow {
                        release_key: r.get(0)?,
                        track_key: r.get(1)?,
                        field: r.get(2)?,
                        original_value: r.get(3)?,
                        user_value: r.get(4)?,
                        updated_at: r.get(5)?,
                    })
                },
            )
            .optional()
            .map_err(db_err)?;
        Ok(row)
    }

    pub fn delete_override(&self, release_key: &str, track_key: &str, field: &str) -> Result<()> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| Error::other("ledger lock poisoned"))?;
        conn.execute(
            "DELETE FROM metadata_overrides WHERE release_key=?1 AND track_key=?2 AND field=?3",
            params![release_key, track_key, field],
        )
        .map_err(db_err)?;
        Ok(())
    }

    pub fn overrides_for_release(&self, release_key: &str) -> Result<Vec<OverrideRow>> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| Error::other("ledger lock poisoned"))?;
        let mut stmt = conn
            .prepare(
                "SELECT release_key, track_key, field, original_value, user_value, updated_at
                 FROM metadata_overrides WHERE release_key=?1 ORDER BY track_key, field",
            )
            .map_err(db_err)?;
        let rows = stmt
            .query_map(params![release_key], |r| {
                Ok(OverrideRow {
                    release_key: r.get(0)?,
                    track_key: r.get(1)?,
                    field: r.get(2)?,
                    original_value: r.get(3)?,
                    user_value: r.get(4)?,
                    updated_at: r.get(5)?,
                })
            })
            .map_err(db_err)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r.map_err(db_err)?);
        }
        Ok(out)
    }

    // ---- collection membership ----

    pub fn upsert_collection_items(&self, items: &[CollectionRef]) -> Result<()> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| Error::other("ledger lock poisoned"))?;
        let now = now_secs();
        for it in items {
            conn.execute(
                "INSERT INTO collection_items(account, item_id, item_type, tralbum_id, canonical_url, sort_index, first_seen_at, last_seen_at)
                 VALUES (?1,?2,?3,?4,?5,?6,?7,?7)
                 ON CONFLICT(account, item_id, item_type) DO UPDATE SET
                   tralbum_id=excluded.tralbum_id, canonical_url=excluded.canonical_url,
                   sort_index=excluded.sort_index, last_seen_at=excluded.last_seen_at",
                params![
                    it.account, it.item_id, it.item_type, it.tralbum_id,
                    it.canonical_url, it.sort_index, now
                ],
            )
            .map_err(db_err)?;
        }
        Ok(())
    }

    pub fn collection_items(&self, account: &str) -> Result<Vec<CollectionRef>> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| Error::other("ledger lock poisoned"))?;
        let mut stmt = conn
            .prepare(
                "SELECT account, item_id, item_type, tralbum_id, canonical_url, sort_index
                 FROM collection_items WHERE account=?1 ORDER BY sort_index, item_id",
            )
            .map_err(db_err)?;
        let rows = stmt
            .query_map(params![account], |r| {
                Ok(CollectionRef {
                    account: r.get(0)?,
                    item_id: r.get(1)?,
                    item_type: r.get(2)?,
                    tralbum_id: r.get(3)?,
                    canonical_url: r.get(4)?,
                    sort_index: r.get(5)?,
                })
            })
            .map_err(db_err)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r.map_err(db_err)?);
        }
        Ok(out)
    }

    pub fn set_collection_state(
        &self,
        account: &str,
        complete: bool,
        known_total: i64,
    ) -> Result<()> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| Error::other("ledger lock poisoned"))?;
        conn.execute(
            "INSERT INTO collection_state(account, enumeration_complete, last_fetch_at, known_total)
             VALUES (?1,?2,?3,?4)
             ON CONFLICT(account) DO UPDATE SET
               enumeration_complete=excluded.enumeration_complete,
               last_fetch_at=excluded.last_fetch_at, known_total=excluded.known_total",
            params![account, complete as i64, now_secs(), known_total],
        )
        .map_err(db_err)?;
        Ok(())
    }

    pub fn collection_state(&self, account: &str) -> Result<Option<CollectionStateRow>> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| Error::other("ledger lock poisoned"))?;
        let row = conn
            .query_row(
                "SELECT enumeration_complete, last_fetch_at, known_total FROM collection_state WHERE account=?1",
                params![account],
                |r| {
                    Ok(CollectionStateRow {
                        complete: r.get::<_, i64>(0)? != 0,
                        last_fetch_at: r.get(1)?,
                        known_total: r.get(2)?,
                    })
                },
            )
            .optional()
            .map_err(db_err)?;
        Ok(row)
    }

    // ---- remembered confirmations ----

    pub fn set_confirm(&self, slug: &str, choice: bool) -> Result<()> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| Error::other("ledger lock poisoned"))?;
        conn.execute(
            "INSERT INTO confirm_choices(slug, choice, updated_at) VALUES (?1,?2,?3)
             ON CONFLICT(slug) DO UPDATE SET choice=excluded.choice, updated_at=excluded.updated_at",
            params![slug, choice as i64, now_secs()],
        )
        .map_err(db_err)?;
        Ok(())
    }

    pub fn get_confirm(&self, slug: &str) -> Result<Option<bool>> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| Error::other("ledger lock poisoned"))?;
        let v = conn
            .query_row(
                "SELECT choice FROM confirm_choices WHERE slug=?1",
                params![slug],
                |r| r.get::<_, i64>(0),
            )
            .optional()
            .map_err(db_err)?;
        Ok(v.map(|c| c != 0))
    }

    pub fn clear_confirm(&self, slug: &str) -> Result<()> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| Error::other("ledger lock poisoned"))?;
        conn.execute("DELETE FROM confirm_choices WHERE slug=?1", params![slug])
            .map_err(db_err)?;
        Ok(())
    }

    pub fn all_confirms(&self) -> Result<Vec<(String, bool)>> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| Error::other("ledger lock poisoned"))?;
        let mut stmt = conn
            .prepare("SELECT slug, choice FROM confirm_choices ORDER BY slug")
            .map_err(db_err)?;
        let rows = stmt
            .query_map([], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)? != 0))
            })
            .map_err(db_err)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r.map_err(db_err)?);
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seed(dest: &str, state: JobState) -> JobSeed {
        JobSeed {
            kind: "track".into(),
            source_key: "https://x.bandcamp.com/track/a".into(),
            source_url: "https://x.bandcamp.com/track/a".into(),
            format_label: "FLAC".into(),
            dest_final: PathBuf::from(dest),
            dest_part: PathBuf::from(format!("{dest}.part")),
            etag: None,
            last_modified: None,
            total_size: Some(10),
            state,
        }
    }

    #[test]
    fn synchronous_is_full_for_durability() {
        let l = Ledger::open_memory().unwrap();
        let conn = l.conn.lock().unwrap();
        let mode: i64 = conn
            .query_row("PRAGMA synchronous", [], |r| r.get(0))
            .unwrap();
        assert_eq!(mode, 2, "synchronous=FULL expected");
        drop(conn);
        let _ = l.checkpoint().unwrap();
    }

    #[test]
    fn stale_inflight_jobs_recover_to_paused_on_open() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("freecamp.db");
        // A valid partial that must survive recovery untouched.
        let part = dir.path().join("song.flac.part");
        std::fs::write(&part, b"partial-bytes").unwrap();
        let keep = part.clone();
        {
            let l = Ledger::open(&db).unwrap();
            let mk = |dest: &str, state: JobState| {
                let seed = JobSeed {
                    kind: "track".into(),
                    source_key: format!("https://x.bandcamp.com/track/{dest}"),
                    source_url: "https://x.bandcamp.com/track/x".into(),
                    format_label: "MP3-128".into(),
                    dest_final: PathBuf::from(dest),
                    dest_part: part_path_for(dest),
                    etag: None,
                    last_modified: None,
                    total_size: Some(10),
                    state,
                };
                l.upsert_job(&seed).unwrap()
            };
            fn part_path_for(dest: &str) -> PathBuf {
                PathBuf::from(format!("{dest}.part"))
            }
            let d1 = mk("/tmp/dl1.flac", JobState::Downloading);
            let d2 = mk("/tmp/dl2.flac", JobState::Resolving);
            let c = mk("/tmp/done.flac", JobState::Queued);
            l.mark_completed(c, Some("hash"), Some(10)).unwrap();
            l.set_state(d1, JobState::Downloading).unwrap();
            l.set_state(d2, JobState::Resolving).unwrap();
            // Simulate unclean termination: drop without pausing.
        }
        // Reopen (next process): stale in-flight jobs recover to Paused.
        let l = Ledger::open(&db).unwrap();
        for (dest, expect) in [
            ("/tmp/dl1.flac", JobState::Paused),
            ("/tmp/dl2.flac", JobState::Paused),
            ("/tmp/done.flac", JobState::Completed),
        ] {
            let row = l
                .find_job(
                    &format!("https://x.bandcamp.com/track/{dest}"),
                    "MP3-128",
                    Path::new(dest),
                )
                .unwrap()
                .expect("row exists");
            assert_eq!(row.state, expect, "{dest}");
        }
        // Partial data preserved byte-for-byte.
        assert_eq!(std::fs::read(&keep).unwrap(), b"partial-bytes");
        // Recovery is idempotent.
        assert_eq!(l.recover_incomplete_jobs().unwrap(), 0);
    }

    #[test]
    fn second_session_cannot_recover_live_jobs_behind_profile_lock() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("freecamp.db");
        // Process A: holds the profile lock, opens the ledger, starts a job.
        let lock_a = crate::config::ProfileLock::acquire(dir.path()).expect("lock A");
        let ledger_a = Ledger::open(&db).unwrap();
        let id = ledger_a
            .upsert_job(&JobSeed {
                kind: "track".into(),
                source_key: "https://x.bandcamp.com/track/live".into(),
                source_url: "https://x.bandcamp.com/track/live".into(),
                format_label: "MP3-128".into(),
                dest_final: PathBuf::from("/tmp/live.flac"),
                dest_part: PathBuf::from("/tmp/live.flac.part"),
                etag: None,
                last_modified: None,
                total_size: Some(10),
                state: JobState::Downloading,
            })
            .unwrap();
        ledger_a.set_state(id, JobState::Downloading).unwrap();
        // Process B (same machine/profile): lock acquisition must fail, so
        // it can never open the ledger and run startup recovery.
        assert!(
            matches!(
                crate::config::ProfileLock::acquire(dir.path()),
                Err(crate::config::ProfileLockError::Held(_))
            ),
            "second session is locked out"
        );
        // A's live job is untouched.
        let row = ledger_a
            .find_job(
                "https://x.bandcamp.com/track/live",
                "MP3-128",
                Path::new("/tmp/live.flac"),
            )
            .unwrap()
            .expect("row exists");
        assert_eq!(row.state, JobState::Downloading);
        drop(ledger_a);
        drop(lock_a);
        // After A exits cleanly, B acquires and recovery applies.
        let _lock_b = crate::config::ProfileLock::acquire(dir.path()).expect("lock B");
        let ledger_b = Ledger::open(&db).unwrap();
        let row = ledger_b
            .find_job(
                "https://x.bandcamp.com/track/live",
                "MP3-128",
                Path::new("/tmp/live.flac"),
            )
            .unwrap()
            .expect("row exists");
        assert_eq!(row.state, JobState::Paused);
    }

    #[test]
    fn dedup_key_collapses_same_source_format_dest() {
        let l = Ledger::open_memory().unwrap();
        let a = l
            .upsert_job(&seed("/tmp/a.flac", JobState::Queued))
            .unwrap();
        let b = l
            .upsert_job(&seed("/tmp/a.flac", JobState::Downloading))
            .unwrap();
        assert_eq!(a, b);
        let row = l
            .find_job(
                "https://x.bandcamp.com/track/a",
                "FLAC",
                Path::new("/tmp/a.flac"),
            )
            .unwrap()
            .expect("row exists");
        assert_eq!(row.state, JobState::Downloading);
        assert_eq!(row.attempts, 2);
    }

    #[test]
    fn completion_requires_verified_existing_file() {
        let l = Ledger::open_memory().unwrap();
        let id = l
            .upsert_job(&seed("/tmp/b.flac", JobState::Downloading))
            .unwrap();
        l.mark_completed(id, Some("abc123"), Some(10)).unwrap();
        // Missing file -> not completed (retry eligible).
        assert!(!l
            .is_completed_verified(
                "https://x.bandcamp.com/track/a",
                "FLAC",
                Path::new("/tmp/b.flac"),
                Some("abc123"),
                false,
            )
            .unwrap());
        // Hash mismatch -> not completed.
        assert!(!l
            .is_completed_verified(
                "https://x.bandcamp.com/track/a",
                "FLAC",
                Path::new("/tmp/b.flac"),
                Some("different"),
                true,
            )
            .unwrap());
        // Verified -> completed.
        assert!(l
            .is_completed_verified(
                "https://x.bandcamp.com/track/a",
                "FLAC",
                Path::new("/tmp/b.flac"),
                Some("abc123"),
                true,
            )
            .unwrap());
    }

    #[test]
    fn overrides_roundtrip_and_delete() {
        let l = Ledger::open_memory().unwrap();
        l.set_override("rel", "#1", "title", "Orig", "Mine")
            .unwrap();
        assert_eq!(
            l.get_override("rel", "#1", "title").unwrap(),
            Some("Mine".to_string())
        );
        assert_eq!(l.overrides_for_release("rel").unwrap().len(), 1);
        l.delete_override("rel", "#1", "title").unwrap();
        assert_eq!(l.get_override("rel", "#1", "title").unwrap(), None);
    }

    #[test]
    fn confirms_roundtrip() {
        let l = Ledger::open_memory().unwrap();
        assert_eq!(l.get_confirm("remove-album").unwrap(), None);
        l.set_confirm("remove-album", true).unwrap();
        assert_eq!(l.get_confirm("remove-album").unwrap(), Some(true));
        l.clear_confirm("remove-album").unwrap();
        assert_eq!(l.get_confirm("remove-album").unwrap(), None);
    }

    #[test]
    fn collection_refs_roundtrip() {
        let l = Ledger::open_memory().unwrap();
        l.upsert_collection_items(&[CollectionRef {
            account: "default".into(),
            item_id: 7,
            item_type: "album".into(),
            tralbum_id: 7,
            canonical_url: "https://x.bandcamp.com/album/y".into(),
            sort_index: 0,
        }])
        .unwrap();
        l.set_collection_state("default", false, 1).unwrap();
        let st = l.collection_state("default").unwrap().expect("state");
        assert!(!st.complete);
        let items = l.collection_items("default").unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].item_id, 7);
    }
}
