//! Background worker: owns a `tokio` runtime and all I/O.
//!
//! The GUI thread never blocks on network/parse/download. It sends [`Command`]s
//! over a channel and receives [`Event`]s. The worker runs the
//! [`freecamp_core::pipeline::Pipeline`] for downloads and the protocol parsers
//! for fetches, translating everything into events.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use freecamp_core::bandcamp::download::DownloadFormat;
use freecamp_core::bandcamp::enrich::{enrich_tracks, EnrichOptions};
use freecamp_core::bandcamp::page::{parse_album_page, AlbumPage};
use freecamp_core::bandcamp::url::{classify_url, UrlKind};
use freecamp_core::collection::{parse_collection, CollectionItem};
use freecamp_core::config::Settings;
use freecamp_core::download::{download_file_observed, CancelFlag, FileProgress};
use freecamp_core::http::{build_client, ClientOptions};
use freecamp_core::ledger::{JobSeed, JobState, Ledger};
use freecamp_core::model::{DescriptionState, LicenceKind, QualitySource, Track as ModelTrack};
use freecamp_core::pipeline::{FnReporter, JobRequest, Pipeline, Progress, RunOptions};

/// One download job request from the GUI selection.
#[derive(Debug, Clone)]
pub struct DownloadItem {
    pub url: String,
    /// Restrict an album to these track numbers (None = all tracks).
    pub only_tracks: Option<Vec<u32>>,
}

/// Commands the GUI sends to the worker.
#[derive(Debug, Clone)]
pub enum Command {
    /// Fetch releases from URLs (no download).
    Fetch { urls: Vec<String> },
    /// Fetch the signed-in user's purchased collection.
    FetchCollection,
    /// Start downloading the given items (selection-honouring).
    Download {
        items: Vec<DownloadItem>,
        out_dir: String,
        pattern: String,
    },
    /// Download selected collection items.
    DownloadCollection(Vec<CollectionItem>),
    /// Pause current transfers (queue + partials preserved).
    Pause,
    /// Resume paused transfers.
    Resume,
    /// Legacy alias for Pause (principal control is Pause/Resume).
    Stop,
    /// Request a cover preview image by art id.
    Cover { art_id: u64 },
    /// Replace the worker's settings (after the user saves them).
    UpdateSettings(Box<Settings>),
    /// Graceful shutdown: stop accepting jobs, pause transfers, persist
    /// state, checkpoint the ledger, then acknowledge via
    /// [`Event::ShutdownAck`] and terminate the worker thread.
    Shutdown,
    /// Quit the worker (legacy; no acknowledgement).
    Quit,
}

/// Events the worker sends to the GUI.
#[derive(Debug, Clone)]
pub enum Event {
    /// A URL was classified / had problems.
    Url {
        input: String,
        kind: String,
        notes: Vec<String>,
    },
    /// An album was discovered and added to the list.
    AlbumDiscovered {
        id: u64,
        title: String,
        artist: String,
        url: String,
        /// The Bandcamp page that led to this release (album link or artist page).
        source: String,
        is_free: bool,
        tracks: Vec<TrackRow>,
        art_id: Option<u64>,
        release_date: String,
        licence_kind: LicenceKind,
        license_name: Option<String>,
        copyright_notice: Option<String>,
        acquisition: freecamp_core::model::AcquisitionKind,
        price: Option<f64>,
        currency: Option<String>,
        is_preorder: bool,
        subscriber_only: bool,
        has_package_artwork: bool,
        has_packages: bool,
    },
    /// A standalone track was discovered.
    TrackDiscovered {
        id: u64,
        title: String,
        artist: String,
        url: String,
        is_free: bool,
        art_id: Option<u64>,
        duration_secs: f64,
        licence_kind: LicenceKind,
        license_name: Option<String>,
    },
    /// A log line.
    Log { level: LogLevel, message: String },
    /// Download progress for a named file (fraction 0..=1).
    Progress { name: String, fraction: f32 },
    /// Real byte progress (stable release/track identity, never just a path).
    Bytes {
        release_key: String,
        track_key: String,
        artwork: bool,
        name: String,
        received: u64,
        total: u64,
    },
    /// A transfer finished. `artwork=true` must never count as a track.
    FileDone {
        release_key: String,
        track_key: String,
        artwork: bool,
        name: String,
    },
    /// Measured audio properties from a completed file (Stage 3D).
    TrackQuality {
        release_key: String,
        track_key: String,
        sample_rate_hz: Option<u32>,
        bit_depth: Option<u8>,
        sample_rate_source: QualitySource,
        bit_depth_source: QualitySource,
    },
    /// A release finished (stable release identity).
    ReleaseDone {
        release_key: String,
        title: String,
        files: usize,
    },
    /// The whole run finished.
    Finished { jobs: usize, files: usize },
    /// A per-job failure (stable release identity).
    Failed {
        release_key: String,
        title: String,
        message: String,
    },
    /// A purchased collection item.
    CollectionItem {
        item_id: u64,
        item_type: String,
        title: String,
        download_url: Option<String>,
    },
    /// Fetch finished.
    FetchDone,
    /// Graceful shutdown completed; worker terminates after this.
    ShutdownAck,
    /// Cover preview bytes (decoded on the UI thread).
    CoverBytes { art_id: u64, bytes: Option<Vec<u8>> },
}

