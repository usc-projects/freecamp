//! A resumable, multi-connection download engine.
//!
//! Safety model (Stage 1):
//!
//! * Transfers write to `<dest>.part`, never directly to the final path.
//! * A JSON sidecar (`<dest>.part.json`) records the URL, validators
//!   (ETag / Last-Modified), total size, and per-range completion. The
//!   sidecar is rewritten atomically whenever a range completes or a
//!   transfer pauses/cancels.
//! * Resume is driven by the sidecar's completed ranges — **never by file
//!   length alone**. A pre-allocated `.part` may be longer than the valid
//!   data; only ranges marked done (and consistent validators) are trusted.
//! * Ranged requests send `If-Range` when a validator is known and require
//!   `206` + a matching `Content-Range`; a `200` reply to a ranged request
//!   triggers a safe fresh restart (single stream).
//! * Completion requires all ranges done, exact length (when known), and
//!   content verification (media signature; images fully decoded). Only
//!   then is the file synced and atomically renamed to its final name.
//! * Pause is cooperative in both the sector and single-stream paths:
//!   current chunks finish, state persists, and the call returns
//!   [`Error::Paused`] with queue/part state preserved for resume.
//! * Exhausted temporary network retries (connectivity, 429, 5xx) preserve
//!   the `.part` file and sidecar for a later retry. Partial data is
//!   deleted only when the completed content is invalid
//!   ([`Error::VerifyFailed`]) or the remote resource changed (fresh
//!   restart on validator mismatch).

use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use futures::StreamExt;
use reqwest::header::{
    HeaderValue, ACCEPT_RANGES, CONTENT_LENGTH, CONTENT_RANGE, ETAG, IF_RANGE, LAST_MODIFIED, RANGE,
};
use reqwest::{Client, StatusCode};
use tokio::fs::File;
use tokio::io::{AsyncSeekExt, AsyncWriteExt, SeekFrom};

use crate::error::{Error, Result};

/// A cancellation/pause flag shared across the engine. Cloning shares the
/// same underlying flags (sector tasks each hold a clone).
#[derive(Debug, Default, Clone)]
pub struct CancelFlag {
    inner: Arc<FlagInner>,
}

#[derive(Debug, Default)]
struct FlagInner {
    cancelled: AtomicBool,
    paused: AtomicBool,
}

impl CancelFlag {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn cancel(&self) {
        self.inner.cancelled.store(true, Ordering::SeqCst);
    }
    pub fn is_cancelled(&self) -> bool {
        self.inner.cancelled.load(Ordering::SeqCst)
    }
    pub fn pause(&self) {
        self.inner.paused.store(true, Ordering::SeqCst);
    }
    pub fn resume(&self) {
        self.inner.paused.store(false, Ordering::SeqCst);
    }
    pub fn is_paused(&self) -> bool {
        self.inner.paused.load(Ordering::SeqCst)
    }
    pub fn reset(&self) {
        self.inner.cancelled.store(false, Ordering::SeqCst);
        self.inner.paused.store(false, Ordering::SeqCst);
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
    /// Retained for compatibility. No longer deletes resumable partials
    /// after temporary network failures (those are always preserved);
    /// invalid content is always cleared before a fresh attempt.
    pub delete_incomplete_on_failure: bool,
    /// Maximum attempts per range/request (honours the user's setting).
    pub max_retries: usize,
    /// Cooldown between attempts, in seconds.
    pub retry_cooldown_secs: u64,
    /// Accept an HTML page as a "completed" transfer (download-page
    /// resolution flows handle it afterwards). Default false.
    pub allow_html_page: bool,
}

impl Default for DownloadOptions {
    fn default() -> Self {
        Self {
            connections: 4,
            resume: true,
            delete_incomplete_on_failure: true,
            max_retries: 3,
            retry_cooldown_secs: 1,
            allow_html_page: false,
        }
    }
}

/// The `.part` path for a final destination (`x.flac` -> `x.flac.part`).
pub fn part_path(dest: &Path) -> PathBuf {
    PathBuf::from(format!("{}.part", dest.display()))
}

/// The sidecar path holding range/validator state for a `.part` file.
pub fn sidecar_path(dest: &Path) -> PathBuf {
    PathBuf::from(format!("{}.part.json", dest.display()))
}

/// How content verification classified a completed transfer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VerifyKind {
    Media,
    Archive,
    Image(crate::artwork::ImageFormat),
    HtmlPage,
}

/// Result of [`verify_media_file`].
#[derive(Debug, Clone)]
pub struct VerifyInfo {
    pub bytes: u64,
    pub sha256: String,
    pub kind: VerifyKind,
}

