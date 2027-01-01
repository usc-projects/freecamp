//! The download pipeline (orchestrator).
//!
//! This is the "mechanics" layer that ties everything together:
//!
//! ```text
//! urls ──▶ fetch/parse ──▶ jobs (albums/tracks) ──▶ for each job:
//!            resolve download URL (free flow or 128k stream)
//!            download (multi-connection, resumable)
//!            unpack ZIP if needed
//!            write tags + info.txt
//!            download artwork (signature-typed)
//!         ──▶ progress events + persisted resume state
//! ```
//!
//! Freecamp is UI-agnostic: progress flows through a [`ProgressReporter`] trait
//! (the CLI prints lines, the GUI forwards over a channel). Cancellation is
//! cooperative via [`CancelFlag`]; completed files are persisted so a later run
//! resumes.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use reqwest::Client;

use crate::archive;
use crate::artwork::{self, artwork_url, ArtworkSize, ImageFormat};
use crate::bandcamp::page::{parse_album_page, AlbumPage};
use crate::bandcamp::url::{classify_url, UrlKind};
use crate::config::Settings;
use crate::download::{
    download_file_observed, load_resume, part_path, verify_media_file, CancelFlag, DownloadOptions,
    FileProgress,
};
use crate::error::{Error, Result};
use crate::free::{self, resolve_free_download_url, FreeOptions};
use crate::info;
use crate::ledger::{JobSeed, JobState, Ledger};
use crate::mail;
use crate::model::{Album, Release, Track};
use crate::pattern::{self, Context};
use crate::tags::TagData;

/// Stable identity for progress events: release (canonical page URL),
/// track (`#<number>` within the release, empty = release-level), and
/// whether the transfer is artwork. GUI rows match on this — never on
/// destination paths or titles when a key is present.
#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct ProgressKey {
    pub release: String,
    pub track: String,
    pub artwork: bool,
}

impl ProgressKey {
    pub fn new(release: impl Into<String>, track: impl Into<String>, artwork: bool) -> Self {
        Self {
            release: release.into(),
            track: track.into(),
            artwork,
        }
    }
    pub fn for_track(release: &str, number: u32) -> Self {
        Self::new(release.to_string(), format!("#{number}"), false)
    }
}

/// Progress events emitted by the pipeline.
#[derive(Debug, Clone, serde::Serialize)]
pub enum Progress {
    /// A URL was classified.
    Url {
        input: String,
        kind: String,
        notes: Vec<String>,
    },
    /// A release was discovered.
    Discovered {
        title: String,
        artist: String,
        tracks: usize,
        is_free: bool,
    },
    /// Started resolving a download link.
    Resolving { title: String },
    /// Started downloading a file.
    Downloading { name: String },
    /// Real byte progress for a transfer (throttled).
    Bytes {
        key: ProgressKey,
        name: String,
        received: u64,
        total: u64,
    },
    /// Measured audio properties of a completed file (Stage 3D).
    TrackQuality {
        key: ProgressKey,
        sample_rate_hz: Option<u32>,
        bit_depth: Option<u8>,
        format: String,
        sample_rate_source: crate::model::QualitySource,
        bit_depth_source: crate::model::QualitySource,
    },
    /// A job's lifecycle state changed.
    StateChanged { title: String, state: String },
    /// A transfer finished. `key.artwork` distinguishes cover downloads
    /// from track media (artwork must never count as a completed track).
    Done { key: ProgressKey, name: String },
    /// A release finished (stable release identity, never title-only).
    ReleaseDone {
        release_key: String,
        title: String,
        files: usize,
    },
    /// A log line.
    Log { level: LogLevel, message: String },
    /// A per-job failure (others continue).
    Failed {
        release_key: String,
        title: String,
        message: String,
    },
    /// Run finished.
    Finished { jobs: usize, files: usize },
}

/// Severity for [`Progress::Log`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub enum LogLevel {
    Info,
    Warn,
    Error,
}

/// A sink for progress events. Cheap to share.
pub trait ProgressReporter: Send + Sync {
    fn report(&self, ev: Progress);
}

/// A no-op reporter.
#[derive(Clone, Copy, Default)]
pub struct NullReporter;
impl ProgressReporter for NullReporter {
    fn report(&self, _ev: Progress) {}
}

/// A reporter that forwards events through a closure (e.g. a channel sender).
pub struct FnReporter<F>
where
    F: Fn(Progress) + Send + Sync,
{
    f: F,
}
impl<F> FnReporter<F>
where
    F: Fn(Progress) + Send + Sync,
{
    pub fn new(f: F) -> Self {
        Self { f }
    }
}
impl<F> ProgressReporter for FnReporter<F>
where
    F: Fn(Progress) + Send + Sync,
{
    fn report(&self, ev: Progress) {
        (self.f)(ev);
    }
}

/// Options for a pipeline run.
#[derive(Debug, Clone)]
pub struct RunOptions {
    pub settings: Settings,
    pub free: FreeOptions,
    /// Root directory for downloads.
    pub out_dir: PathBuf,
    /// Legacy resume-state file (read once to seed the ledger).
    pub state_file: PathBuf,
    /// Durable download ledger (deduplication + work history).
    pub ledger: Option<Arc<Ledger>>,
}

impl Default for RunOptions {
    fn default() -> Self {
        Self {
            settings: Settings::default(),
            free: FreeOptions::default(),
            out_dir: PathBuf::from("."),
            state_file: PathBuf::from(".freecamp-state.json"),
            ledger: None,
        }
    }
}

/// One requested unit of work for [`Pipeline::run_items`].
#[derive(Debug, Clone)]
pub struct JobRequest {
    pub url: String,
    /// Restrict an album job to these track numbers (None = all tracks).
    pub only_tracks: Option<Vec<u32>>,
}

/// A unit of work: one album (with tracks) or a standalone track.
#[derive(Debug, Clone)]
enum Job {
    Album(Album),
    Track(Track),
    Download { title: String, page_url: String },
}

impl Job {
    fn title(&self) -> &str {
        match self {
            Job::Album(a) => &a.title,
            Job::Track(t) => &t.title,
            Job::Download { title, .. } => title,
        }
    }

    /// Stable identity of the job's release (canonical page URL).
    fn source_key(&self) -> String {
        match self {
            Job::Album(a) => a.url.clone(),
            Job::Track(t) => t.extra.get("page_url").cloned().unwrap_or_default(),
            Job::Download { page_url, .. } => page_url.clone(),
        }
    }
}

/// The orchestrator. Cheaply cloneable (all fields are `Arc`), so clones can be
/// moved into spawned tasks.
#[derive(Clone)]
pub struct Pipeline {
    client: Client,
    opts: Arc<RunOptions>,
    cancel: Arc<CancelFlag>,
    reporter: Arc<dyn ProgressReporter>,
    mailbox: mail::SharedMailbox,
}

impl Pipeline {
    pub fn new(client: Client, opts: RunOptions, reporter: Arc<dyn ProgressReporter>) -> Self {
        let mailbox =
            mail::SharedMailbox::new(client.clone(), opts.settings.free.mail_providers.clone());
        Self {
            client,
            opts: Arc::new(opts),
            cancel: Arc::new(CancelFlag::new()),
            reporter,
            mailbox,
        }
    }

    pub fn cancel(&self) {
        self.cancel.cancel();
    }

    /// Pause all transfers cooperatively (queue and partials preserved).
    pub fn pause(&self) {
        self.cancel.pause();
    }

    /// Resume paused transfers.
    pub fn resume(&self) {
        self.cancel.resume();
    }

    /// The shared control flag (worker Pause/Resume registration).
    pub fn control_flag(&self) -> Arc<CancelFlag> {
        self.cancel.clone()
    }

    async fn wait_if_paused(&self) {
        while self.cancel.is_paused() && !self.cancel.is_cancelled() {
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }
    }

    fn ledger(&self) -> Option<&Ledger> {
        self.opts.ledger.as_deref()
    }

    fn configured_format(&self) -> String {
        let f = self.opts.settings.free.format.trim();
        if f.is_empty() {
            "FLAC".to_string()
        } else {
            f.to_string()
        }
    }