/// A track row for the GUI list.
#[derive(Debug, Clone)]
pub struct TrackRow {
    pub number: u32,
    pub title: String,
    /// Track duration in seconds (0.0 when unknown).
    pub duration_secs: f64,
    pub is_free: bool,
    pub has_free_download: bool,
    pub is_available: bool,
    pub has_own_cover: bool,
    pub art_id: Option<u64>,
    pub title_link: Option<String>,
    pub selected: bool,
    pub dl_state: RowDlState,
    pub dl_received: u64,
    pub dl_total: u64,
    /// Numbering-gap placeholder (display-only, never selectable/actionable).
    pub is_placeholder: bool,
    /// Track-page description enrichment (Stage 3C; display is later UI work).
    pub description: Option<String>,
    pub description_state: DescriptionState,
    pub licence_kind: LicenceKind,
    pub license_name: Option<String>,
    pub sample_rate_hz: Option<u32>,
    pub bit_depth: Option<u8>,
    pub sample_rate_source: QualitySource,
    pub bit_depth_source: QualitySource,
    // ---- Stage 3E status inputs ----
    pub artist: Option<String>,
    pub can_stream: bool,
    pub official_download: Option<bool>,
    pub unreleased: bool,
    pub copyright_notice: Option<String>,
}

/// Per-row download state (Stage 2 table badges; icons/colours are Stage 3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RowDlState {
    #[default]
    Idle,
    Downloading,
    Paused,
    Completed,
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogLevel {
    Info,
    Warn,
    Error,
}

/// The worker handle the GUI holds.
pub struct Worker {
    tx: tokio::sync::mpsc::UnboundedSender<Command>,
    finished_rx: Mutex<std::sync::mpsc::Receiver<()>>,
}

impl Worker {
    /// Spawn the worker thread. Returns the handle and the event receiver.
    pub fn spawn(settings: Settings) -> (Self, tokio::sync::mpsc::UnboundedReceiver<Event>) {
        let (cmd_tx, cmd_rx) = tokio::sync::mpsc::unbounded_channel::<Command>();
        let (ev_tx, ev_rx) = tokio::sync::mpsc::unbounded_channel::<Event>();
        let (done_tx, done_rx) = std::sync::mpsc::channel::<()>();

        std::thread::Builder::new()
            .name("freecamp-worker".into())
            .spawn(move || {
                let rt = tokio::runtime::Builder::new_multi_thread()
                    .enable_all()
                    .build()
                    .expect("worker runtime");
                rt.block_on(run_worker(settings, cmd_rx, ev_tx));
                let _ = done_tx.send(());
            })
            .expect("spawn worker thread");

        (
            Self {
                tx: cmd_tx,
                finished_rx: Mutex::new(done_rx),
            },
            ev_rx,
        )
    }

    pub fn send(&self, cmd: Command) {
        let _ = self.tx.send(cmd);
    }

    /// Wait (bounded) for the worker thread to terminate.
    pub fn wait_finished(&self, timeout: std::time::Duration) -> bool {
        match self.finished_rx.lock() {
            Ok(rx) => rx.recv_timeout(timeout).is_ok(),
            Err(_) => false,
        }
    }
}

type SharedSettings = Arc<Mutex<Settings>>;
type ActiveFlags = Arc<Mutex<Vec<CancelFlag>>>;

fn register_flag(flags: &ActiveFlags, flag: CancelFlag) {
    if let Ok(mut v) = flags.lock() {
        v.push(flag);
    }
}

fn unregister_flag(flags: &ActiveFlags) {
    if let Ok(mut v) = flags.lock() {
        v.pop();
    }
}

fn ledger_for(_settings: &Settings) -> Option<Arc<Ledger>> {
    // Shared resolver: GUI and CLI land on the same ledger for a profile.
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|p| p.to_path_buf()))
        .unwrap_or_else(|| PathBuf::from("."));
    let db = freecamp_core::config::ledger_path_for_exe(&exe_dir);
    match Ledger::open(&db) {
        Ok(l) => Some(Arc::new(l)),
        Err(_) => None,
    }
}

