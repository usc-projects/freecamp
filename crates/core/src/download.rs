//! A resumable, multi-connection download engine.
//!
//! The engine is built for the needs of a download manager:
//!
//! * **Multiple files** download concurrently (a supervisor drives N workers).
//! * **Multiple sectors per file** — a file is split into byte ranges fetched in
//!   parallel connections, then stitched together (like wget/uget).
//! * **Resume** — if a partial file exists, the engine issues a `Range` request
//!   from the last received byte; on failure it can delete and restart.
//! * **Cancellation** — a shared [`CancelFlag`] stops work promptly; the manager
//!   records where it stopped so a later run can continue.
//! * **Progress** — per-file and aggregate byte counters, updated atomically.
//!
//! The engine is runtime-agnostic at the API level: it exposes `async` methods
//! that the CLI/GUI drive on their own `tokio` runtime.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;

use futures::StreamExt;
use reqwest::header::{HeaderValue, CONTENT_LENGTH, RANGE};
use reqwest::Client;
use tokio::fs::File;
use tokio::io::{AsyncSeekExt, AsyncWriteExt, SeekFrom};

use crate::error::{Error, Result};

/// A cancellation flag shared across the engine.
#[derive(Debug, Default)]
pub struct CancelFlag {
    inner: AtomicBool,
}

impl CancelFlag {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn cancel(&self) {
        self.inner.store(true, Ordering::SeqCst);
    }
    pub fn is_cancelled(&self) -> bool {
        self.inner.load(Ordering::SeqCst)
    }
    pub fn reset(&self) {
        self.inner.store(false, Ordering::SeqCst);
    }
}

/// A single file's progress, safe to read from the UI thread.
#[derive(Debug)]
pub struct FileProgress {
    pub path: PathBuf,
    pub total: AtomicU64,
    pub received: AtomicU64,
    pub completed: AtomicBool,
}

impl FileProgress {
    pub fn new(path: impl Into<PathBuf>) -> Arc<Self> {
        Arc::new(Self {
            path: path.into(),
            total: AtomicU64::new(0),
            received: AtomicU64::new(0),
            completed: AtomicBool::new(false),
        })
    }
    /// Fraction complete in `0.0..=1.0` (0 if size unknown).
    pub fn fraction(&self) -> f32 {
        let t = self.total.load(Ordering::Relaxed);
        if t == 0 {
            return 0.0;
        }
        self.received.load(Ordering::Relaxed) as f32 / t as f32
    }
    pub fn received(&self) -> u64 {
        self.received.load(Ordering::Relaxed)
    }
    pub fn total(&self) -> u64 {
        self.total.load(Ordering::Relaxed)
    }
    pub fn completed(&self) -> bool {
        self.completed.load(Ordering::Relaxed)
    }
}

/// Options controlling a single-file download.
#[derive(Debug, Clone)]
pub struct DownloadOptions {
    /// Number of parallel range connections (sectors). 1 = single connection.
    pub connections: usize,
    /// Resume from an existing partial file when possible.
    pub resume: bool,
    /// Delete the partial file if resume is impossible and this is set.
    pub delete_incomplete_on_failure: bool,
}

impl Default for DownloadOptions {
    fn default() -> Self {
        Self {
            connections: 4,
            resume: true,
            delete_incomplete_on_failure: true,
        }
    }
}