    /// Spawn a throttled reporter forwarding real byte counters.
    fn spawn_bytes_reporter(
        &self,
        progress: Arc<FileProgress>,
        name: String,
        key: ProgressKey,
    ) -> tokio::task::AbortHandle {
        let reporter = self.reporter.clone();
        tokio::spawn(async move {
            let mut last: Option<(u64, u64)> = None;
            loop {
                let cur = (progress.received(), progress.total());
                if last != Some(cur) {
                    reporter.report(Progress::Bytes {
                        key: key.clone(),
                        name: name.clone(),
                        received: cur.0,
                        total: cur.1,
                    });
                    last = Some(cur);
                }
                if progress.completed() {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            }
        })
        .abort_handle()
    }

    /// Register/refresh a ledger job; returns its id when a ledger exists.
    fn ledger_begin(
        &self,
        kind: &str,
        source_key: &str,
        source_url: &str,
        format_label: &str,
        dest_final: &Path,
        state: JobState,
    ) -> Option<i64> {
        let ledger = self.ledger()?;
        let total = std::fs::metadata(dest_final)
            .ok()
            .map(|m| m.len())
            .filter(|&n| n > 0);
        let seed = JobSeed {
            kind: kind.to_string(),
            source_key: source_key.to_string(),
            source_url: source_url.to_string(),
            format_label: format_label.to_string(),
            dest_final: dest_final.to_path_buf(),
            dest_part: part_path(dest_final),
            etag: None,
            last_modified: None,
            total_size: total,
            state,
        };
        match ledger.upsert_job(&seed) {
            Ok(id) => Some(id),
            Err(e) => {
                self.log(LogLevel::Warn, format!("ledger: {e}"));
                None
            }
        }
    }

    /// Reflect a download outcome in the ledger (verified completion only
    /// via the caller's hash; paused/failed keep the job retryable).
    fn ledger_finish(&self, id: Option<i64>, result: &Result<FreeResult>) {
        let (Some(ledger), Some(id)) = (self.ledger(), id) else {
            return;
        };
        match result {
            Ok(fr) => {
                let _ = ledger.mark_completed(id, fr.sha256.as_deref(), None);
            }
            Err(Error::Paused) => {
                let _ = ledger.set_state(id, JobState::Paused);
            }
            Err(Error::Cancelled) => {
                let _ = ledger.set_state(id, JobState::Paused);
            }
            Err(e) => {
                let _ = ledger.set_state(id, state_for_error(e));
            }
        }
    }

    /// True when (source, format) completed before and `dest` still exists
    /// and verifies (hash match when recorded). Missing/invalid → retry.
    fn ledger_completed_file(&self, source_key: &str, format_label: &str, dest: &Path) -> bool {
        let Some(ledger) = self.ledger() else {
            return false;
        };
        let verified = if dest.exists() {
            verify_media_file(dest).ok().map(|i| i.sha256)
        } else {
            None
        };
        ledger
            .is_completed_verified(
                source_key,
                format_label,
                dest,
                verified.as_deref(),
                dest.exists(),
            )
            .unwrap_or(false)
    }

    /// True when a completed (source, format) record exists and the target
    /// directory already holds audio files (ZIP destinations are consumed
    /// by unpacking, so the directory contents are the completion proof).
    fn ledger_completed_dir(&self, source_key: &str, format_label: &str, dir: &Path) -> bool {
        let Some(ledger) = self.ledger() else {
            return false;
        };
        let rows = ledger
            .find_completed_by_source(source_key, format_label)
            .unwrap_or_default();
        !rows.is_empty() && count_audio_files(dir) > 0
    }

    /// Probe a completed audio file and report its measured properties.
    /// Never fails the download: probe failures are silent.
    fn probe_and_report(&self, path: &Path, key: ProgressKey, source: crate::model::QualitySource) {
        if !is_audio_file(path) {
            return;
        }
        if let Some(props) = crate::audioprops::probe_audio_file(path) {
            self.reporter.report(Progress::TrackQuality {
                key,
                sample_rate_hz: props.sample_rate_hz,
                bit_depth: props.bit_depth,
                format: props.format,
                sample_rate_source: source,
                bit_depth_source: source,
            });
        }
    }

    fn log(&self, level: LogLevel, msg: impl Into<String>) {
        self.reporter.report(Progress::Log {
            level,
            message: msg.into(),
        });
    }

    /// Run the pipeline over raw URLs.
    pub async fn run(&self, urls: &[String]) -> Result<RunSummary> {
        let requests: Vec<JobRequest> = urls
            .iter()
            .map(|u| JobRequest {
                url: u.clone(),
                only_tracks: None,
            })
            .collect();
        self.run_items(&requests).await
    }

    /// Run the pipeline over explicit job requests (with optional
    /// per-album track selection).
    pub async fn run_items(&self, requests: &[JobRequest]) -> Result<RunSummary> {
        if let Err(e) = pattern::validate(&self.opts.settings.pattern) {
            self.log(LogLevel::Error, format!("invalid pattern: {e}"));
        }
        self.seed_ledger_from_legacy();

        // Phase 1: discover jobs.
        let mut jobs: Vec<Job> = Vec::new();
        for req in requests {
            let raw = &req.url;
            if self.cancel.is_cancelled() {
                return Err(Error::Cancelled);
            }
            let norm = classify_url(raw);
            let redacted_raw = crate::free::redact_signed_url_params(raw);
            self.reporter.report(Progress::Url {
                input: redacted_raw.clone(),
                kind: format!("{:?}", norm.kind),
                notes: norm.notes.clone(),
            });
            for n in &norm.notes {
                self.log(LogLevel::Warn, format!("{}: {}", redacted_raw, n));
            }
            match norm.kind {
                UrlKind::Track | UrlKind::Album => match self.fetch_page(norm.url.as_str()).await {
                    Ok(page) => {
                        self.report_discovered(&page);
                        if let Some(job) = page_to_job(&page) {
                            push_job(&mut jobs, job, req.only_tracks.as_deref());
                        }
                    }
                    Err(e) => self.log(
                        LogLevel::Error,
                        format!(
                            "fetch {}: {e}",
                            crate::free::redact_signed_url_params(norm.url.as_str())
                        ),
                    ),
                },
                UrlKind::Music | UrlKind::Band => {
                    match self.fetch_discography(norm.url.as_str()).await {
                        Ok(rels) => {
                            self.log(
                                LogLevel::Info,
                                format!(
                                    "found {} release(s) on {}",
                                    rels.len(),
                                    crate::free::redact_signed_url_params(norm.url.as_str())
                                ),
                            );
                            for rel in rels {
                                if self.cancel.is_cancelled() {
                                    return Err(Error::Cancelled);
                                }
                                match self.fetch_page(&rel.url).await {
                                    Ok(page) => {
                                        self.report_discovered(&page);
                                        if let Some(job) = page_to_job(&page) {
                                            jobs.push(job);
                                        }
                                    }
                                    Err(e) => self.log(
                                        LogLevel::Warn,
                                        format!(
                                            "skip {}: {e}",
                                            crate::free::redact_signed_url_params(&rel.url)
                                        ),
                                    ),
                                }
                            }
                        }
                        Err(e) => self.log(
                            LogLevel::Error,
                            format!(
                                "discography {}: {e}",
                                crate::free::redact_signed_url_params(norm.url.as_str())
                            ),
                        ),
                    }
                }
                UrlKind::Download => {
                    let title = url::Url::parse(raw)
                        .ok()
                        .and_then(|u| {
                            u.query_pairs()
                                .find(|(k, _)| k == "sitem_id")
                                .map(|(_, v)| format!("item-{v}"))
                        })
                        .unwrap_or_else(|| "download".to_string());
                    jobs.push(Job::Download {
                        title,
                        page_url: crate::free::redact_signed_url_params(raw),
                    });
                }
                UrlKind::Unknown => self.log(
                    LogLevel::Warn,
                    format!(
                        "unrecognised url: {}",
                        crate::free::redact_signed_url_params(raw)
                    ),
                ),
            }
        }

        // Phase 2: process jobs concurrently (bounded).
        let max_jobs = self.opts.settings.download.max_concurrent_files.max(1);
        let sem = Arc::new(tokio::sync::Semaphore::new(max_jobs));
        let mut summary = RunSummary::default();
        let mut handles = Vec::new();
        for job in jobs {
            if self.cancel.is_cancelled() {
                break;
            }
            summary.jobs += 1;
            let permit = sem
                .clone()
                .acquire_owned()
                .await
                .map_err(|_| Error::Cancelled)?;
            let this = self.clone();
            handles.push(tokio::spawn(async move {
                let _permit = permit;
                this.process_job(job).await
            }));
        }
        for h in handles {
            match h.await {
                Ok(Ok(files)) => summary.files += files,
                Ok(Err(Error::Cancelled)) => {}
                Ok(Err(e)) => {
                    self.log(LogLevel::Warn, format!("job failed: {e}"));
                }
                Err(e) => {
                    self.log(LogLevel::Error, format!("job task failed: {e}"));
                }
            }
        }

        self.reporter.report(Progress::Finished {
            jobs: summary.jobs,
            files: summary.files,
        });
        Ok(summary)
    }

    /// One-time migration: verified entries from the legacy resume file
    /// become completed ledger records (the JSON state file is then unused;
    /// the ledger is updated during runs instead of re-saving it unchanged).
    fn seed_ledger_from_legacy(&self) {
        let Some(ledger) = self.ledger() else {
            return;
        };
        let entries = load_resume(&self.opts.state_file);
        for e in entries {
            if e.total == 0 || e.received < e.total || !e.dest.exists() {
                continue;
            }
            if let Ok(info) = verify_media_file(&e.dest) {
                if info.bytes != e.total {
                    continue;
                }
                let format = match e
                    .dest
                    .extension()
                    .and_then(|x| x.to_str())
                    .unwrap_or("")
                    .to_lowercase()
                    .as_str()
                {
                    "mp3" => "MP3-128".to_string(),
                    other => other.to_uppercase(),
                };
                let seed = JobSeed {
                    kind: "legacy".into(),
                    source_key: e.url.clone(),
                    source_url: e.url.clone(),
                    format_label: format,
                    dest_final: e.dest.clone(),
                    dest_part: part_path(&e.dest),
                    etag: None,
                    last_modified: None,
                    total_size: Some(e.total),
                    state: JobState::Completed,
                };
                if let Ok(id) = ledger.upsert_job(&seed) {
                    let _ = ledger.mark_completed(id, Some(&info.sha256), Some(e.total));
                }
            }
        }
    }

    fn report_discovered(&self, page: &AlbumPage) {
        self.reporter.report(Progress::Discovered {
            title: page.title.clone(),
            artist: page.artist.clone(),
            tracks: page.tracks.len(),
            is_free: page.is_free,
        });
    }

    async fn fetch_page(&self, url: &str) -> Result<AlbumPage> {
        let mut last_err: Option<Error> = None;
        for attempt in 0..3 {
            if self.cancel.is_cancelled() {
                return Err(Error::Cancelled);
            }
            self.wait_if_paused().await;
            match self.client.get(url).send().await {
                Ok(resp) => {
                    let status = resp.status();
                    if status.is_success() {
                        let html = resp.text().await?;
                        return parse_album_page(&html);
                    }
                    let detail = crate::http::response_error_body(resp).await;
                    let err = Error::other(format!(
                        "fetch {} failed: {detail}",
                        crate::free::redact_signed_url_params(url)
                    ));
                    if (status == reqwest::StatusCode::TOO_MANY_REQUESTS
                        || status.is_server_error())
                        && attempt + 1 < 3
                    {
                        last_err = Some(err);
                        tokio::time::sleep(std::time::Duration::from_secs(1 << attempt)).await;
                        continue;
                    }
                    return Err(err);
                }
                Err(e) => {
                    let err = Error::other(format!(
                        "fetch {} request error: {e}",
                        crate::free::redact_signed_url_params(url)
                    ));
                    if attempt + 1 < 3 {
                        last_err = Some(err);
                        tokio::time::sleep(std::time::Duration::from_secs(1 << attempt)).await;
                        continue;
                    }
                    return Err(err);
                }
            }
        }
        Err(last_err.unwrap_or_else(|| Error::other("fetch failed")))
    }

    async fn fetch_discography(
        &self,
        url: &str,
    ) -> Result<Vec<crate::bandcamp::discography::LabelRelease>> {
        let mut last_err: Option<Error> = None;
        for attempt in 0..3 {
            if self.cancel.is_cancelled() {
                return Err(Error::Cancelled);
            }
            self.wait_if_paused().await;
            match self.client.get(url).send().await {
                Ok(resp) => {
                    let status = resp.status();
                    if status.is_success() {
                        let html = resp.text().await?;
                        return crate::bandcamp::discography::parse_discography(&html);
                    }
                    let detail = crate::http::response_error_body(resp).await;
                    let err = Error::other(format!(
                        "fetch discography {} failed: {detail}",
                        crate::free::redact_signed_url_params(url)
                    ));
                    if (status == reqwest::StatusCode::TOO_MANY_REQUESTS
                        || status.is_server_error())
                        && attempt + 1 < 3
                    {
                        last_err = Some(err);
                        tokio::time::sleep(std::time::Duration::from_secs(1 << attempt)).await;
                        continue;
                    }
                    return Err(err);
                }
                Err(e) => {
                    let err = Error::other(format!(
                        "fetch discography {} request error: {e}",
                        crate::free::redact_signed_url_params(url)
                    ));
                    if attempt + 1 < 3 {
                        last_err = Some(err);
                        tokio::time::sleep(std::time::Duration::from_secs(1 << attempt)).await;
                        continue;
                    }
                    return Err(err);
                }
            }
        }
        Err(last_err.unwrap_or_else(|| Error::other("fetch discography failed")))
    }

    async fn process_job(&self, job: Job) -> Result<usize> {
        let title = job.title().to_string();
        let release_key = job.source_key();
        self.reporter.report(Progress::StateChanged {
            title: title.clone(),
            state: JobState::Resolving.as_str().to_string(),
        });
        let result = match &job {
            Job::Album(album) => self.process_album(album).await,
            Job::Track(track) => self.process_track_standalone(track).await,
            Job::Download { title, page_url } => self.process_download(title, page_url).await,
        };
        match result {
            Ok(files) => {
                let state = if self.cancel.is_paused() {
                    JobState::Paused
                } else {
                    JobState::Completed
                };
                self.reporter.report(Progress::StateChanged {
                    title: title.clone(),
                    state: state.as_str().to_string(),
                });
                self.reporter.report(Progress::ReleaseDone {
                    release_key: release_key.clone(),
                    title,
                    files,
                });
                Ok(files)
            }
            Err(Error::Cancelled) => Err(Error::Cancelled),
            Err(Error::Paused) => {
                self.reporter.report(Progress::StateChanged {
                    title,
                    state: JobState::Paused.as_str().to_string(),
                });
                Ok(0)
            }
            Err(e) => {
                self.reporter.report(Progress::StateChanged {
                    title: title.clone(),
                    state: state_for_error(&e).as_str().to_string(),
                });
                self.reporter.report(Progress::Failed {
                    release_key: release_key.clone(),
                    title,
                    message: e.to_string(),
                });
                Err(e)
            }
        }
    }

    async fn process_download(&self, title: &str, page_url: &str) -> Result<usize> {
        let format =
            crate::bandcamp::download::DownloadFormat::from_name(&self.opts.settings.free.format)
                .unwrap_or(crate::bandcamp::download::DownloadFormat::Flac);
        let dir = self.opts.out_dir.join(safe(title));
        tokio::fs::create_dir_all(&dir)
            .await
            .map_err(|e| Error::io(&dir, e))?;
        let dest = dir.join(format!("{}.zip", safe(title)));
        let format_label = self.configured_format();
        // `page_url` is a signed, expiring download link: persist only
        // its redacted stable form (same purchase => same stored key
        // across re-issued signatures), never the signed URL itself.
        let stored_source = crate::free::redact_signed_url_params(page_url);
        if self.ledger_completed_dir(&stored_source, &format_label, &dir) {
            self.log(LogLevel::Info, format!("skip (done): {}", dir.display()));
            return Ok(count_audio_files(&dir));
        }
        let direct =
            crate::free::resolve_collection_download_url(&self.client, page_url, format).await?;
        let job_id = self.ledger_begin(
            "collection",
            &stored_source,
            &stored_source,
            &format_label,
            &dest,
            JobState::Downloading,
        );
        let result = self.finish_free_download(&direct, &dest, page_url).await;
        self.ledger_finish(job_id, &result);
        let result = result?;
        Ok(result.files.len())
    }

    async fn process_album(&self, album: &Album) -> Result<usize> {
        let dir = self.album_dir(album);
        tokio::fs::create_dir_all(&dir)
            .await
            .map_err(|e| Error::io(&dir, e))?;
        let mut written = 0;

        // Album artwork.
        if self.opts.settings.artwork.save_in_folder {
            if let Some(art) = &album.artwork {
                let art_key = ProgressKey::new(album.url.clone(), "", true);
                match self
                    .download_artwork(art.art_id, &dir.join("cover"), art_key.clone())
                    .await
                {
                    Ok(p) => {
                        self.reporter.report(Progress::Done {
                            key: art_key,
                            name: p.display().to_string(),
                        });
                        written += 1;
                    }
                    Err(e) => self.log(LogLevel::Warn, format!("cover: {e}")),
                }
            }
        }

        // info.txt.
        if self.opts.settings.tags.write_info_txt {
            if let Err(e) = info::write_info(&dir, &Release::Album(album.clone())) {
                self.log(LogLevel::Warn, format!("info.txt: {e}"));
            }
        }

        // Free album: one ZIP download for the whole album.
        if album.is_free {
            let dest = dir.join(format!("{}.zip", safe(&album.title)));
            let format_label = self.configured_format();
            if self.ledger_completed_dir(&album.url, &format_label, &dir) {
                self.log(LogLevel::Info, format!("skip (done): {}", dir.display()));
                return Ok(written + count_audio_files(&dir));
            }
            let job_id = self.ledger_begin(
                "album",
                &album.url,
                &album.url,
                &format_label,
                &dest,
                JobState::Downloading,
            );
            match self.download_free_to(album.url.as_str(), &dest).await {
                Ok(result) => {
                    // Tag each unpacked file with ITS track (not track #1).
                    for (f, ti) in pair_files_to_tracks(&result.files, &album.tracks) {
                        if self.opts.settings.tags.modify_tags && is_audio_file(f) {
                            let mut data = self.tag_data(ti, album).await;
                            let overridden = self.apply_overrides(&mut data, ti, album);
                            self.write_track_tags(f, &data, overridden);
                        }
                        self.reporter.report(Progress::Done {
                            key: ProgressKey::for_track(&album.url, ti.number),
                            name: f.display().to_string(),
                        });
                        self.probe_and_report(
                            f,
                            ProgressKey::for_track(&album.url, ti.number),
                            crate::model::QualitySource::DownloadedFile,
                        );
                    }
                    if let (Some(ledger), Some(id)) = (self.ledger(), job_id) {
                        let _ = ledger.mark_completed(id, result.sha256.as_deref(), None);
                    }
                    written += result.files.len();
                    return Ok(written);
                }
                Err(Error::Paused) => {
                    if let (Some(ledger), Some(id)) = (self.ledger(), job_id) {
                        let _ = ledger.set_state(id, JobState::Paused);
                    }
                    return Ok(written);
                }
                Err(e) => {
                    if let (Some(ledger), Some(id)) = (self.ledger(), job_id) {
                        let _ = ledger.set_state(id, state_for_error(&e));
                    }
                    // Strict format policy: do not fall back to per-track/streams
                    // when the requested format fails.
                    self.log(
                        LogLevel::Error,
                        format!("free album download failed ({e}); requested format not available"),
                    );
                    return Err(e);
                }
            }
        }

        // Per-track downloads removed - strict format policy.
        // If free album download fails, the error is propagated.
        let max_tracks = self.opts.settings.download.max_connections_per_file.max(1);
        let sem = Arc::new(tokio::sync::Semaphore::new(max_tracks));
        let mut handles = Vec::new();
        for track in &album.tracks {
            if track.is_placeholder {
                // Numbering-gap placeholder: display-only, never a job.
                continue;
            }
            if self.cancel.is_cancelled() {
                break;
            }
            if track.stream_url.is_empty() && !track.has_free_download && !track.is_free {
                self.log(
                    LogLevel::Warn,
                    format!("track has no audio: {}", track.title),
                );
                continue;
            }
            let permit = sem
                .clone()
                .acquire_owned()
                .await
                .map_err(|_| Error::Cancelled)?;
            let this = self.clone();
            let t = track.clone();
            let a = album.clone();
            let d = dir.clone();
            handles.push(tokio::spawn(async move {
                let _permit = permit;
                this.download_track(&t, &a, &d).await
            }));
        }
        for h in handles {
            match h.await {
                Ok(Ok(true)) => written += 1,
                Ok(Ok(false)) => {}
                Ok(Err(e)) => self.log(LogLevel::Warn, format!("track: {e}")),
                Err(e) => self.log(LogLevel::Error, format!("track task: {e}")),
            }
        }
        Ok(written)
    }

    async fn process_track_standalone(&self, track: &Track) -> Result<usize> {
        let dir = self.opts.out_dir.clone();
        tokio::fs::create_dir_all(&dir)
            .await
            .map_err(|e| Error::io(&dir, e))?;
        let album = standalone_album(track);
        let mut written = 0;

        // Standalone track cover in folder.
        if self.opts.settings.artwork.save_in_folder || self.opts.settings.artwork.save_track_covers
        {
            if let Some(art) = &album.artwork {
                let art_key = ProgressKey::new(album.url.clone(), "", true);
                match self
                    .download_artwork(art.art_id, &dir.join("cover"), art_key.clone())
                    .await
                {
                    Ok(p) => {
                        self.reporter.report(Progress::Done {
                            key: art_key,
                            name: p.display().to_string(),
                        });
                        written += 1;
                    }
                    Err(e) => self.log(LogLevel::Warn, format!("track cover: {e}")),
                }
            }
        }

        // Standalone track info.txt.
        if self.opts.settings.tags.write_info_txt {
            if let Err(e) = info::write_info(&dir, &Release::Track(track.clone())) {
                self.log(LogLevel::Warn, format!("info.txt: {e}"));
            }
        }

        let ok = self.download_track(track, &album, &dir).await?;
        if ok {
            written += 1;
        }
        Ok(written)
    }

    /// Download a free release (album or track) as a ZIP (or plain file) and
    /// unpack if needed. Reuses one shared mailbox across the whole run.
    async fn download_free_to(&self, page_url: &str, dest: &Path) -> Result<FreeResult> {
        let redacted_page_url = crate::free::redact_signed_url_params(page_url);
        self.reporter.report(Progress::Resolving {
            title: redacted_page_url.clone(),
        });

        let resp = self.client.get(page_url).send().await?;
        if !resp.status().is_success() {
            let detail = crate::http::response_error_body(resp).await;
            return Err(Error::other(format!(
                "free download page failed for {}: {detail}",
                redacted_page_url
            )));
        }
        let html = resp.text().await?;

        // No email needed: resolve the direct freeDownloadPage.
        let page = crate::bandcamp::page::parse_album_page(&html)?;
        if page.free_download_page.is_some() {
            let url = resolve_free_download_url(&self.client, &html, None, &self.opts.free).await?;
            return self.finish_free_download(&url, dest, page_url).await;
        }

        // Email-required: use the shared mailbox (reused while alive).
        let address = self.mailbox.address().await?;
        let email_url = free::join_url(&page.url, "/email_download");
        let resp = self
            .client
            .post(&email_url)
            .form(&[
                ("encoding_name", "none"),
                ("item_id", page.id.to_string().as_str()),
                ("item_type", page.release_kind.as_str()),
                ("address", address.as_str()),
                ("country", self.opts.free.country.as_str()),
                ("postcode", self.opts.free.postcode.as_str()),
            ])
            .send()
            .await?;
        if !resp.status().is_success() {
            let detail = crate::http::response_error_body(resp).await;
            return Err(Error::other(format!("email_download failed: {detail}")));
        }
        let v: serde_json::Value = resp.json().await?;
        if v.get("ok").and_then(|b| b.as_bool()) != Some(true) {
            return Err(Error::protocol(format!("email_download not ok: {v}")));
        }

        // Poll the shared mailbox for the Bandcamp download link.
        let mut deadline = tokio::time::Instant::now() + self.opts.free.email_timeout;
        loop {
            if self.cancel.is_cancelled() {
                return Err(Error::Cancelled);
            }
            if self.cancel.is_paused() {
                // Pause freezes the wait (deadline extended by the pause).
                deadline += std::time::Duration::from_millis(100);
                tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                continue;
            }
            if tokio::time::Instant::now() > deadline {
                return Err(Error::Mail {
                    provider: "shared".into(),
                    message: "timed out waiting for Bandcamp email".into(),
                });
            }
            for m in self.mailbox.messages().await? {
                if m.sender.contains("bandcamp.com")
                    && m.subject.to_lowercase().contains("download")
                {
                    let full = self.mailbox.fetch_message(&m.id).await.unwrap_or(m);
                    if let Some(link) = free::first_link(&full.body) {
                        return self.finish_free_download(&link, dest, page_url).await;
                    }
                }
            }
            tokio::time::sleep(self.opts.free.poll_interval).await;
        }
    }

    async fn finish_free_download(
        &self,
        url: &str,
        dest: &Path,
        release_key: &str,
    ) -> Result<FreeResult> {
        let mut current_url = url.to_string();
        // Bounded HTML-page resolution rounds (was an unbounded loop).
        for round in 0..3 {
            self.reporter.report(Progress::Downloading {
                name: dest.display().to_string(),
            });
            self.log(
                LogLevel::Info,
                format!(
                    "free download round {}: fetching {}",
                    round + 1,
                    crate::free::redact_signed_url_params(&current_url)
                ),
            );
            let mut opts = self.download_opts(4);
            opts.allow_html_page = true;
            let progress = FileProgress::new(dest);
            let reporter_handle = self.spawn_bytes_reporter(
                progress.clone(),
                dest.display().to_string(),
                ProgressKey::new(release_key.to_string(), "", false),
            );
            let dl = download_file_observed(
                &self.client,
                &current_url,
                dest,
                &opts,
                &self.cancel,
                progress,
            )
            .await;
            reporter_handle.abort();
            dl?;

            // Sniff only the head bytes (no whole-file reads).
            let head = head_bytes(dest, 4096);
            let is_zip = head.len() >= 4 && &head[0..4] == b"PK\x03\x04";
            if !is_zip {
                let head_text = String::from_utf8_lossy(&head).to_lowercase();
                if head_text.contains("<html")
                    || head_text.contains("<!doctype")
                    || head_text.contains("data-blob")
                {
                    // Server returned an HTML download page: resolve media URL.
                    self.log(
                        LogLevel::Info,
                        format!(
                            "free download round {}: got HTML page, parsing for media URL",
                            round + 1
                        ),
                    );
                    let raw = std::fs::read(dest).map_err(|e| Error::io(dest, e))?;
                    let html = String::from_utf8_lossy(&raw);
                    let preferred_format = crate::bandcamp::download::DownloadFormat::from_name(
                        &self.opts.settings.free.format,
                    )
                    .unwrap_or(crate::bandcamp::download::DownloadFormat::Flac);
                    let resolved =
                        crate::free::parse_pagedata_url(&html, &current_url, preferred_format);
                    let _ = tokio::fs::remove_file(dest).await;
                    let real_url = match resolved {
                        Ok(url) => url,
                        Err(e) => {
                            self.log(
                                LogLevel::Error,
                                format!(
                                    "free download round {}: failed to extract media URL from HTML page: {}",
                                    round + 1,
                                    e
                                ),
                            );
                            return Err(e);
                        }
                    };
                    self.log(
                        LogLevel::Info,
                        format!(
                            "free download round {}: resolved to {}",
                            round + 1,
                            crate::free::redact_signed_url_params(&real_url)
                        ),
                    );
                    current_url = real_url;
                    continue;
                }
            }
            let verify_result = verify_media_file(dest);
            let sha256 = match verify_result {
                Ok(info) => Some(info.sha256),
                Err(e) => {
                    self.log(
                        LogLevel::Error,
                        format!("media verification failed for {}: {}", dest.display(), e),
                    );
                    return Err(e);
                }
            };
            if !is_zip {
                let final_path = rename_audio(dest)?;
                self.reporter.report(Progress::Done {
                    key: ProgressKey::new(release_key.to_string(), "", false),
                    name: final_path.display().to_string(),
                });
                self.log(
                    LogLevel::Info,
                    format!("free download complete: {}", final_path.display()),
                );
                return Ok(FreeResult {
                    files: vec![final_path],
                    sha256,
                });
            }
            let out_dir = dest.parent().unwrap_or_else(|| std::path::Path::new("."));
            let files = archive::unpack(dest, out_dir)?;
            if files.is_empty() {
                self.log(
                    LogLevel::Error,
                    "ZIP archive contained no valid files".to_string(),
                );
                return Err(Error::NotAvailable(
                    "ZIP archive contained no valid files".to_string(),
                ));
            }
            // Verify all extracted files before reporting any progress or deleting ZIP
            // Accept Media (audio) and Image (cover art), reject HtmlPage and unknown
            for f in &files {
                let info = match verify_media_file(f) {
                    Ok(info) => info,
                    Err(e) => {
                        self.log(
                            LogLevel::Error,
                            format!(
                                "extracted file verification failed for {}: {}",
                                f.display(),
                                e
                            ),
                        );
                        // Clean up extracted files on error
                        for f2 in &files {
                            let _ = tokio::fs::remove_file(f2).await;
                        }
                        return Err(e);
                    }
                };
                match info.kind {
                    crate::download::VerifyKind::Media | crate::download::VerifyKind::Image(_) => {
                        // Valid audio file or cover art
                    }
                    crate::download::VerifyKind::HtmlPage => {
                        self.log(
                            LogLevel::Error,
                            format!("extracted file is HTML page, not media: {}", f.display()),
                        );
                        for f2 in &files {
                            let _ = tokio::fs::remove_file(f2).await;
                        }
                        return Err(Error::NotAvailable(
                            "ZIP contained HTML page instead of media".to_string(),
                        ));
                    }
                    crate::download::VerifyKind::Archive => {
                        self.log(
                            LogLevel::Error,
                            format!("extracted file is nested archive: {}", f.display()),
                        );
                        for f2 in &files {
                            let _ = tokio::fs::remove_file(f2).await;
                        }
                        return Err(Error::NotAvailable(
                            "ZIP contained nested archive".to_string(),
                        ));
                    }
                }
            }
            // All files verified: now safe to delete ZIP and report progress
            let _ = tokio::fs::remove_file(dest).await;
            for f in &files {
                self.reporter.report(Progress::Done {
                    key: ProgressKey::new(release_key.to_string(), "", false),
                    name: f.display().to_string(),
                });
            }
            self.log(
                LogLevel::Info,
                format!(
                    "free download complete (ZIP unpacked): {} files",
                    files.len()
                ),
            );
            return Ok(FreeResult { files, sha256 });
        }
        self.log(
            LogLevel::Error,
            "free download failed after 3 rounds: kept returning HTML page".to_string(),
        );
        Err(Error::NotAvailable(
            "download kept returning an HTML page after 3 rounds".to_string(),
        ))
    }

    /// Download a track: prefer the per-track free download when available,
    /// otherwise the 128k stream.
    async fn download_track(&self, track: &Track, album: &Album, dir: &Path) -> Result<bool> {
        if track.is_placeholder {
            return Ok(false);
        }
        if track.has_free_download || track.is_free {
            let page_url = self.track_page_url(track, album);
            let dest = self.free_track_dest(track, album, dir);
            let format_label = self.configured_format();
            if self.ledger_completed_dir(&page_url, &format_label, dir) {
                self.log(LogLevel::Info, format!("skip (done): {}", track.title));
                return Ok(true);
            }
            let job_id = self.ledger_begin(
                "track",
                &page_url,
                &page_url,
                &format_label,
                &dest,
                JobState::Downloading,
            );
            match self.download_free_to(&page_url, &dest).await {
                Ok(result) => {
                    for (f, ti) in pair_files_to_tracks(&result.files, &album.tracks) {
                        let mut data = self.tag_data(ti, album).await;
                        let overridden = self.apply_overrides(&mut data, ti, album);
                        if self.opts.settings.tags.modify_tags && is_audio_file(f) {
                            self.write_track_tags(f, &data, overridden);
                        }
                        self.probe_and_report(
                            f,
                            ProgressKey::for_track(&album.url, ti.number),
                            crate::model::QualitySource::DownloadedFile,
                        );
                    }
                    if let (Some(ledger), Some(id)) = (self.ledger(), job_id) {
                        let _ = ledger.mark_completed(id, result.sha256.as_deref(), None);
                    }
                    if let Some(first) = result.files.first() {
                        self.reporter.report(Progress::Done {
                            key: ProgressKey::for_track(&album.url, track.number.max(1)),
                            name: first.display().to_string(),
                        });
                    }
                    if self.opts.settings.artwork.save_track_covers {
                        if let Some(art) = &track.artwork {
                            if art.is_distinct {
                                if let Err(e) = self
                                    .download_artwork(
                                        art.art_id,
                                        &dir.join(format!("track{:02}", track.number.max(1))),
                                        ProgressKey::new(
                                            album.url.clone(),
                                            format!("#{}", track.number.max(1)),
                                            true,
                                        ),
                                    )
                                    .await
                                {
                                    self.log(LogLevel::Warn, format!("track cover: {e}"));
                                }
                            }
                        }
                    }
                    return Ok(true);
                }
                Err(Error::Paused) => {
                    // No fallback while paused: the job stays paused.
                    if let (Some(ledger), Some(id)) = (self.ledger(), job_id) {
                        let _ = ledger.set_state(id, JobState::Paused);
                    }
                    return Ok(false);
                }
                Err(e) => {
                    if let (Some(ledger), Some(id)) = (self.ledger(), job_id) {
                        let _ = ledger.set_state(id, state_for_error(&e));
                    }
                    // Strict format policy: do not fall back to 128k stream when
                    // the requested format (e.g., FLAC) fails. Return the error.
                    self.log(
                        LogLevel::Error,
                        format!("free track download failed ({e}); requested format not available"),
                    );
                    return Err(e);
                }
            }
        }
        // No fallback to 128k stream - strict format policy
        Err(Error::NotAvailable(
            "free download failed and no fallback allowed".to_string(),
        ))
    }

    /// Resolve a track's own page URL (absolute).
    fn track_page_url(&self, track: &Track, album: &Album) -> String {
        if let Some(link) = &track.title_link {
            if link.starts_with("http") {
                return link.clone();
            }
            // Resolve against the album URL's origin.
            if let Ok(base) = url::Url::parse(&album.url) {
                if let Ok(joined) = base.join(link) {
                    return joined.to_string();
                }
            }
            return link.clone();
        }
        // Fall back to the album page (some tracks share it).
        album.url.clone()
    }

    /// Download a single track's 128k stream, then tag + per-track artwork.
    #[allow(dead_code)]
    async fn download_track_stream(
        &self,
        track: &Track,
        album: &Album,
        dir: &Path,
    ) -> Result<bool> {
        if self.cancel.is_cancelled() {
            return Err(Error::Cancelled);
        }
        if track.stream_url.is_empty() {
            // No preview stream: nothing to download on this path, and a
            // stream URL must never be invented from track metadata.
            self.log(LogLevel::Info, format!("no stream: {}", track.title));
            return Ok(false);
        }
        let dest = self.target_path(track, album, dir);
        let source_key = self.track_page_url(track, album);
        if self.ledger_completed_file(&source_key, "MP3-128", &dest) {
            self.log(LogLevel::Info, format!("skip (done): {}", dest.display()));
            return Ok(false);
        }
        self.reporter.report(Progress::Resolving {
            title: track.title.clone(),
        });
        self.reporter.report(Progress::Downloading {
            name: dest.display().to_string(),
        });
        let job_id = self.ledger_begin(
            "track",
            &source_key,
            // Stable canonical provenance only: stream URLs are
            // signed/expiring and must never be persisted.
            &source_key,
            "MP3-128",
            &dest,
            JobState::Downloading,
        );
        let opts = self.download_opts(self.opts.settings.download.max_connections_per_file.max(1));
        let progress = FileProgress::new(&dest);
        let track_key = ProgressKey::for_track(&album.url, track.number.max(1));
        let reporter_handle = self.spawn_bytes_reporter(
            progress.clone(),
            dest.display().to_string(),
            track_key.clone(),
        );
        let dl = download_file_observed(
            &self.client,
            &track.stream_url,
            &dest,
            &opts,
            &self.cancel,
            progress,
        )
        .await;
        reporter_handle.abort();
        match dl {
            Ok(()) => {}
            Err(Error::Paused) => {
                if let (Some(ledger), Some(id)) = (self.ledger(), job_id) {
                    let _ = ledger.set_state(id, JobState::Paused);
                }
                return Ok(false);
            }
            Err(Error::Cancelled) => {
                if let (Some(ledger), Some(id)) = (self.ledger(), job_id) {
                    let _ = ledger.set_state(id, JobState::Paused);
                }
                return Err(Error::Cancelled);
            }
            Err(e) => {
                if let (Some(ledger), Some(id)) = (self.ledger(), job_id) {
                    let _ = ledger.set_state(id, state_for_error(&e));
                }
                return Err(e);
            }
        }
        // Completion only after verification of the final file.
        let info = verify_media_file(&dest)?;
        if info.kind == crate::download::VerifyKind::HtmlPage {
            let _ = tokio::fs::remove_file(&dest).await;
            if let (Some(ledger), Some(id)) = (self.ledger(), job_id) {
                let _ = ledger.set_state(id, JobState::Failed);
            }
            return Err(Error::VerifyFailed(format!(
                "{}: stream returned an HTML page",
                dest.display()
            )));
        }
        if let (Some(ledger), Some(id)) = (self.ledger(), job_id) {
            let _ = ledger.mark_completed(id, Some(&info.sha256), Some(info.bytes));
        }
        let quality_key = track_key.clone();
        self.reporter.report(Progress::Done {
            key: track_key,
            name: dest.display().to_string(),
        });
        self.probe_and_report(
            &dest,
            quality_key,
            crate::model::QualitySource::PreviewStream,
        );

        if self.opts.settings.tags.modify_tags {
            let mut data = self.tag_data(track, album).await;
            let overridden = self.apply_overrides(&mut data, track, album);
            self.write_track_tags(&dest, &data, overridden);
        }
        if self.opts.settings.artwork.save_track_covers {
            if let Some(art) = &track.artwork {
                if art.is_distinct {
                    if let Err(e) = self
                        .download_artwork(
                            art.art_id,
                            &dir.join(format!("track{:02}", track.number.max(1))),
                            ProgressKey::new(
                                album.url.clone(),
                                format!("#{}", track.number.max(1)),
                                true,
                            ),
                        )
                        .await
                    {
                        self.log(LogLevel::Warn, format!("track cover: {e}"));
                    }
                }
            }
        }
        Ok(true)
    }

    fn download_opts(&self, connections: usize) -> DownloadOptions {
        DownloadOptions {
            connections,
            resume: self.opts.settings.download.resume,
            delete_incomplete_on_failure: self.opts.settings.download.delete_incomplete_on_failure,
            max_retries: self.opts.settings.download.max_retries.max(1),
            retry_cooldown_secs: self.opts.settings.download.retry_cooldown_secs,
            allow_html_page: false,
        }
    }

    async fn download_artwork(
        &self,
        art_id: u64,
        base: &Path,
        key: ProgressKey,
    ) -> Result<PathBuf> {
        // Already-present verified artwork next to the target base?
        if let Some(existing) = existing_artwork_file(base) {
            return Ok(existing);
        }
        let url = artwork_url(art_id, ArtworkSize::Original);
        let tmp = base.with_extension("bin");
        let source_key = format!("artwork:{art_id}");
        if self.ledger_completed_file(&source_key, "original", &tmp) {
            // fall through: sniff + rename below
        } else {
            let _job = self.ledger_begin(
                "artwork",
                &source_key,
                &url,
                "original",
                &tmp,
                JobState::Downloading,
            );
            let opts = self.download_opts(1);
            let progress = FileProgress::new(&tmp);
            let reporter_handle =
                self.spawn_bytes_reporter(progress.clone(), tmp.display().to_string(), key);
            let dl =
                download_file_observed(&self.client, &url, &tmp, &opts, &self.cancel, progress)
                    .await;
            reporter_handle.abort();
            dl?;
        }
        let bytes = tokio::fs::read(&tmp)
            .await
            .map_err(|e| Error::io(&tmp, e))?;
        let fmt = ImageFormat::detect(&bytes);
        // Reachable callers are album/track covers: honour both the
        // legacy master switch and the per-category cover toggle.
        let bytes = if fmt == ImageFormat::Png
            && (self.opts.settings.artwork.png_strip_alpha
                || self.opts.settings.artwork.strip_alpha_covers)
        {
            artwork::png_strip_alpha(&bytes, self.opts.settings.artwork.png_alpha_background)
        } else {
            bytes
        };
        // Unknown format keeps the `.bin` name as the final name (it is not
        // deleted as its own temp file).
        let final_path = if fmt == ImageFormat::Unknown {
            tmp.clone()
        } else {
            base.with_extension(fmt.extension().trim_start_matches('.'))
        };
        if let Some(parent) = final_path.parent() {
            tokio::fs::create_dir_all(parent)
                .await
                .map_err(|e| Error::io(parent, e))?;
        }
        if final_path != tmp {
            if tokio::fs::metadata(&tmp).await.is_ok()
                && std::fs::read(&tmp).map(|b| b == bytes).unwrap_or(false)
            {
                if final_path.exists() {
                    let _ = tokio::fs::remove_file(&final_path).await;
                }
                tokio::fs::rename(&tmp, &final_path)
                    .await
                    .map_err(|e| Error::io(&final_path, e))?;
            } else {
                tokio::fs::write(&final_path, &bytes)
                    .await
                    .map_err(|e| Error::io(&final_path, e))?;
                let _ = tokio::fs::remove_file(&tmp).await;
            }
        } else if std::fs::read(&tmp).map(|b| b != bytes).unwrap_or(false) {
            tokio::fs::write(&final_path, &bytes)
                .await
                .map_err(|e| Error::io(&final_path, e))?;
        }
        Ok(final_path)
    }

    fn build_context(&self, track: &Track, album: &Album) -> Context {
        let artist = track
            .artist
            .as_ref()
            .filter(|s| !s.trim().is_empty())
            .cloned()
            .or_else(|| Some(album.artist.clone()).filter(|s| !s.trim().is_empty()))
            .unwrap_or_else(|| track.title.clone());
        let album_artist = if album.artist.trim().is_empty() {
            artist.clone()
        } else {
            album.artist.clone()
        };
        let album_title = if album.title.trim().is_empty() {
            track.title.clone()
        } else {
            album.title.clone()
        };
        let raw_date = album
            .release_date
            .clone()
            .or_else(|| track.extra.get("release_date").cloned())
            .unwrap_or_default();
        let date = pattern::clean_date(&raw_date);
        let track_num_str = if track.number == 0 {
            "01".to_string()
        } else {
            track.number.to_string()
        };

        Context::new()
            .set("artist", artist)
            .set("album artist", album_artist)
            .set("album", album_title)
            .set("title", track.title.clone())
            .set("tracknumber", track_num_str)
            .set("date", date.clone())
            .set("year", date.get(0..4).unwrap_or("").to_string())
    }

    fn free_track_dest(&self, track: &Track, album: &Album, dir: &Path) -> PathBuf {
        let ctx = self.build_context(track, album);
        let rel = pattern::format(&self.opts.settings.pattern, &ctx);
        let rel = if rel.trim().is_empty() {
            format!("{:02} - {}", track.number.max(1), track.title)
        } else {
            rel
        };
        let sanitized = sanitize_path_components(&rel);
        let p = PathBuf::from(&sanitized);
        let name = p
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| format!("{:02} - {}", track.number.max(1), safe(&track.title)));
        dir.join(PathBuf::from(name).with_extension("bin"))
    }