async fn run_worker(
    settings: Settings,
    mut cmd_rx: tokio::sync::mpsc::UnboundedReceiver<Command>,
    ev_tx: tokio::sync::mpsc::UnboundedSender<Event>,
) {
    let settings: SharedSettings = Arc::new(Mutex::new(settings));
    let active_flags: ActiveFlags = Arc::new(Mutex::new(Vec::new()));
    let mut tasks: tokio::task::JoinSet<()> = tokio::task::JoinSet::new();
    while let Some(cmd) = cmd_rx.recv().await {
        // Reap finished tasks so the set does not grow without bound.
        while let Some(res) = tasks.try_join_next() {
            if let Err(e) = res {
                let _ = ev_tx.send(Event::Log {
                    level: LogLevel::Warn,
                    message: format!("worker task ended: {e}"),
                });
            }
        }
        match cmd {
            Command::Shutdown => {
                // 1) Stop accepting new jobs (loop breaks below after the
                //    protocol) and pause active transfers cooperatively.
                if let Ok(v) = active_flags.lock() {
                    for f in v.iter() {
                        f.pause();
                    }
                }
                let _ = ev_tx.send(Event::Log {
                    level: LogLevel::Info,
                    message: "shutdown: pausing transfers".to_string(),
                });
                // 2) Wait for tasks to observe pause and persist their
                //    .part sidecars / ledger states (bounded grace).
                wait_tasks(&mut tasks, std::time::Duration::from_secs(3)).await;
                // 3) Cancel stragglers (e.g. paused discovery waits), then
                //    wait again briefly before aborting what remains.
                if !tasks.is_empty() {
                    if let Ok(v) = active_flags.lock() {
                        for f in v.iter() {
                            f.cancel();
                        }
                    }
                    wait_tasks(&mut tasks, std::time::Duration::from_secs(5)).await;
                }
                if !tasks.is_empty() {
                    tasks.abort_all();
                    while tasks.join_next().await.is_some() {}
                }
                // 4) Checkpoint the ledger WAL into the database file.
                let snapshot = settings.lock().map(|s| s.clone()).unwrap_or_default();
                if let Some(ledger) = ledger_for(&snapshot) {
                    if let Err(e) = ledger.checkpoint() {
                        let _ = ev_tx.send(Event::Log {
                            level: LogLevel::Warn,
                            message: format!("shutdown checkpoint: {e}"),
                        });
                    }
                }
                // 5) Acknowledge, then terminate (thread signals completion
                //    to the GUI after the runtime stops).
                let _ = ev_tx.send(Event::ShutdownAck);
                break;
            }
            Command::Quit => break,
            Command::Pause | Command::Stop => {
                if let Ok(v) = active_flags.lock() {
                    for f in v.iter() {
                        f.pause();
                    }
                }
                let _ = ev_tx.send(Event::Log {
                    level: LogLevel::Info,
                    message: "paused".to_string(),
                });
            }
            Command::Resume => {
                if let Ok(v) = active_flags.lock() {
                    for f in v.iter() {
                        f.resume();
                    }
                }
                let _ = ev_tx.send(Event::Log {
                    level: LogLevel::Info,
                    message: "resumed".to_string(),
                });
            }
            Command::UpdateSettings(next) => {
                if let Ok(mut s) = settings.lock() {
                    *s = *next;
                }
                let _ = ev_tx.send(Event::Log {
                    level: LogLevel::Info,
                    message: "settings updated".to_string(),
                });
            }
            job_cmd => match job_cmd {
                Command::Fetch { urls } => {
                    let st = Arc::clone(&settings);
                    let ev = ev_tx.clone();
                    tasks.spawn(async move {
                        let snapshot = st.lock().map(|s| s.clone()).unwrap_or_default();
                        handle_fetch(&snapshot, &urls, &ev).await;
                        let _ = ev.send(Event::FetchDone);
                    });
                }
                Command::FetchCollection => {
                    let st = Arc::clone(&settings);
                    let ev = ev_tx.clone();
                    tasks.spawn(async move {
                        let snapshot = st.lock().map(|s| s.clone()).unwrap_or_default();
                        handle_fetch_collection(&snapshot, &ev).await;
                    });
                }
                Command::Download {
                    items,
                    out_dir,
                    pattern,
                } => {
                    let st = Arc::clone(&settings);
                    let ev = ev_tx.clone();
                    let flags = Arc::clone(&active_flags);
                    tasks.spawn(async move {
                        let snapshot = st.lock().map(|s| s.clone()).unwrap_or_default();
                        handle_download(&snapshot, &items, &out_dir, &pattern, &ev, &flags).await;
                    });
                }
                Command::DownloadCollection(items) => {
                    let st = Arc::clone(&settings);
                    let ev = ev_tx.clone();
                    let flags = Arc::clone(&active_flags);
                    tasks.spawn(async move {
                        let snapshot = st.lock().map(|s| s.clone()).unwrap_or_default();
                        handle_collection_download(&snapshot, &items, &ev, &flags).await;
                    });
                }
                Command::Cover { art_id } => {
                    let ev = ev_tx.clone();
                    tasks.spawn(async move {
                        handle_cover(art_id, &ev).await;
                    });
                }
                _ => unreachable!("control commands handled above"),
            },
        }
    }
}

/// Wait until all tasks finish or the timeout elapses.
async fn wait_tasks(tasks: &mut tokio::task::JoinSet<()>, timeout: std::time::Duration) {
    let deadline = tokio::time::Instant::now() + timeout;
    while !tasks.is_empty() {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        if remaining.is_zero() {
            break;
        }
        match tokio::time::timeout(remaining, tasks.join_next()).await {
            Ok(Some(_)) => continue,
            Ok(None) => break,
            Err(_) => break,
        }
    }
}

