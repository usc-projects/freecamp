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

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use reqwest::Client;

use crate::archive;
use crate::artwork::{self, artwork_url, ArtworkSize, ImageFormat};
use crate::bandcamp::page::{parse_album_page, AlbumPage};
use crate::bandcamp::url::{classify_url, UrlKind};
use crate::config::Settings;
use crate::download::{
    download_file, load_resume, save_resume, CancelFlag, DownloadOptions, FileProgress,
};
use crate::error::{Error, Result};
use crate::free::{self, resolve_free_download_url, FreeOptions};
use crate::info;
use crate::mail;
use crate::model::{Album, Release, Track};
use crate::pattern::{self, Context};
use crate::tags::{self, TagData};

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
    /// A file finished.
    Done { name: String },
    /// A release finished.
    ReleaseDone { title: String, files: usize },
    /// A log line.
    Log { level: LogLevel, message: String },
    /// A per-job failure (others continue).
    Failed { title: String, message: String },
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
    /// Where to persist resume state (JSON).
    pub state_file: PathBuf,
}

impl Default for RunOptions {
    fn default() -> Self {
        Self {
            settings: Settings::default(),
            free: FreeOptions::default(),
            out_dir: PathBuf::from("."),
            state_file: PathBuf::from(".freecamp-state.json"),
        }
    }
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

    fn log(&self, level: LogLevel, msg: impl Into<String>) {
        self.reporter.report(Progress::Log {
            level,
            message: msg.into(),
        });
    }

    /// Run the pipeline over raw URLs.
    pub async fn run(&self, urls: &[String]) -> Result<RunSummary> {
        let state = load_resume(&self.opts.state_file);
        let done: Arc<HashSet<String>> = Arc::new(
            state
                .iter()
                .filter(|e| e.total > 0 && e.received >= e.total)
                .map(|e| e.dest.display().to_string())
                .collect(),
        );

        // Phase 1: discover jobs.
        let mut jobs: Vec<Job> = Vec::new();
        for raw in urls {
            if self.cancel.is_cancelled() {
                return Err(Error::Cancelled);
            }
            let norm = classify_url(raw);
            self.reporter.report(Progress::Url {
                input: raw.clone(),
                kind: format!("{:?}", norm.kind),
                notes: norm.notes.clone(),
            });
            for n in &norm.notes {
                self.log(LogLevel::Warn, format!("{raw}: {n}"));
            }
            match norm.kind {
                UrlKind::Track | UrlKind::Album => match self.fetch_page(norm.url.as_str()).await {
                    Ok(page) => {
                        self.report_discovered(&page);
                        if let Some(job) = page_to_job(&page) {
                            jobs.push(job);
                        }
                    }
                    Err(e) => self.log(LogLevel::Error, format!("fetch {}: {e}", norm.url)),
                },
                UrlKind::Music | UrlKind::Band => {
                    match self.fetch_discography(norm.url.as_str()).await {
                        Ok(rels) => {
                            self.log(
                                LogLevel::Info,
                                format!("found {} release(s) on {}", rels.len(), norm.url),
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
                                    Err(e) => {
                                        self.log(LogLevel::Warn, format!("skip {}: {e}", rel.url))
                                    }
                                }
                            }
                        }
                        Err(e) => {
                            self.log(LogLevel::Error, format!("discography {}: {e}", norm.url))
                        }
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
                        page_url: raw.to_string(),
                    });
                }
                UrlKind::Unknown => self.log(LogLevel::Warn, format!("unrecognised url: {raw}")),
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
            let done = done.clone();
            handles.push(tokio::spawn(async move {
                let _permit = permit;
                this.process_job(job, &done).await
            }));
        }
        for h in handles {
            if let Ok(Ok(files)) = h.await {
                summary.files += files;
            }
        }