    #[allow(dead_code)]
    fn target_path(&self, track: &Track, album: &Album, dir: &Path) -> PathBuf {
        let ctx = self.build_context(track, album);
        let rel = pattern::format(&self.opts.settings.pattern, &ctx);
        let rel = if rel.trim().is_empty() {
            format!("{:02} - {}", track.number.max(1), track.title)
        } else {
            rel
        };
        // The album directory already encodes the pattern's directory portion;
        // keep only the final path component (the file name) here.
        let sanitized = sanitize_path_components(&rel);
        let name = Path::new(&sanitized)
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| format!("{:02} - {}", track.number.max(1), safe(&track.title)));
        let p = PathBuf::from(&name);
        if p.extension().is_none() {
            dir.join(p).with_extension("mp3")
        } else {
            dir.join(p)
        }
    }

    fn album_dir(&self, album: &Album) -> PathBuf {
        let ctx = self.build_context(&album_tag_track(album), album);
        let pat = self.album_pattern();
        let rel = pattern::format(&pat, &ctx);
        let rel = if rel.trim().is_empty() {
            format!("{} - {}", album.artist, album.title)
        } else {
            rel
        };
        let sanitized = sanitize_path_components(&rel);
        self.opts.out_dir.join(sanitized)
    }

    fn album_pattern(&self) -> String {
        let p = self.opts.settings.pattern.trim();
        match p.find(['/', '\\']) {
            Some(idx) if idx > 0 => p[..idx].to_string(),
            _ => format!("%artist%{sep}%album%", sep = std::path::MAIN_SEPARATOR_STR),
        }
    }

    /// Ledger override key for a track (must match the GUI's computation).
    fn track_override_key(track: &Track) -> String {
        track
            .title_link
            .clone()
            .unwrap_or_else(|| format!("#{}", track.number))
    }

    /// Apply ledger metadata overrides (album-scope first, then
    /// track-scope) onto `data`. Returns true when any override applied.
    /// The display sentinel is never applied; empty user values become
    /// explicit clears.
    fn apply_overrides(&self, data: &mut TagData, track: &Track, album: &Album) -> bool {
        let Some(ledger) = self.ledger() else {
            return false;
        };
        let Ok(rows) = ledger.overrides_for_release(&album.url) else {
            return false;
        };
        if rows.is_empty() {
            return false;
        }
        let track_key = Self::track_override_key(track);
        let mut applied = false;
        for scope_key in ["", track_key.as_str()] {
            for row in rows.iter().filter(|r| r.track_key == scope_key) {
                if apply_override_field(data, &row.field, &row.user_value) {
                    applied = true;
                }
            }
        }
        applied
    }

    /// Write tags for one completed file, honouring the skip rule:
    /// no overrides and no required picture operation => file untouched.
    fn write_track_tags(&self, path: &Path, data: &TagData, overridden: bool) {
        if !self.opts.settings.tags.modify_tags {
            return;
        }
        let pic_needed = match &data.picture {
            crate::tags::PictureIntent::PreserveExisting => false,
            crate::tags::PictureIntent::AddIfMissing(..) => !crate::tags::has_front_cover(path),
            _ => true,
        };
        if !overridden && !pic_needed {
            return;
        }
        if let Err(e) = crate::tags::write_tags_atomic(path, data) {
            self.log(LogLevel::Warn, format!("tag {}: {e}", path.display()));
        }
    }

    async fn tag_data(&self, track: &Track, album: &Album) -> TagData {
        let ctx = self.build_context(track, album);
        let artist = ctx.fields.get("artist").cloned().unwrap_or_default();
        let album_artist = ctx
            .fields
            .get("album artist")
            .cloned()
            .unwrap_or_else(|| artist.clone());
        let album_title = ctx.fields.get("album").cloned().unwrap_or_default();
        let year = ctx.fields.get("year").and_then(|y| y.parse::<u32>().ok());

        let mut custom = track.extra.clone();
        // Internal scratch keys must not leak into audio tags.
        custom.remove("release_date");
        custom.remove("page_url");
        custom.insert("website".to_string(), album.url.clone());

        let cover = if self.opts.settings.artwork.save_in_tags {
            if let Some(art) = track.artwork.as_ref().or(album.artwork.as_ref()) {
                let url = artwork_url(art.art_id, ArtworkSize::Original);
                let mut opts = self.download_opts(1);
                opts.resume = false;
                static COVER_COUNTER: AtomicU64 = AtomicU64::new(0);
                let uniq = COVER_COUNTER.fetch_add(1, Ordering::Relaxed);
                let tmp = self.opts.out_dir.join(format!(
                    ".tag-cover-{}-{}-{uniq}",
                    art.art_id,
                    std::process::id()
                ));
                let dl = download_file_observed(
                    &self.client,
                    &url,
                    &tmp,
                    &opts,
                    &self.cancel,
                    FileProgress::new(&tmp),
                )
                .await;
                if dl.is_ok() {
                    if let Ok(bytes) = tokio::fs::read(&tmp).await {
                        let _ = tokio::fs::remove_file(&tmp).await;
                        let mime =
                            lofty::picture::MimeType::from_str(ImageFormat::detect(&bytes).mime());
                        Some((bytes, mime))
                    } else {
                        None
                    }
                } else {
                    None
                }
            } else {
                None
            }
        } else {
            None
        };

        TagData {
            artist: Some(artist),
            album_artist: Some(album_artist),
            album: Some(album_title),
            title: Some(track.title.clone()),
            track: Some(track.number.max(1)),
            year,
            genre: None,
            // Comment is an independent audio-tag field (Stage 4C.1 S1):
            // Bandcamp album/track descriptions are never mapped into it.
            // `None` leaves any existing comment in the downloaded file
            // untouched; only an explicit user Comment override (applied
            // later via apply_overrides) writes or clears it.
            comment: None,
            custom,
            picture: cover
                .map(|(b, m)| crate::tags::PictureIntent::AddIfMissing(b, m))
                .unwrap_or_default(),
            ..Default::default()
        }
    }
}