async fn handle_fetch_collection(
    settings: &Settings,
    ev_tx: &tokio::sync::mpsc::UnboundedSender<Event>,
) {
    let client = match make_client(settings, true) {
        Ok(c) => c,
        Err(e) => {
            let _ = ev_tx.send(Event::Log {
                level: LogLevel::Error,
                message: format!("client: {e}"),
            });
            return;
        }
    };
    let account = match client
        .get("https://bandcamp.com/account")
        .send()
        .await
        .and_then(|r| r.error_for_status())
    {
        Ok(r) => r,
        Err(e) => {
            let _ = ev_tx.send(Event::Log {
                level: LogLevel::Error,
                message: format!("collection: {e} (identity cookie required)"),
            });
            return;
        }
    };
    let account_html = match account.text().await {
        Ok(h) => h,
        Err(e) => {
            let _ = ev_tx.send(Event::Log {
                level: LogLevel::Error,
                message: format!("collection read: {e}"),
            });
            return;
        }
    };
    // The owner download links render on the public fan page, not /account.
    let decoded = account_html.replace("&quot;", "\"");
    let username = decoded
        .find("\"username\":\"")
        .and_then(|p| {
            let rest = &decoded[p + 12..];
            rest.find('\"').map(|e| rest[..e].to_string())
        })
        .unwrap_or_default();
    let collection_url = if username.is_empty() {
        "https://bandcamp.com/account".to_string()
    } else {
        format!("https://bandcamp.com/{username}")
    };
    let resp = match client
        .get(&collection_url)
        .send()
        .await
        .and_then(|r| r.error_for_status())
    {
        Ok(r) => r,
        Err(e) => {
            let _ = ev_tx.send(Event::Log {
                level: LogLevel::Error,
                message: format!("collection {collection_url}: {e}"),
            });
            return;
        }
    };
    let html = match resp.text().await {
        Ok(h) => h,
        Err(e) => {
            let _ = ev_tx.send(Event::Log {
                level: LogLevel::Error,
                message: format!("collection read: {e}"),
            });
            return;
        }
    };
    match parse_collection(&html) {
        Ok(items) => {
            let _ = ev_tx.send(Event::Log {
                level: LogLevel::Info,
                message: format!("collection: {} item(s)", items.len()),
            });
            for it in items {
                let _ = ev_tx.send(Event::CollectionItem {
                    item_id: it.item_id,
                    item_type: it.item_type,
                    title: it.title,
                    download_url: it.download_url,
                });
            }
        }
        Err(e) => {
            let _ = ev_tx.send(Event::Log {
                level: LogLevel::Warn,
                message: format!("collection parse: {e}"),
            });
        }
    }
}

