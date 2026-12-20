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
/// Signed download URLs are never stored here (see `download_exposed`).
#[derive(Debug, Clone, Default)]
pub struct CollectionRef {
    pub account: String,
    pub item_id: i64,
    pub item_type: String,
    pub tralbum_id: i64,
    pub canonical_url: String,
    pub sort_index: i64,
    /// Display title as last seen on Bandcamp ('' = never recorded).
    pub title: String,
    /// Artist/band name as exposed by the source ('' = never recorded).
    pub artist: String,
    /// The owner download link was exposed at last sighting. The signed
    /// URL itself is transient runtime data and is never persisted.
    pub download_exposed: bool,
    /// Fetch epoch at which the item was last seen (ordering key:
    /// last_seen_epoch DESC, then sort_index).
    pub last_seen_epoch: i64,
}

/// One stable tracklist entry of a collection item (Stage 5B.4
/// persistent tracklist). Contains NO URLs: stream/redownload links
/// from API responses are discarded at parse time and never stored.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CollectionTrackRef {
    pub track_id: i64,
    /// Track number within the release (0 = not exposed).
    pub track_number: i64,
    pub title: String,
    pub artist: String,
    /// Duration in seconds (0.0 = not exposed).
    pub duration_secs: f64,
    /// Available format keys joined with ',' (e.g. "mp3-128,mp3-flac").
    pub formats: String,
    /// Position within the item's tracklist.
    pub sort_index: i64,
}

/// Enumeration state for a collection account.
#[derive(Debug, Clone)]
pub struct CollectionStateRow {
    /// True only when enumeration ran to completion (not interrupted).
    pub complete: bool,
    pub last_fetch_at: i64,
    pub known_total: i64,
    /// Monotonic fetch counter; incremented by every begin.
    pub fetch_epoch: i64,
    /// When the current/last fetch began (0 = never begun).
    pub fetch_started_at: i64,
}

/// The durable ledger database (one SQLite file, WAL mode).
pub struct Ledger {
    conn: Mutex<Connection>,
    /// Database file path (`None` for in-memory test ledgers); used to
    /// place the one-time pre-migration backup beside the database.
    path: Option<PathBuf>,
}

impl std::fmt::Debug for Ledger {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Ledger").finish_non_exhaustive()
    }
}

/// Highest ledger schema version this binary can open. Migrations
/// write exactly this version (v1 -> v2 -> v3); anything higher is a
/// database created by a newer binary and must be rejected untouched.
const SUPPORTED_SCHEMA_VERSION: i64 = 3;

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

/// Legacy per-version backup path (`<db>.pre-<label>.bak`, e.g.
/// `pre-v2`, `pre-v3`) from before the phase-2 recovery lifecycle.
/// Kept only so leftovers from older versions can be removed after a
/// verified migration.
fn pre_backup_path(db_path: &Path, label: &str) -> PathBuf {
    PathBuf::from(format!("{}.pre-{label}.bak", db_path.display()))
}

/// Path of the single pre-migration recovery copy for a database:
/// `<db_dir>/recovery/<db_file_name>.pre-migration.bak`. At most one
/// copy exists, only for the duration of a real schema migration; it
/// is removed after the migrated database verifies.
fn recovery_backup_path(db_path: &Path) -> PathBuf {
    let dir = db_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let name = db_path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "freecamp.db".to_string());
    dir.join("recovery")
        .join(format!("{name}.pre-migration.bak"))
}

/// Remove a SQLite database file together with its `-wal`/`-shm`
/// sidecars (best effort). Callers must not hold open connections to
/// the file (the profile lock / closed backup connection guarantee).
fn remove_sqlite_artifacts(path: &Path) {
    let _ = std::fs::remove_file(path);
    for suffix in ["-wal", "-shm"] {
        let side = PathBuf::from(format!("{}{suffix}", path.display()));
        let _ = std::fs::remove_file(side);
    }
}

/// Remove stale `<name>.partial-*` backup artifacts (and sidecars)
/// left by an interrupted backup, in the database directory and the
/// recovery directory. Runs at open under the exclusive profile lock,
/// so no live backup can own these files.
fn cleanup_stale_partials(db_path: &Path) {
    let base = db_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."))
        .to_path_buf();
    for dir in [base.clone(), base.join("recovery")] {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            if entry.file_name().to_string_lossy().contains(".partial-") {
                remove_sqlite_artifacts(&entry.path());
            }
        }
    }
}

/// Verify a backup file can be opened read-only, passes integrity_check,
/// and actually contains tables.
fn verify_backup(path: &Path) -> Result<()> {
    let conn = Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(db_err)?;
    let status: String = conn
        .query_row("PRAGMA integrity_check", [], |r| r.get(0))
        .map_err(db_err)?;
    if status != "ok" {
        return Err(Error::other(format!(
            "backup integrity_check failed for {}: {status}",
            path.display()
        )));
    }
    let tables: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type='table'",
            [],
            |r| r.get(0),
        )
        .map_err(db_err)?;
    if tables == 0 {
        return Err(Error::other(format!(
            "backup {} contains no tables",
            path.display()
        )));
    }
    Ok(())
}