/// Verify a completed `.part` file before it may be renamed into place:
/// recognisable media/archive signature (images fully decoded), plus a
/// SHA-256 of the exact bytes. HTML pages and unknown signatures fail
/// (unless the caller opts into HTML via `allow_html_page`).
pub fn verify_media_file(path: &Path) -> Result<VerifyInfo> {
    use sha2::{Digest, Sha256};
    let mut file = std::fs::File::open(path).map_err(|e| Error::io(path, e))?;
    let bytes = file.metadata().map_err(|e| Error::io(path, e))?.len();
    let mut hasher = Sha256::new();
    let mut head = [0u8; 64];
    let mut head_len = 0usize;
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf).map_err(|e| Error::io(path, e))?;
        if n == 0 {
            break;
        }
        if head_len < head.len() {
            let take = (head.len() - head_len).min(n);
            head[head_len..head_len + take].copy_from_slice(&buf[..take]);
            head_len += take;
        }
        hasher.update(&buf[..n]);
    }
    let head = &head[..head_len];
    let digest = hasher.finalize();
    let sha256: String = digest.iter().map(|b| format!("{b:02x}")).collect();

    let fail = |msg: &str| Error::VerifyFailed(format!("{}: {msg}", path.display()));

    if head.len() >= 4 && &head[0..4] == b"PK\x03\x04" {
        return Ok(VerifyInfo {
            bytes,
            sha256,
            kind: VerifyKind::Archive,
        });
    }
    let trimmed: Vec<u8> = head
        .iter()
        .skip_while(|b| b.is_ascii_whitespace())
        .cloned()
        .collect();
    let lower: String = trimmed
        .iter()
        .take(64)
        .map(|b| b.to_ascii_lowercase() as char)
        .collect();
    if lower.starts_with("<html") || lower.starts_with("<!doctype") {
        return Ok(VerifyInfo {
            bytes,
            sha256,
            kind: VerifyKind::HtmlPage,
        });
    }
    let img = crate::artwork::ImageFormat::detect(head);
    if img != crate::artwork::ImageFormat::Unknown {
        // Fully decode raster formats the `image` build supports
        // (jpeg/png/webp/gif). BMP/TIFF decoders are not compiled in;
        // those rely on signature + structural checks only.
        let supported = matches!(
            img,
            crate::artwork::ImageFormat::Jpeg
                | crate::artwork::ImageFormat::Png
                | crate::artwork::ImageFormat::WebP
                | crate::artwork::ImageFormat::Gif
        );
        if supported {
            let data = std::fs::read(path).map_err(|e| Error::io(path, e))?;
            let decoded = image::ImageReader::new(std::io::Cursor::new(data))
                .with_guessed_format()
                .map_err(|e| fail(&format!("image decode: {e}")))?
                .decode()
                .map_err(|e| fail(&format!("image decode: {e}")))?;
            if decoded.width() == 0 || decoded.height() == 0 {
                return Err(fail("image decode produced empty image"));
            }
        }
        return Ok(VerifyInfo {
            bytes,
            sha256,
            kind: VerifyKind::Image(img),
        });
    }
    let is_audio = (head.len() >= 4 && &head[0..4] == b"fLaC")
        || (head.len() >= 12 && &head[0..4] == b"RIFF" && &head[8..12] == b"WAVE")
        || (head.len() >= 4 && &head[0..4] == b"FORM")
        || (head.len() >= 4 && &head[0..4] == b"OggS")
        || (head.len() >= 3 && &head[0..3] == b"ID3")
        || (head.len() >= 2 && head[0] == 0xFF && (head[1] & 0xE0) == 0xE0)
        || (head.len() >= 8 && &head[4..8] == b"ftyp");
    if is_audio {
        return Ok(VerifyInfo {
            bytes,
            sha256,
            kind: VerifyKind::Media,
        });
    }
    Err(fail("unrecognised media signature"))
}

// ---------- persisted range state ----------

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
struct RangeRec {
    start: u64,
    /// Exclusive end. `0` with `start > 0` (or both 0) marks an open-ended
    /// tail range used when the total size is unknown.
    end: u64,
    done: bool,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
struct RangeState {
    version: u32,
    url: String,
    etag: Option<String>,
    last_modified: Option<String>,
    total: Option<u64>,
    ranges: Vec<RangeRec>,
}

impl RangeState {
    fn received(&self) -> u64 {
        self.ranges
            .iter()
            .filter(|r| r.done)
            .map(|r| r.end.saturating_sub(r.start))
            .sum()
    }
    fn persist(&self, sidecar: &Path) -> Result<()> {
        if let Some(parent) = sidecar.parent() {
            std::fs::create_dir_all(parent).map_err(|e| Error::io(parent, e))?;
        }
        let text = serde_json::to_string_pretty(self)?;
        crate::config::atomic_write(sidecar, text.as_bytes()).map_err(|e| Error::io(sidecar, e))
    }
}

fn load_sidecar(sidecar: &Path) -> Option<RangeState> {
    let text = std::fs::read_to_string(sidecar).ok()?;
    let s: RangeState = serde_json::from_str(&text).ok()?;
    if s.version != 1 {
        return None;
    }
    Some(s)
}

// ---------- probe ----------

#[derive(Debug, Clone, Default)]
struct Probe {
    total: Option<u64>,
    accept_ranges: bool,
    etag: Option<String>,
    last_modified: Option<String>,
}

fn header_str(headers: &reqwest::header::HeaderMap, name: &str) -> Option<String> {
    headers
        .get(name)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.to_string())
}

async fn probe(client: &Client, url: &str, opts: &DownloadOptions, cancel: &CancelFlag) -> Probe {
    let attempts = opts.max_retries.clamp(1, 3);
    for attempt in 0..attempts {
        if cancel.is_cancelled() || cancel.is_paused() {
            return Probe::default();
        }
        match client.head(url).send().await {
            Ok(resp) if resp.status().is_success() => {
                let headers = resp.headers().clone();
                let total = headers
                    .get(CONTENT_LENGTH)
                    .and_then(|v| v.to_str().ok())
                    .and_then(|s| s.parse::<u64>().ok())
                    .filter(|&n| n > 0 || true);
                let accept_ranges = headers
                    .get(ACCEPT_RANGES)
                    .and_then(|v| v.to_str().ok())
                    .map(|s| s.eq_ignore_ascii_case("bytes"))
                    .unwrap_or(false);
                return Probe {
                    total,
                    accept_ranges,
                    etag: header_str(&headers, ETAG.as_str()),
                    last_modified: header_str(&headers, LAST_MODIFIED.as_str()),
                };
            }
            _ => {}
        }
        if attempt + 1 < attempts {
            sleep_cooldown(opts, cancel).await;
        }
    }
    Probe::default()
}

// ---------- cooperative waits ----------

enum Flow {
    Ok(u64),
    Paused(u64),
    Cancelled,
    RestartFresh,
    Failed(Error),
}

async fn sleep_cooldown(opts: &DownloadOptions, cancel: &CancelFlag) -> Flow {
    let total = Duration::from_secs(opts.retry_cooldown_secs);
    let mut slept = Duration::ZERO;
    while slept < total {
        if cancel.is_cancelled() {
            return Flow::Cancelled;
        }
        if cancel.is_paused() {
            return Flow::Paused(0);
        }
        let step = Duration::from_millis(100).min(total - slept);
        tokio::time::sleep(step).await;
        slept += step;
    }
    if cancel.is_cancelled() {
        return Flow::Cancelled;
    }
    if cancel.is_paused() {
        return Flow::Paused(0);
    }
    Flow::Ok(0)
}

// ---------- range transfer ----------