fn collection_safe(s: &str) -> String {
    s.chars()
        .map(|c| {
            if c.is_alphanumeric() || c == ' ' || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect::<String>()
        .trim()
        .to_string()
}

async fn handle_collection_download(
    settings: &Settings,
    items: &[CollectionItem],
    ev_tx: &tokio::sync::mpsc::UnboundedSender<Event>,
    active_flags: &ActiveFlags,
) {
    let ledger = ledger_for(settings);
    let client = match make_client(settings, true) {
        Ok(c) => c,
        Err(e) => {
            let _ = ev_tx.send(Event::Log {
                level: LogLevel::Error,
                message: format!("client: {e}"),
            });
            let _ = ev_tx.send(Event::Finished { jobs: 0, files: 0 });
            return;
        }
    };
    let cancel = CancelFlag::new();
    register_flag(active_flags, cancel.clone());
    let format = DownloadFormat::from_name(&settings.free.format).unwrap_or(DownloadFormat::Flac);
    let format_label = if settings.free.format.trim().is_empty() {
        "FLAC".to_string()
    } else {
        settings.free.format.clone()
    };
    let out_dir = std::path::PathBuf::from(&settings.download_path);
    let mut files = 0usize;
    let mut jobs = 0usize;
    for it in items {
        if cancel.is_cancelled() {
            break;
        }
        if cancel.is_paused() {
            let _ = ev_tx.send(Event::Log {
                level: LogLevel::Info,
                message: "paused".to_string(),
            });
            break;
        }
        let Some(page_url) = it.download_url.as_deref() else {
            continue;
        };
        let title = if it.title.trim().is_empty() {
            format!("item-{}", it.item_id)
        } else {
            it.title.clone()
        };
        let dir = out_dir.join(collection_safe(&title));
        if let Err(e) = tokio::fs::create_dir_all(&dir).await {
            let _ = ev_tx.send(Event::Log {
                level: LogLevel::Error,
                message: format!("mkdir {}: {e}", dir.display()),
            });
            continue;
        }
        let source_key = format!("collection:{}", it.item_id);
        jobs += 1;
        // Completed + directory still holds audio -> never re-download.
        let already = ledger.as_ref().map(|l| {
            l.find_completed_by_source(&source_key, &format_label)
                .map(|rows| {
                    !rows.is_empty()
                        && std::fs::read_dir(&dir)
                            .map(|mut rd| {
                                rd.any(|e| {
                                    e.map(|e| {
                                        e.path()
                                            .extension()
                                            .and_then(|x| x.to_str())
                                            .map(|x| {
                                                matches!(
                                                    x.to_lowercase().as_str(),
                                                    "mp3"
                                                        | "flac"
                                                        | "wav"
                                                        | "aiff"
                                                        | "m4a"
                                                        | "ogg"
                                                        | "opus"
                                                )
                                            })
                                            .unwrap_or(false)
                                    })
                                    .unwrap_or(false)
                                })
                            })
                            .unwrap_or(false)
                })
                .unwrap_or(false)
        });
        if already == Some(true) {
            let _ = ev_tx.send(Event::Log {
                level: LogLevel::Info,
                message: format!("skip (done): {title}"),
            });
            continue;
        }
        let direct =
            match freecamp_core::free::resolve_collection_download_url(&client, page_url, format)
                .await
            {
                Ok(u) => u,
                Err(e) => {
                    let _ = ev_tx.send(Event::Log {
                        level: LogLevel::Error,
                        message: format!("resolve {title}: {e}"),
                    });
                    continue;
                }
            };
        let dest = dir.join(format!("{}.zip", collection_safe(&title)));
        let job_id = ledger.as_ref().and_then(|l| {
            l.upsert_job(&JobSeed {
                kind: "collection".into(),
                source_key: source_key.clone(),
                source_url: page_url.to_string(),
                format_label: format_label.clone(),
                dest_final: dest.clone(),
                dest_part: freecamp_core::download::part_path(&dest),
                etag: None,
                last_modified: None,
                total_size: None,
                state: JobState::Downloading,
            })
            .ok()
        });
        let opts = freecamp_core::download::DownloadOptions {
            connections: settings.download.max_connections_per_file.max(1),
            resume: settings.download.resume,
            delete_incomplete_on_failure: settings.download.delete_incomplete_on_failure,
            max_retries: settings.download.max_retries.max(1),
            retry_cooldown_secs: settings.download.retry_cooldown_secs,
            allow_html_page: true,
        };
        let _ = ev_tx.send(Event::Progress {
            name: title.clone(),
            fraction: 0.01,
        });
        let progress = FileProgress::new(&dest);
        let sampler = {
            let ev2 = ev_tx.clone();
            let p2 = progress.clone();
            let name2 = title.clone();
            let source_key2 = source_key.clone();
            tokio::spawn(async move {
                let mut last: Option<(u64, u64)> = None;
                loop {
                    let cur = (p2.received(), p2.total());
                    if last != Some(cur) {
                        let _ = ev2.send(Event::Bytes {
                            release_key: source_key2.clone(),
                            track_key: String::new(),
                            artwork: false,
                            name: name2.clone(),
                            received: cur.0,
                            total: cur.1,
                        });
                        last = Some(cur);
                    }
                    if p2.completed() {
                        break;
                    }
                    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                }
            })
            .abort_handle()
        };
        let dl = download_file_observed(&client, &direct, &dest, &opts, &cancel, progress).await;
        sampler.abort();
        match dl {
            Ok(()) => {
                let sha = freecamp_core::download::verify_media_file(&dest)
                    .ok()
                    .map(|i| i.sha256);
                let is_zip = std::fs::File::open(&dest)
                    .and_then(|mut f| {
                        use std::io::Read;
                        let mut h = [0u8; 4];
                        f.read_exact(&mut h).map(|_| h == *b"PK\x03\x04")
                    })
                    .unwrap_or(false);
                if is_zip {
                    match freecamp_core::archive::unpack(&dest, &dir) {
                        Ok(unpacked) => {
                            let _ = tokio::fs::remove_file(&dest).await;
                            files += unpacked.len();
                            for f in unpacked {
                                let _ = ev_tx.send(Event::FileDone {
                                    release_key: source_key.clone(),
                                    track_key: String::new(),
                                    artwork: false,
                                    name: f.display().to_string(),
                                });
                            }
                        }
                        Err(e) => {
                            let _ = ev_tx.send(Event::Log {
                                level: LogLevel::Warn,
                                message: format!("unpack {title}: {e}"),
                            });
                        }
                    }
                } else {
                    files += 1;
                    let _ = ev_tx.send(Event::FileDone {
                        release_key: source_key.clone(),
                        track_key: String::new(),
                        artwork: false,
                        name: dest.display().to_string(),
                    });
                }
                if let (Some(l), Some(id)) = (&ledger, job_id) {
                    let _ = l.mark_completed(id, sha.as_deref(), None);
                }
                let _ = ev_tx.send(Event::Progress {
                    name: title.clone(),
                    fraction: 1.0,
                });
                let _ = ev_tx.send(Event::ReleaseDone {
                    release_key: source_key.clone(),
                    title,
                    files: 1,
                });
            }
            Err(freecamp_core::Error::Paused) => {
                if let (Some(l), Some(id)) = (&ledger, job_id) {
                    let _ = l.set_state(id, JobState::Paused);
                }
                let _ = ev_tx.send(Event::Log {
                    level: LogLevel::Info,
                    message: format!("paused: {title}"),
                });
                break;
            }
            Err(e) => {
                if let (Some(l), Some(id)) = (&ledger, job_id) {
                    let retryable = matches!(e, freecamp_core::Error::Http(_))
                        || e.to_string().contains("transient:");
                    let _ = l.set_state(
                        id,
                        if retryable {
                            JobState::Retryable
                        } else {
                            JobState::Failed
                        },
                    );
                }
                let _ = ev_tx.send(Event::Failed {
                    release_key: source_key.clone(),
                    title,
                    message: e.to_string(),
                });
            }
        }
    }
    unregister_flag(active_flags);
    let _ = ev_tx.send(Event::Finished { jobs, files });
}

fn make_client(settings: &Settings, use_identity: bool) -> freecamp_core::Result<reqwest::Client> {
    // Identity is the only cookie needed; load it from the encrypted store.
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|p| p.to_path_buf()))
        .unwrap_or_else(|| std::path::PathBuf::from("."));
    let identity = if use_identity {
        freecamp_core::auth::load_identity(&exe_dir)
    } else {
        None
    };
    let opts = ClientOptions {
        identity,
        ..Default::default()
    };
    let _ = settings;
    build_client(&opts)
}