        let _ = save_resume(&self.opts.state_file, &state);
        self.reporter.report(Progress::Finished {
            jobs: summary.jobs,
            files: summary.files,
        });
        Ok(summary)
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
        let resp = self.client.get(url).send().await?;
        let resp = resp.error_for_status()?;
        let html = resp.text().await?;
        parse_album_page(&html)
    }

    async fn fetch_discography(
        &self,
        url: &str,
    ) -> Result<Vec<crate::bandcamp::discography::LabelRelease>> {
        let resp = self.client.get(url).send().await?;
        let resp = resp.error_for_status()?;
        let html = resp.text().await?;
        crate::bandcamp::discography::parse_discography(&html)
    }

    async fn process_job(&self, job: Job, done: &Arc<HashSet<String>>) -> Result<usize> {
        let title = job.title().to_string();
        let result = match &job {
            Job::Album(album) => self.process_album(album, done).await,
            Job::Track(track) => self.process_track_standalone(track, done).await,
            Job::Download { title, page_url } => self.process_download(title, page_url).await,
        };
        match result {
            Ok(files) => {
                self.reporter.report(Progress::ReleaseDone { title, files });
                Ok(files)
            }
            Err(Error::Cancelled) => Err(Error::Cancelled),
            Err(e) => {
                self.reporter.report(Progress::Failed {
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
        let direct =
            crate::free::resolve_collection_download_url(&self.client, page_url, format).await?;
        let dir = self.opts.out_dir.join(safe(title));
        tokio::fs::create_dir_all(&dir)
            .await
            .map_err(|e| Error::io(&dir, e))?;
        let dest = dir.join(format!("{}.zip", safe(title)));
        let files = self.finish_free_download(&direct, &dest).await?;
        Ok(files.len())
    }

    async fn process_album(&self, album: &Album, done: &Arc<HashSet<String>>) -> Result<usize> {
        let dir = self.album_dir(album);
        tokio::fs::create_dir_all(&dir)
            .await
            .map_err(|e| Error::io(&dir, e))?;
        let mut written = 0;

        // Album artwork.
        if self.opts.settings.artwork.save_in_folder {
            if let Some(art) = &album.artwork {
                match self
                    .download_artwork(art.art_id, &dir.join("cover"), done)
                    .await
                {
                    Ok(p) => {
                        self.reporter.report(Progress::Done {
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
            match self.download_free_to(album.url.as_str(), &dest).await {
                Ok(files) => {
                    written += files.len();
                    return Ok(written);
                }
                Err(e) => {
                    self.log(
                        LogLevel::Warn,
                        format!("free album download failed ({e}); falling back to streams"),
                    );
                }
            }
        }

        // Per-track: free download if the track is individually free, else 128k stream.
        let max_tracks = self.opts.settings.download.max_connections_per_file.max(1);
        let sem = Arc::new(tokio::sync::Semaphore::new(max_tracks));
        let mut handles = Vec::new();
        for track in &album.tracks {
            if self.cancel.is_cancelled() {
                break;
            }
            if track.stream_url.is_empty() && !track.has_free_download {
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
            let done = done.clone();
            handles.push(tokio::spawn(async move {
                let _permit = permit;
                this.download_track(&t, &a, &d, &done).await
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

    async fn process_track_standalone(
        &self,
        track: &Track,
        done: &Arc<HashSet<String>>,
    ) -> Result<usize> {
        let dir = self.opts.out_dir.clone();
        tokio::fs::create_dir_all(&dir)
            .await
            .map_err(|e| Error::io(&dir, e))?;
        let album = standalone_album(track);
        let ok = self.download_track(track, &album, &dir, done).await?;
        Ok(ok as usize)
    }

    /// Download a free release (album or track) as a ZIP (or plain file) and
    /// unpack if needed. Reuses one shared mailbox across the whole run.
    async fn download_free_to(&self, page_url: &str, dest: &Path) -> Result<Vec<PathBuf>> {
        self.reporter.report(Progress::Resolving {
            title: page_url.to_string(),
        });

        let resp = self.client.get(page_url).send().await?;
        let resp = resp.error_for_status()?;
        let html = resp.text().await?;

        // No email needed: resolve the direct freeDownloadPage.
        let page = crate::bandcamp::page::parse_album_page(&html)?;
        if page.free_download_page.is_some() {
            let url = resolve_free_download_url(&self.client, &html, None, &self.opts.free).await?;
            return self.finish_free_download(&url, dest).await;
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
            .await?
            .error_for_status()
            .map_err(|e| Error::other(format!("email_download failed: {e}")))?;
        let v: serde_json::Value = resp.json().await?;
        if v.get("ok").and_then(|b| b.as_bool()) != Some(true) {
            return Err(Error::protocol(format!("email_download not ok: {v}")));
        }

        // Poll the shared mailbox for the Bandcamp download link.
        let deadline = tokio::time::Instant::now() + self.opts.free.email_timeout;
        loop {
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
                        return self.finish_free_download(&link, dest).await;
                    }
                }
            }
            tokio::time::sleep(self.opts.free.poll_interval).await;
        }
    }

    async fn finish_free_download(&self, url: &str, dest: &Path) -> Result<Vec<PathBuf>> {
        self.reporter.report(Progress::Downloading {
            name: dest.display().to_string(),
        });
        let opts = self.download_opts(4);
        download_file(&self.client, url, dest, &opts, &self.cancel).await?;

        // Unpack only if it is actually a ZIP (signature `PK\x03\x04`);
        // otherwise keep the downloaded file as-is.
        let is_zip = tokio::fs::read(dest)
            .await
            .map(|b| b.len() >= 4 && &b[0..4] == b"PK\x03\x04")
            .unwrap_or(false);
        if !is_zip {
            // A plain audio file: rename to a sensible extension by signature.
            let final_path = rename_audio(dest)?;
            self.reporter.report(Progress::Done {
                name: final_path.display().to_string(),
            });
            return Ok(vec![final_path]);
        }

        let out_dir = dest.parent().unwrap_or(Path::new("."));
        let files = archive::unpack(dest, out_dir)?;
        let _ = tokio::fs::remove_file(dest).await;
        for f in &files {
            self.reporter.report(Progress::Done {
                name: f.display().to_string(),
            });
        }
        Ok(files)
    }

    /// Download a track: prefer the per-track free download when available,
    /// otherwise the 128k stream.
    async fn download_track(
        &self,
        track: &Track,
        album: &Album,
        dir: &Path,
        done: &Arc<HashSet<String>>,
    ) -> Result<bool> {
        if track.has_free_download {
            let page_url = self.track_page_url(track, album);
            let dest = dir.join(safe(&track.title));
            match self.download_free_to(&page_url, &dest).await {
                Ok(files) => {
                    // Tag the unpacked audio files.
                    for f in &files {
                        if self.opts.settings.tags.modify_tags {
                            let data = self.tag_data(track, album);
                            if let Err(e) = tags::write_tags(f, &data) {
                                self.log(LogLevel::Warn, format!("tag {}: {e}", f.display()));
                            }
                        }
                    }
                    return Ok(true);
                }
                Err(e) => {
                    self.log(
                        LogLevel::Warn,
                        format!("free track download failed ({e}); using 128k stream"),
                    );
                }
            }
        }
        self.download_track_stream(track, album, dir, done).await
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
    async fn download_track_stream(
        &self,
        track: &Track,
        album: &Album,
        dir: &Path,
        done: &Arc<HashSet<String>>,
    ) -> Result<bool> {
        if self.cancel.is_cancelled() {
            return Err(Error::Cancelled);
        }
        let dest = self.target_path(track, album, dir);
        if done.contains(&dest.display().to_string()) {
            self.log(LogLevel::Info, format!("skip (done): {}", dest.display()));
            return Ok(false);
        }
        self.reporter.report(Progress::Resolving {
            title: track.title.clone(),
        });
        self.reporter.report(Progress::Downloading {
            name: dest.display().to_string(),
        });
        let opts = self.download_opts(self.opts.settings.download.max_connections_per_file.max(1));
        let _p: Arc<FileProgress> =
            download_file(&self.client, &track.stream_url, &dest, &opts, &self.cancel).await?;
        self.reporter.report(Progress::Done {
            name: dest.display().to_string(),
        });

        if self.opts.settings.tags.modify_tags {
            let data = self.tag_data(track, album);
            if let Err(e) = tags::write_tags(&dest, &data) {
                self.log(LogLevel::Warn, format!("tag {}: {e}", dest.display()));
            }
        }
        if self.opts.settings.artwork.save_track_covers {
            if let Some(art) = &track.artwork {
                if art.is_distinct {
                    if let Err(e) = self
                        .download_artwork(
                            art.art_id,
                            &dir.join(format!("track{:02}", track.number)),
                            done,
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
        }
    }

    async fn download_artwork(
        &self,
        art_id: u64,
        base: &Path,
        done: &Arc<HashSet<String>>,
    ) -> Result<PathBuf> {
        let url = artwork_url(art_id, ArtworkSize::Original);
        let tmp = base.with_extension("bin");
        if done.contains(&tmp.display().to_string()) {
            return Ok(tmp);
        }
        let opts = DownloadOptions {
            connections: 1,
            resume: self.opts.settings.download.resume,
            delete_incomplete_on_failure: true,
        };
        download_file(&self.client, &url, &tmp, &opts, &self.cancel).await?;
        let bytes = tokio::fs::read(&tmp)
            .await
            .map_err(|e| Error::io(&tmp, e))?;
        let fmt = ImageFormat::detect(&bytes);
        // Optionally strip the PNG alpha channel.
        let bytes = if fmt == ImageFormat::Png && self.opts.settings.artwork.png_strip_alpha {
            artwork::png_strip_alpha(&bytes, self.opts.settings.artwork.png_alpha_background)
        } else {
            bytes
        };
        let final_path = base.with_extension(fmt.extension().trim_start_matches('.'));
        if let Some(parent) = final_path.parent() {
            tokio::fs::create_dir_all(parent)
                .await
                .map_err(|e| Error::io(parent, e))?;
        }
        // Write the (possibly alpha-stripped) bytes to the final path.
        tokio::fs::write(&final_path, &bytes)
            .await
            .map_err(|e| Error::io(&final_path, e))?;
        let _ = tokio::fs::remove_file(&tmp).await;
        Ok(final_path)
    }

    fn target_path(&self, track: &Track, album: &Album, dir: &Path) -> PathBuf {
        let ctx = Context::new()
            .set("artist", album.artist.clone())
            .set("album", album.title.clone())
            .set("title", track.title.clone())
            .set("tracknumber", track.number.to_string())
            .set("year", album.release_date.clone().unwrap_or_default());
        let rel = pattern::format(&self.opts.settings.pattern, &ctx);
        let rel = if rel.trim().is_empty() {
            format!("{:02} - {}", track.number, track.title)
        } else {
            rel
        };
        // The album directory already encodes the pattern's directory portion;
        // keep only the final path component (the file name) here.
        let name = Path::new(&rel)
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| format!("{:02} - {}", track.number, track.title));
        let p = PathBuf::from(&name);
        if p.extension().is_none() {
            dir.join(p).with_extension("mp3")
        } else {
            dir.join(p)
        }
    }

    fn album_dir(&self, album: &Album) -> PathBuf {
        let ctx = Context::new()
            .set("artist", album.artist.clone())
            .set("album", album.title.clone());
        let pat = self.album_pattern();
        let rel = pattern::format(&pat, &ctx);
        let rel = if rel.trim().is_empty() {
            format!("{} - {}", album.artist, album.title)
        } else {
            rel
        };
        self.opts.out_dir.join(rel)
    }

    fn album_pattern(&self) -> String {
        let p = &self.opts.settings.pattern;
        match p.find('/') {
            Some(idx) if idx > 0 => p[..idx].to_string(),
            _ => "%artist%/%album%".to_string(),
        }
    }

    fn tag_data(&self, track: &Track, album: &Album) -> TagData {
        let mut custom = track.extra.clone();
        custom.insert("website".to_string(), album.url.clone());
        TagData {
            artist: Some(album.artist.clone()),
            album_artist: Some(album.artist.clone()),
            album: Some(album.title.clone()),
            title: Some(track.title.clone()),
            track: Some(track.number),
            year: album
                .release_date
                .as_ref()
                .and_then(|d| d.get(0..4))
                .and_then(|y| y.parse().ok()),
            genre: None,
            comment: track
                .description
                .clone()
                .or_else(|| album.description.clone()),
            custom,
            cover: None,
        }
    }
}

/// Build a synthetic album for a standalone track.
fn standalone_album(track: &Track) -> Album {
    Album {
        title: track
            .album_title
            .clone()
            .unwrap_or_else(|| track.title.clone()),
        artist: track.artist.clone().unwrap_or_default(),
        release_date: None,
        artwork: track.artwork.clone(),
        description: track.description.clone(),
        license: track.license.clone(),
        is_free: track.is_free,
        tracks: vec![track.clone()],
        url: track.extra.get("page_url").cloned().unwrap_or_default(),
    }
}

/// Convert a parsed page into a job, stashing the page URL on tracks.
fn page_to_job(page: &AlbumPage) -> Option<Job> {
    use crate::model::ReleaseKind;
    match page.release_kind {
        ReleaseKind::Track => {
            let mut t = page.to_tracks().into_iter().next()?;
            t.extra.insert("page_url".to_string(), page.url.clone());
            Some(Job::Track(t))
        }
        ReleaseKind::Album => {
            let mut tracks = page.to_tracks();
            for t in &mut tracks {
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
            }))
        }
    }
}

/// Make a string safe for use as a file name.
fn safe(s: &str) -> String {
    crate::sanitize::sanitize_filename(s)
}

/// Rename a downloaded audio file to a sensible extension based on its bytes.
fn rename_audio(path: &Path) -> Result<PathBuf> {
    let bytes = std::fs::read(path).map_err(|e| Error::io(path, e))?;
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
        };
        let a = standalone_album(&t);
        assert_eq!(a.url, "https://x/track/t");
    }
}