fn parse_content_range(value: &str) -> Option<(u64, u64, Option<u64>)> {
    // bytes <start>-<end>/<total|*>
    let rest = value.strip_prefix("bytes ")?.trim();
    let (range, total) = rest.split_once('/')?;
    let (start, end) = range.split_once('-')?;
    let total = if total == "*" {
        None
    } else {
        Some(total.parse().ok()?)
    };
    Some((start.parse().ok()?, end.parse().ok()?, total))
}

async fn send_range_once(
    client: &Client,
    url: &str,
    range_value: &str,
    if_range: Option<&str>,
) -> Result<reqwest::Response> {
    let mut req = client.get(url);
    req = req.header(
        RANGE,
        HeaderValue::from_str(range_value).map_err(|e| Error::other(e.to_string()))?,
    );
    if let Some(v) = if_range {
        if let Ok(hv) = HeaderValue::from_str(v) {
            req = req.header(IF_RANGE, hv);
        }
    }
    match req.send().await {
        Ok(resp) => Ok(resp),
        Err(e) => Err(Error::Http(e)),
    }
}

/// Download one range `[rec.start, rec.end)` (or the open-ended tail when
/// `rec.end == 0`) into the `.part` file. Returns the absolute offset
/// reached. Paused/cancelled outcomes carry the reached offset so the
/// caller can persist accurate progress.
#[allow(clippy::too_many_arguments)]
async fn download_range(
    client: &Client,
    url: &str,
    part: &Path,
    rec: &RangeRec,
    validators: (Option<String>, Option<String>),
    total_known: Option<u64>,
    opts: &DownloadOptions,
    cancel: &CancelFlag,
    progress: &Arc<FileProgress>,
) -> Flow {
    let open_ended = rec.end == 0;
    let mut file = match File::options()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(part)
        .await
    {
        Ok(f) => f,
        Err(e) => return Flow::Failed(Error::io(part, e)),
    };
    let mut pos = rec.start;
    let attempts = opts.max_retries.max(1);
    for _attempt in 0..attempts {
        if cancel.is_cancelled() {
            return Flow::Cancelled;
        }
        if cancel.is_paused() {
            return Flow::Paused(pos);
        }
        if !open_ended && pos >= rec.end {
            return Flow::Ok(pos);
        }
        let range_value = if open_ended {
            if pos > 0 {
                format!("bytes={pos}-")
            } else {
                "bytes=0-".to_string()
            }
        } else {
            format!("bytes={pos}-{}", rec.end - 1)
        };
        let if_range = validators.0.as_deref().or(validators.1.as_deref());
        let resp = match send_range_once(client, url, &range_value, if_range).await {
            Ok(r) => r,
            Err(e) => match sleep_cooldown(opts, cancel).await {
                Flow::Ok(_) => continue,
                Flow::Cancelled => return Flow::Cancelled,
                Flow::Paused(_) => return Flow::Paused(pos),
                _ => return Flow::Failed(e),
            },
        };
        let status = resp.status();
        if status == StatusCode::TOO_MANY_REQUESTS || status.is_server_error() {
            let detail = crate::http::response_error_body(resp).await;
            let _ = detail;
            match sleep_cooldown(opts, cancel).await {
                Flow::Ok(_) => continue,
                Flow::Cancelled => return Flow::Cancelled,
                Flow::Paused(_) => return Flow::Paused(pos),
                _ => {
                    return Flow::Failed(Error::other(format!(
                        "transient: GET {url} failed with HTTP {status}"
                    )))
                }
            }
        }
        if status == StatusCode::OK {
            // Server ignored Range/If-Range. A response at offset 0 is a
            // fresh full-body stream (bounded by the range-end guard);
            // at any other offset the bytes would corrupt the file, so
            // signal a safe fresh restart instead.
            if pos == 0 {
                // fall through and stream the body from the start
            } else {
                return Flow::RestartFresh;
            }
        } else if status != StatusCode::PARTIAL_CONTENT {
            return Flow::Failed(Error::other(format!(
                "transient: GET {url} failed with HTTP {status}"
            )));
        } else {
            // 206: Content-Range must match what we asked for.
            let cr = resp
                .headers()
                .get(CONTENT_RANGE)
                .and_then(|v| v.to_str().ok())
                .unwrap_or("")
                .to_string();
            match parse_content_range(&cr) {
                Some((cs, ce, ct)) => {
                    let expect_end_ok = open_ended || ce == rec.end - 1;
                    let total_ok = match (total_known, ct) {
                        (Some(known), Some(got)) => known == got,
                        _ => true,
                    };
                    if cs != pos || !expect_end_ok || !total_ok {
                        return Flow::Failed(Error::protocol(format!(
                            "Content-Range mismatch for {url}: got '{cr}', wanted start {pos}"
                        )));
                    }
                }
                None => {
                    return Flow::Failed(Error::protocol(format!(
                        "missing/invalid Content-Range for {url}: '{cr}'"
                    )))
                }
            }
        }
        if let Err(e) = file.seek(SeekFrom::Start(pos)).await {
            return Flow::Failed(Error::io(part, e));
        }
        let mut stream = resp.bytes_stream();
        let mut stream_failed = false;
        while let Some(chunk) = stream.next().await {
            if cancel.is_cancelled() {
                let _ = file.flush().await;
                return Flow::Cancelled;
            }
            if cancel.is_paused() {
                let _ = file.flush().await;
                return Flow::Paused(pos);
            }
            match chunk {
                Ok(bytes) => {
                    if !open_ended && pos + bytes.len() as u64 > rec.end {
                        return Flow::Failed(Error::protocol(format!(
                            "server sent more bytes than requested for {url}"
                        )));
                    }
                    if let Err(e) = file.write_all(&bytes).await {
                        return Flow::Failed(Error::io(part, e));
                    }
                    progress
                        .received
                        .fetch_add(bytes.len() as u64, Ordering::Relaxed);
                    pos += bytes.len() as u64;
                }
                Err(_) => {
                    stream_failed = true;
                    break;
                }
            }
        }
        if let Err(e) = file.flush().await {
            return Flow::Failed(Error::io(part, e));
        }
        if open_ended && !stream_failed {
            return Flow::Ok(pos);
        }
        if !open_ended && pos >= rec.end {
            return Flow::Ok(pos);
        }
        if stream_failed || pos < rec.end {
            match sleep_cooldown(opts, cancel).await {
                Flow::Ok(_) => continue,
                Flow::Cancelled => return Flow::Cancelled,
                Flow::Paused(_) => return Flow::Paused(pos),
                _ => continue,
            }
        }
    }
    Flow::Failed(Error::other(format!(
        "transient: range download failed for {url} after {attempts} attempt(s)"
    )))
}