async fn handle_fetch(
    settings: &Settings,
    urls: &[String],
    ev_tx: &tokio::sync::mpsc::UnboundedSender<Event>,
) {
    let client = match make_client(settings, true) {
        Ok(c) => c,
        Err(e) => {
            let _ = ev_tx.send(Event::Log {
                level: LogLevel::Error,
                message: format!("client: {e}"),
            });
            return;
        }
    };

    for raw in urls {
        let norm = classify_url(raw);
        let _ = ev_tx.send(Event::Url {
            input: raw.clone(),
            kind: format!("{:?}", norm.kind),
            notes: norm.notes.clone(),
        });
        for n in &norm.notes {
            let _ = ev_tx.send(Event::Log {
                level: LogLevel::Warn,
                message: format!("{raw}: {n}"),
            });
        }
        match norm.kind {
            UrlKind::Track | UrlKind::Album => match fetch_page(&client, norm.url.as_str()).await {
                Ok(page) => {
                    let mut tracks = page.to_tracks();
                    if !matches!(page.release_kind, freecamp_core::model::ReleaseKind::Track) {
                        // Bounded enrichment for direct album fetches only
                        // (discography bulk fetches stay unenriched).
                        let report = enrich_tracks(
                            &client,
                            &page.url,
                            page.acquisition,
                            page.minimum_price_nonzero,
                            &mut tracks,
                            &EnrichOptions::for_fetch(),
                        )
                        .await;
                        if report.fetched > 0 || report.failed > 0 {
                            let _ = ev_tx.send(Event::Log {
                                level: LogLevel::Info,
                                message: format!(
                                    "track enrichment {}: {} fetched, {} failed",
                                    page.title, report.fetched, report.failed
                                ),
                            });
                        }
                    }
                    emit_page(&page, norm.url.as_str(), tracks, ev_tx)
                }
                Err(e) => {
                    let _ = ev_tx.send(Event::Log {
                        level: LogLevel::Error,
                        message: format!("fetch {}: {e}", norm.url),
                    });
                }
            },
            UrlKind::Music | UrlKind::Band => {
                match fetch_discography(&client, norm.url.as_str()).await {
                    Ok(rels) => {
                        let _ = ev_tx.send(Event::Log {
                            level: LogLevel::Info,
                            message: format!("found {} release(s)", rels.len()),
                        });
                        for rel in rels {
                            if let Ok(page) = fetch_page(&client, &rel.url).await {
                                // Bulk discography: no per-track enrichment.
                                let tracks = page.to_tracks();
                                emit_page(&page, norm.url.as_str(), tracks, ev_tx);
                            }
                        }
                    }
                    Err(e) => {
                        let _ = ev_tx.send(Event::Log {
                            level: LogLevel::Error,
                            message: format!("discography {}: {e}", norm.url),
                        });
                    }
                }
            }
            UrlKind::Download => {
                let _ = ev_tx.send(Event::Log {
                    level: LogLevel::Info,
                    message: format!("download link: {raw}"),
                });
            }
            UrlKind::Unknown => {
                let _ = ev_tx.send(Event::Log {
                    level: LogLevel::Warn,
                    message: format!("unrecognised url: {raw}"),
                });
            }
        }
    }
}