/// Push a discovered job, applying an optional per-album track filter.
fn push_job(jobs: &mut Vec<Job>, mut job: Job, only_tracks: Option<&[u32]>) {
    if let (Some(only), Job::Album(album)) = (only_tracks, &mut job) {
        album.tracks.retain(|t| only.contains(&t.number));
    }
    jobs.push(job);
}

/// Result of a free/collection download: unpacked files + ZIP/file hash.
struct FreeResult {
    files: Vec<PathBuf>,
    sha256: Option<String>,
}

/// Build a synthetic album for a standalone track.
fn standalone_album(track: &Track) -> Album {
    Album {
        title: track
            .album_title
            .as_ref()
            .filter(|s| !s.trim().is_empty())
            .cloned()
            .unwrap_or_else(|| track.title.clone()),
        artist: track
            .artist
            .as_ref()
            .filter(|s| !s.trim().is_empty())
            .cloned()
            .unwrap_or_default(),
        release_date: track
            .extra
            .get("release_date")
            .cloned()
            .map(|d| pattern::clean_date(&d))
            .filter(|d| !d.is_empty()),
        artwork: track.artwork.clone(),
        description: track.description.clone(),
        license: track.license.clone(),
        is_free: track.is_free,
        tracks: vec![track.clone()],
        url: track.extra.get("page_url").cloned().unwrap_or_default(),
        licence_kind: track.licence_kind,
        ..Default::default()
    }
}