/// Create the single pre-migration recovery copy of `db_path`
/// (created only once per migration run; an existing copy is
/// verified, never overwritten) using the SQLite Online Backup API,
/// which produces a consistent snapshot even with uncheckpointed WAL
/// content. The copy lives under `recovery/` beside the database and
/// is removed by [`remove_recovery_after_verified`] once the migrated
/// database verifies. The caller must hold the profile lock
/// (migration runs under it). Returns Err — aborting the migration —
/// when no consistent backup can be established; partial artifacts
/// are cleaned up on every failure path.
fn backup_before_migration(conn: &Connection, db_path: &Path) -> Result<()> {
    let backup_path = recovery_backup_path(db_path);
    if backup_path.exists() {
        verify_backup(&backup_path)?;
        return Ok(());
    }
    if let Some(parent) = backup_path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| Error::io(parent, e))?;
    }
    // Back up to a partial sibling, verify, then rename into place so a
    // crash mid-backup never leaves a truncated recovery copy that a
    // later run would mistake for the real one. The partial name is
    // unique per process/thread so concurrent first-opens (e.g.
    // parallel tests sharing one database file) cannot corrupt each
    // other's in-flight backup.
    static PARTIAL_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let seq = PARTIAL_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let partial = PathBuf::from(format!(
        "{}.partial-{}-{seq}",
        backup_path.display(),
        std::process::id()
    ));
    remove_sqlite_artifacts(&partial);
    let result = (|| -> Result<()> {
        {
            let mut dest = Connection::open(&partial).map_err(db_err)?;
            let backup = rusqlite::backup::Backup::new(conn, &mut dest).map_err(db_err)?;
            backup
                .run_to_completion(100, std::time::Duration::from_millis(1), None)
                .map_err(db_err)?;
        }
        verify_backup(&partial)?;
        if backup_path.exists() {
            // A concurrent opener finished first; keep theirs.
            remove_sqlite_artifacts(&partial);
            return verify_backup(&backup_path);
        }
        std::fs::rename(&partial, &backup_path).map_err(|e| Error::io(&backup_path, e))?;
        verify_backup(&backup_path)
    })();
    if result.is_err() {
        remove_sqlite_artifacts(&partial);
    }
    result
}

/// After a migration reaches the supported schema version (or when a
/// database was already current), verify the main database and remove
/// the recovery copy plus any legacy per-version backups. A failed
/// verification keeps the copies for a safe retry.
fn remove_recovery_after_verified(conn: &Connection, db_path: &Path) -> Result<()> {
    let status: String = conn
        .query_row("PRAGMA integrity_check", [], |r| r.get(0))
        .map_err(db_err)?;
    if status != "ok" {
        return Err(Error::other(format!(
            "ledger integrity_check failed after migration: {status}"
        )));
    }
    remove_sqlite_artifacts(&recovery_backup_path(db_path));
    for label in ["v2", "v3"] {
        remove_sqlite_artifacts(&pre_backup_path(db_path, label));
    }
    Ok(())
}

/// Whether `column` exists on `table` (internal constant identifiers only).
fn column_exists(conn: &Connection, table: &str, column: &str) -> Result<bool> {
    let n: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM pragma_table_info(?1) WHERE name=?2",
            params![table, column],
            |r| r.get(0),
        )
        .map_err(db_err)?;
    Ok(n > 0)
}

/// Additive v1 -> v2 migration inside ONE transaction: new columns on
/// the collection tables plus the schema_version bump. Any failure
/// rolls everything back (version and columns unchanged).
fn apply_v2_migration(conn: &mut Connection) -> Result<()> {
    let tx = conn
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(db_err)?;
    // (table, column, ADD COLUMN clause) — internal constants only.
    let additions: [(&str, &str, &str); 5] = [
        (
            "collection_items",
            "title",
            "title TEXT NOT NULL DEFAULT ''",
        ),
        (
            "collection_items",
            "download_exposed",
            "download_exposed INTEGER NOT NULL DEFAULT 0",
        ),
        (
            "collection_items",
            "last_seen_epoch",
            "last_seen_epoch INTEGER NOT NULL DEFAULT 0",
        ),
        (
            "collection_state",
            "fetch_epoch",
            "fetch_epoch INTEGER NOT NULL DEFAULT 0",
        ),
        (
            "collection_state",
            "fetch_started_at",
            "fetch_started_at INTEGER NOT NULL DEFAULT 0",
        ),
    ];
    for (table, column, ddl) in additions {
        if !column_exists(&tx, table, column)? {
            tx.execute(&format!("ALTER TABLE {table} ADD COLUMN {ddl}"), [])
                .map_err(db_err)?;
        }
    }
    tx.execute("UPDATE meta SET value='2' WHERE key='schema_version'", [])
        .map_err(db_err)?;
    tx.commit().map_err(db_err)
}

/// Additive v2 -> v3 migration inside ONE transaction (Stage 5B.4):
/// `collection_items.artist` plus the stable `collection_tracks`
/// table, and the schema_version bump. Any failure rolls everything
/// back; existing rows keep their values (artist defaults to '').
fn apply_v3_migration(conn: &mut Connection) -> Result<()> {
    let tx = conn
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(db_err)?;
    if !column_exists(&tx, "collection_items", "artist")? {
        tx.execute(
            "ALTER TABLE collection_items ADD COLUMN artist TEXT NOT NULL DEFAULT ''",
            [],
        )
        .map_err(db_err)?;
    }
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS collection_tracks (
            account TEXT NOT NULL,
            item_id INTEGER NOT NULL,
            item_type TEXT NOT NULL,
            track_id INTEGER NOT NULL,
            track_number INTEGER NOT NULL DEFAULT 0,
            title TEXT NOT NULL DEFAULT '',
            artist TEXT NOT NULL DEFAULT '',
            duration_secs REAL NOT NULL DEFAULT 0,
            formats TEXT NOT NULL DEFAULT '',
            sort_index INTEGER NOT NULL DEFAULT 0,
            PRIMARY KEY(account, item_id, item_type, track_id)
        );",
    )
    .map_err(db_err)?;
    tx.execute("UPDATE meta SET value='3' WHERE key='schema_version'", [])
        .map_err(db_err)?;
    tx.commit().map_err(db_err)
}