fn emit_page(
    page: &AlbumPage,
    source: &str,
    model_tracks: Vec<ModelTrack>,
    ev_tx: &tokio::sync::mpsc::UnboundedSender<Event>,
) {
    use freecamp_core::model::ReleaseKind;
    let tracks: Vec<TrackRow> = model_tracks
        .iter()
        .map(|t| TrackRow {
            number: t.number,
            title: t.title.clone(),
            duration_secs: t.duration_secs,
            is_free: t.is_free,
            has_free_download: t.has_free_download,
            is_available: t.is_available,
            has_own_cover: t.artwork.as_ref().map(|a| a.is_distinct).unwrap_or(false),
            art_id: t.artwork.as_ref().map(|a| a.art_id),
            title_link: t.title_link.clone(),
            selected: false,
            dl_state: RowDlState::Idle,
            dl_received: 0,
            dl_total: 0,
            is_placeholder: t.is_placeholder,
            description: t.description.clone(),
            description_state: t.description_state,
            licence_kind: t.licence_kind,
            license_name: t.license.as_ref().map(|l| l.name.clone()),
            sample_rate_hz: t.quality.sample_rate_hz,
            bit_depth: t.quality.bit_depth,
            sample_rate_source: t.sample_rate_source,
            bit_depth_source: t.bit_depth_source,
            artist: t.artist.clone(),
            can_stream: t.can_stream,
            official_download: t.official_download,
            unreleased: t.unreleased,
            copyright_notice: t.copyright_notice.clone(),
        })
        .collect();
    match page.release_kind {
        ReleaseKind::Track => {
            let _ = ev_tx.send(Event::TrackDiscovered {
                id: page.id,
                title: page.title.clone(),
                artist: page.artist.clone(),
                url: page.url.clone(),
                is_free: page.is_free,
                art_id: page.art_id,
                duration_secs: tracks.first().map(|t| t.duration_secs).unwrap_or(0.0),
                licence_kind: page.licence_kind,
                license_name: page.license.as_ref().map(|l| l.name.clone()),
            });
        }
        ReleaseKind::Album => {
            let _ = ev_tx.send(Event::AlbumDiscovered {
                id: page.id,
                title: page.title.clone(),
                artist: page.artist.clone(),
                url: page.url.clone(),
                source: source.to_string(),
                is_free: page.is_free,
                tracks,
                art_id: page.art_id,
                release_date: page.release_date.clone().unwrap_or_default(),
                licence_kind: page.licence_kind,
                license_name: page.license.as_ref().map(|l| l.name.clone()),
                copyright_notice: page.copyright_notice.clone(),
                acquisition: page.acquisition,
                price: page.price,
                currency: page.price_currency.clone(),
                is_preorder: page.is_preorder,
                subscriber_only: page.subscriber_only,
                has_package_artwork: page.packages.iter().any(|pk| !pk.artwork_ids.is_empty()),
                has_packages: !page.packages.is_empty(),
            });
        }
    }
}

async fn fetch_page(client: &reqwest::Client, url: &str) -> freecamp_core::Result<AlbumPage> {
    let resp = client.get(url).send().await?;
    let resp = resp.error_for_status()?;
    let html = resp.text().await?;
    parse_album_page(&html)
}

async fn fetch_discography(
    client: &reqwest::Client,
    url: &str,
) -> freecamp_core::Result<Vec<freecamp_core::bandcamp::discography::LabelRelease>> {
    let resp = client.get(url).send().await?;
    let resp = resp.error_for_status()?;
    let html = resp.text().await?;
    freecamp_core::bandcamp::discography::parse_discography(&html)
}

async fn handle_cover(art_id: u64, ev_tx: &tokio::sync::mpsc::UnboundedSender<Event>) {
    let client = match make_client(&Settings::default(), false) {
        Ok(c) => c,
        Err(_) => {
            let _ = ev_tx.send(Event::CoverBytes {
                art_id,
                bytes: None,
            });
            return;
        }
    };
    let url = freecamp_core::artwork::preview_url(art_id);
    let bytes = async {
        let resp = client.get(&url).send().await.ok()?;
        let b = resp.bytes().await.ok()?;
        Some(b.to_vec())
    }
    .await;
    let _ = ev_tx.send(Event::CoverBytes { art_id, bytes });
}