/// Convert a parsed page into a job, stashing the page URL on tracks.
fn page_to_job(page: &AlbumPage) -> Option<Job> {
    use crate::model::ReleaseKind;
    match page.release_kind {
        ReleaseKind::Track => {
            let mut t = page
                .to_tracks()
                .into_iter()
                .next()
                .unwrap_or_else(|| Track {
                    number: 1,
                    title: page.title.clone(),
                    duration_secs: 0.0,
                    stream_url: String::new(),
                    artwork: page.art_id.map(|id| crate::model::Artwork {
                        art_id: id,
                        is_distinct: true,
                    }),
                    quality: crate::model::Quality::UNKNOWN,
                    description: page.description.clone(),
                    lyrics: None,
                    license: page.license.clone(),
                    is_free: page.is_free,
                    has_free_download: page.is_free || page.free_download_page.is_some(),
                    title_link: None,
                    // No track evidence in this fallback path: never claim availability.
                    is_available: false,
                    album_title: None,
                    artist: Some(page.artist.clone()),
                    extra: Default::default(),
                    ..Default::default()
                });
            if let Some(d) = &page.release_date {
                t.extra.insert("release_date".to_string(), d.clone());
            }
            t.extra.insert("page_url".to_string(), page.url.clone());
            Some(Job::Track(t))
        }
        ReleaseKind::Album => {
            let mut tracks = page.to_tracks();
            for t in &mut tracks {
                if let Some(d) = &page.release_date {
                    t.extra.insert("release_date".to_string(), d.clone());
                }
                t.extra.insert("page_url".to_string(), page.url.clone());
            }
            Some(Job::Album(Album {
                title: page.title.clone(),
                artist: page.artist.clone(),
                release_date: page.release_date.clone(),
                artwork: page.art_id.map(|id| crate::model::Artwork {
                    art_id: id,
                    is_distinct: false,
                }),
                description: page.description.clone(),
                license: page.license.clone(),
                is_free: page.is_free,
                tracks,
                url: page.url.clone(),
                price: page.price,
                price_currency: page.price_currency.clone(),
                min_price: page.min_price,
                minimum_price: page.minimum_price,
                minimum_price_nonzero: page.minimum_price_nonzero,
                acquisition: page.acquisition,
                buy_marker: page.buy_marker.clone(),
                is_preorder: page.is_preorder,
                subscriber_only: page.subscriber_only,
                copyright_notice: page.copyright_notice.clone(),
                licence_kind: page.licence_kind,
                license_delegates_to_tracks: page.license_delegates_to_tracks,
                packages: page.packages.clone(),
                hidden_track_hint: page.hidden_track_hint.clone(),
            }))
        }
    }
}