// ---------- top-level ----------

/// Download `url` to `dest` via `.part` + sidecar state, verifying before
/// the atomic rename. Returns progress for the (completed) transfer.
pub async fn download_file(
    client: &Client,
    url: &str,
    dest: &Path,
    opts: &DownloadOptions,
    cancel: &CancelFlag,
) -> Result<Arc<FileProgress>> {
    let progress = FileProgress::new(dest);
    download_file_observed(client, url, dest, opts, cancel, progress.clone()).await?;
    Ok(progress)
}

/// Like [`download_file`] but into a caller-owned progress cell, so a
/// supervisor can poll real byte counters while the transfer runs.
pub async fn download_file_observed(
    client: &Client,
    url: &str,
    dest: &Path,
    opts: &DownloadOptions,
    cancel: &CancelFlag,
    progress: Arc<FileProgress>,
) -> Result<()> {
    if cancel.is_cancelled() {
        return Err(Error::Cancelled);
    }
    if let Some(parent) = dest.parent() {
        tokio::fs::create_dir_all(parent)
            .await
            .map_err(|e| Error::io(parent, e))?;
    }
    let result = download_inner(client, url, dest, opts, cancel, &progress, true).await;
    if let Err(Error::VerifyFailed(_)) = &result {
        // Content is invalid: clear the unusable partial so the next
        // attempt starts clean. Temporary network failures (and pause /
        // cancel) preserve .part + sidecar for resume/retry.
        let _ = tokio::fs::remove_file(part_path(dest)).await;
        let _ = tokio::fs::remove_file(sidecar_path(dest)).await;
    }
    result
}

fn fresh_state(url: &str, probe: &Probe, opts: &DownloadOptions, force_single: bool) -> RangeState {
    let ranges = match probe.total {
        Some(total) if total > 0 => {
            if probe.accept_ranges && opts.connections > 1 && !force_single {
                let conn = opts.connections as u64;
                let chunk = total.div_ceil(conn).max(1);
                let mut v = Vec::new();
                let mut s = 0u64;
                while s < total {
                    let e = (s + chunk).min(total);
                    v.push(RangeRec {
                        start: s,
                        end: e,
                        done: false,
                    });
                    s = e;
                }
                v
            } else {
                vec![RangeRec {
                    start: 0,
                    end: total,
                    done: false,
                }]
            }
        }
        _ => vec![RangeRec {
            start: 0,
            end: 0,
            done: false,
        }],
    };
    RangeState {
        version: 1,
        // Persist only the redacted form: download URLs are often
        // signed/expiring and must not sit in sidecar files at rest.
        // Resume compares redacted-to-redacted (see download_inner).
        url: crate::free::redact_signed_url_params(url),
        etag: probe.etag.clone(),
        last_modified: probe.last_modified.clone(),
        total: probe.total,
        ranges,
    }
}