async fn handle_download(
    settings: &Settings,
    items: &[DownloadItem],
    out_dir: &str,
    pattern: &str,
    ev_tx: &tokio::sync::mpsc::UnboundedSender<Event>,
    active_flags: &ActiveFlags,
) {
    let client = match make_client(settings, true) {
        Ok(c) => c,
        Err(e) => {
            let _ = ev_tx.send(Event::Log {
                level: LogLevel::Error,
                message: format!("client: {e}"),
            });
            // Finished is emitted on every exit path (no stuck GUI state).
            let _ = ev_tx.send(Event::Finished { jobs: 0, files: 0 });
            return;
        }
    };

    let mut s = settings.clone();
    s.download_path = out_dir.to_string();
    if !pattern.is_empty() {
        s.pattern = pattern.to_string();
    }
    let ledger = ledger_for(&s);
    if ledger.is_none() {
        let _ = ev_tx.send(Event::Log {
            level: LogLevel::Warn,
            message: "download ledger unavailable (continuing without it)".to_string(),
        });
    }
    let free_opts = freecamp_core::free::FreeOptions {
        format: DownloadFormat::from_name(&s.free.format).unwrap_or(DownloadFormat::Flac),
        country: s.free.country.clone(),
        postcode: s.free.postcode.clone(),
        download: freecamp_core::download::DownloadOptions {
            connections: s.download.max_connections_per_file.max(1),
            resume: s.download.resume,
            delete_incomplete_on_failure: s.download.delete_incomplete_on_failure,
            max_retries: s.download.max_retries.max(1),
            retry_cooldown_secs: s.download.retry_cooldown_secs,
            allow_html_page: false,
        },
        ..Default::default()
    };
    let opts = RunOptions {
        settings: s,
        free: free_opts,
        out_dir: PathBuf::from(out_dir),
        state_file: PathBuf::from(out_dir).join(".freecamp-state.json"),
        ledger,
    };

    let ev = ev_tx.clone();
    let reporter = Arc::new(FnReporter::new(move |p: Progress| match p {
        Progress::Log { level, message } => {
            let lvl = match level {
                freecamp_core::pipeline::LogLevel::Info => LogLevel::Info,
                freecamp_core::pipeline::LogLevel::Warn => LogLevel::Warn,
                freecamp_core::pipeline::LogLevel::Error => LogLevel::Error,
            };
            let _ = ev.send(Event::Log {
                level: lvl,
                message,
            });
        }
        Progress::Resolving { title } => {
            let _ = ev.send(Event::Log {
                level: LogLevel::Info,
                message: format!("resolve: {title}"),
            });
        }
        Progress::Downloading { name } => {
            let _ = ev.send(Event::Progress {
                name,
                fraction: 0.0,
            });
        }
        Progress::Bytes {
            key,
            name,
            received,
            total,
        } => {
            let _ = ev.send(Event::Bytes {
                release_key: key.release,
                track_key: key.track,
                artwork: key.artwork,
                name,
                received,
                total,
            });
        }
        Progress::TrackQuality {
            key,
            sample_rate_hz,
            bit_depth,
            sample_rate_source,
            bit_depth_source,
            ..
        } => {
            let _ = ev.send(Event::TrackQuality {
                release_key: key.release,
                track_key: key.track,
                sample_rate_hz,
                bit_depth,
                sample_rate_source,
                bit_depth_source,
            });
        }
        Progress::StateChanged { title, state } => {
            let _ = ev.send(Event::Log {
                level: LogLevel::Info,
                message: format!("{title}: {state}"),
            });
        }
        Progress::Done { key, name } => {
            let _ = ev.send(Event::FileDone {
                release_key: key.release,
                track_key: key.track,
                artwork: key.artwork,
                name,
            });
        }
        Progress::ReleaseDone {
            release_key,
            title,
            files,
        } => {
            let _ = ev.send(Event::ReleaseDone {
                release_key,
                title,
                files,
            });
        }
        Progress::Failed {
            release_key,
            title,
            message,
        } => {
            let _ = ev.send(Event::Failed {
                release_key,
                title,
                message,
            });
        }
        Progress::Finished { jobs, files } => {
            let _ = ev.send(Event::Finished { jobs, files });
        }
        _ => {}
    }));

    let pipeline = Pipeline::new(client, opts, reporter);
    register_flag(active_flags, (*pipeline.control_flag()).clone());
    let requests: Vec<JobRequest> = items
        .iter()
        .map(|i| JobRequest {
            url: i.url.clone(),
            only_tracks: i.only_tracks.clone(),
        })
        .collect();
    let result = pipeline.run_items(&requests).await;
    unregister_flag(active_flags);
    match result {
        Ok(_) => {}
        Err(freecamp_core::Error::Cancelled) => {
            let _ = ev_tx.send(Event::Log {
                level: LogLevel::Warn,
                message: "cancelled".into(),
            });
            let _ = ev_tx.send(Event::Finished { jobs: 0, files: 0 });
        }
        Err(freecamp_core::Error::Paused) => {
            let _ = ev_tx.send(Event::Finished { jobs: 0, files: 0 });
        }
        Err(e) => {
            let _ = ev_tx.send(Event::Log {
                level: LogLevel::Error,
                message: e.to_string(),
            });
            let _ = ev_tx.send(Event::Finished { jobs: 0, files: 0 });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shutdown_is_acknowledged_and_thread_terminates() {
        let (worker, mut rx) = Worker::spawn(Settings::default());
        // Idle worker: shutdown must ack promptly and the thread must end.
        worker.send(Command::Shutdown);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        let mut acked = false;
        while std::time::Instant::now() < deadline {
            match rx.blocking_recv() {
                Some(Event::ShutdownAck) => {
                    acked = true;
                    break;
                }
                Some(_) => continue,
                None => break,
            }
        }
        assert!(acked, "ShutdownAck received");
        assert!(
            worker.wait_finished(std::time::Duration::from_secs(5)),
            "worker thread terminated after ack"
        );
    }

    #[test]
    fn pause_with_no_active_job_is_immediate() {
        let (worker, mut rx) = Worker::spawn(Settings::default());
        worker.send(Command::Pause);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        let mut saw_paused = false;
        while std::time::Instant::now() < deadline {
            match rx.blocking_recv() {
                Some(Event::Log { message, .. }) if message == "paused" => {
                    saw_paused = true;
                    break;
                }
                Some(_) => continue,
                None => break,
            }
        }
        assert!(saw_paused, "pause acknowledged immediately");
        worker.send(Command::Shutdown);
        let _ = worker.wait_finished(std::time::Duration::from_secs(5));
    }
}