/// Build a representative track for album-level tagging.
fn album_tag_track(album: &Album) -> Track {
    album.tracks.first().cloned().unwrap_or_else(|| Track {
        number: 1,
        title: album.title.clone(),
        duration_secs: 0.0,
        stream_url: String::new(),
        artwork: album.artwork.clone(),
        quality: crate::model::Quality::UNKNOWN,
        description: album.description.clone(),
        lyrics: None,
        license: album.license.clone(),
        is_free: album.is_free,
        has_free_download: album.is_free,
        title_link: None,
        is_available: false,
        album_title: Some(album.title.clone()),
        artist: Some(album.artist.clone()),
        extra: Default::default(),
        ..Default::default()
    })
}

/// Make a string safe for use as a file name.
fn safe(s: &str) -> String {
    crate::sanitize::sanitize_filename(s)
}

/// Sanitise each path component produced by a pattern.
fn sanitize_path_components(rel: &str) -> String {
    rel.split(['/', '\\'])
        .map(safe)
        .filter(|s| !s.is_empty() && s != "_" && s != ".")
        .collect::<Vec<_>>()
        .join(std::path::MAIN_SEPARATOR_STR)
}

/// Read up to `n` leading bytes of a file (sniffing without whole reads).
fn head_bytes(path: &Path, n: usize) -> Vec<u8> {
    use std::io::Read;
    let Ok(mut f) = std::fs::File::open(path) else {
        return Vec::new();
    };
    let mut buf = vec![0u8; n];
    match f.read(&mut buf) {
        Ok(k) => {
            buf.truncate(k);
            buf
        }
        Err(_) => Vec::new(),
    }
}