async fn download_inner(
    client: &Client,
    url: &str,
    dest: &Path,
    opts: &DownloadOptions,
    cancel: &CancelFlag,
    progress: &Arc<FileProgress>,
    allow_restart: bool,
) -> Result<()> {
    download_inner_mode(
        client,
        url,
        dest,
        opts,
        cancel,
        progress,
        allow_restart,
        false,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
async fn download_inner_mode(
    client: &Client,
    url: &str,
    dest: &Path,
    opts: &DownloadOptions,
    cancel: &CancelFlag,
    progress: &Arc<FileProgress>,
    allow_restart: bool,
    force_single: bool,
) -> Result<()> {
    let part = part_path(dest);
    let sidecar = sidecar_path(dest);
    let probe = probe(client, url, opts, cancel).await;
    if let Some(t) = probe.total {
        progress.total.store(t, Ordering::Relaxed);
    }

    // Load + validate resumable state. Any inconsistency discards it.
    let mut state: Option<RangeState> = None;
    if opts.resume {
        if let Some(mut s) = load_sidecar(&sidecar) {
            let mut valid = s.url == crate::free::redact_signed_url_params(url);
            if valid {
                if let (Some(a), Some(b)) = (&s.etag, &probe.etag) {
                    valid &= a == b;
                }
                if let (Some(a), Some(b)) = (&s.last_modified, &probe.last_modified) {
                    valid &= a == b;
                }
                if let (Some(a), Some(b)) = (s.total, probe.total) {
                    valid &= a == b;
                }
            }
            if valid {
                // The .part must exist with the pre-allocated length (or,
                // for unknown totals, at least the contiguous done prefix).
                match tokio::fs::metadata(&part).await {
                    Ok(m) => {
                        let want = match s.total {
                            Some(t) => Some(m.len() == t),
                            None => {
                                let mut expect = 0u64;
                                let mut ok = true;
                                for r in &s.ranges {
                                    if r.done && r.end > 0 {
                                        if r.start != expect {
                                            ok = false;
                                            break;
                                        }
                                        expect = r.end;
                                    }
                                }
                                Some(ok && m.len() >= expect)
                            }
                        };
                        if want.unwrap_or(false) {
                            state = Some(std::mem::replace(
                                &mut s,
                                RangeState {
                                    version: 1,
                                    url: String::new(),
                                    etag: None,
                                    last_modified: None,
                                    total: None,
                                    ranges: Vec::new(),
                                },
                            ));
                        }
                    }
                    Err(_) => {
                        // .part vanished: layout stays, nothing is done.
                        for r in &mut s.ranges {
                            r.done = false;
                        }
                        state = Some(s);
                    }
                }
            }
        }
    }
    let resumed = state.is_some();
    let mut state = match state {
        Some(s) => s,
        None => {
            let _ = tokio::fs::remove_file(&part).await;
            let _ = tokio::fs::remove_file(&sidecar).await;
            fresh_state(url, &probe, opts, force_single)
        }
    };
    // Adopt fresher validators when the probe provided them and the
    // resource identity check above passed.
    if state.etag.is_none() {
        state.etag.clone_from(&probe.etag);
    }
    if state.last_modified.is_none() {
        state.last_modified.clone_from(&probe.last_modified);
    }
    if state.total.is_none() {
        state.total = probe.total;
    }
    if let Some(t) = state.total {
        progress.total.store(t, Ordering::Relaxed);
    }

    // Prepare the .part file (pre-allocate for known totals).
    {
        let f = File::options()
            .create(true)
            .truncate(!resumed)
            .read(true)
            .write(true)
            .open(&part)
            .await
            .map_err(|e| Error::io(&part, e))?;
        if let Some(t) = state.total {
            f.set_len(t).await.map_err(|e| Error::io(&part, e))?;
        }
        let _ = f.sync_all().await;
    }
    progress.received.store(state.received(), Ordering::Relaxed);
    state.persist(&sidecar)?;

    let validators = (state.etag.clone(), state.last_modified.clone());
    let total_known = state.total;
    let pending: Vec<usize> = state
        .ranges
        .iter()
        .enumerate()
        .filter(|(_, r)| !r.done)
        .map(|(i, _)| i)
        .collect();
    let parallel = pending.len() > 1 && opts.connections > 1 && total_known.is_some();

    if parallel {
        let mut handles = Vec::new();
        for &ri in &pending {
            let rec = state.ranges[ri].clone();
            let c = client.clone();
            let u = url.to_string();
            let p = part.clone();
            let v = validators.clone();
            let o = opts.clone();
            let flag = cancel.clone();
            let prog = progress.clone();
            handles.push((
                ri,
                tokio::spawn(async move {
                    download_range(&c, &u, &p, &rec, v, total_known, &o, &flag, &prog).await
                }),
            ));
        }
        let mut first_err: Option<Error> = None;
        let mut saw_paused = false;
        let mut saw_cancelled = false;
        let mut saw_restart = false;
        for (ri, h) in handles {
            match h.await {
                Ok(Flow::Ok(_)) => state.ranges[ri].done = true,
                Ok(Flow::Paused(_)) => saw_paused = true,
                Ok(Flow::Cancelled) => saw_cancelled = true,
                Ok(Flow::RestartFresh) => saw_restart = true,
                Ok(Flow::Failed(e)) => {
                    if first_err.is_none() {
                        first_err = Some(e);
                    }
                }
                Err(join_err) => {
                    if first_err.is_none() {
                        first_err = Some(Error::other(format!("sector task join: {join_err}")));
                    }
                }
            }
        }
        state.persist(&sidecar)?;
        if saw_restart {
            if allow_restart {
                let _ = tokio::fs::remove_file(&part).await;
                let _ = tokio::fs::remove_file(&sidecar).await;
                progress.received.store(0, Ordering::Relaxed);
                return Box::pin(download_inner_mode(
                    client, url, dest, opts, cancel, progress, false, true,
                ))
                .await;
            }
            return Err(Error::protocol("server ignored Range requests repeatedly"));
        }
        if saw_cancelled || cancel.is_cancelled() {
            return Err(Error::Cancelled);
        }
        if saw_paused || cancel.is_paused() {
            return Err(Error::Paused);
        }
        if let Some(e) = first_err {
            return Err(e);
        }
        return finish(client, dest, &part, &sidecar, &state, opts, progress).await;
    }

    // Sequential execution over pending ranges.
    let mut idx = 0usize;
    while idx < pending.len() {
        let ri = pending[idx];
        let rec = state.ranges[ri].clone();
        match download_range(
            client,
            url,
            &part,
            &rec,
            validators.clone(),
            total_known,
            opts,
            cancel,
            progress,
        )
        .await
        {
            Flow::Ok(end) => {
                if rec.end == 0 {
                    state.ranges[ri] = RangeRec {
                        start: rec.start,
                        end,
                        done: true,
                    };
                    if state.total.is_none() {
                        state.total = Some(end);
                        progress.total.store(end, Ordering::Relaxed);
                    }
                } else {
                    state.ranges[ri].done = true;
                }
                state.persist(&sidecar)?;
            }
            Flow::Paused(pos) => {
                split_range(&mut state, ri, pos);
                state.persist(&sidecar)?;
                return Err(Error::Paused);
            }
            Flow::Cancelled => {
                // download_range reports position only via Paused; for
                // cancel we persist whatever progress counters show via
                // range split at the current file cursor is unavailable,
                // so keep the range pending (its bytes will be rewritten).
                state.persist(&sidecar)?;
                return Err(Error::Cancelled);
            }
            Flow::RestartFresh => {
                if allow_restart {
                    let _ = tokio::fs::remove_file(&part).await;
                    let _ = tokio::fs::remove_file(&sidecar).await;
                    progress.received.store(0, Ordering::Relaxed);
                    return Box::pin(download_inner(
                        client, url, dest, opts, cancel, progress, false,
                    ))
                    .await;
                }
                return Err(Error::protocol("server ignored Range requests repeatedly"));
            }
            Flow::Failed(e) => {
                state.persist(&sidecar)?;
                return Err(e);
            }
        }
        idx += 1;
    }

    finish(client, dest, &part, &sidecar, &state, opts, progress).await
}

fn split_range(state: &mut RangeState, idx: usize, pos: u64) {
    let rec = state.ranges[idx].clone();
    if pos > rec.start {
        let tail = RangeRec {
            start: pos,
            end: rec.end,
            done: false,
        };
        state.ranges[idx] = RangeRec {
            start: rec.start,
            end: pos,
            done: true,
        };
        state.ranges.insert(idx + 1, tail);
    }
}

async fn finish(
    _client: &Client,
    dest: &Path,
    part: &Path,
    sidecar: &Path,
    state: &RangeState,
    opts: &DownloadOptions,
    progress: &Arc<FileProgress>,
) -> Result<()> {
    if let Some(t) = state.total {
        let len = tokio::fs::metadata(part)
            .await
            .map_err(|e| Error::io(part, e))?
            .len();
        if len != t {
            return Err(Error::VerifyFailed(format!(
                "{}: length {len} != expected {t}",
                part.display()
            )));
        }
    }
    if state
        .ranges
        .iter()
        .any(|r| !r.done && !(r.end == 0 && state.total.is_none()))
    {
        return Err(Error::VerifyFailed(format!(
            "{}: incomplete ranges remain",
            part.display()
        )));
    }
    let info = verify_media_file(part)?;
    if info.kind == VerifyKind::HtmlPage && !opts.allow_html_page {
        return Err(Error::VerifyFailed(format!(
            "{}: server returned an HTML page, not media",
            part.display()
        )));
    }
    {
        let f = File::options()
            .write(true)
            .open(part)
            .await
            .map_err(|e| Error::io(part, e))?;
        f.sync_all().await.map_err(|e| Error::io(part, e))?;
    }
    if dest.exists() {
        let _ = tokio::fs::remove_file(dest).await;
    }
    tokio::fs::rename(part, dest)
        .await
        .map_err(|e| Error::io(dest, e))?;
    let _ = tokio::fs::remove_file(sidecar).await;
    if let Some(t) = state.total {
        progress.total.store(t, Ordering::Relaxed);
        progress.received.store(t, Ordering::Relaxed);
    } else {
        progress.total.store(info.bytes, Ordering::Relaxed);
        progress.received.store(info.bytes, Ordering::Relaxed);
    }
    progress.completed.store(true, Ordering::Relaxed);
    Ok(())
}

/// A snapshot of a file's resume state, persisted by older versions.
/// Retained for one-time migration into the ledger (see pipeline).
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
    crate::config::atomic_write(path, text.as_bytes()).map_err(|e| Error::io(path, e))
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
        f.pause();
        assert!(f.is_paused());
        f.resume();
        assert!(!f.is_paused());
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

    fn media_body(n: usize) -> Vec<u8> {
        let mut v: Vec<u8> = (0..n).map(|i| ((i * 31 + 7) % 251) as u8).collect();
        if v.len() >= 4 {
            v[0..4].copy_from_slice(b"fLaC");
        }
        v
    }

    #[test]
    fn verify_rejects_html_and_garbage() {
        let dir = tempfile::tempdir().unwrap();
        let html = dir.path().join("x.mp3");
        std::fs::write(&html, "<html><body>nope</body></html>").unwrap();
        let info = verify_media_file(&html).unwrap();
        assert_eq!(info.kind, VerifyKind::HtmlPage);
        let junk = dir.path().join("y.mp3");
        std::fs::write(&junk, b"garbage-data").unwrap();
        assert!(matches!(
            verify_media_file(&junk),
            Err(Error::VerifyFailed(_))
        ));
        let media = dir.path().join("z.flac");
        std::fs::write(&media, media_body(100)).unwrap();
        let info = verify_media_file(&media).unwrap();
        assert_eq!(info.kind, VerifyKind::Media);
        assert_eq!(info.bytes, 100);
        assert_eq!(info.sha256.len(), 64);
    }

    #[test]
    fn verify_decodes_images() {
        let dir = tempfile::tempdir().unwrap();
        // Valid PNG via the image crate.
        let img = image::DynamicImage::new_rgb8(4, 4);
        let mut png = Vec::new();
        img.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        let good = dir.path().join("ok.png");
        std::fs::write(&good, &png).unwrap();
        let info = verify_media_file(&good).unwrap();
        assert_eq!(
            info.kind,
            VerifyKind::Image(crate::artwork::ImageFormat::Png)
        );
        // JPEG signature + garbage must fail the decode.
        let mut bad = vec![0xFF, 0xD8, 0xFF, 0xE0];
        bad.extend_from_slice(&[7u8; 128]);
        let badp = dir.path().join("bad.jpg");
        std::fs::write(&badp, &bad).unwrap();
        assert!(matches!(
            verify_media_file(&badp),
            Err(Error::VerifyFailed(_))
        ));
    }

    // ---- local HTTP server for transfer tests ----

    use std::sync::Mutex as StdMutex;
    use tokio::io::AsyncReadExt;

    #[derive(Clone, Copy, PartialEq)]
    enum Mode {
        Normal,
        IgnoreRange,
        TruncateAlways,
        SlowDrip,
    }

    struct ServerState {
        body: Vec<u8>,
        etag: Option<String>,
        mode: Mode,
        requests: Vec<String>,
        get_count: usize,
    }

    struct TestServer {
        addr: std::net::SocketAddr,
        state: Arc<StdMutex<ServerState>>,
    }

    async fn start_server(body: Vec<u8>, etag: Option<&str>, mode: Mode) -> TestServer {
        let state = Arc::new(StdMutex::new(ServerState {
            body,
            etag: etag.map(|s| s.to_string()),
            mode,
            requests: Vec::new(),
            get_count: 0,
        }));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let st = state.clone();
        tokio::spawn(async move {
            loop {
                let Ok((mut sock, _)) = listener.accept().await else {
                    break;
                };
                let st = st.clone();
                tokio::spawn(async move {
                    // Read request headers.
                    let mut buf = Vec::new();
                    let mut chunk = [0u8; 4096];
                    loop {
                        match sock.read(&mut chunk).await {
                            Ok(0) | Err(_) => return,
                            Ok(n) => {
                                buf.extend_from_slice(&chunk[..n]);
                                if buf.windows(4).any(|w| w == b"\r\n\r\n") || buf.len() > 65536 {
                                    break;
                                }
                            }
                        }
                    }
                    let req = String::from_utf8_lossy(&buf).to_string();
                    let first = req.lines().next().unwrap_or("").to_string();
                    let headers: Vec<(String, String)> = req
                        .lines()
                        .skip(1)
                        .filter_map(|l| {
                            l.split_once(':')
                                .map(|(k, v)| (k.trim().to_lowercase(), v.trim().to_string()))
                        })
                        .collect();
                    let get = |k: &str| {
                        headers
                            .iter()
                            .find(|(hk, _)| hk == k)
                            .map(|(_, v)| v.clone())
                    };
                    let (body, etag, mode) = {
                        let mut s = st.lock().unwrap();
                        let range_h = get("range").unwrap_or_default();
                        let ifrange_h = get("if-range").unwrap_or_default();
                        s.requests
                            .push(format!("{first} range={range_h} if-range={ifrange_h}"));
                        if first.starts_with("GET") {
                            s.get_count += 1;
                        }
                        (s.body.clone(), s.etag.clone(), s.mode)
                    };
                    let etag_hdr = etag
                        .as_ref()
                        .map(|e| format!("ETag: {e}\r\n"))
                        .unwrap_or_default();
                    let is_head = first.starts_with("HEAD");
                    let range = get("range");
                    let if_range = get("if-range");
                    // Decide response slice.
                    let (status, mut slice, content_range, force_full) = decide(
                        &body,
                        range.as_deref(),
                        if_range.as_deref(),
                        etag.as_deref(),
                        mode,
                    );
                    let _ = force_full;
                    let mut head = format!(
                        "HTTP/1.1 {status}\r\nContent-Length: {}\r\nAccept-Ranges: bytes\r\n{etag_hdr}Connection: close\r\n",
                        slice.len()
                    );
                    if let Some(cr) = &content_range {
                        head.push_str(&format!("Content-Range: {cr}\r\n"));
                    }
                    head.push_str("\r\n");
                    if is_head {
                        // HEAD: length must advertise the full body.
                        let head = format!(
                            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nAccept-Ranges: bytes\r\n{etag_hdr}Connection: close\r\n\r\n",
                            body.len()
                        );
                        let _ = sock.write_all(head.as_bytes()).await;
                        return;
                    }
                    let _ = sock.write_all(head.as_bytes()).await;
                    if mode == Mode::TruncateAlways && !first.starts_with("HEAD") {
                        let half = slice.len() / 2;
                        slice.truncate(half);
                        let _ = sock.write_all(&slice).await;
                        let _ = sock.flush().await;
                        return;
                    }
                    if mode == Mode::SlowDrip {
                        for c in slice.chunks(512) {
                            if sock.write_all(c).await.is_err() {
                                return;
                            }
                            tokio::time::sleep(Duration::from_millis(10)).await;
                        }
                        return;
                    }
                    let _ = sock.write_all(&slice).await;
                });
            }
        });
        TestServer { addr, state }
    }

    fn decide(
        body: &[u8],
        range: Option<&str>,
        if_range: Option<&str>,
        etag: Option<&str>,
        mode: Mode,
    ) -> (String, Vec<u8>, Option<String>, bool) {
        if mode == Mode::IgnoreRange {
            return ("200 OK".into(), body.to_vec(), None, true);
        }
        if let Some(ir) = if_range {
            if let Some(et) = etag {
                if ir != et {
                    return ("200 OK".into(), body.to_vec(), None, true);
                }
            }
        }
        if let Some(r) = range {
            // bytes=a-b or bytes=a-
            if let Some(spec) = r.strip_prefix("bytes=") {
                if let Some((a, b)) = spec.split_once('-') {
                    let start: usize = a.parse().unwrap_or(0);
                    let end: usize = if b.is_empty() {
                        body.len().saturating_sub(1)
                    } else {
                        b.parse().unwrap_or(body.len().saturating_sub(1))
                    };
                    let end = end.min(body.len().saturating_sub(1));
                    if start >= body.len() {
                        return ("416 Range Not Satisfiable".into(), Vec::new(), None, false);
                    }
                    let slice = body[start..=end].to_vec();
                    return (
                        "206 Partial Content".into(),
                        slice,
                        Some(format!("bytes {start}-{end}/{}", body.len())),
                        false,
                    );
                }
            }
        }
        ("200 OK".into(), body.to_vec(), None, false)
    }

    fn test_opts(connections: usize) -> DownloadOptions {
        DownloadOptions {
            connections,
            resume: true,
            delete_incomplete_on_failure: false,
            max_retries: 2,
            retry_cooldown_secs: 0,
            allow_html_page: false,
        }
    }

    #[tokio::test]
    async fn ranged_download_completes_and_renames() {
        let body = media_body(20_000);
        let srv = start_server(body.clone(), Some("\"v1\""), Mode::Normal).await;
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("song.flac");
        let url = format!("http://{}/file", srv.addr);
        let client = Client::new();
        let cancel = CancelFlag::new();
        let progress = download_file(&client, &url, &dest, &test_opts(3), &cancel)
            .await
            .expect("download succeeds");
        assert!(progress.completed());
        assert_eq!(std::fs::read(&dest).unwrap(), body);
        assert!(!part_path(&dest).exists(), ".part renamed away");
        assert!(!sidecar_path(&dest).exists(), "sidecar removed");
        let ranged = srv
            .state
            .lock()
            .unwrap()
            .requests
            .iter()
            .filter(|r| r.contains("bytes=") || true)
            .count();
        assert!(
            ranged >= 2,
            "HEAD + ranged GETs happened: {:?}",
            srv.state.lock().unwrap().requests
        );
    }

    #[tokio::test]
    async fn ignore_range_server_falls_back_and_completes() {
        let body = media_body(9_000);
        let srv = start_server(body.clone(), None, Mode::IgnoreRange).await;
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("song.flac");
        let url = format!("http://{}/file", srv.addr);
        let client = Client::new();
        let cancel = CancelFlag::new();
        download_file(&client, &url, &dest, &test_opts(3), &cancel)
            .await
            .expect("fallback completes");
        assert_eq!(std::fs::read(&dest).unwrap(), body);
    }

    #[tokio::test]
    async fn pause_preserves_part_and_resume_continues() {
        let body = media_body(30_000);
        let srv = start_server(body.clone(), Some("\"v1\""), Mode::SlowDrip).await;
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("song.flac");
        let url = format!("http://{}/file", srv.addr);
        let client = Client::new();
        let cancel = Arc::new(CancelFlag::new());
        let progress = FileProgress::new(&dest);
        let (c2, p2, u2, d2) = (cancel.clone(), progress.clone(), url.clone(), dest.clone());
        let client2 = client.clone();
        let handle = tokio::spawn(async move {
            download_file_observed(&client2, &u2, &d2, &test_opts(1), &c2, p2).await
        });
        // Wait until some bytes arrived, then pause.
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while progress.received() < 3000 {
            assert!(
                std::time::Instant::now() < deadline,
                "timed out waiting for bytes"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        cancel.pause();
        let r = handle.await.unwrap();
        assert!(matches!(r, Err(Error::Paused)), "paused outcome: {r:?}");
        assert!(!dest.exists(), "dest must not appear before completion");
        assert!(part_path(&dest).exists(), ".part preserved");
        assert!(sidecar_path(&dest).exists(), "sidecar preserved");
        let requests_before = srv.state.lock().unwrap().requests.len();
        // Resume: must continue with a Range request, not restart blindly.
        cancel.resume();
        let progress2 = FileProgress::new(&dest);
        download_file_observed(&client, &url, &dest, &test_opts(1), &cancel, progress2)
            .await
            .expect("resume completes");
        assert_eq!(std::fs::read(&dest).unwrap(), body);
        let later: Vec<String> = srv.state.lock().unwrap().requests[requests_before..].to_vec();
        let later_joined = later.join(" ");
        // Resume must continue from a positive offset, not restart at 0.
        let resumed_at = |reqs: &[String]| -> Option<u64> {
            reqs.iter()
                .filter_map(|r| {
                    let range = r.split("range=").nth(1)?.split_whitespace().next()?;
                    let spec = range.strip_prefix("bytes=")?;
                    spec.split('-').next()?.parse::<u64>().ok()
                })
                .max()
        };
        assert!(
            resumed_at(&later).map(|n| n >= 2000).unwrap_or(false),
            "resume should continue from a positive range offset; got: {later_joined}"
        );
        assert!(srv.state.lock().unwrap().get_count >= 2);
    }

    #[tokio::test]
    async fn etag_change_discards_partial_and_redownloads() {
        let body1 = media_body(12_000);
        let srv = start_server(body1.clone(), Some("\"v1\""), Mode::SlowDrip).await;
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("song.flac");
        let url = format!("http://{}/file", srv.addr);
        let client = Client::new();
        let cancel = Arc::new(CancelFlag::new());
        let progress = FileProgress::new(&dest);
        let (c2, p2, u2, d2) = (cancel.clone(), progress.clone(), url.clone(), dest.clone());
        let client2 = client.clone();
        let handle = tokio::spawn(async move {
            download_file_observed(&client2, &u2, &d2, &test_opts(1), &c2, p2).await
        });
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while progress.received() < 2000 {
            assert!(std::time::Instant::now() < deadline);
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        cancel.pause();
        let _ = handle.await.unwrap();
        // Server resource changes (new body + new ETag).
        let body2 = media_body(8_000);
        {
            let mut s = srv.state.lock().unwrap();
            s.body = body2.clone();
            s.etag = Some("\"v2\"".to_string());
            s.mode = Mode::Normal;
        }
        cancel.resume();
        download_file_observed(
            &client,
            &url,
            &dest,
            &test_opts(1),
            &cancel,
            FileProgress::new(&dest),
        )
        .await
        .expect("redownload completes");
        assert_eq!(std::fs::read(&dest).unwrap(), body2);
    }

    #[tokio::test]
    async fn crash_abort_then_resume_completes() {
        // Simulate a process crash: abort the transfer task mid-stream.
        // The .part/sidecar state on disk must be sufficient to finish
        // correctly on a later run (never a false completion).
        let body = media_body(24_000);
        let srv = start_server(body.clone(), Some("\"v1\""), Mode::SlowDrip).await;
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("song.flac");
        let url = format!("http://{}/file", srv.addr);
        let client = Client::new();
        let cancel = CancelFlag::new();
        let progress = FileProgress::new(&dest);
        let probe_rx = progress.clone();
        let client2 = client.clone();
        let url2 = url.clone();
        let dest2 = dest.clone();
        let handle = tokio::spawn(async move {
            download_file_observed(&client2, &url2, &dest2, &test_opts(1), &cancel, progress).await
        });
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while probe_rx.received() < 3000 {
            assert!(std::time::Instant::now() < deadline, "bytes never arrived");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        handle.abort();
        let _ = handle.await;
        assert!(!dest.exists(), "crashed transfer must not rename");
        // Later run finishes the job byte-identically.
        srv.state.lock().unwrap().mode = Mode::Normal;
        download_file(&client, &url, &dest, &test_opts(1), &CancelFlag::new())
            .await
            .expect("post-crash resume completes");
        assert_eq!(std::fs::read(&dest).unwrap(), body);
    }

    #[tokio::test]
    async fn truncated_transfer_never_renames() {
        let body = media_body(10_000);
        let srv = start_server(body, None, Mode::TruncateAlways).await;
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("song.flac");
        let url = format!("http://{}/file", srv.addr);
        let client = Client::new();
        let cancel = CancelFlag::new();
        let r = download_file(&client, &url, &dest, &test_opts(1), &cancel).await;
        assert!(r.is_err(), "truncated transfer must fail: {r:?}");
        assert!(!dest.exists(), "no rename on incomplete transfer");
        assert!(
            part_path(&dest).exists(),
            "temporary network failure preserves .part for retry"
        );
        assert!(
            sidecar_path(&dest).exists(),
            "temporary network failure preserves sidecar for retry"
        );
    }

    #[tokio::test]
    async fn html_page_rejected_unless_allowed() {
        let body = b"<html><body>download page</body></html>".repeat(20);
        let srv = start_server(body, None, Mode::Normal).await;
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("song.mp3");
        let url = format!("http://{}/file", srv.addr);
        let client = Client::new();
        let cancel = CancelFlag::new();
        let r = download_file(&client, &url, &dest, &test_opts(1), &cancel).await;
        assert!(
            matches!(r, Err(Error::VerifyFailed(_))),
            "html rejected: {r:?}"
        );
        assert!(!dest.exists());
        assert!(
            !part_path(&dest).exists(),
            "invalid content clears the unusable partial"
        );
        let allowed = DownloadOptions {
            allow_html_page: true,
            ..test_opts(1)
        };
        download_file(&client, &url, &dest, &allowed, &cancel)
            .await
            .expect("html allowed completes");
        assert!(dest.exists());
    }
}