impl Ledger {
    /// Open (creating if needed) the ledger at `path` and migrate to the
    /// current schema version.
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| Error::io(parent, e))?;
        }
        cleanup_stale_partials(path);
        let conn = Connection::open(path).map_err(db_err)?;
        let ledger = Self {
            conn: Mutex::new(conn),
            path: Some(path.to_path_buf()),
        };
        ledger.migrate()?;
        Ok(ledger)
    }

    /// In-memory ledger (tests).
    pub fn open_memory() -> Result<Self> {
        let conn = Connection::open_in_memory().map_err(db_err)?;
        let ledger = Self {
            conn: Mutex::new(conn),
            path: None,
        };
        ledger.migrate()?;
        Ok(ledger)
    }

    fn migrate(&self) -> Result<()> {
        let mut conn = self
            .conn
            .lock()
            .map_err(|_| Error::other("ledger lock poisoned"))?;
        // Future-schema guard, checked BEFORE any pragma, schema batch,
        // backup, checkpoint or startup recovery: a database from a
        // newer binary must be rejected untouched (never backed up
        // over, downgraded, partially migrated or recovered against).
        // A missing `meta` table means a fresh database, which the
        // normal path below creates at the supported version.
        let meta_tables: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name='meta'",
                [],
                |r| r.get(0),
            )
            .map_err(db_err)?;
        if meta_tables > 0 {
            let peeked: i64 = conn
                .query_row(
                    "SELECT CAST(value AS INTEGER) FROM meta WHERE key='schema_version'",
                    [],
                    |r| r.get(0),
                )
                .unwrap_or(1);
            if peeked > SUPPORTED_SCHEMA_VERSION {
                return Err(Error::other(format!(
                    "unsupported ledger schema version {peeked} (this binary supports up to {SUPPORTED_SCHEMA_VERSION})"
                )));
            }
        }
        // A database without a `meta` table is brand new: it is built
        // straight at the current schema below and never needs a
        // pre-migration recovery copy.
        let fresh = meta_tables == 0;
        conn.pragma_update(None, "journal_mode", "WAL")
            .map_err(db_err)?;
        // FULL: every commit fsynced (see module durability notes).
        conn.pragma_update(None, "synchronous", "FULL")
            .map_err(db_err)?;
        conn.pragma_update(None, "wal_autocheckpoint", 1000i64)
            .map_err(db_err)?;
        conn.pragma_update(None, "busy_timeout", 5000i64)
            .map_err(db_err)?;
        // Idempotent v1 shape (no-op on existing databases; the version
        // row keeps its current value thanks to INSERT OR IGNORE).
        conn.execute_batch(SCHEMA_V1).map_err(db_err)?;
        let version: i64 = conn
            .query_row(
                "SELECT CAST(value AS INTEGER) FROM meta WHERE key='schema_version'",
                [],
                |r| r.get(0),
            )
            .unwrap_or(1);
        if version < 2 {
            // Consistent one-time backup BEFORE any schema change; a
            // failure aborts the open (and thus the migration) rather
            // than proceeding unprotected. In-memory ledgers have no
            // file to back up. The profile lock is held by callers.
            if !fresh {
                if let Some(path) = self.path.clone() {
                    backup_before_migration(&conn, &path)?;
                }
            }
            apply_v2_migration(&mut conn)?;
        }
        if version < 3 {
            if !fresh {
                if let Some(path) = self.path.clone() {
                    backup_before_migration(&conn, &path)?;
                }
            }
            apply_v3_migration(&mut conn)?;
        }
        // Single-copy recovery lifecycle: with the database at the
        // supported version and verified, drop the recovery copy (and
        // legacy per-version backups). Failures above keep them.
        if let Some(path) = self.path.clone() {
            remove_recovery_after_verified(&conn, &path)?;
        }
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

    // ---- collection membership (Stage 5B.2 transactional API) ----
    //
    // Storage capability only: no production caller fetches or completes
    // a collection yet (pagination is unverified, Stage 5B.1), and
    // nothing here marks a collection complete implicitly. Membership
    // is append-only: fetches upsert, never delete.

    /// Begin a collection fetch for `account`: in one transaction, mark
    /// the account incomplete and advance its fetch epoch. Any crash or
    /// interruption after this point leaves an honest incomplete state.
    /// Returns the new epoch (pass it to upsert/complete).
    pub fn begin_collection_fetch(&self, account: &str) -> Result<i64> {
        let mut conn = self
            .conn
            .lock()
            .map_err(|_| Error::other("ledger lock poisoned"))?;
        let now = now_secs();
        let tx = conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(db_err)?;
        tx.execute(
            "INSERT INTO collection_state(account, enumeration_complete, last_fetch_at, known_total, fetch_epoch, fetch_started_at)
             VALUES (?1, 0, ?2, 0, 1, ?2)
             ON CONFLICT(account) DO UPDATE SET
               enumeration_complete=0,
               last_fetch_at=excluded.last_fetch_at,
               fetch_epoch=collection_state.fetch_epoch+1,
               fetch_started_at=excluded.fetch_started_at",
            params![account, now],
        )
        .map_err(db_err)?;
        let epoch: i64 = tx
            .query_row(
                "SELECT fetch_epoch FROM collection_state WHERE account=?1",
                params![account],
                |r| r.get(0),
            )
            .map_err(db_err)?;
        tx.commit().map_err(db_err)?;
        Ok(epoch)
    }

    /// Upsert one fetched page/batch of collection items in a SINGLE
    /// transaction: on any failure the whole batch rolls back (no
    /// partial rows). `account`/`epoch` are authoritative (item fields
    /// with the same names are ignored on write), and `epoch` must be
    /// the account's current fetch epoch *inside this transaction* —
    /// a superseded fetcher is rejected without changing any records.
    /// New rows get `first_seen_at = now`; rediscovery preserves
    /// `first_seen_at` and refreshes title/artist (when non-empty),
    /// canonical_url (when non-empty), tralbum_id (when non-zero, so a
    /// response that omits the id never erases a known one),
    /// download_exposed, sort_index, last_seen_epoch and last_seen_at.
    /// Signed download URLs are never accepted or stored here.
    /// Returns rows written.
    pub fn upsert_collection_batch(
        &self,
        account: &str,
        epoch: i64,
        items: &[CollectionRef],
    ) -> Result<usize> {
        let mut conn = self
            .conn
            .lock()
            .map_err(|_| Error::other("ledger lock poisoned"))?;
        let now = now_secs();
        let tx = conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(db_err)?;
        // Stale-fetcher rejection inside the same IMMEDIATE transaction
        // as the writes below: the epoch is re-read under the write
        // lock, so a fetcher superseded by a newer `begin` cannot slip
        // a batch in. Dropping `tx` here rolls back (nothing written).
        let current_epoch: Option<i64> = tx
            .query_row(
                "SELECT fetch_epoch FROM collection_state WHERE account=?1",
                params![account],
                |r| r.get(0),
            )
            .optional()
            .map_err(db_err)?;
        if current_epoch != Some(epoch) {
            return Err(Error::other(
                "collection fetch epoch mismatch (stale writer?)",
            ));
        }
        {
            let mut stmt = tx
                .prepare(
                    "INSERT INTO collection_items(account, item_id, item_type, tralbum_id, canonical_url, sort_index, title, artist, download_exposed, last_seen_epoch, first_seen_at, last_seen_at)
                     VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?11)
                     ON CONFLICT(account, item_id, item_type) DO UPDATE SET
                       tralbum_id=CASE WHEN excluded.tralbum_id=0
                         THEN collection_items.tralbum_id ELSE excluded.tralbum_id END,
                       canonical_url=CASE WHEN excluded.canonical_url=''
                         THEN collection_items.canonical_url ELSE excluded.canonical_url END,
                       sort_index=excluded.sort_index,
                       title=CASE WHEN excluded.title=''
                         THEN collection_items.title ELSE excluded.title END,
                       artist=CASE WHEN excluded.artist=''
                         THEN collection_items.artist ELSE excluded.artist END,
                       download_exposed=excluded.download_exposed,
                       last_seen_epoch=excluded.last_seen_epoch,
                       last_seen_at=excluded.last_seen_at",
                )
                .map_err(db_err)?;
            for it in items {
                stmt.execute(params![
                    account,
                    it.item_id,
                    it.item_type,
                    it.tralbum_id,
                    it.canonical_url,
                    it.sort_index,
                    it.title,
                    it.artist,
                    it.download_exposed as i64,
                    epoch,
                    now,
                ])
                .map_err(db_err)?;
            }
        }
        tx.commit().map_err(db_err)?;
        Ok(items.len())
    }

    /// Mark the fetch of `epoch` complete and recompute `known_total`
    /// from actual persisted membership. Fails (no change) when the
    /// epoch is stale — a superseded fetcher must not flip newer state.
    /// Returns the recomputed total.
    pub fn complete_collection_fetch(&self, account: &str, epoch: i64) -> Result<i64> {
        let mut conn = self
            .conn
            .lock()
            .map_err(|_| Error::other("ledger lock poisoned"))?;
        let now = now_secs();
        let tx = conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(db_err)?;
        let updated = tx
            .execute(
                "UPDATE collection_state SET enumeration_complete=1, last_fetch_at=?1,
                   known_total=(SELECT COUNT(*) FROM collection_items WHERE account=?2)
                 WHERE account=?2 AND fetch_epoch=?3",
                params![now, account, epoch],
            )
            .map_err(db_err)?;
        if updated == 0 {
            return Err(Error::other(
                "collection fetch epoch mismatch (stale completer?)",
            ));
        }
        let total: i64 = tx
            .query_row(
                "SELECT known_total FROM collection_state WHERE account=?1",
                params![account],
                |r| r.get(0),
            )
            .map_err(db_err)?;
        tx.commit().map_err(db_err)?;
        Ok(total)
    }

    /// Persisted membership for `account`, newest epoch first, then
    /// page position, then item id (deterministic order).
    pub fn read_collection_items(&self, account: &str) -> Result<Vec<CollectionRef>> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| Error::other("ledger lock poisoned"))?;
        let mut stmt = conn
            .prepare(
                "SELECT account, item_id, item_type, tralbum_id, canonical_url, sort_index, title, artist, download_exposed, last_seen_epoch
                 FROM collection_items WHERE account=?1
                 ORDER BY last_seen_epoch DESC, sort_index ASC, item_id ASC",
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
                    title: r.get(6)?,
                    artist: r.get(7)?,
                    download_exposed: r.get::<_, i64>(8)? != 0,
                    last_seen_epoch: r.get(9)?,
                })
            })
            .map_err(db_err)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r.map_err(db_err)?);
        }
        Ok(out)
    }

    /// Enumeration state for `account` (`None` = never fetched).
    pub fn read_collection_state(&self, account: &str) -> Result<Option<CollectionStateRow>> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| Error::other("ledger lock poisoned"))?;
        let row = conn
            .query_row(
                "SELECT enumeration_complete, last_fetch_at, known_total, fetch_epoch, fetch_started_at
                 FROM collection_state WHERE account=?1",
                params![account],
                |r| {
                    Ok(CollectionStateRow {
                        complete: r.get::<_, i64>(0)? != 0,
                        last_fetch_at: r.get(1)?,
                        known_total: r.get(2)?,
                        fetch_epoch: r.get(3)?,
                        fetch_started_at: r.get(4)?,
                    })
                },
            )
            .optional()
            .map_err(db_err)?;
        Ok(row)
    }

    /// Replace the persisted tracklist of one collection item in a
    /// single transaction (delete + insert). Stable fields only —
    /// no URLs are accepted or stored. Items whose tracklist was not
    /// exposed keep their previously stored tracks (callers simply
    /// do not call this for them).
    pub fn replace_collection_tracks(
        &self,
        account: &str,
        item_id: i64,
        item_type: &str,
        tracks: &[CollectionTrackRef],
    ) -> Result<()> {
        let mut conn = self
            .conn
            .lock()
            .map_err(|_| Error::other("ledger lock poisoned"))?;
        let tx = conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(db_err)?;
        tx.execute(
            "DELETE FROM collection_tracks WHERE account=?1 AND item_id=?2 AND item_type=?3",
            params![account, item_id, item_type],
        )
        .map_err(db_err)?;
        {
            let mut stmt = tx
                .prepare(
                    "INSERT INTO collection_tracks(account, item_id, item_type, track_id, track_number, title, artist, duration_secs, formats, sort_index)
                     VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)",
                )
                .map_err(db_err)?;
            for t in tracks {
                stmt.execute(params![
                    account,
                    item_id,
                    item_type,
                    t.track_id,
                    t.track_number,
                    t.title,
                    t.artist,
                    t.duration_secs,
                    t.formats,
                    t.sort_index,
                ])
                .map_err(db_err)?;
            }
        }
        tx.commit().map_err(db_err)
    }

    /// Persisted tracklist of one collection item, in tracklist
    /// order (`sort_index`, then track id). Empty when none stored.
    pub fn read_collection_tracks(
        &self,
        account: &str,
        item_id: i64,
        item_type: &str,
    ) -> Result<Vec<CollectionTrackRef>> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| Error::other("ledger lock poisoned"))?;
        let mut stmt = conn
            .prepare(
                "SELECT track_id, track_number, title, artist, duration_secs, formats, sort_index
                 FROM collection_tracks WHERE account=?1 AND item_id=?2 AND item_type=?3
                 ORDER BY sort_index ASC, track_id ASC",
            )
            .map_err(db_err)?;
        let rows = stmt
            .query_map(params![account, item_id, item_type], |r| {
                Ok(CollectionTrackRef {
                    track_id: r.get(0)?,
                    track_number: r.get(1)?,
                    title: r.get(2)?,
                    artist: r.get(3)?,
                    duration_secs: r.get(4)?,
                    formats: r.get(5)?,
                    sort_index: r.get(6)?,
                })
            })
            .map_err(db_err)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r.map_err(db_err)?);
        }
        Ok(out)
    }

    /// Accounts that have any persisted collection membership
    /// (used to restore the Collection view at startup without
    /// knowing an account name up front).
    pub fn collection_accounts(&self) -> Result<Vec<String>> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| Error::other("ledger lock poisoned"))?;
        let mut stmt = conn
            .prepare("SELECT DISTINCT account FROM collection_items ORDER BY account ASC")
            .map_err(db_err)?;
        let rows = stmt
            .query_map([], |r| r.get::<_, String>(0))
            .map_err(db_err)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r.map_err(db_err)?);
        }
        Ok(out)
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

    fn col_ref(item_id: i64, title: &str, sort_index: i64) -> CollectionRef {
        CollectionRef {
            account: String::new(),
            item_id,
            item_type: "album".into(),
            tralbum_id: item_id,
            canonical_url: String::new(),
            sort_index,
            title: title.into(),
            artist: String::new(),
            download_exposed: false,
            last_seen_epoch: 0,
        }
    }

    /// Build a genuine v1 database file (SCHEMA_V1 only) with one
    /// collection row and one paused download job.
    fn make_v1_db(path: &Path) {
        let conn = Connection::open(path).unwrap();
        conn.pragma_update(None, "journal_mode", "WAL").unwrap();
        conn.execute_batch(SCHEMA_V1).unwrap();
        conn.execute(
            "INSERT INTO collection_items(account, item_id, item_type, tralbum_id, canonical_url, sort_index, first_seen_at, last_seen_at)
             VALUES ('acct', 5, 'album', 55, '', 3, 100, 200)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO download_ledger(kind, source_key, source_url, format_label, dest_final, dest_part, state, created_at, updated_at)
             VALUES ('track', 'k1', 'https://x/track/1', 'FLAC', '/tmp/x.flac', '/tmp/x.flac.part', 'paused', 1, 1)",
            [],
        )
        .unwrap();
    }

    fn schema_version_of(path: &Path) -> String {
        let conn = Connection::open(path).unwrap();
        conn.query_row(
            "SELECT value FROM meta WHERE key='schema_version'",
            [],
            |r| r.get(0),
        )
        .unwrap()
    }

    #[test]
    fn v1_to_v2_migration_preserves_rows_and_download_ledger() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("freecamp.db");
        make_v1_db(&path);
        let l = Ledger::open(&path).unwrap();
        // v1 migrates through v2 to the current v3 in one open.
        assert_eq!(schema_version_of(&path), "3");
        // Existing collection row preserved with v2/v3 defaults.
        let items = l.read_collection_items("acct").unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].item_id, 5);
        assert_eq!(items[0].tralbum_id, 55);
        assert_eq!(items[0].title, "");
        assert_eq!(items[0].artist, "");
        assert!(!items[0].download_exposed);
        assert_eq!(items[0].last_seen_epoch, 0);
        {
            let conn = l.conn.lock().unwrap();
            let first_seen: i64 = conn
                .query_row(
                    "SELECT first_seen_at FROM collection_items WHERE account='acct'",
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(first_seen, 100, "original timestamps preserved");
            let state: String = conn
                .query_row(
                    "SELECT state FROM download_ledger WHERE source_key='k1'",
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(state, "paused", "download ledger untouched by migration");
        }
        // Phase-2 lifecycle: the recovery copy existed only during the
        // migration run; after verified success it (and any legacy
        // per-version backups) are gone and no partial artifacts remain.
        assert!(!recovery_backup_path(&path).exists());
        let names: Vec<String> = std::fs::read_dir(dir.path())
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        assert!(
            !names
                .iter()
                .any(|n| n.contains(".bak") || n.contains(".partial-")),
            "no backup artifacts left beside the database: {names:?}"
        );
    }

    #[test]
    fn reopen_is_idempotent_without_backup_artifacts() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("freecamp.db");
        make_v1_db(&path);
        drop(Ledger::open(&path).unwrap());
        assert_eq!(schema_version_of(&path), "3");
        assert!(!recovery_backup_path(&path).exists());
        drop(Ledger::open(&path).unwrap());
        assert_eq!(schema_version_of(&path), "3");
        assert!(
            !recovery_backup_path(&path).exists(),
            "reopen creates no new recovery copy"
        );
    }

    #[test]
    fn backup_api_captures_uncheckpointed_wal_exactly_once() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("freecamp.db");
        let conn = Connection::open(&path).unwrap();
        conn.pragma_update(None, "journal_mode", "WAL").unwrap();
        conn.execute_batch(SCHEMA_V1).unwrap();
        conn.execute(
            "INSERT INTO collection_items(account, item_id, item_type, tralbum_id, canonical_url, sort_index, first_seen_at, last_seen_at)
             VALUES ('a', 1, 'album', 1, '', 0, 1, 1)",
            [],
        )
        .unwrap();
        // No checkpoint: the row lives only in the WAL right now.
        backup_before_migration(&conn, &path).unwrap();
        let backup_path = recovery_backup_path(&path);
        assert_eq!(schema_version_of(&backup_path), "1");
        let first_bytes = std::fs::read(&backup_path).unwrap();
        {
            let bc = Connection::open(&backup_path).unwrap();
            let n: i64 = bc
                .query_row("SELECT COUNT(*) FROM collection_items", [], |r| r.get(0))
                .unwrap();
            assert_eq!(n, 1, "backup includes uncheckpointed WAL content");
        }
        // Second call: existing copy verified, never overwritten.
        backup_before_migration(&conn, &path).unwrap();
        assert_eq!(std::fs::read(&backup_path).unwrap(), first_bytes);
    }

    #[test]
    fn v2_migration_failure_rolls_back_everything() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("freecamp.db");
        make_v1_db(&path);
        {
            let conn = Connection::open(&path).unwrap();
            conn.execute_batch(
                "CREATE TRIGGER fail_v2 BEFORE UPDATE ON meta
                 BEGIN SELECT RAISE(ABORT, 'boom'); END;",
            )
            .unwrap();
        }
        assert!(Ledger::open(&path).is_err(), "migration must fail closed");
        let conn = Connection::open(&path).unwrap();
        assert!(!column_exists(&conn, "collection_items", "title").unwrap());
        assert!(!column_exists(&conn, "collection_items", "download_exposed").unwrap());
        assert!(!column_exists(&conn, "collection_state", "fetch_epoch").unwrap());
        let v: String = conn
            .query_row(
                "SELECT value FROM meta WHERE key='schema_version'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(v, "1", "version bump rolled back with the DDL");
    }

    #[test]
    fn collection_batch_is_atomic() {
        let l = Ledger::open_memory().unwrap();
        let epoch = l.begin_collection_fetch("acct").unwrap();
        {
            let conn = l.conn.lock().unwrap();
            conn.execute_batch(
                "CREATE TRIGGER fail_batch BEFORE INSERT ON collection_items
                 WHEN NEW.item_id=999
                 BEGIN SELECT RAISE(ABORT, 'boom'); END;",
            )
            .unwrap();
        }
        let batch = vec![
            col_ref(1, "One", 0),
            col_ref(999, "Boom", 1),
            col_ref(2, "Two", 2),
        ];
        assert!(
            l.upsert_collection_batch("acct", epoch, &batch).is_err(),
            "mid-batch failure aborts the batch"
        );
        assert!(
            l.read_collection_items("acct").unwrap().is_empty(),
            "no partial rows from the aborted batch"
        );
        {
            let conn = l.conn.lock().unwrap();
            conn.execute_batch("DROP TRIGGER fail_batch").unwrap();
        }
        assert_eq!(
            l.upsert_collection_batch("acct", epoch, &batch[..1])
                .unwrap(),
            1
        );
        assert_eq!(l.read_collection_items("acct").unwrap().len(), 1);
    }

    #[test]
    fn collection_rediscovery_preserves_first_seen_and_refreshes() {
        let l = Ledger::open_memory().unwrap();
        let e1 = l.begin_collection_fetch("acct").unwrap();
        let mut it = col_ref(7, "Old Title", 0);
        it.download_exposed = false;
        l.upsert_collection_batch("acct", e1, &[it]).unwrap();
        let (first_seen_1, _): (i64, i64) = {
            let conn = l.conn.lock().unwrap();
            conn.query_row(
                "SELECT first_seen_at, last_seen_at FROM collection_items WHERE item_id=7",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap()
        };
        let e2 = l.begin_collection_fetch("acct").unwrap();
        assert_eq!(e2, e1 + 1);
        let mut it2 = col_ref(7, "New Title", 0);
        it2.download_exposed = true;
        it2.tralbum_id = 77;
        l.upsert_collection_batch("acct", e2, &[it2]).unwrap();
        let conn = l.conn.lock().unwrap();
        let (first_seen_2, last_epoch): (i64, i64) = conn
            .query_row(
                "SELECT first_seen_at, last_seen_epoch FROM collection_items WHERE item_id=7",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(first_seen_2, first_seen_1, "first_seen unchanged");
        assert_eq!(last_epoch, e2);
        drop(conn);
        let items = l.read_collection_items("acct").unwrap();
        assert_eq!(items[0].title, "New Title");
        assert!(items[0].download_exposed);
        assert_eq!(items[0].tralbum_id, 77);
        // Re-beginning marks incomplete again (interrupted-fetch state).
        let _ = l.begin_collection_fetch("acct").unwrap();
        let st = l.read_collection_state("acct").unwrap().unwrap();
        assert!(!st.complete);
    }

    #[test]
    fn collection_accounts_separate_and_completion_counts_membership() {
        let l = Ledger::open_memory().unwrap();
        let ea = l.begin_collection_fetch("alice").unwrap();
        l.upsert_collection_batch("alice", ea, &[col_ref(1, "A1", 0), col_ref(2, "A2", 1)])
            .unwrap();
        let eb = l.begin_collection_fetch("bob").unwrap();
        l.upsert_collection_batch("bob", eb, &[col_ref(1, "B1", 0)])
            .unwrap();
        // Bob's incomplete fetch must not claim completeness.
        let stb = l.read_collection_state("bob").unwrap().unwrap();
        assert!(!stb.complete);
        assert_eq!(l.read_collection_items("alice").unwrap().len(), 2);
        assert_eq!(l.read_collection_items("bob").unwrap().len(), 1);
        // Stale epoch cannot complete.
        let _ = l.begin_collection_fetch("alice").unwrap();
        assert!(l.complete_collection_fetch("alice", ea).is_err());
        let ea2 = l
            .read_collection_state("alice")
            .unwrap()
            .unwrap()
            .fetch_epoch;
        let total = l.complete_collection_fetch("alice", ea2).unwrap();
        assert_eq!(total, 2, "known_total recomputed from persisted rows");
        let sta = l.read_collection_state("alice").unwrap().unwrap();
        assert!(sta.complete);
        assert_eq!(sta.known_total, 2);
        assert_eq!(sta.fetch_epoch, ea2);
        assert!(sta.fetch_started_at > 0);
    }

    #[test]
    fn interrupted_fetch_state_survives_reopen() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("freecamp.db");
        let epoch;
        {
            let l = Ledger::open(&path).unwrap();
            epoch = l.begin_collection_fetch("acct").unwrap();
            l.upsert_collection_batch("acct", epoch, &[col_ref(1, "One", 0)])
                .unwrap();
            // No completion: simulate interruption by dropping here.
        }
        let l = Ledger::open(&path).unwrap();
        let st = l.read_collection_state("acct").unwrap().unwrap();
        assert!(!st.complete, "interrupted fetch stays incomplete");
        assert_eq!(st.fetch_epoch, epoch);
        assert_eq!(l.read_collection_items("acct").unwrap().len(), 1);
    }

    #[test]
    fn stale_epoch_batch_is_rejected_and_current_fetch_still_completes() {
        let l = Ledger::open_memory().unwrap();
        let epoch_a = l.begin_collection_fetch("acct").unwrap();
        let epoch_b = l.begin_collection_fetch("acct").unwrap();
        assert_eq!((epoch_a, epoch_b), (1, 2));
        // B (current) writes its batch.
        let mut b_item = col_ref(10, "B Title", 0);
        b_item.tralbum_id = 100;
        l.upsert_collection_batch("acct", epoch_b, &[b_item])
            .unwrap();
        // A (superseded) attempts to write with epoch 1: rejected, and
        // no record changes — B's row stands, A's new row never lands.
        let mut a_item = col_ref(10, "A Stale Title", 0);
        a_item.tralbum_id = 999;
        let a_new = col_ref(11, "A Only", 1);
        let err = l
            .upsert_collection_batch("acct", epoch_a, &[a_item, a_new])
            .unwrap_err();
        assert!(err.to_string().contains("epoch mismatch"), "{err}");
        let items = l.read_collection_items("acct").unwrap();
        assert_eq!(items.len(), 1, "stale batch left no partial/new rows");
        assert_eq!(items[0].title, "B Title");
        assert_eq!(items[0].tralbum_id, 100);
        assert_eq!(items[0].last_seen_epoch, epoch_b);
        // B can still complete successfully afterwards.
        assert_eq!(l.complete_collection_fetch("acct", epoch_b).unwrap(), 1);
        let st = l.read_collection_state("acct").unwrap().unwrap();
        assert!(st.complete);
        // An account that never began a fetch has no current epoch:
        // any batch write is likewise rejected (no state row created).
        assert!(l
            .upsert_collection_batch("ghost", 1, &[col_ref(1, "X", 0)])
            .is_err());
        assert!(l.read_collection_items("ghost").unwrap().is_empty());
    }

    #[test]
    fn incoming_zero_tralbum_id_preserves_known_optional_fields() {
        let l = Ledger::open_memory().unwrap();
        let e1 = l.begin_collection_fetch("acct").unwrap();
        let mut it = col_ref(7, "Known Title", 0);
        it.tralbum_id = 77;
        it.canonical_url = "https://x.bandcamp.com/album/known".into();
        l.upsert_collection_batch("acct", e1, &[it]).unwrap();
        // Rediscovery that omits every optional field (tralbum_id=0,
        // canonical_url='', title='') must not erase known values.
        let e2 = l.begin_collection_fetch("acct").unwrap();
        let mut omitted = col_ref(7, "", 0);
        omitted.tralbum_id = 0;
        omitted.canonical_url = String::new();
        l.upsert_collection_batch("acct", e2, &[omitted]).unwrap();
        let items = l.read_collection_items("acct").unwrap();
        assert_eq!(items[0].tralbum_id, 77, "known tralbum_id preserved");
        assert_eq!(
            items[0].canonical_url, "https://x.bandcamp.com/album/known",
            "known canonical_url preserved"
        );
        assert_eq!(items[0].title, "Known Title", "known title preserved");
        assert_eq!(items[0].last_seen_epoch, e2);
        // An incoming NONZERO tralbum_id still updates the stored one.
        let e3 = l.begin_collection_fetch("acct").unwrap();
        let mut known = col_ref(7, "Known Title", 0);
        known.tralbum_id = 78;
        l.upsert_collection_batch("acct", e3, &[known]).unwrap();
        let items = l.read_collection_items("acct").unwrap();
        assert_eq!(items[0].tralbum_id, 78, "nonzero tralbum_id updates");
    }

    #[test]
    fn future_schema_version_is_rejected_without_modification() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("freecamp.db");
        make_v1_db(&path);
        {
            let conn = Connection::open(&path).unwrap();
            conn.execute("UPDATE meta SET value='4' WHERE key='schema_version'", [])
                .unwrap();
        }
        assert_eq!(schema_version_of(&path), "4");
        let bytes_before = std::fs::read(&path).unwrap();
        // Rejected with a clear unsupported-schema error...
        let err = match Ledger::open(&path) {
            Ok(_) => panic!("future schema version must be rejected"),
            Err(e) => e,
        };
        let msg = err.to_string();
        assert!(msg.contains("unsupported"), "{msg}");
        assert!(msg.contains('4'), "{msg}");
        // ...and the database is untouched: still version 4, main file
        // byte-identical, no pre-v2 backup created, rows intact.
        assert_eq!(schema_version_of(&path), "4", "not downgraded/migrated");
        assert_eq!(
            std::fs::read(&path).unwrap(),
            bytes_before,
            "database file unmodified"
        );
        assert!(
            !recovery_backup_path(&path).exists(),
            "no recovery copy created for a rejected future schema"
        );
        let conn = Connection::open(&path).unwrap();
        let n: i64 = conn
            .query_row("SELECT COUNT(*) FROM collection_items", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 1, "existing rows untouched");
    }

    #[test]
    fn v2_to_v3_migration_adds_artist_and_tracks_preserving_rows() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("freecamp.db");
        make_v1_db(&path);
        {
            // Bring the file to a genuine v2 state first.
            let mut conn = Connection::open(&path).unwrap();
            apply_v2_migration(&mut conn).unwrap();
        }
        assert_eq!(schema_version_of(&path), "2");
        let l = Ledger::open(&path).unwrap();
        assert_eq!(schema_version_of(&path), "3");
        // Row preserved; artist defaults to empty; tracks table exists.
        let items = l.read_collection_items("acct").unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].artist, "");
        assert_eq!(items[0].item_id, 5);
        assert!(l
            .read_collection_tracks("acct", 5, "album")
            .unwrap()
            .is_empty());
        // Phase-2 lifecycle: recovery copy removed after the verified
        // migration; reopening does not recreate it.
        assert!(
            !recovery_backup_path(&path).exists(),
            "recovery copy removed after verified migration"
        );
        drop(l);
        drop(Ledger::open(&path).unwrap());
        assert!(
            !recovery_backup_path(&path).exists(),
            "recovery copy not recreated on reopen"
        );
        assert_eq!(schema_version_of(&path), "3");
    }

    #[test]
    fn collection_tracks_and_artist_persist_across_reopen() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("freecamp.db");
        let track = |id: i64, num: i64, title: &str, sort: i64| CollectionTrackRef {
            track_id: id,
            track_number: num,
            title: title.into(),
            artist: "Band A".into(),
            duration_secs: 123.5,
            formats: "mp3-128,mp3-flac".into(),
            sort_index: sort,
        };
        {
            let l = Ledger::open(&path).unwrap();
            let epoch = l.begin_collection_fetch("acct").unwrap();
            let mut item = col_ref(7, "Album Seven", 0);
            item.artist = "Band A".into();
            l.upsert_collection_batch("acct", epoch, &[item]).unwrap();
            l.replace_collection_tracks(
                "acct",
                7,
                "album",
                &[track(702, 2, "Second", 1), track(701, 1, "First", 0)],
            )
            .unwrap();
            l.complete_collection_fetch("acct", epoch).unwrap();
        }
        // Reopen (new process): artist + ordered tracklist restored
        // from SQLite alone — no signed URLs involved anywhere.
        let l = Ledger::open(&path).unwrap();
        assert_eq!(l.collection_accounts().unwrap(), vec!["acct".to_string()]);
        let items = l.read_collection_items("acct").unwrap();
        assert_eq!(items[0].artist, "Band A");
        let tracks = l.read_collection_tracks("acct", 7, "album").unwrap();
        assert_eq!(tracks.len(), 2);
        assert_eq!(tracks[0].track_id, 701, "tracklist order restored");
        assert_eq!(tracks[0].track_number, 1);
        assert_eq!(tracks[0].duration_secs, 123.5);
        assert_eq!(tracks[0].formats, "mp3-128,mp3-flac");
        assert_eq!(tracks[1].title, "Second");
        // Rediscovery omitting artist/title must not erase them, and
        // must not touch the stored tracklist (no replace call).
        let epoch2 = l.begin_collection_fetch("acct").unwrap();
        let bare = col_ref(7, "", 0);
        l.upsert_collection_batch("acct", epoch2, &[bare]).unwrap();
        let items = l.read_collection_items("acct").unwrap();
        assert_eq!(items[0].artist, "Band A", "empty artist preserves known");
        assert_eq!(items[0].title, "Album Seven");
        assert_eq!(
            l.read_collection_tracks("acct", 7, "album").unwrap().len(),
            2
        );
        // Replace swaps the whole tracklist atomically.
        l.replace_collection_tracks("acct", 7, "album", &[track(703, 1, "Only", 0)])
            .unwrap();
        let tracks = l.read_collection_tracks("acct", 7, "album").unwrap();
        assert_eq!(tracks.len(), 1);
        assert_eq!(tracks[0].track_id, 703);
    }

    #[test]
    fn fresh_database_creates_no_backup_artifacts() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("freecamp.db");
        {
            let l = Ledger::open(&path).unwrap();
            assert_eq!(schema_version_of(&path), "3");
            l.checkpoint().unwrap();
        }
        let mut names: Vec<String> = std::fs::read_dir(dir.path())
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        assert_eq!(
            names,
            vec!["freecamp.db".to_string()],
            "fresh database leaves only the database file"
        );
        assert!(!recovery_backup_path(&path).exists());
    }

    #[test]
    fn migration_backup_failure_aborts_without_partials() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("freecamp.db");
        make_v1_db(&path);
        // Block creation of the recovery directory with a regular file:
        // backup creation must fail and the migration must abort.
        std::fs::write(dir.path().join("recovery"), b"blocked").unwrap();
        assert!(
            Ledger::open(&path).is_err(),
            "migration must abort when the recovery copy cannot be created"
        );
        assert_eq!(schema_version_of(&path), "1", "database left at v1");
        let names: Vec<String> = std::fs::read_dir(dir.path())
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        assert!(
            !names.iter().any(|n| n.contains(".partial-")),
            "no partial artifacts after failed backup: {names:?}"
        );
    }

    #[test]
    fn stale_partial_artifacts_cleaned_on_open() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("freecamp.db");
        std::fs::create_dir_all(dir.path().join("recovery")).unwrap();
        for rel in [
            "recovery/freecamp.db.pre-migration.bak.partial-999-0",
            "recovery/freecamp.db.pre-migration.bak.partial-999-0-wal",
            "recovery/freecamp.db.pre-migration.bak.partial-999-0-shm",
            "freecamp.db.pre-v3.bak.partial-999-1",
        ] {
            std::fs::write(dir.path().join(rel), b"stale").unwrap();
        }
        let l = Ledger::open(&path).unwrap();
        drop(l);
        let mut leftovers: Vec<String> = Vec::new();
        for sub in ["", "recovery"] {
            let d = if sub.is_empty() {
                dir.path().to_path_buf()
            } else {
                dir.path().join(sub)
            };
            for e in std::fs::read_dir(&d).unwrap().flatten() {
                let name = e.file_name().to_string_lossy().into_owned();
                if name.contains(".partial-") {
                    leftovers.push(name);
                }
            }
        }
        assert!(
            leftovers.is_empty(),
            "stale partials cleaned: {leftovers:?}"
        );
        assert_eq!(schema_version_of(&path), "3");
    }
}