/// Find an already-downloaded verified artwork file for `base`
/// (`cover.jpg`, `track01.png`, `cover.bin`, ...).
fn existing_artwork_file(base: &Path) -> Option<PathBuf> {
    let stem = base.file_name()?.to_string_lossy().to_string();
    let parent = base.parent()?;
    let entries = std::fs::read_dir(parent).ok()?;
    for e in entries.flatten() {
        let p = e.path();
        if !p.is_file() {
            continue;
        }
        if p.file_stem().map(|s| s.to_string_lossy().to_string()) != Some(stem.clone()) {
            continue;
        }
        let ext = p
            .extension()
            .map(|s| s.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        if !matches!(
            ext.as_str(),
            "jpg" | "jpeg" | "png" | "webp" | "gif" | "bmp" | "tiff" | "bin"
        ) {
            continue;
        }
        if verify_media_file(&p).is_ok() {
            return Some(p);
        }
    }
    None
}

/// Pair unpacked free-album files with their tracks. Matching order:
/// leading track number in the filename, then title containment, then
/// positional order when counts line up, then first-track fallback.
/// Map one ledger override (display field name + user value) onto
/// `TagData` via the shared core mapper (Stage 4C).
fn apply_override_field(data: &mut TagData, field: &str, value: &str) -> bool {
    crate::tags::apply_field_change(data, field, value)
}

fn pair_files_to_tracks<'a>(
    files: &'a [PathBuf],
    tracks: &'a [Track],
) -> Vec<(&'a PathBuf, &'a Track)> {
    // Placeholders are display-only and never matched to files.
    let real: Vec<usize> = tracks
        .iter()
        .enumerate()
        .filter(|(_, t)| !t.is_placeholder)
        .map(|(i, _)| i)
        .collect();
    let mut out = Vec::with_capacity(files.len());
    for (i, f) in files.iter().enumerate() {
        let stem = f
            .file_stem()
            .map(|s| s.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        let mut found: Option<&Track> = None;
        if let Some(num) = leading_number(&stem) {
            found = real.iter().map(|&ri| &tracks[ri]).find(|t| t.number == num);
        }
        if found.is_none() {
            for &ri in &real {
                let t = &tracks[ri];
                let title = crate::sanitize::sanitize_filename(&t.title).to_lowercase();
                if !title.is_empty() && stem.contains(&title) {
                    found = Some(t);
                    break;
                }
            }
        }
        if found.is_none() && files.len() == real.len() {
            found = real.get(i).map(|&ri| &tracks[ri]);
        }
        if found.is_none() {
            found = real.first().map(|&ri| &tracks[ri]);
        }
        if let Some(t) = found {
            out.push((f, t));
        }
    }
    out
}

fn leading_number(stem: &str) -> Option<u32> {
    let s = stem.trim_start_matches(|c: char| !c.is_ascii_digit());
    if s.len() == stem.len() && !stem.starts_with(|c: char| c.is_ascii_alphabetic()) {
        // pure leading digits case handled below too
    }
    let digits: String = s.chars().take_while(|c| c.is_ascii_digit()).collect();
    if digits.is_empty() || digits.len() > 3 {
        return None;
    }
    // Require a separator (or end) after the digits so "2024Remix" is not #2024... len<=3 guards most.
    digits.parse().ok()
}

/// Classify a failure for the ledger: temporary network conditions
/// (connectivity, HTTP 429/5xx) are Retryable — the .part file and its
/// sidecar are preserved by the engine for a later attempt. Everything
/// else (verification, protocol, not-available, local IO) is Failed.
fn state_for_error(e: &Error) -> JobState {
    match e {
        Error::Paused | Error::Cancelled => JobState::Paused,
        Error::Http(_) => JobState::Retryable,
        Error::Other(msg) => {
            if msg.contains("transient:") || msg.contains("HTTP 429") || msg.contains("HTTP 5") {
                JobState::Retryable
            } else {
                JobState::Failed
            }
        }
        _ => JobState::Failed,
    }
}

/// Count audio files directly inside `dir` (non-recursive).
fn count_audio_files(dir: &Path) -> usize {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    entries
        .flatten()
        .filter(|e| e.path().is_file() && is_audio_file(&e.path()))
        .count()
}

/// Check whether a file is an audio file by extension.
fn is_audio_file(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|e| {
            matches!(
                e.to_lowercase().as_str(),
                "mp3" | "flac" | "wav" | "aiff" | "aif" | "m4a" | "aac" | "ogg" | "opus" | "alac"
            )
        })
        .unwrap_or(false)
}

/// Rename a downloaded audio file to a sensible extension based on its bytes.
fn rename_audio(path: &Path) -> Result<PathBuf> {
    let bytes = head_bytes(path, 16);
    let ext = if bytes.len() >= 4 && &bytes[0..4] == b"fLaC" {
        "flac"
    } else if bytes.len() >= 4 && (&bytes[0..4] == b"RIFF" || &bytes[0..4] == b"FORM") {
        if bytes.len() >= 12 && &bytes[8..12] == b"WAVE" {
            "wav"
        } else {
            "aiff"
        }
    } else {
        // ID3 tag, MPEG frame sync, or unknown: treat as MP3.
        "mp3"
    };
    let final_path = path.with_extension(ext);
    if final_path != path {
        std::fs::rename(path, &final_path).map_err(|e| Error::io(&final_path, e))?;
    }
    Ok(final_path)
}

/// Summary of a run.
#[derive(Debug, Clone, Default)]
pub struct RunSummary {
    pub jobs: usize,
    pub files: usize,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn safe_strips_bad_chars() {
        assert_eq!(safe("a/b:c"), "a_b_c");
        assert_eq!(safe("Hello World"), "Hello World");
    }

    #[test]
    fn standalone_album_carries_url() {
        let t = Track {
            number: 1,
            title: "T".into(),
            duration_secs: 1.0,
            stream_url: "u".into(),
            artwork: None,
            quality: crate::model::Quality::UNKNOWN,
            description: None,
            lyrics: None,
            license: None,
            is_free: false,
            has_free_download: false,
            title_link: None,
            is_available: true,
            album_title: None,
            artist: Some("A".into()),
            extra: [("page_url".to_string(), "https://x/track/t".to_string())].into(),
            ..Default::default()
        };
        let a = standalone_album(&t);
        assert_eq!(a.url, "https://x/track/t");
    }

    fn test_pipeline(pattern_str: &str) -> Pipeline {
        let settings = crate::config::Settings {
            pattern: pattern_str.to_string(),
            ..Default::default()
        };
        let opts = RunOptions {
            settings,
            ..Default::default()
        };
        let reporter: Arc<dyn ProgressReporter> = Arc::new(NullReporter);
        Pipeline::new(reqwest::Client::new(), opts, reporter)
    }

    #[test]
    fn pattern_backslash_and_date_fields_in_paths() {
        let p = test_pipeline(
            "%date% %album artist% %album%\\$num(%tracknumber%,2) - %artist% - %title%",
        );
        let album = Album {
            title: "Great: Album".into(),
            artist: "The Band".into(),
            release_date: Some("2023-07-24".into()),
            artwork: None,
            description: None,
            license: None,
            is_free: false,
            tracks: vec![],
            url: "https://x/album/great".into(),
            ..Default::default()
        };
        let track = Track {
            number: 7,
            title: "My: Song".into(),
            duration_secs: 100.0,
            stream_url: "https://x/s.mp3".into(),
            artwork: None,
            quality: crate::model::Quality::UNKNOWN,
            description: None,
            lyrics: None,
            license: None,
            is_free: false,
            has_free_download: false,
            title_link: None,
            is_available: true,
            album_title: Some("Great: Album".into()),
            artist: Some("The Band".into()),
            extra: Default::default(),
            ..Default::default()
        };

        let dir = p.album_dir(&album);
        assert!(dir.ends_with("2023-07-24 The Band Great_ Album"));

        let target = p.target_path(&track, &album, &dir);
        assert_eq!(
            target.file_name().unwrap().to_string_lossy(),
            "07 - The Band - My_ Song.mp3"
        );

        let free_dest = p.free_track_dest(&track, &album, &dir);
        assert_eq!(
            free_dest.file_name().unwrap().to_string_lossy(),
            "07 - The Band - My_ Song.bin"
        );
    }