/// Probe a URL for its size and range support.
async fn probe(client: &Client, url: &str) -> Result<(u64, bool)> {
    let resp = client
        .head(url)
        .send()
        .await?
        .error_for_status()
        .map_err(|e| Error::other(format!("HEAD failed: {e}")))?;
    let len = resp
        .headers()
        .get(CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(0);
    let accept_ranges = resp
        .headers()
        .get("accept-ranges")
        .and_then(|v| v.to_str().ok())
        .map(|s| s.eq_ignore_ascii_case("bytes"))
        .unwrap_or(false);
    Ok((len, accept_ranges))
}

/// Download a byte range `[start, end)` and write it into `file` at `start`.
async fn download_sector(
    client: &Client,
    url: &str,
    file: &Arc<tokio::sync::Mutex<File>>,
    progress: &Arc<FileProgress>,
    start: u64,
    end: u64,
) -> Result<()> {
    let range = format!("bytes={start}-{}", end.saturating_sub(1));
    let resp = client
        .get(url)
        .header(
            RANGE,
            HeaderValue::from_str(&range).map_err(|e| Error::other(e.to_string()))?,
        )
        .send()
        .await?
        .error_for_status()
        .map_err(|e| Error::other(format!("range GET failed: {e}")))?;

    let mut stream = resp.bytes_stream();
    let mut guard = file.lock().await;
    guard.seek(SeekFrom::Start(start)).await?;
    while let Some(chunk) = stream.next().await {
        let chunk = chunk?;
        guard.write_all(&chunk).await?;
        progress
            .received
            .fetch_add(chunk.len() as u64, Ordering::Relaxed);
    }
    guard.flush().await?;
    Ok(())
}

/// Download a single file (with multi-connection + resume) to `dest`.
///
/// Returns the final path on success.
pub async fn download_file(
    client: &Client,
    url: &str,
    dest: &Path,
    opts: &DownloadOptions,
    cancel: &CancelFlag,
) -> Result<Arc<FileProgress>> {
    if cancel.is_cancelled() {
        return Err(Error::Cancelled);
    }
    if let Some(parent) = dest.parent() {
        tokio::fs::create_dir_all(parent).await?;
    }

    let progress = FileProgress::new(dest);
    // Probe is best-effort: some download endpoints reject HEAD (405). If the
    // probe fails, fall back to a single streaming GET with unknown size.
    let (total, accept_ranges) = probe(client, url).await.unwrap_or((0, false));
    progress.total.store(total, Ordering::Relaxed);

    // Determine how many bytes we already have (resume).
    let mut have = 0u64;
    if opts.resume && dest.exists() {
        have = tokio::fs::metadata(dest)
            .await
            .map(|m| m.len())
            .unwrap_or(0);
        if have > total && total > 0 {
            have = 0; // corrupt/oversized; restart
        }
    } else if dest.exists() {
        tokio::fs::remove_file(dest).await.ok();
    }
    progress.received.store(have, Ordering::Relaxed);

    if total > 0 && have >= total {
        progress.completed.store(true, Ordering::Relaxed);
        return Ok(progress);
    }

    let file = Arc::new(tokio::sync::Mutex::new(
        File::options()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(dest)
            .await?,
    ));

    // Decide sector layout.
    let use_ranges = accept_ranges && opts.connections > 1 && total > 0;
    if use_ranges {
        let remaining = total - have;
        let conn = opts.connections as u64;
        let chunk = remaining.div_ceil(conn);
        let mut handles = Vec::new();
        let mut s = have;
        while s < total {
            let e = (s + chunk).min(total);
            let c = client.clone();
            let u = url.to_string();
            let f = file.clone();
            let p = progress.clone();
            handles.push(tokio::spawn(async move {
                download_sector(&c, &u, &f, &p, s, e).await
            }));
            s = e;
        }
        for h in handles {
            h.await
                .map_err(|e| Error::other(format!("sector task join: {e}")))??;
        }
    } else {
        // Single streaming download from `have`. Only send a Range header when
        // we actually have bytes to resume from (some servers reject Range on
        // a fresh request).
        let mut req = client.get(url);
        if have > 0 {
            req = req.header(
                RANGE,
                HeaderValue::from_str(&format!("bytes={have}-"))
                    .map_err(|e| Error::other(e.to_string()))?,
            );
        }
        let resp = req
            .send()
            .await?
            .error_for_status()
            .map_err(|e| Error::other(format!("GET failed: {e}")))?;
        let mut stream = resp.bytes_stream();
        let mut guard = file.lock().await;
        guard.seek(SeekFrom::Start(have)).await?;
        while let Some(chunk) = stream.next().await {
            if cancel.is_cancelled() {
                return Err(Error::Cancelled);
            }
            let chunk = chunk?;
            guard.write_all(&chunk).await?;
            progress
                .received
                .fetch_add(chunk.len() as u64, Ordering::Relaxed);
        }
        guard.flush().await?;
    }

    progress.completed.store(true, Ordering::Relaxed);
    Ok(progress)
}

/// A snapshot of a file's resume state, persisted by the manager.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ResumeEntry {
    pub url: String,
    pub dest: PathBuf,
    pub received: u64,
    pub total: u64,
}

/// Persist a list of resume entries to `path` (JSON).
pub fn save_resume(path: &Path, entries: &[ResumeEntry]) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| Error::io(parent, e))?;
    }
    let text = serde_json::to_string_pretty(entries)?;
    std::fs::write(path, text).map_err(|e| Error::io(path, e))
}

/// Load resume entries from `path` (empty if missing).
pub fn load_resume(path: &Path) -> Vec<ResumeEntry> {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancel_flag_works() {
        let f = CancelFlag::new();
        assert!(!f.is_cancelled());
        f.cancel();
        assert!(f.is_cancelled());
        f.reset();
        assert!(!f.is_cancelled());
    }

    #[test]
    fn resume_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("resume.json");
        let entries = vec![ResumeEntry {
            url: "https://x/y".into(),
            dest: PathBuf::from("/tmp/y"),
            received: 10,
            total: 100,
        }];
        save_resume(&p, &entries).unwrap();
        let back = load_resume(&p);
        assert_eq!(back.len(), 1);
        assert_eq!(back[0].received, 10);
    }
}