    #[test]
    fn pattern_fallbacks_when_fields_missing() {
        let p = test_pipeline("%date-YYYYMMDD% %album artist% %album%\\%tracknumber% - %title%");
        let album = Album {
            title: "".into(),
            artist: "".into(),
            release_date: None,
            artwork: None,
            description: None,
            license: None,
            is_free: false,
            tracks: vec![],
            url: "https://x/track/t".into(),
            ..Default::default()
        };
        let track = Track {
            number: 0,
            title: "Only Title".into(),
            duration_secs: 10.0,
            stream_url: "https://x/s.mp3".into(),
            artwork: None,
            quality: crate::model::Quality::UNKNOWN,
            description: None,
            lyrics: None,
            license: None,
            is_free: false,
            has_free_download: false,
            title_link: None,
            is_available: true,
            album_title: None,
            artist: None,
            extra: Default::default(),
            ..Default::default()
        };
        let ctx = p.build_context(&track, &album);
        assert_eq!(ctx.fields.get("artist").unwrap(), "Only Title");
        assert_eq!(ctx.fields.get("album artist").unwrap(), "Only Title");
        assert_eq!(ctx.fields.get("album").unwrap(), "Only Title");
        assert_eq!(ctx.fields.get("tracknumber").unwrap(), "01");

        let target = p.target_path(&track, &album, Path::new("/out"));
        assert_eq!(
            target.file_name().unwrap().to_string_lossy(),
            "01 - Only Title.mp3"
        );
    }

    #[test]
    fn sanitize_components_splits_both_separators() {
        let joined = sanitize_path_components("a:b\\c/d?e");
        assert_eq!(
            joined,
            format!(
                "a_b{}c{}d_e",
                std::path::MAIN_SEPARATOR,
                std::path::MAIN_SEPARATOR
            )
        );
    }
    #[test]
    fn placeholder_pairing_excluded() {
        let mk = |n: u32, ph: bool| Track {
            number: n,
            title: format!("T{n}"),
            is_placeholder: ph,
            ..Default::default()
        };
        let tracks = vec![mk(1, false), mk(2, true), mk(3, false)];
        let files = vec![PathBuf::from("01 - T1.flac"), PathBuf::from("03 - T3.flac")];
        let pairs = pair_files_to_tracks(&files, &tracks);
        assert_eq!(pairs.len(), 2);
        assert!(pairs.iter().all(|(_, t)| !t.is_placeholder));
        assert_eq!(
            pairs.iter().map(|(_, t)| t.number).collect::<Vec<_>>(),
            vec![1, 3]
        );
    }

    #[tokio::test]
    async fn placeholder_download_track_is_noop() {
        let p = test_pipeline("%artist%/%album%/%tracknumber% - %title%");
        let ph = Track {
            number: 7,
            title: "Hidden track".into(),
            is_placeholder: true,
            ..Default::default()
        };
        let album = Album {
            title: "A".into(),
            artist: "B".into(),
            url: "https://x/album/a".into(),
            ..Default::default()
        };
        let r = p.download_track(&ph, &album, Path::new("/tmp")).await;
        assert!(
            matches!(r, Ok(false)),
            "placeholder never enters download paths"
        );
    }

    #[tokio::test]
    async fn process_album_skips_placeholders_without_jobs() {
        let dir = tempfile::tempdir().unwrap();
        let settings = crate::config::Settings {
            tags: crate::config::TagSettings {
                write_info_txt: false,
                ..Default::default()
            },
            ..Default::default()
        };
        let opts = RunOptions {
            settings,
            out_dir: dir.path().to_path_buf(),
            ..Default::default()
        };
        let p = Pipeline::new(reqwest::Client::new(), opts, Arc::new(NullReporter));
        let album = Album {
            title: "PhAlbum".into(),
            artist: "PhArtist".into(),
            url: "https://x/album/ph".into(),
            tracks: vec![
                Track {
                    number: 1,
                    title: "Real".into(),
                    ..Default::default()
                },
                Track {
                    number: 2,
                    title: "Hidden track".into(),
                    is_placeholder: true,
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        // Real track has no stream/free facts (skipped); placeholder skipped
        // by the explicit guard. No network, written == 0.
        let written = p.process_album(&album).await.expect("process_album");
        assert_eq!(written, 0);
    }
    #[test]
    fn overrides_apply_album_scope_then_track_scope() {
        let ledger = Arc::new(crate::ledger::Ledger::open_memory().unwrap());
        let opts = RunOptions {
            ledger: Some(ledger.clone()),
            ..Default::default()
        };
        let p = Pipeline::new(reqwest::Client::new(), opts, Arc::new(NullReporter));
        let album = Album {
            title: "Alb".into(),
            artist: "Art".into(),
            url: "https://x/album/o".into(),
            ..Default::default()
        };
        let t1 = Track {
            number: 1,
            title: "One".into(),
            title_link: Some("/track/one".into()),
            ..Default::default()
        };
        let t2 = Track {
            number: 2,
            title: "Two".into(),
            title_link: Some("/track/two".into()),
            ..Default::default()
        };
        ledger
            .set_override("https://x/album/o", "", "genre", "", "Electronic")
            .unwrap();
        ledger
            .set_override(
                "https://x/album/o",
                "/track/one",
                "title",
                "One",
                "One (Remaster)",
            )
            .unwrap();
        ledger
            .set_override("https://x/album/o", "/track/one", "track", "1", "9/12")
            .unwrap();
        ledger
            .set_override(
                "https://x/album/o",
                "/track/two",
                "myfield",
                "",
                "customval",
            )
            .unwrap();

        let mut d1 = TagData::default();
        assert!(p.apply_overrides(&mut d1, &t1, &album));
        assert_eq!(
            d1.genre.as_deref(),
            Some("Electronic"),
            "album-scope applies"
        );
        assert_eq!(
            d1.title.as_deref(),
            Some("One (Remaster)"),
            "track-scope applies"
        );
        assert_eq!(d1.track, Some(9));
        assert_eq!(d1.track_total, Some(12));
        assert!(
            !d1.custom.contains_key("myfield"),
            "other track's override must not leak"
        );

        let mut d2 = TagData::default();
        assert!(p.apply_overrides(&mut d2, &t2, &album));
        assert_eq!(d2.genre.as_deref(), Some("Electronic"));
        assert_eq!(d2.title, None, "track 1 title override must not leak");
        assert_eq!(
            d2.custom.get("myfield").map(|s| s.as_str()),
            Some("customval")
        );
    }

    #[test]
    fn overrides_sentinel_skipped_and_empty_becomes_clear() {
        let ledger = Arc::new(crate::ledger::Ledger::open_memory().unwrap());
        let opts = RunOptions {
            ledger: Some(ledger.clone()),
            ..Default::default()
        };
        let p = Pipeline::new(reqwest::Client::new(), opts, Arc::new(NullReporter));
        let album = Album {
            url: "https://x/album/o2".into(),
            ..Default::default()
        };
        let t = Track {
            number: 1,
            title_link: Some("/track/one".into()),
            ..Default::default()
        };
        ledger
            .set_override(
                "https://x/album/o2",
                "/track/one",
                "artist",
                "X",
                "<multiple values>",
            )
            .unwrap();
        ledger
            .set_override("https://x/album/o2", "/track/one", "genre", "Rock", "")
            .unwrap();
        let mut d = TagData::default();
        let applied = p.apply_overrides(&mut d, &t, &album);
        assert_eq!(d.artist, None, "sentinel never applied");
        assert!(
            d.clear.iter().any(|c| c == "genre"),
            "empty user value = explicit clear"
        );
        assert!(applied, "the clear counts as an applied override");
    }

    #[test]
    fn no_overrides_means_no_rewrite_decision() {
        let p = test_pipeline("%artist%/%album%/%tracknumber% - %title%");
        let album = Album {
            url: "https://x/album/none".into(),
            ..Default::default()
        };
        let t = Track::default();
        let mut d = TagData::default();
        assert!(
            !p.apply_overrides(&mut d, &t, &album),
            "no ledger rows -> false"
        );
        assert!(d.is_empty_changes());
    }
    #[tokio::test]
    async fn tag_data_never_writes_derived_track_total() {
        // Tracks total is a display derivation (Stage 4B.1): the pipeline
        // must not stamp it into files when no explicit tag/override says so.
        let p = test_pipeline("%artist% - %title%");
        let album = Album {
            title: "A".into(),
            artist: "B".into(),
            url: "https://x/album/t".into(),
            tracks: vec![
                Track {
                    number: 1,
                    title: "One".into(),
                    ..Default::default()
                },
                Track {
                    number: 2,
                    title: "Two".into(),
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        let data = p.tag_data(&album.tracks[0], &album).await;
        assert_eq!(data.track, Some(1));
        assert_eq!(
            data.track_total, None,
            "derived total is never auto-written"
        );
        assert_eq!(data.disc, None);
        assert_eq!(data.disc_total, None);
    }

    #[tokio::test]
    async fn tag_data_comment_never_from_descriptions() {
        // Neither album nor fetched track descriptions populate Comment
        // (Stage 4C.1 S1); descriptions stay available on the records.
        let p = test_pipeline("%artist% - %title%");
        let album = Album {
            title: "A".into(),
            artist: "B".into(),
            url: "https://x/album/t".into(),
            description: Some("Album description".into()),
            tracks: vec![
                Track {
                    number: 1,
                    title: "Fetched".into(),
                    description: Some("Track notes".into()),
                    description_state: crate::model::DescriptionState::FetchedHasDescription,
                    ..Default::default()
                },
                Track {
                    number: 2,
                    title: "Unfetched".into(),
                    description: Some("Unfetched text".into()),
                    ..Default::default()
                },
                Track {
                    number: 3,
                    title: "Plain".into(),
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        let fetched = p.tag_data(&album.tracks[0], &album).await;
        assert_eq!(
            fetched.comment, None,
            "fetched track description never becomes Comment"
        );
        assert_eq!(
            album.tracks[0].description.as_deref(),
            Some("Track notes"),
            "description itself is retained for the description viewer"
        );
        let unfetched = p.tag_data(&album.tracks[1], &album).await;
        assert_eq!(unfetched.comment, None);
        let plain = p.tag_data(&album.tracks[2], &album).await;
        assert_eq!(
            plain.comment, None,
            "album description never becomes Comment"
        );
    }
}
